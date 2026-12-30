// SPDX-License-Identifier: MPL-2.0

//! The picker's open path: the standalone palette, and the widget half of
//! the contextual open, whose transaction its session begins first
//! (`session::open_contextual`).

use baumhard::flow::Rect;

use crate::application::color_picker::{ColorPickerState, OpenPicker, PickerMode};
use crate::application::renderer::Renderer;
use crate::application::scene_host::AppScene;

use super::rebuild::rebuild_color_picker_overlay;

/// Open the color picker in standalone mode — a persistent palette
/// that stays open until dismissed via `color picker off`.
#[cfg(not(target_arch = "wasm32"))]
pub(in crate::application::app) fn open_color_picker_standalone(
    state: &mut ColorPickerState,
    app_scene: &mut AppScene,
    renderer: &mut Renderer,
) {
    open_picker_inner(PickerMode::Standalone, None, state, app_scene, renderer);
}

/// The color the standalone palette opens on: red, full saturation,
/// full value.
#[cfg(not(target_arch = "wasm32"))]
const STANDALONE_SEED_HSV: (f32, f32, f32) = (0.0, 1.0, 1.0);

/// Open the wheel in `mode` and draw it: a contextual picker on the color
/// it is bound to (`seed_hsv`), the standalone palette on
/// [`STANDALONE_SEED_HSV`], beside `target_box`, the box on the window of
/// what it colors. Its glyphs are shaped here, once for as long
/// as it is open.
#[cfg(not(target_arch = "wasm32"))]
pub(in crate::application::app) fn open_picker_inner(
    mode: PickerMode,
    target_box: Option<Rect>,
    state: &mut ColorPickerState,
    app_scene: &mut AppScene,
    renderer: &mut Renderer,
) {
    let hsv = match &mode {
        PickerMode::Contextual { seed_hsv, .. } => *seed_hsv,
        PickerMode::Standalone => STANDALONE_SEED_HSV,
    };
    let mut picker = OpenPicker::new(mode, hsv);
    picker.target_box = target_box;
    *state = ColorPickerState::Open(Box::new(picker));
    rebuild_color_picker_overlay(state, app_scene, renderer);
}
