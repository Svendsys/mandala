// SPDX-License-Identifier: MPL-2.0

//! A finger on a resize handle (#160) or on the color picker's wheel
//! (#439), on native.
//!
//! Every touch goes to the gesture recognizer, and the recognizer's
//! one-finger drag is a camera pan. That was the whole touch
//! vocabulary, so a finger in `InteractionMode::Resize` could enter
//! the mode by long-press and then not resize anything: dragging a
//! handle panned the canvas out from under it. A touch-only user had
//! no way to resize at all, on either target.
//!
//! There are two exceptions, both deliberately narrow, and both are
//! this one claim ([`HandleTouch`]) on what the finger landed on
//! ([`Held`]). **A finger that starts a gesture on a resize handle, in
//! `Resize` mode, is the left button**: its start, moves and lift drive the mouse
//! press, cursor-move and release handlers, so it grabs the handle,
//! begins the resize's transaction at the drag threshold, has its
//! travel staged once a frame and commits one history entry on lift
//! (`app::live`) — the path a mouse takes, with nothing duplicated. An
//! OS cancel of the touch cancels the transaction instead, as a lost
//! focus does: the lift that would commit it is not coming. It is never
//! fed to the recognizer, so it cannot also pan. Every other touch, in
//! every mode, goes to the recognizer exactly as before: one-finger pan
//! and pinch keep their meaning everywhere off a handle and off the
//! wheel.
//!
//! **A finger that starts a gesture on the open wheel is the left button
//! too**, through the same handlers: it picks on a mark and slides on,
//! and on the empty ground of the disc it moves the wheel. Three things
//! are the finger's own. On the heart it commits where it *lifts*, not
//! where it lands, so a finger that slides off the heart commits
//! nothing. A lift leaves no hover behind. And an OS cancel ends the
//! gesture with the wheel open, the last color on it and nothing
//! committed. Beside a contextual wheel the recognizer has the finger: a
//! slide pans, and a tap is the click there, which cancels
//! (`InputHandlerContext::dispatch_touch_event`).
//!
//! **Missing by touch**: a resize of the wheel, which is the right
//! button's drag, a gesture with no touch peer. A pinch zooms the map,
//! over the wheel as beside it.
//!
//! Native-only because the drag state and the color picker are. The
//! browser draws the handle chrome but has no resize mode and no handle
//! drag (CLAUDE.md, the `LongPress` → `EnterResizeMode` entry), and it
//! cannot open a wheel (`Action::OpenColorPicker` is native-only).

#![cfg(not(target_arch = "wasm32"))]

use super::touch_gesture::Phase;

/// What one touch event does, decided before anything runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TouchRoute {
    /// The gesture recognizer, as every touch did before #160.
    Recognizer,
    /// The finger holding a handle or the wheel: drive the left-button
    /// path.
    Held(Held, HandleStep),
    /// Another finger while one holds something: dropped. Feeding it to
    /// the recognizer would let it pan the canvas under what is being
    /// dragged; driving the button path with it would be a second press on a button already down.
    Ignore,
}

/// What a finger landed on that takes it from the recognizer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Held {
    /// A resize handle of the `Resize` mode.
    Handle,
    /// The color picker's wheel, anywhere on its disc but the heart.
    Wheel,
    /// The wheel's heart, which commits at the lift.
    Heart,
}

/// The left-button event a holding finger's touch event becomes. What a
/// [`Held::Heart`] makes of each is
/// `InputHandlerContext::drive_heart_finger`'s.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HandleStep {
    /// The finger landed: the pointer moves there, then
    /// the left button goes down.
    Press,
    /// The finger moved: the pointer moves with it.
    Move,
    /// The finger lifted: the pointer moves there, then the left button
    /// comes up, which commits a handle's drag — one history entry.
    Release,
    /// The OS took the touch away (a system gesture, an incoming call):
    /// no lift is coming, so nothing commits. The drag state ends with no
    /// release, as on a lost focus (`DragState::end_without_release`): a
    /// drag that edits the map is canceled and the document is as it was
    /// before the press, and a press not yet a drag is no click. On the
    /// wheel, the slide ends and the wheel stays open.
    Cancel,
}

/// Which finger, if any, holds a resize handle or the wheel, and which
/// of them. One per app, beside the recognizer it diverts fingers from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct HandleTouch {
    finger: Option<(u64, Held)>,
}

impl HandleTouch {
    /// Route one touch event, updating which finger holds what.
    ///
    /// `recognizer_idle` and `lands_on` are read only for a `Started`
    /// with no finger holding anything — the one event that can claim.
    /// A finger claims when it **starts a gesture** (the recognizer
    /// tracks no other finger: a second finger landing there is the
    /// other half of a pinch, and stays one) **on something to hold**
    /// (`lands_on`, from the hit tests the left press asks: the wheel's,
    /// `Wheel::hit`, and the handle chrome's, `MapView::handle_at`, which
    /// shows no resize handle outside `Resize` mode). Both are the
    /// caller's to compute, so this stays a plain-value decision the
    /// harness can drive.
    pub(super) fn route(
        &mut self,
        phase: Phase,
        id: u64,
        recognizer_idle: bool,
        lands_on: Option<Held>,
    ) -> TouchRoute {
        match self.finger {
            Some((finger, held)) if finger == id => match phase {
                Phase::Moved => TouchRoute::Held(held, HandleStep::Move),
                Phase::Ended => {
                    self.finger = None;
                    TouchRoute::Held(held, HandleStep::Release)
                }
                Phase::Cancelled => {
                    self.finger = None;
                    TouchRoute::Held(held, HandleStep::Cancel)
                }
                // The same id starting again means its lift was never
                // delivered. End the drag it holds; the new touch
                // starts nothing until it lands again. A lift nobody saw
                // commits no color: the heart's is a cancel.
                Phase::Started => {
                    self.finger = None;
                    let step = match held {
                        Held::Heart => HandleStep::Cancel,
                        Held::Handle | Held::Wheel => HandleStep::Release,
                    };
                    TouchRoute::Held(held, step)
                }
            },
            Some(_) => TouchRoute::Ignore,
            None => match lands_on {
                Some(held) if phase == Phase::Started && recognizer_idle => {
                    self.finger = Some((id, held));
                    TouchRoute::Held(held, HandleStep::Press)
                }
                _ => TouchRoute::Recognizer,
            },
        }
    }

    /// Forget the holding finger without driving its release. For focus
    /// loss, which cancels the drag itself
    /// (`DragState::end_without_release`) and ends the wheel's gesture: the
    /// lift, if it ever arrives, then has nothing left to end and goes to the recognizer.
    pub(super) fn forget(&mut self) {
        self.finger = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **A finger that starts on a handle drives the button, start to
    /// lift** — and is never the recognizer's. The control is the same
    /// sequence with nothing landed on, which goes to the recognizer
    /// at every step: that is the pre-#160 behavior, where the drag
    /// panned the camera instead of resizing.
    #[test]
    fn test_a_finger_on_a_handle_is_the_left_button_until_it_lifts() {
        let mut touch = HandleTouch::default();
        assert_eq!(
            touch.route(Phase::Started, 7, true, Some(Held::Handle)),
            TouchRoute::Held(Held::Handle, HandleStep::Press)
        );
        assert_eq!(
            touch.route(Phase::Moved, 7, true, None),
            TouchRoute::Held(Held::Handle, HandleStep::Move),
            "once claimed, the finger stays the handle's wherever it moves"
        );
        assert_eq!(
            touch.route(Phase::Ended, 7, true, None),
            TouchRoute::Held(Held::Handle, HandleStep::Release)
        );
        assert_eq!(
            touch.route(Phase::Started, 8, true, None),
            TouchRoute::Recognizer,
            "the lift released the claim"
        );

        let mut touch = HandleTouch::default();
        for phase in [Phase::Started, Phase::Moved, Phase::Ended] {
            assert_eq!(
                touch.route(phase, 7, true, None),
                TouchRoute::Recognizer,
                "off a handle every touch is the recognizer's"
            );
        }
    }

    /// **A second finger never takes a handle**, so a pinch that
    /// happens to land one finger on a handle stays a pinch. The
    /// control is the first row: the same `Started` on a handle, with
    /// the recognizer idle, does claim it.
    #[test]
    fn test_only_the_first_finger_of_a_gesture_can_claim_a_handle() {
        let mut touch = HandleTouch::default();
        assert_eq!(
            touch.route(Phase::Started, 1, true, Some(Held::Handle)),
            TouchRoute::Held(Held::Handle, HandleStep::Press)
        );
        let mut touch = HandleTouch::default();
        assert_eq!(
            touch.route(Phase::Started, 2, false, Some(Held::Handle)),
            TouchRoute::Recognizer,
            "with one finger already tracked, this is the second half of a pinch"
        );
    }

    /// While one finger holds a handle, every other finger is dropped:
    /// to the recognizer it would pan the canvas under the drag, and to
    /// the button path it would be a second press. The holding
    /// finger's own events still route — the control rows.
    #[test]
    fn test_other_fingers_are_ignored_while_one_holds_a_handle() {
        let mut touch = HandleTouch::default();
        touch.route(Phase::Started, 1, true, Some(Held::Handle));
        for phase in [Phase::Started, Phase::Moved, Phase::Ended, Phase::Cancelled] {
            assert_eq!(
                touch.route(phase, 2, true, Some(Held::Handle)),
                TouchRoute::Ignore,
                "{phase:?}"
            );
        }
        assert_eq!(
            touch.route(Phase::Moved, 1, true, None),
            TouchRoute::Held(Held::Handle, HandleStep::Move)
        );
    }

    /// An OS cancel cancels the drag rather than lift it, and a lost
    /// lift is ended by the same id starting again — neither leaves the
    /// handle held by a finger that is gone. `forget` drops the claim
    /// without a step, for focus loss, which cancels the drag itself.
    ///
    /// Control: the lift of the same finger is a release, not a cancel.
    #[test]
    fn test_no_way_out_leaves_a_handle_held() {
        let mut touch = HandleTouch::default();
        touch.route(Phase::Started, 1, true, Some(Held::Handle));
        assert_eq!(
            touch.route(Phase::Cancelled, 1, true, Some(Held::Handle)),
            TouchRoute::Held(Held::Handle, HandleStep::Cancel)
        );
        assert_eq!(touch, HandleTouch::default());
        touch.route(Phase::Started, 1, true, Some(Held::Handle));
        assert_eq!(
            touch.route(Phase::Ended, 1, true, Some(Held::Handle)),
            TouchRoute::Held(Held::Handle, HandleStep::Release),
            "control"
        );

        touch.route(Phase::Started, 1, true, Some(Held::Handle));
        assert_eq!(
            touch.route(Phase::Started, 1, true, Some(Held::Handle)),
            TouchRoute::Held(Held::Handle, HandleStep::Release),
            "a second Started for the held id ends the drag its lost lift owed"
        );
        assert_eq!(touch, HandleTouch::default());

        touch.route(Phase::Started, 1, true, Some(Held::Handle));
        touch.forget();
        assert_eq!(
            touch.route(Phase::Ended, 1, true, Some(Held::Handle)),
            TouchRoute::Recognizer
        );
    }

    /// **What a finger landed on is what it holds until it lifts**, the
    /// wheel and its heart as a handle — and a heart whose lift was lost
    /// is a cancel, since what was not seen to lift there commits no
    /// color.
    ///
    /// Control: the wheel's lost lift is a release, as a handle's.
    #[test]
    fn test_a_finger_holds_what_it_landed_on() {
        for held in [Held::Handle, Held::Wheel, Held::Heart] {
            let mut touch = HandleTouch::default();
            let steps = [
                (Phase::Started, Some(held), HandleStep::Press),
                (Phase::Moved, Some(Held::Handle), HandleStep::Move),
                (Phase::Ended, None, HandleStep::Release),
            ];
            for (phase, lands_on, step) in steps {
                assert_eq!(
                    touch.route(phase, 3, true, lands_on),
                    TouchRoute::Held(held, step)
                );
            }
        }
        for (held, step) in [
            (Held::Wheel, HandleStep::Release),
            (Held::Heart, HandleStep::Cancel),
        ] {
            let mut touch = HandleTouch::default();
            touch.route(Phase::Started, 3, true, Some(held));
            assert_eq!(
                touch.route(Phase::Started, 3, true, Some(held)),
                TouchRoute::Held(held, step)
            );
        }
    }
}
