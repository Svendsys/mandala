// SPDX-License-Identifier: MPL-2.0

//! Lines between the same two sides that ask to cross are woven (#443,
//! rulings B70.1 and B70.2). Read from the inks the projector placed and
//! the ways its lines take.

use glam::Vec2;
use serde_json::{json, Value};

use crate::arena::NodeId;
use crate::document::element::DocKind;
use crate::document::mutation::compose;
use crate::document::mutation::ops::{DocMutation, LabelOp, PathOp};
use crate::document::tests::writer_support::{place, request, single};
use crate::document::writer::EditRequest;
use crate::flow::{inked, Curve, PlacedGlyph, Rect};
use crate::gfx_structs::run::RunShape;
use crate::projection::tests::connector_tests::line;
use crate::projection::tests::hide_tests::{drawn, label_box_of};
use crate::projection::tests::maps::{ident, kid, load_map};
use crate::projection::tests::side_by_side_tests::{joined, state, way, Pair, Stand};
use crate::projection::tests::support::{fonts, Projected};
use crate::projection::tests::word_fan_tests::{inks, over};

/// What the lines say, by turns: words, words and marks, and marks.
const TEXTS: [[&str; 4]; 4] = [
    [
        "one sows and another reaps ✦ ",
        "that both may rejoice together ✦ ",
        "two are better than one ✦ ",
        "is not quickly broken ✦ ",
    ],
    [
        "abide in me ✦ ",
        "and I in you ✦ ",
        "a threefold cord ✦ ",
        "I will go ✦ ",
    ],
    ["all thy waves ✦ ", "• ", "much fruit ✦ ", "✦ "],
    ["• ", "✦ ", "• ", "• "],
];

/// `count` of `texts` between two nodes that ask to cross `crossings` times,
/// started from either by turns.
fn woven(stand: Stand, texts: &[&'static str], count: usize, crossings: usize) -> Projected {
    Projected::new_shared(load_map(asking(stand, texts, count, crossings)))
}

fn asking(stand: Stand, texts: &[&'static str], count: usize, crossings: usize) -> Value {
    let lines = (0..count).map(|k| (texts[k], k.is_multiple_of(2))).collect();
    let mut map = Pair { stand, lines }.map(None);
    map["nodes"][0]["links"][0]["crossings"] = json!(crossings);
    map
}

/// Where two ways cross, in the order the first comes to them, and how far
/// along it each lies.
pub(super) fn crosses(a: &[Vec2], b: &[Vec2]) -> Vec<(Vec2, f32)> {
    let mut gone = 0.0;
    let mut out: Vec<(Vec2, f32)> = Vec::new();
    for one in a.windows(2) {
        let along = one[1] - one[0];
        for two in b.windows(2) {
            let other = two[1] - two[0];
            let turn = along.perp_dot(other);
            let t = (two[0] - one[0]).perp_dot(other) / turn;
            let u = (two[0] - one[0]).perp_dot(along) / turn;
            let at = gone + along.length() * t;
            // One where two legs meet is found on both, or by a hair on
            // neither.
            let on = |share: f32| (-1e-3..=1.001).contains(&share);
            let anew = out.last().is_none_or(|(_, last)| at - last > 1.0);
            if anew && on(t) && on(u) {
                out.push((one[0] + along * t, at));
            }
        }
        gone += along.length();
    }
    out
}

/// Whether two inks lie on each other: of letters, their boxes; of marks,
/// whose boxes' corners hold no ink, the ellipses in them.
fn lies_on(a: &Rect, b: &Rect, marks: bool) -> bool {
    let apart = (a.center() - b.center()) / (0.5 * (a.size + b.size));
    over(a, b) > 0.0 && (!marks || apart.length() < 1.0)
}

/// How far a box is from a point.
fn from_point(ink: &Rect, at: Vec2) -> f32 {
    let off = (ink.center() - at).abs() - 0.5 * ink.size;
    off.max(Vec2::ZERO).length()
}

/// How far along a way its point nearest `from` lies.
fn along(way: &[Vec2], from: Vec2) -> f32 {
    let mut gone = 0.0;
    let mut best = (f32::MAX, 0.0);
    for leg in way.windows(2) {
        let on = leg[1] - leg[0];
        let t = ((from - leg[0]).dot(on) / on.length_squared().max(1e-9)).clamp(0.0, 1.0);
        let off = from.distance(leg[0] + on * t);
        if off < best.0 {
            best = (off, gone + on.length() * t);
        }
        gone += on.length();
    }
    best.1
}

/// Two nodes that face each other, the second `at` this from the first.
fn facing(x: f32, y: f32) -> Stand {
    Stand {
        at: Vec2::new(x, y),
        sides: ["auto"; 2],
    }
}

/// One line's glyphs in the order they run in: each one's letter, and its
/// ink, none for a space.
fn letters(p: &Projected, id: NodeId) -> Vec<(usize, Option<Rect>)> {
    let (body, _) = line(&p.projector, id);
    let run = inked(&body.run, fonts().fonts());
    let letter = |g: &PlacedGlyph| {
        let pen = g.pos + Vec2::new(0.0, run.baseline());
        let ink = run.glyphs[g.glyph as usize].ink;
        (
            g.glyph as usize,
            ink.map(|ink| Rect::new(pen + ink.min, ink.max - ink.min)),
        )
    };
    body.placed.glyphs.iter().map(letter).collect()
}

/// Every crossing of two of the lines along their ways, which of the two
/// runs on over the other, and how far along each it lies.
fn turns(p: &Projected, lines: &[(NodeId, bool)]) -> Vec<Vec<(f32, bool)>> {
    let ways: Vec<_> = lines.iter().map(|&line| way(p, line)).collect();
    let all: Vec<_> = lines.iter().map(|line| inks(p, line.0)).collect();
    let near = |line: usize, at: Vec2| {
        all[line]
            .iter()
            .map(|ink| from_point(ink, at))
            .fold(f32::MAX, f32::min)
    };
    let long = |way: &[Vec2]| way.windows(2).map(|leg| leg[0].distance(leg[1])).sum::<f32>();
    let mut turns = vec![Vec::new(); lines.len()];
    for a in 0..lines.len() {
        for b in a + 1..lines.len() {
            let at = |one: usize, other: usize| {
                let mut found = crosses(&ways[one], &ways[other]);
                // At the point where all of them leave a node none crosses.
                found.retain(|(_, gone)| (20.0..long(&ways[one]) - 20.0).contains(gone));
                found
            };
            for (one, other) in [(a, b), (b, a)] {
                let over = |x: Vec2| near(one, x) < near(other, x);
                turns[one].extend(at(one, other).into_iter().map(|(x, gone)| (gone, over(x))));
            }
        }
    }
    for turns in &mut turns {
        turns.sort_by(|a, b| a.0.total_cmp(&b.0));
    }
    turns
}

/// What is wrong with a band of `count` lines: a letter on another line's,
/// a line that does not pass over and under by turns, or a line of words
/// that opens inside a word, whose text does not go on, or a part of which
/// holds no word of two letters.
fn faults(p: &Projected, texts: &[&str]) -> Vec<String> {
    let lines = joined(p);
    let mut wrong = Vec::new();
    let all: Vec<_> = lines.iter().map(|line| inks(p, line.0)).collect();
    let marks = !texts[..lines.len()]
        .iter()
        .any(|text| text.contains(char::is_alphabetic));
    for (a, one) in all.iter().enumerate() {
        for (b, other) in all.iter().enumerate().skip(a + 1) {
            if one.iter().any(|x| other.iter().any(|y| lies_on(x, y, marks))) {
                wrong.push(format!("{a} lies on {b}"));
            }
        }
    }
    let turns = turns(p, &lines);
    for (k, turns) in turns.iter().enumerate() {
        if turns.windows(2).any(|two| two[0].1 == two[1].1) {
            wrong.push(format!("{k} does not weave: {turns:?}"));
        }
    }
    // Joined lists node 1's lines first, those of the texts at even places.
    let count = lines.len();
    let order = (0..count).step_by(2).chain((1..count).step_by(2));
    for (k, text) in order.enumerate().map(|(k, at)| (k, texts[at])) {
        let chars: Vec<char> = text.chars().collect();
        let letter = |at: usize| chars[at % chars.len()].is_alphabetic();
        if !letter(0) {
            continue;
        }
        let (id, onward) = lines[k];
        let ways = way(p, lines[k]);
        // Its letters by the openings they lie between: the text of a line
        // that starts at node 2 runs against its way.
        let opens = turns[k].iter().filter(|turn| !turn.1).map(|turn| turn.0);
        let opens: Vec<f32> = opens.collect();
        let mut parts = vec![Vec::new(); opens.len() + 1];
        let mut was = None;
        for (at, ink) in letters(p, id) {
            let Some(ink) = ink else { continue };
            let gone = along(&ways, ink.center());
            let part = opens.iter().filter(|open| **open < gone).count();
            if let Some((before, last)) = was {
                let skipped = (before + 1..if at > before { at } else { at + chars.len() }).any(letter);
                if skipped || (last != part && at == before + 1 && letter(before) && letter(at)) {
                    wrong.push(format!("{text}: {before}, then {at}"));
                }
            }
            parts[part].push(at);
            was = Some((at, part));
        }
        let whole = |part: &Vec<usize>| {
            let starts = |at: usize| letter(at) && (at == 0 || !letter(at - 1));
            part.iter().any(|&at| {
                let long = (at..chars.len()).take_while(|&k| letter(k)).count();
                starts(at) && long > 1 && (at..at + long).all(|k| part.contains(&k))
            })
        };
        if parts.len() > 1 && !parts.iter().all(whole) {
            let said = |part: &Vec<usize>| part.iter().map(|&at| chars[at]).collect::<String>();
            wrong.push(format!(
                "no word: {:?} {onward}",
                parts.iter().map(said).collect::<Vec<_>>()
            ));
        }
    }
    wrong
}

/// How often each two of a band's lines cross, one number for each two.
fn pairs(p: &Projected) -> Vec<usize> {
    let ways: Vec<_> = joined(p).into_iter().map(|line| way(p, line)).collect();
    let two = |a: usize, b: usize| {
        let long: f32 = ways[a].windows(2).map(|leg| leg[0].distance(leg[1])).sum();
        let found = crosses(&ways[a], &ways[b]);
        found
            .iter()
            .filter(|(_, at)| (20.0..long - 20.0).contains(at))
            .count()
    };
    (0..ways.len())
        .flat_map(|a| (a + 1..ways.len()).map(move |b| (a, b)))
        .map(|(a, b)| two(a, b))
        .collect()
}

/// Two to four lines of words, of marks, and of both, near and far, level,
/// on a slant and upright: no glyph lies on another line's, each passes over
/// and under by turns, no word is cut, and each two cross equally often, as
/// often as asked where the way is long enough and never more.
#[test]
fn test_projection_lines_that_cross_are_woven() {
    let stands = [
        (400.0, 0.0),
        (700.0, 0.0),
        (1300.0, 0.0),
        (2600.0, 0.0),
        (900.0, 420.0),
        (0.0, 900.0),
        (-700.0, 700.0),
    ];
    let mut asked = [1, 2, 3, 5, 12].into_iter().cycle();
    let mut wrong = Vec::new();
    for count in [2, 3, 4] {
        for (which, texts) in TEXTS.iter().enumerate() {
            for (x, y) in stands {
                let n = asked.next().unwrap();
                let p = woven(facing(x, y), texts, count, n);
                let mut found = faults(&p, texts);
                let drawn = pairs(&p);
                if drawn
                    .iter()
                    .any(|&k| k != drawn[0] || k > n || (x > 2000.0 && n <= 5 && k != n))
                {
                    found.push(format!("{drawn:?} crossings"));
                }
                if !found.is_empty() {
                    wrong.push(format!(
                        "{count} lines of {which}, {n} asked, at {x}, {y}: {found:?}"
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// As a node is dragged away, a few units at a time, more crossings come
/// and none goes, from none at all to the number asked: nothing flickers,
/// level and on a slant.
#[test]
fn test_projection_the_number_of_crossings_never_flickers_in_a_drag() {
    for (texts, way) in [(TEXTS[1], Vec2::X), (TEXTS[3], Vec2::new(0.8, 0.6))] {
        let at = way * 160.0;
        let mut p = woven(facing(at.x, at.y), &texts, 2, 3);
        let two = ident(&p.doc, 2);
        let mut seen = pairs(&p)[0];
        assert_eq!(seen, 0, "too near to cross");
        for step in 0..160 {
            let at = way * (160.0 + 9.0 * step as f32);
            p.apply(place(vec![two], at)).unwrap();
            let now = pairs(&p)[0];
            assert!(now >= seen, "{now} crossings at {at}, {seen} before");
            seen = now;
        }
        assert_eq!(seen, 3, "as asked");
        p.check().unwrap();
    }
}

/// What each line of a map draws from node to node, which a far one does
/// not: its way and its inks.
fn drawing(map: Value) -> Vec<(Vec<Vec2>, Vec<Rect>)> {
    let p = Projected::new_shared(load_map(map));
    let lines = joined(&p)
        .into_iter()
        .filter(|line| p.projector.laid(line.0).is_some());
    lines.map(|line| (way(&p, line), inks(&p, line.0))).collect()
}

/// A line with nothing to cross draws as one that asks for nothing: one
/// alone, one beside a line with control points of its own, a straight or a
/// far one, and one beside a line whose text does not repeat; and `0` is as
/// if it were not given.
#[test]
fn test_projection_a_line_with_nothing_to_cross_draws_as_before() {
    let stand = facing(900.0, 200.0);
    let one = |own: Option<Value>, crossings: Option<usize>| {
        let mut map = asking(stand, &TEXTS[1], 1, 0);
        let first = map["nodes"][0]["links"][0].as_object_mut().unwrap();
        first.remove("crossings");
        first.extend(crossings.map(|n| ("crossings".to_owned(), json!(n))));
        if let Some(own) = own {
            let mut line = json!({"to": 2, "spans": [{"text": "• "}], "crossings": 3});
            line.as_object_mut()
                .unwrap()
                .extend(own.as_object().unwrap().clone());
            if crossings.is_none() {
                line.as_object_mut().unwrap().remove("crossings");
            }
            map["nodes"][0]["links"].as_array_mut().unwrap().push(line);
        }
        drawing(map)
    };
    for own in [
        None,
        Some(json!({"control_points": [[0.0, 150.0]]})),
        Some(json!({"straight": true})),
        Some(json!({"far": true})),
        Some(json!({"fit": "once"})),
        Some(json!({"fit": "spread"})),
    ] {
        assert!(one(own.clone(), Some(3)) == one(own.clone(), None), "{own:?}");
    }
    let beside = Some(json!({}));
    assert!(
        one(beside.clone(), Some(3)) != one(beside.clone(), None),
        "two that cross"
    );
    let mut none = asking(stand, &TEXTS[1], 2, 0);
    let zero = drawing(none.clone());
    none["nodes"][0]["links"][0]
        .as_object_mut()
        .unwrap()
        .remove("crossings");
    assert!(zero == drawing(none), "0 is the default");
}

/// Each edit of a band that crosses, in place, equals a full projection:
/// the number set and undone, a node moved, a line that joins and leaves, a
/// label moved, given back to its band, and removed.
#[test]
fn test_projection_a_weave_edited_in_place_equals_a_full_projection() {
    let mut map = asking(facing(2200.0, 260.0), &TEXTS[1], 3, 0);
    // Tall ones on lines side by side, which reach the line beside theirs and
    // each other.
    let label = |text: &str| json!({"spans": [{"text": text, "size": 72.0}]});
    map["nodes"][0]["links"][0]["label"] = label("in hope");
    map["nodes"][0]["links"][1]["label"] = label("in joy");
    let mut p = Projected::new_shared(load_map(map));
    let (one, two) = (ident(&p.doc, 1), ident(&p.doc, 2));
    let lines = joined(&p);
    // What the first two lines draw, stopped short of the labels.
    let shown = |p: &Projected| -> Vec<_> { lines[..2].iter().map(|line| seen(p, line.0)).collect() };
    let before = shown(&p);
    let step = |p: &mut Projected, edit: EditRequest| {
        let label = edit.label.clone();
        let was = shown(p);
        p.apply(edit).unwrap();
        p.check().unwrap_or_else(|e| panic!("{label}: {e}"));
        assert!(was != shown(p), "{label}: nothing moved");
    };
    let cross = |line: NodeId, n: u8| {
        let set = DocMutation::Path(PathOp::SetCrossings(n));
        request(single(DocKind::Link, set), vec![line], "cross")
    };
    let tag = kid(&p.doc, lines[0].0, DocKind::Label);
    let along = |t: Option<f32>| {
        let set = DocMutation::Label(LabelOp::SetT(t));
        request(single(DocKind::Label, set), vec![tag], "a label moves")
    };
    // Side by side, the other label makes room and takes it back.
    step(&mut p, along(Some(0.8)));
    step(&mut p, along(Some(0.3)));
    step(&mut p, along(None));
    step(&mut p, cross(lines[2].0, 2));
    assert_eq!(pairs(&p), [2, 2, 2]);
    // The highest number asked by any of them.
    step(&mut p, cross(lines[0].0, 3));
    step(&mut p, place(vec![two], Vec2::new(2500.0, -300.0)));
    step(&mut p, place(vec![one], Vec2::new(-300.0, 100.0)));
    assert_eq!(pairs(&p), [3, 3, 3]);
    // Where the lines cross, one beside it stops short of it.
    step(&mut p, along(Some(0.8)));
    step(&mut p, along(Some(0.3)));
    step(&mut p, along(None));
    let leave = vec![compose::remove_links(vec![lines[2].0])];
    step(&mut p, EditRequest::new(leave, "a line leaves"));
    let back = compose::connect(&p.doc, &[two], one, false).unwrap();
    step(&mut p, EditRequest::new(back, "a line joins"));
    for _ in 0..12 {
        assert!(p.doc.undo().is_some());
        p.sync_and_discard();
        p.check().unwrap();
    }
    assert!(shown(&p) == before, "undone");
}

/// The boxes of what a line draws, its glyphs its band's labels hide left
/// out.
pub(super) fn seen(p: &Projected, id: NodeId) -> Vec<Rect> {
    shown(p, id).into_iter().map(|(_, ink)| ink).collect()
}

/// What a line draws, each glyph with ink by its place in the line's text,
/// in the order they run in.
fn shown(p: &Projected, id: NodeId) -> Vec<(usize, Rect)> {
    let run = drawn(p, id);
    let origin = run.origin();
    let RunShape::Path { run: path, placed } = run.shaped() else {
        panic!("a path run");
    };
    let path = inked(path, fonts().fonts());
    let ink = |g: &PlacedGlyph| {
        let ink = path.glyphs[g.glyph as usize].ink?;
        let pen = origin + g.pos + Vec2::new(0.0, path.baseline());
        Some((g.glyph as usize, Rect::new(pen + ink.min, ink.max - ink.min)))
    };
    placed.glyphs.iter().filter_map(ink).collect()
}

/// Labels in a band can be read: each clear of the others and of every
/// glyph of the band, one after another along it in the order of its lines,
/// evenly about its middle, and where the lines cross in an eye, over no
/// crossing. In a band too short for that each is clear all the same.
#[test]
fn test_projection_labels_in_a_band_stand_clear_one_after_another() {
    let said = ["in hope", "in joy", "in peace"];
    for (x, y) in [
        (1300.0, 0.0),
        (1100.0, 500.0),
        (0.0, 1200.0),
        (660.0, 0.0),
        (420.0, 0.0),
    ] {
        for (count, texts, n) in [
            (2, TEXTS[0], 0),
            (2, TEXTS[0], 1),
            (2, TEXTS[0], 2),
            (2, TEXTS[3], 3),
            (3, TEXTS[3], 0),
            (3, TEXTS[3], 3),
        ] {
            let what = format!("{count} lines crossing {n} times at {x}, {y}");
            let mut map = asking(facing(x, y), &texts, count, n);
            let links = |map: &Value, of: usize| map["nodes"][of]["links"].as_array().unwrap().len();
            let mut next = said.into_iter();
            for of in [0, 1] {
                for k in 0..links(&map, of) {
                    map["nodes"][of]["links"][k]["label"] =
                        json!({"spans": [{"text": next.next().unwrap()}]});
                }
            }
            let p = Projected::new_shared(load_map(map));
            let lines = joined(&p);
            let ways: Vec<_> = lines.iter().map(|&line| way(&p, line)).collect();
            let labels: Vec<_> = lines.iter().map(|line| label_box_of(&p, line.0)).collect();
            for (a, one) in labels.iter().enumerate() {
                for other in &labels[a + 1..] {
                    assert!(over(one, other) < 0.0, "{what}: a label on a label");
                }
                for &(line, _) in &lines {
                    let on = seen(&p, line).iter().any(|ink| over(one, ink) > 0.0);
                    assert!(!on, "{what}: a glyph on a label");
                }
                for k in 0..count {
                    for other in k + 1..count {
                        for (at, _) in crosses(&ways[k], &ways[other]) {
                            assert!(from_point(one, at) > 0.0, "{what}: a label on a crossing");
                        }
                    }
                }
            }
            if x < 700.0 && y == 0.0 {
                continue;
            }
            // Along the straight line between the nodes, by the order the
            // lines leave node 1 in.
            let on = Vec2::new(x, y).normalize();
            let middle = Vec2::new(60.0, 40.0) + 0.5 * Vec2::new(x, y);
            let gone = |label: &Rect| (label.center() - middle).dot(on);
            let mut order: Vec<_> = (0..count).collect();
            let turn = |k: &usize| state(&p, lines[*k].0).fans[usize::from(!lines[*k].1)].turn;
            order.sort_by(|a, b| turn(a).total_cmp(&turn(b)));
            let gone: Vec<_> = order.iter().map(|&k| gone(&labels[k])).collect();
            assert!(gone.is_sorted_by(|a, b| a < &(b + 1.0)), "{what}: {gone:?}");
            assert!((gone[0] + gone[count - 1]).abs() < 30.0, "{what}: {gone:?}");
        }
    }
}

/// A label whose place the map gives keeps it, in a band that crosses as in
/// one alone. One whose place it does not give is at the middle of its line,
/// or by it where its words open there, but where the lines cross there: then
/// it stands in the eye beside it.
#[test]
fn test_projection_a_label_given_its_place_keeps_it() {
    for (given, share) in [(json!({"t": 0.25}), 0.25), (json!({}), 0.5)] {
        for (count, n) in [(1, 0), (2, 0), (2, 1), (3, 2)] {
            let mut map = asking(facing(1100.0, 300.0), &TEXTS[1], count, n);
            let mut label = given.clone();
            label["spans"] = json!([{"text": "in hope"}]);
            map["nodes"][0]["links"][0]["label"] = label;
            if share == 0.25 && count > 1 {
                map["nodes"][1]["links"][0]["label"] = json!({"spans": [{"text": "in joy"}]});
            }
            let p = Projected::new_shared(load_map(map));
            let line = joined(&p)[0];
            let ways = way(&p, line);
            let long = along(&ways, *ways.last().unwrap());
            let at = label_box_of(&p, line.0).center();
            let gone = along(&ways, at) / long;
            // The only label of lines that do not cross, where it is free to
            // move, stands in the middle of the opening there, less than a
            // word from the line's.
            let near = if share == 0.5 && n == 0 { 0.03 } else { 0.001 };
            if share == 0.5 && n > 0 {
                assert!(
                    (0.2..0.4).contains(&gone),
                    "{count} lines crossing {n} times: at {gone}"
                );
            } else {
                assert!(
                    (gone - share).abs() < near,
                    "{count} lines crossing {n} times: at {gone}"
                );
            }
        }
    }
}

/// The box round the ink of a line's label.
fn label_ink(p: &Projected, id: NodeId) -> Rect {
    let run = state(p, id).laid[3].as_ref().expect("the label is laid");
    let RunShape::Box(shaped) = run.shaped() else {
        panic!("a box run");
    };
    let ink = shaped.ink_box(fonts().fonts()).expect("the label has ink");
    Rect::new(run.origin() + ink.origin, ink.size)
}

/// How far two boxes that lie apart are from each other.
fn apart(a: &Rect, b: &Rect) -> f32 {
    let off = (a.center() - b.center()).abs() - 0.5 * (a.size + b.size);
    off.max(Vec2::ZERO).length()
}

/// The next letter after each of a line's letters, the first after the last,
/// and whether a space or a mark stands between the two: `None` for a glyph
/// that is no letter.
fn nexts(p: &Projected, id: NodeId) -> Vec<Option<(usize, bool)>> {
    let run = &line(&p.projector, id).0.run;
    let count = run.glyphs.len();
    let next = |k: usize| {
        let mut after = (1..=count).map(|on| (k + on) % count);
        let to = after.find(|&to| run.glyphs[to].letter)?;
        run.glyphs[k].letter.then_some((to, to != (k + 1) % count))
    };
    (0..count).map(next).collect()
}

/// A label on a line of words opens its text between two of them (ruling
/// B70.3): lines alone and side by side, that cross and do not, level,
/// aslant, upright, bent, started from either end and written leftward.
/// The text goes on after the label with its next word, none of it left
/// out, and the air is as wide on both sides, about the height of a letter.
///
/// Controls: with the labels not handed to what lays the words, with
/// `hide` leaving out the glyphs under them besides, with a label's letters
/// boxed by its cells, and with a label staying in the middle of an eye too
/// short for it, each red on the air or on the letters left out; with the
/// label drawn where it stood before its line was laid, red on the air.
#[test]
fn test_projection_a_label_opens_a_line_between_two_words() {
    let stands = [
        (1300.0, 0.0),
        (1100.0, 500.0),
        (0.0, 1200.0),
        (-1100.0, 300.0),
        (420.0, 0.0),
    ];
    let bent = json!([[0.0, -70.0], [0.0, 70.0]]);
    let mut cases = Vec::new();
    for (x, y) in stands {
        for (count, n) in [(1, 0), (2, 0), (2, 1), (2, 2), (3, 3)] {
            for given in [None, Some(0.3)] {
                cases.push((facing(x, y), &TEXTS[0], count, n, given, None));
            }
        }
    }
    const HEBREW: [&str; 4] = ["כל נחלים הלכים אל הים ✦ "; 4];
    cases.push((facing(1300.0, 0.0), &HEBREW, 1, 0, None, None));
    cases.push((facing(1100.0, 500.0), &HEBREW, 2, 0, None, None));
    for given in [None, Some(0.3)] {
        cases.push((facing(1300.0, 0.0), &TEXTS[0], 1, 0, given, Some(&bent)));
    }
    let mut wrong = Vec::new();
    for (stand, texts, count, n, given, via) in cases {
        let what = format!(
            "{count} lines {n} times to {:?}, {given:?}, {:?}, bent {}",
            stand.at,
            texts[0],
            via.is_some()
        );
        let mut map = asking(stand, texts, count, n);
        let mut says = ["in hope", "in joy", "in peace"].into_iter();
        for node in [0, 1] {
            for link in map["nodes"][node]["links"].as_array_mut().unwrap() {
                link["label"] = json!({"spans": [{"text": says.next().unwrap()}]});
                if let Some(t) = given {
                    link["label"]["t"] = json!(t);
                }
                if let Some(via) = via {
                    link["control_points"] = via.clone();
                }
            }
        }
        let p = Projected::new_shared(load_map(map));
        for line in joined(&p) {
            let (shown, nexts) = (shown(&p, line.0), nexts(&p, line.0));
            // From one letter drawn to the next, no letter of the text is
            // left out.
            let follows = |a: usize, b: usize| nexts[a].filter(|next| next.0 == b);
            let read: Vec<_> = shown.iter().filter(|(at, _)| nexts[*at].is_some()).collect();
            let forth = read.windows(2).all(|two| follows(two[0].0, two[1].0).is_some());
            let back = read.windows(2).all(|two| follows(two[1].0, two[0].0).is_some());
            if !forth && !back {
                wrong.push(format!("{what}: letters left out"));
            }
            let (label, ways) = (label_ink(&p, line.0), way(&p, line));
            let at = along(&ways, label.center());
            let gone = |ink: &Rect| along(&ways, ink.center()) - at;
            let near = |inks: &[&(usize, Rect)], after: bool| {
                let inks = inks.iter().copied().filter(|(_, ink)| (gone(ink) > 0.0) == after);
                inks.min_by(|a, b| gone(&a.1).abs().total_cmp(&gone(&b.1).abs()))
                    .copied()
            };
            if let [Some(a), Some(b)] = [near(&read, false), near(&read, true)] {
                let between = follows(a.0, b.0).or(follows(b.0, a.0));
                if !between.is_some_and(|(_, space)| space) {
                    wrong.push(format!("{what}: it stands in a word"));
                }
            }
            let inks: Vec<_> = shown.iter().collect();
            let air = [false, true]
                .map(|after| near(&inks, after).map_or(f32::MAX, |(_, ink)| apart(&ink, &label)));
            let (least, most) = (air[0].min(air[1]), air[0].max(air[1]));
            // An eye of a short band or of a plait may have room for words
            // on one side only, and one no wider than a label whose place
            // the map gives for none.
            let short = stand.at.x == 420.0 && count > 1;
            let far = if short && given.is_some() { f32::MAX } else { 14.0 };
            let uneven = if count == 1 { 2.5 } else { 4.5 };
            let lopsided = count < 3 && !short && most - least > uneven;
            if !(5.0..far).contains(&least) || lopsided {
                wrong.push(format!("{what}: {air:?} of air"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Words too long to come out even beside a label still stand clear of it,
/// on a line aslant as on a level one, and reach no farther than the line's
/// ends: the words before the label end where its air begins, on the way they
/// are laid on.
///
/// Control: with the words before a label moved on once by what was left of
/// their way, not laid again until they end there, red on the letters over
/// the label.
#[test]
fn test_projection_long_words_on_a_slant_stand_clear_of_their_label() {
    let texts = [
        "understanding ",
        "docs.rs/baumhard ",
        "righteousness and ",
        "Straßenverkehrsordnung ",
    ];
    let mut wrong = Vec::new();
    for text in texts {
        for k in 0..60 {
            let at = Vec2::new(500.0 + 150.0 * (k % 5) as f32, 50.0 * (k / 5) as f32);
            for (given, count) in [(None, 1), (Some(0.3), 1), (None, 2)] {
                let stand = Stand {
                    at,
                    sides: ["auto"; 2],
                };
                let mut map = asking(stand, &[text; 2], count, count - 1);
                let label = &mut map["nodes"][0]["links"][0]["label"];
                *label = json!({"spans": [{"text": "because of it"}]});
                if let Some(t) = given {
                    label["t"] = json!(t);
                }
                let what = format!("{count} of {text:?} to {at}, {given:?}");
                let p = Projected::new_shared(load_map(map));
                let line = joined(&p)[0];
                let (label, inks) = (label_ink(&p, line.0), seen(&p, line.0));
                let on = inks.iter().map(|ink| over(ink, &label)).fold(0.0, f32::max);
                if on > 0.5 {
                    wrong.push(format!("{what}: {on} over the label"));
                }
                let nodes = [Vec2::ZERO, at].map(|at| Rect::new(at, Vec2::new(120.0, 80.0)));
                let on = inks.iter().flat_map(|ink| nodes.map(|node| over(ink, &node)));
                let on = on.fold(0.0, f32::max);
                if on > 0.5 {
                    wrong.push(format!("{what}: {on} over a node"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A line whose label is free to move reaches both its ends as it does with
/// no label, to less than half a letter.
///
/// Controls: with the label not moved to the middle of its opening, and
/// with the words on its two sides not opened alike, each red.
#[test]
fn test_projection_a_line_opened_for_its_label_reaches_both_its_ends() {
    for (x, y) in [(1300.0, 0.0), (1100.0, 500.0), (0.0, 1200.0), (-1100.0, 300.0)] {
        for text in TEXTS[0] {
            let ends = |labeled: bool| {
                let mut map = asking(facing(x, y), &[text], 1, 0);
                if labeled {
                    map["nodes"][0]["links"][0]["label"] = json!({"spans": [{"text": "in hope"}]});
                }
                let p = Projected::new_shared(load_map(map));
                let line = joined(&p)[0];
                let ways = way(&p, line);
                let gone = |ink: &Rect| along(&ways, ink.center());
                let inks = seen(&p, line.0);
                let long = along(&ways, *ways.last().unwrap());
                let first = inks.iter().map(gone).fold(f32::MAX, f32::min);
                [first, long - inks.iter().map(gone).fold(0.0, f32::max)]
            };
            let (plain, open) = (ends(false), ends(true));
            let less = [open[0] - plain[0], open[1] - plain[1]];
            assert!(
                less.iter().all(|&by| by < 5.0),
                "{x}, {y}, {text}: {plain:?}, {open:?}"
            );
        }
    }
}

/// The box round a label's letters is that of their inks, as a line's are
/// read.
///
/// Control: with each letter's cell taken for its ink, red.
#[test]
fn test_projection_a_labels_letters_are_boxed_by_their_inks() {
    for text in ["h", "g", "o", "✦"] {
        let spans = json!([{"text": text, "size": 20.0}]);
        let mut map = asking(facing(700.0, 0.0), &["x"], 1, 0);
        let link = &mut map["nodes"][0]["links"][0];
        link["spans"] = spans.clone();
        link["label"] = json!({"spans": spans});
        let p = Projected::new_shared(load_map(map));
        let line = joined(&p)[0].0;
        let ink = letters(&p, line)[0].1.unwrap();
        let label = label_ink(&p, line);
        assert!(
            (ink.size - label.size).length() < 0.01,
            "{text}: {ink:?}, {label:?}"
        );
    }
}

/// Edits to the label of a line of words lay its words anew, as a full
/// projection does.
///
/// Control: with the box of the label's letters kept from its first text,
/// red on the edit of its text.
#[test]
fn test_projection_a_line_of_words_follows_its_label() {
    use crate::document::mutation::ops::SpanOp;
    let mut map = asking(facing(1300.0, 0.0), &TEXTS[0], 1, 0);
    map["nodes"][0]["links"][0]["label"] = json!({"spans": [{"text": "in hope"}]});
    let mut p = Projected::new_shared(load_map(map));
    let line = joined(&p)[0].0;
    let label = kid(&p.doc, line, DocKind::Label);
    let span = kid(&p.doc, label, DocKind::Span);
    let on = |op: LabelOp| (DocKind::Label, label, DocMutation::Label(op));
    let steps = [
        on(LabelOp::SetT(Some(0.3))),
        on(LabelOp::SetT(None)),
        (
            DocKind::Span,
            span,
            DocMutation::Span(SpanOp::SetText("in the morning".into())),
        ),
        on(LabelOp::SetOffset(Some(40.0))),
        on(LabelOp::SetOffset(Some(0.0))),
    ];
    let mut edits: Vec<EditRequest> = (steps.into_iter())
        .map(|(kind, id, op)| request(single(kind, op), vec![id], "a label edited"))
        .collect();
    let gone = compose::remove(&p.doc, DocKind::Label, &[label]).unwrap();
    edits.push(EditRequest::new(gone, "a label removed"));
    for (k, edit) in edits.into_iter().enumerate() {
        let was = seen(&p, line);
        p.apply(edit).unwrap();
        p.check().unwrap_or_else(|e| panic!("edit {k}: {e}"));
        assert!(was != seen(&p, line), "edit {k}: the words stand as they stood");
    }
}

/// How much a way bends to its left and to its right, in radians.
fn bends(way: &[Vec2]) -> [f32; 2] {
    let steps = way.windows(2).map(|leg| leg[1] - leg[0]);
    let steps: Vec<Vec2> = steps.filter(|step| step.length() > 0.01).collect();
    let turns = steps.windows(2).map(|two| two[0].angle_to(two[1]));
    turns.fold([0.0; 2], |[left, right], turn| {
        [left + turn.max(0.0), right - turn.min(0.0)]
    })
}

/// How high `way`, that runs level, is where it has gone `far` from its
/// start.
fn level_at(way: &[Vec2], far: f32) -> f32 {
    let gone = |at: Vec2| (at.x - way[0].x).abs();
    let there = way.partition_point(|at| gone(*at) < far);
    let [a, b] = [there.max(1) - 1, there.min(way.len() - 1)].map(|k| way[k]);
    let share = (far - gone(a)) / (gone(b) - gone(a)).max(1e-3);
    a.lerp(b, share.min(1.0)).y
}

/// How near two of `ways`, of a band that runs level, come on the first 0.7
/// of the way to where they first cross, as a share of how far apart they
/// start, over all the pairs.
fn nearest(ways: &[Vec<Vec2>]) -> f32 {
    let steps = ways.iter().map(|way| {
        let steps = (2..800).map(|k| level_at(way, 10.0 * k as f32));
        steps.collect::<Vec<_>>()
    });
    let steps: Vec<_> = steps.collect();
    let pairs = steps.iter().enumerate();
    let pairs = pairs.flat_map(|(k, a)| steps[..k].iter().map(move |b| (a, b)));
    let near = pairs.map(|(a, b)| {
        let gap = |k: usize| (a[k] - b[k]) / (a[0] - b[0]);
        let cross = (0..a.len()).position(|k| gap(k) <= 0.0);
        let until = (cross.unwrap_or(a.len()) as f32 * 0.7) as usize;
        (0..=until).map(gap).fold(f32::MAX, f32::min)
    });
    near.fold(f32::MAX, f32::min)
}

/// The way of `ways[k]`, of a band that runs level, from its start to its
/// first peak: where it is the farthest from the middle of them before it
/// crosses another, at 0.95 of the farthest it ever is or more. None of one
/// that crosses before it is there.
fn first_peak(ways: &[Vec<Vec2>], k: usize) -> Option<&[Vec2]> {
    let line = &ways[k];
    let middle = ways.iter().map(|way| way[0].y).sum::<f32>() / ways.len() as f32;
    let out = |at: &Vec2| (at.y - middle).abs();
    let gone = |at: usize| (line[at].x - line[0].x).abs();
    // Which of the others it is above, where they are as far along.
    let above = |at: usize| {
        let others = ways.iter().enumerate().filter(|other| other.0 != k);
        let above = others.map(|(_, way)| level_at(way, gone(at)) > line[at].y);
        above.collect::<Vec<_>>()
    };
    let start = (0..line.len()).find(|&at| gone(at) >= 20.0)?;
    let order = above(start);
    let free = (start..line.len()).take_while(|&at| above(at) == order).last()?;
    let far = |a: &usize, b: &usize| out(&line[*a]).total_cmp(&out(&line[*b]));
    let top = (0..=free).max_by(far)?;
    let most = line.iter().map(out).fold(0.0, f32::max);
    let over = line.get(top + 1).is_some_and(|next| out(next) < out(&line[top]));
    (over && out(&line[top]) > 0.95 * most).then(|| &line[..=top])
}

/// A line of three to eight that cross, however often, goes from its node
/// to its first peak in one arch, and from its last one to the other node:
/// it bends one way only (ruling B70.4). The two that swing out first have
/// one at each node; a line that comes to a crossing before it has one, as
/// the middle one of three, is left out. Between nodes that face each other,
/// as on a slant the band itself bends besides.
///
/// Nor does one come much nearer to its neighbor on the way to where they
/// cross than they are at the node.
///
/// Controls: with every line coming to its wave three quarters of an eye
/// from its node, with lines that have no peak coming to it up to 0.45 of an
/// eye before their first crossing, and with the handle they come to it by
/// not kept short, each red.
#[test]
fn test_projection_a_line_of_a_braid_goes_to_its_first_peak_in_one_arch() {
    let mut wrong = Vec::new();
    let braids = (1..=12).flat_map(|n| (3..=8).map(move |count| (count, n)));
    let braids = braids.flat_map(|(count, n)| [3200.0, 12800.0].map(|long| (count, n, long)));
    for (count, crossings, long) in braids {
        let p = woven(facing(long, 0.0), &["• "; 8], count, crossings);
        let mut ways: Vec<_> = joined(&p).into_iter().map(|line| way(&p, line)).collect();
        for end in ["first", "last"] {
            let peaks: Vec<_> = (0..count).filter_map(|k| first_peak(&ways, k)).collect();
            let both = peaks.iter().map(|arch| bends(arch)).map(|[a, b]| a.min(b));
            let both = both.fold(0.0, f32::max);
            let near = nearest(&ways);
            if peaks.len() < 2 || both > 0.01 || near < 0.95 {
                let peaks = peaks.len();
                wrong.push(format!(
                    "{count} lines over {long}, {crossings} times, at the {end} node: {peaks} peaks, \
                     bent back by {both}, {near} apart"
                ));
            }
            ways.iter_mut().for_each(|way| way.reverse());
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A line of a band that crosses turns no corner: where one curve of its
/// way ends and the next begins, they run on the same way.
///
/// Control: with how even an arch is read without where it meets the lead
/// and the wave, red: the middle one of three joined the wave at an angle of
/// up to 30 degrees.
#[test]
fn test_projection_a_line_that_crosses_turns_no_corner() {
    let mut wrong = Vec::new();
    let bands = (2..=8).flat_map(|count| [1, 2, 5, 11].map(|n| (count, n)));
    let bands = bands.flat_map(|(count, n)| [500.0, 800.0, 3200.0].map(|long| (count, n, long)));
    let bands = bands.flat_map(|(count, n, long)| [0.0, 200.0].map(|down| (count, n, long, down)));
    for (count, crossings, long, down) in bands {
        let p = woven(facing(long, down), &["• "; 8], count, crossings);
        for (k, line) in joined(&p).into_iter().enumerate() {
            // How a curve runs over its first and its last tenth of a unit.
            let ends = |curve: &Curve| {
                let step = 0.1 / curve.point(0.0).distance(curve.point(1.0)).max(1.0);
                let leg = |a: f32, b: f32| curve.point(b) - curve.point(a);
                [leg(0.0, step), leg(1.0 - step, 1.0)]
            };
            let path = &state(&p, line.0).path;
            for (at, two) in path.windows(2).enumerate() {
                let turn = ends(&two[0])[1].angle_to(ends(&two[1])[0]).abs();
                if turn > 0.05 {
                    wrong.push(format!(
                        "{count} lines over {long}, {down} down, {crossings} times: line {k} turns {turn} after \
                         piece {at}"
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
