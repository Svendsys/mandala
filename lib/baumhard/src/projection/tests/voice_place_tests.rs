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
use crate::document::mutation::compose;
use crate::document::mutation::ops::{DocMutation, NodeOp, PathOp};
use crate::document::tests::writer_support::{request, single};
use crate::document::writer::EditRequest;
use crate::flow::Rect;
use crate::projection::tests::maps::{ident, kid, kids, load_map, merged, node, text_section};
use crate::projection::tests::support::Projected;
use crate::projection::tests::voice_tests::{aside, edit, line, link, nearest, pair, voices, Voice};
use crate::projection::voice::LOOKED;
use crate::projection::Layer;

/// The link of the node numbered `id`.
fn link_of(p: &Projected, id: u32) -> NodeId {
    kid(&p.doc, ident(&p.doc, id), DocKind::Link)
}

/// The boxes of the texts `voice` draws.
fn texts(voice: &Voice) -> Vec<Rect> {
    voice.boxes().split_off(voice.beats.len())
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
        json!({"links": [{"to": to, "size": 20.0, "spacing": 4.0, "far": true,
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
/// texts of voices elsewhere not looked for.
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

/// The edit `op` of the path `path`.
fn path_op(path: NodeId, op: PathOp) -> EditRequest {
    request(single(DocKind::Link, DocMutation::Path(op)), vec![path], "path")
}

/// **A voice follows what changes elsewhere, in place**: the node its
/// texts keep clear of folded away and shown, hidden, given another parent
/// and deleted, and the voice there made by `far` and unmade, or by the
/// length limit, each undone and redone. At every step the map is what a
/// full projection of it is, and node 1's voice is in its own place with
/// nothing in its way, and beside what is.
///
/// Controls, each seen red by the oracle: a voice not leaned again where a
/// region it looked at changed; nor where the texts of one elsewhere did.
#[test]
fn test_voice_follows_what_changes_elsewhere() {
    let mut p = Projected::new(load_map(company()));
    let (path, other) = (link(&p), link_of(&p, 4));
    let words = |p: &Projected, path| voices(p, path)[0].words.as_ref().expect("its words").1.center();
    let (own, down) = (words(&p, path), words(&p, other));
    let from = p.projector.node_rect(ident(&p.doc, 4)).unwrap().center();
    let step = |p: &mut Projected, req: EditRequest, [was, now]: [bool; 2]| {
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
    };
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
    step(&mut p, onto, [false, true]);
    for (id, op, name, now) in [
        (6, NodeOp::SetFolded(true), "folded away", false),
        (6, NodeOp::SetFolded(false), "unfolded", true),
        (3, NodeOp::SetHidden(true), "hidden", false),
        (3, NodeOp::SetHidden(false), "shown", true),
    ] {
        let req = on(&p, id, op, name);
        step(&mut p, req, [!now, now]);
    }
    let (three, seven) = (ident(&p.doc, 3), ident(&p.doc, 7));
    let steps = compose::reparent(&p.doc, &[three], seven).unwrap();
    step(
        &mut p,
        EditRequest::new(steps, "given another parent"),
        [true, true],
    );
    let steps = compose::delete(&p.doc, &[three]).unwrap();
    step(&mut p, EditRequest::new(steps, "deleted"), [true, false]);
    // The voice of node 4 there, by choice and by the length limit.
    let size = p.projector.node_rect(ident(&p.doc, 4)).unwrap().size;
    let at = from + own - down - 0.5 * size;
    let onto = on(&p, 4, NodeOp::SetPosition(at), "its voice moved onto it");
    step(&mut p, onto, [false, true]);
    step(&mut p, path_op(other, PathOp::SetFar(false)), [true, false]);
    step(&mut p, path_op(other, PathOp::SetFar(true)), [false, true]);
    step(&mut p, path_op(other, PathOp::SetFar(false)), [true, false]);
    for (y, now) in [(60_000.0, true), (3_000.0, false)] {
        let req = on(
            &p,
            5,
            NodeOp::SetPosition(Vec2::new(700.0, y)),
            "across the limit",
        );
        step(&mut p, req, [!now, now]);
    }
}

/// **A voice moved aside moves none past its neighbors** (B64.5): of three
/// nodes over each other, each with a voice whose words are in the way of
/// the next one's, the voices of the first two are written again when the
/// first is moved, and the third's is not: a voice keeps clear of the place another
/// would take with nothing in its way, not of the one it ends up in.
///
/// Control, seen red: the place each was leaned to kept in place of the
/// one it would take.
#[test]
fn test_voice_moved_aside_moves_none_past_its_neighbors() {
    let row = |i: u32| {
        node(
            1 + i,
            None,
            json!({"position": [0.0, 20.0 * i as f32], "min_size": [60.0, 12.0],
            "links": [{"to": 11 + i, "size": 28.0, "spacing": 6.0, "far": true}]}),
        )
    };
    let other = |i: u32| {
        node(
            11 + i,
            None,
            json!({"position": [3_000.0, 20.0 * i as f32], "min_size": [60.0, 12.0],
            "sections": [text_section("a time to keep")]}),
        )
    };
    let nodes: Vec<Value> = (0..3).map(row).chain((0..3).map(other)).collect();
    let mut p = Projected::new(load_map(json!({"nodes": nodes})));
    let paths: Vec<NodeId> = (1..4).map(|i| link_of(&p, i)).collect();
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
    assert_eq!(Vec::from_iter(written), [0, 1], "itself and its neighbor");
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
            let stills = p.projector.stills.iter().map(|held| held.within_tried.take());
            LOOKED.take() + stills.sum::<usize>()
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
