// SPDX-License-Identifier: MPL-2.0

//! How a wheel is drawn: for every mark of it, where its ink's middle
//! is, how large its ink is and its color ([`Shown::look`]) — a pure
//! function of the wheel, the color shown and the ground it is on.
//!
//! The marks near the choice swell toward it, by a curve that is exactly
//! nothing past its reach ([`swell`]). So when the choice moves, only the
//! marks within reach of where it was and of where it is can differ, and
//! [`Shown::moved`] names those without looking at the others.

use baumhard::document::values::Rgba;
use baumhard::util::color::hsv_to_rgb;
use glam::Vec2;

use super::wheel::{mark_hue, ring_sat, slot_hue, Wheel, DOTS, MARK_LARGEST, RINGS, SLOTS, SLOT_DEG};

/// Copies of the heart behind it that rim it where its color is near the
/// ground's.
pub const RIMS: usize = 8;

/// Marks the wheel draws, in drawing order: the trail's dots, the sun,
/// the letters, the rosette ring by ring from the inside, the heart's
/// rim, the heart.
pub const MARKS: usize = HEART + 1;
const SUN: usize = DOTS;
const LETTER: usize = SUN + 1;
const ROSETTE: usize = LETTER + SLOTS;
const RIM: usize = ROSETTE + RINGS * SLOTS;
const HEART: usize = RIM + RIMS;

/// One of the wheel's marks.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Mark {
    /// The trail's dot, counted from the bright end.
    Dot(usize),
    /// The sun at the trail's bright end.
    Sun,
    /// The letter of a slot.
    Letter(usize),
    /// The rosette's mark of `ring`, counted from the gray one, and `slot`.
    Rosette { ring: usize, slot: usize },
    /// One of the copies that rim the heart.
    Rim(usize),
    /// The heart.
    Heart,
}

impl Mark {
    /// The mark drawn `index`th, for an index below [`MARKS`].
    pub fn at(index: usize) -> Self {
        match index {
            0..SUN => Mark::Dot(index),
            SUN => Mark::Sun,
            LETTER..ROSETTE => Mark::Letter(index - LETTER),
            ROSETTE..RIM => {
                let mark = index - ROSETTE;
                Mark::Rosette {
                    ring: mark / SLOTS,
                    slot: mark % SLOTS,
                }
            }
            RIM..HEART => Mark::Rim(index - RIM),
            _ => Mark::Heart,
        }
    }
}

/// How one mark is drawn.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Look {
    /// Where the middle of its ink is, in window pixels.
    pub center: Vec2,
    /// Its ink's size, in pixels: the longer side of it, or of a letter
    /// the side of the square its ink would fill.
    pub size: f32,
    /// Its color.
    pub color: Rgba,
}

/// Everything a drawn wheel follows from: two alike draw alike.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Shown {
    /// Where it is.
    pub wheel: Wheel,
    /// The color it shows: the hue, the saturation and the value.
    pub hsv: (f32, f32, f32),
    /// Whether the pointer is on the heart.
    pub on_heart: bool,
    /// The map's background, which it is drawn over.
    pub ground: [u8; 3],
}

/// How far the choice's swell reaches along the letters, in degrees.
const LETTER_REACH: f32 = 34.0;
/// How far it reaches round the rosette, in degrees.
const HUE_REACH: f32 = 21.0;
/// How far it reaches across the rosette, in rings.
const RING_REACH: f32 = 1.45;
/// How far it reaches along the trail, in dots.
const DOT_REACH: f32 = 1.9;
/// Below this saturation the letters' swell sinks, to nothing at gray,
/// which has no hue to show.
const GRAY_FADE: f32 = 0.12;

/// The least contrast against the ground: the rosette's marks, the
/// letters, the trail's dots, and the hex value's.
const MARK_CONTRAST: f32 = 1.9;
const LETTER_CONTRAST: f32 = 3.2;
const DOT_CONTRAST: f32 = 1.45;
const HEX_CONTRAST: f32 = 4.5;
/// The heart is rimmed below this contrast against the ground, and wholly
/// at none.
const RIM_CONTRAST: f32 = 2.2;
/// How light the rosette's marks are at the value 0: a very dark choice
/// leaves its hues to be told apart.
const DARKEST_MARK: f32 = 0.42;
/// The alpha of a mark at rest, on a dark ground and on a light one, where
/// a tint is sooner lost.
const REST_ALPHA: f32 = 0.74;
const REST_ALPHA_ON_LIGHT: f32 = 0.92;

/// 1 at no distance, 0 at 1 and past it, and smooth between and at both
/// ends. `squared` is the distance's square.
fn swell(squared: f32) -> f32 {
    let near = (1.0 - squared).max(0.0);
    near * near
}

/// The degrees between two hues, at most 180.
fn apart(a: f32, b: f32) -> f32 {
    let apart = (a - b).abs().rem_euclid(360.0);
    apart.min(360.0 - apart)
}

impl Shown {
    /// How far the letter of `slot` is swollen, from 0 to 1.
    fn letter_swell(&self, slot: usize) -> f32 {
        let (hue, sat, _) = self.hsv;
        let reach = apart(slot_hue(slot), hue) / LETTER_REACH;
        swell(reach * reach) * (sat / GRAY_FADE).min(1.0)
    }

    /// How far the rosette's mark of `ring` and `slot` is swollen.
    fn rosette_swell(&self, ring: usize, slot: usize) -> f32 {
        let (hue, sat, _) = self.hsv;
        let round = apart(mark_hue(ring, slot), hue) / HUE_REACH;
        let across = (ring as f32 - sat * (RINGS - 1) as f32) / RING_REACH;
        swell(round * round + across * across)
    }

    /// Which dot of the trail the value is at.
    fn at_dot(&self) -> f32 {
        (1.0 - self.hsv.2) * (DOTS - 1) as f32
    }

    /// How far the trail's dot is swollen.
    fn dot_swell(&self, dot: usize) -> f32 {
        let along = (dot as f32 - self.at_dot()) / DOT_REACH;
        swell(along * along)
    }

    /// How `mark` is drawn. O(1).
    pub fn look(&self, mark: Mark) -> Look {
        let (hue, sat, val) = self.hsv;
        let unit = self.wheel.unit;
        match mark {
            Mark::Dot(dot) => {
                let left = 1.0 - dot as f32 / (DOTS - 1) as f32;
                let near = self.dot_swell(dot);
                let color = hsv_to_rgb(hue, sat * (0.5 + 0.5 * left), left.max(0.2));
                Look {
                    center: self.wheel.dot(dot),
                    size: (6.0 + 11.0 * left.powf(1.1) + 15.0 * near) * unit,
                    color: self.legible(color, DOT_CONTRAST, 1.0),
                }
            }
            Mark::Sun => Look {
                center: self.wheel.sun(),
                size: 46.0 * unit,
                color: self.legible(hsv_to_rgb(hue, sat * 0.45, 1.0), MARK_CONTRAST, 1.0),
            },
            Mark::Letter(slot) => {
                let near = self.letter_swell(slot);
                Look {
                    center: self.wheel.letter(slot, 13.0 * near),
                    size: (36.0 + 27.0 * near) * unit,
                    color: self.legible(
                        hsv_to_rgb(slot_hue(slot), 1.0, 1.0),
                        LETTER_CONTRAST,
                        self.waking(near),
                    ),
                }
            }
            Mark::Rosette { ring, slot } => {
                let near = self.rosette_swell(ring, slot);
                let dark = 1.0 - val;
                let light = val + DARKEST_MARK * dark * dark;
                let color = hsv_to_rgb(mark_hue(ring, slot), ring_sat(ring), light);
                Look {
                    center: self.wheel.mark(ring, slot),
                    size: self.wheel.mark_room(ring) * (MARK_LARGEST - 0.5 * (1.0 - near)),
                    color: self.legible(color, MARK_CONTRAST, self.waking(near)),
                }
            }
            Mark::Rim(copy) => {
                let bare = contrast(luminance(self.color()), self.ground_luminance());
                let near = ((RIM_CONTRAST - bare) / (RIM_CONTRAST - 1.0)).clamp(0.0, 1.0);
                let (sin, cos) = (copy as f32 / RIMS as f32 * std::f32::consts::TAU).sin_cos();
                let heart = self.look(Mark::Heart);
                Look {
                    center: heart.center + Vec2::new(cos, sin) * (1.7 * unit).max(1.0),
                    size: heart.size,
                    color: self.legible(self.color(), HEX_CONTRAST, near),
                }
            }
            Mark::Heart => {
                let [r, g, b] = self.color().map(byte);
                Look {
                    center: self.wheel.heart(),
                    size: self.wheel.heart_side() * if self.on_heart { 1.1 } else { 1.0 },
                    color: Rgba::opaque(r, g, b),
                }
            }
        }
    }

    /// The color shown, as it is.
    fn color(&self) -> [f32; 3] {
        let (hue, sat, val) = self.hsv;
        hsv_to_rgb(hue, sat, val)
    }

    /// The hex value's color: a pale tint of the hue.
    pub fn hex_color(&self) -> Rgba {
        let (hue, sat, _) = self.hsv;
        self.legible(hsv_to_rgb(hue, sat * 0.5, 1.0), HEX_CONTRAST, 1.0)
    }

    /// The alpha of a mark swollen by `near`: opaque at 1.
    fn waking(&self, near: f32) -> f32 {
        let rest = if self.on_dark() {
            REST_ALPHA
        } else {
            REST_ALPHA_ON_LIGHT
        };
        rest + (1.0 - rest) * near
    }

    /// Whether the ground is one that white stands out from more than
    /// black does.
    fn on_dark(&self) -> bool {
        let ground = self.ground_luminance();
        contrast(1.0, ground) >= contrast(ground, 0.0)
    }

    /// `color` at `alpha`, turned toward white on a dark ground and toward
    /// black on a light one until its contrast against the ground is at
    /// least `least`. Always to the same side of the ground, so that it
    /// moves smoothly as the color does.
    fn legible(&self, color: [f32; 3], least: f32, alpha: f32) -> Rgba {
        let ground = self.ground_luminance();
        let was = luminance(color);
        let linear = color.map(to_linear);
        let mixed = if self.on_dark() {
            let aim = (least * (ground + 0.05) - 0.05).min(1.0);
            let white = ((aim - was) / (1.0 - was).max(f32::EPSILON)).clamp(0.0, 1.0);
            linear.map(|channel| channel + (1.0 - channel) * white)
        } else {
            let aim = ((ground + 0.05) / least - 0.05).max(0.0);
            let kept = (aim / was.max(f32::EPSILON)).min(1.0);
            linear.map(|channel| channel * kept)
        };
        let [r, g, b] = mixed.map(|channel| byte(to_encoded(channel)));
        Rgba::new(r, g, b, byte(alpha))
    }

    /// The ground's relative luminance.
    fn ground_luminance(&self) -> f32 {
        luminance(self.ground.map(|channel| f32::from(channel) / 255.0))
    }

    /// Call `visit` with the index of every mark that this look can draw
    /// otherwise than `was` did, each once and in order. The others are
    /// drawn alike.
    ///
    /// Cost: O(1), over a flag for each of the [`MARKS`]; a mark is not
    /// looked at.
    pub fn moved(&self, was: &Shown, mut visit: impl FnMut(usize)) {
        let mut moved = [false; MARKS];
        if self.wheel != was.wheel || self.ground != was.ground {
            moved = [true; MARKS];
        }
        if self.hsv != was.hsv {
            let tinted = (self.hsv.0, self.hsv.1) != (was.hsv.0, was.hsv.1);
            for shown in [was, self] {
                let (hue, sat, _) = shown.hsv;
                if tinted {
                    moved[..LETTER].fill(true);
                    for slot in slots_near(hue, LETTER_REACH, 0.0) {
                        moved[LETTER + slot] = true;
                    }
                    let at = sat * (RINGS - 1) as f32;
                    let inner = (at - RING_REACH).ceil().max(0.0) as usize;
                    let outer = ((at + RING_REACH).floor() as usize).min(RINGS - 1);
                    for ring in inner..=outer {
                        for slot in slots_near(hue, HUE_REACH, mark_hue(ring, 0)) {
                            moved[ROSETTE + ring * SLOTS + slot] = true;
                        }
                    }
                } else {
                    let first = (shown.at_dot() - DOT_REACH).ceil().max(0.0) as usize;
                    let last = ((shown.at_dot() + DOT_REACH).floor() as usize).min(DOTS - 1);
                    moved[first..=last].fill(true);
                }
            }
            if self.hsv.2 != was.hsv.2 {
                moved[ROSETTE..RIM].fill(true);
            }
            moved[RIM..].fill(true);
        }
        if self.on_heart != was.on_heart {
            moved[RIM..].fill(true);
        }
        for (index, _) in moved.iter().enumerate().filter(|(_, moved)| **moved) {
            visit(index);
        }
    }
}

/// The slots whose hue, `first` degrees past the letters', is within
/// `reach` of `hue`.
fn slots_near(hue: f32, reach: f32, first: f32) -> impl Iterator<Item = usize> {
    let from = ((hue - first - reach) / SLOT_DEG).ceil() as i32;
    let to = ((hue - first + reach) / SLOT_DEG).floor() as i32;
    (from..=to).map(|slot| slot.rem_euclid(SLOTS as i32) as usize)
}

/// The WCAG contrast of two relative luminances.
fn contrast(a: f32, b: f32) -> f32 {
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The relative luminance of an sRGB color.
fn luminance(color: [f32; 3]) -> f32 {
    let [r, g, b] = color.map(to_linear);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// An sRGB channel in linear light.
fn to_linear(channel: f32) -> f32 {
    if channel <= 0.04045 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

/// A channel in linear light, back to sRGB.
fn to_encoded(channel: f32) -> f32 {
    if channel <= 0.003_130_8 {
        channel * 12.92
    } else {
        1.055 * channel.powf(1.0 / 2.4) - 0.055
    }
}

/// A channel or an alpha as a byte.
fn byte(channel: f32) -> u8 {
    (channel.clamp(0.0, 1.0) * 255.0).round() as u8
}
