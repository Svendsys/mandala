// SPDX-License-Identifier: MPL-2.0

//! Every numeric bound a document value is held to, in one place.
//!
//! A map file is untrusted input, and the numbers in it reach code that
//! is not defensive: a shaper that asserts a non-zero line height, an
//! `f32::clamp` that panics on inverted bounds, a sampler that sizes a
//! buffer from a distance. So each number is checked once, where it
//! enters the document — the loader (V1-B2) and the mutations
//! (V1-B3) — against the bound named here, and nothing behind that
//! boundary checks again.
//!
//! Each bound is a `pub const`, or a `check_*` function that returns
//! the value when it is in bounds and a
//! [`BoundError`](crate::document::bounds::BoundError) naming the bound
//! when it is not. A checker never repairs a value; the one function
//! here that does,
//! [`clamp_canvas_coord`](crate::document::bounds::clamp_canvas_coord),
//! is for *computed* coordinates, which have no author to refuse.

/// The smallest and largest font size in points, defined beside the
/// shaper that enforces them (`crate::font::fonts`) and re-exported so
/// the document and the shaper cannot disagree.
pub use crate::font::fonts::{MAX_FONT_SIZE_PT, MIN_FONT_SIZE_PT};

/// Ceiling on the magnitude of a canvas coordinate: node positions,
/// section offsets and control points. Coordinates are signed, so it
/// bounds `|v|`. Its job is to reject values whose *differences*
/// overflow a sample count, not to limit how large a canvas may be.
pub const MAX_CANVAS_COORD: f32 = 1.0e9;

/// The largest [`Percent`](crate::document::values::Percent).
pub const MAX_PERCENT: u8 = 100;

/// The most control points a path may have: points it passes through,
/// each joined to the next by a cubic (#296). Eight is a wave of four
/// crests between two nodes, more than a connector between two frames
/// has room to show.
pub const MAX_CONTROL_POINTS: usize = 8;

/// The most times two lines between the same two sides of the same two
/// nodes may be asked to cross (#443): a cord along the longest line a
/// screen shows.
pub const MAX_CROSSINGS: u8 = 12;

/// The largest ident a node may carry — read at load or issued by the
/// counter, one ceiling for both, so whatever the counter issues loads
/// again. One below `u32::MAX`, so the counter, one past the highest
/// ident, always fits. A document may carry this ident and loads; its
/// counter then has no ident left to issue
/// ([`Document::next_ident`](crate::document::ids::Document::next_ident)
/// is `None`), and the writer refuses to issue one past it
/// ([`ApplyError::IdentSpaceExhausted`](crate::document::writer::error::ApplyError::IdentSpaceExhausted))
/// rather than issue one twice.
pub const MAX_NODE_IDENT: u32 = u32::MAX - 1;

/// The largest channel a node, section or ring may carry. A channel is
/// a `usize` in the document, and `u32::MAX` is the most a `usize`
/// holds on every target (wasm32's is 32 bits), so a map that is valid
/// on one target is valid on all of them (ruling R11.1 on #236).
pub const MAX_CHANNEL: usize = u32::MAX as usize;

/// The most palettes a map may have: a
/// [`PaletteId`](crate::document::values::PaletteId) is a `u16`.
pub const MAX_PALETTES: usize = 1 << 16;

/// The most theme variables a map may have: a
/// [`VarId`](crate::document::values::VarId) is a `u16`.
pub const MAX_THEME_VARIABLES: usize = 1 << 16;

/// The most theme variants a map may have: the active one is named by a
/// `u16`.
pub const MAX_THEME_VARIANTS: usize = 1 << 16;

/// The most verbs a map may define: a
/// [`VerbId`](crate::document::values::VerbId) is a `u16`.
pub const MAX_VERBS: usize = 1 << 16;

/// The most edits a map may define: an
/// [`EditId`](crate::document::values::EditId) is a `u16`.
pub const MAX_EDITS: usize = 1 << 16;

/// The most presentations a map may define: a
/// [`PresentationId`](crate::document::values::PresentationId) is a
/// `u16`.
pub const MAX_PRESENTATIONS: usize = 1 << 16;

/// How deep a map-borne definition — an edit's mutator, a presentation's
/// — may nest (owner, format Q4 on #250 and #251). Reaching any depth of
/// the map is done by repeating down the tree, not by nesting, and the
/// node tree itself has no bound (R13).
pub const MAX_DEFINITION_DEPTH: usize = 32;

/// How many parts a map-borne definition may have: mutator nodes,
/// mutations and predicate tests, counted after any expansion the format
/// allows (owner, format Q4).
pub const MAX_DEFINITION_PARTS: usize = 65_536;

/// The longest an animated edit's `ms` and its `delay_ms` may each be,
/// in milliseconds: one minute. While an edit animates, the frame loop
/// stays awake and the change is not committed — a save in that window
/// writes the map without it, a quit does not ask, and a settled wait
/// does not settle — so a number from a shared map, or a typo, must not
/// hold the app there for longer than a person watches one change
/// land. A minute is far past that: the bundled edits take 150 to
/// 400 ms.
pub const MAX_ANIMATE_MS: u32 = 60_000;

/// The lightest [`Weight`](crate::document::values::Weight).
pub const MIN_WEIGHT: u16 = 100;

/// The heaviest [`Weight`](crate::document::values::Weight).
pub const MAX_WEIGHT: u16 = 900;

/// The step between two [`Weight`](crate::document::values::Weight)s.
pub const WEIGHT_STEP: u16 = 100;

/// Why a value is out of bounds. Every variant carries the offending
/// value and the bound it broke.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum BoundError {
    /// `NaN` or an infinity, where a finite number is required.
    NotFinite(f32),
    /// Below the lowest allowed value. `inclusive` says whether `min`
    /// itself is allowed.
    Below {
        /// The value.
        value: f32,
        /// The bound.
        min: f32,
        /// Whether `min` itself is in bounds.
        inclusive: bool,
    },
    /// Above the highest allowed value, which is itself allowed.
    Above {
        /// The value.
        value: f32,
        /// The bound.
        max: f32,
    },
    /// A range whose lower end is above its upper end.
    Inverted {
        /// The lower end.
        min: f32,
        /// The upper end.
        max: f32,
    },
    /// A weight that is not one of `100, 200, …, 900`.
    NotAWeight(u16),
    /// A node ident outside `1..=`[`MAX_NODE_IDENT`]; `0` is reserved
    /// for "not yet assigned".
    NotAnIdent(u64),
    /// A channel above [`MAX_CHANNEL`].
    NotAChannel(u64),
    /// More items than the bound allows.
    TooMany {
        /// How many there are.
        count: usize,
        /// How many are allowed.
        max: usize,
    },
    /// A text with nothing to draw — empty, or only whitespace, line
    /// breaks and zero-width characters — where one with something to
    /// draw is required.
    EmptyText,
    /// A text longer than the bound allows, in bytes.
    TooLong {
        /// How long it is.
        len: usize,
        /// How long it may be.
        max: usize,
    },
}

impl std::fmt::Display for BoundError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BoundError::NotFinite(value) => write!(f, "{value} is not a finite number"),
            BoundError::Below {
                value,
                min,
                inclusive: true,
            } => write!(f, "{value} is below the minimum {min}"),
            BoundError::Below {
                value,
                min,
                inclusive: false,
            } => write!(f, "{value} is not above {min}"),
            BoundError::Above { value, max } => write!(f, "{value} is above the maximum {max}"),
            BoundError::Inverted { min, max } => write!(f, "the range {min}..={max} is empty"),
            BoundError::NotAnIdent(value) => {
                write!(f, "{value} is not a node id: 1..={MAX_NODE_IDENT}")
            }
            BoundError::NotAChannel(value) => {
                write!(f, "{value} is not a channel: 0..={MAX_CHANNEL}")
            }
            BoundError::NotAWeight(value) => write!(
                f,
                "{value} is not a weight: {MIN_WEIGHT}..={MAX_WEIGHT} in steps of {WEIGHT_STEP}"
            ),
            BoundError::TooMany { count, max } => write!(f, "{count} items, at most {max} allowed"),
            BoundError::EmptyText => f.write_str("the text has nothing to draw"),
            BoundError::TooLong { len, max } => {
                write!(f, "the text is {len} bytes long, at most {max} allowed")
            }
        }
    }
}

impl std::error::Error for BoundError {}

/// `value` if it is finite. O(1).
fn finite(value: f32) -> Result<f32, BoundError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(BoundError::NotFinite(value))
    }
}

/// `value` if it is finite and in `min..=max`. O(1).
fn in_closed(value: f32, min: f32, max: f32) -> Result<f32, BoundError> {
    let value = finite(value)?;
    if value < min {
        Err(BoundError::Below {
            value,
            min,
            inclusive: true,
        })
    } else if value > max {
        Err(BoundError::Above { value, max })
    } else {
        Ok(value)
    }
}

/// A canvas coordinate if it is finite and within
/// ±[`MAX_CANVAS_COORD`]. For coordinates an author or a mutation
/// supplies; a computed one is clamped instead
/// ([`clamp_canvas_coord`]). O(1).
pub fn check_canvas_coord(value: f32) -> Result<f32, BoundError> {
    in_closed(value, -MAX_CANVAS_COORD, MAX_CANVAS_COORD)
}

/// Bring a **computed** canvas coordinate inside ±[`MAX_CANVAS_COORD`].
///
/// A derived position — a layout placing a child at `parent + radius`,
/// a move applied to a subtree — has no author to refuse, and refusing
/// it would drop a node out of its layout; pinning it at the boundary
/// keeps the document valid and the node visible. A non-finite input
/// becomes `0.0`: `NaN` has no nearest edge. O(1).
pub fn clamp_canvas_coord(value: f32) -> f32 {
    if !value.is_finite() {
        return 0.0;
    }
    value.clamp(-MAX_CANVAS_COORD, MAX_CANVAS_COORD)
}

/// A font size in points if it is in
/// [`MIN_FONT_SIZE_PT`]`..=`[`MAX_FONT_SIZE_PT`]. O(1).
pub fn check_font_size_pt(value: f32) -> Result<f32, BoundError> {
    in_closed(value, MIN_FONT_SIZE_PT, MAX_FONT_SIZE_PT)
}

/// Bring a **computed** font size in points inside
/// [`MIN_FONT_SIZE_PT`]`..=`[`MAX_FONT_SIZE_PT`] — the result of a
/// relative mutation (`GrowSize`, `ScaleSize`), which has no author to
/// refuse. `NaN` has no nearest edge and becomes the minimum. O(1).
pub fn clamp_font_size_pt(value: f32) -> f32 {
    if value.is_nan() {
        return MIN_FONT_SIZE_PT;
    }
    value.clamp(MIN_FONT_SIZE_PT, MAX_FONT_SIZE_PT)
}

/// The smallest [`Rel`](crate::document::values::FontSize::Rel) size a
/// computed size is pinned to: the smallest positive normal `f32`, the
/// nearest value to the open lower bound of [`check_rel_size`] that
/// the check accepts.
pub const MIN_REL_SIZE: f32 = f32::MIN_POSITIVE;

/// Bring a **computed** [`Rel`](crate::document::values::FontSize::Rel)
/// size inside [`MIN_REL_SIZE`]`..=1.0`, so [`check_rel_size`] accepts
/// it. `NaN` becomes [`MIN_REL_SIZE`]. O(1).
pub fn clamp_rel_size(value: f32) -> f32 {
    if value.is_nan() {
        return MIN_REL_SIZE;
    }
    value.clamp(MIN_REL_SIZE, 1.0)
}

/// A [`Rel`](crate::document::values::FontSize::Rel) font size if it
/// is in `(0.0, 1.0]`: a positive fraction of the node's shorter side,
/// at most all of it. O(1).
pub fn check_rel_size(value: f32) -> Result<f32, BoundError> {
    let value = finite(value)?;
    if value <= 0.0 {
        Err(BoundError::Below {
            value,
            min: 0.0,
            inclusive: false,
        })
    } else if value > 1.0 {
        Err(BoundError::Above { value, max: 1.0 })
    } else {
        Ok(value)
    }
}

/// A value in `0.0..=1.0`: a node's `opacity`, and a label's `t` along
/// its path. O(1).
pub fn check_unit_interval(value: f32) -> Result<f32, BoundError> {
    in_closed(value, 0.0, 1.0)
}

/// The longest a font family name a map names may be, in bytes (#329). A
/// family no compiled face bears is held by its name, which the shaper
/// compares with every installed face's names, the report prints and the
/// file writes back; a family name in a font's name table is a few dozen
/// bytes, so a longer one names no font anything installs.
pub const MAX_FONT_FAMILY_BYTES: usize = 256;

/// The longest a frame's [`Sides`](crate::document::values::Sides)
/// ornament may be, in bytes: one copy is laid many times round each
/// junction, every glyph of it solved against the last, so a long one
/// is costly long before it is useful.
pub const MAX_ORNAMENT_BYTES: usize = 256;

/// Check a frame's [`Sides`](crate::document::values::Sides) ornament:
/// one copy's text, which must have something to draw — a character
/// that is not whitespace (a line break included) nor zero-width — since
/// a break holds at least one copy, and a copy of nothing is none (#291,
/// ruling R33.1); and at most [`MAX_ORNAMENT_BYTES`] long. O(length).
pub fn check_ornament(content: &str) -> Result<&str, BoundError> {
    if content.len() > MAX_ORNAMENT_BYTES {
        return Err(BoundError::TooLong {
            len: content.len(),
            max: MAX_ORNAMENT_BYTES,
        });
    }
    let zero_width =
        |c: char| matches!(c, '\u{200B}'..='\u{200F}' | '\u{2060}'..='\u{2064}' | '\u{FEFF}' | '\u{034F}');
    if content.chars().all(|c| c.is_whitespace() || zero_width(c)) {
        Err(BoundError::EmptyText)
    } else {
        Ok(content)
    }
}

/// A finite value `≥ 0`. O(1).
pub fn check_non_negative(value: f32) -> Result<f32, BoundError> {
    in_closed(value, 0.0, f32::MAX)
}

/// The scale range of a [`FitMode::Fit`](crate::document::values::FitMode::Fit)
/// if `0 < min ≤ max`, both finite. O(1).
pub fn check_fit(min: f32, max: f32) -> Result<(f32, f32), BoundError> {
    let min = finite(min)?;
    let max = finite(max)?;
    if min <= 0.0 {
        return Err(BoundError::Below {
            value: min,
            min: 0.0,
            inclusive: false,
        });
    }
    if min > max {
        return Err(BoundError::Inverted { min, max });
    }
    Ok((min, max))
}

/// A percentage if it is at most [`MAX_PERCENT`]. For a value read
/// from outside, where an out-of-range number is an error rather than
/// something to clamp ([`Percent::new`](crate::document::values::Percent::new)
/// clamps). O(1).
pub fn check_percent(value: u8) -> Result<u8, BoundError> {
    if value > MAX_PERCENT {
        Err(BoundError::Above {
            value: f32::from(value),
            max: f32::from(MAX_PERCENT),
        })
    } else {
        Ok(value)
    }
}

/// A weight if it is one of [`MIN_WEIGHT`]`..=`[`MAX_WEIGHT`] in steps
/// of [`WEIGHT_STEP`].
/// [`Weight::new`](crate::document::values::Weight::new) goes through
/// this. O(1).
pub fn check_weight(value: u16) -> Result<u16, BoundError> {
    if (MIN_WEIGHT..=MAX_WEIGHT).contains(&value) && value.is_multiple_of(WEIGHT_STEP) {
        Ok(value)
    } else {
        Err(BoundError::NotAWeight(value))
    }
}

/// A length on the canvas — either part of a node's or a section's
/// `min_size`, a frame's `gap` and `inset`, and a frame's, a ring's or a
/// path's `spacing` — if it is finite and in `0.0..=`[`MAX_CANVAS_COORD`]:
/// never negative and never larger than a coordinate can be (#364). O(1).
pub fn check_extent(value: f32) -> Result<f32, BoundError> {
    in_closed(value, 0.0, MAX_CANVAS_COORD)
}

/// A zoom window's bounds if each one given is finite and above `0`,
/// and, when both are given, `min ≤ max`. A camera zoom is a positive
/// scale, so a bound at or below `0` names no zoom. O(1).
pub fn check_zoom_window(min: Option<f32>, max: Option<f32>) -> Result<(), BoundError> {
    for bound in [min, max].into_iter().flatten() {
        let bound = finite(bound)?;
        if bound <= 0.0 {
            return Err(BoundError::Below {
                value: bound,
                min: 0.0,
                inclusive: false,
            });
        }
    }
    match (min, max) {
        (Some(min), Some(max)) if min > max => Err(BoundError::Inverted { min, max }),
        _ => Ok(()),
    }
}

/// A path's control-point count if it is at most
/// [`MAX_CONTROL_POINTS`], or for a `straight` path, which is one segment
/// from end to end, if it is none. O(1).
pub fn check_control_points(count: usize, straight: bool) -> Result<usize, BoundError> {
    let max = if straight { 0 } else { MAX_CONTROL_POINTS };
    if count > max {
        Err(BoundError::TooMany { count, max })
    } else {
        Ok(count)
    }
}

/// How often a path crosses those beside it, if it is at most
/// [`MAX_CROSSINGS`]. O(1).
pub fn check_crossings(crossings: u8) -> Result<u8, BoundError> {
    if crossings > MAX_CROSSINGS {
        Err(BoundError::TooMany {
            count: usize::from(crossings),
            max: usize::from(MAX_CROSSINGS),
        })
    } else {
        Ok(crossings)
    }
}

/// A node ident if it is in `1..=`[`MAX_NODE_IDENT`], as the `u32` an
/// ident is. Takes a `u64` so that a file's `id`, `parent` or `to` past
/// `u32::MAX` is refused with this bound rather than with a reader's
/// message about the width of a type. O(1).
pub fn check_node_ident(value: u64) -> Result<u32, BoundError> {
    match u32::try_from(value) {
        Ok(ident) if (1..=MAX_NODE_IDENT).contains(&ident) => Ok(ident),
        _ => Err(BoundError::NotAnIdent(value)),
    }
}

/// A channel if it is at most [`MAX_CHANNEL`]: a node's, a section's or
/// a ring's. O(1).
// On wasm32 a `usize` is 32 bits, so `MAX_CHANNEL` is its maximum and the
// comparison is always true there; on 64-bit targets it is not. One body
// for every target is the point.
#[allow(clippy::absurd_extreme_comparisons)]
pub fn check_channel(channel: usize) -> Result<(), BoundError> {
    if channel <= MAX_CHANNEL {
        Ok(())
    } else {
        Err(BoundError::NotAChannel(
            u64::try_from(channel).unwrap_or(u64::MAX),
        ))
    }
}

/// An animation time — an edit's `ms` or `delay_ms` — if it is at most
/// [`MAX_ANIMATE_MS`]. O(1).
pub fn check_animate_ms(value: u32) -> Result<u32, BoundError> {
    if value > MAX_ANIMATE_MS {
        Err(BoundError::Above {
            // Exact for every value a person would mean; one past
            // 2^24 prints rounded, and is refused all the same.
            value: value as f32,
            max: MAX_ANIMATE_MS as f32,
        })
    } else {
        Ok(value)
    }
}

/// A count if it is at most `max`: the index bounds
/// ([`MAX_PALETTES`], [`MAX_THEME_VARIABLES`], [`MAX_THEME_VARIANTS`],
/// [`MAX_VERBS`], [`MAX_EDITS`], [`MAX_PRESENTATIONS`]). O(1).
pub fn check_count(count: usize, max: usize) -> Result<usize, BoundError> {
    if count > max {
        Err(BoundError::TooMany { count, max })
    } else {
        Ok(count)
    }
}
