// SPDX-License-Identifier: MPL-2.0

//! Lines that arch past the nodes in their way (V1-B74.11 on #453): a line
//! that skips a step of a row stays in view, on one half, and the lines to the
//! steps between stay level.

use glam::Vec2;
use serde_json::{json, Value};

use crate::arena::NodeId;
use crate::document::element::DocKind;
use crate::document::format::load;
use crate::document::mutation::compose;
use crate::document::mutation::ops::{DocMutation, NodeOp};
use crate::document::tests::writer_support::{request, saved, single};
use crate::document::writer::EditRequest;
use crate::flow::Rect;
use crate::projection::layers::Layer;
use crate::projection::state::LineState;
use crate::projection::tests::band_cap_tests::{cap, glyphs, sharpest};
use crate::projection::tests::fade_tests::evenly;
use crate::projection::tests::hide_tests::{drawn, inks, left_out, runs};
use crate::projection::tests::maps::{ident, kid, kids, load_map, node};
use crate::projection::tests::side_by_side_tests::state;
use crate::projection::tests::support::Projected;
use crate::projection::tests::toward_tests::{beside, changes, way};
use crate::projection::tests::weave_tests::crosses;

/// How high a link is.
const LINE: f32 = 16.0;

/// How large each step is.
const STEP: Vec2 = Vec2::new(130.0, 46.0);

/// How far the frame of a framed step stands out from it.
const FRAME: f32 = 8.0;

/// How far out of its box such a frame is drawn, its ring and all.
const FRAMED: f32 = FRAME + 1.0;

/// Six steps, nodes 1 to 6, each the child of the one before and `apart` from
/// it, and a link from the first to each of `to`.
fn steps(apart: Vec2, to: &[u32]) -> Projected {
    row([0, 1, 2, 3, 4, 5].map(|k| apart * k as f32), to)
}

/// The same with each step where `places` has it.
fn row(places: [Vec2; 6], to: &[u32]) -> Projected {
    boxes(&places, &[STEP; 6], false, to)
}

/// Steps where `places` has them, each as large as `sizes` says and `framed`
/// or not, with the links of [`steps`].
fn boxes(places: &[Vec2], sizes: &[Vec2], framed: bool, to: &[u32]) -> Projected {
    let steps = places.iter().zip(sizes).zip(0..).map(|((at, size), k)| {
        let links = match k {
            0 => to
                .iter()
                .map(|to| json!({"to": to, "content": "\u{2726} \u{b7} ", "size": 16.0}))
                .collect(),
            _ => Vec::new(),
        };
        let mut own = json!({
            "sections": [], "position": [at.x, at.y], "min_size": [size.x, size.y], "links": links,
        });
        if framed {
            own["frame"] = ring();
        }
        node(k + 1, (k > 0).then_some(k), own)
    });
    Projected::new(load_map(json!({ "nodes": steps.collect::<Vec<_>>() })))
}

/// The frame of a framed step.
fn ring() -> Value {
    json!({"inset": FRAME, "rings": [{
        "fit": "repeat", "size": 0.25, "color": "#30b082", "spans": [{"text": "\u{2500}"}],
        "vertical": "\u{2502}", "corners": ["\u{256d}", "\u{256e}", "\u{256f}", "\u{2570}"],
    }]})
}

/// The links of the first step, in order.
fn links(p: &Projected) -> Vec<&LineState> {
    let links = kids(&p.doc, ident(&p.doc, 1), DocKind::Link);
    links.into_iter().map(|id| state(p, id)).collect()
}

/// The line from the step before to step `k`.
fn level(p: &Projected, k: u32) -> &LineState {
    state(p, kid(&p.doc, ident(&p.doc, k), DocKind::Connector))
}

/// How far each point of `way` lies to the left of its straight way, and how
/// much of it lies behind a step of a row whose steps are `apart`.
fn seen(way: &[Vec2], apart: Vec2) -> (Vec<f32>, f32) {
    let straight = (way[way.len() - 1] - way[0]).normalize();
    let off = way.iter().map(|at| -straight.perp_dot(*at - way[0])).collect();
    let behind = |at: Vec2| {
        (0..6).any(|k| {
            let inside = at - apart * k as f32;
            inside.cmpgt(Vec2::ZERO).all() && inside.cmplt(STEP).all()
        })
    };
    let (mut hidden, mut all) = (0.0, 0.0);
    for leg in way.windows(2) {
        let long = leg[0].distance(leg[1]);
        all += long;
        hidden += if behind(0.5 * (leg[0] + leg[1])) {
            long
        } else {
            0.0
        };
    }
    (off, hidden / all)
}

/// A link that skips steps of a level row, or of one a little off level,
/// arches past them in one gesture, on the one half at both its ends and
/// whichever way the row runs, with none of it behind a step; and the
/// lines from step to step stay level.
///
/// Controls: a line that never arches ([`Past::of`](crate::projection::geometry::Past::of));
/// one that arrives on the other half than it leaves on; the half taken by the
/// larger room alone, however little it is larger
/// ([`Past::out`](crate::projection::geometry::Past::out)); and every line let
/// bend, however level.
#[test]
fn test_projection_a_link_past_a_step_of_a_row_stays_in_view() {
    for apart in [250.0, -250.0] {
        for slope in [0.0, 0.5, -0.5, 1.0, -1.0, 12.0, -12.0] {
            let apart = Vec2::new(apart, slope);
            for to in 3..=6 {
                let p = steps(apart, &[to]);
                let way = way(&links(&p)[0].path);
                let (off, hidden) = seen(&way, apart);
                let case = format!("{apart} to {to}");
                let [low, high] = [f32::min, f32::max].map(|of| off.iter().copied().fold(0.0, of));
                assert!(hidden == 0.0, "{case}: {hidden} of it is behind a step");
                // To the left of its way lies over the row, or under it.
                let over = if apart.x > 0.0 { high } else { -low };
                if slope.abs() <= 1.0 {
                    assert!(over > 40.0, "{case}: not over the row");
                }
                assert!(low > -0.01 || high < 0.01, "{case}: from {low} to {high}");
                assert_eq!(changes(&way), 0, "{case}: bends on both hands");
                if slope == 0.0 {
                    for k in 2..=6 {
                        let line = self::way(&level(&p, k).path);
                        let off = line.iter().map(|at| (at.y - line[0].y).abs()).fold(0.0, f32::max);
                        assert!(off < 0.01, "{case}: {off} off level to {k}");
                    }
                }
            }
        }
    }
}

/// Two links or three that skip steps of a row nest: the further one runs
/// further out all the way, clear of the nearer one, and none crosses another.
///
/// Control: a line that never arches ([`fan`](crate::projection::geometry::fan)).
#[test]
fn test_projection_links_past_steps_of_a_row_nest() {
    for slope in [0.0, 12.0, -12.0] {
        for to in [&[3, 4][..], &[3, 5], &[4, 6], &[5, 6], &[3, 4, 6], &[6, 4, 3]] {
            let p = steps(Vec2::new(250.0, slope), to);
            let mut ways: Vec<_> = links(&p).iter().map(|line| way(&line.path)).collect();
            ways.sort_by(|a, b| a[a.len() - 1].x.total_cmp(&b[b.len() - 1].x));
            for two in ways.windows(2) {
                // The first few points lie on the lead they leave with.
                let meet = crosses(&two[0][4..], &two[1][4..]);
                assert!(meet.is_empty(), "{slope} {to:?}: {meet:?}");
                // And clear of each other once they have left their node.
                let apart = |at: &Vec2| {
                    let to = two[1].iter().map(|other| at.distance(*other));
                    to.fold(f32::MAX, f32::min)
                };
                let left = two[0].iter().filter(|at| at.distance(two[0][0]) > 100.0);
                let gap = left.map(apart).fold(f32::MAX, f32::min);
                assert!(gap > LINE, "{slope} {to:?}: {gap} apart");
            }
        }
    }
}

/// How far `way` turns toward the hand that it turns the least to, in degrees:
/// nowhere in one gesture, and by half of an even S.
fn back(way: &[Vec2]) -> f32 {
    let turns = way.windows(3).filter_map(|at| {
        let (a, b) = (at[1] - at[0], at[2] - at[1]);
        (a.length().min(b.length()) > 0.01).then(|| a.angle_to(b).to_degrees())
    });
    let [left, right] = turns.fold([0.0_f32; 2], |[left, right], turn| {
        [left + turn.max(0.0), right + (-turn).max(0.0)]
    });
    left.min(right)
}

/// Hold the links of `p` to one gesture each, where they arch at least half the
/// way: nearer a level line they go over into the S of one. None crosses
/// another.
fn nest(case: &str, p: &Projected) {
    let ways: Vec<_> = links(p)
        .iter()
        .map(|line| {
            (
                way(&line.path),
                line.past.map(|past| past.open.max(past.over.open)),
            )
        })
        .collect();
    for (k, (way, [start, end])) in ways.iter().enumerate() {
        let back = back(way);
        assert!(start.max(*end) < 0.5 || back <= 3.0, "{case}, {k}: {back} back");
        for (other, (nearer, _)) in ways[..k].iter().enumerate() {
            let meet = crosses(&nearer[4..], &way[4..]);
            assert!(meet.is_empty(), "{case}, {other} and {k}: {meet:?}");
        }
    }
}

/// So they do where the steps stand unevenly, each with its middle up to five
/// or up to 25 units off the row and 80 to 170 from the one before, as large as
/// each other or not, and each in one gesture, be it one link, two or three.
///
/// Controls: a further link that arches no further than a nearer one
/// ([`Arch::over`](crate::projection::geometry::Arch::over)); and one that goes
/// further out over it at the end they share only.
#[test]
fn test_projection_links_past_steps_of_an_uneven_row_nest() {
    for uneven in 0..40 {
        for unlike in [false, true] {
            let sizes = [0, 1, 2, 3, 4, 5].map(|k| match unlike {
                false => STEP,
                true => {
                    STEP + Vec2::new(
                        ((uneven * 31 + k * 47) % 101 - 50) as f32,
                        ((uneven * 23 + k * 19) % 51 - 10) as f32,
                    )
                }
            });
            for off in [1.0, 5.0] {
                let mut x = 0.0;
                let places = [0, 1, 2, 3, 4, 5].map(|k| {
                    let middle = off * ((uneven * 7 + k * k * 5) % 11 - 5) as f32;
                    let size = sizes[k as usize];
                    let at = Vec2::new(x, middle - 0.5 * size.y);
                    x += size.x + (80 + (uneven * 37 + k * 53) % 91) as f32;
                    at
                });
                for to in [&[3][..], &[5], &[3, 5], &[3, 4, 6]] {
                    let p = boxes(&places, &sizes, false, to);
                    nest(&format!("{places:?}, {sizes:?}, {to:?}"), &p);
                }
            }
        }
    }
}

/// As a step of a row, level or not, is carried up or down through its place,
/// no link past it moves by more than six units at a time, but where one goes
/// over to its other half, or changes places with a line beside it at the node
/// they leave, which are changes at once. So a nest keeps its height whichever
/// way its links come near each other.
///
/// A step of an uneven row goes half as far: further out, a tall arch that
/// opens over it, steadily, rises by a little more than six units at a time.
///
/// Controls: a nest untangled as other lines are (`Lane::nest` in
/// `projection/geometry.rs`); one that gives way to the level line it goes over
/// (`untangle_holding` there); a fan that rises as a fountain for what
/// arches; two arches closer than a nest's step held out as others are
/// ([`fan`](crate::projection::geometry::fan)).
#[test]
fn test_projection_a_nest_moves_by_little_as_a_step_of_it_is_dragged() {
    let equal = [Vec2::new(140.0, 52.0); 6];
    let wide = [154.0, 118.0, 163.0, 137.0, 171.0, 92.0];
    let high = [59.0, 82.0, 43.0, 37.0, 77.0, 53.0];
    let unlike = [0, 1, 2, 3, 4, 5].map(|k| Vec2::new(wide[k], high[k]));
    let across = [0.0, 242.0, 479.0, 751.0, 1015.0, 1236.0];
    let apart = [0.0, 201.0, 427.0, 694.0, 953.0, 1242.0];
    for (sizes, across, offs, reach) in [
        (equal, across, [0.0; 6], 48),
        (equal, across, [0.0, -9.0, 6.0, 11.0, -7.0, 4.0], 24),
        (equal, across, [0.0, -19.0, 11.0, 23.0, -14.0, 9.0], 24),
        (equal, across, [0.0, 15.0, -10.0, -18.0, 8.0, -5.0], 24),
        (unlike, apart, [0.0; 6], 48),
    ] {
        let places = [0, 1, 2, 3, 4, 5].map(|k| {
            let middle = 26.0 + offs[k];
            Vec2::new(across[k], middle - 0.5 * sizes[k].y)
        });
        for to in [&[3, 4][..], &[4, 5, 6]] {
            for (k, place) in places.iter().enumerate() {
                let mut p = boxes(&places, &sizes, false, to);
                let mut was: Option<(Vec<Vec<Vec2>>, _)> = None;
                for half in -reach..=reach {
                    let at = *place + Vec2::new(0.0, 0.5 * half as f32);
                    let op = DocMutation::Node(NodeOp::SetPosition(at));
                    let step = vec![ident(&p.doc, k as u32 + 1)];
                    p.apply(request(single(DocKind::Node, op), step, "a step"))
                        .unwrap();
                    let now: Vec<_> = links(&p).iter().map(|line| evenly(&way(&line.path))).collect();
                    let here = (now, order(&p, &[2]));
                    let Some(then) = was.replace(here.clone()) else {
                        continue;
                    };
                    let halves = |ways: &[Vec<Vec2>]| ways.iter().map(|way| side(way)).collect::<Vec<_>>();
                    if halves(&then.0) != halves(&here.0) || then.1 != here.1 {
                        continue;
                    }
                    for (link, (was, now)) in then.0.iter().zip(&here.0).enumerate() {
                        let by = moved(was, now);
                        assert!(
                            by <= 6.0,
                            "{places:?}, {to:?}, step {k} at {half}: {link} by {by}"
                        );
                    }
                }
            }
        }
    }
}

/// The lines that leave the first step for the later ones, from the topmost
/// down: its links by their place, and then those to its children `steps`.
fn order(p: &Projected, steps: &[u32]) -> Vec<usize> {
    let mut lines = links(p);
    lines.extend(steps.iter().map(|k| level(p, *k)));
    let down = lines.iter().map(|line| {
        let way = way(&line.path);
        (way[1] - way[0]).normalize_or_zero().y
    });
    let down: Vec<f32> = down.collect();
    let mut order: Vec<usize> = (0..down.len()).collect();
    order.sort_by(|a, b| down[*a].total_cmp(&down[*b]));
    order
}

/// Which half `way` lies in, where it lies furthest from straight.
fn side(way: &[Vec2]) -> bool {
    let (off, _) = seen(way, Vec2::ZERO);
    let far = off.into_iter().max_by(|a, b| a.abs().total_cmp(&b.abs()));
    far.is_some_and(|far| far > 0.0)
}

/// Apply `op` to step `k`, and hold what is drawn to a reload.
fn edit(p: &mut Projected, k: u32, op: NodeOp) {
    let mutation = single(DocKind::Node, DocMutation::Node(op));
    p.apply(request(mutation, vec![ident(&p.doc, k)], "a step"))
        .unwrap();
    p.check().unwrap();
}

/// How far `now` runs from `was`, where it does furthest.
fn moved(was: &[Vec2], now: &[Vec2]) -> f32 {
    was.iter()
        .zip(now)
        .map(|(a, b)| a.distance(*b))
        .fold(0.0, f32::max)
}

/// As a step is carried down through the way of a line past it, the line opens
/// into its arch and closes again without a jump, but for the one change at
/// once of its half, where its way passes the step's middle, and that not
/// within a unit of the middle, where an aligned row stands. It arches at both
/// its ends, also where only one of them shares its side with the line to the
/// step, and each place is drawn as a reload draws it.
///
/// Controls: the other node not fanned again once the arch is known; an arch
/// that never opens by less than a third of a radian; and the half taken by
/// the larger room alone.
#[test]
fn test_projection_a_line_arches_as_a_step_comes_into_its_way() {
    let apart = Vec2::new(250.0, 0.0);
    let children = [(180.0, -22.0), (430.0, -22.0)];
    for (mut p, step, at) in [
        (steps(apart, &[3]), 2, apart),
        (
            beside("\u{b7}", &children, "right", "left"),
            10,
            children[0].into(),
        ),
    ] {
        let past = match step {
            2 => kid(&p.doc, ident(&p.doc, 1), DocKind::Link),
            _ => kid(&p.doc, ident(&p.doc, 11), DocKind::Connector),
        };
        let mut was: Option<Vec<Vec2>> = None;
        let mut jumps = Vec::new();
        for y in -100_i32..=100 {
            edit(&mut p, step, NodeOp::SetPosition(at + Vec2::new(0.0, y as f32)));
            let now = evenly(&way(&state(&p, past).path));
            let (off, _) = seen(&now, apart);
            if y.abs() > 60 {
                assert!(off.iter().all(|off| off.abs() < 0.01), "{y}: {off:?}");
            }
            if y.abs() <= 1 {
                let over = off.iter().any(|off| *off > 30.0) && off.iter().all(|off| *off > -0.01);
                assert!(over, "{y}: not over the row, {off:?}");
            }
            if let Some(was) = &was {
                let by = moved(was, &now);
                if by > 4.0 {
                    jumps.push((y, by));
                }
            }
            was = Some(now);
        }
        assert!(jumps.len() == 1, "{step}: {jumps:?}");
    }
}

/// And as the line to the second step fades away, the link closes up by as
/// little at a time, and lies level once it is gone.
///
/// Control: the step counted in full at any opacity.
#[test]
fn test_projection_a_link_closes_its_arch_as_what_it_passes_fades() {
    let mut p = steps(Vec2::new(250.0, 0.0), &[3]);
    let mut was = evenly(&way(&links(&p)[0].path));
    for k in (0..50).rev() {
        edit(&mut p, 2, NodeOp::SetOpacity(k as f32 / 50.0));
        let now = evenly(&way(&links(&p)[0].path));
        let by = moved(&was, &now);
        assert!(by < 4.0, "{k}: {by}");
        was = now;
    }
    assert!(was.iter().all(|at| (at.y - was[0].y).abs() < 0.01), "{was:?}");
}

/// Hold the links of `p`, whose boxes are `sizes` large and stand where
/// `places` has them, each with a frame `pad` around it, to arches that are
/// seen: each in one gesture on one half, with its top clear of a box that
/// reaches `past` from the way; each end in view for more than its glyphs are
/// high, and no more than two fifths of it behind a box in all; and none across
/// another.
fn arched(case: &str, p: &Projected, (places, sizes): (&[Vec2], &[Vec2]), pad: f32, past: f32) {
    let behind = |leg: &[Vec2]| {
        let at = 0.5 * (leg[0] + leg[1]);
        places.iter().zip(sizes).any(|(place, size)| {
            (at - *place + pad).cmpgt(Vec2::ZERO).all() && (at - *place).cmplt(*size + pad).all()
        })
    };
    let ways: Vec<_> = links(p).iter().map(|line| way(&line.path)).collect();
    for (k, way) in ways.iter().enumerate() {
        let (off, _) = seen(way, Vec2::ZERO);
        let [low, high] = [f32::min, f32::max].map(|of| off.iter().copied().fold(0.0, of));
        assert!(
            high > past + 1.0,
            "{case}, {k}: {high} over a box that reaches {past}"
        );
        assert!(
            low > -0.01 && changes(way) == 0,
            "{case}, {k}: bends on both hands"
        );
        let even = evenly(way);
        let leg = even[0].distance(even[1]);
        let hidden: Vec<bool> = even.windows(2).map(behind).collect();
        let share = hidden.iter().filter(|hidden| **hidden).count() as f32 / hidden.len() as f32;
        assert!(share < 0.4, "{case}, {k}: {share} of it is behind a box");
        let first = hidden.iter().position(|hidden| *hidden);
        let last = hidden.iter().rev().position(|hidden| *hidden);
        for end in [first, last].into_iter().flatten() {
            let long = end as f32 * leg;
            assert!(long > 1.5 * LINE, "{case}, {k}: an end is seen for {long}");
        }
        for (other, nearer) in ways[..k].iter().enumerate() {
            let meet = crosses(&nearer[4..], &way[4..]);
            assert!(meet.is_empty(), "{case}, {other} and {k}: {meet:?}");
        }
    }
}

/// An arch holds however close the boxes of a row or of a column stand, framed
/// or not, down to 20 units apart: it leaves steeper, and its top and both its
/// ends are seen. So are the glyphs drawn there, three or more of them beside
/// the box that it passes and one of the first three from either end: the
/// latter from 30 units on between frames, as a star has no room between two
/// that stand closer than it is wide and a gap to either side of it
/// ([`behind`](crate::projection::behind)).
///
/// Controls: a top that clears the box by no more on a way too short for it
/// ([`Past::risen`](crate::projection::geometry::Past::risen)); a turn of `geometry::ARCH_CAP` at most;
/// handles no longer than another path's
/// ([`path_through`](crate::projection::geometry::path_through)); handles
/// shortened as any other's
/// ([`Lane::keeps`](crate::projection::geometry::Lane::keeps)); and a path
/// ranked as one that does not face its end, where that lies nearer than the
/// two leads.
#[test]
fn test_projection_an_arch_holds_where_boxes_stand_close() {
    for column in [false, true] {
        for pad in [0.0, FRAMED] {
            for gap in [20.0, 30.0, 40.0, 50.0, 60.0] {
                for to in [&[3][..], &[3, 4]] {
                    let apart = match column {
                        false => Vec2::X * (STEP.x + 2.0 * pad + gap),
                        true => Vec2::Y * (STEP.y + 2.0 * pad + gap),
                    };
                    let places = [0, 1, 2, 3].map(|k| apart * k as f32);
                    let p = boxes(&places, &[STEP; 4], pad > 0.0, to);
                    let past = pad + 0.5 * if column { STEP.x } else { STEP.y };
                    let case = format!("column {column}, {pad} framed, {gap} apart, to {to:?}");
                    arched(&case, &p, (&places, &[STEP; 4]), pad, past);
                    for line in kids(&p.doc, ident(&p.doc, 1), DocKind::Link) {
                        let from = state(&p, line).attach[0].expect("it is tied").point;
                        let shown = inks(&drawn(&p, line));
                        let laid = inks(p.projector.laid(line).expect("it is laid"));
                        let off = |ink: &Rect| apart.normalize().perp_dot(ink.center() - from).abs();
                        let top = shown.iter().filter(|ink| off(ink) > past).count();
                        assert!(top >= 3, "{case}: {top} glyphs beside the box");
                        let ends = [&laid[..3], &laid[laid.len() - 3..]];
                        let seen = ends.map(|end| end.iter().any(|ink| shown.contains(ink)));
                        assert!(
                            seen == [true; 2] || pad > 0.0 && gap < 30.0,
                            "{case}: an end has no glyph near it, {seen:?}"
                        );
                    }
                }
            }
        }
    }
}

/// So it does past boxes of unlike sizes: a tall one between low ones, a wide
/// one between narrow ones, and the other way round.
///
/// Controls: a path that turns as far as it takes for the box's corners alone,
/// however low the top of its arch then is
/// ([`Past::risen`](crate::projection::geometry::Past::risen)).
#[test]
fn test_projection_an_arch_passes_boxes_of_any_size() {
    let of = |sizes: [(f32, f32); 5]| sizes.map(Vec2::from);
    let low = (130.0, 46.0);
    for (name, sizes) in [
        ("a tall one between", of([low, (130.0, 140.0), low, low, low])),
        ("a wide one between", of([low, (320.0, 46.0), low, low, low])),
        (
            "tall ends",
            of([(130.0, 160.0), low, (130.0, 160.0), low, (130.0, 160.0)]),
        ),
        (
            "all unlike",
            of([(90.0, 46.0), (200.0, 90.0), (60.0, 30.0), (260.0, 120.0), low]),
        ),
        ("tiny", of([(40.0, 30.0); 5])),
    ] {
        for column in [false, true] {
            for gap in [40.0, 80.0] {
                let mut at = 0.0;
                let places = sizes.map(|size| {
                    let here = at;
                    at += gap + if column { size.y } else { size.x };
                    match column {
                        false => Vec2::new(here, -0.5 * size.y),
                        true => Vec2::new(-0.5 * size.x, here),
                    }
                });
                let p = boxes(&places, &sizes, false, &[3, 4, 5]);
                let past = 0.5 * if column { sizes[1].x } else { sizes[1].y };
                let case = format!("{name}, column {column}, {gap} apart");
                arched(&case, &p, (&places, &sizes), 0.0, past);
            }
        }
    }
}

/// Two links that skip steps do not cross, and each rises and falls in one
/// gesture, however unevenly the steps stand: each of the later five a good
/// half of a box above the first, level with it, or as far below it, of which
/// every fifth of all the cases is held, and a few rows that stand further
/// apart.
///
/// Controls: each on the half where it has less to go round, whatever the
/// shorter one does ([`Past::held`](crate::projection::geometry::Past)); a
/// further link whose own way is free left as it is
/// ([`Arch::over`](crate::projection::geometry::Arch::over)); in the rows
/// that stand further apart, a shorter link that holds a longer one alike
/// whether it arches or not, or not at all where it does not; and, for the
/// one gesture, one that goes further out over a shorter one at the end they
/// share only, one that goes over to its other half by degrees, and a fan that
/// holds an arch off a line that barely opens by a whole step.
#[test]
fn test_projection_links_past_steps_far_off_a_row_do_not_cross() {
    let pairs = [[3, 4], [3, 5], [3, 6], [4, 5], [4, 6], [5, 6]];
    let even = (0..3 * 3 * 3 * 3 * 3 * pairs.len()).step_by(5).map(|case| {
        let mut code = case / pairs.len();
        let offs = [(); 5].map(|()| {
            let off = 30.0 * ((code % 3) as f32 - 1.0);
            code /= 3;
            off
        });
        (offs, pairs[case % pairs.len()])
    });
    let apart = [
        ([-80.0, 80.0, 80.0, -80.0, -80.0], [4, 6]),
        ([0.0, 0.0, 120.0, 120.0, 0.0], [3, 5]),
        ([-120.0, -120.0, 0.0, 0.0, 0.0], [3, 5]),
        ([120.0, -120.0, 0.0, 0.0, 0.0], [3, 6]),
    ];
    for (offs, to) in even.chain(apart) {
        let places = [0, 1, 2, 3, 4, 5].map(|k| {
            let off = if k == 0 { 0.0 } else { offs[k - 1] };
            Vec2::new(250.0 * k as f32, off)
        });
        nest(&format!("{places:?}, {to:?}"), &row(places, &to));
    }
}

/// As the step that a link passes is carried along the row from near the first
/// to near the third, the link moves by little at a time.
///
/// Controls: a path ranked as one that does not face its end, where that lies
/// nearer than the two leads; and handles shortened as any other's
/// ([`Lane::keeps`](crate::projection::geometry::Lane::keeps)).
#[test]
fn test_projection_an_arch_moves_by_little_as_a_step_comes_near() {
    for column in [false, true] {
        for pad in [0.0, FRAME] {
            for to in [&[3][..], &[3, 4]] {
                let (along, size) = if column {
                    (Vec2::Y, STEP.y)
                } else {
                    (Vec2::X, STEP.x)
                };
                let apart = along * (size + 2.0 * pad + 50.0);
                let places = [0, 1, 2, 3].map(|k| apart * k as f32);
                let mut p = boxes(&places, &[STEP; 4], pad > 0.0, to);
                let mut was: Option<Vec<Vec<Vec2>>> = None;
                for half in -60_i32..=60 {
                    edit(&mut p, 2, NodeOp::SetPosition(apart + along * 0.5 * half as f32));
                    let now: Vec<_> = links(&p).iter().map(|line| evenly(&way(&line.path))).collect();
                    for (was, now) in was.iter().flatten().zip(&now) {
                        let by = moved(was, now);
                        assert!(by < 4.0, "column {column}, {pad} framed, {to:?}, {half}: {by}");
                    }
                    was = Some(now);
                }
            }
        }
    }
}

/// Steps of a row, `apart` from one another, each with its text and `framed` or
/// not, and the links `to` between them, from and to which, each of them what
/// `link` says.
fn banded(steps: u32, apart: f32, framed: bool, to: &[(u32, u32)], link: &Value) -> Projected {
    let nodes = (1..=steps).map(|k| {
        let links = to.iter().filter(|(from, _)| *from == k).map(|(_, to)| {
            let mut link = link.clone();
            link["to"] = json!(to);
            link
        });
        let mut own = json!({
            "sections": [{"spans": [{"text": format!("step {k}")}]}], "min_size": [140.0, 52.0],
            "position": [(k - 1) as f32 * apart, 0.0], "links": links.collect::<Vec<_>>(),
        });
        if framed {
            own["frame"] = ring();
        }
        node(k, (k > 1).then(|| k - 1), own)
    });
    Projected::new(load_map(json!({ "nodes": nodes.collect::<Vec<_>>() })))
}

/// Links between the same two steps, past one or two others, arch as one: each
/// is the same arch beside its neighbor, bends one way but for three degrees,
/// crosses none of the others, stays clear of every step it passes, all of its
/// glyphs in view where the steps do not stand close, and starts and ends near
/// its own two, whichever of them it is from. One that is to cross its neighbor
/// does so along the arch, as clear of the steps.
///
/// Controls: the lines beside the middle as those of any band (`path_beside`
/// in `projection/geometry.rs`); a middle that arches as one alone does
/// (`Past::raised` and `Arch::raised` there); a band that leaves as wide as any
/// (`BAND_ARCHED` there); the outer lines held to the cap of an arch
/// ([`fan`](crate::projection::geometry::fan)), or leaving steeper than their
/// fan has them (`arch_beside` there); no more height for the flanks (`FLANK`
/// there); an innermost line as near the steps as a single one (`INNERMOST` in
/// `projection/stages.rs`); a braid whose middle arches as one alone
/// (`Weave::swings`), or no higher than it swings in over its flanks (`BRAIDED`
/// in `projection/stages.rs`), or that keeps the air of a level one (`band_middle` in
/// `projection/stages.rs`); each line of a band taking a place of its own in
/// the order of its side, so that in a tight row the next line there takes one
/// of the band's (`placed` there).
#[test]
fn test_projection_links_between_the_same_steps_arch_as_one() {
    let marks = "\u{2726} \u{b7} ";
    for apart in [200.0, 234.0, 250.0, 286.0] {
        for (text, crossings) in [(marks, 0), ("then it follows ", 0), (marks, 1)] {
            // Three lines have no room to cross on so short a way.
            if apart < 234.0 && crossings > 0 {
                continue;
            }
            for to in [
                &[(1, 3), (3, 1)][..],
                &[(1, 3), (1, 3)],
                &[(3, 1), (1, 3), (3, 1)],
                &[(1, 4), (4, 1)],
                &[(1, 4), (1, 4)],
                &[(4, 1), (1, 4), (4, 1)],
                &[(1, 3), (3, 1), (1, 4)],
            ] {
                together(
                    &format!("{apart} {text:?} {crossings} {to:?}"),
                    apart,
                    to,
                    (text, crossings),
                );
            }
        }
    }
}

/// Hold each of the links `to` of [`banded`] to one arch, clear of the steps it
/// passes, in view from end to end, and across the others of its band as often
/// as they are to cross, and no others.
fn together(case: &str, apart: f32, to: &[(u32, u32)], (text, crossings): (&str, u8)) {
    let steps = to.iter().map(|(from, to)| *from.max(to)).max().expect("a link");
    let link = json!({"content": text, "size": 16.0, "crossings": crossings});
    let p = banded(steps, apart, false, to, &link);
    // One over a band starts as far out as over a single line.
    let one = to.iter().all(|(a, b)| a.min(b) == &1 && *a.max(b) == steps);
    let most = if one { 80.0 } else { 135.0 };
    let mut ways: Vec<([u32; 2], Vec<Vec2>)> = Vec::new();
    for k in 1..=steps {
        let to = to.iter().filter(|(from, _)| *from == k).map(|(_, to)| *to);
        for (id, to) in kids(&p.doc, ident(&p.doc, k), DocKind::Link).into_iter().zip(to) {
            let line = state(&p, id);
            let case = format!("{case}, {k} to {to}");
            // Between steps this close one glyph may come too near to show.
            let hidden = usize::from(apart < 234.0);
            let out = left_out(&p, id);
            assert!(out <= hidden, "{case}: {out} glyphs out of view");
            let held = line.fans[0].hold.max(line.fans[1].hold);
            assert!(held <= most, "{case}: it starts {held} out");
            let (way, ends) = (way(&line.path), [k.min(to), k.max(to)]);
            let passed = (ends[0]..ends[1] - 1).flat_map(|k| {
                let middle = Vec2::new(k as f32 * apart + 70.0, 26.0);
                let off = move |at: &Vec2| (*at - middle).abs() - Vec2::new(70.0, 26.0);
                way.iter().map(move |at| off(at).max(Vec2::ZERO).length())
            });
            let near = passed.fold(f32::MAX, f32::min);
            assert!(near >= 0.5 * LINE, "{case}: {near} from a step");
            let back = back(&way);
            assert!(crossings > 0 || back <= 3.0, "{case}: {back} back");
            for (others, other) in &ways {
                let meet = crosses(&other[4..other.len() - 4], &way[4..way.len() - 4]);
                let times = if *others == ends {
                    usize::from(crossings)
                } else {
                    0
                };
                assert_eq!(meet.len(), times, "{case} and {others:?}: {meet:?}");
            }
            ways.push((ends, way));
        }
    }
}

/// Caps take nothing from a band that arches: with them at one end of each line
/// or at both, every glyph and every cap is in view, no cap meets another, and
/// no line has a knee: it turns no more sharply than half as much again as the
/// band does without, or than along a circle of `OPENING` units where it opens
/// for its caps, as one of dots does.
///
/// Controls: caps where a level band would have them (`capped` left out of the
/// gap in [`fan`](crate::projection::geometry::fan)); a band that stands no
/// higher for the room of its caps, or only as much as it is wider for it
/// (`caps` in `half_bands` of `projection/stages.rs`); and one that opens over a
/// tenth of the way (`OPENING_REACH`).
#[test]
fn test_projection_a_band_with_caps_arches_as_one_without() {
    const OPENING: f32 = 60.0;
    let marks = "\u{2726} \u{b7} ";
    for (text, crossings) in [(marks, 0), ("then it follows ", 0), ("\u{b7} ", 0), (marks, 1)] {
        for to in [
            &[(1, 3), (3, 1)][..],
            &[(1, 3), (1, 3)],
            &[(3, 1), (1, 3), (3, 1)],
            &[(1, 4), (4, 1)],
        ] {
            for framed in [false, true] {
                let bare = json!({"content": text, "size": 16.0, "crossings": crossings});
                let lines = |link: &Value| {
                    let steps = to.iter().map(|(from, to)| *from.max(to)).max().expect("a link");
                    let p = banded(steps, 250.0, framed, to, link);
                    let of = |k| kids(&p.doc, ident(&p.doc, k), DocKind::Link).into_iter();
                    let ids: Vec<_> = (1..=steps)
                        .flat_map(|k| of(k).map(move |id| (id, k == 1)))
                        .collect();
                    (p, ids)
                };
                let (p, ids) = lines(&bare);
                let sharp = ids.iter().map(|id| sharpest(&way(&state(&p, id.0).path)));
                let sharp = sharp.fold(0.0, f32::max);
                for ends in [&["cap_start"][..], &["cap_start", "cap_end"]] {
                    let mut link = bare.clone();
                    for end in ends {
                        link[*end] = json!({"spans": [{"text": "\u{25bc}"}]});
                    }
                    let (p, ids) = lines(&link);
                    let case = format!("{text:?} {crossings} {to:?}, framed {framed}, {ends:?}");
                    let mut caps: Vec<Rect> = Vec::new();
                    for id in ids {
                        let shown = runs(&p, id.0, Layer::Connections);
                        let shown: usize = shown.iter().map(|run| inks(run).len()).sum();
                        assert_eq!(shown, glyphs(&p, id.0).len(), "{case}: glyphs in view");
                        let own: Vec<_> = (0..2).filter_map(|end| cap(&p, id, end)).collect();
                        assert_eq!(own.len(), ends.len(), "{case}: caps");
                        for cap in &own {
                            let meet = caps.iter().find(|other| {
                                let deep = cap.max().min(other.max()) - cap.origin.max(other.origin);
                                deep.min_element() > 0.0
                            });
                            assert!(meet.is_none(), "{case}: {cap:?} in {meet:?}");
                        }
                        caps.extend(own);
                        let line = state(&p, id.0);
                        let opens = line
                            .fans
                            .iter()
                            .any(|fan| fan.band.is_some_and(|band| band.open.is_some()));
                        let way = way(&line.path);
                        let turn = sharpest(&way);
                        let most = (1.5 * sharp).max(if opens { 1.0 / OPENING } else { 0.0 });
                        assert!(turn <= most, "{case}: turns by {turn}, without caps {sharp}");
                    }
                }
            }
        }
    }
}

/// A link past a step that stands any way off the row shows all its glyphs: it
/// goes round the step by as little as keeps the step from hiding one, so it
/// bows also where its straight way would only pass too near. It opens and
/// closes that bow without a jump, but for the one where it changes its half.
/// Two links between the same steps show all of theirs too.
///
/// Control: a step asked for as the box it is, and not for what it hides
/// (`Attach::clears`).
#[test]
fn test_projection_a_link_past_a_step_off_the_row_shows_all_its_glyphs() {
    let mut faults = Vec::new();
    for text in ["\u{2726} \u{b7} ", "then it follows "] {
        for framed in [false, true] {
            for to in [&[(1, 3)][..], &[(1, 3), (3, 1)]] {
                let link = json!({"content": text, "size": 16.0});
                let mut p = banded(3, 250.0, framed, to, &link);
                let of = |k| kids(&p.doc, ident(&p.doc, k), DocKind::Link);
                let ids = [of(1), of(3)].concat();
                let case = format!("{text:?} {to:?}, framed {framed}");
                let (mut was, mut jumps) = (None, Vec::new());
                for half in -160..=160 {
                    let y = 0.5 * half as f32;
                    edit(&mut p, 2, NodeOp::SetPosition(Vec2::new(250.0, y)));
                    let out: usize = ids.iter().map(|id| left_out(&p, *id)).sum();
                    if half % 10 == 0 && out > 0 {
                        faults.push(format!("{case}, {y} off: {out} glyphs out of view"));
                    }
                    let now = evenly(&way(&state(&p, ids[0]).path));
                    let by = was
                        .replace(now.clone())
                        .map_or(0.0, |was: Vec<Vec2>| moved(&was, &now));
                    if by > 4.0 {
                        jumps.push((y, by));
                    }
                }
                let one = matches!(jumps[..], [(y, _)] if y.abs() <= 2.0);
                assert!(to.len() > 1 || one, "{case}: {jumps:?}");
            }
        }
    }
    assert!(faults.is_empty(), "{faults:#?}");
}

/// A link past two steps, one of which stands off the row, shows all its glyphs
/// too: it goes round that one on the far side for as long as its arch on the
/// near one would touch it. So it changes its half at most twice as the step is
/// dragged from above the row to below it: once where the half above the step
/// comes free, and once at the row, over which it goes past an even one. A map
/// and its mirror image draw it alike, whichever way it runs. Past two steps
/// off to the same side it shows all too, but for a woven pair between frames,
/// whose lines swing wider than they arch.
///
/// Controls, in `projection/stages.rs`: a link held to a half only within the
/// angle of its arch (`Past::reaches` for `Past::meets` in `hold_aside`), or
/// only by the lines that leave its own side (`sides` there), or by one
/// straight ahead to neither (`counts` there).
#[test]
fn test_projection_a_link_past_a_step_goes_round_it_on_the_free_half() {
    let long = [(1, 4)];
    let band = [(1, 4), (1, 4), (4, 1)];
    let cases: [(&[(u32, u32)], u8); 4] = [(&long, 0), (&band, 0), (&band[1..], 1), (&[(1, 4), (1, 3)], 0)];
    let mut faults = Vec::new();
    for framed in [false, true] {
        for (to, crossings) in cases {
            let case = format!("{to:?} {crossings}, framed {framed}");
            let link = json!({"content": "\u{2726} \u{b7} ", "size": 16.0, "crossings": crossings});
            // The second is the first's mirror image, each link from its other end.
            let back: Vec<_> = to.iter().map(|(from, to)| (5 - from, 5 - to)).collect();
            let mut maps = [to, &back].map(|to| banded(4, 250.0, framed, to, &link));
            let mut both = banded(4, 250.0, framed, to, &link);
            let ids = |p: &Projected| -> Vec<NodeId> {
                let of = |k| kids(&p.doc, ident(&p.doc, k), DocKind::Link);
                (1..=4).flat_map(of).collect()
            };
            let out = |p: &Projected| ids(p).iter().map(|id| left_out(p, *id)).sum::<usize>();
            let mut halves: Vec<(i32, bool)> = Vec::new();
            for y in (-160..=160).step_by(5) {
                let at = |k: u32| NodeOp::SetPosition(Vec2::new((k - 1) as f32 * 250.0, y as f32));
                for (p, k) in maps.iter_mut().zip([2, 3]) {
                    edit(p, k, at(k));
                }
                edit(&mut both, 2, at(2));
                edit(&mut both, 3, at(3));
                let apart = framed && crossings > 0;
                let lost = [out(&maps[0]), out(&maps[1]), if apart { 0 } else { out(&both) }];
                if lost != [0; 3] {
                    faults.push(format!("{case}, {y} off: {lost:?} glyphs out of view"));
                }
                // Each from left to right: which line of a band is which goes by
                // their place in the map.
                let [lines, images] = [false, true].map(|image| {
                    let p = &maps[usize::from(image)];
                    let ways = ids(p).into_iter().map(|id| {
                        let mut way = evenly(&way(&state(p, id).path));
                        if image {
                            way.iter_mut().for_each(|at| at.x = 890.0 - at.x);
                        }
                        if way[0].x > way[way.len() - 1].x {
                            way.reverse();
                        }
                        way
                    });
                    ways.collect::<Vec<_>>()
                });
                for (at, line) in lines.iter().enumerate() {
                    let by = images.iter().map(|image| moved(line, image));
                    let by = by.fold(f32::MAX, f32::min);
                    if by > 1.0 {
                        faults.push(format!("{case}, {y} off: {at} by {by} from its mirror image"));
                    }
                }
                let off = lines[0].iter().map(|at| at.y - 26.0);
                let below = off.max_by(|a, b| a.abs().total_cmp(&b.abs())).unwrap();
                if halves.last().is_none_or(|last| last.1 != (below > 0.0)) {
                    halves.push((y, below > 0.0));
                }
            }
            // From above the row: it goes over once that is free, else under,
            // and over again from the row on.
            let free = halves.iter().skip_while(|half| !half.1).collect::<Vec<_>>();
            if halves.len() > 3 || !matches!(free[..], [_, (0, false)]) {
                faults.push(format!("{case}: below the row or not from {halves:?}"));
            }
        }
    }
    assert!(faults.is_empty(), "{faults:#?}");
}

/// Nodes of 140 by 52, `framed` or not, each with its parent and its place, and
/// the links `to` between them, from and to which.
fn around(framed: bool, of: &[(Option<u32>, Vec2)], to: &[(u32, u32)]) -> Projected {
    around_with(framed, of, to, &[])
}

/// [`around`], where the lines to the nodes of `lines` have the connector
/// named there.
fn around_with(
    framed: bool,
    of: &[(Option<u32>, Vec2)],
    to: &[(u32, u32)],
    lines: &[(u32, &Value)],
) -> Projected {
    let nodes = (1..).zip(of).map(|(k, (parent, at))| {
        let links = to.iter().filter(|(from, _)| *from == k);
        let links = links.map(|(_, to)| json!({"to": to, "content": "\u{2726} \u{b7} ", "size": 16.0}));
        let mut own = json!({
            "sections": [{"spans": [{"text": format!("step {k}")}]}], "min_size": [140.0, 52.0],
            "position": [at.x, at.y], "links": links.collect::<Vec<_>>(),
        });
        if framed {
            own["frame"] = ring();
        }
        if let Some((_, line)) = lines.iter().find(|(to, _)| *to == k) {
            own["connector"] = (*line).clone();
        }
        node(k, *parent, own)
    });
    Projected::new(load_map(json!({ "nodes": nodes.collect::<Vec<_>>() })))
}

/// Which half a long link takes between two children as far off on either hand
/// hangs on where they stand, not on which has the newest line: over a row and
/// to the right of a column, after an edit as after a save and a load. Each of
/// the two gets a further link in turn, whose line is then the youngest.
///
/// Control: lines as long in the order of their [`NodeId`] alone
/// (`Way::by_length` in `projection/stages.rs`).
#[test]
fn test_projection_a_long_link_keeps_its_half_over_a_reload() {
    let mut faults = Vec::new();
    for framed in [false, true] {
        for column in [false, true] {
            for (off, to) in [60.0, 70.0, 80.0, 90.0, 100.0]
                .into_iter()
                .flat_map(|off| [(off, 2), (off, 3)])
            {
                // A column's children stand apart by their width.
                let at = |along: f32, off: f32| match column {
                    true => Vec2::new(off * 2.0, along),
                    false => Vec2::new(along, off),
                };
                let places = [
                    (None, at(0.0, 0.0)),
                    (Some(1), at(250.0, -off)),
                    (Some(1), at(250.0, off)),
                    (Some(1), at(250.0, 0.0)),
                    (Some(4), at(500.0, 0.0)),
                ];
                let mut p = around(framed, &places, &[(1, 5)]);
                let long = links(&p)[0].path.clone();
                let was = evenly(&way(&long));
                let [one, other] = [1, to].map(|k| ident(&p.doc, k));
                let more = compose::connect(&p.doc, &[one], other, false).unwrap();
                p.apply(EditRequest::new(more, "connect")).unwrap();
                p.check().unwrap();
                let again = Projected::new(load(&saved(&p.doc)).unwrap());
                let [now, then] = [&p, &again].map(|p| evenly(&way(&links(p)[0].path)));
                let by = moved(&now, &then);
                let case = format!("{framed} {column} {off} {to}");
                if by > 1.0 {
                    faults.push(format!("{case}: {by} away after a reload"));
                }
                // Over the row, to the right of the column: to the left of a way
                // to the right, and of one down.
                for (way, when) in [(&was, "before"), (&now, "after")] {
                    if !side(way) {
                        faults.push(format!("{case}: on the other half {when}"));
                    }
                }
            }
        }
    }
    assert!(faults.is_empty(), "{faults:#?}");
}

/// A branch whose children are spread evenly keeps the arch of a long link as it
/// is while the whole of it is dragged by fractions of a unit, in which the
/// equal lengths of the two lines beside the link's way differ by a rounding: in
/// a row, in a column, and in a column that grows upward, where the two end at
/// one height and one of them is taller.
///
/// Controls: in `Way` of `projection/stages.rs`, lengths compared to the last
/// bit, and ends as they lie on the canvas, in steps of a sixteenth.
#[test]
fn test_projection_a_long_link_keeps_its_half_while_its_branch_is_dragged() {
    let mut faults = Vec::new();
    let level = [(0.0, 70.0), (0.0, 90.0), (1.0, 70.0), (1.0, 90.0)];
    for (up, off) in level.into_iter().chain([(-1.0, 80.0)]) {
        for framed in [false, true] {
            // A column's children stand apart by their width.
            let at = |along: f32, off: f32| match up == 0.0 {
                true => Vec2::new(along, off),
                false => Vec2::new(off * 2.0, along * up),
            };
            let places = [
                (None, at(0.0, 0.0)),
                (Some(1), at(250.0, -off)),
                (Some(1), at(250.0, off)),
                (Some(1), at(250.0, 0.0)),
                (Some(4), at(500.0, 0.0)),
            ];
            let mut p = around(framed, &places, &[(1, 5)]);
            let mut by = Vec2::new(0.73, 0.37);
            if up < 0.0 {
                let more = Vec2::new(0.0, 9.3);
                let size = Vec2::new(140.0, 52.0) + more;
                edit(&mut p, 3, NodeOp::SetMinSize(Some(size)));
                edit(&mut p, 3, NodeOp::SetPosition(places[2].1 - more));
                // Where the two end falls between two sixteenths at every other
                // step.
                by.y = 13.0 / 32.0;
            }
            let all = [1, 2, 3, 4, 5].map(|k| ident(&p.doc, k));
            let first = evenly(&way(&links(&p)[0].path));
            let mut jumps = Vec::new();
            for step in 1..=300 {
                let drag = single(DocKind::Node, DocMutation::Node(NodeOp::Nudge(by)));
                let drag = request(drag, all.to_vec(), "the branch");
                p.apply(drag).unwrap();
                let now = evenly(&way(&links(&p)[0].path));
                let back: Vec<Vec2> = now.iter().map(|at| *at - by * step as f32).collect();
                if moved(&first, &back) > 1.0 {
                    jumps.push(step);
                }
            }
            p.check().unwrap();
            if let Some(at) = jumps.first() {
                let times = jumps.len();
                faults.push(format!("{up} {off} {framed}: {times} steps, from {at}"));
            }
        }
    }
    assert!(faults.is_empty(), "{faults:#?}");
}

/// A link and its way back past a step keep their places beside each other, and
/// do not cross, while the step that they join to the first is dragged off the
/// row and their arch closes: neither changes places with the other at one end
/// and back again. They move by more than ten units only as they go to another
/// side of it.
///
/// Control: each seen at the top of its own arch, not of the one they share
/// (`shared` in `Projector::fanned`).
#[test]
fn test_projection_a_link_and_its_way_back_keep_their_places_as_their_arch_closes() {
    for framed in [false, true] {
        let marks = json!({"content": "\u{2726} \u{b7} ", "size": 16.0});
        let mut p = banded(3, 250.0, framed, &[(1, 3), (3, 1)], &marks);
        let mut was: Option<[Vec<Vec2>; 2]> = None;
        let (mut jumps, mut crossed) = (Vec::new(), Vec::new());
        for y in (160..=400).map(|half| half as f32 * 0.5) {
            edit(&mut p, 3, NodeOp::SetPosition(Vec2::new(500.0, y)));
            let now = [1, 3].map(|k| {
                let link = kid(&p.doc, ident(&p.doc, k), DocKind::Link);
                way(&state(&p, link).path)
            });
            let [a, b] = [0, 1].map(|k: usize| &now[k][4..now[k].len() - 4]);
            if !crosses(a, b).is_empty() {
                crossed.push(y);
            }
            let now = now.map(|way| evenly(&way));
            if let Some(was) = &was {
                if (0..2).any(|k| moved(&was[k], &now[k]) > 10.0) {
                    jumps.push(y);
                }
            }
            was = Some(now);
        }
        assert!(crossed.is_empty(), "{framed}: they cross at {crossed:?}");
        let change = jumps
            .last()
            .zip(jumps.first())
            .map_or(0.0, |(last, first)| last - first);
        assert!(
            jumps.len() <= 3 && change <= 2.0,
            "{framed}: they jump at {jumps:?}"
        );
    }
}

/// A node holds a link past it to the free half whichever way its own line comes
/// to it: one far above the row, which its line reaches from the top of the
/// first step round into its left side, and one whose line is straight or has a
/// point of its own. All glyphs of the link stay in view, also where a shorter
/// link arches beneath it and takes it higher than it stands by itself.
///
/// Controls: a path that does not arch itself holds none (`one.goes` asked of
/// the shorter ones too in `Projector::hold_aside`); a link taken as high as it
/// stands by itself (the turn of `Past::nested` left out there); and one over
/// shorter ones taken to run straight on no further than alone (`held` in
/// `Past::nested`).
#[test]
fn test_projection_a_link_goes_round_a_step_whose_own_line_comes_round_to_it() {
    let mut faults = Vec::new();
    let own = [
        json!({}),
        json!({"straight": true}),
        json!({"control_points": [[0.0, -12.0]]}),
    ];
    // A second step off the row holds the link to the other half too.
    let (level, off) = ((100..=200).step_by(5), (115..=200).step_by(5));
    let near = level.map(|up| (up, 0.0)).chain(off.map(|up| (up, 10.0)));
    let near: Vec<(i32, f32)> = near.collect();
    // Past three steps, over two links, to one further off.
    let far = [(240, 0.0), (240, 5.0), (240, 10.0), (240, 15.0)];
    for own in &own {
        for (gap, to, places) in [
            (250.0, &[(1, 4)][..], &near[..]),
            (250.0, &[(1, 4), (1, 3)], &near),
            (260.0, &[(1, 5), (1, 4), (1, 3)], &far),
        ] {
            for &(up, low) in places {
                let row = |k: u32, y: f32| ((k > 0).then_some(k), Vec2::new(k as f32 * gap, y));
                let above = (Some(1), Vec2::new(gap, -up as f32));
                let p = around_with(
                    true,
                    &[
                        row(0, 0.0),
                        row(1, low),
                        row(2, 0.0),
                        row(3, 0.0),
                        row(4, 0.0),
                        above,
                    ],
                    to,
                    &[(6, own)],
                );
                for (k, id) in kids(&p.doc, ident(&p.doc, 1), DocKind::Link)
                    .into_iter()
                    .enumerate()
                {
                    let lost = left_out(&p, id);
                    if lost > 0 {
                        faults.push(format!("{own} {up} above, {low} low: {lost} of {:?}", to[k]));
                    }
                }
            }
        }
    }
    assert!(faults.is_empty(), "{faults:#?}");
}

/// Two links between the same two steps stay one arch, clear of the step they
/// pass, where the first has a further child beside them, which its line to
/// them shares a side with.
///
/// Control: a band's room not opened as it arches (`Room::opened` in
/// `projection/geometry.rs`).
#[test]
fn test_projection_a_band_arches_beside_a_child_off_the_row() {
    let size = Vec2::new(140.0, 52.0);
    let places = [[0.0, 0.0], [250.0, 12.0], [500.0, 0.0], [450.0, -100.0]].map(Vec2::from);
    let nodes = (1..=4).map(|k: u32| {
        let link = |to: u32| json!([{"to": to, "content": "\u{2726} \u{b7} ", "size": 16.0}]);
        let links = match k {
            1 => link(3),
            3 => link(1),
            _ => json!([]),
        };
        let own =
            json!({"sections": [], "position": places[k as usize - 1], "min_size": size, "links": links});
        node(k, (k > 1).then(|| if k < 4 { k - 1 } else { 1 }), own)
    });
    let p = Projected::new(load_map(json!({ "nodes": nodes.collect::<Vec<_>>() })));
    for k in [1, 3] {
        let &[link] = &kids(&p.doc, ident(&p.doc, k), DocKind::Link)[..] else {
            panic!("one link of step {k}");
        };
        let way = way(&state(&p, link).path);
        let middle = places[1] + 0.5 * size;
        let off = way
            .iter()
            .map(|at| ((*at - middle).abs() - 0.5 * size).max(Vec2::ZERO).length());
        let near = off.fold(f32::MAX, f32::min);
        assert!(near >= 0.5 * LINE, "from {k}: {near} from the step");
        assert!(back(&way) <= 3.0, "from {k}: {} back", back(&way));
    }
}

/// So little do the links move past a step that is dragged where the first has
/// a further child off the row (5120214240 on #459): its line, which an arch
/// comes near, turns sooner for the arch and not the arch for it.
///
/// Control: an arch whose handles are halved for a line that could turn sooner
/// itself (`untangle_holding` in `projection/geometry.rs`).
#[test]
fn test_projection_an_arch_moves_by_little_beside_a_line_off_the_row() {
    let across = [0.0, 224.0, 504.0, 749.0, 1012.0];
    for text in ["\u{2726} \u{b7} ", "then it follows "] {
        for (off, to) in [([401.0, -140.0], [4, 5]), ([350.0, -120.0], [3, 5])] {
            let nodes = (1..=6).map(|k: u32| {
                let links = to
                    .iter()
                    .filter(|_| k == 1)
                    .map(|to| json!({"to": to, "content": text, "size": 16.0}));
                let at = across.get(k as usize - 1).map_or(off, |x| [*x, 0.0]);
                let parent = (k > 1).then(|| if k < 6 { k - 1 } else { 1 });
                let links: Vec<_> = links.collect();
                let own = json!({"sections": [], "position": at, "min_size": [140.0, 52.0], "links": links});
                node(k, parent, own)
            });
            let mut p = Projected::new(load_map(json!({ "nodes": nodes.collect::<Vec<_>>() })));
            let mut was: Option<(Vec<Vec<Vec2>>, _)> = None;
            for half in -50..=50 {
                let at = Vec2::new(across[1], 0.5 * half as f32);
                let op = DocMutation::Node(NodeOp::SetPosition(at));
                let step = vec![ident(&p.doc, 2)];
                p.apply(request(single(DocKind::Node, op), step, "a step"))
                    .unwrap();
                let ways: Vec<_> = links(&p).iter().map(|line| evenly(&way(&line.path))).collect();
                let halves: Vec<bool> = ways.iter().map(|way| side(way)).collect();
                let here = (ways, (halves, order(&p, &[2, 6])));
                let Some(then) = was.replace(here.clone()).filter(|then| then.1 == here.1) else {
                    continue;
                };
                for (link, (was, now)) in then.0.iter().zip(&here.0).enumerate() {
                    let by = moved(was, now);
                    assert!(by <= 6.0, "{off:?}, {to:?}, {text:?} at {half}: {link} by {by}");
                }
            }
        }
    }
}
