// SPDX-License-Identifier: MPL-2.0

//! The inverse a label drag writes from (V1-C7, #248):
//! `geometry::label_at` undoes `geometry::label_center`, so a label the
//! projection then places sits under the pointer. Also `geometry::knots`,
//! the points `geometry::path_through` passes through, which
//! `Projector::through_points` reads.

use glam::Vec2;

use crate::flow::Curve;
use crate::projection::geometry::{knots, label_at, label_center, path_through, Sides};

/// A gentle S between two facing sides, and a two-curve chain with a
/// bend: the shapes a connector draws.
fn paths() -> Vec<Vec<Curve>> {
    vec![
        vec![Curve::Cubic(
            Vec2::new(0.0, 0.0),
            Vec2::new(80.0, 0.0),
            Vec2::new(120.0, 90.0),
            Vec2::new(200.0, 90.0),
        )],
        vec![
            Curve::Quadratic(Vec2::new(0.0, 0.0), Vec2::new(60.0, -30.0), Vec2::new(120.0, 0.0)),
            Curve::Line(Vec2::new(120.0, 0.0), Vec2::new(120.0, 140.0)),
        ],
    ]
}

/// **A label placed at `(t, offset)` reads back as `(t, offset)`.** For
/// every place on each path — offsets either side of it and on it — the
/// point the projection centers the label at, handed to the inverse,
/// gives the place again: so a drag that stages what the inverse reads
/// off the pointer puts the label's center under the pointer.
///
/// Control: the point moved by the curve's right normal instead reads a
/// different offset (the sign is the inverse's, not a coincidence).
#[test]
fn test_label_at_reads_back_the_place_label_center_puts_a_label() {
    for path in paths() {
        for t in [0.1_f32, 0.35, 0.5, 0.8] {
            for offset in [-9.0_f32, 0.0, 6.5] {
                let point = label_center(&path, t, offset);
                let (t2, offset2) = label_at(&path, point);
                assert!((t2 - t).abs() < 0.01, "t {t} read back as {t2} on {path:?}");
                assert!(
                    (offset2 - offset).abs() < 0.5,
                    "offset {offset} at t {t} read back as {offset2}"
                );
            }
        }
        let on = label_center(&path, 0.5, 0.0);
        let left = label_center(&path, 0.5, 8.0);
        let right = on - (left - on);
        let (_, read) = label_at(&path, right);
        assert!(
            (read + 8.0).abs() < 0.5,
            "the right side reads a negative offset, got {read}"
        );
    }
}

/// A path of no length reads the place the projection reads a `t` that
/// is not a number as: the middle, on the path.
#[test]
fn test_label_at_on_an_empty_path_is_the_middle() {
    assert_eq!(label_at(&[], Vec2::new(4.0, 5.0)), (0.5, 0.0));
    // Control: a real path reads somewhere else for the same point.
    assert_ne!(label_at(&paths()[0], Vec2::new(4.0, 5.0)), (0.5, 0.0));
}

/// **`knots` is where `path_through` passes**: its two ends, and each
/// control point's point — the end of the chain's body curve before it,
/// whatever leads the chain has — for chains with leads, with none and
/// with several control points.
///
/// Control: the control point's offset itself (not added to its place on
/// the chord) is no point of the chain.
#[test]
fn test_knots_are_the_points_path_through_passes() {
    let (start, end) = (Vec2::new(0.0, 0.0), Vec2::new(300.0, 60.0));
    for (via, lead) in [
        (vec![], 0.0_f32),
        (vec![Vec2::new(0.0, -40.0)], 12.0),
        (vec![Vec2::new(10.0, 30.0), Vec2::new(-20.0, -50.0)], 0.0),
        (
            vec![Vec2::new(5.0, 5.0), Vec2::new(0.0, 80.0), Vec2::new(-5.0, 0.0)],
            20.0,
        ),
    ] {
        let curves = path_through(
            (start, Vec2::new(1.0, 0.0), lead),
            (end, Vec2::new(-1.0, 0.0), lead),
            &via,
            1.0,
            Sides::Alike,
        );
        let points = knots(start, end, &via);
        assert_eq!(points.len(), via.len() + 2);
        assert_eq!(points[0], curves[0].point(0.0));
        assert_eq!(
            *points.last().expect("an end"),
            curves.last().expect("a curve").point(1.0)
        );
        let ends: Vec<Vec2> = curves.iter().map(|c| c.point(1.0)).collect();
        for (k, point) in points[1..=via.len()].iter().enumerate() {
            assert!(
                ends.iter().any(|e| e.distance(*point) < 1e-3),
                "knot {k} {point} is no curve's end in {curves:?}"
            );
            if via[k].length() > 1.0 {
                assert!(
                    !ends.iter().any(|e| e.distance(via[k]) < 1e-3),
                    "control: the bare offset {} is no point of the chain",
                    via[k]
                );
            }
        }
    }
}
