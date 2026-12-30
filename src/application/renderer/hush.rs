// SPDX-License-Identifier: MPL-2.0

//! The hush: how a frame quiets the map while the color wheel is open.
//! The map goes out under the wheel, dims round it, and what is being
//! colored stays lit.
//!
//! It is a way of drawing, not a change to anything drawn. No layer, no
//! run and no document value is written: while [`Renderer::set_hush`]
//! holds one, every map glyph's alpha is multiplied by [`Hush::fade`] as
//! its instance is made, for the frames that draw the modal
//! (`ModalLayer::Drawn`). So nothing can keep it: a frame without a
//! hush, or without the modal, is the map as it stands.

use baumhard::arena::NodeId;
use baumhard::projection::Layer;
use glam::Vec2;
use rustc_hash::FxHashSet;

use super::Renderer;

/// What is left of a map glyph's alpha outside the wheel, when it is not
/// one of the lit runs.
pub(crate) const DIM: f32 = 0.38;

/// How far past the wheel the map comes back from nothing, as a part of
/// the wheel's radius.
const EDGE: f32 = 0.3;

/// A hushed map: the disc nothing of it shows in, and what stays lit
/// outside that.
#[derive(Clone, Debug)]
pub(crate) struct Hush {
    /// The disc's center, in window pixels.
    center: Vec2,
    /// Its radius, in window pixels.
    radius: f32,
    /// The runs that keep their own alpha outside the disc, by layer.
    /// `None` until the view named them ([`Renderer::light`]).
    lit: Option<FxHashSet<(Layer, NodeId)>>,
}

impl Hush {
    /// Whether run `glyph` of `layer` stays lit. O(1).
    pub(crate) fn is_lit(&self, layer: Layer, glyph: NodeId) -> bool {
        self.lit.as_ref().is_some_and(|lit| lit.contains(&(layer, glyph)))
    }

    /// The factor on the alpha of a glyph whose bitmap covers the window
    /// rectangle from `min` to `max`: zero when any of it is under the
    /// disc, then rising smoothly over [`EDGE`] to [`DIM`], or to one for
    /// a lit run. Pure, O(1).
    pub(crate) fn fade(&self, min: Vec2, max: Vec2, lit: bool) -> f32 {
        let nearest = self.center.clamp(min, max);
        let past = nearest.distance(self.center) - self.radius;
        let t = (past / (self.radius * EDGE)).clamp(0.0, 1.0);
        let full = if lit { 1.0 } else { DIM };
        full * t * t * (3.0 - 2.0 * t)
    }
}

impl Renderer {
    /// Hush the map round the disc of `(center, radius)`, in window
    /// pixels, or end the hush. Moving the disc keeps what is lit; a
    /// hush that begins knows nothing lit until the view's next sync
    /// names it. The one caller is the wheel's overlay
    /// (`app::color_picker_flow::rebuild_color_picker_overlay`), so the
    /// hush lasts exactly as long as the wheel is drawn. O(1).
    pub(crate) fn set_hush(&mut self, disc: Option<(Vec2, f32)>) {
        let lit = self.hush.take().and_then(|hush| hush.lit);
        self.hush = disc.map(|(center, radius)| Hush { center, radius, lit });
    }

    /// Whether the map is hushed: `Some(whether the lit runs are known)`,
    /// or `None` when it is not.
    pub(crate) fn hushed(&self) -> Option<bool> {
        self.hush.as_ref().map(|hush| hush.lit.is_some())
    }

    /// Name the runs that stay lit while the map is hushed
    /// (`view::MapView::sync`). Nothing when it is not. O(the runs).
    pub(crate) fn light(&mut self, runs: impl IntoIterator<Item = (Layer, NodeId)>) {
        if let Some(hush) = &mut self.hush {
            hush.lit = Some(runs.into_iter().collect());
        }
    }

    /// The hush the next frame draws the map under. For the GPU-backed
    /// tests.
    #[cfg(test)]
    pub(crate) fn hush(&self) -> Option<&Hush> {
        self.hush.as_ref()
    }
}
