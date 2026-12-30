// SPDX-License-Identifier: MPL-2.0

//! Text editing on spans through the real app (V1-C8, #249;
//! TEST_CONVENTIONS §T8): the section editor, the single-line editor and
//! node editing, driven by synthetic input — the IPC `input.*` commands,
//! which reach the handlers a winit event reaches — on
//! `dispatch/families/fixtures/text.mandala.json`:
//!
//! ```text
//! 1 "Head" "line"(bold) | "Body"; a ring; a link and a far line to 3
//! └─ 2 "Child"; a ring; connector "─", cap ">", label "child"
//! 3 "Lone"
//! ```
//!
//! Each editor is held to the issue's list: typing 20 characters then
//! committing is one history entry whose saved map is one `replace_spans`
//! apply; cancel leaves the map byte-identical with no entry; undo after
//! commit restores it. Node editing routes a click to a section, and the
//! section's move and resize start from there (#248's ruling C2).

use baumhard::arena::NodeId;
use baumhard::document::element::DocKind;
use baumhard::document::format;
use baumhard::document::ids::NodeIdent;
use baumhard::document::mutation::compose::replace_spans;
use baumhard::document::writer::EditRequest;
use glam::Vec2;
use serde_json::{json, Value};

use super::gpu_harness::{headless_app, headless_app_with};
use super::ipc_target::IpcCommandTarget;
use super::run_native_init::InitState;
use super::step::Beat;
use super::{InteractionMode, ResizeTarget};
use crate::application::document::MindMapDocument;
use crate::application::ipc::run_attached;
use crate::application::keybinds::KeybindConfig;
use crate::application::view::inspect::children_of_kind;

/// The fixture.
fn fixture() -> String {
    format!(
        "{}/src/application/app/dispatch/families/fixtures/text.mandala.json",
        env!("CARGO_MANIFEST_DIR")
    )
}

fn document(init: &InitState) -> &MindMapDocument {
    init.document
        .as_ref()
        .expect("the harness always builds a document")
}

/// What a save writes: the committed map.
fn bytes(init: &InitState) -> String {
    format::save(document(init).doc()).expect("the document saves")
}

/// How many entries an undo can reach.
fn entries(init: &InitState) -> usize {
    document(init).doc().history().count()
}

/// One frame: an injected sample, the drains and the view's sync.
fn frame(init: &mut InitState) {
    init.input_context().drain_frame(Beat::Loop);
}

/// Run one IPC request through the real decoder and executor.
fn ipc(init: &mut InitState, request: Value) -> Value {
    run_attached(&request.to_string(), &mut IpcCommandTarget::new(init)).0
}

/// Send `request`, an `input.*` command, and hold that it was applied.
fn input(init: &mut InitState, request: Value) {
    let reply = ipc(init, request);
    assert_eq!(reply["result"]["applied"], true, "{reply}");
    frame(init);
}

/// Press and release the left button at `at` on the canvas.
fn click(init: &mut InitState, at: Vec2) {
    for state in ["press", "release"] {
        input(
            init,
            json!({"id": 1, "cmd": "input.mouse_button", "button": "left", "state": state,
                   "x": at.x, "y": at.y, "space": "canvas"}),
        );
    }
}

/// Two clicks at `at`: a double-click, on the stopped clock of a headless
/// app.
fn double_click(init: &mut InitState, at: Vec2) {
    click(init, at);
    click(init, at);
}

/// Type `text`, one key per grapheme.
fn type_text(init: &mut InitState, text: &str) {
    input(init, json!({"id": 1, "cmd": "input.text", "text": text}));
}

/// Tap `key`.
fn tap(init: &mut InitState, key: &str) {
    input(init, json!({"id": 1, "cmd": "input.key", "key": key}));
}

/// `act.action` with `action`, and its outcome.
fn act(init: &mut InitState, action: Value) -> String {
    let reply = ipc(init, json!({"id": 1, "cmd": "act.action", "action": action}));
    frame(init);
    reply["result"]["outcome"]
        .as_str()
        .unwrap_or_else(|| panic!("act.action answers: {reply}"))
        .to_string()
}

/// Node `ident`.
fn node(init: &InitState, ident: u32) -> NodeId {
    document(init)
        .doc()
        .node_by_ident(NodeIdent(ident))
        .expect("in the fixture")
}

/// The `index`th child of `parent` of `kind`.
fn child(init: &InitState, parent: NodeId, kind: DocKind, index: usize) -> NodeId {
    children_of_kind(document(init).doc(), parent, kind)
        .nth(index)
        .expect("in the fixture")
}

/// The center of `section`'s drawn box.
fn section_center(init: &InitState, section: NodeId) -> Vec2 {
    let view = init.view.as_ref().expect("a view");
    view.projector().section_rect(section).expect("drawn").center()
}

/// A point on empty canvas, far from every node.
const EMPTY: Vec2 = Vec2::new(-2000.0, -2000.0);

/// The map one `replace_spans` apply of `owner`'s spans now makes of the
/// fixture.
fn one_replace_spans(init: &InitState, owner: NodeId) -> String {
    let spans = crate::application::app::text_edit::tests::spans(document(init), owner);
    let mut once = crate::application::app::text_edit::tests::text_fixture();
    let steps = replace_spans(once.doc(), &[owner], &spans).expect("composes");
    once.apply_for_test(EditRequest::new(steps, "once"))
        .expect("applies");
    format::save(once.doc()).expect("saves")
}

/// **The section editor through the keyboard and the pointer**: a
/// double-click on a section opens the editor on it; twenty characters
/// typed draw — the caret moving with them — and make no entry; a click
/// outside commits one, whose saved map is one `replace_spans`; undo
/// restores the map. Escape cancels a second session, byte-identical,
/// with no entry.
#[test]
fn test_the_section_editor_types_commits_and_cancels_through_input() {
    let Some(mut app) = headless_app(&fixture()) else { return };
    let init = &mut app.init;
    let baseline = bytes(init);
    let section = child(init, node(init, 3), DocKind::Section, 0);

    double_click(init, section_center(init, section));
    assert!(
        init.text_edit.is_open(),
        "a double-click on a section opens the editor"
    );
    let caret_before = init
        .view
        .as_ref()
        .unwrap()
        .caret()
        .shown()
        .expect("the caret is drawn")
        .0;
    type_text(init, "twenty chars typed!!");
    assert_eq!(entries(init), 0, "typing makes no entry");
    let caret_after = init
        .view
        .as_ref()
        .unwrap()
        .caret()
        .shown()
        .expect("the caret is drawn")
        .0;
    assert!(caret_after.x > caret_before.x, "the caret moves with typing");
    assert!(
        crate::application::app::text_edit::tests::spans(document(init), section)
            .iter()
            .map(|s| s.text.as_str())
            .collect::<String>()
            .ends_with("twenty chars typed!!"),
        "the stage is the document"
    );
    click(init, EMPTY);
    assert!(!init.text_edit.is_open(), "a click outside commits");
    assert_eq!(entries(init), 1, "one entry for the session");
    assert_eq!(bytes(init), one_replace_spans(init, section));
    assert_eq!(act(init, json!("Undo")), "handled");
    assert_eq!(bytes(init), baseline, "undo restores the map");

    double_click(init, section_center(init, section));
    assert!(init.text_edit.is_open());
    type_text(init, "gone");
    tap(init, "Escape");
    assert!(!init.text_edit.is_open(), "Escape cancels");
    assert_eq!(bytes(init), baseline, "byte-identical");
    assert_eq!(entries(init), 0, "and no entry");
}

/// **A pan moves no caret**: the camera is applied when the frame is
/// drawn, so a pan and its frame place the caret nowhere new. Control:
/// a key typed places it again.
#[test]
fn test_a_pan_places_no_caret() {
    let Some(mut app) = headless_app(&fixture()) else { return };
    let init = &mut app.init;
    let section = child(init, node(init, 3), DocKind::Section, 0);
    double_click(init, section_center(init, section));
    let placed = init.view.as_ref().unwrap().caret().placed();
    assert_eq!(act(init, json!("PanCameraEast")), "handled");
    assert_eq!(
        init.view.as_ref().unwrap().caret().placed(),
        placed,
        "a pan places nothing"
    );
    type_text(init, "x");
    assert!(
        init.view.as_ref().unwrap().caret().placed() > placed,
        "control: typing places it"
    );
}

/// **An undo while the editor is open cancels its session**, with
/// nothing written (ruling R36): the editor closes at the next frame.
#[test]
fn test_an_undo_while_editing_closes_the_editor_with_nothing_written() {
    let Some(mut app) = headless_app(&fixture()) else { return };
    let init = &mut app.init;
    let baseline = bytes(init);
    let section = child(init, node(init, 3), DocKind::Section, 0);
    double_click(init, section_center(init, section));
    type_text(init, "abc");
    act(init, json!("Undo"));
    assert!(!init.text_edit.is_open(), "the editor closed");
    assert_eq!(bytes(init), baseline);
}

/// The handle a press at `at` grabs, at the press tolerance the live
/// view uses.
fn handle_under(init: &InitState, at: Vec2) -> Option<crate::application::view::handles::Handle> {
    let tolerance = super::handle_tolerance(&init.renderer);
    init.view.as_ref().expect("a view").handle_at(at, tolerance)
}

/// Whether any handle is shown anywhere: the nearest at any distance.
fn any_handle(init: &InitState) -> bool {
    init.view
        .as_ref()
        .expect("a view")
        .handle_at(Vec2::ZERO, f32::INFINITY)
        .is_some()
}

/// **A double-click on a far line's trail goes to its other node** (B64.1
/// point 3, what it did on a marker): from either end the camera centers on
/// the node at the other, and no editor opens and nothing is written.
///
/// Control, seen red: the jump going to the end the click was at.
#[test]
fn test_a_double_click_on_a_far_lines_trail_goes_to_its_other_node() {
    let Some(mut app) = headless_app(&fixture()) else { return };
    let init = &mut app.init;
    let baseline = bytes(init);
    let (from, to) = (node(init, 1), node(init, 3));
    let link = child(init, from, DocKind::Link, 1);
    let marks = init
        .view
        .as_ref()
        .unwrap()
        .projector()
        .far_marks(link)
        .expect("a far line drawn at both ends");
    for (mark, other) in [(marks[0], to), (marks[1], from)] {
        init.renderer.set_camera_center(mark);
        click(init, EMPTY);
        double_click(init, mark);
        let there = init.view.as_ref().unwrap().projector().node_rect(other).unwrap();
        assert!(
            init.renderer.camera().position.distance(there.center()) < 0.01,
            "the camera is on the other node"
        );
        assert!(!init.single_line_edit.is_open(), "no editor");
        assert!(!init.text_edit.is_open(), "no editor");
    }
    assert_eq!(entries(init), 0);
    assert_eq!(bytes(init), baseline);
}

/// **The single-line editor on a connector's label, by a double-click at
/// its center** (ruling K3: the element hit; ruling on #249: a double-click
/// resolves against its first press's hit). The first click selects the
/// connector and brings up its midpoint handle under the label's center;
/// the second press, on that handle, completes the double-click on the
/// label all the same, which edits it. Typed characters draw and make no
/// entry; Enter commits one, one `replace_spans`; undo restores. With the
/// connector already selected, its handle shown before the first press, a
/// double-click there grabs the handle and opens nothing (#218). Escape
/// cancels a session byte-identically.
///
/// Controls, seen red: the handle check ahead of the double-click (the
/// code this replaced) — the second press grabs the midpoint handle and
/// no editor opens; and a press on a shown handle that starts a
/// double-click — the editor opens under the handle (#218).
#[test]
fn test_a_double_click_at_a_labels_center_edits_it_through_input() {
    let Some(mut app) = headless_app(&fixture()) else { return };
    let init = &mut app.init;
    let baseline = bytes(init);
    let connector = child(init, node(init, 2), DocKind::Connector, 0);
    let label = child(init, connector, DocKind::Label, 0);
    let center = init
        .view
        .as_ref()
        .unwrap()
        .projector()
        .label_pos(label)
        .expect("the label is drawn");
    assert!(
        handle_under(init, center).is_none(),
        "precondition: no handle before the first click"
    );

    click(init, center);
    assert!(
        matches!(
            handle_under(init, center),
            Some(crate::application::view::handles::Handle::Path { path, .. }) if path == connector
        ),
        "precondition: the first click brought up the connector's handle under the label's center"
    );
    click(init, center);
    assert!(
        init.single_line_edit
            .session()
            .is_some_and(|s| s.owner() == label),
        "a double-click at the label's center edits the label"
    );
    type_text(init, "ren");
    assert_eq!(entries(init), 0);
    tap(init, "Enter");
    assert!(!init.single_line_edit.is_open(), "Enter commits");
    assert_eq!(entries(init), 1);
    assert_eq!(bytes(init), one_replace_spans(init, label));
    act(init, json!("Undo"));
    assert_eq!(bytes(init), baseline);

    assert!(
        handle_under(init, center).is_some(),
        "precondition: the connector is selected, its handle shown before the press"
    );
    double_click(init, center);
    assert!(
        !init.single_line_edit.is_open(),
        "a double-click on a handle shown before it grabs the handle (#218)"
    );

    click(init, EMPTY);
    double_click(init, center);
    assert!(
        init.single_line_edit.is_open(),
        "from nothing selected it edits again"
    );
    type_text(init, "zzz");
    tap(init, "Escape");
    assert_eq!(bytes(init), baseline, "Escape cancels, byte-identical");
    assert_eq!(entries(init), 0);
}

/// The center of the box of the run `element` draws among the runs of
/// `unit`, the path it is on.
fn drawn_center(init: &InitState, unit: NodeId, element: NodeId) -> Vec2 {
    let view = init.view.as_ref().expect("a view");
    let (layer, glyph) = view
        .projector()
        .glyphs_of(unit)
        .into_iter()
        .find(|&(layer, glyph)| view.projector().element_of(layer, glyph) == Some(element))
        .expect("drawn");
    let run = view
        .layers()
        .tree(layer)
        .get(glyph)
        .and_then(|node| node.get().glyph_run())
        .expect("a run");
    let (at, size) = run.bounds();
    at + size * 0.5
}

/// **A path's handles stand down while text on it is edited** (ruling on
/// #249, as the tint stands down on the picker's targets, #248): with the
/// connector selected its handles are shown; while the single-line editor
/// edits its label (`LabelEditOnSelection`) none is shown — none drawn
/// over what is typed, none to grab — and they return on commit; while it
/// edits the connector's content (`path edit`) the same, and they return
/// on cancel; and while it edits its end cap, opened by a double-click on
/// it, the same.
///
/// Controls, seen red: the handle targets taken from the selection alone
/// (the code this replaced) — the handles stay shown while the label is
/// edited; and the path stood down for its own text and its label's only,
/// which leaves them shown while the cap is edited.
#[test]
fn test_a_paths_handles_stand_down_while_its_text_is_edited() {
    let Some(mut app) = headless_app(&fixture()) else { return };
    let init = &mut app.init;
    let connector = child(init, node(init, 2), DocKind::Connector, 0);
    let label = child(init, connector, DocKind::Label, 0);
    init.document.as_mut().unwrap().selection.select_only(connector);
    frame(init);
    assert!(
        any_handle(init),
        "precondition: the selected connector's handles are shown"
    );

    assert_eq!(act(init, json!("LabelEditOnSelection")), "handled");
    assert!(init
        .single_line_edit
        .session()
        .is_some_and(|s| s.owner() == label));
    assert!(!any_handle(init), "no handle while its label is edited");
    type_text(init, "s");
    assert!(!any_handle(init), "nor after typing");
    tap(init, "Enter");
    assert!(any_handle(init), "the handles return on commit");

    let reply = ipc(init, json!({"id": 1, "cmd": "act.console", "line": "path edit"}));
    frame(init);
    assert_eq!(reply["ok"], true, "{reply}");
    assert!(init
        .single_line_edit
        .session()
        .is_some_and(|s| s.owner() == connector));
    assert!(!any_handle(init), "no handle while its content is edited");
    tap(init, "Escape");
    assert!(any_handle(init), "the handles return on cancel");

    let cap = child(init, connector, DocKind::CapEnd, 0);
    let at = drawn_center(init, connector, cap);
    click(init, EMPTY);
    assert!(!any_handle(init), "precondition: nothing is selected");
    double_click(init, at);
    assert!(
        init.single_line_edit.session().is_some_and(|s| s.owner() == cap),
        "a double-click on the cap edits it"
    );
    assert_eq!(
        document(init).selection.items(),
        [connector],
        "precondition: its connector is selected, whose handles would be shown"
    );
    assert!(!any_handle(init), "no handle while its cap is edited");
    type_text(init, ">");
    assert!(!any_handle(init), "nor after typing");
    tap(init, "Enter");
    assert!(any_handle(init), "the handles return on commit");
}

/// **A ring's poem through the console** (`frame ring 0 edit`): the
/// single-line editor opens on the ring, typing stages it, Enter commits
/// one entry.
#[test]
fn test_a_ring_edits_from_the_console() {
    let Some(mut app) = headless_app(&fixture()) else { return };
    let init = &mut app.init;
    let a = node(init, 1);
    let ring = child(init, child(init, a, DocKind::Frame, 0), DocKind::Ring, 0);
    init.document.as_mut().unwrap().selection.select_only(a);
    let reply = ipc(
        init,
        json!({"id": 1, "cmd": "act.console", "line": "frame ring 0 edit"}),
    );
    frame(init);
    assert_eq!(reply["ok"], true, "{reply}");
    assert!(init.single_line_edit.session().is_some_and(|s| s.owner() == ring));
    type_text(init, " anew");
    tap(init, "Enter");
    assert_eq!(entries(init), 1);
    assert!(bytes(init).contains("a ring of words anew"));
}

/// **`LabelEditOnSelection` on a path with no label inserts one** (ruling
/// K3): typing then Enter is one entry holding the label and its text;
/// Escape leaves no label at all.
#[test]
fn test_label_edit_on_a_path_with_no_label_inserts_one() {
    let Some(mut app) = headless_app(&fixture()) else { return };
    let init = &mut app.init;
    let baseline = bytes(init);
    let a = node(init, 1);
    let line = children_of_kind(document(init).doc(), a, DocKind::Link)
        .find(|&l| crate::application::view::handles::is_path(document(init).doc(), l))
        .expect("a link");
    let labels = |init: &InitState| children_of_kind(document(init).doc(), line, DocKind::Label).count();
    init.document.as_mut().unwrap().selection.select_only(line);

    assert_eq!(act(init, json!("LabelEditOnSelection")), "handled");
    assert_eq!(labels(init), 1, "the label is there while editing");
    tap(init, "Escape");
    assert_eq!(labels(init), 0, "canceled, it is gone");
    assert_eq!(bytes(init), baseline);

    assert_eq!(act(init, json!("LabelEditOnSelection")), "handled");
    type_text(init, "via");
    tap(init, "Enter");
    assert_eq!(
        (labels(init), entries(init)),
        (1, 1),
        "one entry: the label and its text"
    );
}

/// **Node editing** (#248's ruling C2): `EnterNodeEdit` on a node of two
/// sections enters NodeEdit; a click on its second section selects it; a
/// drag of it moves the section within its node, one entry, its offset
/// changed by the drag; `EnterResizeMode` on the selected section shows
/// the section's handles; a click outside the node leaves NodeEdit.
#[test]
fn test_node_edit_routes_clicks_to_sections_and_starts_their_move_and_resize() {
    let Some(mut app) = headless_app(&fixture()) else { return };
    let init = &mut app.init;
    let a = node(init, 1);
    let body = child(init, a, DocKind::Section, 1);
    init.document.as_mut().unwrap().selection.select_only(a);
    assert_eq!(act(init, json!("EnterNodeEdit")), "handled");
    assert_eq!(init.interaction_mode, InteractionMode::NodeEdit { node: a });
    assert!(
        !init.text_edit.is_open(),
        "a node of two sections waits for a pick"
    );

    let at = section_center(init, body);
    click(init, at);
    assert!(
        document(init).selection.contains(body),
        "the click picked the section"
    );
    assert_eq!(
        init.interaction_mode,
        InteractionMode::NodeEdit { node: a },
        "and stayed in NodeEdit"
    );

    let offset = |init: &InitState| super::live::offset_of(document(init).doc(), body).unwrap_or(Vec2::ZERO);
    let before = offset(init);
    // Past the double-click window, so the press that starts the drag is
    // not the second click of a double-click, which would open the editor.
    ipc(init, json!({"id": 1, "cmd": "clock.step", "ms": 1000}));
    input(
        init,
        json!({"id": 1, "cmd": "input.mouse_button", "button": "left", "state": "press", "x": at.x, "y": at.y, "space": "canvas"}),
    );
    for k in 1..=6 {
        let to = at + Vec2::new(4.0, 2.0) * k as f32;
        input(
            init,
            json!({"id": 1, "cmd": "input.mouse_move", "x": to.x, "y": to.y, "space": "canvas"}),
        );
    }
    let end = at + Vec2::new(24.0, 12.0);
    input(
        init,
        json!({"id": 1, "cmd": "input.mouse_button", "button": "left", "state": "release", "x": end.x, "y": end.y, "space": "canvas"}),
    );
    assert_eq!(entries(init), 1, "the section move is one entry");
    let moved = offset(init) - before;
    assert!(
        moved.distance(Vec2::new(24.0, 12.0)) < 1e-3,
        "moved by the drag: {moved}"
    );

    assert_eq!(act(init, json!("EnterResizeMode")), "handled");
    assert_eq!(
        init.interaction_mode,
        InteractionMode::Resize {
            target: ResizeTarget::Section(body)
        },
        "the selected section's handles"
    );
    use crate::application::view::handles::{Handle, ResizeSide};
    assert!(
        init.view
            .as_ref()
            .unwrap()
            .handle_center(Handle::Section {
                section: body,
                side: ResizeSide::SE
            })
            .is_some(),
        "the section's handles are shown"
    );

    act(init, json!("ExitMode"));
    assert_eq!(
        act(init, json!("EnterNodeEdit")),
        "handled",
        "a selected section enters its node's"
    );
    assert_eq!(init.interaction_mode, InteractionMode::NodeEdit { node: a });
    click(init, EMPTY);
    assert_eq!(
        init.interaction_mode,
        InteractionMode::Default,
        "a click outside leaves NodeEdit"
    );
}

/// **`EnterNodeEdit` on a node of one section opens the editor at once**,
/// and closing it leaves NodeEdit too, as on `main`.
#[test]
fn test_enter_node_edit_on_one_section_opens_the_editor_and_leaves_with_it() {
    let Some(mut app) = headless_app(&fixture()) else { return };
    let init = &mut app.init;
    let lone = node(init, 3);
    init.document.as_mut().unwrap().selection.select_only(lone);
    assert_eq!(act(init, json!("EnterNodeEdit")), "handled");
    assert!(init.text_edit.is_open(), "the editor opened at once");
    assert_eq!(init.interaction_mode, InteractionMode::NodeEdit { node: lone });
    tap(init, "Escape");
    assert_eq!(
        init.interaction_mode,
        InteractionMode::Default,
        "closing it leaves NodeEdit"
    );
}

/// **A double-click on empty canvas creates a node to edit — one
/// transaction — when `CreateOrphanNodeAndEdit` is bound**, as on `main`:
/// typing then a click outside is one entry holding the node and its
/// text; Escape leaves no node. Control: with it unbound, the double-click
/// creates nothing.
#[test]
fn test_create_orphan_on_empty_canvas_is_one_transaction() {
    let nodes =
        |init: &InitState| crate::application::document::selection::every_node(document(init).doc()).count();
    {
        let Some(mut app) = headless_app(&fixture()) else { return };
        let init = &mut app.init;
        let count = nodes(init);
        double_click(init, EMPTY);
        assert_eq!(nodes(init), count, "control: unbound, nothing is created");
        assert!(!init.text_edit.is_open());
    }
    let config = KeybindConfig {
        create_orphan_node_and_edit: vec!["Ctrl+Shift+n".to_string()],
        ..KeybindConfig::default()
    };
    let Some(mut app) = headless_app_with(&fixture(), config) else { return };
    let init = &mut app.init;
    let baseline = bytes(init);
    let count = nodes(init);
    double_click(init, EMPTY);
    assert!(
        init.text_edit.session().is_some_and(|s| s.created()),
        "the orphan's editor is open"
    );
    assert_eq!(nodes(init), count + 1);
    type_text(init, "new");
    click(init, Vec2::new(2000.0, -2000.0));
    assert_eq!(entries(init), 1, "one entry: the node and its text");
    assert_eq!(nodes(init), count + 1);
    act(init, json!("Undo"));
    assert_eq!(bytes(init), baseline);

    double_click(init, EMPTY);
    type_text(init, "never");
    tap(init, "Escape");
    assert_eq!(nodes(init), count, "cancel leaves no node");
    assert_eq!(bytes(init), baseline);
}
