// SPDX-License-Identifier: MPL-2.0

//! Edit handlers: layouts the mutator language cannot spell (design
//! §10.1), each a function that **reads** the document and the drawn
//! geometry and **returns** its walks: a mutator tree and its anchors
//! per write it needs.
//!
//! A handler is given `&Document`, so it cannot write it — the borrow
//! checker refuses:
//!
//! ```compile_fail
//! use baumhard::document::ids::Document;
//! use baumhard::document::writer::{ChangeSource, EditRequest};
//! fn sneaky(doc: &Document) {
//!     let _ = doc.apply(EditRequest::new(Vec::new(), "write"), ChangeSource::Edit);
//! }
//! ```
//!
//! What it returns goes through `Document::apply` (or an animated
//! transaction) like every other change, which is what gives every
//! handler undo, animation and change events with nothing of its own.
//!
//! Sizes are derived (D5), so a layout reads them where they are drawn:
//! [`Geometry`](crate::projection::Geometry), the projector's state.
//! That is reading derived geometry, not reading glyph layers to learn
//! what the document is. A node the projection does not draw (hidden,
//! under a fold) has no rectangle, and a layout leaves it where it is.
//!
//! `flower` and `cascade` start from `main`'s
//! `document/mutations/flower_layout.rs` and `tree_cascade.rs` —
//! angles, radius, rows and gaps, breadth-first order — and place
//! differently in two ways:
//!
//! - **A placed node never overlaps another drawn node** (owner, on
//!   #250): not a sibling, not the parent, not anything else on the map.
//!   A node is its rectangle and the region it hides paths by, its rings
//!   and text (#339): one region, the projector's
//!   ([`Footprint`](crate::projection::Footprint)).
//!   A flower keeps its shape: one radius and one spacing for every
//!   petal, on the full circle where that is clear and else on the
//!   widest clear fan, its lines clear of other nodes too, and no petal
//!   on its parent's own connector or on a line or connector the run
//!   keeps for the families laid before it (the order, what is kept and
//!   the bounds are on [`flower`](crate::edit_handlers::flower)); only
//!   when no such arrangement is clear does each petal move outward
//!   along its own ray. A cascade row moves down as a whole, keeping its
//!   spacing, trying at each depth straight below, then right and left
//!   by growing steps
//!   ([`MAX_SIDE_STEPS`](crate::edit_handlers::MAX_SIDE_STEPS)). The
//!   distances tried are [`probes`](crate::edit_handlers::probes):
//!   [`MAX_CLEAR_STEPS`](crate::edit_handlers::MAX_CLEAR_STEPS) steps of
//!   [`CLEAR_STEP`](crate::edit_handlers::CLEAR_STEP), then doubling
//!   steps out to twice the canvas bound, where every probe past the
//!   drawn nodes meets nothing. What is drawn is asked of the projector's
//!   indices (`Geometry::footprints_meeting`), never scanned: a run keeps
//!   only the set of nodes it moves, what it has placed and the segments
//!   it keeps, so its cost follows the families it moves,
//!   not the map. Only a layout keeps clear: a node moved by hand goes
//!   where it is put.
//! - A child with no rectangle has no size to lay out by (D5), so it
//!   takes no slot: one hidden child of twelve makes an eleven-petal
//!   flower, and a cascade row without it. `main` gave it one.
//!
//! Each placement is emitted as one `NodeOp::SetPosition` per node, each
//! its own walk: a walk applies one mutator per sibling key, and sibling
//! nodes commonly share one, so one walk could not place them apart
//! (ruling on #250).
//!
//! A handler that only reads compiles, the control for the refusal
//! above:
//!
//! ```
//! use baumhard::document::ids::Document;
//! fn reads(doc: &Document) -> usize {
//!     doc.children(doc.root()).count()
//! }
//! ```

use crate::arena::NodeId;
use crate::document::bounds::{clamp_canvas_coord, MAX_CANVAS_COORD};
use crate::document::element::{DocElement, DocKind};
use crate::document::ids::Document;
use crate::document::mutation::ops::{DocMutation, DocMutatorTree, NodeOp};
use crate::engine::anchor::{in_tree_order, Anchors};
use crate::engine::key::BranchKey;
use crate::engine::mutator::Mutator;
use crate::engine::tree::MutatorTree;
use crate::flow::Rect;
use crate::projection::{Footprint, Geometry};
use glam::Vec2;
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::{HashMap, VecDeque};

/// What a handler returns: its walks, each a mutator and its anchors,
/// in order. They are the steps of the edit's one request, so they are
/// one journal and one history entry (ruling on #250).
pub type Walks = Vec<(DocMutatorTree, Anchors)>;

/// A handler: given the document, where it is drawn and the nodes the
/// edit reached, the walks to run. `Err` says why it declined — the
/// refusal names the edit ([`EditError::Handler`](crate::document::edit::EditError::Handler))
/// — and nothing is applied.
pub type EditHandler = fn(doc: &Document, geometry: &dyn Geometry, nodes: &[NodeId]) -> Result<Walks, String>;

/// The handler registry, by name.
pub type Handlers = HashMap<&'static str, EditHandler>;

/// Every handler this build has, by the name an edit's `handler` gives.
pub const HANDLERS: [(&str, EditHandler); 2] = [("flower", flower), ("cascade", cascade)];

/// The registry: every handler in [`HANDLERS`]. What the app fills at
/// startup, on both targets.
pub fn registry() -> Handlers {
    HANDLERS.into_iter().collect()
}

/// Whether this build has a handler called `name`. O(handlers).
pub fn exists(name: &str) -> bool {
    HANDLERS.iter().any(|(known, _)| *known == name)
}

/// The space between a parent's outline and its children's, round a
/// flower.
pub const RADIAL_PADDING: f32 = 40.0;

/// Where a flower's first child goes: straight up (`0` is right, `π/2`
/// down).
pub const START_ANGLE: f32 = -std::f32::consts::FRAC_PI_2;

/// The least space left between what two nodes a layout sets apart draw,
/// rings included: beside a ring wider than [`RADIAL_PADDING`] or
/// [`SIBLING_GAP`] leaves room for. A cascade's rows stand farther apart
/// ([`row_gap`]), for the lines between them.
pub const RING_GAP: f32 = 20.0;

/// The space between a cascade's rows, where the lower one draws nothing
/// outside its rectangles.
pub const ROW_GAP: f32 = 80.0;

/// The clear space a cascade leaves above a row with rings, from the lowest
/// its parent draws to the highest the row draws: room for the parent's
/// lines, which are hidden behind a ring. A line runs straight on for up to
/// a quarter of its length before it turns, so one to the end of a row dips
/// deepest. At 120 the lines to a row of up to four such nodes as people
/// draw stay clear of every sibling's rings (#339).
pub const LINE_CHANNEL: f32 = 120.0;

/// The space between siblings in a cascade's row.
pub const SIBLING_GAP: f32 = 40.0;

/// How far a layout moves a node at a time while it looks for a place
/// clear of every other drawn node: a petal outward along its ray, a
/// cascade row downward, and a row sideways.
pub const CLEAR_STEP: f32 = 40.0;

/// How many [`CLEAR_STEP`]s a layout tries before its steps double.
pub const MAX_CLEAR_STEPS: u32 = 64;

/// The distances a layout tries a node or a row at, from where it
/// belongs, in order: [`MAX_CLEAR_STEPS`] steps of [`CLEAR_STEP`] from
/// `0`, then doubling from twice the last, out to twice the canvas bound
/// (about nineteen more). Past the drawn nodes a probe meets nothing, so
/// a layout finds a clear place unless a drawn node reaches across the
/// whole of it; then the node stays where it belongs. O(1) per item.
pub fn probes() -> impl Iterator<Item = f32> {
    let linear = MAX_CLEAR_STEPS as f32 * CLEAR_STEP;
    (0..MAX_CLEAR_STEPS)
        .map(|k| k as f32 * CLEAR_STEP)
        .chain(std::iter::successors(Some(2.0 * linear), |d| {
            (*d * 2.0 <= 2.0 * MAX_CANVAS_COORD).then_some(*d * 2.0)
        }))
}

/// How many [`CLEAR_STEP`]s a cascade row tries to each side, at each
/// depth, before it steps down again.
pub const MAX_SIDE_STEPS: u32 = 16;

/// How many radii a regular flower tries, from the base radius out,
/// [`FLOWER_RADIUS_STEP`] apart.
pub const FLOWER_RADII: u32 = 32;

/// The step between the radii a regular flower tries.
pub const FLOWER_RADIUS_STEP: f32 = 20.0;

/// How many rotations of the full circle a flower tries at a radius:
/// the first petal at the top, then turned by an eighth of the spacing
/// between petals at a time.
pub const FLOWER_ROTATIONS: u32 = 8;

/// The directions a fan of petals is centered on, from the top
/// clockwise, evenly round the parent: twelve, one every 30°.
pub const FAN_DIRECTIONS: u32 = 12;

/// The parts of a full turn a fan narrows by: each fan a flower tries is
/// one part ([`FAN_NARROWING`]) narrower than the one before, from the
/// span of the full circle down, so there are fewer than this many fans
/// per direction — at most `FAN_SPANS - 1`.
pub const FAN_SPANS: u32 = 12;

/// How much narrower each fan a flower tries is than the one before: a
/// turn over [`FAN_SPANS`], 30°.
pub const FAN_NARROWING: f32 = std::f32::consts::TAU / FAN_SPANS as f32;

/// The longest piece of a petal's line read from the projector's body
/// index at once: one of the **index's** cells (256 units; the grid of
/// this run's placements in `Clear` has 512-unit cells of its own). A
/// piece's box then covers at most four cells of either grid, so no read
/// falls to the index's scan of every body.
pub const LINE_PIECE: f32 = 256.0;

/// The most pieces a petal's line is read in. A line longer than this
/// many [`LINE_PIECE`]s outside the parent and the petal (16,384 units)
/// is not read, and an arrangement with one is not taken.
pub const MAX_LINE_PIECES: u32 = 64;

/// `flower`: each node's child nodes round it at one radius, evenly
/// spaced, clockwise in sibling order — on the full circle, the first at
/// the top, where that is clear, else on the widest fan that is, the
/// first at its counter-clockwise end (owner, on #250). The base
/// radius is the parent's half-span and the largest child's, plus
/// [`RADIAL_PADDING`]; or, where that is more, how far the parent draws
/// from its center, rings and text included, and the farthest any child
/// does, plus [`RING_GAP`] (#339).
///
/// A **regular** arrangement is one radius and one spacing for every
/// petal. It is taken when no petal overlaps a drawn node, a petal
/// already placed or another of its own, the rings and the text of either
/// included ([`Footprint`]), and no petal's line — the
/// straight line from the parent's center to the petal's, where it runs
/// outside the two — crosses the rectangle of a drawn node, of a placed
/// petal or of another of its own (see `Clear`). Nor does a petal meet its parent's own
/// connector from the grandparent (owner, on #331) — the straight line
/// from the grandparent's center to the parent's, where it runs outside
/// the two, the grandparent where this run placed it or else where it is
/// drawn — which is held whole while the family is laid, however long;
/// nor any **segment the run keeps**. Once a family is laid, the run
/// keeps its lines and its parent's connector for every family after it,
/// so a later family keeps clear of every earlier family's parent's
/// connector too, not only of its own. Only these are kept: a connector
/// neither of whose ends the run flowers is never avoided. A kept
/// segment longer than twice [`MAX_LINE_PIECES`] × [`LINE_PIECE`]
/// (32,768 units) is kept only in its two end stretches of 16,384 units,
/// beside the nodes it joins; its middle is not kept. The arrangements
/// are tried in this order:
///
/// 1. each radius from the base out, [`FLOWER_RADII`] of them,
///    [`FLOWER_RADIUS_STEP`] apart;
/// 2. at each radius, the full circle at [`FLOWER_ROTATIONS`] rotations;
/// 3. then fans: the full circle's span less [`FAN_NARROWING`], less
///    twice that, and so on while a span is left, each centered in turn
///    on [`FAN_DIRECTIONS`] directions from the top, clockwise, its
///    petals evenly from end to end.
///
/// So the smallest radius that has a clear arrangement wins, and at
/// that radius the full circle, then the widest fan — except that one
/// where a line or a kept segment passes through a node's rings, or its
/// text outside its rectangle, gives way to any at that radius where none
/// does. It is still taken over a larger radius: the line is drawn behind
/// the rings, and a flower whose center is inside a neighbor's rings has
/// no line that is not. When none is
/// clear, each petal moves outward along its own ray, by [`probes`],
/// until it is clear of the drawn nodes, the petals before it, its
/// parent's connector and the segments the run keeps.
///
/// Parents are placed before their children, in tree order, and a node
/// one flower moves is the center of its own where it is moved to, so
/// nested nodes compose.
///
/// Cost, for a family of `n` children: at most [`FLOWER_RADII`] ×
/// ([`FLOWER_ROTATIONS`] + [`FAN_DIRECTIONS`] × (`FAN_SPANS` − 1))
/// arrangements, 4,480 with the constants as they are. One arrangement
/// (`arrangement`) costs, at most:
///
/// - O(n²) comparisons of its petals and lines with each other;
/// - per petal, one query of the projector's indices (the drawn
///   rectangles' and the regions' two parts') over the petal's cells, a
///   `footprint` for each node it finds, a test of its parent's connector, and a lookup of
///   this run's placements and kept segment pieces there
///   (`Clear::met`). A kept segment is at most 2 ×
///   [`MAX_LINE_PIECES`] pieces of about a [`LINE_PIECE`] (see
///   `Clear::keep_segment`), each filed under at most four of `Clear`'s
///   512-unit cells, so a petal reads
///   only the pieces kept near it — though segments, unlike placed
///   rectangles, may overlap, so those converging on one node crowd the
///   cells beside it;
/// - per line, at most [`MAX_LINE_PIECES`] queries of the indices,
///   each over at most four cells, a `footprint` for each node one finds,
///   and as many lookups of the placements.
///
/// It stops at the first petal or line that fails. So a family of twelve
/// whose every arrangement fails at its last line costs at most about
/// 4,480 × 12 × 65 ≈ 3.5 million queries, none of them a scan of every
/// body. Then, only if none is clear, at most the [`probes`] per petal.
/// One exception is the petal itself: a petal larger than the index's
/// cell limit (64 cells of 256 units) is checked by the index's scan of
/// every body (`BodyIndex::any_candidate`), and one larger than `Clear`'s (64
/// cells of 512 units) reads every placement of this run, and the kept
/// pieces along its outline or through every cell that holds one,
/// whichever is fewer (`Clear::segments_met`). Nothing else is
/// proportional to the map.
pub fn flower(doc: &Document, geometry: &dyn Geometry, nodes: &[NodeId]) -> Result<Walks, String> {
    let families: Vec<Family> = in_tree_order(doc.tree(), nodes, false)
        .into_iter()
        .filter_map(|parent| {
            let drawn = geometry.footprint(parent)?;
            let children = drawn_children(doc, geometry, parent);
            (!children.is_empty()).then_some((parent, drawn, children))
        })
        .collect();
    let mut clear = Clear::new(geometry, families.iter().flat_map(|(_, _, row)| row));
    let mut planned: Vec<(NodeId, Vec2)> = Vec::new();
    // Where each node is drawn once placed: its new rectangle's origin.
    let mut placed: FxHashMap<NodeId, Vec2> = FxHashMap::default();
    for (parent, drawn, children) in families {
        let rect = drawn.rect;
        let origin = placed.get(&parent).copied().unwrap_or(rect.origin);
        // The longest half-span of the children, and of the children with
        // what they draw outside their rectangles.
        let half = |f: &Footprint| f.rect.size.max_element() / 2.0;
        let widest =
            |span: &dyn Fn(&Footprint) -> f32| children.iter().map(|(_, f)| span(f)).fold(0.0_f32, f32::max);
        let radius =
            (half(&drawn) + widest(&half) + RADIAL_PADDING).max(reach(&drawn) + widest(&reach) + RING_GAP);
        let center = origin + rect.size / 2.0;
        let outline = Rect::new(origin, rect.size);
        // The parent's own connector from the grandparent, the
        // grandparent as placed in this run or as drawn: a segment none of
        // its petals may meet, held whole while they are laid.
        let grandparent = doc
            .parent(parent)
            .filter(|&up| doc.get(up).is_some_and(|e| e.kind() == DocKind::Node));
        clear.own = grandparent.and_then(|up| {
            let drawn = geometry.node_rect(up)?;
            let grand = Rect::new(placed.get(&up).copied().unwrap_or(drawn.origin), drawn.size);
            line(grand.center(), &grand, &outline)
        });
        let laid: Vec<Footprint> = match regular_flower(&clear, (parent, outline), center, radius, &children)
        {
            Some(laid) => {
                for ((child, _), petal) in children.iter().zip(&laid) {
                    clear.add(*child, *petal);
                }
                laid
            }
            None => {
                let n = children.len() as f32;
                let mut laid = Vec::with_capacity(children.len());
                for (i, (child, f)) in children.iter().enumerate() {
                    let ray = Vec2::from_angle(START_ANGLE + i as f32 * std::f32::consts::TAU / n);
                    let along = |d: f32| f.at(center + d * ray - f.rect.size / 2.0);
                    let petal = probes()
                        .map(|d| along(radius + d))
                        .find(|petal| clear.met(petal) == Met::Nothing)
                        .unwrap_or_else(|| along(radius));
                    clear.add(*child, petal);
                    laid.push(petal);
                }
                laid
            }
        };
        // For the families after it: the parent's connector — unless this
        // run placed the parent, when its grandparent's family's lines
        // already hold it — and this family's lines.
        if let Some((a, b)) = clear.own.take() {
            if !placed.contains_key(&parent) {
                clear.keep_segment(a, b);
            }
        }
        for petal in &laid {
            if let Some((a, b)) = line(center, &outline, &petal.rect) {
                clear.keep_segment(a, b);
            }
        }
        for ((child, drawn), petal) in children.iter().zip(laid) {
            placed.insert(*child, petal.rect.origin);
            planned.push((*child, position_for(doc, *child, drawn.rect, petal.rect.origin)));
        }
    }
    Ok(positions(planned))
}

/// The first regular arrangement of `children` round `center` that is
/// clear, in [`flower`]'s order: what each petal takes up there, in
/// sibling order, or `None`. `parent` is the parent and where it is drawn.
///
/// Cost: at most [`FLOWER_RADII`] × ([`FLOWER_ROTATIONS`] +
/// [`FAN_DIRECTIONS`] × (`FAN_SPANS` − 1)) calls of `arrangement`, and
/// a list of the arrangements, built once.
pub(crate) fn regular_flower(
    clear: &Clear<'_>,
    parent: (NodeId, Rect),
    center: Vec2,
    radius: f32,
    children: &[(NodeId, Footprint)],
) -> Option<Vec<Footprint>> {
    use std::f32::consts::TAU;
    let n = children.len();
    let spacing = TAU / n as f32;
    // A fan's span, from end petal to end petal: the full circle's, less
    // a narrowing at a time, fewer than `FAN_SPANS` of them. One petal has
    // no fan but the circle.
    let full = spacing * (n.saturating_sub(1)) as f32;
    let spans = (1..FAN_SPANS)
        .map(move |m| full - m as f32 * FAN_NARROWING)
        .take_while(move |span| n > 1 && *span > 0.0);
    // Each arrangement as its first petal's angle and the step to the next.
    let arrangements = (0..FLOWER_ROTATIONS)
        .map(move |j| {
            (
                START_ANGLE + j as f32 * spacing / FLOWER_ROTATIONS as f32,
                spacing,
            )
        })
        .chain(spans.flat_map(move |span| {
            (0..FAN_DIRECTIONS).map(move |d| {
                let middle = START_ANGLE + d as f32 * TAU / FAN_DIRECTIONS as f32;
                (middle - span / 2.0, span / (n - 1) as f32)
            })
        }));
    let arrangements: Vec<(f32, f32)> = arrangements.collect();
    (0..FLOWER_RADII)
        .map(|k| radius + k as f32 * FLOWER_RADIUS_STEP)
        .find_map(|r| {
            // The first whose lines pass a ring, if none passes none.
            let mut past_rings = None;
            for &(first, step) in &arrangements {
                match arrangement(clear, parent, center, r, first, step, children) {
                    Some((laid, Met::Nothing)) => return Some(laid),
                    Some((laid, _)) if past_rings.is_none() => past_rings = Some(laid),
                    _ => {}
                }
            }
            past_rings
        })
}

/// `children` at radius `r` round `center`, the first at angle `first`,
/// each next `step` on (a positive step runs clockwise on the canvas,
/// whose y points down): what each takes up there, when no petal meets a
/// drawn node, a placed one or another of these, rings and all, and no
/// petal's line (`line`) crosses the rectangle of one; else `None`, at the
/// first that fails. With them, whether their lines or another's
/// connector pass through a ring on the way ([`Met::Rings`]) or none does
/// ([`Met::Nothing`]). `parent` is the parent and where it is drawn.
///
/// Cost: O(n²) comparisons among the `n` petals and their lines; per
/// petal a `Clear::met`, per line a `Clear::line_met`. It stops at the
/// first that fails.
pub(crate) fn arrangement(
    clear: &Clear<'_>,
    parent: (NodeId, Rect),
    center: Vec2,
    r: f32,
    first: f32,
    step: f32,
    children: &[(NodeId, Footprint)],
) -> Option<(Vec<Footprint>, Met)> {
    let mut laid: Vec<Footprint> = Vec::with_capacity(children.len());
    let mut worst = Met::Nothing;
    for (i, (_, drawn)) in children.iter().enumerate() {
        let at = center + r * Vec2::from_angle(first + i as f32 * step) - drawn.rect.size / 2.0;
        let petal = drawn.at(at);
        worst = worst.max(clear.met(&petal));
        if worst == Met::Node || laid.iter().any(|other| other.meets(&petal)) {
            return None;
        }
        laid.push(petal);
    }
    for (i, petal) in laid.iter().enumerate() {
        let Some((a, b)) = line(center, &parent.1, &petal.rect) else {
            continue;
        };
        for (j, other) in laid.iter().enumerate() {
            if j != i {
                worst = worst.max(Met::by(other, a, b));
            }
        }
        if worst < Met::Node {
            worst = worst.max(clear.line_met(a, b, parent.0));
        }
        if worst == Met::Node {
            return None;
        }
    }
    Some((laid, worst))
}

/// A petal's line: the straight line from `center`, inside `parent`, to
/// the center of `petal`, where it runs outside the two — from where it
/// leaves the parent to where it enters the petal — or `None` when none
/// of it does. What is inside the parent or the petal is theirs, and
/// reading only the rest keeps a line as short as the gap between them,
/// however large either is. O(1).
fn line(center: Vec2, parent: &Rect, petal: &Rect) -> Option<(Vec2, Vec2)> {
    let to = petal.center();
    let d = to - center;
    let t0 = leaves(center, d, parent);
    let t1 = 1.0 - leaves(to, -d, petal);
    (t0 < t1).then(|| (center + d * t0, center + d * t1))
}

/// How far along `d`, as a fraction of it, a walk from `p` stays inside
/// `rect` (edges included): `0` when `p` is outside, `1` when the walk
/// never leaves within `d`. O(1).
fn leaves(p: Vec2, d: Vec2, rect: &Rect) -> f32 {
    let inside = rect.origin.x <= p.x && p.x <= rect.max().x && rect.origin.y <= p.y && p.y <= rect.max().y;
    if !inside {
        return 0.0;
    }
    let axis = |p: f32, d: f32, lo: f32, hi: f32| {
        if d > 0.0 {
            (hi - p) / d
        } else if d < 0.0 {
            (lo - p) / d
        } else {
            f32::INFINITY
        }
    };
    axis(p.x, d.x, rect.origin.x, rect.max().x)
        .min(axis(p.y, d.y, rect.origin.y, rect.max().y))
        .clamp(0.0, 1.0)
}

/// How far from its center a node draws, its rings and its text included,
/// along the axis it reaches farthest on: half its longer side, for one
/// that draws nothing outside its rectangle. O(1).
fn reach(node: &Footprint) -> f32 {
    let (before, after) = node.overhang();
    (node.rect.size / 2.0 + before.max(after)).max_element()
}

/// The space a cascade leaves between a parent's rectangle and that of the
/// child of its row that draws highest above its own: `below` is how far
/// the parent draws below its rectangle, `above` how far that child draws
/// above its own. A row that draws something there has [`LINE_CHANNEL`]
/// clear above it; one that does not hides no line, and keeps [`ROW_GAP`],
/// or [`RING_GAP`] from a parent whose rings reach farther. O(1).
pub fn row_gap(below: f32, above: f32) -> f32 {
    if above > 0.0 {
        below + LINE_CHANNEL + above
    } else {
        ROW_GAP.max(below + RING_GAP)
    }
}

/// `cascade`: each node's descendants as a top-down tree — each row
/// [`ROW_GAP`] below its parent, siblings [`SIBLING_GAP`] apart and
/// centered under it, each level placed from its parent's new place.
/// Where rings or text outside a rectangle leave less than [`RING_GAP`]
/// between two siblings, they stand as much farther apart as leaves that.
/// A row's nodes have the tops of what they draw, rings included, on one
/// line, and a row with rings has a clear channel above that line
/// ([`row_gap`]), so the parent's lines cross above the row and not behind
/// a sibling's rings (#339). A row that would overlap another drawn node —
/// a row already placed, the anchor, anything else on the map — moves as a
/// whole, keeping its spacing, until it is clear (see `Clear`). It tries,
/// in this order, each depth from where it belongs down by
/// [`CLEAR_STEP`]s, at most
/// [`MAX_CLEAR_STEPS`] of them, and at each depth first straight below,
/// then shifted right and then left by one [`CLEAR_STEP`], by two, and
/// so on to [`MAX_SIDE_STEPS`]; the depths beyond are the doubling
/// [`probes`], each tried the same way. A single node is never moved
/// out of its row. A node nested under another of `nodes` is laid out
/// as part of the outer one's tree, so the walk starts from the
/// outermost. Breadth first and iterative.
///
/// Cost: the subtrees, then per row at most the [`probes`] × (2 ×
/// [`MAX_SIDE_STEPS`] + 1) tries, each a query of the projector's
/// indices, a `footprint` per node it finds and a lookup of this run's
/// placements, per node of the row.
/// Nothing is proportional to the map.
pub fn cascade(doc: &Document, geometry: &dyn Geometry, nodes: &[NodeId]) -> Result<Walks, String> {
    // The rows, breadth first: which does not depend on where they go.
    let mut rows: Vec<Family> = Vec::new();
    let outermost = in_tree_order(doc.tree(), nodes, true);
    let mut seen: FxHashSet<NodeId> = outermost.iter().copied().collect();
    let mut queue: VecDeque<NodeId> = outermost.into();
    while let Some(parent) = queue.pop_front() {
        for child in child_nodes(doc, parent) {
            if seen.insert(child) {
                queue.push_back(child);
            }
        }
        if let Some(drawn) = geometry.footprint(parent) {
            let row = drawn_children(doc, geometry, parent);
            if !row.is_empty() {
                rows.push((parent, drawn, row));
            }
        }
    }
    let mut clear = Clear::new(geometry, rows.iter().flat_map(|(_, _, row)| row));
    let mut planned: Vec<(NodeId, Vec2)> = Vec::new();
    // Where each node is drawn once placed: its new rectangle's origin.
    let mut placed: FxHashMap<NodeId, Vec2> = FxHashMap::default();
    for (parent, drawn, row) in rows {
        let rect = drawn.rect;
        let origin = placed.get(&parent).copied().unwrap_or(rect.origin);
        // The space after each of the row, and none after the last.
        let gaps: Vec<f32> = row
            .windows(2)
            .map(|pair| {
                let (right, left) = (pair[0].1.overhang().1.x, pair[1].1.overhang().0.x);
                SIBLING_GAP.max(right + left + RING_GAP)
            })
            .chain([0.0])
            .collect();
        let width = row.iter().map(|(_, f)| f.rect.size.x).sum::<f32>() + gaps.iter().sum::<f32>();
        let left = origin.x + rect.size.x / 2.0 - width / 2.0;
        // The row with the top of what it draws at `y`, shifted right by
        // `dx`.
        let at = |dx: f32, y: f32| {
            let mut x = left + dx;
            row.iter()
                .zip(&gaps)
                .map(|((_, f), gap)| {
                    let laid = f.at(Vec2::new(x, y + f.overhang().0.y));
                    x += f.rect.size.x + gap;
                    laid
                })
                .collect::<Vec<Footprint>>()
        };
        let above = row.iter().map(|(_, f)| f.overhang().0.y).fold(0.0_f32, f32::max);
        let top = origin.y + rect.size.y + row_gap(drawn.overhang().1.y, above) - above;
        // Straight below first, then right and left, one step further each.
        let sideways = || {
            std::iter::once(0.0).chain((1..=MAX_SIDE_STEPS).flat_map(|j| {
                let d = j as f32 * CLEAR_STEP;
                [d, -d]
            }))
        };
        let (dx, y) = probes()
            .flat_map(|d| sideways().map(move |dx| (dx, top + d)))
            .find(|&(dx, y)| at(dx, y).iter().all(|laid| clear.met(laid) == Met::Nothing))
            .unwrap_or((0.0, top));
        for ((child, drawn), laid) in row.iter().zip(at(dx, y)) {
            clear.add(*child, laid);
            placed.insert(*child, laid.rect.origin);
            planned.push((*child, position_for(doc, *child, drawn.rect, laid.rect.origin)));
        }
    }
    Ok(positions(planned))
}

/// A drawn node and what it takes up, with its drawn child nodes and what
/// they do: what a layout places round, or under, one node.
type Family = (NodeId, Footprint, Vec<(NodeId, Footprint)>);

/// The child nodes of `id`, in sibling order.
fn child_nodes(doc: &Document, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    doc.children(id)
        .filter(move |&child| doc.get(child).is_some_and(|e| e.kind() == DocKind::Node))
}

/// The child nodes of `id` that are drawn, with what each takes up, in
/// sibling order.
fn drawn_children(doc: &Document, geometry: &dyn Geometry, id: NodeId) -> Vec<(NodeId, Footprint)> {
    child_nodes(doc, id)
        .filter_map(|child| geometry.footprint(child).map(|f| (child, f)))
        .collect()
}

/// The side of a cell of a run's placements, in canvas units.
const CELL: f32 = 512.0;

/// The most cells a placed node is filed under; a larger one is
/// kept apart and tested against every query.
const MAX_CELLS: i64 = 64;

/// What a node or a line would meet where a layout tries it, the worst
/// last.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Met {
    /// Nothing.
    Nothing,
    /// Only a line through a node's rings, or through its text where that
    /// runs outside its rectangle: the line is drawn behind them, so a
    /// flower takes it over a larger one or none.
    Rings,
    /// A node: another's footprint, or a line through its rectangle.
    Node,
}

impl Met {
    /// What the segment from `a` to `b` meets of `node`. O(1).
    fn by(node: &Footprint, a: Vec2, b: Vec2) -> Met {
        if Footprint::from(node.rect).crossed_by(a, b) {
            Met::Node
        } else if node.crossed_by(a, b) {
            Met::Rings
        } else {
            Met::Nothing
        }
    }
}

/// What a layout keeps its nodes clear of: every drawn node it does not
/// move, as the projector's indices have it
/// ([`Geometry::footprints_meeting`]); every node this run has placed;
/// the connector of the family being laid, whole; and the segments a
/// flower keeps for the families after — each laid family's parent's
/// connector from its own parent, and its lines, so a later family
/// avoids every one of them — a segment past 32,768 units in its two end
/// stretches of 16,384 only. The placements and the kept segments are
/// filed in a small grid of its own. A node is a [`Footprint`]: its
/// rectangle and the region it hides paths by, its rings and text (#339).
/// Two are clear when their insides do not meet, and a segment and a node
/// when the segment does not pass through its inside; a shared edge is
/// clear. A segment through a node's rings alone is told apart from one
/// through its rectangle ([`Met`]).
/// Holds only the moved set, the placements and the kept segments:
/// nothing of the map is copied.
pub(crate) struct Clear<'g> {
    /// Where the map is drawn.
    geometry: &'g dyn Geometry,
    /// The nodes this run moves, whose drawn rectangles are where they
    /// were, not where they go.
    moved: FxHashSet<NodeId>,
    /// The placed nodes, filed under each cell the box round each covers.
    cells: FxHashMap<(i32, i32), Vec<(NodeId, Footprint)>>,
    /// Every placed node, for a query too large for the cells.
    placed: Vec<(NodeId, Footprint)>,
    /// The kept segments, in pieces of at most [`LINE_PIECE`], each piece
    /// filed under the cells its box covers (at most four).
    segment_cells: FxHashMap<(i32, i32), Vec<(Vec2, Vec2)>>,
    /// The connector of the family being laid, from its grandparent to its
    /// parent, held whole: its petals meet no part of it, however long.
    own: Option<(Vec2, Vec2)>,
}

#[cfg(test)]
thread_local! {
    /// How many kept segment pieces `Clear` has tested against a
    /// rectangle, on this thread: what the test that holds a family's
    /// work to its own neighborhood reads. Test builds only.
    pub(crate) static SEGMENT_TESTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many segment pieces `Clear` has kept, on this thread, each
    /// once however many cells it is filed under. Test builds only.
    pub(crate) static PIECES_KEPT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many [`pieces`] the segment from `a` to `b` is read in, so that
/// each is about a [`LINE_PIECE`] or shorter: its length over that,
/// rounded up, and at least one. Not finite for a segment that is not.
/// O(1).
fn piece_count(a: Vec2, b: Vec2) -> f32 {
    ((b - a).length() / LINE_PIECE).ceil().max(1.0)
}

/// The segment from `a` to `b` in `count` pieces of equal length, in
/// order. In [`piece_count`] pieces, each is about a [`LINE_PIECE`] long
/// or shorter, so its box covers at most four cells of the body index's
/// grid; a stretch [`MAX_LINE_PIECES`] [`LINE_PIECE`]s long, in that
/// many, gives pieces about a [`LINE_PIECE`] long, each under at most
/// four of `Clear`'s 512-unit cells. "About": `lerp` places each piece's
/// ends on its own, so a piece can come out a rounding error longer.
/// O(1) per piece; the caller bounds `count`.
fn pieces(a: Vec2, b: Vec2, count: u32) -> impl Iterator<Item = (Vec2, Vec2)> {
    (0..count).map(move |k| {
        (
            a.lerp(b, k as f32 / count as f32),
            a.lerp(b, (k + 1) as f32 / count as f32),
        )
    })
}

/// The box of the segment from `a` to `b`. O(1).
fn box_of(a: Vec2, b: Vec2) -> Rect {
    Rect::new(a.min(b), (b - a).abs())
}

/// The cells `rect` covers, or `None` past [`MAX_CELLS`] or for a
/// rectangle that is not finite. Each axis is bounded before the count
/// is taken, so no rectangle, however large, overflows it.
fn cells_of(rect: Rect) -> Option<impl Iterator<Item = (i32, i32)>> {
    if !rect.origin.is_finite() || !rect.size.is_finite() {
        return None;
    }
    let cell = |v: f32| i64::from((v / CELL).floor().clamp(i32::MIN as f32, i32::MAX as f32) as i32);
    let (x0, y0, x1, y1) = (
        cell(rect.origin.x),
        cell(rect.origin.y),
        cell(rect.max().x),
        cell(rect.max().y),
    );
    let (w, h) = (x1 - x0 + 1, y1 - y0 + 1);
    if w > MAX_CELLS || h > MAX_CELLS || w * h > MAX_CELLS {
        return None;
    }
    // Each is within an `i32` cell coordinate: they came from one.
    let (x0, y0, x1, y1) = (x0 as i32, y0 as i32, x1 as i32, y1 as i32);
    Some((x0..=x1).flat_map(move |x| (y0..=y1).map(move |y| (x, y))))
}

impl<'g> Clear<'g> {
    /// Nothing placed yet; the nodes of `moved` are skipped where the
    /// projector has them. O(moved).
    pub(crate) fn new<'a>(
        geometry: &'g dyn Geometry,
        moved: impl Iterator<Item = &'a (NodeId, Footprint)>,
    ) -> Self {
        Clear {
            geometry,
            moved: moved.map(|(node, _)| *node).collect(),
            cells: FxHashMap::default(),
            placed: Vec::new(),
            segment_cells: FxHashMap::default(),
            own: None,
        }
    }

    /// Keep the segment from `a` to `b` for the petals placed after: walked
    /// in [`pieces`], each filed under the cells its box covers. A segment
    /// of at most twice [`MAX_LINE_PIECES`] × [`LINE_PIECE`] (32,768 units)
    /// is kept whole, in its [`piece_count`] pieces; a longer one only in
    /// its two end stretches of 16,384 units, next to the two nodes it
    /// joins, each in exactly [`MAX_LINE_PIECES`] pieces, and its middle is
    /// not kept. O(its pieces): at most 2 × [`MAX_LINE_PIECES`], each
    /// filed under at most four cells.
    pub(crate) fn keep_segment(&mut self, a: Vec2, b: Vec2) {
        let length = (b - a).length();
        if !length.is_finite() {
            return;
        }
        let reach = MAX_LINE_PIECES as f32 * LINE_PIECE;
        // A length of at most 2 × `reach` over `LINE_PIECE`, a power of
        // two, is exact, so the whole segment is at most 128 pieces.
        let stretches = if length <= 2.0 * reach {
            [Some((a, b, piece_count(a, b) as u32)), None]
        } else {
            let end = (b - a) * (reach / length);
            [
                Some((a, a + end, MAX_LINE_PIECES)),
                Some((b - end, b, MAX_LINE_PIECES)),
            ]
        };
        for (from, to, count) in stretches.into_iter().flatten() {
            for piece in pieces(from, to, count) {
                #[cfg(test)]
                PIECES_KEPT.with(|kept| kept.set(kept.get() + 1));
                for cell in cells_of(box_of(piece.0, piece.1)).into_iter().flatten() {
                    self.segment_cells.entry(cell).or_default().push(piece);
                }
            }
        }
    }

    /// What the family's own connector and the kept segment pieces filed
    /// under `node`'s cells meet of it. A node whose box is too large for
    /// the cells (past [`MAX_CELLS`] of them) is read through the cells
    /// that hold kept pieces and lie under it instead; or, when it draws
    /// nothing outside its rectangle and that outline has fewer
    /// [`LINE_PIECE`]s than there are such cells, along its outline — a
    /// kept segment that meets its inside without crossing its outline
    /// would lie wholly inside it, with an end on a node's outline that the
    /// rectangle then covers, which `met` refuses anyway. O(the pieces
    /// filed under `node`'s cells), and for one too large for them O(the
    /// cells holding kept pieces, or its outline's pieces), stopping at the
    /// first through its rectangle.
    fn segments_met(&self, node: &Footprint) -> Met {
        let area = node.bounds();
        let mut worst = self.own.map_or(Met::Nothing, |(a, b)| Met::by(node, a, b));
        // Whether to stop: nothing is worse.
        let mut filed = |cell: (i32, i32)| {
            for &(a, b) in self.segment_cells.get(&cell).into_iter().flatten() {
                if worst == Met::Node {
                    break;
                }
                #[cfg(test)]
                SEGMENT_TESTS.with(|tests| tests.set(tests.get() + 1));
                worst = worst.max(Met::by(node, a, b));
            }
            worst == Met::Node
        };
        match cells_of(area) {
            Some(mut cells) => {
                cells.any(filed);
            }
            None if area.origin.is_finite() && area.size.is_finite() => {
                let outline = 2.0 * (area.size.x + area.size.y) / LINE_PIECE;
                let (min, max) = (area.origin, area.max());
                if area == node.rect && outline <= self.segment_cells.len() as f32 {
                    let corners = [min, Vec2::new(max.x, min.y), max, Vec2::new(min.x, max.y), min];
                    corners.windows(2).any(|edge| {
                        pieces(edge[0], edge[1], piece_count(edge[0], edge[1]) as u32)
                            .any(|(p, q)| cells_of(box_of(p, q)).into_iter().flatten().any(&mut filed))
                    });
                } else {
                    let cell = |v: f32| (v / CELL).floor();
                    self.segment_cells
                        .keys()
                        .filter(|&&(x, y)| {
                            let (x, y) = (x as f32, y as f32);
                            cell(min.x) <= x && x <= cell(max.x) && cell(min.y) <= y && y <= cell(max.y)
                        })
                        .any(|&at| filed(at));
                }
            }
            None => {}
        }
        worst
    }

    /// File `node`, placed as `drawn`. O(its cells).
    fn add(&mut self, node: NodeId, drawn: Footprint) {
        if let Some(cells) = cells_of(drawn.bounds()) {
            for cell in cells {
                self.cells.entry(cell).or_default().push((node, drawn));
            }
        }
        self.placed.push((node, drawn));
    }

    /// Whether `hit` holds for any placed node that may meet `area`: those
    /// filed under its cells, or every one for an area too large for them
    /// (an area past [`MAX_CELLS`] of 512-unit cells, which a petal larger
    /// than that is). O(the placements filed under `area`'s cells, or
    /// every placement for such an area), stopping at the first hit.
    fn any_placed(&self, area: Rect, mut hit: impl FnMut(NodeId, &Footprint) -> bool) -> bool {
        match cells_of(area) {
            Some(cells) => {
                for cell in cells {
                    if let Some(filed) = self.cells.get(&cell) {
                        if filed.iter().any(|(node, drawn)| hit(*node, drawn)) {
                            return true;
                        }
                    }
                }
                false
            }
            None => self.placed.iter().any(|(node, drawn)| hit(*node, drawn)),
        }
    }

    /// What `node` meets, drawn as given: [`Met::Node`] for a drawn node
    /// this run does not move or one it has placed, either's rings or text
    /// included, or for the family's own connector or a kept segment
    /// through its rectangle; [`Met::Rings`] for one of those segments
    /// through its rings alone. O(the indices' cells under `node`, a
    /// `footprint` per node found there, and this run's placements and
    /// kept segment pieces in them; see `segments_met` for a node too large
    /// for the cells).
    fn met(&self, node: &Footprint) -> Met {
        let area = node.bounds();
        if self.any_placed(area, |_, other| other.meets(node)) {
            return Met::Node;
        }
        let segments = self.segments_met(node);
        let drawn = |other: NodeId| {
            !self.moved.contains(&other)
                && self
                    .geometry
                    .footprint(other)
                    .is_some_and(|other| other.meets(node))
        };
        if segments == Met::Node || self.geometry.footprints_meeting(area).into_iter().any(drawn) {
            return Met::Node;
        }
        segments
    }

    /// What the segment from `a` to `b` — a petal's line, outside its
    /// parent and itself — crosses of the drawn nodes this run does not
    /// move and of those it has placed, `parent` apart. Read a
    /// [`LINE_PIECE`] at a time, so each read covers at most four cells;
    /// a segment of more than [`MAX_LINE_PIECES`] pieces is not read, and
    /// counts as crossing a node. O(the segment's length over
    /// [`LINE_PIECE`], at most [`MAX_LINE_PIECES`] pieces), each a query of
    /// the projector's indices over at most four cells, a `footprint` per
    /// node it finds, and a lookup of the placements, stopping at the first
    /// rectangle crossed.
    fn line_met(&self, a: Vec2, b: Vec2, parent: NodeId) -> Met {
        let count = piece_count(a, b);
        if !count.is_finite() || count > MAX_LINE_PIECES as f32 {
            return Met::Node;
        }
        let mut worst = Met::Nothing;
        for (from, to) in pieces(a, b, count as u32) {
            let area = box_of(from, to);
            self.any_placed(area, |node, other| {
                if node != parent {
                    worst = worst.max(Met::by(other, from, to));
                }
                worst == Met::Node
            });
            if worst == Met::Node {
                break;
            }
            for node in self.geometry.footprints_meeting(area) {
                if node != parent && !self.moved.contains(&node) {
                    if let Some(drawn) = self.geometry.footprint(node) {
                        worst = worst.max(Met::by(&drawn, from, to));
                    }
                }
            }
        }
        worst
    }
}

/// The position that draws `node`'s rectangle, now `drawn`, at
/// `origin`: its own position moved as far as its rectangle moves.
fn position_for(doc: &Document, node: NodeId, drawn: Rect, origin: Vec2) -> Vec2 {
    let position = match doc.get(node) {
        Some(DocElement::Node(data)) => data.position,
        _ => drawn.origin,
    };
    position + (origin - drawn.origin)
}

/// The walks that set each planned node's position: one `SetPosition`
/// anchored at each node, in the order they were placed. One walk per
/// node, because a walk applies one mutator per sibling key and sibling
/// nodes commonly share one (all on channel 0), so no single walk could
/// tell them apart (ruling on #250). Each position is clamped to the
/// canvas bound ([`clamp_canvas_coord`]), as `main`'s layouts clamped
/// theirs: a layout near the edge of the canvas computes a position
/// past it from positions inside it, and has no author to refuse, so
/// the node is pinned at the edge rather than the whole edit refused.
/// O(the planned nodes).
fn positions(planned: Vec<(NodeId, Vec2)>) -> Walks {
    planned
        .into_iter()
        .map(|(node, at)| {
            let at = Vec2::new(clamp_canvas_coord(at.x), clamp_canvas_coord(at.y));
            let set = Mutator::new(
                DocMutation::Node(NodeOp::SetPosition(at)),
                BranchKey::new(DocKind::Node, 0),
            );
            (MutatorTree::new_with(set), Anchors::Nodes(vec![node]))
        })
        .collect()
}
