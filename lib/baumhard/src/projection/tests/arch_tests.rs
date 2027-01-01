// SPDX-License-Identifier: MPL-2.0

//! Lines that arch past the nodes in their way (V1-B74.11 on #453): a line
//! that skips a step of a row stays in view, on one half, and the lines to the
//! steps between stay level.

use glam::Vec2;
use serde_json::json;

use crate::document::element::DocKind;
use crate::document::mutation::ops::{DocMutation, NodeOp};
use crate::document::tests::writer_support::{request, single};
use crate::projection::state::LineState;
use crate::projection::tests::fade_tests::evenly;
use crate::projection::tests::maps::{ident, kid, kids, load_map, node};
use crate::projection::tests::side_by_side_tests::state;
use crate::projection::tests::support::Projected;
use crate::projection::tests::toward_tests::{beside, changes, way};
use crate::projection::tests::weave_tests::crosses;

/// How high a link is.
const LINE: f32 = 16.0;

/// How large each step is.
const STEP: Vec2 = Vec2::new(130.0, 46.0);

/// Six steps, nodes 1 to 6, each the child of the one before and `apart` from
/// it, and a link from the first to each of `to`.
fn steps(apart: Vec2, to: &[u32]) -> Projected {
    row([0, 1, 2, 3, 4, 5].map(|k| apart * k as f32), to)
}

/// The same with each step where `places` has it.
fn row(places: [Vec2; 6], to: &[u32]) -> Projected {
    let steps = (0..6).map(|k| {
        let at = places[k as usize];
        let links = match k {
            0 => to
                .iter()
                .map(|to| json!({"to": to, "content": "\u{2726} \u{b7} ", "size": 16.0}))
                .collect(),
            _ => Vec::new(),
        };
        let own = json!({
            "sections": [], "position": [at.x, at.y], "min_size": [STEP.x, STEP.y], "links": links,
        });
        node(k + 1, (k > 0).then_some(k), own)
    });
    Projected::new(load_map(json!({ "nodes": steps.collect::<Vec<_>>() })))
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

/// So they do where the steps stand unevenly, each up to five units off the
/// row and 210 to 300 from the one before.
///
/// Control: a further link that arches no further than a nearer one
/// ([`nested`](crate::projection::geometry::nested)).
#[test]
fn test_projection_links_past_steps_of_an_uneven_row_nest() {
    for uneven in 0..40 {
        let mut x = 0;
        let places = [0, 1, 2, 3, 4, 5].map(|k| {
            let at = Vec2::new(x as f32, ((uneven * 7 + k * k * 5) % 11 - 5) as f32);
            x += 210 + (uneven * 37 + k * 53) % 91;
            at
        });
        let p = row(places, &[3, 4, 6]);
        let ways: Vec<_> = links(&p).iter().map(|line| way(&line.path)).collect();
        for (a, b) in [(0, 1), (0, 2), (1, 2)] {
            let meet = crosses(&ways[a][4..], &ways[b][4..]);
            assert!(meet.is_empty(), "{places:?}, {a} and {b}: {meet:?}");
        }
    }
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
