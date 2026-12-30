// SPDX-License-Identifier: MPL-2.0

//! Click dispatch + gesture end: LMB/RMB hit-test routing, wheel
//! commit, standalone selection commit, drag-anchor gesture start,
//! and mouse-up gesture release.

use crate::application::keybinds::Action;
use crate::application::platform::input::MouseButton;

/// What the caller should do with a press the picker was offered.
///
/// The commit / cancel effects are user-named, so they are Actions
/// dispatched through the §3 funnel by the caller rather than run
/// here — the same shape `event_mouse_click.rs` already uses for
/// the text editor's click-outside `Action::TextEditCommit`. That
/// keeps this router renderer-free and keeps one implementation of
/// each picker effect (the `dispatch_action` arm).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::application::app) enum PickerClick {
    /// Fully handled inside the picker (a value picked, a gesture
    /// begun, a right press swallowed). Stop dispatching the press.
    Consumed,
    /// Not the picker's press — let it reach the canvas.
    FallThrough,
    /// A user-named effect: dispatch this Action through
    /// `dispatch_action`, then treat the press as consumed.
    Dispatch(Action),
}

/// The route a press takes when the hit alone decides it — no
/// picker state is mutated on the way. `None` means the hit is one
/// of the in-place ones (a value to pick, the ground to drag): the
/// caller applies it and reports
/// [`PickerClick::Consumed`].
///
/// Split out of [`handle_color_picker_click`] because these are the
/// branches that decide whether a press reaches the funnel, reaches
/// the canvas, or is swallowed — and they read only `(hit, button,
/// is_standalone)`, so they are testable without a wheel or a
/// renderer.
#[cfg(not(target_arch = "wasm32"))]
pub(in crate::application::app) fn terminal_route_for_hit(
    hit: crate::application::color_picker::PickerHit,
    button: MouseButton,
    is_standalone: bool,
) -> Option<PickerClick> {
    use crate::application::color_picker::PickerHit;

    // RMB outside the DragAnchor region is a no-op for now — only
    // the disc's empty ground acts as a resize handle. That keeps
    // the gesture predictable: RMB on a value or the heart
    // doesn't accidentally resize while the user is also reading
    // the live preview. In Standalone mode we fall through so
    // the RMB can reach any future right-click menu on the canvas.
    if button == MouseButton::Right && !matches!(hit, PickerHit::DragAnchor) {
        return Some(if is_standalone {
            PickerClick::FallThrough
        } else {
            PickerClick::Consumed
        });
    }
    match hit {
        PickerHit::Outside => Some(if is_standalone {
            // Standalone mode: the persistent palette only closes
            // via `color picker off`. Don't consume the click — let
            // it flow through to the canvas so the user can still
            // select nodes, create edges, etc.
            PickerClick::FallThrough
        } else {
            // Contextual mode: click outside cancels. Same
            // user-named effect the Esc key names, so it goes out
            // as `Action::PickerCancel` and the funnel runs it.
            PickerClick::Dispatch(Action::PickerCancel)
        }),
        // The heart ☸ is the mouse spelling of
        // `Action::PickerCommit`; the funnel arm picks Standalone
        // (fan out across the selection, stay open) vs. Contextual
        // (write the bound target, close), so the branch lives in
        // exactly one place.
        PickerHit::Commit => Some(PickerClick::Dispatch(Action::PickerCommit)),
        PickerHit::Value(_) | PickerHit::DragAnchor => None,
    }
}

/// A press on the open picker. What it was on decides:
///
/// - **A value** — the left button picks it into `hue_deg`, `sat` and
///   `val` and begins a slide ([`PickerGesture::Pick`]), which picks on in
///   the same zone until the button is let go. The wheel stays open.
/// - **The heart** ☸ — `Action::PickerCommit` out to the funnel, whose
///   arm knows what that is in either mode.
/// - **The disc's empty ground** — the left button moves the wheel, the
///   right one resizes it, until the button is let go.
/// - **Outside** — `Action::PickerCancel` for a contextual picker, and
///   the canvas's press for the standalone palette, which stands beside
///   ordinary work.
///
/// [`end_color_picker_gesture`] ends each of the gestures. O(1).
///
/// [`PickerGesture::Pick`]: crate::application::color_picker::PickerGesture::Pick
#[cfg(not(target_arch = "wasm32"))]
pub(in crate::application::app) fn handle_color_picker_click(
    cursor_pos: (f64, f64),
    button: MouseButton,
    state: &mut crate::application::color_picker::ColorPickerState,
) -> PickerClick {
    use crate::application::color_picker::{PickerGesture, PickerHit};

    let is_standalone = state.is_standalone();
    let Some(picker) = state.as_open_mut() else {
        return PickerClick::FallThrough;
    };
    let Some(wheel) = picker.wheel else {
        return PickerClick::FallThrough;
    };
    let cursor = glam::Vec2::new(cursor_pos.0 as f32, cursor_pos.1 as f32);
    let hit = wheel.hit(cursor);
    if let Some(route) = terminal_route_for_hit(hit, button, is_standalone) {
        return route;
    }
    picker.gesture = Some(match (hit, button) {
        (PickerHit::Value(zone), _) => {
            (picker.hue_deg, picker.sat, picker.val) =
                wheel.pick(zone, cursor, (picker.hue_deg, picker.sat, picker.val));
            picker.hover_preview = None;
            PickerGesture::Pick(zone)
        }
        (_, MouseButton::Left) => PickerGesture::Move {
            grab_offset: wheel.center - cursor,
        },
        (_, MouseButton::Right) => PickerGesture::Resize {
            anchor_radius: cursor.distance(wheel.center).max(wheel.heart_side()),
            anchor_scale: picker.size_scale,
        },
        _ => return PickerClick::FallThrough,
    });
    PickerClick::Consumed
}

/// End an active picker gesture. Called on mouse-up while the
/// picker is open. Returns `true` if a gesture was active and the
/// caller should treat the release as consumed. Returns `false`
/// when no gesture was active (e.g. Standalone-mode press that
/// fell through to the canvas) so the release also falls through.
#[cfg(not(target_arch = "wasm32"))]
pub(in crate::application::app) fn end_color_picker_gesture(
    state: &mut crate::application::color_picker::ColorPickerState,
) -> bool {
    use crate::application::color_picker::OpenPicker;
    if let Some(OpenPicker { gesture, .. }) = state.as_open_mut() {
        let was_active = gesture.is_some();
        *gesture = None;
        was_active
    } else {
        false
    }
}

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod tests {
    //! The press route table. Every branch that decides whether a
    //! press reaches the §3 funnel, reaches the canvas, or is
    //! swallowed — none of which needs a wheel, a document or a
    //! renderer, so the renderer-free tier (§T8) reaches every one.

    use super::*;
    use crate::application::color_picker::wheel::Zone;
    use crate::application::color_picker::PickerHit;

    /// LMB on the heart ☸ is the mouse spelling of
    /// `Action::PickerCommit` and must reach the funnel in **both**
    /// modes — the arm, not this router, picks Standalone
    /// (fan-out, stay open) vs. Contextual (bound target, close).
    #[test]
    fn test_commit_hit_dispatches_picker_commit_in_both_modes() {
        for standalone in [false, true] {
            assert_eq!(
                terminal_route_for_hit(PickerHit::Commit, MouseButton::Left, standalone),
                Some(PickerClick::Dispatch(Action::PickerCommit)),
                "standalone={}",
                standalone
            );
        }
    }

    /// Contextual outside-click is a cancel, and it goes out as an
    /// Action rather than cancelling here.
    #[test]
    fn test_outside_click_dispatches_picker_cancel_in_contextual_mode() {
        assert_eq!(
            terminal_route_for_hit(PickerHit::Outside, MouseButton::Left, false),
            Some(PickerClick::Dispatch(Action::PickerCancel)),
        );
    }

    /// Standalone outside-click must reach the canvas: the
    /// persistent palette coexists with the user selecting nodes
    /// underneath it and only closes via `color picker off`.
    /// Collapsing this into the contextual branch would make the
    /// palette impossible to click past.
    #[test]
    fn test_outside_click_falls_through_in_standalone_mode() {
        assert_eq!(
            terminal_route_for_hit(PickerHit::Outside, MouseButton::Left, true),
            Some(PickerClick::FallThrough),
        );
    }

    /// RMB anywhere but the drag anchor is swallowed in Contextual
    /// mode and passed to the canvas in Standalone mode.
    #[test]
    fn test_right_button_off_the_drag_anchor_is_swallowed_only_in_contextual_mode() {
        for hit in [
            PickerHit::Outside,
            PickerHit::Commit,
            PickerHit::Value(Zone::Rosette),
            PickerHit::Value(Zone::Letters),
            PickerHit::Value(Zone::Trail),
        ] {
            assert_eq!(
                terminal_route_for_hit(hit, MouseButton::Right, false),
                Some(PickerClick::Consumed),
                "contextual RMB on {:?}",
                hit
            );
            assert_eq!(
                terminal_route_for_hit(hit, MouseButton::Right, true),
                Some(PickerClick::FallThrough),
                "standalone RMB on {:?}",
                hit
            );
        }
    }

    /// RMB on the drag anchor is the wheel-resize gesture, so it is
    /// *not* a terminal route — the caller installs the gesture and
    /// reports `Consumed`. Pinned because the RMB swallow above
    /// would otherwise eat the resize grab.
    #[test]
    fn test_right_button_on_the_drag_anchor_is_not_a_terminal_route() {
        for standalone in [false, true] {
            assert_eq!(
                terminal_route_for_hit(PickerHit::DragAnchor, MouseButton::Right, standalone),
                None,
                "standalone={}",
                standalone
            );
        }
    }

    /// The in-place hits mutate picker state, so the router hands
    /// them back to the caller rather than routing them.
    #[test]
    fn test_stateful_hits_are_not_terminal_routes() {
        for hit in [
            PickerHit::Value(Zone::Rosette),
            PickerHit::Value(Zone::Letters),
            PickerHit::Value(Zone::Trail),
            PickerHit::DragAnchor,
        ] {
            assert_eq!(
                terminal_route_for_hit(hit, MouseButton::Left, false),
                None,
                "{:?} selects a value / starts a gesture in place",
                hit
            );
        }
    }
}
