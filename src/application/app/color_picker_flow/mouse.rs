// SPDX-License-Identifier: MPL-2.0

//! The pointer over an open picker: it moves the gesture of a held button
//! on, and otherwise previews the color it is over. The picked `hue_deg`,
//! `sat` and `val` change by a press and its slide, never by a hover. The
//! frame's drain draws and stages what either of them changed
//! (`session::drain`).

/// The pointer moved to `cursor_pos` over the open picker.
///
/// - **A button is held**: its [`PickerGesture`] goes on, wherever the
///   pointer is — a slide picks in the zone it began in, a move carries
///   the wheel, a resize scales it.
/// - **None is**: `hover_preview` is the color under the pointer, if it is
///   over a value, and `on_heart` whether it is over the heart.
///
/// Returns whether the picker took the move. `false`, which hands it to
/// the canvas, only for a closed picker and for a pointer outside the
/// standalone palette's disc: the palette stands beside ordinary work, so
/// the canvas under it keeps its own hover. O(1).
///
/// [`PickerGesture`]: crate::application::color_picker::PickerGesture
#[cfg(not(target_arch = "wasm32"))]
pub(in crate::application::app) fn handle_color_picker_mouse_move(
    cursor_pos: (f64, f64),
    state: &mut crate::application::color_picker::ColorPickerState,
) -> bool {
    use crate::application::color_picker::{PickerGesture, PickerHit, SIZE_SCALES};

    let is_standalone = state.is_standalone();
    let Some(picker) = state.as_open_mut() else {
        return false;
    };
    let Some(wheel) = picker.wheel else {
        return false;
    };
    let cursor = glam::Vec2::new(cursor_pos.0 as f32, cursor_pos.1 as f32);
    let picked = (picker.hue_deg, picker.sat, picker.val);
    if let Some(gesture) = picker.gesture {
        match gesture {
            PickerGesture::Pick(zone) => {
                (picker.hue_deg, picker.sat, picker.val) = wheel.pick(zone, cursor, picked);
            }
            PickerGesture::Move { grab_offset } => picker.center_override = Some(cursor + grab_offset),
            PickerGesture::Resize {
                anchor,
                anchor_radius,
                anchor_scale,
            } => {
                let further = cursor.distance(anchor) / anchor_radius;
                let scale = (anchor_scale * further).clamp(*SIZE_SCALES.start(), *SIZE_SCALES.end());
                picker.size_scale = Some(scale);
            }
        }
        return true;
    }
    let hit = wheel.hit(cursor);
    picker.on_heart = hit == PickerHit::Commit;
    picker.hover_preview = match hit {
        PickerHit::Value(zone) => Some(wheel.pick(zone, cursor, picked)),
        PickerHit::Commit | PickerHit::DragAnchor | PickerHit::Outside => None,
    };
    !(is_standalone && hit == PickerHit::Outside)
}
