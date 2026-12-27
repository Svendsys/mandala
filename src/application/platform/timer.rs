// SPDX-License-Identifier: MPL-2.0

//! The browser's timer: a task the page runs later, with no frame and
//! no event behind it. What native's loop does by sleeping until an
//! instant (`app::pump::Next::Until`).

#![cfg(target_arch = "wasm32")]

use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;

/// A `setTimeout` kept alive until it fires or is dropped, which
/// clears it.
pub(crate) struct Timer {
    handle: i32,
    _closure: Closure<dyn FnMut()>,
}

impl Timer {
    /// `f` in `delay_ms`, on the window's timer.
    pub(crate) fn after(delay_ms: u64, f: impl FnMut() + 'static) -> Option<Timer> {
        let closure = Closure::<dyn FnMut()>::new(f);
        let handle = web_sys::window()?
            .set_timeout_with_callback_and_timeout_and_arguments_0(
                closure.as_ref().unchecked_ref(),
                i32::try_from(delay_ms).unwrap_or(i32::MAX),
            )
            .ok()?;
        Some(Timer {
            handle,
            _closure: closure,
        })
    }
}

impl Drop for Timer {
    fn drop(&mut self) {
        if let Some(window) = web_sys::window() {
            window.clear_timeout_with_handle(self.handle);
        }
    }
}
