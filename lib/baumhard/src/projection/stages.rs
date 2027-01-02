// SPDX-License-Identifier: MPL-2.0

//! The stages of a projection (#241 §5.3–5.5): what each node and unit
//! computes, the inputs it records reading, and the phases that order
//! them so each piece of work runs at most once per update.

use std::cmp::{Ordering, Reverse};
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};
use std::ops::Range;
use std::sync::Arc;

use glam::Vec2;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::arena::NodeId;
use crate::document::defaults::BUILT_IN;
use crate::document::element::{DocElement, DocKind};
use crate::document::ids::{Document, NodeIdent};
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
use crate::projection::fade::{self, mixed, Levels};
use crate::projection::geometry::{self, drawn_rect, label_center, points, Sides};
use crate::projection::input::{Dependent, ProjectionInput, Reads, Stage};
use crate::projection::rows::{hidden_sides, try_turn, Beside};
use crate::projection::shapes::ShapeCache;
use crate::projection::state::{
    Attach, BandLabel, Banded, BoxFlow, BoxKey, Capped, EndState, Fanned, FarState, JunctionKey, LabelState,
    Lean, LineState, NodeState, OwnFields, PathFlow, Placed, ProjectedUnit, RingInks, RingResolved, RunFlow,
    RunKey, Tag, TrailFlow, UnitBody, Voice, LINE_SLOTS,
};
use crate::projection::structure::{element, units_in_order};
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
        let (mut sides, mut held): (FxHashSet<JunctionKey>, FxHashSet<JunctionKey>) = {
            let (sides, held) = std::mem::take(&mut work.fans)
                .into_iter()
                .partition(|k| k.1.is_some());
            (sides, held)
        };
        // The lines of a side run on round its corners as far as no line
        // leaves the sides beside it.
        let corners: Vec<JunctionKey> = (sides.iter())
            .flat_map(|&(node, side)| beside(side.unwrap_or(Anchor::Auto)).map(|side| (node, Some(side))))
            .filter(|key| self.junctions.contains_key(key))
            .collect();
        sides.extend(corners);
        // What lies in the way of each path that leaves them, before any is
        // fanned: a path arches past it at both its ends, so at the other end
        // of one whose arch changed it is fanned again too.
        let mut others = Vec::new();
        for &key in &sides {
            others.extend(self.pass(key));
        }
        sides.extend(others);
        // How high each would stand over the shorter ones, were none of them
        // held to a half, and then the halves that these hold the longer ones
        // to.
        self.nest_all(&mut sides, true);
        let asked: BTreeSet<NodeId> = sides.iter().map(|key| key.0).collect();
        for node in asked {
            sides.extend(self.hold_aside(node));
        }
        // And then how far the longer ones go out to nest over the shorter
        // ones on those.
        self.nest_all(&mut sides, false);
        // A path whose fan changed changes its curve at its other end too,
        // where that node's bands and voices keep clear of it.
        let mut nodes: BTreeSet<NodeId> = BTreeSet::new();
        for key in sides {
            nodes.insert(key.0);
            nodes.extend(self.refan(tree, key, work));
        }
        for node in nodes.clone() {
            nodes.extend(self.settle(tree, node, work));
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
        // give way or to stay; and so once more out of the places they then
        // stand in, where two went to the same. Each round looks at the
        // places of its own alone, which nothing after it changes, and the
        // rounds are counted, so a change goes only so far.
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
            self.take_places(tree, node, work);
        }
        rects.append(&mut work.replaced);
        let mut giving = first;
        for round in 0..voice::ROUNDS {
            self.giving_near(round, &rects, &mut giving);
            for pass in 0..voice::SETTLED {
                for &node in &giving {
                    self.settle_ways(node, round, pass, work);
                }
                self.giving_near(round, &std::mem::take(&mut work.replaced), &mut giving);
            }
            for &node in &giving {
                self.give_way(tree, node, round, work);
            }
            rects.append(&mut work.replaced);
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
        // How far it pushes the paths beside it aside, and what its place
        // draws it at: this stage queues that one.
        reads.extend(
            self.units
                .get(&id)
                .map(|unit| ProjectionInput::Opacity(unit.node)),
        );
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
                ident: ident(tree, node),
                side,
                free: anchor == Anchor::Auto,
                point,
                normal,
                spread,
                clear,
                mark: mark(Vec2::ZERO),
                lead: lead(Vec2::ZERO),
                tall,
                clears: 0.5 * tall + gap.max(0.0),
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
            (line.fans, line.among, line.past, line.tags) = Default::default();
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
            opacity: 1.0,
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
        self.whole.set(id, Vec::new(), 0.0, false, &mut work.unsettled);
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

    /// Phase C, before a side is fanned: what the nodes that the paths
    /// leaving the side `key` go to ask of the others of them, in whose
    /// straight way they stand ([`geometry::Past`], V1-B74.11 on #453): of a
    /// path to a facing side, with no control points of its own, each as far
    /// as its own line is opaque. Returns the other ends of those whose arch
    /// changed with it. No other node of the map is asked. O(the members, log
    /// them, and each pair of one and a node in its way): where all of a side
    /// stand in one line, the square of them.
    fn pass(&mut self, key: JunctionKey) -> Vec<JunctionKey> {
        let members: Vec<NodeId> = self.junctions.get(&key).into_iter().flatten().copied().collect();
        // Each path's end here and its other end, and how opaque it is.
        let mut ways: Vec<(f32, NodeId, usize, [Attach; 2], f32, bool)> = (members.iter())
            .filter_map(|&id| {
                let line = self.line(id)?;
                let [start, end] = [line.attach[0]?, line.attach[1]?];
                let k = usize::from((start.node, Some(start.side)) != key);
                let (here, there) = if k == 0 { (start, end) } else { (end, start) };
                let turn = geometry::turn_to(here.normal, there.point - here.point);
                let facing = matches!(Sides::of(here.normal, there.normal), Sides::Facing(..));
                let goes = facing && line.via.is_empty() && !line.straight;
                Some((turn, id, k, [here, there], self.opacity(id), goes))
            })
            .collect();
        ways.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut asked = vec![(geometry::Past::default(), 0.0); ways.len()];
        let mut ends: BTreeMap<NodeId, f32> = BTreeMap::new();
        for (_, _, _, [_, there], opacity, _) in &ways {
            let most = ends.entry(there.node).or_default();
            *most = most.max(*opacity);
        }
        let beside = half_bands(ways.iter().map(|way| {
            let crossings = self.line(way.1).map_or(0, |line| line.crossings);
            (way.3, if way.5 { way.4 } else { 0.0 }, crossings)
        }));
        let reach = ways
            .iter()
            .zip(&beside)
            .map(|(way, by)| way.3[0].tall.max(way.3[0].clears) + by);
        let air = reach.fold(0.0, f32::max);
        let gap_of = |mark: Option<geometry::Mark>| mark.map_or(0.0, |mark| mark.gap);
        for (node, opacity) in ends {
            let (Some(rect), Some(way)) = (self.reach(node), ways.first()) else {
                continue;
            };
            let [from, normal] = [way.3[0].point, way.3[0].normal];
            let (low, high) = geometry::turns_to(from, normal, rect, air);
            let first = ways.partition_point(|way| way.0 < low);
            for (at, (turn, _, k, [here, there], _, goes)) in ways.iter().enumerate().skip(first) {
                if *turn > high {
                    break;
                }
                if *goes && there.node != node {
                    // From its start to its end, so that both its ends say the
                    // same.
                    let (start, end) = if *k == 0 { (here, there) } else { (there, here) };
                    let airs = [here.tall, here.clears, gap_of(here.mark), beside[at]];
                    let past = geometry::Past::of([start.point, end.point], *turn, rect, airs);
                    let past = past.faded(opacity);
                    asked[at] = (asked[at].0.and(past), asked[at].1 + past.open);
                }
            }
        }
        let mut changed = Vec::new();
        for (((_, id, k, [here, there], ..), (past, opens)), beside) in
            ways.into_iter().zip(asked).zip(beside)
        {
            let (long, lead) = (here.point.distance(there.point), here.lead.min(there.lead));
            let past = past.risen(long, lead, opens, here.tall, gap_of(here.mark));
            let past = past.raised(beside, long, lead);
            if let Some(UnitBody::Line(line)) = self.units.get_mut(&id).map(|u| &mut u.body) {
                let geometry::Past { held, over, free, .. } = line.past[k];
                let past = geometry::Past {
                    held,
                    over,
                    free,
                    ..past
                };
                if line.past[k] != past {
                    line.past[k] = past;
                    changed.push((there.node, Some(there.side)));
                }
            }
        }
        changed
    }

    /// Phase C, once every side has been asked ([`Self::pass`]): to which half
    /// the shorter paths that leave `node` hold the longer ones that arch
    /// ([`geometry::Past::held`]): the longest that holds one to any, as far as
    /// it is opaque and in the reach of that one's arch, which either the node
    /// it goes to is ([`geometry::Past::meets`]) or, where the two leave one
    /// side, its own way ([`geometry::Past::reaches`]), and then the next. A
    /// node stands there whichever way its own path comes to it: so each path
    /// that leaves `node` holds the longer ones, also one to a side turned from
    /// its own, a bent one or a straight one. Returns the sides at both ends of
    /// those for which that changed. O(the paths that leave it, log them, and
    /// each pair of one that arches and a shorter one): no pair where none of
    /// them arches, and where all do, half their square.
    fn hold_aside(&mut self, node: NodeId) -> Vec<JunctionKey> {
        let sides = [Anchor::Top, Anchor::Right, Anchor::Bottom, Anchor::Left];
        let mut ways: Vec<Way> = sides
            .iter()
            .flat_map(|&side| self.ways((node, Some(side))))
            .collect();
        ways.sort_by(Way::by_length);
        let mut changed = Vec::new();
        for (at, one) in ways.iter().enumerate().filter(|(_, one)| one.goes) {
            let mut held = [0.0_f32; 2];
            let before = if one.past.open > 0.0 { &ways[..at] } else { &[] };
            let shorter = before
                .iter()
                .filter(|other| other.long() < one.long() && other.there.node != one.there.node);
            let lead = one.here.lead.min(one.there.lead);
            let clear = one.here.clear.max(one.there.clear);
            let nested = one.past.nested(one.ends, lead, clear);
            for other in shorter {
                let by = geometry::Past::beside(one.ends[0], one.ends[1], other.to);
                let turn = one.past.widest(by);
                // As far open as it is, for one that closes is no higher; or as
                // high as it stands over the shorter ones on that half.
                let (over, lead) = nested[usize::from(by[0] > 0.0)];
                let drawn = (one.past.open * turn).max(over);
                let room = [lead, one.half + one.here.clears];
                let near = geometry::Past::meets(one.ends, other.to, by, drawn, room);
                let near = match other.here.side == one.here.side {
                    true => near.max(geometry::Past::reaches([one.way, other.way], turn)),
                    false => near,
                };
                // One straight ahead holds it to neither half, and lets a shorter
                // one that does.
                let counts = self.opacity(other.id) * near * by[0].max(by[1]);
                // All the way by the time a quarter of its own arch is open.
                let weight = 0.5 + 0.5 * (4.0 * other.past.open).min(1.0);
                held = [0, 1].map(|half| (1.0 - counts) * held[half] + counts * weight * by[half]);
            }
            if let Some(UnitBody::Line(line)) = self.units.get_mut(&one.id).map(|u| &mut u.body) {
                if line.past[one.k].held != held {
                    line.past[one.k].held = held;
                    changed.extend([&one.here, &one.there].map(|end| (end.node, Some(end.side))));
                }
            }
        }
        changed
    }

    /// Phase C: [`Self::nest`] for each of `sides`, to which the other ends of
    /// those that changed are added. At both its ends a path goes out as far as
    /// either asks: so a side is done again where one of its paths has changed at
    /// its other end, each time for what hangs on a path that is longer than the
    /// last, and so further on in [`Way::long`].
    fn nest_all(&mut self, sides: &mut FxHashSet<JunctionKey>, free: bool) {
        let mut left = sides.clone();
        while !left.is_empty() {
            let others: Vec<JunctionKey> = left.iter().flat_map(|&key| self.nest(key, free)).collect();
            sides.extend(others.iter().copied());
            left = others.into_iter().collect();
        }
    }

    /// Phase C: how far each path that leaves the side `key` is to go out there
    /// to nest over the shorter ones that arch, each of these as far as it is
    /// opaque ([`geometry::Arch::over`]), whether or not a node stands in its
    /// own way: on the halves that they are held to ([`Self::hold_aside`]), or,
    /// before these are known, `free` of them ([`geometry::Past::free`]).
    /// Returns the other ends of those for which that changed: there it goes
    /// out as far, and so may a longer one. O(the members, and each pair of one
    /// and a shorter one that arches).
    fn nest(&mut self, key: JunctionKey, free: bool) -> Vec<JunctionKey> {
        let asks = |past: geometry::Past| if free { past.unheld() } else { past };
        let ways = self.ways(key);
        let mut shorter: Vec<(f32, geometry::Arch, f32, f32, f32)> = Vec::new();
        let mut changed = Vec::new();
        for one in ways.into_iter().filter(|one| one.goes) {
            let over = Default::default();
            let own = one.arch(geometry::Past {
                over,
                ..asks(one.past)
            });
            let within = (shorter.iter()).filter(|other| sixteenths(other.0) < one.long());
            // Of two bands the innermost line of the one goes over the outermost
            // of the other.
            let over = own.over(within.map(|&(long, arch, opacity, lead, half)| {
                (arch.raised(half + one.half, long, lead), opacity)
            }));
            let over = if one.k == 0 { over } else { over.turned() };
            let Some(UnitBody::Line(line)) = self.units.get_mut(&one.id).map(|u| &mut u.body) else {
                continue;
            };
            let past = &mut line.past[one.k];
            let was = if free { &mut past.free } else { &mut past.over };
            if *was != over {
                *was = over;
                changed.push((one.there.node, Some(one.there.side)));
            }
            let arch = one.arch(asks(line.past[0].and(line.past[1])));
            if arch.open > 0.0 {
                let lead = one.here.lead.min(one.there.lead);
                shorter.push((one.way.length(), arch, self.opacity(one.id), lead, one.half));
            }
        }
        changed
    }

    /// The paths that leave the side `key`, from the shortest up
    /// ([`Way::by_length`]). O(the members, log them).
    fn ways(&self, key: JunctionKey) -> Vec<Way> {
        let members: Vec<NodeId> = self.junctions.get(&key).into_iter().flatten().copied().collect();
        let mut ways: Vec<Way> = (members.iter())
            .filter_map(|&id| {
                let line = self.line(id)?;
                let [start, end] = [line.attach[0]?, line.attach[1]?];
                let k = usize::from((start.node, Some(start.side)) != key);
                let facing = matches!(Sides::of(start.normal, end.normal), Sides::Facing(..));
                let goes = facing && line.via.is_empty() && !line.straight;
                let (here, there) = if k == 0 { (start, end) } else { (end, start) };
                let way = there.point - here.point;
                let past = line.past[0].and(line.past[1]);
                let to = self.reach(there.node)?;
                let ends = [start.point, end.point];
                Some(Way {
                    id,
                    k,
                    ends,
                    way,
                    past,
                    here,
                    there,
                    to,
                    goes,
                    half: 0.0,
                })
            })
            .collect();
        let halves = half_bands(ways.iter().map(|way| {
            let crossings = self.line(way.id).map_or(0, |line| line.crossings);
            let drawn = if way.goes { self.opacity(way.id) } else { 0.0 };
            ([way.here, way.there], drawn, crossings)
        }));
        for (way, half) in ways.iter_mut().zip(halves) {
            way.half = half;
        }
        ways.sort_by(Way::by_length);
        ways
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
    /// moves may take every round, while they stay too near (#346). All of it
    /// once where its members are as opaque, and once more for each other
    /// opacity among them, up to a fixed count ([`Levels`]).
    ///
    /// [`UNTANGLE_ROUNDS`]: geometry::UNTANGLE_ROUNDS
    fn refan(&mut self, tree: &Tree<DocElement>, key: JunctionKey, work: &mut PhaseWork) -> Vec<NodeId> {
        // The voices at a node, a junction of no side: [`Self::take_places`].
        let (Some(side), Some(members)) = (key.1, self.junctions.get(&key)) else {
            return Vec::new();
        };
        let at = |p: &NodeId| self.units.get(p).map(|u| &u.body);
        let (mut changed, mut far): (Vec<NodeId>, Vec<NodeId>) = (Vec::new(), Vec::new());
        let filed = filed(tree, members.iter().copied());
        // Each path's end here and its other end.
        let fan: Vec<FanEnd> = members
            .iter()
            .filter_map(|p| match at(p) {
                Some(UnitBody::Line(line)) => line.attach.iter().enumerate().find_map(|(k, a)| {
                    let (here, there) = (a.as_ref()?, line.attach[1 - k].as_ref()?);
                    let at = *filed.get(p)?;
                    (here.node == key.0 && here.side == side).then(|| {
                        let via = line.via.clone();
                        (*p, k, *here, *there, via, line.straight, line.crossings, at)
                    })
                }),
                _ => None,
            })
            .collect();
        // A line pushes the others aside in proportion to its opacity (#453),
        // and a braid as one.
        let mut drawn: Vec<f32> = fan.iter().map(|m| self.opacity(m.0)).collect();
        if drawn.iter().any(|opacity| *opacity != drawn[0]) {
            let bands = bands_of(key.0, &fan);
            fade::together(&mut drawn, |i| {
                bands.iter().position(|band| band.weave(&fan[i]).is_some())
            });
        }
        let levels = Levels::of(drawn.iter().copied());
        let sets: Vec<_> = (0..levels.count())
            .map(|at| {
                let held = fan.iter().zip(&drawn).filter(|(_, w)| levels.holds(at, **w));
                self.fanned(key.0, held.map(|(m, _)| m.clone()).collect())
            })
            .collect();
        for (m, opacity) in fan.iter().zip(drawn) {
            let parts: Vec<(f32, &Ending)> = (levels.parts(opacity).into_iter())
                .filter_map(|(at, share)| Some((share, sets[at].get(&(m.0, m.1))?)))
                .collect();
            let fans: Vec<(f32, Fanned)> = parts.iter().map(|(share, end)| (*share, end.0)).collect();
            let mut value = Fanned::mixed(&fans);
            let tags = parts.last().map(|part| part.1 .1.clone()).unwrap_or_default();
            let among: Vec<(f32, Fanned)> = (levels.sets())
                .filter(|(at, _)| levels.count() > 1 && levels.holds(*at, opacity))
                .filter_map(|(at, least)| Some((least, sets[at].get(&(m.0, m.1))?.0)))
                .collect();
            if let Some(UnitBody::Line(line)) = self.units.get_mut(&m.0).map(|u| &mut u.body) {
                // Its room is settled once all sides are fanned.
                if let (Some(band), Some(was)) = (&mut value.band, line.fans[m.1].band) {
                    band.room = was.room;
                }
                if line.fans[m.1] != value || line.tags != tags {
                    (line.fans[m.1], line.tags) = (value, tags);
                    changed.push(m.0);
                    far.push(m.3.node);
                }
                // What its band has room for is found from each.
                if line.among[m.1] != among {
                    line.among[m.1] = among;
                    far.push(m.3.node);
                }
            }
        }
        for id in changed {
            self.queue(work, Dependent::new(id, Stage::Place));
        }
        far
    }

    /// How opaque the line `id` is drawn, from `0` to `1`: as the node that
    /// holds it is. O(1).
    fn opacity(&self, id: NodeId) -> f32 {
        let owner = self.units.get(&id).and_then(|unit| self.nodes.get(&unit.node));
        owner.map_or(1.0, |node| node.opacity)
    }

    /// How free of lines the `side` of `node` is: as far as the clearest of them
    /// lets it show. O(the lines there).
    fn free(&self, node: NodeId, side: Anchor) -> f32 {
        let there = self.junctions.get(&(node, Some(side))).into_iter().flatten();
        1.0 - there.map(|id| self.opacity(*id)).fold(0.0, f32::max)
    }

    /// How each of the ends `fan` on one side of `node` leaves it, and the
    /// labels of its band, were no other path there ([`Self::refan`], which
    /// says what it costs).
    fn fanned(&self, node: NodeId, mut fan: Vec<FanEnd>) -> BTreeMap<(NodeId, usize), Ending> {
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
        let bands = bands_of(node, &fan);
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
        let toward = |m: &FanEnd| geometry::turn_to(m.2.normal, next(m)[0] - m.2.point);
        // Whether a path is a line of words, and one of them is (#431).
        let words = |p: &NodeId| self.line(*p).is_some_and(|line| line.end_air().is_some());
        let worded = fan.iter().any(|m| words(&m.0));
        let alone = fan.len() == 1;
        // How the side at a path's other end stands to this one, where
        // no control point bends the path between them.
        let sides = |m: &FanEnd| m.4.is_empty().then(|| Sides::of(m.2.normal, m.3.normal));
        // Where the paths to facing sides go, in order.
        let facing = |m: &&FanEnd| matches!(sides(m), Some(Sides::Facing(..)));
        let mut over: Vec<f32> = fan.iter().filter(facing).map(toward).collect();
        over.sort_by(f32::total_cmp);
        // The turn it runs in where it gets to there.
        let arrives = |m: &FanEnd| {
            let [first, then] = next(m);
            let runs = then - if m.4.is_empty() { first } else { m.2.point };
            geometry::turn_to(m.2.normal, runs)
        };
        let ranged = |m: &FanEnd| {
            let to = toward(m);
            // The furthest out of them that lies within this one.
            let within = match to < 0.0 {
                true => over.get(over.partition_point(|&t| t <= to)),
                false => over.partition_point(|&t| t < to).checked_sub(1).map(|i| &over[i]),
            };
            let within = match sides(m) {
                Some(Sides::Round(..)) => within.map_or(0.0, |t| (t * to.signum()).max(0.0)),
                _ => 0.0,
            };
            geometry::range(to, arrives(m), within)
        };
        // How far ahead of its side a fan may hold a path out that goes
        // on to a side facing it.
        let room = |m: &FanEnd, short: f32| {
            let Some(Sides::Facing(across, ..)) = sides(m) else {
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
                None => {
                    let to = next(m)[0] - m.2.point;
                    geometry::lean_to(to.dot(m.2.normal), m.2.normal.perp_dot(to))
                }
                Some(Sides::Alike) => 0.0,
            }
        };
        // The turn it leaves in beside others, where the outline turns so.
        let ray = |m: &FanEnd, normal: f32| geometry::ray(normal, toward(m), arrives(m), lean(m));
        let arches = self.arches(&fan);
        let arch = |m: &FanEnd| arches.get(&(m.0, m.1)).copied();
        let member = |(m, &short): (&FanEnd, &f32)| geometry::FanMember {
            spread: m.2.spread,
            clear: m.2.clear,
            mark: m.2.mark,
            fixed: m.5.then(|| geometry::turn_to(m.2.normal, m.3.point - m.2.point)),
            chord: m.2.point.distance(m.3.point),
            range: ranged(m),
            lean: lean(m),
            arch: arch(m),
            room: room(m, short),
            band: band_of(m),
            cap: m.2.cap.map(|cap| (cap.spread, cap.clear, cap.mark)),
            opens: band_of(m).is_some_and(|b| bands[b].opens),
        };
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
        let reach = if worded { lead.min(quarter) } else { lead };
        // Nor from past where a path between facing sides is held to.
        let held = |m: &FanEnd| Some(lead + room(m, 0.0)?);
        let reach = fan.iter().filter_map(held).fold(reach, f32::min);
        // The lines between the same two sides, in the band or not, turn
        // toward the other by one lead, the longest of theirs; which
        // of them comes first the map's file says, the other way round at
        // the other end, so none crosses another.
        let mut mates: BTreeMap<(NodeIdent, u8), (Filed, f32)> = BTreeMap::new();
        for m in &fan {
            let (first, lead) = mates.entry(far_side(&m.3)).or_insert((m.7, m.3.lead));
            (*first, *lead) = (m.7.min(*first), m.3.lead.max(*lead));
        }
        // A line that arches past a node in its way is seen at the top of
        // its arch, and all of them between the same two sides at the top of the
        // one that the file has first: each reads how far it arches from its own
        // start, so a link and its way back tell it a rounding apart, and would
        // change places at one end by that alone.
        let mut shared: BTreeMap<(NodeIdent, u8), (Filed, geometry::Arch)> = BTreeMap::new();
        for m in &fan {
            if let Some(arch) = arch(m) {
                let first = shared.entry(far_side(&m.3)).or_insert((m.7, arch));
                if m.7 < first.0 {
                    *first = (m.7, arch);
                }
            }
        }
        let top = |m: &FanEnd, to: Vec2| {
            let arch = shared.get(&far_side(&m.3)).filter(|_| m.4.is_empty() && !m.5);
            arch.map_or(to, |(_, arch)| arch.top(to))
        };
        let reached = |m: &FanEnd| {
            let (_, ends) = mates[&far_side(&m.3)];
            let to = m.3.point + m.3.normal * ends - m.2.point;
            geometry::turn_to(m.2.normal, top(m, to) - m.2.normal * reach)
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
            let facing = matches!(Sides::of(m.2.normal, m.3.normal), Sides::Facing(..));
            m.5 || facing && (m.3.point - m.2.point).dot(m.2.normal) > 0.0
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
            let to = top(m, m.3.point - m.2.point);
            geometry::turn_to(m.2.normal, to + m.2.normal * back)
        };
        let group = |m: &FanEnd| mates[&far_side(&m.3)].0;
        facing.sort_by(|a, b| {
            let between = || group(a).cmp(&group(b));
            seen(a).total_cmp(&seen(b)).then_with(between)
        });
        // The lines between the same two sides share one place, and take no
        // more: the set after them would stand in the same one otherwise.
        let alike = || facing.chunk_by(|a, b| group(a) == group(b) && seen(a) == seen(b));
        let mut places: Vec<f32> = alike().map(|set| reached(set[0])).collect();
        places.sort_by(f32::total_cmp);
        let mut placed: BTreeMap<(NodeId, usize), f32> = BTreeMap::new();
        for (set, place) in alike().zip(places) {
            placed.extend(set.iter().map(|m| ((m.0, m.1), place)));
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
            let filed = || match a.2.ident > a.3.ident && !turns {
                true => b.7.cmp(&a.7),
                false => a.7.cmp(&b.7),
            };
            let between = || group(a).cmp(&group(b)).then_with(bent).then_with(filed);
            x.total_cmp(&y).then_with(between)
        });
        // Each path starts at a place of its own, and a band at one.
        let mut groups: Vec<Range<usize>> = Vec::new();
        for i in 0..fan.len() {
            let band = |i: usize| in_band(&bands, &fan[i]).map(|(b, _)| b);
            match groups.last_mut() {
                Some(group) if band(i).is_some() && band(i) == band(group.start) => group.end = i + 1,
                _ => groups.push(i..i + 1),
            }
        }
        // How far from its middle each line of a band runs, clockwise; and
        // whether each starts that far from it: not in one whose lines cross or
        // that opens for a cap, which come from one point.
        let aside = |m: &FanEnd| {
            in_band(&bands, m).map_or(0.0, |(b, aside)| {
                match m.2.ident > m.3.ident && !bands[b].turns() {
                    true => -aside[0],
                    false => aside[0],
                }
            })
        };
        let parted =
            |m: &FanEnd| in_band(&bands, m).is_some_and(|(b, _)| !bands[b].opens && bands[b].woven.is_none());
        let starts: Vec<geometry::Start> = (groups.iter())
            .map(|group| {
                let of = &fan[group.clone()];
                let marks = of.iter().map(|m| m.2.mark);
                let half = of.iter().map(|m| aside(m).abs()).fold(0.0, f32::max);
                let first = &of[0];
                let to = arch(first).map_or_else(|| toward(first), |arch| arch.leaves(toward(first)));
                geometry::Start {
                    half,
                    over: if parted(first) { 0.0 } else { half },
                    to,
                    clear: of.iter().map(|m| m.2.clear).fold(0.0, f32::max),
                    mark: marks.reduce(|a, b| Some(a?.widest(&b?))).flatten(),
                }
            })
            .collect();
        let rim = self.rim(node);
        let shared = match (&rim, fan.first()) {
            (Some(rim), Some(m)) if groups.len() > 1 => {
                let leaves = |k: usize, normal: f32| ray(&fan[groups[k].start], normal);
                Some(geometry::Shared::new(
                    &starts,
                    rim,
                    (m.2.point, m.2.normal),
                    beside(m.2.side).map(|side| self.free(node, side)),
                    leaves,
                ))
            }
            _ => None,
        };
        let middle_of_side = fan.first().map_or(Vec2::ZERO, |m| m.2.point);
        let mut offs = vec![Vec2::ZERO; fan.len()];
        if let Some(side) = &shared {
            for (k, (group, place)) in groups.iter().zip(&side.places).enumerate() {
                for i in group.clone() {
                    if parted(&fan[i]) {
                        offs[i] = side.strand(k, aside(&fan[i])) - place.at;
                    }
                    fan[i].2.point += place.at + offs[i];
                }
            }
        }
        let ways: Vec<Option<[f32; 3]>> = fan
            .iter()
            .map(|m| {
                let Some(Sides::Facing(across, ..)) = sides(m).filter(|_| !m.5) else {
                    return None;
                };
                let way = m.3.point - m.2.point;
                let goes = 1.0 - arch(m).map_or(0.0, |arch| arch.open);
                Some([way.dot(across) - m.2.lead - m.3.lead, across.perp_dot(way), goes])
            })
            .collect();
        let shorts = geometry::shorts(&ways, worded);
        // A band fans by itself, and leaves as one path would.
        let members: Vec<geometry::FanMember> = fan.iter().zip(&shorts).map(member).collect();
        let mut turns: Vec<(f32, [f32; 2])> = (groups.iter())
            .flat_map(|group| {
                let worded = fan[group.clone()].iter().any(|m| words(&m.0));
                geometry::fan(&members[group.clone()], worded)
            })
            .collect();
        let mut out = 0.0;
        if let Some(side) = &shared {
            let mut rays: Vec<f32> = (groups.iter().zip(&side.places))
                .map(|(group, place)| {
                    let (m, member) = (&fan[group.start], &members[group.start]);
                    let turn = member.arched(ray(m, place.normal));
                    member.fixed.unwrap_or(turn)
                })
                .collect();
            let ways: Vec<f32> = groups.iter().map(|group| toward(&fan[group.start])).collect();
            let hold = side.part(&mut rays, &ways);
            let room = |m: &FanEnd| {
                let most = 0.25 * m.2.point.distance(m.3.point);
                room(m, 0.0).map_or(most, |room| most.min(room))
            };
            out = fan.iter().map(room).fold(hold, f32::min);
            for (group, ray) in groups.iter().zip(&rays) {
                let middle = 0.5 * (turns[group.start].0 + turns[group.end - 1].0);
                for (m, (turn, hold)) in fan[group.clone()].iter().zip(&mut turns[group.clone()]) {
                    (*turn, *hold) = match parted(m) {
                        true => (*ray, [out; 2]),
                        false => (*turn + ray - middle, hold.map(|hold| hold + out)),
                    };
                }
            }
        }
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
            .zip(shorts.iter().zip(&offs))
            .map(
                |(((m, &(turn, [hold, _])), place), (&short, &off))| geometry::Lane {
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
                    nest: arch(m).is_some(),
                    keeps: arch(m).map_or(0.0, |arch| arch.least),
                    band: place.map(|(b, _)| geometry::Beside {
                        id: b,
                        aside: aside(m),
                        way: Vec2::from_angle(middle(b)).rotate(m.2.normal),
                        lead: bands[b].lead + out,
                        arches: arch(m).map_or(0.0, |arch| arch.aligned()),
                        off,
                    }),
                },
            )
            .collect();
        let untangled = geometry::untangle(&lanes, worded);
        let mut opens: Vec<Option<geometry::Opening>> = vec![None; fan.len()];
        for (b, band) in bands.iter().enumerate().filter(|(_, band)| band.opens) {
            let own: Vec<usize> = (0..fan.len())
                .filter(|&i| places[i].is_some_and(|(at, _)| at == b))
                .collect();
            let lines: Vec<(&Attach, [f32; 2])> = (own.iter())
                .map(|&i| {
                    let back = fan[i].2.ident > fan[i].3.ident;
                    let aside = places[i].map_or([0.0; 2], |(_, aside)| aside);
                    (&fan[i].2, aside.map(|a| if back { -a } else { a }))
                })
                .collect();
            let hold = own.iter().map(|&i| turns[i].1[1]).fold(0.0, f32::max);
            let opened = opened_for_caps(&lines, band.woven.is_some(), middle(b), hold);
            // All alike, or their caps would stand at different depths, but of
            // lines that cross before they come together: of those one that
            // another path holds further out goes half the way there.
            let alike = own.iter().filter_map(|&i| {
                let meets = band.woven?.meets(fan[i].2.point.distance(fan[i].3.point));
                Some(CAPS_BEFORE * meets)
            });
            let alike = alike.fold(hold, f32::min);
            for (&i, open) in own.iter().zip(opened) {
                turns[i].1[1] = 0.5 * (alike + turns[i].1[1].max(alike));
                if band.woven.is_some() && fan[i].2.cap.is_none() {
                    // Its first glyph stands beside the cap, not behind it.
                    turns[i].1[1] = turns[i].1[1].max(open.at);
                }
                opens[i] = Some(open);
            }
        }
        let tags: Vec<Arc<[Tag]>> = bands
            .iter()
            .map(|band| {
                let of = |(at, &(id, _, aside)): (usize, &(NodeId, Filed, [f32; 2]))| {
                    Some(Tag {
                        at,
                        aside,
                        opacity: self.opacity(id),
                        ..self.line(id)?.tag?
                    })
                };
                band.lines.iter().enumerate().filter_map(of).collect()
            })
            .collect();
        (fan.iter().zip(&turns).zip(&untangled).zip(&places).zip(&shorts))
            .zip(opens.iter().zip(&offs))
            .map(
                |(((((m, &(turn, [hold, first])), &handles), place), &short), (&open, &off))| {
                    let fanned = Fanned {
                        at: m.2.point - middle_of_side,
                        turn,
                        hold,
                        first,
                        handles,
                        short,
                        reach: arch(m).map_or(0.0, |arch| arch.open * arch.reach),
                        alone: f32::from(alone && !worded),
                        lean: if alone && !worded { turn } else { 0.0 },
                        worded: f32::from(worded),
                        band: place.map(|(b, aside)| Banded {
                            aside,
                            share: 1.0,
                            room: geometry::Room::ALL,
                            turn: middle(b),
                            lead: bands[b].lead + out,
                            off,
                            arches: arch(m).map_or(0.0, |arch| arch.aligned()),
                            weave: bands[b].weave(m),
                            open,
                        }),
                    };
                    let tags = place.map(|(b, _)| tags[b].clone()).unwrap_or_default();
                    ((m.0, m.1), (fanned, tags))
                },
            )
            .collect()
    }

    /// How each of the ends `fan` on one side of a node that arches leaves: past
    /// a node in its way, by what the two sides it joins ask of it
    /// ([`Self::pass`]), or over a shorter one that does ([`Self::nest`]), and
    /// at both ends alike. O(the ends).
    fn arches(&self, fan: &[FanEnd]) -> BTreeMap<(NodeId, usize), geometry::Arch> {
        let goes = |m: &&FanEnd| {
            let facing = matches!(Sides::of(m.2.normal, m.3.normal), Sides::Facing(..));
            facing && m.4.is_empty() && !m.5
        };
        (fan.iter().filter(goes))
            .filter_map(|m| {
                let past = self.line(m.0).map(|line| line.past[0].and(line.past[1]))?;
                let arch = arch_of(past, m.1, [&m.2, &m.3]);
                (arch.open > 0.0).then_some(((m.0, m.1), arch))
            })
            .collect()
    }

    /// What room the bands at `node` have ([`geometry::band_room`], #438)
    /// beside the other paths that leave it from any of its sides, as all of
    /// them were just fanned: with each path's other end leaving its band
    /// all of it, so that no node's answer hangs on another's. Queues each
    /// line whose room changed to be laid again, and returns the nodes at
    /// their other ends. O(the paths there); where one is in a band, as
    /// `band_room` says, for each opacity among them up to a fixed count
    /// ([`Levels`]).
    fn settle(&mut self, tree: &Tree<DocElement>, node: NodeId, work: &mut PhaseWork) -> Vec<NodeId> {
        let mut lines: BTreeMap<NodeId, &LineState> = BTreeMap::new();
        for side in [Anchor::Top, Anchor::Right, Anchor::Bottom, Anchor::Left] {
            let ids = self.junctions.get(&(node, Some(side))).into_iter().flatten();
            lines.extend(ids.filter_map(|id| Some((*id, self.line(*id)?))));
        }
        let banded = |line: &&LineState| line.fans.iter().any(|fan| fan.band.is_some());
        if !lines.values().any(banded) {
            return Vec::new();
        }
        let filed = filed(tree, lines.keys().copied());
        let mut lines: Vec<(NodeId, &LineState)> = lines.into_iter().collect();
        lines.sort_by_key(|(id, _)| filed.get(id));
        let mut bands: BTreeMap<(u8, (NodeIdent, u8)), usize> = BTreeMap::new();
        let mut paths = Vec::new();
        let mut ways = Vec::new();
        for (id, line) in lines {
            let (Some(start), Some(end)) = (line.attach[0], line.attach[1]) else {
                continue;
            };
            let k = usize::from(start.node != node);
            let (here, there) = if k == 0 { (start, end) } else { (end, start) };
            let count = bands.len();
            // In one of its sets is enough: beside a line at no opacity it
            // has no share of the band, and that one's room is beside it.
            let mut fans = line.among[k].iter().map(|among| &among.1).chain([&line.fans[k]]);
            let band = fans.any(|fan| fan.band.is_some());
            let band = band.then(|| (here.side as u8, far_side(&there)));
            let band = band.map(|sides| *bands.entry(sides).or_insert(count));
            let here = match band {
                Some(_) => here,
                None => here.with_cap(),
            };
            let width = match line.end_air() {
                Some(_) => here.clear / geometry::CLEARANCE,
                None => 0.5 * here.lead,
            };
            paths.push((width, band));
            ways.push((id, k, there.node, start, end, line));
        }
        // A path takes from a band's room in proportion to its opacity.
        let mut drawn: Vec<f32> = ways.iter().map(|way| self.opacity(way.0)).collect();
        fade::together(&mut drawn, |i| {
            let weave = ways[i].5.fans[ways[i].1].band?.weave;
            paths[i].1.filter(|_| weave.is_some())
        });
        let levels = Levels::of(drawn.iter().copied());
        // How a path leaves both its ends among those at least as opaque as
        // `least`: no opacity of the others says anything of it.
        let fans = |i: usize, least: f32| -> [Fanned; 2] {
            let line = ways[i].5;
            [0, 1].map(|end| {
                let among = &line.among[end];
                let held = among.partition_point(|fan| fan.0 >= least).max(1);
                among.get(held - 1).map_or(line.fans[end], |fan| fan.1)
            })
        };
        let rooms: Vec<Vec<Option<geometry::Room>>> = (levels.sets())
            .map(|(at, least)| {
                let held: Vec<usize> = (0..paths.len()).filter(|&i| levels.holds(at, drawn[i])).collect();
                // One beside lines less opaque alone is in no band yet.
                let held_paths: Vec<geometry::Passing> = (held.iter())
                    .map(|&i| {
                        let fans = fans(i, least);
                        geometry::Passing {
                            width: paths[i].0,
                            hold: fans[0].hold.max(fans[1].hold),
                            band: paths[i].1.filter(|_| fans[ways[i].1].band.is_some()),
                            arrives: ways[i].1 == 1,
                        }
                    })
                    .collect();
                let rooms = geometry::band_room(&held_paths, bands.len(), |i, room| {
                    let (_, k, _, start, end, line) = &ways[held[i]];
                    let mut fans = fans(held[i], least);
                    for (end, fan) in fans.iter_mut().enumerate() {
                        if let Some(band) = &mut fan.band {
                            band.room = if end == *k { room } else { geometry::Room::ALL };
                            // It gives way as it would without a cap.
                            band.open = None;
                        }
                    }
                    line_curves(start, end, fans, &line.via, line.straight)
                });
                let mut room = vec![None; paths.len()];
                for (path, i) in held_paths.iter().zip(held) {
                    room[i] = path.band.map(|band| rooms[band]);
                }
                room
            })
            .collect();
        let changed: Vec<(NodeId, usize, NodeId, geometry::Room)> = (ways.iter().zip(&drawn).enumerate())
            .filter_map(|(i, (&(id, k, far, _, _, line), &opacity))| {
                let parts: Vec<(f32, geometry::Room)> = (levels.parts(opacity).into_iter())
                    .filter_map(|(at, share)| Some((share, rooms[at][i]?)))
                    .collect();
                // Its share of its band is all of it there.
                let all: f32 = parts.iter().map(|part| part.0).sum();
                let mix = |of: fn(&geometry::Room) -> f32| {
                    mixed(parts.iter().map(|(share, room)| (share / all, of(room))))
                };
                let room = geometry::Room {
                    air: mix(|room| room.air),
                    handles: mix(|room| room.handles),
                };
                (!parts.is_empty() && line.fans[k].band?.room != room).then_some((id, k, far, room))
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
        // Its opacity is its geometry stage's to read, which queues this one.
        let mut reads = Vec::new();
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
        let ends = [0, 1].map(|k| PathEnd {
            inks: &inks[k],
            stop: stops[k],
            hold: fans[k].first,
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
                let holds = [0, 1].map(|k| if caps[k].is_some() { 0.0 } else { fans[k].first });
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
                let held = [(0, &start), (1, &end)].map(|(k, a)| match caps[k] {
                    None => fans[k].worded * (fans[k].first - own(k, a.normal)),
                    Some(_) => 0.0,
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
        let fanned = !line.fans.iter().all(|fan| fan.alone == 1.0);
        self.whole.set(id, shown, points, fanned, &mut work.unsettled);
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
        self.whole.set(id, Vec::new(), 0.0, false, &mut work.unsettled);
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
        for held in self.places.iter_mut().flatten() {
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

    /// The voices at `node` before any gives way (#453): each takes its place
    /// there, clear of what is at its node, of other nodes and of lines
    /// drawn whole, as if no voice were elsewhere ([`Self::lean`]), and is
    /// held there for those at other nodes to give way to, one drawn at an
    /// opacity of 0 left out. Cost: [`Self::lean`]'s.
    fn take_places(&mut self, tree: &Tree<DocElement>, node: NodeId, work: &mut PhaseWork) {
        let (leans, looked) = self.lean(tree, node, None);
        match looked {
            Some(rect) => self.looks.set(node, rect, NodeShape::Rectangle),
            None => self.looks.remove(node),
        }
        // The one mark of a line whose nodes nearly touch is at its start.
        let mark =
            |far: &FarState, k: usize| far.voices[k].as_ref().filter(|_| far.shared).map(Voice::covers);
        let mut places: Places = self
            .far_ends(node)
            .map(|(id, k, _, far)| ((id, k), (far.own_lean(k), mark(far, k).unwrap_or_default())))
            .collect();
        for leant in leans {
            places.insert((leant.id, leant.k), (leant.lean, leant.covers));
        }
        self.stand_in(0, places, work);
    }

    /// Have each of `places` be where that end's voice stands in `round`,
    /// and hold those shown for the voices at other nodes to give way to.
    /// O(what they cover).
    fn stand_in(&mut self, round: usize, places: Places, work: &mut PhaseWork) {
        let shown = |u: &ProjectedUnit| self.nodes.get(&u.node).is_some_and(|n| n.opacity > 0.0);
        for ((id, k), (lean, covers)) in places {
            let Some(unit) = self.units.get_mut(&id) else {
                continue;
            };
            let now = shown(unit).then(|| voice::around(&covers)).flatten();
            let Some(far) = unit.body.far_mut() else {
                continue;
            };
            let (stands, held) = (&mut far.rounds[round], &mut self.places[round][k]);
            stands.lean[k] = lean;
            let was = held.get(id).map(|(rect, _)| rect);
            if was == now && stands.places[k] == covers {
                continue;
            }
            stands.places[k] = covers;
            work.replaced.extend(was.into_iter().chain(now));
            match now {
                Some(rect) => held.set(id, rect, NodeShape::Rectangle),
                None => held.remove(id),
            }
        }
    }

    /// Add to `nodes` those whose voices looked at any of `rects` to see
    /// whether they give way in `round`, and where to ([`Self::gives`]).
    /// O(those, and the cells of `rects`).
    fn giving_near(&self, round: usize, rects: &[Rect], nodes: &mut BTreeSet<NodeId>) {
        for &rect in rects {
            self.gives[round].any_within(rect, |node| {
                nodes.insert(node);
                false
            });
        }
    }

    /// Which of the voices at `node` give way in `round` (#453): those whose
    /// place comes nearer than it may to that of one at another node that stays
    /// ([`voice::stays`]). One with more than [`voice::MOST_ELSEWHERE`] near
    /// it has no room to go to, and stays. A change is looked at again by
    /// the nodes near it. Cost: O(the places near each, up to that many).
    fn settle_ways(&mut self, node: NodeId, round: usize, pass: usize, work: &mut PhaseWork) {
        let largest = self.largest(node);
        let settled: Vec<(NodeId, usize, bool)> = (self.far_ends(node))
            .map(|(id, k, line, far)| {
                let covers = &far.rounds[round].places[k];
                let Some(around) = voice::around(covers).filter(|_| !far.shared) else {
                    return (id, k, false);
                };
                let air = voice_air(line);
                let own = (far.rounds[round].lean[k].stand.point, around, (id, k));
                let mut near = BTreeMap::new();
                let looked = self.looked_round(node, line, around);
                let full = self.any_elsewhere(node, round, looked, |end, place, other| {
                    near.insert(end, (place, &other.rounds[round]));
                    near.len() > voice::MOST_ELSEWHERE
                });
                let gives = !full
                    && near.into_iter().any(|(end, (place, other))| {
                        let stays = voice::stays(own, (other.lean[end.1].stand.point, place, end));
                        let gives = pass > 0 && other.settled[end.1][pass - 1];
                        !(stays || gives)
                            && voice::meet(covers, &other.places[end.1], air, voice::BEAT_AIR * largest)
                    });
                (id, k, gives)
            })
            .collect();
        for (id, k, gives) in settled {
            let Some(far) = self.units.get_mut(&id).and_then(|u| u.body.far_mut()) else {
                continue;
            };
            let settled = &mut far.rounds[round].settled[k][pass];
            if *settled != gives {
                *settled = gives;
                work.replaced
                    .extend(self.places[round][k].get(id).map(|(rect, _)| rect));
            }
        }
    }

    /// Where a voice of the far line `line` at `node`, whose place is
    /// `around`, looks for those elsewhere. O(the far lines at `node`).
    fn looked_round(&self, node: NodeId, line: &LineState, around: Rect) -> Rect {
        around.grown(voice_air(line).max(voice::BEAT_AIR * self.largest(node)))
    }

    /// The voices at `node` give way in `round` (#453): those that do
    /// ([`Self::settle_ways`]) go to another place ([`Self::lean`]), and the
    /// rest stay; so they stand in the next round, and after the last they
    /// are drawn so. Where more are near the places they try than
    /// [`voice::MOST_ELSEWHERE`], all stay. Cost: where one gives way,
    /// [`Self::lean`]'s.
    fn give_way(&mut self, tree: &Tree<DocElement>, node: NodeId, round: usize, work: &mut PhaseWork) {
        let ends = || self.far_ends(node).filter(|(.., far)| !far.shared);
        // In a fixed order: a box round several hangs on it in its last bits.
        let looked: BTreeMap<(NodeId, usize), Rect> = ends()
            .filter_map(|(id, k, line, far)| {
                let around = voice::around(&far.rounds[round].places[k])?;
                Some(((id, k), self.looked_round(node, line, around)))
            })
            .collect();
        let looked = looked.into_values().reduce(|a, b| a.union(&b));
        let giving: BTreeSet<(NodeId, usize)> = (ends().filter(|(_, k, _, far)| far.rounds[round].gives(*k)))
            .map(|(id, k, ..)| (id, k))
            .collect();
        let (leans, more) = if giving.is_empty() {
            Default::default()
        } else {
            self.lean(tree, node, Some((round, &giving)))
        };
        let mut places: Places = (self.far_ends(node))
            .map(|(id, k, _, far)| {
                let stands = &far.rounds[round];
                ((id, k), (stands.lean[k], stands.places[k].clone()))
            })
            .collect();
        places.extend((leans.into_iter()).map(|leant| ((leant.id, leant.k), (leant.lean, leant.covers))));
        match looked.into_iter().chain(more).reduce(|a, b| a.union(&b)) {
            Some(rect) => self.gives[round].set(node, rect, NodeShape::Rectangle),
            None => self.gives[round].remove(node),
        }
        if round + 1 < voice::ROUNDS {
            return self.stand_in(round + 1, places, work);
        }
        for ((id, k), (lean, _)) in places {
            if let Some(far) = self.units.get_mut(&id).and_then(|u| u.body.far_mut()) {
                if far.lean[k] != lean {
                    far.lean[k] = lean;
                    self.queue(work, Dependent::new(id, Stage::Ends));
                }
            }
        }
    }

    /// Whether `f` takes any place a voice at another node than `node` has in
    /// `round` ([`Round::places`](super::state::Round)) whose box meets
    /// `rect`: each with which end of which line it is, its box and what it
    /// covers, in no set order, and some more than once. The one mark of a
    /// line that nearly touches `node` is at `node` too, and is passed over.
    /// O(the cells of `rect`, and those places).
    fn any_elsewhere<'a>(
        &'a self,
        node: NodeId,
        round: usize,
        rect: Rect,
        mut f: impl FnMut((NodeId, usize), Rect, &'a FarState) -> bool,
    ) -> bool {
        self.places[round].iter().enumerate().any(|(k, held)| {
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
    /// of its trail lies on a glyph of or, for a line of a fan, anywhere on
    /// (B74.7): a trail crosses a line on its own between its glyphs. Those
    /// lines are laid by nothing leaned here. A beat behind another node
    /// counts like one on another voice: the name would stand without its
    /// trail.
    ///
    /// Where `giving` is `None`, every voice at the node looks, for none
    /// elsewhere. Else it holds a round and those that give way in it to one
    /// elsewhere (#453): the others keep the places they stand in
    /// ([`Round::places`](super::state::Round)), and each of these looks
    /// again, for what lies as said above and for the places of the voices
    /// at other nodes that stay, its beats and its texts alike. A line its
    /// trail crosses anywhere then counts as much as those do, so it goes
    /// further rather than through a fan. As the weakest wish, it keeps
    /// clear of the places given up too, which those that gave them up may
    /// come back by. Where there are too many of those near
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
    fn lean(
        &self,
        tree: &Tree<DocElement>,
        node: NodeId,
        giving: Option<(usize, &BTreeSet<(NodeId, usize)>)>,
    ) -> (Vec<Leant>, Option<Rect>) {
        let (Some(own), Some(rim)) = (self.reach(node), self.rim(node)) else {
            return (Vec::new(), None);
        };
        let shape = self.nodes.get(&node).map(|n| geometry::node_shape(n.shape));
        let filed = filed(tree, self.far_ends(node).map(|(id, ..)| id));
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
            aside.then_with(|| (filed.get(&a.1), a.2).cmp(&(filed.get(&b.1), b.2)))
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
        if let Some((round, giving)) = giving {
            let gives =
                |(_, id, k, ..): &(f32, NodeId, usize, &LineState, &FarState)| giving.contains(&(*id, *k));
            for (_, _, k, line, far) in ends.iter().filter(|end| !gives(end)) {
                taken.add_voice(&far.rounds[round].places[*k], voice::BEAT_AIR * line_points(line));
            }
            ends.retain(gives);
        }
        // The places of the voices elsewhere that stay, and of those that
        // give way themselves.
        let mut elsewhere =
            giving.map(|(round, _)| (round, [false, true].map(|_| voice::Elsewhere::new(largest))));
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
            // A beat behind another node: its name would stand alone.
            let hidden = |c: &&voice::Cover| {
                let near = c.rect.grown(gap);
                !c.text && {
                    look(&near);
                    self.regions.any_within(near, |n| n != node)
                }
            };
            // How it stands to the lines drawn whole, and what asking
            // costs: for each text, two [`voice::TEXT_MET`] where a line
            // runs through it, one where one only comes nearer than
            // [`voice::LINE_AIR`]; and one for each beat over a glyph of a
            // line on its own, where others pass between them (#450), or on
            // a line of a fan (B74.7), or, where it gives way, on any. A
            // text lies in what was looked at above.
            let struck = |covers: &[voice::Cover]| {
                covers.iter().fold((0, 0), |(struck, held), text| {
                    if !text.text {
                        let near = text.rect.grown(0.5 * gap);
                        look(&near);
                        let (crossed, more) = if giving.is_some() {
                            self.whole.through(near)
                        } else {
                            self.whole.over(text.rect, 0.5 * gap)
                        };
                        return (struck + usize::from(crossed), held + more);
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
                        hits += against(&covers) + covers.iter().filter(hidden).count();
                    }
                    let near = voice::around(&covers).map(|r| r.grown(air.max(voice::BEAT_AIR * largest)));
                    if let (Some((round, elsewhere)), Some(near), true) = (&mut elsewhere, near, hits < stop)
                    {
                        look(&near);
                        let full = self.any_elsewhere(node, *round, near, |end, _, far| {
                            let stands = &far.rounds[*round];
                            !elsewhere[usize::from(stands.gives(end.1))].hold(end, &stands.places[end.1])
                        });
                        if full {
                            return (Vec::new(), looked.get());
                        }
                        let [(met, more), (gone, other)] = [0, 1].map(|i| elsewhere[i].hits(&covers, air));
                        vacated = gone;
                        hits += met;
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
                        let (crossed, held) = struck(&covers);
                        if giving.is_some() {
                            (hits, lines) = (hits + crossed, vacated);
                        } else {
                            lines = crossed;
                        }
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

/// How the voices at some ends of far lines leave their nodes, and what they
/// cover so.
type Places = BTreeMap<(NodeId, usize), (Lean, Vec<voice::Cover>)>;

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
    let (start, end) = (&start.placed(&fans[0]), &end.placed(&fans[1]));
    if straight {
        return (vec![Curve::Line(start.point, end.point)], Vec::new());
    }
    let turns = match via.is_empty() {
        true => [
            answered(start, end, fans),
            answered(end, start, [fans[1], fans[0]]),
        ],
        false => fans.map(|fan| fan.turn),
    };
    let ways = [turned(start, turns[0]), turned(end, turns[1])];
    if let Some(([a, b], middle, room)) = band_middle(start, end, fans) {
        let ends = [0, 1].map(|k| geometry::Departs {
            off: [a, b][k].off,
            way: ways[k],
            hold: fans[k].hold,
        });
        let opens = fans.map(|fan| fan.band.and_then(|band| band.open));
        if let Some(weave) = a.weave {
            let mut ends = ends.map(|end| (end.way, end.hold));
            // Every line of the band is woven from the one node to the other.
            if start.ident < end.ident {
                let way = weave.curves(&middle, ends, room.air);
                return geometry::opened(way, &middle, opens, None);
            }
            ends.reverse();
            let (curves, openings) = weave.curves(&geometry::run_back(&middle, &[]).0, ends, room.air);
            let way = geometry::run_back(&curves, &openings);
            return geometry::opened(way, &middle, opens, None);
        }
        let [least, most] = a.aside;
        let aside = least + (most - least) * room.air;
        let aside = if start.ident > end.ident { -aside } else { aside };
        let way = (geometry::path_beside(&middle, aside, ends, a.arches), Vec::new());
        return geometry::opened(way, &middle, opens, Some(room.air));
    }
    let (start, end) = (&start.with_cap(), &end.with_cap());
    let curves = geometry::path_through(
        (start.point, ways[0], start.lead + fans[0].hold),
        (end.point, ways[1], end.lead + fans[1].hold),
        via,
        fans[0].handles.min(fans[1].handles),
        Sides::of(start.normal, end.normal)
            .short([fans[0].short, fans[1].short])
            .arching(fans[0].reach.min(fans[1].reach)),
    );
    (curves, Vec::new())
}

/// The turn a path leaves `here` in, `fans` its fan's there and at its other
/// end `there`: where it is alone on a side that faces the other, no less than
/// the answer to the turn it leaves the other in ([`geometry::answer`]), but
/// for one that leaves it among lines of words, whose letters it would meet.
/// As far as either is so, where not every path there is as opaque.
fn answered(here: &Attach, there: &Attach, fans: [Fanned; 2]) -> f32 {
    let [own, other] = fans;
    let share = own.alone * (1.0 - other.worded);
    if share <= 0.0 || !matches!(Sides::of(here.normal, there.normal), Sides::Facing(..)) {
        return own.turn;
    }
    let to = there.point - here.point;
    // What it answers from is the turn it has alone, not the mixed one: the
    // answer to a turn that only a line beside it asks for can be far off.
    let lean = own.lean / own.alone;
    let answer = geometry::answer(lean, other.turn, to.dot(here.normal), here.normal.perp_dot(to));
    own.turn - share * lean + share * answer
}

/// The way out of a node where a path attaches, `turn` from the normal.
fn turned(attach: &Attach, turn: f32) -> Vec2 {
    Vec2::from_angle(turn).rotate(attach.normal)
}

/// The middle of the band a line is in, from the line's start to its end,
/// what each end of the line says of it, and the room it has; `None` for a line
/// in none.
fn band_middle(
    start: &Attach,
    end: &Attach,
    fans: [Fanned; 2],
) -> Option<([Banded; 2], Vec<Curve>, geometry::Room)> {
    let (a, b) = (fans[0].band?, fans[1].band?);
    let a = Banded {
        arches: a.arches.min(b.arches),
        ..a
    };
    // One that arches does not draw in for the line beneath it, nor lower its
    // arch: it stands clear of the nodes it passes only as it is.
    let room = a.room.least(b.room).opened(a.arches);
    let room = geometry::Room {
        // Its lines cross in small eyes, or they would swing down to those nodes.
        air: room.air * a.weave.map_or(1.0, |_| 1.0 - a.arches),
        ..room
    };
    let bend = a.weave.map_or(1.0, |_| {
        // A band that arches does so as high as one line alone.
        geometry::WOVEN_BEND + (1.0 - geometry::WOVEN_BEND) * a.arches
    });
    // As far as the lines beside it are not drawn, its own way alone.
    let own = 1.0 - a.share.min(b.share);
    let way = |k: usize, band: Banded, here: &Attach, there: &Attach| {
        let alone = answered(here, there, [fans[k], fans[1 - k]]);
        // Alone it leaves as its cap has it.
        let lead = here.with_cap().lead + fans[k].hold;
        (
            here.point - band.off,
            turned(here, band.turn + own * (alone - band.turn)),
            band.lead + own * (lead - band.lead),
        )
    };
    let (handles, alone) = (room.handles * bend, fans[0].handles.min(fans[1].handles));
    let middle = geometry::path_through(
        way(0, a, start, end),
        way(1, b, end, start),
        &[],
        handles + own * (alone - handles),
        Sides::of(start.normal, end.normal)
            .short(fans.map(|fan| own * fan.short))
            .arching(fans[0].reach.min(fans[1].reach)),
    );
    Some(([a, b], middle, room))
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
    let (start, end) = (&start.placed(&fans[0]), &end.placed(&fans[1]));
    let ([band, _], middle, room) = band_middle(start, end, fans)?;
    let forth = start.ident < end.ident;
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
    // Each parts the others as far as its line is drawn.
    let levels = Levels::of(free.iter().map(|(tag, _)| tag.opacity));
    let parted = |(at, share): (usize, f32)| {
        let held = |tag: &Tag| levels.holds(at, tag.opacity);
        let before = free[..own].iter().filter(|(tag, _)| held(tag)).count();
        let labels: Vec<_> = (free.iter().filter(|(tag, _)| held(tag)))
            .map(|(tag, beside)| {
                (
                    tag.aside[0] + (tag.aside[1] - tag.aside[0]) * room.air + beside,
                    tag.size,
                )
            })
            .collect();
        let apart = geometry::labels_apart(&middle, &labels);
        share * (before as f32 - 0.5 * (labels.len() - 1) as f32) * apart
    };
    let along: f32 = (levels.parts(free[own].0.opacity).into_iter()).map(parted).sum();
    let length = geometry::path_length(curves);
    (along != 0.0 && length > 0.0).then(|| 0.5 + if forth { along } else { -along } / length)
}

/// The sides beside `side`: the one before it clockwise, and the one after.
fn beside(side: Anchor) -> [Anchor; 2] {
    match side {
        Anchor::Top => [Anchor::Left, Anchor::Right],
        Anchor::Right => [Anchor::Top, Anchor::Bottom],
        Anchor::Bottom => [Anchor::Right, Anchor::Left],
        _ => [Anchor::Bottom, Anchor::Top],
    }
}

/// One path's end at a junction, as [`Projector::refan`] reads it: the
/// path, which of its ends it is, how that and its other end leave their
/// nodes, its control points, whether it is straight, how often it is to
/// cross the lines beside it, and where the map's file has it.
type FanEnd = (NodeId, usize, Attach, Attach, Vec<Vec2>, bool, u8, Filed);

/// How a path's end leaves its junction, and the labels of the band it is in
/// there.
type Ending = (Fanned, Arc<[Tag]>);

/// Where a map's file has a line: the node that holds it, and the line's
/// place among the lines there. What the order of lines that nothing else
/// tells apart is read from: a [`NodeId`] hangs on the edits since the map was
/// opened, and after a save and a load they would stand otherwise (#453).
type Filed = (NodeIdent, usize);

/// How a path arches of which `past` is asked, as it leaves its end `end` `here`
/// for `there`, its `turn` its straight way's alone. O(1).
fn arch_of(past: geometry::Past, end: usize, [here, there]: [&Attach; 2]) -> geometry::Arch {
    let way = there.point - here.point;
    let (turn, lead) = (geometry::turn_to(here.normal, way), here.lead.min(there.lead));
    geometry::Arch::new(past, if end == 0 { way } else { -way }, end, turn, lead)
}

/// A path that leaves a side, as [`Projector::hold_aside`] and
/// [`Projector::nest`] see it.
struct Way {
    /// The path.
    id: NodeId,
    /// Which of its ends stands on the side.
    k: usize,
    /// Its ends, from its start to its end.
    ends: [Vec2; 2],
    /// From its end on the side to the other.
    way: Vec2,
    /// How far it is to arch, as both its ends say.
    past: geometry::Past,
    /// Its end on the side, and its other end.
    here: Attach,
    there: Attach,
    /// The reach of the node it goes to.
    to: Rect,
    /// Whether it is one that arches past a node in its way: one between two
    /// sides that face each other, with no control points of its own, and not
    /// straight.
    goes: bool,
    /// How much higher its band's outermost line arches ([`half_bands`]).
    half: f32,
}

impl Way {
    /// How long its straight way is, in [`sixteenths`]: the same from both its
    /// ends.
    fn long(&self) -> i64 {
        sixteenths(self.way.length())
    }

    /// Which comes first from the shortest up. Of two as long, the one that
    /// goes further down from where it starts comes last, and of two that go as
    /// far down the one that goes further left: the last has the strongest say
    /// in the half that a longer one takes, which is then over a row and to the
    /// right of a column, as where nothing holds it. Where they end on the
    /// canvas would hang on where the branch stands, and a [`NodeId`] alone on
    /// the edits since the map was opened. O(1).
    fn by_length(&self, other: &Way) -> Ordering {
        let [one, two] = [self, other].map(|way| way.way.to_array().map(sixteenths));
        (self.long().cmp(&other.long()))
            .then(one[1].cmp(&two[1]))
            .then(two[0].cmp(&one[0]))
            .then(self.id.cmp(&other.id))
    }

    /// How it arches where `past` is asked of it ([`arch_of`]).
    fn arch(&self, past: geometry::Past) -> geometry::Arch {
        arch_of(past, self.k, [&self.here, &self.there])
    }
}

/// `length` in whole sixteenths of a unit, in which lengths are compared: two
/// that are laid out as long differ by a rounding, which changes as a branch is
/// moved. Whole steps keep the order transitive.
fn sixteenths(length: f32) -> i64 {
    (length * 16.0).round() as i64
}

/// Where the map's file has each of `lines`. The lines at one node that are
/// not in `lines` are counted only as far as the last that is. O(the lines of
/// each node that holds more than one of them).
fn filed(tree: &Tree<DocElement>, lines: impl Iterator<Item = NodeId>) -> FxHashMap<NodeId, Filed> {
    let mut held: BTreeMap<NodeId, usize> = BTreeMap::new();
    let mut filed = FxHashMap::default();
    for line in lines {
        let Some(node) = tree.node(line).and_then(|at| at.parent()) else {
            continue;
        };
        if filed.insert(line, (ident(tree, node), 0)).is_none() {
            *held.entry(node).or_default() += 1;
        }
    }
    for (node, count) in held.into_iter().filter(|held| held.1 > 1) {
        let mut left = count;
        for (at, unit) in units_in_order(tree, node).enumerate() {
            if let Some(filed) = filed.get_mut(&unit) {
                filed.1 = at;
                left -= 1;
            }
            if left == 0 {
                break;
            }
        }
    }
    filed
}

/// The ident of the node `id`. O(1).
fn ident(tree: &Tree<DocElement>, id: NodeId) -> NodeIdent {
    match element(tree, id) {
        Some(DocElement::Node(node)) => node.ident,
        _ => NodeIdent::UNASSIGNED,
    }
}

/// The lines of one side of a node that go to one side of one other (#438).
struct BandAt {
    /// The other node, and its side ([`far_side`]).
    far: (NodeIdent, u8),
    /// Each line in it, by where the file has it, and how far beside the
    /// band's middle it runs ([`Banded::aside`]): with the least air between
    /// them, and with all.
    lines: Vec<(NodeId, Filed, [f32; 2])>,
    /// How far the middle runs straight from either end: the furthest any
    /// of its lines alone would.
    lead: f32,
    /// The weave of its first line, where its lines cross (#443).
    woven: Option<geometry::Weave>,
    /// Whether it opens here for the caps of its lines (V1-B49.5): where one
    /// needs more room beside its neighbor than the band has between them.
    /// Lines that run further apart come together at the node, and the fan
    /// makes room for a cap there as for any other glyph.
    opens: bool,
}

impl BandAt {
    /// Whether its lines reach the one node in the other order than they
    /// leave the other in.
    fn turns(&self) -> bool {
        self.woven.is_some_and(|w| w.crossings % 2 == 1)
    }

    /// How the path `m`, one of the band's, is woven. O(log lines).
    fn weave(&self, m: &FanEnd) -> Option<geometry::Weave> {
        let line = self.lines.binary_search_by(|l| l.1.cmp(&m.7)).ok()?;
        self.woven.map(|weave| geometry::Weave { line, ..weave })
    }

    /// Where `line` runs, if it is one of the band's: a line between the
    /// same two sides with control points of its own is not. O(log lines).
    fn aside(&self, line: Filed) -> Option<[f32; 2]> {
        let at = self.lines.binary_search_by(|l| l.1.cmp(&line)).ok()?;
        Some(self.lines[at].2)
    }
}

/// Which of `bands` the path `m` is in, and where it runs in it; `None` for
/// one in none. O(log bands + log lines).
fn in_band(bands: &[BandAt], m: &FanEnd) -> Option<(usize, [f32; 2])> {
    let b = bands.binary_search_by_key(&far_side(&m.3), |b| b.far).ok()?;
    Some((b, bands[b].aside(m.7)?))
}

/// How far apart the centers of the first glyphs of two lines stand that
/// leave a side beside each other, `turn` from its normal, so that they keep
/// their gap: of a cap, where the line has one.
fn room_beside(a: &Attach, b: &Attach, turn: f32) -> f32 {
    let [(gap, a), (beside, b)] = [a.beside(turn), b.beside(turn)];
    gap.max(beside) + 0.5 * (a + b)
}

/// How near to the first crossing of a band's lines their caps are held out
/// for the sake of one level, as a share of the way there from the node.
const CAPS_BEFORE: f32 = 0.6;

/// How the `lines` of a band open at an end where one of them has a cap
/// (ruling V1-B49.5), in the order they leave it in, each with how far beside
/// the band's middle it runs, seen from this node, with the least air and
/// with all of it: each two neighbors as far apart as their first glyphs
/// need across the way the band leaves in, `turn` from the side's normal,
/// and no further; the lines sharing what that moves them, unless they are
/// `woven`, whose places here are about the middle. `hold` is how far the
/// other paths at the node hold them out. None for a band without a cap
/// here. O(lines); two allocations.
fn opened_for_caps(
    lines: &[(&Attach, [f32; 2])],
    woven: bool,
    turn: f32,
    hold: f32,
) -> Vec<geometry::Opening> {
    // As far out as a cap is looked for, where it keeps its gap from a frame:
    // its far edge, and a neighbor leaves its place beside it there. A woven
    // line with a cap bends from the cap's center on, where that stands, as it
    // goes to cross the others, and so does one with no cap beside it.
    let along = turn + std::f32::consts::FRAC_PI_2;
    let depths = lines.iter().filter_map(|(end, _)| {
        end.cap?;
        let (gap, deep) = end.beside(along);
        Some([hold.max(gap + 0.5 * deep), 0.5 * deep])
    });
    let Some([at, past]) = depths.reduce(|a, b| [0, 1].map(|k| a[k].max(b[k]))) else {
        return Vec::new();
    };
    let mut places = vec![[0.0_f32; 2]];
    for two in lines.windows(2) {
        let last = places[places.len() - 1];
        // Side by side they come no nearer than the band has them.
        let apart = |air: usize| if woven { 0.0 } else { two[1].1[air] - two[0].1[air] };
        places.push([0, 1].map(|air| last[air] + room_beside(two[0].0, two[1].0, turn).max(apart(air))));
    }
    let over = [0, 1].map(|air| {
        let moved = (places.iter().zip(lines))
            .map(|(place, (_, own))| place[air] - if woven { 0.0 } else { own[air] });
        let (least, most) = moved.fold((f32::INFINITY, f32::NEG_INFINITY), |(least, most), by| {
            (least.min(by), most.max(by))
        });
        for place in &mut places {
            place[air] -= 0.5 * (least + most);
        }
        0.5 * (most - least)
    });
    let capped = |k: usize| lines.get(k).is_some_and(|(line, _)| line.cap.is_some());
    let beside = |k: usize| capped(k + 1) || k.checked_sub(1).is_some_and(capped);
    let open = |(k, &aside): (usize, &[f32; 2])| geometry::Opening {
        aside,
        at: if woven && (capped(k) || !beside(k)) {
            at
        } else {
            at + past
        },
        over,
    };
    places.iter().enumerate().map(open).collect()
}

/// The node and the side a line ends at, to sort by.
fn far_side(far: &Attach) -> (NodeIdent, u8) {
    (far.ident, far.side as u8)
}

/// How much air lies between two neighbors of a band (#438), in heights of
/// the taller one's glyphs.
const BAND_AIR: f32 = 2.0;

/// How much of it is left, in the same heights, where other paths leave the
/// band no more room ([`geometry::band_room`]): its lines are still told
/// apart.
const LEAST_BAND_AIR: f32 = 0.5;

/// How much further up the middle of a band that arches stands than half the
/// band is wide, in the steps between its lines: its innermost line leaves
/// flatter than one alone, and so passes the corner of a node beneath it lower.
const INNERMOST: f32 = 0.05;

/// How much further up yet, in the same steps, where its lines braid along the
/// arch: they swing in over its flanks too, where they pass such corners.
const BRAIDED: f32 = 0.15;

/// How much higher than a line alone the middle of its band arches, for the
/// innermost to stand as clear as that one, for each of the paths `ways` that
/// leave one side, each its two ends, how far it is drawn, 0 for one that no
/// band takes, and how often it is to cross those beside it: with all the air
/// that [`bands_of`] leaves them, or the least that [`geometry::Weave`] does, and
/// as far as the others are drawn. A band that opens for its caps is as wide as
/// they ask, and stands higher yet by what it opens, and one that braids by
/// [`BRAIDED`]. O(the paths, log them).
fn half_bands(ways: impl Iterator<Item = ([Attach; 2], f32, u8)> + Clone) -> Vec<f32> {
    /// What the lines of one band come to.
    #[derive(Default)]
    struct Band {
        /// How far they are drawn, all together.
        all: f32,
        of: usize,
        /// The widest step between two.
        wide: f32,
        /// The widest that a cap of theirs takes, where they open for it.
        caps: f32,
        /// The tallest line.
        unit: f32,
        /// The most crossings that one asks for.
        crossings: u8,
    }
    let mut bands: BTreeMap<_, Band> = BTreeMap::new();
    for ([here, there], drawn, crossings) in ways.clone().filter(|way| way.1 > 0.0) {
        let band = bands.entry(far_side(&there)).or_default();
        let clear = here.clear.max(there.clear);
        band.all += drawn;
        band.of += 1;
        band.wide = band.wide.max(clear).max((1.0 + BAND_AIR) * here.tall);
        for end in [here, there].iter().filter(|end| end.cap.is_some()) {
            band.caps = band.caps.max(room_beside(end, end, 0.0));
        }
        band.unit = band.unit.max(clear).max(here.tall);
        band.crossings = band.crossings.max(crossings);
    }
    ways.map(|([here, there], drawn, _)| {
        let Some(band) = bands.get(&far_side(&there)) else {
            return 0.0;
        };
        let weave = geometry::Weave {
            line: 0,
            of: band.of,
            crossings: usize::from(band.crossings),
            unit: band.unit,
            strands: Default::default(),
        };
        let others = (band.all - drawn).max(0.0);
        let wide = band.wide.max(band.caps);
        let points = [here.point, there.point];
        let within = match weave.fitting(points) {
            Some(weave) => others.min(1.0) * (weave.swings(points[0].distance(points[1])) + BRAIDED * wide),
            None => 0.5 * others * wide,
        };
        // Lines held apart for their caps come back over the corners beneath.
        within + others * (INNERMOST * wide + (wide - band.wide))
    })
    .collect()
}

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
    lines.sort_by_key(|m| (far_side(&m.3), m.7));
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
            let tight = |(two, at): (&[&FanEnd], &[[f32; 2]])| {
                let (a, b) = (&two[0].2, &two[1].2);
                let capped = a.cap.is_some() || b.cap.is_some();
                capped && (woven.is_some() || room_beside(a, b, 0.0) > at[1][1] - at[0][1])
            };
            let opens = band.windows(2).zip(at.windows(2)).any(tight);
            let middle = at[at.len() - 1].map(|at| 0.5 * (at + 0.5 * (last.2.tall - first.2.tall)));
            BandAt {
                far: far_side(&first.3),
                lines: band
                    .iter()
                    .zip(at)
                    .map(|(m, [least, most])| (m.0, m.7, [least - middle[0], most - middle[1]]))
                    .collect(),
                lead: band.iter().map(|m| m.2.lead).fold(0.0, f32::max),
                woven,
                opens,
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
