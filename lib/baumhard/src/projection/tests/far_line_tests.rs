// SPDX-License-Identifier: MPL-2.0

//! A connector or a line link too long to draw as one draws at its two
//! ends alone (#316, ruling B19.1), a far voice at each (#421,
//! `voice_tests`): one whose two ends are farther apart than the map's
//! `defaults.portal_beyond`, or whose body needs more than
//! [`MAX_LINE_GLYPHS`]. Read from what the projector laid and where it
//! placed the ends, and held to a full projection by the oracle after
//! every edit.

use glam::Vec2;
use serde_json::{json, Value};

use crate::arena::NodeId;
use crate::document::element::DocKind;
use crate::document::format::save;
use crate::document::mutation::compose;
use crate::document::mutation::ops::{DefaultsOp, DocMutation, NodeOp};
use crate::document::tests::writer_support::{request, single};
use crate::document::values::LinkKind;
use crate::document::writer::EditRequest;
use crate::flow::MAX_LINE_GLYPHS;
use crate::projection::stages::LINE_LAYS;
use crate::projection::state::{LineState, UnitBody};
use crate::projection::tests::maps::{ident, kid, load_map, merged, node, text_section};
use crate::projection::tests::projection_fuzz::{check_projects, projection_counts};
use crate::projection::tests::support::Projected;
use crate::projection::Layer;

/// Nodes 1 and 2, `apart` along x, joined by the line link `link` from
/// node 1, under the map's `defaults`.
fn pair(apart: f32, defaults: Value, link: Value) -> Value {
    let link = merged(json!({"to": 2, "kind": "line"}), link);
    let small = json!({"min_size": [100.0, 50.0]});
    json!({"defaults": defaults, "nodes": [
        node(1, None, merged(small.clone(), json!({"links": [link]}))),
        node(2, None, merged(small, json!({"position": [apart, 0.0]}))),
    ]})
}

/// The line of `path`.
fn line(p: &Projected, path: NodeId) -> &LineState {
    match &p.projector.units[&path].body {
        UnitBody::Line(line) => line,
        _ => panic!("a line"),
    }
}

/// How many body glyphs `path` has laid.
fn body(p: &Projected, path: NodeId) -> usize {
    line(p, path).flows[0]
        .placed
        .as_ref()
        .map_or(0, |placed| placed.placed.glyphs.len())
}

/// How far apart the ends of `path` are, as laid out.
fn span(p: &Projected, path: NodeId) -> f32 {
    let [start, end] = line(p, path).attach.map(|a| a.expect("attached").point);
    start.distance(end)
}

/// Whether `path` is drawn as portals, checked against every reader of
/// it: a line has a curve and a body and no portal markers, and one drawn
/// as portals the reverse.
fn far(p: &Projected, path: NodeId) -> bool {
    let marks = p.projector.portal_marks(path).is_some();
    assert_eq!(marks, p.projector.curve(path).is_none(), "a curve or two markers");
    assert_eq!(marks, body(p, path) == 0, "a body or two markers");
    assert_eq!(marks, p.projector.laid(path).is_none(), "a run or two markers");
    marks
}

/// The link of node 1.
fn link(p: &Projected) -> NodeId {
    kid(&p.doc, ident(&p.doc, 1), DocKind::Link)
}

/// Move node `id` to `to`.
fn put(p: &mut Projected, id: u32, to: Vec2) {
    let moved = ident(&p.doc, id);
    let mutation = single(DocKind::Node, DocMutation::Node(NodeOp::SetPosition(to)));
    p.apply(request(mutation, vec![moved], "move")).unwrap();
}

/// Apply `req`, undo it and redo it, each held to a full projection.
fn there_and_back(p: &mut Projected, req: EditRequest) {
    p.apply(req).unwrap();
    p.check().unwrap();
    for undo in [true, false] {
        let moved = if undo { p.doc.undo() } else { p.doc.redo() };
        assert!(moved.is_some(), "an edit to go back over");
        p.sync_and_discard();
        p.check()
            .unwrap_or_else(|e| panic!("{}: {e}", if undo { "undone" } else { "redone" }));
    }
}

/// The farthest along x, to a unit, that node 2 stands with the line
/// `path` to it still drawn as one, from where it is one.
fn longest_line(p: &mut Projected, path: NodeId) -> f32 {
    let (mut line, mut portals) = (600.0, 60_000.0);
    while portals - line > 1.0 {
        let middle = ((line + portals) / 2.0_f32).floor();
        put(p, 2, Vec2::new(middle, 0.0));
        if far(p, path) {
            portals = middle;
        } else {
            line = middle;
        }
    }
    line
}

/// A line is drawn as one up to the map's distance and as portals past
/// it, the distance the built-in one where the map sets none: straight
/// between its two ends, not between its nodes' corners. A line that
/// draws as portals lays no body at all.
#[test]
fn test_far_line_past_the_distance_draws_as_portals() {
    for (defaults, beyond) in [
        (json!({}), 50_000.0),
        (json!({"portal_beyond": 700.0}), 700.0),
        (json!({"portal_beyond": 0.0}), 0.0),
    ] {
        // 100 wide: the ends are 100 nearer than the corners.
        for (span_of, want) in [(beyond, false), (beyond + 1.0, true)] {
            LINE_LAYS.set((0, 0));
            let mut p = Projected::new(load_map(pair(100.0 + span_of, defaults.clone(), json!({}))));
            let path = link(&p);
            assert_eq!(span(&p, path), span_of, "precondition: the ends' distance");
            // Two ends that meet have no path between them to lay.
            if span_of > 0.0 {
                assert_eq!(far(&p, path), want, "{span_of} of {beyond}");
            }
            assert!(!want || LINE_LAYS.get() == (0, 0), "nothing laid");
            p.check().unwrap();
        }
    }
}

/// A line within the distance whose body needs more glyphs than a line may
/// have draws as portals, and one that needs them all but one is drawn
/// whole. Its lay stops at the bound, once.
#[test]
fn test_far_line_past_the_glyph_limit_draws_as_portals() {
    // The smallest type a line has here, so the glyphs run out first.
    let small = json!({"size": 0.5});
    let mut p = Projected::new(load_map(pair(600.0, json!({}), small)));
    let path = link(&p);
    let longest = longest_line(&mut p, path);
    assert!(longest < 40_000.0, "precondition: within the distance");
    put(&mut p, 2, Vec2::new(longest, 0.0));
    assert!(!far(&p, path), "within the glyph limit it is a line");
    let laid = body(&p, path);
    assert!(
        (MAX_LINE_GLYPHS - 40..=MAX_LINE_GLYPHS).contains(&laid),
        "precondition: just within the limit, {laid}"
    );
    p.check().unwrap();
    LINE_LAYS.set((0, 0));
    put(&mut p, 2, Vec2::new(longest + 1.0, 0.0));
    assert!(far(&p, path), "past the glyph limit it is portals");
    let (lays, glyphs) = LINE_LAYS.get();
    assert!(
        lays == 1 && glyphs <= MAX_LINE_GLYPHS,
        "{lays} lays of {glyphs} glyphs"
    );
    p.check().unwrap();
    // Far out along the canvas, where a pen no longer moves by a
    // glyph's width, a short line is held to the same bound.
    let far_out = json!({"defaults": {}, "nodes": [
        node(1, None, json!({"position": [1.0e8, 0.0], "links": [{"to": 2, "kind": "line"}]})),
        node(2, None, json!({"position": [1.0e8 + 1000.0, 0.0]})),
    ]});
    LINE_LAYS.set((0, 0));
    let mut p = Projected::new(load_map(far_out));
    let (lays, glyphs) = LINE_LAYS.get();
    assert!(
        lays == 1 && glyphs <= MAX_LINE_GLYPHS,
        "{lays} lays of {glyphs} glyphs"
    );
    p.check().unwrap();
}

/// A text drawn once that its path is too short for is cut there, which
/// is its fit: it stays a line.
#[test]
fn test_far_line_cut_by_its_own_fit_stays_a_line() {
    let once = json!({"content": "a long sentence on a very short line", "fit": "once"});
    let mut p = Projected::new(load_map(pair(180.0, json!({}), once)));
    let path = link(&p);
    assert!(!far(&p, path));
    assert!(body(&p, path) < 36, "precondition: cut");
    p.check().unwrap();
}

/// Dragged across either limit and back in small steps, a line changes
/// form once each way and never flashes between the two, and every step
/// is what a full projection draws.
#[test]
fn test_far_line_dragged_across_a_limit_changes_once() {
    let small = json!({"size": 0.5});
    for (defaults, link_of, around, step) in [
        (json!({"portal_beyond": 900.0}), json!({}), 1_000.0, 3.0),
        (json!({}), small, 0.0, 1.0),
    ] {
        let mut p = Projected::new(load_map(pair(1_100.0, defaults, link_of)));
        let path = link(&p);
        // Where the glyph limit falls, measured from a line it is far from.
        let around = if around > 0.0 {
            around
        } else {
            longest_line(&mut p, path) - 100.0
        };
        // Nearly level, and at a slant: the facing side is the same.
        let at = |i: i32| Vec2::new(around + 100.0 + i as f32 * step, i as f32 * step * 0.4);
        let mut seen = vec![];
        for i in (-60..=60).chain((-60..60).rev()) {
            put(&mut p, 2, at(i));
            seen.push(far(&p, path));
            if i % 20 == 0 {
                p.check().unwrap();
            }
        }
        let turns = seen.windows(2).filter(|w| w[0] != w[1]).count();
        assert_eq!(
            (seen[0], seen[120], turns),
            (false, true, 2),
            "around {around}: {seen:?}"
        );
    }
}

/// Dragging one line across the distance lays no other line of its hub
/// again, and moves none: the line stays among those that leave its side.
#[test]
fn test_far_line_crossing_moves_no_other_line() {
    let small = json!({"min_size": [100.0, 50.0]});
    let links = json!([{"to": 2, "kind": "line"}, {"to": 3, "kind": "line"}]);
    let mut p = Projected::new(load_map(json!({"defaults": {"portal_beyond": 900.0}, "nodes": [
        node(1, None, merged(small.clone(), json!({"links": links}))),
        node(2, None, merged(small.clone(), json!({"position": [980.0, 0.0]}))),
        node(3, None, merged(small, json!({"position": [500.0, 400.0]}))),
    ]})));
    let one = ident(&p.doc, 1);
    let ids: Vec<NodeId> = one
        .children(p.doc.tree().arena())
        .filter(|&id| {
            p.projector
                .units
                .get(&id)
                .is_some_and(|u| matches!(u.body, UnitBody::Line(_)))
        })
        .collect();
    let [moved, other] = ids[..] else { panic!("two lines") };
    let before = p.projector.curve(other).unwrap().to_vec();
    // A nudge that keeps the order at the hub and its side.
    for (x, want) in [(1_020.0, true), (980.0, false)] {
        let node = ident(&p.doc, 2);
        let mutation = single(
            DocKind::Node,
            DocMutation::Node(NodeOp::SetPosition(Vec2::new(x, 0.0))),
        );
        p.doc
            .apply(
                request(mutation, vec![node], "move"),
                crate::document::writer::ChangeSource::Action,
            )
            .unwrap();
        let changes = p.sync();
        assert_eq!(far(&p, moved), want);
        assert_eq!(p.projector.curve(other).unwrap(), before, "the other line stands");
        for layer in Layer::HIT_ORDER {
            for (glyph, _) in changes.journal(layer).touched() {
                let of = p.projector.element_of(layer, glyph);
                assert_ne!(of, Some(other), "not written again");
            }
        }
        p.check().unwrap();
    }
}

/// `far: true` draws a line, a link or a connector, as a far one however
/// near its ends (#427), and the file keeps it.
#[test]
fn test_far_line_by_choice_at_any_distance() {
    for chosen in [false, true] {
        let mut map = pair(300.0, json!({}), json!({"far": chosen}));
        map["nodes"][1]["parent"] = json!(1);
        map["nodes"][1]["connector"] = json!({"far": chosen});
        let mut p = Projected::new(load_map(map));
        for (path, unit) in &p.projector.units {
            if matches!(unit.body, UnitBody::Line(_)) {
                assert_eq!(far(&p, *path), chosen);
            }
        }
        p.check().unwrap();
        let saved: Value = serde_json::from_str(&save(&p.doc).unwrap()).unwrap();
        let kept = chosen.then_some(&Value::Bool(true));
        assert_eq!(saved["nodes"][0]["links"][0].get("far"), kept);
        assert_eq!(saved["nodes"][1]["connector"].get("far"), kept);
        put(&mut p, 2, Vec2::new(340.0, 20.0));
        p.check().unwrap();
    }
}

/// A far line holds no place among the lines on its node's side (#427):
/// another is drawn there as if it were alone.
#[test]
fn test_far_line_by_choice_leaves_the_others_their_course() {
    let course = |links: Value| {
        let small = json!({"min_size": [100.0, 50.0]});
        let p = Projected::new(load_map(json!({"nodes": [
            node(1, None, merged(small.clone(), json!({"links": links}))),
            node(2, None, merged(small.clone(), json!({"position": [500.0, 200.0]}))),
            node(3, None, merged(small, json!({"position": [900.0, -100.0]}))),
        ]})));
        let path = link(&p);
        p.projector.curve(path).unwrap().to_vec()
    };
    let near = json!({"to": 2, "kind": "line"});
    let alone = course(json!([near]));
    assert_eq!(
        alone,
        course(json!([near, {"to": 3, "kind": "line", "far": true}]))
    );
    assert_ne!(
        alone,
        course(json!([near, {"to": 3, "kind": "line"}])),
        "two whole lines fan"
    );
}

/// What the ends carry (#421): the first words of the node the line leads
/// to past a trail of the line itself, a node with no text its trail
/// alone, with the line's label beside each; a click on either end finds
/// the line, and on a label the label. The caps, the body and the control
/// points are not drawn, and the file still says a line.
#[test]
fn test_far_line_ends_carry_its_color_and_label() {
    let dressed = json!({
        "spans": [{"text": "a", "color": "#ff0000"}, {"text": "b", "color": "#0000ff"}],
        "cap_start": {"spans": [{"text": "●"}]},
        "cap_end": {"spans": [{"text": "▶"}]},
        "control_points": [[0.0, 80.0]],
        "label": {"spans": [{"text": "sister"}], "offset": -12.0},
    });
    let mut map = pair(2_000.0, json!({"portal_beyond": 900.0}), dressed);
    map["nodes"][1]["sections"] = json!([text_section("two")]);
    let doc = load_map(map);
    let text = save(&doc).unwrap();
    let mut p = Projected::new(doc);
    let path = link(&p);
    assert!(far(&p, path));
    let [start, end] = p.projector.portal_marks(path).unwrap();
    assert!(
        start.x > 150.0 && start.x < 350.0,
        "past node 1, toward node 2: {start}"
    );
    assert!(
        end.x < 1_950.0 && end.x > 1_750.0,
        "past node 2, toward node 1: {end}"
    );
    // Node 2's words at node 1, its two trails and its label twice, and
    // nothing else it owns: node 1 has no words to say at node 2.
    let label = kid(&p.doc, path, DocKind::Label);
    let mut owners: Vec<NodeId> = p
        .projector
        .glyphs_of(path)
        .into_iter()
        .map(|(layer, glyph)| p.projector.element_of(layer, glyph).unwrap())
        .collect();
    owners.sort_unstable();
    let mut want = [path, path, path, label, label];
    want.sort_unstable();
    assert_eq!(owners, want, "one node's words, two trails and two labels");
    for (at, node) in [(start, 1), (end, 2)] {
        let hit = p.projector.hit(&mut p.layers, at).expect("a voice is hit");
        assert_eq!(
            (hit.element, hit.node),
            (path, ident(&p.doc, 1)),
            "node {node}'s end"
        );
    }
    let shown = p.projector.label_pos(label).expect("a label drawn");
    assert!(shown.x > 100.0 && shown.x < start.x, "beside its trail: {shown}");
    assert_eq!(
        p.projector.hit(&mut p.layers, shown).map(|h| h.element),
        Some(label)
    );
    assert_eq!(save(&p.doc).unwrap(), text, "the map is as it was");
    assert!(text.contains("\"line\""), "and says a line");
    p.check().unwrap();
}

/// A link made the other kind, undone and redone, is what a full
/// projection draws at each step, near and far, whatever hangs on it. The
/// switch takes what the old kind held and the new one has no place for,
/// so undoing it marks the link's placement while it is still the other
/// kind; a link with nothing on it does not (the review of #419).
#[test]
fn test_link_kind_switched_undone_and_redone_with_what_hangs_on_it() {
    let text = |t: &str| json!({"spans": [{"text": t}]});
    let [label, start, end] = [text("far"), text("●"), text("▶")];
    let line = [
        json!({}),
        json!({"label": label}),
        json!({"cap_start": start}),
        json!({"cap_end": end}),
        json!({"label": label, "cap_start": start, "cap_end": end}),
    ];
    let portal = [
        json!([{}, {}]),
        json!([{"label": label}, {}]),
        json!([{}, {"label": label}]),
    ]
    .map(|ends| json!({"kind": "portal", "ends": ends}));
    for dressed in line.into_iter().chain(portal) {
        for beyond in [1_000.0, 5_000.0] {
            let map = pair(2_000.0, json!({"portal_beyond": beyond}), dressed.clone());
            let mut p = Projected::new(load_map(map));
            let path = link(&p);
            let kind = match dressed.get("kind") {
                None => LinkKind::Portal,
                Some(_) => LinkKind::Line,
            };
            let steps = compose::set_link_kind(&p.doc, &[path], kind).unwrap();
            there_and_back(&mut p, EditRequest::new(steps, "kind"));
            let marked = p.projector.portal_marks(path).is_some();
            let want = kind == LinkKind::Portal || beyond < 1_900.0;
            assert_eq!(marked, want, "{dressed} within {beyond}: drawn as it now is");
        }
    }
}

/// A map's distance changed, a line link made a portal link and a line
/// again, and the node it leads to resized, hidden, shown, folded away
/// and unfolded, each undone and redone, then deleted: each is what a
/// full projection draws, and a node's own portal end keeps clear of one
/// drawn as portals.
#[test]
fn test_far_line_through_every_other_edit() {
    let small = json!({"min_size": [100.0, 50.0]});
    let links = json!([{"to": 2, "kind": "line", "label": {"spans": [{"text": "far"}]}}, {"to": 2, "kind": "portal"}]);
    let mut p = Projected::new(load_map(json!({"nodes": [
        node(1, None, merged(small.clone(), json!({"links": links, "sections": [text_section("One")]}))),
        node(3, None, merged(small.clone(), json!({"position": [2_000.0, 300.0]}))),
        node(2, Some(3), merged(small, json!({"position": [2_000.0, 30.0]}))),
    ]})));
    let path = link(&p);
    assert!(!far(&p, path));
    let set = |p: &mut Projected, beyond| {
        let mut defaults = p.doc.defaults().clone();
        defaults.portal_beyond = beyond;
        let root = kid(&p.doc, p.doc.root(), DocKind::Defaults);
        let mutation = DocMutation::Defaults(DefaultsOp::Replace(Box::new(defaults)));
        let step = single(DocKind::Defaults, mutation);
        there_and_back(p, request(step, vec![root], "distance"));
    };
    set(&mut p, Some(1_000.0));
    assert!(far(&p, path));
    // The two ends at node 1 want one place, and are held apart.
    let portal = p
        .projector
        .units
        .iter()
        .find_map(|(id, u)| matches!(u.body, UnitBody::Portal(_)).then_some(*id))
        .expect("a portal link");
    let marks = [path, portal].map(|id| p.projector.portal_marks(id).unwrap()[0]);
    assert!(marks[0].distance(marks[1]) > 5.0, "apart: {marks:?}");
    for kind in [LinkKind::Portal, LinkKind::Line] {
        let steps = compose::set_link_kind(&p.doc, &[path], kind).unwrap();
        there_and_back(&mut p, EditRequest::new(steps, "kind"));
    }
    assert!(far(&p, path));
    // The node it leads to, 2, a child of 3.
    let before = p.projector.portal_marks(path).unwrap();
    let grown = NodeOp::SetMinSize(Some(Vec2::new(100.0, 400.0)));
    for (id, op, drawn) in [
        (2, grown, true),
        (2, NodeOp::SetHidden(true), false),
        (2, NodeOp::SetHidden(false), true),
        (3, NodeOp::SetFolded(true), false),
        (3, NodeOp::SetFolded(false), true),
    ] {
        let at = vec![ident(&p.doc, id)];
        there_and_back(
            &mut p,
            request(single(DocKind::Node, DocMutation::Node(op)), at, "node"),
        );
        assert_eq!(p.projector.portal_marks(path).is_some(), drawn);
    }
    let after = p.projector.portal_marks(path).unwrap();
    assert!(after[1].y > before[1].y, "by the taller node: {after:?}");
    set(&mut p, Some(5_000.0));
    assert!(!far(&p, path));
    set(&mut p, Some(1_000.0));
    let two = ident(&p.doc, 2);
    let steps = compose::delete(&p.doc, &[two]).unwrap();
    p.apply(EditRequest::new(steps, "delete")).unwrap();
    p.check().unwrap();
    assert!(p.projector.portal_marks(path).is_none(), "gone with its node");
}

/// The issue's map (#230): the 2,843 line links a 64 KiB file has room
/// for, between two nodes as far apart as a line may be drawn, in the
/// smallest type. What is laid is held to [`MAX_LINE_GLYPHS`] a line,
/// counted; on six of them, since what a line lays is its own.
#[test]
fn test_far_line_bounds_the_work_of_a_small_map() {
    for (apart, style, drawn) in [
        (50_100.0, json!({}), true),
        (50_100.0, json!({"size": 0.5}), false),
        (1.0e9, json!({"size": 0.5}), false),
    ] {
        let lines = 6;
        let links = vec![json!({"to": 2, "kind": "line"}); lines];
        let map = json!({"defaults": {"link": style}, "nodes": [
            node(1, None, json!({"min_size": [100.0, 50.0], "links": links})),
            node(2, None, json!({"min_size": [100.0, 50.0], "position": [apart, 0.0]})),
        ]});
        LINE_LAYS.set((0, 0));
        let p = Projected::new_shared(load_map(map));
        let bodies: Vec<usize> = p
            .projector
            .units
            .iter()
            .filter(|(_, u)| matches!(u.body, UnitBody::Line(_)))
            .map(|(id, _)| body(&p, *id))
            .collect();
        assert_eq!(bodies.len(), lines);
        assert!(bodies.iter().all(|&n| (n > 0) == drawn && n <= MAX_LINE_GLYPHS));
        let (lays, glyphs) = LINE_LAYS.get();
        assert!(
            lays <= lines && glyphs <= lines * MAX_LINE_GLYPHS,
            "{lays} lays of {glyphs}"
        );
    }
}

/// The projection harness holds a line to its limits: a map whose line
/// stopped at its glyph limit passes it, its lay counted against the bound
/// of a body laid along its path though the line kept none of it. A text
/// drawn once is laid that way; a repeated ornament as whole glyphs.
#[test]
fn test_far_line_is_held_by_the_projection_harness() {
    let long = json!({"content": "i".repeat(20_000), "fit": "once", "size": 0.5});
    let doc = load_map(pair(8_000.0, json!({}), long));
    crate::flow::MOST_OPEN_LAY.set(0);
    let p = Projected::new(doc.clone());
    assert!(
        crate::flow::MOST_OPEN_LAY.get() > 0,
        "precondition: its body is laid along its path"
    );
    let (projected, skipped, cut) = projection_counts();
    check_projects(&doc).unwrap();
    assert_eq!(
        projection_counts(),
        (projected + 1, skipped, cut),
        "precondition: the harness projected it"
    );
    assert!(far(&p, link(&p)), "precondition: past the glyph limit");
}
