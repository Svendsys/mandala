// SPDX-License-Identifier: MPL-2.0

//! Placement: upright glyphs positioned along a path (design §6.2, D9),
//! and the fit modes that decide what happens when text and path differ
//! in length (§6.4, D10).
//!
//! **Glyphs are never rotated.** A curve is made by where glyphs sit,
//! the way ASCII art makes one. The unit of placement is the **grapheme
//! cluster** (ruling R9.1): a letter with its combining marks, a ZWJ
//! sequence, whatever reads as one character. A cluster of summed
//! advance `w` and line height `h` placed at distance `s` along the path
//! occupies a step `|cos θ|·w + |sin θ|·h`: along a horizontal stretch
//! clusters sit side by side, along a vertical one they stack a line
//! apart, and on a curve the two blend. θ is the direction of the
//! **chord** the step spans, from `p(s)` to `p(s + step)` (ruling R9.2),
//! so the step turns continuously through a sharp corner instead of
//! jumping; on a straight stretch, and on a circular arc at the step's
//! middle, it is the direction of travel. The step depends on θ and θ on
//! the step, so it is resolved in a bounded number of rounds.
//!
//! The cluster's box, `w × h`, is centered on the path half a step on —
//! on a closed path pushed outward by half its extent along the chord's
//! outward normal, `|n.x|·w/2 + |n.y|·h/2`, so text sits on the outline
//! rather than across it — and every glyph of the cluster sits in that
//! box at its pen position from the shaped line, so a mark never leaves
//! its base. The next cluster starts a step (plus any spacing) later.
//!
//! **An ornament steps by its ink** (#291, ruling R31). A flow with no
//! letter or digit — `✦ · `, `·:·`, `~` — has nothing to read in a line
//! height, and a line-high box would part its glyphs further wherever
//! the path runs steep than where it runs level. Its glyphs are boxed by
//! their ink instead ([`GlyphMetrics::ink`]): a glyph's step is its ink
//! box's extent along the chord plus its side bearings, `advance − ink
//! width`, which do not turn with the path, and its ink box is centered
//! on the path its left bearing into the step (pushed outward on a
//! closed path by the support of the ellipse its ink box bounds). A
//! space has no ink and steps its advance. Each glyph after the first is
//! then set where its ink box is as far from the last one's as a line
//! would set them, which is where its step put it where the path runs
//! straight, and not where it turns: round a corner, and across a
//! ring's seam. So two glyphs' inks are as far apart wherever the path
//! runs — as far as the font sets them on a line, plus the spacing.
//!
//! **Cuts keep the start of the text as it is read** (ruling R9.4). When
//! text is longer than its path, what is kept is the longest prefix in
//! reading order — the order of the text, which for mixed text is not the
//! visual order its glyphs are listed in — and the kept clusters are laid
//! as the text is.
//!
//! **A text written right to left is laid as its mirror image**
//! (#430, ruling B65.1; [`leftward`]): read from its start and laid along
//! the path's mirror image as one written left to right is, then turned
//! about. All that follows here is said of a text written left to right.
//!
//! **A frame's text is two lines** (#291, ruling R27; [`lines`]). A ring
//! whose fit mode is `Once`, `Spread` or `Fit` holds text, and is set over
//! the top of its outline and along the bottom, each line reading left to
//! right on the level part of its half, the steep sides clear; `start`
//! and `direction` do not apply to it. A line's clusters are spaced by
//! their advances measured horizontally (ruling R28), not by the box
//! extent above.
//!
//! **Letters that repeat are laid by the pair** (#425, ruling B63.1;
//! `halves/letters.rs`): round a frame as the two lines of a text frame
//! are, along a connector or a link as one, every two neighbors' inks one
//! gap apart, words and copies whole. `start` and `direction` do not apply
//! to such a ring either. A `Repeat` of marks — no letter or digit in it —
//! is placed as it is walked, on every path. What follows places the
//! rest: `Once`, `Spread` and `Fit` along a connector or a link.
//!
//! **Every stretch reads left to right or top to bottom** (the readable
//! rule, #291, rulings R25, R25.1 and R26). Glyphs are never rotated, so
//! text walked in its own order along a path that runs leftward would
//! read backward, and along one that runs upward bottom to top.
//! Placement is therefore two phases:
//!
//! 1. **The walk** — the fit mode, as above — decides which clusters are
//!    placed and where along the path each one's step starts. The path
//!    splits into **stretches**, each a maximal run of steps of one
//!    [`Travel`], classed by its dominant direction: rightward
//!    (`cos θ > ε`), leftward (`cos θ < −ε`), or downward or upward (`y`
//!    grows downward), with ε = cos 45° ([`VERTICAL_EPSILON`]). A run of
//!    steep steps is a stretch of its own only when it is clearly entered
//!    ([`VERTICAL_MIN_LINES`]); a turn through vertical shorter than that
//!    joins the stretches on either side, split where it passes plumb.
//!    A cluster belongs to the stretch its step is in — but a word a
//!    boundary would tear is moved whole into one of the two stretches
//!    (ruling R26): torn next to a reversed stretch, its head and its
//!    tail would land at the two ends of it.
//! 2. **The lay** lays the same clusters forward along the path in
//!    **reading order**: stretch after stretch, each leftward and upward
//!    stretch's clusters last to first, so that stretch reads left to
//!    right, or top to bottom. Each stretch keeps to the part of the path
//!    it held in the walk; one that needs more room — reversed, a wide
//!    glyph moved onto a vertical part steps the line height, not its
//!    advance, and a moved word takes room too — borrows it from a
//!    neighbor read the same way, where it still reads forward. Its
//!    spacing is solved within its part: `Spread` and `Fit` end where the
//!    walk ended, `Once` keeps its spacing where it fits.
//!    Text that ends short of the path keeps its last stretch to where
//!    the path runs on that stretch's way ([`PathWalk::runs_on`]): past a
//!    turn, its clusters would read backward.
//!    Where the stretches cannot each keep to their parts, they are laid
//!    on one from the next with one spacing (ruling R25). The gap never
//!    goes below zero; where even no gap passes the end, the placement is
//!    cut — whole filler copies first, the text last —
//!    and `Fit` measures text as read, every word whole and no stretch
//!    running on into one read the other way, when it chooses its scale,
//!    so it cuts only at `min`.
//!
//! A path that goes round reads like a seal: the top left to right, the right
//! side top to bottom, the bottom left to right, the left side top to
//! bottom. [`PlacedRun::glyphs`] keeps the walk's order, so every index
//! into a placement still names the glyph it named.
//!
//! A run is placed once and re-placed at will: placement reads the
//! run's [`GlyphMetrics`] and never its text, so moving a node re-places
//! its flows without reshaping. Only two modes shape anything, through
//! the font system they are handed: `Fit`, which rescales the run, and
//! `Once` with a filler, which appends the filler; both return the run
//! their placement refers to (ruling R6).

use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::ops::Range;

use glam::Vec2;
use rustc_hash::FxHashMap;

use crate::document::element::DirectionalGlyphs;
use crate::document::resolve::{ResolvedRing, ResolvedText};
use crate::document::values::{Direction, FitMode, LineSpan, Rgba, StartPoint};
use crate::flow::curve::Curve;
use crate::flow::leftward;
use crate::flow::outline::{Outline, Rect};
use crate::flow::path::ArcPath;
use crate::flow::shape::{reshape, GlyphMetrics, Ink, ShapedRun, FILLER_SPAN};
use crate::flow::span::{point_size, LINE_HEIGHT_FACTOR};
use crate::font::fonts::{clamp_font_metric, FontSystemLease, MIN_FONT_SIZE_PT};
use crate::font::FontSystem;

pub use pitch::{pattern_gap, place_pitched, PathEnd};

pub(crate) mod clear;
pub(crate) mod directional;
pub(crate) mod halves;
mod lines;
pub(crate) mod pitch;
pub(crate) mod ring;
pub(crate) use lines::{frame_halves, place_lines};
use ring::{RingLoss, RingWork};

/// The most steps [`PathWalk::runs_on`] probes past a text's end to find
/// where the path stops running the last stretch's way: a path that long
/// in line heights is followed no further, and the last stretch's part
/// ends there.
pub(crate) const MAX_RUN_ON_STEPS: usize = 1 << 16;

/// The step the walk's box rule (#239 §5 step 2, ruling R9.2) takes for
/// a `w × h` cluster from `s` along `path`, and its direction: the test
/// seam for that rule at a sharp corner, which only a closed outline has.
pub(crate) fn box_step(path: &ArcPath, s: f32, w: f32, h: f32) -> (f32, Vec2) {
    let walk = PathWalk {
        path,
        memo: None,
        work: None,
        line_height: h,
        outward: false,
        limit: path.length(),
        level: false,
        ornament: false,
        baseline: 0.0,
        pins: &[],
    };
    walk.step(s, w, h)
}

/// The rounds of bisection [`PathWalk::ink_distance_at`] takes to set an
/// ornament's glyph its distance from the last: a bracket some points
/// long closes to a few millionths of a point.
const INK_ROUNDS: usize = 24;

/// The most strides [`PathWalk::ink_distance_at`] takes past where it
/// first tries to set a glyph, looking for where its ink is far enough
/// from the last: a path that bends back on itself further than that is
/// not followed, and the glyph is set where the last stride ended.
const INK_STRIDES: usize = 64;

/// The rounds [`PathWalk::ink_gap_at`] takes to bring the gap between two
/// inks to what is owed, each solving the distance between their centers
/// that leaves the gap the last round's left.
const INK_TURNS: usize = 12;

/// How near the gap the box rule leaves between two inks must be to the
/// gap owed for [`PathWalk::ink_gap_at`] to keep it, in points.
pub(crate) const INK_TOLERANCE: f32 = 1e-3;

/// The rounds of Newton's method [`PathWalk::level_len`] takes.
pub(crate) const LEVEL_ROUNDS: usize = 4;

/// The most glyphs one placement — one path's flow — places (ruling R6,
/// reading 9; ruling R41: 65,536, chosen by the owner). Text, repeat
/// copies, fillers and a frame's sides all count against it. A flow on a
/// path long enough to need more stops here and reports
/// [`PlacedRun::truncated`].
pub const MAX_PLACED_GLYPHS: usize = 1 << 16;

/// The most glyphs a connector's or a link's body is laid with
/// (#316): a line whose body needs more is drawn at its two ends alone (#421),
/// and its lay stops here. The longest line of a shipped map takes 7,329.
pub const MAX_LINE_GLYPHS: usize = 1 << 14;

/// The most glyphs a walk lays but a ring's, which has a cap of its own
/// ([`RingWork::cap`]): [`MAX_PLACED_GLYPHS`] — in a test, the frame's
/// cap seam's (`halves::CAP_OVERRIDE`), so that a short text reaches it.
fn placed_cap() -> usize {
    #[cfg(test)]
    if let Some(cap) = halves::CAP_OVERRIDE.with(Cell::get) {
        return cap;
    }
    MAX_PLACED_GLYPHS
}

/// How far inside its end condition a solved spacing lands: `Spread`
/// and `Fit` end their last cluster's step within this of the path's
/// length, and never past it.
const SOLVE_TOLERANCE: f32 = 0.05;

/// The most rounds the spacing solver takes. Each solver is bounded, so
/// no placement loops unbounded on an interactive path.
const SOLVE_ROUNDS: usize = 48;

/// The most rounds `Fit` takes to shrink its scale until the text fits.
const FIT_ROUNDS: usize = 16;

/// The most rounds [`fit_to`]'s bracket takes once the shrink has run
/// (ruling B18.1 §10): enough to close on a scale within
/// [`BRACKET_TOLERANCE`] of the largest that fits, from a bracket up to
/// `2¹⁴` times the window's least wide: 24 halvings leave it `2⁻¹⁰` of
/// that least, a thousandth.
const BRACKET_ROUNDS: usize = 24;

#[cfg(test)]
thread_local! {
    /// Test seams (#313, ruling B18.1 §10.2): the rounds [`fit_to`]'s
    /// shrink runs in place of [`FIT_ROUNDS`], and its bracket in place of
    /// [`BRACKET_ROUNDS`], so that a test can make them run out. Only in a
    /// test build; a test sets them through `with_seam`, which clears them.
    pub(crate) static FIT_ROUNDS_OVERRIDE: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    pub(crate) static BRACKET_ROUNDS_OVERRIDE: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    /// Test record (#313, ruling B18.1 §10.5): the scale at which the
    /// last `Fit` solved on this thread had its shrink lay the run whole
    /// before its bracket began, `None` where the bracket did not begin
    /// from a whole round. Cleared as each solve begins.
    pub(crate) static SHRINK_FIT: std::cell::Cell<Option<f32>> = const { std::cell::Cell::new(None) };
}

/// The rounds [`fit_to`] runs at most, its shrink's and its bracket's:
/// [`FIT_ROUNDS`] and [`BRACKET_ROUNDS`], or a test's.
fn fit_rounds() -> (usize, usize) {
    let rounds = (FIT_ROUNDS, BRACKET_ROUNDS);
    #[cfg(test)]
    let rounds = (
        FIT_ROUNDS_OVERRIDE.with(std::cell::Cell::get).unwrap_or(rounds.0),
        BRACKET_ROUNDS_OVERRIDE
            .with(std::cell::Cell::get)
            .unwrap_or(rounds.1),
    );
    rounds
}

/// The chord rounds that resolve a step after its seed (ruling R9.2).
const CHORD_ROUNDS: usize = 2;

/// ε of the readable rule (#291, ruling R26): a step whose direction θ
/// has `|cos θ| ≤ ε` is steep — at least 45° from level — and so is read
/// as vertical; any shallower step is rightward or leftward. Each step
/// is classed by its dominant direction, so the steep sides of a circle
/// or an ellipse read top to bottom like a rectangle's, and a connector
/// steeper than 45° reads top to bottom too. (A smaller ε, 2° at first,
/// left a curve's steep ends in its horizontal stretches, where text read
/// bottom to top.)
pub(crate) const VERTICAL_EPSILON: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// The hysteresis of the readable rule (#291), in line heights: a run of
/// steep steps is a vertical stretch of its own only when it spans at
/// least this much of the path (or is the whole placement). A shorter
/// one — a tight turn through vertical, the tip of a flat ellipse, a
/// small rounded corner between two level sides — stays with the
/// horizontal stretches around it, so the turn makes no stretch of a
/// glyph or two; a side three lines long reads as a column.
pub(crate) const VERTICAL_MIN_LINES: f32 = 3.0;

/// One glyph placed: which glyph of the run, and where its box's
/// top-left corner sits on the canvas.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct PlacedGlyph {
    /// An index into the run's [`ShapedRun::glyphs`] (and its
    /// [`ShapedRun::layout_glyphs`]). Repeated text reuses indices.
    pub glyph: u32,
    /// The top-left corner of the glyph's `advance × line_height` box.
    /// The glyph is drawn upright in it, its baseline
    /// [`ShapedRun::baseline`] below this corner. Glyphs of one grapheme
    /// cluster share the cluster's box, each at its pen position in it.
    /// (An ornament's box is placed by its ink, ruling R31: the box is
    /// where that puts it, not centered on the path.)
    pub pos: Vec2,
}

/// A run placed along a path or at a point.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlacedRun {
    /// The placed glyphs: the clusters in the order the walk took them
    /// from the run — as the run lists them, its visual order, or for a
    /// text written right to left as it is read (#430), copy after copy —
    /// each cluster's glyphs in visual order. On a stretch placed reversed
    /// (the readable rule) the positions run against this order along
    /// the path; the order itself, and so every index into it (a run's
    /// overrides, a hit test), is the text's.
    pub glyphs: Vec<PlacedGlyph>,
    /// Whether the flow's text could not be placed whole even once: it
    /// was cut to the longest reading-order prefix that fits, or
    /// placement stopped at [`MAX_PLACED_GLYPHS`]. A `Repeat` of ornaments
    /// whose last copy is cut, a line of repeated letters that ends with a
    /// part of one, or a filler that stops short of the end, is the mode
    /// working, not a truncation.
    pub truncated: bool,
    /// How far outside the outline it was given a `repeat` ring was laid,
    /// so that every ink clears it, in points — nothing for one of letters,
    /// whose lines lie on the outline as a text ring's (ruling B52.2,
    /// `flow/place/clear.rs`): what the ring takes besides its line height.
    /// 0 for every other placement.
    pub pushed: f32,
    /// How far outside the curve it is laid along the middles of a
    /// `repeat` ring's largest ornaments stand, whose inks stand on it:
    /// `x`, half the width of the widest, over its left and right sides;
    /// `y`, half the height of the tallest, over its top and bottom. Of all
    /// its pattern's, not of those that come to a side; of a directional
    /// ring, `x` of its vertical text's and `y` of its level one's. The line
    /// through them is the one a path's end over a hole in the ring stands
    /// on (ruling V1-B49.3). 0 for every other placement: a ring of letters
    /// or of two lines has its glyphs' middles on its curve.
    pub beads: Vec2,
}

/// How a frame's ring is laid, besides its fit (#291, rulings R32, R33,
/// R33.1, R31): the resolved ring's `span`, `sides` and `spacing`.
#[derive(Clone, Debug, PartialEq)]
pub struct RingLayout {
    /// How much of its half each line of a two-line ring covers: from
    /// its natural width ([`LineSpan::NATURAL`]) to its whole half
    /// ([`LineSpan::WHOLE`], the built-in). A `repeat` ring ignores it, one
    /// of letters too: its two lines are whole.
    pub span: LineSpan,
    /// The ornament closing what a two-line ring's lines leave uncovered
    /// round its junctions: its text and its color. `None` leaves those
    /// parts empty. A `repeat` ring ignores it.
    pub sides: Option<(String, Rgba)>,
    /// A `repeat` ring's extra space between steps, canvas units (ruling
    /// R31): `0.0` sets the ornament's copies as far apart as the font
    /// and the ring's slack do, and a letter ring's letters as near the
    /// font's own gap as whole copies come. A ring in another mode ignores it.
    pub spacing: f32,
    /// What a `repeat` ring lays where its outline runs steep and where
    /// it turns (#324, `format/schema.md` "Directional ring"): neither set, it is a ring of its
    /// text alone. A two-line ring ignores it.
    pub directional: DirectionalGlyphs,
}

impl RingLayout {
    /// The built-in layout: each line over its whole half, no sides, no
    /// extra spacing.
    pub fn whole() -> Self {
        RingLayout {
            span: LineSpan::WHOLE,
            sides: None,
            spacing: 0.0,
            directional: DirectionalGlyphs::default(),
        }
    }

    /// Each line at its natural width — its font's own gap, centered on
    /// its half's apex — no sides, no extra spacing.
    pub fn natural() -> Self {
        RingLayout {
            span: LineSpan::NATURAL,
            ..RingLayout::whole()
        }
    }

    /// The layout a resolved ring says: its span, its sides' text and
    /// color, its spacing, its glyphs by direction. O(1), and a clone of
    /// their texts.
    pub fn of(ring: &ResolvedRing) -> Self {
        RingLayout {
            span: ring.span,
            sides: ring.sides.as_ref().map(|s| (s.content.clone(), s.color)),
            spacing: ring.spacing,
            directional: ring.directional.clone(),
        }
    }
}

impl Default for RingLayout {
    fn default() -> Self {
        RingLayout::whole()
    }
}

/// The tolerance a float compare against the path's length allows, so
/// that a cluster ending exactly at the end is not cut by rounding: a
/// thousandth of a point, or a millionth of the path, whichever is
/// larger.
fn end_slack(length: f32) -> f32 {
    (length * 1e-6).max(1e-3)
}

/// A grapheme cluster of a run: the unit placement steps, cuts and
/// spaces (ruling R9.1).
#[derive(Clone, Debug)]
pub(in crate::flow) struct Cluster {
    /// Its glyphs, as indices into the run's glyphs, in visual order.
    pub(in crate::flow) glyphs: Range<usize>,
    /// The sum of its glyphs' advances: its box's width.
    pub(in crate::flow) advance: f32,
    /// The leftmost pen position of its glyphs in the shaped line: each
    /// glyph sits that far into the box from its own pen position.
    pub(in crate::flow) left: f32,
    /// Where it starts in reading order: the span and span byte of its
    /// first character.
    reading: (usize, usize),
    /// Whether the text may be parted before it without tearing a word
    /// ([`GlyphMetrics::word_break`] of its first glyph).
    word_break: bool,
    /// Whether it is whitespace ([`GlyphMetrics::blank`]).
    pub(in crate::flow) blank: bool,
    /// How deep it is nested in text of the other direction
    /// ([`GlyphMetrics::turn`]).
    turn: u8,
    /// Whether any of its glyphs is a letter or a digit
    /// ([`GlyphMetrics::letter`]).
    letter: bool,
    /// Whether it is the space laid for a line break
    /// ([`GlyphMetrics::line_break`]).
    line_break: bool,
    /// Its glyphs' ink as one box, in its box's coordinates: `x` from
    /// its left edge, `y` from the baseline ([`cluster_ink`]). `None`
    /// where no glyph has any measured (text; a space).
    pub(in crate::flow) ink: Option<Ink>,
}

/// The ink of `cluster`'s glyphs as one box, in the cluster's box
/// coordinates — `x` from its left edge, `y` from the baseline — with
/// each glyph `factor(glyph)` times the size it was shaped at: its ink
/// scaled by that about its pen, and its pen's distance into the box
/// too, as a reshape would set it. `None` where no glyph has ink
/// ([`GlyphMetrics::ink`]).
///
/// Cost: O(the cluster's glyphs).
fn cluster_ink(
    glyphs: &[GlyphMetrics],
    cluster: &Cluster,
    factor: impl Fn(&GlyphMetrics) -> f32,
) -> Option<Ink> {
    glyphs[cluster.glyphs.clone()]
        .iter()
        .filter_map(|glyph| {
            let f = factor(glyph);
            let pen = Vec2::new((glyph.x - cluster.left) * f, 0.0);
            glyph.ink.map(|ink| Ink {
                min: pen + ink.min * f,
                max: pen + ink.max * f,
            })
        })
        .reduce(|a, b| Ink {
            min: a.min.min(b.min),
            max: a.max.max(b.max),
        })
}

/// The clusters of `glyphs[range]`, in visual order: a cluster begins
/// at every glyph marked [`GlyphMetrics::grapheme_start`] (and at the
/// range's first glyph).
///
/// Cost: O(glyphs); one `Vec` entry per cluster.
pub(in crate::flow) fn clusters_of(glyphs: &[GlyphMetrics], range: Range<usize>) -> Vec<Cluster> {
    let mut clusters: Vec<Cluster> = Vec::new();
    for index in range {
        let glyph = &glyphs[index];
        let reading = (glyph.span, glyph.bytes.start);
        match clusters.last_mut() {
            Some(cluster) if !glyph.grapheme_start && cluster.glyphs.end == index => {
                cluster.glyphs.end = index + 1;
                cluster.advance += glyph.advance;
                cluster.left = cluster.left.min(glyph.x);
                cluster.reading = cluster.reading.min(reading);
                cluster.letter |= glyph.letter;
            }
            _ => clusters.push(Cluster {
                glyphs: index..index + 1,
                advance: glyph.advance,
                left: glyph.x,
                reading,
                word_break: glyph.word_break,
                blank: glyph.blank,
                turn: glyph.turn,
                letter: glyph.letter,
                line_break: glyph.line_break,
                ink: None,
            }),
        }
    }
    for cluster in &mut clusters {
        cluster.ink = cluster_ink(glyphs, cluster, |_| 1.0);
    }
    clusters
}

/// How far apart two boxes are, `apart` across each axis: the distance
/// between their corners, the length of `apart`. Taken in `f32`, whose
/// squares a length past the square root of the largest `f32` does not
/// have: such a length, of an `apart` that is finite, is taken in `f64`.
/// One measure for the pitched lay's gaps and a frame's ([`pitch`],
/// [`halves`]).
///
/// No two points of a path placement lays are that far apart
/// ([`MAX_PATH_LENGTH`](crate::flow::MAX_PATH_LENGTH), #363): what is,
/// lies off the path. A pitched lay reaches it — its inks lie back off
/// the path's ends as far as its ends' boxes do, and its solves try an
/// ink a whole gap on, at a spacing past that root. A frame's inks lie
/// along its outline, their boxes no further apart than it is across, and
/// there only the pairwise rule's model of a straight path (`along`)
/// reaches it, stepping on past the outline, where an infinite distance
/// would read as far, as the longer finite one does: no frame is laid
/// otherwise for it, and its rule measures by this so that every corner
/// distance has one measure. Where a length that is not finite is a
/// site's own signal — the closed form's root and the model's
/// (`line_root`, `model_root`), which then give way to the rule read from
/// the path — it stays one.
fn corner_distance(apart: Vec2) -> f32 {
    let length = apart.length();
    if length.is_finite() || !apart.is_finite() {
        length
    } else {
        f64::from(apart.x).hypot(f64::from(apart.y)) as f32
    }
}

/// The gap between two boxes, signed, from how far they are parted along
/// each axis (`apart`, below 0 where they overlap in it): how far apart
/// they are where they are apart, and less than 0 by the least they
/// overlap by where they overlap. Continuous in `apart`.
fn signed_gap(apart: Vec2) -> f32 {
    if apart.x > 0.0 || apart.y > 0.0 {
        corner_distance(apart.max(Vec2::ZERO))
    } else {
        apart.max_element()
    }
}

/// How far, and which way, the center of an ellipse of semi-axes `half`
/// lies from where it touches, from outside, a line whose outward normal
/// is `normal` (a unit vector): the ellipse's support point along
/// `normal`. On an axis it is the semi-axis, as a box's half-extent would
/// be; between, it turns with the normal, never further out along an
/// axis than the box — so a center pushed by it off a convex outline
/// traces a convex path round a sharp corner, where a box's own reach
/// would swing it out past its side and back.
fn support(normal: Vec2, half: Vec2) -> Vec2 {
    let stretched = normal * half * half;
    let reach = (normal * half).length();
    if reach > 0.0 {
        stretched / reach
    } else {
        Vec2::ZERO
    }
}

/// The most two boxes of `a` and `b` overlap by, as [`signed_gap`] reads
/// it: the least side of either.
fn least_extent(a: Vec2, b: Vec2) -> f32 {
    a.min(b).min_element()
}

/// What a cluster takes up of the path: what its step, and where it is
/// set, are measured from.
#[derive(Copy, Clone, Debug)]
enum Body {
    /// Its `w × h` box: its advance by the line height (#239 §5, ruling
    /// R9.2).
    Boxed { w: f32, h: f32 },
    /// An ornament's glyph, by its ink (ruling R31): its advance, and its
    /// ink box in its box's coordinates. A space's ink is a point at its
    /// middle on the baseline.
    Inked { advance: f32, ink: Ink },
}

/// One cluster as the walk laid it: what the readable rule (#291)
/// classifies and, on a backward stretch, places again.
#[derive(Copy, Clone, Debug)]
struct Stepped {
    /// Its glyphs in the placement: `glyphs[first..end]`.
    first: usize,
    end: usize,
    /// Where its step starts along the path, and the step's length.
    s: f32,
    step: f32,
    /// The direction the step was taken in: its chord.
    dir: Vec2,
    /// Its box's width.
    advance: f32,
    /// Its box's top-left corner, as laid.
    corner: Vec2,
    /// Where it starts in reading order ([`Cluster::reading`]).
    reading: (usize, usize),
    /// [`Cluster::word_break`].
    word_break: bool,
    /// [`Cluster::blank`].
    blank: bool,
    /// [`Cluster::turn`].
    turn: u8,
    /// [`Cluster::letter`].
    letter: bool,
}

/// A placement being built: the glyphs, the step each cluster took, and
/// what an ornament's walk remembers of the ink it set last.
#[derive(Default)]
struct Laying {
    glyphs: Vec<PlacedGlyph>,
    steps: Vec<Stepped>,
    trail: Trail,
}

/// How much of a [`Laying`] has been laid, to
/// [`truncate`](Laying::truncate) back to.
#[derive(Copy, Clone)]
struct Mark {
    glyphs: usize,
    steps: usize,
    trail: Trail,
}

impl Laying {
    fn with_capacity(glyphs: usize) -> Self {
        Laying {
            glyphs: Vec::with_capacity(glyphs),
            steps: Vec::new(),
            trail: Trail::default(),
        }
    }

    /// How much has been laid, to [`truncate`](Self::truncate) back to.
    fn mark(&self) -> Mark {
        Mark {
            glyphs: self.glyphs.len(),
            steps: self.steps.len(),
            trail: self.trail,
        }
    }

    fn truncate(&mut self, mark: Mark) {
        self.glyphs.truncate(mark.glyphs);
        self.steps.truncate(mark.steps);
        self.trail = mark.trail;
    }

    /// Whether the copy laid since `mark`, from `s` and ending at `next`,
    /// moved on along the path: one that does not would repeat forever.
    /// Round a bend a mark's step may end no further on than it began, its
    /// ink set further along all the same (ruling B52.2).
    fn moved_on(&self, mark: &Mark, s: f32, next: f32) -> bool {
        let center = |trail: &Trail| trail.last.map(|(_, _, center)| center);
        next > s || center(&self.trail) > center(&mark.trail)
    }
}

/// What an ornament's walk remembers of the ink it set last (ruling R31):
/// where the next glyph's ink must keep from.
#[derive(Copy, Clone, Debug, Default)]
struct Trail {
    /// The last glyph's ink on the canvas — its center, and half its
    /// size — and where along the path its center was set. `None` before
    /// the first.
    last: Option<(Vec2, Vec2, f32)>,
    /// How many inks it set before the next.
    set: usize,
    /// How far the next glyph's ink is owed from it, but for the next
    /// glyph's own left bearing: as far as a line would set them — its
    /// right bearing, every space's advance and every gap between steps
    /// since.
    owed: f32,
    /// What of that is the gaps between steps: the rest is what a plain
    /// row, with nothing between its steps, sets the two inks apart by.
    spaced: f32,
}

impl Trail {
    /// Another gap between two steps.
    fn space(&mut self, gap: f32) {
        self.owed += gap;
        self.spaced += gap;
    }
}

/// The gap a ring or an open path keeps between two inks, their centers
/// `between` apart, their boxes `boxes` apart ([`signed_gap`]) and as wide
/// together as twice `across`; what it is held to is `owed`. Box to box,
/// but of two that touch in a plain row — `row`, the gap a row leaves
/// them, is none — a beat (ruling B52.5): they are as far from center to
/// center as in a row that sets them `owed` apart, whichever way the path
/// runs, but never nearer than where their boxes touch as they do in the
/// row. So a `─` is a line along a level stretch and rungs down an upright
/// one, and tall marks do not climb over each other. A ring sets one of two
/// unlike marks `rise` further out than the other
/// ([`PathWalk::rise_at`]): the row it holds them to has its centers as
/// far off one line, or the rise would pay for the gap. What draws the
/// marks of a ring nearer than a row does draws both.
///
/// Grows as the two move apart.
fn kept_gap(boxes: f32, between: Vec2, (across, rise): (f32, f32), owed: f32, row: f32) -> f32 {
    if row > INK_TOLERANCE {
        return boxes;
    }
    let level = across + owed;
    let slant = Vec2::new(level, rise).length() - level.abs();
    (corner_distance(between) - slant - across).min(boxes + (owed - row).max(0.0))
}

/// Where a cluster was walked to ([`PathWalk::advance`]).
#[derive(Copy, Clone, Debug)]
struct Taken {
    /// Where its step starts along the path, and the step's length.
    s: f32,
    step: f32,
    /// The direction the step was taken in: its chord.
    dir: Vec2,
    /// For an ornament's cluster, where along the path its ink's center
    /// is set.
    center: Option<f32>,
}

/// Which way a stretch of the path runs, by the direction θ of its steps
/// (#291). `y` grows downward.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Travel {
    Rightward,
    Leftward,
    Downward,
    Upward,
}

impl Travel {
    /// Whether a stretch so running is placed reversed: from its far end
    /// back toward its near end, so it reads left to right or top to
    /// bottom.
    pub(crate) fn is_backward(self) -> bool {
        matches!(self, Travel::Leftward | Travel::Upward)
    }
}

/// What a placement did, for a test to hold its result against: the
/// walk's positions before any stretch was reversed, and the stretches.
#[derive(Clone, Debug, Default)]
pub(crate) struct Trace {
    /// Only what the lay reports of itself is asked for — its work and
    /// [`ring`](Self::ring) — and not its glyphs, which are not copied:
    /// what a line's lay is judged by in every build (#316).
    pub(crate) loss_only: bool,
    /// The placement as walked: the same glyphs, in the same order, as
    /// the result, at the positions step 1 gave them.
    pub(crate) walked: Vec<PlacedGlyph>,
    /// The direction each laid cluster's step was taken in, in order.
    pub(crate) chords: Vec<Vec2>,
    /// The stretches as laid, every boundary moved to a word break.
    pub(crate) stretches: Vec<TracedStretch>,
    /// Each stretch's glyphs as the walk classified them, before any
    /// boundary was moved to a word break: where words were torn.
    pub(crate) walked_stretches: Vec<Range<usize>>,
    /// A text frame's lines (ruling R27): none for a path walked whole.
    pub(crate) lines: Vec<TracedLine>,
    /// Each cluster's step as laid, in the order laid: where it starts
    /// along the path (along its half, for a text frame's line) and how
    /// long it is.
    pub(crate) laid: Vec<(f32, f32)>,
    /// For a text frame, the half each of [`laid`](Self::laid)'s steps is
    /// on, 0 the top and 1 the bottom; empty for a path walked whole.
    pub(crate) laid_on: Vec<usize>,
    /// For a text frame, what its last resorts left unheld (ruling
    /// R35.2): empty when its halves hold it.
    pub(crate) unheld: Unheld,
    /// For a text frame, the arcs of its side ornament that kept copies
    /// (#362): one a junction where it has two lines, one round both where
    /// it has one.
    pub(crate) side_arcs: usize,
    /// For a text frame, the halves whose lines were cut, or left out,
    /// because its outline is too thin to hold its two lines apart
    /// (ruling R38.1): never overlap wins over never cut.
    pub(crate) cut_apart: Vec<usize>,
    /// For a text frame, the clearance each half's line keeps at each
    /// junction, `[half][junction]`, as its last clearance search left
    /// it: never `NaN`.
    pub(crate) clear: [[f32; 2]; 2],
    /// For every budgeted placement — a text frame, a `Repeat` ring or a
    /// directional one, and since #313 every placement along an open path
    /// and every whole-glyph pattern along one (`place_pitched`) — the
    /// glyph steps its work took in all, what its budget bounds
    /// (`halves::frame_budget`).
    pub(crate) spent: usize,
    /// For every budgeted placement, as for `spent`, the samples its
    /// paths' tables were built with, counted in `spent` (ruling B16.3a):
    /// for a frame or a ring, what [`setup_table_samples`] says they are.
    pub(crate) tables: usize,
    /// For every budgeted placement, as for `spent`, its budget, and the
    /// glyphs it was scaled by: a frame's text's (ruling R44.2), or the
    /// glyphs a ring, or a placement along an open path, estimates it lays
    /// (ruling B17.1a, #313).
    pub(crate) budget: usize,
    pub(crate) glyphs: usize,
    /// For a `Repeat` ring laid by direction, the glyph steps it charged
    /// before it first read its budget, counted in `spent`: its one
    /// reshape, `.notdef` passes and all, and its inking where its run
    /// holds a letter (`directional::setup_steps`, #387). Nothing for any
    /// other placement, and for a ring whose outline is too small for two
    /// runs or too long to lay, which is laid by its spans alone or not at
    /// all.
    pub(crate) setup: usize,
    /// For a text frame that keeps R27's placement with a `Once` filler,
    /// the glyph steps it charged for shaping its text with the filler
    /// appended, counted in `spent`: before it first reads its budget,
    /// `.notdef` passes and all (`halves::filler_steps`, #387). Nothing for
    /// any other placement.
    pub(crate) filled: usize,
    /// For a placement along an open path, the most glyph steps one
    /// reshape of its run charged, counted in `spent` (#387): a `Fit`'s at
    /// a scale, each a round of its fit (`halves::resizing_steps`), or a
    /// `Once` filler's shaping with the text (`lines::filling`), `.notdef`
    /// passes and all — what [`path_reshape_steps`] predicts. Nothing for
    /// any other placement, and for one that made no reshape: a `Fit` laid
    /// at its own size, or a `Once` whose text left no room for its filler.
    pub(crate) reshaped: usize,
    /// For a text frame, the share of its budget held back for its last
    /// resort's cut to the inks that touch nothing (`halves::untouched_steps`,
    /// ruling R46.1).
    pub(crate) reserve: usize,
    /// For a text frame, the most pairs its touch checks looked at a box
    /// (rulings R48.2, R51.2).
    pub(crate) looks: halves::Looks,
    /// For a text frame laid on its halves, the offset off the outline,
    /// along its outward normal, of its one band curve (#308, ruling
    /// B15.1): every glyph's anchor — its ink's center along the line,
    /// its span's band center across it, or a side ornament's own ink
    /// center — lies on the outline's offset curve there. `None` for a
    /// frame R27 lays on its level spans.
    pub(crate) offset: Option<f32>,
    /// For a `Repeat` or directional ring, and since #313 for a placement
    /// along an open path and a whole-glyph pattern along one, how its
    /// budget or its cap left it, when either stopped any of its work
    /// (#310), or that a gap of a pitched lay is not what its slack makes
    /// it ([`RingLoss::Uneven`], #358): `None` when its work fit and its
    /// gaps are even. Its `spent`, `budget` and `glyphs` are its own, as a
    /// frame's are. A frame reports what it left in `unheld` and
    /// `cut_apart` instead. For every placement, a
    /// frame's too, that its path is longer than placement lays
    /// ([`RingLoss::TooLong`], #363): nothing is laid, and of the trace
    /// only this and its paths' tables, in `tables` and `spent`, are
    /// filled.
    pub(crate) ring: Option<RingLoss>,
    /// For a placement along an open path, whether it needs more glyphs
    /// than its cap lets it lay ([`RingWork::capped`], #316): what draws a
    /// line at its two ends alone.
    pub(crate) capped: bool,
    /// For a line laid with a label that is free to move along it
    /// ([`Clearings::free`]), the point of its path the label stands at;
    /// `None` for one in an eye that kept its place.
    pub(crate) seat: Option<Vec2>,
}

/// What a line of words laid along an open path lays nothing over (#443).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Clearings<'a> {
    /// The curves, by their index, along which it opens for a line that
    /// crosses it, in their order.
    pub(crate) openings: &'a [std::ops::Range<usize>],
    /// The boxes of labels' letters.
    pub(crate) labels: &'a [Rect],
    /// Where the first of `labels` is free to move along the path: the
    /// point of the path it stands at, and how far from that its middle is.
    pub(crate) free: Option<(Vec2, Vec2)>,
    /// Whether that one stands in an eye of lines that cross, and keeps its
    /// place there but where it has no word beside it.
    pub(crate) in_eye: bool,
}

/// What a text frame's last resorts — a `Fit` frame's shrink, then the
/// cut — left unheld (ruling R35.2), reported rather than left silent.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Unheld {
    /// The halves whose lines their half less the clearance still
    /// cannot hold at their font's gap.
    pub(crate) pressed: Vec<usize>,
    /// The junctions, 0 the top-left and 1 the bottom-right, still short
    /// of a break.
    pub(crate) junctions: Vec<usize>,
    /// Whether two of the lines' inks still touch.
    pub(crate) overlap: bool,
    /// The junctions whose side ornament was not laid as owed, and how
    /// (rulings R44.2, R47.2, R48.2, R50.5): [`SideLoss::Empty`], the
    /// break left without its ornament — its copies would have touched
    /// the text, or the frame could not afford them and their touch check
    /// and the copies it had did not hold the equal-gap rule; or
    /// [`SideLoss::Short`], kept with the copies a search the frame could
    /// not afford to finish had laid, which hold the equal-gap rule but
    /// need not be the count whose gap is nearest the target.
    pub(crate) sides: Vec<(usize, SideLoss)>,
}

/// How a junction's side ornament was left ([`Unheld::sides`]).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum SideLoss {
    /// Left empty: no copy laid.
    Empty,
    /// Kept short: the copies laid when the frame's budget stopped the
    /// search for their count, every gap and both joins equal.
    Short,
}

impl Unheld {
    /// Whether nothing is left unheld.
    pub(crate) fn is_empty(&self) -> bool {
        self.pressed.is_empty() && self.junctions.is_empty() && !self.overlap && self.sides.is_empty()
    }
}

/// One line of a text frame ([`Trace::lines`]).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TracedLine {
    /// The half it is on: 0 the top, 1 the bottom ([`frame_halves`]).
    pub(crate) half: usize,
    /// Its glyphs: indices into the placement.
    pub(crate) glyphs: Range<usize>,
    /// Where along its half it starts and ends.
    pub(crate) from: f32,
    pub(crate) to: f32,
    /// Whether it was cut to fit its span.
    pub(crate) cut: bool,
}

/// One stretch of a [`Trace`].
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TracedStretch {
    pub(crate) travel: Travel,
    /// Its glyphs: indices into the placement.
    pub(crate) glyphs: Range<usize>,
    /// The part of the path it holds: from its first step's start to its
    /// last step's end.
    pub(crate) from: f32,
    pub(crate) to: f32,
}

/// Why a lay stopped.
#[derive(Copy, Clone, Debug, PartialEq)]
enum Laid {
    /// Every cluster fit; the next would start at this distance.
    Fits(f32),
    /// A cluster's step would have ended past the path.
    Overran,
    /// Placing a cluster would have passed [`MAX_PLACED_GLYPHS`].
    Capped,
    /// A ring's budget did not admit the next cluster (#310).
    Spent,
}

/// [`PathWalk::chord`] from `at`, the point and direction of travel at
/// `s` on `path`, already looked up: one lookup, of `p(s + len)`.
fn chord_from(path: &ArcPath, (from, tangent): (Vec2, Vec2), s: f32, len: f32) -> Vec2 {
    let (to, _) = path.at(s + len);
    (to - from).try_normalize().unwrap_or(tangent)
}

thread_local! {
    /// Test counter (#294): the steps [`PathWalk::step_afresh`] has taken
    /// on this thread — the walks' work, a step looked up in a
    /// [`StepMemo`] not counted.
    #[cfg(test)]
    pub(crate) static STEPS_TAKEN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test switch (#309, review 5810838863): R27's fit walks every cluster
    /// of a line, past its span's end too — what a test lays a frame with
    /// to hold the stop there to the walk it cuts short.
    #[cfg(test)]
    pub(crate) static NO_FIT_STOP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Test counter (#294): the glyphs [`place`] has placed on this
    /// thread, what the work above is weighed against.
    #[cfg(test)]
    pub(crate) static GLYPHS_PLACED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test counter (#376): the solves `PathWalk::ink_gap_at` has made on
    /// this thread ([`InkSolves`]) — a call each, for a glyph a walk lays
    /// and for one a measure or a probe walks alike.
    #[cfg(test)]
    pub(crate) static INK_SOLVES: std::cell::Cell<InkSolves> = const {
        std::cell::Cell::new(InkSolves {
            solves: 0,
            reads: 0,
            most: 0,
            still: 0,
            strides: None,
            gapless_strides: None,
        })
    };
    /// Test hook (#376): the gap between steps of the walk now laying or
    /// measuring clusters on this thread (`PathWalk::lay`,
    /// `PathWalk::walk_bodies`), which each ink a walk sets is owed besides
    /// its bearings: [`InkSolves::gapless_strides`] counts the walks with
    /// none.
    #[cfg(test)]
    pub(crate) static WALK_GAP: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) };
    /// Test switch (#376, rulings B48.1 to B48.3): `PathWalk::ink_gap_at`
    /// reads each turn's gap and guess again after a still turn, as it did
    /// before #376 — the full search a test lays a reference placement,
    /// and counts its reads, with.
    #[cfg(test)]
    pub(crate) static NO_STILL_CHAIN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Test counter (#310): the last `Repeat` ring laid round a closed
    /// path on this thread ([`LastRing`]).
    #[cfg(test)]
    pub(crate) static LAST_RING: std::cell::Cell<Option<LastRing>> = const { std::cell::Cell::new(None) };
    /// Test and fuzz counter (ruling B47.3): the most glyph steps one
    /// placement round a closed path — a ring laid by its spans, by
    /// direction or by halves — has taken on this thread since it was last
    /// cleared: what the projection harness holds every ring it lays to,
    /// in a fuzz build as in a test.
    #[cfg(any(test, fuzzing))]
    pub(crate) static MOST_RING_LAY: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test and fuzz counter (#400): the glyph steps every placement of
    /// spans round a closed path has taken on this thread, added up: what a
    /// ring laid again in search of its push (`clear::place_ring_clear`)
    /// reads its lays' work from ([`MOST_RING_SEARCH`]).
    #[cfg(any(test, fuzzing))]
    static CLOSED_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test and fuzz counter (#400): the most glyph steps the lays of one
    /// ring in search of its push have taken together on this thread since
    /// it was last cleared: what the projection harness holds every such
    /// ring to.
    #[cfg(any(test, fuzzing))]
    pub(crate) static MOST_RING_SEARCH: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test and fuzz counter (#387): the most glyph steps one placement
    /// along an open path — a connector's or a link's body — has
    /// taken on this thread since it was last cleared, its reshapes
    /// included: what the projection harness holds every body it lays to
    /// (`place::open_work_steps`), in a fuzz build as in a test.
    #[cfg(any(test, fuzzing))]
    pub(crate) static MOST_OPEN_LAY: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test and fuzz record (#397): every placement along an open path laid
    /// on this thread since a harness last emptied it, with what each took
    /// ([`OpenLay`]), so that each can be held to its own bound. `None`, as
    /// it is unless a harness asks, records nothing.
    #[cfg(any(test, fuzzing))]
    pub(crate) static OPEN_LAYS: std::cell::RefCell<Option<Vec<OpenLay>>> =
        const { std::cell::RefCell::new(None) };
    /// The fuzz harness's ceiling on the glyph steps the placements along
    /// open paths laid on this thread may take, together: what is left of
    /// it, or `None`, as it is unless a harness sets it, for no ceiling.
    /// The placement that takes more than is left is laid whole, and sets
    /// [`LINE_CUT`]: so what they take is at most the ceiling and that one
    /// placement. Test and fuzz builds only, as `geometry::UNTANGLE_CEILING`:
    /// a shipped build has no ceiling and reads none (#424).
    #[cfg(any(test, fuzzing))]
    pub(crate) static LINE_CEILING: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    /// Whether [`LINE_CEILING`] has been passed on this thread since it was
    /// last cleared: the projection lays no further line from then on, and
    /// what it laid out is not what the map lays out. Test and fuzz builds
    /// only.
    #[cfg(any(test, fuzzing))]
    pub(crate) static LINE_CUT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Test counter (ruling B17.2c): what the last `Repeat` ring laid round
    /// a closed path on this thread estimated its glyphs from — its glyphs
    /// a copy, a copy's advance and its path's length
    /// ([`ring::ring_glyphs`]) — so that its budget at another cap is
    /// arithmetic, not a lay.
    #[cfg(test)]
    pub(crate) static LAST_RING_ESTIMATE: std::cell::Cell<Option<(usize, f64, f32)>> = const { std::cell::Cell::new(None) };
    /// Test counter (#310): how far past what its budget left after its
    /// hold the last ring laid on this thread was when a walk of it first
    /// found it spent (`RingWork::crossed`).
    #[cfg(test)]
    pub(crate) static RING_CROSSED: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    /// Test counter (#310): the rings their budgets have stopped on this
    /// thread.
    #[cfg(test)]
    pub(crate) static RINGS_STOPPED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test counter (#313): the last placement along an open path laid on
    /// this thread ([`LastRing`]), how far past what its budget left after
    /// its hold it was when a walk of it first found it spent
    /// (`RingWork::crossed`), and the probes of phase 2's spacing solves it
    /// began with its budget spent (`RingWork::late`).
    #[cfg(test)]
    pub(crate) static LAST_OPEN: std::cell::Cell<Option<(LastRing, Option<usize>, usize)>> = const { std::cell::Cell::new(None) };
}

/// A `Repeat` ring as laid (#310), what [`LAST_RING`] keeps, or a
/// placement along an open path, what [`LAST_OPEN`] keeps (#313): its
/// glyphs a copy — along an open path, its widest cluster's — the glyphs
/// its budget was scaled by and its cap, the glyphs it placed, what it
/// spent of its budget, and how its budget left it.
#[cfg(test)]
#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) struct LastRing {
    pub(crate) copy: usize,
    pub(crate) glyphs: usize,
    pub(crate) cap: usize,
    pub(crate) placed: usize,
    pub(crate) spent: usize,
    pub(crate) budget: usize,
    /// The samples its path's table was built with (ruling B16.3a).
    pub(crate) tables: usize,
    pub(crate) loss: Option<RingLoss>,
    /// What was held back for phase 2 when it began, and whether the ring
    /// had closed then (`RingWork::held_again`).
    pub(crate) held: (usize, bool),
    /// The glyph steps phase 2 took (#313): what it took from when it
    /// began to the end of the placement, its handling of the glyphs
    /// placed included — what the hold is for.
    pub(crate) again: usize,
}

/// What [`INK_SOLVES`] counts (#376): the solves of an ornament's ink
/// (`PathWalk::ink_gap_at`), the path reads they took, the most one took,
/// and the solves whose last turn no stride moved the ink in
/// (`PathWalk::ink_strides`); and the shortest and the longest stride its
/// stride searches took, of every walk and of the walks with no gap
/// between their steps ([`WALK_GAP`]).
#[cfg(test)]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub(crate) struct InkSolves {
    pub(crate) solves: usize,
    pub(crate) reads: usize,
    pub(crate) most: usize,
    pub(crate) still: usize,
    pub(crate) strides: Option<(f32, f32)>,
    pub(crate) gapless_strides: Option<(f32, f32)>,
}

/// What a stride search for an ornament's ink found
/// (`PathWalk::ink_strides`, #376).
#[derive(Copy, Clone, Debug)]
enum Strode {
    /// Where to set the glyph's center.
    At(f32),
    /// Where its last stride ended, none of its strides having moved the
    /// ink from `at`, where the search began.
    Still { high: f32, at: Vec2 },
}

/// The extent a `w × h` box spans along unit direction `dir`.
fn extent(dir: Vec2, w: f32, h: f32) -> f32 {
    dir.x.abs() * w + dir.y.abs() * h
}

/// The steps one placement's walks have taken (#294): each [`PathWalk::step`]
/// answer, by where it was taken, the cluster's width and the line
/// height, all bit for bit. The walk lays a placement, and its readable
/// pass lays the same clusters again from the same places — measuring a
/// stretch before laying it, and the reading order before laying that —
/// so a step it has taken is looked up, not taken again. A step is a
/// function of those three numbers and the path alone, so the answer is
/// the one it would compute, to the bit.
///
/// Holds the steps of one line height: a walk at another, as `Fit` lays
/// at each scale it tries, starts it afresh, so it never holds more than
/// the walks at one scale took. Only the walks of one placement
/// ([`place`]) share one, all with the same path and none level, the
/// two things besides those three numbers a step depends on.
#[derive(Default)]
struct StepMemo {
    /// The line height's bits, and each step by its start's and its
    /// width's.
    taken: RefCell<(u32, Steps)>,
}

/// [`StepMemo`]'s steps: `(s, w)`, as bits, to the step and its
/// direction.
type Steps = FxHashMap<(u32, u32), (f32, Vec2)>;

impl StepMemo {
    /// The step taken from `s` by a cluster `w` wide at line height `h`,
    /// if one has been.
    fn get(&self, s: f32, w: f32, h: f32) -> Option<(f32, Vec2)> {
        let taken = self.taken.borrow();
        if taken.0 != h.to_bits() {
            return None;
        }
        taken.1.get(&(s.to_bits(), w.to_bits())).copied()
    }

    /// Remember the step `step` taken from `s` by a cluster `w` wide at
    /// line height `h`.
    fn put(&self, s: f32, w: f32, h: f32, step: (f32, Vec2)) {
        let mut taken = self.taken.borrow_mut();
        if taken.0 != h.to_bits() {
            taken.0 = h.to_bits();
            taken.1.clear();
        }
        taken.1.insert((s.to_bits(), w.to_bits()), step);
    }
}

/// The walk: a path, the run's line height and whether glyphs are
/// pushed outside the outline.
#[derive(Copy, Clone)]
struct PathWalk<'p> {
    path: &'p ArcPath,
    /// The steps this placement's walks have taken ([`StepMemo`]), when
    /// it keeps them.
    memo: Option<&'p StepMemo>,
    /// A `Repeat` ring's work and budget (#310), or a placement's along an
    /// open path (#313), read before each cluster its walks lay or measure
    /// ([`lay`](Self::lay), [`walk_bodies`](Self::walk_bodies)) and before
    /// each probe of phase 2's spacing solves ([`spent`](Self::spent));
    /// `None` for a text frame's lines, which their frame budgets
    /// (`halves::Work`).
    work: Option<&'p RingWork>,
    /// `h`: every cluster's box height and vertical extent.
    line_height: f32,
    outward: bool,
    /// How far along the path a step may end: `P` plus [`end_slack`].
    limit: f32,
    /// Whether steps are **level** (a text frame's line, ruling R28): a
    /// cluster's step, and a gap, run the path until it has moved that
    /// far horizontally, rather than by its box's extent along the chord
    /// ([`step`](Self::step)).
    level: bool,
    /// Whether the flow is an ornament, with no letter or digit
    /// ([`GlyphMetrics::letter`]): its glyphs then step by their ink, and
    /// its spaces by their advance ([`body`](Self::body), ruling R31), so
    /// a ring's rhythm holds where the outline turns steep. Not on a
    /// level walk, whose steps are horizontal advances already.
    ornament: bool,
    /// Where the run's baseline sits below a box's top
    /// ([`ShapedRun::baseline`]): where an ornament's ink is in its box.
    baseline: f32,
    /// Where along the path to set the centers of some of an ornament's
    /// inks, by their count from the walk's first: what [`close_ring`]
    /// closes a ring by where one gap leaves an ink a range of places.
    /// Empty for every other walk.
    pins: &'p [(usize, f32)],
}

impl PathWalk<'_> {
    /// Whether this walk's placement has spent its budget, less what it
    /// holds back for phase 2 (#310, [`RingWork::affords`]): what stops a
    /// spacing solve. Never, for a walk no budget bounds.
    fn spent(&self) -> bool {
        self.work.is_some_and(|work| !work.affords(self.path))
    }

    /// Note that a probe of phase 2's spacing solves begins
    /// ([`RingWork::begin`], ruling B17.1d): nothing, for a walk no budget
    /// bounds.
    fn begin(&self) {
        if let Some(work) = self.work {
            work.begin(self.path);
        }
    }

    /// Note that this walk's placement's budget, or its cap, left it so
    /// (#310, #313): nothing, for a walk no budget bounds.
    fn lose(&self, loss: RingLoss) {
        if let Some(work) = self.work {
            work.lose(loss);
        }
    }

    /// A phase 2 spacing solve ([`solve_gap`]), read against this walk's
    /// ring's budget ([`spent`](Self::spent), #310): stopped by it, the
    /// solve keeps the fitting side of its bracket, and the ring is uneven
    /// ([`RingLoss::Uneven`]).
    fn solve(&self, miss: impl Fn(f32) -> f32, length: f32, guess: f32) -> f32 {
        let stopped = Cell::new(false);
        let probe = |gap: f32| {
            self.begin();
            miss(gap)
        };
        let gap = solve_gap_until(probe, length, guess, &|| {
            let spent = self.spent();
            stopped.set(stopped.get() || spent);
            spent
        });
        if stopped.get() {
            self.lose(RingLoss::Uneven);
        }
        gap
    }

    /// The direction of the chord from `p(s)` to `p(s + len)`, or the
    /// direction of travel at `s` where the chord has no length.
    fn chord(&self, s: f32, len: f32) -> Vec2 {
        chord_from(self.path, self.path.at(s), s, len)
    }

    /// The step a `w × h` cluster takes from `s`, and the direction θ it
    /// is taken in (#239 §5 step 2, ruling R9.2).
    ///
    /// The seed is the extent along the direction of travel at `s`; each
    /// of [`CHORD_ROUNDS`] rounds then re-takes θ from the chord the step
    /// spans. Where the path is straight, or smooth at the scale of one
    /// step, that is the direction of travel. At a sharp corner the chord
    /// turns with the corner: a step that straddles it blends the two
    /// sides by how much of it lies on each.
    ///
    /// Every round is continuous in `s`. The seed jumps only when `s` is
    /// exactly at a corner, and the chord from a corner runs along the
    /// side after it whatever its length, so the jump does not survive
    /// the first round. (A seed taken half a step on would jump while the
    /// step still straddles the corner, and two chord rounds leave a
    /// visible jump: `test_flow_place_corner_moves_continuously` sees
    /// 3.1 pt.) So a cluster's position, and the end of a run of steps,
    /// move continuously as the run moves along, which is what lets
    /// `Spread`'s and `Fit`'s end conditions be solved on a sharp outline.
    ///
    /// The point at `s` is looked up once and every chord taken from it,
    /// and a step this placement's walks have taken already is read from
    /// its [`StepMemo`]: off a level walk, [`CHORD_ROUNDS`] `+ 2` path
    /// lookups for a step taken afresh, none for one taken before.
    fn step(&self, s: f32, w: f32, h: f32) -> (f32, Vec2) {
        if let Some(step) = self.memo.and_then(|memo| memo.get(s, w, h)) {
            // The memo read in place of the path, counted as one read of
            // it ([`ArcPath::reads`]).
            self.path.read();
            return step;
        }
        let step = self.step_afresh(s, w, h);
        if let Some(memo) = self.memo {
            memo.put(s, w, h, step);
        }
        step
    }

    /// How long the step a `w × h` cluster takes from `s` is: its
    /// [`step`](Self::step)'s length, for a caller that reads no more of
    /// it. On a level walk that is [`level_len`](Self::level_len) alone,
    /// without the chord the step's direction is read from — two path
    /// lookups a step that R27's measures would only discard (#309).
    ///
    /// Cost: [`LEVEL_ROUNDS`] `+ 1` path lookups on a level walk;
    /// [`step`](Self::step)'s on any other.
    fn step_len(&self, s: f32, w: f32, h: f32) -> f32 {
        if self.level {
            #[cfg(test)]
            STEPS_TAKEN.with(|count| count.set(count.get() + 1));
            return self.level_len(s, w);
        }
        self.step(s, w, h).0
    }

    /// [`step`](Self::step), taken.
    fn step_afresh(&self, s: f32, w: f32, h: f32) -> (f32, Vec2) {
        #[cfg(test)]
        STEPS_TAKEN.with(|count| count.set(count.get() + 1));
        if self.level {
            let step = self.level_len(s, w);
            return (step, self.chord(s, step));
        }
        let (from, tangent) = self.path.at(s);
        let chord = |len: f32| chord_from(self.path, (from, tangent), s, len);
        let mut step = extent(tangent, w, h);
        for _ in 0..CHORD_ROUNDS {
            step = extent(chord(step), w, h);
        }
        (step, chord(step))
    }

    /// What a cluster of advance `advance`, ink `ink` (in its box's
    /// coordinates) and whitespace or not (`blank`) takes up of the path,
    /// on a walk whose line height is `h`: its `advance × h` box, but for
    /// an ornament's glyph off a level walk, which is its ink (ruling
    /// R31) — a space's a point, so it steps its advance. A space has no
    /// ink to keep apart; boxed a line high it would step a whole line
    /// wherever the path runs steep, and a glyph-and-space ornament would
    /// open a gap at every turn of a ring. In text a space keeps its line
    /// height, which is what parts two words stacked on a steep side. An
    /// ornament's glyph that draws nothing has no ink either (#333,
    /// [`GlyphMetrics::ink`]), and steps its advance as a space does.
    fn body(&self, advance: f32, ink: Option<Ink>, blank: bool, h: f32) -> Body {
        if !self.ornament || self.level {
            return Body::Boxed { w: advance, h };
        }
        match ink.filter(|_| !blank) {
            Some(ink) => Body::Inked { advance, ink },
            None => {
                let middle = Vec2::new(advance * 0.5, 0.0);
                Body::Inked {
                    advance,
                    ink: Ink {
                        min: middle,
                        max: middle,
                    },
                }
            }
        }
    }

    /// [`body`](Self::body) for `cluster` as shaped.
    fn body_of(&self, cluster: &Cluster) -> Body {
        self.body(cluster.advance, cluster.ink, cluster.blank, self.line_height)
    }

    /// The step `body` takes from `s`, and the direction it is taken in:
    /// a box's by the box rule ([`step`](Self::step)); an ink box's by
    /// the same rule on the ink box, plus its side bearings — the advance
    /// less the ink's width, which do not turn with the path (ruling
    /// R31). On a level line that is the advance, as shaped. Never
    /// negative.
    fn take(&self, s: f32, body: Body) -> (f32, Vec2) {
        let (advance, ink) = match body {
            Body::Boxed { w, h } => return self.step(s, w, h),
            Body::Inked { advance, ink } => (advance, ink),
        };
        let size = ink.max - ink.min;
        let bearings = advance - size.x;
        let along = |dir: Vec2| {
            let step = extent(dir, size.x, size.y) + bearings;
            if step > 0.0 {
                step
            } else {
                0.0
            }
        };
        let (from, tangent) = self.path.at(s);
        let chord = |len: f32| chord_from(self.path, (from, tangent), s, len);
        let mut step = along(tangent);
        for _ in 0..CHORD_ROUNDS {
            step = along(chord(step));
        }
        (step, chord(step))
    }

    /// The center on the canvas of the ink of a glyph whose ink is `ink`
    /// (in its box's coordinates) set at `c` along the path (ruling R31):
    /// on the path there — pushed outward on a closed path by the
    /// [`support`] of the ellipse its ink box bounds, along the normal of
    /// the chord across its own reach, so the ink, not its box, clears a
    /// side of the outline, and the push turns with the chord through a
    /// sharp corner rather than jumping. A frame's text is anchored on its
    /// band curve instead (#308, `halves::Band`).
    ///
    /// Cost: one path lookup; three where the ink is pushed outward.
    fn ink_at(&self, c: f32, ink: Ink) -> Vec2 {
        let size = ink.max - ink.min;
        let (mut center, tangent) = self.path.at(c);
        if self.outward {
            center += support(self.push_at(c, size, tangent), size * 0.5);
        }
        center
    }

    /// The outward unit normal a closed path pushes a glyph's ink of `size`
    /// along at `c` ([`ink_at`](Self::ink_at)): of the chord across the
    /// ink's own reach, `tangent` for one that has none.
    fn push_at(&self, c: f32, size: Vec2, tangent: Vec2) -> Vec2 {
        let reach = 0.5 * size.length();
        let dir = if reach > 0.0 {
            self.chord(c - reach, 2.0 * reach)
        } else {
            tangent
        };
        self.path.outward(dir)
    }

    /// How much further out than an ink of semi-axes `half` a ring sets one
    /// of `size` at `c`, or how much less far: a tall mark's center lies
    /// further off a level side than a flat one's, which is no part of how
    /// far apart along it the two are ([`kept_gap`]). None on an open path,
    /// whose inks lie on it.
    ///
    /// Cost: none but on a ring, of two inks of unlike size: two path
    /// lookups there.
    fn rise_at(&self, c: f32, size: Vec2, half: Vec2) -> f32 {
        if !self.outward || size * 0.5 == half {
            return 0.0;
        }
        let out = self.push_at(c, size, Vec2::X);
        ((out * size * 0.5).length() - (out * half).length()).abs()
    }

    /// Walk a cluster of `body` from `s`, `trail` remembering an
    /// ornament's last ink (ruling R31). A box steps by the box rule from
    /// `s` ([`take`](Self::take)). An ornament's space steps its advance,
    /// which it adds to what the next ink is owed. An ornament's glyph is
    /// set its left bearing plus half its ink's extent along the chord
    /// into its step, where a line would set it — unless a glyph came
    /// before, whose ink it is then set as far from as owed
    /// ([`ink_gap_at`](Self::ink_gap_at)), its step moved with it. Either
    /// way, what the next ink is owed starts again at its right bearing.
    ///
    /// Where the path is straight the two agree; where it turns — the
    /// ink pushed outward round a tight corner, two inks either side of a
    /// sharp one — only the second keeps the inks as far apart as a line
    /// sets them.
    fn advance(&self, s: f32, body: Body, trail: &mut Trail) -> Taken {
        let (step, dir) = self.take(s, body);
        let (advance, ink) = match body {
            Body::Boxed { .. } => {
                *trail = Trail::default();
                return Taken {
                    s,
                    step,
                    dir,
                    center: None,
                };
            }
            Body::Inked { advance, ink } => (advance, ink),
        };
        let size = ink.max - ink.min;
        let lead = ink.min.x;
        let natural = s + lead + extent(dir, size.x, size.y) * 0.5;
        if size == Vec2::ZERO {
            // A space: nothing to keep apart, its advance owed.
            trail.owed += advance;
            return Taken {
                s,
                step,
                dir,
                center: Some(natural),
            };
        }
        let owed = trail.owed + lead;
        let row = owed - trail.spaced;
        let center = match trail.last {
            Some((last, half, from)) if row <= INK_TOLERANCE || owed > -least_extent(half * 2.0, size) => {
                self.ink_gap_at((last, half), from, natural, (owed, row), ink)
            }
            _ => natural,
        };
        let center = self
            .pins
            .iter()
            .find(|pin| pin.0 == trail.set)
            .map_or(center, |pin| pin.1);
        trail.set += 1;
        trail.last = Some((self.ink_at(center, ink), size * 0.5, center));
        trail.owed = advance - ink.max.x;
        trail.spaced = 0.0;
        Taken {
            s: s + (center - natural),
            step,
            dir,
            center: Some(center),
        }
    }

    /// Where along the path to set the center of a glyph whose ink is
    /// `ink` so that its ink box is `owed` from `last`'s — the center and
    /// half size of the ink of the glyph before, set at `from` — the
    /// distance between the two boxes (ruling R31). `natural`, the box
    /// rule's center, where that is within [`INK_TOLERANCE`]; otherwise
    /// up to [`INK_TURNS`] rounds, each solving for the distance between
    /// the two centers that leaves the gap the last round's centers left,
    /// so the gap converges on `owed`, stopping at the first round whose
    /// gap is within the tolerance. Where a round brought the gap no more
    /// than half way nearer, the round looks for the gap itself instead
    /// ([`ink_gap_bracketed`](Self::ink_gap_bracketed)), and ends the
    /// search if it finds it.
    ///
    /// The centers' distance, unlike the boxes' gap, never stands still
    /// as the glyph moves on — the gap does wherever one box slides past
    /// the other's corner, round a sharp turn — since the distance from a
    /// point on a convex path grows as the other moves away, until it is
    /// half way round. So each round's point, and the glyph, moves
    /// continuously with the glyphs before it, as a ring's spacing solve
    /// needs ([`close_ring`]).
    ///
    /// **A chain of still turns** (#376, rulings B48.1 to B48.3). A turn
    /// whose stride search no stride of which moved the ink
    /// ([`Strode::Still`]) hands the next turn a center whose ink is where
    /// it was, bit for bit, so the next turn reads the same gap at it,
    /// solves for the same distance, reads the same miss at its guess and
    /// strides on with the same stride from where the last stride ended.
    /// So the turns are one stride search, [`INK_TURNS`] × [`INK_STRIDES`]
    /// strides long, and that whole reach is what sets a glyph right where
    /// one search's strides cannot move its ink and the chain's can: 10⁹
    /// from the origin, where the floats are 64 apart, a 1-point dot's 64
    /// strides do not cross a float and its 768 do, and setting its ink on
    /// the next float is what closes its ring. Far from the origin, where
    /// no stride of the chain moves the ink — 32,768 apart some
    /// 4.35 × 10¹¹ out, round #374's ring — the stride work is that same
    /// reach, and it cannot be cut without changing placements the full
    /// search makes: ending the turns at a still one stacked such rings'
    /// glyphs at 10⁹, and ending the chain where it began stacked dots at
    /// the end of a line there, and took more work on #374's ring, not
    /// less. How the floats there should set a ring's glyphs apart is a
    /// product question (O4, #316, ruling B18.1 §9).
    ///
    /// So the turns keep their whole reach and return what they always
    /// did, bit for bit, and each still turn's next strides on from its
    /// center without reading that center's gap and its guess's miss
    /// again, which it knows: two points a turn, the one saving that
    /// changes nothing. A glyph none of whose strides moves its ink reads
    /// its path 2 + 768 points' worth, where it read 12 × 66. The reads it
    /// does not take are counted against no budget, so a placement its
    /// budget stopped — a ring, or any along an open path, which reads its
    /// budget the same way (#313) — may now stop later, never sooner:
    /// while two placements are the same the chain has read no more than
    /// the full search, so every budget check the full search passes it
    /// passes, and it stops at the same check, a later one, or none. A
    /// later stop is never a worse [`RingLoss`]: the losses fall in the
    /// order the placement runs, `Short` in its first walk, `Unclosed` in
    /// its close, `Uneven` in phase 2's solves, where more probes only
    /// close the bracket further. Of #376's sweep of 4,320 placements, two
    /// rings far out that the full search's reads left unclosed close.
    ///
    /// Cost: at most [`INK_TURNS`] turns, each a solve of
    /// [`ink_distance_at`](Self::ink_distance_at) — or, after a still
    /// turn, a search of [`ink_strides`](Self::ink_strides) alone, its gap
    /// and guess not read — each a path lookup or two where the path runs
    /// straight.
    fn ink_gap_at(
        &self,
        (last, half): (Vec2, Vec2),
        from: f32,
        natural: f32,
        (owed, row): (f32, f32),
        ink: Ink,
    ) -> f32 {
        #[cfg(test)]
        let reads = self.path.reads();
        #[cfg(test)]
        let full = NO_STILL_CHAIN.with(std::cell::Cell::get);
        #[cfg(not(test))]
        let full = false;
        let reach = half + (ink.max - ink.min) * 0.5;
        let gap_at = |center: f32| {
            let between = (self.ink_at(center, ink) - last).abs();
            let rise = if row > INK_TOLERANCE {
                0.0
            } else {
                self.rise_at(center, ink.max - ink.min, half)
            };
            let gap = kept_gap(signed_gap(between - reach), between, (reach.x, rise), owed, row);
            (between.length(), gap)
        };
        // Round a sharp corner the box rule can set an ink behind the last,
        // as far from it as owed: this one lies further on.
        let mut center = natural.max(from);
        // How far off `owed` the last turn read the gap.
        let mut before = f32::INFINITY;
        // Where the last turn was still: the point its ink stayed at, and
        // the distance it solved for.
        let mut still: Option<(Vec2, f32)> = None;
        for turn in 1..=INK_TURNS {
            let (found, apart) = match still {
                Some((at, apart)) => (self.ink_strides(last, apart, center, at, ink), apart),
                None => {
                    let (distance, gap) = gap_at(center);
                    let miss = (gap - owed).abs();
                    if miss <= INK_TOLERANCE {
                        break;
                    }
                    if turn < INK_TURNS && miss > 0.5 * before {
                        match self.ink_gap_bracketed(&|c| gap_at(c).1 - owed, from, center, gap - owed, reach)
                        {
                            Ok(found) => {
                                center = found;
                                break;
                            }
                            Err(furthest) => {
                                before = miss;
                                center = furthest;
                                continue;
                            }
                        }
                    }
                    before = miss;
                    let apart = owed + distance - gap;
                    (self.ink_distance_at(last, apart, from, center, ink), apart)
                }
            };
            let next = match found {
                Strode::Still { high, at } if !full => {
                    still = Some((at, apart));
                    high
                }
                Strode::Still { high, .. } | Strode::At(high) => {
                    still = None;
                    high
                }
            };
            // A turn that leaves the center where it was leaves it there
            // every turn after: each is a function of the center alone.
            if next.to_bits() == center.to_bits() {
                break;
            }
            center = next;
        }
        #[cfg(test)]
        INK_SOLVES.with(|solves| {
            let mut counted = solves.get();
            let took = self.path.reads() - reads;
            counted.solves += 1;
            counted.reads += took;
            counted.most = counted.most.max(took);
            counted.still += usize::from(still.is_some());
            solves.set(counted);
        });
        center
    }

    /// Where along the path past `from` the gap between two inks is what
    /// is owed, found on the gap itself: `miss` of a center is the gap
    /// there less what is owed, `at_center` it at `center`, and `reach`
    /// how far apart the two centers are, along each axis, where the inks'
    /// boxes touch. Bracketed between `from`, where the inks lie over each
    /// other, and `center`, or, where that is too near, up to
    /// [`INK_STRIDES`] strides on from it; then by the secant across the
    /// bracket, and by its middle after a round that left more than half
    /// of it, to a tenth of [`INK_TOLERANCE`]. Where no stride is far
    /// enough, the last one's end, as an `Err`, for the next turn to
    /// stride on from.
    ///
    /// Cost: at most [`INK_STRIDES`] `+ 2 ·` [`INK_ROUNDS`] `+ 1` points,
    /// no more than the two turns of [`ink_gap_at`](Self::ink_gap_at) it
    /// stands for.
    fn ink_gap_bracketed(
        &self,
        miss: &dyn Fn(f32) -> f32,
        from: f32,
        center: f32,
        at_center: f32,
        reach: Vec2,
    ) -> Result<f32, f32> {
        let far_enough =
            |miss: f32| matches!(miss.partial_cmp(&0.0), Some(Ordering::Greater | Ordering::Equal));
        let (mut low, mut high) = ((from, f32::NAN), (center, at_center));
        if far_enough(at_center) {
            low.1 = miss(from);
        } else {
            let stride = reach.max_element();
            let mut strides = 0;
            while !far_enough(high.1) {
                if strides == INK_STRIDES {
                    return Err(high.0);
                }
                strides += 1;
                low = high;
                let next = center + stride * strides as f32;
                high = (next, miss(next));
            }
        }
        let mut halve = false;
        for _ in 0..2 * INK_ROUNDS {
            let width = high.0 - low.0;
            let secant = low.0 - low.1 * width / (high.1 - low.1);
            let next = if !halve && secant > low.0 && secant < high.0 {
                secant
            } else {
                0.5 * (low.0 + high.0)
            };
            if next <= low.0 || next >= high.0 {
                break;
            }
            let at = (next, miss(next));
            if at.1.abs() <= 0.1 * INK_TOLERANCE {
                return Ok(next);
            }
            if far_enough(at.1) {
                high = at;
            } else {
                low = at;
            }
            halve = high.0 - low.0 > 0.5 * width;
        }
        Ok(high.0)
    }

    /// Where along the path past `from` to set the center of a glyph
    /// whose ink is `ink` so that it is `apart` from `last`, as a
    /// [`Strode`]: `guess`, where that is within [`INK_TOLERANCE`];
    /// otherwise by bisection, between `from` and `guess` where `guess` is
    /// too far, and between it and a stride on where it is too near
    /// ([`ink_strides`], whose [`Strode::Still`] it returns as it is).
    ///
    /// [`ink_strides`]: Self::ink_strides
    fn ink_distance_at(&self, last: Vec2, apart: f32, from: f32, guess: f32, ink: Ink) -> Strode {
        let at_guess = self.ink_at(guess, ink);
        let miss = at_guess.distance(last) - apart;
        if miss.abs() <= INK_TOLERANCE {
            return Strode::At(guess);
        }
        if miss > 0.0 {
            return Strode::At(self.ink_bisect(last, apart, from, guess, ink));
        }
        self.ink_strides(last, apart, guess, at_guess, ink)
    }

    /// The strides of a search from `guess`, whose ink `at_guess` is too
    /// near `last` ([`ink_distance_at`]): up to [`INK_STRIDES`] strides
    /// on, until the ink is `apart` from `last` or further, then bisection
    /// between that stride and the one before. Where no stride gets so
    /// far, where the last stride ended; [`Strode::Still`] if no stride
    /// moved the ink from `at_guess` either, which the next turn of
    /// [`ink_gap_at`] strides on from (#376).
    ///
    /// The points are compared by their bits. `-0.0` against `0.0` moved,
    /// which only costs the next turn its two reads; a point that is not a
    /// number, with the same bits, did not, and its next turn would read
    /// the same; and it is the points that are compared, not their misses,
    /// which holds where the distance between two points far apart
    /// overflows to infinity.
    ///
    /// [`ink_distance_at`]: Self::ink_distance_at
    /// [`ink_gap_at`]: Self::ink_gap_at
    fn ink_strides(&self, last: Vec2, apart: f32, guess: f32, at_guess: Vec2, ink: Ink) -> Strode {
        let stride = apart.max((ink.max - ink.min).max_element());
        #[cfg(test)]
        INK_SOLVES.with(|solves| {
            let mut counted = solves.get();
            let span = |seen: Option<(f32, f32)>| {
                Some(seen.map_or((stride, stride), |(least, most)| {
                    (least.min(stride), most.max(stride))
                }))
            };
            counted.strides = span(counted.strides);
            if WALK_GAP.with(std::cell::Cell::get) == 0.0 {
                counted.gapless_strides = span(counted.gapless_strides);
            }
            solves.set(counted);
        });
        let bits = |at: Vec2| (at.x.to_bits(), at.y.to_bits());
        let mut low = guess;
        let mut high = guess + stride;
        let mut strides = 1;
        // Whether every stride so far left the ink where it was.
        let mut still = true;
        loop {
            let at_high = self.ink_at(high, ink);
            still = still && bits(at_high) == bits(at_guess);
            // A miss that is not a number — from two points too far apart
            // for their distance, or from a point that is not one — is not
            // far enough: stride on.
            if matches!(
                (at_high.distance(last) - apart).partial_cmp(&0.0),
                Some(Ordering::Greater | Ordering::Equal)
            ) {
                break;
            }
            if strides == INK_STRIDES {
                return if still {
                    Strode::Still { high, at: at_guess }
                } else {
                    Strode::At(high)
                };
            }
            low = high;
            high += stride;
            strides += 1;
        }
        Strode::At(self.ink_bisect(last, apart, low, high, ink))
    }

    /// Bisection between `low`, where the ink is nearer `last` than
    /// `apart`, and `high`, where it is not: [`INK_ROUNDS`] rounds at
    /// most, and `high` as it ends.
    fn ink_bisect(&self, last: Vec2, apart: f32, mut low: f32, mut high: f32, ink: Ink) -> f32 {
        for _ in 0..INK_ROUNDS {
            let middle = 0.5 * (low + high);
            let before = (low.to_bits(), high.to_bits());
            if self.ink_at(middle, ink).distance(last) - apart < 0.0 {
                low = middle;
            } else {
                high = middle;
            }
            // A round that leaves the bracket as it was — its ends a
            // float apart, where the path's precision gives out — leaves
            // it so every round after: each is a function of the bracket
            // alone.
            if (low.to_bits(), high.to_bits()) == before {
                break;
            }
        }
        high
    }

    /// How far along the path from `s` it moves `d` horizontally, on a
    /// level walk (ruling R28): `L` with `x(s + L) − x(s) = d`. A text
    /// frame's line lies where the path runs left to right within 45° of
    /// level (`cos θ ≥ √½`), so `L` is at most `√2 · d` there, and `x` is
    /// increasing; it is solved by Newton's method on `x`, its slope
    /// held at no less than a tenth so a step run past the span stays
    /// bounded. Never negative.
    ///
    /// Cost: [`LEVEL_ROUNDS`] `+ 1` path lookups at most: fewer where a
    /// round leaves the length where it was, which ends the rounds.
    fn level_len(&self, s: f32, d: f32) -> f32 {
        if d.is_nan() || d <= 0.0 {
            return 0.0;
        }
        let (from, tangent) = self.path.at(s);
        let mut len = d / tangent.x.abs().max(0.1);
        for _ in 0..LEVEL_ROUNDS {
            let (at, tangent) = self.path.at(s + len);
            let miss = at.x - from.x - d;
            let next = (len - miss / tangent.x.max(0.1)).max(0.0);
            // A round is a function of `len` alone: one that leaves it
            // where it was leaves it there every round after (#309).
            if next.to_bits() == len.to_bits() {
                break;
            }
            len = next;
        }
        len
    }

    /// Where along the path a gap of `gap` after a step ending at `end`
    /// ends: `gap` further on, or, on a level walk, where the path has
    /// moved `gap` horizontally (ruling R28).
    fn after_gap(&self, end: f32, gap: f32) -> f32 {
        if self.level {
            end + self.level_len(end, gap)
        } else {
            end + gap
        }
    }

    /// The top-left corner of a `w × h` cluster box whose step `step`,
    /// taken in direction `dir`, starts at `s` (#239 §5 steps 3 and 4).
    fn corner(&self, s: f32, step: f32, dir: Vec2, w: f32, h: f32) -> Vec2 {
        if self.level {
            // Its left edge where its step starts, its center on the path
            // halfway across, and pushed off the outline straight up or
            // down — never sideways, which would undo the level spacing —
            // as far as clears the outline along its normal.
            let left = self.path.at(s).0.x;
            let (mut center, _) = self.path.at(s + self.level_len(s, w * 0.5));
            if self.outward {
                let normal = self.path.outward(dir);
                let rise = extent(normal, w * 0.5, h * 0.5) / normal.y.abs().max(0.1);
                center.y += rise * normal.y.signum();
            }
            return Vec2::new(left, center.y - h * 0.5);
        }
        let (mut center, _) = self.path.at(s + step * 0.5);
        if self.outward {
            let normal = self.path.outward(dir);
            center += normal * extent(normal, w * 0.5, h * 0.5);
        }
        center - Vec2::new(w, h) * 0.5
    }

    /// Where the last cluster's step ends when every one of `clusters`
    /// is walked from 0 with `gap` between steps, cutting nothing: the
    /// natural length `L` at `gap = 0`.
    fn measure(&self, clusters: &[Cluster], gap: f32) -> f32 {
        self.measure_clusters(clusters.iter(), gap)
    }

    /// Where the last of `clusters`' steps ends, walked from 0 with `gap`
    /// between steps, each taking up what [`body_of`](Self::body_of)
    /// says: the arithmetic of [`lay`](Self::lay), without placing
    /// anything.
    fn measure_clusters<'c>(&self, clusters: impl Iterator<Item = &'c Cluster>, gap: f32) -> f32 {
        self.walk_bodies(
            clusters.map(|cluster| self.body_of(cluster)),
            0.0,
            gap,
            Trail::default(),
        )
        .0
    }

    /// Where the last of `bodies`' steps ends, walked from `from` with
    /// `gap` between steps and `trail` remembering an ornament's last ink
    /// ([`advance`](Self::advance)), and what it remembers after them;
    /// `from` when there are none. The arithmetic of [`lay`](Self::lay).
    /// A ring's walk that finds its budget spent before a body stops
    /// there and ends at `NaN` (#310): its caller reads the budget, not
    /// the end.
    fn walk_bodies(
        &self,
        bodies: impl Iterator<Item = Body>,
        from: f32,
        gap: f32,
        mut trail: Trail,
    ) -> (f32, Trail) {
        #[cfg(test)]
        WALK_GAP.with(|walk| walk.set(gap));
        let mut s = from;
        let mut end = from;
        for body in bodies {
            if self.spent() {
                return (f32::NAN, trail);
            }
            let taken = self.advance(s, body, &mut trail);
            end = taken.s + taken.step;
            s = end + gap;
            trail.space(gap);
        }
        (end, trail)
    }

    /// `L(scale)` as a reshape at `scale` will lay `clusters` out
    /// (ruling R9.3): each glyph's advance, and the line height, scaled
    /// by [`size_factor`] rather than by `scale` itself, because the
    /// reshape floors every size at [`MIN_FONT_SIZE_PT`]. In a run of
    /// mixed sizes, a small span stops shrinking at the floor while a
    /// large one still shrinks, so `L` is not `scale` times `L(1)`
    /// there, and `Fit` must not predict it as if it were. `largest` is
    /// the largest glyph size of the run, whose line height the run's is.
    ///
    /// `L` is the length the clusters take **as they are read** (#291,
    /// [`measure_readable`](Self::measure_readable)), so the scale `Fit`
    /// settles on fits the placement the readable rule makes of it — but
    /// for an ornament, which is placed as walked (ruling R29), each
    /// glyph by its ink scaled the same way ([`cluster_ink`], ruling
    /// R31).
    ///
    /// Cost: O(glyphs); a few `Vec`s of one entry per cluster, none for
    /// an ornament.
    fn measure_at_scale(
        &self,
        glyphs: &[GlyphMetrics],
        clusters: &[Cluster],
        scale: f32,
        largest: f32,
    ) -> f32 {
        let width = |cluster: &Cluster| {
            glyphs[cluster.glyphs.clone()]
                .iter()
                .map(|glyph| glyph.advance * size_factor(glyph.size, scale))
                .sum::<f32>()
        };
        let h = self.line_height * size_factor(largest, scale);
        if self.ornament && !self.level {
            let bodies = clusters.iter().map(|cluster| {
                let ink = cluster_ink(glyphs, cluster, |glyph| size_factor(glyph.size, scale));
                self.body(width(cluster), ink, cluster.blank, h)
            });
            // Its walk stopped by its budget is reported by the round of
            // `fit_to` that follows it (#313, ruling B18.1 §8).
            return self.walk_bodies(bodies, 0.0, 0.0, Trail::default()).0;
        }
        // A measure of the text as read walks it as phase 2 would, reading
        // no budget as it goes: read before it runs, at the most phase 2
        // takes of its glyphs (#313). One the placement cannot afford is
        // not made: the scale is not solved to the end.
        if let Some(work) = self.work {
            if !work.affords_more(self.path, ring::phase_two_steps(glyphs.len(), true)) {
                self.lose(RingLoss::Uneven);
                return f32::NAN;
            }
        }
        let widths: Vec<f32> = clusters.iter().map(width).collect();
        self.measure_readable(&widths, clusters, h)
    }

    /// Where the last step of `clusters`, `widths` wide, ends when they are
    /// walked from 0 with no gap at line height `h`, and then laid again
    /// in reading order (#291) — the two phases of
    /// [`readable`](Self::readable), arithmetically — whichever ends
    /// further: both must fit, the walk to place every cluster and the
    /// reading-order lay to keep them all.
    ///
    /// Cost: two walks; two `Vec`s of one entry per cluster, and a third
    /// for the reading order when a stretch is reversed.
    fn measure_readable(&self, widths: &[f32], clusters: &[Cluster], h: f32) -> f32 {
        let mut steps = Vec::with_capacity(widths.len());
        let mut s = 0.0_f32;
        for (&width, cluster) in widths.iter().zip(clusters) {
            let (step, dir) = self.step(s, width, h);
            steps.push(Stepped {
                first: 0,
                end: 0,
                s,
                step,
                dir,
                advance: width,
                corner: Vec2::ZERO,
                reading: (0, 0),
                word_break: cluster.word_break,
                blank: cluster.blank,
                turn: cluster.turn,
                letter: true,
            });
            s += step;
        }
        let walked = steps.last().map_or(0.0, |step| step.s + step.step);
        let mut stretches = self.stretches(&steps, h, walked, true);
        let astray = self.borrow_room(&mut stretches, |index| widths[index], |_| true, walked, h);
        if !stretches.iter().any(PathStretch::is_reversed) {
            return walked;
        }
        let read = self.lay_reading(
            &stretches,
            |index| widths[index],
            |_| true,
            Spacing::Zero,
            0.0,
            walked,
            h,
            |_, _, _, _| {},
        );
        self.crowded(walked.max(read), astray)
    }

    /// How long a lay ending at `end` counts for `Fit`, when `astray` of it
    /// ran on into stretches read the other way
    /// ([`borrow_room`](Self::borrow_room)): as it is, when none did; otherwise past the
    /// path's end by that much, so that `Fit`, which keeps every lay
    /// within the path, shrinks until no cluster reads backward — though
    /// there be room for them all elsewhere along the path (ruling
    /// R25.1).
    fn crowded(&self, end: f32, astray: f32) -> f32 {
        if astray > SOLVE_TOLERANCE {
            end.max(self.path.length()) + astray
        } else {
            end
        }
    }

    /// The stretches of a placement (#291): each maximal run of steps
    /// with one [`Travel`] ([`travels`](Self::travels)), every boundary
    /// then moved to a word break ([`snap_to_words`](Self::snap_to_words)),
    /// each with the order its clusters read in ([`PathStretch::order`]).
    /// `end` is where the last stretch's part of the path ends. `force`
    /// moves every torn word whether its taker finds room or not: `Fit`'s
    /// estimates, so it shrinks until the words have room.
    ///
    /// Cost: O(steps); one entry per stretch, and one per cluster of a
    /// level stretch holding words of the other direction than its text's.
    fn stretches(&self, steps: &[Stepped], h: f32, end: f32, force: bool) -> Vec<PathStretch> {
        let mut stretches: Vec<PathStretch> = Vec::new();
        for (index, travel) in self.travels(steps, h).into_iter().enumerate() {
            match stretches.last_mut() {
                Some(last) if last.travel == travel => last.steps.end = index + 1,
                _ => stretches.push(PathStretch {
                    travel,
                    steps: index..index + 1,
                    from: steps[index].s,
                    order: None,
                }),
            }
        }
        self.snap_to_words(&mut stretches, steps, h, end, force);
        for stretch in &mut stretches {
            stretch.set_order(steps);
        }
        stretches
    }

    /// Move each boundary between two stretches to a word break, so a word
    /// lies wholly in one stretch (ruling R26). A word torn by a boundary
    /// is torn far apart when one of the two stretches is placed reversed:
    /// that one begins or ends its text at its other end, so the word's
    /// head would sit at one end of the stretch and its tail at the other.
    ///
    /// A boundary inside a word moves to the word's start or its end —
    /// whichever takes fewer clusters across, the end on a tie — and the
    /// clusters it passes join the other stretch. A word's punctuation
    /// travels with it: only a word break parts the text ([`GlyphMetrics::
    /// word_break`]), and "heaven:" has none before its colon. The stretch
    /// that grows may then not fit its part of the path, and the boundary's
    /// place on the path does not move with it ([`PathStretch::from`]): a
    /// stretch started where the moved word started would reach into its
    /// neighbor's part of the path and, read the other way, read backward
    /// there. It takes the room from a neighbor read its own way instead
    /// ([`PathWalk::borrow_room`]).
    ///
    /// A boundary moves at most that one word, and never past the middle of
    /// either stretch: a move takes at most half of a stretch's clusters.
    /// The first and the last stretch are the exception — the ones beside
    /// the path's start, where the text begins and ends — which may give up
    /// all but one cluster, so a flow's last word and its punctuation
    /// ("handywork.", "heaven:") are never left with their tail alone at
    /// the path's start while a space after them stays. A word too long to
    /// move so stays parted at the boundary: the walk's split, each part
    /// still reading forward. So does a word whose taker would find no
    /// room for it but by running on into a stretch read the other way
    /// ([`finds_room`](Self::finds_room)): parted, each part reads
    /// forward; crowded in, the overflow would not. Boundaries are moved
    /// in order, each against its neighbors as already moved.
    ///
    /// Cost: O(steps): each boundary looks no further than its word.
    fn snap_to_words(&self, stretches: &mut [PathStretch], steps: &[Stepped], h: f32, end: f32, force: bool) {
        let last = stretches.len().saturating_sub(1);
        for k in 1..stretches.len() {
            let (before, after) = (stretches[k - 1].steps.clone(), stretches[k].steps.clone());
            let at = after.start;
            if at >= after.end || steps[at].word_break {
                continue;
            }
            // The straddling word's start, in `before`, and its end, in
            // `after` (or the end of the placement).
            let back = (before.start..at).rev().find(|&i| steps[i].word_break);
            let forward = (at + 1..after.end)
                .find(|&i| steps[i].word_break)
                .unwrap_or(after.end);
            let room = |range: &Range<usize>, edge: bool| {
                if edge {
                    range.len().saturating_sub(1)
                } else {
                    range.len() / 2
                }
            };
            let back = back.filter(|&start| at - start <= room(&before, k - 1 == 0));
            let forward = Some(forward).filter(|&end| end - at <= room(&after, k == last));
            let moves: [Option<usize>; 2] = match (back, forward) {
                (Some(start), Some(end)) if at - start < end - at => [Some(start), Some(end)],
                (back, forward) => [forward, back],
            };
            // The first move, in that order, whose taker still finds room.
            let moved = moves
                .into_iter()
                .flatten()
                .find(|&moved| force || self.finds_room(stretches, k, moved, steps, h, end));
            let Some(moved) = moved else {
                continue;
            };
            stretches[k - 1].steps.end = moved;
            stretches[k].steps.start = moved;
        }
    }

    /// Whether moving the boundary before stretch `k` to step `moved`
    /// leaves the stretch that takes the word room for it with no gap
    /// ([`snap_to_words`](Self::snap_to_words)): its own part of the
    /// path, plus the slack a neighbor read its own way leaves — room
    /// that, borrowed, it reads forward in
    /// ([`borrow_room`](Self::borrow_room)). When the two stretches are read the same way
    /// they share their parts of the path. A move that crowds the taker no
    /// more than it already was is allowed too. Lengths are laid from
    /// where each stretch begins.
    ///
    /// Cost: one walk of each of the two stretches and of their outer
    /// neighbors, with no gap.
    #[allow(clippy::too_many_arguments)] // The boundary, the move, and the walk's parts.
    fn finds_room(
        &self,
        stretches: &[PathStretch],
        k: usize,
        moved: usize,
        steps: &[Stepped],
        h: f32,
        end: f32,
    ) -> bool {
        // How far `range` reaches laid from `s` with no gap.
        let reach = |range: Range<usize>, mut s: f32| {
            let from = s;
            for index in range {
                s += self.step(s, steps[index].advance, h).0;
            }
            s - from
        };
        let region_end = |i: usize| stretches.get(i + 1).map_or(end, |next| next.from);
        let way = |i: usize| stretches[i].travel.is_backward();
        // The slack stretch `i` leaves in its own part of the path.
        let slack = |i: usize| {
            let stretch = &stretches[i];
            (region_end(i) - stretch.from - reach(stretch.steps.clone(), stretch.from)).max(0.0)
        };
        let (a, b) = (k - 1, k);
        // The slack of stretch `i`'s neighbor on the far side, if it is
        // read the way `i` is.
        let beside = |i: Option<usize>, of: usize| match i {
            Some(i) if i < stretches.len() && way(i) == way(of) => slack(i),
            _ => 0.0,
        };
        let (room_before, room_after) = (beside(a.checked_sub(1), a), beside(Some(b + 1), b));
        let (before, after) = (stretches[a].steps.start..moved, moved..stretches[b].steps.end);
        if way(a) == way(b) {
            let needs = reach(before, stretches[a].from) + reach(after, stretches[b].from);
            return needs <= region_end(b) - stretches[a].from + room_before + room_after;
        }
        let (taker, range, room) = if moved < stretches[b].steps.start {
            (b, after, room_after)
        } else {
            (a, before, room_before)
        };
        let from = stretches[taker].from;
        let needs = reach(range, from);
        needs <= region_end(taker) - from + room || needs <= reach(stretches[taker].steps.clone(), from)
    }

    /// Give each stretch room for its clusters (ruling R26): where a
    /// stretch, laid with no gap from where it begins
    /// ([`PathStretch::from`]), would not end before the next begins,
    /// it takes the room it lacks from a neighbor **read the same way** —
    /// both reversed, or neither — since its clusters, run on into that
    /// neighbor's part of the path, read forward there too: first from
    /// the slack the stretch before leaves, if that one is read the same
    /// way, then by moving the next stretch's beginning on. A stretch read
    /// the other way from both its neighbors runs on into the next. What
    /// the last stretch lacks runs past `end`, and phase 2 lays the
    /// placement on one gap instead ([`Spacing::Uniform`]). Returns how
    /// much, all told, ran on into a stretch read the other way: clusters
    /// that, laid there, read backward. `Fit` shrinks until that is none.
    ///
    /// Cost: one walk of each stretch with no gap; no allocation.
    fn borrow_room(
        &self,
        stretches: &mut [PathStretch],
        width: impl Fn(usize) -> f32,
        kept: impl Fn(usize) -> bool,
        end: f32,
        h: f32,
    ) -> f32 {
        let mut astray = 0.0_f32;
        // Where a stretch's clusters end, laid from `s` with no gap.
        let length = |stretch: &PathStretch, mut s: f32| {
            let mut last = s;
            for index in stretch.steps.clone().filter(|&index| kept(index)) {
                last = s + self.step(s, width(index), h).0;
                s = last;
            }
            last
        };
        for k in 0..stretches.len() {
            let next = stretches.get(k + 1).map_or(end, |next| next.from);
            let lacks = length(&stretches[k], stretches[k].from) - next;
            if lacks.is_nan() || lacks <= 0.0 {
                continue;
            }
            let backward = stretches[k].travel.is_backward();
            let mut lacks = lacks;
            if k > 0 && stretches[k - 1].travel.is_backward() == backward {
                let before = &stretches[k - 1];
                let slack = stretches[k].from - length(before, before.from);
                let taken = lacks.min(slack.max(0.0));
                stretches[k].from -= taken;
                lacks -= taken;
            }
            if let Some(next) = stretches.get_mut(k + 1) {
                next.from += lacks.max(0.0);
                if next.travel.is_backward() != backward {
                    astray += lacks.max(0.0);
                }
            }
        }
        astray
    }

    /// Lay `stretches` in reading order (#291 phase 2, rulings R25,
    /// R26): stretch after stretch, a backward stretch's clusters last to
    /// first, each stretch from where it began in step 1
    /// ([`PathStretch::from`]) — or later, if the one before runs on past
    /// that — so it stays in its own part of the path. `spacing` says the
    /// gap between steps inside each stretch ([`Spacing`]); between two
    /// stretches the gap is step 1's, `walk_gap`. Clusters not `kept` are
    /// skipped; `width` gives each cluster's box width; `visit` sees each
    /// one laid: its index, where its step starts, the step and its
    /// direction. `end` is where the last stretch is to end. Returns where
    /// the last step ends (where the first stretch begins, when none is
    /// laid).
    ///
    /// Cost: one step per laid cluster, and per stretch at most
    /// `2 · SOLVE_ROUNDS` measures of it when its spacing is solved; no
    /// allocation.
    #[allow(clippy::too_many_arguments)] // A walk's parts, and what it reports.
    fn lay_reading(
        &self,
        stretches: &[PathStretch],
        width: impl Fn(usize) -> f32,
        kept: impl Fn(usize) -> bool,
        spacing: Spacing,
        walk_gap: f32,
        end: f32,
        h: f32,
        mut visit: impl FnMut(usize, f32, f32, Vec2),
    ) -> f32 {
        let order = |k: usize| {
            let stretch = &stretches[k];
            let places = 0..stretch.steps.len();
            places.map(|place| stretch.at(place)).filter(|&index| kept(index))
        };
        // Where a stretch's last step ends, laid from `s` with `gap`.
        let length = |k: usize, mut s: f32, gap: f32| {
            let mut last = s;
            for index in order(k) {
                last = s + self.step(s, width(index), h).0;
                s = last + gap;
            }
            last
        };
        let (junction, anchored) = match spacing {
            Spacing::Zero => (0.0, true),
            Spacing::Uniform(gap) => (gap, false),
            Spacing::Keep(_) | Spacing::Fill => (walk_gap, true),
        };
        let mut cursor = stretches.first().map_or(0.0, |stretch| stretch.from);
        let mut last = cursor;
        for (k, stretch) in stretches.iter().enumerate() {
            if order(k).next().is_none() {
                continue;
            }
            let start = if anchored {
                cursor.max(stretch.from)
            } else {
                cursor
            };
            let target = stretches.get(k + 1).map_or(end, |next| next.from - junction);
            let fits = |gap: f32| length(k, start, gap) <= target;
            let gap = match spacing {
                Spacing::Zero => 0.0,
                Spacing::Uniform(gap) => gap,
                Spacing::Keep(gap) if fits(gap) => gap,
                Spacing::Keep(gap) if fits(0.0) => self.solve(|g| length(k, start, g) - target, target, gap),
                Spacing::Fill if fits(0.0) => {
                    let guess = (target - length(k, start, 0.0)) / stretch.steps.len().max(2) as f32;
                    self.solve(|g| length(k, start, g) - target, target, guess)
                }
                _ => 0.0,
            };
            let mut s = start;
            // `Fill` ends a stretch at its part's end: one cluster, which no
            // gap can move, is laid there whole.
            let mut clusters = order(k);
            if let (Spacing::Fill, Some(only), None) = (spacing, clusters.next(), clusters.next()) {
                for _ in 0..CHORD_ROUNDS {
                    s = (target - self.step(s, width(only), h).0).max(start);
                }
            }
            for index in order(k) {
                let (step, dir) = self.step(s, width(index), h);
                visit(index, s, step, dir);
                last = s + step;
                s = last + gap;
            }
            cursor = last + junction;
        }
        last
    }

    /// Place `clusters` from `s` with `gap` between steps onto `out`,
    /// each whole: its glyphs share its box, each at its pen position.
    /// Stops before the first cluster whose step would end past the path,
    /// that would pass [`MAX_PLACED_GLYPHS`] — on a budgeted walk, a
    /// ring's or a placement's along an open path, its cap
    /// ([`RingWork::cap`], ruling B17.2a; #313) — or, on a budgeted walk,
    /// that its budget does not admit with phase 2's walks of it held back
    /// ([`RingWork::admits`], #310), and says which.
    fn lay<'c>(
        &self,
        glyphs: &[GlyphMetrics],
        clusters: impl IntoIterator<Item = &'c Cluster>,
        mut s: f32,
        gap: f32,
        out: &mut Laying,
    ) -> Laid {
        #[cfg(test)]
        WALK_GAP.with(|walk| walk.set(gap));
        for cluster in clusters {
            if let Some(work) = self.work {
                if !work.admits(self.path, out.glyphs.len() + cluster.glyphs.len()) {
                    return Laid::Spent;
                }
            }
            let body = self.body_of(cluster);
            let mut trail = out.trail;
            let Taken {
                s: start,
                step,
                dir,
                center,
            } = self.advance(s, body, &mut trail);
            // The same arithmetic, in the same order, as `measure`: a
            // solved spacing that measures within the path must lay
            // within it, to the last bit.
            let end = start + step;
            // An `end` that is not a number overshoots, as it does in
            // `solve_gap`: read as fitting, it would place the cluster and
            // report `Fits(NaN)`. No input reaches it today — every path
            // point is finite (`ArcPath`), and the gaps `lay` is handed are
            // finite (`solve_gap`'s answer, or a spacing `place_on_open`
            // makes finite) — so this holds the next caller to it, not a
            // case a test can construct. (`!(end <= limit)` says the same;
            // clippy's `neg_cmp_op_on_partial_ord` asks for this spelling.)
            if end.is_nan() || end > self.limit {
                return Laid::Overran;
            }
            if out.glyphs.len() + cluster.glyphs.len() > self.work.map_or_else(placed_cap, RingWork::cap) {
                if let Some(work) = self.work {
                    work.reach_cap();
                }
                return Laid::Capped;
            }
            let corner = match (body, center) {
                (Body::Inked { ink, .. }, Some(center)) => {
                    self.ink_at(center, ink) - (ink.min + ink.max) * 0.5 - Vec2::new(0.0, self.baseline)
                }
                (Body::Inked { advance, .. }, None) => {
                    self.corner(start, step, dir, advance, self.line_height)
                }
                (Body::Boxed { w, h }, _) => self.corner(start, step, dir, w, h),
            };
            out.trail = trail;
            out.steps.push(Stepped {
                first: out.glyphs.len(),
                end: out.glyphs.len() + cluster.glyphs.len(),
                s: start,
                step,
                dir,
                advance: cluster.advance,
                corner,
                reading: cluster.reading,
                word_break: cluster.word_break,
                blank: cluster.blank,
                turn: cluster.turn,
                letter: cluster.letter,
            });
            for index in cluster.glyphs.clone() {
                out.glyphs.push(PlacedGlyph {
                    glyph: index as u32,
                    pos: corner + Vec2::new(glyphs[index].x - cluster.left, 0.0),
                });
            }
            if let Some(work) = self.work {
                work.set(cluster.glyphs.len());
            }
            s = self.after_gap(end, gap);
            out.trail.space(gap);
        }
        Laid::Fits(s)
    }

    /// The readable rule (#291, rulings R25, R25.1, R26), phase 2: lay
    /// the clusters step 1 laid in **reading order** — every leftward and
    /// upward stretch's clusters reversed — so every stretch reads left to
    /// right or top to bottom.
    ///
    /// Step 1, the fit mode's walk in `walked`, decided which clusters
    /// are placed and which stretch each belongs to
    /// ([`stretches`](Self::stretches)), a torn word moved whole into one of its two
    /// stretches; that membership is frozen here. Each stretch is laid in
    /// its own part of the path, from where step 1 began it, borrowing
    /// room from a neighbor read its way where it needs more
    /// ([`borrow_room`](Self::borrow_room)), its spacing solved there ([`Spacing`]):
    ///
    /// - [`Ends::Exactly`] (`Spread`, `Fit`): each stretch ends where its
    ///   part does, so the last ends where step 1 ended;
    /// - [`Ends::Within`] (`Once`): each keeps step 1's spacing
    ///   where that fits its part, and takes less where not.
    ///
    /// Where the stretches cannot each keep to their parts even with no
    /// gap, they are laid on one from the next with one spacing, solved
    /// for the whole placement as above ([`Spacing::Uniform`], ruling
    /// R25). Spacing never goes below a zero gap: glyphs never overlap.
    /// Where even a zero gap passes the path's end, the placement is cut,
    /// the way `Fit` cuts text too long at `min` (§6.4 step 4): whole
    /// filler copies from the end first, and only
    /// then the text, its last-read cluster first (ruling R9.4). That is
    /// the one case in which the readable glyphs are not step 1's: they
    /// are step 1's less the clusters cut at the end.
    ///
    /// `laying.glyphs` keeps step 1's order — the text's — so a glyph's
    /// index means what it meant; only positions move (and a cut removes
    /// clusters).
    ///
    /// Cost: O(clusters) to classify, snap and borrow, and once per lay;
    /// each stretch's spacing solve and the pooled one take at most
    /// `2 · SOLVE_ROUNDS` lays of what they solve, a cut a logarithmic
    /// number more. A few `Vec`s of one entry per cluster or stretch;
    /// nothing beyond the classification when no stretch is reversed.
    fn readable(
        &self,
        walked: Walked,
        closed: bool,
        trace: Option<&mut Trace>,
    ) -> (Option<ShapedRun>, PlacedRun) {
        let Walked {
            run,
            laying,
            mut truncated,
            gap,
            ends,
            text,
            copy,
            slack,
            whole_words,
        } = walked;
        let steps = &laying.steps;
        let walked_end = steps.last().map_or(0.0, |step| step.s + step.step);
        let (spacing, end) = match ends {
            Ends::Exactly => (Spacing::Fill, walked_end),
            Ends::Within => (
                Spacing::Keep(gap),
                self.runs_on(steps, self.line_height, walked_end),
            ),
        };
        let mut stretches = self.stretches(steps, self.line_height, end, whole_words);
        let mut trace = trace;
        if let Some(trace) = trace.as_deref_mut() {
            let mut walked_stretches: Vec<Range<usize>> = Vec::new();
            let travels = self.travels(steps, self.line_height);
            for (index, step) in steps.iter().enumerate() {
                match walked_stretches.last_mut() {
                    Some(range) if travels[index] == travels[index - 1] => range.end = step.end,
                    _ => walked_stretches.push(step.first..step.end),
                }
            }
            trace.walked_stretches = walked_stretches;
            trace.walked = laying.glyphs.clone();
            trace.chords = steps.iter().map(|step| step.dir).collect();
            trace.stretches = traced_stretches(&stretches, steps);
        }
        // A flow with no letter or digit — an ornament — has no reading
        // direction, and a `closed` ring laid here is one (`place`): it is
        // placed as walked (ruling R29), its rhythm whole where a reversed
        // stretch would turn it about.
        let reads = !closed && steps.iter().any(|step| step.letter);
        if !reads || !stretches.iter().any(PathStretch::is_reversed) {
            if let Some(trace) = trace {
                trace.laid = steps.iter().map(|step| (step.s, step.step)).collect();
            }
            let placed = PlacedRun {
                glyphs: laying.glyphs,
                truncated,
                pushed: 0.0,
                beads: Vec2::ZERO,
            };
            return (run, placed);
        }
        let limit = (self.limit + slack).max(walked_end);
        self.borrow_room(
            &mut stretches,
            |index| steps[index].advance,
            |_| true,
            end,
            self.line_height,
        );
        let mut kept = vec![true; steps.len()];
        let width = |index: usize| steps[index].advance;
        let h = self.line_height;
        // Where the kept clusters end, laid with `spacing`.
        let measure = |spacing: Spacing, kept: &[bool]| {
            let keep = |index: usize| kept[index];
            self.lay_reading(&stretches, width, keep, spacing, gap, end, h, |_, _, _, _| {})
        };
        let spacing = if measure(spacing, &kept) <= limit {
            spacing
        } else {
            // Some stretch cannot keep its own part of the path: lay them
            // on one from the next with one gap, so the slack of every
            // stretch serves any (ruling R25).
            let pooled = |gap: f32| measure(Spacing::Uniform(gap), &kept);
            let gap = match ends {
                Ends::Exactly if pooled(0.0) <= walked_end => {
                    self.solve(|g| pooled(g) - walked_end, walked_end, gap)
                }
                Ends::Within if pooled(gap) <= limit => gap,
                Ends::Within if pooled(0.0) <= end => self.solve(|g| pooled(g) - end, end, gap),
                _ => 0.0,
            };
            if pooled(gap) > limit {
                let shortest = |kept: &[bool]| measure(Spacing::Uniform(0.0), kept);
                truncated |= self.cut(steps, text, copy, &mut kept, &shortest, limit);
            }
            Spacing::Uniform(gap)
        };
        let lay = Lay {
            stretches: &stretches,
            kept: &kept,
            spacing,
            walk_gap: gap,
            end,
        };
        if let Some(trace) = trace {
            let mut laid = Vec::with_capacity(steps.len());
            let width = |index: usize| steps[index].advance;
            let keep = |index: usize| kept[index];
            self.lay_reading(&stretches, width, keep, spacing, gap, end, h, |_, s, step, _| {
                laid.push((s, step));
            });
            trace.laid = laid;
        }
        self.lay_readable(laying, &lay, run, truncated)
    }

    /// Each step's [`Travel`] (#291 step 2).
    ///
    /// A step is rightward when `cos θ > ε`, leftward when `cos θ < −ε`
    /// ([`VERTICAL_EPSILON`], cos 45°); otherwise it is steep. A run of
    /// steep steps is a vertical stretch — downward or upward by where it
    /// ends against where it starts — only when it is clearly entered: it
    /// spans [`VERTICAL_MIN_LINES`] line heights, or it is every step
    /// there is. A shorter run is the hysteresis's case, a tight turn
    /// through vertical: it makes no stretch of its own, and each of its
    /// steps joins the horizontal stretch whose way it moves (`cos θ > 0`
    /// rightward, `< 0` leftward), so the boundary between the stretches
    /// before and after it sits where the turn passes plumb. A step with
    /// no horizontal motion at all joins the stretch that reads it top to
    /// bottom: rightward going down, leftward going up.
    ///
    /// Cost: O(steps); one allocation.
    fn travels(&self, steps: &[Stepped], line_height: f32) -> Vec<Travel> {
        let near_vertical = |dir: Vec2| dir.x.abs() <= VERTICAL_EPSILON;
        let horizontal = |dir: Vec2| {
            if dir.x > 0.0 || (dir.x == 0.0 && dir.y >= 0.0) {
                Travel::Rightward
            } else {
                Travel::Leftward
            }
        };
        let mut travels = Vec::with_capacity(steps.len());
        let mut i = 0;
        while i < steps.len() {
            if !near_vertical(steps[i].dir) {
                travels.push(horizontal(steps[i].dir));
                i += 1;
                continue;
            }
            let mut j = i + 1;
            while j < steps.len() && near_vertical(steps[j].dir) {
                j += 1;
            }
            let run = &steps[i..j];
            let span = run[run.len() - 1].s + run[run.len() - 1].step - run[0].s;
            let every_step = i == 0 && j == steps.len();
            if every_step || span >= VERTICAL_MIN_LINES * line_height {
                let fall: f32 = run.iter().map(|step| step.dir.y * step.step).sum();
                let travel = if fall >= 0.0 {
                    Travel::Downward
                } else {
                    Travel::Upward
                };
                travels.extend(std::iter::repeat_n(travel, run.len()));
            } else {
                travels.extend(run.iter().map(|step| horizontal(step.dir)));
            }
            i = j;
        }
        travels
    }

    /// Where the last stretch's part of the path ends when the text ends
    /// short of the path, at `walked_end` (#291): as far as the path runs
    /// on the way that stretch is read, and no further. Past that, the
    /// path turns — the bottom of a U-turn, the middle of an S — and a
    /// cluster moved on into the turn
    /// ([`snap_to_words`](Self::snap_to_words), [`borrow_room`](Self::borrow_room)) would be
    /// laid where the path runs the other way and read backward. The path
    /// beyond `walked_end` is stepped one line height at a time and
    /// classified with the walk's own steps before it
    /// ([`travels`](Self::travels)), so a short turn through vertical joins the
    /// stretches beside it as it would in the walk. The path's end when
    /// it runs the last stretch's way all along, or nothing was walked.
    ///
    /// Cost: one step per line height of path past `walked_end`, and one
    /// classification of the walk's steps and those; one `Vec`.
    fn runs_on(&self, steps: &[Stepped], h: f32, walked_end: f32) -> f32 {
        let length = self.path.length();
        let Some(last) = steps.last() else {
            return length;
        };
        if h.is_nan() || h <= 0.0 || walked_end >= length {
            return length;
        }
        let mut probe: Vec<Stepped> = steps.to_vec();
        let mut s = walked_end;
        while s < length && probe.len() < steps.len() + MAX_RUN_ON_STEPS {
            let (step, dir) = self.step(s, h, h);
            if step.is_nan() || step <= 0.0 {
                break;
            }
            probe.push(Stepped {
                s,
                step,
                dir,
                ..*last
            });
            s += step;
        }
        let travels = self.travels(&probe, h);
        let way = travels[steps.len() - 1];
        travels[steps.len()..]
            .iter()
            .zip(&probe[steps.len()..])
            .find(|(travel, _)| **travel != way)
            .map_or(length, |(_, step)| step.s)
    }

    /// Where step 1's `steps`, laid again in reading order with no gap,
    /// end, and how far phase 2 lets them go: the end of step 1's walk,
    /// or the path's limit if that is further
    /// ([`readable`](Self::readable)). The first past the second is a placement phase
    /// 2 must cut.
    ///
    /// Cost: one classification and one walk; nothing allocated beyond
    /// them when no stretch is reversed.
    fn readable_extent(&self, steps: &[Stepped], slack: f32) -> (f32, f32) {
        let walked_end = steps.last().map_or(0.0, |step| step.s + step.step);
        let limit = (self.limit + slack).max(walked_end);
        let mut stretches = self.stretches(steps, self.line_height, walked_end, true);
        if !stretches.iter().any(PathStretch::is_reversed) {
            return (walked_end, limit);
        }
        let astray = self.borrow_room(
            &mut stretches,
            |index| steps[index].advance,
            |_| true,
            walked_end,
            self.line_height,
        );
        let width = |index: usize| steps[index].advance;
        let read = self.lay_reading(
            &stretches,
            width,
            |_| true,
            Spacing::Zero,
            0.0,
            walked_end,
            self.line_height,
            |_, _, _, _| {},
        );
        (self.crowded(read, astray), limit)
    }

    /// Cut the readable placement until, at a zero gap, it ends within
    /// `limit` (ruling R25): drop whole `copy`-cluster units of the
    /// clusters after the first `text` — filler copies, or repeat
    /// clusters — from the end first, then the text's clusters, last
    /// read first (ruling R9.4). Marks the dropped clusters in `kept` and
    /// says whether text was cut. `measure` is the readable lay with no
    /// gap, the shortest it can be.
    ///
    /// Cost: a binary search over the units, one readable walk and one
    /// pass over `kept` per probe: O(clusters · log clusters).
    #[allow(clippy::too_many_arguments)] // The walk's parts, as `readable` holds them.
    fn cut(
        &self,
        steps: &[Stepped],
        text: usize,
        copy: usize,
        kept: &mut [bool],
        measure: &dyn Fn(&[bool]) -> f32,
        limit: f32,
    ) -> bool {
        let text = text.min(steps.len());
        // The clusters in the order they are dropped, and where each unit
        // of that order ends.
        let mut drop: Vec<usize> = Vec::with_capacity(steps.len());
        let mut units: Vec<usize> = Vec::new();
        let mut end = steps.len();
        while end > text {
            let begin = end.saturating_sub(copy.max(1)).max(text);
            drop.extend(begin..end);
            units.push(drop.len());
            end = begin;
        }
        let copy_units = units.len();
        let mut read: Vec<usize> = (0..text).collect();
        read.sort_by_key(|&index| std::cmp::Reverse(steps[index].reading));
        for index in read {
            drop.push(index);
            units.push(drop.len());
        }
        let keep_all_but = |count: usize, kept: &mut [bool]| {
            kept.fill(true);
            for &index in &drop[..count] {
                kept[index] = false;
            }
        };
        // `over` drops units that still overrun (none, just seen);
        // `fits` drops units that end within `limit` (all of them do).
        let (mut over, mut fits) = (0usize, units.len());
        while fits - over > 1 {
            let middle = over + (fits - over) / 2;
            keep_all_but(units[middle - 1], kept);
            if measure(kept) <= limit {
                fits = middle;
            } else {
                over = middle;
            }
        }
        keep_all_but(if fits == 0 { 0 } else { units[fits - 1] }, kept);
        fits > copy_units
    }

    /// Lay `laying`'s clusters as `lay` says
    /// ([`lay_reading`](Self::lay_reading)): each cluster's glyphs move with its box, and
    /// a cluster not kept is removed. The glyphs keep step 1's order.
    fn lay_readable(
        &self,
        mut laying: Laying,
        lay: &Lay<'_>,
        run: Option<ShapedRun>,
        truncated: bool,
    ) -> (Option<ShapedRun>, PlacedRun) {
        let h = self.line_height;
        let steps = &laying.steps;
        let glyphs = &mut laying.glyphs;
        let width = |index: usize| steps[index].advance;
        self.lay_reading(
            lay.stretches,
            width,
            |index| lay.kept[index],
            lay.spacing,
            lay.walk_gap,
            lay.end,
            h,
            |index, s, length, dir| {
                let step = steps[index];
                let moved = self.corner(s, length, dir, step.advance, h) - step.corner;
                for glyph in &mut glyphs[step.first..step.end] {
                    glyph.pos += moved;
                }
            },
        );
        let kept = lay.kept;
        let glyphs = if kept.iter().all(|&keep| keep) {
            laying.glyphs
        } else {
            laying
                .steps
                .iter()
                .zip(kept)
                .filter(|(_, &keep)| keep)
                .flat_map(|(step, _)| laying.glyphs[step.first..step.end].iter().copied())
                .collect()
        };
        (
            run,
            PlacedRun {
                glyphs,
                truncated,
                pushed: 0.0,
                beads: Vec2::ZERO,
            },
        )
    }

    /// [`lay`](Self::lay) `clusters`; when they overrun, lay instead the
    /// longest prefix of them in reading order that fits, in visual order
    /// (ruling R9.4). Returns how the final lay stopped and whether text
    /// was cut. On a budgeted walk, a ring's or a placement's along an
    /// open path (#313), a search cut short by its budget or its cap
    /// rather than by the path — a probe stopped by either, whose prefix
    /// may have fit the path — says so: [`Laid::Spent`] or
    /// [`Laid::Capped`], whatever its final lay, which keeps the prefix
    /// that fit (ruling B17.1b; review 5761697746: a ring whose every probe
    /// found its budget spent kept no cluster and reported nothing). A
    /// frame line's search reads a capped probe as one that overran. On
    /// every walk, clusters that pass the cap are cut as clusters that
    /// pass the path's end are — the longest prefix in reading order that
    /// fits under it — and the cut says so ([`Laid::Capped`]).
    ///
    /// Cost: one lay when everything fits; otherwise a sort of the
    /// clusters by reading order and a binary search over the prefix
    /// length, O(log clusters) more lays.
    fn lay_or_cut(
        &self,
        glyphs: &[GlyphMetrics],
        clusters: &[Cluster],
        s: f32,
        gap: f32,
        out: &mut Laying,
    ) -> (Laid, bool) {
        let mark = out.mark();
        // The worst stop of a lay below that a ring's budget or the cap
        // stopped, not the path.
        let mut stopped = None;
        match self.lay(glyphs, clusters, s, gap, out) {
            Laid::Overran => {}
            // The cap reached part way through the whole lay: what it
            // reached is a prefix in visual order too, so the cap cuts as
            // the path does — the longest prefix in reading order that
            // fits under it — and says so (`Laid::Capped`).
            Laid::Capped => stopped = Some(Laid::Capped),
            // A ring's budget spent part way through the whole lay leaves
            // none of it, as below: what it reached is a prefix in visual
            // order, which need not be one in reading order (review
            // 5800041728).
            Laid::Spent => {
                out.truncate(mark);
                return (Laid::Spent, false);
            }
            laid => return (laid, false),
        }
        let mut order: Vec<usize> = (0..clusters.len()).collect();
        order.sort_by_key(|&index| clusters[index].reading);
        let mut rank = vec![0usize; clusters.len()];
        for (position, &index) in order.iter().enumerate() {
            rank[index] = position;
        }
        let lay_prefix = |keep: usize, out: &mut Laying| {
            out.truncate(mark);
            let kept = clusters
                .iter()
                .zip(&rank)
                .filter(|(_, &r)| r < keep)
                .map(|(c, _)| c);
            self.lay(glyphs, kept, s, gap, out)
        };
        // `fits` keeps a prefix that fits (none trivially does); `overruns`
        // one that does not (all of them, just seen), or that a ring's
        // budget or its cap stopped: `stopped`, the worst such stop.
        let (mut fits, mut overruns) = (0usize, clusters.len());
        while overruns - fits > 1 {
            let middle = fits + (overruns - fits) / 2;
            match lay_prefix(middle, out) {
                Laid::Fits(_) => fits = middle,
                Laid::Overran => overruns = middle,
                stop @ (Laid::Capped | Laid::Spent) => {
                    overruns = middle;
                    if self.work.is_some() && stopped != Some(Laid::Spent) {
                        stopped = Some(stop);
                    }
                }
            }
        }
        let laid = lay_prefix(fits, out);
        // A ring's budget spent part way through the prefix leaves none of
        // it: a part of a prefix in visual order need not be one in
        // reading order (#310).
        if laid == Laid::Spent {
            out.truncate(mark);
        }
        match (laid, stopped) {
            (Laid::Fits(_), Some(stop)) => (stop, true),
            _ => (laid, true),
        }
    }
}

/// The stretches as a [`Trace`] reports them: each non-empty one's
/// travel, glyphs, and the part of the path step 1 gave it.
fn traced_stretches(stretches: &[PathStretch], steps: &[Stepped]) -> Vec<TracedStretch> {
    stretches
        .iter()
        .filter(|stretch| !stretch.steps.is_empty())
        .map(|stretch| {
            let (head, tail) = (steps[stretch.steps.start], steps[stretch.steps.end - 1]);
            TracedStretch {
                travel: stretch.travel,
                glyphs: head.first..tail.end,
                from: head.s,
                to: tail.s + tail.step,
            }
        })
        .collect()
}

/// One stretch of a placement as phase 2 lays it (#291).
#[derive(Clone, Debug)]
struct PathStretch {
    travel: Travel,
    /// Its clusters: a range of step indices, in step 1's order.
    steps: Range<usize>,
    /// Where along the path it begins: where step 1 began its first
    /// cluster, before [`PathWalk::snap_to_words`] moved any word across its
    /// boundary. Phase 2 starts it here — earlier only where it borrows
    /// room from the stretch before ([`PathWalk::borrow_room`]), later
    /// where the stretch before runs on past it.
    from: f32,
    /// Its clusters in the order a line of text sets them, first to last
    /// as it is read, where that is not the order they are read in: a
    /// level stretch of a text written right to left that holds words
    /// written left to right ([`leftward`]).
    order: Option<Vec<usize>>,
}

impl PathStretch {
    /// Whether it is laid reversed and that changes anything: a backward
    /// stretch of more than one cluster. Or whether it holds words that
    /// read the other way ([`order`](Self::order)).
    fn is_reversed(&self) -> bool {
        self.order.is_some() || self.travel.is_backward() && self.steps.len() > 1
    }

    /// The step index laid `place`th along the path: its clusters as
    /// [`order`](Self::order) sets them, last to first on a backward
    /// stretch. Cost: O(1).
    fn at(&self, place: usize) -> usize {
        let place = if self.travel.is_backward() {
            self.steps.len() - 1 - place
        } else {
            place
        };
        match &self.order {
            Some(order) => order[place],
            None => self.steps.start + place,
        }
    }

    /// Set [`order`](Self::order), the stretch being these of `steps`: a
    /// level one's by its clusters' nesting ([`leftward::reordered`]). A
    /// steep one reads downward whatever its words' direction.
    fn set_order(&mut self, steps: &[Stepped]) {
        let steps = &steps[self.steps.clone()];
        let level = matches!(self.travel, Travel::Rightward | Travel::Leftward);
        self.order = None;
        if level && steps.iter().any(|step| step.turn > 0) {
            let nested: Vec<(u8, bool)> = steps.iter().map(|step| (step.turn, step.blank)).collect();
            self.order = leftward::reordered(&nested)
                .map(|order| order.into_iter().map(|at| self.steps.start + at).collect());
        }
    }
}

/// Place `run` around the closed `path` (a frame ring), from `start`
/// in `direction`, as `fit` and `layout` say (#239 §5, §6).
///
/// A ring in `Once`, `Spread` or `Fit` is text, set in two lines (#291,
/// ruling R27) and ignoring `start` and `direction`: R27 parts and sizes
/// it, and each line runs along its half of the outline split on the
/// diagonal (ruling R33) — the first from the top-left junction over
/// the top and down the right side, the second from it down the left
/// side and along the bottom; for a text written right to left both are
/// mirrored, from the top right (ruling B65.1) — with even ink tracking
/// (ruling R32). At [`LineSpan::NATURAL`] a line is at its font's own gap,
/// centered on its half's apex; above it, its ends move from there toward
/// the junctions by `span`, each junction a visible break of two word
/// gaps (ruling R33.1). `sides` closes what the lines leave round the
/// junctions with an ornament.
/// A `Repeat` ring of letters is laid as two such lines, whole copies in
/// each and no break where they meet (ruling B63.1): `start` and
/// `direction` do not apply to it. One of marks is walked whole from
/// `start`, `layout.spacing` more between its steps.
///
/// With `outward`, each cluster is pushed off the outline by half its
/// extent along the outward normal, so the ring sits outside the
/// outline; without, cluster centers sit on it. A ring placed around
/// `offset(outline, ring_offset(...))` clears the rings inside it.
/// "Fits" means the last cluster's step ends at or before the path's
/// length: the start point is not reused.
///
/// `flow` is the flow's own resolved style (sizes in points), read to
/// shape a `Once` filler (ruling R6) and a frame's sides. `fs` is the
/// caller's lease on the font system: `Fit` (reshaping at the fitted
/// size), a filler, sides and a line's ink measure take the lock from
/// it to shape or scale glyphs, and a walk or a lay, which reads no
/// font, gives it back ([`FontSystemLease::unlocked`], #308), so the
/// lease may hold nothing when this returns.
///
/// Returns the run the placement refers to when it is not `run` — the
/// rescaled run for `Fit`, `run` plus one shaped copy of a filler or a
/// frame's side ornament, each a line of its own — and the placement.
///
/// Cost: one arc-length path (O(1) for a rounded rectangle or a circle,
/// a table for an ellipse); O(clusters placed) steps, each a handful of
/// path lookups; `Spread` and `Fit` measure the run a bounded number of
/// times more to solve their end condition, and a cut a logarithmic
/// number; `Fit` and a filler shape once. A line along its half solves
/// its tracking by bisection, and its junction clearance in a few
/// rounds more (`halves::place_halves`).
#[allow(clippy::too_many_arguments)] // #239's signature, as amended by rulings R6 and R32.
pub fn place_on_closed(
    run: &ShapedRun,
    path: &Outline,
    start: StartPoint,
    direction: Direction,
    fit: &FitMode,
    layout: &RingLayout,
    outward: bool,
    flow: &ResolvedText,
    fs: &mut FontSystemLease,
) -> (Option<ShapedRun>, PlacedRun) {
    place_on_closed_traced(run, path, start, direction, fit, layout, outward, flow, fs, None)
}

/// [`place_on_closed`], filling `trace` with what the walk did: the
/// test seam for the readable rule (#291).
#[allow(clippy::too_many_arguments)] // `place_on_closed`'s, and the trace.
pub(crate) fn place_on_closed_traced(
    run: &ShapedRun,
    path: &Outline,
    start: StartPoint,
    direction: Direction,
    fit: &FitMode,
    layout: &RingLayout,
    outward: bool,
    flow: &ResolvedText,
    fs: &mut FontSystemLease,
    trace: Option<&mut Trace>,
) -> (Option<ShapedRun>, PlacedRun) {
    place_on_closed_capped(
        run,
        path,
        start,
        direction,
        fit,
        layout,
        outward,
        flow,
        fs,
        MAX_PLACED_GLYPHS,
        trace,
    )
}

/// [`place_on_closed_traced`], a `Repeat` ring laying at most `ring_cap`
/// glyphs, and its budget scaled by no more ([`MAX_PLACED_GLYPHS`] at
/// most; ruling B17.2a): what the flow fuzzers lay a ring with, so that
/// its work fits what an input may take whatever its text and outline. A
/// ring its cap stops is short ([`RingLoss::Short`]). Every other fit
/// mode is laid as [`place_on_closed_traced`] lays it.
#[allow(clippy::too_many_arguments)] // `place_on_closed_traced`'s, and the cap.
pub(crate) fn place_on_closed_capped(
    run: &ShapedRun,
    path: &Outline,
    start: StartPoint,
    direction: Direction,
    fit: &FitMode,
    layout: &RingLayout,
    outward: bool,
    flow: &ResolvedText,
    fs: &mut FontSystemLease,
    ring_cap: usize,
    trace: Option<&mut Trace>,
) -> (Option<ShapedRun>, PlacedRun) {
    let laid = lay_on_closed(
        run, path, start, direction, fit, layout, outward, flow, fs, ring_cap, trace,
    );
    #[cfg(test)]
    identity::note(&laid);
    laid
}

/// [`place_on_closed_capped`]'s placement, which a test notes for the
/// identity dump (`identity::note`) as it returns.
#[allow(clippy::too_many_arguments)] // `place_on_closed_capped`'s.
fn lay_on_closed(
    run: &ShapedRun,
    path: &Outline,
    start: StartPoint,
    direction: Direction,
    fit: &FitMode,
    layout: &RingLayout,
    outward: bool,
    flow: &ResolvedText,
    fs: &mut FontSystemLease,
    ring_cap: usize,
    mut trace: Option<&mut Trace>,
) -> (Option<ShapedRun>, PlacedRun) {
    if !matches!(fit, FitMode::Repeat) {
        return halves::place_halves(run, path, fit, layout, outward, flow, fs, trace);
    }
    if layout.directional.is_set() {
        if let Some(laid) = directional::place_directional(
            run,
            path,
            layout,
            outward,
            flow,
            fs,
            ring_cap,
            trace.as_deref_mut(),
        ) {
            return laid;
        }
    }
    if run.glyphs.iter().any(|glyph| glyph.letter) {
        let laid = halves::letters::place_letter_ring(
            run,
            path,
            open_spacing(layout.spacing),
            outward,
            flow,
            fs,
            ring_cap,
            trace.as_deref_mut(),
        );
        if let Some(laid) = laid {
            return (None, laid);
        }
    }
    let spacing = table_spacing(run, fit, flow);
    let arc = ArcPath::closed(path, start, direction, spacing);
    // A directional ring round an outline too long to lay has no runs and
    // comes here, to be laid as a ring of its spans (`directional::runs`);
    // its vertical text and its corners are glyphs it would lay, its
    // spans empty or not (#363, ruling B42.1 §3).
    if arc.too_long() && lays_a_directional_glyph(&layout.directional) {
        return (None, too_long_to_lay(trace, arc.table_samples()));
    }
    // A gap past the whole outline lays one copy: the walk stops at the
    // first step that ends past the path (`PathWalk::lay`).
    let gap = if layout.spacing.is_finite() {
        layout.spacing.max(0.0)
    } else {
        0.0
    };
    place(run, &arc, true, fit, gap, outward, flow, fs, ring_cap, trace)
}

/// Place `run` along the open `path` (a connector or a link) — a
/// [`Curve`], or a chain of them — from its source end, as `fit` says,
/// with `spacing` between clusters (#239 §5, §6).
///
/// Cluster centers sit on the curve. `spacing` is the gap between steps
/// for `Once` and `Repeat` (and between filler copies); `Spread` and
/// `Fit` solve the gap that fills the curve, which replaces it (ruling
/// R6, reading 7).
///
/// `flow`, `fs` and the return value are as for [`place_on_closed`].
///
/// Cost: as [`place_on_closed`]; the path is O(1) for a line and a table
/// for a Bézier.
pub fn place_on_open(
    run: &ShapedRun,
    curve: &(impl AsRef<[Curve]> + ?Sized),
    fit: &FitMode,
    spacing: f32,
    flow: &ResolvedText,
    fs: &mut FontSystemLease,
) -> (Option<ShapedRun>, PlacedRun) {
    place_on_open_traced(run, curve, fit, spacing, flow, fs, None)
}

/// Take the `steps` one placement along an open path took from
/// [`LINE_CEILING`], and set [`LINE_CUT`] where that is more than it has
/// left. Test and fuzz builds only. O(1).
#[cfg(any(test, fuzzing))]
fn take_from_line_ceiling(steps: usize) {
    LINE_CEILING.with(|ceiling| {
        let Some(left) = ceiling.get() else { return };
        ceiling.set(Some(left.saturating_sub(steps)));
        if steps > left {
            LINE_CUT.with(|cut| cut.set(true));
        }
    });
}

/// [`place_on_open`], filling `trace` with what the walk did: the test
/// seam for the readable rule (#291).
pub(crate) fn place_on_open_traced(
    run: &ShapedRun,
    curve: &(impl AsRef<[Curve]> + ?Sized),
    fit: &FitMode,
    spacing: f32,
    flow: &ResolvedText,
    fs: &mut FontSystemLease,
    trace: Option<&mut Trace>,
) -> (Option<ShapedRun>, PlacedRun) {
    place_on_open_capped(run, curve, fit, spacing, flow, fs, MAX_PLACED_GLYPHS, trace)
}

/// [`place_on_open_traced`], laying at most `cap` glyphs, and its budget
/// scaled by no more ([`MAX_PLACED_GLYPHS`] at most; #313, as ruling
/// B17.2a has a ring's): what a connector and a link are laid with,
/// at most [`MAX_LINE_GLYPHS`] (#316), and what the flow fuzzers lay an
/// open path's placement with, so that its work fits what an input may
/// take whatever its text and its path. A placement its cap stops is
/// short ([`RingLoss::Short`]).
///
/// `trace` is of the text as laid: one written right to left along the
/// path's mirror image, its clusters listed as they are read
/// ([`leftward::read`]).
#[allow(clippy::too_many_arguments)] // `place_on_open_traced`'s, and the cap.
pub(crate) fn place_on_open_capped(
    run: &ShapedRun,
    curve: &(impl AsRef<[Curve]> + ?Sized),
    fit: &FitMode,
    spacing: f32,
    flow: &ResolvedText,
    fs: &mut FontSystemLease,
    cap: usize,
    trace: Option<&mut Trace>,
) -> (Option<ShapedRun>, PlacedRun) {
    place_on_open_parted(
        run,
        curve,
        Clearings::default(),
        fit,
        spacing,
        flow,
        fs,
        cap,
        trace,
    )
}

/// One placement along an open path, as a harness holds it to its own bound
/// (#397): what it was given, and the glyph steps it took. Test and fuzz
/// builds only.
#[cfg(any(test, fuzzing))]
#[derive(Clone, Debug)]
pub(crate) struct OpenLay {
    run: ShapedRun,
    curves: Vec<Curve>,
    fit: FitMode,
    spacing: f32,
    flow: ResolvedText,
    /// The glyph steps it took, its reshapes included.
    pub(crate) steps: usize,
}

#[cfg(any(test, fuzzing))]
impl OpenLay {
    /// The most glyph steps it may take: [`open_work_steps`] of what it was
    /// given, which states the cost.
    pub(crate) fn allowed(&self, fs: &mut FontSystem) -> usize {
        open_work_steps(&self.run, &self.curves, &self.fit, self.spacing, &self.flow, fs)
    }
}

/// `lay`, and the glyph steps its one placement took by `most`, a counter of
/// the most a placement took ([`MOST_RING_LAY`], [`MOST_OPEN_LAY`]), which
/// still holds the most of all after it. Of several placements, the most any
/// one took. Test and fuzz builds only. O(`lay`).
#[cfg(any(test, fuzzing))]
pub(crate) fn steps_of<R>(
    most: &'static std::thread::LocalKey<std::cell::Cell<usize>>,
    lay: impl FnOnce() -> R,
) -> (R, usize) {
    let before = most.replace(0);
    let laid = lay();
    let steps = most.get();
    most.set(before.max(steps));
    (laid, steps)
}

/// [`place_on_open_capped`], a line of letters that repeats laying nothing
/// where it is `clear` (#443): it opens there for a line that crosses it or
/// for a label, between two of its words.
#[allow(clippy::too_many_arguments)] // `place_on_open_capped`'s, and the openings.
pub(crate) fn place_on_open_parted(
    run: &ShapedRun,
    curve: &(impl AsRef<[Curve]> + ?Sized),
    clear: Clearings<'_>,
    fit: &FitMode,
    spacing: f32,
    flow: &ResolvedText,
    fs: &mut FontSystemLease,
    cap: usize,
    trace: Option<&mut Trace>,
) -> (Option<ShapedRun>, PlacedRun) {
    let lay = || lay_on_open(run, curve, clear, fit, spacing, flow, fs, cap, trace);
    #[cfg(any(test, fuzzing))]
    let lay = || {
        let (laid, steps) = steps_of(&MOST_OPEN_LAY, lay);
        OPEN_LAYS.with_borrow_mut(|lays| {
            if let Some(lays) = lays {
                lays.push(OpenLay {
                    run: run.clone(),
                    curves: curve.as_ref().to_vec(),
                    fit: fit.clone(),
                    spacing,
                    flow: flow.clone(),
                    steps,
                });
            }
        });
        laid
    };
    lay()
}

/// [`place_on_open_parted`]'s lay, which a harness's record is made round
/// (`OpenLay`).
#[allow(clippy::too_many_arguments)] // `place_on_open_parted`'s.
fn lay_on_open(
    run: &ShapedRun,
    curve: &(impl AsRef<[Curve]> + ?Sized),
    clear: Clearings<'_>,
    fit: &FitMode,
    spacing: f32,
    flow: &ResolvedText,
    fs: &mut FontSystemLease,
    cap: usize,
    mut trace: Option<&mut Trace>,
) -> (Option<ShapedRun>, PlacedRun) {
    if matches!(fit, FitMode::Repeat) && run.glyphs.iter().any(|glyph| glyph.letter) {
        let curves = curve.as_ref();
        let spacing = open_spacing(spacing);
        let cap = cap.min(placed_cap());
        let trace = trace.as_deref_mut();
        let laid = halves::letters::place_letter_line(run, curves, clear, spacing, flow, fs, cap, trace);
        if let Some(laid) = laid {
            let laid = (None, laid);
            #[cfg(test)]
            identity::note(&laid);
            return laid;
        }
    }
    let spacing = open_spacing(spacing);
    // A text written right to left is laid as its mirror image is, along
    // the path's (#430): one written left to right, turned about.
    let laid = if let Some(listed) = leftward::read(run) {
        let arc = open_path(&listed, &leftward::turned(curve.as_ref()), fit, flow);
        let (own, mut placed) = place(&listed, &arc, false, fit, spacing, false, flow, fs, cap, trace);
        leftward::mirror_boxes(&mut placed.glyphs, own.as_ref().unwrap_or(&listed), 0.0);
        (leftward::drawn(&listed, own, &mut placed.glyphs), placed)
    } else {
        let arc = open_path(run, curve, fit, flow);
        place(run, &arc, false, fit, spacing, false, flow, fs, cap, trace)
    };
    #[cfg(test)]
    identity::note(&laid);
    laid
}

/// The most glyph steps one reshape of `run` charges a placement along an
/// open path in `fit` and `flow`'s style (#387), which its budget does not
/// bound: a `Fit`'s at any scale (`halves::predicted_resizing_steps`, the
/// reshape's own gate predicting whether it shapes), or a `Once` filler's
/// shaping with the text (`lines::filling`, the function the placement
/// shapes and charges with), `.notdef` passes and all. Nothing for any
/// other fit. A placement reads its budget before each further round of
/// a `Fit`, so at most one such reshape runs past it. It records the most
/// one charged (`Trace::reshaped`): this, where it reshaped, and nothing
/// where it made none.
///
/// Cost: for a `Fit`, O(its glyphs); for a `Once` with a filler, a shaping
/// of the text and the filler.
pub(crate) fn path_reshape_steps(
    run: &ShapedRun,
    fit: &FitMode,
    flow: &ResolvedText,
    fs: &mut FontSystem,
) -> usize {
    match fit {
        FitMode::Fit { .. } => halves::predicted_resizing_steps(run),
        FitMode::Once { filler: Some(filler) } => lines::filling(run, filler, flow, fs).1,
        _ => 0,
    }
}

/// The path a placement of `run` in `fit` and `flow`'s style lays along
/// `curve` ([`place_on_open_capped`]): its curves with arc-length tables
/// at the spacing its run and fit want (`table_spacing`). Cost: its
/// tables.
fn open_path(
    run: &ShapedRun,
    curve: &(impl AsRef<[Curve]> + ?Sized),
    fit: &FitMode,
    flow: &ResolvedText,
) -> ArcPath {
    ArcPath::open(curve, table_spacing(run, fit, flow))
}

/// The spacing a placement along an open path lays at: `spacing`, at
/// least zero, and zero where it is not a number.
fn open_spacing(spacing: f32) -> f32 {
    if spacing.is_finite() {
        spacing.max(0.0)
    } else {
        0.0
    }
}

/// The most glyph steps a placement of `run` along the open path of
/// `curve`, in `fit` with `spacing` and `flow`'s style, at most
/// [`MAX_LINE_GLYPHS`] glyphs, may take (#387): its budget, scaled as
/// [`place`] scales it ([`scaled_by`]; a `Once` with a filler, which
/// scales by its copies too, at its cap), and what may run past it
/// (`ring::ring_work_steps`): its setup and its path's table, the one
/// cluster that finds it spent — its widest, the filler's with one — and
/// its one reshape ([`path_reshape_steps`]). What the projection harness
/// holds a connector's or a link's body to, read by the functions
/// its placement reads; the flow harnesses hold theirs to the cap they
/// lay them at (`ring_work_steps` of it).
///
/// Cost: its path's tables built, and the reshape's prediction: for a
/// `Once` with a filler, one shaping of the text and the filler, which
/// gives both its widest cluster and its reshape's steps.
#[cfg(any(test, fuzzing))]
pub(crate) fn open_work_steps(
    run: &ShapedRun,
    curve: &(impl AsRef<[Curve]> + ?Sized),
    fit: &FitMode,
    spacing: f32,
    flow: &ResolvedText,
    fs: &mut FontSystem,
) -> usize {
    let arc = open_path(run, curve, fit, flow);
    let cap = placed_cap().min(MAX_LINE_GLYPHS);
    // A `Once` with a filler shaped once: its filled run's widest cluster,
    // and its shaping's own steps, which `path_reshape_steps` reads too.
    let (glyphs, copy, reshape) = match fit {
        FitMode::Once { filler: Some(filler) } => {
            let (filled, steps) = lines::filling(run, filler, flow, fs);
            (
                cap,
                widest(&clusters_of(&filled.glyphs, 0..filled.glyphs.len())),
                steps,
            )
        }
        _ => {
            let (glyphs, copy) = scaled_by(run, &arc, false, fit, open_spacing(spacing), cap);
            (glyphs, copy, path_reshape_steps(run, fit, flow, fs))
        }
    };
    ring::ring_work_steps(glyphs, copy, arc.table_samples(), reshape)
}

/// What a placement along a path too long to lay is
/// ([`ArcPath::too_long`], #363): nothing laid, cut
/// ([`PlacedRun::truncated`]), and the reason by name in `trace`
/// ([`RingLoss::TooLong`]) — the one report every kind of placement
/// makes of it: a ring, a frame, a placement along an open path and a
/// pitched one. The path's own build decides which path is one
/// ([`MAX_PATH_LENGTH`](crate::flow::MAX_PATH_LENGTH)); a placement only
/// reads its answer. All it took is building its paths, their tables of
/// `tables` samples, which the trace counts as every placement's does
/// (ruling B16.3a).
///
/// Only a placement with a glyph to lay is laid so — one of its run's, a
/// `Once` filler's along an open path ([`lays_a_glyph`]), a directional
/// ring's vertical text or corners, a pitched pattern's ink: a placement
/// of nothing loses nothing round any path, is laid as it is round one
/// within the limit, and says nothing.
///
/// Cost: O(1).
pub(crate) fn too_long_to_lay(trace: Option<&mut Trace>, tables: usize) -> PlacedRun {
    if let Some(trace) = trace {
        trace.ring = Some(RingLoss::TooLong);
        trace.tables = tables;
        trace.spent = halves::table_steps(tables);
    }
    PlacedRun {
        glyphs: Vec::new(),
        truncated: true,
        pushed: 0.0,
        beads: Vec2::ZERO,
    }
}

/// Whether a placement of `run` as `fit` along a path has a glyph to lay
/// (#363): one of its run's, or the filler's of a `Once` along an open
/// path, which fills the path past a text of nothing. A frame's `Once`
/// lays its filler only beside its text, and a ring is a `Repeat`.
///
/// Cost: O(1).
fn lays_a_glyph(run: &ShapedRun, fit: &FitMode) -> bool {
    !run.glyphs.is_empty() || matches!(fit, FitMode::Once { filler: Some(filler) } if !filler.is_empty())
}

/// Whether a directional ring's own glyphs hold one to lay (#363): a
/// vertical text or a corner that is not empty — as a `Once`'s filler
/// lays one where it is not empty ([`lays_a_glyph`]). A `vertical` of
/// nothing lays nothing round any outline.
///
/// Cost: O(1).
fn lays_a_directional_glyph(glyphs: &DirectionalGlyphs) -> bool {
    glyphs
        .vertical
        .as_deref()
        .is_some_and(|vertical| !vertical.is_empty())
        || glyphs
            .corners
            .as_ref()
            .is_some_and(|corners| corners.iter().any(|corner| !corner.is_empty()))
}

/// Test seam (#309, review 5810838863): a `w`-wide cluster's step from `s`
/// along `path` on a level walk (ruling R28), `h` tall — the length R27's
/// measures read of it ([`PathWalk::step_len`]), the length of the step
/// itself ([`PathWalk::step`]), and the path lookups the measure took.
#[cfg(test)]
pub(crate) fn level_step_seam(path: &ArcPath, s: f32, w: f32, h: f32) -> (f32, f32, usize) {
    use crate::flow::path::PATH_LOOKUPS;
    let walk = PathWalk {
        path,
        memo: None,
        work: None,
        line_height: h,
        outward: true,
        limit: f32::INFINITY,
        level: true,
        ornament: false,
        baseline: 0.0,
        pins: &[],
    };
    let before = PATH_LOOKUPS.with(std::cell::Cell::get);
    let len = walk.step_len(s, w, h);
    let lookups = PATH_LOOKUPS.with(std::cell::Cell::get) - before;
    (len, walk.step(s, w, h).0, lookups)
}

/// Test seam (#309): every placement a test makes, hashed bit for bit
/// into `$MANDALA_FLOW_DUMP/<test>.txt` when that is set, so that two
/// trees' placements can be held to one another over the whole suite.
#[cfg(test)]
pub(crate) mod identity {
    use super::{PlacedRun, ShapedRun};
    use std::io::Write;

    /// FNV-1a over `words`, from `seed`.
    fn fnv(seed: u64, words: impl IntoIterator<Item = u32>) -> u64 {
        let mut h = seed;
        for w in words {
            for b in w.to_le_bytes() {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x0100_0000_01b3);
            }
        }
        h
    }

    pub(crate) fn note((run, placed): &(Option<ShapedRun>, PlacedRun)) {
        let Some(dir) = std::env::var_os("MANDALA_FLOW_DUMP") else {
            return;
        };
        let thread = std::thread::current();
        let name = thread.name().unwrap_or("unnamed").replace("::", ".");
        let mut h = fnv(
            0xcbf2_9ce4_8422_2325,
            [placed.glyphs.len() as u32, u32::from(placed.truncated)],
        );
        h = fnv(
            h,
            placed
                .glyphs
                .iter()
                .flat_map(|g| [g.glyph, g.pos.x.to_bits(), g.pos.y.to_bits()]),
        );
        if let Some(run) = run {
            h = fnv(
                h,
                run.glyphs
                    .iter()
                    .flat_map(|g| [g.size.to_bits(), g.advance.to_bits(), g.x.to_bits()]),
            );
        }
        let path = std::path::Path::new(&dir).join(format!("{name}.txt"));
        if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(file, "{} {} {h:016x}", placed.glyphs.len(), placed.truncated);
            // With `MANDALA_FLOW_DUMP_POSITIONS`, every position too, so two
            // dumps' placements can be measured against one another.
            if std::env::var_os("MANDALA_FLOW_DUMP_POSITIONS").is_some() {
                for g in &placed.glyphs {
                    let _ = writeln!(file, "  {} {} {}", g.glyph, g.pos.x, g.pos.y);
                }
            }
        }
    }
}

/// Place `run` as one line centered on `center`: a far line's
/// words, or a cap's.
/// Glyphs sit at their pen positions as shaped, the line as wide as its
/// advances, all on one baseline; nothing is cut. A `center` that is
/// not finite is read as the origin, so no position is `NaN`.
///
/// Cost: O(glyphs); one allocation for the placement.
pub fn place_at_point(run: &ShapedRun, center: Vec2) -> PlacedRun {
    let center = if center.is_finite() { center } else { Vec2::ZERO };
    let width: f32 = run.glyphs.iter().map(|g| g.advance).sum();
    let left = run.glyphs.iter().map(|g| g.x).fold(f32::INFINITY, f32::min);
    let corner = center - Vec2::new(width, run.line_height) * 0.5;
    let glyphs = run
        .glyphs
        .iter()
        .enumerate()
        .take(MAX_PLACED_GLYPHS)
        .map(|(index, glyph)| PlacedGlyph {
            glyph: index as u32,
            pos: corner + Vec2::new(glyph.x - left, 0.0),
        })
        .collect();
    PlacedRun {
        glyphs,
        truncated: run.glyphs.len() > MAX_PLACED_GLYPHS,
        pushed: 0.0,
        beads: Vec2::ZERO,
    }
}

/// The finest spacing an arc-length table is ever sampled at: a quarter
/// of the smallest line height any glyph can be placed with, since the
/// shaper floors every size at [`MIN_FONT_SIZE_PT`]. Finer samples are
/// samples no placement can use.
pub(crate) const MIN_TABLE_SPACING: f32 = 0.25 * MIN_FONT_SIZE_PT * LINE_HEIGHT_FACTOR;

/// The sample spacing for a path's arc-length table: a quarter of the
/// smallest line height placement may walk with (#239 §5 step 1) — the
/// run's, shrunk by `Fit`'s smallest scale, or a `Once` filler's — but
/// never finer than [`MIN_TABLE_SPACING`], however small `Fit`'s `min`
/// (and that, too, when the line height is not a number).
pub(crate) fn table_spacing(run: &ShapedRun, fit: &FitMode, flow: &ResolvedText) -> f32 {
    let mut line_height = run.line_height;
    match fit {
        FitMode::Fit { min, .. } if *min > 0.0 && *min < 1.0 => line_height *= min,
        FitMode::Once { filler: Some(_) } => {
            let filler = point_size(flow) * LINE_HEIGHT_FACTOR;
            if line_height <= 0.0 || filler < line_height {
                line_height = filler;
            }
        }
        _ => {}
    }
    let spacing = 0.25 * line_height;
    if spacing >= MIN_TABLE_SPACING {
        spacing
    } else {
        MIN_TABLE_SPACING
    }
}

/// The samples the paths of a placement of `run` round `outline` in
/// `fit` build their tables with ([`ArcPath::table_samples`]), counted
/// in its setup (ruling B16.3a): a `Repeat` ring's one path, or a frame's
/// two halves ([`frame_halves`]), at [`table_spacing`]. What the flow
/// fuzzers bound a frame's setup by, before it is laid; a frame that
/// builds other tables than these fails their property.
///
/// Cost: O(1), no table built ([`ArcPath::closed_table_samples`]).
pub(crate) fn setup_table_samples(
    run: &ShapedRun,
    outline: &Outline,
    fit: &FitMode,
    flow: &ResolvedText,
) -> usize {
    let path = ArcPath::closed_table_samples(outline, table_spacing(run, fit, flow));
    if matches!(fit, FitMode::Repeat) {
        path
    } else {
        path.saturating_mul(2)
    }
}

/// Where the readable walk (ruling R25) must end.
#[derive(Copy, Clone, Debug, PartialEq)]
enum Ends {
    /// Where step 1 ended: `Spread` and `Fit`, whose spacing was solved
    /// to end at the path's end.
    Exactly,
    /// Anywhere within the path, at step 1's spacing if it can: `Once`.
    Within,
}

/// How phase 2 of the readable rule spaces a stretch's clusters
/// ([`PathWalk::lay_reading`]). Whatever it asks, a gap is never below
/// zero: a stretch that does not fit its part of the path even with no
/// gap takes no gap and runs on into the next one's.
#[derive(Copy, Clone, Debug, PartialEq)]
enum Spacing {
    /// No gap anywhere: the shortest the placement can be laid.
    Zero,
    /// This gap (step 1's), less where the stretch would not fit its part
    /// of the path with it: `Once`.
    Keep(f32),
    /// The gap that ends each stretch exactly where its part of the path
    /// ends: `Spread` and `Fit`, whose step 1 was solved to fill the path.
    Fill,
    /// This gap everywhere, every stretch laid on from the one before
    /// rather than from where it began: the pooled lay (ruling R25), for
    /// a placement whose stretches cannot each keep their own part of
    /// the path.
    Uniform(f32),
}

/// Phase 2's lay of one placement, as [`PathWalk::lay_reading`] takes it.
struct Lay<'a> {
    stretches: &'a [PathStretch],
    kept: &'a [bool],
    spacing: Spacing,
    walk_gap: f32,
    end: f32,
}

/// Step 1 of the readable rule, a fit mode's walk: what phase 2
/// ([`PathWalk::readable`]) lays again in reading order.
struct Walked {
    /// The run the placement refers to, when it is not the run given.
    run: Option<ShapedRun>,
    laying: Laying,
    /// Whether the text was cut (or placement capped).
    truncated: bool,
    /// The gap the walk left between steps.
    gap: f32,
    ends: Ends,
    /// How many of the laid clusters are the text; the rest are copies
    /// a cut drops first.
    text: usize,
    /// How many clusters one droppable copy is: a filler copy is dropped
    /// whole, a repeat cluster by itself.
    copy: usize,
    /// How far past the path's end the walk may go: `Fit`'s allowance
    /// for the float noise of its reshape (ruling R9.3), else 0.
    slack: f32,
    /// Whether every word a stretch boundary tears is moved whole, room
    /// or not ([`PathWalk::snap_to_words`]): `Fit` above `min`, whose
    /// scale was chosen so they all have room. Otherwise a word moves
    /// only where its taker finds room.
    whole_words: bool,
}

/// The body both placements share, over a walked path: step 1 of the
/// readable rule (#291) is the fit mode's walk, which decides which
/// clusters are placed and where; steps 2 to 4
/// ([`PathWalk::readable`]) then reverse every leftward and upward
/// stretch.
#[allow(clippy::too_many_arguments)] // The placements' inputs, and the trace.
fn place(
    run: &ShapedRun,
    path: &ArcPath,
    closed: bool,
    fit: &FitMode,
    spacing: f32,
    outward: bool,
    flow: &ResolvedText,
    fs: &mut FontSystemLease,
    cap: usize,
    trace: Option<&mut Trace>,
) -> (Option<ShapedRun>, PlacedRun) {
    if path.too_long() && lays_a_glyph(run, fit) {
        return (None, too_long_to_lay(trace, path.table_samples()));
    }
    let memo = StepMemo::default();
    // Every placement here is budgeted as a frame is, by the glyphs it
    // will lay, at most `cap`: a ring of repeats (#310; rulings B17.1a,
    // B17.2a), and every mode along an open path (#313) — `Repeat` by the
    // copies its path holds, as a ring, the others by their text, and
    // `Once` with a filler by its copies too once the filler is shaped
    // (`once`).
    // An open path's cap is the one every walk but a ring's has: in a
    // test, the frame's cap seam's (`placed_cap`).
    let cap = cap.min(if closed { MAX_PLACED_GLYPHS } else { placed_cap() });
    let (glyphs, copy) = scaled_by(run, path, closed, fit, spacing, cap);
    // A closed ring that comes here is an ornament's, or one whose letters
    // draw nothing or whose outline is no number (`place_letter_ring`):
    // each is placed as walked.
    let ornament = !run.glyphs.iter().any(|glyph| glyph.letter);
    let letters = !closed && !ornament;
    let work = RingWork::new(path, copy, letters, run.line_height, glyphs, cap);
    let work = if closed { work.round_an_outline() } else { work };
    let walk = |run: &ShapedRun| PathWalk {
        path,
        memo: Some(&memo),
        work: Some(&work),
        line_height: run.line_height,
        outward,
        limit: path.length() + end_slack(path.length()),
        level: false,
        ornament,
        baseline: run.baseline(),
        pins: &[],
    };
    // A `Repeat` or `Spread` walk, and every readable lay, reads the run
    // as shaped and no font: they run with the font system's lock
    // released ([`FontSystemLease::unlocked`], #308).
    let walked = match fit {
        FitMode::Once { filler } => once(run, spacing, filler.as_deref(), flow, fs.fonts(), &walk),
        FitMode::Repeat => fs.unlocked(|| repeat(run, &walk(run), spacing, closed)),
        FitMode::Spread => fs.unlocked(|| spread(run, &walk(run), 0.0)),
        FitMode::Fit { min, max } => fit_to(run, path, *min, *max, fs.fonts(), &walk),
    };
    #[cfg(test)]
    let before_again = work.spent(path);
    work.lay_again();
    let mut trace = trace;
    let glyphs_read = trace.as_deref_mut().filter(|trace| !trace.loss_only);
    let placed =
        fs.unlocked(|| walk(walked.run.as_ref().unwrap_or(run)).readable(walked, closed, glyphs_read));
    work.placed(placed.1.glyphs.len());
    let spent = work.spent(path);
    #[cfg(any(test, fuzzing))]
    if closed {
        MOST_RING_LAY.with(|most| most.set(most.get().max(spent)));
        CLOSED_STEPS.with(|steps| steps.set(steps.get().saturating_add(spent)));
    } else {
        MOST_OPEN_LAY.with(|most| most.set(most.get().max(spent)));
        take_from_line_ceiling(spent);
    }
    let (budget, glyphs, _) = work.budget();
    if let Some(trace) = trace {
        trace.spent = spent;
        trace.tables = work.tables();
        trace.budget = budget;
        trace.glyphs = glyphs;
        trace.ring = work.loss();
        trace.capped = work.capped();
        trace.reshaped = work.most_reshaped();
    }
    // All the placement takes past its budget (ruling R50.4): what is held
    // back for phase 2 is within it.
    #[cfg(test)]
    {
        halves::PAST_BUDGET.with(|past| past.set(past.get().saturating_add(spent.saturating_sub(budget))));
        let laid = LastRing {
            copy: work.budget().2,
            glyphs,
            cap: work.cap(),
            placed: placed.1.glyphs.len(),
            spent,
            budget,
            tables: work.tables(),
            loss: work.loss(),
            held: work.held_again(),
            again: spent.saturating_sub(before_again),
        };
        note_laid(closed, laid, work.crossed(), work.late());
    }
    placed
}

/// Says of the last ring laid that it is [`RingLoss::Uneven`], where its
/// own work did not leave it worse: a search for its push that ended with
/// none found (`clear::place_ring_clear`, #410).
#[cfg(test)]
fn uneven_last_ring() {
    LAST_RING.with(|last| {
        last.set(last.get().map(|ring| LastRing {
            loss: ring.loss.max(Some(RingLoss::Uneven)),
            ..ring
        }));
    });
}

/// Records a placement as laid, along a closed path or an open one: how
/// far past its budget it was when a walk found it spent, and along an
/// open path how often phase 2's solves began with it spent — a closed one
/// has no such solves.
#[cfg(test)]
fn note_laid(closed: bool, laid: LastRing, crossed: Option<usize>, late: usize) {
    GLYPHS_PLACED.with(|count| count.set(count.get() + laid.placed));
    if closed {
        LAST_RING.with(|last| last.set(Some(laid)));
        RING_CROSSED.with(|last| last.set(crossed));
        if laid.loss.is_some() {
            RINGS_STOPPED.with(|count| count.set(count.get() + 1));
        }
    } else {
        LAST_OPEN.with(|last| last.set(Some((laid, crossed, late))));
    }
}

/// What a placement of `run` along `path` (`closed`, or open) in `fit`
/// with `spacing`, at most `cap` glyphs, scales its budget by and bounds
/// its one cluster past it by ([`place`]): the glyphs it will lay — a
/// ring of repeats' and a `Repeat` along an open path's by the copies its
/// path holds (#310, #313; rulings B17.1a, B17.2a), any other's by its
/// text, at most `cap` — and what bounds the one cluster that may find its
/// budget spent (`ring::ring_overshoot`): a ring's copy, as #310 has it;
/// along an open path, its widest cluster — its text is one copy, laid
/// once. A `Once` with a filler scales by its copies too once the filler
/// is shaped (`once`).
fn scaled_by(
    run: &ShapedRun,
    path: &ArcPath,
    closed: bool,
    fit: &FitMode,
    spacing: f32,
    cap: usize,
) -> (usize, usize) {
    let clusters = clusters_of(&run.glyphs, 0..run.glyphs.len());
    let glyphs = if matches!(fit, FitMode::Repeat) {
        let advance = ring::copy_advance(&run.glyphs, clusters.len(), spacing);
        #[cfg(test)]
        if closed {
            LAST_RING_ESTIMATE.with(|last| last.set(Some((run.glyphs.len(), advance, path.length()))));
        }
        ring::ring_glyphs(run.glyphs.len(), advance, path.length(), cap)
    } else {
        run.glyphs.len().min(cap)
    };
    let copy = if closed {
        run.glyphs.len()
    } else {
        widest(&clusters)
    };
    (glyphs, copy)
}

/// The most glyphs any of `clusters` holds, at least one.
fn widest(clusters: &[Cluster]) -> usize {
    clusters
        .iter()
        .map(|cluster| cluster.glyphs.len())
        .max()
        .unwrap_or(1)
        .max(1)
}

/// Every cluster once from the start, `gap` apart, cut to the longest
/// reading-order prefix that fits. Also returns where the next cluster
/// would start, when the text was placed whole.
fn once_text(run: &ShapedRun, walk: &PathWalk<'_>, gap: f32) -> (Walked, Option<f32>) {
    let clusters = clusters_of(&run.glyphs, 0..run.glyphs.len());
    let mut laying = Laying::with_capacity(run.glyphs.len());
    let (laid, cut) = walk.lay_or_cut(&run.glyphs, &clusters, 0.0, gap, &mut laying);
    let next = match laid {
        Laid::Fits(next) if !cut => Some(next),
        _ => None,
    };
    // Its lay, or its cut, stopped by its budget or its cap, not the path
    // (#313): short of the text, and said so.
    if matches!(laid, Laid::Spent | Laid::Capped) {
        walk.lose(RingLoss::Short);
    }
    let truncated = cut || matches!(laid, Laid::Spent | Laid::Capped);
    let text = laying.steps.len();
    let walked = Walked {
        run: None,
        laying,
        truncated,
        gap,
        ends: Ends::Within,
        text,
        copy: 1,
        slack: 0.0,
        whole_words: false,
    };
    (walked, next)
}

/// `Once`: the text once from the start; then, with a filler and room
/// left, whole copies of the filler until the next would pass the end.
/// Its text shaped with the filler appended (`lines::filling`) is counted
/// in the placement's work (#387), `.notdef` passes and all, after its
/// text's walk and before its copies' lay reads the budget again.
fn once<'p>(
    run: &ShapedRun,
    gap: f32,
    filler: Option<&str>,
    flow: &ResolvedText,
    fs: &mut FontSystem,
    walk_for: &dyn Fn(&ShapedRun) -> PathWalk<'p>,
) -> Walked {
    let (placed, next) = once_text(run, &walk_for(run), gap);
    let (Some(filler), Some(_)) = (filler, next) else {
        return placed;
    };
    let (filled, steps) = lines::filling(run, filler, flow, fs);
    if let Some(work) = walk_for(run).work {
        work.reshaped(steps);
    }
    let text_glyphs = filled.glyphs.iter().take_while(|g| g.span != FILLER_SPAN).count();
    if text_glyphs == filled.glyphs.len() {
        return placed;
    }
    // The filled run may be taller (a larger filler), which moves the
    // text; place everything again with its line height.
    let walk = walk_for(&filled);
    let text = clusters_of(&filled.glyphs, 0..text_glyphs);
    let copy = clusters_of(&filled.glyphs, text_glyphs..filled.glyphs.len());
    // Its budget scaled by its copies too, as a `Repeat`'s is by the copies
    // its path holds (#313; ruling B17.1a): the text and the copies of the
    // filler the path past it holds.
    if let Some(work) = walk.work {
        let filler_glyphs = filled.glyphs.len() - text_glyphs;
        let advance = ring::copy_advance(&filled.glyphs[text_glyphs..], copy.len(), gap);
        let room = walk.path.length() - next.unwrap_or(0.0);
        work.scale(text_glyphs.saturating_add(ring::ring_glyphs(filler_glyphs, advance, room, work.cap())));
        work.widen(widest(&copy));
    }
    let mut glyphs = Laying::with_capacity(filled.glyphs.len());
    let mut s = match walk.lay(&filled.glyphs, &text, 0.0, gap, &mut glyphs) {
        Laid::Fits(s) => s,
        // Its budget spent laying its text again, or its cap reached, it
        // keeps its text as first laid, short of its copies (#313).
        Laid::Spent | Laid::Capped => {
            walk.lose(RingLoss::Short);
            return placed;
        }
        Laid::Overran => return placed,
    };
    let mut copies = 0usize;
    let mut capped = false;
    loop {
        let before = glyphs.mark();
        match walk.lay(&filled.glyphs, &copy, s, gap, &mut glyphs) {
            Laid::Fits(next) => {
                copies += 1;
                if !glyphs.moved_on(&before, s, next) {
                    break;
                }
                s = next;
            }
            Laid::Overran => {
                glyphs.truncate(before);
                break;
            }
            Laid::Capped | Laid::Spent => {
                // Its budget spent, or its cap reached, before its copies
                // fill the path (#313): the copies it has, said so.
                glyphs.truncate(before);
                walk.lose(RingLoss::Short);
                capped = true;
                break;
            }
        }
    }
    if copies == 0 {
        return placed;
    }
    Walked {
        run: Some(filled),
        laying: glyphs,
        truncated: capped,
        gap,
        ends: Ends::Within,
        text: text.len(),
        copy: copy.len(),
        slack: 0.0,
        whole_words: false,
    }
}

/// `Repeat`: the text again and again until the path is full. Every copy
/// reuses the run's glyph indices.
///
/// Along an open path the last copy is cut to the longest reading-order
/// prefix that fits. Around a `closed` one (ruling R29) the ring holds a
/// whole number of copies — as many as fit with `gap` — and the slack is
/// spread evenly as extra spacing between every two clusters, the seam
/// from the last cluster back round to the first included, so the ring
/// closes without a stray part-copy or a gap where it began. A ring too
/// short for even one copy is cut as an open path's is.
///
/// Around a closed path the ring's work is budgeted as a frame's is
/// (#310, [`ring`]): its walks read the budget before each cluster, and
/// one that finds it spent stops there — the walk with the copies it has
/// laid, the ring's close with its walk unclosed — and says so
/// ([`RingLoss`]). Its walk stops at its cap too ([`RingWork::cap`],
/// ruling B17.2a), and says so.
///
/// Cost: one lay per copy; around a closed path, a solve of the spacing
/// of at most `2 · SOLVE_ROUNDS` measures of the copies and one lay more,
/// within the ring's budget.
fn repeat(run: &ShapedRun, walk: &PathWalk<'_>, gap: f32, closed: bool) -> Walked {
    let clusters = clusters_of(&run.glyphs, 0..run.glyphs.len());
    let mut glyphs = Laying::default();
    let mut s = 0.0_f32;
    let mut copies = 0usize;
    let truncated = loop {
        let before = glyphs.mark();
        // Stopped in this copy, the walk keeps the copies before it, which
        // end a gap before it starts: what phase 2's run on is held back
        // from (ruling B17.1d).
        if let Some(work) = walk.work {
            work.ends_by(s - gap);
        }
        match walk.lay(&run.glyphs, &clusters, s, gap, &mut glyphs) {
            Laid::Fits(next) => {
                copies += 1;
                if !glyphs.moved_on(&before, s, next) {
                    break false;
                }
                s = next;
            }
            Laid::Overran => {
                glyphs.truncate(before);
                let (laid, _) = walk.lay_or_cut(&run.glyphs, &clusters, s, gap, &mut glyphs);
                // Its last copy's cut stopped by the budget or the cap,
                // not the path (ruling B17.1b).
                if matches!(laid, Laid::Spent | Laid::Capped) {
                    walk.lose(RingLoss::Short);
                }
                break copies == 0 || laid == Laid::Capped;
            }
            Laid::Capped => {
                // The cap reached before the copies fill the path (ruling
                // B17.2a): the copies it has, unclosed.
                glyphs.truncate(before);
                walk.lose(RingLoss::Short);
                break true;
            }
            Laid::Spent => {
                // The ring's budget spent before its copies fill the path:
                // the copies it has, unclosed.
                glyphs.truncate(before);
                walk.lose(RingLoss::Short);
                break copies == 0;
            }
        }
    };
    let closing = if closed && copies > 0 && !truncated && walk.work.is_none_or(|w| w.loss().is_none()) {
        close_ring(run, &clusters, walk, copies, gap)
    } else {
        None
    };
    // Closed, the ring takes no run on in phase 2: its hold lets it go
    // (ruling B17.1d).
    if let (Some((laying, _)), Some(work)) = (&closing, walk.work) {
        work.closed(laying.glyphs.len());
    }
    // A closed ring's walk ends where its spacing was solved to.
    let (glyphs, truncated, gap, ends) = match closing {
        Some((glyphs, gap)) => (glyphs, false, gap, Ends::Exactly),
        None => (glyphs, truncated, gap, Ends::Within),
    };
    let text = clusters.len().min(glyphs.steps.len());
    Walked {
        run: None,
        laying: glyphs,
        truncated,
        gap,
        ends,
        text,
        copy: 1,
        slack: 0.0,
        whole_words: false,
    }
}

/// The copies [`close_ring`] drops one at a time before it bisects for
/// the most whose seam closes.
const RING_DROPS: usize = 4;

/// The most of `copies` copies, at least one, whose ring `closes` — its
/// seam as wide as its other gaps, which it is for fewer copies and not
/// for more: [`close_ring`]'s count. A copy dropped at a time, as a ring
/// a copy or two short of closing takes, and past [`RING_DROPS`] of them
/// by bisection.
///
/// Cost: `closes` asked at most `RING_DROPS + 1 + log₂(copies)` times.
pub(crate) fn ring_copies(mut copies: usize, closes: impl Fn(usize) -> bool) -> usize {
    let mut dropped = 0;
    while copies > 1 && !closes(copies) {
        if dropped == RING_DROPS {
            // `copies` does not close; the most below it that does, or 1.
            let (mut low, mut high) = (1, copies);
            while high - low > 1 {
                let mid = low + (high - low) / 2;
                if closes(mid) {
                    low = mid;
                } else {
                    high = mid;
                }
            }
            return low;
        }
        copies -= 1;
        dropped += 1;
    }
    copies
}

/// A closed ring of whole copies of `clusters` (ruling R29): the most
/// copies, at most `copies`, whose seam — from the last copy's last
/// cluster back round to the first's first — can be as wide as every
/// other gap with `gap` or more between steps, and the copies laid with
/// the gap, at least `gap`, that makes it so. An ornament two of whose
/// marks touch in a plain row, and which is asked no gap, shows none
/// (ruling B52.5): it takes a copy more than that, and the gap under
/// `gap` that makes the seam so. The seam is measured as the gaps are:
/// between steps along the path, or, for an ornament, between inks (ruling
/// R31) — the last glyph's ink as far from the first's as a line would set
/// them, the gaps between steps included ([`kept_gap`]). `None`
/// when the copies would pass [`MAX_PLACED_GLYPHS`] or do not lay within
/// the path, or when the ring's budget is spent before they are laid
/// (#310; [`RingLoss::Unclosed`]).
///
/// Cost: a solve of at most `2 · SOLVE_ROUNDS` measures of the copies,
/// two for the copy more, a measure more per copy dropped, [`RING_DROPS`] of them and then a
/// bisection of the counts below, two of what the solve leaves, and one
/// lay of them; and [`close_by_pins`]' where the solve leaves the seam
/// open.
fn close_ring(
    run: &ShapedRun,
    clusters: &[Cluster],
    walk: &PathWalk<'_>,
    copies: usize,
    gap: f32,
) -> Option<(Laying, f32)> {
    let length = walk.path.length();
    let bodies = |count: usize| {
        (0..count)
            .flat_map(|_| clusters.iter())
            .map(|cluster| walk.body_of(cluster))
    };
    // The first copy's clusters up to its first glyph with ink, when the
    // ring's seam is measured between inks.
    let first_ink = clusters
        .iter()
        .position(|cluster| matches!(walk.body_of(cluster), Body::Inked { ink, .. } if ink.min != ink.max));
    // How far the seam, the copies `extra` past `gap` apart, falls short
    // of the other gaps: zero when it is one like them, positive when it
    // is narrower. It narrows continuously as the copies spread, the
    // last glyph nearing the first.
    let miss_on = |walk: &PathWalk<'_>, count: usize, extra: f32| {
        let g = gap + extra;
        let (end, trail) = walk.walk_bodies(bodies(count), 0.0, g, Trail::default());
        let Some(k) = first_ink else {
            return end + g - length;
        };
        let head = || clusters[..k].iter().map(|cluster| walk.body_of(cluster));
        let first = walk.body_of(&clusters[k]);
        let (_, start) = walk.walk_bodies(head().chain(std::iter::once(first)), 0.0, g, Trail::default());
        // What the first glyph is owed from the last: what is owed after
        // the copies, every space before the first glyph, and its bearing.
        let (_, owing) = walk.walk_bodies(head(), end + g, g, trail);
        let (Some((last, last_half, last_c)), Some((first_at, first_half, first_c)), Body::Inked { ink, .. }) =
            (trail.last, start.last, first)
        else {
            return end + g - length;
        };
        let owed = owing.owed + ink.min.x;
        // Past the first glyph, round the ring again, the seam is as
        // narrow as it gets, and narrower the further on.
        let ahead = first_c + length - last_c;
        let (row, reach) = (owed - owing.spaced, last_half + first_half);
        let rise = walk.rise_at(first_c, first_half * 2.0, last_half);
        let kept = |between: Vec2| kept_gap(signed_gap(between - reach), between, (reach.x, rise), owed, row);
        let lap = least_extent(last_half * 2.0, first_half * 2.0);
        if ahead <= 0.0 {
            let least = if row > INK_TOLERANCE {
                -lap
            } else {
                kept(Vec2::ZERO)
            };
            return owed - least - ahead;
        }
        // Owed less than the two can lie over each other by, no gap says
        // how far apart they are set: the path does.
        if row > INK_TOLERANCE && owed <= -lap {
            return end + g - length;
        }
        owed - kept((first_at - last).abs())
    };
    let miss = |count: usize, extra: f32| miss_on(walk, count, extra);
    // The most copies whose seam is as wide as the other gaps: a copy
    // dropped at a time, as a ring a copy or two short of closing takes,
    // and past [`RING_DROPS`] of them by bisection, the seam narrowing as
    // the copies grow. Dropped one at a time all the way, a ring whose
    // seam no count closes measured every count from its most down: on a
    // path too far out for an `f32` to set its glyphs apart, some 22,000
    // counts of up to 65,536 glyphs (seed 2771 of the structured flow
    // generator, an ellipse 10²² from the origin).
    // A miss that is not a number closes it, as the drop it replaces read.
    // A ring's budget (#310) is read before each body its measures walk:
    // spent, they stop, and so does the close, its walk unclosed.
    let unclosed = || {
        walk.lose(RingLoss::Unclosed);
        None
    };
    // Marks that touch in a row and are asked no gap (ruling B52.5).
    let unbroken = first_ink.is_some()
        && gap <= 0.0
        && pitch::natural_marks(run, clusters, 0.0)
            .iter()
            .any(|mark| mark.gap <= INK_TOLERANCE);
    // Of those a copy more may close than the path was filled with: set by
    // their centers, the last can reach past the path's end.
    let copies = ring_copies(copies + usize::from(unbroken), |count| {
        miss(count, 0.0).partial_cmp(&SOLVE_TOLERANCE) != Some(Ordering::Greater)
    });
    if walk.spent() {
        return unclosed();
    }
    let at_zero = miss(copies, 0.0);
    if walk.spent() {
        return unclosed();
    }
    // They show no gap either: where the seam is left wider than the rest,
    // the ring takes a copy more, its marks a little nearer than a row's,
    // not further apart.
    let nearer = (unbroken && at_zero < -SOLVE_TOLERANCE)
        .then(|| {
            let steps = ((copies + 1) * clusters.len()) as f32;
            let copy: f32 = clusters.iter().map(|cluster| cluster.advance).sum();
            // Twice the share of one copy, which is the most a copy more
            // draws them by on a level path.
            (2.0 * copy / steps, miss(copies + 1, 0.0) / steps)
        })
        .filter(|&(most, over)| over > 0.0 && miss(copies + 1, -most) < 0.0);
    let copies = copies + usize::from(nearer.is_some());
    let (extra, past) = if let Some((most, over)) = nearer {
        let spread = |extra: f32| miss(copies, extra - most);
        let (extra, past) = solve_gap_between(spread, length, most - over, &|| walk.spent());
        (extra - most, past.map(|past| past - most))
    } else if at_zero >= 0.0 {
        (0.0, None)
    } else {
        let guess = -at_zero / (copies * clusters.len()) as f32;
        solve_gap_between(|extra| miss(copies, extra), length, guess, &|| walk.spent())
    };
    if walk.spent() {
        return unclosed();
    }
    let mut left = miss(copies, extra);
    let mut pins = Vec::new();
    let mut extra = extra;
    if let Some(past) = past.filter(|_| left < -SOLVE_TOLERANCE) {
        // The solve keeps the side of its bracket that falls short; the
        // other may be the one that closes the seam.
        let over = miss(copies, past);
        if over <= SOLVE_TOLERANCE {
            (extra, left) = (past, over);
        } else if first_ink.is_some() {
            let centers = |walk: &PathWalk<'_>, extra: f32| {
                // To the bit as the seam's measure walks them.
                let g = gap + extra;
                let (mut s, mut trail, mut centers) = (0.0, Trail::default(), Vec::new());
                for body in bodies(copies) {
                    let before = trail.set;
                    let end;
                    (end, trail) = walk.walk_bodies(std::iter::once(body), s, g, trail);
                    s = end + g;
                    if let Some((_, _, center)) = trail.last.filter(|_| trail.set > before) {
                        centers.push(center);
                    }
                }
                centers
            };
            (extra, pins, left) = close_by_pins(walk, (extra, past), &centers, &|walk, extra| {
                miss_on(walk, copies, extra)
            });
        }
    }
    if walk.spent() {
        return unclosed();
    }
    // A seam no gap and no place of an ink closes is said to be uneven: on
    // an outline whose own floats are further apart than that, or round
    // which a single copy laps itself.
    if left.abs() > SOLVE_TOLERANCE.max(length * 1e-6) {
        walk.lose(RingLoss::Uneven);
    }
    let g = gap + extra;
    // The seam was measured; the path's end is not where the ring ends.
    // An ornament's last space, or its last glyph where the ring's inks
    // were set further on than its steps, may step past it, its ink then
    // where the path begins again, as far from the first as owed.
    let unbounded = PathWalk {
        limit: f32::INFINITY,
        pins: &pins,
        ..*walk
    };
    let mut laying = Laying::default();
    let mut s = 0.0_f32;
    for _ in 0..copies {
        match unbounded.lay(&run.glyphs, clusters, s, g, &mut laying) {
            Laid::Fits(next) => s = next,
            Laid::Spent => return unclosed(),
            _ => return None,
        }
    }
    Some((laying, g))
}

/// The most inks [`close_by_pins`] sets: the outline turns at most four
/// sharp corners, and an ink past each, and the next one after it, may
/// have a range of places.
const RING_PINS: usize = 8;

/// How far apart two walks of a ring, their gaps a hair apart, set an ink
/// that [`close_by_pins`] closes the ring by: a fifth of what its seam is
/// solved to, and the most a pinned ink's own gap is off by.
const PIN_PARTED: f32 = 0.2 * SOLVE_TOLERANCE;

/// Where to set the inks a ring's one gap leaves a range of places
/// ([`PathWalk::pins`]), so that its seam closes too.
///
/// Round a sharp corner the gap between two inks stands still, or all but
/// still, while the further one slides past the other's side: a bar gone
/// round the corner under another is as near it all along the other's
/// length. So as the gap grows by a hair the ink's place jumps from one end
/// of that range to the other, or moves many times the hair, again at each
/// corner after it (#367). Every ink after it moves along, and the seam
/// jumps past what it is owed: between `short`, by which the ring is spread
/// too little, and `past`, by which it is spread too far, lie two next to
/// each other with no gap between that closes it. Every place in the range
/// leaves the gap as it is, to [`PIN_PARTED`], so the ink is set in between,
/// by bisection, where the seam closes; and where a later ink's place jumps
/// as that one moves, that one too.
/// Returned after what the ring is spread by, and before how far its seam
/// is left short.
///
/// `centers` are where a walk sets the ring's inks, and `miss` how far its
/// seam falls short, spread by so much more than its gap.
///
/// Cost: at most [`SOLVE_ROUNDS`] `+ 1` walks of the ring's copies, and
/// [`RING_PINS`] times [`INK_ROUNDS`] `+ 3`.
fn close_by_pins(
    walk: &PathWalk<'_>,
    (mut short, mut past): (f32, f32),
    centers: &dyn Fn(&PathWalk<'_>, f32) -> Vec<f32>,
    miss: &dyn Fn(&PathWalk<'_>, f32) -> f32,
) -> (f32, Vec<(usize, f32)>, f32) {
    let mut left = miss(walk, short);
    for _ in 0..SOLVE_ROUNDS {
        let middle = 0.5 * (short + past);
        if middle <= short || middle >= past {
            break;
        }
        let middle_miss = miss(walk, middle);
        if middle_miss.abs() <= SOLVE_TOLERANCE {
            return (middle, Vec::new(), middle_miss);
        }
        if middle_miss > 0.0 {
            past = middle;
        } else {
            (short, left) = (middle, middle_miss);
        }
    }
    let mut pins: Vec<(usize, f32)> = Vec::new();
    let with = |pins: &[(usize, f32)], ink: usize, center: f32| {
        let mut pins = pins.to_vec();
        pins.push((ink, center));
        pins
    };
    let mut near = centers(walk, short);
    let mut far = centers(walk, past);
    for _ in 0..RING_PINS {
        // The first ink the two set apart: the one before it is where it is
        // in both, to less than any gap shows.
        let parted = near
            .iter()
            .zip(&far)
            .position(|(near, far)| far - near > PIN_PARTED);
        let Some(ink) = parted.filter(|_| !walk.spent()) else {
            break;
        };
        let at = |center: f32| {
            let pins = with(&pins, ink, center);
            miss(&PathWalk { pins: &pins, ..*walk }, short)
        };
        let (mut low, mut high) = (near[ink], far[ink]);
        // Its whole range too little, a later ink's is the seam's too.
        let high_miss = at(high);
        if high_miss <= 0.0 {
            pins.push((ink, high));
            left = high_miss;
            near = centers(&PathWalk { pins: &pins, ..*walk }, short);
            continue;
        }
        let mut low_miss = left;
        for _ in 0..INK_ROUNDS {
            let middle = 0.5 * (low + high);
            if low_miss >= -SOLVE_TOLERANCE || middle <= low || middle >= high {
                break;
            }
            let middle_miss = at(middle);
            if middle_miss > 0.0 {
                high = middle;
            } else {
                (low, low_miss) = (middle, middle_miss);
            }
        }
        if low_miss < -SOLVE_TOLERANCE {
            let past = with(&pins, ink, high);
            far = centers(&PathWalk { pins: &past, ..*walk }, short);
        }
        pins.push((ink, low));
        left = low_miss;
        if low_miss >= -SOLVE_TOLERANCE {
            break;
        }
        near = centers(&PathWalk { pins: &pins, ..*walk }, short);
    }
    (short, pins, left)
}

/// `Spread`: the text once, with the equal extra spacing between
/// clusters that ends its last step at the path's end (ruling R6). The
/// spacing starts from `(P − L)/(n − 1)` — exact on a path of constant
/// direction — and is solved numerically from there, because spacing
/// moves clusters onto stretches where their steps differ. Too long for
/// the path even with no spacing, the text is cut to the longest
/// reading-order prefix that fits — unless it overruns by no more than
/// `overrun_slack`, which `Fit` allows for the float noise of a reshape
/// (ruling R9.3). One cluster takes no spacing.
fn spread(run: &ShapedRun, walk: &PathWalk<'_>, overrun_slack: f32) -> Walked {
    let clusters = clusters_of(&run.glyphs, 0..run.glyphs.len());
    let length = walk.path.length();
    if clusters.len() <= 1 {
        return once_text(run, walk, 0.0).0;
    }
    let natural = walk.measure(&clusters, 0.0);
    if natural.is_nan() || natural >= length {
        let walk = PathWalk {
            limit: walk.limit + overrun_slack,
            ..*walk
        };
        // Placed whole, the text fills the path with no spacing: the
        // readable lay must end where it ends, too.
        let mut walked = once_text(run, &walk, 0.0).0;
        if !walked.truncated {
            walked.ends = Ends::Exactly;
        }
        return walked;
    }
    let guess = (length - natural) / (clusters.len() - 1) as f32;
    // Each probe's measure reads the placement's budget before each cluster
    // it walks (`walk_bodies`, #313): spent, it ends at `NaN`, which the
    // solve reads as overrunning, and the lay at the gap it keeps finds the
    // budget spent too, and is short.
    let gap = solve_gap(|gap| walk.measure(&clusters, gap) - length, length, guess);
    let mut walked = once_text(run, walk, gap).0;
    walked.ends = Ends::Exactly;
    walked
}

/// The gap `e ≥ 0` at which a walk `e` apart ends within
/// [`SOLVE_TOLERANCE`] of `length`, never past it, starting from
/// `guess`; `miss(e)` is where that walk ends less `length`, and grows
/// with `e`. Regula falsi (Illinois) on a bracket whose low side always
/// fits; bounded by [`SOLVE_ROUNDS`]. The end moves with `e` without the
/// jumps a tangent-taken step has at a sharp corner ([`PathWalk::step`]),
/// so the bracket closes on the end condition rather than on a jump.
///
/// A doubling that reaches a gap as long as the whole path and leaves
/// the walk ending no further on than the probe before stops there
/// (#310): the path's floats cannot move a step by any gap, so no larger
/// one moves it either — the far-out case, where the doubling took every
/// one of its rounds, each a walk of the whole run. A gap that small
/// moves nothing sooner where the path's floats are coarser than it, and
/// a larger one may: before the whole path's length the doubling goes
/// on.
fn solve_gap(miss: impl Fn(f32) -> f32, length: f32, guess: f32) -> f32 {
    solve_gap_until(miss, length, guess, &|| false)
}

/// Test seam (#310): [`solve_gap`], and how many times it looked at
/// `miss`.
#[cfg(test)]
pub(crate) fn solve_gap_seam(miss: impl Fn(f32) -> f32, length: f32, guess: f32) -> (f32, usize) {
    let looks = Cell::new(0);
    let gap = solve_gap(
        |e| {
            looks.set(looks.get() + 1);
            miss(e)
        },
        length,
        guess,
    );
    (gap, looks.get())
}

/// [`solve_gap`], read against a budget (#310): `stop` is read before
/// each look at `miss`, and once it answers `true` the solve ends at the
/// fitting side of its bracket as it stands — `0.0`, before any look.
fn solve_gap_until(miss: impl Fn(f32) -> f32, length: f32, guess: f32, stop: &dyn Fn() -> bool) -> f32 {
    solve_gap_between(miss, length, guess, stop).0
}

/// [`solve_gap_until`], and the least gap it looked at that overshoots,
/// when it found one: as its bracket ends, the next `f32` or so where the
/// miss jumps past none ([`close_by_pins`]).
fn solve_gap_between(
    miss: impl Fn(f32) -> f32,
    length: f32,
    guess: f32,
    stop: &dyn Fn() -> bool,
) -> (f32, Option<f32>) {
    let tolerance = SOLVE_TOLERANCE.max(length * 1e-6);
    if stop() {
        return (0.0, None);
    }
    let (mut low, mut low_miss) = (0.0_f32, miss(0.0));
    // Find a gap that overshoots, doubling the guess.
    let mut high = None;
    let mut probe = guess.max(f32::EPSILON);
    for _ in 0..SOLVE_ROUNDS {
        if stop() {
            return (low, None);
        }
        let probe_miss = miss(probe);
        // A miss that is not a number overshoots: the walk ran past every
        // `f32` (a gap that large on a path near the largest one), so it
        // is no fitting low side. Taken as one, the doubling ran on to an
        // infinite gap and placed every cluster after the first at `NaN`
        // (a CI smoke finding of #293).
        if probe_miss.is_nan() || probe_miss >= 0.0 {
            high = Some((probe, probe_miss));
            break;
        }
        if probe >= length && probe_miss <= low_miss {
            return (low, None);
        }
        (low, low_miss) = (probe, probe_miss);
        probe *= 2.0;
    }
    let Some((mut high, mut high_miss)) = high else {
        return (low, None);
    };
    let mut side = 0i8;
    for _ in 0..SOLVE_ROUNDS {
        if low_miss >= -tolerance || high - low <= f32::EPSILON * high || stop() {
            break;
        }
        let mut next = low - low_miss * (high - low) / (high_miss - low_miss);
        if next.is_nan() || next <= low || next >= high {
            next = 0.5 * (low + high);
        }
        let next_miss = miss(next);
        if next_miss <= 0.0 {
            (low, low_miss) = (next, next_miss);
            if side == -1 {
                high_miss *= 0.5;
            }
            side = -1;
        } else {
            (high, high_miss) = (next, next_miss);
            if side == 1 {
                low_miss *= 0.5;
            }
            side = 1;
        }
    }
    (low, Some(high))
}

/// `Fit { min, max }`: the run rescaled so it fills the path exactly once
/// (rulings R6, R9.3). The scale starts at `clamp(P / L, min, max)`.
/// Whenever the text at that scale is longer than the path — rescaling
/// moves clusters onto stretches where their steps differ, and a scale
/// held at `max` can overrun too — it shrinks by `P / L(s)`, measured
/// arithmetically, until the text fits or the scale reaches `min`. Where
/// that shrink creeps — on an outline whose sides are short beside the
/// glyphs, `L(s)` can fall much more slowly than `s` — it is finished by
/// bisection between `min` and the last scale that overran. `L(s)` is
/// measured as the text will be read (#291): the longer of the walk and
/// its reading-order lay ([`PathWalk::measure_readable`]). The run is
/// reshaped at the final scale, and the rest of the path is spread as
/// extra spacing, never below zero. Only text still too long at `min` is
/// cut (design §6.4 step 4); an overrun no larger than the solver's
/// tolerance, the float noise of the reshape, is placed as is.
///
/// Spreading moves clusters along the path, and with them, now and then,
/// between stretches; read in that order the text can then overrun even
/// with no gap. Then the scale shrinks by what it overruns, and the run
/// is reshaped again, at most [`FIT_ROUNDS`] times in all (ruling
/// R25.1): `Fit` keeps the whole text rather than cut it above `min`.
///
/// Then a bracket (ruling B18.1 §10), at most [`BRACKET_ROUNDS`] rounds:
/// where the shrink laid the text whole after a round that overran, the
/// bracket bisects between that scale and the least that overran, so it
/// lays no smaller than the shrink did (§10.5); where the shrink ran out
/// overrunning — a cut walk says it overruns, not by how much — it bisects
/// up from the window's least, and the largest scale found to fit is laid.
/// A bracket that closes on the least with no round found to fit lays one
/// round there. The window's least is its `min`, or the scale at which
/// every glyph has reached [`MIN_FONT_SIZE_PT`] if that is larger (§10.2):
/// a stop there is the window's, no loss. Rounds that run out with the
/// text still overrunning above that least report its scale not solved
/// (`RingLoss::Uneven`), never silent.
///
/// Each round reshapes the run at its scale, so a `Fit` reshapes at most
/// `FIT_ROUNDS + BRACKET_ROUNDS` times — 40, where before the bracket it
/// reshaped at most 16 — and each reshape is counted in the placement's
/// work (`halves::resizing_steps`, #387), `.notdef` passes and all, as a
/// frame's R27 counts its own. A round reshapes only after the round
/// before it found the budget able to afford its phase 2, so at most one
/// reshape runs past the budget: a placement whose budget runs out
/// mid-fit keeps the round it has and reports its scale not solved
/// (`RingLoss::Uneven`).
fn fit_to<'p>(
    run: &ShapedRun,
    path: &'p ArcPath,
    min: f32,
    max: f32,
    fs: &mut FontSystem,
    walk_for: &dyn Fn(&ShapedRun) -> PathWalk<'p>,
) -> Walked {
    #[cfg(test)]
    SHRINK_FIT.with(|fit| fit.set(None));
    let walk = walk_for(run);
    if let Some(work) = walk.work {
        work.fitting();
    }
    let length = path.length();
    let clusters = clusters_of(&run.glyphs, 0..run.glyphs.len());
    let natural = walk.measure(&clusters, 0.0);
    if clusters.is_empty() || natural.is_nan() || natural <= 0.0 {
        return once_text(run, &walk, 0.0).0;
    }
    let (low, high) = scale_window(min, max);
    // The window's least (ruling B18.1 §10.2, as amended): its `min`, or
    // the scale at which every glyph has reached the size floor, if that
    // is larger — below it a smaller scale shrinks nothing, so a stop there
    // is the window's, as a stop at `min` is.
    let largest = run.glyphs.iter().map(|glyph| glyph.size).fold(0.0_f32, f32::max);
    let floored = if largest > 0.0 && largest.is_finite() {
        MIN_FONT_SIZE_PT / largest
    } else {
        low
    };
    let least = low.max(floored.min(high));
    let ideal = length / natural;
    let start = if ideal.is_nan() {
        1.0
    } else {
        ideal.clamp(least, high)
    };
    let mut scale = fitting_scale(&walk, &run.glyphs, &clusters, length, start, least);
    let (shrink_rounds, bracket_rounds) = fit_rounds();
    let mut rounds = 0;
    let mut previous: Option<(f32, f32)> = None;
    // The least scale whose round overran, and once the shrink has run,
    // the bracket: its rounds, and the largest scale whose round fit,
    // with its walk (ruling B18.1 §10).
    let mut over: Option<f32> = None;
    let mut bracketing: Option<usize> = None;
    let mut fitted: Option<(f32, Walked)> = None;
    loop {
        let rescaled = (scale != 1.0).then(|| {
            let (rescaled, shaped) = reshape(run, scale, None, fs);
            if let Some(work) = walk.work {
                work.reshaped(halves::resizing_steps(&rescaled, shaped));
            }
            rescaled
        });
        let placed_run = rescaled.as_ref().unwrap_or(run);
        let slack = if scale > least { SOLVE_TOLERANCE } else { 0.0 };
        let placed_walk = walk_for(placed_run);
        let walked = Walked {
            slack,
            whole_words: scale > least,
            ..spread(placed_run, &placed_walk, slack)
        };
        // Its read measured as phase 2 would lay it, which reads no budget
        // as it goes: read before it runs, at the most phase 2 takes of the
        // glyphs laid (#313). A placement that cannot afford it keeps this
        // round's walk, which phase 2 cuts where it overruns: its scale is
        // not solved to the end.
        //
        // This is also the report of a measure of an ornament's scale that
        // its budget stopped (`measure_at_scale`, ruling B18.1 §8): the
        // first round always reaches it, after `fitting_scale`, and what
        // the measure found spent this finds spent too. It reads the same
        // work: `spent` only grows, the budget only grows (`scale` is
        // `once`'s), and a `Fit`'s hold never shrinks — its reserve only
        // rises, and `ends_by` and `closed`, which lower a hold, are a
        // `Repeat`'s alone (`RingWork::held`, which asserts it in a debug
        // build).
        if let Some(work) = placed_walk.work {
            let glyphs = walked.laying.glyphs.len();
            if !work.affords_more(path, ring::phase_two_steps(glyphs, true)) {
                work.lose(RingLoss::Uneven);
                return Walked {
                    run: rescaled,
                    ..walked
                };
            }
        }
        let (read, limit) = placed_walk.readable_extent(&walked.laying.steps, slack);
        // A walk that had to cut the text overran, however its kept
        // clusters read.
        let read = if walked.truncated {
            read.max(limit * (1.0 + 1e-3))
        } else {
            read
        };
        let fits = read <= limit;
        let Some(bracket) = bracketing else {
            // The shrink, as R25.1 has it: a round that fits is laid, one
            // that overruns shrinks the scale by what it overruns.
            rounds += 1;
            if fits {
                // Laid whole after a round that overran: the bracket can
                // only improve on it, between it and the least scale that
                // overran (ruling B18.1 §10.5). A fit is found by a round
                // laid whole, never by the arithmetic measure alone.
                match over {
                    Some(above) if above - scale > scale * BRACKET_TOLERANCE => {
                        #[cfg(test)]
                        SHRINK_FIT.with(|fit| fit.set(Some(scale)));
                        fitted = Some((
                            scale,
                            Walked {
                                run: rescaled,
                                ..walked
                            },
                        ));
                        bracketing = Some(0);
                        scale = 0.5 * (scale + above);
                        continue;
                    }
                    _ => {
                        return Walked {
                            run: rescaled,
                            ..walked
                        }
                    }
                }
            }
            // At the window's least, an overrun is the window's, no loss.
            if scale <= least {
                return Walked {
                    run: rescaled,
                    ..walked
                };
            }
            over = Some(over.map_or(scale, |above| above.min(scale)));
            if rounds >= shrink_rounds {
                // The shrink ran out above the least, overrunning: its
                // scale is not solved, and the bracket takes it from the
                // least up — a cut walk says it overruns, not by how
                // much, and read as just past the limit the shrink takes a
                // thousandth a round ("━━━━" at 16 pt round a 40-long arch
                // ran out cut at 1.61 of a window whose 0.5 fits).
                bracketing = Some(0);
                scale = (0.5 * (least + scale)).max(least);
                continue;
            }
            // The spacing spread put in moved clusters between stretches,
            // and read in that order the text no longer fits even with no
            // gap: shrink by what it overruns, as `fitting_scale` does — and
            // once two rounds have measured how the overrun falls with the
            // scale, by the secant through them, a little past it, since the
            // overrun can fall more slowly than the scale.
            let proportional = scale * (limit / read) * (1.0 - 1e-3);
            let next = match previous {
                Some((before, was)) if was > read && before > scale => {
                    let rate = (was - read) / (before - scale);
                    (scale - 1.25 * (read - limit) / rate).min(proportional)
                }
                _ => proportional,
            };
            previous = Some((scale, read));
            scale = next.max(least);
            continue;
        };
        // The bracket: a round that fits is kept, the largest so far, and
        // the next tried half way to the least scale that overran; one that
        // overruns lowers that, and the next is tried half way down to the
        // largest kept — the window's least until one is.
        let bracket = bracket + 1;
        bracketing = Some(bracket);
        let above = over.unwrap_or(high);
        if fits {
            fitted = Some((
                scale,
                Walked {
                    run: rescaled,
                    ..walked
                },
            ));
            if bracket >= bracket_rounds || above - scale <= scale * BRACKET_TOLERANCE {
                return fitted.map(|(_, walked)| walked).expect("a fitting round is kept");
            }
            scale = 0.5 * (scale + above);
            continue;
        }
        over = Some(above.min(scale));
        let under = fitted.as_ref().map_or(least, |(at, _)| *at);
        // The bracket closed on the window's least with no round found to
        // fit: `under` was the least assumed, never laid. One round is laid
        // there (ruling B18.1 §10.2, as amended): whole, it is laid with no
        // loss; cut, the cut is the window's, no loss.
        if fitted.is_none()
            && scale > least
            && scale - least <= least * BRACKET_TOLERANCE
            && bracket < bracket_rounds
        {
            scale = least;
            continue;
        }
        if bracket >= bracket_rounds || scale <= least || scale - under <= under * BRACKET_TOLERANCE {
            // The largest round found to fit, if its phase 2 is still
            // afforded: it was held back for when that round ran, and the
            // rounds since have spent more (#313).
            if let Some((_, kept)) = fitted {
                let affords = placed_walk.work.is_none_or(|work| {
                    work.affords_more(path, ring::phase_two_steps(kept.laying.glyphs.len(), true))
                });
                if affords {
                    return kept;
                }
                if let Some(work) = placed_walk.work {
                    work.lose(RingLoss::Uneven);
                }
                return Walked {
                    run: rescaled,
                    ..walked
                };
            }
            // Its rounds run out with its text still cut above the window's
            // least: its scale is not solved to the end, and says so (ruling
            // B18.1 §10.2). No case is known to reach this unaided: the
            // report is defensive, held where the seams cut both phases
            // short inside a span of scales that are all cut.
            if scale > least {
                if let Some(work) = placed_walk.work {
                    work.lose(RingLoss::Uneven);
                }
            }
            return Walked {
                run: rescaled,
                ..walked
            };
        }
        scale = (0.5 * (under + scale)).max(least);
    }
}

/// How near, relative to the scale, [`fit_to`]'s bracket closes on the
/// largest scale whose walk is not cut (ruling B18.1 §10).
const BRACKET_TOLERANCE: f32 = 1e-3;

/// The largest scale, at most `start`, at which `clusters` fit `length`
/// (ruling R9.3), or `low` when even that overruns.
///
/// First the shrink `s ← s·P/L(s)` (a hair under, so it converges from
/// above), at most [`FIT_ROUNDS`] times; then, if the text still
/// overruns, bisection between `low` and the last overrunning scale, at
/// most [`SOLVE_ROUNDS`] times, keeping the side that fits. Every round
/// is one arithmetic measure ([`PathWalk::measure_at_scale`], which
/// predicts the reshape's size floor); nothing is reshaped.
fn fitting_scale(
    walk: &PathWalk<'_>,
    glyphs: &[GlyphMetrics],
    clusters: &[Cluster],
    length: f32,
    start: f32,
    low: f32,
) -> f32 {
    let largest = glyphs.iter().map(|glyph| glyph.size).fold(0.0_f32, f32::max);
    let measure = |scale: f32| walk.measure_at_scale(glyphs, clusters, scale, largest);
    let fits = |scale: f32| measure(scale) <= length;
    let mut over = start;
    for _ in 0..FIT_ROUNDS {
        let at_scale = measure(over);
        if at_scale <= length {
            return over;
        }
        if over <= low {
            return low;
        }
        over = (over * (length / at_scale) * (1.0 - 1e-6)).max(low);
    }
    if fits(over) {
        return over;
    }
    if !fits(low) {
        return low;
    }
    let mut under = low;
    for _ in 0..SOLVE_ROUNDS {
        if over - under <= under * 1e-6 {
            break;
        }
        let middle = 0.5 * (under + over);
        if fits(middle) {
            under = middle;
        } else {
            over = middle;
        }
    }
    under
}

/// What a reshape at `scale` multiplies a glyph of `size` points by:
/// `scale`, unless that would take it out of the shaper's size domain,
/// which the reshape clamps it to (`clamp_font_metric`, as
/// `shape::scaled` does) — so below
/// [`MIN_FONT_SIZE_PT`] a glyph stops shrinking. A size that is not a
/// positive number (never shaped) scales by `scale`.
pub(crate) fn size_factor(size: f32, scale: f32) -> f32 {
    if size > 0.0 && size.is_finite() {
        clamp_font_metric(size * scale, MIN_FONT_SIZE_PT) / size
    } else {
        scale
    }
}

/// `Fit`'s scale window, made usable whatever it holds: a reversed pair
/// is read as the window it describes, a non-positive or non-finite
/// bound falls back to the scale it cannot be (bounds are checked at
/// load, `check_fit`; this keeps a hand-built mode from panicking
/// `f32::clamp`).
fn scale_window(min: f32, max: f32) -> (f32, f32) {
    let usable = |v: f32, fallback: f32| if v.is_finite() && v > 0.0 { v } else { fallback };
    let (min, max) = (usable(min, f32::MIN_POSITIVE), usable(max, f32::MAX));
    if min <= max {
        (min, max)
    } else {
        (max, min)
    }
}
