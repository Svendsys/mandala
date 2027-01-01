// SPDX-License-Identifier: MPL-2.0

//! Where a far voice goes (#427): out of the node on the side of the one
//! it names, clear of what its texts would be read against, and on one
//! mark for two nodes that nearly touch. Read from the drawn runs, and
//! held to a full projection by the oracle after every edit, since a voice
//! follows what is round it, at its node and elsewhere.

use glam::Vec2;
use serde_json::{json, Value};

use crate::arena::NodeId;
use crate::document::element::DocKind;
use crate::document::format::load;
use crate::document::mutation::compose;
use crate::document::mutation::ops::{DocMutation, NodeOp, PathOp};
use crate::document::tests::writer_support::{request, single};
use crate::document::writer::EditRequest;
use crate::flow::Rect;
use crate::gfx_structs::run::RunShape;
use crate::projection::behind::meet;
use crate::projection::stages::glyph_ink;
use crate::projection::state::UnitBody;
use crate::projection::tests::layout_tests::lay;
use crate::projection::tests::maps::{ident, kid, kids, load_map, merged, node, text_section};
use crate::projection::tests::support::Projected;
use crate::projection::tests::voice_tests::{aside, edit, line, link, nearest, pair, voices, Voice};
use crate::projection::voice::{LINE_AIR, LOOKED, MOST_ELSEWHERE};
use crate::projection::Layer;
use crate::util::test_faces::any_face;

/// The link of the node numbered `id`.
fn link_of(p: &Projected, id: u32) -> NodeId {
    kid(&p.doc, ident(&p.doc, id), DocKind::Link)
}

/// The boxes of the texts `voice` draws.
fn texts(voice: &Voice) -> Vec<Rect> {
    voice.boxes().split_off(voice.beats.len())
}

/// The size of the glyphs of [`company`]'s lines.
const SIZE: f32 = 20.0;

/// `boxes` with the air the texts of [`company`]'s voices wish for from a
/// line drawn whole.
fn aired(boxes: &[Rect]) -> Vec<Rect> {
    boxes.iter().map(|r| r.grown(LINE_AIR * SIZE)).collect()
}

/// The point where the way from the center of `r` toward `dir`, of length
/// 1, leaves it, a rectangle or an ellipse as wide and as high.
fn way_out(r: Rect, dir: Vec2, ellipse: bool) -> Vec2 {
    let share = dir.abs() / (0.5 * r.size);
    let past = if ellipse {
        share.length()
    } else {
        share.max_element()
    };
    r.center() + dir / past
}

/// **A voice faces the node it names** (B64.3): the way from its node's
/// center to the other's leaves the outline where it starts, all the way
/// round, of a rectangle and of an ellipse, and its trail lies along that
/// way. Of a line whose anchors are set it starts at the middle of the side
/// they name, wherever the other node is.
///
/// Controls, each seen red: a voice bound to its line's side; a set anchor
/// read as `auto`.
#[test]
fn test_voice_faces_the_node_it_names() {
    let dressed = json!({"size": 20.0, "straight": true, "spans": [{"text": "■"}]});
    for (shape, step) in [("rectangle", 0), ("ellipse", 0), ("rectangle", 1), ("ellipse", 1)] {
        let set = step == 1;
        let anchors = if set { ["left", "left"] } else { ["auto", "auto"] };
        let mut map = pair(
            Vec2::new(2_000.0, 0.0),
            0.0,
            ["one", "two"],
            merged(dressed.clone(), json!({"anchors": anchors})),
        );
        map["nodes"][0]["shape"] = match shape {
            "ellipse" => json!(shape),
            _ => json!({"rectangle": {"radius": 0}}),
        };
        map["nodes"][0]["min_size"] = json!([260.0, 110.0]);
        let mut p = Projected::new(load_map(map));
        let path = link(&p);
        let own = p.projector.node_rect(ident(&p.doc, 1)).unwrap();
        for degrees in (0..360).step_by(20) {
            let dir = Vec2::from_angle((degrees as f32).to_radians());
            let size = p.projector.node_rect(ident(&p.doc, 2)).unwrap().size;
            let at = own.center() + 2_000.0 * dir - 0.5 * size;
            edit(&mut p, 2, NodeOp::SetPosition(at));
            let start = line(&p, path).far.as_ref().expect("far").own[0].point;
            let want = match set {
                true => Vec2::new(own.origin.x, own.center().y),
                false => way_out(own, dir, shape == "ellipse"),
            };
            assert!(
                start.distance(want) < 1.0,
                "{shape} {degrees}, set {set}: at {start}, not {want}"
            );
            if !set {
                let beats = &voices(&p, path)[0].beats;
                assert!(beats.len() >= 7, "a whole trail");
                for (beat, _) in beats {
                    let off = (beat.center() - own.center()).perp_dot(dir).abs();
                    assert!(off < 6.0, "{shape} {degrees}: a beat {off} off the way");
                }
            }
        }
    }
}

/// Node 1 with a far line to node 2, 2,000 to its right; node 3, ringed,
/// and node 4, whose far line leads down to node 5, both far from node 1;
/// and node 6, node 3's parent, and node 7, alone.
fn company() -> Value {
    let far = |to: u32| {
        json!({"links": [{"to": to, "size": SIZE, "spacing": 4.0, "far": true,
        "label": {"spans": [{"text": "and"}]}}]})
    };
    let ring = json!({"frame": {"fit": "repeat", "rings": [{"size": 0.1, "spans": [{"text": "■ "}]}]}});
    let said = |at: [f32; 2], text: &str| json!({"position": at, "sections": [text_section(text)]});
    json!({"nodes": [
        node(1, None, merged(said([0.0, 0.0], "one"), far(2))),
        node(2, None, said([2_000.0, 0.0], "a time to break down")),
        node(6, None, said([0.0, 3_000.0], "six")),
        node(3, Some(6), merged(said([0.0, 1_500.0], "three"), ring)),
        node(4, None, merged(said([700.0, -1_500.0], "four"), far(5))),
        node(5, None, said([700.0, 3_000.0], "a time to cast away")),
        node(7, None, said([-900.0, 3_000.0], "seven")),
    ]})
}

/// Put the center of the node numbered `id` at `at`.
fn put(p: &mut Projected, id: u32, at: Vec2) {
    let size = p.projector.node_rect(ident(&p.doc, id)).expect("placed").size;
    edit(p, id, NodeOp::SetPosition(at - 0.5 * size));
}

/// **A voice's texts keep clear of what they would be read against**
/// (B64.5): node 3 dragged across the words and the label of node 1's
/// voice, its rings with it, has them whole and beside it at each step; and
/// so has node 4, for the texts of its own voice. Once they are gone, the
/// voice is where it was.
///
/// Controls, each seen red: the regions of other nodes not looked for; the
/// places of voices elsewhere not looked for.
#[test]
fn test_voice_texts_keep_clear_of_nodes_and_of_voices_elsewhere() {
    let mut p = Projected::new(load_map(company()));
    let (path, other) = (link(&p), link_of(&p, 4));
    let alone = voices(&p, path)[0].clone();
    assert!(!aside(&p, path, 0), "alone, its own way");
    let words = alone.words.as_ref().expect("its words").1.center();
    let (mut turned, three) = (0, ident(&p.doc, 3));
    for step in -8..=8 {
        put(&mut p, 3, words + Vec2::new(8.0, 5.0 * step as f32));
        let now = voices(&p, path)[0].clone();
        assert_eq!((texts(&now).len(), now.said()), (2, alone.said()), "both, whole");
        let ringed = p.projector.reach(three).expect("ringed");
        let air = nearest(&texts(&now), &[ringed]);
        assert!(air > 6.0, "{step}: {air} off the node and its rings");
        turned += usize::from(aside(&p, path, 0));
    }
    assert!(turned > 8, "precondition: it was in the way: {turned}");
    put(&mut p, 3, Vec2::new(0.0, 1_500.0));
    assert_eq!(voices(&p, path)[0].beats, alone.beats, "back in its place");

    let down = voices(&p, other)[0].words.as_ref().expect("its words").1.center();
    let from = p.projector.node_rect(ident(&p.doc, 4)).unwrap().center();
    let mut turned = 0;
    for step in -4..=4 {
        put(
            &mut p,
            4,
            from + words - down + Vec2::new(12.0 * step as f32, 0.0),
        );
        let [a, b] = [path, other].map(|path| texts(&voices(&p, path)[0]));
        assert_eq!((a.len(), b.len()), (2, 2), "{step}: both whole");
        assert!(nearest(&a, &b) > 0.0, "{step}: apart, {}", nearest(&a, &b));
        turned += usize::from(aside(&p, path, 0) || aside(&p, other, 0));
    }
    assert!(turned > 5, "precondition: they were in the way: {turned}");
    put(&mut p, 4, from);
    assert_eq!(voices(&p, path)[0].beats, alone.beats, "back in its place");
}

/// Node 5 of [`company`] with a shorter name, for [`face`].
fn short() -> Value {
    let at = json!({"position": [-3_000.0, 0.0], "sections": [text_section("a time")]});
    node(5, None, at)
}

/// Turn the voice of node 4 of a [`company`] with [`short`] to the left, on
/// node 1's row, its words over the end of those of node 1's voice. It is
/// the shorter, so node 1's gives way to it.
fn face(p: &mut Projected) {
    let (path, other) = (link(p), link_of(p, 4));
    let words = |p: &Projected, path| voices(p, path)[0].words.as_ref().expect("its words").1;
    let center = |p: &Projected, id| p.projector.node_rect(ident(&p.doc, id)).unwrap().center();
    let (one, from, row) = (words(p, path), center(p, 4).x, center(p, 1).y);
    put(p, 5, Vec2::new(-3_000.0, row));
    put(p, 4, Vec2::new(from, row));
    let four = words(p, other);
    let onto = one.max().x - 15.0 - four.origin.x;
    put(p, 4, Vec2::new(from + onto, row));
}

/// **A trail keeps clear of a voice elsewhere too** (#453): node 4, whose
/// voice leads down, put so that the middle of it lies on the row of node
/// 1's, and dragged along it. At each step nothing of the one meets
/// anything of the other, and where they would have, one alone has gone
/// aside. Both are as in a full projection.
///
/// Controls, each seen red: the trails left out of what two voices meet by;
/// of two that meet, both going aside.
#[test]
fn test_voice_trails_keep_clear_of_voices_elsewhere() {
    let mut p = Projected::new(load_map(company()));
    let (path, other) = (link(&p), link_of(&p, 4));
    let boxes = |p: &Projected, path| voices(p, path)[0].boxes();
    let (one, four) = (boxes(&p, path), boxes(&p, other));
    let of = |boxes: &[Rect]| boxes.iter().copied().reduce(|a, b| a.union(&b)).expect("drawn");
    let from = p.projector.node_rect(ident(&p.doc, 4)).unwrap().center();
    let (middle, row) = (of(&four).center(), of(&one));
    let (mut by_trail, mut moved) = (0, [0, 0]);
    for i in 0..12 {
        let to = Vec2::new(row.origin.x + row.size.x * i as f32 / 11.0, row.center().y) - middle;
        put(&mut p, 4, from + to);
        let onto: Vec<Rect> = four.iter().map(|r| Rect::new(r.origin + to, r.size)).collect();
        let (a, b) = (boxes(&p, path), boxes(&p, other));
        assert!(nearest(&a, &b) > 2.0, "{i}: apart, {}", nearest(&a, &b));
        let gone = [aside(&p, path, 0), aside(&p, other, 0)];
        if nearest(&one, &onto) <= 0.0 {
            assert!(gone[0] != gone[1], "{i}: one alone goes aside: {gone:?}");
            let (a, b) = (one.len() - 2, onto.len() - 2);
            by_trail += usize::from(nearest(&one[a..], &onto[b..]) > 0.0);
            moved[usize::from(gone[1])] += 1;
        }
    }
    assert!(by_trail > 4, "precondition: their trails met alone: {by_trail}");
    assert!(
        moved[0] > 0 && moved[1] > 0,
        "precondition: each was the one: {moved:?}"
    );
}

/// Nodes 1 to `count`, each `step` below the one before, and as many to
/// their right, each with a voice whose words are in the way of the next
/// one's.
fn stacked(count: u32, step: f32) -> Value {
    let row = |i: u32| {
        let link = json!({"to": 1_001 + i, "size": 28.0, "spacing": 6.0, "far": true});
        let at = json!({"position": [0.0, step * i as f32], "min_size": [60.0, 12.0]});
        node(1 + i, None, merged(at, json!({"links": [link]})))
    };
    let other = |i: u32| {
        let at = json!({"position": [3_000.0, step * i as f32], "min_size": [60.0, 12.0]});
        let text = json!({"sections": [text_section("a time to keep")]});
        node(1_001 + i, None, merged(at, text))
    };
    let nodes: Vec<Value> = (0..count).map(row).chain((0..count).map(other)).collect();
    json!({"nodes": nodes})
}

/// **Where voices go does not hang on the file** (#453): the same nodes the
/// other way round, where the voices of two meet and where those of three
/// do, each as long as the next, draw the same voices.
///
/// Control, seen red: of two voices that meet, the one of the earlier line
/// staying.
#[test]
fn test_voices_go_to_the_same_places_in_any_order_of_the_file() {
    let mut met = company();
    met["nodes"][4]["position"] = json!([250.0, -110.0]);
    // A parent comes before its children, which would hold the order.
    met["nodes"][3].as_object_mut().unwrap().remove("parent");
    for (map, ids) in [(met, [1, 4].as_slice()), (stacked(3, 20.0), &[1, 2, 3])] {
        let drawn = |turned: bool| {
            let mut map = map.clone();
            if turned {
                map["nodes"].as_array_mut().unwrap().reverse();
            }
            let p = Projected::new(load_map(map));
            let paths: Vec<NodeId> = ids.iter().map(|&id| link_of(&p, id)).collect();
            assert!(
                paths.iter().any(|&path| aside(&p, path, 0)),
                "precondition: they meet"
            );
            let boxes = |&path: &NodeId| voices(&p, path)[0].boxes();
            paths.iter().map(boxes).collect::<Vec<_>>()
        };
        assert!(drawn(false) == drawn(true), "{ids:?}: the same");
    }
}

/// **A voice that gives way goes where it reads best** (#453): node 1's
/// gives way to node 4's to one side of its row, and to the other where on
/// the first a node would hide some of its trail, a line drawn whole would
/// cross it, or one voice has given its place up that may come back by.
///
/// Controls, each seen red by the one it names: what a node hides of a
/// trail not asked; the lines near a trail not; the places given up not.
#[test]
fn test_voice_gives_way_to_the_side_where_it_reads_best() {
    let mut map = company();
    let nodes = map["nodes"].as_array_mut().unwrap();
    nodes[5] = short();
    let dot = |at: [f32; 2]| json!({"position": at, "min_size": [4.0, 4.0]});
    let to = json!({"links": [{"to": 9, "size": 8.0, "straight": true}]});
    nodes.push(node(8, None, merged(dot([-4_000.0, 0.0]), to)));
    nodes.push(node(9, None, dot([-4_000.0, 300.0])));
    let far = json!({"links": [{"to": 11, "size": 16.0, "far": true}]});
    nodes.push(node(10, None, merged(dot([-5_000.0, 0.0]), far)));
    nodes.push(node(
        11,
        None,
        merged(
            dot([-5_000.0, 3_000.0]),
            json!({"sections": [text_section("a time")]}),
        ),
    ));
    nodes.push(node(
        12,
        None,
        merged(dot([-4_000.0, 600.0]), json!({"sections": [text_section("a")]})),
    ));
    let mut p = Projected::new(load_map(map));
    let path = link(&p);
    let center = |p: &Projected, id| p.projector.node_rect(ident(&p.doc, id)).unwrap().center();
    let row = center(&p, 1).y;
    face(&mut p);
    let trail = |p: &Projected| {
        assert!(aside(p, path, 0), "it gives way");
        let beats = voices(p, path)[0].beats.clone();
        beats[beats.len() / 2].0.center()
    };
    let first = trail(&p);
    let side = (first.y - row).signum();
    let other_side = |p: &Projected, what: &str| {
        let now = trail(p);
        assert!((now.y - row) * side < 0.0, "{what}: to the other side, {now}");
    };
    // Clear of the label beside the middle of it, which keeps clear itself.
    let near = voices(&p, path)[0].beats[3].0.center();
    put(&mut p, 12, near);
    other_side(&p, "a node over its trail");
    put(&mut p, 12, Vec2::new(-4_000.0, 600.0));
    put(&mut p, 8, first + Vec2::new(0.0, 300.0 * side));
    put(&mut p, 9, first - Vec2::new(0.0, 3.0 * side));
    other_side(&p, "a line across its trail");
    put(&mut p, 9, Vec2::new(-4_000.0, 300.0));
    put(&mut p, 8, Vec2::new(-4_000.0, 0.0));
    assert_eq!(trail(&p), first, "back");
    // Node 10's voice leads to node 1's row from that side, over the start
    // of node 1's, which so stays for it.
    let beyond = link_of(&p, 10);
    put(&mut p, 11, Vec2::new(first.x, row - 3_000.0 * side));
    put(&mut p, 10, Vec2::new(first.x, row + 400.0 * side));
    let reach = voices(&p, beyond)[0]
        .boxes()
        .into_iter()
        .reduce(|a, b| a.union(&b))
        .unwrap();
    let length = (reach.center().y - (row + 400.0 * side)).abs() + 0.5 * reach.size.y;
    put(&mut p, 10, Vec2::new(first.x, row + length * side));
    assert!(aside(&p, beyond, 0), "precondition: it gives its place up");
    other_side(&p, "a place given up");
}

/// **Voices with no room stay** (#453): of a crowd of them where each meets
/// more at other nodes than [`MOST_ELSEWHERE`], none gives way, and node 1's,
/// which gives way to node 4's alone but would go there, stays in its own
/// place as well. Of a few, some give way, and so does node 1's.
///
/// Controls, each seen red by the one it names: as many as there are near
/// looked at; as many as there are kept clear of.
#[test]
fn test_voices_that_meet_more_than_they_keep_clear_of_stay() {
    let mut map = company();
    map["nodes"][5] = short();
    let mut p = Projected::new(load_map(map.clone()));
    let row = p.projector.node_rect(ident(&p.doc, 1)).unwrap().center().y;
    face(&mut p);
    let path = link(&p);
    assert!(aside(&p, path, 0), "precondition: it gives way");
    let beats = &voices(&p, path)[0].beats;
    let first = beats[beats.len() / 2].0.center();
    let out = (first.y - row).signum();
    for id in [4, 5] {
        let at = p.projector.node_rect(ident(&p.doc, id)).unwrap().origin;
        let held = map["nodes"].as_array_mut().unwrap();
        let held = held.iter_mut().find(|n| n["id"] == id).expect("a node");
        held["position"] = json!([at.x, at.y]);
    }
    for (count, room) in [(20, true), (MOST_ELSEWHERE as u32 + 40, false)] {
        let mut map = map.clone();
        let nodes = map["nodes"].as_array_mut().unwrap();
        for i in 0..count {
            let at = |y: f32| json!({"position": [first.x + 0.001 * i as f32, y], "min_size": [2.0, 2.0]});
            let far = json!({"links": [{"to": 1_000 + i, "size": 2.0, "far": true}]});
            nodes.push(node(100 + i, None, merged(at(first.y + 10.0 * out), far)));
            nodes.push(node(1_000 + i, None, at(first.y + 3_000.0 * out)));
        }
        let p = Projected::new(load_map(map));
        let gives = |path| line(&p, path).far.as_ref().expect("far").rounds[0].gives(0);
        let some = (0..count).any(|i| gives(link_of(&p, 100 + i)));
        assert_eq!(some, room, "{count}: as many as there are near");
        let path = link(&p);
        assert!(gives(path), "{count}, precondition: it gives way still");
        assert_eq!(
            aside(&p, path, 0),
            room,
            "{count}: as many as there are where it would go"
        );
    }
}

/// The edit `op` of the path `path`.
fn path_op(path: NodeId, op: PathOp) -> EditRequest {
    request(single(DocKind::Link, DocMutation::Path(op)), vec![path], "path")
}

/// Apply `req` and undo and redo it: the voice at the start of `path`
/// is beside its own place, or in it, as `was` says before and `now` after,
/// and the map what a full projection of it is, at each.
fn step(p: &mut Projected, path: NodeId, req: EditRequest, [was, now]: [bool; 2]) {
    let name = req.label.clone();
    assert_eq!(aside(p, path, 0), was, "{name}: before");
    p.apply(req).unwrap();
    for (way, want) in [("done", now), ("undone", was), ("redone", now)] {
        match way {
            "undone" => assert!(p.doc.undo().is_some()),
            "redone" => assert!(p.doc.redo().is_some()),
            _ => {}
        }
        p.sync_and_discard();
        p.check().unwrap_or_else(|e| panic!("{name}, {way}: {e}"));
        assert_eq!(aside(p, path, 0), want, "{name}, {way}: aside");
    }
}

/// **A voice follows what changes elsewhere, in place**: the node its
/// texts keep clear of folded away and shown, hidden, given another parent
/// and deleted, and the voice there made by `far` and unmade, or by the
/// length limit, each undone and redone. At every step the map is what a
/// full projection of it is, and node 1's voice is in its own place with
/// nothing in its way, and beside what is.
///
/// Controls, each seen red by the oracle: a voice not leaned again where a
/// region it looked at changed; nor where the place of one elsewhere did.
#[test]
fn test_voice_follows_what_changes_elsewhere() {
    let mut p = Projected::new(load_map(company()));
    let (path, other) = (link(&p), link_of(&p, 4));
    let words = |p: &Projected, path| voices(p, path)[0].words.as_ref().expect("its words").1.center();
    let (own, down) = (words(&p, path), words(&p, other));
    let wide = |path| voices(&p, path)[0].words.as_ref().expect("its words").1.size.x;
    let (one, four) = (wide(path), wide(other));
    let from = p.projector.node_rect(ident(&p.doc, 4)).unwrap().center();
    let on = |p: &Projected, id: u32, op: NodeOp, name: &'static str| {
        request(
            single(DocKind::Node, DocMutation::Node(op)),
            vec![ident(&p.doc, id)],
            name,
        )
    };
    // Node 3 on the words, and back again every way there is.
    let size = p.projector.node_rect(ident(&p.doc, 3)).unwrap().size;
    let onto = on(&p, 3, NodeOp::SetPosition(own - 0.5 * size), "moved onto it");
    step(&mut p, path, onto, [false, true]);
    for (id, op, name, now) in [
        (6, NodeOp::SetFolded(true), "folded away", false),
        (6, NodeOp::SetFolded(false), "unfolded", true),
        (3, NodeOp::SetHidden(true), "hidden", false),
        (3, NodeOp::SetHidden(false), "shown", true),
    ] {
        let req = on(&p, id, op, name);
        step(&mut p, path, req, [!now, now]);
    }
    let (three, seven) = (ident(&p.doc, 3), ident(&p.doc, 7));
    let steps = compose::reparent(&p.doc, &[three], seven).unwrap();
    step(
        &mut p,
        path,
        EditRequest::new(steps, "given another parent"),
        [true, true],
    );
    let steps = compose::delete(&p.doc, &[three]).unwrap();
    step(&mut p, path, EditRequest::new(steps, "deleted"), [true, false]);
    // The voice of node 4 there, by choice and by the length limit: its
    // words over the end of node 1's, for its line, drawn whole, is to run
    // clear of them.
    let size = p.projector.node_rect(ident(&p.doc, 4)).unwrap().size;
    let beside = Vec2::new(0.5 * one + 0.25 * four, 0.0);
    let at = from + own + beside - down - 0.5 * size;
    let onto = on(&p, 4, NodeOp::SetPosition(at), "its voice moved onto it");
    step(&mut p, path, onto, [false, true]);
    step(&mut p, path, path_op(other, PathOp::SetFar(false)), [true, false]);
    step(&mut p, path, path_op(other, PathOp::SetFar(true)), [false, true]);
    step(&mut p, path, path_op(other, PathOp::SetFar(false)), [true, false]);
    for (y, now) in [(60_000.0, true), (3_000.0, false)] {
        let req = on(
            &p,
            5,
            NodeOp::SetPosition(Vec2::new(700.0, y)),
            "across the limit",
        );
        step(&mut p, path, req, [!now, now]);
    }
}

/// **Where a node's voices looked hangs on no order** (#453): one node with
/// thirty voices, deleted one by one, and the box round what the others
/// looked at is the one a full projection finds, to the last bit.
///
/// Control, seen red by the oracle: the boxes joined in the order that the
/// node's lines are held in, which hangs on the edits.
#[test]
fn test_voices_of_a_node_look_at_the_same_places_after_any_edits() {
    let (ids, glyphs) = (10..40u32, "\u{2726} \u{b7} ");
    let link = |to: u32| json!({"content": glyphs, "size": 13.7, "to": to, "far": true});
    let said = |at: Vec2, id: u32| {
        let text = text_section(&format!("node {id}"));
        json!({"position": [at.x, at.y], "sections": [text]})
    };
    let links: Vec<Value> = ids.clone().map(link).collect();
    let mut nodes = vec![node(
        1,
        None,
        merged(said(Vec2::ZERO, 1), json!({"links": links})),
    )];
    for id in ids {
        let at = Vec2::from_angle(id as f32 * 0.83) * (2_000.0 + 317.3 * id as f32);
        nodes.push(node(id, None, said(at, id)));
    }
    let mut p = Projected::new(load_map(json!({ "nodes": nodes })));
    let paths = kids(&p.doc, ident(&p.doc, 1), DocKind::Link);
    assert_eq!(paths.len(), 30);
    for path in paths {
        p.apply(EditRequest::new(
            vec![compose::remove_links(vec![path])],
            "delete",
        ))
        .unwrap();
        let left = kids(&p.doc, ident(&p.doc, 1), DocKind::Link).len();
        p.check().unwrap_or_else(|e| panic!("{left} left: {e}"));
    }
}

/// **A voice moved aside moves none far along** (B64.5, B74.7): of twenty
/// nodes over each other, each with a voice whose words are in the way of
/// the next ones', the voice of the first is written again when it is
/// moved, and none of the last third: in each round it is settled but
/// [`SETTLED`](crate::projection::voice::SETTLED) times which give way.
///
/// Control, seen red: that settled nine times.
#[test]
fn test_voice_moved_aside_moves_none_far_along() {
    let mut p = Projected::new(load_map(stacked(20, 20.0)));
    let paths: Vec<NodeId> = (1..21).map(|i| link_of(&p, i)).collect();
    let stood = paths.iter().filter(|&&path| aside(&p, path, 0)).count();
    assert!(stood >= 2, "precondition: they are in each other's way: {stood}");
    let mut written = std::collections::BTreeSet::new();
    for y in [-20.0, -60.0, -400.0, 0.0] {
        let at = vec![ident(&p.doc, 1)];
        let op = DocMutation::Node(NodeOp::SetPosition(Vec2::new(0.0, y)));
        p.doc
            .apply(
                request(single(DocKind::Node, op), at, "move"),
                crate::document::writer::ChangeSource::Action,
            )
            .unwrap();
        let changes = p.sync();
        for layer in Layer::HIT_ORDER {
            for (glyph, _) in changes.journal(layer).touched() {
                let of = p.projector.element_of(layer, glyph);
                written.extend(paths.iter().position(|path| Some(*path) == of));
            }
        }
        p.check().unwrap();
    }
    let (first, last) = (written.first(), written.last());
    assert!(
        first == Some(&0) && last.is_some_and(|&last| last < 14),
        "{written:?}"
    );
}

/// **Two nodes that nearly touch share one mark** (B64.6), in the middle
/// between what they draw, their rings and all, for a line that draws no
/// other; the voices of the other lines there keep clear of it, and both
/// its ends are found there.
///
/// Controls, each seen red: the mark left where its trail starts; each end
/// drawing its own.
#[test]
fn test_voice_of_two_nodes_that_nearly_touch_is_one_mark_between_them() {
    let ring = json!({"fit": "repeat", "rings": [{"size": 0.1, "spans": [{"text": "■ "}]}]});
    for way in [Vec2::X, Vec2::Y] {
        for ringed in [false, true] {
            let dressed = json!({"size": 20.0, "far": true, "spans": [{"text": "■"}]});
            let mut map = pair(400.0 * way, 9_000.0, ["one", "two"], dressed.clone());
            if ringed {
                map["nodes"][0]["frame"] = ring.clone();
                map["nodes"][1]["frame"] = ring.clone();
            }
            let more = merged(dressed, json!({"to": 3}));
            map["nodes"][0]["links"].as_array_mut().unwrap().push(more);
            let third = json!({"position": [3_000.0 * way.x, 3_000.0 * way.y]});
            map["nodes"].as_array_mut().unwrap().push(node(3, None, third));
            let mut p = Projected::new(load_map(map));
            let [one, two] = [1, 2].map(|n| ident(&p.doc, n));
            let [path, more] = kids(&p.doc, one, DocKind::Link)[..] else {
                panic!("two links");
            };
            let reach = |p: &Projected, id| p.projector.reach(id).expect("placed");
            let shift = p.projector.node_rect(two).unwrap().origin - reach(&p, two).origin;
            for gap in [1.0, 6.0, 15.0, 30.0] {
                let first = reach(&p, one);
                let across = (first.center() - 0.5 * reach(&p, two).size) * (Vec2::ONE - way);
                let at = (first.max() + gap) * way + across + shift;
                edit(&mut p, 2, NodeOp::SetPosition(at));
                let [a, b] = voices(&p, path);
                let name = format!("{gap} along {way}, ringed {ringed}");
                assert_eq!((a.beats.len(), b.beats.len()), (1, 0), "{name}: one mark");
                assert!(a.words.is_none() && b.words.is_none(), "{name}: no words");
                let (first, second) = (reach(&p, one), reach(&p, two));
                let middle = 0.5 * (first.max() + second.origin).dot(way);
                let mark = a.beats[0].0;
                assert!(
                    (mark.center().dot(way) - middle).abs() < 0.6,
                    "{name}: {} is not at {middle}",
                    mark.center()
                );
                let marks = p.projector.far_marks(path).expect("far");
                assert!(marks[0] == marks[1] && marks[0].distance(mark.center()) < 0.6);
                let beside = voices(&p, more)[0].boxes();
                assert!(
                    nearest(&beside, &[mark]) > 0.0,
                    "{name}: clear of the other voice"
                );
            }
            edit(&mut p, 2, NodeOp::SetPosition(400.0 * way));
            let [a, b] = voices(&p, path);
            assert!(
                a.beats.len() == b.beats.len() && a.beats.len() > 4,
                "apart, two again"
            );
        }
    }
}

/// **A node far from a hub's voices leans none of them**, and one that
/// comes among them, or goes, leans them once: counted, by how many boxes
/// round them and texts elsewhere they look at.
///
/// Control, seen red: every node with a voice leaned again on every edit.
#[test]
fn test_voices_of_a_hub_look_round_only_for_what_comes_near() {
    let links: Vec<Value> = (0..60).map(|i| json!({"to": 100 + i, "far": true})).collect();
    let hub = json!({"min_size": [300.0, 200.0], "links": links});
    let mut nodes = vec![
        node(1, None, hub),
        node(
            2,
            None,
            json!({"position": [0.0, 9_000.0], "sections": [text_section("■")]}),
        ),
    ];
    nodes.extend((0..60).map(|i| {
        let at = Vec2::from_angle(0.1 * i as f32) * 4_000.0;
        node(
            100 + i,
            None,
            json!({"position": [at.x, at.y], "sections": [text_section("a time")]}),
        )
    }));
    let mut p = Projected::new(load_map(json!({"nodes": nodes})));
    let mut looked = |at: Vec2| {
        let op = single(DocKind::Node, DocMutation::Node(NodeOp::SetPosition(at)));
        let looks = |p: &Projected| {
            let places = (p.projector.places.iter().flatten()).map(|held| held.within_tried.take());
            LOOKED.take() + places.sum::<usize>()
        };
        looks(&p);
        p.apply(request(op, vec![ident(&p.doc, 2)], "move")).unwrap();
        let count = looks(&p);
        p.check().unwrap();
        count
    };
    assert_eq!(looked(Vec2::new(0.0, 9_100.0)), 0, "far from them all");
    let near = looked(Vec2::new(420.0, 0.0));
    assert!(near > 0, "among them");
    let gone = looked(Vec2::new(0.0, 9_000.0));
    assert!(
        gone > 0 && 2 * gone < 3 * near,
        "and away: once, {gone} of {near}"
    );
    assert_eq!(looked(Vec2::new(100.0, 9_000.0)), 0, "far from them all");
}

/// `boxes`' texts, and whether a line drawn whole runs through one: its
/// glyphs' and its label's boxes, or the way between two glyphs that
/// follow each other, read from what it draws.
fn struck(p: &Projected, whole: &[NodeId], boxes: &[Rect]) -> bool {
    let meets = |a: &Rect, b: &Rect| nearest(&[*a], &[*b]) <= 0.0;
    whole.iter().any(|&path| {
        let inks = drawn(p, path);
        let on = |t: &Rect| {
            let between = |w: &[Rect]| {
                let (from, to) = (w[0].center(), w[1].center());
                let at = |i: u32| Rect::new(from.lerp(to, i as f32 / 32.0), Vec2::ZERO);
                from.distance(to) < 60.0 && (0..=32).any(|i| meets(&at(i), t))
            };
            inks.iter().any(|ink| meets(ink, t)) || inks.windows(2).any(between)
        };
        boxes.iter().any(on)
    })
}

/// Whether a glyph of `whole` lies on a beat of `voice`'s trail.
fn dotted(p: &Projected, whole: NodeId, voice: &Voice) -> bool {
    let dots = drawn(p, whole);
    voice.beats.iter().any(|(b, _)| dots.iter().any(|d| meet(d, b)))
}

/// The ink of each glyph the line `path`, drawn whole, has laid.
fn drawn(p: &Projected, path: NodeId) -> Vec<Rect> {
    let laid = &line(p, path).laid;
    let body = laid[0].as_ref().map(|run| run.shaped());
    let Some(RunShape::Path { run, placed }) = body else {
        return Vec::new();
    };
    placed.glyphs.iter().filter_map(|g| glyph_ink(run, g)).collect()
}

/// [`company`], with node 8, node 9 below it, and between them a line of
/// dots drawn whole, all far from node 1; and node 10, node 8's
/// parent, above it.
fn crossed() -> Value {
    let mut map = company();
    let dots = json!({"links": [{"to": 9, "size": 14.0, "spacing": 12.0, "straight": true,
        "spans": [{"text": "·"}]}]});
    let nodes = map["nodes"].as_array_mut().unwrap();
    let at = |x: f32, y: f32| json!({"position": [x, y], "min_size": [20.0, 20.0]});
    nodes.push(node(10, None, at(-3_000.0, -3_000.0)));
    nodes.push(node(8, Some(10), merged(at(-3_000.0, -300.0), dots)));
    nodes.push(node(9, None, at(-3_000.0, 300.0)));
    map
}

/// **No line runs through a voice's words** (B64.7): a line of dots drawn
/// whole between two nodes elsewhere, swept over the words and the label
/// of node 1's voice and slanted across them, runs through neither, nor
/// between two of its dots over either, nor, but for a place looked for in
/// vain, nearer than their air (#450), and both are whole; it is where it
/// was with no voice there, but for a dot on a beat of its trail.
///
/// Controls, each seen red: the lines not asked for; only the dots' own
/// ink asked for; no air asked for.
#[test]
fn test_voice_no_line_runs_through_its_words() {
    let mut p = Projected::new(load_map(crossed()));
    let (path, whole) = (link(&p), link_of(&p, 8));
    let alone = voices(&p, path)[0].clone();
    let own = texts(&alone);
    let words = alone.words.as_ref().expect("its words").1;
    let (mut turned, mut stood, mut close) = (0, 0, 0);
    for slant in [0.0, 90.0] {
        for step in -10..=10 {
            let x = words.center().x + 0.12 * step as f32 * words.size.x;
            put(&mut p, 8, Vec2::new(x - slant, -300.0 + step as f32));
            put(&mut p, 9, Vec2::new(x + slant, 300.0 + step as f32));
            let now = voices(&p, path)[0].clone();
            let name = format!("{step}, slanted {slant}");
            assert_eq!(
                (texts(&now).len(), now.said()),
                (2, alone.said()),
                "{name}: whole"
            );
            let near = aired(&texts(&now));
            assert!(!struck(&p, &[whole], &texts(&now)), "{name}: struck out");
            close += usize::from(struck(&p, &[whole], &near));
            let was = struck(&p, &[whole], &aired(&own));
            assert!(
                was || dotted(&p, whole, &alone) || !aside(&p, path, 0),
                "{name}: moved for nothing"
            );
            (turned, stood) = (turned + usize::from(was), stood + usize::from(!was));
        }
    }
    assert!(
        turned > 15 && stood > 5,
        "precondition: {turned} in the way, {stood} not"
    );
    // The air is a wish: one place of all may be looked for in vain.
    assert!(close <= 1, "nearer than their air: {close} times");
}

/// **A trail crosses a line between its glyphs** (#450): a line of dots
/// drawn whole, moved along itself under a voice's trail in small steps,
/// has none of its dots on a beat: the voice gives way by no more than a
/// glyph's size for one, and is where it was where the beats pass between.
///
/// Controls, each seen red: the beats not asked for (a dot on a dot, as
/// `family` had where Ruth's voice to Boaz crosses Benjamin's line); the way
/// between two dots counted as a dot.
#[test]
fn test_voice_trail_crosses_a_line_between_its_glyphs() {
    let mut p = Projected::new(load_map(crossed()));
    let (path, whole) = (link(&p), link_of(&p, 8));
    let alone = voices(&p, path)[0].clone();
    let beat = alone.beats[2].0.center();
    let mut met = 0;
    for step in 0..24 {
        let along = Vec2::new(0.0, step as f32);
        put(&mut p, 8, beat - Vec2::new(0.0, 300.0) + along);
        put(&mut p, 9, beat + Vec2::new(0.0, 300.0) + along);
        let now = voices(&p, path)[0].clone();
        assert!(!dotted(&p, whole, &now), "{step}: a dot on a dot");
        let moved = now.beats[0].0.center().distance(alone.beats[0].0.center());
        if dotted(&p, whole, &alone) {
            assert!(moved <= SIZE, "{step}: {moved} aside");
            met += 1;
        } else {
            assert_eq!(now.beats, alone.beats, "{step}: a trail may cross it");
        }
    }
    assert!((4..20).contains(&met), "precondition: {met} times in its way");
}

/// **It is the weakest of what words keep clear of** (B64.7): with lines
/// everywhere but on the place of node 1's voice, a node put on that
/// place, or the words of a voice elsewhere, sends its texts over the
/// lines, or nearer them than it wishes, whole and clear of what is there.
///
/// Controls, each seen red: a line counted as much as a node; a text laid
/// over a line left out.
#[test]
fn test_voice_crosses_a_line_before_a_node_or_other_words() {
    let bare = Projected::new(load_map(company()));
    let own = texts(&voices(&bare, link(&bare))[0]);
    let of = own.iter().skip(1).fold(own[0], |a, b| a.union(b));
    let air = 3.0 + LINE_AIR * SIZE;
    let free = of.origin.y - air..of.origin.y + of.size.y + air;
    let mut map = company();
    let nodes = map["nodes"].as_array_mut().unwrap();
    nodes[5] = short();
    let mut rows = Vec::new();
    for i in 0..60 {
        let y = -300.0 + 10.0 * i as f32;
        if free.contains(&(y + 2.0)) {
            continue;
        }
        let at = |x: f32| json!({"position": [x, y], "min_size": [4.0, 4.0]});
        let to = json!({"links": [{"to": 200 + i, "size": 8.0, "straight": true}]});
        nodes.push(node(100 + i, None, merged(at(-400.0), to)));
        nodes.push(node(200 + i, None, at(500.0)));
        rows.push(100 + i);
    }
    let mut p = Projected::new(load_map(map));
    let whole: Vec<NodeId> = rows.iter().map(|&i| link_of(&p, i)).collect();
    let (path, other) = (link(&p), link_of(&p, 4));
    let alone = voices(&p, path)[0].clone();
    assert!(
        texts(&alone) == own && !struck(&p, &whole, &aired(&own)),
        "precondition: no line on its own place"
    );
    let words = alone.words.as_ref().expect("its words").1.center();
    let size = p.projector.node_rect(ident(&p.doc, 3)).unwrap().size;
    put(&mut p, 3, words - 0.5 * size);
    let ringed = p.projector.reach(ident(&p.doc, 3)).expect("ringed");
    let now = texts(&voices(&p, path)[0]);
    assert!(
        now.len() == 2 && nearest(&now, &[ringed]) > 6.0,
        "clear of the node"
    );
    assert!(struck(&p, &whole, &now), "over a line for it");
    put(&mut p, 3, Vec2::new(0.0, 1_500.0));
    face(&mut p);
    let [a, b] = [path, other].map(|path| texts(&voices(&p, path)[0]));
    assert!(
        a.len() == 2 && b.len() == 2 && nearest(&a, &b) > 0.0,
        "clear of the words"
    );
    assert!(struck(&p, &whole, &aired(&a)), "by a line for them");
}

/// **A voice follows a line elsewhere, in place** (B64.7): one drawn whole
/// moved onto its words, hidden, folded away, faded out, deleted, turned
/// far by choice and by the length limit, each and its reverse undone and
/// redone. At every step the map is what a full projection of it is.
///
/// Controls, each seen red by the oracle: a voice not leaned again where a
/// line it looked at changed; a line that turned far, and one no longer
/// drawn, kept where it was.
#[test]
fn test_voice_follows_a_line_that_changes_elsewhere() {
    let mut p = Projected::new(load_map(crossed()));
    let (path, whole) = (link(&p), link_of(&p, 8));
    let words = voices(&p, path)[0].words.as_ref().expect("its words").1.center();
    let on = |p: &Projected, id: u32, op: NodeOp, name: &'static str| {
        let to = vec![ident(&p.doc, id)];
        request(single(DocKind::Node, DocMutation::Node(op)), to, name)
    };
    let at = |x: f32, y: f32| NodeOp::SetPosition(Vec2::new(x, y));
    put(&mut p, 9, words + Vec2::new(0.0, 300.0));
    let above = words - Vec2::new(10.0, 310.0);
    let onto = on(&p, 8, at(above.x, above.y), "moved onto them");
    step(&mut p, path, onto, [false, true]);
    for (id, op, name, now) in [
        (10, NodeOp::SetFolded(true), "folded away", false),
        (10, NodeOp::SetFolded(false), "unfolded", true),
        (9, NodeOp::SetHidden(true), "its end hidden", false),
        (9, NodeOp::SetHidden(false), "shown", true),
        (8, NodeOp::SetOpacity(0.0), "faded out", false),
        (8, NodeOp::SetOpacity(1.0), "faded in", true),
        (9, at(words.x, 90_000.0), "past the limit", false),
        (9, at(words.x, 300.0), "within it", true),
        (8, at(-3_000.0, -300.0), "moved off them", false),
        (8, at(above.x, above.y), "moved back", true),
    ] {
        let req = on(&p, id, op, name);
        step(&mut p, path, req, [!now, now]);
    }
    step(&mut p, path, path_op(whole, PathOp::SetFar(true)), [true, false]);
    step(&mut p, path, path_op(whole, PathOp::SetFar(false)), [false, true]);
    let steps = compose::delete(&p.doc, &[ident(&p.doc, 8)]).unwrap();
    step(&mut p, path, EditRequest::new(steps, "deleted"), [true, false]);
}

/// **A voice in a crowd of lines asks no more than it is let**: with 3,000
/// lines through every place of its words it tries no more of them than
/// with 1,500, some 64,000 boxes, where every way it has would be more than
/// that many times over; and a line far from it moved asks nothing.
///
/// Control, seen red: what is held at the texts asked about not charged.
#[test]
fn test_voice_in_a_crowd_of_lines_asks_within_its_bound() {
    let crowd = |lines: usize| {
        let mut map = crossed();
        let nodes = map["nodes"].as_array_mut().unwrap();
        for i in 0..60 {
            let at = |x: f32| json!({"position": [x, -300.0 + 10.0 * i as f32], "min_size": [4.0, 4.0]});
            let to = json!({"to": 200 + i, "size": 8.0, "straight": true});
            let links = json!({"links": vec![to; lines / 60]});
            nodes.push(node(100 + i, None, merged(at(-400.0), links)));
            nodes.push(node(200 + i, None, at(500.0)));
        }
        let mut p = Projected::new(load_map(map));
        p.projector.whole.tried.set(0);
        put(&mut p, 3, Vec2::new(150.0, 40.0));
        let tried = p.projector.whole.tried.take();
        put(&mut p, 8, Vec2::new(-3_000.0, -250.0));
        assert_eq!(p.projector.whole.tried.take(), 0, "far from it");
        tried
    };
    for lines in [1_500, 3_000] {
        let tried = crowd(lines);
        assert!(tried > 0, "it asks");
        assert!(tried < 80_000, "{lines} lines, {tried} tried");
    }
}

/// **What a line keeps of itself finds every box of it again**: asked about
/// small texts all over a map of lines straight and curved, of dots, of
/// letters with a gap after them and with labels, the index says what every
/// box of every line says.
///
/// Control, seen red: the box between two glyphs found from the second of
/// them alone.
#[test]
fn test_whole_lines_are_found_from_the_glyphs_kept() {
    let body = |text: &str| json!([{"text": text}]);
    let link = |to: u32, of: Value| merged(json!({"to": to}), of);
    let p = Projected::new(load_map(json!({"nodes": [
        node(1, None, json!({"position": [0.0, 0.0], "links": [
            link(2, json!({"straight": true, "label": {"spans": body("a label of it")}})),
            link(3, json!({"spans": body("ab   ")})),
            link(4, json!({"spans": body("·"), "size": 30.0})),
        ]})),
        node(2, None, json!({"position": [900.0, 500.0]})),
        node(3, None, json!({"position": [-700.0, 600.0]})),
        node(4, None, json!({"position": [100.0, 900.0]})),
    ]})));
    let (whole, boxes) = (&p.projector.whole, p.projector.whole.all_boxes());
    let mut met = [0, 0];
    for x in -350..500 {
        for y in 0..240 {
            let at = Vec2::new(2.0 * x as f32, 4.0 * y as f32);
            let text = Rect::new(at, Vec2::splat(1.0));
            let through = whole.through(text).0;
            assert_eq!(through, boxes.iter().any(|b| meet(b, &text)), "{text:?}");
            met[usize::from(through)] += 1;
        }
    }
    assert!(met.iter().all(|&n| n > 1_000), "{met:?}");
}

/// One trail across another, between the beats of both.
const ACROSS: &str = "its trail across another";

/// What of the voices of `p`'s far lines stands badly: for each, what is
/// wrong, and which line's it is.
fn badly(p: &Projected) -> Vec<(&'static str, NodeId, usize)> {
    let lines = |far: bool| {
        (p.projector.units.iter()).filter_map(move |(&id, unit)| match &unit.body {
            UnitBody::Line(line) => (line.drawn && line.far.is_some() == far).then_some(id),
            _ => None,
        })
    };
    let whole: Vec<Vec<Rect>> = lines(false).map(|id| drawn(p, id)).collect();
    let all: Vec<(NodeId, usize, Voice)> = lines(true)
        .flat_map(|id| {
            voices(p, id)
                .into_iter()
                .enumerate()
                .map(move |(k, v)| (id, k, v))
        })
        .collect();
    let ways = |beats: &[Rect]| -> Vec<[Vec2; 2]> {
        beats.windows(2).map(|w| [w[0].center(), w[1].center()]).collect()
    };
    let cross = |a: &[Rect], b: &[Rect]| {
        let over = |[p, q]: [Vec2; 2], [r, s]: [Vec2; 2]| {
            let side = |x: Vec2| (q - p).perp_dot(x - p);
            side(r) * side(s) < 0.0
        };
        let (a, b) = (ways(a), ways(b));
        a.iter().any(|a| b.iter().any(|b| over(*a, *b) && over(*b, *a)))
    };
    let beats = |v: &Voice| v.beats.iter().map(|b| b.0).collect::<Vec<Rect>>();
    let mut bad = Vec::new();
    for (i, (id, k, voice)) in all.iter().enumerate() {
        let (trail, texts) = (beats(voice), texts(voice));
        let own = line(p, *id).attach[*k].unwrap().node;
        let mut note = |what, is: bool| bad.extend(is.then_some((what, *id, *k)));
        note("no words", texts.is_empty());
        note(
            "a line across its trail",
            whole.iter().any(|line| cross(line, &trail)),
        );
        note(
            "a line through its words",
            struck(p, &lines(false).collect::<Vec<_>>(), &texts),
        );
        let hidden = |b: &Rect| p.projector.regions.any_within(*b, |n| n != own);
        note("its trail behind a node", trail.iter().any(hidden));
        note("its words over a node", texts.iter().any(hidden));
        for (_, _, other) in &all[i + 1..] {
            let boxes = other.boxes();
            note(
                "its words over a voice",
                texts.iter().any(|t| boxes.iter().any(|b| meet(t, b))),
            );
            note(
                "its trail over a voice's words",
                self::texts(other)
                    .iter()
                    .any(|t| trail.iter().any(|b| meet(t, b))),
            );
            note(ACROSS, cross(&trail, &beats(other)));
        }
    }
    bad
}

/// **A voice goes round the lines of a fan** (B74.7, #453), however far or
/// steep its trail then is: on the shipped maps with far lines, as loaded
/// and after a layout that stands their nodes close together, no voice runs
/// across a line drawn whole, through or behind a node, or into another's
/// words, and no line runs through its words. As loaded no trail runs
/// across another either; in the cascade two do, between each other's
/// beats, where no free place is left.
///
/// Controls, each seen red: a line of a fan passed between its glyphs, as
/// one on its own may be; a voice that gives way free to cross a line; one
/// that gives way but once.
#[test]
fn test_voice_goes_round_a_fan() {
    let _faces = any_face();
    for (name, map, left) in [
        (
            "orchard",
            include_str!("../../../../../maps/demos/orchard.mandala.json"),
            2,
        ),
        (
            "family",
            include_str!("../../../../../maps/demos/family.mandala.json"),
            0,
        ),
    ] {
        let mut p = Projected::new(load(map).expect("it loads"));
        assert_eq!(badly(&p), [], "{name} as loaded");
        lay(&mut p, "cascade", 1, false);
        let (across, bad): (Vec<_>, Vec<_>) = badly(&p).into_iter().partition(|(what, ..)| *what == ACROSS);
        assert_eq!(bad, [], "{name} cascaded");
        assert!(across.len() <= left, "{name} cascaded: {across:?}");
    }
}

/// **No trail goes behind a node** (B74.7) where there is a way round it: a
/// small one lies in a voice's way, as near as its first beats and as far as
/// its last, and its words would stand past it on their own.
///
/// Control, seen red: a beat behind a node passed over.
#[test]
fn test_voice_trail_goes_behind_no_node() {
    let far = json!({"size": 20.0, "far": true});
    for (x, clear) in [(90.0, true), (130.0, true), (900.0, false)] {
        let mut map = pair(Vec2::new(3_000.0, 0.0), 9_000.0, ["one", "two"], far.clone());
        let small = json!({"position": [x, 0.0], "sections": [text_section("x")]});
        map["nodes"].as_array_mut().unwrap().push(node(3, None, small));
        let p = Projected::new(load_map(map));
        assert_eq!(badly(&p), [], "a node at {x}");
        assert_eq!(aside(&p, link(&p), 0), clear, "a node at {x}: it goes round it");
    }
}
