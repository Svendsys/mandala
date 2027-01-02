// SPDX-License-Identifier: MPL-2.0

//! A `repeat` ring laid clear of its outline (#400, ruling B52.2): pushed
//! out by one distance the whole way round, the least at which the box of
//! every ink clears the outline.
//!
//! The marks change with the distance — a ring further out is longer,
//! takes other copies and sets them elsewhere — so the distance is not
//! solved for but searched ([`least_clear`]): the ring is laid, its inks
//! are measured against the outline ([`short_of`]), and it is laid again.
//!
//! **Cost:** at most [`LAYS`] + 2 lays of the ring, 3 of one whose first a
//! bound on its work stopped, its budget or its cap, each a
//! [`place_on_closed`](crate::flow::place_on_closed) and one O(1) test an
//! ink. A ring that clears where it was to run, as most rings of text do,
//! is laid once.
//!
//! **Its bound** (#410): the lays share the most a ring round an outline is
//! budgeted, [`MOST_RING_STEPS`](super::ring::MOST_RING_STEPS): once another lay like the last would pass
//! it, the search ends as one whose lay was stopped does: where none has
//! cleared, with a lay at what the last was short by, and only where that
//! crosses too with one at the push that surely clears, which a test reads
//! as [`RingLoss::Uneven`]. So whatever the ring's size and place, the lays
//! before the last searched take less than it, and that one and the two
//! after it no more than it each: less than four times it in all, and each
//! what it runs past its budget. Before, each of the eleven had a budget of
//! its own, and a map of one ring 10⁹ out took six minutes to load. Few
//! rings come to it: `·` round an ellipse 20,000 × 12,000 at 8 points,
//! 18,700 glyphs, or 12,000 × 8,000 at 3. And where the floats of the outline are coarser
//! than the push that surely clears, no push is measured and the ring is
//! laid once, at that push: that far out what an ink is short by is the
//! rounding of its place, not its distance.

use glam::Vec2;

use crate::document::resolve::ResolvedText;
use crate::document::values::{Direction, FitMode, StartPoint};
use crate::flow::outline::{offset, Outline, Rect};
use crate::flow::path::direction_of;
use crate::flow::place::halves::{clears_at, resolved};
use crate::flow::place::pitch::{largest, natural_marks};
use crate::flow::place::ring::{most_ring_steps, RingLoss};
#[cfg(test)]
use crate::flow::place::uneven_last_ring;
use crate::flow::place::{clusters_of, place_on_closed_traced, PlacedRun, RingLayout, Trace};
#[cfg(any(test, fuzzing))]
use crate::flow::place::{CLOSED_STEPS, MOST_RING_SEARCH};
use crate::flow::shape::ShapedRun;
use crate::font::fonts::FontSystemLease;

/// How far into the outline an ink's box may reach and be clear of it, in
/// points: what a frame's band curve is solved to as well (#308).
const CROSSING: f32 = 0.01;

/// How near the least push is found, in points: a ring whose nearest ink
/// stands this far off the outline, or that crosses it this much nearer
/// in, is as near as it is laid; a search ended by [`LAYS`] may leave a
/// little more.
pub(in crate::flow) const CLOSE: f32 = 0.05;

/// The most pushes tried in search of the least.
pub(in crate::flow) const LAYS: usize = 10;

/// The lays that step in from the push last found clear by what it had to
/// spare, before the rest halve the way between a push that crosses and
/// one that clears: a ring whose marks jump as it moves would step to and
/// fro. The six halvings left cut what is between them to a
/// sixty-fourth: 0.1 points of 6.
const STEPS: usize = 4;

/// The canvas box of each glyph of `placed` that draws, by `run`'s
/// metrics, inked ([`inked`](crate::flow::inked)): its ink. A space draws
/// nothing, nor a glyph with no ink, which the rasterizer draws nothing
/// for (#333). O(its glyphs).
pub(crate) fn placed_inks<'a>(run: &'a ShapedRun, placed: &'a PlacedRun) -> impl Iterator<Item = Rect> + 'a {
    let baseline = run.baseline();
    placed.glyphs.iter().filter_map(move |g| {
        let metrics = run.glyphs.get(g.glyph as usize)?;
        let ink = metrics.ink.filter(|_| !metrics.blank)?;
        Some(Rect::new(
            g.pos + Vec2::new(0.0, baseline) + ink.min,
            ink.max - ink.min,
        ))
    })
}

/// `run` laid round `path` as
/// [`place_on_closed`](crate::flow::place_on_closed) lays a `repeat` ring
/// outward, on the path moved outward by the least distance at which every
/// ink's box clears `path` ([`least_clear`]), which the placement returned
/// holds as its [`pushed`](PlacedRun::pushed). `inked` is `run` with its
/// inks. For a ring that is not directional: such a one keeps its
/// outline's corners, and clears it as it is laid (#324).
///
/// Cost: the module's.
#[allow(clippy::too_many_arguments)] // `place_on_closed`'s, and the inks.
pub(crate) fn place_ring_clear(
    run: &ShapedRun,
    inked: &ShapedRun,
    path: &Outline,
    start: StartPoint,
    direction: Direction,
    layout: &RingLayout,
    flow: &ResolvedText,
    fs: &mut FontSystemLease,
) -> (Option<ShapedRun>, PlacedRun) {
    #[cfg(any(test, fuzzing))]
    let before = CLOSED_STEPS.with(std::cell::Cell::get);
    let sure = sure_push(inked, path);
    let beads = if run.glyphs.iter().any(|glyph| glyph.letter) {
        Vec2::ZERO
    } else {
        let clusters = clusters_of(&inked.glyphs, 0..inked.glyphs.len());
        0.5 * largest(&natural_marks(inked, &clusters, 0.0))
    };
    let mut spent = 0_usize;
    let lay = |pushed| {
        let mut trace = Trace::default();
        let (replaced, mut placed) = place_on_closed_traced(
            run,
            &offset(path, pushed),
            start,
            direction,
            &FitMode::Repeat,
            layout,
            true,
            flow,
            fs,
            Some(&mut trace),
        );
        placed.pushed = pushed;
        placed.beads = beads;
        let short = placed_inks(inked, &placed)
            .map(|ink| short_of(path, &ink))
            .fold(f32::NEG_INFINITY, f32::max);
        // Laid whole, its seam uneven at most, or a bound stopped it. One
        // cut because its path has no room for a copy reports no loss.
        spent = spent.saturating_add(trace.spent);
        let last = spent.saturating_add(trace.spent) > most_ring_steps();
        let cut = trace.ring > Some(RingLoss::Uneven) || last;
        ((replaced, placed), short, cut)
    };
    let laid = if measures(path, sure) {
        let (laid, found) = least_clear(sure, lay);
        #[cfg(test)]
        if !found {
            uneven_last_ring();
        }
        #[cfg(not(test))]
        let _ = found;
        laid
    } else {
        let mut lay = lay;
        lay(sure).0
    };
    #[cfg(any(test, fuzzing))]
    {
        let spent = CLOSED_STEPS.with(std::cell::Cell::get) - before;
        MOST_RING_SEARCH.with(|most| most.set(most.get().max(spent)));
    }
    laid
}

/// Whether the floats of `path`'s points tell how far an ink is from it to
/// within `sure`, the push at which it surely clears: whether a push short
/// of that can be told from none.
fn measures(path: &Outline, sure: f32) -> bool {
    let rect = path.rect();
    let furthest = rect.origin.abs().max(rect.max().abs()).max_element();
    resolved(0.0, furthest) < sure
}

/// What `lay` lays at the least push at which it clears, and whether the
/// search found it: not where it is laid at `sure`. `lay` answers for
/// a push what it laid, how much further out the worst of it must go to
/// clear (negative: how much nearer in it could stand), and whether a bound
/// on its work stopped it, which a path too short for one whole copy is
/// not; `sure` is a push at which anything it
/// lays clears.
///
/// The first push is 0. From one that crosses, the next is further out by
/// what was short — and where that crosses too, by twice what is short
/// then, and twice as much again each time: a mark that slides round a
/// corner as the ring grows falls short of it by nearly as much after each
/// step. From one that clears, nearer in by what was to spare, or, where
/// that is known to cross and after [`STEPS`] lays, halfway to the furthest
/// that crosses. It ends at a push that clears with no more than [`CLOSE`]
/// to spare, or that close past one that crosses — where moving the ring in
/// sets its marks another way, across the outline — or at 0. What clears
/// need not be one stretch of pushes, so the push found is the least about
/// it, not the least there is.
///
/// **It always ends:** after [`LAYS`] lays with the least push found
/// clear, and where none was, with one at `sure`. A lay that crosses and
/// was stopped ends it too, before any was found clear with one more first:
/// further out by what it was short and [`CLOSE`], which is mostly enough
/// and lies near the least, where `sure` lies far off it (review
/// 6575415921).
pub(in crate::flow) fn least_clear<T>(sure: f32, mut lay: impl FnMut(f32) -> (T, f32, bool)) -> (T, bool) {
    let mut crossing = 0.0_f32;
    let mut clear: Option<(f32, T)> = None;
    let mut pushed = 0.0;
    let mut stride = 1.0;
    for tried in 1..=LAYS {
        let (laid, short, cut) = lay(pushed);
        if short > CROSSING {
            crossing = pushed;
            if cut {
                // One more, a little to spare past what this was short.
                if clear.is_none() {
                    let (laid, short, _) = lay(pushed + short + CLOSE);
                    if short <= CROSSING {
                        return (laid, true);
                    }
                }
                break;
            }
            if pushed > 0.0 {
                stride *= 2.0;
            }
            pushed += short * stride;
        } else {
            let least = pushed == 0.0 || short >= -CLOSE || cut;
            clear = Some((pushed, laid));
            if least {
                break;
            }
            pushed += short;
        }
        match &clear {
            Some((least, _)) if least - crossing <= CLOSE => break,
            Some((least, _)) if tried >= STEPS || pushed <= crossing || pushed >= *least => {
                pushed = crossing + 0.5 * (least - crossing);
            }
            _ => {}
        }
    }
    match clear {
        Some((_, laid)) => (laid, true),
        None => (lay(sure).0, false),
    }
}

/// A push at which any ring of `inked` clears `path`, wherever its marks
/// stand: the furthest a corner of a glyph's ink may lie from the point of
/// the ring's path its cluster is set over, which is no further from it
/// than the cluster's box is large. The path moved out by a distance is
/// that far off a rounded rectangle; off an ellipse, whose radii grow by
/// it, by as little as `2√(ab) / (a + b)` of it, and so that much more is
/// taken.
///
/// O(the run's glyphs).
pub(in crate::flow) fn sure_push(inked: &ShapedRun, path: &Outline) -> f32 {
    let mut line = 0.0_f32;
    let mut widest = 0.0_f32;
    let mut furthest = 0.0_f32;
    for glyph in &inked.glyphs {
        line = if glyph.grapheme_start { 0.0 } else { line } + glyph.advance.abs();
        widest = widest.max(line);
        if let Some(ink) = glyph.ink {
            let corner = ink.min.abs().max(ink.max.abs());
            furthest = furthest.max(corner.x.max(corner.y));
        }
    }
    let reach = 2.0 * (widest + furthest + inked.line_height);
    match path {
        Outline::RoundedRect { .. } => reach,
        Outline::Ellipse { rect } => {
            let (a, b) = (rect.size.x.max(1.0), rect.size.y.max(1.0));
            reach * (a + b) / (2.0 * a.sqrt() * b.sqrt())
        }
    }
}

/// How much further out `ink` must go to clear `outline`, along the
/// outline's normal that runs through its center; negative by how much
/// nearer in it could stand. Measured as a frame's band curve is
/// ([`clears_at`]): off a side, by the box's half size; at a bend, by
/// where its corner leaves the bend.
///
/// The bend is read as an ellipse's quarter arc about a middle of its own
/// — a rounded corner's a circle's, a sharp one's of no size, an ellipse
/// four of them about its center. Of an ellipse the normal taken is the
/// one at which the center would lie on a larger ellipse of its shape, and
/// the rest of the way to the center is its rise off that normal, so that
/// no nearest point is searched for.
///
/// Cost: O(1).
pub(in crate::flow) fn short_of(outline: &Outline, ink: &Rect) -> f32 {
    let half = ink.size * 0.5;
    let (rounded, bend) = match outline {
        Outline::RoundedRect { .. } => (true, Vec2::splat(outline.corner_radius())),
        Outline::Ellipse { rect } => (false, rect.size * 0.5),
    };
    let rect = outline.rect();
    // How far the ink's center lies past the bend's middle, in the quarter
    // it lies in: a side's inks lie before it along the side.
    let past = (ink.center() - rect.center()).abs() - (rect.size * 0.5 - bend);
    let normal = if !rounded {
        direction_of(past / bend / bend)
    } else if past.min_element() > 0.0 {
        direction_of(past)
    } else {
        None
    };
    let normal = normal.unwrap_or(if past.x > past.y { Vec2::X } else { Vec2::Y });
    // The bend's point whose normal it is, and how far out along the normal
    // the center lies, level with it where the normal is not plumb.
    let on = bend * (bend * normal).normalize_or_zero();
    let (out, rise) = if normal.x > 0.0 {
        let out = (past.x - on.x) / normal.x;
        (out, past.y - on.y - out * normal.y)
    } else {
        (past.y - on.y, 0.0)
    };
    clears_at(rise, half, normal, bend) - out
}
