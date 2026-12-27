// SPDX-License-Identifier: MPL-2.0

//! The browser's wake with no frame owed: a timer armed at the end of
//! the next presentation instance none of whose elements is in the map
//! (`app::animation::wakes_in_ms`, which says why an idle app wakes for
//! it). The peer of native's `Iteration::deadline`.
//!
//! **When it is armed.** Whatever starts, stops, removes or brings back
//! an instance is a window event, a frame, an IPC pump or this timer
//! itself, so each of them arms it as it ends ([`IpcHost::arm_wake`]):
//! the pump, which every frame ends in and this timer too, and
//! `WasmApp::handle_window_event`.
//!
//! **Re-borrow contract.** The timer is a task of its own and never runs
//! inside a handler, a frame or a pump; it borrows the cells as a
//! handler does and releases them before it pumps.

#![cfg(target_arch = "wasm32")]

use crate::application::app::animation;
use crate::application::app::step::Beat;
use crate::application::platform::timer::Timer;

use super::ipc::IpcHost;
use super::Borrowed;

/// The armed timer, and the clock reading it was armed for: the end of
/// an absent instance (`Document::absent_presentation_ends_ms`).
pub(super) struct Wake {
    ends_ms: f64,
    _timer: Timer,
}

impl IpcHost {
    /// Arm the timer at the next absent instance's end, unless it is
    /// armed for that already; clear it when nothing is to be woken for.
    /// O(the instances).
    pub(super) fn arm_wake(&self) {
        let due = self.input.borrow().as_ref().and_then(|input| {
            let wait_ms = animation::wakes_in_ms(Some(&input.document), &input.clock)?;
            Some((input.document.doc().absent_presentation_ends_ms()?, wait_ms))
        });
        let mut armed = self.wake.borrow_mut();
        let Some((ends_ms, wait_ms)) = due else {
            *armed = None;
            return;
        };
        if armed.as_ref().is_some_and(|wake| wake.ends_ms == ends_ms) {
            return;
        }
        let host = self.clone();
        // Rounded up, so that it fires at the end and not just before.
        *armed = Timer::after(wait_ms.ceil() as u64, move || host.on_wake()).map(|timer| Wake {
            ends_ms,
            _timer: timer,
        });
    }

    /// The timer fired: bring the animations to the clock, so that the
    /// instance that ended is taken off and its end noted, and let the
    /// view and the event stream take the note. It asks for a frame only
    /// when the view changed, which the end of an instance nothing of
    /// which is drawn does not do. The pump arms the next timer.
    fn on_wake(&self) {
        *self.wake.borrow_mut() = None;
        if let (Some(input), Some(renderer)) = (
            self.input.borrow_mut().as_mut(),
            self.renderer.borrow_mut().as_mut(),
        ) {
            let mut borrowed = Borrowed {
                input,
                renderer,
                keybinds: &self.keybinds,
            };
            if Beat::Loop.moves_time(&borrowed.input.clock) {
                borrowed.tick_animations();
            }
            if borrowed.sync_view() {
                borrowed.input.redraw_owed = true;
                borrowed.renderer.request_redraw();
            }
        }
        self.pump();
    }
}
