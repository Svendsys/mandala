// SPDX-License-Identifier: MPL-2.0

//! `font rescan` through the real app (#402; TEST_CONVENTIONS §T8): what
//! it says, what it lays again, and what the renderer keeps of a face that
//! is gone — on a host of planted fonts, in a process of its own
//! (`baumhard::util::test_hosts`). That the glyphs laid are a launch's is
//! `baumhard`'s to hold (`tests/installed_fonts.rs`).

use baumhard::arena::NodeId;
use baumhard::document::ids::NodeIdent;
use baumhard::document::presentation::parse_presentations;
use baumhard::font::fonts::{acquire_font_system_write, face_set_generation};
use baumhard::gfx_structs::run::RunShape;
use baumhard::gfx_structs::tree::GfxTree;
use baumhard::projection::Layer;
use baumhard::util::test_faces::any_face;
use baumhard::util::test_hosts::{
    child, font_dir, hebrew, host_listing, mapping_unassigned, reads_its_host, respelled, revised, Host,
    SHIN, UNASSIGNED,
};
use glyphon::fontdb::ID;
use serde_json::{json, Value};

use super::gpu_harness::{adapter_here, headless_app};
use super::ipc_target::IpcCommandTarget;
use super::run_native_init::InitState;
use super::step::Beat;
use super::tests_gpu::TempFile;
use crate::application::console::ConsoleState;
use crate::application::document::MindMapDocument;
use crate::application::ipc::run_attached;
use crate::application::scene_host::OverlayRole;
use crate::application::view::MapView;

/// The family a node of the map names, which nothing installs.
const NAMED: &str = "Able Sans Hebrew";

/// `font rescan`'s report, run as `act.console` runs it, and whether it
/// asks for a repaint.
fn rescan(init: &mut InitState) -> (String, bool) {
    let request = json!({"id": 1, "cmd": "act.console", "line": "font rescan"});
    let (reply, repaint) = run_attached(&request.to_string(), &mut IpcCommandTarget::new(init));
    let lines: Vec<&str> = reply["result"]["output"]
        .as_array()
        .unwrap_or_else(|| panic!("the line runs: {reply}"))
        .iter()
        .map(|line| line.as_str().expect("a line of text"))
        .collect();
    (lines.join("\n"), repaint)
}

/// The ids of the faces named `name` the font system holds.
fn faces(name: &str) -> Vec<ID> {
    let font_system = acquire_font_system_write("tests_gpu_fonts::faces");
    font_system
        .db()
        .faces()
        .filter(|face| face.post_script_name == name)
        .map(|face| face.id)
        .collect()
}

/// `init`'s answer to `request`, which must be granted.
fn ask(init: &mut InitState, request: Value) -> Value {
    let (reply, _) = run_attached(&request.to_string(), &mut IpcCommandTarget::new(init));
    assert_eq!(reply["ok"], true, "{request}: {reply}");
    reply
}

/// Run the console line `line`.
fn console(init: &mut InitState, line: &str) {
    ask(init, json!({"id": 1, "cmd": "act.console", "line": line}));
}

/// One frame.
fn frame(init: &mut InitState) {
    init.input_context().drain_frame(Beat::Loop);
}

/// The bytes of a face that holds [`UNASSIGNED`], as the family
/// `<name> Sans Hebrew`.
fn holding(name: &[u8; 4]) -> Vec<u8> {
    respelled(&mapping_unassigned(&hebrew()), name)
}

/// The map of `nodes`, each `(id, text)`, 400 units apart, in a file.
fn map_of(label: &str, nodes: &[(u32, Value)]) -> TempFile {
    let map = TempFile::new(label, "mandala.json");
    let nodes: Vec<Value> = nodes
        .iter()
        .map(|(id, span)| {
            json!({"id": id, "position": [400.0 * f64::from(*id), 0.0], "sections": [{"spans": [span]}]})
        })
        .collect();
    std::fs::write(
        map.as_str(),
        json!({"format": 1, "name": label, "nodes": nodes}).to_string(),
    )
    .expect("the map is written");
    map
}

/// Every glyph the runs of `tree` lay: its face, its glyph there, and
/// where it stands in its line.
fn glyphs_of(tree: &GfxTree) -> Vec<(ID, u16, f32)> {
    let mut out = Vec::new();
    for id in tree.root().descendants(tree.arena()) {
        let Some(run) = tree.arena()[id].get().glyph_run() else {
            continue;
        };
        let buffer = match run.shaped() {
            RunShape::Box(shaped) => &shaped.buffer,
            RunShape::Path { run, .. } => &run.buffer,
        };
        for line in buffer.layout_runs() {
            out.extend(line.glyphs.iter().map(|g| (g.font_id, g.glyph_id, g.x)));
        }
    }
    out
}

/// Every glyph `view` lays on the canvas ([`glyphs_of`]).
fn laid(view: &MapView) -> Vec<(ID, u16, f32)> {
    Layer::ALL
        .iter()
        .flat_map(|&layer| glyphs_of(view.layers().tree(layer)))
        .collect()
}

/// Hold that nothing the app draws is in a face the font system no longer
/// holds: the canvas's runs and the chrome's, an open console's, picker's
/// and the status line's, and, once a frame is prepared, the atlas's.
fn hold_no_gone_face(init: &mut InitState, when: &str) {
    init.renderer
        .prepare_and_abandon(1.0)
        .unwrap_or_else(|skip| panic!("{when}: the frame prepares: {skip:?}"));
    let view = init.view.as_ref().expect("a view");
    let canvas = laid(view).into_iter().map(|glyph| glyph.0);
    let chrome = glyphs_of(view.chrome()).into_iter().map(|glyph| glyph.0);
    let parts: [(&str, Vec<ID>); 4] = [
        ("the canvas", canvas.collect()),
        ("the view's chrome", chrome.collect()),
        ("an overlay or the status line", init.renderer.chrome_faces()),
        ("the atlas", init.renderer.atlas_faces()),
    ];
    let font_system = acquire_font_system_write("tests_gpu_fonts::hold_no_gone_face");
    for (part, faces) in parts {
        assert!(
            faces.iter().all(|&id| font_system.db().face(id).is_some()),
            "{when}: {part} is drawn in a face that is gone"
        );
    }
}

/// Run `body` in a child of this process on a host whose one installed
/// face is `zeta.ttf`, `Zeta Sans Hebrew`, which holds [`UNASSIGNED`]; in
/// this process, plant it and start the child. Skipped with a note where
/// there is no adapter, or the platform reads no planted host.
fn on_a_planted_host(label: &str, body: fn()) {
    if child().is_some() {
        println!("REPORT {}", Value::from(host_listing()));
        if host_listing() == ["ZetaSansHebrew-Regular"] {
            // The faces are the host's the test plants, the same everywhere.
            let _any = any_face();
            body();
        }
        return;
    }
    if !adapter_here() {
        return;
    }
    let host = Host::new(label, &["fonts"]);
    std::fs::write(host.dir("fonts").join("zeta.ttf"), holding(b"Zeta")).expect("a planted face");
    let name = std::thread::current()
        .name()
        .expect("a test's thread is named")
        .to_string();
    let report = host.run(&name, "planted");
    reads_its_host(&report[0], &["ZetaSansHebrew-Regular"]);
}

/// The child's body: the app on a host whose one face, `Zeta Sans Hebrew`,
/// draws the character node 2 lays.
fn rescans_on_a_planted_host() {
    let map = TempFile::new("rescan", "mandala.json");
    let section = |spans: Value| json!([{ "spans": spans }]);
    std::fs::write(
        map.as_str(),
        json!({"format": 1, "name": "rescan", "nodes": [
            {"id": 1, "position": [0.0, 0.0], "sections": section(json!([{"text": SHIN, "font": NAMED}]))},
            {"id": 2, "position": [400.0, 0.0], "sections": section(json!([{"text": UNASSIGNED}]))},
            {"id": 3, "position": [0.0, 400.0], "sections": section(json!([{"text": "plain"}]))},
        ]})
        .to_string(),
    )
    .expect("the map is written");
    let mut app = headless_app(map.as_str()).expect("the test asked for an adapter");
    let init = &mut app.init;
    frame(init);
    let notice = format!("1 font missing, drawn in Inter Variable: \"{NAMED}\"");
    let state = |init: &InitState| {
        let doc = init.document.as_ref().expect("a document");
        (doc.revision(), doc.doc().history().count(), doc.is_dirty())
    };
    let at_first = state(init);
    // A console open on the character: only an installed face draws it.
    init.console_state = ConsoleState::open(Vec::new());
    if let ConsoleState::Open { input, .. } = &mut init.console_state {
        input.push_str(UNASSIGNED);
    }
    let applies = |init: &InitState| init.renderer.layer_renderer().log().applies;

    // Nothing changed: said so, and nothing done.
    let (generation, applied) = (face_set_generation(), applies(init));
    assert_eq!(
        rescan(init),
        (
            format!("font rescan: the installed fonts have not changed; {notice}"),
            false
        )
    );
    assert_eq!(
        (face_set_generation(), applies(init)),
        (generation, applied),
        "no face changed, and nothing is laid again"
    );

    // A family installed that the map does not name, first by name of the
    // two that hold node 2's character: found, and node 2 laid in it.
    let mike = font_dir().join("mike.ttf");
    std::fs::write(&mike, respelled(&mapping_unassigned(&hebrew()), b"Mike")).expect("a planted face");
    assert_eq!(
        rescan(init),
        (format!("font rescan: found Mike Sans Hebrew; {notice}"), true)
    );
    assert_eq!(applies(init), applied + 1, "the layers are written once");
    let ids = faces("MikeSansHebrew-Regular");
    assert_eq!(ids.len(), 1, "precondition: the face is held");

    let zeta = faces("ZetaSansHebrew-Regular");
    // Which of the two the chrome's text is laid in.
    let chrome = |init: &InitState| {
        let faces = init.renderer.chrome_faces();
        (faces.contains(&ids[0]), faces.contains(&zeta[0]))
    };
    assert_eq!(
        chrome(init),
        (true, false),
        "the open console's text is laid again, in the face found"
    );

    // Drawn: on the canvas, and in the chrome, whose status line is given
    // the character too. The frame is left untrimmed.
    init.renderer.set_mode_status_text(Some(UNASSIGNED.to_string()));
    init.renderer
        .prepare_and_abandon(1.0)
        .expect("the frame prepares");
    assert!(
        init.renderer.atlas_faces().contains(&ids[0]),
        "precondition: node 2 is drawn in the face found"
    );
    let others = init.renderer.atlas_faces().len() - 1;
    assert!(others > 0, "precondition: node 3 is drawn in another");
    let entries = init.renderer.glyph_run_counts().atlas_entries;

    // Uninstalled: said so, and nothing of the face is kept.
    std::fs::remove_file(&mike).expect("the face goes");
    assert_eq!(
        rescan(init),
        (format!("font rescan: removed Mike Sans Hebrew; {notice}"), true)
    );
    assert_eq!(applies(init), applied + 2);
    init.renderer.set_mode_status_text(Some(UNASSIGNED.to_string()));
    init.renderer
        .prepare_and_abandon(1.0)
        .expect("the frame prepares");
    assert_eq!(
        chrome(init),
        (false, true),
        "the console and the status line are laid in the face that is left"
    );
    let drawn_in = init.renderer.atlas_faces();
    assert!(
        !drawn_in.contains(&ids[0]) && drawn_in.contains(&zeta[0]),
        "the atlas lets go of the face that is gone, and node 2 is drawn in the one left"
    );
    assert_eq!(
        (drawn_in.len(), init.renderer.glyph_run_counts().atlas_entries),
        (others + 1, entries),
        "and keeps the glyphs of the others"
    );
    // Large enough that glyphon's atlas must grow, with every glyph it
    // holds: it panics on one of a face that is gone.
    let alphabet: String = ('A'..='Z').chain('a'..='z').collect();
    init.renderer.set_mode_status_text(Some(alphabet));
    init.renderer
        .prepare_and_abandon(8.0)
        .expect("the frame prepares");

    // The family the map names, installed: nothing is missing. Uninstalled:
    // it is missing again, and says so on the status line.
    let able = font_dir().join("able.ttf");
    std::fs::write(&able, respelled(&hebrew(), b"Able")).expect("a planted face");
    assert_eq!(
        rescan(init),
        (format!("font rescan: found {NAMED}; no font is missing"), true)
    );
    std::fs::remove_file(&able).expect("the face goes");
    assert_eq!(
        rescan(init),
        (format!("font rescan: removed {NAMED}; {notice}"), true)
    );
    assert_eq!(init.renderer.mode_status_text(), Some(notice.as_str()));
    assert_eq!(state(init), at_first, "a rescan changes nothing of the document");
}

/// **`font rescan` says what it found and lays what it changes, whether or
/// not the map lacks a font** (#402): on a host as it was, that nothing
/// changed, and it lays nothing; after a family no map names is installed,
/// that it was found, and the text only an installed face draws is laid
/// again, on the canvas and in an open console; after it is uninstalled,
/// that it was removed, and no glyph of its face is kept; after the family
/// the map names is installed and uninstalled, that it is missing no more,
/// and again. The document's revision, history and saved state stay as
/// they were throughout.
///
/// Controls, each run: `missing_fonts::rescan` looking only for the
/// families the map lacks turns the last removal red, and its not setting
/// the notice, "no font is missing"; `rescan_fonts` handing the view a
/// family when none changed turns the first count red, handing it none
/// the second, and not calling `follow_faces`, the console's face;
/// `GlyphAtlas::forget_faces` keeping every entry turns the atlas's faces
/// red; a status line that does not follow the faces, the chrome's; and
/// `follow_face_set` keeping glyphon's atlas panics in glyphon as it grows.
#[test]
fn test_a_font_rescan_says_what_it_found_and_keeps_nothing_of_a_face_that_is_gone() {
    on_a_planted_host("tests_gpu_fonts", rescans_on_a_planted_host);
}

/// The child's body: `open` with the console open on a character `Zeta`
/// draws, `Zeta` replaced since by another version, and a family the map
/// opened names installed, so that opening it rescans.
fn opens_a_map_under_an_open_console() {
    let plain = map_of("plain", &[(1, json!({"text": "plain"}))]);
    let named = map_of("named", &[(1, json!({"text": SHIN, "font": NAMED}))]);
    let mut app = headless_app(plain.as_str()).expect("the test asked for an adapter");
    let init = &mut app.init;
    frame(init);
    init.console_state = ConsoleState::open(Vec::new());
    if let ConsoleState::Open { input, .. } = &mut init.console_state {
        input.push_str(UNASSIGNED);
    }
    // A rescan that finds another family draws the open console.
    std::fs::write(font_dir().join("zulu.ttf"), respelled(&hebrew(), b"Zulu")).expect("a planted face");
    rescan(init);
    let zeta = faces("ZetaSansHebrew-Regular");
    assert!(
        init.renderer.chrome_faces().contains(&zeta[0]),
        "precondition: the console draws the character in Zeta"
    );

    let beside = font_dir().with_file_name("newer.ttf");
    std::fs::write(&beside, revised(&holding(b"Zeta"), 9)).expect("the newer version");
    std::fs::rename(&beside, font_dir().join("zeta.ttf")).expect("it takes the older one's place");
    std::fs::write(font_dir().join("able.ttf"), respelled(&hebrew(), b"Able")).expect("a planted face");
    console(init, &format!("open {}", named.as_str()));
    let now = faces("ZetaSansHebrew-Regular");
    assert_ne!(
        now, zeta,
        "precondition: opening the map took the newer version in"
    );
    assert!(
        matches!(init.console_state, ConsoleState::Open { .. }),
        "precondition: the console stays open"
    );
    hold_no_gone_face(init, "after `open`");
    assert!(
        init.renderer.chrome_faces().contains(&now[0]),
        "the open console is drawn in the version installed now"
    );

    // The same with a color picker open, which the map opened closes.
    init.console_state = ConsoleState::Closed;
    init.renderer
        .rebuild_console_overlay_buffers(&mut init.app_scene, None);
    let doc = init.document.as_mut().expect("a document");
    let node = doc.doc().node_by_ident(NodeIdent(1)).expect("in the map");
    doc.selection.select_only(node);
    console(init, "color text");
    frame(init);
    let picker = |init: &InitState| {
        let overlay = init.app_scene.overlay_id(OverlayRole::ColorPicker);
        (init.color_picker_state.is_open(), overlay.is_some())
    };
    assert_eq!(picker(init), (true, true), "precondition: the picker is open");
    console(init, &format!("open {}", plain.as_str()));
    frame(init);
    assert_eq!(picker(init), (false, false), "closed, and no longer drawn");
}

/// **Opening a map whose fonts were installed since lays an open console
/// again** (#402): `open` rescans the host when the map names a family the
/// font system lacks, and the console's own text, which no projection of
/// the map holds, is laid in the faces held after it. A color picker open
/// then is closed and its wheel taken down.
///
/// Controls: `install_document` rebuilding the console only for the
/// missing-font prompt turns the first half red, and its closing a picker
/// without its overlay the second.
#[test]
fn test_opening_a_map_that_rescans_lays_an_open_console_again() {
    on_a_planted_host("tests_gpu_fonts_open", opens_a_map_under_an_open_console);
}

/// The map [`drops_a_face_in_use`] opens: node 1 holds the character only
/// `Zeta` draws, between two letters, and node 2 a word.
struct InUse {
    node: NodeId,
    section: NodeId,
}

/// The document `init` has open.
fn document(init: &mut InitState) -> &mut MindMapDocument {
    init.document.as_mut().expect("a document")
}

/// The document's view.
fn view(init: &InitState) -> &MapView {
    init.view.as_ref().expect("a view")
}

/// Uninstall `Zeta` while `what` is going on, rescan, and hold what is drawn
/// to the faces left, at once, after `held` has looked, and a frame later;
/// then install it again, which must draw node 1 in it again.
fn drop_zeta(init: &mut InitState, what: &str, held: impl FnOnce(&mut InitState)) {
    drop_zeta_before_a_frame(init, what, |init| {
        hold_no_gone_face(init, what);
        held(init);
    });
}

/// [`drop_zeta`], with `first` run straight after the rescan, before
/// anything prepares a frame.
fn drop_zeta_before_a_frame(init: &mut InitState, what: &str, first: impl FnOnce(&mut InitState)) {
    let drawn_in = |init: &InitState, face: ID| laid(view(init)).iter().any(|glyph| glyph.0 == face);
    let path = font_dir().join("zeta.ttf");
    let zeta = faces("ZetaSansHebrew-Regular")[0];
    assert!(drawn_in(init, zeta), "{what}: precondition: Zeta is in use");
    std::fs::remove_file(&path).expect("the face goes");
    rescan(init);
    assert!(
        faces("ZetaSansHebrew-Regular").is_empty(),
        "{what}: precondition: it is gone"
    );
    first(init);
    frame(init);
    hold_no_gone_face(init, &format!("{what}, a frame later"));
    std::fs::write(&path, holding(b"Zeta")).expect("a planted face");
    rescan(init);
    hold_no_gone_face(init, &format!("{what}, installed again"));
    let again = faces("ZetaSansHebrew-Regular")[0];
    assert!(drawn_in(init, again), "{what}: drawn in it again");
}

/// Tap `key` with `mods` held, and draw the frame that takes it.
fn tap(init: &mut InitState, key: &str, mods: &[&str]) {
    ask(
        init,
        json!({"id": 1, "cmd": "input.key", "key": key, "mods": mods}),
    );
    frame(init);
}

/// An open text editor, the character selected and the caret after it: its
/// text, caret and anchor stand, and the caret is drawn where the text left
/// puts it.
fn an_open_text_editor(init: &mut InitState, map: &InUse) {
    document(init).selection.select_only(map.section);
    ask(
        init,
        json!({"id": 1, "cmd": "act.action", "action": "EditSelection"}),
    );
    frame(init);
    for _ in 0..2 {
        tap(init, "ArrowLeft", &[]);
    }
    tap(init, "ArrowRight", &["shift"]);
    let editor = |init: &InitState| {
        let session = init.text_edit.session().expect("the editor is open");
        let draft = session.draft();
        let spans = draft.buffer().spans();
        let text: String = spans.iter().map(|span| span.text.as_str()).collect();
        (text, draft.caret(), draft.anchor())
    };
    let caret = |view: &MapView| view.caret().shown().expect("the caret is drawn").0;
    let (edited, in_zeta) = (editor(init), caret(view(init)));
    assert_eq!(
        edited,
        (format!("a{UNASSIGNED}b"), 2, Some(1)),
        "precondition: the character is selected"
    );
    drop_zeta(init, "an open text editor", |init| {
        assert_eq!(editor(init), edited, "its text, caret and anchor stand");
        let focus = view(init).caret().focus();
        let mut fresh = MapView::for_test(document(init));
        fresh.follow_editor(focus);
        fresh.sync_for_test(document(init));
        assert_eq!(
            caret(view(init)),
            caret(&fresh),
            "the caret is drawn where the text left puts it"
        );
        assert_ne!(
            caret(view(init)),
            in_zeta,
            "precondition: another face draws the character at another width"
        );
    });
    assert_eq!(editor(init), edited);
    assert_eq!(caret(view(init)), in_zeta, "in the same face again, where it was");
    tap(init, "Escape", &[]);
    assert!(!init.text_edit.is_open(), "precondition: Escape closes it");
}

/// An open color picker, a color hovered and staged on node 1: it stays laid
/// out as it was, and the color staged.
fn an_open_color_picker(init: &mut InitState, map: &InUse) {
    document(init).selection.select_only(map.node);
    console(init, "color text");
    frame(init);
    let layout = |init: &InitState| {
        let picker = init.color_picker_state.as_open().expect("the picker is open");
        picker.layout.clone().expect("laid out")
    };
    let color = |init: &mut InitState| {
        let tree = document(init).doc().tree();
        baumhard::document::resolve::resolve_text(tree, map.node, &mut ()).color
    };
    let at_first = color(init);
    let darker = layout(init).val_cell_positions[3];
    ask(
        init,
        json!({"id": 1, "cmd": "input.mouse_move", "x": darker.0, "y": darker.1}),
    );
    frame(init);
    let (staged, laid_out) = (color(init), layout(init));
    assert_ne!(staged, at_first, "precondition: the hover staged a color");
    assert!(
        init.app_scene.overlay_id(OverlayRole::ColorPicker).is_some(),
        "precondition: the picker is drawn"
    );
    drop_zeta(init, "an open color picker", |init| {
        assert!(layout(init) == laid_out, "laid out as it was");
        assert_eq!(color(init), staged, "its color stays staged");
    });
    tap(init, "Escape", &[]);
    assert!(
        !init.color_picker_state.is_open(),
        "precondition: Escape closes it"
    );
}

/// A presentation on each layer: one enlarges a node's text, the other
/// swells and dims the glyphs of its sections. Half way in at 500 ms.
const PLAYING: &str = r##"{"presentations":[
{"id":"size","name":"Size","play":"while","target":"node",
 "mutations":[{"node":{"text":{"set_size":31.0}}}],"animate":{"ms":1000}},
{"id":"swell","name":"Swell","play":"while","layer":"glyph","target":"sections",
 "glyph":[{"run_opacity":0.5},{"run_overrides":{"scale":{"range":[0,3],"value":2.0}}}],
 "animate":{"ms":1000}}
]}"##;

/// Presentations half way in, one on each layer: they stay there, drawn on
/// the text as it is laid now; and ended while the face is gone, they leave
/// that text as a fresh projection lays it.
fn presentations_playing(init: &mut InitState, map: &InUse) {
    let now = init.clock.now_ms();
    for def in parse_presentations(PLAYING).expect("they read") {
        document(init)
            .start_presentation(&def, &[map.node], now)
            .expect("it starts");
    }
    ask(init, json!({"id": 1, "cmd": "clock.step", "ms": 500}));
    let playing = |init: &mut InitState| {
        let instances = document(init).doc().presentations();
        let named = instances.map(|instance| (instance.presentation.to_string(), instance.t));
        named.collect::<Vec<_>>()
    };
    // What the glyph layer's presentation writes, on every run.
    let stamped = |view: &MapView| {
        let mut out = Vec::new();
        for tree in Layer::ALL.map(|layer| view.layers().tree(layer)) {
            let runs = tree.root().descendants(tree.arena());
            let runs = runs.filter_map(|id| tree.arena()[id].get().glyph_run());
            out.extend(runs.map(|run| (run.opacity(), run.overrides().clone())));
        }
        out
    };
    let (half_way, at_half) = (playing(init), stamped(view(init)));
    assert!(
        half_way.len() == 2 && half_way.iter().all(|(_, t)| *t > 0.0 && *t < 1.0),
        "precondition: both are under way: {half_way:?}"
    );
    assert!(
        at_half.iter().any(|(opacity, _)| *opacity < 1.0),
        "precondition: the glyph layer's is drawn"
    );
    drop_zeta(init, "presentations playing", |init| {
        assert_eq!(playing(init), half_way, "they stay where they were");
        assert_eq!(stamped(view(init)), at_half, "and are drawn there");
    });
    drop_zeta(init, "presentations that end", |init| {
        let now = init.clock.now_ms();
        for id in ["size", "swell"] {
            assert_eq!(
                document(init).stop_presentation(id, &[map.node], now),
                1,
                "`{id}` stops"
            );
        }
        ask(init, json!({"id": 1, "cmd": "clock.step", "ms": 1500}));
        assert_eq!(playing(init), [], "both are over");
        let fresh = MapView::for_test(document(init));
        assert_eq!(
            laid(view(init)),
            laid(&fresh),
            "they leave the text as a fresh projection lays it"
        );
        assert!(
            stamped(view(init)).iter().all(|(opacity, _)| *opacity == 1.0),
            "and nothing of theirs on it"
        );
    });
}

/// A screenshot, larger than the window, and a recording begun before the
/// rescan: each is drawn, and the first frame prepared after a rescan being
/// the capture's own, it is that one which lets the face go from the atlas.
fn a_capture_and_a_recording(init: &mut InitState, _: &InUse) {
    let shot = |init: &mut InitState, name: &str| {
        let path = font_dir().with_file_name(name);
        let path = path.to_str().expect("a path in text");
        let reply = ask(
            init,
            json!({"id": 1, "cmd": "capture.screenshot", "scale": 2.0, "path": path}),
        );
        assert_eq!(reply["result"]["rendered"], true, "{reply}");
    };
    shot(init, "before.png");
    let dir = font_dir().with_file_name("frames");
    let dir = dir.to_str().expect("a path in text");
    ask(init, json!({"id": 1, "cmd": "capture.record_start", "dir": dir}));
    // The atlas's faces that are gone, asked of it alone: `hold_no_gone_face`
    // prepares a frame.
    let gone = |init: &InitState| {
        let font_system = acquire_font_system_write("tests_gpu_fonts::gone");
        let faces = init.renderer.atlas_faces();
        let gone = faces.iter().filter(|&&id| font_system.db().face(id).is_none());
        gone.count()
    };
    for what in ["a screenshot", "a recorded frame"] {
        drop_zeta_before_a_frame(init, what, |init| {
            assert_eq!(
                gone(init),
                1,
                "{what}: precondition: no frame has let the face go"
            );
            if what == "a screenshot" {
                shot(init, "after.png");
            } else {
                ask(init, json!({"id": 1, "cmd": "clock.step", "ms": 100}));
            }
            assert_eq!(gone(init), 0, "{what}: the atlas holds a face that is gone");
            hold_no_gone_face(init, what);
        });
    }
    let stopped = ask(init, json!({"id": 1, "cmd": "capture.record_stop"}));
    assert!(
        stopped["result"]["frames"].as_u64() > Some(1),
        "precondition: frames were recorded: {stopped}"
    );
}

/// The child's body: a rescan drops the face node 1 is drawn in under each
/// thing that can be open or playing meanwhile.
fn drops_a_face_in_use() {
    let map = map_of(
        "in_use",
        &[
            (1, json!({"text": format!("a{UNASSIGNED}b")})),
            (2, json!({"text": "plain"})),
        ],
    );
    let mut app = headless_app(map.as_str()).expect("the test asked for an adapter");
    let init = &mut app.init;
    frame(init);
    let doc = document(init).doc();
    let node = doc.node_by_ident(NodeIdent(1)).expect("in the map");
    let section = doc.children(node).next().expect("its section");
    let map = InUse { node, section };
    an_open_text_editor(init, &map);
    an_open_color_picker(init, &map);
    presentations_playing(init, &map);
    a_capture_and_a_recording(init, &map);
}

/// **A rescan that drops a face in use leaves nothing drawn in it, whatever
/// is open or playing** (#402): an open text editor, whose text and caret
/// stand; an open color picker; presentations, which play on; and a
/// screenshot and a recording. Each time the canvas, the view's chrome, the
/// overlays and the atlas hold no glyph of a face the font system lacks
/// ([`hold_no_gone_face`]), and the face installed again draws its text
/// again.
///
/// Controls: `rescan_fonts` handing the view no family turns the first
/// case's canvas red; the view's caret not following the text it lays again
/// turns the caret's place red; `Stage::lift` leaving a run laid again
/// without its presentation, the presentation's; and
/// `GlyphAtlas::forget_faces` keeping every entry, the atlas. For the
/// picker: a glyph of its wheel that `Zeta` alone draws, and `rescan_fonts`
/// canceling its transaction. For a capture: `prepare_frame` not following
/// the faces (`follow_face_set`) for a camera of another size than the
/// window's.
#[test]
fn test_a_rescan_that_drops_a_face_in_use_leaves_nothing_drawn_in_it() {
    on_a_planted_host("tests_gpu_fonts_in_use", drops_a_face_in_use);
}
