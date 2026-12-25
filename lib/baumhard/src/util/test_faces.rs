// SPDX-License-Identifier: MPL-2.0

//! The guard that keeps a test's text off the host's fonts (#401).
//!
//! The font system holds the compiled faces, then the host's
//! (`font::fonts`), so a glyph no compiled face holds is drawn by
//! whichever installed face holds it, and measures as that machine's: a
//! test that reads it passes on one machine and fails on the next, even
//! where both have the same fonts, since equal faces are tried in the
//! order they were loaded (`format/fonts.md` §Fallback). A glyph only a
//! compiled face outside the fallback list holds is no safer: an installed
//! face may be tried before that one. So every buffer a test shapes is held
//! to the faces that draw alike on every host, the fallback list's
//! (`font::fallback::fallback_families`) and the compiled face a span asks
//! for by name, and one that is not fails its test, naming the text, the
//! cluster and the face (TEST_CONVENTIONS §T4).
//!
//! Text is shaped under the font system's lock, which a panic under it
//! poisons for every test after. So a refusal made there is kept until the
//! lock is given back, and raised then (`RaiseRefusal`).
//!
//! It is reached from test builds alone, through `#[cfg(test)]` calls
//! after a shaping: `baumhard`'s own (`flow::shape`'s one buffer builder,
//! `font::fonts`' measurements and `font::metric_cache`) through
//! [`hold_buffer`](crate::util::test_faces::hold_buffer), and `mandala`'s,
//! whose projections shape in a `baumhard` built without `cfg(test)`,
//! through [`hold_layers`](crate::util::test_faces::hold_layers) over a
//! whole projection and [`hold_changes`](crate::util::test_faces::hold_changes)
//! over what an update wrote. A shipped build calls none of it. Not
//! `cfg(test)`-gated itself, for the reason `test_skip` is not: `mandala`
//! calls it.
//!
//! A test whose subject is any text, whatever draws it, says so with
//! [`any_face`](crate::util::test_faces::any_face): the fuzz properties,
//! which hold on every host, and a check run in a child process on the
//! compiled faces alone, whose `.notdef`s are the same everywhere. What
//! such a test asserts must hold whatever faces are installed.

use std::cell::{Cell, RefCell};
use std::sync::OnceLock;

use cosmic_text::fontdb::{FaceInfo, ID};
use cosmic_text::{Buffer, Family, FontSystem, Metrics, Shaping};
use rustc_hash::FxHashSet;

use crate::arena::NodeId;
use crate::font::fallback::fallback_families;
use crate::font::fonts::{
    compiled_face, font_system_written_here, pinned_family, regular_attrs, AppFont, FontSystemLease,
    COMPILED_FONT_ID_MAP,
};
use crate::gfx_structs::run::RunShape;
use crate::projection::{GlyphLayers, Layer, LayerChanges};

thread_local! {
    /// Whether text shaped on this thread may be drawn by any face
    /// ([`any_face`]).
    static ANY_FACE: Cell<bool> = const { Cell::new(false) };
    /// The first refusal made on this thread while it held the font
    /// system's lock, until the lock is given back ([`RaiseRefusal`]).
    static REFUSED: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// While it lives, text shaped on its thread may be drawn by any face
/// ([`any_face`]).
#[must_use = "text is held to the compiled faces again when this is dropped"]
pub struct AnyFace {
    /// What the thread allowed before.
    before: bool,
}

impl Drop for AnyFace {
    fn drop(&mut self) {
        ANY_FACE.with(|any| any.set(self.before));
    }
}

/// Let what this thread shapes be drawn by any face, installed ones
/// included, until the returned value is dropped: for a test whose
/// assertions hold whatever fonts the host has. O(1).
pub fn any_face() -> AnyFace {
    AnyFace {
        before: ANY_FACE.with(|any| any.replace(true)),
    }
}

/// Whether no font draws `c`, installed or not: U+FFFE, U+FFFF and the
/// last two code points of every other plane, noncharacters — but plane
/// 15's, which GNU Unifont's CSUR face maps, as its main face maps the
/// noncharacters U+FDD0 to U+FDEF. What a test that wants a `.notdef`
/// lays. O(1).
pub fn drawn_by_no_face(c: char) -> bool {
    let code = u32::from(c);
    code & 0xFFFE == 0xFFFE && code >> 16 != 0xF
}

/// Whether what this thread measures now is held: no face is let by
/// ([`any_face`]), and no refusal is waiting to be raised. What the
/// process-wide metric cache asks before it stores a measurement, which a
/// held test would read back unheld. O(1).
#[cfg(test)]
pub(crate) fn text_is_held() -> bool {
    !ANY_FACE.with(Cell::get) && REFUSED.with(|refused| refused.borrow().is_none())
}

/// Raises, when it is dropped, the refusal made on its thread while the
/// font system's lock was held: the last field of the lock's write guard
/// (`FontSystemWriteGuard`), so it is dropped once the lock is given back
/// and the refusal poisons nothing.
///
/// While another panic unwinds it raises nothing, since a panic out of a
/// destructor then would abort the process: that panic fails the test, and
/// the refusal is written beside its message.
///
/// Compiled into test and debug builds alone. `mandala`'s tests link a
/// `baumhard` built without `cfg(test)`, and a shipped build has none of
/// it; in a test build without debug assertions, `mandala`'s refusals are
/// raised where they are made.
#[cfg(any(test, debug_assertions))]
pub(crate) struct RaiseRefusal;

#[cfg(any(test, debug_assertions))]
impl Drop for RaiseRefusal {
    fn drop(&mut self) {
        let Some(why) = REFUSED.try_with(RefCell::take).ok().flatten() else {
            return;
        };
        if std::thread::panicking() {
            eprintln!("refused before this panic: {why}");
        } else {
            panic!("{why}");
        }
    }
}

/// Fail the test over `why`: now, or, where this thread holds the font
/// system's lock, once it is given back ([`RaiseRefusal`]). The first of
/// several is the one raised.
fn refuse(why: String) {
    if cfg!(any(test, debug_assertions)) && font_system_written_here() {
        keep_refusal(why);
    } else {
        panic!("{why}");
    }
}

/// Keep `why` for this thread's [`RaiseRefusal`] to raise, unless one is
/// kept already.
pub(crate) fn keep_refusal(why: String) {
    REFUSED.with(|refused| {
        refused.borrow_mut().get_or_insert(why);
    });
}

/// Which face draws a cluster that may be drawn otherwise on another host.
enum DrawnBy {
    /// An installed one.
    Installed(ID),
    /// A compiled one that is not in the fallback list and that the span
    /// did not ask for by name: an installed face may be tried before it.
    Unlisted(ID),
    /// None: the cluster is laid as a `.notdef`, no face of this font
    /// system holding it.
    Nothing,
}

/// A cluster that may be drawn otherwise on another host.
struct Undrawn<'b> {
    /// The line it is in.
    text: &'b str,
    /// The cluster.
    cluster: &'b str,
    /// What draws it here.
    by: DrawnBy,
}

/// The first cluster of `buffer` that may be drawn otherwise on another
/// host: one laid in a face that is neither in the
/// fallback list nor the compiled face its span asks for by name, or as
/// `.notdef` with no code point in it that no face draws
/// ([`drawn_by_no_face`]). O(glyphs).
fn first_undrawn(buffer: &Buffer) -> Option<Undrawn<'_>> {
    /// The fallback list's faces.
    static LISTED: OnceLock<FxHashSet<ID>> = OnceLock::new();
    let listed = LISTED.get_or_init(|| {
        fallback_families()
            .flat_map(|(font, _)| COMPILED_FONT_ID_MAP[font].iter().copied())
            .collect()
    });
    buffer.layout_runs().find_map(|run| {
        let asked = buffer.lines[run.line_i].attrs_list();
        run.glyphs.iter().find_map(|glyph| {
            let cluster = run.text.get(glyph.start..glyph.end).unwrap_or(run.text);
            let id = glyph.font_id;
            let pinned = |face: &FaceInfo| match asked.get_span(glyph.start).family {
                Family::Name(name) => face.families.iter().any(|(family, _)| family == name),
                _ => false,
            };
            let by = match compiled_face(id) {
                None => DrawnBy::Installed(id),
                Some(face) if !listed.contains(&id) && !pinned(face) => DrawnBy::Unlisted(id),
                _ if glyph.glyph_id == 0 && !cluster.chars().any(drawn_by_no_face) => DrawnBy::Nothing,
                _ => return None,
            };
            Some(Undrawn {
                text: run.text,
                cluster,
                by,
            })
        })
    })
}

/// What a test is failed with over `undrawn`, its face named from `fs`.
fn refusal(undrawn: &Undrawn<'_>, fs: &FontSystem) -> String {
    let Undrawn { text, cluster, by } = undrawn;
    let named = |id: &ID| {
        fs.db()
            .face(*id)
            .map_or("(unknown)", |face| face.post_script_name.as_str())
    };
    let drawn = match by {
        DrawnBy::Installed(id) => format!("is drawn by the installed face {}", named(id)),
        DrawnBy::Unlisted(id) => format!(
            "is drawn by the compiled face {}, which is not in the fallback list, so an installed one \
             may be tried before it",
            named(id)
        ),
        DrawnBy::Nothing => {
            "is drawn by no face here, and by an installed one where a host has it".to_string()
        }
    };
    format!(
        "a test's text must be drawn alike on every host: in {text:?}, {cluster:?} ({}) {drawn}. Shape \
         text the fallback list's faces hold (`font::fallback::fallback_families`), ask for the compiled \
         face by name, or, where the assertions hold whatever fonts are installed, say so with \
         `test_faces::any_face` (TEST_CONVENTIONS §T4)",
        cluster.escape_unicode()
    )
}

/// Hold `buffer`, shaped in `fs`, to the faces that draw alike on every
/// host: refuses it, naming the text and the face, where another draws a
/// cluster of it, or none does, unless this thread allows any face
/// ([`any_face`]). The test is failed now, or, where this thread holds the
/// font system's lock, once it gives it back. O(glyphs).
pub fn hold_buffer(buffer: &Buffer, fs: &FontSystem) {
    if ANY_FACE.with(Cell::get) {
        return;
    }
    if let Some(undrawn) = first_undrawn(buffer) {
        refuse(refusal(&undrawn, fs));
    }
}

/// [`hold_buffer`], of `text` shaped in `fs` with the face `font` asked
/// for by name, or none asked for: for a measurement that returns no
/// buffer, made in a `baumhard` built without `cfg(test)`, whose own checks
/// are not in it. Cost: one shaping of `text`.
pub fn hold_text(text: &str, font: Option<AppFont>, fs: &mut FontSystem) {
    if ANY_FACE.with(Cell::get) {
        return;
    }
    let mut buffer = Buffer::new(fs, Metrics::new(16.0, 20.0));
    let pin = font.and_then(|font| pinned_family(fs, font));
    buffer.set_text(text, &regular_attrs(pin.as_ref()), Shaping::Advanced, None);
    buffer.shape_until_scroll(fs, false);
    hold_buffer(&buffer, fs);
}

/// [`hold_buffer`], of every run `layers` holds, shaped with `fonts`: what
/// a whole projection wrote. O(their glyphs).
pub fn hold_layers(layers: &GlyphLayers, fonts: &mut FontSystemLease) {
    for layer in Layer::ALL {
        let tree = layers.tree(layer);
        for glyph in tree.root().descendants(tree.arena()) {
            hold_run(layers, layer, glyph, fonts);
        }
    }
}

/// [`hold_buffer`], of every run `changes` names in `layers`, shaped with
/// `fonts`: what a projection's update wrote. O(their glyphs).
pub fn hold_changes(layers: &GlyphLayers, changes: &LayerChanges, fonts: &mut FontSystemLease) {
    for layer in Layer::ALL {
        for (glyph, _) in changes.journal(layer).touched() {
            hold_run(layers, layer, glyph, fonts);
        }
    }
}

/// [`hold_buffer`], of the run at `glyph` in `layer`, if one is there.
/// Asks `fonts` for the font system only to name a face, so a held test
/// takes the lock no more often than the code it runs, and gives it back
/// before it refuses, so the test it fails poisons no other's.
fn hold_run(layers: &GlyphLayers, layer: Layer, glyph: NodeId, fonts: &mut FontSystemLease) {
    if ANY_FACE.with(Cell::get) {
        return;
    }
    let arena = layers.tree(layer).arena();
    let Some(run) = arena.get(glyph).and_then(|node| node.get().glyph_run()) else {
        return;
    };
    let buffer = match run.shaped() {
        RunShape::Box(shaped) => &shaped.buffer,
        RunShape::Path { run, .. } => &run.buffer,
    };
    if let Some(undrawn) = first_undrawn(buffer) {
        let why = refusal(&undrawn, fonts.fonts());
        fonts.unlocked(|| refuse(why));
    }
}
