// SPDX-License-Identifier: MPL-2.0

//! `font rescan` through the real app (#402; TEST_CONVENTIONS §T8): what
//! it says, what it lays again, and what the renderer keeps of a face that
//! is gone — on a host of planted fonts, in a process of its own
//! (`baumhard::util::test_hosts`). That the glyphs laid are a launch's is
//! `baumhard`'s to hold (`tests/installed_fonts.rs`).

use baumhard::font::fonts::{acquire_font_system_write, face_set_generation};
use baumhard::util::test_faces::any_face;
use baumhard::util::test_hosts::{
    child, font_dir, hebrew, host_listing, mapping_unassigned, reads_its_host, respelled, Host, SHIN,
    UNASSIGNED,
};
use glyphon::fontdb::ID;
use serde_json::{json, Value};

use super::gpu_harness::{adapter_here, headless_app};
use super::ipc_target::IpcCommandTarget;
use super::run_native_init::InitState;
use super::step::Beat;
use super::tests_gpu::TempFile;
use crate::application::console::ConsoleState;
use crate::application::ipc::run_attached;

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

/// The child's body: the app on a host whose one face, `Zeta Sans Hebrew`,
/// draws the character node 2 lays.
fn rescans_on_a_planted_host() {
    println!("REPORT {}", Value::from(host_listing()));
    if host_listing() != ["ZetaSansHebrew-Regular"] {
        return;
    }
    // The faces are the host's this test plants, the same everywhere.
    let _any = any_face();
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
    init.input_context().drain_frame(Beat::Loop);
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
/// the second, and leaving an open console as it was, the console's face;
/// `GlyphAtlas::forget_faces` keeping every entry turns the atlas's faces
/// red; a status line that does not follow the faces, the chrome's; and
/// `follow_face_set` keeping glyphon's atlas panics in glyphon as it grows.
#[test]
fn test_a_font_rescan_says_what_it_found_and_keeps_nothing_of_a_face_that_is_gone() {
    if child().is_some() {
        rescans_on_a_planted_host();
        return;
    }
    if !adapter_here() {
        return;
    }
    let host = Host::new("tests_gpu_fonts", &["fonts"]);
    std::fs::write(
        host.dir("fonts").join("zeta.ttf"),
        respelled(&mapping_unassigned(&hebrew()), b"Zeta"),
    )
    .expect("a planted face");
    let name = std::thread::current()
        .name()
        .expect("a test's thread is named")
        .to_string();
    let report = host.run(&name, "rescan");
    reads_its_host(&report[0], &["ZetaSansHebrew-Regular"]);
}
