// SPDX-License-Identifier: MPL-2.0

//! Live interaction on transactions through the real app (V1-C7, #248;
//! TEST_CONVENTIONS §T8): every drag that edits the map, the resize
//! mode's handles, the fast resize, the native touch handle and the
//! contextual color picker, driven by synthetic input — the IPC `input.*`
//! commands, which reach the handlers a winit event reaches — on the map
//! `dispatch/families/fixtures/live.mandala.json`:
//!
//! ```text
//! 1 "Root" ── far line ── 5 "Far" (two sections, min_size 160 × 80)
//! └─ 2 "Child", connector labeled "via"
//!    └─ 4 "Grand"
//! 3 "Other" ── link to 2, one control point
//! ```
//!
//! What each drag is held to (the issue's list):
//!
//! - after its frames, the document is exactly one `apply` of the
//!   request its final total makes ([`assert_same_document`] over every
//!   element of the tree);
//! - its release makes **one** history entry, and an undo gives back the
//!   map's saved bytes;
//! - Escape gives them back with no entry.

use std::sync::Arc;
use std::time::{Duration, Instant};

use baumhard::arena::NodeId;
use baumhard::document::element::{DocElement, DocKind};
use baumhard::document::format;
use baumhard::document::ids::{Document, NodeIdent};
use baumhard::document::resolve::resolve_text;
use baumhard::document::writer::transaction::TransactionKind;
use baumhard::document::writer::{ChangeSource, EditRequest};
use baumhard::gfx_structs::run::RunShape;
use glam::Vec2;
use serde_json::{json, Value};

use super::gpu_harness::headless_app;
use super::ipc_target::IpcCommandTarget;
use super::run_native_init::InitState;
use super::step::Beat;
use super::{DragState, InteractionMode, ResizeTarget};
use crate::application::document::{Interaction, MindMapDocument, TRANSACTION_OPEN_STATUS};
use crate::application::ipc::run_attached;
use crate::application::renderer::{CaptureFailure, FrameSkip, ModalLayer};
use crate::application::view::handles::{Handle, HandleSet, PathHandle, ResizeSide};
use crate::application::view::inspect::children_of_kind;

/// The fixture.
fn fixture() -> String {
    format!(
        "{}/src/application/app/dispatch/families/fixtures/live.mandala.json",
        env!("CARGO_MANIFEST_DIR")
    )
}

fn document(init: &InitState) -> &MindMapDocument {
    init.document
        .as_ref()
        .expect("the harness always builds a document")
}

fn document_mut(init: &mut InitState) -> &mut MindMapDocument {
    init.document
        .as_mut()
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

/// One frame: an injected sample, the drains — the one stage of a drag —
/// and the view's sync.
fn frame(init: &mut InitState) {
    init.input_context().drain_frame(Beat::Loop);
}

/// Run one IPC request through the real decoder and executor.
fn ipc(init: &mut InitState, request: Value) -> Value {
    run_attached(&request.to_string(), &mut IpcCommandTarget::new(init)).0
}

/// Send `request`, an `input.*` command, and hold that it reached the
/// handlers before its reply.
fn input(init: &mut InitState, request: Value) {
    let reply = ipc(init, request);
    assert_eq!(reply["result"]["applied"], true, "{reply}");
}

/// Move the pointer to `at` on the canvas, holding `mods`.
fn move_to(init: &mut InitState, at: Vec2, mods: &[&str]) {
    input(
        init,
        json!({"id": 1, "cmd": "input.mouse_move", "x": at.x, "y": at.y, "space": "canvas", "mods": mods}),
    );
}

/// Press or release `button` at `at` on the canvas.
fn button(init: &mut InitState, button: &str, state: &str, at: Vec2, mods: &[&str]) {
    input(
        init,
        json!({"id": 1, "cmd": "input.mouse_button", "button": button, "state": state,
               "x": at.x, "y": at.y, "space": "canvas", "mods": mods}),
    );
}

/// Tap the key `key`.
fn tap(init: &mut InitState, key: &str) {
    input(init, json!({"id": 1, "cmd": "input.key", "key": key}));
}

/// `act.action` with `action`, and its outcome.
fn act(init: &mut InitState, action: Value) -> String {
    let reply = ipc(init, json!({"id": 1, "cmd": "act.action", "action": action}));
    reply["result"]["outcome"]
        .as_str()
        .unwrap_or_else(|| panic!("act.action answers: {reply}"))
        .to_string()
}

/// The node with integer id `ident`.
fn node(init: &InitState, ident: u32) -> NodeId {
    document(init)
        .doc()
        .node_by_ident(NodeIdent(ident))
        .unwrap_or_else(|| panic!("node {ident}"))
}

/// The `index`th element of `kind` directly under `parent`.
fn child(init: &InitState, parent: NodeId, kind: DocKind, index: usize) -> NodeId {
    children_of_kind(document(init).doc(), parent, kind)
        .nth(index)
        .unwrap_or_else(|| panic!("{kind:?} {index} under {parent}"))
}

/// The drawn rectangle of `node`.
fn rect(init: &InitState, node: NodeId) -> baumhard::flow::Rect {
    init.view
        .as_ref()
        .expect("a view")
        .projector()
        .node_rect(node)
        .expect("the node is drawn")
}

/// The position of `node`.
fn position(init: &InitState, node: NodeId) -> Vec2 {
    super::live::position_of(document(init).doc(), node).expect("a node")
}

/// Where `handle` is shown, failing when it is not.
fn handle_at(init: &InitState, handle: Handle) -> Vec2 {
    init.view
        .as_ref()
        .expect("a view")
        .handle_center(handle)
        .unwrap_or_else(|| panic!("{handle:?} is shown"))
}

/// The app, on the fixture; `None` (skipped) with no adapter.
fn app() -> Option<super::gpu_harness::GpuApp> {
    headless_app(&fixture())
}

/// **Every element of `actual` equals the same element of `expected`**:
/// the same tree, by arena id, element for element and child for child.
/// What "the document equals one `apply` of the request" means while a
/// stage stands, where a save would write the committed map instead.
fn assert_same_document(actual: &Document, expected: &Document, what: &str) {
    let a: Vec<NodeId> = actual.tree().descendants().collect();
    let b: Vec<NodeId> = expected.tree().descendants().collect();
    assert_eq!(a, b, "{what}: the trees hold the same elements in the same order");
    for id in a {
        assert_eq!(actual.get(id), expected.get(id), "{what}: element {id:?}");
        assert_eq!(
            actual.parent(id),
            expected.parent(id),
            "{what}: the parent of {id:?}"
        );
    }
}

/// The document a single `apply` of the running drag's request makes of
/// `before` — the map as it was at the press — for its total and pointer
/// now.
fn one_apply_of_the_drag(init: &InitState, before: &Document) -> Document {
    let live = init.drag_state.live().expect("a drag runs");
    let projector = init.view.as_ref().expect("a view").projector();
    let steps = live
        .gesture
        .steps(before, projector, live.total())
        .expect("the drag's request builds");
    let mut expected = before.clone();
    expected
        .apply(EditRequest::new(steps, "expected"), ChangeSource::Input)
        .expect("the request applies");
    expected
}

/// Hold the three rules of a drag that ran to a release: one entry, and
/// an undo back to `baseline`'s bytes. `expected` is the map one apply of
/// its final request makes, which the committed map must be.
fn assert_committed_once(init: &mut InitState, expected: &Document, baseline: &str, what: &str) {
    assert!(
        matches!(init.drag_state, DragState::None),
        "{what}: the release ended the drag"
    );
    assert_eq!(
        document(init).open_interaction(),
        None,
        "{what}: no transaction is left open"
    );
    assert_eq!(entries(init), 1, "{what}: the release made one history entry");
    assert_eq!(
        bytes(init),
        format::save(expected).expect("saves"),
        "{what}: the committed map is one apply of the final request"
    );
    assert_eq!(act(init, json!("Undo")), "handled");
    frame(init);
    assert_eq!(bytes(init), baseline, "{what}: undo gives back the saved map");
}

/// Drag from `from` by each of `travel`, in turn, a frame after each, and
/// return where the pointer ended. The press is at `from`.
fn drag(init: &mut InitState, from: Vec2, travel: &[Vec2], mods: &[&str]) -> Vec2 {
    button(init, "left", "press", from, mods);
    let mut at = from;
    for &step in travel {
        at = from + step;
        move_to(init, at, mods);
        frame(init);
    }
    at
}

/// The travel of a gentle drag: six moves, a frame after each, to
/// `(30, 18)` from the press.
fn gentle() -> Vec<Vec2> {
    (1..=6).map(|k| Vec2::new(5.0, 3.0) * k as f32).collect()
}

/// **A node drag is one transaction**: every frame of it stages the
/// request for its total since the press, so after six frames the
/// document — the node and its subtree moved — is exactly one `apply` of
/// the final request; nothing is in the history and a save writes the
/// map as it was; the release makes one entry, which an undo takes back
/// to the saved bytes.
///
/// Controls: the node really moved by the total (an equality against a
/// request that moved nothing would pass the first check vacuously), and
/// its child moved with it.
#[test]
fn test_a_node_drag_is_one_apply_of_its_final_request_and_one_entry() {
    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    let baseline = bytes(init);
    let before = document(init).doc().clone();
    let (n2, n4) = (node(init, 2), node(init, 4));
    let (p2, p4) = (position(init, n2), position(init, n4));
    let from = rect(init, n2).center();
    let at = drag(init, from, &gentle(), &[]);
    assert!(
        matches!(&init.drag_state, DragState::Dragging(live) if live.gesture.word() == "MoveNodes"),
        "the drag moves nodes"
    );
    let expected = one_apply_of_the_drag(init, &before);
    assert_same_document(document(init).doc(), &expected, "after six frames");
    let total = init.drag_state.live().expect("a drag").total();
    assert!(
        (total - Vec2::new(30.0, 18.0)).length() < 1e-3,
        "the total is the travel: {total}"
    );
    assert!(
        (position(init, n2) - (p2 + total)).length() < 1e-3,
        "the node moved by it"
    );
    assert!(
        (position(init, n4) - (p4 + total)).length() < 1e-3,
        "and its subtree with it"
    );
    assert_eq!(entries(init), 0, "a stage is not history");
    assert_eq!(
        document_mut(init).save_json().expect("saves"),
        baseline,
        "a save mid-drag writes the committed map"
    );
    button(init, "left", "release", at, &[]);
    frame(init);
    assert_committed_once(init, &expected, &baseline, "node drag");
}

/// **Alt drags a node alone; Shift drags every selected node with it**,
/// as on `main`, and the node a Shift drag grabbed joins the selection,
/// so the tint covers every node that moves (#395's review).
///
/// Controls: the plain drag above moves the child; and a plain drag of a
/// node not selected makes it the whole selection.
#[test]
fn test_alt_drags_a_node_alone_and_shift_drags_the_selection() {
    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    let (n2, n3, n4) = (node(init, 2), node(init, 3), node(init, 4));
    let (p2, p3, p4) = (position(init, n2), position(init, n3), position(init, n4));
    let from = rect(init, n2).center();
    let at = drag(init, from, &gentle(), &["alt"]);
    button(init, "left", "release", at, &["alt"]);
    frame(init);
    assert!(position(init, n2) != p2, "Alt still drags the node");
    assert_eq!(position(init, n4), p4, "but not its child");

    document_mut(init).selection.set([n3]);
    frame(init);
    let p2 = position(init, n2);
    let from = rect(init, n2).center();
    let at = drag(init, from, &gentle(), &["shift"]);
    button(init, "left", "release", at, &["shift"]);
    frame(init);
    let moved = position(init, n2) - p2;
    assert!(moved.length() > 1.0);
    assert!(
        (position(init, n3) - (p3 + moved)).length() < 1e-3,
        "the selected node moved as far"
    );
    assert_eq!(entries(init), 2, "each drag is one entry");
    assert_eq!(
        document(init).selection.items(),
        &[n3, n2],
        "the Shift drag's node joined the selection"
    );

    document_mut(init).selection.set([n3]);
    let from = rect(init, n2).center();
    let at = drag(init, from, &gentle(), &[]);
    button(init, "left", "release", at, &[]);
    frame(init);
    assert_eq!(
        document(init).selection.items(),
        &[n2],
        "control: a plain drag makes the node the selection"
    );
}

/// **A stage is absolute from the press, never accumulated**: a drag to
/// +10, then +20, then back to +5 ends at +5 — mid-drag and committed.
///
/// Control: the middle frame stood at +20, so the last frame's +5 is not
/// a stage that never ran.
#[test]
fn test_a_drag_to_ten_then_twenty_then_five_ends_at_five() {
    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    let n3 = node(init, 3);
    let p3 = position(init, n3);
    let from = rect(init, n3).center();
    button(init, "left", "press", from, &[]);
    move_to(init, from + Vec2::new(10.0, 0.0), &[]);
    frame(init);
    assert!((position(init, n3) - (p3 + Vec2::new(10.0, 0.0))).length() < 1e-3);
    move_to(init, from + Vec2::new(20.0, 0.0), &[]);
    frame(init);
    assert!(
        (position(init, n3) - (p3 + Vec2::new(20.0, 0.0))).length() < 1e-3,
        "control: the frame at +20 staged +20"
    );
    move_to(init, from + Vec2::new(5.0, 0.0), &[]);
    frame(init);
    assert!(
        (position(init, n3) - (p3 + Vec2::new(5.0, 0.0))).length() < 1e-3,
        "back at +5"
    );
    button(init, "left", "release", from + Vec2::new(5.0, 0.0), &[]);
    frame(init);
    assert!(
        (position(init, n3) - (p3 + Vec2::new(5.0, 0.0))).length() < 1e-3,
        "committed at +5"
    );
    assert_eq!(entries(init), 1);
}

/// **Input never writes the document; the frame stages it, once**: many
/// moves between two frames stage nothing until the frame, and the frame
/// stages one change for all of them.
///
/// Control: the frame that follows does change the document.
#[test]
fn test_moves_between_frames_stage_once_at_the_frame() {
    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    let n3 = node(init, 3);
    let p3 = position(init, n3);
    let from = rect(init, n3).center();
    button(init, "left", "press", from, &[]);
    move_to(init, from + Vec2::new(8.0, 0.0), &[]);
    frame(init);
    let staged = position(init, n3);
    let fed = init.view.as_ref().expect("a view").pending_feed().changes.len();
    for k in 1..=5 {
        move_to(init, from + Vec2::new(8.0 + 4.0 * k as f32, 0.0), &[]);
    }
    assert_eq!(position(init, n3), staged, "five moves wrote nothing");
    frame(init);
    assert!(
        (position(init, n3) - (p3 + Vec2::new(28.0, 0.0))).length() < 1e-3,
        "the frame staged all five"
    );
    let records = &init.view.as_ref().expect("a view").pending_feed().changes[fed..];
    assert_eq!(records.len(), 1, "one stage, one change record: {records:?}");
}

/// **Escape cancels a drag**: the document is exactly as before the
/// press, element for element, with no entry and no transaction open.
///
/// Control: before the key the node had moved.
#[test]
fn test_escape_cancels_a_drag_and_the_map_is_as_before() {
    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    let baseline = bytes(init);
    let before = document(init).doc().clone();
    let n2 = node(init, 2);
    let p2 = position(init, n2);
    let from = rect(init, n2).center();
    let at = drag(init, from, &gentle(), &[]);
    assert!(position(init, n2) != p2, "control: the drag moved the node");
    tap(init, "Escape");
    frame(init);
    assert!(matches!(init.drag_state, DragState::None));
    assert_eq!(document(init).open_interaction(), None);
    assert_same_document(document(init).doc(), &before, "after Escape");
    assert_eq!(entries(init), 0);
    button(init, "left", "release", at, &[]);
    frame(init);
    assert_eq!(entries(init), 0, "the release after it commits nothing");
    assert_eq!(bytes(init), baseline);
}

/// **Undo during a drag cancels it** (R36): the map is as before the
/// press, no entry, and the drag ends at its next frame; the release
/// commits nothing.
#[test]
fn test_undo_during_a_drag_cancels_it() {
    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    let before = document(init).doc().clone();
    let n2 = node(init, 2);
    let from = rect(init, n2).center();
    let at = drag(init, from, &gentle(), &[]);
    assert_eq!(
        act(init, json!("Undo")),
        "handled",
        "the undo cancels the open drag"
    );
    frame(init);
    assert!(
        matches!(init.drag_state, DragState::None),
        "the drag ended at its frame"
    );
    assert_same_document(document(init).doc(), &before, "after the undo");
    move_to(init, at + Vec2::new(10.0, 0.0), &[]);
    button(init, "left", "release", at, &[]);
    frame(init);
    assert_eq!(entries(init), 0);
    assert_same_document(document(init).doc(), &before, "after the release");
}

/// **A drag while another interactive transaction is open is refused**
/// (D28): nothing is committed, no drag starts, the open transaction is
/// still open, the selection is as it was (#395's review: the press
/// reselected before the refusal), and the status line says why.
///
/// Control: once that transaction is canceled the same drag moves the
/// node, and makes it the selection.
#[test]
fn test_a_drag_while_another_transaction_is_open_is_refused() {
    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    let (n2, n3) = (node(init, 2), node(init, 3));
    let p2 = position(init, n2);
    document_mut(init).selection.set([n3]);
    assert!(document_mut(init).begin(
        ChangeSource::Action,
        TransactionKind::Interactive,
        Interaction::Test
    ));
    let from = rect(init, n2).center();
    button(init, "left", "press", from, &[]);
    move_to(init, from + Vec2::new(8.0, 0.0), &[]);
    assert!(
        matches!(init.drag_state, DragState::None),
        "the crossing started no drag, before any frame ran"
    );
    let at = drag(init, from, &gentle(), &[]);
    assert!(
        matches!(init.drag_state, DragState::None),
        "nor did any frame after it"
    );
    assert_eq!(document(init).status(), Some(TRANSACTION_OPEN_STATUS));
    assert_eq!(
        document(init).open_interaction(),
        Some(Interaction::Test),
        "and the other is still open"
    );
    assert_eq!(position(init, n2), p2);
    button(init, "left", "release", at, &[]);
    frame(init);
    assert_eq!(entries(init), 0, "nothing was committed");
    assert_eq!(
        document(init).selection.items(),
        &[n3],
        "the selection is as it was"
    );

    assert!(document_mut(init).cancel(Interaction::Test));
    let at = drag(init, from, &gentle(), &[]);
    button(init, "left", "release", at, &[]);
    frame(init);
    assert!(
        position(init, n2) != p2,
        "control: with it closed, the drag moves the node"
    );
    assert_eq!(entries(init), 1);
    assert_eq!(document(init).selection.items(), &[n2], "control: and selects it");
}

/// **A lost focus cancels a drag**: no release will commit it, so the map
/// is as before and no transaction is left to refuse every later change.
#[test]
fn test_a_lost_focus_cancels_a_drag() {
    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    let before = document(init).doc().clone();
    let n2 = node(init, 2);
    let from = rect(init, n2).center();
    drag(init, from, &gentle(), &[]);
    assert!(init.input_context().on_focus_lost());
    frame(init);
    assert!(matches!(init.drag_state, DragState::None));
    assert_eq!(document(init).open_interaction(), None, "nothing is left open");
    assert_same_document(document(init).doc(), &before, "after the focus loss");
}

/// The minimum size `node` holds.
fn min_size(init: &InitState, node: NodeId) -> Option<Vec2> {
    match document(init).doc().get(node) {
        Some(DocElement::Node(data)) => data.min_size,
        Some(DocElement::Section(data)) => data.min_size,
        _ => panic!("{node:?} is a node or a section"),
    }
}

/// Enter the resize mode on the selection, and draw its handles.
fn resize_mode(init: &mut InitState) {
    assert_eq!(act(init, json!("EnterResizeMode")), "handled");
    frame(init);
}

/// **The handles follow a resize of a node that draws no frame** (#395's
/// review): node 2 draws none, so growing it writes no run it owns. Its
/// south-east handle, dragged, stays on the drawn corner —
/// `node_rect().max()` — mid-drag, after the commit, after an undo and
/// after a redo: the handle chrome follows the projector's geometry
/// (`Projector::geometry_moved`), not the runs a node owns.
///
/// Controls, seen red: following on the runs the target owns
/// (the code #395 shipped with, which `view::caret::touches` still asks
/// for the caret, beside `Projector::geometry_moved`), and following
/// nothing once the targets are shown. And here, the corner moved: a
/// handle that stayed put would not be on it.
#[test]
fn test_the_handles_follow_a_frameless_nodes_resize() {
    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    let n2 = node(init, 2);
    let se = Handle::Node {
        node: n2,
        side: ResizeSide::SE,
    };
    document_mut(init).selection.select_only(n2);
    resize_mode(init);
    let start = rect(init, n2);
    assert!(
        handle_at(init, se).distance(start.max()) < 1e-3,
        "the handle is on the drawn corner"
    );
    let on_the_corner = |init: &InitState, what: &str| {
        let corner = rect(init, n2).max();
        let center = handle_at(init, se);
        assert!(
            center.distance(corner) < 1e-3,
            "{what}: the handle is at {center}, the corner at {corner}"
        );
        corner
    };
    let travel: Vec<Vec2> = (1..=4).map(|k| Vec2::new(25.0, 12.0) * k as f32).collect();
    let at = drag(init, start.max(), &travel, &[]);
    let grown = on_the_corner(init, "mid-drag");
    assert!(
        grown.distance(start.max()) > 50.0,
        "control: the corner moved, from {} to {grown}",
        start.max()
    );
    button(init, "left", "release", at, &[]);
    frame(init);
    assert_eq!(entries(init), 1);
    assert!(on_the_corner(init, "after the commit").distance(grown) < 1e-3);
    assert_eq!(act(init, json!("Undo")), "handled");
    frame(init);
    assert!(on_the_corner(init, "after an undo").distance(start.max()) < 1e-3);
    assert_eq!(act(init, json!("Redo")), "handled");
    frame(init);
    assert!(on_the_corner(init, "after a redo").distance(grown) < 1e-3);
}

/// **A resize handle is a transaction**: in the resize mode on node 5,
/// its south-east handle dragged `(40, 20)` stages the node's minimum
/// size as its drawn size grown by that — one apply of the final request
/// mid-drag — and the release makes one entry an undo takes back.
///
/// Controls: outside the resize mode no node handle is shown, so the
/// press cannot be a handle's; and the north-west handle moves the
/// node's position while its far corner stays put, held at its content
/// when dragged far past it.
#[test]
fn test_a_node_resize_handle_is_one_transaction() {
    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    let baseline = bytes(init);
    let before = document(init).doc().clone();
    let n5 = node(init, 5);
    let start = rect(init, n5);
    let se = Handle::Node {
        node: n5,
        side: ResizeSide::SE,
    };
    assert_eq!(
        init.view.as_ref().expect("a view").handle_center(se),
        None,
        "control: no mode, no handle"
    );
    document_mut(init).selection.select_only(n5);
    resize_mode(init);
    assert_eq!(
        init.interaction_mode,
        InteractionMode::Resize {
            target: ResizeTarget::Node(n5)
        }
    );
    let from = handle_at(init, se);
    assert!(
        (from - start.max()).length() < 1e-3,
        "the handle is on the drawn corner"
    );
    let travel: Vec<Vec2> = (1..=4).map(|k| Vec2::new(10.0, 5.0) * k as f32).collect();
    let at = drag(init, from, &travel, &[]);
    let expected = one_apply_of_the_drag(init, &before);
    assert_same_document(document(init).doc(), &expected, "mid-resize");
    let grown = min_size(init, n5).expect("a minimum was staged");
    assert!(
        (grown - (start.size + Vec2::new(40.0, 20.0))).length() < 1e-3,
        "{grown}"
    );
    assert_eq!(
        position(init, n5),
        start.origin,
        "a south-east handle leaves the position"
    );
    button(init, "left", "release", at, &[]);
    frame(init);
    assert_committed_once(init, &expected, &baseline, "node resize");

    // The north-west handle, pulled far past the content: the far corner
    // holds, and the node stops at what it holds rather than slide.
    let nw = Handle::Node {
        node: n5,
        side: ResizeSide::NW,
    };
    let from = handle_at(init, nw);
    let at = drag(init, from, &[Vec2::new(20.0, 10.0), Vec2::new(400.0, 400.0)], &[]);
    let size = min_size(init, n5).expect("staged");
    let far = position(init, n5) + size;
    assert!(
        (far - start.max()).length() < 1e-3,
        "the far corner stays put: {far} vs {}",
        start.max()
    );
    assert!(
        size.x > 0.0 && size.y > 0.0 && size.x < start.size.x,
        "held at the content: {size}"
    );
    button(init, "left", "release", at, &[]);
    frame(init);
    assert!(
        (rect(init, n5).max() - start.max()).length() < 1e-3,
        "the node drawn has not slid"
    );
}

/// **A section's resize handles resize the section** (the resize mode on a
/// selected section, which a click in node editing selects; here the
/// harness selects it, and `tests_gpu_text` drives node editing): its
/// south-east handle dragged `(30, 12)` stages its minimum size, one
/// entry.
#[test]
fn test_a_section_resize_handle_is_one_transaction() {
    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    let baseline = bytes(init);
    let before = document(init).doc().clone();
    let n5 = node(init, 5);
    let section = child(init, n5, DocKind::Section, 1);
    document_mut(init).selection.set([section]);
    resize_mode(init);
    assert_eq!(
        init.interaction_mode,
        InteractionMode::Resize {
            target: ResizeTarget::Section(section)
        }
    );
    let start = init
        .view
        .as_ref()
        .expect("a view")
        .projector()
        .section_rect(section)
        .expect("drawn");
    let from = handle_at(
        init,
        Handle::Section {
            section,
            side: ResizeSide::SE,
        },
    );
    let at = drag(init, from, &[Vec2::new(15.0, 6.0), Vec2::new(30.0, 12.0)], &[]);
    let expected = one_apply_of_the_drag(init, &before);
    assert_same_document(document(init).doc(), &expected, "mid-resize");
    let grown = min_size(init, section).expect("staged");
    assert!(
        (grown - (start.size + Vec2::new(30.0, 12.0))).length() < 1e-3,
        "{grown}"
    );
    button(init, "left", "release", at, &[]);
    frame(init);
    assert_committed_once(init, &expected, &baseline, "section resize");
}

/// **A section move is one transaction** (node editing starts it, which
/// `tests_gpu_text` drives; here the harness does): its offset is staged at its start plus the
/// travel, one entry.
#[test]
fn test_a_section_move_is_one_transaction() {
    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    let baseline = bytes(init);
    let before = document(init).doc().clone();
    let n5 = node(init, 5);
    let section = child(init, n5, DocKind::Section, 1);
    let start = super::live::offset_of(document(init).doc(), section).expect("a section");
    let from = rect(init, n5).center();
    move_to(init, from, &[]);
    button(init, "left", "press", from, &[]);
    let gesture = super::live::grab::move_section(document(init).doc(), section).expect("a section");
    assert!(super::event_cursor_moved::start_drag(
        &mut init.input_context(),
        gesture,
        crate::application::platform::input::MouseButton::Left,
        Vec2::ZERO,
    ));
    for k in 1..=3 {
        move_to(init, from + Vec2::new(6.0, 4.0) * k as f32, &[]);
        frame(init);
    }
    let expected = one_apply_of_the_drag(init, &before);
    assert_same_document(document(init).doc(), &expected, "mid-move");
    let offset = super::live::offset_of(document(init).doc(), section).expect("a section");
    assert!(
        (offset - (start + Vec2::new(18.0, 12.0))).length() < 1e-3,
        "{offset}"
    );
    button(init, "left", "release", from + Vec2::new(18.0, 12.0), &[]);
    frame(init);
    assert_committed_once(init, &expected, &baseline, "section move");
}

/// The control points of `path`.
fn points(init: &InitState, path: NodeId) -> Vec<Vec2> {
    crate::application::view::handles::path_data(document(init).doc(), path)
        .expect("a path")
        .control_points
        .clone()
}

/// **A selected path's midpoint handle adds its control point** where the
/// drag takes it (#248's ruling C1): the path passes under the pointer —
/// the control point is the drag's travel past where the curve's middle
/// was — and the release makes one entry; once it has a point, the path
/// shows that point's handle and no midpoint.
///
/// Control: the path had none before, and shows no control handle.
#[test]
fn test_a_paths_midpoint_handle_adds_its_control_point() {
    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    let baseline = bytes(init);
    let before = document(init).doc().clone();
    let n2 = node(init, 2);
    let connector = child(init, n2, DocKind::Connector, 0);
    assert!(points(init, connector).is_empty(), "control: no point yet");
    document_mut(init).selection.select_only(connector);
    frame(init);
    let mid = Handle::Path {
        path: connector,
        handle: PathHandle::Midpoint,
    };
    let control = Handle::Path {
        path: connector,
        handle: PathHandle::Control(0),
    };
    assert_eq!(init.view.as_ref().expect("a view").handle_center(control), None);
    let from = handle_at(init, mid);
    let (t, off) = init
        .view
        .as_ref()
        .expect("a view")
        .projector()
        .label_place_at(connector, from)
        .expect("drawn");
    assert!(
        (t - 0.5).abs() < 0.05 && off.abs() < 0.5,
        "the midpoint is halfway along the path: t {t}, off {off}"
    );
    let at = drag(init, from, &[Vec2::new(0.0, 15.0), Vec2::new(0.0, 30.0)], &[]);
    let expected = one_apply_of_the_drag(init, &before);
    assert_same_document(document(init).doc(), &expected, "mid-drag");
    assert_eq!(points(init, connector).len(), 1, "one point is staged");
    let shown = handle_at(init, control);
    assert!(
        (shown - at).length() < 2.0,
        "the path passes under the pointer: {shown} vs {at}"
    );
    button(init, "left", "release", at, &[]);
    frame(init);
    assert_eq!(
        init.view.as_ref().expect("a view").handle_center(mid),
        None,
        "no midpoint once it has a point"
    );
    assert_committed_once(init, &expected, &baseline, "midpoint drag");
}

/// **A control point's handle moves the point by the drag's travel**, and
/// **an end's handle attaches the end to the side nearest the pointer**:
/// each one transaction, one entry.
#[test]
fn test_a_control_point_and_an_end_handle_are_transactions() {
    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    let baseline = bytes(init);
    let before = document(init).doc().clone();
    let n3 = node(init, 3);
    let link = child(init, n3, DocKind::Link, 0);
    let start = points(init, link);
    document_mut(init).selection.select_only(link);
    frame(init);
    let from = handle_at(
        init,
        Handle::Path {
            path: link,
            handle: PathHandle::Control(0),
        },
    );
    let at = drag(init, from, &[Vec2::new(10.0, 5.0), Vec2::new(20.0, 10.0)], &[]);
    let expected = one_apply_of_the_drag(init, &before);
    assert_same_document(document(init).doc(), &expected, "control point mid-drag");
    assert!((points(init, link)[0] - (start[0] + Vec2::new(20.0, 10.0))).length() < 1e-3);
    button(init, "left", "release", at, &[]);
    frame(init);
    assert_committed_once(init, &expected, &baseline, "control point drag");

    // The start, at node 3, dragged above it: the start attaches on top.
    let before = document(init).doc().clone();
    let from = handle_at(
        init,
        Handle::Path {
            path: link,
            handle: PathHandle::Start,
        },
    );
    let top = rect(init, n3);
    let target = Vec2::new(top.center().x, top.origin.y - 20.0);
    let at = drag(init, from, &[(from + target) * 0.5 - from, target - from], &[]);
    let anchors = crate::application::view::handles::path_data(document(init).doc(), link)
        .expect("a path")
        .anchors;
    assert_eq!(
        anchors.0,
        baumhard::document::values::Anchor::Top,
        "the start is on top"
    );
    let expected = one_apply_of_the_drag(init, &before);
    button(init, "left", "release", at, &[]);
    frame(init);
    assert_eq!(entries(init), 1, "one entry for the end's drag");
    assert_eq!(bytes(init), format::save(&expected).expect("saves"));
}

/// **A label slides along its path and off it**: pressing the connector's
/// label and dragging it stages the label's `t` and offset that put it
/// under the pointer (`Projector::label_place_at`), one entry.
#[test]
fn test_a_label_drag_is_one_transaction() {
    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    let baseline = bytes(init);
    let before = document(init).doc().clone();
    let n2 = node(init, 2);
    let connector = child(init, n2, DocKind::Connector, 0);
    let label = child(init, connector, DocKind::Label, 0);
    let from = init
        .view
        .as_ref()
        .expect("a view")
        .projector()
        .label_pos(label)
        .expect("drawn");
    let at = drag(init, from, &[Vec2::new(12.0, 6.0), Vec2::new(24.0, 12.0)], &[]);
    assert!(
        matches!(&init.drag_state, DragState::Dragging(live) if live.gesture.word() == "Label"),
        "the press grabbed the label"
    );
    let expected = one_apply_of_the_drag(init, &before);
    assert_same_document(document(init).doc(), &expected, "mid-drag");
    let centered = init
        .view
        .as_ref()
        .expect("a view")
        .projector()
        .label_pos(label)
        .expect("drawn");
    assert!(
        (centered - at).length() < 1.0,
        "the label centers under the pointer: {centered} vs {at}"
    );
    button(init, "left", "release", at, &[]);
    frame(init);
    assert_committed_once(init, &expected, &baseline, "label drag");
}

/// **A fast resize — Ctrl and the right button, dragged on a node — grabs
/// the corner of the quadrant it was pressed in and resizes from there**,
/// a transaction the right button's release commits, as on `main`.
#[test]
fn test_a_fast_resize_resizes_from_the_pressed_corner() {
    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    let baseline = bytes(init);
    let before = document(init).doc().clone();
    let n5 = node(init, 5);
    let start = rect(init, n5);
    let from = start.max() - Vec2::new(10.0, 10.0);
    move_to(init, from, &["ctrl"]);
    button(init, "right", "press", from, &["ctrl"]);
    for k in 1..=3 {
        move_to(init, from + Vec2::new(10.0, 6.0) * k as f32, &["ctrl"]);
        frame(init);
    }
    assert!(
        matches!(&init.drag_state, DragState::Dragging(live)
            if matches!(live.gesture, super::live::Gesture::ResizeNode { side: ResizeSide::SE, .. })),
        "the south-east corner is grabbed"
    );
    let expected = one_apply_of_the_drag(init, &before);
    assert_same_document(document(init).doc(), &expected, "mid-resize");
    button(init, "right", "release", from + Vec2::new(30.0, 18.0), &["ctrl"]);
    frame(init);
    assert_committed_once(init, &expected, &baseline, "fast resize");
}

/// One finger event, on the canvas.
fn touch(init: &mut InitState, phase: &str, at: Vec2) {
    input(
        init,
        json!({"id": 1, "cmd": "input.touch", "phase": phase, "pointer_id": 0,
               "x": at.x, "y": at.y, "space": "canvas"}),
    );
}

/// **A finger on a resize handle resizes as the mouse does** (native,
/// `touch_handle`): in the resize mode, a finger that starts on a node's
/// handle grabs it, its moves stage the resize, and its lift commits one
/// entry.
///
/// Control: a finger that starts off every handle is the gesture
/// recognizer's one-finger pan, and changes nothing in the map.
#[test]
fn test_a_finger_on_a_resize_handle_resizes_as_the_mouse_does() {
    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    let baseline = bytes(init);
    let n5 = node(init, 5);
    let start = rect(init, n5);
    document_mut(init).selection.select_only(n5);
    resize_mode(init);

    let off = start.origin - Vec2::new(80.0, 80.0);
    touch(init, "started", off);
    for k in 1..=4 {
        touch(init, "moved", off + Vec2::new(10.0, 10.0) * k as f32);
        frame(init);
    }
    touch(init, "ended", off + Vec2::new(40.0, 40.0));
    frame(init);
    assert_eq!(
        bytes(init),
        baseline,
        "control: a finger off the handles pans, and edits nothing"
    );
    assert_eq!(entries(init), 0);

    let from = handle_at(
        init,
        Handle::Node {
            node: n5,
            side: ResizeSide::SE,
        },
    );
    touch(init, "started", from);
    for k in 1..=4 {
        touch(init, "moved", from + Vec2::new(8.0, 4.0) * k as f32);
        frame(init);
    }
    assert!(
        matches!(init.drag_state, DragState::Dragging(_)),
        "the finger drives the resize"
    );
    touch(init, "ended", from + Vec2::new(32.0, 16.0));
    frame(init);
    assert_eq!(entries(init), 1, "the lift committed one entry");
    let grown = min_size(init, n5).expect("a minimum");
    assert!(
        (grown - (start.size + Vec2::new(32.0, 16.0))).length() < 1e-3,
        "{grown}"
    );
}

/// **An OS cancel of a finger on a resize handle cancels the resize**
/// (#395's review): the OS takes the touch away (a system gesture, a
/// call) mid-resize, no lift is coming, and the transaction is canceled
/// — the map as saved, no entry, no drag left — as a lost focus cancels
/// one; the next finger on the handle resizes from scratch.
///
/// Control: the same resize ended by a lift commits one entry (the
/// cancel is the OS's doing, not a resize that staged nothing). And
/// seen red: `Phase::Cancelled` routed to the release, as #395 shipped.
#[test]
fn test_an_os_touch_cancel_cancels_a_handle_resize() {
    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    let baseline = bytes(init);
    let n5 = node(init, 5);
    document_mut(init).selection.select_only(n5);
    resize_mode(init);
    let from = handle_at(
        init,
        Handle::Node {
            node: n5,
            side: ResizeSide::SE,
        },
    );
    let saved = min_size(init, n5);
    let finger = |init: &mut InitState, end: &str| {
        touch(init, "started", from);
        for k in 1..=4 {
            touch(init, "moved", from + Vec2::new(8.0, 4.0) * k as f32);
            frame(init);
        }
        assert!(
            matches!(init.drag_state, DragState::Dragging(_)),
            "the finger drives the resize"
        );
        assert_ne!(min_size(init, n5), saved, "a size is staged");
        touch(init, end, from + Vec2::new(32.0, 16.0));
        frame(init);
    };
    finger(init, "canceled");
    assert!(matches!(init.drag_state, DragState::None), "no drag is left");
    assert_eq!(document(init).open_interaction(), None, "no transaction is left");
    assert_eq!(entries(init), 0, "a cancel makes no entry");
    assert_eq!(bytes(init), baseline, "the map is as saved");

    finger(init, "ended");
    assert_eq!(entries(init), 1, "control: the lift commits one entry");
}

/// The open picker's wheel.
fn wheel(init: &InitState) -> crate::application::color_picker::Wheel {
    init.color_picker_state
        .as_open()
        .and_then(|picker| picker.wheel)
        .expect("the picker is open and laid out")
}

/// Finger `id`'s event at `at`, a point on the surface, and the frame after.
fn finger(init: &mut InitState, id: u64, phase: &str, at: Vec2) {
    input(
        init,
        json!({"id": 1, "cmd": "input.touch", "phase": phase, "pointer_id": id, "x": at.x, "y": at.y}),
    );
    frame(init);
}

/// An open picker's color, gesture, hovered color and whether the pointer
/// is on its heart.
type Picking = (
    (f32, f32, f32),
    Option<crate::application::color_picker::PickerGesture>,
    Option<(f32, f32, f32)>,
    bool,
);

/// The open picker as [`Picking`].
fn picking(init: &InitState) -> Picking {
    let picker = init.color_picker_state.as_open().expect("the picker is open");
    let color = (picker.hue_deg, picker.sat, picker.val);
    (color, picker.gesture, picker.hover_preview, picker.on_heart)
}

/// Where the camera is and what it shows a unit at.
fn camera(init: &InitState) -> (Vec2, f32) {
    let camera = init.renderer.camera();
    (camera.position, camera.pixels_per_unit())
}

/// **A finger on the wheel does what the left button does there** (#439):
/// it picks where it lands, slides on, picks from another zone, and a
/// touch of the heart commits — the document is the one the mouse makes
/// at the same places. On the way each place is staged on the node, the
/// map does not pan, and a lift leaves no hover.
///
/// Rule 3 is in it: the heart commits where the finger lifts, so while it
/// rests there the picker is open with nothing committed.
///
/// Controls: the node's color changed at each step; and a finger the
/// recognizer has instead picks nothing.
#[test]
fn test_a_finger_picks_slides_and_commits_on_the_wheel_as_the_mouse_does() {
    let mut made = Vec::new();
    for by_finger in [false, true] {
        let Some(mut app) = app() else { return };
        let init = &mut app.init;
        let n2 = node(init, 2);
        document_mut(init).selection.select_only(n2);
        open_picker(init);
        let lay = wheel(init);
        let seen = camera(init);
        let color = |init: &InitState| resolve_text(document(init).doc().tree(), n2, &mut ()).color;
        let mut staged = vec![color(init)];
        // A slide over the rosette, from a mark to one far from it and off
        // the zone's outer edge; then the trail's brightness.
        let strokes = [
            [lay.mark(2, 3), lay.mark(5, 9), lay.letter(12, 0.0)],
            [lay.dot(2), lay.dot(4), lay.dot(5)],
        ];
        for stroke in strokes {
            if by_finger {
                finger(init, 4, "started", stroke[0]);
                staged.push(color(init));
                for at in &stroke[1..] {
                    finger(init, 4, "moved", *at);
                    staged.push(color(init));
                }
                finger(init, 4, "ended", stroke[2]);
                let (_, gesture, hover, on_heart) = picking(init);
                assert_eq!((gesture, hover, on_heart), (None, None, false), "the lift");
            } else {
                let button = |init: &mut InitState, state: &str, at: Vec2| {
                    input(
                        init,
                        json!({"id": 1, "cmd": "input.mouse_button", "button": "left", "state": state,
                               "x": at.x, "y": at.y}),
                    )
                };
                button(init, "press", stroke[0]);
                for at in &stroke[1..] {
                    move_on_surface(init, *at);
                    frame(init);
                }
                button(init, "release", stroke[2]);
            }
        }
        if by_finger {
            let steps = staged.len();
            staged.dedup();
            assert_eq!(staged.len(), steps, "each place staged its color: {staged:?}");
            assert_eq!(camera(init), seen, "the map did not pan");
            finger(init, 4, "started", lay.heart());
            assert!(picking(init).3, "the heart answers the finger");
            assert_eq!(entries(init), 0, "and commits nothing under it");
            finger(init, 4, "ended", lay.heart());
        } else {
            click_on_surface(init, lay.heart());
            frame(init);
        }
        assert!(!init.color_picker_state.is_open(), "the heart closed it");
        assert_eq!(entries(init), 1);
        made.push(bytes(init));
    }
    assert!(made[0] == made[1], "the finger's document is the mouse's");
}

/// **A finger that slides off the heart commits nothing**, and one that
/// slides onto it from a mark goes on picking (#439, rule 3): the picker
/// stays open, what the first passes over is not previewed, and back on
/// the heart its lift commits.
///
/// Control: that last lift, one entry.
#[test]
fn test_the_heart_commits_where_the_finger_lifts() {
    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    let n2 = node(init, 2);
    document_mut(init).selection.select_only(n2);
    open_picker(init);
    let lay = wheel(init);
    let (mark, heart) = (lay.mark(4, 6), lay.heart());
    finger(init, 0, "started", mark);
    finger(init, 0, "moved", heart);
    assert!(picking(init).1.is_some(), "the slide goes on");
    finger(init, 0, "moved", mark);
    finger(init, 0, "ended", mark);
    let picked = picking(init).0;

    finger(init, 0, "started", heart);
    finger(init, 0, "moved", mark);
    assert_eq!(picking(init), (picked, None, None, false), "off the heart");
    finger(init, 0, "ended", mark);
    assert_eq!(picking(init), (picked, None, None, false));
    assert_eq!(entries(init), 0, "a lift off the heart commits nothing");

    finger(init, 0, "started", heart);
    finger(init, 0, "moved", mark);
    finger(init, 0, "moved", heart);
    assert!(picking(init).3, "on it again");
    finger(init, 0, "ended", heart);
    assert!(!init.color_picker_state.is_open());
    assert_eq!(entries(init), 1, "control: the lift on the heart commits");
}

/// **Beside the wheel a finger is the map's** (#439, rule 2): a slide pans
/// and two fingers zoom, one of them over the wheel, with the picker open
/// and its color as it was; a tap is the click there, which cancels the
/// contextual picker and selects nothing; and beside the standalone
/// palette it selects the node under it, as a click does.
///
/// Controls: the camera moved by the slide's length and its scale grew;
/// the palette is still open after its tap.
#[test]
fn test_beside_the_wheel_a_finger_pans_zooms_and_taps_as_a_click() {
    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    let baseline = bytes(init);
    let (n2, n3) = (node(init, 2), node(init, 3));
    document_mut(init).selection.select_only(n2);
    open_picker(init);
    let lay = wheel(init);
    let beside = Vec2::splat(12.0);
    assert!(
        beside.distance(lay.center) > lay.disc(),
        "precondition: beside it"
    );
    let color = picking(init).0;

    let (at, scale) = camera(init);
    finger(init, 0, "started", beside);
    finger(init, 0, "moved", beside + Vec2::new(60.0, 30.0));
    finger(init, 0, "ended", beside + Vec2::new(60.0, 30.0));
    let (panned, _) = camera(init);
    assert!(
        ((at - panned) * scale - Vec2::new(60.0, 30.0)).length() < 0.5,
        "{at} to {panned}"
    );

    finger(init, 0, "started", beside);
    finger(init, 1, "started", lay.mark(5, 0));
    finger(init, 1, "moved", lay.mark(5, 0) + (lay.mark(5, 0) - beside) * 0.3);
    finger(init, 1, "ended", lay.mark(5, 0));
    finger(init, 0, "ended", beside);
    assert!(camera(init).1 > scale * 1.1, "two fingers zoom");
    assert_eq!(
        picking(init),
        (color, None, None, false),
        "the wheel is as it was"
    );

    finger(init, 0, "started", beside);
    finger(init, 0, "ended", beside);
    assert!(!init.color_picker_state.is_open(), "a tap beside it cancels");
    assert_eq!((bytes(init), entries(init)), (baseline, 0));
    assert_eq!(document(init).selection.items(), &[n2], "and selects nothing");

    let reply = ipc(
        init,
        json!({"id": 1, "cmd": "act.console", "line": "color picker on"}),
    );
    assert_eq!(reply["ok"], true, "{reply}");
    let picker = init.color_picker_state.as_open_mut().expect("open");
    picker.center_override = Some(Vec2::ZERO);
    picker.size_scale = Some(0.4);
    frame(init);
    let middle = rect(init, n3).center();
    let window = Vec2::new(
        init.renderer.surface_width() as f32,
        init.renderer.surface_height() as f32,
    );
    init.renderer.set_camera_center(middle);
    frame(init);
    finger(init, 0, "started", window * 0.5);
    finger(init, 0, "ended", window * 0.5);
    assert_eq!(
        document(init).selection.items(),
        &[n3],
        "a tap beside the palette selects"
    );
    assert!(init.color_picker_state.is_open(), "control: the palette stays");
}

/// **A lost touch leaves the wheel open with its last color and commits
/// nothing** (#439, rule 5), in a slide and on the heart, and so does a
/// lost focus, whose slide is over too: a later hover picks nothing.
///
/// Control: the slide had changed the color.
#[test]
fn test_a_lost_touch_leaves_the_wheel_open_and_commits_nothing() {
    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    let n2 = node(init, 2);
    document_mut(init).selection.select_only(n2);
    open_picker(init);
    let lay = wheel(init);
    let opened = picking(init).0;
    finger(init, 0, "started", lay.mark(3, 2));
    finger(init, 0, "moved", lay.mark(5, 8));
    let last = picking(init).0;
    assert_ne!(last, opened, "control");
    finger(init, 0, "canceled", lay.mark(1, 1));
    assert_eq!(picking(init), (last, None, None, false), "a slide");
    finger(init, 0, "started", lay.heart());
    finger(init, 0, "canceled", lay.heart());
    assert_eq!(picking(init), (last, None, None, false), "the heart");

    finger(init, 0, "started", lay.mark(4, 4));
    let last = picking(init).0;
    init.input_context().on_focus_lost();
    move_on_surface(init, lay.mark(6, 12));
    frame(init);
    let (color, gesture, ..) = picking(init);
    assert_eq!((color, gesture), (last, None), "a lost focus");
    assert_eq!(entries(init), 0);
}

/// **A finger on the empty ground of the disc moves the wheel** (#439,
/// rule 4), as the left button does: by the way the finger went, and the
/// map stays.
///
/// Control: the color did not change.
#[test]
fn test_a_finger_on_the_empty_ground_moves_the_wheel() {
    use crate::application::color_picker::PickerHit;
    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    let n2 = node(init, 2);
    document_mut(init).selection.select_only(n2);
    open_picker(init);
    let lay = wheel(init);
    // Under the rosette, in the trail's gap, or wherever the disc is bare.
    let ground = (0..360)
        .map(|degree| lay.center + Vec2::from_angle((degree as f32).to_radians()) * lay.disc() * 0.97)
        .find(|&at| lay.hit(at) == PickerHit::DragAnchor)
        .expect("the disc has empty ground");
    let (seen, color) = (camera(init), picking(init).0);
    let way = (Vec2::new(750.0, 320.0) - lay.center).clamp(Vec2::splat(-30.0), Vec2::splat(30.0))
        + Vec2::new(7.0, 5.0);
    finger(init, 0, "started", ground);
    finger(init, 0, "moved", ground + way);
    finger(init, 0, "ended", ground + way);
    assert!(
        (wheel(init).center - (lay.center + way)).length() < 0.1,
        "{:?}",
        wheel(init)
    );
    assert_eq!((camera(init), picking(init)), (seen, (color, None, None, false)));
}

/// Move the pointer to `at`, a point on the surface.
fn move_on_surface(init: &mut InitState, at: Vec2) {
    input(
        init,
        json!({"id": 1, "cmd": "input.mouse_move", "x": at.x, "y": at.y}),
    );
}

/// Click the left button at `at`, a point on the surface.
fn click_on_surface(init: &mut InitState, at: Vec2) {
    input(
        init,
        json!({"id": 1, "cmd": "input.mouse_button", "button": "left", "state": "click", "x": at.x, "y": at.y}),
    );
}

/// Open the contextual picker on the selection's text color, through the
/// console line that opens it.
fn open_picker(init: &mut InitState) {
    open_picker_on(init, "color text");
}

/// Open the picker with the console `line` that names its axis.
fn open_picker_on(init: &mut InitState, line: &str) {
    let reply = ipc(init, json!({"id": 1, "cmd": "act.console", "line": line}));
    assert_eq!(reply["ok"], true, "{reply}");
    frame(init);
    assert!(init.color_picker_state.is_open(), "{reply}");
    assert_eq!(document(init).open_interaction(), Some(Interaction::ColorPicker));
}

/// **The contextual picker is a transaction**: hovering over five colors
/// stages each on the selected node in its frame — the map shows it —
/// and a cancel leaves the document byte-for-byte as it was, with the
/// history unchanged.
///
/// Control: each hover did change the map while the picker was open.
#[test]
fn test_picker_hovers_then_cancel_leave_the_map_as_it_was() {
    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    let baseline = bytes(init);
    let before = document(init).doc().clone();
    let n2 = node(init, 2);
    document_mut(init).selection.select_only(n2);
    open_picker(init);
    let letters = wheel(init);
    let mut shown = Vec::new();
    for slot in [0, 3, 6, 9, 12] {
        move_on_surface(init, letters.letter(slot, 0.0));
        frame(init);
        let color = baumhard::document::resolve::resolve_text(document(init).doc().tree(), n2, &mut ()).color;
        shown.push(color);
    }
    shown.dedup();
    assert_eq!(shown.len(), 5, "control: each hover staged its color: {shown:?}");
    assert_eq!(entries(init), 0, "hovers are not history");
    tap(init, "Escape");
    frame(init);
    assert!(!init.color_picker_state.is_open());
    assert_eq!(document(init).open_interaction(), None);
    assert_same_document(document(init).doc(), &before, "after the cancel");
    assert_eq!(bytes(init), baseline);
    assert_eq!(entries(init), 0);
}

/// **The wheel's preview is the whole text's** (#440): over a node with
/// a letter colored by itself, each of three hovers shows its color on
/// that letter too, and a cancel gives the letter its own back.
///
/// Controls: the letter's color is not its node's before; and a stage
/// that cleared only what the document has set while it is computed —
/// with the stage before still applied — leaves the second hover's
/// letter in its own color.
#[test]
fn test_the_wheels_preview_reaches_a_letter_with_a_color_of_its_own() {
    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    let n2 = node(init, 2);
    let section = children_of_kind(document(init).doc(), n2, DocKind::Section)
        .next()
        .expect("a section");
    document_mut(init).selection.select_range(section, 0, 1);
    let reply = ipc(
        init,
        json!({"id": 1, "cmd": "act.console", "line": "color text=#123456"}),
    );
    assert_eq!(reply["ok"], true, "{reply}");
    frame(init);
    let drawn = |init: &InitState| {
        let doc = document(init).doc();
        let color = |id| baumhard::document::resolve::resolve_text(doc.tree(), id, &mut ()).color;
        let spans = children_of_kind(doc, section, DocKind::Span);
        (color(n2), spans.map(color).collect::<Vec<_>>())
    };
    let (own, letters) = drawn(init);
    assert!(letters[0] != own && letters.len() == 2, "control: {letters:?}");
    let (baseline, made) = (bytes(init), entries(init));
    document_mut(init).selection.select_only(n2);
    open_picker(init);
    let rosette = wheel(init);
    let mut shown = vec![own];
    for slot in [0, 4, 8] {
        move_on_surface(init, rosette.letter(slot, 0.0));
        frame(init);
        let (color, letters) = drawn(init);
        assert!(
            letters.iter().all(|letter| *letter == color),
            "slot {slot}: {letters:?}, not {color:?}"
        );
        shown.push(color);
    }
    shown.dedup();
    assert_eq!(shown.len(), 4, "control: each hover staged its color");
    tap(init, "Escape");
    frame(init);
    assert_eq!(drawn(init), (own, letters), "the letter has its own again");
    assert_eq!((bytes(init), entries(init)), (baseline, made));
}

/// Node 2 selected, its text in three colors of its own, letter by
/// letter: the node, and its section.
fn motley(init: &mut InitState) -> (NodeId, NodeId) {
    let n2 = node(init, 2);
    let section = children_of_kind(document(init).doc(), n2, DocKind::Section)
        .next()
        .expect("a section");
    for (at, color) in ["#123456", "#654321", "#00ff88"].iter().enumerate() {
        document_mut(init).selection.select_range(section, at, at + 1);
        let line = format!("color text={color}");
        let reply = ipc(init, json!({"id": 1, "cmd": "act.console", "line": line}));
        assert_eq!(reply["ok"], true, "{reply}");
    }
    document_mut(init).selection.select_only(n2);
    frame(init);
    (n2, section)
}

/// Every element of `section`'s text with what it holds, as it is drawn
/// from: the node's section itself, then its spans.
fn text_of(init: &InitState, section: NodeId) -> Vec<(NodeId, DocElement)> {
    let doc = document(init).doc();
    std::iter::once(section)
        .chain(children_of_kind(doc, section, DocKind::Span))
        .map(|id| (id, doc.get(id).expect("it is in the map").clone()))
        .collect()
}

/// **Opening the wheel on a text of several colors changes nothing**, and
/// neither does a hover that has left it: frames pass with every span in
/// its own color, a hover colors the whole text, and once the pointer is
/// off the wheel with nothing picked each span has its own back, with
/// nothing owed. The heart then commits nothing and closes.
///
/// Controls: the text has three colors, and the hover changes it. Seen
/// red with the color the wheel opened on staged as any other: at the
/// opening, and once the pointer has left.
#[test]
fn test_a_wheel_with_nothing_picked_leaves_a_text_of_several_colors() {
    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    let (_, section) = motley(init);
    let (own, baseline, made) = (text_of(init, section), bytes(init), entries(init));
    let color = |init: &InitState, id| resolve_text(document(init).doc().tree(), id, &mut ()).color;
    let mut colors: Vec<_> = own[1..].iter().map(|&(id, _)| color(init, id)).collect();
    colors.dedup();
    assert!(colors.len() >= 3, "control: {colors:?}");

    open_picker(init);
    for _ in 0..3 {
        frame(init);
        assert_eq!(text_of(init, section), own, "opened, and nothing picked");
        assert!(!init.needs_continuation(), "nothing is owed");
    }
    let lay = wheel(init);
    let off = lay.center + Vec2::splat(lay.disc() * 2.0);
    for slot in [4, 9] {
        move_on_surface(init, lay.letter(slot, 0.0));
        frame(init);
        assert_ne!(text_of(init, section), own, "control: a hover colors it");
        move_on_surface(init, off);
        frame(init);
        let picker = init.color_picker_state.as_open().expect("open");
        assert_eq!(picker.hover_preview, None, "precondition: off the wheel");
        assert_eq!(text_of(init, section), own, "the hover left the wheel");
        assert!(!init.needs_continuation(), "nothing is owed");
    }
    click_on_surface(init, lay.heart());
    frame(init);
    assert!(!init.color_picker_state.is_open(), "the heart closed it");
    assert_eq!(text_of(init, section), own);
    assert_eq!((bytes(init), entries(init)), (baseline, made));
}

/// **Only the first color takes the letters' own**: every one after it
/// changes the node the color is on and nothing else, however many
/// letters gave theirs up; the pick is one entry, whose undo gives each
/// letter its own back.
///
/// Controls: the first hover does change the spans. Seen red with the
/// first color staged as a later one is.
#[test]
fn test_a_later_color_of_the_wheel_changes_only_the_element_it_is_on() {
    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    let (n2, section) = motley(init);
    let (own, baseline, made) = (text_of(init, section), bytes(init), entries(init));
    open_picker(init);
    let lay = wheel(init);
    let hover = |init: &mut InitState, slot| {
        move_on_surface(init, lay.letter(slot, 0.0));
        let seen = document(init).doc().pending_changes().len();
        let drained =
            super::color_picker_flow::session::drain(&mut init.color_picker_state, &mut init.document, false);
        assert!(drained.is_some(), "slot {slot} is staged");
        let changes = &document(init).doc().pending_changes()[seen..];
        let touched = changes.iter().flat_map(|change| change.touched.iter());
        let touched: std::collections::BTreeSet<_> = touched.map(|&(id, _)| id).collect();
        frame(init);
        touched
    };
    let first = hover(init, 2);
    assert!(
        own[1..4].iter().all(|(id, _)| first.contains(id)),
        "control: {first:?}"
    );
    for slot in [5, 8, 11] {
        assert_eq!(hover(init, slot), [n2].into(), "slot {slot}");
    }
    click_on_surface(init, lay.letter(7, 0.0));
    frame(init);
    click_on_surface(init, lay.heart());
    frame(init);
    assert_eq!(entries(init), made + 1, "one entry");
    assert_ne!(bytes(init), baseline, "control: it was picked");
    assert_eq!(act(init, json!("Undo")), "handled");
    frame(init);
    assert_eq!(text_of(init, section), own, "each letter has its own again");
    assert_eq!(bytes(init), baseline);
}

/// **A color line that is refused changes nothing**: the picker open until
/// then stays, with its wheel where it was — the palette and a contextual
/// picker alike when nothing selected takes the color, the contextual one
/// with its color still staged, and the palette when an editor holds the
/// writer (D28), which stays open too. Each is held at once and two frames
/// later; and a line that is granted replaces the palette, whose picker
/// `color picker off` then closes with its wheel.
///
/// Controls: `open_contextual` closing the open picker before it asks turns
/// every refusal red, no picker open and its wheel still drawn; before it
/// asks the writer alone, the editor's.
#[test]
fn test_a_refused_picker_leaves_the_open_one_as_it_was() {
    use crate::application::scene_host::OverlayRole;
    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    let n2 = node(init, 2);
    let line =
        |init: &mut InitState, line: &str| ipc(init, json!({"id": 1, "cmd": "act.console", "line": line}));
    let shown = |init: &InitState| {
        let wheel = init.app_scene.overlay_id(OverlayRole::ColorPicker);
        (init.color_picker_state.is_open(), wheel.is_some())
    };
    let color = |init: &InitState| {
        baumhard::document::resolve::resolve_text(document(init).doc().tree(), n2, &mut ()).color
    };
    let refused = |init: &mut InitState, why: &str, open: Option<Interaction>, case: &str| {
        let (laid, staged) = (wheel(init), color(init));
        let standalone = init.color_picker_state.is_standalone();
        let reply = line(init, "color text");
        assert_eq!(reply["ok"], false, "{case}: {reply}");
        assert_eq!(
            reply["error"]["message"],
            json!(format!("color: {why}")),
            "{case}"
        );
        for when in ["at once", "a frame later", "two frames later"] {
            assert_eq!(shown(init), (true, true), "{case}, {when}: open, its wheel drawn");
            assert!(wheel(init) == laid, "{case}, {when}: laid out as it was");
            assert_eq!(
                init.color_picker_state.is_standalone(),
                standalone,
                "{case}, {when}"
            );
            assert_eq!(document(init).open_interaction(), open, "{case}, {when}");
            assert_eq!(color(init), staged, "{case}, {when}");
            frame(init);
        }
    };
    let (nothing, busy) = (
        super::color_picker_flow::session::PickerRefusal::NOTHING,
        super::color_picker_flow::session::PickerRefusal::BUSY,
    );

    // The palette, with nothing selected.
    document_mut(init).selection.clear();
    line(init, "color picker on");
    frame(init);
    assert_eq!(shown(init), (true, true), "precondition: the palette is open");
    refused(init, nothing, None, "the palette, nothing selected");

    // The palette, with an editor open on the node's text.
    document_mut(init).selection.select_only(n2);
    let edit = json!({"id": 1, "cmd": "act.action", "action": "EditSelection"});
    let reply = ipc(init, edit);
    assert_eq!(reply["ok"], true, "{reply}");
    frame(init);
    assert!(init.text_edit.is_open(), "precondition: the editor opens");
    refused(
        init,
        busy,
        Some(Interaction::TextEdit),
        "the palette, an editor open",
    );
    assert!(init.text_edit.is_open(), "the editor stays open");
    tap(init, "Escape");
    frame(init);
    assert!(
        !init.text_edit.is_open(),
        "precondition: Escape closes the editor"
    );

    // A contextual picker that replaced the palette, a color staged, once
    // nothing is selected.
    document_mut(init).selection.select_only(n2);
    let before = color(init);
    open_picker(init);
    assert!(
        !init.color_picker_state.is_standalone(),
        "it replaced the palette"
    );
    let slot = wheel(init).letter(6, 0.0);
    move_on_surface(init, slot);
    frame(init);
    assert_ne!(color(init), before, "precondition: the hover staged a color");
    document_mut(init).selection.clear();
    let open = Some(Interaction::ColorPicker);
    refused(init, nothing, open, "a contextual picker, nothing selected");

    line(init, "color picker off");
    frame(init);
    assert_eq!(shown(init), (false, false), "closed, its wheel gone");
    assert_eq!(color(init), before, "and its color with it");
}

/// **Picking a color and committing it is one entry**: hover, click a
/// letter, click the heart — the committed map is one apply of the
/// picked color on the selection; an undo gives the saved map back.
///
/// Control: a picker committed with nothing picked — hovered only —
/// makes no entry, as on `main`.
#[test]
fn test_picker_hover_then_click_commits_one_entry() {
    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    let baseline = bytes(init);
    let n2 = node(init, 2);
    document_mut(init).selection.select_only(n2);

    open_picker(init);
    let lay = wheel(init);
    move_on_surface(init, lay.letter(4, 0.0));
    frame(init);
    click_on_surface(init, lay.heart());
    frame(init);
    assert!(!init.color_picker_state.is_open(), "control: the heart closed it");
    assert_eq!(entries(init), 0, "control: nothing picked, nothing committed");
    assert_eq!(bytes(init), baseline);

    let before = document(init).doc().clone();
    open_picker(init);
    let lay = wheel(init);
    for slot in [2, 5] {
        move_on_surface(init, lay.letter(slot, 0.0));
        frame(init);
    }
    click_on_surface(init, lay.letter(7, 0.0));
    frame(init);
    let picked = {
        let picker = init.color_picker_state.as_open().expect("still open");
        (picker.hue_deg, picker.sat, picker.val)
    };
    let target = crate::application::color_picker::PickerTarget {
        axis: crate::application::keybinds::ColorAxis::Text,
        selection: document(init).selection.clone(),
    };
    let steps = super::color_picker_flow::session::steps_for_test(document(init), &target, picked)
        .expect("the color applies to the node");
    let mut expected = before.clone();
    expected
        .apply(EditRequest::new(steps, "expected"), ChangeSource::Input)
        .expect("applies");
    click_on_surface(init, lay.heart());
    frame(init);
    assert!(!init.color_picker_state.is_open());
    assert_committed_once(init, &expected, &baseline, "picker commit");
}

/// **While the picker is open, a drag is refused** (D28: the picker is an
/// interactive transaction) and the picker stays open; the cancel then
/// lets the same drag through.
#[test]
fn test_a_drag_while_the_picker_is_open_is_refused() {
    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    let n2 = node(init, 2);
    let n3 = node(init, 3);
    document_mut(init).selection.select_only(n2);
    open_picker(init);
    // The contextual picker takes every press inside its backdrop; this
    // drag goes through the document's own refusal, which is the rule.
    assert!(!document_mut(init).begin(
        ChangeSource::Input,
        TransactionKind::Interactive,
        Interaction::Drag
    ));
    assert_eq!(document(init).status(), Some(TRANSACTION_OPEN_STATUS));
    assert!(init.color_picker_state.is_open());
    tap(init, "Escape");
    frame(init);
    let p3 = position(init, n3);
    let from = rect(init, n3).center();
    let at = drag(init, from, &gentle(), &[]);
    button(init, "left", "release", at, &[]);
    frame(init);
    assert!(
        position(init, n3) != p3,
        "control: with the picker closed the drag moves the node"
    );
}

/// **A presentation keeps playing on top of a drag** (§10.2): a `hold`
/// presentation lowering node 2's opacity stays on it through every frame
/// of a drag of that node; the drag's entry holds the move alone, the
/// presentation never reaches the file, and it plays on after the commit
/// and after the undo.
///
/// Control: the presentation does show (the opacity read is its, not the
/// map's).
#[test]
fn test_a_presentation_stays_on_top_during_a_drag() {
    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    let baseline = bytes(init);
    let n2 = node(init, 2);
    let p2 = position(init, n2);
    let dim = baumhard::document::presentation::parse_presentations(
        r#"{"presentations":[{"id":"dim","name":"Dim","play":"hold","target":"node",
        "mutations":[{"node":{"set_opacity":0.25}}]}]}"#,
    )
    .expect("reads")
    .remove(0);
    let now = init.clock.now_ms();
    document_mut(init)
        .start_presentation(&dim, &[n2], now)
        .expect("starts");
    frame(init);
    let opacity = |init: &InitState| match document(init).doc().get(n2) {
        Some(DocElement::Node(data)) => data.opacity,
        _ => panic!("node 2"),
    };
    assert_eq!(opacity(init), 0.25, "control: the presentation shows");
    let from = rect(init, n2).center();
    button(init, "left", "press", from, &[]);
    for step in gentle() {
        move_to(init, from + step, &[]);
        frame(init);
        assert_eq!(opacity(init), 0.25, "the presentation plays on top of the stage");
        assert_eq!(document(init).doc().presentations().count(), 1);
    }
    let moved = position(init, n2);
    assert!(moved != p2, "the stage moved the node under it");
    button(init, "left", "release", from + Vec2::new(30.0, 18.0), &[]);
    frame(init);
    assert_eq!(entries(init), 1);
    assert_eq!(opacity(init), 0.25, "and on top of the commit");
    assert!(
        !bytes(init).contains("\"opacity\""),
        "a presentation never reaches the file"
    );
    assert_eq!(act(init, json!("Undo")), "handled");
    frame(init);
    assert_eq!(bytes(init), baseline, "the entry held the move alone");
    assert_eq!(
        opacity(init),
        0.25,
        "and the presentation plays on after the undo"
    );
}

/// **The handle chrome is rebuilt only when what it is built from
/// changes**: selecting a path shows its handles (the renderer applies a
/// chrome journal); a pan then writes no chrome at all; moving the path's
/// end node moves its handles in place.
///
/// Control: the selection's chrome apply visited the path set's runs.
#[test]
fn test_a_pan_writes_no_chrome_and_a_selection_does() {
    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    let n2 = node(init, 2);
    let connector = child(init, n2, DocKind::Connector, 0);
    frame(init);
    let applies = |init: &InitState| init.renderer.layer_renderer().log().chrome_applies;
    let before = applies(init);
    document_mut(init).selection.select_only(connector);
    frame(init);
    assert_eq!(applies(init), before + 1, "the selection wrote the handles");
    let group = init
        .view
        .as_ref()
        .expect("a view")
        .handles()
        .group(HandleSet::Path);
    let visited = init.renderer.layer_renderer().log().chrome_visited.clone();
    let chrome = init.view.as_ref().expect("a view").chrome();
    let in_path_set: Vec<NodeId> = group.children(chrome.arena()).collect();
    assert!(
        visited.iter().any(|id| in_path_set.contains(id)),
        "control: it wrote the path set's runs"
    );
    // The end of the connector that is at node 1, its parent.
    let n1 = node(init, 1);
    let (from, _) = init
        .view
        .as_ref()
        .expect("a view")
        .projector()
        .path_ends(connector)
        .expect("drawn");
    let at_one = if from == n1 {
        PathHandle::Start
    } else {
        PathHandle::End
    };
    let at = handle_at(
        init,
        Handle::Path {
            path: connector,
            handle: at_one,
        },
    );

    let panned = applies(init);
    let rebuilt = |init: &InitState| init.view.as_ref().expect("a view").handles().rebuilt();
    let rebuilt_before = rebuilt(init);
    assert_eq!(act(init, json!("PanCameraEast")), "handled");
    frame(init);
    assert_eq!(act(init, json!("ZoomIn")), "handled");
    frame(init);
    assert_eq!(applies(init), panned, "a pan and a zoom write no chrome");
    assert_eq!(rebuilt(init), rebuilt_before, "nor rebuild any handle set");

    // Moving the node the path ends at moves the path's handles.
    let r1 = rect(init, n1);
    let steps = baumhard::document::mutation::compose::set(
        document(init).doc(),
        DocKind::Node,
        vec![baumhard::document::mutation::ops::DocMutation::Node(
            baumhard::document::mutation::ops::NodeOp::SetPosition(r1.origin + Vec2::new(0.0, 60.0)),
        )],
        &[n1],
    )
    .expect("composes");
    document_mut(init)
        .apply(EditRequest::new(steps, "test: move 1"), ChangeSource::Action)
        .expect("applies");
    frame(init);
    assert_eq!(
        applies(init),
        panned + 1,
        "the touched path's handles were written"
    );
    let moved = handle_at(
        init,
        Handle::Path {
            path: connector,
            handle: at_one,
        },
    );
    assert!(moved != at, "and its end handle moved with it");
}

/// **A stage owed keeps the loop running until a frame stages it**: a
/// drag the pointer moved, and a contextual picker whose hover changed,
/// each owe their transaction a stage the frame has not run — what a
/// throttled frame also leaves — so the loop is not let park
/// (`InitState::needs_continuation`); once a frame has staged it, nothing
/// is owed. #395's review: the picker's held-back stage parked the loop
/// with the wheel showing a color its target did not.
///
/// Controls: before the move and the hover nothing is owed (the loop is
/// idle on this map), and seen red: the picker's owed stage left out of
/// `needs_continuation`.
#[test]
fn test_a_stage_owed_keeps_the_loop_running() {
    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    assert!(!init.needs_continuation(), "control: an idle map owes nothing");
    let n3 = node(init, 3);
    let from = rect(init, n3).center();
    button(init, "left", "press", from, &[]);
    move_to(init, from + Vec2::new(8.0, 0.0), &[]);
    frame(init);
    assert!(!init.needs_continuation(), "the drag is staged");
    move_to(init, from + Vec2::new(20.0, 0.0), &[]);
    assert!(init.needs_continuation(), "a move owes the drag a stage");
    frame(init);
    assert!(!init.needs_continuation(), "the frame staged it");
    button(init, "left", "release", from + Vec2::new(20.0, 0.0), &[]);
    frame(init);

    let n2 = node(init, 2);
    document_mut(init).selection.select_only(n2);
    open_picker(init);
    frame(init);
    assert!(!init.needs_continuation(), "the picker staged what it shows");
    move_on_surface(init, wheel(init).letter(9, 0.0));
    assert!(init.needs_continuation(), "a hover owes the picker a stage");
    frame(init);
    assert!(!init.needs_continuation(), "the frame staged it");
    tap(init, "Escape");
    frame(init);
}

/// **The wheel opens beside what it colors, and picks where it is drawn**
/// (ruling B67.3, #434): with node 2 a little right of the middle, the
/// wheel opens to the left of it and all of the node shows, past the disc
/// and the hush's fade; a press there picks the color drawn under the
/// pointer, on the letters, the rosette and the trail. A selected node out
/// of view changes nothing. Where there is no such place, the wheel is in
/// the corner furthest from the node; and a window that changes size has it
/// wholly on it, beside the node where that is drawn now.
///
/// Controls: with no node it opens in the middle, and node 2 is under it
/// there. Seen red: the target's box left out, the elements out of view
/// counted, and the resize keeping the box of the old size.
#[test]
fn test_the_wheel_opens_beside_the_node_it_colors_and_picks_where_it_is() {
    use crate::application::renderer::hush;

    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    let (n2, far) = (node(init, 2), node(init, 3));
    init.resize_surface(1600, 900);
    let show_at = |init: &mut InitState, at: Vec2| {
        let window = Vec2::new(
            init.renderer.surface_width() as f32,
            init.renderer.surface_height() as f32,
        );
        let off = (at - window * 0.5) / init.renderer.camera().pixels_per_unit();
        let middle = rect(init, n2).center();
        init.renderer.set_camera_center(middle - off);
        frame(init);
    };
    let drawn = |init: &InitState, node: NodeId| {
        let view = init.view.as_ref().expect("a view");
        view.box_in_view(
            document(init).doc(),
            std::iter::once(node),
            init.renderer.camera(),
        )
    };
    let away = |init: &InitState, at: Vec2| {
        let target = drawn(init, n2).expect("node 2 is in view");
        at.clamp(target.origin, target.max()).distance(at)
    };
    let reach = |init: &InitState| wheel(init).disc() * (1.0 + hush::EDGE) - 0.02;

    show_at(init, Vec2::new(1150.0, 450.0));
    document_mut(init).selection.select_only(n2);
    open_picker(init);
    let alone = wheel(init);
    assert!(
        away(init, Vec2::new(800.0, 450.0)) < alone.disc(),
        "control: node 2 is under a wheel in the middle"
    );
    assert!(
        alone.center.x < 800.0 && alone.center.x >= alone.disc(),
        "{alone:?}"
    );
    assert!(away(init, alone.center) >= reach(init), "all of node 2 shows");

    let picked = |init: &InitState| {
        let picker = init.color_picker_state.as_open().expect("open");
        (picker.hue_deg, picker.sat, picker.val)
    };
    let near = |a: f32, b: f32, by: f32| (a - b).abs() < by;
    let picks_where_it_is = |init: &mut InitState, wheel: crate::application::color_picker::Wheel| {
        for slot in [3, 11, 20] {
            click_on_surface(init, wheel.letter(slot, 0.0));
            let (hue, _, _) = picked(init);
            assert!(near(hue, slot as f32 * 15.0, 0.1), "letter {slot}: {hue}");
        }
        for (hue, sat) in [(100.0, 0.5), (217.0, 0.8), (331.0, 1.0)] {
            click_on_surface(init, wheel.rosette_point(hue, sat));
            let got = picked(init);
            assert!(
                near(got.0, hue, 0.1) && near(got.1, sat, 0.01),
                "{hue}, {sat}: {got:?}"
            );
        }
        click_on_surface(init, wheel.dot(12));
        assert!(near(picked(init).2, 0.5, 0.01), "the trail: {:?}", picked(init));
    };
    picks_where_it_is(init, alone);
    tap(init, "Escape");
    frame(init);

    let far_from = rect(init, n2).center() - rect(init, far).center();
    show_at(init, Vec2::new(1150.0, 450.0));
    let away_from_it = position(init, far) - far_from.signum() * 4000.0;
    let steps = baumhard::document::mutation::compose::set(
        document(init).doc(),
        DocKind::Node,
        vec![baumhard::document::mutation::ops::DocMutation::Node(
            baumhard::document::mutation::ops::NodeOp::SetPosition(away_from_it),
        )],
        &[far],
    )
    .expect("composes");
    document_mut(init)
        .apply(EditRequest::new(steps, "test: move 3"), ChangeSource::Action)
        .expect("applies");
    frame(init);
    assert_eq!(drawn(init, far), None, "precondition: node 3 is out of view");
    document_mut(init).selection.set([n2, far]);
    open_picker(init);
    assert_eq!(wheel(init), alone, "a node out of view does not count");
    tap(init, "Escape");
    frame(init);

    show_at(init, Vec2::new(790.0, 440.0));
    document_mut(init).selection.select_only(n2);
    open_picker(init);
    let open = wheel(init);
    assert!(
        (0.7..1.0).contains(&open.size_scale),
        "smaller, to show node 2: {open:?}"
    );
    assert!(away(init, open.center) >= reach(init), "all of node 2 shows");
    picks_where_it_is(init, open);
    init.resize_surface(1500, 640);
    let laid = wheel(init);
    assert!(
        laid.center.cmpge(Vec2::splat(laid.disc() - 0.01)).all()
            && laid
                .center
                .cmple(Vec2::new(1500.0, 640.0) - laid.disc() + 0.01)
                .all(),
        "{laid:?}"
    );
    assert!(
        away(init, laid.center) >= reach(init),
        "node 2 shows at the new size"
    );
    tap(init, "Escape");
    frame(init);

    ipc(
        init,
        json!({"id": 1, "cmd": "act.console", "line": "color picker on"}),
    );
    frame(init);
    assert_eq!(
        wheel(init).center,
        Vec2::new(750.0, 320.0),
        "the palette is in the middle"
    );
}

/// **An open picker's target draws the color it stages** (#248's ruling on
/// the picker's preview, B72.1 on #445): with node 2, which has a frame,
/// still selected, the selection tint stands down on the whole of it while
/// the picker is open, whether on its text or on its border, so a hovered
/// color is what that part is drawn in — no run of node 2 carries the
/// tint, and the document holds the hovered color — and the tint is back
/// once the picker closes.
///
/// Controls: before the picker opens, node 2's text and its ring both wear
/// the tint; seen red with the tint left on the sections while the border
/// is colored.
#[test]
fn test_an_open_pickers_target_draws_the_staged_color() {
    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    let n2 = node(init, 2);
    document_mut(init).selection.select_only(n2);
    let reply = ipc(init, json!({"id": 1, "cmd": "act.console", "line": "frame on"}));
    assert_eq!(reply["ok"], true, "{reply}");
    frame(init);
    let child = |init: &InitState, of: NodeId, kind: DocKind| {
        children_of_kind(document(init).doc(), of, kind)
            .next()
            .expect("a child")
    };
    let section = child(init, n2, DocKind::Section);
    let border = child(init, n2, DocKind::Frame);
    let ring = child(init, border, DocKind::Ring);
    let tinted_runs = |init: &InitState, of: NodeId| {
        let view = init.view.as_ref().expect("a view");
        let own = view.runs_of_for_test(document(init).doc(), of);
        let stamped = view.tinted_runs();
        own.iter().filter(|run| stamped.contains(run)).count()
    };
    let both = |init: &InitState| [tinted_runs(init, section) > 0, tinted_runs(init, ring) > 0];
    for (line, colored) in [("color text", n2), ("color border", ring)] {
        assert_eq!(both(init), [true; 2], "control: the selected node wears the tint");

        open_picker_on(init, line);
        let slot = wheel(init).letter(9, 0.0);
        move_on_surface(init, slot);
        frame(init);
        assert_eq!(
            tinted_runs(init, n2),
            0,
            "{line}: the tint stood down on the node"
        );
        let shown = init.color_picker_state.as_open().expect("open").shown_hsv();
        let [r, g, b] = baumhard::util::color_conversion::hsv_to_rgb(shown.0, shown.1, shown.2);
        let byte = |c: f32| (c.clamp(0.0, 1.0) * 255.0).round() as u8;
        let drawn = resolve_text(document(init).doc().tree(), colored, &mut ()).color;
        assert_eq!(
            drawn.0[..3],
            [byte(r), byte(g), byte(b)],
            "{line}: drawn in the hovered color"
        );

        tap(init, "Escape");
        frame(init);
        assert_eq!(
            both(init),
            [true; 2],
            "{line}: the tint is back once the picker closes"
        );
    }
}

/// Draw the window's frame, with the modal and the hush it brings or
/// without either.
fn drawn_frame(init: &mut InitState, modal: ModalLayer) -> Vec<u8> {
    let camera = *init.renderer.camera();
    let deadline = Instant::now() + baumhard::font::fonts::FONT_SYSTEM_LOCK_TIMEOUT;
    loop {
        match init.renderer.capture_frame(&camera, modal, &mut || {}) {
            Ok(pixels) => return pixels.rgba,
            Err(CaptureFailure::Skipped(FrameSkip::FontSystemContended)) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(other) => panic!("the frame was not drawn: {other:?}"),
        }
    }
}

/// **The hush is a way of drawing and nothing else**: with the palette
/// open, the frame drawn for the window shows the map under the wheel gone
/// and the rest of it dimmer, while the frame drawn without the modal is
/// the map as it stood, pixel for pixel, and the file is the same. Closing
/// the palette gives the window its frame back.
///
/// Control: `encode` given no hush leaves the map outside the wheel as
/// bright as it was.
#[test]
fn test_the_hush_changes_the_window_and_not_the_map() {
    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    let baseline = bytes(init);
    frame(init);
    let map = drawn_frame(init, ModalLayer::Drawn);
    let line =
        |init: &mut InitState, line: &str| ipc(init, json!({"id": 1, "cmd": "act.console", "line": line}));
    line(init, "color picker on");
    // Aside and small, so that some of the map lies outside its edge.
    let picker = init.color_picker_state.as_open_mut().expect("open");
    picker.center_override = Some(Vec2::ZERO);
    picker.size_scale = Some(0.4);
    frame(init);
    let wheel = wheel(init);
    assert_eq!(wheel.center, Vec2::ZERO, "precondition: laid out aside");

    assert!(
        drawn_frame(init, ModalLayer::Omitted) == map,
        "without the modal the map is as it was"
    );
    let hushed = drawn_frame(init, ModalLayer::Drawn);
    let ground = init.renderer.background();
    let width = init.renderer.surface_width();
    let mut ink = (0u64, 0u64);
    for (index, (before, now)) in map
        .as_chunks::<4>()
        .0
        .iter()
        .zip(hushed.as_chunks::<4>().0.iter())
        .enumerate()
    {
        let at = Vec2::new((index as u32 % width) as f32, (index as u32 / width) as f32);
        if at.distance(wheel.center) < wheel.disc() * 1.4 {
            continue;
        }
        let over = |pixel: &[u8]| -> u64 { (0..3).map(|c| u64::from(pixel[c].abs_diff(ground[c]))).sum() };
        ink = (ink.0 + over(before), ink.1 + over(now));
    }
    assert!(ink.0 > 0, "precondition: the map draws outside the wheel");
    let left = ink.1 as f64 / ink.0 as f64;
    assert!(
        (0.1..0.7).contains(&left),
        "{left} of the map's ink is left outside the wheel"
    );
    assert_eq!(bytes(init), baseline, "the file has none of it");

    line(init, "color picker off");
    frame(init);
    assert!(
        drawn_frame(init, ModalLayer::Drawn) == map,
        "the window is given back"
    );
}

/// **The hush lasts as long as the wheel**, and what is being colored is
/// lit through it: it begins when the wheel opens, with the target's runs
/// lit and another node's not, and ends however the wheel closes — by
/// Escape, by the heart, by a press outside, by the console line, and by
/// the undo that cancels its transaction.
///
/// Controls: `light` naming no target turns the lit runs red, and a hush
/// left standing when the picker closes, every way of closing it.
#[test]
fn test_the_map_is_hushed_as_long_as_a_wheel_is_open() {
    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    let (n2, n3) = (node(init, 2), node(init, 3));
    let lit = |init: &InitState, node: NodeId| {
        let runs = init
            .view
            .as_ref()
            .expect("a view")
            .runs_of_for_test(document(init).doc(), node);
        assert!(!runs.is_empty(), "precondition: the node draws runs");
        let hush = init.renderer.hush().expect("hushed");
        runs.iter()
            .filter(|&&(layer, glyph)| hush.is_lit(layer, glyph))
            .count()
            == runs.len()
    };
    type Close = fn(&mut InitState);
    let closes: [(&str, Close); 5] = [
        ("Escape", |init| tap(init, "Escape")),
        ("the heart", |init| {
            let heart = wheel(init).heart();
            click_on_surface(init, heart);
        }),
        ("a press outside", |init| click_on_surface(init, Vec2::ONE)),
        ("the console line", |init| {
            ipc(
                init,
                json!({"id": 1, "cmd": "act.console", "line": "color picker off"}),
            );
        }),
        ("an undo", |init| {
            act(init, json!("Undo"));
        }),
    ];
    for (how, close) in closes {
        assert_eq!(init.renderer.hushed(), None, "{how}: no hush without a wheel");
        document_mut(init).selection.select_only(n2);
        open_picker(init);
        assert!(lit(init, n2), "{how}: the target is lit");
        assert!(!lit(init, n3), "{how}: the rest is not");
        // A staged color rewrites the target's runs, and they stay lit.
        let slot = wheel(init).letter(8, 0.0);
        move_on_surface(init, slot);
        frame(init);
        assert!(lit(init, n2), "{how}: lit in the color being chosen");
        close(init);
        frame(init);
        assert!(
            !init.color_picker_state.is_open(),
            "precondition: {how} closes it"
        );
        assert_eq!(
            init.renderer.hushed(),
            None,
            "{how}: the hush ends with the wheel"
        );
    }
}

/// **One press and a slide pick hue and saturation, a second one the
/// brightness, and the heart commits them as one entry**, with nothing
/// shaped on the way: every frame of the slides stages another color, and
/// the wheel's glyphs are the ones it opened with. Opened again, the wheel
/// shows the color it left, and committed untouched it leaves the document
/// as it was, to the byte.
///
/// Controls: the overlay registered anew by a change turns the shapings
/// red; a slide that ends at its press, the staged colors.
#[test]
fn test_a_slide_over_the_rosette_then_the_trail_commits_one_entry() {
    let Some(mut app) = app() else { return };
    let init = &mut app.init;
    let n2 = node(init, 2);
    document_mut(init).selection.select_only(n2);
    let baseline = bytes(init);
    let before = document(init).doc().clone();
    let color =
        |init: &InitState| resolve_text(document(init).doc().tree(), n2, &mut ()).color.0[..3].to_vec();
    let glyphs = |init: &InitState| {
        let runs: Vec<_> = init
            .renderer
            .overlay_runs()
            .iter()
            .map(|(run, _)| match run.shaped() {
                RunShape::Path { run, .. } => run.clone(),
                RunShape::Box(_) => panic!("the wheel's runs are placed glyphs"),
            })
            .collect();
        assert_eq!(runs.len(), 2, "the wheel's marks and its hex value");
        runs
    };
    let press = |init: &mut InitState, state: &str, at: Vec2| {
        input(
            init,
            json!({"id": 1, "cmd": "input.mouse_button", "button": "left", "state": state, "x": at.x, "y": at.y}),
        );
        frame(init);
    };

    open_picker(init);
    let (wheel_on, opened) = (wheel(init), glyphs(init));
    let mut staged = vec![color(init)];
    press(init, "press", wheel_on.rosette_point(20.0, 0.3));
    staged.push(color(init));
    for step in 1..=8 {
        let step = step as f32;
        move_on_surface(init, wheel_on.rosette_point(20.0 + 9.0 * step, 0.3 + 0.07 * step));
        frame(init);
        staged.push(color(init));
    }
    press(init, "release", wheel_on.rosette_point(92.0, 0.86));
    press(init, "press", wheel_on.dot(20));
    for dot in [16, 12, 9] {
        move_on_surface(init, wheel_on.dot(dot));
        frame(init);
        staged.push(color(init));
    }
    press(init, "release", wheel_on.dot(9));
    let steps = staged.len();
    staged.dedup();
    assert_eq!(staged.len(), steps, "every step stages its own color: {staged:?}");
    for (now, opened) in glyphs(init).iter().zip(&opened) {
        assert!(
            Arc::ptr_eq(now, opened),
            "nothing is shaped while the wheel is open"
        );
    }

    let (target, picked) = {
        let picker = init.color_picker_state.as_open().expect("still open");
        assert!((picker.hue_deg - 92.0).abs() < 1.0, "the hue: {}", picker.hue_deg);
        assert!((picker.sat - 0.86).abs() < 0.01, "the saturation: {}", picker.sat);
        assert!(picker.val < 0.8, "the brightness: {}", picker.val);
        (
            picker.target().expect("a contextual picker").clone(),
            (picker.hue_deg, picker.sat, picker.val),
        )
    };
    let steps = super::color_picker_flow::session::steps_for_test(document(init), &target, picked)
        .expect("the color applies to the node");
    let mut expected = before;
    expected
        .apply(EditRequest::new(steps, "expected"), ChangeSource::Input)
        .expect("applies");
    click_on_surface(init, wheel_on.heart());
    frame(init);
    let (committed, chosen, made) = (bytes(init), color(init), entries(init));
    assert_eq!(made, 1, "one entry");

    open_picker(init);
    let shown = init.color_picker_state.as_open().expect("open").shown_hsv();
    let [r, g, b] = baumhard::util::color_conversion::hsv_to_rgb(shown.0, shown.1, shown.2);
    let shown: Vec<u8> = [r, g, b].iter().map(|c| (c * 255.0).round() as u8).collect();
    assert_eq!(shown, chosen, "the wheel opens on the color it left");
    click_on_surface(init, wheel_on.heart());
    frame(init);
    assert!(!init.color_picker_state.is_open(), "precondition: committed");
    assert_eq!(bytes(init), committed, "committed untouched, to the byte");
    assert_eq!(entries(init), made, "and no entry");
    assert_committed_once(init, &expected, &baseline, "the slides' commit");
}
