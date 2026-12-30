// SPDX-License-Identifier: MPL-2.0

//! The wheel's geometry, drawing against hit test: what is pressed is
//! what is drawn there.

use baumhard::flow::Rect;
use baumhard::font::fonts::{AppFont, FontSystemLease};
use glam::Vec2;

use super::super::look::{Mark, MARKS};
use super::super::wheel::{
    mark_hue, place, ring_sat, slot_hue, PickerHit, Wheel, Zone, DOTS, HEX_HALF_EM, RINGS, SLOTS,
};
use super::{shown, wheels, GROUNDS, WINDOWS};
use crate::application::renderer::hush;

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

/// However large the wheel is asked to be, wherever it stands and
/// whatever it shows, every mark of it is on the window, swollen or not:
/// the ink of a letter is at most 1.6 of its look's size
/// (`test_every_marks_ink_lies_where_its_look_has_it`), of the others 1.
///
/// Control: the largest size left at `size_scale` alone.
#[test]
fn test_the_whole_figure_is_on_the_window_at_any_size() {
    for surface in WINDOWS.map(Vec2::from) {
        for scale in [0.4, 1.0, 1.19, 2.0] {
            for target in [None, Some(Rect::new(surface * 0.55, surface * 0.1))] {
                let wheel = Wheel::beside(surface, target, scale);
                for choice in 0..SLOTS {
                    let mut shown = shown((slot_hue(choice), 1.0, choice as f32 / 23.0), GROUNDS[0]);
                    shown.wheel = wheel;
                    for mark in (0..MARKS).map(Mark::at) {
                        let look = shown.look(mark);
                        let half = look.size * if matches!(mark, Mark::Letter(_)) { 0.8 } else { 0.5 };
                        let (low, high) = (look.center - half, look.center + half);
                        assert!(
                            low.cmpge(Vec2::ZERO).all() && high.cmple(surface).all(),
                            "{surface} at {scale}: {mark:?} from {low} to {high}"
                        );
                    }
                }
            }
        }
    }
    let grown = Wheel::fit(Vec2::new(1280.0, 800.0), None, 2.0);
    assert!(
        (grown.disc() * 2.0 - 800.0).abs() < 0.01,
        "as large as there is room"
    );
    assert!(
        Wheel::fit(Vec2::splat(1000.0), None, grown.size_scale).disc() > grown.disc(),
        "the size it is drawn at grows with the window"
    );
}

/// The share of `target` that a wheel at `at` hides or dims, over a grid
/// of it: all of what is under the disc, less of what is under the fade,
/// nothing beyond.
fn hidden(at: Vec2, disc: f32, target: Rect) -> f32 {
    let fade = disc * hush::EDGE;
    let mut hidden = 0.0;
    for x in 0..16 {
        for y in 0..16 {
            let point = target.origin + target.size * (Vec2::new(x as f32, y as f32) + 0.5) / 16.0;
            hidden += 1.0 - ((point.distance(at) - disc) / fade).clamp(0.0, 1.0);
        }
    }
    hidden / 256.0
}

/// **The wheel opens beside what it colors** (ruling B67.3, #434), held to
/// a search of every place on a grid: in the middle when the target is
/// clear of it there; otherwise where all of the target shows, no further
/// from the middle than any place found that does; otherwise where no
/// place found shows more. Always wholly on the window.
///
/// Controls: the disc alone kept clear and not the fade; the furthest
/// clear place taken for the nearest; the middle where no place is clear.
#[test]
fn test_the_wheel_opens_beside_its_target() {
    let mut met = [0; 3];
    for surface in WINDOWS.map(Vec2::from) {
        let middle = surface * 0.5;
        assert_eq!(place(surface, 100.0, None), middle, "with no target");
        for scale in [0.4, 1.0, 2.0] {
            let disc = Wheel::fit(surface, None, scale).disc();
            let reach = disc * (1.0 + hush::EDGE);
            for (x, y, width, height) in targets() {
                let target = Rect::new(
                    surface * Vec2::new(x, y),
                    surface * Vec2::new(width.min(1.0 - x), height.min(1.0 - y)),
                );
                let at = place(surface, disc, Some(target));
                let what = format!("{surface}, disc {disc}, {target:?}: {at}");
                assert!(
                    at.cmpge(Vec2::splat(disc - 0.01)).all()
                        && at.cmple(surface - Vec2::splat(disc - 0.01)).all(),
                    "{what}: on the window"
                );
                let away = |at: Vec2| at.clamp(target.origin, target.max()).distance(at);
                if away(middle) >= reach {
                    met[0] += 1;
                    assert_eq!(at, middle, "{what}: it is clear in the middle");
                    continue;
                }
                let grid: Vec<Vec2> = (0..=40)
                    .flat_map(|x| (0..=40).map(move |y| Vec2::new(x as f32, y as f32) / 40.0))
                    .map(|part| disc + (surface - 2.0 * disc) * part)
                    .collect();
                let nearest = grid
                    .iter()
                    .filter(|&&found| away(found) >= reach)
                    .map(|found| found.distance(middle))
                    .min_by(f32::total_cmp);
                if let Some(nearest) = nearest {
                    met[1] += 1;
                    assert!(away(at) >= reach - 0.02, "{what}: all of it shows");
                    assert!(at.distance(middle) <= nearest + 0.02, "{what}: at {nearest}");
                } else if away(at) < reach - 0.02 {
                    met[2] += 1;
                    let least = grid
                        .iter()
                        .step_by(4)
                        .map(|&found| hidden(found, disc, target))
                        .fold(f32::MAX, f32::min);
                    let here = hidden(at, disc, target);
                    assert!(here <= least + 0.005, "{what}: hides {here}, not {least}");
                }
            }
        }
    }
    assert!(met.iter().all(|&met| met > 40), "every case was met: {met:?}");
}

/// Boxes all over a window, small and large, wide and tall, as shares of
/// it: the origin, then the size.
fn targets() -> Vec<(f32, f32, f32, f32)> {
    let mut targets = Vec::new();
    for x in [0.0, 0.13, 0.3, 0.45, 0.52, 0.71, 0.9] {
        for y in [0.0, 0.2, 0.47, 0.66, 0.93] {
            for (width, height) in [(0.02, 0.03), (0.1, 0.06), (0.4, 0.05), (0.06, 0.5), (1.0, 1.0)] {
                targets.push((x, y, width, height));
            }
        }
    }
    targets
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
