// SPDX-License-Identifier: MPL-2.0

//! Which children's `auto` sides a sibling hides from their parent, and
//! the side each is entered by instead (#453, ruling B74.3).
//!
//! The ray between two centers picks an `auto` side for each line alone
//! (`geometry::side_toward`), and a wide, low box is met through its left
//! or right side for all but the steepest rays. In a row close below its
//! parent that sends the outer lines to their children's flanks, behind
//! the children that stand between. Such a child is entered by the side
//! that faces the row's side of the parent instead, and the siblings that
//! hide it with it, so the row is entered alike.
//!
//! They turn together or not at all. No line turns to run through a node
//! that it kept clear of, and the petals of a flower, which mirror each
//! other, keep their sides while their lines run clear.
//!
//! The end at the parent keeps the ray's side: a line that leaves by a
//! flank of the parent comes round over the row, clear of the children
//! before it.
//!
//! A child stays hidden as it goes farther out from its parent, and farther
//! along the row away from the middle: carried slowly through a row with no
//! other node near, it changes its side once.

use glam::Vec2;

use crate::arena::NodeId;
use crate::document::values::Anchor;
use crate::flow::Rect;
use crate::projection::behind::crosses;
use crate::projection::geometry::{opposite, path_through, side_point, side_toward, Samples, Sides};
use crate::projection::hit::BodyIndex;

/// Where a box stands seen from one side of the parent: how far out its
/// near edge and its middle lie, and its span along the side.
#[derive(Clone, Copy)]
struct Stand {
    near: f32,
    middle: f32,
    far: f32,
    lo: f32,
    hi: f32,
}

impl Stand {
    /// `rect` seen from `side`.
    fn of(rect: Rect, side: Anchor) -> Self {
        let (min, max) = (rect.origin, rect.max());
        let c = rect.center();
        match side {
            Anchor::Right => Self {
                near: min.x,
                middle: c.x,
                far: max.x,
                lo: min.y,
                hi: max.y,
            },
            Anchor::Left => Self {
                near: -max.x,
                middle: -c.x,
                far: -min.x,
                lo: min.y,
                hi: max.y,
            },
            Anchor::Bottom => Self {
                near: min.y,
                middle: c.y,
                far: max.y,
                lo: min.x,
                hi: max.x,
            },
            Anchor::Top | Anchor::Auto => Self {
                near: -max.y,
                middle: -c.y,
                far: -min.y,
                lo: min.x,
                hi: max.x,
            },
        }
    }

    /// The middle of its span along the side.
    fn along(&self) -> f32 {
        (self.lo + self.hi) * 0.5
    }
}

/// For each of `boxes`, whether one of `by` lies no farther than it on the
/// first axis, and nearer on the two others. O(n log n).
fn passed(boxes: &[[f32; 3]], by: &[[f32; 3]]) -> Vec<bool> {
    let sorted = |of: &[[f32; 3]]| {
        let mut order: Vec<usize> = (0..of.len()).collect();
        order.sort_by(|&a, &b| of[a][0].total_cmp(&of[b][0]));
        order
    };
    let mut depths: Vec<f32> = by.iter().map(|b| b[1]).collect();
    depths.sort_by(f32::total_cmp);
    // A Fenwick tree over the depths: the least of the last axis up to each.
    let mut least = vec![f32::INFINITY; by.len() + 1];
    let mut found = vec![false; boxes.len()];
    let mut coming = sorted(by).into_iter().peekable();
    for i in sorted(boxes) {
        let [at, depth, last] = boxes[i];
        while let Some(j) = coming.next_if(|&j| by[j][0] <= at) {
            let mut k = depths.partition_point(|&d| d < by[j][1]) + 1;
            while k < least.len() {
                least[k] = least[k].min(by[j][2]);
                k += k.isolate_lowest_one();
            }
        }
        let mut k = depths.partition_point(|&d| d < depth);
        while k > 0 {
            found[i] |= least[k] < last;
            k &= k - 1;
        }
    }
    found
}

/// For each of the boxes `children` of the box `parent`, the side a line
/// from the parent enters it by where a sibling hides the side the ray
/// between the centers says, `None` where the ray's side is free.
///
/// Of the children that lie wholly beyond a side of the parent, one that
/// the ray meets at a flank is hidden by a sibling that stands clear of it
/// between that flank and the side's middle line, in the same half or
/// straight before the parent, and whose near edge is nearer than the
/// child's middle: the line to the flank would come behind it. The child is
/// entered by the side that faces the parent's, and so is that sibling. One
/// farther along the row hides nothing, so children in a ring keep the side
/// that each turns to the parent.
///
/// A child that the ray joins to the parent straight across, by two sides
/// that face each other, may lie beyond two sides of it. It belongs to the
/// row here only where the sibling stands beside it, their depths
/// overlapping, or straight before the parent: a child far below a row is no
/// member of a column that the row's end would start.
///
/// `tried` says of a child how the lines to its new side and to the ray's
/// run, and is told which children turn with it. Those beyond one side of
/// the parent turn together or not at all, and so do those beyond the side
/// across from it where a line to either mirrors one to the other. None
/// turns where one would run through a node ([`Tried::blocked`]), nor, while
/// each runs clear as it is, where one leaves a side of the parent that sends
/// straight lines to both hands: the petals of a flower bend alike.
///
/// A sibling's place in the slice changes nothing. O(n log n) in the
/// children, and `tried` twice at most for each.
pub(crate) fn hidden_sides(
    parent: Rect,
    children: &[Rect],
    mut tried: impl FnMut(usize, Turn, &[bool]) -> Tried,
) -> Vec<Option<Anchor>> {
    let mut sides = vec![None; children.len()];
    let rays: Vec<[Anchor; 2]> = (children.iter())
        .map(|&child| {
            let ray = |own: Rect, other: Rect| side_toward(own, Anchor::Auto, other.center());
            [ray(parent, child), ray(child, parent)]
        })
        .collect();
    let straight = |i: usize| rays[i][1] == opposite(rays[i][0]);
    let rows = [Anchor::Top, Anchor::Bottom, Anchor::Right, Anchor::Left].map(|side| {
        let aslant = |i: usize| rays[i][1] != opposite(side);
        (side, Row::beyond(side, parent, children).turned(aslant, straight))
    });
    // Which sides of the parent lines leave straight across to either hand,
    // as the petals of a flower do: to a child wholly past its middle line.
    let hands = |side: Anchor| {
        let hand = |i: usize, sign: f32| {
            let (at, from) = (Stand::of(children[i], side), Stand::of(parent, side).along());
            rays[i][0] == side && straight(i) && (at.lo - from) * sign > 0.0 && (at.hi - from) * sign > 0.0
        };
        [1.0, -1.0].map(|sign| (0..children.len()).any(|i| hand(i, sign))) == [true; 2]
    };
    let mut flowers = vec![Anchor::Top, Anchor::Bottom, Anchor::Right, Anchor::Left];
    flowers.retain(|&side| hands(side));
    let petal = |i: usize| straight(i) && flowers.contains(&rays[i][0]);
    for across in rows.chunks(2) {
        // Every one is tried, so that what was looked at hangs on no order:
        // whether the way of one is blocked, one is hidden, one is a petal.
        let mut ways = [0, 1].map(|k| {
            let (side, row) = &across[k];
            let to = opposite(*side);
            let mut along = vec![false; children.len()];
            row.iter().for_each(|&i| along[i] = true);
            row.iter().fold([false; 3], |[blocked, hidden, bends], &i| {
                let way = tried(i, Turn { ray: rays[i], to }, &along);
                [blocked || way.blocked, hidden || way.hidden, bends || petal(i)]
            })
        });
        // Two straight lines that leave one side of the parent, one to
        // either hand, mirror each other.
        let leave = |k: usize| (across[k].1.iter().filter(|&&i| straight(i))).map(|&i| rays[i][0]);
        if leave(0).any(|side| leave(1).any(|other| other == side)) {
            ways = [[0, 1, 2].map(|i| ways[0][i] || ways[1][i]); 2];
        }
        for ((side, row), [blocked, hidden, bends]) in across.iter().zip(ways) {
            if !blocked && (hidden || !bends) {
                row.iter().for_each(|&i| sides[i] = Some(opposite(*side)));
            }
        }
    }
    sides
}

/// How the line to a child would turn from the sides of the ray, at the
/// parent and at the child, to enter the child by another.
#[derive(Clone, Copy)]
pub(crate) struct Turn {
    pub(crate) ray: [Anchor; 2],
    pub(crate) to: Anchor,
}

/// How much air a line that turns is to keep from a node that it passes:
/// what its neighbors on the parent's side may move it, and a little.
const AIR: f32 = 12.0;

/// The line from `parent` to `child` between the sides `ends`, as it would
/// be drawn alone: points along it.
fn alone(parent: Rect, child: Rect, ends: [Anchor; 2]) -> Vec<Vec2> {
    let [(from, out), (to, into)] = [side_point(parent, ends[0]), side_point(child, ends[1])];
    let lead = 24.0;
    let curves = path_through(
        (from, out, lead),
        (to, into, lead),
        &[],
        1.0,
        Sides::of(out, into),
    );
    let along = Samples::along(&curves, (from.distance(to) / 48.0).max(8.0), 0.0);
    let mut way: Vec<Vec2> = along.points(0..along.len()).collect();
    way.push(to);
    way
}

/// What a node is to a line that is tried alone.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Beside {
    /// A child of the parent that turns with the line's: the fan at the
    /// parent leads the line past it.
    Turning,
    /// Another child of the parent, which the fan moves lines away from: it
    /// needs no [`AIR`].
    Sibling,
    /// Any other node.
    Other,
}

/// How the line to a child runs, tried alone.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Tried {
    /// Turned, it runs through a sibling that stays, or comes within [`AIR`]
    /// of another node, that the line between the ray's sides does not run
    /// through.
    pub(crate) blocked: bool,
    /// Between the ray's sides, it runs through one or comes that near.
    pub(crate) hidden: bool,
}

/// How the line from `parent` to `child` runs by `turn`, its own two nodes
/// `ends` aside, `beside` saying what each other is to it; and the box round
/// both ways, which a body of `bodies` has to reach to change the answer.
/// O(the bodies along the two).
pub(crate) fn try_turn(
    bodies: &BodyIndex,
    ends: [NodeId; 2],
    [parent, child]: [Rect; 2],
    turn: Turn,
    beside: impl Fn(NodeId) -> Beside,
) -> (Tried, Rect) {
    let [ray, turned] = [turn.ray, [turn.ray[0], turn.to]].map(|ends| alone(parent, child, ends));
    let meets = |way: &[Vec2], node: NodeId, air: f32| {
        let body = bodies.get(node).map(|(rect, shape)| (rect.grown(air), shape));
        body.is_some_and(|body| way.windows(2).any(|s| crosses(s[0], s[1], body)))
    };
    let along = |way: &[Vec2], counts: &dyn Fn(NodeId, Beside) -> bool| {
        way.windows(2).any(|s| {
            bodies.any_within(box_round(s).grown(AIR), |node| {
                let what = beside(node);
                let air = if what == Beside::Other { AIR } else { 0.0 };
                !ends.contains(&node) && meets(s, node, air) && counts(node, what)
            })
        })
    };
    let tried = Tried {
        blocked: along(&turned, &|node, what| {
            what != Beside::Turning && !meets(&ray, node, 0.0)
        }),
        hidden: along(&ray, &|_, _| true),
    };
    let seen = box_round(&ray).union(&box_round(&turned));
    (tried, seen.grown(AIR))
}

/// The box round `points`, of which there is one at least.
fn box_round(points: &[Vec2]) -> Rect {
    let (min, max) = (points.iter()).fold((points[0], points[0]), |(min, max), &p| (min.min(p), max.max(p)));
    Rect {
        origin: min,
        size: max - min,
    }
}

/// The children wholly beyond one side of their parent.
struct Row {
    from: Stand,
    boxes: Vec<(usize, Stand)>,
}

impl Row {
    /// Those of `children` beyond `side` of `parent`, by their index.
    fn beyond(side: Anchor, parent: Rect, children: &[Rect]) -> Self {
        let (foot, normal) = side_point(parent, side);
        let edge = foot.dot(normal);
        let boxes = children.iter().map(|&c| Stand::of(c, side)).enumerate();
        Self {
            from: Stand::of(parent, side),
            boxes: boxes.filter(|(_, s)| s.near >= edge).collect(),
        }
    }

    /// Whether `s` stands straight before the parent's side.
    fn before(&self, s: &Stand) -> bool {
        s.hi > self.from.lo && s.lo < self.from.hi
    }

    /// Which of `aslant`, the children the ray meets at a flank, are to be
    /// entered by the facing side, as [`hidden_sides`] means it: those a
    /// sibling nearer the side's middle line hides, then those that hide one.
    /// `straight` are the children the ray joins to the parent by two sides
    /// that face each other.
    fn turned(&self, aslant: impl Fn(usize) -> bool, straight: impl Fn(usize) -> bool) -> Vec<usize> {
        let mut found = Vec::new();
        for half in [1.0, -1.0] {
            // Out from the middle line: a box's inner and outer edge.
            let edges = |s: &Stand| match half > 0.0 {
                true => (s.lo, s.hi),
                false => (-s.hi, -s.lo),
            };
            let outward = |s: &Stand| (s.along() - self.from.along()) * half >= 0.0;
            let row: Vec<&(usize, Stand)> = (self.boxes.iter())
                .filter(|(_, s)| outward(s) || self.before(s))
                .collect();
            let slanted: Vec<_> = row.iter().copied().filter(|(i, _)| aslant(*i)).collect();
            // Last, how far out one that hides reaches, and has to reach.
            let as_hider = |(_, s): &&(usize, Stand)| {
                let far = if self.before(s) { f32::INFINITY } else { s.far };
                [edges(s).1, s.near, -far]
            };
            let as_hidden = |(i, s): &&(usize, Stand)| {
                let reach = if straight(*i) { s.near } else { f32::NEG_INFINITY };
                [edges(s).0, s.middle, -reach]
            };
            let marked = |of: Vec<bool>| {
                slanted
                    .iter()
                    .copied()
                    .zip(of)
                    .filter(|(_, m)| *m)
                    .map(|(b, _)| b)
            };
            let by: Vec<_> = row.iter().map(as_hider).collect();
            let hidden: Vec<_> = marked(passed(&slanted.iter().map(as_hidden).collect::<Vec<_>>(), &by))
                .filter(|(_, s)| outward(s))
                .collect();
            // The other way round: those hidden, seen from one that hides.
            let back = |of: [f32; 3]| of.map(|v| -v);
            let by: Vec<_> = hidden.iter().map(|b| back(as_hidden(b))).collect();
            let hiders: Vec<_> = slanted.iter().map(|b| back(as_hider(b))).collect();
            let hiders = marked(passed(&hiders, &by));
            found.extend(hiders.chain(hidden.iter().copied()).map(|(i, _)| *i));
        }
        found
    }
}
