// SPDX-License-Identifier: MPL-2.0

//! The color wheel's tests that need no renderer.

mod clipboard;
mod look;
mod marks;
mod wheel;

use glam::Vec2;

use super::look::Shown;
use super::wheel::Wheel;

/// Windows from a small one to a large, wide and tall.
const WINDOWS: [(f32, f32); 5] = [
    (300.0, 220.0),
    (480.0, 360.0),
    (1280.0, 800.0),
    (900.0, 1600.0),
    (3840.0, 2160.0),
];

/// Each of [`WINDOWS`] with the smallest, the plain and the largest wheel
/// on it.
fn wheels() -> Vec<Wheel> {
    let mut wheels = Vec::new();
    for surface in WINDOWS {
        for scale in [0.4, 1.0, 2.0] {
            wheels.push(Wheel::fit(Vec2::from(surface), None, scale));
        }
    }
    wheels
}

/// A wheel on a common window, showing `hsv` over `ground`.
fn shown(hsv: (f32, f32, f32), ground: [u8; 3]) -> Shown {
    Shown {
        wheel: Wheel::fit(Vec2::new(1280.0, 800.0), None, 1.0),
        hsv,
        on_heart: false,
        ground,
    }
}

/// A dark ground, a light one, and one between.
const GROUNDS: [[u8; 3]; 3] = [[20, 20, 24], [245, 243, 236], [120, 120, 120]];
