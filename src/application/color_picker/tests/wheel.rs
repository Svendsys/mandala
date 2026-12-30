// SPDX-License-Identifier: MPL-2.0

//! The wheel's geometry, drawing against hit test: what is pressed is
//! what is drawn there.

use baumhard::font::fonts::{AppFont, FontSystemLease};
use glam::Vec2;

use super::super::wheel::{
    mark_hue, ring_sat, slot_hue, PickerHit, Wheel, Zone, DOTS, HEX_HALF_EM, RINGS, SLOTS,
};
use super::wheels;

/// The degrees between two hues.
fn apart(a: f32, b: f32) -> f32 {
    let apart = (a - b).abs().rem_euclid(360.0);
    apart.min(360.0 - apart)
}

/// The middle of every mark is in its own zone and picks its own value,
/// whatever the wheel's size, and leaves the other channels alone.
#[test]
fn test_a_press_on_a_mark_picks_that_marks_value() {
    let was = (200.0, 0.3, 0.6);
    for wheel in wheels() {
        for slot in 0..SLOTS {
            for ring in 0..RINGS {
                let at = wheel.mark(ring, slot);
                assert_eq!(
                    wheel.hit(at),
                    PickerHit::Value(Zone::Rosette),
                    "{wheel:?} {ring} {slot}"
                );
                let (hue, sat, val) = wheel.pick(Zone::Rosette, at, was);
                assert!(apart(hue, mark_hue(ring, slot)) < 0.05, "{hue} at {ring} {slot}");
                assert!((sat - ring_sat(ring)).abs() < 1e-3, "{sat} at ring {ring}");
                assert_eq!(val, was.2);
            }
            let at = wheel.letter(slot, 0.0);
            assert_eq!(wheel.hit(at), PickerHit::Value(Zone::Letters), "{wheel:?} {slot}");
            let (hue, sat, val) = wheel.pick(Zone::Letters, at, was);
            assert!(apart(hue, slot_hue(slot)) < 0.05, "{hue} at letter {slot}");
            assert_eq!((sat, val), (was.1, was.2));
        }
        for dot in 0..DOTS {
            let at = wheel.dot(dot);
            assert_eq!(wheel.hit(at), PickerHit::Value(Zone::Trail), "{wheel:?} {dot}");
            let (hue, sat, val) = wheel.pick(Zone::Trail, at, was);
            let bright = 1.0 - dot as f32 / (DOTS - 1) as f32;
            assert!((val - bright).abs() < 1e-3, "{val} at dot {dot}");
            assert_eq!((hue, sat), (was.0, was.1));
        }
        assert_eq!(wheel.hit(wheel.sun()), PickerHit::Value(Zone::Trail));
        assert_eq!(
            wheel.pick(Zone::Trail, wheel.sun(), was).2,
            1.0,
            "the sun is full light"
        );
    }
}

/// The marks do not limit what the rosette picks: any hue and saturation
/// has a place on it, and that place picks them.
#[test]
fn test_the_rosette_picks_every_hue_and_saturation() {
    for wheel in wheels() {
        for step in 0..200 {
            let hue = step as f32 * 1.79;
            let sat = 0.01 + 0.98 * ((step * 37) % 200) as f32 / 200.0;
            let at = wheel.rosette_point(hue, sat);
            assert_eq!(
                wheel.hit(at),
                PickerHit::Value(Zone::Rosette),
                "{wheel:?} {hue} {sat}"
            );
            let picked = wheel.pick(Zone::Rosette, at, (0.0, 0.0, 0.5));
            assert!(
                apart(picked.0, hue) < 0.05 && (picked.1 - sat).abs() < 2e-3,
                "{picked:?}"
            );
        }
    }
}

/// A slide that leaves its zone picks the nearest value the zone has.
#[test]
fn test_a_slide_past_its_zone_stays_at_the_zones_edge() {
    let wheel = Wheel::fit(Vec2::new(1280.0, 800.0), None, 1.0);
    let was = (10.0, 0.5, 0.5);
    let far = wheel.center + Vec2::new(5000.0, 0.0);
    assert_eq!(wheel.pick(Zone::Rosette, far, was), (90.0, 1.0, 0.5));
    let (_, sat, _) = wheel.pick(Zone::Rosette, wheel.center, was);
    assert_eq!(sat, 0.0);
    // Above the trail's two ends, right and left.
    let up_right = wheel.center + Vec2::new(300.0, -200.0);
    let up_left = wheel.center + Vec2::new(-300.0, -200.0);
    assert_eq!(wheel.pick(Zone::Trail, up_right, was).2, 0.0);
    assert_eq!(wheel.pick(Zone::Trail, up_left, was).2, 1.0);
}

/// A gray has no hue to keep the saturation of: a letter gives it both.
#[test]
fn test_a_letter_picked_from_a_gray_is_picked_full() {
    let wheel = Wheel::fit(Vec2::new(1280.0, 800.0), None, 1.0);
    let (hue, sat, val) = wheel.pick(Zone::Letters, wheel.letter(8, 0.0), (0.0, 0.0, 0.7));
    assert!(apart(hue, 120.0) < 0.05);
    assert_eq!((sat, val), (1.0, 0.7));
}

/// The heart and the hex value commit, the bare ground over the letters
/// takes hold of the wheel, and what is off the disc is not the wheel's.
#[test]
fn test_the_rest_of_the_disc() {
    for wheel in wheels() {
        assert_eq!(wheel.hit(wheel.heart()), PickerHit::Commit);
        assert_eq!(wheel.hit(wheel.hex_center()), PickerHit::Commit);
        let trail = wheel.dot(0).distance(wheel.center);
        let top = wheel.center - Vec2::new(0.0, trail);
        assert_eq!(wheel.hit(top), PickerHit::DragAnchor);
        let off = wheel.center + Vec2::new(wheel.disc() * 1.01, 0.0);
        assert_eq!(wheel.hit(off), PickerHit::Outside);
        assert_eq!(wheel.hit(Vec2::NAN), PickerHit::Outside);
    }
}

/// The disc stands on the window at its plain size, and on a small one the
/// hex value stays readable and inside the innermost ring.
#[test]
fn test_the_wheel_fits_its_window() {
    for (width, height) in [(300.0, 220.0), (480.0, 360.0), (1280.0, 800.0), (3840.0, 2160.0)] {
        let wheel = Wheel::fit(Vec2::new(width, height), None, 1.0);
        assert_eq!(wheel.center, Vec2::new(width, height) * 0.5);
        assert!(wheel.disc() * 2.0 <= f32::min(width, height));
    }
    let wheel = Wheel::fit(Vec2::new(480.0, 360.0), None, 1.0);
    assert!(wheel.hex_px >= 10.0, "{}", wheel.hex_px);
    let mut fonts = FontSystemLease::new("color wheel hex test");
    let widest = "0123456789abcdef"
        .chars()
        .map(|digit| digit_advance(digit, &mut fonts))
        .fold(0.0, f32::max);
    let half = (6.0 * widest + digit_advance('#', &mut fonts)) * 0.5;
    assert!(
        half <= HEX_HALF_EM,
        "{half} em of a line {HEX_HALF_EM} was kept for"
    );
    for wheel in wheels() {
        let corner = wheel.hex_center() + Vec2::new(half, 0.35) * wheel.hex_px;
        assert!(
            corner.distance(wheel.center) < wheel.ring_radius(0.0),
            "{wheel:?}"
        );
    }
}

/// The advance of `c` in the hex value's face, in ems.
fn digit_advance(c: char, fonts: &mut FontSystemLease) -> f32 {
    crate::application::renderer::measure_max_glyph_advance(
        fonts.fonts(),
        Some(AppFont::InterVariable),
        &[c.to_string().as_str()],
        100.0,
    ) / 100.0
}
