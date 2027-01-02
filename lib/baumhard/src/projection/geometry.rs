// SPDX-License-Identifier: MPL-2.0

//! The projection's geometry (design §5.5, #241 §2): a node's drawn
//! rectangle, where a path attaches to its ends, a ring's size in
//! points, where a label sits and a voice starts. Pure functions over plain
//! values; `format/projection.md` is the spelling of every rule here.

use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, FRAC_PI_6};
use std::ops::Range;

use glam::{DVec2, Vec2};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::document::values::{Anchor, Direction, Edge, FontSize, Shape, StartPoint};
use crate::flow::{ArcPath, Curve, Local, Outline, Rect};
use crate::font::fonts::{clamp_font_metric, MIN_FONT_SIZE_PT};
use crate::gfx_structs::shape::NodeShape;

/// The table spacing of the arc-length walks a label and a voice's start
/// are found on, in canvas units: one point is asked of each, so a
/// table finer than a canvas unit would cost samples for nothing.
const POINT_TABLE_SPACING: f32 = 1.0;

/// A stored size read as a length per axis: an axis that is not finite,
/// or negative, reads as `0` (#279's note: a `min_size` that is
/// non-finite or negative reads as 0). `None` is `(0, 0)`. O(1).
pub(crate) fn usable_size(size: Option<Vec2>) -> Vec2 {
    let axis = |v: f32| if v.is_finite() { v.max(0.0) } else { 0.0 };
    size.map_or(Vec2::ZERO, |s| Vec2::new(axis(s.x), axis(s.y)))
}

/// A stored canvas point, or the origin when an axis is not finite. O(1).
pub(crate) fn usable_point(point: Vec2) -> Vec2 {
    if point.is_finite() {
        point
    } else {
        Vec2::ZERO
    }
}

/// A node's drawn rectangle (D5, §5.5): at `position`, as large as the
/// larger of its minimum size and the extent of its sections' boxes
/// measured from its position — each section's `offset + size` — and at
/// least `(0, 0)`. `extents` are those far corners, relative to the
/// position. O(sections).
pub(crate) fn drawn_rect(
    position: Vec2,
    min_size: Option<Vec2>,
    extents: impl Iterator<Item = Vec2>,
) -> Rect {
    let mut size = usable_size(min_size);
    for far in extents {
        if far.is_finite() {
            size = size.max(far);
        }
    }
    Rect::new(usable_point(position), size.max(Vec2::ZERO))
}

/// The share of the distance between a cubic's two ends its handles
/// reach along the end directions: 0.5523, at which one cubic draws a
/// quarter circle between two perpendicular sides as closely as one can
/// (#296). A path between two facing sides is then an S, and one between
/// a side and the side turned a quarter from it a round bend.
const HANDLE_SHARE: f32 = 0.5523;

/// How far a path end may turn from its side's normal to keep clear of
/// the other paths that leave the same side (#296, rule 4).
pub(crate) const SPLAY_CAP: f32 = 40.0 * std::f32::consts::PI / 180.0;

/// The least share of an even fan's step a fan narrows to so that no path
/// leaves away from where it goes (#450).
const NARROWED: f32 = 0.5;

/// The step a fan narrows to before its paths turn out further toward where
/// they go than one arc would (#453): a step at which they still part at
/// once, if that is less than [`NARROWED`] of the even fan's.
const NARROW: f32 = 15.0 * std::f32::consts::PI / 180.0;

/// How many paths to one half of a side make a fountain (B74.10 on #453):
/// where that many cannot all set out toward where they go and still part,
/// they take the width they need on both sides of the normal. One or two
/// leave straight out.
const FOUNTAIN: usize = 3;

/// How far past the normal the outermost path of a fountain rises: about half
/// as steep as the cap, and enough for its first glyphs to clear as near the
/// node as in an even fan. A path rises no more than [`FOUNTAIN_SHARE`] times
/// as far as its [`range`] reaches the way it goes, so that one that ends level
/// with its start leaves level, and the fan never jumps as an end passes that.
const FOUNTAIN_RISE: f32 = 23.0 * std::f32::consts::PI / 180.0;
const FOUNTAIN_SHARE: f32 = 10.0;

/// And the step it narrows to after that, before a path leaves away from the
/// half where it goes: one at which two paths only just part. A fan that holds
/// a line of words narrows to neither: its letters need [`NARROWED`].
const CLOSE: f32 = 5.0 * std::f32::consts::PI / 180.0;

/// How much of the way to its other end a path turns out toward it that has
/// to bend on in the same sense to arrive ([`range`]).
const ONE_ARC: f32 = 0.5;

/// Where the nodes in a path's straight way ask it to arch past them
/// ([`Past`]): of a way up to the first from its side's normal, in radians, all
/// of it, and past the second nothing.
const STEEP: (f32, f32) = (
    20.0 * std::f32::consts::PI / 180.0,
    35.0 * std::f32::consts::PI / 180.0,
);

/// The furthest from its side's normal a path leaves that arches past a node
/// in its way ([`Past`]), where others stop at [`SPLAY_CAP`]: so two that nest
/// on a way that slopes a little do not both stop there, and leave as one.
///
/// On a way too short for the top of the arch to clear the node from there, as
/// in a column of wide boxes close together, it leaves as steep as it takes, up
/// to [`TIGHT_CAP`] ([`Past::risen`]).
const ARCH_CAP: f32 = 55.0 * std::f32::consts::PI / 180.0;
const TIGHT_CAP: f32 = 75.0 * std::f32::consts::PI / 180.0;

/// How much further out than the arch below it one that nests may leave even
/// past [`ARCH_CAP`], so that the two do not come to run as one; and the most
/// that any may turn.
const TIGHT_NESTED: f32 = 6.0 * std::f32::consts::PI / 180.0;
const STEEPEST: f32 = 84.0 * std::f32::consts::PI / 180.0;

/// How long the handles of a path are, as times of its way from lead to lead,
/// that leaves at [`TIGHT_CAP`] at both its ends, to the same half: so far
/// does it stand out from a way too short for it ([`handle_share`]).
const TALL: f32 = 1.75;

/// How much the height of an arch still grows past 45°, for each radian more
/// that it turns ([`handle_share`]): a little, so that it never falls again,
/// which would have two turns for one height, and a line leap from the one to
/// the other.
const RISING: f32 = 0.05;

/// How far inside a node a straight way runs that is to arch past it all the
/// way ([`Past::of`]), as a part of how wide that is across the way, the node
/// grown by what hides a glyph beside it. Along its middle it is a half.
const INSIDE: f32 = 1.0 / 3.0;

/// How much fuller than a parabola the curve of a path that arches is: by this
/// times the square of what the parabola has of the height, a quarter of the
/// way at most.
const ARCHED: f32 = 10.0;

/// So how high it is at the middle of its way, as a part of the way and times
/// the tangent of the turn it leaves in.
const TOP: f32 = 0.25 * (1.0 + ARCHED / 16.0);

/// How much further a path arches than a shorter one from the same side on the
/// same half ([`Arch::over`]): about what it takes for both to show from near
/// their node, and for the two not to cross where the nodes of a row stand a
/// little unevenly.
const NESTED: f32 = 10.0 * std::f32::consts::PI / 180.0;
/// How far apart the lines of one band leave where it arches: all of them as
/// its middle does, and no further apart than shows, so that the innermost
/// does not leave along the line beneath the arch.
const BAND_ARCHED: f32 = 15.0 * std::f32::consts::PI / 180.0;
/// How much higher an arch past one node stands than what clears it along its
/// way, in the gaps it keeps: its flanks pass the node's corners aslant, where a
/// glyph's box may meet a corner that the way itself clears. One past two takes
/// half of it, and one past three, which those take higher already, none.
const FLANK: f32 = 0.4;

/// How much further round a node one half may be than the other, as times of
/// it, for the two to be as good as even ([`on_left`]): at an ordinary box, a
/// unit and a half off its middle.
const TIPS: f32 = 1.1;

/// How a path leans toward its other end, where that lies far aside and
/// little ahead (#450), all in radians. It leaves [`SHORT_OF_WAY`] short of
/// the way there, so that its bend is spread over all of it, but never
/// flatter than [`LEAN_CAP`], so that it still reads as leaving its side.
/// It starts to lean where the way is [`LEANING`]'s first from the normal
/// and leans in full from its second; past a way that runs level it leans
/// less again, and no more once the other end lies as far behind as
/// [`BEHIND`]'s second. The start is early, so that the ends of a row go from
/// upright in its middle to leaning at its edge by degrees: a late one sets
/// one that leans beside one that does not. A line of words alone on its side
/// starts later, from [`LEANING_WORDS`]: where one of a fan arrives at a
/// slant, it runs closer to its neighbors than its letters are tall.
const SHORT_OF_WAY: f32 = 22.0 * std::f32::consts::PI / 180.0;
const LEAN_CAP: f32 = 65.0 * std::f32::consts::PI / 180.0;
const LEANING: (f32, f32) = (
    34.0 * std::f32::consts::PI / 180.0,
    74.0 * std::f32::consts::PI / 180.0,
);
const LEANING_WORDS: (f32, f32) = (
    70.0 * std::f32::consts::PI / 180.0,
    84.0 * std::f32::consts::PI / 180.0,
);
const BEHIND: (f32, f32) = (
    90.0 * std::f32::consts::PI / 180.0,
    110.0 * std::f32::consts::PI / 180.0,
);

/// How much further from a side's normal than the turn a path leaves the
/// other in the way there lies, in radians, where the path starts to
/// [`answer`] that turn, and where it answers it in full.
const ANSWER: (f32, f32) = (0.0, 10.0 * std::f32::consts::PI / 180.0);

/// The ways, in radians from a side's normal, over which a path's handles
/// lose reach to its room ahead ([`HANDLE_AHEAD_SHALLOW`]): none at the
/// first, all of it from the second. Later than [`LEANING`], for a way that
/// is not yet shallow keeps its full handles while its ends start to lean.
const SHALLOW: (f32, f32) = (
    56.0 * std::f32::consts::PI / 180.0,
    74.0 * std::f32::consts::PI / 180.0,
);

/// How a path comes round between two sides a quarter turn apart (#450), all
/// in radians. Where the way to its other end is no further from an end's
/// normal than [`ROUND`]'s first, the path is one round bend as it is.
/// Beyond, it would run past the side and hook back into it: so the end leans
/// toward the other, more and more up to [`ROUND_LEAN`] at [`ROUND`]'s second,
/// and its handle is no shorter than [`ROUND_HANDLE`] of the way instead of a
/// third of it, which makes the sweep wide. The lean goes again over
/// [`ROUND_BEHIND`], to none where the way is the way straight back: a path
/// comes round one way on this side of that and the other way on that, and
/// only there it turns on the spot.
const ROUND: (f32, f32) = (
    82.0 * std::f32::consts::PI / 180.0,
    115.0 * std::f32::consts::PI / 180.0,
);
const ROUND_LEAN: f32 = 55.0 * std::f32::consts::PI / 180.0;
const ROUND_BEHIND: (f32, f32) = (
    165.0 * std::f32::consts::PI / 180.0,
    179.0 * std::f32::consts::PI / 180.0,
);
const ROUND_HANDLE: f32 = 0.6;

/// How much of the room ahead, between two facing sides, one end's handle
/// may take (#450): three quarters, as an S that never runs back can, and
/// little over half on a shallow way, where more lays the middle of it level
/// like a shelf. The hold of a fan takes no more than [`HELD_AHEAD`] of it,
/// or [`HELD_AHEAD_WORDS`] where one of its paths is a line of words, whose
/// letters need more to clear each other. Each is at least [`LEAST_AHEAD`] of
/// the way to the other end, so that an end never turns a corner where there
/// is no room at all.
const HANDLE_AHEAD: f32 = 0.75;
const HANDLE_AHEAD_SHALLOW: f32 = 0.55;
const HELD_AHEAD: f32 = 0.5;
const HELD_AHEAD_WORDS: f32 = 0.75;
const LEAST_AHEAD: f32 = 0.05;

/// The turn between two paths that leave one point at which their first
/// glyphs clear each other by `gap` (#296, rule 4), for glyphs `size`
/// across whose first sits its end gap, `gap`, from the point: its
/// center `gap + size / 2` out, and two such centers `2 r sin(θ / 2)`
/// apart at a turn of `θ`, which is to be `gap + size`. Radians;
/// a half turn where no turn clears them, or the sizes are not finite.
/// O(1).
pub(crate) fn spread(gap: f32, size: f32) -> f32 {
    let (gap, size) = (gap.max(0.0), size.max(0.0));
    let ratio = (gap + size) / (2.0 * gap + size);
    if ratio.is_finite() && ratio < 1.0 {
        2.0 * ratio.asin()
    } else {
        std::f32::consts::PI
    }
}

/// One path of a fan ([`fan`]): the least turn between it and a
/// neighbor at which their first glyphs clear each other by its own gap
/// (`spread`), how far apart their first glyphs' centers must be to clear
/// side by side or across a slope (`clear`), its marks, for one that is no
/// line of words (`mark`), and, for a straight path, the turn from the
/// normal its one segment leaves in, which no fan changes (`fixed`); the
/// straight line from its end here to its other end (`chord`), a quarter of
/// which is as far as it can be held out, as a lead is ([`path_through`]); the
/// turns that do not lead away from where it goes
/// (`range`, [`range`]) and the one it asks for (`lean`, [`lean`]); how it
/// arches past a node in its way, if it does (`arch`, [`Arch`]); how far
/// along the normal it can be held out between two facing sides (`room`,
/// [`hold_room`]); the band it is in (`band`, #438), whose paths stand
/// side by side in the order, and whether that opens for its caps (`opens`,
/// [`Opening`]); and the spread, the clear and the mark it has with its cap
/// (`cap`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct FanMember {
    pub(crate) spread: f32,
    pub(crate) clear: f32,
    pub(crate) mark: Option<Mark>,
    pub(crate) fixed: Option<f32>,
    pub(crate) chord: f32,
    pub(crate) range: (f32, f32),
    pub(crate) lean: f32,
    pub(crate) arch: Option<Arch>,
    pub(crate) room: Option<f32>,
    pub(crate) band: Option<usize>,
    pub(crate) cap: Option<(f32, f32, Option<Mark>)>,
    pub(crate) opens: bool,
}

/// How a path leaves that arches past a node in its way, or over one that does
/// ([`Past`]): how far its straight way turns from its side's normal, `turn`,
/// and it from that, `out`; how far it arches, `open`, `0` to `1`: as far as it
/// does not, it leaves as its range and its lean say; the most it may turn,
/// `cap`; and the least share of its handles that holds its top clear of the
/// node.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Arch {
    pub(crate) turn: f32,
    pub(crate) out: f32,
    pub(crate) open: f32,
    pub(crate) cap: f32,
    pub(crate) least: f32,
    /// How long its handles are, as times of its way ([`handle_share`]), once
    /// it is open.
    pub(crate) reach: f32,
}

impl Arch {
    /// The arch that `past` asks for of a path that goes `way` from its start,
    /// as it leaves its end `end`, `0` or `1`, where the straight way runs in
    /// `turn`; `lead` as in [`Past::risen`]. O(1).
    pub(crate) fn new(past: Past, way: Vec2, end: usize, turn: f32, lead: f32) -> Arch {
        let off = past.out(way);
        let Over { outs, open, cap } = past.over;
        let out = outs[1].max(off) - outs[0].max(-off);
        let cap = off.abs().max(ARCH_CAP).max(cap);
        let long = way.length();
        let out = if end == 0 { out } else { -out };
        // What a nest turns it past the steepest that it would leave by itself
        // does not lengthen its handles too, or a nest would grow out of hand
        // between boxes that stand close.
        let turned = (turn + out).clamp(-cap, cap) - turn;
        let reach = handle_share(turned.abs().min(off.abs().max(ARCH_CAP)));
        let [led, whole] = rises(turned.abs(), 1.0, long, lead);
        let least = (past.tops[usize::from(off > 0.0)] - led) / (reach * whole).max(f32::EPSILON);
        // An arch over a way almost too short for it keeps them all.
        let least = least.max(1.0 - (ARCH_CAP - off.abs()) / NESTED);
        Arch {
            turn,
            out,
            open: past.open.max(open),
            cap,
            least: if least > 0.0 {
                past.open * least.min(1.0)
            } else {
                0.0
            },
            reach,
        }
    }

    /// How far it gives up the turn its range and its lean ask for, which
    /// bends it one way at one end and the other at the other, for that of its
    /// straight way: ahead of the arch itself, so that it rises and falls as
    /// one gesture soon after it opens. O(1).
    pub(crate) fn aligned(&self) -> f32 {
        1.0 - (1.0 - self.open).powi(3)
    }

    /// The turn it leaves in, of a path that would leave in `turn` without it:
    /// as far as it arches, its own. O(1).
    pub(crate) fn leaves(&self, turn: f32) -> f32 {
        turn + self.aligned() * (self.turn - turn) + self.off(1.0)
    }

    /// How far off its straight way it leaves, asked to turn `times` as far,
    /// within its cap. O(1).
    fn off(&self, times: f32) -> f32 {
        (self.turn + times * self.out).clamp(-self.cap, self.cap) - self.turn
    }

    /// The arch over a way `long`, `lead` as in [`Past::risen`], whose top
    /// stands `by` higher than this one's: the outermost of a band that it is
    /// the middle of, or as far over that as the innermost of another band runs
    /// inside its own. O(1).
    pub(crate) fn raised(self, by: f32, long: f32, lead: f32) -> Arch {
        if by <= 0.0 {
            return self;
        }
        Arch {
            out: higher(self.out.abs(), by, long, lead) * self.out.signum(),
            ..self
        }
    }

    /// What the `shorter` ones from the same place, each with how opaque it
    /// is, ask of a path that goes on past their ends: where it passes such a
    /// one's end on the half that one arches on, it leaves [`NESTED`] further
    /// out than that one, as far as that one is open. Where it passes the end
    /// on the other half it runs within that arch, and only as far as it arches
    /// itself, and over the same half, does it go over it. O(`shorter`).
    pub(crate) fn over(self, shorter: impl Iterator<Item = (Arch, f32)>) -> Over {
        let mut over = Over::default();
        for (other, opacity) in shorter {
            let half = usize::from(other.out > 0.0);
            let beyond = (self.turn - other.turn) * other.out.signum();
            let same = self.out * other.out > 0.0;
            let share = match (same, beyond >= 0.0) {
                (true, true) => 1.0,
                (true, false) => self.open,
                (false, true) => 1.0 - self.open,
                (false, false) => 0.0,
            } * other.open
                * opacity;
            // From how far it turns by itself to past that one, by how far that
            // one is open: so it opens with it, all the way.
            let own = if same { self.open } else { 0.0 };
            let past = |own: f32, most: f32| own + share * (most - own).max(0.0);
            let out = other.out.abs() + NESTED - beyond;
            over.outs[half] = over.outs[half].max(past(own * self.out.abs(), out));
            over.open = over.open.max(share * (share * out / NESTED).clamp(0.0, 1.0));
            // Where the cap holds both, this one still turns out past that one.
            let turned = (other.turn + other.out).abs().min(other.cap);
            let cap = (turned + TIGHT_NESTED).clamp(ARCH_CAP, STEEPEST);
            over.cap = over.cap.max(ARCH_CAP + share * (cap - ARCH_CAP));
        }
        over
    }

    /// Where a path that goes `to` from its start is seen to go among the
    /// others of its side: to the top of its arch, as far as it arches. So it
    /// takes the place between them that it arches through. O(1).
    pub(crate) fn top(&self, to: Vec2) -> Vec2 {
        let height = TOP * self.out.clamp(-STEEPEST, STEEPEST).tan();
        to * (1.0 - 0.5 * self.open) + to.perp() * height
    }
}

/// What the shorter paths that arch ask at one end of a path that goes on past
/// them ([`Arch::over`]), so that they nest: how far it is to turn off its way
/// to the left of it, from its start, and to the right; how far that opens it;
/// and the most it may turn. An arch has one height (V1-B74.12 on #453), so
/// what either end asks for both take.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Over {
    pub(crate) outs: [f32; 2],
    pub(crate) open: f32,
    pub(crate) cap: f32,
}

impl Over {
    /// The same, as the other end sees it: its left is this one's right. O(1).
    pub(crate) fn turned(self) -> Over {
        let [left, right] = self.outs;
        Over {
            outs: [right, left],
            ..self
        }
    }

    /// What `self` and `other` ask for together. O(1).
    fn and(self, other: Over) -> Over {
        Over {
            outs: [0, 1].map(|half| self.outs[half].max(other.outs[half])),
            open: self.open.max(other.open),
            cap: self.cap.max(other.cap),
        }
    }
}

/// Whether a path that goes `way` passes on the half to the left of it, where
/// it has `left` to go round there and `right` on the other: where it has less,
/// and where the two are as good as even ([`TIPS`]), over a row and to the
/// right of a column, so that an aligned one does not turn on rounding. O(1).
fn on_left(way: Vec2, [left, right]: [f32; 2]) -> bool {
    let first = match way.x.abs() >= way.y.abs() {
        true => way.x >= 0.0,
        false => way.y >= 0.0,
    };
    match first {
        true => left <= TIPS * right,
        false => right > TIPS * left,
    }
}

/// What the nodes in the straight way of a path ask of it (V1-B74.11 on
/// #453): how far it is to turn off that way at both its ends to arch past
/// all of them, on the half to the left of the way from its start and on the
/// half to the right of it, and how far it arches at all, `open`, `0` to `1`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Past {
    pub(crate) turns: [f32; 2],
    pub(crate) open: f32,
    /// How far off its way the top of its arch is to stand on either half.
    pub(crate) tops: [f32; 2],
    /// How far the shorter ones from the same places hold it to either half,
    /// so that it does not cross them: to the one on which its way passes
    /// their ends ([`Past::beside`]), fully where the longest of them arches,
    /// and half as far where that one runs straight. Those whose ends lie out
    /// of its reach ([`Past::reaches`], [`Past::meets`]) do not.
    pub(crate) held: [f32; 2],
    /// What the shorter ones that arch ask of it, to nest over them.
    pub(crate) over: Over,
    /// The same, were none of them and it held to a half: so how high it stands
    /// is known before the halves are ([`Past::nested`]).
    pub(crate) free: Over,
}

impl Past {
    /// What `node` asks of a path that goes straight from `start` to `end`:
    /// nothing where that passes it by `clear`, no nearer than which a glyph is
    /// left out, or, for the middle of a band, by as much more as the innermost
    /// line runs inside that, `by`. Else the top of its arch stands as clear,
    /// and by degrees by `air` and `gap`, the further the way runs inside the
    /// node ([`INSIDE`]). It asks for less the more of the node stands past
    /// either end, down to nothing where its middle does: so the arch opens by
    /// degrees as a node comes into the way, from either side and from ahead.
    /// So too from a level way to a steep one ([`STEEP`]), whose bends carry it
    /// past by themselves. O(1).
    pub(crate) fn of(
        [start, end]: [Vec2; 2],
        steep: f32,
        node: Rect,
        [air, clear, gap, by]: [f32; 4],
    ) -> Past {
        let way = end - start;
        let long = way.length();
        let along = way / long;
        let grown = air.max(clear);
        let (low, high) = (node.origin - grown, node.max() + grown);
        let corners = [low, Vec2::new(high.x, low.y), high, Vec2::new(low.x, high.y)]
            .map(|corner| (along.dot(corner - start), along.perp_dot(corner - start)));
        let most = |of: &dyn Fn(&(f32, f32)) -> f32| corners.iter().map(of).fold(f32::MIN, f32::max);
        // How far the way runs inside either edge, and the nearer one as a part
        // of how wide the node is across it, and how far the node's middle
        // stands before the nearer end, as a part of half its length.
        let least = by - (grown - clear);
        let inside = [most(&|c| -c.1), most(&|c| c.1)].map(|edge| edge + least);
        let near = inside[0].min(inside[1]);
        let (first, last) = (-most(&|c| -c.0), most(&|c| c.0));
        let middle = 0.5 * (first + last);
        let between = middle.min(long - middle) / (0.5 * (last - first));
        let deep = smoothstep((0.0, INSIDE), near / (inside[0] + inside[1]));
        let sides = smoothstep((0.0, 1.0), between) * (1.0 - smoothstep(STEEP, steep.abs()));
        let open = deep * sides;
        if open.is_nan() || open <= 0.0 {
            return Past::default();
        }
        // The nearer half in full, however little the way runs inside, and the
        // other as far as lets it go over to nothing with the first.
        let asked = inside.map(|edge| sides * (2.0 * near / edge).clamp(deep, 1.0));
        let tops = inside.map(|edge| edge + deep * ((air + gap - clear).max(0.0) - by));
        // An arch is, `at` of its way, about as far from it as a parabola that
        // leaves it in the same turn, and [`ARCHED`] further.
        let more = (1.0 - deep) * least;
        let turn = |side: f32| {
            let need = |c: &(f32, f32)| {
                let at = (c.0 / long).clamp(0.01, 0.99);
                let even = at * (1.0 - at);
                ((side * c.1 + more) / (long * even * (1.0 + ARCHED * even * even))).atan()
            };
            most(&need).clamp(0.0, ARCH_CAP)
        };
        Past {
            turns: [asked[0] * turn(-1.0), asked[1] * turn(1.0)],
            open,
            tops: [asked[0] * tops[0], asked[1] * tops[1]],
            ..Past::default()
        }
    }

    /// On which half the way from `start` to `end` passes `node`, the end of
    /// a shorter path from the same place: `1` for the half where it has less
    /// to go round it, and nothing where the two are as good as even
    /// ([`TIPS`]). O(1).
    pub(crate) fn beside(start: Vec2, end: Vec2, node: Rect) -> [f32; 2] {
        let along = (end - start).normalize_or_zero();
        let aside = along.perp_dot(node.center() - start);
        let half = 0.5 * node.size.dot(along.perp().abs());
        let [left, right] = [half - aside, half + aside];
        [(left, right), (right, left)].map(|(here, there)| f32::from(there > TIPS * here))
    }

    /// The widest turn off its way that the arch would leave in, once it is
    /// fully open, on a half that it is not `held` to. O(1).
    pub(crate) fn widest(&self, held: [f32; 2]) -> f32 {
        let free = |half: usize| if held[half] > 0.0 { 0.0 } else { self.turns[half] };
        match self.open > 0.0 {
            true => (free(0).max(free(1)) / self.open).min(TIGHT_CAP),
            false => 0.0,
        }
    }

    /// The same, with what the shorter ones ask of it were none held to a half.
    /// O(1).
    pub(crate) fn unheld(self) -> Past {
        Past {
            held: [0.0; 2],
            over: self.free,
            ..self
        }
    }

    /// The turn off its way from `start` to `end`, `lead` as in
    /// [`Past::risen`], in which it leaves on either half to stand over the
    /// shorter ones that arch there, before any is held to one; and how far it
    /// runs straight on first, which beside those is as far as a fan holds it
    /// out to clear them by `clear` ([`fan`]). O(1).
    pub(crate) fn nested(self, [start, end]: [Vec2; 2], lead: f32, clear: f32) -> [(f32, f32); 2] {
        let free = self.unheld();
        let off = Arch::new(free, end - start, 0, 0.0, lead).off(1.0);
        let held = lead.max(free.over.open * held_out(NESTED, f32::MAX, clear));
        [-off, off].map(|turn| if turn > 0.0 { (turn, held) } else { (0.0, lead) })
    }

    /// Whether a path that goes the way `other` lies so near one of the way
    /// `way` from the same place that an arch over that, which leaves it in
    /// `turn`, comes near it: `1` where that is no narrower than the turn
    /// between the two, and by degrees nothing at four fifths of it. O(1).
    pub(crate) fn reaches([way, other]: [Vec2; 2], turn: f32) -> f32 {
        1.0 - smoothstep((turn, 1.25 * turn), way.angle_to(other).abs())
    }

    /// Whether an arch over the way from `start` to `end` that leaves it in
    /// `turn`, `lead` as in [`Past::risen`], on the half that it is not `held`
    /// to, meets `node` there: `1` where its top, and by `air` more the glyphs
    /// of its outermost line, stands as high as an arch does that just touches
    /// the node where that comes nearest its middle, and by degrees nothing at
    /// four fifths of that. O(1).
    pub(crate) fn meets(
        [start, end]: [Vec2; 2],
        node: Rect,
        held: [f32; 2],
        turn: f32,
        [lead, air]: [f32; 2],
    ) -> f32 {
        let long = start.distance(end);
        let along = (end - start) / long;
        let (middle, half) = (node.center() - start, 0.5 * node.size);
        let (at, wide) = (along.dot(middle) / long, half.dot(along.abs()) / long);
        if turn <= 0.0 || at + wide <= 0.0 || at - wide >= 1.0 {
            return 0.0;
        }
        let aside = along.perp_dot(middle) * if held[0] > 0.0 { 1.0 } else { -1.0 };
        let edge = (aside - half.dot(along.perp().abs()) - air).max(0.0);
        // As high there, of its top, as a parabola is.
        let at = 0.5_f32.clamp(at - wide, at + wide).clamp(0.01, 0.99);
        let top: f32 = rises(turn, handle_share(turn), long, lead).iter().sum();
        1.0 - smoothstep((top, 1.25 * top), edge / (4.0 * at * (1.0 - at)))
    }

    /// What `self` and `other` ask for together. O(1).
    pub(crate) fn and(self, other: Past) -> Past {
        let most = |a: [f32; 2], b: [f32; 2]| [a[0].max(b[0]), a[1].max(b[1])];
        Past {
            turns: most(self.turns, other.turns),
            open: self.open.max(other.open),
            tops: most(self.tops, other.tops),
            held: most(self.held, other.held),
            over: self.over.and(other.over),
            free: self.free.and(other.free),
        }
    }

    /// What they ask for of a way `long` whose path runs straight for `lead` at
    /// either end: a turn in which the top of the arch does clear them, and
    /// each that stands in the way past the first, `opens` being how far all of
    /// them together open it, takes it higher by `air`: so it clears the
    /// shorter arch too that ends at the last of them. One on a way too short
    /// for it, whose top is sharp, rises by two `gap`s more ([`tall`]): so the
    /// glyphs to either side of its topmost clear the node as well. One past
    /// fewer than three, which no other takes that much higher, rises a
    /// little more ([`FLANK`]). O(1).
    pub(crate) fn risen(self, long: f32, lead: f32, opens: f32, air: f32, gap: f32) -> Past {
        if self.open <= 0.0 {
            return self;
        }
        let tops = self.tops.map(|top| top + (opens - 1.0).max(0.0) * air);
        let flank = FLANK * gap * (0.5 * (3.0 - opens)).clamp(0.0, 1.0);
        let of_flank = [0, 1].map(|half| higher(self.turns[half], flank.min(self.tops[half]), long, lead));
        let clear = |half: usize, top: f32| of_flank[half].max(steep_for(top, long, lead));
        let sharp = [0, 1].map(|half| tall(clear(half, tops[half])));
        let tops = [0, 1].map(|half| tops[half] + 2.0 * gap * sharp[half]);
        let turns = [0, 1].map(|half| clear(half, tops[half]));
        Past { turns, tops, ..self }
    }

    /// What they ask of the middle of a band whose innermost line runs `by`
    /// inside it, over a way `long`, `lead` as in [`Past::risen`]: to arch as
    /// much higher, so that this line arches as one alone would. O(1).
    pub(crate) fn raised(self, by: f32, long: f32, lead: f32) -> Past {
        let by = by * self.open;
        if by <= 0.0 {
            return self;
        }
        Past {
            turns: self.turns.map(|turn| higher(turn, by, long, lead)),
            tops: self.tops.map(|top| top + by),
            ..self
        }
    }

    /// As far as `opacity` of it.
    pub(crate) fn faded(self, opacity: f32) -> Past {
        Past {
            turns: self.turns.map(|turn| turn * opacity),
            open: self.open * opacity,
            tops: self.tops.map(|top| top * opacity),
            ..self
        }
    }

    /// The turn off the straight way `way` that the path leaves its start in,
    /// and the mirrored one its end: on the half where it has less to go round
    /// ([`on_left`]), or on the one that shorter paths hold it to, where one
    /// that arches weighs more than one that runs straight, and two of one
    /// weight at its two ends leave it its own ([`Past::held`]). It lies on the
    /// one half or on the other, and goes over at once: between the two it would
    /// run through what it arches past. O(1).
    pub(crate) fn out(&self, way: Vec2) -> f32 {
        let [left, right] = [-self.turns[0], self.turns[1]];
        let [to_left, to_right] = self.held;
        let (own, other, held) = match on_left(way, self.turns) {
            true => (left, right, to_right - to_left),
            false => (right, left, to_left - to_right),
        };
        if held > 0.25 {
            other
        } else {
            own
        }
    }
}

/// How long the handle is of a path between two facing sides that leaves its
/// way in `turn`, as a part of the way from lead to lead: [`HANDLE_SHARE`] of
/// how far that lies along it, up to 45°, where an arch is at its highest by
/// that; and past it as much as has it rise on by [`RISING`]. Where it leaves
/// steeper than [`ARCH_CAP`] at both ends, to the same half, its handles reach
/// on by degrees, to [`TALL`] of the way. So the further an arch turns, the
/// higher it stands. O(1).
fn handle_share(turn: f32) -> f32 {
    let own = HANDLE_SHARE
        * match turn > FRAC_PI_4 {
            true => (0.5 + RISING * (turn - FRAC_PI_4)) / turn.sin(),
            false => turn.cos(),
        };
    own + (TALL - own) * tall(turn)
}

/// How far between [`ARCH_CAP`] and [`TIGHT_CAP`] `turn` is, `0` to `1`. O(1).
fn tall(turn: f32) -> f32 {
    ((turn - ARCH_CAP) / (TIGHT_CAP - ARCH_CAP)).clamp(0.0, 1.0)
}

/// How far from a way `long` the leads and the handles, `share` of the way
/// each, carry the top of the arch that leaves it in `turn` at both ends, each
/// `lead` straight on first ([`path_through`]). O(1).
fn rises(turn: f32, share: f32, long: f32, lead: f32) -> [f32; 2] {
    let lead = lead.min(0.25 * long);
    let between = long - 2.0 * lead * turn.cos();
    [lead, 0.75 * share * between].map(|by| by * turn.sin())
}

/// The least turn in which an arch over a way `long` rises to `top`, and
/// [`TIGHT_CAP`] where none does. O(1).
fn steep_for(top: f32, long: f32, lead: f32) -> f32 {
    let (mut low, mut high) = (0.0, TIGHT_CAP);
    for _ in 0..16 {
        let turn = 0.5 * (low + high);
        match rises(turn, handle_share(turn), long, lead).iter().sum::<f32>() < top {
            true => low = turn,
            false => high = turn,
        }
    }
    high
}

/// The turn of an arch whose top stands `by` higher than that of one that
/// leaves in `turn`, and `turn` where none does. O(1).
fn higher(turn: f32, by: f32, long: f32, lead: f32) -> f32 {
    let top: f32 = rises(turn, handle_share(turn), long, lead).iter().sum();
    steep_for(top + by, long, lead).max(turn)
}

/// What a path of marks lays along itself: the gap between two of them, and
/// the most any takes along the side the path leaves (`across`) and away from
/// it (`ahead`). Each stands upright, however the path is turned.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Mark {
    pub(crate) gap: f32,
    pub(crate) across: f32,
    pub(crate) ahead: f32,
}

impl Mark {
    /// As large as both.
    pub(crate) fn widest(&self, other: &Mark) -> Mark {
        Mark {
            gap: self.gap.max(other.gap),
            across: self.across.max(other.across),
            ahead: self.ahead.max(other.ahead),
        }
    }

    /// How far apart the centers of a mark of `self` and one of `other` must
    /// be to clear each other by the wider gap, where the paths that carry
    /// them leave their side `turn` from its normal in the mean: they stand
    /// apart across that way, and the boxes round them reach toward each
    /// other as far as they do that way. In a fan that gives `air`, 0 to 1,
    /// marks wider than their gap come nearer by what they are wider, until
    /// the boxes only touch: the corners of those are empty. Smaller ones,
    /// dots, keep the gap, without which two lines are one. O(1).
    fn clear(&self, other: &Mark, turn: f32, air: f32) -> f32 {
        let (ahead, across) = turn.sin_cos();
        let reach = across.abs() * (self.across + other.across) + ahead.abs() * (self.ahead + other.ahead);
        let gap = self.gap.max(other.gap);
        let wide = [self.across, self.ahead, other.across, other.ahead];
        let wider = wide.into_iter().fold(0.0, f32::max) - gap;
        (gap - air * wider.max(0.0)).max(0.0) + 0.5 * reach
    }
}

/// The widest spread and the widest clear of `members`. O(members).
fn widest_spread_and_clear(members: &[FanMember]) -> (f32, f32) {
    members.iter().fold((0.0_f32, 0.0_f32), |(spread, clear), m| {
        (spread.max(m.spread), clear.max(m.clear))
    })
}

/// How far neighbors `step` apart are held out to clear each other by
/// `clear`: nowhere at the widest spread or wider, else the clear over
/// twice the sine of half the step. 0 where that is not finite. O(1).
fn held_out(step: f32, widest: f32, clear: f32) -> f32 {
    let hold = if step < widest {
        clear / (2.0 * (0.5 * step).sin())
    } else {
        0.0
    };
    if hold.is_finite() {
        hold
    } else {
        0.0
    }
}

/// The turns and holds of the paths that leave one point of a side, in order
/// (#296, rule 4; #450). The even fan stands them the widest spread among them
/// apart, about the normal, and none more than [`SPLAY_CAP`] from it — the fan
/// narrowed to hold it. No path leaves away from where it goes: each keeps
/// within its `range`. Where the even fan leaves one of them no turn there, the
/// fan gives way, one thing after the other and each as little as gives every
/// path one (#453): its step, to [`NARROWED`] of it or [`NARROW`]; the ranges,
/// which reach up to twice as far out toward where the paths go; for
/// [`FOUNTAIN`] paths or more to one half, the normal, which they rise past by
/// up to [`FOUNTAIN_RISE`] as a fountain does, marks wider than their gap then
/// coming nearer each other ([`Mark::clear`]); its step again, to [`CLOSE`];
/// and only then the normal for all, which the paths step past alike. With a
/// line of words in it, whose letters run into a path any nearer, its step
/// stays at [`NARROWED`] of it. Within that, each stands as near its place in
/// the even fan as it can, or its own `lean`, where that is further the way it
/// goes; where one leans past the cap, the even fan opens on that side as far,
/// and the paths between with it.
///
/// Where neighbors stand nearer than the widest spread, their first glyphs
/// are held out from the point to where they clear each other and no
/// further, so that each path looks as if it grew out of its node: their
/// centers as far apart as the two marks need that way ([`Mark::clear`]),
/// so that over twice the sine of half their turn. A line of words asks for
/// a spread no fan opens to and clears by its whole height, so a fan that
/// holds one is held out whether narrowed or not (#431), all of it by the
/// widest `clear`. A path alone leaves at its lean, held nowhere.
///
/// A path that arches past a node in its way (`arch`) leaves as its arch says,
/// as far as that is open, and may go past the cap for it, to [`ARCH_CAP`]; the
/// others keep their places beside it.
///
/// A straight path keeps the turn its segment leaves in (`fixed`), and
/// the others fan round it. Those before the first straight path and
/// after the last take the widest step, up to the widest spread, at
/// which they keep that far from their neighbors within the cap — or,
/// past a straight path, within an even capped fan's step of room for
/// each path beyond it, where that reaches further. Those between two
/// straight paths share the room between them, a step apart where it
/// holds them.
///
/// The paths of one band (`band`, #438) stay the even fan's step apart
/// whatever the others do, and turn as one: the range and the lean are the
/// band's middle's, and each takes them from its own place beside it.
///
/// With each turn come two holds: that of the path, and that of its first
/// glyph. A path of a band runs as its body has it, so its first glyph is
/// held out by itself where its cap or its neighbor's needs more than that
/// (V1-B49.5); where the band opens for them, only the paths outside it ask
/// for any. The lines of a band that arches leave closer than an even fan's
/// step, and only its caps are held out for that, to where the lines have
/// parted by what they need. Of any other path the two are one.
///
/// Each path is held out as far as its own two neighbors need, but never
/// past a quarter of its own `chord`, as far as it can carry, nor past its
/// `room` along the normal, where running back would begin. So a path
/// keeps its glyphs whatever its neighbors do, and its hold grows
/// continuously as two directions meet. Two straight paths that leave
/// in exactly one direction cannot be told apart: they overlap.
///
/// Cost: O(members) for each of a fixed number of trial steps, straight
/// paths, bands or none; a path alone takes none. A fixed number of
/// allocations, each O(members), and none for a trial.
pub(crate) fn fan(members: &[FanMember], words: bool) -> Vec<(f32, [f32; 2])> {
    if members.len() < 2 {
        let alone = |m: &FanMember| m.fixed.unwrap_or(m.arched(m.lean));
        return members.iter().map(|m| (alone(m), [0.0; 2])).collect();
    }
    let last = (members.len() - 1) as f32;
    let (widest, clear) = widest_spread_and_clear(members);
    // The hold that neighbors `gap` apart need, at most a quarter of
    // `chord`: none at the widest spread or wider, without bound as the
    // gap closes — so capped, and the cap reached continuously.
    let held = |gap: f32, widest: f32, clear: f32, turn: f32, m: &FanMember| {
        let cap = (0.25 * m.chord).max(0.0);
        let cap = m.room.map_or(cap, |room| cap.min(room / slant(turn.cos())));
        let need = if gap >= widest {
            0.0
        } else if gap > 0.0 {
            clear / (2.0 * (0.5 * gap).sin())
        } else {
            f32::INFINITY
        };
        if need.is_nan() {
            0.0
        } else {
            need.min(cap)
        }
    };
    let fixed = |rank: usize| members[rank].fixed.filter(|t| t.is_finite());
    let pins: Vec<usize> = (0..members.len()).filter(|&r| fixed(r).is_some()).collect();
    // The room the paths that are not straight may turn in: the cap, or
    // past a straight path, as far as an even capped fan's step for each
    // path beyond it reaches, if that is further.
    let (mut low, mut high) = (-SPLAY_CAP, SPLAY_CAP);
    for m in members {
        (low, high) = (low.min(m.lean), high.max(m.lean));
    }
    // How much wider the cap's room opens on either side of the normal to
    // hold the leans there: the even fan opens with it, so that the paths
    // between spread evenly to the outermost.
    let opened = [low, high].map(|side| side.abs() / SPLAY_CAP);
    let even = (high - low) / last;
    for &rank in &pins {
        let turn = fixed(rank).unwrap_or(0.0);
        low = low.min(turn - rank as f32 * even);
        high = high.max(turn + (last - rank as f32) * even);
    }
    // What the room between two straight paths shares out to each step from
    // the first to the second; without bound for a path not between two.
    let mut share = vec![f32::INFINITY; members.len()];
    for two in pins.windows(2) {
        let (a, b) = (two[0], two[1]);
        let room = fixed(b).unwrap_or(0.0) - fixed(a).unwrap_or(0.0);
        share[a + 1..=b].fill((room / (b - a) as f32).max(0.0));
    }
    // How far each path's place in its band is from the band's middle, in
    // steps; and how far the band arches, which draws those steps in.
    let mut own = vec![0.0_f32; members.len()];
    let mut arching = vec![0.0_f32; members.len()];
    let mut first = 0;
    for mates in members.chunk_by(|a, b| a.band.is_some() && a.band == b.band) {
        for (place, own) in own[first..first + mates.len()].iter_mut().enumerate() {
            *own = place as f32 - 0.5 * (mates.len() - 1) as f32;
        }
        let open = mates.iter().map(|m| m.arch.map_or(0.0, |arch| arch.aligned()));
        arching[first..first + mates.len()].fill(open.fold(1.0, f32::min));
        first += mates.len();
    }
    let drawn = |rank: usize, inner: f32| inner + arching[rank] * (inner.min(BAND_ARCHED) - inner);
    // Past the cap by itself goes only a path that arches past a node, and the
    // outer ones of a band as far past that as they leave beside its middle.
    for (rank, m) in members.iter().enumerate() {
        let Some(arch) = m.arch else { continue };
        let most = SPLAY_CAP + arch.open * (arch.cap - SPLAY_CAP);
        let most = (most + arching[rank] * own[rank].abs() * BAND_ARCHED).min(STEEPEST.max(most));
        (low, high) = (low.min(-most), high.max(most));
    }
    // The step a line keeps from an arch beside it, wider for words.
    let beside = if words { widest * NARROWED } else { CLOSE };
    // The step each path keeps from the one before it, at `step`, or at
    // `inner` from one of its own band.
    let apart = |rank: usize, step: f32, inner: f32| -> f32 {
        let mates = members[rank].band.is_some() && members[rank].band == members[rank - 1].band;
        // Beside an arch a line only just parts from it: pushed out at one end
        // only, it would no longer have one height. And two arches over one
        // half keep what parts them anyway ([`Arch::over`]).
        let two = [members[rank - 1].arch, members[rank].arch];
        let open = two.map(|arch| arch.map_or(0.0, |arch| arch.aligned()));
        let near = step + open[0].max(open[1]) * (step.min(beside) - step);
        let step = match two {
            [Some(a), Some(b)] if a.out * b.out > 0.0 => {
                let [from, to] = [a, b].map(|arch| arch.turn + arch.off(1.0));
                near + open[0].min(open[1]) * (step.min((to - from).abs()) - near)
            }
            _ => near,
        };
        share[rank].min(if mates { drawn(rank, inner) } else { step })
    };
    // The least and the most each path may turn: packed as far toward `low`
    // and toward `high` as the steps allow, with the range of each, wider by
    // `slack` either way and by `rise` of a fountain's past the normal, each
    // straight path at its own. Whether the paths that are not straight fit.
    let fountain = [
        members.iter().filter(|m| m.range.0 < 0.0).count() >= FOUNTAIN,
        members.iter().filter(|m| m.range.1 > 0.0).count() >= FOUNTAIN,
    ];
    let mut turns = vec![(0.0_f32, 0.0_f32); members.len()];
    let mut packed = |step: f32, inner: f32, give: f32, rise: f32, slack: f32| -> bool {
        let reach = |rank: usize| {
            let (least, most) =
                members[rank].turns(give, fountain.map(|f| if f { rise } else { 0.0 }), slack);
            let aside = own[rank] * drawn(rank, inner);
            ((least + aside).max(low), (most + aside).min(high))
        };
        for rank in 0..members.len() {
            turns[rank].0 = match fixed(rank) {
                Some(turn) => turn,
                None if rank == 0 => reach(rank).0,
                None => (turns[rank - 1].0 + apart(rank, step, inner)).max(reach(rank).0),
            };
        }
        for rank in (0..members.len()).rev() {
            turns[rank].1 = match fixed(rank) {
                Some(turn) => turn,
                None if rank + 1 == members.len() => reach(rank).1,
                None => (turns[rank + 1].1 - apart(rank + 1, step, inner)).min(reach(rank).1),
            };
        }
        turns.iter().all(|(least, most)| *least <= *most + 1e-5)
    };
    // The least of `0..=most` at which `fits` holds, as at `most`.
    let least = |fits: &mut dyn FnMut(f32) -> bool, most: f32| {
        if fits(0.0) {
            return 0.0;
        }
        let (mut lo, mut hi) = (0.0, most);
        for _ in 0..24 {
            let mid = 0.5 * (lo + hi);
            if fits(mid) {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        hi
    };
    let anywhere = std::f32::consts::TAU;
    let even = if pins.is_empty() {
        widest.min(2.0 * SPLAY_CAP / last)
    } else {
        widest
            - least(
                &mut |by| packed(widest - by, widest - by, 1.0, 0.0, anywhere),
                widest,
            )
    };
    // What the fan gives so that each path has a turn in its range, one thing
    // after the other, each as little as it takes: a step of the even fan's
    // share, how far a path turns out toward where it goes, how far a fountain
    // rises, a step so narrow that two lines only just part, and at last the
    // half each goes to.
    // Lines of words keep that share, at which their letters clear each other.
    let share = even * NARROWED;
    let [narrow, close] = [NARROW, CLOSE].map(|step| if words { share } else { share.min(step) });
    let given = |gives: f32| {
        let [first, out, rise, second, back] =
            [0.0, 1.0, 2.0, 3.0, 4.0].map(|from| (gives - from).clamp(0.0, 1.0));
        let step = even - (even - narrow) * first - (narrow - close) * second;
        (step, 1.0 + out, rise, back * anywhere)
    };
    let mut fits = |gives: f32| {
        let (step, give, rise, slack) = given(gives);
        packed(step, even, give, rise, slack)
    };
    let gives = least(&mut fits, 5.0);
    if !fits(gives) {
        let given = |m: &FanMember| (m.fixed.unwrap_or(0.0), [0.0; 2]);
        return members.iter().map(given).collect();
    }
    let room = turns;
    // The even fan's turn, or further toward where it goes, as near as its
    // room allows: each two neighbors stay their step apart, both packings
    // being so.
    let turns: Vec<f32> = (0..members.len())
        .map(|rank| {
            let (least, most) = room[rank];
            let place = (rank as f32 - 0.5 * last) * even;
            let place = place * opened[usize::from(place > 0.0)];
            let aside = own[rank] * drawn(rank, even);
            let lean = members[rank].lean + aside;
            let place = match members[rank].lean {
                0.0 => place,
                l if l > 0.0 => place.max(lean),
                _ => place.min(lean),
            };
            let place = members[rank].arched(place - aside) + aside;
            fixed(rank).unwrap_or(place.clamp(least, most.max(least)))
        })
        .collect();
    // Each held out as far as the neighbor needs that needs more. A
    // fountain gives of its marks' air by how far it rises; an arch is past the
    // normal for what stands in its way, not for the fountain.
    let risen = members.iter().zip(&turns).map(|(m, turn)| {
        let up = (fountain[1] && m.range.1 > 0.0).then_some(m.range.0 - turn);
        let down = (fountain[0] && m.range.0 < 0.0).then_some(turn - m.range.1);
        (1.0 - m.arch.map_or(0.0, |arch| arch.open)) * up.into_iter().chain(down).fold(0.0, f32::max)
    });
    let air = (risen.fold(0.0, f32::max) / FOUNTAIN_RISE).min(1.0);
    let mates = |a: usize, b: usize| members[a].band.is_some() && members[a].band == members[b].band;
    let need = |rank: usize, other: usize, caps: bool| {
        let gap = (turns[other] - turns[rank]).abs();
        let gap = if (gap - even).abs() < 1e-5 { even } else { gap };
        // Two arches of one nest part at the nest's own step soon after, be they
        // closer at the start: a hold read from that would run away as they near.
        let gap = match (members[rank].arch, members[other].arch) {
            (Some(a), Some(b)) if a.out * b.out > 0.0 => gap + a.open.min(b.open) * (gap.max(NESTED) - gap),
            _ => gap,
        };
        let capped = caps && [rank, other].iter().any(|&at| members[at].cap.is_some());
        // Nor do those of one band need more for leaving as one: each runs beside
        // the next from where their leads end. But a cap stands no nearer than
        // where the lines have parted by as much as it needs.
        let gap = match mates(rank, other) && !capped {
            true => gap + arching[rank] * (gap.max(even) - gap),
            false => gap,
        };
        let two = [rank, other].map(|at| {
            let m = &members[at];
            m.cap.filter(|_| caps).unwrap_or((m.spread, m.clear, m.mark))
        });
        let widest = two.iter().fold(widest, |widest, two| widest.max(two.0));
        // The cap of a band keeps all its air: its line moves over to it.
        let air = if capped { 0.0 } else { air };
        let clear = match (words, two[0].2, two[1].2) {
            (false, Some(own), Some(beside)) => own.clear(&beside, 0.5 * (turns[rank] + turns[other]), air),
            _ => clear.max(two[0].1).max(two[1].1),
        };
        held(gap, widest, clear, turns[rank], &members[rank])
    };
    (0..members.len())
        .map(|rank| {
            let before = rank.checked_sub(1);
            let after = (rank + 1 < members.len()).then_some(rank + 1);
            let beside = [before, after].into_iter().flatten();
            let first = (beside.clone())
                .filter(|&other| !(members[rank].opens && mates(rank, other)))
                .fold(0.0, |most: f32, other| most.max(need(rank, other, true)));
            let hold = match members[rank].band {
                Some(_) => beside.fold(0.0, |most: f32, other| most.max(need(rank, other, false))),
                None => first,
            };
            (turns[rank], [hold, first])
        })
        .collect()
}

/// What one path, or a band as one, takes of a side it shares ([`Shared`]):
/// how far beside its middle it reaches (`half`), which only a band does, and
/// how far beside where it starts (`over`), which only one does whose lines
/// all start at one point; the turn it goes `to` from the side's normal; its
/// mark, or for a line of words how much it clears by.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Start {
    pub(crate) half: f32,
    pub(crate) over: f32,
    pub(crate) to: f32,
    pub(crate) clear: f32,
    pub(crate) mark: Option<Mark>,
}

impl Start {
    /// How far apart this one and `other` start to clear each other, and how
    /// far apart they run, straight across the way they leave: words by their
    /// whole height, marks by [`AMONG`] of the gap between two.
    fn apart(&self, other: &Start) -> [f32; 2] {
        let clear = match (&self.mark, &other.mark) {
            (Some(own), Some(beside)) => {
                let clear = own.clear(beside, 0.0, 0.0);
                [clear, clear - (1.0 - AMONG) * own.gap.max(beside.gap)]
            }
            _ => [self.clear.max(other.clear); 2],
        };
        clear.map(|clear| self.half + clear + other.half)
    }

    /// How much further off an outline it starts that it leaves in `turn` from
    /// its normal: its first glyph stands as far from it as one that leaves
    /// along that does.
    fn off(&self, turn: f32) -> f32 {
        let high = self.mark.map_or(self.clear, |mark| mark.across);
        (self.over + 0.5 * high) * turn.sin().abs()
    }

    /// How much it has of a say in where the middle of its side is: the more,
    /// the nearer it goes to straight ahead ([`AHEAD`]).
    fn weight(&self) -> f32 {
        let near = AHEAD * AHEAD / (self.to * self.to + STRAIGHT * STRAIGHT);
        1.0 + near * near
    }
}

/// Where a path starts on a side it shares: how far from where one alone
/// there would, and the turn from the side's normal to the outline's there;
/// how far along the side from its middle that is, and how far off it.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Place {
    pub(crate) at: Vec2,
    pub(crate) normal: f32,
    along: f32,
    off: f32,
}

/// How near straight ahead a path goes that keeps the middle of the side it
/// shares, and how near one does that no other has more of a say there than.
const AHEAD: f32 = 10.0 * std::f32::consts::PI / 180.0;
const STRAIGHT: f32 = std::f32::consts::PI / 180.0;

/// How far apart paths start that have all the room they want, as times of
/// what they need.
const AIRY: f32 = 1.5;
/// How far past a line's own way, or the normal, a side too short for its
/// lines may turn it to part them.
const PAST_WAY: f32 = 15.0 * std::f32::consts::PI / 180.0;
/// How much of the gap between two marks of a path others keep from it.
const AMONG: f32 = 0.5;
/// How much further apart along an outline paths start that leave it aslant, as
/// times of what they need straight across their way, at most.
const ASLANT: f32 = 2.0;
/// How many times the places of a side are found anew from how its paths leave
/// the outline at the last ones.
const PLACED: usize = 5;
/// How often the way along the side between two paths is halved to where they
/// clear each other.
const STEPPED: usize = 10;
/// How many steps the hold takes each time towards where the paths fit a side
/// too short for them.
const HELD: usize = 3;
/// The least two paths part as they are held out, as a share of what those of
/// their side do in the mean.
const PARTS: f32 = 0.25;
/// How short of room a side is, as a share, whose lines part evenly.
const EVENLY: f32 = 0.5;

/// The side of a node that several paths leave, each from a place of its own.
pub(crate) struct Shared<'a> {
    starts: &'a [Start],
    rim: &'a Rim<'a>,
    run: Run,
    /// Where one path alone there starts, and the side's normal.
    point: Vec2,
    normal: Vec2,
    /// Their places, in order, and the turns from the side's normal that they
    /// leave them in.
    pub(crate) places: Vec<Place>,
    pub(crate) turns: Vec<f32>,
    /// How far out all of them are held, where the side is too short for them.
    pub(crate) held: f32,
}

impl<'a> Shared<'a> {
    /// The side of `rim` whose middle is `point` and whose normal is `normal`,
    /// for paths of `starts`, in order, each of which leaves in the turn
    /// `leaves` says where the outline turns so. They start [`AIRY`] apart
    /// where the side holds that between its corners, closer where it does not;
    /// evenly about its middle, or as far as the side has room with the one
    /// there that goes straight ahead ([`Start::weight`]). Where they do not
    /// fit even as close as they clear each other, they part the more evenly
    /// and are all held out as far as lets them fit, each two as far apart
    /// there as they need. O(the starts).
    pub(crate) fn new(
        starts: &'a [Start],
        rim: &'a Rim<'a>,
        (point, normal): (Vec2, Vec2),
        free: [f32; 2],
        leaves: impl Fn(usize, f32) -> f32,
    ) -> Self {
        let apart: Vec<[f32; 2]> = starts.windows(2).map(|two| two[0].apart(&two[1])).collect();
        let widest = apart.iter().map(|apart| apart[0]).fold(0.0, f32::max);
        let run = rim.run(point, normal, free);
        let [before, after] = run.room;
        let all: f32 = starts.iter().map(Start::weight).sum();
        let mut side = Shared {
            starts,
            rim,
            run,
            point,
            normal,
            places: vec![Place::default(); starts.len()],
            turns: Vec::new(),
            held: 0.0,
        };
        let last = starts.len() - 1;
        // What a path's turn comes to where the side's paths part evenly about
        // `mean`, as far as `even` says.
        let parted = |k: usize, normal: f32, [even, mean]: [f32; 2]| {
            let (turn, to) = (leaves(k, normal), starts[k].to);
            let evenly = mean + (2.0 * k as f32 / last as f32 - 1.0) * SPLAY_CAP;
            let evenly = evenly.clamp(to.min(0.0) - PAST_WAY, to.max(0.0) + PAST_WAY);
            turn + even * (evenly - turn)
        };
        let mut parts = [0.0; 2];
        for _ in 0..PLACED {
            let turn = |k: usize, normal: f32| parted(k, normal, parts);
            side.turns = side.turned(turn);
            let least = side.gaps(0.0, &apart, turn);
            let need: f32 = least.iter().sum();
            let room = before + after;
            let short = (1.0 - room / need).max(0.0);
            let airy = least.iter().zip(&apart);
            let airy: Vec<f32> = airy.map(|(gap, apart)| gap.max(AIRY * apart[0])).collect();
            let wants: f32 = airy.iter().sum();
            let air = ((side.run.side - widest - need) / (wants - need)).clamp(0.0, 1.0);
            let air = if air.is_finite() { air } else { 0.0 };
            let (gaps, takes) = if short > 0.0 {
                let part: f32 = (0..last)
                    .map(|k| side.parts(side.turns[k + 1] - side.turns[k]))
                    .sum();
                let mut gaps = least;
                let mut takes = side.gaps(side.held, &apart, turn).iter().sum::<f32>();
                for _ in 0..HELD {
                    side.held = (side.held + (takes - room) / part).max(0.0);
                    gaps = side.gaps(side.held, &apart, turn);
                    takes = gaps.iter().sum();
                }
                // What the last step leaves over, all of them share.
                gaps.iter_mut().for_each(|gap| *gap *= room / takes);
                (gaps, room)
            } else {
                side.held = 0.0;
                let gaps = least.iter().zip(&airy);
                let gaps = gaps.map(|(least, airy)| least + air * (airy - least));
                (gaps.collect(), (need + air * (wants - need)).min(room))
            };
            let mut along = vec![-0.5 * takes; starts.len()];
            for (k, gap) in gaps.iter().enumerate() {
                along[k + 1] = along[k] + gap;
            }
            let mean = (along.iter().zip(starts)).map(|(along, start)| along * start.weight());
            let slide = -mean.sum::<f32>() / all;
            let slide = slide.max(0.5 * takes - before).min(after - 0.5 * takes);
            for (k, &along) in along.iter().enumerate() {
                side.places[k] = side.place(k, along + slide, turn).0;
            }
            // How short the side is, as a share of what its paths need, or what
            // share of that lies past its corners.
            let crowded = short.max(1.0 - (side.run.side / takes).min(1.0));
            let places = side.places.iter().enumerate();
            let sum: f32 = places.map(|(k, place)| leaves(k, place.normal)).sum();
            let mean = sum / starts.len() as f32;
            parts = [
                smoothstep((0.0, EVENLY), crowded),
                mean.clamp(SPLAY_CAP - ARCH_CAP, ARCH_CAP - SPLAY_CAP),
            ];
        }
        side.turns = side.turned(|k, normal| parted(k, normal, parts));
        for k in 0..=last {
            side.places[k] = side.place(k, side.places[k].along, |k, _| side.turns[k]).0;
        }
        side
    }

    /// The turns the paths leave in from where they start, in order, where
    /// `turn` is that of the one in a place from an outline that turns so.
    fn turned(&self, turn: impl Fn(usize, f32) -> f32) -> Vec<f32> {
        let places = self.places.iter().enumerate();
        let mut turns: Vec<f32> = places.map(|(k, place)| turn(k, place.normal)).collect();
        in_order(&mut turns);
        turns
    }

    /// Where the path in place `k` starts `along` the side: its first glyph as
    /// far off the outline as that of one that leaves along its normal; and the
    /// turn it leaves in, as `turn` has it. O(1).
    fn place(&self, k: usize, along: f32, turn: impl Fn(usize, f32) -> f32) -> (Place, f32) {
        let (_, normal) = self.stand(along, 0.0);
        let turn = turn(k, normal);
        let off = (self.point - self.run.from).dot(self.normal);
        let off = off + self.starts[k].off(turn - normal);
        let place = Place {
            at: self.stand(along, off).0,
            normal,
            along,
            off,
        };
        (place, turn)
    }

    /// How far two neighbors whose turns are `turn` apart part as they go, as a
    /// share of the way.
    fn parts(&self, turn: f32) -> f32 {
        let fan = (self.turns[self.turns.len() - 1] - self.turns[0]) / (self.turns.len() - 1) as f32;
        (2.0 * (0.5 * turn).sin()).max((PARTS * fan).max(0.01))
    }

    /// How far apart along the side each two neighbors start, about the middle
    /// between their places so far, so that they clear each other by `apart`
    /// ([`Start::apart`]) where both are held out by `held` and leave in the
    /// turns that `turn` says. O(the paths).
    fn gaps(&self, held: f32, apart: &[[f32; 2]], turn: impl Fn(usize, f32) -> f32 + Copy) -> Vec<f32> {
        let gap = |(k, apart): (usize, &[f32; 2])| {
            let middle = 0.5 * (self.places[k].along + self.places[k + 1].along);
            let clear = |gap: f32| {
                let (one, from) = self.place(k, middle - 0.5 * gap, turn);
                let (two, to) = self.place(k + 1, middle + 0.5 * gap, turn);
                let way = Vec2::from_angle(0.5 * (from + to)).rotate(self.normal);
                let owes = apart.map(|apart| apart - held * self.parts(to - from));
                let by = two.at - one.at;
                by.length() >= owes[0] && by.dot(way.perp()) >= owes[1]
            };
            let (mut low, mut high) = (0.0, ASLANT * apart[0].max(apart[1]));
            for _ in 0..STEPPED {
                let mid = 0.5 * (low + high);
                match clear(mid) {
                    true => high = mid,
                    false => low = mid,
                }
            }
            high
        };
        apart.iter().enumerate().map(gap).collect()
    }

    /// Where one starts `along` the side from its middle and `off` it, from
    /// where one alone there does, and the outline's turn there. O(1).
    fn stand(&self, along: f32, off: f32) -> (Vec2, f32) {
        let stand = self.rim.stand(self.run.at(along));
        let at = stand.point + stand.normal * off - self.point;
        (at, turn_to(self.normal, stand.normal))
    }

    /// Where a line of the band in place `k` starts that runs `aside` from its
    /// middle, clockwise, from where one alone on the side does. O(1).
    pub(crate) fn strand(&self, k: usize, aside: f32) -> Vec2 {
        let Place { along, off, .. } = self.places[k];
        self.stand(along + aside, off).0
    }
}

/// Turns as near those of `turns` as leaves none under the one before it.
fn in_order(turns: &mut [f32]) {
    let mut up = turns.to_vec();
    for k in 1..up.len() {
        up[k] = up[k].max(up[k - 1]);
    }
    for k in (1..turns.len()).rev() {
        turns[k - 1] = turns[k - 1].min(turns[k]);
    }
    for (turn, up) in turns.iter_mut().zip(up) {
        *turn = 0.5 * (*turn + up);
    }
}

/// How much of the way to its other end, and of the turn of the outline where
/// it starts, a path of a fan leaves in at most ([`ray`]).
const RAY_WAY: f32 = 0.49;
const RAY_NORMAL: f32 = 0.35;
/// How far off the outline's normal it leaves at most where it goes back past
/// that, and where it stands on the side it goes to.
const RAY_ASLANT: (f32, f32) = (
    60.0 * std::f32::consts::PI / 180.0,
    38.0 * std::f32::consts::PI / 180.0,
);

/// The turn one of several paths leaves a side in that goes `way` from the
/// side's normal and arrives in the turn `arrives`, where the outline turns by
/// `normal` from it: as an arch that arrives so would, or less far out, and
/// some of the outline's; or its own `lean` where that is further.
pub(crate) fn ray(normal: f32, way: f32, arrives: f32, lean: f32) -> f32 {
    let way = way.clamp(-FRAC_PI_2, FRAC_PI_2);
    let onward = smoothstep((-FRAC_PI_6, FRAC_PI_6), way * normal.signum());
    let aslant = RAY_ASLANT.0 + (RAY_ASLANT.1 - RAY_ASLANT.0) * onward;
    let most = RAY_WAY * way.abs();
    let back = arrives * way.signum();
    let arch = if back < 0.0 {
        most
    } else {
        // All but the way back, it may come round either way.
        let either = most * ((back - 3.0 * FRAC_PI_4) / FRAC_PI_4).clamp(0.0, 1.0);
        (2.0 * way.abs() - back).clamp(either, most)
    };
    let turn = RAY_NORMAL * normal.clamp(way.min(0.0), way.max(0.0)) + arch * way.signum();
    if lean.abs() > turn.abs() { lean } else { turn }.clamp(normal - aslant, normal + aslant)
}

/// Between which turns from `normal` the ways from `from` lie that pass
/// `node` within `air`: any, where it reaches round behind `from`. O(1).
pub(crate) fn turns_to(from: Vec2, normal: Vec2, node: Rect, air: f32) -> (f32, f32) {
    let (low, high) = (node.origin - air, node.max() + air);
    let corners = [low, Vec2::new(high.x, low.y), high, Vec2::new(low.x, high.y)];
    let ahead = (corners.iter()).all(|corner| (*corner - from).dot(normal) > 0.0);
    if !ahead {
        return (f32::NEG_INFINITY, f32::INFINITY);
    }
    corners
        .iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(least, most), corner| {
            let turn = turn_to(normal, *corner - from);
            (least.min(turn), most.max(turn))
        })
}

impl FanMember {
    /// The turns it may leave in, its lean among them, where the fan needs it
    /// to turn out `give` times as far toward where it goes, to rise past the
    /// normal by `rise` of [`FOUNTAIN_RISE`] where it goes to the near or the
    /// far half, and `slack` past all that.
    fn turns(&self, give: f32, rise: [f32; 2], slack: f32) -> (f32, f32) {
        let (least, most) = self.range;
        let past = |out: f32, rise: f32| rise * (FOUNTAIN_SHARE * out).min(FOUNTAIN_RISE);
        let (mut least, mut most) = (
            (least * give - past(most, rise[1]))
                .max(-SPLAY_CAP)
                .min(self.lean),
            (most * give + past(-least, rise[0]))
                .min(SPLAY_CAP)
                .max(self.lean),
        );
        if let Some(arch) = self.arch {
            let [inner, outer] = [2.0 - give, give].map(|times| arch.off(times));
            least += arch.aligned() * (arch.turn - least) + inner.min(outer);
            most += arch.aligned() * (arch.turn - most) + inner.max(outer);
        }
        (least - slack, most + slack)
    }

    /// `turn`, or as far as it arches past a node in its way, its arch's.
    pub(crate) fn arched(&self, turn: f32) -> f32 {
        self.arch.map_or(turn, |arch| arch.leaves(turn))
    }
}

/// How the two sides a path joins stand to each other, which says how it
/// bends between them (#450).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Sides {
    /// They face each other: the normal of the side the path leaves, and how
    /// much of the room ahead each end leaves to the other, as [`shorts`]
    /// says; and how long its handles are at least, as times of its way, for
    /// one that arches ([`Arch`]).
    Facing(Vec2, [f32; 2], f32),
    /// They stand about a quarter turn apart: the normal of the side the
    /// path leaves, and of the one it ends at.
    Round(Vec2, Vec2),
    /// They look the same way.
    Alike,
}

impl Sides {
    /// How a side of normal `there` stands to one of normal `here`. O(1).
    pub(crate) fn of(here: Vec2, there: Vec2) -> Self {
        match here.dot(there) {
            along if along < -0.5 => Sides::Facing(here, [0.0; 2], 0.0),
            along if along < 0.5 => Sides::Round(here, there),
            _ => Sides::Alike,
        }
    }

    /// The same, each end leaving `short` of the room ahead to the other. O(1).
    pub(crate) fn short(self, short: [f32; 2]) -> Self {
        match self {
            Sides::Facing(across, _, reach) => Sides::Facing(across, short, reach),
            other => other,
        }
    }

    /// The same, with handles no shorter than `reach` of the way. O(1).
    pub(crate) fn arching(self, reach: f32) -> Self {
        match self {
            Sides::Facing(across, short, _) => Sides::Facing(across, short, reach),
            other => other,
        }
    }
}

/// The turns a path may leave in without leaving away from where it goes
/// (#450, #453): from its side's normal, toward the half where its other end
/// lies and never past it, so a path whose other end lies straight ahead
/// leaves straight. `to` is the turn to its other end and `arrives` the turn
/// of the way it runs in there, both from the normal.
///
/// It turns out as far as the turn one arch would leave in, the way it
/// arrives mirrored about the way to its end, but no more than twice the way
/// there. Where that arch bends the other way, as between two sides a quarter
/// turn apart, a path that leaves too near the way to its end runs almost
/// straight and then turns a corner: there it turns out only [`ONE_ARC`] of
/// the way. It gives up that where a path between it and the normal goes over
/// to a facing side, which would swing out across it: the further out that
/// one's end lies (`within`, the turn to it; 0 for none), the further out it
/// may turn itself. Where the way it arrives is all but the way back, an arch
/// may go round either way, and the range opens as it nears that. It changes
/// over at once in one place: where the other end passes straight behind the
/// side, as only a side the file fixes lets it, and `to` goes from a half turn
/// one way to one the other way, a path beside others goes round the other way
/// from there. O(1).
pub(crate) fn range(to: f32, arrives: f32, within: f32) -> (f32, f32) {
    use std::f32::consts::{PI, TAU};
    let by = (to - arrives + PI).rem_euclid(TAU) - PI;
    let arch = (to + by) * to.signum();
    let out = ONE_ARC * to.abs() + (1.0 - ONE_ARC) * within.clamp(0.0, to.abs());
    let either = SPLAY_CAP * ((by.abs() - 3.0 * FRAC_PI_4) / FRAC_PI_4).clamp(0.0, 1.0);
    let most = arch.max(either).min(2.0 * to.abs()).max(out).min(SPLAY_CAP);
    if to < 0.0 {
        (-most, 0.0)
    } else {
        (0.0, most)
    }
}

/// The turn a path between two facing sides asks for (#450): toward its other
/// end, `ahead` of its lead along the side's normal and `aside` across it, as
/// [`SHORT_OF_WAY`] and the constants beside it say, and none where that lies
/// well ahead. So a way with little room ahead is one long shallow S, not a
/// drop, a shelf and a drop. `words` says that it is a line of words alone on
/// its side. Continuous. O(1).
pub(crate) fn lean(ahead: f32, aside: f32, words: bool) -> f32 {
    let leaning = if words { LEANING_WORDS } else { LEANING };
    lean_over(ahead, aside, leaning, BEHIND)
}

/// The turn an end of a path with control points of its own asks for (B74.5
/// on #453): toward the point the path passes first from there, `ahead` of
/// its lead along the side's normal and `aside` across it, as [`lean`] turns
/// one toward a facing side. But it leans on to a point that lies behind the
/// side it leaves, where a path that left straight out would turn on the
/// spot, and lets go only where that point lies straight behind
/// ([`ROUND_BEHIND`]). Continuous. O(1).
pub(crate) fn lean_to(ahead: f32, aside: f32) -> f32 {
    lean_over(ahead, aside, LEANING, ROUND_BEHIND)
}

/// The turn toward a point `ahead` and `aside`: [`SHORT_OF_WAY`] short of the
/// way there and no more than [`LEAN_CAP`], from none to all of it over the
/// ways `leaning`, and to none again over `behind`. None where the way is not
/// finite. O(1).
fn lean_over(ahead: f32, aside: f32, leaning: (f32, f32), behind: (f32, f32)) -> f32 {
    let way = aside.abs().atan2(ahead);
    let turn = (way - SHORT_OF_WAY).clamp(0.0, LEAN_CAP);
    let lean = turn * smoothstep(leaning, way) * (1.0 - smoothstep(behind, way));
    if lean.is_finite() {
        lean.copysign(aside)
    } else {
        0.0
    }
}

/// The turn a path alone on its side leaves it in, to a facing side that it
/// leaves in `other` (#453): its `own` lean, and where the path bends both
/// ways no less than `other`, so that both bends are equally full. Its other
/// end lies `ahead` along the side's normal and `aside` across it. Where the
/// way there is hardly further from the normal than `other`, the path is one
/// arc, which bends at this end alone: so it answers over [`ANSWER`] of how
/// much further it is. Continuous. O(1).
pub(crate) fn answer(own: f32, other: f32, ahead: f32, aside: f32) -> f32 {
    let other = other * aside.signum();
    let past = aside.abs().atan2(ahead) - other;
    let answer = other * smoothstep(ANSWER, past);
    if answer > own.abs() {
        answer.copysign(aside)
    } else {
        own
    }
}

/// The turn a path between two sides a quarter turn apart asks for at one of
/// them (#450): toward its other end, `ahead` of its lead along the side's
/// normal and `aside` across it, as [`ROUND_LEAN`] and the constants beside it
/// say, and none where that lies well ahead. So a path that has to come round
/// into a side starts turning early, in one sweep, instead of running past the
/// side and hooking back into it. Continuous. O(1).
pub(crate) fn lean_round(ahead: f32, aside: f32) -> f32 {
    let way = aside.abs().atan2(ahead);
    let lean = ROUND_LEAN * smoothstep(ROUND, way) * (1.0 - smoothstep(ROUND_BEHIND, way));
    if lean.is_finite() {
        lean.copysign(aside)
    } else {
        0.0
    }
}

/// How shallow a way is that goes `ahead` along a side's normal and `aside`
/// across it: from none, `0`, to `1`, over [`SHALLOW`]. O(1).
fn shallow(ahead: f32, aside: f32) -> f32 {
    smoothstep(SHALLOW, aside.abs().atan2(ahead))
}

/// From `0` at `from` to `1` at `to`, level at both. O(1).
fn smoothstep((from, to): (f32, f32), at: f32) -> f32 {
    let t = ((at - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// How much of a step along a direction goes ahead, `along` the cosine of its
/// turn from the normal, but no less than at the flattest a path leaves
/// ([`LEAN_CAP`]). O(1).
fn slant(along: f32) -> f32 {
    along.abs().max(LEAN_CAP.cos())
}

/// How far along the side's normal a fan may hold out a path that goes `way`
/// from its lead to its other end's, `ahead` of it along the normal (#450):
/// so far that the rest of the way still goes ahead, never back; where the
/// other end lies behind, further again the further behind it is, so that
/// nothing jumps as an end is dragged past the other. `words` says that a path
/// of the fan is a line of words. O(1).
pub(crate) fn hold_room(way: f32, ahead: f32, words: bool) -> f32 {
    let held = if words { HELD_AHEAD_WORDS } else { HELD_AHEAD };
    (held * ahead.abs()).max(LEAST_AHEAD * way)
}

/// The side of `rect` a path attaches to: `anchor`'s, or for
/// [`Anchor::Auto`] the side the ray from `rect`'s center toward
/// `toward` leaves it through (#296, rule 2): left or right where
/// `|dx| / half-width` is the larger, top or bottom otherwise — on a tie,
/// and for a ray of no length or not finite, top or bottom by `dy`'s sign,
/// top at 0. A box of no width and no height compares `|dx|` and `|dy|`.
/// Never [`Anchor::Auto`]. O(1).
pub(crate) fn side_toward(rect: Rect, anchor: Anchor, toward: Vec2) -> Anchor {
    if anchor != Anchor::Auto {
        return anchor;
    }
    let d = toward - rect.center();
    let d = if d.is_finite() { d } else { Vec2::ZERO };
    let half = rect.size * 0.5;
    let (across, along) = if half == Vec2::ZERO {
        (d.x.abs(), d.y.abs())
    } else {
        (d.x.abs() * half.y, d.y.abs() * half.x)
    };
    match (across > along, d.x > 0.0, d.y > 0.0) {
        (true, true, _) => Anchor::Right,
        (true, false, _) => Anchor::Left,
        (false, _, true) => Anchor::Bottom,
        (false, _, false) => Anchor::Top,
    }
}

/// The side across a box from `side`; [`Anchor::Auto`] has none and stays.
/// O(1).
pub(crate) fn opposite(side: Anchor) -> Anchor {
    match side {
        Anchor::Top => Anchor::Bottom,
        Anchor::Right => Anchor::Left,
        Anchor::Bottom => Anchor::Top,
        Anchor::Left => Anchor::Right,
        Anchor::Auto => Anchor::Auto,
    }
}

/// The midpoint of `side` of `rect`, and the side's outward normal.
/// [`Anchor::Auto`] reads as the top. O(1).
pub(crate) fn side_point(rect: Rect, side: Anchor) -> (Vec2, Vec2) {
    let (c, max) = (rect.center(), rect.max());
    match side {
        Anchor::Right => (Vec2::new(max.x, c.y), Vec2::X),
        Anchor::Bottom => (Vec2::new(c.x, max.y), Vec2::Y),
        Anchor::Left => (Vec2::new(rect.origin.x, c.y), -Vec2::X),
        Anchor::Top | Anchor::Auto => (Vec2::new(c.x, rect.origin.y), -Vec2::Y),
    }
}

/// The signed angle from `normal` to `toward`, radians in `-π..=π`:
/// positive turning as [`Vec2::from_angle`] turns, clockwise on the
/// screen. What the paths leaving one side are ordered by. `0` for a
/// direction of no length. O(1).
pub(crate) fn turn_to(normal: Vec2, toward: Vec2) -> f32 {
    let a = normal.perp_dot(toward).atan2(normal.dot(toward));
    if a.is_finite() {
        a
    } else {
        0.0
    }
}

/// The curves of a path (#296, rule 3): from `start` to `end`, each a
/// point, the direction the path leaves it in — at `end`, the
/// direction it leaves *backward*, the end side's outward normal for a
/// path that arrives straight on — and its lead, through each of `via`.
/// Point `k` of `n` is the point `k / (n + 1)` of the way along the
/// straight line from end to end, moved by `via[k - 1]`; one that is not
/// finite moves it nothing.
///
/// Each end first runs straight along its direction for its own lead —
/// its first two glyphs, and as far as the paths that share its point
/// hold their glyphs out, so they step square to their side however the
/// path then bends — but never more than a quarter of the straight line
/// from end to end. Between the two leads, one cubic between each
/// two points: at a lead's end along its direction, at a point between
/// along the line through the points on either side of it (a Catmull-Rom
/// spline), so the curves join without a kink. A lead's handle reaches
/// [`HANDLE_SHARE`] of how far its curve's other end lies along its
/// direction, and at least a third of the curve's chord, so a curve
/// between facing sides is an S as deep as the sides are apart and one
/// between a side and the side turned a quarter from it a round bend; a
/// handle between is a third of the tangent. `handles` scales the two
/// leads' handles, from `1`: less, the path turns toward its other end
/// sooner after each lead, as the paths of a crowded junction must to
/// keep clear of each other ([`untangle`]); still C1. `sides` is how the two
/// ends' sides stand to each other: with no points between, no handle between
/// two that face is longer than the room ahead allows ([`ahead`], #450), and
/// one between two a quarter turn apart reaches further where the path has to
/// come round into its side ([`ROUND_HANDLE`]). One that arches has as long
/// ones as its arch asks for ([`Arch`]).
///
/// Cost: O(`via`); one allocation, `via.len() + 3` curves.
pub(crate) fn path_through(
    start: (Vec2, Vec2, f32),
    end: (Vec2, Vec2, f32),
    via: &[Vec2],
    handles: f32,
    sides: Sides,
) -> Vec<Curve> {
    let handles = if handles.is_finite() {
        handles.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let (p0, p1) = (usable_point(start.0), usable_point(end.0));
    let room = 0.25 * p0.distance(p1);
    let lead = |l: f32| if l.is_finite() { l.clamp(0.0, room) } else { 0.0 };
    let (l0, l1) = (lead(start.2), lead(end.2));
    let (q0, q1) = (p0 + start.1 * l0, p1 + end.1 * l1);
    let n = via.len();
    let knot = |k: usize| match k {
        0 => q0,
        k if k > n => q1,
        k => through(p0, p1, via, k),
    };
    let (facing, rounds) = match sides {
        Sides::Facing(across, short, reach) if via.is_empty() => (Some((across, short, reach)), [None; 2]),
        Sides::Round(here, there) if via.is_empty() => (None, [Some(here), Some(there)]),
        _ => (None, [None; 2]),
    };
    // A lead's handle: along `dir`, as far as the curve reaches that way.
    let handle = |from: Vec2, dir: Vec2, to: Vec2, round: Option<Vec2>, end: usize| {
        let chord = to - from;
        let least = round.map_or(1.0 / 3.0, |normal| {
            let round = smoothstep(ROUND, turn_to(normal, chord).abs());
            1.0 / 3.0 + (ROUND_HANDLE - 1.0 / 3.0) * round
        });
        let long = HANDLE_SHARE * chord.dot(dir).abs().max(chord.length() * least);
        let long = facing.map_or(long, |(across, short, reach)| {
            let (far, long) = (short[1 - end], long.max(reach * chord.length()));
            long.max(far).min(ahead(across, dir, q1 - q0, [short[end], far]))
        });
        dir * (handles * long)
    };
    // The tangent at knot `k`, as a handle's reach: out of it for the
    // curve after, into it for the curve before.
    let tangent = |k: usize| -> Vec2 {
        if k == 0 {
            handle(q0, start.1, knot(1), rounds[0], 0)
        } else if k > n {
            -handle(q1, end.1, knot(n), rounds[1], 1)
        } else {
            (knot(k + 1) - knot(k - 1)) / 6.0
        }
    };
    let mut curves = Vec::with_capacity(n + 3);
    if l0 > 0.0 {
        curves.push(Curve::Line(p0, q0));
    }
    curves.extend((0..=n).map(|k| {
        let (a, b) = (knot(k), knot(k + 1));
        Curve::Cubic(a, a + tangent(k), b - tangent(k + 1), b)
    }));
    if l1 > 0.0 {
        curves.push(Curve::Line(q1, p1));
    }
    curves
}

/// How far aside of what lies ahead a path ends, as shares of that: up to the
/// first it goes no way over the paths past it, from the second on it lies
/// under them ([`shorts`]).
const UNDER: (f32, f32) = (0.25, 0.75);

/// How a fan's lines pass over one another toward ends that lie unevenly far
/// ahead ([`shorts`]).
struct Rise {
    /// How much of its level a path leaves clear below the next one out,
    /// which runs over it.
    clear: f32,
    /// The most that the next one rises, as times of how much deeper it ends:
    /// so an end hardly deeper than its neighbor's hardly moves the line.
    deeper: f32,
    /// How much of its room ahead it rises even where it ends no deeper.
    level: f32,
}

/// The rise of a line of marks. Where the ends lie level the order the paths
/// leave in keeps them apart already.
const RISE: Rise = Rise {
    clear: 0.25,
    deeper: 3.0,
    level: 0.0,
};

/// The rise of a line of words, whose glyphs are wider: two of them need room
/// on level ends too.
const RISE_WORDS: Rise = Rise {
    clear: 0.4,
    deeper: 2.0,
    level: 0.4,
};

/// How many paths on one side of a fan leave no room for [`Rise::level`]:
/// under the first count each has all of it, from the second on none.
const FULL_SIDE: (f32, f32) = (3.0, 3.5);

/// How much of the room ahead of each path of a fan is left to its far end,
/// so that it runs over to its place above the siblings it has to pass (#450,
/// ruling B73.4). `ways` is each one's room ahead and its way aside, in the
/// fan's order, and how far it goes over to it, `1`, and less as it arches
/// instead ([`Arch`]), which takes nothing and is nothing to pass; `None` for a
/// path that is none of this fan's concern, which runs straight or not between
/// two facing sides.
///
/// A path goes over to its side at the level of the shallower of its two
/// ends' handles, so an outer one whose far end lies deeper would go over
/// under an inner one, and cross it. So from the middle outward each path is
/// given no deeper a level than its inner neighbor's, less [`Rise::clear`] of
/// it, and rises for that no more than how much deeper it ends asks for
/// ([`Rise::deeper`]). What lies past that level is its far end's, which
/// draws the long fall to it as one bend. As far as the neighbor goes little
/// aside, it takes nothing: there is nothing of it to pass over. Paths that
/// end at one place have nothing to pass of each other. O(n).
pub(crate) fn shorts(ways: &[Option<[f32; 3]>], words: bool) -> Vec<f32> {
    let rise = if words { &RISE_WORDS } else { &RISE };
    // How much one ends under the paths past it, from not at all to wholly.
    let under = |[ahead, aside, goes]: [f32; 3]| goes * smoothstep(UNDER, aside.abs() / ahead);
    let mut shorts = vec![0.0; ways.len()];
    let mut side = |ranks: &mut dyn Iterator<Item = usize>, sign: f32| {
        let here = |way: &[f32; 3]| way[0] > 0.0 && sign * way[1] >= 0.0;
        let beside: f32 = ways
            .iter()
            .flatten()
            .filter(|way| here(way))
            .map(|&way| under(way))
            .sum();
        let level = rise.level * (1.0 - smoothstep(FULL_SIDE, beside));
        // Under how much a path goes over to its side, as its neighbor within
        // says, and as it says to the next; and how far aside it ends.
        let (mut over, mut own, mut last) = (None, None, f32::NAN);
        for rank in ranks {
            let Some(way) = ways[rank].filter(here) else {
                continue;
            };
            let [ahead, aside, goes] = way;
            if aside != last {
                (over, last) = (own, aside);
            }
            let short = over.map_or(0.0, |(most, by): (f32, f32)| {
                let asked = (rise.deeper * (ahead - most)).max(level * ahead);
                goes * by * (ahead - (1.0 - rise.clear) * most).min(asked).max(0.0)
            });
            shorts[rank] = short;
            own = Some((ahead - short, under(way)));
        }
    };
    side(&mut (0..ways.len()), 1.0);
    side(&mut (0..ways.len()).rev(), -1.0);
    shorts
}

/// How long a handle along `dir` may be on a path that goes `way`, from lead
/// to lead, between two sides whose normal is `across`, so that the path
/// never runs back along it (#450): [`HANDLE_AHEAD`] of the room ahead at the
/// turn it leaves in, less on a shallow way. `own` and `far` are how much of
/// the room its own end and the other one keep to themselves ([`shorts`]): the
/// two ends share the rest, and this handle runs through what is kept at the
/// other end too. Where the other end lies behind it grows again with how
/// far, so that nothing jumps. O(1).
fn ahead(across: Vec2, dir: Vec2, way: Vec2, [own, far]: [f32; 2]) -> f32 {
    let (room, least) = (way.dot(across), LEAST_AHEAD * way.length());
    if room < 0.0 {
        return least - HANDLE_AHEAD * room;
    }
    let less = (HANDLE_AHEAD - HANDLE_AHEAD_SHALLOW) * shallow(room, across.perp_dot(way));
    let shared = (room - own - far).max(0.0);
    (((HANDLE_AHEAD - less) * shared + far.min(room)) / slant(dir.dot(across))).max(least)
}

/// The way of one line of a band (#438), `aside` from its `middle`, to the
/// right of the way it runs: from where it starts along the way it leaves in,
/// most of as far as it is held out ([`BESIDE_HOLD`]), never past a quarter of
/// the way to the other end; then over to its place and along it; and to the
/// other end as it left the first. `ends` are how it leaves each.
///
/// It comes to its place where its way out and its place meet, rounded: as
/// far past the hold again as it was from there, but between one and three
/// times as far as it still has to go over. Where the middle bends there,
/// the inner of two lines comes to its place sooner and the outer later,
/// like the lanes of a road, so that neither cuts the corner of the other.
///
/// As far as the middle `arches`, `0` to `1`, the line does as
/// [`arch_beside`] has it instead: its ends are arches of their own then, and
/// a way that first ran flat and then came over to its place would bend back.
///
/// Cost: O(1): the middle has at most three curves, read at a fixed number
/// of points. A few allocations.
pub(crate) fn path_beside(middle: &[Curve], aside: f32, ends: [Departs; 2], arches: f32) -> Vec<Curve> {
    let arch = (arches > 0.0).then(|| arch_beside(middle, aside, ends));
    match arch.flatten() {
        Some(arch) if arches >= 1.0 => arch,
        Some(arch) => between(&lane_beside(middle, aside, ends), &arch, arches),
        None => lane_beside(middle, aside, ends),
    }
}

/// How a line of a band leaves a node: how far from where the band's middle
/// does, its way there, and its hold.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Departs {
    pub(crate) off: Vec2,
    pub(crate) way: Vec2,
    pub(crate) hold: f32,
}

/// The way of a line of a band whose `middle` arches, `aside` from it to the
/// right of the way it runs (V1-B74.12 on #453): an arch of its own, from
/// where it starts, as far beside the middle where it has risen as at its top,
/// and turned one way from end to end. So each handle of the middle moves out
/// by what moves the top by `aside`, and along the way as far as it takes to
/// part the two there: of an outer line back toward its node, which it leaves
/// steeper, but no more than its own of the `ends` says, and of an inner one
/// on, which it leaves flatter. Each end first runs straight as the middle
/// does, and through most of what it is held out ([`BESIDE_HOLD`]). `None`
/// where the middle is no arch. O(1).
fn arch_beside(middle: &[Curve], aside: f32, ends: [Departs; 2]) -> Option<Vec<Curve>> {
    let &[Curve::Line(from, a), Curve::Cubic(_, b, c, _), Curve::Line(d, to)] = middle else {
        return None;
    };
    let (points, leads) = ([from, to], [from.distance(a), to.distance(d)]);
    let chord = from.distance(to);
    let along = (to - from).try_normalize()?;
    let right = along.perp();
    // Which side it arches to, and how far out of that the line lies.
    let side = (b + c - from - to).dot(right).signum();
    let (up, out) = (right * side, aside * side);
    // What its two starts do of that, and where the two have parted.
    let starts = ends.map(|end| end.off.dot(up));
    let rise = (out - 0.5 * (1.0 - TOP_OF_HANDLES) * (starts[0] + starts[1])) / TOP_OF_HANDLES;
    let [early, late] = [PARTED, 1.0 - PARTED].map(|t| 3.0 * PARTED * (1.0 - PARTED) * t);
    let [first, last] = [1.0 - PARTED, PARTED].map(|t| t.powi(3));
    let ways = [0, 1].map(|k| {
        let way = [b, c][k] - points[k];
        let on = along * [1.0, -1.0][k];
        let slant = way.normalize_or(on);
        let (flat, steep) = (slant.dot(on), slant.dot(up));
        let way = way + up * rise - ends[k].off;
        let (far, high) = (way.dot(on), way.dot(up));
        // What moving its handles and its starts out leaves to part the two.
        let over = (early + late) * rise + first * starts[k] + last * starts[1 - k];
        let left = out.signum() * (out - over * flat);
        let on_by = (left / ((late - early) * steep).max(f32::EPSILON)).max(0.0);
        let most = if out > 0.0 {
            // Steeper than its fan has it, it would run into the next arch.
            let own = ends[k].way;
            let steepest = own.dot(up).max(0.0) / own.dot(on).max(f32::EPSILON);
            (far - high / steepest.max(f32::EPSILON)).min(0.5 * far)
        } else {
            // Its handles stay apart.
            0.45 * chord - far
        };
        way - on * (out.signum() * on_by.min(most.max(0.0)))
    });
    let [(a, b), (d, c)] = [0, 1].map(|k| {
        let hold = if ends[k].hold.is_finite() {
            BESIDE_HOLD * ends[k].hold
        } else {
            0.0
        };
        let long = ways[k].length();
        let lead = leads[k].max(hold).min(0.5 * long);
        let from = points[k] + ends[k].off;
        (from + ways[k] * (lead / long.max(f32::EPSILON)), from + ways[k])
    });
    Some(vec![
        Curve::Line(from + ends[0].off, a),
        Curve::Cubic(a, b, c, d),
        Curve::Line(d, to + ends[1].off),
    ])
}

/// The top of a curve between two handles of one height, as a share of it, and
/// how far along such a curve its neighbor in a band has parted from it
/// ([`arch_beside`]).
const TOP_OF_HANDLES: f32 = 0.75;
const PARTED: f32 = 0.2;

/// The way a `share` of the way from one to another of the same two ends, each
/// with a straight lead at both, drawn as [`BESIDE_PIECES`] curves between the
/// two leads. O(1).
fn between(one: &[Curve], other: &[Curve], share: f32) -> Vec<Curve> {
    let read = |curves: &[Curve]| {
        let lead = |curve: Option<&Curve>| match curve {
            Some(Curve::Line(a, b)) => a.distance(*b),
            _ => 0.0,
        };
        let length = path_length(curves);
        let arc = ArcPath::open(curves, (length / BESIDE_READS).max(1e-2));
        let (first, last) = (lead(curves.first()), lead(curves.last()));
        let run = arc.length() - first - last;
        let knots = (0..=BESIDE_PIECES).map(|k| arc.at(first + run * k as f32 / BESIDE_PIECES as f32));
        (arc.at(0.0).0, knots.collect::<Vec<_>>(), arc.at(arc.length()).0)
    };
    let ((from, ones, to), (_, others, _)) = (read(one), read(other));
    let mut knots: Vec<(Vec2, Vec2)> = (ones.iter().zip(&others))
        .map(|(a, b)| (a.0.lerp(b.0, share), a.1.lerp(b.1, share).normalize_or(a.1)))
        .collect();
    knots[0].1 = (knots[0].0 - from).normalize_or(knots[0].1);
    knots[BESIDE_PIECES].1 = (to - knots[BESIDE_PIECES].0).normalize_or(knots[BESIDE_PIECES].1);
    let mut curves = vec![Curve::Line(from, knots[0].0)];
    curves.extend(knots.windows(2).map(|two| bend(two[0], two[1])));
    curves.push(Curve::Line(knots[BESIDE_PIECES].0, to));
    curves
}

/// [`path_beside`] of a band that does not arch: it runs beside the middle.
fn lane_beside(middle: &[Curve], aside: f32, ends: [Departs; 2]) -> Vec<Curve> {
    let (Some(first), Some(last)) = (middle.first(), middle.last()) else {
        return Vec::new();
    };
    let points = [first.point(0.0) + ends[0].off, last.point(1.0) + ends[1].off];
    let chord = points[0].distance(points[1]);
    let arc = ArcPath::open(middle, (chord / BESIDE_READS).max(1e-2));
    let length = arc.length();
    // The middle `s` along from end `k`, and which way it runs on there; and
    // the point beside it.
    let at = |k: usize, s: f32| match k {
        0 => arc.at(s),
        _ => {
            let (point, way) = arc.at(length - s);
            (point, -way)
        }
    };
    let own = [aside, -aside];
    let beside = |k: usize, s: f32| {
        let (point, way) = at(k, s);
        (point + way.perp() * own[k], way)
    };
    // Where each end's hold ends, how far along the middle that lies, and how
    // much further along it the line has come over.
    let leave = |k: usize| {
        let Departs { off, way, hold } = ends[k];
        let hold = if hold.is_finite() {
            (BESIDE_HOLD * hold).clamp(0.0, 0.25 * chord)
        } else {
            0.0
        };
        let from = points[k] + way * hold;
        let guess = hold * way.dot(at(k, 0.0).1).max(0.0);
        let (point, along) = at(k, guess);
        let s = (guess + (from - point).dot(along)).max(0.0);
        let (point, along) = at(k, s);
        let left = own[k] - (from - point).dot(along.perp());
        let slope = along.perp_dot(way) / along.dot(way).max(1e-3);
        let over = match left / slope {
            meet if meet > 0.0 => (2.0 * meet).clamp(left.abs(), 3.0 * left.abs()),
            _ => 3.0 * left.abs(),
        };
        // In a bend, the outer of two lines comes to its place later.
        let (_, on) = at(k, s + 3.0 * left.abs());
        let half = std::f32::consts::FRAC_PI_4;
        let outside = (-0.5 * along.angle_to(on)).clamp(-half, half);
        let later = BESIDE_HOLD * own[k] * outside.tan();
        let least = 0.5 * left.abs().max(off.length());
        (from, s, (over.max(0.5 * hold) + later).max(least))
    };
    let (a, b) = (leave(0), leave(1));
    let share = ((length - a.1 - b.1) / (a.2 + b.2)).clamp(0.0, 1.0);
    let share = if share.is_finite() { share } else { 0.0 };
    let placed = [a.1 + share * a.2, length - b.1 - share * b.2];
    let mut curves = Vec::with_capacity(BESIDE_PIECES + 4);
    if a.0 != points[0] {
        curves.push(Curve::Line(points[0], a.0));
    }
    let mut here = (a.0, ends[0].way);
    let run = placed[1] - placed[0];
    let pieces = if run > 1e-3 * length { BESIDE_PIECES } else { 0 };
    for k in 0..=pieces {
        let there = beside(0, placed[0] + run * k as f32 / pieces.max(1) as f32);
        curves.push(bend(here, there));
        here = there;
    }
    curves.push(bend(here, (b.0, -ends[1].way)));
    if b.0 != points[1] {
        curves.push(Curve::Line(b.0, points[1]));
    }
    curves
}

/// How a line of a band ends at a node where the band opens for a cap
/// (ruling V1-B49.5).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Opening {
    /// How far beside the band's middle it is there, positive along the
    /// [`perp`](Vec2::perp) of the way out of the node: with the least air
    /// between the lines, and with all of it.
    pub(crate) aside: [f32; 2],
    /// How far along the middle from the node it is that far beside it.
    pub(crate) at: f32,
    /// How far the line of the band that moves the most moves over for that,
    /// as `aside` has it.
    pub(crate) over: [f32; 2],
}

/// How long the stretch is over which a band opens for a cap, against how
/// far its lines move over for it: so long that none is seen to bend.
const OPENING_REACH: f32 = 30.0;

/// The `way` of a line of a band, and which of its curves lie in openings of
/// it for lines that cross it, as [`path_beside`] and [`Weave::curves`] draw
/// it about `middle`, but opened at each end that `opens` says (ruling
/// V1-B49.5): it leaves the band's course by one even bend, which never turns
/// back, over a stretch [`OPENING_REACH`] times as long as the band's lines
/// move over, or over what length there is; the rest of it stays as it was,
/// point for point. `air` is the share the lines have of the air between
/// them; `None` for a woven line, which goes from the cap to its first peak
/// in one arc (`open_woven`).
///
/// Cost: O(its curves), and the middle's table for a line that opens.
pub(crate) fn opened(
    way: (Vec<Curve>, Vec<Range<usize>>),
    middle: &[Curve],
    opens: [Option<Opening>; 2],
    air: Option<f32>,
) -> (Vec<Curve>, Vec<Range<usize>>) {
    if opens == [None, None] {
        return way;
    }
    // One that arches is a single curve from lead to lead: only the beginning
    // of it is drawn anew.
    let (way, arched) = match way.0[..] {
        [from, Curve::Cubic(..), to] => {
            let pieces = BESIDE_PIECES as f32;
            let piece = |k: usize| part_of(&way.0[1], k as f32 / pieces, (k + 1) as f32 / pieces);
            let pieces = (0..BESIDE_PIECES).map(piece);
            (
                ([from].into_iter().chain(pieces).chain([to]).collect(), way.1),
                true,
            )
        }
        _ => (way, false),
    };
    let straight = |curve: Option<&Curve>| usize::from(matches!(curve, Some(Curve::Line(..))));
    // What lies between the curves that bring it to its course: two of an
    // arch's, which has parted from the middle by then ([`PARTED`]).
    let ease = [way.0.first(), way.0.last()].map(|end| 1 + straight(end) + usize::from(arched));
    let course = way.0.len().saturating_sub(ease[0] + ease[1]);
    let course = if opens.iter().all(Option::is_some) {
        course / 2
    } else {
        course
    };
    // How sharply the first eye past each end of a woven line turns, before
    // either is opened.
    let own = [0, 1].map(|k| {
        let first = |at: &usize| (ease[k]..ease[k] + EYE_KNOTS as usize).contains(at);
        let of = |at: usize| if k == 0 { at } else { way.0.len() - 1 - at };
        let turns = (0..way.0.len()).filter(first).map(|at| {
            let curve = &way.0[of(at)];
            let [out, into] = [0.0, 1.0].map(|t| curve.derivative(t).normalize_or_zero());
            sharpest(curve, out, into)
        });
        turns.fold(0.0, f32::max)
    });
    let mut way = way;
    for (k, open) in opens.iter().enumerate() {
        if let Some(open) = open {
            let (back, middle) = match k {
                0 => (way, middle.to_vec()),
                _ => (run_back(&way.0, &way.1), run_back(middle, &[]).0),
            };
            let count = ease[k]..ease[k] + course;
            let done = match air {
                Some(air) => {
                    let [aside, over] = [open.aside, open.over].map(|of| of[0] + (of[1] - of[0]) * air);
                    let reach = open.at + OPENING_REACH * over;
                    open_start(back, &middle, (aside, open.at), count, reach)
                }
                None => open_woven(back, &middle, (open.aside[0], open.at), (ease[k], own[k])),
            };
            way = if k == 0 { done } else { run_back(&done.0, &done.1) };
        }
    }
    way
}

/// [`opened`] at the start of `way`, to be `aside` of the middle `at` from
/// there: as many of its first curves drawn anew as are `reach` long, within
/// `count`.
fn open_start(
    way: (Vec<Curve>, Vec<Range<usize>>),
    middle: &[Curve],
    (aside, at): (f32, f32),
    count: Range<usize>,
    reach: f32,
) -> (Vec<Curve>, Vec<Range<usize>>) {
    let (curves, openings) = way;
    let mut drawn = count.start.min(curves.len());
    let mut length = path_length(&curves[..drawn]);
    while drawn < count.end.min(curves.len()) && length < reach {
        length += path_length(&curves[drawn..=drawn]);
        drawn += 1;
    }
    let Some(last) = drawn.checked_sub(1).map(|last| &curves[last]) else {
        return (curves, openings);
    };
    let (to, into) = (last.point(1.0), last.derivative(1.0).normalize_or_zero());
    // Where along the middle it comes to its course, and how far beside it.
    let arc = ArcPath::open(middle, (path_length(middle) / BESIDE_READS).max(1e-2));
    let end = (0..8).fold(length, |s, _| {
        let (point, along) = arc.at(s);
        (s + (to - point).dot(along)).clamp(0.0, arc.length())
    });
    let (point, along) = arc.at(end);
    let course = (to - point).dot(along.perp());
    // One that arches still comes nearer the middle there, or parts from it.
    let parts = (along.perp_dot(into) / along.dot(into).max(0.5)).clamp(-1.0, 1.0);
    // Beside the course by the square of what is left of the stretch, so that
    // it is as far over as the cap needs where that stands.
    let left = 1.0 - (at / end.max(1e-3)).min(1.0 / 3.0);
    let over = (aside - course + parts * left * end) / (left * left);
    let pieces = drawn.max(2);
    let beside = |k: usize| {
        let left = 1.0 - k as f32 / pieces as f32;
        let (point, way) = arc.at(end * (1.0 - left));
        let slope = parts - 2.0 * over * left / end.max(1e-3);
        (
            point + way.perp() * (course - parts * left * end + over * left * left),
            (way + way.perp() * slope).normalize_or_zero(),
        )
    };
    let mut out = Vec::with_capacity(curves.len() + 2);
    let mut here = beside(0);
    for k in 1..=pieces {
        let there = if k == pieces { (to, into) } else { beside(k) };
        out.push(bend(here, there));
        here = there;
    }
    out.extend_from_slice(&curves[drawn..]);
    let moved = |at: usize| at + pieces - drawn;
    (
        out,
        openings.iter().map(|o| moved(o.start)..moved(o.end)).collect(),
    )
}

/// [`opened`] at the start of a woven line's `way`, to be `aside` of the
/// middle `at` from there: one arc from that place to its wave, which it
/// comes to where it does without a cap, at the end of its first `ease`
/// curves, or as little further on as it takes to bend hardly more than
/// `own`, the sharpest of the eye it goes on to ([`OPENING_BEND`]): within
/// half an eye, and before it first opens for a line that crosses it.
///
/// How much further is the sum of how much each place before is too sharp,
/// not the first place that will do, so that it moves on evenly as a node is
/// dragged. A way that is a mere point stays as it is. O(one eye).
fn open_woven(
    (curves, openings): (Vec<Curve>, Vec<Range<usize>>),
    middle: &[Curve],
    (aside, at): (f32, f32),
    (ease, own): (usize, f32),
) -> (Vec<Curve>, Vec<Range<usize>>) {
    let crossed = openings
        .first()
        .map_or(curves.len(), |first| first.start.max(ease));
    let last = crossed.min(ease + EYE_KNOTS as usize / 2);
    let mut ends = Vec::with_capacity(last);
    for curve in &curves[..last] {
        let before = ends.last().copied().unwrap_or(0.0);
        ends.push(before + path_length(std::slice::from_ref(curve)));
    }
    let arc = |s: f32| {
        let k = ends.partition_point(|end| *end < s).min(last.checked_sub(1)?);
        let before = k.checked_sub(1).map_or(0.0, |k| ends[k]);
        let t = ((s - before) / (ends[k] - before).max(1e-3)).clamp(0.0, 1.0);
        let (to, into) = (curves[k].point(t), curves[k].derivative(t).normalize_or_zero());
        let first = middle.first()?;
        let (node, way) = (first.point(0.0), first.derivative(0.0).normalize_or_zero());
        if way == Vec2::ZERO || into == Vec2::ZERO {
            return None;
        }
        let at = at.min(0.5 * node.distance(to));
        let from = node + way * at + way.perp() * aside;
        // An arc leaves its chord as it comes to it.
        let chord = (to - from).normalize_or_zero();
        let out = 2.0 * into.dot(chord) * chord - into;
        let lean = way.angle_to(out).clamp(-OPENING_LEAN, OPENING_LEAN);
        let out = Vec2::from_angle(lean).rotate(way);
        let curve = arch((from, out), (to, into), EVEN);
        let sharp = sharpest(&curve, out, into);
        let mut bent = vec![Curve::Line(from - out * at, from), curve];
        // Hardly any of the curve it comes to may be left.
        bent.extend((t < 1.0 - 1e-3).then(|| part_of(&curves[k], t, 1.0)));
        Some((k + 1, bent, sharp))
    };
    let nearest = ends.get(ease.max(1) - 1).copied().unwrap_or(0.0);
    let step = (ends.last().map_or(0.0, |end| end - nearest)).max(0.0) / OPENING_TRIES as f32;
    let tries = (0..=OPENING_TRIES).map(|k| arc(nearest + k as f32 * step).map(|(.., sharp)| sharp));
    let bent = tries.collect::<Option<Vec<f32>>>().and_then(|tries| {
        let least = tries.iter().copied().fold(f32::INFINITY, f32::min);
        let good = least.max(OPENING_BEND * own).max(1e-6);
        let (mut so_far, mut further) = (1.0_f32, 0.0);
        for sharp in tries {
            so_far = so_far.min(((sharp / good - 1.0) / (OPENING_BEND - 1.0)).clamp(0.0, 1.0));
            further += so_far;
        }
        arc(nearest + step * further.min(OPENING_TRIES as f32))
    });
    let Some((drawn, mut out, _)) = bent else {
        return (curves, openings);
    };
    let new = out.len();
    out.extend_from_slice(&curves[drawn..]);
    let moved = |at: usize| (at + new).saturating_sub(drawn).max(1);
    let openings = openings.iter().map(|o| moved(o.start)..moved(o.end));
    (out, openings.collect())
}

/// The part of `curve` from `start` to `end`, the very same points. O(1).
fn part_of(curve: &Curve, start: f32, end: f32) -> Curve {
    let third = (end - start) / 3.0;
    let [from, to] = [start, end].map(|t| curve.point(t));
    let [a, b] = [(from, start, third), (to, end, -third)].map(|(at, t, by)| at + curve.derivative(t) * by);
    Curve::Cubic(from, a, b, to)
}

/// At how many places the last arc of a woven line is tried.
const OPENING_TRIES: usize = 16;

/// How far a woven line leans from the middle of its band at the most where
/// it leaves a cap, in radians.
const OPENING_LEAN: f32 = 1.0;

/// How sharp the last arc of a woven line may be where its band opens for a
/// cap, against the eye it comes from: no sharper than is taken for a part
/// of the wave, with the last eye left as open as it can be. One as much
/// sharper again is as bad as any.
const OPENING_BEND: f32 = 1.15;

/// The most lines of one band that are woven (#443): more run side by side.
pub(crate) const MAX_WOVEN: usize = 8;

/// How one line of a band is woven with the others (#443): each winds about
/// the band's middle as a wave of the one height and length, the lines a
/// share of a wave behind one another, so that each two of them cross every
/// half wave and no three at one point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Weave {
    /// Which of the band's lines it is, from the left of the way from the
    /// node of the lower ident to the other, and how many there are.
    pub(crate) line: usize,
    pub(crate) of: usize,
    /// How often each two of them cross.
    pub(crate) crossings: usize,
    /// What the eyes between them are measured by: how far apart two of the
    /// lines clear each other.
    pub(crate) unit: f32,
    /// What each of them is made of.
    pub(crate) strands: [Strand; MAX_WOVEN],
}

/// What a line that others cross is made of (#443): what it opens by.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Strand {
    /// The box round the largest of its glyphs.
    pub(crate) ink: Vec2,
    /// The gap between two of its marks.
    pub(crate) gap: f32,
    /// For a line of words, how far it runs, level and upright, before it
    /// has set a whole word of more than one letter, wherever in its text it
    /// goes on; nothing for one of marks.
    pub(crate) word: Vec2,
    /// How far from its node its first letter stands.
    pub(crate) air: f32,
}

impl Strand {
    fn worded(&self) -> bool {
        self.word != Vec2::ZERO
    }
}

/// The least length of an eye, and its least and its most height, in
/// [`Weave::unit`]s.
const LEAST_EYE: f32 = 4.5;
const EYE_HEIGHT: [f32; 2] = [2.0, 7.0];

/// How much of its bend the middle of a band keeps where its lines cross:
/// about a straighter one the eyes to either side of it are alike.
pub(crate) const WOVEN_BEND: f32 = 0.5;

/// How steeply a line at the most crosses the way of the weave: what holds
/// the height of an eye to its length, and words set along it readable.
const WEAVE_STEEP: f32 = 0.58;

/// How many knots [`Weave::curves`] draws an eye from.
const EYE_KNOTS: f32 = 6.0;

impl Weave {
    /// It, crossing as often between the two `points` as it can of the times
    /// it asks to: as often as leaves the eyes open and
    /// [`the words room`](Self::holds_words); `None` where its lines run
    /// side by side. It reads nothing but the two points and what the lines
    /// are made of, and each number has the one distance from which on it is
    /// drawn, so that none comes and goes as a node is dragged.
    ///
    /// Cost: at most the crossings asked for times [`Self::holds_words`].
    pub(crate) fn fitting(self, points: [Vec2; 2]) -> Option<Weave> {
        if !(2..=MAX_WOVEN).contains(&self.of) {
            return None;
        }
        let chord = points[0].distance(points[1]);
        let straight = [Curve::Line(points[0], points[1])];
        let arc = ArcPath::open(&straight, chord.max(1e-2));
        let fits = |weave: &Weave| {
            let open = Weave::eyes(weave.of, weave.crossings) * LEAST_EYE * weave.unit <= chord;
            open && weave.holds_words(&arc)
        };
        (1..=self.crossings)
            .rev()
            .map(|crossings| Weave { crossings, ..self })
            .find(fits)
    }

    /// Whether every part of a line of words between two openings, or an
    /// opening and a node, holds a whole word of more than one letter, its
    /// eyes at their least height along `arc`.
    ///
    /// Cost: O(lines² × crossings), at most `8 × 7 × 12 / 2` openings.
    fn holds_words(&self, arc: &ArcPath) -> bool {
        let wave = Wave::new(self, arc, 0.0);
        (0..self.of)
            .filter(|&line| self.strands[line].worded())
            .all(|line| {
                let own = self.strands[line];
                let opens = wave.opens(line);
                let starts = opens.iter().map(|open| open.start);
                let ends = opens.iter().map(|open| open.end);
                let parts = std::iter::once(own.air)
                    .chain(ends)
                    .zip(starts.chain([arc.length() - own.air]));
                parts.into_iter().all(|(from, to)| {
                    let (_, way) = wave.at(line, 0.5 * (from + to));
                    to - from >= own.word.dot(way.abs())
                })
            })
    }

    /// How many eyes long a weave of `of` lines that cross `n` times is,
    /// from node to node: its [`lead`](Self::lead) at each, and a half
    /// between one crossing and the next.
    fn eyes(of: usize, n: usize) -> f32 {
        let between = if of == 2 {
            (n - 1) as f32
        } else {
            0.5 * (n * of - 1) as f32
        };
        2.0 * Weave::lead(of) + between
    }

    /// How many eyes it is from a node to the first crossing: a whole one,
    /// and of more lines than three, longer. The outermost of them swing out
    /// farther for the length of an eye, and nearer would rise to their
    /// first peak steeper than they leave their node, bending out before
    /// they bend over.
    fn lead(of: usize) -> f32 {
        1.0 + LEAD_A_LINE * of.saturating_sub(3) as f32
    }

    /// How far its lines swing out to either side where an eye is `eye` long,
    /// at the least height of an eye and at the most. O(1).
    fn highs(&self, eye: f32) -> [f32; 2] {
        // How high the wave is for an eye of so many units, and for so steep
        // a line.
        let of = |units: f32| 0.5 * units * self.unit / (0.5 * self.eye()).sin();
        let most = (WEAVE_STEEP * eye / self.eye()).min(of(EYE_HEIGHT[1]));
        [of(EYE_HEIGHT[0]).min(most), most]
    }

    /// How much higher the middle of a band that arches over a way `long` runs
    /// for them to cross along it: they swing out as little as leaves their
    /// eyes open, and furthest about where the arch stands at [`TOP_OF_HANDLES`]
    /// of its top. O(1).
    pub(crate) fn swings(&self, long: f32) -> f32 {
        self.highs(long / Weave::eyes(self.of, self.crossings))[0] / TOP_OF_HANDLES
    }

    /// How far from a node, `chord` from the other, its lines first cross.
    pub(crate) fn meets(&self, chord: f32) -> f32 {
        chord * Weave::lead(self.of) / Weave::eyes(self.of, self.crossings)
    }

    /// An eye, in radians of the wave.
    fn eye(&self) -> f32 {
        std::f32::consts::TAU / self.of as f32
    }

    /// The wave's phase where it first crosses.
    fn first(&self) -> f32 {
        match self.of {
            2 => std::f32::consts::PI,
            _ => 0.25 * self.eye(),
        }
    }

    /// Where `line` is in its wave as the weave begins: the lines lie in
    /// their order there.
    fn phase(&self, line: usize) -> f32 {
        use std::f32::consts::PI;
        if self.of == 2 {
            return if line == 0 { PI } else { 0.0 };
        }
        let off = if self.of.is_multiple_of(2) {
            0.25 * self.eye()
        } else {
            0.0
        };
        let mut phases: Vec<f32> = (0..self.of).map(|k| k as f32 * self.eye() + off).collect();
        phases.sort_by(|a, b| a.sin().total_cmp(&b.sin()));
        phases[line]
    }

    /// The phases at which `line` crosses each other, with which that is,
    /// and whether it runs on over it there: by turns along it, and by turns
    /// across the weave.
    fn crossed(&self, line: usize) -> Vec<(f32, usize, bool)> {
        use std::f32::consts::{FRAC_PI_2, PI};
        let phases: Vec<f32> = (0..self.of).map(|k| self.phase(k)).collect();
        let own = phases[line];
        let from = 0.5 * self.first();
        let mut out = Vec::new();
        for (other, phase) in phases.iter().enumerate().filter(|o| o.0 != line) {
            let first = (FRAC_PI_2 - 0.5 * (own + phase) - from).rem_euclid(PI) + from;
            for k in 0..self.crossings {
                let at = first + k as f32 * PI;
                let height = (at + own).sin();
                let below = phases.iter().filter(|p| (at + *p).sin() < height - 1e-3).count();
                let rises = (at + own).cos() > 0.0;
                out.push((at, other, rises == (below % 2 == 0)));
            }
        }
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        out
    }

    /// Where `line` swings out the farthest, midway along an eye, in eyes
    /// from the weave's first end, in order: all there are, and one past
    /// either end.
    fn peaks(&self, line: usize) -> impl Iterator<Item = f32> {
        use std::f32::consts::{FRAC_PI_2, PI};
        let first = (FRAC_PI_2 - self.phase(line) - self.first()).rem_euclid(PI) / self.eye();
        let (half, lead) = (PI / self.eye(), Weave::lead(self.of));
        (-1..=2 * self.crossings as i32 + 2).map(move |k| lead + first + k as f32 * half)
    }

    /// How far from each node, in eyes, the line comes to its wave: from
    /// where to where. That is at its first peak from there (ruling B70.4),
    /// and of a line that comes to a crossing before it has one, anywhere in
    /// the quarter eye before the crossing: sooner, it would run into the
    /// line that peaks beside it. Several such lines come to it where that
    /// quarter begins. O(lines x crossings).
    fn joins(&self) -> [Range<f32>; 2] {
        let eyes = Weave::eyes(self.of, self.crossings);
        let own = |phase: f32| Weave::lead(self.of) + (phase - self.first()) / self.eye();
        let crossed = self.crossed(self.line);
        let join = |from: &dyn Fn(f32) -> f32, crossing: Option<&(f32, usize, bool)>| {
            let crossing = crossing.map_or(0.5 * eyes, |c| from(own(c.0)));
            // Two of its crossings lie half an eye apart, and its peak
            // midway between two that lie a whole one apart.
            let peak = self
                .peaks(self.line)
                .map(from)
                .find(|at| (crossing - at - 0.5).abs() < 0.05);
            peak.map_or(crossing - 0.25..crossing - 0.05, |peak| peak..peak)
        };
        [
            join(&|at| at, crossed.first()),
            join(&|at| eyes - at, crossed.last()),
        ]
    }

    /// The way of the line about the band's `middle`, leaving and reaching
    /// it as `ends` say (as [`path_beside`]), its eyes as high as `air`, a
    /// share of the room for them, leaves; and which of its curves lie where
    /// it opens for a line that runs on over it.
    pub(crate) fn curves(
        &self,
        middle: &[Curve],
        ends: [(Vec2, f32); 2],
        air: f32,
    ) -> (Vec<Curve>, Vec<Range<usize>>) {
        let (Some(first), Some(last)) = (middle.first(), middle.last()) else {
            return (Vec::new(), Vec::new());
        };
        let points = [first.point(0.0), last.point(1.0)];
        let chord = points[0].distance(points[1]);
        let arc = ArcPath::open(middle, (chord / BESIDE_READS).max(1e-2));
        let length = arc.length();
        let wave = Wave::new(self, &arc, air);
        let (eye, opens) = (wave.eye, wave.opens(self.line));
        // It leaves each node as the fan has it.
        let before = if self.of == 2 {
            0.5
        } else {
            Weave::lead(self.of) - 0.25
        };
        let from = [0, 1].map(|k| {
            let (way, hold) = ends[k];
            let hold = if hold.is_finite() { hold } else { 0.0 };
            points[k] + way * (BESIDE_HOLD * hold).clamp(0.0, 0.6 * before * eye)
        });
        let limits = [
            opens.first().map_or(length, |o| o.start),
            opens.last().map_or(length, |o| length - o.end),
        ];
        let joins = self.joins();
        // Of four lines or more, two or more have no peak at a node. They
        // keep their order on the way from it: they come to the wave at one
        // place, by handles of one length, the first no longer than the wave
        // is high and the last too short to reach back to where the wave
        // itself has them in another order.
        let several = self.of > 3;
        let inner = |(from, out): (Vec2, Vec2), (to, into): (Vec2, Vec2), k: usize| {
            let third = from.distance(to) / 3.0;
            let (node, waved) = (third.min(wave.high), third.min(INNER_REACH * eye));
            let [first, last] = if k == 0 { [node, waved] } else { [waved, node] };
            Curve::Cubic(from, from + out * first, to - into * last, to)
        };
        let join = [0, 1].map(|k| {
            let (from, limit) = (from[k], limits[k]);
            let there = |by: f32| {
                let by = (by * eye).min(limit);
                if k == 0 {
                    by
                } else {
                    length - by
                }
            };
            let sharp = |by: &f32| {
                let (to, way) = wave.at(self.line, there(*by));
                let way = if k == 0 { way } else { -way };
                sharpest(&arch((from, ends[k].0), (to, way), EVEN), ends[k].0, way)
            };
            let Range { start, end } = joins[k];
            if start == end || several {
                return there(start);
            }
            let tries = (0..=JOIN_TRIES).map(|t| start + (end - start) * t as f32 / JOIN_TRIES as f32);
            let evenest = tries.min_by(|a, b| sharp(a).total_cmp(&sharp(b)));
            there(evenest.unwrap_or(start))
        });
        let mut knots: Vec<(f32, bool)> = opens
            .iter()
            .flat_map(|o| [(o.start, true), (o.end, true)])
            .collect();
        let step = eye / EYE_KNOTS;
        let count = ((join[1] - join[0]) / step).round().max(1.0);
        for k in 0..=count as usize {
            let s = join[0] + (join[1] - join[0]) * k as f32 / count;
            if opens
                .iter()
                .all(|o| (o.start - s).abs().min((o.end - s).abs()) > 0.4 * step)
            {
                knots.push((s, false));
            }
        }
        knots.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut curves = Vec::with_capacity(knots.len() + 3);
        if from[0] != points[0] {
            curves.push(Curve::Line(points[0], from[0]));
        }
        // A pair's first arch is a quarter of its wave as it is. One with a
        // peak rises to it as fast as it can, and the lines inside it, that
        // have none, stay clear of it.
        let outer = |a, b, k: usize| match &joins[k] {
            _ if self.of == 2 => bend(a, b),
            Range { start, end } if start == end => arch(a, b, 1.0),
            _ if several => inner(a, b, k),
            _ => arch(a, b, EVEN),
        };
        let mut edges = Vec::new();
        let mut here: Option<(Vec2, Vec2)> = None;
        for (s, edge) in knots {
            let there = wave.at(self.line, s);
            curves.push(match here {
                Some(here) => bend(here, there),
                None => outer((from[0], ends[0].0), there, 0),
            });
            here = Some(there);
            if edge {
                edges.push(curves.len());
            }
        }
        let here = here.unwrap_or((from[0], ends[0].0));
        curves.push(outer(here, (from[1], -ends[1].0), 1));
        if from[1] != points[1] {
            curves.push(Curve::Line(from[1], points[1]));
        }
        (curves, edges.chunks(2).map(|o| o[0]..o[1]).collect())
    }
}

impl Weave {
    /// Where the band's labels stand, its lines woven about `middle` with
    /// `air` as in [`Self::curves`]: each on its line midway along an eye,
    /// one after another in the order of the lines, as near the middle as
    /// leaves each clear of the others. `labels` are each one's line, how
    /// far beside it the label stands, and its size.
    ///
    /// Cost: at most about 200 tries of the at most [`MAX_WOVEN`] labels, two
    /// by two.
    pub(crate) fn label_seats(&self, middle: &[Curve], air: f32, labels: &[(usize, f32, Vec2)]) -> Vec<Vec2> {
        let arc = ArcPath::open(middle, POINT_TABLE_SPACING);
        let wave = Wave::new(self, &arc, air);
        let seats: Vec<Vec<f32>> = labels.iter().map(|l| wave.seats(l.0).collect()).collect();
        let half = 0.5 * arc.length();
        let count = labels.len();
        // Each at the seat nearest its place; the first half of them at the
        // one before where two are as near, the others at the one after.
        let stand = |apart: f32, split: bool| -> Vec<Vec2> {
            let place = |k: usize| {
                let (line, aside, _) = labels[k];
                let to = half + (k as f32 - 0.5 * (count - 1) as f32) * apart;
                let after = if split && 2 * k >= count.max(2) {
                    1e-2
                } else {
                    -1e-2
                };
                let to = to + after * wave.eye;
                let near = |s: &&f32| (**s - to).abs();
                let seat = seats[k].iter().min_by(|a, b| near(a).total_cmp(&near(b)));
                let (point, way) = wave.at(line, seat.copied().unwrap_or(half));
                point + way.perp() * aside
            };
            (0..count).map(place).collect()
        };
        let clear = |at: &Vec<Vec2>| {
            (1..count).all(|k| (0..k).all(|j| labels_clear(at[k] - at[j], [labels[j].2, labels[k].2])))
        };
        let step = 0.25 * wave.eye;
        let tries = (arc.length() / (step * count.saturating_sub(1).max(1) as f32)) as usize;
        // Where they find no room one after another, as in the two eyes of a
        // short pair, each at the same end.
        (0..=tries.min(200))
            .map(|k| stand(k as f32 * step, true))
            .find(clear)
            .unwrap_or_else(|| stand(0.0, false))
    }
}

/// A weave drawn about a middle.
struct Wave<'a> {
    weave: &'a Weave,
    arc: &'a ArcPath,
    /// How long an eye is along the middle.
    eye: f32,
    /// How far the lines swing out to either side.
    high: f32,
    phases: [f32; MAX_WOVEN],
}

impl Wave<'_> {
    /// Its eyes as high as `air`, a share of the room for them, leaves.
    fn new<'a>(weave: &'a Weave, arc: &'a ArcPath, air: f32) -> Wave<'a> {
        let eye = arc.length() / Weave::eyes(weave.of, weave.crossings);
        let [least, most] = weave.highs(eye);
        let mut phases = [0.0; MAX_WOVEN];
        (0..weave.of).for_each(|line| phases[line] = weave.phase(line));
        Wave {
            weave,
            arc,
            eye,
            high: least + (most - least) * air,
            phases,
        }
    }

    /// The point of `line` beside the middle's `s`. O(log its samples).
    fn point(&self, line: usize, s: f32) -> Vec2 {
        let weave = self.weave;
        let phase = weave.first() + (s / self.eye - Weave::lead(weave.of)) * weave.eye();
        let (point, way) = self.arc.at(s);
        point + way.perp() * (self.high * (phase + self.phases[line]).sin())
    }

    /// The same, and which way it runs on there.
    fn at(&self, line: usize, s: f32) -> (Vec2, Vec2) {
        let nudge = 1e-3 * self.arc.length();
        let way = self.point(line, s + nudge) - self.point(line, s - nudge);
        (self.point(line, s), way.normalize_or(self.arc.at(s).1))
    }

    /// Where along the middle `line` opens for the lines that run on over
    /// it: to either side of the crossing until its glyphs are clear of a
    /// straight as wide as the other's. O(its crossings).
    fn opens(&self, line: usize) -> Vec<Range<f32>> {
        let (weave, eye) = (self.weave, self.eye);
        let own = weave.strands[line];
        let mut opens: Vec<Range<f32>> = Vec::new();
        for (phase, other, _) in weave.crossed(line).into_iter().filter(|c| !c.2) {
            let middle = eye * (Weave::lead(weave.of) + (phase - weave.first()) / weave.eye());
            let (cross, way) = self.at(other, middle);
            let across = way.perp();
            let air = if own.worded() {
                OPENING_AIR * own.ink.y
            } else {
                0.0
            };
            let clear = across.abs().dot(0.5 * (own.ink + weave.strands[other].ink) + air);
            let edge = |sign: f32| {
                let there = |by: &f32| {
                    let point = self.point(line, middle + sign * by);
                    (point - cross).dot(across).abs() >= clear
                };
                let mut far = (1..=30).map(|k| 0.02 * k as f32 * eye);
                let by = far.find(there).unwrap_or(0.6 * eye);
                let (_, way) = self.at(line, middle + sign * by);
                let reach = 0.5 * own.ink.dot(way.abs()) + own.gap;
                middle + sign * (by - reach).max(0.02 * eye)
            };
            let open = edge(-1.0)..edge(1.0);
            match opens.last_mut() {
                Some(last) if last.end >= open.start => last.end = open.end,
                _ => opens.push(open),
            }
        }
        opens
    }

    /// Where along the middle `line` swings out the farthest, midway along
    /// an eye, from the first time to the last.
    fn seats(&self, line: usize) -> impl Iterator<Item = f32> + '_ {
        let eyes = Weave::eyes(self.weave.of, self.weave.crossings);
        // Its first and its last half eye it is still coming from its node.
        self.weave
            .peaks(line)
            .filter(move |at| (0.49..=eyes - 0.49).contains(at))
            .map(|at| at * self.eye)
    }
}

/// How many places a line of a weave looks at to come to its wave by the
/// evenest arch.
const JOIN_TRIES: usize = 8;

/// The share of the way to where two ways meet that an [`arch`]'s handles
/// are for it to bend the most evenly: a longer one runs flat at its end.
const EVEN: f32 = 2.0 / 3.0;

/// How long the handle is, in eyes, by which one of several lines that have
/// no peak at a node comes to its wave.
const INNER_REACH: f32 = 0.3;

/// How much longer the way from a node to a weave's first crossing is for
/// each of its lines past three, in eyes.
const LEAD_A_LINE: f32 = 0.17;

/// How much air a line of words keeps to a line it opens for, in heights of
/// its letters.
const OPENING_AIR: f32 = 0.35;

/// `curves` run from the last to the first, and `openings`, which of them.
/// O(both).
pub(crate) fn run_back(curves: &[Curve], openings: &[Range<usize>]) -> (Vec<Curve>, Vec<Range<usize>>) {
    let count = curves.len();
    let back = |curve: &Curve| match *curve {
        Curve::Line(a, b) => Curve::Line(b, a),
        Curve::Quadratic(a, b, c) => Curve::Quadratic(c, b, a),
        Curve::Cubic(a, b, c, d) => Curve::Cubic(d, c, b, a),
    };
    (
        curves.iter().rev().map(back).collect(),
        openings
            .iter()
            .rev()
            .map(|o| count - o.end..count - o.start)
            .collect(),
    )
}

/// How much of its hold a line of a band keeps before it eases over, bent
/// slowly at first; and how much of what a lane of a road goes further round
/// a bend its outer lines wait. Chosen by the letters of two to four lines
/// of words, and of words beside marks, between nodes all round: of a longer
/// hold they meet where the lines ease over, of a shorter one at the node.
const BESIDE_HOLD: f32 = 0.75;

/// How many points of its middle [`path_beside`] reads the way of one of
/// its lines from, about, and how many curves it draws it as.
const BESIDE_READS: f32 = 64.0;
const BESIDE_PIECES: usize = 8;

/// The curve from one point to another, leaving the one and reaching the
/// other in the ways given, as near an arc as a cubic is: its handles are as
/// long as those of the arc that turns as far. O(1).
fn bend((from, out): (Vec2, Vec2), (to, into): (Vec2, Vec2)) -> Curve {
    // One that runs nowhere turns by nothing.
    let turn = Some(out.angle_to(into)).filter(|turn| turn.is_finite());
    let half = 0.25 * turn.unwrap_or(0.0);
    let handle = from.distance(to) / (3.0 * half.cos().powi(2));
    Curve::Cubic(from, from + out * handle, to - into * handle, to)
}

/// The curve of [`bend`], its handles no longer than the `share` given of
/// the way to where the two ways meet: past that point it would bend back
/// before it came to its end. O(1).
fn arch((from, out): (Vec2, Vec2), (to, into): (Vec2, Vec2), share: f32) -> Curve {
    let turn = out.perp_dot(into);
    let meet = [(to - from).perp_dot(into), out.perp_dot(to - from)].map(|far| far / turn);
    match bend((from, out), (to, into)) {
        Curve::Cubic(_, a, b, _) if meet.iter().all(|far| *far > 0.0) => {
            let [first, last] = meet.map(|far| far * share);
            let (first, last) = (from.distance(a).min(first), to.distance(b).min(last));
            Curve::Cubic(from, from + out * first, to - into * last, to)
        }
        curve => curve,
    }
}

/// The most `curve` bends anywhere, one over the radius it has there, read
/// at 16 steps along it; and where it meets what lies before and after it,
/// which run `out` to it and `into` what follows: with a handle of no length
/// it is as good as straight, and turns a corner there. O(1).
fn sharpest(curve: &Curve, out: Vec2, into: Vec2) -> f32 {
    let points: [Vec2; 17] = std::array::from_fn(|k| curve.point(k as f32 / 16.0));
    let [first, last] = [points[1] - points[0], points[16] - points[15]].map(Vec2::length);
    let legs = points.windows(2).map(|w| w[1] - w[0]);
    let legs = std::iter::once(out * first).chain(legs).chain([into * last]);
    let legs: Vec<Vec2> = legs.collect();
    let bend = |w: &[Vec2]| w[0].angle_to(w[1]).abs() / (0.5 * (w[0].length() + w[1].length())).max(1e-3);
    legs.windows(2).map(bend).fold(0.0, f32::max)
}

/// `curves` less how far a path is held out at its start and at its end
/// beside a line of words, `held`, nothing where that is not positive: what
/// its words, or its marks, are laid along. A path held out runs straight
/// past its hold ([`path_through`]), so its first or its last segment holds
/// the whole cut, or ends with it. O(its curves); one allocation.
pub(crate) fn cut_back(curves: &[Curve], held: [f32; 2]) -> Vec<Curve> {
    let mut out = curves.to_vec();
    let cut = |from: Vec2, to: Vec2, by: f32| {
        let along = by / from.distance(to);
        if along > 0.0 {
            from.lerp(to, along.min(1.0))
        } else {
            from
        }
    };
    if let Some(Curve::Line(a, b)) = out.first_mut() {
        *a = cut(*a, *b, held[0]);
    }
    if let Some(Curve::Line(a, b)) = out.last_mut() {
        *b = cut(*b, *a, held[1]);
    }
    out
}

/// The point a path from `p0` to `p1` passes through for control point
/// `k - 1` of `via` (D34), `k` in `1..=via.len()`: the point `k / (n + 1)`
/// of the way along the straight line from end to end, moved by it; one
/// that is not finite moves it nothing. O(1).
fn through(p0: Vec2, p1: Vec2, via: &[Vec2], k: usize) -> Vec2 {
    p0 + (p1 - p0) * (k as f32 / (via.len() + 1) as f32) + usable_point(via[k - 1])
}

/// Every point a path from `start` to `end` through `via` passes through,
/// in order ([`path_through`]): its two ends, and between them the point
/// of each control point. O(`via`); one allocation.
pub(crate) fn knots(start: Vec2, end: Vec2, via: &[Vec2]) -> Vec<Vec2> {
    let (p0, p1) = (usable_point(start), usable_point(end));
    let mut out = Vec::with_capacity(via.len() + 2);
    out.push(p0);
    out.extend((1..=via.len()).map(|k| through(p0, p1, via, k)));
    out.push(p1);
    out
}

/// How many rounds [`untangle`] takes, at most: each halves the handles
/// of the paths that come too near another, down to the least it leaves
/// each ([`Lane::least`]).
pub(crate) const UNTANGLE_ROUNDS: usize = 14;

/// How much nearer than its width [`untangle`] keeps another path's
/// curve: a quarter more, as two curves' glyphs are boxes upright on
/// them, whose corners reach further across a slope than a glyph's own
/// size.
pub(crate) const CLEARANCE: f32 = 1.25;

/// The least share of their handles [`untangle`] leaves a path, but for one
/// between two facing sides ([`LEAST_FACING`]): all but straight from lead to
/// lead.
const LEAST_HANDLES: f32 = 1.0 / 4096.0;

/// And a path between two facing sides: there the turns of its leads and the
/// room each leaves its siblings already part it from them ([`shorts`]), and
/// less would only draw knees (#450).
const LEAST_FACING: f32 = 0.125;

/// And a path between two sides a quarter turn apart (#453): it comes round in
/// one arc, which less would draw as a knee at each lead, and it bends past
/// its siblings where its other end lies further ahead than aside. So it keeps
/// the most up to the first of [`LATE`] from its normal to that end, and from
/// the second on no more than any other.
const LEAST_ROUND: f32 = 0.75;
const LATE: (f32, f32) = (
    45.0 * std::f32::consts::PI / 180.0,
    52.0 * std::f32::consts::PI / 180.0,
);

/// One path of a junction, as [`untangle`] reads it.
#[derive(Clone, Debug)]
pub(crate) struct Lane {
    /// The junction's point, the way the path leaves it, turned by its
    /// fan, and how far it runs straight before it bends: its first two
    /// glyphs' reach and its fan's hold.
    pub(crate) start: (Vec2, Vec2, f32),
    /// Where its first glyph is held out to: inside it, the fan keeps the
    /// paths apart.
    pub(crate) hold: f32,
    /// Its far end: the point, the way it leaves backward, its lead.
    pub(crate) end: (Vec2, Vec2, f32),
    /// Its through points.
    pub(crate) via: Vec<Vec2>,
    /// How the side it ends at stands to the one it leaves.
    pub(crate) sides: Sides,
    /// How near another path's curve may come to its own: its own gap and
    /// a glyph; for a line of words, the room the whole line takes, which
    /// [`Attach::clear`](super::state::Attach::clear) tells, less
    /// [`CLEARANCE`].
    pub(crate) width: f32,
    /// Whether it is one straight segment from end to end, which its
    /// handles do not bend.
    pub(crate) straight: bool,
    /// Its place in a band, whose lines keep the air between them that
    /// their places give them.
    pub(crate) band: Option<Beside>,
    /// Whether it arches ([`Arch`]). Arches stand apart by how far each goes
    /// out ([`Arch::over`]), which halving the handles of one would undo.
    pub(crate) nest: bool,
    /// The least share of its handles that it keeps whatever it meets: what
    /// holds it clear of a node that it arches past.
    pub(crate) keeps: f32,
}

/// A path's place in a band of a junction (#438).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Beside {
    /// Which of the junction's bands.
    pub(crate) id: usize,
    /// How far beside the band's middle it runs, to the right of the way it
    /// leaves the junction, where the band is as narrow as it comes.
    pub(crate) aside: f32,
    /// How the middle leaves the junction: its way, and how far it runs
    /// straight there and at its other end.
    pub(crate) way: Vec2,
    pub(crate) lead: f32,
    /// How far the band arches as one ([`path_beside`]).
    pub(crate) arches: f32,
    /// How far from the middle it starts.
    pub(crate) off: Vec2,
}

impl Lane {
    /// The least share of its handles [`untangle`] leaves it.
    fn least(&self) -> f32 {
        match self.sides {
            Sides::Facing(..) if self.via.is_empty() => LEAST_FACING.max(self.keeps),
            Sides::Round(normal, _) if self.via.is_empty() => {
                let to = turn_to(normal, self.end.0 - self.start.0).abs();
                (LEAST_ROUND * (1.0 - smoothstep(LATE, to))).max(LEAST_HANDLES)
            }
            _ => LEAST_HANDLES,
        }
    }

    /// Whether no halving of the handles moves it: a straight one has none,
    /// and a band's eases by its room ([`band_room`]). O(1).
    fn fixed(&self) -> bool {
        self.straight || self.band.is_some()
    }

    /// Its curves, with `handles` of its handles left. O(its control
    /// points).
    fn curves(&self, handles: f32) -> Vec<Curve> {
        if self.straight {
            return vec![Curve::Line(self.start.0, self.end.0)];
        }
        let Some(band) = self.band else {
            return path_through(self.start, self.end, &self.via, handles, self.sides);
        };
        let (start, end) = (self.start, self.end);
        let middle = path_through(
            (start.0 - band.off, band.way, band.lead),
            (end.0, end.1, band.lead),
            &[],
            handles,
            self.sides,
        );
        path_beside(
            &middle,
            band.aside,
            [(band.off, start.1, self.hold), (Vec2::ZERO, end.1, 0.0)].map(|(off, way, hold)| Departs {
                off,
                way,
                hold,
            }),
            band.arches,
        )
    }

    /// Which way it bends once its lead ends, from the direction it leaves
    /// in to its far end: positive as [`turn_to`] turns.
    fn bend(&self) -> f32 {
        let (from, way, lead) = self.start;
        turn_to(way, self.end.0 - (from + way * lead))
    }

    /// Whether it bends after `other`, which leaves `before` it in the
    /// fan's order or after it: both to the side `other` is on. A straight
    /// one bends for nothing, and nothing waits for it.
    fn follows(&self, other: &Lane, before: bool) -> bool {
        if other.straight {
            return false;
        }
        self.bends_to(before) && other.bends_to(before)
    }

    /// Whether it bends to the side of those that leave `before` it in the
    /// fan's order, or to that of those after it.
    fn bends_to(&self, before: bool) -> bool {
        if before {
            self.bend() < 0.0
        } else {
            self.bend() > 0.0
        }
    }
}

/// The share of its handles each path of a junction keeps, so that no two
/// come nearer each other than their widths along their whole length
/// (#296, rule 4: "no glyph overlaps", as ruled on #326): `lanes` in fan
/// order, their curves sampled every quarter width past their holds. The
/// paths that come too near another turn toward their far ends sooner,
/// their handles halved, a round at a time, at most [`UNTANGLE_ROUNDS`];
/// a path that keeps clear keeps its handles. Of the rounds, the one with
/// the fewest paths too near, and of those the fullest handles, is kept:
/// two paths whose far ends lie on one line from the junction meet
/// however straight they run, and keep the curves they had.
///
/// Where one of them is a line of `words`, whose room is a whole line's
/// and not a glyph's, two that come too near and bend to the same side do
/// not turn sooner both: the one on that side does, and the one behind it
/// keeps its handles while it is that one it comes too near, swings out and
/// follows behind it. Halving both would have the second cut the corner the
/// first has just cleared (#431).
///
/// The rounds stop early when it is certain that no later round can keep
/// fewer paths too near: when the paths too near another in every round
/// to come, as read from the samples no halving moves, are as many as the
/// fewest so far (`always_near`) — two paths that arrive at one point
/// along one lead, say. What is kept is what all the rounds would keep.
/// Paths that meet only along the curves a halving moves give no such
/// certainty, and may take every round: all of them while they stay too
/// near, fewer when a halving parts them.
///
/// The lines of one band ([`Beside`]) are not too near each other, whatever
/// is between them, which their places in it say (#438). They are read as
/// near each other as the band comes, so that no path turns sooner for the
/// air between them, and keep their handles: a band gives way after this,
/// as one and by small steps ([`band_room`]).
///
/// Nor are two that arch too near each other ([`Lane::nest`]): what parts them
/// is how far each goes out over the one below (V1-B74.12 on #453), and halving
/// the handles of one would lay it flat for the other. Nor does one of them turn
/// sooner for what it goes over, which it would only come back to sooner, nor for
/// a line beside it that can do so itself: a halving lowers all of an arch at
/// once, where it moves no more of the other than it does of any two. It gives
/// way to what keeps its handles alone, a straight line or a band.
///
/// Cost: at most [`UNTANGLE_ROUNDS`] rounds, each measuring a lane only
/// until one too near it is found, as whether any is is all a round asks
/// ([`NearGrid::near_lanes`]); and once, the samples that no halving moves
/// (`always_near`). The first round samples every lane's curves, each to at
/// most the sampling's cap ([`Samples::along`]), and each after it those of
/// the lanes it halved alone; but where a junction's samples are more than
/// [`HELD_SAMPLES`], none is kept, and each round takes those it reads again
/// ([`Nearby`]). So a junction whose paths all run over one another costs
/// what its paths' samples do, not its pairs of paths (#420), and holds
/// those of one part of the plane at a time, two at most, however long its
/// paths are (#424).
pub(crate) fn untangle(lanes: &[Lane], words: bool) -> Vec<f32> {
    untangle_holding(lanes, words, HELD_SAMPLES)
}

/// [`untangle`], holding the samples of its lanes all at once only where
/// they are at most `held` ([`Nearby`]).
pub(crate) fn untangle_holding(lanes: &[Lane], words: bool, held: usize) -> Vec<f32> {
    let mut handles = vec![1.0_f32; lanes.len()];
    if lanes.len() < 2 {
        return handles;
    }
    // Once the fuzz harness's ceiling has cut a check short, what is laid
    // out is discarded: no samples are taken for it.
    #[cfg(any(test, fuzzing))]
    if UNTANGLE_CUT.with(std::cell::Cell::get) {
        return handles;
    }
    let widths: Vec<f32> = lanes.iter().map(|lane| lane.width).collect();
    let lay = |lane: &Lane, h: f32| {
        let skip = CLEARANCE * lane.hold.max(lane.width);
        Samples::along(&lane.curves(h), 0.25 * lane.width, skip)
    };
    // A round measures again only the lanes whose curves the last one
    // changed, against every lane's points: two lanes neither of which
    // changed are as near, or as clear, as they were.
    let mut nearby = Nearby::new(
        &widths,
        lanes
            .iter()
            .map(|lane| lane.band.map(|b| b.id).or(lane.nest.then_some(usize::MAX)))
            .collect(),
        lanes.iter().map(|lane| lay(lane, 1.0)).collect(),
        held,
    );
    let mut fresh = vec![true; lanes.len()];
    let mut near = vec![None; lanes.len()];
    let mut best = (usize::MAX, handles.clone());
    let mut always: Option<usize> = None;
    for round in 0..UNTANGLE_ROUNDS {
        if round > 0 {
            for (k, lane) in lanes.iter().enumerate().filter(|&(k, _)| fresh[k]) {
                nearby.put(k, lay(lane, handles[k]));
            }
        }
        #[cfg(test)]
        UNTANGLE_GRIDS.with(|count| count.set(count.get() + 1));
        near = nearby.lanes(&fresh, &near);
        let count = near.iter().flatten().count();
        if count < best.0 {
            best = (count, handles.clone());
        }
        if count == 0 || *always.get_or_insert_with(|| always_near(lanes, &nearby)) >= best.0 {
            break;
        }
        for (k, h) in handles.iter_mut().enumerate() {
            // A straight lane's segment follows no handles, and a band's
            // lines ease by its room.
            let follows = words && near[k].is_some_and(|j| lanes[k].follows(&lanes[j], j < k));
            // An arch comes back to what it goes over the sooner it turns, and
            // what is beside it turns sooner for it where that has handles.
            let over =
                lanes[k].nest && near[k].is_some_and(|j| lanes[k].bends_to(j < k) || !lanes[j].fixed());
            let halved = if near[k].is_some() && !lanes[k].fixed() && !follows && !over {
                (*h * 0.5).max(lanes[k].least())
            } else {
                *h
            };
            fresh[k] = halved != *h;
            *h = halved;
        }
    }
    best.1
}

/// A path that passes a node's bands, or runs in one, as [`band_room`]
/// reads it.
pub(crate) struct Passing {
    /// Its width, as a [`Lane`]'s.
    pub(crate) width: f32,
    /// How far its fan holds it out.
    pub(crate) hold: f32,
    /// Which band it is of.
    pub(crate) band: Option<usize>,
    /// Whether it ends at the node, and does not start there.
    pub(crate) arrives: bool,
}

/// How much a band gives of the air between its lines at a time.
const AIR_STEP: f32 = 0.25;

/// How much of its middle's handles a band gives at a time.
const HANDLES_STEP: f32 = 0.125;

/// The least share a band's middle keeps of its handles.
const LEAST_BAND_HANDLES: f32 = 0.25;

/// What the paths beside a band leave it (#438), as shares of what it takes
/// where it has a node to itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Room {
    /// Of the air between its lines that it can give.
    pub(crate) air: f32,
    /// Of its middle's handles: the fewer, the straighter it runs between
    /// its leads.
    pub(crate) handles: f32,
}

impl Room {
    /// Nothing beside it is near.
    pub(crate) const ALL: Room = Room {
        air: 1.0,
        handles: 1.0,
    };

    /// A step less: of its air, and once that is gone of its handles.
    /// `None` where it has no more to give.
    fn less(self) -> Option<Room> {
        let Room { air, handles } = self;
        if air > 0.0 {
            let air = (air - AIR_STEP).max(0.0);
            return Some(Room { air, handles });
        }
        let straighter = (handles - HANDLES_STEP).max(LEAST_BAND_HANDLES);
        (straighter < handles).then_some(Room {
            air,
            handles: straighter,
        })
    }

    /// `share` of the way from this to all of it. O(1).
    pub(crate) fn opened(self, share: f32) -> Room {
        let open = |of: f32| of + share * (1.0 - of);
        Room {
            air: open(self.air),
            handles: open(self.handles),
        }
    }

    /// The smaller of two of each: a band has a node at either end.
    pub(crate) fn least(self, other: Room) -> Room {
        Room {
            air: self.air.min(other.air),
            handles: self.handles.min(other.handles),
        }
    }
}

/// The room of each of `bands` bands, so that none of its lines comes
/// nearer a path beside it than [`untangle`] has two paths come (#438): all
/// of it where they clear it so. Where not, a band gives first of its air,
/// a step at a time, and once that is gone it runs straighter, down to the
/// least of its handles, for as long as that takes it farther off what it is
/// near ([`gap`]); it may still come near. So as a path beside it moves, it
/// eases by a step or two at a time, and by more only where that path leaves
/// by another side (#443). `paths` are those
/// that leave one node, from any of its sides, and `curves` those that one
/// of them runs along where its band has the room given; their first and
/// last steps, where they meet at their nodes, are not read.
///
/// Cost: nothing where one band is all there is; else every path sampled
/// once, and gridded, and the lines of a band that gives way once more
/// for each step it gives, at most ten, and the one it does not take,
/// against what lies round them ([`Nearby`]).
pub(crate) fn band_room(
    paths: &[Passing],
    bands: usize,
    curves: impl Fn(usize, Room) -> Vec<Curve>,
) -> Vec<Room> {
    let mut room = vec![Room::ALL; bands];
    // Once the fuzz harness's ceiling has cut a check short, what is laid
    // out is discarded: no samples are taken for it.
    #[cfg(any(test, fuzzing))]
    if UNTANGLE_CUT.with(std::cell::Cell::get) {
        return room;
    }
    // One band alone has no path beside it.
    if bands == 1 && paths.iter().all(|path| path.band.is_some()) {
        return room;
    }
    let lay = |k: usize, room: Room| {
        let path = &paths[k];
        let (curves, skip) = (curves(k, room), CLEARANCE * path.hold.max(path.width));
        let mut taken = Samples::along(&curves, 0.25 * path.width, skip);
        let end = curves.last().map_or(Vec2::ZERO, |c| c.point(1.0));
        while taken.len() > 0 && taken.at(taken.len() - 1).distance(end) < skip {
            taken.to -= 1;
        }
        taken.back = path.arrives;
        taken
    };
    let widths: Vec<f32> = paths.iter().map(|path| path.width).collect();
    let mut nearby = Nearby::new(
        &widths,
        paths.iter().map(|path| path.band).collect(),
        (0..paths.len()).map(|k| lay(k, Room::ALL)).collect(),
        HELD_SAMPLES,
    );
    let mut fresh: Vec<bool> = paths.iter().map(|path| path.band.is_some()).collect();
    let mut near = vec![None; paths.len()];
    loop {
        near = nearby.lanes(&fresh, &near);
        let mut pairs = Vec::new();
        for (k, j) in near.iter().enumerate().filter_map(|(k, j)| Some((k, (*j)?))) {
            for (k, j) in [(k, j), (j, k)] {
                pairs.extend(paths[k].band.map(|b| (b, k, j)));
            }
        }
        let mut next: Vec<Option<Room>> = vec![None; bands];
        for &(b, ..) in &pairs {
            next[b] = room[b].less();
        }
        let mut laid: Vec<Option<Samples>> = (paths.iter().enumerate())
            .map(|(k, path)| Some(lay(k, next[path.band?]?)))
            .collect();
        // Straighter only where that takes it farther off what it is near.
        let mut gaps = vec![[f32::INFINITY; 2]; bands];
        for &(b, k, j) in &pairs {
            if let Some(laid) = &laid[k] {
                let [now, then] = &mut gaps[b];
                *now = now.min(gap(&nearby.samples[k], &nearby.samples[j]));
                *then = then.min(gap(laid, &nearby.samples[j]));
            }
        }
        for ((next, room), [now, then]) in next.iter_mut().zip(&room).zip(gaps) {
            next.take_if(|_| room.air <= 0.0 && then <= now);
        }
        if next.iter().all(Option::is_none) {
            break;
        }
        for (k, path) in paths.iter().enumerate() {
            fresh[k] = path.band.is_some_and(|b| next[b].is_some());
            if let (true, Some(laid)) = (fresh[k], laid[k].take()) {
                nearby.put(k, laid);
            }
        }
        for (room, next) in room.iter_mut().zip(next) {
            *room = next.unwrap_or(*room);
        }
    }
    room
}

/// How far `path` keeps from `other` on the side their far ends have them
/// on, where it keeps least: less than nothing where it lies across it. Both
/// run out from one node, and are read abreast along the way from `path`'s
/// first point to its last, but where they turn back on it; infinite where
/// they are never abreast. O(their points).
fn gap(path: &Samples, other: &Samples) -> f32 {
    if path.len() < 2 || other.len() < 2 {
        return f32::INFINITY;
    }
    let (first, last, far) = (path.at(0), path.at(path.len() - 1), other.at(other.len() - 1));
    let Some(way) = (last - first).try_normalize() else {
        return f32::INFINITY;
    };
    let side = way.perp_dot(far - first).signum();
    let (mut at, mut gone, mut least) = (0, f32::NEG_INFINITY, f32::INFINITY);
    let mut abreast = other.at(0);
    for point in path.points(0..path.len()) {
        let along = way.dot(point);
        if along <= gone {
            continue;
        }
        gone = along;
        while way.dot(abreast) < along {
            at += 1;
            if at == other.len() {
                return least;
            }
            abreast = other.at(at);
        }
        if at > 0 {
            least = least.min(side * way.perp_dot(abreast - point));
        }
    }
    least
}

/// How many of `lanes` come too near another in every round of
/// [`untangle`], whatever their handles: those with samples that no
/// halving moves nearer another's such samples than [`CLEARANCE`] times
/// the wider of their widths — every one of a lane no halving moves, as
/// the `first` round has it, and a curved lane's `fixed_samples`. A round
/// can keep fewer paths too near than this no more than any other. O(the
/// curved lanes' leads' samples, and the samples measured as a round
/// measures them).
fn always_near(lanes: &[Lane], first: &Nearby) -> usize {
    let fixed = (lanes.iter().zip(&first.samples))
        .map(|(lane, taken)| {
            if lane.fixed() {
                taken.clone()
            } else {
                fixed_samples(lane)
            }
        })
        .collect();
    let mut nearby = Nearby::new(first.grid.widths, first.grid.bands.clone(), fixed, first.held);
    let near = nearby.lanes(&vec![true; lanes.len()], &vec![None; lanes.len()]);
    near.iter().flatten().count()
}

/// The samples of curved lane `lane` that [`untangle`] takes in every
/// round, whatever its handles, each exactly as a round takes it: those
/// along its two leads, which run straight whatever its handles
/// (`path_through`) — the first lead's from where a round's are taken on,
/// and the last lead's when the curves before it reach so far that a
/// round takes them all.
///
/// The curves before the last lead start and end where they do whatever the
/// handles; only their control points move. A round's distance along a
/// curve it walks, summed from its samples, is at least the curve's chord
/// less how far its last sample falls short of its end: at most its
/// greatest speed over its samples, three times its control polygon over
/// their count, so three of its steps, or of its polygon over the
/// sampling's cap, whichever is more. A handle reaches no further than at
/// its full share, so the polygon at full handles, twice over and the
/// chord, bounds it at any share.
///
/// A round walks a curve only where its reach is finite ([`Samples::along`]): of
/// one with a leg whose distance is not, it takes no sample and adds no
/// distance, and the chord says nothing of it. So the last lead is read
/// only of a lane no curve of which a round can pass over, at any share:
/// each curve's polygon at full handles is at most three units in the last
/// place under `f32::MAX.sqrt()`. Every leg at every share is at most that
/// polygon, in exact arithmetic. As reckoned, the polygon may read two and
/// a half units short (five roundings: a distance's three and two
/// additions); a leg's squares may round up by three quarters of a unit of
/// its length (three roundings of a square); and `f32::MAX.sqrt()` is
/// itself a quarter of a unit under the root. So far under, every leg's
/// squares are finite, its distance is at most `2⁶⁴`, and the three sum
/// to a finite reach; a float nearer, the argument does not show it. A
/// polygon that is not a number is not at most the bound, and its lane's
/// last lead is not read.
///
/// Of a curve a round walks, the bound above holds in exact arithmetic. A
/// margin is kept back from the chords' sum for the roundings between it
/// and what runs: `2·k + 7` units in its last place (`f32::EPSILON`), `k`
/// the curves. What it covers, in those units:
///
/// - **A curve's last sample's parameter**, `(n − 1) / n` as an `f32`: up
///   to `2⁻²⁵` short of it, which sets the sample back by up to three of
///   the curve's reach, its control polygon's length, times that. Where
///   the chord is half the reach or more, that is under `6·2⁻²⁵` of the
///   chord: 1.5. Where it is less, the legs before the polygon's last are
///   a quarter of the reach or more, which holds the sample a ninth of the
///   three steps nearer the end — from three samples on, below which the
///   parameter is exact: fifty times this at the cap's count, and more
///   below it.
/// - **A round's own sums**, in `f64` ([`Samples::along`]): its offsets and
///   chords, under `2⁻⁵` where the chord is half the reach or more and
///   far within what the three steps leave over where it is less; and
///   their running sum, over at most the cap's samples a curve, `k·2⁻¹⁴`.
/// - **This condition's own arithmetic**, in `f32`, a rounding half a
///   unit: `k + 5`, of `2·k + 10` roundings. The chords' sum rounds once
///   a curve after its first, whose addition to nothing is exact, and so
///   does the three steps' (`2·k − 2`). A curve's three steps are a
///   product, off by half a unit of itself, so all of them by half a unit
///   of their sum (one). A chord is a distance (three). A round counts
///   its samples from a reach found as the polygon is (six: a distance's
///   three, two additions and a division). The margin's product and the
///   difference are one each.
///
/// Under `k·(1 + 2⁻¹⁴) + 6.6` in all: `2·k + 7` is each of the two
/// rounded up to a whole number, and holds for any number of curves. No
/// term is kept for the coordinates' own rounding, as one was while a
/// round summed its distance between its points (until #356): measured in
/// each curve's own frame, the distance reads no point's coordinates.
///
/// What the tests hold of this, and what they do not:
/// - Lanes near the length where the condition decides need more than the
///   chord alone
///   (`test_projection_a_lanes_fixed_samples_are_in_every_round`).
/// - A lane of one cubic whose first three control points meet, which
///   moves fastest into its end, needs the three steps and the margin both
///   (`test_projection_fixed_samples_keeps_its_rounding_margin_back`).
/// - A lane of many curves, each chord rounding the `f32` sum up as it
///   joins it, needs the margin's part that grows with the curves
///   (`test_projection_fixed_samples_keeps_a_margin_for_each_curve`). That
///   holds that the part is needed. Its coefficient, and the constant's
///   size, are upper bounds by the argument above, which no test reaches.
/// - A lane with a leg too long for a finite distance has no last lead
///   read, and a junction of two such answers as all its rounds do
///   (`test_projection_fixed_samples_reads_no_last_lead_past_a_skipped_curve`,
///   `test_projection_untangle_answers_as_its_rounds_beside_a_skipped_curve`).
/// - The bound on the polygon is held from both sides: a lane whose
///   polygon is the bound, which every round walks, has its last lead
///   read, and one whose polygon reads `2⁶⁴`, seven floats on, which the
///   rounds at full and at half handles pass over, has not
///   (`test_projection_fixed_samples_holds_its_bound_on_a_curves_polygon`).
///   The six floats between rest on the argument above.
/// - That a polygon that is not a number is refused by the comparison
///   itself, no test can show. Such a polygon has a control point that is
///   not finite; the curve's ends as [`Curve::point`] reckons them, each
///   control point times its weight, are then not numbers, nor is the
///   chord, and the condition fails on the chord however the polygon is
///   compared.
///
/// Each errs toward the last lead not being read: a lane that loses its
/// last lead's samples so is only measured for more rounds, while one that
/// keeps a sample some round does not take would change what is drawn.
/// O(the leads' samples, and the curves).
pub(crate) fn fixed_samples(lane: &Lane) -> Samples {
    let (step, skip) = (0.25 * lane.width, CLEARANCE * lane.hold.max(lane.width));
    let curves = path_through(lane.start, lane.end, &lane.via, 1.0, lane.sides);
    let mut fixed = match curves.first() {
        Some(first @ Curve::Line(..)) => Samples::along(&[*first], step, skip),
        _ => Samples::default(),
    };
    let Some((last @ Curve::Line(..), before)) = curves.split_last() else {
        return fixed;
    };
    let step = step.max(1e-2);
    // The longest polygon no leg of which, at any share, a round can find
    // too long for a finite distance.
    let walked = (1.0 - 3.0 * f32::EPSILON) * f32::MAX.sqrt();
    // Per curve before the last lead: its chord, and how far a round's
    // sum along it can fall short of that.
    let (mut chord, mut short) = (0.0_f32, 0.0_f32);
    for curve in before {
        let (a, d) = (curve.point(0.0), curve.point(1.0));
        let polygon = match *curve {
            Curve::Cubic(_, b, c, _) => 2.0 * (a.distance(b) + c.distance(d)) + a.distance(d),
            _ => a.distance(d),
        };
        // At most: a polygon that is not a number is not walked either.
        let walked_at_every_share = polygon <= walked;
        if !walked_at_every_share {
            return fixed;
        }
        chord += a.distance(d);
        short += 3.0 * step.max(polygon / SAMPLE_CAP as f32);
    }
    let rounding = (2.0 * before.len() as f32 + 7.0) * f32::EPSILON;
    if !before.is_empty() && (1.0 - rounding) * chord - short >= skip {
        fixed.join(Samples::along(&[*last], step, 0.0));
    }
    fixed
}

/// The most points [`Samples::along`] takes along one curve.
const SAMPLE_CAP: usize = 1 << 16;

/// The points a lane is measured by, told and not held: the curves they lie
/// on, how many lie on each, and which of them are read. A point is reckoned
/// where it is read, to the bit the same each time, so that a lane costs its
/// curves to keep however long it is (#424).
#[derive(Clone, Debug, Default)]
pub(crate) struct Samples {
    /// Each curve, how many samples come before it and how many it has.
    curves: Vec<(Curve, usize, usize)>,
    /// The samples read, of all along the curves: from this one on, and
    /// before that one.
    from: usize,
    to: usize,
    /// Whether they are read from the last to the first.
    back: bool,
}

impl Samples {
    /// The points along `curves` at most `step` apart, from `skip` along on. A
    /// curve whose reach is not finite — a leg of its control polygon past
    /// the square root of the largest `f32`, or a control point that is not
    /// finite — gives no points and adds no distance.
    ///
    /// How far along a point lies is measured in its curve's own frame
    /// ([`Local`]): the chords between its samples' offsets from the curve's
    /// start, in `f64`, summed in `f64` (#356). Summed between the points
    /// themselves, in coordinates as large as where the curve is, it counted
    /// their rounding as distance: far from the origin `skip` was reached
    /// early, and the samples kept moved with where the junction lies, not
    /// with its shape. The points are each curve's own, as before, so a
    /// sample is the same point, to the bit, in every call that takes it
    /// ([`fixed_samples`]).
    ///
    /// The bound: a curve's `n` samples are its points at `t = i / n` (each an
    /// `f32`), `i` from 0 below `n`, and the distance it adds is the polyline
    /// through them, from its start to its last sample — the chord on to its
    /// end is not walked, as it was not before. Against `L`, that polyline's
    /// length in exact arithmetic, it is within `(n + 1)·2⁻⁴⁷·(R + L)`, `R`
    /// its control points' reach from its start — each offset a few `f64`
    /// roundings of `R`, each chord and partial sum one of their own — at
    /// most [`SAMPLE_CAP`] samples, so just over `2⁻³¹·(R + L)`; and `along`
    /// is never rounded to `f32`. `connector_tests`' agreement test holds it,
    /// wherever the curve lies. That is a curve sampled alone, or the first of
    /// `curves`: a later one's partial sums are of the path so far, and round
    /// at its size — `2⁻⁵³` of the distance along, a sample.
    ///
    /// O(the samples up to the first kept, and the curves).
    pub(crate) fn along(curves: &[Curve], step: f32, skip: f32) -> Self {
        let step = step.max(1e-2);
        let mut taken = Samples::default();
        let skip = f64::from(skip);
        let (mut along, mut kept) = (0.0_f64, false);
        for curve in curves {
            let (a, d) = (curve.point(0.0), curve.point(1.0));
            let reach = match *curve {
                Curve::Cubic(_, b, c, _) => a.distance(b) + b.distance(c) + c.distance(d),
                Curve::Quadratic(_, b, _) => a.distance(b) + b.distance(d),
                Curve::Line(..) => a.distance(d),
            };
            if !reach.is_finite() {
                continue;
            }
            let n = ((reach / step).ceil() as usize).clamp(1, SAMPLE_CAP);
            taken.curves.push((*curve, taken.to, n));
            taken.to += n;
            if kept {
                continue;
            }
            let (_, local) = Local::of(*curve);
            let mut last = DVec2::ZERO;
            for i in 0..n {
                let here = local.at(i as f32 / n as f32);
                along += (here - last).length();
                last = here;
                // The distance only grows: every sample from here on is kept.
                if along >= skip {
                    kept = true;
                    break;
                }
                taken.from += 1;
            }
        }
        taken
    }

    /// These, and then `after`, all of whose samples are read. O(its curves).
    fn join(&mut self, after: Samples) {
        for (curve, _, n) in after.curves {
            self.curves.push((curve, self.to, n));
            self.to += n;
        }
    }

    /// How many are read. O(1).
    pub(crate) fn len(&self) -> usize {
        self.to - self.from
    }

    /// The curve that sample `k` of those read lies on, and which of the
    /// curve's own it is. O(log of the curves).
    fn on(&self, k: usize) -> (&(Curve, usize, usize), usize) {
        let k = if self.back { self.to - 1 - k } else { self.from + k };
        let on = &self.curves[self.curves.partition_point(|&(_, before, _)| before <= k) - 1];
        (on, k - on.1)
    }

    /// Sample `k` of those read. O(log of the curves).
    pub(crate) fn at(&self, k: usize) -> Vec2 {
        let (&(curve, _, n), i) = self.on(k);
        curve.point(i as f32 / n as f32)
    }

    /// Those of `which`, in the order they are read. O(1) each, and the log
    /// of the curves.
    pub(crate) fn points(&self, which: std::ops::Range<usize>) -> impl Iterator<Item = Vec2> + '_ {
        which.map(|k| self.at(k))
    }

    /// Those read, as one stretch of `lane` for each curve. O(the curves).
    fn stretches(&self, lane: usize) -> impl Iterator<Item = Stretch> + '_ {
        let mut from = 0;
        std::iter::from_fn(move || {
            if from == self.len() {
                return None;
            }
            let (&(_, _, n), i) = self.on(from);
            let left = if self.back { i + 1 } else { n - i };
            let to = (from + left).min(self.len());
            let stretch = Stretch { lane, from, to };
            from = to;
            Some(stretch)
        })
    }

    /// The cells of `side` that a stretch of these, on one curve, keeps
    /// within: those between its two ends, and as far beyond as a curve
    /// bends off its chord, an eighth of its greatest second derivative
    /// times the square of what its parameter runs. Sixteen units in the
    /// last place of how far out its control points lie cover the points'
    /// rounding: a point is off by at most four and a half, its weights'
    /// roundings, its products' and its sums', an end as far the other way,
    /// and the bend by under three. O(log of the curves).
    fn area(&self, stretch: Stretch, side: f32) -> Area {
        let (&(curve, _, n), i) = self.on(stretch.from);
        let (p, q) = (self.at(stretch.from), self.at(stretch.to - 1));
        let ran = (stretch.to - 1 - stretch.from) as f32 / n as f32;
        // Leg by leg, each finite where the curve has samples.
        let (bend, out) = match curve {
            Curve::Cubic(a, b, c, d) => (
                6.0 * ((b - a) - (c - b)).abs().max(((c - b) - (d - c)).abs()),
                a.abs().max(b.abs()).max(c.abs()).max(d.abs()),
            ),
            Curve::Quadratic(a, b, c) => (2.0 * ((b - a) - (c - b)).abs(), a.abs().max(b.abs()).max(c.abs())),
            Curve::Line(a, b) => (Vec2::ZERO, a.abs().max(b.abs())),
        };
        debug_assert!(i < n);
        let beyond = bend * (0.125 * ran * ran) + out * (16.0 * f32::EPSILON);
        Area {
            least: cell_of(p.min(q) - beyond, side),
            most: cell_of(p.max(q) + beyond, side),
        }
    }
}

/// Samples of lane `lane`, all on one of its curves: those from `from` on
/// and before `to`, of the ones read.
#[derive(Clone, Copy, Debug)]
struct Stretch {
    lane: usize,
    from: usize,
    to: usize,
}

/// The coarse cells from `least` to `most`, both among them.
#[derive(Clone, Copy, Debug)]
struct Area {
    least: CellKey,
    most: CellKey,
}

impl Area {
    /// Whether `cell` is one of them. O(1).
    fn holds(&self, (x, y): CellKey) -> bool {
        (self.least.0..=self.most.0).contains(&x) && (self.least.1..=self.most.1).contains(&y)
    }

    /// Whether any is one of `other`'s. O(1).
    fn meets(&self, other: &Area) -> bool {
        let apart = |least: i64, most: i64, l: i64, m: i64| most < l || m < least;
        !apart(self.least.0, self.most.0, other.least.0, other.most.0)
            && !apart(self.least.1, self.most.1, other.least.1, other.most.1)
    }

    /// Whether all of `other`'s are. O(1).
    fn covers(&self, other: &Area) -> bool {
        self.holds(other.least) && self.holds(other.most)
    }

    /// Both areas' cells, and those between them. O(1).
    fn with(self, other: Area) -> Area {
        let ((a, b), (c, d)) = (self.least, other.least);
        let ((e, f), (g, h)) = (self.most, other.most);
        Area {
            least: (a.min(c), b.min(d)),
            most: (e.max(g), f.max(h)),
        }
    }

    /// Those, and `by` more on every side. O(1).
    fn grown(self, by: i64) -> Area {
        let ((a, b), (c, d)) = (self.least, self.most);
        Area {
            least: (a.saturating_sub(by), b.saturating_sub(by)),
            most: (c.saturating_add(by), d.saturating_add(by)),
        }
    }

    /// Its two halves across its longer way, `None` where that is under
    /// [`LEAST_AREA`] cells. O(1).
    fn halves(self) -> Option<[Area; 2]> {
        let (wide, high) = (
            self.most.0.abs_diff(self.least.0),
            self.most.1.abs_diff(self.least.1),
        );
        if wide.max(high) < LEAST_AREA {
            return None;
        }
        let [mut one, mut two] = [self; 2];
        if wide >= high {
            one.most.0 = self.least.0.midpoint(self.most.0);
            two.least.0 = one.most.0 + 1;
        } else {
            one.most.1 = self.least.1.midpoint(self.most.1);
            two.least.1 = one.most.1 + 1;
        }
        Some([one, two])
    }
}

/// How many samples of a junction's lanes one grid holds: where they have
/// more, they are measured a part of the plane at a time ([`Nearby`]).
///
/// It is not the most that is ever held. A round's grid is kept while
/// `always_near` fills one of its own, so two may be full at once. And a part
/// [`LEAST_AREA`] cells across is taken whatever lies in it: its cells go by
/// the junction's widest lane, so one line of words 100 wide among hundreds of
/// thin ones makes that part over 1,000 units across, and it may hold more.
/// So it may where points round together, far from the origin.
pub(crate) const HELD_SAMPLES: usize = 1 << 16;

/// An area no more than this many coarse cells across is not cut in two:
/// each half would hold most of it again, for the cells round it.
const LEAST_AREA: u64 = 8;

/// A stretch of no more than this many samples is not cut in two.
const LEAST_STRETCH: usize = 32;

/// The lanes of a junction, and which of them come near each other.
///
/// Where their samples are at most `held`, all of them are, in one
/// [`NearGrid`] that is kept from round to round. Where they are more, none
/// is kept: a round halves the plane until what lies in a part is few
/// enough, takes the samples there and no others, and lets them go before it
/// takes the next part's ([`Self::by_parts`]). So what a junction holds goes
/// by how many of its samples lie in one part, and not by how long its lanes
/// are (#424); [`HELD_SAMPLES`] says where that is more than it names.
pub(crate) struct Nearby<'a> {
    /// The samples of each lane.
    samples: Vec<Samples>,
    /// How many samples those are.
    taken: usize,
    /// How many may be held at once.
    held: usize,
    grid: NearGrid<'a>,
    /// Each lane's points, as `grid` holds them; `None` where they are too
    /// many to be held.
    points: Option<Vec<Vec<Vec2>>>,
}

impl<'a> Nearby<'a> {
    /// Lanes of `widths` and of `bands` (none where that is empty), with
    /// their `samples`. O(the lanes, and the samples where they are held).
    pub(crate) fn new(
        widths: &'a [f32],
        bands: Vec<Option<usize>>,
        samples: Vec<Samples>,
        held: usize,
    ) -> Self {
        let mut grid = NearGrid::new(widths);
        grid.bands = bands;
        let taken = samples.iter().map(Samples::len).sum();
        let mut nearby = Nearby {
            points: (taken <= held).then(|| vec![Vec::new(); samples.len()]),
            samples,
            taken,
            held,
            grid,
        };
        for k in 0..nearby.samples.len() {
            nearby.fill(k);
        }
        nearby
    }

    /// Take lane `k`'s points and put them in the grid, where they are held.
    /// O(its samples).
    fn fill(&mut self, k: usize) {
        if let (Some(points), true) = (&mut self.points, take(self.samples[k].len())) {
            points[k] = self.samples[k].points(0..self.samples[k].len()).collect();
            self.grid.insert(k, &points[k]);
        }
    }

    /// Lane `k` has moved, and has `samples` now: none is held any longer
    /// where that makes them too many. O(them, and those it had, where they
    /// are held).
    fn put(&mut self, k: usize, samples: Samples) {
        self.taken = self.taken - self.samples[k].len() + samples.len();
        self.samples[k] = samples;
        if let Some(points) = &mut self.points {
            self.grid.remove(k, &points[k]);
            points[k] = Vec::new();
        }
        if self.points.is_some() && self.taken > self.held {
            self.points = None;
            self.grid.cells = Default::default();
            self.grid.fine.fill(Default::default());
        }
        self.fill(k);
    }

    /// Of each lane one too near it, as [`NearGrid::near_lanes`] gives them.
    /// Nothing is near where the fuzz harness's ceiling has cut a check
    /// short. O(as that says, or as [`Self::by_parts`] does).
    pub(crate) fn lanes(&mut self, fresh: &[bool], before: &[Option<usize>]) -> Vec<Option<usize>> {
        let near = match &self.points {
            Some(points) => {
                #[cfg(test)]
                UNTANGLE_HELD.with(|most| most.set(most.get().max(points.iter().map(Vec::len).sum())));
                self.grid.near_lanes(points, fresh, before)
            }
            None => self.by_parts(fresh, before),
        };
        #[cfg(any(test, fuzzing))]
        if UNTANGLE_CUT.with(std::cell::Cell::get) {
            return vec![None; fresh.len()];
        }
        near
    }

    /// [`NearGrid::near_lanes`] of lanes whose samples are not held, the
    /// plane halved until a part has at most `held` of them in it, or is
    /// [`LEAST_AREA`] cells across.
    ///
    /// Each part is gridded with the two cells round it, which hold every
    /// point near one in it, and tells of each lane in it the first cell
    /// along the lane where another is near, and that one. The first of all
    /// parts' is the one the whole grid would find, as each cell a part asks
    /// of holds all it holds there; a part that lanes reach only past the
    /// first found is passed over. The lanes are then gone through in order
    /// as the whole grid's are, each found also giving itself to the one it
    /// was found near, if that has none. So the answer is that of a grid
    /// filled afresh with every lane; where lanes were moved in and out of
    /// one, a cell may list them in another order, and a lane near several
    /// be given another of them.
    ///
    /// Cost: the parts that hold a lane still to be told, their samples and
    /// those in two cells round them, each in four parts at most, and the
    /// rest of a stretch of [`LEAST_STRETCH`] that one of them is of; and at
    /// each halving, a few steps for each stretch a half cuts through,
    /// or where the points' rounding is wider than that, each sample of the
    /// part read once ([`Self::halved`]). Halvings are as deep as the plane's
    /// cells across can be halved, whatever the coordinates. Two lanes are
    /// measured from either, as each may be the first near the other in
    /// another part. Holds the samples of one part, and at each halving the
    /// stretches of the lanes in the other half.
    fn by_parts(&mut self, fresh: &[bool], before: &[Option<usize>]) -> Vec<Option<usize>> {
        let count = self.samples.len();
        let mut search = NearSearch::new(fresh, before);
        // Per lane, how far along it the first near it was found, and which.
        let mut first: Vec<Option<(usize, usize)>> = vec![None; count];
        let all: Vec<Stretch> = (self.samples.iter().enumerate())
            .flat_map(|(k, samples)| samples.stretches(k))
            .collect();
        let areas = all.iter().map(|&s| self.samples[s.lane].area(s, self.grid.cell));
        let mut parts: Vec<(Area, Vec<Stretch>)> = areas
            .reduce(Area::with)
            .map(|area| (area, all))
            .into_iter()
            .collect();
        let mut points: Vec<Vec<Vec2>> = vec![Vec::new(); count];
        while let Some((area, stretches)) = parts.pop() {
            // A settled lane asks only of fresh ones.
            let asks = |s: &Stretch| {
                search.near[s.lane].is_none() && first[s.lane].is_none_or(|(at, _)| s.from < at)
            };
            let fresh_here = stretches.iter().any(|s| fresh[s.lane]);
            if !(stretches.iter()).any(|s| asks(s) && (fresh_here || !search.settled(s.lane))) {
                continue;
            }
            let taken: usize = stretches.iter().map(|s| s.to - s.from).sum();
            let halves = area.halves().filter(|_| taken > self.held);
            #[cfg(test)]
            UNTANGLE_HELD.with(|most| {
                let told: usize = parts.iter().map(|(_, stretches)| stretches.len()).sum();
                let taken = if halves.is_some() { 0 } else { taken };
                most.set(most.get().max(taken + told + stretches.len()));
            });
            if let Some(halves) = halves {
                let (within, read) = self.halved(&stretches, halves);
                if !take(read) {
                    return search.near;
                }
                parts.extend(halves.into_iter().zip(within));
                // Next the one nearer the lanes' first samples: what is found
                // there spares the parts farther along.
                let last = parts.len() - 2;
                let from = |(_, within): &(Area, Vec<Stretch>)| within.iter().map(|s| s.from).min();
                if from(&parts[last]).is_some_and(|one| from(&parts[last + 1]).is_none_or(|two| one < two)) {
                    parts.swap(last, last + 1);
                }
                continue;
            }
            if !take(taken) {
                return search.near;
            }
            for s in &stretches {
                points[s.lane].extend(self.samples[s.lane].points(s.from..s.to));
            }
            for of in stretches.chunk_by(|a, b| a.lane == b.lane) {
                self.grid.insert(of[0].lane, &points[of[0].lane]);
            }
            for of in stretches.chunk_by(|a, b| a.lane == b.lane) {
                let k = of[0].lane;
                if search.near[k].is_some() {
                    continue;
                }
                let (mut visited, mut before) = (FxHashSet::default(), 0);
                let (points, side) = (&points, self.grid.cell);
                let entered = std::cell::Cell::new(0);
                let cells = of
                    .iter()
                    .flat_map(|s| {
                        let own = &points[k][before..before + (s.to - s.from)];
                        before += own.len();
                        runs(own, side).scan(s.from, |at, (cell, run)| {
                            let from = *at;
                            *at += run.len();
                            Some((cell, from))
                        })
                    })
                    .take_while(|&(_, from)| first[k].is_none_or(|(at, _)| from < at))
                    .filter(|&(cell, _)| area.holds(cell) && visited.insert(cell))
                    .map(|(cell, from)| {
                        entered.set(from);
                        cell
                    });
                if let Some(j) = search.first_near(&self.grid, points, k, cells) {
                    first[k] = Some((entered.get(), j));
                }
            }
            self.grid.cells.clear();
            for s in &stretches {
                self.grid.fine[s.lane] = Default::default();
                points[s.lane] = Vec::new();
            }
        }
        // As the whole grid is gone through: the settled lanes last.
        for last in [false, true] {
            for (k, first) in first.iter().enumerate() {
                if let (None, Some((_, j)), true) = (search.near[k], *first, search.settled(k) == last) {
                    search.near[k] = Some(j);
                    search.near[j].get_or_insert(k);
                }
            }
        }
        search.near
    }

    /// Of each of `halves`, the samples of `stretches` that lie in it and two
    /// cells round it, and how many samples were read to tell. A stretch is
    /// cut where only a part of it may lie there, down to [`LEAST_STRETCH`]
    /// samples, whose own cells then say. So where the points' rounding is
    /// wide beside a part, far from the origin, samples are read to halve it,
    /// each once, and none is taken for lying near. O(the stretches, for
    /// each that is cut the log of its samples a cut, and the samples read).
    fn halved(&self, stretches: &[Stretch], halves: [Area; 2]) -> ([Vec<Stretch>; 2], usize) {
        let side = self.grid.cell;
        let round = halves.map(|half| half.grown(2));
        let (mut parts, mut read): ([Vec<Stretch>; 2], usize) = Default::default();
        let mut left: Vec<Stretch> = Vec::new();
        for &stretch in stretches {
            left.push(stretch);
            while let Some(s) = left.pop() {
                let samples = &self.samples[s.lane];
                let own = samples.area(s, side);
                let mut lies = round.map(|round| round.meets(&own));
                if (round.iter().zip(lies)).any(|(round, lies)| lies && !round.covers(&own)) {
                    if s.to - s.from > LEAST_STRETCH {
                        let mid = s.from.midpoint(s.to);
                        left.push(Stretch { from: mid, ..s });
                        left.push(Stretch { to: mid, ..s });
                        continue;
                    }
                    read += s.to - s.from;
                    lies = [false; 2];
                    for cell in samples.points(s.from..s.to).map(|p| cell_of(p, side)) {
                        lies = [lies[0] || round[0].holds(cell), lies[1] || round[1].holds(cell)];
                    }
                }
                for (part, _) in parts.iter_mut().zip(lies).filter(|&(_, lies)| lies) {
                    match part.last_mut() {
                        // Joined again, but never across two of the
                        // stretches, which may lie on two curves.
                        Some(last) if last.lane == s.lane && last.to == s.from && s.from > stretch.from => {
                            last.to = s.to;
                        }
                        _ => part.push(s),
                    }
                }
            }
        }
        (parts, read)
    }
}

/// Count `points` samples as taken, to grid them or to tell which part they
/// lie in: whether the fuzz harness's ceiling leaves
/// room for them. Always, in a shipped build, which has no ceiling. O(1).
fn take(points: usize) -> bool {
    #[cfg(any(test, fuzzing))]
    if !within_ceiling(points) {
        return false;
    }
    #[cfg(test)]
    UNTANGLE_SAMPLED.with(|count| count.set(count.get() + points));
    let _ = points;
    true
}

/// A cell of a [`NearGrid`], by its column and row.
type CellKey = (i64, i64);

/// The cell of `side` that holds `p`.
fn cell_of(p: Vec2, side: f32) -> CellKey {
    ((p.x / side).floor() as i64, (p.y / side).floor() as i64)
}

/// `points` in cells of `side`, consecutive points in one cell, as
/// samples a fraction of a cell apart mostly are, together, so that they
/// take one lookup between them: each run of them with its cell. O(points)
/// in all.
fn runs(points: &[Vec2], side: f32) -> impl Iterator<Item = (CellKey, &[Vec2])> {
    let mut rest = points;
    std::iter::from_fn(move || {
        let at = cell_of(*rest.first()?, side);
        let len = rest.iter().take_while(|&&p| cell_of(p, side) == at).count();
        let (run, after) = rest.split_at(len);
        rest = after;
        Some((at, run))
    })
}

/// Every lane's points of a junction, in **coarse** cells as wide as the
/// widest distance two lanes must keep ([`CLEARANCE`] times the widest
/// width), each holding its points by lane: the lanes that may come near a
/// point are those with points in the nine coarse cells round it. It is
/// kept from round to round of [`untangle`], a lane's points taken out and
/// put back as its curve changes.
///
/// Where two lanes meet in a coarse cell, the thinner one's points there
/// are measured against the wider one's in the nine **fine** cells round
/// each: cells of the wider lane's own distance, [`CLEARANCE`] times its
/// width, which is the distance the pair must keep. A lane sampled every
/// quarter of its width along a straight line puts at most six points in
/// a fine cell of its own each time it crosses one along an axis, and at
/// most eight across a diagonal; where a curve slows its samples, even in
/// its parameter, bunch closer, and a cell holds more. So a point is
/// measured against the few points each lane near it has there, however
/// much thinner it is than the widest lane of the junction, and against
/// no lane that is not near it. A lane's fine cells are filled the first
/// time a pair needs them, and emptied when its points change. Measured
/// in the coarse cells alone, a lane a twenty-fourth as wide as another
/// measured each of its points against hundreds of its own, and of every
/// lane beside it (#346).
pub(crate) struct NearGrid<'a> {
    widths: &'a [f32],
    /// Which band or nest each lane is of, if any: none is too near another of
    /// its own. Empty where there are none.
    bands: Vec<Option<usize>>,
    /// The side of a coarse cell.
    cell: f32,
    /// Each coarse cell's points, by lane, the lanes of one band together: so
    /// that a lane passes over its own at once, however many they are.
    cells: FxHashMap<CellKey, FxHashMap<Option<usize>, LanePoints>>,
    /// Each lane's points in fine cells of its own, once a pair has
    /// needed them since its points last changed.
    fine: Vec<std::cell::OnceCell<FxHashMap<CellKey, Vec<Vec2>>>>,
}

/// Lanes' points in a coarse cell, by lane.
type LanePoints = FxHashMap<usize, Vec<Vec2>>;

impl<'a> NearGrid<'a> {
    /// An empty grid for lanes of `widths`. O(the lanes).
    pub(crate) fn new(widths: &'a [f32]) -> Self {
        let widest = widths.iter().copied().fold(0.0_f32, f32::max);
        NearGrid {
            widths,
            bands: Vec::new(),
            cell: (CLEARANCE * widest).max(1e-3),
            cells: Default::default(),
            fine: vec![Default::default(); widths.len()],
        }
    }

    /// The band lane `k` is of, if any. O(1).
    fn band(&self, k: usize) -> Option<usize> {
        self.bands.get(k).copied().flatten()
    }

    /// The lanes in the nine cells round `at`, but those of lane `k`'s own
    /// band. O(those, and the bands in the cells).
    fn strangers(&self, at: CellKey, k: usize) -> impl Iterator<Item = &usize> {
        let own = self.band(k);
        around(at)
            .filter_map(|cell| self.cells.get(&cell))
            .flatten()
            .filter(move |(band, _)| own.is_none() || **band != own)
            .flat_map(|(_, lanes)| lanes.keys())
    }

    /// Put lane `lane`'s `points` in. O(points).
    pub(crate) fn insert(&mut self, lane: usize, points: &[Vec2]) {
        #[cfg(test)]
        UNTANGLE_GRIDDED.with(|count| count.set(count.get() + points.len()));
        let band = self.band(lane);
        for (at, run) in runs(points, self.cell) {
            let mates = self.cells.entry(at).or_default().entry(band).or_default();
            mates.entry(lane).or_default().extend_from_slice(run);
        }
        self.fine[lane] = Default::default();
    }

    /// Take lane `lane`'s points, `points`, out again. O(points and the
    /// cells they lie in).
    fn remove(&mut self, lane: usize, points: &[Vec2]) {
        let band = self.band(lane);
        for (at, _) in runs(points, self.cell) {
            let Some(cell) = self.cells.get_mut(&at) else {
                continue;
            };
            if let Some(mates) = cell.get_mut(&band) {
                mates.remove(&lane);
                if mates.is_empty() {
                    cell.remove(&band);
                }
            }
            if cell.is_empty() {
                self.cells.remove(&at);
            }
        }
        self.fine[lane] = Default::default();
    }

    /// Of each lane, one lane whose points come nearer its own than
    /// [`CLEARANCE`] times the wider of their widths, `None` where none
    /// does, the grid holding every lane's `samples`. `before` is what
    /// this gave before the `fresh` lanes' points last changed, and says
    /// all there is to say of two lanes neither of which is fresh.
    ///
    /// Which of the lanes near it a lane is given is no matter; whether
    /// there is one is all that is asked, so a lane is measured until the
    /// first is found, and that one is found by it. It is not measured at
    /// all when `before` has one for it and neither has changed.
    ///
    /// Cost: per lane still to be told, its coarse cells, each once, and
    /// the lanes in the nine round it, one by one ([`Self::near_at`]), up
    /// to the first near; of a lane not fresh that `before` found clear,
    /// only the cells beside a fresh lane's. The lanes that go through a
    /// cell with none found there are as far apart as their widths ask, so
    /// only so many fit: a cell costs a few times the lanes in it, not
    /// their pairs, however many lie on one another (#420). One stamp a
    /// lane.
    pub(crate) fn near_lanes(
        &self,
        samples: &[impl AsRef<[Vec2]>],
        fresh: &[bool],
        before: &[Option<usize>],
    ) -> Vec<Option<usize>> {
        let mut search = NearSearch::new(fresh, before);
        for (k, points) in samples.iter().map(AsRef::as_ref).enumerate() {
            if search.near[k].is_none() && !search.settled(k) {
                let mut visited: FxHashSet<CellKey> = FxHashSet::default();
                let cells = runs(points, self.cell)
                    .map(|(at, _)| at)
                    .filter(|&at| visited.insert(at));
                search.walk(self, samples, k, cells);
                search.clear[k] = search.near[k].is_none();
            }
        }
        // The settled lanes, along the cells where a fresh one that is near
        // some lane may be near them too: a fresh one found clear is clear
        // of them all.
        let mut beside: FxHashMap<usize, Vec<CellKey>> = FxHashMap::default();
        if (0..samples.len()).any(|k| search.near[k].is_none() && search.settled(k)) {
            let mut visited: FxHashSet<CellKey> = FxHashSet::default();
            let mut round: FxHashSet<CellKey> = FxHashSet::default();
            for (k, points) in samples.iter().enumerate() {
                if !fresh[k] || search.clear[k] {
                    continue;
                }
                for (at, _) in runs(points.as_ref(), self.cell) {
                    if !visited.insert(at) {
                        continue;
                    }
                    for cell in around(at).filter(|&cell| round.insert(cell)) {
                        let lanes = self.cells.get(&cell).into_iter().flat_map(FxHashMap::values);
                        for &j in lanes.flat_map(FxHashMap::keys) {
                            if search.near[j].is_none() && search.settled(j) {
                                beside.entry(j).or_default().push(cell);
                            }
                        }
                    }
                }
            }
        }
        for (k, cells) in beside {
            if search.near[k].is_none() {
                search.walk(self, samples, k, cells.into_iter());
            }
        }
        search.near
    }

    /// Whether lane `k`'s points in coarse cell `at` come nearer lane
    /// `j`'s than [`CLEARANCE`] times the wider of their widths: the
    /// thinner lane's points — `k`'s in `at`, or `j`'s in the nine cells
    /// round it but those `measured` against `k` already, which it adds
    /// to — each against the wider lane's points in the nine fine cells
    /// round it, consecutive points in one fine cell looking them up once.
    /// O(those points and the points in each one's fine cells, and the
    /// wider lane's points if its fine cells are not yet filled).
    fn near_at(
        &self,
        samples: &[impl AsRef<[Vec2]>],
        at: CellKey,
        k: usize,
        j: usize,
        measured: &mut FxHashSet<(usize, CellKey)>,
    ) -> bool {
        let need = CLEARANCE * self.widths[k].max(self.widths[j]);
        // The wider lane, whose fine cell is at least `need`: on equal
        // widths either, and of a width that is not a number the other.
        let wider = if self.widths[k].max(self.widths[j]) == self.widths[j] {
            j
        } else {
            k
        };
        let side = (CLEARANCE * self.widths[wider]).max(1e-3);
        let fine = self.fine[wider].get_or_init(|| {
            let mut fine: FxHashMap<CellKey, Vec<Vec2>> = FxHashMap::default();
            for (at, run) in runs(samples[wider].as_ref(), side) {
                fine.entry(at).or_default().extend_from_slice(run);
            }
            fine
        });
        let mut nearby: (Option<CellKey>, Vec<&Vec<Vec2>>) = (None, Vec::with_capacity(9));
        let mut close = |p: Vec2| {
            #[cfg(test)]
            UNTANGLE_CLOSE.with(|count| count.set(count.get() + 1));
            let cell = cell_of(p, side);
            if nearby.0 != Some(cell) {
                nearby.0 = Some(cell);
                nearby.1.clear();
                nearby.1.extend(around(cell).filter_map(|c| fine.get(&c)));
            }
            nearby.1.iter().copied().flatten().any(|q| {
                #[cfg(test)]
                UNTANGLE_MEASURED.with(|count| count.set(count.get() + 1));
                q.distance(p) < need
            })
        };
        let points = |lane: usize, cell: CellKey| {
            let mates = self.cells.get(&cell)?.get(&self.band(lane))?;
            mates.get(&lane)
        };
        if wider == j {
            points(k, at).into_iter().flatten().any(|&p| close(p))
        } else {
            around(at)
                .filter(|&cell| measured.insert((j, cell)))
                .filter_map(|cell| points(j, cell))
                .flatten()
                .any(|&p| close(p))
        }
    }
}

/// What [`NearGrid::near_lanes`] knows so far.
struct NearSearch<'a> {
    fresh: &'a [bool],
    before: &'a [Option<usize>],
    /// Of each lane, the one it was found near.
    near: Vec<Option<usize>>,
    /// The lanes measured against every lane that might be near them, and
    /// found near none.
    clear: Vec<bool>,
    /// The cell each lane was last listed for, by a count of the cells, so
    /// that it is met once a cell in one step.
    listed: Vec<usize>,
    stamp: usize,
}

impl<'a> NearSearch<'a> {
    /// Nothing known but what `before` says of two lanes neither of which is
    /// `fresh`. O(the lanes).
    fn new(fresh: &'a [bool], before: &'a [Option<usize>]) -> Self {
        let near = (before.iter().zip(fresh))
            .map(|(&near, &moved)| near.filter(|&j| !moved && !fresh[j]))
            .collect();
        #[cfg(test)]
        UNTANGLE_SCRATCH.with(|count| count.set(count.get() + fresh.len()));
        NearSearch {
            fresh,
            before,
            near,
            clear: vec![false; fresh.len()],
            listed: vec![0; fresh.len()],
            stamp: 0,
        }
    }

    /// Whether lane `k` was found clear before, and has not changed since:
    /// only a fresh lane can be near it. O(1).
    fn settled(&self, k: usize) -> bool {
        !self.fresh[k] && self.before[k].is_none()
    }

    /// Tell lane `k` the first lane near it along its `cells`, and that one
    /// lane `k`, if it has none. O(as [`Self::first_near`]).
    fn walk(
        &mut self,
        grid: &NearGrid,
        samples: &[impl AsRef<[Vec2]>],
        k: usize,
        cells: impl Iterator<Item = CellKey>,
    ) {
        if let Some(j) = self.first_near(grid, samples, k, cells) {
            self.near[k] = Some(j);
            self.near[j].get_or_insert(k);
        }
    }

    /// Measure lane `k`'s points in each of its `cells` against the lanes
    /// in the nine round it, but those known to be clear of it, up to the
    /// first near it, which it gives. O(as [`NearGrid::near_lanes`] says).
    fn first_near(
        &mut self,
        grid: &NearGrid,
        samples: &[impl AsRef<[Vec2]>],
        k: usize,
        cells: impl Iterator<Item = CellKey>,
    ) -> Option<usize> {
        // The cells of a thinner lane's points measured against `k`'s
        // already, each once.
        let mut measured: FxHashSet<(usize, CellKey)> = FxHashSet::default();
        for at in cells {
            self.stamp += 1;
            for &j in grid.strangers(at, k) {
                #[cfg(test)]
                UNTANGLE_LISTED.with(|count| count.set(count.get() + 1));
                let known = j == k
                    || self.clear[j]
                    || self.settled(j) && !self.fresh[k]
                    || self.settled(k) && !self.fresh[j];
                if known || std::mem::replace(&mut self.listed[j], self.stamp) == self.stamp {
                    continue;
                }
                if grid.near_at(samples, at, k, j, &mut measured) {
                    return Some(j);
                }
            }
        }
        None
    }
}

/// The nine cells round `at`, `at` among them. At the largest index or
/// the least, where [`cell_of`] holds every point further out, no cell
/// lies beyond: `at` stands for it, and is given more than once.
fn around((x, y): CellKey) -> impl Iterator<Item = CellKey> {
    (-1..=1).flat_map(move |dx| (-1..=1).map(move |dy| (x.saturating_add(dx), y.saturating_add(dy))))
}

#[cfg(any(test, fuzzing))]
thread_local! {
    /// The fuzz harness's ceiling on the samples [`untangle`] and
    /// [`band_room`] take on this thread, and how many are left of it:
    /// `None`, as it is unless a harness sets it, for no ceiling. Samples
    /// that would take more than is left, a lane's or a part of the plane's
    /// ([`Nearby`]), are not taken, [`UNTANGLE_CUT`] is set, and neither
    /// takes a further one: so they take at most the ceiling. Test and fuzz
    /// builds only (`cfg(test)`, and the `cfg(fuzzing)` `cargo fuzz`
    /// builds with): a shipped build has no ceiling and reads none.
    pub(crate) static UNTANGLE_CEILING: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    /// Whether [`UNTANGLE_CEILING`] has cut an [`untangle`] or a
    /// [`band_room`] short on this thread since it was last cleared: what
    /// was laid out then is not what the map lays out. Test and fuzz builds
    /// only.
    pub(crate) static UNTANGLE_CUT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether [`UNTANGLE_CEILING`] leaves room for `points` more
/// samples, taking them from it; when it does not, it is spent and
/// [`UNTANGLE_CUT`] set. Test and fuzz builds only. O(1).
#[cfg(any(test, fuzzing))]
fn within_ceiling(points: usize) -> bool {
    UNTANGLE_CEILING.with(|ceiling| match ceiling.get() {
        None => true,
        Some(left) if points <= left => {
            ceiling.set(Some(left - points));
            true
        }
        Some(_) => {
            ceiling.set(Some(0));
            UNTANGLE_CUT.with(|cut| cut.set(true));
            false
        }
    })
}

#[cfg(test)]
thread_local! {
    /// Test counter: the rounds of [`untangle`] on this thread, each
    /// measuring a junction's lanes ([`NearGrid::near_lanes`]).
    pub(crate) static UNTANGLE_GRIDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test counter: the samples [`untangle`] and [`band_room`] have put in
    /// a grid on this thread ([`NearGrid::insert`]).
    pub(crate) static UNTANGLE_GRIDDED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test counter: the samples [`untangle`] and [`band_room`] have
    /// taken on this thread, gridded or read to halve the plane.
    pub(crate) static UNTANGLE_SAMPLED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test counter: the most samples, and stretches of lanes, that the
    /// lanes of one junction have had held at once on this thread
    /// ([`Nearby`]).
    pub(crate) static UNTANGLE_HELD: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test counter: the entries of the tables allocated on this thread to
    /// know which lanes a search has met ([`NearSearch`]), one search a
    /// round.
    pub(crate) static UNTANGLE_SCRATCH: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test counter: the points [`NearGrid::near_lanes`] has measured
    /// another point against on this thread.
    pub(crate) static UNTANGLE_MEASURED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test counter: the points [`NearGrid::near_lanes`] has measured
    /// against another lane on this thread, each time it did.
    pub(crate) static UNTANGLE_CLOSE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test counter: the steps [`NearGrid::near_lanes`] has taken on this
    /// thread listing the lanes near a cell, one for each lane it read in
    /// the nine cells round it.
    pub(crate) static UNTANGLE_LISTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// `size` in points, for shaping: a relative size — a fraction of the
/// node's shorter side (D10) — times `min(w, h)` of the node's drawn
/// rectangle (#241 amendment 1). Either is clamped to the shapeable
/// range, `MIN_FONT_SIZE_PT` to `MAX_FONT_SIZE_PT`: a stored relative
/// size has no meaningful floor and may be as small as
/// `f32::MIN_POSITIVE` after repeated scaling, and the stored value stays
/// as it was written (the R14.10 note on #241). O(1).
pub(crate) fn points(size: FontSize, rect: Rect) -> f32 {
    let raw = match size {
        FontSize::Pt(points) => points,
        FontSize::Rel(fraction) => fraction * rect.size.x.min(rect.size.y),
    };
    clamp_font_metric(raw, MIN_FONT_SIZE_PT)
}

/// The unit normal to the left of travel along `tangent` — up, on the
/// screen, for a path running right — where a label's positive offset
/// moves it. `(0, -1)` for a tangent of no length. O(1).
pub(crate) fn left_normal(tangent: Vec2) -> Vec2 {
    Vec2::new(tangent.y, -tangent.x)
        .try_normalize()
        .unwrap_or(Vec2::new(0.0, -1.0))
}

/// How long a path is. Cost: one arc-length table of the curve (none for a
/// line).
pub(crate) fn path_length(path: &[Curve]) -> f32 {
    ArcPath::open(path, POINT_TABLE_SPACING).length()
}

/// Where a path's label centers (#241 §2): at `t` — a fraction of the
/// curve's arc length, held to `0..=1`, `0.5` when not a number — moved
/// `offset` along the curve's left normal there. Cost: one arc-length
/// table of the curve (none for a line) and one lookup.
pub(crate) fn label_center(path: &[Curve], t: f32, offset: f32) -> Vec2 {
    let arc = ArcPath::open(path, POINT_TABLE_SPACING);
    let t = if t.is_nan() { 0.5 } else { t.clamp(0.0, 1.0) };
    let (point, tangent) = arc.at(t * arc.length());
    let offset = if offset.is_finite() { offset } else { 0.0 };
    point + left_normal(tangent) * offset
}

/// How much air lies between two labels of a band (#443), in heights of the
/// taller.
const LABEL_AIR: f32 = 0.5;

/// Whether two labels of these sizes, their centers `apart`, are clear of
/// each other.
fn labels_clear(apart: Vec2, sizes: [Vec2; 2]) -> bool {
    let room = 0.5 * (sizes[0] + sizes[1]) + LABEL_AIR * sizes[0].y.max(sizes[1].y);
    apart.x.abs() >= room.x || apart.y.abs() >= room.y
}

/// How far apart along a band that runs side by side along `middle` its
/// labels stand, one after another: the least that leaves each clear of the
/// others, and no more than the band holds. `labels` are how far beside the
/// middle each stands, and its size, from the first line to the last.
///
/// Cost: O(the labels).
pub(crate) fn labels_apart(middle: &[Curve], labels: &[(f32, Vec2)]) -> f32 {
    let arc = ArcPath::open(middle, POINT_TABLE_SPACING);
    let (_, way) = arc.at(0.5 * arc.length());
    // By the one axis or by the other for all of them, so that where each is
    // clear of the next, each is clear of all.
    let by = |axis: usize| {
        let (way, across) = (way[axis], way.perp()[axis]);
        let pairs = || {
            labels.windows(2).map(|two| {
                let room = 0.5 * (two[0].1 + two[1].1) + LABEL_AIR * two[0].1.y.max(two[1].1.y);
                (across * (two[1].0 - two[0].0), room[axis])
            })
        };
        // Clear as they stand, all to the same side of the last.
        let clear = |sign: f32| pairs().all(|(apart, room)| apart * sign >= room);
        if clear(1.0) || clear(-1.0) {
            return 0.0;
        }
        let step = |(apart, room): (f32, f32)| (room - apart * way.signum()) / way.abs().max(1e-3);
        pairs().map(step).fold(0.0, f32::max)
    };
    let most = 0.8 * arc.length() / labels.len().saturating_sub(1).max(1) as f32;
    by(0).min(by(1)).min(most)
}

/// Where a far line's voice starts (#427).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Stand {
    /// The point its trail's path leaves from, clear of its node's rings.
    pub(crate) point: Vec2,
    /// The way out of the node there.
    pub(crate) normal: Vec2,
}

/// A node's outline, once round it, and how far its rings stand out past
/// it: what a voice bound to no side starts from (#427).
#[derive(Debug)]
pub(crate) struct Rim<'a> {
    outline: &'a Outline,
    /// Clockwise from the start of its top side.
    round: ArcPath,
    /// How far the box round the rings lies past the outline's: on the
    /// left and at the top, and on the right and at the bottom.
    past: [Vec2; 2],
}

impl<'a> Rim<'a> {
    /// The rim of a node of this `outline`, the box round whose rings'
    /// inks is `reach`. O(1), but for an ellipse its arc-length table.
    pub(crate) fn new(outline: &'a Outline, reach: Rect) -> Self {
        let start = StartPoint {
            edge: Edge::Top,
            at: 0.0,
        };
        let rect = outline.rect();
        Rim {
            outline,
            round: ArcPath::closed(outline, start, Direction::Clockwise, POINT_TABLE_SPACING),
            past: [rect.origin - reach.origin, reach.max() - rect.max()].map(|p| p.max(Vec2::ZERO)),
        }
    }

    /// How long it is.
    pub(crate) fn length(&self) -> f32 {
        self.round.length()
    }

    /// Where along it it faces `toward`, another node's center: where the
    /// straight way there from its own center leaves it. O(1), but for an
    /// ellipse a nearest-point search.
    pub(crate) fn facing(&self, toward: Vec2) -> f32 {
        self.round.nearest(ray_exit(self.outline, toward))
    }

    /// The side of it whose normal is `normal`, as voices stand along it
    /// either way from where one does nearest `point`.
    fn run(&self, point: Vec2, normal: Vec2, free: [f32; 2]) -> Run {
        let (center, half) = (self.outline.rect().center(), 0.5 * self.outline.rect().size);
        let middle = self.nearest(point);
        let from = self.stand(middle).point;
        // An ellipse's corner is where it comes nearest one of its rect.
        let corner = |aside: f32| {
            let corner = center + half * (normal + aside * normal.perp());
            let way = (self.nearest(corner) - middle).abs();
            way.min(self.length() - way)
        };
        let near = [corner(-1.0), corner(1.0)];
        let round = match self.outline {
            Outline::RoundedRect { .. } => self.outline.corner_radius() * ROUND_CORNER,
            Outline::Ellipse { .. } => ROUND_CORNER * half.element_product().sqrt(),
        };
        // Half a side, and half the one beside it, are a quarter of the way
        // round.
        let next = ROUND_NEXT * (0.25 * self.length() - 0.5 * (near[0] + near[1])).max(0.0);
        let far = [0, 1].map(|k| near[k] + round + free[k] * (next - round).max(0.0));
        let step = (far[0] + far[1]) / (RUN - 1) as f32;
        let mut ran = [(0.0, 0.0); RUN];
        let mut last: Option<Vec2> = None;
        for (k, at) in ran.iter_mut().enumerate() {
            let along = k as f32 * step - far[0];
            let point = self.stand(middle + along).point;
            at.0 = along;
            at.1 = last.map_or(0.0, |last| last.distance(point));
            last = Some(point);
        }
        for k in 1..RUN {
            ran[k].1 += ran[k - 1].1;
        }
        let half_way = read_at(&ran, 0.0, |at| (at.0, at.1));
        for at in &mut ran {
            at.1 -= half_way;
        }
        let corners = [-near[0], near[1]].map(|along| read_at(&ran, along, |at| (at.0, at.1)).abs());
        Run {
            middle,
            from,
            side: 2.0 * corners[0].min(corners[1]),
            room: [-ran[0].1, ran[RUN - 1].1],
            ran,
        }
    }

    /// Where along it is nearest `point`. O(1), but for an ellipse a search.
    pub(crate) fn nearest(&self, point: Vec2) -> f32 {
        self.round.nearest(point)
    }

    /// Where a voice starts `along` it, taken once round it: off the
    /// outline as far as the rings stand out past it there. O(1), but for
    /// an ellipse a lookup.
    pub(crate) fn stand(&self, along: f32) -> Stand {
        let at = self
            .round
            .offset_at(along.rem_euclid(self.length().max(f32::MIN_POSITIVE)), 0.0);
        let [before, after] = self.past;
        let out = |n: f32, before: f32, after: f32| n * n * if n < 0.0 { before } else { after };
        let back = out(at.normal.x, before.x, after.x) + out(at.normal.y, before.y, after.y);
        Stand {
            point: at.point + at.normal * back,
            normal: at.normal,
        }
    }
}

/// How much of a turn past the middle of a corner a side too short for its
/// paths reaches round it.
const ROUND_CORNER: f32 = 20.0 * std::f32::consts::PI / 180.0;
/// How much of the way to the middle of the side beside it it goes on there,
/// where no path leaves that.
const ROUND_NEXT: f32 = 0.85;
/// How many places along it a side is measured at.
const RUN: usize = 33;

/// One side of a [`Rim`], measured as voices stand along it.
struct Run {
    /// Where its middle is along the rim, and the one that stands there.
    middle: f32,
    from: Vec2,
    /// How far along the rim from there, and how far that is as they stand.
    ran: [(f32, f32); RUN],
    /// How long it is from corner to corner; and how far it goes either way
    /// from its middle, round them.
    side: f32,
    room: [f32; 2],
}

impl Run {
    /// Where along the rim one stands `way` from its middle.
    fn at(&self, way: f32) -> f32 {
        self.middle + read_at(&self.ran, way, |at| (at.1, at.0))
    }
}

/// What `ran` says at `at`, each of it read as a place and a value there.
fn read_at(ran: &[(f32, f32)], at: f32, read: impl Fn(&(f32, f32)) -> (f32, f32)) -> f32 {
    let after = ran
        .partition_point(|one| read(one).0 < at)
        .clamp(1, ran.len() - 1);
    let [(a, from), (b, to)] = [&ran[after - 1], &ran[after]].map(read);
    let share = ((at - a) / (b - a)).clamp(0.0, 1.0);
    from + if share.is_finite() { share } else { 0.0 } * (to - from)
}

/// The inverse of [`label_center`]: the label place nearest `point` on
/// `path` — the fraction of the curve's arc length at the point of it
/// nearest `point`, and `point`'s distance from there along the curve's
/// left normal, which is the offset that moves a label's center onto
/// `point` there. `(0.5, 0)` for a path of no length, the place
/// [`label_center`] reads a `t` that is not a number as. What a label
/// drag (V1-C7) writes for the pointer.
///
/// Cost: one arc-length table of the curve (none for a line) and one
/// nearest-point search ([`ArcPath::nearest`]).
pub(crate) fn label_at(path: &[Curve], point: Vec2) -> (f32, f32) {
    let arc = ArcPath::open(path, POINT_TABLE_SPACING);
    let length = arc.length();
    if length.is_nan() || length <= 0.0 || !point.is_finite() {
        return (0.5, 0.0);
    }
    let s = arc.nearest(point);
    let (on, tangent) = arc.at(s);
    (
        (s / length).clamp(0.0, 1.0),
        (point - on).dot(left_normal(tangent)),
    )
}

/// The box a run draws in, on one line: its glyphs' advances by its line
/// height. O(its glyphs).
pub(crate) fn run_size(run: &crate::flow::ShapedRun) -> Vec2 {
    Vec2::new(run.glyphs.iter().map(|g| g.advance).sum(), run.line_height)
}

/// A path that leaves a node, as the voices there keep clear of it
/// (#421): its curves as its lay draws them, and `radius`, how far its
/// ink reaches either side of them.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Leaving {
    /// Its curves, end to end.
    pub(crate) curves: Vec<Curve>,
    /// How far its ink reaches either side of its curves.
    pub(crate) radius: f32,
}

/// How many steps fast a piece of a curve may run before
/// [`near_points`] halves it rather than sample it.
const NEAR_SPLIT: f32 = 16.0;

/// How many times [`near_points`] halves a curve at most: 64 halvings
/// divide a piece's speed bound by 2⁶⁴, so a piece whose bound is within
/// [`NEAR_SPLIT`]` · `[`NEAR_STEP`]` · 2⁶⁴` = 2⁶⁸ — past three times
/// [`MAX_PATH_LENGTH`](crate::flow::MAX_PATH_LENGTH), 2⁶³, the longest
/// path a lay draws — is sampled a step apart wherever it comes near.
/// Each level halves only the pieces whose boxes meet the band, so the
/// levels cost little more than the band's samples.
const NEAR_DEPTH: u32 = 64;

/// The most points [`near_points`] takes of one path's curves, a bound on
/// one path's cost to [`boxes_along`]: past it, what lies further along
/// its curves is not boxed. A path whose pieces near a node are sampled
/// in fewer points — some `NEAR_SAMPLE_CAP` steps of its length near it,
/// less what its pieces' speed bounds overstate — is boxed whole.
pub(crate) const NEAR_SAMPLE_CAP: usize = 1 << 12;

/// The pieces of `curve` halved at its middle (de Casteljau), each
/// midpoint taken as two halves summed, so that two points within the
/// largest `f32` have one. O(1).
fn halves(curve: Curve) -> (Curve, Curve) {
    let mid = |a: Vec2, b: Vec2| 0.5 * a + 0.5 * b;
    match curve {
        Curve::Line(a, b) => {
            let m = mid(a, b);
            (Curve::Line(a, m), Curve::Line(m, b))
        }
        Curve::Quadratic(a, c, b) => {
            let (ac, cb) = (mid(a, c), mid(c, b));
            let m = mid(ac, cb);
            (Curve::Quadratic(a, ac, m), Curve::Quadratic(m, cb, b))
        }
        Curve::Cubic(a, c1, c2, b) => {
            let (p, q, r) = (mid(a, c1), mid(c1, c2), mid(c2, b));
            let (pq, qr) = (mid(p, q), mid(q, r));
            let m = mid(pq, qr);
            (Curve::Cubic(a, p, pq, m), Curve::Cubic(m, qr, r, b))
        }
    }
}

/// Points of `curve` no further than `step` apart along it, wherever it
/// may come within `near` — a box — onto `out`, until `out` holds
/// [`NEAR_SAMPLE_CAP`]: a piece whose control points' box misses `near`
/// lies outside it (a Bézier lies in its control points' hull) and is
/// passed over; one that runs more than [`NEAR_SPLIT`] steps fast, or
/// has no finite speed bound (legs past the largest `f32`), is halved, at
/// most [`NEAR_DEPTH`] times; any other is sampled evenly, as many points
/// as its speed bound is steps, and its ends. A piece with a control
/// point that is not finite is passed over, and so is one with no finite
/// speed bound once the halvings are spent. O(its points, and the pieces
/// halved).
fn near_points(curve: Curve, near: Rect, step: f32, depth: u32, out: &mut Vec<Vec2>) {
    let points: &[Vec2] = match &curve {
        Curve::Line(a, b) => &[*a, *b],
        Curve::Quadratic(a, c, b) => &[*a, *c, *b],
        Curve::Cubic(a, c1, c2, b) => &[*a, *c1, *c2, *b],
    };
    if out.len() >= NEAR_SAMPLE_CAP || points.iter().any(|p| !p.is_finite()) {
        return;
    }
    let (low, high) = points.iter().fold(
        (Vec2::splat(f32::INFINITY), Vec2::splat(f32::NEG_INFINITY)),
        |(l, h), p| (l.min(*p), h.max(*p)),
    );
    let far = near.max();
    if high.x < near.origin.x || high.y < near.origin.y || low.x > far.x || low.y > far.y {
        return;
    }
    let speed = curve.speed_bound();
    let fast = !speed.is_finite() || speed > NEAR_SPLIT * step;
    if fast && depth > 0 {
        let (a, b) = halves(curve);
        near_points(a, near, step, depth - 1, out);
        near_points(b, near, step, depth - 1, out);
        return;
    }
    if !speed.is_finite() {
        return;
    }
    let n = ((speed / step).ceil() as usize).clamp(1, NEAR_SAMPLE_CAP);
    for i in 0..=n {
        if out.len() >= NEAR_SAMPLE_CAP {
            return;
        }
        out.push(curve.point(i as f32 / n as f32));
    }
}

/// The boxes the inks of the paths `leaving` a node may lie in, no
/// further than `reach` from its box `own`: one a step along each, as wide
/// as its ink reaches (#421). At most [`NEAR_SAMPLE_CAP`] a path; and of
/// all whose centers lie within a step of each other the one box round
/// them, so where every path passes there are no more than there is room
/// for, however many paths there are.
pub(crate) fn boxes_along(leaving: &[Leaving], own: Rect, reach: f32) -> Vec<Rect> {
    let near = Rect::new(own.origin - reach, own.size + 2.0 * reach);
    let mut boxes: Vec<Rect> = Vec::new();
    let mut held: FxHashMap<(i32, i32, i32), usize> = FxHashMap::default();
    let mut points = Vec::new();
    for path in leaving {
        points.clear();
        let half = 0.5 * path.radius.max(NEAR_STEP);
        // By powers of two, so a thin path's is not as wide as a thick one's.
        let class = half.log2().floor();
        for curve in &path.curves {
            near_points(*curve, near, half, NEAR_DEPTH, &mut points);
        }
        for &p in &points {
            let (at, ink) = (
                (p / class.exp2()).floor(),
                Rect::new(p - half, Vec2::splat(2.0 * half)),
            );
            let k = *held
                .entry((class as i32, at.x as i32, at.y as i32))
                .or_insert(boxes.len());
            match boxes.get_mut(k) {
                Some(b) => *b = b.union(&ink),
                None => boxes.push(ink),
            }
        }
    }
    boxes
}

/// The least step [`boxes_along`] samples a path at: a path whose ink has
/// no radius is still boxed at this pitch.
pub(crate) const NEAR_STEP: f32 = 1.0;

/// Where the ray from `outline`'s center toward `toward` leaves it: on an
/// ellipse exactly; on a rounded rectangle, where it leaves the
/// rectangle, which the nearest-point search then takes onto a rounded
/// corner. Straight up when `toward` is the center or not a point. O(1).
pub(crate) fn ray_exit(outline: &Outline, toward: Vec2) -> Vec2 {
    let rect = outline.rect();
    let center = rect.center();
    let half = rect.size * 0.5;
    let d = toward - center;
    let d = if d.is_finite() && d.length_squared() > 0.0 {
        d
    } else {
        Vec2::new(0.0, -1.0)
    };
    match outline {
        Outline::Ellipse { .. } => {
            if half.x <= 0.0 || half.y <= 0.0 {
                return center;
            }
            let k = ((d.x / half.x).powi(2) + (d.y / half.y).powi(2)).sqrt();
            if k > 0.0 && k.is_finite() {
                center + d / k
            } else {
                center
            }
        }
        Outline::RoundedRect { .. } => {
            let along = |extent: f32, part: f32| {
                if part == 0.0 {
                    f32::INFINITY
                } else {
                    extent / part.abs()
                }
            };
            let t = along(half.x, d.x).min(along(half.y, d.y));
            if t.is_finite() {
                center + d * t
            } else {
                center
            }
        }
    }
}

/// How far a box of `size` reaches from its center along the unit
/// `normal`: half its extent in that direction. O(1).
pub(crate) fn reach(normal: Vec2, size: Vec2) -> f32 {
    normal.x.abs() * size.x * 0.5 + normal.y.abs() * size.y * 0.5
}

/// The hit shape of a node's body (ruling B7.1): its outline's ellipse,
/// or the rectangle — a rounded rectangle is hit over its whole
/// rectangle, as the node's area has always been. O(1).
pub(crate) fn node_shape(shape: Shape) -> NodeShape {
    match shape {
        Shape::Ellipse => NodeShape::Ellipse,
        Shape::Rectangle { .. } => NodeShape::Rectangle,
    }
}
