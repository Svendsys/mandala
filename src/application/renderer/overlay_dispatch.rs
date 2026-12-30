// SPDX-License-Identifier: MPL-2.0

//! From the app's `AppScene` overlay trees (the console, the color
//! wheel) to what the renderer draws of them.
//!
//! The console's method either builds a fresh overlay tree (full
//! rebuild) or applies a `MutatorTree` delta in place (§B2 mutator
//! path), then calls [`Renderer::rebuild_overlay_scene_buffers`]. The
//! choice is dispatched by structural-signature equality — see
//! [`crate::application::scene_host::OverlayDispatch`]. The wheel's tree
//! is built and mutated by its own flow
//! (`app::color_picker_flow::rebuild_color_picker_overlay`), which calls
//! the same method.
//!
//! The shaped buffers are then brought up to date with the overlay
//! trees ([`Renderer::rebuild_overlay_scene_buffers`]) **area by area**:
//! each area keeps the buffers it was shaped into under a reuse key of
//! everything shaping reads, so a console keystroke reshapes the prompt
//! line and not the scrollback. That is not a scan for change in the
//! document's sense: it is one key comparison per area of an overlay
//! that is being rebuilt anyway. A `GlyphRun` element carries its own
//! shaping, so it is taken over as it is, by `Arc`, and drawn by the
//! positioned-glyph pass.

use baumhard::font::fonts;

use super::console_geometry::{compute_console_frame_layout, ConsoleOverlayGeometry};
use super::console_pass::{
    build_console_overlay_mutator, build_console_overlay_tree, console_overlay_signature,
};
use super::{MindMapTextBuffer, Renderer};
use baumhard::arena::NodeId;
use baumhard::gfx_structs::area::GlyphArea;
use baumhard::gfx_structs::run::GlyphRunData;
use baumhard::gfx_structs::scene::{Scene, SceneTreeId};
use glam::Vec2;
use rustc_hash::FxHashMap;
use std::hash::{Hash, Hasher};
use std::ops::Range;

impl Renderer {
    /// Whether the console's overlay is laid in the faces the font system
    /// holds now. The wheel's glyphs are in compiled faces, which stay. One
    /// atomic read.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn overlays_follow_faces(&self) -> bool {
        self.overlay_shapes.faces == fonts::face_set_generation()
    }

    /// Bring what the renderer draws of the overlays up to date with
    /// every visible overlay tree — the console's, the color wheel's — in
    /// layer order and each tree in pre-order: the areas as shaped buffers
    /// of the chrome pass, the runs as they are, for the glyph-run pass
    /// ([`reshape_overlays`]).
    ///
    /// # Costs
    ///
    /// One walk of the overlay trees and one reuse-key comparison per
    /// area; a shaping only for an area whose key changed, under one
    /// `FONT_SYSTEM` write guard taken at the first such area. A run is
    /// never shaped: its overrides are copied into the buffer the last call
    /// left.
    pub fn rebuild_overlay_scene_buffers(
        &mut self,
        app_scene: &mut crate::application::scene_host::AppScene,
    ) {
        let ids = app_scene.overlay_ids_in_layer_order();
        reshape_overlays(&mut self.overlay_shapes, app_scene.overlay_scene(), &ids);
    }

    /// Rebuild the console overlay buffers. When `geometry` is
    /// `None`, the console is closed — clear the buffer list and the
    /// backdrop, and return. When `Some`, lay out a bottom-anchored
    /// glyph-rendered strip: sacred border, scrollback region,
    /// optional completion popup, and the prompt line with cursor.
    ///
    /// Everything is positioned in screen coordinates (the walk
    /// lands in `OverlayShapes::elements`, which the render pass
    /// draws with `scale = 1.0`), so the console stays a fixed size
    /// regardless of canvas zoom.
    pub fn rebuild_console_overlay_buffers(
        &mut self,
        app_scene: &mut crate::application::scene_host::AppScene,
        geometry: Option<&ConsoleOverlayGeometry>,
    ) {
        use crate::application::scene_host::{OverlayDispatch, OverlayRole};

        let Some(geometry) = geometry else {
            // Closed: drop the backdrop, drop the tree, refresh
            // overlay buffers so the console disappears. The
            // structural-signature cache lives on `AppScene` and
            // is cleared inside `unregister_overlay`, so the next
            // reopen starts from a clean slate.
            self.console_backdrop = None;
            app_scene.unregister_overlay(OverlayRole::Console);
            self.rebuild_overlay_scene_buffers(app_scene);
            return;
        };

        let layout =
            compute_console_frame_layout(geometry, self.surface_size.0 as f32, self.surface_size.1 as f32);
        self.console_backdrop = Some(layout.backdrop_rect());
        self.ensure_backdrop_cell();
        let signature = console_overlay_signature(&layout);

        // §B2 dispatch: if the structural signature
        // (`scrollback_rows` × `completion_rows`) hasn't changed
        // since the last build, the existing tree's slot count
        // still matches and we apply an in-place mutator that
        // overwrites every slot's variable fields. Window resize
        // is the only typical event that shifts the signature, so
        // the mutator path covers every keystroke / scrollback-
        // grow / completion-update / Tab-cycle frame.
        match app_scene.overlay_dispatch(OverlayRole::Console, signature) {
            OverlayDispatch::InPlaceMutator => {
                let mutator = {
                    let mut font_system = fonts::acquire_font_system_write("overlay_dispatch");
                    build_console_overlay_mutator(geometry, &layout, &mut font_system)
                };
                app_scene.apply_overlay_mutator(OverlayRole::Console, &mutator);
            }
            OverlayDispatch::FullRebuild => {
                // Build the tree under the FONT_SYSTEM lock — we
                // need it for `measure_max_glyph_advance` only.
                // Tree construction itself doesn't shape; that
                // happens during the overlay-scene walk below.
                let tree = {
                    let mut font_system = fonts::acquire_font_system_write("overlay_dispatch");
                    build_console_overlay_tree(geometry, &layout, &mut font_system)
                };
                app_scene.register_overlay(OverlayRole::Console, tree, Vec2::ZERO);
                app_scene.set_overlay_signature(OverlayRole::Console, signature);
            }
        }
        self.rebuild_overlay_scene_buffers(app_scene);
    }

    /// The color every frame is cleared to, opaque ([`Self::set_background`]):
    /// what an overlay without a backdrop of its own is read against.
    pub(crate) fn background(&self) -> [u8; 3] {
        let [r, g, b, _] = self.background;
        [r, g, b]
    }

    /// The overlays' glyph runs, in draw order, as the next frame draws
    /// them. For the GPU-backed tests.
    #[cfg(test)]
    pub(crate) fn overlay_runs(&self) -> &[(GlyphRunData, Vec2)] {
        &self.overlay_shapes.runs
    }
}

/// What the renderer draws of the overlay trees: the areas' shaped
/// buffers, and what each area was shaped from — the reuse that keeps a
/// keystroke from reshaping the whole console ([`reshape_overlays`]) —
/// and the glyph runs.
#[derive(Default)]
pub(crate) struct OverlayShapes {
    /// Every buffer, in draw order: what the chrome pass draws.
    pub(crate) elements: Vec<MindMapTextBuffer>,
    /// Every glyph run, in draw order, with its tree's offset: what the
    /// glyph-run pass draws over the canvas, in window pixels.
    pub(crate) runs: Vec<(GlyphRunData, Vec2)>,
    /// Per area — its overlay tree and its element — its reuse key and
    /// the run of [`Self::elements`] its stamps are.
    index: FxHashMap<(SceneTreeId, NodeId), (u64, Range<usize>)>,
    /// The face-set generation (`fonts::face_set_generation`) the buffers
    /// were shaped at.
    pub(crate) faces: u64,
    /// How many areas have been shaped, over the life of the store.
    /// Test builds only.
    #[cfg(test)]
    pub(crate) shaped: usize,
}

/// Bring `shapes` up to date with the overlay trees `ids` names in
/// `scene`: an area whose reuse key ([`reuse_key`]) is the one it was
/// shaped under, in the faces the font system holds now, keeps its
/// buffers, moved into place with their positions written anew; every
/// other area is shaped. An area that is gone drops its buffers. Pure over
/// its inputs and the font system, so the tests drive it without a
/// renderer.
///
/// Cost: O(the trees' elements) for the walk and the keys; one shaping
/// per area whose key changed, or per area when the faces did, under one
/// font guard taken at the first.
pub(crate) fn reshape_overlays(shapes: &mut OverlayShapes, scene: &Scene, ids: &[SceneTreeId]) {
    let mut previous: Vec<Option<MindMapTextBuffer>> = std::mem::take(&mut shapes.elements)
        .into_iter()
        .map(Some)
        .collect();
    let mut old = std::mem::take(&mut shapes.index);
    // The faces have changed: what drew an area may be gone, or another
    // draw it now (#402).
    if shapes.faces != fonts::face_set_generation() {
        old.clear();
    }
    let mut font_system = None;
    let mut runs = 0;
    for &id in ids {
        let Some(entry) = scene.get(id) else {
            continue;
        };
        if !entry.visible() {
            continue;
        }
        let (tree, offset) = (entry.tree(), entry.offset());
        for element_id in tree.root().descendants(tree.arena()) {
            let Some(node) = tree.arena().get(element_id) else {
                continue;
            };
            let element = node.get();
            if let Some(run) = element.glyph_run() {
                match shapes.runs.get_mut(runs) {
                    Some((kept, at)) => {
                        kept.clone_from(run);
                        *at = offset;
                    }
                    None => shapes.runs.push((run.clone(), offset)),
                }
                runs += 1;
                continue;
            }
            let Some(area) = element.glyph_area() else {
                continue;
            };
            if area.text.is_empty() {
                continue;
            }
            let key = reuse_key(area);
            let start = shapes.elements.len();
            let kept = old.get(&(id, element_id)).filter(|(was, _)| *was == key);
            match kept {
                Some((_, range)) => {
                    let anchor = (area.position.x.0, area.position.y.0);
                    for (slot, stamp) in range.clone().zip(area.text_stamp_offsets()) {
                        let Some(mut buffer) = previous[slot].take() else {
                            continue;
                        };
                        buffer.pos = MindMapTextBuffer::stamp_pos(anchor, stamp, offset);
                        shapes.elements.push(buffer);
                    }
                }
                None => {
                    #[cfg(test)]
                    {
                        shapes.shaped += 1;
                    }
                    let fs = font_system.get_or_insert_with(|| {
                        fonts::acquire_font_system_write("overlay_dispatch::reshape_overlays")
                    });
                    let elements = &mut shapes.elements;
                    super::tree_walker::shape_one_element_into_buffers(
                        element,
                        offset,
                        fs,
                        &mut |_, buffer| elements.push(buffer),
                    );
                }
            }
            shapes
                .index
                .insert((id, element_id), (key, start..shapes.elements.len()));
        }
    }
    shapes.runs.truncate(runs);
    // Read last: the first shaping builds the font system, faces and all.
    shapes.faces = fonts::face_set_generation();
}

/// Everything shaping an area reads of it, hashed: its text and regions,
/// its scale, line height and bounds, its alignment and its halo (its
/// color and width, through `OutlineStyle`'s own `Hash`). Its
/// position is not in it — a moved area keeps its buffers, placed at
/// [`GlyphArea::text_stamp_offsets`], the order
/// [`super::tree_walker::shape_one_element_into_buffers`] yields them
/// in. `test_every_input_shaping_reads_reshapes_its_area_and_only_it`
/// holds the key to every input, one row each. No allocation.
fn reuse_key(area: &GlyphArea) -> u64 {
    let mut hasher = rustc_hash::FxHasher::default();
    area.text.hash(&mut hasher);
    // Every range, font pin and color: the derived `Hash` is range
    // identity alone, so a color-only change would keep stale buffers.
    area.regions.hash_content(&mut hasher);
    area.scale.0.to_bits().hash(&mut hasher);
    area.line_height.0.to_bits().hash(&mut hasher);
    area.render_bounds.x.0.to_bits().hash(&mut hasher);
    area.render_bounds.y.0.to_bits().hash(&mut hasher);
    area.align_center.hash(&mut hasher);
    area.halo().hash(&mut hasher);
    hasher.finish()
}
