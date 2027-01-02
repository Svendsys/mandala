// SPDX-License-Identifier: MPL-2.0

//! A text frame's two lines along its outline's diagonal halves (#291,
//! rulings R32, R33, R33.1, R34, R35 and R38).
//!
//! The owner, on the frame text: "It should follow the path of its
//! halve, this should be adjustable in the solution. But the point here
//! was to demo the text actually taking the shape of our nodes."
//!
//! **The halves** (ruling R33). The outline is split on its diagonal, at
//! its support points in the directions `(−1, −1)` and `(1, 1)`
//! ([`Outline::support`]): the point where the tangent is at 45° on an
//! ellipse, the corner arc's midpoint on a rounded rectangle — the
//! reading of R33's "in its own aspect" that keeps every horizontal run
//! reading rightward, where the bounding box's diagonal would start the
//! second half leftward on a wide ellipse. The first line takes the
//! upper-right half — from the top-left junction clockwise over the top
//! and down the right side to the bottom-right junction — and the second
//! the lower-left half — from the top-left junction down the left side
//! and along the bottom to the bottom-right one. So every vertical run
//! reads down and every horizontal one reads right, glyphs upright. Each
//! line carries its half with it: a text that opens with a line break
//! has one line, on the second half. For a text written right to left all
//! of it is mirrored ([`place_halves`]): it is laid as said here, on the
//! outline's mirror image, and turned about.
//!
//! **The band curve** (#308, rulings B15.1, B15.4). Every ink of a
//! frame — both lines' letters and the side ornament's copies — is
//! anchored on one offset curve of the outline, at one distance `d` from
//! it all round ([`Band`], [`ArcPath::offset_at`]), so the ring of text
//! is one even offset of the node's shape and nothing steps where the
//! lines meet. A letter's anchor is its ink's center along the line and,
//! across it, its span's band center: halfway between its baseline and
//! its x-height, a property of its font and size, so a span's letters
//! share a baseline and their ascenders and descenders hang free of it
//! ([`inked_with_bands`]). A side ornament's copy is anchored at its
//! own ink's center. `d` is solved once a frame, with its clearance
//! ([`Layout::lay_clear`]): outward, the least at which every ink
//! clears the outline; inward, the frame's ink band centered on it.
//! Inward, where the outline is thinner than `2d` across — the tips of
//! a long, thin ellipse — no curve lies `d` inside it all round, and the
//! curve folds over the far side there.
//!
//! **The lines** (rulings R27, R34). R27 parts the text and sizes a
//! `Fit` frame ([`place_lines`]); a `Once` or `Spread` frame's lines are
//! parted as R27 parts them but not cut to its level span
//! ([`line_partition`]).
//!
//! **The span** (ruling R32, [`LineSpan`]). At [`LineSpan::NATURAL`]
//! each line lies at its natural width: tracked at its font's own gap,
//! centered on its half's apex (where R27 centers it), and
//! slid along its half where that would reach into a junction's
//! clearance. At [`LineSpan::WHOLE`] each end is at its junction less
//! the clearance; in between, each end moves by arc length that part of
//! the way from natural to whole, so the ends move only outward.
//!
//! **Even tracking.** Over the part it covers, a line is laid with one
//! ink gap `g` between every two neighboring letters, its letters' side
//! bearings left out, and a space's advance plus `g` more between words:
//! a word gap is `2g` plus a space. Each letter after the first is set
//! by the pairwise rule (ruling R31), as far from the last letter's ink
//! as owed, a zero gap included, so the line's length grows with `g`,
//! nearly as a line does, and `g` is solved by regula falsi from the
//! straight path's answer — or from the line's last lay in the same
//! clearance search — to the precision its letters are set to: the
//! line's first and last inks centered on its part's ends ([`track`],
//! [`solve_tracking`]). The rule is solved for each letter from where
//! the two inks would be owed apart were the path straight on, the last
//! letter's share of that its warm start, within a bracket of centers
//! too near and far enough ([`pair`], ruling R43): a lookup or a few a
//! letter, 64 at most. Round a sharp corner, where no center sets a
//! letter exactly `g` from the one before, it is set at the nearest
//! center tried past that is at least `g` away, and clear by `g` of the
//! few letters before its neighbor ([`EARLIER`]). A side ornament's
//! copies are set by the same rule ([`InkLay`]). A glyph with no
//! outline steps as its box; a line of one letter sits centered on its
//! part.
//!
//! **Each junction is a visible break** (rulings R33.1, R35.1). At every
//! span the two lines' end inks at a junction are at least two word
//! gaps apart, box to box, of the mean of the lines that have one (a
//! line of one word has none: the span stretches its letter gaps
//! alone), and with `sides` one whole copy of the ornament fits between
//! them — the clearance grown for that copy's room alone only as far as
//! the lines' slack, never pressing a line: a frame loses its sides
//! before its text (rulings R48.3, B15.5); two end inks whose outward
//! normals turn more than 135° apart are lines stacked across a thin
//! outline, and need only not touch.
//! Each line keeps its own clearance from each junction, grown round by
//! round among the lines whose drawing back parts the ends there, at
//! whole and then on at the span laid ([`Layout::lay_clear`]): each
//! round's step damped by how much drawing back eases the break wanted,
//! and no line drawn back past its slack while the other line has room
//! to give (rulings R38.1, R38.3).
//!
//! **No line is laid tighter than its font, and no two inks touch**
//! (rulings R34, R35.2). Where the halves do not hold the frame so — a
//! line its half less the clearance cannot hold at its font's gap, a
//! junction left short of a break, two inks touching — the last resorts
//! follow: a `Fit` frame is shrunk, within its bounds; a line held even
//! so by nothing is cut at its end, the placement reporting it; two
//! inks that still touch — an outline too thin to hold the two lines
//! apart — have the later line cut, or left out, the trace saying so
//! ([`Trace::cut_apart`], ruling R38.1: never
//! overlap wins over never cut); and what is left unheld even so is
//! reported in the trace ([`Unheld`]), never silent.
//!
//! Every last resort is bounded in work (rulings R35.3, R44.2, R46): a
//! shrink's probe looks first whether its lines fit at all, and a frame's
//! budget, [`STEPS_PER_GLYPH`] glyph steps a glyph of its text and at least
//! [`TRACK_BUDGET`] ([`frame_budget`]), counts all of its work — its
//! tracking and side lays, its shaping and inking, its touch checks, R27's
//! walks and its paths' tables, each weighted to about one tracking step's
//! time, and its side lays' and its tracking's path reads besides,
//! [`SIDE_READS_A_STEP`] and [`TRACK_READS_A_STEP`] to a step (#313, ruling
//! B18.1 §2), since far from the origin a cluster reads its path up to
//! 22 times where at the origin it reads it a few times. It is read before
//! every lay, build and reshape — in each tracking solve, slide, shrink
//! (its floor build too), cut and backtrack, R27's fit and a `Once`
//! filler's copies — and before each copy of a side ornament, which is laid
//! only while the frame can afford the most it may take
//! ([`SIDE_CLUSTER_READS`] reads a cluster) and the touch check of the
//! arc's copies after ([`check_steps`], at [`touch_looks`] looks a box of
//! the classes of height it holds): an arc it cannot afford is left empty,
//! or keeps the copies it has where they hold the equal-gap rule, and is
//! reported as left empty or kept short ([`Unheld::sides`]). So a frame
//! overshoots its budget by at most [`overshoot_steps`] (ruling R47.2):
//! what runs before the budget is first read — its setup, R27's first
//! reshape and one build's shaping and inking, and where it keeps R27's
//! placement its text's shaping with a `Once` filler (#387) — the lay of
//! each line that finds it spent, and the touch checks that end the frame;
//! no copy of its sides is laid past what the budget leaves for their
//! check. A frame whose budget runs out while two of its inks still touch
//! keeps the longest run of its inks that touch nothing ([`untouched`],
//! within a share of the budget held back for it), and says it was cut
//! ([`Trace::cut_apart`]). A frame's text is cut to [`MAX_PLACED_GLYPHS`]
//! at a cluster before its lines are prepared (ruling R44.1), its sides
//! placing no more than the cap leaves, so the budget is at most
//! `STEPS_PER_GLYPH × MAX_PLACED_GLYPHS`.
//!
//! **Sides.** With `sides`, an ornament closes what the lines leave
//! round each junction: whole copies, at least one and at most
//! [`MAX_SIDE_COPIES`], every gap and both joins to the text equal
//! (ruling R31's lay, seeded by the text's end inks), on the frame's band
//! curve at each copy's ink center, the ornament's ink no taller than the
//! text's x-height.
//! A frame loses its sides before its text (rulings R48.3, B15.5): a
//! junction grows for a copy's room only within its lines' slack, and a
//! frame that its sides' room leaves cut is laid again without them,
//! keeping that lay, its arcs empty and reported, where it keeps more of
//! its text.
//! The ornament is shaped into the run as a line of its own, the way a
//! `Once` filler is.

pub(crate) mod letters;

use std::cell::Cell;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::ops::Range;
use std::rc::Rc;

use glam::Vec2;

use super::lines::{frame_halves, frame_lines, letter_halves, line_partition, place_lines_in};
#[cfg(doc)]
use super::ring::READS_A_STEP;
use super::*;
use crate::document::values::FontSize;
use crate::flow::path::{Bend, CornerForm, EllipseForm, FormPoint, OffsetIn};
use crate::flow::shape::{drawn_ink, shape_run};
use crate::flow::span::FlowSpan;
use crate::font::fonts::{face_char_ink, glyph_draws, glyph_outline_ink};
use crate::font::SwashCache;

/// The most probes a line's tracking bracket is closed in ([`falsi`]):
/// as many as a bisection of a few points to some millionths of one
/// takes, though a line's length, near linear in its gap, closes in a
/// few.
const TRACK_ROUNDS: usize = 20;

/// The most times a line's tracking bracket widens looking for a gap
/// too wide to fit ([`solve_tracking`]): past about `2^24` points nothing
/// is laid.
const TRACK_DOUBLINGS: usize = 24;

/// The most rounds a natural line is slid back from its bottom-right
/// junction in: each a secant probe of the start whose line ends at the
/// clearance, its length changing only with the path's bend
/// ([`Layout::slid`]).
const SLIDE_ROUNDS: usize = 16;

/// How near the clearance a slid line's end must come, in points, where
/// the path's floats resolve that ([`resolved`]).
const SLIDE_TOLERANCE: f32 = 1e-4;

/// How many float steps of the positions compared a tolerance is held
/// to at the least ([`resolved`]).
const RESOLUTION_STEPS: f32 = 2.0;

/// `tolerance`, or [`RESOLUTION_STEPS`] float steps of a position `at`
/// along a path where those are wider — each [`ulp`]'s, one to two float
/// steps (a power of two's own `EPSILON` of it): a line's end and its part's end
/// some 2,400 points round an outline are a float step — 2.4e-4 points —
/// apart at the nearest, so a tolerance of 1e-4 there can never be met,
/// and a solve that waits for it runs out its rounds and keeps a worse
/// answer than the one it had (a slide left a line a float step too
/// long for its part, read as pressed; ruling R43).
pub(super) fn resolved(tolerance: f32, at: f32) -> f32 {
    let step = at.abs() * f32::EPSILON;
    if step.is_finite() {
        tolerance.max(RESOLUTION_STEPS * step)
    } else {
        tolerance
    }
}

/// How many [`ulp`]s apart two starts of a slide may be for a jump in
/// its line's end between them to be read as a step in the end, not a
/// slope the secant has yet to close on ([`Layout::slid`], #308): eight,
/// 8 to 16 float steps, past which the secant is still moving the start
/// by more than its floats resolve.
const SLIDE_ULPS: f32 = 8.0;

/// Whether a slide's line's end steps between two starts it tried
/// ([`Layout::slid`], ruling B15.3): `short`, a start and the miss, its
/// line's end past the clearance, short of it (negative), and `past`, one
/// whose line ends past it — within [`SLIDE_ULPS`] ulps of the start, and
/// the end moving across them by more than a line moving with its start
/// nearly one for one could, twice their distance and `tolerance`. Not a
/// number anywhere, or a bracket that is not one — `past` not after
/// `short`, or as wide as infinity — is no step.
///
/// Cost: O(1).
fn steps_between((a, short): (f32, f32), (b, past): (f32, f32), tolerance: f32) -> bool {
    let width = b - a;
    width > 0.0 && width <= SLIDE_ULPS * ulp(a.abs().max(b.abs())) && past - short > 2.0 * width + tolerance
}

/// Test seam (ruling B15.3): [`steps_between`].
#[cfg(test)]
pub(crate) fn steps_between_seam(short: (f32, f32), past: (f32, f32), tolerance: f32) -> bool {
    steps_between(short, past, tolerance)
}

/// About a float step of a position `at`: [`f32::EPSILON`] of it — for
/// `at` from `2^e` up to `2^(e+1)` one to two of its float steps, each
/// `2^(e−23)` — and the least positive `f32` at none.
fn ulp(at: f32) -> f32 {
    (at.abs() * f32::EPSILON).max(f32::MIN_POSITIVE)
}

/// The rounds a junction's clearance is grown in.
const CLEAR_ROUNDS: usize = 16;

/// The most copies of a side ornament one junction holds.
const MAX_SIDE_COPIES: usize = 256;

/// The most probes a side arc's gap is solved in past its bracket
/// ([`falsi`], ruling R44.3).
const SIDE_ROUNDS: usize = 30;

/// How narrow a side arc's gap is solved, in points, where the path's
/// floats resolve that ([`resolved`]): a thousandth of a point, the
/// pairwise rule's own tolerance (ruling R43: thirty rounds closed a
/// bracket of some points to some millionths of one).
const SIDE_PRECISION: f32 = INK_TOLERANCE;

/// How many word gaps apart two lines' end inks stay at a junction
/// (ruling R33.1).
pub(crate) const JUNCTION_WORD_GAPS: f32 = 2.0;

/// How far over the clearance the rounds aim, so a measure of it never
/// rounds below.
const CLEAR_MARGIN: f32 = 1.01;

/// The least a junction's clearance grows by in a round, in points.
const MIN_GROWTH: f32 = 0.25;

/// How many times a round of the clearance that would press a line is
/// halved before it is taken anyway.
const BACKTRACKS: usize = 6;

/// How many times a shrink's probe halves such a round (ruling R35.3):
/// a probe asks only whether its size can be held, and a round that
/// presses a line after one halving says, near enough, that it cannot.
const PROBE_BACKTRACKS: usize = 1;

/// The most probes a natural line is centered on its apex in
/// ([`falsi`]), and how near equal its two arcs either side must come,
/// in points.
const CENTER_ROUNDS: usize = 40;
const CENTER_TOLERANCE: f32 = 1e-3;

/// How far below its font's own gap a line's solved gap may fall and
/// still have it: the bisection's precision, in points.
const GAP_TOLERANCE: f32 = 1e-4;

/// The least gap a side ornament's copy is laid at, in points: past
/// [`INK_TOLERANCE`], so the pairwise rule always sets a copy clear of
/// the ink before it — an ornament with no side bearings (`─`, `█`)
/// included — rather than where its box would fall.
const JOIN_FLOOR: f32 = 4.0 * INK_TOLERANCE;

/// The rounds of bisection a `Fit` frame is shrunk in, when its halves
/// cannot hold its lines at the size R27 gave it.
const SHRINK_ROUNDS: usize = 12;

/// The shrink stops once its bracket on the scale is within this share
/// of the scale held (ruling R42.2).
const SHRINK_PRECISION: f32 = 0.01;

/// The shrink stops once its bracket spans less than this size step, in
/// points, at the frame's largest glyph (ruling R42.2).
const SHRINK_LEAST_STEP_PT: f32 = 0.25;

/// How much of the clearance of the largest size a shrink has found
/// held a probe at a larger size starts from (ruling R35.3): a clearance
/// grows with the word gap, so with the size — or stays, where a wide
/// space of no size of its own sets it — and the probe's rounds grow it
/// the rest of the way, from below.
const SEED_SHARE: f32 = 0.9;

/// The least glyph steps a frame's work may take in all, each glyph a
/// [`track`] or a side's lay sets counting one (rulings R35.3, R44.2):
/// the floor of its budget ([`frame_budget`]), which scales with its text
/// past it. A frame that reaches its budget keeps the best it has laid —
/// the largest size its shrink found clean, the cuts made so far, its
/// inks cut to those that touch nothing — and its trace reports what is
/// left unheld.
///
/// Ten times the most any real frame took while a step counted tracking
/// alone (rulings R42.3, R43.3): the aspect sweep's worst, 36,748 glyph
/// steps — the quatrain outward round the 600 × 12 rectangle, `Once` at
/// span ½, its sides' lays counted — rounded up to 40,000; the demo
/// maps' frames took under 2,400. At 30411a6e it was 2^21, and the
/// worst real frame took 306,098. Once a step counted all of a frame's
/// work (ruling R46), the sweep's worst, the quatrain inward round the
/// 50:1 ellipse, `Fit`, took 59,468: the budget was kept, six times that
/// (ruling R47.1), so the fuzzers' per-input bound holds (R45). Since
/// #304 a reshape at a size shapes nothing and is counted so
/// ([`resizing_steps`]), and an inking counts each distinct glyph's read
/// ([`inking_steps`]): the sweep's worst, the quatrain outward round the
/// 600 × 12 rectangle, `Once` at span ½ with sides, took 41,814, and the
/// budget nine times that; since #400, which lays a cut frame again
/// without its sides only where they were made room for, the worst is the
/// quatrain outward round the rounded 10:1 rectangle, `Fit` at its natural
/// span, its nearer place searched for up to [`CLOSED_IN_STEPS`] and
/// halved back to, 41,242, and the budget nine times it.
pub(crate) const TRACK_BUDGET: usize = 400_000;

/// The glyph steps a frame's work may take a glyph of its text, past
/// [`TRACK_BUDGET`] (ruling R44.2): ten times the most any frame of the
/// aspect sweep took a glyph, rounded up, while a step counted tracking
/// alone; five times its 597 once a step counted all of a frame's work
/// (rulings R46, R47.1); eight and a half times its 351 since #304,
/// which counts a reshape at a size and an inking as they run. A frame's
/// work grows with its text, so a fixed count would cut real text past
/// some length — a 2,000-word frame took more than 400,000 — where this
/// bounds the work a glyph, and the glyph cap ([`MAX_PLACED_GLYPHS`])
/// bounds the glyphs.
pub(crate) const STEPS_PER_GLYPH: usize = 3_000;

/// A frame's work budget, in glyph steps, for a text of `glyphs`
/// glyphs: [`TRACK_BUDGET`], or [`STEPS_PER_GLYPH`] a glyph where that
/// is more. At most `STEPS_PER_GLYPH × MAX_PLACED_GLYPHS`.
pub(crate) fn frame_budget(glyphs: usize) -> usize {
    #[cfg(test)]
    if let Some(budget) = BUDGET_OVERRIDE.with(Cell::get) {
        return budget;
    }
    #[cfg(test)]
    let floor = FLOOR_OVERRIDE.with(Cell::get).unwrap_or(TRACK_BUDGET);
    #[cfg(not(test))]
    let floor = TRACK_BUDGET;
    floor.max(STEPS_PER_GLYPH.saturating_mul(glyphs.min(MAX_PLACED_GLYPHS)))
}

#[cfg(any(test, fuzzing))]
thread_local! {
    /// The fuzz harness's ceiling on the glyph steps one frame laid on
    /// this thread may take: `None`, as it is unless a harness sets it,
    /// for no ceiling but the frame's budget. A frame that takes more has
    /// its budget ended there ([`Work::take`]) and [`FRAME_CUT`] set: so
    /// it stops as a frame whose budget is spent stops, at most
    /// [`overshoot_steps`] further, whichever of its searches it was in.
    /// Test and fuzz builds only, as `geometry::UNTANGLE_CEILING`: a
    /// shipped build has no ceiling and reads none.
    pub(crate) static FRAME_CEILING: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    /// Whether [`FRAME_CEILING`] has cut a frame short on this thread
    /// since it was last cleared: what was laid out then is not what the
    /// map lays out. Test and fuzz builds only.
    pub(crate) static FRAME_CUT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

// What a frame's work is counted as, in glyph steps (rulings R46.1,
// R47.3). Each weight is the most one unit of that work took under the
// ASan fuzz build, divided by 16 µs — about the most a glyph step of
// [`track`] took — and rounded up, so that one counted step takes about
// the same time whatever work it counts. What a frame counts of each
// unit follows the work as it runs: since #304 a reshape at a size counts
// no shaping where it reports none ([`resizing_steps`]), a `.notdef` a
// pass a distinct code point or a glyph of its line
// ([`SHAPE_NOTDEF_STEPS`]), and an inking a read a distinct glyph
// ([`inking_steps`]), each from what the shaper and the inker were
// counted doing, no weight timed again. Measured at e301e041, at a load
// average of 1 to 2: each call of the work timed by a temporary
// instrumentation of the engine, never committed, over every committed
// flow fuzz finding and seed and the heaviest frames a sweep of 2,600
// seeded structured inputs drew, and an upper envelope fitted to each
// call's time over its call, its glyphs and its faces (315 shapings,
// 381 inkings). The PR body of #294 has the table.

/// A [`track`], past its clusters (a step each): its setup, and the
/// lay's look at its ends round it — 11.5 µs a call ÷ 16 µs, rounded up.
pub(crate) const TRACK_CALL_STEPS: usize = 1;

/// Shaping a run, or reshaping one (`reshape`, `shape_run` in
/// `side_run`), a call: 435 µs ÷ 16 µs = 27.2, rounded up.
pub(crate) const SHAPE_CALL_STEPS: usize = 28;

/// A glyph shaped: 261 µs ÷ 16 µs = 16.3, rounded up.
pub(crate) const SHAPE_GLYPH_STEPS: usize = 17;

/// A face a shaped run's glyphs were found in: 5.2 ms ÷ 16 µs = 326,
/// rounded up to 330.
pub(crate) const SHAPE_FACE_STEPS: usize = 330;

/// A pass of the shaper through every face it has, for glyphs no face
/// holds (`.notdef`, glyph 0): 34.8 ms ÷ 16 µs = 2,173, rounded up to
/// 2,200, measured while every shaping of a run holding one made it. The
/// run lengths it was measured at are not on record (#294's table gives
/// the envelope, not its runs), so all it is taken to bound is the pass
/// of a run of one glyph, which costs no more than the pass of any run
/// the measurement saw.
///
/// Counted, since #304, for what the shaper may do for a `.notdef`
/// ([`notdef_steps`]). Since #456 that is less than is counted, for it
/// shapes a run only in a face whose character map does not rule the face
/// out (`vendor/cosmic-text/src/coverage.rs`), so these are upper bounds:
/// - of a code point no face draws it asks every face's character map,
///   once a font system, and shapes it in none; every later shaping reads
///   the answers kept (`font::tests::face_coverage_tests`). That is the
///   same whatever run holds the code point: one weight a distinct code
///   point, direction and weight, since a frame cannot know which its
///   font system has met, and what it counts must not depend on it
///   (#323);
/// - a `.notdef` cluster of several code points is mostly told the same
///   way, but one the maps tell nothing of (too long, or begun by a
///   character drawn as nothing) sends its run through every face, shaped
///   whole in each. That pass grows with the run, one shaping of its
///   glyphs a face, so it is counted as shaping is, a glyph at a time: a
///   run of `n` glyphs costs no more than `n` passes of a run of one, one
///   weight a glyph of its line.
///
/// A single-code-point `.notdef` past those is a glyph shaped
/// ([`SHAPE_GLYPH_STEPS`]), as any other.
pub(crate) const SHAPE_NOTDEF_STEPS: usize = 2_200;

/// Inking a run ([`inked`], each glyph's outline read uncached), a call:
/// 1.41 ms ÷ 16 µs = 88.2, rounded up.
pub(crate) const INK_CALL_STEPS: usize = 89;

/// A glyph inked: 83 µs ÷ 16 µs = 5.2, rounded up.
pub(crate) const INK_GLYPH_STEPS: usize = 6;

/// A face a run's inked glyphs are drawn in: 1.66 ms ÷ 16 µs = 103.8,
/// rounded up.
pub(crate) const INK_FACE_STEPS: usize = 104;

/// Ink boxes and pairs of them one glyph step weighs where two inks are
/// looked at for a touch in [`touch_scan`]'s sweep ([`touching`]): some
/// 0.4 µs a box, the sort and the sweep, so 16 µs ÷ 0.4 µs = 40 boxes,
/// rounded down to 32. Measured again at R48 (review 5739829769), each
/// box and each pair the sweep looks at a unit, on the flow_structured
/// target's ASan build over its seeds, the committed findings and the
/// heavy seeds, three runs, beside the sweep before it in the same
/// binary: at most 0.42 µs a unit over the calls of 256 units or more
/// (the sweep before, 0.50), at a load average of 2 to 6.
pub(crate) const BOXES_A_STEP: usize = 32;

/// Ink boxes and looks one glyph step weighs past [`touch_scan`]'s
/// sweep, in its strips ([`stripped`]; rulings R48.1, R50.1), a box
/// placed or copied into a class's strips a look: at most 1.97 µs a box
/// or a look over the calls of 256 units or more, measured as
/// [`BOXES_A_STEP`] is with the strips forced on, so 16 µs ÷ 1.97 µs =
/// 8.1, rounded down to 8. Measured again at R50 (review 5745584645) on
/// the strips by class of height: the flow_structured target's ASan
/// build over its seeds, the committed findings, the heavy seeds, 299
/// seeded structured inputs and twelve long-ornament frames round 2,000
/// and 20,000 outlines (calls of up to 155,732 units), three runs, at a
/// load average of about 1. The worst was a call of 258 boxes that found
/// a touch at its first look; calls of 100,000 units or more took 1.05
/// µs a unit at most. (At R48, with one strip height for every box,
/// 2.97 µs, and 4.)
pub(crate) const STRIPPED_A_STEP: usize = 8;

/// The most pairs a touch check looks at a box it is given past what
/// its classes of height add (rulings R48.2, R51.2): twice the most any
/// check made over its corpus ([`TOUCH_LOOKS_BASE_MEASURED`]) — its
/// sweep's looks and each class's own strips' ([`stripped`]).
pub(crate) const TOUCH_LOOKS_BASE: usize = TOUCH_LOOKS_BASE_MEASURED * 2;

/// The most pairs a touch check looked at a box in its sweep and within
/// each class's own strips, rounded up, over the frames
/// [`TOUCH_LOOKS_A_CLASS_MEASURED`] is measured over (ruling R51.2):
/// 4.96, 506 looks over 102 boxes, the quatrain round the budget grid's
/// 1,000 × 20 ellipse, a check of three classes; over a check of
/// thousands of boxes, 4.15 (a long ornament round a 20,000 sharp
/// square, 48,025 boxes). Pinned by
/// `test_flow_halves_a_touch_check_looks_at_few_pairs_a_box` over the
/// sweep and the demo maps, by the budget grids over theirs, and by the
/// long-ornament and mixed-size pins (`looks_as_measured`).
pub(crate) const TOUCH_LOOKS_BASE_MEASURED: usize = 5;

/// The most pairs a touch check looks at a box for each class of height
/// it holds (rulings R48.2, R51.2): twice the most any check made over
/// its corpus ([`TOUCH_LOOKS_A_CLASS_MEASURED`]) — the boxes a class pair
/// places and the looks between them ([`stripped`]).
pub(crate) const TOUCH_LOOKS_A_CLASS: usize = TOUCH_LOOKS_A_CLASS_MEASURED * 2;

/// The most pairs a touch check looked at a box for each class of height
/// it held, rounded up, between a class and the finer ones — each finer
/// box placed in its strips or each of its boxes copied into theirs, and
/// the looks between them ([`stripped`]) — over the aspect sweep, the
/// budget grids, the demo maps' frames, the long-ornament and mixed-size
/// pins and every committed flow fuzz finding (ruling R51.2):
/// 1.50, 1,654 looks over 79 boxes of 14 classes, the reviewer's text of
/// 14 sizes from 0.5 to 4,096 pt round a 2,000 sharp square, `Fit`
/// (review 5751828253: 1,885 looks over those 79 boxes in all, 23.86 a
/// box); over a check of thousands of boxes, 1.28 (a long text's frame,
/// 1,118 boxes of two classes). Pinned as [`TOUCH_LOOKS_BASE_MEASURED`]
/// is. (At R50, one bound of 18 a box for every check, `TOUCH_LOOKS_A_BOX`,
/// measured as 8.58 over a corpus with no text of mixed sizes.)
pub(crate) const TOUCH_LOOKS_A_CLASS_MEASURED: usize = 2;

/// The most pairs a touch check of `classes` classes of height looks at
/// a box (rulings R48.2, R51.2): [`TOUCH_LOOKS_BASE`], and
/// [`TOUCH_LOOKS_A_CLASS`] for each class. What a side arc holds back for
/// its check rests on it ([`check_steps`]), and with it
/// [`overshoot_steps`]; the flow fuzz property fails a frame whose check
/// looks at more.
///
/// A box is weighed against every coarser class the check holds, near
/// it or not: a lookup that charged it only for the coarser inks near
/// it, along the axis as well as across, would still look for them in
/// each class, so the classes are counted instead. A check holds no more
/// classes than its frame's inks can reach as placed
/// ([`reachable_classes`]): each ink's extent as shaped, give or take
/// what placing it where the frame lies rounds it by
/// ([`placement_error`]; rulings R51.2, B46.1). So the count is known
/// before the fill, from the sizes and the float resolution where the
/// frame lies, and the font-size window and that resolution bound it
/// (the ceiling): every size is from 0.5 to 4,096 pt, so an ink no
/// taller than twice its size is less than 8,192 tall, and the least
/// class, of an ink of no height and [`TOUCH`], is −9. With no
/// coordinate a frame places from further than `M` from the origin, an
/// ink of the window is placed less than `8,192 + (M + 8,192) × 2⁻²²`
/// tall, so the check holds the classes from −9 to that height's: 24
/// classes for `M` up to 3.4 × 10¹⁰ (class 14 holds every height to
/// 16,383.98), and one more for each doubling of `M` past it; and one
/// more for each doubling of an ink past twice its size. Where `M` is
/// not finite, every class an `f32` extent has: 140, from −9 to 129 and
/// an infinite extent's (`test_flow_halves_the_class_ceiling_grows_with_where_a_frame_lies`).
pub(crate) fn touch_looks(classes: usize) -> usize {
    TOUCH_LOOKS_BASE.saturating_add(TOUCH_LOOKS_A_CLASS.saturating_mul(classes))
}

/// The most glyph steps a touch check of `boxes` boxes of `classes`
/// classes of height counts while it looks at no more than
/// [`touch_looks`] pairs a box (rulings R48.2, R51.2): its sweep,
/// [`SWEEP_PAIRS`] looks a box at most, and past it its strips, each at
/// its weight.
pub(crate) fn check_steps(boxes: usize, classes: usize) -> usize {
    let swept = boxes.saturating_add(boxes.saturating_add(1).saturating_mul(SWEEP_PAIRS));
    let stripped = boxes.saturating_add(boxes.saturating_mul(touch_looks(classes)));
    weighing_steps(swept).saturating_add(stripped.div_ceil(STRIPPED_A_STEP))
}

/// How much a placed extent's rounding is a share of its reach and its
/// size at most ([`placement_error`]): 2⁻²², twice what the derivation
/// owes.
const PLACED_ROUNDING: f64 = 1.0 / (1_u64 << 22) as f64;

/// What a placed extent's rounding is at the least, past its share
/// ([`placement_error`]): more than 2⁻¹⁴⁶, sixteen times η, nearly three
/// times the most the derivation's subnormal parts add, `6η`.
const PLACED_FLOOR: f64 = 1.2e-44;

/// How far an ink box's extent across an axis, as a frame places it and
/// a touch check measures it, may lie from `size`, its ink's extent there
/// as shaped, where no coordinate the box is placed from is further than
/// `reach` from the origin (ruling B46.1): `(reach + size) × 2⁻²²` and
/// [`PLACED_FLOOR`]. Not finite where `reach` is not.
///
/// The derivation. A frame places an ink box at a point `p`, an `f32` of
/// its own, as `p + v₀` to `p + v₁`, each `vₖ` `∓` the ink's half size as
/// shaped, an `f32`: every ink a touch check weighs, a line's and a side
/// copy's alike, is set so at its center (`InkLay::cluster`, #362).
/// Each corner is rounded once, to `cₖ = (p + vₖ)(1 + εₖ) + ηₖ`, where
/// `|εₖ| ≤ u = 2⁻²⁴` and `|ηₖ| ≤ η = 2⁻¹⁵⁰` (round to nearest in
/// binary32), and `|p + vₖ| ≤ reach`. The check measures `h' = c₁ − c₀`,
/// rounded once more (`stripped`'s `class`), and the size as shaped is
/// `s = v₁ − v₀`, rounded once. So `|h' − s| ≤ 2(u·reach + η) + u·s + η`
/// from the corners and the shaped size, and `u·|c₁ − c₀| + η` from the
/// measure, `|c₁ − c₀| ≤ s(1 + u) + η + 2(u·reach + η)`: at most
/// `2⁻²³(reach + s)(1 + 2⁻²³) + 6η`, which this is twice, and more.
/// However many roundings `p` took to reach, it is one `f32` both corners
/// share, and only its magnitude, in `reach`, counts.
pub(crate) fn placement_error(reach: f64, size: f32) -> f64 {
    (reach + f64::from(size).abs()) * PLACED_ROUNDING + PLACED_FLOOR
}

/// The largest `f32` no greater than `x`.
fn f32_below(x: f64) -> f32 {
    let near = x as f32;
    if f64::from(near) > x {
        near.next_down()
    } else {
        near
    }
}

/// The least `f32` no less than `x`: infinite past the largest, and where
/// `x` is not a number.
fn f32_above(x: f64) -> f32 {
    let near = x as f32;
    if x.is_nan() {
        f32::INFINITY
    } else if f64::from(near) < x {
        near.next_up()
    } else {
        near
    }
}

/// The offset a frame's band curve is tried at next, laid at `offset`
/// and missing what its inks want by `miss`, the offset tried before and
/// its miss `before` ([`solve_offset`], [`Layout::clear_at`]): where the
/// line through the two misses crosses none (the secant), or `fallback`
/// without a line or where it does not cross; held to within `bound` of
/// none either way ([`held_offset`], ruling B46.2).
pub(crate) fn next_offset(
    offset: f32,
    miss: f32,
    before: Option<(f32, f32)>,
    fallback: f32,
    bound: f32,
) -> f32 {
    let next = match before {
        Some((was, missed)) if missed != miss => offset - miss * (offset - was) / (miss - missed),
        _ => fallback,
    };
    held_offset(if next.is_finite() { next } else { fallback }, bound)
}

/// `offset` held to within `bound` of none either way (ruling B46.2):
/// what every offset a frame's band curve is tried at is held to
/// ([`Layout::text_bound`]). A bound that is not finite holds nothing.
/// The secant through two misses that nearly agree steps far past it.
fn held_offset(offset: f32, bound: f32) -> f32 {
    if bound.is_finite() && bound >= 0.0 {
        offset.clamp(-bound, bound)
    } else {
        offset
    }
}

/// How many classes of height a touch check of boxes of `sizes` holds
/// at most, across either axis it may sweep along ([`stripped`]; rulings
/// R51.2, B46.1): of each size with a reach, an ink's extents as shaped,
/// every class an extent of it placed no further than its reach from
/// the origin can take ([`placement_error`]), from its extent less the
/// error, or none, to its extent and the error — and the class of an
/// infinite extent where that passes the largest `f32`, past which the
/// measure is one; of each size with none, a box's as placed, its own
/// classes ([`strip_class`]), as the check classes them. Across each axis the
/// distinct classes of them all, whichever axis holds more. A size with
/// no ink to touch with ([`has_ink`]) is left out, as the check leaves it
/// out: placed, it has none either, its two corners being one sum.
///
/// Cost: one range of classes for each size and axis, and a sort of each
/// axis's ranges.
pub(crate) fn reachable_classes(sizes: impl IntoIterator<Item = (Vec2, Option<f64>)>) -> usize {
    let infinite = strip_class(f32::INFINITY);
    let mut across: [Vec<(i32, i32)>; 2] = [Vec::new(), Vec::new()];
    for (size, reach) in sizes {
        if !has_ink((Vec2::ZERO, size)) {
            continue;
        }
        for (ranges, extent) in across.iter_mut().zip([size.y, size.x]) {
            let Some(reach) = reach else {
                let class = strip_class(extent);
                ranges.push((class, class));
                continue;
            };
            let error = placement_error(reach, extent);
            let (low, high) = if error.is_finite() {
                (f64::from(extent) - error, f64::from(extent) + error)
            } else {
                (0.0, f64::INFINITY)
            };
            ranges.push((
                strip_class(f32_below(low.max(0.0))),
                strip_class(f32_below(high.min(f64::from(f32::MAX)))),
            ));
            if high > f64::from(f32::MAX) {
                ranges.push((infinite, infinite));
            }
        }
    }
    across
        .iter_mut()
        .map(|ranges| {
            ranges.sort_unstable();
            let mut count = 0_usize;
            let mut open: Option<(i32, i32)> = None;
            for &(low, high) in ranges.iter() {
                open = match open {
                    Some((from, to)) if i64::from(low) <= i64::from(to) + 1 => Some((from, to.max(high))),
                    Some((from, to)) => {
                        count += (i64::from(to) - i64::from(from) + 1) as usize;
                        Some((low, high))
                    }
                    None => Some((low, high)),
                };
            }
            if let Some((from, to)) = open {
                count += (i64::from(to) - i64::from(from) + 1) as usize;
            }
            count
        })
        .max()
        .unwrap_or(0)
}

/// How far from the origin a point of a frame's band curve lies at most,
/// along either axis, its outline reaching `outline` from it
/// ([`Halves::reach`]) and the curve `offset` off it (ruling B46.1):
/// `(2 × outline + |offset| / cos(INSIDE_TURN)) × (1 + 2⁻¹⁶)`, infinite
/// where either is not finite.
///
/// The derivation ([`ArcPath::offset_at`]). A point of the curve is a
/// point of the outline, within its rectangle, moved `offset` along a
/// normal of length one; or, round a sharp corner outward, the corner's
/// point moved along a side no further than half that side — less than
/// the rectangle is across, so less than `2 × outline` from the origin —
/// and `offset` along its normal; or, inside a bend inward, the corner's
/// point moved along its bisector by the offset inside it, no more than
/// `|offset|`, over the cosine of half the bend's turn, which is less
/// than `INSIDE_TURN` there. A model letter is set on a form of the
/// curve where the form holds it ([`model_set`]), within float error of
/// the curve's own point there (`check_pair_model`). The last factor
/// covers the roundings of each.
fn band_reach(outline: f64, offset: f64) -> f64 {
    let fold = 1.0 / f64::from(crate::flow::path::INSIDE_TURN).cos();
    let reach = (2.0 * outline + offset.abs() * fold) * (1.0 + REACH_SLACK);
    if reach.is_finite() {
        reach
    } else {
        f64::INFINITY
    }
}

/// The share of a reach added for the roundings it was found through
/// ([`band_reach`], [`placed_reach`]): 2⁻¹⁶, past the few `f32`
/// roundings of 2⁻²⁴ each that set a point and its ink.
const REACH_SLACK: f64 = 1.0 / (1_u64 << 16) as f64;

/// The most the coordinates an ink is placed from lie past the frame's
/// band curve's point it is anchored at, along either axis, an ink of
/// `ink` (in its cluster's box coordinates, `Cluster::ink`) whose anchor
/// lies `anchor` below its baseline ([`Band::anchor`]): its center's rise
/// from its anchor, at most `|anchor|` and its center's own height, and
/// its center and half size besides (rulings R33.1, B46.1). What a line's
/// ink box's corners lie off the curve (`InkLay::cluster`: its center set
/// `rise` below the curve's point, its corners its half size off it), and
/// what the offset an ink wants of the curve reaches ([`Reach::of`]: no
/// further than its box's support along a normal of length one, where it is
/// past the outline's tangent under its anchor, and its rise along it).
fn ink_reach(anchor: f32, ink: Ink) -> f64 {
    let l1 = |v: Vec2| f64::from(v.x).abs() + f64::from(v.y).abs();
    let center = (ink.min + ink.max) * 0.5;
    let half = (ink.max - ink.min) * 0.5;
    nan_as_infinite(f64::from(anchor).abs() + l1(center) + l1(half))
}

/// The most the coordinates an ink of a side ornament's `clusters` (of
/// `run`) is placed from lie past the band curve's point its cluster is
/// anchored at, along either axis (rulings B46.1; #362): each inked
/// cluster is set as a line's ink is, its box its half size off its center
/// `rise` below the point (`InkLay::cluster`), within [`ink_reach`] of it.
/// What the touch check of its arcs weighs; none with no ink.
fn side_ink_reach(band: &Band, run: &ShapedRun, clusters: &[Cluster]) -> f64 {
    clusters
        .iter()
        .filter(|cluster| inks(cluster))
        .filter_map(|cluster| {
            let ink = cluster.ink?;
            Some(ink_reach(
                band.anchor(&run.glyphs[cluster.glyphs.start], ink),
                ink,
            ))
        })
        .fold(0.0, f64::max)
}

/// A frame's builds as [`untouched`]'s share was held for them (ruling
/// B46.3, `SHARE_CLASSES`).
#[cfg(test)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct ShareTrace {
    /// The classes of height the inks of the frame's first build can take
    /// placed ([`Layout::text_bound`]), and the most those of any build
    /// the share was held for can.
    pub(crate) first: usize,
    pub(crate) most: usize,
    /// The classes the share was held for once the frame's builds were
    /// done and one was kept.
    pub(crate) held: usize,
    /// The builds past the first refused, the budget the builds before
    /// them left too small for the share ([`Work::holds_share`]).
    pub(crate) refused: usize,
    /// The builds whose inks can take fewer classes than a build's
    /// before them.
    pub(crate) fell: usize,
    /// Whether the build kept was the frame's first, at R27's size.
    pub(crate) kept_first: bool,
    /// The most what the frame had spent and its share passed its budget
    /// by, `spent + reserve − budget`, as a build past the first was held
    /// for: none past it where at most 0. `None` where no build past the
    /// first was held for.
    pub(crate) room_past: Option<i64>,
}

/// Note in a test what a frame's inks wanted of its offset, `wanted`,
/// against the bound every offset tried is held to (`WANTS_PAST`).
#[cfg(test)]
fn note_wants(wanted: f32, bound: f32) {
    if wanted.is_finite() {
        let past = f64::from(wanted.abs()) - f64::from(bound);
        WANTS_PAST.with(|most| {
            most.set(if most.get().is_nan() {
                past
            } else {
                most.get().max(past)
            })
        });
    }
}

/// `reach`, or infinite where it is not a number: a reach that does not
/// bound counts as one that bounds nothing, and `f64::max` would drop it.
fn nan_as_infinite(reach: f64) -> f64 {
    if reach.is_nan() {
        f64::INFINITY
    } else {
        reach
    }
}

/// How far from the origin a coordinate an ink is placed from lies at
/// most, its frame's band curve's points within `band` of it
/// ([`band_reach`]) and the ink within `ink` of its point there along
/// either axis: the two together and [`REACH_SLACK`] (ruling B46.1).
fn placed_reach(band: f64, ink: f64) -> f64 {
    (band + ink) * (1.0 + REACH_SLACK)
}

/// Clusters one glyph step walks in R27's arithmetic lays
/// (`lines::Lines`): some 1.3 µs a cluster along a path, so 16 µs ÷
/// 1.3 µs = 12 clusters, rounded down to 8.
pub(crate) const CLUSTERS_A_STEP: usize = 8;

/// Clusters one glyph step walks in a side arc's model lays
/// ([`InkLay::modeled`], #309, ruling B16.2a): at most 6.03 µs a cluster
/// over the calls of 32 clusters or more (4.28 over those of 256 or
/// more), so 16 µs ÷ 6.03 µs = 2.65, rounded down to 2. Measured as
/// [`CLUSTERS_A_STEP`]'s ruling R47.3 asks — each model lay timed by a
/// temporary instrumentation of the engine, never committed, on the flow
/// targets' ASan build over their seeds, every committed flow finding and
/// the heavy seeds, three runs each, at a load average of about 2.
///
/// A lay counts its clusters at this weight rounded up once over the lay,
/// copy by copy as its budget lets it lay them
/// ([`SideOrnament::modeled`]), and its path's reads besides, at
/// [`SIDE_READS_A_STEP`] to a step (#313, ruling B18.1 §3). Checked again
/// under that counting, in time a counted step: over the 2,750 model lays
/// of the 210 frames [`SIDE_READS_A_STEP`] was measured on, origin lays
/// included, each at the least of three runs at a load average of 2.1 to
/// 2.9, the worst took 4.41 µs a counted step — a lay of 494 clusters
/// round an ellipse 2,000 across at the origin — at most 2.22 µs a
/// cluster, within the 16 µs a step is weighed at, and the constant
/// stands. One lay, of `x` round a square 20,000 across at the origin,
/// took 42 µs a counted step in every run and 4.5 when its frame was laid
/// alone: a pause of the instrumented build at the same point of its
/// corpus, which is left out — the 38.5 µs a counted step #313 first
/// reported for it was that pause.
pub(crate) const MODEL_CLUSTERS_A_STEP: usize = 2;

/// Path reads ([`ArcPath::reads`]) one glyph step weighs in a frame's side
/// ornament's lays (#313), past their step a cluster: at most 3.13 µs a
/// read, all of a lay's time over its reads, over the lays of 512 reads or
/// more that read their path eight times a cluster or more, so 16 µs ÷
/// 3.13 µs = 5.1 reads, rounded down to 4. A side's read is a point on the
/// band curve and a try of the pairwise rule's straight-path model with
/// it ([`pair`]), dearer than a `Repeat` ring's read, which
/// [`READS_A_STEP`] weighs: at that weight the worst lay took 26.6 µs a
/// counted step. Measured as [`CLUSTERS_A_STEP`]'s ruling R47.3 asks —
/// each side lay timed by a temporary instrumentation of the engine, never
/// committed, on the flow targets' ASan build, over 210 frames with side
/// ornaments (five ornaments round ellipses, sharp and rounded squares
/// 2,000 and 20,000 across at the origin, 2,000 across 10⁷ to 3·10⁸ from
/// it and 200,000 across 10¹⁰ from it, outward and inward), three runs,
/// each lay at the least of its three times, at a load average of 2.4 to
/// 3.7. Beside a step a cluster, every lay of 16 counted steps or more
/// then took at most 10.2 µs a step.
pub(crate) const SIDE_READS_A_STEP: usize = 4;

/// The glyph steps `reads` path reads of a side ornament's lays count
/// ([`SIDE_READS_A_STEP`] to a step, #313).
fn side_read_steps(reads: usize) -> usize {
    reads.div_ceil(SIDE_READS_A_STEP)
}

/// Path reads ([`ArcPath::reads`]) one glyph step weighs in a frame's
/// tracking ([`track`]; #313, ruling B18.1 §2), past the one read a cluster
/// its step a cluster already weighs: a line's cluster reads its path about
/// once at the origin, where [`CLUSTERS_A_STEP`]'s and the tracking step's
/// weights were measured, and eleven to thirteen times 3·10⁷ from it and
/// beyond (review 5902086644). At most 1.22 µs a read past the first a
/// cluster, all of a track's time over those reads, over the tracks of 128
/// such reads or more that read their path eight times a cluster or more,
/// so 16 µs ÷ 1.22 µs = 13.1 reads, rounded down to 8. Before those reads
/// were counted, the worst track took 11.9 µs a counted step, and at this
/// weight 6.5. Measured as [`CLUSTERS_A_STEP`]'s ruling R47.3 asks — each
/// track timed by a temporary instrumentation of the engine, never
/// committed, on the flow targets' ASan build, over the 210 frames
/// [`SIDE_READS_A_STEP`] was measured on, three runs, each track at the
/// least of its three times, at a load average of 2.1 to 2.9. Three of
/// those 42,145 tracks took 20 to 41 µs a step in every run, and 0.3 to 0.8
/// when their frame was laid alone: pauses of the instrumented build at the
/// same points of its corpus, not their work, which are left out.
pub(crate) const TRACK_READS_A_STEP: usize = 8;

/// The glyph steps `reads` path reads of a frame's tracking count
/// ([`TRACK_READS_A_STEP`] to a step, #313).
fn track_read_steps(reads: usize) -> usize {
    reads.div_ceil(TRACK_READS_A_STEP)
}

/// The most glyph steps one [`track`] of `glyphs` glyphs counts (#313,
/// ruling B18.1 §2): a step a glyph and [`TRACK_CALL_STEPS`], and its
/// path's reads past one a cluster, [`TRACK_CLUSTER_READS`] less one a
/// glyph at the most, [`TRACK_READS_A_STEP`] to a step
/// ([`Work::track_read`]).
pub(crate) fn track_steps(glyphs: usize) -> usize {
    glyphs
        .saturating_add(TRACK_CALL_STEPS)
        .saturating_add(track_read_steps(glyphs.saturating_mul(TRACK_CLUSTER_READS - 1)))
}

/// Samples of an arc-length table one glyph step weighs, where a frame's
/// setup builds its halves' paths or a `Repeat` ring its path
/// ([`ArcPath::closed`], [`ArcPath::table_samples`]; #309, ruling
/// B16.3a): at most 0.164 µs a sample over the builds of 1,024 samples or
/// more (0.134 over those of 16,384 or more, the largest of
/// [`MAX_TABLE_SAMPLES`](crate::flow::MAX_TABLE_SAMPLES) + 1), so 16 µs ÷
/// 0.164 µs = 97.6, rounded down to 64 — at which no build of any size
/// took more than 13 µs a step it is charged. Measured as
/// [`CLUSTERS_A_STEP`]'s ruling R47.3 asks — each table's build timed by a
/// temporary instrumentation of the engine, never committed, on the flow
/// targets' ASan build over their seeds, every committed flow finding and
/// the heavy seeds, three runs each, and a sweep of 2,600 seeded
/// structured inputs, at a load average of about 2.
pub(crate) const TABLE_SAMPLES_A_STEP: usize = 64;

/// The glyph steps building tables of `samples` samples in all counts
/// (ruling B16.3a): [`TABLE_SAMPLES_A_STEP`] samples a step, none for
/// none.
pub(crate) fn table_steps(samples: usize) -> usize {
    samples.div_ceil(TABLE_SAMPLES_A_STEP)
}

/// A frame's own setup, past what it counts — its partition, its runs
/// cloned — some 1 ms ÷ 16 µs, rounded up. (That 1 ms held its halves'
/// tables too, which are counted since #309 at their samples,
/// [`table_steps`].)
pub(crate) const FRAME_STEPS: usize = 64;

/// The distinct faces `run`'s glyphs are drawn in.
fn faces(run: &ShapedRun) -> usize {
    let mut faces = Vec::new();
    for glyph in run.layout_glyphs() {
        if !faces.contains(&glyph.font_id) {
            faces.push(glyph.font_id);
        }
    }
    faces.len()
}

/// The glyph steps the shaper's passes through every face for `run`'s
/// `.notdef`s may cost a shaping at the most ([`SHAPE_NOTDEF_STEPS`],
/// #304): a pass for each distinct one-code-point `.notdef` (its code
/// point, the run's direction, its weight), and for each line holding a
/// `.notdef` cluster of several code points a pass a glyph of the line,
/// whose shaped runs, its words, the shaper may pass through every face
/// whole.
///
/// Cost: one pass over the glyphs, and a sort of the one-code-point
/// `.notdef`s' keys.
pub(crate) fn notdef_steps(run: &ShapedRun) -> usize {
    let mut asked: Vec<(&str, u16, bool)> = Vec::new();
    let mut passed = 0usize;
    for line in run.buffer.layout_runs() {
        let mut whole = false;
        for glyph in line.glyphs.iter().filter(|glyph| glyph.glyph_id == 0) {
            let cluster = line.text.get(glyph.start..glyph.end).unwrap_or_default();
            if cluster.chars().nth(1).is_some() {
                whole = true;
            } else {
                asked.push((cluster, glyph.font_weight.0, glyph.level.is_rtl()));
            }
        }
        if whole {
            passed = passed.saturating_add(line.glyphs.len());
        }
    }
    asked.sort_unstable();
    asked.dedup();
    SHAPE_NOTDEF_STEPS.saturating_mul(asked.len().saturating_add(passed))
}

/// The glyph steps shaping `run` counts (ruling R46.1).
pub(crate) fn shaping_steps(run: &ShapedRun) -> usize {
    SHAPE_CALL_STEPS
        .saturating_add(SHAPE_GLYPH_STEPS.saturating_mul(run.glyphs.len()))
        .saturating_add(SHAPE_FACE_STEPS.saturating_mul(faces(run)))
        .saturating_add(notdef_steps(run))
}

/// The glyph steps a reshape to `run` counts, as the reshape reports it
/// (`shape::reshape`; #304). One that `shaped` counts its shaping
/// ([`shaping_steps`]). One that did not took its source's shaping
/// (`flow::tests::reshape_tests`: such a reshape makes no shaping), so no
/// face is tried and no `.notdef` asked about. What is left is the
/// buffer's setup, at a call's weight ([`SHAPE_CALL_STEPS`]), and walks
/// over the run's own glyphs, its layout's and its metrics' (a pen
/// advanced a glyph, a search into its pieces and its clusters, a font
/// lookup at a change of face). These are weighed as R27's arithmetic lays
/// walk their clusters, [`CLUSTERS_A_STEP`] a step.
///
/// (Until #304 every reshape shaped, and counted [`SHAPE_GLYPH_STEPS`] a
/// glyph, the cost of a glyph shaped in a face, and of the fallback's
/// merge round it.)
pub(crate) fn resizing_steps(run: &ShapedRun, shaped: bool) -> usize {
    if shaped {
        shaping_steps(run)
    } else {
        SHAPE_CALL_STEPS.saturating_add(run.glyphs.len().div_ceil(CLUSTERS_A_STEP))
    }
}

/// [`resizing_steps`] for a reshape of `run` to another size not yet made,
/// for a bound read before it ([`build_steps`], [`overshoot_steps`]): as
/// the reshape's own gate predicts it ([`resizes`](crate::flow::shape::resizes)).
/// A frame counts the reshape's report, not this.
pub(crate) fn predicted_resizing_steps(run: &ShapedRun) -> usize {
    resizing_steps(run, !crate::flow::shape::resizes(run))
}

/// The glyph steps inking `run` counts (ruling R46.1), as [`inked`] does
/// it: a cold read of each distinct glyph's outline ([`INK_GLYPH_STEPS`];
/// a glyph the run repeats reads the ink its first read did, #309), and
/// past those a walk over every glyph, a search of the inks read, weighed
/// as R27's arithmetic lays walk their clusters ([`CLUSTERS_A_STEP`] a
/// step).
///
/// Cold, though the outlines read are kept since #304
/// (`fonts::cached_outline_bounds`): a frame cannot know which its thread
/// has kept, and what it counts must not depend on it (#323). (Until
/// #304 every glyph counted a read.)
pub(crate) fn inking_steps(run: &ShapedRun) -> usize {
    let faces = faces(run);
    let mut keys: Vec<InkKey> = run
        .glyphs
        .iter()
        .zip(run.layout_glyphs())
        .filter(|(glyph, _)| !glyph.blank)
        .map(|(_, laid)| ink_key(laid))
        .collect();
    keys.sort_unstable();
    keys.dedup();
    INK_CALL_STEPS
        .saturating_add(INK_GLYPH_STEPS.saturating_mul(keys.len()))
        .saturating_add(run.glyphs.len().div_ceil(CLUSTERS_A_STEP))
        .saturating_add(INK_FACE_STEPS.saturating_mul(faces))
}

/// How many [`track`]s of every glyph a frame may take past its spent
/// budget: a lay of each line — the slide's and the solve's probe that
/// notices the budget is spent, and the check at the font's gap — the
/// look at whether its lines fit, and the touch checks that end the
/// frame, a step every [`BOXES_A_STEP`] boxes and pairs looked at
/// (ruling R44.2; pinned by the `PAST_BUDGET` grid,
/// `flow::tests::budget_tests`).
pub(crate) const OVERSHOOT_TRACKS: usize = 8;

/// The most glyph steps one build of a frame's text counts in shaping
/// and inking (ruling R47.2), for a text shaped as `text` and, with
/// sides, an ornament shaped alone as `ornament`: the text reshaped at a
/// size ([`predicted_resizing_steps`]) and inked, its spans' band centers read with it
/// ([`band_steps`], #308); with sides, the ornament and an `x` shaped and inked
/// to size it, and shaped and inked again beside the text, which is
/// shaped again with it (`side_run`). Each run's own faces and
/// `.notdef`s are counted, as the build counts them.
pub(crate) fn build_steps(text: &ShapedRun, ornament: Option<&ShapedRun>) -> usize {
    let alone = predicted_resizing_steps(text)
        .saturating_add(inking_steps(text))
        .saturating_add(band_steps(text));
    let Some(ornament) = ornament else {
        return alone;
    };
    let x = SHAPE_CALL_STEPS
        + SHAPE_GLYPH_STEPS
        + SHAPE_FACE_STEPS
        + INK_CALL_STEPS
        + INK_GLYPH_STEPS
        + INK_FACE_STEPS;
    let beside = shaping_steps(ornament).saturating_add(inking_steps(ornament));
    alone
        .saturating_add(shaping_steps(text))
        .saturating_add(x)
        .saturating_add(beside.saturating_mul(2))
}

/// The most glyph steps a frame of `text` may take past its budget
/// (ruling R47.2): what runs before its budget is first read — its own
/// setup ([`FRAME_STEPS`]), its paths' tables of `tables` samples
/// ([`table_steps`]; ruling B16.3a, `place::setup_table_samples`), R27's
/// walk of its text's clusters to part it into lines, and, for a `Fit`
/// frame (`sized`), R27's search for the size it fits — a lay of its
/// lines at each end of the size window and at each of up to
/// `SOLVE_ROUNDS` sizes between, each a walk of its clusters
/// ([`CLUSTERS_A_STEP`] a step) — and its reshape at that size
/// ([`predicted_resizing_steps`]) — the inking its lines are parted on
/// (`parting_run`, #333; [`inking_steps`]), one build's shaping and inking
/// ([`build_steps`]), a lay of each line ([`OVERSHOOT_TRACKS`] `track`s of
/// every glyph, each with its path's reads, [`track_steps`]), which the
/// touch checks that end the frame fall within, and, for a frame that
/// keeps R27's placement with a `Once` filler, the `filled` steps of
/// shaping its text with the filler appended ([`filler_steps`], #387;
/// nothing for any other frame), which a text of code points no face
/// draws makes past any rate of its glyphs. A budget is read before each
/// build, each reshape of R27's fit, each lay and each copy of a side
/// ornament, so no more than one of each runs past it; [`untouched`] runs
/// within the budget, which holds its share back, and so does a side
/// arc's touch check, held back before each copy ([`check_steps`], ruling
/// R48.2). That rests on three assumptions, which the flow fuzz property
/// holds every frame to: that no touch check looks at more than
/// [`touch_looks`] pairs a box of the classes of height it holds; that no
/// side arc's check holds more classes than its arc held back for
/// ([`reachable_classes`], over the text's boxes and the ornament's inks,
/// placed where the frame lies, before the fill; rulings R51.2, B46.1);
/// and that no check of [`untouched`] holds more than its share was held
/// back for (ruling B46.2). A check's looks are the inks near each box,
/// whatever the tallest box ([`stripped`], ruling R50.1), and a few for
/// each class of height it holds (ruling R51.2); the structured
/// fuzzer draws long mixed side ornaments and texts of up to 16 sizes, as
/// a map may hold (rulings R50.3, R51.2), so a geometry that breaks it is
/// a finding. The first build holds `untouched`'s share after the frame's
/// setup, its tables, R27's walks and reshape and the build's own shaping
/// and inking have taken their steps, which may leave the budget less
/// than the share; each of those is counted here in full, and the share
/// is at most the budget, so the frame still ends within the two — and a
/// build past the first whose share the budget left does not hold is
/// refused (`Work::holds_share`, ruling B46.3).
pub(crate) fn overshoot_steps(
    text: &ShapedRun,
    ornament: Option<&ShapedRun>,
    sized: bool,
    tables: usize,
    filled: usize,
) -> usize {
    // (Until #304 every reshape counted a shaping, and the build's, which
    // a build at the text's own size never makes, held R27's walks.)
    let walk = text.glyphs.len().div_ceil(CLUSTERS_A_STEP).max(1);
    let r27 = if sized {
        predicted_resizing_steps(text).saturating_add((SOLVE_ROUNDS + 2).saturating_mul(walk))
    } else {
        0
    };
    // Words of the other direction are laid twice ([`track_lays`]): in a
    // text written right to left, at the most all of it.
    let sided = 1 + usize::from(leftward::is_leftward(text));
    let lays = text.glyphs.len().saturating_mul(sided);
    FRAME_STEPS
        .saturating_add(table_steps(tables))
        .saturating_add(walk)
        .saturating_add(r27)
        .saturating_add(build_steps(text, ornament))
        .saturating_add(inking_steps(text))
        .saturating_add(OVERSHOOT_TRACKS.saturating_mul(track_steps(lays)))
        .saturating_add(filled)
}

/// The most glyph steps a frame of `text` may take in all, its paths'
/// tables of `tables` samples, a frame that keeps R27's placement with a
/// `Once` filler its `filled` steps of shaping it ([`filler_steps`],
/// nothing for any other): its budget ([`frame_budget`]) and the most it
/// may take past it ([`overshoot_steps`]). What the flow fuzzers hold an
/// input's frames to, at their cost a step under ASan (ruling R45.1).
pub(crate) fn frame_work_steps(
    text: &ShapedRun,
    ornament: Option<&ShapedRun>,
    sized: bool,
    tables: usize,
    filled: usize,
) -> usize {
    frame_budget(text.glyphs.len()).saturating_add(overshoot_steps(text, ornament, sized, tables, filled))
}

/// The glyph steps a look at `boxes` ink boxes for a touch counts.
fn weighing_steps(boxes: usize) -> usize {
    boxes.div_ceil(BOXES_A_STEP).max(1)
}

/// The glyph steps [`untouched`] may take over `boxes` inks of `classes`
/// classes of height ([`reachable_classes`]): a bisection of looks at them,
/// each with its lines cut again — as much work as weighing them — and
/// a touch check of them, at most [`check_steps`] while it looks at no
/// more than [`touch_looks`] pairs a box (rulings R48.2, R51.2). What a
/// frame's budget holds back for it (ruling R46.1).
///
/// (Until #308 each look's check was weighed as one more weighing of its
/// boxes, a check that never reaches its strips: the quatrain outward
/// round the 600 × 12 sharp rectangle, its 102 inks two lines and sides
/// apart across the outline, held 64 back and took 75, its checks
/// looking at 2.04 pairs a box.)
pub(crate) fn untouched_steps(boxes: usize, classes: usize) -> usize {
    let probes = (usize::BITS - boxes.leading_zeros()) as usize + 1;
    probes.saturating_mul(weighing_steps(boxes).saturating_add(check_steps(boxes, classes)))
}

/// The most glyphs a frame places, its text and its sides together
/// ([`MAX_PLACED_GLYPHS`], ruling R44.1).
fn glyph_cap() -> usize {
    #[cfg(test)]
    if let Some(cap) = CAP_OVERRIDE.with(Cell::get) {
        return cap;
    }
    MAX_PLACED_GLYPHS
}

/// How far apart the outward normals of two lines' end inks at a
/// junction must turn, as a cosine, for the two to be lines stacked
/// across a thin outline rather than lines meeting there (ruling R35.1):
/// 135°.
const STACKED: f32 = -std::f32::consts::FRAC_1_SQRT_2;

/// How far apart two inks must be not to touch, in points: past
/// [`INK_TOLERANCE`], what the pairwise rule sets inks apart to.
pub(crate) const TOUCH: f32 = INK_TOLERANCE;

/// The most times a frame's lines are cut and the clearance found
/// again: a cut line, stretched over its half at whole, has wider word
/// gaps and so wants more clearance, which a round more settles.
const CUT_ROUNDS: usize = 8;

/// The outline's two halves (ruling R33): each its path, the part of it
/// between its junctions, and its apex.
struct Halves {
    /// The outline walked from the middle of its left side, clockwise
    /// (the first half's) and counterclockwise (the second's), each with
    /// its level span ([`frame_halves`]): what R27 sizes and parts the
    /// frame's text on too, so a frame builds its paths once (#309).
    level: [(ArcPath, Range<f32>); 2],
    /// Each half's junctions along its path, top-left then bottom-right,
    /// the second past the first.
    junctions: [(f32, f32); 2],
    /// Each half's apex along its path, between its junctions: the
    /// outline's support point straight up for the first, straight down
    /// for the second — where R27 centers a line.
    apexes: [f32; 2],
    /// The outline's length.
    length: f32,
    /// How far from the origin the outline's rectangle reaches along
    /// either axis, its largest coordinate's magnitude: infinite where one
    /// is not a number. What bounds where its inks are placed
    /// ([`band_reach`], ruling B46.1).
    reach: f64,
}

impl Halves {
    /// The halves of `outline`, walked along `level` — its two paths as
    /// [`frame_halves`] builds them, with their level spans.
    ///
    /// Cost: O(stretches), and a binary search of an ellipse's tables.
    fn new(outline: &Outline, level: [(ArcPath, Range<f32>); 2]) -> Self {
        let paths = [&level[0].0, &level[1].0];
        let length = paths[0].length();
        let top_left = outline.support(Vec2::new(-1.0, -1.0));
        let bottom_right = outline.support(Vec2::new(1.0, 1.0));
        let tops = [
            outline.support(Vec2::new(0.0, -1.0)),
            outline.support(Vec2::new(0.0, 1.0)),
        ];
        let mut junctions = [(0.0, 0.0); 2];
        let mut apexes = [0.0; 2];
        for k in 0..2 {
            // A support that is not a number — an outline with a side
            // that is not one — is nowhere along the path, though the
            // point nearest it would be somewhere: its place is not a
            // number either, so the halves read as unmeasured.
            // A support is a point of the outline: found from the path's
            // own geometry, at no lookup (ruling R43).
            let along = |p: Vec2| {
                if p.is_finite() {
                    paths[k].locate(p).unwrap_or_else(|| paths[k].nearest(p))
                } else {
                    f32::NAN
                }
            };
            let start = along(top_left);
            let end = unwrap(along(bottom_right), start, length);
            junctions[k] = (start, end);
            apexes[k] = unwrap(along(tops[k]), start, length);
        }
        // Every point of the outline lies within its rectangle, from its
        // origin to the origin and its size: no coordinate further out
        // than the two's magnitudes together, taken in `f64`.
        let rect = outline.rect();
        let reach = [(rect.origin.x, rect.size.x), (rect.origin.y, rect.size.y)]
            .into_iter()
            .map(|(at, size)| f64::from(at).abs() + f64::from(size).abs())
            .map(|v| if v.is_finite() { v } else { f64::INFINITY })
            .fold(0.0, f64::max);
        Halves {
            level,
            junctions,
            apexes,
            length,
            reach,
        }
    }

    /// The halves of `outline`, its paths' tables sampled no coarser than
    /// `spacing`, their level spans with them ([`frame_halves`]): what the
    /// test seams lay on, the benches' among them.
    fn of(outline: &Outline, spacing: f32) -> Self {
        Halves::new(outline, frame_halves(outline, spacing))
    }

    /// How near the offset the frame is laid at must be to the one its
    /// inks want ([`OFFSET_TOLERANCE`]): no finer than a few floats of a
    /// place along its paths ([`resolved`]), nor than the spacing of the
    /// `f32`s its inks are set at, about [`reach`](Self::reach) from the
    /// origin (#362). Each ink is set within about that spacing of where it
    /// belongs, and how far it reaches toward the outline with it: far out
    /// an offset held finer is chased round after round, the inks it wants
    /// moving by more than it is held to, and a side's copies are left
    /// wanting more of it than the frame was last laid at, their arc
    /// emptied — "MANDALA" round an ellipse 150 × 45 at `10⁷`, whose
    /// copies want 4.86, 4.92, 4.74, 4.85 of offsets one after another,
    /// where `f32`s are 1 apart. Nearer the origin than `2¹⁷` they are
    /// nearer than a hundredth of a point, and the hundredth holds.
    fn offset_tolerance(&self) -> f32 {
        let reach = self.reach as f32;
        resolved(OFFSET_TOLERANCE, self.length).max(reach.next_up() - reach)
    }

    /// Half `k`'s path: the outline walked from the middle of its left
    /// side, clockwise for the first half and counterclockwise for the
    /// second.
    fn path(&self, k: usize) -> &ArcPath {
        &self.level[k].0
    }

    /// Where along half `k` the point nearest `p` lies, past its start.
    fn along(&self, k: usize, p: Vec2) -> f32 {
        unwrap(self.path(k).nearest(p), self.junctions[k].0, self.length)
    }
}

/// `s` moved by whole turns of `length` to lie at or past `from`.
fn unwrap(s: f32, from: f32, length: f32) -> f32 {
    if length > 0.0 {
        from + (s - from).rem_euclid(length)
    } else {
        s
    }
}

/// The share of a half that the first of two clearances, `a` and `b`
/// (neither negative, both finite), claims where together they pass it:
/// `a / (a + b)`, in `[0, 1]`. Taken over the larger of the two, so that
/// neither their sum nor its product with the half's length can overflow
/// (the 300 s flow_structured run's finding on #294: a line tracked over
/// an outline some 10²⁶ long, whose meeting point the product took to
/// infinity). No outline placement lays is long enough for that since
/// #363, nor for a clearance to be infinite, which once claimed the whole
/// half; the quotient is still taken so, as every frame has been laid
/// with it.
fn share(a: f32, b: f32) -> f32 {
    let larger = a.max(b);
    if larger > 0.0 {
        let (a, b) = (a / larger, b / larger);
        a / (a + b)
    } else {
        0.0
    }
}

/// The distance between two boxes, `(min, max)` each: 0 where they meet.
fn box_gap(a: (Vec2, Vec2), b: (Vec2, Vec2)) -> f32 {
    corner_distance((b.0 - a.1).max(a.0 - b.1).max(Vec2::ZERO))
}

/// How far apart two boxes, `(min, max)` each, are: their distance
/// ([`box_gap`]) where they are apart, and where they overlap how deep,
/// as a negative — the overlap along the axis it is least on, how far
/// one must move to clear the other — so that two inks drawn apart out
/// of an overlap measure how far they have still to go (ruling R43).
fn separation(a: (Vec2, Vec2), b: (Vec2, Vec2)) -> f32 {
    let apart = (b.0 - a.1).max(a.0 - b.1);
    if apart.x > 0.0 || apart.y > 0.0 {
        corner_distance(apart.max(Vec2::ZERO))
    } else {
        apart.x.max(apart.y)
    }
}

/// Which way the ends of a part `(sa, sb)` of `path` move as its
/// clearance grows ([`Line::retreats`]): its start on along the path
/// after it, its end back along the path before it — at a sharp corner
/// the tangent at the end itself is the next side's, and an end drawn
/// back from a corner moves along the side before it.
///
/// Cost: two path lookups.
fn retreats(path: &ArcPath, (sa, sb): (f32, f32)) -> [Vec2; 2] {
    [path.at(sa).1, -path.at(sb - resolved(INK_TOLERANCE, sb)).1]
}

/// The center of a box, `(min, max)`.
fn middle(b: (Vec2, Vec2)) -> Vec2 {
    Vec2::new(b.0.x.midpoint(b.1.x), b.0.y.midpoint(b.1.y))
}

/// `run` with every glyph's [`GlyphMetrics::ink`] measured but a space's,
/// as the rasterizer draws it ([`drawn_ink`], #333): what tracking a line,
/// and its side ornament, step by. A glyph with no outline that is drawn
/// all the same — a bitmap emoji — is inked as its box, its advance by
/// the line height, so a line keeps it and steps it like any other
/// letter; one that draws nothing — a glyph whose outline is empty,
/// a face that is not loaded — has no ink, and a line steps it by its
/// advance alone.
///
/// Each distinct glyph's outline is read once (#309): a glyph's ink is a
/// function of its face, its id, its size, its weight, its flags and its
/// offsets alone ([`glyph_outline_ink`]), so a glyph the text repeats —
/// most of a line's letters are — reads the ink its first read did, to
/// the bit.
///
/// Cost: one outline scale per distinct glyph that is not a space, one
/// rasterization per distinct glyph of those with no outline
/// ([`glyph_draws`]), and a search of the distinct glyphs read so far per
/// glyph.
pub(crate) fn inked(run: &ShapedRun, fs: &mut FontSystem) -> ShapedRun {
    #[cfg(test)]
    INKED_STEPS.with(|count| count.set(count.get() + inking_steps(run)));
    #[cfg(test)]
    INKINGS.with(|count| count.set(count.get() + 1));
    let mut out = run.clone();
    let mut cache = SwashCache::new();
    let laid: Vec<_> = run.layout_glyphs().cloned().collect();
    let (baseline, height) = (run.baseline(), run.line_height);
    let mut read: BTreeMap<InkKey, Option<(Vec2, Vec2)>> = BTreeMap::new();
    for (glyph, laid) in out.glyphs.iter_mut().zip(&laid) {
        if !glyph.blank {
            let outline = *read.entry(ink_key(laid)).or_insert_with(|| {
                #[cfg(test)]
                OUTLINE_READS.with(|count| count.set(count.get() + 1));
                glyph_outline_ink(fs, &mut cache, laid)
            });
            glyph.ink = drawn_ink(outline, glyph.advance, (baseline, height), || {
                glyph_draws(fs, &mut cache, laid)
            });
        }
    }
    out
}

/// What a laid-out glyph's ink is a function of ([`glyph_outline_ink`]):
/// its face, its glyph id, the bits of its size, its weight, its cache
/// flags' bits and the bits of its offsets.
type InkKey = (crate::font::FontId, u16, u32, u16, u32, u32, u32);

/// The [`InkKey`] of `glyph`.
fn ink_key(glyph: &crate::font::LayoutGlyph) -> InkKey {
    (
        glyph.font_id,
        glyph.glyph_id,
        glyph.font_size.to_bits(),
        glyph.font_weight.0,
        glyph.cache_key_flags.bits(),
        glyph.x_offset.to_bits(),
        glyph.y_offset.to_bits(),
    )
}

/// [`inked`], and each of `run`'s spans' band center below its baseline
/// (negative above it), a point of its size, by span ([`Band::centers`];
/// #308, ruling B15.1): halfway between the baseline and its x-height,
/// the ink of an `x` above the baseline in the face its glyphs are drawn
/// in — the face most of them are, the first of those, so a span's
/// letters drawn in a fallback face for a script its own lacks read the
/// span's own — measured from the outline, unhinted, so linear in the
/// size ([`face_char_ink`]), over that glyph's size. A span whose face
/// maps no `x`, or draws none, takes the middle of its first glyph's em
/// box instead, from its face's ascent to its descent; one the run holds
/// no glyph of takes not a number.
///
/// Cost: [`inked`]'s, one pass over the run's glyphs, which sorts them
/// by span (#424), and per span one character-map lookup and one outline
/// scale, in a face the run is already inked in: an [`INK_GLYPH_STEPS`]
/// a span ([`band_steps`]).
fn inked_with_bands(run: &ShapedRun, fs: &mut FontSystem) -> (ShapedRun, Vec<f32>) {
    let out = inked(run, fs);
    let mut cache = SwashCache::new();
    let laid: Vec<_> = run.layout_glyphs().cloned().collect();
    let mut spans: Vec<SpanGlyphs<'_>> = vec![SpanGlyphs::default(); text_spans(run)];
    for (glyph, laid) in run.glyphs.iter().zip(&laid) {
        #[cfg(test)]
        BAND_GLYPHS.with(|count| count.set(count.get() + 1));
        // A filler's glyphs are of no span.
        let Some(span) = spans.get_mut(glyph.span) else {
            continue;
        };
        span.first.get_or_insert(glyph);
        match span.faces.iter_mut().find(|(id, _, _)| *id == laid.font_id) {
            Some(face) => face.1 += 1,
            None => span.faces.push((laid.font_id, 1, laid)),
        }
    }
    let centers = spans
        .iter()
        .map(|SpanGlyphs { first, faces }| {
            // The face most of the span's glyphs are drawn in.
            let most = faces.iter().map(|f| f.1).max().unwrap_or(0);
            let measured = faces.iter().find(|f| f.1 == most).and_then(|&(_, _, glyph)| {
                let (min, _) = face_char_ink(fs, &mut cache, glyph, 'x')?;
                let per = -min.y / glyph.font_size;
                (per.is_finite() && per > 0.0).then_some(-0.5 * per)
            });
            let em = || {
                let glyph = (*first)?;
                let per = 0.5 * (glyph.descent - glyph.ascent) / glyph.size;
                per.is_finite().then_some(per)
            };
            measured.or_else(em).unwrap_or(f32::NAN)
        })
        .collect();
    (out, centers)
}

/// What [`inked_with_bands`] reads of one span's glyphs: its first in the
/// run's order, and each face they are drawn in, in the order met, with
/// how many of them and the first of those.
#[derive(Clone, Default)]
struct SpanGlyphs<'r> {
    first: Option<&'r GlyphMetrics>,
    faces: Vec<(crate::font::FontId, usize, &'r crate::font::LayoutGlyph)>,
}

/// How many spans of text `run` holds: one past the greatest span index
/// of its glyphs but a filler's.
fn text_spans(run: &ShapedRun) -> usize {
    run.glyphs
        .iter()
        .filter(|g| g.span != FILLER_SPAN)
        .map(|g| g.span.saturating_add(1))
        .max()
        .unwrap_or(0)
}

/// The glyph steps reading `run`'s spans' band centers counts past its
/// inking ([`inked_with_bands`], #308): an [`INK_GLYPH_STEPS`] a span, the
/// `x` each reads in a face the run is inked in.
pub(crate) fn band_steps(run: &ShapedRun) -> usize {
    INK_GLYPH_STEPS.saturating_mul(text_spans(run))
}

/// `run` with no glyph's ink: what placement returns, a run's ink being
/// an ornament's own ([`GlyphMetrics::ink`]).
fn uninked(mut run: ShapedRun) -> ShapedRun {
    for glyph in &mut run.glyphs {
        glyph.ink = None;
    }
    run
}

thread_local! {
    /// Test counter (#294): the lines [`track`] has laid on this thread,
    /// what a frame's work is counted in; not those of a pattern of
    /// letters that repeats, whose work is its ring's or line's.
    #[cfg(test)]
    pub(crate) static TRACKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test counter (#424): the glyphs read on this thread to find the
    /// faces of runs' spans ([`inked_with_bands`]).
    #[cfg(test)]
    pub(crate) static BAND_GLYPHS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test counter (#308, ruling B15.3): the lines a slide has tracked
    /// on this thread ([`Layout::slid`]).
    #[cfg(test)]
    pub(crate) static SLIDE_TRACKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test counter (#294, ruling R46.2): the glyph steps the weights
    /// give every shaping on this thread (`shape_run`, `reshape`),
    /// counted where it is shaped, not where a frame counts it.
    #[cfg(test)]
    pub(crate) static SHAPED_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test counter (#294, ruling R46.2): the glyph steps the weights
    /// give every inking on this thread ([`inked`]), counted there.
    #[cfg(test)]
    pub(crate) static INKED_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test counter (#294, ruling R46.2): the glyph steps every [`track`]
    /// on this thread is worth — its clusters and its call — counted
    /// there.
    #[cfg(test)]
    pub(crate) static TRACKED_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test counter (#294): the times a frame's text has been built at a
    /// size on this thread — shaped, inked and its lines prepared —
    /// whether or not its clearance was then grown.
    #[cfg(test)]
    pub(crate) static BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test seam (#294, ruling R44.2): a frame budget to lay with in
    /// place of [`frame_budget`]'s — R27's sizing pass included, which
    /// lays under the same budget — so a test can spend one.
    #[cfg(test)]
    pub(crate) static BUDGET_OVERRIDE: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    /// Test seam (#294, rulings R44.1, R44.2): the least budget a frame
    /// lays with in place of [`TRACK_BUDGET`], so a test can put a long
    /// text's pressure on a shorter one.
    #[cfg(test)]
    pub(crate) static FLOOR_OVERRIDE: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    /// Test seam (#294, ruling R44.1): the glyphs a frame may place in
    /// place of [`MAX_PLACED_GLYPHS`], so a test can reach the cap with a
    /// short text.
    #[cfg(test)]
    pub(crate) static CAP_OVERRIDE: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    /// Test seam (#308, ruling B15.1): the bits of an `f32`
    /// ([`f32::to_bits`]) that a frame's band curve is pinned at in place
    /// of the offset its inks want ([`Layout::clear_at`]), so a test can
    /// lay frames at different spans on the very same curve — each frame
    /// otherwise solves its own.
    #[cfg(test)]
    pub(crate) static OFFSET_OVERRIDE: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    /// Test seam (#308, review 5801763546): the most times the frame's
    /// lines are laid again at the offset its side copies want, in place
    /// of [`OFFSET_ROUNDS`] — none, so a test can leave copies wanting
    /// more of the curve than it is.
    #[cfg(test)]
    pub(crate) static RELAY_ROUNDS_OVERRIDE: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    /// Test counter (#308): the side arcs left empty because the frame's
    /// curve lies nearer the outline than their copies want.
    #[cfg(test)]
    pub(crate) static ARCS_OFF_THE_CURVE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test counter (#294, ruling R46.1): the times R27's fit has
    /// reshaped a frame's text on this thread (`lines::fit_reshape`).
    #[cfg(test)]
    pub(crate) static FIT_RESHAPES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test counter (#294, rulings R47.2, R50.4): the glyph steps frames
    /// on this thread have taken past their budget, less the share held
    /// back for [`untouched`] — where [`Work::spent_all`] reads it as
    /// spent: each take made once it was spent, and the part past it of a
    /// take that crosses it — but for [`untouched`]'s, which run within
    /// that share: all a frame does past its budget.
    #[cfg(test)]
    pub(crate) static PAST_BUDGET: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test counter (#387): the most glyph steps a frame charged on this
    /// thread for shaping its text with a `Once` filler, keeping R27's
    /// placement (`Work::filled`).
    #[cfg(test)]
    pub(crate) static MOST_FILLED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test counter (ruling B47.3): the glyphs of the text the last frame
    /// laid on this thread by halves was given, and the glyph steps it
    /// spent, its work in all, as `LAST_RING` keeps them for a `Repeat`
    /// ring. `None` before any.
    #[cfg(test)]
    pub(crate) static LAST_FRAME: std::cell::Cell<Option<(usize, usize)>> = const { std::cell::Cell::new(None) };
    /// Test counter (#294, ruling R46.1): the most glyph steps one
    /// [`untouched`] has taken on this thread, and its share
    /// ([`untouched_steps`]) for the inks it was given, of the classes of
    /// height its frame held back for.
    #[cfg(test)]
    pub(crate) static UNTOUCHED_TAKEN: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
    /// Test counter (ruling B46.2): of the frames' lines weighed for a
    /// touch on this thread ([`overlapping`]) — every box [`untouched`]
    /// could weigh, wherever the frame's offset was tried — the weighing
    /// whose boxes held the most classes of height past those held back
    /// for `untouched` ([`Work::hold_for`]): the classes of their boxes
    /// as placed, across whichever axis holds more, and those held back
    /// for. `(0, 0)` where none was weighed.
    #[cfg(test)]
    pub(crate) static LINE_CLASSES: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
    /// Test counter (ruling B46.3): the most an offset a frame's inks
    /// wanted on this thread — [`Layout::wants`], which the offset's
    /// solves read, and the side relay's — passed the bound every offset
    /// tried is held to ([`Layout::text_bound`]), `|wanted| − bound`: none
    /// past it where at most 0. Not a number where nothing was wanted.
    #[cfg(test)]
    pub(crate) static WANTS_PAST: std::cell::Cell<f64> = const { std::cell::Cell::new(f64::NAN) };
    /// Test counter (ruling B46.3): the builds of the last frame laid on
    /// this thread, as `untouched`'s share was held for them
    /// ([`ShareTrace`]).
    #[cfg(test)]
    pub(crate) static SHARE_CLASSES: std::cell::Cell<ShareTrace> = const {
        std::cell::Cell::new(ShareTrace {
            first: 0,
            most: 0,
            held: 0,
            refused: 0,
            fell: 0,
            kept_first: false,
            room_past: None,
        })
    };
    /// Test counter (#294, rulings R44.3, R46.1): the pairs of boxes
    /// [`touching`] has looked at on this thread, each a [`box_gap`]
    /// weighed or a pair it passed over.
    #[cfg(test)]
    pub(crate) static BOXES_WEIGHED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// One line laid with one tracking gap ([`track`]).
#[derive(Clone)]
struct Tracked {
    /// Its glyphs, in text order.
    glyphs: Vec<PlacedGlyph>,
    /// How far before its part's end its last ink's center falls, by arc
    /// length: positive with room left, negative past it.
    short: f32,
    /// Its first and last ink boxes.
    ends: Option<((Vec2, Vec2), (Vec2, Vec2))>,
    /// Where along its half its first and last inks are set: where their
    /// anchors lie on the band curve, over the point of the outline
    /// nearest each.
    centers: Option<(f32, f32)>,
    /// The outline's outward normal under its first and last inks'
    /// anchors ([`Set::normal`]).
    normals: Option<(Vec2, Vec2)>,
    /// Each inked cluster's ink box, in text order.
    boxes: Vec<InkBox>,
    /// How many of [`glyphs`](Self::glyphs) come before each box's: where
    /// the line is cut to keep only the inks before it.
    marks: Vec<usize>,
    /// How far each box's ink reaches from its anchor toward the outline
    /// and away from it, along the outline's normal there ([`Reach`]), in
    /// the order of [`boxes`](Self::boxes): what the frame's offset is
    /// solved from ([`Layout::wants`], #308).
    reaches: Vec<Reach>,
}

/// How far an ink set on the frame's band curve reaches along the
/// outward normal under its anchor (#308, ruling B15.1): toward the
/// outline and away from it.
///
/// **Outward**, `toward` is the least offset of the curve at which the
/// ink's box clears the outline ([`clears_at`], #400, ruling B52.1): the
/// box the gaps between inks are measured from, and the one a drawn
/// ring's inks are answered as
/// ([`Projector::ring_inks`](crate::projection::Projector::ring_inks)).
/// **Inward**, where a frame's ink band is centered on the outline, both
/// are the support of the ellipse its box bounds, from the anchor its
/// center lies straight above or below: which on a side is the box's.
///
/// (Until #400 `toward` was that support outward too. Where the normal
/// leans, a box's corner lies past the ellipse in it, so a letter riding
/// a corner of a sharp outline reached across it, into the node: an `H`
/// of a frame laid `Once` round a 90 × 90 square at 27 points by 1.5.)
#[derive(Copy, Clone, Debug, Default)]
struct Reach {
    toward: f32,
    away: f32,
}

impl Reach {
    /// The reach of an ink whose center is `rise` below its anchor
    /// (negative above it), its half size `half`, along `normal`: of a
    /// frame laid outward round an outline whose bends have the semi-axes
    /// `bends` ([`ArcPath::bend_axes`]), or, `None`, of one laid inward.
    ///
    /// Cost: O(1).
    fn of(rise: f32, half: Vec2, normal: Vec2, bends: Option<Vec2>) -> Reach {
        let support = (normal * half).length();
        let along = rise * normal.y;
        Reach {
            toward: bends.map_or(support - along, |axes| clears_at(rise, half, normal, axes)),
            away: support + along,
        }
    }
}

/// The least offset off a convex outline at which a box of half size
/// `half` clears it, the box's center `rise` below (negative above) an
/// anchor that far along the outward `normal` from the outline's point
/// under it (#400): where that point lies on a bend, which is an ellipse's
/// arc of semi-axes `axes` ([`ArcPath::bend_axes`]) — a rounded corner's a
/// circle's, a sharp one's of no size — running on into the outline's
/// sides past its ends. Where the normal is level or plumb, on a side or
/// at an ellipse's tip, it is the box's own half size, less its rise.
///
/// What a frame's band curve is offset by ([`Reach`]) and a `repeat`
/// ring is pushed out by (`clear::short_of`): the one measure of an ink
/// off its outline.
///
/// Taken from the bend's center, in the quarter the normal points into,
/// the box's nearest corner leaves the outline where it leaves the bend,
/// `|corner / axes| = 1`, or before that where the box has passed the bend
/// altogether, above it or beside it: with a sharp corner always the
/// latter. In `f64`, and with the terms in the bend's own size canceled
/// out by hand, so that a bend however large answers as a small one does.
///
/// Cost: O(1).
pub(super) fn clears_at(rise: f32, half: Vec2, normal: Vec2, axes: Vec2) -> f32 {
    let own = (normal * half).length() - rise * normal.y;
    if normal.x == 0.0 || normal.y == 0.0 {
        return own;
    }
    let (nx, ny) = (f64::from(normal.x).abs(), f64::from(normal.y).abs());
    let (a, b) = (f64::from(axes.x), f64::from(axes.y));
    // The box's nearest corner from its anchor, outward positive.
    let (vx, vy) = (
        -f64::from(half.x),
        f64::from(rise) * f64::from(normal.y.signum()) - f64::from(half.y),
    );
    // The bend's point under the anchor, `(a² nx, b² ny) / m`, and how far
    // the bend reaches past it along each axis.
    let m = (a * nx).hypot(b * ny);
    let ((px, py), (past_x, past_y)) = if m > 0.0 {
        (
            (a * a * nx / m, b * b * ny / m),
            (
                a * (b * ny).powi(2) / (m * (m + a * nx)),
                b * (a * nx).powi(2) / (m * (m + b * ny)),
            ),
        )
    } else {
        ((0.0, 0.0), (0.0, 0.0))
    };
    // The offset at which the box is past the bend along each axis, and
    // whether it has then not passed the bend's center along the other.
    let (beside, above) = ((past_x - vx) / nx, (past_y - vy) / ny);
    let clears_beside = py + vy + ny * beside <= 0.0;
    let clears_above = px + vx + nx * above <= 0.0;
    let at = match (clears_beside, clears_above) {
        (true, false) => beside,
        (false, true) => above,
        (false, false) if a > 0.0 && b > 0.0 => {
            let (ia, ib) = (1.0 / (a * a), 1.0 / (b * b));
            let square = m * (nx * nx * ia + ny * ny * ib);
            let linear = 1.0 + m * (vx * nx * ia + vy * ny * ib);
            let none = 2.0 * (vx * nx + vy * ny) + m * (vx * vx * ia + vy * vy * ib);
            -none / (linear + (linear * linear - square * none).max(0.0).sqrt())
        }
        _ => beside.min(above),
    };
    let at = at as f32;
    // Not a number: the support of the ellipse the box bounds.
    if at.is_finite() {
        at
    } else {
        own
    }
}

/// An ink as a frame line's pairwise rule sets it ([`pair`]).
#[derive(Copy, Clone, Debug)]
struct Set {
    /// Its center on the canvas, and its half size.
    at: Vec2,
    half: Vec2,
    /// Where its anchor lies on the frame's band curve (#308): the curve's
    /// point at [`center`](Self::center), where the curve's form on from it
    /// is taken ([`Form`], #309).
    on: Vec2,
    /// How the curve bends on from there, where its stretch has one form
    /// ([`Bend`]): what [`Form::of`] reads, and only it ([`Bending`]).
    bend: Bending,
    /// Where along the path it is set.
    center: f32,
    /// The way it moves there as its center moves on: the way its
    /// anchor moves along the frame's band curve
    /// ([`ArcPath::offset_at`]).
    moves: Vec2,
    /// The outline's outward normal its anchor is offset along
    /// ([`OffsetPoint::normal`](crate::flow::path::OffsetPoint::normal)):
    /// at a sharp corner, the way from the corner to it.
    normal: Vec2,
}

/// How the band curve bends on from a set ink (#309): as the form that
/// set it says ([`model_set`]), or, set from the path, where on the path
/// it lies, for the path to tell only where the model reads it
/// ([`ArcPath::bend_of`]) — a lay that takes no form does none of a
/// bend's work.
#[derive(Copy, Clone, Debug)]
enum Bending {
    Formed(Option<Bend>),
    Read(OffsetIn),
}

impl Bending {
    /// The bend ([`Bend`]) of `path`'s band curve at `offset` this tells.
    ///
    /// Cost: none, formed; [`ArcPath::bend_of`]'s, read.
    fn of(self, path: &ArcPath, offset: f32) -> Option<Bend> {
        match self {
            Bending::Formed(bend) => bend,
            Bending::Read(at) => path.bend_of(at, offset),
        }
    }
}

/// The most inks [`pair`] tries for one letter, each an
/// [`InkLay::set_at`] — a path lookup — so that no glyph step of a
/// frame's line takes more than 64 (ruling R43): shared between its
/// neighbor and the inks before it ([`EARLIER`]).
const PAIR_ROUNDS: usize = 21;

/// How much nearer than owed [`pair`] may set a letter, in points: a
/// quarter of [`INK_TOLERANCE`], which it may set it further — so that
/// a gap measured afresh from the inks as placed, with the float error
/// of their positions, is not read as nearer than the line's by a
/// tolerance.
pub(crate) const NEARER: f32 = 0.25 * INK_TOLERANCE;

/// How many inks before a letter's neighbor it is held clear of too
/// ([`track`]): round a sharp corner inward a letter set at the corner
/// lets the next wrap back toward the one before it.
const EARLIER: usize = 3;

/// The least and most a letter's step along the path is taken as the
/// last letter's share of the straight path's answer ([`track`]'s warm
/// start): the bend of the path and the ink's push off it change that
/// share from one letter to the next only a little.
const PAIR_RATIO: (f32, f32) = (0.5, 2.0);

/// The rounds of bisection [`along`] closes its model in: a bracket of
/// some points to some millionths of one, all arithmetic.
const ALONG_ROUNDS: usize = 24;

/// The most times [`along`] doubles its bracket: past `2^24` times a
/// glyph's reach no step is modeled.
const ALONG_DOUBLINGS: usize = 24;

/// `clusters` laid along `walk`'s path over the part `[sa, sb]` with
/// tracking `g`: the first ink centered at `sa`; every letter after it
/// set by the pairwise rule (ruling R31, [`pair`]) `g` from the letter
/// before, a zero gap included; a space owing its advance and `g` more.
/// A space draws nothing and is placed past the last ink's box, where
/// the box rule would start its step. [`Tracked::short`] is how far
/// before `sb` the last ink's center falls, by arc length: it shrinks as
/// `g` grows, a zero gap included, so the end condition can be solved.
///
/// Each letter's first center tried is warm-started from the one before
/// (ruling R43): the straight path's answer along the way the last ink
/// moves, scaled by the share of it the last letter's step took.
///
/// Every ink is set by its anchor on the frame's band curve, `band`
/// (#308, ruling B15.1, [`InkLay::set_at`]).
///
/// **Words of the other direction** than their text's (#430), nested in a
/// run listed as it is read ([`leftward`]), keep their own order where the
/// path is level, and read downward with the rest where it is steep
/// ([`InkLay::nested`]).
///
/// Cost: O(clusters): a letter one [`InkLay::set_at`] where the warm
/// start holds, a few where the path bends, [`PAIR_ROUNDS`] at most; a
/// space one path lookup; each of a word of the other direction twice at
/// most ([`track_lays`]).
fn track(
    walk: &PathWalk<'_>,
    glyphs: &[GlyphMetrics],
    clusters: &[Cluster],
    (sa, sb): (f32, f32),
    g: f32,
    band: Band,
) -> Tracked {
    #[cfg(test)]
    if band.stacked == 0.0 {
        TRACKS.with(|count| count.set(count.get() + 1));
    }
    #[cfg(test)]
    TRACKED_STEPS.with(|count| count.set(count.get() + track_lays(clusters) + TRACK_CALL_STEPS));
    let mut lay = InkLay::new(walk, glyphs, sa, 0.5 * g, band);
    let mut rest = clusters;
    while let Some(next) = rest.first() {
        // Words of the other direction are laid together, each way round
        // as they stand.
        let nested = rest.iter().take_while(|cluster| cluster.turn > 0).count();
        let (laid, after) = rest.split_at(nested.max(1));
        if nested > 0 {
            lay.nested(laid, g);
        } else {
            lay.line_cluster(next, g);
        }
        rest = after;
    }
    let (short, ends, centers, normals) = match (lay.first, lay.last) {
        (Some(a), Some(b)) => (
            sb - b.center,
            Some(((a.at - a.half, a.at + a.half), (b.at - b.half, b.at + b.half))),
            Some((a.center, b.center)),
            Some((a.normal, b.normal)),
        ),
        _ => (sb - sa, None, None, None),
    };
    Tracked {
        glyphs: lay.out,
        short,
        ends,
        centers,
        normals,
        boxes: lay.boxes,
        marks: lay.marks,
        reaches: lay.reaches,
    }
}

/// The most clusters a [`track`] of `clusters` lays, what it is charged a
/// step each for: each once, and one nested in text of the other direction
/// once more, where its words are turned about ([`InkLay::nested`]). As
/// many as there are in a text of one direction.
pub(crate) fn track_lays(clusters: &[Cluster]) -> usize {
    clusters.len() + clusters.iter().filter(|cluster| cluster.turn > 0).count()
}

/// A run of clusters being laid along a path by the pairwise rule, a
/// frame's line ([`track`]) or a side ornament's copies
/// ([`SideArc::lay`]): what is placed, and what the next letter is set
/// from.
struct InkLay<'w> {
    walk: &'w PathWalk<'w>,
    glyphs: &'w [GlyphMetrics],
    out: Vec<PlacedGlyph>,
    /// Each ink's box, in order, and how many glyphs come before it.
    boxes: Vec<InkBox>,
    marks: Vec<usize>,
    first: Option<Set>,
    last: Option<Set>,
    /// The inks before the last, nearest first.
    earlier: [Option<Set>; EARLIER],
    /// How far the next ink is owed from the last.
    owed: f32,
    /// Where a space is placed: past the last ink's box.
    s: f32,
    /// The share of the straight path's answer the last letter's step
    /// took ([`track`]'s warm start).
    ratio: f32,
    /// The frame's band curve, where every ink's anchor lies (#308).
    band: Band,
    /// Each ink's reach from its anchor, in the order of
    /// [`boxes`](Self::boxes).
    reaches: Vec<Reach>,
    /// The semi-axes of the outline's bends its inks clear, for a frame
    /// laid outward ([`bends_cleared`], #400).
    bends: Option<Vec2>,
    /// Whether it is a model lay (#309, ruling B16.2d): each letter set
    /// where the band curve's form puts it ([`model_set`]), no path
    /// lookup, but where the form ends or the letter would stand too near
    /// an ink before its neighbor, where the rule sets it from the path;
    /// and a space placed nowhere. What a side arc's gap is solved on
    /// before a lay is read from the path at it ([`SideArc::solve`]).
    modeled: bool,
    /// The letters a model lay has set from the band curve's form, and
    /// those it set from the path; and whether it stopped, the forms not
    /// reading the copies ([`MODEL_MISSES`]).
    formed: (usize, usize),
    abandoned: bool,
    /// Whether it lays a side ornament's copies, not a line: which work
    /// counter its steps are counted in ([`note_step`]).
    #[cfg(test)]
    side: bool,
}

/// A frame's band curve (#308, ruling B15.1): the outline's offset curve
/// at `offset` along its outward normal — one for the whole frame, its
/// two lines and its side ornaments — and where on each glyph its anchor
/// lies, the point of it set on that curve.
///
/// **The anchor.** A glyph's anchor is its ink's center along the line
/// and, across it, its run's band center: halfway between the baseline
/// and the x-height of its span's font, at its size — a property of the
/// font and the size, not of the glyph, so every glyph of a span shares
/// it, and a line of one span sits on one baseline, its ascenders and
/// descenders hanging freely off it ([`inked_with_bands`]). The x-height
/// body that carries the reading lies on the curve in both halves, so
/// the ring of text is one uniform offset of the node's shape. A side
/// ornament's glyph, which has no x-height to read by, is anchored at its
/// own ink's center.
#[derive(Clone)]
struct Band {
    /// The curve's offset off the outline, along its outward normal.
    offset: f32,
    /// Each span's band center below its baseline (negative above it),
    /// a point of its size, by span ([`GlyphMetrics::span`]).
    centers: Rc<[f32]>,
    /// The least two inks one straight above the other are set apart, in
    /// points: nothing for a frame of text, set for a pattern of letters
    /// that repeats ([`Band::air`]).
    stacked: f32,
}

impl Band {
    /// How much further than the gap `g` the next ink is set where the
    /// line moves along `moves` ([`stacked_air`]).
    fn air(&self, moves: Vec2, g: f32) -> f32 {
        stacked_air(self.stacked, moves, g)
    }

    /// How far below its baseline (negative above it) the anchor of a
    /// cluster whose first glyph is `glyph` and whose ink is `ink` lies:
    /// its span's band center at its size; a side ornament's ink center;
    /// for a span with no band center measured, the middle of its face's
    /// em box, from its ascent to its descent.
    fn anchor(&self, glyph: &GlyphMetrics, ink: Ink) -> f32 {
        if glyph.span == FILLER_SPAN {
            return 0.5 * (ink.min.y + ink.max.y);
        }
        match self.centers.get(glyph.span) {
            Some(&center) if center.is_finite() => center * glyph.size,
            _ => 0.5 * (glyph.descent - glyph.ascent),
        }
    }
}

impl<'w> InkLay<'w> {
    /// A lay along `walk` whose first ink is centered at `s`, unless one
    /// is set before it ([`after`](Self::after)), and owed `owed` from
    /// whatever comes before it, its inks anchored on `band`.
    fn new(walk: &'w PathWalk<'w>, glyphs: &'w [GlyphMetrics], s: f32, owed: f32, band: Band) -> Self {
        InkLay {
            walk,
            glyphs,
            out: Vec::new(),
            boxes: Vec::new(),
            marks: Vec::new(),
            first: None,
            last: None,
            earlier: [None; EARLIER],
            owed,
            s,
            ratio: 1.0,
            band,
            reaches: Vec::new(),
            bends: bends_cleared(walk),
            modeled: false,
            formed: (0, 0),
            abandoned: false,
            #[cfg(test)]
            side: false,
        }
    }

    /// Lay `cluster` of a line ([`track`]).
    fn line_cluster(&mut self, cluster: &Cluster, g: f32) {
        #[cfg(test)]
        let before = self.walk.path.reads();
        self.cluster(cluster, g);
        #[cfg(test)]
        {
            let took = self.walk.path.reads() - before;
            MOST_TRACK_CLUSTER_READS.with(|most| most.set(most.get().max(took)));
        }
    }

    /// Lay `clusters`, all nested in text of the other direction and
    /// listed as they are read, at the gap `g`: each word, whole, downward
    /// where it stands steep, and where it stands level the way it is
    /// written, level words side by side in one order together, as in a
    /// line of text ([`leftward::reordered`]).
    ///
    /// **How a word stands is read from its letters as laid.** The
    /// clusters are laid as they are read; a word whose first and last
    /// letter lie further apart across than down is level. If any is, the
    /// clusters are laid once more, in the order that turns them about,
    /// and stay so: a word turned about fills the length it filled
    /// before, but for a letter's width where its ends differ. A level
    /// word with a letter on the steep past a corner is turned about by
    /// itself, so that no level neighbor's letters change places with
    /// those that go round.
    ///
    /// Cost: O(clusters), each laid twice at most ([`track_lays`]).
    fn nested(&mut self, clusters: &[Cluster], g: f32) {
        let level = |way: Vec2| way.x.abs() > way.y.abs();
        let lengths = [
            self.out.len(),
            self.boxes.len(),
            self.marks.len(),
            self.reaches.len(),
        ];
        let from = (self.first, self.last, self.earlier, self.owed, self.s, self.ratio);
        // How deep each is nested for the order, not at all where steep;
        // and whether it is a space.
        let mut turns: Vec<(u8, bool)> = Vec::with_capacity(clusters.len());
        // The spaces since the last word, and whether the word before
        // them, if any, is level from end to end.
        let mut spaces = 0..0;
        let mut joins = true;
        while let Some(cluster) = clusters.get(turns.len()) {
            if cluster.blank {
                self.line_cluster(cluster, g);
                turns.push((cluster.turn, true));
                spaces.end = turns.len();
                continue;
            }
            // The word's first letter and its last, and whether every one
            // stands level.
            let mut ends: Option<(Set, Set)> = None;
            let mut whole = true;
            let word = turns.len();
            for cluster in clusters[word..].iter().take_while(|cluster| !cluster.blank) {
                let inks = self.boxes.len();
                self.line_cluster(cluster, g);
                if let Some(set) = self.last.filter(|_| self.boxes.len() > inks) {
                    ends = Some((ends.map_or(set, |(first, _)| first), set));
                    whole &= level(set.moves);
                }
                turns.push((cluster.turn, false));
            }
            // A word of one letter, or of none, has nothing to turn about
            // but its place among its neighbors.
            let stands = ends.is_none_or(|(a, b)| {
                if a.center == b.center {
                    whole
                } else {
                    level(b.on - a.on)
                }
            });
            if !stands {
                turns[word..].iter_mut().for_each(|(turn, _)| *turn = 0);
            }
            // The spaces between two words go with them only where both
            // are laid in one order.
            whole &= stands;
            if !(joins && whole) {
                turns[spaces].iter_mut().for_each(|(turn, _)| *turn = 0);
            }
            joins = whole;
            spaces = turns.len()..turns.len();
        }
        if !joins {
            turns[spaces].iter_mut().for_each(|(turn, _)| *turn = 0);
        }
        let Some(order) = leftward::reordered(&turns) else {
            return;
        };
        self.out.truncate(lengths[0]);
        self.boxes.truncate(lengths[1]);
        self.marks.truncate(lengths[2]);
        self.reaches.truncate(lengths[3]);
        (self.first, self.last, self.earlier, self.owed, self.s, self.ratio) = from;
        for at in order {
            self.line_cluster(&clusters[at], g);
        }
    }

    /// Where an ink of half size `half`, its center `rise` below its
    /// anchor (negative above it), is set at `c` along the path (#308,
    /// ruling B15.1): its anchor — straight below or above its center —
    /// on the frame's band curve ([`Band`], [`ArcPath::offset_at`]). So
    /// every ink of a span sits on one baseline, whatever its ink; and
    /// the way it moves is the curve's.
    ///
    /// Cost: one path lookup.
    fn set_at(&self, c: f32, half: Vec2, rise: f32) -> Set {
        let (on, at) = self.walk.path.offset_in(c, self.band.offset);
        Set {
            at: on.point + Vec2::new(0.0, rise),
            half,
            on: on.point,
            bend: Bending::Read(at),
            center: c,
            moves: on.moves,
            normal: on.normal,
        }
    }

    /// The lay set on from the ink `before`, as though it were the last
    /// laid — a text ink a side ornament's copies start past — which is
    /// neither placed nor among [`boxes`](Self::boxes).
    fn after(mut self, before: Set) -> Self {
        self.s = before.center + extent(before.moves, before.half.x * 2.0, before.half.y * 2.0) * 0.5;
        self.last = Some(before);
        self
    }

    /// Lay `cluster` at gap `g`: a space owing its advance and `g` more,
    /// and a glyph that draws nothing, which has no ink (#333), its
    /// advance alone, each placed where the box rule would start its step;
    /// a letter set by
    /// the pairwise rule ([`pair`]) as far from the last ink as owed —
    /// and at least `g` from the few before it ([`EARLIER`]) — or, the
    /// first, at the lay's start. Every letter after owes `g`.
    ///
    /// Cost: a space one path lookup; a letter one [`set_at`](Self::set_at)
    /// where the warm start holds, [`PAIR_ROUNDS`] at most.
    fn cluster(&mut self, cluster: &Cluster, g: f32) {
        #[cfg(test)]
        let before = crate::flow::path::PATH_LOOKUPS.with(Cell::get);
        let walk = self.walk;
        if self.abandoned {
            return;
        }
        // A space, and a glyph that draws nothing (#333): it has no ink to
        // keep apart, and owes its advance — a space `g` more, as the line
        // tracks its words apart; a glyph that draws nothing its advance
        // alone: it is no letter to track, and a run of them that draws
        // nothing opens no gap.
        let inkless = !inks(cluster);
        let owes = cluster.advance + if cluster.blank { g } else { 0.0 };
        if inkless && self.modeled {
            // A model lay places nothing: a space only owes its room.
            self.owed += owes;
            self.s += cluster.advance;
            return;
        }
        if inkless {
            // Anchored on the band curve too, though it draws nothing.
            let at = walk.path.offset_at(self.s, self.band.offset).point;
            let none = Ink {
                min: Vec2::ZERO,
                max: Vec2::ZERO,
            };
            for index in cluster.glyphs.clone() {
                let anchor = self.band.anchor(&self.glyphs[index], none);
                self.out.push(PlacedGlyph {
                    glyph: index as u32,
                    pos: at - Vec2::new(0.5 * cluster.advance, walk.baseline + anchor),
                });
            }
            self.owed += owes;
            self.s += cluster.advance;
            #[cfg(test)]
            note_step(before, self.side);
            return;
        }
        let Body::Inked { advance, ink } = walk.body_of(cluster) else {
            return;
        };
        let size = ink.max - ink.min;
        let half = size * 0.5;
        // Its ink's center below its anchor (#308).
        let rise = 0.5 * (ink.min.y + ink.max.y) - self.band.anchor(&self.glyphs[cluster.glyphs.start], ink);
        let owed = match self.last {
            Some(before) => (self.owed + self.band.air(before.moves, g)).max(0.0),
            None => 0.0,
        };
        // A model lay's letter, where its form sets it.
        let modeled = match (self.modeled, self.last) {
            (true, Some(before)) => {
                // The forms do not read these copies — their canvas too
                // coarse for any, or more of them read from the path than
                // a few ends of forms round corners take: the lay stops
                // rather than read them from the path.
                if resolution_at(&before, before.half + half, owed).is_none() {
                    self.abandoned = true;
                    return;
                }
                let set = self.model_letter(&before, (half, rise), owed, g);
                if set.is_some() {
                    self.formed.0 += 1;
                } else {
                    self.formed.1 += 1;
                    if self.formed.1 > self.formed.0 + MODEL_MISSES {
                        self.abandoned = true;
                        return;
                    }
                }
                set
            }
            _ => None,
        };
        let set = match (self.last, modeled) {
            (_, Some(set)) => {
                #[cfg(test)]
                MODEL_LETTERS.with(|count| count.set(count.get() + 1));
                set
            }
            (Some(before), None) => {
                let straight = along(Vec2::ZERO, before.moves, before.half + half, owed);
                // The first center tried: its root on the band curve's
                // form at the last ink, aimed at what is owed ([`osculating`];
                // #309, rulings B16.1b, B16.2c); else the straight path's
                // answer, scaled by the share of it the last letter's step
                // took.
                let model = osculating(
                    walk.path,
                    &before,
                    self.earlier[0].as_ref(),
                    (half, rise),
                    owed,
                    self.band.offset,
                );
                let guess = match model {
                    Some(at) => at,
                    None if straight.is_finite() => before.center + straight * self.ratio,
                    None => f32::NAN,
                };
                let mut rounds = PAIR_ROUNDS;
                let mut set = pair(self, before, (half, rise), guess, owed, &mut rounds);
                #[cfg(test)]
                if model.is_some() {
                    let gap = ((set.at - before.at).abs() - (before.half + half))
                        .max(Vec2::ZERO)
                        .length();
                    let miss = gap - owed;
                    if (-NEARER..=INK_TOLERANCE).contains(&miss) {
                        MODEL_GAPS.with(|count| {
                            let (n, sum, squares) = count.get();
                            let miss = f64::from(miss);
                            count.set((n + 1, sum + miss, squares + miss * miss));
                        });
                    }
                }
                #[cfg(test)]
                OSCULATED.with(|count| {
                    let (offered, first, misses) = count.get();
                    count.set(match model {
                        Some(_) if rounds + 1 == PAIR_ROUNDS => (offered + 1, first + 1, misses),
                        Some(_) => (offered + 1, first, misses),
                        None => (offered, first, misses + 1),
                    });
                });
                // Clear of the inks before its neighbor too, by its gap —
                // and past touching, at no gap — moved on to the nearest
                // center the rule finds that far from the one it is too
                // near: a letter is never nearer than its gap to any
                // letter but its neighbors (rulings R34, R38.1). Near is
                // what `pair` would move: short of its acceptance, so a
                // round never solves for the center it already has.
                let clear = g.max(2.0 * TOUCH);
                for _ in 0..EARLIER {
                    let near = |e: &Set| {
                        corner_distance(((set.at - e.at).abs() - (set.half + e.half)).max(Vec2::ZERO))
                            < clear - NEARER
                    };
                    let Some(e) = self.earlier.iter().flatten().find(|e| near(e)).copied() else {
                        break;
                    };
                    // `pair`'s first try is the center the letter has,
                    // which is too near: a round with one try left would
                    // only set it there again (ruling R44.7) — as round a
                    // sharp corner inward on the band curve, where the
                    // neighbor's own pairing takes all but one (#308).
                    if rounds < 2 {
                        break;
                    }
                    #[cfg(test)]
                    let was = set.center;
                    set = pair(self, e, (half, rise), set.center, clear, &mut rounds);
                    #[cfg(test)]
                    EARLIER_ROUNDS.with(|count| {
                        let (moved, idle) = count.get();
                        count.set(if set.center == was {
                            (moved, idle + 1)
                        } else {
                            (moved + 1, idle)
                        });
                    });
                }
                let taken = (set.center - before.center) / straight;
                self.ratio = if taken.is_finite() {
                    taken.clamp(PAIR_RATIO.0, PAIR_RATIO.1)
                } else {
                    1.0
                };
                set
            }
            // The first ink centered at the lay's start.
            (None, _) => self.set_at(self.s, half, rise),
        };
        let corner = set.at - (ink.min + ink.max) * 0.5 - Vec2::new(0.0, walk.baseline);
        self.marks.push(self.out.len());
        for index in cluster.glyphs.clone() {
            self.out.push(PlacedGlyph {
                glyph: index as u32,
                pos: corner + Vec2::new(self.glyphs[index].x - cluster.left, 0.0),
            });
        }
        self.first.get_or_insert(set);
        self.boxes.push((set.at - half, set.at + half));
        self.reaches.push(Reach::of(rise, half, set.normal, self.bends));
        self.earlier.rotate_right(1);
        self.earlier[0] = self.last;
        self.s = set.center + 0.5 * extent(set.moves, size.x, size.y) + (advance - ink.max.x);
        self.last = Some(set);
        self.owed = g;
        // A letter a model lay set from its form took no step of the path:
        // one it read from the path did, and is counted as one.
        #[cfg(test)]
        if crate::flow::path::PATH_LOOKUPS.with(Cell::get) > before || !self.modeled {
            note_step(before, self.side);
        }
    }

    /// The letter of half size `half`, its center `rise` below its anchor,
    /// a model lay sets `owed` after `before` ([`modeled`](Self::modeled)): where
    /// the band curve's form puts it ([`model_set`]), if that is clear of
    /// the inks before its neighbor by `g` — and past touching — as the
    /// rule holds it; else `None`, and the rule sets it from the path.
    ///
    /// Cost: [`model_set`]'s, no path lookup.
    fn model_letter(&self, before: &Set, letter: (Vec2, f32), owed: f32, g: f32) -> Option<Set> {
        let set = model_set(
            self.walk.path,
            before,
            self.earlier[0].as_ref(),
            letter,
            owed,
            self.band.offset,
        )?;
        let clear = g.max(2.0 * TOUCH);
        let near = |e: &Set| {
            corner_distance(((set.at - e.at).abs() - (set.half + e.half)).max(Vec2::ZERO)) < clear - NEARER
        };
        (!self.earlier.iter().flatten().any(near)).then_some(set)
    }
}

thread_local! {
    /// Test counter (#294, ruling R43): the most path lookups one glyph
    /// step of [`track`] has taken on this thread.
    #[cfg(test)]
    pub(crate) static MOST_STEP_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test counter (#294, ruling R43): the glyph steps [`track`] has
    /// taken on this thread, and the path lookups they took, what
    /// [`MOST_STEP_LOOKUPS`] is the most of.
    #[cfg(test)]
    pub(crate) static STEP_LOOKUPS: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
    /// Test counter (#294, ruling R44.7): the rounds a letter has been
    /// moved clear of an ink before its neighbor ([`EARLIER`]) on this
    /// thread, and of them the rounds that left it where it was.
    #[cfg(test)]
    pub(crate) static EARLIER_ROUNDS: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
    /// Test counter (#309): of [`STEP_LOOKUPS`], the glyph steps a side
    /// ornament's lays took on this thread and the path lookups they took.
    #[cfg(test)]
    pub(crate) static SIDE_STEP_LOOKUPS: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
    /// Test counter (#313): the path reads a side ornament's lays have
    /// counted against their frames on this thread ([`Work::read`]).
    #[cfg(test)]
    pub(crate) static SIDE_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test counters (#313, review 5902086644): the most path lookups one
    /// glyph step of a side ornament's lays, and of a [`track`], has
    /// taken on this thread — of [`MOST_STEP_LOOKUPS`], each its own: what
    /// the most reads one cluster of each counts is held to from below,
    /// by a counter that counts apart from it.
    #[cfg(test)]
    pub(crate) static MOST_SIDE_STEP_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    #[cfg(test)]
    pub(crate) static MOST_TRACK_STEP_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test counter (#313, ruling B18.1 §2): the most glyph steps one
    /// [`track`] has counted on this thread, its path's reads included,
    /// less the most [`track_steps`] says a track of its clusters may
    /// count, what a frame's overshoot holds for each of its lines' lays
    /// ([`overshoot_steps`]): never above none. `None` before any track.
    #[cfg(test)]
    pub(crate) static TRACK_EDGE: std::cell::Cell<Option<i64>> = const { std::cell::Cell::new(None) };
    /// Test counter (#313, ruling B18.1 §2): the glyph steps frames'
    /// tracking's path reads have counted against them on this thread
    /// ([`Work::track_read`]).
    #[cfg(test)]
    pub(crate) static TRACK_READ_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test counter (#313, ruling B18.1 §2): the path reads past one a
    /// cluster frames' tracking has counted against them on this thread
    /// ([`Work::track_read`]).
    #[cfg(test)]
    pub(crate) static TRACK_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test counter (#313, ruling B18.1 §2): the most path reads one
    /// cluster of a [`track`] has taken on this thread, what
    /// [`TRACK_CLUSTER_READS`] bounds.
    #[cfg(test)]
    pub(crate) static MOST_TRACK_CLUSTER_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test counter (#313): the glyph steps a side ornament's lays have
    /// counted against their frames on this thread — a step a cluster, or
    /// a model lay's share, and their path reads ([`Work::read`]).
    #[cfg(test)]
    pub(crate) static SIDE_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test counter (#313): the nearest a lay of a side ornament's copies
    /// has left its frame to what its budget holds for the touch check of
    /// them, on this thread ([`SideOrnament::laid`]): how far past it, in
    /// glyph steps, below none where short of it — never past, since each
    /// lay is held back for before it is laid. `None` before any lay.
    #[cfg(test)]
    pub(crate) static SIDE_EDGE: std::cell::Cell<Option<i64>> = const { std::cell::Cell::new(None) };
    /// Test counter (#313): the most path reads one cluster of a side
    /// ornament's lay has taken on this thread, what
    /// [`SIDE_CLUSTER_READS`] bounds.
    #[cfg(test)]
    pub(crate) static MOST_SIDE_CLUSTER_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test counter (#313, ruling B18.1 §3): each model lay of a side's
    /// copies on this thread, as the clusters it laid and the glyph steps
    /// they counted, past its reads ([`SideOrnament::modeled`]).
    #[cfg(test)]
    pub(crate) static MODEL_LAYS: std::cell::RefCell<Vec<(usize, usize)>> = const { std::cell::RefCell::new(Vec::new()) };
    /// Test counter (#309): the runs a frame's placement has shaped or
    /// reshaped on this thread — R27's fit, a build at a size, a side
    /// ornament's runs.
    #[cfg(test)]
    pub(crate) static RESHAPES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test counter (#309, ruling B16.1b): the letters whose first center
    /// tried was their root on the band curve's form ([`osculating`]), of
    /// them those that center held, and the letters that had no form.
    #[cfg(test)]
    pub(crate) static OSCULATED: std::cell::Cell<(usize, usize, usize)> = const { std::cell::Cell::new((0, 0, 0)) };
    /// Test counter (#309, ruling B16.2c): over the letters whose first
    /// center tried was their root on the band curve's form and whose gap
    /// the rule took ([`pair`]'s window), how many, and the sum of how far
    /// each gap is from what is owed and of its square: what the layer's
    /// bias is measured by.
    #[cfg(test)]
    pub(crate) static MODEL_GAPS: std::cell::Cell<(usize, f64, f64)> = const { std::cell::Cell::new((0, 0.0, 0.0)) };
    /// Test counter (#309, ruling B16.2d): the letters model lays set from
    /// the band curve's form ([`InkLay::modeled`]), no step of the path.
    #[cfg(test)]
    pub(crate) static MODEL_LETTERS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test control (#309, ruling B16.1b): with it set, the closed-form
    /// layer is off — no letter's first center is its root on the band
    /// curve's form ([`osculating`]), and no side arc's gap is solved on
    /// it first ([`SideArc::solve`]) — and the frame is laid as the
    /// iterative rule alone lays it: what the layer's pins are shown red
    /// without, and what its effect is measured against.
    #[cfg(test)]
    pub(crate) static NO_CLOSED_FORM: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Test counter (#309): the lines a frame's [`TrackMemo`] answered on
    /// this thread, each a [`track`] not laid again.
    #[cfg(test)]
    pub(crate) static TRACK_HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test switch (#309, review 5810838863): a frame's [`TrackMemo`]
    /// answers no line, so each is laid again — what a test lays a frame
    /// with to hold the memo's lines, and what they count, to those it
    /// stands in for.
    #[cfg(test)]
    pub(crate) static NO_TRACK_MEMO: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Test counter (#309): the glyph outlines [`inked`] has read on this
    /// thread, each distinct glyph of a run once.
    #[cfg(test)]
    pub(crate) static OUTLINE_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test counter (#309): the runs a frame's placement has inked on this
    /// thread ([`inked`]).
    #[cfg(test)]
    pub(crate) static INKINGS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

thread_local! {
    /// Test counter (#313, review 5902086644): the nearest the anchor
    /// read of a side's arc has left its frame to its budget, past what
    /// [`SideOrnament::affords_arc`] held back for — a lay of one copy
    /// along it and that copy's touch check — on this thread: how far
    /// past it, in glyph steps, below none where short of it; never past,
    /// since an arc is taken only where the frame affords all three.
    /// `None` before any arc.
    #[cfg(test)]
    pub(crate) static ARC_EDGE: std::cell::Cell<Option<i64>> = const { std::cell::Cell::new(None) };
    /// Test counter (#313): the arcs of sides taken on this thread, each
    /// its first end's anchor read ([`ARC_READS`]).
    #[cfg(test)]
    pub(crate) static ARCS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Test counter (#294, ruling R43): one glyph step of [`track`] or of a
/// side ornament's lay (`side`) taken, the path lookups since `before` its
/// cost.
#[cfg(test)]
fn note_step(before: usize, side: bool) {
    let spent = crate::flow::path::PATH_LOOKUPS.with(Cell::get) - before;
    MOST_STEP_LOOKUPS.with(|most| most.set(most.get().max(spent)));
    let add = |counts: &std::cell::Cell<(usize, usize)>| {
        let (steps, lookups) = counts.get();
        counts.set((steps + 1, lookups + spent));
    };
    STEP_LOOKUPS.with(add);
    if side {
        SIDE_STEP_LOOKUPS.with(add);
    }
    let most = if side {
        &MOST_SIDE_STEP_LOOKUPS
    } else {
        &MOST_TRACK_STEP_LOOKUPS
    };
    most.with(|most| most.set(most.get().max(spent)));
}

/// Test counter (#309): one run shaped or reshaped by a frame's
/// placement ([`RESHAPES`]).
#[cfg(test)]
pub(crate) fn note_reshape() {
    RESHAPES.with(|count| count.set(count.get() + 1));
}

/// Where to set a letter whose ink is of half size `half`, its center
/// `rise` below its anchor, after the ink `last` so that the two are `owed` apart, box to box (ruling R31):
/// the first center tried whose gap is no more than [`NEARER`] short of
/// that and no more than [`INK_TOLERANCE`] past it,
/// more than none apart — boxes no gap apart may overlap, so a zero gap is
/// never near enough, though nothing is owed — or, where none is, the
/// nearest tried past it at which the ink is at least `owed` away: a
/// line's letters are never nearer than its gap (rulings R31, R34). With
/// nothing tried that far, the furthest tried.
///
/// `guess` is tried first ([`track`]'s warm start). Each next center is
/// where the two would be `owed` apart were the path straight on from the
/// last center tried, along the way its ink moves there ([`along`]): exact
/// where it is, and close where the path bends. It is held inside the
/// bracket the centers tried have closed — one too near, one far enough
/// — by regula falsi (Illinois) where it falls outside, and, while
/// nothing tried is far enough, to a stride on. Where that step is less
/// than the center's float can take, the next float toward the root is
/// tried (#309, ruling B16.2c). The gap is continuous in
/// the center, so the bracket holds a root, and the line's length moves
/// continuously with its gap wherever the root it closes on does: what
/// [`solve_tracking`] solves (ruling R43).
///
/// Where the ink is set on coordinates too coarse for the window — far
/// from the origin, where two `f32`s are more than a thousandth apart — no
/// center may set the gap inside it, and the bracket closes on the step
/// where the ink moves from one `f32` to the next (#362). Once the two
/// centers that close it set the ink on neighboring `f32`s, in each
/// coordinate ([`neighbors`]), the search ends there, at the one far
/// enough, whose miss is past none: never nearer than `owed`, whatever a
/// center between would have set. That is about what closing the bracket
/// to a float of the center would find — a center between sets the ink on
/// those coordinates, or on a point taking one coordinate from each, where
/// the ink's place moves with the center one way in each coordinate; its
/// place is a path lookup, an offset and a rise, each rounded, so it need
/// not, and a center between may set it a float further on — but only
/// about: the stop gives up at most a step of an `f32` or two, never the
/// gap owed.
/// Nearer the origin than `2¹³`, where `f32`s are at most `2⁻¹¹` apart,
/// two centers that set the ink on neighboring `f32`s set gaps at most
/// `√2·2⁻¹¹` apart, less than the window is wide, so they never close a
/// bracket from either side of it, and the search never ends this way.
///
/// Each center tried is set by its anchor on `lay`'s band curve
/// ([`InkLay::set_at`]).
///
/// Cost: one [`InkLay::set_at`] where `guess` holds, a few where the
/// path bends, [`PAIR_ROUNDS`] at most.
fn pair(
    lay: &InkLay<'_>,
    last: Set,
    (half, rise): (Vec2, f32),
    guess: f32,
    owed: f32,
    rounds: &mut usize,
) -> Set {
    let reach = last.half + half;
    let set_at = |c: f32| lay.set_at(c, half, rise);
    let gap_of = |set: &Set| corner_distance(((set.at - last.at).abs() - reach).max(Vec2::ZERO));
    let stride = owed + 2.0 * reach.max_element() + INK_TOLERANCE;
    // Too near: the last ink's own center, where the gap is none; then
    // the furthest tried that is too near, with its miss.
    let (mut low, mut low_miss) = (last.center, -owed);
    // Far enough: the nearest tried that is, with its miss.
    let mut high: Option<(Set, f32)> = None;
    // Which end the last center tried moved: an end kept twice running
    // has the other's miss halved (Illinois).
    let mut kept: Option<bool> = None;
    // Whether the model still steers: while each step it takes at least
    // halves the miss. Round a sharp corner outward an ink swings round
    // the corner as its center crosses it, which the straight path does
    // not model, and the model's steps fall either side of the root.
    let mut modeled = true;
    let mut last_miss = f32::INFINITY;
    // The bracket's width when it last halved.
    let mut width = f32::INFINITY;
    let mut tried: Option<Set> = None;
    // The set at `low`, where one was tried.
    let mut near: Option<Set> = None;
    let mut c = if guess > low && guess.is_finite() {
        guess
    } else {
        low + stride
    };
    while *rounds > 0 {
        *rounds -= 1;
        let set = set_at(c);
        let gap = gap_of(&set);
        if gap > 0.0 && gap >= owed - NEARER && gap <= owed + INK_TOLERANCE {
            return set;
        }
        tried = Some(set);
        // A gap that is not a number is not far enough.
        let miss = gap - owed;
        if miss > 0.0 {
            if high.is_none_or(|(h, _)| c < h.center) {
                if kept == Some(true) {
                    low_miss *= 0.5;
                }
                kept = Some(true);
                high = Some((set, miss));
            }
        } else if c > low && high.is_none_or(|(h, _)| c < h.center) {
            if kept == Some(false) {
                if let Some((_, far)) = high.as_mut() {
                    *far *= 0.5;
                }
            }
            kept = Some(false);
            (low, low_miss) = (c, if miss.is_nan() { -owed } else { miss });
            near = Some(set);
        }
        // Closed between neighboring `f32`s: no center between sets the
        // ink on any other.
        if let (Some((h, _)), Some(l)) = (high, near) {
            if neighbors(h.at, l.at) {
                break;
            }
        }
        if !miss.abs().lt(&(0.5 * last_miss)) {
            modeled = false;
        }
        last_miss = miss.abs();
        let step = along(set.at - last.at, set.moves, reach, owed);
        let model = c + step;
        // A step the center's float cannot take: the root lies within a
        // float of it, and the next float toward it is tried — the nudge
        // of the closed-form layer (#309, ruling B16.2c) — where the rule
        // alone strides on and bisects back to it.
        let model = if model.to_bits() == c.to_bits() && step != 0.0 && layer_on() {
            if step > 0.0 {
                c.next_up()
            } else {
                c.next_down()
            }
        } else {
            model
        };
        let next = match high {
            None if model > low => model.min(low + stride),
            None => low + stride,
            Some((h, h_miss)) => {
                let now = h.center - low;
                let halved = now <= 0.5 * width;
                if halved {
                    width = now;
                }
                // The line through the bracket's ends.
                let crossing = low + now * (-low_miss) / (h_miss - low_miss);
                let inside = |x: f32| x > low && x < h.center;
                if !halved && width.is_finite() {
                    low.midpoint(h.center)
                } else if modeled && inside(model) {
                    model
                } else if inside(crossing) {
                    crossing
                } else {
                    low.midpoint(h.center)
                }
            }
        };
        // A bracket closed to a float, or a step that leaves the center
        // where it was, finds nothing more.
        if !next.gt(&low) || next.to_bits() == c.to_bits() || high.is_some_and(|(h, _)| next >= h.center) {
            break;
        }
        c = next;
    }
    match (high, tried) {
        (Some((h, _)), _) => h,
        (None, Some(t)) => t,
        (None, None) => set_at(c),
    }
}

/// Whether `a` and `b` are the same `f32`s or neighboring ones, in each
/// coordinate: no `f32` lies strictly between them in either (#362,
/// [`pair`]). Not where either is not a number.
///
/// Cost: O(1).
fn neighbors(a: Vec2, b: Vec2) -> bool {
    let near = |a: f32, b: f32| {
        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
        lo == hi || lo.next_up() == hi
    };
    near(a.x, b.x) && near(a.y, b.y)
}

/// The step along unit `dir` from where two inks' centers are `delta`
/// apart, their half sizes summing to `reach`, after which their boxes
/// are `owed` apart: negative where they are further apart than that
/// already — the pairwise rule's model of a path straight on from a
/// center tried ([`pair`]), solved by bisection on its own arithmetic,
/// with no path lookup. `NaN` where no step on or back sets them so.
///
/// Cost: O(1): [`ALONG_DOUBLINGS`] and [`ALONG_ROUNDS`] rounds at most.
fn along(delta: Vec2, dir: Vec2, reach: Vec2, owed: f32) -> f32 {
    let miss = |d: f32| corner_distance(((delta + dir * d).abs() - reach).max(Vec2::ZERO)) - owed;
    let at = miss(0.0);
    if !at.is_finite() {
        return f32::NAN;
    }
    // Too near, the step is on; too far, back. Boxes no gap apart may
    // overlap: none apart is too near.
    let near = |m: f32| m < 0.0 || (m <= 0.0 && owed <= 0.0);
    let on = near(at);
    // A bracket from here, doubled until it holds the step.
    let unit = along_unit(reach, owed);
    let sign = if on { 1.0 } else { -1.0 };
    let (mut inside, mut outside) = (0.0_f32, sign * unit);
    let mut doublings = 0;
    while near(miss(outside)) == on {
        if doublings == ALONG_DOUBLINGS || !outside.is_finite() {
            return f32::NAN;
        }
        inside = outside;
        outside *= 2.0;
        doublings += 1;
    }
    for _ in 0..ALONG_ROUNDS {
        let middle = inside.midpoint(outside);
        if near(miss(middle)) == on {
            inside = middle;
        } else {
            outside = middle;
        }
    }
    outside
}

/// The far end of [`along`]'s first bracket, a step from the start: what
/// is owed and the reach, no less than [`INK_TOLERANCE`]. Shared with the
/// width its bisection is held to (`along_resolution_seam`, #384), so that
/// the two cannot part.
fn along_unit(reach: Vec2, owed: f32) -> f32 {
    (owed + reach.max_element()).max(INK_TOLERANCE)
}

/// How many more of its letters a model lay may read from the path than
/// it sets from the band curve's forms before it stops ([`InkLay::modeled`],
/// #309): a few, where forms end round corners; past them the forms do
/// not read the copies, and a lay read from the path costs no more.
const MODEL_MISSES: usize = 8;

/// Whether the closed-form layer is on (#309, ruling B16.1b): always, but
/// in a test that turns it off (`NO_CLOSED_FORM`).
fn layer_on() -> bool {
    #[cfg(test)]
    if NO_CLOSED_FORM.with(Cell::get) {
        return false;
    }
    true
}

/// The most Newton rounds [`model_root`] takes on a form of the band
/// curve that bends: from the tangent line's root a round closes the
/// miss quadratically, so a few reach the float resolution of the gap.
const MODEL_ROUNDS: usize = 8;

/// The band curve on from an ink, in the form its stretch has there
/// (#309, ruling B16.1b), so that a point on along it is arithmetic, no
/// path lookup: the osculating circle of a side or an arc — a side's of no
/// curvature — the stretch round a sharp corner outward, or the ellipse
/// an ellipse's table samples. Each answers the curve `u` on from where
/// it was taken, `u` its own measure of the way: arc length along the
/// path, or on an ellipse its parameter.
#[derive(Copy, Clone, Debug)]
enum Form<'p> {
    /// The circle tangent to the way the ink's anchor moves, of curvature
    /// `kappa` along the path, walked at `speed`: `base` the outline's
    /// point under the anchor, the anchor `offset` along its normal `n0`,
    /// the way it moves `t0`; held `most` on, a half turn at most.
    Circle {
        base: Vec2,
        t0: Vec2,
        n0: Vec2,
        kappa: f32,
        speed: f32,
        offset: f32,
        most: f32,
    },
    /// The stretch round a sharp corner outward ([`CornerForm`]), taken
    /// `from` along the path, held `most` on.
    Corner { form: CornerForm, from: f32, most: f32 },
    /// The ellipse ([`EllipseForm`]) and its stretch's table, read as the
    /// path reads it.
    Ellipse {
        form: EllipseForm,
        table: (&'p [f32], &'p [f32]),
    },
}

impl<'p> Form<'p> {
    /// The form of `path`'s band curve at `offset` on from the ink
    /// `last`, an ink `earlier` set before it: `None` where its stretch has
    /// none the model reads ([`Bend`]: inside a bend inward), or a table's
    /// curve has no ink before it to tell its turn, or its curvature is not
    /// finite.
    fn of(path: &'p ArcPath, last: &Set, earlier: Option<&Set>, offset: f32) -> Option<Form<'p>> {
        let bend = last.bend.of(path, offset)?;
        if let Some(form) = bend.ellipse {
            return Some(Form::Ellipse {
                form,
                table: path.table(form.stretch())?,
            });
        }
        if let Some(form) = bend.corner {
            return Some(Form::Corner {
                form,
                from: last.center,
                most: form.reach(last.center),
            });
        }
        let kappa = match bend.curvature {
            Some(kappa) => kappa,
            // A table's: the turn from the ink before over the path between.
            None => {
                let earlier = earlier?;
                let run = last.center - earlier.center;
                let (a, b) = (earlier.moves, last.moves);
                let turn = (a.x * b.y - a.y * b.x).atan2(a.dot(b));
                if !run.gt(&0.0) || earlier.bend.of(path, offset).is_none() {
                    return None;
                }
                turn / run
            }
        };
        (kappa.is_finite() && bend.speed.is_finite()).then_some(Form::Circle {
            base: last.on - last.normal * offset,
            t0: last.moves,
            n0: last.normal,
            kappa,
            speed: bend.speed,
            offset,
            most: (std::f32::consts::PI / kappa.abs()).min(bend.holds),
        })
    }

    /// Whether the curve is straight where the form was taken: a side, or
    /// a side's offset beside a corner's sweep.
    fn straight(&self) -> bool {
        match *self {
            Form::Circle { kappa, .. } => kappa == 0.0,
            Form::Corner { form, from, .. } => !form.swept(from),
            Form::Ellipse { .. } => false,
        }
    }

    /// The furthest on, in the form's own measure, that it holds.
    fn most(&self) -> f32 {
        match *self {
            Form::Circle { most, .. } | Form::Corner { most, .. } => most,
            // To the table's end, a half turn of the parameter at most.
            Form::Ellipse { form, table } => form.to_end(table).min(std::f32::consts::PI),
        }
    }

    /// The curve `u` on: its point, normal, way and velocity a unit of
    /// `u` ([`FormPoint`]); `None` where the form no longer holds.
    ///
    /// Cost: O(1), no path lookup.
    fn on(&self, u: f32) -> Option<FormPoint> {
        match *self {
            Form::Circle {
                base,
                t0,
                n0,
                kappa,
                speed,
                offset,
                ..
            } => {
                let phi = kappa * u;
                let (sin, cos) = phi.sin_cos();
                let perp = Vec2::new(-t0.y, t0.x);
                let chord = if phi.abs() < 1e-4 {
                    (t0 * u + perp * (0.5 * kappa * u * u)) * speed
                } else {
                    (t0 * sin + perp * (1.0 - cos)) * (speed / kappa)
                };
                let turn = |v: Vec2| Vec2::new(v.x * cos - v.y * sin, v.x * sin + v.y * cos);
                let (moves, normal) = (turn(t0), turn(n0));
                Some(FormPoint {
                    point: base + chord + normal * offset,
                    normal,
                    moves,
                    velocity: moves * speed + Vec2::new(-normal.y, normal.x) * (kappa * offset),
                })
            }
            Form::Corner { form, from, .. } => form.at(from + u),
            Form::Ellipse { form, .. } => Some(form.on(u)),
        }
    }

    /// The least step from `u` that moves the form's point: a unit of the
    /// last place of what it is measured from — the path's own measure
    /// round a corner, the ellipse's parameter, else `u` itself.
    fn quantum(&self, u: f32) -> f32 {
        match *self {
            Form::Circle { .. } => ulp(u),
            Form::Corner { from, .. } => ulp(from + u),
            Form::Ellipse { form, .. } => ulp(form.parameter() + u),
        }
    }

    /// How far along the path `u` on is: `None` past the ellipse's table.
    fn along(&self, u: f32) -> Option<f32> {
        match *self {
            Form::Circle { .. } | Form::Corner { .. } => Some(u),
            Form::Ellipse { form, table } => Some(form.walked(u, table)?.local() - form.local()),
        }
    }

    /// The form taken `u` on, `at` the curve's point there: what an ink
    /// set there reads on from it, no path lookup ([`model_set`]).
    fn moved(&self, u: f32, at: &FormPoint) -> Option<Form<'p>> {
        match *self {
            Form::Circle {
                kappa,
                speed,
                offset,
                most,
                ..
            } => (most > u).then_some(Form::Circle {
                base: at.point - at.normal * offset,
                t0: at.moves,
                n0: at.normal,
                kappa,
                speed,
                offset,
                most: most - u,
            }),
            Form::Corner { form, from, .. } => form.at(from + u).map(|_| Form::Corner {
                form,
                from: from + u,
                most: form.reach(from + u),
            }),
            Form::Ellipse { form, table } => Some(Form::Ellipse {
                form: form.walked(u, table)?,
                table,
            }),
        }
    }
}

/// The step along `dir` from where two inks' centers are `delta` apart,
/// their half sizes summing to `reach`, after which their boxes are
/// `owed` apart, in closed form (#309, ruling B16.1b): what [`along`]
/// brackets and bisects, solved exactly. Each axis's box gap is the
/// distance past `reach` along it, linear in the step but where it
/// reaches `reach` or crosses none, so between those steps — at most six
/// — the gap's square is a quadratic in the step, and the first of them
/// to reach `owed` holds its root: on, where the boxes are nearer than
/// `owed` now; back, a negative, where they are further. Which axes are
/// apart between two of those steps is read from the steps themselves,
/// never from a step between them, which along a slow axis need not be a
/// float apart from its edge (#384). Boxes no gap
/// apart may overlap: where nothing is owed, the step to where they
/// begin to part. `NaN` where no step on or back sets them so, or a
/// number on the way is not finite.
///
/// Cost: O(1): six quadratics at most.
fn line_root(delta: Vec2, dir: Vec2, reach: Vec2, owed: f32) -> f32 {
    let gap = |d: f32| ((delta + dir * d).abs() - reach).max(Vec2::ZERO).length();
    let at = gap(0.0) - owed;
    if !at.is_finite() || !dir.is_finite() || !reach.is_finite() {
        return f32::NAN;
    }
    let on = at < 0.0 || (at <= 0.0 && owed <= 0.0);
    let sign = if on { 1.0 } else { -1.0 };
    let v = dir * sign;
    // Where an axis's gap begins or ends, or its center crosses the other's.
    let mut stops = [f32::INFINITY; 7];
    let mut n = 0;
    for (d, w, r) in [(delta.x, v.x, reach.x), (delta.y, v.y, reach.y)] {
        if w != 0.0 {
            for edge in [r, -r, 0.0] {
                let t = (edge - d) / w;
                if t > 0.0 && t.is_finite() {
                    stops[n] = t;
                    n += 1;
                }
            }
        }
    }
    stops[..n].sort_unstable_by(f32::total_cmp);
    let owed = owed.max(0.0);
    let mut lo = 0.0_f32;
    for &hi in &stops[..=n] {
        // The axes apart between the two stops, and the gap's square
        // there in the step past `lo`: `a τ² + 2 b τ + c`, `c` less what
        // is owed squared.
        let (mut a, mut b, mut c) = (0.0_f32, 0.0_f32, 0.0_f32);
        // Each axis's gap at `lo` and its rate, none where it is not apart.
        let mut parts = [(0.0_f32, 0.0_f32); 2];
        // Whether either axis is apart there, at whatever rate.
        let mut apart = false;
        for (part, (d, w, r)) in parts
            .iter_mut()
            .zip([(delta.x, v.x, reach.x), (delta.y, v.y, reach.y)])
        {
            // Which side of the other's box the axis is on between the
            // stops, if it is apart there: read from the steps at which
            // its center meets either edge, `enter` and `leave`, computed
            // as the stops are, not from a point stood between them. A
            // moving axis is within reach from `enter` to `leave`, and
            // each of them past the start is a stop, the same float, so a
            // stretch lies wholly before
            // `enter`, on the side the axis moves from, wholly past
            // `leave`, on the side it moves to, or wholly within. A stretch
            // of no length, where two stops meet, is the step itself, apart
            // only off the two: at an edge, or crossing a reach of none,
            // the axis's gap is none. A point between the stops need not be
            // a float apart from the edge's: an axis moving slowly, far
            // from its stop, may stand there within one spacing of its edge
            // and read as within reach (#384: one moving 1.0·10⁻⁵ a unit of
            // step, a unit past its stop at 9.4·10⁶, by under a third of its
            // spacing at 449.85).
            let side = if w == 0.0 {
                (d.abs() > r).then(|| d.signum())
            } else {
                let (one, other) = ((r - d) / w, (-r - d) / w);
                let (enter, leave) = (one.min(other), one.max(other));
                if lo >= leave && hi > leave {
                    Some(w.signum())
                } else if hi <= enter && lo < enter {
                    Some(-w.signum())
                } else {
                    None
                }
            };
            if let Some(side) = side {
                apart = true;
                let from = side * (d + w * lo) - r;
                let rate = side * w;
                a += rate * rate;
                b += from * rate;
                c += from * from;
                *part = (from, rate);
            }
        }
        c -= owed * owed;
        // The quadratic's discriminant, `b² − a c`, is `a owed² − cross²`
        // by Lagrange's identity, `cross` the gaps' cross product with the
        // rates: none where one axis alone is apart. Where the boxes are
        // further than owed (`c > 0`), `b²` and `a c` are near equal when
        // little is owed of a wide gap, and their difference in floats
        // holds little but rounding (#348: one axis apart by 11.04, owed
        // 0.012, its root 6.8e-4 off); the identity's terms carry none of
        // it. Where they are nearer (`c < 0`), `b² − a c` is a sum and
        // holds no such loss.
        let cross = parts[0].0 * parts[1].1 - parts[1].0 * parts[0].1;
        let root = if on {
            if owed <= 0.0 {
                // Nothing owed: where the boxes begin to part.
                apart.then_some(0.0)
            } else if c >= 0.0 {
                Some(0.0)
            } else if a > 0.0 {
                // The larger root, each form free of a difference of
                // near equals: on a gap that closes first (`b < 0`),
                // `b + √disc` is one.
                let s = (b * b - a * c).sqrt();
                let root = if b >= 0.0 { -c / (b + s) } else { (s - b) / a };
                root.is_finite().then_some(root)
            } else {
                None
            }
        } else if !apart {
            // No gap left between the stops: near from where they begin.
            Some(0.0)
        } else if owed <= 0.0 || a == 0.0 {
            // A gap there that the step does not close, or one that must
            // close to none: on to the next stop.
            None
        } else if c <= 0.0 {
            Some(0.0)
        } else {
            let disc = a * owed * owed - cross * cross;
            (b < 0.0 && disc >= 0.0)
                .then(|| c / (-b + disc.sqrt()))
                .filter(|root| root.is_finite())
        };
        if let Some(root) = root.filter(|root| lo + root <= hi) {
            return sign * (lo + root);
        }
        lo = hi;
    }
    f32::NAN
}

/// The most forms of the band curve [`model_root`] solves a root in,
/// each that the root lies beyond read from the path where it ends — a
/// path lookup, the next form's start — so a root sought across them
/// all takes [`FORM_CHAIN`] lookups at most.
const FORM_CHAIN: usize = 4;

/// The path reads a side arc's first end takes ([`SideArc::new`]): its
/// anchor on the band curve, one lookup.
const ARC_READS: usize = 1;

/// The most path reads ([`ArcPath::reads`]) one cluster of a side
/// ornament's lay takes ([`InkLay::cluster`], #313): a model lay's look
/// for it on the band curve's forms ([`model_set`]) and, where that
/// fails, its first center's ([`osculating`]), [`FORM_CHAIN`] reads each
/// at most; and [`pair`]'s inks tried, each a read, [`PAIR_ROUNDS`] for
/// it and the inks before its neighbor together. A space, or the first
/// ink, is one. What a side's lays are held back for before they are
/// laid ([`SideOrnament::copy_steps`]).
pub(crate) const SIDE_CLUSTER_READS: usize = 2 * FORM_CHAIN + PAIR_ROUNDS;

/// The most path reads one cluster of a frame's [`track`] takes (#313,
/// ruling B18.1 §2): a letter's first center, its root on the band
/// curve's form ([`osculating`]), [`FORM_CHAIN`] reads at most, and
/// [`pair`]'s inks tried, each a read, [`PAIR_ROUNDS`] for it and the
/// inks before its neighbor together. A track lays no model letter. A
/// space, or the first ink, is one.
pub(crate) const TRACK_CLUSTER_READS: usize = FORM_CHAIN + PAIR_ROUNDS;

/// Where [`model_root`] sets a letter: how far along the path past the
/// ink it is set after, the curve's point there, and the form it lies on
/// with how far on along it — what the next letter's form is taken from
/// ([`Form::moved`]).
struct Rooted<'p> {
    along: f32,
    on: FormPoint,
    form: Form<'p>,
    u: f32,
}

/// How [`solve_in`] ends on one form.
enum InForm {
    /// The root, `u` on, and the curve's point there.
    Found(f32, FormPoint),
    /// The root lies past where the form holds: the letter is still too
    /// near there.
    Beyond,
    /// No root the rounds close on, or a number on the way not finite.
    Failed,
}

/// The first point `u` on along `form` at which a letter is `owed` from
/// the ink before it, its gap at a point of the curve `gap_at` and the
/// way from that ink to it `delta_of`, their half sizes summing to
/// `reach` — as [`model_root`] reads it on one form: from the tangent
/// line's root at the form's start ([`line_root`]), exact on a side, each
/// round solves the tangent line at the point it reached — a Newton step —
/// held inside the bracket the points tried close, until the gap is what
/// is owed to `resolution`, or the step is one the form's measure cannot
/// take, or the bracket closes to neighboring floats of it: the root as
/// finely as the form holds it.
///
/// Cost: O(1): [`MODEL_ROUNDS`] rounds at most, no path lookup.
fn solve_in(
    form: &Form<'_>,
    gap_at: &dyn Fn(&FormPoint) -> f32,
    (delta_of, reach): (&dyn Fn(&FormPoint) -> Vec2, Vec2),
    owed: f32,
    resolution: f32,
) -> InForm {
    let near = |gap: f32| gap < owed;
    let done = |gap: f32| (gap - owed).abs() <= resolution && gap > 0.0;
    let most = form.most();
    let Some(mut on) = form.on(0.0) else {
        return InForm::Failed;
    };
    // The bracket the points tried close — too near, far enough — and its
    // ends' points and misses.
    let (mut inside, mut outside) = (0.0_f32, f32::INFINITY);
    let mut ends: [Option<(f32, FormPoint, f32)>; 2] = [None, None];
    let mut u = 0.0_f32;
    for _ in 0..=MODEL_ROUNDS {
        let step = line_root(delta_of(&on), on.velocity, reach, owed);
        if u > 0.0 && step.abs() <= form.quantum(u) {
            return InForm::Found(u, on);
        }
        let mut next = u + step;
        // A step out of the bracket, or none at all, halves it instead; and
        // with nothing yet far enough, takes the next point the float holds.
        if !(next > inside && next < outside) {
            next = if outside.is_finite() {
                inside.midpoint(outside)
            } else {
                inside.next_up()
            };
        }
        if next > most && outside > most {
            // Past where the form holds: still too near at its end, the root
            // is past it; else it lies before, which brackets it.
            let Some(end) = form.on(most) else {
                return InForm::Failed;
            };
            let gap = gap_at(&end);
            if near(gap) {
                return InForm::Beyond;
            }
            if done(gap) {
                return InForm::Found(most, end);
            }
            outside = most;
            ends[1] = Some((most, end, gap - owed));
            next = inside.midpoint(outside);
        }
        if !(next > inside && next < outside) {
            // Closed to neighboring floats of the form's measure: the end
            // nearer what is owed.
            return match ends {
                [Some(low), Some(high)] => {
                    let (u, on, _) = if low.2 <= high.2 { low } else { high };
                    InForm::Found(u, on)
                }
                _ => InForm::Failed,
            };
        }
        let Some(at) = form.on(next) else {
            return InForm::Failed;
        };
        (on, u) = (at, next);
        let gap = gap_at(&on);
        if done(gap) {
            return InForm::Found(u, on);
        }
        if near(gap) {
            inside = u;
            ends[0] = Some((u, on, owed - gap));
        } else if gap.is_finite() {
            outside = u;
            ends[1] = Some((u, on, gap - owed));
        } else {
            return InForm::Failed;
        }
    }
    InForm::Failed
}

/// How finely the band curve's forms measure a gap from the ink `last`
/// to a letter, their half sizes summing to `reach`, `owed` apart: their
/// arithmetic at points that far out carries the float error of a few
/// units of their last place. `None` where that is coarser than the inks
/// and their gap: the forms have nothing to tell them apart by.
fn resolution_at(last: &Set, reach: Vec2, owed: f32) -> Option<f32> {
    let scale = last.at.abs().max_element() + reach.max_element() + owed.max(0.0);
    let resolution = 4.0 * f32::EPSILON * scale;
    (resolution < reach.min_element() + owed.max(0.0)).then_some(resolution)
}

/// The gap [`model_root`] sets a letter at, `owed` from the ink before
/// it where its forms measure gaps to `resolution` ([`resolution_at`]):
/// what is owed, or where nothing is, the least gap a measurement there
/// tells from none.
fn model_aim(owed: f32, resolution: f32) -> f32 {
    if owed > 0.0 {
        owed
    } else {
        resolution
    }
}

/// Where along the band curve at `offset` to set a letter of half size
/// `half`, its center `rise` below its anchor, so that it is `owed` from
/// the ink `last` — the pairwise rule's root (ruling R31) on the curve's
/// forms, aimed at what is owed (ruling B16.2c) — read on `form`, the
/// curve's at `last`, and where the root lies past it, on the forms after
/// it, each read from `path` where the last ends, a lookup
/// ([`FORM_CHAIN`]). Boxes no gap apart may overlap: where nothing is
/// owed, the least gap a measurement there tells from none.
///
/// `None` where the letter is apart from `last` already at its center,
/// or no form read holds its root.
///
/// Cost: [`solve_in`]'s a form, and a path lookup each form past the
/// first.
fn model_root<'p>(
    path: &'p ArcPath,
    offset: f32,
    form: Form<'p>,
    last: &Set,
    (half, rise): (Vec2, f32),
    owed: f32,
) -> Option<Rooted<'p>> {
    let reach = last.half + half;
    let lift = Vec2::new(0.0, rise);
    let delta_of = |on: &FormPoint| on.point + lift - last.at;
    let gap_at = |on: &FormPoint| (delta_of(on).abs() - reach).max(Vec2::ZERO).length();
    let resolution = resolution_at(last, reach, owed)?;
    let owed = model_aim(owed, resolution);
    if !matches!(gap_at(&form.on(0.0)?).partial_cmp(&owed), Some(Ordering::Less)) {
        return None;
    }
    let (mut form, mut before) = (form, 0.0_f32);
    for _ in 0..FORM_CHAIN {
        match solve_in(&form, &gap_at, (&delta_of, reach), owed, resolution) {
            InForm::Found(u, on) => {
                let along = before + form.along(u)?;
                return along.is_finite().then_some(Rooted { along, on, form, u });
            }
            InForm::Beyond => {
                // The curve read where the form ends, its next form from there.
                let ends = form.along(form.most())?;
                let s = last.center + before + ends;
                let (at, place) = path.offset_in(s, offset);
                let next = Form::of(
                    path,
                    &Set {
                        at: at.point,
                        half: Vec2::ZERO,
                        on: at.point,
                        bend: Bending::Read(place),
                        center: s,
                        moves: at.moves,
                        normal: at.normal,
                    },
                    None,
                    offset,
                )?;
                // A form that holds no further is no way on.
                if !next.along(next.most()).is_some_and(|on| on > 0.0) {
                    return None;
                }
                (form, before) = (next, before + ends);
            }
            InForm::Failed => return None,
        }
    }
    None
}

/// Where along the path to set a letter of half size `half`, its center
/// `rise` below its anchor, so that it is `owed` from the ink `last`, an
/// ink `earlier` set before it, every ink anchored on the band curve at
/// `offset`: its root on the curve's form at `last` ([`Form`],
/// [`model_root`]; #309, ruling B16.1b). On a side, an arc both inks are
/// set on, or a sharp corner's stretch outward, the form is the curve,
/// and the root is the rule's, exact to float error; round an ellipse,
/// to its table's chords. `None` where there is no form, or no root
/// within it: [`InkLay::cluster`]'s straight warm start then.
///
/// Cost: [`model_root`]'s, no path lookup.
fn osculating(
    path: &ArcPath,
    last: &Set,
    earlier: Option<&Set>,
    letter: (Vec2, f32),
    owed: f32,
    offset: f32,
) -> Option<f32> {
    if !layer_on() {
        return None;
    }
    let form = Form::of(path, last, earlier, offset)?;
    // On a straight stretch, where the center's floats are coarser than
    // the rule's window, the root is no better a start than the last
    // letter's step, whose share of the straight path follows the floats
    // the line is set on.
    if form.straight() && ulp(last.center) >= INK_TOLERANCE + NEARER {
        return None;
    }
    let rooted = model_root(path, offset, form, last, letter, owed)?;
    let at = last.center + rooted.along;
    at.is_finite().then_some(at)
}

/// The letter [`osculating`] places, set where its form puts it rather
/// than read from the path (#309, ruling B16.2d): what a side arc's
/// model lay sets ([`InkLay::modeled`]) to solve its gap before a lay is
/// read from the path at it. Its bend is the form's on from there, so
/// that the next letter's root is read from it in turn; none where the
/// form ends there, so that the next letter is read from the path.
///
/// Cost: [`model_root`]'s, no path lookup.
fn model_set(
    path: &ArcPath,
    last: &Set,
    earlier: Option<&Set>,
    (half, rise): (Vec2, f32),
    owed: f32,
    offset: f32,
) -> Option<Set> {
    let form = Form::of(path, last, earlier, offset)?;
    let Rooted { along, on, form, u } = model_root(path, offset, form, last, (half, rise), owed)?;
    let center = last.center + along;
    let bend = form.moved(u, &on).map(|moved| match moved {
        Form::Circle {
            kappa, speed, most, ..
        } => Bend {
            curvature: Some(kappa),
            speed,
            holds: most,
            corner: None,
            ellipse: None,
        },
        Form::Corner { form, most, .. } => Bend {
            curvature: None,
            speed: 1.0,
            holds: most,
            corner: Some(form),
            ellipse: None,
        },
        Form::Ellipse { form, table } => Bend {
            curvature: None,
            speed: 1.0,
            holds: table.1.last().map_or(0.0, |end| end - form.local()),
            corner: None,
            ellipse: Some(form),
        },
    });
    center.is_finite().then_some(Set {
        at: on.point + Vec2::new(0.0, rise),
        half,
        on: on.point,
        bend: Bending::Formed(bend),
        center,
        moves: on.moves,
        normal: on.normal,
    })
}

/// One line of the frame before it is laid: the half it takes, its
/// glyphs and what tracking it needs of them.
#[derive(Clone)]
struct Prepared {
    /// The half it takes: 0 the upper-right, 1 the lower-left.
    half: usize,
    /// Its clusters, in text order.
    clusters: Vec<Cluster>,
    /// Its letters' mean ink half size.
    size: Vec2,
    /// Its font's own gap: its letters' mean side bearings.
    natural_gap: f32,
    /// Its widest space's advance.
    space: f32,
    /// Its natural ends along its half ([`LineSpan::NATURAL`]): its first
    /// and last ink centers at its font's own gap, centered on its half's
    /// apex — on the band curve at the offset they were centered at, the
    /// first of the three, and centered again on the curve at another
    /// ([`Layout::natural`], #308).
    natural: Cell<(f32, f32, f32)>,
    /// Whether R27 cut its end.
    cut: bool,
}

/// One line along its half ([`Layout::lay`]).
#[derive(Clone)]
struct Line {
    /// The half it takes.
    half: usize,
    /// Its glyphs, as [`track`] laid them at its gap.
    tracked: Tracked,
    /// Its tracking gap.
    gap: f32,
    /// Its word gap, a space's advance and two gaps: `None` for a line
    /// with no space, which has no word gap.
    word: Option<f32>,
    /// The part of its half it covers, and the room it was laid in
    /// ([`Layout::room`]).
    part: (f32, f32),
    room: (f32, f32),
    /// Its letters' mean ink half size.
    size: Vec2,
    /// Whether its half less the clearance was too short to hold it at
    /// its font's own gap, so it was laid tighter.
    pressed: bool,
    /// Whether it has two letters or more, and so a gap to track: a line
    /// of one sits centered on its part, which its clearance moves
    /// nowhere in particular.
    tracks: bool,
    /// How many gaps it has ([`solve_tracking`]'s `steps`).
    steps: usize,
    /// The outward normal of the outline at its first and last inks, as
    /// they lie ([`Layout::normals`]): what the 135° test weighs.
    normals: [Vec2; 2],
    /// Which way its ends move as its clearance grows at the top-left
    /// and bottom-right junctions: on along its half at its start, back
    /// at its end — along the path before its end, which at a sharp
    /// corner is not the way the path runs on from it.
    retreats: [Vec2; 2],
    /// How much more clearance its part can give before it is shorter
    /// than the line at its font's own gap, by arc length, never
    /// negative: the room its part leaves, and its gaps past its font's
    /// own. A line of one letter, which nothing presses, has no end of
    /// it.
    slack: f32,
}

/// A frame's lines being laid along its halves.
struct Layout<'a> {
    halves: &'a Halves,
    outward: bool,
    /// The least two inks one above another are set apart
    /// ([`Band::stacked`]).
    stacked: f32,
    /// The work the frame has taken, and the most it may take.
    work: Work,
    /// The offset off the outline of the frame's one band curve, which
    /// every ink of it is anchored on (#308, ruling B15.1): as last
    /// solved ([`Layout::lay_clear`]), what every lay is laid at.
    offset: Cell<f32>,
    /// The most the offset may be either way, which every offset tried
    /// is held to ([`held_offset`], ruling B46.2): what the inks of the
    /// text's last build can want at the most ([`Layout::text_bound`]).
    /// Infinite until a build sets it.
    offset_bound: Cell<f32>,
    /// Each span's band center a point of its size ([`Band::centers`],
    /// [`inked_with_bands`]), as the text's last build read them.
    centers: std::cell::RefCell<Rc<[f32]>>,
    /// What the frame's side ornament wants of its offset, as its last
    /// fill laid it ([`SideWant`]): what each solve of the offset holds
    /// it to, along with the lines' own inks. `None` before a fill, or
    /// without sides.
    sides: std::cell::RefCell<Option<SideWant>>,
    /// Whether a junction has yet been grown for a copy of the side
    /// ornament ([`Layout::grow`], #400), its words' break met: where none
    /// has, every clearance is the one the frame grows with no sides, and
    /// laying it again without them lays the same lines.
    sides_crowded: Cell<bool>,
    /// Whether the last solve of the offset ([`Layout::lay_clear`]) closed
    /// in on it ([`CLOSING_ROUNDS`], #400), and so may stand the frame past
    /// a nearer offset it stands at too ([`Layout::nearest`]).
    closed_in: Cell<bool>,
    /// The lines its last few [`track`]s laid ([`TrackMemo`]).
    tracked: std::cell::RefCell<TrackMemo>,
}

/// A frame's work (rulings R44.2, R46.1): the glyph steps all its work
/// has taken — its tracking, its side lays, its shaping and inking, its
/// looks for a touch, R27's lays — the glyphs of its text its budget is
/// scaled by, the most it may take ([`frame_budget`]), and what of that
/// is held back for [`untouched`].
pub(super) struct Work {
    spent: Cell<usize>,
    /// The samples its paths' tables were built with, counted in `spent`
    /// ([`tabled`](Self::tabled)).
    tables: Cell<usize>,
    /// The path reads its side ornament's lays took, counted in `spent`
    /// at [`SIDE_READS_A_STEP`] to a step ([`read`](Self::read), #313).
    reads: Cell<usize>,
    /// The path reads its tracking took past one a cluster, counted in
    /// `spent` at [`TRACK_READS_A_STEP`] to a step
    /// ([`track_read`](Self::track_read), #313).
    track_reads: Cell<usize>,
    glyphs: Cell<usize>,
    budget: Cell<usize>,
    reserve: Cell<usize>,
    /// The glyph steps it took shaping its text with a `Once` filler
    /// appended, counted in `spent` ([`filled`](Self::filled), #387): a
    /// frame that keeps R27's placement takes them before it first reads
    /// its budget.
    filled: Cell<usize>,
    /// The classes of height its text's inks can take placed
    /// ([`Layout::text_bound`]), what [`untouched`]'s share is held back
    /// for: one until the text is inked.
    classes: Cell<usize>,
    /// The most pairs its touch checks looked at a box (rulings R48.2,
    /// R51.2).
    looks: Cell<Looks>,
    /// The classes of height the last touch check held.
    last_classes: Cell<usize>,
    /// Whether [`untouched`] is running: its touch checks are noted
    /// against what its share was held back for ([`Looks::untouched`]).
    untouched: Cell<bool>,
    /// Whether [`untouched`] is running, within the share held back for
    /// it: its steps are not past the budget ([`PAST_BUDGET`]).
    #[cfg(test)]
    reserved: Cell<bool>,
}

impl Work {
    /// A frame's work, nothing taken yet, its budget scaled by `glyphs`.
    pub(super) fn new(glyphs: usize) -> Self {
        let work = Work {
            spent: Cell::new(FRAME_STEPS),
            tables: Cell::new(0),
            reads: Cell::new(0),
            track_reads: Cell::new(0),
            glyphs: Cell::new(0),
            budget: Cell::new(TRACK_BUDGET),
            reserve: Cell::new(0),
            filled: Cell::new(0),
            classes: Cell::new(1),
            looks: Cell::new(Looks::default()),
            last_classes: Cell::new(0),
            untouched: Cell::new(false),
            #[cfg(test)]
            reserved: Cell::new(false),
        };
        work.scale(glyphs);
        work
    }

    /// Hold its budget to what a ring round an outline may take
    /// ([`MOST_RING_STEPS`](super::ring::MOST_RING_STEPS), #410): one of
    /// repeated letters.
    pub(super) fn round_an_outline(self) -> Self {
        self.budget
            .set(self.budget.get().min(super::ring::most_ring_steps()));
        self
    }

    /// Count `steps` glyph steps taken.
    pub(super) fn take(&self, steps: usize) {
        // The part of the take past the budget less what is held back for
        // `untouched`, where it reads as spent: all of it once spent, and
        // of a take that crosses it, what lies past (ruling R50.4).
        #[cfg(test)]
        if !self.reserved.get() {
            let room = self.budget.get().saturating_sub(self.reserve.get());
            let past = self
                .spent
                .get()
                .saturating_add(steps)
                .saturating_sub(room.max(self.spent.get()));
            PAST_BUDGET.with(|most| most.set(most.get().saturating_add(past)));
        }
        self.spent.set(self.spent.get().saturating_add(steps));
        #[cfg(any(test, fuzzing))]
        self.within_ceiling();
    }

    /// End the budget of a frame that has taken more than the fuzz
    /// harness's [`FRAME_CEILING`], and mark it ([`FRAME_CUT`]). Test and
    /// fuzz builds only. O(1).
    #[cfg(any(test, fuzzing))]
    fn within_ceiling(&self) {
        if FRAME_CEILING
            .with(Cell::get)
            .is_some_and(|most| self.spent.get() > most)
        {
            self.budget.set(0);
            FRAME_CUT.with(|cut| cut.set(true));
        }
    }

    /// Count shaping `run` (ruling R46.1).
    pub(super) fn shaped(&self, run: &ShapedRun) {
        self.take(shaping_steps(run));
    }

    /// Count `steps` glyph steps of shaping the text with a `Once` filler
    /// appended (`lines::filling`, #387), and note them
    /// ([`Trace::filled`](super::Trace::filled)).
    pub(super) fn filled(&self, steps: usize) {
        self.filled.set(self.filled.get().saturating_add(steps));
        #[cfg(test)]
        MOST_FILLED.with(|most| most.set(most.get().max(steps)));
        self.take(steps);
    }

    /// Count a reshape to `run`, as the reshape reported it: `shaped`, or
    /// laid out from its source's shaping (#304).
    pub(super) fn resized(&self, run: &ShapedRun, shaped: bool) {
        self.take(resizing_steps(run, shaped));
    }

    /// Count inking `run` (ruling R46.1).
    fn inked(&self, run: &ShapedRun) {
        self.take(inking_steps(run));
    }

    /// Count building the frame's `paths` (ruling B16.3a): their tables'
    /// samples ([`table_steps`]).
    pub(super) fn tabled<'p>(&self, paths: impl IntoIterator<Item = &'p ArcPath>) {
        let samples: usize = paths.into_iter().map(ArcPath::table_samples).sum();
        self.tables.set(self.tables.get().saturating_add(samples));
        self.take(table_steps(samples));
    }

    /// Count `reads` more path reads of a side ornament's lays (#313):
    /// the frame's reads in all, [`SIDE_READS_A_STEP`] to a glyph step and
    /// the last step a part, so that the steps `reads` takes are what its
    /// reads bring the count to, at most `reads` over
    /// [`SIDE_READS_A_STEP`] rounded up ([`side_read_steps`]).
    fn read(&self, reads: usize) {
        let was = self.reads.get();
        let now = was.saturating_add(reads);
        self.reads.set(now);
        #[cfg(test)]
        SIDE_READS.with(|count| count.set(count.get().saturating_add(reads)));
        self.side(side_read_steps(now) - side_read_steps(was));
    }

    /// Count `reads` more path reads of the frame's tracking past one a
    /// cluster (#313, ruling B18.1 §2), as [`read`](Self::read) counts a
    /// side's: those reads in all, [`TRACK_READS_A_STEP`] to a glyph step,
    /// so that `reads` takes at most `reads` over [`TRACK_READS_A_STEP`]
    /// rounded up ([`track_read_steps`]).
    fn track_read(&self, reads: usize) -> usize {
        let was = self.track_reads.get();
        let now = was.saturating_add(reads);
        self.track_reads.set(now);
        #[cfg(test)]
        TRACK_READS.with(|count| count.set(count.get().saturating_add(reads)));
        let steps = track_read_steps(now) - track_read_steps(was);
        #[cfg(test)]
        TRACK_READ_STEPS.with(|count| count.set(count.get().saturating_add(steps)));
        self.take(steps);
        steps
    }

    /// Count `steps` glyph steps of a side ornament's lays: in a test, its
    /// frames' side steps too (`SIDE_STEPS`, #313).
    fn side(&self, steps: usize) {
        #[cfg(test)]
        SIDE_STEPS.with(|count| count.set(count.get().saturating_add(steps)));
        self.take(steps);
    }

    /// Note a touch check of `boxes` boxes that looked at the pairs
    /// `looked` holds.
    fn looked(&self, looked: &Looked, boxes: usize) {
        let mut looks = self.looks.get().more(looked, boxes);
        if self.untouched.get() {
            looks = looks.with(Looks {
                untouched: (looked.classes, self.classes.get()),
                ..Looks::default()
            });
        }
        self.looks.set(looks);
        self.last_classes.set(looked.classes);
    }

    /// Whether the frame can still take `steps` glyph steps within its
    /// budget, less what is held back for [`untouched`] (ruling R48.2).
    fn affords(&self, steps: usize) -> bool {
        self.spent
            .get()
            .saturating_add(self.reserve.get())
            .saturating_add(steps)
            <= self.budget.get()
    }

    /// Count walking `clusters` clusters in R27's arithmetic.
    pub(super) fn walked(&self, clusters: usize) {
        self.take(clusters.div_ceil(CLUSTERS_A_STEP).max(1));
    }

    /// Whether the frame has taken its budget, less what is held back
    /// for [`untouched`], which runs within it (ruling R46.1).
    pub(super) fn spent_all(&self) -> bool {
        self.spent.get().saturating_add(self.reserve.get()) >= self.budget.get()
    }

    /// Scale the budget by the frame's text, `glyphs` glyphs once cut to
    /// the glyph cap (ruling R44.2): its sides' lays count against it,
    /// and scale it not (ruling R44.3), so a frame's work is bounded by
    /// its text alone. As much of it as [`untouched`] may take over that
    /// many inks is held back for it.
    fn scale(&self, glyphs: usize) {
        self.glyphs.set(glyphs);
        self.budget.set(frame_budget(glyphs));
        self.reserve.set(untouched_steps(glyphs, self.classes.get()));
        #[cfg(any(test, fuzzing))]
        self.within_ceiling();
    }

    /// Hold back [`untouched`]'s share for a text whose inks can take
    /// `classes` classes of height placed ([`Layout::text_bound`]), one at
    /// the least, and no fewer than any build of the frame held it for
    /// before: read from each build's inks, before any of its lines is
    /// laid, so that every check `untouched` makes — of a part of the
    /// inks of whichever build the frame keeps, as placed — holds no more
    /// (rulings R46.1, B46.2, B46.3; #308). A build past the first holds
    /// it only where the budget left holds it ([`holds_share`](Self::holds_share)),
    /// so it never grows past the budget. (Until B46.2 it was held for the
    /// last build's alone, whichever was kept, and for its glyphs' inks as
    /// shaped, which its lines' boxes, each a cluster's ink placed, can
    /// pass.)
    fn hold_for(&self, classes: usize) {
        self.classes.set(classes.max(self.classes.get()).max(1));
        self.reserve
            .set(untouched_steps(self.glyphs.get(), self.classes.get()));
    }

    /// Whether the budget still holds [`untouched`]'s share held for
    /// `classes` classes of height ([`hold_for`](Self::hold_for)) beside
    /// what the frame has spent: what a build of the frame past its first
    /// is refused without (ruling B46.3, [`Layout::text_bound`]). It fails
    /// where the build's inks would grow the share past what the budget
    /// left, and also where the share does not grow but the build's own
    /// setup — its reshape, side run, inking and bands — took what the
    /// frame has spent past the budget less the share: the ruling's
    /// condition as it reads, `spent + new_reserve > budget`. So a frame
    /// whose budget binds may keep R27's size where, unrefused, it would
    /// have kept a smaller one.
    fn holds_share(&self, classes: usize) -> bool {
        let classes = classes.max(self.classes.get()).max(1);
        self.spent
            .get()
            .saturating_add(untouched_steps(self.glyphs.get(), classes))
            <= self.budget.get()
    }

    /// The share of the budget held back for [`untouched`].
    pub(super) fn reserve(&self) -> usize {
        self.reserve.get()
    }

    /// The samples of the tables counted so far ([`tabled`](Self::tabled)).
    pub(super) fn tables(&self) -> usize {
        self.tables.get()
    }
}

/// The lines a frame's last few [`track`]s laid, by what each was laid
/// from (#309), so a line laid again as it was just laid is read, not
/// laid: a slide measures the line its centering last measured, and the
/// line from its room's start it measured to find it longer than its
/// room. A line is a function of what this keys and of the build's run and
/// band centers alone, and the frame forgets every line at each build.
/// The most recent [`TRACK_MEMO`] are kept, so a long text's lines are
/// not all held at once. A line read so counts the work it is — a search
/// of those kept and a copy, [`TRACK_CALL_STEPS`] — not a track's (ruling
/// B16.1c).
#[derive(Default)]
struct TrackMemo {
    kept: Vec<(TrackKey, Tracked)>,
    /// Where the next line is kept once [`TRACK_MEMO`] are.
    next: usize,
}

/// How many lines a frame's [`TrackMemo`] keeps.
const TRACK_MEMO: usize = 8;

/// What a line [`track`] lays is known by ([`TrackMemo`]): its half, the
/// first glyph of its first cluster and the end of its last, its clusters'
/// count — a run of a build's clusters, which are each its glyphs' — its
/// part's ends, its gap and the frame's offset, each bit for bit.
type TrackKey = (usize, usize, usize, usize, u32, u32, u32, u32);

impl TrackMemo {
    /// The line laid from `key`, if it is one of those kept.
    ///
    /// Cost: O([`TRACK_MEMO`]).
    fn get(&self, key: &TrackKey) -> Option<&Tracked> {
        #[cfg(test)]
        if NO_TRACK_MEMO.with(Cell::get) {
            return None;
        }
        self.kept.iter().find(|(k, _)| k == key).map(|(_, t)| t)
    }

    /// Keep `tracked`, laid from `key`, in place of the oldest kept.
    ///
    /// Cost: a clone of the line.
    fn put(&mut self, key: TrackKey, tracked: &Tracked) {
        if self.kept.len() < TRACK_MEMO {
            self.kept.push((key, tracked.clone()));
        } else {
            self.kept[self.next] = (key, tracked.clone());
            self.next = (self.next + 1) % TRACK_MEMO;
        }
    }

    /// Forget every line: the build's run and band centers have changed.
    fn clear(&mut self) {
        self.kept.clear();
        self.next = 0;
    }
}

/// The lines [`Layout::lay`] has laid in one clearance search.
///
/// Both are short lists searched in order, not hashed (#309): a search
/// lays each line a few dozen times at most — [`CLEAR_ROUNDS`] rounds,
/// each with its backtracks, at two spans — and keeps one warm start for
/// each line at each span.
#[derive(Default)]
struct LayMemo {
    /// By line, part of its half it may cover, span and the frame's
    /// offset (#308), all bit for bit: a round that grows one line's
    /// clearance lays the other where it lay.
    laid: Vec<(LayKey, Line)>,
    /// Each line's last lay at a span, by line and span's bits: its
    /// part's length and its gap, what its next lay's tracking is
    /// warm-started from ([`solve_tracking`], ruling R43) — a round moves
    /// a line's part a little, and its gap with it.
    warm: Vec<((usize, u32), (f32, f32))>,
}

/// What a line laid in a clearance search is known by ([`LayMemo`]): the
/// line, its room's ends, the span and the frame's offset, each bit for
/// bit.
type LayKey = (usize, u32, u32, u32, u32);

impl LayMemo {
    /// The line laid at `key`, if one has been.
    ///
    /// Cost: O(lines laid in the search).
    fn laid(&self, key: &LayKey) -> Option<&Line> {
        self.laid.iter().find(|(k, _)| k == key).map(|(_, line)| line)
    }

    /// Line `i`'s last lay at the span of bits `span`: its part's length
    /// and its gap.
    ///
    /// Cost: O(lines and spans warmed).
    fn warm(&self, i: usize, span: u32) -> Option<(f32, f32)> {
        self.warm.iter().find(|(k, _)| *k == (i, span)).map(|(_, w)| *w)
    }

    /// Remember line `i`'s lay at the span of bits `span` as its warm
    /// start.
    fn warm_with(&mut self, i: usize, span: u32, with: (f32, f32)) {
        match self.warm.iter_mut().find(|(k, _)| *k == (i, span)) {
            Some((_, was)) => *was = with,
            None => self.warm.push(((i, span), with)),
        }
    }
}

/// One clearance search's state ([`Layout::lay_clear`]): the lines it
/// has laid, and how many times a round that would press a line is
/// halved in it.
struct Search {
    memo: LayMemo,
    backtracks: usize,
}

/// What a frame's side ornament wants of the frame's offset (#308): the
/// most its copies, as its last fill laid them, reach toward the outline
/// and away from it ([`Reach`]). A copy's reach is its ink's support
/// along the outline's normal under it, which an offset moves only
/// round a sharp corner outward, where the curve sweeps.
#[derive(Copy, Clone, Debug)]
struct SideWant {
    toward: f32,
    away: f32,
}

impl SideWant {
    /// What it and `other` want together: the most of each.
    fn with(self, other: SideWant) -> SideWant {
        SideWant {
            toward: self.toward.max(other.toward),
            away: self.away.max(other.away),
        }
    }
}

impl<'a> Layout<'a> {
    /// A frame's layout round `halves`, its band curve not yet solved
    /// and anchored by each span's band center `centers`
    /// ([`inked_with_bands`]).
    fn new(halves: &'a Halves, outward: bool, work: Work, centers: Vec<f32>) -> Self {
        Layout {
            halves,
            outward,
            work,
            offset: Cell::new(0.0),
            offset_bound: Cell::new(f32::INFINITY),
            stacked: 0.0,
            centers: std::cell::RefCell::new(centers.into()),
            sides: std::cell::RefCell::new(None),
            sides_crowded: Cell::new(false),
            closed_in: Cell::new(false),
            tracked: std::cell::RefCell::new(TrackMemo::default()),
        }
    }
}

impl Layout<'_> {
    /// The frame's band curve as it stands ([`Layout::offset`]).
    fn band(&self) -> Band {
        Band {
            offset: self.offset.get(),
            centers: self.centers.borrow().clone(),
            stacked: self.stacked,
        }
    }

    /// [`track`] on the frame's band curve, counted against the frame's
    /// budget ([`Work`]): a step a cluster laid ([`track_lays`]) and [`TRACK_CALL_STEPS`], and
    /// its path's reads ([`Work::track_read`]).
    fn track(
        &self,
        walk: &PathWalk<'_>,
        glyphs: &[GlyphMetrics],
        clusters: &[Cluster],
        part: (f32, f32),
        g: f32,
    ) -> Tracked {
        let key = (
            usize::from(std::ptr::eq(walk.path, self.halves.path(1))),
            clusters.first().map_or(0, |c| c.glyphs.start),
            clusters.last().map_or(0, |c| c.glyphs.end),
            clusters.len(),
            part.0.to_bits(),
            part.1.to_bits(),
            g.to_bits(),
            self.offset.get().to_bits(),
        );
        if let Some(tracked) = self.tracked.borrow().get(&key) {
            #[cfg(test)]
            TRACK_HITS.with(|count| count.set(count.get() + 1));
            // A line read, not laid: its search and its copy, the work of a
            // track's call past its clusters (#309, ruling B16.1c).
            self.work.take(TRACK_CALL_STEPS);
            return tracked.clone();
        }
        let lays = track_lays(clusters);
        self.work.take(lays + TRACK_CALL_STEPS);
        let reads = walk.path.reads();
        let tracked = track(walk, glyphs, clusters, part, g, self.band());
        // Its path's reads past the one a cluster its step a cluster
        // weighs (#313, ruling B18.1 §2).
        #[cfg_attr(not(test), allow(unused_variables))]
        let steps = self
            .work
            .track_read(walk.path.reads().saturating_sub(reads).saturating_sub(lays));
        #[cfg(test)]
        {
            let counted = lays + TRACK_CALL_STEPS + steps;
            let edge = counted as i64 - track_steps(lays) as i64;
            TRACK_EDGE.with(|most| most.set(Some(most.get().map_or(edge, |was| was.max(edge)))));
        }
        self.tracked.borrow_mut().put(key, &tracked);
        tracked
    }

    /// Whether the frame has taken its budget ([`Work`]).
    fn spent_all(&self) -> bool {
        self.work.spent_all()
    }

    /// The walk a line on half `k` is tracked along.
    fn walk<'s>(&'s self, k: usize, run: &ShapedRun) -> PathWalk<'s> {
        line_walk(self.halves.path(k), run, self.outward)
    }

    /// How long `clusters` are at gap `g` from their first ink center at
    /// `from` to their last, by arc length along half `k`, on the frame's
    /// band curve.
    fn reach(&self, k: usize, run: &ShapedRun, clusters: &[Cluster], from: f32, g: f32) -> f32 {
        -self
            .track(&self.walk(k, run), &run.glyphs, clusters, (from, from), g)
            .short
    }

    /// The most the offset of the frame's band curve may be either way,
    /// and the classes of height its lines' ink boxes can take as placed,
    /// for a build of `run` whose lines hold `text`'s clusters and whose
    /// side ornament holds `ornament`'s (rulings B46.1, B46.2): read
    /// before any of its lines is laid, from its inks and its outline
    /// alone.
    ///
    /// **The bound, `W`.** An offset an ink wants of the curve is its
    /// reach toward the outline or away from it ([`Reach::of`]): within
    /// [`ink_reach`] of none, as is the side ornament's, and half the
    /// two's difference inward ([`offset_from`]). So whatever the offset
    /// the frame is laid at, the offset it wants is within `W`, the most
    /// any of these inks' reaches is (and [`REACH_SLACK`] for the
    /// normal's length), and so is every offset it settles at, where the
    /// offset it wants is the offset it is laid at: every offset tried is
    /// held to `W` ([`held_offset`]), which no offset the solve could
    /// settle at lies past. Until B46.2 a secant's step could try any
    /// offset, and a line be kept there.
    ///
    /// **The classes.** Each line ink's box is its cluster's ink half
    /// size either side of a center its rise below a point of the curve
    /// (`InkLay::cluster`): a coordinate no further from the origin than
    /// [`band_reach`] of the outline and `W` and the ink's own
    /// [`ink_reach`] ([`placed_reach`]). The classes are those each
    /// cluster's ink can take placed there ([`reachable_classes`]), by
    /// cluster — the boxes [`untouched`] weighs — not by glyph: a base
    /// and its combining mark make one box taller than either.
    ///
    /// Cost: O(clusters · log clusters): a pass over the clusters, and a
    /// sort of their classes' ranges (two to an inked cluster), counted
    /// against the frame's budget as a touch check counts the sort and
    /// sweep of as many boxes ([`weighing_steps`], ruling R46.1).
    fn text_bound<'c>(
        &self,
        run: &ShapedRun,
        text: impl IntoIterator<Item = &'c Cluster>,
        ornament: impl IntoIterator<Item = &'c Cluster>,
    ) -> (f32, usize) {
        let band = self.band();
        let reach = |cluster: &Cluster| {
            cluster.ink.filter(|_| inks(cluster)).map(|ink| {
                (
                    ink,
                    ink_reach(band.anchor(&run.glyphs[cluster.glyphs.start], ink), ink),
                )
            })
        };
        let inked: Vec<(Ink, f64)> = text.into_iter().filter_map(reach).collect();
        let sides: Vec<f64> = ornament.into_iter().filter_map(reach).map(|(_, at)| at).collect();
        self.work
            .take(weighing_steps(inked.len().saturating_add(sides.len())));
        let wants = inked.iter().map(|&(_, at)| at).chain(sides).fold(0.0, f64::max) * (1.0 + REACH_SLACK);
        let bound = f32_above(wants);
        let band_at = band_reach(self.halves.reach, f64::from(bound));
        let classes = reachable_classes(
            inked
                .iter()
                .map(|&(ink, at)| (ink.max - ink.min, Some(placed_reach(band_at, at)))),
        );
        (bound, classes)
    }

    /// The offset the frame's band curve is first laid at (#308): the one
    /// the inks of `lines` (`run`'s clusters, each on its half) would want
    /// were each set at its half's apex, where R27 centers its line
    /// ([`offset_from`]), before any is laid — what the frame's offset is
    /// solved from ([`Layout::lay_clear`]). None with no ink.
    ///
    /// Cost: a path lookup a line, and O(clusters).
    fn estimate<'c>(&self, run: &ShapedRun, lines: impl IntoIterator<Item = (usize, &'c [Cluster])>) -> f32 {
        let band = self.band();
        let mut reaches = Vec::new();
        for (k, clusters) in lines {
            let walk = self.walk(k, run);
            let normal = walk.path.offset_at(self.halves.apexes[k], 0.0).normal;
            let bends = bends_cleared(&walk);
            reaches.extend(
                clusters
                    .iter()
                    .filter(|c| inks(c))
                    .filter_map(|c| match walk.body_of(c) {
                        Body::Inked { ink, .. } => {
                            let rise =
                                0.5 * (ink.min.y + ink.max.y) - band.anchor(&run.glyphs[c.glyphs.start], ink);
                            Some(Reach::of(rise, (ink.max - ink.min) * 0.5, normal, bends))
                        }
                        Body::Boxed { .. } => None,
                    }),
            );
        }
        self.work.walked(reaches.len());
        let offset = offset_from(&reaches, self.outward, None);
        if offset.is_finite() {
            offset
        } else {
            0.0
        }
    }

    /// The offset the frame's inks want, laid as `lines` lie (#308,
    /// ruling B15.1): outward, the least at which every ink of its lines
    /// and its side ornament clears the outline, the frame's gap from what
    /// it frames; inward, its ink band centered on the outline
    /// ([`offset_from`]). The side ornament's share is its last fill's
    /// ([`Layout::sides`]). Not a number with no ink.
    ///
    /// Cost: O(inks), a fold over the reaches their lay found, with no
    /// path lookup: weighed as a touch check weighs its boxes
    /// ([`weighing_steps`]), whose sort and sweep take more a box.
    fn wants(&self, lines: &[Line]) -> f32 {
        let side = *self.sides.borrow();
        let reaches: Vec<Reach> = lines
            .iter()
            .flat_map(|l| l.tracked.reaches.iter().copied())
            .collect();
        self.work.take(weighing_steps(reaches.len()));
        let wanted = offset_from(&reaches, self.outward, side);
        #[cfg(test)]
        note_wants(wanted, self.offset_bound.get());
        wanted
    }

    /// The line of `run` (inked) of `clusters` on half `k`, ready to lay:
    /// `None` when it holds no glyph that is not a space. Its natural
    /// ends are centered on the apex on the frame's band curve as it
    /// stands ([`Layout::centered`]).
    ///
    /// Cost: one [`track`] at the apex and [`CENTER_ROUNDS`] at most, one
    /// on a straight path.
    fn prepare_clusters(
        &self,
        run: &ShapedRun,
        k: usize,
        clusters: Vec<Cluster>,
        cut: bool,
    ) -> Option<Prepared> {
        let (size, natural_gap) = letters_of(&clusters)?;
        let space = clusters
            .iter()
            .filter(|c| c.blank)
            .map(|c| c.advance)
            .fold(0.0_f32, f32::max);
        let (na, long) = self.centered(run, k, &clusters, natural_gap, None);
        Some(Prepared {
            half: k,
            natural: Cell::new((self.offset.get(), na, na + long)),
            clusters,
            size,
            natural_gap,
            space,
            cut,
        })
    }

    /// Line `p`'s natural ends on the frame's band curve as it stands
    /// ([`Prepared::natural`]): where it was centered, or centered again
    /// at the offset the frame's curve has moved to since (#308) — a
    /// curve further off the outline is longer, by how far it moves times
    /// how far the half turns under the line.
    ///
    /// Cost: none at the offset it was centered at; otherwise two
    /// [`track`]s where the line centered at its last offset is near
    /// centered still, [`CENTER_ROUNDS`] at most.
    fn natural(&self, run: &ShapedRun, p: &Prepared) -> (f32, f32) {
        let offset = self.offset.get();
        let (at, na, nb) = p.natural.get();
        if at.to_bits() == offset.to_bits() {
            return (na, nb);
        }
        let (na, long) = self.centered(run, p.half, &p.clusters, p.natural_gap, Some(na));
        p.natural.set((offset, na, na + long));
        (na, na + long)
    }

    /// Where `clusters` start on half `k` at gap `g`, centered on its
    /// apex on the frame's band curve, and how long they are
    /// ([`falsi`]): the arc from the first ink center to the apex equals
    /// the arc from the apex to the last, to [`CENTER_TOLERANCE`].
    /// `from`, where they started centered on the curve at another
    /// offset, warm-starts it.
    ///
    /// Cost: one [`track`] at the apex and [`CENTER_ROUNDS`] at most, one
    /// on a straight path; from `from`, one where it is centered still,
    /// two where the line is near straight, [`CENTER_ROUNDS`] at most.
    fn centered(
        &self,
        run: &ShapedRun,
        k: usize,
        clusters: &[Cluster],
        g: f32,
        from: Option<f32>,
    ) -> (f32, f32) {
        let apex = self.halves.apexes[k];
        let walk = self.walk(k, run);
        let reach = |from: f32| -self.track(&walk, &run.glyphs, clusters, (from, from), g).short;
        // Off-center by `before - after`: positive while the start is too
        // far back. It falls as the start moves on, by about twice as
        // much, the line's length changing only with the bend of the path
        // under it — so the line through the bracket's ends, at the apex
        // less the whole line and at the apex, crosses zero at the
        // straight path's answer, half the line back, and that is the
        // first probe. A miss that is not a number reads as too far back:
        // the start moves on, toward the apex, where the line is no
        // longer than it was.
        let miss = |na: f32| {
            let long = reach(na);
            let m = (apex - na) - (na + long - apex);
            (if m.is_nan() { f32::INFINITY } else { m }, long)
        };
        let tolerance = resolved(CENTER_TOLERANCE, apex);
        let stop = || self.spent_all();
        // From where it was centered: a start moved by half its miss,
        // the straight path's answer, and the two bracketing the root.
        if let Some(was) = from.filter(|was| was.is_finite()) {
            let (m0, l0) = miss(was);
            if m0.abs() <= tolerance {
                return (was, l0);
            }
            let next = was + 0.5 * m0;
            if next.is_finite() {
                let (m1, l1) = miss(next);
                if m1.abs() <= tolerance {
                    return (next, l1);
                }
                let (a, b) = if was < next {
                    ((was, m0, l0), (next, m1, l1))
                } else {
                    ((next, m1, l1), (was, m0, l0))
                };
                if a.1 > 0.0 && b.1 <= 0.0 {
                    return falsi(miss, a, b, tolerance, tolerance, CENTER_ROUNDS, &stop);
                }
            }
        }
        let whole = reach(apex).max(0.0);
        falsi(
            miss,
            (apex - whole, whole, whole),
            (apex, -whole, whole),
            tolerance,
            tolerance,
            CENTER_ROUNDS,
            &stop,
        )
    }

    /// The part of half `half` a line may cover with `clear` kept at
    /// each junction (top-left, bottom-right): `(lo, hi)`, never
    /// inverted and never off the half. Clearances that together pass
    /// the whole half meet where they divide it in their ratio
    /// ([`share`]): the line is then a point, pressed.
    fn room(&self, half: usize, clear: [f32; 2]) -> (f32, f32) {
        let (ja, jb) = self.halves.junctions[half];
        let (lo, hi) = (ja + clear[0], jb - clear[1]);
        if lo <= hi {
            (lo, hi)
        } else {
            let mid = ja + (jb - ja) * share(clear[0], clear[1]);
            (mid, mid)
        }
    }

    /// The natural line `p` slid clear of the clearance, at its font's
    /// own gap, within `(lo, hi)` when that holds it: slid on from the
    /// top-left clearance, slid back from the bottom-right one. A line
    /// longer than `hi − lo` at its gap starts at `lo` and ends at `hi`.
    /// It is measured on the frame's band curve as it stands.
    ///
    /// **A step in the line's end** (#308, ruling B15.3). Round a tight
    /// bend a letter crossing it moves the line's end by a jump as the
    /// start moves by an ulp, and no start ends the line within the
    /// tolerance of `hi`: the secant then circles the jump in starts a
    /// few ulps apart. Once the starts tried bracket `hi` — one whose line
    /// ends short of it, one whose ends past — within [`SLIDE_ULPS`] ulps
    /// of the start, and the end moves across them by more than a line
    /// that moves with its start nearly one for one could (twice the
    /// bracket and the tolerance), the slide stops at the start whose line
    /// ends short of `hi`: within its room.
    fn slid(&self, run: &ShapedRun, p: &Prepared, (lo, hi): (f32, f32)) -> (f32, f32) {
        let reach = |from: f32| {
            #[cfg(test)]
            SLIDE_TRACKS.with(|count| count.set(count.get() + 1));
            self.reach(p.half, run, &p.clusters, from, p.natural_gap)
        };
        let (mut na, mut nb) = self.natural(run, p);
        if na < lo {
            na = lo;
            nb = lo + reach(lo);
        }
        if nb > hi {
            // The start whose line ends at `hi`: where the miss, the
            // line's end past `hi`, is zero. It moves with the start
            // nearly one for one, bent only by the path under the line,
            // so each probe is where the line through the last two
            // crosses zero (ruling R38.3) — the first, the start the
            // line's length from `hi` gives.
            let mut long = reach(na);
            let mut last: Option<(f32, f32)> = None;
            let mut next = hi - long;
            let tolerance = resolved(SLIDE_TOLERANCE, hi);
            // The nearest starts tried whose lines end short of `hi` and
            // past it: each its start, its line's length and its miss.
            let mut short: Option<(f32, f32, f32)> = None;
            let mut past: Option<(f32, f32, f32)> = None;
            for _ in 0..SLIDE_ROUNDS {
                if self.spent_all() {
                    break;
                }
                na = next;
                long = reach(na);
                let miss = na + long - hi;
                if miss.abs() <= tolerance {
                    break;
                }
                if miss < 0.0 {
                    if short.is_none_or(|(at, _, _)| na > at) {
                        short = Some((na, long, miss));
                    }
                } else if miss > 0.0 && past.is_none_or(|(at, _, _)| na < at) {
                    past = Some((na, long, miss));
                }
                if let (Some((a, la, ma)), Some((b, _, mb))) = (short, past) {
                    if steps_between((a, ma), (b, mb), tolerance) {
                        (na, long) = (a, la);
                        break;
                    }
                }
                let secant = last.map(|(at, was)| na - miss * (na - at) / (miss - was));
                next = match secant {
                    Some(x) if x.is_finite() => x,
                    _ => hi - long,
                };
                if next == na {
                    break;
                }
                // A start before `lo`: the line from `lo` ends past `hi`
                // too, it is longer than the room and starts at `lo` —
                // where a slide that chased the start below it, round a
                // sharp corner whose letters move by a jump as the start
                // moves, once took all its rounds (#308).
                if next < lo {
                    let from_lo = reach(lo);
                    if lo + from_lo >= hi {
                        (na, long) = (lo, from_lo);
                        break;
                    }
                }
                last = Some((na, miss));
            }
            if na < lo {
                na = lo;
                long = reach(lo);
            }
            nb = (na + long).min(hi);
        }
        (na, nb)
    }

    /// The lines of `run` (inked), each moved by `span` from its natural
    /// place (slid clear of the clearance, [`slid`](Self::slid)) to its
    /// whole half less its `clear` (top-left, bottom-right), by arc length at
    /// each end (ruling R33), and laid at the gap that centers its end
    /// inks on its part's ends, every ink anchored on the frame's band
    /// curve as it stands (#308).
    ///
    /// A line laid before in this search with the same part, span and
    /// offset is read from `memo`: the line laid then. A line laid afresh has
    /// its tracking warm-started from its last lay at the span.
    fn lay(
        &self,
        run: &ShapedRun,
        lines: &[Prepared],
        clear: Clear,
        span: f32,
        memo: &mut LayMemo,
    ) -> Vec<Line> {
        lines
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let room = self.room(p.half, clear[p.half]);
                let key = (
                    i,
                    room.0.to_bits(),
                    room.1.to_bits(),
                    span.to_bits(),
                    self.offset.get().to_bits(),
                );
                if let Some(line) = memo.laid(&key) {
                    return line.clone();
                }
                let warm = memo.warm(i, span.to_bits());
                let line = self.lay_one(run, p, room, span, warm);
                if line.tracks && !line.pressed {
                    memo.warm_with(i, span.to_bits(), (line.part.1 - line.part.0, line.gap));
                }
                memo.laid.push((key, line.clone()));
                line
            })
            .collect()
    }

    /// [`lay`](Self::lay)'s line `p` over `(lo, hi)`, its tracking
    /// warm-started from `warm` — the part's length and the gap of the
    /// line's last lay at this span — when there is one.
    fn lay_one(
        &self,
        run: &ShapedRun,
        p: &Prepared,
        (lo, hi): (f32, f32),
        span: f32,
        warm: Option<(f32, f32)>,
    ) -> Line {
        let walk = self.walk(p.half, run);
        let (na, nb) = self.slid(run, p, (lo, hi));
        // `lo ≤ na` and `nb ≤ hi` after the slide, so each end
        // moves only outward as the span grows.
        let sa = na + (lo - na) * span;
        let sb = nb + (hi - nb) * span;
        // A line of one letter has no gap to track: it sits at
        // its font's gap, centered on its part.
        let (letters, steps) = gaps_of(&p.clusters);
        let (gap, tracked) = if letters < 2 {
            let mid = sa.midpoint(sb);
            let gap = p.natural_gap;
            (gap, self.track(&walk, &run.glyphs, &p.clusters, (mid, mid), gap))
        } else {
            let (gap, tracked) = solve_tracking(
                |g| self.track(&walk, &run.glyphs, &p.clusters, (sa, sb), g),
                |tracked| tracked.short,
                steps,
                sb,
                // The last gap moved by the part's change in length,
                // shared among the gaps, as on a straight path.
                warm.map(|(long, gap)| gap + ((sb - sa) - long) / steps.max(1) as f32),
                &|| self.spent_all(),
            );
            if gap < p.natural_gap - GAP_TOLERANCE {
                // A part its line fits at its font's gap is not one that
                // presses it, where the slide that set it fell short of
                // its end round a bend (ruling R35.2), or the solve came
                // to rest below the font's gap by no more than the line's
                // precision: it is laid at the font's gap from its start.
                let natural = self.track(&walk, &run.glyphs, &p.clusters, (sa, sb), p.natural_gap);
                if natural.short >= -line_tolerance(steps, sb) {
                    (p.natural_gap, natural)
                } else {
                    (gap, tracked)
                }
            } else {
                (gap, tracked)
            }
        };
        Line {
            half: p.half,
            normals: self.normals(p.half, &tracked, (sa, sb)),
            retreats: retreats(self.halves.path(p.half), (sa, sb)),
            tracked,
            gap,
            word: (p.space > 0.0).then_some(p.space + 2.0 * gap),
            part: (sa, sb),
            room: (lo, hi),
            size: p.size,
            pressed: letters >= 2 && gap < p.natural_gap - GAP_TOLERANCE,
            tracks: letters >= 2,
            steps,
            // The room the part leaves, and what its gaps hold past the
            // font's own, measured where the line lies: on a bend an
            // upright letter takes more of the path than at the apex.
            slack: if letters >= 2 {
                ((hi - lo) - (sb - sa) + steps as f32 * (gap - p.natural_gap)).max(0.0)
            } else {
                f32::INFINITY
            },
        }
    }

    /// The outward normal of the outline under each end ink of a line
    /// `tracked` on half `k` over `part`, first then last: the normal its
    /// anchor is offset along ([`Set::normal`], #308), which is the
    /// outline's at the point nearest the anchor — an offset curve's
    /// points lie along the normals of the points they are offset from.
    /// Past a sharp corner, where the outline has no one normal, the way
    /// from the corner to the anchor, as the band curve sweeps round it: an end set round a corner off the end of a side
    /// faces between the two sides, where the side after the corner's
    /// normal would face it the other side's way (a frame round a 10:1
    /// rectangle once took a junction so for lines stacked across it). A
    /// line with no ink takes the normals at its part's ends. Found once
    /// a line is laid ([`Line::normals`]).
    ///
    /// Cost: none, as the lay found them; two path lookups for a line
    /// with no ink.
    fn normals(&self, k: usize, tracked: &Tracked, part: (f32, f32)) -> [Vec2; 2] {
        let path = self.halves.path(k);
        let normal = |s: f32| path.outward(path.at(s).1);
        match tracked.normals {
            Some((first, last)) => [first, last],
            None => [normal(part.0), normal(part.1)],
        }
    }

    /// How far apart the lines' end inks are at each junction (top-left,
    /// bottom-right), box to box, how far apart they must be — two of the lines' mean
    /// word gap (ruling R33.1), over the lines that have one: a line of
    /// one word has no word gap to count, the span stretching its letter
    /// gaps alone; with no word gap on any line, two of a line's letter
    /// gaps stand for one; and for two end inks whose outward normals
    /// turn more than 135° apart, lines stacked across a thin outline
    /// rather than lines meeting, only not to touch (ruling R35.1) — and,
    /// for each line, how much drawing its
    /// end back at that junction parts the two: how much further apart
    /// their boxes are once its end box has moved the way its end moves
    /// as its clearance grows, by the break owed where lines meet, as a
    /// share of that — 1 drawn straight away, none drawn across, short of
    /// none drawn toward the other. Round a thin outline's tip, or a sharp
    /// corner its band curve turns at with no offset, two end boxes lie
    /// side by side where the line through their centers says they lie
    /// end to end, and the cosine between the way an end moves and the way
    /// away from the other's center reads drawing back as parting them
    /// where it parts nothing (#308). A single line is measured against the junction point
    /// on the frame's band curve, owing half that.
    fn apart(&self, lines: &[Line]) -> Junctions {
        let words: Vec<f32> = lines.iter().filter_map(|l| l.word).collect();
        let word = if words.is_empty() {
            lines.iter().map(|l| 2.0 * l.gap).sum::<f32>() / lines.len().max(1) as f32
        } else {
            words.iter().sum::<f32>() / words.len() as f32
        };
        // Which way line `l`'s end at junction `j` moves as its
        // clearance there grows: on along its half at the top-left, back
        // at the bottom-right.
        let retreat = |l: &Line, j: usize| l.retreats[j];
        // Ends that touch have no way apart to measure against: each
        // line's drawing back parts them, as at the junction itself.
        // How far drawing back is measured over: the break owed where
        // the lines meet.
        let probe = (JUNCTION_WORD_GAPS * word).max(TOUCH);
        let helps = |l: &Line, j: usize, own: (Vec2, Vec2), other: (Vec2, Vec2)| {
            let apart = box_gap(own, other);
            if !l.tracks {
                0.0
            } else if apart > 0.0 {
                let moved = retreat(l, j) * probe;
                let drawn = box_gap((own.0 + moved, own.1 + moved), other);
                if drawn.is_finite() {
                    (drawn - apart) / probe
                } else {
                    0.0
                }
            } else {
                1.0
            }
        };
        let mut out = Junctions {
            apart: [f32::INFINITY; 2],
            depth: [f32::INFINITY; 2],
            want: [0.0; 2],
            helps: [[0.0; 2]; 2],
        };
        match lines {
            [one, two, ..] => {
                out.want = [JUNCTION_WORD_GAPS * word; 2];
                if let (Some((a1, b1)), Some((a2, b2))) = (one.tracked.ends, two.tracked.ends) {
                    for (j, (e1, e2)) in [(a1, a2), (b1, b2)].into_iter().enumerate() {
                        if one.normals[j].dot(two.normals[j]) < STACKED {
                            out.want[j] = TOUCH;
                        }
                        out.apart[j] = box_gap(e1, e2);
                        out.depth[j] = separation(e1, e2);
                        out.helps[one.half][j] = helps(one, j, e1, e2);
                        out.helps[two.half][j] = helps(two, j, e2, e1);
                    }
                }
            }
            [one] => {
                out.want = [0.5 * JUNCTION_WORD_GAPS * word; 2];
                // The junction on the frame's band curve (#308).
                let path = self.halves.path(one.half);
                let (ja, jb) = self.halves.junctions[one.half];
                let offset = self.offset.get();
                let points = [path.offset_at(ja, offset).point, path.offset_at(jb, offset).point];
                if let Some((a, b)) = one.tracked.ends {
                    for (j, (e, p)) in [(a, points[0]), (b, points[1])].into_iter().enumerate() {
                        out.apart[j] = box_gap(e, (p, p));
                        out.depth[j] = separation(e, (p, p));
                        out.helps[one.half][j] = helps(one, j, e, (p, p));
                    }
                }
            }
            [] => {}
        }
        out
    }
}

/// Each junction's measure ([`Layout::apart`]): its lines' end inks'
/// distance, the distance wanted, and how much each half's line parts
/// them by drawing back.
struct Junctions {
    apart: [f32; 2],
    /// [`apart`](Self::apart) where the inks are apart, and how deep
    /// they overlap, as a negative, where they do ([`separation`]): what
    /// a round's step is measured from, so that two inks drawn out of an
    /// overlap are short by its depth too, and show it (ruling R43).
    depth: [f32; 2],
    want: [f32; 2],
    /// `[half][junction]`.
    helps: [[f32; 2]; 2],
}

/// The clearance each half's line keeps from each junction, by arc
/// length: `[half][junction]`, top-left then bottom-right.
type Clear = [[f32; 2]; 2];

/// An ink box on the canvas, `(min, max)`.
type InkBox = (Vec2, Vec2);
/// A frame's side ornament as laid round a junction (ruling R33.1): the
/// walk it is laid along — the first half's path, each copy's inks
/// anchored at their own centers on the frame's band curve, where the
/// text's band lies (#308, ruling B15.1) — and one copy's clusters.
struct SideOrnament<'a> {
    walk: PathWalk<'a>,
    /// The frame's band curve as it stood when the ornament was taken.
    band: Band,
    glyphs: &'a [GlyphMetrics],
    clusters: Vec<Cluster>,
    /// The frame's work, which its lays count against (rulings R44.2,
    /// R44.3).
    work: &'a Work,
    /// The ink boxes the touch check of the arc being laid weighs besides
    /// its own copies: the text's and the copies already laid.
    base: Cell<usize>,
    /// The ink boxes of one copy: one an inked cluster, set where the lay
    /// sets it (#362).
    per_copy: usize,
    /// The ink sizes of one copy's inked clusters as shaped, and how far
    /// from the origin a coordinate any of them is placed from lies at
    /// most ([`placed_reach`]); and the classes of height the touch check
    /// of the arc being laid holds at most: the text's and those these
    /// reach placed (rulings R51.2, B46.1).
    sizes: Vec<Vec2>,
    reach: f64,
    classes: Cell<usize>,
}

impl<'a> SideOrnament<'a> {
    /// The side ornament of `run` (inked) over `range`, laid round the
    /// halves of `layout` on its band curve as it stands.
    fn new(layout: &'a Layout<'_>, run: &'a ShapedRun, range: Range<usize>) -> SideOrnament<'a> {
        let band = layout.band();
        let mut clusters = clusters_of(&run.glyphs, range);
        // One with a word of the other direction than its text's (#430)
        // is laid as on the level, wherever a copy comes.
        let nested: Vec<(u8, bool)> = clusters.iter().map(|c| (c.turn, c.blank)).collect();
        if let Some(order) = leftward::reordered(&nested) {
            clusters = order.into_iter().map(|at| clusters[at].clone()).collect();
        }
        SideOrnament {
            walk: line_walk(layout.halves.path(0), run, layout.outward),
            reach: placed_reach(
                band_reach(layout.halves.reach, f64::from(band.offset)),
                side_ink_reach(&band, run, &clusters),
            ),
            band,
            glyphs: &run.glyphs,
            per_copy: clusters.iter().filter(|c| inks(c)).count(),
            sizes: clusters
                .iter()
                .filter(|c| inks(c))
                .filter_map(|c| c.ink.map(|ink| ink.max - ink.min))
                .collect(),
            clusters,
            work: &layout.work,
            base: Cell::new(0),
            classes: Cell::new(0),
        }
    }

    /// Weigh the touch checks of its arcs as holding the classes of
    /// height of `text`, the text's ink boxes as placed, and the classes
    /// its own copies' glyphs can take, placed where the frame lies
    /// ([`reachable_classes`]; rulings R51.2, B46.1).
    fn beside(&self, text: &[InkBox]) {
        let placed = text.iter().map(|(min, max)| (*max - *min, None));
        let shaped = self.sizes.iter().map(|&size| (size, Some(self.reach)));
        self.classes.set(reachable_classes(placed.chain(shaped)));
        let looks = self.work.looks.get();
        self.work.looks.set(Looks {
            reserved: looks.reserved.max(self.classes.get()),
            ..looks
        });
    }

    /// Whether the frame can afford a copy of the arc being laid, in a lay
    /// of `copies` copies, and the touch check of those after (rulings
    /// R48.2, R51.2; #313): the copy's glyph steps at the most it may take
    /// ([`copy_steps`](Self::copy_steps)), and the check's at
    /// [`touch_looks`] looks a box of the classes of height it holds
    /// ([`check_steps`]), held back from what the budget has left. Read
    /// before each copy a lay lays, so no lay of a side's copies takes the
    /// frame past what its budget leaves for the check of them.
    fn affords(&self, copies: usize) -> bool {
        let boxes = self
            .base
            .get()
            .saturating_add(copies.saturating_mul(self.per_copy));
        self.work
            .affords(check_steps(boxes, self.classes.get()).saturating_add(self.copy_steps()))
    }

    /// The most glyph steps the lay of one copy counts (#313): a step a
    /// cluster ([`count`](Self::count)), and its path's reads,
    /// [`SIDE_CLUSTER_READS`] a cluster at the most, [`SIDE_READS_A_STEP`]
    /// to a step ([`Work::read`]). A model lay's copy counts no more: what
    /// its clusters bring the lay's to at [`MODEL_CLUSTERS_A_STEP`] a step
    /// rounded up, at most a step a cluster ([`modeled`](Self::modeled)),
    /// and its reads.
    fn copy_steps(&self) -> usize {
        let clusters = self.clusters.len().max(1);
        clusters.saturating_add(side_read_steps(clusters.saturating_mul(SIDE_CLUSTER_READS)))
    }

    /// Count `copies` copies laid against the frame's glyph steps: a step
    /// a cluster, past its reads ([`read_since`](Self::read_since)).
    fn count(&self, copies: usize) {
        self.work.side(copies.saturating_mul(self.clusters.len().max(1)));
    }

    /// Count a model lay's copies against the frame's glyph steps
    /// ([`InkLay::modeled`]), the lay having laid `was` copies and now
    /// `now`: the steps its clusters bring it to at
    /// [`MODEL_CLUSTERS_A_STEP`] clusters a step, rounded up once over the
    /// lay — so that a lay of `n` copies counts `n` copies' clusters over
    /// [`MODEL_CLUSTERS_A_STEP`], rounded up, whichever copies its budget
    /// lets it lay — past its reads ([`read_since`](Self::read_since)).
    fn modeled(&self, was: usize, now: usize) -> usize {
        let clusters = |copies: usize| copies.saturating_mul(self.clusters.len().max(1));
        let steps =
            clusters(now).div_ceil(MODEL_CLUSTERS_A_STEP) - clusters(was).div_ceil(MODEL_CLUSTERS_A_STEP);
        self.work.side(steps);
        steps
    }

    /// Note in a test that a lay of the arc's copies, bringing it to
    /// `copies`, is counted (#313): how near it left the frame to what its
    /// budget holds for their touch check (`SIDE_EDGE`) — never past it,
    /// which is what [`affords`](Self::affords) holds the lay back for.
    #[cfg_attr(not(test), allow(unused_variables))]
    fn laid(&self, copies: usize) {
        #[cfg(test)]
        {
            let boxes = self
                .base
                .get()
                .saturating_add(copies.saturating_mul(self.per_copy));
            let work = self.work;
            let held = work
                .spent
                .get()
                .saturating_add(work.reserve.get())
                .saturating_add(check_steps(boxes, self.classes.get()));
            let edge = i64::try_from(held).unwrap_or(i64::MAX)
                - i64::try_from(work.budget.get()).unwrap_or(i64::MAX);
            SIDE_EDGE.with(|most| most.set(Some(most.get().map_or(edge, |was| was.max(edge)))));
        }
    }

    /// Count the path reads its walk's path has taken since it had `from`
    /// ([`ArcPath::reads`]) against the frame's glyph steps (#313,
    /// [`Work::read`]): what a lay of its copies, or the setting of an
    /// arc's first end, read.
    fn read_since(&self, from: usize) {
        self.work.read(self.walk.path.reads().saturating_sub(from));
    }

    /// Whether the frame can afford an arc of this side, its first end's
    /// anchor read on the band curve ([`ARC_READS`]), and a lay of one
    /// copy along it and its touch check (#313): what is read before an
    /// arc is taken, so that taking it and laying a copy never takes the
    /// frame past what its budget leaves for the check of the copy — as
    /// [`affords`](Self::affords) holds a lay back, whether the copy is
    /// then checked or only measured.
    fn affords_arc(&self) -> bool {
        let boxes = self.base.get().saturating_add(self.per_copy);
        self.work.affords(
            side_read_steps(ARC_READS)
                .saturating_add(check_steps(boxes, self.classes.get()))
                .saturating_add(self.copy_steps()),
        )
    }

    /// The arc of this side between two text inks, `None` without an
    /// ink in the ornament. Its first end's anchor read on the band curve
    /// is counted (#313); a caller reads [`affords_arc`](Self::affords_arc)
    /// first.
    fn arc(&self, from: ArcEnd, to: ArcEnd) -> Option<SideArc<'_>> {
        let reads = self.walk.path.reads();
        let arc = SideArc::new(self, from, to);
        self.read_since(reads);
        // In a test: how near what it held back for, a copy's lay and its
        // touch check, the arc's read left the frame (`ARC_EDGE`).
        #[cfg(test)]
        {
            let boxes = self.base.get().saturating_add(self.per_copy);
            let work = self.work;
            let held = work
                .spent
                .get()
                .saturating_add(work.reserve.get())
                .saturating_add(check_steps(boxes, self.classes.get()))
                .saturating_add(self.copy_steps());
            let edge = i64::try_from(held).unwrap_or(i64::MAX)
                - i64::try_from(work.budget.get()).unwrap_or(i64::MAX);
            ARC_EDGE.with(|most| most.set(Some(most.get().map_or(edge, |was| was.max(edge)))));
            ARCS.with(|count| count.set(count.get() + 1));
        }
        arc
    }

    /// Lay `cluster` onto `lay` at `gap`, as [`InkLay::cluster`] does: in a
    /// test, noting the most path reads one cluster of a side's lay takes
    /// (`MOST_SIDE_CLUSTER_READS`).
    fn lay_cluster(&self, lay: &mut InkLay<'_>, cluster: &Cluster, gap: f32) {
        #[cfg(test)]
        let before = self.walk.path.reads();
        lay.cluster(cluster, gap);
        #[cfg(test)]
        {
            let took = self.walk.path.reads() - before;
            MOST_SIDE_CLUSTER_READS.with(|most| most.set(most.get().max(took)));
        }
    }

    /// About how long one copy and its two joins are along a path:
    /// what a junction's clearance grows by while it holds none.
    fn room(&self) -> f32 {
        let advance: f32 = self.clusters.iter().map(|c| c.advance).sum();
        let floor = self.arc_floor().unwrap_or(0.0);
        advance + 2.0 * floor
    }

    /// How far across one copy's inks reach at most, either way: the
    /// largest extent of [`sizes`](Self::sizes), none with no ink.
    fn extent(&self) -> f32 {
        self.sizes
            .iter()
            .map(|size| size.max_element())
            .fold(0.0, f32::max)
    }

    /// The least gap a copy is laid at: its first ink's side bearings,
    /// never less than [`JOIN_FLOOR`].
    fn arc_floor(&self) -> Option<f32> {
        let (advance, ink) = self
            .clusters
            .iter()
            .find(|c| inks(c))
            .and_then(|c| c.ink.map(|i| (c.advance, i)))?;
        Some((advance - (ink.max.x - ink.min.x)).max(JOIN_FLOOR))
    }
}

/// The arc of a side between the text ink it starts past (`from`) and
/// the one it ends before (`to`), along the side's path.
struct SideArc<'s> {
    side: &'s SideOrnament<'s>,
    /// The text ink the arc starts past, as the pairwise rule sets the
    /// first copy from it.
    start: Set,
    to: (Vec2, Vec2),
    /// The least gap a copy is laid at: the ornament's
    /// ([`SideOrnament::arc_floor`]), and no less than holds the first copy
    /// apart from the text ink it starts past ([`held_apart`], #362).
    floor: f32,
    /// Where `from`'s and `to`'s centers lie along the path, `cb` past
    /// `ca`.
    ca: f32,
    cb: f32,
    /// Whether a search of the arc stopped because the frame
    /// could not afford more (ruling R48.2).
    stopped: Cell<bool>,
    /// What the copies its fill kept want of the frame's offset (#308).
    reached: Cell<Option<SideWant>>,
}

impl<'s> SideArc<'s> {
    fn new(side: &'s SideOrnament<'s>, (from, ca): ArcEnd, (to, near_b): ArcEnd) -> Option<Self> {
        side.clusters.iter().find(|c| inks(c))?;
        let path = side.walk.path;
        // Each end ink's anchor lies on the band curve where it is set
        // along the path, the outline's point nearest it (#308).
        let cb = unwrap(near_b, ca, path.length());
        let (on, at) = path.offset_in(ca, side.band.offset);
        Some(SideArc {
            side,
            start: Set {
                at: middle(from),
                half: 0.5 * (from.1 - from.0),
                on: on.point,
                bend: Bending::Read(at),
                center: ca,
                moves: on.moves,
                normal: on.normal,
            },
            to,
            floor: side.arc_floor()?.max(held_apart(from, side.extent())),
            ca,
            cb,
            stopped: Cell::new(false),
            reached: Cell::new(None),
        })
    }

    /// `n` copies laid at `gap` by the pairwise rule ([`InkLay`]): the
    /// first ink `gap` from `from`'s, each next ink `gap` from the last, a
    /// space owing its advance and `gap` more. Returns the lay, how far the
    /// last ink is from `to` and where along the path its center lies, and
    /// whether it laid all `n`: before each copy it reads whether the frame
    /// can afford it and the touch check of the `n` ([`SideOrnament::affords`],
    /// #313), and stops before one it cannot — a lay so stopped is no
    /// answer, and stops the arc's search. Each copy counts a step a cluster
    /// and its path's reads.
    ///
    /// Cost: an [`InkLay::set_at`] or a few a glyph.
    fn lay(&self, n: usize, gap: f32) -> (InkLay<'_>, (f32, f32), bool) {
        let mut lay = self.begun(gap);
        let mut whole = true;
        for _ in 0..n {
            if !self.side.affords(n) {
                self.stopped.set(true);
                whole = false;
                break;
            }
            let reads = self.side.walk.path.reads();
            for cluster in &self.side.clusters {
                self.side.lay_cluster(&mut lay, cluster, gap);
            }
            self.side.count(1);
            self.side.read_since(reads);
            self.side.laid(n);
        }
        let end = self.end_of(&lay);
        (lay, end, whole)
    }

    /// A lay of copies at `gap` begun past the text ink the arc starts
    /// from, on the frame's band curve.
    fn begun(&self, gap: f32) -> InkLay<'_> {
        #[cfg_attr(not(test), allow(unused_mut))]
        let mut lay = InkLay::new(
            &self.side.walk,
            self.side.glyphs,
            self.ca,
            gap,
            self.side.band.clone(),
        )
        .after(self.start);
        #[cfg(test)]
        {
            lay.side = true;
        }
        lay
    }

    /// How far the last ink `lay` set is from `to`, and where along the
    /// path its center lies.
    fn end_of(&self, lay: &InkLay<'_>) -> (f32, f32) {
        lay.last
            .map(|l| (box_gap((l.at - l.half, l.at + l.half), self.to), l.center))
            .unwrap_or((f32::INFINITY, self.ca))
    }

    /// Whether `n` copies at `gap` fit: the last ink's center short of
    /// `to`'s and its ink at least `gap` from `to`'s. A miss that is not
    /// a number does not fit.
    fn fits(&self, n: usize, gap: f32) -> bool {
        let (_, (end, at), whole) = self.lay(n, gap);
        whole && at < self.cb && end >= gap
    }

    /// How much room `n` copies laid by `lay` leave: how far the last
    /// ink is from `to`'s past the gap — at least none where they fit
    /// ([`fits`](Self::fits)) — or, its center past `to`'s, as far past
    /// as that and the gap, a negative. A room that is not a number is
    /// none at all.
    fn room_of(&self, lay: &InkLay<'_>, gap: f32) -> f32 {
        let (end, at) = self.end_of(lay);
        let v = if at < self.cb {
            end - gap
        } else {
            -(gap + (at - self.cb))
        };
        if v.is_nan() {
            f32::NEG_INFINITY
        } else {
            v
        }
    }

    /// Copies laid at the floor's gap, one after another, up to `most` or
    /// the first that does not fit: what they place, and for each `k`
    /// copies that fit the room they leave and how many glyphs they
    /// place. Copies are laid in a row, each set on from the last, so the
    /// first `k` of any row are `k` copies laid on their own: this one lay
    /// tells every copy count's room at the floor (ruling R44.3). `None`
    /// when the frame cannot afford the row: before each copy it must
    /// afford its lay, and the copies' touch check
    /// ([`SideOrnament::affords`], rulings R47.2, R48.2; #313).
    ///
    /// Cost: one lay of the copies that fit and the one that does not.
    fn floor_row(&self, most: usize) -> Option<FloorRow> {
        let gap = self.floor;
        let mut lay = self.begun(gap);
        let mut rooms = Vec::new();
        while rooms.len() < most.min(MAX_SIDE_COPIES) {
            if !self.side.affords(rooms.len() + 1) {
                return None;
            }
            let reads = self.side.walk.path.reads();
            for cluster in &self.side.clusters {
                self.side.lay_cluster(&mut lay, cluster, gap);
            }
            self.side.count(1);
            self.side.read_since(reads);
            self.side.laid(rooms.len() + 1);
            let room = self.room_of(&lay, gap);
            if room.is_nan() || room < 0.0 {
                break;
            }
            rooms.push((room, lay.out.len(), lay.reaches.len()));
        }
        Some((
            Copies {
                glyphs: lay.out,
                boxes: lay.boxes,
                reaches: lay.reaches,
            },
            rooms,
        ))
    }

    /// How many gaps `n` copies have: one before each ink of every copy,
    /// and the join to `to`.
    fn gaps(&self, n: usize) -> f32 {
        let inked = self.side.clusters.iter().filter(|c| inks(c)).count().max(1);
        (n * inked + 1) as f32
    }

    /// The gap at which `n` copies would fill the arc were its path
    /// straight, from the room `room` they leave at the floor: the room
    /// shared among their gaps.
    fn straight(&self, n: usize, room: f32) -> f32 {
        self.floor + room / self.gaps(n)
    }

    /// The widest gap at which `n` copies fit with every gap and both
    /// joins equal, to [`SIDE_PRECISION`], and the copies laid at it,
    /// given the room `at_floor` they leave at the floor and what they
    /// place there ([`floor_row`](Self::floor_row)): where the last copy's
    /// ink is the gap from `to`'s. That room falls with the gap by about
    /// its gaps' count a point — one before each ink of every copy, and
    /// the join to `to` — bent only by the path, so it is solved as a
    /// line's tracking is (ruling R44.3, [`solve_tracking`]): from the gap
    /// solved on model lays ([`model_gap`](Self::model_gap); #309, ruling
    /// B16.2d), taken where the copies laid from the path at it land within
    /// the tolerance — where the band curve's forms are the curve, they
    /// do — or else from the straight path's root
    /// ([`straight`](Self::straight)), widened until it brackets the root,
    /// and closed by [`falsi`]. A copy past `to`'s center reads as past the
    /// end. The frame's budget spent, the widest gap found to fit so far.
    ///
    /// Cost: [`model_gap`](Self::model_gap)'s, a lay of `n` copies where
    /// it holds, else one a widening and [`falsi`]'s, at most
    /// [`SIDE_ROUNDS`]; none at all where the floor is the answer.
    fn solve(&self, n: usize, at_floor: f32, floor_out: Copies) -> (f32, Copies, bool) {
        let gaps = self.gaps(n);
        // As precise as the copies' inks are set: each to within the
        // pairwise rule's tolerance, as a line's end is ([`line_tolerance`]).
        let tolerance = resolved(SIDE_PRECISION, self.cb).max(gaps * INK_TOLERANCE);
        if at_floor <= tolerance {
            return (self.floor, floor_out, true);
        }
        // Each probe's gap and how far it misses, so that the answer is
        // known to hold the equal-gap rule or not.
        let probes: std::cell::RefCell<Vec<(f32, f32)>> = std::cell::RefCell::new(Vec::new());
        // The room each lay leaves, as `falsi` reads it
        // (`solved_room`).
        // A lay its budget stopped is no answer: far short, so that it is
        // never taken, and the search, reading its budget, stops.
        let room = |gap: f32| {
            let (lay, _, whole) = self.lay(n, gap);
            let v = if whole {
                self.solved_room(&lay, gap, tolerance)
            } else {
                f32::NEG_INFINITY
            };
            probes.borrow_mut().push((gap, v));
            (
                v,
                Copies {
                    glyphs: lay.out,
                    boxes: lay.boxes,
                    reaches: lay.reaches,
                },
            )
        };
        // The frame cannot afford a copy and the touch check of `n`: the
        // search stops (ruling R48.2; #313).
        let stop = || {
            let stopped = !self.side.affords(n);
            if stopped {
                self.stopped.set(true);
            }
            stopped
        };
        let mut low = (self.floor, at_floor, floor_out);
        // The gap solved on model lays first (#309, ruling B16.2d): each
        // copy set where the band curve's form puts it, so that where the
        // forms are the curve, the copies laid from the path at that gap
        // fill the arc, laid once. Else the straight path's root, a hair
        // past it — as the iterative rule alone starts — and past it a
        // hair further each widening, so that a probe brackets the root a
        // bend moved.
        let straight = self.straight(n, at_floor);
        let layer = layer_on();
        let mut modeled = layer
            .then(|| self.model_gap(n, (straight, at_floor), tolerance, &stop))
            .flatten();
        let mut g = modeled.unwrap_or(straight);
        let mut first = true;
        if !layer {
            g = straight + (at_floor / gaps) * 1e-3 + f32::MIN_POSITIVE;
            first = false;
        }
        for _ in 0..TRACK_DOUBLINGS {
            if !g.is_finite() || stop() {
                break;
            }
            let (v, out) = room(g);
            if std::mem::take(&mut first) && v.abs() <= tolerance {
                return (g, out, true);
            }
            if v < 0.0 {
                let (gap, out) = falsi(
                    room,
                    low,
                    (g, v, out),
                    tolerance,
                    tolerance / gaps,
                    SIDE_ROUNDS,
                    &stop,
                );
                let exact = probes
                    .borrow()
                    .iter()
                    .any(|&(at, v)| at.to_bits() == gap.to_bits() && v.abs() <= tolerance);
                return (gap, out, exact);
            }
            if v <= tolerance {
                return (g, out, true);
            }
            // On from the model's gap, its room shared among the gaps, a
            // hair past: it lies a hair short of the root.
            let next = if modeled.take().is_some() {
                g + v / gaps * (1.0 + 1e-3) + f32::MIN_POSITIVE
            } else {
                (g + v / gaps * (1.0 + 1e-3)).max(g * 1.125)
            };
            low = (g, v, out);
            g = next;
        }
        (low.0, low.2, false)
    }

    /// The room the copies `lay` set at `gap` leave, as [`solve`](Self::solve)
    /// reads it: a room of none fits, and reads as positive; a miss whose
    /// last ink touches `to`'s, or is set past its center, reads as at
    /// least twice `tolerance` short, so it is never taken for the answer:
    /// copies a hair short of `to` close with a join a hair narrower than
    /// their gaps, as a line's end a hair past its part's is laid, but
    /// copies that touch the text are no answer.
    fn solved_room(&self, lay: &InkLay<'_>, gap: f32, tolerance: f32) -> f32 {
        self.shifted_room(lay, gap, tolerance, 0.0)
    }

    /// [`solved_room`](Self::solved_room), the room `lay` leaves moved by
    /// `shift` first: a model lay's room as the copies read from the path
    /// would leave it ([`model_gap`](Self::model_gap)).
    fn shifted_room(&self, lay: &InkLay<'_>, gap: f32, tolerance: f32, shift: f32) -> f32 {
        let v = self.room_of(lay, gap) + shift;
        let (end, at) = self.end_of(lay);
        if v >= 0.0 {
            v.max(f32::MIN_POSITIVE)
        } else if at >= self.cb || end.is_nan() || end <= TOUCH {
            v.min(-2.0 * tolerance)
        } else {
            v
        }
    }

    /// The gap at which `n` copies fill the arc as model lays set them
    /// (#309, ruling B16.2d; [`InkLay::modeled`]): each copy's letters
    /// where the band curve's form puts them, no path lookup but where a
    /// form ends. A model lay at the floor first tells whether the forms
    /// read the arc — most of its letters set from them — and how far its
    /// room is from the room `at_floor` the copies read from the path leave
    /// there — none to float error at normal scale; far out, where each
    /// letter the rule sets lies a float past its root, their sum — and
    /// every model room is read moved by that much, so it is the room a
    /// lay read from the path would leave. Solved as [`solve`](Self::solve)
    /// solves the copies read from the path — from `straight`, the
    /// straight path's root, widened until it brackets the root, and
    /// closed by [`falsi`] — to a quarter of `tolerance`, the middle of
    /// what a lay read at it is judged to. `None` where it brackets no
    /// root, or the frame cannot afford a lay (`stop`).
    ///
    /// Cost: a model lay of `n` copies at the floor, one a widening and
    /// one each of [`falsi`]'s rounds, at most [`SIDE_ROUNDS`], each
    /// counted at its weight ([`SideOrnament::modeled`]).
    fn model_gap(
        &self,
        n: usize,
        (straight, at_floor): (f32, f32),
        tolerance: f32,
        stop: &dyn Fn() -> bool,
    ) -> Option<f32> {
        let gaps = self.gaps(n);
        let aim = 0.25 * tolerance;
        // Each copy read against the budget before it is laid (#313): a lay
        // it stops is no answer, and is read as far short.
        let lay_at = |gap: f32| {
            let mut lay = self.begun(gap);
            lay.modeled = true;
            let mut whole = true;
            #[cfg(test)]
            let mut counted = (0, 0);
            for copy in 0..n {
                if !self.side.affords(n) {
                    self.stopped.set(true);
                    whole = false;
                    break;
                }
                let reads = self.side.walk.path.reads();
                for cluster in &self.side.clusters {
                    self.side.lay_cluster(&mut lay, cluster, gap);
                }
                #[cfg_attr(not(test), allow(unused_variables))]
                let steps = self.side.modeled(copy, copy + 1);
                #[cfg(test)]
                {
                    counted = (counted.0 + self.side.clusters.len().max(1), counted.1 + steps);
                }
                self.side.read_since(reads);
                self.side.laid(n);
            }
            #[cfg(test)]
            MODEL_LAYS.with(|lays| lays.borrow_mut().push(counted));
            (lay, whole)
        };
        if stop() {
            return None;
        }
        // A model lay at the floor that read more of its letters from the
        // path than from the band curve's forms is a lay read from the
        // path: no model of the arc. Further than the tolerance off at the
        // floor, the model does not tell how the copies read from the path
        // lie: far out, where the float each letter lies past its root
        // moves with the gap.
        let (at, whole) = lay_at(self.floor);
        if !whole || at.abandoned || at.formed.1 > at.formed.0 {
            return None;
        }
        let shift = at_floor - self.room_of(&at, self.floor);
        if matches!(
            shift.abs().partial_cmp(&tolerance),
            None | Some(Ordering::Greater)
        ) {
            return None;
        }
        let room = |gap: f32| match lay_at(gap) {
            (lay, true) => (self.shifted_room(&lay, gap, tolerance, shift), ()),
            (_, false) => (f32::NEG_INFINITY, ()),
        };
        let mut low = (self.floor, at_floor, ());
        let mut g = straight;
        for _ in 0..TRACK_DOUBLINGS {
            if !g.is_finite() || stop() {
                return None;
            }
            let (v, ()) = room(g);
            if v.abs() <= aim {
                return Some(g);
            }
            if v < 0.0 {
                let (gap, ()) = falsi(room, low, (g, v, ()), aim, aim / gaps, SIDE_ROUNDS, stop);
                return Some(gap);
            }
            low = (g, v, ());
            g = (g + v / gaps * (1.0 + 1e-3)).max(g * 1.125);
        }
        None
    }

    /// Fill the arc (ruling R33.1): the whole number of copies whose
    /// equal gap is nearest `target`, at least one and at most
    /// [`MAX_SIDE_COPIES`] or as many as `budget` glyphs hold — weighing
    /// the most that fit at the target and one more, whose gap is
    /// narrower — every gap and both joins equal. Nothing when not even
    /// one copy fits, or the budget holds none. Where the frame cannot
    /// afford the copies and their touch check ([`SideOrnament::affords`],
    /// rulings R47.2, R48.2, R50.5) the arc is left as it stands, which it
    /// returns: before the floor's row is laid, or before its search ends
    /// where no count it solved holds the equal-gap rule, empty
    /// ([`SideLoss::Empty`]); before its search ends where one does, kept
    /// short with the copies of the one whose gap is nearest the target
    /// ([`SideLoss::Short`]). `None` when the search ended.
    /// The copies kept are placed in `out`, and their inks' boxes, where
    /// the lay set them, in `boxes`.
    ///
    /// The two counts weighed are those whose gaps bracket the target:
    /// guessed from the floor's row by the straight path, then searched
    /// for by the gaps solved ([`next_count`], #362) — each count tried
    /// inside the bracket the counts solved so far close, until two
    /// neighboring counts bracket the target, or an end is reached — so a
    /// guess the path's bend puts off costs a solve or two, never the
    /// answer. Round an ellipse 2,000 across that guess is off by some
    /// thirty counts, and far from the origin, where each solve lays its
    /// copies some ten times, a search that moved a count at a time spent
    /// the frame's budget before it ended, leaving the arc empty.
    ///
    /// Cost (ruling R44.3): the floor's row, and the solves of the search
    /// — two where the guess holds, a few where the bend puts it off, each
    /// a lay of every copy each widening and each of [`falsi`]'s rounds —
    /// the copies chosen kept as laid.
    fn fill(
        &self,
        target: f32,
        budget: usize,
        out: &mut Vec<PlacedGlyph>,
        boxes: &mut Vec<InkBox>,
    ) -> Option<SideLoss> {
        let per_copy = self
            .side
            .clusters
            .iter()
            .map(|c| c.glyphs.len())
            .sum::<usize>()
            .max(1);
        let most = MAX_SIDE_COPIES.min(budget / per_copy);
        if most == 0 {
            return None;
        }
        let Some((row, rooms)) = self.floor_row(most) else {
            return Some(SideLoss::Empty);
        };
        let fit = rooms.len();
        if fit == 0 {
            return None;
        }
        let mut solved: Vec<Option<(f32, Copies, bool)>> = vec![None; fit + 1];
        let mut solve = |n: usize| -> f32 {
            if solved[n].is_none() {
                let (room, glyphs, ink_count) = rooms[n - 1];
                let copies = Copies {
                    glyphs: row.glyphs[..glyphs].to_vec(),
                    boxes: row.boxes[..ink_count].to_vec(),
                    reaches: row.reaches[..ink_count].to_vec(),
                };
                solved[n] = Some(self.solve(n, room, copies));
            }
            solved[n].as_ref().map_or(self.floor, |s| s.0)
        };
        // The most copies that fit at the target, by the straight path: the
        // count whose gap is the last at or past it.
        let guess = (1..=fit)
            .take_while(|&k| self.straight(k, rooms[k - 1].0) >= target)
            .count()
            .clamp(1, fit);
        let mut n = guess;
        // The pair of counts whose gaps bracket the target, or an end: the
        // most counts known to reach it (none, below one) and the fewest
        // known to fall short of it (none, past `fit`), each count tried
        // inside them. A frame that cannot afford a lay of the count it
        // would try next and their check stops the search where it stands
        // (ruling R48.2; #313).
        let short = |k: usize| {
            let short = !self.side.affords(k);
            if short {
                self.stopped.set(true);
            }
            short
        };
        let (mut reached, mut fell) = (0, fit + 1);
        let mut before: Option<(usize, f32)> = None;
        // The bracket's width when it last halved, and the counts tried
        // since (`next_count`'s safeguard).
        let mut halved = (usize::MAX, 0);
        loop {
            let gap = solve(n);
            if gap < target {
                fell = n;
            } else {
                reached = n;
            }
            if fell == reached + 1 || reached == fit {
                n = reached.max(1);
                break;
            }
            let next = next_count(
                (n, gap),
                before,
                target,
                (reached, fell, fit),
                &mut halved,
                self.gaps(1) - 1.0,
                |k| self.straight(k, rooms[k - 1].0),
            );
            before = Some((n, gap));
            if short(next) {
                break;
            }
            n = next;
        }
        let mut best = (n, solve(n));
        if n < fit {
            let wider = solve(n + 1);
            if (wider - target).abs() < (best.1 - target).abs() {
                best = (n + 1, wider);
            }
        }
        // A search the frame could not afford to finish keeps copies only
        // where they hold the equal-gap rule, kept short; else the arc is
        // left empty. Either way it is reported (rulings R48.2, R50.5). The
        // count it stands at may be one whose solve its budget cut short:
        // it keeps then, of the counts it solved whole, the one whose gap is
        // nearest the target — else a larger budget, its search reaching
        // further before the stop, would leave empty an arc a smaller one
        // keeps (#362).
        if self.stopped.get() && !solved[best.0].as_ref().is_some_and(|s| s.2) {
            let nearest = solved
                .iter()
                .enumerate()
                .filter_map(|(k, s)| s.as_ref().filter(|s| s.2).map(|s| (k, (s.0 - target).abs())))
                .min_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((k, _)) = nearest {
                best.0 = k;
            }
        }
        match solved[best.0].take() {
            Some((_, _, false)) if self.stopped.get() => Some(SideLoss::Empty),
            Some((_, copies, _)) => {
                out.extend(copies.glyphs);
                boxes.extend(copies.boxes);
                self.reached.set(offset_want(&copies.reaches));
                self.stopped.get().then_some(SideLoss::Short)
            }
            None => None,
        }
    }
}

/// The least gap a side arc's first copy is set at that holds it apart
/// from the text ink `from` it starts past, as the frame keeps both
/// (#362), the copy's inks at most `extent` across either way:
/// `(u + s)/2` past [`NEARER`] and [`TOUCH`], `u` the spacing of `f32`s
/// where `from` lies and `s` the spacing where the copy's corner facing it
/// may, at most `extent` and `1.5u` past [`NEARER`] and [`TOUCH`] further
/// out.
///
/// The derivation. Where the pairwise rule finds the copy its gap `g` from
/// `from` ([`pair`]), it measures that gap from `from`'s center and half
/// size: the center the midpoint of `from`'s corners rounded once, at most
/// `u/2` off, the half size exact, in arithmetic at the size of the inks
/// and their gap rather than of where they lie. The copy is kept as its
/// center less and plus its half size, each corner rounded once, at most
/// half the spacing where it lies off. So the two boxes as kept are at
/// least `g − NEARER − (u + s')/2` apart, `s'` the spacing at the copy's
/// corner facing `from`, which lies within `g` of `from` along the gap and
/// within `extent` of it across. Where `g` is at most `1.5u + NEARER +
/// TOUCH`, that corner lies where `s` is read, so `s' ≤ s`, and a gap of
/// `(u + s)/2 + NEARER + TOUCH` keeps the boxes more than [`TOUCH`] apart.
/// Where `g` is more, the corner may lie a power of two further out, never
/// two — `g` and `extent` far less than `from` lies from the origin, or
/// so near it that every spacing is far below them — so `s' ≤ 2u`, and
/// `g − NEARER − 1.5u` is past [`TOUCH`] already. In `from`'s power of two
/// the floor is `u + NEARER + TOUCH`; nearer the origin than `2¹⁴`, where
/// `u` is at most `2⁻¹⁰`, it is less than [`JOIN_FLOOR`], which holds them.
/// Far out, a frame whose copies were set nearer the text than this found
/// them touching it, and lost its sides.
///
/// Cost: O(1).
fn held_apart(from: InkBox, extent: f32) -> f32 {
    let spacing = |at: f32| (at.next_up() - at).max(0.0);
    let at = from.0.abs().max(from.1.abs()).max_element();
    let u = spacing(at);
    let s = spacing(at + extent.max(0.0) + 1.5 * u + NEARER + TOUCH);
    0.5 * (u + s) + NEARER + TOUCH
}

/// The count a side arc's search solves next (#362, [`SideArc::fill`]):
/// inside the bracket the counts solved so far close — `reached`, the most
/// known to reach `target` (none, `0`), and `fell`, the fewest known to
/// fall short of it (none, `fit + 1`), of the `fit` counts that fit — on
/// the side of the count `n` just solved, its gap `gap`, that the target
/// lies.
///
/// Where it lies is read from the gaps solved. Past one, by the arc's
/// length shared among copies of one length and their gaps — `k` copies
/// at gap `gₖ` filling `L = k·A + (k·inked + 1)·gₖ` of the arc, `inked`
/// inked clusters a copy, a gap before each and the join to the end —
/// through the last two counts solved (`before` and `n`), which a straight
/// path holds exactly and a path's bend nearly: the most counts whose gap
/// there reaches the target. From one, the straight path's gaps
/// (`straight`, by count) less the amount the solved gap falls short of its
/// own. Where neither tells, or the bracket has not halved over two counts
/// tried (`halved`: its width when it last did, and the counts tried
/// since), its middle: so the search ends within about three counts tried a
/// halving of the counts that fit, whatever the gaps. An end no count solved
/// is closed all the same, at none or one past the counts that fit: no
/// copies is the empty answer, and one more than fit at the floor's gap
/// does not fit at any.
///
/// Cost: O(fit) for a scan of `straight`, O(1) past two counts solved.
fn next_count(
    (n, gap): (usize, f32),
    before: Option<(usize, f32)>,
    target: f32,
    (reached, fell, fit): (usize, usize, usize),
    halved: &mut (usize, usize),
    inked: f32,
    straight: impl Fn(usize) -> f32,
) -> usize {
    let within = if gap < target {
        (reached + 1)..=(n - 1)
    } else {
        (n + 1)..=(fell - 1)
    };
    let middle = within.start().midpoint(*within.end());
    let width = fell - reached;
    if width.saturating_mul(2) <= halved.0 {
        *halved = (width, 0);
    } else {
        halved.1 += 1;
        if halved.1 >= 2 {
            *halved = (width, 0);
            return middle;
        }
    }
    let predicted = match before {
        Some((m, at)) if m != n => {
            // `L − k·A = (k·inked + 1)·gₖ` at both counts.
            let gaps = |k: usize| k as f32 * inked + 1.0;
            let copy = (gaps(n) * gap - gaps(m) * at) / (m as f32 - n as f32);
            let length = gaps(n) * gap + n as f32 * copy;
            let k = (length - target) / (copy + inked * target);
            (k.is_finite() && k >= 0.0).then(|| k.floor() as usize)
        }
        _ => {
            let bias = straight(n) - gap;
            bias.is_finite()
                .then(|| (1..=fit).take_while(|&k| straight(k) - bias >= target).count())
        }
    };
    predicted.map_or(middle, |k| k.clamp(*within.start(), *within.end()))
}

/// Test seam (#362): [`next_count`], over a gap by count — `straight` the
/// straight path's — and the counts reached and fallen short of, solved
/// so far, of the `fit` that fit; with the bracket's width when it last
/// halved and the counts tried since, as the search holds them.
#[cfg(test)]
#[allow(clippy::too_many_arguments)] // `next_count`'s, unpacked.
pub(crate) fn next_count_seam(
    solved: (usize, f32),
    before: Option<(usize, f32)>,
    target: f32,
    bracket: (usize, usize, usize),
    halved: (usize, usize),
    inked: f32,
    straight: impl Fn(usize) -> f32,
) -> (usize, (usize, usize)) {
    let mut halved = halved;
    let next = next_count(solved, before, target, bracket, &mut halved, inked, straight);
    (next, halved)
}

/// A side arc's copies laid at the floor's gap ([`SideArc::floor_row`]):
/// what they place, and for each count of them that fits the room it
/// leaves, the glyphs it places and the inks it sets.
type FloorRow = (Copies, Vec<(f32, usize, usize)>);

/// A side arc's copies as laid: their glyphs, each ink's box where the
/// lay set it — what the frame's inks are held apart on (#362) — and each
/// ink's reach off the outline ([`Reach`]), what the frame's offset is
/// held to (#308), the two by ink.
#[derive(Clone)]
struct Copies {
    glyphs: Vec<PlacedGlyph>,
    boxes: Vec<InkBox>,
    reaches: Vec<Reach>,
}

/// The most `reaches` reach toward the outline and away from it
/// ([`SideWant`]); `None` for none.
fn offset_want(reaches: &[Reach]) -> Option<SideWant> {
    reaches.iter().fold(None, |want: Option<SideWant>, r| {
        let here = SideWant {
            toward: r.toward,
            away: r.away,
        };
        Some(want.map_or(here, |want| want.with(here)))
    })
}

/// A text ink a side arc runs from or to ([`side_arcs`]): its box, and
/// where along the first half's path it is set, its anchor on the band
/// curve there.
type ArcEnd = (InkBox, f32);

/// The text inks each arc of a side runs between, and which junctions
/// (top-left, bottom-right) the arc lies round: with two lines one arc
/// per junction; with one, one arc round both, over the half it leaves.
///
/// Each end ink comes with where it is set along the first half's path:
/// exactly, for the first half's line; mirrored, for the second's, whose
/// path runs round the other way from the same start ([`Halves`]).
/// `length` is the outline's.
fn side_arcs(lines: &[Line], length: f32) -> Vec<([bool; 2], ArcEnd, ArcEnd)> {
    let ends: Vec<(usize, (ArcEnd, ArcEnd))> = lines
        .iter()
        .filter_map(|l| {
            let (a, b) = l.tracked.ends?;
            let (first, last) = l.tracked.centers?;
            let on_first = |s: f32| if l.half == 0 { s } else { length - s };
            Some((l.half, ((a, on_first(first)), (b, on_first(last)))))
        })
        .collect();
    match ends.as_slice() {
        [(_, (a1, b1)), (_, (a2, b2)), ..] => vec![([true, false], *a2, *a1), ([false, true], *b1, *b2)],
        // The first half's line leaves the second: clockwise from its
        // last ink round to its first.
        [(0, (a, b))] => vec![([true, true], *b, *a)],
        // The second half's line leaves the first: clockwise from its
        // first ink over the top to its last.
        [(_, (a, b))] => vec![([true, true], *a, *b)],
        [] => Vec::new(),
    }
}

impl Layout<'_> {
    /// Whether junction `j` (top-left 0, bottom-right 1) of `laid` is a
    /// break (ruling R33.1): the lines' end inks there at least as far
    /// apart as [`apart`](Self::apart) wants — a distance that is not a
    /// number is not — and, with `side` (the ornament's run and glyphs),
    /// one whole copy fitting between them at its own floor gap: the
    /// test [`SideArc::solve`] makes before it solves anything, so the
    /// two cannot disagree, and all this asks — whether, not how wide.
    /// With it, the junction's measure.
    fn met(&self, laid: &[Line], side: Option<(&ShapedRun, &Range<usize>)>, j: usize) -> (bool, Junctions) {
        let measured = self.apart(laid);
        let words = measured.apart[j] >= measured.want[j] * CLEAR_MARGIN;
        // A copy the frame cannot afford to lay is not shown to fit (#313):
        // the junction is no break, and is reported so.
        let copy = side.is_none_or(|(drawn, range)| {
            let side = SideOrnament::new(self, drawn, range.clone());
            side_arcs(laid, self.halves.length)
                .into_iter()
                .filter(|(at, _, _)| at[j])
                .all(|(_, from, to)| {
                    side.affords_arc() && side.arc(from, to).is_none_or(|arc| arc.fits(1, arc.floor))
                })
        });
        (words && copy, measured)
    }

    /// The lines laid at `span`, each line's clearance from each
    /// junction grown from `seed` at the whole span (ruling R33.1) and
    /// then, below whole, grown on at `span` until each junction is a
    /// break there too (ruling R35.1): so a line at a narrower span lies
    /// within where it lies at whole. Returns the lines, their clearance,
    /// and whether each junction (top-left, bottom-right) is a break.
    ///
    /// **The frame's band curve** (#308, ruling B15.1). Every ink of the
    /// frame is anchored on one offset curve of the outline ([`Band`]),
    /// at the offset its inks want ([`Layout::wants`]): outward, the least
    /// at which every ink of both lines and of the side ornament clears
    /// the outline; inward, the frame's ink band centered on it. Which ink
    /// reaches furthest depends on where each lies, and where each lies
    /// on the offset a little, so the offset is solved with the lines, one
    /// unknown for the frame, at each span its clearance is grown at
    /// ([`Layout::clear_at`]), from the offset the lines' inks would want
    /// at their halves' apexes ([`Layout::estimate`]): at whole as the
    /// frame at whole solves it, so that a narrower span's clearance is
    /// grown on from the very clearance the frame at whole holds, and a
    /// line at the narrower span lies within where it lies at whole,
    /// whatever the offset each span's lines want.
    ///
    /// Cost: [`clear_at`](Self::clear_at)'s, once at whole and, below it,
    /// once more at `span`.
    fn lay_clear(
        &self,
        run: &ShapedRun,
        lines: &[Prepared],
        side: Option<(&ShapedRun, &Range<usize>)>,
        span: f32,
        seed: Clear,
        backtracks: usize,
    ) -> Cleared {
        let mut search = Search {
            memo: LayMemo::default(),
            backtracks,
        };
        self.closed_in.set(false);
        // From the offset the lines' inks would want at their halves'
        // apexes, whatever the frame stood at before: what the frame at
        // whole starts from too.
        self.offset
            .set(self.estimate(run, lines.iter().map(|p| (p.half, p.clusters.as_slice()))));
        let whole = self.clear_at(run, lines, side, 1.0, seed, &mut search);
        if span >= 1.0 {
            return whole;
        }
        self.clear_at(run, lines, side, span, whole.clear, &mut search)
    }

    /// The lines laid at `span`, each line's clearance grown from `seed`
    /// ([`grow`](Self::grow)), on the frame's band curve at the offset
    /// they want ([`Layout::wants`], #308): solved first against the lines
    /// laid at `seed` ([`solve_offset`]), from the offset the frame
    /// stands at, so that the clearance is grown at nearly the offset it
    /// ends at; then, the clearance grown, checked against the lines as
    /// they lie, and the clearance grown again from `seed` at the offset
    /// they want where they miss it by more than [`OFFSET_TOLERANCE`],
    /// [`OFFSET_ROUNDS`] times at most. Outward, a frame that misses it a
    /// second time holds the clearance it has grown, and settles its offset
    /// against that ([`CLOSING_ROUNDS`], #400): a letter that turns a sharp
    /// corner wants an offset that changes by many times what the curve
    /// moved by, and a clearance grown afresh at each offset would move it
    /// by more; what the clearance then lacks is grown on from there. The
    /// offset it settles at is the least tried that every ink clears the
    /// outline at ([`nearer`]).
    ///
    /// Cost: a lay of each line at `seed` for each offset tried, one where
    /// the frame's last offset holds; a clearance search for each offset
    /// the lines are checked at, one where it holds; and, for a frame that
    /// closes in, a lay of each line for each offset it tries.
    fn clear_at(
        &self,
        run: &ShapedRun,
        lines: &[Prepared],
        side: Option<(&ShapedRun, &Range<usize>)>,
        span: f32,
        seed: Clear,
        search: &mut Search,
    ) -> Cleared {
        #[cfg(test)]
        if let Some(bits) = OFFSET_OVERRIDE.with(Cell::get) {
            self.offset.set(f32::from_bits(bits as u32));
            return self.grow(run, lines, side, span, seed, search);
        }
        let settled = self.settle(run, lines, seed, span, OFFSET_ROUNDS, search);
        self.offset.set(settled);
        let tolerance = self.halves.offset_tolerance();
        let mut last: Option<(f32, f32)> = None;
        let mut from = seed;
        let mut round = 0;
        loop {
            let cleared = self.grow(run, lines, side, span, from, search);
            round += 1;
            let offset = self.offset.get();
            let miss = self.wants(&cleared.lines) - offset;
            if miss.abs().partial_cmp(&tolerance) != Some(Ordering::Greater)
                || round >= OFFSET_ROUNDS
                || self.spent_all()
            {
                return cleared;
            }
            let next = if self.outward && round >= 2 {
                from = cleared.clear;
                self.closed_in.set(true);
                self.settle(run, lines, from, span, CLOSING_ROUNDS, search)
            } else {
                next_offset(offset, miss, last, offset + miss, self.offset_bound.get())
            };
            last = Some((offset, miss));
            self.offset.set(next);
        }
    }

    /// The offset the inks of the lines laid at `span` with their
    /// clearance held at `clear` want ([`solve_offset`]), from the one the
    /// frame stands at, in `rounds` lays at most.
    fn settle(
        &self,
        run: &ShapedRun,
        lines: &[Prepared],
        clear: Clear,
        span: f32,
        rounds: usize,
        search: &mut Search,
    ) -> f32 {
        let (settled, _) = solve_offset(
            self.offset.get(),
            self.offset_bound.get(),
            self.halves.offset_tolerance(),
            rounds,
            self.outward,
            |offset, _: Option<&Vec<Line>>| {
                self.offset.set(offset);
                self.lay(run, lines, clear, span, &mut search.memo)
            },
            |laid| self.wants(laid),
            &|| self.spent_all(),
        );
        settled
    }

    /// The lines laid at `span` with each line's clearance grown from
    /// `clear` until each junction is a break ([`met`](Self::met)).
    ///
    /// A junction's clearance grows, round by round, while it is not a
    /// break ([`met`](Self::met)). Each round shares what is missing —
    /// the words' shortfall, ends that overlap short by how deep they do
    /// too, or for a copy of the side ornament the room along the path it
    /// lacks — among the lines whose drawing back parts their ends there,
    /// by how much it does, measured afresh each round: where both halves
    /// run on side by side, as on a long flat outline, only the line whose
    /// end moves away is drawn back. Drawing a line back narrows its
    /// tracking, and so the word gap the break is measured in: the step is
    /// damped by how much that eases the break wanted, or, where the last
    /// round grew the junction alone and by all it asked, aimed by what
    /// that round gave — a secant on the junction's own measure (ruling
    /// R43). A round that would press a line it left unpressed is halved
    /// until it does not ([`BACKTRACKS`] times at most), so the rounds
    /// close on the least clearance from below rather than overshoot. A
    /// junction stops growing when no line's drawing back parts its ends,
    /// when a line is pressed, or after [`CLEAR_ROUNDS`] rounds: the bound
    /// on its work.
    fn grow(
        &self,
        run: &ShapedRun,
        lines: &[Prepared],
        side: Option<(&ShapedRun, &Range<usize>)>,
        span: f32,
        mut clear: Clear,
        search: &mut Search,
    ) -> Cleared {
        let backtracks = search.backtracks;
        let memo = &mut search.memo;
        let mut laid = self.lay(run, lines, clear, span, memo);
        // Each junction's depth before the round that grew it, if the last
        // round did; how much that round grew it; whether it grew it
        // alone — growth at the other junction narrows both lines' gaps,
        // and moves this one's ends with them, either way — and by all its
        // step asked, none held to a line's slack nor halved for a press:
        // what its next step is aimed by.
        let mut depth_before = [f32::NEG_INFINITY; 2];
        let mut grown_by = [0.0_f32; 2];
        let mut alone = [false; 2];
        let mut free = [false; 2];
        let mut stuck = [false; 2];
        let mut met_now: Option<[bool; 2]> = None;
        // Whether the last round's whole step, laid, pressed a line it
        // left unpressed (#308).
        let mut full_pressed = false;
        for _ in 0..CLEAR_ROUNDS {
            // A pressed line ends the search: the frame goes to its last
            // resorts from here — a shrink, a cut — and they grow the
            // clearance again for what they leave, so rounds that grow it
            // round a line already too long for its room are work spent
            // on nothing (ruling R38.3).
            if self.spent_all() || laid.iter().any(|l| l.pressed) {
                break;
            }
            let mut grow: Clear = [[0.0; 2]; 2];
            let mut grown = false;
            // Whether this round grows each junction for a copy of the
            // side ornament alone, its words' break met (#308).
            let mut for_copy = [false; 2];
            // Whether a line's slack held back this round's growth at
            // each junction.
            let mut held = [false; 2];
            let mut met_here = [false; 2];
            let mut measured_helps = [[0.0_f32; 2]; 2];
            let measures = [0, 1].map(|j| self.met(&laid, side, j));
            for j in 0..2 {
                let (met, measured) = &measures[j];
                let met = *met;
                met_here[j] = met;
                for (row, helps) in measured_helps.iter_mut().zip(measured.helps) {
                    row[j] = helps[j].max(0.0);
                }
                if met || stuck[j] {
                    continue;
                }
                let apart = measured.apart[j];
                let depth = measured.depth[j];
                let aim = measured.want[j] * CLEAR_MARGIN;
                let helps = [0, 1].map(|k| measured.helps[k][j].max(0.0));
                let total = helps[0] + helps[1];
                if total.partial_cmp(&0.0) != Some(Ordering::Greater) {
                    stuck[j] = true;
                    continue;
                }
                // Ends whose distance is not a number are short of it.
                let by_words = matches!(apart.partial_cmp(&aim), None | Some(Ordering::Less));
                for_copy[j] = !by_words;
                let shortfall = if by_words {
                    // Ends that overlap are short by how deep they do too.
                    aim - if depth.is_finite() {
                        depth.min(apart)
                    } else {
                        apart
                    }
                } else {
                    // Room for a copy of the side ornament is room along
                    // the path between the end inks: the arcs from the
                    // junction to each line's end ink, less the inks'
                    // own halves.
                    self.sides_crowded.set(true);
                    let room = side.map_or(0.0, |(drawn, range)| {
                        SideOrnament::new(self, drawn, range.clone()).room()
                    });
                    let arc: f32 = laid
                        .iter()
                        .map(|l| {
                            let (ja, jb) = self.halves.junctions[l.half];
                            let from = if j == 0 { l.part.0 - ja } else { jb - l.part.1 };
                            from - l.size.x
                        })
                        .sum();
                    // The arc measured on the lines' paths is not quite
                    // the room the ornament's own walk finds: while the
                    // copy still does not fit, it grows by a quarter of a
                    // copy at the least.
                    (room - if laid.len() > 1 { arc } else { apart }).max(0.25 * room)
                };
                // Drawing a line back narrows its tracking, and so the word
                // gap the break is measured in: by twice its gap's fall,
                // which is the span's share of the clearance spread over
                // its gaps. A step that counts only the inks' parting
                // overshoots by that much, so it is cut to the share of
                // the closing the parting makes (ruling R38.3); with no
                // word gap in the measure — a break of a copy's room, or
                // of not touching — nothing eases.
                let eases = [0, 1].map(|k| {
                    let words = laid.iter().filter(|l| l.word.is_some()).count();
                    laid.iter()
                        .find(|l| l.half == k)
                        .filter(|l| {
                            by_words
                                && l.tracks
                                && l.gap > 0.0
                                && measured.want[j] > TOUCH
                                && (words == 0 || l.word.is_some())
                        })
                        .map_or(0.0, |l| {
                            let among = if words == 0 { laid.len() } else { words };
                            // A single line owes half the break.
                            let owed = if laid.len() > 1 { 1.0 } else { 0.5 };
                            owed * JUNCTION_WORD_GAPS * 2.0 * span / (l.steps.max(1) * among.max(1)) as f32
                        })
                });
                let shares = helps.map(|h| h / total.max(1.0));
                let parting: f32 = (0..2).map(|k| helps[k] * shares[k]).sum();
                let closing: f32 = (0..2).map(|k| (helps[k] + eases[k]) * shares[k]).sum();
                let damped = if closing > 0.0 {
                    shortfall * parting / closing
                } else {
                    shortfall
                };
                // A step that is not a number — a shortfall that is not
                // one — grows by the least.
                let mut step = if damped.is_nan() {
                    MIN_GROWTH
                } else {
                    damped.max(MIN_GROWTH)
                };
                // Where the last round grew this junction alone, by all its
                // step asked, the step is aimed by what that round gave: the
                // shortfall over the depth it gained a point of growth, at
                // most four times the last step — a secant on the junction's
                // own measure (ruling R43), where the damping guesses how
                // much drawing back eases the break, and closes on it a
                // share a round.
                let gained = (depth - depth_before[j]) / grown_by[j];
                if by_words && alone[j] && free[j] && gained.is_finite() && gained > 0.0 {
                    let secant = (aim - depth) / gained;
                    if secant.is_finite() {
                        step = secant.clamp(MIN_GROWTH, (4.0 * grown_by[j]).max(MIN_GROWTH));
                    }
                }
                for k in 0..2 {
                    // Two lines that both draw back part by about the
                    // sum: each gives its share.
                    grow[k][j] = step * shares[k];
                }
                grown = true;
            }
            // A line drawn back past its slack is pressed, where the
            // other line at the junction may have room to give: each
            // line's growth is held to its slack, what is cut handed to
            // the other line where it parts the ends there too and has
            // room (rulings R34, R38.1). Where no line that parts a
            // junction has room the round grows as it would, and the line
            // it presses takes the last resorts — for its words' break; a
            // junction grown for a copy of the side ornament alone is held
            // to the slack all the same, for a frame loses its sides before
            // its text (ruling R48.3): an arc no copy fits is left empty
            // (#308: one copy of a 92-byte ornament, longer than a half
            // 3.24 long, once grew a single line's clearance to 28 and cut
            // its text).
            for k in 0..2 {
                let Some(line) = laid.iter().find(|l| l.half == k) else {
                    continue;
                };
                let wanted = grow[k][0] + grow[k][1];
                if wanted <= line.slack || wanted <= 0.0 {
                    continue;
                }
                let other = 1 - k;
                let mut room = laid
                    .iter()
                    .find(|l| l.half == other)
                    .map_or(0.0, |l| (l.slack - grow[other][0] - grow[other][1]).max(0.0));
                let keep = line.slack / wanted;
                for j in 0..2 {
                    let cut = grow[k][j] * (1.0 - keep);
                    let theirs = measured_helps[other][j];
                    let mine = measured_helps[k][j];
                    let handed = if theirs > 0.0 {
                        (cut * mine / theirs).min(room)
                    } else {
                        0.0
                    };
                    if line.slack >= MIN_GROWTH || handed > 0.0 || for_copy[j] {
                        held[j] |= cut > 0.0;
                        grow[k][j] -= cut;
                        grow[other][j] += handed;
                        room -= handed;
                    }
                }
            }
            let grew = [0, 1].map(|j| grow[0][j] > 0.0 || grow[1][j] > 0.0);
            for j in 0..2 {
                depth_before[j] = if grew[j] {
                    measures[j].1.depth[j]
                } else {
                    f32::NEG_INFINITY
                };
                alone[j] = grew[j] && !grew[1 - j];
            }
            met_now = Some(met_here);
            // Nothing left to grow — every step held to a slack of none —
            // and so nothing to lay again.
            if !grown || !grew.iter().any(|g| *g) {
                break;
            }
            let pressed: Vec<bool> = laid.iter().map(|l| l.pressed).collect();
            // A round that draws a line back past what slack it has,
            // there being no other line with room to take it, presses it
            // knowingly: halving it would only close on the same press in
            // smaller steps (ruling R38.3).
            let foreseen = laid
                .iter()
                .any(|l| !l.pressed && l.slack < MIN_GROWTH && grow[l.half][0] + grow[l.half][1] > l.slack);
            let backtracks = if foreseen { 0 } else { backtracks };
            // A round that grows junctions for a copy of the side ornament
            // alone never presses a line (ruling R48.3, B15.5): a step held
            // to a slack lays the line at the very edge of its room, and a
            // try that presses it even so is not taken however far it is
            // halved — the search ends with the lines as they lie, the arc
            // its copy does not fit left empty.
            let copy_only = (0..2).all(|j| !grew[j] || for_copy[j]);
            let mut taken = false;
            let mut scale = 1.0;
            for _ in 0..=backtracks {
                // The frame's budget spent: the round not taken, the lines
                // as the last round laid them (ruling R44.2).
                if self.spent_all() {
                    break;
                }
                let mut next = clear;
                for k in 0..2 {
                    for j in 0..2 {
                        next[k][j] += grow[k][j] * scale;
                    }
                }
                let last = scale < 0.5_f32.powi(backtracks as i32) * 1.5;
                // Once a try has pressed a line, each halved try that would
                // press a line it left unpressed, looked at first at the
                // cost of a `track` a line, is halved again without being
                // laid (#308): round a sharp corner a line's length jumps by
                // a letter as its start moves, and tries that each press it
                // by the jump, laid in full, cost a clearance search most of
                // its work. So is a whole step held to a line's slack after a
                // round whose whole step, laid, pressed a line: there the
                // slack, measured where the line lay, is no measure of where
                // it would lie, and the step lands on the press round after
                // round (the quatrain inward round the 600 × 12 sharp
                // rectangle, cut apart: 750 tracks laid, 657 looked at first).
                if (scale < 1.0 || (full_pressed && held.iter().any(|h| *h)))
                    && !last
                    && self.would_press(run, lines, &laid, next)
                {
                    scale *= 0.5;
                    continue;
                }
                let tried = self.lay(run, lines, next, span, memo);
                let presses = tried.iter().zip(&pressed).any(|(l, was)| l.pressed && !was);
                if scale == 1.0 {
                    full_pressed = presses;
                }
                if !presses || (last && !copy_only) {
                    taken = true;
                    clear = next;
                    laid = tried;
                    met_now = None;
                    free = held.map(|h| !h && scale == 1.0);
                    grown_by = [0, 1].map(|j| (grow[0][j] + grow[1][j]) * scale);
                    break;
                }
                scale *= 0.5;
            }
            if copy_only && !taken {
                met_now = Some(met_here);
                break;
            }
        }
        let met = met_now.unwrap_or_else(|| [0, 1].map(|j| self.met(&laid, side, j).0));
        Cleared {
            lines: laid,
            clear,
            met,
        }
    }
}

impl Layout<'_> {
    /// Whether laying `lines` with the clearance `next` would press a
    /// line that `laid`, their last lay, left unpressed, a line whose room
    /// `next` moves: whether, at its font's gap from the start of its new
    /// room, it ends past the room's end by more than its tolerance — what
    /// [`lay_one`](Self::lay_one) lays a line pressed by, its slide
    /// starting it there whenever it is longer than its room. The cheap
    /// look a clearance round's try takes before it is laid
    /// ([`grow`](Self::grow), #308).
    ///
    /// Cost: a [`track`] for each line whose room moves.
    fn would_press(&self, run: &ShapedRun, lines: &[Prepared], laid: &[Line], next: Clear) -> bool {
        lines.iter().zip(laid).any(|(p, line)| {
            let (lo, hi) = self.room(p.half, next[p.half]);
            let letters = p.clusters.iter().filter(|c| inks(c)).count();
            if line.pressed || letters < 2 || (lo, hi) == line.room {
                return false;
            }
            let long = self.reach(p.half, run, &p.clusters, lo, p.natural_gap);
            long - (hi - lo) > line_tolerance(line.steps, hi)
        })
    }
}

/// A frame's lines laid with their clearance ([`Layout::lay_clear`]).
struct Cleared {
    lines: Vec<Line>,
    clear: Clear,
    /// Whether each junction, top-left and bottom-right, is a break.
    met: [bool; 2],
}

/// Whether two of `lines`' inks touch (ruling R35.2): any two of
/// different lines, or of one line but not neighbors — two neighbors
/// are as far apart as the line's tracking sets them, a font with no
/// side bearings' zero gap included. Sorted by their left edges, each
/// box is held only against those that start before it ends.
///
/// Cost: O(n log n) in the lines' inks, and a pair per two that share
/// some of their width.
fn overlapping(lines: &[Line], work: &Work) -> bool {
    #[cfg(test)]
    {
        let sizes = lines
            .iter()
            .flat_map(|l| l.tracked.boxes.iter().map(|(min, max)| (*max - *min, None)));
        let now = (reachable_classes(sizes), work.classes.get());
        let past = |(held, reserved): (usize, usize)| held as i128 - reserved as i128;
        LINE_CLASSES.with(|most| {
            if past(now) > past(most.get()) {
                most.set(now);
            }
        });
    }
    let boxes = lines
        .iter()
        .enumerate()
        .flat_map(|(k, l)| l.tracked.boxes.iter().enumerate().map(move |(i, b)| ((k, i), *b)))
        .collect();
    touching(boxes, |(k, i), (l, j)| k == l && i.abs_diff(j) <= 1, work)
}

/// Whether two of `boxes` touch — no more than [`TOUCH`] apart
/// ([`box_gap`]) — but for the pairs `exempt` excuses, each box known by
/// its key ([`touch_scan`]). A box with no ink to touch with is left out
/// ([`has_ink`], ruling R49.2). Each box given and each pair looked at is
/// counted against `work` (rulings R46.1, R48.1), [`BOXES_A_STEP`] a
/// step in its sweep and [`STRIPPED_A_STEP`] past it.
fn touching<K: Copy>(boxes: Vec<(K, InkBox)>, exempt: impl Fn(K, K) -> bool, work: &Work) -> bool {
    let given = boxes.len();
    let boxes: Vec<(K, InkBox)> = boxes.into_iter().filter(|(_, b)| has_ink(*b)).collect();
    let mut looked = Looked::default();
    let touches = touch_scan(&boxes, &exempt, &mut looked);
    #[cfg(test)]
    BOXES_WEIGHED.with(|count| count.set(count.get() + looked.swept + looked.stripped));
    work.take(weighing_steps(given.saturating_add(looked.swept)));
    if looked.stripped > 0 {
        work.take(
            boxes
                .len()
                .saturating_add(looked.stripped)
                .div_ceil(STRIPPED_A_STEP),
        );
    }
    work.looked(&looked, boxes.len());
    touches
}

/// Whether an ink box has ink to touch with (ruling R49.2): every
/// corner a number, and some width and some height. A box zero wide or
/// zero tall — the ink a control character's glyph is given, a line of
/// no area — draws nothing another ink could meet, and one with a corner
/// that is not a number has no place on the canvas; [`box_gap`] reads a
/// component that is not a number as no distance, so either would once
/// have been weighed against every box near it, and a run of them laid
/// side by side, each with every other: the flow_raw finding
/// `raw_frame_touch_check_past_its_looks_a_box`, 4,315 looks over 95
/// boxes.
fn has_ink((min, max): InkBox) -> bool {
    min.is_finite() && max.is_finite() && max.x > min.x && max.y > min.y
}

/// How many pairs a box [`touch_scan`]'s sweep looks at, on the mean,
/// before it lays its boxes in strips instead: round a ring it looks at
/// some 0.25.
const SWEEP_PAIRS: usize = 2;

/// How much taller than a box and [`TOUCH`] a strip of its class is at
/// least ([`strip_class`]): enough that rounding a box's corner to its
/// strip never puts two boxes that touch two strips apart.
const CELL_MARGIN: f64 = 1.0 + 1.0 / (1u64 << 20) as f64;

/// The pairs of boxes [`touch_scan`] has looked at: in its sweep, and
/// past it, in its strips ([`stripped`]) — of those, the ones between a
/// class of height and the finer ones — and the classes of height its
/// strips held, none where it did not reach them.
#[derive(Default)]
struct Looked {
    swept: usize,
    stripped: usize,
    across: usize,
    classes: usize,
}

/// The most pairs a frame's touch checks looked at a box (rulings R48.2,
/// R51.2): of the check that came nearest its bound ([`touch_looks`]),
/// its looks, boxes and classes of height; and, each over all its
/// checks, the most a box in its sweep and within each class's own
/// strips, as those looks and the boxes; the most a box for each class,
/// between a class and the finer ones, as those looks, the boxes and the
/// classes; the most classes a side arc's check held, and one was held
/// back for; and the check of [`untouched`] that held the most past what
/// its share was held back for (ruling B46.2).
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub(crate) struct Looks {
    pub(crate) worst: (usize, usize, usize),
    pub(crate) base: (usize, usize),
    pub(crate) across: (usize, usize, usize),
    /// The most classes of height a side arc's touch check held, and the
    /// most one was held back for ([`reachable_classes`]).
    pub(crate) classes: usize,
    pub(crate) reserved: usize,
    /// Of [`untouched`]'s touch checks, the one that held the most
    /// classes of height past what its share was held back for
    /// ([`Work::hold_for`], ruling B46.2): the classes it held, and those
    /// held back for. `(0, 0)` where none ran.
    pub(crate) untouched: (usize, usize),
}

impl Looks {
    /// These and one more check, of `boxes` boxes, that looked at the
    /// pairs `looked` holds.
    fn more(self, looked: &Looked, boxes: usize) -> Looks {
        let looks = looked.swept.saturating_add(looked.stripped);
        self.with(Looks {
            worst: (looks, boxes, looked.classes),
            base: (looks.saturating_sub(looked.across), boxes),
            across: (looked.across, boxes, looked.classes),
            classes: 0,
            reserved: 0,
            untouched: (0, 0),
        })
    }

    /// The most of these and `other`, each part apart.
    pub(crate) fn with(self, other: Looks) -> Looks {
        // `a` over `of` against `b` over `by`, as a fraction, without one.
        let more = |(a, of): (usize, usize), (b, by): (usize, usize)| {
            (a as u128) * (by.max(1) as u128) > (b as u128) * (of.max(1) as u128)
        };
        let bound = |(looks, boxes, classes): (usize, usize, usize)| {
            (looks, boxes.saturating_mul(touch_looks(classes)))
        };
        let per_class =
            |(looks, boxes, classes): (usize, usize, usize)| (looks, boxes.saturating_mul(classes));
        // How many classes a check held past those held back for it.
        let past = |(held, reserved): (usize, usize)| held as i128 - reserved as i128;
        Looks {
            worst: if more(bound(other.worst), bound(self.worst)) {
                other.worst
            } else {
                self.worst
            },
            base: if more(other.base, self.base) {
                other.base
            } else {
                self.base
            },
            across: if more(per_class(other.across), per_class(self.across)) {
                other.across
            } else {
                self.across
            },
            classes: self.classes.max(other.classes),
            reserved: self.reserved.max(other.reserved),
            untouched: if past(other.untouched) > past(self.untouched) {
                other.untouched
            } else {
                self.untouched
            },
        }
    }

    /// Whether the check nearest its bound looked at no more than
    /// [`touch_looks`] pairs a box of its classes.
    pub(crate) fn within(&self) -> bool {
        let (looks, boxes, classes) = self.worst;
        looks <= boxes.saturating_mul(touch_looks(classes))
    }
}

/// Whether two of `boxes`, each with ink ([`has_ink`]), touch, as
/// [`touching`] asks, the pairs of them looked at added to `looked`.
///
/// The pairs weighed are a sweep's: sorted by where each box starts along
/// the axis the boxes spread further on, ties in their order, a box is
/// weighed against each after it that starts no further than [`TOUCH`]
/// past where it ends. Round a ring those are the few inks either side
/// of each, and the sweep is the answer. Where it looks at more than
/// [`SWEEP_PAIRS`] pairs a box — boxes stacked across the axis, a side
/// ornament's copies down a straight side — it stops, and the boxes are
/// looked at in strips across the axis instead ([`stripped`]), where a
/// box looks only at the inks near it. Two inks laid on one another
/// touch, and the check returns at the first two that do.
///
/// Cost: a sort, and [`SWEEP_PAIRS`] looks a box at most before
/// [`stripped`]'s: the inks near each box, whatever the tallest ink and
/// however many inks the check is given. The sweep alone looked at every
/// pair that shared some of its width, which down a straight side across
/// the axis is every pair: quadratic in a side ornament's copies (R44.3's
/// 200-byte ornament round a sharp square, some 5,000 pairs a glyph). One
/// strip height for every box, the tallest's, was quadratic too, in the
/// thin boxes a tall one's strip holds (review 5745584645: `"⸻"` and a
/// hundred `"|"` round a 20,000 sharp square, 28.9 pairs a box).
fn touch_scan<K: Copy>(boxes: &[(K, InkBox)], exempt: &impl Fn(K, K) -> bool, looked: &mut Looked) -> bool {
    let spread = |axis: usize| {
        let (lo, hi) = boxes
            .iter()
            .map(|(_, b)| b.0[axis])
            .filter(|v| v.is_finite())
            .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), v| {
                (lo.min(v), hi.max(v))
            });
        hi - lo
    };
    let axis = if spread(1) > spread(0) { 1 } else { 0 };
    let start = |i: usize| boxes[i].1 .0[axis];
    // Whether box `i` touches `j`, after it in the sweep's order, but for
    // a pair `exempt` excuses.
    let weigh = |i: usize, j: usize| {
        let ((k, a), (l, b)) = (boxes[i], boxes[j]);
        !exempt(k, l) && box_gap(a, b) <= TOUCH
    };
    let mut order: Vec<usize> = (0..boxes.len()).collect();
    order.sort_by(|&i, &j| start(i).total_cmp(&start(j)));

    // The sweep itself, while it looks at a few pairs a box: round a ring,
    // the few inks either side of each along the axis.
    let most = boxes.len().saturating_add(1).saturating_mul(SWEEP_PAIRS);
    let mut swept = 0;
    // The boxes the sweep has weighed against every box after them in its
    // order that starts within their reach: a prefix of its order.
    let mut done = vec![false; boxes.len()];
    let whole = 'sweep: {
        for (at, &i) in order.iter().enumerate() {
            let end = boxes[i].1 .1[axis];
            for &j in &order[at + 1..] {
                swept += 1;
                if swept > most {
                    break 'sweep false;
                }
                if !within_reach(end, start(j)) {
                    break;
                }
                if weigh(i, j) {
                    looked.swept += swept;
                    return true;
                }
            }
            done[i] = true;
        }
        true
    };
    looked.swept += swept;
    if whole {
        return false;
    }
    stripped(boxes, axis, exempt, &done, looked)
}

/// Whether two of `boxes` touch, as [`touch_scan`] asks, looked at in
/// strips across `axis` by class of height, as a hierarchical grid lays
/// them (rulings R48, R50.1), the pairs looked at added to `looked`.
///
/// Each box has a class, the least power of two as tall across the axis
/// as it and [`TOUCH`] are ([`strip_class`]), and lies in the strip of
/// its class its least corner across the axis falls in. Two boxes of a
/// class or finer that touch lie less than one strip of that class
/// apart, corner to corner, so in one of its strips or in two beside each
/// other. So each class's boxes are weighed against one another in its
/// strips, each strip with itself and the one after it; and against each
/// finer class's boxes, in whichever of two ways places fewer boxes —
/// each finer box placed in this class's strips, and weighed against the
/// strip before its own, its own and the one after; or each of this
/// class's boxes copied into every strip of the finer class it lies
/// across, with one more either side, and weighed against that strip's
/// finer boxes. Every pair is weighed at the class of the taller of the
/// two, and once. Within the strips weighed together the boxes are swept
/// as [`touch_scan`] sweeps them, each against those after it that start
/// within its reach.
///
/// So the looks are output-sensitive: a box looks only at inks near it,
/// of its own class or a coarser one, in the strips of that class round
/// it, which start within its reach along the axis or whose own reach
/// holds where it starts. No tall box makes the strips a thin one is
/// weighed in tall: a thin box is weighed against thin boxes in strips of
/// its own height, and against a tall one only in the strips the tall
/// one lies across. Where no two touch, which is when every look is made,
/// boxes of a class set more than [`TOUCH`] apart fit no more than a few
/// across the strips weighed together, each at least half a strip tall;
/// along the axis, within one box's reach, as many as its width holds of
/// theirs: font geometry, never the count of boxes nor the tallest's
/// height. Each box placed or copied counts as a look, and a class pair
/// places no more boxes than the finer class has, nor than its own
/// boxes' copies.
///
/// **What the sweep weighed is not weighed again** (#308, ruling
/// B15.2). The strips sweep in [`touch_scan`]'s order, by the same
/// reach, and weigh each pair once, from the box before the other in
/// that order: so a box `done` holds — one the sweep before them weighed
/// against every box after it within its reach before it stopped, a
/// prefix of its order — has no pair left to weigh, and never scans. A
/// box after it still weighs it, from its own side. Where lines are
/// stacked across the axis the sweep stops at [`SWEEP_PAIRS`] looks a
/// box with most of its boxes done, and the strips once weighed all of
/// them again: the quatrain outward round the 1,000 × 20 ellipse, `Fit`
/// at span ½ with a 40-byte ornament, its budget of 20,000 spent with
/// its 102 inks laid, looked at 537 pairs, 5.26 a box — the sweep's 207
/// and the strips' 330, 120 weighed and 210 at the end of a box's reach,
/// nearly all from boxes the sweep had done; with those left out, the
/// strips' 330 are 40, and the check's 247, 2.42 a box.
///
/// Cost: a sort of each class's boxes, and of the boxes each pair of
/// classes places, and the looks.
fn stripped<K: Copy>(
    boxes: &[(K, InkBox)],
    axis: usize,
    exempt: &impl Fn(K, K) -> bool,
    done: &[bool],
    looked: &mut Looked,
) -> bool {
    let across = 1 - axis;
    let class = |i: usize| strip_class(boxes[i].1 .1[across] - boxes[i].1 .0[across]);
    // Box `i` in the strip of class `class` its least corner across the
    // axis falls in.
    let placed = |i: usize, class: i32| {
        let (min, max) = boxes[i].1;
        Swept {
            // A strip past `i64`'s range is its end's, shared by every box
            // there.
            strip: (f64::from(min[across]) / strip_height(class)).floor() as i64,
            start: min[axis],
            end: max[axis],
            i,
        }
    };
    let by_strip = |a: &Swept, b: &Swept| a.strip.cmp(&b.strip).then_with(|| a.before(b));
    // `a` weighed against `after`, the boxes after it in the sweep's order,
    // while they start within its reach.
    let looks = Cell::new(0_usize);
    let scan = &mut |a: &Swept, after: &[Swept]| {
        if done[a.i] {
            return false;
        }
        for b in after {
            looks.set(looks.get() + 1);
            if !within_reach(a.end, b.start) {
                return false;
            }
            let ((k, p), (l, q)) = (boxes[a.i], boxes[b.i]);
            if !exempt(k, l) && box_gap(p, q) <= TOUCH {
                return true;
            }
        }
        false
    };

    // Each class's boxes in its own strips, finest first.
    let mut classes: Vec<(i32, usize)> = (0..boxes.len()).map(|i| (class(i), i)).collect();
    classes.sort_unstable();
    let mut levels: Vec<(i32, Vec<Swept>)> = Vec::new();
    let mut at = 0;
    while at < classes.len() {
        let class = classes[at].0;
        let end = at + classes[at..].iter().take_while(|c| c.0 == class).count();
        let mut own: Vec<Swept> = classes[at..end].iter().map(|&(_, i)| placed(i, class)).collect();
        own.sort_unstable_by(by_strip);
        levels.push((class, own));
        at = end;
    }
    looked.classes = levels.len();
    let mut touches = false;
    for (c, (class, own)) in levels.iter().enumerate() {
        touches = touches || within_strips(own, scan);
        for (fine, finer) in &levels[..c] {
            if touches {
                break;
            }
            let before = looks.get();
            // The cheaper of the two ways to weigh a finer class's boxes
            // against this one's: each of this class's boxes copied into
            // each of the finer class's strips it lies across, or each finer
            // box placed in this class's strips.
            // The strips round a box saturate at `i64`'s ends, as
            // `placed`'s do: a box further out than `i64` counts strips is
            // in its end's, and so is the one beside it.
            let spans = |i: usize| {
                let (min, max) = boxes[i].1;
                let strip = |at: f32| (f64::from(at) / strip_height(*fine)).floor() as i64;
                (
                    strip(min[across]).saturating_sub(1),
                    strip(max[across] + TOUCH).saturating_add(1),
                )
            };
            let copies = own.iter().try_fold(0_usize, |n, b| {
                let (low, high) = spans(b.i);
                let n = n
                    .saturating_add(usize::try_from(high.saturating_sub(low)).unwrap_or(usize::MAX))
                    .saturating_add(1);
                (n <= finer.len()).then_some(n)
            });
            touches = if copies.is_some() {
                let mut copied: Vec<Swept> = own
                    .iter()
                    .flat_map(|b| {
                        let (low, high) = spans(b.i);
                        (low..=high).map(move |strip| Swept { strip, ..*b })
                    })
                    .collect();
                copied.sort_unstable_by(by_strip);
                looked.stripped += copied.len();
                looked.across += copied.len();
                in_shared_strips(finer, &copied, scan)
            } else {
                let mut visiting: Vec<Swept> = finer.iter().map(|b| placed(b.i, *class)).collect();
                visiting.sort_unstable_by(by_strip);
                looked.stripped += visiting.len();
                looked.across += visiting.len();
                among_strips(&visiting, own, scan)
            };
            looked.across += looks.get() - before;
        }
        if touches {
            break;
        }
    }
    looked.stripped += looks.get();
    touches
}

/// The class of [`stripped`]'s strips a box `height` tall across the
/// axis is weighed in: the least power of two, as an exponent, no
/// shorter than its height and [`TOUCH`] with [`CELL_MARGIN`] to spare.
fn strip_class(height: f32) -> i32 {
    let tall = (f64::from(height) + f64::from(TOUCH)) * CELL_MARGIN;
    let class = tall.log2().ceil() as i32;
    if strip_height(class) < tall {
        class + 1
    } else {
        class
    }
}

/// How tall a strip of class `class` is ([`strip_class`]).
fn strip_height(class: i32) -> f64 {
    2.0_f64.powi(class)
}

/// The strips `order` runs over, sorted by strip and then in the sweep's
/// order: each strip's range, and the strip.
fn strip_runs(order: &[Swept]) -> impl Iterator<Item = (i64, Range<usize>)> + '_ {
    let mut at = 0;
    std::iter::from_fn(move || {
        let strip = order.get(at)?.strip;
        let end = at + order[at..].iter().take_while(|e| e.strip == strip).count();
        let run = (strip, at..end);
        at = end;
        Some(run)
    })
}

/// Whether two of `order`'s boxes touch, one class's in its strips
/// ([`stripped`]): each strip's boxes against one another and against
/// the strip after it's, by `scan`.
fn within_strips(order: &[Swept], scan: &mut impl FnMut(&Swept, &[Swept]) -> bool) -> bool {
    let runs: Vec<(i64, Range<usize>)> = strip_runs(order).collect();
    for (n, (strip, run)) in runs.iter().enumerate() {
        let here = &order[run.clone()];
        let beside = match runs.get(n + 1) {
            Some((next, next_run)) if strip.checked_add(1) == Some(*next) => &order[next_run.clone()],
            _ => &[][..],
        };
        if here.iter().enumerate().any(|(k, a)| scan(a, &here[k + 1..])) || between(here, beside, scan) {
            return true;
        }
    }
    false
}

/// Whether one of `finer`'s boxes touches one of `own`'s, both placed in
/// the strips of `own`'s class ([`stripped`]): each strip of `finer`'s
/// against the strips of `own`'s before it, at it and after it.
fn among_strips(finer: &[Swept], own: &[Swept], scan: &mut impl FnMut(&Swept, &[Swept]) -> bool) -> bool {
    let runs: Vec<(i64, Range<usize>)> = strip_runs(own).collect();
    let mut first = 0;
    for (strip, run) in strip_runs(finer) {
        let here = &finer[run];
        let lowest = strip.saturating_sub(1);
        while first < runs.len() && runs[first].0 < lowest {
            first += 1;
        }
        for (near, near_run) in &runs[first..] {
            if *near > strip.saturating_add(1) {
                break;
            }
            if between(here, &own[near_run.clone()], scan) {
                return true;
            }
        }
    }
    false
}

/// Whether one of `finer`'s boxes touches one of `copied`'s, both in the
/// strips of `finer`'s class, each copied box in each strip it lies
/// across ([`stripped`]): each strip's boxes of the two against each
/// other.
fn in_shared_strips(
    finer: &[Swept],
    copied: &[Swept],
    scan: &mut impl FnMut(&Swept, &[Swept]) -> bool,
) -> bool {
    let runs: Vec<(i64, Range<usize>)> = strip_runs(copied).collect();
    let mut first = 0;
    for (strip, run) in strip_runs(finer) {
        while first < runs.len() && runs[first].0 < strip {
            first += 1;
        }
        match runs.get(first) {
            Some((there, copies))
                if *there == strip && between(&finer[run], &copied[copies.clone()], scan) =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

/// Whether a box of `here` touches one of `there`, each in the sweep's
/// order: each box of either against those of the other after it in
/// that order, by `scan`.
fn between(here: &[Swept], there: &[Swept], scan: &mut impl FnMut(&Swept, &[Swept]) -> bool) -> bool {
    for (one, other) in [(here, there), (there, here)] {
        let mut first = 0;
        for a in one {
            while first < other.len() && other[first].before(a) == Ordering::Less {
                first += 1;
            }
            if scan(a, &other[first..]) {
                return true;
            }
        }
    }
    false
}

/// A box as [`stripped`] sweeps it: its strip, where it starts and ends
/// along the sweep's axis, and which box it is.
#[derive(Clone, Copy)]
struct Swept {
    strip: i64,
    start: f32,
    end: f32,
    i: usize,
}

/// Whether a box starting at `start` along the sweep's axis, after one
/// that ends at `end`, may touch it: no more than [`TOUCH`] past it, by
/// the subtraction [`box_gap`] makes — so a pair it reads as touching is
/// never passed over where `end + TOUCH` rounds below `start` (review
/// 5757429244: two inks 0.001 apart once `f32` subtracted them, at a
/// thousandth of a point's scale). Monotone in `start`, so a sweep in its
/// order stops at the first box past it.
fn within_reach(end: f32, start: f32) -> bool {
    (start - end).le(&TOUCH)
}

impl Swept {
    /// The sweep's order: by where each box starts, ties in their order.
    fn before(&self, other: &Swept) -> Ordering {
        self.start.total_cmp(&other.start).then(self.i.cmp(&other.i))
    }
}

/// `lines` cut to the longest run of their inks, the first line's then
/// the second's, of which no two touch ([`overlapping`]), and the halves
/// of the lines cut: the cheapest cut that leaves no ink touching, for a
/// frame whose work budget is spent before its last resorts held it
/// apart (rulings R38.1, R44.2). A line cut to no ink is left out.
///
/// Cost: a bisection of [`overlapping`]s over the frame's inks.
fn untouched(lines: &[Line], work: &Work) -> (Vec<Line>, Vec<usize>) {
    let total: usize = lines.iter().map(|l| l.tracked.boxes.len()).sum();
    let was_untouched = work.untouched.replace(true);
    #[cfg(test)]
    let (spent, reserved) = (work.spent.get(), work.reserved.replace(true));
    let cut_to = |m: usize| {
        let mut left = m;
        let mut out = Vec::new();
        for line in lines {
            if left == 0 {
                break;
            }
            let keep = left.min(line.tracked.boxes.len());
            left -= keep;
            let mut line = line.clone();
            if keep < line.tracked.boxes.len() {
                line.tracked.glyphs.truncate(line.tracked.marks[keep]);
                line.tracked.boxes.truncate(keep);
                line.tracked.marks.truncate(keep);
            }
            out.push(line);
        }
        out
    };
    // Apart with no ink, touching with all; the longest run apart lies
    // between.
    let (mut apart, mut over) = (0, total);
    while over - apart > 1 {
        let mid = apart + (over - apart) / 2;
        // Each look cuts the lines again: as much work as weighing them.
        work.take(weighing_steps(mid));
        if overlapping(&cut_to(mid), work) {
            over = mid;
        } else {
            apart = mid;
        }
    }
    let kept = cut_to(apart);
    work.untouched.set(was_untouched);
    #[cfg(test)]
    {
        work.reserved.set(reserved);
        let taken = work.spent.get() - spent;
        UNTOUCHED_TAKEN.with(|most| {
            if taken > most.get().0 {
                most.set((taken, untouched_steps(total, work.classes.get())));
            }
        });
    }
    let cut = lines
        .iter()
        .enumerate()
        .filter(|(k, l)| {
            kept.get(*k)
                .is_none_or(|c| c.tracked.boxes.len() < l.tracked.boxes.len())
        })
        .map(|(_, l)| l.half)
        .collect();
    (kept, cut)
}

/// One end of a bracket [`falsi`] closes: where, the function's value
/// there, and what the function made there.
type End<T> = (f32, f32, T);

/// The root of a function falling through a bracket — positive at
/// `low`, not positive at `high`, each an [`End`] — by the Illinois
/// regula falsi: each probe where the line through the bracket's ends
/// crosses zero, the value at an end kept twice running halved, so a
/// bend in the function cannot hold one end still. A probe that would
/// not fall strictly inside the bracket — an end that is not finite, a
/// line that crosses outside — is taken at the middle instead. It stops
/// at a probe within `tolerance` of zero, at a bracket no probe can
/// narrow (the middle is an end: no change) or no wider than `width` —
/// a function with a step in it, as a line's length is where a letter
/// crosses a corner, need never come within tolerance — or after `rounds` probes,
/// and returns the probe within tolerance, or else the low end: the
/// root approached from where the function is still positive.
///
/// `f` returns a value that is a number: the caller says which side a
/// value that is not one reads as.
///
/// Cost: `rounds` calls of `f` at most, and as few as one where the
/// function is near a line — what a line's length is in its gap, and
/// its centering in its start, on any path but a sharp bend.
fn falsi<T>(
    mut f: impl FnMut(f32) -> (f32, T),
    mut low: End<T>,
    mut high: End<T>,
    tolerance: f32,
    width: f32,
    rounds: usize,
    stop: &dyn Fn() -> bool,
) -> (f32, T) {
    // The values the line is drawn through: an end's own, halved while
    // the other end moves and it does not.
    let (mut at_low, mut at_high) = (low.1, high.1);
    let mut kept: Option<bool> = None;
    for _ in 0..rounds {
        // The frame's work budget spent: the bracket as it stands
        // (ruling R44.2).
        if stop() {
            break;
        }
        let mid = low.0.midpoint(high.0);
        if !(mid > low.0 && mid < high.0) || high.0 - low.0 <= width {
            break;
        }
        let crossing = low.0 + (high.0 - low.0) * at_low / (at_low - at_high);
        let x = if at_low.is_finite() && at_high.is_finite() && crossing > low.0 && crossing < high.0 {
            crossing
        } else {
            mid
        };
        let (value, made) = f(x);
        if value > 0.0 {
            let near = value <= tolerance;
            low = (x, value, made);
            at_low = value;
            if kept == Some(true) {
                at_high *= 0.5;
            }
            kept = Some(true);
            if near {
                return (low.0, low.2);
            }
        } else {
            let near = -value <= tolerance;
            high = (x, value, made);
            at_high = value;
            if kept == Some(false) {
                at_low *= 0.5;
            }
            kept = Some(false);
            if near {
                return (high.0, high.2);
            }
        }
    }
    (low.0, low.2)
}

/// How near its part's end a line's last ink is laid, by arc length, in
/// points: [`solve_tracking`]'s tolerance, at most a millionth of a
/// point of tracking per gap on a line of a hundred.
const SHORT_TOLERANCE: f32 = 1e-4;

/// How near its part's end, in points, a line of `steps` gaps whose
/// part ends at `end` is laid: [`SHORT_TOLERANCE`] where the path's
/// floats resolve it ([`resolved`]), but no finer than the line's letters
/// are set — each to within the pairwise rule's tolerance, so the line's
/// length moves by up to that many times its gaps as its gap moves, and a
/// solve held finer chases that round after round (ruling R43).
fn line_tolerance(steps: usize, end: f32) -> f32 {
    resolved(SHORT_TOLERANCE, end).max(steps.max(1) as f32 * INK_TOLERANCE)
}

/// How narrow a line's tracking bracket closes to, in points of gap: a
/// tenth of [`GAP_TOLERANCE`], what the gap a line has is judged to.
const GAP_PRECISION: f32 = 0.1 * GAP_TOLERANCE;

/// The least gap at which `track` lays a line's last ink at its part's
/// end — [`Tracked::short`] no longer positive, the room it leaves
/// shrinking as the gap grows — and the line laid at it: 0 where the
/// line fills its part at no gap, and at most about `2^TRACK_DOUBLINGS`.
/// `steps` is how many gaps the line has, each letter's but the first and
/// each space's — what its length grows by per point of gap on a
/// straight path.
///
/// The line's length is its inks and spaces and `steps` times its gap,
/// bent only by the path under it: so the first probe is that line's
/// root, its room at no gap shared among its gaps, aimed a hair past it
/// so it brackets the root, and [`falsi`] closes the bracket from there
/// (ruling R38.3). `end` is where the part ends, what the tolerance on
/// the line's end is resolved against ([`resolved`]).
///
/// With `warm`, a gap near the root — the line's last lay's, moved by
/// its part's change in length (ruling R43) — that is probed first, and
/// then the gap the straight path's slope from it gives, aimed a hair
/// past the root, toward it: where the two bracket the root, [`falsi`]
/// closes it from there, and the line is laid in two or three tracks;
/// where they do not, the solve starts afresh.
///
/// Cost: one [`track`] at no gap, one per bracket widening (none on a
/// straight path), and [`falsi`]'s, at most [`TRACK_ROUNDS`]; two more
/// with `warm`, where they do not bracket the root.
fn solve_tracking<T>(
    track: impl Fn(f32) -> T,
    short_of: impl Fn(&T) -> f32,
    steps: usize,
    end: f32,
    warm: Option<f32>,
    stop: &dyn Fn() -> bool,
) -> (f32, T) {
    let per_gap = steps.max(1) as f32;
    // The bracket closes no finer than the line's precision spread over
    // its gaps: past it, a narrower bracket moves the line's end by less
    // than its letters are set to.
    let tolerance = line_tolerance(steps, end);
    let width = GAP_PRECISION.max(tolerance / per_gap);
    // A room that is not a number reads as past the end.
    let short = |t: &T| {
        let short = short_of(t);
        if short.is_nan() {
            f32::NEG_INFINITY
        } else {
            short
        }
    };
    if let Some(g0) = warm.filter(|g| g.is_finite() && *g > 0.0) {
        let first = track(g0);
        let v0 = short(&first);
        if v0.abs() <= tolerance {
            return (g0, first);
        }
        // On along the straight path's slope, a hair past the root.
        let toward = g0 + v0 / per_gap;
        let g1 = if v0 > 0.0 {
            toward * (1.0 + 1e-3) + f32::MIN_POSITIVE
        } else {
            toward * (1.0 - 1e-3)
        };
        if g1.is_finite() && g1 > 0.0 {
            let second = track(g1);
            let v1 = short(&second);
            if v1.abs() <= tolerance {
                return (g1, second);
            }
            let bracket = match (v0 > 0.0, v1 > 0.0) {
                (true, false) => Some(((g0, v0, first), (g1, v1, second))),
                (false, true) => Some(((g1, v1, second), (g0, v0, first))),
                _ => None,
            };
            if let Some((low, high)) = bracket {
                return falsi(
                    |g| {
                        let t = track(g);
                        (short(&t), t)
                    },
                    low,
                    high,
                    tolerance,
                    width,
                    TRACK_ROUNDS,
                    stop,
                );
            }
        }
    }
    let at_zero = track(0.0);
    // No room even at no gap, or a room that is not a number: no gap.
    if short(&at_zero).partial_cmp(&0.0) != Some(Ordering::Greater) {
        return (0.0, at_zero);
    }
    let aim = |g: f32| g * (1.0 + 1e-3) + f32::MIN_POSITIVE;
    let mut low = (0.0_f32, short(&at_zero), at_zero);
    let mut g = aim(low.1 / per_gap);
    for round in 0..TRACK_DOUBLINGS {
        if !g.is_finite() || stop() {
            break;
        }
        let tracked = track(g);
        let value = short(&tracked);
        if value <= 0.0 {
            if -value <= tolerance {
                return (g, tracked);
            }
            return falsi(
                |g| {
                    let t = track(g);
                    (short(&t), t)
                },
                low,
                (g, value, tracked),
                tolerance,
                width,
                TRACK_ROUNDS,
                stop,
            );
        }
        if value <= tolerance {
            return (g, tracked);
        }
        // Still short: on along the line through the last two probes,
        // at least an eighth further, at least twice as far once a few
        // probes have not reached it, at most four times.
        let fall = (low.1 - value) / (g - low.0);
        let line = if fall > 0.0 {
            g + value / fall
        } else {
            f32::INFINITY
        };
        let least = if round < 4 { 1.125 } else { 2.0 };
        let next = aim(line).clamp(g * least, g * 4.0);
        low = (g, value, tracked);
        g = next;
    }
    (low.0, low.2)
}

/// How much further than the gap `g` the next ink is set where a line
/// moves along `moves`: letters one above another read as closer than
/// letters side by side at the same gap, so the gap has a floor, nothing
/// on the level and `stacked` upright, growing with the square of how
/// steep the line runs.
fn stacked_air(stacked: f32, moves: Vec2, g: f32) -> f32 {
    let long = moves.length_squared();
    if stacked > 0.0 && long > 0.0 {
        (stacked * moves.y * moves.y / long - g).max(0.0)
    } else {
        0.0
    }
}

/// A line's letters' mean ink half size and their font's own gap — their
/// mean side bearings; `None` without a letter.
fn letters_of(clusters: &[Cluster]) -> Option<(Vec2, f32)> {
    let letters: Vec<(f32, Ink)> = clusters
        .iter()
        .filter(|c| !c.blank)
        .filter_map(|c| c.ink.map(|i| (c.advance, i)))
        .collect();
    if letters.is_empty() {
        return None;
    }
    let count = letters.len() as f32;
    let half = letters.iter().map(|(_, i)| (i.max - i.min) * 0.5).sum::<Vec2>() / count;
    let gap = letters.iter().map(|(a, i)| a - (i.max.x - i.min.x)).sum::<f32>() / count;
    Some((half, gap))
}

/// The most times a frame's lines are laid again at the offset their
/// last lay wanted, in one solve of the frame's band curve
/// ([`Layout::lay_clear`], #308). Each lay moves the letters along their
/// halves by a little of what the offset moved — the curve's length
/// changes by the offset's change times how far a half turns under its
/// line, and that is spread over the line's gaps — so the offset the
/// frame's inks want settles in a few.
const OFFSET_ROUNDS: usize = 4;

/// How near the offset a frame is laid at must be to the one its inks
/// want for the frame to keep it, in points ([`Layout::lay_clear`],
/// #308): a hundredth of a point, which its nearest ink may stand off the
/// outline, or into its gap, by no more — where the coordinates its inks
/// are set at resolve that ([`Halves::offset_tolerance`], #362).
const OFFSET_TOLERANCE: f32 = 1e-2;

/// The offset off the outline a frame's band curve wants, from how far
/// its inks reach toward the outline and away from it as they lie
/// (`reaches`, and `side`, the side ornament's as its last fill laid it;
/// #308, ruling B15.1): outward, the most any reaches toward it, so that
/// its nearest ink touches the outline, the frame's gap from what it
/// frames (the outline is the frame's offset by its inset and gap);
/// inward, the frame's ink band centered on the outline, as far past it
/// as short of it. Not a number with no ink.
fn offset_from(reaches: &[Reach], outward: bool, side: Option<SideWant>) -> f32 {
    let mut toward = reaches.iter().map(|r| r.toward).fold(f32::NEG_INFINITY, f32::max);
    let mut away = reaches.iter().map(|r| r.away).fold(f32::NEG_INFINITY, f32::max);
    if let Some(side) = side {
        toward = toward.max(side.toward);
        away = away.max(side.away);
    }
    if toward == f32::NEG_INFINITY {
        return f32::NAN;
    }
    if outward {
        toward
    } else {
        0.5 * (toward - away)
    }
}

/// The most offsets a frame is laid at, its clearance held, to close in on
/// the one its inks want where [`OFFSET_ROUNDS`] may not settle it
/// ([`Layout::clear_at`], #400): the bracket halves every third lay at
/// least ([`Tried`]), so this many halve one a thousand points wide to
/// [`OFFSET_TOLERANCE`].
const CLOSING_ROUNDS: usize = 52;

/// The offsets a frame's band curve has been tried at ([`solve_offset`]),
/// as far as the next is aimed by them: the last, and the bracket the
/// answer lies in — the last offset whose inks wanted more, and the last
/// whose inks wanted less, once there is one of each.
///
/// The next is where the line through the last two misses crosses none
/// ([`next_offset`]), but the middle of the bracket where that lies
/// outside it, or where two rounds have not halved it (#400): round a
/// sharp corner the offset wanted falls by many times what the curve
/// moved by, and the line alone circles the answer. Where the offset
/// wanted jumps past the one laid at, no offset is the answer, and the
/// bracket closes on the jump.
#[derive(Default)]
struct Tried {
    last: Option<(f32, f32)>,
    /// The offsets that wanted more and less.
    short: Option<f32>,
    past: Option<f32>,
    /// The bracket's width one round ago and two.
    widths: [Option<f32>; 2],
}

impl Tried {
    /// The offset to try after `offset`, which missed by `miss`, held to
    /// within `bound` of none ([`held_offset`]).
    fn next(&mut self, (offset, miss): (f32, f32), bound: f32) -> f32 {
        *(if miss > 0.0 {
            &mut self.short
        } else {
            &mut self.past
        }) = Some(offset);
        let aimed = next_offset(offset, miss, self.last, offset + miss, bound);
        self.last = Some((offset, miss));
        let (Some(short), Some(past)) = (self.short, self.past) else {
            return aimed;
        };
        let width = (past - short).abs();
        let slow = self.widths[1].is_some_and(|before| width > 0.5 * before);
        self.widths = if slow {
            [Some(0.5 * width), None]
        } else {
            [Some(width), self.widths[0]]
        };
        let inside = aimed > short.min(past) && aimed < short.max(past);
        if slow || !inside {
            short + 0.5 * (past - short)
        } else {
            aimed
        }
    }

    /// Whether the bracket is no wider than `tolerance`.
    fn closed(&self, tolerance: f32) -> bool {
        matches!((self.short, self.past), (Some(short), Some(past)) if (past - short).abs() <= tolerance)
    }
}

/// Whether a frame laid at one offset, given with by how much it misses
/// what its inks want, is kept before one laid at another, neither at it.
/// `outward`, one whose every ink clears the outline — it wants less than
/// it has — before one with an ink across it, and of two that clear the
/// one nearer the outline (#400); otherwise the one that misses by less.
fn nearer((offset, miss): (f32, f32), (held, missed): (f32, f32), outward: bool) -> bool {
    match (outward && miss < 0.0, outward && missed < 0.0) {
        (true, true) => offset < held,
        (false, false) => miss.abs() < missed.abs(),
        (clears, _) => clears,
    }
}

/// The offset a frame's band curve settles at, and the frame laid there
/// (#308): where the offset its lay wants ([`offset_from`], by `wants`)
/// is the offset it was laid at, to `tolerance`. `lay` lays the frame at
/// an offset, given the lay before when there is one. The first lay is
/// at `start`, the second at the offset the first wants, and each after
/// where the line through the last two lays' misses — the offset wanted
/// less the offset laid at — crosses none (the secant), within the
/// bracket the misses set ([`Tried`]): round a tight
/// bend the ink nearest the outline turns with its line's letters, and
/// the offset it wants swings past where it was laid by more than the
/// change, so laying the frame again at what the last wanted would
/// circle the answer and never reach it. Each offset tried is held to
/// within `bound` of none ([`held_offset`], rulings B46.2, B46.3), which
/// no offset the frame's inks want lies past.
/// `rounds` lays at most, fewer with `stop` or where the bracket closes on
/// a jump; the [`nearer`] lay, for a frame laid `outward` or not, is kept.
/// A miss that is not a number — no ink — keeps the lay.
///
/// Cost: `lay`'s, once for each offset tried.
#[allow(clippy::too_many_arguments)] // What to solve, how near and how long, and the lay.
pub(crate) fn solve_offset<T: Clone>(
    start: f32,
    bound: f32,
    tolerance: f32,
    rounds: usize,
    outward: bool,
    mut lay: impl FnMut(f32, Option<&T>) -> T,
    wants: impl Fn(&T) -> f32,
    stop: &dyn Fn() -> bool,
) -> (f32, T) {
    let mut offset = held_offset(start, bound);
    let mut laid = lay(offset, None);
    let mut best: Option<((f32, f32), T)> = None;
    let mut tried = Tried::default();
    for round in 1..=rounds {
        let wanted = wants(&laid);
        if !wanted.is_finite() {
            return (offset, laid);
        }
        let miss = wanted - offset;
        if miss.abs() <= tolerance {
            return (offset, laid);
        }
        if best
            .as_ref()
            .is_none_or(|(held, _)| nearer((offset, miss), *held, outward))
        {
            best = Some(((offset, miss), laid.clone()));
        }
        let next = tried.next((offset, miss), bound);
        if round == rounds || tried.closed(tolerance) || stop() {
            break;
        }
        offset = next;
        laid = lay(offset, Some(&laid));
    }
    match best {
        Some(((offset, _), laid)) => (offset, laid),
        None => (offset, laid),
    }
}

/// The semi-axes of the bends of the outline `walk` runs round, which the
/// inks of a frame laid outward clear ([`Reach::of`]): `None` inward,
/// where a frame's ink band is centered on the outline. O(1).
fn bends_cleared(walk: &PathWalk<'_>) -> Option<Vec2> {
    walk.outward.then(|| walk.path.bend_axes())
}

/// The walk a line is tracked along on `path`.
fn line_walk<'p>(path: &'p ArcPath, run: &ShapedRun, outward: bool) -> PathWalk<'p> {
    PathWalk {
        path,
        memo: None,
        work: None,
        line_height: run.line_height,
        outward,
        limit: f32::INFINITY,
        level: false,
        ornament: true,
        baseline: run.baseline(),
        pins: &[],
    }
}

/// The frame's side ornament (ruling R33.1): its run (`run` and one
/// shaped copy of the ornament at the size the x-height cap sets, a line
/// of its own) and the ornament's glyphs in it. `None` without sides,
/// or when the ornament shapes to nothing. Its shaping and inking are
/// counted in `work` (ruling R46.1).
fn side_run(
    run: &ShapedRun,
    sides: &Option<(String, Rgba)>,
    flow: &ResolvedText,
    fs: &mut FontSystemLease,
    work: &Work,
) -> Option<(ShapedRun, Range<usize>)> {
    let (content, color) = sides.as_ref()?;
    let size = run
        .glyphs
        .iter()
        .filter(|g| g.span != FILLER_SPAN)
        .map(|g| g.size)
        .fold(0.0_f32, f32::max);
    if size.partial_cmp(&0.0) != Some(Ordering::Greater) {
        return None;
    }
    let at = |text: &str, size: f32, fs: &mut FontSystemLease| {
        let style = ResolvedText {
            size: FontSize::Pt(size),
            ..flow.clone()
        };
        let shaped = shape_run(
            &[FlowSpan {
                text,
                style: &style,
                link: None,
            }],
            1.0,
            fs,
        );
        #[cfg(test)]
        note_reshape();
        work.shaped(&shaped);
        work.inked(&shaped);
        let fsys = fs.fonts();
        inked(&shaped, fsys)
            .glyphs
            .iter()
            .filter_map(|g| g.ink.map(|i| i.max.y - i.min.y))
            .fold(0.0_f32, f32::max)
    };
    let x_height = at("x", size, fs);
    let tall = at(content, size, fs);
    let ornament = if tall > x_height && tall > 0.0 && x_height > 0.0 {
        size * x_height / tall
    } else {
        size
    };
    let style = ResolvedText {
        size: FontSize::Pt(ornament),
        color: *color,
        ..flow.clone()
    };
    let fsys = fs.fonts();
    let (with, _) = reshape(run, 1.0, Some((content.as_str(), &style)), fsys);
    #[cfg(test)]
    note_reshape();
    work.shaped(&with);
    let start = with.glyphs.iter().position(|g| g.span == FILLER_SPAN)?;
    let range = start..with.glyphs.len();
    Some((with, range))
}

impl Layout<'_> {
    /// Line `p` cut at its end to the longest prefix of whole clusters
    /// that its half less `clear` holds at its font's own gap — its
    /// trailing spaces left out, at least its first cluster kept — or
    /// `None` when it holds the whole line (ruling R34: a `Once` frame
    /// never cuts text its half holds).
    ///
    /// Cost: a bisection of [`track`]s over the line's clusters.
    fn cut(&self, run: &ShapedRun, p: &Prepared, clear: [f32; 2]) -> Option<Prepared> {
        let kept = self.held(run, p.half, &p.clusters, p.natural_gap, clear)?;
        self.prepare_clusters(run, p.half, kept, true)
    }

    /// The longest prefix of whole `clusters` that half `half` less
    /// `clear` holds at gap `gap`, its trailing spaces left out and at
    /// least its first cluster kept: [`cut`](Self::cut)'s, before the
    /// line is prepared. `None` when it holds them all, or there is
    /// nothing to cut.
    fn held(
        &self,
        run: &ShapedRun,
        half: usize,
        clusters: &[Cluster],
        gap: f32,
        clear: [f32; 2],
    ) -> Option<Vec<Cluster>> {
        let (lo, hi) = self.room(half, clear);
        // Each prefix measured on the frame's band curve as it stands
        // (#308).
        let fits = |k: usize| {
            let kept = trimmed(&clusters[..k]);
            kept.is_empty() || self.reach(half, run, kept, lo, gap) <= hi - lo + resolved(SLIDE_TOLERANCE, hi)
        };
        let n = clusters.len();
        if fits(n) {
            return None;
        }
        // `fits` holds for no clusters and fails for all of them; the
        // longest prefix it holds for lies between.
        let (mut held, mut over) = (0, n);
        while over - held > 1 && !self.spent_all() {
            let mid = held + (over - held) / 2;
            if fits(mid) {
                held = mid;
            } else {
                over = mid;
            }
        }
        let kept = trimmed(&clusters[..held.max(1)]).to_vec();
        let kept = if kept.is_empty() {
            clusters[..1].to_vec()
        } else {
            kept
        };
        // Nothing left to cut: a line of one cluster its half cannot
        // hold is laid pressed.
        (kept.len() != n).then_some(kept)
    }
}

impl Layout<'_> {
    /// Line `i` of `lines` cut at its end to the longest prefix of whole
    /// clusters with which no two of the frame's inks touch, its
    /// clearance found again ([`lay_clear`](Self::lay_clear)) — `None`
    /// for the line when only leaving it out does so — or `None` when
    /// even leaving it out leaves two inks touching (ruling R38.1).
    ///
    /// The prefix is bisected on a cheap look (ruling R42.1): the frame
    /// with the line cut to it, laid once against the clearance `held`,
    /// and whether two of its inks touch. The clearance search runs once,
    /// on the prefix chosen; only where its inks touch even so is the
    /// prefix bisected again below it on whole searches.
    ///
    /// Cost: a bisection of [`lay`](Self::lay)s over the line's clusters
    /// and one clearance search; where that search's inks touch, a
    /// bisection of clearance searches below the prefix.
    fn cut_apart(
        &self,
        run: &ShapedRun,
        lines: &[Prepared],
        i: usize,
        side: Option<(&ShapedRun, &Range<usize>)>,
        span: f32,
        held: Clear,
    ) -> Option<(Option<Prepared>, Cleared)> {
        let p = &lines[i];
        // The frame with line `i` cut to its first `k` clusters: the
        // line, `None` when it is left out, and the frame's lines.
        let frame_of = |k: usize| {
            let kept = trimmed(&p.clusters[..k]).to_vec();
            let line = if kept.is_empty() {
                None
            } else {
                self.prepare_clusters(run, p.half, kept, true)
            };
            let mut frame = lines.to_vec();
            match &line {
                Some(shorter) => frame[i] = shorter.clone(),
                None => {
                    frame.remove(i);
                }
            }
            (line, frame)
        };
        // That frame, its clearance found again, when no two of its inks
        // touch.
        let apart = |k: usize| {
            let (line, frame) = frame_of(k);
            let cleared = self.lay_clear(run, &frame, side, span, [[0.0; 2]; 2], BACKTRACKS);
            (!overlapping(&cleared.lines, &self.work)).then_some((line, cleared))
        };
        // That frame laid once against the clearance held: whether no two
        // of its inks touch.
        let looks_apart = |k: usize| {
            let (_, frame) = frame_of(k);
            !overlapping(
                &self.lay(run, &frame, held, span, &mut LayMemo::default()),
                &self.work,
            )
        };
        // Apart with none of the line's clusters, touching with all of
        // them; the longest prefix apart lies between.
        let (mut chosen, mut over) = (0, p.clusters.len());
        while over - chosen > 1 && !self.spent_all() {
            let mid = chosen + (over - chosen) / 2;
            if looks_apart(mid) {
                chosen = mid;
            } else {
                over = mid;
            }
        }
        if let Some(found) = apart(chosen) {
            return Some(found);
        }
        if chosen == 0 {
            return None;
        }
        // The look misled: the prefix is bisected below it on whole
        // clearance searches.
        let mut best = apart(0)?;
        let (mut held_k, mut over) = (0, chosen);
        while over - held_k > 1 && !self.spent_all() {
            let mid = held_k + (over - held_k) / 2;
            match apart(mid) {
                Some(found) => (held_k, best) = (mid, found),
                None => over = mid,
            }
        }
        Some(best)
    }
}

impl Layout<'_> {
    /// The frame's side ornament, `drawn`'s glyphs over `range`, laid round
    /// the junctions `lines` leave on the frame's band curve as it stands
    /// (ruling R33.1): each arc filled ([`SideArc::fill`]), its glyphs
    /// placed after the text's and within the glyph cap — an arc the frame
    /// cannot afford to lay and check left empty, or kept short, and an
    /// arc whose copies would touch the text, the copies already laid, or
    /// one another but for neighbors left empty, each reported. With what
    /// the copies kept want of the frame's offset (#308).
    ///
    /// The copies are held apart on the boxes the lay set their inks at, as
    /// the text's are ([`Tracked::boxes`]), so the touch check weighs one
    /// measure (#362), the one [`held_apart`] holds the first copy apart
    /// from the text in. A glyph's box as placed takes up to three more
    /// roundings a corner where its pen is set, each half a spacing of the
    /// `f32`s it lies at, which that floor does not cover: weighed so, far
    /// out a copy set its gap from a text ink could read as touching it.
    ///
    /// Cost: each arc's fill and one touch check of it.
    fn lay_sides(&self, drawn: &ShapedRun, range: &Range<usize>, lines: &[Line]) -> LaidSides {
        let mut out = LaidSides {
            glyphs: Vec::new(),
            losses: Vec::new(),
            want: None,
            arcs: Vec::new(),
        };
        let sides = &mut out.glyphs;
        // The inks of the copies laid, where the lay set them.
        let mut side_boxes: Vec<InkBox> = Vec::new();
        let text_len: usize = lines.iter().map(|l| l.tracked.glyphs.len()).sum();
        let side = SideOrnament::new(self, drawn, range.clone());
        let target = lines.iter().map(|l| l.gap).sum::<f32>() / lines.len().max(1) as f32;
        let text_boxes: Vec<InkBox> = lines
            .iter()
            .flat_map(|l| l.tracked.boxes.iter().copied())
            .collect();
        side.beside(&text_boxes);
        for (at, from, to) in side_arcs(lines, self.halves.length) {
            let budget = glyph_cap().saturating_sub(text_len + sides.len());
            // An arc the frame cannot afford to take and lay a copy along
            // is left empty, and reported, as one it cannot afford the
            // floor's row of is (#313).
            if !side.affords_arc() {
                out.losses
                    .extend((0..2).filter(|&j| at[j]).map(|j| (j, SideLoss::Empty)));
                continue;
            }
            let Some(arc) = side.arc(from, to) else {
                continue;
            };
            let before = sides.len();
            let kept = side_boxes.len();
            side.base.set(text_boxes.len().saturating_add(kept));
            // An arc the frame cannot afford to lay and check is left
            // empty, or kept short, and reported (rulings R47.2, R48.2,
            // R50.5).
            let loss = arc.fill(target, budget, sides, &mut side_boxes);
            if loss == Some(SideLoss::Empty) {
                out.losses
                    .extend((0..2).filter(|&j| at[j]).map(|j| (j, SideLoss::Empty)));
                continue;
            }
            // An arc whose copies would touch the text, the copies
            // already laid, or one another but for neighbors — round
            // an outline thinner than its lines, inward, where an arc
            // folds back across itself — is left empty, and reported
            // (ruling R35.2).
            let (laid, boxes) = side_boxes.split_at(kept);
            // Keyed by which they are — the text's, the copies already
            // laid, this arc's — and where among them.
            let keyed = text_boxes
                .iter()
                .map(|b| (0, *b))
                .chain(laid.iter().map(|b| (1, *b)))
                .enumerate()
                .map(|(i, (from, b))| ((from, i), b))
                .chain(boxes.iter().enumerate().map(|(i, b)| ((2, i), *b)))
                .collect();
            let touches = touching(
                keyed,
                |(a, i), (b, j)| {
                    if a == 2 && b == 2 {
                        i.abs_diff(j) <= 1
                    } else {
                        a != 2 && b != 2
                    }
                },
                &self.work,
            );
            let looks = self.work.looks.get();
            self.work.looks.set(Looks {
                classes: looks.classes.max(self.work.last_classes.get()),
                ..looks
            });
            if touches {
                sides.truncate(before);
                side_boxes.truncate(kept);
                out.losses
                    .extend((0..2).filter(|&j| at[j]).map(|j| (j, SideLoss::Empty)));
                continue;
            }
            if let Some(loss) = loss {
                out.losses.extend((0..2).filter(|&j| at[j]).map(|j| (j, loss)));
            }
            if let Some(reached) = arc.reached.get().filter(|_| sides.len() > before) {
                out.want = Some(out.want.map_or(reached, |want| want.with(reached)));
                out.arcs.push((at, before..sides.len(), reached));
            }
        }
        out
    }
}

/// The most offsets a frame is laid at in climbing to the nearest one it
/// stands at ([`Layout::nearest`], #400), and the share of the way from
/// the least its inks can want to the offset it stood at that each is past
/// the last by, at least.
const CLIMB_ROUNDS: usize = 64;

/// The glyph steps a frame may have taken in all while it is still
/// searched for a nearer place on no other sign than that its offset was
/// closed in on ([`Layout::nearest`], #400). Two in three such searches
/// find none, and the longest texts take the most: past this the frame
/// keeps the place it has. A place found before it is still halved back to
/// the nearest beside it: a few lays more.
pub(crate) const CLOSED_IN_STEPS: usize = 32_000;

/// A frame as it stands on its band curve ([`Layout::nearest`]).
struct Stand<'a> {
    lines: &'a [Line],
    met: [bool; 2],
    sides: Option<&'a LaidSides>,
}

impl Stand<'_> {
    /// The most its lines' inks reach toward the outline, and the most its
    /// lines' and its side copies' do ([`offset_from`]). Not a number with
    /// no ink.
    fn wants(&self) -> (f32, f32) {
        let reaches: Vec<Reach> = self
            .lines
            .iter()
            .flat_map(|l| l.tracked.reaches.iter().copied())
            .collect();
        let copies = self.sides.and_then(|laid| laid.want);
        (
            offset_from(&reaches, true, None),
            offset_from(&reaches, true, copies),
        )
    }

    /// How many junctions have no copy, those the curve at `offset` leaves
    /// a copy across the outline round among them.
    fn empty(&self, offset: f32) -> usize {
        self.sides.map_or(0, |laid| {
            let lost = |j: usize| laid.losses.contains(&(j, SideLoss::Empty));
            let across = |j: usize| {
                laid.arcs
                    .iter()
                    .any(|(at, _, want)| at[j] && want.toward > offset)
            };
            (0..2).filter(|&j| lost(j) || across(j)).count()
        })
    }

    /// Whether a line is pressed ([`Line`]).
    fn pressed(&self) -> bool {
        self.lines.iter().any(|l| l.pressed)
    }
}

impl Layout<'_> {
    /// The least offset off the outline the inks of `lines` can want,
    /// outward, wherever on its flats and its tips each lies: the most any
    /// asks for at the one it asks least at ([`Reach::of`]). Beside the
    /// outline an ink asks for half its width; above or below it, on the
    /// side its letter stands clear of the band curve on, for how far it
    /// reaches past the curve, less than none where it reaches short of it.
    ///
    /// Cost: O(clusters).
    fn least(&self, run: &ShapedRun, lines: &[Prepared]) -> f32 {
        let band = self.band();
        let mut wants = Vec::new();
        for line in lines {
            let walk = self.walk(line.half, run);
            wants.extend(
                line.clusters
                    .iter()
                    .filter(|c| inks(c))
                    .filter_map(|c| match walk.body_of(c) {
                        Body::Inked { ink, .. } => {
                            let half = 0.5 * (ink.max - ink.min);
                            let rise =
                                0.5 * (ink.min.y + ink.max.y) - band.anchor(&run.glyphs[c.glyphs.start], ink);
                            Some(half.x.min(half.y - rise.abs()))
                        }
                        Body::Boxed { .. } => None,
                    }),
            );
        }
        self.work.walked(wants.len());
        wants.into_iter().fold(f32::NEG_INFINITY, f32::max)
    }

    /// Outward, the frame laid at the nearest offset found at which every
    /// ink of its lines clears the outline and it keeps its side copies
    /// round as many junctions as it can (#400; rulings B15.1, R48.3), and
    /// its offset set to that; `None`, with its offset as it was, where no
    /// nearer one is found, or none is looked for: where an ink of the
    /// frame as it stands (`held`) touches the outline, none crosses it,
    /// and its offset was not closed in on ([`Layout::closed_in`]). None
    /// that presses a line, or leaves a junction short of a break, that
    /// `held` does not; nor one whose lay the budget ran out in, which is
    /// short of what the search did not reach, not all of it counted here
    /// (an arc's copies stopped short, [`SideLoss::Short`]).
    ///
    /// **What it promises.** What a frame wants of its offset is neither
    /// monotone in the offset it is laid at nor continuous: a hair further
    /// out, a letter crosses a corner or a side arc takes one more copy,
    /// every ink moves along, and the frame may want points more, or less.
    /// So the offsets it stands at may be several ranges with gaps between,
    /// its nearest ink may touch the outline at none of them, and no search
    /// short of laying every one finds the least for certain. This climbs
    /// from the least the inks can want ([`Layout::least`]), below zero
    /// where they reach short of the band curve, each offset past the last
    /// by half of what the frame laid there wants more, a [`CLIMB_ROUNDS`]th
    /// of the way to the offset it stood at the least, to the first it
    /// stands at; and halves the step back until it is no wider than the
    /// offset's tolerance. So a frame it finds a place for stands where
    /// every ink clears and, that tolerance nearer, does not; a range
    /// narrower than a step may be passed over. A frame it is not run for
    /// may have a nearer range too: an ink that touches says only that the
    /// one it stands in begins there.
    ///
    /// Where a side arc's copies cross at the offset `held` stands at, the
    /// climb is for an offset that holds them too, however far; with none
    /// found, for a nearer one that leaves no more junctions empty.
    ///
    /// Cost: two climbs of [`CLIMB_ROUNDS`] lays at most and a halving
    /// each, a lay a clearance search at whole and at `span` and, its lines
    /// standing, the side ornament's fill; none for a frame an ink of which
    /// touches, its offset not closed in on, and one that was climbs no
    /// further once the frame has taken [`CLOSED_IN_STEPS`]. That, or a spent
    /// budget, ends it with the frame as it stood, or the nearest found.
    fn nearest(
        &self,
        drawn: &ShapedRun,
        lines: &[Prepared],
        sides: Option<&Range<usize>>,
        span: f32,
        held: &Stand,
    ) -> Option<(Cleared, Option<LaidSides>)> {
        let own = self.offset.get();
        let tolerance = self.halves.offset_tolerance();
        let (text, all) = held.wants();
        let across = all > own + tolerance;
        let kept = held.sides.map_or(text, |laid| {
            let within = laid.arcs.iter().map(|(_, _, want)| want.toward);
            within.filter(|w| *w <= own + tolerance).fold(text, f32::max)
        });
        let closed_in = self.closed_in.get() && !across;
        let nearer = kept < own - tolerance;
        if !across && !nearer && !closed_in {
            return None;
        }
        let over = || {
            let only_closed_in = !across && !nearer && self.work.spent.get() >= CLOSED_IN_STEPS;
            self.spent_all() || only_closed_in
        };
        let least = self.least(drawn, lines);
        let mut search = Search {
            memo: LayMemo::default(),
            backtracks: BACKTRACKS,
        };
        let mut lay = |offset: f32| {
            self.offset.set(offset);
            let side = sides.map(|range| (drawn, range));
            let mut cleared = self.grow(drawn, lines, side, 1.0, [[0.0; 2]; 2], &mut search);
            if span < 1.0 {
                cleared = self.grow(drawn, lines, side, span, cleared.clear, &mut search);
            }
            // Its copies are laid round lines that stand: round any other
            // they say nothing of where these do.
            let mut stand = Stand {
                lines: &cleared.lines,
                met: cleared.met,
                sides: None,
            };
            let stands = stand.wants().0 <= offset + tolerance
                && (held.pressed() || !stand.pressed())
                && (0..2).all(|j| stand.met[j] || !held.met[j])
                && !overlapping(&cleared.lines, &self.work);
            let laid = sides
                .filter(|_| stands)
                .map(|range| self.lay_sides(drawn, range, &cleared.lines));
            stand.sides = laid.as_ref();
            let holds = stands && !self.spent_all();
            let (_, all) = stand.wants();
            let empty = stand.empty(offset + tolerance);
            ((cleared, laid), all, holds.then_some(empty))
        };
        // The junctions `held` leaves empty whatever its curve; and, on
        // the curve it stands at, those its copies cross at too.
        let goals = [
            across.then(|| (held.empty(f32::INFINITY), self.offset_bound.get())),
            (nearer || closed_in).then(|| (held.empty(own + tolerance), own - tolerance)),
        ];
        for (empty, bound) in goals.into_iter().flatten() {
            if least > bound {
                continue;
            }
            let (mut short, mut at) = (least, least);
            let step = ((own - least) / CLIMB_ROUNDS as f32).max(tolerance);
            for _ in 0..CLIMB_ROUNDS {
                if !at.is_finite() || over() {
                    break;
                }
                let (laid, wanted, stands) = lay(at);
                if stands.is_some_and(|e| e <= empty) {
                    let (mut near, mut found) = (at, laid);
                    while near - short > tolerance && !self.spent_all() {
                        let mid = short + 0.5 * (near - short);
                        let (laid, _, stands) = lay(mid);
                        if stands.is_some_and(|e| e <= empty) {
                            (near, found) = (mid, laid);
                        } else {
                            short = mid;
                        }
                    }
                    self.offset.set(near);
                    return Some(found);
                }
                if at >= bound {
                    break;
                }
                short = at;
                at = (at + (0.5 * (wanted - at)).max(step)).min(bound);
            }
        }
        self.offset.set(own);
        None
    }
}

/// A frame's side ornament as laid ([`Layout::lay_sides`]): its glyphs,
/// the arcs it lost (by junction), and what its copies want of the
/// frame's offset (#308).
struct LaidSides {
    glyphs: Vec<PlacedGlyph>,
    losses: Vec<(usize, SideLoss)>,
    want: Option<SideWant>,
    /// Each arc that kept copies: the junctions it lies round, its
    /// glyphs among [`glyphs`](Self::glyphs), and what its copies want of
    /// the frame's offset.
    arcs: Vec<([bool; 2], Range<usize>, SideWant)>,
}

/// A frame's text laid at one size ([`place_halves`]).
struct Built {
    /// The offset of the frame's band curve its lines are laid at (#308).
    offset: f32,
    /// Whether its offset was closed in on ([`Layout::closed_in`]).
    closed_in: bool,
    /// The most any offset its band curve is laid at may be, either way
    /// ([`Layout::offset_bound`], ruling B46.2).
    bound: f32,
    /// Each span's band center its inks are anchored by
    /// ([`Layout::centers`], ruling B46.3): what its bound was read with.
    centers: Rc<[f32]>,
    /// The run as drawn, inked.
    drawn: ShapedRun,
    /// The side ornament's glyphs in it.
    side: Option<Range<usize>>,
    prepared: Vec<Prepared>,
    lines: Vec<Line>,
    clear: Clear,
    /// Whether each junction is a break ([`Layout::met`]).
    met: [bool; 2],
    /// Whether two of its inks touch ([`overlapping`]).
    overlap: bool,
}

/// What a frame's `lines` leave unheld (ruling R35.2), with whether
/// each junction is a break and whether two inks touch: a line its half
/// less the clearance cannot hold at its font's gap, a junction left
/// short of a break, two inks touching.
fn unheld_of(lines: &[Line], met: [bool; 2], overlap: bool) -> Unheld {
    Unheld {
        pressed: lines.iter().filter(|l| l.pressed).map(|l| l.half).collect(),
        junctions: [0, 1].into_iter().filter(|&j| !met[j]).collect(),
        overlap,
        sides: Vec::new(),
    }
}

impl Built {
    /// Whether its halves hold it: nothing left unheld (ruling R35.2).
    fn holds(&self) -> bool {
        unheld_of(&self.lines, self.met, self.overlap).is_empty()
    }

    /// Its clearance as a seed for the text at a larger size
    /// ([`SEED_SHARE`] of it).
    fn seed(&self) -> Clear {
        self.clear.map(|half| half.map(|c| c * SEED_SHARE))
    }
}

/// Whether `cluster` (of a run [`inked`]) has ink to lay: a letter, set
/// by the pairwise rule. A space has none, nor a glyph that draws nothing
/// (#333): each owes its advance, and is no letter of its line.
fn inks(cluster: &Cluster) -> bool {
    !cluster.blank && cluster.ink.is_some()
}

/// How many letters `clusters` (of a line) hold ([`inks`]), and how many
/// gaps tracking them sets ([`solve_tracking`]'s `steps`): each letter's
/// but the first, and each space's between the first letter and the last.
/// A glyph that draws nothing owes its advance alone, no gap (#333), and a
/// space before the first letter or past the last is none between two
/// inks.
fn gaps_of(clusters: &[Cluster]) -> (usize, usize) {
    let letters = clusters.iter().filter(|c| inks(c)).count();
    let first = clusters.iter().position(inks);
    let last = clusters.iter().rposition(inks);
    let between = match (first, last) {
        (Some(first), Some(last)) => clusters[first..=last].iter().filter(|c| c.blank).count(),
        _ => 0,
    };
    (letters, letters.saturating_sub(1) + between)
}

/// `run` with every glyph that draws nothing read as a space
/// ([`GlyphMetrics::blank`]), as [`inked`] finds it (#333): what a frame's
/// lines are parted on, so that their ends leave such a glyph out as they
/// leave a space out. Its glyphs, and their indices, are `run`'s.
///
/// Cost: [`inked`]'s.
fn parting_run(run: &ShapedRun, fs: &mut FontSystem) -> ShapedRun {
    let mut out = inked(run, fs);
    // By cluster, which reads its first glyph's: one that draws nothing
    // only where none of its glyphs draws — a variation selector before
    // a keycap is one cluster with it.
    let mut start = 0;
    while start < out.glyphs.len() {
        let end = (start + 1..out.glyphs.len())
            .find(|&k| out.glyphs[k].grapheme_start)
            .unwrap_or(out.glyphs.len());
        if out.glyphs[start..end].iter().all(|g| g.ink.is_none()) {
            out.glyphs[start].blank = true;
        }
        start = end;
    }
    out
}

/// `clusters` (inked) without their trailing spaces, nor a trailing glyph
/// that draws nothing (#333).
fn trimmed(clusters: &[Cluster]) -> &[Cluster] {
    let end = clusters.iter().rposition(inks).map_or(0, |i| i + 1);
    &clusters[..end]
}

/// `clusters` cut to the glyphs `left` still holds, at a cluster — a
/// cluster's glyphs are placed together or not at all — its end's blanks
/// left out with what follows them, and `left` less what is kept: a
/// frame's text held to [`MAX_PLACED_GLYPHS`] (ruling R44.1). Returns
/// what is kept, and whether anything was cut.
fn to_cap(mut clusters: Vec<Cluster>, left: &mut usize) -> (Vec<Cluster>, bool) {
    let mut placed = 0;
    let fits = clusters
        .iter()
        .take_while(|c| {
            placed += c.glyphs.len();
            placed <= *left
        })
        .count();
    let cut = fits < clusters.len();
    if cut {
        clusters.truncate(fits);
        let end = trimmed(&clusters).len();
        clusters.truncate(end);
    }
    *left -= clusters.iter().map(|c| c.glyphs.len()).sum::<usize>();
    (clusters, cut)
}

/// Test seam (#294, ruling R44.1): `run`'s glyphs `range` cut to `left`
/// glyphs at a cluster ([`to_cap`]): the glyphs kept, as a range of the
/// run's, whether it was cut, and the glyphs left after.
#[cfg(test)]
pub(crate) fn to_cap_seam(run: &ShapedRun, range: Range<usize>, left: usize) -> (Range<usize>, bool, usize) {
    let mut left = left;
    let (kept, cut) = to_cap(clusters_of(&run.glyphs, range.clone()), &mut left);
    let end = kept.last().map_or(range.start, |c| c.glyphs.end);
    (range.start..end, cut, left)
}

/// Whether a frame of `run` round its outline's paths `level` lays
/// nothing, its outline too long to lay (#363): only where it has text to
/// lay, as a frame of none lays nothing, its filler and its sides
/// included. What [`place_halves`] reads first, and [`filler_steps`]
/// with it.
fn lays_nothing(run: &ShapedRun, level: &[(ArcPath, Range<f32>); 2]) -> bool {
    !run.glyphs.is_empty() && level.iter().any(|(path, _)| path.too_long())
}

/// Whether a frame round `halves` keeps R27's placement (#387): an
/// outline whose halves cannot be measured — one with a side that is not
/// a number — keeps it, which holds every position finite there. (An
/// outline of numbers too large for its length to be an `f32` is too long
/// to lay, [`lays_nothing`].) [`place_halves`]'s branch, and what
/// [`filler_steps`] reads of it.
fn keeps_r27(halves: &Halves) -> bool {
    let ends = [
        halves.junctions[0],
        halves.junctions[1],
        (halves.apexes[0], halves.apexes[1]),
    ];
    !(halves.length.is_finite() && ends.iter().all(|(a, b)| a.is_finite() && b.is_finite()))
}

/// The glyph steps a frame of `run` in `fit`, round `outline` in `flow`'s
/// style, charges before it first reads its budget for its `Once` filler
/// (#387), which its budget therefore does not bound: where it keeps
/// R27's placement ([`keeps_r27`]), the shaping of its text with the
/// filler appended (`lines::filling`), `.notdef` passes and all, which
/// R27 lays it from; nothing for any other frame — one in another fit,
/// with no filler, too long to lay ([`lays_nothing`]), or whose halves
/// can be measured, which is laid by halves and never shapes its filler
/// (the resolver gives a filler to a frame as its sides,
/// [`resolve_ring`](crate::document::resolve::resolve_ring)). Read as
/// [`place_halves`] reads it, by the same functions, over the same paths
/// and the same parting run, so the prediction is the charge.
///
/// Cost: the frame's paths and their tables; where it keeps R27's
/// placement, an inking of the run and a shaping of it with the filler.
pub(crate) fn filler_steps(
    run: &ShapedRun,
    outline: &Outline,
    fit: &FitMode,
    flow: &ResolvedText,
    fs: &mut FontSystemLease,
) -> usize {
    let FitMode::Once { filler: Some(filler) } = fit else {
        return 0;
    };
    let level = frame_halves(outline, table_spacing(run, fit, flow));
    if lays_nothing(run, &level) || !keeps_r27(&Halves::new(outline, level)) {
        return 0;
    }
    let parting = parting_run(run, fs.fonts());
    super::lines::filling(&parting, filler, flow, fs.fonts()).1
}

/// Place `run` as a text frame around `outline` (rulings R27, R32, R33,
/// R33.1, R34): its two lines laid at `layout.span` along the diagonal
/// halves, each junction a break, `layout.sides` closing what the lines
/// leave. The placement lists the first half's line's glyphs, then the
/// second's, in text order, then the side ornament's copies. Returns the
/// run the placement refers to when it is not `run` — the rescaled run
/// for `Fit`, with the side ornament as a line of its own — and the
/// placement.
///
/// R27 parts the text and sizes a `Fit` frame ([`place_lines`]); its
/// lines, cut where R27 cut them at `min`, are laid here. A `Once` or
/// `Spread` frame is laid at its own size, its lines parted as R27 parts
/// them ([`line_partition`]) but never cut to R27's level span: a line
/// is cut at its end only where its half less the clearance cannot hold
/// it at its font's own gap (ruling R34), and the placement then
/// reports [`PlacedRun::truncated`]. A `Once` filler is not drawn: the
/// resolver gives it to the frame as its `sides` when `sides` is unset
/// ([`resolve_ring`](crate::document::resolve::resolve_ring)).
///
/// Cost: [`place_lines`]; per line a few [`track`]s to center it
/// ([`falsi`]) and a few per lay ([`solve_tracking`]), each O(its
/// glyphs); the junction clearance [`CLEAR_ROUNDS`] rounds at most, at
/// whole and again below it, each laying again only the lines whose
/// part it moved, with a one-copy fit per side arc; a shrink
/// [`SHRINK_ROUNDS`] probes, each one [`track`] a line and, where they
/// fit, a clearance search; a cut a bisection of [`track`]s more and the
/// clearance again, [`CUT_ROUNDS`] times at most; a cut apart a
/// bisection of clearance searches per line; a side arc a lay of its
/// copies at the floor, and a few lays per copy count weighed
/// ([`falsi`]); every touch check a sort and its looks, a sweep's few a
/// box and past it the inks near each box ([`touch_scan`]); a build's
/// shaping and inking. In all, at most the frame's budget of glyph steps
/// ([`frame_budget`]: [`STEPS_PER_GLYPH`] a glyph of its text cut to
/// [`MAX_PLACED_GLYPHS`], at least [`TRACK_BUDGET`]), every kind of work
/// counted at its weight (ruling R46.1) and the budget read before every
/// lay, build, reshape and side copy, and [`overshoot_steps`] past it at
/// most (ruling R47.2);
/// where two inks still touch, a bisection of overlap checks over its
/// inks ([`untouched`]) runs within the share of the budget held back
/// for it.
///
/// A text written right to left (#430, ruling B65.1) is laid as its
/// mirror image is: read as it is written ([`leftward::read`]) and laid
/// round the outline's mirror image, which is the outline, every outline
/// being the same left and right, then turned about its middle
/// ([`leftward::mirror`]). So its first line takes the upper left half,
/// from the junction at the top right over the top and down the left
/// side, its second the lower right one, and its `sides` close the breaks
/// there. The `trace` of such a frame is of the frame as laid, before it
/// is turned about.
#[allow(clippy::too_many_arguments)] // `place_on_closed`'s, and the trace.
pub(super) fn place_halves(
    run: &ShapedRun,
    outline: &Outline,
    fit: &FitMode,
    layout: &RingLayout,
    outward: bool,
    flow: &ResolvedText,
    fs: &mut FontSystemLease,
    trace: Option<&mut Trace>,
) -> (Option<ShapedRun>, PlacedRun) {
    let listed = leftward::read(run);
    let read = listed.as_ref().unwrap_or(run);
    let Halved {
        run: own,
        changed,
        mut placed,
    } = lay_halves(read, outline, fit, layout, outward, flow, fs, trace);
    if listed.is_none() {
        return (own.filter(|_| changed).map(uninked), placed);
    }
    let twice = leftward::twice_middle(outline);
    leftward::mirror(&mut placed.glyphs, own.as_ref().unwrap_or(read), twice);
    let own = leftward::drawn(read, own.filter(|_| changed), &mut placed.glyphs);
    (own.map(uninked), placed)
}

/// What [`lay_halves`] lays.
struct Halved {
    /// The run laid, its ink measured; `None` where that is the run given,
    /// as it was.
    run: Option<ShapedRun>,
    /// Whether [`run`](Self::run) is another run than the one given, but
    /// for its ink.
    changed: bool,
    placed: PlacedRun,
}

/// [`place_halves`] of a run whose glyphs are listed as its text is read,
/// left to right along the two lines.
#[allow(clippy::too_many_arguments)] // `place_halves`'s.
fn lay_halves(
    run: &ShapedRun,
    outline: &Outline,
    fit: &FitMode,
    layout: &RingLayout,
    outward: bool,
    flow: &ResolvedText,
    fs: &mut FontSystemLease,
    trace: Option<&mut Trace>,
) -> Halved {
    let span = layout.span.get();
    let sized = matches!(fit, FitMode::Fit { .. });
    // The frame's work, all of it counted (rulings R44.2, R46.1): its
    // budget scaled by its text, cut to the glyph cap, until R27 has
    // parted it, then by the lines it parted.
    let work = Work::new(run.glyphs.len().min(glyph_cap()));
    // The outline's two paths and their level spans, built once for the
    // frame: R27 sizes and parts its text on them, and its lines are laid
    // along them (#309).
    let level = frame_halves(outline, table_spacing(run, fit, flow));
    // An outline too long to lay is not laid (#363): its halves are one
    // outline's, and either says so — where the frame has text to lay: a
    // frame of none lays nothing, its filler and its sides included.
    if lays_nothing(run, &level) {
        let tables = level.iter().map(|(path, _)| path.table_samples()).sum();
        return Halved {
            run: None,
            changed: false,
            placed: too_long_to_lay(trace, tables),
        };
    }
    // Their tables, counted as they are built (ruling B16.3a): before the
    // budget is first read, so within what the frame may take past it
    // ([`overshoot_steps`]).
    work.tabled(level.iter().map(|(path, _)| path));
    // A glyph that draws nothing takes no room at a line's end (#333):
    // the lines are parted on the run with each such glyph read as a
    // space, so a line's ends leave it out as they leave a space out, and
    // it weighs on neither line's length. Laid, the lines are the run's.
    work.inked(run);
    let parting = parting_run(run, fs.fonts());
    // What a `Fit` frame reads of R27: its size, its parting and its cuts
    // (ruling R43: not where it centers each line, which the halves lay
    // again). A `Once` or `Spread` frame parts its lines itself, below.
    let mut natural_trace = Trace::default();
    let (fitted, natural) = if sized {
        frame_lines(
            &parting,
            &level,
            fit,
            outward,
            flow,
            fs,
            Some(&mut natural_trace),
            &work,
        )
    } else {
        (
            None,
            PlacedRun {
                glyphs: Vec::new(),
                truncated: false,
                pushed: 0.0,
                beads: Vec2::ZERO,
            },
        )
    };
    let halves = Halves::new(outline, level);
    if keeps_r27(&halves) {
        // Laid from the parting run, whose glyphs and their indices are
        // `run`'s, so that a glyph that draws nothing takes no room at a
        // line's end here either (#333).
        let mut kept = Trace::default();
        let placed = place_lines_in(
            &parting,
            &halves.level,
            fit,
            outward,
            flow,
            fs,
            Some(&mut kept),
            &work,
        );
        #[cfg(test)]
        LAST_FRAME.with(|last| last.set(Some((run.glyphs.len(), work.spent.get()))));
        #[cfg(any(test, fuzzing))]
        super::MOST_RING_LAY.with(|most| most.set(most.get().max(work.spent.get())));
        if let Some(trace) = trace {
            *trace = kept;
            trace.spent = work.spent.get();
            trace.tables = work.tables();
            trace.budget = work.budget.get();
            trace.reserve = work.reserve();
            trace.glyphs = work.glyphs.get();
            trace.looks = work.looks.get();
            trace.filled = work.filled.get();
        }
        let (run, placed) = placed;
        return Halved {
            changed: run.is_some(),
            run,
            placed,
        };
    }
    let lay = Layout::new(&halves, outward, work, Vec::new());

    // The run the lines are laid from, and each line: its half, its
    // glyphs, and whether R27 cut it.
    let (base, specs): (ShapedRun, Vec<(usize, Range<usize>, bool)>) = if sized {
        let base = fitted.clone().unwrap_or_else(|| run.clone());
        let specs = natural_trace
            .lines
            .iter()
            .filter_map(|line| {
                let ids = natural.glyphs[line.glyphs.clone()]
                    .iter()
                    .map(|g| g.glyph as usize);
                Some((line.half, ids.clone().min()?..ids.max()? + 1, line.cut))
            })
            .collect();
        (base, specs)
    } else {
        lay.work.walked(run.glyphs.len());
        let specs = line_partition(&parting, &halves.level)
            .into_iter()
            .enumerate()
            .filter(|(_, range)| !range.is_empty())
            .map(|(k, range)| (k, range, false))
            .collect();
        (run.clone(), specs)
    };

    // The text at `scale` times its size: the run as drawn — the text,
    // and the side ornament on a line of its own — its lines, laid with
    // their clearance grown from `seed`. With `cheap`, `None` when a line
    // does not fit its half less the seed at its font's gap (one `track`
    // a line), before any clearance is grown: what a shrink's probe
    // looks at first (ruling R35.3). `None` too for a build past the
    // first that the budget left cannot hold `untouched`'s share for
    // (ruling B46.3), which sets `refused`.
    // Whether the next build is the frame's first, and whether a later
    // build was refused, its share not held by the budget left (ruling
    // B46.3).
    let first_build = Cell::new(true);
    let refused = Cell::new(false);
    // In a test: whether a build held for is past the first.
    #[cfg(test)]
    let trace_later = Cell::new(false);
    let build = |scale: f32, seed: Clear, cheap: bool, fs: &mut FontSystemLease| {
        #[cfg(test)]
        BUILDS.with(|count| count.set(count.get() + 1));
        let scaled = if scale == 1.0 {
            base.clone()
        } else {
            let fsys = fs.fonts();
            let (scaled, shaped) = reshape(&base, scale, None, fsys);
            #[cfg(test)]
            note_reshape();
            lay.work.resized(&scaled, shaped);
            scaled
        };
        let (drawn, side) = match side_run(&scaled, &layout.sides, flow, fs, &lay.work) {
            Some((with, range)) => (with, Some(range)),
            None => (scaled, None),
        };
        lay.work.inked(&drawn);
        lay.work.take(band_steps(&drawn));
        let fsys = fs.fonts();
        // Each span's band center, what every glyph's anchor on the
        // frame's band curve is read from (#308, ruling B15.1).
        let (drawn, centers) = inked_with_bands(&drawn, fsys);
        lay.centers.replace(centers.into());
        lay.tracked.borrow_mut().clear();
        // The glyphs the text may still place (ruling R44.1): a frame's
        // text and its sides together place at most `MAX_PLACED_GLYPHS`,
        // so a text longer is cut at a cluster, its end left out.
        let mut left = glyph_cap();
        let parted: Vec<(usize, Vec<Cluster>, bool)> = specs
            .iter()
            .map(|(k, range, cut)| {
                let (clusters, capped) = to_cap(clusters_of(&drawn.glyphs, range.clone()), &mut left);
                (*k, clusters, *cut || capped)
            })
            .collect();
        // The offsets its band curve is laid at, and `untouched`'s share,
        // for the classes of height its lines' inks can take placed
        // there, before any of them is laid (rulings R46.1, B46.1).
        let ornament = side
            .as_ref()
            .map(|range| clusters_of(&drawn.glyphs, range.clone()));
        let (bound, classes) = lay.text_bound(
            &drawn,
            parted.iter().flat_map(|(_, clusters, _)| clusters),
            ornament.iter().flatten(),
        );
        // A build past the first — a shrink's — whose share the budget
        // no longer holds beside what the builds before it spent is
        // refused before any of its lines is laid (ruling B46.3): so the
        // share never grows past the budget, and `untouched` runs within
        // it whichever build is kept. The share is not held once for the
        // whole shrink, for every scale it may build at: a build's inks
        // are not its scale times the first's to `f32` rounding. The
        // outline scaler sets their points to sixty-fourths of a point,
        // and their extents at 40 pt times a scale from 0.05 to 0.97 lie
        // up to 0.041 pt, 0.9%, from the scale times theirs at 40 pt.
        if !first_build.replace(false) && !lay.work.holds_share(classes) {
            #[cfg(test)]
            SHARE_CLASSES.with(|share| {
                let mut trace = share.get();
                trace.refused += 1;
                share.set(trace);
            });
            refused.set(true);
            return None;
        }
        lay.offset_bound.set(bound);
        #[cfg(test)]
        let later = trace_later.replace(true);
        lay.work.hold_for(classes);
        #[cfg(test)]
        SHARE_CLASSES.with(|share| {
            let mut trace = share.get();
            if !later {
                trace.first = classes;
            }
            trace.fell += usize::from(classes < trace.most);
            trace.most = trace.most.max(classes);
            if later {
                let work = &lay.work;
                let past = i64::try_from(work.spent.get().saturating_add(work.reserve.get()))
                    .unwrap_or(i64::MAX)
                    - i64::try_from(work.budget.get()).unwrap_or(i64::MAX);
                trace.room_past = Some(trace.room_past.map_or(past, |most| most.max(past)));
            }
            share.set(trace);
        });
        // The frame's band curve, first at the offset its inks would want
        // each set at its half's apex (#308): what its lines are prepared
        // on, and its offset solved from.
        lay.offset
            .set(lay.estimate(&drawn, parted.iter().map(|(k, c, _)| (*k, c.as_slice()))));
        let prepared: Vec<Prepared> = parted
            .into_iter()
            .filter_map(|(k, clusters, cut)| {
                // A `Once` or `Spread` line its whole half cannot hold at
                // its font's gap is cut to what that holds before it is
                // prepared or any clearance is grown: a clearance only
                // narrows its room, so the cut would take that much and
                // more in the end (ruling R34), and a line centered and
                // laid whole round after round is work spent on text that
                // is never drawn (ruling R38.3).
                let kept = (!sized)
                    .then(|| letters_of(&clusters))
                    .flatten()
                    .and_then(|(_, gap)| lay.held(&drawn, k, &clusters, gap, [0.0; 2]));
                match kept {
                    Some(kept) => lay.prepare_clusters(&drawn, k, kept, true),
                    None => lay.prepare_clusters(&drawn, k, clusters, cut),
                }
            })
            .collect();
        let too_long = |p: &Prepared| {
            let (lo, hi) = lay.room(p.half, seed[p.half]);
            p.clusters.iter().filter(|c| inks(c)).count() >= 2
                && !lay
                    .reach(p.half, &drawn, &p.clusters, lo, p.natural_gap)
                    .le(&(hi - lo + resolved(SLIDE_TOLERANCE, hi)))
        };
        if cheap && prepared.iter().any(too_long) {
            return None;
        }
        let backtracks = if cheap { PROBE_BACKTRACKS } else { BACKTRACKS };
        // Its lines laid and their clearance grown read the inked run and
        // no font: with the font system's lock released (#308).
        let cleared = fs.unlocked(|| {
            lay.lay_clear(
                &drawn,
                &prepared,
                side.as_ref().map(|r| (&drawn, r)),
                span,
                seed,
                backtracks,
            )
        });
        let overlap = overlapping(&cleared.lines, &lay.work);
        Some(Built {
            offset: lay.offset.get(),
            closed_in: lay.closed_in.get(),
            bound,
            centers: lay.centers.borrow().clone(),
            drawn,
            side,
            prepared,
            lines: cleared.lines,
            clear: cleared.clear,
            met: cleared.met,
            overlap,
        })
    };
    // The frame's budget scales with its text, cut to the glyph cap
    // (rulings R44.1, R44.2).
    let glyphs = specs
        .iter()
        .map(|(_, range, _)| range.len())
        .sum::<usize>()
        .min(glyph_cap());
    lay.work.scale(glyphs);
    let zero: Clear = [[0.0; 2]; 2];
    #[cfg(test)]
    SHARE_CLASSES.with(|share| share.set(ShareTrace::default()));
    let Some(mut built) = build(1.0, zero, false, fs) else {
        unreachable!("only a cheap build, or one past the first, is refused")
    };
    let mut scale = 1.0_f32;
    #[cfg(test)]
    let mut kept_first = true;
    // A `Fit` frame that its halves do not hold at R27's size — a line
    // its half less the clearance cannot hold at its font's gap, a
    // junction left short of a break, two inks touching: a flat outline,
    // its half barely longer than the level span R27 sized the text for —
    // is shrunk, as the last resort, to the largest size within its
    // bounds at which they hold (§6.2 step 6, rulings R34 and R35.2).
    // Each probe looks first at whether its lines fit their halves less
    // a clearance seeded from the last size held, and grows that
    // clearance only if they do (ruling R35.3).
    if let (false, false, FitMode::Fit { min, .. }) = (built.holds(), lay.spent_all(), fit) {
        let fitted_size = base.glyphs.iter().map(|g| g.size).fold(0.0_f32, f32::max);
        let declared = run.glyphs.iter().map(|g| g.size).fold(0.0_f32, f32::max);
        let floor = if fitted_size > 0.0 && declared > 0.0 {
            (min * declared / fitted_size).clamp(0.0, 1.0)
        } else {
            1.0
        };
        // A floor's build the budget left cannot hold the share for is
        // refused, and the frame keeps the build at R27's size (ruling
        // B46.3).
        match build(floor, zero, false, fs) {
            None => {}
            Some(at_floor) if at_floor.holds() => {
                let (mut held, mut over) = (floor, 1.0_f32);
                let mut best = at_floor;
                for _ in 0..SHRINK_ROUNDS {
                    // Sub-percent precision in a last resort buys nothing a
                    // reader can see (ruling R42.2): the bracket within 1% of
                    // the scale held, or a size step under a quarter point,
                    // ends the shrink.
                    let step = over - held;
                    let precise =
                        step <= SHRINK_PRECISION * held || step * fitted_size < SHRINK_LEAST_STEP_PT;
                    if lay.spent_all() || precise {
                        break;
                    }
                    let mid = 0.5 * (held + over);
                    match build(mid, best.seed(), true, fs) {
                        Some(probe) if probe.holds() => {
                            (held, best) = (mid, probe);
                        }
                        // A probe refused for its share ends the shrink.
                        None if refused.get() => break,
                        _ => over = mid,
                    }
                }
                (built, scale) = (best, held);
                #[cfg(test)]
                {
                    kept_first = false;
                }
            }
            Some(at_floor) => {
                (built, scale) = (at_floor, floor);
                #[cfg(test)]
                {
                    kept_first = false;
                }
            }
        }
    }
    let Built {
        offset,
        closed_in,
        bound,
        centers,
        drawn,
        side,
        prepared,
        lines,
        clear,
        met,
        overlap,
    } = built;
    // The frame's band curve where the size kept laid it, a later probe's
    // laid elsewhere (#308), held to that size's bound and its inks
    // anchored by that size's band centers, which its bound was read with
    // (rulings B46.2, B46.3); and none of a later probe's lines, which
    // were laid from another run (#309).
    lay.offset.set(offset);
    lay.closed_in.set(closed_in);
    lay.offset_bound.set(bound);
    lay.centers.replace(centers);
    #[cfg(test)]
    SHARE_CLASSES.with(|share| {
        let mut trace = share.get();
        trace.held = lay.work.classes.get();
        trace.kept_first = kept_first;
        share.set(trace);
    });
    lay.tracked.borrow_mut().clear();
    let side_of = side.as_ref().map(|range| (&drawn, range));

    // The frame's last resorts, from its lines as laid with `clear` kept
    // at each junction and `side_of` the ornament its junctions make room
    // for: what it keeps, and whether it cut its text.
    let resorts = |mut prepared: Vec<Prepared>,
                   mut lines: Vec<Line>,
                   mut clear: Clear,
                   mut met: [bool; 2],
                   mut overlap: bool,
                   side_of: Option<(&ShapedRun, &Range<usize>)>| {
        // A frame its halves hold even so by nothing is cut (rulings R34,
        // R35.2): a line its half less the clearance cannot hold at its
        // font's gap — a `Once` or `Spread` line at its size, a `Fit` line at
        // its least — to what it can. A line its half holds is never cut
        // (ruling R34): a junction short of a break, or two inks touching,
        // where no line is pressed, is reported in the trace instead.
        let mut truncated = (natural.truncated && sized) || prepared.iter().any(|p| p.cut);
        for _ in 0..CUT_ROUNDS {
            let holds = !lines.iter().any(|l| l.pressed) && met.iter().all(|&m| m) && !overlap;
            if holds || lay.spent_all() {
                break;
            }
            let mut changed = false;
            for (p, line) in prepared.iter_mut().zip(&lines) {
                if !line.pressed {
                    continue;
                }
                if let Some(shorter) = lay.cut(&drawn, p, clear[p.half]) {
                    *p = shorter;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
            truncated = true;
            // The clearance grown again from a share of the last: a cut
            // line, stretched wider, wants as much or more (ruling R38.3).
            let seed = clear.map(|half| half.map(|c| c * SEED_SHARE));
            let cleared = lay.lay_clear(&drawn, &prepared, side_of, span, seed, BACKTRACKS);
            (lines, clear, met) = (cleared.lines, cleared.clear, cleared.met);
            overlap = overlapping(&lines, &lay.work);
        }
        // Two inks that still touch, every line its half holds: an outline
        // too thin to hold the lines apart — inward round a flat outline,
        // the two lines facing across it. The line that cannot be held
        // beside the others is cut, the last first, to the longest prefix
        // that touches nothing, or left out (ruling R38.1); a `Once` frame
        // is not shrunk.
        let mut cut_apart = Vec::new();
        for i in (0..prepared.len()).rev() {
            if !overlap || lay.spent_all() {
                break;
            }
            if let Some((kept, cleared)) = lay.cut_apart(&drawn, &prepared, i, side_of, span, clear) {
                cut_apart.push(prepared[i].half);
                match kept {
                    Some(p) => prepared[i] = p,
                    None => {
                        prepared.remove(i);
                    }
                }
                (lines, met) = (cleared.lines, cleared.met);
                overlap = false;
                truncated = true;
            }
        }
        // A frame whose budget was spent while two of its inks still touch is
        // cut to the inks that touch nothing (rulings R38.1, R44.2): never
        // overlap wins over never cut, and a spent budget is no exception.
        if overlap {
            let (kept, halves_cut) = untouched(&lines, &lay.work);
            lines = kept;
            prepared.truncate(lines.len());
            cut_apart.extend(halves_cut);
            met = [0, 1].map(|j| lay.met(&lines, side_of, j).0);
            overlap = overlapping(&lines, &lay.work);
            truncated = true;
        }
        (prepared, lines, clear, met, overlap, truncated, cut_apart)
    };
    let bare_prepared = prepared.clone();
    // The last resorts, the frame laid again without its sides, and its
    // sides' fill read the inked runs and no font: each runs with the
    // font system's lock released (#308).
    let (mut prepared, mut lines, mut clear, mut met, overlap, truncated, cut_apart) =
        fs.unlocked(|| resorts(prepared, lines, clear, met, overlap, side_of));
    // A frame loses its sides before its text (rulings R48.3, B15.5):
    // where the frame its sides make room for is cut, it is laid again
    // with no room made for them, and where that keeps more of its text,
    // the sides are left out — both junctions empty, and reported — and the
    // frame keeps that text. A side copy's room grown within the lines'
    // slack presses no line, but draws the lines in, and inward round an
    // outline too thin for both, lines drawn in touch the more, and the
    // one cut apart keeps the less (#308, review 5801763546: the
    // Ecclesiastes line inward round the 600 × 12 rectangle, 29 glyphs of
    // its text beside 40-dot sides, 30 without). Where no junction
    // was grown for a copy, no room was made for the sides, and the frame
    // without them is the one laid (#400).
    let kept_text = |lines: &[Line]| lines.iter().map(|l| l.tracked.glyphs.len()).sum::<usize>();
    let mut sides_left_out = false;
    let (overlap, truncated, cut_apart) =
        if side_of.is_some() && truncated && lay.sides_crowded.get() && !lay.spent_all() {
            let held = lay.sides.replace(None);
            let sided = (lay.offset.get(), lay.closed_in.get());
            let zero: Clear = [[0.0; 2]; 2];
            let bare = fs.unlocked(|| {
                let cleared = lay.lay_clear(&drawn, &bare_prepared, None, span, zero, BACKTRACKS);
                let bare_overlap = overlapping(&cleared.lines, &lay.work);
                resorts(
                    bare_prepared,
                    cleared.lines,
                    cleared.clear,
                    cleared.met,
                    bare_overlap,
                    None,
                )
            });
            if kept_text(&bare.1) > kept_text(&lines) {
                sides_left_out = true;
                (prepared, lines, clear, met) = (bare.0, bare.1, bare.2, bare.3);
                (bare.4, bare.5, bare.6)
            } else {
                lay.offset.set(sided.0);
                lay.closed_in.set(sided.1);
                lay.sides.replace(held);
                (overlap, truncated, cut_apart)
            }
        } else {
            (overlap, truncated, cut_apart)
        };
    let mut unheld = unheld_of(&lines, met, overlap);

    // The side ornament round the junctions, and its share of the frame's
    // offset (#308, ruling B15.1): every ink of the frame, its sides'
    // too, clears the outline at the offset its band curve lies at, or,
    // inward, is centered on it. The sides are laid on the curve the
    // lines settled, and where their copies want it elsewhere the lines
    // are laid again at the offset the frame's inks want with the
    // copies' share as laid ([`Layout::sides`]), the clearance grown on
    // from where it stood, and the sides laid again, [`OFFSET_ROUNDS`]
    // times at most — unless that would press a line the curve before did
    // not, or leave two of the lines' inks touching, where the frame
    // keeps the curve before. Outward, an arc whose copies the curve kept
    // leaves wanting more of it than it is, their inks across the
    // outline, is left empty and reported: a frame loses its sides before
    // the outline its text is set off (ruling R48.3, review 5801763546).
    let tolerance = halves.offset_tolerance();
    #[cfg(test)]
    let relay_rounds = RELAY_ROUNDS_OVERRIDE.with(Cell::get).unwrap_or(OFFSET_ROUNDS);
    #[cfg(not(test))]
    let relay_rounds = OFFSET_ROUNDS;
    let mut laid_sides = side
        .as_ref()
        .filter(|_| !sides_left_out)
        .map(|range| fs.unlocked(|| lay.lay_sides(&drawn, range, &lines)));
    // Left out, the sides lose both junctions' copies, whatever arcs the
    // lines leave: a loss is keyed by junction, as `lay_sides` keys it,
    // and one line's one arc runs round both (review 5805412034).
    if sides_left_out {
        unheld.sides.extend((0..2).map(|j| (j, SideLoss::Empty)));
    }
    for _ in 0..relay_rounds {
        let Some(want) = laid_sides.as_ref().map(|laid| laid.want) else {
            break;
        };
        let offset = lay.offset.get();
        let reaches: Vec<Reach> = lines
            .iter()
            .flat_map(|l| l.tracked.reaches.iter().copied())
            .collect();
        lay.work.walked(reaches.len());
        let wanted = offset_from(&reaches, outward, want);
        #[cfg(test)]
        note_wants(wanted, lay.offset_bound.get());
        if (wanted - offset).abs().partial_cmp(&tolerance) != Some(Ordering::Greater) || lay.spent_all() {
            break;
        }
        let kept = (lay.sides.replace(want), lay.closed_in.get());
        let cleared = fs.unlocked(|| lay.lay_clear(&drawn, &prepared, side_of, span, clear, BACKTRACKS));
        let pressed = lines.iter().any(|l| l.pressed);
        if (!pressed && cleared.lines.iter().any(|l| l.pressed)) || overlapping(&cleared.lines, &lay.work) {
            lay.offset.set(offset);
            lay.sides.replace(kept.0);
            lay.closed_in.set(kept.1);
            break;
        }
        (lines, clear, met) = (cleared.lines, cleared.clear, cleared.met);
        unheld = unheld_of(&lines, met, overlap);
        laid_sides = side
            .as_ref()
            .map(|range| fs.unlocked(|| lay.lay_sides(&drawn, range, &lines)));
    }
    // Outward, a frame that may stand nearer — its nearest ink off the
    // outline, or its offset closed in on — or that an arc's copies cross
    // is laid at the nearest offset found that its every ink clears at
    // (#400): what it wants changes in jumps, which the rounds above may
    // stop between or past.
    #[cfg(test)]
    let searched =
        RELAY_ROUNDS_OVERRIDE.with(Cell::get).is_none() && OFFSET_OVERRIDE.with(Cell::get).is_none();
    #[cfg(not(test))]
    let searched = true;
    if outward && !overlap && searched {
        let of = laid_sides.is_some().then_some(side.as_ref()).flatten();
        let found = fs.unlocked(|| {
            let held = Stand {
                lines: &lines,
                met,
                sides: laid_sides.as_ref(),
            };
            lay.nearest(&drawn, &prepared, of, span, &held)
        });
        if let Some((cleared, laid)) = found {
            (lines, clear, met) = (cleared.lines, cleared.clear, cleared.met);
            unheld = unheld_of(&lines, met, overlap);
            laid_sides = laid;
        }
    }

    let mut text = Vec::new();
    let mut line_ranges = Vec::new();
    for line in &lines {
        line_ranges.push(text.len()..text.len() + line.tracked.glyphs.len());
        text.extend(line.tracked.glyphs.iter().copied());
    }
    let mut sides = Vec::new();
    let mut side_arcs = 0;
    if let Some(laid) = laid_sides {
        let mut kept = vec![true; laid.glyphs.len()];
        let mut emptied = [false; 2];
        for (at, glyphs, want) in &laid.arcs {
            if outward && want.toward > lay.offset.get() + tolerance {
                for k in glyphs.clone() {
                    kept[k] = false;
                }
                for j in 0..2 {
                    emptied[j] |= at[j];
                }
                #[cfg(test)]
                ARCS_OFF_THE_CURVE.with(|n| n.set(n.get() + 1));
            } else {
                side_arcs += 1;
            }
        }
        sides = laid
            .glyphs
            .into_iter()
            .zip(kept)
            .filter_map(|(g, keep)| keep.then_some(g))
            .collect();
        unheld
            .sides
            .extend(laid.losses.into_iter().filter(|(j, _)| !emptied[*j]));
        unheld
            .sides
            .extend((0..2).filter(|&j| emptied[j]).map(|j| (j, SideLoss::Empty)));
    }

    if let Some(trace) = trace {
        *trace = Trace::default();
        trace.lines = lines
            .iter()
            .zip(&prepared)
            .zip(&line_ranges)
            .map(|((line, p), glyphs)| TracedLine {
                half: line.half,
                glyphs: glyphs.clone(),
                from: line.part.0,
                to: line.part.1,
                cut: p.cut,
            })
            .collect();
        trace.offset = Some(lay.offset.get());
        trace.unheld = unheld;
        trace.side_arcs = side_arcs;
        trace.cut_apart = cut_apart;
        trace.clear = clear;
        trace.spent = lay.work.spent.get();
        trace.tables = lay.work.tables();
        trace.budget = lay.work.budget.get();
        trace.reserve = lay.work.reserve();
        trace.glyphs = lay.work.glyphs.get();
        trace.looks = lay.work.looks.get();
        trace.filled = lay.work.filled.get();
    }
    #[cfg(test)]
    LAST_FRAME.with(|last| last.set(Some((run.glyphs.len(), lay.work.spent.get()))));
    #[cfg(any(test, fuzzing))]
    super::MOST_RING_LAY.with(|most| most.set(most.get().max(lay.work.spent.get())));
    let changed = (sized && fitted.is_some()) || side.is_some() || scale != 1.0;
    let mut glyphs = text;
    glyphs.extend(sides);
    let placed = PlacedRun {
        glyphs,
        truncated,
        pushed: 0.0,
        beads: Vec2::ZERO,
    };
    Halved {
        run: Some(drawn),
        changed,
        placed,
    }
}

/// What [`pair_seam`] finds for one letter (#309, ruling B16.1b).
pub(crate) struct PairSeam {
    /// Whether the ink it is set after lies where the band curve has one
    /// form the model reads — a side, an arc, a sharp corner's sweep — so
    /// that the model's root is exact, to float error: the letter set at
    /// what is owed, read back from the path.
    pub(crate) exact: bool,
    /// Whether that form is a side's, away from any corner: where the gap
    /// along the band curve is convex in the center, so it has one root on
    /// from the ink.
    pub(crate) side: bool,
    /// The model's center, and the gap the letter set there is at
    /// ([`osculating`]): `None` where it has none. Every gap here is
    /// signed: where the boxes reach into one another, how far, as a
    /// negative.
    pub(crate) model: Option<(f32, f32)>,
    /// The center [`pair`] sets it at from the straight path's warm start,
    /// the iterative rule's answer, and its gap: not the model's oracle,
    /// since it can be another right center in its window or a later root
    /// (review 5811563882; `check_pair_model` says how), and read only to
    /// count a property's holds on a side.
    pub(crate) iterative: (f32, f32),
    /// Whether the model's forms tell a gap from none there
    /// ([`resolution_at`]): where they do not, it sets nothing. What it
    /// aims at is not told, so that a property holds the gap to bounds of
    /// its own (review 5810838863; TEST_CONVENTIONS §T13.6).
    pub(crate) told: bool,
    /// The band curve between the last ink and the further of the model's
    /// center and the rule's: [`CURVE_SAMPLES`] `- 1` centers evenly
    /// between, each with the gap a letter set there is at: the path's own
    /// gap function, which a property holds the model to, that no root
    /// lies before the model's (review 5810838863), to the samples'
    /// spacing. Empty where neither center lies past the last ink's.
    pub(crate) curve: Vec<(f32, f32)>,
}

/// How finely [`PairSeam::curve`] samples the band curve: a letter's
/// gap at [`CURVE_SAMPLES`] `- 1` centers between the last ink's and the
/// further root. A crossing narrower than their spacing, a 64th of that
/// span — some 0.3 pt on a 20 pt span — can lie between two samples
/// unseen (review 5811563882).
const CURVE_SAMPLES: usize = 64;

/// Test seam (#309, ruling B16.1b): the closed-form layer's root, beside
/// the path's own gap function round it, its oracle ([`PairSeam::curve`]),
/// and the iterative rule's answer ([`PairSeam::iterative`]), for a letter
/// of half size `half`, its center `rise` below its anchor, owed `owed`
/// from an ink of half size `before` set at `last` along half `k` of
/// `outline`, an ink of that size set at `earlier` before it, every ink on
/// the band curve at `offset`.
#[allow(clippy::too_many_arguments)] // The outline, the curve, two inks and the letter.
pub(crate) fn pair_seam(
    outline: &Outline,
    k: usize,
    offset: f32,
    (earlier, last): (f32, f32),
    (before, half): (Vec2, Vec2),
    rise: f32,
    owed: f32,
) -> PairSeam {
    let halves = Halves::of(outline, MIN_TABLE_SPACING);
    let walk = PathWalk {
        path: halves.path(k),
        memo: None,
        work: None,
        line_height: 0.0,
        outward: true,
        limit: f32::INFINITY,
        level: false,
        ornament: true,
        baseline: 0.0,
        pins: &[],
    };
    let band = Band {
        offset,
        centers: Rc::from(Vec::new()),
        stacked: 0.0,
    };
    let lay = InkLay::new(&walk, &[], earlier, owed, band);
    let (e, l) = (lay.set_at(earlier, before, 0.0), lay.set_at(last, before, 0.0));
    // The gap a letter set at `c` is at, signed: past touching, the boxes'
    // gap; else how far into one another they reach, its least axis's, as
    // a negative — so a letter set touching to the float reads apart from
    // one set into the ink.
    let gap_of = |c: f32| {
        let set = lay.set_at(c, half, rise);
        let apart = (set.at - l.at).abs() - (l.half + half);
        if apart.max_element() > 0.0 {
            apart.max(Vec2::ZERO).length()
        } else {
            apart.max_element()
        }
    };
    let bend = l.bend.of(walk.path, offset);
    let exact = bend.is_some_and(|b| b.ellipse.is_none() && (b.corner.is_some() || b.curvature.is_some()));
    let side = bend.is_some_and(|b| b.corner.is_none() && b.curvature == Some(0.0) && b.speed == 1.0);
    let model = osculating(walk.path, &l, Some(&e), (half, rise), owed, offset).map(|c| (c, gap_of(c)));
    let straight = along(Vec2::ZERO, l.moves, l.half + half, owed);
    let guess = if straight.is_finite() {
        last + straight
    } else {
        f32::NAN
    };
    let mut rounds = PAIR_ROUNDS;
    let set = pair(&lay, l, (half, rise), guess, owed, &mut rounds);
    let far = model.map_or(set.center, |(c, _)| c.max(set.center));
    let curve = if far.is_finite() && far > last {
        (1..CURVE_SAMPLES)
            .map(|i| {
                let c = last + (far - last) * (i as f32 / CURVE_SAMPLES as f32);
                (c, gap_of(c))
            })
            .collect()
    } else {
        Vec::new()
    };
    PairSeam {
        exact,
        side,
        model,
        iterative: (set.center, gap_of(set.center)),
        told: resolution_at(&l, l.half + half, owed).is_some(),
        curve,
    }
}

/// Test seam (#309, ruling B16.1b): the tangent line's root in closed form
/// ([`line_root`]) and as the iterative rule brackets and bisects it
/// ([`along`]), for two inks `delta` apart, their half sizes summing to
/// `reach`, one stepped along `dir` until they are `owed` apart.
pub(crate) fn line_root_seam(delta: Vec2, dir: Vec2, reach: Vec2, owed: f32) -> (f32, f32) {
    (line_root(delta, dir, reach, owed), along(delta, dir, reach, owed))
}

/// Test seam (#384): how far, in steps, the step [`along`] returns,
/// `step`, may lie from where its reading of the gap changes, for what is
/// owed and the reach — the width of the last bracket it stops at, read
/// from its code. Its first bracket runs from the start to `unit`
/// ([`along_unit`]), and while its far end reads as the start does it is
/// doubled, `k` times, to `[unit·2^(k−1), unit·2^k]`: `unit` wide where
/// `k` is none, else `unit·2^(k−1)`, its inner
/// end, past which the step it returns lies. So it is no wider than
/// `unit` or the step, whichever is more; [`ALONG_ROUNDS`] halvings of it
/// leave `2^−ALONG_ROUNDS` of that, and the step returned is the bracket's
/// far end.
pub(crate) fn along_resolution_seam(reach: Vec2, owed: f32, step: f32) -> f64 {
    let unit = along_unit(reach, owed);
    f64::from(unit).max(f64::from(step).abs()) / (1u64 << ALONG_ROUNDS) as f64
}

/// Test seam (#294, ruling R50.1): whether two of `boxes`, each with
/// ink, touch, but for the pairs `exempt` excuses — by [`touch_scan`],
/// or with `strips`, by [`stripped`] alone across that axis — and the
/// pairs it looked at, in its sweep and in its strips.
#[cfg(test)]
pub(crate) fn touch_seam<K: Copy>(
    boxes: &[(K, InkBox)],
    exempt: &impl Fn(K, K) -> bool,
    strips: Option<usize>,
) -> (bool, usize, usize) {
    let mut looked = Looked::default();
    let touches = match strips {
        Some(axis) => stripped(boxes, axis, exempt, &vec![false; boxes.len()], &mut looked),
        None => touch_scan(boxes, exempt, &mut looked),
    };
    (touches, looked.swept, looked.stripped)
}

/// Test seam (#294, ruling R51.4): whether two of `boxes` touch, but for
/// the pairs `exempt` excuses, as a frame's checks ask it — by
/// [`touching`], which leaves out a box with no ink ([`has_ink`]) before
/// it looks.
#[cfg(test)]
pub(crate) fn touching_seam<K: Copy>(boxes: Vec<(K, InkBox)>, exempt: impl Fn(K, K) -> bool) -> bool {
    touching(boxes, exempt, &Work::new(0))
}

/// Test seam (#294, ruling R46.1): whether a frame's work, its budget
/// scaled by `glyphs` glyphs and then set to `budget`, reads as spent once
/// it has taken `steps` glyph steps.
#[cfg(test)]
pub(crate) fn spent_seam(glyphs: usize, classes: usize, budget: usize, steps: usize) -> bool {
    let work = Work::new(glyphs);
    work.hold_for(classes);
    work.budget.set(budget);
    work.spent.set(0);
    work.take(steps);
    work.spent_all()
}

/// Test seam (#291, ruling R32): where along `outline`'s first half the
/// last ink of `run` (one line, every glyph) ends, laid over the whole
/// half with each of `gaps` — how [`track`]'s length moves with its
/// gap, a zero gap included.
pub(crate) fn track_seam(run: &ShapedRun, outline: &Outline, gaps: &[f32], fs: &mut FontSystem) -> Vec<f32> {
    let halves = Halves::of(outline, MIN_TABLE_SPACING);
    let run = inked(run, fs);
    let clusters = clusters_of(&run.glyphs, 0..run.glyphs.len());
    let walk = line_walk(halves.path(0), &run, true);
    let lay = seam_layout(&halves, &run, &clusters, fs);
    let (sa, sb) = halves.junctions[0];
    gaps.iter()
        .map(|&g| {
            let tracked = track(&walk, &run.glyphs, &clusters, (sa, sb), g, lay.band());
            tracked.ends.map_or(sa, |(_, last)| halves.along(0, middle(last)))
        })
        .collect()
}

/// A layout round `halves`, outward, for a test seam laying `clusters`
/// of `run` (inked) on the first half: its band centers measured, its
/// band curve at the offset the clusters want set at the half's apex
/// ([`Layout::estimate`], #308).
fn seam_layout<'h>(
    halves: &'h Halves,
    run: &ShapedRun,
    clusters: &[Cluster],
    fs: &mut FontSystem,
) -> Layout<'h> {
    let work = Work::new(0);
    let (_, centers) = inked_with_bands(run, fs);
    let lay = Layout::new(halves, true, work, centers);
    lay.offset.set(lay.estimate(run, [(0, clusters)]));
    lay
}

/// Test seam (#294, ruling R51.3): `run`, a line of letters, solved as
/// a frame lays it ([`solve_tracking`]) along `outline`'s first half,
/// outward, over a part from its top-left junction `room` points long:
/// the gap solved, how short of the part's end it leaves the line, the
/// tolerance on that, and how short the line is at no gap and at one gap
/// as long as all that room.
#[cfg(test)]
pub(crate) fn solve_line_seam(
    run: &ShapedRun,
    outline: &Outline,
    room: f32,
    fs: &mut FontSystem,
) -> (f32, f32, f32, f32, f32) {
    let halves = Halves::of(outline, MIN_TABLE_SPACING);
    let run = inked(run, fs);
    let clusters = clusters_of(&run.glyphs, 0..run.glyphs.len());
    let walk = line_walk(halves.path(0), &run, true);
    let sa = halves.junctions[0].0;
    let sb = sa + room;
    let (_, steps) = gaps_of(&clusters);
    let layout = seam_layout(&halves, &run, &clusters, fs);
    let lay = |g: f32| track(&walk, &run.glyphs, &clusters, (sa, sb), g, layout.band());
    let (gap, tracked) = solve_tracking(lay, |t| t.short, steps, sb, None, &|| false);
    let at_zero = lay(0.0).short;
    (
        gap,
        tracked.short,
        line_tolerance(steps, sb),
        at_zero,
        lay(at_zero).short,
    )
}

/// Test seam (#294, ruling R43; #308): the geometry of a line's ends on
/// `outline`'s half `half` — the outward normal the 135° test weighs for
/// an end ink whose anchor is set at `set` along the half, on the band
/// curve `offset` off the outline ([`Layout::normals`]), and the way the
/// end of a part ending at `end` draws back ([`retreats`]).
pub(crate) fn end_seam(outline: &Outline, half: usize, offset: f32, set: f32, end: f32) -> (Vec2, Vec2) {
    let halves = Halves::of(outline, MIN_TABLE_SPACING);
    let lay = Layout::new(&halves, true, Work::new(0), Vec::new());
    let on = halves.path(half).offset_at(set, offset);
    let ink = (on.point, on.point);
    let tracked = Tracked {
        glyphs: Vec::new(),
        short: 0.0,
        ends: Some((ink, ink)),
        centers: Some((set, set)),
        normals: Some((on.normal, on.normal)),
        boxes: vec![ink],
        marks: vec![0],
        reaches: vec![Reach::default()],
    };
    let normal = lay.normals(half, &tracked, (set, set))[0];
    (normal, retreats(halves.path(half), (set, end))[1])
}

/// Test seam (#291, ruling R33.1): `n` copies of `ornament` laid as a
/// junction lays them at their floor gap ([`SideOrnament::arc_floor`]),
/// along `outline`'s first half from a point at its top-left junction,
/// beside `run`'s text: the run they are shaped into, the copies, and the
/// floor. `None` when the ornament shapes to nothing or has no ink.
pub(crate) fn side_floor_seam(
    run: &ShapedRun,
    outline: &Outline,
    ornament: &str,
    n: usize,
    flow: &ResolvedText,
    fs: &mut FontSystemLease,
) -> Option<(ShapedRun, Vec<PlacedGlyph>, f32)> {
    let halves = Halves::of(outline, MIN_TABLE_SPACING);
    let lay = Layout::new(&halves, true, Work::new(0), Vec::new());
    let sides = Some((ornament.to_owned(), Rgba::opaque(0, 0, 0)));
    let (with, range) = side_run(run, &sides, flow, fs, &lay.work)?;
    let fsys = fs.fonts();
    let drawn = inked(&with, fsys);
    letters_of(&clusters_of(&drawn.glyphs, 0..range.start))?;
    let side = SideOrnament::new(&lay, &drawn, range);
    let (ja, jb) = halves.junctions[0];
    let point = |s: f32| {
        let p = halves.path(0).at(s).0;
        ((p, p), s)
    };
    let arc = side.arc(point(ja), point(jb))?;
    let glyphs = arc.lay(n, arc.floor).0.out;
    let floor = arc.floor;
    Some((uninked(drawn), glyphs, floor))
}

/// Test seam (#362): what one copy of `ornament`, shaped beside `run`'s
/// text as a frame round `outline` shapes it, weighs in its arc's touch
/// check and budget: the ink boxes it adds ([`SideOrnament::per_copy`],
/// what [`SideOrnament::affords`] holds [`check_steps`] back for), the
/// sizes its classes of height are read from, and the glyphs it places.
/// `None` when the ornament shapes to nothing.
#[cfg(test)]
pub(crate) fn side_copy_seam(
    run: &ShapedRun,
    outline: &Outline,
    ornament: &str,
    flow: &ResolvedText,
    fs: &mut FontSystemLease,
) -> Option<(usize, usize, usize)> {
    let halves = Halves::of(outline, MIN_TABLE_SPACING);
    let lay = Layout::new(&halves, true, Work::new(0), Vec::new());
    let sides = Some((ornament.to_owned(), Rgba::opaque(0, 0, 0)));
    let (with, range) = side_run(run, &sides, flow, fs, &lay.work)?;
    let drawn = inked(&with, fs.fonts());
    let glyphs = range.len();
    let side = SideOrnament::new(&lay, &drawn, range);
    Some((side.per_copy, side.sizes.len(), glyphs))
}

/// Test seam (#294, ruling R44.3): `n` copies of `ornament` solved for
/// their equal gap ([`SideArc::solve`]) along the arc
/// [`side_floor_seam`] lays them on, between `outline`'s first half's
/// junctions, from the floor's row: the gap, and whether the copies laid
/// at it touch the junction's ink or pass its center. `None` when `n`
/// copies do not fit at the floor.
#[cfg(test)]
pub(crate) fn side_solve_seam(
    run: &ShapedRun,
    outline: &Outline,
    ornament: &str,
    n: usize,
    flow: &ResolvedText,
    fs: &mut FontSystemLease,
) -> Option<(f32, bool)> {
    let halves = Halves::of(outline, MIN_TABLE_SPACING);
    let lay = Layout::new(&halves, true, Work::new(0), Vec::new());
    let sides = Some((ornament.to_owned(), Rgba::opaque(0, 0, 0)));
    let (with, range) = side_run(run, &sides, flow, fs, &lay.work)?;
    let fsys = fs.fonts();
    let drawn = inked(&with, fsys);
    letters_of(&clusters_of(&drawn.glyphs, 0..range.start))?;
    let side = SideOrnament::new(&lay, &drawn, range);
    let (ja, jb) = halves.junctions[0];
    let point = |s: f32| {
        let p = halves.path(0).at(s).0;
        ((p, p), s)
    };
    let arc = side.arc(point(ja), point(jb))?;
    let (row, rooms) = arc.floor_row(n)?;
    let &(room, glyphs, ink_count) = rooms.get(n.checked_sub(1)?)?;
    let copies = Copies {
        glyphs: row.glyphs[..glyphs].to_vec(),
        boxes: row.boxes[..ink_count].to_vec(),
        reaches: row.reaches[..ink_count].to_vec(),
    };
    let (gap, _, _) = arc.solve(n, room, copies);
    let (_, (end, at), _) = arc.lay(n, gap);
    Some((gap, at >= arc.cb || end.is_nan() || end <= TOUCH))
}

/// Test seam (#291, ruling R34): the part of `outline`'s half `half` a
/// line may cover with `clear` kept at its junctions, and the half's
/// junctions — [`Layout::room`], which never inverts.
pub(crate) fn room_seam(outline: &Outline, half: usize, clear: [f32; 2]) -> ((f32, f32), (f32, f32)) {
    let halves = Halves::of(outline, MIN_TABLE_SPACING);
    let lay = Layout::new(&halves, true, Work::new(0), Vec::new());
    (lay.room(half, clear), halves.junctions[half])
}

/// Test seam (#291, ruling R33): `outline`'s two halves, each as its
/// junctions and apex along its path — from the middle of the left
/// side, clockwise for the first, counterclockwise for the second — and
/// the outline's length.
pub(crate) fn halves_seam(outline: &Outline) -> ([(f32, f32); 2], [f32; 2], f32) {
    let halves = Halves::of(outline, MIN_TABLE_SPACING);
    (halves.junctions, halves.apexes, halves.length)
}
