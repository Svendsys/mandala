// SPDX-License-Identifier: MPL-2.0

//! What an Action does, for the Actions no family's own table holds
//! (V1-E3, #255; TEST_CONVENTIONS §T8): the camera, the whole-map
//! selections, the FPS readout, the console's own line, the files, the
//! ways into the editors and the color picker, and quitting. Each goes
//! through IPC `act.action` — `dispatch_action`, the funnel a key, a
//! macro step and a click reach — and is held to its effect on the app.

use baumhard::document::element::DocKind;
use baumhard::document::ids::NodeIdent;
use baumhard::util::test_temp::TempDir;
use glam::Vec2;
use serde_json::{json, Value};

use super::gpu_harness::headless_app;
use super::ipc_target::IpcCommandTarget;
use super::run_native_init::InitState;
use super::step::Beat;
use super::InteractionMode;
use crate::application::common::FpsDisplayMode;
use crate::application::console::ConsoleState;
use crate::application::document::selection::every_node;
use crate::application::document::MindMapDocument;
use crate::application::ipc::run_attached;
use crate::application::view::inspect::children_of_kind;

/// The text fixture: node 1 with two sections and a child, node 2, and
/// node 3 on its own.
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

/// `act.action` with `action`, then a frame, and its outcome.
fn act(init: &mut InitState, action: Value) -> String {
    let request = json!({"id": 1, "cmd": "act.action", "action": action});
    let reply = run_attached(&request.to_string(), &mut IpcCommandTarget::new(init)).0;
    init.input_context().drain_frame(Beat::Loop);
    reply["result"]["outcome"]
        .as_str()
        .unwrap_or_else(|| panic!("act.action answers: {reply}"))
        .to_string()
}

/// [`act`], held to have run.
fn run(init: &mut InitState, action: Value) {
    let name = action.to_string();
    assert_eq!(act(init, action), "handled", "{name}");
}

/// Select the nodes `idents`.
fn select(init: &mut InitState, idents: &[u32]) {
    let doc = init.document.as_mut().expect("a document");
    let nodes: Vec<_> = idents
        .iter()
        .map(|&ident| doc.doc().node_by_ident(NodeIdent(ident)).expect("in the fixture"))
        .collect();
    doc.selection.set(nodes);
}

/// The idents of the selected nodes of the fixture, in order.
fn selected(init: &InitState) -> Vec<u32> {
    let doc = document(init);
    let is_selected = |ident: &u32| {
        doc.doc()
            .node_by_ident(NodeIdent(*ident))
            .is_some_and(|node| doc.selection.contains(node))
    };
    (1..=3).filter(is_selected).collect()
}

/// The center of node `ident`'s drawn box.
fn center(init: &InitState, ident: u32) -> Vec2 {
    let node = document(init)
        .doc()
        .node_by_ident(NodeIdent(ident))
        .expect("in the fixture");
    let view = init.view.as_ref().expect("a view");
    view.projector().node_rect(node).expect("drawn").center()
}

/// **Each camera Action moves the camera as it is named**: the zooms
/// step in, back out, to one, and to the whole map; a pan moves the view
/// one step along its own axis and its opposite undoes it;
/// `CenterOnSelection` brings the selection to the middle, and
/// `JumpToRoot` the first node, selected. None of them changes the map.
#[test]
fn test_each_camera_action_moves_the_camera_as_it_is_named() {
    let Some(mut app) = headless_app(&fixture()) else {
        return;
    };
    let init = &mut app.init;
    init.input_context().drain_frame(Beat::Loop);
    let near = |a: Vec2, b: Vec2| (a - b).length() < 0.01;

    run(init, json!("ZoomReset"));
    assert!((init.renderer.camera_zoom() - 1.0).abs() < 1e-4);
    run(init, json!("ZoomIn"));
    let zoomed = init.renderer.camera_zoom();
    assert!(zoomed > 1.0, "ZoomIn enlarges: {zoomed}");
    run(init, json!("ZoomOut"));
    assert!(
        (init.renderer.camera_zoom() - 1.0).abs() < 1e-4,
        "ZoomOut undoes it"
    );

    let at = |init: &InitState| init.renderer.camera().position;
    let start = at(init);
    for (one, other, axis) in [
        ("PanCameraNorth", "PanCameraSouth", Vec2::Y),
        ("PanCameraEast", "PanCameraWest", Vec2::X),
    ] {
        run(init, json!(one));
        let moved = at(init) - start;
        assert!(
            moved.dot(axis).abs() > 1.0 && moved.dot(axis.perp()).abs() < 0.01,
            "{one} moves along its axis: {moved}"
        );
        run(init, json!(other));
        assert!(near(at(init), start), "{other} undoes {one}");
    }

    select(init, &[3]);
    run(init, json!("CenterOnSelection"));
    assert!(near(at(init), center(init, 3)), "node 3 is in the middle");
    run(init, json!("JumpToRoot"));
    assert!(near(at(init), center(init, 1)), "the first node is in the middle");
    assert_eq!(selected(init), [1], "and selected");

    run(init, json!("ZoomFit"));
    for ident in [1, 2, 3] {
        let node = document(init)
            .doc()
            .node_by_ident(NodeIdent(ident))
            .expect("in the fixture");
        let rect = init
            .view
            .as_ref()
            .expect("a view")
            .projector()
            .node_rect(node)
            .expect("drawn");
        assert!(
            init.renderer.camera().is_visible(rect.origin, rect.size),
            "ZoomFit shows node {ident}"
        );
    }
    assert!(!document(init).is_dirty(), "no camera Action changes the map");
}

/// **The whole-map selections and the FPS readout**: `SelectAll` takes
/// every node, `InvertSelection` the ones that were not selected,
/// `DeselectAll` none; each FPS Action turns its own readout on and off
/// again, and from the other's straight to its own.
#[test]
fn test_the_whole_map_selections_and_the_fps_readout() {
    let Some(mut app) = headless_app(&fixture()) else {
        return;
    };
    let init = &mut app.init;
    init.input_context().drain_frame(Beat::Loop);
    run(init, json!("SelectAll"));
    assert_eq!(selected(init), [1, 2, 3]);
    select(init, &[2]);
    run(init, json!("InvertSelection"));
    assert_eq!(selected(init), [1, 3]);
    run(init, json!("DeselectAll"));
    assert!(document(init).selection.items().is_empty());

    let mode = |init: &InitState| init.renderer.fps_display_mode();
    assert_eq!(mode(init), FpsDisplayMode::Off, "precondition");
    for (action, shows) in [
        ("ToggleFps", FpsDisplayMode::Snapshot),
        ("ToggleFps", FpsDisplayMode::Off),
        ("ToggleFpsDebug", FpsDisplayMode::Debug),
        ("ToggleFps", FpsDisplayMode::Snapshot),
        ("ToggleFpsDebug", FpsDisplayMode::Debug),
        ("ToggleFpsDebug", FpsDisplayMode::Off),
    ] {
        run(init, json!(action));
        assert_eq!(mode(init), shows, "{action}");
    }
}

/// The open console's line, with `|` at its cursor.
fn line(init: &InitState) -> String {
    match &init.console_state {
        ConsoleState::Open { input, cursor, .. } => {
            let mut shown: Vec<char> = input.chars().collect();
            shown.insert(*cursor, '|');
            shown.into_iter().collect()
        }
        ConsoleState::Closed => "closed".to_string(),
    }
}

/// Put `|`-marked `text` on the open console's line.
fn put(init: &mut InitState, text: &str) {
    let ConsoleState::Open { input, cursor, .. } = &mut init.console_state else {
        panic!("the console is open");
    };
    *cursor = text.chars().position(|c| c == '|').expect("a cursor");
    *input = text.replace('|', "");
}

/// **Every `Console*` Action does to the open line what it is named
/// for**, through the dispatch a key reaches: the cursor, the deletes
/// and kills, a space, the history, the completion, the scrollback, a
/// submitted line and the close. Control: `OpenConsole` opened it.
#[test]
fn test_every_console_action_acts_on_the_open_console() {
    let Some(mut app) = headless_app(&fixture()) else {
        return;
    };
    let init = &mut app.init;
    init.input_context().drain_frame(Beat::Loop);
    init.console_history = vec!["first".into(), "second".into()];
    assert_eq!(line(init), "closed", "precondition");
    run(init, json!("OpenConsole"));
    assert_eq!(line(init), "|", "control: it is open");

    for (action, from, to) in [
        ("ConsoleCursorLeft", "ab|c", "a|bc"),
        ("ConsoleCursorRight", "a|bc", "ab|c"),
        ("ConsoleCursorHome", "ab|c", "|abc"),
        ("ConsoleCursorEnd", "a|bc", "abc|"),
        ("ConsoleJumpStart", "ab|c", "|abc"),
        ("ConsoleJumpEnd", "a|bc", "abc|"),
        ("ConsoleDeleteBack", "ab|c", "a|c"),
        ("ConsoleDeleteForward", "a|bc", "a|c"),
        ("ConsoleClearLine", "ab|c", "|"),
        ("ConsoleKillToStart", "one tw|o", "|o"),
        ("ConsoleKillWord", "one two|!", "one |!"),
        ("ConsoleInsertSpace", "a|b", "a |b"),
    ] {
        put(init, from);
        run(init, json!(action));
        assert_eq!(line(init), to, "{action} from `{from}`");
    }

    // The popup follows an edit of the line, and Tab takes its first row.
    put(init, "hel|x");
    run(init, json!("ConsoleDeleteForward"));
    run(init, json!("ConsoleTabComplete"));
    assert_eq!(line(init), "help |");

    // An empty line has no popup, so the arrows walk the history.
    let close_popup = |init: &mut InitState| {
        if let ConsoleState::Open {
            completions,
            completion_idx,
            ..
        } = &mut init.console_state
        {
            completions.clear();
            *completion_idx = None;
        }
    };
    put(init, "|");
    for (action, shows) in [
        ("ConsoleHistoryUp", "second|"),
        ("ConsoleHistoryUp", "first|"),
        ("ConsoleHistoryDown", "second|"),
    ] {
        close_popup(init);
        run(init, json!(action));
        assert_eq!(line(init), shows, "{action}");
    }

    // Two long answers, so there is something to scroll.
    for _ in 0..2 {
        put(init, "help|");
        run(init, json!("ConsoleSubmit"));
        assert_eq!(line(init), "|", "a submitted line is taken");
    }
    let offset = |init: &InitState| match &init.console_state {
        ConsoleState::Open { scroll_offset, .. } => *scroll_offset,
        ConsoleState::Closed => panic!("the console is open"),
    };
    assert_eq!(init.console_history.last().map(String::as_str), Some("help"));
    assert_eq!(offset(init), 0, "precondition: the newest line shows");
    run(init, json!("ConsoleScrollUp"));
    assert_eq!(offset(init), 1);
    run(init, json!("ConsoleScrollPageUp"));
    let page = offset(init);
    assert!(page > 2, "a page is more than a line: {page}");
    run(init, json!("ConsoleScrollDown"));
    assert_eq!(offset(init), page - 1);
    run(init, json!("ConsoleScrollPageDown"));
    assert_eq!(offset(init), 0);
    run(init, json!("ConsoleScrollHome"));
    assert!(offset(init) >= page, "the oldest line shows");
    run(init, json!("ConsoleScrollEnd"));
    assert_eq!(offset(init), 0);

    close_popup(init);
    run(init, json!("ConsoleClose"));
    assert_eq!(line(init), "closed");
}

/// **Each way into an editor, a mode or the picker opens the one it is
/// named for**: the text edits on the selection, with the text or
/// clean; a section picked in node editing; an orphan, and one opened to
/// type in; the resize mode, left by `ExitMode`; the standalone picker
/// opened and closed. And `CreateOrphanNode` adds a node with no editor.
#[test]
fn test_each_way_into_an_editor_opens_it() {
    let Some(mut app) = headless_app(&fixture()) else {
        return;
    };
    let init = &mut app.init;
    init.input_context().drain_frame(Beat::Loop);
    let draft = |init: &InitState| {
        init.text_edit
            .session()
            .map(|session| session.draft().buffer().text())
    };
    for (action, shows) in [
        ("EditSelection", "Lone"),
        ("EditSelectionClean", ""),
        ("EnterNodeEdit", "Lone"),
        ("EnterNodeEditClean", ""),
    ] {
        select(init, &[3]);
        run(init, json!(action));
        assert_eq!(draft(init).as_deref(), Some(shows), "{action}");
        run(init, json!("TextEditCancel"));
        assert_eq!(draft(init), None, "TextEditCancel closes it");
        assert_eq!(init.interaction_mode, InteractionMode::Default);
    }

    select(init, &[1]);
    run(init, json!("EnterNodeEdit"));
    assert_eq!(
        draft(init),
        None,
        "node 1 has two sections, so one is picked first"
    );
    run(init, json!("EnterSectionEdit"));
    assert_eq!(draft(init).as_deref(), Some("Headline"));
    run(init, json!("TextEditInsertSpace"));
    run(init, json!("TextEditCommit"));
    assert_eq!(draft(init), None, "TextEditCommit closes it");
    assert!(document(init).is_dirty(), "and wrote the space");
    run(init, json!("Undo"));
    run(init, json!("ExitMode"));
    assert_eq!(init.interaction_mode, InteractionMode::Default);

    let nodes = |init: &InitState| every_node(document(init).doc()).count();
    let count = nodes(init);
    run(init, json!("CreateOrphanNode"));
    assert_eq!((nodes(init), draft(init)), (count + 1, None));
    run(init, json!("CreateOrphanNodeAndEdit"));
    assert_eq!((nodes(init), draft(init).as_deref()), (count + 2, Some("")));
    run(init, json!("TextEditCancel"));
    assert_eq!(nodes(init), count + 1, "a canceled orphan is gone");

    select(init, &[3]);
    run(init, json!("EnterResizeMode"));
    assert!(matches!(init.interaction_mode, InteractionMode::Resize { .. }));
    run(init, json!("ExitMode"));
    assert_eq!(init.interaction_mode, InteractionMode::Default);

    run(init, json!("OpenColorPicker"));
    assert!(init.color_picker_state.is_open());
    run(init, json!("CloseColorPicker"));
    assert!(!init.color_picker_state.is_open());
}

/// **The file Actions and `Quit`**: `SaveDocumentAs` writes the map and
/// binds it, `SaveDocument` writes it again where it is bound,
/// `NewDocument` is an empty map with no file, `NewDocumentAt` one with
/// its file, `OpenDocument` the map that was saved, `RescanFonts` runs
/// `font rescan`, and `Quit` asks the loop to end.
#[test]
fn test_the_file_actions_and_quit() {
    let Some(mut app) = headless_app(&fixture()) else {
        return;
    };
    let init = &mut app.init;
    init.input_context().drain_frame(Beat::Loop);
    let dir = TempDir::new("file-actions");
    let path = |name: &str| dir.join(name).to_str().expect("a UTF-8 path").to_string();
    let (saved, fresh) = (path("saved.mandala.json"), path("fresh.mandala.json"));
    let nodes = |init: &InitState| every_node(document(init).doc()).count();
    let bound = |init: &InitState| document(init).file_path.clone();

    run(init, json!({"SaveDocumentAs": saved}));
    assert_eq!(bound(init), Some(saved.clone()));
    let before = std::fs::read_to_string(&saved).expect("written");
    run(init, json!("CreateOrphanNode"));
    run(init, json!("SaveDocument"));
    assert!(!document(init).is_dirty());
    assert_ne!(std::fs::read_to_string(&saved).expect("written"), before);

    run(init, json!("NewDocument"));
    assert_eq!((nodes(init), bound(init)), (0, None));
    run(init, json!({"OpenDocument": saved}));
    assert_eq!((nodes(init), bound(init)), (4, Some(saved)));
    run(init, json!({"NewDocumentAt": fresh}));
    assert_eq!((nodes(init), bound(init)), (0, Some(fresh)));

    run(init, json!("RescanFonts"));
    assert!(!init.quit_requested, "precondition");
    run(init, json!("Quit"));
    assert!(init.quit_requested);
}

/// The reply to `act.console` for `line`, with a frame run after it.
fn console_reply(init: &mut InitState, line: &str) -> Value {
    let request = json!({"id": 1, "cmd": "act.console", "line": line}).to_string();
    let reply = run_attached(&request, &mut IpcCommandTarget::new(init)).0;
    init.input_context().drain_frame(Beat::Loop);
    reply
}

/// As [`console_reply`], for a line that succeeds.
fn console(init: &mut InitState, line: &str) -> Value {
    let reply = console_reply(init, line);
    assert_eq!(reply["ok"], true, "{line}: {reply}");
    reply
}

/// **Each console line that opens an editor or the picker opens the one
/// it names**, and `query.editors` reports it while it is open: the
/// section editor, the line editor on a path's content and on its label,
/// and the standalone picker, which `color picker off` closes.
/// `query.status` reports the mode's line while node editing waits for a
/// section, and `section show` answers with the text of the section it names.
#[test]
fn test_each_console_line_that_opens_an_editor_opens_it() {
    let Some(mut app) = headless_app(&fixture()) else {
        return;
    };
    let init = &mut app.init;
    init.input_context().drain_frame(Beat::Loop);
    let query = |init: &mut InitState, cmd: &str| {
        let request = json!({"id": 1, "cmd": cmd}).to_string();
        run_attached(&request, &mut IpcCommandTarget::new(init)).0["result"].clone()
    };
    let open = |init: &mut InitState| {
        let editors = query(init, "query.editors");
        let all = editors.as_object().expect("an object").clone();
        let open: Vec<String> = all
            .into_iter()
            .filter(|(_, state)| !state.is_null())
            .map(|(name, _)| name)
            .collect();
        open
    };
    assert_eq!(open(init), Vec::<String>::new(), "control: nothing is open");
    assert_eq!(query(init, "query.status")["text"], Value::Null);

    select(init, &[1]);
    for (line, text) in [
        ("section show section=0", "Headline"),
        ("section show section=1", "Body"),
    ] {
        let shown = console(init, line).to_string();
        assert!(
            shown.contains("section: offset") && shown.contains(text),
            "{shown}"
        );
    }
    console(init, "node edit");
    let status = query(init, "query.status");
    assert_eq!(status["text"].as_str(), init.renderer.mode_status_text());
    assert!(status["text"].is_string(), "{status}");
    run(init, json!("ExitMode"));

    select(init, &[1]);
    console(init, "section edit section=0");
    assert_eq!(open(init), ["text_edit"]);
    run(init, json!("TextEditCancel"));

    let doc = document(init).doc();
    let child = doc.node_by_ident(NodeIdent(2)).expect("in the fixture");
    let connector = children_of_kind(doc, child, DocKind::Connector)
        .next()
        .expect("a connector");
    for (line, owner) in [
        ("path edit", DocKind::Connector),
        ("path label edit", DocKind::Label),
    ] {
        init.document
            .as_mut()
            .expect("a document")
            .selection
            .set(vec![connector]);
        console(init, line);
        assert_eq!(open(init), ["single_line_edit"], "{line}");
        let edited = init.single_line_edit.session().expect("open").owner();
        assert_eq!(
            document(init).doc().get(edited).map(|e| e.kind()),
            Some(owner),
            "{line}"
        );
        run(init, json!("LabelEditCancel"));
        assert_eq!(open(init), Vec::<String>::new(), "{line} is over");
    }

    console(init, "color picker on");
    assert_eq!(open(init), ["color_picker"]);
    console(init, "color picker off");
    assert_eq!(open(init), Vec::<String>::new());

    // The wheel on the selection, for each word that names it. The other
    // two set a color through it as the wheel's own tests do.
    select(init, &[1]);
    for line in ["color pick", "color text", "color border"] {
        console(init, line);
        assert_eq!(open(init), ["color_picker"], "{line}");
        run(init, json!("CloseColorPicker"));
        assert_eq!(open(init), Vec::<String>::new(), "{line} is over");
    }
}

/// `scene.hit_test` names what is drawn at the point it was asked
/// about, in canvas units and in surface pixels, and nothing far off
/// the map. The camera is moved first, so the two spaces differ.
#[test]
fn test_scene_hit_test_answers_in_either_space() {
    let Some(mut app) = headless_app(&fixture()) else {
        return;
    };
    let init = &mut app.init;
    init.input_context().drain_frame(Beat::Loop);
    run(init, json!("ZoomIn"));
    let scene = |init: &mut InitState, request: Value| {
        run_attached(&request.to_string(), &mut IpcCommandTarget::new(init)).0["result"].clone()
    };
    for ident in [1u32, 3] {
        let geometry = scene(
            init,
            json!({"id": 1, "cmd": "scene.node_geometry", "node_id": ident}),
        );
        let center = |space: &str| {
            let rect = &geometry[space];
            let at = |corner: &str, size: &str| {
                rect[corner].as_f64().expect("a corner") + rect[size].as_f64().expect("a size") / 2.0
            };
            (at("x", "w"), at("y", "h"))
        };
        assert_ne!(center("canvas"), center("surface"), "control: the spaces differ");
        for space in ["canvas", "surface"] {
            let (x, y) = center(space);
            let report = scene(
                init,
                json!({"id": 1, "cmd": "scene.hit_test", "x": x, "y": y, "space": space}),
            );
            assert_eq!(report["click_hit"]["kind"], "Element", "{space}: {report}");
            assert_eq!(report["hit"]["node"]["node"], ident, "{space}: {report}");
        }
    }
    let off = scene(
        init,
        json!({"id": 1, "cmd": "scene.hit_test", "x": -1.0e6, "y": -1.0e6, "space": "canvas"}),
    );
    assert_eq!(off["click_hit"], json!({"kind": "Empty"}));
    assert_eq!(off["hit"], Value::Null);
}

/// `edit list` names every edit there is with its tier, and `edit help`
/// says what one does.
#[test]
fn test_the_edit_verb_lists_the_edits_and_explains_one() {
    let Some(mut app) = headless_app(&fixture()) else {
        return;
    };
    let init = &mut app.init;
    let listed = console(init, "edit list").to_string();
    for id in [
        "grow-font-2pt",
        "shrink-font-2pt",
        "nudge-right-50",
        "flower",
        "cascade",
    ] {
        assert!(listed.contains(&format!("\"{id}  ")), "{id}: {listed}");
    }
    assert!(listed.contains("Grow font 2pt  (app)"), "{listed}");
    let explained = console(init, "edit help grow-font-2pt").to_string();
    for says in [
        "grow-font-2pt \u{2014} Grow font 2pt",
        "from the app tier",
        "subtree",
        "spans",
        "2 points larger",
        "200 ms",
    ] {
        assert!(explained.contains(says), "{says}: {explained}");
    }
    let refused = console_reply(init, "edit help spiral").to_string();
    assert!(refused.contains("no edit is called `spiral`"), "{refused}");
}
