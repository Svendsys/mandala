// SPDX-License-Identifier: MPL-2.0

//! Projection: the document into glyph layers, **forward only, with work
//! proportional to what changed** (design §12, V1-B7 #241).
//!
//! The [`Projector`](crate::projection::Projector) turns a
//! [`Document`](crate::document::ids::Document) into five [`GlyphLayers`](crate::projection::GlyphLayers)
//! — sections, frames, connections, labels and portals; there is no fill
//! layer (D12, ruling B7.1) — each mirroring the visible nodes as nested
//! `Void` groups that hold the nodes' `GlyphRun`s. It projects everything
//! once at load ([`Projector::project_full`](crate::projection::Projector::project_full)), then consumes the
//! document's change feed ([`Projector::update`](crate::projection::Projector::update)) and re-projects exactly
//! what the changes touched and whatever **read** something they touched,
//! updating the layers in place through journaled glyph mutations.
//!
//! # What is projected, and what is kept
//!
//! A **unit** is a document element that draws glyph elements of its
//! own: a section (one box run), a frame's ring (one path run), a
//! connector or a line link (its body and caps in the connections layer,
//! its label in the labels layer), a portal link (each end's marker and
//! label in the portals layer). A node draws through its units and holds
//! the facts they read: its palette binding, carried down the walk from
//! its parent's (ruling R16 on #282), its effective opacity, its zoom
//! window, its drawn rectangle and outline. Every resolved value, shaped
//! run and placement is kept as projection state; a flow is shaped again
//! only when the text and styles it was shaped from — its shape key —
//! changed, and a placement equal to the last one reuses its `Arc`s, so
//! an unchanged run is written nothing.
//!
//! # Captured dependencies
//!
//! Every read of another element's state goes through a recorder: the
//! resolvers report what they read ([`crate::document::resolve`]), and
//! the projector reports what it read of its own derived state —
//! another node's geometry, visibility or opacity, an inner ring's line
//! height ([`ProjectionInput`](crate::projection::ProjectionInput)). Those records are the
//! dependency index; nothing is listed by hand. A record says which
//! stage of which unit read the input
//! ([`Stage`](crate::projection::Stage)), so a change that touches only
//! geometry — a drag — reaches only placement: nothing is resolved or
//! shaped again.
//!
//! # An update
//!
//! 1. **Structure.** Nodes that left, or stopped being visible
//!    (`hidden`, a `folded` ancestor), lose their groups in every layer;
//!    nodes that became visible are projected, subtree and all; a node
//!    whose parent changed has its groups moved. Units are created and
//!    dropped as their elements come and go.
//! 2. **Seeds.** The record's input kinds and rearranged rows (ruling
//!    B7.2) mark their readers; each touched element's own projection is
//!    marked.
//! 3. **Phase A:** nodes carry their inherited facts down, top-down;
//!    sections resolve and shape; nodes measure. **Phase B:** sections
//!    and rings place. **Phase C:** connectors and links resolve, and
//!    each connector and line link finds where it leaves its two nodes —
//!    every one of them before any is laid, since the paths that leave
//!    one side of a node are fanned together (#296); then connectors,
//!    links, labels and portal ends are laid. **Phase D:** the nodes
//!    whose reach moved find the paths behind them, and each path laid or
//!    found leaves out the glyphs a node it does not end at hides (#332)
//!    and the glyphs within its gap of its own drawn label (#340). A
//!    piece of work runs at most once per phase.
//! 4. **Emit.** Every run whose new data differs from what the projector
//!    last wrote — its own state, never the live element, which overlays
//!    may have written (#241 amendment 2) — is set, inserted, removed or
//!    moved, journaled per layer: the [`LayerChanges`](crate::projection::LayerChanges).
//!
//! The camera is not an input: panning and zooming never call the
//! projector, and zoom windows are evaluated by the renderer (§12.4). No
//! string is parsed and no layer is diffed or hashed whole.
//!
//! `format/projection.md` spells where each element is drawn.

/// Nodes hide the paths behind them (#332).
mod behind;
/// The geometry rules: drawn rectangles, anchors, curves, labels, portal
/// ends.
pub(crate) mod geometry;
/// The node bodies' hit index and the hit test.
mod hit;
/// The dependency index and what it is keyed by.
mod input;
/// The five layers, and one update's journals of them.
mod layers;
/// A glyph-layer presentation's body as run mutations (#251).
mod presentation;
/// The projector's shaping cache: one shaping per key (#304, ruling B7.4).
mod shapes;
/// The stages of a node's and a unit's projection.
mod stages;
/// What the projector keeps per projected element.
mod state;
/// The structural step: what is visible, and what is a unit.
mod structure;
/// What a line too long to follow draws at each end (#421).
mod voice;
/// Writing the layers.
mod write;

/// [`layers_equivalent`](equivalent::layers_equivalent): the oracle's
/// comparison of two sets of layers.
pub mod equivalent;

/// Test bodies exposed via `pub mod tests` so `benches/test_bench.rs`
/// can reuse the `do_*()` functions as micro-benchmarks (§B8).
/// `#[allow(clippy::unwrap_used)]` because this is a tests tree (§T2.2).
#[allow(clippy::unwrap_used)]
pub mod tests;

pub use hit::Hit;
pub use input::{installed_family, Dependent, ProjectionInput, Stage};
pub use layers::{GlyphLayers, Layer, LayerChanges, CHILD_GROUP_CHANNEL, RUN_CHANNEL};
pub use presentation::glyph_mutations;

use std::sync::Arc;

use glam::Vec2;
use rustc_hash::FxHashMap;

use crate::arena::NodeId;
use crate::document::ids::Document;
use crate::document::writer::feed::ChangeRecord;
use crate::flow::{Curve, Rect, ShapedBox};
use crate::font::fonts::FontSystemLease;
use crate::gfx_structs::run::GlyphRunData;
use crate::projection::hit::BodyIndex;
use crate::projection::input::DepIndex;
use crate::projection::layers::LayerBuilders;
use crate::projection::stages::PhaseWork;
use crate::projection::state::{NodeState, Owner, ProjectedUnit, UnitBody};

/// How many times what the last update moved — at least eight — the
/// projector's set of moved elements may hold room for before an update
/// replaces it rather than clear it in place
/// ([`Projector::geometry_moved`]): a clear writes every slot of the table,
/// so a set grown by one large edit would make every small edit after it
/// cost that edit's size.
const MOVED_SLACK: usize = 4;

/// The projector: the projection state of one document and its glyph
/// layers. See the [module docs](crate::projection).
#[derive(Default)]
pub struct Projector {
    /// Every visible node's state.
    pub(crate) nodes: FxHashMap<NodeId, NodeState>,
    /// Every unit of a visible node.
    pub(crate) units: FxHashMap<NodeId, ProjectedUnit>,
    /// The reverse map: each glyph element of each layer, and whose it is.
    pub(crate) owners: FxHashMap<(Layer, NodeId), Owner>,
    /// The dependency index.
    pub(crate) deps: DepIndex,
    /// The visible nodes' bodies, for the hit test.
    pub(crate) bodies: BodyIndex,
    /// The visible nodes' regions — the box round each one's text, and the
    /// box round its rings' inks by its outline (`Projector::region`):
    /// what hides a path's glyphs and its label (#332).
    pub(crate) regions: behind::Regions,
    /// Where each drawn connector's and line link's glyphs and label are:
    /// what a node's region finds the paths it hides by (#332).
    pub(crate) path_cells: behind::PathCells,
    /// Each label a unit projects, and that unit: what
    /// [`Projector::label_pos`] reads.
    pub(crate) label_hosts: FxHashMap<NodeId, NodeId>,
    /// Each junction — a node's side, or a node's portal ends — and the
    /// drawn paths with an end in it (#296): what is fanned together. A
    /// set, so a path joins and leaves in O(1); `refan` orders the
    /// members itself, with a total tie-break on their ids.
    pub(crate) junctions: FxHashMap<state::JunctionKey, rustc_hash::FxHashSet<NodeId>>,
    /// One shaping per key, for every unit whose key is equal
    /// ([`shapes`]).
    pub(crate) shapes: shapes::ShapeCache,
    /// The elements whose drawn geometry the last update may have moved
    /// ([`Projector::geometry_moved`]): each element phase D found again —
    /// a node, a section or a ring whose geometry or reach was marked, a
    /// node a section of which was placed elsewhere or dropped
    /// (`PhaseWork::note_region`) — and each path laid or hidden again
    /// (`behind::hide`). Emptied at the start of every update, and kept
    /// proportional to it: the load's set, which holds the whole map, is
    /// dropped at the end of [`Projector::project_full`], and a set grown
    /// far past what the last update moved is replaced rather than cleared
    /// in place, since clearing a table costs its capacity
    /// ([`MOVED_SLACK`]).
    pub(crate) moved: rustc_hash::FxHashSet<NodeId>,
    /// Every piece of work the last call ran, in order: what the tests of
    /// the dependency index read. Test builds only: the product keeps no
    /// log of its work.
    #[cfg(test)]
    pub(crate) ran: Vec<Dependent>,
    /// Each ring whose shaping key the last call built: a ring shaped
    /// again with its key unchanged builds none. Test builds only.
    #[cfg(test)]
    pub(crate) key_builds: Vec<NodeId>,
}

impl Projector {
    /// Project all of `doc` into `layers`, which are replaced by fresh
    /// ones: what loading does, and what the oracle compares updates
    /// against. Nothing else projects everything.
    ///
    /// Cost: one walk of the visible document, every flow shaped and
    /// placed once; the layers are written in pre-order, each element
    /// appended where it goes. The font lock is taken through `fonts`
    /// when the first flow is shaped.
    pub fn project_full(doc: &Document, layers: &mut GlyphLayers, fonts: &mut FontSystemLease) -> Projector {
        *layers = GlyphLayers::new();
        let mut projector = Projector::default();
        let mut work = PhaseWork::default();
        projector.project_roots(doc.tree(), &mut work);
        projector.run_phases(doc, &mut work, fonts);
        projector.write_full(doc.tree(), layers);
        // The load moved everything: nothing reads that, and a set the size
        // of the map would cost every update that clears it.
        projector.moved = Default::default();
        #[cfg(test)]
        {
            projector.ran = work.ran;
        }
        projector
    }

    /// Bring the projection up to date with `doc` after `changes`, the
    /// records the document's feed gave since the last call
    /// ([`Document::take_changes`]), and return what changed in each
    /// layer. See the [module docs](crate::projection) for the steps.
    ///
    /// `fonts` takes the font lock only when something must be shaped or
    /// placed again: an update that only re-places box flows, or changes
    /// nothing drawn, never takes it.
    ///
    /// Cost: proportional to the changes and to what read what they
    /// touched — never a walk of the document or of a layer.
    pub fn update(
        &mut self,
        doc: &Document,
        changes: &[ChangeRecord],
        layers: &mut GlyphLayers,
        fonts: &mut FontSystemLease,
    ) -> LayerChanges {
        self.update_faces(doc, changes, &[], layers, fonts)
    }

    /// [`Self::update`], when the font system has also gained or lost
    /// faces of the installed `families` since the last call — what a
    /// rescan answers with (#329, #402): every unit whose text resolved to
    /// draw in one of them, and every unit with text looked for in every
    /// face held — a character neither the faces its spans name nor the
    /// fallback list holds — is resolved and shaped again in the faces held
    /// now, though its shape key did not change, in the same pass as
    /// `changes`, and nothing else is. Found through the dependency index
    /// ([`ProjectionInput::InstalledFamily`], [`ProjectionInput::LastPass`]),
    /// never by a walk. No families, no such unit.
    ///
    /// Cost: [`Self::update`]'s, and those units resolved, shaped and
    /// placed again.
    pub fn update_faces(
        &mut self,
        doc: &Document,
        changes: &[ChangeRecord],
        families: &[&str],
        layers: &mut GlyphLayers,
        fonts: &mut FontSystemLease,
    ) -> LayerChanges {
        let mut work = PhaseWork::default();
        let mut out = LayerBuilders::new();
        let tree = doc.tree();
        if self.moved.capacity() > MOVED_SLACK * self.moved.len().max(8) {
            self.moved = Default::default();
        } else {
            self.moved.clear();
        }
        #[cfg(test)]
        self.key_builds.clear();
        let touched = structure::TouchedElements::of(changes);
        self.restructure(tree, &touched, &mut work, layers, &mut out);
        self.seed(tree, changes, &touched, &mut work);
        let changed = families.iter().map(|family| input::installed_family(family));
        for input in changed.chain((!families.is_empty()).then_some(ProjectionInput::LastPass)) {
            let readers: Vec<Dependent> = self.deps.dependents(&input).to_vec();
            for Dependent { unit: id, .. } in readers {
                if let Some(unit) = self.units.get_mut(&id) {
                    unit.body.forget_shapings();
                }
                // From its resolution, whichever stage read the faces: it
                // is what shapes the flows just let go.
                self.queue(&mut work, Dependent::new(id, Stage::Resolve));
            }
        }
        self.run_phases(doc, &mut work, fonts);
        self.write_update(tree, &mut work, layers, &mut out);
        #[cfg(test)]
        {
            self.ran = work.ran;
        }
        out.close(layers)
    }

    /// The glyph elements `element` produced, each with its layer: a
    /// node's groups, a unit's runs. Empty for an element the projection
    /// has nothing of. O(the unit's slots).
    pub fn glyphs_of(&self, element: NodeId) -> Vec<(Layer, NodeId)> {
        if let Some(node) = self.nodes.get(&element) {
            return Layer::ALL
                .iter()
                .filter_map(|&l| node.groups[l.index()].map(|g| (l, g)))
                .collect();
        }
        self.units.get(&element).map_or_else(Vec::new, |unit| {
            unit.slots
                .iter()
                .filter_map(|slot| slot.glyph.map(|g| (slot.layer, g)))
                .collect()
        })
    }

    /// The document element a glyph element of `layer` was projected
    /// from: a node for a group; for a run, the section, ring, path, cap,
    /// label or portal end it draws. O(1).
    pub fn element_of(&self, layer: Layer, glyph: NodeId) -> Option<NodeId> {
        match *self.owners.get(&(layer, glyph))? {
            Owner::Group(node) => Some(node),
            Owner::Run { unit, slot } => self.units.get(&unit)?.slots.get(slot)?.element,
        }
    }

    /// A visible node's drawn rectangle (D5): served from projection
    /// state, recomputing nothing. O(1).
    pub fn node_rect(&self, node: NodeId) -> Option<Rect> {
        self.nodes.get(&node).map(|n| n.rect)
    }

    /// A section's box: its canvas top-left and its shaping, which its
    /// caret geometry is read from (V1-C8). O(1).
    pub fn section_box(&self, section: NodeId) -> Option<(Vec2, &Arc<ShapedBox>)> {
        let unit = self.units.get(&section)?;
        let UnitBody::Section(state) = &unit.body else {
            return None;
        };
        let origin = self.nodes.get(&unit.node)?.rect.origin + state.local?.origin;
        Some((origin, &state.flow.as_ref()?.shaped))
    }

    /// A drawn connector's or line link's curves, each starting where the
    /// one before it ends: `None` until it is placed. O(1).
    pub fn curve(&self, path: NodeId) -> Option<&[Curve]> {
        match &self.units.get(&path)?.body {
            UnitBody::Line(line) if line.drawn && !line.path.is_empty() => Some(&line.path),
            _ => None,
        }
    }

    /// A drawn connector's or line link's body run as laid, every glyph:
    /// the run its layer holds, but for the glyphs the nodes it does not
    /// end at hide (#332) and the glyphs within its gap of its own drawn
    /// label (#340). `None` until it is placed. O(1).
    pub fn laid(&self, path: NodeId) -> Option<&GlyphRunData> {
        match &self.units.get(&path)?.body {
            UnitBody::Line(line) if line.drawn => line.laid[0].as_ref(),
            _ => None,
        }
    }

    /// A drawn connector's or line link's label run as laid: the run its
    /// labels layer holds, unless a node it does not end at hides it
    /// (#332). `None` for a path with no label, or until it is placed.
    /// O(1).
    pub fn laid_label(&self, path: NodeId) -> Option<&GlyphRunData> {
        match &self.units.get(&path)?.body {
            UnitBody::Line(line) if line.drawn => line.laid[3].as_ref(),
            _ => None,
        }
    }

    /// Where a drawn label's box centers: on its path, or beside its
    /// portal end. O(1).
    pub fn label_pos(&self, label: NodeId) -> Option<Vec2> {
        let host = *self.label_hosts.get(&label)?;
        match &self.units.get(&host)?.body {
            UnitBody::Line(line) if line.drawn && line.far.is_none() => {
                line.label.center.filter(|_| line.label.id == Some(label))
            }
            body => body
                .portal()
                .filter(|portal| portal.drawn)?
                .end
                .iter()
                .find(|end| end.label.id == Some(label))
                .and_then(|end| end.label.center),
        }
    }

    /// The node a drawn connector or line link starts at and the node it
    /// ends at: whose sides its two anchors name. `None` until it is
    /// placed, and for a path that is not drawn. O(1).
    pub fn path_ends(&self, path: NodeId) -> Option<(NodeId, NodeId)> {
        match &self.units.get(&path)?.body {
            UnitBody::Line(line) if line.drawn => line.ends,
            _ => None,
        }
    }

    /// A drawn section's box on the canvas: its node's drawn top-left
    /// moved by the box it was placed in, its offset and its shaped
    /// size — the box its node's drawn rectangle grows to hold (D5).
    /// O(1).
    pub fn section_rect(&self, section: NodeId) -> Option<Rect> {
        let unit = self.units.get(&section)?;
        let UnitBody::Section(state) = &unit.body else {
            return None;
        };
        let local = state.local?;
        Some(Rect::new(
            self.nodes.get(&unit.node)?.rect.origin + local.origin,
            local.size,
        ))
    }

    /// The boxes a drawn ring's placed glyphs ink, on the canvas: each
    /// letter's or ornament's outline as it is drawn, not its cell; a
    /// bitmap emoji's cell, since it has no outline; and none for a glyph
    /// that draws nothing (#333). The very inks its node's
    /// paths stop at (#296), read from projection state, nothing inked
    /// again: what NodeEdit's section frames keep clear of (V1-C8). Empty
    /// for a ring that is not drawn, and for an element that is no ring.
    /// O(1).
    pub fn ring_inks(&self, ring: NodeId) -> &[Rect] {
        match self.units.get(&ring).map(|unit| &unit.body) {
            Some(UnitBody::Ring(state)) => &state.inks,
            _ => &[],
        }
    }

    /// Whether the last update may have moved what `element` draws or
    /// where: a node's drawn rectangle or shape, a section's box within
    /// its node, a ring's ink, a path's curve. Every element whose drawn
    /// geometry changed in it answers yes — a node whose rectangle grew,
    /// though it draws no frame and wrote no run (#395's review), and a
    /// path laid again — and nothing the update did not reach does: a
    /// pan, a zoom or a selection projects nothing, and a section's box
    /// moves with its node's, so a reader of a section's canvas box asks
    /// of its node too. What the handle chrome follows (V1-C7). O(1).
    pub fn geometry_moved(&self, element: NodeId) -> bool {
        self.moved.contains(&element)
    }

    /// The points the drawn connector or line link `path` passes through,
    /// in order (D34): the midpoint of the side it starts at, each of its
    /// control points where the projection placed it — the point
    /// `k / (n + 1)` of the way from end to end, moved by control point
    /// `k - 1` — and the midpoint of the side it ends at. A straight path passes
    /// through its two ends only. `None` until it is placed, and for a
    /// path that is not drawn. O(its control points); one allocation.
    pub fn through_points(&self, path: NodeId) -> Option<Vec<Vec2>> {
        let UnitBody::Line(line) = &self.units.get(&path)?.body else {
            return None;
        };
        if !line.drawn || line.path.is_empty() {
            return None;
        }
        let [Some(start), Some(end)] = line.attach else {
            return None;
        };
        let via: &[Vec2] = if line.straight { &[] } else { &line.via };
        Some(geometry::knots(start.point, end.point, via))
    }

    /// Where the drawn connector or line link `path` is at `t`, a fraction
    /// of its arc length held to `0..=1`: where a label at `t` with no
    /// offset centers. `None` until it is placed. Cost: one arc-length
    /// table of its curves and one lookup.
    pub fn point_along(&self, path: NodeId, t: f32) -> Option<Vec2> {
        let curves = self.curve(path).filter(|c| !c.is_empty())?;
        Some(geometry::label_center(curves, t, 0.0))
    }

    /// Where a label on the drawn path `path` centers nearest `point`, as
    /// the label's `(t, offset)`: the inverse of where the projection
    /// centers one. `None` until the path is placed. Cost: one arc-length
    /// table of its curves and a nearest-point search.
    pub fn label_place_at(&self, path: NodeId, point: Vec2) -> Option<(f32, f32)> {
        Some(geometry::label_at(self.curve(path)?, point))
    }

    /// Where the two ends of a path drawn without one center, at its start
    /// and at its end: the markers of a drawn portal link; the words of a
    /// connector or line link too long to follow (#421), or the last beat
    /// of its trail where it leads to a node with no text. Such a line has
    /// no [`Projector::curve`]. `None` for any other element, and until both
    /// are placed. O(1).
    pub fn portal_marks(&self, path: NodeId) -> Option<[Vec2; 2]> {
        let portal = self.units.get(&path)?.body.portal()?;
        let [start, end] = &portal.end;
        portal.drawn.then_some([start.center?, end.center?])
    }

    /// The drawn portal link the portal end `end` belongs to, and which
    /// of its two ends `end` is. `None` for an end of a link not drawn.
    /// O(1).
    fn portal_end_of(&self, doc: &Document, end: NodeId) -> Option<(&state::PortalState, usize)> {
        let link = doc.parent(end)?;
        let UnitBody::Portal(portal) = &self.units.get(&link)?.body else {
            return None;
        };
        let k = portal.end.iter().position(|e| e.marker.id == Some(end))?;
        portal.drawn.then_some((portal, k))
    }

    /// Where the drawn portal end `end` (a portal-end element of `doc`)
    /// centers its marker. `None` until it is placed. O(1).
    pub fn portal_end_pos(&self, doc: &Document, end: NodeId) -> Option<Vec2> {
        let (portal, k) = self.portal_end_of(doc, end)?;
        portal.end[k].center
    }

    /// The portal end `end`'s `(border_t, offset)` that draws what a drag
    /// holds — its marker, or with `by_label` its label — centered on
    /// `point`: the inverse of where the projection draws an end whose
    /// `border_t` is set (`geometry::portal_at`). Past the end's place,
    /// at `offset` out along the outline's normal there, the projection
    /// centers the marker one marker's reach further out, and the label a
    /// further marker's reach, the label's own offset and the label's
    /// reach (`stages::portal_place`): what the inverse takes off again,
    /// for the normal it finds. `None` for an end not drawn, and with
    /// `by_label` for an end with no label drawn.
    ///
    /// Cost: one arc-length walk of the node's outline, a nearest-point
    /// search of it and one of its offset curve near there.
    pub fn portal_place_at(
        &self,
        doc: &Document,
        end: NodeId,
        by_label: bool,
        point: Vec2,
    ) -> Option<(f32, f32)> {
        let (portal, k) = self.portal_end_of(doc, end)?;
        let (from, to) = portal.ends?;
        let outline = self.nodes.get(if k == 0 { &from } else { &to })?.outline;
        let state = &portal.end[k];
        let marker = state
            .marker
            .flow
            .as_ref()
            .map(|f| geometry::marker_size(&f.shaped))?;
        let label = match (by_label, state.label.id, state.label.flow.as_ref()) {
            (false, ..) => None,
            (true, Some(label), Some(flow)) => {
                let offset = crate::document::resolve::resolve_label(doc.tree(), label, &mut ()).offset;
                Some((if offset.is_finite() { offset } else { 0.0 }, flow.shaped.size))
            }
            (true, ..) => return None,
        };
        let node = if k == 0 { from } else { to };
        let run = &state.marker.flow.as_ref()?.shaped;
        let reach = |normal: Vec2| {
            let marker_reach = geometry::reach(normal, marker);
            let stand_off = self.stand_off(node, run, normal);
            stand_off
                + match label {
                    None => marker_reach,
                    Some((offset, size)) => 2.0 * marker_reach + offset + geometry::reach(normal, size),
                }
        };
        Some(geometry::portal_at(&outline, point, reach))
    }

    /// How many (input, work) pairs the dependency index holds: what the
    /// test that holds it linear in a deep chain reads. Test builds only.
    #[cfg(test)]
    pub(crate) fn dependency_count(&self) -> usize {
        self.deps.len()
    }
}

/// Read-only geometry from projection state, for the consumers that act
/// on where things are drawn (V1-C7, V1-C8, V1-D1's edit handlers). Sizes
/// are derived (D5), so they come from here; nothing reads a glyph layer
/// to learn them.
pub trait Geometry {
    /// A visible node's drawn rectangle.
    fn node_rect(&self, node: NodeId) -> Option<Rect>;
    /// A section's canvas top-left and shaping.
    fn section_box(&self, section: NodeId) -> Option<(Vec2, &Arc<ShapedBox>)>;
    /// A drawn connector's or line link's curves.
    fn curve(&self, path: NodeId) -> Option<&[Curve]>;
    /// Where a drawn label centers.
    fn label_pos(&self, label: NodeId) -> Option<Vec2>;
    /// A drawn section's box on the canvas. `None` from a reader that
    /// draws no sections, which an edit handler's double is.
    fn section_rect(&self, _section: NodeId) -> Option<Rect> {
        None
    }
    /// The visible nodes whose drawn rectangles `rect` meets, insides
    /// overlapping (a shared edge does not count), in ascending node id.
    fn nodes_meeting(&self, rect: Rect) -> Vec<NodeId>;
}

impl Geometry for Projector {
    fn node_rect(&self, node: NodeId) -> Option<Rect> {
        Projector::node_rect(self, node)
    }
    fn section_box(&self, section: NodeId) -> Option<(Vec2, &Arc<ShapedBox>)> {
        Projector::section_box(self, section)
    }
    fn curve(&self, path: NodeId) -> Option<&[Curve]> {
        Projector::curve(self, path)
    }
    fn label_pos(&self, label: NodeId) -> Option<Vec2> {
        Projector::label_pos(self, label)
    }
    fn section_rect(&self, section: NodeId) -> Option<Rect> {
        Projector::section_rect(self, section)
    }
    fn nodes_meeting(&self, rect: Rect) -> Vec<NodeId> {
        Projector::nodes_meeting(self, rect)
    }
}
