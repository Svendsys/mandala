// SPDX-License-Identifier: MPL-2.0

//! Whole glyphs between two ends (#296, rule 5): a pattern along an open
//! path — a connector's or a link's `repeat` ornament — laid as a
//! whole number of glyphs, its slack spread evenly over every gap,
//! the two at its ends included.
//!
//! A `repeat` walk ([`place_on_open`](crate::flow::place_on_open)) lays
//! its pattern from the start and cuts the last copy where the path
//! ends, so the gap at the far end is whatever the cut leaves, and at the
//! near end whatever the path's start leaves. Between two frames that
//! reads as a connector stopping short of one and running into the
//! other. Here each glyph's ink is a box of its own, and the gaps are
//! measured between boxes:
//!
//! - **The gaps are the pattern's own, ink to ink**, whichever way the
//!   path runs: two consecutive inks are as far apart, box to box, as the
//!   font sets them on a line — the first's right bearing, every space's
//!   advance between them, the second's left bearing — plus `spacing` for
//!   each step. Each ink is placed where its box lies that far from the
//!   one before it, so a wide glyph such as `~` steps further along a level
//!   stretch than down a steep one, and the gaps read even round a bend.
//!   Two inks that touch in a plain row, as two `─` do, keep a beat instead
//!   (ruling B52.5): as far from center to center as in the row, whichever
//!   way the path runs, but never nearer than where they touch
//!   ([`kept_gap`]). So `─` is a line along a level path and a ladder up a
//!   steep one.
//! - **The count is whole.** As many inks as bring every gap nearest its
//!   natural one — a pattern whose inks touch in a row, and which is asked
//!   no spacing, none looser than it (`unbroken`), so that a line shows no
//!   gap — and the difference spread over them all: each gap, the
//!   ends' too, grows or shrinks by the same amount, the slack. It is
//!   solved for, so the inks fill the path from end gap to end gap
//!   (**What the slack is solved to**, below).
//! - **The ends are measured.** The gap from the first ink to the boxes
//!   at the start ([`PathEnd::inks`], a frame's inks or a node's box) is
//!   the end gap, the mean of the pattern's natural gaps plus the slack:
//!   the path starts where its end sits, and where the boxes lie further
//!   back or further on than the path's start, the glyph moves back or on
//!   to keep the gap — back at most until its middle stands at
//!   [`PathEnd::stop`], along the path's first direction. Likewise at the
//!   far end. An end held out
//!   ([`PathEnd::hold`]) keeps its first ink that far out instead. Where
//!   the pattern's inks touch, an end's gap has air on top: none where the
//!   path leaves along the inks' own reading direction and so meets the
//!   boxes, up to half of the beat it is laid at where it leaves across it
//!   ([`Track::stand_off`], #421). The inks are as many as with none: a
//!   short path presses them together for it, and drops none.
//!   A line's cap is placed first, by the same rule ([`place_caps`]), and
//!   is then what the body ends at: one glyph more of it
//!   ([`PathEnd::joined`]).
//!
//! Nothing is reversed: an ornament has no reading direction (ruling
//! R29).
//!
//! **What the slack is solved to** (#358). The inks laid at one slack are
//! not a smooth function of it: every ink is set at a float of the canvas,
//! and refined to its gap a fixed number of times, so where the path bends
//! the last ink moves in jumps as the slack grows, now and then back; at a
//! corner it may pass a stretch at which its gap is the same all along.
//! So the slack that sets the last ink at its end gap need not be a float,
//! nor be at all, and halving a bracket of slacks round it closes on a
//! jump. There the inks are laid between the two lays the bracket closed
//! on, the one whose last ink falls short of its end gap and the one whose
//! last passes it: every ink the same share of the way from where the one
//! sets it to where the other does, the share at which the last meets its
//! end gap. Of the two counts nearest, one whose slack was not solved so
//! gives way to the other, where that was solved and lays more evenly.
//!
//! **What a lay says of itself** (#358). Whatever stopped its solve, the
//! lay is measured as it lies, each end gap and each gap between two inks,
//! as it is kept, and either
//!
//! - each end gap is the slack's to [`SLACK_TOLERANCE`] and
//!   [`END_TOLERANCE`] together, 0.0011 of a point ([`end_within`]) — but
//!   where the end's `stop` or `hold` holds its ink, the gap being no less
//!   there — and each gap between two inks to [`EVEN_WITHIN`], a hundredth
//!   of a point; each of the three being two float steps of the largest
//!   position the gap is read from, where those are wider ([`resolved`]):
//!   of the boxes, and of the places along the path, which round an outline
//!   are counted from where it starts, so that a short side of a very long
//!   one is read no nearer than the whole ([`Track::magnitude`]); or
//! - it says that it is uneven (`Pitched::uneven`), and its placement's
//!   trace that it is (`RingLoss::Uneven`). It is laid all the same, the
//!   most even of the lays found.
//!
//! It says so too where its gaps are kept but the path between two of its
//! inks is longer than a gap takes ([`MOST_STRIDES`], #410): round a loop
//! too tight to hold one, which it passes.
//!
//! An end's place is searched for past its refinements ([`end_place`]), so
//! an end gap is off only where that spends its rounds or the slack is not
//! solved: where there is no place for one, as between two holds that
//! together are longer than the path. A gap between two inks is refined a
//! fixed number of times ([`REFINE`]), and searched for in the same way,
//! on from the ink before, where that leaves it more than half a point off
//! ([`SEARCH_PAST`], #410): where a path folds back on itself. Off by less,
//! it is left: more than a hundredth round a tight bend, tenths of a point
//! at a sharp corner.
//!
//! An ink that does not go on from the one before it is not counted: a
//! lay never grows by inks standing on one point (#410).

use std::cell::Cell;

use glam::Vec2;

use crate::flow::curve::Curve;
use crate::flow::leftward;
use crate::flow::outline::Rect;
use crate::flow::path::ArcPath;
use crate::flow::place::halves::{resolved, BOXES_A_STEP};
use crate::flow::place::ring::{ring_glyphs, steps_of, RingLoss, RingWork, GLYPHS_A_STEP};
use crate::flow::place::{
    cluster_ink, clusters_of, corner_distance, kept_gap, signed_gap, too_long_to_lay, Cluster, PlacedGlyph,
    PlacedRun, Trace, INK_TOLERANCE, MAX_PLACED_GLYPHS, MIN_TABLE_SPACING,
};
use crate::flow::shape::{Ink, ShapedRun};

/// How many times an ink's place is refined from its first guess, along
/// the secant of its gap. Fixed, so that a place moves smoothly with the
/// gap asked of it, and the whole run's reach with the slack: what the
/// slack is solved by. On a straight stretch the first guess is exact.
pub(crate) const REFINE: usize = 4;

/// The most rounds the slack is solved in. Each round moves it by what
/// the run fell short by over its gaps, which is exact on a straight path,
/// so a round or two settles it. A round that leaves the slack where it
/// was stops it, as does a bracket closed to adjacent floats; and on a
/// path whose float steps are wider than the pattern's gaps, a round the
/// lay does not answer ([`STALLED`]), the third at the latest (#333).
///
/// A round moves the slack by an equal share of the miss for each gap.
/// Near a bend the last ink moves by less than that asks, or by more, and
/// such rounds close in slowly, or to and fro between two slacks; so in
/// their second half they step by what the last two moved the ink by where
/// the shares would not close the miss in time, and halve the bracket where
/// a share leads back across it (#358).
pub(crate) const SLACK_ROUNDS: usize = 16;

/// The most of its bracket a round of the slack's second half
/// ([`SLACK_ROUNDS`]) steps across: a step further on leads back to about
/// the slack at the bracket's other end, tried already.
const MOST_OF_BRACKET: f32 = 0.875;

/// The most measures of its gap the search for an end ink's place takes
/// where [`REFINE`] refinements do not find it ([`end_place`]).
pub(crate) const END_ROUNDS: usize = 32;

/// How near the gap asked of it, in points, an end ink's place is found, at
/// the least ([`resolved`] against the positions it is measured between):
/// a tenth of what the slack is solved to ([`SLACK_TOLERANCE`]), which is
/// measured from there.
const END_TOLERANCE: f32 = 1e-4;

/// How far, in points, a gap between two inks of a lay may be from the one
/// its slack makes it for the lay to be even, at the least, as
/// [`END_TOLERANCE`] is: past it the lay says that it is uneven
/// ([`Pitched::uneven`]). A hundredth of a point is what a gap's own
/// refinement ([`REFINE`]) leaves round an ordinary bend, and no one sees.
const EVEN_WITHIN: f32 = 1e-2;

/// How far, in points, a gap between two inks may be from the one asked of
/// it once its place is refined ([`REFINE`]), at the least: past it the
/// place is searched for on from the ink before ([`end_place`], #410). A
/// place off by less, as round a bend, is left where it is.
const SEARCH_PAST: f32 = 0.5;

/// The most path a gap between two inks takes, in strides: how far on the
/// next ink sits where the path runs straight. A path that turns back on
/// itself between the two takes three at most, one on to where it turns,
/// one back to the first ink and one on past it. Longer than that, the path
/// winds between them with no ink on it, as round a loop tighter than the
/// gap, and the lay says that it is uneven, whatever its gaps (#410).
const MOST_STRIDES: f32 = 3.0;

/// How near its end gap, in points, the slack lays the last ink, at the
/// least: what a round is solved to, but where the path's positions are
/// wider apart than this ([`resolved`]).
const SLACK_TOLERANCE: f32 = 1e-3;

/// How far from the slack's, in points, an end gap of an even lay may be,
/// the positions it is read from as large as `at`: what the slack leaves
/// the last ink short by ([`SLACK_TOLERANCE`]) and what the search leaves
/// its place ([`END_TOLERANCE`]), each at the least [`resolved`] of `at` —
/// one after the other, so that a solved lay far along a long path is not
/// called uneven for the rounding of the two.
fn end_within(at: f32) -> f32 {
    resolved(SLACK_TOLERANCE, at) + resolved(END_TOLERANCE, at)
}

/// The least share of what a round's move of the slack asks of the lay —
/// that move over each of its gaps — that the lay must move by for the
/// solve to go on: below it, the lay does not answer the slack (#333). On
/// a straight path it moves by all of it.
const STALLED: f32 = 1e-3;

/// The most strides a bracketed solve ([`Track::bracketed`]) takes out
/// from its first guess, each twice the last, to bracket the place it
/// seeks: the first a point, or on a longer track as much more as the last
/// takes to reach as far as the track is long ([`bisect`], #366).
pub(crate) const BRACKET_STRIDES: usize = 32;

/// The rounds a bracketed solve bisects its bracket in: to a 2³²nd of its
/// longest stride, finer than an `f32` tells two places that far along.
pub(crate) const BRACKET_ROUNDS: usize = 32;

/// The place at which `gap`, growing with the place, is `want`, along a
/// track `length` long: bracketed from `guess` in strides doubling from a
/// point ([`BRACKET_STRIDES`]), then bisected [`BRACKET_ROUNDS`] times.
/// The first stride is as much longer than a point as the last must be to
/// reach a whole length from `guess`, which a point's 32nd doubling does
/// on any track up to 2³¹ long.
///
/// Where no stride brackets it — a gap wider than the track's turns let
/// two inks lie apart, for which it has no place — it is the end of the
/// strides, past the track's own end by more than its length: a lay with
/// such an ink passes its end gap by as much, and is never one the slack
/// is solved to ([`pitch`]).
///
/// Cost: at most `2 + BRACKET_STRIDES + BRACKET_ROUNDS` calls of `gap`.
fn bisect(gap: &dyn Fn(f32) -> f32, want: f32, guess: f32, length: f32) -> f32 {
    let below = |t: f32| gap(t) < want;
    let (mut lo, mut hi) = (guess, guess);
    let mut stride = (length / (1_u64 << (BRACKET_STRIDES - 1)) as f32).max(1.0);
    let up = below(guess);
    let mut bracketed = false;
    for _ in 0..BRACKET_STRIDES {
        let next = if up { guess + stride } else { guess - stride };
        bracketed = below(next) != up;
        if up {
            hi = next;
        } else {
            lo = next;
        }
        if bracketed {
            break;
        }
        (lo, hi) = (next, next);
        stride *= 2.0;
    }
    if !bracketed {
        return hi;
    }
    for _ in 0..BRACKET_ROUNDS {
        let mid = lo.midpoint(hi);
        if mid <= lo || mid >= hi {
            break;
        }
        if below(mid) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    hi
}

/// The place nearest an end, from `limit` on, at which `gap` — an end
/// ink's to the boxes beside the end — is `want`, to `tolerance`: found
/// from outside, `start` being where the ink clears an end with nothing
/// beside it, so that the ink never lies through what it is held off. Or
/// the first place on from `start`, where one ink stands, at which the
/// next is `want` from it: `start` is then the limit too, and there is
/// nothing to come back from ([`pitch`]).
///
/// From outside, back toward the end until the gap is less than `want` or
/// the ink is at its limit, which then holds it. The gap changes by no more
/// than the ink moves, so a step of its excess passes nothing; a step is as
/// far as the gap's last change says the place is, but no more than `ink`,
/// the ink's own least extent, past that. Where the gap is less at `start`
/// already, as beside a path that turns back along its end, on from it in
/// doubling strides until it is not. Between a place short of the gap and
/// one that keeps it, by the secant, and halved where a round of that
/// leaves more than half.
///
/// At most [`END_ROUNDS`] measures of `gap`. Where they run out, the
/// nearest place found that keeps the gap or more; what it misses by is
/// measured on the lay ([`Pitched::uneven`]).
fn end_place(gap: &dyn Fn(f32) -> f32, want: f32, start: f32, limit: f32, ink: f32, tolerance: f32) -> f32 {
    let mut rounds = END_ROUNDS;
    let mut miss = |s: f32| {
        rounds = rounds.saturating_sub(1);
        (gap(s) - want, rounds > 0)
    };
    let mut out = start.max(limit);
    let (mut over, mut more) = miss(out);
    // The nearest place short of the gap, and by how much.
    let mut short: Option<(f32, f32)> = None;
    let mut stride = (-over).max(tolerance);
    while over < 0.0 && more {
        short = Some((out, over));
        out += stride;
        stride *= 2.0;
        (over, more) = miss(out);
    }
    let mut slope = 1.0_f32;
    while short.is_none() && more && over > tolerance && out > limit {
        let next = (out - (over / slope).min(over + ink)).max(limit);
        let (at, left) = miss(next);
        more = left;
        if at < 0.0 {
            short = Some((next, at));
        } else {
            slope = ((over - at) / (out - next)).clamp(1e-3, 1.0);
            (out, over) = (next, at);
        }
    }
    let Some((mut lo, mut under)) = short else {
        return out;
    };
    let mut halve = false;
    while more && over > tolerance {
        let width = out - lo;
        let secant = lo + width * (under / (under - over));
        let mid = if halve { lo.midpoint(out) } else { secant };
        let mid = if mid > lo && mid < out {
            mid
        } else {
            lo.midpoint(out)
        };
        if mid <= lo || mid >= out {
            break;
        }
        let (at, left) = miss(mid);
        more = left;
        if at < 0.0 {
            (lo, under) = (mid, at);
        } else {
            (out, over) = (mid, at);
        }
        halve = out - lo > 0.5 * width;
    }
    out
}

/// What the last [`place_pitched`] on this thread solved its slack to,
/// for the count of inks it laid. Test-only: what holds the solve's stops
/// (#333).
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Solved {
    /// The count of inks laid.
    pub count: usize,
    /// The slack they were laid at.
    pub slack: f32,
    /// How far the last ink fell short there of where its end gap puts
    /// it.
    pub missed: f32,
    /// How many of the count's rounds moved the slack and the lay did not
    /// answer ([`STALLED`]), on any path: the solve stops at the first of
    /// them only on a path whose float steps are wider than the pattern's
    /// gaps.
    pub unanswered: usize,
    /// Whether they were laid between two lays, no slack tried being one
    /// that lays them (see the module docs).
    pub between: bool,
    /// Whether the lay says it is uneven ([`Pitched::uneven`]).
    pub uneven: bool,
    /// Whether its slack was solved ([`Settled::solved`]).
    pub solved: bool,
    /// How far its gap furthest from the one the slack makes it is off.
    pub off: f32,
}

#[cfg(test)]
thread_local! {
    /// The last [`place_pitched`]'s [`Solved`] on this thread.
    pub(crate) static SOLVED: std::cell::Cell<Option<Solved>> = const { std::cell::Cell::new(None) };
    /// The most rounds whose lay did not answer their move ([`STALLED`])
    /// any one solve of a count's slack took on this thread on a path
    /// whose float steps are wider than the pattern's end gap: one, where
    /// the floats cannot resolve its gaps and the solve stops at the first
    /// such round (#333). Test-only: what holds that stop.
    pub(crate) static MOST_UNRESOLVED_UNANSWERED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// What a [`place_pitched`] placement keeps its glyphs clear of at one
/// end of its path.
#[derive(Clone, Copy, Debug)]
pub struct PathEnd<'a> {
    /// The boxes the end's glyph is held a gap from, on the canvas: a
    /// frame's inks, or the node's box. Empty, the end is not measured:
    /// its gap is laid from the path's end. Of more than a thousand, the
    /// glyph's place is found among those nearest the path's end.
    pub inks: &'a [Rect],
    /// How near the path's end the end glyph's center may come to keep its
    /// gap, along the path's direction there, in from its end and below `0`
    /// out past it: where the path crosses the line through the middles of a
    /// frame's ring's largest beads, so that over a hole in the ring the
    /// glyph stands in it as one more of them and never goes through (#386,
    /// rulings V1-B49.2 and V1-B49.3). `None` beside no ring: its ink then
    /// comes no nearer than the path's end.
    pub stop: Option<f32>,
    /// How far from the path's end the end glyph's ink is held at the
    /// least, its center along the path, whatever its gap: where the paths
    /// that leave one point clear each other (#296). Read as `0` when not
    /// positive.
    pub hold: f32,
    /// Whether what it keeps clear of is its own line's cap, which the line
    /// runs up to as to one glyph more of itself (ruling V1-B49.5): marks
    /// that show no gap along a row ([`unbroken`]) then stand off it by what
    /// shows between two of them on the way the path runs, not by the half
    /// of a step they stand off a border.
    pub joined: bool,
}

impl PathEnd<'_> {
    /// The nearest the path's end the center of an end glyph whose ink
    /// reaches `reach` along the path may come, its `hold` aside.
    fn limit(&self, reach: f32) -> f32 {
        self.stop.unwrap_or(reach)
    }
}

/// The width of the widest of `marks` and the height of the tallest, `0`
/// of none. O(the marks).
pub(super) fn largest(marks: &[Mark]) -> Vec2 {
    marks.iter().map(Mark::size).fold(Vec2::ZERO, Vec2::max)
}

/// One inked cluster of the pattern: which cluster, its ink in its box's
/// coordinates (`x` from the box's left edge, `y` from the baseline), and
/// the natural gap from its ink to the next inked cluster's.
#[derive(Clone, Debug)]
pub(super) struct Mark {
    pub(super) cluster: usize,
    pub(super) ink: Ink,
    pub(super) gap: f32,
    /// What of the gap is a plain row's, with no spacing, where a lay
    /// keeps two that touch there to a beat ([`kept_gap`]): infinite where
    /// it keeps every gap box to box.
    pub(super) row: f32,
}

impl Mark {
    /// Its ink's size.
    pub(super) fn size(&self) -> Vec2 {
        self.ink.max - self.ink.min
    }
}

/// The gap between two canvas boxes, signed ([`signed_gap`]):
/// continuous, and growing as they move apart.
pub(super) fn gap_between(a: &Rect, b: &Rect) -> f32 {
    signed_gap((b.origin - a.max()).max(a.origin - b.max()))
}

/// The pattern's inked clusters, in order, each with the natural gap
/// from its ink to the next one's round the pattern as the font sets
/// them on a line: its right bearing, the advances of the clusters
/// before the next ink, that ink's left bearing, and `spacing` for each
/// step between them. Below 0 where the font sets two inks overlapping,
/// as a box-drawing face's overhang does; `0` where a gap is not finite.
/// Empty for a run with no ink.
pub(super) fn natural_marks(run: &ShapedRun, clusters: &[Cluster], spacing: f32) -> Vec<Mark> {
    let spacing = if spacing.is_finite() {
        spacing.max(0.0)
    } else {
        0.0
    };
    let mut marks: Vec<Mark> = clusters
        .iter()
        .enumerate()
        .filter(|(_, c)| !c.blank)
        .filter_map(|(k, c)| {
            cluster_ink(&run.glyphs, c, |_| 1.0).map(|ink| Mark {
                cluster: k,
                ink,
                gap: 0.0,
                row: f32::INFINITY,
            })
        })
        .collect();
    let count = marks.len();
    for j in 0..count {
        let (here, next) = (&marks[j], &marks[(j + 1) % count]);
        let steps = (next.cluster + clusters.len() - here.cluster - 1) % clusters.len() + 1;
        let between: f32 = (1..steps)
            .map(|d| clusters[(here.cluster + d) % clusters.len()].advance)
            .sum();
        let gap = clusters[here.cluster].advance - here.ink.max.x
            + between
            + next.ink.min.x
            + spacing * steps as f32;
        marks[j].gap = if gap.is_finite() { gap } else { 0.0 };
    }
    marks
}

/// The mean of `marks`' gaps: the gap a lay sets at each of its ends, and
/// a pattern's own; two inks a connector's pattern laps ([`Mark::row`])
/// count as no gap. Their sum over their count, in `f32`; gaps that sum
/// past the largest `f32` have no `f32` sum, and are summed in `f64`.
pub(super) fn mean_gap(marks: &[Mark]) -> f32 {
    let gaps = || {
        marks
            .iter()
            .map(|m| if m.row.is_finite() { m.gap.max(0.0) } else { m.gap })
    };
    let sum = gaps().sum::<f32>();
    if sum.is_finite() {
        sum / marks.len() as f32
    } else {
        (gaps().map(f64::from).sum::<f64>() / marks.len() as f64) as f32
    }
}

/// [`natural_marks`], two that touch in a plain row told by the gap it
/// leaves them: what a connector's pattern is laid by.
fn marks_of(run: &ShapedRun, clusters: &[Cluster], spacing: f32) -> Vec<Mark> {
    let mut marks = natural_marks(run, clusters, spacing);
    for (mark, plain) in marks.iter_mut().zip(natural_marks(run, clusters, 0.0)) {
        mark.row = plain.gap;
    }
    marks
}

/// Whether a lay of `marks` shows no gap where a plain row shows none
/// (ruling B52.5): two of them touch there, with nothing asked between
/// them. It is then drawn nearer than a row sets it, never further apart.
fn unbroken(marks: &[Mark]) -> bool {
    marks.iter().any(|m| m.row <= INK_TOLERANCE && m.gap <= m.row)
}

/// A pattern's own gap and size, as [`place_pitched`] lays it: the mean
/// of its natural gaps between inks, and the largest extent, across and
/// down, of any of its inks. `None` for a run with no ink, which
/// [`place_pitched`] does not lay. What the paths leaving one side of a
/// node are fanned by (#296).
///
/// Cost: O(clusters).
pub fn pattern_gap(run: &ShapedRun, spacing: f32) -> Option<(f32, Vec2)> {
    let clusters = clusters_of(&run.glyphs, 0..run.glyphs.len());
    let marks = marks_of(run, &clusters, spacing);
    if marks.is_empty() {
        return None;
    }
    let gap = mean_gap(&marks);
    let size = marks.iter().map(Mark::size).fold(Vec2::ZERO, Vec2::max);
    Some((gap, size))
}

/// What a pitched lay ([`pitch`]) sets its inks along: a path from `0`
/// to its length, run on past either end, and where an ink set at a
/// point of it is centered.
pub(super) trait Track {
    /// Its length.
    fn length(&self) -> f32;
    /// The point `s` along it and the way it runs there; past either end,
    /// as the track runs on.
    fn at(&self, s: f32) -> (Vec2, Vec2);
    /// Where an ink of `size` set at `s` is centered.
    fn center(&self, s: f32, size: Vec2) -> Vec2;
    /// The way it runs at its start, and at its end.
    fn ends(&self) -> (Vec2, Vec2);
    /// Of half a beat, the share by which touching marks stand off what
    /// lies at an end the track runs along `dir` at (#421, [`stand_off`]):
    /// none, unless it says otherwise.
    fn stand_off(&self, _dir: Vec2) -> f32 {
        0.0
    }
    /// How large its positions are, what a tolerance on them is resolved
    /// against ([`resolved`]).
    fn magnitude(&self) -> f32;
    /// The gap between two inks' boxes `a` and `b`, `b` the further on,
    /// as the lay measures and keeps it — between two of its inks, and
    /// to what lies at either end: signed, less than 0 by how much they
    /// overlap, and growing as `b` moves on. Box to box ([`gap_between`])
    /// unless the track says otherwise.
    fn gap(&self, a: &Rect, b: &Rect) -> f32 {
        gap_between(a, b)
    }
    /// Whether the lay holds no gap looser than its natural one: of the
    /// two counts nearest, the one whose slack is not above 0, its inks
    /// pressed together rather than parted. Otherwise the one whose slack
    /// is nearest 0.
    fn tight(&self) -> bool {
        false
    }
    /// Whether an ink's place is found by bisection, its gap bracketed
    /// round its first guess ([`BRACKET_STRIDES`], [`BRACKET_ROUNDS`]),
    /// rather than refined [`REFINE`] times along the secant: for a track
    /// whose gaps grow with the place all along it, where the secant,
    /// round a bend that slows the gap's growth, can step back past where
    /// it began.
    fn bracketed(&self) -> bool {
        false
    }
    /// How far from the center of an ink of `size` its box's edge lies
    /// along `dir`, the way the track runs at an end: how far the ink
    /// reaches past where it is set, which an end with nothing beside it
    /// keeps short of the end. Box to box, where `dir` leaves the box.
    fn reach(&self, size: Vec2, dir: Vec2) -> f32 {
        let half = size * 0.5;
        let along = |h: f32, d: f32| {
            if d.abs() > 1e-6 {
                h / d.abs()
            } else {
                f32::INFINITY
            }
        };
        along(half.x, dir.x)
            .min(along(half.y, dir.y))
            .min(half.max_element())
    }
}

/// An open path: run on straight past either end, along its first and
/// last directions; an ink centered on it.
struct Open {
    arc: ArcPath,
    length: f32,
    start_dir: Vec2,
    end_dir: Vec2,
    /// The gaps between two boxes measured along it ([`Track::gap`]),
    /// each a unit of a placement's work past its path's reads (#313).
    gaps: Cell<usize>,
}

impl Open {
    /// `path`, its tables sampled `spacing` apart, at the least
    /// [`MIN_TABLE_SPACING`]; `None` for one of no length, or too long to
    /// lay along. Cost: its tables.
    fn along(path: &[Curve], spacing: f32) -> Option<Self> {
        let arc = ArcPath::open(path, spacing.max(MIN_TABLE_SPACING));
        let length = arc.length();
        if arc.too_long() || length.is_nan() || length <= 0.0 {
            return None;
        }
        Some(Self::of(arc, path))
    }

    /// `arc`, opened from `path`. O(1).
    fn of(arc: ArcPath, path: &[Curve]) -> Self {
        let direction = |curve: Option<&Curve>, t: f32| {
            curve
                .map_or(Vec2::X, |c| c.derivative(t))
                .try_normalize()
                .unwrap_or(Vec2::X)
        };
        Open {
            length: arc.length(),
            arc,
            start_dir: direction(path.first(), 0.0),
            end_dir: direction(path.last(), 1.0),
            gaps: Cell::new(0),
        }
    }
}

impl Track for Open {
    fn length(&self) -> f32 {
        self.length
    }

    /// The steeper it runs, up to half steep: a stroke across the way it
    /// runs would lie on the border as part of it.
    fn stand_off(&self, dir: Vec2) -> f32 {
        (2.0 * dir.y.abs()).min(1.0)
    }

    fn at(&self, s: f32) -> (Vec2, Vec2) {
        if s < 0.0 {
            (self.arc.at(0.0).0 + self.start_dir * s, self.start_dir)
        } else if s > self.length {
            (
                self.arc.at(self.length).0 + self.end_dir * (s - self.length),
                self.end_dir,
            )
        } else {
            self.arc.at(s)
        }
    }

    fn center(&self, s: f32, _size: Vec2) -> Vec2 {
        self.at(s).0
    }

    fn ends(&self) -> (Vec2, Vec2) {
        (self.start_dir, self.end_dir)
    }

    fn magnitude(&self) -> f32 {
        self.length
    }

    fn gap(&self, a: &Rect, b: &Rect) -> f32 {
        self.gaps.set(self.gaps.get().saturating_add(1));
        gap_between(a, b)
    }
}

/// What a [`pitch`] laid: the places its inks are set at along its
/// track, in order, ink `k` the pattern's mark `k` round it; whether
/// it was held to its cap; and whether its gaps are uneven or it passes a
/// loop, which its caller reports.
pub(super) struct Pitched {
    pub(super) centers: Vec<f32>,
    pub(super) truncated: bool,
    /// Whether an end gap of it, or a gap between two of its inks, is not
    /// what its slack makes it, to what each is held to (see the module
    /// docs).
    pub(super) uneven: bool,
}

/// A count of inks laid at one slack ([`pitch`]).
struct Lay {
    slack: f32,
    /// How far the last ink falls short of where its end gap puts it:
    /// less than 0 where it passes it.
    missed: f32,
    centers: Vec<f32>,
}

/// How far from `low`, whose last ink falls short of its end gap, to
/// `high`, whose last ink passes it, the last ink meets it, their last
/// inks' misses taken to grow evenly between them: from 0, `low`, where
/// a miss is not finite, to 1.
fn share(low: &Lay, high: &Lay) -> f64 {
    let (short, past) = (f64::from(low.missed), f64::from(high.missed));
    let share = short / (short - past);
    if share.is_finite() {
        share.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// The slack `part` of the way from `low`'s to `high`'s.
fn slack_between(low: &Lay, high: &Lay, part: f64) -> f32 {
    let (a, b) = (f64::from(low.slack), f64::from(high.slack));
    (a + (b - a) * part) as f32
}

/// How far a lay's gaps are from those its slack makes them ([`pitch`]).
#[derive(Clone, Copy)]
struct Off {
    /// The furthest of those between two inks.
    between: f32,
    /// The further of the two end gaps, none of it where the end's limit
    /// holds its ink.
    end: f32,
}

impl Off {
    /// The furthest of all of them.
    fn most(self) -> f32 {
        self.between.max(self.end)
    }
}

/// A count of inks as [`pitch`] would lay it at the end.
struct Settled {
    lay: Lay,
    /// How far off its gaps are; infinitely, where no slack was tried.
    off: Off,
    /// Whether every gap of it is the slack's, to what each is held to.
    even: bool,
    /// Whether its slack was solved: its last ink keeps its end gap, and
    /// its inks lie as evenly as a lay at its slack does. A lay may be
    /// solved and uneven, its inks' own places refined short of their gaps
    /// ([`REFINE`]).
    solved: bool,
}

/// What the slack of one count of inks was solved to ([`pitch`]).
enum Solve {
    /// The lay whose last ink keeps its end gap to the tolerance.
    Met(Lay),
    /// No slack tried laid it so: the lays the bracket of slacks closed
    /// on, the first's last ink short of its end gap and the second's past
    /// it.
    Between(Lay, Lay),
    /// Every slack tried fell short, the last of them the nearest.
    Under(Lay),
    /// None was tried, the budget spent: the slack to lay it at.
    Untried(f32),
}

impl Solve {
    /// The slack it was solved to.
    fn slack(&self) -> f32 {
        match self {
            Solve::Met(lay) | Solve::Under(lay) => lay.slack,
            Solve::Between(low, high) => slack_between(low, high, share(low, high)),
            Solve::Untried(slack) => *slack,
        }
    }
}

/// Place `run` along the open `path` as whole glyphs, evenly gapped from
/// end to end (see the module docs): the pattern's inked clusters
/// repeated in order, each ink placed where its box lies its natural gap
/// plus the slack from the one before it, box to box; as many as bring
/// the slack nearest 0, and the slack solved for so that both end gaps,
/// measured to `ends`, are the mean natural gap plus the slack too.
/// `spacing` is added to every natural gap, as a `repeat` walk adds it;
/// one that is not finite or not positive adds nothing.
///
/// A run with no ink — text, or only spaces — has no pitch, and is
/// placed empty: [`place_on_open`](crate::flow::place_on_open) lays it.
/// So is a path that is not finite, and one too short to hold one ink
/// with no gap at all. A path longer than placement lays
/// ([`MAX_PATH_LENGTH`](crate::flow::MAX_PATH_LENGTH)) is placed empty
/// too, and that is a loss: the placement is `truncated`. Never more than
/// [`MAX_PLACED_GLYPHS`] glyphs; a placement held to it is `truncated`,
/// its gaps spread over the inks it holds.
///
/// Both end gaps are the slack's to 0.0011 of a point, and every gap
/// between two inks to a hundredth, or to the float steps of the canvas
/// where those are wider; a placement that is not laid so is laid as evenly
/// as was found (see the module docs, #358). That it is uneven only its
/// trace says, which the crate alone reads: the [`PlacedRun`] returned does
/// not.
///
/// Cost: O(clusters) to read the pattern; O(inks) path lookups to count
/// the inks, and as many again for each of a few rounds of the slack for
/// each of the two counts nearest, each ink a few gap measures where the
/// path bends; O(`ends`' boxes) once or twice, and per end measure up to a
/// thousand of them. Allocates the placement, one scratch vector of
/// positions, and a copy of the boxes of an end beside more than those.
pub fn place_pitched(
    run: &ShapedRun,
    path: &(impl AsRef<[Curve]> + ?Sized),
    spacing: f32,
    ends: [PathEnd<'_>; 2],
) -> PlacedRun {
    place_pitched_capped(run, path, spacing, ends, MAX_PLACED_GLYPHS, None)
}

/// The most path reads a pitched lay along an open path ([`pitch`]'s
/// `next_at`) takes an ink (#313): its box, the way the path runs there
/// and at its first guess, and a box for each measure of its gap: of two
/// solves, each a first one and [`REFINE`] refinements, between them and
/// after them one of what they found, and the search's ([`END_ROUNDS`]);
/// and of one that did not go on, the way the path runs there, to tell
/// whether it is counted.
const INK_READS: usize = 3 + 2 * (1 + REFINE) + 2 + END_ROUNDS + 1;

/// The most gaps between two boxes ([`Track::gap`]) a pitched lay
/// measures an ink: those of its measures ([`INK_READS`]) that are between
/// boxes, all but one solve's, which is by the beat.
const INK_GAPS: usize = 1 + REFINE + 2 + END_ROUNDS;

/// The most path reads, and the gaps to each of an end's boxes, an end
/// ink's place takes ([`pitch`]'s `first_at` and `last_at`): its gap's
/// first measure and its refinements, the gap at the end's limit, and,
/// where those do not find it, the search's ([`end_place`]), a box each.
const END_MEASURES: usize = 2 + REFINE + END_ROUNDS;

/// The lays of a pitched placement held back for whenever its count or
/// its slack asks whether it may go on (#313), as a directional ring's
/// runs are: the two counts its slack is solved for each begin with a lay
/// the budget is not asked about, a round of the slack is one more, and
/// what is laid at the end one more: a lay at a slack none was tried at,
/// or the measures of what was — of a lay between two, of those two, and
/// of the other count's — four at the most, a read and a gap an ink each,
/// and each end's boxes once, which is less than a lay
/// ([`INK_READS`], [`INK_GAPS`], [`END_MEASURES`]).
const LAYS_HELD: usize = 4;

/// The most boxes of an end its ink's place is searched among (#410): of
/// an end beside more, as a frame of tens of thousands of glyphs is, the
/// [`nearest_boxes`]. A place takes up to [`END_MEASURES`] measures of
/// each, and there is a place for each ink of the pattern and two for each
/// round of the slack: beside every box of such a frame, a budget is spent
/// before the first ink.
const NEAR_BOXES: usize = 1024;

/// The [`NEAR_BOXES`] boxes of `end` nearest `on`, where its path ends,
/// and the others; `None` for an end beside no more than those, which is
/// searched among all.
///
/// Cost: O(`end`'s boxes), a gap measured to each; allocates both.
fn nearest_boxes(end: &PathEnd<'_>, on: Vec2) -> Option<[Vec<Rect>; 2]> {
    if end.inks.len() <= NEAR_BOXES {
        return None;
    }
    let point = Rect::new(on, Vec2::ZERO);
    let mut boxes: Vec<(f32, Rect)> = end.inks.iter().map(|b| (gap_between(b, &point), *b)).collect();
    boxes.select_nth_unstable_by(NEAR_BOXES, |a, b| a.0.total_cmp(&b.0));
    let (near, others) = boxes.split_at(NEAR_BOXES);
    Some([near, others].map(|boxes| boxes.iter().map(|b| b.1).collect()))
}

/// The glyph steps `gaps` gaps between two boxes count (#313): as many as
/// a touch check's sweep weighs, [`BOXES_A_STEP`] to a step.
fn gap_steps(gaps: usize) -> usize {
    gaps.div_ceil(BOXES_A_STEP)
}

/// The glyph steps a pitched lay of `inks` inks along an open path takes
/// at most (#313), its ends each beside at most `boxes` boxes: its path's
/// reads ([`INK_READS`] an ink, and [`END_MEASURES`] an end) and its gaps
/// measured ([`INK_GAPS`] an ink, and [`END_MEASURES`] an end's boxes).
fn lay_steps(inks: usize, boxes: usize) -> usize {
    let reads = inks.saturating_mul(INK_READS).saturating_add(2 * END_MEASURES);
    let gaps = inks
        .saturating_mul(INK_GAPS)
        .saturating_add((2 * END_MEASURES).saturating_mul(boxes));
    steps_of(reads).saturating_add(gap_steps(gaps))
}

/// The glyph steps a pitched placement of a pattern of `marks` inks takes
/// before it first asks its budget (#313): where each ink would sit as
/// the last, and where the first sits, each an end's place
/// ([`END_MEASURES`] reads and gaps to each of `boxes` boxes).
fn setup_steps(marks: usize, boxes: usize) -> usize {
    let places = marks.saturating_add(1).saturating_mul(END_MEASURES);
    steps_of(places).saturating_add(gap_steps(places.saturating_mul(boxes.max(1))))
}

/// [`place_pitched`], laying at most `cap` glyphs, filling `trace` with
/// its work (#313).
///
/// **Its budget.** A pitched placement is budgeted as a `repeat` ring is
/// ([`RingWork`]; rulings B17.1a, B17.2a): by the glyphs it will lay, the
/// path's length over one round of the pattern's pitch — each ink's least
/// extent and its gap, so that a path that runs steep is not estimated
/// short — rounded up, times a round's glyphs, at most `cap`. Its work is
/// its path's reads ([`READS_A_STEP`](super::ring::READS_A_STEP) to a
/// step), the glyphs it places, and the gaps between boxes it measures
/// ([`gap_steps`]). Before it lays anything it asks whether it can afford
/// where its inks would end ([`setup_steps`]) and [`LAYS_HELD`] lays of
/// one ink; and [`pitch`] asks before each ink it counts and each round
/// of its slack whether it can afford [`LAYS_HELD`] lays of one ink more
/// ([`lay_steps`]), and the glyphs of the inks it would then hold, which
/// are counted as they are placed. A placement its budget stops is laid
/// at the count and the slack found so far, or, stopped before its first
/// ink, laid empty, and it is short ([`RingLoss::Short`]) — as is one its
/// cap holds. One whose gaps are not all what its slack makes them is
/// uneven ([`RingLoss::Uneven`]).
///
/// Of an end beside more than [`NEAR_BOXES`] boxes it asks for the
/// [`nearest_boxes`], and searches among those alone, so that what it
/// holds back does not grow with the others (#410). Once laid, the end's
/// ink is measured to the others too, once: where one of them is nearer,
/// the placement is uneven.
///
/// So it takes no more than its budget, but for what it counts before
/// it first reads it: its own setup and its path's table, as a ring's
/// ([`ring_overshoot`](super::ring::ring_overshoot)) — none of it past the
/// budget of any real placement, which is at least
/// [`TRACK_BUDGET`](super::halves::TRACK_BUDGET).
pub(crate) fn place_pitched_capped(
    run: &ShapedRun,
    path: &(impl AsRef<[Curve]> + ?Sized),
    spacing: f32,
    ends: [PathEnd<'_>; 2],
    cap: usize,
    trace: Option<&mut Trace>,
) -> PlacedRun {
    let clusters = clusters_of(&run.glyphs, 0..run.glyphs.len());
    let marks = marks_of(run, &clusters, spacing);
    if marks.is_empty() {
        return PlacedRun::default();
    }
    let arc = ArcPath::open(path, (0.25 * run.line_height).max(MIN_TABLE_SPACING));
    if arc.too_long() {
        return too_long_to_lay(trace, arc.table_samples());
    }
    let length = arc.length();
    if length <= 0.0 {
        return PlacedRun::default();
    }
    // Its budget, scaled by the glyphs a round of its pattern's pitch along
    // the path holds (#313).
    let cap = cap.min(MAX_PLACED_GLYPHS);
    let round: usize = marks.iter().map(|m| clusters[m.cluster].glyphs.len()).sum();
    let pitch_of: f64 = marks
        .iter()
        .map(|m| f64::from(m.size().min_element()) + f64::from(m.gap.max(0.0)))
        .sum();
    let estimate = ring_glyphs(round, pitch_of, length, cap);
    let work = RingWork::new(&arc, round, false, run.line_height, estimate, cap);
    let (budget, glyphs, _) = work.budget();
    let track = Open::of(arc, path.as_ref());
    let boxes = ends.map(|e| e.inks.len().min(NEAR_BOXES));
    let boxes = boxes[0].max(boxes[1]);
    // The boxes of the ends beside more than are searched among: each
    // measured once to tell the nearest, and once more when it is laid.
    let many: usize = ends
        .iter()
        .map(|e| e.inks.len())
        .filter(|&n| n > NEAR_BOXES)
        .sum();
    // The gaps measured so far, counted as they are asked about.
    let counted = Cell::new(0usize);
    let spent = || {
        let gaps = track.gaps.get();
        work.took(gap_steps(gaps) - gap_steps(counted.get()));
        counted.set(gaps);
        work.spent(&track.arc)
    };
    let stopped = Cell::new(false);
    // In a test, what the last read of its budget that let it go on found
    // spent and held back for.
    #[cfg(test)]
    let allowed: Cell<Option<usize>> = Cell::new(None);
    let affords = |held: usize| {
        let now = spent();
        let ok = now.saturating_add(held) < budget;
        if !ok {
            stopped.set(true);
        }
        #[cfg(test)]
        if ok {
            allowed.set(Some(now.saturating_add(held)));
        }
        ok
    };
    // The least slack: no gap below 0, an end's among them. An end's gap
    // is the pattern's mean ([`pitch`]), which as an `f32` sum over the
    // count can read a float under the least of equal gaps. Marks that are
    // drawn nearer than a row sets them ([`unbroken`]) go at the least one
    // on another.
    let floor = if unbroken(&marks) {
        -marks.iter().map(|m| m.size().x).fold(f32::INFINITY, f32::min)
    } else {
        -marks
            .iter()
            .map(|m| m.gap.max(0.0))
            .fold(mean_gap(&marks), f32::min)
    };
    // The most inks a placement holds: whole clusters, within the cap.
    let widest = marks
        .iter()
        .map(|m| clusters[m.cluster].glyphs.len())
        .max()
        .unwrap_or(1);
    let inks_cap = cap / widest.max(1);
    // The lays held back for with `inks` inks in hand, and the glyphs of
    // one ink more placed once the lay is done, counted then.
    let held = |inks: usize| {
        let inks = inks.saturating_add(1);
        LAYS_HELD
            .saturating_mul(lay_steps(inks, boxes))
            .saturating_add(inks.saturating_mul(widest).div_ceil(GLYPHS_A_STEP))
            .saturating_add(gap_steps(many))
    };
    let go = |inks: usize| affords(held(inks));
    let setup = setup_steps(marks.len(), boxes).saturating_add(gap_steps(many));
    let pitched = if affords(setup.saturating_add(held(0))) {
        let split = [0, 1].map(|at| nearest_boxes(&ends[at], track.at([0.0, length][at]).0));
        track.gaps.set(track.gaps.get().saturating_add(many));
        let near = [0, 1].map(|at| PathEnd {
            inks: split[at].as_ref().map_or(ends[at].inks, |[near, _]| near),
            ..ends[at]
        });
        let pitched = pitch(&track, &marks, inks_cap, floor, near, &go);
        // Whether one of the boxes an end was not searched among is nearer
        // its ink than all it was.
        let nearer = |pitched: &Pitched, at: usize| {
            let k = [0, pitched.centers.len().saturating_sub(1)][at];
            let (Some([near, others]), Some(&center)) = (&split[at], pitched.centers.get(k)) else {
                return false;
            };
            let size = marks[k % marks.len()].size();
            let ink = Rect::new(track.center(center, size) - size * 0.5, size);
            let gap = |boxes: &[Rect]| {
                let gaps = boxes.iter().map(|b| track.gap(b, &ink));
                gaps.fold(f32::INFINITY, f32::min)
            };
            gap(others) < gap(near)
        };
        if let Some(pitched) = &pitched {
            if [0, 1].map(|at| nearer(pitched, at)).contains(&true) {
                work.lose(RingLoss::Uneven);
            }
        }
        pitched
    } else {
        None
    };
    if pitched.as_ref().is_some_and(|pitched| pitched.uneven) {
        work.lose(RingLoss::Uneven);
    }
    let placed = pitched.map_or_else(PlacedRun::default, |pitched| {
        let centers: Vec<(usize, Vec2)> = pitched
            .centers
            .iter()
            .enumerate()
            .map(|(k, &s)| {
                let k = k % marks.len();
                (k, track.center(s, marks[k].size()))
            })
            .collect();
        PlacedRun {
            glyphs: glyphs_at(run, &clusters, &marks, &centers),
            truncated: pitched.truncated,
            pushed: 0.0,
            beads: Vec2::ZERO,
        }
    });
    work.set(placed.glyphs.len());
    if placed.truncated {
        work.reach_cap();
    }
    if stopped.get() || placed.truncated {
        work.lose(RingLoss::Short);
    }
    let spent = spent();
    #[cfg(any(test, fuzzing))]
    super::take_from_line_ceiling(spent);
    if let Some(trace) = trace {
        trace.spent = spent;
        trace.tables = work.tables();
        trace.budget = budget;
        trace.glyphs = glyphs;
        trace.ring = work.loss();
        trace.capped = work.capped();
    }
    #[cfg(test)]
    {
        super::halves::PAST_BUDGET
            .with(|past| past.set(past.get().saturating_add(spent.saturating_sub(budget))));
        LAST_PITCHED.with(|last| last.set(Some((spent, budget, work.loss()))));
        LAST_PITCHED_GAPS.with(|last| last.set((track.gaps.get(), work.taken_apart())));
        if let Some(allowed) = allowed.get() {
            let edge = spent as i64 - allowed as i64;
            PITCH_EDGE.with(|most| most.set(Some(most.get().map_or(edge, |was| was.max(edge)))));
        }
    }
    placed
}

#[cfg(test)]
thread_local! {
    /// Test counter (#313): what the last [`place_pitched_capped`] on this
    /// thread spent, its budget, and how its budget left it.
    pub(crate) static LAST_PITCHED: std::cell::Cell<Option<(usize, usize, Option<RingLoss>)>> = const { std::cell::Cell::new(None) };
    /// Test counter (#313, review 5902086644): the gaps between boxes the
    /// last [`place_pitched_capped`] on this thread measured
    /// ([`Track::gap`]), and the glyph steps it took apart from its reads
    /// and its glyphs (`RingWork::taken_apart`): its gaps' ([`gap_steps`]),
    /// all it takes apart.
    pub(crate) static LAST_PITCHED_GAPS: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
    /// Test counter (#313, ruling B18.1 §4): the most glyph steps a
    /// pitched placement has taken on this thread, its glyphs counted once
    /// it is laid, past what the last read of its budget that let it go on
    /// found spent and held back for: never above none, the hold being
    /// what it takes after. `None` before any.
    pub(crate) static PITCH_EDGE: std::cell::Cell<Option<i64>> = const { std::cell::Cell::new(None) };
}

/// A cap of a line, as it is placed ([`place_caps`]).
#[derive(Clone, Copy, Debug)]
pub(crate) struct CapLay<'a> {
    /// How large the box round its ink is.
    pub(crate) size: Vec2,
    /// What it keeps its gap from, and how near it may come: what the
    /// line's end glyph keeps where it has no cap.
    pub(crate) end: PathEnd<'a>,
    /// The gap it keeps: the line's own, as its text is set, whatever the
    /// lay between the caps makes of it.
    pub(crate) gap: f32,
    /// How far apart the line's marks are set, where they show no gap
    /// between them ([`pattern_beat`]), and `0` otherwise.
    pub(crate) beat: f32,
}

/// Where a cap of a line stands ([`place_caps`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CapAt {
    /// The box round its ink.
    pub(crate) ink: Rect,
    /// How far its center is from its end of the path, in along it, below
    /// `0` out past it.
    pub(crate) place: f32,
    /// How far its ink reaches from there along the path.
    pub(crate) reach: f32,
}

/// The step from one of `run`'s marks to the next, set `spacing` apart,
/// where they show no gap between them ([`unbroken`]); `0` for any others.
/// O(its clusters).
pub(crate) fn pattern_beat(run: &ShapedRun, spacing: f32) -> f32 {
    let marks = marks_of(run, &clusters_of(&run.glyphs, 0..run.glyphs.len()), spacing);
    if !unbroken(&marks) {
        return 0.0;
    }
    marks.iter().map(|m| m.size().x + m.gap).sum::<f32>() / marks.len() as f32
}

/// Where the caps of a line stand at the start and at the end of `path`
/// (ruling V1-B49.5): each where the line's last glyph would without it, by
/// its own ink — in from outside until that keeps its gap to the nearest of
/// its end's boxes, or its center is at the end's limit ([`PathEnd`]) — and
/// on the line, whichever way that runs there.
///
/// On a path with no room for that, one cap goes in no further than halfway,
/// and of two each goes no further than leaves as much between them as
/// before them; where two do not fit along it at all, each is centered on
/// its end of it. `None` for a cap that is not, and for both on a path of no
/// length.
///
/// Cost: `path`'s tables, sampled `spacing` apart; for each cap O(its end's
/// boxes) a gap measure, at most [`END_ROUNDS`] of them.
pub(crate) fn place_caps(path: &[Curve], spacing: f32, caps: [Option<CapLay<'_>>; 2]) -> [Option<CapAt>; 2] {
    let Some(track) = Open::along(path, spacing) else {
        return [None, None];
    };
    let (length, ends) = (track.length, [track.start_dir, track.end_dir]);
    let on = |at: usize, s: f32| track.at(if at == 0 { s } else { length - s }).0;
    let boxed = |at: usize, size: Vec2, s: f32| Rect::new(on(at, s) - size * 0.5, size);
    let wanted = [0, 1].map(|at| {
        caps[at].map(|cap| {
            let reach = track.reach(cap.size, ends[at]);
            let hold = if cap.end.hold > 0.0 {
                cap.end.hold
            } else {
                f32::NEG_INFINITY
            };
            let limit = cap.end.limit(reach).max(hold);
            let want = cap.gap.max(0.0) + stand_off(&track, true, cap.beat, ends[at]);
            let near = nearest_boxes(&cap.end, on(at, 0.0));
            let inks = near.as_ref().map_or(cap.end.inks, |[near, _]| near);
            if inks.is_empty() {
                return (reach, (reach + want).max(limit));
            }
            let gap = |s: f32| {
                let ink = boxed(at, cap.size, s);
                let gaps = inks.iter().map(|i| gap_between(i, &ink));
                gaps.fold(f32::INFINITY, f32::min)
            };
            let far = |b: &Rect| b.origin.abs().max(b.max().abs()).max_element();
            let scale = inks.iter().map(far).fold(length.max(want), f32::max);
            let tolerance = resolved(END_TOLERANCE, scale);
            let ink = cap.size.min_element();
            let place = end_place(&gap, want, reach + want, limit, ink, tolerance);
            (reach, place)
        })
    });
    let placed = match wanted {
        [Some((a, _)), Some((b, _))] => {
            let between = (length - 2.0 * (a + b)) / 3.0;
            wanted.map(|cap| {
                cap.map(|(reach, place)| {
                    let most = if between > 0.0 { between + reach } else { 0.0 };
                    (reach, place.min(most))
                })
            })
        }
        one => one.map(|cap| cap.map(|(reach, place)| (reach, place.min(0.5 * length)))),
    };
    [0, 1].map(|at| {
        let (cap, (reach, place)) = (caps[at]?, placed[at]?);
        Some(CapAt {
            ink: boxed(at, cap.size, place),
            place,
            reach,
        })
    })
}

/// How a trail is laid ([`place_trail`]).
#[derive(Clone, Copy, Debug)]
pub(crate) struct TrailLay<'a> {
    /// What its first ink keeps clear of, as a line's first does.
    pub(crate) start: PathEnd<'a>,
    /// The gap its first ink keeps from that.
    pub(crate) first: f32,
    /// What is added to its first gap between two inks for its letter
    /// spacing; each later one adds less, as its inks are smaller.
    pub(crate) spacing: f32,
    /// How much wider than its natural gap its last is set, each one
    /// before it by its share of that.
    pub(crate) slack: f32,
    /// How far a run with no ink to lay goes on past where its first
    /// would lie.
    pub(crate) blank: f32,
    /// Whether its glyphs are laid from the last back, not from the first.
    pub(crate) last: bool,
    /// Whether the glyphs of a text written right to left are laid in the
    /// order they are read in ([`leftward::read`]), not the one they are
    /// drawn in: down a steep way.
    pub(crate) read: bool,
}

/// Where a trail ends: its last ink's box, and the way it runs there; and
/// how large its first is, and halfway from that to its last the point,
/// and the way.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TrailEnd {
    pub(crate) ink: Rect,
    pub(crate) dir: Vec2,
    pub(crate) first: Vec2,
    pub(crate) mid: (Vec2, Vec2),
}

/// Lay each inked cluster of `run` once along `path` from its start, each
/// its natural gap from the one before it, whatever is left of the path
/// past them and however far they run on past its end, straight: the
/// trail a far line draws at each end. A run with no ink lays nothing, and
/// ends where [`TrailLay::blank`] says. `None` for a path of no length.
///
/// Cost: O(the run's inks), each at most [`BRACKET_ROUNDS`] gap measures;
/// O(`start`'s boxes) for each measure of the first; and [`leftward::read`]
/// where it is laid as read.
pub(crate) fn place_trail(
    run: &ShapedRun,
    path: &[Curve],
    lay: TrailLay<'_>,
) -> Option<(PlacedRun, TrailEnd)> {
    let listed = lay.read.then(|| leftward::read(run)).flatten();
    let run = listed.as_ref().unwrap_or(run);
    let clusters = clusters_of(&run.glyphs, 0..run.glyphs.len());
    let mut marks = marks_of(run, &clusters, 0.0);
    if lay.last {
        // The gap on from each is now the one that was before it.
        let mut gaps: Vec<_> = marks.iter().map(|mark| (mark.gap, mark.row)).collect();
        let one = gaps.len().min(1);
        gaps.rotate_right(one);
        for (mark, gap) in marks.iter_mut().zip(gaps) {
            (mark.gap, mark.row) = gap;
        }
        marks.reverse();
    }
    let track = Open::along(path, 0.25 * run.line_height)?;
    let length = track.length;
    if marks.is_empty() {
        let start = lay.first.max(lay.start.hold);
        let (on, dir) = track.at(start + lay.blank);
        let end = TrailEnd {
            ink: Rect::new(on, Vec2::ZERO),
            dir,
            first: Vec2::ZERO,
            mid: track.at(start + 0.5 * lay.blank),
        };
        return Some((PlacedRun::default(), end));
    }
    let ink_box = |k: usize, s: f32| {
        let size = marks[k].size();
        Rect::new(track.center(s, size) - size * 0.5, size)
    };
    let reach = track.reach(marks[0].size(), track.start_dir);
    // Its center goes back past the path's start as a line's end ink does.
    let hold = if lay.start.hold > 0.0 {
        lay.start.hold
    } else {
        f32::NEG_INFINITY
    };
    let limit = lay.start.limit(reach).max(hold);
    let first = lay.first
        + stand_off(
            &track,
            unbroken(&marks),
            marks[0].size().x + marks[0].gap,
            track.start_dir,
        );
    let from_start = |s: f32| {
        let ink = ink_box(0, s);
        let near = |i: &Rect| gap_between(i, &ink);
        lay.start.inks.iter().map(near).fold(f32::INFINITY, f32::min)
    };
    let mut s = if lay.start.inks.is_empty() {
        (reach + first).max(limit)
    } else {
        bisect(&from_start, first, reach + first, length).max(limit)
    };
    let first = s;
    let mut centers = vec![(0, track.center(s, marks[0].size()))];
    let largest = marks[0].size().max_element().max(f32::MIN_POSITIVE);
    for k in 1..marks.len() {
        let (was, across) = (ink_box(k - 1, s), (marks[k - 1].size() + marks[k].size()).x * 0.5);
        let smaller = (marks[k].size().max_element() / largest).min(1.0);
        let loose = lay.slack * k as f32 / (marks.len() - 1) as f32;
        let want = marks[k - 1].gap + lay.spacing * smaller + loose;
        let gap = |t: f32| {
            let here = ink_box(k, t);
            let between = (here.origin + here.size * 0.5 - was.origin - was.size * 0.5).abs();
            kept_gap(
                gap_between(&was, &here),
                between,
                (across, 0.0),
                want,
                marks[k - 1].row,
            )
        };
        s = bisect(&gap, want, s + across + want, length).max(s);
        centers.push((k, track.center(s, marks[k].size())));
    }
    let (last, half) = (marks.len() - 1, 0.5 * (first + s));
    let mut glyphs = glyphs_at(run, &clusters, &marks, &centers);
    if let Some(listing) = &run.listing {
        // Named as the run given lists them, and still from the node out.
        for glyph in &mut glyphs {
            glyph.glyph = listing.order()[glyph.glyph as usize];
        }
    }
    Some((
        PlacedRun {
            glyphs,
            truncated: false,
            pushed: 0.0,
            beads: Vec2::ZERO,
        },
        TrailEnd {
            ink: ink_box(last, s),
            dir: track.at(s).1,
            first: marks[0].size(),
            mid: track.at(half),
        },
    ))
}

/// The glyphs of `marks[k]`'s cluster for each `(k, center)` of
/// `centers`, the cluster's ink centered there: its glyphs at their pens
/// in its box, as shaped.
///
/// Cost: O(the glyphs placed); allocates them.
pub(super) fn glyphs_at(
    run: &ShapedRun,
    clusters: &[Cluster],
    marks: &[Mark],
    centers: &[(usize, Vec2)],
) -> Vec<PlacedGlyph> {
    let baseline = run.baseline();
    let mut glyphs = Vec::with_capacity(centers.len() * run.glyphs.len().min(4));
    for &(k, center) in centers {
        let mark = &marks[k];
        let cluster = &clusters[mark.cluster];
        let corner = center - (mark.ink.min + mark.ink.max) * 0.5 - Vec2::new(0.0, baseline);
        for index in cluster.glyphs.clone() {
            glyphs.push(PlacedGlyph {
                glyph: index as u32,
                pos: corner + Vec2::new(run.glyphs[index].x - cluster.left, 0.0),
            });
        }
    }
    glyphs
}

/// How far, besides its gap, the ink nearest an end of `track` stands off
/// what lies there (#421), the track running along `dir` at it and its
/// inks set `beat` apart: half of that at most, for marks that show no gap
/// ([`unbroken`]), whose strokes would lie on a border they do not meet
/// end on ([`Track::stand_off`]); no other stands off more than its gap.
fn stand_off(track: &impl Track, unbroken: bool, beat: f32, dir: Vec2) -> f32 {
    if unbroken {
        0.5 * beat.max(0.0) * track.stand_off(dir)
    } else {
        0.0
    }
}

/// Lay `marks` along `track` as whole inks, evenly gapped from end to
/// end ([`place_pitched`]'s rule): mark `k` round the pattern is ink `k`,
/// each set its natural gap plus the slack from the one before it, box to
/// box or by its beat ([`kept_gap`]), and both end gaps, measured to
/// `ends`, the mean natural gap plus the slack; as many as bring the slack
/// nearest 0 at no less than `floor` — and no more than 0, for marks that
/// show no gap ([`unbroken`]) — and the slack solved for (see the module docs), a lay whose
/// slack was not `uneven`. Never more than `cap` inks, a lay held to it
/// `truncated`.
///
/// `go(inks)` asks whether the lay may go on with `inks` inks in hand:
/// it is read before each ink the count sets, with the count that ink
/// makes, and before each round of the slack, with the count it lays. A
/// `false` stops the lay there — the count found so far, the slack
/// nearest so far — and the lay is then laid once at them, unasked: what
/// a caller with a budget holds back for; a `false` before the first ink
/// lays none. `None` then, and where no count of inks
/// fits from end gap to end gap at the floor — a track too short for one
/// ink — and for `marks` empty.
///
/// Cost: O(inks) track lookups to count the inks, and as many again for
/// each of at most [`SLACK_ROUNDS`] rounds of the slack for each of the
/// two counts nearest, each ink a few gap measures where the track bends;
/// three more an ink for a lay between two; O(`ends`' boxes) per end
/// measure. Allocates the places, at most three lays' for each of the two
/// counts, and those of the lay between.
pub(super) fn pitch(
    track: &impl Track,
    marks: &[Mark],
    cap: usize,
    floor: f32,
    ends: [PathEnd<'_>; 2],
    go: &dyn Fn(usize) -> bool,
) -> Option<Pitched> {
    let count = marks.len();
    if count == 0 {
        return None;
    }
    let length = track.length();
    let (start_dir, end_dir) = track.ends();
    let mark_of = |k: usize| &marks[k % count];
    // What every gap, and the slack, is counted from. A gap wider than its
    // track is cut back to a small part of itself, and its slack is a float
    // whose steps are the gap's, a thousand points at 10¹⁰: too coarse to
    // set an ink by. Counted from the floor instead, what is left of the
    // gap is the slack, and has floats of its own size (#358).
    let widest = mean_gap(marks);
    let base = if widest > length { floor } else { 0.0 };
    let gap_of = |k: usize| mark_of(k).gap + base;
    let (end_gap, floor) = (widest + base, floor - base);
    // The gap a lay at `slack` leaves at each end: drawn nearer, its marks
    // still do not run into what lies there.
    let unbroken = unbroken(marks);
    let end_want = |slack: f32| {
        let want = end_gap + slack;
        if unbroken {
            want.max(0.0)
        } else {
            want
        }
    };
    // The slack at which every gap is its natural one.
    let natural = 0.0 - base;
    // What an end keeps from what lies there besides (#421): of the beat
    // as the slack leaves it, so pressed together the marks give of it as
    // they do of every gap.
    let beat = marks.iter().map(|m| m.size().x + m.gap).sum::<f32>() / count as f32;
    let aired = |at: usize, slack: f32| -> f32 {
        let (dir, drawn) = ([start_dir, end_dir][at], beat + slack - natural);
        if unbroken && ends[at].joined {
            let size = Rect::new(Vec2::ZERO, largest(marks));
            let next = Rect::new(dir.abs() * drawn.max(0.0), size.size);
            return end_want(slack).max(gap_between(&size, &next));
        }
        end_want(slack) + stand_off(track, unbroken, drawn, dir)
    };
    let size_of = |k: usize| mark_of(k).size();
    let ink_box = |k: usize, s: f32| {
        let size = size_of(k);
        Rect::new(track.center(s, size) - size * 0.5, size)
    };
    // How far along `dir` two boxes' centers lie for the boxes to be
    // `want` apart, box to box, their sizes summed `sizes`: apart across
    // one axis, as far on as that takes; apart across both, where the
    // distance between their corners is `want`.
    let apart_by = |sizes: Vec2, dir: Vec2, want: f32| -> f32 {
        // Apart across one axis, a gap below 0 is an overlap that deep;
        // across both, the corners' distance is never below 0.
        let (half, d) = (sizes * 0.5, dir.abs());
        let across = |h: f32, d: f32, other: f32, other_d: f32| {
            let t = (h + want) / d;
            (d > 1e-6 && t * other_d <= other).then_some(t.max(0.0))
        };
        across(half.x, d.x, half.y, d.y)
            .or_else(|| across(half.y, d.y, half.x, d.x))
            .unwrap_or_else(|| {
                let (p, want) = (d.dot(half), want.max(0.0));
                let squares = p * p - half.length_squared() + want * want;
                if squares.is_finite() {
                    p + squares.max(0.0).sqrt()
                } else {
                    // A gap past the square root of the largest `f32` has
                    // no `f32` square, nor has an ink as wide; `f64` holds
                    // them.
                    let (p, want, half) = (f64::from(p), f64::from(want), half.as_dvec2());
                    (p + (p * p - half.length_squared() + want * want).max(0.0).sqrt()) as f32
                }
            })
    };
    // The gap kept between ink `k`'s box and the next one's, `want` asked.
    let kept = |k: usize, a: &Rect, b: &Rect, want: f32| {
        let between = (b.origin + b.size * 0.5 - a.origin - a.size * 0.5).abs();
        let across = (a.size.x + b.size.x) * 0.5;
        kept_gap(track.gap(a, b), between, (across, 0.0), want, mark_of(k).row)
    };
    // How far from an ink's center its box's edge lies along `dir`.
    let edge = |k: usize, dir: Vec2| track.reach(size_of(k), dir);
    // The gap from `b` to the nearest of an end's boxes, which lie before
    // it at the start and after it at the end.
    let nearest = |b: &Rect, inks: &[Rect], start: bool| {
        inks.iter()
            .map(|i| if start { track.gap(i, b) } else { track.gap(b, i) })
            .fold(f32::INFINITY, f32::min)
    };
    // The place at which `gap`, growing with the place, is `want`: from
    // `guess`, refined [`REFINE`] times along the secant, or bracketed and
    // bisected; and, refined, how much more than `want` it is there.
    let refine = |gap: &dyn Fn(f32) -> f32, want: f32, guess: f32| -> (f32, f32) {
        let (mut s, mut miss, mut slope) = (guess, gap(guess) - want, 1.0_f32);
        for _ in 0..REFINE {
            let next = s - miss / slope;
            let missed = gap(next) - want;
            if (next - s).abs() > 1e-6 {
                slope = ((missed - miss) / (next - s)).clamp(0.05, 2.0);
            }
            (s, miss) = (next, missed);
        }
        (s, miss)
    };
    let solve = |gap: &dyn Fn(f32) -> f32, want: f32, guess: f32| -> f32 {
        if track.bracketed() {
            bisect(gap, want, guess, length)
        } else {
            refine(gap, want, guess).0
        }
    };
    let holds = ends.map(|e| if e.hold > 0.0 { e.hold } else { f32::NEG_INFINITY });
    // How large the coordinates of each end's boxes are, whose float steps
    // a gap to them is measured in.
    let far = |b: &Rect| b.origin.abs().max(b.max().abs()).max_element();
    let ends_at = ends.map(|e| e.inks.iter().map(&far).fold(0.0, f32::max));
    // The nearest to end `at` ink `k`'s center lies, along the track from
    // there: no nearer than its `stop`, and at least its `hold` on.
    let limit = |at: usize, k: usize| -> f32 {
        let reach = edge(k, if at == 0 { start_dir } else { end_dir });
        ends[at].limit(reach).max(holds[at])
    };
    // Where ink `k` sits along the track from end `at`, for an end gap of
    // `want` to what lies beside it.
    let from_end = |at: usize, k: usize, want: f32| -> f32 {
        let limit = limit(at, k);
        let start = edge(k, if at == 0 { start_dir } else { end_dir }) + want;
        if ends[at].inks.is_empty() {
            return start.max(limit);
        }
        let place = |s: f32| if at == 0 { s } else { length - s };
        let gap = |s: f32| nearest(&ink_box(k, place(s)), ends[at].inks, at == 0);
        if track.bracketed() {
            return bisect(&gap, want, start, length).max(limit);
        }
        let tolerance = resolved(END_TOLERANCE, ends_at[at].max(track.magnitude()).max(want));
        let (s, miss) = refine(&gap, want, start);
        // Found, or held at its limit by a gap no less than asked there.
        if s >= limit && miss.abs() <= tolerance {
            s
        } else if s < limit && gap(limit) >= want - tolerance {
            limit
        } else {
            end_place(&gap, want, start, limit, size_of(k).min_element(), tolerance)
        }
    };
    let first_at = |gap: f32| -> f32 { from_end(0, 0, gap) };
    // Where ink `k` sits as the last, for an end gap of `gap`.
    let last_at = |k: usize, gap: f32| -> f32 { length - from_end(1, k, gap) };
    // How far on from ink `k` the next sits, `want` from it, where the
    // track runs straight on along `dir`.
    let straight_on = |k: usize, dir: Vec2, want: f32| -> f32 {
        let (sizes, row) = (size_of(k) + size_of(k + 1), mark_of(k).row);
        if row > INK_TOLERANCE {
            return apart_by(sizes, dir, want);
        }
        // A row's distance on, or where they touch as they do in it,
        // across the axis along which they part first.
        let (half, d, touching) = (sizes * 0.5, dir.abs(), want.min(row));
        let across = |h: f32, d: f32| {
            if d > 1e-6 {
                (h + touching) / d
            } else {
                f32::INFINITY
            }
        };
        across(half.x, d.x).min(across(half.y, d.y)).max(half.x + want)
    };
    // Where ink `k + 1` sits, `want` on from ink `k` at `s`, box to box:
    // where the track runs straight on, exactly its edges and the gap on;
    // where it turns, that refined. Kept in `f64`, as the places add up:
    // thousands of `f32` steps along a long path drift by whole points,
    // and the slack is solved to a thousandth. `s` itself, where there is
    // no going on to a gap no wider than the two have standing on one
    // point.
    let next_at = |k: usize, s: f64, want: f32| -> f64 {
        let (here, dir) = (ink_box(k, s as f32), track.at(s as f32).1);
        // `found`, where the gap there is what is asked, near enough
        // ([`SEARCH_PAST`]); otherwise, as where the path folds back on
        // itself and the secant ends anywhere along it, the first place on
        // from `s` that a search finds.
        let mended = |found: f64| -> f64 {
            if track.bracketed() {
                return found.max(s);
            }
            let gap = |t: f32| kept(k, &here, &ink_box(k + 1, t), want);
            let at = far(&here).max(track.magnitude()).max(want);
            if found > s && (gap(found as f32) - want).abs() <= resolved(SEARCH_PAST, at) {
                return found;
            }
            let start = s as f32;
            f64::from(end_place(
                &gap,
                want,
                start,
                start,
                0.0,
                resolved(END_TOLERANCE, at),
            ))
            .max(s)
        };
        let row = mark_of(k).row;
        let guess = s + f64::from(straight_on(k, dir, want));
        // Box to box, where the track runs straight on the guess is the
        // place; a bracketed track's gap is not box to box, and is solved.
        if !track.bracketed() && track.at(guess as f32).1.dot(dir) > 1.0 - 1e-5 {
            return mended(guess);
        }
        let boxes = |t: f32| track.gap(&here, &ink_box(k + 1, t));
        if row > INK_TOLERANCE {
            return mended(f64::from(solve(&boxes, want, guess as f32)));
        }
        // The further on of the row's distance and where they touch
        // ([`kept_gap`]), each solved alone: what is the less of the two
        // turns a corner where they meet, which a secant steps across.
        let from = here.origin + here.size * 0.5;
        let beat = |t: f32| {
            let next = ink_box(k + 1, t);
            corner_distance((next.origin + next.size * 0.5 - from).abs()) - (here.size.x + next.size.x) * 0.5
        };
        let apart = solve(&beat, want, guess as f32);
        let touching = want.min(row);
        mended(f64::from(if boxes(apart) < touching {
            solve(&boxes, touching, guess as f32).max(apart)
        } else {
            apart
        }))
    };
    // `n` inks laid at `slack`, their places into `centers`: the last
    // falling less short of its end gap as the slack grows.
    let lay = |n: usize, slack: f32, mut centers: Vec<f32>| -> Lay {
        centers.clear();
        let mut s = f64::from(first_at(aired(0, slack)));
        for k in 0..n {
            if k > 0 {
                s = next_at(k - 1, s, gap_of(k - 1) + slack);
            }
            centers.push(s as f32);
        }
        let missed = (f64::from(last_at(n - 1, aired(1, slack))) - s) as f32;
        Lay {
            slack,
            missed,
            centers,
        }
    };
    // How many inks fit at their natural gaps: each placed until one
    // passes where it would sit as the last, or its gap asks of it not to
    // go on from the one before it: inks standing on one point fill no
    // path, and are not counted (#410). Where the path's floats are wider
    // apart than the inks, one goes on by less than they tell, and counts.
    let lasts: Vec<f32> = (0..count).map(|k| last_at(k, end_want(natural))).collect();
    let mut fitted = 0;
    let mut left = f64::INFINITY;
    let mut most = cap;
    let mut s = f64::from(first_at(end_want(natural)));
    while fitted < cap && s <= f64::from(lasts[fitted % count]) {
        if !go(fitted + 1) {
            // Stopped before its first ink, it lays none.
            if fitted == 0 {
                return None;
            }
            break;
        }
        left = f64::from(lasts[fitted % count]) - s;
        let want = gap_of(fitted) + natural;
        let next = next_at(fitted, s, want);
        fitted += 1;
        if next <= s && straight_on(fitted - 1, track.at(s as f32).1, want) <= 0.0 {
            most = fitted;
            break;
        }
        s = next;
    }
    // How far the end gap of ink `k`, its box `b`, set `s` along the track
    // from end `at`, is from `want`: none of it where the end's limit holds
    // it, no nearer than the limit and its gap no less than asked.
    let end_off = |at: usize, k: usize, s: f32, b: &Rect, want: f32, allowed: f32| -> f32 {
        let gap = if ends[at].inks.is_empty() {
            s - edge(k, if at == 0 { start_dir } else { end_dir })
        } else {
            nearest(b, ends[at].inks, at == 0)
        };
        let held = limit(at, k);
        if s <= held + allowed {
            (held - s).max(want - gap).max(0.0)
        } else {
            (gap - want).abs()
        }
    };
    // How far off the gaps of `lay` are as it lies, and how large the
    // positions they are read from: the boxes', and those along the track,
    // which round an outline are counted from its start, not the run's.
    let measure = |lay: &Lay| -> (Off, f32) {
        let (n, wants) = (lay.centers.len(), [0, 1].map(|at| aired(at, lay.slack)));
        let first = ink_box(0, lay.centers[0]);
        let mut before = first;
        let mut at = far(&before).max(track.magnitude()).max(wants[0].max(wants[1]));
        let mut between = 0.0_f32;
        for (k, &s) in lay.centers.iter().enumerate().skip(1) {
            let here = ink_box(k, s);
            let asked = gap_of(k - 1) + lay.slack;
            between = between.max((kept(k - 1, &before, &here, asked) - asked).abs());
            at = at.max(far(&here));
            before = here;
        }
        let allowed = end_within(at);
        let ends = [
            (0, lay.centers[0], &first),
            (n - 1, length - lay.centers[n - 1], &before),
        ];
        let end = [0, 1]
            .map(|at| end_off(at, ends[at].0, ends[at].1, ends[at].2, wants[at], allowed))
            .into_iter()
            .fold(0.0, f32::max);
        (Off { between, end }, at)
    };
    // Whether a lay so far off, its positions as large as `at`, is even:
    // its end gaps to what the slack is solved to, those between two inks
    // to [`EVEN_WITHIN`], and each to the float steps of `at`.
    let even = |(off, at): (Off, f32)| off.between <= resolved(EVEN_WITHIN, at) && off.end <= end_within(at);
    // The slack that lays `n` inks from end gap to end gap, if any does.
    // A miss is met to the float steps of the track's positions.
    let tolerance = resolved(SLACK_TOLERANCE, track.magnitude());
    #[cfg(test)]
    let solved_for = std::cell::RefCell::new(Vec::<(usize, usize, bool)>::new());
    let slack_for = |n: usize| -> Option<Solve> {
        // The lays the slack is bracketed by, nearest so far: one whose last
        // ink falls short of its end gap, and one whose last passes it.
        let mut low = lay(n, floor, Vec::new());
        if low.missed < 0.0 {
            return None;
        }
        let mut high: Option<Lay> = None;
        let mut met: Option<Lay> = None;
        let mut slack = natural.max(floor);
        let mut spare: Vec<f32> = Vec::new();
        let mut last: Option<(f32, f32)> = None;
        #[cfg(test)]
        let mut unanswered_rounds = 0;
        for round in 0..SLACK_ROUNDS {
            if !go(n) {
                break;
            }
            let tried = lay(n, slack, std::mem::take(&mut spare));
            let missed = tried.missed;
            if missed.abs() <= tolerance {
                met = Some(tried);
                break;
            }
            let replaced = if missed > 0.0 {
                Some(std::mem::replace(&mut low, tried))
            } else {
                high.replace(tried)
            };
            spare = replaced.map(|lay| lay.centers).unwrap_or_default();
            // A round that left the slack where it was leaves every round
            // after it the same. So does, on a path whose float steps are
            // wider than the pattern's own gaps — where its floats cannot
            // resolve them — one that moved the slack and moved the lay by
            // less than a thousandth of what the move asked of its `n + 1`
            // gaps: no ink moves with the slack there (#333). On a path
            // the floats resolve, where a curve steps each ink's place by
            // the canvas's float steps, a lay that does not answer one
            // move may answer the next, which lands across a step the
            // first did not reach, and the solve goes on
            // (`test_flow_pitched_solves_past_a_round_the_lay_does_not_answer`).
            if let Some((was_slack, was_missed)) = last {
                let moved = slack - was_slack;
                let unresolved = resolved(0.0, track.magnitude()) > widest;
                let unanswered = (missed - was_missed).abs() < STALLED * ((n + 1) as f32 * moved).abs();
                #[cfg(test)]
                {
                    unanswered_rounds += usize::from(unanswered);
                }
                if moved == 0.0 || (unresolved && unanswered) {
                    break;
                }
            }
            // Each gap, and the two ends, take an equal share. Where the
            // second half of the rounds would not close the miss at the
            // rate the last closed it, which near a bend is as little as a
            // tenth a round, they step by what the last two moved the last
            // ink by instead, and twice that while no slack has passed its
            // end gap: past it by a little, the slack is bracketed (#358).
            let shared = missed / (n + 1) as f32;
            let late = round >= SLACK_ROUNDS / 2;
            let moved = last
                .filter(|&(_, was_missed)| {
                    let (rate, left) = (missed / was_missed, SLACK_ROUNDS - 1 - round);
                    late && rate > 0.0 && (missed * rate.powi(left as i32)).abs() > tolerance
                })
                .map(|(was_slack, was_missed)| missed * ((slack - was_slack) / (was_missed - missed)))
                .map(|moved| if high.is_none() { 2.0 * moved } else { moved })
                .filter(|moved| moved.is_finite() && moved * missed > 0.0)
                .unwrap_or(shared);
            last = Some((slack, missed));
            let step = slack + moved;
            slack = match &high {
                None if step > low.slack => step,
                None => low.slack + 2.0 * (low.slack - floor).max(1.0),
                // A bracket closed to adjacent floats holds no other slack.
                Some(high) if low.slack.next_up() >= high.slack => break,
                // Where the last ink moves by twice what the shares ask,
                // they step to and fro between the bracket's ends, which
                // halving it ends.
                Some(high) if late && moved.abs() > MOST_OF_BRACKET * (high.slack - low.slack) => {
                    low.slack.midpoint(high.slack)
                }
                Some(high) if step > low.slack && step < high.slack => step,
                // An equal share would leave a gap below none: the answer
                // is as near the floor as the two misses say, which halving
                // the bracket reaches only by as much a round.
                Some(high) if step <= floor && low.slack == floor => {
                    slack_between(&low, high, share(&low, high))
                        .clamp(low.slack.next_up(), high.slack.next_down())
                }
                Some(high) => low.slack.midpoint(high.slack),
            };
        }
        #[cfg(test)]
        {
            let between = met.is_none() && high.is_some();
            solved_for.borrow_mut().push((n, unanswered_rounds, between));
            if resolved(0.0, track.magnitude()) > widest {
                MOST_UNRESOLVED_UNANSWERED.with(|most| most.set(most.get().max(unanswered_rounds)));
            }
        }
        Some(match (met, high) {
            (Some(met), _) => Solve::Met(met),
            (None, Some(high)) => Solve::Between(low, high),
            (None, None) if last.is_some() => Solve::Under(low),
            (None, None) => Solve::Untried(slack),
        })
    };
    // The count `n` as it is laid at the end, and how it lies.
    let settle = |n: usize, solve: Solve| -> Settled {
        let (low, high) = match solve {
            Solve::Met(lay) | Solve::Under(lay) => {
                let measured = measure(&lay);
                return Settled {
                    solved: lay.missed.abs() <= tolerance,
                    even: even(measured),
                    off: measured.0,
                    lay,
                };
            }
            Solve::Untried(slack) => {
                return Settled {
                    lay: lay(n, slack, Vec::new()),
                    off: Off {
                        between: f32::INFINITY,
                        end: f32::INFINITY,
                    },
                    even: false,
                    solved: false,
                }
            }
            Solve::Between(low, high) => (low, high),
        };
        let part = share(&low, &high);
        let places = low.centers.iter().zip(&high.centers);
        let blend = Lay {
            slack: slack_between(&low, &high, part),
            missed: 0.0,
            centers: places
                .map(|(&a, &b)| (f64::from(a) + (f64::from(b) - f64::from(a)) * part) as f32)
                .collect(),
        };
        let (off, at) = measure(&blend);
        let (below, above) = (measure(&low), measure(&high));
        // Solved, as even as the two it lies between, but for the
        // tolerance. One that passes its end gap by more than the track is
        // long may hold an ink with no place for its gap ([`bisect`]), whose
        // gap says nothing of the slack.
        let kept = if -high.missed > length {
            below.0.between
        } else {
            below.0.between.max(above.0.between)
        };
        let allowed = end_within(at);
        let solved = off.between <= kept + allowed && off.end <= allowed;
        let (nearer, its) = if low.missed <= -high.missed {
            (low, below)
        } else {
            (high, above)
        };
        // Not solved, the more even of it and the nearer of the two.
        if solved || off.most() <= its.0.most() {
            Settled {
                even: even((off, at)),
                lay: blend,
                off,
                solved,
            }
        } else {
            Settled {
                even: even(its),
                lay: nearer,
                off: its.0,
                solved: false,
            }
        }
    };
    // The counts, the one to lay first: that whose slack is nearest its
    // natural one; on a tight track, before any looser, the loosest whose
    // slack is not above it (a hair above it, as the slack is solved, is
    // that).
    //
    // Marks that stand off an end are as many as touching it they would be,
    // pressed together for it: the air gives way, and none of them does.
    let as_touching = if left <= f64::from(tolerance) {
        fitted
    } else {
        fitted + 1
    }
    .min(most);
    let stands_off = [0, 1].iter().any(|&at| aired(at, natural) > end_want(natural));
    let mut candidates: Vec<(usize, Solve, f32)> = [fitted, fitted + 1]
        .into_iter()
        .filter(|&n| n > 0 && n <= most && (!stands_off || n == as_touching))
        .filter_map(|n| slack_for(n).map(|solve| (n, solve)))
        .map(|(n, solve)| {
            let slack = solve.slack() - natural;
            (n, solve, slack)
        })
        .collect();
    let loose = |slack: f32| (track.tight() || unbroken) && slack > tolerance;
    candidates.sort_by(|a, b| loose(a.2).cmp(&loose(b.2)).then(a.2.abs().total_cmp(&b.2.abs())));
    let mut candidates = candidates.into_iter();
    let (first, second) = (candidates.next()?, candidates.next());
    let mut laid = settle(first.0, first.1);
    // A count whose slack was not solved gives way to the other where that
    // was, and lays more evenly: every gap alike comes before a slack
    // nearest its natural one — but, on a tight track, not before a slack no
    // looser than that.
    if !laid.solved {
        if let Some((n, solve @ Solve::Met(_), _)) = second.filter(|s| loose(s.2) == loose(first.2)) {
            let other = settle(n, solve);
            if other.off.most() < laid.off.most() {
                laid = other;
            }
        }
    }
    // Whether the path between an ink and the next is longer than their gap
    // takes ([`MOST_STRIDES`]), a stride by either ink's direction or as the
    // two stand, whichever is furthest. An outline has no loop to pass.
    let winds = |k: usize| -> bool {
        let (s, t) = (laid.lay.centers[k], laid.lay.centers[k + 1]);
        let (here, next) = (ink_box(k, s), ink_box(k + 1, t));
        let want = gap_of(k) + laid.lay.slack;
        let apart = (next.origin + next.size * 0.5 - here.origin - here.size * 0.5).length();
        let stride = [s, t]
            .map(|at| straight_on(k, track.at(at).1, want))
            .into_iter()
            .fold(apart, f32::max);
        let at = far(&here).max(far(&next)).max(track.magnitude()).max(want);
        t - s > MOST_STRIDES * stride + resolved(SEARCH_PAST, at)
    };
    let gaps = laid.lay.centers.len().saturating_sub(1);
    let uneven = !laid.even || (!track.bracketed() && (0..gaps).any(winds));
    #[cfg(test)]
    {
        let n = laid.lay.centers.len();
        let (unanswered, between) = solved_for
            .borrow()
            .iter()
            .find(|(count, ..)| *count == n)
            .map_or((0, false), |&(_, unanswered, between)| (unanswered, between));
        SOLVED.with(|solved| {
            solved.set(Some(Solved {
                count: n,
                slack: laid.lay.slack + base,
                missed: laid.lay.missed,
                unanswered,
                between,
                uneven,
                solved: laid.solved,
                off: laid.off.most(),
            }))
        });
    }
    Some(Pitched {
        truncated: fitted >= cap,
        uneven,
        centers: laid.lay.centers,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A straight track, its gaps bracketed, whose gap between two inks is
    /// their boxes' up to `most` apart and one less further off: a track
    /// that has no place for a gap past `most`, as a turn has none for one
    /// wider than it.
    struct Turning {
        length: f32,
        most: f32,
        /// How large its places are read as being ([`Track::magnitude`]).
        magnitude: f32,
        /// Whether its gaps are to be no looser than their own
        /// ([`Track::tight`]).
        tight: bool,
    }

    impl Track for Turning {
        fn length(&self) -> f32 {
            self.length
        }

        fn at(&self, s: f32) -> (Vec2, Vec2) {
            (Vec2::new(s, 0.0), Vec2::X)
        }

        fn center(&self, s: f32, _size: Vec2) -> Vec2 {
            self.at(s).0
        }

        fn ends(&self) -> (Vec2, Vec2) {
            (Vec2::X, Vec2::X)
        }

        fn magnitude(&self) -> f32 {
            self.magnitude
        }

        fn gap(&self, a: &Rect, b: &Rect) -> f32 {
            let apart = gap_between(a, b);
            if apart <= self.most {
                apart
            } else {
                self.most - 1.0
            }
        }

        fn tight(&self) -> bool {
            self.tight
        }

        fn bracketed(&self) -> bool {
            true
        }
    }

    /// Inks whose gap asks none to go on from the one before it, here three
    /// points less than none for inks two across, stand on one point and
    /// fill no track: one is laid, and not as many as a lay may hold
    /// (#410).
    ///
    /// Control: the count not ended by them, red (1,000 inks).
    #[test]
    fn test_flow_pitch_counts_no_ink_that_does_not_go_on() {
        let mark = Mark {
            row: f32::INFINITY,
            cluster: 0,
            ink: Ink {
                min: Vec2::ZERO,
                max: Vec2::splat(2.0),
            },
            gap: -3.0,
        };
        let no_end = PathEnd {
            inks: &[],
            stop: None,
            hold: 0.0,
            joined: false,
        };
        let track = Turning {
            length: 20.0,
            most: 3.0,
            magnitude: 20.0,
            tight: false,
        };
        let marks = std::slice::from_ref(&mark);
        let pitched =
            pitch(&track, marks, 1000, 0.0, [no_end; 2], &|_| true).expect("the track holds an ink");
        assert_eq!(pitched.centers.len(), 1, "{} inks", pitched.centers.len());
    }

    /// A lay is held no nearer than the floats of the places it is read from
    /// (#358): the two inks of
    /// `test_flow_pitch_says_where_its_track_has_no_place_for_a_gap`, whose
    /// gap is some points from their end gaps, on a track whose places are
    /// 20 to 10⁹ large, as those of a side of an outline that long round
    /// are. They say that they are uneven where their gap is off by more
    /// than two float steps of such a place, and nothing where the floats
    /// say no more; some of each.
    ///
    /// Control: the measure's floats taken from the track's length in place
    /// of its magnitude, red ("places 5.24288e6 large").
    #[test]
    fn test_flow_pitch_calls_no_lay_uneven_by_less_than_its_floats_say() {
        let mark = Mark {
            row: f32::INFINITY,
            cluster: 0,
            ink: Ink {
                min: Vec2::ZERO,
                max: Vec2::splat(2.0),
            },
            gap: 2.9,
        };
        let no_end = PathEnd {
            inks: &[],
            stop: None,
            hold: 0.0,
            joined: false,
        };
        let mut said = [0; 2];
        for k in 0..52_i32 {
            let magnitude = 20.0 * 2.0_f32.powf(0.5 * k as f32);
            let track = Turning {
                length: 20.0,
                most: 3.0,
                magnitude,
                tight: false,
            };
            let marks = std::slice::from_ref(&mark);
            let pitched =
                pitch(&track, marks, 2, -2.9, [no_end; 2], &|_| true).expect("the track holds an ink");
            let [first, second] = pitched.centers[..] else {
                panic!("precondition: two inks: {:?}", pitched.centers);
            };
            // Its end gap to the first ink's edge, which is where the slack
            // sets it, and what the track says of the gap after it.
            let boxed = |s: f32| Rect::new(Vec2::new(s - 1.0, -1.0), Vec2::splat(2.0));
            let off = (track.gap(&boxed(first), &boxed(second)) - (first - 1.0)).abs();
            let steps = 2.0 * f32::EPSILON * magnitude;
            assert_eq!(
                pitched.uneven,
                off > steps.max(1e-2),
                "places {magnitude:e} large, two float steps {steps}, the gap {off} off: {:?}",
                pitched.centers
            );
            said[usize::from(pitched.uneven)] += 1;
        }
        assert!(
            said.iter().all(|&lays| lays >= 5),
            "precondition: lays on either side: {said:?}"
        );
    }

    /// An end ink's place is found from outside (#358): the nearest to the
    /// end, but for its limit, past which its gap is never less than asked.
    /// On gaps that grow with the place, at its own rate and at a
    /// hundredth of it; that dip on the way out; that are met at the limit;
    /// and that are short where the search begins, once with the place just
    /// past a long stretch along which the secant gains little a round. Each
    /// in no more measures than its bound.
    ///
    /// Controls: with no round halved, red ("a gap that grows at a hundredth
    /// of the place's rate, then at its own", 1,524 found); searched from the
    /// limit outward, red ("a gap that dips on the way out"); the nearest
    /// place short of the gap returned, red ("a gap short where the search
    /// begins").
    #[test]
    fn test_flow_pitch_finds_an_end_from_outside() {
        type Gap = fn(f32) -> f32;
        let cases: [(&str, Gap, [f32; 2], f32, f32); 6] = [
            (
                "a gap that grows as the place",
                |s| s - 2.0,
                [30.0, 0.0],
                3.0,
                5.0,
            ),
            (
                "a gap that grows at a hundredth of the place's rate",
                |s| {
                    if s > 40.0 {
                        s - 37.0
                    } else {
                        3.0 + 0.01 * (s - 40.0)
                    }
                },
                [60.0, 0.0],
                2.8,
                20.0,
            ),
            (
                "a gap that dips on the way out",
                |s| if s < 12.0 { s } else { (s - 18.0).abs() },
                [30.0, 0.0],
                3.0,
                21.0,
            ),
            ("a gap met at the limit", |s| s, [30.0, 8.0], 3.0, 8.0),
            (
                "a gap short where the search begins",
                |s| 0.5 * s,
                [4.0, 0.0],
                3.0,
                6.0,
            ),
            (
                "a gap that grows at a hundredth of the place's rate, then at its own",
                |s| if s < 1000.0 { 0.01 * s } else { s - 990.0 },
                [0.0, 0.0],
                12.0,
                1002.0,
            ),
        ];
        for (what, gap, [start, limit], want, place) in cases {
            let reads = Cell::new(0);
            let counted = |s: f32| {
                reads.set(reads.get() + 1);
                gap(s)
            };
            let at = end_place(&counted, want, start, limit, 2.0, END_TOLERANCE);
            assert!(
                gap(at) >= want && (at - place).abs() <= 2e-2,
                "{what}: the place for {want} is {place}, and {at} is found, its gap {}",
                gap(at)
            );
            assert!(
                reads.get() <= END_ROUNDS,
                "{what}: {} measures, {END_ROUNDS} at the most",
                reads.get()
            );
        }
    }

    /// The search for an ink's place reaches as far as its track is long
    /// (#366): a gap three tenths of a track from 10³ to 10¹⁸ long is found
    /// where it is, to a millionth of it, in no more reads than its bound.
    ///
    /// Control: with the first stride a point on every track, red ("along
    /// 1e12", a place at 3e11 found at 2.1e9).
    #[test]
    fn test_flow_pitch_bisects_as_far_as_its_track_is_long() {
        for length in [1e3_f32, 1e9, 1e12, 1e15, 1e18] {
            let (want, reads) = (0.3 * length, Cell::new(0));
            let gap = |t: f32| {
                reads.set(reads.get() + 1);
                t
            };
            let at = bisect(&gap, want, 0.0, length);
            assert!(
                (at - want).abs() <= 1e-6 * length,
                "along {length:e}, the place at which the gap is {want:e} is found at {at:e}"
            );
            assert!(
                reads.get() <= 2 + BRACKET_STRIDES + BRACKET_ROUNDS,
                "along {length:e}: {} reads",
                reads.get()
            );
        }
    }

    /// A lay whose track has no place for a gap says that it is uneven
    /// (#366): along 20, two inks 2 wide, all its cap lets it lay, whose
    /// natural gap is 2.9, on a track that has no place for a gap past 3.
    /// At 3 they fall 7 short of the end, and at any gap more the second has
    /// no place at all; so the two are laid between those lays, the last at
    /// its end gap and the gap between them not the one its slack makes it.
    /// With a natural gap of 4 and no such cap, two have no place either, and
    /// one, whose end gaps are the same, is laid in their stead; on a track
    /// whose gaps are to be no looser than their own ([`Track::tight`]), as
    /// the one's are, the two are kept, and say so. Where the track has a
    /// place for every gap, three are laid evenly, and neither they nor the
    /// one say anything.
    ///
    /// Controls: with no lay measured, red (`uneven` false); with an uneven
    /// count kept though the other is solved, red ("1 inks at a gap of 4",
    /// two laid); with a looser count laid on a tight track too, red ("2 inks
    /// at a gap of 4", one laid).
    #[test]
    fn test_flow_pitch_says_where_its_track_has_no_place_for_a_gap() {
        let no_end = PathEnd {
            inks: &[],
            stop: None,
            hold: 0.0,
            joined: false,
        };
        for (gap, most, cap, tight, inks, uneven) in [
            (2.9, 3.0, 2, false, 2, true),
            (4.0, 3.0, 10, false, 1, false),
            (4.0, 3.0, 10, true, 2, true),
            (4.0, 30.0, 10, false, 3, false),
        ] {
            let mark = Mark {
                row: f32::INFINITY,
                cluster: 0,
                ink: Ink {
                    min: Vec2::ZERO,
                    max: Vec2::splat(2.0),
                },
                gap,
            };
            let track = Turning {
                length: 20.0,
                most,
                magnitude: 20.0,
                tight,
            };
            let pitched = pitch(
                &track,
                std::slice::from_ref(&mark),
                cap,
                -gap,
                [no_end; 2],
                &|_| true,
            )
            .expect("the track holds an ink");
            assert_eq!(
                pitched.centers.len(),
                inks,
                "{inks} inks at a gap of {gap}, {cap} at the most, no place past {most}, tight: {tight}"
            );
            assert!(
                (pitched.centers[inks - 1] - (20.0 - pitched.centers[0])).abs() <= 2e-3,
                "the two end gaps are the same: {:?}",
                pitched.centers
            );
            assert_eq!(
                pitched.uneven, uneven,
                "with no place for a gap past {most}: {:?}",
                pitched.centers
            );
        }
    }
}
