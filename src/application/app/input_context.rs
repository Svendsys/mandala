// SPDX-License-Identifier: MPL-2.0

//! Shared per-call context for the native event-loop dispatchers, and
//! the input arms every raw event enters through.
//!
//! Each handler reaches into the same mutable bundle on `InitState`.
//! `InputHandlerContext<'a>` borrows each persistent field as
//! `&'a mut T` so handlers can destructure it; per-event payloads stay
//! as separate function parameters. Built once per event in
//! [`super::run_native_init::InitState::input_context`].

#![cfg(not(target_arch = "wasm32"))]

use crate::application::platform::input::Modifiers as ModifiersState;

use crate::application::color_picker::ColorPickerState;
use crate::application::console::ConsoleState;
use crate::application::document::MindMapDocument;
use crate::application::keybinds::ResolvedKeybinds;
use crate::application::macros::MacroRegistry;
use crate::application::renderer::Renderer;
use crate::application::scene_host::AppScene;

use crate::application::platform::input::{ElementState, Key, MouseButton, MouseScrollDelta, TouchPhase};
use crate::application::platform::window::PhysicalPosition;

use crate::application::view::MapView;

use super::{event_cursor_moved, event_keyboard, event_mouse_click, DragState, InteractionMode, LastClick};

/// Borrowed view of the persistent state every interactive-path
/// dispatcher reads and writes. Built once per event by
/// [`crate::application::app::run_native_init::InitState::input_context`]
/// and passed to `handle_mouse_input`, `handle_cursor_moved`,
/// `handle_keyboard_input`, and `submit_line`.
///
/// The lifetime `'a` ties every field borrow to a single `&mut
/// InitState` — the struct is a re-packaging of existing borrows,
/// not a new owner of state.
pub(in crate::application::app) struct InputHandlerContext<'a> {
    /// The open map, or `None` before the first one is installed.
    pub document: &'a mut Option<MindMapDocument>,
    /// The map's view — the projector, the glyph layers, the overlays.
    /// `Some` exactly when `document` is.
    pub view: &'a mut Option<MapView>,
    /// The screen-space overlays' trees (console, color picker).
    pub app_scene: &'a mut AppScene,
    /// The active renderer.
    pub renderer: &'a mut Renderer,
    /// Current pointer / drag state machine.
    pub drag_state: &'a mut DragState,
    /// High-level interaction mode.
    pub interaction_mode: &'a mut InteractionMode,
    /// Console (slash-command overlay) state.
    pub console_state: &'a mut ConsoleState,
    /// Console command-history ring.
    pub console_history: &'a mut Vec<String>,
    /// Glyph-wheel color-picker state.
    pub color_picker_state: &'a mut ColorPickerState,
    /// The section text editor (`app::text_edit`).
    pub text_edit: &'a mut super::text_edit::TextEditor,
    /// The single-line editor (`app::single_line_edit`).
    pub single_line_edit: &'a mut super::single_line_edit::SingleLineEditor,
    /// Previous click (time, position, hit) for double-click detection.
    pub last_click: &'a mut Option<LastClick>,
    /// Last-known cursor position in screen space.
    pub cursor_pos: &'a mut (f64, f64),
    /// Modifier snapshot maintained by `ModifiersChanged` events.
    /// `&mut` only so an injected sample can hold its own modifiers
    /// for the one event it is (`Self::apply_injected`); no handler
    /// writes it.
    pub modifiers: &'a mut ModifiersState,
    /// Per-frame cursor-icon flag — flipped to "hand" over a node
    /// with an `on.click` verb by the cursor-move handler.
    pub cursor_is_hand: &'a mut bool,
    /// Last cursor icon written via `Window::set_cursor`. The
    /// cursor_moved handler skips the per-frame `set_cursor`
    /// when the desired icon equals this. Required because winit
    /// dedupes `set_cursor` only on macOS / X11; Windows + Wayland
    /// re-issue the underlying OS call every time.
    pub cursor_icon_last: &'a mut winit::window::CursorIcon,
    /// Whether the pointer is inside the window (`InitState`'s), which a
    /// gesture's end reads to release a hover the pointer left during
    /// it.
    pub pointer_inside: &'a mut bool,
    /// Resolved user keybinds. `&` (immutable) — no dispatch path
    /// mutates keybinds; query methods (`action_for_*`, `macro_for`,
    /// `edit_for`, `has_*`) are all `&self`. Track-C
    /// review reflagged the original `&mut` as dead.
    pub keybinds: &'a ResolvedKeybinds,
    /// Macro registry: the App and User tiers, loaded at startup.
    pub macros: &'a mut MacroRegistry,
    /// Edit registry: the App and User tiers and the handlers, loaded
    /// at startup (`application::edits`).
    pub edits: &'a crate::application::edits::EditRegistry,
    /// Presentation registry: the App and User tiers, loaded at startup
    /// (`application::presentations`).
    pub presentations: &'a crate::application::presentations::PresentationRegistry,
    /// Where a server-chosen screenshot lands, and the dir a
    /// caller-chosen path may overwrite into.
    pub artifacts: &'a mut crate::application::capture::artifacts::Artifacts,
    /// The frame-sequence recording in progress, for the console's
    /// `record` verb to start and stop.
    pub recorder: &'a mut crate::application::capture::record::Recorder,
    /// The freeze watchdog, for a screenshot to tick as it progresses
    /// and for a clock step to tick once per heartbeat.
    pub watchdog: &'a super::freeze_watchdog::FreezeWatchdog,
    /// What the app is shown in, which the cursor-move handler sets the
    /// cursor icon on — a no-op with no window (`app::shell`).
    pub shell: &'a super::shell::Shell,
    /// Touch gesture state machine (`super::touch_gesture`).
    pub touch_recognizer: &'a mut super::touch_gesture::TouchGestureRecognizer,
    /// The finger holding a resize handle or the color wheel, if one
    /// does: the one touch the recognizer is not fed (`super::touch_handle`).
    pub touch_handle: &'a mut super::touch_handle::HandleTouch,
    /// Raw input the IPC `input` family queued for the heartbeat
    /// (`format/ipc.md` §`input`). Always empty without `--ipc`.
    pub injected: &'a mut crate::application::ipc::injected::InjectedQueue,
    /// Set by `Action::Quit`: the loop ends at its next exit check
    /// (`app::pump::iterate`).
    pub quit_requested: &'a mut bool,
    /// The app clock every behavior reads (`crate::application::clock`).
    /// `&mut` because a `clock` console line can switch or step it.
    pub clock: &'a mut crate::application::clock::AppClock,
}

impl<'a> InputHandlerContext<'a> {
    /// The app as an IPC change event reads it
    /// ([`crate::application::ipc::events::Observed`]). A read-only
    /// view: it is what lets an observer run between the steps of a
    /// macro, from inside the funnel that is executing them.
    pub(in crate::application::app) fn observed(&self) -> crate::application::ipc::events::Observed<'_> {
        crate::application::ipc::events::Observed {
            document: self.document.as_ref(),
            feed: self
                .view
                .as_ref()
                .map_or(&crate::application::view::EMPTY_FEED, |view| view.pending_feed()),
            camera: self.renderer.camera(),
            mode: &*self.interaction_mode,
        }
    }

    /// Decompose into the cross-platform
    /// [`super::input_context_core::InputContextCore`] +
    /// native-only [`super::input_context_core::NativeContextExt`]
    /// pair the unified `dispatch_action` expects post-Track-C.
    /// Each returned view re-borrows from `self` so the original
    /// `InputHandlerContext` is borrowed as `&mut` for the
    /// duration; the views are dropped before the dispatcher
    /// returns. WASM constructs an `InputContextCore` directly via
    /// `WasmInputState::input_context_core` and passes `None` for
    /// the extension.
    ///
    /// `'s` is shorter than `'a` — the views borrow from `self`,
    /// not from the original outer borrow source.
    pub fn split_borrow<'s>(
        &'s mut self,
    ) -> (
        super::input_context_core::InputContextCore<'s>,
        super::input_context_core::NativeContextExt<'s>,
    ) {
        (
            super::input_context_core::InputContextCore {
                document: self.document.as_mut(),
                view: &mut *self.view,
                renderer: &mut *self.renderer,
                last_click: &mut *self.last_click,
                cursor_pos: &mut *self.cursor_pos,
                modifiers: &*self.modifiers,
                macros: &mut *self.macros,
                interaction_mode: &mut *self.interaction_mode,
                edits: self.edits,
                clock: &*self.clock,
                text_edit: &mut *self.text_edit,
                keybinds: self.keybinds,
            },
            super::input_context_core::NativeContextExt {
                drag_state: &mut *self.drag_state,
                console_state: &mut *self.console_state,
                console_history: &mut *self.console_history,
                color_picker_state: &mut *self.color_picker_state,
                cursor_is_hand: &mut *self.cursor_is_hand,
                cursor_icon_last: &mut *self.cursor_icon_last,
            },
        )
    }
}

impl InputHandlerContext<'_> {
    /// Translate a winit `Touch` event's phase, finger id and
    /// location into a recognizer step and run it. Takes the payload
    /// rather than the `Touch` struct so the IPC `input.touch`
    /// command reaches this same entry point (its `DeviceId` cannot
    /// be built outside winit). Returns true when the event drove any state
    /// transition or ran a gesture (the caller should request a
    /// redraw on true). Modifier state is fixed at all-false —
    /// touch devices have no modifier keys, and the keybind table's
    /// `LongPress` binding doesn't carry Ctrl/Shift/Alt either.
    ///
    /// **Long-press timing wake-up gap**: `tick` is called only
    /// from the events themselves (not on a wall-clock timer),
    /// so a finger held with literally zero `Moved` events
    /// between Started and Ended would miss the long-press
    /// emission. In practice touch hardware emits sub-pixel
    /// jitter `Moved` events constantly while a finger is down,
    /// so the gap is theoretical — and the recognizer refuses to
    /// call such a hold a tap either way, on the elapsed time
    /// rather than on the emission having happened. A future
    /// improvement would set `ControlFlow::WaitUntil(started_at +
    /// LONG_PRESS_MS)` from the recognizer's `OneFinger` state.
    ///
    /// Timed on the app clock (`AppClock::instant`), so under a
    /// virtual clock a long-press is virtual milliseconds held.
    pub(super) fn dispatch_touch_event(
        &mut self,
        phase: TouchPhase,
        id: u64,
        location: PhysicalPosition<f64>,
    ) -> bool {
        use super::touch_gesture::Phase;
        use super::touch_handle::{Held, TouchRoute};
        // Phase translation, recognizer ingest + tick, and the
        // routing of what it recognized are `cross_dispatch::pointer`'s
        // `drive_touch_event`; the browser runs the same body, and so
        // does `apply_touch_effect` below. What is native's own is the
        // `Dispatch` arm — it goes through `dispatch_action` so a
        // `NativeOnly` Action bound to a gesture (`EnterResizeMode`)
        // reaches its arm.
        let phase = super::dispatch::touch_phase(phase);
        let pos = (location.x, location.y);
        // A finger that starts a gesture on the open color wheel (#439)
        // or on a resize handle (#160) is the left button instead
        // (`touch_handle`), and never reaches the recognizer. What it
        // lands on is asked only of the one event that can claim.
        let recognizer_idle = self.touch_recognizer.is_idle();
        let lands_on = match phase == Phase::Started && recognizer_idle {
            true => self.finger_lands_on(pos),
            false => None,
        };
        match self.touch_handle.route(phase, id, recognizer_idle, lands_on) {
            TouchRoute::Recognizer => {}
            TouchRoute::Ignore => return false,
            TouchRoute::Held(Held::Handle, step) => return self.drive_handle_finger(step, location),
            TouchRoute::Held(Held::Wheel, step) => return self.drive_wheel_finger(step, location),
            TouchRoute::Held(Held::Heart, step) => return self.drive_heart_finger(step, location),
        }
        // No gesture recognized — but the recognizer may have moved
        // its internal state (e.g. Started → OneFinger). The caller
        // still wants a redraw on Started/Moved so any
        // cursor-following overlay updates.
        let idle_redraw = matches!(phase, Phase::Started | Phase::Moved);
        let Some(step) = super::dispatch::drive_touch_event(
            &mut *self.touch_recognizer,
            self.keybinds,
            phase,
            id,
            pos,
            // The app clock's instant: a long-press is a duration on
            // the same axis as every other behavior's timing.
            self.clock.instant(),
        ) else {
            return idle_redraw;
        };
        match step {
            super::dispatch::TouchStep::Dispatch(d) => {
                *self.cursor_pos = d.cursor_pos;
                let Some(a) = d.action else {
                    return idle_redraw;
                };
                let _ = super::dispatch::dispatch_action(a, self, None);
                true
            }
            // A tap beside the contextual wheel is the click beside it,
            // which cancels. The standalone palette lets that click
            // reach the canvas, whose tap is the arm below.
            super::dispatch::TouchStep::Effect(super::dispatch::TouchEffect::TapSelect { .. })
                if self.color_picker_state.is_open() && !self.color_picker_state.is_standalone() =>
            {
                self.click_at(location);
                true
            }
            super::dispatch::TouchStep::Effect(effect) => {
                let (mut core, _native) = self.split_borrow();
                super::dispatch::apply_touch_effect(effect, &mut core);
                true
            }
        }
    }

    /// What a finger at `pos` (surface pixels) lands on that it then
    /// holds: the open color wheel, which is over the map, or a resize
    /// handle. The handles are out of reach while a contextual wheel is
    /// open, as they are for the mouse: a press beside it cancels it.
    fn finger_lands_on(&self, pos: (f64, f64)) -> Option<super::touch_handle::Held> {
        use super::touch_handle::Held;
        use crate::application::color_picker::PickerHit;
        if let Some(wheel) = self.color_picker_state.as_open().and_then(|picker| picker.wheel) {
            match wheel.hit(glam::Vec2::new(pos.0 as f32, pos.1 as f32)) {
                PickerHit::Commit => return Some(Held::Heart),
                PickerHit::Value(_) | PickerHit::DragAnchor => return Some(Held::Wheel),
                PickerHit::Outside if !self.color_picker_state.is_standalone() => return None,
                PickerHit::Outside => {}
            }
        }
        self.finger_lands_on_resize_handle(pos).then_some(Held::Handle)
    }

    /// True when a finger at `pos` (surface pixels) lands on a resize
    /// handle — the resize mode's, which only that mode shows — the same
    /// question a left press asks of the handle chrome
    /// (`MapView::handle_at`), so a finger and a mouse cannot disagree
    /// about what is a handle.
    fn finger_lands_on_resize_handle(&self, pos: (f64, f64)) -> bool {
        use crate::application::view::handles::Handle;
        if !matches!(*self.interaction_mode, super::InteractionMode::Resize { .. }) {
            return false;
        }
        let canvas = self.renderer.screen_to_canvas(pos.0 as f32, pos.1 as f32);
        self.view.as_ref().is_some_and(|view| {
            matches!(
                view.handle_at(canvas, super::handle_tolerance(self.renderer)),
                Some(Handle::Node { .. } | Handle::Section { .. })
            )
        })
    }

    /// Run a handle finger's step as the left-button events it stands
    /// for, through the same `on_*` entry points a mouse reaches: the
    /// press grabs the handle, the moves begin and drive the resize's
    /// transaction (`app::live`), and the lift commits it, one history
    /// entry. An OS cancel ends the drag state with no release, which
    /// cancels the transaction (`DragState::end_without_release`), and
    /// moves no pointer. Returns whether to request a redraw.
    fn drive_handle_finger(
        &mut self,
        step: super::touch_handle::HandleStep,
        location: PhysicalPosition<f64>,
    ) -> bool {
        use super::touch_handle::HandleStep;
        let button = match step {
            HandleStep::Cancel => {
                let was_idle = matches!(*self.drag_state, DragState::None);
                self.drag_state.end_without_release(self.document.as_mut());
                return !was_idle;
            }
            HandleStep::Move => return self.on_cursor_moved(location),
            HandleStep::Press => ElementState::Pressed,
            HandleStep::Release => ElementState::Released,
        };
        self.on_cursor_moved(location);
        self.on_mouse_input(button, MouseButton::Left)
    }

    /// Run a step of a finger on the color wheel (#439) as the left
    /// button's, through the entry points a mouse reaches: it picks and
    /// slides, or moves the wheel by its empty ground. Its lift leaves no
    /// hover, and an OS cancel ends the gesture with the wheel open and
    /// nothing committed. Returns whether to request a redraw.
    fn drive_wheel_finger(
        &mut self,
        step: super::touch_handle::HandleStep,
        location: PhysicalPosition<f64>,
    ) -> bool {
        use super::color_picker_flow::{end_color_picker_gesture, lift_from_color_picker};
        use super::touch_handle::HandleStep;
        match step {
            HandleStep::Press => {
                self.on_cursor_moved(location);
                self.on_mouse_input(ElementState::Pressed, MouseButton::Left)
            }
            HandleStep::Move => self.on_cursor_moved(location),
            HandleStep::Release => {
                self.on_cursor_moved(location);
                let redraw = self.on_mouse_input(ElementState::Released, MouseButton::Left);
                lift_from_color_picker(self.color_picker_state) || redraw
            }
            HandleStep::Cancel => {
                let ended = end_color_picker_gesture(self.color_picker_state);
                lift_from_color_picker(self.color_picker_state) || ended
            }
        }
    }

    /// Run a step of a finger that landed on the wheel's heart (#439). A
    /// mouse commits where it presses; a finger covers what it presses,
    /// so its click is made where it lifts, and only if that is the
    /// heart. Until then the heart shows whether it would be. Returns
    /// whether to request a redraw.
    fn drive_heart_finger(
        &mut self,
        step: super::touch_handle::HandleStep,
        location: PhysicalPosition<f64>,
    ) -> bool {
        use super::color_picker_flow::{hold_color_picker_heart, lift_from_color_picker};
        use super::touch_handle::HandleStep;
        let over = match step {
            HandleStep::Cancel => false,
            _ => hold_color_picker_heart((location.x, location.y), self.color_picker_state),
        };
        if matches!(step, HandleStep::Press | HandleStep::Move) {
            return true;
        }
        if over {
            self.click_at(location);
        }
        lift_from_color_picker(self.color_picker_state);
        true
    }

    /// A left click at `location`, through the entry points a mouse
    /// reaches.
    fn click_at(&mut self, location: PhysicalPosition<f64>) {
        self.on_cursor_moved(location);
        self.on_mouse_input(ElementState::Pressed, MouseButton::Left);
        self.on_mouse_input(ElementState::Released, MouseButton::Left);
    }

    /// `WindowEvent::MouseInput`. Returns whether to request a redraw.
    ///
    /// This, the three `on_*` methods below and
    /// [`Self::dispatch_touch_event`] are winit's `handle_event` input
    /// arms, lifted out so the IPC `input` family reaches the handlers
    /// through the same bodies a winit event does (`format/ipc.md`
    /// §`input`): from here down, nothing can tell the two apart — and
    /// with no window (`--headless`) they are the only way input
    /// arrives at all. They live on the context rather than on
    /// `InitState` so the heartbeat (`app::heartbeat`) reaches them from
    /// wherever it runs — either driver's loop, or a `clock step` inside
    /// a console line.
    pub(super) fn on_mouse_input(&mut self, state: ElementState, button: MouseButton) -> bool {
        event_mouse_click::handle_mouse_input(state, button, self);
        event_cursor_moved::release_hover_if_outside(self);
        true
    }

    /// `WindowEvent::MouseWheel`. Returns whether to request a redraw.
    pub(super) fn on_mouse_wheel(&mut self, delta: MouseScrollDelta) -> bool {
        let scroll_y = crate::application::app::wheel_lines(delta);
        // While the console is open, the wheel scrolls the
        // scrollback rather than zooming the canvas — mouse
        // events should follow keyboard focus. Fractional
        // deltas accumulate via `accumulate_wheel_lines` so
        // sub-line-per-tick scrolls don't round to zero.
        if self.console_state.is_open() {
            let lines = if let crate::application::console::ConsoleState::Open { wheel_accum, .. } =
                &mut *self.console_state
            {
                crate::application::app::console_input::accumulate_wheel_lines(wheel_accum, scroll_y as f32)
            } else {
                0
            };
            if lines == 0 {
                return false;
            }
            crate::application::app::console_input::scroll_console_by_lines(self.console_state, lines);
            if let Some(doc) = self.document.as_ref() {
                crate::application::app::console_input::rebuild_console_overlay(
                    self.console_state,
                    doc,
                    self.app_scene,
                    self.renderer,
                    self.keybinds,
                );
            }
            return true;
        }
        // Wheel zoom is routed through `dispatch_action` so
        // users can rebind `WheelUp` / `WheelDown` to any
        // Action (or unbind them entirely). Defaults bind
        // both to `ZoomIn` / `ZoomOut`. If the user
        // explicitly clears the bindings, wheel events are
        // silently ignored.
        let gesture_name = crate::application::app::wheel_gesture(scroll_y).key_name();
        // `action_for_gesture` falls back to the unmodified
        // binding when no exact-modifier match exists, so
        // `Ctrl+Wheel` keeps zooming even though only
        // `WheelUp` / `WheelDown` are bound in defaults —
        // pre-branch behavior was modifier-agnostic and
        // we preserve it here without forcing every user
        // to enumerate modifier permutations.
        let action = self.keybinds.action_for_gesture(
            gesture_name,
            self.modifiers.control_key(),
            self.modifiers.shift_key(),
            self.modifiers.alt_key(),
        );
        let Some(a) = action else {
            return false;
        };
        let _ = crate::application::app::dispatch::dispatch_action(a, self, None);
        true
    }

    /// `WindowEvent::CursorMoved`. Returns whether to request a redraw.
    pub(super) fn on_cursor_moved(&mut self, position: PhysicalPosition<f64>) -> bool {
        let shell = self.shell;
        let hover_changed = event_cursor_moved::handle_cursor_moved(position, shell, self);
        // A move that neither drags nor moves the hover changes no
        // pixels — no redraw needed. An active drag (a pan, a rubber
        // band) requires a fresh frame so the camera or the band tracks
        // the cursor; a hover that changed may have started or stopped
        // what its node's verb plays.
        hover_changed || !matches!(*self.drag_state, DragState::None)
    }

    /// `WindowEvent::CursorLeft`: the hover is released when no gesture
    /// runs. Returns whether to request a redraw: whether the hover
    /// changed, which may have stopped what its verb plays.
    pub(super) fn on_cursor_left(&mut self) -> bool {
        event_cursor_moved::handle_cursor_left(self)
    }

    /// `WindowEvent::CursorEntered`: the pointer is inside again. Nothing
    /// to draw; the next move decides the hover.
    pub(super) fn on_cursor_entered(&mut self) -> bool {
        *self.pointer_inside = true;
        false
    }

    /// `WindowEvent::KeyboardInput`. A press reaches the full
    /// handler; a release only ends a pan the key holds, which
    /// changes no pixels. Returns whether to request a redraw.
    pub(super) fn on_keyboard_input(&mut self, logical_key: Key, state: ElementState) -> bool {
        if state != ElementState::Pressed {
            event_keyboard::handle_key_release(&logical_key, self);
            // A release can end a pan the key held: a hover the pointer
            // left during it is released now.
            return event_cursor_moved::release_hover_if_outside(self);
        }
        event_keyboard::handle_keyboard_input(logical_key, self);
        event_cursor_moved::release_hover_if_outside(self);
        true
    }

    /// `WindowEvent::Focused(false)`: the window may never deliver the
    /// release any in-flight gesture is waiting for, so resolve them
    /// all now (#153) rather than leave one unreachable: the drag state
    /// ends at `None`, a drag that edits the map canceled
    /// (`DragState::end_without_release`). Returns whether to request a
    /// redraw.
    pub(super) fn on_focus_lost(&mut self) -> bool {
        // A finger holding a resize handle or the wheel loses its claim
        // with the drag it was driving, which the lines below end.
        self.touch_handle.forget();
        super::color_picker_flow::end_color_picker_gesture(self.color_picker_state);
        super::color_picker_flow::lift_from_color_picker(self.color_picker_state);
        let was_idle = matches!(*self.drag_state, DragState::None);
        self.drag_state.end_without_release(self.document.as_mut());
        let released = event_cursor_moved::release_hover_if_outside(self);
        !was_idle || released
    }
}
