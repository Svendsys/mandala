// SPDX-License-Identifier: MPL-2.0

//! Clipboard trait tests for `ColorPickerState`.

use crate::application::color_picker::{ClipboardContent, Outcome};
use crate::application::color_picker::{ColorPickerState, OpenPicker, PickerMode};

/// Build an open `ColorPickerState` in Standalone mode with given HSV.
fn make_standalone_open(hue: f32, sat: f32, val: f32) -> ColorPickerState {
    ColorPickerState::Open(Box::new(OpenPicker::new(PickerMode::Standalone, (hue, sat, val))))
}

#[test]
fn copy_produces_hex_when_open() {
    let state = make_standalone_open(0.0, 1.0, 1.0);
    match state.clipboard_copy() {
        ClipboardContent::Text(hex) => {
            assert!(hex.starts_with('#'), "expected hex string, got {hex}");
            assert_eq!(hex.len(), 7, "expected #RRGGBB format");
        }
        other => panic!("expected Text, got {other:?}"),
    }
}

#[test]
fn copy_returns_not_applicable_when_closed() {
    let state = ColorPickerState::Closed;
    assert_eq!(state.clipboard_copy(), ClipboardContent::NotApplicable);
}

#[test]
fn paste_valid_hex_sets_hsv() {
    let mut state = make_standalone_open(0.0, 0.0, 0.0);
    let result = state.clipboard_paste("#ff0000");
    assert_eq!(result, Outcome::Applied);

    // After pasting red, hue should be near 0, sat and val near 1.
    if let Some(OpenPicker {
        hue_deg, sat, val, ..
    }) = state.as_open()
    {
        assert!(
            (*hue_deg - 0.0).abs() < 1.0,
            "hue should be ~0 for red, got {hue_deg}"
        );
        assert!(*sat > 0.9, "sat should be ~1 for red, got {sat}");
        assert!(*val > 0.9, "val should be ~1 for red, got {val}");
    } else {
        panic!("state should still be Open after paste");
    }
}

#[test]
fn paste_valid_hex_with_whitespace() {
    let mut state = make_standalone_open(0.0, 0.0, 0.0);
    let result = state.clipboard_paste("  #00ff00  ");
    assert_eq!(result, Outcome::Applied);
}

#[test]
fn paste_invalid_string_returns_invalid() {
    let mut state = make_standalone_open(0.0, 1.0, 1.0);
    let result = state.clipboard_paste("not a color");
    assert!(matches!(result, Outcome::Invalid(_)));
}

#[test]
fn paste_returns_not_applicable_when_closed() {
    let mut state = ColorPickerState::Closed;
    assert_eq!(state.clipboard_paste("#ff0000"), Outcome::NotApplicable);
}

#[test]
fn paste_same_color_returns_unchanged() {
    // Open with pure red (hue=0, sat=1, val=1), paste #ff0000 which
    // is the same color — should report Unchanged.
    let mut state = make_standalone_open(0.0, 1.0, 1.0);
    // First paste to set to a known hex-round-tripped state.
    state.clipboard_paste("#ff0000");
    let result = state.clipboard_paste("#ff0000");
    assert_eq!(result, Outcome::Unchanged);
}

#[test]
fn cut_equals_copy() {
    let mut state = make_standalone_open(120.0, 0.8, 0.6);
    let copy_result = state.clipboard_copy();
    let cut_result = state.clipboard_cut();
    assert_eq!(copy_result, cut_result);
}

#[test]
fn cut_returns_not_applicable_when_closed() {
    let mut state = ColorPickerState::Closed;
    assert_eq!(state.clipboard_cut(), ClipboardContent::NotApplicable);
}
