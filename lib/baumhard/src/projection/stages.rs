// SPDX-License-Identifier: MPL-2.0

//! The stages of a projection (#241 §5.3–5.5): what each node and unit
//! computes, the inputs it records reading, and the phases that order
//! them so each piece of work runs at most once per update.

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::sync::Arc;

use glam::Vec2;
use rustc_hash::FxHashSet;

use crate::arena::NodeId;
use crate::document::element::{DocElement, DocKind};
use crate::document::ids::Document;
use crate::document::resolve::BorderPoint;
use crate::document::resolve::{
    carry_binding, resolve_frame, resolve_label, resolve_node, resolve_path, resolve_portal_beyond,
    resolve_portal_end, resolve_ring_in, resolve_text_in, Binding, Content, Input as DocInput, ReadRecorder,
    ResolvedText,
};
use crate::document::values::{Align, Anchor, FitMode, FontSize};
use crate::engine::tree::Tree;
use crate::flow::inked as inked_run;
use crate::flow::{
    chain_point, offset as offset_outline, offset_keeping_corners, outline, pattern_gap, place_at_point,
    place_on_closed, place_on_open_capped, place_pitched_capped, place_ring_clear, placed_inks, shape_box,
    shape_run, Curve, FlowSpan, PathEnd, PlacedGlyph, PlacedRun, Rect, RingLayout, ShapedRun, Trace,
    MAX_LINE_GLYPHS,
};
use crate::font::fonts::FontSystemLease;
use crate::gfx_structs::run::{GlyphOverrides, GlyphRunData, RunShape};
use crate::projection::geometry::{self, drawn_rect, label_center, points, reach};
use crate::projection::input::{Dependent, ProjectionInput, Reads, Stage};
use crate::projection::shapes::ShapeCache;
use crate::projection::state::{
    Attach, BoxFlow, BoxKey, EndState, Fanned, JunctionKey, LabelState, Lean, LineState, OwnFields, PathFlow,
    Placed, PortalAt, PortalState, RingResolved, RunFlow, RunKey, UnitBody, LINE_SLOTS,
};
use crate::projection::structure::element;
use crate::projection::voice;
use crate::projection::Projector;

/// The least air between a portal marker's ink and its node's rings', as
/// a share of the marker's largest extent (ruling B61.1 on #421): most
/// marker glyphs are set touching by their font, so their own gap is none.
pub(crate) const MARKER_AIR: f32 = 0.25;

/// The phases of an update, in order.
const CARRY: u8 = 0;
const SECTIONS: u8 = 1;
const MEASURE: u8 = 2;
const PLACE: u8 = 3;
const PATHS: u8 = 4;
const FANS: u8 = 5;
const LAY: u8 = 6;
const HELD: u8 = 7;
const ENDS: u8 = 8;
const HIDE: u8 = 9;
const DONE: u8 = 10;

/// One update's worklists, and what its structural step left for the
/// write.
#[derive(Default)]
pub(crate) struct PhaseWork {
    /// Every piece of work marked and not yet run.
    queued: FxHashSet<Dependent>,
    /// Phase A0: nodes to carry, shallowest first.
    carry: BinaryHeap<Reverse<(usize, NodeId)>>,
    /// Phase A1: sections to resolve and shape.
    to_resolve: Vec<NodeId>,
    /// Phase A2: nodes to measure.
    measure: Vec<NodeId>,
    /// Phase B: sections to place.
    to_place: Vec<NodeId>,
    /// Phase B: frames with rings to project, each once.
    frames: Vec<NodeId>,
    frames_seen: FxHashSet<NodeId>,
    /// Phase C: connectors and links to resolve, and lines whose ends to
    /// find.
    paths: Vec<NodeId>,
    /// Phase C, once every line's ends are found: the junctions whose
    /// members came, went or moved, each fanned once.
    fans: FxHashSet<JunctionKey>,
    /// Phase C, once the sides are fanned: connectors and line links to
    /// lay, and portal links whose ends are due.
    lay: Vec<NodeId>,
    /// Phase C, once every line is laid and the portal ends at each node
    /// are held: portal links, and lines drawn as portals (#316), whose
    /// ends to place.
    ends: Vec<NodeId>,
    /// Phase D, once every path is laid and every ring and section placed:
    /// the elements whose region may have moved — whose geometry or reach
    /// was marked, and the nodes a section of which was placed elsewhere or
    /// dropped — and the paths to hide glyphs of (#332).
    regions_moved: FxHashSet<NodeId>,
    /// Phase D: the nodes that came to hide paths elsewhere, or at other
    /// zooms, with nothing of them moved: those whose opacity went to or
    /// from 0, or whose zoom window changed (#420).
    hiding_changed: FxHashSet<NodeId>,
    hide: Vec<NodeId>,
    /// The phase running.
    phase: u8,
    /// The nodes this update created state for.
    pub(crate) created: FxHashSet<NodeId>,
    /// The top of each subtree this update made visible, to write whole.
    pub(crate) pending_roots: Vec<NodeId>,
    /// Sections whose box within their node is due: their offset applied
    /// to their shaped size, after every section of the update is shaped
    /// and before any node is measured.
    pub(crate) boxes: Vec<NodeId>,
    /// Kept nodes whose parent changed.
    pub(crate) moves: Vec<NodeId>,
    /// Kept nodes touched in place, whose place in their row may have
    /// changed.
    pub(crate) reorders: Vec<NodeId>,
    /// Kept units touched in place, likewise.
    pub(crate) unit_reorders: Vec<NodeId>,
    /// Every unit some stage of which ran: the write compares their slots.
    pub(crate) units_run: FxHashSet<NodeId>,
    /// Every piece of work run, in order: what the tests of the
    /// dependency index read. Test builds only.
    #[cfg(test)]
    pub(crate) ran: Vec<Dependent>,
}

impl PhaseWork {
    /// Note that `id`'s region may have moved, for phase D to find again
    /// (#332): a node, or an element whose geometry or reach was marked,
    /// which phase D finds no region of. O(1).
    pub(crate) fn note_region(&mut self, id: NodeId) {
        self.regions_moved.insert(id);
    }

    /// Take `dep` off the queue: whether it was on it. A piece of work
    /// taken is logged as run.
    fn take(&mut self, dep: Dependent) -> bool {
        if self.queued.remove(&dep) {
            #[cfg(test)]
            self.ran.push(dep);
            if dep.stage != Stage::Carry && dep.stage != Stage::Geometry {
                self.units_run.insert(dep.unit);
            }
            true
        } else {
            false
        }
    }
}

/// Records every read but those `drop` refuses: for a resolver whose one
/// call answers two stages, each stage keeping the reads of what it uses.
struct Filtered<'a> {
    reads: &'a mut Vec<ProjectionInput>,
    drop: fn(&DocInput) -> bool,
}

impl ReadRecorder for Filtered<'_> {
    fn read(&mut self, input: DocInput) {
        if !(self.drop)(&input) {
            self.reads.push(ProjectionInput::Doc(input));
        }
    }
}

/// `style` with its size in points, a relative one taken of `rect`
/// ([`points`]).
fn in_points(style: ResolvedText, rect: Rect) -> ResolvedText {
    ResolvedText {
        size: FontSize::Pt(points(style.size, rect)),
        ..style
    }
}

/// The flow spans of a key.
fn flow_spans(spans: &[(String, ResolvedText)]) -> Vec<FlowSpan<'_>> {
    spans
        .iter()
        .map(|(text, style)| FlowSpan {
            text,
            style,
            link: None,
        })
        .collect()
}

/// `cache`'s shaping when it was shaped from `key`; otherwise the shaping
/// of an equal key another unit holds (`shapes`); otherwise `key` shaped
/// now. Kept either way. Cost: nothing for an unchanged key; a hash of
/// the key for one another unit shaped; one shaping otherwise.
fn shaped_run(
    cache: &mut Option<RunFlow>,
    key: RunKey,
    shapes: &mut ShapeCache,
    fonts: &mut FontSystemLease,
) -> Arc<ShapedRun> {
    if let Some(flow) = cache {
        if *flow.key == key {
            return flow.shaped.clone();
        }
    }
    // On a hit the cache hands back the key the sharers hold, and this
    // unit keeps that one (`projection::shapes`).
    let mut key = Arc::new(key);
    let shaped = shapes.run(&mut key, |key| {
        memo::run(key, || Arc::new(shape_run(&flow_spans(&key.spans), 1.0, fonts)))
    });
    *cache = Some(RunFlow {
        key,
        shaped: shaped.clone(),
    });
    shaped
}

/// [`shaped_run`] for a box flow.
fn shaped_box(
    cache: &mut Option<BoxFlow>,
    key: BoxKey,
    shapes: &mut ShapeCache,
    fonts: &mut FontSystemLease,
) -> bool {
    if cache.as_ref().is_some_and(|flow| *flow.key == key) {
        return false;
    }
    let mut key = Arc::new(key);
    let shaped = shapes.boxed(&mut key, |key| {
        memo::boxed(key, || {
            Arc::new(shape_box(&flow_spans(&key.spans), key.min, key.align, fonts))
        })
    });
    *cache = Some(BoxFlow { key, shaped });
    true
}

/// Whether two runs placement returned for the same input hold the same
/// glyphs: their metrics, line height and every laid-out glyph.
fn same_run(a: &ShapedRun, b: &ShapedRun) -> bool {
    a.glyphs == b.glyphs && a.line_height == b.line_height && crate::projection::equivalent::same_layout(a, b)
}

/// A placement, its `Arc`s reused where nothing changed: the run placement
/// returned is the last one when it was returned for the same input and
/// holds the same glyphs, and the placement is the last one when its
/// positions are equal. So an unchanged flow writes nothing.
fn settle(
    prev: Option<&Placed>,
    input: &Arc<ShapedRun>,
    replaced: Option<ShapedRun>,
    placed: PlacedRun,
) -> Placed {
    let run = match replaced {
        None => input.clone(),
        Some(run) => match prev {
            Some(p)
                if Arc::ptr_eq(&p.input, input)
                    && !Arc::ptr_eq(&p.run, &p.input)
                    && same_run(&p.run, &run) =>
            {
                p.run.clone()
            }
            _ => Arc::new(run),
        },
    };
    let placed = match prev {
        Some(p) if *p.placed == placed => p.placed.clone(),
        _ => Arc::new(placed),
    };
    Placed {
        input: input.clone(),
        run,
        placed,
    }
}

/// A run of `shape` at `origin`, at `opacity`, in `zoom`.
pub(crate) fn run_data(
    shape: RunShape,
    origin: Vec2,
    opacity: f32,
    zoom: Option<crate::document::values::ZoomWindow>,
) -> Option<GlyphRunData> {
    GlyphRunData::new(shape, origin, GlyphOverrides::none(), opacity, zoom).ok()
}

/// The span children of `id`, in order.
fn spans_of(tree: &Tree<DocElement>, id: NodeId) -> Vec<NodeId> {
    let arena = tree.arena();
    id.children(arena)
        .filter(|&c| arena[c].get().kind() == DocKind::Span)
        .collect()
}

/// The text of a span.
fn span_text(tree: &Tree<DocElement>, span: NodeId) -> String {
    match element(tree, span) {
        Some(DocElement::Span(data)) => data.text.clone(),
        _ => String::new(),
    }
}

/// The spans of `owner` resolved for shaping, each in its own style with
/// `binding`, sizes converted with `rect`: their ids and the key's spans.
/// Records each span's reads and the owner's row.
fn resolve_spans(
    tree: &Tree<DocElement>,
    owner: NodeId,
    binding: Binding,
    rect: Rect,
    reads: &mut Vec<ProjectionInput>,
) -> (Vec<NodeId>, Vec<(String, ResolvedText)>) {
    reads.push(ProjectionInput::Doc(DocInput::Row(owner)));
    let ids = spans_of(tree, owner);
    let spans = ids
        .iter()
        .map(|&span| {
            let style = resolve_text_in(tree, span, binding, &mut Reads(reads));
            (span_text(tree, span), in_points(style, rect))
        })
        .collect();
    (ids, spans)
}

/// A rect of no size: what a flow outside a frame converts a relative
/// size with — none is ever loaded there — so it shapes at the minimum.
const NO_RECT: Rect = Rect::new(Vec2::ZERO, Vec2::ZERO);

impl Projector {
    /// Record that `dep`, the stage of its unit that shapes its flows, read
    /// every face the font system holds, where one of them looked for its
    /// text there ([`ProjectionInput::LastPass`]). Called once they are
    /// shaped, after what the stage read is recorded. O(the unit's flows).
    fn note_last_pass(&mut self, dep: Dependent) {
        if self
            .units
            .get(&dep.unit)
            .is_some_and(|unit| unit.body.reached_last_pass())
        {
            self.deps.add(dep, ProjectionInput::LastPass);
        }
    }

    /// Mark `dep` to run, in the phase its stage and unit belong to.
    /// O(1).
    pub(crate) fn queue(&self, work: &mut PhaseWork, dep: Dependent) {
        let body = self.units.get(&dep.unit).map(|u| &u.body);
        let path = matches!(body, Some(UnitBody::Line(_)) | Some(UnitBody::Portal(_)));
        let phase = match dep.stage {
            Stage::Carry => CARRY,
            // A section's geometry is its box: due in the sections phase,
            // before its node is measured from it.
            Stage::Geometry if matches!(body, Some(UnitBody::Section(_))) => SECTIONS,
            // A path's is where it leaves its nodes, found for every path
            // before any is laid (#296).
            Stage::Geometry if path => PATHS,
            Stage::Geometry => MEASURE,
            // One phase for both kinds of path: a link switches kind in the
            // paths phase, after what its edit marked was filed here.
            Stage::Place if path => LAY,
            Stage::Ends => ENDS,
            Stage::Hide => HIDE,
            _ => match body {
                Some(UnitBody::Section(_)) if dep.stage == Stage::Resolve => SECTIONS,
                Some(UnitBody::Section(_)) | Some(UnitBody::Ring(_)) => PLACE,
                Some(UnitBody::Line(_)) | Some(UnitBody::Portal(_)) => PATHS,
                None => return,
            },
        };
        if phase < work.phase {
            // A stage marked by work of a later phase: the phases are
            // ordered so that this cannot happen.
            log::error!("projection: {dep:?} marked after its phase");
            debug_assert!(false, "projection: {dep:?} marked after its phase");
            return;
        }
        if !work.queued.insert(dep) {
            return;
        }
        match phase {
            CARRY => {
                let depth = self.nodes.get(&dep.unit).map_or(0, |n| n.depth);
                work.carry.push(Reverse((depth, dep.unit)));
            }
            SECTIONS if dep.stage == Stage::Geometry => work.boxes.push(dep.unit),
            SECTIONS => work.to_resolve.push(dep.unit),
            MEASURE => work.measure.push(dep.unit),
            PLACE => match self.units.get(&dep.unit).map(|u| &u.body) {
                Some(UnitBody::Ring(ring)) => {
                    if let Some(frame) = ring.frame {
                        if work.frames_seen.insert(frame) {
                            work.frames.push(frame);
                        }
                    }
                }
                _ => work.to_place.push(dep.unit),
            },
            PATHS => work.paths.push(dep.unit),
            LAY => work.lay.push(dep.unit),
            ENDS => work.ends.push(dep.unit),
            _ => work.hide.push(dep.unit),
        }
    }

    /// Mark every piece of work that read `input`. O(those).
    pub(crate) fn mark(&self, work: &mut PhaseWork, input: ProjectionInput) {
        if let ProjectionInput::Geometry(id) | ProjectionInput::Reach(id) = input {
            work.note_region(id);
        }
        for &dep in self.deps.dependents(&input) {
            self.queue(work, dep);
        }
    }

    /// Run every phase over what `work` holds marked.
    pub(crate) fn run_phases(&mut self, doc: &Document, work: &mut PhaseWork, fonts: &mut FontSystemLease) {
        let tree = doc.tree();
        work.phase = CARRY;
        while let Some(Reverse((_, id))) = work.carry.pop() {
            if work.take(Dependent::new(id, Stage::Carry)) {
                self.carry(tree, id, work);
            }
        }
        work.phase = SECTIONS;
        while let Some(id) = work.to_resolve.pop() {
            if work.take(Dependent::new(id, Stage::Resolve)) {
                self.section_resolve(tree, id, work, fonts);
            }
        }
        while let Some(id) = work.boxes.pop() {
            if work.take(Dependent::new(id, Stage::Geometry)) {
                self.section_geometry(tree, id, work);
            }
        }
        work.phase = MEASURE;
        while let Some(id) = work.measure.pop() {
            if work.take(Dependent::new(id, Stage::Geometry)) {
                self.measure(tree, id, work);
            }
        }
        work.phase = PLACE;
        while let Some(id) = work.to_place.pop() {
            if work.take(Dependent::new(id, Stage::Place)) {
                self.section_place(id, work);
            }
        }
        let mut at = 0;
        while at < work.frames.len() {
            let frame = work.frames[at];
            at += 1;
            self.frame_rings(tree, frame, work, fonts);
        }
        work.phase = PATHS;
        while let Some(id) = work.paths.pop() {
            if work.take(Dependent::new(id, Stage::Resolve)) {
                self.path_resolve(tree, id, work, fonts);
            }
            if work.take(Dependent::new(id, Stage::Geometry)) {
                self.line_ends(tree, id, work);
            }
        }
        work.phase = FANS;
        // The sides first: the portal ends at a node keep clear of the
        // paths leaving it as their sides were just fanned (#394), so a
        // node a side was fanned at, and the far node of each path a fan
        // changed, holds its portal ends again, after.
        let (sides, mut held): (Vec<JunctionKey>, FxHashSet<JunctionKey>) = {
            let (sides, held) = std::mem::take(&mut work.fans)
                .into_iter()
                .partition(|k| k.1.is_some());
            (sides, held.into_iter().collect())
        };
        for key in sides {
            // A path whose fan changed changes its curve at its other end
            // too, where that node's portal ends keep clear of it.
            let far = self.refan(key, work);
            for node in std::iter::once(key.0).chain(far) {
                if self.junctions.contains_key(&(node, None)) {
                    held.insert((node, None));
                }
            }
        }
        work.phase = LAY;
        while let Some(id) = work.lay.pop() {
            if !work.take(Dependent::new(id, Stage::Place)) {
                continue;
            }
            if matches!(self.units.get(&id).map(|u| &u.body), Some(UnitBody::Portal(_))) {
                self.queue(work, Dependent::new(id, Stage::Ends));
            } else {
                self.line_place(tree, id, work, fonts);
                self.queue(work, Dependent::new(id, Stage::Hide));
            }
        }
        // The portal ends of a node after its lines are laid: a line is
        // drawn as portals or not by its lay (#316), so only then is it
        // known which lines the ends keep clear of, and which ends there
        // are.
        work.phase = HELD;
        held.extend(std::mem::take(&mut work.fans));
        for key in held {
            self.refan(key, work);
        }
        work.phase = ENDS;
        while let Some(id) = work.ends.pop() {
            if work.take(Dependent::new(id, Stage::Ends)) {
                self.portal_place(tree, id);
                self.queue(work, Dependent::new(id, Stage::Hide));
            }
        }
        work.phase = HIDE;
        let changed = std::mem::take(&mut work.hiding_changed);
        let mut rects = Vec::new();
        for id in std::mem::take(&mut work.regions_moved) {
            self.moved.insert(id);
            if !changed.contains(&id) {
                self.rehide(id, false, &mut rects);
            }
        }
        for id in changed {
            self.rehide(id, true, &mut rects);
        }
        self.path_cells.each_meeting(&rects, |path| {
            self.queue(work, Dependent::new(path, Stage::Hide));
        });
        while let Some(id) = work.hide.pop() {
            if work.take(Dependent::new(id, Stage::Hide)) {
                self.hide(id);
            }
        }
        work.phase = DONE;
    }

    /// Phase A0 for a node: its palette binding, effective opacity and
    /// zoom window, from its own fields and its parent's carried facts
    /// (ruling R16 on #282: carried down, never climbed for). Marks the
    /// readers of each that changed. O(1).
    fn carry(&mut self, tree: &Tree<DocElement>, id: NodeId, work: &mut PhaseWork) {
        let Some(DocElement::Node(data)) = element(tree, id) else {
            return;
        };
        let Some(state) = self.nodes.get(&id) else {
            return;
        };
        let parent = state.parent.and_then(|p| self.nodes.get(&p).map(|s| (p, s)));
        let mut reads = Vec::new();
        let binding = carry_binding(
            tree,
            id,
            parent.and_then(|(_, s)| s.binding),
            &mut Reads(&mut reads),
        );
        let own = own_opacity(data.opacity);
        let opacity = own * parent.map_or(1.0, |(_, s)| s.opacity);
        if let Some((p, _)) = parent {
            reads.push(ProjectionInput::Opacity(p));
        }
        let zoom = data.zoom;
        self.deps.record(Dependent::new(id, Stage::Carry), &reads);
        let Some(state) = self.nodes.get_mut(&id) else {
            return;
        };
        let changed_binding = state.binding != binding;
        let changed_opacity = state.opacity != opacity;
        let changed_zoom = state.zoom != zoom;
        // What it hides reads whether it is drawn at all, and its window
        // (`behind::hide`), never how opaque it is.
        if (state.opacity > 0.0) != (opacity > 0.0) || changed_zoom {
            work.hiding_changed.insert(id);
        }
        state.carried_from = Some((own, zoom));
        state.binding = binding;
        state.opacity = opacity;
        state.zoom = zoom;
        if changed_binding {
            self.mark(work, ProjectionInput::Doc(DocInput::Binding(id)));
        }
        if changed_opacity {
            self.mark(work, ProjectionInput::Opacity(id));
        }
        if changed_zoom {
            self.mark(work, ProjectionInput::Visibility(id));
        }
    }

    /// Phase A1 for a section: its spans resolved with its node's carried
    /// binding, shaped again only when its shape key changed, and its box
    /// within its node. Marks what read its box when it changed, and its
    /// own placement.
    fn section_resolve(
        &mut self,
        tree: &Tree<DocElement>,
        id: NodeId,
        work: &mut PhaseWork,
        fonts: &mut FontSystemLease,
    ) {
        let Some(DocElement::Section(data)) = element(tree, id) else {
            return;
        };
        let Some(node) = self.units.get(&id).map(|u| u.node) else {
            return;
        };
        let binding = Binding::Carried(self.nodes.get(&node).and_then(|n| n.binding));
        let mut reads = Vec::new();
        let (ids, spans) = resolve_spans(tree, id, binding, NO_RECT, &mut reads);
        let key = BoxKey {
            spans,
            min: data.min_size,
            align: data.align.unwrap_or(Align::Left),
        };
        let own = OwnFields::of(&DocElement::Section(data.clone()));
        self.deps.record(Dependent::new(id, Stage::Resolve), &reads);
        let Some(unit) = self.units.get_mut(&id) else {
            return;
        };
        unit.own = own;
        let UnitBody::Section(state) = &mut unit.body else {
            return;
        };
        shaped_box(&mut state.flow, key, &mut self.shapes, fonts);
        state.text = state.flow.as_ref().and_then(|f| f.shaped.text_box());
        unit.slots[0].element = Some(id);
        unit.slots[0].spans = ids;
        self.note_last_pass(Dependent::new(id, Stage::Resolve));
        self.queue(work, Dependent::new(id, Stage::Geometry));
        self.queue(work, Dependent::new(id, Stage::Place));
    }

    /// A section's box within its node: its offset, its shaped size. What
    /// a nudge of the section runs, and nothing before it: an offset is
    /// read here, never by its resolution. Marks what read its box, its
    /// node's measure, and its own placement, when the box changed. O(1).
    fn section_geometry(&mut self, tree: &Tree<DocElement>, id: NodeId, work: &mut PhaseWork) {
        let Some(DocElement::Section(data)) = element(tree, id) else {
            return;
        };
        let offset = geometry::usable_point(data.offset);
        let Some(unit) = self.units.get_mut(&id) else {
            return;
        };
        let UnitBody::Section(state) = &mut unit.body else {
            return;
        };
        let size = state.flow.as_ref().map_or(Vec2::ZERO, |f| f.shaped.size);
        let local = Some(Rect::new(offset, size));
        if state.local == local {
            return;
        }
        state.local = local;
        self.mark(work, ProjectionInput::Geometry(id));
        self.queue(work, Dependent::new(id, Stage::Place));
    }

    /// Phase A2 for a node: its shape, and its drawn rectangle from its
    /// minimum size and its sections' boxes (D5), and its outline. Marks
    /// what read its geometry when either changed. O(its sections).
    fn measure(&mut self, tree: &Tree<DocElement>, id: NodeId, work: &mut PhaseWork) {
        let Some(DocElement::Node(data)) = element(tree, id) else {
            return;
        };
        if !self.nodes.contains_key(&id) {
            return;
        }
        let mut reads = vec![ProjectionInput::Doc(DocInput::Row(id))];
        let shape = resolve_node(tree, id, &mut Reads(&mut reads)).shape;
        let arena = tree.arena();
        let sections: Vec<NodeId> = id
            .children(arena)
            .take_while(|&c| arena[c].get().kind() == DocKind::Section)
            .collect();
        let extents: Vec<Vec2> = sections
            .iter()
            .filter_map(|&s| {
                reads.push(ProjectionInput::Geometry(s));
                match &self.units.get(&s)?.body {
                    UnitBody::Section(section) => section.local.map(|r| r.max()),
                    _ => None,
                }
            })
            .collect();
        let rect = drawn_rect(data.position, data.min_size, extents.into_iter());
        self.deps.record(Dependent::new(id, Stage::Geometry), &reads);
        let Some(state) = self.nodes.get_mut(&id) else {
            return;
        };
        if state.rect == rect && state.shape == shape {
            return;
        }
        let resized = state.rect.size != rect.size;
        state.rect = rect;
        state.shape = shape;
        state.outline = outline(rect, shape);
        self.bodies.set(id, rect, geometry::node_shape(shape));
        self.mark(work, ProjectionInput::Geometry(id));
        if resized {
            self.mark(work, ProjectionInput::Size(id));
        }
    }

    /// Phase B for a section: its run at its node's position plus its
    /// offset, in its node's opacity and zoom window.
    fn section_place(&mut self, id: NodeId, work: &mut PhaseWork) {
        let Some(unit) = self.units.get(&id) else {
            return;
        };
        let node = unit.node;
        let reads = [
            ProjectionInput::Geometry(node),
            ProjectionInput::Opacity(node),
            ProjectionInput::Visibility(node),
        ];
        self.deps.record(Dependent::new(id, Stage::Place), &reads);
        let Some(n) = self.nodes.get(&node) else {
            return;
        };
        let (origin, opacity, zoom) = (n.rect.origin, n.opacity, n.zoom);
        let Some(unit) = self.units.get_mut(&id) else {
            return;
        };
        let UnitBody::Section(state) = &mut unit.body else {
            return;
        };
        let want = match (&state.flow, state.local) {
            (Some(flow), Some(local)) => run_data(
                RunShape::Box(flow.shaped.clone()),
                origin + local.origin,
                opacity,
                zoom,
            ),
            _ => None,
        };
        // Where its text is drawn, what its node's region is made of: its
        // node finds the paths behind it again when that moved (#332).
        let drawn = state
            .local
            .zip(state.text)
            .map(|(local, text)| Rect::new(origin + local.origin + text.origin, text.size));
        if state.drawn != drawn {
            state.drawn = drawn;
            work.note_region(node);
        }
        unit.slots[0].want = want;
    }

    /// Phase B for a frame: each of its rings that is marked, in order, so
    /// a ring is placed after every ring inside it.
    fn frame_rings(
        &mut self,
        tree: &Tree<DocElement>,
        frame: NodeId,
        work: &mut PhaseWork,
        fonts: &mut FontSystemLease,
    ) {
        if element(tree, frame).is_none() {
            return;
        }
        let rings: Vec<NodeId> = frame.children(tree.arena()).collect();
        for ring in rings {
            if work.take(Dependent::new(ring, Stage::Resolve)) {
                self.ring_resolve(tree, ring, work);
            }
            if work.take(Dependent::new(ring, Stage::Shape)) {
                self.ring_shape(ring, work, fonts);
            }
            if work.take(Dependent::new(ring, Stage::Place)) {
                self.ring_place(tree, ring, work, fonts);
            }
        }
    }

    /// A ring's resolution: its spans' styles and its own text style, with
    /// its node's carried binding; sizes stay relative.
    fn ring_resolve(&mut self, tree: &Tree<DocElement>, id: NodeId, work: &mut PhaseWork) {
        let Some(node) = self.units.get(&id).map(|u| u.node) else {
            return;
        };
        let binding = Binding::Carried(self.nodes.get(&node).and_then(|n| n.binding));
        let mut reads = vec![ProjectionInput::Doc(DocInput::Row(id))];
        let ids = spans_of(tree, id);
        let spans: Vec<(String, ResolvedText)> = ids
            .iter()
            .map(|&span| {
                let style = resolve_text_in(tree, span, binding, &mut Reads(&mut reads));
                (span_text(tree, span), style)
            })
            .collect();
        let text = resolve_text_in(tree, id, binding, &mut Reads(&mut reads));
        self.deps.record(Dependent::new(id, Stage::Resolve), &reads);
        let Some(unit) = self.units.get_mut(&id) else {
            return;
        };
        let UnitBody::Ring(state) = &mut unit.body else {
            return;
        };
        state.spans = spans;
        state.text = Some(text);
        unit.own = OwnFields::Ring;
        unit.slots[0].element = Some(id);
        unit.slots[0].spans = ids;
        self.queue(work, Dependent::new(id, Stage::Shape));
    }

    /// A ring's shaping: its relative sizes in points of its node's drawn
    /// rectangle (#241 amendment 1), shaped again only when that key
    /// changed — a node resized reshapes its rings, a node moved does not.
    fn ring_shape(&mut self, id: NodeId, work: &mut PhaseWork, fonts: &mut FontSystemLease) {
        let Some(unit) = self.units.get(&id) else {
            return;
        };
        let node = unit.node;
        let Some(rect) = self.nodes.get(&node).map(|n| n.rect) else {
            return;
        };
        let UnitBody::Ring(state) = &unit.body else {
            return;
        };
        let relative = state
            .spans
            .iter()
            .any(|(_, s)| matches!(s.size, FontSize::Rel(_)));
        // A relative size is taken of the node's drawn size, never of
        // where it is: a node moved, not resized, shapes nothing.
        let reads: Vec<ProjectionInput> = if relative {
            vec![ProjectionInput::Size(node)]
        } else {
            Vec::new()
        };
        // The key it was shaped from, when it holds these texts at these
        // sizes in points: a resize that keeps `min(w, h)` changes no
        // size, and is found so without cloning a span's text.
        let same_key = state.flow.flow.as_ref().is_some_and(|flow| {
            flow.key.spans.len() == state.spans.len()
                && flow
                    .key
                    .spans
                    .iter()
                    .zip(&state.spans)
                    .all(|((kt, ks), (t, s))| kt == t && *ks == in_points(s.clone(), rect))
        });
        self.deps.record(Dependent::new(id, Stage::Shape), &reads);
        if !same_key {
            #[cfg(test)]
            self.key_builds.push(id);
            let key = RunKey {
                spans: state
                    .spans
                    .iter()
                    .map(|(t, s)| (t.clone(), in_points(s.clone(), rect)))
                    .collect(),
            };
            let Some(unit) = self.units.get_mut(&id) else {
                return;
            };
            let UnitBody::Ring(state) = &mut unit.body else {
                return;
            };
            shaped_run(&mut state.flow.flow, key, &mut self.shapes, fonts);
        }
        self.note_last_pass(Dependent::new(id, Stage::Shape));
        // Its placement reads its own text style, which its resolution
        // may have changed with the key unchanged.
        self.queue(work, Dependent::new(id, Stage::Place));
    }

    /// A ring's placement: around its node's outline, grown past the rings
    /// inside it as they were placed, by its frame's and its own layout,
    /// in its node's opacity and zoom window. A ring of a frame that is
    /// not drawn draws nothing. Marks the ring just outside it when its
    /// extent (its line height, what it was pushed out by to clear its
    /// outline, and those inside it) changed. O(its run),
    /// reading one ring inside it, never all of them.
    fn ring_place(
        &mut self,
        tree: &Tree<DocElement>,
        id: NodeId,
        work: &mut PhaseWork,
        fonts: &mut FontSystemLease,
    ) {
        let Some(unit) = self.units.get(&id) else {
            return;
        };
        let node = unit.node;
        let UnitBody::Ring(state) = &unit.body else {
            return;
        };
        let Some(frame_id) = state.frame else {
            return;
        };
        let Some(n) = self.nodes.get(&node) else {
            return;
        };
        let (rect, node_outline, opacity, zoom, binding) = (n.rect, n.outline, n.opacity, n.zoom, n.binding);
        let mut reads = vec![
            ProjectionInput::Geometry(node),
            ProjectionInput::Opacity(node),
            ProjectionInput::Visibility(node),
            ProjectionInput::Inner(id),
        ];
        let frame = resolve_frame(tree, frame_id, &mut Reads(&mut reads));
        let ring = resolve_ring_in(tree, id, Binding::Carried(binding), &mut Reads(&mut reads));
        // What the rings inside it take: the extent of the nearest ring
        // before it, which carries every ring inside that one.
        let mut inner = (0.0f32, 0u32);
        let mut before = tree.node(id).and_then(|n| n.previous_sibling());
        while let Some(prev) = before {
            if let Some(UnitBody::Ring(r)) = self.units.get(&prev).map(|u| &u.body) {
                reads.push(ProjectionInput::Geometry(prev));
                inner = r.extent.unwrap_or(inner);
                break;
            }
            before = tree.node(prev).and_then(|n| n.previous_sibling());
        }
        let text = state.text.clone().map(|t| in_points(t, rect));
        let resolved = RingResolved {
            frame: frame.clone(),
            ring: ring.clone(),
        };
        let input = state.flow.flow.as_ref().map(|f| f.shaped.clone());
        let prev = state.flow.placed.clone();
        let mut was_inked = state.inked.clone();
        self.deps.record(Dependent::new(id, Stage::Place), &reads);
        let placed = match (frame.visible, input, text) {
            (true, Some(input), Some(text)) => {
                let layout = RingLayout::of(&ring);
                let grown = clearance(frame.inset, frame.gap, inner);
                // A directional ring keeps its outline's corners (#324).
                let path = if layout.directional.is_set() && matches!(ring.fit, FitMode::Repeat) {
                    offset_keeping_corners(&node_outline, grown)
                } else {
                    offset_outline(&node_outline, grown)
                };
                // A `repeat` ring is laid clear of its outline by its
                // inks (ruling B52.2), so a text's are read before it is.
                let clear = matches!(ring.fit, FitMode::Repeat) && !layout.directional.is_set();
                let inked = clear.then(|| ring_inked(&input, true, was_inked.take(), fonts));
                let params = (&path, frame.start, frame.direction, &ring.fit, &layout, &text);
                let (replaced, placed, last_pass) = memo::placed(&input, &params, || {
                    if let Some(inked) = &inked {
                        let (start, direction) = (frame.start, frame.direction);
                        return place_ring_clear(
                            &input, inked, &path, start, direction, &layout, &text, fonts,
                        );
                    }
                    place_on_closed(
                        &input,
                        &path,
                        frame.start,
                        frame.direction,
                        &ring.fit,
                        &layout,
                        true,
                        &text,
                        fonts,
                    )
                });
                was_inked = inked.map(|inked| (input.clone(), inked)).or(was_inked);
                // A filler or a side ornament, shaped as it is placed.
                if last_pass {
                    self.deps
                        .add(Dependent::new(id, Stage::Place), ProjectionInput::LastPass);
                }
                Some(settle(prev.as_ref(), &input, replaced, placed))
            }
            _ => None,
        };
        // What it takes: its line height, and how far outside its outline
        // it was laid.
        let thickness = placed
            .as_ref()
            .map_or(0.0, |p| p.run.line_height + p.placed.pushed);
        let extent = (inner.0 + thickness, inner.1 + 1);
        // Its inks, what its node's paths stop at (#296).
        let inked = placed
            .as_ref()
            .map(|p| ring_inked(&p.run, Arc::ptr_eq(&p.run, &p.input), was_inked, fonts));
        let inks: Vec<Rect> = match (&placed, &inked) {
            (Some(p), Some(run)) => placed_inks(run, &p.placed).collect(),
            _ => Vec::new(),
        };
        let ink = inks.iter().copied().reduce(|a, b| a.union(&b));
        let Some(unit) = self.units.get_mut(&id) else {
            return;
        };
        let UnitBody::Ring(state) = &mut unit.body else {
            return;
        };
        let changed = state.extent != Some(extent);
        // Every ink, not only their box: a connector's end gap is measured
        // to the nearest one, and a respaced ring moves its inks along a
        // straight side and keeps its box.
        let reach_changed = state.inks != inks;
        state.extent = Some(extent);
        state.ink = ink;
        state.inks = inks;
        state.inked = placed
            .as_ref()
            .zip(inked)
            .map(|(p, inked)| (p.run.clone(), inked));
        state.visible = frame.visible;
        state.resolved = Some(resolved);
        unit.slots[0].want = placed.as_ref().and_then(|p| {
            run_data(
                RunShape::Path {
                    run: p.run.clone(),
                    placed: p.placed.clone(),
                },
                Vec2::ZERO,
                opacity,
                zoom,
            )
        });
        state.flow.placed = placed;
        if changed {
            self.mark(work, ProjectionInput::Geometry(id));
        }
        if reach_changed {
            self.mark(work, ProjectionInput::Reach(node));
        }
    }

    /// Phase C, resolution, for a connector or a link: whether it is
    /// drawn — its `visible`, both its ends drawn — and its flows'
    /// texts, shaped again where their keys changed. A link that switched
    /// kind retires the slots of its old kind.
    fn path_resolve(
        &mut self,
        tree: &Tree<DocElement>,
        id: NodeId,
        work: &mut PhaseWork,
        fonts: &mut FontSystemLease,
    ) {
        let Some(owner) = self.units.get(&id).map(|u| u.node) else {
            return;
        };
        let Some(el) = element(tree, id) else {
            return;
        };
        let portal =
            matches!(el, DocElement::Link(link) if link.kind == crate::document::values::LinkKind::Portal);
        let ends = match el {
            DocElement::Connector(_) => self.nodes.get(&owner).and_then(|n| n.parent).map(|p| (p, owner)),
            DocElement::Link(link) => Some((owner, link.to)),
            _ => None,
        };
        let visible = el.as_path().is_some_and(|p| p.visible);
        let own = OwnFields::of(el);
        if let Some(unit) = self.units.get_mut(&id) {
            unit.own = own;
        }
        let mut reads = Vec::new();
        match (el, ends) {
            // A link reads whether the node it leads to is drawn.
            (DocElement::Link(_), Some((_, to))) => reads.push(ProjectionInput::Visibility(to)),
            // A connector reads which node its own node hangs from, root
            // or not: its own node's parent, never that parent's row.
            (DocElement::Connector(_), _) => reads.push(ProjectionInput::Parent(owner)),
            _ => {}
        }
        let drawn = ends
            .is_some_and(|(from, to)| self.nodes.contains_key(&from) && self.nodes.contains_key(&to))
            && (portal || visible);
        let binding = Binding::Carried(self.nodes.get(&owner).and_then(|n| n.binding));
        // A path not drawn, or of the other kind now, leaves no end at a
        // junction.
        let was_portal = matches!(self.units.get(&id).map(|u| &u.body), Some(UnitBody::Portal(_)));
        if !drawn || was_portal != portal {
            self.leave_junctions(id, work);
            self.unhide(id);
        }
        // A link that switched kind takes on the other kind's slots, and
        // its old kind's labels leave the label index.
        let mut old_labels: [Option<NodeId>; 2] = [None, None];
        if let Some(unit) = self.units.get_mut(&id) {
            let is_portal = matches!(unit.body, UnitBody::Portal(_));
            if is_portal != portal {
                old_labels = match &unit.body {
                    UnitBody::Line(line) => [line.label.id, None],
                    UnitBody::Portal(p) => [p.end[0].label.id, p.end[1].label.id],
                    _ => [None, None],
                };
                let body = if portal {
                    UnitBody::Portal(Box::default())
                } else {
                    UnitBody::Line(Box::default())
                };
                unit.rebody(body);
            }
        }
        for label in old_labels.into_iter().flatten() {
            if self.label_hosts.get(&label) == Some(&id) {
                self.label_hosts.remove(&label);
            }
        }
        if !drawn {
            self.deps.record(Dependent::new(id, Stage::Resolve), &reads);
            self.deps.clear(Dependent::new(id, Stage::Geometry));
            self.deps.clear(Dependent::new(id, Stage::Place));
            // Its labels are not drawn either, so they leave the label
            // index: a label of a path not drawn has no position. They
            // keep their ids, so drawing the path again indexes them anew.
            let mut labels: [Option<NodeId>; 2] = [None, None];
            if let Some(unit) = self.units.get_mut(&id) {
                for slot in &mut unit.slots {
                    slot.want = None;
                }
                // Nor does it keep its shapings — a line's body, caps and
                // label, a portal's markers and labels. It reads no text
                // while it is not drawn, so it reads no installed family,
                // and a rescan that finds one does not reach it
                // (`Projector::update_faces`): kept, a shaping in the
                // stand-in would be found again by its unchanged key when
                // the path is drawn again. Dropped, it shapes anew then, in
                // the faces the font system has then (#329, the review of
                // #390). Once per hide and show.
                unit.body.forget_shapings();
                match &mut unit.body {
                    UnitBody::Line(line) => {
                        line.drawn = false;
                        line.ends = ends;
                        labels = [line.label.id, None];
                    }
                    UnitBody::Portal(p) => {
                        p.drawn = false;
                        p.ends = ends;
                        labels = [p.end[0].label.id, p.end[1].label.id];
                    }
                    _ => {}
                }
            }
            for label in labels.into_iter().flatten() {
                if self.label_hosts.get(&label) == Some(&id) {
                    self.label_hosts.remove(&label);
                }
            }
            return;
        }
        if portal {
            self.portal_resolve(tree, id, ends, binding, reads, fonts);
        } else {
            self.line_resolve(tree, id, ends, binding, reads, fonts);
        }
        self.note_last_pass(Dependent::new(id, Stage::Resolve));
        self.queue(work, Dependent::new(id, Stage::Geometry));
    }

    /// [`Self::path_resolve`] for a connector or a line link.
    fn line_resolve(
        &mut self,
        tree: &Tree<DocElement>,
        id: NodeId,
        ends: Option<(NodeId, NodeId)>,
        binding: Binding,
        mut reads: Vec<ProjectionInput>,
        fonts: &mut FontSystemLease,
    ) {
        let resolved = resolve_path(tree, id, &mut Reads(&mut reads));
        let text = resolve_text_in(tree, id, binding, &mut Reads(&mut reads));
        let beyond = resolve_portal_beyond(tree, &mut Reads(&mut reads));
        let arena = tree.arena();
        let mut caps = [None, None];
        let mut label = None;
        for child in id.children(arena) {
            match arena[child].get().kind() {
                DocKind::CapStart => caps[0] = Some(child),
                DocKind::CapEnd => caps[1] = Some(child),
                DocKind::Label => label = Some(child),
                _ => {}
            }
        }
        let (body_ids, body_spans) = match &resolved.content {
            Content::Spans => resolve_spans(tree, id, binding, NO_RECT, &mut reads),
            Content::Text(content) => (
                Vec::new(),
                vec![(content.clone(), in_points(text.clone(), NO_RECT))],
            ),
        };
        let cap_flows: Vec<Option<CapSpans>> = caps
            .iter()
            .map(|cap| {
                cap.map(|cap| {
                    let (ids, spans) = resolve_spans(tree, cap, binding, NO_RECT, &mut reads);
                    (cap, ids, spans)
                })
            })
            .collect();
        let label_flow = label.map(|label| {
            let (ids, spans) = resolve_spans(tree, label, binding, NO_RECT, &mut reads);
            (label, ids, spans)
        });
        self.deps.record(Dependent::new(id, Stage::Resolve), &reads);
        let Some(unit) = self.units.get_mut(&id) else {
            return;
        };
        let UnitBody::Line(line) = &mut unit.body else {
            return;
        };
        line.ends = ends;
        line.drawn = true;
        line.resolved = Some((resolved, text));
        line.beyond = beyond;
        line.flows[0].id = Some(id);
        shaped_run(
            &mut line.flows[0].flow,
            RunKey { spans: body_spans },
            &mut self.shapes,
            fonts,
        );
        unit.slots[0].element = Some(id);
        unit.slots[0].spans = body_ids;
        for (k, cap) in cap_flows.into_iter().enumerate() {
            let flow = &mut line.flows[k + 1];
            match cap {
                Some((cap, ids, spans)) => {
                    flow.id = Some(cap);
                    shaped_run(&mut flow.flow, RunKey { spans }, &mut self.shapes, fonts);
                    unit.slots[k + 1].element = Some(cap);
                    unit.slots[k + 1].spans = ids;
                }
                None => {
                    *flow = PathFlow::default();
                    unit.slots[k + 1].element = None;
                    unit.slots[k + 1].spans.clear();
                }
            }
        }
        let old_label = line.label.id;
        match label_flow {
            Some((label, ids, spans)) => {
                line.label.id = Some(label);
                shaped_box(
                    &mut line.label.flow,
                    BoxKey {
                        spans,
                        min: None,
                        align: Align::Center,
                    },
                    &mut self.shapes,
                    fonts,
                );
                unit.slots[3].element = Some(label);
                unit.slots[3].spans = ids;
            }
            None => {
                line.label = LabelState::default();
                unit.slots[3].element = None;
                unit.slots[3].spans.clear();
            }
        }
        let new_label = line.label.id;
        self.relabel(id, old_label, new_label);
    }

    /// Keep the label index in step with a unit's label changing from
    /// `old` to `new`.
    fn relabel(&mut self, host: NodeId, old: Option<NodeId>, new: Option<NodeId>) {
        if old != new {
            if let Some(old) = old {
                self.label_hosts.remove(&old);
            }
        }
        if let Some(new) = new {
            self.label_hosts.insert(new, host);
        }
    }

    /// [`Self::path_resolve`] for a portal link: each end's marker text and
    /// label. A portal end's placement fields are read when it is placed,
    /// never here, and a touch of an end seeds its link's placement alone
    /// (`touch_stage`), so a marker drag resolves no text.
    fn portal_resolve(
        &mut self,
        tree: &Tree<DocElement>,
        id: NodeId,
        ends: Option<(NodeId, NodeId)>,
        binding: Binding,
        mut reads: Vec<ProjectionInput>,
        fonts: &mut FontSystemLease,
    ) {
        reads.push(ProjectionInput::Doc(DocInput::Row(id)));
        let arena = tree.arena();
        let end_ids: Vec<NodeId> = id
            .children(arena)
            .filter(|&c| arena[c].get().kind() == DocKind::PortalEnd)
            .collect();
        type Resolved = (
            NodeId,
            Vec<NodeId>,
            Vec<(String, ResolvedText)>,
            Option<(NodeId, Vec<NodeId>, Vec<(String, ResolvedText)>)>,
        );
        let mut resolved_ends: [Option<Resolved>; 2] = [None, None];
        for &end in &end_ids {
            let k = usize::from(arena[end].get().channel() == 1);
            let content = resolve_portal_end(
                tree,
                end,
                &mut Filtered {
                    reads: &mut reads,
                    drop: |i| matches!(i, DocInput::Placement(_)),
                },
            )
            .content;
            let text = resolve_text_in(tree, end, binding, &mut Reads(&mut reads));
            let (marker_ids, marker_spans) = match content {
                Content::Spans => resolve_spans(tree, end, binding, NO_RECT, &mut reads),
                Content::Text(content) => (Vec::new(), vec![(content, in_points(text, NO_RECT))]),
            };
            let label = end
                .children(arena)
                .find(|&c| arena[c].get().kind() == DocKind::Label)
                .map(|label| {
                    let (ids, spans) = resolve_spans(tree, label, binding, NO_RECT, &mut reads);
                    (label, ids, spans)
                });
            resolved_ends[k] = Some((end, marker_ids, marker_spans, label));
        }
        self.deps.record(Dependent::new(id, Stage::Resolve), &reads);
        let Some(unit) = self.units.get_mut(&id) else {
            return;
        };
        let UnitBody::Portal(portal) = &mut unit.body else {
            return;
        };
        portal.ends = ends;
        portal.drawn = true;
        let mut relabels = Vec::new();
        for (k, resolved) in resolved_ends.into_iter().enumerate() {
            let state: &mut EndState = &mut portal.end[k];
            let old_label = state.label.id;
            match resolved {
                Some((end, marker_ids, marker_spans, label)) => {
                    state.marker.id = Some(end);
                    shaped_run(
                        &mut state.marker.flow,
                        RunKey { spans: marker_spans },
                        &mut self.shapes,
                        fonts,
                    );
                    unit.slots[2 * k].element = Some(end);
                    unit.slots[2 * k].spans = marker_ids;
                    match label {
                        Some((label, ids, spans)) => {
                            state.label.id = Some(label);
                            shaped_box(
                                &mut state.label.flow,
                                BoxKey {
                                    spans,
                                    min: None,
                                    align: Align::Center,
                                },
                                &mut self.shapes,
                                fonts,
                            );
                            unit.slots[2 * k + 1].element = Some(label);
                            unit.slots[2 * k + 1].spans = ids;
                        }
                        None => {
                            state.label = LabelState::default();
                            unit.slots[2 * k + 1].element = None;
                            unit.slots[2 * k + 1].spans.clear();
                        }
                    }
                }
                None => {
                    *state = EndState::default();
                    unit.slots[2 * k].element = None;
                    unit.slots[2 * k + 1].element = None;
                }
            }
            relabels.push((old_label, portal.end[k].label.id));
        }
        for (old, new) in relabels {
            self.relabel(id, old, new);
        }
    }

    /// Phase C for a connector's or line link's geometry (#296): where it
    /// leaves each of its nodes — the side of the node's reach box its
    /// `anchors` name, or that faces the other end; the side's midpoint
    /// and normal — and how far it must turn from a neighbor leaving the
    /// same point. Marks the junctions an end moved at, so the paths
    /// that share them are laid again, and queues its own lay. O(1).
    fn line_ends(&mut self, tree: &Tree<DocElement>, id: NodeId, work: &mut PhaseWork) {
        let Some((anchors, via, straight, far)) = element(tree, id)
            .and_then(DocElement::as_path)
            .map(|p| (p.anchors, p.control_points.clone(), p.straight, p.far))
        else {
            return;
        };
        let Some(UnitBody::Line(line)) = self.units.get(&id).map(|u| &u.body) else {
            self.portal_ends(tree, id, work);
            return;
        };
        let Some((from, to)) = line.ends.filter(|_| line.drawn) else {
            return;
        };
        self.deps.record(
            Dependent::new(id, Stage::Geometry),
            &[
                ProjectionInput::Geometry(from),
                ProjectionInput::Geometry(to),
                ProjectionInput::Reach(from),
                ProjectionInput::Reach(to),
            ],
        );
        let (Some(a), Some(b)) = (self.reach(from), self.reach(to)) else {
            return;
        };
        // How far apart two paths' first glyphs must leave one point to
        // clear each other by this one's own gap, and how far its first two
        // glyphs reach, which leave along its side before it bends.
        let (gap, size) = gap_and_size(line);
        // Two first glyphs leave the point side by side or across a slope,
        // where an upright box reaches as far as its diagonal.
        let diagonal = size * std::f32::consts::SQRT_2;
        let spread = geometry::spread(gap, diagonal);
        let clear = gap + diagonal;
        let lead = 2.0 * (gap + size);
        let ends = [(from, a, anchors.0, b), (to, b, anchors.1, a)];
        let attach = ends.map(|(node, own, anchor, other)| {
            let side = geometry::side_toward(own, anchor, other.center());
            let (point, normal) = geometry::side_point(own, side);
            Attach {
                node,
                side,
                point,
                normal,
                spread,
                clear,
                lead,
            }
        });
        let Some(UnitBody::Line(line)) = self.units.get_mut(&id).map(|u| &mut u.body) else {
            return;
        };
        let [start, end] = attach.map(|a| a.point.as_dvec2());
        line.apart = far || start.distance(end) > f64::from(line.beyond);
        let apart = line.apart;
        if apart {
            line.fans = Default::default();
        }
        let old = std::mem::replace(&mut line.attach, attach.map(Some));
        (line.via, line.straight) = (via, straight);
        let key = |a: &Attach| (a.node, Some(a.side));
        // Both its junctions are fanned again, whatever changed: how its
        // neighbors there keep clear of it reads its whole curve.
        // A far line holds no place there: its voice takes the room the
        // lines drawn along their paths leave (#427).
        for (was, now) in old.into_iter().zip(attach) {
            // The side it left, unless its other end is there now.
            if let Some(was) = was.filter(|w| apart || attach.iter().all(|a| key(a) != key(w))) {
                self.unjoin(key(&was), id, work);
            }
            if !apart {
                self.join(key(&now), id, work);
            }
        }
        self.queue(work, Dependent::new(id, Stage::Place));
    }

    /// Take the path `id` out of every junction it has an end at, each to
    /// be fanned again, and a line drawn as portals (#316) back to none.
    /// O(the paths there).
    pub(crate) fn leave_junctions(&mut self, id: NodeId, work: &mut PhaseWork) {
        self.come_near(id, work);
        let keys: Vec<JunctionKey> = match self.units.get_mut(&id).map(|u| &mut u.body) {
            Some(UnitBody::Line(line)) => std::mem::take(&mut line.attach)
                .iter()
                .flatten()
                .map(|a| (a.node, Some(a.side)))
                .collect(),
            Some(UnitBody::Portal(portal)) => std::mem::take(&mut portal.at)
                .iter()
                .flatten()
                .map(|a| (a.node, None))
                .collect(),
            _ => return,
        };
        for key in keys {
            self.unjoin(key, id, work);
        }
    }

    /// Take the path `id` out of the junction `key`, to be fanned again.
    /// O(1).
    pub(crate) fn unjoin(&mut self, key: JunctionKey, id: NodeId, work: &mut PhaseWork) {
        if let Some(joined) = self.junctions.get_mut(&key) {
            joined.remove(&id);
            if joined.is_empty() {
                self.junctions.remove(&key);
            }
        }
        work.fans.insert(key);
    }

    /// Put the path `id` in the junction `key`, to be fanned again.
    /// O(1).
    fn join(&mut self, key: JunctionKey, id: NodeId, work: &mut PhaseWork) {
        self.junctions.entry(key).or_default().insert(id);
        work.fans.insert(key);
    }

    /// The box `node`'s paths attach to (#296): the box round its drawn
    /// rings' inks, or its drawn rectangle where it draws no ring. `None`
    /// for a node not drawn. O(its units).
    pub(crate) fn reach(&self, node: NodeId) -> Option<Rect> {
        let n = self.nodes.get(&node)?;
        let rings = n
            .units
            .iter()
            .filter_map(|u| match self.units.get(u).map(|u| &u.body) {
                Some(UnitBody::Ring(ring)) => ring.ink,
                _ => None,
            });
        Some(rings.reduce(|a, b| a.union(&b)).unwrap_or(n.rect))
    }

    /// How far past `node`'s outline, out along `normal`, the box of a
    /// portal's `marker` stands before its own offset (#421): so that the
    /// marker's ink, not its box, is past the box round the node's rings'
    /// inks by the marker's own gap, as a line's end keeps its own from
    /// them, and by [`MARKER_AIR`] of its size where the font sets it
    /// nearer than that. Negative where the marker's box is the larger.
    /// O(its units, and the marker's glyphs).
    pub(crate) fn stand_off(&self, node: NodeId, marker: &ShapedRun, normal: Vec2) -> f32 {
        let (Some(reach), Some(n)) = (self.reach(node), self.nodes.get(&node)) else {
            return 0.0;
        };
        let (before, past) = (n.rect.origin - reach.origin, reach.max() - n.rect.max());
        let side = |n: f32, before: f32, past: f32| n * n * if n < 0.0 { before } else { past }.max(0.0);
        let rings = side(normal.x, before.x, past.x) + side(normal.y, before.y, past.y);
        let Some((gap, size)) = pattern_gap(marker, 0.0) else {
            return rings;
        };
        let placed = place_at_point(marker, Vec2::ZERO);
        let inks = placed.glyphs.iter().filter_map(|g| glyph_ink(marker, g));
        let Some(ink) = inks.reduce(|a, b| a.union(&b)) else {
            return rings;
        };
        let near = ink.center().dot(normal) - geometry::reach(normal, ink.size);
        rings + gap.max(MARKER_AIR * size) - near - geometry::reach(normal, geometry::marker_size(marker))
    }

    /// The boxes a path's end glyph at `node` keeps its gap from: every
    /// drawn ring's inks, or its drawn rectangle where it draws no ring.
    /// O(its rings' glyphs).
    fn reach_inks(&self, node: NodeId) -> Vec<Rect> {
        let Some(n) = self.nodes.get(&node) else {
            return Vec::new();
        };
        let mut inks = Vec::new();
        for u in &n.units {
            if let Some(UnitBody::Ring(ring)) = self.units.get(u).map(|u| &u.body) {
                inks.extend_from_slice(&ring.inks);
            }
        }
        if inks.is_empty() {
            inks.push(n.rect);
        }
        inks
    }

    /// How far a path's end glyph at `attach` may move back past the
    /// side's midpoint to keep its gap: as far as the reach box lies past
    /// the node's drawn rectangle on that side — through its frame, never
    /// into the node. O(1).
    fn back(&self, attach: &Attach) -> f32 {
        let Some(rect) = self.nodes.get(&attach.node).map(|n| n.rect) else {
            return 0.0;
        };
        let inner = geometry::side_point(rect, attach.side).0;
        (attach.point - inner).dot(attach.normal).max(0.0)
    }

    /// Phase C, between the ends and the lays: fan the junction `key` once
    /// (#296, rule 4). The paths that leave one side of a node are ordered
    /// by their turn toward their other ends (a straight path by its own
    /// direction), given their turns and holds ([`geometry::fan`]), and
    /// untangled along their whole length ([`geometry::untangle`]); the
    /// portal ends with no `border_t` at a node, ordered round its
    /// outline, are held apart there and clear of the ends there with one
    /// and of the paths leaving it ([`geometry::held_clear`], #394) — read
    /// as their sides were last fanned, which phase C fans first. Each
    /// member whose value changed is queued to be laid again, and no
    /// other: a drag that keeps the order lays the dragged path alone.
    ///
    /// Returns the nodes at the other ends of the paths a side's fan
    /// changed, whose curves there changed with it: what phase C holds
    /// the portal ends of again.
    ///
    /// Cost: a side is fanned and untangled whole on every update that
    /// marks it — every frame of a drag of one of its paths' far ends
    /// re-fans and re-untangles all of its siblings, though it lays only
    /// the one dragged. The fan is O(the members, log them); `untangle`
    /// samples every member's whole curve every quarter of its width in
    /// its first round, and in each of at most [`UNTANGLE_ROUNDS`] after
    /// it, the members it halved — each curve to at most the sampling's cap
    /// — each sample measured against the points of each member near it (a
    /// few of each, where the member runs straight), however their widths
    /// differ. Fewer rounds when the members too near in every round to
    /// come are certain, from the samples no halving moves, to be as many
    /// as the fewest so far; members that meet only along curves a halving
    /// moves may take every round, while they stay too near (#346). Portal
    /// ends: O(the members, log them) with no path leaving the node and no
    /// end there with a `border_t`; with one, `held_clear`'s: O(the members
    /// and the walls, log them) while the free stretches between them have
    /// room for the ends facing them. Where one has not, that much and
    /// O(the members log² them) for each time an end on a wall is given a
    /// free place, at most twice an end; and O(the free stretches) for each
    /// end shed, for each round of visits, and for each visit in one of a
    /// stretch left overflowing, whether it sheds or not, unless none has
    /// the room for either of its outermost ends to go. With a path, an
    /// arc-length walk of the outline and a nearest-point search of it for
    /// each sample of each path's curves near it
    /// (`geometry::portal_walls`).
    ///
    /// [`UNTANGLE_ROUNDS`]: geometry::UNTANGLE_ROUNDS
    fn refan(&mut self, key: JunctionKey, work: &mut PhaseWork) -> Vec<NodeId> {
        let Some(members) = self.junctions.get(&key) else {
            return Vec::new();
        };
        let at = |p: &NodeId| self.units.get(p).map(|u| &u.body);
        let (mut changed, mut far): (Vec<NodeId>, Vec<NodeId>) = (Vec::new(), Vec::new());
        match key.1 {
            Some(side) => {
                // Each path's end here and its other end.
                let mut fan: Vec<(NodeId, usize, Attach, Attach, Vec<Vec2>, bool)> = members
                    .iter()
                    .filter_map(|p| match at(p) {
                        Some(UnitBody::Line(line)) => line.attach.iter().enumerate().find_map(|(k, a)| {
                            let (here, there) = (a.as_ref()?, line.attach[1 - k].as_ref()?);
                            (here.node == key.0 && here.side == side)
                                .then(|| (*p, k, *here, *there, line.via.clone(), line.straight))
                        }),
                        _ => None,
                    })
                    .collect();
                // A straight path leaves in its one segment's direction,
                // which no fan turns: the others fan round it.
                let member = |m: &(NodeId, usize, Attach, Attach, Vec<Vec2>, bool)| geometry::FanMember {
                    spread: m.2.spread,
                    clear: m.2.clear,
                    fixed: m.5.then(|| geometry::turn_to(m.2.normal, m.3.point - m.2.point)),
                    chord: m.2.point.distance(m.3.point),
                };
                let hold = geometry::fan_hold(&fan.iter().map(member).collect::<Vec<_>>());
                // In the order each turns toward its other end's lead, seen
                // from where the fan's leads end: the way their curves run;
                // a straight path by the turn it leaves in.
                let lead = fan.iter().map(|m| m.2.lead).fold(0.0_f32, f32::max);
                let order = |m: &(NodeId, usize, Attach, Attach, Vec<Vec2>, bool)| {
                    if m.5 {
                        return geometry::turn_to(m.2.normal, m.3.point - m.2.point);
                    }
                    let from = m.2.point + m.2.normal * (lead + hold);
                    geometry::turn_to(m.2.normal, m.3.point + m.3.normal * m.3.lead - from)
                };
                fan.sort_by(|a, b| order(a).total_cmp(&order(b)).then(a.0.cmp(&b.0)));
                let turns = geometry::fan(&fan.iter().map(member).collect::<Vec<_>>());
                let lanes: Vec<geometry::Lane> = fan
                    .iter()
                    .zip(&turns)
                    .map(|(m, &(turn, hold))| geometry::Lane {
                        start: (
                            m.2.point,
                            Vec2::from_angle(turn).rotate(m.2.normal),
                            m.2.lead + hold,
                        ),
                        hold,
                        end: (m.3.point, m.3.normal, m.3.lead),
                        via: if m.1 == 0 {
                            m.4.clone()
                        } else {
                            m.4.iter().rev().copied().collect()
                        },
                        width: 0.5 * m.2.lead,
                        straight: m.5,
                    })
                    .collect();
                let untangled = geometry::untangle(&lanes);
                for ((m, &(turn, hold)), &handles) in fan.iter().zip(&turns).zip(&untangled) {
                    let value = Fanned { turn, hold, handles };
                    if let Some(UnitBody::Line(line)) = self.units.get_mut(&m.0).map(|u| &mut u.body) {
                        if line.fans[m.1] != value {
                            line.fans[m.1] = value;
                            changed.push(m.0);
                            far.push(m.3.node);
                        }
                    }
                }
            }
            None => {
                let mut leaving = self.leaving(key.0);
                let leans = self.lean(key.0, &mut leaving);
                // Every portal end here: those with no `border_t`, held
                // below, and those with one, which stay.
                let (set, mut ends): (Vec<_>, Vec<_>) = members
                    .iter()
                    .filter_map(|p| match at(p) {
                        // A path with both ends here has two.
                        Some(UnitBody::Portal(portal)) => Some((*p, portal)),
                        _ => None,
                    })
                    .flat_map(|(p, portal)| {
                        portal
                            .at
                            .iter()
                            .enumerate()
                            .filter_map(move |(k, a)| a.filter(|a| a.node == key.0).map(|a| (a, p, k)))
                    })
                    .partition(|(a, ..)| a.set);
                ends.sort_by(|a, b| a.0.along.total_cmp(&b.0.along).then((a.1, a.2).cmp(&(b.1, b.2))));
                let perimeter = ends.first().map_or(0.0, |e| e.0.perimeter);
                // The band the ends reach over: as far out as the farthest
                // of them and as far in as the most inward one, the
                // outline itself within it (#394).
                let band = ends.iter().fold((0.0_f32, 0.0_f32), |b, e| {
                    (b.0.min(e.0.inner), b.1.max(e.0.depth))
                });
                // The paths leaving the node, and the ends that stay,
                // walled off where they come within it.
                let mut walls = match self.nodes.get(&key.0).filter(|_| !ends.is_empty()) {
                    Some(n) => geometry::portal_walls(&n.outline, &leaving, band),
                    None => Vec::new(),
                };
                walls.extend(
                    set.iter()
                        .filter(|e| e.0.inner <= band.1 && e.0.depth >= band.0)
                        .map(|e| (e.0.along, e.0.width)),
                );
                let held = geometry::held_clear(
                    &ends.iter().map(|e| (e.0.along, e.0.width)).collect::<Vec<_>>(),
                    &walls,
                    perimeter,
                );
                for (id, k, lean) in leans {
                    if let Some(portal) = self.units.get_mut(&id).and_then(|u| u.body.portal_mut()) {
                        if portal.lean[k] != lean {
                            portal.lean[k] = lean;
                            changed.push(id);
                        }
                    }
                }
                for (e, along) in ends.iter().zip(held) {
                    if let Some(portal) = self.units.get_mut(&e.1).and_then(|u| u.body.portal_mut()) {
                        if portal.held[e.2] != along {
                            portal.held[e.2] = along;
                            changed.push(e.1);
                        }
                    }
                }
            }
        }
        // A side's change turns a line's curves; a node's portal ends' only
        // where the ends are, a line's drawn as portals among them.
        let stage = match key.1 {
            None => Stage::Ends,
            Some(_) => Stage::Place,
        };
        for id in changed {
            self.queue(work, Dependent::new(id, stage));
        }
        far
    }

    /// The paths that leave `node`, from any of its sides (#394), each
    /// once: its curves as its lay draws them — from its ends' attaches,
    /// turned by their fans, through its control points (`line_place`),
    /// as its geometry stage and the last fan of its two junctions left
    /// them, which phase C has fanned before it holds portal ends — and
    /// how far its body's and its caps' ink reach either side of them:
    /// half its own gap and the larger glyph's diagonal, what
    /// [`Attach::clear`] keeps first glyphs apart by. What the portal ends
    /// there keep clear of. A line drawn as portals (#316) draws no such
    /// curve: its trails there are added by [`Self::lean`]. O(the paths there, and their control points).
    fn leaving(&self, node: NodeId) -> Vec<geometry::Leaving> {
        let mut seen: FxHashSet<NodeId> = FxHashSet::default();
        let mut leaving = Vec::new();
        for side in [Anchor::Top, Anchor::Right, Anchor::Bottom, Anchor::Left] {
            let Some(members) = self.junctions.get(&(node, Some(side))) else {
                continue;
            };
            for &p in members {
                // A path with both ends here, on two sides, once.
                if !seen.insert(p) {
                    continue;
                }
                let Some(UnitBody::Line(line)) = self.units.get(&p).map(|u| &u.body) else {
                    continue;
                };
                let (None, [Some(start), Some(end)]) = (&line.far, line.attach) else {
                    continue;
                };
                let (gap, size) = gap_and_size(line);
                let caps = [1, 2].map(|k| {
                    line.flows[k]
                        .flow
                        .as_ref()
                        .map_or(0.0, |f| geometry::marker_size(&f.shaped).length())
                });
                leaving.push(geometry::Leaving {
                    curves: line_curves(&start, &end, line.fans, &line.via, line.straight),
                    radius: 0.5 * (gap + (size * std::f32::consts::SQRT_2).max(caps[0]).max(caps[1])),
                });
            }
        }
        leaving
    }

    /// Phase C, a connector's or line link's lay: its curves from end to
    /// end, each end leaving its side turned by its fan (#296), through
    /// its control points; its body along them — an ornament `repeat` as
    /// whole glyphs gapped evenly from frame to frame, anything else as its
    /// fit mode walks it — its caps at its ends, its label at its position
    /// along it.
    ///
    /// Or, for one whose ends are farther apart than the map's portal
    /// distance, or whose body needs more than [`MAX_LINE_GLYPHS`], a portal
    /// at each end ([`Projector::go_far`], #316). The body is laid once and
    /// never past that many glyphs, and one too far apart not at all: the
    /// lay that stops there is what says so, so nothing is counted ahead
    /// of it. Which it is is read from its ends and its lay alone, never
    /// from how it was drawn before.
    fn line_place(
        &mut self,
        tree: &Tree<DocElement>,
        id: NodeId,
        work: &mut PhaseWork,
        fonts: &mut FontSystemLease,
    ) {
        let Some(path) = element(tree, id).and_then(DocElement::as_path).cloned() else {
            return;
        };
        let Some(unit) = self.units.get(&id) else {
            return;
        };
        let owner = unit.node;
        let UnitBody::Line(line) = &unit.body else {
            return;
        };
        let (Some((from, to)), [Some(start), Some(end)]) = (line.ends, line.attach) else {
            return;
        };
        let Some(opacity) = self.nodes.get(&owner).map(|o| o.opacity) else {
            return;
        };
        let mut reads = vec![ProjectionInput::Opacity(owner)];
        let (fans, mut far) = (line.fans, line.apart);
        let curves = line_curves(&start, &end, fans, &path.control_points, path.straight);
        let label_at = line
            .label
            .id
            .map(|label| resolve_label(tree, label, &mut Reads(&mut reads)));
        self.deps.record(Dependent::new(id, Stage::Place), &reads);
        let Some((resolved, text)) = line.resolved.clone() else {
            return;
        };
        let flows = line.flows.clone();
        let label_size = line
            .label
            .flow
            .as_ref()
            .map(|f| (f.shaped.clone(), f.shaped.size));
        let mut placed: [Option<Placed>; 3] = [None, None, None];
        if let Some(input) = flows[0].flow.as_ref().filter(|_| !far).map(|f| f.shaped.clone()) {
            let mut trace = Trace {
                loss_only: true,
                ..Trace::default()
            };
            let pitched = laid_pitched(&input, &resolved);
            let (replaced, p, last_pass, long) = if pitched {
                let inks = [self.reach_inks(from), self.reach_inks(to)];
                let backs = [self.back(&start), self.back(&end)];
                let params = (&curves, resolved.spacing, &inks, backs, fans);
                memo::laid(&input, &params, || {
                    let ends = [0, 1].map(|k| PathEnd {
                        inks: &inks[k],
                        back: backs[k],
                        hold: fans[k].hold,
                    });
                    let cap = MAX_LINE_GLYPHS;
                    let placed =
                        place_pitched_capped(&input, &curves, resolved.spacing, ends, cap, Some(&mut trace));
                    (None, placed, trace.capped)
                })
            } else {
                let params = (&curves, &resolved.fit, resolved.spacing, &text);
                memo::laid(&input, &params, || {
                    let (fit, spacing, cap) = (&resolved.fit, resolved.spacing, MAX_LINE_GLYPHS);
                    let trace_in = Some(&mut trace);
                    let (replaced, placed) =
                        place_on_open_capped(&input, &curves, fit, spacing, &text, fonts, cap, trace_in);
                    (replaced, placed, trace.capped)
                })
            };
            if last_pass {
                self.deps
                    .add(Dependent::new(id, Stage::Place), ProjectionInput::LastPass);
            }
            #[cfg(test)]
            LINE_LAYS.with(|lays| {
                let (count, glyphs) = lays.get();
                lays.set((count + 1, glyphs + p.glyphs.len()));
            });
            far = long;
            placed[0] = Some(settle(flows[0].placed.as_ref(), &input, replaced, p));
        }
        if far {
            self.go_far(tree, id, label_at, work, fonts);
            return;
        }
        self.come_near(id, work);
        for (k, at) in [(1, 0.0), (2, 1.0)] {
            if flows[k].id.is_none() {
                continue;
            }
            if let (Some(input), Some(point)) = (
                flows[k].flow.as_ref().map(|f| f.shaped.clone()),
                chain_point(&curves, at),
            ) {
                let p = place_at_point(&input, point);
                placed[k] = Some(settle(flows[k].placed.as_ref(), &input, None, p));
            }
        }
        let label_center_at = label_at.map(|label| label_center(&curves, label.t, label.offset));
        let Some(unit) = self.units.get_mut(&id) else {
            return;
        };
        let UnitBody::Line(line) = &mut unit.body else {
            return;
        };
        line.path = curves;
        for (k, placed) in placed.iter_mut().enumerate() {
            line.laid[k] = placed.as_ref().and_then(|p| {
                run_data(
                    RunShape::Path {
                        run: p.run.clone(),
                        placed: p.placed.clone(),
                    },
                    Vec2::ZERO,
                    opacity,
                    path.zoom,
                )
            });
            line.flows[k].placed = placed.take();
        }
        if let Some(label) = label_at {
            line.label.t = label.t;
            line.label.offset = label.offset;
        }
        line.label.center = label_center_at;
        line.laid[3] = match (label_center_at, label_size) {
            (Some(center), Some((shaped, size))) => {
                run_data(RunShape::Box(shaped), center - size * 0.5, opacity, path.zoom)
            }
            _ => None,
        };
    }

    /// Draw the line `id` as portals (#316): at each end a far voice
    /// (#421, [`voice`]) — a few beats of the line itself, its body's own
    /// characters in their own styles, those of its end from its end back,
    /// smaller and fainter on their way to the other node; past them the
    /// first words of that node, small, in the line's color; and its
    /// label, if it has one, beside each. Its caps and its control points
    /// are what a curve carries, and none is drawn. Its document element
    /// is as it was.
    ///
    /// Its two voices face each other, and draw no more than fits between
    /// them ([`Self::face`]): the words go first.
    ///
    /// It is in no junction of the sides it leaves from, unless its body's
    /// glyphs alone are too many: the lines drawn along their paths there
    /// fan without it, and its voices take the room they leave ([`Self::lean`]).
    /// Queues its voices' placement, after those at its nodes are leaned
    /// apart. Cost: O(its trails' beats, and the texts [`voice::words`]
    /// reads), a constant number of both, and its nodes' rings' glyphs, a
    /// constant number of times; no shaping where its trails' and its
    /// words' texts and styles are what they were, but for a line too
    /// short for its whole trails.
    fn go_far(
        &mut self,
        tree: &Tree<DocElement>,
        id: NodeId,
        label: Option<crate::document::resolve::ResolvedLabel>,
        work: &mut PhaseWork,
        fonts: &mut FontSystemLease,
    ) {
        let Some(unit) = self.units.get_mut(&id) else {
            return;
        };
        let UnitBody::Line(line) = &mut unit.body else {
            return;
        };
        let (Some((from, to)), Some((_, text))) = (line.ends, &line.resolved) else {
            return;
        };
        line.path.clear();
        for flow in &mut line.flows {
            flow.placed = None;
        }
        if let Some(label) = &label {
            line.label.t = label.t;
            line.label.offset = label.offset;
        }
        line.label.center = None;
        line.laid = Default::default();
        let key = line.flows[0].flow.as_ref().map(|f| f.key.clone());
        let spans = key.as_ref().map_or(&[][..], |key| &key.spans);
        let styles = [spans.first(), spans.last()].map(|span| span.map_or(text, |(_, style)| style));
        let spacing = line.resolved.as_ref().map_or(0.0, |(r, _)| r.spacing);
        let points = line_points(line);
        let count = line.flows[0].flow.as_ref().map_or(1, |f| {
            let drawn = f
                .shaped
                .glyphs
                .iter()
                .filter(|g| g.ink.is_some() || g.letter)
                .count();
            let beat = geometry::marker_size(&f.shaped).x / drawn.max(1) as f32 + spacing;
            voice::beats(beat, points)
        });
        let mut far = line.far.take().unwrap_or_default();
        (far.ends, far.drawn) = (Some((from, to)), true);
        let mut reads = Vec::new();
        for (k, (end, own)) in far.end.iter_mut().zip(styles).enumerate() {
            end.marker.id = Some(id);
            match voice::words(tree, [to, from][k], own, &mut reads) {
                Some(words) => {
                    let key = RunKey { spans: vec![words] };
                    shaped_run(&mut end.marker.flow, key, &mut self.shapes, fonts);
                }
                None => end.marker.flow = None,
            }
            end.label.id = line.label.id;
            (end.label.t, end.label.offset) = (line.label.t, line.label.offset);
            end.label.flow = line.label.flow.clone();
        }
        self.face(id, &mut far, spans, count, fonts);
        let Some(unit) = self.units.get_mut(&id) else {
            return;
        };
        let UnitBody::Line(line) = &mut unit.body else {
            return;
        };
        line.far = Some(far);
        if unit.slots.len() == LINE_SLOTS.len() {
            unit.add_portal_slots();
        }
        for slot in &mut unit.slots[..LINE_SLOTS.len()] {
            slot.want = None;
        }
        let label = (unit.slots[3].element, unit.slots[3].spans.clone());
        for k in 0..2 {
            let at = LINE_SLOTS.len() + 2 * k;
            unit.slots[at].element = Some(id);
            (unit.slots[at + 1].element, unit.slots[at + 1].spans) = label.clone();
            unit.slots[LINE_SLOTS.len() + 4 + k].element = Some(id);
        }
        for read in reads {
            self.deps.add(Dependent::new(id, Stage::Place), read);
        }
        self.note_last_pass(Dependent::new(id, Stage::Place));
        let at = [from, to].map(|node| {
            Some(PortalAt {
                node,
                along: 0.0,
                perimeter: 0.0,
                width: 0.0,
                set: true,
                depth: 0.0,
                inner: 0.0,
            })
        });
        self.set_ends(id, at, work);
        work.fans.extend([(from, None), (to, None)]);
        self.queue(work, Dependent::new(id, Stage::Ends));
    }

    /// Draw the line `id` as a line again: its portal ends, where it has
    /// them, leave their nodes' junctions and its unit (#316). O(1).
    fn come_near(&mut self, id: NodeId, work: &mut PhaseWork) {
        let Some(unit) = self.units.get_mut(&id) else {
            return;
        };
        let UnitBody::Line(line) = &mut unit.body else {
            return;
        };
        let Some(far) = line.far.take() else {
            return;
        };
        unit.drop_portal_slots();
        for at in far.at.into_iter().flatten() {
            self.unjoin((at.node, None), id, work);
        }
    }

    /// Set where the portal ends of `id` are, and join or leave the
    /// junctions of the nodes an end changed at, each to be held again.
    /// O(1).
    fn set_ends(&mut self, id: NodeId, at: [Option<PortalAt>; 2], work: &mut PhaseWork) {
        let Some(portal) = self.units.get_mut(&id).and_then(|u| u.body.portal_mut()) else {
            return;
        };
        let old = std::mem::replace(&mut portal.at, at);
        let mut seen = Vec::with_capacity(4);
        for node in old.iter().chain(&at).flatten().map(|e| e.node) {
            if seen.contains(&node) {
                continue;
            }
            seen.push(node);
            let there = |ends: &[Option<PortalAt>; 2]| ends.map(|e| e.filter(|e| e.node == node));
            if there(&old) == there(&at) {
                continue;
            }
            if at.iter().flatten().any(|e| e.node == node) {
                self.join((node, None), id, work);
            } else {
                self.unjoin((node, None), id, work);
            }
        }
    }

    /// Phase C for a portal link's geometry: where along its node's
    /// outline each end is — where its `border_t` says, or facing the
    /// other node — how wide its marker and label are, and how far out
    /// they reach, its marker standing clear of the node's rings' inks
    /// (#421), so the ends with no `border_t` at a node are held apart
    /// (#296) and clear of those with one (#394). Marks the junctions an
    /// end changed at, and queues its own lay. Cost: an outline walk an
    /// end, and a nearest-point search for one with no `border_t`.
    fn portal_ends(&mut self, tree: &Tree<DocElement>, id: NodeId, work: &mut PhaseWork) {
        let Some(UnitBody::Portal(portal)) = self.units.get(&id).map(|u| &u.body) else {
            return;
        };
        let Some((from, to)) = portal.ends.filter(|_| portal.drawn) else {
            return;
        };
        let (Some(a), Some(b)) = (self.nodes.get(&from), self.nodes.get(&to)) else {
            return;
        };
        let mut reads = vec![
            ProjectionInput::Geometry(from),
            ProjectionInput::Geometry(to),
            ProjectionInput::Reach(from),
            ProjectionInput::Reach(to),
        ];
        let sides = [
            (from, a.outline, b.rect.center()),
            (to, b.outline, a.rect.center()),
        ];
        let mut at: [Option<PortalAt>; 2] = [None, None];
        for (k, (node, outline, toward)) in sides.into_iter().enumerate() {
            let end = &portal.end[k];
            let Some(end_id) = end.marker.id else {
                continue;
            };
            let resolved = resolve_portal_end(
                tree,
                end_id,
                &mut Filtered {
                    reads: &mut reads,
                    drop: |i| matches!(i, DocInput::Style(_) | DocInput::Row(_)),
                },
            );
            let label = match (end.label.id, end.label.flow.as_ref()) {
                (Some(id), Some(_)) => Some(resolve_label(tree, id, &mut Reads(&mut reads)).offset),
                _ => None,
            };
            let place = (resolved.border_t, resolved.offset);
            let stand = end.marker.flow.as_ref().map_or(0.0, |f| {
                [Vec2::X, Vec2::Y, -Vec2::X, -Vec2::Y]
                    .map(|normal| self.stand_off(node, &f.shaped, normal))
                    .into_iter()
                    .fold(0.0, f32::max)
            });
            at[k] = Some(portal_at(end, node, &outline, toward, place, label, stand));
        }
        self.deps.record(Dependent::new(id, Stage::Geometry), &reads);
        self.set_ends(id, at, work);
        self.queue(work, Dependent::new(id, Stage::Place));
    }

    /// A portal link's placement: each end's marker on its node's outline,
    /// where its `border_t` says, or as its junction holds it, facing the
    /// other node and clear of what else is there; pushed off the outline
    /// by its offset, by what stands it clear of the inks of its node's
    /// rings as a line's end stands clear of them (#421), and by its own
    /// reach; its label beside it. O(1), but for two outline walks.
    fn portal_place(&mut self, tree: &Tree<DocElement>, id: NodeId) {
        let Some(unit) = self.units.get(&id) else {
            return;
        };
        let owner = unit.node;
        let UnitBody::Portal(portal) = &unit.body else {
            self.voices_place(tree, id);
            return;
        };
        let Some((from, to)) = portal.ends else {
            return;
        };
        let (Some(a), Some(b), Some(o)) =
            (self.nodes.get(&from), self.nodes.get(&to), self.nodes.get(&owner))
        else {
            return;
        };
        let (opacity, zoom) = (o.opacity, o.zoom);
        let mut reads = vec![
            ProjectionInput::Geometry(from),
            ProjectionInput::Geometry(to),
            ProjectionInput::Reach(from),
            ProjectionInput::Reach(to),
            ProjectionInput::Opacity(owner),
            ProjectionInput::Visibility(owner),
        ];
        let outlines = [a.outline, b.outline];
        let mut wants: [Option<GlyphRunData>; 4] = [const { None }; 4];
        let mut placed_markers: [Option<Placed>; 2] = [None, None];
        let mut centers: [(Option<Vec2>, Option<Vec2>); 2] = [(None, None); 2];
        for k in 0..2 {
            let end = &portal.end[k];
            let (Some(end_id), Some(at)) = (end.marker.id, &portal.at[k]) else {
                continue;
            };
            let offset = resolve_portal_end(
                tree,
                end_id,
                &mut Filtered {
                    reads: &mut reads,
                    drop: |i| matches!(i, DocInput::Style(_) | DocInput::Row(_)),
                },
            )
            .offset;
            let along = if at.set { at.along } else { portal.held[k] };
            let (point, normal) = geometry::portal_point(&outlines[k], along, offset);
            let Some(input) = end.marker.flow.as_ref().map(|f| f.shaped.clone()) else {
                continue;
            };
            let marker_reach = reach(normal, geometry::marker_size(&input));
            let center = point + normal * (self.stand_off(at.node, &input, normal) + marker_reach);
            let p = settle(
                end.marker.placed.as_ref(),
                &input,
                None,
                place_at_point(&input, center),
            );
            wants[2 * k] = run_data(path_shape(&p), Vec2::ZERO, opacity, zoom);
            placed_markers[k] = Some(p);
            centers[k].0 = Some(center);
            if let (Some(label), Some(flow)) = (end.label.id, end.label.flow.as_ref()) {
                let label_offset = usable(resolve_label(tree, label, &mut Reads(&mut reads)).offset);
                let size = flow.shaped.size;
                let at = center + normal * (marker_reach + label_offset + reach(normal, size));
                wants[2 * k + 1] =
                    run_data(RunShape::Box(flow.shaped.clone()), at - size * 0.5, opacity, zoom);
                centers[k].1 = Some(at);
            }
        }
        self.deps.record(Dependent::new(id, Stage::Place), &reads);
        let Some(unit) = self.units.get_mut(&id) else {
            return;
        };
        for (slot, want) in unit.slots.iter_mut().zip(wants) {
            slot.want = want;
        }
        let Some(portal) = unit.body.portal_mut() else {
            return;
        };
        for k in 0..2 {
            portal.end[k].marker.placed = placed_markers[k].take();
            (portal.end[k].center, portal.end[k].label.center) = centers[k];
        }
    }

    /// The placement of the two voices of the line `id`, drawn as portals
    /// (#421): each its trail, turned by its lean, its words where that
    /// ends, and its label beside its middle, or what of them fits
    /// ([`Self::face`]). As laid: its hide stage draws them, less
    /// what a node is in front of. In the line's own zoom window; what it
    /// reads its `Place` and `Geometry` read, so it records nothing.
    /// O(its trails' beats).
    fn voices_place(&mut self, tree: &Tree<DocElement>, id: NodeId) {
        let Some(unit) = self.units.get(&id) else {
            return;
        };
        let UnitBody::Line(line) = &unit.body else {
            return;
        };
        let (Some(far), Some(opacity)) = (&line.far, self.nodes.get(&unit.node).map(|o| o.opacity)) else {
            return;
        };
        let zoom = element(tree, id)
            .and_then(DocElement::as_path)
            .and_then(|p| p.zoom);
        let mut laid: [Option<GlyphRunData>; 6] = [const { None }; 6];
        let mut trails: [Option<Placed>; 2] = [None, None];
        let mut words: [Option<Placed>; 2] = [None, None];
        let mut centers = line.attach.map(|a| (a.map(|a| a.point), None));
        for k in 0..2 {
            let end = &far.end[k];
            let Some(at) = line.attach[k] else {
                continue;
            };
            let inks = self.reach_inks(at.node);
            let (Some(run), Some(voice)) = (end.inked.clone(), self.voice(line, end, k, far.lean[k], &inks))
            else {
                continue;
            };
            if !voice.trail.glyphs.is_empty() {
                let trail = settle(end.trail.placed.as_ref(), &run, None, voice.trail);
                laid[4 + k] = run_data(path_shape(&trail), Vec2::ZERO, opacity, zoom);
                trails[k] = Some(trail);
                centers[k].0 = Some(voice.end.ink.center());
            }
            if let (Some(at), Some(flow)) = (voice.words, &end.marker.flow) {
                let p = place_at_point(&flow.shaped, at.center());
                let p = settle(end.marker.placed.as_ref(), &flow.shaped, None, p);
                laid[2 * k] = run_data(path_shape(&p), Vec2::ZERO, opacity, zoom);
                words[k] = Some(p);
                centers[k].0 = Some(at.center());
            }
            if let (Some(at), Some(flow)) = (voice.label, &end.label.flow) {
                let at = at.center();
                laid[2 * k + 1] = run_data(
                    RunShape::Box(flow.shaped.clone()),
                    at - flow.shaped.size * 0.5,
                    opacity,
                    zoom,
                );
                centers[k].1 = Some(at);
            }
        }
        let Some(far) = self.units.get_mut(&id).and_then(|u| u.body.portal_mut()) else {
            return;
        };
        far.laid = laid;
        for k in 0..2 {
            far.end[k].marker.placed = words[k].take();
            far.end[k].trail.placed = trails[k].take();
            (far.end[k].center, far.end[k].label.center) = centers[k];
        }
    }
}

impl Projector {
    /// The nodes that the lines drawn at `node` lead to, each once.
    fn linked(&self, node: NodeId) -> std::collections::BTreeSet<NodeId> {
        let sides = [Anchor::Top, Anchor::Right, Anchor::Bottom, Anchor::Left];
        let paths = sides
            .iter()
            .filter_map(|side| self.junctions.get(&(node, Some(*side))))
            .flatten();
        let ends = paths.filter_map(|p| match &self.units.get(p)?.body {
            UnitBody::Line(line) if line.far.is_none() => Some(line.attach),
            _ => None,
        });
        let nodes = ends.flatten().flatten().map(|a| a.node);
        nodes.filter(|n| *n != node).collect()
    }

    /// The voice a line drawn as portals has at its end `k` (#421), `end`:
    /// its trail, leaving as `lean` says, laid
    /// from its node, whose rings' inks are `inks`, as the line's end is;
    /// and where its words and its label go. `None` with none there, and
    /// for a line that is not placed. O(its beats, and `inks`).
    fn voice(&self, line: &LineState, end: &EndState, k: usize, lean: Lean, inks: &[Rect]) -> Option<Voice> {
        let (mut attach, other) = (line.attach[k]?, line.attach[1 - k]?);
        attach.point += geometry::left_normal(attach.normal) * lean.along;
        let run = end.inked.as_ref()?;
        let spacing = line.resolved.as_ref().map_or(0.0, |(r, _)| r.spacing);
        let ((gap, _), points) = (gap_and_size(line), line_points(line));
        let slack = voice::loose(points);
        // A body of blanks lays none, and its words are where they would be.
        let blank = voice::LENGTH * points;
        let length = match run.glyphs.is_empty() {
            true => blank,
            false => run.glyphs.iter().map(|g| g.advance + spacing + 0.5 * slack).sum(),
        };
        let toward = if line.straight {
            other.point
        } else {
            self.nodes.get(&other.node)?.rect.center()
        };
        let path = voice::trail_path(&attach, lean.turn, toward, length, line.straight);
        let lay = crate::flow::TrailLay {
            start: PathEnd {
                inks,
                back: self.back(&attach),
                hold: 0.0,
            },
            first: gap,
            spacing,
            slack,
            blank,
        };
        let (trail, end_at) = crate::flow::place_trail(run, &path, lay)?;
        let words = end.marker.flow.as_ref().map(|f| {
            let size = geometry::marker_size(&f.shaped);
            voice::words_box(&end_at, size, f.shaped.line_height / 1.2)
        });
        let label = end.label.flow.as_ref().filter(|_| end.label.id.is_some());
        let label =
            label.map(|f| voice::label_box(&end_at, f.shaped.size, label_offset(end, k), gap, points));
        Some(Voice {
            trail,
            end: end_at,
            path,
            words,
            label,
        })
    }

    /// Decide what the two voices of the line `id`, `far`, draw, whose body
    /// is of `spans` and whose trails are of `count` beats whole (#421):
    /// all of both, where that leaves [`voice::FACING_AIR`] between them.
    /// Else the end goes without the label the start has too; else both
    /// without their words; else each trail has as many beats as leave it,
    /// as many the one as the other; and where not one beat of each does,
    /// the start alone has a beat or more, for a line is drawn.
    ///
    /// Each is measured as it lies, on the way between where the line is
    /// anchored at its nodes, before it is leaned to keep clear of what is
    /// round it. What air is left past what they keep is halved between
    /// them ([`PortalState::room`]), and neither leans to where it would
    /// reach further, so they never meet, whichever way each turns.
    ///
    /// Cost: a constant number of its voices' placements, and a shaping of
    /// each whole trail whose text and styles are new; for one that is
    /// shortened, a few more, one a halving of `count`.
    fn face(
        &mut self,
        id: NodeId,
        far: &mut PortalState,
        spans: &[(String, ResolvedText)],
        count: usize,
        fonts: &mut FontSystemLease,
    ) {
        let attach = match self.units.get(&id).map(|u| &u.body) {
            Some(UnitBody::Line(line)) => line.attach,
            _ => return,
        };
        let inks = attach.map(|a| a.map_or_else(Vec::new, |a| self.reach_inks(a.node)));
        let shape =
            |me: &mut Self, far: &mut PortalState, counts: [usize; 2], fonts: &mut FontSystemLease| {
                for (k, count) in counts.into_iter().enumerate() {
                    let end = &mut far.end[k];
                    if count == 0 {
                        (end.trail.flow, end.inked, end.label.flow) = (None, None, None);
                        continue;
                    }
                    let was = end.trail.flow.as_ref().map(|f| f.shaped.clone());
                    let was = was.zip(end.inked.take());
                    let key = RunKey {
                        spans: voice::trail_spans(spans, count, k == 1),
                    };
                    let run = shaped_run(&mut end.trail.flow, key, &mut me.shapes, fonts);
                    end.inked = Some(ring_inked(&run, true, was, fonts));
                }
            };
        shape(self, far, [count; 2], fonts);
        let (mut reach, mut left) = self.facing(id, far, &inks);
        if left < 0.0 && far.end[0].label.flow.is_some() {
            far.end[1].label.flow = None;
            (reach, left) = self.facing(id, far, &inks);
        }
        if left < 0.0 {
            for end in &mut far.end {
                end.marker.flow = None;
            }
            (reach, left) = self.facing(id, far, &inks);
        }
        // The most beats that fit, of both, or of the start alone.
        for ends in [2, 1] {
            if left >= 0.0 {
                break;
            }
            let counts = |n: usize| [n, if ends == 2 { n } else { 0 }];
            let (mut fits, mut over) = (0, count + 2 - ends);
            while over - fits > 1 {
                let n = (fits + over) / 2;
                shape(self, far, counts(n), fonts);
                if self.facing(id, far, &inks).1 >= 0.0 {
                    fits = n;
                } else {
                    over = n;
                }
            }
            if fits > 0 || ends == 1 {
                shape(self, far, counts(fits.max(1)), fonts);
                (reach, left) = self.facing(id, far, &inks);
            }
        }
        far.room = reach.map(|r| r + 0.5 * left.max(0.0));
    }

    /// How far each voice of the line `id`, `far`, reaches from where it is
    /// anchored on the way to where the other is, as they lie unleaned; and
    /// how much more than [`voice::FACING_AIR`] that leaves between them,
    /// less than nothing for too little. `inks` are its nodes' rings'.
    /// O(its voices' beats, and `inks`).
    fn facing(&self, id: NodeId, far: &PortalState, inks: &[Vec<Rect>; 2]) -> ([f32; 2], f32) {
        let Some(UnitBody::Line(line)) = self.units.get(&id).map(|u| &u.body) else {
            return ([0.0; 2], 0.0);
        };
        let [Some(a), Some(b)] = line.attach else {
            return ([0.0; 2], 0.0);
        };
        let reach = [0, 1].map(|k| {
            let voice = self.voice(line, &far.end[k], k, Lean::default(), &inks[k]);
            voice.map_or(0.0, |v| v.along(line, &far.end[k], k))
        });
        let distance = a.point.distance(b.point);
        let left = distance - voice::FACING_AIR * line_points(line) - reach[0] - reach[1];
        (reach, left)
    }

    /// How the trail of each far line at `node` leaves it, to keep clear of
    /// the node, the lines `leaving` it and the nodes they lead to, and the
    /// trails before it, its words and its label with it (#421, #427): the
    /// way nearest the line's own ([`voice::ways`]) that meets none of them,
    /// or of those that meet the fewest; never one that reaches past its
    /// half of the way to the line's other voice ([`Self::face`]). The
    /// trails that go the straightest out of their sides choose first, so
    /// those that go aside make room aside. Each keeps from what is round it
    /// at least the air the line's own glyphs keep between them. What each
    /// then covers goes onto `leaving`, for the portal ends there.
    ///
    /// The ways past the first the node's voices try are bounded together
    /// ([`voice::MOST_TRIES`]); the voices after the last of them go their
    /// own way, and look at nothing round them. Cost: O(the lines at the
    /// node, near ones sampled where they pass it; for each trail laid, its
    /// beats; and for each tried, what is held where it lies, which no
    /// number of near lines makes more than that place has room for).
    fn lean(&self, node: NodeId, leaving: &mut Vec<geometry::Leaving>) -> Vec<(NodeId, usize, Lean)> {
        let Some(own) = self.reach(node) else {
            return Vec::new();
        };
        let mut ends: Vec<(f32, NodeId, usize, &LineState, Attach)> = Vec::new();
        for id in self.junctions.get(&(node, None)).into_iter().flatten() {
            if let Some(UnitBody::Line(line)) = self.units.get(id).map(|u| &u.body) {
                for k in 0..2 {
                    let run = line.far.as_ref().and_then(|far| far.end[k].inked.as_ref());
                    if let (Some(at), Some(to), Some(_)) = (line.attach[k], line.attach[1 - k], run) {
                        if at.node == node {
                            let aside = geometry::turn_to(at.normal, to.point - at.point);
                            ends.push((aside, *id, k, line, at));
                        }
                    }
                }
            }
        }
        if ends.is_empty() {
            return Vec::new();
        }
        ends.sort_by(|a, b| {
            let aside = a.0.abs().total_cmp(&b.0.abs()).then(a.0.total_cmp(&b.0));
            aside.then((a.1, a.2).cmp(&(b.1, b.2)))
        });
        let inks = self.reach_inks(node);
        // What the voice covers, and how much of it is over its own node;
        // and none where it would reach past its half of the way to the
        // other.
        let covers = |line: &LineState, k: usize, lean: Lean| {
            let far = line.far.as_ref()?;
            let end = &far.end[k];
            let voice = self.voice(line, end, k, lean, &inks)?;
            if lean != Lean::default() && voice.along(line, end, k) > far.room[k] {
                return Some((None, voice.path));
            }
            let beats = ink_boxes(end.inked.as_ref()?, &voice.trail).into_iter();
            let texts = [voice.words, voice.label].into_iter().flatten();
            let covers: Vec<voice::Cover> = beats
                .map(|rect| voice::Cover { rect, text: false })
                .chain(texts.map(|rect| voice::Cover { rect, text: true }))
                .collect();
            // Its first two are over the box round its rings where that
            // is wider than their ink.
            let over = |c: &&voice::Cover| overlap(&c.rect, &own);
            let over = covers.iter().skip(2).filter(over).count();
            Some((Some((covers, over)), voice.path))
        };
        let largest = ends.iter().map(|e| line_points(e.3)).fold(0.0, f32::max);
        let mut taken = voice::Taken::new(largest);
        let around = own.grown(40.0 * largest);
        for other in self.linked(node) {
            // Its rings' inks and what they are round, not the box round
            // them: the corners an ellipse leaves are free.
            if let Some(reach) = self.reach(other).filter(|r| overlap(r, &around)) {
                for ink in self.reach_inks(other) {
                    taken.add(ink, 0.0, true);
                }
                taken.add(reach.grown(-0.15 * reach.size.min_element()), 0.0, true);
            }
        }
        let paths = std::mem::take(leaving);
        for ink in geometry::boxes_along(&paths, own, 40.0 * largest) {
            taken.add(ink, 0.0, true);
        }
        let mut leans = Vec::new();
        let mut tries = voice::MOST_TRIES;
        for (aside, id, k, line, attach) in ends {
            let points = line_points(line);
            let air = gap_and_size(line).0.max(0.5 * points);
            // With no try left it goes its own way, whatever is there.
            let spent = tries == 0;
            let mut best: Option<(usize, Lean, Vec<voice::Cover>, Vec<Curve>)> = None;
            // As far along its side as leaves it half a glyph from the end.
            let tangent = geometry::left_normal(attach.normal);
            let half = (0.5 * tangent.abs().dot(own.size) - 0.5 * points).max(0.0);
            for lean in voice::ways(points, half, -aside) {
                if best.is_some() {
                    if tries == 0 {
                        break;
                    }
                    tries -= 1;
                }
                let Some((covers, path)) = covers(line, k, lean) else {
                    break;
                };
                let Some((covers, over)) = covers else {
                    continue;
                };
                let most = best.as_ref().map_or(usize::MAX, |b| b.0);
                let hits = if spent {
                    0
                } else {
                    over + taken.hits(&covers, air, most)
                };
                if best.as_ref().is_none_or(|b| hits < b.0) {
                    best = Some((hits, lean, covers, path));
                }
                if hits == 0 {
                    break;
                }
            }
            let Some((_, lean, covers, path)) = best else {
                continue;
            };
            leans.push((id, k, lean));
            leaving.push(geometry::Leaving {
                curves: path,
                radius: 0.5 * points,
            });
            for cover in covers.into_iter().filter(|_| !spent) {
                // The next keep a little further off than its inks.
                taken.add(cover.rect, 0.3 * points, cover.text);
            }
        }
        leaving.extend(paths);
        leans
    }
}

/// Whether `a` and `b` lie over each other. O(1).
fn overlap(a: &Rect, b: &Rect) -> bool {
    let (low, high) = (a.origin.max(b.origin), a.max().min(b.max()));
    low.x < high.x && low.y < high.y
}

/// The offset of the label of a voice at its line's end `k`: the line's
/// label's own, turned round where the trail runs from the line's end
/// back, so it stays on its side of the line.
fn label_offset(end: &EndState, k: usize) -> f32 {
    usable(if k == 0 {
        end.label.offset
    } else {
        -end.label.offset
    })
}

/// `p`, a run laid along a path, as a run draws it.
fn path_shape(p: &Placed) -> RunShape {
    RunShape::Path {
        run: p.run.clone(),
        placed: p.placed.clone(),
    }
}

/// What a line drawn as portals draws at one of its ends, as it lies
/// (#421).
struct Voice {
    /// Its trail, where that ends, and the path it is laid along.
    trail: PlacedRun,
    end: crate::flow::TrailEnd,
    path: Vec<Curve>,
    /// The boxes of its words, and of its label.
    words: Option<Rect>,
    label: Option<Rect>,
}

impl Voice {
    /// How far it, `end` of `line`'s end `k`, reaches from where the line
    /// is anchored on the way to where its other end is. O(its beats).
    fn along(&self, line: &LineState, end: &EndState, k: usize) -> f32 {
        let (Some(from), Some(to)) = (line.attach[k], line.attach[1 - k]) else {
            return 0.0;
        };
        let axis = (to.point - from.point).normalize_or(from.normal);
        let run = end.inked.as_ref();
        let beats = run.map_or_else(Vec::new, |run| ink_boxes(run, &self.trail));
        let texts = [self.words, self.label].into_iter().flatten();
        voice::furthest(beats.into_iter().chain(texts), from.point, axis)
    }
}

/// The size of `line`'s glyphs, in points: of its first span, or, with no
/// body, of its own text style. O(1).
fn line_points(line: &LineState) -> f32 {
    let body = line.flows[0].flow.as_ref().map(|f| f.shaped.line_height / 1.2);
    let own = || match line.resolved.as_ref().map(|(_, text)| text.size) {
        Some(FontSize::Pt(points) | FontSize::Rel(points)) => points,
        None => 0.0,
    };
    body.filter(|&points| points > 0.0).unwrap_or_else(own)
}

/// The boxes of the inks `placed` places of `run`.
fn ink_boxes(run: &ShapedRun, placed: &PlacedRun) -> Vec<Rect> {
    let of = |g: &crate::flow::PlacedGlyph| {
        let ink = run.glyphs.get(g.glyph as usize)?.ink?;
        let pen = g.pos + Vec2::new(0.0, run.baseline());
        Some(Rect::new(pen + ink.min, ink.max - ink.min))
    };
    placed.glyphs.iter().filter_map(of).collect()
}

/// `v`, or nothing where it is not finite: an offset as it is drawn.
fn usable(v: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        0.0
    }
}

/// Where the portal end `end` is on `outline`, `node`'s, facing `toward`:
/// placed by `border_t` and `offset`, and its label, if it draws one, by
/// `label`'s offset. How far out and how far in `portal_place` draws its
/// marker and its label at most, along the outline's normal: the marker
/// from its offset on, by twice its reach; the label past that by its own
/// offset, then by twice its reach; a reach along any normal no more than
/// half the box's diagonal, and no less than nothing. Cost: an outline
/// walk, and a nearest-point search for `border_t` `Auto`.
fn portal_at(
    end: &EndState,
    node: NodeId,
    outline: &crate::flow::Outline,
    toward: Vec2,
    (border_t, offset): (BorderPoint, f32),
    label: Option<f32>,
    stand: f32,
) -> PortalAt {
    let marker = end
        .marker
        .flow
        .as_ref()
        .map_or(Vec2::ZERO, |f| geometry::marker_size(&f.shaped));
    let size = end.label.flow.as_ref().map_or(Vec2::ZERO, |f| f.shaped.size);
    let offset = usable(offset);
    let marker_far = offset + marker.length();
    let (label_near, label_far) = match label.map(usable) {
        Some(label) => (offset + label, marker_far + label + size.length()),
        None => (offset, marker_far),
    };
    let (along, perimeter) = geometry::portal_along(outline, border_t, toward);
    PortalAt {
        node,
        along,
        perimeter,
        width: marker.max(size).max_element(),
        set: border_t != BorderPoint::Auto,
        depth: marker_far.max(label_far) + stand,
        inner: offset.min(label_near),
    }
}

/// The curves a connector or a line link runs along, from `start` to
/// `end` (#296): a straight one's one segment, or each end leaving its
/// side turned by its fan in `fans`, held out by its lead and its fan's
/// hold, through the control points `via`, keeping the smaller of its
/// ends' shares of its handles. What `line_place` lays it along, and what
/// the portal ends at its nodes keep clear of (#394). O(its control
/// points).
pub(crate) fn line_curves(
    start: &Attach,
    end: &Attach,
    fans: [Fanned; 2],
    via: &[Vec2],
    straight: bool,
) -> Vec<Curve> {
    if straight {
        return vec![Curve::Line(start.point, end.point)];
    }
    let turned = |a: &Attach, k: usize| Vec2::from_angle(fans[k].turn).rotate(a.normal);
    geometry::path_through(
        (start.point, turned(start, 0), start.lead + fans[0].hold),
        (end.point, turned(end, 1), end.lead + fans[1].hold),
        via,
        fans[0].handles.min(fans[1].handles),
    )
}

#[cfg(test)]
thread_local! {
    /// Test counter (#316): the lays of a line's body on this thread, and
    /// the glyphs they placed, a line's that then drew as portals counted
    /// with the rest.
    pub(crate) static LINE_LAYS: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

/// Whether a connector's or a line link's body of `input`, resolved as
/// `resolved`, is laid as whole glyphs (`place_pitched`): a `Repeat`
/// whose text has a gap to pitch it at (`pattern_gap`). Any other body is
/// laid along its path as its fit says (`place_on_open`), which the
/// projection's work bound reads (#387). O(its glyphs).
pub(crate) fn laid_pitched(input: &ShapedRun, resolved: &crate::document::resolve::ResolvedPath) -> bool {
    resolved.fit == FitMode::Repeat && pattern_gap(input, resolved.spacing).is_some()
}

/// A line's own gap between two glyphs, and its glyphs' size: its
/// ornament's, or its `spacing` and line height for a text it cannot
/// measure. `(0, 0)` before its body is shaped. O(1).
pub(crate) fn gap_and_size(line: &LineState) -> (f32, f32) {
    line.flows[0].flow.as_ref().map_or((0.0, 0.0), |f| {
        let spacing = line.resolved.as_ref().map_or(0.0, |(r, _)| r.spacing);
        pattern_gap(&f.shaped, spacing).unwrap_or((spacing, f.shaped.line_height))
    })
}

/// A node's own opacity as its carry reads it: clamped to `0..=1`, and
/// `1` for a value that is not finite.
pub(crate) fn own_opacity(opacity: f32) -> f32 {
    if opacity.is_finite() {
        opacity.clamp(0.0, 1.0)
    } else {
        1.0
    }
}

/// A ring's `run` with its inks: an ornament's run `as_shaped` carries
/// them from its shaping, whatever `None`s it holds — glyphs that draw
/// nothing (#333); any other run — a text ring's, which carries none, or
/// one placement returned — is inked once a shaping, `was` holding the
/// last run inked and its inks.
fn ring_inked(
    run: &Arc<ShapedRun>,
    as_shaped: bool,
    was: Option<(Arc<ShapedRun>, Arc<ShapedRun>)>,
    fonts: &mut FontSystemLease,
) -> Arc<ShapedRun> {
    if as_shaped && !run.glyphs.iter().any(|g| g.letter) {
        return run.clone();
    }
    match was {
        Some((from, inked)) if Arc::ptr_eq(&from, run) => inked,
        _ => Arc::new(inked_run(run, fonts.fonts())),
    }
}

/// The canvas box the hide stage tries the placed glyph `g` of a path's
/// `run` by (#332): its ink where its ink was read, and otherwise its
/// advance by its line height — for a text path's glyphs, and a path's
/// whose placement rescaled or filled its run, whose inks are not read
/// ([`GlyphMetrics::ink`](crate::flow::GlyphMetrics::ink)). `None` for a
/// space. A glyph that draws nothing in a run whose inks were read (#333)
/// gets that box too, and is tried and indexed, which changes nothing
/// drawn. O(1).
pub(crate) fn glyph_ink(run: &ShapedRun, g: &PlacedGlyph) -> Option<Rect> {
    let metrics = run.glyphs.get(g.glyph as usize)?;
    if metrics.blank {
        return None;
    }
    Some(match metrics.ink {
        Some(ink) => Rect::new(
            g.pos + Vec2::new(0.0, run.baseline()) + ink.min,
            ink.max - ink.min,
        ),
        None => Rect::new(g.pos, Vec2::new(metrics.advance, run.line_height)),
    })
}

/// A cap of a line, resolved: its element, its spans' ids, and their
/// texts and styles.
type CapSpans = (NodeId, Vec<NodeId>, Vec<(String, ResolvedText)>);

/// `flow::ring_offset` over a ring's inner extent: `inset`, the summed line
/// heights of the rings inside it with what each was pushed out by, and a
/// `gap` after each of them. The
/// same arithmetic in the same order — the sum is a prefix kept ring by
/// ring from the innermost — so the offset is the one the slice form
/// gives.
fn clearance(inset: f32, gap: f32, (heights, rings): (f32, u32)) -> f32 {
    inset + heights + rings as f32 * gap
}

/// The oracle's shaping memo (#241, Tests). A test's check compares the
/// layers an update kept with a full projection of the same document,
/// after every change, and a full projection shapes every flow: in a
/// debug build that shaping is most of the suite's time. Shaping is a
/// pure function of the shape key, and the oracle compares shapes by
/// value, so the full projection a check makes may share the shaping of
/// an equal key it shaped before (`memo::sharing`). Within one projector
/// the shaping cache (`projection::shapes`, #304) shares equal keys in
/// every build; the memo is the same sharing across projectors, which
/// only the oracle's fresh full projections want, and the tests of the
/// projector's reuse (pointer-equal `Arc`s) never run inside `sharing`.
/// Outside the test build the memo is not there: a key the cache does
/// not hold is shaped.
pub(crate) mod memo {
    use std::sync::Arc;

    use crate::flow::{ShapedBox, ShapedRun};
    use crate::font::fonts::shapings_in_every_face;
    use crate::projection::state::{BoxKey, RunKey};

    /// Run `f` with equal keys sharing their shaping on this thread; a
    /// `sharing` inside another leaves it on when it returns.
    #[cfg(test)]
    pub(crate) fn sharing<R>(f: impl FnOnce() -> R) -> R {
        let was = shared::ON.with(|on| on.replace(true));
        let out = f();
        shared::ON.with(|on| on.set(was));
        out
    }

    /// The shaping of `key`: `shape`'s, or inside `sharing` an equal
    /// key's.
    pub(crate) fn run(key: &RunKey, shape: impl FnOnce() -> Arc<ShapedRun>) -> Arc<ShapedRun> {
        #[cfg(test)]
        if shared::ON.with(|on| on.get()) {
            let name = format!("{key:?}");
            if let Some(hit) = shared::RUNS.with(|m| m.borrow().get(&name).cloned()) {
                return hit;
            }
            let shaped = shape();
            shared::RUNS.with(|m| m.borrow_mut().insert(name, shaped.clone()));
            return shaped;
        }
        let _ = key;
        shape()
    }

    /// A placement of `input` with `params`: `place`'s, or inside
    /// `sharing` that of an equal placement of the very same input; and
    /// whether what it shaped looked for text in every face
    /// (`ProjectionInput::LastPass`).
    pub(crate) fn placed<P: std::fmt::Debug>(
        input: &Arc<ShapedRun>,
        params: &P,
        place: impl FnOnce() -> (Option<ShapedRun>, crate::flow::PlacedRun),
    ) -> (Option<ShapedRun>, crate::flow::PlacedRun, bool) {
        let (run, placed, last_pass, _) = laid(input, params, || {
            let (run, placed) = place();
            (run, placed, false)
        });
        (run, placed, last_pass)
    }

    /// [`placed`], and whether the placement is too long to lay, as `place`
    /// says.
    pub(crate) fn laid<P: std::fmt::Debug>(
        input: &Arc<ShapedRun>,
        params: &P,
        place: impl FnOnce() -> (Option<ShapedRun>, crate::flow::PlacedRun, bool),
    ) -> (Option<ShapedRun>, crate::flow::PlacedRun, bool, bool) {
        let place = || {
            let before = shapings_in_every_face();
            let (run, placed, too_long) = place();
            (run, placed, shapings_in_every_face() != before, too_long)
        };
        #[cfg(test)]
        if shared::ON.with(|on| on.get()) {
            let name = format!("{:p} {params:?}", Arc::as_ptr(input));
            let hit = shared::PLACED.with(|m| {
                m.borrow()
                    .get(&name)
                    .filter(|(kept, _)| Arc::ptr_eq(kept, input))
                    .map(|(_, out)| out.clone())
            });
            if let Some(hit) = hit {
                return hit;
            }
            let out = place();
            // A placement the fuzz harness's ceiling cut short is not the
            // input's: no later check may be given it.
            if crate::flow::FRAME_CUT.with(std::cell::Cell::get) {
                return out;
            }
            shared::PLACED.with(|m| m.borrow_mut().insert(name, (input.clone(), out.clone())));
            return out;
        }
        let _ = (input, params);
        place()
    }

    /// [`run`] for a box.
    pub(crate) fn boxed(key: &BoxKey, shape: impl FnOnce() -> Arc<ShapedBox>) -> Arc<ShapedBox> {
        #[cfg(test)]
        if shared::ON.with(|on| on.get()) {
            let name = format!("{key:?}");
            if let Some(hit) = shared::BOXES.with(|m| m.borrow().get(&name).cloned()) {
                return hit;
            }
            let shaped = shape();
            shared::BOXES.with(|m| m.borrow_mut().insert(name, shaped.clone()));
            return shaped;
        }
        let _ = key;
        shape()
    }

    #[cfg(test)]
    mod shared {
        use std::cell::{Cell, RefCell};
        use std::sync::Arc;

        use rustc_hash::FxHashMap;

        use crate::flow::{PlacedRun, ShapedBox, ShapedRun};

        /// A placement kept: the shaping it was of, and what [`super::laid`]
        /// answered for it.
        type Kept = (Arc<ShapedRun>, (Option<ShapedRun>, PlacedRun, bool, bool));

        thread_local! {
            pub(super) static ON: Cell<bool> = const { Cell::new(false) };
            pub(super) static RUNS: RefCell<FxHashMap<String, Arc<ShapedRun>>> = RefCell::default();
            pub(super) static BOXES: RefCell<FxHashMap<String, Arc<ShapedBox>>> = RefCell::default();
            pub(super) static PLACED: RefCell<FxHashMap<String, Kept>> = RefCell::default();
        }
    }
}
