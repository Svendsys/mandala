// SPDX-License-Identifier: MIT OR Apache-2.0

//! MANDALA PATCH (V1-B76.6, #456). A letter no face has is seen.
//!
//! The published shaper leaves such a letter as glyph 0 of the run's first
//! face. Most faces draw a box for it, but some draw nothing, and then the
//! letter is a gap, or not even that, and the text seems to be gone. There
//! the default face's box is laid in its place, at that face's advance. A
//! face with a box of its own keeps it, and a character that is meant not
//! to be seen ([`is_seen`]) stays as it was shaped.

use core::ops::Range;

use alloc::sync::Arc;
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::prelude::*;

use crate::fallback::FontFallbackIter;
use crate::shape::{override_fake_italic, ShapeGlyph};
use crate::{AttrsList, Family, Font, FontSystem};

/// Whether harfrust draws nothing for `c` where a face lacks it.
pub(crate) fn is_ignorable(c: char) -> bool {
    matches!(c, '\u{AD}' | '\u{34F}' | '\u{61C}' | '\u{17B4}'..='\u{17B5}' | '\u{180B}'..='\u{180F}'
        | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}'
        | '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}' | '\u{FFF0}'..='\u{FFF8}'
        | '\u{1D173}'..='\u{1D17A}' | '\u{E0000}'..='\u{E0FFF}')
}

/// Whether a reader is to see `c`: not a space, a control character, a
/// joiner, a variation selector or another default ignorable, and not one
/// of the fillers and format controls that harfrust does not hide.
fn is_seen(c: char) -> bool {
    !(is_ignorable(c)
        || c.is_control()
        || c.is_whitespace()
        || matches!(c, '\u{115F}' | '\u{1160}' | '\u{3164}' | '\u{FFA0}' | '\u{2800}'
            | '\u{FFF9}'..='\u{FFFB}' | '\u{13430}'..='\u{13440}' | '\u{1BCA0}'..='\u{1BCA3}'))
}

/// Whether an outline holds an area.
#[derive(Default)]
struct Extent(Option<[f32; 4]>);

impl Extent {
    fn add(&mut self, x: f32, y: f32) {
        let [left, bottom, right, top] = self.0.unwrap_or([x, y, x, y]);
        self.0 = Some([left.min(x), bottom.min(y), right.max(x), top.max(y)]);
    }

    fn is_area(&self) -> bool {
        self.0.is_some_and(|[left, bottom, right, top]| right > left && top > bottom)
    }
}

impl OutlinePen for Extent {
    fn move_to(&mut self, x: f32, y: f32) {
        self.add(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.add(x, y);
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.add(cx, cy);
        self.add(x, y);
    }
    fn curve_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
        self.add(ax, ay);
        self.add(bx, by);
        self.add(x, y);
    }
    fn close(&mut self) {}
}

/// The advance of `font`'s glyph 0 in em at `weight`, as harfrust gives
/// it, or `None` where the glyph draws nothing.
fn advance_drawn(font: &Font, weight: fontdb::Weight) -> Option<f32> {
    const MISSING: GlyphId = GlyphId::new(0);
    let font_ref = font.font_ref()?;
    let location = font_ref.axes().location([(Tag::new(b"wght"), f32::from(weight.0))]);
    let drawn = font_ref.outline_glyphs().get(MISSING).is_some_and(|outline| {
        let mut extent = Extent::default();
        let settings = DrawSettings::unhinted(Size::unscaled(), &location);
        outline.draw(settings, &mut extent).is_ok() && extent.is_area()
    }) || font_ref.color_glyphs().get(MISSING).is_some()
        || font_ref.bitmap_strikes().glyph_for_size(Size::unscaled(), MISSING).is_some();
    let advance = font_ref.glyph_metrics(Size::unscaled(), &location).advance_width(MISSING)?;
    // harfrust's advances are whole font units.
    drawn.then(|| advance.round() / f32::from(font.metrics().units_per_em))
}

/// The face every generic family names, for the style the run has.
fn default_face(font_system: &mut FontSystem, attrs_list: &AttrsList, at: usize) -> Option<Arc<Font>> {
    let attrs = attrs_list.get_span(at).family(Family::SansSerif);
    let fonts = font_system.get_font_matches(&attrs);
    FontFallbackIter::new(font_system, &fonts, &[&Family::SansSerif], &[], "", attrs.weight).next()
}

/// Lay the default face's box for each letter of the shaped run `glyphs`
/// that no face drew, where the face that lacks it draws nothing for it.
///
/// A box stays glyph 0, so whoever counts the letters no face has still
/// finds it. Nothing is laid where the default face draws no box either.
/// A run with no such letter costs one look at each of its glyphs.
pub(crate) fn box_unseen(
    glyphs: &mut [ShapeGlyph],
    font_system: &mut FontSystem,
    line: &str,
    attrs_list: &AttrsList,
    run: Range<usize>,
) {
    let Some(first) = glyphs.iter().find(|glyph| glyph.glyph_id == 0) else {
        return;
    };
    // The letters left are the run's first face's, but for a round of the
    // published merge, so the last answer is the one wanted.
    let weight = attrs_list.get_span(run.start).weight;
    let draws = |font_system: &mut FontSystem, id| {
        font_system.get_font(id, weight).is_none_or(|font| advance_drawn(&font, weight).is_some())
    };
    let mut asked = (first.font_id, draws(font_system, first.font_id));
    let mut default = None;

    let mut next = 0;
    while next < glyphs.len() {
        let cluster = glyphs[next].start..glyphs[next].end;
        let len = glyphs[next..].iter().take_while(|glyph| glyph.start == cluster.start).count();
        let of_cluster = &mut glyphs[next..next + len];
        next += len;
        if of_cluster.iter().all(|glyph| glyph.glyph_id != 0) {
            continue;
        }
        // A box for each missing character that is to be seen. A control
        // character or a filler is a missing glyph too, and is not.
        let missing = of_cluster.iter().filter(|glyph| glyph.glyph_id == 0).count();
        let text = line.get(cluster).unwrap_or_default();
        let hidden = text.chars().filter(|&c| !is_seen(c) && !is_ignorable(c) && !c.is_whitespace());
        let seen = missing
            .saturating_sub(hidden.count())
            .min(text.chars().filter(|&c| is_seen(c)).count());
        for glyph in of_cluster.iter_mut().filter(|glyph| glyph.glyph_id == 0).take(seen) {
            if asked.0 != glyph.font_id {
                asked = (glyph.font_id, draws(font_system, glyph.font_id));
            }
            if asked.1 {
                continue;
            }
            let found = default.get_or_insert_with(|| {
                let font = default_face(font_system, attrs_list, run.start)?;
                let advance = advance_drawn(&font, weight)?;
                Some((font, advance))
            });
            let Some((font, advance)) = found else {
                return;
            };
            let attrs = attrs_list.get_span(glyph.start);
            let metrics = font.metrics();
            let em = f32::from(metrics.units_per_em);
            glyph.font_id = font.id();
            glyph.font_monospace_em_width = font.monospace_em_width();
            glyph.ascent = metrics.ascent / em;
            glyph.descent = -metrics.descent / em;
            glyph.x_advance = *advance + attrs.letter_spacing_opt.map_or(0.0, |spacing| spacing.0);
            glyph.y_advance = 0.0;
            glyph.x_offset = 0.0;
            glyph.y_offset = 0.0;
            glyph.cache_key_flags = override_fake_italic(attrs.cache_key_flags, font, &attrs);
        }
    }
}
