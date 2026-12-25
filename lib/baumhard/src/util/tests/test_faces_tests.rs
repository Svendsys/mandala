// SPDX-License-Identifier: MPL-2.0

//! The guard that holds a test's text to the compiled faces (#401), held
//! to what it refuses and what it lets by, alike on every host: a face
//! planted beside the compiled ones stands in for an installed one.

use std::panic::{catch_unwind, AssertUnwindSafe};

use cosmic_text::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping};

use crate::document::element::DocKind;
use crate::document::format::load;
use crate::document::mutation::ops::{DocMutation, SpanOp};
use crate::document::tests::writer_support::{request, single};
use crate::document::writer::ChangeSource;
use crate::font::fonts::{compiled_font_system, FontSystemLease};
use crate::projection::tests::maps::{ident, kid};
use crate::projection::tests::support::Projected;
use crate::projection::{GlyphLayers, LayerChanges};
use crate::util::test_faces::{any_face, drawn_by_no_face, hold_buffer, hold_changes, hold_layers};

/// The name of the face [`planted`] adds: its family, and its PostScript
/// name, which the guard reports.
const PLANTED: &str = "Planted401";

/// A code point no compiled face draws, which a host face may.
const UNASSIGNED: &str = "\u{378}";

/// The compiled faces, and one more face after them, as an installed one
/// is, under a family name only it has.
fn planted() -> FontSystem {
    let mut fs = compiled_font_system();
    let mut face = fs.db().faces().next().expect("a compiled face").clone();
    face.families = vec![(
        PLANTED.to_string(),
        cosmic_text::fontdb::Language::English_UnitedStates,
    )];
    face.post_script_name = PLANTED.to_string();
    fs.db_mut().push_face_info(face);
    fs
}

/// `text` shaped in `fs`, in `family`.
fn shaped(text: &str, family: Family<'_>, fs: &mut FontSystem) -> Buffer {
    let mut buffer = Buffer::new(fs, Metrics::new(16.0, 20.0));
    buffer.set_text(text, &Attrs::new().family(family), Shaping::Advanced, None);
    buffer.shape_until_scroll(fs, false);
    buffer
}

/// The message `check` panics with, or `None` where it returns.
fn refusal(check: impl FnOnce()) -> Option<String> {
    catch_unwind(AssertUnwindSafe(check))
        .err()
        .map(|why| *why.downcast::<String>().expect("a formatted message"))
}

/// **Text an installed face draws is refused, by the text, the cluster and
/// the face; text no face here draws, by the text and the cluster; and
/// text the compiled faces draw is let by**, a mark, the one compiled emoji
/// and the `.notdef` of a code point no font maps included.
///
/// Controls: the guard not comparing a glyph's face with the compiled ones
/// turns the first red; not reading a `.notdef`, the second; not asking
/// whether a font can map the code point, the last.
#[test]
fn test_text_an_installed_face_draws_is_refused_by_name() {
    let mut fs = planted();
    let installed = shaped("ab", Family::Name(PLANTED), &mut fs);
    let why = refusal(|| hold_buffer(&installed, &fs)).expect("an installed face's text is refused");
    assert!(
        why.contains("in \"ab\", \"a\" (\\u{61}) is drawn by the installed face Planted401"),
        "{why}"
    );
    let undrawn = shaped(&format!("a{UNASSIGNED}"), Family::SansSerif, &mut fs);
    let why = refusal(|| hold_buffer(&undrawn, &fs)).expect("text no compiled face draws is refused");
    assert!(why.contains("(\\u{378}) is drawn by no face here"), "{why}");
    for text in ["ab", "o\u{308}\u{323}", "🌸", "a\u{FFFE}b", ""] {
        let drawn = shaped(text, Family::SansSerif, &mut fs);
        assert_eq!(refusal(|| hold_buffer(&drawn, &fs)), None, "{text:?}");
    }
}

/// **A test that takes any face is let by until it gives that up, and one
/// inside another gives up only its own.**
///
/// Controls: `any_face` not marking the thread turns the arms that hold one
/// red; its drop clearing the mark outright, the outer one's after the
/// inner's; its drop doing nothing, the last.
#[test]
fn test_any_face_lets_text_by_until_it_is_dropped() {
    let mut fs = planted();
    let installed = shaped("ab", Family::Name(PLANTED), &mut fs);
    let refused = || refusal(|| hold_buffer(&installed, &fs)).is_some();
    assert!(refused(), "precondition: refused with none held");
    let outer = any_face();
    assert!(!refused(), "let by while one is held");
    drop(any_face());
    assert!(!refused(), "let by while the outer one is still held");
    drop(outer);
    assert!(refused(), "refused again once it is dropped");
}

/// **The code points a test may lay for a `.notdef` are drawn by no face of
/// this host's**, whatever it has: 32 of them, the last two of every plane
/// but the fifteenth.
///
/// Control: plane 15's counted among them turns the count red on every
/// host, and the faces' arm red where GNU Unifont's CSUR face is installed.
#[test]
fn test_no_face_draws_the_code_points_a_notdef_is_laid_with() {
    let chars: Vec<char> = ('\0'..=char::MAX).filter(|&c| drawn_by_no_face(c)).collect();
    assert_eq!(chars.len(), 32, "{chars:?}");
    let mut lease = FontSystemLease::new("test_faces tests");
    let fs = lease.fonts();
    let faces: Vec<_> = fs.db().faces().map(|face| (face.id, face.weight)).collect();
    let mut drawn = Vec::new();
    for (id, weight) in faces {
        let Some(font) = fs.get_font(id, weight) else {
            continue;
        };
        let charmap = font.as_swash().charmap();
        drawn.extend(
            chars
                .iter()
                .filter(|&&c| charmap.map(c) != 0)
                .map(|&c| format!("{} maps U+{:04X}", font.as_swash().attributes(), u32::from(c))),
        );
    }
    assert!(drawn.is_empty(), "{drawn:?}");
}

/// Set the text of node `id`'s one span, and project it: what the update
/// changed, not discarded.
fn retext(p: &mut Projected, id: u32, text: &str) -> LayerChanges {
    let section = kid(&p.doc, ident(&p.doc, id), DocKind::Section);
    let span = kid(&p.doc, section, DocKind::Span);
    let edit = single(DocKind::Span, DocMutation::Span(SpanOp::SetText(text.into())));
    p.doc
        .apply(request(edit, vec![span], "retext"), ChangeSource::Action)
        .expect("the edit applies");
    p.sync()
}

/// **A projection's text is held like any other**: over a whole projection
/// every run, and over an update's changes the runs it wrote and no other —
/// and a refusal gives the font lock back first, so the tests beside it are
/// not failed by its poison.
///
/// Controls: `hold_layers` reading no layer turns its arm red;
/// `hold_changes` reading no journal, the edited arm; reading every run,
/// the arm of an edit beside the refused text; a refusal under the lock,
/// the lease arm.
#[test]
fn test_a_projections_text_is_held_to_the_compiled_faces() {
    let map = |first: &str| {
        serde_json::json!({"format": 1, "name": "t", "nodes": [
            {"id": 1, "position": [0, 0], "sections": [{"spans": [{"text": first}]}]},
            {"id": 2, "position": [400, 0], "sections": [{"spans": [{"text": "drawn"}]}]},
        ]})
        .to_string()
    };
    let project = |first: &str| Projected::new(load(&map(first)).expect("the map loads"));
    let layers =
        |layers: &GlyphLayers| refusal(|| hold_layers(layers, &mut FontSystemLease::new("test_faces tests")));
    let changes = |layers: &GlyphLayers, changes: &LayerChanges| {
        refusal(|| hold_changes(layers, changes, &mut FontSystemLease::new("test_faces tests")))
    };
    assert_eq!(
        layers(&project("drawn too").layers),
        None,
        "text the compiled faces draw"
    );

    let any = any_face();
    let mut p = project(UNASSIGNED);
    // An edit beside the refused text, and then one of it.
    let beside = retext(&mut p, 2, "moved on");
    let of_it = |p: &mut Projected| retext(p, 1, &format!("again {UNASSIGNED}"));
    drop(any);
    assert_eq!(
        changes(&p.layers, &beside),
        None,
        "an update that did not write the text"
    );
    let whole = layers(&p.layers).expect("the whole projection is refused");
    assert!(whole.contains("\\u{378}"), "{whole}");
    beside.discard(&mut p.layers);
    let any = any_face();
    let written = of_it(&mut p);
    drop(any);
    let why = changes(&p.layers, &written).expect("the update that wrote the text is refused");
    assert!(why.contains("again") && why.contains("\\u{378}"), "{why}");
    // Panics where the refusals poisoned the lock.
    FontSystemLease::new("test_faces tests").fonts();
}
