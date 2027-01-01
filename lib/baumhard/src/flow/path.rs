// SPDX-License-Identifier: MPL-2.0

//! Arc-length parameterization: a closed outline from a start point in
//! a direction, or an open curve from its source end, as a function of
//! the distance `s` walked along it (#239 §5 step 1).
//!
//! Straight stretches and circular arcs are walked exactly. An ellipse
//! that is not a circle, and a Bézier, have no closed-form arc length,
//! so they are walked through a table: samples of the curve's own
//! parameter close enough together that no two neighbors are more than
//! `spacing` apart — placement asks for a quarter of the run's line
//! height — each paired with the distance walked to reach it. A
//! distance is turned back into a parameter by interpolating between
//! the two samples around it, and the point and direction are then
//! evaluated **on the curve itself** at that parameter, so a point is
//! always exactly on the curve and only its distance carries the
//! table's (second-order) error.

use glam::{DVec2, Vec2};
use std::cell::Cell;

use crate::document::values::{Direction, Edge, StartPoint};
use crate::flow::curve::Curve;
use crate::flow::outline::Outline;

/// The most samples an arc-length table holds (ruling R6, reading 9).
/// A path long enough to need more at the asked spacing — a canvas-sized
/// ellipse under a hairline font — is sampled more coarsely instead,
/// rather than allocating without bound.
pub const MAX_TABLE_SAMPLES: usize = 1 << 20;

/// The longest path placement lays: 2⁶³ canvas units, about 9.22 × 10¹⁸
/// (#363, ruling B42.1). A longer one is no path — it has no length, lays
/// nothing, and its placement says why (`RingLoss::TooLong`, with
/// [`PlacedRun::truncated`](crate::flow::PlacedRun::truncated)).
///
/// The number is 2⁶³: half of 2⁶⁴, the first float past the square root
/// of the largest `f32` — that root is the last float under 2⁶⁴, and half
/// of it the last under 2⁶³, which the argument below does not need. A
/// path is walked by a place along it held in an `f32`, and what is set
/// along it is measured in `f32` too, so three things must hold of a path
/// for its placement to be right, and within this length they do by
/// construction:
///
/// - **Every distance has a square.** No two points of a path are
///   further apart than the path is long, as it is measured for this
///   limit: a line and an arc by their length; an ellipse by its table,
///   which is longer than its longer axis; a Bézier by its control
///   polygon, which no chord and no arc of it exceeds, where its table
///   can fall short of its arc. So two points of a path within the
///   limit, each set off it by less than a quarter of the limit, are
///   under 1.5 × 2⁶³ apart, and the square of that, 2.25 × 2¹²⁶, is an
///   `f32`. An ink's half extent and a frame's band are set off it so:
///   the shaper holds every font size to at most `MAX_FONT_SIZE_PT`.
///   Past the root of the largest `f32` a chord's square is not one: an
///   ornament ring's inks were set by a distance that read infinite, and
///   an ellipse's support by a radius squared.
/// - **Every sum of two places is a place.** A place along a path is at
///   most its length, and a closed path's places are added where a run
///   starts part way round it or a place is unwrapped across its seam: at
///   most 2⁶⁴, where past half the largest `f32` a directional ring's
///   runs started at infinity and were laid at `NaN`.
/// - **Its length is a number.** Past the largest `f32` a path's length
///   read infinite, its walk never ended, and its last glyphs were laid
///   at `NaN`.
///
/// Every path is built in one place, which is where the limit is held;
/// nothing that lays one asks again.
///
/// What it does not bound keeps its own care. A `spacing` is not a path's
/// length, and a pitched pattern lies back off its path's ends as far as
/// its ends' boxes do ([`PathEnd::stop`](crate::flow::PathEnd::stop)):
/// the gaps of either can pass that root on a path within the limit, and
/// are measured so that they may (`place::corner_distance`, and in
/// `place::pitch` the mean of a pattern's gaps and the step between two
/// of its inks). So is an ink handed to placement wider than that root —
/// a run shaped by no shaper, whose glyphs' sizes nothing holds — by the
/// same step between two inks. And a cubic's derivative is three times a
/// leg of it, past that root where one leg is most of its polygon: it is
/// read for its direction alone (`direction_of`).
pub const MAX_PATH_LENGTH: f32 = 9_223_372_036_854_775_808.0;

/// The fewest samples a table holds, so a tiny curve is still walked
/// along its shape rather than along one chord.
const MIN_TABLE_SAMPLES: usize = 8;

/// A curve with a parameter, walked through a table.
#[derive(Copy, Clone, Debug)]
enum Param {
    /// `center + (radii.x · cos φ, radii.y · sin φ)`; `y` grows downward,
    /// so a growing `φ` runs clockwise on screen.
    Ellipse { center: Vec2, radii: Vec2 },
    /// A Bézier (or a line) over `t` in `0..=1`, found in its own frame
    /// (#313, ruling B18.1 §6): its start, `at`, and its control points'
    /// offsets from it, `local`, in `f64` ([`Local`]). A point is the
    /// offset at `t` added to `at` in `f64` and rounded once to `f32`.
    /// Found from coordinates as large as where the curve is, as
    /// [`Curve::point`] finds it, each Bernstein term rounds at their
    /// magnitude, and a table summed that rounding as length: a cubic 128
    /// long 10⁹ from the origin measured 20,260. `curve` is kept for its
    /// derivative, a direction, which its control points' differences
    /// give.
    Curve { at: Vec2, local: Local, curve: Curve },
}

/// A curve in its own frame, in `f64` (#313, #356): what a table's
/// distances are measured on, and a path's samples are measured along
/// (`projection::geometry::Samples::along`), so that how far along it a point lies
/// is the curve's own and never the rounding of coordinates as large as
/// where it is. One way of measuring a curve in its own frame, for every
/// curve a path is tabled along.
///
/// - A Bézier: its control points as offsets from its start, each the
///   difference of two `f32`s, which `f64` holds exactly but where their
///   exponents are more than 29 apart, and then within half an `f64` ulp.
///   The start's own offset is zero, so it is not kept.
/// - An ellipse: its radii, about its center (#356).
#[derive(Copy, Clone, Debug)]
pub(crate) enum Local {
    Line(DVec2),
    Quadratic(DVec2, DVec2),
    Cubic(DVec2, DVec2, DVec2),
    Ellipse(DVec2),
}

impl Local {
    /// `curve`'s control points less its start, and its start.
    pub(crate) fn of(curve: Curve) -> (Vec2, Self) {
        let from = |at: Vec2, p: Vec2| p.as_dvec2() - at.as_dvec2();
        match curve {
            Curve::Line(a, b) => (a, Local::Line(from(a, b))),
            Curve::Quadratic(a, c, b) => (a, Local::Quadratic(from(a, c), from(a, b))),
            Curve::Cubic(a, c1, c2, b) => (a, Local::Cubic(from(a, c1), from(a, c2), from(a, b))),
        }
    }

    /// The offset at `t` from the curve's start, or an ellipse's center,
    /// in `f64`: a Bézier's Bernstein form with the start's term, zero,
    /// left out; an ellipse's radii by the cosine and sine of `t`.
    pub(crate) fn at(&self, t: f32) -> DVec2 {
        let t = f64::from(t);
        let u = 1.0 - t;
        match *self {
            Local::Line(b) => b * t,
            Local::Quadratic(c, b) => c * (2.0 * u * t) + b * (t * t),
            Local::Cubic(c1, c2, b) => c1 * (3.0 * u * u * t) + c2 * (3.0 * u * t * t) + b * (t * t * t),
            Local::Ellipse(radii) => DVec2::new(radii.x * t.cos(), radii.y * t.sin()),
        }
    }
}

impl Param {
    /// `curve` in its own frame ([`Param::Curve`]).
    fn curve(curve: Curve) -> Self {
        let (at, local) = Local::of(curve);
        Param::Curve { at, local, curve }
    }

    /// The curve in its own frame ([`Local`]): what its table's distances
    /// are measured on.
    fn local(&self) -> Local {
        match *self {
            Param::Ellipse { radii, .. } => Local::Ellipse(radii.as_dvec2()),
            Param::Curve { local, .. } => local,
        }
    }

    /// Whether the curve's own numbers are finite: an ellipse's center
    /// and radii, a Bézier's control points (its start, and their offsets
    /// from it, which are finite where they are).
    fn is_finite(&self) -> bool {
        match *self {
            Param::Ellipse { center, radii } => center.is_finite() && radii.is_finite(),
            Param::Curve { at, local, .. } => {
                at.is_finite()
                    && match local {
                        Local::Line(b) | Local::Ellipse(b) => b.is_finite(),
                        Local::Quadratic(c, b) => c.is_finite() && b.is_finite(),
                        Local::Cubic(c1, c2, b) => c1.is_finite() && c2.is_finite() && b.is_finite(),
                    }
            }
        }
    }

    fn point(&self, t: f32) -> Vec2 {
        match *self {
            Param::Ellipse { center, radii } => center + Vec2::new(radii.x * t.cos(), radii.y * t.sin()),
            Param::Curve { at, local, .. } => (at.as_dvec2() + local.at(t)).as_vec2(),
        }
    }

    /// The point at `t`, [`point`](Self::point)'s to the bit, and the
    /// derivative with respect to `t` there: an ellipse's sine and cosine
    /// of `t` taken once for both (#309).
    fn point_and_derivative(&self, t: f32) -> (Vec2, Vec2) {
        match *self {
            Param::Ellipse { center, radii } => {
                let (sin, cos) = (t.sin(), t.cos());
                (
                    center + Vec2::new(radii.x * cos, radii.y * sin),
                    Vec2::new(-radii.x * sin, radii.y * cos),
                )
            }
            Param::Curve { curve, .. } => (self.point(t), curve.derivative(t)),
        }
    }
}

/// One piece of a path, walked from its own `s = 0`.
#[derive(Clone, Debug)]
enum Stretch {
    /// From `from`, along the unit vector `dir`, for `len`.
    Line { from: Vec2, dir: Vec2, len: f32 },
    /// Around `center` at `radius`, starting at `angle` (radians) and
    /// turning by `turn` (`+1` clockwise on screen, `-1` counter-clockwise)
    /// for `len`.
    Arc {
        center: Vec2,
        radius: f32,
        angle: f32,
        turn: f32,
        len: f32,
    },
    /// Through a table: the parameter at each sample (`params`), and the
    /// distance walked to reach it (`distances`, from 0, ascending).
    Table {
        param: Param,
        params: Vec<f32>,
        distances: Vec<f32>,
        /// The sample the last lookup fell after ([`at_or_below`]).
        cursor: Cell<usize>,
    },
}

/// The last index of `sorted` (ascending) whose value is at or below
/// `s`, or 0 when none is: `partition_point(|d| d <= s) − 1`, saturating.
/// `cursor`, the index the last lookup found, is tried first, and the
/// one after it: a walk goes forward a sample at a time, so each lookup
/// of a walk is found there. A lookup a few samples off — the chord a
/// frame's ink is pushed off along, either side of where it is set — is
/// found by galloping from the cursor, the bracket doubled each probe and
/// then searched; only a jump goes far. The same index every way, so a
/// lookup answers what a search would (ruling R43: walk the arc table
/// with a cursor everywhere).
///
/// Cost: O(1) at the cursor or the next index; else O(log d) for an
/// index `d` samples from the cursor.
fn at_or_below(sorted: &[f32], s: f32, cursor: &Cell<usize>) -> usize {
    let holds = |i: usize| sorted[i] <= s;
    let is_last = |i: usize| i < sorted.len() && holds(i) && (i + 1 == sorted.len() || !holds(i + 1));
    let hint = cursor.get();
    let found = if is_last(hint) {
        hint
    } else if is_last(hint + 1) {
        hint + 1
    } else {
        #[cfg(test)]
        PATH_SEARCHES.with(|count| count.set(count.get() + 1));
        gallop(sorted, s, hint)
    };
    cursor.set(found);
    found
}

/// Test seam (#294, ruling R44.7): [`at_or_below`] on `sorted` from a
/// cursor at `hint` — what a path's lookup searches its stretches' starts
/// and a table's distances with — and where it leaves the cursor.
#[cfg(test)]
pub(crate) fn at_or_below_seam(sorted: &[f32], s: f32, hint: usize) -> (usize, usize) {
    let cursor = Cell::new(hint);
    let found = at_or_below(sorted, s, &cursor);
    (found, cursor.get())
}

/// [`at_or_below`]'s search from `hint`: the bracket round the last index
/// at or below `s` doubled from `hint` the way it lies, then searched —
/// the predicate `d <= s` is monotone in an ascending slice, so this is
/// `partition_point(|d| d <= s) − 1`, saturating, found nearer.
///
/// Cost: O(log d) for an answer `d` from `hint`.
fn gallop(sorted: &[f32], s: f32, hint: usize) -> usize {
    gallop_by(sorted.len(), |i| sorted[i] <= s, hint)
}

/// [`gallop`] over any predicate `holds` that is true and then false
/// along `0..n`: the last index it holds at, saturating — the bracket
/// round it doubled from `hint` the way it lies, then bisected. What an
/// ellipse's form searches its table's parameters with, which fall along
/// it where the path runs against the ellipse's turn
/// ([`EllipseForm::walked`], #309).
///
/// Cost: O(log d) for an answer `d` from `hint`.
fn gallop_by(n: usize, holds: impl Fn(usize) -> bool, hint: usize) -> usize {
    if n == 0 {
        return 0;
    }
    let hint = hint.min(n - 1);
    // `low` holds (or is the slice's start) and `high` does not (or is
    // its end): the answer's partition point lies in `low..=high`.
    let (mut low, mut high) = if holds(hint) {
        let (mut low, mut step) = (hint, 1usize);
        loop {
            let probe = low.saturating_add(step);
            if probe >= n {
                break (low, n);
            }
            if !holds(probe) {
                break (low, probe);
            }
            low = probe;
            step = step.saturating_mul(2);
        }
    } else {
        let (mut high, mut step) = (hint, 1usize);
        loop {
            if high == 0 {
                break (0, 0);
            }
            let probe = high.saturating_sub(step);
            if holds(probe) {
                break (probe, high);
            }
            high = probe;
            step = step.saturating_mul(2);
        }
    };
    // The partition point of `low..high`, as `partition_point` finds it.
    while low < high {
        let mid = low + (high - low) / 2;
        if holds(mid) {
            low = mid + 1;
        } else {
            high = mid;
        }
    }
    low.saturating_sub(1)
}

/// What is left of `curves` past the place `s` along them, measured by
/// tables sampled `spacing` apart, and how many of them lie whole before
/// it: none of them left where they are no longer than that, and for an `s`
/// below 0 all of them, run on that far straight before they start, and
/// `None` before it. Cost: their tables; one allocation.
pub(crate) fn past(curves: &[Curve], s: f32, spacing: f32) -> (Option<usize>, Vec<Curve>) {
    let arc = ArcPath::open(curves, spacing.max(super::place::MIN_TABLE_SPACING));
    if s < 0.0 {
        let (point, along) = arc.at(0.0);
        let before = Curve::Line(point + along * s, point);
        return (
            None,
            std::iter::once(before).chain(curves.iter().copied()).collect(),
        );
    }
    let before = (1..=curves.len())
        .take_while(|&k| arc.begins(curves, k) <= s)
        .count();
    let mut left = curves[before..].to_vec();
    if let Some(first) = left.first_mut() {
        *first = first.from(arc.parameter(curves, before, s));
    }
    (Some(before), left)
}

impl Stretch {
    /// Whether every point the stretch answers is finite: its geometry is
    /// finite and it has a finite, positive length. A table's distances
    /// sum the distances between its samples, so a sample that is not
    /// finite makes its length not finite.
    fn is_walkable(&self) -> bool {
        let len = self.len();
        let geometry = match self {
            Stretch::Line { from, dir, .. } => from.is_finite() && dir.is_finite(),
            Stretch::Arc {
                center,
                radius,
                angle,
                turn,
                ..
            } => center.is_finite() && radius.is_finite() && angle.is_finite() && turn.is_finite(),
            Stretch::Table { params, .. } => params.iter().all(|t| t.is_finite()),
        };
        geometry && len > 0.0 && len.is_finite()
    }

    fn len(&self) -> f32 {
        match self {
            Stretch::Line { len, .. } | Stretch::Arc { len, .. } => *len,
            Stretch::Table { distances, .. } => distances.last().copied().unwrap_or(0.0),
        }
    }

    /// How long the stretch counts toward [`MAX_PATH_LENGTH`]: no less
    /// than the distance between any two of its points. A line's and an
    /// arc's length; an ellipse's table's, which is longer than its longer
    /// axis — or, of one too large to table, four of its longer radius,
    /// which its perimeter is more than; a Bézier's control polygon, in
    /// its own frame — its arc is no longer and its table, a polyline
    /// through it, may be shorter. Not finite where a line's or an arc's
    /// length is not.
    ///
    /// Cost: O(1).
    fn span(&self) -> f64 {
        match self {
            Stretch::Table {
                param: Param::Curve { local, .. },
                ..
            } => match *local {
                Local::Line(b) => b.length(),
                Local::Quadratic(c, b) => c.length() + (b - c).length(),
                Local::Cubic(c1, c2, b) => c1.length() + (c2 - c1).length() + (b - c2).length(),
                // A curve's frame is never an ellipse's.
                Local::Ellipse(_) => f64::from(self.len()),
            },
            Stretch::Table {
                param: Param::Ellipse { radii, .. },
                distances,
                ..
            } if distances.is_empty() => 4.0 * f64::from(radii.max_element()),
            _ => f64::from(self.len()),
        }
    }

    /// The place along a side or an arc nearest `p`, exactly, and the
    /// point there: what [`ArcPath::nearest`] and [`ArcPath::locate`] both
    /// read. `None` for a table, which has no such form.
    ///
    /// - A side: `p`'s projection on its line, held to its ends.
    /// - An arc: `p`'s angle about its center, held to its ends — past
    ///   them, the nearer end. Ties go to the lowest place: its start where
    ///   both ends are as near, and where `p` is its center, which every
    ///   point of it is as near.
    ///
    /// Cost: O(1).
    fn nearest_on(&self, p: Vec2) -> Option<(f32, Vec2)> {
        match self {
            Stretch::Line { from, dir, len } => {
                let t = (p - *from).dot(*dir).clamp(0.0, *len);
                Some((t, *from + *dir * t))
            }
            Stretch::Arc {
                center,
                radius,
                angle,
                turn,
                len,
            } => {
                let tau = std::f32::consts::TAU;
                let t = if p == *center {
                    0.0
                } else {
                    let a = (p.y - center.y).atan2(p.x - center.x);
                    let swept = ((a - angle) * turn).rem_euclid(tau) * radius;
                    if swept <= *len {
                        swept
                    } else if tau * radius - swept <= swept - len {
                        0.0
                    } else {
                        *len
                    }
                };
                Some((t, self.at(t).0))
            }
            Stretch::Table { .. } => None,
        }
    }

    /// The point `s` along the stretch and the unit direction of travel
    /// there.
    fn at(&self, s: f32) -> (Vec2, Vec2) {
        match self {
            Stretch::Line { from, dir, .. } => (*from + *dir * s, *dir),
            Stretch::Arc {
                center,
                radius,
                angle,
                turn,
                ..
            } => {
                let a = angle + turn * s / radius;
                let (sin, cos) = a.sin_cos();
                (
                    *center + Vec2::new(cos, sin) * *radius,
                    Vec2::new(-sin, cos) * *turn,
                )
            }
            Stretch::Table {
                param,
                params,
                distances,
                cursor,
            } => {
                let last = distances.len().saturating_sub(2);
                let i = at_or_below(distances, s, cursor).min(last);
                let (d0, d1) = (distances[i], distances[i + 1]);
                let (t0, t1) = (params[i], params[i + 1]);
                let frac = if d1 > d0 {
                    ((s - d0) / (d1 - d0)).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let t = t0 + (t1 - t0) * frac;
                let forward = if t1 >= t0 { 1.0 } else { -1.0 };
                let (point, derivative) = param.point_and_derivative(t);
                let tangent = direction_of(derivative * forward)
                    .or_else(|| direction_of(param.point(t1) - param.point(t0)))
                    .unwrap_or(Vec2::X);
                (point, tangent)
            }
        }
    }
}

thread_local! {
    /// Test counter (#294): the points [`ArcPath::at`] has looked up on
    /// this thread.
    #[cfg(test)]
    pub(crate) static PATH_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test counter (#294): the binary searches [`at_or_below`] has made
    /// on this thread, a lookup its cursor did not answer.
    #[cfg(test)]
    pub(crate) static PATH_SEARCHES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test counter (#309): the samples arc-length tables have been built
    /// with on this thread.
    #[cfg(test)]
    pub(crate) static TABLE_SAMPLES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A path walked by arc length.
#[derive(Clone, Debug)]
pub(crate) struct ArcPath {
    stretches: Vec<Stretch>,
    /// The distance at which each stretch begins.
    starts: Vec<f32>,
    length: f32,
    /// Where the path begins: what a path of no length answers. Always
    /// finite.
    origin: Vec2,
    /// `+1` for a closed path walked clockwise, `-1` counter-clockwise,
    /// `0` for an open path, which has no outside.
    winding: f32,
    /// How many samples were built into arc-length tables for this
    /// path, kept or dropped as not walkable.
    table_samples: usize,
    /// The stretch the last lookup fell in ([`at_or_below`]).
    cursor: Cell<usize>,
    /// Its sharp corners, in order along it: where two straight
    /// stretches meet at an angle, as a rounded rectangle of no radius
    /// turns ([`offset_at`](Self::offset_at), #308). None on an open path.
    corners: Vec<Corner>,
    /// The reads walked off this path so far ([`reads`](Self::reads)):
    /// what a `Repeat` ring's work is counted in (#310).
    reads: Cell<usize>,
    /// Whether it was built longer than [`MAX_PATH_LENGTH`], and so with
    /// no stretch ([`too_long`](Self::too_long)).
    too_long: bool,
}

/// A bend of a closed path between two straight sides (#308): a sharp
/// corner, where one side ends and the next begins at an angle and the
/// path has no one normal, or a run of arcs about one center, a rounded
/// corner ([`ArcPath::offset_at`]).
#[derive(Copy, Clone, Debug)]
struct Corner {
    /// Where along the path it begins, in `0.0..length`.
    at: f32,
    /// How long it is along the path: none for a sharp corner, its arcs'
    /// for a rounded one.
    bend: f32,
    /// The corner's point, or its arcs' center.
    point: Vec2,
    /// Its arcs' radius: none for a sharp corner.
    radius: f32,
    /// The direction of travel along the side before it and the side
    /// after it.
    before: Vec2,
    after: Vec2,
    /// How far the direction of travel turns there, in radians, signed:
    /// positive turning clockwise on screen.
    turn: f32,
    /// How long the straight sides before and after it are.
    sides: (f32, f32),
}

/// The point at `s` of a closed path's offset curve (#308,
/// [`ArcPath::offset_at`]).
#[derive(Copy, Clone, Debug)]
pub(crate) struct OffsetPoint {
    /// The point, `offset` along the path's outward normal from it.
    pub(crate) point: Vec2,
    /// The unit direction the point moves in as `s` grows: the path's
    /// direction of travel there, turned back where the offset sweeps a
    /// sharp corner from inside it.
    pub(crate) moves: Vec2,
    /// The path's outward normal the point is offset along: at a sharp
    /// corner, the one the sweep has reached.
    pub(crate) normal: Vec2,
}

/// Where on a path a point of its offset curve lies, as
/// [`ArcPath::offset_in`] found it (#309): what [`ArcPath::bend_of`] reads
/// to tell how the curve bends on from there, so that only a caller that
/// reads the bend does its work.
#[derive(Copy, Clone, Debug)]
pub(crate) enum OffsetIn {
    /// Inside a bend inward, where the curve is one point, or on an empty
    /// path: no bend.
    Folded,
    /// Within the stretch of sharp corner `corner` outward, `w` either side
    /// of it, its sweep `sweep` long, `from` past it, at `s` along the path.
    Swept {
        corner: usize,
        w: f32,
        sweep: f32,
        from: f32,
        s: f32,
    },
    /// `local` into stretch `index`, by arc length.
    Stretch { index: usize, local: f32 },
}

/// How the offset curve bends on from a point of it (#309,
/// [`ArcPath::bend_of`]): its curvature along the path, the turn of
/// its direction of travel a unit of arc length, signed as a turn from the
/// x axis toward the y axis — none on a side, an arc's turn over its
/// radius, `None` on an ellipse's or a Bézier's table, whose curvature
/// changes along it — and how far on along the path its stretch holds, to
/// its end or a corner's stretch — or, within a sharp corner's stretch
/// outward, to the end of the side's offset or the sweep it walks.
#[derive(Copy, Clone, Debug)]
pub(crate) struct Bend {
    pub(crate) curvature: Option<f32>,
    /// How far the point moves a unit of arc length along the path: one
    /// but within a sharp corner's stretch outward, which walks its sides'
    /// offsets and the sweep round the corner faster ([`ArcPath::offset_at`]).
    pub(crate) speed: f32,
    pub(crate) holds: f32,
    /// Near a sharp corner outward, the curve's form over half of each
    /// side beside it, its sweep round the corner between: what a model
    /// of it past [`holds`](Self::holds) reads ([`CornerForm`]).
    pub(crate) corner: Option<CornerForm>,
    /// On an ellipse's table, the ellipse itself ([`EllipseForm`]).
    pub(crate) ellipse: Option<EllipseForm>,
}

/// The offset curve along an ellipse's table (#309): the ellipse's own
/// form, its parameter where the point lies and which way it runs with
/// the path, and where on its table the point lies — so a point on along
/// it is the ellipse's arithmetic, and how far along the path it is the
/// table's own map from parameter to distance, inverted ([`walked`]), no
/// lookup. A lookup at the distance that gives reads the point back.
///
/// [`walked`]: EllipseForm::walked
#[derive(Copy, Clone, Debug)]
pub(crate) struct EllipseForm {
    center: Vec2,
    radii: Vec2,
    /// The parameter at the point, and `1` or `-1` as it grows or falls
    /// along the path.
    t: f32,
    forward: f32,
    offset: f32,
    winding: f32,
    /// The table's stretch, the sample at or below the point, and how far
    /// into the stretch the point lies.
    stretch: usize,
    sample: usize,
    local: f32,
}

impl EllipseForm {
    /// The offset curve `u` on from the point the form was taken at, by
    /// the ellipse's parameter in the way the path runs: its point, its
    /// outward normal, the way it moves and how fast, a unit of `u`.
    ///
    /// How its direction turns is a quotient by its speed cubed, and a
    /// speed past the cube root of the largest `f32` — a radius past some
    /// 7 × 10¹² — has no `f32` cube: the velocity is not a number there.
    /// The frame's rule, which reads it, then reads the path instead, and
    /// the frame is laid as round a smaller ellipse
    /// (`test_flow_halves_lays_a_frame_as_long_as_placement_lays_as_it_lays_a_smaller`).
    ///
    /// Cost: O(1), no path lookup.
    pub(crate) fn on(&self, u: f32) -> FormPoint {
        let t = self.t + self.forward * u;
        // As the table's own lookup reads it (`Param::point_and_derivative`).
        let (sin, cos) = (t.sin(), t.cos());
        let point = self.center + Vec2::new(self.radii.x * cos, self.radii.y * sin);
        // The ellipse's first and second derivatives by `u`.
        let d1 = Vec2::new(-self.radii.x * sin, self.radii.y * cos) * self.forward;
        let d2 = Vec2::new(-self.radii.x * cos, -self.radii.y * sin);
        let speed = length_of(d1);
        let moves = direction_of(d1).unwrap_or(Vec2::X);
        let normal = Vec2::new(moves.y, -moves.x) * self.winding;
        // How the direction of travel turns a unit of `u`, and with it the
        // normal the offset rides on.
        let turns = if speed > 0.0 {
            (d2 * (speed * speed) - d1 * d1.dot(d2)) / (speed * speed * speed)
        } else {
            Vec2::ZERO
        };
        let normal_turns = Vec2::new(turns.y, -turns.x) * self.winding;
        FormPoint {
            point: point + normal * self.offset,
            normal,
            moves,
            velocity: d1 + normal_turns * self.offset,
        }
    }

    /// The form `u` on along the table `(params, distances)` of its
    /// stretch ([`ArcPath::table`]): the parameter there, the sample at or
    /// below it, walked to from the form's own, and how far into the
    /// stretch it lies by the table's map from distance to parameter,
    /// inverted — so `walked.local() - self.local()` is how far along the
    /// path. `None` past either end of the table.
    ///
    /// Cost: O(samples walked), no path lookup.
    pub(crate) fn walked(&self, u: f32, (params, distances): (&[f32], &[f32])) -> Option<EllipseForm> {
        let t = self.t + self.forward * u;
        let last = params.len().checked_sub(2)?;
        // The parameters rise along the table, or fall: the sample at or
        // below `t` the way they run, found from the form's own.
        let rising = params[last + 1] >= params[0];
        let holds = |i: usize| if rising { params[i] <= t } else { params[i] >= t };
        let (first, end) = (params[0], params[last + 1]);
        let within = if rising {
            first <= t && t <= end
        } else {
            first >= t && t >= end
        };
        if !within {
            return None;
        }
        let hint = self.sample.min(last);
        let i = if holds(hint) && !holds(hint + 1) {
            hint
        } else {
            #[cfg(test)]
            PATH_SEARCHES.with(|count| count.set(count.get() + 1));
            gallop_by(params.len(), holds, hint)
        }
        .min(last);
        let (t0, t1) = (params[i], params[i + 1]);
        let (d0, d1) = (distances[i], distances[i + 1]);
        let local = if t1 != t0 {
            d0 + (t - t0) / (t1 - t0) * (d1 - d0)
        } else {
            d0
        };
        local.is_finite().then_some(EllipseForm {
            t,
            sample: i,
            local,
            ..*self
        })
    }

    /// The parameter at the point, its sign turned where it falls along
    /// the path: what a step along the form is taken from.
    pub(crate) fn parameter(&self) -> f32 {
        self.t * self.forward
    }

    /// How far on, by the parameter in the way the path runs, the table
    /// `(params, _)` of its stretch ends.
    pub(crate) fn to_end(self, (params, _): (&[f32], &[f32])) -> f32 {
        params
            .last()
            .map_or(0.0, |end| ((end - self.t) * self.forward).max(0.0))
    }

    /// How far into its stretch the point lies.
    pub(crate) fn local(&self) -> f32 {
        self.local
    }

    /// The stretch whose table it reads.
    pub(crate) fn stretch(&self) -> usize {
        self.stretch
    }
}

/// A point of the offset curve as a form of it answers it (#309,
/// [`EllipseForm::on`], [`CornerForm::at`]): the point, the outward
/// normal there, the way the point moves along the path and its velocity,
/// a unit of the form's own measure along it.
#[derive(Copy, Clone, Debug)]
pub(crate) struct FormPoint {
    pub(crate) point: Vec2,
    pub(crate) normal: Vec2,
    pub(crate) moves: Vec2,
    pub(crate) velocity: Vec2,
}

/// The offset curve round a sharp corner outward, as
/// [`ArcPath::offset_at`] walks it (#309): the side before's offset, the
/// sweep round the corner's point at the offset, and the side after's,
/// over half of each side — so a point anywhere in that stretch is its
/// arithmetic, no lookup.
#[derive(Copy, Clone, Debug)]
pub(crate) struct CornerForm {
    corner: Corner,
    offset: f32,
    /// The half width of the corner's stretch, and its sweep's length.
    w: f32,
    sweep: f32,
    /// The path's length and winding, what a point is unwrapped by.
    length: f32,
    winding: f32,
}

impl CornerForm {
    /// The curve's point at `s` along the path, its outward normal, the
    /// way it moves and its velocity a unit of arc length along the path
    /// ([`FormPoint`]): `None` past half of either side, where it no
    /// longer holds.
    ///
    /// Cost: O(1), no path lookup.
    pub(crate) fn at(&self, s: f32) -> Option<FormPoint> {
        let s = s.rem_euclid(self.length);
        let mut from = s - self.corner.at;
        if from > 0.5 * self.length {
            from -= self.length;
        } else if from < -0.5 * self.length {
            from += self.length;
        }
        if !(from >= -0.5 * self.corner.sides.0 && from <= 0.5 * self.corner.sides.1) {
            return None;
        }
        let outward = |tangent: Vec2| Vec2::new(tangent.y, -tangent.x) * self.winding;
        if from.abs() < self.w {
            // The stretch round the corner walks its sides' offsets and the
            // sweep at one speed: the sweep is `offset` round the corner's
            // point, so its point moves along it as fast as along a side.
            let on = swept_point(&self.corner, self.offset, self.w, self.sweep, from, outward);
            let speed = (2.0 * self.w + self.sweep) / (2.0 * self.w);
            return Some(FormPoint {
                point: on.point,
                normal: on.normal,
                moves: on.moves,
                velocity: on.moves * speed,
            });
        }
        let dir = if from < 0.0 {
            self.corner.before
        } else {
            self.corner.after
        };
        let normal = outward(dir);
        Some(FormPoint {
            point: self.corner.point + dir * from + normal * self.offset,
            normal,
            moves: dir,
            velocity: dir,
        })
    }

    /// Whether `s` lies within the corner's stretch, where its sides'
    /// offsets and its sweep are walked: not on a side's offset.
    pub(crate) fn swept(&self, s: f32) -> bool {
        let s = s.rem_euclid(self.length);
        let mut from = s - self.corner.at;
        if from > 0.5 * self.length {
            from -= self.length;
        } else if from < -0.5 * self.length {
            from += self.length;
        }
        from.abs() < self.w
    }

    /// How far past `s` along the path the form holds.
    pub(crate) fn reach(&self, s: f32) -> f32 {
        let s = s.rem_euclid(self.length);
        let mut from = s - self.corner.at;
        if from > 0.5 * self.length {
            from -= self.length;
        } else if from < -0.5 * self.length {
            from += self.length;
        }
        (0.5 * self.corner.sides.1 - from).max(0.0)
    }
}

impl ArcPath {
    /// Collect stretches, dropping those that have no length or answer a
    /// point that is not finite, so every point the path answers is
    /// finite: an outline or curve with no finite stretch is an empty
    /// path, and one with some keeps only those. An `origin` that is not
    /// finite is replaced by `Vec2::ZERO`. Geometry is checked at load;
    /// this keeps a hand-built or fuzzed one from placing glyphs at `NaN`.
    ///
    /// **The one place a path's length is held to [`MAX_PATH_LENGTH`]**
    /// (#363): every path — a closed outline, a frame's halves, a
    /// directional ring's, an open path, a pitched one — is built here.
    /// Its stretches are summed in `f64`, each as long as it counts toward
    /// the limit ([`Stretch::span`]), the dropped ones too: a stretch too
    /// long for its length to be an `f32` is dropped as not walkable, and
    /// is the longest of all. A path whose sum is past the limit keeps no
    /// stretch — it is an empty path, at its origin — and says so
    /// ([`too_long`](Self::too_long)), for what lays it to report.
    fn from_stretches(stretches: impl IntoIterator<Item = Stretch>, origin: Vec2, winding: f32) -> Self {
        let mut path = ArcPath {
            stretches: Vec::new(),
            starts: Vec::new(),
            length: 0.0,
            origin: if origin.is_finite() { origin } else { Vec2::ZERO },
            winding,
            table_samples: 0,
            cursor: Cell::new(0),
            corners: Vec::new(),
            reads: Cell::new(0),
            too_long: false,
        };
        let mut long = 0.0_f64;
        for stretch in stretches {
            if let Stretch::Table { params, .. } = &stretch {
                path.table_samples += params.len();
            }
            // A span that is not a number, or below none, is no length.
            let span = stretch.span();
            if span > 0.0 {
                long += span;
            }
            let len = stretch.len();
            if stretch.is_walkable() {
                path.starts.push(path.length);
                path.length += len;
                path.stretches.push(stretch);
            }
        }
        if long > f64::from(MAX_PATH_LENGTH) {
            path.stretches.clear();
            path.starts.clear();
            path.length = 0.0;
            path.too_long = true;
        }
        path.corners = path.find_corners();
        path
    }

    /// The sharp corners of a closed path ([`Corner`]): each meeting of
    /// a straight stretch with the next straight one, across the seam
    /// too, where the direction of travel turns by more than
    /// [`CORNER_TURN`]. A straight side met by a corner arc turns
    /// smoothly into it, however small its radius. Each corner's
    /// [`sides`](Corner::sides) are its sides' whole lengths: every
    /// straight stretch in line with the one beside it, the seam's two
    /// included, where a path started part way along a side cuts it in
    /// two (#308: round a sharp rectangle started at the middle of its
    /// left side, as a frame's halves are, a side read as its stretch
    /// alone was half its length, and the curve inside each of its
    /// corners stepped by as much as the cap fell short).
    ///
    /// Cost: O(stretches), and O(stretches) more for each corner's sides.
    fn find_corners(&self) -> Vec<Corner> {
        let n = self.stretches.len();
        if self.winding == 0.0 || n < 2 {
            return Vec::new();
        }
        // The length of the straight side stretch `k` lies on, running
        // on from it `step` stretches at a time (`n − 1` back, `1` on)
        // over every straight stretch in line with it, `stop` excluded.
        let side_through = |k: usize, step: usize, stop: usize| {
            let Stretch::Line { dir, len, .. } = &self.stretches[k] else {
                return 0.0;
            };
            let mut long = *len;
            let mut at = k;
            for _ in 1..n {
                at = (at + step) % n;
                if at == stop || at == k {
                    break;
                }
                match &self.stretches[at] {
                    Stretch::Line { dir: d, len, .. }
                        if d.perp_dot(*dir).atan2(d.dot(*dir)).abs() <= CORNER_TURN =>
                    {
                        long += len;
                    }
                    _ => break,
                }
            }
            long
        };
        let mut corners = Vec::new();
        for i in 0..n {
            let Stretch::Line {
                from,
                dir: before,
                len: side_before,
            } = &self.stretches[i]
            else {
                continue;
            };
            // The arcs after the side, about one center, and the side
            // after them.
            let mut j = (i + 1) % n;
            let (mut bend, mut center, mut radius, mut arced) = (0.0_f32, None::<Vec2>, 0.0_f32, 0.0_f32);
            while let Stretch::Arc {
                center: c,
                radius: r,
                turn,
                len,
                ..
            } = &self.stretches[j]
            {
                if center.is_some_and(|was| was.distance(*c) > CORNER_TURN * r.max(1.0)) || j == i {
                    break;
                }
                (bend, center, radius) = (bend + len, Some(*c), *r);
                arced += turn * len / r;
                j = (j + 1) % n;
            }
            let Stretch::Line { dir: after, .. } = &self.stretches[j] else {
                continue;
            };
            let sharp = center.is_none();
            let turn = if sharp {
                before.perp_dot(*after).atan2(before.dot(*after))
            } else {
                arced
            };
            if turn.is_finite() && (!sharp || turn.abs() > CORNER_TURN) {
                let start = (i + 1) % n;
                corners.push(Corner {
                    at: if start == 0 { 0.0 } else { self.starts[start] },
                    bend,
                    point: center.unwrap_or(*from + *before * *side_before),
                    radius,
                    before: *before,
                    after: *after,
                    turn,
                    sides: (side_through(i, n - 1, j), side_through(j, 1, i)),
                });
            }
        }
        corners.sort_by(|a, b| a.at.total_cmp(&b.at));
        corners
    }

    /// `outline` walked once around from `start` in `direction`, its
    /// curved stretches tabled no coarser than `spacing` (#239 §3).
    ///
    /// A rounded rectangle is four sides, each a straight stretch
    /// followed clockwise by the corner after it; the start sits at `at`
    /// along its side's straight stretch (top runs left to right, right
    /// top to bottom, bottom right to left, left bottom to top). An
    /// ellipse starts at the parametric angle `at` of the way through
    /// its side's quarter (top 225°–315°, right 315°–405°, bottom
    /// 45°–135°, left 135°–225°).
    ///
    /// How long an ellipse that is not a circle measures, at any distance
    /// from the origin (#356): its table's last distance, the sum in `f64`
    /// of the chords between its points at the table's `count + 1` angles
    /// `φ` (each an `f32`), found from its center as its radii by the
    /// cosine and sine of `φ` in `f64` ([`Local`]), and rounded once to
    /// `f32`. Against `L`, the length in exact arithmetic of the polygon
    /// through the ellipse its `f32` center and radii make, at those
    /// angles, it is within `2⁻²⁴·L`, the last rounding, and
    /// `(count + 1)·2⁻⁴⁷·(R + L)` more, where `R` is its larger radius:
    /// each point within a few `f64` roundings of `R`, each chord and each
    /// partial sum within one of their own, the sample count how many add
    /// up — at most [`MAX_TABLE_SAMPLES`] + 1 samples, so just over
    /// `2⁻²⁷·(R + L)`. It depends on the ellipse's size and never on where
    /// its center lies. Summed between its points in coordinates as large
    /// as its center, as it was, it counted their rounding as perimeter:
    /// 7% to 16% long 10⁷ from the origin, from 24% short to 31% long at
    /// 10⁸, and at 10¹⁰ more than twice as long or nothing at all. Its
    /// points are unchanged: its center plus its radii by the cosine and
    /// sine of `φ`, in `f32`. A circle's length is its radius times a turn,
    /// in `f32`.
    ///
    /// An outline longer than [`MAX_PATH_LENGTH`] is no path: it has no
    /// length and says it is too long ([`too_long`](Self::too_long), #363).
    /// So every point a closed path answers is finite: an ellipse sets a
    /// point past the largest `f32` only where a radius is at least half
    /// the spacing of the floats there, some 10³¹, and its table is then
    /// far longer than the limit.
    ///
    /// Cost: O(1) for a rounded rectangle or a circle; one table of
    /// `O(perimeter / spacing)` samples, at most [`MAX_TABLE_SAMPLES`],
    /// for an ellipse.
    pub(crate) fn closed(outline: &Outline, start: StartPoint, direction: Direction, spacing: f32) -> Self {
        let turn = match direction {
            Direction::Clockwise => 1.0,
            Direction::CounterClockwise => -1.0,
        };
        let at = if start.at.is_nan() {
            0.0
        } else {
            start.at.clamp(0.0, 1.0)
        };
        let side = match start.edge {
            Edge::Top => 0,
            Edge::Right => 1,
            Edge::Bottom => 2,
            Edge::Left => 3,
        };
        match *outline {
            Outline::RoundedRect { rect, .. } => {
                let r = outline.corner_radius();
                let (min, max) = (rect.origin, rect.max());
                let sides = [
                    (Vec2::new(min.x + r, min.y), Vec2::new(max.x - r, min.y)),
                    (Vec2::new(max.x, min.y + r), Vec2::new(max.x, max.y - r)),
                    (Vec2::new(max.x - r, max.y), Vec2::new(min.x + r, max.y)),
                    (Vec2::new(min.x, max.y - r), Vec2::new(min.x, min.y + r)),
                ];
                let half_pi = std::f32::consts::FRAC_PI_2;
                // The corner after side `i`, and the angle it starts at
                // clockwise.
                let corners = [
                    (Vec2::new(max.x - r, min.y + r), -half_pi),
                    (Vec2::new(max.x - r, max.y - r), 0.0),
                    (Vec2::new(min.x + r, max.y - r), half_pi),
                    (Vec2::new(min.x + r, min.y + r), std::f32::consts::PI),
                ];
                let corner = |i: usize, clockwise: bool| {
                    let (center, angle) = corners[i];
                    Stretch::Arc {
                        center,
                        radius: r,
                        angle: if clockwise { angle } else { angle + half_pi },
                        turn: if clockwise { 1.0 } else { -1.0 },
                        len: r * half_pi,
                    }
                };
                let (a, b) = sides[side];
                let point = a + (b - a) * at;
                let mut stretches = Vec::with_capacity(9);
                if turn > 0.0 {
                    stretches.push(line(point, b));
                    for k in 0..4 {
                        stretches.push(corner((side + k) % 4, true));
                        if k < 3 {
                            let (from, to) = sides[(side + k + 1) % 4];
                            stretches.push(line(from, to));
                        }
                    }
                    stretches.push(line(a, point));
                } else {
                    stretches.push(line(point, a));
                    for k in 1..=4 {
                        stretches.push(corner((side + 4 - k) % 4, false));
                        if k < 4 {
                            let (from, to) = sides[(side + 4 - k) % 4];
                            stretches.push(line(to, from));
                        }
                    }
                    stretches.push(line(b, point));
                }
                ArcPath::from_stretches(stretches, point, turn)
            }
            Outline::Ellipse { rect } => {
                let center = rect.center();
                let radii = rect.size * 0.5;
                let quarter = [
                    (225.0_f32, 315.0_f32),
                    (315.0, 405.0),
                    (45.0, 135.0),
                    (135.0, 225.0),
                ][side];
                let phi = (quarter.0 + (quarter.1 - quarter.0) * at).to_radians();
                let param = Param::Ellipse { center, radii };
                let origin = param.point(phi);
                let tau = std::f32::consts::TAU;
                let stretch = match ellipse_walk(center, radii) {
                    EllipseWalk::Nothing => None,
                    EllipseWalk::Circle { radius } => Some(Stretch::Arc {
                        center,
                        radius,
                        angle: phi,
                        turn,
                        len: radius * tau,
                    }),
                    EllipseWalk::Table { speed } => table(param, phi, phi + turn * tau, speed, spacing),
                };
                ArcPath::from_stretches(stretch, origin, turn)
            }
        }
    }

    /// The samples [`ArcPath::closed`] builds `outline`'s tables with at
    /// `spacing`, wherever it starts and whichever way it runs, without
    /// building them: what [`table_samples`](Self::table_samples) of that
    /// path answers, to the sample. None for a rounded rectangle or a
    /// circle, whose stretches are lines and arcs; for any other ellipse
    /// with a finite center and radii, its one table's.
    ///
    /// Cost: O(1).
    pub(crate) fn closed_table_samples(outline: &Outline, spacing: f32) -> usize {
        let Outline::Ellipse { rect } = *outline else {
            return 0;
        };
        match ellipse_walk(rect.center(), rect.size * 0.5) {
            // `closed` walks from an angle in `0..=405°` through one
            // turn: from and to are finite, as `table_count` asks.
            EllipseWalk::Table { speed } => {
                table_count(speed, 0.0, std::f32::consts::TAU, spacing).map_or(0, |count| count + 1)
            }
            EllipseWalk::Nothing | EllipseWalk::Circle { .. } => 0,
        }
    }

    /// `path` — one curve, or a chain of curves each starting where the
    /// last ended — walked from its source end, each curve tabled no
    /// coarser than `spacing` unless it is a straight line.
    ///
    /// How long each curve measures, at any distance from the origin
    /// (#313, ruling B18.1 §6):
    ///
    /// - a line, the length of its end less its start, in `f32`: within
    ///   `2⁻²²·L` of `L`, the length of the line its two points make;
    /// - a Bézier, its table's last distance: the sum, in `f64`, of the
    ///   chords between its points at the table's `count + 1` parameters
    ///   `t = i / count` (each `t` an `f32`), found from its control
    ///   points' offsets from its start ([`Param::Curve`]), and rounded
    ///   once to `f32`. Against `L`, the length in exact arithmetic of
    ///   the polyline through the curve those `f32` control points make,
    ///   at those parameters, it is within `2⁻²⁴·L`, the last rounding,
    ///   and `(count + 1)·2⁻⁴⁷·(R + L)` more, where `R` is the farthest
    ///   control point's reach from the start: each point is found within
    ///   a few `f64` roundings of `R`, each chord and each partial sum
    ///   within one of their own, and the sample count is how many of
    ///   them add up. With at most [`MAX_TABLE_SAMPLES`] + 1 samples that
    ///   is under `2⁻²⁶·(R + L)`. It depends on the curve's size and
    ///   never on where it lies: the absolute arithmetic this replaced
    ///   summed rounding at the coordinates' magnitude, and a cubic 128
    ///   long 10⁹ from the origin measured 20,260. A polyline is no
    ///   longer than its curve, so `L` falls short of the curve by its
    ///   chords' error, which the spacing bounds.
    ///
    /// A point it returns ([`at`](Self::at)) is a Bézier's offset at its
    /// parameter added to its start in `f64` and rounded once: within half
    /// an `f32` ulp of the coordinate, and a few `f64` roundings of `R`,
    /// of where those control points put it. That is all an `f32`
    /// position carries: far from the origin, two glyphs whose places
    /// along the path are nearer than an ulp there land on one float, and
    /// are placed there.
    ///
    /// Curves that together count longer than [`MAX_PATH_LENGTH`] — a line
    /// by its length, a Bézier by its control polygon — are no path: it
    /// has no length and says it is too long ([`too_long`](Self::too_long),
    /// #363).
    ///
    /// Cost: O(1) a line; one table of `O(length / spacing)` samples, at
    /// most [`MAX_TABLE_SAMPLES`], a Bézier.
    pub(crate) fn open(path: &(impl AsRef<[Curve]> + ?Sized), spacing: f32) -> Self {
        let curves = path.as_ref();
        let origin = curves.first().map_or(Vec2::ZERO, |c| c.point(0.0));
        let stretches = curves.iter().filter_map(|curve| match *curve {
            Curve::Line(a, b) => Some(line(a, b)),
            _ => table(Param::curve(*curve), 0.0, 1.0, curve.speed_bound(), spacing),
        });
        ArcPath::from_stretches(stretches, origin, 0.0)
    }

    /// How far along the path, opened from `curves`, the one of index `k`
    /// begins: its end, past the last. O(`k`).
    pub(crate) fn begins(&self, curves: &[Curve], k: usize) -> f32 {
        let before = curves.iter().take(k);
        let kept = before.filter(|c| !matches!(c, Curve::Line(a, b) if a == b));
        self.starts.get(kept.count()).copied().unwrap_or(self.length)
    }

    /// How far along curve `k` of `curves`, the path opened from them, the
    /// place `s` along it lies, as the curve's own parameter: between two
    /// samples of a table, by their distances. Cost: O(`k`) and a binary
    /// search.
    fn parameter(&self, curves: &[Curve], k: usize, s: f32) -> f32 {
        let (from, to) = (self.begins(curves, k), self.begins(curves, k + 1));
        let share = |low: f32, high: f32, at: f32| {
            let share = (at - low) / (high - low);
            if share.is_finite() {
                share.clamp(0.0, 1.0)
            } else {
                0.0
            }
        };
        let index = self.starts.partition_point(|&start| start <= s).saturating_sub(1);
        match self.table(index) {
            Some((params, distances)) if matches!(curves[k], Curve::Quadratic(..) | Curve::Cubic(..)) => {
                let local = s - from;
                let next = distances.partition_point(|&d| d <= local);
                let next = next.clamp(1, distances.len().max(2) - 1);
                let t = share(distances[next - 1], distances[next], local);
                params[next - 1] + (params[next] - params[next - 1]) * t
            }
            _ => share(from, to, s),
        }
    }

    /// The path walked from its end to its start, through the tables it
    /// was built with: it builds none of its own
    /// ([`table_samples`](Self::table_samples) is 0).
    ///
    /// Cost: O(samples), copied.
    pub(crate) fn reversed(&self) -> Self {
        let turned = |stretch: &Stretch| match stretch {
            Stretch::Line { from, dir, len } => Stretch::Line {
                from: *from + *dir * *len,
                dir: -*dir,
                len: *len,
            },
            Stretch::Arc {
                center,
                radius,
                angle,
                turn,
                len,
            } => Stretch::Arc {
                center: *center,
                radius: *radius,
                angle: angle + turn * len / radius,
                turn: -turn,
                len: *len,
            },
            Stretch::Table {
                param,
                params,
                distances,
                ..
            } => Stretch::Table {
                param: *param,
                params: params.iter().rev().copied().collect(),
                distances: distances.iter().rev().map(|d| stretch.len() - d).collect(),
                cursor: Cell::new(0),
            },
        };
        let (end, _) = self.at(self.length);
        let mut path = ArcPath::from_stretches(self.stretches.iter().rev().map(turned), end, -self.winding);
        path.table_samples = 0;
        path
    }

    /// The path's length, `P`: finite, and at most [`MAX_PATH_LENGTH`] to
    /// the rounding of its stretches' `f32` sum — the limit is held on
    /// their sum in `f64`, and each of their additions in `f32` may round
    /// up by half a float there, far inside the slack the limit's
    /// derivation leaves.
    /// None for a path built longer than that, which keeps no stretch
    /// ([`too_long`](Self::too_long)).
    pub(crate) fn length(&self) -> f32 {
        self.length
    }

    /// Whether the outline or the curves the path was built from are
    /// longer than [`MAX_PATH_LENGTH`], as its build counts them
    /// (`from_stretches`): the path then has no stretch and no length, and
    /// what would be laid along it is not laid and says so
    /// (`RingLoss::TooLong`).
    ///
    /// Cost: O(1).
    pub(crate) fn too_long(&self) -> bool {
        self.too_long
    }

    /// How many samples were built into arc-length tables for this
    /// path, all told — those dropped as not walkable included: 0 for a
    /// path of lines and arcs, and for a curve that is not finite, which
    /// builds no table. What a test reads to hold the table spacing to its
    /// floor, and a non-finite curve to no work, without timing anything.
    pub(crate) fn table_samples(&self) -> usize {
        self.table_samples
    }

    /// How many times this path has been read: each point it has looked
    /// up ([`at`](Self::at)) — on its offset curve too, a corner's sweep
    /// or fold included ([`offset_in`](Self::offset_in)) — and each step a
    /// walk's memo answered in place of the lookups it would have taken
    /// ([`read`](Self::read)). What a `Repeat` ring's work is counted in
    /// (#310), and a frame's side ornament's lays (#313): every walk,
    /// measure and lay of a placement reads its path, a few times a
    /// cluster where the path runs straight and up to some thousands for
    /// an ornament's glyph whose ink is set where the path's floats barely
    /// move it.
    ///
    /// Cost: O(1).
    pub(crate) fn reads(&self) -> usize {
        self.reads.get()
    }

    /// Count one read of the path: a lookup, or a step answered from a
    /// walk's memo ([`reads`](Self::reads)).
    ///
    /// Cost: O(1).
    pub(crate) fn read(&self) {
        self.reads.set(self.reads.get().saturating_add(1));
    }

    /// The point `s` along the path and the unit direction of travel
    /// there. A closed path wraps around (`s` past its length is a
    /// second lap); an open path holds its ends, so walking off one
    /// keeps its end direction.
    ///
    /// Cost: two binary searches (the stretch, then a table's sample).
    pub(crate) fn at(&self, s: f32) -> (Vec2, Vec2) {
        let (point, tangent, _) = self.at_in(s);
        (point, tangent)
    }

    /// [`at`](Self::at), and the stretch the point lies in with how far
    /// into it, by arc length: `None` for an empty path.
    ///
    /// Cost: [`at`](Self::at)'s.
    fn at_in(&self, s: f32) -> (Vec2, Vec2, Option<(usize, f32)>) {
        #[cfg(test)]
        PATH_LOOKUPS.with(|count| count.set(count.get() + 1));
        self.read();
        if self.stretches.is_empty() {
            return (self.origin, Vec2::X, None);
        }
        let s = if self.winding != 0.0 {
            s.rem_euclid(self.length)
        } else {
            s.clamp(0.0, self.length)
        };
        let index = at_or_below(&self.starts, s, &self.cursor);
        let local = s - self.starts[index];
        let (point, tangent) = self.stretches[index].at(local);
        (point, tangent, Some((index, local)))
    }

    /// Where along the path the point nearest `p` lies — across the seam
    /// of a closed path, the result in `0.0..length`; on an open one
    /// within its ends — found stretch by stretch, the nearest of them
    /// kept, ties to the lowest place:
    ///
    /// - a side or an arc, exactly ([`Stretch::nearest_on`]);
    /// - a table (an ellipse's quarter, a Bézier), from its samples: each
    ///   sample no further from `p` than the nearest sample is and the
    ///   table's widest spacing, refined by a golden-section search
    ///   between its two neighbors. The nearest point lies between two
    ///   neighboring samples at most that spacing apart along the curve,
    ///   so one of them is within half of it of the point, and no further
    ///   from `p` than the point's distance and half the spacing — a
    ///   sample so searched, whose neighbors bracket the point. The search
    ///   finds the nearest point of a bracket where the distance from `p`
    ///   falls to one least value and rises after it within the bracket's
    ///   two spacings, as it does on a table sampled finer than its curve
    ///   bends. That is sufficient, and not shown to be necessary: at the
    ///   tips of a thin ellipse the curve bends far more tightly than its
    ///   samples lie apart, and this argument does not cover them.
    ///
    /// So a point by a thin outline is never found on its far side, as a
    /// sampling of the whole path at a fixed count found it where the
    /// samples lay further apart than the outline is thick. `0.0` for an
    /// empty path or a `p` that is not finite.
    ///
    /// Cost: O(stretches), each table's samples read twice, and
    /// 2 × [`NEAREST_ROUNDS`] lookups for each sample searched; no
    /// allocation.
    pub(crate) fn nearest(&self, p: Vec2) -> f32 {
        // A length that is not a number is no length either.
        if self.stretches.is_empty()
            || self.length.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater)
            || !p.is_finite()
        {
            return 0.0;
        }
        // Measured so that a point further off than the root of the
        // largest `f32`, whose squared distances pass every `f32`, still
        // tells near from far.
        let distance = |q: Vec2| length_of(q - p);
        let mut best: Option<(f32, f32)> = None;
        let mut keep = |d: f32, s: f32| {
            if best.is_none_or(|(near, at)| d < near || (d == near && s < at)) {
                best = Some((d, s));
            }
        };
        for (stretch, &start) in self.stretches.iter().zip(&self.starts) {
            if let Some((t, at)) = stretch.nearest_on(p) {
                keep(distance(at), start + t);
                continue;
            }
            let Stretch::Table {
                param,
                params,
                distances,
                ..
            } = stretch
            else {
                continue;
            };
            let samples = || {
                params
                    .iter()
                    .zip(distances)
                    .map(|(&t, &s)| (distance(param.point(t)), s))
            };
            let least = samples().map(|(d, _)| d).fold(f32::INFINITY, f32::min);
            let widest = distances.windows(2).map(|w| w[1] - w[0]).fold(0.0_f32, f32::max);
            let ratio = 0.5 * (5.0_f32.sqrt() - 1.0);
            for (j, (d, s)) in samples().enumerate() {
                if d.total_cmp(&(least + widest)).is_gt() {
                    continue;
                }
                keep(d, start + s);
                let mut low = distances[j.saturating_sub(1)];
                let mut high = distances[(j + 1).min(distances.len() - 1)];
                let along = |s: f32| distance(stretch.at(s).0);
                for _ in 0..NEAREST_ROUNDS {
                    let a = high - ratio * (high - low);
                    let b = low + ratio * (high - low);
                    if along(a) <= along(b) {
                        high = b;
                    } else {
                        low = a;
                    }
                }
                let found = 0.5 * (low + high);
                keep(along(found), start + found);
            }
        }
        let s = best.map_or(0.0, |(_, s)| s);
        if self.winding != 0.0 {
            s.rem_euclid(self.length)
        } else {
            s.clamp(0.0, self.length)
        }
    }

    /// Where along the path the point `p` lies, for a point of the
    /// outline the path was built from — one its own geometry answers,
    /// such as a support point ([`Outline::support`]) — found from each
    /// stretch's geometry: the nearest place of a side, a corner or a
    /// circle, as [`nearest`](Self::nearest) finds it
    /// ([`Stretch::nearest_on`]), and its parameter on an ellipse's table,
    /// held to the table's ends; of the stretches, the one it lies nearest,
    /// ties to the lowest place. At no path lookup (ruling R43), where
    /// `nearest` walks each table's samples and searches between the
    /// nearest of them. `None` where a stretch has no such form — a
    /// Bézier's table — or `p` is not finite, for `nearest` to answer
    /// instead; `0.0` for an empty path, as `nearest` answers.
    ///
    /// Cost: O(stretches), and a binary search of an ellipse's table.
    pub(crate) fn locate(&self, p: Vec2) -> Option<f32> {
        if !p.is_finite() {
            return None;
        }
        if self.stretches.is_empty() {
            return Some(0.0);
        }
        let tau = std::f32::consts::TAU;
        let mut best: Option<(f32, f32)> = None;
        for (stretch, &start) in self.stretches.iter().zip(&self.starts) {
            let (local, at) = match stretch {
                Stretch::Table {
                    param: Param::Ellipse { center, radii },
                    params,
                    distances,
                    ..
                } => {
                    let (Some(&first), Some(&last)) = (params.first(), params.last()) else {
                        continue;
                    };
                    let rising = last >= first;
                    let phi = ((p.y - center.y) / radii.y).atan2((p.x - center.x) / radii.x);
                    // The parameter's turn the table walks.
                    let sign = if rising { 1.0 } else { -1.0 };
                    let phi = first + ((phi - first) * sign).rem_euclid(tau) * sign;
                    let below = |t: f32| if rising { t <= phi } else { t >= phi };
                    let i = params
                        .partition_point(|&t| below(t))
                        .saturating_sub(1)
                        .min(params.len().saturating_sub(2));
                    let (t0, t1) = (params[i], params[(i + 1).min(params.len() - 1)]);
                    let (d0, d1) = (distances[i], distances[(i + 1).min(distances.len() - 1)]);
                    let frac = if t1 != t0 {
                        ((phi - t0) / (t1 - t0)).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let local = d0 + (d1 - d0) * frac;
                    let point = Param::Ellipse {
                        center: *center,
                        radii: *radii,
                    }
                    .point(t0 + (t1 - t0) * frac);
                    (local, point)
                }
                _ => stretch.nearest_on(p)?,
            };
            // Measured so that a point further off than the root of the
            // largest `f32`, whose squared distances pass every `f32`,
            // still tells near from far.
            let d = length_of(at - p);
            if best.is_none_or(|(near, _)| d < near) {
                best = Some((d, start + local));
            }
        }
        best.map(|(_, s)| s)
    }

    /// The semi-axes of the closed path's bends, each a quarter of one
    /// ellipse about a center of its own (#400): an ellipse's own radii;
    /// a rounded rectangle's corner radius, both, which is one all round;
    /// none for a sharp rectangle and a path of no length.
    ///
    /// Cost: O(1): a closed outline is nine stretches at most.
    pub(crate) fn bend_axes(&self) -> Vec2 {
        self.stretches
            .iter()
            .find_map(|stretch| match stretch {
                Stretch::Arc { radius, .. } => Some(Vec2::splat(*radius)),
                Stretch::Table {
                    param: Param::Ellipse { radii, .. },
                    ..
                } => Some(*radii),
                _ => None,
            })
            .unwrap_or(Vec2::ZERO)
    }

    /// The outward unit normal beside `tangent`, for a closed path: the
    /// direction of travel turned a quarter toward the outside. Zero for
    /// an open path, which has no outside.
    pub(crate) fn outward(&self, tangent: Vec2) -> Vec2 {
        Vec2::new(tangent.y, -tangent.x) * self.winding
    }

    /// The point at `s` of the path's offset curve at `offset` along its
    /// outward normal (inward for a negative `offset`, #308): `p(s) +
    /// offset · n(s)`, exactly, wherever the path has one normal and the
    /// offset does not pass the radius of a bend inward — its sides, its
    /// arcs, an ellipse's table, whose points and directions are the
    /// curve's own. An offset inward past an ellipse's radius of curvature,
    /// at the tips of one fifty times as wide as tall, folds back there as
    /// a parallel curve does.
    ///
    /// **Sharp corners, outward.** At a sharp corner ([`Corner`]) the path
    /// has no one normal, and the curve sweeps round the corner at `offset`
    /// from it, from the side before's normal to the side after's. That
    /// sweep has no length along the path, so it is given some: the stretch
    /// within `w` of the corner — `w` half the sweep's own length, at most
    /// half of either side — walks the offset curve's side before, its
    /// sweep and its side after at one speed, `(2w + |offset|·|turn|) /
    /// 2w`. So the point moves continuously as `s` moves through a corner,
    /// never jumping from one side's offset to the other's, and every point
    /// lies on the curve.
    ///
    /// **Bends, inward.** Inside a corner — a sharp one, or a rounded one
    /// whose radius the offset passes — the two sides' offsets cross before
    /// they reach it, at the corner of the curve inside, `X`, and what lies
    /// past it of either, and round the bend between, folds back over the
    /// outline: the stretch of the path from where either side's offset
    /// reaches `X`, `|radius + offset|·tan(|turn| / 2)` before the bend and
    /// after it, at most half of either side, is the point `X` throughout,
    /// its normal turning from the side before's to the side after's. A
    /// bend that turns by half a turn or more, the end of an outline thinner
    /// than twice the offset, has no such corner, and folds.
    ///
    /// With no offset it is the path itself.
    ///
    /// Every bend of a closed outline turns with its winding: it is
    /// convex, both [`Outline`] kinds being so. A concave corner would want
    /// the other branches — outward offsets crossing there, inward ones
    /// sweeping — and is not handled.
    ///
    /// Cost: one path lookup; within a corner's stretch none, but its
    /// arithmetic, counted as one — a lookup and a read of the path
    /// ([`reads`](Self::reads)) either way, what a frame's side ornament
    /// counts its lays' work in (#313).
    pub(crate) fn offset_at(&self, s: f32, offset: f32) -> OffsetPoint {
        self.offset_in(s, offset).0
    }

    /// [`offset_at`](Self::offset_at), and where on the path the point
    /// lies ([`OffsetIn`]), for [`bend_of`](Self::bend_of) to tell how the
    /// curve bends on from there only where a caller reads it (#309): a
    /// caller that wants the point does none of the bend's work.
    ///
    /// Cost: [`offset_at`](Self::offset_at)'s.
    pub(crate) fn offset_in(&self, s: f32, offset: f32) -> (OffsetPoint, OffsetIn) {
        if self.winding != 0.0 && offset != 0.0 && self.length > 0.0 {
            let s = s.rem_euclid(self.length);
            // Signed, across the seam, from `at`.
            let from_at = |at: f32| {
                let from = s - at;
                if from > 0.5 * self.length {
                    from - self.length
                } else if from < -0.5 * self.length {
                    from + self.length
                } else {
                    from
                }
            };
            for (index, corner) in self.corners.iter().enumerate() {
                let half_turn = 0.5 * corner.turn.abs();
                let inside = corner.radius + offset;
                if offset < 0.0 && inside < 0.0 && half_turn < INSIDE_TURN {
                    let t = (-inside * half_turn.tan())
                        .min(0.5 * corner.sides.0)
                        .min(0.5 * corner.sides.1);
                    let reach = 0.5 * corner.bend + t;
                    let from = from_at(corner.at + 0.5 * corner.bend);
                    if reach > 0.0 && from.abs() < reach && reach.is_finite() {
                        #[cfg(test)]
                        PATH_LOOKUPS.with(|count| count.set(count.get() + 1));
                        self.read();
                        return (
                            self.inside(corner, inside, half_turn, (from + reach) / (2.0 * reach)),
                            OffsetIn::Folded,
                        );
                    }
                    continue;
                }
                if corner.radius > 0.0 || offset < 0.0 {
                    continue;
                }
                let sweep = offset * corner.turn.abs();
                let w = (0.5 * sweep).min(0.5 * corner.sides.0).min(0.5 * corner.sides.1);
                if !(w > 0.0 && sweep.is_finite()) {
                    continue;
                }
                let from = from_at(corner.at);
                if from.abs() >= w {
                    continue;
                }
                #[cfg(test)]
                PATH_LOOKUPS.with(|count| count.set(count.get() + 1));
                self.read();
                return (
                    self.swept(corner, offset, w, sweep, from),
                    OffsetIn::Swept {
                        corner: index,
                        w,
                        sweep,
                        from,
                        s,
                    },
                );
            }
        }
        let (point, tangent, inside) = self.at_in(s);
        let normal = self.outward(tangent);
        let on = OffsetPoint {
            point: point + normal * offset,
            moves: tangent,
            normal,
        };
        let at = inside.map_or(OffsetIn::Folded, |(index, local)| OffsetIn::Stretch {
            index,
            local,
        });
        (on, at)
    }

    /// How the offset curve at `offset` bends on from the point
    /// [`offset_in`](Self::offset_in) found `at` ([`Bend`], #309): `None`
    /// inside a bend inward, whose curve is one point there, or on an
    /// empty path. What the closed-form layer reads where it takes a form,
    /// and nothing else does.
    ///
    /// Cost: O(corners) for the bend's reach, and on an ellipse's table a
    /// search of its samples; no path lookup.
    pub(crate) fn bend_of(&self, at: OffsetIn, offset: f32) -> Option<Bend> {
        match at {
            OffsetIn::Folded => None,
            OffsetIn::Swept {
                corner,
                w,
                sweep,
                from,
                s,
            } => swept_bend(&self.corners[corner], w, sweep, from).map(|bend| Bend {
                corner: self.corner_form(s, offset),
                ..bend
            }),
            OffsetIn::Stretch { index, local } => self.bend(index, local, offset),
        }
    }

    /// The table of stretch `index`, its samples' parameters and
    /// distances: `None` for a side or an arc (#309, [`EllipseForm::walked`]).
    pub(crate) fn table(&self, index: usize) -> Option<(&[f32], &[f32])> {
        match self.stretches.get(index)? {
            Stretch::Table {
                params, distances, ..
            } => Some((params, distances)),
            _ => None,
        }
    }

    /// The bend of the offset curve at `offset` from `local` into stretch
    /// `index` ([`Bend`]): a side's none, an arc's its turn over its
    /// radius; held to the stretch's end and to where the curve next comes
    /// within a corner's stretch ([`offset_at`](Self::offset_at)), which
    /// has a form of its own.
    fn bend(&self, index: usize, local: f32, offset: f32) -> Option<Bend> {
        let stretch = &self.stretches[index];
        let curvature = match stretch {
            Stretch::Line { .. } => Some(0.0),
            Stretch::Arc { radius, turn, .. } => Some(turn / radius),
            Stretch::Table { .. } => None,
        };
        let mut holds = stretch.len() - local;
        if self.winding != 0.0 && offset != 0.0 && self.length > 0.0 {
            let s = self.starts[index] + local;
            for corner in &self.corners {
                let half_turn = 0.5 * corner.turn.abs();
                let inside = corner.radius + offset;
                let (middle, reach) = if offset < 0.0 && inside < 0.0 && half_turn < INSIDE_TURN {
                    let t = (-inside * half_turn.tan())
                        .min(0.5 * corner.sides.0)
                        .min(0.5 * corner.sides.1);
                    (corner.at + 0.5 * corner.bend, 0.5 * corner.bend + t)
                } else if corner.radius > 0.0 || offset < 0.0 {
                    continue;
                } else {
                    let sweep = offset * corner.turn.abs();
                    (
                        corner.at,
                        (0.5 * sweep).min(0.5 * corner.sides.0).min(0.5 * corner.sides.1),
                    )
                };
                // How far on, round the seam, the corner's stretch begins.
                let ahead = (middle - reach - s).rem_euclid(self.length);
                holds = holds.min(ahead);
            }
        }
        let corner = match stretch {
            Stretch::Line { .. } => self.corner_form(self.starts[index] + local, offset),
            _ => None,
        };
        let ellipse = match stretch {
            Stretch::Table {
                param: Param::Ellipse { center, radii },
                params,
                distances,
                cursor,
            } => {
                // The parameter the lookup just read, from the sample its
                // cursor holds.
                let last = distances.len().saturating_sub(2);
                let i = at_or_below(distances, local, cursor).min(last);
                let (d0, d1) = (distances[i], distances[i + 1]);
                let (t0, t1) = (params[i], params[i + 1]);
                let frac = if d1 > d0 {
                    ((local - d0) / (d1 - d0)).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                Some(EllipseForm {
                    center: *center,
                    radii: *radii,
                    t: t0 + (t1 - t0) * frac,
                    forward: if t1 >= t0 { 1.0 } else { -1.0 },
                    offset,
                    winding: self.winding,
                    stretch: index,
                    sample: i,
                    local,
                })
            }
            _ => None,
        };
        (curvature.is_none_or(f32::is_finite) && holds.is_finite()).then_some(Bend {
            curvature,
            speed: 1.0,
            holds,
            corner,
            ellipse,
        })
    }

    /// The form of the offset curve at `offset` round the sharp corner
    /// outward whose stretch `s` lies within half a side of ([`CornerForm`],
    /// #309) — of two, at a side's middle, the one that holds further on:
    /// the corner ahead's — `None` on an open path, inward, or away from
    /// every such corner.
    ///
    /// Cost: O(corners).
    fn corner_form(&self, s: f32, offset: f32) -> Option<CornerForm> {
        if self.winding == 0.0 || !offset.gt(&0.0) || !self.length.gt(&0.0) {
            return None;
        }
        let forms = self.corners.iter().filter_map(|corner| {
            if corner.radius > 0.0 {
                return None;
            }
            let sweep = offset * corner.turn.abs();
            let w = (0.5 * sweep).min(0.5 * corner.sides.0).min(0.5 * corner.sides.1);
            if !(w > 0.0 && sweep.is_finite()) {
                return None;
            }
            let form = CornerForm {
                corner: *corner,
                offset,
                w,
                sweep,
                length: self.length,
                winding: self.winding,
            };
            form.at(s).map(|_| form)
        });
        forms.max_by(|a, b| a.reach(s).total_cmp(&b.reach(s)))
    }

    /// [`offset_at`](Self::offset_at) inside `corner`, its offset past the
    /// bend's radius by `inside` (negative), `frac` of the way through the
    /// stretch that is the inside curve's corner `X`.
    fn inside(&self, corner: &Corner, inside: f32, half_turn: f32, frac: f32) -> OffsetPoint {
        let (n1, n2) = (self.outward(corner.before), self.outward(corner.after));
        let bisector = (n1 + n2).normalize_or_zero();
        let point = corner.point + bisector * (inside / half_turn.cos());
        OffsetPoint {
            point,
            moves: (corner.before + corner.after).normalize_or_zero(),
            normal: n1.lerp(n2, frac.clamp(0.0, 1.0)).normalize_or_zero(),
        }
    }

    /// [`offset_at`](Self::offset_at) within `w` of the sharp `corner`
    /// outward, `from` past it (negative before it), its sweep `sweep`
    /// long.
    fn swept(&self, corner: &Corner, offset: f32, w: f32, sweep: f32, from: f32) -> OffsetPoint {
        swept_point(corner, offset, w, sweep, from, |tangent| self.outward(tangent))
    }
}

/// [`ArcPath::swept`]'s point, its outward normal by `outward`.
fn swept_point(
    corner: &Corner,
    offset: f32,
    w: f32,
    sweep: f32,
    from: f32,
    outward: impl Fn(Vec2) -> Vec2,
) -> OffsetPoint {
    // How far along the offset curve's stretch round the corner.
    let along = (from + w) / (2.0 * w) * (2.0 * w + sweep);
    let side = |dir: Vec2, by: f32| {
        let normal = outward(dir);
        OffsetPoint {
            point: corner.point + dir * by + normal * offset,
            moves: dir,
            normal,
        }
    };
    if along <= w {
        side(corner.before, along - w)
    } else if along >= w + sweep {
        side(corner.after, along - w - sweep)
    } else {
        let (sin, cos) = (corner.turn * (along - w) / sweep).sin_cos();
        let turned = Vec2::new(
            corner.before.x * cos - corner.before.y * sin,
            corner.before.x * sin + corner.before.y * cos,
        );
        let normal = outward(turned);
        OffsetPoint {
            point: corner.point + normal * offset,
            moves: turned,
            normal,
        }
    }
}

/// The bend of the offset curve within `w` of the sharp `corner` outward,
/// `from` past it, its sweep `sweep` long ([`ArcPath::bend_of`],
/// #309): the stretch walks the side before's offset, the sweep round the
/// corner and the side after's at one speed ([`ArcPath::offset_at`]), so
/// a side's is no curvature and the sweep's its turn over its length, each
/// at that speed, held to where the one walked ends.
fn swept_bend(corner: &Corner, w: f32, sweep: f32, from: f32) -> Option<Bend> {
    let speed = (2.0 * w + sweep) / (2.0 * w);
    let along = (from + w) / (2.0 * w) * (2.0 * w + sweep);
    // Where, from the corner, the walk leaves the side before and reaches
    // the side after, and where the stretch ends.
    let ends = [w / speed - w, (w + sweep) / speed - w, w];
    let (curvature, end) = if along <= w {
        (0.0, ends[0])
    } else if along >= w + sweep {
        (0.0, ends[2])
    } else {
        (corner.turn / sweep * speed, ends[1])
    };
    let holds = end - from;
    (speed.is_finite() && curvature.is_finite() && holds > 0.0).then_some(Bend {
        curvature: Some(curvature),
        speed,
        holds,
        corner: None,
        ellipse: None,
    })
}

/// How far, in radians, the direction of travel must turn where two
/// straight stretches meet for the meeting to be a sharp corner
/// ([`ArcPath::offset_at`]): a millionth, past the float error of two
/// stretches of one straight side.
const CORNER_TURN: f32 = 1e-6;

/// The most half a bend's turn may be, in radians, for the offsets of its
/// sides inside it to cross at a corner of the inside curve
/// ([`ArcPath::offset_at`]): a hair short of a quarter turn, past which
/// the two sides run back side by side and their offsets inside meet far
/// off or never.
pub(crate) const INSIDE_TURN: f32 = 0.49 * std::f32::consts::PI;

/// `v`'s length, finite wherever it is: [`Vec2::length`], or, for a
/// vector longer than `√f32::MAX` (about `1.8e19`) — whose squared
/// length passes every `f32`, so `Vec2::length` answers infinity — the
/// length measured scaled down by its largest component. Every shorter
/// vector measures as `Vec2::length` measures it, to the bit.
///
/// No two points of a path placement lays are that far apart
/// ([`MAX_PATH_LENGTH`]). What is: a stretch of a path being built,
/// measured here before the path is found too long; the derivative of a
/// cubic, three times a leg of it ([`direction_of`]); and a point as far
/// from a path as [`ArcPath::nearest`] may be asked about.
///
/// Cost: O(1).
pub(crate) fn length_of(v: Vec2) -> f32 {
    let length = v.length();
    let largest = v.abs().max_element();
    if length.is_finite() || !(largest > 0.0 && largest.is_finite()) {
        length
    } else {
        largest * (v / largest).length()
    }
}

/// `v`'s unit direction: [`Vec2::try_normalize`], or, for a vector too
/// long for it — whose [`Vec2::length`] is not finite though `v` is —
/// its direction scaled first as [`length_of`] scales it. `None` for a
/// zero vector, one that is not finite, and one so short its length
/// underflows to zero, as `try_normalize` answers: every vector it has
/// an answer for gets that answer, to the bit.
///
/// Cost: O(1).
pub(crate) fn direction_of(v: Vec2) -> Option<Vec2> {
    let largest = v.abs().max_element();
    if v.length().is_finite() || !(largest > 0.0 && largest.is_finite()) {
        v.try_normalize()
    } else {
        (v / largest).try_normalize()
    }
}

/// How many rounds of golden-section search [`ArcPath::nearest`] refines
/// a table's sample with: a bracket of two samples closes by a factor of
/// about 10⁷.
pub(crate) const NEAREST_ROUNDS: usize = 34;

/// How [`ArcPath::closed`] walks an ellipse of `radii` about `center`.
#[derive(Copy, Clone, Debug, PartialEq)]
enum EllipseWalk {
    /// Not at all: its center or radii are not finite, and no table of
    /// points that are not finite is built.
    Nothing,
    /// As one arc of `radius`, the larger radius: a circle, its radii
    /// equal to a millionth of it.
    Circle { radius: f32 },
    /// Through a table, the curve moving at most `speed` over the turn.
    Table { speed: f32 },
}

/// How [`ArcPath::closed`] walks an ellipse of `radii` about `center`
/// ([`EllipseWalk`]): the one answer the path's build and its count of
/// table samples ([`ArcPath::closed_table_samples`]) both read.
fn ellipse_walk(center: Vec2, radii: Vec2) -> EllipseWalk {
    let largest = radii.x.max(radii.y);
    if !(center.is_finite() && radii.is_finite()) {
        EllipseWalk::Nothing
    } else if (radii.x - radii.y).abs() <= largest * 1e-6 {
        EllipseWalk::Circle { radius: largest }
    } else {
        EllipseWalk::Table {
            speed: largest * std::f32::consts::TAU,
        }
    }
}

/// The straight stretch from `from` to `to`. Its length is not a number
/// where either end is not finite: it is no line then, and counts nothing
/// toward the longest path placement lays, where a line between finite
/// ends too far apart for their distance to be an `f32` is infinitely
/// long, and is the longest of all ([`ArcPath::too_long`], #363).
fn line(from: Vec2, to: Vec2) -> Stretch {
    Stretch::Line {
        from,
        dir: direction_of(to - from).unwrap_or(Vec2::X),
        len: if from.is_finite() && to.is_finite() {
            length_of(to - from)
        } else {
            f32::NAN
        },
    }
}

/// The steps a table walking from `from` to `to` is cut into, its
/// samples one more ([`table`]): no neighbors more than `spacing` apart,
/// given that the curve moves at most `speed` over the range, and from
/// [`MIN_TABLE_SAMPLES`] to [`MAX_TABLE_SAMPLES`]. `None` when `speed`
/// or the range is not finite, for which no table is built.
fn table_count(speed: f32, from: f32, to: f32, spacing: f32) -> Option<usize> {
    if !(speed.is_finite() && from.is_finite() && to.is_finite()) {
        return None;
    }
    let spacing = if spacing > 0.0 { spacing } else { 1.0 };
    let wanted = (speed / spacing).ceil();
    Some(if wanted.is_finite() {
        (wanted as usize).clamp(MIN_TABLE_SAMPLES, MAX_TABLE_SAMPLES)
    } else {
        MIN_TABLE_SAMPLES
    })
}

/// A table walking `param` from `from` to `to`, its samples close
/// enough that no neighbors are more than `spacing` apart, given that the
/// curve moves at most `speed` per unit of the full parameter range.
///
/// Where `speed` or the parameter range is not finite it builds no
/// table. A curve whose own numbers are not finite is then no stretch at
/// all (`None`): every sample would be at none. One whose numbers are
/// finite — a Bézier with a leg past the largest `f32`, an ellipse whose
/// radius times a turn is — is a stretch with no table: not walkable, and
/// longer than any path placement lays, which its path says of it
/// ([`ArcPath::too_long`], #363).
///
/// Its distances are its chords between its points in its own frame
/// ([`Local`]): a Bézier's offsets from its start, an ellipse's from its
/// center. They are summed in `f64` and each rounded once to `f32`, to the
/// bound [`ArcPath::open`] states for a Bézier and [`ArcPath::closed`] for
/// an ellipse (#313, ruling B18.1 §6; #356).
fn table(param: Param, from: f32, to: f32, speed: f32, spacing: f32) -> Option<Stretch> {
    let Some(count) = table_count(speed, from, to, spacing) else {
        return param.is_finite().then(|| Stretch::Table {
            param,
            params: Vec::new(),
            distances: Vec::new(),
            cursor: Cell::new(0),
        });
    };
    #[cfg(test)]
    TABLE_SAMPLES.with(|samples| samples.set(samples.get() + count + 1));
    let mut params = Vec::with_capacity(count + 1);
    let mut distances = Vec::with_capacity(count + 1);
    let t_at = |i: usize| from + (to - from) * (i as f32 / count as f32);
    let local = param.local();
    let mut previous = local.at(from);
    let mut walked = 0.0_f64;
    for i in 0..=count {
        let t = t_at(i);
        let point = local.at(t);
        walked += (point - previous).length();
        previous = point;
        params.push(t);
        distances.push(walked as f32);
    }
    Some(Stretch::Table {
        param,
        params,
        distances,
        cursor: Cell::new(0),
    })
}
