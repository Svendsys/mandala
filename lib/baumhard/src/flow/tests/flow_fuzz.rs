// SPDX-License-Identifier: MPL-2.0

//! TextFlow's fuzz properties (design D29; TEST_CONVENTIONS §T14):
//! shaping and placing arbitrary strings, which a map hands the app in
//! every span. The flow_raw fuzz target shapes its bytes, read as
//! text, in every layout; flow_structured reads its bytes as choices
//! ([`Choices`](crate::util::tests::choices::Choices)) and builds spans
//! of hostile text in every face, size, weight and slant, then shapes
//! and places them as a box, around an outline, along a curve or at a
//! point, with every fit mode.
//!
//! What a flow must satisfy, whatever its text and its geometry:
//!
//! - **No panic**, under the font lock the caller holds.
//! - **Every glyph names where it came from:** its span is one of the
//!   flow's or [`FILLER_SPAN`](crate::flow::FILLER_SPAN), and its bytes are a range of that span's
//!   text that starts and ends on a character boundary — what a click on
//!   a linked glyph is resolved through.
//! - **The metrics are numbers:** every advance, size, pen position,
//!   ascent and descent is finite, and so is the line height.
//! - **Placement is finite and bounded** (#239, ruling R6): every placed
//!   position is finite whatever the path, every placed glyph names a
//!   glyph of the run it refers to, and no placement holds more than
//!   [`MAX_PLACED_GLYPHS`](crate::flow::MAX_PLACED_GLYPHS).
//! - **A path too long is not laid, and says so** (#363, ruling B42.1):
//!   the harness measures each outline and curve itself, in `f64` from
//!   its own numbers. Along one clearly past
//!   [`MAX_PATH_LENGTH`](crate::flow::MAX_PATH_LENGTH) nothing is laid and
//!   the placement names the reason; along one clearly within it, it
//!   does not, and is owed what any path is
//!   (`held_to_the_limit`).
//! - **A frame's inks never touch** (rulings R38.1, R44.2), whatever
//!   its layout — span, sides and spacing drawn too (ruling R44.4) —
//!   and its text is cut to what it lays inside the timeout
//!   ([`fits_in_time`](crate::flow::tests::flow_fuzz::fits_in_time)).
//! - **An input's frames fit in the fuzz timeout** (rulings R45.1,
//!   R46, R47.2): each target lays one budgeted placement an input — a
//!   frame, a `Repeat` ring (#310), or a placement along an open path
//!   (#313) — whose budget is at most what the harness counts for it and
//!   whose work is at most that budget and the overshoot its weights allow
//!   (`frame_work_steps`, `ring_work_steps`), and the input's work
//!   together is at most
//!   [`INPUT_STEPS`](crate::flow::tests::flow_fuzz::INPUT_STEPS), three
//!   quarters of the timeout at the ASan build's cost a counted step.
//! - **A box is a box:** its size is finite, non-negative, at least the
//!   usable part of the minimum asked for, and one glyph-span entry per
//!   laid-out glyph.
//!
//! The geometry is hostile on purpose (any `f32`, `NaN` and the
//! infinities included): placement's promise is "whatever the path".
//! What the document bounds is kept in its bounds — a `Fit` range
//! passes [`check_fit`](crate::document::bounds::check_fit), a start
//! point's `at` is in `0..=1`, sizes are in points — because placement
//! receives those from a loaded document, never raw.

use std::collections::BTreeSet;

use glam::{DVec2, Vec2};

use crate::document::bounds;
use crate::document::element::DirectionalGlyphs;
use crate::document::resolve::ResolvedText;
use crate::document::values::{
    Align, Direction, Edge, FitMode, FontSize, LineSpan, Percent, Rgba, Shape, StartPoint, Weight,
};
use crate::flow::place::halves::{self, frame_budget, frame_work_steps, table_steps, touch_looks, NEARER};
use crate::flow::place::pitch::place_pitched_capped;
use crate::flow::place::ring::{ring_work_steps, RingLoss, RING_STEPS};
use crate::flow::place::{
    frame_halves, place_on_closed_capped, place_on_open_capped, setup_table_samples, size_factor, Trace,
    INK_TOLERANCE, MIN_TABLE_SPACING,
};
use crate::flow::tests::support::raster_box;
use crate::flow::{
    offset, outline, place_at_point, shape_box, shape_run, Curve, FlowSpan, GlyphMetrics, Outline, PathEnd,
    PlacedRun, Rect, RingLayout, ShapedBox, ShapedRun, FILLER_SPAN, MAX_PATH_LENGTH, MAX_PLACED_GLYPHS,
    MAX_TABLE_SAMPLES,
};
use crate::font::fonts::{self, AppFont, FontSystemLease, COMPILED_FONT_ID_MAP};
use crate::util::test_faces::any_face;
use crate::util::tests::choices::Choices;

/// The most characters a structured span holds: enough for a cut, a
/// repeat and a fit to have something to do, few enough that one input
/// shapes in milliseconds.
pub const MAX_SPAN_CHARS: u32 = 64;

/// The most glyphs a frame's text is shaped to here (rulings R44.2,
/// R45.1, R46.3): the most a frame of the lightest text — one face, no
/// glyph that no face holds, a short side ornament — may hold and still
/// be laid, to the whole of its budget and its overshoot past it
/// (`frame_work_steps`), within [`INPUT_STEPS`]: 151 glyphs, 3,000 glyph
/// steps each of budget and some 74 more of shaping, inking and lays,
/// 464,172 steps, 14.99 s at [`ASAN_STEP_NANOS`] a step (150 until #304
/// counted a reshape at a size as no shaping, some 65 a glyph more; 152
/// until a line's lay counted its path's reads past one a cluster, some
/// 24 a glyph more in its overshoot, #313 ruling B18.1 §2).
/// `test_each_flow_harness_lays_an_input_in_three_quarters_of_the_timeout`
/// holds it to that: the most, and no more. A heavier text — glyphs in
/// many faces — or a heavier ornament is cut further ([`framed`]). A longer text's frame is laid from as
/// much of it as fits: the engine places the whole of a real text,
/// bounded by its glyphs; a fuzz input is held to what it can lay
/// inside the timeout.
pub const MAX_FRAME_GLYPHS: usize = 151;

/// The most glyphs a `Repeat` ring the harnesses lay lays (rulings
/// B17.2a, B17.2b): the most whose budget, its overshoot past it for a
/// copy of [`MAX_FRAME_GLYPHS`] glyphs beside it (`ring_work_steps`), fits
/// [`INPUT_STEPS`] — the ring is an input's one budgeted placement — 154
/// glyphs, 462,479 steps. A ring's budget is scaled by the glyphs it will
/// lay, at most its cap: in a map 65,536, by which a ring far from the
/// origin, its glyphs reading its path a thousand times each, takes
/// 26,214,400 steps, the most a ring may (seed 2771, #410). The harnesses lay it with this cap
/// instead (`place_on_closed_capped`), its whole text and its whole path,
/// so its far-out floats are still walked, over fewer glyphs; cutting its
/// text cannot, since a path some 10²¹ long holds the cap's glyphs of any
/// copy. Its copy is a frame's text, cut to fit as a frame's
/// ([`framed`]), so one copy always fits the cap.
/// `test_each_flow_harness_lays_an_input_in_three_quarters_of_the_timeout`
/// holds it to that: the most, and no more. That is for a path of no
/// table, a rounded rectangle's or a circle's; a ring's table is counted
/// in its setup (ruling B16.3a), and `ring_cap` lowers the cap by it.
pub const MAX_RING_GLYPHS: usize = 154;

/// The cap a harness lays a `Repeat` ring of `copy` glyphs a copy with,
/// its path's table of `tables` samples (`setup_table_samples`), and a
/// directional one's reshape and inking `setup` steps
/// ([`directional_setup`], nothing for any other ring): held to the
/// timeout (`bounded`), the most glyphs, [`MAX_RING_GLYPHS`] at most,
/// whose ring of a copy of [`MAX_FRAME_GLYPHS`] glyphs fits
/// [`INPUT_STEPS`] (`ring_work_steps`) — no fewer than the glyphs of the
/// longest copy a frame's cut leaves beside a table of as many samples
/// ([`fits_in_time`]), so one copy always fits the cap still
/// (`test_a_rings_cap_holds_the_copy_its_tables_leave`); replaying a finding, as many glyphs as one copy at least, as a
/// finding's frame text is laid as found ([`FOUND_FRAME_GLYPHS`]), so
/// that its ring is laid once whole.
pub(crate) fn ring_cap(copy: usize, bounded: bool, tables: usize, setup: usize) -> usize {
    if bounded {
        (0..=MAX_RING_GLYPHS)
            .rev()
            .find(|&cap| ring_work_steps(cap, MAX_FRAME_GLYPHS, tables, setup) <= INPUT_STEPS)
            .unwrap_or(0)
    } else {
        MAX_RING_GLYPHS.max(copy)
    }
}

/// What a harness lays a ring of `run`, of fit `fit` and laid as `layout`
/// round a path of `tables` samples, with, where it lays text by direction
/// (#387): a `Repeat` ring's reshape and inking, which its lay charges
/// before it first reads its budget, predicted (`flow::setup_steps`), so
/// that its cap and the input's share count them ([`ring_cap`],
/// `ring_work_steps`). Held to the timeout (`bounded`), a ring whose
/// predicted setup leaves no cap within [`INPUT_STEPS`] — a text of code
/// points no face draws, each a `.notdef` pass past any rate — is laid by
/// its spans alone, its directional texts left out, as the harnesses cut a
/// frame's text to what fits: the layout so laid, and a setup of nothing.
/// Otherwise `None` for the layout, which is laid as drawn, and its
/// setup: nothing for any other ring. Cost: a reshape of `run`, for a
/// directional ring.
pub(crate) fn directional_setup(
    run: &ShapedRun,
    fit: &FitMode,
    layout: &RingLayout,
    flow: &ResolvedText,
    tables: usize,
    bounded: bool,
    fs: &mut FontSystemLease,
) -> (Option<RingLayout>, usize) {
    if !matches!(fit, FitMode::Repeat) || !layout.directional.is_set() {
        return (None, 0);
    }
    let setup = crate::flow::setup_steps(run, &layout.directional, flow, fs.fonts());
    if !bounded || ring_work_steps(0, MAX_FRAME_GLYPHS, tables, setup) <= INPUT_STEPS {
        return (None, setup);
    }
    #[cfg(test)]
    DIRECTIONAL_LEFT_OUT.with(|n| n.set(n.get() + 1));
    let spans_alone = RingLayout {
        directional: DirectionalGlyphs::default(),
        ..layout.clone()
    };
    (Some(spans_alone), 0)
}

#[cfg(test)]
thread_local! {
    /// Test counter (#387): the directional rings a harness laid by their
    /// spans alone on this thread, their predicted setup leaving no cap
    /// within the timeout ([`directional_setup`]).
    pub(crate) static DIRECTIONAL_LEFT_OUT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The samples of the arc-length tables a harness counts a path of
/// `curves` with before it is laid (#313): the most one curve's table
/// holds, [`MAX_TABLE_SAMPLES`] and its closing sample, for each curve but
/// a line, which builds none (`ArcPath::open`). What a placement along it
/// counts in its setup is held to no more ([`InputWork::open`],
/// [`InputWork::pitched`]).
pub(crate) fn open_tables(curves: &[Curve]) -> usize {
    curves
        .iter()
        .filter(|curve| !matches!(curve, Curve::Line(..)))
        .count()
        .saturating_mul(MAX_TABLE_SAMPLES + 1)
}

/// The cap a harness lays a placement along an open path of `copy` glyphs
/// with, its path's tables of `tables` samples at most (#313, as ruling
/// B17.2b has it for a ring): held to the timeout (`bounded`), the most
/// glyphs, [`MAX_RING_GLYPHS`] at most, whose placement — its budget
/// scaled by them and what it may take past it, a ring's
/// (`ring_work_steps`), the one cluster that may find it spent no wider
/// than its whole text — fits [`INPUT_STEPS`] as an input's one budgeted
/// placement, with the one `reshape` of its run that may run past its
/// budget (`path_reshape_steps`, #387; nothing for a fit that makes none);
/// `None` where not even none does. Its whole text and path are laid, so
/// a path far from the origin is walked there, over fewer glyphs.
/// Replaying a finding, [`MAX_PLACED_GLYPHS`], as a map lays it.
pub(crate) fn open_cap(copy: usize, tables: usize, bounded: bool, reshape: usize) -> Option<usize> {
    if !bounded {
        return Some(MAX_PLACED_GLYPHS);
    }
    (0..=MAX_RING_GLYPHS)
        .rev()
        .find(|&cap| ring_work_steps(cap, copy, tables, reshape) <= INPUT_STEPS)
}

/// The glyph steps a whole-glyph placement along an open path
/// (`place_pitched`) at most `cap` glyphs, its path's tables of `tables`
/// samples at most, may take (#313): its budget, and its setup and its
/// tables, counted before it first reads its budget.
pub(crate) fn pitched_work_steps(cap: usize, tables: usize) -> usize {
    frame_budget(cap)
        .saturating_add(RING_STEPS)
        .saturating_add(table_steps(tables))
}

/// The cap a harness lays a whole-glyph placement along an open path with,
/// its path's tables of `tables` samples at most (#313): held to the
/// timeout (`bounded`), the most glyphs, [`MAX_RING_GLYPHS`] at most, whose
/// placement may take no more than fits [`INPUT_STEPS`]
/// ([`pitched_work_steps`]) as an input's one budgeted placement; `None`
/// where not even none does. Replaying a finding, [`MAX_PLACED_GLYPHS`].
pub(crate) fn pitched_cap(tables: usize, bounded: bool) -> Option<usize> {
    if !bounded {
        return Some(MAX_PLACED_GLYPHS);
    }
    (0..=MAX_RING_GLYPHS)
        .rev()
        .find(|&cap| pitched_work_steps(cap, tables) <= INPUT_STEPS)
}

/// The most glyphs a frame's text was shaped to when the committed flow
/// findings were found (ruling R44.2): what their replays lay, so that
/// each still exercises the frame it was found in
/// ([`check_flow_bytes_in_every_fit`], [`check_flow_structured_as_found`]).
pub const FOUND_FRAME_GLYPHS: usize = 320;

/// The frames flow_raw lays an input round its rectangle, each in a fit
/// mode that tracks its halves or as a `Repeat` ring ([`raw_frame_fits`];
/// ruling R45.1). One: a frame's budget is at least 400,000 glyph steps
/// whatever its text (`TRACK_BUDGET`), so two frames may take 800,000
/// steps, 25.8 s at [`ASAN_STEP_NANOS`] a step, past
/// [`INPUT_WORK_MICROS`] however few glyphs they share — and three, as
/// before R45, 38.8 s. A ring's budget is a frame's (#310), so the ring
/// the target laid besides its frame until then is one of the modes it
/// draws; and since #313 so is each placement along its line, which it
/// draws in place of its frame ([`raw_line`]).
pub const RAW_FRAMES: usize = 1;

/// The frames flow_structured lays an input: one, round its outline,
/// when it draws an outline at all — a `Repeat` ring among them, which is
/// budgeted as a frame is (#310). Where it draws a curve, it lays one
/// placement along it instead, budgeted so too (#313).
pub const STRUCTURED_FRAMES: usize = 1;

/// `scripts/fuzz.sh`'s `-timeout`, in seconds: the longest one input
/// may run before libFuzzer reports it as a finding.
pub const FUZZ_TIMEOUT_SECONDS: u64 = 20;

/// The most one input's frames may take under the ASan fuzz build, in
/// microseconds: three quarters of [`FUZZ_TIMEOUT_SECONDS`], 15 s
/// (ruling R45.1). The quarter left is for the work no frame counts —
/// shaping the input's text, the box, cutting a frame's text
/// ([`framed`]), the `Repeat` and the placements along a curve and at a
/// point — and for a machine busy with something else.
///
/// That quarter is not derived from the frames' weights, which would not
/// fit it: a frame counts a pass of the shaper through every face,
/// `SHAPE_NOTDEF_STEPS`, 2,200 steps, for each distinct one-code-point
/// glyph no face holds, and one a glyph of a line holding a `.notdef`
/// cluster of several code points (#304), by which a 4,096-byte raw input
/// of some 1,365 distinct private-use characters would shape for some
/// 48 s.
/// The weight bounds a pass; for one code point the shaper asks each
/// face's character map, once a font system (#456), and the published
/// shaper's fallback, which shaped the whole segment in each face, was
/// measured at some 6 ms a segment, and 0.15 to 0.3 ms a `.notdef` past the first, in a
/// debug build (review 5739829769). Until #304 a frame counted the pass
/// for every `.notdef`, a run of them some 30× over.
pub const INPUT_WORK_MICROS: u64 = FUZZ_TIMEOUT_SECONDS * 1_000_000 / 4 * 3;

/// What a counted glyph step of a frame's work costs under the ASan fuzz
/// build, in nanoseconds: the cost frame budgets are turned into time by
/// (rulings R45.2, R46.2) — the most measured, 21.53 µs, times 1.5.
///
/// Measured at e301e041, with the engine's accounting of rulings R46 and
/// R47, on the flow targets built by `scripts/fuzz.sh` (`cargo fuzz
/// build`: ASan, debug assertions, the pinned nightly): each frame's
/// `place_on_closed_traced` call timed, and its `Trace::spent` printed,
/// by a temporary instrumentation of the harness, never committed, over
/// every committed flow finding and seed and the heaviest frames a
/// sweep of 2,600 seeded structured inputs drew, each input run three
/// times in one process. The most of any frame's time over its counted
/// steps was 21.53 µs, a small frame on its first, cold run; frames of
/// 10,000 steps or more took 1.3 to 8.9 µs a step. The machine's load
/// average was 1 to 2. #294's PR body has the table.
pub const ASAN_STEP_NANOS: u64 = 32_300;

/// The glyph steps one input's frames may take, all together:
/// [`INPUT_WORK_MICROS`] at [`ASAN_STEP_NANOS`] a step.
pub const INPUT_STEPS: usize = (INPUT_WORK_MICROS * 1_000 / ASAN_STEP_NANOS) as usize;

/// The glyph steps one frame of an input may take, its budget and its
/// overshoot together: an even share of [`INPUT_STEPS`] among `frames`
/// frames.
pub const fn frame_steps(frames: usize) -> usize {
    INPUT_STEPS / frames
}

/// Whether a frame's text shaped as `run`, its sides as `ornament`, its
/// paths' tables of `tables` samples (`setup_table_samples`, ruling
/// B16.3a), and, where it keeps R27's placement with a `Once` filler, its
/// `filled` steps of shaping it with the filler (`halves::filler_steps`,
/// #387; nothing for any other frame), is one the harnesses lay (rulings
/// R45.1, R46.3): at most [`MAX_FRAME_GLYPHS`] glyphs, and laid to the
/// whole of its budget and past it (`frame_work_steps`, a `Fit` frame's
/// as the most) within its share of [`INPUT_STEPS`] among `frames`
/// frames.
pub fn fits_in_time(
    run: &ShapedRun,
    ornament: Option<&ShapedRun>,
    frames: usize,
    tables: usize,
    filled: usize,
) -> bool {
    run.glyphs.len() <= MAX_FRAME_GLYPHS
        && frame_work_steps(run, ornament, true, tables, filled) <= frame_steps(frames.max(1))
}

/// The work an input's frames may take, counted as they are laid
/// (rulings R45.1, R47.2): each frame's budget and its overshoot past it
/// (`frame_work_steps`), the most its work may take.
#[derive(Default)]
pub(crate) struct InputWork {
    frames: usize,
    steps: usize,
}

impl InputWork {
    /// Count a frame of `run` (sides shaped as `ornament`, a `Fit` frame
    /// `sized`, its paths' tables of `tables` samples, its `Once` filler's
    /// shaping predicted at `filled` steps, `halves::filler_steps`), laid
    /// with `trace`: the most it may take, `frame_work_steps`. The engine
    /// counts the tables its setup builds, as many samples as
    /// `setup_table_samples` said before it was laid (ruling B16.3a), and
    /// what it charged for its filler (`Trace::filled`) exactly as
    /// predicted: the shaping where it kept R27's placement, nothing
    /// otherwise (#387). It scales a frame's budget
    /// by its text's glyphs once cut, never more than the run has, spends
    /// no more than its budget and its overshoot, and no touch check of it
    /// looks at more than `touch_looks` pairs a box of the classes of
    /// height it holds, nor a side arc's check holds more classes than its
    /// arc held back for, nor a check of `untouched` more than its share
    /// was held back for — what overshoot rests on (rulings R48.2, R51.2,
    /// B46.2): properties.
    #[allow(clippy::too_many_arguments)] // a frame's lay, and what it was predicted to charge.
    pub(crate) fn frame(
        &mut self,
        run: &ShapedRun,
        ornament: Option<&ShapedRun>,
        sized: bool,
        tables: usize,
        filled: usize,
        trace: &Trace,
        what: &str,
    ) -> Result<(), String> {
        let budget = frame_budget(run.glyphs.len());
        let most = frame_work_steps(run, ornament, sized, tables, filled);
        if trace.filled != filled {
            return Err(format!(
                "{what}: a frame charged {} glyph steps for its filler, not the {filled} predicted (#387)",
                trace.filled
            ));
        }
        if trace.tables != tables {
            return Err(format!(
                "{what}: a frame's setup counted tables of {} samples, not the {tables} its outline gives (ruling B16.3a)",
                trace.tables
            ));
        }
        if !trace.looks.within() {
            let (looks, boxes, classes) = trace.looks.worst;
            return Err(format!(
                "{what}: a touch check looked at {looks} pairs of {boxes} boxes of {classes} classes of height, past {} a box (rulings R48.2, R51.2)",
                touch_looks(classes)
            ));
        }
        if trace.looks.classes > trace.looks.reserved {
            return Err(format!(
                "{what}: a side arc's touch check held {} classes of height, past the {} its arc held back for (ruling R51.2)",
                trace.looks.classes, trace.looks.reserved
            ));
        }
        let (held, reserved) = trace.looks.untouched;
        if held > reserved {
            return Err(format!(
                "{what}: a touch check of `untouched` held {held} classes of height, past the {reserved} its share was held back for (ruling B46.2)"
            ));
        }
        if trace.budget > budget {
            return Err(format!(
                "{what}: a frame budgeted {} glyph steps, past the {budget} its {} glyphs give",
                trace.budget,
                run.glyphs.len()
            ));
        }
        if trace.spent > most {
            return Err(format!(
                "{what}: a frame took {} glyph steps, past its budget of {} and its overshoot, {most} in all",
                trace.spent, trace.budget
            ));
        }
        self.frames += 1;
        self.steps += most;
        Ok(())
    }

    /// Count a `Repeat` ring of copies of `run`, laid at most `cap`
    /// glyphs as `placed`, with `trace`, a directional one's reshape and
    /// inking predicted at `setup` steps ([`directional_setup`], #387): the
    /// most it may take, `ring_work_steps` of its cap and that setup (#310,
    /// rulings B17.1a, B17.2b). What its lay charged before it first read
    /// its budget (`Trace::setup`) is exactly the prediction where the lay
    /// reshaped, and nothing where it did not: where its outline was too
    /// small for two runs, and it was laid by its spans alone, or too long
    /// to lay, and nothing was laid. (A lay that reshaped and recorded
    /// nothing reads as one that did not; `most` counts the prediction
    /// either way.) The
    /// engine scales a ring's budget by the glyphs it will lay, never more
    /// than its cap, places no more than its cap, spends no more than its
    /// budget and the one cluster past it that found it spent, and reports
    /// a ring its cap cut short: properties. A ring cut
    /// (`PlacedRun::truncated`) that kept a whole copy was stopped by its
    /// cap, and says so: the one cut that reports nothing is the path's,
    /// of a ring too short for one copy, which lacks a letter or a mark of
    /// it, however many glyphs it lays. A
    /// ring its budget stopped after whole copies is not cut — it keeps
    /// them, unclosed — so this does not see it; the ring grid's silence
    /// check does (`ring_budget_tests`, ruling B17.1c).
    #[allow(clippy::too_many_arguments)] // a ring's lay, and what it was predicted to charge.
    pub(crate) fn ring(
        &mut self,
        run: &ShapedRun,
        cap: usize,
        tables: usize,
        setup: usize,
        placed: &PlacedRun,
        trace: &Trace,
        what: &str,
    ) -> Result<(), String> {
        let copy = run.glyphs.len();
        let budget = frame_budget(cap);
        let most = ring_work_steps(cap, copy, tables, setup);
        if trace.setup != 0 && trace.setup != setup {
            return Err(format!(
                "{what}: a ring charged {} glyph steps before it read its budget, where {setup} were predicted (#387)",
                trace.setup
            ));
        }
        if trace.tables != tables {
            return Err(format!(
                "{what}: a ring's setup counted a table of {} samples, not the {tables} its outline gives (ruling B16.3a)",
                trace.tables
            ));
        }
        if trace.glyphs > cap || trace.budget > budget {
            return Err(format!(
                "{what}: a ring budgeted {} glyph steps for {} glyphs, past the {budget} its cap of {cap} gives",
                trace.budget, trace.glyphs
            ));
        }
        if trace.spent > most {
            return Err(format!(
                "{what}: a ring took {} glyph steps, past its budget of {} and its overshoot, {most} in all ({:?})",
                trace.spent, trace.budget, trace.ring
            ));
        }
        if placed.glyphs.len() > cap {
            return Err(format!(
                "{what}: a ring placed {} glyphs, past its cap of {cap} (ruling B17.2a)",
                placed.glyphs.len()
            ));
        }
        // A ring of letters too short for one copy lays the marks between
        // two copies at both its meetings: its glyphs may count a copy where
        // it lacks a letter of one, or a mark (#425). A line drops its spaces
        // where it parts, so those are not counted.
        let whole = || {
            let mut left: BTreeSet<usize> = (0..copy).filter(|&i| !run.glyphs[i].blank).collect();
            placed.glyphs.iter().for_each(|g| {
                left.remove(&(g.glyph as usize));
            });
            left.is_empty()
        };
        if placed.truncated && copy > 0 && placed.glyphs.len() >= copy && whole() && trace.ring.is_none() {
            return Err(format!(
                "{what}: a ring cut at {} glyphs of {copy} a copy, its cap {cap}, reported nothing: capped silently",
                placed.glyphs.len()
            ));
        }
        self.frames += 1;
        self.steps += most;
        Ok(())
    }

    /// Count a placement of `run` along an open path, laid at most `cap`
    /// glyphs as `placed`, with `trace`, its path's tables of `tables`
    /// samples at most ([`open_tables`]), one reshape of its run predicted
    /// at `reshape` steps (`path_reshape_steps`, #387): the most it may
    /// take, `ring_work_steps` of its cap and that reshape (#313, as a
    /// ring's). The engine counts tables of no more samples, scales its
    /// budget by no more than its cap, places no more than its cap,
    /// charges each reshape exactly as predicted (`Trace::reshaped`, the
    /// most one charged: the prediction where it reshaped, nothing where
    /// it made none), and spends no more than its budget, the one reshape
    /// past it and the one cluster past it that found it spent:
    /// properties. Its silence is the engine's grid's to hold
    /// (`open_budget_tests`): a placement along an open path is cut by its
    /// path too, which says nothing.
    #[allow(clippy::too_many_arguments)] // a placement's lay, and what it was predicted to charge.
    pub(crate) fn open(
        &mut self,
        run: &ShapedRun,
        cap: usize,
        tables: usize,
        reshape: usize,
        placed: &PlacedRun,
        trace: &Trace,
        what: &str,
    ) -> Result<(), String> {
        let copy = run.glyphs.len();
        let budget = frame_budget(cap);
        if trace.reshaped != 0 && trace.reshaped != reshape {
            return Err(format!(
                "{what}: a placement charged {} glyph steps for one reshape, where {reshape} were predicted (#387)",
                trace.reshaped
            ));
        }
        if trace.tables > tables {
            return Err(format!(
                "{what}: a placement's setup counted tables of {} samples, past the {tables} its path's curves hold",
                trace.tables
            ));
        }
        if trace.glyphs > cap || trace.budget > budget {
            return Err(format!(
                "{what}: a placement budgeted {} glyph steps for {} glyphs, past the {budget} its cap of {cap} gives",
                trace.budget, trace.glyphs
            ));
        }
        let most = ring_work_steps(cap, copy, trace.tables, reshape);
        if trace.spent > most {
            return Err(format!(
                "{what}: a placement took {} glyph steps, past its budget of {} and its overshoot, {most} in all ({:?})",
                trace.spent, trace.budget, trace.ring
            ));
        }
        if placed.glyphs.len() > cap {
            return Err(format!(
                "{what}: a placement placed {} glyphs, past its cap of {cap}",
                placed.glyphs.len()
            ));
        }
        self.frames += 1;
        self.steps += ring_work_steps(cap, copy, tables, reshape);
        Ok(())
    }

    /// Count a whole-glyph placement along an open path (`place_pitched`),
    /// laid at most `cap` glyphs as `placed`, with `trace`, its path's
    /// tables of `tables` samples at most ([`open_tables`]): the most it
    /// may take, [`pitched_work_steps`] of its cap (#313). The engine counts
    /// tables of no more samples, scales its budget by no more than its
    /// cap, places no more than its cap, spends no more than its budget but
    /// for its setup and its tables, and reports a placement its cap held:
    /// properties.
    pub(crate) fn pitched(
        &mut self,
        cap: usize,
        tables: usize,
        placed: &PlacedRun,
        trace: &Trace,
        what: &str,
    ) -> Result<(), String> {
        let budget = frame_budget(cap);
        if trace.tables > tables {
            return Err(format!(
                "{what}: a placement's setup counted tables of {} samples, past the {tables} its path's curves hold",
                trace.tables
            ));
        }
        if trace.glyphs > cap || trace.budget > budget {
            return Err(format!(
                "{what}: a placement budgeted {} glyph steps for {} glyphs, past the {budget} its cap of {cap} gives",
                trace.budget, trace.glyphs
            ));
        }
        let setup = RING_STEPS.saturating_add(table_steps(trace.tables));
        if trace.spent > trace.budget.max(setup) {
            return Err(format!(
                "{what}: a placement took {} glyph steps, past its budget of {} and its setup's {setup} ({:?})",
                trace.spent, trace.budget, trace.ring
            ));
        }
        if placed.glyphs.len() > cap {
            return Err(format!(
                "{what}: a placement placed {} glyphs, past its cap of {cap}",
                placed.glyphs.len()
            ));
        }
        if placed.truncated && trace.ring.is_none() {
            return Err(format!(
                "{what}: a placement held to its cap of {cap} at {} glyphs reported nothing: capped silently",
                placed.glyphs.len()
            ));
        }
        self.frames += 1;
        self.steps += pitched_work_steps(cap, tables);
        Ok(())
    }

    /// Whether the input's frames, laid to their whole budgets and past
    /// them, fit in [`INPUT_STEPS`]: what holds the harness to the
    /// timeout on every input, as
    /// `test_each_flow_harness_lays_an_input_in_three_quarters_of_the_timeout`
    /// holds its constants.
    pub(crate) fn within_the_timeout(&self) -> Result<(), String> {
        if self.steps > INPUT_STEPS {
            return Err(format!(
                "an input's {} frames may take {} glyph steps, past the {INPUT_STEPS} one input may take",
                self.frames, self.steps
            ));
        }
        Ok(())
    }
}

/// The ornament of a ring's `sides`, shaped alone in `style` at `scale`:
/// what its frame's shaping and inking are counted from
/// (`frame_work_steps`). `None` without sides.
pub(crate) fn ornament_run(
    layout: &RingLayout,
    style: &ResolvedText,
    scale: f32,
    fs: &mut FontSystemLease,
) -> Option<ShapedRun> {
    let (ornament, _) = layout.sides.as_ref()?;
    Some(shape_run(
        &[FlowSpan {
            text: ornament,
            style,
            link: None,
        }],
        scale,
        fs,
    ))
}

/// The most characters a fuzzed side ornament [`ring_layout`] draws holds:
/// a short one, every copy of it laid many times round each junction.
/// A long one is drawn after it ([`long_ornament`], ruling R50.3).
const MAX_ORNAMENT_CHARS: u32 = 4;

/// Characters a structured span draws from besides any code point:
/// combining marks, ZWJ sequences, variation selectors, regional
/// indicators, right-to-left letters, bidi controls, every paragraph
/// separator, controls and box-drawing glyphs.
const INTERESTING: [char; 28] = [
    'a',
    ' ',
    '\u{301}',
    '\u{302}',
    '\u{200D}',
    '\u{FE0F}',
    '\u{1F469}',
    '\u{1F4BB}',
    '\u{1F1EF}',
    '\u{1F1F5}',
    '\u{5D0}',
    '\u{627}',
    '\u{644}',
    '\u{202E}',
    '\u{2066}',
    '\n',
    '\r',
    '\u{1C}',
    '\u{85}',
    '\u{2028}',
    '\u{2029}',
    '\t',
    '\u{0}',
    '\u{7F}',
    '─',
    '═',
    '\u{E000}',
    '\u{FFFD}',
];

/// Every property of `bytes` read as text (lossily: a raw input need
/// not be UTF-8), shaped as one span in each layout: the flow_raw
/// target's whole body.
///
/// It lays one budgeted placement an input, so that the input's work is
/// held inside the fuzz timeout (ruling R45.1): [`RAW_FRAMES`] frames
/// round its rectangle, in fit modes drawn from the bytes
/// ([`raw_frame_fits`]) — a `Repeat` ring among them, which is budgeted as
/// a frame is (#310) — or, drawn in their place, one placement along its
/// line ([`raw_line`]), each budgeted as a ring is since #313.
/// [`check_flow_bytes_in_every_fit`] lays all three frames, the ring and
/// every placement along the line, as a finding's replay does.
pub fn check_flow_bytes(bytes: &[u8]) -> Result<(), String> {
    let line = raw_line(bytes);
    let fits = if line.is_some() {
        Vec::new()
    } else {
        raw_frame_fits(bytes)
    };
    check_raw(bytes, &fits, line.as_ref(), true)
}

/// [`check_flow_bytes`] with a frame in every fit mode a frame tracks
/// its halves in — `Fit`, `Spread` and `Once` — as the flow_raw target
/// laid every input before ruling R45, its text cut as it was when the
/// committed findings were found ([`FOUND_FRAME_GLYPHS`]), and each
/// frame laid in both [`RingLayout::whole`] — the layout every input
/// was laid in before ruling R44.4, and every committed raw finding was
/// found in — and the layout its bytes draw ([`ring_layout`]): what a
/// committed raw finding replays through, so that it still exercises
/// every frame it was found in, and a finding found since R44.4 the
/// frame it was found in. It is not held to the per-input work bound,
/// which is the fuzz timeout's, and a test has none.
pub fn check_flow_bytes_in_every_fit(bytes: &[u8]) -> Result<(), String> {
    check_raw(bytes, &frame_fits(), None, false)
}

/// The fit modes a flow_raw frame is laid in, in the order
/// [`raw_frame_fits`] draws them: every one of them tracks its halves
/// (`place_halves`), so each is budgeted (`frame_budget`).
pub fn frame_fits() -> [FitMode; 3] {
    [
        FitMode::Fit { min: 0.5, max: 2.0 },
        FitMode::Spread,
        FitMode::Once {
            filler: Some("·".to_string()),
        },
    ]
}

/// The [`RAW_FRAMES`] fit modes flow_raw lays `bytes`' frames in
/// (ruling R45.1): read as choices after the ring's layout
/// ([`ring_layout`]), the first of them is any of [`frame_fits`], and
/// the rest follow it in turn — or, one time in four, a `Repeat` ring,
/// budgeted as a frame is (#310), is laid in their place, so that an
/// input lays one budgeted placement round its rectangle: two would pass
/// the timeout. An input whose choices run out before it — every
/// committed raw finding but the ones that spell a layout — draws `Fit`,
/// the mode most of them were found in.
pub fn raw_frame_fits(bytes: &[u8]) -> Vec<FitMode> {
    raw_draws(bytes).0
}

/// What flow_raw draws from `bytes`, in the order it draws it, by the one
/// body that draws it (review 5902086644): its frames' fit modes
/// ([`raw_frame_fits`]) and the placement along its line in place of its
/// frame, if any ([`raw_line`]) — so that a draw added to or moved in one
/// moves the other with it, and an input draws what it drew before.
fn raw_draws(bytes: &[u8]) -> (Vec<FitMode>, Option<RawLine>) {
    let mut choices = Choices::new(bytes);
    ring_layout(&mut choices);
    let fits = frame_fits();
    let first = choices.below(fits.len() as u32) as usize;
    // The ring in place of the frame one time in four, drawn after it so
    // that every input draws the frame it drew before (#310).
    if choices.one_in(4) {
        return (vec![FitMode::Repeat; RAW_FRAMES], None);
    }
    let frames = (0..RAW_FRAMES)
        .map(|k| fits[(first + k) % fits.len()].clone())
        .collect();
    // A placement along the line one time in four, drawn after the frame
    // and the ring (#313).
    let line = if choices.one_in(4) {
        let lines = raw_lines();
        lines.get(choices.below(lines.len() as u32) as usize).cloned()
    } else {
        None
    };
    (frames, line)
}

/// A placement flow_raw lays along its line (#313): a fit mode's, or the
/// whole-glyph pattern's (`place_pitched`).
#[derive(Clone, Debug, PartialEq)]
pub enum RawLine {
    /// The run along the line in this fit mode.
    Open(FitMode),
    /// The run as whole glyphs along the line, as a connector's ornament.
    Pitched,
}

/// The placements flow_raw lays along its line: `Repeat`, each of
/// [`frame_fits`], and the whole-glyph pattern.
pub fn raw_lines() -> Vec<RawLine> {
    std::iter::once(RawLine::Open(FitMode::Repeat))
        .chain(frame_fits().into_iter().map(RawLine::Open))
        .chain(std::iter::once(RawLine::Pitched))
        .collect()
}

/// The placement flow_raw lays along its line in place of its frame, if
/// any (#313): each placement along it is budgeted as a ring is, and an
/// input lays one budgeted placement (ruling R45.1) — so one time in four,
/// where it draws no ring, it lays one of [`raw_lines`], drawn after the
/// frame and the ring ([`raw_frame_fits`]), and no frame. An input whose
/// choices run out before it — every committed raw finding — lays its
/// frame, as it did.
pub fn raw_line(bytes: &[u8]) -> Option<RawLine> {
    raw_draws(bytes).1
}

/// [`check_flow_bytes`]'s body, its frames laid in `fits` and, along its
/// line, `line`, held to the per-input work bound with `bounded`;
/// without, replaying a finding, laid in [`RingLayout::whole`] as well as
/// the layout its bytes draw, and every placement along its line.
pub(crate) fn check_raw(
    bytes: &[u8],
    fits: &[FitMode],
    line: Option<&RawLine>,
    bounded: bool,
) -> Result<(), String> {
    // Any text: the properties hold whatever faces the host has.
    let _any = any_face();
    let text = String::from_utf8_lossy(bytes);
    let style = plain_style();
    let spans = [FlowSpan {
        text: &text,
        style: &style,
        link: None,
    }];
    fonts::init();
    let mut fs = FontSystemLease::new("flow fuzz");
    let shaped = shape_box(&spans, None, Align::Left, &mut fs);
    check_box(&spans, &shaped, None)?;
    let run = shape_run(&spans, 1.0, &mut fs);
    check_run(&spans, &run, "the run")?;
    // The frames' layout, drawn from the same bytes read as choices
    // (ruling R44.4). A replay lays them over their whole halves with no
    // sides too, as every input was laid before R44.4: a finding's bytes
    // are text, not zeros, and draw another layout from the one it was
    // found in (review 5739829769).
    let layouts = laid_layouts(ring_layout(&mut Choices::new(bytes)), bounded);
    // The input's work, its frames' and what it lays along its line
    // together (ruling R45.1, #313).
    let mut work = InputWork::default();
    if !fits.is_empty() || !bounded {
        for layout in &layouts {
            frames_round_a_rectangle(&text, &style, layout, fits, bounded, &mut work, &mut fs)
                .map_err(|why| format!("{why}, laid {layout:?}"))?;
        }
    }
    // Along its line: held to the timeout, the one placement drawn in
    // place of its frame (#313); replaying a finding, every one.
    let curve = Curve::Line(Vec2::ZERO, Vec2::new(200.0, 0.0));
    let lines = if bounded {
        line.into_iter().cloned().collect()
    } else {
        raw_lines()
    };
    for laid in lines {
        match laid {
            RawLine::Open(fit) => check_open(
                &spans, &run, &curve, &fit, 1.0, 1.0, bounded, &style, &mut work, &mut fs,
            )
            .map_err(|why| format!("along a line: {why}"))?,
            RawLine::Pitched => check_pitched(&run, &[curve], 1.0, bounded, &mut work)?,
        }
    }
    if bounded {
        work.within_the_timeout()?;
    }
    check_placement(&run, &place_at_point(&run, Vec2::ZERO), false, "at a point")
}

/// `run` of `spans` laid along `curve` in `fit` with `spacing`, at the cap
/// that holds it to the timeout with `bounded` ([`open_cap`]), counted in
/// `work` ([`InputWork::open`], #313): the placement's properties
/// ([`check_placed`]), a text a placement its budget or its cap stopped
/// owed no longer whole — it says so (`Trace::ring`). Laid at none where
/// no cap holds it. Held to the timeout, its text — shaped at `scale` —
/// and its fit are cut to what holds it with its one predicted reshape
/// ([`open_in_time`], #387).
#[allow(clippy::too_many_arguments)] // A placement's inputs, and the work it is counted in.
pub(crate) fn check_open(
    spans: &[FlowSpan<'_>],
    run: &ShapedRun,
    curve: &Curve,
    fit: &FitMode,
    spacing: f32,
    scale: f32,
    bounded: bool,
    flow: &ResolvedText,
    work: &mut InputWork,
    fs: &mut FontSystemLease,
) -> Result<(), String> {
    let tables = open_tables(std::slice::from_ref(curve));
    if open_cap(run.glyphs.len(), tables, bounded, 0).is_none() {
        return Ok(());
    }
    let (fit, cut) = if bounded {
        open_in_time(spans, run, fit, flow, tables, scale, fs)
    } else {
        (fit.clone(), None)
    };
    let fit = &fit;
    let cut_spans: Option<Vec<FlowSpan<'_>>> = cut.as_ref().map(|(texts, _)| {
        texts
            .iter()
            .zip(spans)
            .map(|(text, span)| FlowSpan {
                text,
                style: span.style,
                link: span.link,
            })
            .collect()
    });
    let (spans, run) = match (&cut_spans, &cut) {
        (Some(spans), Some((_, run))) => (spans.as_slice(), run),
        _ => (spans, run),
    };
    let reshape = crate::flow::place::path_reshape_steps(run, fit, flow, fs.fonts());
    let Some(cap) = open_cap(run.glyphs.len(), tables, bounded, reshape) else {
        return Err(format!(
            "the placement: no cap holds a run of {} glyphs with a reshape of {reshape} steps after its cut",
            run.glyphs.len()
        ));
    };
    let mut trace = Trace::default();
    let placed = place_on_open_capped(run, curve, fit, spacing, flow, fs, cap, Some(&mut trace));
    work.open(run, cap, tables, reshape, &placed.1, &trace, "the placement")?;
    #[cfg(test)]
    LAST_CHECKED_OPEN.with(|last| *last.borrow_mut() = Some((run.clone(), placed.1.clone(), trace.clone())));
    // `Spread` and `Fit` solve the gap; the spacing does not enter
    // (ruling R6, reading 7).
    // Owed whole only where the coordinates hold its glyphs apart (ruling
    // B18.1 §9).
    // And only along a path clearly within the longest placement lays
    // (#363); past it nothing is laid, and the placement says why.
    let limit = limit_of(chain_length(std::slice::from_ref(curve)));
    let reports = has_a_glyph_to_lay(run, Laid::Along(fit));
    held_to_the_limit(limit, &placed.1, &trace, reports, "the placement")?;
    let whole = owes_whole_along(run, fit, curve)
        && coordinates_hold_apart(curve_reach(curve), run, fit)
        && trace.ring.is_none()
        && limit == Limit::Within;
    check_placed(spans, run, placed, whole, "the placement")
}

/// What a placement along an open path of `spans`, shaped as `run` at
/// `scale` in `fit`, its path's tables of `tables` samples, is laid with
/// held to the timeout (#387): its fit, and, where they are cut, its texts
/// and their run. Its one reshape that may run past its budget predicted
/// (`path_reshape_steps`) — a `Fit`'s, or a `Once` filler's shaping,
/// `.notdef` passes and all, which a text of code points no face draws
/// makes past any rate of its glyphs — and counted with the rest of its
/// work, a run that no cap holds is cut, each span to the same share of
/// its characters, halved until one does ([`framed`]). A `Once` whose
/// filler's shaping leaves no cap even for no text is laid with no filler
/// first, as a frame's is ([`filler_in_time`]). A cut and a filler left
/// off are counted (`OPEN_CUT`, `OPEN_FILLER_LEFT_OUT`, test counters).
/// A path whose tables leave no cap for the run even with no reshape is
/// the caller's, which lays nothing there.
///
/// Cost: a prediction of the reshape, and where the run is cut, a shaping
/// and a prediction each halving.
pub fn open_in_time(
    spans: &[FlowSpan<'_>],
    run: &ShapedRun,
    fit: &FitMode,
    flow: &ResolvedText,
    tables: usize,
    scale: f32,
    fs: &mut FontSystemLease,
) -> (FitMode, Option<(Vec<String>, ShapedRun)>) {
    let holds = |run: &ShapedRun, fit: &FitMode, fs: &mut FontSystemLease| {
        let reshape = crate::flow::place::path_reshape_steps(run, fit, flow, fs.fonts());
        open_cap(run.glyphs.len(), tables, true, reshape).is_some()
    };
    if holds(run, fit, fs) {
        return (fit.clone(), None);
    }
    let texts: Vec<String> = spans.iter().map(|span| span.text.to_string()).collect();
    let styles: Vec<ResolvedText> = spans.iter().map(|span| span.style.clone()).collect();
    let shaped = |texts: &[String], fs: &mut FontSystemLease| {
        let cut: Vec<FlowSpan<'_>> = texts
            .iter()
            .zip(spans)
            .map(|(text, span)| FlowSpan {
                text,
                style: span.style,
                link: span.link,
            })
            .collect();
        shape_run(&cut, scale, fs)
    };
    let mut fit = fit.clone();
    if matches!(fit, FitMode::Once { filler: Some(_) }) {
        let none: Vec<String> = texts.iter().map(|_| String::new()).collect();
        let empty = shaped(&none, fs);
        if !holds(&empty, &fit, fs) {
            #[cfg(test)]
            OPEN_FILLER_LEFT_OUT.with(|n| n.set(n.get() + 1));
            fit = FitMode::Once { filler: None };
            if holds(run, &fit, fs) {
                return (fit, None);
            }
        }
    }
    let cut = framed(&texts, &styles, scale, fs, &|run, fs| holds(run, &fit, fs));
    #[cfg(test)]
    OPEN_CUT.with(|n| n.set(n.get() + 1));
    let run = shaped(&cut, fs);
    (fit, Some((cut, run)))
}

#[cfg(test)]
thread_local! {
    /// Test counters (#387): the placements along an open path a harness
    /// cut on this thread, their one predicted reshape leaving no cap
    /// within the timeout for their whole text, and the `Once` fillers it
    /// left off, their shaping leaving none even for no text
    /// ([`open_in_time`]).
    pub(crate) static OPEN_CUT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(crate) static OPEN_FILLER_LEFT_OUT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The last placement along an open path [`check_open`] laid on this
    /// thread: the run it laid, as cut where it was ([`open_in_time`]),
    /// the placement, and its trace (#387).
    pub(crate) static LAST_CHECKED_OPEN: std::cell::RefCell<Option<(ShapedRun, PlacedRun, Trace)>> =
        const { std::cell::RefCell::new(None) };
}

/// `run` laid as whole glyphs along `path` and on along a line past its
/// end (#296), a box at each end of the chain to keep its gap from, the
/// start's half a line height back from the path's start: the
/// placement's properties ([`check_placement`]). It draws no choice of
/// its own, so a committed seed draws what it drew before. It is laid at
/// the cap that holds it to the timeout with `bounded` ([`pitched_cap`]),
/// and counted in `work` ([`InputWork::pitched`], #313); at none where no
/// cap holds it.
fn check_pitched(
    run: &ShapedRun,
    path: &[Curve],
    spacing: f32,
    bounded: bool,
    work: &mut InputWork,
) -> Result<(), String> {
    let (Some(first), Some(last)) = (path.first(), path.last()) else {
        return Ok(());
    };
    let (start, end) = (first.point(0.0), last.point(1.0));
    let mut chain = path.to_vec();
    chain.push(Curve::Line(end, end + Vec2::new(50.0, 25.0)));
    let side = Vec2::splat(run.line_height.max(1.0));
    let boxes = [
        [Rect::new(start - side * 1.5, side)],
        [Rect::new(end + Vec2::new(50.0, 25.0), side)],
    ];
    let ends = [
        PathEnd {
            inks: &boxes[0],
            stop: Some(-0.5 * run.line_height),
            hold: 0.0,
            joined: false,
        },
        PathEnd {
            inks: &boxes[1],
            stop: Some(-spacing),
            hold: run.line_height,
            joined: false,
        },
    ];
    let tables = open_tables(&chain);
    let Some(cap) = pitched_cap(tables, bounded) else {
        return Ok(());
    };
    let mut trace = Trace::default();
    let placed = place_pitched_capped(run, &chain, spacing, ends, cap, Some(&mut trace));
    work.pitched(cap, tables, &placed, &trace, "as whole glyphs")?;
    held_to_the_limit(
        limit_of(chain_length(&chain)),
        &placed,
        &trace,
        has_a_glyph_to_lay(run, Laid::Pitched),
        "as whole glyphs",
    )?;
    check_placement(run, &placed, false, "as whole glyphs")
}

/// The layouts a frame drawn in layout `drawn` is laid in: `drawn`, and
/// replaying a finding (not `bounded`) [`RingLayout::whole`] before it,
/// the layout every input was laid in before ruling R44.4 — so that a
/// committed finding replays in the frame it was found in, whenever it
/// was found (review 5739829769).
pub(crate) fn laid_layouts(drawn: RingLayout, bounded: bool) -> Vec<RingLayout> {
    if bounded || drawn == RingLayout::whole() {
        vec![drawn]
    } else {
        vec![RingLayout::whole(), drawn]
    }
}

/// [`check_raw`]'s frames round its rectangle for `text` in `style`,
/// laid with `layout` in `fits` and a `Repeat` — their text held to what
/// they lay inside the timeout with `bounded` (rulings R45.1, R46.3), or,
/// replaying a finding, to what a frame laid when it was found — and
/// counted in `work`, the input's, which its caller holds to the timeout.
#[allow(clippy::too_many_arguments)] // Its frames' inputs, and the work they are counted in.
fn frames_round_a_rectangle(
    text: &str,
    style: &ResolvedText,
    layout: &RingLayout,
    fits: &[FitMode],
    bounded: bool,
    work: &mut InputWork,
    fs: &mut FontSystemLease,
) -> Result<(), String> {
    let rect = Rect::new(Vec2::ZERO, Vec2::new(120.0, 40.0));
    let path = outline(
        rect,
        Shape::Rectangle {
            radius: Percent::new(50),
        },
    );
    let start = StartPoint {
        edge: Edge::Top,
        at: 0.0,
    };
    // Held to the timeout, the frames drawn, a `Repeat` ring among them
    // (#310), each `Once` filler left off where it leaves no frame within
    // the timeout (#387) — which none does round this rounded rectangle,
    // whose halves can be measured; replaying a finding, a ring and every
    // frame, as found.
    let laid: Vec<FitMode> = if bounded {
        fits.iter()
            .map(|fit| filler_in_time(fit, &path, style, 1.0, fits.len(), fs))
            .collect()
    } else {
        std::iter::once(FitMode::Repeat)
            .chain(fits.iter().cloned())
            .collect()
    };
    // The tables its frames' setups build, the most of any it lays
    // (ruling B16.3a): none, round a rounded rectangle, so they are not
    // held to them here — that is the structured target's, whose
    // outlines are ellipses too.
    let tables = |run: &ShapedRun| {
        laid.iter()
            .map(|fit| setup_table_samples(run, &path, fit, style))
            .max()
            .unwrap_or(0)
    };
    // The most any of its frames charges for a `Once` filler before it
    // first reads its budget (#387).
    let filled = |run: &ShapedRun, fs: &mut FontSystemLease| {
        laid.iter()
            .map(|fit| halves::filler_steps(run, &path, fit, style, fs))
            .max()
            .unwrap_or(0)
    };
    // Its sides, then its text, held to what its frames lay inside the
    // timeout (rulings R45.1, R50.3).
    let (layout, ornament) = if bounded {
        sides_in_time(layout, style, 1.0, fits.len(), &tables, &filled, fs)
    } else {
        (layout.clone(), ornament_run(layout, style, 1.0, fs))
    };
    let layout = &layout;
    let fits_in_time = |run: &ShapedRun, fs: &mut FontSystemLease| {
        fits_in_time(run, ornament.as_ref(), fits.len(), tables(run), filled(run, fs))
    };
    let as_found = |run: &ShapedRun, _: &mut FontSystemLease| run.glyphs.len() <= FOUND_FRAME_GLYPHS;
    let framed = framed(
        &[text.to_string()],
        std::slice::from_ref(style),
        1.0,
        fs,
        if bounded { &fits_in_time } else { &as_found },
    );
    let frame_spans = [FlowSpan {
        text: &framed[0],
        style,
        link: None,
    }];
    let frame_run = shape_run(&frame_spans, 1.0, fs);
    for fit in &laid {
        let tables = setup_table_samples(&frame_run, &path, fit, style);
        // A directional ring's reshape and inking, predicted, or its
        // directional texts left out where they leave no cap (#387).
        let (spans_alone, setup) = directional_setup(&frame_run, fit, layout, style, tables, bounded, fs);
        let layout = spans_alone.as_ref().unwrap_or(layout);
        // A ring's cap (rulings B17.2a, B17.2b): what fits the timeout, or
        // replaying a finding, a copy at least.
        let cap = ring_cap(frame_run.glyphs.len(), bounded, tables, setup);
        let mut trace = Trace::default();
        let placed = place_on_closed_capped(
            &frame_run,
            &path,
            start,
            Direction::Clockwise,
            fit,
            layout,
            true,
            style,
            fs,
            cap,
            Some(&mut trace),
        );
        if matches!(fit, FitMode::Repeat) {
            work.ring(
                &frame_run,
                cap,
                tables,
                setup,
                &placed.1,
                &trace,
                "around a rectangle",
            )?;
        } else {
            let sized = matches!(fit, FitMode::Fit { .. });
            // Its `Once` filler's shaping where it keeps R27's placement,
            // predicted (#387).
            let filled = halves::filler_steps(&frame_run, &path, fit, style, fs);
            work.frame(
                &frame_run,
                ornament.as_ref(),
                sized,
                tables,
                filled,
                &trace,
                "around a rectangle",
            )?;
        }
        // A line cut so that no two inks touch, and reported so, is owed
        // no longer (ruling R38.1); a frame its sides leave unheld is
        // reported (ruling R35.2).
        let whole = owes_whole(&frame_run, fit, frame_room(&path))
            && coordinates_hold_apart(outline_reach(&path), &frame_run, fit)
            && trace.cut_apart.is_empty();
        apart(&trace, "around a rectangle")?;
        if !matches!(fit, FitMode::Repeat) {
            frame_reports_its_cut(&frame_run, &placed, &trace, "around a rectangle", fs)?;
        }
        check_frame_placed(
            &frame_spans,
            &frame_run,
            placed,
            (whole, &trace),
            "around a rectangle",
            fs,
        )?;
    }
    Ok(())
}

/// Every property of the flow `bytes` choose: the flow_structured
/// target's whole body.
pub fn check_flow_structured(bytes: &[u8]) -> Result<(), String> {
    check_flow_generated(&mut Choices::new(bytes))
}

/// [`check_flow_structured`] with a frame's text held to what a frame
/// laid when the committed flow findings were found
/// ([`FOUND_FRAME_GLYPHS`]) rather than to what it lays inside the fuzz
/// timeout (rulings R45.1, R46.3): what a committed structured finding
/// replays through, so that it still exercises the frame it was found
/// in. It is not held to the per-input work bound, which is the fuzz
/// timeout's, and a test has none.
pub fn check_flow_structured_as_found(bytes: &[u8]) -> Result<(), String> {
    check_generated(&mut Choices::new(bytes), false, &faces())
}

/// [`check_flow_structured`] for choices from any source.
pub fn check_flow_generated(choices: &mut Choices<'_>) -> Result<(), String> {
    check_generated(choices, true, &faces())?;
    check_pair_model(choices)
}

/// The frame's closed-form layer held to its oracles (#309, ruling
/// B16.1b): the tangent line's root to the iterative rule's bisection of
/// it ([`check_line_root`]); and a letter after two inks on an outline the
/// choices draw — a sharp or rounded rectangle, an ellipse, at normal
/// scale, the band curve on it, in it or off it — at a gap they draw,
/// nothing one time in eight, to the path's own gap function (the seam's
/// `PairSeam::curve`: the letter set on the path at a center, its gap to
/// the ink read back) and to bounds about what is owed taken from this
/// property's own scale (review 5810838863). Where the ink before it lies
/// on one form the model reads, a side, an arc or a sharp corner's sweep,
/// the model's root sets the letter at what is owed (ruling B16.2c), read
/// back from the path, to within the float error of positions some
/// thousands of points out; where nothing is owed, touching to that error
/// or a few of it past. And it is the first root: set past the ink, with
/// no sample of the band curve before it already past that window.
///
/// The letter is not held to the iterative rule's answer (review
/// 5811563882): the center `pair` sets it at from its straight path's warm
/// start, the first probe inside its window. That answer cannot be the
/// oracle:
/// - Its window, from `NEARER` short of what is owed to `INK_TOLERANCE`
///   past, holds a stretch of centers, not one. Where the gap rises slowly
///   with the center, two right answers lie further apart than the
///   window: on a 40 × 40 rounded rectangle's side at seed 19466 the gap
///   rises 0.19 a unit of center, and the model, at 60.17368 (gap
///   7.9679947, owed 7.968), and the rule, at 60.178894 (gap 7.968998),
///   are 5.2e-3 apart.
/// - It need not take the first root. Round a 40 × 40 circle at seed
///   90637 the model sets the letter at 28.46 (gap 2.2079992, owed
///   2.208), the first crossing, and the rule at 36.72 (gap 2.2077866),
///   the third: between them the gap falls to 1.9965, 0.21 below what is
///   owed, where a letter would stand nearer its ink than it is owed.
///   Held to the rule there, the model would be held to the wrong root.
///
/// The rule's answer is read only to count the holds on a side, where its
/// gap lies in its own window too: the precondition of the sweep over this
/// (`test_the_pair_model_sets_the_first_root_at_what_is_owed`).
///
/// The first root is held at the curve's samples, 63 evenly between the
/// last ink and the further of the two centers: a crossing before the
/// model's narrower than their spacing, a 64th of that span — some 0.3 pt
/// on a 20 pt span — can lie between two samples unseen.
pub fn check_pair_model(choices: &mut Choices<'_>) -> Result<(), String> {
    check_line_root(choices)?;
    pair_model_held(choices)?;
    check_slow_line_root(choices)
}

/// The tangent line's root in closed form and the iterative rule's
/// bisection of it, each held to what it owes and to the line's root in
/// `f64` (#309, ruling B16.1b; `line_root`, `along`; #384): two inks some
/// way apart, their half sizes summing to a reach the choices draw, one
/// stepped along a way they draw until the two are owed apart — on where
/// they are nearer, back where they are further. The gap along a line is
/// convex in the step, so each way has one root.
///
/// What a step owes is its gap: what the pairwise rule keeps a letter
/// within (`NEARER` short of what is owed, `INK_TOLERANCE` past). Where the
/// gap barely moves with the step, its `f32` inputs cannot place the step,
/// and a position checked there is either loose or wrong (#384's CI
/// findings: the gap moves 8·10⁻⁴ and 5.6·10⁻⁴ a unit of step, and one
/// rounding of the inputs moves the step 6·10⁻⁴ and 7.6·10⁻⁴). So:
///
/// - The closed form's gap at its step, in `f64`, is within its own
///   rounding of what is owed (`closed_form_rounding`), and the step lies
///   among those whose gap is (`root_window`). Read from the line and the
///   root in `f64` alone: nothing read at the step under test widens it.
/// - Where the line places its step — the gap's rate at the root, in
///   `f64`, is at least its reading's rounding over `CLOSED_FORM_REACH` of
///   the scale — the closed form is also held to the root
///   (`line_root_in_f64`), to `CLOSED_FORM_REACH` of the scale.
/// - The bisection lies among the steps it may stop at, its reading of the
///   gap off by `along`'s rounding (`root_window`, `reading_rounding`), and
///   its last bracket.
/// - Where the oracle finds no root and the closed form does, the boxes
///   are owed apart at the closed form's step.
pub fn check_line_root(choices: &mut Choices<'_>) -> Result<(), String> {
    let (delta, dir, reach, owed) = line_drawn(choices);
    line_root_held(delta, dir, reach, owed, true)
}

/// [`check_line_root`] on a line along which both axes move slowly (#384
/// review, thread 4654375406): one `line_drawn` draws, its way slowed by
/// a power of ten from `10⁻¹` to `10⁻⁹` the choices draw, so that its
/// root lies up to some 10¹⁰ steps on, where a step of one, or of a
/// spacing of the step, moves an axis by less than a spacing of its own
/// center: where `line_root` once read which axes are apart from a point
/// stood a unit past its last stop, and read an axis just past its edge
/// as within reach. Each bound `check_line_root` holds the closed form to
/// reads the step through its movement along the axes, `dir` times the
/// step, and so reads the slowed line as the line it was drawn from. It
/// draws after [`check_pair_model`]'s other two, so that what they draw is
/// as it was.
///
/// The bisection (`along`) is held here by what it places
/// (`bisection_placed`), not by the width `check_line_root` allows its
/// last bracket: that width is in steps, what is owed and the reach among
/// them, not in movement, so on a slowed line it is that much narrower,
/// and holding the bisection by it there would hold it to more than its
/// arithmetic can tell. Where the way is slowed much past `10⁻⁷` the
/// bisection finds no bracket (`NaN`: its first is a step of what is owed
/// and the reach, doubled 24 times at most), and nothing is held of it.
pub fn check_slow_line_root(choices: &mut Choices<'_>) -> Result<(), String> {
    let (delta, dir, reach, owed) = line_drawn(choices);
    let slow = 10.0_f32.powi(-1 - choices.below(9) as i32);
    line_root_held(delta, dir * slow, reach, owed, false)
}

/// What [`check_line_root`] holds of one line: the closed form, and the
/// bisection — by the width of its last bracket where `by_width`, as on
/// `line_drawn`'s own lines, else by what it places ([`bisection_placed`]).
fn line_root_held(delta: Vec2, dir: Vec2, reach: Vec2, owed: f32, by_width: bool) -> Result<(), String> {
    use crate::flow::place::halves::line_root_seam;
    let (closed, bisected) = line_root_seam(delta, dir, reach, owed);
    let what = format!("inks {delta} apart, reach {reach}, stepped along {dir}, owed {owed}");
    let gap = |d: f32| ((delta + dir * d).abs() - reach).max(Vec2::ZERO).length();
    let truth = line_root_in_f64(delta, dir, reach, owed);
    match (closed.is_finite(), truth.is_finite()) {
        (false, true) => {
            return Err(format!(
                "{what}: the closed form finds none, the line's root is {truth}"
            ))
        }
        (true, false) if owed > 0.0 && (gap(closed) - owed).abs() > 1e-4 * (owed + 1.0) => {
            return Err(format!(
                "{what}: the closed form steps {closed}, where the gap is {}",
                gap(closed)
            ))
        }
        (true, true) => {}
        _ => return Ok(()),
    }
    let owed64 = f64::from(owed);
    let reading = reading_rounding(delta, dir, reach, truth);
    // The closed form: its gap, the steps whose gap that is, and, where the
    // line places the step, the step.
    if closed.is_finite() {
        let rounding = closed_form_rounding(delta, dir, reach, owed, truth);
        let at = f64::from(closed);
        let off = gap_in_f64(delta, dir, reach, at) - owed64;
        if off.is_nan() || off.abs() > rounding {
            return Err(format!(
                "{what}: the closed form steps {closed}, its gap {off:e} from what is owed, past its rounding \
                 {rounding:e}; the line's root is {truth}"
            ));
        }
        let (lo, hi) = root_window(delta, dir, reach, owed, truth, rounding);
        if at < lo || at > hi {
            return Err(format!(
                "{what}: the closed form steps {closed}, outside {lo}..{hi}, the steps whose gap is within its \
                 rounding {rounding:e} of what is owed; the line's root is {truth}"
            ));
        }
        if let Some(reach_of) = placed_within(delta, dir, reach, owed, truth) {
            if (at - truth).abs() > reach_of {
                return Err(format!(
                    "{what}: the closed form steps {closed}, the line's root is {truth}"
                ));
            }
        }
    }
    if !bisected.is_finite() {
        return Ok(());
    }
    if !by_width {
        return bisection_placed(delta, dir, reach, owed, truth, bisected);
    }
    // The bisection's last bracket, and the floats of the step.
    let width = (f64::from(bisected.abs()) + owed64 + f64::from(reach.max_element()))
        .max(f64::from(INK_TOLERANCE))
        * 1e-5;
    if (f64::from(bisected) - truth).abs() <= width {
        return Ok(());
    }
    let (lo, hi) = root_window(delta, dir, reach, owed, truth, reading);
    if f64::from(bisected) < lo - width || f64::from(bisected) > hi + width {
        return Err(format!(
            "{what}: the bisection steps {bisected}, outside {lo}..{hi}, the steps it may stop at, the line's root {truth}"
        ));
    }
    Ok(())
}

/// The bisection's step `bisected` (`along`) on [`check_line_root`]'s line,
/// its root `truth` in `f64`, held by what it places, as the closed form
/// is (#384, review 6007364071): read in units of the line's movement, not
/// of its step, so that how slowly the way moves does not matter.
///
/// What it is held within is its own rounding: `closed_form_rounding`, the
/// rounding of a step's arithmetic, and the movement over the width of the
/// last bracket the bisection stops at (`along_resolution_seam`, read from
/// its code: `2^−24` of what is owed and the reach, or of the step if that
/// is more), `|dir|` times that width, since a box moved by `v` moves its
/// gap by no more than `|v|` — and four roundings of `f64` in reading that
/// gap back, since the step may lie a whole width from where the reading
/// changes, as on that finding. The closed form's rounding is relative to
/// the line's own measures, and where they are all none it is all but
/// none; the bisection's last bracket is not (#384's CI finding on
/// 4f9b8092: two inks at one point, reach none, owed nothing, the
/// bisection a bracket's width of `2^−24 · 10⁻³` on, its gap 2.6·10⁻¹²,
/// the closed form's rounding 1.2·10⁻⁷⁰). It reads the step under test to
/// size that width, which a step moved by `δ` widens by `2^−24 δ` of
/// movement: no plant is absorbed by it.
///
/// - Its gap, in `f64`, is within that rounding of what is owed.
/// - Its step lies among those whose gap is (`root_window`), on the side of
///   the start the root lies, or on either where the start's gap is itself
///   within the bisection's own reading of it (`reading_rounding` at the
///   start, review 6008742068) of what is owed: the start then reads as
///   what is owed, the step that way is a rounding from it, and which side of it
///   the bisection's `f32` reading of the start sends it is not a thing the
///   line's inputs decide. On seed 62017 of `check_slow_line_root`'s sweep
///   the start's gap is 4.8·10⁻⁷ short of 8.604, `f32` reads it further,
///   and the bisection steps back 6.3·10⁻³ where the root in `f64` is as far
///   on, its gap 9.5·10⁻⁷ short of what is owed against a rounding of
///   3.1·10⁻⁵
///   (`test_flow_halves_a_bisection_steps_either_way_from_a_start_read_as_owed`).
/// - Where the line places its step (`placed_within`), it is within that
///   reach of the root and the last bracket's width.
pub(crate) fn bisection_placed(
    delta: Vec2,
    dir: Vec2,
    reach: Vec2,
    owed: f32,
    truth: f64,
    bisected: f32,
) -> Result<(), String> {
    let what = format!("inks {delta} apart, reach {reach}, stepped along {dir}, owed {owed}");
    let owed64 = f64::from(owed);
    let width = crate::flow::place::halves::along_resolution_seam(reach, owed, bisected);
    let speed = f64::from(dir.x).hypot(f64::from(dir.y));
    let rounding =
        closed_form_rounding(delta, dir, reach, owed, truth) + speed * width * (1.0 + 4.0 * f64::EPSILON);
    let at = f64::from(bisected);
    let off = gap_in_f64(delta, dir, reach, at) - owed64;
    if off.is_nan() || off.abs() > rounding {
        return Err(format!(
            "{what}: the bisection steps {bisected}, its gap {off:e} from what is owed, past its rounding \
             {rounding:e}; the line's root is {truth}"
        ));
    }
    let (lo, hi) = root_window(delta, dir, reach, owed, truth, rounding);
    let start = gap_in_f64(delta, dir, reach, 0.0) - owed64;
    let other = (start.abs() <= reading_rounding(delta, dir, reach, 0.0)).then(|| {
        let back = if truth < 0.0 { 1.0 } else { -1.0 };
        let end = back * read_as_owed_from_start(delta, dir, reach, owed64, back, rounding);
        (end.min(0.0), end.max(0.0))
    });
    let within = |(lo, hi): (f64, f64)| (lo..=hi).contains(&at);
    if !within((lo, hi)) && !other.is_some_and(within) {
        return Err(format!(
            "{what}: the bisection steps {bisected}, outside {lo}..{hi}, the steps whose gap is within its \
             rounding {rounding:e} of what is owed; the line's root is {truth}"
        ));
    }
    if let Some(reach_of) = placed_within(delta, dir, reach, owed, truth) {
        if (at - truth).abs() > reach_of + width {
            return Err(format!(
                "{what}: the bisection steps {bisected}, the line's root is {truth}"
            ));
        }
    }
    Ok(())
}

/// How far from the start of [`check_line_root`]'s line, its start's gap
/// within `epsilon` of what is owed, a step along `sign` keeps its gap
/// within `epsilon` of it: the first step past which it is not, found in
/// `f64` by a scan of 20,000 steps and a bisection of the one that leaves,
/// as [`root_window`] finds its ends. Where its step's side is not the
/// root's, the steps [`bisection_placed`] may stop at.
fn read_as_owed_from_start(delta: Vec2, dir: Vec2, reach: Vec2, owed: f64, sign: f64, epsilon: f64) -> f64 {
    let (dx, dy, wx, wy) = (delta.x as f64, delta.y as f64, dir.x as f64, dir.y as f64);
    let (rx, ry) = (reach.x as f64, reach.y as f64);
    let off = |t: f64| (gap_in_f64(delta, dir, reach, sign * t) - owed).abs() > epsilon;
    let span = 4.0 * (dx.abs() + dy.abs() + rx + ry + owed + 1.0) / wx.hypot(wy);
    let mut before = 0.0;
    for i in 1..=20_000 {
        let t = span * i as f64 / 20_000.0;
        if off(t) {
            let (mut inside, mut outside) = (before, t);
            for _ in 0..200 {
                let middle = 0.5 * (inside + outside);
                if off(middle) {
                    outside = middle;
                } else {
                    inside = middle;
                }
            }
            return outside;
        }
        before = t;
    }
    span
}

/// How far from the line's root in `f64` the tangent line's closed form
/// (`line_root`) may be, of the scale it is read at — its step, what is
/// owed and the reach — where the line places its step: five millionths.
/// A measure, not a derivation: the most its `f32` arithmetic was found
/// off over the 8,000 seeded lines and the findings of
/// `test_flow_halves_the_tangent_line_root_holds_where_little_is_owed_of_a_wide_gap`,
/// with room. It holds only where the gap's rate at the root places the
/// step to it (`check_line_root`): where the gap barely moves with the
/// step, the closed form's step lies as far off as its rounding over that
/// rate, 7.6·10⁻⁴ on #384's second CI finding.
pub(crate) const CLOSED_FORM_REACH: f64 = 5e-6;

/// The line [`check_line_root`] draws from `choices`: two inks' centers
/// `delta` apart, a way `dir` to step one along, their half sizes summing
/// to `reach`, and what is owed between their boxes.
pub(crate) fn line_drawn(choices: &mut Choices<'_>) -> (Vec2, Vec2, Vec2, f32) {
    let unit = |choices: &mut Choices<'_>| choices.below(1001) as f32 / 1000.0;
    let delta = Vec2::new(unit(choices) - 0.5, unit(choices) - 0.5) * 40.0;
    let angle = unit(choices) * std::f32::consts::TAU;
    let dir = Vec2::new(angle.cos(), angle.sin()) * (0.25 + 2.0 * unit(choices));
    let reach = Vec2::new(unit(choices), unit(choices)) * 12.0;
    let owed = if choices.below(8) == 0 {
        0.0
    } else {
        unit(choices) * 12.0
    };
    (delta, dir, reach, owed)
}

/// Where a line places the tangent line's step, the reach the closed form
/// (`line_root`) is held to about the line's root `truth` in `f64`:
/// `CLOSED_FORM_REACH` of the scale it is read at — its step, what is owed
/// and the reach. `None` where the line does not place its step: where the
/// gap's rate at the root is under one reading's rounding of the gap
/// (`reading_rounding`) over that reach, so that a step that far off
/// moves the gap by less than a rounding (#384's CI findings). Read from
/// the line and its root alone. [`check_line_root`] and the `f64` sweep of
/// `test_flow_halves_the_tangent_line_root_holds_where_little_is_owed_of_a_wide_gap`
/// both hold the closed form's step by it.
pub(crate) fn placed_within(delta: Vec2, dir: Vec2, reach: Vec2, owed: f32, truth: f64) -> Option<f64> {
    let scale = truth.abs() + f64::from(owed) + f64::from(reach.max_element());
    let within = CLOSED_FORM_REACH * scale;
    (gap_rate_in_f64(delta, dir, reach, truth) * within >= reading_rounding(delta, dir, reach, truth))
        .then_some(within)
}

/// The gap along [`check_line_root`]'s line at step `d`, in `f64`.
pub(crate) fn gap_in_f64(delta: Vec2, dir: Vec2, reach: Vec2, d: f64) -> f64 {
    let x = ((f64::from(delta.x) + f64::from(dir.x) * d).abs() - f64::from(reach.x)).max(0.0);
    let y = ((f64::from(delta.y) + f64::from(dir.y) * d).abs() - f64::from(reach.y)).max(0.0);
    x.hypot(y)
}

/// How fast the gap along [`check_line_root`]'s line moves with the step
/// at `d`, in `f64`: none where no axis is apart.
pub(crate) fn gap_rate_in_f64(delta: Vec2, dir: Vec2, reach: Vec2, d: f64) -> f64 {
    let mut moved = 0.0;
    for (at, w, r) in [(delta.x, dir.x, reach.x), (delta.y, dir.y, reach.y)] {
        let center = f64::from(at) + f64::from(w) * d;
        let past = center.abs() - f64::from(r);
        if past > 0.0 {
            moved += past * center.signum() * f64::from(w);
        }
    }
    let gap = gap_in_f64(delta, dir, reach, d);
    if gap > 0.0 {
        (moved / gap).abs()
    } else {
        0.0
    }
}

/// The most `along`'s `f32` reading of the gap along [`check_line_root`]'s
/// line is off at step `d` (#384). `along` steps on the sign of `gap(d) −
/// owed`. Each axis's step `dir·d`, its center `delta + dir·d` and its
/// distance past `reach` are rounded once each, half a spacing of `f32` at
/// each, and each moves the gap by no more than itself; the length of the
/// two axes' gaps, squared, summed and rooted, is within two spacings at
/// the gap; near the root `− owed` is exact (Sterbenz).
pub(crate) fn reading_rounding(delta: Vec2, dir: Vec2, reach: Vec2, d: f64) -> f64 {
    let mut rounding = 0.0;
    for (at, w, r) in [(delta.x, dir.x, reach.x), (delta.y, dir.y, reach.y)] {
        let step = f64::from(w) * d;
        let center = f64::from(at) + step;
        rounding += 0.5
            * (f32_spacing(step.abs() as f32)
                + f32_spacing(center.abs() as f32)
                + f32_spacing((center.abs() - f64::from(r)).abs() as f32));
    }
    rounding + 2.0 * f32_spacing(gap_in_f64(delta, dir, reach, d) as f32)
}

/// The roundings the closed form's arithmetic takes on its way to a root:
/// each axis's gap at its stretch's start and the stretch's start itself
/// (three each), the quadratic's coefficients (two each), the identity's
/// cross term (three) and its square, the discriminant (three), its root
/// and the step's division and sum — sixteen, counted with room.
const CLOSED_FORM_ROUNDINGS: f64 = 16.0;

/// The most the closed form's step (`line_root`) may miss what is owed by,
/// in its gap, for [`check_line_root`]'s line, its root `truth` in `f64`
/// (#384's CI findings). Read from the line and that root alone: the
/// tighter of two bounds.
///
/// The quadratic bound. The closed form solves the gap's square along a
/// stretch of the line, `a τ² + 2 b τ + c` less what is owed squared, by
/// Lagrange's identity: every quantity it forms — the axes' gaps and
/// rates at the stretch's start, the coefficients, the cross term and the
/// discriminant — is a sum or product of terms no larger than `M`, the
/// square of the farthest either axis reaches over the step (its offset,
/// its step and its reach), summed over the axes, and what is owed
/// squared. Each of its [`CLOSED_FORM_ROUNDINGS`] roundings moves a term by
/// half a unit of `f32`'s last place, so its step is the root of a gap's
/// square within `γ M` of the line's, `γ` those roundings at `2⁻²⁴`. Its
/// gap there is within `γ M / (gap + owed)` of what is owed: at most `γ M
/// / owed`, and at most `√(γ M)` where little or nothing is owed — loose
/// there, up to 7·10⁻² over a census of 100,000 of the property's lines
/// (review 6005928757).
///
/// The linear bound, per axis, `γ` times the sum of the farthest each axis
/// reaches over the step, `X`, and what is owed, taken only where its
/// premise holds on the line ([`linear_holds`]). To first order in the
/// roundings:
/// - The step is a stretch's start, a stop `(edge − delta)/dir` rounded,
///   and a root on the stretch. The stop's roundings, a few units of the
///   last place of `X` over the axis's rate, move the gap by `γ X`; where
///   nothing is owed, the step is the stop, and that is the whole of it.
/// - Where the boxes start further apart than owed, the root is `c / (−b +
///   s)`, `b < 0`, `s = √(a owed² − cross²)`. At the root the gap moves `s /
///   owed` a unit of step (the gap's square moves `2 s`), at most `|dir|`.
/// - The discriminant's roundings, relative to `a owed²` and to `cross² ≤ a
///   owed²`, move `s` by `γ a owed² / s`, the root by that over `a`, and the
///   gap by `γ owed`: the identity leaves no difference of near equals to
///   be divided by the gap's rate.
/// - `b`'s roundings move the root by `root · γ |b| / (−b + s)`, the gap by
///   no more than `γ |dir| root`, within `γ X`.
/// - The constant's roundings, relative to the axes' gaps at the stretch's
///   start squared and what is owed squared, move the root by `γ (Σ from² +
///   owed²) / (−b + s)` and the gap by at most `|dir|` times that over
///   `|b|`: within `γ` times the bound's sum exactly where `|dir| (Σ from² +
///   owed²) ≤ |b| (ΣX + owed)`. That is the premise, checked on the line.
/// - Where the boxes start nearer than owed, the root is the larger of the
///   quadratic's, from `b² − a c`, a sum: every axis's gap there, and its
///   move over the root, is at most what is owed, so each rounding moves
///   the gap by `γ owed` or `γ X` ([`linear_holds`] gives the terms).
///
/// Where the boxes start further apart than owed and the premise fails,
/// the quadratic bound is the honest one: an axis is far apart there while
/// the gap closes slowly against it (`|b|` small beside `Σ from²`), so the
/// root `c / (−b + s)` is all but `c / s`, and the constant's rounding moves
/// the gap by `δc / owed` — the formula's own sensitivity, the quadratic
/// bound's form.
///
/// Over a census of 100,000 of the property's seeds (49,070 lines with a
/// root): 34,753 start nearer than owed or owe nothing, linear, the largest
/// bound 1.3·10⁻⁴; 13,689 start further with the premise holding, linear,
/// 9.6·10⁻⁵; 628 start further with it failing, quadratic, 7.6·10⁻⁴. The
/// largest bound of all is 7.6·10⁻⁴, against 7.0·10⁻² with the quadratic
/// alone on every line; no closed form misses by more than 0.09 of its
/// bound.
///
/// Both are bounds far past the miss: on the second CI finding the closed
/// form's gap is 3.9·10⁻⁷ short of 6, and this is 6·10⁻⁵. Where the line
/// places its step, `CLOSED_FORM_REACH` holds the closed form tighter.
///
/// And the step's own rounding, an absolute floor under both (#384's CI
/// finding on 4f9b8092). The closed form returns an `f32`, its step
/// rounded to within half a spacing of `f32`, which is `2⁻²⁴` of the step
/// where it is a normal `f32` and `2⁻¹⁵⁰` absolutely where it is
/// subnormal. The relative part is among the roundings counted above,
/// `|dir| · |step| ≤ ΣX`; the absolute part is not, and where every one of
/// the line's measures is none both bounds fall to all but none with them
/// — 1.2·10⁻⁷⁰ at two inks at one point, reach none and owed nothing —
/// while a subnormal step's rounding does not. So the floor owed is the
/// movement over that: `|dir| · 2⁻¹⁴⁹`, twice it for room. On
/// `check_line_root`'s lines it is never reached: every measure there is
/// none or at least a hundredth, and where all are none the closed form's
/// step is the start's stop, exactly none, its gap exactly none. It
/// changes no bound above the subnormal range.
pub(crate) fn closed_form_rounding(delta: Vec2, dir: Vec2, reach: Vec2, owed: f32, truth: f64) -> f64 {
    let owed = f64::from(owed);
    let far = |at: f32, w: f32, r: f32| f64::from(at).abs() + (f64::from(w) * truth).abs() + f64::from(r);
    let m = far(delta.x, dir.x, reach.x).powi(2) + far(delta.y, dir.y, reach.y).powi(2) + owed * owed;
    let gamma = CLOSED_FORM_ROUNDINGS * 0.5 * f64::from(f32::EPSILON);
    let gm = gamma * m;
    let quadratic = if owed > 0.0 {
        (gm / owed).min(gm.sqrt())
    } else {
        gm.sqrt()
    };
    let reach_sum = far(delta.x, dir.x, reach.x) + far(delta.y, dir.y, reach.y) + owed;
    let step = f64::from(dir.x).hypot(f64::from(dir.y)) * f64::from(f32::from_bits(1));
    step + if linear_holds(delta, dir, reach, owed, truth, reach_sum) {
        quadratic.min(gamma * reach_sum)
    } else {
        quadratic
    }
}

/// Whether the linear bound of [`closed_form_rounding`] holds on its line,
/// its root `truth` in `f64`, the axes' farthest reaches and what is owed
/// summing to `reach_sum`: read from the line and that root alone.
///
/// - Where nothing is owed, the closed form's step is a stop, its gap a
///   rounding of the stop's arithmetic: it holds.
/// - Where the boxes start further apart than owed, the closed form's root
///   on the stretch holding the line's root is `c / (−b + s)`, `b < 0`, and
///   it holds where the constant's roundings, moving the gap by `s / owed ·
///   γ (Σ from² + owed²) / (−b + s)`, at most `|dir| γ (Σ from² + owed²) /
///   |b|` (`s ≤ |dir| owed`), come to no more than `γ` times `reach_sum`:
///   `|dir| (Σ from² + owed²) ≤ |b| · reach_sum`, `from` the axes' gaps at
///   the stretch's start and `b` the sum of each times its rate. Checked
///   here, at that stretch, from the line in `f64`: the premise is read on
///   the `f64` stretch, its start the last stop before the line's root and
///   its axes apart read in `f64`, not on the one the closed form's `f32`
///   stops bound, which differs from it only where a stop lies within a
///   rounding of the root or of another stop (review 6007364071).
/// - Where they start nearer than owed, or exactly owed apart, it holds,
///   with no further condition. The closed form solves the stretch holding
///   the root only where its constant `c = Σ from² − owed²` is below none
///   (else its step is the stretch's start, a stop): so each axis's gap at
///   the start is under `owed`, and at the root, where the gap is `owed`,
///   each axis's gap moved by `|rate τ| ≤ owed` over the root `τ`, so
///   `a τ² ≤ 2 owed²`. The root is the larger of `a τ² + 2 b τ + c`'s, where
///   the quadratic moves `2 s`, `s = √(b² − a c)`, and the gap `s / owed ≤
///   √a` a unit of step. A rounding of the coefficients moves the root by
///   `(δa τ² + 2 δb τ + δc) / 2 s` and the gap by that over `owed`: `δc` is
///   a few roundings of `Σ from² + owed² < 2 owed²`, `δa τ²` of `a τ² ≤ 2
///   owed²`, and `2 δb τ` of `2 τ Σ |from rate| < 2 owed Σ |rate τ|`, so the
///   gap moves by `γ owed` and `γ X`. Both forms of the root, `−c / (b +
///   s)` where `b ≥ 0` and `(s − b) / a` where not, and `s` itself sum terms
///   of one sign, so their own roundings are relative: the root moves by
///   `γ τ`, the gap by `γ √a τ ≤ γ √2 owed`.
fn linear_holds(delta: Vec2, dir: Vec2, reach: Vec2, owed: f64, truth: f64, reach_sum: f64) -> bool {
    if owed <= 0.0 {
        return true;
    }
    if gap_in_f64(delta, dir, reach, 0.0) <= owed {
        return true;
    }
    let sign = if truth < 0.0 { -1.0 } else { 1.0 };
    let t = truth.abs();
    let axes = [(delta.x, dir.x, reach.x), (delta.y, dir.y, reach.y)];
    // The stretch's start: the last stop before the root, as the closed
    // form takes its stops, or the start.
    let mut lo = 0.0_f64;
    for (d, w, r) in axes {
        let (d, v, r) = (f64::from(d), sign * f64::from(w), f64::from(r));
        if v != 0.0 {
            for edge in [r, -r, 0.0] {
                let stop = (edge - d) / v;
                if stop > 0.0 && stop < t {
                    lo = lo.max(stop);
                }
            }
        }
    }
    let middle = 0.5 * (lo + t);
    let (mut b, mut squares) = (0.0_f64, 0.0_f64);
    for (d, w, r) in axes {
        let (d, v, r) = (f64::from(d), sign * f64::from(w), f64::from(r));
        let probe = d + v * middle;
        if probe.abs() > r {
            let side = probe.signum();
            let from = side * (d + v * lo) - r;
            b += from * side * v;
            squares += from * from;
        }
    }
    let speed = f64::from(dir.x).hypot(f64::from(dir.y));
    b < 0.0 && speed * (squares + owed * owed) <= -b * reach_sum
}

/// The step along `dir` from two inks' centers `delta` apart, their half
/// sizes summing to `reach`, after which their boxes are `owed` apart —
/// on where they are nearer, back (a negative) where further: the first
/// such step, found in `f64` by a scan of 20,000 steps and a bisection of
/// the one that crosses, from the gap's definition alone. An oracle for
/// the tangent line's root that shares no arithmetic with it. `NaN` where
/// the scan meets no crossing.
pub(crate) fn line_root_in_f64(delta: Vec2, dir: Vec2, reach: Vec2, owed: f32) -> f64 {
    line_root_owed_in_f64(delta, dir, reach, f64::from(owed))
}

/// [`line_root_in_f64`] for what is owed in `f64`.
fn line_root_owed_in_f64(delta: Vec2, dir: Vec2, reach: Vec2, owed: f64) -> f64 {
    let (dx, dy, wx, wy) = (delta.x as f64, delta.y as f64, dir.x as f64, dir.y as f64);
    let (rx, ry) = (reach.x as f64, reach.y as f64);
    let gap = |d: f64| {
        let x = ((dx + wx * d).abs() - rx).max(0.0);
        let y = ((dy + wy * d).abs() - ry).max(0.0);
        x.hypot(y)
    };
    let near = |d: f64| gap(d) < owed || (gap(d) <= owed && owed <= 0.0);
    let on = near(0.0);
    let sign = if on { 1.0 } else { -1.0 };
    // Past every edge a step can cross, four times over.
    let span = 4.0 * (dx.abs() + dy.abs() + rx + ry + owed + 1.0) / wx.hypot(wy);
    let mut before = 0.0;
    for i in 1..=20_000 {
        let d = sign * span * i as f64 / 20_000.0;
        if near(d) != on {
            let (mut inside, mut outside) = (before, d);
            for _ in 0..200 {
                let middle = 0.5 * (inside + outside);
                if near(middle) == on {
                    inside = middle;
                } else {
                    outside = middle;
                }
            }
            return outside;
        }
        before = d;
    }
    f64::NAN
}

/// The steps of [`check_line_root`]'s line whose gap may read as what is
/// owed, read off by `epsilon` at most, the line's root `truth` in `f64`
/// known (#384): where the bisection (`along`) may stop, its reading off by
/// `reading_rounding`, and where the closed form may step, its own off by
/// `closed_form_rounding`. Read from the line, its root and the rounding
/// alone: nothing read at a step under test widens it.
///
/// On from the start, where the boxes are nearer, the gap rises through
/// what is owed and, convex, keeps rising: every such step lies before the
/// first whose gap is `epsilon` past it, and after the last before that
/// whose gap is `epsilon` short of it, or the start. Back from the start,
/// where they are further, the gap falls through what is owed: every such
/// step lies from the first whose gap is within `epsilon` past it to the
/// first after that whose gap is `epsilon` past it again — the gap's
/// sublevel set, an interval since the gap is convex — or the scan's end.
/// A step `along` stops at reads the gap changing: its bracket's one end
/// reads nearer than what is owed and its other further, so it lies in
/// that set. Past the root the gap may stay within `epsilon` of what is
/// owed a long way where it is flat, and the window with it: on the first
/// finding, from 11.19 to past 20.8, one axis's gap all but 6 over that
/// stretch.
///
/// Each end is found in `f64` by a scan of 20,000 steps, as
/// [`line_root_in_f64`] scans, and a bisection of the one that crosses.
pub(crate) fn root_window(
    delta: Vec2,
    dir: Vec2,
    reach: Vec2,
    owed: f32,
    truth: f64,
    epsilon: f64,
) -> (f64, f64) {
    let (dx, dy, wx, wy) = (delta.x as f64, delta.y as f64, dir.x as f64, dir.y as f64);
    let (rx, ry, owed) = (reach.x as f64, reach.y as f64, f64::from(owed));
    let gap = |d: f64| {
        let x = ((dx + wx * d).abs() - rx).max(0.0);
        let y = ((dy + wy * d).abs() - ry).max(0.0);
        x.hypot(y)
    };
    let sign = if truth < 0.0 { -1.0 } else { 1.0 };
    let span = 4.0 * (dx.abs() + dy.abs() + rx + ry + owed + 1.0) / wx.hypot(wy);
    let at = |t: f64| gap(sign * t);
    // The first `t` from `from` on at which `past` holds, to `f64`'s
    // precision — `from` itself where it does there, as at a root at the
    // start, the start's gap what is owed (#384's local finding); `span`
    // where none does.
    let first = |from: f64, past: &dyn Fn(f64) -> bool| -> f64 {
        if past(from) {
            return from;
        }
        let mut before = from;
        for i in 1..=20_000 {
            let t = from + (span - from).max(0.0) * i as f64 / 20_000.0;
            if past(t) {
                let (mut inside, mut outside) = (before, t);
                for _ in 0..200 {
                    let middle = 0.5 * (inside + outside);
                    if past(middle) {
                        outside = middle;
                    } else {
                        inside = middle;
                    }
                }
                return outside;
            }
            before = t;
        }
        span
    };
    let above = |t: f64| at(t) > owed + epsilon;
    let (start, end) = if gap(0.0) < owed || (gap(0.0) <= owed && owed <= 0.0) {
        // On: before the first step `ε` past what is owed, after the last
        // before it `ε` short of it.
        let end = first(0.0, &above);
        let mut start = 0.0;
        let mut t = 0.0;
        while t < end {
            let next = first(t, &|t: f64| at(t) < owed - epsilon);
            if next >= end {
                break;
            }
            // From there, the first step not `ε` short again.
            start = first(next, &|t: f64| at(t) >= owed - epsilon).min(end);
            t = start;
            if start >= end {
                break;
            }
        }
        (start, end)
    } else {
        // Back: the gap's sublevel set at what is owed and `ε`.
        let start = first(0.0, &|t: f64| at(t) <= owed + epsilon);
        (start, first(start, &above))
    };
    let (a, b) = (sign * start, sign * end);
    (a.min(b), a.max(b))
}

/// [`check_pair_model`], and which of its holds it reached: the model's
/// window and first root, and those on a side, where the rule's gap is in
/// its own window too (read for that count alone).
pub(crate) fn pair_model_held(choices: &mut Choices<'_>) -> Result<[bool; 2], String> {
    use crate::flow::place::halves::pair_seam;
    let sizes = [40.0_f32, 120.0, 600.0, 2_000.0];
    let (w, h) = (sizes[choices.below(4) as usize], sizes[choices.below(4) as usize]);
    let rect = crate::flow::Rect::new(Vec2::ZERO, Vec2::new(w, h));
    let shape = match choices.below(3) {
        0 => Shape::Ellipse,
        k => Shape::Rectangle {
            radius: crate::document::values::Percent::new(if k == 1 { 0 } else { 50 }),
        },
    };
    let outline = crate::flow::outline(rect, shape);
    let unit = |choices: &mut Choices<'_>| choices.below(1001) as f32 / 1000.0;
    let offset = (unit(choices) - 0.3) * 0.2 * w.min(h);
    let k = choices.below(2) as usize;
    let length = 2.0 * (w + h);
    let earlier = unit(choices) * 0.4 * length;
    let last = earlier + 0.5 + unit(choices) * 20.0;
    let size = |choices: &mut Choices<'_>| Vec2::new(0.5 + unit(choices) * 8.0, 0.5 + unit(choices) * 10.0);
    let (before, half) = (size(choices), size(choices));
    let rise = (unit(choices) - 0.5) * 8.0;
    // Nothing owed one time in eight, as `check_line_root` draws it: a
    // letter owed nothing is its own case (review 5810838863), which
    // `unit` alone draws one time in 1,001.
    let owed = if choices.below(8) == 0 {
        0.0
    } else {
        unit(choices) * 12.0
    };
    let found = pair_seam(&outline, k, offset, (earlier, last), (before, half), rise, owed);
    let what = format!(
        "{w} × {h} {shape:?} half {k} offset {offset}: inks at {earlier} and {last} ({before}), a letter {half} rising {rise}, owed {owed}"
    );
    let window = |gap: f32| gap > 0.0 && gap >= owed - NEARER && gap <= owed + INK_TOLERANCE;
    // A gap measured from inks set some thousands of points out carries the
    // float error of their positions: a few units of the outline's last
    // place, past the rule's own window.
    let resolution = 4.0 * f32::EPSILON * (w.max(h) + last);
    // The model's window, from this property's own scale, not from what
    // the model aims at (review 5810838863; TEST_CONVENTIONS §T13.6). The
    // model measures gaps to 4ε of its own scale — the last ink's
    // coordinates, the reach and what is owed: at most 1.14 × max(w, h) + 27
    // over these ranges, against this one's max(w, h) + 0.5 at least, so at
    // most 1.8 of this resolution, worst at 40 — and accepts a gap within
    // that of its aim; the gap read back from the path adds as much again.
    // So where something is owed, within four of what is owed; where
    // nothing is, it aims at its own resolution's worth past touching, and
    // the gap lies from two short of touching (the seam's gaps are signed:
    // a letter set into the ink reads how far) to six past it. Over 300,000
    // seeds: from 1.01 short of what is owed to 1.02 past it, and from 0.13
    // short of touching to 1.55 past.
    let (low, top) = if owed > 0.0 {
        (owed - 4.0 * resolution, owed + 4.0 * resolution)
    } else {
        (-2.0 * resolution, 6.0 * resolution)
    };
    let aimed = |gap: f32| gap >= low && gap <= top;
    let mut held = [false; 2];
    if let (true, Some((at, gap))) = (found.exact, found.model) {
        held[0] = true;
        if !found.told {
            return Err(format!(
                "{what}: the model sets it at {at}, its gap {gap}, where its forms tell no gap from none"
            ));
        }
        if !aimed(gap) {
            return Err(format!(
                "{what}: the model sets it at {at}, its gap {gap}, outside [{low}, {top}]"
            ));
        }
        // The first root (review 5810838863): set past the ink, and before
        // its center the curve holds no letter already past the model's
        // window, where an earlier root would lie — a root past one with the
        // same gap, a step or a form's hop over the first crossing, does.
        if at.partial_cmp(&last) != Some(std::cmp::Ordering::Greater) {
            return Err(format!(
                "{what}: the model sets it at {at}, not past the ink at {last}"
            ));
        }
        if let Some((c, g)) = found.curve.iter().find(|&&(c, g)| c < at && g > top) {
            return Err(format!(
                "{what}: the model sets it at {at} (gap {gap}), past a root: at {c} the gap is {g} already"
            ));
        }
        // A side, away from any corner, is where the gap along the band
        // curve is convex in the center — the boxes' gap along a line — so
        // it has one root on from the ink, which the first root's check
        // holds: no comparison of the two centers adds to it (on a 40 × 40
        // side the gap can rise at 0.19 a unit of center, so two gaps each
        // in its window lie further apart than the windows; seed 19466 with
        // nothing owed one time in eight). Counted where the rule's gap is
        // in its own window there too.
        let (_, its) = found.iterative;
        held[1] = found.side && window(its);
    }
    Ok(held)
}

/// Every property of the flow `bytes` choose, its spans' faces drawn
/// from [`every_face`]: the flow_structured_every_face target's whole
/// body (#297). The same generator as [`check_flow_structured`], over a
/// list that also holds `later_faces`, so an input pins `Mandala
/// Ornaments`, `Mandala Emoji` or `Inter Variable` as a map may; a
/// finding here replays in the face it was found in, as a
/// flow_structured one does in `faces()`.
pub fn check_flow_structured_every_face(bytes: &[u8]) -> Result<(), String> {
    check_generated(&mut Choices::new(bytes), true, &every_face())
}

/// [`check_flow_structured_every_face`] with a frame's text held to what a
/// frame laid when the committed findings were found, as
/// [`check_flow_structured_as_found`] holds the flow_structured target's:
/// what a committed flow_structured_every_face finding replays through,
/// so that it still exercises the frame it was found in, each frame held
/// to the most it may take (#387). It is not held to the per-input work
/// bound, which is the fuzz timeout's, and a test has none.
pub fn check_flow_structured_every_face_as_found(bytes: &[u8]) -> Result<(), String> {
    check_generated(&mut Choices::new(bytes), false, &every_face())
}

/// [`check_flow_generated`] over `faces`, and the faces its spans and
/// its flow's own style were pinned to, in the order drawn: what a sweep
/// over [`every_face`] reads to know it met each fallback face.
pub fn check_flow_generated_in(choices: &mut Choices<'_>, faces: &[AppFont]) -> Result<Vec<AppFont>, String> {
    let mut pinned = Vec::new();
    check_generated_pinning(choices, true, faces, &mut pinned)?;
    Ok(pinned)
}

/// [`check_flow_generated`]'s body over `faces`, a frame's text held to
/// what it lays inside the fuzz timeout with `bounded`, and to what it
/// laid when the findings were found without.
fn check_generated(choices: &mut Choices<'_>, bounded: bool, faces: &[AppFont]) -> Result<(), String> {
    check_generated_pinning(choices, bounded, faces, &mut Vec::new())
}

/// [`check_generated`], recording in `pinned` the face of each span's
/// style and of the flow's own, once they are drawn.
fn check_generated_pinning(
    choices: &mut Choices<'_>,
    bounded: bool,
    faces: &[AppFont],
    pinned: &mut Vec<AppFont>,
) -> Result<(), String> {
    // Any text: the properties hold whatever faces the host has.
    let _any = any_face();
    fonts::init();
    let count = choices.below(4) as usize;
    let texts: Vec<String> = (0..count).map(|_| text(choices)).collect();
    let styles: Vec<ResolvedText> = (0..count).map(|_| style(choices, faces)).collect();
    let spans: Vec<FlowSpan<'_>> = texts
        .iter()
        .zip(&styles)
        .map(|(text, style)| FlowSpan {
            text,
            style,
            link: None,
        })
        .collect();
    let flow = style(choices, faces);
    pinned.extend(styles.iter().filter_map(|style| style.font.compiled()));
    pinned.extend(flow.font.compiled());
    let mut fs = FontSystemLease::new("flow fuzz");
    let layout = choices.below(4);
    // Collecting far frames, only the frames round an outline are laid.
    #[cfg(test)]
    if layout != 1 && COLLECTING_FAR_FRAMES.with(std::cell::Cell::get) {
        return Ok(());
    }
    match layout {
        0 => {
            let min = choices.one_in(2).then(|| any_vec2(choices));
            let align = *choices.pick(&[Align::Left, Align::Center, Align::Right]);
            let shaped = shape_box(&spans, min, align, &mut fs);
            check_box(&spans, &shaped, min)?;
            // `glyph_spans` lists the glyphs in the buffer's layout order.
            let glyphs = shaped
                .buffer
                .layout_runs()
                .flat_map(|run| {
                    run.glyphs
                        .iter()
                        .map(|glyph| (glyph.font_id, cluster(run.text, glyph)))
                        .collect::<Vec<_>>()
                })
                .zip(shaped.glyph_spans.iter())
                .map(|((face, text), (span, _))| (face, *span, text))
                .collect::<Vec<_>>();
            shapes_in_pinned_faces(&spans, glyphs, fs.fonts()).map_err(|why| format!("in a box: {why}"))
        }
        layout => {
            let scale = any_f32(choices);
            let run = shape_run(&spans, scale, &mut fs);
            check_run(&spans, &run, "the run")
                .map_err(|why| format!("{why}, at scale {scale}, of {spans:?}"))?;
            // `glyphs` lists them in visual order: a right-to-left line's
            // backward (`ShapedRun::layout_glyphs`).
            let glyphs = run
                .buffer
                .layout_runs()
                .flat_map(|line| {
                    let mut laid: Vec<_> = line
                        .glyphs
                        .iter()
                        .map(|glyph| (glyph.font_id, cluster(line.text, glyph)))
                        .collect();
                    if line.rtl {
                        laid.reverse();
                    }
                    laid
                })
                .zip(&run.glyphs)
                .map(|((face, text), metrics)| (face, metrics.span, text))
                .collect::<Vec<_>>();
            shapes_in_pinned_faces(&spans, glyphs, fs.fonts()).map_err(|why| format!("in the run: {why}"))?;
            match layout {
                1 => {
                    let rect = Rect::new(any_vec2(choices), any_vec2(choices));
                    let shape = if choices.one_in(2) {
                        Shape::Ellipse
                    } else {
                        Shape::Rectangle {
                            radius: Percent::new(choices.below(101) as u8),
                        }
                    };
                    let mut path = outline(rect, shape);
                    if choices.one_in(2) {
                        path = offset(&path, any_f32(choices));
                    }
                    let start = StartPoint {
                        edge: *choices.pick(&[Edge::Top, Edge::Right, Edge::Bottom, Edge::Left]),
                        at: choices.below(1001) as f32 / 1000.0,
                    };
                    let direction = *choices.pick(&[Direction::Clockwise, Direction::CounterClockwise]);
                    let fit = fit(choices, &texts);
                    let outward = choices.one_in(2);
                    // Drawn last, so an input that ends before them lays
                    // over whole halves with no sides, as every input did
                    // before R44.4. A replay lays a finding in that layout
                    // too, whatever it draws: a finding that runs on past
                    // its outline draws another layout from the one it was
                    // found in (review 5739829769).
                    let drawn = ring_layout(choices);
                    let layouts = laid_layouts(long_ornament(choices, drawn), bounded);
                    // Its text's sizes, spread over the font-size window one time in
                    // four (ruling R51.2), drawn after its layout too. A replay
                    // lays a finding's text as found as well, as it lays its
                    // layout (`laid_layouts`): two committed findings run on
                    // past the draw.
                    let drawn_texts = mixed_sizes(choices, &texts, &styles, scale, faces);
                    // Its glyphs by direction (#324), drawn last of all, so
                    // an input that ends before them lays none, as every
                    // input did before them; the layout as found is laid
                    // as it was (`laid_layouts`).
                    let mut layouts = layouts;
                    if let Some(drawn) = layouts.last_mut() {
                        drawn.directional = directional(choices);
                    }
                    // Far from the origin, its sides drawn (#313), drawn
                    // after every choice before, so that an input that ends
                    // before it lays the outline and the layout it drew. A
                    // replay lays a finding's outline and layouts as found
                    // as well, as it lays its layout (`laid_layouts`).
                    let mut sets = vec![(path, layouts)];
                    #[cfg(test)]
                    let mut twin: Option<(Outline, Outline)> = None;
                    if let Some((at, size)) = far_out(choices) {
                        let far = outline(Rect::new(at, Vec2::splat(size)), shape);
                        let sides = choices.pick(&FAR_SIDES).to_string();
                        let mut drawn = sets[0].1.last().cloned().unwrap_or_else(RingLayout::whole);
                        if drawn.sides.is_none() {
                            drawn.sides = Some((sides, Rgba::new(255, 255, 255, 255)));
                        }
                        if bounded {
                            sets.clear();
                        }
                        FAR_FRAMES.with(|n| n.set(n.get() + 1));
                        LAST_FAR_FRAME.with(|last| last.set(Some(far)));
                        #[cfg(test)]
                        {
                            twin = Some((far, outline(Rect::new(Vec2::ZERO, Vec2::splat(size)), shape)));
                        }
                        sets.push((far, vec![drawn]));
                    }
                    let mut laid_texts = vec![drawn_texts];
                    if !bounded && laid_texts[0].0 != texts {
                        laid_texts.push((texts.clone(), styles.clone()));
                    }
                    for (path, layouts) in &sets {
                        for ((frame_texts, frame_styles), layout) in laid_texts
                            .iter()
                            .flat_map(|t| layouts.iter().map(move |l| (t, l)))
                        {
                            if laid_texts.len() > 1 && *frame_texts == texts {
                                FOUND_TEXT_LAID.with(|n| n.set(n.get() + 1));
                            }
                            // The frame's `Once` filler, its sides and then its
                            // text, held to what its frame lays inside the
                            // timeout (rulings R45.1, R46.3, R50.3; #387) — or,
                            // replaying a finding, its text to what a frame laid
                            // when it was found.
                            let fit = if bounded {
                                filler_in_time(&fit, path, &flow, scale, STRUCTURED_FRAMES, &mut fs)
                            } else {
                                fit.clone()
                            };
                            // Its paths' tables, counted in its setup (ruling
                            // B16.3a), for the text it is laid with; and what it
                            // charges for its `Once` filler before it first
                            // reads its budget, where it keeps R27's placement
                            // (#387).
                            let tables = |run: &ShapedRun| setup_table_samples(run, path, &fit, &flow);
                            let filled = |run: &ShapedRun, fs: &mut FontSystemLease| {
                                halves::filler_steps(run, path, &fit, &flow, fs)
                            };
                            let (layout, ornament) = if bounded {
                                sides_in_time(
                                    layout,
                                    &flow,
                                    scale,
                                    STRUCTURED_FRAMES,
                                    &tables,
                                    &filled,
                                    &mut fs,
                                )
                            } else {
                                (layout.clone(), ornament_run(layout, &flow, scale, &mut fs))
                            };
                            let layout = &layout;
                            let fits_in_time = |run: &ShapedRun, fs: &mut FontSystemLease| {
                                fits_in_time(
                                    run,
                                    ornament.as_ref(),
                                    STRUCTURED_FRAMES,
                                    tables(run),
                                    filled(run, fs),
                                )
                            };
                            let as_found = |run: &ShapedRun, _: &mut FontSystemLease| {
                                run.glyphs.len() <= FOUND_FRAME_GLYPHS
                            };
                            let framed = framed(
                                frame_texts,
                                frame_styles,
                                scale,
                                &mut fs,
                                if bounded { &fits_in_time } else { &as_found },
                            );
                            let frame_spans: Vec<FlowSpan<'_>> = framed
                                .iter()
                                .zip(frame_styles)
                                .map(|(text, style)| FlowSpan {
                                    text,
                                    style,
                                    link: None,
                                })
                                .collect();
                            let run = if framed == texts {
                                run.clone()
                            } else {
                                shape_run(&frame_spans, scale, &mut fs)
                            };
                            let mut trace = Trace::default();
                            // A ring's cap (rulings B17.2a, B17.2b).
                            let laid_tables = tables(&run);
                            // A directional ring's reshape and inking,
                            // predicted, or its directional texts left out
                            // where they leave no cap (#387).
                            let (spans_alone, setup) =
                                directional_setup(&run, &fit, layout, &flow, laid_tables, bounded, &mut fs);
                            let layout = spans_alone.as_ref().unwrap_or(layout);
                            let cap = ring_cap(run.glyphs.len(), bounded, laid_tables, setup);
                            // Collecting far frames, one the twin property
                            // holds nothing of is recorded and not laid.
                            #[cfg(test)]
                            if let Some((_, origin)) = twin
                                .filter(|(far, _)| far == path)
                                .filter(|_| COLLECTING_FAR_FRAMES.with(std::cell::Cell::get))
                                .filter(|_| !far_frame_owed(&run, ornament.as_ref(), &fit, path))
                            {
                                FAR_FRAMES_LAID.with(|laid| {
                                    laid.borrow_mut().push(FarFrame {
                                        run: run.clone(),
                                        far: *path,
                                        origin,
                                        start,
                                        direction,
                                        fit: fit.clone(),
                                        layout: layout.clone(),
                                        outward,
                                        flow: flow.clone(),
                                        scale,
                                        cap,
                                        laid: None,
                                    })
                                });
                                continue;
                            }
                            let placed = place_on_closed_capped(
                                &run,
                                path,
                                start,
                                direction,
                                &fit,
                                layout,
                                outward,
                                &flow,
                                &mut fs,
                                cap,
                                Some(&mut trace),
                            );
                            // A frame that cannot hold its lines without two
                            // inks touching — inward round an outline too thin
                            // for both, or a line of tall inks wrapped round a
                            // tight bend — cuts the line that cannot be held
                            // and says so (ruling R38.1): what it cut is no
                            // longer owed.
                            // Owed whole only where the coordinates hold
                            // its glyphs apart (ruling B18.1 §9); a cut
                            // where they cannot is still reported.
                            // And only round an outline clearly within the
                            // longest placement lays (#363); past it nothing
                            // is laid, and the placement says why.
                            let limit = limit_of(outline_length(path));
                            let reports = has_a_glyph_to_lay(&run, Laid::Round(&fit, layout));
                            held_to_the_limit(limit, &placed.1, &trace, reports, "around an outline")
                                .map_err(|why| format!("{why}, laid {layout:?}, round {path:?}"))?;
                            let whole = owes_whole(&run, &fit, frame_room(path))
                                && coordinates_hold_apart(outline_reach(path), &run, &fit)
                                && trace.cut_apart.is_empty()
                                && limit == Limit::Within;
                            LAST_FRAME_LAID.with(|last| {
                                last.set(Some((
                                    *path,
                                    placed.1.glyphs.len(),
                                    run.glyphs.len(),
                                    placed.1.truncated,
                                )))
                            });
                            #[cfg(test)]
                            if let Some((_, origin)) = twin
                                .filter(|(far, _)| far == path)
                                .filter(|_| COLLECTING_FAR_FRAMES.with(std::cell::Cell::get))
                            {
                                FAR_FRAMES_LAID.with(|laid| {
                                    laid.borrow_mut().push(FarFrame {
                                        run: run.clone(),
                                        far: *path,
                                        origin,
                                        start,
                                        direction,
                                        fit: fit.clone(),
                                        layout: layout.clone(),
                                        outward,
                                        flow: flow.clone(),
                                        scale,
                                        cap,
                                        laid: Some((placed.1.clone(), trace.clone())),
                                    })
                                });
                            }
                            #[cfg(test)]
                            if COLLECTING_FAR_FRAMES.with(std::cell::Cell::get) {
                                continue;
                            }
                            let mut work = InputWork::default();
                            let sized = matches!(fit, FitMode::Fit { .. });
                            let counted = if matches!(fit, FitMode::Repeat) {
                                work.ring(
                                    &run,
                                    cap,
                                    laid_tables,
                                    setup,
                                    &placed.1,
                                    &trace,
                                    "around an outline",
                                )
                            } else {
                                work.frame(
                                    &run,
                                    ornament.as_ref(),
                                    sized,
                                    laid_tables,
                                    filled(&run, &mut fs),
                                    &trace,
                                    "around an outline",
                                )
                            };
                            let checked = counted
                                .and_then(|()| {
                                    if bounded {
                                        work.within_the_timeout()
                                    } else {
                                        Ok(())
                                    }
                                })
                                .and_then(|()| apart(&trace, "around an outline"))
                                .and_then(|()| {
                                    if matches!(fit, FitMode::Repeat) {
                                        Ok(())
                                    } else {
                                        frame_reports_its_cut(
                                            &run,
                                            &placed,
                                            &trace,
                                            "around an outline",
                                            &mut fs,
                                        )
                                    }
                                })
                                .and_then(|()| {
                                    check_frame_placed(
                                        &frame_spans,
                                        &run,
                                        placed,
                                        (whole, &trace),
                                        "around an outline",
                                        &mut fs,
                                    )
                                });
                            checked.map_err(|why| {
                                format!("{why}, laid {layout:?}, {} spans", frame_texts.len())
                            })?;
                        }
                    }
                    Ok(())
                }
                2 => {
                    let points: Vec<Vec2> = (0..choices.below(3)).map(|_| any_vec2(choices)).collect();
                    let (start, end) = (any_vec2(choices), any_vec2(choices));
                    let curve = match points[..] {
                        [c] => Curve::Quadratic(start, c, end),
                        [c1, c2] => Curve::Cubic(start, c1, c2, end),
                        _ => Curve::Line(start, end),
                    };
                    let fit = fit(choices, &texts);
                    let spacing = any_f32(choices);
                    // One budgeted placement an input (ruling R45.1, #313):
                    // held to the timeout, the curve's in its fit mode, or,
                    // one time in two, its whole-glyph pattern — drawn
                    // after every choice before, so an input that ends
                    // before it lays the fit mode's. A replay lays both.
                    let pitched = choices.one_in(2);
                    // Far from the origin, a `Repeat` one time in two
                    // (#313), drawn last of all.
                    // A replay lays a finding's curve as found as well.
                    let mut curves = vec![(curve, fit)];
                    if let Some((at, length)) = far_out(choices) {
                        let line = matches!(curves[0].0, Curve::Line(..));
                        let fit = if choices.one_in(2) {
                            FitMode::Repeat
                        } else {
                            curves[0].1.clone()
                        };
                        if bounded {
                            curves.clear();
                        }
                        if fit == FitMode::Repeat {
                            FAR_REPEATS.with(|n| n.set(n.get() + 1));
                        }
                        let far = far_curve(at, length, line);
                        LAST_FAR_CURVE.with(|last| last.set(Some((far, curve_room(&far)))));
                        curves.push((far, fit));
                    }
                    for (curve, fit) in &curves {
                        let mut work = InputWork::default();
                        if !bounded || !pitched {
                            check_open(
                                &spans, &run, curve, fit, spacing, scale, bounded, &flow, &mut work, &mut fs,
                            )
                            .map_err(|why| format!("along a curve: {why}"))?;
                        }
                        if !bounded || pitched {
                            check_pitched(&run, std::slice::from_ref(curve), spacing, bounded, &mut work)?;
                        }
                        if bounded {
                            work.within_the_timeout()?;
                        }
                    }
                    Ok(())
                }
                _ => check_placement(
                    &run,
                    &place_at_point(&run, any_vec2(choices)),
                    false,
                    "at a point",
                ),
            }
        }
    }
}

/// The plain style the raw target shapes in: a compiled face, pinned,
/// so a finding replays alike on every machine (ruling R30's intent) —
/// `AppFont::Any` draws in whatever face the host falls back to, and a
/// raw input's path through the placement was the host's. A character
/// the face lacks still falls back, as it would in a map.
fn plain_style() -> ResolvedText {
    ResolvedText {
        font: AppFont::GalatiaSIL.into(),
        size: FontSize::Pt(16.0),
        color: Rgba::new(255, 255, 255, 255),
        weight: Weight::NORMAL,
        italic: false,
    }
}

/// Every face a span can name and replay alike on every machine: each
/// compiled-in `AppFont`, in name order — not `Any`, which until #228
/// drew in the host's fallback face, so a finding in it need not have
/// replayed elsewhere (ruling R30's intent); it draws in the compiled
/// default face now, which [`every_face`] lists by name. Read from the
/// compiled set itself rather than from the family index, which
/// attributes a host's families to `Any`: a sweep that drew its faces
/// from the index would pin families this machine has and another
/// lacks.
///
/// Not the ornament fallback's faces (#297) either, and this list must
/// not change length. Every committed structured seed and finding chose
/// its faces from it: a choice picks the face at its value modulo the
/// list's length, so a face added anywhere in it, at the end included,
/// moves every one of them to another face. And it moves them silently:
/// with the two fallback faces put in, every `flow::`, seed and fuzz test
/// stays green (review 5804264394), each finding replaying in a face it
/// was not found in. The fallback faces are drawn from [`every_face`]
/// instead, by the flow_structured_every_face target and its own seeds,
/// and by `test_generated_flows_over_every_face_hold_every_flow_property`.
/// A face a map can pin that this list lacks belongs there, not here.
/// `test_the_structured_flow_face_list_keeps_the_faces_its_seeds_chose_from`
/// holds it, face by face.
pub(crate) fn faces() -> Vec<AppFont> {
    let fallback: Vec<AppFont> = later_faces().collect();
    let mut faces: Vec<AppFont> = COMPILED_FONT_ID_MAP
        .iter()
        .filter(|(font, ids)| !ids.is_empty() && !fallback.contains(font))
        .map(|(font, _)| *font)
        .collect();
    faces.sort_by_key(|font| format!("{font:?}"));
    faces
}

/// The faces a map could pin only after the seeds [`faces`] picks from
/// were committed, which it leaves out for that reason: the ornament
/// fallback's (#297), in
/// [`ORNAMENT_FALLBACK`](crate::font::fallback::ORNAMENT_FALLBACK)'s
/// order, then the default face (#228).
pub(crate) fn later_faces() -> impl Iterator<Item = AppFont> {
    crate::font::fallback::ORNAMENT_FALLBACK
        .iter()
        .chain(std::iter::once(&crate::font::fallback::DEFAULT_FACE))
        .map(|(font, _)| *font)
}

/// `faces()`, then `later_faces()`: every face a map can pin. `Mandala
/// Emoji` is the first compiled face with no outline at all and no space,
/// the kind of face unlike the others that gave the R24 findings; the
/// default face, Inter, the first variable one; and all three are on the
/// untrusted surface, since a map's `font` can name any of them. Adding a
/// face here moves the flow_structured_every_face seeds' faces, so its
/// `pins_*` seeds are drawn again with it (#228).
pub fn every_face() -> Vec<AppFont> {
    let mut faces = faces();
    faces.extend(later_faces());
    faces
}

/// A resolved style: any face, any size in points (the shaper clamps
/// what is out of its domain, `NaN` included), any weight and slant.
fn style(choices: &mut Choices<'_>, faces: &[AppFont]) -> ResolvedText {
    let size = match choices.below(3) {
        0 => 16.0,
        1 => choices.below(200) as f32,
        _ => any_f32(choices),
    };
    ResolvedText {
        font: (*choices.pick(faces)).into(),
        size: FontSize::Pt(size),
        color: Rgba::new(255, 255, 255, choices.below(256) as u8),
        weight: Weight::new(100 * (1 + choices.below(9) as u16)).unwrap_or(Weight::NORMAL),
        italic: choices.one_in(2),
    }
}

/// A text of up to [`MAX_SPAN_CHARS`] characters, each an interesting
/// one or any code point.
fn text(choices: &mut Choices<'_>) -> String {
    (0..choices.below(MAX_SPAN_CHARS))
        .map(|_| {
            // Any code point, rarely: every face is asked about one no
            // face holds.
            if choices.one_in(8) {
                char::from_u32(choices.below(0x11_0000)).unwrap_or('\u{FFFD}')
            } else {
                *choices.pick(&INTERESTING)
            }
        })
        .collect()
}

/// A ring's layout a document can hold, from choices (ruling R44.4):
/// its lines' span natural, whole or a unit fraction from ½ to ⅛; its
/// sides none, or a short ornament from the structured alphabet that
/// [`check_ornament`](bounds::check_ornament) passes; and a repeat
/// ring's spacing, none or any value
/// [`check_non_negative`](bounds::check_non_negative) passes. Zero
/// choices draw [`RingLayout::whole`].
pub fn ring_layout(choices: &mut Choices<'_>) -> RingLayout {
    let span = match choices.below(3) {
        0 => LineSpan::WHOLE,
        1 => LineSpan::NATURAL,
        _ => LineSpan::new(1.0 / (2 + choices.below(7)) as f32).unwrap_or(LineSpan::WHOLE),
    };
    let sides = if choices.one_in(2) {
        let ornament: String = (0..1 + choices.below(MAX_ORNAMENT_CHARS))
            .map(|_| {
                if choices.one_in(8) {
                    char::from_u32(choices.below(0x11_0000)).unwrap_or('\u{FFFD}')
                } else {
                    *choices.pick(&INTERESTING)
                }
            })
            .collect();
        bounds::check_ornament(&ornament)
            .ok()
            .map(|ornament| (ornament.to_owned(), Rgba::new(255, 255, 255, 255)))
    } else {
        None
    };
    let spacing = if choices.one_in(2) {
        bounds::check_non_negative(any_f32(choices)).unwrap_or(0.0)
    } else {
        0.0
    };
    RingLayout {
        span,
        sides,
        spacing,
        ..RingLayout::whole()
    }
}

/// A ring's glyphs by direction from choices (#324): a vertical text
/// and four corners, each one time in two, each a short ornament from
/// the structured alphabet that
/// [`check_ornament`](bounds::check_ornament) passes. Zero choices draw
/// none.
pub fn directional(choices: &mut Choices<'_>) -> DirectionalGlyphs {
    let ornament = |choices: &mut Choices<'_>| -> Option<String> {
        let text: String = (0..1 + choices.below(MAX_ORNAMENT_CHARS))
            .map(|_| {
                if choices.one_in(8) {
                    char::from_u32(choices.below(0x11_0000)).unwrap_or('\u{FFFD}')
                } else {
                    *choices.pick(&INTERESTING)
                }
            })
            .collect();
        bounds::check_ornament(&text).ok().map(str::to_owned)
    };
    let vertical = if choices.one_in(2) {
        ornament(choices)
    } else {
        None
    };
    let corners = if choices.one_in(2) {
        let drawn: Vec<Option<String>> = (0..4).map(|_| ornament(choices)).collect();
        drawn
            .into_iter()
            .collect::<Option<Vec<String>>>()
            .and_then(|corners| <[String; 4]>::try_from(corners).ok())
    } else {
        None
    };
    DirectionalGlyphs { vertical, corners }
}

/// `fit`, for a frame round `outline` in `style` at `scale` among
/// `frames` frames — or, where a frame of no text in it keeps R27's
/// placement with a `Once` filler whose shaping (`halves::filler_steps`,
/// #387) leaves it outside its share of [`INPUT_STEPS`], laid to the
/// whole of its budget and its overshoot, `Once` with no filler: so the
/// sides cut after ([`sides_in_time`]) and the text cut after them
/// ([`framed`]) always find a frame that fits, whatever the filler's
/// glyphs cost to shape on this host — glyphs no face holds included,
/// which no text cut makes room for, as the filler shapes on a line of
/// its own. A filler left off is counted (`FILLER_LEFT_OUT`, a test
/// counter).
///
/// Cost: where `fit` has a filler, the frame's paths and, where it keeps
/// R27's placement, a shaping of the filler.
pub fn filler_in_time(
    fit: &FitMode,
    outline: &Outline,
    style: &ResolvedText,
    scale: f32,
    frames: usize,
    fs: &mut FontSystemLease,
) -> FitMode {
    if !matches!(fit, FitMode::Once { filler: Some(_) }) {
        return fit.clone();
    }
    let empty = shape_run(
        &[FlowSpan {
            text: "",
            style,
            link: None,
        }],
        scale,
        fs,
    );
    let filled = halves::filler_steps(&empty, outline, fit, style, fs);
    let tables = setup_table_samples(&empty, outline, fit, style);
    if fits_in_time(&empty, None, frames, tables, filled) {
        return fit.clone();
    }
    #[cfg(test)]
    FILLER_LEFT_OUT.with(|n| n.set(n.get() + 1));
    FitMode::Once { filler: None }
}

#[cfg(test)]
thread_local! {
    /// Test counter (#387): the `Once` fillers a harness left off on this
    /// thread, their shaping leaving no frame within the timeout
    /// ([`filler_in_time`]).
    pub(crate) static FILLER_LEFT_OUT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// `layout` with its sides cut, and their ornament shaped alone in
/// `style` at `scale`, so that a frame of no text beside them, laid to
/// the whole of its budget and its overshoot — its `Once` filler's
/// shaping, `filled` (`halves::filler_steps`, #387), with them — fits its
/// share of [`INPUT_STEPS`] among `frames` frames (rulings R45.1, R50.3):
/// halved until it fits, and left off once nothing is left. So the text
/// cut after ([`framed`]) always finds a frame that fits, whatever the
/// ornament's glyphs cost to shape on this host — a glyph no face holds
/// included, which no text cut makes room for — where a frame of no text
/// fits with no sides ([`filler_in_time`]).
///
/// Cost: a shaping of the ornament, and one more each halving.
pub fn sides_in_time(
    layout: &RingLayout,
    style: &ResolvedText,
    scale: f32,
    frames: usize,
    tables: &dyn Fn(&ShapedRun) -> usize,
    filled: &dyn Fn(&ShapedRun, &mut FontSystemLease) -> usize,
    fs: &mut FontSystemLease,
) -> (RingLayout, Option<ShapedRun>) {
    let empty = shape_run(
        &[FlowSpan {
            text: "",
            style,
            link: None,
        }],
        scale,
        fs,
    );
    let mut layout = layout.clone();
    loop {
        let ornament = ornament_run(&layout, style, scale, fs);
        let Some(shaped) = &ornament else {
            return (layout, None);
        };
        if fits_in_time(&empty, Some(shaped), frames, tables(&empty), filled(&empty, fs)) {
            return (layout, ornament);
        }
        let cut = layout.sides.as_ref().and_then(|(text, color)| {
            let chars = text.chars().count();
            let cut: String = text.chars().take(chars / 2).collect();
            bounds::check_ornament(&cut)
                .ok()
                .map(|cut| (cut.to_owned(), *color))
        });
        layout.sides = cut;
    }
}

/// The glyphs a long side ornament is drawn from (ruling R50.3): widths
/// from a hairline to an em dash, an underscore with no side bearings
/// and an Egyptian hieroglyph, each held and inked by a compiled face, so
/// that it shapes alike on every host — and one, U+FFFE, a noncharacter
/// no face holds on any host, as a map's ornament may hold glyphs no face
/// does: each distinct `.notdef` weighs 2,200 glyph steps a shaping
/// (`SHAPE_NOTDEF_STEPS`), which [`sides_in_time`] cuts the ornament for.
/// (At e402949d it drew `❧`, `⸻` and `﷽`, which no compiled face holds:
/// held by a host face here and not on CI, so the long ornaments CI drew
/// were `.notdef`s, which the harness did not cut for — the flow_structured
/// finding `structured_frame_long_ornament_past_the_input_bound`. Until
/// R51 it drew `─`, which the compiled faces hold but give no ink.)
pub const ORNAMENT_GLYPHS: [char; 10] = ['|', '·', '-', '=', 'x', 'W', '—', '_', '𓀀', '\u{FFFE}'];

/// The longest side ornament the long-ornament mode draws, in bytes
/// (ruling R50.3): the reviewer's 200 (review 5739829769).
pub const LONG_ORNAMENT_BYTES: usize = 200;

/// `layout`, or, one time in four, `layout` with a long side ornament
/// (ruling R50.3): up to two glyphs of [`ORNAMENT_GLYPHS`], then a
/// sequence of one to four of them repeated, up to
/// [`LONG_ORNAMENT_BYTES`] bytes in all — a wide glyph among thin ones,
/// as a map's ornament may be, where [`ring_layout`]'s are at most
/// `MAX_ORNAMENT_CHARS` characters.
///
/// Drawn after [`ring_layout`], from choices nothing before it reads, and
/// not at all on a zero choice: an input that ends before it — every
/// committed finding but the one it was found with — lays the layout it
/// was found in.
///
/// It stays within the per-input work bound (ruling R45.1) by trading
/// text, and then ornament, for the ornament's work: the ornament is cut
/// until a frame of no text beside it fits ([`sides_in_time`]), and then
/// the frame's text until its work, laid to the whole of its budget and
/// its overshoot, fits [`INPUT_STEPS`] ([`framed`], [`fits_in_time`]);
/// the overshoot counts the ornament's shaping and inking twice beside
/// the text's, its faces and `.notdef`s included (`build_steps`). At
/// 16 pt in the compiled faces alone, [`MAX_FRAME_GLYPHS`] glyphs of one
/// face beside a 4-glyph ornament take 464,172 steps, within the 464,396
/// of [`INPUT_STEPS`]; beside 200 `|`s, which add 6,700 more to shape
/// and ink, 470,872, past it, so the text is halved to 75 glyphs, whose
/// budget is the 400,000-step floor: 413,653. A text of one glyph beside
/// the heaviest long ornament the compiled faces hold, 200 `|`s, takes
/// 409,532, with host faces or without; a frame of no text beside fifty
/// U+FFFE, one code point no face holds, 408,187, and beside the 32 code
/// points no face draws on any host 543,969, so that ornament is cut
/// first.
pub fn long_ornament(choices: &mut Choices<'_>, layout: RingLayout) -> RingLayout {
    if !choices.one_in(4) {
        return layout;
    }
    let mut ornament: String = (0..choices.below(3))
        .map(|_| *choices.pick(&ORNAMENT_GLYPHS))
        .collect();
    let unit: Vec<char> = (0..1 + choices.below(4))
        .map(|_| *choices.pick(&ORNAMENT_GLYPHS))
        .collect();
    let bytes = 1 + choices.index(LONG_ORNAMENT_BYTES);
    for glyph in unit.iter().cycle() {
        if ornament.len() + glyph.len_utf8() > bytes {
            break;
        }
        ornament.push(*glyph);
    }
    match bounds::check_ornament(&ornament) {
        Ok(_) => RingLayout {
            sides: Some((ornament, Rgba::new(255, 255, 255, 255))),
            ..layout
        },
        Err(_) => layout,
    }
}

thread_local! {
    /// Test counters (ruling R51.2): the texts of more sizes
    /// [`mixed_sizes`] has drawn on this thread, and the frames replayed
    /// with a finding's text as found beside one it drew.
    pub(crate) static MIXED_DRAWN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(crate) static FOUND_TEXT_LAID: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The most spans a frame's text has in the mixed-size mode (ruling
/// R51.2): the three it may draw, and more of a size each, to sixteen.
pub const MIXED_SIZE_SPANS: usize = 16;

/// `texts` in `styles`, or, one time in four, with spans added to
/// [`MIXED_SIZE_SPANS`] in all (ruling R51.2): each one to four glyphs of
/// [`ORNAMENT_GLYPHS`] at a size of 0.5 pt times a power of two to 2¹³,
/// over the whole font-size window, 0.5 to 4,096 pt, at `scale` — a text
/// of up to sixteen sizes, as a map's may be, whose touch checks hold a
/// class of height for each, where the three spans `check_generated`
/// draws first hold three at most.
///
/// Drawn after [`long_ornament`], from choices nothing before it reads,
/// and not at all on a zero choice: an input that ends before it — every
/// committed finding — lays the text it was found with. Its spans are
/// short, and the frame's text is cut as any other to fit the per-input
/// work bound ([`framed`]).
pub fn mixed_sizes(
    choices: &mut Choices<'_>,
    texts: &[String],
    styles: &[ResolvedText],
    scale: f32,
    faces: &[AppFont],
) -> (Vec<String>, Vec<ResolvedText>) {
    let (mut texts, mut styles) = (texts.to_vec(), styles.to_vec());
    if !choices.one_in(4) {
        return (texts, styles);
    }
    MIXED_DRAWN.with(|n| n.set(n.get() + 1));
    let more = 1 + choices.index(MIXED_SIZE_SPANS.saturating_sub(texts.len()).max(1));
    for _ in 0..more {
        texts.push(
            (0..1 + choices.below(4))
                .map(|_| *choices.pick(&ORNAMENT_GLYPHS))
                .collect(),
        );
        // The size the shaper sets at `scale`, where that is a number.
        let size = 0.5 * (1u32 << choices.below(14)) as f32;
        let unscaled = size / scale;
        styles.push(ResolvedText {
            size: FontSize::Pt(if unscaled.is_finite() && unscaled > 0.0 {
                unscaled
            } else {
                size
            }),
            ..style(choices, faces)
        });
    }
    (texts, styles)
}

/// `texts`, in `styles`, at `scale`, each cut to the same share of its
/// characters — halved until their run `fits`, which may shape with the
/// font system (a `Once` filler's, `halves::filler_steps`): what a frame
/// lays here (rulings R44.2, R45.1, R46.3). The harnesses' rule: at most
/// [`MAX_FRAME_GLYPHS`] glyphs, and its frames' work, laid to their
/// budgets and past them, within [`INPUT_STEPS`]. Texts whose run fits
/// already are returned whole; with no characters left, the empty texts.
///
/// Cost: a shaping of the texts, and one more each halving.
pub fn framed(
    texts: &[String],
    styles: &[ResolvedText],
    scale: f32,
    fs: &mut FontSystemLease,
    fits: &dyn Fn(&ShapedRun, &mut FontSystemLease) -> bool,
) -> Vec<String> {
    let mut share = usize::MAX;
    loop {
        let cut: Vec<String> = texts
            .iter()
            .map(|text| {
                let chars = text.chars().count();
                text.chars()
                    .take(if share == usize::MAX {
                        chars
                    } else {
                        chars * share / 1024
                    })
                    .collect()
            })
            .collect();
        let spans: Vec<FlowSpan<'_>> = cut
            .iter()
            .zip(styles)
            .map(|(text, style)| FlowSpan {
                text,
                style,
                link: None,
            })
            .collect();
        if share == 0 || {
            let run = shape_run(&spans, scale, fs);
            fits(&run, fs)
        } {
            return cut;
        }
        share = if share == usize::MAX { 512 } else { share / 2 };
    }
}

thread_local! {
    /// Test counters (#313): the far-out frames with sides, and the
    /// far-out `Repeat`s along a path, the structured generator has drawn
    /// on this thread ([`far_out`]).
    pub(crate) static FAR_FRAMES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(crate) static FAR_REPEATS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The far-out path the structured generator drew last on this
    /// thread, and the room its oracle gave a run along it.
    pub(crate) static LAST_FAR_CURVE: std::cell::Cell<Option<(Curve, f32)>> =
        const { std::cell::Cell::new(None) };
    /// The far-out outline the structured generator drew last on this
    /// thread (#313, ruling B18.1 §9).
    pub(crate) static LAST_FAR_FRAME: std::cell::Cell<Option<Outline>> = const { std::cell::Cell::new(None) };
    /// The frame round an outline it laid last on this thread: the
    /// outline, the glyphs placed and its run's, and whether the
    /// placement says it was truncated.
    pub(crate) static LAST_FRAME_LAID: std::cell::Cell<Option<(Outline, usize, usize, bool)>> =
        const { std::cell::Cell::new(None) };
}

/// The fewest copies of its side ornament `ornament` a frame of `text` in
/// `fit` owes far out, where the frame lies within `reach` of the origin
/// along either axis, its twin at the origin laying `copies` of them over
/// `arcs` arcs that kept copies (#362). Computed from the runs as shaped
/// and the coordinates' spacing, with no placement code.
///
/// An arc's copies fill it at an equal gap `g`, one before each of a
/// copy's `c` clusters and one at the arc's end; each inked cluster is as
/// long along the arc as its ink and a space as its advance (the engine's
/// step, ink to ink, ruling R31). So a copy is `A` long and has `c` gaps,
/// `A` the inks' widths and the spaces' advances at `fit`'s least scale —
/// a cluster's side bearings lie inside its gaps, and are not counted — and
/// an arc `L` long holds `n₀` copies at the origin where `L = n₀·(A +
/// c·g₀) + g₀`. Far out each gap may be wider by `Δ`. The arc then holds
/// the most `n` with `n·(A + c·(g₀ + Δ)) + g₀ + Δ ≤ L`: `n₀·(A + c·g₀)/(A +
/// c·(g₀ + Δ))` rounded down, less one, which is no less than `n₀·A/(A +
/// c·Δ)` rounded down, less one, whatever `g₀`. The count whose gap is
/// nearest the target may be one fewer still: two less per arc of the
/// twin's, the rest shared over the same arcs. `L` is the twin's arc: its
/// ends are the text's end inks, which far out may lie a few float steps
/// from where the twin sets them.
///
/// Two premises are stated, not proved; that they hold is what the spreads
/// show:
/// - The far arc's end inks lie within the slack of a copy of where the
///   twin sets them.
/// - An ink steps by its width along the arc. The engine steps ink box to
///   ink box, so on an upright stretch a flat ink like `─` or `═` steps by
///   its height, and `A` can then be more than a copy's step. Taking each
///   ink's smaller extent instead makes the bound provable, but too loose
///   to catch a floor at two, three or four times the spacing: only one at
///   eight goes red on "To see…" `Spread` (24 of 60 frames). Where it was
///   probed (`─`, `═`, `-`, `—` and `─═` round ellipses 450 × 1,800 to
///   2,000 × 1,200, from `4·10⁶` to `1.6·10⁷`, review 6003990236) every
///   frame stays above the bound: `─═` round 450 × 1,800 at `10⁷` lays 836
///   glyphs of its sides against 770 owed, from 1,006 at the origin.
///
/// `Δ` is the least gap the coordinates hold the first copy apart from the
/// text at, plus one float step past what a gap is owed. The floor
/// (`held_apart`) is `(u + s)/2 + NEARER + TOUCH`, with `u` the spacing at
/// the text ink it starts past and `s` where the copy's facing corner may
/// lie, at most a power of two further out. So `s ≤ 2u`, and the floor is
/// at most `1.5u + NEARER + TOUCH`. A gap lands at most a float step past
/// what it is owed: `√2u` on the canvas's grid, or the pairwise rule's
/// `INK_TOLERANCE` where that is more. `u` is read at the frame, as
/// [`coordinates_hold_apart`] reads it: at `reach` plus twice the text's
/// and the ornament's line heights at the most scale `fit` lays them at,
/// within which every ink of the frame lies, its sides' included, so that
/// it bounds every spacing they meet.
///
/// For `─═` at 16 pt round an ellipse 2,000 × 1,200, whose twin lays 800
/// glyphs of its sides, that is 736 at `4·10⁶` and 610 at `10⁷`, where
/// `f32`s are 0.25 and 1 apart; the frame lays 770 and 688. It tightens
/// toward the origin's count as the spacing falls. It is a bound, not the
/// count the coordinates allow.
#[cfg(test)]
pub(crate) fn least_far_copies(
    copies: usize,
    arcs: usize,
    text: &ShapedRun,
    ornament: &ShapedRun,
    fit: &FitMode,
    reach: f32,
) -> usize {
    use crate::flow::place::halves::TOUCH;
    let Some(least) = least_scale(fit) else {
        return 0;
    };
    let most = match fit {
        FitMode::Fit { min, max } => min.max(*max),
        _ => 1.0,
    };
    let glyphs = drawn_glyphs(ornament);
    let clusters = glyph_clusters(&glyphs);
    let copy: f64 = clusters
        .iter()
        .map(|cluster| match cluster_ink_at(cluster, least) {
            Some((min, max)) => (max.x - min.x).max(0.0),
            None => f64::from(cluster_advance(cluster, least)),
        })
        .sum();
    let gaps = clusters.len().max(1) as f64;
    let height = |run: &ShapedRun| {
        let largest = drawn_glyphs(run).iter().map(|g| g.size).fold(0.0_f32, f32::max);
        run.line_height.max(0.0) * size_factor(largest, most)
    };
    let u = f32_spacing(reach.abs() + 2.0 * (height(text) + height(ornament)));
    let floor = 1.5 * u + f64::from(NEARER) + f64::from(TOUCH);
    let step = (std::f64::consts::SQRT_2 * u).max(f64::from(INK_TOLERANCE));
    let least = copies as f64 * copy / (copy + gaps * (floor + step));
    if least.is_finite() {
        (least.floor() as usize).saturating_sub(2 * arcs)
    } else {
        0
    }
}

/// A far-out frame with sides the structured generator laid (#362), with
/// what it was laid from and the outline its twin at the origin is laid
/// round: what `flow_fuzz_tests`' twin property lays again there.
#[cfg(test)]
pub(crate) struct FarFrame {
    pub(crate) run: ShapedRun,
    pub(crate) far: Outline,
    pub(crate) origin: Outline,
    pub(crate) start: StartPoint,
    pub(crate) direction: Direction,
    pub(crate) fit: FitMode,
    pub(crate) layout: RingLayout,
    pub(crate) outward: bool,
    pub(crate) flow: ResolvedText,
    /// The scale its run, and so its ornament, was shaped at.
    pub(crate) scale: f32,
    pub(crate) cap: usize,
    /// The frame as laid, and its trace: `None` for one collected and not
    /// laid, which the twin property holds nothing of
    /// ([`far_frame_owed`]).
    pub(crate) laid: Option<(PlacedRun, Trace)>,
}

/// Whether the twin property can hold anything of a far frame of `run` in
/// `fit` round `outline`, `ornament` its sides (#362): it is no `Repeat`,
/// which owes no text whole, and the coordinates hold its text's and its
/// ornament's glyphs apart (ruling B18.1 §9), a `Once` at a `Spread`'s
/// least scale. What the property drops first, so that a frame it would
/// drop there is not laid.
#[cfg(test)]
pub(crate) fn far_frame_owed(
    run: &ShapedRun,
    ornament: Option<&ShapedRun>,
    fit: &FitMode,
    outline: &Outline,
) -> bool {
    let held_as = match fit {
        FitMode::Repeat => return false,
        FitMode::Once { .. } => FitMode::Spread,
        other => other.clone(),
    };
    let reach = outline_reach(outline);
    ornament.is_some_and(|ornament| {
        coordinates_hold_apart(reach, run, &held_as) && coordinates_hold_apart(reach, ornament, &held_as)
    })
}

#[cfg(test)]
thread_local! {
    /// Test switch (#362), set by [`far_frames_laid`]: `far_out` draws a
    /// place far out every time it is asked, at `10⁶` or `10⁷`, so that
    /// most seeds lay a frame there, and the structured generator lays only
    /// its frames round an outline, records each far one with sides
    /// ([`FAR_FRAMES_LAID`]) and checks none of them: the twin property's
    /// collection, the generator's choices without the properties the
    /// structured sweep holds.
    pub(crate) static COLLECTING_FAR_FRAMES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The far-out frames with sides the structured generator has laid on
    /// this thread, while a test collects them (#362).
    pub(crate) static FAR_FRAMES_LAID: std::cell::RefCell<Vec<FarFrame>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// The far-out frames with sides the structured generator lays over
/// `seeds`, drawn far out each time it draws an outline, at `10⁶` or `10⁷`
/// ([`COLLECTING_FAR_FRAMES`]), with no property checked (#362): what the
/// twin property holds. An input the generator refuses, as the structured
/// target's would be, is the seed's error.
#[cfg(test)]
pub(crate) fn far_frames_laid(seeds: std::ops::Range<u64>) -> Result<Vec<FarFrame>, String> {
    struct Off;
    impl Drop for Off {
        fn drop(&mut self) {
            COLLECTING_FAR_FRAMES.with(|collecting| collecting.set(false));
            FAR_FRAMES_LAID.with(|laid| laid.borrow_mut().clear());
        }
    }
    FAR_FRAMES_LAID.with(|laid| laid.borrow_mut().clear());
    COLLECTING_FAR_FRAMES.with(|collecting| collecting.set(true));
    let _off = Off;
    for seed in seeds {
        check_generated(&mut Choices::seeded(seed), true, &faces())
            .map_err(|why| format!("seed {seed}: {why}"))?;
    }
    Ok(FAR_FRAMES_LAID.with(|laid| std::mem::take(&mut *laid.borrow_mut())))
}

/// The side ornaments a far-out frame is given where its layout draws none
/// (#313): a box-drawing pair and a dot, whose copies far from the origin
/// read their path many times a cluster (review 5761697746), and two of
/// [`ORNAMENT_GLYPHS`].
pub const FAR_SIDES: [&str; 4] = ["─═", "· ", "-=", "x"];

/// One time in four, a place far from the origin and a size there (#313):
/// a point `10^k` from it along both axes, `k` from 6 to 22 — where an
/// `f32` sets a point to the nearest unit, and on to where it sets an
/// ornament's glyphs apart by bisection that barely moves them (seed
/// 2771) — and a size of 100 to 204,800, an outline's or a path's,
/// ordinary there. `None` on a zero choice, so an input that ends before
/// it draws what it drew.
///
/// A far-out path measures the curve its control points make (ruling
/// B18.1 §6), and a far-out ellipse's outline its perimeter (#356): their
/// tables measure each in its own frame. Until the ellipse's did, it
/// summed its points' rounding as length: from 10⁷ from the origin on,
/// anything from 24% short to more than twice as long, or nothing at
/// all. A frame's room here is the engine's own halves (`frame_room`),
/// which share that table; the table is held to an independent measure by
/// `outline_tests::test_flow_an_ellipses_length_is_its_ellipses_at_every_magnitude`.
pub fn far_out(choices: &mut Choices<'_>) -> Option<(Vec2, f32)> {
    #[cfg(test)]
    let near = COLLECTING_FAR_FRAMES.with(std::cell::Cell::get);
    #[cfg(not(test))]
    let near = false;
    if !choices.one_in(4) && !near {
        return None;
    }
    let power = choices.below(17) as i32;
    // In a test that asks (`COLLECTING_FAR_FRAMES`), at `10⁶` or `10⁷`, where the
    // coordinates hold most frames' glyphs apart (ruling B18.1 §9).
    let power = if near { power % 2 } else { power };
    let at = 10.0_f32.powi(6 + power);
    let size = 100.0 * (1u32 << choices.below(12)) as f32;
    Some((Vec2::splat(at), size))
}

/// A path `length` long from `at` (#313): a line, or a cubic that bends
/// one way and back. As long as `at`'s floats can make it: where `length`
/// is below their spacing, its control points round onto `at` and it is
/// shorter, down to no length at all.
pub(crate) fn far_curve(at: Vec2, length: f32, line: bool) -> Curve {
    if line {
        Curve::Line(at, at + Vec2::new(0.8 * length, 0.6 * length))
    } else {
        Curve::Cubic(
            at,
            at + Vec2::new(0.35 * length, -0.3 * length),
            at + Vec2::new(0.65 * length, 0.3 * length),
            at + Vec2::new(length, 0.0),
        )
    }
}

/// A number: plain, or any `f32` at all.
fn any_f32(choices: &mut Choices<'_>) -> f32 {
    match choices.below(4) {
        0 => 1.0,
        1 => choices.below(2000) as f32 - 1000.0,
        2 => *choices.pick(&[
            0.0,
            -0.0,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            1e30,
            -1e30,
            f32::MIN_POSITIVE,
        ]),
        _ => choices.any_f32(),
    }
}

fn any_vec2(choices: &mut Choices<'_>) -> Vec2 {
    Vec2::new(any_f32(choices), any_f32(choices))
}

/// A fit mode a document can hold: a `Fit` range that passes
/// `check_fit` (the built-in one otherwise), and a filler from the
/// flow's own texts.
fn fit(choices: &mut Choices<'_>, texts: &[String]) -> FitMode {
    match choices.below(4) {
        0 => FitMode::Repeat,
        1 => FitMode::Spread,
        2 => {
            let (min, max) = (any_f32(choices), any_f32(choices));
            match bounds::check_fit(min, max) {
                Ok((min, max)) => FitMode::Fit { min, max },
                Err(_) => FitMode::Fit { min: 0.5, max: 2.0 },
            }
        }
        _ => FitMode::Once {
            filler: (!texts.is_empty() && choices.one_in(2)).then(|| choices.pick(texts).clone()),
        },
    }
}

/// `bytes` names whole characters of `text`.
fn on_boundaries(text: &str, bytes: &std::ops::Range<usize>) -> bool {
    bytes.start <= bytes.end
        && bytes.end <= text.len()
        && text.is_char_boundary(bytes.start)
        && text.is_char_boundary(bytes.end)
}

/// A glyph's span and bytes name a span of `spans` and whole characters
/// of its text, or the filler.
fn names_its_source(
    spans: &[FlowSpan<'_>],
    span: usize,
    bytes: &std::ops::Range<usize>,
) -> Result<(), String> {
    if span == FILLER_SPAN {
        return Ok(());
    }
    let Some(source) = spans.get(span) else {
        return Err(format!("a glyph names span {span} of {}", spans.len()));
    };
    if !on_boundaries(source.text, bytes) {
        return Err(format!(
            "a glyph names bytes {bytes:?} of span {span}, {:?}, which are not whole characters of it",
            source.text
        ));
    }
    Ok(())
}

/// The properties of a shaped run: every glyph names its source, every
/// metric is a number, and the glyphs are the buffer's.
pub fn check_run(spans: &[FlowSpan<'_>], run: &ShapedRun, what: &str) -> Result<(), String> {
    if !run.line_height.is_finite() || run.line_height < 0.0 {
        return Err(format!("{what}: line height {}", run.line_height));
    }
    let laid_out = run.layout_glyphs().count();
    if laid_out != run.glyphs.len() {
        return Err(format!(
            "{what}: {} metrics for {laid_out} laid-out glyphs",
            run.glyphs.len()
        ));
    }
    for glyph in &run.glyphs {
        names_its_source(spans, glyph.span, &glyph.bytes).map_err(|why| format!("{what}: {why}"))?;
        for (name, value) in [
            ("advance", glyph.advance),
            ("size", glyph.size),
            ("x", glyph.x),
            ("ascent", glyph.ascent),
            ("descent", glyph.descent),
        ] {
            if !value.is_finite() {
                return Err(format!("{what}: a glyph's {name} is {value}"));
            }
        }
    }
    if !run.baseline().is_finite() {
        return Err(format!("{what}: the baseline is {}", run.baseline()));
    }
    Ok(())
}

/// The properties of a placement and the run it refers to.
fn check_placed(
    spans: &[FlowSpan<'_>],
    run: &ShapedRun,
    (replaced, placed): (Option<ShapedRun>, PlacedRun),
    whole: bool,
    what: &str,
) -> Result<(), String> {
    let refers_to = match &replaced {
        Some(new) => {
            check_run(spans, new, &format!("{what}: the run placement made"))?;
            new
        }
        None => run,
    };
    check_placement(refers_to, &placed, whole, what)
}

/// [`check_placed`] for a frame laid as `trace` traced it: where its
/// natural length fits (`whole`), a glyph the rasterizer draws nothing
/// for may be left unplaced where its line lays no ink round it — before
/// its line's first ink or past its last, as a line's outer spaces are,
/// or in a line of nothing that draws, which is not laid (#333) — and
/// nowhere else: never between two inks of one line, which places it.
/// `fs` is read only for a glyph that is not placed, and the glyphs
/// beside it.
pub(crate) fn check_frame_placed(
    spans: &[FlowSpan<'_>],
    run: &ShapedRun,
    (replaced, placed): (Option<ShapedRun>, PlacedRun),
    (whole, trace): (bool, &Trace),
    what: &str,
    fs: &mut FontSystemLease,
) -> Result<(), String> {
    let refers_to = match &replaced {
        Some(new) => {
            check_run(spans, new, &format!("{what}: the run placement made"))?;
            new
        }
        None => run,
    };
    check_frame_placement(refers_to, &placed, (whole, trace), what, fs)
}

/// A frame that leaves unplaced a glyph of its run that draws says so
/// (#313, ruling B18.1 §9): its placement is truncated, or its lines were
/// cut apart (ruling R38.1). Held whether its text is owed whole or not —
/// where the coordinates cannot hold its glyphs apart
/// ([`coordinates_hold_apart`]) a frame cuts its line, and that cut is
/// reported, never silent. `placed` is the placement as laid, the run it
/// made in place of `run` with it.
pub(crate) fn frame_reports_its_cut(
    run: &ShapedRun,
    (replaced, placed): &(Option<ShapedRun>, PlacedRun),
    trace: &Trace,
    what: &str,
    fs: &mut FontSystemLease,
) -> Result<(), String> {
    if placed.truncated || !trace.cut_apart.is_empty() {
        return Ok(());
    }
    let refers_to = replaced.as_ref().unwrap_or(run);
    check_frame_placement(refers_to, placed, (true, trace), what, fs)
        .map_err(|why| format!("{why}, and the frame does not say it was cut"))
}

/// [`check_placement`] of a frame's placement, with
/// [`check_frame_placed`]'s excuse.
pub(crate) fn check_frame_placement(
    run: &ShapedRun,
    placed: &PlacedRun,
    (whole, trace): (bool, &Trace),
    what: &str,
    fs: &mut FontSystemLease,
) -> Result<(), String> {
    // Each glyph's traced line, by glyph index.
    let mut line_of: Vec<Option<usize>> = vec![None; run.glyphs.len()];
    for (k, line) in trace.lines.iter().enumerate() {
        let ends = line.glyphs.start.min(placed.glyphs.len())..line.glyphs.end.min(placed.glyphs.len());
        for g in &placed.glyphs[ends] {
            if let Some(slot) = line_of.get_mut(g.glyph as usize) {
                *slot = Some(k);
            }
        }
    }
    let laid: Vec<crate::font::LayoutGlyph> = run.layout_glyphs().cloned().collect();
    let mut known: Vec<Option<bool>> = vec![None; run.glyphs.len()];
    // Whether glyph `k` draws: a space never; else the rasterizer's
    // answer, asked at the sizes the engine asks it at (`fonts::draws_at`:
    // 16 pixels per em, then 256 where nothing is drawn at 16), so that
    // "draws" means here what it means to the engine. Asked directly, not
    // through `fonts::glyph_draws`' cache; at those sizes, not the
    // glyph's own, because an image at a frame's largest size would be
    // thousands of pixels square.
    let mut draws = |k: usize, fs: &mut FontSystemLease| -> bool {
        if run.glyphs[k].blank {
            return false;
        }
        *known[k].get_or_insert_with(|| {
            laid.get(k)
                .is_none_or(|laid| fonts::draws_at(|size| raster_box(fs.fonts(), laid, size).is_some()))
        })
    };
    let order = reading_order(run);
    let n = order.len();
    let mut at_of = vec![0; n];
    for (at, &k) in order.iter().enumerate() {
        at_of[k] = at;
    }
    let mut excused = |k: usize| {
        if draws(k, fs) {
            return false;
        }
        let at = at_of[k];
        let before = (0..at).rev().map(|i| order[i]).find(|&i| draws(i, fs));
        let after = (at + 1..n).map(|i| order[i]).find(|&i| draws(i, fs));
        match (before, after) {
            (Some(a), Some(b)) => line_of[a].is_none() || line_of[a] != line_of[b],
            _ => true,
        }
    };
    check_placement_excusing(run, placed, whole, what, &mut excused)
}

/// `run`'s glyphs in the order a path's text is laid in: as they are
/// drawn, but for a text whose own direction is right to left (ruling
/// B65.1), whose glyphs are taken by where they stand in the text. Read
/// off the shaped lines, and not through the engine's listing.
pub(crate) fn reading_order(run: &ShapedRun) -> Vec<usize> {
    let mut order: Vec<usize> = (0..run.glyphs.len()).collect();
    let mut lines = run.buffer.layout_runs();
    if let Some(line) = lines.next().filter(|line| line.rtl) {
        if run.glyphs.iter().any(|glyph| glyph.letter) {
            let mut starts: Vec<usize> = line.glyphs.iter().map(|glyph| glyph.start).collect();
            starts.reverse();
            order[..starts.len()].sort_by_key(|&k| starts[k]);
        }
    }
    order
}

/// No two of a frame's inks touch (rulings R38.1, R44.2): never overlap
/// wins over never cut, a spent budget included. What its junctions and
/// sides leave unheld is reported in the trace, never silent.
pub(crate) fn apart(trace: &Trace, what: &str) -> Result<(), String> {
    if trace.unheld.overlap {
        return Err(format!("{what}: two inks touch ({:?})", trace.unheld));
    }
    Ok(())
}

/// The run's natural length along a level line, reshaped at `scale`:
/// every glyph as long as the longer of its advance and the line height,
/// no shorter than the step a level walk takes for it, its advance. What
/// a frame's lines are owed against, R27 sizing them on their level spans
/// ([`frame_room`]). Each glyph's advance, and the line height with the
/// run's largest glyph, are scaled by the engine's own `size_factor`
/// (ruling R52.1), so below `MIN_FONT_SIZE_PT` a glyph stops shrinking
/// here as it does there.
pub(crate) fn natural_length_at(run: &ShapedRun, scale: f32) -> f32 {
    let glyphs = || run.glyphs.iter().filter(|g| g.span != FILLER_SPAN);
    let largest = glyphs().map(|g| g.size).fold(0.0_f32, f32::max);
    let height = run.line_height.max(0.0) * size_factor(largest, scale);
    glyphs()
        .map(|g| (g.advance.max(0.0) * size_factor(g.size, scale)).max(height))
        .sum()
}

/// The run's natural length along a path that runs any way, reshaped at
/// `scale` (#313, ruling B18.1 §7), for a text — a run with a letter. Each
/// cluster is as long as the most step the walk takes for it in any
/// direction, so the run is no shorter than any lay of it at no gap along
/// any path. Read from the engine's definition of a cluster's step (ruling
/// R31), not its code: a text's cluster is a box its advance `w` wide and
/// the line height `h` tall, and its step along a unit direction `(dx, dy)`
/// is the box's extent that way, `w·|dx| + h·|dy|`: at most `√(w² + h²)`,
/// along the box's diagonal — the tightest bound that holds every way.
///
/// The longer of the advance and the line height, which a level line
/// steps within, is short of that along a diagonal: "MANDALA" at 4 pt was
/// owed whole along a path 37 long running (0.8, 0.6), and was cut.
/// Advances and the line height are scaled by the engine's own
/// `size_factor` (ruling R52.1), the line height with the run's largest
/// glyph.
///
/// An ornament's length is not the run's alone: round a bend its glyphs
/// are set further on to keep their inks apart, so it is measured with
/// its path ([`ornament_end_along`]).
pub(crate) fn natural_length_any_way(run: &ShapedRun, scale: f32) -> f32 {
    let glyphs = drawn_glyphs(run);
    let largest = glyphs.iter().map(|g| g.size).fold(0.0_f32, f32::max);
    let height = run.line_height.max(0.0) * size_factor(largest, scale);
    glyph_clusters(&glyphs)
        .iter()
        .map(|cluster| cluster_advance(cluster, scale).hypot(height))
        .sum()
}

/// The glyphs of `run` a placement lays: all but a filler's.
fn drawn_glyphs(run: &ShapedRun) -> Vec<&GlyphMetrics> {
    run.glyphs.iter().filter(|g| g.span != FILLER_SPAN).collect()
}

/// `glyphs` in clusters: a cluster begins at each glyph that starts a
/// grapheme, and at the first.
fn glyph_clusters<'g>(glyphs: &[&'g GlyphMetrics]) -> Vec<Vec<&'g GlyphMetrics>> {
    let mut clusters: Vec<Vec<&GlyphMetrics>> = Vec::new();
    for &glyph in glyphs {
        match clusters.last_mut() {
            Some(cluster) if !glyph.grapheme_start => cluster.push(glyph),
            _ => clusters.push(vec![glyph]),
        }
    }
    clusters
}

/// A cluster's advance at `scale`: its glyphs' advances, none below 0,
/// each scaled by the engine's own `size_factor` (ruling R52.1).
fn cluster_advance(cluster: &[&GlyphMetrics], scale: f32) -> f32 {
    cluster
        .iter()
        .map(|g| g.advance.max(0.0) * size_factor(g.size, scale))
        .sum()
}

/// The least scale `fit` lays its run at, where it owes it whole at all:
/// a `Spread` its own, a `Fit` its window's lower end, as the engine
/// shrinks it (no glyph below `MIN_FONT_SIZE_PT`, ruling R52.1).
fn least_scale(fit: &FitMode) -> Option<f32> {
    match fit {
        FitMode::Spread => Some(1.0),
        FitMode::Fit { min, max } => Some(min.min(*max)),
        _ => None,
    }
}

/// The spacing of `f32`s at `magnitude`: from it to the next `f32` above
/// it, which no two `f32`s no further from 0 are further apart than.
/// Infinite past the largest finite `f32`.
pub(crate) fn f32_spacing(magnitude: f32) -> f64 {
    let m = magnitude.abs();
    let next = f32::from_bits(m.to_bits().saturating_add(1));
    if m.is_finite() && next.is_finite() {
        f64::from(next) - f64::from(m)
    } else {
        f64::INFINITY
    }
}

/// How many spacings of `f32` a placement's smallest advance must span
/// for its coordinates to hold its glyphs apart ([`coordinates_hold_apart`]).
pub(crate) const GRAIN_SPACINGS: f64 = 4.0;

/// Whether the coordinates a placement of `run` in `fit` is drawn in can
/// hold its glyphs apart (#313, ruling B18.1 §9): the spacing `u` of `f32`
/// there at most a [`GRAIN_SPACINGS`]th of the run's smallest advance `a`
/// at its least scale. A fact about `f32`, from where the placement is
/// drawn and the run's metrics, scaled by the engine's own `size_factor`
/// (a metric, ruling R52.1); no placement code.
///
/// What the quarter proves: the engine finds each glyph's position from
/// its path in `f32` — the point at a distance along it, rounded where it
/// is found, and that point's offset onto the canvas, rounded again — so a
/// position lies within `u` of where it belongs, each rounding moving it at
/// most half a spacing. Two neighbors an advance `a` apart are then set at
/// least `a − 2u` apart, which `4u ≤ a` keeps at half their advance or
/// more: still apart, and still in their order. It does not prove the line
/// still fits its room — on a grid of spacing `u` a frame's pairwise rule
/// may move each pair up to a spacing on — and that the quarter suffices
/// is shown by the sweeps, not proved: the far sweep and the far frames of
/// the review's sweep (645 owed, none cut; none cut without saying so,
/// review 5905087617). It is conservative: of the frames the review found
/// refused by the grain alone, 525, 420 lay as many glyphs as at the
/// origin — coverage given up, as the sweeps record for open paths
/// (ruling B18.1 §9, as amended). At a coarser grain two
/// neighbors may round onto one point, and a frame cuts its line where its
/// inks cannot be parted (the finding
/// `structured_frame_far_out_its_floats_cannot_part`), while an open path,
/// laid in distance along it and rounded only at the end, stacks them.
/// Neither is a placement this oracle can hold; what is drawn there is the
/// question of the floats so far out (#414).
///
/// `reach` is how far from the origin the placement's path lies, in either
/// coordinate; its glyphs, their inks and a frame's push off its outline
/// lie within two line heights, at the run's largest scale, of the path,
/// so the spacing is read at `reach` and those two line heights.
pub(crate) fn coordinates_hold_apart(reach: f32, run: &ShapedRun, fit: &FitMode) -> bool {
    let Some(least) = least_scale(fit) else {
        return false;
    };
    let most = match fit {
        FitMode::Fit { min, max } => min.max(*max),
        _ => 1.0,
    };
    let glyphs = drawn_glyphs(run);
    let largest = glyphs.iter().map(|g| g.size).fold(0.0_f32, f32::max);
    let height = run.line_height.max(0.0) * size_factor(largest, most);
    let spacing = f32_spacing(reach.abs() + 2.0 * height);
    let smallest = glyph_clusters(&glyphs)
        .iter()
        .map(|cluster| cluster_advance(cluster, least))
        .filter(|&a| a > 0.0)
        .fold(f32::INFINITY, f32::min);
    !smallest.is_finite() || GRAIN_SPACINGS * spacing <= f64::from(smallest)
}

/// How far from the origin `curve` lies: the largest coordinate, either
/// way, of its control points, which hold the curve.
pub(crate) fn curve_reach(curve: &Curve) -> f32 {
    let points: Vec<Vec2> = match *curve {
        Curve::Line(a, b) => vec![a, b],
        Curve::Quadratic(a, c, b) => vec![a, c, b],
        Curve::Cubic(a, c1, c2, b) => vec![a, c1, c2, b],
    };
    points
        .iter()
        .map(|p| p.abs().max_element())
        .fold(0.0_f32, f32::max)
}

/// How far from the origin `outline` lies: the largest coordinate, either
/// way, of the rectangle it is drawn on.
pub(crate) fn outline_reach(outline: &Outline) -> f32 {
    let rect = outline.rect();
    rect.origin
        .abs()
        .max((rect.origin + rect.size).abs())
        .max_element()
}

/// Where a path stands to the longest one placement lays
/// ([`MAX_PATH_LENGTH`], #363, ruling B42.1 §6), by its own length
/// measured here ([`outline_length`], [`chain_length`]).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Limit {
    /// Clearly within it: laid, and owed as any path is.
    Within,
    /// Clearly past it: nothing is laid, and the placement says why.
    Past,
    /// Within [`LIMIT_MARGIN`] of it either way, or not measured — a path
    /// whose own numbers are not finite is no path: only what every
    /// placement owes is held.
    Near,
}

/// How near the limit a path's length, as measured here, is left to the
/// engine's own measure: a thousandth of it. The engine sums a path's
/// stretches from `f32` lengths, and an ellipse from its table, to
/// millionths of what is measured here.
const LIMIT_MARGIN: f64 = 1e-3;

/// Where a path `length` long — at the least and at the most — stands to
/// the limit ([`Limit`]).
pub(crate) fn limit_of(length: Option<(f64, f64)>) -> Limit {
    let limit = f64::from(MAX_PATH_LENGTH);
    match length {
        Some((least, _)) if least > limit * (1.0 + LIMIT_MARGIN) => Limit::Past,
        Some((_, most)) if most < limit * (1.0 - LIMIT_MARGIN) => Limit::Within,
        _ => Limit::Near,
    }
}

/// How long `outline` is round, at the least and at the most, from its
/// own numbers in `f64` and none of the engine's code. `None` where a
/// corner of its rectangle or its center is not finite: it is no outline,
/// and its path keeps what stretches are.
///
/// - A rounded rectangle: its four arcs, a turn of its radius — held to
///   half its shorter side, as the outline holds it — and its sides
///   between them, each as far as its corners lie apart as their floats
///   hold them, less the radius at each end. Far from the origin those
///   floats are coarse, and each of a side's ends may be set a float
///   either way: sixteen of their spacing either side of that.
/// - An ellipse: between 3.6 of its longer radius — less than the octagon
///   through it, the fewest points its table is built on — and a turn of
///   it. Its table is measured from its center, so where it lies does not
///   enter.
pub(crate) fn outline_length(outline: &Outline) -> Option<(f64, f64)> {
    let rect = outline.rect();
    let far = rect.origin + rect.size;
    if ![rect.origin, far, rect.origin + rect.size * 0.5]
        .iter()
        .all(|corner| corner.is_finite())
    {
        return None;
    }
    Some(match outline {
        Outline::RoundedRect { radius, .. } => {
            let most = (0.5 * f64::from(rect.size.x).min(f64::from(rect.size.y))).max(0.0);
            let r = if radius.is_nan() {
                0.0
            } else {
                f64::from(*radius).clamp(0.0, most)
            };
            let across = far.as_dvec2() - rect.origin.as_dvec2();
            let sides = (across.x.abs() - 2.0 * r).abs() + (across.y.abs() - 2.0 * r).abs();
            let round = 2.0 * sides + std::f64::consts::TAU * r;
            let grain = 16.0 * f32_spacing(outline_reach(outline));
            ((round - grain).max(0.0), round + grain)
        }
        Outline::Ellipse { .. } => {
            let longer = 0.5 * f64::from(rect.size.x).abs().max(f64::from(rect.size.y).abs());
            (3.6 * longer, std::f64::consts::TAU * longer * (1.0 + 1e-5))
        }
    })
}

/// How long the chain `curves` is, at the least and at the most, from its
/// control points in `f64` and none of the engine's code: a line's
/// length; a Bézier's between its polyline's ([`polyline_length`]) and
/// its control polygon's, which is what the engine counts it by. `None`
/// where a control point is not finite.
pub(crate) fn chain_length(curves: &[Curve]) -> Option<(f64, f64)> {
    let mut length = (0.0, 0.0);
    for curve in curves {
        let points: Vec<Vec2> = match *curve {
            Curve::Line(a, b) => vec![a, b],
            Curve::Quadratic(a, c, b) => vec![a, c, b],
            Curve::Cubic(a, c1, c2, b) => vec![a, c1, c2, b],
        };
        if !points.iter().all(|point| point.is_finite()) {
            return None;
        }
        let polygon: f64 = points
            .windows(2)
            .map(|leg| (leg[1].as_dvec2() - leg[0].as_dvec2()).length())
            .sum();
        length.0 += polyline_length(curve, 256).min(polygon);
        length.1 += polygon;
    }
    Some(length)
}

thread_local! {
    /// Test counter (#363): the placements [`held_to_the_limit`] has held
    /// on this thread whose path was clearly within the limit, and clearly
    /// past it, so that a sweep can show it draws both.
    pub(crate) static HELD_TO_THE_LIMIT: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

/// How a placement is laid, for [`has_a_glyph_to_lay`].
#[derive(Clone, Copy)]
pub(crate) enum Laid<'a> {
    /// Round a closed outline, as a frame in its fit or as a ring.
    Round(&'a FitMode, &'a RingLayout),
    /// Along an open path, in its fit.
    Along(&'a FitMode),
    /// As whole glyphs along an open path (`place_pitched`).
    Pitched,
}

/// Whether a placement of `run`, laid as `laid` says, has a glyph to lay
/// (#363), and so something to lose to a path too long to lay: the one
/// rule for every kind of placement, read here from the run and the
/// layout alone. A whole-glyph pattern lays only its inks; any other
/// placement any glyph of its run; besides, a `Once` along an open path
/// fills the path with its filler past a text of nothing, and a
/// directional ring lays its vertical text and its corners whatever its
/// spans — each where it is not empty. A frame lays its filler and its sides only beside its text.
pub(crate) fn has_a_glyph_to_lay(run: &ShapedRun, laid: Laid<'_>) -> bool {
    match laid {
        Laid::Pitched => run.glyphs.iter().any(|glyph| !glyph.blank && glyph.ink.is_some()),
        Laid::Along(fit) => {
            !run.glyphs.is_empty()
                || matches!(fit, FitMode::Once { filler: Some(filler) } if !filler.is_empty())
        }
        Laid::Round(fit, layout) => {
            let glyphs = &layout.directional;
            let directional = glyphs
                .vertical
                .as_deref()
                .is_some_and(|vertical| !vertical.is_empty())
                || glyphs
                    .corners
                    .as_ref()
                    .is_some_and(|corners| corners.iter().any(|corner| !corner.is_empty()));
            !run.glyphs.is_empty() || (matches!(fit, FitMode::Repeat) && directional)
        }
    }
}

/// What a placement owes the longest path placement lays (#363, ruling
/// B42.1 §6), its path standing to it as `limit` says: along a path
/// clearly past it nothing is laid, and the placement says why, by name
/// (`RingLoss::TooLong`, with [`PlacedRun::truncated`]) — where it
/// `reports`, having a glyph to lay ([`has_a_glyph_to_lay`]), and else
/// says nothing, as a placement of nothing anywhere; along one clearly
/// within it, it does not say so; and wherever it says so, nothing is
/// laid and it is cut.
pub(crate) fn held_to_the_limit(
    limit: Limit,
    placed: &PlacedRun,
    trace: &Trace,
    reports: bool,
    what: &str,
) -> Result<(), String> {
    let says = trace.ring == Some(RingLoss::TooLong);
    if says && !(placed.glyphs.is_empty() && placed.truncated) {
        return Err(format!(
            "{what}: a placement that says its path is too long laid {} glyphs, truncated {}",
            placed.glyphs.len(),
            placed.truncated
        ));
    }
    HELD_TO_THE_LIMIT.with(|held| {
        let (within, past) = held.get();
        held.set((
            within + usize::from(limit == Limit::Within),
            past + usize::from(limit == Limit::Past),
        ));
    });
    match limit {
        Limit::Past if !placed.glyphs.is_empty() => Err(format!(
            "{what}: {} glyphs laid along a path longer than placement lays",
            placed.glyphs.len()
        )),
        Limit::Past if reports && !says => Err(format!(
            "{what}: nothing laid along a path longer than placement lays, and the placement does not say why (truncated {}, {:?})",
            placed.truncated, trace.ring
        )),
        _ if says && !reports => Err(format!(
            "{what}: a placement with no glyph to lay says its path is too long"
        )),
        Limit::Within if says => Err(format!(
            "{what}: a placement along a path within what placement lays says it is too long"
        )),
        _ => Ok(()),
    }
}

/// The pieces [`curvature_bound`] splits a curve into, each bounded on
/// its own.
const CURVATURE_PIECES: usize = 64;

/// A bound on the curvature of `curve` everywhere along it, from its
/// control points alone in `f64` (#313, ruling B18.1 §7): infinite where
/// its velocity may vanish — a cusp, or a curve whose control points
/// coincide at an end, such as the cubic `(a, a, a, b)`, which stops there
/// without turning back. Such a curve is never owed an ornament whole:
/// coverage given up, not soundness. A line's is 0.
///
/// The curve is split by de Casteljau's construction into
/// [`CURVATURE_PIECES`] pieces, each a Bézier of the same degree `n` on
/// its own control points. On a piece, the velocity is `n` times a Bézier
/// on the differences `d` of its control points, so it lies in their
/// convex hull scaled by `n`, and its length is at least `n` times that
/// hull's distance from 0; the acceleration is `n(n−1)` times a Bézier on
/// the differences `e` of `d`, at most `n(n−1)·max|e|` long. Curvature is
/// `|B′ × B″| / |B′|³ ≤ |B″| / |B′|²`, so on the piece at most
/// `(n−1)·max|e| / (n·dist²)`. No engine code: the engine evaluates the
/// Bernstein form in `f32`.
pub(crate) fn curvature_bound(curve: &Curve) -> f64 {
    let (start, rest): (Vec2, Vec<Vec2>) = match *curve {
        Curve::Line(..) => return 0.0,
        Curve::Quadratic(a, c, b) => (a, vec![c, b]),
        Curve::Cubic(a, c1, c2, b) => (a, vec![c1, c2, b]),
    };
    let mut controls = vec![DVec2::ZERO];
    controls.extend(rest.iter().map(|p| p.as_dvec2() - start.as_dvec2()));
    let n = (controls.len() - 1) as f64;
    let mut most = 0.0_f64;
    for k in 0..CURVATURE_PIECES {
        let piece = bezier_piece(
            &controls,
            k as f64 / CURVATURE_PIECES as f64,
            (k + 1) as f64 / CURVATURE_PIECES as f64,
        );
        let d: Vec<DVec2> = piece.windows(2).map(|w| w[1] - w[0]).collect();
        let e: Vec<DVec2> = d.windows(2).map(|w| w[1] - w[0]).collect();
        let dist = hull_distance(&d);
        let turn = e.iter().map(|v| v.length()).fold(0.0_f64, f64::max);
        let bound = if turn == 0.0 {
            0.0
        } else if dist > 0.0 {
            (n - 1.0) * turn / (n * dist * dist)
        } else {
            f64::INFINITY
        };
        most = most.max(bound);
    }
    most
}

/// The control points of the piece of the Bézier on `controls` from
/// parameter `from` to `to`, by de Casteljau's construction: split at `to`,
/// keep the part before it, then split that at `from / to`, keep the part
/// after.
fn bezier_piece(controls: &[DVec2], from: f64, to: f64) -> Vec<DVec2> {
    let split = |points: &[DVec2], t: f64| -> (Vec<DVec2>, Vec<DVec2>) {
        let mut before = Vec::with_capacity(points.len());
        let mut after = Vec::with_capacity(points.len());
        let mut row = points.to_vec();
        while !row.is_empty() {
            before.push(row[0]);
            after.push(row[row.len() - 1]);
            row = row.windows(2).map(|w| w[0] + (w[1] - w[0]) * t).collect();
        }
        after.reverse();
        (before, after)
    };
    let (head, _) = split(controls, to);
    if to <= 0.0 {
        return head;
    }
    split(&head, from / to).1
}

/// The distance from the origin to the convex hull of `points` (two or
/// three of them): 0 where the hull holds it.
fn hull_distance(points: &[DVec2]) -> f64 {
    let segment = |a: DVec2, b: DVec2| {
        let ab = b - a;
        let t = if ab.length_squared() > 0.0 {
            (-a.dot(ab) / ab.length_squared()).clamp(0.0, 1.0)
        } else {
            0.0
        };
        (a + ab * t).length()
    };
    match points {
        [a] => a.length(),
        [a, b] => segment(*a, *b),
        [a, b, c] => {
            let side = |p: DVec2, q: DVec2| p.perp_dot(q);
            let (s1, s2, s3) = (side(*a, *b), side(*b, *c), side(*c, *a));
            let inside = (s1 >= 0.0 && s2 >= 0.0 && s3 >= 0.0) || (s1 <= 0.0 && s2 <= 0.0 && s3 <= 0.0);
            if inside {
                0.0
            } else {
                segment(*a, *b).min(segment(*b, *c)).min(segment(*c, *a))
            }
        }
        _ => 0.0,
    }
}

/// The most distance along a path whose curvature is at most `kappa` that
/// an ornament run reshaped at `scale` can take, laid at no gap from the
/// path's start (#313, ruling B18.1 §7): an upper bound on where its walk
/// ends, or `None` where the bound needs a stretch of the path longer
/// than its bend allows (below). From the engine's definition of an
/// ornament's walk (ruling R31), not its code:
///
/// - An inked cluster's step is its ink box's extent along the chord plus
///   its side bearings, at most `max(0, w − iw + √(iw² + ih²))` for advance
///   `w` and ink `iw × ih`; it is set at its natural center, its lead `x₀`
///   and half that extent into its step.
/// - A glyph after an ink, owed `g` — the last ink's right bearing, the
///   spaces between, and its own lead — more than `INK_TOLERANCE`, is moved
///   on until its ink box, set square to the canvas, is `g` from the last
///   one's. Two boxes whose half sizes sum to `r` are at least `g` apart
///   once their centers are `R = |r| + g` apart, so the engine aims at a
///   distance of at most `R`, and walks on in strides of at most
///   `S = max(R, the ink's larger side)` to find one past it.
/// - On a curve of curvature at most `κ`, the chord across an arc of
///   length `ℓ ≤ π/κ` is at least `(2/κ)·sin(κℓ/2)`, the circle's (Schur's
///   comparison theorem). So every point between `L = (2/κ)·asin(κR/2)`
///   and `π/κ` along from the last center lies at least `R` from it, and the
///   engine's center lies at most `max(Q, L + S)` on from the last, where
///   `Q` is how far on its natural center can be. That holds while the
///   window `W = max(Q, L) + S` lies within `π/κ` of arc (and `κR < 2`):
///   the precondition. Where it fails, `None`, and the run is not owed
///   whole.
/// - The engine's distances along are its table's, sums of chords between
///   samples no more than `spacing` apart along the arc (`ArcPath::open`'s
///   contract), so a distance is never more than the arc it spans — which
///   is what the chord bound above needs — and an arc spanning a table
///   distance `d` is at most `ρ·(d + 2·spacing)`: the segments it touches,
///   each at most `ρ` times its chord, `ρ = x / sin x` for
///   `x = κ·spacing/2` (the circle's, by the same theorem). So the
///   precondition is read as `ρ·(W + 2·spacing) ≤ π/κ`, with
///   `x < π/2`.
///
/// So the bound is each cluster's step and move summed, which the bend
/// lengthens only through `L ≥ R`. A space steps its advance, and adds it
/// to what the next ink is owed.
pub(crate) fn ornament_end_along(run: &ShapedRun, scale: f32, kappa: f64, spacing: f64) -> Option<f64> {
    let tolerance = f64::from(INK_TOLERANCE);
    // How much longer than the table's distance the arc it spans may be.
    let half_turn = 0.5 * kappa * spacing;
    if half_turn >= std::f64::consts::FRAC_PI_2 {
        return None;
    }
    let rho = if half_turn > 0.0 {
        half_turn / half_turn.sin()
    } else {
        1.0
    };
    let glyphs = drawn_glyphs(run);
    // Where the walk is, at most, after the clusters so far; how far past
    // the last ink's center that is; and that ink's center, half size and
    // what the next ink is owed.
    let mut after = 0.0_f64;
    let mut past = 0.0_f64;
    let mut last: Option<(f64, DVec2)> = None;
    let mut owed = 0.0_f64;
    for cluster in glyph_clusters(&glyphs) {
        let advance = f64::from(cluster_advance(&cluster, scale));
        let ink = if cluster[0].blank {
            None
        } else {
            cluster_ink_at(&cluster, scale)
        };
        let Some((min, max)) = ink else {
            after += advance.max(0.0);
            past += advance.max(0.0);
            owed += advance;
            continue;
        };
        let size = max - min;
        let (lead, diag) = (min.x, size.length());
        let step = (advance - size.x + diag).max(0.0);
        let gap = owed + lead;
        let center = match last {
            Some((at, half)) if gap > tolerance => {
                let reach = (half + size * 0.5).length() + gap;
                let stride = reach.max(size.max_element());
                let natural = past + lead + 0.5 * diag;
                let along = if kappa == 0.0 {
                    reach
                } else if kappa * reach < 2.0 {
                    2.0 / kappa * (0.5 * kappa * reach).asin()
                } else {
                    return None;
                };
                let window = along.max(natural) + stride;
                if kappa > 0.0 && rho * (window + 2.0 * spacing) > std::f64::consts::PI / kappa {
                    return None;
                }
                at + natural.max(along + stride)
            }
            _ => after + lead + 0.5 * diag,
        };
        after = center - lead + step;
        past = -lead + step;
        last = Some((center, size * 0.5));
        owed = advance - max.x;
    }
    Some(after)
}

/// A cluster's ink as one box at `scale`, `(min, max)` in its box's
/// coordinates — `x` from its left edge, `y` from the baseline: each
/// glyph's ink, its pen's distance into the cluster with it, scaled by
/// the engine's own `size_factor` (ruling R52.1). `None` where no glyph
/// has ink.
fn cluster_ink_at(cluster: &[&GlyphMetrics], scale: f32) -> Option<(DVec2, DVec2)> {
    let left = cluster.iter().map(|g| g.x).fold(f32::INFINITY, f32::min);
    cluster
        .iter()
        .filter_map(|g| {
            let f = f64::from(size_factor(g.size, scale));
            let pen = DVec2::new(f64::from(g.x - left) * f, 0.0);
            g.ink
                .map(|ink| (pen + ink.min.as_dvec2() * f, pen + ink.max.as_dvec2() * f))
        })
        .reduce(|(a, b), (c, d)| (a.min(c), b.max(d)))
}

/// Whether `fit` along `curve` owes the whole run (#313, ruling B18.1 §7):
/// its natural length at its least scale within the curve's room — a
/// text's by [`natural_length_any_way`], an ornament's by
/// [`ornament_end_along`], with the curve's [`curvature_bound`].
pub(crate) fn owes_whole_along(run: &ShapedRun, fit: &FitMode, curve: &Curve) -> bool {
    let Some(least) = least_scale(fit) else {
        return false;
    };
    let room = f64::from(curve_room(curve));
    if !room.is_finite() {
        return false;
    }
    if is_ornament(run) {
        // The table's samples are at most a quarter of the run's line
        // height apart, and never nearer than `MIN_TABLE_SPACING`
        // (`table_spacing`'s contract): the coarser of the two bounds it.
        let spacing = f64::from((0.25 * run.line_height).max(MIN_TABLE_SPACING));
        ornament_end_along(run, least, curvature_bound(curve), spacing).is_some_and(|end| end <= room)
    } else {
        owes_whole_any_way(run, fit, room as f32)
    }
}

/// Whether `run` is an ornament's: no letter or digit in it, as the
/// engine reads one (ruling R31).
pub(crate) fn is_ornament(run: &ShapedRun) -> bool {
    !run.glyphs.iter().any(|g| g.letter)
}

/// Whether `fit` on a path of room `room` owes the whole run: a `Spread` or
/// `Fit` whose natural length fits — for `Fit` at its least scale, as the
/// engine shrinks it, no glyph below `MIN_FONT_SIZE_PT` (ruling R52.1) —
/// places every cluster, and cuts nothing. Owed of every path whose room is
/// finite, as far from the origin as an `f32` reaches: a glyph's step lost
/// below an `f32`'s precision there moves it nowhere, but it is placed.
pub(crate) fn owes_whole(run: &ShapedRun, fit: &FitMode, room: f32) -> bool {
    owes_whole_by(run, fit, room, natural_length_at)
}

/// [`owes_whole`] for a text along a path that runs any way, of room
/// `room`: its natural length [`natural_length_any_way`] (ruling B18.1
/// §7). Never an ornament's, whose length is its path's too
/// ([`owes_whole_along`]).
pub(crate) fn owes_whole_any_way(run: &ShapedRun, fit: &FitMode, room: f32) -> bool {
    !is_ornament(run) && owes_whole_by(run, fit, room, natural_length_any_way)
}

/// [`owes_whole`], the run's natural length at a scale by `length`.
fn owes_whole_by(run: &ShapedRun, fit: &FitMode, room: f32, length: fn(&ShapedRun, f32) -> f32) -> bool {
    let least = match fit {
        FitMode::Spread => 1.0,
        FitMode::Fit { min, .. } => *min,
        _ => return false,
    };
    let length = length(run, least);
    room.is_finite() && length.is_finite() && length <= room
}

/// The room a curve gives a run: its length, measured on a polyline
/// through it at 256 even steps of its parameter ([`polyline_length`]),
/// which is no longer than it. Found as `Curve::point` found it, in `f32`
/// from coordinates as large as where the curve is, a line from
/// `(1e15, 1e15)` to itself, whose `a·(1−t) + b·t` rounds to a
/// neighboring float at each sample, measured 1.29e10 of chords and owed
/// a run whole along a path of no length (the finding
/// `structured_curve_far_out_line_its_floats_cannot_part`).
pub(crate) fn curve_room(curve: &Curve) -> f32 {
    polyline_length(curve, 256) as f32
}

/// The length of the polyline through `curve` at `t = i / count` for `i`
/// from 0 to `count`, each `t` the `f32` an arc-length table steps by
/// (`i as f32 / count as f32`): the oracle a curve's length is held to
/// (#313, ruling B18.1 §6). Independent of the engine's arithmetic: no
/// `ArcPath`, no `Curve::point`, and points found by de Casteljau's
/// construction — repeated midpoint interpolation — where the engine
/// evaluates the Bernstein form. Found in `f64` from the control points'
/// offsets from the curve's start, each the difference of two `f32`s,
/// which `f64` holds exactly while their exponents are within 29 of one
/// another; so far from the origin it measures the curve those control
/// points make, not the rounding of its coordinates, and a curve whose
/// control points coincide measures exactly 0. Summed in `f64`, so a
/// curve longer than `√f32::MAX` measures what it is.
pub(crate) fn polyline_length(curve: &Curve, count: usize) -> f64 {
    let (start, rest): (Vec2, Vec<Vec2>) = match *curve {
        Curve::Line(a, b) => (a, vec![b]),
        Curve::Quadratic(a, c, b) => (a, vec![c, b]),
        Curve::Cubic(a, c1, c2, b) => (a, vec![c1, c2, b]),
    };
    let mut controls = vec![DVec2::ZERO];
    controls.extend(rest.iter().map(|p| p.as_dvec2() - start.as_dvec2()));
    let point = |t: f64| {
        let mut row = controls.clone();
        while row.len() > 1 {
            row = row
                .windows(2)
                .map(|pair| pair[0] + (pair[1] - pair[0]) * t)
                .collect();
        }
        row[0]
    };
    let count = count.max(1);
    let t = |i: usize| f64::from(i as f32 / count as f32);
    (0..count).map(|i| (point(t(i + 1)) - point(t(i))).length()).sum()
}

/// The room a frame round `outline` gives a run: the narrower of the
/// level spans R27 sizes its two lines against, which each half of the
/// outline holds, so that the whole run fits one line there.
fn frame_room(outline: &Outline) -> f32 {
    frame_halves(outline, MIN_TABLE_SPACING)
        .iter()
        .map(|(path, span)| path.at(span.end).0.x - path.at(span.start).0.x)
        .fold(f32::INFINITY, f32::min)
}

/// Every placed glyph is finite, names a glyph of `run`, and there are
/// at most [`MAX_PLACED_GLYPHS`]. With `whole` — a `Spread` or `Fit`
/// whose natural length fits its path (`owes_whole`) — nothing is cut:
/// every glyph of the run that draws (not a space, not a filler's) is
/// placed, and the placement is not truncated. A gap solved past every
/// `f32` that the walk then cut silently is caught here.
pub fn check_placement(run: &ShapedRun, placed: &PlacedRun, whole: bool, what: &str) -> Result<(), String> {
    check_placement_excusing(run, placed, whole, what, &mut |_| false)
}

/// [`check_placement`], a glyph that is not a space nor a filler's left
/// unplaced where `excused` says it may be.
fn check_placement_excusing(
    run: &ShapedRun,
    placed: &PlacedRun,
    whole: bool,
    what: &str,
    excused: &mut dyn FnMut(usize) -> bool,
) -> Result<(), String> {
    if whole {
        if placed.truncated {
            return Err(format!("{what}: its natural length fits, and it was cut"));
        }
        let mut drawn: Vec<bool> = vec![false; run.glyphs.len()];
        for glyph in &placed.glyphs {
            if let Some(seen) = drawn.get_mut(glyph.glyph as usize) {
                *seen = true;
            }
        }
        if let Some(missing) = (0..run.glyphs.len()).find(|&k| {
            let g = &run.glyphs[k];
            !drawn[k] && !g.blank && g.span != FILLER_SPAN && !excused(k)
        }) {
            return Err(format!(
                "{what}: its natural length fits, and glyph {missing} was not placed"
            ));
        }
    }
    if placed.glyphs.len() > MAX_PLACED_GLYPHS {
        return Err(format!("{what}: {} glyphs placed", placed.glyphs.len()));
    }
    for glyph in &placed.glyphs {
        if !glyph.pos.is_finite() {
            return Err(format!("{what}: a glyph placed at {}", glyph.pos));
        }
        if glyph.glyph as usize >= run.glyphs.len() {
            return Err(format!(
                "{what}: placed glyph {} of {}",
                glyph.glyph,
                run.glyphs.len()
            ));
        }
    }
    Ok(())
}

/// The properties of a shaped box: a finite, non-negative size at least
/// the usable minimum, and one source per laid-out glyph.
pub fn check_box(spans: &[FlowSpan<'_>], shaped: &ShapedBox, min: Option<Vec2>) -> Result<(), String> {
    let size = shaped.size;
    if !size.is_finite() || size.x < 0.0 || size.y < 0.0 {
        return Err(format!("a box of size {size}"));
    }
    if let Some(min) = min {
        for (axis, asked, got) in [("x", min.x, size.x), ("y", min.y, size.y)] {
            if asked.is_finite() && asked > got {
                return Err(format!(
                    "a box {got} on {axis}, below the minimum {asked} asked for"
                ));
            }
        }
    }
    let laid_out: usize = shaped.buffer.layout_runs().map(|run| run.glyphs.len()).sum();
    if laid_out != shaped.glyph_spans.len() {
        return Err(format!(
            "{} glyph sources for {laid_out} laid-out glyphs",
            shaped.glyph_spans.len()
        ));
    }
    for (span, bytes) in &shaped.glyph_spans {
        names_its_source(spans, *span, bytes).map_err(|why| format!("a box: {why}"))?;
    }
    Ok(())
}

/// The cluster `glyph` was shaped from, as text of its line.
fn cluster(line: &str, glyph: &crate::font::LayoutGlyph) -> String {
    line.get(glyph.start..glyph.end).unwrap_or_default().to_string()
}

/// Ruling R30's property: every glyph of a span pinned to a compiled
/// family is drawn in one of that family's compiled faces, unless its
/// cluster holds a character none of them has (which cosmic-text draws
/// in a fallback face, as it must). `glyphs` are the laid-out glyphs,
/// each with its face, the span its cluster starts in, and the cluster
/// as cosmic-text shaped it (the bytes of its line, which may run on
/// into the next span); a filler glyph ([`FILLER_SPAN`]) is not a
/// span's and is not checked. `Err` names the first glyph drawn in
/// another face.
///
/// Without the weight resolved within the family
/// ([`PinnedFamily::weight_for`](crate::font::fonts::PinnedFamily::weight_for)),
/// a span at a weight its family lacks is drawn in another face that has
/// that weight: the default face, whose axis covers every weight (#228),
/// so this property catches it on every machine.
pub fn shapes_in_pinned_faces(
    spans: &[FlowSpan<'_>],
    glyphs: impl IntoIterator<Item = (cosmic_text::fontdb::ID, usize, String)>,
    fs: &mut crate::font::FontSystem,
) -> Result<(), String> {
    let pins: Vec<Option<crate::font::fonts::PinnedFamily>> = spans
        .iter()
        .map(|span| crate::flow::shape::font_pin(fs, &span.style.font))
        .collect();
    for (face, span, text) in glyphs {
        let Some(Some(pin)) = pins.get(span) else {
            continue;
        };
        if pin.faces.contains(&face) {
            continue;
        }
        let held = |ch: char| {
            // cosmic-text shapes a tab as a space.
            let ch = if ch == '\t' { ' ' } else { ch };
            pin.faces.iter().any(|&id| {
                fs.get_font(id, cosmic_text::fontdb::Weight(400))
                    .is_some_and(|font| font.as_swash().charmap().map(ch) != 0)
            })
        };
        if !text.is_empty() && text.chars().all(held) {
            let family = fs.db().face(face).map(|info| info.post_script_name.clone());
            return Err(format!(
                "span {span} ({:?}) is pinned to {:?} (weights {:?}), and its cluster {text:?}, which the family holds, was drawn in {family:?}",
                spans[span],
                pin.name, pin.weights
            ));
        }
    }
    Ok(())
}
