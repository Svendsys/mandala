// SPDX-License-Identifier: MPL-2.0

//! The wheel's overlay: the one place that lays the wheel on the window,
//! draws what it shows and hushes the map under it.

use baumhard::font::fonts::FontSystemLease;
use glam::Vec2;

use crate::application::color_picker::{ColorPickerState, Drawn, Marks, Shown, Wheel};
use crate::application::renderer::Renderer;
use crate::application::scene_host::{AppScene, OverlayRole};

/// Bring the overlay scene and the hush to what the picker shows:
///
/// - **closed**: the wheel's tree is taken out and the map's hush ends;
/// - **not drawn yet**: its glyphs are shaped and its tree registered;
/// - **drawn**: one mutator writes the marks that are drawn otherwise
///   than they stand (§B2, [`Marks::mutator`]), and nothing is shaped.
///
/// Returns whether it drew anything, so a frame that changed nothing the
/// wheel shows asks for no redraw.
#[cfg(not(target_arch = "wasm32"))]
pub(in crate::application::app) fn rebuild_color_picker_overlay(
    state: &mut ColorPickerState,
    app_scene: &mut AppScene,
    renderer: &mut Renderer,
) -> bool {
    let registered = app_scene.overlay_id(OverlayRole::ColorPicker).is_some();
    let Some(picker) = state.as_open_mut() else {
        if registered {
            app_scene.unregister_overlay(OverlayRole::ColorPicker);
            renderer.rebuild_overlay_scene_buffers(app_scene);
        }
        renderer.set_hush(None);
        return registered;
    };
    let surface = Vec2::new(renderer.surface_width() as f32, renderer.surface_height() as f32);
    let wheel = match picker.center_override {
        Some(moved) => Wheel::fit(surface, Some(moved), picker.size_scale),
        None => Wheel::beside(surface, picker.target_box, picker.size_scale),
    };
    picker.wheel = Some(wheel);
    let shown = Shown {
        wheel,
        hsv: picker.shown_hsv(),
        on_heart: picker.on_heart,
        ground: renderer.background(),
    };
    match &mut picker.drawn {
        Some(drawn) if registered => {
            if drawn.shown == shown {
                return false;
            }
            let mutator = drawn.marks.mutator(Some(&drawn.shown), &shown);
            app_scene.apply_overlay_mutator(OverlayRole::ColorPicker, &mutator);
            drawn.shown = shown;
        }
        drawn => {
            // What the hush spares is another wheel's until the view
            // names this one's target.
            renderer.set_hush(None);
            let marks = Marks::shape(&mut FontSystemLease::new("color_picker_flow::rebuild"));
            app_scene.register_overlay(OverlayRole::ColorPicker, marks.tree(&shown), Vec2::ZERO);
            *drawn = Some(Drawn { marks, shown });
        }
    }
    renderer.rebuild_overlay_scene_buffers(app_scene);
    renderer.set_hush(Some((wheel.center, wheel.disc())));
    true
}
