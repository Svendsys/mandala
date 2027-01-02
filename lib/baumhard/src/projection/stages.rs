// SPDX-License-Identifier: MPL-2.0

//! The stages of a projection (#241 §5.3–5.5): what each node and unit
//! computes, the inputs it records reading, and the phases that order
//! them so each piece of work runs at most once per update.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};
use std::ops::Range;
use std::sync::Arc;

use glam::Vec2;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::arena::NodeId;
use crate::document::defaults::BUILT_IN;
use crate::document::element::{DocElement, DocKind};
use crate::document::ids::Document;
use crate::document::resolve::{
    carry_binding, resolve_far_beyond, resolve_frame, resolve_label, resolve_node, resolve_path,
    resolve_ring_in, resolve_text_in, Binding, Content, Input as DocInput, ResolvedText,
};
use crate::document::values::{Align, Anchor, FitMode, FontSize};
use crate::engine::tree::Tree;
use crate::flow::inked as inked_run;
use crate::flow::{
    chain_point, offset as offset_outline, offset_keeping_corners, outline, pattern_beat, pattern_gap,
    place_at_point, place_caps, place_on_closed, place_on_open_parted, place_pitched_capped,
    place_ring_clear, placed_inks, shape_box, shape_run, CapAt, CapLay, Clearings, Curve, EndAir, FlowSpan,
    PathEnd, PlacedGlyph, PlacedRun, Rect, RingLayout, ShapedRun, Trace, MAX_LINE_GLYPHS,
};
use crate::font::fonts::FontSystemLease;
use crate::gfx_structs::run::{GlyphOverrides, GlyphRunData, RunShape};
use crate::gfx_structs::shape::NodeShape;
use crate::projection::behind::drawn_wherever;
use crate::projection::geometry::{self, drawn_rect, label_center, points, Sides};
use crate::projection::input::{Dependent, ProjectionInput, Reads, Stage};
use crate::projection::rows::{hidden_sides, try_turn, Beside};
use crate::projection::shapes::ShapeCache;
use crate::projection::state::{
    Attach, BandLabel, Banded, BoxFlow, BoxKey, Capped, EndState, Fanned, FarState, JunctionKey, LabelState,
    Lean, LineState, NodeState, OwnFields, PathFlow, Placed, ProjectedUnit, RingInks, RingResolved, RunFlow,
    RunKey, Tag, TrailFlow, UnitBody, Voice, LINE_SLOTS,
};
use crate::projection::structure::element;
use crate::projection::trails::TrailWay;
use crate::projection::voice;
use crate::projection::Projector;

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
    /// Before phase C: nodes a child of which came, went or was hung
    /// elsewhere. One whose own box or a child's moved is found from
    /// `regions_moved`.
    pub(crate) families: FxHashSet<NodeId>,
    /// Before phase C: where the body of a node came or went, which the
    /// lines to hidden children may run through
    /// ([`Projector::tried`]).
    pub(crate) bodies_moved: Vec<Rect>,
    /// Phase C, once every line's ends are found: the junctions whose
    /// members came, went or moved, each fanned once.
    fans: FxHashSet<JunctionKey>,
    /// Phase C, once the sides are fanned: connectors and links to
    /// lay.
    lay: Vec<NodeId>,
    /// Phase C, once every line is laid and the voices at each node are
    /// leaned apart: far lines whose voices to place.
    ends: Vec<NodeId>,
    /// Once every path is laid and every ring and section placed, before the
    /// voices are leaned: the elements whose region may have moved — whose geometry or reach
    /// was marked, and the nodes a section of which was placed elsewhere or
    /// dropped — and the paths to hide glyphs of (#332).
    regions_moved: FxHashSet<NodeId>,
    /// Phase D: the nodes that came to hide paths elsewhere, or at other
    /// zooms, with nothing of them moved: those whose opacity went to or
    /// from 0, or whose zoom window changed (#420).
    hiding_changed: FxHashSet<NodeId>,
    /// Phase C: where a line drawn whole came or went
    /// ([`Projector::whole`]): what the voices look at there (#427).
    unsettled: Vec<Rect>,
    /// Phase C: where the place of a voice came or went
    /// ([`Projector::places`]): what those at other nodes give way to
    /// (#453).
    replaced: Vec<Rect>,
    hide: Vec<NodeId>,
    /// The first words of each node a far line of this update leads to,
    /// however many do (#436): the tree does not change while it runs.
    names: FxHashMap<NodeId, voice::Name>,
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
pub(crate) fn shaped_run(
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
        memo::run(key, || {
            Arc::new(shape_run(&flow_spans(memo::to_shape(&key.spans)), 1.0, fonts))
        })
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
            Arc::new(shape_box(
                &flow_spans(memo::to_shape(&key.spans)),
                key.min,
                key.align,
                fonts,
            ))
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
            self.deps.add(dep, &[ProjectionInput::LastPass]);
        }
    }

    /// Mark `dep` to run, in the phase its stage and unit belong to.
    /// O(1).
    pub(crate) fn queue(&self, work: &mut PhaseWork, dep: Dependent) {
        let body = self.units.get(&dep.unit).map(|u| &u.body);
        let path = matches!(body, Some(UnitBody::Line(_)));
        let phase = match dep.stage {
            Stage::Carry => CARRY,
            // A section's geometry is its box: due in the sections phase,
            // before its node is measured from it.
            Stage::Geometry if matches!(body, Some(UnitBody::Section(_))) => SECTIONS,
            // A path's is where it leaves its nodes, found for every path
            // before any is laid (#296).
            Stage::Geometry if path => PATHS,
            Stage::Geometry => MEASURE,
            Stage::Place if path => LAY,
            Stage::Ends => ENDS,
            Stage::Hide => HIDE,
            _ => match body {
                Some(UnitBody::Section(_)) if dep.stage == Stage::Resolve => SECTIONS,
                Some(UnitBody::Section(_)) | Some(UnitBody::Ring(_)) => PLACE,
                Some(UnitBody::Line(_)) => PATHS,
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
        self.line_up(tree, work);
        while let Some(id) = work.paths.pop() {
            if work.take(Dependent::new(id, Stage::Resolve)) {
                self.path_resolve(tree, id, work, fonts);
            }
            if work.take(Dependent::new(id, Stage::Geometry)) {
                self.line_ends(tree, id, work);
            }
        }
        work.phase = FANS;
        // The sides first: the voices at a node keep clear of the paths
        // leaving it as their sides were just fanned (#421), so a node a
        // side was fanned at, and the other node of each path a fan
        // changed, leans its voices again, after.
        let (sides, mut held): (Vec<JunctionKey>, FxHashSet<JunctionKey>) = {
            let (sides, held) = std::mem::take(&mut work.fans)
                .into_iter()
                .partition(|k| k.1.is_some());
            (sides, held.into_iter().collect())
        };
        // A path whose fan changed changes its curve at its other end too,
        // where that node's bands and voices keep clear of it.
        let mut nodes: BTreeSet<NodeId> = BTreeSet::new();
        for key in sides {
            nodes.insert(key.0);
            nodes.extend(self.refan(key, work));
        }
        for node in nodes.clone() {
            nodes.extend(self.settle(node, work));
        }
        held.extend(
            nodes
                .into_iter()
                .map(|n| (n, None))
                .filter(|k| self.junctions.contains_key(k)),
        );
        work.phase = LAY;
        let mut labels = Vec::new();
        let mut beside: BTreeSet<NodeId> = BTreeSet::new();
        while let Some(id) = work.lay.pop() {
            if work.take(Dependent::new(id, Stage::Place)) {
                let was = self.band_label(id);
                self.line_place(tree, id, work, fonts);
                self.queue(work, Dependent::new(id, Stage::Hide));
                let now = self.band_label(id);
                if was != now {
                    // The lines beside it in its band stop short of its
                    // label: lines of words are laid again, once every label
                    // stands. A label's place hangs on how its own line's
                    // text is laid at the most, never on another label.
                    beside.extend(self.lines_beside(id));
                    labels.extend(was.into_iter().chain(now).map(|label| label.text));
                }
            }
            if work.lay.is_empty() {
                for line in std::mem::take(&mut beside) {
                    self.queue(work, Dependent::new(line, Stage::Place));
                }
            }
        }
        self.path_cells.each_meeting(&labels, |path| {
            self.queue(work, Dependent::new(path, Stage::Hide));
        });
        // Where the nodes hide what is behind them: the voices keep their
        // texts clear of it, so it is known before they lean.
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
        // The voices at a node after its lines are laid: a line is far or
        // not by its lay (#316), so only then is it known which lines the
        // voices keep clear of, and which voices there are. And those that
        // looked where a node or a line drawn whole came or went. The voices
        // of each node take their places as if there were none elsewhere
        // (#427). Then it is settled which of them give way to one elsewhere
        // (#453), at the nodes that looked where a place changed, and those
        // find another place, at the nodes that looked where a voice came to
        // give way or to stay. They look at places of the first round alone,
        // which nothing after it changes, so a change goes no further.
        work.phase = HELD;
        held.extend(std::mem::take(&mut work.fans));
        rects.append(&mut work.unsettled);
        let mut first: BTreeSet<NodeId> = BTreeSet::new();
        first.extend(held.into_iter().map(|key| key.0));
        for &rect in &rects {
            self.looks.any_within(rect, |node| {
                first.insert(node);
                false
            });
        }
        for &node in &first {
            self.take_places(node, work);
        }
        rects.append(&mut work.replaced);
        let mut second = first;
        self.giving_near(&rects, &mut second);
        for &node in &second {
            self.settle_ways(node, work);
        }
        let mut third = second;
        self.giving_near(&std::mem::take(&mut work.replaced), &mut third);
        for node in third {
            self.give_way(node, work);
        }
        work.phase = ENDS;
        while let Some(id) = work.ends.pop() {
            if work.take(Dependent::new(id, Stage::Ends)) {
                self.voices_place(tree, id);
                self.queue(work, Dependent::new(id, Stage::Hide));
            }
        }
        work.phase = HIDE;
        while let Some(id) = work.hide.pop() {
            if work.take(Dependent::new(id, Stage::Hide)) {
                self.hide(id);
            }
        }
        work.phase = DONE;
        self.trails.settle();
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
        work.bodies_moved
            .extend(self.bodies.get(id).map(|(rect, _)| rect));
        work.bodies_moved.push(rect);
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
        let mut line = None;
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
                // inks (rulings B52.2 and B63.1), so they are read before
                // it is.
                let clear = matches!(ring.fit, FitMode::Repeat) && !layout.directional.is_set();
                let inked = clear.then(|| ring_inked(&input, true, was_inked.take(), fonts));
                let params = (&path, frame.start, frame.direction, &ring.fit, &layout, &text);
                let mut lay = || {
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
                };
                #[cfg(any(test, fuzzing))]
                let mut lay = || note_ring_lay(id, &mut lay);
                let (replaced, placed, last_pass) = memo::placed(&input, &params, &mut lay);
                was_inked = inked.map(|inked| (input.clone(), inked)).or(was_inked);
                // A filler or a side ornament, shaped as it is placed.
                if last_pass {
                    self.deps
                        .add(Dependent::new(id, Stage::Place), &[ProjectionInput::LastPass]);
                }
                line = Some(offset_outline(&path, placed.pushed).grown(placed.beads));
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
        // straight side and keeps its box. And the line through its beads,
        // which one that arrives over a hole in it stops on (#386).
        let reach_changed = state.inks != inks || state.line != line;
        state.extent = Some(extent);
        state.ink = ink;
        state.inks = inks;
        state.line = line;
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
            if let Some(node) = self.nodes.get_mut(&node) {
                node.rings.take();
            }
            self.mark(work, ProjectionInput::Reach(node));
        }
    }

    /// Phase C, resolution, for a connector or a link: whether it is
    /// drawn — its `visible`, both its ends drawn — and its flows'
    /// texts, shaped again where their keys changed.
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
            && visible;
        let binding = Binding::Carried(self.nodes.get(&owner).and_then(|n| n.binding));
        if !drawn {
            // A path not drawn leaves no end at a junction.
            self.leave_junctions(id, work);
            self.unhide(id);
            self.deps.record(Dependent::new(id, Stage::Resolve), &reads);
            self.deps.clear(Dependent::new(id, Stage::Geometry));
            self.deps.clear(Dependent::new(id, Stage::Place));
            // Its label is not drawn either, so it leaves the label
            // index: a label of a path not drawn has no position. It
            // keeps its id, so drawing the path again indexes it anew.
            let mut label = None;
            if let Some(unit) = self.units.get_mut(&id) {
                for slot in &mut unit.slots {
                    slot.want = None;
                }
                // Nor does it keep its shapings — its body's, its caps'
                // and its label's. It reads no text
                // while it is not drawn, so it reads no installed family,
                // and a rescan that finds one does not reach it
                // (`Projector::update_faces`): kept, a shaping in the
                // stand-in would be found again by its unchanged key when
                // the path is drawn again. Dropped, it shapes anew then, in
                // the faces the font system has then (#329, the review of
                // #390). Once per hide and show.
                unit.body.forget_shapings();
                if let UnitBody::Line(line) = &mut unit.body {
                    line.drawn = false;
                    line.ends = ends;
                    label = line.label.id;
                }
            }
            if let Some(label) = label.filter(|label| self.label_hosts.get(label) == Some(&id)) {
                self.label_hosts.remove(&label);
            }
            return;
        }
        self.line_resolve(tree, id, ends, binding, reads, fonts);
        self.note_last_pass(Dependent::new(id, Stage::Resolve));
        self.queue(work, Dependent::new(id, Stage::Geometry));
    }

    /// [`Self::path_resolve`] for a connector or a link.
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
        let beyond = resolve_far_beyond(tree, &mut Reads(&mut reads));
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
        line.read_air(fonts);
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
                    line.read_cap(k, fonts);
                }
                None => {
                    *flow = PathFlow::default();
                    line.cap_inks[k] = None;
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
                line.label.read_letters(fonts);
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

    /// Before phase C: find again how the children of a node stand (#453),
    /// where the box of the node or of a child may have moved, or a child
    /// came or went, or a node moved where the lines to hidden children were
    /// tried ([`Self::tried`]), and mark each child whose side changed. Each
    /// such node's children once: O(n log n) in them, and the nodes along
    /// the lines tried.
    fn line_up(&mut self, tree: &Tree<DocElement>, work: &mut PhaseWork) {
        let mut families = std::mem::take(&mut work.families);
        for id in &work.regions_moved {
            if let Some(state) = self.nodes.get(id) {
                families.insert(*id);
                families.extend(state.parent);
            }
        }
        for rect in std::mem::take(&mut work.bodies_moved) {
            families.extend(self.tried.within(rect));
        }
        for parent in families {
            let Some(own) = self.reach(parent) else {
                continue;
            };
            let (children, boxes): (Vec<NodeId>, Vec<Rect>) = parent
                .children(tree.arena())
                .filter_map(|child| Some((child, self.reach(child)?)))
                .unzip();
            let place: FxHashMap<NodeId, usize> = children.iter().copied().zip(0..).collect();
            let mut seen: Option<Rect> = None;
            let sides = hidden_sides(own, &boxes, |k, turn, along| {
                let beside = |node| match place.get(&node) {
                    Some(&i) if along[i] => Beside::Turning,
                    Some(_) => Beside::Sibling,
                    None => Beside::Other,
                };
                let (ids, rects) = ([parent, children[k]], [own, boxes[k]]);
                let (tried, round) = try_turn(&self.bodies, ids, rects, turn, beside);
                seen = Some(seen.map_or(round, |seen| seen.union(&round)));
                tried
            });
            match seen {
                Some(seen) => self.tried.set(parent, seen, NodeShape::Rectangle),
                None => self.tried.remove(parent),
            }
            for (child, hidden) in children.into_iter().zip(sides) {
                if let Some(state) = self.nodes.get_mut(&child).filter(|s| s.hidden != hidden) {
                    state.hidden = hidden;
                    self.mark(work, ProjectionInput::HiddenSide(child));
                }
            }
        }
    }

    /// The sides that a line from `from` to `to` takes at its `auto` ends
    /// where a sibling hides the ray's (#453): the one found for the one of
    /// the two that is a child of the other, so that a link beside a
    /// connector goes with it. A line between other nodes has none.
    fn hidden_of(&self, from: NodeId, to: NodeId, reads: &mut Vec<ProjectionInput>) -> [Option<Anchor>; 2] {
        reads.extend([ProjectionInput::Parent(from), ProjectionInput::Parent(to)]);
        let mut hidden = |child: NodeId, parent: NodeId| {
            let state = self.nodes.get(&child).filter(|s| s.parent == Some(parent))?;
            reads.push(ProjectionInput::HiddenSide(child));
            state.hidden
        };
        [hidden(from, to), hidden(to, from)]
    }

    /// Phase C for a connector's or link's geometry (#296): where it
    /// leaves each of its nodes — the side of the node's reach box its
    /// `anchors` name, or that faces the other end; the side's midpoint
    /// and normal — and how far it must turn from a neighbor leaving the
    /// same point. Marks the junctions an end moved at, so the paths
    /// that share them are laid again, and queues its own lay. O(1).
    fn line_ends(&mut self, tree: &Tree<DocElement>, id: NodeId, work: &mut PhaseWork) {
        let Some((anchors, via, straight, far, crossings)) =
            element(tree, id).and_then(DocElement::as_path).map(|p| {
                (
                    p.anchors,
                    p.control_points.clone(),
                    p.straight,
                    p.far,
                    p.crossings,
                )
            })
        else {
            return;
        };
        let Some(UnitBody::Line(line)) = self.units.get(&id).map(|u| &u.body) else {
            return;
        };
        let Some((from, to)) = line.ends.filter(|_| line.drawn) else {
            return;
        };
        let mut reads = vec![
            ProjectionInput::Geometry(from),
            ProjectionInput::Geometry(to),
            ProjectionInput::Reach(from),
            ProjectionInput::Reach(to),
        ];
        let hidden = self.hidden_of(from, to, &mut reads);
        let tag = self.tag(tree, id, &mut reads);
        self.deps.record(Dependent::new(id, Stage::Geometry), &reads);
        let (Some(a), Some(b)) = (self.reach(from), self.reach(to)) else {
            return;
        };
        // How far apart two paths' first glyphs must leave one point to
        // clear each other by this one's own gap, and how far its first two
        // glyphs reach, which leave along its side before it bends: of its
        // body, and with a cap the first of them (ruling V1-B49.5).
        let (gap, ink) = gap_and_ink(line);
        let caps = [0, 1].map(|k| line.cap_ink(k).map(|cap| cap.size));
        let size = ink.max_element();
        // Two first glyphs leave the point side by side or across a slope,
        // where an upright box reaches as far as its diagonal. Words are
        // held out to where the whole line clears its neighbors (#431).
        let air = line.end_air();
        let apart = |normal: Vec2, cap: Vec2| match air {
            Some(air) if cap == Vec2::ZERO => (std::f32::consts::PI, air.across(normal)),
            Some(air) => {
                let diagonal = cap.max_element() * std::f32::consts::SQRT_2;
                (std::f32::consts::PI, air.across(normal).max(gap + diagonal))
            }
            None => {
                let diagonal = size.max(cap.max_element()) * std::f32::consts::SQRT_2;
                (geometry::spread(gap, diagonal), gap + diagonal)
            }
        };
        let tall = air.map_or(size, |air| air.tall());
        // One whose text is not repeated has nothing to go on with after an
        // opening: it is crossed by none.
        let repeats = line
            .resolved
            .as_ref()
            .is_some_and(|(r, _)| r.fit == FitMode::Repeat);
        let strand = |normal: Vec2| match air {
            Some(air) => geometry::Strand {
                ink: air.ink(),
                gap: 0.0,
                word: air.word,
                air: air.at(normal),
            },
            None => geometry::Strand {
                ink: Vec2::splat(size),
                gap,
                ..Default::default()
            },
        };
        let ends = [
            (from, a, anchors.0, b, hidden[0], caps[0]),
            (to, b, anchors.1, a, hidden[1], caps[1]),
        ];
        let attach = ends.map(|(node, own, anchor, other, free, cap)| {
            let side = match (anchor, free) {
                (Anchor::Auto, Some(side)) => side,
                _ => geometry::side_toward(own, anchor, other.center()),
            };
            let (point, normal) = geometry::side_point(own, side);
            let mark = |cap: Vec2| {
                air.is_none().then(|| geometry::Mark {
                    gap,
                    across: normal.perp().abs().dot(ink.max(cap)),
                    ahead: normal.abs().dot(ink.max(cap)),
                })
            };
            let lead = |cap: Vec2| 2.0 * (gap + size.max(cap.max_element()));
            let (spread, clear) = apart(normal, Vec2::ZERO);
            Attach {
                node,
                side,
                free: anchor == Anchor::Auto,
                point,
                normal,
                spread,
                clear,
                mark: mark(Vec2::ZERO),
                lead: lead(Vec2::ZERO),
                tall,
                side_half: 0.5 * normal.perp().abs().dot(own.size),
                strand: repeats.then(|| strand(normal)),
                cap: cap.map(|cap| {
                    let (spread, clear) = apart(normal, cap);
                    Capped {
                        size: Vec2::new(normal.perp().abs().dot(cap), normal.abs().dot(cap)),
                        spread,
                        clear,
                        mark: mark(cap),
                        lead: lead(cap),
                    }
                }),
            }
        });
        let Some(UnitBody::Line(line)) = self.units.get_mut(&id).map(|u| &mut u.body) else {
            return;
        };
        let [start, end] = attach.map(|a| a.point.as_dvec2());
        line.apart = far || start.distance(end) > f64::from(line.beyond);
        let apart = line.apart;
        if apart {
            (line.fans, line.tags) = Default::default();
        }
        line.tag = tag;
        let old = std::mem::replace(&mut line.attach, attach.map(Some));
        (line.via, line.straight, line.crossings) = (via, straight, crossings);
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

    /// What the label of the line `id` asks of its band, if it has one: its
    /// place among the band's lines is the junction's to say. Its `reads`
    /// but for the label's own fields, a touch of which
    /// [`touch_stage`](Self::touch_stage) sorts. O(1).
    pub(crate) fn tag(
        &self,
        tree: &Tree<DocElement>,
        id: NodeId,
        reads: &mut Vec<ProjectionInput>,
    ) -> Option<Tag> {
        let line = self.line(id)?;
        let (from, to) = line.ends?;
        let (label, flow) = (line.label.id?, line.label.flow.as_ref()?);
        let count = reads.len();
        let resolved = resolve_label(tree, label, &mut Reads(reads));
        let own = ProjectionInput::Doc(DocInput::Placement(label));
        let kept: Vec<_> = reads.drain(count..).filter(|read| *read != own).collect();
        reads.extend(kept);
        let offset = Some(resolved.offset).filter(|o| o.is_finite()).unwrap_or(0.0);
        Some(Tag {
            line: id,
            at: 0,
            aside: [0.0; 2],
            size: flow.shaped.size,
            free: match resolved.t {
                Some(_) => None,
                None => Some(if from < to { -offset } else { offset }),
            },
        })
    }

    /// Where the label of the line `id` stands and in what zoom window,
    /// where it is in a band: what the lines beside it stop short of
    /// (#443). O(its glyphs).
    pub(crate) fn band_label(&self, id: NodeId) -> Option<BandLabel> {
        let line = self.line(id).filter(|l| !l.tags.is_empty() && l.far.is_none())?;
        let run = line.laid[3].as_ref().filter(|run| run.opacity() > 0.0)?;
        let RunShape::Box(label) = run.shaped() else {
            return None;
        };
        let at = |rect: Rect| Rect::new(run.origin() + rect.origin, rect.size);
        Some(BandLabel {
            text: at(label.text_box()?),
            letters: at(line.label.letters()?),
            zoom: run.zoom(),
        })
    }

    /// The lines of words in the band of the labeled line `id`, itself left
    /// out: those whose text opens for its label (#443). O(the lines of its
    /// side of a node, times the labels of their bands).
    fn lines_beside(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        let start = self.line(id).and_then(|line| line.attach[0]);
        let joined = start.and_then(|a| self.junctions.get(&(a.node, Some(a.side))));
        joined.into_iter().flatten().copied().filter(move |&other| {
            let named = |line: &LineState| line.opens() && line.tags.iter().any(|tag| tag.line == id);
            other != id && self.line(other).is_some_and(named)
        })
    }

    /// Take the path `id` out of every junction it has an end at, each to
    /// be fanned again, and a far line drawn along its path again.
    /// O(the paths there).
    pub(crate) fn leave_junctions(&mut self, id: NodeId, work: &mut PhaseWork) {
        self.come_near(id, work);
        self.whole.set(id, Vec::new(), 0.0, &mut work.unsettled);
        let keys: Vec<JunctionKey> = match self.units.get_mut(&id).map(|u| &mut u.body) {
            Some(UnitBody::Line(line)) => std::mem::take(&mut line.attach)
                .iter()
                .flatten()
                .map(|a| (a.node, Some(a.side)))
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
    /// for a node not drawn. O(1), but for [`Self::rings_of`]' first look.
    pub(crate) fn reach(&self, node: NodeId) -> Option<Rect> {
        let n = self.nodes.get(&node)?;
        Some(self.rings_of(n).reach.unwrap_or(n.rect))
    }

    /// What the rings of `node` take. O(1) once it is gathered, which is
    /// O(its units, and its rings' glyphs) after a ring of it changed: a
    /// hub's lines read it at every end (#436).
    fn rings_of<'a>(&self, node: &'a NodeState) -> &'a RingInks {
        node.rings.get_or_init(|| {
            #[cfg(test)]
            NODE_READS.set(NODE_READS.get() + 1);
            let rings = || {
                let bodies = node.units.iter().filter_map(|u| self.units.get(u));
                bodies.filter_map(|u| match &u.body {
                    UnitBody::Ring(ring) => Some(ring),
                    _ => None,
                })
            };
            RingInks {
                reach: rings().filter_map(|r| r.ink).reduce(|a, b| a.union(&b)),
                inks: rings().flat_map(|r| r.inks.iter().copied()).collect(),
                // The units stand in the order they were added, which is
                // not the rings' own once one is put inside another.
                line: rings()
                    .filter(|r| !r.inks.is_empty())
                    .max_by_key(|r| r.extent.map(|(_, place)| place))
                    .and_then(|r| r.line),
            }
        })
    }

    /// The outline of `node` and how far its rings stand out past it: what
    /// a voice bound to none of its sides starts from (#427). `None` for a
    /// node not drawn. O(1), but for [`Self::rings_of`]' first look and an
    /// ellipse's arc-length table.
    fn rim(&self, node: NodeId) -> Option<geometry::Rim<'_>> {
        let reach = self.reach(node)?;
        Some(geometry::Rim::new(&self.nodes.get(&node)?.outline, reach))
    }

    /// Where the voice at `line`'s end `k` starts with nothing in its way
    /// (#427): where its node's `rim` faces the other node, or, at a side
    /// its line's anchor names, where the line would leave it. O(1), but on
    /// an ellipse a nearest-point search.
    fn stand(&self, line: &LineState, k: usize, rim: &geometry::Rim) -> geometry::Stand {
        let [Some(at), Some(to)] = [line.attach[k], line.attach[1 - k]] else {
            return geometry::Stand::default();
        };
        if !at.free {
            return geometry::Stand {
                point: at.point,
                normal: at.normal,
            };
        }
        // A line from a node to itself leaves from the side it would.
        let toward = match self.nodes.get(&to.node).filter(|_| to.node != at.node) {
            Some(other) => other.rect.center(),
            None => at.point,
        };
        rim.stand(rim.facing(toward))
    }

    /// The boxes a path's end glyph at `node` keeps its gap from: every
    /// drawn ring's inks, or its drawn rectangle where it draws no ring.
    /// O(1), but for [`Self::rings_of`]' first look.
    fn reach_inks(&self, node: NodeId) -> Arc<[Rect]> {
        let Some(n) = self.nodes.get(&node) else {
            return Arc::default();
        };
        match &self.rings_of(n).inks {
            inks if inks.is_empty() => Arc::new([n.rect]),
            inks => inks.clone(),
        }
    }

    /// Where a path's end glyph at `node` stops that finds no ring's ink to
    /// keep its gap from ([`PathEnd::stop`]): where the way the path leaves
    /// by, from where its curve `way` starts, or ends where it is its `last`,
    /// crosses the line through the middles of the largest beads of the
    /// node's outermost drawn ring ([`line`](crate::projection::state::RingState::line)) — on the
    /// side of the node whose outward normal is `normal`, where it leaves,
    /// whichever way it does (#386). `None` for a node that draws no ring.
    /// O(1), but for [`Self::rings_of`]' first look.
    fn stop(&self, node: NodeId, normal: Vec2, way: Option<&Curve>, last: bool) -> Option<f32> {
        let line = self.rings_of(self.nodes.get(&node)?).line?;
        let (way, t) = (way?, f32::from(u8::from(last)));
        // As the lay reads it ([`Track::ends`](crate::flow)).
        let along = way.derivative(t).try_normalize().unwrap_or(Vec2::X);
        let (from, out) = (way.point(t), if last { -along } else { along });
        Some(line.crossing(from, out, out.dot(normal) < 0.0))
    }

    /// Phase C, between the ends and the lays: fan the side `key` once
    /// (#296, rule 4). The paths that leave one side of a node are ordered
    /// by their turn toward their other ends (a straight path by its own
    /// direction), those between the same two sides given their places in
    /// one band ([`bands_of`], #438), all given their turns and holds
    /// ([`geometry::fan`]), and untangled along their whole length
    /// ([`geometry::untangle`]). Each member whose value changed is queued
    /// to be laid again, and no other: a drag that keeps the order lays the
    /// dragged path alone. The voices at a node take their places after
    /// ([`Self::take_places`]).
    ///
    /// Returns the nodes at the other ends of the paths a side's fan
    /// changed, whose curves there changed with it: what phase C leans
    /// the voices of again.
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
    /// moves may take every round, while they stay too near (#346).
    ///
    /// [`UNTANGLE_ROUNDS`]: geometry::UNTANGLE_ROUNDS
    fn refan(&mut self, key: JunctionKey, work: &mut PhaseWork) -> Vec<NodeId> {
        // The voices at a node, a junction of no side: [`Self::take_places`].
        let (Some(side), Some(members)) = (key.1, self.junctions.get(&key)) else {
            return Vec::new();
        };
        let at = |p: &NodeId| self.units.get(p).map(|u| &u.body);
        let (mut changed, mut far): (Vec<NodeId>, Vec<NodeId>) = (Vec::new(), Vec::new());
        // Each path's end here and its other end.
        let mut fan: Vec<FanEnd> = members
            .iter()
            .filter_map(|p| match at(p) {
                Some(UnitBody::Line(line)) => line.attach.iter().enumerate().find_map(|(k, a)| {
                    let (here, there) = (a.as_ref()?, line.attach[1 - k].as_ref()?);
                    let own = || (line.via.clone(), line.straight, line.crossings);
                    (here.node == key.0 && here.side == side).then(|| {
                        let (via, straight, crossings) = own();
                        (*p, k, *here, *there, via, straight, crossings)
                    })
                }),
                _ => None,
            })
            .collect();
        // Its control points, from here on.
        let onward = |m: &FanEnd| -> Vec<Vec2> {
            let mut via = m.4.clone();
            if m.1 == 1 {
                via.reverse();
            }
            via
        };
        // A straight path leaves in its one segment's direction,
        // which no fan turns: the others fan round it.
        let bands = bands_of(key.0, &fan);
        let band_of = |m: &FanEnd| bands.binary_search_by_key(&far_side(&m.3), |b| b.far).ok();
        // A path in none is fanned with its caps, the lines of a band by
        // their bodies (V1-B49.5).
        for m in &mut fan {
            if in_band(&bands, m).is_none() {
                (m.2, m.3) = (m.2.with_cap(), m.3.with_cap());
            }
        }
        // Where a path goes from here: its other end, or the first of its
        // own control points; and the turn it runs in there.
        let next = |m: &FanEnd| -> [Vec2; 2] {
            let mut knots = geometry::knots(m.2.point, m.3.point, &onward(m));
            knots.push(m.3.point - m.3.normal);
            [knots[1], knots[2]]
        };
        let ranged = |m: &FanEnd| {
            let ([first, then], from) = (next(m), m.2.point);
            let to = |v: Vec2| geometry::turn_to(m.2.normal, v);
            geometry::range(
                to(first - from),
                to(then - if m.4.is_empty() { first } else { from }),
            )
        };
        // Whether a path is a line of words, and one of them is (#431).
        let words = |p: &NodeId| match at(p) {
            Some(UnitBody::Line(line)) => line.end_air().is_some(),
            _ => false,
        };
        let worded = fan.iter().any(|m| words(&m.0));
        let alone = fan.len() == 1;
        // How the side at a path's other end stands to this one, where
        // no control point bends the path between them.
        let sides = |m: &FanEnd| m.4.is_empty().then(|| Sides::of(m.2.normal, m.3.normal));
        // How far ahead of its side a fan may hold a path out that goes
        // on to a side facing it.
        let room = |m: &FanEnd, short: f32| {
            let Some(Sides::Facing(across, _)) = sides(m) else {
                return None;
            };
            let way = m.3.point - m.2.point;
            Some(geometry::hold_room(
                way.length(),
                way.dot(across) - m.2.lead - m.3.lead - short,
                worded,
            ))
        };
        // How far a path leans toward its other end.
        let lean = |m: &FanEnd| {
            let to = m.3.point + m.3.normal * m.3.lead - m.2.point - m.2.normal * m.2.lead;
            let (ahead, aside) = (to.dot(m.2.normal), m.2.normal.perp_dot(to));
            match sides(m) {
                Some(Sides::Facing(..)) => geometry::lean(ahead, aside, alone && worded),
                Some(Sides::Round(..)) => geometry::lean_round(ahead, aside),
                Some(Sides::Alike) | None => 0.0,
            }
        };
        let member = |(m, &short): (&FanEnd, &f32)| geometry::FanMember {
            spread: m.2.spread,
            clear: m.2.clear,
            mark: m.2.mark,
            fixed: m.5.then(|| geometry::turn_to(m.2.normal, m.3.point - m.2.point)),
            chord: m.2.point.distance(m.3.point),
            range: ranged(m),
            lean: lean(m),
            room: room(m, short),
            band: band_of(m),
            cap: m.2.cap.map(|cap| (cap.spread, cap.clear, cap.mark)),
        };
        let hold = geometry::fan_hold(&fan.iter().map(|m| member((m, &0.0))).collect::<Vec<_>>());
        // In the order each turns toward its other end's lead, seen
        // from where the fan's leads end: the way their curves run;
        // a straight path by the turn it leaves in.
        let lead = fan.iter().map(|m| m.2.lead).fold(0.0_f32, f32::max);
        // Words hold a fan out much farther than marks do, and no path
        // is held past a quarter of its chord: beside words, the turns
        // are seen from no farther out than the shortest path goes.
        let quarter = 0.25
            * fan
                .iter()
                .map(|m| m.2.point.distance(m.3.point))
                .fold(f32::INFINITY, f32::min);
        let reach = if worded {
            (lead + hold).min(quarter)
        } else {
            lead + hold
        };
        // Nor from past where a path between facing sides is held to.
        let reach = fan
            .iter()
            .filter_map(|m| room(m, 0.0))
            .fold(reach, |r, room| r.min(lead + room));
        // The lines between the same two sides, in the band or not, turn
        // toward the other by one lead, the longest of theirs; which
        // of them comes first their ids say, the other way round at
        // the other end, so none crosses another.
        let mut mates: BTreeMap<(NodeId, u8), (NodeId, f32)> = BTreeMap::new();
        for m in &fan {
            let (first, lead) = mates.entry(far_side(&m.3)).or_insert((m.0, m.3.lead));
            (*first, *lead) = (m.0.min(*first), m.3.lead.max(*lead));
        }
        let reached = |m: &FanEnd| {
            let (_, ends) = mates[&far_side(&m.3)];
            let to = m.3.point + m.3.normal * ends - m.2.point;
            geometry::turn_to(m.2.normal, to - m.2.normal * reach)
        };
        // That view tells a line that comes round into a side from the
        // others, but not two to facing sides at different depths:
        // from there these tell as they start, from far behind as they
        // end, and neither alone keeps them apart. Among themselves
        // they stand as seen from as far behind the fan as the nearest
        // of them lies ahead of it, in the places that the common view
        // gives them all together: turns seen from two points are
        // never compared. Where a node is dragged until its line comes
        // round into a side, that line takes a new place, and the
        // others keep their order unless it was the nearest. A
        // straight one runs as it is seen from the fan itself, and so
        // are those beside it.
        let faces = |m: &FanEnd| {
            let (_, ends) = mates[&far_side(&m.3)];
            let to = m.3.point - m.2.point + m.3.normal * ends;
            let facing = matches!(Sides::of(m.2.normal, m.3.normal), Sides::Facing(..));
            m.5 || facing && to.dot(m.2.normal) > lead
        };
        let mut facing: Vec<&FanEnd> = fan.iter().filter(|m| faces(m)).collect();
        let back = match fan.iter().any(|m| m.5) {
            true => 0.0,
            false => facing
                .iter()
                .map(|m| (m.3.point - m.2.point).dot(m.2.normal))
                .fold(f32::INFINITY, f32::min),
        };
        let seen = |m: &FanEnd| {
            let to = m.3.point - m.2.point;
            geometry::turn_to(m.2.normal, to + m.2.normal * back)
        };
        let mut places: Vec<f32> = facing.iter().map(|m| reached(m)).collect();
        places.sort_by(f32::total_cmp);
        let group = |m: &FanEnd| mates[&far_side(&m.3)].0;
        facing.sort_by(|a, b| {
            let between = || group(a).cmp(&group(b));
            seen(a).total_cmp(&seen(b)).then_with(between)
        });
        // The lines between the same two sides share the first's place.
        let mut placed: BTreeMap<(NodeId, usize), f32> = BTreeMap::new();
        for alike in facing.chunk_by(|a, b| group(a) == group(b) && seen(a) == seen(b)) {
            let place = places[placed.len()];
            placed.extend(alike.iter().map(|m| ((m.0, m.1), place)));
        }
        let order = |m: &FanEnd| placed.get(&(m.0, m.1)).copied().unwrap_or_else(|| reached(m));
        // One with control points of its own goes to the side of them
        // that it bends to. Which of two such sets of lines comes
        // first where they tie, the first line of each says.
        let lean = |m: &FanEnd| {
            let from = m.2.point + m.2.normal * reach;
            (!m.4.is_empty()).then(|| geometry::turn_to(m.2.normal, next(m)[0] - from))
        };
        fan.sort_by(|a, b| {
            let (x, y) = (order(a), order(b));
            let bent = || {
                let lean = |m| lean(m).unwrap_or_else(|| reached(m));
                lean(a).total_cmp(&lean(b))
            };
            // Lines that cross an odd number of times end in the
            // other order than they begin (#443).
            let turns = band_of(a).is_some_and(|b| bands[b].turns());
            let ids = || match key.0 > a.3.node && !turns {
                true => b.0.cmp(&a.0),
                false => a.0.cmp(&b.0),
            };
            let between = || group(a).cmp(&group(b)).then_with(bent).then_with(ids);
            x.total_cmp(&y).then_with(between)
        });
        let ways: Vec<Option<[f32; 2]>> = fan
            .iter()
            .map(|m| {
                let Some(Sides::Facing(across, _)) = sides(m).filter(|_| !m.5) else {
                    return None;
                };
                let way = m.3.point - m.2.point;
                Some([way.dot(across) - m.2.lead - m.3.lead, across.perp_dot(way)])
            })
            .collect();
        let shorts = geometry::shorts(&ways, worded);
        let turns = geometry::fan(&fan.iter().zip(&shorts).map(member).collect::<Vec<_>>(), worded);
        // Each band leaves midway between its first and its last.
        let places: Vec<Option<(usize, [f32; 2])>> = fan.iter().map(|m| in_band(&bands, m)).collect();
        let mut outer: Vec<Option<[f32; 2]>> = vec![None; bands.len()];
        for (place, &(turn, ..)) in places.iter().zip(&turns) {
            if let Some((b, _)) = *place {
                outer[b].get_or_insert([turn; 2])[1] = turn;
            }
        }
        let middle = |b: usize| outer[b].map_or(0.0, |[first, last]| 0.5 * (first + last));
        let lanes: Vec<geometry::Lane> = fan
            .iter()
            .zip(&turns)
            .zip(&places)
            .zip(&shorts)
            .map(|(((m, &(turn, [hold, _])), place), &short)| geometry::Lane {
                start: (
                    m.2.point,
                    Vec2::from_angle(turn).rotate(m.2.normal),
                    m.2.lead + hold,
                ),
                hold,
                end: (m.3.point, m.3.normal, m.3.lead),
                via: onward(m),
                sides: Sides::of(m.2.normal, m.3.normal).short([short, 0.0]),
                width: match words(&m.0) {
                    true => m.2.clear / geometry::CLEARANCE,
                    false => 0.5 * m.2.lead,
                },
                straight: m.5,
                band: place.map(|(b, aside)| geometry::Beside {
                    id: b,
                    aside: match key.0 > m.3.node && !bands[b].turns() {
                        true => -aside[0],
                        false => aside[0],
                    },
                    way: Vec2::from_angle(middle(b)).rotate(m.2.normal),
                    lead: bands[b].lead,
                }),
            })
            .collect();
        let untangled = geometry::untangle(&lanes, worded);
        // How the bands open for their caps; one beside another, before
        // that is moved aside.
        let here: Vec<Vec<usize>> = (0..bands.len())
            .map(|b| {
                let own = |&i: &usize| places[i].is_some_and(|(at, _)| at == b);
                (0..fan.len()).filter(own).collect()
            })
            .collect();
        let spread: Vec<Option<CapRow>> = (bands.iter().zip(&here).enumerate())
            .map(|(b, (band, own))| {
                let back = key.0 > band.far.0;
                let aside = |i: usize| places[i].map_or([0.0; 2], |(_, aside)| aside);
                let line = |&i: &usize| (&fan[i].2, aside(i).map(|a| if back { -a } else { a }));
                let lines: Vec<_> = own.iter().map(line).collect();
                CapRow::of(&lines, band.woven.is_some(), middle(b))
            })
            .collect();
        let mut opens: Vec<Option<geometry::Opening>> = vec![None; fan.len()];
        for (row, own) in spread.iter().zip(&here) {
            let (Some(row), Some(&first), Some(&last)) = (row, own.first(), own.last()) else {
                continue;
            };
            let next = [first.checked_sub(1), Some(last + 1).filter(|&i| i < fan.len())];
            let beside = [0, 1].map(|k| {
                let i = next[k]?;
                let other = places[i].and_then(|(b, _)| spread[b].as_ref());
                let edge = &fan[if k == 0 { first } else { last }].2;
                Some(match other {
                    Some(other) => row.room_to_row(other, k, room_beside(edge, &fan[i].2, other.turn)),
                    None => row.room_to_path(turns[i].0, k, room_beside(edge, &fan[i].2, turns[i].0)),
                })
            });
            // As far out as any of its lines can be held.
            let most = own.iter().map(|&i| {
                let ahead = 0.25 * fan[i].2.point.distance(fan[i].3.point) * row.turn.cos();
                room(&fan[i], shorts[i]).map_or(ahead, |room| ahead.min(room))
            });
            let opened = row.opened(beside, most.fold(f32::INFINITY, f32::min));
            for (&i, open) in own.iter().zip(opened) {
                opens[i] = Some(open);
            }
        }
        let tags: Vec<Arc<[Tag]>> = bands
            .iter()
            .map(|band| {
                let of = |(at, &(id, aside)): (usize, &(NodeId, [f32; 2]))| {
                    Some(Tag {
                        at,
                        aside,
                        ..self.line(id)?.tag?
                    })
                };
                band.lines.iter().enumerate().filter_map(of).collect()
            })
            .collect();
        for (((((m, &(turn, [hold, first])), &handles), place), &short), &open) in
            (fan.iter().zip(&turns).zip(&untangled).zip(&places).zip(&shorts)).zip(&opens)
        {
            if let Some(UnitBody::Line(line)) = self.units.get_mut(&m.0).map(|u| &mut u.body) {
                // Its room is settled once all sides are fanned.
                let room = line.fans[m.1].band.map_or(geometry::Room::ALL, |b| b.room);
                let value = Fanned {
                    turn,
                    hold,
                    first,
                    handles,
                    short,
                    worded,
                    band: place.map(|(b, aside)| Banded {
                        aside,
                        room,
                        turn: middle(b),
                        lead: bands[b].lead,
                        weave: bands[b].weave(m),
                        open,
                    }),
                };
                let tags = place.map(|(b, _)| tags[b].clone()).unwrap_or_default();
                if line.fans[m.1] != value || line.tags != tags {
                    (line.fans[m.1], line.tags) = (value, tags);
                    changed.push(m.0);
                    far.push(m.3.node);
                }
            }
        }
        for id in changed {
            self.queue(work, Dependent::new(id, Stage::Place));
        }
        far
    }

    /// What room the bands at `node` have ([`geometry::band_room`], #438)
    /// beside the other paths that leave it from any of its sides, as all of
    /// them were just fanned: with each path's other end leaving its band
    /// all of it, so that no node's answer hangs on another's. Queues each
    /// line whose room changed to be laid again, and returns the nodes at
    /// their other ends. O(the paths there); where one is in a band, as
    /// `band_room` says.
    fn settle(&mut self, node: NodeId, work: &mut PhaseWork) -> Vec<NodeId> {
        let mut lines: BTreeMap<NodeId, &LineState> = BTreeMap::new();
        for side in [Anchor::Top, Anchor::Right, Anchor::Bottom, Anchor::Left] {
            let ids = self.junctions.get(&(node, Some(side))).into_iter().flatten();
            lines.extend(ids.filter_map(|id| Some((*id, self.line(*id)?))));
        }
        let mut bands: BTreeMap<(u8, (NodeId, u8)), usize> = BTreeMap::new();
        let mut paths = Vec::new();
        let mut ways = Vec::new();
        for (&id, line) in &lines {
            let (Some(start), Some(end)) = (line.attach[0], line.attach[1]) else {
                continue;
            };
            let k = usize::from(start.node != node);
            let (here, there) = if k == 0 { (start, end) } else { (end, start) };
            let here = match line.fans[k].band {
                Some(_) => here,
                None => here.with_cap(),
            };
            let count = bands.len();
            let band = line.fans[k]
                .band
                .map(|_| *bands.entry((here.side as u8, far_side(&there))).or_insert(count));
            paths.push(geometry::Passing {
                width: match line.end_air() {
                    Some(_) => here.clear / geometry::CLEARANCE,
                    None => 0.5 * here.lead,
                },
                hold: line.fans[0].hold.max(line.fans[1].hold),
                band,
                arrives: k == 1,
            });
            ways.push((id, k, there.node, start, end, line));
        }
        if bands.is_empty() {
            return Vec::new();
        }
        let rooms = geometry::band_room(&paths, bands.len(), |i, room| {
            let (_, k, _, start, end, line) = &ways[i];
            let mut fans = line.fans;
            for (end, fan) in fans.iter_mut().enumerate() {
                if let Some(band) = &mut fan.band {
                    band.room = if end == *k { room } else { geometry::Room::ALL };
                    // It gives way as it would without a cap.
                    band.open = None;
                }
            }
            line_curves(start, end, fans, &line.via, line.straight)
        });
        let changed: Vec<(NodeId, usize, NodeId, geometry::Room)> = (paths.iter().zip(&ways))
            .filter_map(|(path, &(id, k, far, _, _, line))| {
                let room = rooms[path.band?];
                (line.fans[k].band?.room != room).then_some((id, k, far, room))
            })
            .collect();
        for &(id, k, _, room) in &changed {
            if let Some(UnitBody::Line(line)) = self.units.get_mut(&id).map(|u| &mut u.body) {
                if let Some(band) = &mut line.fans[k].band {
                    band.room = room;
                }
            }
            self.queue(work, Dependent::new(id, Stage::Place));
        }
        changed.into_iter().map(|c| c.2).collect()
    }

    /// The paths that leave `node`, from any of its sides (#394), each
    /// once: its curves as its lay draws them — from its ends' attaches,
    /// turned by their fans, through its control points (`line_place`),
    /// as its geometry stage and the last fan of its two junctions left
    /// them, which phase C has fanned before it leans voices — and
    /// how far its body's and its caps' ink reach either side of them:
    /// half of its own gap and the largest diagonal of a glyph of its body
    /// or of a cap. What the voices there keep clear of. A far line draws
    /// no such curve. O(the paths there, and their control points).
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
                        .map_or(0.0, |f| geometry::run_size(&f.shaped).length())
                });
                leaving.push(geometry::Leaving {
                    curves: line_curves(&start, &end, line.fans, &line.via, line.straight),
                    radius: 0.5 * (gap + (size * std::f32::consts::SQRT_2).max(caps[0]).max(caps[1])),
                });
            }
        }
        leaving
    }

    /// Phase C, a connector's or link's lay: its curves from end to
    /// end, each end leaving its side turned by its fan (#296), through
    /// its control points; its caps where its last glyphs would stand
    /// (ruling V1-B49.5, [`LineState::caps_at`]); its body along them, from
    /// cap to cap — an ornament `repeat` as whole glyphs gapped evenly,
    /// from frame to frame at an end without one, anything else as its fit
    /// mode walks it; its label at its position along it.
    ///
    /// Or, for one whose ends are farther apart than the map's
    /// `far_beyond`, or whose body needs more than [`MAX_LINE_GLYPHS`], a
    /// voice at each end ([`Projector::go_far`], #316). The body is laid once and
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
        let (curves, openings) = line_way(&start, &end, fans, &path.control_points, path.straight);
        let label_at = line
            .label
            .id
            .map(|label| resolve_label(tree, label, &mut Reads(&mut reads)));
        let label_free = label_at.as_ref().is_some_and(|label| label.t.is_none());
        let label_at = label_at.map(|label| {
            let free = || match label.t {
                None => label_stand(id, &start, &end, fans, &line.tags, &curves),
                given => given,
            };
            (free().unwrap_or(BUILT_IN.label.t), label.offset)
        });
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
        let mut label_at = label_at;
        let mut label_center_at = label_at.map(|(t, offset)| label_center(&curves, t, offset));
        let inks = [self.reach_inks(from), self.reach_inks(to)];
        let stops = [
            self.stop(from, start.normal, curves.first(), false),
            self.stop(to, end.normal, curves.last(), true),
        ];
        let holds = [
            first_hold(&start, &fans[0], &curves, false),
            first_hold(&end, &fans[1], &curves, true),
        ];
        let ends = [0, 1].map(|k| PathEnd {
            inks: &inks[k],
            stop: stops[k],
            hold: holds[k],
            joined: false,
        });
        let caps = if far {
            [None, None]
        } else {
            line.caps_at(&curves, ends)
        };
        let cap_inks = [line.cap_ink(0), line.cap_ink(1)];
        let mut placed: [Option<Placed>; 3] = [None, None, None];
        if let Some(input) = flows[0].flow.as_ref().filter(|_| !far).map(|f| f.shaped.clone()) {
            let mut trace = Trace {
                loss_only: true,
                ..Trace::default()
            };
            let pitched = laid_pitched(&input, &resolved);
            let (replaced, p, last_pass, long, seat) = if pitched {
                let inks = [0, 1].map(|k| caps[k].map_or_else(|| inks[k].clone(), |cap| Arc::new([cap.ink])));
                let stops = [0, 1].map(|k| caps[k].map_or(stops[k], |cap| Some(cap.place)));
                let holds = [0, 1].map(|k| if caps[k].is_some() { 0.0 } else { holds[k] });
                let joined = caps.map(|cap| cap.is_some());
                let params = (
                    &curves,
                    &openings,
                    resolved.spacing,
                    &inks,
                    (stops, holds, joined),
                );
                memo::laid(&input, &params, || {
                    let ends = [0, 1].map(|k| PathEnd {
                        inks: &inks[k],
                        stop: stops[k],
                        hold: holds[k],
                        joined: joined[k],
                    });
                    // Where it opens for a line that crosses it, its parts
                    // are laid each for itself.
                    let bare = PathEnd {
                        inks: &[],
                        stop: None,
                        hold: 0.0,
                        joined: false,
                    };
                    let mut placed = PlacedRun::default();
                    let mut capped = false;
                    let mut from = 0;
                    for (k, to) in (openings.iter().map(|o| o.start))
                        .chain([curves.len()])
                        .enumerate()
                    {
                        let ends = [
                            if k == 0 { ends[0] } else { bare },
                            if k == openings.len() { ends[1] } else { bare },
                        ];
                        let cap = MAX_LINE_GLYPHS - placed.glyphs.len();
                        let part = &curves[from..to];
                        let laid =
                            place_pitched_capped(&input, part, resolved.spacing, ends, cap, Some(&mut trace));
                        placed.glyphs.extend(laid.glyphs);
                        placed.truncated |= laid.truncated;
                        capped |= trace.capped;
                        from = openings.get(k).map_or(to, |o| o.end);
                    }
                    (None, placed, capped, None)
                })
            } else {
                // Where a line of words leaves the side too, what is laid
                // begins where its hold ends, a line of words with no more
                // than its own air at an end that is not held.
                let own = |k: usize, normal: Vec2| match line.end_air() {
                    Some(air) if resolved.fit == FitMode::Repeat => {
                        air.at(Vec2::from_angle(fans[k].turn).rotate(normal))
                    }
                    _ => 0.0,
                };
                let held = [(0, &start), (1, &end)].map(|(k, a)| match fans[k].worded {
                    true if caps[k].is_none() => holds[k] - own(k, a.normal),
                    _ => 0.0,
                });
                let way = (geometry::cut_back(&curves, held), openings.clone());
                // Between its caps; one that is not repeated brings no air
                // of its own, and keeps its spacing to them.
                let air = match resolved.fit {
                    FitMode::Repeat => 0.0,
                    _ => resolved.spacing.max(0.0),
                };
                let between = |more: f32| {
                    let cuts = caps.map(|cap| cap.map(|cap| cap.place + cap.reach + air + more));
                    between_caps(&way, cuts, input.line_height)
                };
                let (laid_along, openings) = &between(0.0);
                let own = label_center_at
                    .zip(label_size.as_ref())
                    .and_then(|(center, (_, size))| {
                        let letters = line.label.letters()?;
                        Some(Rect::new(center - *size * 0.5 + letters.origin, letters.size))
                    });
                // The labels its words stand clear of: its own, and those of
                // the lines beside it drawn wherever it is.
                let labels: Vec<Rect> = own
                    .into_iter()
                    .chain(
                        (line.tags.iter())
                            .filter(|tag| tag.line != id)
                            .filter_map(|tag| self.band_label(tag.line))
                            .filter(|label| drawn_wherever(label.zoom, path.zoom))
                            .map(|label| label.letters),
                    )
                    .filter(|_| line.opens())
                    .collect();
                // Its own is free to move along it where the map gives it no
                // place and it has the band to itself: no other label's seat
                // is counted from there. In an eye it moves to one end of it
                // at most, where it is as clear of the others.
                let in_eye = fans[0].band.is_some_and(|band| band.weave.is_some());
                let alone = line.tags.len() <= 1 || in_eye;
                let free = label_at.zip(label_center_at).filter(|_| label_free && alone);
                let free = free.map(|((t, _), center)| {
                    let on = label_center(&curves, t, 0.0);
                    (on, center - on)
                });
                let clear = Clearings {
                    openings,
                    labels: &labels,
                    free,
                    in_eye,
                };
                let params = (laid_along, clear, &resolved.fit, resolved.spacing, &text, caps);
                memo::laid(&input, &params, || {
                    let (fit, spacing, cap) = (&resolved.fit, resolved.spacing, MAX_LINE_GLYPHS);
                    let mut lay = |along: &[Curve], trace: &mut Trace| {
                        let trace = Some(trace);
                        place_on_open_parted(&input, along, clear, fit, spacing, &text, fonts, cap, trace)
                    };
                    let count = caps.iter().flatten().count();
                    if count > 0 && laid_along.is_empty() {
                        return (None, PlacedRun::default(), false, None);
                    }
                    // What it is spread by it is spread from its caps by:
                    // read from a lay with its steps.
                    let spreads = count > 0 && matches!(fit, FitMode::Spread);
                    trace.loss_only = !spreads;
                    let laid = lay(laid_along, &mut trace);
                    let spread = match trace.laid[..] {
                        [(first, long), (next, _), ..] if spreads => next - first - long - spacing.max(0.0),
                        _ => 0.0,
                    };
                    let (replaced, placed) = if spread > 0.0 {
                        let inside = (trace.laid.len() - 1) as f32;
                        let share = spread * inside / (inside + count as f32);
                        trace = Trace {
                            loss_only: true,
                            ..Trace::default()
                        };
                        lay(&between(share).0, &mut trace)
                    } else {
                        laid
                    };
                    (replaced, placed, trace.capped, trace.seat)
                })
            };
            if last_pass {
                self.deps
                    .add(Dependent::new(id, Stage::Place), &[ProjectionInput::LastPass]);
            }
            #[cfg(test)]
            LINE_LAYS.with(|lays| {
                let (count, glyphs) = lays.get();
                lays.set((count + 1, glyphs + p.glyphs.len()));
            });
            if let (Some(on), Some((t, offset))) = (seat, &mut label_at) {
                *t = geometry::label_at(&curves, on).0;
                label_center_at = Some(label_center(&curves, *t, *offset));
            }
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
                let p = match cap_inks[k - 1].zip(caps[k - 1]) {
                    Some((ink, cap)) => {
                        let row = Rect::new(Vec2::ZERO, row_size(&input));
                        place_at_point(&input, cap.ink.center() + row.center() - ink.center())
                    }
                    None => place_at_point(&input, point),
                };
                placed[k] = Some(settle(flows[k].placed.as_ref(), &input, None, p));
            }
        }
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
        if let Some(at) = label_at {
            (line.label.t, line.label.offset) = at;
        }
        line.label.center = label_center_at;
        line.laid[3] = match (label_center_at, label_size) {
            (Some(center), Some((shaped, size))) => {
                run_data(RunShape::Box(shaped), center - size * 0.5, opacity, path.zoom)
            }
            _ => None,
        };
        // For the voices (#427): at an opacity of 0 it draws nothing.
        let shown = line.laid.iter().flatten().filter(|_| opacity > 0.0);
        let (shown, points) = (shown.cloned().collect(), line_points(line));
        self.whole.set(id, shown, points, &mut work.unsettled);
    }

    /// Draw the line `id` as a far line (#316): at each end a voice
    /// (#421, [`voice`]) — a few beats of the line itself, its body's own
    /// characters in their own styles, those of its end from its end back,
    /// smaller and fainter on their way to the other node; past them the
    /// first words of that node, small, in the line's color; and its
    /// label, if it has one, beside each. Its caps and its control points
    /// are what a curve carries, and none is drawn. Its document element
    /// is as it was.
    ///
    /// Its two voices face each other, and draw no more than fits between
    /// them ([`Self::face`]): their trails shorten first.
    ///
    /// It is in no junction of the sides it leaves from, unless its body's
    /// glyphs alone are too many: the lines drawn along their paths there
    /// fan without it, and its voices take the room they leave ([`Self::lean`]).
    /// Queues its voices' placement, after those at its nodes are leaned
    /// apart. Cost: O(what naming its nodes reads), and once an
    /// update for each node [`voice::name`]'s; and [`Self::face`]'s; no shaping of a trail or of
    /// words that a far line of this pass, or of the last that drew one,
    /// has already.
    fn go_far(
        &mut self,
        tree: &Tree<DocElement>,
        id: NodeId,
        label: Option<(f32, f32)>,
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
        if let Some(at) = label {
            (line.label.t, line.label.offset) = at;
        }
        line.label.center = None;
        line.laid = Default::default();
        self.whole.set(id, Vec::new(), 0.0, &mut work.unsettled);
        let body = line.flows[0].flow.as_ref().map(|f| f.key.clone());
        let spans = body.as_ref().map_or(&[][..], |key| &key.spans);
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
            let beat = geometry::run_size(&f.shaped).x / drawn.max(1) as f32 + spacing;
            voice::beats(beat, points)
        });
        let mut far = line.far.take().unwrap_or_default();
        let mut reads = Vec::new();
        for (k, (end, own)) in far.end.iter_mut().zip(styles).enumerate() {
            end.words.id = Some(id);
            let node = [to, from][k];
            let named = work.names.entry(node).or_insert_with(|| voice::name(tree, node));
            reads.extend_from_slice(&named.reads);
            match named.words(own) {
                Some(words) => {
                    let key = RunKey { spans: vec![words] };
                    shaped_run(&mut end.words.flow, key, &mut self.shapes, fonts);
                    end.words.flow.iter().for_each(|flow| self.trails.hold(flow));
                }
                None => end.words.flow = None,
            }
            end.label.id = line.label.id;
            (end.label.t, end.label.offset) = (line.label.t, line.label.offset);
            end.label.flow = line.label.flow.clone();
        }
        let Some(line) = self.line(id) else {
            return;
        };
        for (k, node) in [from, to].into_iter().enumerate() {
            if let Some(rim) = self.rim(node) {
                far.own[k] = self.stand(line, k, &rim);
            }
            let stand = far.own[k];
            far.lean[k] = Lean { stand, turn: 0.0 };
            far.first[k] = far.lean[k];
        }
        self.face(id, &mut far, body.as_ref(), count, fonts);
        let Some(unit) = self.units.get_mut(&id) else {
            return;
        };
        let UnitBody::Line(line) = &mut unit.body else {
            return;
        };
        line.far = Some(far);
        if unit.slots.len() == LINE_SLOTS.len() {
            unit.add_far_slots();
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
        self.deps.add(Dependent::new(id, Stage::Place), &reads);
        self.note_last_pass(Dependent::new(id, Stage::Place));
        let at = self
            .units
            .get_mut(&id)
            .and_then(|u| u.body.far_mut())
            .map(|far| std::mem::replace(&mut far.at, [Some(from), Some(to)]));
        for node in at.into_iter().flatten().flatten() {
            if node != from && node != to {
                self.unjoin((node, None), id, work);
            }
        }
        self.join((from, None), id, work);
        self.join((to, None), id, work);
        self.queue(work, Dependent::new(id, Stage::Ends));
    }

    /// Draw the line `id` along its path again: its voices, where it has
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
        unit.drop_far_slots();
        for held in &mut self.places {
            work.replaced.extend(held.get(id).map(|(rect, _)| rect));
            held.remove(id);
        }
        for at in far.at.into_iter().flatten() {
            self.unjoin((at, None), id, work);
        }
    }

    /// The line `id`, while it is one.
    fn line(&self, id: NodeId) -> Option<&LineState> {
        match self.units.get(&id).map(|u| &u.body) {
            Some(UnitBody::Line(line)) => Some(line),
            _ => None,
        }
    }

    /// The first round of the voices at `node` (#453): each takes its place
    /// there, clear of what is at its node, of other nodes and of lines
    /// drawn whole, as if no voice were elsewhere ([`Self::lean`]), and is
    /// held there for those at other nodes to give way to, one drawn at an
    /// opacity of 0 left out. Cost: [`Self::lean`]'s.
    fn take_places(&mut self, node: NodeId, work: &mut PhaseWork) {
        let (leans, looked) = self.lean(node, None);
        match looked {
            Some(rect) => self.looks.set(node, rect, NodeShape::Rectangle),
            None => self.looks.remove(node),
        }
        // The one mark of a line whose nodes nearly touch is at its start.
        let mark =
            |far: &FarState, k: usize| far.voices[k].as_ref().filter(|_| far.shared).map(Voice::covers);
        let mut places: BTreeMap<(NodeId, usize), (Lean, Vec<voice::Cover>)> = self
            .far_ends(node)
            .map(|(id, k, _, far)| ((id, k), (far.own_lean(k), mark(far, k).unwrap_or_default())))
            .collect();
        for leant in leans {
            places.insert((leant.id, leant.k), (leant.lean, leant.covers));
        }
        let shown = |u: &ProjectedUnit| self.nodes.get(&u.node).is_some_and(|n| n.opacity > 0.0);
        for ((id, k), (lean, covers)) in places {
            let Some(unit) = self.units.get_mut(&id) else {
                continue;
            };
            let now = shown(unit).then(|| voice::around(&covers)).flatten();
            let Some(far) = unit.body.far_mut() else {
                continue;
            };
            far.first[k] = lean;
            let was = self.places[k].get(id).map(|(rect, _)| rect);
            if was == now && far.places[k] == covers {
                continue;
            }
            far.places[k] = covers;
            work.replaced.extend(was.into_iter().chain(now));
            match now {
                Some(rect) => self.places[k].set(id, rect, NodeShape::Rectangle),
                None => self.places[k].remove(id),
            }
        }
    }

    /// Add to `nodes` those whose voices looked at any of `rects` to see
    /// whether they give way, and where to ([`Self::gives`]). O(those, and
    /// the cells of `rects`).
    fn giving_near(&self, rects: &[Rect], nodes: &mut BTreeSet<NodeId>) {
        for &rect in rects {
            self.gives.any_within(rect, |node| {
                nodes.insert(node);
                false
            });
        }
    }

    /// Which of the voices at `node` give way (#453): those whose place
    /// comes nearer than it may to that of one at another node that stays
    /// ([`voice::stays`]). One with more than [`voice::MOST_ELSEWHERE`] near
    /// it has no room to go to, and stays. A change is looked at again by
    /// the nodes near it. Cost: O(the places near each, up to that many).
    fn settle_ways(&mut self, node: NodeId, work: &mut PhaseWork) {
        let largest = self.largest(node);
        let settled: Vec<(NodeId, usize, bool)> = (self.far_ends(node))
            .map(|(id, k, line, far)| {
                let covers = &far.places[k];
                let Some(around) = voice::around(covers).filter(|_| !far.shared) else {
                    return (id, k, false);
                };
                let air = voice_air(line);
                let own = (far.first[k].stand.point, around, (id, k));
                let mut near = BTreeMap::new();
                let looked = self.looked_round(node, line, around);
                let full = self.any_elsewhere(node, looked, |end, place, other| {
                    near.insert(end, (place, other));
                    near.len() > voice::MOST_ELSEWHERE
                });
                let gives = !full
                    && near.into_iter().any(|(end, (place, other))| {
                        let stays = voice::stays(own, (other.first[end.1].stand.point, place, end));
                        !stays && voice::meet(covers, &other.places[end.1], air, voice::BEAT_AIR * largest)
                    });
                (id, k, gives)
            })
            .collect();
        for (id, k, gives) in settled {
            let Some(far) = self.units.get_mut(&id).and_then(|u| u.body.far_mut()) else {
                continue;
            };
            if far.gives[k] != gives {
                far.gives[k] = gives;
                work.replaced.extend(self.places[k].get(id).map(|(rect, _)| rect));
            }
        }
    }

    /// Where a voice of the far line `line` at `node`, whose place is
    /// `around`, looks for those elsewhere. O(the far lines at `node`).
    fn looked_round(&self, node: NodeId, line: &LineState, around: Rect) -> Rect {
        around.grown(voice_air(line).max(voice::BEAT_AIR * self.largest(node)))
    }

    /// The second round of the voices at `node` (#453): those that give way
    /// ([`Self::settle_ways`]) go to another place ([`Self::lean`]), and the
    /// rest stay. Where more are near the places they try than
    /// [`voice::MOST_ELSEWHERE`], all stay. Cost: where one gives way,
    /// [`Self::lean`]'s.
    fn give_way(&mut self, node: NodeId, work: &mut PhaseWork) {
        let ends = || self.far_ends(node).filter(|(.., far)| !far.shared);
        // In a fixed order: a box round several hangs on it in its last bits.
        let looked: BTreeMap<(NodeId, usize), Rect> = ends()
            .filter_map(|(id, k, line, far)| {
                let around = voice::around(&far.places[k])?;
                Some(((id, k), self.looked_round(node, line, around)))
            })
            .collect();
        let looked = looked.into_values().reduce(|a, b| a.union(&b));
        let giving: BTreeSet<(NodeId, usize)> = (ends().filter(|(_, k, _, far)| far.gives[*k]))
            .map(|(id, k, ..)| (id, k))
            .collect();
        let mut ways: BTreeMap<(NodeId, usize), Lean> =
            ends().map(|(id, k, _, far)| ((id, k), far.first[k])).collect();
        let (leans, more) = if giving.is_empty() {
            Default::default()
        } else {
            self.lean(node, Some(&giving))
        };
        match looked.into_iter().chain(more).reduce(|a, b| a.union(&b)) {
            Some(rect) => self.gives.set(node, rect, NodeShape::Rectangle),
            None => self.gives.remove(node),
        }
        ways.extend(leans.into_iter().map(|leant| ((leant.id, leant.k), leant.lean)));
        for ((id, k), lean) in ways {
            if let Some(far) = self.units.get_mut(&id).and_then(|u| u.body.far_mut()) {
                if far.lean[k] != lean {
                    far.lean[k] = lean;
                    self.queue(work, Dependent::new(id, Stage::Ends));
                }
            }
        }
    }

    /// Whether `f` takes any place a voice at another node than `node` has
    /// ([`FarState::places`]) whose box meets `rect`: each with which end of
    /// which line it is, its box and what it covers, in no set order, and
    /// some more than once. The one mark of a line that nearly touches
    /// `node` is at `node` too, and is passed over. O(the cells of `rect`,
    /// and those places).
    fn any_elsewhere<'a>(
        &'a self,
        node: NodeId,
        rect: Rect,
        mut f: impl FnMut((NodeId, usize), Rect, &'a FarState) -> bool,
    ) -> bool {
        self.places.iter().enumerate().any(|(k, held)| {
            held.any_within(rect, |id| {
                let Some(line) = self.line(id) else {
                    return false;
                };
                let (Some(far), Some((around, _))) = (&line.far, held.get(id)) else {
                    return false;
                };
                let mut at = line
                    .attach
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i == k || far.shared);
                let here = at.any(|(_, a)| a.is_some_and(|a| a.node == node));
                !here && f((id, k), around, far)
            })
        })
    }

    /// The size of the largest glyphs of the far lines at `node`. O(those).
    fn largest(&self, node: NodeId) -> f32 {
        let points = self.far_ends(node).map(|(_, _, line, _)| line_points(line));
        points.fold(0.0, f32::max)
    }

    /// Each end of a far line at `node`: the line, which end, and its state.
    fn far_ends(&self, node: NodeId) -> impl Iterator<Item = (NodeId, usize, &LineState, &FarState)> {
        let ids = self.junctions.get(&(node, None)).into_iter().flatten();
        let lines = ids.filter_map(|id| {
            self.line(*id)
                .and_then(|line| Some((*id, line, &**line.far.as_ref()?)))
        });
        lines.flat_map(move |(id, line, far)| {
            let here = move |k: &usize| line.attach[*k].is_some_and(|a| a.node == node);
            [0, 1].into_iter().filter(here).map(move |k| (id, k, line, far))
        })
    }

    /// The placement of the two voices of the far line `id`
    /// (#421): each its trail, turned by its lean, its words where that
    /// ends, and its label beside its middle, or what of them fits
    /// ([`Self::face`]). As laid: its hide stage draws them, less
    /// what a node is in front of. In the line's own zoom window; what it
    /// reads its `Place` and `Geometry` read, so it records nothing.
    /// O(its trails' beats): one that leans nowhere is drawn as it was laid
    /// ([`FarState::voices`]), and one that leans is laid once more.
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
            let voice = if far.unleaned(k, far.lean[k]) {
                far.voices[k].clone()
            } else {
                self.voice(line, far, k, far.lean[k], &self.reach_inks(at.node))
            };
            let Some(voice) = voice else {
                continue;
            };
            if !voice.trail.glyphs.is_empty() {
                let trail = settle(end.trail.as_ref(), &voice.run, None, voice.trail);
                laid[4 + k] = run_data(path_shape(&trail), Vec2::ZERO, opacity, zoom);
                trails[k] = Some(trail);
                centers[k].0 = Some(voice.end.ink.center());
            }
            if let (Some(at), Some(flow)) = (voice.words, &end.words.flow) {
                let p = place_at_point(&flow.shaped, at.center());
                let p = settle(end.words.placed.as_ref(), &flow.shaped, None, p);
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
        if far.shared {
            centers[1].0 = centers[0].0;
        }
        let Some(far) = self.units.get_mut(&id).and_then(|u| u.body.far_mut()) else {
            return;
        };
        far.laid = laid;
        for k in 0..2 {
            far.end[k].words.placed = words[k].take();
            far.end[k].trail = trails[k].take();
            (far.end[k].center, far.end[k].label.center) = centers[k];
        }
    }
}

impl Projector {
    /// The nodes that the lines drawn at `node` lead to, each once.
    fn linked(&self, node: NodeId) -> BTreeSet<NodeId> {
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

    /// The voice the far line `line`, `far`, has at its end `k` (#421): its
    /// trail, leaving as `lean` says, laid from its node, whose rings' inks
    /// are `inks`, as the line's end is; and where its words and its label
    /// go. The one mark of a line whose nodes nearly touch is moved to the
    /// middle between them. `None` with none there, and for a line that is
    /// not placed.
    ///
    /// Its letters are read as its line's are where it lies, were the line
    /// drawn whole ([`EndAir::reads_back`]): along the way it takes at its
    /// whole length, so one cut short is read no other way, and one of
    /// words of both directions in the order that way gives them. Its marks
    /// run as its line does, from its start to its end. O(its beats, and
    /// `inks`).
    fn voice(&self, line: &LineState, far: &FarState, k: usize, lean: Lean, inks: &[Rect]) -> Option<Voice> {
        #[cfg(test)]
        VOICE_LAYS.set(VOICE_LAYS.get() + 1);
        let (end, other) = (&far.end[k], line.attach[1 - k]?);
        let (fit, spacing) = line
            .resolved
            .as_ref()
            .map_or((&FitMode::Repeat, 0.0), |(r, _)| (&r.fit, r.spacing));
        let ((gap, _), points) = (gap_and_size(line), line_points(line));
        let toward = if line.straight && !other.free {
            other.point
        } else {
            self.nodes.get(&other.node)?.rect.center()
        };
        let path = |length: f32| voice::trail_path(&lean.stand, lean.turn, toward, length, line.straight);
        let letters = line.end_air();
        let (reads_back, steep) = letters.zip(far.thread).map_or((k == 1, false), |(air, thread)| {
            let trail = path(voice::LENGTH * (points + spacing.max(0.0)));
            let start = trail.first().map_or(Vec2::ZERO, |c| c.point(0.0));
            let way = trail.last().map_or(start, |c| c.point(1.0)) - start;
            let thread = if k == 0 { thread } else { thread.turned() };
            (air.reads_back(&trail, thread), way.x.abs() <= way.y.abs())
        });
        let [level, down] = [0, 2].map(|way| &end.trails[way + usize::from(reads_back)]);
        let trail = if steep && down.inked.is_some() {
            down
        } else {
            level
        };
        let run = trail.inked.as_ref()?;
        let slack = voice::loose(points);
        // A body of blanks lays none, and its words are where they would be.
        let blank = voice::LENGTH * points;
        let length = match run.glyphs.is_empty() {
            true => blank,
            false => run.glyphs.iter().map(|g| g.advance + spacing + 0.5 * slack).sum(),
        };
        let path = path(length);
        // A line laid as whole marks goes back to where its first is a gap
        // from the rings' inks; one of letters keeps clear of where its
        // path starts.
        let kept = letters.filter(|_| *fit == FitMode::Repeat);
        let (inks, stop, first) = match (kept, path.first()) {
            (Some(air), Some(way)) => (&[][..], None, air.at(way.derivative(0.0))),
            (_, way) => {
                let (node, normal) = (line.attach[k]?.node, lean.stand.normal);
                (inks, self.stop(node, normal, way, false), gap)
            }
        };
        let lay = crate::flow::TrailLay {
            start: PathEnd {
                inks,
                stop,
                hold: 0.0,
                joined: false,
            },
            first,
            spacing,
            slack,
            blank,
            last: trail.last,
            read: trail.read,
        };
        let run = run.clone();
        let (mut trail, mut end_at) = crate::flow::place_trail(&run, &path, lay)?;
        if far.shared {
            let by = (far.own[0].point + far.own[1].point) * 0.5 - end_at.ink.center();
            for glyph in &mut trail.glyphs {
                glyph.pos += by;
            }
            end_at.ink.origin += by;
            end_at.mid.0 += by;
        }
        let words = end.words.flow.as_ref().map(|f| {
            let size = geometry::run_size(&f.shaped);
            voice::words_box(&end_at, size, f.shaped.line_height / 1.2)
        });
        let label = end.label.flow.as_ref().filter(|_| end.label.id.is_some());
        let label =
            label.map(|f| voice::label_box(&end_at, f.shaped.size, label_offset(end, k), gap, points));
        Some(Voice {
            run,
            trail,
            end: end_at,
            words,
            label,
        })
    }

    /// Decide what the two voices of the line `id`, `far`, draw, whose
    /// body's key is `body` and whose trails are of `count` beats whole
    /// (#421, #427): all of both, where that leaves [`voice::FACING_AIR`]
    /// between them. Else their trails shorten, as much the one as the
    /// other, to no less than [`voice::SHORTEST`] beats; else the end goes
    /// without the label the start has too; else both go without their
    /// words, which are the message, and the trails take what room that
    /// leaves. Where not one beat of each fits, they share one, in the
    /// middle between them.
    ///
    /// Each is measured as it lies, on the way between where the two start
    /// ([`FarState::own`]), before it is leaned to keep clear of what is
    /// round it, and is kept as it was measured ([`FarState::voices`]).
    /// What air is left past what they keep is halved between
    /// them ([`FarState::room`]), and neither leans to where it would
    /// reach further, so they never meet, whichever way each turns.
    ///
    /// Cost: each of its voices laid once where all of both fits; one lay,
    /// where its nodes leave less than the air alone (#436); for one that is
    /// shortened, both laid a few times more, one for each halving of
    /// `count`. A trail that no far line of this pass had yet is made
    /// ([`TrailCache`](crate::projection::trails::TrailCache)).
    fn face(
        &mut self,
        id: NodeId,
        far: &mut FarState,
        body: Option<&Arc<RunKey>>,
        count: usize,
        fonts: &mut FontSystemLease,
    ) {
        let Some(line) = self.line(id) else {
            return;
        };
        let (attach, air) = (line.attach, line.end_air());
        far.thread = match (air, attach) {
            (Some(air), [Some(start), Some(end)]) => {
                let whole = line_curves(&start, &end, Default::default(), &line.via, line.straight);
                Some(air.thread(&whole))
            }
            _ => None,
        };
        let inks = attach.map(|a| a.map_or_else(Arc::default, |a| self.reach_inks(a.node)));
        let shape = |me: &mut Self, far: &mut FarState, counts: [usize; 2], fonts: &mut FontSystemLease| {
            let (letters, nested) = air.map_or((false, false), |air| (true, air.nested));
            for (k, count) in counts.into_iter().enumerate() {
                let end = &mut far.end[k];
                if count == 0 {
                    end.label.flow = None;
                }
                for (at, trail) in end.trails.iter_mut().enumerate() {
                    let (back, steep) = (at % 2 == 1, at >= 2);
                    *trail = if count == 0 || !letters && (steep || back != (k == 1)) || steep && !nested {
                        TrailFlow::default()
                    } else {
                        let way = TrailWay { count, back, steep };
                        me.trails.trail(body, way, trail, &mut me.shapes, fonts)
                    };
                }
            }
        };
        (far.shared, far.voices) = (false, [None, None]);
        let mut best = ([0.0; 2], 0.0);
        let mut fits = false;
        if self.apart(id, far) >= 0.0 {
            // Whether both fit with as many beats as do, and no fewer than
            // `least`.
            let mut shorten = |me: &mut Self, far: &mut FarState, least: usize| {
                shape(me, far, [least; 2], fonts);
                let (reach, left, voices) = me.facing(id, far, &inks);
                if left < 0.0 {
                    return false;
                }
                (best, far.voices) = ((reach, left), voices);
                let (mut fits, mut over) = (least, count + 1);
                while over - fits > 1 {
                    let n = (fits + over) / 2;
                    shape(me, far, [n; 2], fonts);
                    let (reach, left, voices) = me.facing(id, far, &inks);
                    if left >= 0.0 {
                        (fits, best, far.voices) = (n, (reach, left), voices);
                    } else {
                        over = n;
                    }
                }
                shape(me, far, [fits; 2], fonts);
                true
            };
            let least = voice::SHORTEST.min(count);
            fits = shorten(self, far, count) || least < count && shorten(self, far, least);
            if !fits && far.end[0].label.flow.is_some() {
                far.end[1].label.flow = None;
                fits = shorten(self, far, least);
            }
            if !fits {
                for end in &mut far.end {
                    end.words.flow = None;
                }
                fits = shorten(self, far, 1);
            }
        }
        if !fits {
            for end in &mut far.end {
                end.words.flow = None;
            }
            shape(self, far, [1, 0], fonts);
            far.shared = true;
            let mark = self
                .line(id)
                .and_then(|line| self.voice(line, far, 0, far.lean[0], &inks[0]));
            far.voices = [mark, None];
        }
        let (reach, left) = best;
        far.room = reach.map(|r| r + 0.5 * left.max(0.0));
    }

    /// How much more than [`voice::FACING_AIR`] there is on the way between
    /// where the two voices of the line `id`, `far`, start: less than
    /// nothing for too little, and for two bound to no side that start past
    /// each other, as those of nodes that lie over each other do. O(1).
    fn apart(&self, id: NodeId, far: &FarState) -> f32 {
        let Some(line) = self.line(id) else {
            return 0.0;
        };
        let [Some(a), Some(b)] = line.attach else {
            return 0.0;
        };
        let way = far.own[1].point - far.own[0].point;
        let [from, to] = [a, b].map(|at| self.nodes.get(&at.node).map_or(at.point, |n| n.rect.center()));
        let past = a.free && b.free && way.dot(to - from) < 0.0;
        let distance = if past { -way.length() } else { way.length() };
        distance - voice::FACING_AIR * line_points(line)
    }

    /// The two voices of the line `id`, `far`, as they lie unleaned; how far
    /// each reaches from where it starts on the way to where the other does;
    /// and how much more than the air between them that leaves
    /// ([`Self::apart`]), less than nothing for too little. `inks` are its
    /// nodes' rings'. O(its voices' beats, and `inks`).
    fn facing(
        &self,
        id: NodeId,
        far: &FarState,
        inks: &[Arc<[Rect]>; 2],
    ) -> ([f32; 2], f32, [Option<Voice>; 2]) {
        let Some(line) = self.line(id) else {
            return ([0.0; 2], 0.0, [None, None]);
        };
        let voices = [0, 1].map(|k| self.voice(line, far, k, far.lean[k], &inks[k]));
        let reach = [0, 1].map(|k| voices[k].as_ref().map_or(0.0, |v| v.along(far, k)));
        let left = self.apart(id, far) - reach[0] - reach[1];
        (reach, left, voices)
    }

    /// How the trail of each far line at `node` leaves it, to keep clear of
    /// the node, the lines `leaving` it and the nodes they lead to, and the
    /// trails before it, its words and its label with it (#421, #427): the
    /// way nearest its own ([`voice::ways`]) that meets none of them, or of
    /// those that meet the fewest; never one that reaches past its half of
    /// the way to the line's other voice ([`Self::face`]). The trails that
    /// go the straightest out of the node choose first, so those that go
    /// aside make room aside. Each keeps from what is round it at least the
    /// air the line's own glyphs keep between them. `paths` are the paths
    /// leaving the node as they were fanned. With them, the box round every
    /// place it looked for what is not of the node, `None` for no place.
    ///
    /// Its texts also keep clear of what they would be read against
    /// (#427): the regions of other nodes, their text and their rings
    /// ([`Projector::region`]), at any zoom those are drawn at. And,
    /// as the weakest wish, of the lines drawn whole, wherever their ends
    /// are ([`Projector::whole`]): of the ways that meet the least of all
    /// else, the first with the fewest texts a line runs through or, less
    /// of a flaw, runs close by ([`voice::LINE_AIR`], #450), or a beat
    /// of its trail lies on a glyph of, for a trail crosses a line between
    /// its glyphs. Those lines are laid by nothing leaned here.
    ///
    /// In the first round, `giving` is `None`, and every voice at the node
    /// looks, for none elsewhere. In the second it is those that give way to
    /// one elsewhere (#453): the others keep the places they took
    /// ([`FarState::places`]), and each of these looks again, for what lies
    /// as said above and for the places of the voices at other nodes that
    /// stay, its beats and its texts alike. None is sent behind another
    /// node, where its name would stand without its trail. As the weakest
    /// wish, its trail crosses no line drawn whole, and it keeps clear of
    /// the places given up too, which those that gave them up may come back
    /// by. Where there are too many of those near
    /// ([`voice::MOST_ELSEWHERE`]), none is leaned.
    ///
    /// The ways past the first the node's voices try are bounded together
    /// ([`voice::MOST_TRIES`]), and the first way of each is as it was laid
    /// already ([`FarState::voices`]); the voices after the last of them go
    /// their own way, and look at nothing round them. What they spend to
    /// come clear of lines is bounded beside that ([`voice::MOST_ASKS`]);
    /// past it they lie over what lines there are. Cost: O(the lines at the
    /// node, near ones sampled where they pass it; for each trail laid, its
    /// beats; and for each tried, what is held where it lies, which no
    /// number of near lines makes more than that place has room for, and
    /// the nodes tried where its own texts lie, none after the first, and
    /// the places of voices elsewhere. Voices with no room pile up there,
    /// so a way that looks at many boxes counts as several,
    /// [`voice::Looks::dear`]).
    fn lean(&self, node: NodeId, giving: Option<&BTreeSet<(NodeId, usize)>>) -> (Vec<Leant>, Option<Rect>) {
        let (Some(own), Some(rim)) = (self.reach(node), self.rim(node)) else {
            return (Vec::new(), None);
        };
        let shape = self.nodes.get(&node).map(|n| geometry::node_shape(n.shape));
        let mut ends: Vec<(f32, NodeId, usize, &LineState, &FarState)> = (self.far_ends(node))
            .filter(|(_, k, _, far)| !far.shared && far.end[*k].trails())
            .map(|(id, k, line, far)| {
                let stand = far.own[k];
                let aside = geometry::turn_to(stand.normal, far.own[1 - k].point - stand.point);
                (aside, id, k, line, far)
            })
            .collect();
        ends.sort_by(|a, b| {
            let aside = a.0.abs().total_cmp(&b.0.abs()).then(a.0.total_cmp(&b.0));
            aside.then((a.1, a.2).cmp(&(b.1, b.2)))
        });
        let inks = self.reach_inks(node);
        // What the voice covers, and how much of it is over its own node;
        // and none where it would reach past its half of the way to the
        // other.
        let covers = |line: &LineState, far: &FarState, k: usize, lean: Lean| {
            let covers = if far.unleaned(k, lean) {
                far.voices[k].as_ref()?.covers()
            } else {
                let voice = self.voice(line, far, k, lean, &inks)?;
                if voice.along(far, k) > far.room[k] {
                    return Some(None);
                }
                voice.covers()
            };
            // Its first two are over what its rings run round where that
            // is wider than their ink.
            let over = |c: &&voice::Cover| {
                let (low, high) = (c.rect.origin - own.origin, c.rect.max() - own.origin);
                overlap(&c.rect, &own) && shape.is_none_or(|s| s.intersects_local_aabb(low, high, own.size))
            };
            let over = covers.iter().skip(2).filter(over).count();
            Some(Some((covers, over)))
        };
        let largest = self.largest(node);
        let mut taken = voice::Taken::new(largest);
        let around = own.grown(40.0 * largest);
        for other in self.linked(node) {
            // Its rings' inks and what they are round, not the box round
            // them: the corners an ellipse leaves are free.
            if let Some(reach) = self.reach(other).filter(|r| overlap(r, &around)) {
                for &ink in &*self.reach_inks(other) {
                    taken.add(ink, 0.0, true);
                }
                taken.add(reach.grown(-0.15 * reach.size.min_element()), 0.0, true);
            }
        }
        for ink in geometry::boxes_along(&self.leaving(node), own, 40.0 * largest) {
            taken.add(ink, 0.0, true);
        }
        // The one mark of a line whose nodes nearly touch goes nowhere else.
        for (_, _, line, far) in self.far_ends(node).filter(|(.., far)| far.shared) {
            if let Some(voice) = &far.voices[0] {
                taken.add_voice(&voice.covers(), voice::BEAT_AIR * line_points(line));
            }
        }
        if let Some(giving) = giving {
            let gives =
                |(_, id, k, ..): &(f32, NodeId, usize, &LineState, &FarState)| giving.contains(&(*id, *k));
            for (_, _, k, line, far) in ends.iter().filter(|end| !gives(end)) {
                taken.add_voice(&far.places[*k], voice::BEAT_AIR * line_points(line));
            }
            ends.retain(gives);
        }
        // The places of the voices elsewhere that stay, and of those that
        // give way themselves.
        let mut elsewhere = giving.map(|_| [false, true].map(|_| voice::Elsewhere::new(largest)));
        let looked: std::cell::Cell<Option<Rect>> = std::cell::Cell::new(None);
        let look = |at: &Rect| looked.set(Some(looked.get().map_or(*at, |l| l.union(at))));
        let mut leans = Vec::new();
        let mut tries = voice::MOST_TRIES;
        #[cfg(test)]
        let mut all_looks = 0;
        let mut asks = voice::MOST_ASKS;
        for (aside, id, k, line, far) in ends {
            let points = line_points(line);
            let air = voice_air(line);
            let gap = gap_and_size(line).0.max(0.0);
            // How much of what is not the node's its texts would be read
            // against. A change there leans the node's voices again.
            let against = |covers: &[voice::Cover]| {
                let texts = covers.iter().filter(|c| c.text).map(|c| c.rect.grown(air));
                let met = texts.filter(|text| {
                    look(text);
                    self.regions.any_within(*text, |n| n != node)
                });
                voice::TEXT_MET * met.count()
            };
            // How it stands to the lines drawn whole, and what asking
            // costs: for each text, two [`voice::TEXT_MET`] where a line
            // runs through it, one where one only comes nearer than
            // [`voice::LINE_AIR`]; and one for each beat over a glyph of a
            // line, where others pass between them (#450). A text lies in
            // what was looked at above.
            let struck = |covers: &[voice::Cover]| {
                covers.iter().fold((0, 0), |(struck, held), text| {
                    if !text.text {
                        if giving.is_some() {
                            let near = text.rect.grown(0.5 * gap);
                            look(&near);
                            let (crossed, more) = self.whole.through(near);
                            return (struck + usize::from(crossed), held + more);
                        }
                        look(&text.rect);
                        let (over, more) = self.whole.over(text.rect);
                        return (struck + usize::from(over), held + more);
                    }
                    let (near, looked) = self.whole.through(text.rect.grown(voice::LINE_AIR * points));
                    if !near {
                        return (struck, held + looked);
                    }
                    let (through, more) = self.whole.through(text.rect);
                    (
                        struck + voice::TEXT_MET * (1 + usize::from(through)),
                        held + looked + more,
                    )
                })
            };
            // With no try left it goes its own way, whatever is there.
            let spent = tries == 0;
            // The best so far: what it meets, its texts struck through —
            // `usize::MAX`, not asked — and where it is.
            let mut best: Option<((usize, usize), Lean, Vec<voice::Cover>)> = None;
            // One bound to a side goes as far along it as leaves it half a
            // glyph from its end; one bound to none, a quarter of the way
            // round its node.
            let free = line.attach[k].is_some_and(|a| a.free);
            let stand = far.own[k];
            let tangent = geometry::left_normal(stand.normal);
            let (half, facing, outward) = if free {
                (0.25 * rim.length(), rim.nearest(stand.point), 0.0)
            } else {
                let half = 0.5 * tangent.abs().dot(own.size) - 0.5 * points;
                (half.max(0.0), 0.0, -aside)
            };
            for (along, turn) in voice::ways(points, half, outward) {
                if let Some(((met, _), ..)) = best {
                    // Clear of all but a line, it has the ways its asks buy.
                    let left = if met == 0 { &mut asks } else { &mut tries };
                    if *left == 0 {
                        break;
                    }
                    *left -= 1;
                }
                let stand = match (along == 0.0, free) {
                    (true, _) => stand,
                    (false, true) => rim.stand(facing + along),
                    (false, false) => geometry::Stand {
                        point: stand.point + tangent * along,
                        ..stand
                    },
                };
                let lean = Lean { stand, turn };
                let Some(covers) = covers(line, far, k, lean) else {
                    break;
                };
                let Some((covers, over)) = covers else {
                    continue;
                };
                let (most, through) = best.as_ref().map_or((usize::MAX, usize::MAX), |b| b.0);
                // One that meets as much is better where fewer of its texts
                // are struck through.
                let stop = most.saturating_add(usize::from(through > 0 && asks > 0));
                let (mut hits, mut vacated, mut lines) = (0, 0, 0);
                if !spent {
                    let (near, mut looks) = taken.hits(&covers, air, stop);
                    hits = over + near;
                    if hits < stop {
                        hits += against(&covers);
                    }
                    let near = voice::around(&covers).map(|r| r.grown(air.max(voice::BEAT_AIR * largest)));
                    if let (Some(elsewhere), Some(near), true) = (&mut elsewhere, near, hits < stop) {
                        look(&near);
                        let full = self.any_elsewhere(node, near, |end, _, far| {
                            !elsewhere[usize::from(far.gives[end.1])].hold(end, &far.places[end.1])
                        });
                        if full {
                            return (Vec::new(), looked.get());
                        }
                        let [(met, more), (gone, other)] = [0, 1].map(|i| elsewhere[i].hits(&covers, air));
                        vacated = gone;
                        // Its own way may pass behind a node, but none is
                        // sent there: its name would stand alone.
                        let hidden = |c: &&voice::Cover| {
                            !c.text && self.regions.any_within(c.rect.grown(gap), |n| n != node)
                        };
                        hits += met + covers.iter().filter(hidden).count();
                        looks = looks.and(more).and(other);
                    }
                    // One that looks at much is paid for as several.
                    let dear = looks.dear();
                    #[cfg(test)]
                    {
                        all_looks += looks.all();
                        voice::MOST_A_WAY.with(|most| most.set(most.get().max(looks.all())));
                        voice::DEAR.with(|paid| paid.set(paid.get() + dear));
                    }
                    (tries, asks) = (tries.saturating_sub(dear), asks.saturating_sub(dear));
                    lines = usize::MAX;
                    if hits < stop && asks > 0 {
                        let held;
                        (lines, held) = struck(&covers);
                        lines += vacated;
                        asks = asks.saturating_sub(held / voice::BOXES_AN_ASK);
                    }
                }
                if best.as_ref().is_none_or(|b| (hits, lines) < b.0) {
                    best = Some(((hits, lines), lean, covers));
                }
                if hits == 0 && (lines == 0 || asks == 0) {
                    break;
                }
            }
            let Some((_, lean, covers)) = best else {
                continue;
            };
            if !spent {
                // The next keep a little further off than its inks.
                taken.add_voice(&covers, voice::BEAT_AIR * points);
            }
            leans.push(Leant { id, k, lean, covers });
        }
        #[cfg(test)]
        voice::MOST_LOOKED.with(|most| most.set(most.get().max(all_looks)));
        (leans, looked.get())
    }
}

/// Where the voice at the end `k` of the far line `id` goes, and what it
/// covers there.
struct Leant {
    id: NodeId,
    k: usize,
    lean: Lean,
    covers: Vec<voice::Cover>,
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

impl Voice {
    /// How far it, the voice at `far`'s end `k`, reaches from where it
    /// starts of its own on the way to where the other does. O(its beats).
    fn along(&self, far: &FarState, k: usize) -> f32 {
        let from = far.own[k];
        let axis = (far.own[1 - k].point - from.point).normalize_or(from.normal);
        let boxes = self.covers().into_iter().map(|c| c.rect);
        voice::furthest(boxes, from.point, axis)
    }

    /// What it covers: its trail's inks, then its texts. O(its beats).
    fn covers(&self) -> Vec<voice::Cover> {
        let beats = ink_boxes(&self.run, &self.trail);
        let texts = [self.words, self.label].into_iter().flatten();
        beats
            .into_iter()
            .map(|rect| voice::Cover { rect, text: false })
            .chain(texts.map(|rect| voice::Cover { rect, text: true }))
            .collect()
    }
}

/// The air a voice of `line` keeps from a text and from another node, and
/// its own texts from all else. O(1).
fn voice_air(line: &LineState) -> f32 {
    gap_and_size(line).0.max(0.5 * line_points(line))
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

/// The curves a connector or a link runs along, from `start` to
/// `end` (#296): a straight one's one segment, or each end leaving its
/// side turned by its fan in `fans`, held out by its lead and its fan's
/// hold, through the control points `via`, keeping the smaller of its
/// ends' shares of its handles. What `line_place` lays it along, and what
/// the voices at its nodes keep clear of (#421). O(its control
/// points).
fn line_curves(start: &Attach, end: &Attach, fans: [Fanned; 2], via: &[Vec2], straight: bool) -> Vec<Curve> {
    line_way(start, end, fans, via, straight).0
}

/// [`line_curves`], and which of them lie where the line opens for one that
/// runs on over it, in a band whose lines cross (#443).
fn line_way(
    start: &Attach,
    end: &Attach,
    fans: [Fanned; 2],
    via: &[Vec2],
    straight: bool,
) -> (Vec<Curve>, Vec<Range<usize>>) {
    if straight {
        return (vec![Curve::Line(start.point, end.point)], Vec::new());
    }
    let ways = [turned(start, fans[0].turn), turned(end, fans[1].turn)];
    if let Some((a, middle, room)) = band_middle(start, end, fans) {
        let mut ends = [(ways[0], fans[0].hold), (ways[1], fans[1].hold)];
        let opens = fans.map(|fan| fan.band.and_then(|band| band.open));
        if let Some(weave) = a.weave {
            let eyes = geometry::Weave::eyes(weave.of, weave.crossings);
            let course = geometry::Course::Woven { eyes };
            // Every line of the band is woven from the one node to the other.
            if start.node < end.node {
                let way = weave.curves(&middle, ends, room.air);
                return geometry::opened(way, &middle, opens, course);
            }
            ends.reverse();
            let (curves, openings) = weave.curves(&geometry::run_back(&middle, &[]).0, ends, room.air);
            let way = geometry::run_back(&curves, &openings);
            return geometry::opened(way, &middle, opens, course);
        }
        let [least, most] = a.aside;
        let aside = least + (most - least) * room.air;
        let aside = if start.node > end.node { -aside } else { aside };
        let way = (geometry::path_beside(&middle, aside, ends), Vec::new());
        return geometry::opened(way, &middle, opens, geometry::Course::Beside { air: room.air });
    }
    let (start, end) = (&start.with_cap(), &end.with_cap());
    let curves = geometry::path_through(
        (start.point, ways[0], start.lead + fans[0].hold),
        (end.point, ways[1], end.lead + fans[1].hold),
        via,
        fans[0].handles.min(fans[1].handles),
        Sides::of(start.normal, end.normal).short([fans[0].short, fans[1].short]),
    );
    (curves, Vec::new())
}

/// The way out of a node where a path attaches, `turn` from the normal.
fn turned(attach: &Attach, turn: f32) -> Vec2 {
    Vec2::from_angle(turn).rotate(attach.normal)
}

/// The middle of the band a line is in, from the line's start to its end,
/// what the line's start says of it, and the room it has; `None` for a line
/// in none.
fn band_middle(
    start: &Attach,
    end: &Attach,
    fans: [Fanned; 2],
) -> Option<(Banded, Vec<Curve>, geometry::Room)> {
    let (a, b) = (fans[0].band?, fans[1].band?);
    let room = a.room.least(b.room);
    let bend = a.weave.map_or(1.0, |_| geometry::WOVEN_BEND);
    let middle = geometry::path_through(
        (start.point, turned(start, a.turn), a.lead),
        (end.point, turned(end, b.turn), b.lead),
        &[],
        room.handles * bend,
        Sides::of(start.normal, end.normal),
    );
    Some((a, middle, room))
}

/// How far along its `curves` the label of the line `id` stands, where the
/// map does not say: clear of the labels of the band the line is in, whose
/// `tags` these are (#443); `None` for one that has its line's middle to
/// itself. O(the band's labels), and where its lines cross, as
/// [`geometry::Weave::label_seats`] says.
fn label_stand(
    id: NodeId,
    start: &Attach,
    end: &Attach,
    fans: [Fanned; 2],
    tags: &[Tag],
    curves: &[Curve],
) -> Option<f32> {
    let (band, middle, room) = band_middle(start, end, fans)?;
    let forth = start.node < end.node;
    let free: Vec<(&Tag, f32)> = tags.iter().filter_map(|tag| Some((tag, tag.free?))).collect();
    let own = free.iter().position(|(tag, _)| tag.line == id)?;
    if let Some(weave) = band.weave {
        let middle = if forth {
            middle
        } else {
            geometry::run_back(&middle, &[]).0
        };
        let labels: Vec<_> = free
            .iter()
            .map(|(tag, beside)| (tag.at, *beside, tag.size))
            .collect();
        let seat = weave.label_seats(&middle, room.air, &labels)[own];
        return Some(geometry::label_at(curves, seat).0);
    }
    let labels: Vec<_> = (free.iter())
        .map(|(tag, beside)| {
            (
                tag.aside[0] + (tag.aside[1] - tag.aside[0]) * room.air + beside,
                tag.size,
            )
        })
        .collect();
    let apart = geometry::labels_apart(&middle, &labels);
    let along = (own as f32 - 0.5 * (free.len() - 1) as f32) * apart;
    let length = geometry::path_length(curves);
    (along != 0.0 && length > 0.0).then(|| 0.5 + if forth { along } else { -along } / length)
}

/// One path's end at a junction, as [`Projector::refan`] reads it: the
/// path, which of its ends it is, how that and its other end leave their
/// nodes, its control points, whether it is straight, and how often it is to
/// cross the lines beside it.
type FanEnd = (NodeId, usize, Attach, Attach, Vec<Vec2>, bool, u8);

/// The lines of one side of a node that go to one side of one other (#438).
struct BandAt {
    /// The other node, and its side ([`far_side`]).
    far: (NodeId, u8),
    /// Each line in it, by id, and how far beside the band's middle it runs
    /// ([`Banded::aside`]): with the least air between them, and with all.
    lines: Vec<(NodeId, [f32; 2])>,
    /// How far the middle runs straight from either end: the furthest any
    /// of its lines alone would.
    lead: f32,
    /// The weave of its first line, where its lines cross (#443).
    woven: Option<geometry::Weave>,
}

impl BandAt {
    /// Whether its lines reach the one node in the other order than they
    /// leave the other in.
    fn turns(&self) -> bool {
        self.woven.is_some_and(|w| w.crossings % 2 == 1)
    }

    /// How the path `m`, one of the band's, is woven. O(log lines).
    fn weave(&self, m: &FanEnd) -> Option<geometry::Weave> {
        let line = self.lines.binary_search_by(|l| l.0.cmp(&m.0)).ok()?;
        self.woven.map(|weave| geometry::Weave { line, ..weave })
    }

    /// Where `line` runs, if it is one of the band's: a line between the
    /// same two sides with control points of its own is not. O(log lines).
    fn aside(&self, line: NodeId) -> Option<[f32; 2]> {
        let at = self.lines.binary_search_by(|l| l.0.cmp(&line)).ok()?;
        Some(self.lines[at].1)
    }
}

/// Which of `bands` the path `m` is in, and where it runs in it; `None` for
/// one in none. O(log bands + log lines).
fn in_band(bands: &[BandAt], m: &FanEnd) -> Option<(usize, [f32; 2])> {
    let b = bands.binary_search_by_key(&far_side(&m.3), |b| b.far).ok()?;
    Some((b, bands[b].aside(m.0)?))
}

/// How far apart the centers of the first glyphs of two lines stand that
/// leave a side beside each other, `turn` from its normal, so that they keep
/// their gap: of a cap, where the line has one.
fn room_beside(a: &Attach, b: &Attach, turn: f32) -> f32 {
    let [(gap, a), (beside, b)] = [a.beside(turn), b.beside(turn)];
    gap.max(beside) + 0.5 * (a + b)
}

/// How far along its `way`, or back along it for its `last` end, the first
/// glyph of a line is held at the end `end` of it: as its fan says, or to its
/// row where its band opens for a cap ([`geometry::Opening::row`]). O(1), or
/// O(the curves up to the row).
fn first_hold(end: &Attach, fan: &Fanned, way: &[Curve], last: bool) -> f32 {
    let Some(open) = fan.band.and_then(|band| band.open) else {
        return fan.first;
    };
    geometry::length_to(way, last, |point| (point - end.point).dot(end.normal) >= open.row)
}

/// How the lines of a band stand at a node where one of them has a cap and
/// the band opens for it (ruling V1-B49.5), before the other paths there are
/// seen: in one row before the side, each two neighbors as far apart as their
/// first glyphs need across the way the band leaves in and no further.
struct CapRow {
    /// The turn the band leaves in, from the side's normal.
    turn: f32,
    woven: bool,
    /// Each line, in the order they leave in.
    lines: Vec<RowPlace>,
    /// How far from the caps' centers to their far edge.
    past: f32,
    /// Half the length of the side.
    side: f32,
}

/// A line's place in a [`CapRow`].
struct RowPlace {
    /// How far beside the band's middle it runs, with the least air and with
    /// all of it; 0 for a woven one, whose place here is about the middle.
    course: [f32; 2],
    /// How far beside the middle it stands in a row as close as it can be.
    close: f32,
    /// The same where the band has all the room that its lines run apart in,
    /// as `course` has it: where it has more than they need here, they leave
    /// straight on.
    wide: [f32; 2],
    /// How far its first glyph's center is before the side, where it keeps its
    /// gap from a frame, and how much room that takes along the side.
    depth: f32,
    across: f32,
    capped: bool,
}

/// What another path at the node leaves a [`CapRow`] on one side of it: how
/// much further that way it may move for each unit that it stands further
/// before the side, and how much it lacks at the side itself.
#[derive(Clone, Copy)]
struct RowRoom {
    each: f32,
    lacks: f32,
}

impl CapRow {
    /// That of `lines`, each with how far beside the band's middle it runs,
    /// seen from this node, with the least air and with all of it, the band
    /// leaving `turn` from the normal: the lines share what the caps move
    /// them, unless they are `woven`. `None` for a band without a cap here.
    /// O(lines).
    fn of(lines: &[(&Attach, [f32; 2])], woven: bool, turn: f32) -> Option<Self> {
        let caps = lines.iter().filter(|(line, _)| line.cap.is_some());
        let past = caps.map(|(line, _)| 0.5 * line.beside(std::f32::consts::FRAC_PI_2).1);
        let past = past.reduce(f32::max)?;
        let mut places: Vec<RowPlace> = Vec::with_capacity(lines.len());
        for (k, &(line, course)) in lines.iter().enumerate() {
            let course = if woven { [0.0; 2] } else { course };
            let need = k.checked_sub(1).map(|k| room_beside(lines[k].0, line, turn));
            let from = places.last().zip(need);
            let (gap, deep) = line.beside(std::f32::consts::FRAC_PI_2);
            let place = RowPlace {
                course,
                close: from.map_or(0.0, |(last, need)| last.close + need),
                wide: [0, 1].map(|air| {
                    let wide = |(last, need): (&RowPlace, f32)| {
                        last.wide[air] + need.max(course[air] - last.course[air])
                    };
                    from.map_or(0.0, wide)
                }),
                depth: gap + 0.5 * deep,
                across: line.beside(0.0).1,
                capped: line.cap.is_some(),
            };
            places.push(place);
        }
        // Each about the middle that moves no line further than it has to.
        let over = |at: &dyn Fn(&RowPlace) -> f32| {
            let ends = (places.iter().map(at))
                .fold([f32::INFINITY, f32::NEG_INFINITY], |[least, most], by| {
                    [least.min(by), most.max(by)]
                });
            0.5 * (ends[0] + ends[1])
        };
        let close = over(&|line| line.close - line.course[0]);
        let wide = [0, 1].map(|air| over(&|line| line.wide[air] - line.course[air]));
        for place in &mut places {
            place.close -= close;
            place.wide = [0, 1].map(|air| place.wide[air] - wide[air]);
        }
        Some(Self {
            turn,
            woven,
            lines: places,
            past,
            side: lines[0].0.side_half,
        })
    }

    /// How far along the side its first line stands, `k` 0, or its last, `k`
    /// 1, from where the band's middle is there; positive toward that end: as
    /// close together as they can be, and with all the room they run in.
    fn edge(&self, k: usize) -> [f32; 2] {
        let place = if k == 0 {
            self.lines.first()
        } else {
            self.lines.last()
        };
        let edge = place.map_or([0.0; 2], |place| [place.close, place.wide[1]]);
        edge.map(|aside| aside * toward(k) / geometry::slant(self.turn.cos()))
    }

    /// What a path that leaves `turn` from the normal leaves it on side `k`,
    /// the centers of their glyphs `room` apart across that path. O(1).
    fn room_to_path(&self, turn: f32, k: usize, room: f32) -> RowRoom {
        RowRoom {
            each: toward(k) * (sideways(turn) - sideways(self.turn)),
            lacks: self.edge(k)[0] + room / geometry::slant(turn.cos()),
        }
    }

    /// The same of another row, which gives way by as much. O(1).
    fn room_to_row(&self, other: &Self, k: usize, room: f32) -> RowRoom {
        let RowRoom { each, lacks } = self.room_to_path(other.turn, k, room);
        RowRoom {
            each: 0.5 * each,
            lacks: 0.5 * (lacks + other.edge(1 - k)[0]),
        }
    }

    /// Each line's opening, in their order, where the other paths leave the
    /// row the room `beside` it: moved along the side away from them as far
    /// as they ask, within the side's length, and where that is not enough,
    /// the whole row held out as far as it is, at most to `most` before the
    /// side. Its lines stand as far apart as they run in the band where that
    /// leaves room, and close in where it does not. O(lines).
    fn opened(&self, beside: [Option<RowRoom>; 2], most: f32) -> Vec<geometry::Opening> {
        let depth = self.lines.iter().filter(|line| line.capped);
        let depth = depth.map(|line| line.depth).fold(0.0, f32::max);
        // How far it may move each way with all of it before the side.
        let free = [0, 1].map(|k| {
            let line = if k == 0 {
                self.lines.first()
            } else {
                self.lines.last()
            };
            let half = 0.5 * line.map_or(0.0, |line| line.across);
            (self.side - half - self.edge(k)[0] - toward(k) * depth * sideways(self.turn)).max(0.0)
        });
        // How far out the room that grows by `each` is the `lacks` wide.
        let out = |each: f32, lacks: f32| match lacks > 0.0 {
            true => lacks / each.max(1e-3),
            false => 0.0,
        };
        // A woven row that is all moved aside pinches its first crossing: it
        // moves by half of what it lacks, and is held out for the rest.
        let gives = |k: usize, lacks: f32| match self.woven {
            true => free[1 - k].min(0.5 * lacks.max(0.0)),
            false => free[1 - k],
        };
        let asked =
            [0, 1].map(|k| beside[k].map_or(0.0, |room| out(room.each, room.lacks - gives(k, room.lacks))));
        let both = match beside {
            [Some(a), Some(b)] => out(a.each + b.each, a.lacks + b.lacks),
            _ => 0.0,
        };
        let held = depth.max(asked[0].max(asked[1]).max(both).min(most));
        // How far it may move each way, as close as it can be.
        let room =
            [0, 1].map(|k| beside[k].map_or(free[k], |room| (held * room.each - room.lacks).min(free[k])));
        let wider = [0, 1].map(|k| self.edge(k)[1] - self.edge(k)[0]);
        let share = ((room[0] + room[1]) / (wider[0] + wider[1]).max(1e-3)).clamp(0.0, 1.0);
        let [least, greatest] = [0, 1].map(|k| toward(k) * (room[k] - share * wider[k]));
        let moved = match least <= greatest {
            true => 0.0_f32.clamp(least, greatest),
            false => 0.5 * (least + greatest),
        };
        let moved = moved * self.turn.cos();
        let (ahead, across) = (geometry::slant(self.turn.cos()), self.turn.sin());
        let asides = |line: &RowPlace| {
            line.wide
                .map(|wide| line.close + (wide - line.close) * share + moved)
        };
        let over = [0, 1].map(|air| {
            let over = self
                .lines
                .iter()
                .map(|line| (asides(line)[air] - line.course[air]).abs());
            over.fold(0.0, f32::max)
        });
        let capped = |k: usize| self.lines.get(k).is_some_and(|line| line.capped);
        let open = |(k, line): (usize, &RowPlace)| {
            let aside = asides(line);
            // Each stands at its place from the caps' centers on, and one
            // without a cap leaves it at the far edge of the cap beside it;
            // the first glyph of a woven one stands there, not behind it.
            let level = line.capped || !(capped(k + 1) || k > 0 && capped(k - 1));
            let from = if level { held } else { held + self.past };
            let row = match self.woven && !level {
                true => from,
                false => line.depth + held - depth,
            };
            geometry::Opening {
                aside,
                at: (from + aside[0] * across) / ahead,
                over,
                row,
                moved,
            }
        };
        self.lines.iter().enumerate().map(open).collect()
    }
}

/// Which way along the side the first line of a row is, `k` 0, and the last.
fn toward(k: usize) -> f32 {
    [-1.0, 1.0][k]
}

/// How far along the side a path that leaves it `turn` from its normal comes
/// for each unit it goes ahead. O(1).
fn sideways(turn: f32) -> f32 {
    turn.sin() / geometry::slant(turn.cos())
}

/// The node and the side a line ends at, to sort by.
fn far_side(far: &Attach) -> (NodeId, u8) {
    (far.node, far.side as u8)
}

/// How much air lies between two neighbors of a band (#438), in heights of
/// the taller one's glyphs.
const BAND_AIR: f32 = 2.0;

/// How much of it is left, in the same heights, where other paths leave the
/// band no more room ([`geometry::band_room`]): its lines are still told
/// apart.
const LEAST_BAND_AIR: f32 = 0.5;

/// The bands among the paths `fan` that leave one side of `node`: every two
/// or more of them that go to the same side of the same other node, and are
/// neither straight nor bent by control points of their own; by their
/// [`BandAt::far`]. Both ends of a band read the same of it. O(the paths,
/// sorted).
fn bands_of(node: NodeId, fan: &[FanEnd]) -> Vec<BandAt> {
    let mut lines: Vec<&FanEnd> = fan
        .iter()
        .filter(|m| m.4.is_empty() && !m.5 && m.3.node != node)
        .collect();
    lines.sort_by_key(|m| (far_side(&m.3), m.0));
    let bands = lines
        .chunk_by(|a, b| far_side(&a.3) == far_side(&b.3))
        .filter(|band| band.len() > 1);
    bands
        .map(|band| {
            let clear = |m: &FanEnd| m.2.clear.max(m.3.clear);
            // Where each line runs, beside the first.
            let mut at = vec![[0.0_f32; 2]];
            for two in band.windows(2) {
                let (a, b) = (two[0], two[1]);
                let (tall, sum) = (a.2.tall.max(b.2.tall), a.2.tall + b.2.tall);
                let least = clear(a).max(clear(b)).max(0.5 * sum + LEAST_BAND_AIR * tall);
                let most = least.max(0.5 * sum + BAND_AIR * tall);
                let [before, wide] = at[at.len() - 1];
                at.push([before + least, wide + most]);
            }
            let (first, last) = (band[0], band[band.len() - 1]);
            let unit = band.iter().map(|m| clear(m).max(m.2.tall)).fold(0.0, f32::max);
            let mut strands = [geometry::Strand::default(); geometry::MAX_WOVEN];
            let (asked, repeats) = strands.iter_mut().zip(band).fold((0, true), |all, (strand, m)| {
                *strand = m.2.strand.unwrap_or_default();
                (all.0.max(m.6), all.1 && m.2.strand.is_some())
            });
            let weave = geometry::Weave {
                line: 0,
                of: band.len(),
                crossings: usize::from(asked),
                unit,
                strands,
            };
            let woven = (repeats && asked > 0)
                .then(|| weave.fitting([first.2.point, first.3.point]))
                .flatten();
            let middle = at[at.len() - 1].map(|at| 0.5 * (at + 0.5 * (last.2.tall - first.2.tall)));
            BandAt {
                far: far_side(&first.3),
                lines: band
                    .iter()
                    .zip(at)
                    .map(|(m, [least, most])| (m.0, [least - middle[0], most - middle[1]]))
                    .collect(),
                lead: band.iter().map(|m| m.2.lead).fold(0.0, f32::max),
                woven,
            }
        })
        .collect()
}

#[cfg(test)]
thread_local! {
    /// Test counter (#316): the lays of a line's body on this thread, and
    /// the glyphs they placed, a line's that then drew as a far line counted
    /// with the rest.
    pub(crate) static LINE_LAYS: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
    /// Test counter (#436): the voices of far lines laid on this thread.
    pub(crate) static VOICE_LAYS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test counter (#436): the times all of a node was gone through on this
    /// thread for what lines read of it, its rings' inks and its first words.
    pub(crate) static NODE_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl LabelState {
    /// Read the box of its letters, once it is shaped. O(its glyphs) where
    /// its shaping is new.
    fn read_letters(&mut self, fonts: &mut FontSystemLease) {
        let Some(shaped) = self.flow.as_ref().map(|flow| &flow.shaped) else {
            self.letters = None;
            return;
        };
        if !(self.letters.as_ref()).is_some_and(|(of, _)| Arc::ptr_eq(of, shaped)) {
            self.letters = Some((shaped.clone(), shaped.ink_box(fonts.fonts())));
        }
    }

    /// The box of its letters, from its own box's top-left. O(1).
    fn letters(&self) -> Option<Rect> {
        self.letters.as_ref().and_then(|(_, letters)| *letters)
    }
}

impl LineState {
    /// Read what a line of its body keeps clear, where that holds letters,
    /// once its body is shaped. An inking of a body whose shaping is new.
    fn read_air(&mut self, fonts: &mut FontSystemLease) {
        let body = self.flows[0].flow.as_ref().zip(self.resolved.as_ref());
        let Some((run, spacing)) = body
            .map(|(f, (r, _))| (&f.shaped, r.spacing))
            .filter(|(run, _)| run.glyphs.iter().any(|g| g.letter))
        else {
            self.air = None;
            return;
        };
        let known = self.air.as_ref();
        if !known.is_some_and(|(of, at, _)| Arc::ptr_eq(of, run) && *at == spacing) {
            let air = EndAir::of_line(run, spacing, fonts.fonts());
            self.air = Some((run.clone(), spacing, air));
        }
    }

    /// Read the box round the ink of its start cap, `k` 0, or of its end
    /// cap, once that is shaped: of all its glyphs, set in a row from 0
    /// ([`place_at_point`]). An inking of a cap with letters whose shaping
    /// is new.
    fn read_cap(&mut self, k: usize, fonts: &mut FontSystemLease) {
        let Some(run) = self.flows[k + 1].flow.as_ref().map(|f| &f.shaped) else {
            self.cap_inks[k] = None;
            return;
        };
        if self.cap_inks[k]
            .as_ref()
            .is_some_and(|(of, _)| Arc::ptr_eq(of, run))
        {
            return;
        }
        let inked = ring_inked(run, true, None, fonts);
        let row = place_at_point(&inked, row_size(run) * 0.5);
        let inks = row.glyphs.iter().filter_map(|g| glyph_ink(&inked, g));
        let ink = inks.reduce(|a, b| {
            let (from, to) = (a.origin.min(b.origin), a.max().max(b.max()));
            Rect::new(from, to - from)
        });
        let ink = ink.filter(|ink| ink.size.min_element() > 0.0);
        self.cap_inks[k] = Some((run.clone(), ink));
    }

    /// Where its caps stand along `curves`, each keeping from what lies at
    /// its end of them what the body would without it ([`place_caps`]):
    /// `ends`, and its gap. `None` for one that draws nothing. Cost:
    /// [`place_caps`]'s.
    fn caps_at(&self, curves: &[Curve], ends: [PathEnd<'_>; 2]) -> [Option<CapAt>; 2] {
        let inks = [self.cap_ink(0), self.cap_ink(1)];
        if inks == [None, None] {
            return [None, None];
        }
        let Some(height) = self.flows[1..]
            .iter()
            .flat_map(|f| &f.flow)
            .map(|f| f.shaped.line_height)
            .reduce(f32::min)
        else {
            return [None, None];
        };
        let body = self.flows[0].flow.as_ref().zip(self.resolved.as_ref());
        let beat = body.map_or(0.0, |(f, (r, _))| pattern_beat(&f.shaped, r.spacing));
        let ways = [
            curves.first().map(|c| c.derivative(0.0)),
            curves.last().map(|c| c.derivative(1.0)),
        ];
        let caps = [0, 1].map(|k| {
            let way = ways[k].and_then(Vec2::try_normalize).unwrap_or(Vec2::X);
            Some(CapLay {
                size: inks[k]?.size,
                end: ends[k],
                gap: self
                    .end_air()
                    .map_or_else(|| gap_and_ink(self).0, |air| air.at(way)),
                beat,
            })
        });
        place_caps(curves, 0.25 * height, caps)
    }

    /// The box round the ink of its start cap, `k` 0, or of its end cap, in
    /// the row its glyphs are set in; `None` for no cap, or one that draws
    /// nothing. O(1).
    fn cap_ink(&self, k: usize) -> Option<Rect> {
        self.cap_inks[k].as_ref().and_then(|(_, ink)| *ink)
    }

    /// What a line of its body keeps clear, where that draws a letter.
    /// O(1).
    pub(crate) fn end_air(&self) -> Option<EndAir> {
        self.air.as_ref().and_then(|(_, _, air)| *air)
    }

    /// Whether its body opens for a label between two of its words (#443),
    /// its words laid clear of it: a text with letters that repeats. Any
    /// other body leaves out the glyphs a label meets. O(1).
    pub(crate) fn opens(&self) -> bool {
        let repeats = (self.resolved.as_ref()).is_some_and(|(r, _)| matches!(r.fit, FitMode::Repeat));
        repeats && self.end_air().is_some()
    }
}

/// What is left of a line's `way` and its openings between its caps, past
/// `cuts` in from its start and its end, one that is not cut left as it is;
/// measured by tables sampled for a text `height` tall. Cost: its tables.
fn between_caps(
    way: &(Vec<Curve>, Vec<Range<usize>>),
    cuts: [Option<f32>; 2],
    height: f32,
) -> (Vec<Curve>, Vec<Range<usize>>) {
    let mut way = way.clone();
    if cuts == [None, None] {
        return way;
    }
    for cut in cuts {
        if let Some(cut) = cut {
            let (before, left) = crate::flow::past(&way.0, cut, 0.25 * height);
            let on = |k: usize| before.map_or(k + 1, |before| k.saturating_sub(before));
            let openings = way.1.iter().map(|o| on(o.start)..on(o.end));
            way = (left, openings.filter(|o| !o.is_empty()).collect());
        }
        way = geometry::run_back(&way.0, &way.1);
    }
    way
}

/// How wide and how tall the row is that [`place_at_point`] sets `run` in.
/// O(its glyphs).
fn row_size(run: &ShapedRun) -> Vec2 {
    Vec2::new(run.glyphs.iter().map(|g| g.advance).sum(), run.line_height)
}

/// Whether a connector's or a link's body of `input`, resolved as
/// `resolved`, is laid as whole glyphs (`place_pitched`): a `Repeat`
/// whose text has a gap to pitch it at (`pattern_gap`). Any other body is
/// laid along its path as its fit says (`place_on_open`), which the
/// projection's work bound reads (#387). O(its glyphs).
fn laid_pitched(input: &ShapedRun, resolved: &crate::document::resolve::ResolvedPath) -> bool {
    resolved.fit == FitMode::Repeat && pattern_gap(input, resolved.spacing).is_some()
}

/// A line's own gap between two glyphs, and its glyphs' size: its
/// ornament's, or its `spacing` and line height for a text it cannot
/// measure. `(0, 0)` before its body is shaped. O(1).
pub(crate) fn gap_and_size(line: &LineState) -> (f32, f32) {
    let (gap, ink) = gap_and_ink(line);
    (gap, ink.max_element())
}

/// [`gap_and_size`], with how wide and how tall its ink is.
fn gap_and_ink(line: &LineState) -> (f32, Vec2) {
    line.flows[0].flow.as_ref().map_or((0.0, Vec2::ZERO), |f| {
        let spacing = line.resolved.as_ref().map_or(0.0, |(r, _)| r.spacing);
        pattern_gap(&f.shaped, spacing).unwrap_or((spacing, Vec2::splat(f.shaped.line_height)))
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
pub(crate) fn ring_inked(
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

/// Whether a ceiling the fuzz harness sets has cut this thread's check
/// short: its untangling (`geometry::UNTANGLE_CUT`), a lay of a frame
/// ([`FRAME_CUT`](crate::flow::FRAME_CUT)), the lays of its lines
/// ([`LINE_CUT`](crate::flow::LINE_CUT)) or its shaping ([`SHAPE_CEILING`]).
/// Test and fuzz builds only. O(1).
#[cfg(any(test, fuzzing))]
pub(crate) fn cut_short() -> bool {
    [
        &geometry::UNTANGLE_CUT,
        &crate::flow::FRAME_CUT,
        &crate::flow::LINE_CUT,
    ]
    .into_iter()
    .any(|cut| cut.with(std::cell::Cell::get))
        || SHAPE_CEILING.get().is_some_and(|most| shaping_counted() > most)
}

/// What this thread has shaped so far, as [`SHAPE_CEILING`] counts it: the
/// bytes handed to the shaper and the questions to a face's character map,
/// of one reading. Test and fuzz builds only. O(1).
#[cfg(any(test, fuzzing))]
pub(crate) fn shaping_counted() -> u64 {
    let work = cosmic_text::shape_work();
    work.bytes_shaped + work.coverage_probes
}

#[cfg(any(test, fuzzing))]
thread_local! {
    /// The reading of [`shaping_counted`] past which this thread's check is
    /// cut short (#383): what it read as the check began, and the most the
    /// check may shape. It needs no mark of its own, since the count only
    /// grows. `None`, as it is but for a check, cuts nothing. Test and fuzz
    /// builds only.
    pub(crate) static SHAPE_CEILING: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

#[cfg(any(test, fuzzing))]
thread_local! {
    /// Every lay of a ring on this thread since a harness last emptied it
    /// (#397): the ring, and the most glyph steps one placement of it took
    /// — a `repeat` ring is placed again at each push tried. `None`, as it
    /// is unless a harness asks, records nothing. Test and fuzz builds only.
    pub(crate) static RING_LAYS: std::cell::RefCell<Option<Vec<(NodeId, usize)>>> =
        const { std::cell::RefCell::new(None) };
}

/// `lay`, the lay of the ring `id`, recorded in [`RING_LAYS`]. O(`lay`).
#[cfg(any(test, fuzzing))]
fn note_ring_lay<R>(id: NodeId, lay: impl FnOnce() -> R) -> R {
    let (laid, steps) = crate::flow::steps_of(&crate::flow::MOST_RING_LAY, lay);
    RING_LAYS.with_borrow_mut(|lays| {
        if let Some(lays) = lays {
            lays.push((id, steps));
        }
    });
    laid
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

    use glam::Vec2;

    use crate::flow::{PlacedRun, ShapedBox, ShapedRun};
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

    /// What of a flow's `spans` is shaped: all of them, or none in a fuzz
    /// harness's check cut short, of which nothing is asserted (#383): what
    /// a check's flows shape is at most its ceiling and the one shaping, or
    /// the one lay with its reshapes, that passes it. O(1).
    pub(crate) fn to_shape<T>(spans: &[T]) -> &[T] {
        #[cfg(any(test, fuzzing))]
        if super::cut_short() {
            return &[];
        }
        spans
    }

    /// Whether an equal key's shaping is shared here: inside `sharing`, but
    /// for a check cut short, whose flows shape as nothing ([`to_shape`])
    /// and are no later check's. O(1).
    #[cfg(test)]
    fn shares() -> bool {
        shared::ON.with(|on| on.get()) && !super::cut_short()
    }

    /// The shaping of `key`: `shape`'s, or inside `sharing` an equal
    /// key's.
    pub(crate) fn run(key: &RunKey, shape: impl FnOnce() -> Arc<ShapedRun>) -> Arc<ShapedRun> {
        #[cfg(test)]
        if shares() {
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
        let (run, placed, last_pass, ..) = laid(input, params, || {
            let (run, placed) = place();
            (run, placed, false, None)
        });
        (run, placed, last_pass)
    }

    /// What [`laid`] answers.
    pub(crate) type Laid = (Option<ShapedRun>, PlacedRun, bool, bool, Option<Vec2>);

    /// [`placed`], whether the placement is too long to lay, and where on
    /// its path its label stands, if it moved it, as `place` says.
    pub(crate) fn laid<P: std::fmt::Debug>(
        input: &Arc<ShapedRun>,
        params: &P,
        place: impl FnOnce() -> (Option<ShapedRun>, PlacedRun, bool, Option<Vec2>),
    ) -> Laid {
        // Of a check cut short nothing is asserted, so its lines are laid
        // no longer: they are most of what is left of its work.
        #[cfg(any(test, fuzzing))]
        if super::cut_short() {
            return (None, PlacedRun::default(), false, false, None);
        }
        let place = || {
            let before = shapings_in_every_face();
            let (run, placed, too_long, seat) = place();
            (run, placed, shapings_in_every_face() != before, too_long, seat)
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
        if shares() {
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

        use crate::flow::{ShapedBox, ShapedRun};

        /// A placement kept: the shaping it was of, and what [`super::laid`]
        /// answered for it.
        type Kept = (Arc<ShapedRun>, super::Laid);

        thread_local! {
            pub(super) static ON: Cell<bool> = const { Cell::new(false) };
            pub(super) static RUNS: RefCell<FxHashMap<String, Arc<ShapedRun>>> = RefCell::default();
            pub(super) static BOXES: RefCell<FxHashMap<String, Arc<ShapedBox>>> = RefCell::default();
            pub(super) static PLACED: RefCell<FxHashMap<String, Kept>> = RefCell::default();
        }
    }
}
