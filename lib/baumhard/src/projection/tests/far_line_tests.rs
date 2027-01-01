// SPDX-License-Identifier: MPL-2.0

//! A connector or a link too long to draw as one draws at its two
//! ends alone (#316, ruling B19.1), a far voice at each (#421,
//! `voice_tests`): one whose two ends are farther apart than the map's
//! `defaults.far_beyond`, or whose body needs more than
//! [`MAX_LINE_GLYPHS`]. So does one that says `far` (#427). Read from
//! what the projector laid and where it placed the ends, and held to a
//! full projection by the oracle after every edit.

use glam::Vec2;
use serde_json::{json, Value};

use crate::arena::NodeId;
use crate::document::element::DocKind;
use crate::document::format::save;
use crate::document::mutation::compose;
use crate::document::mutation::ops::{DefaultsOp, DocMutation, NodeOp, PathOp};
use crate::document::tests::writer_support::{request, single};
use crate::document::writer::EditRequest;
use crate::flow::MAX_LINE_GLYPHS;
use crate::projection::geometry::{UNTANGLE_GRIDS, UNTANGLE_SAMPLED};
use crate::projection::stages::{LINE_LAYS, NODE_READS, VOICE_LAYS};
use crate::projection::state::{LineState, UnitBody};
use crate::projection::tests::maps::{ident, kid, kids, load_map, merged, node, text_section};
use crate::projection::tests::projection_fuzz::{check_projects, projection_counts};
use crate::projection::tests::support::Projected;
use crate::projection::Layer;

/// Nodes 1 and 2, `apart` along x, joined by the link `link` from
/// node 1, under the map's `defaults`.
fn pair(apart: f32, defaults: Value, link: Value) -> Value {
    let link = merged(json!({"to": 2}), link);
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

/// Whether `path` is drawn far, checked against every reader of it: a
/// whole line has a curve and a body and no voices, a far one the
/// reverse.
fn far(p: &Projected, path: NodeId) -> bool {
    let marks = p.projector.far_marks(path).is_some();
    assert_eq!(marks, p.projector.curve(path).is_none(), "a curve or two voices");
    assert_eq!(marks, body(p, path) == 0, "a body or two voices");
    assert_eq!(marks, p.projector.laid(path).is_none(), "a run or two voices");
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
    let (mut whole, mut apart) = (600.0, 60_000.0);
    while apart - whole > 1.0 {
        let middle = ((whole + apart) / 2.0_f32).floor();
        put(p, 2, Vec2::new(middle, 0.0));
        if far(p, path) {
            apart = middle;
        } else {
            whole = middle;
        }
    }
    whole
}

/// A line is drawn whole up to the map's distance and far past
/// it, the distance the built-in one where the map sets none: straight
/// between its two ends, not between its nodes' corners. A far
/// line lays no body at all.
#[test]
fn test_far_line_past_the_distance_is_drawn_far() {
    for (defaults, beyond) in [
        (json!({}), 50_000.0),
        (json!({"far_beyond": 700.0}), 700.0),
        (json!({"far_beyond": 0.0}), 0.0),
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
/// have is drawn far, and one that needs them all but one is drawn
/// whole. Its lay stops at the bound, once.
#[test]
fn test_far_line_past_the_glyph_limit_is_drawn_far() {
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
    assert!(far(&p, path), "past the glyph limit it is far");
    let (lays, glyphs) = LINE_LAYS.get();
    assert!(
        lays == 1 && glyphs <= MAX_LINE_GLYPHS,
        "{lays} lays of {glyphs} glyphs"
    );
    p.check().unwrap();
    // Far out along the canvas, where a pen no longer moves by a
    // glyph's width, a short line is held to the same bound.
    let far_out = json!({"defaults": {}, "nodes": [
        node(1, None, json!({"position": [1.0e8, 0.0], "links": [{"to": 2}]})),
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
        (json!({"far_beyond": 900.0}), json!({}), 1_000.0, 3.0),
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

/// A line dragged across the distance leaves its place among the lines on
/// its node's side to them, and takes it again when it comes back (#427):
/// another there is drawn, far or near, as in a map projected with it so,
/// which without the first is a straighter one. A line on another side is
/// not written again.
///
/// Controls, each seen red: a far line that keeps its place; its side not
/// fanned again when it leaves.
#[test]
fn test_far_line_crossing_leaves_its_neighbors_its_room() {
    let small = json!({"min_size": [100.0, 50.0]});
    let map = |links: Value, x: f32| {
        load_map(json!({"defaults": {"far_beyond": 900.0}, "nodes": [
            node(1, None, merged(small.clone(), json!({"links": links}))),
            node(2, None, merged(small.clone(), json!({"position": [x, 0.0]}))),
            node(3, None, merged(small.clone(), json!({"position": [700.0, 200.0]}))),
            node(4, None, merged(small.clone(), json!({"position": [0.0, 500.0]}))),
        ]}))
    };
    let all = json!([{"to": 3}, {"to": 4}, {"to": 2}]);
    let mut p = Projected::new(map(all.clone(), 980.0));
    let ids = kids(&p.doc, ident(&p.doc, 1), DocKind::Link);
    let [beside, below, moved] = ids[..] else { panic!("three lines") };
    let curve = |p: &Projected| p.projector.curve(beside).unwrap().to_vec();
    let alone = curve(&Projected::new(map(json!([{"to": 3}, {"to": 4}]), 980.0)));
    let fanned = curve(&p);
    assert_ne!(fanned, alone, "precondition: the two share a side");
    // A nudge that keeps the order at the hub and its side.
    for (x, want) in [(1_020.0, true), (980.0, false)] {
        let mutation = single(
            DocKind::Node,
            DocMutation::Node(NodeOp::SetPosition(Vec2::new(x, 0.0))),
        );
        let node = vec![ident(&p.doc, 2)];
        p.doc
            .apply(
                request(mutation, node, "move"),
                crate::document::writer::ChangeSource::Action,
            )
            .unwrap();
        let changes = p.sync();
        assert_eq!(far(&p, moved), want);
        assert_eq!(curve(&p) == alone, want, "{x}: it has the side alone");
        assert_eq!(curve(&p) == fanned, !want, "{x}: it shares the side");
        for layer in Layer::HIT_ORDER {
            for (glyph, _) in changes.journal(layer).touched() {
                let of = p.projector.element_of(layer, glyph);
                assert_ne!(of, Some(below), "not written again");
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
    let near = json!({"to": 2});
    let alone = course(json!([near]));
    assert_eq!(alone, course(json!([near, {"to": 3, "far": true}])));
    assert_ne!(alone, course(json!([near, {"to": 3}])), "two whole lines fan");
}

/// Lines drawn far are kept clear of one another by nothing along their
/// length (#424): two whose ends are farther apart than `far_beyond` have no
/// point taken there, which the same two drawn whole have thousands of. The
/// failing input, run and seen red, is a far line given its place in the
/// fan.
#[test]
fn test_far_line_takes_no_part_in_untangling_along_its_length() {
    let taken = |far_beyond: f32| {
        let small = json!({"min_size": [100.0, 50.0]});
        let at = |x: f32, y: f32| merged(small.clone(), json!({"position": [x, y]}));
        UNTANGLE_SAMPLED.set(0);
        let p = Projected::new(load_map(
            json!({"defaults": {"far_beyond": far_beyond}, "nodes": [
                node(1, None, merged(small.clone(), json!({"links": [{"to": 2}, {"to": 3}]}))),
                node(2, None, at(5_000.0, 200.0)),
                node(3, None, at(5_000.0, -100.0)),
            ]}),
        ));
        let far = |of: usize| line(&p, kids(&p.doc, ident(&p.doc, 1), DocKind::Link)[of]).apart;
        assert_eq!([far(0), far(1)], [far_beyond < 5_000.0; 2], "precondition");
        UNTANGLE_SAMPLED.get()
    };
    let whole = taken(20_000.0);
    assert!(
        whole > 1_000,
        "precondition: two whole lines are sampled: {whole}"
    );
    assert_eq!(taken(1_000.0), 0);
}

/// Where a map lies takes nothing from how its lines are untangled (#424):
/// of a node with sixty links to nodes 6,000 below it, a round takes at
/// most half as many samples again 9·10⁸ out, one way or both, as at the
/// origin. The failing input, run and seen red, is a stretch of samples kept
/// in every part its points' rounding may reach and not read, the rounding
/// taken as 10⁻⁵ of where they lie: more than twice as many at the first.
#[test]
fn test_untangling_takes_no_more_samples_a_round_far_from_the_origin() {
    let a_round = |x: f32, y: f32| {
        let at = |x: f32, y: f32| json!({"min_size": [100.0, 50.0], "position": [x, y]});
        let links: Vec<Value> = (2..62).map(|to| json!({"to": to, "size": 4.0})).collect();
        let mut nodes = vec![node(1, None, merged(at(x, y), json!({"links": links})))];
        nodes.extend((0..60).map(|k| {
            let across = 120.0 * (k as f32 - 30.0);
            node(k + 2, None, at(x + across, y + 6_000.0))
        }));
        UNTANGLE_SAMPLED.set(0);
        UNTANGLE_GRIDS.set(0);
        Projected::new(load_map(
            json!({"defaults": {"far_beyond": 20_000.0}, "nodes": nodes}),
        ));
        UNTANGLE_SAMPLED.get() / UNTANGLE_GRIDS.get()
    };
    let near = a_round(0.0, 0.0);
    assert!(near > 1_000_000, "precondition: {near} samples a round");
    for (x, y) in [(9e8, 0.0), (9e8, 9e8)] {
        let far = a_round(x, y);
        assert!(
            2 * far <= 3 * near,
            "at ({x}, {y}): {far} samples a round, {near} at the origin"
        );
    }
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
    let mut map = pair(2_000.0, json!({"far_beyond": 900.0}), dressed);
    map["nodes"][1]["sections"] = json!([text_section("two")]);
    let doc = load_map(map);
    let text = save(&doc).unwrap();
    let mut p = Projected::new(doc);
    let path = link(&p);
    assert!(far(&p, path));
    let [start, end] = p.projector.far_marks(path).unwrap();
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
    assert!(!text.contains("\"far\""), "and does not say far");
    p.check().unwrap();
}

/// A path made far, or no longer so, undone and redone, is what a full
/// projection draws at each step, near and far, whatever hangs on it, and
/// is drawn as it was once undone.
#[test]
fn test_far_switched_undone_and_redone_with_what_hangs_on_it() {
    let text = |t: &str| json!({"spans": [{"text": t}]});
    let [label, start, end] = [text("far"), text("●"), text("▶")];
    let dressed = [
        json!({}),
        json!({"label": label}),
        json!({"cap_start": start}),
        json!({"cap_end": end}),
        json!({"label": label, "cap_start": start, "cap_end": end}),
    ];
    for (dressed, was) in dressed.iter().flat_map(|d| [(d, false), (d, true)]) {
        for beyond in [1_000.0, 5_000.0] {
            let link_of = merged(dressed.clone(), json!({"far": was}));
            let map = pair(2_000.0, json!({"far_beyond": beyond}), link_of);
            let mut p = Projected::new(load_map(map));
            let path = link(&p);
            assert_eq!(
                far(&p, path),
                was || beyond < 1_900.0,
                "{dressed} within {beyond}"
            );
            there_and_back(&mut p, far_op(path, !was));
            assert_eq!(
                far(&p, path),
                !was || beyond < 1_900.0,
                "{dressed} within {beyond}: switched"
            );
        }
    }
}

/// The edit that makes the path `path` far, or lets its length say.
fn far_op(path: NodeId, on: bool) -> EditRequest {
    let mutation = single(DocKind::Link, DocMutation::Path(PathOp::SetFar(on)));
    request(mutation, vec![path], "far")
}

/// A map's distance changed, a link made far and not again, and the node it leads to resized, hidden, shown, folded away
/// and unfolded, each undone and redone, then deleted: each is what a
/// full projection draws, and two voices of one node keep apart.
#[test]
fn test_far_line_through_every_other_edit() {
    let small = json!({"min_size": [100.0, 50.0]});
    let links = json!([{"to": 2, "label": {"spans": [{"text": "far"}]}}, {"to": 2, "far": true}]);
    let mut p = Projected::new(load_map(json!({"nodes": [
        node(1, None, merged(small.clone(), json!({"links": links, "sections": [text_section("One")]}))),
        node(3, None, merged(small.clone(), json!({"position": [2_000.0, 300.0]}))),
        node(2, Some(3), merged(small, json!({"position": [2_000.0, 30.0]}))),
    ]})));
    let [path, other] = kids(&p.doc, ident(&p.doc, 1), DocKind::Link)[..] else { panic!("two links") };
    assert!(!far(&p, path) && far(&p, other));
    let set = |p: &mut Projected, beyond| {
        let mut defaults = p.doc.defaults().clone();
        defaults.far_beyond = beyond;
        let root = kid(&p.doc, p.doc.root(), DocKind::Defaults);
        let mutation = DocMutation::Defaults(DefaultsOp::Replace(Box::new(defaults)));
        let step = single(DocKind::Defaults, mutation);
        there_and_back(p, request(step, vec![root], "distance"));
    };
    set(&mut p, Some(1_000.0));
    assert!(far(&p, path));
    // The two voices at node 1 want one place, and keep apart.
    let marks = [path, other].map(|id| p.projector.far_marks(id).unwrap()[0]);
    assert!(marks[0].distance(marks[1]) > 5.0, "apart: {marks:?}");
    for on in [true, false] {
        there_and_back(&mut p, far_op(path, on));
    }
    assert!(far(&p, path));
    // The node it leads to, 2, a child of 3.
    let before = p.projector.far_marks(path).unwrap();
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
        assert_eq!(p.projector.far_marks(path).is_some(), drawn);
    }
    let after = p.projector.far_marks(path).unwrap();
    assert!(after[1].y > before[1].y, "by the taller node: {after:?}");
    set(&mut p, Some(5_000.0));
    assert!(!far(&p, path));
    set(&mut p, Some(1_000.0));
    let two = ident(&p.doc, 2);
    let steps = compose::delete(&p.doc, &[two]).unwrap();
    p.apply(EditRequest::new(steps, "delete")).unwrap();
    p.check().unwrap();
    assert!(p.projector.far_marks(path).is_none(), "gone with its node");
}

/// The issue's map (#230): the 2,843 links a 64 KiB file has room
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
        let links = vec![json!({"to": 2}); lines];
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

/// What the far lines of a pass took: the voices it laid, the trails it
/// made, and how many trails and words are kept after it.
#[derive(Debug, PartialEq)]
struct FarWork {
    voices: usize,
    trails: usize,
    kept: (usize, usize),
}

/// **A far line's voices are laid once, and lines alike share their
/// trails** (#436). Two maps from the structured loader's fuzz job, of two
/// nodes and over a thousand far lines, ran it past its time: each line's
/// voices were laid at every step that read them, and each line that
/// shortened its trails let go of the ones the next then shaped again. What
/// a pass takes is counted, over few lines and twice as many, each between
/// two nodes of its own.
///
/// - Nodes that lie over each other, as in those maps: one voice a line,
///   the mark the two share, and no other tried.
/// - Nodes far apart: two a line, laid nowhere again; two trails for all.
/// - Nodes that leave room for shortened trails: twelve a line, two for
///   each length tried, and as many trails for eight lines as for four.
///
/// An edit lays the voices of the lines it moves and no others, and what a
/// pass that drew a far line did not use is let go after it; one that drew
/// none lets nothing go.
///
/// Controls, each run and seen red: `TrailCache::trail` finding none (the
/// trails); `FarState::unleaned` answering no (the voices, apart and
/// between); `face` trying lengths whatever `apart` says (the voices,
/// over); `TrailCache::settle` dropping nothing (what is kept); and
/// `settle` not asking whether the pass used any (the trails, after the
/// lone node's edit).
#[test]
fn test_far_line_voices_are_laid_once_and_trails_shared() {
    let map = |apart: f32, lines: u32| {
        let nodes = (0..=lines).flat_map(|k| {
            let at = |id: u32, x: f32, links: Value| {
                let fields = json!({
                    "min_size": [100.0, 50.0],
                    "position": [x, 3_000.0 * k as f32],
                    "sections": [text_section("word")],
                    "links": links,
                });
                node(id, None, fields)
            };
            let (from, to) = (2 * k + 1, 2 * k + 2);
            // The last two are joined by nothing.
            let links = if k < lines {
                json!([{"to": to, "far": true}])
            } else {
                json!([])
            };
            [at(from, 0.0, links), at(to, apart, json!([]))]
        });
        load_map(json!({"nodes": nodes.collect::<Vec<_>>()}))
    };
    // Each: how far apart, how far its first line's node moves; the voices
    // of a line; the trails made in full, moved, and moved back; and kept.
    for (apart, by, voices, made, trails) in [
        (0.0, 37.0, 1, [1, 0, 0], 1),
        (4_000.0, 10.0, 2, [2, 0, 0], 2),
        (250.0, -20.0, 12, [12, 2, 2], 12),
    ] {
        for lines in [4, 8] {
            VOICE_LAYS.set(0);
            let mut p = Projected::new(map(apart, lines));
            let mut before = 0;
            let mut work = |p: &Projected| FarWork {
                voices: VOICE_LAYS.replace(0),
                trails: p.projector.trails.made - std::mem::replace(&mut before, p.projector.trails.made),
                kept: p.projector.trails.len(),
            };
            let kept = (trails, 1);
            let of = |voices, trails| FarWork { voices, trails, kept };
            let what = format!("{lines} lines, {apart} apart");
            assert_eq!(work(&p), of(voices * lines as usize, made[0]), "{what}: in full");
            for (id, by, did, step) in [
                (1, by, of(voices, made[1]), "a line's node moved"),
                (2 * lines + 1, by, of(0, 0), "a node of no line moved"),
                (1, -by, of(voices, made[2]), "and back"),
            ] {
                let nudge = single(
                    DocKind::Node,
                    DocMutation::Node(NodeOp::Nudge(Vec2::new(by, 0.0))),
                );
                let moved = ident(&p.doc, id);
                p.apply(request(nudge, vec![moved], step)).unwrap();
                assert_eq!(work(&p), did, "{what}: {step}");
                p.check().unwrap();
                VOICE_LAYS.set(0);
            }
        }
    }
}

/// **A node its lines read is gone through once** (#436). A map from the
/// structured loader's fuzz job has 1,521 far lines between two nodes, one
/// of them of 51 empty sections and 53 rings, and every end of every line
/// went through them all: for the box round the rings, for each ring's
/// inks, and for the words that name the node. Counted over few lines and
/// twice as many, the counts are the same.
///
/// Controls, each run and seen red: `rings_of` gathering them each time;
/// `go_far` naming a node anew for each line; and a ring placed elsewhere,
/// or one that left, not emptying
/// [`NodeState::rings`](crate::projection::state::NodeState::rings).
#[test]
fn test_a_node_is_gone_through_once_however_many_lines_read_it() {
    use crate::document::mutation::ops::{DocMutatorTree, SpanOp};
    use crate::engine::key::BranchKey;
    use crate::engine::mutator::Mutator;
    use crate::engine::structure::StructOp;
    let ring = |text: &str| json!({"fit": "repeat", "size": 0.25, "spans": [{"text": text}]});
    for lines in [4, 8] {
        let links: Vec<Value> = (0..lines).map(|_| json!({"to": 2, "far": true})).collect();
        let at = |id: u32, x: f32, links: &[Value]| {
            let fields = json!({
                "min_size": [100.0, 50.0],
                "position": [x, 0.0],
                "sections": [text_section(""), text_section("word")],
                "frame": {"inset": 4.0, "rings": [ring("·"), ring("=")]},
                "links": links,
            });
            node(id, None, fields)
        };
        NODE_READS.set(0);
        let nodes = [at(1, 0.0, &links), at(2, 4_000.0, &[])];
        let mut p = Projected::new(load_map(json!({"nodes": nodes})));
        // The inks and the words of each.
        assert_eq!(NODE_READS.replace(0), 4, "{lines} lines: in full");
        let nudge = |by: f32| DocMutation::Node(NodeOp::Nudge(Vec2::new(by, 0.0)));
        let rings = kids(
            &p.doc,
            kid(&p.doc, ident(&p.doc, 1), DocKind::Frame),
            DocKind::Ring,
        );
        let say = DocMutation::Span(SpanOp::SetText("<>".into()));
        let remove = BranchKey::new(DocKind::Ring, 0);
        let remove = DocMutatorTree::new_with(Mutator::new_structure(StructOp::Remove, remove));
        for (edit, at, step) in [
            // The inks of the one that changed, and the words of both.
            (single(DocKind::Node, nudge(10.0)), ident(&p.doc, 1), "one moved"),
            (
                single(DocKind::Span, say),
                kid(&p.doc, rings[0], DocKind::Span),
                "a ring's text",
            ),
            (remove, rings[1], "a ring removed"),
        ] {
            NODE_READS.set(0);
            p.apply(request(edit, vec![at], step)).unwrap();
            assert_eq!(NODE_READS.get(), 3, "{lines} lines: {step}");
            p.check().unwrap();
        }
    }
}
