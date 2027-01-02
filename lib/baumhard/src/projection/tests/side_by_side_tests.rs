// SPDX-License-Identifier: MPL-2.0

//! Lines between the same two sides of two nodes run side by side, as one
//! band (#438, ruling B68.1), whichever node each starts from. Read from
//! the inks the projector placed and the ways its lines take.

use std::f32::consts::TAU;

use glam::Vec2;
use serde_json::{json, Value};

use crate::arena::NodeId;
use crate::document::element::DocKind;
use crate::document::format::load;
use crate::document::ids::NodeIdent;
use crate::document::mutation::compose;
use crate::document::mutation::ops::{DocMutation, SpanOp};
use crate::document::tests::writer_support::{place, request, saved, single};
use crate::document::values::Anchor;
use crate::document::writer::EditRequest;
use crate::projection::geometry::Room;
use crate::projection::state::{LineState, UnitBody};
use crate::projection::tests::maps::{ident, kid, kids, load_map, node};
use crate::projection::tests::support::Projected;
use crate::projection::tests::voice_tests::voices;
use crate::projection::tests::word_fan_tests::{inks, over};

/// How two nodes stand to each other: where node 2 is from node 1, and the
/// sides their lines leave node 1 and node 2 by.
#[derive(Clone, Copy, Debug)]
pub(super) struct Stand {
    pub(super) at: Vec2,
    pub(super) sides: [&'static str; 2],
}

/// Two nodes that face each other all round at four distances, and two whose
/// lines turn a corner, hook over, and go round one side.
pub(super) fn stands() -> Vec<Stand> {
    let round = |k: usize| {
        let far = [300.0, 420.0, 700.0, 1100.0][k % 4];
        let at = Vec2::from_angle(k as f32 * 0.6) * far;
        let sides = ["auto"; 2];
        Stand { at, sides }
    };
    let bent = [
        ([800.0, 700.0], ["right", "top"]),
        ([600.0, -200.0], ["right", "bottom"]),
        ([0.0, 400.0], ["right", "right"]),
        ([-60.0, 600.0], ["left", "left"]),
    ];
    let bent = bent.map(|(at, sides)| Stand { at: at.into(), sides });
    (0..12).map(round).chain(bent).collect()
}

/// What the lines hold, by turns.
const TEXTS: [[&str; 2]; 4] = [
    ["the first day ✦ ", "joy and gladness ✦ "],
    ["light by day ✦ ", "· "],
    ["every living thing ✦ ", "─"],
    ["· ", "· "],
];

/// Lines between nodes 1 and 2: what each says, and whether it starts at
/// node 1.
#[derive(Clone, Debug)]
pub(super) struct Pair {
    pub(super) stand: Stand,
    pub(super) lines: Vec<(&'static str, bool)>,
}

impl Pair {
    /// Every line a link, in the order given; `more` is one more, of node 1.
    pub(super) fn map(&self, more: Option<Value>) -> Value {
        let ends = self.stand.sides;
        let mut links = [Vec::new(), Vec::new()];
        for &(text, onward) in &self.lines {
            links[usize::from(!onward)].push(json!({
                "size": 17.0,
                "to": if onward { 2 } else { 1 },
                "anchors": if onward { ends } else { [ends[1], ends[0]] },
                "spans": [{"text": text}],
            }));
        }
        links[0].extend(more);
        let fields = |links: &Value, at: Vec2| json!({"min_size": [120.0, 80.0], "position": at.to_array(), "links": links});
        json!({ "nodes": [
            node(1, None, fields(&json!(links[0]), Vec2::ZERO)),
            node(2, None, fields(&json!(links[1]), self.stand.at)),
        ] })
    }
}

/// Every link of nodes 1 and 2, node 1's first, and whether it is one of
/// those.
pub(super) fn joined(p: &Projected) -> Vec<(NodeId, bool)> {
    let of = |id: u32| kids(&p.doc, ident(&p.doc, id), DocKind::Link);
    let onward = of(1).into_iter().map(|id| (id, true));
    onward.chain(of(2).into_iter().map(|id| (id, false))).collect()
}

pub(super) fn state(p: &Projected, id: NodeId) -> &LineState {
    match p.projector.units.get(&id).map(|u| &u.body) {
        Some(UnitBody::Line(state)) => state,
        _ => panic!("a drawn line"),
    }
}

/// The way a line takes from node 1 to node 2, as points a few units apart.
pub(super) fn way(p: &Projected, (id, onward): (NodeId, bool)) -> Vec<Vec2> {
    let curves = &state(p, id).path;
    let mut points: Vec<Vec2> = curves
        .iter()
        .flat_map(|c| (0..=16).map(move |k| c.point(k as f32 / 16.0)))
        .collect();
    if !onward {
        points.reverse();
    }
    points
}

/// The point of a way nearest `from`.
pub(super) fn nearest(way: &[Vec2], from: Vec2) -> Vec2 {
    let on = |leg: &[Vec2]| {
        let along = leg[1] - leg[0];
        let t = (from - leg[0]).dot(along) / along.length_squared().max(1e-9);
        leg[0] + along * t.clamp(0.0, 1.0)
    };
    let near = |a: &Vec2, b: &Vec2| from.distance(*a).total_cmp(&from.distance(*b));
    way.windows(2).map(on).min_by(near).expect("a way of two points")
}

/// The points of a way in the middle `share` of it.
fn middle(way: &[Vec2], share: f32) -> Vec<Vec2> {
    let whole: f32 = way.windows(2).map(|leg| leg[0].distance(leg[1])).sum();
    let mut gone = 0.0;
    let mut kept = Vec::new();
    for leg in way.windows(2) {
        gone += leg[0].distance(leg[1]);
        if (gone / whole - 0.5).abs() < 0.5 * share {
            kept.push(leg[1]);
        }
    }
    kept
}

/// Whether two ways cross.
fn cross(a: &[Vec2], b: &[Vec2]) -> bool {
    let side = |leg: &[Vec2], q: Vec2| (leg[1] - leg[0]).perp_dot(q - leg[0]);
    let apart = |leg: &[Vec2], by: &[Vec2]| side(leg, by[0]) * side(leg, by[1]) < 0.0;
    a.windows(2)
        .any(|one| b.windows(2).any(|two| apart(one, two) && apart(two, one)))
}

/// How tall the letters of `text` are on a level line; of marks, the greater
/// of the height and the width of one, for they are read either way.
fn tall(text: &'static str) -> f32 {
    let stand = Stand {
        at: Vec2::new(700.0, 0.0),
        sides: ["auto"; 2],
    };
    let pair = Pair {
        stand,
        lines: vec![(text, true)],
    };
    let p = Projected::new_shared(load_map(pair.map(None)));
    let inks = inks(&p, joined(&p)[0].0);
    if !text.contains(char::is_alphabetic) {
        return inks[0].size.max_element();
    }
    let low = inks.iter().map(|ink| ink.max().y).fold(f32::MIN, f32::max);
    low - inks.iter().map(|ink| ink.origin.y).fold(f32::MAX, f32::min)
}

/// Two, three and four lines between the same two sides, of words, of words
/// and marks, and of marks, level, slanted, bent and hooked, long and short,
/// each started from either node: no two letters overlap and no two lines
/// cross. Four lines of words between nodes 300 units apart have no room to
/// come over, and are not asked for the letters. Where the nodes stand far
/// enough apart for them to run on, there lies two to three times the height
/// of their letters between each two neighbors, for marks of their own size
/// up to four, which clear each other by their gap; and the band runs evenly
/// about the way one line alone takes.
#[test]
fn test_projection_lines_between_two_sides_run_side_by_side() {
    let talls = TEXTS.map(|texts| texts.map(tall));
    let mut wrong = Vec::new();
    let mut read = 0;
    for (n, &stand) in stands().iter().enumerate() {
        for (texts, talls) in TEXTS.iter().zip(talls) {
            let lone = Pair {
                stand,
                lines: vec![(texts[0], true)],
            };
            let lone = Projected::new_shared(load_map(lone.map(None)));
            let lone = way(&lone, joined(&lone)[0]);
            for count in 2..=4 {
                // By turns from either node, and all from one.
                let onward = |k: usize| k.is_multiple_of(2) || n % 3 == 2;
                let said = |k: usize| (texts[k % 2], onward(k));
                let pair = Pair {
                    stand,
                    lines: (0..count).map(said).collect(),
                };
                let p = Projected::new_shared(load_map(pair.map(None)));
                let lines = joined(&p);
                assert!(lines.is_sorted(), "in the order of their ids");
                let mut own: Vec<usize> = (0..count).collect();
                own.sort_by_key(|&k| !onward(k));
                let own: Vec<f32> = own.iter().map(|k| talls[k % 2]).collect();
                let ways: Vec<Vec<Vec2>> = lines.iter().map(|&l| way(&p, l)).collect();
                let inks: Vec<_> = lines.iter().map(|l| inks(&p, l.0)).collect();
                let mut fail = |what: String| wrong.push(format!("{stand:?} {count} of {texts:?}: {what}"));
                for b in 1..count {
                    for a in 0..b {
                        let most = inks[a].iter().flat_map(|x| inks[b].iter().map(|y| over(x, y)));
                        let most = most.fold(f32::MIN, f32::max);
                        let crowded = count == 4 && stand.at.length() < 301.0 && own.iter().all(|&t| t > 8.0);
                        if most > 0.0 && !crowded {
                            fail(format!("letters of {a} and {b} by {most}"));
                        }
                        if cross(&ways[a], &ways[b]) {
                            fail(format!("{a} and {b} cross"));
                        }
                    }
                }
                if stand.at.length() < 600.0 {
                    continue;
                }
                for k in 1..count {
                    let height = own[k - 1].max(own[k]);
                    let most = if height < 5.0 { 4.0 } else { 3.0 };
                    for q in middle(&ways[k], 0.3) {
                        let apart = q.distance(nearest(&ways[k - 1], q));
                        let air = (apart - 0.5 * (own[k - 1] + own[k])) / height;
                        if !(1.9..=most).contains(&air) {
                            fail(format!("{air} heights of air before {k}"));
                        }
                        read += 1;
                    }
                }
                for q in middle(&ways[0], 0.3) {
                    let over = nearest(&ways[count - 1], q);
                    let out = (over - q).normalize();
                    let edges = q - out * 0.5 * own[0] + over + out * 0.5 * own[count - 1];
                    let off = (0.5 * edges).distance(nearest(&lone, 0.5 * edges));
                    if off > 6.0 {
                        fail(format!("{off} beside the way of one"));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
    assert!(read > 2000, "{read} places read");
}

/// What `a` and `b` do that two lines should not: their letters overlap, by
/// how much, or they cross.
fn meet(p: &Projected, a: (NodeId, bool), b: (NodeId, bool)) -> Option<String> {
    let (inks_a, inks_b) = (inks(p, a.0), inks(p, b.0));
    let most = inks_a.iter().flat_map(|x| inks_b.iter().map(|y| over(x, y)));
    let most = most.fold(f32::MIN, f32::max);
    let crosses = cross(&way(p, a), &way(p, b));
    (most > 0.0 || crosses).then(|| format!("overlap by {most}, cross: {crosses}"))
}

/// Node 1 with nodes 3, 2 and 4 round it, `step` degrees apart and `away`
/// from it, the middle one in the `turn`th sixteenth of a turn: each other
/// one with its connector, and the middle one with `count` lines, started
/// from either node by turns. All of words of one `size`.
pub(crate) fn beside(turn: usize, away: f32, step: f32, count: usize, size: f32) -> Value {
    let said = ["the first day ", "joy and gladness ", "light by day "];
    let line = |to: u32, k: usize| json!({"size": size, "to": to, "spans": [{"text": said[k]}]});
    let from = |odd: usize| (0..count).filter(move |k| k % 2 == odd);
    let round = |id: u32, by: f32, mut fields: Value| {
        let at = Vec2::from_angle(turn as f32 * TAU / 16.0 + (by * step).to_radians()) * away;
        fields["min_size"] = json!([120.0, 80.0]);
        fields["position"] = json!(at.to_array());
        node(id, Some(1), fields)
    };
    let own = || json!({"connector": {"size": size, "spans": [{"text": said[0]}]}});
    let onward: Vec<Value> = from(0).map(|k| line(2, k)).collect();
    let back: Vec<Value> = from(1).map(|k| line(1, k)).collect();
    json!({ "nodes": [
        node(1, None, json!({"min_size": [120.0, 80.0], "position": [0.0, 0.0], "links": onward})),
        round(2, 0.0, json!({"links": back})),
        round(3, -1.0, own()),
        round(4, 1.0, own()),
    ] })
}

/// What room the band of nodes 1 and 2 has: the smaller of its two ends'.
pub(super) fn room(p: &Projected) -> Room {
    let fans = state(p, joined(p)[0].0).fans;
    let [one, two] = fans.map(|f| f.band.expect("a line of a band").room);
    one.least(two)
}

/// A band beside near siblings' lines gives way to them: its lines draw
/// closer together, and none crosses a sibling's or another of its own, or
/// lies over its letters. Where the siblings stand clear, and where there is
/// none, it keeps all its room.
#[test]
fn test_projection_a_band_gives_way_to_the_lines_beside_it() {
    let mut wrong = Vec::new();
    let mut gave = 0;
    let crowds = [
        (600.0, 20.0, 2),
        (700.0, 20.0, 2),
        (400.0, 26.0, 2),
        (500.0, 26.0, 3),
    ];
    for turn in 0..16 {
        for (away, step, count) in crowds {
            for size in [12.0, 14.0, 17.0] {
                let p = Projected::new_shared(load_map(beside(turn, away, step, count, size)));
                let beside = [3, 4].map(|id| (kid(&p.doc, ident(&p.doc, id), DocKind::Connector), true));
                let lines = joined(&p);
                assert_eq!(lines.len(), count);
                for (k, &line) in lines.iter().enumerate() {
                    for &other in beside.iter().chain(&lines[..k]) {
                        let met = meet(&p, line, other);
                        wrong.extend(met.map(|m| format!("{turn} {away} {step} {count} {size}: {m}")));
                    }
                }
                gave += usize::from(room(&p) != Room::ALL);
            }
        }
        let clear = Projected::new_shared(load_map(beside(turn, 500.0, 60.0, 3, 17.0)));
        assert_eq!(room(&clear), Room::ALL, "{turn}: nothing is near");
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
    assert!(gave > 50, "{gave} bands gave way");
}

/// As a sibling is moved toward a band and away again, the band gives way in
/// place as in a full projection, and takes its room back.
#[test]
fn test_projection_a_band_gives_way_in_place_as_in_full() {
    let mut p = Projected::new_shared(load_map(beside(1, 500.0, 60.0, 2, 17.0)));
    let sibling = ident(&p.doc, 4);
    let mut rooms = vec![room(&p)];
    for by in [40.0_f32, 26.0, 20.0, 26.0, 60.0] {
        let at = Vec2::from_angle(TAU / 16.0 + by.to_radians()) * 500.0;
        p.apply(place(vec![sibling], at)).unwrap();
        p.check().unwrap_or_else(|e| panic!("{by}: {e}"));
        rooms.push(room(&p));
    }
    assert_eq!([rooms[0], rooms[5]], [Room::ALL; 2], "{rooms:?}");
    assert!(rooms[3].air < rooms[0].air, "{rooms:?}");
}

/// A band gives way in place too where the path beside it changes for what
/// is moved at that path's other end: node 5, beside the line from node 1 to
/// node 2, whose band leads on to node 4.
#[test]
fn test_projection_a_band_gives_way_to_a_path_changed_at_its_other_end() {
    let mut gave = 0;
    for turn in 0..16 {
        for between in [20.0_f32, 26.0] {
            let out = |by: f32| Vec2::from_angle(turn as f32 * TAU / 16.0 + by.to_radians()) * 500.0;
            let at = |to: Vec2| json!({"min_size": [120.0, 80.0], "position": to.to_array()});
            let line = json!({"size": 17.0, "spans": [{"text": "the first day "}]});
            let mut child = [out(0.0), out(170.0), out(0.0) - out(between)].map(at);
            child[0]["connector"] = line.clone();
            child[1]["connector"] = line.clone();
            child[2]["connector"] = json!({"spans": []});
            let mut link = line;
            link["to"] = json!(4);
            child[0]["links"] = json!([link, link]);
            let [two, five, four] = child;
            let mut p = Projected::new_shared(load_map(json!({ "nodes": [
                node(1, None, at(Vec2::ZERO)),
                node(2, Some(1), two),
                node(5, Some(1), five),
                node(4, Some(1), four),
            ] })));
            let (banded, moved) = (kid(&p.doc, ident(&p.doc, 2), DocKind::Link), ident(&p.doc, 5));
            let room = |p: &Projected| state(p, banded).fans[0].band.expect("a band").room;
            for by in [8.0, -8.0, 30.0, -30.0, 170.0] {
                let before = room(&p);
                p.apply(place(vec![moved], out(by))).unwrap();
                p.check().unwrap_or_else(|e| panic!("{turn} {between} {by}: {e}"));
                gave += usize::from(before != room(&p));
            }
        }
    }
    assert!(gave > 10, "{gave} changes of room");
}

/// A line with control points beside one without, each of its own size, and
/// so with a lead of its own at the far node: it takes the side it bends to,
/// and neither crosses the other or lies over its letters.
#[test]
fn test_projection_a_bent_line_of_another_size_crosses_none() {
    for sizes in [
        [17.0, 12.0],
        [14.0, 17.0],
        [20.0, 12.0],
        [12.0, 24.0],
        [14.0, 14.0],
    ] {
        for bend in [120.0, -120.0] {
            let fields = |at: [f32; 2]| json!({"min_size": [120.0, 80.0], "position": at});
            let mut far = fields([600.0, 100.0]);
            far["connector"] = json!({"size": sizes[0], "spans": [{"text": "the first day ✦ "}]});
            far["links"] = json!([{"size": sizes[1], "to": 1, "control_points": [[0.0, bend]],
                "spans": [{"text": "joy and gladness ✦ "}]}]);
            let nodes = [node(1, None, fields([0.0, 0.0])), node(2, Some(1), far)];
            let p = Projected::new_shared(load_map(json!({ "nodes": nodes })));
            let two = ident(&p.doc, 2);
            let [plain, bent] =
                [DocKind::Connector, DocKind::Link].map(|kind| (kid(&p.doc, two, kind), true));
            assert_eq!(meet(&p, plain, bent), None, "{sizes:?} {bend}");
        }
    }
}

/// The places of the lines in their band, in the order of [`joined`].
fn places(p: &Projected) -> Vec<Option<f32>> {
    let aside = |(id, _)| state(p, id).fans[0].band.map(|b| b.aside[1]);
    joined(p).into_iter().map(aside).collect()
}

/// A line with control points of its own, and a straight one, take a place
/// in the fan and none in the band: the one still goes through its points,
/// the other straight, neither across a line of the band or over its
/// letters, and the band runs as it would alone.
#[test]
fn test_projection_a_line_with_a_way_of_its_own_joins_no_band() {
    let stand = Stand {
        at: Vec2::new(800.0, 0.0),
        sides: ["right", "left"],
    };
    let pair = Pair {
        stand,
        lines: vec![("the first day ✦ ", true), ("joy and gladness ✦ ", false)],
    };
    // An offset from midway between the two nodes.
    let point = Vec2::new(0.0, 290.0);
    let ways = [
        json!({"control_points": [point.to_array()]}),
        json!({"control_points": [(-point).to_array()]}),
        json!({"straight": true}),
    ];
    for own in ways {
        let mut line = json!({"to": 2, "anchors": stand.sides, "spans": [{"text": "a new song ✦ "}]});
        line.as_object_mut()
            .unwrap()
            .extend(own.as_object().unwrap().clone());
        let p = Projected::new_shared(load_map(pair.map(Some(line))));
        let (lines, at) = (joined(&p), places(&p));
        assert_eq!(
            at.iter().map(Option::is_some).collect::<Vec<_>>(),
            [true, false, true]
        );
        let its = way(&p, lines[1]);
        if let Some(offset) = own.get("control_points") {
            let y = offset[0][1].as_f64().unwrap() as f32;
            let through = Vec2::new(460.0, 40.0 + y);
            assert!(nearest(&its, through).distance(through) < 1.0);
            // On the side of the band it bends to, at both ends.
            let turns = state(&p, lines[1].0).fans.map(|f| f.turn * y.signum());
            assert!(turns[0] > 0.0 && turns[1] < 0.0, "{turns:?}");
        } else {
            assert_eq!(state(&p, lines[1].0).path.len(), 1, "straight");
        }
        for other in [lines[0], lines[2]] {
            assert!(!cross(&its, &way(&p, other)), "{own} crosses");
            let (a, b) = (inks(&p, lines[1].0), inks(&p, other.0));
            let most = a.iter().flat_map(|x| b.iter().map(|y| over(x, y)));
            assert!(most.fold(f32::MIN, f32::max) <= 0.0, "{own} meets letters");
        }
        let two = Projected::new_shared(load_map(pair.map(None)));
        let alone = places(&two);
        assert_eq!([at[0], at[2]], [alone[0], alone[1]]);
    }
}

/// An edit in place equals a full projection when a line joins the band,
/// turns round in it, holds something else, or leaves it, and when either
/// node moves; and each moves the lines it should.
#[test]
fn test_projection_a_band_edited_in_place_equals_a_full_projection() {
    let stand = Stand {
        at: Vec2::new(640.0, 260.0),
        sides: ["auto"; 2],
    };
    let pair = Pair {
        stand,
        lines: vec![
            ("the first day ✦ ", true),
            ("· ", true),
            ("light by day ✦ ", true),
        ],
    };
    let mut p = Projected::new_shared(load_map(pair.map(None)));
    let (one, two) = (ident(&p.doc, 1), ident(&p.doc, 2));
    let step = |p: &mut Projected, edit: EditRequest, lines: usize| {
        let label = edit.label.clone();
        let before = places(p);
        let was = way(p, joined(p)[0]);
        p.apply(edit).unwrap();
        p.check().unwrap_or_else(|e| panic!("{label}: {e}"));
        let now = places(p);
        assert_eq!(now.len(), lines, "{label}");
        assert!(now.iter().all(Option::is_some) || lines == 1, "{label}: {now:?}");
        assert!(before != now || was != way(p, joined(p)[0]), "{label}");
    };
    let remove = |line: NodeId| vec![compose::remove_links(vec![line])];
    let back = |p: &Projected| compose::connect(&p.doc, &[two], one, false).unwrap();
    let steps = back(&p);
    step(&mut p, EditRequest::new(steps, "a line joins"), 4);
    let steps = remove(kid(&p.doc, two, DocKind::Link));
    step(&mut p, EditRequest::new(steps, "it leaves"), 3);
    let steps = [remove(joined(&p)[2].0), back(&p)]
        .into_iter()
        .flatten()
        .collect();
    step(&mut p, EditRequest::new(steps, "a line turns round"), 3);
    let marks = joined(&p)[1].0;
    let words = DocMutation::Span(SpanOp::SetText("joy and gladness ✦ ".into()));
    let span = kid(&p.doc, marks, DocKind::Span);
    step(
        &mut p,
        request(single(DocKind::Span, words), vec![span], "marks become words"),
        3,
    );
    step(&mut p, place(vec![two], Vec2::new(700.0, -340.0)), 3);
    step(&mut p, place(vec![one], Vec2::new(-90.0, 120.0)), 3);
    for left in [2, 1] {
        let steps = remove(joined(&p)[0].0);
        step(&mut p, EditRequest::new(steps, "a line leaves"), left);
    }
    assert_eq!(places(&p), [None], "one alone is no band");
}

/// How far each way moved, at the most, from one lay to the next.
pub(super) fn moved(before: &[Vec<Vec2>], after: &[Vec<Vec2>]) -> f32 {
    let far = |a: &Vec<Vec2>, b: &Vec<Vec2>| a.iter().map(|&p| p.distance(nearest(b, p))).fold(0.0, f32::max);
    before
        .iter()
        .zip(after)
        .map(|(a, b)| far(a, b))
        .fold(0.0, f32::max)
}

/// As a sibling is dragged past a band, two units at a time, the band eases
/// where it gives way: no step moves a line of it by more than a letter's
/// height, but where the sibling's own line leaves by another side (#443).
#[test]
fn test_projection_a_band_eases_where_it_gives_way() {
    let (away, tall) = (800.0_f32, tall("the first day "));
    let mut wrong = Vec::new();
    let mut gave = 0;
    for (turn, count) in [(1, 2), (2, 3), (7, 2), (14, 3)] {
        let mut map = beside(turn, away, 40.0, count, 17.0);
        map["nodes"].as_array_mut().expect("nodes").pop();
        let mut p = Projected::new_shared(load_map(map));
        let sibling = ident(&p.doc, 3);
        let line = kid(&p.doc, sibling, DocKind::Connector);
        let lines = joined(&p);
        let mut was: Option<(Vec<Vec<Vec2>>, [Anchor; 2], Room)> = None;
        let mut by = 21.0_f32;
        while by > 4.0 {
            let at = Vec2::from_angle(turn as f32 * TAU / 16.0 - by.to_radians()) * away;
            p.apply(place(vec![sibling], at)).unwrap();
            let sides = state(&p, line).attach.map(|a| a.expect("an end").side);
            let ways: Vec<_> = lines.iter().map(|&l| way(&p, l)).collect();
            if let Some((before, _, _)) = was.as_ref().filter(|(_, on, _)| *on == sides) {
                let moved = moved(before, &ways) / tall;
                if moved > 1.0 {
                    wrong.push(format!(
                        "{turn} {count} {by:.1}: {moved:.2} letters, to {:?}",
                        room(&p)
                    ));
                }
            }
            gave += usize::from(was.is_some_and(|(_, _, had)| had != room(&p)));
            was = Some((ways, sides, room(&p)));
            by -= (2.0 / away).to_degrees();
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
    assert!(
        gave > 20,
        "the bands gave way or took their room back in {gave} steps"
    );
}

/// The middles of the letters of a lone line of words, x and y, of each text
/// of [`test_projection_a_lone_line_of_words_draws_as_before`] in each of its
/// places: as they were drawn before a line opened for a label (#443).
#[rustfmt::skip]
const LONE: [[f32; 84]; 2] = [
    [
        260.4, 39.8, -138.6, 189.1, 60.0, 290.6, 410.4, 165.0, 211.3, -111.1, -64.5, -259.3,
        373.4, 39.8, 11.5, 225.1, 202.7, 290.2, 583.0, 124.2, 353.4, -83.0, 96.1, -271.7, 174.1,
        39.8, -203.6, 112.7, 7.3, 263.1, 238.2, 205.8, 159.8, -93.6, -147.3, -202.5, 174.1,
        39.8, -289.5, 153.5, -82.7, 290.2, 238.2, 205.8, 68.2, -138.5, -225.8, -248.1, 261.3,
        -76.2, -151.4, 40.0, 60.0, 221.8, 415.9, 13.7, 195.1, -248.7, -37.2, -423.9, 260.4,
        39.8, -139.3, 189.6, 60.0, 289.5, 410.4, 165.0, 210.2, -110.4, -64.0, -259.2, 260.1,
        39.9, -138.6, 189.1, 60.0, 290.6, 410.7, 165.0, 210.4, -110.8, -64.9, -259.6,
    ],
    [
        258.3, 40.8, -142.3, 192.2, 60.0, 295.7, 408.6, 165.2, 207.9, -107.6, -66.2, -261.7,
        362.2, 40.8, 7.9, 228.0, 204.9, 308.4, 602.6, 136.0, 353.5, -85.2, 89.6, -286.1, 145.5,
        40.8, -203.7, 114.1, 10.9, 282.6, 214.3, 195.0, 156.6, -90.3, -146.5, -199.7, 145.5,
        40.8, -291.9, 155.9, -85.7, 273.7, 214.3, 195.0, 62.4, -130.2, -222.3, -234.9, 257.7,
        -75.6, -152.8, 40.4, 60.0, 193.4, 411.4, 12.4, 195.0, -249.8, -40.0, -429.2, 258.3,
        40.8, -141.6, 191.3, 59.7, 291.5, 408.6, 165.2, 209.1, -107.9, -66.6, -260.3, 257.5,
        41.5, -142.3, 192.2, 60.0, 295.7, 408.5, 165.5, 209.2, -108.2, -64.9, -258.7,
    ],
];

/// A line of words by itself, with no label, is laid as it was before a line
/// opened for a label or a crossing: where its text turns over on its way to
/// stand upright, what is left of the way stands half before its words and
/// half after. Read off where the letters are drawn, over nodes all round one
/// another and the sides a line may leave them by. The way itself is of #450:
/// its handles end where the room ahead of them does, and it comes round into
/// a side a quarter turned in one sweep.
///
/// Control: with what is left put before or after the words by which way they
/// are turned, as in a part of a line that opens, red.
#[test]
fn test_projection_a_lone_line_of_words_draws_as_before() {
    let sides = [
        ["auto", "auto"],
        ["right", "right"],
        ["left", "auto"],
        ["left", "left"],
        ["top", "top"],
        ["right", "left"],
        ["bottom", "top"],
    ];
    let places = [
        (400.0, 0.0),
        (-400.0, 300.0),
        (0.0, 500.0),
        (700.0, 250.0),
        (300.0, -300.0),
        (-250.0, -600.0),
    ];
    let mut wrong = Vec::new();
    for (text, middles) in ["because ", "כל נחלים "].into_iter().zip(LONE) {
        let cases = sides.iter().flat_map(|sides| places.map(|at| (*sides, at)));
        for ((sides, (x, y)), middle) in cases.zip(middles.as_chunks::<2>().0) {
            let stand = Stand {
                at: Vec2::new(x, y),
                sides,
            };
            let lines = vec![(text, true)];
            let p = Projected::new_shared(load_map(Pair { stand, lines }.map(None)));
            let inks = inks(&p, joined(&p)[0].0);
            let sum: Vec2 = inks.iter().map(|ink| ink.center()).sum();
            let off = sum / inks.len() as f32 - Vec2::new(middle[0], middle[1]);
            // Written to a tenth.
            if off.abs().max_element() > 0.1 {
                wrong.push(format!("{text:?} by {sides:?} to {x}, {y}: {off} "));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Where each line of `p` is drawn, every node's in the order the file has
/// them: the curves it runs along, and its words' places where it is a far
/// line, which has none.
fn drawn(p: &Projected) -> Vec<String> {
    let nodes = (1..=4).filter_map(|id| p.doc.node_by_ident(NodeIdent(id)));
    let lines = nodes.flat_map(|node| {
        let of = |kind| kids(&p.doc, node, kind);
        of(DocKind::Connector).into_iter().chain(of(DocKind::Link))
    });
    lines
        .map(|id| match state(p, id).path.as_slice() {
            [] => format!("{:?}", voices(p, id).map(|v| (v.words, v.beats))),
            path => format!("{path:?}"),
        })
        .collect()
}

/// Lines between the same two nodes keep their places over a save and a load
/// (#453): which of them lies on which side hangs on the file alone, not on
/// which was made first. Node 2 has a link each way with node 1 before it is
/// moved under node 1, whose connector to it is then the youngest line and
/// the first in the file; and so near and far, as a weave, and after a link
/// more, an undo and a redo.
#[test]
fn test_projection_lines_of_a_pair_keep_their_places_over_a_reload() {
    let mut wrong = Vec::new();
    for (away, far, crossings) in [(500.0, false, 0), (500.0, false, 2), (1500.0, true, 0)] {
        for turn in 0..8 {
            let at = Vec2::from_angle(turn as f32 * TAU / 8.0 + 0.2) * away;
            let link = |to: u32, text: &str| json!({"to": to, "size": 17.0, "far": far, "crossings": crossings, "spans": [{"text": text}]});
            let fields = |at: Vec2, links: Value| json!({"min_size": [120.0, 80.0], "position": at.to_array(), "links": links});
            let mut p = Projected::new_shared(load_map(json!({ "nodes": [
                node(1, None, fields(Vec2::ZERO, json!([link(2, "the first day ")]))),
                node(2, None, fields(at, json!([link(1, "joy and gladness ")]))),
            ] })));
            let [one, two] = [1, 2].map(|id| ident(&p.doc, id));
            let before = drawn(&p);
            let under = compose::reparent(&p.doc, &[two], one).unwrap();
            p.apply(EditRequest::new(under, "reparent")).unwrap();
            let mut agrees = |p: &Projected, what: &str| {
                let again = Projected::new_shared(load(&saved(&p.doc)).unwrap());
                if drawn(p) != drawn(&again) {
                    wrong.push(format!("{away} {crossings} {turn} {what}"));
                }
            };
            agrees(&p, "reparent");
            assert_ne!(
                drawn(&p),
                before,
                "{away} {crossings} {turn}: three lines stand otherwise"
            );
            p.doc.undo();
            p.sync_and_discard();
            assert_eq!(drawn(&p), before, "{away} {crossings} {turn}");
            p.doc.redo();
            p.sync_and_discard();
            agrees(&p, "redo");
            let more = compose::connect(&p.doc, &[one], two, far).unwrap();
            p.apply(EditRequest::new(more, "connect")).unwrap();
            agrees(&p, "connect");
            p.check()
                .unwrap_or_else(|e| panic!("{away} {crossings} {turn}: {e}"));
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// So do two far lines that leave a node in one direction, where the one that
/// the file has first keeps its way and the other leans (#453): here node 2's,
/// made after node 3's.
#[test]
fn test_projection_far_lines_in_one_direction_keep_their_places_over_a_reload() {
    let fields = |x: f32, text: &str, links: Value| json!({"min_size": [120.0, 80.0], "position": [x, 0.0], "links": links, "sections": [{"spans": [{"text": text}]}]});
    let back = json!([{"to": 1, "far": true}]);
    let mut p = Projected::new_shared(load_map(json!({ "nodes": [
        node(1, None, fields(0.0, "the trunk", json!([]))),
        node(2, None, fields(1500.0, "the near one", json!([]))),
        node(3, None, fields(3000.0, "the one behind", back)),
    ] })));
    let [one, two] = [1, 2].map(|id| ident(&p.doc, id));
    let link = compose::connect(&p.doc, &[two], one, true).unwrap();
    p.apply(EditRequest::new(link, "connect")).unwrap();
    p.check().unwrap();
    let again = Projected::new_shared(load(&saved(&p.doc)).unwrap());
    let said = drawn(&p);
    assert_ne!(said[0], said[1]);
    assert_eq!(said, drawn(&again));
}
