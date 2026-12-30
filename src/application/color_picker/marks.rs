// SPDX-License-Identifier: MPL-2.0

//! The wheel's glyphs, and the overlay tree that draws them: two
//! positioned glyph runs on one shaping, the wheel's [`MARKS`] and the hex
//! value under its heart.
//!
//! Everything is shaped once, when the wheel opens ([`Marks::shape`]).
//! Where a mark is, how large and in what color are the run's per-glyph
//! overrides, written by a mutator that names only the marks a change
//! moves ([`Marks::mutator`]): what a hover costs. Every glyph is laid in
//! a face compiled into the app, so a wheel looks alike on every host.

use std::sync::Arc;

use baumhard::document::resolve::ResolvedText;
use baumhard::document::values::{FontRef, FontSize, Rgba, Weight};
use baumhard::engine::tree::Placement;
use baumhard::flow::{laid_ink, shape_run, FlowSpan, PlacedGlyph, PlacedRun, ShapedRun};
use baumhard::font::fonts::{AppFont, FontSystemLease};
use baumhard::gfx_structs::element::GfxElement;
use baumhard::gfx_structs::mutator::{GfxMutation, GfxMutator};
use baumhard::gfx_structs::run::{GlyphOverrides, GlyphRunData, RunOverrideOp, RunShape};
use baumhard::gfx_structs::tree::{GfxMutatorTree, GfxTree};
use baumhard::util::color::hsv_to_hex;
use glam::Vec2;

use super::look::{Look, Mark, Shown, MARKS};
use super::wheel::SLOTS;

/// The letters, a script to a third of the circle, from the top: Devanagari
/// from red, Hebrew from green, Tibetan from blue. With each script, how
/// large its letters are drawn beside the others': Tibetan's strokes are
/// thin.
const LETTERS: [(AppFont, f32, [&str; 8]); 3] = [
    (
        AppFont::NotoSansDevanagariRegular,
        1.0,
        ["क", "ख", "ग", "घ", "च", "ज", "ट", "ड"],
    ),
    (
        AppFont::NotoSansHebrewRegular,
        1.0,
        ["א", "ב", "ג", "ד", "ה", "ו", "ז", "ח"],
    ),
    (
        AppFont::NotoSerifTibetanRegular,
        1.32,
        ["ཀ", "ཁ", "ག", "ང", "ཅ", "ཏ", "པ", "མ"],
    ),
];
/// The other marks, after the letters.
const ORNAMENTS: [(AppFont, &str); 5] = [
    (AppFont::MandalaOrnaments, "∙"),
    (AppFont::NotoSansEgyptianHieroglyphsRegular, "𓇳"),
    (AppFont::MandalaOrnaments, "✦"),
    (AppFont::MandalaOrnaments, "❦"),
    (AppFont::NotoSerifTibetanRegular, "☸"),
];
const DOT: usize = SLOTS;
const SUN: usize = DOT + 1;
const STAR: usize = DOT + 2;
const LEAF: usize = DOT + 3;
const HEART: usize = DOT + 4;
/// What a hex value is written with, after the ornaments.
const DIGITS: &str = "#0123456789abcdef";
const HEX: usize = SLOTS + ORNAMENTS.len();
/// Glyphs shaped: one of each.
const GLYPHS: usize = HEX + DIGITS.len();
/// Characters of a hex value.
const HEX_LEN: usize = 7;

/// The size everything is shaped at, in pixels. A mark is drawn at its own
/// size by its scale.
const SHAPED_PX: f32 = 64.0;

/// The channels of the overlay tree's two runs, under its root.
const WHEEL_CHANNEL: usize = 1;
const HEX_CHANNEL: usize = 2;

/// One of the shaped glyphs, measured.
#[derive(Copy, Clone, Debug, Default)]
struct Shape {
    /// Its index in the shaped run.
    glyph: u32,
    /// The middle of its box, about which a run scales it, from the box's
    /// top left corner.
    middle: Vec2,
    /// The middle of its ink, from that corner.
    ink: Vec2,
    /// The scale that draws it at a [`Look::size`] of 1.
    per_size: f32,
}

/// The wheel's glyphs, shaped and measured.
#[derive(Clone, Debug)]
pub struct Marks {
    shaped: Arc<ShapedRun>,
    /// The wheel's marks in [`Mark::at`]'s order, every one at the origin:
    /// its override offset is its place.
    placed: Arc<PlacedRun>,
    shapes: [Shape; GLYPHS],
}

impl Marks {
    /// Shape and measure the glyphs, under `fonts`' lock. Cost: one
    /// shaping of [`GLYPHS`] glyphs and one outline read for each.
    pub fn shape(fonts: &mut FontSystemLease) -> Self {
        let mut texts: Vec<(ResolvedText, &str)> = Vec::with_capacity(GLYPHS);
        for (font, _, letters) in LETTERS {
            texts.extend(letters.map(|letter| (style(font), letter)));
        }
        texts.extend(ORNAMENTS.map(|(font, text)| (style(font), text)));
        texts.extend((0..DIGITS.len()).map(|at| (style(AppFont::InterVariable), &DIGITS[at..=at])));
        let spans: Vec<FlowSpan> = texts
            .iter()
            .map(|(style, text)| FlowSpan {
                text,
                style,
                link: None,
            })
            .collect();
        let shaped = shape_run(&spans, 1.0, fonts);
        #[cfg(test)]
        baumhard::util::test_faces::hold_buffer(&shaped.buffer, fonts.fonts());

        let mut shapes = [Shape::default(); GLYPHS];
        let mut swash = glyphon::SwashCache::new();
        let baseline = shaped.baseline();
        let line = (baseline, shaped.line_height);
        for (index, (metrics, laid)) in shaped.glyphs.iter().zip(shaped.layout_glyphs()).enumerate() {
            let (Some(shape), Some(ink)) = (
                shapes.get_mut(metrics.span),
                laid_ink(fonts.fonts(), &mut swash, laid, line),
            ) else {
                continue;
            };
            *shape = Shape {
                glyph: index as u32,
                middle: Vec2::new(metrics.advance, shaped.line_height) * 0.5,
                ink: Vec2::new(0.0, baseline) + (ink.min + ink.max) * 0.5,
                per_size: per_size(metrics.span, ink.max - ink.min),
            };
        }
        let glyphs = (0..MARKS)
            .map(|index| PlacedGlyph {
                glyph: shapes[shape_of(Mark::at(index))].glyph,
                pos: Vec2::ZERO,
            })
            .collect();
        Marks {
            placed: Arc::new(PlacedRun {
                glyphs,
                ..PlacedRun::default()
            }),
            shaped: Arc::new(shaped),
            shapes,
        }
    }

    /// The overlay tree of a wheel that shows `shown`. Cost: O([`MARKS`]).
    pub fn tree(&self, shown: &Shown) -> GfxTree {
        let mut tree = GfxTree::new_non_indexed();
        for (channel, run) in [
            (WHEEL_CHANNEL, self.blank(self.placed.clone())),
            (HEX_CHANNEL, self.blank(Arc::default())),
        ] {
            let root = tree.root();
            let element = GfxElement::new_run(run, channel, channel);
            if let Err(e) = tree.insert_child(root, element, Placement::Last) {
                log::error!("color wheel: could not add run {channel}: {e}");
            }
        }
        self.mutator(None, shown).apply_to(&mut tree, &());
        tree
    }

    /// The mutator that makes the tree of `was` that of `shown`, or, from
    /// none, writes all of it: an override for each mark that is drawn at
    /// another place, size or color, and the hex value's run if that is
    /// drawn otherwise.
    ///
    /// Cost: O(the marks near where the choice was and near where it is),
    /// a new value's whole rosette, or all of them for another wheel
    /// ([`Shown::moved`]). Nothing is shaped.
    pub fn mutator(&self, was: Option<&Shown>, shown: &Shown) -> GfxMutatorTree {
        let mut wheel = Vec::new();
        match was {
            Some(was) => shown.moved(was, |mark| self.write(mark, Some(was), shown, &mut wheel)),
            None => (0..MARKS).for_each(|mark| self.write(mark, None, shown, &mut wheel)),
        }
        let mut tree = GfxMutatorTree::new();
        for (channel, mutations) in [(WHEEL_CHANNEL, wheel), (HEX_CHANNEL, self.hex(was, shown))] {
            if !mutations.is_empty() {
                let root = tree.root();
                let write = GfxMutator::new_macro(mutations, channel);
                if let Err(e) = tree.insert_child(root, write, Placement::Last) {
                    log::error!("color wheel: could not change run {channel}: {e}");
                }
            }
        }
        tree
    }

    /// Push onto `out` what the mark drawn `index`th needs to change from
    /// how `was` drew it, or all of it from none.
    fn write(&self, index: usize, was: Option<&Shown>, shown: &Shown, out: &mut Vec<GfxMutation>) {
        let mark = Mark::at(index);
        let shape = &self.shapes[shape_of(mark)];
        let look = shown.look(mark);
        let was = was.map(|was| was.look(mark));
        let range = index..index + 1;
        let (offset, scale) = shape.placed(&look);
        let stood = was.map(|was| shape.placed(&was));
        if stood.map(|(offset, _)| offset) != Some(offset) {
            out.push(GfxMutation::RunOverrides(RunOverrideOp::Offset {
                range: range.clone(),
                value: offset,
            }));
        }
        if stood.map(|(_, scale)| scale) != Some(scale) {
            out.push(GfxMutation::RunOverrides(RunOverrideOp::Scale {
                range: range.clone(),
                value: scale,
            }));
        }
        if was.map(|was| was.color) != Some(look.color) {
            out.push(GfxMutation::RunOverrides(RunOverrideOp::Color {
                range,
                value: Some(look.color),
            }));
        }
    }

    /// What makes the hex run of `was` that of `shown`: nothing where the
    /// two are alike, and the whole run otherwise.
    fn hex(&self, was: Option<&Shown>, shown: &Shown) -> Vec<GfxMutation> {
        let text = |shown: &Shown| hsv_to_hex(shown.hsv.0, shown.hsv.1, shown.hsv.2);
        let drawn = |shown: &Shown| {
            let wheel = shown.wheel;
            (text(shown), shown.hex_color(), wheel.hex_center(), wheel.hex_px)
        };
        let now = drawn(shown);
        if was.map(drawn).as_ref() == Some(&now) {
            return Vec::new();
        }
        let (text, color, center, px) = now;
        let digits: Vec<&Shape> = text
            .chars()
            .filter_map(|c| DIGITS.find(c))
            .map(|digit| &self.shapes[HEX + digit])
            .collect();
        let scale = px / SHAPED_PX;
        let advance = |shape: &Shape| shape.middle.x * 2.0 * scale;
        let width: f32 = digits.iter().map(|shape| advance(shape)).sum();
        // Every digit on one baseline: the one that puts a 0's ink about
        // the middle.
        let zero = &self.shapes[HEX + 1];
        let top = center.y - zero.middle.y - (zero.ink.y - zero.middle.y) * scale;
        let mut pen = center.x - width * 0.5;
        let mut glyphs = Vec::with_capacity(HEX_LEN);
        for shape in digits {
            glyphs.push(PlacedGlyph {
                glyph: shape.glyph,
                pos: Vec2::new(pen - shape.middle.x * (1.0 - scale), top),
            });
            pen += advance(shape);
        }
        let range = 0..glyphs.len();
        let run = self.blank(Arc::new(PlacedRun {
            glyphs,
            ..PlacedRun::default()
        }));
        vec![
            GfxMutation::RunSet(Box::new(run)),
            GfxMutation::RunOverrides(RunOverrideOp::Scale {
                range: range.clone(),
                value: scale,
            }),
            GfxMutation::RunOverrides(RunOverrideOp::Color {
                range,
                value: Some(color),
            }),
        ]
    }

    /// The shaped glyphs placed as `placed` has them, with an override
    /// for each to be written.
    fn blank(&self, placed: Arc<PlacedRun>) -> GlyphRunData {
        let overrides = GlyphOverrides::new(placed.glyphs.len());
        let shape = RunShape::Path {
            run: self.shaped.clone(),
            placed,
        };
        GlyphRunData::new(shape, Vec2::ZERO, overrides, 1.0, None).expect("an override for each glyph")
    }
}

impl Shape {
    /// The override offset, from the origin, and the scale that draw this
    /// glyph as `look` has it.
    fn placed(&self, look: &Look) -> (Vec2, f32) {
        let scale = look.size * self.per_size;
        let ink = self.middle + (self.ink - self.middle) * scale;
        (look.center - ink, scale)
    }
}

/// The style a glyph in `font` is shaped with.
fn style(font: AppFont) -> ResolvedText {
    ResolvedText {
        font: FontRef::Compiled(font),
        size: FontSize::Pt(SHAPED_PX),
        color: Rgba::opaque(255, 255, 255),
        weight: Weight::NORMAL,
        italic: false,
    }
}

/// Which of the shaped glyphs draws `mark`.
fn shape_of(mark: Mark) -> usize {
    match mark {
        Mark::Dot(_) => DOT,
        Mark::Sun => SUN,
        Mark::Letter(slot) => slot,
        Mark::Rosette { ring, .. } if ring % 2 == 0 => STAR,
        Mark::Rosette { .. } => LEAF,
        Mark::Rim(_) | Mark::Heart => HEART,
    }
}

/// The scale that draws the glyph of span `span`, whose ink is `ink`, at a
/// [`Look::size`] of 1: its longer side is that, or for a letter the
/// square its ink would fill is, a thin one kept from standing much taller
/// than the others.
fn per_size(span: usize, ink: Vec2) -> f32 {
    let (long, short) = (ink.max_element(), ink.min_element().max(f32::EPSILON));
    let side = match LETTERS.get(span / 8) {
        Some((_, beside, _)) => (long / short).sqrt().min(1.3) * 0.9 * beside,
        None => 1.0,
    };
    side / long.max(f32::EPSILON)
}
