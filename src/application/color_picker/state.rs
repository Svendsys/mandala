// SPDX-License-Identifier: MPL-2.0

//! The open picker's state: its two modes (contextual and standalone),
//! the gesture a held button makes of it, and [`ColorPickerState`], which
//! the event loop holds, open or closed.

use baumhard::flow::Rect;
use glam::Vec2;

use super::look::Shown;
use super::marks::Marks;
use super::wheel::{Wheel, Zone};

/// Which of the two picker modes is active.
///
/// - **Contextual**: summoned for a specific target (`color text`,
///   `color border`, `color pick`): the selection as it stood, on one
///   color axis. It is an interactive transaction from its opening to
///   its close (V1-C7, `app::color_picker_flow`): each hover or pick
///   stages the color on the target, clicking the heart ☸ commits it
///   — one history entry — and closes the wheel, and Esc or a click
///   outside the disc cancels: the target is exactly as it was.
/// - **Standalone**: summoned as a persistent palette
///   (`color picker on`). No target bound at open time, and no
///   transaction (#248's ruling on its C3): while it is up, the map is
///   edited as ever. Clicking ☸ applies the current HSV to every
///   colorable item in the document's current selection (supports
///   multi-select) as one `apply`, then stays open. Esc and
///   outside-clicks are ignored. The only way to dismiss it is
///   `color picker off`. The wheel can also be dragged around the
///   screen like a floating node.
#[derive(Debug, Clone)]
pub enum PickerMode {
    /// Target-bound picker. `seed_hsv` is the HSV the picker opened
    /// at, `target` what it stages on. Commit writes to the target and
    /// closes.
    Contextual {
        seed_hsv: (f32, f32, f32),
        target: PickerTarget,
    },
    /// Persistent palette. Commit writes to the document's current
    /// selection (zero, one, or many items); the wheel stays open.
    Standalone,
}

/// What a contextual picker colors: `selection`, as it stood when the
/// picker opened, on color `axis` — what its stages are built on
/// (`fields::style::color_of`), whatever selects something else while it
/// is open.
#[derive(Debug, Clone, PartialEq)]
pub struct PickerTarget {
    /// The color the picker sets: text, frame or ring.
    pub axis: crate::application::keybinds::ColorAxis,
    /// The elements it sets it on.
    pub selection: crate::application::document::Selection,
}

/// What a button held on the wheel does as the pointer moves: one
/// gesture at a time, until the button is let go.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PickerGesture {
    /// The left button, pressed on a value: the slide picks on, in the
    /// zone it began in wherever the pointer is.
    Pick(Zone),
    /// The left button, pressed on the disc's empty ground: the wheel
    /// moves with the pointer.
    Move {
        /// From the pointer to the wheel's center at the press, so the
        /// wheel is held where it was taken hold of.
        grab_offset: Vec2,
    },
    /// The right button, pressed there: the wheel grows and shrinks with
    /// the pointer's distance from its center.
    Resize {
        /// The wheel's center at the press, which the distances are
        /// from: a wheel growing at the window's edge moves in from it.
        anchor: Vec2,
        /// The pointer's distance from the center at the press, not
        /// below a floor: a press near the center would make the least
        /// motion a great change.
        anchor_radius: f32,
        /// The size it was drawn at, at the press
        /// ([`Wheel::size_scale`]). The new one is this times how many
        /// times further out the pointer is, within
        /// [`SIZE_SCALES`](super::wheel::SIZE_SCALES).
        anchor_scale: f32,
    },
}

/// Modal state for the color wheel. Holds no snapshot of
/// the document: a contextual picker shows its color by staging it on
/// its transaction, whose cancel is the restore (V1-C7).
#[derive(Debug, Clone)]
pub enum ColorPickerState {
    Closed,
    /// An open picker. **Boxed**: the payload holds the wheel's
    /// measured glyphs, and an enum is as large as its largest variant,
    /// so held inline it would make every `ColorPickerState` — the closed one
    /// included — that big. The fields live on [`OpenPicker`]; read them
    /// through [`ColorPickerState::as_open`] / [`ColorPickerState::as_open_mut`].
    Open(Box<OpenPicker>),
}

/// Everything an open color picker carries. See [`ColorPickerState`]
/// for how it is held, and for the lifecycle of the picker as a whole.
#[derive(Debug, Clone)]
pub struct OpenPicker {
    /// Which of the two picker modes is active.
    pub mode: PickerMode,
    /// Current preview hue in degrees, `[0, 360)`.
    pub hue_deg: f32,
    /// Current preview saturation, `[0, 1]`.
    pub sat: f32,
    /// Current preview value/lightness, `[0, 1]`.
    pub val: f32,
    /// The wheel as it is laid on the window: what is drawn, and what a
    /// press is read against. `None` only until the first rebuild, which
    /// opening does at once.
    pub wheel: Option<Wheel>,
    /// The box on the window of what it colors, as it was drawn when the
    /// wheel opened or the window last changed size: what the wheel stands
    /// clear of ([`Wheel::beside`]). `None` for the standalone palette, and
    /// where none of it was in view.
    pub target_box: Option<Rect>,
    /// Where a move has put the center, in window pixels; `None` leaves
    /// it where it opened.
    pub center_override: Option<Vec2>,
    /// What a resize has made of the wheel's size, as a
    /// [`Wheel::size_scale`]; `None` leaves it the one it opened at, which
    /// is smaller where what it colors needs the room.
    pub size_scale: Option<f32>,
    /// The gesture of a held button.
    pub gesture: Option<PickerGesture>,
    /// Whether the pointer is on the heart, which swells it a little.
    pub on_heart: bool,
    /// The color under the pointer, while it is over a value. The picked
    /// `hue_deg`, `sat` and `val` change only by a press, a slide or a
    /// key.
    pub hover_preview: Option<(f32, f32, f32)>,
    /// Pending error-flash animation request. Set when the user
    /// attempts an action that can't complete (e.g. clicking the
    /// heart in Standalone mode with no selection). Today this is a plain boolean stub — the
    /// animation system isn't wired yet, so the renderer ignores
    /// it. When that lands, this becomes the hook point: flip it
    /// on, the renderer reads and clears it, the tree gets a
    /// red-tint mutation for ~250 ms. See [`request_error_flash`].
    pub pending_error_flash: bool,
    /// The wheel's glyphs and what they last drew: what the next change
    /// is told apart from. `None` until the first rebuild.
    pub drawn: Option<Drawn>,
    /// The HSV a contextual picker has staged on its target, `None`
    /// while nothing is — before the first pick, and once the wheel shows
    /// the color it opened on again: the frame's drain writes only when
    /// the color it shows differs (`app::color_picker_flow`).
    pub staged: Option<(f32, f32, f32)>,
    /// Paces that drain under load, as a drag's is (`frame_throttle`).
    pub throttle: crate::application::frame_throttle::MutationFrequencyThrottle,
}

/// The wheel that stands in the overlay scene.
#[derive(Debug, Clone)]
pub struct Drawn {
    /// Its glyphs, shaped and measured when it opened.
    pub marks: Marks,
    /// What its tree draws now.
    pub shown: Shown,
}

impl OpenPicker {
    /// A picker opened on `hsv`, not yet laid on the window.
    pub fn new(mode: PickerMode, (hue_deg, sat, val): (f32, f32, f32)) -> Self {
        OpenPicker {
            mode,
            hue_deg,
            sat,
            val,
            wheel: None,
            target_box: None,
            center_override: None,
            size_scale: None,
            gesture: None,
            on_heart: false,
            hover_preview: None,
            pending_error_flash: false,
            drawn: None,
            staged: None,
            throttle: crate::application::frame_throttle::MutationFrequencyThrottle::with_default_budget(),
        }
    }

    /// The color the picker shows: the one under the pointer while it is
    /// over a value, else the one picked. O(1).
    pub fn shown_hsv(&self) -> (f32, f32, f32) {
        self.hover_preview.unwrap_or((self.hue_deg, self.sat, self.val))
    }

    /// What a contextual picker stages on, `None` for the standalone
    /// palette. O(1).
    pub fn target(&self) -> Option<&PickerTarget> {
        match &self.mode {
            PickerMode::Contextual { target, .. } => Some(target),
            PickerMode::Standalone => None,
        }
    }

    /// Whether `hsv` is the color a contextual picker opened on, bit for
    /// bit: nothing is picked then, and its target is left as it was.
    /// Never for the standalone palette. O(1).
    pub fn is_seed(&self, hsv: (f32, f32, f32)) -> bool {
        let bits = |(h, s, v): (f32, f32, f32)| (h.to_bits(), s.to_bits(), v.to_bits());
        matches!(&self.mode, PickerMode::Contextual { seed_hsv, .. } if bits(*seed_hsv) == bits(hsv))
    }

    /// Whether a contextual picker owes its target a stage: the color it
    /// shows is not the one it has staged — a hover the frame has not
    /// staged yet, or one a throttled frame held back — or it shows the
    /// one it opened on, and has a stage to take back. What keeps the
    /// loop running until it is staged, as a drag's owed stage does
    /// (`app::heartbeat::needs_continuation`). Never for the standalone
    /// palette, which stages nothing. O(1).
    pub fn owes_stage(&self) -> bool {
        let shown = self.shown_hsv();
        match self.staged {
            _ if self.target().is_none() => false,
            Some(staged) => staged != shown,
            None => !self.is_seed(shown),
        }
    }
}

impl ColorPickerState {
    /// The open picker, or `None` when closed. Matching through this
    /// keeps field patterns as they were before the payload was boxed:
    /// `if let Some(OpenPicker { hue_deg, .. }) = state.as_open_mut()`.
    pub fn as_open(&self) -> Option<&OpenPicker> {
        match self {
            ColorPickerState::Open(picker) => Some(picker),
            ColorPickerState::Closed => None,
        }
    }

    /// Mutable form of [`ColorPickerState::as_open`].
    pub fn as_open_mut(&mut self) -> Option<&mut OpenPicker> {
        match self {
            ColorPickerState::Open(picker) => Some(picker),
            ColorPickerState::Closed => None,
        }
    }

    pub fn is_open(&self) -> bool {
        matches!(self, ColorPickerState::Open(_))
    }

    /// True if the picker is open in Standalone mode.
    pub fn is_standalone(&self) -> bool {
        matches!(
            self.as_open(),
            Some(OpenPicker {
                mode: PickerMode::Standalone,
                ..
            })
        )
    }
}

/// Error-flash animation categories. Today only `Error` is defined —
/// the enum exists so the call-sites have a stable vocabulary and the
/// future animation system can branch on kind without another API
/// change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlashKind {
    /// The user tried something that can't complete right now (e.g.
    /// committing in Standalone mode with an empty selection). Flash
    /// the wheel briefly red.
    Error,
}

/// Request a brief animation flash on the picker. Hook point for the
/// animation system: today this is a no-op stub that just flips
/// `pending_error_flash` so callers can exercise the branch, but once
/// the animation pipeline lands the renderer will pick the flag up on
/// the next frame, enqueue a timed red-tint mutation over the tree,
/// and clear the flag. The current `_kind` argument will fan out to
/// per-kind mutation recipes at that point; today every kind is the
/// same no-op.
pub fn request_error_flash(state: &mut ColorPickerState, _kind: FlashKind) {
    if let Some(OpenPicker {
        pending_error_flash, ..
    }) = state.as_open_mut()
    {
        *pending_error_flash = true;
    }
}
