// SPDX-License-Identifier: MPL-2.0

//! A rectangle outlined in box-drawing glyphs, as four box runs — the
//! top and bottom edges, the left and right sides — in the selection's
//! cyan: what the rubber band draws (`view::band`, native) and what
//! NodeEdit's section frames draw ([`super::frames`]), each in its own
//! glyphs.
//!
//! **Placed by its strokes, not its cells** ([`StrokeModel`],
//! [`Strokes`]): where each glyph draws its line in its cell is read
//! from the glyph, so a stroke goes exactly where it is placed. The
//! edges hold a whole number of cells and the sides a whole number of
//! rows — counted by the run's line height, not its point size, which
//! left a side a fifth longer than its edges — and what is left of a
//! stroke over whole cells goes as its [`Sizing`] says, so every corner
//! meets its edge and its side.
//!
//! **Laid, then shaped.** [`lay`] decides every cell — where, how large,
//! and whether it is drawn — with no font; [`Line::mutations`] shapes a
//! line and says so to its run. A cell that would touch one of the inks
//! an outline is laid among is there and not drawn, corners by their
//! arms, so what is drawn touches none.

use baumhard::document::bounds::clamp_font_size_pt;
use baumhard::document::resolve::ResolvedText;
use baumhard::document::values::{Align, FontSize, Weight};
use baumhard::flow::{shape_box, FlowSpan, Rect};
use baumhard::font::fonts::FontSystemLease;
use baumhard::font::metrics::monospace_advance;
use baumhard::gfx_structs::mutator::GfxMutation;
use baumhard::gfx_structs::run::{GlyphOverrides, GlyphRunData, RunOverrideOp, RunShape};
use glam::Vec2;
use std::sync::Arc;

use super::overlay::SELECTION_HIGHLIGHT;

/// The glyph size outlines are drawn at, in points.
pub(crate) const OUTLINE_SIZE_PT: f32 = 14.0;

/// The most rows a side holds, and the most cells an edge holds with one of
/// its two corners, in an outline of [`Sizing::Fixed`] glyphs: past it, its
/// glyphs grow instead. An edge of this many cells is some 8,600 canvas
/// units, more than an 8K screen shows at a zoom of 1, so the glyphs grow
/// only where a zoom out draws them smaller than their size, and a rubber
/// band swept over the whole canvas shapes a bounded number of them at
/// every move.
pub(crate) const MAX_CELLS: usize = 1024;

/// What an outline does with a stroke that is no whole number of cells
/// long.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sizing {
    /// Its glyphs are laid smaller, at the size that makes a whole number
    /// of cells span the stroke exactly: what a section's frame does,
    /// whose cells stand among a ring's letters. A stroke shorter than one
    /// cell of the smallest size a run is laid at
    /// (`baumhard::font::fonts::MIN_FONT_SIZE_PT`) is not drawn: at the
    /// size the clamp gives it, it would overrun its corners. How many
    /// cells it holds is bounded by the section it outlines, which is as
    /// wide and as tall as its own text.
    Fitted,
    /// Its glyphs keep [`OUTLINE_SIZE_PT`] and the last cell absorbs the
    /// remainder, laid over the one before it: what the rubber band does,
    /// whose glyphs stay one size as it is dragged. A stroke of more than
    /// [`MAX_CELLS`] is laid of that many, larger.
    #[cfg_attr(
        target_arch = "wasm32",
        expect(dead_code, reason = "the rubber band is laid so, which is native")
    )]
    Fixed,
}

/// The glyphs and the alpha one outline is drawn in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OutlineStyle {
    /// Its corners: top-left, top-right, bottom-left, bottom-right.
    pub(crate) corners: [char; 4],
    /// Its top and bottom edges, one per cell.
    pub(crate) horizontal: char,
    /// Its sides, one per row.
    pub(crate) vertical: char,
    /// The alpha its cyan is drawn at.
    pub(crate) alpha: u8,
    /// How its cells fill its strokes.
    pub(crate) sizing: Sizing,
}

/// Where an outline's glyphs draw their strokes in their cells, read
/// from the glyphs themselves as a box run shapes them: what lets the
/// strokes be placed, rather than the cells, and the corners meet the
/// edges and the sides.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct StrokeModel {
    /// One cell's width: the horizontal glyph's advance.
    pub(crate) advance: f32,
    /// One row's height: the run's line height, which a side's rows are
    /// laid at — not the point size.
    pub(crate) pitch: f32,
    /// The horizontal stroke's center below its run's top.
    pub(crate) h_center: f32,
    /// Half the horizontal stroke's thickness.
    pub(crate) h_half: f32,
    /// The vertical stroke's center right of its run's left edge.
    pub(crate) v_center: f32,
    /// Half the vertical stroke's thickness.
    pub(crate) v_half: f32,
}

impl StrokeModel {
    /// Measure `style`: one box run of its horizontal glyph and one of
    /// its vertical glyph, shaped as the outline's runs are, and each
    /// glyph's ink as the renderer draws it
    /// (`baumhard::font::fonts::glyph_outline_ink`). A glyph whose ink
    /// is not read falls back to its cell's middle and a hairline.
    ///
    /// Cost: two box shapings and two outline-cache lookups, under
    /// `fonts`; done once per style and view, never per frame.
    pub(crate) fn of(style: &OutlineStyle, fonts: &mut FontSystemLease) -> StrokeModel {
        let mut swash = glyphon::SwashCache::new();
        let mut measure = |text: &str| {
            let run = run_of(text, Vec2::ZERO, 1.0, style.alpha, fonts);
            let RunShape::Box(shaped) = run.shaped() else { unreachable!("an outline run is a box run") };
            let shaped = Arc::clone(shaped);
            let line = shaped.buffer.layout_runs().next().map(|line| {
                let glyph = line.glyphs.first().cloned();
                (line.line_top, line.line_y, line.line_height, glyph)
            });
            let (top, baseline, height, glyph) =
                line.unwrap_or((0.0, OUTLINE_SIZE_PT, OUTLINE_SIZE_PT, None));
            let ink = glyph
                .as_ref()
                .and_then(|glyph| baumhard::font::fonts::glyph_outline_ink(fonts.fonts(), &mut swash, glyph));
            let (x, advance) = glyph
                .as_ref()
                .map_or((0.0, monospace_advance(OUTLINE_SIZE_PT)), |g| (g.x, g.w));
            (baseline - top, height, x, advance, ink)
        };
        let (baseline, pitch, _, advance, ink) = measure(&style.horizontal.to_string());
        let (h_center, h_half) = ink.map_or((pitch * 0.5, 0.5), |(min, max)| {
            (baseline + (min.y + max.y) * 0.5, ((max.y - min.y) * 0.5).max(0.5))
        });
        let advance = if advance > 0.0 {
            advance
        } else {
            monospace_advance(OUTLINE_SIZE_PT)
        };
        let (_, _, vx, v_advance, v_ink) = measure(&style.vertical.to_string());
        let (v_center, v_half) = v_ink.map_or((v_advance * 0.5, 0.5), |(min, max)| {
            (vx + (min.x + max.x) * 0.5, ((max.x - min.x) * 0.5).max(0.5))
        });
        StrokeModel {
            advance,
            pitch,
            h_center,
            h_half,
            v_center,
            v_half,
        }
    }

    /// The outward distances, top, bottom, left and right, the outline
    /// stood at before its strokes were placed: its top edge's run a
    /// point size above the rectangle, its left side's a cell left of
    /// it, its bottom edge's and right side's on its far edges. What the
    /// rubber band keeps, and the most a section's frame stands out.
    pub(crate) fn standing(&self) -> [f32; 4] {
        [
            OUTLINE_SIZE_PT - self.h_center,
            self.h_center,
            self.advance - self.v_center,
            self.v_center,
        ]
    }
}

/// Where an outline's four strokes run: the center lines of its top and
/// bottom edges and of its left and right sides. [`lay`] lays its cells so
/// the corner glyphs sit where the strokes meet.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Strokes {
    /// The top edge's center line.
    pub(crate) top: f32,
    /// The bottom edge's center line.
    pub(crate) bottom: f32,
    /// The left side's center line.
    pub(crate) left: f32,
    /// The right side's center line.
    pub(crate) right: f32,
}

impl Strokes {
    /// The strokes round `rect` at the outward distances `out` — top,
    /// bottom, left, right. What the rubber band draws. O(1).
    #[cfg_attr(
        target_arch = "wasm32",
        expect(dead_code, reason = "the rubber band draws with it, which is native")
    )]
    pub(crate) fn around(rect: Rect, out: [f32; 4]) -> Strokes {
        let (min, max) = (rect.origin, rect.max());
        let [top_out, bottom_out, left_out, right_out] = out;
        Strokes {
            top: min.y - top_out,
            bottom: max.y + bottom_out,
            left: min.x - left_out,
            right: max.x + right_out,
        }
    }
}

/// How whole cells fill one stroke: see [`Sizing`].
#[derive(Debug, Clone, Copy, PartialEq)]
struct Fit {
    /// How many cells.
    count: usize,
    /// Their size, a multiple of the model's.
    scale: f32,
    /// How far back the last cell is drawn from its place, in canvas
    /// units.
    back: f32,
}

/// Fill `span` with cells of `step`, as `sizing` says. `None` for a span
/// too short to fill: nothing long, or — fitted — shorter than one cell
/// at the smallest size a run is laid at. O(1).
fn fit(span: f32, step: f32, sizing: Sizing) -> Option<Fit> {
    if span <= 0.0 || !span.is_finite() {
        return None;
    }
    let cells = |step: f32| (span / step - 1e-3).ceil().max(1.0);
    match sizing {
        Sizing::Fitted => {
            let count = cells(step);
            let scale = span / (count * step);
            let size = OUTLINE_SIZE_PT * scale;
            (clamp_font_size_pt(size) <= size).then_some(Fit {
                count: count as usize,
                scale,
                back: 0.0,
            })
        }
        Sizing::Fixed => {
            let most = MAX_CELLS as f32;
            let grown = clamp_font_size_pt(OUTLINE_SIZE_PT * (span / (most * step)).max(1.0));
            let scale = grown / OUTLINE_SIZE_PT;
            let count = cells(step * scale).min(most);
            Some(Fit {
                count: count as usize,
                scale,
                back: count * step * scale - span,
            })
        }
    }
}

/// One cell of a laid line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Cell {
    /// Its glyph.
    pub(crate) glyph: char,
    /// How far from its place in the line it is drawn.
    pub(crate) offset: Vec2,
    /// Whether it is drawn: whether it touches none of the inks.
    pub(crate) drawn: bool,
}

/// One of an outline's four lines as [`lay`] lays it: an edge with its
/// corners, or a side. Shaped by [`Self::mutations`].
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Line {
    /// Its run's top left.
    pub(crate) origin: Vec2,
    /// The size its glyphs are laid at, in points.
    pub(crate) size: f32,
    /// Its cells in order, from its left or its top end.
    pub(crate) cells: Vec<Cell>,
    /// Whether they are rows, one under the other: a side's.
    pub(crate) upright: bool,
}

impl Line {
    /// What sets the line's run to it, in `style`: the run whole, then the
    /// offsets of the cells drawn off their place and a zero fade on those
    /// not drawn. Its overrides name glyphs by cell: each cell's
    /// box-drawing character is shaped as one glyph.
    ///
    /// Cost: one box shaping, under `fonts`.
    pub(crate) fn mutations(&self, style: &OutlineStyle, fonts: &mut FontSystemLease) -> Vec<GfxMutation> {
        let mut text = String::new();
        for (k, cell) in self.cells.iter().enumerate() {
            if self.upright && k > 0 {
                text.push('\n');
            }
            text.push(cell.glyph);
        }
        let run = run_sized(&text, self.origin, self.size, 1.0, style.alpha, fonts);
        let mut out = vec![GfxMutation::RunSet(Box::new(run))];
        for (k, cell) in self.cells.iter().enumerate() {
            let range = k..k + 1;
            if cell.offset != Vec2::ZERO {
                out.push(GfxMutation::RunOverrides(RunOverrideOp::Offset {
                    range: range.clone(),
                    value: cell.offset,
                }));
            }
            if !cell.drawn {
                out.push(GfxMutation::RunOverrides(RunOverrideOp::Fade {
                    range,
                    value: 0.0,
                }));
            }
        }
        out
    }
}

/// What hides a slot's run: an empty one, transparent.
pub(crate) fn hidden(style: &OutlineStyle, fonts: &mut FontSystemLease) -> Vec<GfxMutation> {
    let run = run_of("", Vec2::ZERO, 0.0, style.alpha, fonts);
    vec![GfxMutation::RunSet(Box::new(run))]
}

/// Whether two boxes share more than a touch. O(1).
pub(crate) fn overlaps(a: Rect, b: Rect) -> bool {
    a.origin.x < b.max().x - TOUCH
        && b.origin.x < a.max().x - TOUCH
        && a.origin.y < b.max().y - TOUCH
        && b.origin.y < a.max().y - TOUCH
}

/// How far two boxes may share before they are more than touching, in
/// canvas units.
const TOUCH: f32 = 1e-3;

/// The four lines — top, bottom, left, right — of an outline on `strokes`
/// in `style`, laid among `inks`.
///
/// Each edge is its two corners and the cells between them, laid so the
/// corners' strokes fall on the left and the right strokes; each side is
/// the rows between the top corner's cell and the bottom corner's, so no
/// side runs past a corner and none falls short of it. Between strokes
/// too near for the corners' arms, no corner is drawn and the sides run
/// from edge to edge; between ones too near for a cell ([`Sizing`]), no
/// edge, or no side.
///
/// A cell whose stroke would touch one of `inks` is laid and not drawn; a
/// corner, by either of its arms. Along its stroke each cell is taken to
/// reach half a stroke's thickness past its ends, which covers what a
/// box-drawing glyph reaches past its cell to meet the next one.
///
/// Cost: O(the cells × the inks); O(the cells) with no inks.
pub(crate) fn lay(strokes: &Strokes, model: &StrokeModel, style: &OutlineStyle, inks: &[Rect]) -> [Line; 4] {
    let clear = |segment: Rect| !inks.iter().any(|ink| overlaps(segment, *ink));
    let level = |y: f32, from: f32, to: f32| {
        Rect::new(
            Vec2::new(from - model.h_half, y - model.h_half),
            Vec2::new(to - from + 2.0 * model.h_half, 2.0 * model.h_half),
        )
    };
    let upright = |x: f32, from: f32, to: f32| {
        Rect::new(
            Vec2::new(x - model.v_half, from - model.v_half),
            Vec2::new(2.0 * model.v_half, to - from + 2.0 * model.v_half),
        )
    };
    let Strokes {
        top,
        bottom,
        left,
        right,
    } = *strokes;
    let edge = fit(right - left, model.advance, style.sizing);
    let scale = edge.map_or(0.0, |fit| fit.scale);
    // How far a top corner's arm runs down from its stroke, and a bottom
    // corner's up.
    let (down, up) = ((model.pitch - model.h_center) * scale, model.h_center * scale);
    let cornered = edge.is_some() && down.max(up) <= bottom - top + TOUCH;
    let (down, up) = if cornered { (down, up) } else { (0.0, 0.0) };

    let edge_line = |y: f32, [first, last]: [char; 2], arm: (f32, f32)| {
        let cell = model.advance * scale;
        let start = left - model.v_center * scale;
        let mut cells = Vec::new();
        if let Some(Fit { count, back, .. }) = edge {
            cells.reserve(count + 1);
            let corner = |glyph: char, x: f32, from: f32, to: f32, offset: Vec2| Cell {
                glyph,
                offset,
                drawn: cornered && clear(level(y, from, to)) && clear(upright(x, arm.0, arm.1)),
            };
            cells.push(corner(first, left, left, start + cell, Vec2::ZERO));
            for k in 1..count {
                // The last one absorbs what the whole cells run past the
                // stroke's end; one it would take past the other corner's
                // stroke is not drawn.
                let back = if k + 1 == count { back } else { 0.0 };
                let from = start + k as f32 * cell - back;
                cells.push(Cell {
                    glyph: style.horizontal,
                    offset: Vec2::new(-back, 0.0),
                    drawn: from >= left - TOUCH && clear(level(y, from, from + cell)),
                });
            }
            let from = start + count as f32 * cell - back;
            cells.push(corner(last, right, from, right, Vec2::new(-back, 0.0)));
        }
        Line {
            origin: Vec2::new(start, y - model.h_center * scale),
            size: OUTLINE_SIZE_PT * scale,
            cells,
            upright: false,
        }
    };
    let side_line = |x: f32| {
        let (from, to) = (top + down, bottom - up);
        let rows = fit(to - from, model.pitch, style.sizing);
        let scale = rows.map_or(0.0, |fit| fit.scale);
        let row = model.pitch * scale;
        let mut cells = Vec::new();
        if let Some(Fit { count, back, .. }) = rows {
            for k in 0..count {
                let back = if k + 1 == count { back } else { 0.0 };
                let at = from + k as f32 * row - back;
                cells.push(Cell {
                    glyph: style.vertical,
                    offset: Vec2::new(0.0, -back),
                    drawn: at >= top - TOUCH && clear(upright(x, at, at + row)),
                });
            }
        }
        Line {
            origin: Vec2::new(x - model.v_center * scale, from),
            size: OUTLINE_SIZE_PT * scale,
            cells,
            upright: true,
        }
    };
    let [top_left, top_right, bottom_left, bottom_right] = style.corners;
    [
        edge_line(top, [top_left, top_right], (top, top + down)),
        edge_line(bottom, [bottom_left, bottom_right], (bottom - up, bottom)),
        side_line(left),
        side_line(right),
    ]
}

/// One box run of `text` at `origin`, in the selection's cyan at `alpha`.
pub(crate) fn run_of(
    text: &str,
    origin: Vec2,
    opacity: f32,
    alpha: u8,
    fonts: &mut FontSystemLease,
) -> GlyphRunData {
    run_sized(text, origin, OUTLINE_SIZE_PT, opacity, alpha, fonts)
}

/// [`run_of`] at `size` points.
fn run_sized(
    text: &str,
    origin: Vec2,
    size: f32,
    opacity: f32,
    alpha: u8,
    fonts: &mut FontSystemLease,
) -> GlyphRunData {
    let [r, g, b, _] = SELECTION_HIGHLIGHT.0;
    let style = ResolvedText {
        font: baumhard::document::values::FontRef::DEFAULT,
        size: FontSize::Pt(clamp_font_size_pt(size)),
        color: baumhard::document::values::Rgba::new(r, g, b, alpha),
        weight: Weight::NORMAL,
        italic: false,
    };
    let spans = [FlowSpan {
        text,
        style: &style,
        link: None,
    }];
    let shaped = shape_box(&spans, None, Align::Left, fonts);
    GlyphRunData::new(
        RunShape::Box(Arc::new(shaped)),
        origin,
        GlyphOverrides::none(),
        opacity,
        None,
    )
    .expect("a run with no overrides is always built")
}
