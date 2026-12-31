// SPDX-License-Identifier: MPL-2.0

//! Hit testing (#241 §6, ruling B7.1): the layers top-down — voices,
//! labels, connections, frames, sections — through each layer's glyph
//! BVH, then the visible nodes' bodies by their shape. Only a point
//! outside every node and every glyph is no hit.

use glam::Vec2;
use rustc_hash::FxHashMap;

use crate::arena::NodeId;
use crate::flow::{Rect, FILLER_SPAN};
use crate::gfx_structs::run::RunShape;
use crate::gfx_structs::shape::NodeShape;
use crate::projection::behind::Footprint;
use crate::projection::layers::{GlyphLayers, Layer};
use crate::projection::state::Owner;
use crate::projection::Projector;

/// What a point hits.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    /// The node whose element was hit: the node that owns it, or the node
    /// whose body holds the point.
    pub node: NodeId,
    /// The element hit: a section, ring, connector, link, cap or label —
    /// or the node itself, for its body.
    pub element: NodeId,
    /// The span of the glyph hit, when it has one: a filler glyph and a
    /// `content` text have none.
    pub span: Option<NodeId>,
    /// The glyph hit, by its index among the run's glyphs: a path run's
    /// placed glyphs, a box run's laid-out ones.
    pub glyph: Option<usize>,
}

/// The side of a cell of the body index, canvas units.
const CELL: f32 = 256.0;

/// A body spanning more cells than this is kept in a list of its own,
/// tried on every query, rather than in every cell it covers.
const MAX_CELLS: u64 = 64;

/// Where the visible nodes' bodies are, for the hit test: each node's
/// drawn rectangle and hit shape, in a grid of cells, so a query tries
/// only the bodies of one cell (and the few large ones). Kept by the
/// projector as nodes are measured: a node whose rectangle changes
/// leaves exactly its old cells and joins its new ones, and no other
/// node's entry is visited (ruling B7.1's approval).
#[derive(Debug, Default)]
pub(crate) struct BodyIndex {
    /// Each body's rectangle and shape, and whether it is large.
    bodies: FxHashMap<NodeId, (Rect, NodeShape, bool)>,
    /// The bodies in each cell.
    cells: FxHashMap<(i32, i32), RectTree<NodeId>>,
    /// The bodies too large for the cells.
    large: Vec<NodeId>,
    /// How many cell entries the index has added and removed: what the
    /// test that holds a move to its own cells reads. Test builds only.
    #[cfg(test)]
    pub(crate) cell_writes: usize,
    /// How many cells `within`, `any_within` and `meeting` (their shared
    /// `any_candidate`) have visited: what the test that holds a rubber band
    /// to its own cells reads. Test builds only.
    #[cfg(test)]
    pub(crate) within_cells: std::cell::Cell<usize>,
    /// How many bodies `within` and `any_within` (their shared
    /// `overlaps`) have tried against their rectangles. Test builds only.
    #[cfg(test)]
    pub(crate) within_tried: std::cell::Cell<usize>,
    /// How many bodies `meeting` has tried against its rectangle, in the
    /// cells' branch and the every-body branch alike: what the test that
    /// holds a blocked flower to its own neighborhood reads. Test builds
    /// only.
    #[cfg(test)]
    pub(crate) meeting_tried: std::cell::Cell<usize>,
}

#[cfg(test)]
thread_local! {
    /// Test counter: the steps [`RectTree::any_near`] has taken down a tree
    /// on this thread, one for each item whose branch it read and each end
    /// of one it came to.
    pub(crate) static RECTS_READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Items with a rectangle each, in a binary tree that says of every item
/// what holds its rectangle and those of all the items below it: a query
/// is told in one step that it is clear of a whole branch. Beside a pile
/// of nodes in one place it so tries next to none of them, whatever else
/// is in the cell (#420). The tree is a heap in a list — the items below
/// the one at `i` are at `2i + 1` and `2i + 2` — so an item joins at the
/// end and one that leaves is replaced by the last, and either changes
/// only the branch above it.
#[derive(Debug)]
pub(crate) struct RectTree<T> {
    items: Vec<Boxed<T>>,
}

/// One item of a [`RectTree`], with its bounds and its branch's.
#[derive(Debug)]
struct Boxed<T> {
    item: T,
    own: Bounds,
    /// What holds `own` and the bounds of every item below this one.
    branch: Bounds,
}

/// A rectangle, or the least one holding several, as its two corners,
/// which joining more to it does not round.
#[derive(Copy, Clone, Debug)]
struct Bounds {
    low: Vec2,
    high: Vec2,
}

impl Bounds {
    fn of(rect: Rect) -> Self {
        Bounds {
            low: rect.origin,
            high: rect.max(),
        }
    }

    fn join(self, other: Self) -> Self {
        Bounds {
            low: self.low.min(other.low),
            high: self.high.max(other.high),
        }
    }

    /// Whether these and `other` are apart by more than an `f32` could
    /// round away: `false` says only that what is in them must be tried,
    /// so an edge that touches is decided by what tries it, whichever way
    /// it reckons that.
    fn clear_of(self, other: Self) -> bool {
        let slack = (self.low.abs() + self.high.abs()) * (2.0 * f32::EPSILON);
        other.high.cmplt(self.low - slack).any() || other.low.cmpgt(self.high + slack).any()
    }
}

impl<T> Default for RectTree<T> {
    /// A tree of no item.
    fn default() -> Self {
        RectTree { items: Vec::new() }
    }
}

impl<T: Copy + PartialEq> RectTree<T> {
    /// Add `item` with its `rect`, which is finite. O(log items).
    pub(crate) fn add(&mut self, item: T, rect: Rect) {
        let own = Bounds::of(rect);
        self.items.push(Boxed {
            item,
            own,
            branch: own,
        });
        let mut at = self.items.len() - 1;
        while at > 0 {
            at = (at - 1) / 2;
            self.items[at].branch = self.items[at].branch.join(own);
        }
    }

    /// Take `item` out, when it is in. O(items) to find it, O(log items)
    /// to take it.
    pub(crate) fn remove(&mut self, item: T) {
        let Some(at) = self.items.iter().position(|i| i.item == item) else {
            return;
        };
        self.items.swap_remove(at);
        // The branches above where the last item was, and above the one
        // left, which the last now fills.
        for mut at in [self.items.len(), at] {
            loop {
                if at < self.items.len() {
                    self.items[at].branch = [2 * at + 1, 2 * at + 2]
                        .iter()
                        .filter_map(|&below| self.items.get(below))
                        .fold(self.items[at].own, |all, below| all.join(below.branch));
                }
                if at == 0 {
                    break;
                }
                at = (at - 1) / 2;
            }
        }
    }

    /// Whether no item is in. O(1).
    pub(crate) fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Every item, in no set order.
    fn iter(&self) -> impl Iterator<Item = T> + '_ {
        self.items.iter().map(|i| i.item)
    }

    /// Whether `f` takes any item whose rectangle `rect` meets, touches or
    /// is within rounding of, passed in no set order and none after the
    /// one it takes. O(the items passed, and for each the branch down to
    /// it).
    pub(crate) fn any_near(&self, rect: Rect, mut f: impl FnMut(T) -> bool) -> bool {
        self.any_below(0, Bounds::of(rect), &mut f)
    }

    /// [`Self::any_near`] of the item at `at` and those below it. As deep
    /// as the tree, which is balanced.
    fn any_below(&self, at: usize, rect: Bounds, f: &mut impl FnMut(T) -> bool) -> bool {
        #[cfg(test)]
        RECTS_READ.set(RECTS_READ.get() + 1);
        let Some(here) = self.items.get(at).filter(|here| !here.branch.clear_of(rect)) else {
            return false;
        };
        (!here.own.clear_of(rect) && f(here.item))
            || self.any_below(2 * at + 1, rect, f)
            || self.any_below(2 * at + 2, rect, f)
    }
}

/// The cell coordinate of `v`, clamped to the grid.
fn cell_of(v: f32) -> i32 {
    let c = (v / CELL).floor();
    if c.is_nan() {
        0
    } else {
        c.clamp(i32::MIN as f32, i32::MAX as f32) as i32
    }
}

/// The first and last cells `rect` covers, however many: `None` for a
/// rectangle that is not finite.
pub(crate) fn span(rect: Rect) -> Option<((i32, i32), (i32, i32))> {
    if !rect.origin.is_finite() || !rect.size.is_finite() {
        return None;
    }
    let (x0, y0) = (cell_of(rect.origin.x), cell_of(rect.origin.y));
    let (x1, y1) = (cell_of(rect.max().x), cell_of(rect.max().y));
    Some(((x0, y0), (x1, y1)))
}

/// How many cells the span from `(x0, y0)` to `(x1, y1)` holds: none
/// where it ends before it starts on either axis. An axis of the grid is
/// 2³² cells, so a span holds at most 2⁶⁴ of them: the count is exact for
/// every span but the whole grid's, which is one more than a `u64`
/// counts and is given as [`u64::MAX`]. No span, however large, overflows
/// it (#364). O(1).
pub(crate) fn cell_count((x0, y0): (i32, i32), (x1, y1): (i32, i32)) -> u64 {
    // Two `i32`s are less than 2³² apart, which an `i64` holds.
    let along = |from: i32, to: i32| (i64::from(to) - i64::from(from) + 1).max(0).unsigned_abs();
    along(x0, x1).saturating_mul(along(y0, y1))
}

/// Whether `rect` is a rectangle on the canvas: no part of it is no
/// number — its origin, its size, or its far corner, which an origin of
/// −∞ and a size of +∞ sum to — and its size is not negative, which a
/// [`Rect`]'s never is. One reaching ±∞ is a rectangle that far, as a
/// box grown past what an `f32` holds is ([`Rect::grown`] saturates). A
/// query of the body index that is no rectangle finds nothing, and is
/// not normalized into the rectangle its corners would span (#364).
/// O(1).
pub(crate) fn is_rectangle(rect: Rect) -> bool {
    !rect.origin.is_nan()
        && !rect.size.is_nan()
        && !rect.max().is_nan()
        && rect.size.x >= 0.0
        && rect.size.y >= 0.0
}

/// The cells `rect` covers, when they are few enough to list.
pub(crate) fn cells(rect: Rect) -> Option<((i32, i32), (i32, i32))> {
    span(rect).filter(|&(a, b)| cell_count(a, b) <= MAX_CELLS)
}

impl BodyIndex {
    /// Set `node`'s body: its old cells left, its new ones joined.
    /// O(the cells of the two rectangles).
    pub(crate) fn set(&mut self, node: NodeId, rect: Rect, shape: NodeShape) {
        self.remove(node);
        let large = match cells(rect) {
            Some(((x0, y0), (x1, y1))) => {
                for x in x0..=x1 {
                    for y in y0..=y1 {
                        self.cells.entry((x, y)).or_default().add(node, rect);
                        #[cfg(test)]
                        {
                            self.cell_writes += 1;
                        }
                    }
                }
                false
            }
            None => {
                self.large.push(node);
                true
            }
        };
        self.bodies.insert(node, (rect, shape, large));
    }

    /// `node`'s body: its rectangle and shape. O(1).
    pub(crate) fn get(&self, node: NodeId) -> Option<(Rect, NodeShape)> {
        self.bodies.get(&node).map(|&(rect, shape, _)| (rect, shape))
    }

    /// Take `node`'s body out. O(its cells, and the bodies sharing them).
    pub(crate) fn remove(&mut self, node: NodeId) {
        let Some((rect, _, large)) = self.bodies.remove(&node) else {
            return;
        };
        if large {
            self.large.retain(|&n| n != node);
            return;
        }
        if let Some(((x0, y0), (x1, y1))) = cells(rect) {
            for x in x0..=x1 {
                for y in y0..=y1 {
                    if let Some(cell) = self.cells.get_mut(&(x, y)) {
                        cell.remove(node);
                        #[cfg(test)]
                        {
                            self.cell_writes += 1;
                        }
                        if cell.is_empty() {
                            self.cells.remove(&(x, y));
                        }
                    }
                }
            }
        }
    }

    /// The smallest body holding `point` — the innermost, as the glyph
    /// BVH breaks ties — and on equal areas the least node id, so the
    /// answer does not depend on the order bodies were added. O(the
    /// bodies of the point's cell, and the large ones).
    pub(crate) fn at(&self, point: Vec2) -> Option<NodeId> {
        let cell = (cell_of(point.x), cell_of(point.y));
        let candidates = self
            .cells
            .get(&cell)
            .into_iter()
            .flat_map(RectTree::iter)
            .chain(self.large.iter().copied());
        let mut best: Option<(f32, NodeId)> = None;
        for node in candidates {
            let Some(&(rect, shape, _)) = self.bodies.get(&node) else {
                continue;
            };
            let min = rect.origin;
            let max = rect.max();
            if !(point.x >= min.x && point.y >= min.y && point.x <= max.x && point.y <= max.y) {
                continue;
            }
            if !shape.contains_local(point - min, max - min) {
                continue;
            }
            let area = rect.size.x * rect.size.y;
            let better = match best {
                None => true,
                Some((a, n)) => area < a || (area == a && node < n),
            };
            if better {
                best = Some((area, node));
            }
        }
        best.map(|(_, node)| node)
    }

    /// Every body that `rect` overlaps by its shape, in ascending node
    /// id. **Inclusive**: a body whose edge `rect` only touches is in,
    /// and a zero-area `rect` is a point query that finds every body
    /// holding the point ([`NodeShape::intersects_local_aabb`]); a body
    /// of zero area is never in, as it is never hit, and a `rect` that is
    /// no rectangle ([`is_rectangle`]) finds nothing. A query covering at
    /// most [`MAX_CELLS`] cells tries only the bodies of those cells it
    /// is not clear of, and the large ones; a larger one tries every body.
    /// O(the bodies tried), plus a sort of what is found.
    pub(crate) fn within(&self, rect: Rect) -> Vec<NodeId> {
        let mut found = Vec::new();
        self.each_candidate(rect, |node| found.push(node));
        found.sort_unstable();
        found.dedup();
        found.retain(|&node| self.overlaps(node, rect));
        found
    }

    /// Every body whose drawn **rectangle** `rect` meets, in ascending
    /// node id: their insides overlap, so a shared edge does not meet,
    /// and the outline shape is not consulted — what a layout keeps its
    /// nodes clear of. The bodies tried are [`Self::within`]'s. O(the
    /// bodies tried), plus a sort of them.
    pub(crate) fn meeting(&self, rect: Rect) -> Vec<NodeId> {
        let mut found = Vec::new();
        self.each_candidate(rect, |node| found.push(node));
        found.sort_unstable();
        found.dedup();
        found.retain(|node| {
            #[cfg(test)]
            self.meeting_tried.set(self.meeting_tried.get() + 1);
            self.bodies.get(node).is_some_and(|&(body, _, _)| {
                rect.origin.x < body.max().x
                    && body.origin.x < rect.max().x
                    && rect.origin.y < body.max().y
                    && body.origin.y < rect.max().y
            })
        });
        found
    }

    /// Whether `f` takes any body [`Self::within`] finds, each passed as
    /// it is found, in no set order, and none after the one it takes: a
    /// body in more than one of the cells tried may be passed once for
    /// each. For a caller that asks of one small box after another whether
    /// anything is over it (#332): under a pile of bodies the first
    /// answers, whatever its height (#420). O(the bodies tried).
    pub(crate) fn any_within(&self, rect: Rect, mut f: impl FnMut(NodeId) -> bool) -> bool {
        self.any_candidate(rect, |node| self.overlaps(node, rect) && f(node))
    }

    /// Every candidate ([`Self::any_candidate`]), passed to `f`.
    fn each_candidate(&self, rect: Rect, mut f: impl FnMut(NodeId)) {
        self.any_candidate(rect, |node| {
            f(node);
            false
        });
    }

    /// The bodies of `rect`'s cells whose rectangles it is not clear of
    /// ([`RectTree::any_near`]), and the large ones — or every body, for a
    /// `rect` spanning more than [`MAX_CELLS`] cells — passed to `f`, a
    /// body in more than one of those cells once for each, until `f` takes
    /// one: whether it did. A `rect` that is no rectangle
    /// ([`is_rectangle`]) has none.
    fn any_candidate(&self, rect: Rect, mut f: impl FnMut(NodeId) -> bool) -> bool {
        if !is_rectangle(rect) {
            return false;
        }
        match cells(rect) {
            Some(((x0, y0), (x1, y1))) => {
                if self.large.iter().copied().any(&mut f) {
                    return true;
                }
                for x in x0..=x1 {
                    for y in y0..=y1 {
                        #[cfg(test)]
                        self.within_cells.set(self.within_cells.get() + 1);
                        let cell = self.cells.get(&(x, y));
                        if cell.is_some_and(|cell| cell.any_near(rect, &mut f)) {
                            return true;
                        }
                    }
                }
                false
            }
            None => self.bodies.keys().copied().any(f),
        }
    }

    /// Whether `self` and `other` hold the same bodies — each rectangle,
    /// shape and cell — whatever order they were set in: what the oracle
    /// compares with a full projection's regions (#332). `Err` names the
    /// first difference. Test builds only.
    #[cfg(test)]
    pub(crate) fn same_as(&self, other: &BodyIndex) -> Result<(), String> {
        use crate::projection::behind::{bits, first_difference};
        let bodies = |b: &BodyIndex| {
            let mut v: Vec<_> = b
                .bodies
                .iter()
                .map(|(&n, &(r, shape, large))| (n, bits(r), shape == NodeShape::Ellipse, large))
                .collect();
            v.sort_unstable();
            v
        };
        let cells = |b: &BodyIndex| {
            let mut v: Vec<_> = b
                .cells
                .iter()
                .flat_map(|(&c, cell)| cell.iter().map(move |n| (c, n)))
                .chain(b.large.iter().map(|&n| ((i32::MIN, i32::MIN), n)))
                .collect();
            v.sort_unstable();
            v
        };
        first_difference(
            "bodies (node, rect bits, ellipse, large)",
            &bodies(self),
            &bodies(other),
        )?;
        first_difference("bodies' cells (cell, node)", &cells(self), &cells(other))
    }

    /// Whether `rect` overlaps `node`'s body by its shape, inclusively.
    fn overlaps(&self, node: NodeId, rect: Rect) -> bool {
        #[cfg(test)]
        self.within_tried.set(self.within_tried.get() + 1);
        self.bodies.get(&node).is_some_and(|&(body, shape, _)| {
            let min = body.origin;
            shape.intersects_local_aabb(rect.origin - min, rect.max() - min, body.max() - min)
        })
    }
}

impl Projector {
    /// The visible nodes whose bodies `rect`, on the canvas, overlaps:
    /// what a rubber-band selection covers. A body is the node's drawn
    /// rectangle (D5) shaped by its outline — the area [`Self::hit`]
    /// falls back to — and not its frame's rings, which are glyphs set
    /// outside the outline. Inclusive of edges, in ascending node id; see
    /// `BodyIndex::within` for the zero-area and zero-size cases. A `rect`
    /// with a part that is no number, or a negative size, covers nothing:
    /// it is not normalized. One reaching ±∞ covers what it reaches.
    /// Cost:
    /// the body index's cells under `rect`, or every body for a
    /// rectangle spanning more cells than the index lists per body.
    pub fn nodes_in(&self, rect: Rect) -> Vec<NodeId> {
        self.bodies.within(rect)
    }

    /// What `node` takes up on the canvas while visible: its drawn
    /// rectangle, and the region it hides paths by as the region index
    /// holds it (#339), never worked out a second time. O(1).
    pub fn footprint(&self, node: NodeId) -> Option<Footprint> {
        let (rect, _) = self.bodies.get(node)?;
        let (text, rings) = self.regions.get(node);
        Some(Footprint { rect, text, rings })
    }

    /// The visible nodes a part of whose [`Footprint`] `rect` may meet:
    /// the insides of `rect` and of the box round that part overlap, so a
    /// shared edge does not count, and the outline shape is not consulted
    /// — [`Footprint::meets`] and [`Footprint::crossed_by`] ask that. In
    /// ascending node id; a `rect` that is no rectangle meets none, as
    /// [`Self::nodes_in`]. Cost: three indexes' cells under `rect` — the
    /// drawn rectangles' and the two parts' of the regions — or every body
    /// for a rectangle spanning more cells than an index lists per body, as
    /// [`Self::nodes_in`], and a sort of what is found.
    pub fn footprints_meeting(&self, rect: Rect) -> Vec<NodeId> {
        let mut found = self.bodies.meeting(rect);
        found.extend(self.regions.meeting(rect));
        found.sort_unstable();
        found.dedup();
        found
    }

    /// The smallest visible node whose body holds `point` by its shape —
    /// what [`Self::hit`] falls back to, asked directly, so a path or a
    /// label drawn over a node does not stand in for it: the node a
    /// reparent or a connect lands on. Cost: a cell of the body index.
    pub fn node_at(&self, point: Vec2) -> Option<NodeId> {
        self.bodies.at(point)
    }

    /// What `point`, on the canvas, hits (#241 §6, ruling B7.1): the first
    /// layer, top-down, whose glyph BVH finds a glyph element there — a
    /// path run only where one of its glyphs is drawn — mapped back
    /// through the reverse map to its element and, through the run's
    /// glyph-to-span mapping, to its span; else the smallest visible
    /// node whose body holds the point by its shape; else nothing.
    ///
    /// `layers` is `&mut` because each layer's BVH memo is filled on the
    /// first query after a change. Cost: a BVH descent per layer tried,
    /// O(the glyphs of the run hit), and a cell of the body index.
    pub fn hit(&self, layers: &mut GlyphLayers, point: Vec2) -> Option<Hit> {
        for layer in Layer::HIT_ORDER {
            let Some(glyph) = layers.tree_mut(layer).descendant_at(point) else {
                continue;
            };
            let Some(Owner::Run { unit, slot }) = self.owners.get(&(layer, glyph)).copied() else {
                continue;
            };
            let Some(u) = self.units.get(&unit) else {
                continue;
            };
            let Some(s) = u.slots.get(slot) else {
                continue;
            };
            let element = s.element.unwrap_or(unit);
            let (index, span) = match s.written.as_ref() {
                Some(run) => glyph_and_span(run, point),
                None => (None, None),
            };
            return Some(Hit {
                node: u.node,
                element,
                span: span.and_then(|i| s.spans.get(i).copied()),
                glyph: index,
            });
        }
        self.bodies.at(point).map(|node| Hit {
            node,
            element: node,
            span: None,
            glyph: None,
        })
    }
}

/// The glyph of `run` under `point`, and the index of its span in the
/// run's flow: a path run's placed glyph whose box holds it, a box run's
/// laid-out glyph whose cell of its line holds it. A filler names no span.
fn glyph_and_span(
    run: &crate::gfx_structs::run::GlyphRunData,
    point: Vec2,
) -> (Option<usize>, Option<usize>) {
    match run.shaped() {
        RunShape::Path { run: shaped, placed } => {
            let Some(index) = run.placed_glyph_at(point, 0.0) else {
                return (None, None);
            };
            let span = placed
                .glyphs
                .get(index)
                .and_then(|g| shaped.glyphs.get(g.glyph as usize))
                .map(|m| m.span)
                .filter(|&s| s != FILLER_SPAN);
            (Some(index), span)
        }
        RunShape::Box(shaped) => {
            let local = point - run.origin();
            let mut index = 0;
            for line in shaped.buffer.layout_runs() {
                let top = line.line_top;
                let inside = local.y >= top && local.y <= top + line.line_height;
                for glyph in line.glyphs.iter() {
                    if inside && local.x >= glyph.x && local.x <= glyph.x + glyph.w {
                        let span = shaped
                            .glyph_spans
                            .get(index)
                            .map(|(s, _)| *s)
                            .filter(|&s| s != FILLER_SPAN);
                        return (Some(index), span);
                    }
                    index += 1;
                }
            }
            (None, None)
        }
    }
}
