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

use std::time::Duration;

use web_time::Instant;

use crate::application::app::animation::{self, WakeTimer};
use crate::application::app::step::Beat;
use crate::application::platform::timer::Timer;

use super::ipc::IpcHost;
use super::Borrowed;

/// The armed timer, and the wall instant it fires at.
pub(super) struct Wake {
    fires_at: Instant,
    _timer: Timer,
}

impl IpcHost {
    /// Arm the timer at the next absent instance's end, keep it or clear
    /// it, as [`animation::wake_timer`] says. O(the instances).
    pub(super) fn arm_wake(&self) {
        let wait_ms = self
            .input
            .borrow()
            .as_ref()
            .and_then(|input| animation::wakes_in_ms(Some(&input.document), &input.clock));
        let now = Instant::now();
        let mut armed = self.wake.borrow_mut();
        match animation::wake_timer(armed.as_ref().map(|wake| wake.fires_at), wait_ms, now) {
            WakeTimer::Keep => {}
            WakeTimer::Clear => *armed = None,
            WakeTimer::Set(delay_ms) => {
                let host = self.clone();
                *armed = Timer::after(delay_ms, move || host.on_wake()).map(|timer| Wake {
                    fires_at: now + Duration::from_millis(delay_ms),
                    _timer: timer,
                });
            }
        }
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
