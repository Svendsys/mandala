// SPDX-License-Identifier: MPL-2.0

//! The wheel's one geometry: where each hue, saturation and brightness
//! lies on the window, and what a place on the window is — read by the
//! drawing ([`super::look`]) and by the hit test alike, so a press picks
//! the color drawn under it.
//!
//! Four parts, outside in: the **trail** of brightness round the foot,
//! the ring of 24 **letters**, one to a hue, the **rosette** of 8 rings
//! whose angle is the hue and whose distance from the center is the
//! saturation, and the **heart**, which shows and commits the color.
//! They share one center, and hue 0 is at the top of each, the hues
//! running clockwise.
//!
//! Lengths are set in units of the wheel's own (its disc is
//! [`DISC`] of them across the radius) and kept in window pixels.

use glam::Vec2;

/// Marks to a ring of the rosette, and letters to theirs: one each 15°
/// of hue.
pub const SLOTS: usize = 24;
/// Degrees of hue from one mark of a ring to the next.
pub const SLOT_DEG: f32 = 360.0 / SLOTS as f32;
/// The rosette's rings, from gray to full saturation.
pub const RINGS: usize = 8;
/// The trail's dots, the sun beside them not counted.
pub const DOTS: usize = 25;

/// The disc's radius, in units: what is outside it is not the wheel's.
const DISC: f32 = 490.0;
/// The trail's radius.
const TRAIL: f32 = 458.0;
/// The ring of letters' radius.
const LETTERS: f32 = 374.0;
/// The outermost ring's radius, where the saturation is full.
const FULL: f32 = 293.0;
/// The innermost ring's radius, where it is none, on a wheel large enough
/// for the hex value to have its place inside at [`HEX`].
const GRAY: f32 = 79.5;
/// The heart's size.
const HEART: f32 = 72.0;
/// The hex value's font size.
const HEX: f32 = 16.0;
/// The hex value's font size is never below this many pixels while it
/// is at most [`HEX_MOST`] units: what it can be read at.
const HEX_MIN_PX: f32 = 10.5;
/// The most units the hex value's font takes on the smallest wheels.
const HEX_MOST: f32 = 36.0;
/// Half the hex value's widest line, in ems of its font.
pub(super) const HEX_HALF_EM: f32 = 2.3;
/// Where the rosette ends and the letters begin.
const ROSETTE_END: f32 = 325.0;
/// Where the letters end and the trail begins.
const LETTERS_END: f32 = 418.0;

/// The angle of full brightness, the trail's first dot, clockwise from the
/// top; the sun stands [`SUN_DEG`] before it.
const TRAIL_BRIGHT: f32 = 258.0;
/// The angle of none, its last.
const TRAIL_DARK: f32 = 102.0;
/// The sun's place, in degrees past the first dot.
const SUN_DEG: f32 = 10.0;
/// How far the trail is pressed past its two ends, in degrees.
const TRAIL_SLACK: f32 = 8.0;

/// The share of the window's shorter side the disc takes at
/// `size_scale` 1.
const WINDOW_SHARE: f32 = 0.84;
/// The disc's largest diameter at `size_scale` 1, in pixels.
const LARGEST_PX: f32 = 780.0;
/// The disc's smallest diameter at any `size_scale`, in pixels, on a
/// window that has the room.
const SMALLEST_PX: f32 = 300.0;

/// How small and how large a resize drag makes the wheel, against its size
/// when it opened.
pub const SIZE_SCALES: std::ops::RangeInclusive<f32> = 0.4..=2.0;

/// A part of the wheel that is pressed or slid over to pick a value.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Zone {
    /// The rings: the hue by the angle, the saturation by the distance.
    Rosette,
    /// The ring of letters: the hue.
    Letters,
    /// The dots round the foot, and the sun: the brightness.
    Trail,
}

/// What a place on the window is to an open wheel.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PickerHit {
    /// A value, which [`Wheel::pick`] reads.
    Value(Zone),
    /// The heart: a press commits the color shown.
    Commit,
    /// The disc's empty ground: a press moves the wheel, or resizes it.
    DragAnchor,
    /// Not on the wheel.
    Outside,
}

/// A wheel laid on the window. A pure value: two of the same fields draw
/// and hit alike.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Wheel {
    /// The center, in window pixels.
    pub center: Vec2,
    /// Pixels to a unit.
    pub unit: f32,
    /// The innermost ring's radius, in pixels.
    gray: f32,
    /// The hex value's font size, in pixels.
    pub hex_px: f32,
}

/// The point `radius` from `center` at `degrees` clockwise from the top.
fn polar(center: Vec2, radius: f32, degrees: f32) -> Vec2 {
    let (sin, cos) = degrees.to_radians().sin_cos();
    center + Vec2::new(sin, -cos) * radius
}

/// The degrees clockwise from the top of `from_center`, in `[0, 360)`.
fn degrees(from_center: Vec2) -> f32 {
    let degrees = from_center.x.atan2(-from_center.y).to_degrees().rem_euclid(360.0);
    // `rem_euclid` rounds the smallest negative angles up to 360 itself.
    if degrees >= 360.0 {
        0.0
    } else {
        degrees
    }
}

impl Wheel {
    /// The wheel on a window of `surface` pixels, about `center` or the
    /// window's own, at `size_scale` of its size there. O(1).
    ///
    /// The hex value is never smaller than it can be read at: on a small
    /// wheel it takes more of the middle, and the rings stand closer.
    pub fn fit(surface: Vec2, center: Option<Vec2>, size_scale: f32) -> Self {
        let short = surface.min_element().max(1.0);
        let diameter =
            ((short * WINDOW_SHARE).min(LARGEST_PX) * size_scale).max(SMALLEST_PX.min(short * WINDOW_SHARE));
        let unit = diameter / (2.0 * DISC);
        let hex_px = (HEX * unit).max(HEX_MIN_PX.min(HEX_MOST * unit));
        let mut wheel = Wheel {
            center: center.unwrap_or(surface * 0.5),
            unit,
            gray: 0.0,
            hex_px,
        };
        // The far corner of the hex value, with half a mark of the ring
        // round it.
        let below = wheel.hex_center().y - wheel.center.y + hex_px * 0.4;
        let corner = Vec2::new(HEX_HALF_EM * hex_px, below).length();
        wheel.gray = (corner + 12.0 * unit).max(GRAY * unit);
        wheel
    }

    /// The disc's radius, in pixels.
    pub fn disc(&self) -> f32 {
        DISC * self.unit
    }

    /// The heart's center.
    pub fn heart(&self) -> Vec2 {
        self.center - Vec2::new(0.0, 9.0 * self.unit)
    }

    /// The heart's height, in pixels.
    pub fn heart_side(&self) -> f32 {
        HEART * self.unit
    }

    /// The middle of the hex value's line, under the heart.
    pub fn hex_center(&self) -> Vec2 {
        let under = self.heart().y + self.heart_side() * 0.5;
        Vec2::new(self.center.x, under + 10.0 * self.unit + self.hex_px * 0.5)
    }

    /// The center of the letter of `slot`, `out` units outside its ring.
    pub fn letter(&self, slot: usize, out: f32) -> Vec2 {
        polar(self.center, (LETTERS + out) * self.unit, slot_hue(slot))
    }

    /// The center of the trail's dot `dot`.
    pub fn dot(&self, dot: usize) -> Vec2 {
        let along = dot as f32 / (DOTS - 1) as f32;
        let degrees = TRAIL_BRIGHT + (TRAIL_DARK - TRAIL_BRIGHT) * along;
        polar(self.center, TRAIL * self.unit, degrees)
    }

    /// The sun's center, at the trail's bright end.
    pub fn sun(&self) -> Vec2 {
        polar(self.center, TRAIL * self.unit, TRAIL_BRIGHT + SUN_DEG)
    }

    /// The radius of the rosette's ring of saturation `sat`, in pixels:
    /// each ring is larger than the one inside it by one factor.
    pub fn ring_radius(&self, sat: f32) -> f32 {
        self.gray * (FULL * self.unit / self.gray).powf(sat)
    }

    /// The center of the rosette's mark of `ring` and `slot`: where
    /// [`Self::pick`] reads its own hue and saturation.
    pub fn mark(&self, ring: usize, slot: usize) -> Vec2 {
        self.rosette_point(mark_hue(ring, slot), ring_sat(ring))
    }

    /// Where the rosette shows `hue` at saturation `sat`.
    pub fn rosette_point(&self, hue: f32, sat: f32) -> Vec2 {
        polar(self.center, self.ring_radius(sat), hue)
    }

    /// How much room a mark of `ring` has, in pixels: the distance to the
    /// next one of its ring, less on a wheel whose rings stand closer than
    /// a large one's.
    pub fn mark_room(&self, ring: usize) -> f32 {
        let between = (FULL * self.unit / self.gray).ln() / (FULL / GRAY).ln();
        self.ring_radius(ring_sat(ring)) * SLOT_DEG.to_radians() * between.min(1.0)
    }

    /// What is at `at` on the window. O(1).
    pub fn hit(&self, at: Vec2) -> PickerHit {
        let from_center = at - self.center;
        let radius = from_center.length();
        if radius.is_nan() || radius > self.disc() {
            return PickerHit::Outside;
        }
        if radius < self.gray * 0.86 {
            return PickerHit::Commit;
        }
        if radius < ROSETTE_END * self.unit {
            return PickerHit::Value(Zone::Rosette);
        }
        if radius < LETTERS_END * self.unit {
            return PickerHit::Value(Zone::Letters);
        }
        let on_trail = (TRAIL_DARK - TRAIL_SLACK)..=(TRAIL_BRIGHT + SUN_DEG + TRAIL_SLACK);
        if on_trail.contains(&degrees(from_center)) {
            PickerHit::Value(Zone::Trail)
        } else {
            PickerHit::DragAnchor
        }
    }

    /// The color `at` picks in `zone` from `hsv`: the zone's own channels
    /// as its place says, continuously, and the others as they were. `at`
    /// may be off the zone, as a slide's pointer is: it picks the nearest
    /// value the zone has. A hue picked from the letters for a gray is
    /// picked at full saturation, since at none it would not show. O(1).
    pub fn pick(&self, zone: Zone, at: Vec2, hsv: (f32, f32, f32)) -> (f32, f32, f32) {
        let (hue, sat, val) = hsv;
        let from_center = at - self.center;
        match zone {
            Zone::Rosette => {
                let out = (from_center.length() / self.gray).max(1.0).ln();
                let full = (FULL * self.unit / self.gray).ln();
                (degrees(from_center), (out / full).clamp(0.0, 1.0), val)
            }
            Zone::Letters => (degrees(from_center), if sat == 0.0 { 1.0 } else { sat }, val),
            Zone::Trail => {
                let along = (degrees(from_center) - TRAIL_DARK) / (TRAIL_BRIGHT - TRAIL_DARK);
                (hue, sat, along.clamp(0.0, 1.0))
            }
        }
    }
}

/// The hue of the letter of `slot`.
pub fn slot_hue(slot: usize) -> f32 {
    slot as f32 * SLOT_DEG
}

/// The hue of the rosette's mark of `ring` and `slot`: every other ring
/// stands half a step round.
pub fn mark_hue(ring: usize, slot: usize) -> f32 {
    let half = if ring.is_multiple_of(2) {
        SLOT_DEG * 0.5
    } else {
        0.0
    };
    slot_hue(slot) + half
}

/// The saturation of `ring`, none at the innermost and full at the
/// outermost.
pub fn ring_sat(ring: usize) -> f32 {
    ring as f32 / (RINGS - 1) as f32
}
