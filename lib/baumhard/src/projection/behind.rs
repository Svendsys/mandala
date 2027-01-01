// SPDX-License-Identifier: MPL-2.0

//! Nodes hide the paths behind them (#332): a node's contents take
//! priority over every connector and link that does not end at it.
//!
//! A glyph of a path's body or caps is left out of its run where its box
//! ([`glyph_ink`](crate::projection::stages::glyph_ink)) — its ink where
//! its ink was read, and otherwise its advance by the line height: a text
//! path's glyphs, and those of a path whose placement rescaled or filled
//! its run — grown by the path's own gap meets the **region** of a visible
//! node the path does not end at ([`Projector::region`]): what the node
//! draws, in two parts — the box round its sections' glyph cells, a
//! rectangle, and the box round its rings' inks, shaped by its outline —
//! not its drawn rectangle (the owner's answer on #334). So a path shown on
//! either side of a node stops at least one gap short of it, as it stops
//! one gap short of its own frames. A glyph is drawn whole or not at all,
//! never clipped. Its label is hidden whole where the box round its text
//! meets such a region (the owner's answer on #334), its own two nodes
//! sparing it as they spare its glyphs. What a far line draws at its ends
//! (#421), too long to follow or far by choice (#427), goes behind a node
//! as the line would: its trails' glyphs one by one, and the words past
//! each as a text, whole. A label drawn is text, which wins over its own
//! line: the path's glyphs within its gap of the box round the label's text, its body's and its
//! caps' alike, are left out too, and the path carries on past it (#340).
//! So a label at the path's end hides the cap under it (the owner's answer
//! on #345). A label hidden hides nothing of its path. The label and the
//! gap are both the path's own state, so a label moved, re-texted or
//! removed, or the path's gap changed, lays the path again and hides it
//! again.
//!
//! The labels of the lines beside it in its band, between the same two
//! sides of the same nodes, hide a path's glyphs as its own does (#443): a
//! line of the band whose label comes, goes or stands elsewhere hides again
//! the paths with a glyph where it was or where it is, found in the paths'
//! index as for a node.
//!
//! A line of words that repeats is not cut by a label (#443): it is laid
//! clear of its own and of those of the lines beside it, open between two
//! words as it is at a crossing
//! ([`Clearings`](crate::flow::Clearings)), so only a node leaves out
//! glyphs of its body. Its opening stays where a node hides the label:
//! nothing is laid here.
//!
//! A node hides a path only where it is drawn wherever the path is: at an
//! opacity above 0, in a zoom window that holds the path's
//! ([`drawn_wherever`](crate::projection::behind::drawn_wherever); the
//! owner's answer on #334). Zoom windows are
//! evaluated when drawing (§12.4) and a run's glyphs share one window, so
//! a glyph cannot be hidden only while the node shows, and a gap with
//! nothing over it reads as a break in the path. A path whose two nodes
//! lie inside a third node's ringed region is hidden whole.
//!
//! Hiding is a view decision: the document keeps the path, the
//! projection keeps every glyph as laid (`LineState::laid`), and a glyph
//! comes back when the node moves off it.
//!
//! # What runs again
//!
//! Two indices on the body index's grid keep this proportional to what
//! moved: every visible node's region
//! ([`Regions`](crate::projection::behind::Regions), a [`BodyIndex`] for
//! each part), and where each drawn path's glyphs and label are
//! ([`PathCells`](crate::projection::behind::PathCells)). A path's hide
//! stage, run once every path is laid and every ring and section placed,
//! tries each of its glyphs, and its label's text, against the regions in
//! their cells until one hides it. Each node whose region may have moved —
//! its geometry or reach marked, a section of it placed elsewhere or
//! dropped, its opacity gone to or from 0 — has its region found again; if
//! it changed, it is set again in the region index, and the paths with a
//! glyph or a label where its old region was, or where its new one is, are
//! found in the paths' index, in the cells those regions cover, and hidden
//! again. So are those a node's region covers when its zoom window
//! changes. A path laid again is hidden again.
//!
//! So no path keeps which nodes it met. Nodes linked and labeled in one
//! place, as an imported map not yet laid out has them, all meet each
//! other's paths, and a record of each meeting grew with their number
//! squared (#420); the two indices hold each region and each path once per
//! cell it is in, however many share it.
//!
//! A path is hidden again **whole**: the paths a moved node meets are the
//! unit of work, not the glyphs near it. So each frame of a drag across a
//! long edge tries and indexes every glyph of that edge, and its label,
//! again — O(the edge's length), not O(the glyphs under the node).

use glam::Vec2;
use rustc_hash::FxHashMap;

use crate::arena::NodeId;
use crate::document::values::{Shape, ZoomWindow};
use crate::flow::{PlacedRun, Rect};
use crate::gfx_structs::run::{GlyphRunData, RunShape};
use crate::gfx_structs::shape::NodeShape;
use crate::projection::geometry::node_shape;
use crate::projection::hit::{cell_count, cells, span, BodyIndex, RectTree};
use crate::projection::stages::{gap_and_size, glyph_ink, run_data};
use crate::projection::state::{BandLabel, UnitBody, LINE_SLOTS, TRAIL_SLOTS, VOICE_SLOTS};
use crate::projection::Projector;

/// A grid cell, as the body index numbers them.
pub(crate) type Cell = (i32, i32);

/// Where each drawn connector's and link's glyphs and label are
/// (#332): the cells of the body index's grid that its glyphs' boxes,
/// grown by its gap, and its label's text box, not grown, cover, and in
/// each cell the box round those of them there. A path is set whole each
/// time it is hidden again, and a node's region finds it through the
/// cells the region covers.
///
/// Each cell's entry names its place in its path's list, and each place
/// in a path's list names its entry's index in the cell — the dependency
/// index's shape (`DepIndex`) — so a path leaves a cell in O(1) however
/// many paths share it, as every path leaving one hub does.
#[derive(Debug, Default)]
pub(crate) struct PathCells {
    /// Each path's cells, each with its entry's index in that cell's list.
    of: FxHashMap<NodeId, Vec<(Cell, u32)>>,
    /// The paths with a glyph in each cell: each path, the box round its
    /// glyphs there, and the entry's place in the path's list.
    cells: FxHashMap<Cell, Vec<(NodeId, Rect, u32)>>,
    /// The paths with a glyph too large for the cells, each with the box
    /// round those glyphs: tried by every query.
    large: FxHashMap<NodeId, Rect>,
    /// How many cells `each_meeting` has visited, its query's own walked
    /// or the occupied ones scanned: what the test that holds a region
    /// past the cells to the occupied cells reads. Test builds only.
    #[cfg(test)]
    pub(crate) meeting_cells: std::cell::Cell<usize>,
}

/// Whether `a` and `b` meet, edges included.
pub(crate) fn meet(a: &Rect, b: &Rect) -> bool {
    a.origin.x <= b.max().x && b.origin.x <= a.max().x && a.origin.y <= b.max().y && b.origin.y <= a.max().y
}

impl PathCells {
    /// Set where `path`'s glyphs are: `boxes`, each a glyph's box grown by
    /// the path's gap, or its label's text box. One reaching ±∞ — a
    /// glyph's grown past what an `f32` holds, which `Rect::grown`
    /// saturates (#364) — is kept apart, as any box past the cells is.
    ///
    /// Relies on every box being a rectangle ([`hit::is_rectangle`]): a
    /// glyph's ink and a label's text box are finite (the flow and the
    /// projection fuzz both hold it), and `Rect::grown` of a rectangle is
    /// a rectangle for every gap. A box with a part that is no number
    /// would replace or poison the unions below, by the order it comes in.
    /// O(its old and new cells).
    ///
    /// [`hit::is_rectangle`]: crate::projection::hit::is_rectangle
    pub(crate) fn set(&mut self, path: NodeId, boxes: &[Rect]) {
        self.remove(path);
        let mut here: FxHashMap<Cell, Rect> = FxHashMap::default();
        for b in boxes {
            match cells(*b) {
                Some(((x0, y0), (x1, y1))) => {
                    for x in x0..=x1 {
                        for y in y0..=y1 {
                            here.entry((x, y)).and_modify(|r| *r = r.union(b)).or_insert(*b);
                        }
                    }
                }
                None => {
                    self.large
                        .entry(path)
                        .and_modify(|r| *r = r.union(b))
                        .or_insert(*b);
                }
            }
        }
        let mut of = Vec::with_capacity(here.len());
        for (cell, rect) in here {
            let list = self.cells.entry(cell).or_default();
            of.push((cell, list.len() as u32));
            list.push((path, rect, (of.len() - 1) as u32));
        }
        if !of.is_empty() {
            self.of.insert(path, of);
        }
    }

    /// Take `path` out: its entry swapped out of each of its cells, the
    /// entry that takes its place pointed at its new index. O(its cells).
    pub(crate) fn remove(&mut self, path: NodeId) {
        self.large.remove(&path);
        for (cell, at) in self.of.remove(&path).into_iter().flatten() {
            let Some(list) = self.cells.get_mut(&cell) else {
                continue;
            };
            let at = at as usize;
            list.swap_remove(at);
            if let Some(&(moved, _, place)) = list.get(at) {
                if let Some(entry) = self.of.get_mut(&moved).and_then(|o| o.get_mut(place as usize)) {
                    entry.1 = at as u32;
                }
            }
            if list.is_empty() {
                self.cells.remove(&cell);
            }
        }
    }

    /// Each path with glyphs whose box, in one of the cells, any of `rects`
    /// meets, passed to `f` — once for each such cell, or twice. A
    /// rectangle's own cells are walked when they are no more than the
    /// cells that hold a path, and those are scanned otherwise. The rectangles are asked
    /// together, so that an edit that moves a pile of nodes, as moving the
    /// parent they all hang from does, asks a path under them once a cell
    /// and not once for each (#420). O(the cells walked or scanned, their
    /// entries, and the rectangles an entry is tried against, none after
    /// the first it meets).
    pub(crate) fn each_meeting(&self, rects: &[Rect], mut f: impl FnMut(NodeId)) {
        for (&path, b) in &self.large {
            if rects.iter().any(|rect| meet(b, rect)) {
                f(path);
            }
        }
        // The rectangles in each cell that holds a path, and those with
        // more cells than hold one.
        let mut here: FxHashMap<Cell, RectTree<Rect>> = FxHashMap::default();
        let mut wide: RectTree<Rect> = RectTree::default();
        for &rect in rects {
            match span(rect) {
                Some(((x0, y0), (x1, y1))) if cell_count((x0, y0), (x1, y1)) <= self.cells.len() as u64 => {
                    for x in x0..=x1 {
                        for y in y0..=y1 {
                            #[cfg(test)]
                            self.meeting_cells.set(self.meeting_cells.get() + 1);
                            if self.cells.contains_key(&(x, y)) {
                                here.entry((x, y)).or_default().add(rect, rect);
                            }
                        }
                    }
                }
                Some(_) => wide.add(rect, rect),
                None => {}
            }
        }
        let mut each = |cell: &Cell, rects: &RectTree<Rect>| {
            for (path, b, _) in self.cells.get(cell).into_iter().flatten() {
                if rects.any_near(*b, |rect| meet(b, &rect)) {
                    f(*path);
                }
            }
        };
        for (cell, rects) in &here {
            each(cell, rects);
        }
        if !wide.is_empty() {
            for cell in self.cells.keys() {
                #[cfg(test)]
                self.meeting_cells.set(self.meeting_cells.get() + 1);
                each(cell, &wide);
            }
        }
    }

    /// Whether `self` and `other` hold the same paths in the same cells,
    /// each with the same box, whatever order they were set in: what the
    /// oracle compares with a full projection's. `Err` names the first
    /// difference. Test builds only.
    #[cfg(test)]
    pub(crate) fn same_as(&self, other: &PathCells) -> Result<(), String> {
        fn sets(p: &PathCells) -> Vec<(NodeId, Cell, [u32; 4])> {
            let mut out: Vec<_> = p
                .cells
                .iter()
                .flat_map(|(&cell, list)| list.iter().map(move |&(path, r, _)| (path, cell, bits(r))))
                .collect();
            out.sort_unstable();
            out
        }
        let large = |p: &PathCells| {
            let mut v: Vec<_> = p.large.iter().map(|(&path, &r)| (path, bits(r))).collect();
            v.sort_unstable();
            v
        };
        first_difference("cells (path, cell, box bits)", &sets(self), &sets(other))?;
        first_difference("large paths (path, box bits)", &large(self), &large(other))?;
        for (path, of) in &self.of {
            for (k, &(cell, at)) in of.iter().enumerate() {
                let entry = self.cells.get(&cell).and_then(|l| l.get(at as usize));
                if entry.map(|e| (e.0, e.2)) != Some((*path, k as u32)) {
                    return Err(format!("{path:?}'s entry {k} in {cell:?} points at {entry:?}"));
                }
            }
        }
        Ok(())
    }
}

/// `Ok` when `kept` and `full`, two sorted lists of what an index holds,
/// are equal; else `Err` naming `what` and the first entry they differ at,
/// as each holds it there. Test builds only.
#[cfg(test)]
pub(crate) fn first_difference<T: PartialEq + std::fmt::Debug>(
    what: &str,
    kept: &[T],
    full: &[T],
) -> Result<(), String> {
    if kept == full {
        return Ok(());
    }
    let at = kept
        .iter()
        .zip(full)
        .position(|(a, b)| a != b)
        .unwrap_or(kept.len().min(full.len()));
    Err(format!(
        "{what} differ first at entry {at}: kept {:?}, in full {:?} ({} kept, {} in full)",
        kept.get(at),
        full.get(at),
        kept.len(),
        full.len()
    ))
}

/// A rectangle's four floats, by their bits: what the oracle's set
/// comparisons order and compare. Test builds only.
#[cfg(test)]
pub(crate) fn bits(r: Rect) -> [u32; 4] {
    [
        r.origin.x.to_bits(),
        r.origin.y.to_bits(),
        r.size.x.to_bits(),
        r.size.y.to_bits(),
    ]
}

/// A node's region (#332), in its two parts: the box round its text, a
/// rectangle, and the box round its rings' inks with the shape of its
/// outline, which they run round. Either is `None` where the node draws
/// none of it, or none of any area.
pub(crate) type Region = (Option<Rect>, Option<(Rect, NodeShape)>);

/// What a drawn node takes up on the canvas: its drawn rectangle and its
/// region (`Region`) — the box round its text, and the box round its
/// rings' inks shaped by its outline, which run outside the rectangle.
/// What a layout keeps its nodes clear of (#339), by the same region a
/// node hides paths by. A node at an opacity of 0 has only its rectangle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Footprint {
    /// The drawn rectangle.
    pub rect: Rect,
    /// The region's text part.
    pub text: Option<Rect>,
    /// The region's rings part.
    pub rings: Option<(Rect, NodeShape)>,
}

impl From<Rect> for Footprint {
    /// A node of which only the rectangle is drawn.
    fn from(rect: Rect) -> Self {
        Footprint {
            rect,
            text: None,
            rings: None,
        }
    }
}

impl Footprint {
    /// It with the inks of its rings in the box `rings`, round a node of the
    /// outline `outline`. O(1).
    pub fn with_rings(self, rings: Rect, outline: Shape) -> Self {
        let rings = Some((rings, node_shape(outline)));
        Footprint { rings, ..self }
    }

    /// Its parts, each a box and the shape that fills it.
    fn parts(&self) -> impl Iterator<Item = (Rect, NodeShape)> {
        let text = self.text.map(|text| (text, NodeShape::Rectangle));
        [Some((self.rect, NodeShape::Rectangle)), text, self.rings]
            .into_iter()
            .flatten()
    }

    /// The box round all of it. O(1).
    pub fn bounds(&self) -> Rect {
        self.parts().fold(self.rect, |all, (part, _)| all.union(&part))
    }

    /// It where its rectangle's origin is `origin`, every part moved as
    /// far as the rectangle. O(1).
    pub fn at(&self, origin: Vec2) -> Footprint {
        let by = origin - self.rect.origin;
        let moved = |part: Rect| Rect::new(part.origin + by, part.size);
        Footprint {
            rect: Rect::new(origin, self.rect.size),
            text: self.text.map(moved),
            rings: self.rings.map(|(rings, shape)| (moved(rings), shape)),
        }
    }

    /// How far it reaches past its rectangle: left and up, then right and
    /// down, each at least 0. O(1).
    pub fn overhang(&self) -> (Vec2, Vec2) {
        let all = self.bounds();
        (self.rect.origin - all.origin, all.max() - self.rect.max())
    }

    /// Whether the insides of the two meet, part by part: a shared edge
    /// does not count. The empty corners of an ellipse's rings are no part
    /// of it. Two ellipses are told apart by the box round either against
    /// the shape of the other, so two that are clear only by both their
    /// curves count as meeting. Symmetric. O(1).
    pub fn meets(&self, other: &Footprint) -> bool {
        self.parts().any(|a| {
            other
                .parts()
                .any(|b| boxes_meet(a.0, b.0) && fills(a, b.0) && fills(b, a.0))
        })
    }

    /// Whether the segment from `a` to `b` passes through the inside of any
    /// part: touching an edge or a corner does not count. O(1).
    pub fn crossed_by(&self, a: Vec2, b: Vec2) -> bool {
        self.parts().any(|part| crosses(a, b, part))
    }
}

/// Whether the insides of two boxes meet. O(1).
fn boxes_meet(a: Rect, b: Rect) -> bool {
    a.origin.x < b.max().x && b.origin.x < a.max().x && a.origin.y < b.max().y && b.origin.y < a.max().y
}

/// Whether `shape`, filling `within`, meets the box `rect`: what the hiding
/// asks of a region and a glyph's box. O(1).
fn fills((within, shape): (Rect, NodeShape), rect: Rect) -> bool {
    let min = within.origin;
    shape == NodeShape::Rectangle
        || shape.intersects_local_aabb(rect.origin - min, rect.max() - min, within.size)
}

/// Whether the segment from `a` to `b` passes through the inside of
/// `shape`, filling `within`. O(1).
pub(crate) fn crosses(a: Vec2, b: Vec2, (within, shape): (Rect, NodeShape)) -> bool {
    match shape {
        NodeShape::Rectangle => crosses_box(a, b, &within),
        NodeShape::Ellipse => crosses_ellipse(a, b, &within),
    }
}

/// Whether the segment from `a` to `b` passes through the inside of
/// `rect`: touching its edge or corner does not count. O(1).
fn crosses_box(a: Vec2, b: Vec2, rect: &Rect) -> bool {
    let d = b - a;
    let (mut t0, mut t1) = (0.0_f32, 1.0_f32);
    for (p, dp, lo, hi) in [
        (a.x, d.x, rect.origin.x, rect.max().x),
        (a.y, d.y, rect.origin.y, rect.max().y),
    ] {
        if dp == 0.0 {
            if !(lo < p && p < hi) {
                return false;
            }
            continue;
        }
        let (u, v) = ((lo - p) / dp, (hi - p) / dp);
        t0 = t0.max(u.min(v));
        t1 = t1.min(u.max(v));
    }
    t0 < t1
}

/// Whether the segment from `a` to `b` passes through the inside of the
/// ellipse that fills `rect`: whether its nearest point to the center, the
/// ellipse drawn as the unit circle, is inside. O(1).
fn crosses_ellipse(a: Vec2, b: Vec2, rect: &Rect) -> bool {
    let radii = rect.size / 2.0;
    let from = (a - rect.center()) / radii;
    let along = (b - a) / radii;
    let square = along.length_squared();
    let t = if square > 0.0 {
        (-from.dot(along) / square).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (from + along * t).length_squared() < 1.0
}

/// The region of every visible node drawn at an opacity above 0, each part
/// in a body index of its own: the text part as a rectangle, the rings part
/// by the node's outline — so the corners of an ellipse's text, outside the ellipse, hide as the rest
/// of its text does, and the empty corners of its rings' box do not.
#[derive(Debug, Default)]
pub(crate) struct Regions {
    /// Each node's text part.
    text: BodyIndex,
    /// Each node's rings part.
    rings: BodyIndex,
}

impl Regions {
    /// `node`'s region as the index holds it. O(1).
    pub(crate) fn get(&self, node: NodeId) -> Region {
        (self.text.get(node).map(|(r, _)| r), self.rings.get(node))
    }

    /// Set `node`'s region: each part set, or taken out where it is
    /// `None`. O(the cells of the old and new parts).
    pub(crate) fn set(&mut self, node: NodeId, (text, rings): Region) {
        match text {
            Some(rect) => self.text.set(node, rect, NodeShape::Rectangle),
            None => self.text.remove(node),
        }
        match rings {
            Some((rect, shape)) => self.rings.set(node, rect, shape),
            None => self.rings.remove(node),
        }
    }

    /// Whether `f` takes any node with a part of its region `rect`
    /// overlaps by that part's shape, each passed as it is found and none
    /// after the one it takes ([`BodyIndex::any_within`]). O(the bodies
    /// tried in both parts).
    pub(crate) fn any_within(&self, rect: Rect, mut f: impl FnMut(NodeId) -> bool) -> bool {
        self.text.any_within(rect, &mut f) || self.rings.any_within(rect, f)
    }

    /// The nodes the box round either part of whose region `rect` meets,
    /// insides overlapping, the shape not consulted, in no set order and
    /// each at most twice ([`BodyIndex::meeting`]). O(the bodies tried in
    /// both parts), plus a sort of each part's.
    pub(crate) fn meeting(&self, rect: Rect) -> impl Iterator<Item = NodeId> {
        self.text
            .meeting(rect)
            .into_iter()
            .chain(self.rings.meeting(rect))
    }

    /// How many regions have been tried against a glyph's or a label's
    /// box, and none kept of the count: what the tests of a pile of nodes
    /// read (#420). Test builds only.
    #[cfg(test)]
    pub(crate) fn take_tried(&self) -> usize {
        self.text.within_tried.take() + self.rings.within_tried.take()
    }

    /// Whether `self` and `other` hold the same regions, part by part:
    /// what the oracle compares with a full projection's. `Err` names the
    /// part and the first entry they differ at. Test builds only.
    #[cfg(test)]
    pub(crate) fn same_as(&self, other: &Regions) -> Result<(), String> {
        self.text
            .same_as(&other.text)
            .map_err(|d| format!("text part: {d}"))?;
        self.rings
            .same_as(&other.rings)
            .map_err(|d| format!("rings part: {d}"))
    }
}

impl Projector {
    /// The region `node` hides paths' glyphs by (#332), in its two parts:
    /// the box round its sections' text, each glyph's cell, as a rectangle;
    /// and the box round its rings' inks, shaped by its outline, which the
    /// rings run round. A part the node draws nothing of, or nothing of any
    /// area, is `None`, as both are of a node at an opacity of 0; a node
    /// with neither hides nothing. O(its units).
    pub(crate) fn region(&self, node: NodeId) -> Region {
        let Some(n) = self.nodes.get(&node).filter(|n| n.opacity > 0.0) else {
            return (None, None);
        };
        let (mut text, mut inks): (Option<Rect>, Option<Rect>) = (None, None);
        let join = |a: Option<Rect>, b: Option<Rect>| match (a, b) {
            (Some(a), Some(b)) => Some(a.union(&b)),
            (a, b) => a.or(b),
        };
        for u in &n.units {
            match self.units.get(u).map(|u| &u.body) {
                Some(UnitBody::Ring(ring)) => inks = join(inks, ring.ink),
                Some(UnitBody::Section(section)) => text = join(text, section.drawn),
                _ => {}
            }
        }
        let some = |r: Option<Rect>| r.filter(|r| r.size.x > 0.0 && r.size.y > 0.0);
        (some(text), some(inks).map(|r| (r, node_shape(n.shape))))
    }

    /// Phase D for an element whose region may have moved — a node whose
    /// geometry or reach was marked, or one a section of which was placed
    /// elsewhere or dropped — or, `anew`, for a node that hides other paths
    /// where it is, its zoom window changed or its opacity gone to or from
    /// 0: its region set again in the region index if it changed, and the
    /// paths with a glyph or a label where the old one was or the new one
    /// is, added to `rects`, are to be hidden again where the region changed
    /// or `anew` asks it: phase D finds them for every such element at once
    /// ([`PathCells::each_meeting`]). A node no longer visible, or one that
    /// now draws nothing, leaves the index; an element that is no node was
    /// never in it.
    /// O(its units, and the cells of both regions).
    pub(crate) fn rehide(&mut self, id: NodeId, anew: bool, rects: &mut Vec<Rect>) {
        let (was, region) = (self.regions.get(id), self.region(id));
        let mut add = |(text, rings): Region| rects.extend(text.into_iter().chain(rings.map(|(r, _)| r)));
        if was != region {
            add(was);
            self.regions.set(id, region);
        } else if !anew {
            return;
        }
        add(region);
    }

    /// Phase D for a drawn connector or link: its body's and caps'
    /// runs as laid, less every glyph whose box, grown by the path's gap,
    /// meets the region of a node it does not end at that is drawn wherever
    /// the path is — at an opacity above 0, in a zoom window that holds the
    /// path's ([`drawn_wherever`]) — and its label as laid, left out whole
    /// where the box round its text meets such a region. A label drawn is
    /// text, which wins over the line: the path's own glyphs whose boxes,
    /// grown by its gap, meet the box round the label's text are left out
    /// too (#340), a cap's as its body's, so the path stops one gap short
    /// of its label on each side; a label hidden hides nothing of its
    /// path. The body of a line of words laid clear of the labels
    /// (`LineState::opens`) loses glyphs to nodes alone. Sets where its
    /// glyphs and its label are, drawn or not, by which a node that
    /// changes finds it again ([`Self::rehide`]), and records no reads. A
    /// path not drawn has nothing hidden, and leaves
    /// the paths' index. Every path laid again is hidden again, so `id` is
    /// noted as one whose curve the update may have moved
    /// ([`Projector::geometry_moved`]). A far line (#421) has
    /// its trails' glyphs left out the same way, and its words and its
    /// label at each end whole.
    ///
    /// Cost: O(its glyphs and its label's, and the regions tried in each
    /// glyph's cells and its label's, none after one that hides it).
    pub(crate) fn hide(&mut self, id: NodeId) {
        self.moved.insert(id);
        let Some(UnitBody::Line(line)) = self.units.get(&id).map(|u| &u.body) else {
            return;
        };
        let Some((from, to)) = line.ends.filter(|_| line.drawn) else {
            self.unhide(id);
            return;
        };
        // Of a far line, its runs are its voices', in the slots after
        // its own (#421).
        let (laid, first) = match &line.far {
            Some(far) => (far.laid.to_vec(), LINE_SLOTS.len()),
            None => (line.laid.to_vec(), 0),
        };
        let gap = gap_and_size(line).0.max(0.0);
        let mut boxes = Vec::new();
        // Whether `rect`, of a run in `zoom`, meets the region of a node the
        // path does not end at that is drawn wherever the run is.
        let behind = |rect: Rect, zoom: Option<ZoomWindow>| {
            self.regions.any_within(rect, |node| {
                node != from
                    && node != to
                    && self
                        .nodes
                        .get(&node)
                        .is_some_and(|n| drawn_wherever(n.zoom, zoom))
            })
        };
        // Its texts first: the box round each, hidden whole where it meets
        // a node's region (the owner's answer on #334). Its label drawn is
        // what the path's own glyphs keep their gap from (#340), a far
        // line's one at each voice; its voices' words begin where their
        // trails end, clear of them.
        let mut hidden = [false; VOICE_SLOTS.len() + TRAIL_SLOTS.len()];
        let mut own_labels = [None; 2];
        for (k, run) in laid.iter().enumerate() {
            let Some(run) = run else {
                continue;
            };
            let words = line.far.is_some() && (k == 0 || k == 2);
            let text = match run.shaped() {
                RunShape::Box(label) => label
                    .text_box()
                    .map(|text| Rect::new(run.origin() + text.origin, text.size)),
                RunShape::Path { run: shaped, placed } if words => {
                    let glyphs = placed.glyphs.iter().filter_map(|g| glyph_ink(shaped, g));
                    glyphs.reduce(|a, b| a.union(&b))
                }
                RunShape::Path { .. } => continue,
            };
            let Some(text) = text else {
                continue;
            };
            hidden[k] = behind(text, run.zoom());
            boxes.push(text);
            if !words && !hidden[k] {
                own_labels[k / 3] = Some(text);
            }
        }
        // The labels of the lines beside it in its band, drawn over it as its
        // own is, each with whether it hides what it meets: one that a node
        // hides, or that is not drawn wherever the path is, hides nothing
        // (#443). A node that comes to one finds the path by it.
        let zoom = laid.iter().flatten().next().and_then(GlyphRunData::zoom);
        let beside = line
            .tags
            .iter()
            .filter(|tag| tag.line != id && line.far.is_none());
        let mates: Vec<(Rect, bool)> = beside
            .filter_map(|tag| self.band_label(tag.line))
            .map(|BandLabel { text, zoom: own, .. }| (text, drawn_wherever(own, zoom) && !behind(text, own)))
            .collect();
        let mut met = vec![false; mates.len()];
        // What each slot held: a run whose glyphs left out are the same as
        // before keeps its placed `Arc`, as `settle` keeps it, so it is
        // written nothing.
        let slots = self.units.get(&id).map_or(&[][..], |u| &u.slots);
        let before = |k: usize| slots.get(first + k).and_then(|s| s.want.as_ref());
        let far = line.far.is_some();
        // Its words are laid clear of every label already.
        let opens = !far && line.opens();
        let shown_of = |(k, run): (usize, Option<GlyphRunData>)| {
            let run = run?;
            let (shaped, placed) = match run.shaped() {
                RunShape::Path { run: shaped, placed } if !(far && k < VOICE_SLOTS.len()) => (shaped, placed),
                _ => return (!hidden[k]).then_some(run),
            };
            let mut shown = Vec::with_capacity(placed.glyphs.len());
            for g in &placed.glyphs {
                let Some(ink) = glyph_ink(shaped, g) else {
                    shown.push(*g);
                    continue;
                };
                let grown = ink.grown(gap);
                boxes.push(grown);
                let by_node = behind(grown, run.zoom());
                if opens && k == 0 {
                    if !by_node {
                        shown.push(*g);
                    }
                    continue;
                }
                let by_label = own_labels.iter().flatten().any(|text| meet(&grown, text));
                let mut by_mate = false;
                for ((text, hides), met) in mates.iter().zip(&mut met) {
                    if meet(&grown, text) {
                        *met = true;
                        by_mate |= *hides;
                    }
                }
                if !by_node && !by_label && !by_mate {
                    shown.push(*g);
                }
            }
            if shown.len() == placed.glyphs.len() {
                return Some(run);
            }
            let placed = PlacedRun {
                glyphs: shown,
                truncated: placed.truncated,
                pushed: 0.0,
                beads: Vec2::ZERO,
            };
            let placed = match before(k).map(|r| r.shaped()) {
                Some(RunShape::Path { placed: was, .. }) if *was.as_ref() == placed => was.clone(),
                _ => std::sync::Arc::new(placed),
            };
            run_data(
                RunShape::Path {
                    run: shaped.clone(),
                    placed,
                },
                run.origin(),
                run.opacity(),
                run.zoom(),
            )
        };
        let wants: Vec<Option<GlyphRunData>> = laid.into_iter().enumerate().map(shown_of).collect();
        boxes.extend(
            mates
                .iter()
                .zip(met)
                .filter(|(_, met)| *met)
                .map(|((text, _), _)| *text),
        );
        self.path_cells.set(id, &boxes);
        if let Some(unit) = self.units.get_mut(&id) {
            for (slot, want) in unit.slots.iter_mut().skip(first).zip(wants) {
                slot.want = want;
            }
        }
    }

    /// Forget what the path `id` hid: where its glyphs were, and its runs
    /// as laid — for a path no longer drawn as a line. O(its cells).
    pub(crate) fn unhide(&mut self, id: NodeId) {
        self.path_cells.remove(id);
        if let Some(UnitBody::Line(line)) = self.units.get_mut(&id).map(|u| &mut u.body) {
            line.laid = Default::default();
            if let Some(far) = &mut line.far {
                far.laid = Default::default();
            }
        }
    }
}

/// Whether a node in the zoom window `node` is drawn at every zoom a path
/// in `path` is: `node` holds `path`, an open bound holding any. A node
/// that is not hides nothing of the path (the owner's answer on #334): a
/// run has one zoom window, so a glyph cannot be hidden only while the
/// node shows, and a gap at a zoom where nothing is drawn over it reads
/// as a break in the path. O(1).
pub(crate) fn drawn_wherever(node: Option<ZoomWindow>, path: Option<ZoomWindow>) -> bool {
    let Some(node) = node else {
        return true;
    };
    let path = path.unwrap_or(ZoomWindow { min: None, max: None });
    let low = match (node.min, path.min) {
        (None, _) => true,
        (Some(_), None) => false,
        (Some(n), Some(p)) => n <= p,
    };
    let high = match (node.max, path.max) {
        (None, _) => true,
        (Some(_), None) => false,
        (Some(n), Some(p)) => n >= p,
    };
    low && high
}
