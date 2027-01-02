// SPDX-License-Identifier: MPL-2.0

//! A line pushes the others of its fan aside in proportion to its opacity
//! (#453): nothing jumps while a node fades in beside them.

use std::collections::BTreeMap;

use glam::Vec2;
use serde_json::{json, Value};

use crate::document::element::DocKind;
use crate::document::ids::NodeIdent;
use crate::document::mutation::ops::{DocMutation, NodeOp};
use crate::document::tests::writer_support::{self, request, single};
use crate::document::values::Anchor;
use crate::projection::fade::{together, Levels};
use crate::projection::tests::maps::{ident, load_map, merged, node};
use crate::projection::tests::side_by_side_tests;
use crate::projection::tests::support::Projected;
use crate::projection::tests::toward_tests::{beside, lined, row, row_map, shipped, way};

/// Applies `op` to the node `id` of the map.
fn set(p: &mut Projected, id: u32, op: NodeOp) {
    let node = ident(&p.doc, id);
    let mutation = single(DocKind::Node, DocMutation::Node(op));
    p.apply(request(mutation, vec![node], "fade")).unwrap();
}

/// A line, by the node that holds it and those it starts and ends at.
type Line = [NodeIdent; 3];

/// The ways of the lines one node holds between the same two, and where their
/// labels are.
type Ways = BTreeMap<Line, Vec<Vec2>>;

/// The points at 64 even steps along `way`, and its first.
pub(crate) fn evenly(way: &[Vec2]) -> Vec<Vec2> {
    let mut so_far = vec![0.0];
    for leg in way.windows(2) {
        so_far.push(so_far[so_far.len() - 1] + leg[0].distance(leg[1]));
    }
    let at = |step: usize| {
        let along = so_far[way.len() - 1] * step as f32 / 64.0;
        let k = so_far
            .partition_point(|so_far| *so_far < along)
            .clamp(1, way.len() - 1);
        let leg = (so_far[k] - so_far[k - 1]).max(f32::MIN_POSITIVE);
        way[k - 1].lerp(way[k], ((along - so_far[k - 1]) / leg).clamp(0.0, 1.0))
    };
    (0..=64).map(at).collect()
}

/// What is drawn of every line that is not far.
fn drawn(p: &Projected) -> Ways {
    let mut ways = Ways::new();
    for (id, line) in lined(p).into_iter().filter(|(_, line)| !line.apart) {
        let ends = line.attach.map(|end| end.expect("a line of two ends").ident);
        let holds = writer_support::ident(&p.doc, p.projector.units[&id].node);
        let holds = holds.expect("a node holds the line");
        let ways = ways.entry([holds, ends[0], ends[1]]).or_default();
        ways.extend(evenly(&way(&line.path)));
        ways.extend(line.label.center);
    }
    ways
}

/// How far any line of `was` is drawn from there in `now`.
fn moved(was: &Ways, now: &Ways) -> f32 {
    let of = |(id, was): (&Line, &Vec<Vec2>)| {
        let now = &now[id];
        assert_eq!(was.len(), now.len(), "line {id:?} and its label");
        let apart = was.iter().zip(now).map(|(a, b)| a.distance(*b));
        apart.fold(0.0, f32::max)
    };
    was.iter().map(of).fold(0.0, f32::max)
}

/// Two nodes with two lines between them, each with a label and drawn in
/// `content`, one line that each of them holds, and two lines to others
/// beside them, all three lower nodes `down` from the other. Not `both`:
/// without what the lower one of the two holds.
fn banded(content: &str, both: bool, down: f32) -> Projected {
    let line = |label: &str| json!({"size": 14.0, "content": content, "label": {"spans": [{"text": label}]}});
    let link = |to: u32, label: &str| merged(json!({"to": to, "anchors": ["bottom", "top"]}), line(label));
    let own = |label: &str| json!({"connector": merged(json!({"anchors": ["bottom", "top"]}), line(label))});
    let at = |x: f32, y: f32, more: Value| {
        merged(
            json!({"sections": [], "position": [x, y], "min_size": [120.0, 44.0]}),
            more,
        )
    };
    let low = merged(own("child"), json!({"links": [link(12, "friend")]}));
    let high = json!({"links": [link(10, "mother")]});
    let mut nodes = vec![
        node(1, None, at(0.0, 0.0, high)),
        node(11, Some(1), at(0.0, down, own("niece"))),
        node(12, Some(1), at(380.0, down, own("son"))),
    ];
    nodes.push(match both {
        true => node(10, Some(1), at(240.0, down, low)),
        false => node(10, None, at(240.0, down, json!({}))),
    });
    Projected::new(load_map(json!({"nodes": nodes})))
}

/// Three lines of words between two nodes, the first asking to cross the
/// others `crossings` times, and so near two others' that they draw closer.
fn crowded(crossings: usize) -> Projected {
    let mut map = side_by_side_tests::beside(1, 700.0, 20.0, 2, 14.0);
    map["nodes"][0]["links"][0]["crossings"] = json!(crossings);
    map["nodes"][1]["connector"] = map["nodes"][2]["connector"].clone();
    Projected::new(load_map(map))
}

/// A row of four children, and a node above the third of them that hangs
/// from its top: the line to that child answers the turn it leaves the row's
/// parent in, until it is alone there no more.
fn answering() -> Projected {
    let mut map = row_map(4, 500.0, 520.0, 0.0, "\u{b7}");
    let nodes = map["nodes"].as_array_mut().expect("nodes");
    let line = json!({"connector": {"size": 14.0, "content": "\u{b7}", "anchors": ["top", "bottom"]}});
    let high = json!({"sections": [], "position": [330.0, -100.0], "min_size": [120.0, 44.0]});
    nodes.insert(4, node(14, Some(12), merged(high, line)));
    Projected::new(load_map(map))
}

/// Maps, each with nodes of it that fade in beside other lines: of marks and
/// of words and round control points; and a map of a band, for the others.
fn fading() -> Vec<(&'static str, Projected, Vec<u32>)> {
    vec![
        ("testament", shipped("testament"), vec![91, 4]),
        ("family", shipped("demos/family"), vec![36, 13]),
        ("ecclesiastes", shipped("demos/ecclesiastes"), vec![2]),
        ("row", row(4, 200.0, 120.0, 0.0, "\u{b7}"), vec![11]),
        (
            "two",
            beside("\u{b7}", &[(200.0, 90.0), (200.0, -140.0)], "right", "left"),
            vec![11],
        ),
        ("crowded", crowded(0), vec![4]),
        ("answering", answering(), vec![14]),
        ("banded", banded("\u{b7}", true, 420.0), vec![]),
        ("banded words", banded("kin ", true, 420.0), vec![]),
    ]
}

/// Fades the node `id` of `p` in, over as many frames as 400 ms have, from
/// what is drawn with it at no opacity: no frame moves another line far, and
/// at the end all is drawn as in `solid`.
fn fade_in(name: &str, p: &mut Projected, id: u32, solid: &Ways) {
    const FRAMES: u32 = 24;
    let mut was = drawn(p);
    for frame in 1..=FRAMES {
        set(p, id, NodeOp::SetOpacity(frame as f32 / FRAMES as f32));
        let now = drawn(p);
        let jump = moved(&was, &now);
        assert!(jump < 6.5, "{name}: {id} moves a line by {jump} in frame {frame}");
        was = now;
        if frame == FRAMES / 2 {
            p.check().unwrap_or_else(|e| panic!("{name}: {e}"));
        }
    }
    assert_eq!(&was, solid, "{name}: {id} opaque");
}

/// A node that appears at no opacity leaves every other line where it was
/// without it; as it fades in, no frame moves another line far; and once it
/// is opaque, they stand as with any opaque node (#453).
///
/// Controls: every line counted as opaque, red at no opacity; the ends of a
/// line not read again as its opacity changes, red between; a line that
/// answers the turn of its other end all at once, red; a band's room by all
/// its lines, red at no opacity.
#[test]
fn test_projection_no_line_jumps_as_another_fades_in_beside_it() {
    for (name, mut p, nodes) in fading() {
        for id in nodes {
            let solid = drawn(&p);
            set(&mut p, id, NodeOp::SetHidden(true));
            let without = drawn(&p);
            set(&mut p, id, NodeOp::SetOpacity(0.0));
            set(&mut p, id, NodeOp::SetHidden(false));
            assert_eq!(moved(&without, &drawn(&p)), 0.0, "{name}: {id} at no opacity");
            fade_in(name, &mut p, id, &solid);
            let far = moved(&without, &solid);
            assert!(
                far > 10.0,
                "{name}: {id} moves the others by {far}, as the test needs"
            );
        }
    }
}

/// A line between the same two nodes as one that fades in is drawn as if it
/// were alone at first, its label at its middle, and is pushed aside without
/// a jump (#453).
///
/// Controls: how a line leaves its node, a band's middle, the room it has, and
/// where its labels stand, each by all its lines however opaque, red; a line's
/// answer to the other end asked of the turn it is mixed to, red midway.
#[test]
fn test_projection_a_line_makes_room_for_one_beside_it_as_it_fades_in() {
    let mut p = banded("\u{b7}", true, 420.0);
    let solid = drawn(&p);
    set(&mut p, 10, NodeOp::SetOpacity(0.0));
    let alone = drawn(&banded("\u{b7}", false, 420.0));
    let off = moved(&alone, &drawn(&p));
    assert!(off < 1e-3, "{off} from where it is alone");
    fade_in("banded", &mut p, 10, &solid);
    assert!(moved(&alone, &solid) > 10.0, "as the test needs");
}

/// A line drawn at next to no opacity stands where it does at none: nothing
/// of where it starts to fade in from hangs on whether it is seen (#453).
///
/// Control: the lines beside it in its band only as far as they already make
/// room for it, red.
#[test]
fn test_projection_a_line_fades_in_from_where_it_stands_unseen() {
    let mut p = banded("a line of words ", true, 260.0);
    let curves = |p: &Projected| -> Vec<Vec2> {
        let lines = lined(p).into_iter().filter(|(_, line)| !line.apart);
        lines.flat_map(|(_, line)| evenly(&way(&line.path))).collect()
    };
    set(&mut p, 10, NodeOp::SetOpacity(0.0));
    let unseen = curves(&p);
    set(&mut p, 10, NodeOp::SetOpacity(1e-4));
    let apart = unseen.iter().zip(curves(&p)).map(|(a, b)| a.distance(b));
    let off = apart.fold(0.0, f32::max);
    assert!(off < 1.0, "{off} from where it stands unseen");
}

/// Lines that are all as opaque stand as opaque ones do (#453).
///
/// Control: each line's part of a set by its own opacity alone, and not by
/// what share of it that is, red.
#[test]
fn test_projection_lines_of_one_opacity_stand_as_opaque_ones() {
    for (name, mut p, _) in fading().into_iter().skip(3) {
        let solid = drawn(&p);
        set(&mut p, 1, NodeOp::SetOpacity(0.3));
        assert_eq!(drawn(&p), solid, "{name}");
    }
}

/// Lines that cross one another come as a whole: a braid whose second line
/// has no opacity yet is woven as it is drawn after (#453).
///
/// Controls: the lines of a braid each counted by its own opacity, as they
/// leave their nodes, red; and as the braid gives way to what is near, red.
#[test]
fn test_projection_a_braid_is_never_half_woven() {
    let mut near = side_by_side_tests::beside(5, 600.0, 20.0, 2, 14.0);
    near["nodes"][0]["links"][0]["crossings"] = json!(2);
    let maps = [
        (shipped("demos/braids"), vec![2, 4, 6]),
        (crowded(2), vec![2]),
        (Projected::new(load_map(near)), vec![2]),
    ];
    for (mut p, nodes) in maps {
        let solid = drawn(&p);
        for id in nodes {
            set(&mut p, id, NodeOp::SetHidden(true));
            set(&mut p, id, NodeOp::SetOpacity(0.0));
            set(&mut p, id, NodeOp::SetHidden(false));
            assert_eq!(drawn(&p), solid, "the braid to {id}");
        }
    }
}

/// What a line mixes is a whole: its shares of the sets that hold it are
/// together one, however many opacities there are, and one at no opacity is
/// in no other line's (#453).
///
/// Control: no cap on the sets, red.
#[test]
fn test_projection_a_line_mixes_one_whole_of_the_sets_that_hold_it() {
    for count in [1, 2, 5, 8, 9, 40] {
        let drawn: Vec<f32> = (0..count).map(|k| k as f32 / (count.max(2) - 1) as f32).collect();
        let levels = Levels::of(drawn.iter().copied());
        assert!(levels.count() <= 9, "{count} lines, {} sets", levels.count());
        for &opacity in &drawn {
            let parts = levels.parts(opacity);
            let whole: f32 = parts.iter().map(|part| part.1).sum();
            assert!((whole - 1.0).abs() < 1e-6, "{opacity} of {count}: {whole}");
            assert!(parts.iter().all(|&(at, _)| levels.holds(at, opacity)));
            let unseen = parts.iter().any(|&(at, _)| levels.holds(at, 0.0));
            assert_eq!(unseen, opacity == 0.0, "{opacity} of {count}");
        }
    }
    let mut drawn = [0.2, 1.0, 0.0, 0.5];
    together(&mut drawn, |at| (at < 3).then_some(0));
    assert_eq!(drawn, [1.0, 1.0, 1.0, 0.5]);
}

/// The sides that every line of `p` leaves and enters at.
fn sides(p: &Projected) -> BTreeMap<Line, Vec<[Anchor; 2]>> {
    let mut sides = BTreeMap::<Line, Vec<[Anchor; 2]>>::new();
    for (id, line) in lined(p) {
        let ends = line.attach.map(|end| end.expect("a line of two ends"));
        let holds = writer_support::ident(&p.doc, p.projector.units[&id].node);
        let line = [
            holds.expect("a node holds the line"),
            ends[0].ident,
            ends[1].ident,
        ];
        sides.entry(line).or_default().push(ends.map(|end| end.side));
    }
    sides
}

/// A child at opacity 0 keeps its place among its siblings (B74.9 on #453):
/// each of four of `demos/orchard`'s that hide others, put back unseen and
/// then shown by degrees, turns no line to another side.
///
/// Control, red: the row stood without the children at opacity 0.
#[test]
fn test_projection_a_child_at_opacity_0_keeps_its_place_in_the_row() {
    let mut p = shipped("demos/orchard");
    let solid = sides(&p);
    for id in [9, 14, 16, 23] {
        set(&mut p, id, NodeOp::SetHidden(true));
        let closed = sides(&p);
        let turns = solid
            .iter()
            .any(|(line, side)| closed.get(line).is_some_and(|now| now != side));
        assert!(
            turns,
            "precondition: node {id}, left out, lets a line go where the ray says"
        );
        set(&mut p, id, NodeOp::SetOpacity(0.0));
        set(&mut p, id, NodeOp::SetHidden(false));
        for opacity in [0.0, 0.5, 1.0] {
            set(&mut p, id, NodeOp::SetOpacity(opacity));
            assert_eq!(sides(&p), solid, "node {id} at {opacity}");
        }
        p.check().unwrap();
    }
}
