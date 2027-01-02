// SPDX-License-Identifier: MPL-2.0

//! A line leaves its node toward where it goes, in one gesture (#450): the
//! turns of a fan, the handles between two facing sides, and the lean of a
//! way that is aside more than ahead.

use std::collections::HashMap;

use glam::Vec2;
use serde_json::{json, Value};

use crate::arena::NodeId;
use crate::document::element::DocKind;
use crate::document::mutation::ops::{DocMutation, NodeOp};
use crate::document::tests::writer_support::{request, single};
use crate::document::values::Anchor;
use crate::flow::Curve;
use crate::projection::geometry::{self, Sides};
use crate::projection::state::{LineState, UnitBody};
use crate::projection::tests::maps::{ident, kid, load_map, merged, node};
use crate::projection::tests::side_by_side_tests::state;
use crate::projection::tests::support::Projected;
use crate::projection::tests::weave_tests::crosses;

/// The shipped map at `maps/<name>.mandala.json`.
pub(crate) fn shipped(name: &str) -> Projected {
    let path = crate::util::doc_fixtures::repo_path(&format!("maps/{name}.mandala.json"));
    let text = std::fs::read_to_string(&path).unwrap();
    let doc = crate::document::format::load(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
    Projected::new(doc)
}

/// Every shipped map a person reads, as [`shipped`] names it.
const SHIPPED: [&str; 12] = [
    "demos/blake",
    "demos/braids",
    "demos/cords",
    "demos/dickinson",
    "demos/ecclesiastes",
    "demos/family",
    "demos/frames",
    "demos/genesis",
    "demos/orchard",
    "palette_cascade",
    "testament",
    "theme_demo",
];

/// Every line of `p` that is drawn, has two ends and bends.
fn curved(p: &Projected) -> Vec<(NodeId, &LineState)> {
    let mut lines = lined(p);
    lines.retain(|(_, line)| !line.straight);
    lines
}

/// Every line of `p` that is drawn and has two ends.
pub(crate) fn lined(p: &Projected) -> Vec<(NodeId, &LineState)> {
    let mut lines = Vec::new();
    for (id, unit) in &p.projector.units {
        let UnitBody::Line(line) = &unit.body else { continue };
        let ends = line.attach.iter().all(Option::is_some);
        if ends && line.drawn && !line.path.is_empty() {
            lines.push((*id, line.as_ref()));
        }
    }
    lines.sort_by_key(|(id, _)| *id);
    lines
}

/// The way a line's curves take, as points a few units apart.
pub(crate) fn way(path: &[Curve]) -> Vec<Vec2> {
    let of = |c: &Curve| (0..=48).map(|k| c.point(k as f32 / 48.0)).collect::<Vec<_>>();
    path.iter().flat_map(of).collect()
}

/// `path` as it runs from its end `k`.
fn from_end(path: &[Curve], k: usize) -> Vec<Vec2> {
    let mut way = way(path);
    if k == 1 {
        way.reverse();
    }
    way
}

/// The turn of `way`'s first leg from `normal`, in degrees.
fn leaves(way: &[Vec2], normal: Vec2) -> f32 {
    let leg = way.iter().map(|at| *at - way[0]).find(|leg| leg.length() > 0.1);
    normal.angle_to(leg.expect("a way of some length")).to_degrees()
}

/// `count` children in a row, `apart` from middle to middle, their tops `gap`
/// below their parent's foot and the row's middle `aside` of the parent's; the
/// connectors draw `content` from the parent's bottom to each child's top.
pub(crate) fn row(count: usize, gap: f32, apart: f32, aside: f32, content: &str) -> Projected {
    Projected::new(load_map(row_map(count, gap, apart, aside, content)))
}

/// The map of [`row`].
pub(crate) fn row_map(count: usize, gap: f32, apart: f32, aside: f32, content: &str) -> Value {
    let square = json!({"min_size": [60.0, 60.0], "sections": []});
    let first = merged(square.clone(), json!({"position": [-30.0, -60.0]}));
    let mut nodes = vec![node(1, None, first)];
    for k in 0..count {
        let x = aside + (k as f32 - 0.5 * (count - 1) as f32) * apart;
        let line = json!({"size": 14.0, "content": content, "anchors": ["bottom", "top"]});
        let own = json!({"position": [x - 30.0, gap], "connector": line});
        nodes.push(node(10 + k as u32, Some(1), merged(square.clone(), own)));
    }
    json!({ "nodes": nodes })
}

/// The connector of each child of [`row`], in order.
fn spray(p: &Projected, count: usize) -> Vec<&LineState> {
    let of = |k: usize| state(p, kid(&p.doc, ident(&p.doc, 10 + k as u32), DocKind::Connector));
    (0..count).map(of).collect()
}

/// Whether `line` goes from one side to one that faces it, whose lead lies
/// ahead of its own, with no point of its own between: the normal of the
/// first, then.
fn onward(line: &LineState) -> Option<Vec2> {
    let [a, b] = [0, 1].map(|k| line.attach[k].expect("an end"));
    let from = a.point + a.normal * a.lead;
    let to = b.point + b.normal * b.lead;
    let ahead = a.normal.dot(b.normal) < -0.5 && (to - from).dot(a.normal) > 0.0;
    (ahead && line.via.is_empty()).then_some(a.normal)
}

/// Whether `line` goes from one side to one a quarter turn from it, with no
/// point of its own between.
fn rounds(line: &LineState) -> bool {
    let [a, b] = [0, 1].map(|k| line.attach[k].expect("an end"));
    line.via.is_empty() && a.normal.dot(b.normal).abs() < 0.5
}

/// How far `way` ever goes back along `normal` in one leg.
fn back(way: &[Vec2], normal: Vec2) -> f32 {
    let legs = way.windows(2).map(|leg| (leg[0] - leg[1]).dot(normal));
    legs.fold(0.0, f32::max)
}

/// The turns the curves of `path` make where they meet, in degrees, each
/// read over a tenth of a unit.
fn corners(path: &[Curve]) -> f32 {
    let ends = |curve: &Curve| {
        let step = 0.1 / curve.point(0.0).distance(curve.point(1.0)).max(1.0);
        let leg = |a: f32, b: f32| curve.point(b) - curve.point(a);
        [leg(0.0, step), leg(1.0 - step, 1.0)]
    };
    let turn = |two: &[Curve]| ends(&two[0])[1].angle_to(ends(&two[1])[0]).abs();
    path.windows(2).map(turn).fold(0.0, f32::max).to_degrees()
}

/// How often `way` changes the side it bends to; a bend of under two degrees
/// counts for nothing.
pub(crate) fn changes(way: &[Vec2]) -> usize {
    let (mut side, mut turned, mut changes) = (0.0_f32, 0.0_f32, 0);
    for legs in way.windows(3) {
        let (a, b) = (legs[1] - legs[0], legs[2] - legs[1]);
        if a.length().min(b.length()) < 0.01 {
            continue;
        }
        let turn = a.angle_to(b).to_degrees();
        turned = if turn * turned < 0.0 { turn } else { turned + turn };
        if turned.abs() > 2.0 && turned.signum() != side {
            changes += usize::from(side != 0.0);
            side = turned.signum();
        }
    }
    changes
}

/// The half a line's end `k` may turn to: the one its next point lies in, in
/// degrees from the normal.
fn toward(line: &LineState, k: usize) -> [f32; 2] {
    let [start, end] = [0, 1].map(|k| line.attach[k].expect("an end"));
    let mut knots = geometry::knots(start.point, end.point, &line.via);
    let here = if k == 0 { start } else { end };
    if k == 1 {
        knots.reverse();
    }
    let goes = here.normal.angle_to(knots[1] - knots[0]);
    [180.0 * goes.signum().min(0.0), 180.0 * goes.signum().max(0.0)]
}

/// How a line leaves its side: the turn it leaves in, those it may, the
/// spread it asks for, and whether it is straight or in a band.
type Left = (f32, [f32; 2], f32, bool);

/// On every shipped map, no line leaves its side for the half where it does
/// not go (#450, #453), while five degrees from line to line leave each line
/// of the side a turn that is not.
///
/// Control: a fan that lets a line past the normal before its step has
/// narrowed so far, red: on `testament`, the line from Ham to Canaan climbs.
#[test]
fn test_projection_no_line_of_a_shipped_map_leaves_away_from_where_it_goes() {
    let mut wrong = Vec::new();
    let mut read = 0;
    for name in SHIPPED {
        let p = shipped(name);
        let mut sides: HashMap<_, Vec<Left>> = HashMap::new();
        for (_, line) in lined(&p) {
            for k in 0..2 {
                let here = line.attach[k].expect("an end");
                let turn = leaves(&from_end(&line.path, k), here.normal);
                let held = line.straight || line.fans[k].band.is_some();
                let at = (here.node, format!("{:?}", here.side));
                let end = (turn, toward(line, k), here.spread, held);
                sides.entry(at).or_default().push(end);
            }
        }
        for (side, mut ends) in sides {
            ends.sort_by(|a, b| a.0.total_cmp(&b.0));
            let away =
                |(turn, [least, most], _, held): &Left| !held && (*turn < least - 1.0 || *turn > most + 1.0);
            read += ends.iter().filter(|end| !end.3).count();
            if !ends.iter().any(away) {
                continue;
            }
            // The least a fan narrows to, and whether its lines, each as near
            // the first as that and its range let it, all find a turn.
            let spread = ends.iter().map(|end| end.2).fold(0.0, f32::max).to_degrees();
            let even = spread.min(80.0 / (ends.len() - 1).max(1) as f32);
            let step = (0.5 * even).min(5.0);
            let mut last = f32::NEG_INFINITY;
            let fits = ends.iter().filter(|end| !end.3).all(|(_, [least, most], ..)| {
                last = (last + step).max(*least).max(-40.0);
                last <= most.min(40.0)
            });
            if fits {
                wrong.push(format!("{name} {side:?}, step {step}: {ends:?}"));
            }
        }
    }
    assert!(read > 600, "{read} ends");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The maps whose lines all led toward where they go before the rule was
/// (#450): each side's fan stands evenly about its normal, and no handle is
/// shorter for the room ahead. Where each line of a side turns one corner it
/// stands closer than the even fan, as one arc asks (#453).
#[test]
fn test_projection_a_fan_that_hooks_nowhere_stands_evenly() {
    let mut read = 0;
    for name in [
        "demos/blake",
        "demos/dickinson",
        "demos/ecclesiastes",
        "demos/frames",
        "demos/genesis",
    ] {
        let p = shipped(name);
        let mut sides: HashMap<_, Vec<(f32, f32, bool, bool)>> = HashMap::new();
        for (id, line) in lined(&p) {
            let end = |k: usize| {
                let (at, fan) = (line.attach[k].expect("an end"), line.fans[k]);
                (
                    at.point,
                    Vec2::from_angle(fan.turn).rotate(at.normal),
                    at.lead + fan.hold,
                )
            };
            if !line.straight {
                let handles = line.fans[0].handles.min(line.fans[1].handles);
                let normals = [0, 1].map(|k| line.attach[k].expect("an end").normal);
                let free = geometry::path_through(
                    end(0),
                    end(1),
                    &line.via,
                    handles,
                    Sides::of(normals[0], normals[1]),
                );
                assert_eq!(line.path, free, "{name}: {id:?} is held in");
            }
            for k in 0..2 {
                let at = line.attach[k].expect("an end");
                let side = (at.node, format!("{:?}", at.side));
                sides.entry(side).or_default().push((
                    line.fans[k].turn,
                    at.spread,
                    line.straight,
                    rounds(line),
                ));
            }
        }
        for (side, mut ends) in sides {
            // The others fan round a straight line.
            if ends.iter().any(|end| end.2) {
                continue;
            }
            read += usize::from(ends.len() > 1);
            ends.sort_by(|a, b| a.0.total_cmp(&b.0));
            let last = (ends.len() - 1) as f32;
            let spread = ends.iter().map(|end| end.1).fold(0.0, f32::max);
            let wide = spread.min(2.0 * geometry::SPLAY_CAP / last.max(1.0));
            let step = match ends.iter().all(|end| end.3) {
                true => (ends[ends.len() - 1].0 - ends[0].0) / last.max(1.0),
                false => wide,
            };
            assert!(
                step <= wide + 1e-3 && step >= 0.0,
                "{name} {side:?}: {step}, {wide}"
            );
            for (rank, (turn, ..)) in ends.iter().enumerate() {
                let even = (rank as f32 - 0.5 * last) * step;
                // Two arcs of a side each ask for their own share.
                let off = if step < wide { 0.02 } else { 1e-3 };
                assert!((turn - even).abs() < off, "{name} {side:?}: {turn}, not {even}");
            }
        }
    }
    assert!(read > 0, "a side of two bent lines");
}

/// On every shipped map a line is one gesture: it has no corner where its
/// curves meet, never runs back between two facing sides, and changes the
/// side it bends to at most once — unless points of its own or a braid make
/// it.
#[test]
fn test_projection_a_line_of_a_shipped_map_is_one_gesture() {
    let mut wrong = Vec::new();
    for name in SHIPPED {
        for (id, line) in curved(&shipped(name)) {
            let along = way(&line.path);
            let (corner, bends) = (corners(&line.path), changes(&along));
            let back = onward(line).map_or(0.0, |normal| back(&along, normal));
            let woven = line.fans[0].band.is_some_and(|band| band.weave.is_some());
            let free = line.via.is_empty() && !woven;
            if corner > 2.0 || back > 0.01 || (free && bends > 1) {
                wrong.push(format!(
                    "{name} {id:?}: corner {corner}, back {back}, {bends} changes"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// How far `way` bends to either side in all, in degrees.
fn bends(way: &[Vec2]) -> [f32; 2] {
    let legs: Vec<Vec2> = way.windows(2).map(|leg| leg[1] - leg[0]).collect();
    let legs = legs.iter().filter(|leg| leg.length() > 0.01).collect::<Vec<_>>();
    let turns = legs.windows(2).map(|two| two[0].angle_to(*two[1]).to_degrees());
    turns.fold([0.0, 0.0], |[back, on], turn| {
        [back + turn.min(0.0), on + turn.max(0.0)]
    })
}

/// On every shipped map a line that turns one corner turns one way (#453): it
/// bends no more than nine degrees the other way, where its two ends each lie
/// ahead of the other's side.
///
/// Control: a path that turns out as far as the way to its end, red: on
/// `testament`, Esau's line to Reuel flattens before its shoulder.
#[test]
fn test_projection_a_line_round_one_corner_is_one_arc() {
    let (mut wrong, mut read) = (Vec::new(), 0);
    for name in SHIPPED {
        for (id, line) in curved(&shipped(name)) {
            let [a, b] = [0, 1].map(|k| line.attach[k].expect("an end"));
            let to = b.point - a.point;
            if !rounds(line) || to.dot(a.normal) <= 0.0 || to.dot(b.normal) >= 0.0 {
                continue;
            }
            read += 1;
            let [back, on] = bends(&way(&line.path));
            if on.min(-back) > 9.0 {
                wrong.push(format!("{name} {id:?} from {:?}: {back} and {on}", a.node));
            }
        }
    }
    assert!(read > 30, "{read} lines");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What a line of a row does wrong: a corner, a way back along the normal, a
/// second change of its bend, an end flatter than 65 degrees, or a sibling
/// crossed.
fn faults(p: &Projected, count: usize) -> Vec<String> {
    let lines = spray(p, count);
    let ways: Vec<_> = lines.iter().map(|line| way(&line.path)).collect();
    let mut faults = Vec::new();
    for (k, line) in lines.iter().enumerate() {
        let (corner, bends) = (corners(&line.path), changes(&ways[k]));
        let back = back(&ways[k], onward(line).expect("a side ahead"));
        let ends =
            [0, 1].map(|k| leaves(&from_end(&line.path, k), line.attach[k].expect("an end").normal).abs());
        if corner > 2.0 || back > 0.01 || bends > 1 || ends[0].max(ends[1]) > 65.5 {
            faults.push(format!(
                "{k}: corner {corner}, back {back}, {bends} changes, ends {ends:?}"
            ));
        }
    }
    faults.extend(crossed(p, count));
    faults
}

/// Every two of the first `count` children whose lines cross, those that come
/// round into a side included.
fn crossed(p: &Projected, count: usize) -> Vec<String> {
    let ways: Vec<_> = spray(p, count).iter().map(|line| way(&line.path)).collect();
    let mut pairs = Vec::new();
    for a in 0..count {
        for b in 0..a {
            // The first few points lie on the lead they leave with.
            if !crosses(&ways[a][4..], &ways[b][4..]).is_empty() {
                pairs.push(format!("{b} crosses {a}"));
            }
        }
    }
    pairs
}

/// Over rows of 2 to 12 children, near and far below their parent and aside
/// of it, each line is one gesture and none crosses its sibling. Two kinds
/// of row are left out, whose lines have no room beside one another: ten or
/// more lines of words, and more than ten lines aside at the least gap.
#[test]
fn test_projection_the_lines_of_a_row_open_like_a_spray() {
    let mut wrong = Vec::new();
    for count in 2..=12 {
        for gap in [80.0, 160.0, 320.0] {
            for (aside, content) in [(0.0, "·"), (240.0, "·"), (0.0, "a time to plant ✦ ")] {
                let (words, near) = (content != "·", aside > 0.0 && gap < 100.0);
                if (words && count > 9) || (near && count > 10) {
                    continue;
                }
                let p = row(count, gap, 120.0, aside, content);
                for fault in faults(&p, count) {
                    wrong.push(format!("{count} at {gap}, {aside} aside, {content:?}: {fault}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The ends of a plain row lean by degrees: from close to upright in its
/// middle each turns more toward its line than the one within, and the second
/// already by ten degrees, though the way to it is no more than half shallow.
/// No limit on the steps between them says this: a late start gives the second
/// nothing and the outermost little, two steps as small as these.
///
/// Controls: lines that start to lean from 44 degrees, and from 56, red.
#[test]
fn test_projection_the_ends_of_a_row_lean_by_degrees() {
    let p = row(6, 220.0, 180.0, 0.0, "\u{b7}");
    let turns: Vec<f32> = spray(&p, 6)
        .iter()
        .map(|line| leaves(&from_end(&line.path, 1), line.attach[1].expect("an end").normal))
        .collect();
    for half in [[2, 1, 0], [3, 4, 5]] {
        let [inner, next, outer] = half.map(|k| turns[k].abs());
        assert!(inner < next && next < outer, "in order: {turns:?}");
        assert!(next >= 10.0, "the second leans: {turns:?}");
    }
}

/// No line of words leaves away from where it goes: beside a row the fan
/// narrows for that as one of marks does, though a narrower one starts its
/// words farther out.
///
/// Control: a fan of words that narrows to three quarters only, red.
#[test]
fn test_projection_a_fan_of_words_turns_no_line_away() {
    let (mut away, mut turned) = (Vec::new(), 0);
    for count in [3, 5, 7, 9] {
        for gap in [160.0, 320.0, 640.0] {
            for aside in [0.0, 400.0, 900.0] {
                let p = row(count, gap, 120.0, aside, "a time to plant ✦ ");
                for (k, line) in spray(&p, count).iter().enumerate() {
                    let [from, to] = [0, 1].map(|k| line.attach[k].expect("an end").point.x);
                    let turn = line.fans[0].turn.to_degrees();
                    // Down is ahead, so a turn to the right is a negative one.
                    let toward = -turn * (to - from).signum();
                    turned += usize::from(toward > 1.0);
                    if (to - from).abs() > 5.0 && toward < -1.0 {
                        away.push(format!("{count} at {gap}, {aside} aside: {k} by {turn}"));
                    }
                }
            }
        }
    }
    assert!(
        turned > 100,
        "precondition: {turned} lines turn toward their ends"
    );
    assert!(away.is_empty(), "{}", away.join("\n"));
}

/// A line is held out as far as its own two neighbors need: one of large
/// marks at the edge of a fan moves the line beside it, and none further in.
///
/// Control: every line held out for the widest mark of the fan, red.
#[test]
fn test_projection_a_large_mark_holds_out_only_the_lines_beside_it() {
    let holds = |large: bool| -> Vec<f32> {
        let mut map = row_map(6, 320.0, 120.0, 0.0, "✦");
        if large {
            map["nodes"][1]["connector"]["size"] = json!(42.0);
        }
        let p = Projected::new(load_map(map));
        spray(&p, 6).iter().map(|line| line.fans[0].hold).collect()
    };
    let (small, large) = (holds(false), holds(true));
    assert!(
        large[0] > 1.5 * small[0],
        "precondition: {large:?} against {small:?}"
    );
    assert!(
        large[1] > 1.2 * small[1],
        "the one beside it: {large:?} against {small:?}"
    );
    for k in 2..6 {
        assert!(
            (large[k] - small[k]).abs() < 0.1,
            "line {k}: {large:?} against {small:?}"
        );
    }
}

/// A child carried round its parent turns the lines of the row without a
/// jump, except where it changes their order; an update draws what a fresh
/// load would.
#[test]
fn test_projection_a_far_end_carried_round_moves_the_turns_without_a_jump() {
    let mut p = row(4, 200.0, 120.0, 0.0, "·");
    let child = ident(&p.doc, 13);
    let turns = |p: &Projected| -> Vec<f32> {
        let turn = |line: &LineState| line.fans[0].turn.to_degrees();
        spray(p, 4).into_iter().map(turn).collect()
    };
    let order = |turns: &[f32]| {
        let mut order = vec![0, 1, 2, 3];
        order.sort_by(|a, b| turns[*a].total_cmp(&turns[*b]));
        order
    };
    let mut was: Option<Vec<f32>> = None;
    let mut kept = 0;
    for step in 0..360 {
        let to = Vec2::from_angle((step as f32).to_radians()) * 400.0 - Vec2::splat(30.0);
        let mutation = DocMutation::Node(NodeOp::SetPosition(to));
        p.apply(request(single(DocKind::Node, mutation), vec![child], "carry"))
            .unwrap();
        if step % 30 == 0 {
            p.check().unwrap_or_else(|e| panic!("step {step}: {e}"));
        }
        let now = turns(&p);
        if let Some(was) = was.filter(|was| order(was) == order(&now)) {
            kept += 1;
            for (k, (a, b)) in was.iter().zip(&now).enumerate() {
                assert!((a - b).abs() < 6.0, "step {step}: line {k} turns from {a} to {b}");
            }
        }
        was = Some(now);
    }
    assert!(kept > 340, "{kept} steps kept the order");
}

/// The tightest bend of `way`, as a share of how far apart its ends are: the
/// radius of the arc through each four legs of it.
fn tightest(way: &[Vec2]) -> f32 {
    let bend = |at: &[Vec2]| {
        let [a, b, c] = [at[2] - at[0], at[4] - at[2], at[4] - at[0]];
        c.length() / (2.0 * a.angle_to(b).sin().abs()).max(1e-6)
    };
    let least = way.windows(5).map(bend).fold(f32::INFINITY, f32::min);
    least / way[0].distance(way[way.len() - 1])
}

/// A line into a side a quarter turn from the one it leaves, whose end is
/// carried round its start: where the way lies ahead of both sides it leaves
/// and arrives square to them, one arch; where it has to come round into one,
/// it does so in a sweep, no bend of it tighter than a twentieth of the way,
/// but for the ways that go all but straight back into a side, where it
/// changes the hand it comes round by. No turn jumps, there or elsewhere.
#[test]
fn test_projection_a_line_comes_round_into_a_side_in_one_sweep() {
    let square = json!({"min_size": [60.0, 60.0], "sections": []});
    let line = json!({"content": "·", "anchors": ["bottom", "left"]});
    let parent = merged(square.clone(), json!({"position": [-30.0, -60.0]}));
    let child = merged(square, json!({"position": [300.0, -30.0], "connector": line}));
    let nodes = [node(1, None, parent), node(2, Some(1), child)];
    let mut p = Projected::new(load_map(json!({ "nodes": nodes })));
    let child = ident(&p.doc, 2);
    let mut was: Option<[f32; 2]> = None;
    // From right beside the start, over right below it, to straight above.
    for angle in 0..=270 {
        let to = Vec2::from_angle((angle as f32).to_radians()) * 300.0;
        let mutation = DocMutation::Node(NodeOp::SetPosition(to - Vec2::new(0.0, 30.0)));
        p.apply(request(single(DocKind::Node, mutation), vec![child], "carry"))
            .unwrap();
        let line = curved(&p)[0].1;
        let turns = [0, 1].map(|k| line.fans[k].turn.to_degrees());
        if let Some(was) = was.replace(turns) {
            let jump = (0..2).map(|k| (turns[k] - was[k]).abs()).fold(0.0, f32::max);
            assert!(jump < 7.0, "at {angle} the ends turn from {was:?} to {turns:?}");
        }
        let way = way(&line.path);
        let (bent, corner, tight) = (changes(&way), corners(&line.path), tightest(&way));
        match angle {
            15..=75 => assert_eq!(turns, [0.0; 2], "at {angle}, one arch"),
            90..=155 | 195..=255 => {
                assert!(tight > 0.05, "at {angle} it bends within {tight} of the way");
            }
            _ => {}
        }
        assert!(
            bent <= 1 && corner < 1.0,
            "at {angle}: {bent} changes, a corner of {corner}"
        );
    }
}

/// Where two lines go between the same two sides, the turn toward a control
/// point says which stands where: read from the side, wherever the map lies.
#[test]
fn test_projection_a_control_point_orders_its_line_the_same_anywhere() {
    let turns = |origin: Vec2| {
        let square = json!({"min_size": [100.0, 100.0], "sections": []});
        let at = |y: f32| json!({"position": [origin.x, origin.y + y]});
        let line = |more| merged(json!({"anchors": ["bottom", "top"], "content": "·"}), more);
        let bent = line(json!({"control_points": [[90.0, 0.0]]}));
        let child = merged(at(500.0), json!({"connector": bent}));
        let link = line(json!({"to": 2}));
        let first = merged(at(0.0), json!({"links": [link]}));
        let p = Projected::new(load_map(json!({"nodes": [
            node(1, None, merged(square.clone(), first)),
            node(2, Some(1), merged(square, child)),
        ]})));
        curved(&p)
            .iter()
            .map(|(_, line)| line.fans[0].turn)
            .collect::<Vec<_>>()
    };
    let here = turns(Vec2::ZERO);
    assert_eq!(here.len(), 2);
    for far in [
        Vec2::new(4000.0, 0.0),
        Vec2::new(-4000.0, 0.0),
        Vec2::new(0.0, 4000.0),
        Vec2::new(0.0, -4000.0),
    ] {
        let there = turns(far);
        let near = here.iter().zip(&there).all(|(a, b)| (a - b).abs() < 1e-2);
        assert!(near, "{here:?} here, {there:?} at {far}");
    }
}

/// One draw after the other of `0.0..1.0`, from `seed`.
fn draws(mut seed: u32) -> impl FnMut(f32, f32) -> f32 {
    move |least, most| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        least + (most - least) * ((seed >> 12) as f32 / (1 << 20) as f32)
    }
}

/// A parent with a row of two to seven children as people make them: of
/// mixed widths, 24 to 70 between two, the row's middle up to 100 aside of
/// the parent's, and their tops 100 below its foot or up to `uneven` further.
/// The connectors draw `content` between the sides that `anchors` names.
fn mixed(seed: u32, uneven: f32, content: &str, anchors: [&str; 2]) -> (Projected, usize) {
    let mut draw = draws(seed.wrapping_mul(7919));
    let count = 2 + (draw(0.0, 5.999) as usize);
    let sizes: Vec<[f32; 2]> = (0..count)
        .map(|_| [draw(60.0, 200.0), draw(44.0, 64.0)])
        .collect();
    let gaps: Vec<f32> = (0..count).map(|_| draw(24.0, 70.0)).collect();
    let wide: f32 = sizes.iter().map(|s| s[0]).sum::<f32>() + gaps[1..].iter().sum::<f32>();
    let (own, mut x) = (draw(100.0, 240.0), draw(-100.0, 100.0) - 0.5 * wide);
    let blank = |of: Value| merged(json!({"sections": []}), of);
    let at = json!({"position": [-0.5 * own, -50.0], "min_size": [own, 50.0]});
    let mut nodes = vec![node(1, None, blank(at))];
    for (k, size) in sizes.iter().enumerate() {
        let y = 100.0 + draw(0.0, uneven);
        let line = json!({"size": 14.0, "content": content, "anchors": anchors});
        let own = json!({"position": [x, y], "min_size": size, "connector": line});
        nodes.push(node(10 + k as u32, Some(1), blank(own)));
        x += size[0] + gaps.get(k + 1).unwrap_or(&0.0);
    }
    (Projected::new(load_map(json!({ "nodes": nodes }))), count)
}

/// The lines of rows of mixed widths from a bottom to a top, from each seed of
/// `seeds`, that have a fault ([`faults`]), as `seed: fault`; rows of more
/// than `most` children are left out.
fn mixed_faults(
    seeds: std::ops::RangeInclusive<u32>,
    uneven: f32,
    content: &str,
    most: usize,
) -> Vec<String> {
    let mut wrong = Vec::new();
    for seed in seeds {
        let (p, count) = mixed(seed, uneven, content, ["bottom", "top"]);
        if count <= most {
            wrong.extend(
                faults(&p, count)
                    .into_iter()
                    .map(|fault| format!("{seed}: {fault}")),
            );
        }
    }
    wrong
}

/// In rows of mixed widths, lines of marks and lines of words alike are each
/// one gesture, and none crosses its sibling: what the hold of a fan takes of
/// the room ahead leaves the bend its own.
#[test]
fn test_projection_the_lines_of_a_row_of_mixed_widths_stand_clear() {
    assert_eq!(mixed_faults(1..=150, 0.0, "\u{2726} \u{b7} ", 7), [""; 0]);
    assert_eq!(mixed_faults(1..=150, 0.0, "a time to plant ", 5), [""; 0]);
}

/// Four children whose tops stand 36 apart at most, the outermost deeper than
/// the one beside it: no line crosses another.
///
/// Control: siblings put in order by where each line ends, not at the level at
/// which the nearer one does, red.
#[test]
fn test_projection_a_line_to_a_deeper_top_passes_its_sibling() {
    let blank =
        |x: f32, y: f32, w: f32, h: f32| json!({"sections": [], "position": [x, y], "min_size": [w, h]});
    let line =
        json!({"connector": {"size": 14.0, "content": "\u{2726} \u{b7} ", "anchors": ["bottom", "top"]}});
    let mut nodes = vec![node(1, None, blank(-70.0, -25.0, 140.0, 50.0))];
    let children = [
        blank(-380.0, 132.0, 173.0, 60.0),
        blank(-167.0, 143.0, 190.0, 47.0),
        blank(63.0, 107.0, 77.0, 51.0),
        blank(180.0, 125.0, 170.0, 67.0),
    ];
    for (k, child) in children.into_iter().enumerate() {
        nodes.push(node(10 + k as u32, Some(1), merged(child, line.clone())));
    }
    let p = Projected::new(load_map(json!({ "nodes": nodes })));
    assert_eq!(faults(&p, 4), [""; 0]);
}

/// Where the tops of a row stand uneven, by up to 40 and by up to 120, each
/// line from the bottom to one of them is still one gesture, and none crosses
/// its sibling but in the rows named here: one of the 450 whose tops differ by
/// 40 at most, nine of the 600 by 120. In each of those the outer child of two
/// lies so much deeper, or so little farther out, that the straight way to it
/// runs through the top of the nearer or right at it: to go round below runs
/// through the nearer child, and to go round above takes a line laid flat and
/// then dropped.
///
/// Control: siblings put in order by where each line ends, red.
#[test]
fn test_projection_the_lines_of_a_row_of_uneven_tops_stand_clear() {
    let (marks, words) = ("\u{2726} \u{b7} ", "a time to plant ");
    let up_to_40 = [
        mixed_faults(1..=300, 40.0, marks, 7),
        mixed_faults(1..=150, 40.0, words, 5),
    ];
    let up_to_120 = [
        mixed_faults(1..=300, 120.0, marks, 7),
        mixed_faults(1..=300, 120.0, words, 5),
    ];
    let marked = vec![
        "125: 5 crosses 6",
        "141: 0 crosses 1",
        "153: 0 crosses 1",
        "207: 3 crosses 4",
        "212: 0 crosses 1",
        "228: 4 crosses 6",
        "252: 3 crosses 4",
        "257: 1 crosses 2",
        "298: 0 crosses 1",
    ];
    assert_eq!(up_to_40, [vec!["228: 5 crosses 6"], vec![]]);
    assert_eq!(up_to_120, [marked, vec![]]);
}

/// A row of seven of mixed widths under its parent, the connector of the
/// child `at` with `more` over the others'.
fn row_of_seven(at: usize, more: Value) -> Projected {
    let blank = |x: f32, y: f32, w: f32| json!({"sections": [], "position": [x, y], "min_size": [w, 50.0]});
    let line = json!({"size": 14.0, "content": "\u{2726} \u{b7} "});
    let mut nodes = vec![node(1, None, blank(-70.0, -25.0, 140.0))];
    let mut x = -732.0;
    let widths = [155.0, 65.0, 144.0, 177.0, 168.0, 176.0, 122.0];
    for (k, wide) in widths.into_iter().enumerate() {
        let own = if k == at { more.clone() } else { json!({}) };
        let own = json!({"connector": merged(line.clone(), own)});
        nodes.push(node(10 + k as u32, Some(1), merged(blank(x, 209.0, wide), own)));
        x += wide + 40.0;
    }
    Projected::new(load_map(json!({ "nodes": nodes })))
}

/// In a row of seven whose map enters the second child at its side, the line
/// to the third, from the bottom to its top, passes above that one's: it
/// crosses no sibling. The second's own runs beneath the third and the fourth
/// to that side, and so crosses the fourth's.
///
/// Control: lines to facing sides put among the others by the turn they are
/// seen in from farther behind, red: five pairs cross.
#[test]
fn test_projection_a_line_to_a_top_stays_outside_one_that_comes_round() {
    let p = row_of_seven(1, json!({"anchors": ["bottom", "right"]}));
    let round: Vec<bool> = spray(&p, 7).iter().map(|line| onward(line).is_none()).collect();
    assert_eq!(round, [false, true, false, false, false, false, false]);
    assert_eq!(crossed(&p, 7), ["1 crosses 3"]);
}

/// How many pairs of lines cross in rows of mixed widths whose lines choose
/// their own sides, and in how many of the rows: from the first `rows` seeds,
/// with rows of more than `most` children left out. Every pair counts, and
/// the rows have to hold children whose ray comes in at a flank.
fn mixed_crossings(rows: u32, uneven: f32, content: &str, most: usize) -> [usize; 2] {
    let (mut pairs, mut crossing, mut aslant) = (0, 0, 0);
    for seed in 1..=rows {
        let (p, count) = mixed(seed, uneven, content, ["auto", "auto"]);
        if count <= most {
            let of = crossed(&p, count).len();
            pairs += of;
            crossing += usize::from(of > 0);
            aslant += (0..count as u32)
                .filter(|&k| {
                    let own = p.projector.reach(ident(&p.doc, 10 + k)).unwrap();
                    let parent = p.projector.reach(ident(&p.doc, 1)).unwrap();
                    geometry::side_toward(own, Anchor::Auto, parent.center()) != Anchor::Top
                })
                .count();
        }
    }
    assert!(
        aslant > rows as usize / 10,
        "only {aslant} children are met aslant"
    );
    [pairs, crossing]
}

/// A parent, 140 by 50 about the origin, with a child of 120 by 44 at each of
/// `places`, its line of `content` from the side `from` to the side `to`.
pub(crate) fn beside(content: &str, places: &[(f32, f32)], from: &str, to: &str) -> Projected {
    let blank =
        |x: f32, y: f32, size: [f32; 2]| json!({"sections": [], "position": [x, y], "min_size": size});
    let mut nodes = vec![node(1, None, blank(-70.0, -25.0, [140.0, 50.0]))];
    for (k, (x, y)) in places.iter().enumerate() {
        let line = json!({"connector": {"size": 14.0, "content": content, "anchors": [from, to]}});
        let child = merged(blank(*x, *y, [120.0, 44.0]), line);
        nodes.push(node(10 + k as u32, Some(1), child));
    }
    Projected::new(load_map(json!({ "nodes": nodes })))
}

/// The turns, in degrees, and the holds in which the lines of `beside` leave
/// the parent, in the order of their children.
fn leave(p: &Projected, count: usize) -> Vec<(f32, f32)> {
    spray(p, count)
        .iter()
        .map(|line| (line.fans[0].turn.to_degrees(), line.fans[0].hold))
        .collect()
}

/// Of two lines that both go down from one side, the outer leaves it straight
/// out, and the other leans from there, parted from it at once (B74.4 on
/// #453).
///
/// Control: two lines that make a fountain, red: the outer climbs.
#[test]
fn test_projection_the_outer_of_two_lines_that_go_down_leaves_straight_out() {
    for content in ["\u{b7}", "\u{2726} \u{b7} "] {
        let p = beside(content, &[(470.0, 125.0), (640.0, 125.0)], "right", "top");
        let fan = leave(&p, 2);
        assert!(fan[1].0.abs() < 0.1 && fan[0].0 > 9.9, "{content}: {fan:?}");
        // Far off and little lower, where the two part by less.
        let p = beside(content, &[(1800.0, 50.0), (1800.0, 0.0)], "right", "left");
        let fan = leave(&p, 2);
        assert!(
            fan[1].0.abs() < 0.1 && fan[0].0 > 4.9,
            "{content}, far off: {fan:?}"
        );
    }
}

/// Three lines or more that all go down from one side leave as a fountain
/// does (B74.10 on #453): the outermost rises, far from as steeply as an even
/// fan would have it (40 degrees), the others stand evenly down from it, and
/// the first glyph of each is as near the node as in that fan, whose holds
/// stand here.
///
/// Controls, all red: no fountain, where the outermost leaves straight out and
/// four lines are held out 198 units; one whose wide marks keep their gap; and
/// one that rises as steeply as the cap.
#[test]
fn test_projection_three_lines_or_more_rise_as_a_fountain_at_their_node() {
    for (count, even) in [(4, 63.0), (5, 84.0), (7, 127.0)] {
        let places: Vec<_> = (0..count).map(|k| (470.0 + 170.0 * k as f32, 125.0)).collect();
        let fan = leave(&beside("\u{2726} \u{b7} ", &places, "right", "top"), count);
        let outermost = fan[count - 1].0;
        assert!((-23.1..-15.0).contains(&outermost), "{fan:?}");
        let step = (fan[0].0 - outermost) / (count - 1) as f32;
        for two in fan.windows(2) {
            assert!((two[0].0 - two[1].0 - step).abs() < 0.1, "{fan:?}");
        }
        assert!(
            fan.iter().all(|(_, hold)| *hold <= 1.01 * even),
            "{count}: {fan:?}"
        );
    }
}

/// The outermost line of a fountain whose end is level with its start leaves
/// level, and as that end goes down past it, no line of the fan jumps, neither
/// in its turn nor in how far it is held out, whether the others are a
/// fountain without it or not (B74.10 on #453).
///
/// Controls, both red: a path that rises the whole way whatever its range; and
/// marks that come nearer each other in any fan that narrows as far, risen or
/// not.
#[test]
fn test_projection_a_fountain_rises_by_degrees_as_its_outermost_end_passes_level() {
    for count in [3, 4] {
        let mut before: Option<Vec<(f32, f32)>> = None;
        for down in 0..=160 {
            let y = -62.0 + 0.5 * down as f32;
            let mut places = vec![(1800.0, 180.0), (1800.0, 120.0), (1800.0, 60.0)];
            places.truncate(count - 1);
            places.push((1800.0, y));
            let fan = leave(&beside("\u{2726} \u{b7} ", &places, "right", "left"), count);
            if (y + 22.0).abs() < 0.1 {
                let level = fan[count - 1].0;
                assert!(level.abs() < 0.1, "the level line leaves at {fan:?}");
            }
            for (was, is) in before.iter().flatten().zip(&fan) {
                let jumps = (was.0 - is.0).abs() >= 1.5 || (was.1 - is.1).abs() >= 8.0;
                assert!(!jumps, "{count} lines, {y}: {was:?} to {is:?}");
            }
            before = Some(fan);
        }
    }
}

/// A line whose two ends are level stays level beside one that climbs, which
/// makes the room (#453).
///
/// Control: the fan that stands evenly about the normal, its ranges giving
/// way before its step, red: the level line sags.
#[test]
fn test_projection_a_level_line_stays_level_beside_one_that_climbs() {
    let p = beside("\u{b7}", &[(400.0, -22.0), (400.0, -222.0)], "right", "left");
    let lines = spray(&p, 2);
    let off = way(&lines[0].path)
        .iter()
        .map(|at| at.y.abs())
        .fold(0.0, f32::max);
    assert!(off < 0.5, "it goes {off} off its level");
    let climbs = lines[1].fans[0].turn.to_degrees();
    assert!(climbs < -15.0, "the other leaves at {climbs}");
}

/// A line of a fan that is alone on the facing side where it ends arrives as
/// it left, where the way there is steeper than that: both bends are equally
/// full (#453). Where the way is flatter than the turn it leaves in, it has
/// one bend, and arrives straight.
///
/// Controls, both red: no [`geometry::answer`], where the far end arrives in
/// 22 degrees instead of 40; and one that answers a flat way too.
#[test]
fn test_projection_both_bends_of_a_line_are_equally_full() {
    let p = beside("\u{b7}", &[(-230.0, 150.0), (110.0, 150.0)], "bottom", "top");
    for line in spray(&p, 2) {
        let [leaves, arrives] = [0, 1].map(|k| {
            let here = line.attach[k].expect("an end");
            leaves(&from_end(&line.path, k), here.normal)
        });
        assert!(
            leaves.abs() > 20.0 && (leaves - arrives).abs() < 0.5,
            "{leaves}, {arrives}"
        );
        let [back, on] = bends(&way(&line.path));
        assert!((back + on).abs() < 1.0, "{back} and {on}");
    }
    let flat = beside("\u{b7}", &[(400.0, -22.0), (200.0, 40.0)], "right", "left");
    let end = spray(&flat, 2)[1].attach[1].expect("an end");
    let arrives = leaves(&from_end(&spray(&flat, 2)[1].path, 1), end.normal);
    assert!(arrives.abs() < 1.0, "{arrives}");
}

/// Lines from a parent's bottom to a column of children below it come round in
/// one full arc each: none draws a knee, a bend tighter than an eighth of its
/// way (#453).
///
/// Control: a path round a corner that gives up as much of its handles as any
/// other, red: the third draws one of a twelfth.
#[test]
fn test_projection_lines_down_to_a_column_draw_no_knee() {
    let column: Vec<(f32, f32)> = (0..5).map(|k| (200.0, 85.0 + 80.0 * k as f32)).collect();
    let p = beside("\u{2726} \u{b7} ", &column, "bottom", "left");
    let tight: Vec<f32> = spray(&p, 5)
        .iter()
        .map(|line| tightest(&way(&line.path)))
        .collect();
    assert!(tight.iter().all(|t| *t > 0.125), "{tight:?}");
    assert_eq!(crossed(&p, 5), Vec::<String>::new());
}

/// Where the lines of a row choose their own sides, siblings cross nowhere
/// in a level row, and in no more pairs and rows than stand here in one
/// whose tops differ. By 40 at most, it is the one pair that crosses from
/// bottom to top too. By 120, a child that lies higher than its neighbor
/// toward the middle stands in no one's way and keeps the side the ray says,
/// and its line runs beneath the deeper one's.
///
/// Controls, both red: the lines to facing sides put among the others by the
/// turn they are seen in from farther behind; and every `auto` end left on
/// the ray's side (84 pairs of marks in the level rows).
#[test]
fn test_projection_lines_that_choose_their_sides_cross_in_few_rows() {
    let (marks, words) = ("\u{2726} \u{b7} ", "a time to plant ");
    let limits = [
        (0.0, marks, 300, 7, [0, 0]),
        (0.0, words, 150, 5, [0, 0]),
        (40.0, marks, 300, 7, [1, 1]),
        (40.0, words, 150, 5, [0, 0]),
        (120.0, marks, 300, 7, [26, 22]),
        (120.0, words, 300, 5, [4, 4]),
    ];
    let mut over = Vec::new();
    for (uneven, content, rows, most, limit) in limits {
        let found = mixed_crossings(rows, uneven, content, most);
        if found[0] > limit[0] || found[1] > limit[1] {
            over.push(format!("{content:?}, {uneven}: {found:?}, not {limit:?}"));
        }
    }
    assert!(over.is_empty(), "{}", over.join("\n"));
}

/// The most that a line which leaves along `way` turns within `reach` of its
/// start, in degrees.
fn turned_at_start(way: &[Vec2], reach: f32) -> f32 {
    let mut gone = 0.0;
    let mut turned = 0.0;
    let mut was: Option<Vec2> = None;
    for leg in way
        .windows(2)
        .map(|w| w[1] - w[0])
        .filter(|leg| leg.length() > 1e-3)
    {
        turned += was.map_or(0.0, |was| was.angle_to(leg).abs());
        gone += leg.length();
        was = Some(leg);
        if gone > reach {
            break;
        }
    }
    turned.to_degrees()
}

/// A line with control points of its own sets out toward the first of them
/// (B74.5 on #453), on either hand, also where that lies behind the side it
/// leaves. Carried round the start, the point takes the turn with it and
/// nothing jumps.
///
/// Controls, both red: a line with control points that never leans; and one
/// that lets go where a line to a facing side does ([`geometry::lean`]).
#[test]
fn test_projection_a_line_sets_out_toward_its_first_control_point() {
    let square = json!({"min_size": [60.0, 60.0], "sections": []});
    let turn = |angle: f32| {
        // Down from (0, 0) and on to (-240, 130), through a point 120 away.
        let to = Vec2::from_angle(angle.to_radians()).perp() * 120.0;
        let at = to - Vec2::new(-120.0, 65.0);
        let line = json!({
            "content": "\u{b7}", "anchors": ["bottom", "top"], "control_points": [[at.x, at.y]],
        });
        let parent = merged(square.clone(), json!({"position": [-30.0, -60.0]}));
        let child = merged(
            square.clone(),
            json!({"position": [-270.0, 130.0], "connector": line}),
        );
        let nodes = [node(1, None, parent), node(2, Some(1), child)];
        let p = Projected::new(load_map(json!({ "nodes": nodes })));
        let lines = curved(&p);
        lines[0].1.fans[0].turn.to_degrees()
    };
    let mut was = 0.0;
    for angle in 0..=170 {
        let [now, back] = [1.0, -1.0].map(|hand| turn(hand * angle as f32));
        assert!((now + back).abs() < 0.01, "{angle}: {now} and {back}");
        assert!((now - was).abs() < 7.0, "{angle}: from {was} to {now}");
        let leans = match angle {
            0..=30 => now.abs() < 0.01,
            80..=164 => now > 55.0,
            _ => now >= 0.0,
        };
        assert!(leans, "{angle}: {now}");
        was = now;
    }
}

/// No line of the testament map that goes through control points of its own
/// runs out of its node, or into one, and turns on the spot (B74.5 on #453).
/// Isaac's to Esau did, by 83 degrees in its first 20 units.
///
/// Control: a line with control points that never leans, red at four ends.
#[test]
fn test_projection_no_line_with_control_points_turns_on_the_spot() {
    let p = shipped("testament");
    let mut lines = curved(&p);
    lines.retain(|(_, line)| !line.via.is_empty());
    assert!(lines.len() > 12, "{}", lines.len());
    for (id, line) in lines {
        let out = way(&line.path);
        let back: Vec<Vec2> = out.iter().rev().copied().collect();
        let turned = [&out, &back].map(|way| turned_at_start(way, 20.0));
        assert!(turned.iter().all(|t| *t < 65.0), "{id:?}: {turned:?}");
    }
}
