// SPDX-License-Identifier: MPL-2.0

//! The animation tick: what one frame owes the animations running on
//! the map, on both targets (V1-D1; design §10.1, §9).
//!
//! A frame has an input-driven half and a time-driven half
//! (`app::heartbeat`); this is part of the time-driven half, and one
//! body for both targets, so they cannot advance an animation
//! differently. Native's frame runs it from the event loop and from a
//! clock step's heartbeats (`heartbeat`), the browser's from
//! `WindowEvent::RedrawRequested` and its own step (`run_wasm`).
//!
//! Three decisions live here so the targets cannot make them apart:
//! [`tick`] is *what* a frame does for the animations,
//! [`keeps_ticking`] is *whether the loop owes another frame* for
//! them, and [`wakes_in_ms`] is *when an idle loop must tick with no
//! frame owed*. Native's `needs_continuation` and the browser's "ask for
//! the next frame" both read the second; native's `pump` deadline and
//! the browser's timer (`run_wasm::wake`) the third.
//!
//! **Why an idle loop wakes at all.** A presentation instance none of
//! whose elements is in the map is drawn nowhere, so it owes no frame,
//! but its time runs on and it still ends, which `presentation_stopped`
//! reports. Were the end found only when something else reads the time,
//! a client waiting for that event on an app nobody touches would wait
//! for good. So the loop sleeps until the end, ticks once, and sleeps
//! again. Under a virtual clock no wall-clock instant brings the end
//! closer: the heartbeats of a step tick through it.
//!
//! Two kinds of animation run here, on the one clock: an animated edit
//! ([`MindMapDocument::tick_animation`]), which ends in a history
//! entry, and the presentation instances
//! ([`MindMapDocument::tick_presentations`]), which never change the
//! map (design §10).

use std::time::Duration;

use web_time::Instant;

use super::dispatch::families::edits::Drawn;
use super::dispatch::families::verbs::Host;
use crate::application::clock::{AppClock, ClockMode};
use crate::application::document::MindMapDocument;
use crate::application::edits::EditRegistry;

/// Write every running animation at the clock's reading: first the map
/// verbs a `wait` suspended go on with their steps (`families::verbs`),
/// each at the time its wait ends — which may start a presentation or an
/// edit there — then the presentation instances, then the animated edit,
/// whose write goes through the writer's funnel and so leaves the
/// instances on top where they now are. `drawn` is where the map is
/// drawn, which a verb's edit step reads; `edits` the edits' tiers.
/// Returns whether anything was written: the caller's view sync then
/// draws it (`view::MapView::sync`, from the change feed and the
/// presentations' epoch). Nothing runs with no document or no animation.
pub(super) fn tick(
    document: Option<&mut MindMapDocument>,
    drawn: &mut dyn Drawn,
    edits: &EditRegistry,
    clock: &AppClock,
) -> bool {
    document.is_some_and(|doc| {
        let now_ms = clock.now_ms();
        let ran = Host {
            doc: &mut *doc,
            drawn,
            edits,
        }
        .tick(now_ms);
        let presented = doc.tick_presentations(now_ms);
        let edited = doc.tick_animation(now_ms);
        ran || presented || edited
    })
}

/// Whether a running animation owes the loop another frame: an animated
/// edit is running, a presentation instance is on its way in or out or
/// is over and still to be taken off, or a verb waits on the clock to go
/// on (`MindMapDocument::animations_moving`),
/// and the clock moves on its own. One that holds at its end owes
/// nothing, and neither does one none of whose elements is in the map,
/// whose end is [`wakes_in_ms`]'s. Under a virtual clock the frames that
/// advance an animation are a step's, so it keeps nothing awake.
pub(super) fn keeps_ticking(document: Option<&MindMapDocument>, clock: &AppClock) -> bool {
    document.is_some_and(MindMapDocument::animations_moving) && clock.mode() == ClockMode::Real
}

/// How long an idle loop may sleep before [`tick`] must run though no
/// frame is owed, in milliseconds: until the next presentation instance
/// that is absent from the map ends
/// (`Document::absent_presentation_ends_ms`); `0.0` for one that has.
/// `None` when none will end by itself, and under a virtual clock, whose
/// time only a step moves. O(the instances).
pub(super) fn wakes_in_ms(document: Option<&MindMapDocument>, clock: &AppClock) -> Option<f64> {
    if clock.is_virtual() {
        return None;
    }
    let ends_ms = document?.doc().absent_presentation_ends_ms()?;
    Some((ends_ms - clock.now_ms()).max(0.0))
}

/// What the browser does with the timer that wakes its idle page.
#[cfg_attr(
    not(any(target_arch = "wasm32", test)),
    expect(
        dead_code,
        reason = "native sleeps to `wake_at`; the host's tests hold the browser's rule"
    )
)]
#[derive(Debug, PartialEq, Eq)]
pub(super) enum WakeTimer {
    /// Leave it as it is.
    Keep,
    /// Arm none, and clear one that is armed.
    Clear,
    /// Arm it, anew, this many milliseconds from now.
    Set(u64),
}

/// The browser's [`WakeTimer`], from the wall instant `armed` fires at,
/// if one is armed, and the wait wanted `now` ([`wakes_in_ms`]). The
/// wait is rounded up, so that the timer fires at the end and not just
/// before, and held to what `setTimeout` takes; the timer then wakes
/// early and is armed again. An armed timer is kept only if it fires
/// within a millisecond of that: app time and wall time part whenever
/// the clock is stepped, so the same end can be due sooner than it was.
#[cfg_attr(
    not(any(target_arch = "wasm32", test)),
    expect(
        dead_code,
        reason = "native sleeps to `wake_at`; the host's tests hold the browser's rule"
    )
)]
pub(super) fn wake_timer(armed: Option<Instant>, wait_ms: Option<f64>, now: Instant) -> WakeTimer {
    let Some(wait_ms) = wait_ms else {
        return WakeTimer::Clear;
    };
    let delay_ms = wait_ms.ceil().min(f64::from(i32::MAX)) as u64;
    let due = now + Duration::from_millis(delay_ms);
    let kept = armed.is_some_and(|at| at.max(due).duration_since(at.min(due)) <= Duration::from_millis(1));
    if kept {
        WakeTimer::Keep
    } else {
        WakeTimer::Set(delay_ms)
    }
}

/// [`wakes_in_ms`] as the instant native's loop sleeps until: on a real
/// clock app time runs at the wall clock's rate.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn wake_at(document: Option<&MindMapDocument>, clock: &AppClock) -> Option<std::time::Instant> {
    let wait = std::time::Duration::from_secs_f64(wakes_in_ms(document, clock)? / 1000.0);
    Some(std::time::Instant::now() + wait)
}
