// SPDX-License-Identifier: MPL-2.0

//! The guard that keeps a test's text off the host's fonts (#401).
//!
//! The font system holds the compiled faces, then the host's
//! (`font::fonts`), so a glyph no compiled face holds is drawn by
//! whichever installed face holds it, and measures as that machine's: a
//! test that reads it passes on one machine and fails on the next, even
//! where both have the same fonts, since equal faces are tried in the
//! order they were loaded (`format/fonts.md` §Fallback). So every buffer a test shapes is held to the compiled faces,
//! and one that is not fails the test where it shapes, naming the text,
//! the cluster and the face (TEST_CONVENTIONS §T4).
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

use std::cell::Cell;
use std::sync::OnceLock;

use cosmic_text::fontdb::ID;
use cosmic_text::{Buffer, FontSystem};
use rustc_hash::FxHashSet;

use crate::arena::NodeId;
use crate::font::fonts::{FontSystemLease, COMPILED_FONT_ID_MAP};
use crate::gfx_structs::run::RunShape;
use crate::projection::{GlyphLayers, Layer, LayerChanges};

thread_local! {
    /// Whether text shaped on this thread may be drawn by any face
    /// ([`any_face`]).
    static ANY_FACE: Cell<bool> = const { Cell::new(false) };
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

/// A cluster the compiled faces do not draw.
struct Undrawn<'b> {
    /// The line it is in.
    text: &'b str,
    /// The cluster.
    cluster: &'b str,
    /// The host face that draws it, or `None` where it is laid as a
    /// compiled face's `.notdef`, no face of this font system holding it.
    host: Option<ID>,
}

/// The first cluster of `buffer` a compiled face does not draw: one laid
/// in a host face, or as `.notdef` with no code point in it that no face
/// draws ([`drawn_by_no_face`]). O(glyphs).
fn first_undrawn(buffer: &Buffer) -> Option<Undrawn<'_>> {
    static COMPILED: OnceLock<FxHashSet<ID>> = OnceLock::new();
    let compiled = COMPILED.get_or_init(|| COMPILED_FONT_ID_MAP.values().flatten().copied().collect());
    buffer.layout_runs().find_map(|run| {
        run.glyphs.iter().find_map(|glyph| {
            let cluster = run.text.get(glyph.start..glyph.end).unwrap_or(run.text);
            let host = (!compiled.contains(&glyph.font_id)).then_some(glyph.font_id);
            let undrawn = host.is_some() || (glyph.glyph_id == 0 && !cluster.chars().any(drawn_by_no_face));
            undrawn.then_some(Undrawn {
                text: run.text,
                cluster,
                host,
            })
        })
    })
}

/// What a test is failed with over `undrawn`, its face named from `fs`.
fn refusal(undrawn: &Undrawn<'_>, fs: &FontSystem) -> String {
    let Undrawn { text, cluster, host } = undrawn;
    let drawn = match host {
        Some(id) => format!(
            "is drawn by the installed face {}",
            fs.db()
                .face(*id)
                .map_or("(unknown)", |face| face.post_script_name.as_str())
        ),
        None => "is drawn by no face here, and by an installed one where a host has it".to_string(),
    };
    format!(
        "a test's text must be drawn by the compiled faces: in {text:?}, {cluster:?} ({}) {drawn}. Shape \
         text the compiled faces hold, or, where the assertions hold whatever fonts are installed, say so \
         with `test_faces::any_face` (TEST_CONVENTIONS §T4)",
        cluster.escape_unicode()
    )
}

/// Hold `buffer`, shaped in `fs`, to the compiled faces: panics, naming
/// the text and the face, where a host face draws a cluster of it, or
/// none does, unless this thread allows any face ([`any_face`]).
/// O(glyphs).
pub fn hold_buffer(buffer: &Buffer, fs: &FontSystem) {
    if ANY_FACE.with(Cell::get) {
        return;
    }
    if let Some(undrawn) = first_undrawn(buffer) {
        panic!("{}", refusal(&undrawn, fs));
    }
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
/// before it panics, so the test it fails poisons no other's.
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
        fonts.unlocked(|| panic!("{why}"));
    }
}
