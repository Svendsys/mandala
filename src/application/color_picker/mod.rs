// SPDX-License-Identifier: MPL-2.0

//! The color wheel: a mandala of positioned glyphs, drawn over the hushed
//! map (#434). Outside in, the trail of brightness dots round the foot,
//! the ring of 24 letters, one to a hue, the rosette, whose angle is the
//! hue and whose distance from the center is the saturation, and the
//! heart `☸`, which shows the color, with its hex value under it.
//!
//! The wheel lies on the window by one pure geometry ([`Wheel`]), which
//! the drawing ([`Shown`], [`Marks`]) and the hit test read alike. A hover
//! previews the color under the pointer, a press picks it and slides on,
//! and a press on the heart commits. By keyboard, h/H turn the hue, s/S
//! the saturation, v/V the brightness, Enter commits and Esc cancels.
//!
//! **The contextual picker is a transaction** (V1-C7, #248;
//! `app::color_picker_flow`): opening it is `Document::begin`, each
//! hover or pick stages the color op for its target once a frame, the
//! ☸ click commits and a close or cancel cancels. The standalone
//! palette holds no transaction: its ☸ click is one `apply`. This module
//! is the widget — its geometry, its glyphs, its modal state — and
//! nothing in it reads or writes the document.

mod clipboard;
mod look;
mod marks;
mod state;
pub(super) mod wheel;

#[cfg(test)]
mod tests;

// The picker's clipboard answers, read by native's key flow
// (`app::color_picker_flow`): the browser has no picker key flow.
#[cfg(not(target_arch = "wasm32"))]
pub use clipboard::{ClipboardContent, Outcome};
// Native-only surface — consumed exclusively by `app/color_picker_flow/`
// and native's event loop. WASM has no inline color-picker modal yet, so
// the symbols below have no reachable consumer there.
#[cfg(not(target_arch = "wasm32"))]
pub use look::Shown;
#[cfg(not(target_arch = "wasm32"))]
pub use marks::Marks;
#[cfg(not(target_arch = "wasm32"))]
pub use state::{
    request_error_flash, ColorPickerState, Drawn, FlashKind, OpenPicker, PickerGesture, PickerMode,
    PickerTarget,
};
#[cfg(not(target_arch = "wasm32"))]
pub use wheel::{PickerHit, Wheel, SIZE_SCALES};
