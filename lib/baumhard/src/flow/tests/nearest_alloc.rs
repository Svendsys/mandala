// SPDX-License-Identifier: MPL-2.0

//! What `tests/nearest_alloc.rs` counts the allocations of (#394, review
//! of #398): `ArcPath::nearest` over each kind of piece a path is made
//! of. The path type is the crate's own, so the walk is written here and
//! measured there, in the binary whose allocator counts.

use glam::Vec2;

use crate::document::values::{Direction, Edge, Percent, Shape, StartPoint};
use crate::flow::path::ArcPath;
use crate::flow::{outline, Curve, Outline, Rect};

/// Paths of each kind of piece, and points about them.
pub struct NearestFixture {
    paths: Vec<ArcPath>,
    points: Vec<Vec2>,
}

/// A box with rounded corners — sides and arcs —, an ellipse — tables
/// about a center — and an open cubic — a table of its own. Allocates.
pub fn nearest_fixture() -> NearestFixture {
    let start = StartPoint {
        edge: Edge::Top,
        at: 0.0,
    };
    let rect = Rect::new(Vec2::ZERO, Vec2::new(90.0, 40.0));
    let rounded = outline(
        rect,
        Shape::Rectangle {
            radius: Percent::new(60),
        },
    );
    let mut paths: Vec<ArcPath> = [rounded, Outline::Ellipse { rect }]
        .iter()
        .map(|o| ArcPath::closed(o, start, Direction::Clockwise, 1.0))
        .collect();
    let cubic = Curve::Cubic(
        Vec2::ZERO,
        Vec2::new(60.0, -40.0),
        Vec2::new(-20.0, 70.0),
        Vec2::new(90.0, 40.0),
    );
    paths.push(ArcPath::open(&[cubic], 1.0));
    let points = (0..24)
        .map(|k| Vec2::new(45.0, 20.0) + Vec2::from_angle(k as f32 * 0.27) * (4.0 * k as f32))
        .collect();
    NearestFixture { paths, points }
}

/// The nearest place of every point of `fixture` on every path of it,
/// summed. O(the points × the paths' samples).
pub fn every_nearest(fixture: &NearestFixture) -> f32 {
    fixture
        .paths
        .iter()
        .flat_map(|path| fixture.points.iter().map(|&p| path.nearest(p)))
        .sum()
}
