// SPDX-License-Identifier: MPL-2.0

//! Fixtures for the flow tests: resolved styles, runs shaped for real,
//! and synthetic runs whose advances the test chooses.
//!
//! A synthetic run is what most placement tests want: placement reads
//! only a run's advances, its line height and where its grapheme
//! clusters begin, so a run with round-number advances lets a test
//! state the expected geometry as literals instead of computing it
//! through the shaper the code under test also uses (TEST_CONVENTIONS
//! §T13, shape 6). Real shaping is used where the subject is shaping,
//! or a mode that reshapes (`Fit`, a `Once` filler).
//!
//! **The font lock is held only while shaping or placing**
//! ([`with_fonts`](crate::flow::tests::support::with_fonts)), never
//! across an assertion: a failing assertion under the guard would
//! poison the process-wide lock and fail every other font test with it,
//! hiding which one went red.

use std::sync::Arc;

use glam::Vec2;

use crate::document::resolve::ResolvedText;
use crate::document::values::{FontSize, Rgba, Weight};
use crate::flow::{shape_run, FlowSpan, GlyphMetrics, ShapedRun, LINE_HEIGHT_FACTOR};
use crate::font::fonts::{self, AppFont, FontSystemLease};
use crate::font::{Buffer, Metrics};

/// A Latin face compiled into the binary, so real shaping does not
/// depend on the machine's fonts.
pub(crate) const FACE: AppFont = AppFont::GalatiaSIL;

/// Fifteen combining marks, every one drawn by the default face, so a
/// letter under any number of them is one cluster as wide in glyphs on
/// every host.
#[cfg(test)]
pub(crate) const MARKS: &str = "\u{300}\u{301}\u{302}\u{303}\u{304}\u{306}\u{307}\u{308}\u{309}\u{30A}\u{30C}\u{30F}\u{323}\u{326}\u{32C}";

/// A plain resolved style at `points`, in [`FACE`].
pub(crate) fn style(points: f32) -> ResolvedText {
    style_in(FACE, points)
}

/// A character that [`UNDRAWN_FACE`] maps to a glyph with an advance and
/// an empty outline: a glyph that draws nothing and is no space (#333).
/// A letter no face has is no such glyph, for a box is laid for it
/// (V1-B76.6).
pub(crate) const UNDRAWN: char = '#';

/// The compiled face that draws nothing for [`UNDRAWN`].
pub(crate) const UNDRAWN_FACE: AppFont = AppFont::African;

/// [`style`], in `font`.
pub(crate) fn style_in(font: AppFont, points: f32) -> ResolvedText {
    ResolvedText {
        font: font.into(),
        size: FontSize::Pt(points),
        color: Rgba::opaque(255, 255, 255),
        weight: Weight::NORMAL,
        italic: false,
    }
}

/// Run `f` with the font system initialized and a lease on it, which
/// takes the lock when a font is read and gives it back across a
/// placement's font-free phases ([`FontSystemLease`]).
pub(crate) fn with_fonts<R>(f: impl FnOnce(&mut FontSystemLease) -> R) -> R {
    fonts::init();
    let mut fs = FontSystemLease::new("flow::tests");
    f(&mut fs)
}

/// `text` shaped for real in one span of `style`, at scale 1.
pub(crate) fn real_run(text: &str, style: &ResolvedText, fs: &mut FontSystemLease) -> ShapedRun {
    shape_run(
        &[FlowSpan {
            text,
            style,
            link: None,
        }],
        1.0,
        fs,
    )
}

/// A run of glyphs with these advances and this line height, every
/// glyph its own grapheme cluster.
pub(crate) fn synthetic(advances: &[f32], line_height: f32) -> ShapedRun {
    clustered(
        &advances.iter().map(|&w| (w, true)).collect::<Vec<_>>(),
        line_height,
    )
}

/// A run of glyphs `(advance, begins a grapheme cluster)`, each at the
/// pen position its predecessors' advances put it.
pub(crate) fn clustered(glyphs: &[(f32, bool)], line_height: f32) -> ShapedRun {
    let mut pen = 0.0_f32;
    let positioned_glyphs: Vec<(f32, f32, bool)> = glyphs
        .iter()
        .map(|&(advance, grapheme_start)| {
            let x = pen;
            pen += advance;
            (advance, x, grapheme_start)
        })
        .collect();
    positioned(&positioned_glyphs, line_height)
}

/// A run of glyphs `(advance, pen position, begins a grapheme cluster)`:
/// for a fixture whose pen positions are not its advances laid end to
/// end, as a right-to-left mark's are not. Every glyph's size is the
/// one whose line height is `line_height`.
pub(crate) fn positioned(glyphs: &[(f32, f32, bool)], line_height: f32) -> ShapedRun {
    ShapedRun {
        buffer: Arc::new(Buffer::new_empty(Metrics::new(line_height, line_height))),
        glyphs: glyphs
            .iter()
            .enumerate()
            .map(|(i, &(advance, x, grapheme_start))| GlyphMetrics {
                span: 0,
                bytes: i..i + 1,
                advance,
                size: line_height / LINE_HEIGHT_FACTOR,
                x,
                ascent: line_height * 0.6,
                descent: line_height * 0.2,
                grapheme_start,
                word_break: grapheme_start,
                blank: false,
                letter: true,
                line_break: false,
                turn: 0,
                ink: None,
            })
            .collect(),
        line_height,
        pieces: Vec::new(),
        last_pass: false,
        listing: None,
    }
}

/// The Bézier with control points `points` at `t`, by de Casteljau's
/// repeated interpolation — a derivation that shares nothing with
/// `Curve::point`'s Bernstein polynomials, so a test can hold the one
/// against the other (TEST_CONVENTIONS §T13, shape 6).
pub(crate) fn de_casteljau(points: &[Vec2], t: f32) -> Vec2 {
    let mut row = points.to_vec();
    while row.len() > 1 {
        row = row.windows(2).map(|pair| pair[0].lerp(pair[1], t)).collect();
    }
    row[0]
}

/// The derivative of that Bézier at `t`: its degree times the de
/// Casteljau point of its control polygon's legs.
pub(crate) fn de_casteljau_derivative(points: &[Vec2], t: f32) -> Vec2 {
    let legs: Vec<Vec2> = points.windows(2).map(|pair| pair[1] - pair[0]).collect();
    de_casteljau(&legs, t) * (points.len() - 1) as f32
}

/// The center of placed glyph `pos`'s `w × h` box.
pub(crate) fn center(pos: Vec2, w: f32, h: f32) -> Vec2 {
    pos + Vec2::new(w, h) * 0.5
}

/// Assert `a` and `b` are within `tolerance`, saying what was compared.
pub(crate) fn close(a: f32, b: f32, tolerance: f32, what: &str) {
    assert!(
        (a - b).abs() <= tolerance,
        "{what}: {a} vs {b} (tolerance {tolerance})"
    );
}

/// The box of the image the rasterizer draws of `laid` at `size` pixels
/// per em, as the renderer asks for it — its face, glyph, weight and
/// flags, at no sub-pixel offset — as its `(min, max)` corners relative
/// to its pen on the baseline, `y` pointing down, the shaper's offsets
/// included at `size`; `None` where it covers no pixel. Read from the
/// rasterizer, not through the flow's own reading of it
/// (`fonts::glyph_draws`), so a test of what draws does not agree with
/// itself (#333). Each caller says why it asks at the size it does.
pub(crate) fn raster_box(
    fs: &mut crate::font::FontSystem,
    laid: &crate::font::LayoutGlyph,
    size: f32,
) -> Option<(Vec2, Vec2)> {
    let (key, _, _) = cosmic_text::CacheKey::new(
        laid.font_id,
        laid.glyph_id,
        size,
        (0.0, 0.0),
        laid.font_weight,
        laid.cache_key_flags,
    );
    let image = crate::font::SwashCache::new().get_image_uncached(fs, key)?;
    let p = image.placement;
    (p.width > 0 && p.height > 0).then(|| {
        let offset = Vec2::new(size * laid.x_offset, -size * laid.y_offset);
        let min = Vec2::new(p.left as f32, -p.top as f32) + offset;
        (min, min + Vec2::new(p.width as f32, p.height as f32))
    })
}
