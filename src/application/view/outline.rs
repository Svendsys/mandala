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
//! rows, counted by the length each inks ([`LAP`]), which can be less than
//! its cell.
//!
//! **One size, so one weight.** An outline's edges, corners and sides are
//! laid at one size ([`Sizing`]), since a stroke is as thick as its
//! glyphs are large; but in one too long and thin for corners, whose short
//! lines are smaller glyphs than its long ones ([`MAX_CELLS`]).
//!
//! **No gap shows.** What whole cells run past a stroke's length is spread
//! evenly over the joints between them, so that each cell inks over the
//! next one's end, or a dash stands no further off it than its own gap, and
//! every corner runs into its edge and its side. The color is opaque, so an
//! overlap shows only in the pixels along a stroke's sides that it covers
//! in part, which are blended twice there: a slightly brighter tick, where
//! a gap would read as a broken line.
//!
//! **Laid, then shaped.** [`lay`] decides every cell — where, how large,
//! and whether it is drawn — with no font; [`Line::mutations`] shapes a
//! line and says so to its run. A cell that would touch one of the inks
//! an outline is laid among is there and not drawn, corners by their
//! arms, so what is drawn touches none; nor is one left alone between two
//! such cells, which would read as a speck.

use baumhard::document::bounds::clamp_font_size_pt;
use baumhard::document::resolve::ResolvedText;
use baumhard::document::values::{Align, FontSize, Weight};
use baumhard::flow::{shape_box, FlowSpan, Rect};
use baumhard::font::fonts::{FontSystemLease, MAX_FONT_SIZE_PT, MIN_FONT_SIZE_PT};
use baumhard::font::metrics::monospace_advance;
use baumhard::gfx_structs::mutator::GfxMutation;
use baumhard::gfx_structs::run::{GlyphOverrides, GlyphRunData, RunOverrideOp, RunShape};
use glam::Vec2;
use std::sync::Arc;

use super::overlay::SELECTION_HIGHLIGHT;

/// The glyph size outlines are drawn at, in points.
pub(crate) const OUTLINE_SIZE_PT: f32 = 14.0;

/// The most rows a side of an outline holds, its corners' arms counted as
/// one, and the most cells one of its edges holds with one of its two
/// corners: past it, the outline's glyphs grow instead, so that a rubber band
/// swept over the whole canvas shapes a bounded number of them at every move,
/// as does a frame round a section whose `min_size` is as large as a canvas.
///
/// At [`OUTLINE_SIZE_PT`] an edge of this many cells is some 8,600 canvas
/// units in the band and 7,900 in a frame, whose cells overlap ([`LAP`]); a
/// frame laid smaller, as a low one is, comes to it at less, in proportion to
/// its size. The band's is more than an 8K screen shows at a zoom of 1, so
/// its glyphs grow only where a zoom out draws them smaller than their size.
/// Glyphs grow to the largest font size there is ([`MAX_FONT_SIZE_PT`]), at
/// which this many span some 2.3 million units and more, fifteen 8K screens
/// at the smallest zoom; a longer stroke is this many cells spread along it.
///
/// An outline this long and a few units short keeps its corners until the
/// grown glyphs' arms have no room on its short side: the flattest band
/// from some 14,300 units wide, the narrowest from some 34,400 tall.
pub(crate) const MAX_CELLS: usize = 1024;

/// What size an outline's glyphs are laid at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sizing {
    /// The largest, at most [`OUTLINE_SIZE_PT`], that whole rows, each
    /// counted by what it inks, span the outline's height at, its two
    /// corners' arms making one of them: what a section's frame does, whose
    /// cells stand among a ring's letters. More rows, and so smaller ones,
    /// in an outline narrower than a corner's arm, so that the arm fits.
    /// One that would take glyphs smaller than a run is laid at
    /// ([`MIN_FONT_SIZE_PT`]) is not drawn: at the size the clamp gives
    /// them, they would overrun it. Larger past [`MAX_CELLS`], as the band
    /// is: a section's `min_size` can make its box as large as the canvas.
    Fitted,
    /// [`OUTLINE_SIZE_PT`]: what the rubber band does, whose glyphs stay
    /// one size as it is dragged; larger past [`MAX_CELLS`].
    #[cfg_attr(
        target_arch = "wasm32",
        expect(dead_code, reason = "the rubber band is laid so, which is native")
    )]
    Fixed,
}

/// The glyphs one outline is drawn in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OutlineStyle {
    /// Its corners: top-left, top-right, bottom-left, bottom-right.
    pub(crate) corners: [char; 4],
    /// Its top and bottom edges, one per cell.
    pub(crate) horizontal: char,
    /// Its sides, one per row.
    pub(crate) vertical: char,
    /// Whether its lines are dashes, whose own gaps stand between two cells
    /// too; solid ones meet.
    pub(crate) dashed: bool,
    /// What size its glyphs are laid at.
    pub(crate) sizing: Sizing,
}

/// How far each cell of a solid line inks over the next at least, in canvas
/// units at [`OUTLINE_SIZE_PT`]: a pixel at a zoom of 1. The end of a
/// glyph's ink falls within a pixel, which it covers in part, so two that
/// only met would leave a darker line between them.
pub(crate) const LAP: f32 = 1.0;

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
    /// How far apart two cells of an edge may begin and still ink a line
    /// with no gap: the length the horizontal glyph inks, less [`LAP`];
    /// or its cell's length, if that is less or the glyph is a dash.
    pub(crate) h_stride: f32,
    /// How far apart two rows of a side may begin and still ink a line with
    /// no gap: the same of the vertical glyph and its row. The compiled
    /// face's glyph inks less than its row, by a hundredth.
    pub(crate) v_stride: f32,
}

impl StrokeModel {
    /// Measure `style`: one box run of its horizontal glyph and one of
    /// its vertical glyph, shaped as the outline's runs are, and each
    /// glyph's ink as the renderer draws it
    /// (`baumhard::font::fonts::glyph_outline_ink`). A glyph whose ink
    /// is not read falls back to its cell's middle and a hairline as long
    /// as the cell. A corner's arms are taken to end in their cells where
    /// the solid lines do.
    ///
    /// Cost: two box shapings and two outline-cache lookups, under
    /// `fonts`; done once per style and view, never per frame.
    pub(crate) fn of(style: &OutlineStyle, fonts: &mut FontSystemLease) -> StrokeModel {
        let mut swash = glyphon::SwashCache::new();
        let mut measure = |text: &str| {
            let run = run_of(text, Vec2::ZERO, 1.0, fonts);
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
        let stride = |cell: f32, length: Option<f32>| {
            let length = length.filter(|&length| length > LAP && !style.dashed);
            length.map_or(cell, |length| (length - LAP).min(cell))
        };
        StrokeModel {
            advance,
            pitch,
            h_center,
            h_half,
            v_center,
            v_half,
            h_stride: stride(advance, ink.map(|(min, max)| max.x - min.x)),
            v_stride: stride(pitch, v_ink.map(|(min, max)| max.y - min.y)),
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

    /// How far a corner's arm along its edge runs from the side's stroke,
    /// the longer of the left corners' and the right ones'. O(1).
    fn arm(&self) -> f32 {
        self.v_center.max(self.advance - self.v_center)
    }
}

/// Where an outline's four strokes run: the center lines of its top and
/// bottom edges and of its left and right sides, each from `origin`.
/// [`lay`] lays its cells so the corner glyphs sit where the strokes meet.
///
/// From an origin, so that an outline is laid alike wherever it is: a
/// canvas coordinate is rounded the more the further out it lies, by 1/32
/// of a unit at 300,000 and by 64 at 1e9, and the distance between two of
/// them by as much.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Strokes {
    /// Where the four are measured from, on the canvas: the top left of
    /// what they outline.
    pub(crate) origin: Vec2,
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
        let [top_out, bottom_out, left_out, right_out] = out;
        Strokes {
            origin: rect.origin,
            top: -top_out,
            bottom: rect.size.y + bottom_out,
            left: -left_out,
            right: rect.size.x + right_out,
        }
    }
}

/// How large an outline's glyphs are laid, how many rows of them its
/// height holds, and whether its corners have room.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Scale {
    /// Their size, a multiple of [`OUTLINE_SIZE_PT`]: every line's, but
    /// for one shorter than a cell of it in an outline with no corners.
    of: f32,
    /// The rows from its top stroke to its bottom one, the corners' two
    /// arms together one of them. Counted here, once: a second count from
    /// where the rows lie could come to one more by a rounding error.
    rows: usize,
    /// Whether the corners' arms fit between the strokes, as every frame's
    /// and every band's do up to [`MAX_CELLS`].
    cornered: bool,
}

/// The size the glyphs of an outline on `strokes` are laid at: what
/// `sizing` says, or, where that would take more than [`MAX_CELLS`] of
/// them along a stroke, what lays that many. One for all four of its
/// lines, unless it has no corners ([`Scale::of`]). `None` for an outline
/// that is not drawn: strokes no distance apart, or too near for the
/// smallest size a run is laid at. O(1).
fn scale_of(strokes: &Strokes, model: &StrokeModel, sizing: Sizing) -> Option<Scale> {
    let (width, height) = (strokes.right - strokes.left, strokes.bottom - strokes.top);
    if !(width > 0.0 && height > 0.0 && width.is_finite() && height.is_finite()) {
        return None;
    }
    let own = match sizing {
        Sizing::Fitted => {
            let rows = height / model.v_stride;
            let rows = whole(rows.max(rows * model.arm() / width));
            (height / (rows * model.v_stride)).min(1.0)
        }
        Sizing::Fixed => 1.0,
    };
    let scale = grown(own, width, height, model);
    let fits = |arm: f32, span: f32| arm * scale <= span * (1.0 + WHOLE);
    let cornered = fits(model.h_center.max(model.pitch - model.h_center), height) && fits(model.arm(), width);
    let smallest = if cornered {
        scale
    } else {
        scale.min(width / model.advance).min(height / model.pitch)
    };
    (smallest * OUTLINE_SIZE_PT >= MIN_FONT_SIZE_PT).then(|| Scale {
        of: scale,
        rows: cells_in(height, model.v_stride * scale),
        cornered,
    })
}

/// `own`, the size an outline's glyphs would have, or what they grow to
/// where its strokes, `width` and `height` apart, would hold more than
/// [`MAX_CELLS`] of them. O(1).
fn grown(own: f32, width: f32, height: f32, model: &StrokeModel) -> f32 {
    let most = MAX_CELLS as f32;
    let capped = (width / (most * model.h_stride)).max(height / (most * model.v_stride));
    own.max(capped).min(MAX_FONT_SIZE_PT / OUTLINE_SIZE_PT)
}

/// How far from a box of `size` an ink can lie and still change the frame
/// round it: move a stroke, or lie under a cell. A stroke stands no further
/// off the box than the outline [stood](StrokeModel::standing), or than its
/// own thickness; an ink moves it from up to twice as far, and is under a
/// cell from up to a cell's length past it, as large as the glyphs of that
/// outline grow. O(1).
pub(crate) fn reach_of(size: Vec2, model: &StrokeModel) -> f32 {
    let half = model.h_half.max(model.v_half);
    let off = model.standing().into_iter().fold(2.0 * half, f32::max);
    let scale = grown(1.0, size.x + 2.0 * off, size.y + 2.0 * off, model);
    off + off.max(model.pitch.max(model.advance) * scale)
}

/// How many cells, each beginning no more than `stride` after the one
/// before it, cover `span`: whole ones, at least one, and no more than
/// [`MAX_CELLS`]. O(1).
fn cells_in(span: f32, stride: f32) -> usize {
    (whole(span / stride) as usize).min(MAX_CELLS)
}

/// The whole number of cells that covers `cells`, at least one, which a
/// rounding error past a whole number, up to [`WHOLE`], does not add one
/// to. O(1).
fn whole(cells: f32) -> f32 {
    (cells - WHOLE).ceil().max(1.0)
}

/// How much of a cell more than a whole number of them is still that
/// number, and so how much longer than its span, of its length, one that
/// is taken to fit it may be.
const WHOLE: f32 = 1e-3;

/// `count` cells `step` long laid from `from` to `to`, their joints alike.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Row {
    /// Where the first begins.
    from: f32,
    /// How long one is.
    step: f32,
    /// How far each begins after the one before it: `step`, less what they
    /// overlap by.
    stride: f32,
    /// How many there are.
    count: usize,
}

impl Row {
    /// `count` cells `step` long spread from `from` to `to`. O(1).
    fn spread(from: f32, to: f32, step: f32, count: usize) -> Row {
        let stride = if count > 1 {
            (to - from - step) / (count - 1) as f32
        } else {
            step
        };
        Row {
            from,
            step,
            stride,
            count,
        }
    }

    /// Where the `k`th begins, moved no further than it takes to lie
    /// within `lo..hi`, or centered on that if it is longer, and how far
    /// that is from its place in the run, where each begins at the end of
    /// the one before it: nothing, for less than a [`TOUCH`]. O(1).
    fn place(&self, k: usize, (lo, hi): (f32, f32)) -> (f32, f32) {
        let own = self.from + k as f32 * self.step;
        let first = lo.min((lo + hi - self.step) * 0.5);
        let at = (self.from + k as f32 * self.stride)
            .min(hi - self.step)
            .max(first);
        if (at - own).abs() < TOUCH {
            (own, 0.0)
        } else {
            (at, at - own)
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
    /// Whether it is drawn: whether it touches none of the inks, and is
    /// not alone between two cells that do.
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
    /// What sets the line's run to it: the run whole, then the offsets of
    /// the cells drawn off their place and a zero fade on those not drawn.
    /// Its overrides name glyphs by cell: each cell's
    /// box-drawing character is shaped as one glyph.
    ///
    /// Cost: one box shaping, under `fonts`.
    pub(crate) fn mutations(&self, fonts: &mut FontSystemLease) -> Vec<GfxMutation> {
        let mut text = String::new();
        for (k, cell) in self.cells.iter().enumerate() {
            if self.upright && k > 0 {
                text.push('\n');
            }
            text.push(cell.glyph);
        }
        let run = run_sized(&text, self.origin, self.size, 1.0, fonts);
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
pub(crate) fn hidden(fonts: &mut FontSystemLease) -> Vec<GfxMutation> {
    let run = run_of("", Vec2::ZERO, 0.0, fonts);
    vec![GfxMutation::RunSet(Box::new(run))]
}

/// Whether two boxes share more than a touch. O(1).
pub(crate) fn overlaps(a: Rect, b: Rect) -> bool {
    a.origin.x < b.max().x - TOUCH
        && b.origin.x < a.max().x - TOUCH
        && a.origin.y < b.max().y - TOUCH
        && b.origin.y < a.max().y - TOUCH
}

/// How far two boxes may share before they are more than touching, and
/// two places be apart before they are two, in canvas units.
const TOUCH: f32 = 1e-3;

/// The four lines — top, bottom, left, right — of an outline on `strokes`
/// in `style`, laid among `inks` — boxes from the strokes' origin, as the
/// strokes are — all at one size ([`Sizing`]), but in an outline with no
/// corners.
///
/// Each edge is its two corners and the cells between them, spread so the
/// corners' strokes fall on the left and the right strokes; each side is the
/// rows between the top corner's arm and the bottom corner's, spread over
/// both arms and each other alike. No cell runs past the outer side of the
/// stroke across it: one a little longer than its span is centered on it, and
/// the two strokes cover what is over. Each inks over the next one's end, or
/// leaves a dash's gap, but where [`MAX_CELLS`] of the largest size do not
/// span the stroke. Between strokes too near for the corners' arms — a long
/// outline whose glyphs [`MAX_CELLS`] has grown past the room its short side
/// leaves them — there are no corners: the edges and the sides run from
/// stroke to stroke, and one shorter than a cell is a single smaller one,
/// thinner than the rest.
///
/// A cell whose stroke would touch one of `inks` is laid and not drawn; a
/// corner, by either of its arms. Each is tested where it is drawn, as
/// thick as its size draws it, and along its stroke is taken to reach half
/// that thickness past its ends, which covers what a box-drawing glyph
/// reaches past its cell to meet the next one. A cell left drawn between
/// two that are not is not drawn either ([`drop_lone`]), a side's end rows
/// having its corners beside them; a corner is not dropped so, nor is an
/// end cell of a line with no corners, which has one neighbor.
///
/// Cost: O(the inks), and O(the cells × the inks within a cell's length of
/// a stroke).
pub(crate) fn lay(strokes: &Strokes, model: &StrokeModel, style: &OutlineStyle, inks: &[Rect]) -> [Line; 4] {
    // A stroke's box, of glyphs laid at `size`.
    let level = |y: f32, from: f32, to: f32, size: f32| {
        let half = model.h_half * size;
        Rect::new(
            Vec2::new(from - half, y - half),
            Vec2::new(to - from + 2.0 * half, 2.0 * half),
        )
    };
    let upright = |x: f32, from: f32, to: f32, size: f32| {
        let half = model.v_half * size;
        Rect::new(
            Vec2::new(x - half, from - half),
            Vec2::new(2.0 * half, to - from + 2.0 * half),
        )
    };
    let Strokes {
        origin,
        top,
        bottom,
        left,
        right,
    } = *strokes;
    let Some(Scale {
        of: scale,
        rows,
        cornered,
    }) = scale_of(strokes, model, style.sizing)
    else {
        return [false, false, true, true].map(|upright| Line {
            origin,
            size: OUTLINE_SIZE_PT,
            cells: Vec::new(),
            upright,
        });
    };
    let (width, height) = (right - left, bottom - top);
    let row = model.pitch * scale;
    // The inks a cell can touch: each cell lies within a cell's length of
    // its own stroke, so one wholly further inside or outside than that is
    // tested once, here, and not against every cell.
    let reach = Vec2::splat(row.max(model.advance * scale));
    let (min, max) = (Vec2::new(left, top), Vec2::new(right, bottom));
    let near: Vec<Rect> = inks
        .iter()
        .copied()
        .filter(|ink| {
            let (lo, hi) = (ink.origin, ink.max());
            let outside = hi.cmplt(min - reach).any() || lo.cmpgt(max + reach).any();
            let inside = lo.cmpgt(min + reach).all() && hi.cmplt(max - reach).all();
            !(outside || inside)
        })
        .collect();
    let clear = |segment: Rect| !near.iter().any(|ink| overlaps(segment, *ink));
    // How far a top corner's arm runs down from its stroke, and a bottom
    // corner's up: together one row.
    let (down, up) = ((model.pitch - model.h_center) * scale, model.h_center * scale);

    // The size and the cells of a line with no corners, from `from` to
    // `to`, its cell and its stride as `model` has them: one cell, smaller,
    // where the line is shorter than one.
    let bare = |(from, to): (f32, f32), cell: f32, stride: f32| {
        let size = scale.min((to - from) / cell);
        let count = if size < scale {
            1
        } else {
            cells_in(to - from, stride * size)
        };
        (size, Row::spread(from, to, cell * size, count))
    };

    let edge_line = |y: f32, [first, last]: [char; 2], arm: (f32, f32)| {
        let (size, row) = if cornered {
            let count = cells_in(width, model.h_stride * scale);
            let cell = model.advance * scale;
            let start = left - model.v_center * scale;
            (scale, Row::spread(start, start + width + cell, cell, count + 1))
        } else {
            bare((left, right), model.advance, model.h_stride)
        };
        let cell = row.step;
        let inner = if cornered { 1..row.count - 1 } else { 0..row.count };
        let cells = (0..row.count).map(|k| {
            if inner.contains(&k) {
                let (from, moved) = row.place(k, (left, right));
                return Cell {
                    glyph: style.horizontal,
                    offset: Vec2::new(moved, 0.0),
                    drawn: clear(level(y, from, from + cell, size)),
                };
            }
            let (at, moved) = row.place(k, (f32::NEG_INFINITY, f32::INFINITY));
            let (glyph, x, from, to) = if k == 0 {
                (first, left, left, at + cell)
            } else {
                (last, right, at, right)
            };
            Cell {
                glyph,
                offset: Vec2::new(moved, 0.0),
                drawn: clear(level(y, from, to, size)) && clear(upright(x, arm.0, arm.1, size)),
            }
        });
        Line {
            origin: origin + Vec2::new(row.from, y - model.h_center * size),
            size: OUTLINE_SIZE_PT * size,
            cells: cells.collect(),
            upright: false,
        }
    };
    let side_line = |x: f32| {
        let (size, laid) = if cornered {
            // The rows the arms leave, and what they all run past the
            // height, shared by the joints between them and the two with
            // the arms: no less than its stride is short of a row.
            let lap = (rows as f32 * row - height) / rows as f32;
            (
                scale,
                Row::spread(top + down - lap, bottom - up + lap, row, rows - 1),
            )
        } else {
            bare((top, bottom), model.pitch, model.v_stride)
        };
        let cells = (0..laid.count).map(|k| {
            let (at, moved) = laid.place(k, (top, bottom));
            Cell {
                glyph: style.vertical,
                offset: Vec2::new(0.0, moved),
                drawn: clear(upright(x, at, at + laid.step, size)),
            }
        });
        Line {
            origin: origin + Vec2::new(x - model.v_center * size, laid.from),
            size: OUTLINE_SIZE_PT * size,
            cells: cells.collect(),
            upright: true,
        }
    };
    let [top_left, top_right, bottom_left, bottom_right] = style.corners;
    let mut lines = [
        edge_line(top, [top_left, top_right], (top, top + down)),
        edge_line(bottom, [bottom_left, bottom_right], (bottom - up, bottom)),
        side_line(left),
        side_line(right),
    ];
    if cornered {
        let last = lines[0].cells.len() - 1;
        let corners = [0, last].map(|end| [0, 1].map(|edge: usize| lines[edge].cells[end].drawn));
        let [above, below, left_side, right_side] = &mut lines;
        for edge in [above, below] {
            let ends = [edge.cells[0].drawn, edge.cells[last].drawn];
            drop_lone(&mut edge.cells[1..last], ends);
        }
        drop_lone(&mut left_side.cells, corners[0]);
        drop_lone(&mut right_side.cells, corners[1]);
    } else {
        for line in &mut lines {
            drop_lone(&mut line.cells, [true; 2]);
        }
    }
    lines
}

/// Leave undrawn every one of `cells` that stands alone: drawn, with
/// neither of its neighbors drawn as they were laid. `ends` is whether
/// the corners before the first and after the last are drawn, and `true`
/// where there are none. O(the cells).
fn drop_lone(cells: &mut [Cell], ends: [bool; 2]) {
    let mut before = ends[0];
    for k in 0..cells.len() {
        let drawn = cells[k].drawn;
        let after = cells.get(k + 1).map_or(ends[1], |cell| cell.drawn);
        cells[k].drawn = drawn && (before || after);
        before = drawn;
    }
}

/// One box run of `text` at `origin`, in the selection's cyan, which is
/// opaque: where an outline's glyphs overlap, only the pixels a stroke
/// covers in part, along its sides, are drawn brighter.
pub(crate) fn run_of(text: &str, origin: Vec2, opacity: f32, fonts: &mut FontSystemLease) -> GlyphRunData {
    run_sized(text, origin, OUTLINE_SIZE_PT, opacity, fonts)
}

/// [`run_of`] at `size` points.
fn run_sized(text: &str, origin: Vec2, size: f32, opacity: f32, fonts: &mut FontSystemLease) -> GlyphRunData {
    let style = ResolvedText {
        font: baumhard::document::values::FontRef::DEFAULT,
        size: FontSize::Pt(clamp_font_size_pt(size)),
        color: SELECTION_HIGHLIGHT,
        weight: Weight::NORMAL,
        italic: false,
    };
    let spans = [FlowSpan {
        text,
        style: &style,
        link: None,
    }];
    let shaped = shape_box(&spans, None, Align::Left, fonts);
    #[cfg(test)]
    baumhard::util::test_faces::hold_buffer(&shaped.buffer, fonts.fonts());
    GlyphRunData::new(
        RunShape::Box(Arc::new(shaped)),
        origin,
        GlyphOverrides::none(),
        opacity,
        None,
    )
    .expect("a run with no overrides is always built")
}
