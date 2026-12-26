// SPDX-License-Identifier: MPL-2.0

//! IPC projections of the app shell's own state (`format/ipc.md`
//! §`query`): the interaction mode, the drag state machine, the open
//! modals. The camera's projection is the protocol's own coordinate-space
//! transform and lives with it (`ipc/space.rs`); the document-layer half
//! lives beside the document (`document/ipc_state.rs`); this half lives
//! in `app` because `DragState` is private to it.
//!
//! The rules are the document half's. Every projection is an inherent
//! method or function over `&` — a read cannot mutate — and every
//! `match` over an app-state enum is **exhaustive with no wildcard
//! arm**, so a new `InteractionMode` or `DragState` variant breaks the
//! build here, on purpose, until its wire form is decided and written
//! into `format/ipc.md`. Each projection's `kind` word is the variant's
//! own name. Where a type owns internals with no wire meaning (cached
//! layout, scratch buffers) the projection is a stated subset and the
//! omission is named at its method.
//!
//! **Two targets, one wire shape.** The reply's keys are assembled here
//! once ([`mode_to_ipc_json`], [`editors_to_ipc_json`]) from values each
//! target projects for itself: native projects its drag state machine,
//! its console and its picker; the browser, which has no drag machine,
//! no console shell and no picker, reports `{"kind": "None"}` and `null`
//! for them. The interaction mode is both targets', and so is the key
//! routing, which is over open-flags. The section text editor is both
//! targets'; the single-line editor is native, and the browser reports
//! `null` for it.

use serde_json::{json, Value};

#[cfg(not(target_arch = "wasm32"))]
use crate::application::color_picker::{ColorPickerState, OpenPicker, PickerGesture, PickerMode};
#[cfg(not(target_arch = "wasm32"))]
use crate::application::console::{ConsoleLine, ConsoleState};
#[cfg(not(target_arch = "wasm32"))]
use crate::application::ipc::event_item;
use crate::application::view::inspect::f32_json;

use super::InteractionMode;
#[cfg(not(target_arch = "wasm32"))]
use super::{DragState, HeldInput, PanOwner};

/// How many scrollback lines `query.editors` reports for an open
/// console: the tail, which is what is on screen. The total is
/// `scrollback_len`.
#[cfg(not(target_arch = "wasm32"))]
pub(super) const CONSOLE_SCROLLBACK_TAIL: usize = 50;

/// `{"x", "y"}`.
fn xy_f64(point: (f64, f64)) -> Value {
    json!({ "x": point.0, "y": point.1 })
}

/// The drag state a target with no drag state machine reports: the
/// browser's, always (`DragState` is native). The same words native's
/// `DragState::None` projects to, so `query.mode` reads alike.
#[cfg(target_arch = "wasm32")]
pub(super) fn no_drag_state_json() -> Value {
    json!({ "kind": "None" })
}

impl InteractionMode {
    /// The mode as `query.mode` reports it: `kind` is the variant's
    /// name, a target-picking mode's sources beside it, by integer id
    /// (`null` for one `doc` does not hold, or with no `doc`). Lossless.
    pub(in crate::application) fn to_ipc_json(
        &self,
        doc: Option<&baumhard::document::ids::Document>,
    ) -> Value {
        self.ipc_json(doc, |_, sources| sources.collect())
    }

    /// The mode as `query.mode` and `mode_changed` report it, its
    /// `sources` what `list` makes of how many there are and of their ids.
    pub(in crate::application) fn ipc_json(
        &self,
        doc: Option<&baumhard::document::ids::Document>,
        list: impl FnOnce(usize, &mut dyn Iterator<Item = Value>) -> Value,
    ) -> Value {
        let id = |node: baumhard::arena::NodeId| {
            doc.and_then(|doc| crate::application::view::inspect::ident_of(doc, node))
                .map_or(Value::Null, |ident| json!(ident.0))
        };
        let ids = |sources: &[baumhard::arena::NodeId]| {
            list(
                sources.len(),
                &mut sources.iter().map(|&node| event_item(id(node))),
            )
        };
        match self {
            InteractionMode::Default => json!({ "kind": "Default" }),
            InteractionMode::Reparent { sources } => json!({ "kind": "Reparent", "sources": ids(sources) }),
            InteractionMode::Connect { sources } => json!({ "kind": "Connect", "sources": ids(sources) }),
            InteractionMode::NodeEdit { node } => json!({ "kind": "NodeEdit", "node": id(*node) }),
            InteractionMode::Resize { target } => {
                let (what, element) = match target {
                    super::interaction_mode::ResizeTarget::Node(node) => ("node", *node),
                    super::interaction_mode::ResizeTarget::Section(section) => ("section", *section),
                };
                let element = doc.map_or(Value::Null, |doc| {
                    crate::application::view::inspect::element_ref(doc, element)
                });
                json!({ "kind": "Resize", "target": { "kind": what, "element": element } })
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl DragState {
    /// The drag state machine as `query.mode` reports it. `kind` is the
    /// variant's name. Positions are what each variant carries:
    /// `start_pos` in surface pixels, `*_canvas` in canvas space; a
    /// pending press names the element it landed on, or `null`.
    pub(super) fn to_ipc_json(&self, doc: Option<&crate::application::document::MindMapDocument>) -> Value {
        let element = |hit: super::ClickHit| match (hit.element(), doc) {
            (Some(element), Some(doc)) => crate::application::view::inspect::element_ref(doc.doc(), element),
            _ => Value::Null,
        };
        let canvas = |point: glam::Vec2| json!({ "x": f32_json(point.x), "y": f32_json(point.y) });
        match self {
            DragState::None => json!({ "kind": "None" }),
            DragState::Pending {
                start_pos, hit, grab, ..
            } => json!({
                "kind": "Pending",
                "start_pos": xy_f64(*start_pos),
                "hit": element(*hit),
                "grab": grab.map(|grab| grab.word()),
            }),
            DragState::PendingRight {
                start_pos,
                start_canvas,
                hit,
            } => json!({
                "kind": "PendingRight",
                "start_pos": xy_f64(*start_pos),
                "start_canvas": canvas(*start_canvas),
                "hit": element(*hit),
            }),
            DragState::Panning { owner } => match owner {
                PanOwner::Toggled => json!({ "kind": "Panning", "owner": "toggled" }),
                PanOwner::Held(HeldInput::Button(button)) => json!({
                    "kind": "Panning",
                    "owner": "button",
                    "button": crate::application::ipc::injected::button_word(*button),
                }),
                PanOwner::Held(HeldInput::Key(key)) => json!({
                    "kind": "Panning",
                    "owner": "key",
                    "key": key,
                }),
            },
            DragState::SelectingRect {
                start_canvas,
                current_canvas,
            } => json!({
                "kind": "SelectingRect",
                "start_canvas": canvas(*start_canvas),
                "current_canvas": canvas(*current_canvas),
            }),
            DragState::Dragging(live) => {
                let named = |id| match doc {
                    Some(doc) => crate::application::view::inspect::element_ref(doc.doc(), id),
                    None => Value::Null,
                };
                let mut out = json!({
                    "kind": "Dragging",
                    "gesture": live.gesture.word(),
                    "button": crate::application::ipc::injected::button_word(live.held_by),
                    "total": canvas(live.total()),
                });
                let acting = match &live.gesture {
                    super::live::Gesture::MoveNodes { nodes } => {
                        json!({ "nodes": nodes.iter().map(|&(node, _)| named(node)).collect::<Vec<_>>() })
                    }
                    super::live::Gesture::MoveSection { section, .. } => {
                        json!({ "element": named(*section) })
                    }
                    super::live::Gesture::ResizeNode { node, side, .. } => {
                        json!({ "element": named(*node), "side": side.word() })
                    }
                    super::live::Gesture::ResizeSection { section, side, .. } => {
                        json!({ "element": named(*section), "side": side.word() })
                    }
                    super::live::Gesture::PathHandle { path, handle, .. } => {
                        json!({ "element": named(*path), "handle": handle.word() })
                    }
                    super::live::Gesture::Label { label, .. } => json!({ "element": named(*label) }),
                    super::live::Gesture::PortalEnd { end, .. } => json!({ "element": named(*end) }),
                };
                if let (Some(out), Value::Object(acting)) = (out.as_object_mut(), acting) {
                    out.extend(acting);
                }
                out
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn console_line_json(line: &ConsoleLine) -> Value {
    match line {
        ConsoleLine::Input(text) => json!({ "kind": "Input", "text": text }),
        ConsoleLine::Output { text, .. } => json!({ "kind": "Output", "text": text }),
        ConsoleLine::Error(text) => json!({ "kind": "Error", "text": text }),
    }
}

#[cfg(not(target_arch = "wasm32"))]
/// The console as `query.editors` reports it: `null` when closed.
/// `cursor` is a grapheme index into `input`. The scrollback is its
/// last [`CONSOLE_SCROLLBACK_TAIL`] lines, the rest counted in
/// `scrollback_len`.
///
/// **Omitted by name:** each output line's `sample_face`, the
/// completion rows (only their count and the highlighted index are
/// reported) and the wheel accumulator.
pub(super) fn console_to_ipc_json(state: &ConsoleState) -> Value {
    match state {
        ConsoleState::Closed => Value::Null,
        ConsoleState::Open {
            input,
            cursor,
            history,
            history_idx,
            scrollback,
            completions,
            completion_idx,
            scroll_offset,
            wheel_accum: _,
        } => json!({
            "input": input,
            "cursor": cursor,
            "history_len": history.len(),
            "history_idx": history_idx,
            "scrollback_len": scrollback.len(),
            "scrollback": scrollback
                .iter()
                .skip(scrollback.len().saturating_sub(CONSOLE_SCROLLBACK_TAIL))
                .map(console_line_json)
                .collect::<Vec<_>>(),
            "completion_count": completions.len(),
            "completion_idx": completion_idx,
            "scroll_offset": scroll_offset,
        }),
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl OpenPicker {
    /// An open picker as `query.editors` reports it. `hue_deg` is in
    /// `[0, 360)`, `sat` and `val` in `[0, 1]`: the HSV the wheel would
    /// commit. `mode` is `Standalone` or `Contextual`.
    ///
    /// **Omitted by name:** the cached layout, the glyph-measurement
    /// caches, the wheel's screen placement and the dynamic-apply key.
    /// That is all geometry.
    fn to_ipc_json(&self) -> Value {
        let mode = match &self.mode {
            PickerMode::Standalone => json!({ "kind": "Standalone" }),
            PickerMode::Contextual { seed_hsv, target } => json!({
                "kind": "Contextual",
                "seed_hsv": { "h": f32_json(seed_hsv.0), "s": f32_json(seed_hsv.1), "v": f32_json(seed_hsv.2) },
                "axis": <&'static str>::from(target.axis),
            }),
        };
        let gesture = self.gesture.as_ref().map(|g| match g {
            PickerGesture::Move { .. } => "Move",
            PickerGesture::Resize { .. } => "Resize",
        });
        json!({
            "mode": mode,
            "hue_deg": f32_json(self.hue_deg),
            "sat": f32_json(self.sat),
            "val": f32_json(self.val),
            "size_scale": f32_json(self.size_scale),
            "gesture": gesture,
            "hover_preview": self.hover_preview.map(|(h, s, v)| json!({
                "h": f32_json(h), "s": f32_json(s), "v": f32_json(v),
            })),
        })
    }
}

#[cfg(not(target_arch = "wasm32"))]
/// The color picker as `query.editors` reports it: `null` when closed.
pub(super) fn picker_to_ipc_json(state: &ColorPickerState) -> Value {
    match state {
        ColorPickerState::Closed => Value::Null,
        ColorPickerState::Open(open) => open.to_ipc_json(),
    }
}

/// Which modals are open, as plain flags: what the key routing and
/// `query.mode`'s `modals` read. The browser has only the text editor.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct OpenModals {
    pub(super) console: bool,
    pub(super) picker: bool,
    /// The single-line editor (native).
    pub(super) single_line: bool,
    /// The section text editor.
    pub(super) text: bool,
}

/// Where keystrokes go, as the keyboard handlers route them
/// (`event_keyboard.rs`, as on `main`): the **console**, when open, takes
/// every key; the **color picker**, when open, claims only its own keys,
/// so it appears in `modals` and is never the `key_owner`; then the
/// **single-line editor** and the **section text editor** take every key
/// that reaches them; with none of them, a key reaches normal dispatch
/// (`"none"`).
fn key_routing(open: OpenModals) -> (Vec<&'static str>, &'static str) {
    let mut modals = Vec::new();
    for (flag, name) in [
        (open.console, "console"),
        (open.picker, "color_picker"),
        (open.single_line, "single_line_edit"),
        (open.text, "text_edit"),
    ] {
        if flag {
            modals.push(name);
        }
    }
    let key_owner = if open.console {
        "console"
    } else if open.single_line {
        "single_line_edit"
    } else if open.text {
        "text_edit"
    } else {
        "none"
    };
    (modals, key_owner)
}

/// One text editor as `query.editors` reports it: the `element` its spans
/// are of, named as `scene` names an element, its `buffer`'s text, its
/// `caret` and its `anchor` (`null` without a live shift-select), in
/// grapheme clusters, and `created`: whether the session made what it
/// edits — a `CreateOrphanNodeAndEdit` node, a label it added — which a
/// cancel takes away again. Omitted: the buffer's spans and styles, and
/// the spans the owner held when it opened.
fn editor_json(
    doc: Option<&baumhard::document::ids::Document>,
    draft: &super::text_edit::Draft,
    created: bool,
) -> Value {
    let element = doc.map_or(Value::Null, |doc| {
        crate::application::view::inspect::element_ref(doc, draft.owner())
    });
    json!({
        "element": element,
        "buffer": draft.buffer().text(),
        "caret": draft.caret(),
        "anchor": draft.anchor(),
        "created": created,
    })
}

/// The section text editor as `query.editors` reports it: `null` when
/// closed; else [`editor_json`]'s fields, its `node`, and
/// `exit_to_default_on_close`.
pub(super) fn text_edit_to_ipc_json(
    text: &super::text_edit::TextEditor,
    doc: Option<&baumhard::document::ids::Document>,
) -> Value {
    let Some(session) = text.session() else {
        return Value::Null;
    };
    let mut json = editor_json(doc, session.draft(), session.created());
    json["node"] = doc.map_or(Value::Null, |doc| {
        crate::application::view::inspect::element_ref(doc, session.node())
    });
    json["exit_to_default_on_close"] = json!(session.exit_to_default_on_close());
    json
}

/// The single-line editor as `query.editors` reports it: `null` when
/// closed; else [`editor_json`]'s fields.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn single_line_to_ipc_json(
    line: &super::single_line_edit::SingleLineEditor,
    doc: Option<&baumhard::document::ids::Document>,
) -> Value {
    line.session().map_or(Value::Null, |session| {
        editor_json(doc, session.draft(), session.created_label())
    })
}

/// `query.mode`'s reply: the interaction mode and the drag state
/// machine (`drag`, as the target projects it — `no_drag_state_json`
/// where there is none), which modals are open and who receives an
/// ordinary key ([`key_routing`]), and where the pointer is, in
/// **surface** pixels.
pub(super) fn mode_to_ipc_json(
    mode: &InteractionMode,
    doc: Option<&baumhard::document::ids::Document>,
    drag: Value,
    open: OpenModals,
    cursor_pos: (f64, f64),
) -> Value {
    let (modals, key_owner) = key_routing(open);
    json!({
        "interaction_mode": mode.to_ipc_json(doc),
        "drag_state": drag,
        "modals": modals,
        "key_owner": key_owner,
        "cursor_pos": xy_f64(cursor_pos),
    })
}

/// `query.editors`' reply: each modal's live state, as the target
/// projects it (`null` when closed, and always `null` for one the target
/// does not have).
pub(super) fn editors_to_ipc_json(console: Value, picker: Value, single_line: Value, text: Value) -> Value {
    json!({
        "console": console,
        "color_picker": picker,
        "single_line_edit": single_line,
        "text_edit": text,
    })
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    /// The console steals every key; the picker is a modal that never
    /// owns an ordinary key; the single-line editor, then the text editor,
    /// take every key that reaches them; with none, keys reach dispatch.
    #[test]
    fn test_key_routing_names_the_modals_and_the_key_owner() {
        assert_eq!(key_routing(OpenModals::default()), (vec![], "none"));
        assert_eq!(
            key_routing(OpenModals {
                picker: true,
                ..OpenModals::default()
            }),
            (vec!["color_picker"], "none")
        );
        assert_eq!(
            key_routing(OpenModals {
                console: true,
                picker: true,
                ..OpenModals::default()
            }),
            (vec!["console", "color_picker"], "console")
        );
        assert_eq!(
            key_routing(OpenModals {
                picker: true,
                text: true,
                ..OpenModals::default()
            }),
            (vec!["color_picker", "text_edit"], "text_edit"),
            "a key the picker does not claim goes to the text editor"
        );
        assert_eq!(
            key_routing(OpenModals {
                single_line: true,
                ..OpenModals::default()
            }),
            (vec!["single_line_edit"], "single_line_edit")
        );
    }

    /// Every drag state projects with its own kind, and a pending press
    /// names its element only when there is one.
    #[test]
    fn test_drag_states_project_with_their_kind() {
        use super::super::ClickHit;
        let cases = [
            (DragState::None, "None"),
            (
                DragState::Pending {
                    start_pos: (1.0, 2.0),
                    hit: ClickHit::Empty,
                    landed: None,
                    grab: None,
                },
                "Pending",
            ),
            (
                DragState::Panning {
                    owner: PanOwner::Toggled,
                },
                "Panning",
            ),
            (
                DragState::SelectingRect {
                    start_canvas: glam::Vec2::ZERO,
                    current_canvas: glam::Vec2::ONE,
                },
                "SelectingRect",
            ),
        ];
        for (drag, kind) in cases {
            let json = drag.to_ipc_json(None);
            assert_eq!(json["kind"], json!(kind), "{json}");
        }
        let pending = DragState::Pending {
            start_pos: (1.0, 2.0),
            hit: ClickHit::Empty,
            landed: None,
            grab: None,
        };
        assert_eq!(pending.to_ipc_json(None)["hit"], Value::Null);
    }

    /// A closed console and a closed picker are `null`; an open console
    /// reports its input and only the tail of its scrollback.
    #[test]
    fn test_editors_report_the_open_console_and_null_for_closed_ones() {
        assert_eq!(console_to_ipc_json(&ConsoleState::Closed), Value::Null);
        assert_eq!(picker_to_ipc_json(&ColorPickerState::Closed), Value::Null);
        let mut open = ConsoleState::open(vec!["fps on".into()]);
        if let ConsoleState::Open {
            input, scrollback, ..
        } = &mut open
        {
            input.push_str("he");
            for i in 0..CONSOLE_SCROLLBACK_TAIL + 5 {
                scrollback.push(ConsoleLine::Input(format!("line {i}")));
            }
        }
        let json = console_to_ipc_json(&open);
        assert_eq!(json["input"], json!("he"));
        assert_eq!(json["history_len"], json!(1));
        assert_eq!(json["scrollback_len"], json!(CONSOLE_SCROLLBACK_TAIL + 5));
        assert_eq!(
            json["scrollback"].as_array().unwrap().len(),
            CONSOLE_SCROLLBACK_TAIL
        );
        assert_eq!(
            editors_to_ipc_json(json.clone(), Value::Null, Value::Null, Value::Null),
            json!({ "console": json, "color_picker": null, "single_line_edit": null, "text_edit": null })
        );
    }

    fn open_picker(mode: PickerMode) -> ColorPickerState {
        use crate::application::color_picker::CROSSHAIR_CENTER_CELL;
        ColorPickerState::Open(Box::new(OpenPicker {
            mode,
            hue_deg: 120.0,
            sat: 0.5,
            val: 0.25,
            last_cursor_pos: None,
            max_cell_advance: 16.0,
            max_ring_advance: 24.0,
            measurement_font_size: 16.0,
            arm_top_ink_offsets: [(0.0, 0.0); CROSSHAIR_CENTER_CELL],
            arm_bottom_ink_offsets: [(0.0, 0.0); CROSSHAIR_CENTER_CELL],
            arm_left_ink_offsets: [(0.0, 0.0); CROSSHAIR_CENTER_CELL],
            arm_right_ink_offsets: [(0.0, 0.0); CROSSHAIR_CENTER_CELL],
            preview_ink_offset: (0.0, 0.0),
            layout: None,
            center_override: None,
            size_scale: 1.0,
            gesture: None,
            hovered_hit: None,
            hover_preview: None,
            pending_error_flash: false,
            last_dynamic_apply: None,
            staged: None,
            throttle: crate::application::frame_throttle::MutationFrequencyThrottle::with_default_budget(),
        }))
    }

    /// An open picker reports its mode, the HSV it would commit and its
    /// gesture; a contextual one carries the seed it opened on and the
    /// axis it colors. Control:
    /// the closed picker is `null`, so the open reply is the open state's.
    #[test]
    fn test_an_open_picker_reports_its_mode_and_hsv() {
        let json = picker_to_ipc_json(&open_picker(PickerMode::Standalone));
        assert_eq!(json["mode"], json!({ "kind": "Standalone" }));
        assert_eq!(json["hue_deg"], json!(120.0));
        assert_eq!(json["sat"], json!(0.5));
        assert_eq!(json["val"], json!(0.25));
        assert_eq!(json["gesture"], Value::Null);
        let seeded = picker_to_ipc_json(&open_picker(PickerMode::Contextual {
            seed_hsv: (10.0, 0.5, 0.75),
            target: crate::application::color_picker::PickerTarget {
                axis: crate::application::keybinds::ColorAxis::Border,
                selection: crate::application::document::Selection::new(),
            },
        }));
        assert_eq!(
            seeded["mode"],
            json!({ "kind": "Contextual", "seed_hsv": { "h": 10.0, "s": 0.5, "v": 0.75 }, "axis": "border" })
        );
        assert_eq!(picker_to_ipc_json(&ColorPickerState::Closed), Value::Null);
    }
}
