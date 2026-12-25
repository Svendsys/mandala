// SPDX-License-Identifier: MPL-2.0

//! The guard that holds a test's text to the compiled faces (#401), held
//! to what it refuses and what it lets by, alike on every host: a face
//! planted beside the compiled ones stands in for an installed one.

use std::panic::{catch_unwind, AssertUnwindSafe};

use cosmic_text::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Style};

use crate::document::element::DocKind;
use crate::document::format::load;
use crate::document::mutation::ops::{DocMutation, SpanOp};
use crate::document::tests::writer_support::{request, single};
use crate::document::writer::ChangeSource;
use crate::flow::tests::support::{real_run, style, with_fonts};
use crate::font::fonts::{
    compiled_font_system, face_family_name_for_pin, font_system_poisoned, AppFont, FontSystemLease,
};
use crate::font::metric_cache::{glyph_advance, glyph_ink};
use crate::projection::tests::maps::{ident, kid};
use crate::projection::tests::support::Projected;
use crate::projection::{GlyphLayers, LayerChanges};
use crate::util::test_faces::{
    any_face, drawn_by_no_face, hold_buffer, hold_changes, hold_layers, hold_text, keep_refusal, RaiseRefusal,
};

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
    shaped_as(text, &Attrs::new().family(family), fs)
}

/// `text` shaped in `fs`, as `attrs` ask.
fn shaped_as(text: &str, attrs: &Attrs<'_>, fs: &mut FontSystem) -> Buffer {
    let mut buffer = Buffer::new(fs, Metrics::new(16.0, 20.0));
    buffer.set_text(text, attrs, Shaping::Advanced, None);
    buffer.shape_until_scroll(fs, false);
    buffer
}

/// The message `check` panics with, or `None` where it returns.
fn refusal(check: impl FnOnce()) -> Option<String> {
    catch_unwind(AssertUnwindSafe(check))
        .err()
        .map(|why| *why.downcast::<String>().expect("a formatted message"))
}

/// **Text an installed face draws is refused, though its span asks for that
/// face, by the text, the cluster and the face; text no face here draws, by
/// the text and the cluster; and text the compiled faces draw is let by**, a
/// mark, the one compiled emoji and the `.notdef` of a code point no font
/// maps included.
///
/// Controls: the guard letting by whatever face a span asks for by name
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

/// **A character only a compiled face outside the fallback list holds is
/// refused on every host**, whether that face draws it there or an
/// installed one does first: `♠`, and an italic `█`. Asked for by name, such
/// a face's text is let by, and an installed face's still is not.
///
/// Controls: the guard letting any compiled face by turns the compiled
/// faces' arms red, and the shared font system's where no installed face
/// draws these; not reading the family a span asks for, the pinned arm; and
/// letting by whatever face a span asks for,
/// `test_text_an_installed_face_draws_is_refused_by_name`.
#[test]
fn test_text_only_an_unlisted_compiled_face_draws_is_refused_on_every_host() {
    let italic = Attrs::new().style(Style::Italic);
    let mut fs = compiled_font_system();
    for (text, attrs) in [("♠", Attrs::new()), ("█", italic)] {
        let buffer = shaped_as(text, &attrs, &mut fs);
        let why = refusal(|| hold_buffer(&buffer, &fs)).expect("refused on the compiled faces alone");
        assert!(why.contains("is drawn by the compiled face African"), "{why}");
        let here = refusal(|| {
            with_fonts(|lease| {
                let buffer = shaped_as(text, &attrs, lease.fonts());
                hold_buffer(&buffer, lease.fonts());
            })
        });
        assert!(
            here.is_some_and(|why| why.contains(&format!("in {text:?}"))),
            "{text:?} is refused on this host too"
        );
    }
    let family = face_family_name_for_pin(&fs, AppFont::African).expect("a compiled family");
    let pinned = shaped("♠", Family::Name(&family), &mut fs);
    assert_eq!(refusal(|| hold_buffer(&pinned, &fs)), None, "the face asked for");
    let asked = refusal(|| hold_text("♠", Some(AppFont::African), &mut fs));
    assert_eq!(asked, None, "the face asked for, of a text measured");
    let unasked = refusal(|| hold_text("♠", None, &mut fs)).expect("a text measured in no face asked for");
    assert!(unasked.contains("African"), "{unasked}");
}

/// **A test that takes any face is let by until it gives that up, and one
/// inside another gives up only its own**; a test that panics while it
/// holds one gives it up too, so the next on its thread is held.
///
/// Controls: `any_face` not marking the thread turns the arms that hold one
/// red; its drop clearing the mark outright, the outer one's after the
/// inner's; its drop doing nothing, the two after it; its drop doing
/// nothing while a panic unwinds, the last.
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
    let why = refusal(|| {
        let _any = any_face();
        panic!("{}", "a test's own");
    });
    assert_eq!(why.as_deref(), Some("a test's own"));
    assert!(refused(), "refused again once the test that held it has panicked");
}

/// **A refusal inside a shaping fails its own test and no other**: the font
/// system's lock is held there, and a panic under it would poison it. So
/// the refusal is raised once the lock is given back, by the text's name,
/// and the next shaping on the thread is as any other. Where the test is
/// panicking already, the refusal is not raised on top, which would abort
/// the process, nor left for the next test on the thread.
///
/// Controls: a refusal raised where it is made, under the lock, turns the
/// next shaping red, and every later test of the process; one never raised,
/// the first arm; one raised while another panic unwinds aborts the
/// process; one left on the thread then turns the last shaping red.
#[test]
fn test_a_refusal_inside_a_shaping_poisons_no_lock() {
    let shape = |text: &str| with_fonts(|fs| real_run(text, &style(16.0), fs).glyphs.len());
    let why = refusal(|| {
        shape(UNASSIGNED);
    })
    .expect("the shaping is refused");
    assert!(why.contains("(\\u{378})"), "by name: {why}");
    assert!(!font_system_poisoned(), "the lock was given back first");
    assert_eq!(shape("next"), 4);

    let why = refusal(|| {
        let _raise = RaiseRefusal;
        keep_refusal("a refusal".to_string());
        panic!("{}", "a test's own");
    });
    assert_eq!(
        why.as_deref(),
        Some("a test's own"),
        "the panic under way fails the test"
    );
    assert_eq!(shape("next"), 4, "and no refusal is left behind it");
}

/// **What is measured under [`any_face`], and what is refused, is not
/// stored in the process-wide metric cache**, where a held test would read
/// it back with no shaping to refuse.
///
/// Controls: the cache storing whatever is held turns the first reads red;
/// storing under a waiting refusal, the second.
#[test]
fn test_the_metric_cache_keeps_nothing_measured_unheld() {
    /// A size no other test measures at, so no measurement is cached yet.
    const SIZE: f32 = 401.25;
    let advance: fn() = || {
        glyph_advance(None, SIZE, UNASSIGNED);
    };
    let ink: fn() = || {
        glyph_ink(None, SIZE, UNASSIGNED);
    };
    for (what, measure) in [("advance", advance), ("ink", ink)] {
        {
            let _any = any_face();
            measure();
        }
        for read in ["first", "second"] {
            let why = refusal(measure).unwrap_or_else(|| panic!("{what}: the {read} held read is refused"));
            assert!(why.contains("(\\u{378})"), "{what}: {why}");
        }
    }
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
/// and a refusal is raised once the lease gives the font lock back, so the
/// tests beside it are not failed by its poison.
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
