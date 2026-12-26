// SPDX-License-Identifier: MPL-2.0

//! **NodeEdit's section frames** (V1-C8, #249; design §12.5): while
//! NodeEdit is active on a node of more than one section, each of its
//! sections is outlined in the chrome layer ([`super::outline`]) — thin,
//! and heavy for the focused one, the section being edited or else the
//! one selected — as `main` outlined them: the cue that tells the user
//! what there is to pick.
//!
//! **A pool of slots, grown in place.** The frames' group is planted
//! empty when the view is built; a node with more sections than the pool
//! has slots grows it by structural inserts under the group, journaled
//! like every chrome write (`MapView::sync`), and a slot it no longer
//! needs is hidden, never removed. Each slot is four runs, replaced
//! (`RunSet`) only when what it outlines moves or faces were added.
//!
//! **Updated only when what it is built from changes**: the active node or
//! the focused section; a sync pass that may have moved the node's geometry,
//! its sections' or its rings' (`Projector::geometry_moved`), or wrote a
//! section's letters ([`letters_written`]); or faces added, in which every
//! frame is measured, laid and shaped again ([`SectionFrames::remeasure`]). A
//! pan or a zoom changes none of them and writes nothing.
//!
//! **Never across a letter** (rulings on #249): a frame never crosses the
//! text of its node's rings, read as the projector inked it ([`ring_inks`]),
//! nor the letters of any of its node's sections, its own or another's
//! ([`letter_inks`]). Each side's stroke goes halfway between the section's
//! box and the nearest ring's or other section's ink beyond that side, never
//! further out than the outline stood before ([`StrokeModel::standing`]);
//! with no room it hugs the box ([`place`]). Corners sit where the strokes
//! meet ([`outline::lay`]). It keeps clear of the letters as projected: a
//! glyph-layer presentation that moves a ring's or a section's (its `target`
//! `"rings"` or `"sections"`) moves no ink of the projector's, and no frame
//! follows it, so one can lie under a letter while it plays. Between the
//! lines of two sections stacked with no gap there is room for a stroke; two
//! frames' own strokes may overlap there, one color, and read as a shared
//! edge.
//!
//! **A side, or part of one, with no room is left undrawn**: where hugging
//! the box would cross an ink, or come within a stroke's width of the
//! section's own letters, never crossing the ink takes precedence, and the
//! cells of the side that would touch it are not drawn, nor one left alone
//! between two of them: beside a section that touches this one side by side
//! or overlaps it, and where a long outline's strokes have grown thicker than
//! the space between two sections' lines ([`outline::MAX_CELLS`]).
//!
//! For a ring's ink, on a sharp outline laid outward with `inset 0` and
//! `gap 0`, this is rare: every ink of a frame's text clears the outline
//! (`format/schema.md`, "A frame's text sits on one curve"), the outline is
//! the node's rectangle, and that holds every section's box. The ink that may
//! enter one is a `repeat` ring's, at a corner: its ornaments are pushed off
//! the outline by the ellipse in their box, not the box, and its letters by
//! their line's (#400). On a rounded rectangle and on an ellipse any ring's
//! may: the outline cuts inside the node's rectangle at its corners, so a
//! section's corners can stick out past it, into the ring.

use baumhard::arena::NodeId;
use baumhard::document::element::DocKind;
use baumhard::document::ids::Document;
use baumhard::engine::anchor::Anchors;
use baumhard::engine::structure::{StructOp, Subtree};
use baumhard::engine::tree::Placement;
use baumhard::flow::{laid_ink, Rect};
use baumhard::font::fonts::FontSystemLease;
use baumhard::gfx_structs::element::GfxElement;
use baumhard::gfx_structs::mutator::GfxMutator;
use baumhard::gfx_structs::tree::{GfxMutatorTree, GfxTree};
use baumhard::projection::{Layer, LayerChanges, Projector, RUN_CHANNEL};
use glam::Vec2;

use super::outline::{self, Line, OutlineStyle, Sizing, StrokeModel, Strokes};
use super::overlay::owner_of;
use crate::application::document::selection::kind_of;

/// The channel of the frames' group under the chrome's root: after the
/// caret's ([`super::caret::CARET_GROUP_CHANNEL`]).
pub(crate) const FRAMES_GROUP_CHANNEL: usize = 5;

/// A section's frame: light box-drawing lines.
pub(crate) const THIN: OutlineStyle = OutlineStyle {
    corners: ['\u{250C}', '\u{2510}', '\u{2514}', '\u{2518}'],
    horizontal: '\u{2500}',
    vertical: '\u{2502}',
    dashed: false,
    sizing: Sizing::Fitted,
};

/// The focused section's frame, which stands out by its heavy lines.
pub(crate) const HEAVY: OutlineStyle = OutlineStyle {
    corners: ['\u{250F}', '\u{2513}', '\u{2517}', '\u{251B}'],
    horizontal: '\u{2501}',
    vertical: '\u{2503}',
    dashed: false,
    sizing: Sizing::Fitted,
};

/// One frame as it is wanted or shown.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Frame {
    /// Its four lines — top, bottom, left, right — with which of their
    /// cells are drawn.
    pub(crate) lines: [Line; 4],
    /// Whether it is the focused section's, drawn heavy.
    pub(crate) focused: bool,
}

/// Where the strokes of a frame of `rect` run among `inks` — the boxes the
/// glyphs of its node's rings and of its other sections ink — around `text`,
/// the box its own letters ink, for an outline drawn as `model` says. The
/// inks, the letters and the strokes are all measured from `rect`'s top left
/// ([`Strokes`]).
///
/// Each side's clearance is the distance from the box's edge to the
/// nearest of the inks beyond that edge — the side a box whose center lies
/// outside the box lies furthest beyond, which is less than nothing where
/// the ink reaches into the box — among the boxes within the outline's
/// reach along it. Its stroke stands at half of it, at most where the
/// outline [stood](StrokeModel::standing), and at least a stroke's width
/// off the box. With less room than that it goes inside the box — hugs it
/// — but never nearer the section's own letters than a stroke's width, and
/// in a section with no letters never past the box's middle line, so its
/// top stroke never passes its bottom one, nor its left its right.
///
/// Each stroke is placed on its own: the cells are laid to meet the
/// strokes ([`outline::lay`]), not the strokes to fit the cells. Where one
/// then still crosses an ink — one reaching into the box past its
/// letters, or a box lying over it — `lay` leaves the cells that would
/// touch it undrawn. The distances are for strokes of `model`'s thickness;
/// one grown thicker ([`outline::MAX_CELLS`]) is kept clear so too.
///
/// Cost: O(the ink boxes).
pub(crate) fn place(rect: Rect, text: Option<Rect>, inks: &[Rect], model: &StrokeModel) -> Strokes {
    let standing = model.standing();
    let reach = standing.iter().copied().fold(0.0_f32, f32::max);
    let (min, max) = (Vec2::ZERO, rect.size);
    let mut clearance = [f32::INFINITY; 4];
    for ink in inks {
        let (lo, hi) = (ink.origin, ink.max());
        let seps = [min.y - hi.y, lo.y - max.y, min.x - hi.x, lo.x - max.x];
        let along_x = lo.x < max.x + reach && hi.x > min.x - reach;
        let along_y = lo.y < max.y + reach && hi.y > min.y - reach;
        let reaches = [along_x, along_x, along_y, along_y];
        let center = (lo + hi) * 0.5;
        if center.x >= min.x && center.x <= max.x && center.y >= min.y && center.y <= max.y {
            // Over the box itself: no side's clearance keeps clear of it;
            // a cell that would touch it is not drawn.
            continue;
        }
        let outside = seps.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        for side in 0..4 {
            if reaches[side] && seps[side] == outside {
                clearance[side] = clearance[side].min(seps[side]);
            }
        }
    }
    let halves = [model.h_half, model.h_half, model.v_half, model.v_half];
    // How far inside each edge a hugging stroke may go: to a stroke's
    // width off the section's own letters, or to the box's middle line
    // where it has none.
    let deepest: [f32; 4] = match text {
        Some(ink) => {
            let inner = [
                ink.origin.y - min.y,
                max.y - ink.max().y,
                ink.origin.x - min.x,
                max.x - ink.max().x,
            ];
            std::array::from_fn(|side| inner[side].max(0.0) - 2.0 * halves[side])
        }
        None => [rect.size.y, rect.size.y, rect.size.x, rect.size.x].map(|across| across * 0.5),
    };
    let [top, bottom, left, right]: [f32; 4] = std::array::from_fn(|side| {
        let (c, half, stood) = (clearance[side], halves[side], standing[side]);
        // A stroke's width off the box, or inside it, as deep as it may;
        // never past the ink, unless that leaves it no room.
        let least = (2.0 * half).min(c - half).max(-deepest[side]);
        let most = stood.min(c - half).max(least);
        (c * 0.5).clamp(least, most)
    });
    Strokes {
        origin: rect.origin,
        top: min.y - top,
        bottom: max.y + bottom,
        left: min.x - left,
        right: max.x + right,
    }
}

/// The boxes `section`'s letters ink, from its box's top left: its laid
/// glyphs' as the renderer draws them, by the rule the projector inks a
/// ring's by (`baumhard::flow::laid_ink`) — a letter's outline, and a
/// bitmap emoji's box, which has none. None for a section that is not drawn
/// or draws no ink.
///
/// Cost: O(its glyphs) lookups in the caches of what glyphs ink, under
/// `fonts`.
pub(crate) fn letter_inks(
    projector: &Projector,
    section: NodeId,
    fonts: &mut FontSystemLease,
    swash: &mut glyphon::SwashCache,
) -> Vec<Rect> {
    let Some((_, shaped)) = projector.section_box(section) else {
        return Vec::new();
    };
    let mut inks = Vec::new();
    for line in shaped.buffer.layout_runs() {
        let cell = (line.line_y - line.line_top, line.line_height);
        for glyph in line.glyphs {
            let Some(drawn) = laid_ink(fonts.fonts(), swash, glyph, cell) else {
                continue;
            };
            let at = Vec2::new(glyph.x, line.line_y);
            inks.push(Rect::new(at + drawn.min, drawn.max - drawn.min));
        }
    }
    inks
}

/// Whether a pass's `changes` wrote the run of one of `node`'s sections,
/// whose letters its frames keep clear of. A letter typed over another as
/// wide moves no box, so `Projector::geometry_moved` does not tell of it, and
/// its ink can still reach where the other's did not: a `g` for an `a` in a
/// fixed-width face. A section that left, and any ink of a ring's that moved,
/// it does tell of.
///
/// Cost: O(the section runs the pass wrote).
pub(crate) fn letters_written(
    changes: &LayerChanges,
    doc: &Document,
    projector: &Projector,
    node: NodeId,
) -> bool {
    let mut written = changes.journal(Layer::Sections).touched();
    written.any(|(glyph, _)| owner_of(doc, projector, Layer::Sections, glyph) == Some(node))
}

/// The boxes the glyphs of `node`'s rings ink, on the canvas, as the
/// projector inked them (`Projector::ring_inks`): the letters
/// themselves, not their cells, and nothing inked again here.
///
/// Cost: O(the node's ring glyphs), copied into one list.
pub(crate) fn ring_inks(doc: &Document, projector: &Projector, node: NodeId) -> Vec<Rect> {
    doc.children(node)
        .filter(|&child| kind_of(doc, child) == Some(DocKind::Frame))
        .flat_map(|frame| doc.children(frame))
        .filter(|&ring| kind_of(doc, ring) == Some(DocKind::Ring))
        .flat_map(|ring| projector.ring_inks(ring).iter().copied())
        .collect()
}

/// One drawn section: what its own frame is placed by, and what the frames
/// of the sections near it keep clear of.
pub(crate) struct Lettered {
    /// Its box on the canvas.
    pub(crate) rect: Rect,
    /// The boxes its letters ink, from that box's top left.
    pub(crate) letters: Vec<Rect>,
    /// The box round those, `None` where there are none.
    pub(crate) text: Option<Rect>,
}

impl Lettered {
    /// The section in `rect` whose letters ink `letters`. O(those).
    pub(crate) fn new(rect: Rect, letters: Vec<Rect>) -> Self {
        let text = letters.iter().copied().reduce(|a, b| a.union(&b));
        Lettered { rect, letters, text }
    }
}

/// Put in `near` the letters' inks of every one of `drawn` but the `k`th,
/// from that one's top left, and leave out, unread, a section all of whose
/// letters lie further than `reach` from its box
/// ([`outline::reach_of`]), which change nothing of its frame.
///
/// Cost: O(the sections), and O(the letters of those within `reach`).
pub(crate) fn gather(near: &mut Vec<Rect>, drawn: &[Lettered], k: usize, reach: f32) {
    let own = drawn[k].rect;
    for (_, other) in drawn.iter().enumerate().filter(|(other, _)| *other != k) {
        let from = other.rect.origin - own.origin;
        let far = |text: Rect| {
            let (lo, hi) = (from + text.origin, from + text.max());
            hi.cmplt(Vec2::splat(-reach)).any() || lo.cmpgt(own.size + reach).any()
        };
        if other.text.is_none_or(far) {
            continue;
        }
        near.extend(
            other
                .letters
                .iter()
                .map(|ink| Rect::new(from + ink.origin, ink.size)),
        );
    }
}

/// The frame of `own` among `near`, the inks of its node's rings and other
/// sections from its box's top left, to which its own letters' are added:
/// placed clear of those, a stroke grown thick past [`outline::MAX_CELLS`]
/// can still reach them.
///
/// Cost: [`place`]'s and [`outline::lay`]'s.
pub(crate) fn framed(own: &Lettered, near: &mut Vec<Rect>, model: &StrokeModel, focused: bool) -> Frame {
    let strokes = place(own.rect, own.text, near, model);
    near.extend(&own.letters);
    Frame {
        lines: outline::lay(&strokes, model, style_of(focused), near),
        focused,
    }
}

/// What the frame of a section is drawn in: heavy for the focused one's.
fn style_of(focused: bool) -> &'static OutlineStyle {
    if focused {
        &HEAVY
    } else {
        &THIN
    }
}

/// The section frames in the chrome. See the [module docs](self).
pub(crate) struct SectionFrames {
    /// The frames' group under the chrome's root.
    group: NodeId,
    /// Each slot's four runs: top, bottom, left, right.
    slots: Vec<[NodeId; 4]>,
    /// What each slot shows.
    shown: Vec<Option<Frame>>,
    /// The node it outlines the sections of.
    node: Option<NodeId>,
    /// The focused section.
    focus: Option<NodeId>,
    /// Where the thin and the heavy outlines draw their strokes: measured
    /// at the first frame, and again after [`Self::remeasure`].
    pub(super) models: Option<[StrokeModel; 2]>,
    /// Whether faces were added since the frames were last laid, so what
    /// they show was measured and shaped in the ones before.
    stale: bool,
    /// How many inks of other sections' letters the frames were given, all
    /// together ([`gather`]). Test builds only.
    #[cfg(test)]
    pub(crate) gathered: usize,
}

impl SectionFrames {
    /// Put the frames' group in `chrome`, empty, under the root. Called
    /// once, when the chrome is built.
    pub(crate) fn plant(chrome: &mut GfxTree) -> SectionFrames {
        let group = chrome
            .insert_child(
                chrome.root(),
                GfxElement::new_void(FRAMES_GROUP_CHANNEL),
                Placement::Last,
            )
            .expect("the chrome's root takes a group");
        SectionFrames {
            group,
            slots: Vec::new(),
            shown: Vec::new(),
            node: None,
            focus: None,
            models: None,
            stale: false,
            #[cfg(test)]
            gathered: 0,
        }
    }

    /// Measure the outlines again, and lay and shape every frame again, at
    /// the next pass: faces were added (`MapView::faces_added`), and one
    /// may draw the box-drawing glyphs from now on. O(1).
    pub(super) fn remeasure(&mut self) {
        self.models = None;
        self.stale = true;
    }

    /// Where the thin and the heavy outlines draw their strokes, measured
    /// the first time they are asked for since the view was built or faces
    /// were added. O(1) after that.
    fn models(&mut self) -> [StrokeModel; 2] {
        *self.models.get_or_insert_with(|| {
            let mut fonts = FontSystemLease::new("view::frames::models");
            [
                StrokeModel::of(&THIN, &mut fonts),
                StrokeModel::of(&HEAVY, &mut fonts),
            ]
        })
    }

    /// The frames `node` wants, focused on `focus`: one per drawn section,
    /// in sibling order, when it has more than one — a node of one section
    /// has nothing to pick, and its frame would only repeat its own, as on
    /// `main` — each [placed](place) among the inks of the node's rings and
    /// of its other sections' letters, and [laid](outline::lay) among those
    /// and its own letters'.
    ///
    /// Cost: O(its sections × its rings' glyphs), O(its sections²) box tests,
    /// O(the letters of the sections near each one), and the sections'
    /// glyphs' outline-cache lookups, once each; asked only when
    /// [`Self::due`]: on entering NodeEdit, on a change of focus, and on a
    /// pass that may have moved the node, its sections or its rings, or
    /// wrote its sections' letters.
    pub(crate) fn wanted(
        &mut self,
        doc: &Document,
        projector: &Projector,
        node: Option<NodeId>,
        focus: Option<NodeId>,
    ) -> Vec<Frame> {
        let Some(node) = node else {
            return Vec::new();
        };
        let sections: Vec<NodeId> = doc
            .children(node)
            .filter(|&child| kind_of(doc, child) == Some(DocKind::Section))
            .collect();
        if sections.len() < 2 {
            return Vec::new();
        }
        let models = self.models();
        let rings = ring_inks(doc, projector, node);
        let mut fonts = FontSystemLease::new("view::frames::wanted");
        let mut swash = glyphon::SwashCache::new();
        let (ids, drawn): (Vec<NodeId>, Vec<Lettered>) = sections
            .into_iter()
            .filter_map(|section| {
                let rect = projector
                    .section_rect(section)
                    .filter(|r| r.size.x > 0.0 && r.size.y > 0.0 && r.size.is_finite())?;
                let letters = letter_inks(projector, section, &mut fonts, &mut swash);
                Some((section, Lettered::new(rect, letters)))
            })
            .unzip();
        drop(fonts);
        let mut near: Vec<Rect> = Vec::new();
        let mut frames = Vec::with_capacity(drawn.len());
        for (k, (id, own)) in ids.iter().zip(&drawn).enumerate() {
            let focused = focus == Some(*id);
            let model = &models[usize::from(focused)];
            near.clear();
            near.extend(
                rings
                    .iter()
                    .map(|ink| Rect::new(ink.origin - own.rect.origin, ink.size)),
            );
            gather(&mut near, &drawn, k, outline::reach_of(own.rect.size, model));
            #[cfg(test)]
            {
                self.gathered += near.len() - rings.len();
            }
            frames.push(framed(own, &mut near, model, focused));
        }
        frames
    }

    /// Whether a pass must look at the frames again: the node or the focus
    /// changed, `follow` says the node's geometry may have moved or its
    /// letters were written ([`letters_written`]), or faces were added
    /// ([`Self::remeasure`]). O(1).
    pub(crate) fn due(&self, node: Option<NodeId>, focus: Option<NodeId>, follow: bool) -> bool {
        node != self.node || focus != self.focus || self.stale || (follow && node.is_some())
    }

    /// The structural inserts that give the pool `count` slots, each four
    /// hidden runs under the group; nothing when it has them. Applied, the
    /// new runs are read back with [`Self::adopt`].
    pub(crate) fn grow(&self, count: usize) -> Vec<(GfxMutatorTree, Anchors)> {
        let missing = count.saturating_sub(self.slots.len());
        if missing == 0 {
            return Vec::new();
        }
        let mut fonts = FontSystemLease::new("view::frames::grow");
        (0..missing * 4)
            .map(|_| {
                let run = outline::run_of("", Vec2::ZERO, 0.0, &mut fonts);
                let insert = StructOp::Insert {
                    subtree: Subtree::leaf(GfxElement::new_run(run, RUN_CHANNEL, 0)),
                    at: Placement::Last,
                };
                (
                    GfxMutatorTree::new_with(GfxMutator::new_structure(insert, RUN_CHANNEL)),
                    Anchors::Nodes(vec![self.group]),
                )
            })
            .collect()
    }

    /// Take the runs [`Self::grow`]'s inserts put under the group as the
    /// pool's new slots, four by four, in order. O(the group's runs).
    pub(crate) fn adopt(&mut self, chrome: &GfxTree) {
        let runs: Vec<NodeId> = self.group.children(chrome.arena()).collect();
        for &chunk in runs.as_chunks::<4>().0.iter().skip(self.slots.len()) {
            self.slots.push(chunk);
            self.shown.push(None);
        }
    }

    /// The chrome mutators that show `want` — slot by slot, replacing the
    /// four runs of every slot whose frame changed, or of every frame after
    /// faces were added, and hiding the slots no frame needs — and take
    /// `node` and `focus` as what it shows. The pool must hold a slot per
    /// frame ([`Self::grow`]); a frame past it is left out.
    ///
    /// Cost: four box shapings per slot that changed.
    pub(crate) fn update(
        &mut self,
        node: Option<NodeId>,
        focus: Option<NodeId>,
        want: &[Frame],
    ) -> Vec<(GfxMutatorTree, Anchors)> {
        self.node = node;
        self.focus = focus;
        let stale = std::mem::take(&mut self.stale);
        let mut fonts = FontSystemLease::new("view::frames");
        let mut out = Vec::new();
        for (slot, runs) in self.slots.iter().enumerate() {
            let next = want.get(slot);
            let same = self.shown[slot].as_ref() == next;
            if same && !(stale && next.is_some()) {
                continue;
            }
            for (side, &id) in runs.iter().enumerate() {
                let mutations = match next {
                    Some(frame) => frame.lines[side].mutations(&mut fonts),
                    None => outline::hidden(&mut fonts),
                };
                out.push((
                    GfxMutatorTree::new_with(GfxMutator::new_macro(mutations, RUN_CHANNEL)),
                    Anchors::Nodes(vec![id]),
                ));
            }
            self.shown[slot] = next.cloned();
        }
        out
    }

    /// How many slots the pool holds. Test builds only.
    #[cfg(test)]
    pub(crate) fn slots(&self) -> usize {
        self.slots.len()
    }

    /// Each slot's four runs in the chrome: top, bottom, left, right. Test
    /// builds only.
    #[cfg(test)]
    pub(crate) fn runs(&self) -> &[[NodeId; 4]] {
        &self.slots
    }

    /// What each slot shows. Test builds only.
    #[cfg(test)]
    pub(crate) fn shown(&self) -> &[Option<Frame>] {
        &self.shown
    }
}
