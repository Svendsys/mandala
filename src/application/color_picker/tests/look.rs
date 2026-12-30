// SPDX-License-Identifier: MPL-2.0

//! How the wheel is drawn: what a change of the choice redraws, and what
//! can be told apart on every ground.

use baumhard::document::values::Rgba;

use super::super::look::{Mark, Shown, MARKS};
use super::super::wheel::{DOTS, RINGS, SLOTS};
use super::{shown, GROUNDS};

/// The relative luminance of `color` drawn over `ground`.
fn luminance(color: Rgba, ground: [u8; 3]) -> f32 {
    let Rgba([r, g, b, alpha]) = color;
    let alpha = f32::from(alpha) / 255.0;
    let over = |channel: u8, ground: u8| {
        let mixed = (f32::from(channel) * alpha + f32::from(ground) * (1.0 - alpha)) / 255.0;
        if mixed <= 0.04045 {
            mixed / 12.92
        } else {
            ((mixed + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * over(r, ground[0]) + 0.7152 * over(g, ground[1]) + 0.0722 * over(b, ground[2])
}

/// The contrast of `color` against `ground`.
fn contrast(color: Rgba, ground: [u8; 3]) -> f32 {
    let (a, b) = (
        luminance(color, ground),
        luminance(Rgba::opaque(ground[0], ground[1], ground[2]), ground),
    );
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The marks `now` names against `was`.
fn moved(now: &Shown, was: &Shown) -> Vec<usize> {
    let mut moved = Vec::new();
    now.moved(was, |mark| moved.push(mark));
    moved
}

/// Choices round the wheel, near its seams, its middle and its edge.
fn choices() -> Vec<(f32, f32, f32)> {
    let mut choices = vec![
        (0.0, 0.0, 0.0),
        (0.0, 0.0, 1.0),
        (359.9, 1.0, 1.0),
        (0.1, 1.0, 1.0),
    ];
    for step in 0..24 {
        let part = ((step * 7) % 24) as f32 / 23.0;
        choices.push((step as f32 * 14.7, part, 1.0 - part * 0.9));
        choices.push((step as f32 * 14.7 + 3.0, part, 1.0 - part * 0.9));
        choices.push((step as f32 * 14.7 + 3.0, part, part));
    }
    choices
}

/// A mark that is not named as moved is drawn as it was: over every pair of
/// choices, and over a change of the heart, the ground and the wheel.
#[test]
fn test_every_mark_that_changes_is_named() {
    let choices = choices();
    let mut pairs = Vec::new();
    for was in &choices {
        for now in &choices {
            pairs.push((shown(*was, GROUNDS[0]), shown(*now, GROUNDS[0])));
        }
    }
    let plain = shown((30.0, 0.8, 0.7), GROUNDS[0]);
    let mut on_heart = plain;
    on_heart.on_heart = true;
    let mut aside = plain;
    aside.wheel.center.x += 5.0;
    pairs.extend([
        (plain, on_heart),
        (plain, aside),
        (plain, shown(plain.hsv, GROUNDS[1])),
    ]);
    for (was, now) in &pairs {
        let mut named = [false; MARKS];
        moved(now, was).into_iter().for_each(|mark| named[mark] = true);
        for (index, named) in named.iter().enumerate() {
            let mark = Mark::at(index);
            assert!(
                *named || was.look(mark) == now.look(mark),
                "{mark:?} from {:?} to {:?}",
                was.hsv,
                now.hsv
            );
        }
    }
}

/// A hover over the rosette names the marks near the pointer, the trail and
/// the heart, and no more: never the wheel.
#[test]
fn test_a_hover_names_few_marks() {
    let was = shown((100.0, 0.5, 0.8), GROUNDS[0]);
    assert!(moved(&was, &was).is_empty());
    for (hue, sat) in [(101.0, 0.5), (104.0, 0.55), (94.0, 0.46)] {
        let now = shown((hue, sat, 0.8), GROUNDS[0]);
        let marks = moved(&now, &was);
        let of_the_rings = marks
            .iter()
            .filter(|mark| matches!(Mark::at(**mark), Mark::Letter(_) | Mark::Rosette { .. }))
            .count();
        assert!(
            of_the_rings > 0 && of_the_rings <= 24,
            "{of_the_rings} of the rings' marks"
        );
        assert!(marks.len() <= 60, "{} of {MARKS} marks", marks.len());
    }
}

/// The mark at the choice is the largest of its kind, and moves over to the
/// next one smoothly: no size jumps between two near choices.
#[test]
fn test_the_choice_swells_and_moves_smoothly() {
    let ring = 5;
    let sat = ring as f32 / (RINGS - 1) as f32;
    let at = shown((60.0, sat, 1.0), GROUNDS[0]);
    let largest = |marks: &mut dyn Iterator<Item = Mark>| {
        marks
            .max_by(|a, b| at.look(*a).size.total_cmp(&at.look(*b).size))
            .expect("there are marks")
    };
    assert_eq!(
        largest(&mut (0..SLOTS).map(|slot| Mark::Rosette { ring, slot })),
        Mark::Rosette { ring, slot: 4 }
    );
    assert_eq!(largest(&mut (0..SLOTS).map(Mark::Letter)), Mark::Letter(4));
    assert_eq!(largest(&mut (0..DOTS).map(Mark::Dot)), Mark::Dot(0));
    let mut was = at;
    for step in 1..=360 {
        let now = shown((60.0 + step as f32, sat, 1.0), GROUNDS[0]);
        for index in 0..MARKS {
            let (a, b) = (was.look(Mark::at(index)), now.look(Mark::at(index)));
            assert!((a.size - b.size).abs() < 2.0, "{:?} at {step}", Mark::at(index));
        }
        was = now;
    }
}

/// Black, white, gray and the pure hues leave every mark to be told from
/// the ground, dark, light or between: a very dark choice does not put the
/// wheel out.
#[test]
fn test_every_mark_stands_out_from_the_ground() {
    let choices = [
        (0.0, 0.0, 0.0),
        (0.0, 0.0, 0.5),
        (0.0, 0.0, 1.0),
        (240.0, 1.0, 0.0),
        (240.0, 1.0, 1.0),
        (60.0, 1.0, 1.0),
    ];
    for ground in GROUNDS {
        for hsv in choices {
            let shown = shown(hsv, ground);
            for index in 0..MARKS {
                let mark = Mark::at(index);
                let least = match mark {
                    Mark::Letter(_) => 2.2,
                    Mark::Rosette { .. } => 1.5,
                    Mark::Dot(_) => 1.4,
                    Mark::Sun => 1.8,
                    Mark::Rim(_) | Mark::Heart => continue,
                };
                let is = contrast(shown.look(mark).color, ground);
                assert!(is >= least, "{mark:?} for {hsv:?} on {ground:?}: {is}");
            }
            let hex = contrast(shown.hex_color(), ground);
            assert!(hex >= 4.4, "the hex value for {hsv:?} on {ground:?}: {hex}");
        }
    }
}

/// The heart is the color itself; where that is the ground's own color its
/// rim shows it, and where it stands out there is no rim.
#[test]
fn test_the_heart_is_the_color_and_is_rimmed_where_it_would_be_lost() {
    for ground in GROUNDS {
        let [r, g, b] = ground;
        let part = |channel: u8| f32::from(channel) / 255.0;
        let (h, s, v) = baumhard::util::color::rgb_to_hsv(part(r), part(g), part(b));
        let lost = shown((h, s, v), ground);
        assert_eq!(lost.look(Mark::Heart).color, Rgba::opaque(r, g, b));
        assert_eq!(lost.look(Mark::Rim(0)).color.0[3], 255);
        assert!(contrast(lost.look(Mark::Rim(0)).color, ground) >= 4.4);
    }
    assert_eq!(
        shown((60.0, 1.0, 1.0), GROUNDS[0]).look(Mark::Rim(0)).color.0[3],
        0
    );
}
