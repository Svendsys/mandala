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
//! The end at the parent keeps the ray's side: a line that leaves by a
//! flank of the parent comes round over the row, clear of the children
//! before it.
//!
//! A child stays hidden as it goes farther out from its parent, and farther
//! along the row away from the middle: carried slowly through a row, it
//! changes its side once.

use crate::document::values::Anchor;
use crate::flow::Rect;
use crate::projection::geometry::{opposite, side_point, side_toward};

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
/// A sibling's place in the slice changes nothing. O(n log n) in the
/// children.
pub(crate) fn hidden_sides(parent: Rect, children: &[Rect]) -> Vec<Option<Anchor>> {
    let mut sides = vec![None; children.len()];
    let rays: Vec<[Anchor; 2]> = (children.iter())
        .map(|&child| {
            let ray = |own: Rect, other: Rect| side_toward(own, Anchor::Auto, other.center());
            [ray(parent, child), ray(child, parent)]
        })
        .collect();
    for side in [Anchor::Top, Anchor::Right, Anchor::Bottom, Anchor::Left] {
        let facing = opposite(side);
        let aslant = |i: usize| rays[i][1] != facing;
        let straight = |i: usize| rays[i][1] == opposite(rays[i][0]);
        for i in Row::beyond(side, parent, children).turned(aslant, straight) {
            sides[i] = Some(facing);
        }
    }
    sides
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
