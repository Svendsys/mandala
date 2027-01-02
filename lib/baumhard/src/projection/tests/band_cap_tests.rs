// SPDX-License-Identifier: MPL-2.0

//! A band runs by its bodies, whatever caps its lines have: it only opens
//! for them, softly, at the end where they stand (ruling V1-B49.5). Each
//! band is laid with its caps and without, and the two are compared. Read
//! from the ways its lines take and the inks the projector placed.

use glam::Vec2;
use serde_json::{json, Value};

use super::connector_tests::{gap, inks};
use super::corpus::structure;
use super::maps::{ident, kids, load_map, node};
use super::side_by_side_tests::{beside, joined, moved, nearest, room, stands, state, way, Pair, Stand};
use super::support::Projected;
use crate::arena::NodeId;
use crate::document::element::{CapData, DocElement, DocKind, SpanData};
use crate::document::writer::EditRequest;
use crate::engine::structure::{StructOp, Subtree};
use crate::engine::tree::Placement;
use crate::flow::Rect;
use crate::projection::geometry::Room;
use crate::projection::stages::gap_and_size;

/// A band between two nodes: how they stand, how many lines it has, what
/// they hold and how often they cross, and which of them has a cap at which
/// node, 0 or 1. Every other line starts at node 2.
#[derive(Clone, Debug)]
struct Band {
    stand: Stand,
    count: usize,
    text: &'static str,
    crossings: usize,
    caps: Vec<(usize, usize)>,
}

impl Band {
    /// Its map, with its caps or without.
    fn map(&self, caps: bool) -> Value {
        let lines = (0..self.count).map(|k| (self.text, k % 2 == 0)).collect();
        let mut map = Pair {
            stand: self.stand,
            lines,
        }
        .map(None);
        for k in 0..self.count {
            let link = &mut map["nodes"][k % 2]["links"][k / 2];
            link["crossings"] = json!(self.crossings);
            for &(_, at) in self.caps.iter().filter(|(line, _)| caps && *line == k) {
                let end = if at == k % 2 { "cap_start" } else { "cap_end" };
                link[end] = json!({"spans": [{"text": "▼"}]});
            }
        }
        map
    }

    fn laid(&self, caps: bool) -> Projected {
        Projected::new_shared(load_map(self.map(caps)))
    }

    /// Whether any of its lines has a cap at node `at`.
    fn caps_at(&self, at: usize) -> bool {
        self.caps.iter().any(|(_, end)| *end == at)
    }
}

/// Bands of `count` lines with a cap on one, on some and on all, at one node
/// and at both.
fn capped(stand: Stand, count: usize, text: &'static str, crossings: usize) -> Vec<Band> {
    let all = |at: usize| (0..count).map(move |k| (k, at));
    let sets = [
        vec![(0, 1)],
        vec![(count - 1, 0)],
        all(1).collect(),
        vec![(0, 0), (1, 1)],
        all(0).chain([(0, 1)]).collect(),
    ];
    let band = |caps: Vec<(usize, usize)>| Band {
        stand,
        count,
        text,
        crossings,
        caps,
    };
    sets.into_iter().map(band).collect()
}

/// Each of [`stands`] with each of `counts` lines that hold each of `texts`
/// and cross as often as it says, each of [`capped`] laid with its caps,
/// given to `check` with the same band laid without.
fn each(
    texts: &[(&'static str, usize)],
    counts: &[usize],
    mut check: impl FnMut(&Band, &Projected, &Projected),
) {
    for stand in stands() {
        for &(text, crossings) in texts {
            for &count in counts {
                let bands = capped(stand, count, text, crossings);
                let bare = bands[0].laid(false);
                for band in bands {
                    check(&band, &bare, &band.laid(true));
                }
            }
        }
    }
}

/// How far each point of `way` is from `other`, with how far along `way` it
/// is from the end `end`.
fn off(way: &[Vec2], other: &[Vec2], end: usize) -> Vec<(f32, f32)> {
    let mut points = way.to_vec();
    if end == 1 {
        points.reverse();
    }
    let mut gone = 0.0;
    let mut last = points[0];
    let of = |at: &Vec2| {
        gone += at.distance(last);
        last = *at;
        (gone, at.distance(nearest(other, *at)))
    };
    points.iter().map(of).collect()
}

/// The most of how far those points are off that `keep` says.
fn most(off: &[(f32, f32)], keep: impl Fn(f32) -> bool) -> f32 {
    off.iter()
        .filter(|(gone, _)| keep(*gone))
        .map(|o| o.1)
        .fold(0.0, f32::max)
}

/// How sharply `way` turns at the most, in radians per unit of its length,
/// over steps of `STEP` units.
fn sharpest(way: &[Vec2]) -> f32 {
    const STEP: f32 = 6.0;
    let mut points = vec![way[0]];
    for at in way {
        if at.distance(points[points.len() - 1]) >= STEP {
            points.push(*at);
        }
    }
    let turn = |three: &[Vec2]| {
        let [a, b] = [three[1] - three[0], three[2] - three[1]];
        a.angle_to(b).abs() / (0.5 * (a.length() + b.length()))
    };
    points.windows(3).map(turn).fold(0.0, f32::max)
}

/// The inks of every glyph of a line, its caps last.
fn glyphs(p: &Projected, id: NodeId) -> Vec<Rect> {
    let flow = |slot: usize| state(p, id).flows[slot].placed.as_ref();
    (0..3).filter_map(flow).flat_map(inks).collect()
}

/// The ink of the cap that the line `id` has at node `end`, if it has one.
fn cap(p: &Projected, (id, onward): (NodeId, bool), end: usize) -> Option<Rect> {
    let slot = if (end == 0) == onward { 1 } else { 2 };
    let placed = state(p, id).flows[slot].placed.as_ref()?;
    inks(placed).first().copied()
}

/// A band runs by its bodies: beyond the stretch over which it opens for a
/// cap, each line runs as it does without, its distance from its neighbors and
/// its weave with it; so does the whole of its end at a node where no line has
/// a cap, however short the band. Lines side by side open over thirty times as
/// far as they move over, woven ones before the first of their crossings.
///
/// Controls, run and seen red: `line_ends` giving the cap's spread, clear,
/// mark and lead for the body's ("590", the first "0.073 off"); its lead alone
/// ("602", "0.644 off"); `OPENING_REACH` at 90 ("22"); `opened` with no
/// opening ("0": nothing opens).
#[test]
fn test_projection_a_band_runs_the_same_way_with_a_cap_and_without() {
    let (mut faults, mut opened) = (Vec::new(), 0);
    let texts = [("· ", 0), ("· ", 3), ("│", 0), ("the first day ", 0)];
    each(&texts, &[2, 4], |band, bare, p| {
        let [was, now] = [bare, p].map(|p| {
            let lines = joined(p).into_iter();
            lines.map(|line| way(p, line)).collect::<Vec<_>>()
        });
        let offs: Vec<_> = now.iter().zip(&was).map(|(now, was)| off(now, was, 0)).collect();
        // The lines of a band share the stretch.
        let over = offs.iter().map(|o| most(o, |_| true)).fold(0.0, f32::max);
        for (k, offs) in offs.iter().enumerate() {
            let long = offs[offs.len() - 1].0;
            let reach = match band.crossings {
                0 => 33.0 * (1.0 + over),
                _ if long > 240.0 => 0.4 * long,
                _ => continue,
            };
            let kept = |gone: f32| {
                let ends = [gone, long - gone].into_iter().enumerate();
                let mut ends = ends.map(|(end, gone)| (band.caps_at(end), gone));
                ends.clone().all(|(capped, gone)| !capped || gone >= reach)
                    // The end no cap opens, however short the line.
                    || ends.any(|(capped, gone)| !capped && gone <= 0.02 * long)
            };
            let moved = most(offs, kept);
            opened += usize::from(over > 1.0 && reach < 0.5 * long);
            if moved > 0.02 {
                faults.push(format!("{band:?} line {k} of {long}: {moved} off, {over} over"));
            }
        }
    });
    assert!(opened > 100, "{opened}");
    assert!(
        faults.is_empty(),
        "{} {:#?}",
        faults.len(),
        &faults[..faults.len().min(12)]
    );
}

/// A band gives way to the lines beside it as it does without a cap: between
/// two siblings' connectors it keeps the same room, whichever end of a line
/// has one.
///
/// Control, run and seen red: `settle_ways` keeping the opening while it
/// seeks the room ("8", the first "handles: 0.375 }, not Room { air: 0.0,
/// handles: 0.5 }").
#[test]
fn test_projection_a_band_gives_way_the_same_with_a_cap_and_without() {
    let (mut faults, mut gave) = (Vec::new(), 0);
    for turn in 0..16 {
        for (away, step, count) in [(600.0, 14.0, 2), (700.0, 10.0, 2), (500.0, 20.0, 3)] {
            let laid = |cap: Option<&str>| {
                let mut map = beside(turn, away, step, count, 17.0);
                let links = map["nodes"][0]["links"].as_array_mut().unwrap();
                for link in links {
                    link["spans"] = json!([{"text": "· "}]);
                    if let Some(end) = cap {
                        link[end] = json!({"spans": [{"text": "▼"}]});
                    }
                }
                map["nodes"][1]["links"][0]["spans"] = json!([{"text": "· "}]);
                room(&Projected::new_shared(load_map(map)))
            };
            let bare = laid(None);
            gave += usize::from(bare != Room::ALL);
            for end in ["cap_start", "cap_end"] {
                let now = laid(Some(end));
                if now != bare {
                    faults.push(format!(
                        "{turn} {away} {step} {count} {end}: {now:?}, not {bare:?}"
                    ));
                }
            }
        }
    }
    assert!(gave > 10, "{gave}");
    assert!(faults.is_empty(), "{} {faults:#?}", faults.len());
}

/// How sharp each line of the band of `p` turns from its first glyph at node
/// `end` to its middle, and how sharp it may: as the lines of `bare`, the
/// same band without a cap, or, where that bends, as one of them as far inside
/// the bend as the line lies. `None` for a line of hardly a glyph.
fn turns(bare: &Projected, p: &Projected, end: usize) -> Vec<Option<[f32; 2]>> {
    let half = |way: &[Vec2]| match end {
        0 => way[..way.len() / 2].to_vec(),
        _ => way[way.len() / 2..].iter().rev().copied().collect(),
    };
    let was: Vec<_> = joined(bare).into_iter().map(|l| way(bare, l)).collect();
    let own = was.iter().map(|w| sharpest(&half(w))).fold(0.0, f32::max);
    let line = |(line, was): ((NodeId, bool), &Vec<Vec2>)| {
        let now = half(&way(p, line));
        let inked = glyphs(p, line.0);
        let first = inked.iter().map(|r| r.center().distance(now[0]));
        let first = first.fold(f32::INFINITY, f32::min);
        let inked = now.iter().copied().filter(|at| at.distance(now[0]) >= first);
        let now: Vec<Vec2> = inked.collect();
        let over = most(&off(now.get(3).map(|_| &now[..])?, was, 0), |_| true);
        Some([sharpest(&now), own / (1.0 - own * over).max(0.5) + 0.005])
    };
    joined(p).into_iter().zip(&was).map(line).collect()
}

/// Where a band opens for a cap it opens in one soft gesture: from the first
/// glyph of each line to its middle, no line turns sharper than the band's
/// lines turn without a cap, or, where the band bends, than one of them as
/// far inside that bend as the opening takes it.
///
/// Controls, run and seen red: `OPENING_REACH` at 8 ("30", the first "turns
/// 0.0556, over 0.0519"); the cap's lead for the body's ("33"); `room_beside`
/// doubled ("7"); `woven_start` coming to the wave at the nearest place,
/// however sharp the arc ("39").
#[test]
fn test_projection_a_band_opens_for_a_cap_without_a_bend_of_its_own() {
    let (mut faults, mut seen) = (Vec::new(), 0);
    each(&[("· ", 0), ("· ", 3)], &[2, 3, 4], |band, bare, p| {
        for end in (0..2).filter(|end| band.caps_at(*end)) {
            for (k, turns) in turns(bare, p, end).into_iter().enumerate() {
                let Some([turns, may]) = turns else { continue };
                seen += 1;
                if turns > may {
                    faults.push(format!("{band:?} line {k} end {end}: turns {turns}, over {may}"));
                }
            }
        }
    });
    assert!(seen > 2000, "{seen}");
    assert!(
        faults.is_empty(),
        "{} {:#?}",
        faults.len(),
        &faults[..faults.len().min(12)]
    );
}

/// A band opens by as much as a cap needs beside its neighbors and no more:
/// between the cap and the nearest ink of another line lies their gap, give
/// or take a half of it, where the band runs closer than that, as dots do.
/// The caps of a braid keep three quarters of theirs at the least, and the
/// lines that cross in front of one leave it free.
///
/// Controls, run and seen red: `room_beside` doubled ("954", the first "2.90
/// of its gap") and at a fifth ("1051", "0.393"); `opened` with no opening
/// ("870"); woven neighbors beginning to bend level with the cap's center
/// ("20") or not held out to the cap's depth ("85", both "0 of its gap").
#[test]
fn test_projection_a_band_opens_as_far_as_a_cap_needs() {
    let (mut faults, mut seen) = (Vec::new(), 0);
    each(&[("· ", 0), ("· ", 3)], &[2, 3, 4], |band, _, p| {
        let lines = joined(p);
        for (k, &line) in lines.iter().enumerate() {
            let own = gap_and_size(state(p, line.0)).0;
            for end in [0, 1] {
                let Some(mine) = cap(p, line, end) else {
                    continue;
                };
                let (mut beside, mut inked) = (Vec::new(), Vec::new());
                for (_, other) in lines.iter().enumerate().filter(|(o, _)| *o != k) {
                    beside.extend(cap(p, *other, end));
                    inked.extend(glyphs(p, other.0));
                }
                let least = |inks: &[Rect]| {
                    let gaps = inks.iter().map(|ink| gap(&mine, ink) / own);
                    gaps.fold(f32::INFINITY, f32::min)
                };
                // Of a braid that hooks round one side with a cap on each of
                // its lines, one runs close by another's.
                let all = beside.len() + 1 == lines.len();
                let (caps, near) = (least(&beside), least(&inked));
                let holds = match band.crossings {
                    0 => near > 0.45 && near < 1.7,
                    _ => caps > 0.75 && near < 2.5 && (near > 0.1 || all),
                };
                seen += 1;
                if !holds {
                    faults.push(format!(
                        "{band:?} line {k} end {end}: {near} of its gap, {caps} to a cap"
                    ));
                }
            }
        }
    });
    assert!(seen > 1000, "{seen}");
    assert!(
        faults.is_empty(),
        "{} {:#?}",
        faults.len(),
        &faults[..faults.len().min(12)]
    );
}

/// A band whose lines gain and lose caps in place is laid as a full
/// projection lays it, and a line that leaves it, or the cap with the line,
/// leaves no opening behind.
///
/// Control, run and seen red: `opened` with no opening (the dots do not move,
/// "left != right").
#[test]
fn test_projection_a_band_given_a_cap_in_place_equals_a_full_projection() {
    for (text, crossings) in [("· ", 0), ("· ", 3), ("│", 0)] {
        let at = Vec2::new(640.0, 260.0);
        let sides = ["auto"; 2];
        let band = Band {
            caps: Vec::new(),
            ..capped(Stand { at, sides }, 3, text, crossings).remove(0)
        };
        let mut p = band.laid(false);
        let lines = joined(&p);
        let ways = |p: &Projected| -> Vec<Vec<Vec2>> { joined(p).into_iter().map(|l| way(p, l)).collect() };
        let bare = ways(&p);
        let data = || CapData::default();
        let given = |line: NodeId, cap: DocElement| {
            let span = Subtree::leaf(DocElement::Span(SpanData {
                text: "▼".into(),
                style: Default::default(),
                link: None,
            }));
            let subtree = Subtree {
                root: cap,
                children: vec![span],
            };
            structure(
                StructOp::Insert {
                    subtree,
                    at: Placement::Last,
                },
                DocKind::Link,
                line,
                "a cap given",
            )
        };
        let taken = |line: NodeId| structure(StructOp::Remove, DocKind::Link, line, "a line taken");
        let mut step = |edit: EditRequest| {
            let label = edit.label.clone();
            p.apply(edit).unwrap();
            p.check()
                .unwrap_or_else(|e| panic!("{text} {crossings} {label}: {e}"));
            ways(&p)
        };
        let one = step(given(lines[0].0, DocElement::CapEnd(data())));
        assert_ne!(one, bare, "{text}");
        let both = step(given(lines[1].0, DocElement::CapStart(data())));
        assert_ne!(both, one, "{text}");
        step(taken(lines[1].0));
        step(taken(lines[2].0));
        step(taken(lines[0].0));
    }
}

/// A hub with a band of `count` lines of `text` to a child at `at`, each with
/// a cap at both ends but the one `bare` names, and the line of another child
/// at `other` beside it.
fn beside_band(
    [at, other]: [Vec2; 2],
    (text, crossings): (&str, usize),
    count: usize,
    bare: Option<usize>,
) -> Projected {
    let span = |text: &str| json!({"spans": [{"text": text}]});
    let line = |k: usize| {
        let mut line = span(text);
        line["to"] = json!(2);
        line["size"] = json!(17.0);
        line["crossings"] = json!(crossings);
        if bare != Some(k) {
            line["cap_start"] = span("▼");
            line["cap_end"] = span("▼");
        }
        line
    };
    let links: Vec<Value> = (0..count).map(line).collect();
    let child = |at: Vec2| json!({"min_size": [120.0, 80.0], "position": at.to_array()});
    let mut beside = child(other);
    beside["connector"] = json!({"size": 17.0, "spans": [{"text": "· "}]});
    Projected::new_shared(load_map(json!({ "nodes": [
        node(1, None, json!({"min_size": [150.0, 80.0], "links": links})),
        node(3, Some(1), beside),
        node(2, None, child(at)),
    ] })))
}

/// How far `way` goes back along `side` against the way it goes on to, past
/// the depth `from` before the node at its start.
fn bulge(way: &[Vec2], (point, normal): (Vec2, Vec2), from: f32) -> f32 {
    let half = way[..way.len() / 2].iter().map(|at| *at - point);
    let past = half.filter(|at| at.dot(normal) > from);
    let along: Vec<f32> = past.map(|at| at.dot(normal.perp())).collect();
    let on = (along[along.len() - 1] - along[0]).signum();
    let back = |(top, most): (f32, f32), at: &f32| {
        let top = top.max(at * on);
        (top, most.max(top - at * on))
    };
    along.iter().fold((f32::NEG_INFINITY, 0.0), back).1
}

/// The caps of a band stand in one row before the side, where another path
/// leaves the node beside the band as well: equally far from the frame, each
/// clear of its neighbor and of the path. A line of the band without one
/// stands in the row too, no nearer the frame and hardly behind the caps.
/// Lines side by side move along the side for that and stand no further out
/// than without the other path, and none of them hooks away from where it goes.
///
/// Controls, run and seen red: `CapRow::opened` told of no path beside it
/// ("48", the first "0 from the path"); only the first line held out as far as
/// the row ("121", "14.02 to 16.27"); no row moved along the side ("75", "18.5
/// out"); `woven_start` coming to the wave at the nearest place ("16");
/// `opened` with no opening ("163", "0 of their gap apart").
#[test]
fn test_projection_the_caps_of_a_band_stand_in_one_row_beside_a_path() {
    let (mut faults, mut seen) = (Vec::new(), 0);
    // How far before the hub's side the center of an ink lies, and the caps
    // there with their least and their most.
    let deep = |p: &Projected, ink: &Rect| {
        let side = state(p, joined(p)[0].0).attach[0].unwrap();
        (ink.center() - side.point).dot(side.normal)
    };
    let row = |p: &Projected| {
        let caps: Vec<Rect> = joined(p).iter().filter_map(|&line| cap(p, line, 0)).collect();
        let deep = caps.iter().map(|ink| deep(p, ink));
        let near = deep.clone().fold(f32::INFINITY, f32::min);
        let far = deep.fold(0.0, f32::max);
        (caps, near, far)
    };
    let down = [
        [(-140.0, 320.0), (160.0, 320.0)],
        [(-140.0, 320.0), (60.0, 360.0)],
        [(-240.0, 300.0), (-20.0, 320.0)],
        [(20.0, 330.0), (200.0, 300.0)],
        [(163.0, 296.0), (-140.0, 238.0)],
        [(-140.0, 238.0), (163.0, 296.0)],
    ];
    for (ends, up) in down.iter().flat_map(|ends| [(ends, 1.0), (ends, -1.0)]) {
        let ends = ends.map(|at| up * Vec2::from(at));
        for (text, crossings) in [("· ", 0), ("· ", 1), ("· ", 2), ("✦ ", 1)] {
            for (count, bare) in [(2, None), (2, Some(0)), (3, None), (3, Some(1)), (3, Some(2))] {
                let p = beside_band(ends, (text, crossings), count, bare);
                let lines = joined(&p);
                let side = state(&p, lines[0].0).attach[0].unwrap();
                let own = gap_and_size(state(&p, lines[0].0)).0;
                let (caps, near, far) = row(&p);
                let apart = (caps.iter().enumerate())
                    .flat_map(|(k, a)| caps[..k].iter().map(move |b| gap(a, b) / own))
                    .fold(f32::INFINITY, f32::min);
                let path: Vec<Rect> = kids(&p.doc, ident(&p.doc, 3), DocKind::Connector)
                    .into_iter()
                    .flat_map(|id| glyphs(&p, id))
                    .collect();
                let clear = (caps
                    .iter()
                    .flat_map(|a| path.iter().map(move |b| gap(a, b) / own)))
                .fold(f32::INFINITY, f32::min);
                let (mut back, mut hooked) = (0.0_f32, 0.0_f32);
                for &line in &lines {
                    if cap(&p, line, 0).is_none() {
                        let inked = glyphs(&p, line.0);
                        let first = inked
                            .iter()
                            .map(|ink| deep(&p, ink))
                            .fold(f32::INFINITY, f32::min);
                        back = back.max((first - far).abs());
                    }
                    if crossings == 0 {
                        hooked = hooked.max(bulge(&way(&p, line), (side.point, side.normal), far));
                    }
                }
                // With the other child across the node, the band is alone here.
                let alone = beside_band([ends[0], -ends[1]], (text, crossings), count, bare);
                let (_, by_itself, _) = row(&alone);
                let out = if crossings == 0 { near - by_itself } else { 0.0 };
                seen += caps.len();
                // Dots stand nearer the frame than a cap does, and those of a
                // braid level with its arrows' backs.
                let uneven = far - near > 1.0 || apart.min(clear) < 0.75 || back > 1.0 + 0.5 * caps[0].size.y;
                if uneven || hooked > 0.1 || out > 1.0 {
                    faults.push(format!(
                        "{ends:?} {text:?} {crossings} {count} {bare:?}: {near} to {far}, {apart} of \
                         their gap apart, {clear} from the path, one without {back} off, {hooked} hooked, {out} out"
                    ));
                }
            }
        }
    }
    assert!(seen > 400, "{seen}");
    assert!(
        faults.is_empty(),
        "{} {:#?}",
        faults.len(),
        &faults[..faults.len().min(12)]
    );
}

/// The ends of a capped braid follow a node that is dragged: with each unit
/// it moves, no point of a line moves by more than two units beyond that,
/// but where the braid gains or loses a crossing.
///
/// Controls, run and seen red: `woven_start` taking the first place that will
/// do for the sum ("1", "step 188: 4.81") or the nearest, however sharp ("3");
/// the cap's lead for the body's ("10", the first "12.4").
#[test]
fn test_projection_a_capped_braid_does_not_twitch_as_a_node_is_dragged() {
    let (mut faults, mut seen) = (Vec::new(), 0);
    let drags = [
        ((-150.0, 260.0), 3, 2),
        ((-150.0, 260.0), 2, 2),
        ((-150.0, 260.0), 3, 1),
        ((-150.0, 260.0), 2, 3),
        ((300.0, 120.0), 3, 2),
        ((20.0, -280.0), 4, 2),
        ((-220.0, -200.0), 2, 1),
    ];
    for (from, count, crossings) in drags {
        let from = Vec2::from(from);
        let mut last: Option<(Vec<Vec<Vec2>>, _)> = None;
        for step in 0..200 {
            let band = Band {
                stand: Stand {
                    at: from + from.normalize() * step as f32,
                    sides: ["auto"; 2],
                },
                count,
                text: "· ",
                crossings,
                caps: (0..count).flat_map(|k| [(k, 0), (k, 1)]).collect(),
            };
            let p = band.laid(true);
            let lines = joined(&p);
            let ways: Vec<_> = lines.iter().map(|&line| way(&p, line)).collect();
            let woven = |&(id, _): &(NodeId, bool)| {
                let band = state(&p, id).fans[0].band?;
                band.weave.map(|weave| weave.crossings)
            };
            let woven: Vec<_> = lines.iter().map(woven).collect();
            if let Some((was, _)) = last.as_ref().filter(|(_, as_often)| *as_often == woven) {
                let by = moved(was, &ways);
                seen += 1;
                if by > 3.0 {
                    faults.push(format!("{from} {count} {crossings} step {step}: {by}"));
                }
            }
            last = Some((ways, woven));
        }
    }
    assert!(seen > 1300, "{seen}");
    assert!(faults.is_empty(), "{} {faults:#?}", faults.len());
}
