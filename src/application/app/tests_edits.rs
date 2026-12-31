// SPDX-License-Identifier: MPL-2.0

//! The edit funnel and its animation (V1-D1, #250): every bundled edit,
//! instant and animated, ends in the same map as one history entry that
//! undo takes back; an animation is written on the app clock, yields to
//! another change, and is taken back by an undo as R36 has it.

use baumhard::arena::NodeId;
use baumhard::document::edit::EditDef;
use baumhard::document::element::{DocElement, DocKind};
use baumhard::document::resolve::resolve_text;
use baumhard::document::values::FontSize;
use baumhard::document::writer::ChangeSource;
use glam::Vec2;

use crate::application::clock::{AppClock, ClockMode};
use crate::application::document::tests_common::testament;
use crate::application::document::MindMapDocument;
use crate::application::edits::EditRegistry;
use crate::application::view::MapView;

use super::animation;
use super::dispatch::families::edits::{run_edit, Undrawn};

/// The bundled edits; with `instant`, each with its animation taken off.
fn bundled(instant: bool) -> EditRegistry {
    let mut defs: Vec<EditDef> =
        baumhard::document::edit::parse_edits(include_str!("../../../assets/edits.json"))
            .expect("the bundled edits read");
    if instant {
        for def in &mut defs {
            def.animate = None;
        }
    }
    EditRegistry::new(defs, Vec::new())
}

/// The first top-level node of `doc` with a child node that has a child
/// of its own: somewhere every bundled edit has something to do.
fn a_family(doc: &MindMapDocument) -> NodeId {
    let d = doc.doc();
    let nodes = |id: NodeId| {
        d.children(id)
            .filter(move |&c| d.get(c).is_some_and(|e| e.kind() == DocKind::Node))
    };
    nodes(d.root())
        .find(|&top| nodes(top).any(|child| nodes(child).next().is_some()))
        .expect("testament has a node with grandchildren")
}

/// The map, a selected family, and a view to read where it is drawn.
fn setup() -> (MindMapDocument, MapView) {
    let mut doc = testament();
    let family = a_family(&doc);
    doc.selection.select_only(family);
    let view = MapView::for_test(&doc);
    (doc, view)
}

/// Run `id` at the selection from `registry`, at `now_ms`.
fn run(doc: &mut MindMapDocument, view: &mut MapView, registry: &EditRegistry, id: &str, now_ms: f64) {
    run_edit(doc, view, registry, id, None, ChangeSource::Edit, now_ms)
        .unwrap_or_else(|error| panic!("{id} runs: {error}"));
}

/// The map as saved.
fn saved(doc: &mut MindMapDocument) -> String {
    doc.save_json().expect("the map saves")
}

const BUNDLED: [&str; 5] = [
    "grow-font-2pt",
    "shrink-font-2pt",
    "nudge-right-50",
    "flower",
    "cascade",
];

#[test]
fn test_each_bundled_edit_instant_and_animated_ends_the_same_as_one_entry() {
    let (instant, animated) = (bundled(true), bundled(false));
    for id in BUNDLED {
        let (mut a, mut va) = setup();
        let (mut b, mut vb) = setup();
        let before = saved(&mut a);
        run(&mut a, &mut va, &instant, id, 0.0);
        assert!(!a.is_animating(), "{id}: instant");
        let ms = f64::from(animated.find(b.doc(), id).unwrap().0.animate.unwrap().ms);
        run(&mut b, &mut vb, &animated, id, 0.0);
        assert!(b.is_animating(), "{id}: animated");
        assert!(b.tick_animation(ms / 3.0));
        assert_eq!(b.doc().history().count(), 0, "{id}: no entry while it runs");
        assert!(b.tick_animation(ms));
        assert!(!b.is_animating(), "{id}: done at its end");
        let (after_a, after_b) = (saved(&mut a), saved(&mut b));
        assert_ne!(after_a, before, "{id}: the edit changed the map");
        assert_eq!(after_a, after_b, "{id}: instant and animated end in the same map");
        assert_eq!(a.doc().history().count(), 1, "{id}: one entry, instant");
        assert_eq!(b.doc().history().count(), 1, "{id}: one entry, animated");
        a.undo();
        b.undo();
        assert_eq!(saved(&mut a), before, "{id}: undo restores the map");
        assert_eq!(saved(&mut b), before, "{id}: undo restores the map");
    }
}

/// The position of `node`.
fn position(doc: &MindMapDocument, node: NodeId) -> Vec2 {
    match doc.doc().get(node) {
        Some(DocElement::Node(data)) => data.position,
        other => panic!("{other:?}"),
    }
}

#[test]
fn test_under_the_virtual_clock_an_edit_lands_on_its_eased_curve() {
    let (mut doc, mut view) = setup();
    let registry = bundled(false);
    let node = a_family(&doc);
    let x0 = position(&doc, node).x;
    let mut clock = AppClock::default();
    clock.set_mode(ClockMode::Virtual);
    let start = clock.now_ms();
    run(&mut doc, &mut view, &registry, "nudge-right-50", start);
    let def = registry.find(doc.doc(), "nudge-right-50").unwrap().0;
    let animate = def.animate.unwrap();
    assert_eq!(animate.ms, 150);
    for fraction in [0.25_f64, 0.5, 0.75] {
        clock.advance_to(start + fraction * 150.0);
        assert!(animation::tick(
            Some(&mut doc),
            &mut Undrawn,
            &EditRegistry::new(Vec::new(), Vec::new()),
            &clock
        ));
        let eased = animate.easing.ease(fraction as f32);
        let x = position(&doc, node).x;
        assert!(
            (x - (x0 + 50.0 * eased)).abs() < 1e-3,
            "at {fraction}: {x}, eased {eased}"
        );
        // Control: the eased curve is not the linear one here, so a
        // tick that ignored the easing would fail the row above.
        assert!((eased - fraction as f32).abs() > 1e-3 || fraction == 0.5);
    }
    // A virtual clock keeps no loop awake; a real one does while the
    // edit runs, and neither once it is done.
    assert!(!animation::keeps_ticking(Some(&doc), &clock));
    assert!(animation::keeps_ticking(Some(&doc), &AppClock::default()));
    clock.advance_to(start + 150.0);
    assert!(animation::tick(
        Some(&mut doc),
        &mut Undrawn,
        &EditRegistry::new(Vec::new(), Vec::new()),
        &clock
    ));
    assert_eq!(position(&doc, node).x, x0 + 50.0);
    assert!(!animation::keeps_ticking(Some(&doc), &AppClock::default()));
    assert!(
        !animation::tick(
            Some(&mut doc),
            &mut Undrawn,
            &EditRegistry::new(Vec::new(), Vec::new()),
            &clock
        ),
        "nothing left to write"
    );
}

#[test]
fn test_a_delay_holds_the_start() {
    let (mut doc, mut view) = setup();
    let mut defs: Vec<EditDef> = baumhard::document::edit::parse_edits(
        r#"{"edits":[{"id":"late","name":"Late","reach":"self","target":"node","mutations":[{"node":{"nudge":[100.0,0.0]}}],"animate":{"ms":100,"delay_ms":40}}]}"#,
    )
    .unwrap();
    let registry = EditRegistry::new(std::mem::take(&mut defs), Vec::new());
    let node = a_family(&doc);
    let x0 = position(&doc, node).x;
    run(&mut doc, &mut view, &registry, "late", 0.0);
    doc.tick_animation(30.0);
    assert_eq!(position(&doc, node).x, x0, "held through the delay");
    doc.tick_animation(90.0);
    assert!(
        (position(&doc, node).x - (x0 + 50.0)).abs() < 1e-3,
        "halfway after it"
    );
}

#[test]
fn test_undo_mid_animation_leaves_the_map_as_it_was_and_redo_brings_the_edit_back() {
    let (mut doc, mut view) = setup();
    let registry = bundled(false);
    let before = saved(&mut doc);
    let family = a_family(&doc);
    let children: Vec<NodeId> = doc
        .doc()
        .children(family)
        .filter(|&c| matches!(doc.doc().get(c), Some(DocElement::Node(_))))
        .collect();
    let at = |doc: &MindMapDocument| children.iter().map(|&c| position(doc, c)).collect::<Vec<_>>();
    let start = at(&doc);
    run(&mut doc, &mut view, &registry, "flower", 0.0);
    doc.tick_animation(100.0);
    assert_ne!(at(&doc), start, "control: part-way, the children have moved");
    assert_eq!(
        saved(&mut doc),
        before,
        "a save part-way writes the committed map"
    );
    doc.undo();
    assert_eq!(at(&doc), start, "the undo put them back");
    assert!(!doc.is_animating(), "the undo ended the animation");
    assert_eq!(saved(&mut doc), before);
    assert_eq!(doc.doc().history().count(), 0, "no entry left");
    assert_eq!(
        doc.doc().redo_len(),
        1,
        "R36: the edit was committed, then undone"
    );
    doc.redo();
    let (mut whole, mut wv) = setup();
    run(&mut whole, &mut wv, &bundled(true), "flower", 0.0);
    assert_eq!(
        saved(&mut doc),
        saved(&mut whole),
        "redo brings the whole edit back"
    );
}

#[test]
fn test_a_second_edit_mid_animation_finishes_the_first() {
    let (mut doc, mut view) = setup();
    let registry = bundled(false);
    run(&mut doc, &mut view, &registry, "nudge-right-50", 0.0);
    doc.tick_animation(50.0);
    run(&mut doc, &mut view, &registry, "grow-font-2pt", 50.0);
    assert_eq!(
        doc.doc().history().count(),
        1,
        "the first, finished and committed"
    );
    doc.tick_animation(1000.0);
    assert_eq!(doc.doc().history().count(), 2, "then the second");
    // The first ended where it would have: 50 to the right.
    let (mut both, mut bv) = setup();
    let instant = bundled(true);
    run(&mut both, &mut bv, &instant, "nudge-right-50", 0.0);
    run(&mut both, &mut bv, &instant, "grow-font-2pt", 0.0);
    assert_eq!(saved(&mut doc), saved(&mut both));
}

#[test]
fn test_an_unknown_edit_is_refused_and_changes_nothing() {
    let (mut doc, mut view) = setup();
    let revision = doc.revision();
    let error = run_edit(
        &mut doc,
        &mut view,
        &bundled(false),
        "spiral",
        None,
        ChangeSource::Edit,
        0.0,
    )
    .unwrap_err();
    assert_eq!(error, "no edit is called `spiral`");
    assert_eq!(doc.revision(), revision);
}

/// The two font edits do what they are named: every span of the selected
/// nodes is 2 points larger after the one, and as it was after the other.
#[test]
fn test_the_font_edits_grow_and_shrink_by_two_points() {
    let (mut doc, mut view) = setup();
    let registry = bundled(true);
    fn sizes_under(doc: &MindMapDocument, id: NodeId, sizes: &mut Vec<f32>) {
        let d = doc.doc();
        if d.get(id).is_some_and(|element| element.kind() == DocKind::Span) {
            match resolve_text(d.tree(), id, &mut ()).size {
                FontSize::Pt(points) => sizes.push(points),
                FontSize::Rel(_) => (),
            }
        }
        d.children(id).for_each(|child| sizes_under(doc, child, sizes));
    }
    let sizes = |doc: &MindMapDocument| {
        let mut sizes = Vec::new();
        doc.selection
            .iter()
            .for_each(|node| sizes_under(doc, node, &mut sizes));
        sizes
    };
    let before = sizes(&doc);
    assert!(!before.is_empty(), "control: there is text to size");
    run(&mut doc, &mut view, &registry, "grow-font-2pt", 0.0);
    let grown: Vec<f32> = before.iter().map(|size| size + 2.0).collect();
    assert_eq!(sizes(&doc), grown);
    run(&mut doc, &mut view, &registry, "shrink-font-2pt", 0.0);
    assert_eq!(sizes(&doc), before);
}

/// A map with one span at 10 pt and two edits of its own: `grow` (10 pt
/// over 200 ms) and `tint`, which reds the spans above 17 pt.
const GROW_THEN_TINT: &str = r##"{"format":1,"name":"t",
"edits":[
 {"id":"grow","name":"Grow","reach":"self","target":"spans","mutations":[{"span":{"text":{"grow_size":10.0}}}],"animate":{"ms":200}},
 {"id":"tint","name":"Tint","reach":"self","target":"spans","filter":{"fields":[[{"font_size":{"pt":17.0}},{"GreaterThan":false}]]},"mutations":[{"span":{"text":{"set_color":"#ff0000"}}}]}],
"nodes":[{"id":1,"position":[0,0],"sections":[{"spans":[{"text":"x","size":10.0}]}]}]}"##;

/// **A second edit reads the map the first leaves** (review of #331,
/// blocker 3). `tint`, run while `grow` is half way (15 pt), is resolved
/// only after `grow` is fast-forwarded and committed (20 pt), so its
/// filter reaches the span: two entries, and the span red — the same map
/// as the two run one after the other.
///
/// Control: resolving before the fast-forward read 15 pt, reached
/// nothing, and lost the `tint` with no entry and no word.
#[test]
fn test_an_edit_run_mid_animation_reads_the_map_the_first_leaves() {
    let load = || {
        let mut doc = MindMapDocument::from_json_str(GROW_THEN_TINT, None, 50).expect("the map loads");
        let node = doc
            .doc()
            .node_by_ident(baumhard::document::ids::NodeIdent(1))
            .unwrap();
        doc.selection.select_only(node);
        doc
    };
    let registry = EditRegistry::new(Vec::new(), Vec::new());
    let run = |doc: &mut MindMapDocument, id: &str, now_ms: f64| {
        run_edit(doc, &mut Undrawn, &registry, id, None, ChangeSource::Edit, now_ms)
            .unwrap_or_else(|error| panic!("{id}: {error}"));
    };
    let mut mid = load();
    run(&mut mid, "grow", 0.0);
    mid.tick_animation(100.0);
    run(&mut mid, "tint", 100.0);
    assert_eq!(mid.doc().history().count(), 2, "grow's entry, then tint's");

    let mut after = load();
    run(&mut after, "grow", 0.0);
    after.tick_animation(1000.0);
    run(&mut after, "tint", 1000.0);
    assert_eq!(saved(&mut mid), saved(&mut after));
    assert!(saved(&mut mid).contains("#ff0000"), "the span is red");
}

/// **A handler reads the map as drawn after the step before it** (review
/// of #331, blocker 3). A macro of `nudge-right-50` then `flower` has no
/// frame between its steps; the flower's first petal still sits straight
/// above the parent where the nudge left it, because the funnel syncs
/// the view before it resolves.
///
/// Control: without the sync the petal sat above the parent's old,
/// 50-unit-left rect.
#[test]
fn test_a_handler_after_a_step_reads_the_view_that_step_left() {
    let (mut doc, mut view) = setup();
    let registry = bundled(true);
    let parent = a_family(&doc);
    run(&mut doc, &mut view, &registry, "nudge-right-50", 0.0);
    run(&mut doc, &mut view, &registry, "flower", 0.0);
    let _ = view.sync_for_test(&mut doc);
    let geometry = view.projector();
    let center = |node: NodeId| {
        let rect = baumhard::projection::Geometry::node_rect(geometry, node).expect("drawn");
        rect.origin + rect.size / 2.0
    };
    let petal = doc
        .doc()
        .children(parent)
        .find(|&c| doc.doc().get(c).is_some_and(|e| e.kind() == DocKind::Node))
        .expect("the parent has a child node");
    let (petal, parent) = (center(petal), center(parent));
    assert!(petal.y < parent.y, "the first petal is above its parent");
    assert!(
        (petal.x - parent.x).abs() < 0.5,
        "straight above the parent as moved: {petal} over {parent}"
    );
}

/// Every node of `doc`, with its position. Iterative.
fn nodes_of(doc: &MindMapDocument) -> Vec<(NodeId, Vec2)> {
    let d = doc.doc();
    let mut out = Vec::new();
    let mut pending = vec![d.root()];
    while let Some(id) = pending.pop() {
        for child in d.children(id) {
            if let Some(DocElement::Node(data)) = d.get(child) {
                out.push((child, data.position));
                pending.push(child);
            }
        }
    }
    out
}

/// Run `id` at `anchors` from the bundled edits, instantly, and the
/// nodes it moved that are drawn over another drawn node, with that
/// node. A shared edge is not an overlap.
fn overlaps_after(
    doc: &mut MindMapDocument,
    view: &mut MapView,
    id: &str,
    anchors: &[NodeId],
) -> Vec<(NodeId, NodeId)> {
    let before = nodes_of(doc);
    run_edit(
        doc,
        view,
        &bundled(true),
        id,
        Some(anchors),
        ChangeSource::Edit,
        0.0,
    )
    .unwrap_or_else(|error| panic!("{id}: {error}"));
    let _ = view.sync_for_test(doc);
    let after = nodes_of(doc);
    let moved: Vec<NodeId> = before
        .iter()
        .zip(&after)
        .filter(|(b, a)| b != a)
        .map(|(_, (node, _))| *node)
        .collect();
    assert!(
        !moved.is_empty(),
        "{id}: precondition: the layout moved something"
    );
    let rect = |node| baumhard::projection::Geometry::node_rect(view.projector(), node);
    let drawn: Vec<(NodeId, baumhard::flow::Rect)> = after
        .iter()
        .filter_map(|&(node, _)| rect(node).map(|r| (node, r)))
        .collect();
    let meets = |a: &baumhard::flow::Rect, b: &baumhard::flow::Rect| {
        a.origin.x < b.max().x && b.origin.x < a.max().x && a.origin.y < b.max().y && b.origin.y < a.max().y
    };
    let mut found = Vec::new();
    for &node in &moved {
        let Some(mine) = rect(node) else { continue };
        found.extend(
            drawn
                .iter()
                .filter(|(other, r)| *other != node && meets(&mine, r))
                .map(|(other, _)| (node, *other)),
        );
    }
    found
}

/// **Testament's Ishmael flower is one fan, its gap toward Hagar, and
/// its connectors as drawn clear of every node** (owner, on #250: a
/// partial arc round Ishmael). On `main`'s placement Hadad and Massa
/// landed on Hagar, Ishmael's mother, below him; she blocks the
/// directions from 46° to 133°, so no full circle clears her. Read
/// through the real projection:
///
/// - all twelve sons sit on one circle round Ishmael, radius 293.7;
/// - each next son is 21.8° on, clockwise on the canvas, in sibling
///   order — a 240° fan, its first son (Nebaioth) at 150° and its last
///   at 30°, so its gap is centered straight down, toward Hagar;
/// - no son overlaps another drawn node;
/// - each son's connector as drawn (`Geometry::curve`), sampled point by
///   point, passes through neither Hagar nor another son.
///
/// Control: with only the per-petal search, the sons' radii differed by
/// hundreds of units.
#[test]
fn test_ishmael_flower_is_one_fan_clear_of_hagar() {
    let (mut doc, mut view) = setup();
    let ident = |i| {
        doc.doc()
            .node_by_ident(baumhard::document::ids::NodeIdent(i))
            .expect("the node")
    };
    let (ishmael, hagar) = (ident(52), ident(51));
    let found = overlaps_after(&mut doc, &mut view, "flower", &[ishmael]);
    assert!(found.is_empty(), "{} overlaps: {found:?}", found.len());
    let geometry = view.projector();
    let rect = |n| baumhard::projection::Geometry::node_rect(geometry, n).expect("drawn");
    let center = rect(ishmael).center();
    let d = doc.doc();
    let sons: Vec<NodeId> = d
        .children(ishmael)
        .filter(|&c| d.get(c).is_some_and(|e| e.kind() == DocKind::Node))
        .collect();
    assert_eq!(sons.len(), 12, "precondition: twelve sons drawn");
    let at: Vec<Vec2> = sons.iter().map(|&s| rect(s).center()).collect();
    for son in &at {
        assert!(
            ((*son - center).length() - 293.7).abs() < 0.1,
            "{son} at radius 293.7"
        );
    }
    let degrees = |v: Vec2| v.to_angle().to_degrees();
    for pair in at.windows(2) {
        let step = degrees(pair[1] - center) - degrees(pair[0] - center);
        let step = (step + 180.0).rem_euclid(360.0) - 180.0;
        assert!(
            (step - 240.0 / 11.0).abs() < 0.05,
            "each next 21.8° on, clockwise: {step}"
        );
    }
    assert!(
        (degrees(at[0] - center) - 150.0).abs() < 0.05,
        "the first at 150°"
    );
    assert!((degrees(at[11] - center) - 30.0).abs() < 0.05, "the last at 30°");
    let toward_hagar = degrees(rect(hagar).center() - center);
    assert!(
        (toward_hagar - 90.0).abs() < 15.0,
        "precondition: Hagar is below him ({toward_hagar}°), where the gap is"
    );

    // The connectors as drawn, sampled finely: an oracle that shares
    // nothing with the handler's straight lines.
    let inside = |r: &baumhard::flow::Rect, p: Vec2| {
        r.origin.x < p.x && p.x < r.max().x && r.origin.y < p.y && p.y < r.max().y
    };
    let mut sampled = 0;
    for (i, &son) in sons.iter().enumerate() {
        let connector = d
            .children(son)
            .find(|&c| d.get(c).is_some_and(|e| e.kind() == DocKind::Connector))
            .expect("each son has a connector");
        let curves =
            baumhard::projection::Geometry::curve(geometry, connector).expect("the connector is drawn");
        for curve in curves {
            for k in 0..=400 {
                let p = curve.point(k as f32 / 400.0);
                sampled += 1;
                assert!(
                    !inside(&rect(hagar), p),
                    "son {i}'s connector passes through Hagar at {p}"
                );
                for (j, &other) in sons.iter().enumerate() {
                    if j != i {
                        assert!(
                            !inside(&rect(other), p),
                            "son {i}'s connector passes through son {j} at {p}"
                        );
                    }
                }
            }
        }
    }
    assert!(sampled > 0, "precondition: the connectors are sampled");
}

/// **Over the whole of testament at once, neither layout lays a node over
/// another** (owner, on #250): `flower` and `cascade`, each run with
/// every node that has a child as an anchor — nested, dense, the map's
/// every family — leave no moved node drawn over any other.
///
/// Control: `main`'s placement went red here.
#[test]
fn test_layouts_at_every_family_lay_no_node_over_another() {
    for id in ["flower", "cascade"] {
        let (mut doc, mut view) = setup();
        let d = doc.doc();
        let families: Vec<NodeId> = nodes_of(&doc)
            .into_iter()
            .map(|(node, _)| node)
            .filter(|&node| {
                d.children(node)
                    .any(|c| d.get(c).is_some_and(|e| e.kind() == DocKind::Node))
            })
            .collect();
        let found = overlaps_after(&mut doc, &mut view, id, &families);
        assert!(
            found.is_empty(),
            "{id}: {} overlaps, first {:?}",
            found.len(),
            found.first()
        );
    }
}

/// **Over the whole of testament, every cascaded tree stays whole** (owner,
/// on #250; B29.2 on #339): with every node that has a child as an anchor,
/// nothing overlaps; in each tree the tops of what a generation's nodes draw
/// sit on one line; every family stands centered under its own parent; and
/// neighbors keep the space a cascade leaves between siblings or between
/// families, rings included. A tree that something was in the way of moved
/// as a whole.
///
/// Controls: with each generation's rectangles' tops on one line instead of
/// its rings', with rings left out of the space between siblings, and with
/// families packed by their first generation alone, trees break.
#[test]
fn test_cascade_over_testament_keeps_every_tree_whole() {
    use baumhard::document::ids::Document;
    use baumhard::edit_handlers::{CLEAR_STEP, FAMILY_GAP, FAMILY_RING_GAP, RING_GAP, SIBLING_GAP};
    use baumhard::projection::Footprint;
    let (mut doc, mut view) = setup();
    let d = doc.doc();
    let is_node = |d: &Document, node: NodeId| d.get(node).is_some_and(|e| e.kind() == DocKind::Node);
    let roots: Vec<NodeId> = nodes_of(&doc)
        .into_iter()
        .map(|(node, _)| node)
        .filter(|&node| d.children(node).any(|c| is_node(d, c)))
        .filter(|&node| !d.parent(node).is_some_and(|up| is_node(d, up)))
        .collect();
    let found = overlaps_after(&mut doc, &mut view, "cascade", &roots);
    assert!(found.is_empty(), "{} overlaps", found.len());
    let geometry = view.projector();
    let d = doc.doc();
    let drawn = |node: NodeId| geometry.footprint(node);
    let children = |up: NodeId| {
        d.children(up)
            .filter(|&c| is_node(d, c))
            .filter_map(move |c| drawn(c).map(|f| (up, c, f)))
    };
    let mut broken = Vec::new();
    let (mut displaced, mut ringed, mut trees) = (0, 0, 0);
    for &root in &roots {
        trees += 1;
        let mut above = vec![root];
        loop {
            let row: Vec<(NodeId, NodeId, Footprint)> = above.iter().flat_map(|&up| children(up)).collect();
            if row.is_empty() {
                break;
            }
            for pair in row.windows(2) {
                let [(up, node, a), (next_up, _, b)] = [pair[0], pair[1]];
                let (rects, all) = match up == next_up {
                    true => (SIBLING_GAP, RING_GAP),
                    false => (FAMILY_GAP, FAMILY_RING_GAP),
                };
                let gap = b.rect.origin.x - a.rect.max().x;
                let rings = a.overhang().1.x + b.overhang().0.x + all;
                let level = b.bounds().origin.y - a.bounds().origin.y;
                ringed += usize::from(rings > rects);
                // A ring's box differs by a fraction of a unit from place to
                // place.
                if gap < rects.max(rings) - 1.0 || level.abs() > 1.0 {
                    broken.push((node, "beside", gap, level));
                }
            }
            for family in row.chunk_by(|a, b| a.0 == b.0) {
                let (up, _, first) = family[0];
                let last = family[family.len() - 1].2;
                let center = drawn(up).expect("a parent is drawn").rect.center().x;
                let aside = (first.rect.origin.x + last.rect.max().x) / 2.0 - center;
                // What is below the anchor moves as one, a whole step.
                let off = match up == root {
                    true => aside - (aside / CLEAR_STEP).round() * CLEAR_STEP,
                    false => aside,
                };
                displaced += usize::from(aside.abs() > 1.0);
                if off.abs() > 0.5 {
                    broken.push((up, "off center", aside, 0.0));
                }
            }
            above = row.into_iter().map(|(_, node, _)| node).collect();
        }
    }
    assert!(
        broken.is_empty(),
        "{} places broken, first {:?}",
        broken.len(),
        broken.first()
    );
    assert!(trees > 1, "precondition: more than one tree");
    assert!(displaced > 0, "precondition: some tree had to move to be clear");
    assert!(ringed > 0, "precondition: some rings need more than the gap");
}
