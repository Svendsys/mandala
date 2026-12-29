// SPDX-License-Identifier: MPL-2.0

//! Compiled-in font table, shared `FontSystem`, and cosmic-text
//! editor factories. The `AppFont` enum + `FONT_DATA` array are
//! emitted by `build.rs` at crate-compile time so the binary carries
//! every font it might need without touching the filesystem at run
//! time.

use std::cell::Cell;
use std::marker::PhantomData;
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, ThreadId};
use std::time::Duration;

use cosmic_text::fontdb::Source;
use cosmic_text::fontdb::ID;
use cosmic_text::FontSystem;
use cosmic_text::{
    Attrs, Buffer, CacheKey, CacheKeyFlags, Command as OutlineCommand, Family, Metrics, Shaping, SwashCache,
};
use glam::Vec2;
use lazy_static::lazy_static;
use log::debug;
use parking_lot::{RecursiveRwLock, RecursiveRwLockReadGuard, RecursiveRwLockWriteGuard};
use rustc_hash::FxHashMap;
use tinyvec::TinyVec;

use crate::font::fallback;
#[cfg(not(target_arch = "wasm32"))]
use crate::font::host_faces::HeldFaces;
#[cfg(not(target_arch = "wasm32"))]
pub use crate::font::host_faces::HostScan;

// Serde derives are used by the generated AppFont enum below.
use serde::{Deserialize, Serialize};
// Build-time generated: defines `AppFont` and `FONT_DATA`. The
// naming and ordering rules the generator follows live in
// `crate::font::name_rules`, which `build.rs` shares by `include!`.
include!(concat!(env!("OUT_DIR"), "/generated_fonts_data.rs"));

fn load_font_sources() -> FxHashMap<AppFont, Source> {
    let mut map = FxHashMap::default();
    for a in FONT_DATA {
        map.insert(a.0, Source::Binary(Arc::new(a.1)));
    }
    map
}

/// The font system [`FONT_SYSTEM`] holds, built complete before it is put
/// in the lock (#323): a copy of the [`compiled`] database — every
/// compiled-in face, each static [`fallback::fallback_families`] face at
/// every weight ([`fallback::register_every_weight`], #297) — and on
/// native, after them, the host's installed faces, less any that bears a
/// compiled family's name ([`shadows_a_compiled_family`], ruling R30.1).
/// The copy keeps the compiled faces' ids, so [`COMPILED_FONT_ID_MAP`]
/// names them in this font system too.
///
/// So the set of faces anything is shaped with is the same from the first
/// shaping on, whoever takes the lock first and whatever it shapes. And
/// the faces a map's text is drawn in do not depend on the host where a
/// face the span names, or a listed fallback face, holds it (#228): text
/// that names no family asks for the default face by name, every generic
/// family naming it; the fallback list names compiled faces alone, each
/// met at the span's own weight; and no host face can answer for a
/// compiled family's name. Past the list, in cosmic-text's last pass, a
/// host face can come first — an emoji face always, one nearer the span's
/// weight or slant — and only among faces equal in all of those does a
/// compiled face come before a host's, and the host's by the ranks
/// `font::host_faces` reads from the faces themselves (#402,
/// `format/fonts.md` "Fallback"). The host's faces draw what no compiled
/// face holds, and the installed families a map names (#329). The browser
/// has no host faces. Until #228 the native build began from cosmic-text's
/// `FontSystem::new`, which loaded the host's fonts first and named no
/// compiled face for the generic families, so text that pinned no family was
/// drawn in whatever the machine had installed.
///
/// Reading a map does not build it (#329): the loader, the saver and the
/// name checks read the compiled faces' names alone ([`compiled`]), so
/// only what shapes text, or asks which installed families this machine
/// has, pays for the host's font scan.
///
/// It takes no lock: the value is not yet in one. Cost: one copy of the
/// compiled database, the host's font scan on native ([`scan_host`]) and
/// one insert per face it found, and [`fallback::new_font_system`].
fn complete_font_system() -> FontSystem {
    let compiled = compiled();
    #[cfg_attr(target_arch = "wasm32", allow(unused_mut))]
    let mut db = compiled.db.clone();
    // The host's faces, less those that shadow a compiled one (#228). The
    // browser has none to load.
    #[cfg(not(target_arch = "wasm32"))]
    let ranks = {
        let taken = HELD_FACES.lock().take(scan_host(), &mut db);
        BUILD_SCANS.store(HOST_SCANS.load(Ordering::Acquire), Ordering::Release);
        taken.ranks
    };
    #[cfg_attr(target_arch = "wasm32", allow(unused_mut))]
    let mut font_system = fallback::new_font_system(db);
    #[cfg(not(target_arch = "wasm32"))]
    font_system.set_face_ranks(ranks);
    FACE_SET_GENERATION.fetch_add(1, Ordering::Release);
    font_system
}

/// [`HOST_SCANS`] as the scan that built [`FONT_SYSTEM`] left it; `0`
/// until it is built, and on wasm32, which scans nothing. While
/// [`HOST_SCANS`] still equals it, the build's scan is the latest one this
/// process made ([`host_scanned_since_build`]).
static BUILD_SCANS: AtomicU64 = AtomicU64::new(0);

/// Whether this process has scanned the host's installed fonts since the
/// scan that built the font system — `false` while the build's scan is
/// the latest, and before the font system is built. What lets the first
/// open at launch skip a rescan the build has just made
/// (`rescan_installed_at_launch`). Reads no lock. Cost: two atomic
/// loads.
pub fn host_scanned_since_build() -> bool {
    HOST_SCANS.load(Ordering::Acquire) != BUILD_SCANS.load(Ordering::Acquire)
}

/// How many times this process has scanned the host's installed fonts
/// ([`scan_host`]): once when [`FONT_SYSTEM`] is built on native, and once
/// per rescan that looked ([`rescan_host`], and a [`rescan_installed`]
/// that had a family to look for). Never on wasm32.
static HOST_SCANS: AtomicU64 = AtomicU64::new(0);

/// How many times this process has scanned the host's installed fonts:
/// what a caller that must not pay for the scan — reading a map, saving
/// one, checking a family name — holds to `0` (#329). Reads no lock.
/// Cost: one atomic load.
pub fn host_scans() -> u64 {
    HOST_SCANS.load(Ordering::Acquire)
}

/// The host's installed faces, as fontconfig (on Linux) or the platform's
/// font directories list them, less those that shadow a compiled family;
/// counted in `HOST_SCANS`. A font replaced while they are read is read
/// again (`font::host_faces`). Takes no lock. Cost: one read of every
/// installed font's tables, and `HostScan::of`.
#[cfg(not(target_arch = "wasm32"))]
pub fn scan_host() -> HostScan {
    let number = HOST_SCANS.fetch_add(1, Ordering::AcqRel) + 1;
    let since = std::time::SystemTime::now();
    let mut host = cosmic_text::fontdb::Database::new();
    host.load_system_fonts();
    HostScan::of(number, &host, since, |path| std::fs::read(path).ok())
}

/// The host faces [`FONT_SYSTEM`] holds. Taken after the font system's
/// lock where both are, and alone only to read it, so the two cannot
/// deadlock.
#[cfg(not(target_arch = "wasm32"))]
static HELD_FACES: parking_lot::Mutex<HeldFaces> = parking_lot::Mutex::new(HeldFaces::new());

/// A font system of the compiled faces alone, built as [`FONT_SYSTEM`]'s
/// is but with no host face: what the browser has, and a host with no
/// fonts installed. Its compiled faces' ids are the font system's own,
/// since both start from the one [`compiled`] database. A test's, so a
/// shaping that falls past every compiled face meets no host face
/// (#333).
#[cfg(test)]
pub(crate) fn compiled_font_system() -> FontSystem {
    fallback::new_font_system(compiled().db.clone())
}

/// The compiled faces, parsed once: their database, each face's ids, and
/// the family names a map can name them by.
struct Compiled {
    /// Every compiled-in face, each static fallback face at every weight.
    db: cosmic_text::fontdb::Database,
    /// Each compiled face's ids in [`Self::db`].
    ids: FxHashMap<AppFont, TinyVec<[ID; 8]>>,
    /// Every family name a compiled face bears, each once, with the first
    /// `AppFont` (in the database's order) whose face bears it; sorted by
    /// name.
    families: Vec<(String, AppFont)>,
}

/// [`Compiled`], built on first use from `FONT_DATA` alone: no host scan
/// and no lock, so the loader and the saver read family names without
/// building [`FONT_SYSTEM`] (#329).
static COMPILED: OnceLock<Compiled> = OnceLock::new();

/// The compiled faces ([`COMPILED`]), parsed on first use. Cost, once:
/// [`compiled_database`], and one walk over every face's names
/// ([`compiled_family_index`]).
fn compiled() -> &'static Compiled {
    COMPILED.get_or_init(|| {
        let (db, ids) = compiled_database();
        let families = compiled_family_index(&db, &ids);
        Compiled { db, ids, families }
    })
}

/// The compiled face `id` names in the font system, or `None` where `id`
/// is an installed face's: the font system starts from the compiled
/// faces' database, so they keep their ids in it. Cost: one lookup.
pub(crate) fn compiled_face(id: ID) -> Option<&'static cosmic_text::fontdb::FaceInfo> {
    compiled().db.face(id)
}

/// Every family name a compiled face bears, each once, attributed to the
/// first `AppFont` whose face bears it, walking `db` in its order; sorted
/// by name. It walks `db`'s faces rather than one id per `AppFont`, so
/// that a source holding several faces contributes each one's names, and
/// a face whose first family is a localized name is found under its
/// English one too: Noto Sans Devanagari is listed under both. A face
/// with no family name is skipped with a warning. Cost: one walk over
/// every face's names, and one sort.
fn compiled_family_index(
    db: &cosmic_text::fontdb::Database,
    ids: &FxHashMap<AppFont, TinyVec<[ID; 8]>>,
) -> Vec<(String, AppFont)> {
    let mut id_to_app_font: FxHashMap<ID, AppFont> =
        FxHashMap::with_capacity_and_hasher(ids.len(), Default::default());
    for (app_font, ids) in ids.iter() {
        for id in ids.iter() {
            id_to_app_font.insert(*id, *app_font);
        }
    }
    let mut seen: rustc_hash::FxHashSet<&str> = rustc_hash::FxHashSet::default();
    let mut out: Vec<(String, AppFont)> = Vec::new();
    for face in db.faces() {
        let Some(app_font) = id_to_app_font.get(&face.id).copied() else {
            continue;
        };
        if face.families.is_empty() {
            log::warn!(
                "fonts: compiled face {} has no family names; skipping",
                face.post_script_name
            );
            continue;
        }
        for (family, _lang) in face.families.iter() {
            if !family.is_empty() && seen.insert(family.as_str()) {
                out.push((family.clone(), app_font));
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// A database of every compiled-in face, each static
/// [`fallback::fallback_families`] face at every weight
/// ([`fallback::register_every_weight`], #297), and each compiled face's
/// ids. Cost: one `load_font_source` call per entry in [`FONT_SOURCES`],
/// and eight database inserts per static fallback face.
fn compiled_database() -> (
    cosmic_text::fontdb::Database,
    FxHashMap<AppFont, TinyVec<[ID; 8]>>,
) {
    let mut db = cosmic_text::fontdb::Database::new();
    let mut compiled_font_id_map = FxHashMap::default();
    // In `FONT_DATA`'s order, which the build sorts, rather than
    // `FONT_SOURCES`' hash order, which hashes the enum's discriminant at
    // the target's pointer width: so the faces are numbered alike on
    // every target, and cosmic-text, which breaks ties between the faces
    // no fallback list names by that number, meets them alike.
    for (font, _) in FONT_DATA {
        let Some(source) = FONT_SOURCES.get(&font) else {
            continue;
        };
        let font_id = db.load_font_source(source.clone());
        debug!("loaded font {font:?}");
        compiled_font_id_map.insert(font, font_id);
    }
    // Each static fallback face at every weight a span can ask for (#297);
    // a variable one is matched across its axis already.
    for (font, _) in fallback::fallback_families() {
        if let Some(ids) = compiled_font_id_map.get_mut(font) {
            let variable = ids
                .first()
                .is_some_and(|id| db.with_face_data(*id, fallback::weight_axis).flatten().is_some());
            if !variable {
                fallback::register_every_weight(&mut db, ids);
            }
        }
    }
    (db, compiled_font_id_map)
}

/// Whether the host face `face` bears a compiled family's name, and so is
/// kept out of the font system (ruling R30.1 on #278): no scan of the host
/// ([`scan_host`]) reports it, the build's or a rescan's.
///
/// cosmic-text resolves a family by name, and fontdb's query picks the
/// best weight and slant among every face of that name: a host's Inter
/// Variable Italic would take every italic span of default text from the
/// compiled upright face, and a host's Galatia SIL at a weight the
/// compiled one lacks would take a span pinned to it. With them kept out,
/// the default face and every pin name the compiled faces on every
/// machine. The host's other families join. Cost: one binary search of
/// the compiled families per name the face bears.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn shadows_a_compiled_family(face: &cosmic_text::fontdb::FaceInfo) -> bool {
    face.families
        .iter()
        .any(|(name, _)| app_font_by_family(name).is_some())
}

/// How many times the font system's set of faces has been changed: once,
/// when the font system is built ([`complete_font_system`]), before
/// anything can shape with it, and once per rescan that added or removed
/// a face, or could read one again ([`adopt_scan`], #329, #402). A cache of
/// shapings records it and lets its entries go when it moves
/// (`projection::shapes`, #304), since a shaping depends on the faces
/// installed as well as on its text and style.
static FACE_SET_GENERATION: AtomicU64 = AtomicU64::new(0);

/// The font system's face-set generation (`FACE_SET_GENERATION`). Reads
/// no lock. Cost: one atomic load.
pub fn face_set_generation() -> u64 {
    FACE_SET_GENERATION.load(Ordering::Acquire)
}

lazy_static! {
    /// `AppFont → fontdb::Source` map built once from the compiled-in
    /// `FONT_DATA` byte arrays.
    pub static ref FONT_SOURCES: FxHashMap<AppFont, Source> = load_font_sources();
    /// Global cosmic-text `FontSystem`. Every cosmic-text operation
    /// (shaping, layout, measurement) goes through this single
    /// lock-guarded instance. A `RecursiveRwLock` — parking_lot's
    /// reader-biased lock — because every read is taken recursively;
    /// see [`acquire_font_system_read`].
    ///
    /// **Private on purpose.** The only ways to take the lock are
    /// [`acquire_font_system_write`], [`try_acquire_font_system_write`]
    /// and [`acquire_font_system_read`], because those are the ones
    /// that record who holds it: a bare `FONT_SYSTEM.write()` would
    /// hold the lock invisibly, and a same-thread re-acquire under it
    /// could no longer be told from ordinary contention.
    ///
    /// Built complete by [`complete_font_system`] — the compiled faces,
    /// then on native the host's (#228), the default face named for every
    /// generic family, one fallback list on every target (#297) — before
    /// it is put in the lock, so the first acquire, by anyone, already
    /// holds the faces every later one does (#323). Only a rescan changes
    /// them afterwards ([`adopt_scan`]), to the host's as they now are
    /// (#329, #402).
    static ref FONT_SYSTEM: RecursiveRwLock<FontSystem> = RecursiveRwLock::new(complete_font_system());
    /// `AppFont → fontdb face IDs` map of the compiled faces, the same in
    /// [`FONT_SYSTEM`] as in the [`compiled`] database it starts from.
    /// Reading it parses the compiled faces if nothing has yet; it builds
    /// no font system, scans no host font and takes no lock. Read-only.
    pub static ref COMPILED_FONT_ID_MAP: FxHashMap<AppFont, TinyVec<[ID; 8]>> = compiled().ids.clone();
}

/// Warm up the font state now rather than at its first use: parse the
/// compiled faces, build the font system (`complete_font_system`, the
/// host's font scan included on native), and the `FAMILY_INDEX` that
/// [`loaded_families`] reads. **Warm-up only** (#323): what anything is
/// shaped with does not depend on whether, or when, this ran, since the
/// font system is built complete whoever reaches it first. The app calls
/// it at startup so the build's cost is paid there, not in a first frame.
/// It also builds `FAMILY_INDEX` before anything could hold the write
/// guard: that build takes the read guard, so a caller holding
/// `FONT_SYSTEM.write()` that asked for it would otherwise re-enter the
/// lock. A text tool that only reads maps never calls it, and never pays
/// for the host's scan (#329).
pub fn init() {
    ensure_warm();
}

/// Floor for any font metric handed to the text shaper, in points.
///
/// Zero is the value that kills the process: cosmic-text's
/// `Buffer::new` asserts `line_height != 0.0`, and an assert inside
/// the scene build is an abort, not a frame to degrade. A merely
/// *tiny* metric is its own denial of service — the border fill
/// fitter divides a node's width by the glyph advance, so a
/// sub-point size asks for hundreds of millions of glyphs in one
/// string. Half a point is already invisible at any zoom the camera
/// reaches, so nothing authorable lives below it.
///
/// Lives here, beside the shaper that enforces it, because every path
/// to a shaped size — the projection's flows (`flow::shape`,
/// `flow::place`) and the mutation path (`GlyphArea`'s scale setters)
/// — has to agree on one number.
pub const MIN_FONT_SIZE_PT: f32 = 0.5;

/// Ceiling for any font metric handed to the text shaper, in points.
/// Generous enough for a glyph used as a full-screen design element
/// (the canonical fixture's largest run is 74pt) and small enough
/// that one rasterized glyph cannot exhaust the atlas.
pub const MAX_FONT_SIZE_PT: f32 = 4096.0;

/// Force an authored font metric into
/// [`MIN_FONT_SIZE_PT`]..=[`MAX_FONT_SIZE_PT`].
///
/// The two non-finite cases are deliberately *not* treated alike.
/// An infinity carries an intent the bounds can honor — "as large
/// as possible" clamps to the ceiling, and `f32::clamp` already
/// does that correctly. `NaN` carries none, and `f32::clamp`
/// propagates it rather than rejecting it, so it would reach the
/// shaper as a metric that makes every downstream comparison false.
/// That is the one case that falls back to `fallback`, which
/// callers pass as the metric already in place.
///
/// Cost: O(1).
pub fn clamp_font_metric(value: f32, fallback: f32) -> f32 {
    if value.is_nan() {
        return fallback;
    }
    value.clamp(MIN_FONT_SIZE_PT, MAX_FONT_SIZE_PT)
}

/// Clamp a screen-space font size into the window `[min, max]`,
/// tolerating a window the document got backwards.
///
/// **`f32::clamp` panics when its bounds cross**, and the size
/// cascades hand it a `min` and a `max` that need not come from the
/// same place: a label may set only its minimum and inherit the
/// maximum from its path, a portal end from its defaults. Checking
/// each struct's own pair at load therefore cannot see every window
/// the cascade can build — the two halves are individually valid and
/// jointly inverted.
///
/// So the ordering is enforced where the window is actually used.
/// An inverted pair is read as the window the author described
/// rather than a crash, both bounds are pulled into the shaper's
/// domain first, and a `NaN` size takes the floor instead of
/// propagating.
///
/// Cost: O(1).
pub fn clamp_to_font_window(value: f32, min: f32, max: f32) -> f32 {
    let min = clamp_font_metric(min, MIN_FONT_SIZE_PT);
    let max = clamp_font_metric(max, MAX_FONT_SIZE_PT);
    let (low, high) = if min <= max { (min, max) } else { (max, min) };
    if value.is_nan() {
        return low;
    }
    value.clamp(low, high)
}

/// Force the font lazy-statics a `FONT_SYSTEM` write acquire depends
/// on to build **now** — the font system itself, and `FAMILY_INDEX`
/// (via [`loaded_families`], which takes the read guard).
/// Library-callable counterpart to the app-only [`init`]: a caller that
/// is about to hold the write guard and will reach [`loaded_families`]
/// under it calls this **first**, so the lazy build doesn't re-enter the
/// same-thread lock. Idempotent — a no-op once warm. §B5.
pub(crate) fn ensure_warm() {
    lazy_static::initialize(&FONT_SYSTEM);
    let _ = loaded_families();
}

/// Where a family the font system holds comes from.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FamilySource {
    /// Compiled in, as this `AppFont`: a family every target draws alike.
    Compiled(AppFont),
    /// Installed on this machine (native only): a map may name it, and
    /// another machine may lack it (#329).
    Installed,
}

/// A family name the font system holds, and where its faces come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadedFamily {
    /// The family name, as the face's name table spells it.
    pub name: String,
    /// Compiled in, or installed on this machine.
    pub source: FamilySource,
}

/// Every family the font system holds, sorted by name: built on first
/// access by [`loaded_families`], and replaced by a rescan that changed
/// the faces (`adopt_scan`). The one order the two locks are taken in is the
/// font system's, then this: `adopt_scan` publishes the new index while
/// it still holds the write guard over the faces it indexes, so no
/// reader sees the faces, or the generation that says they moved, with
/// the old index. Nothing takes the font system's lock while holding this
/// one ([`loaded_families`] releases it before reading the faces), so
/// the order cannot deadlock.
static FAMILY_INDEX: parking_lot::Mutex<Option<Arc<[LoadedFamily]>>> = parking_lot::Mutex::new(None);

/// Every family name a face in `db` bears, each once, attributed to the
/// compiled face that bears it — no host face bears a compiled family's
/// name (`shadows_a_compiled_family`) — or to [`FamilySource::Installed`];
/// sorted by name. A face with no family name is skipped with a warning,
/// a localized alias kept beside the English one (as
/// [`compiled_family_index`] does). Cost: one walk over every face's
/// names, and one sort.
fn build_family_index(db: &cosmic_text::fontdb::Database) -> Arc<[LoadedFamily]> {
    let compiled = compiled();
    let mut id_to_app_font: FxHashMap<ID, AppFont> =
        FxHashMap::with_capacity_and_hasher(compiled.ids.len(), Default::default());
    for (app_font, ids) in compiled.ids.iter() {
        for id in ids.iter() {
            id_to_app_font.insert(*id, *app_font);
        }
    }
    let mut seen: rustc_hash::FxHashSet<&str> = rustc_hash::FxHashSet::default();
    let mut out: Vec<LoadedFamily> = Vec::new();
    for face in db.faces() {
        if face.families.is_empty() {
            log::warn!(
                "fonts: face {} has no family names; skipping",
                face.post_script_name
            );
            continue;
        }
        let source = id_to_app_font
            .get(&face.id)
            .map_or(FamilySource::Installed, |font| FamilySource::Compiled(*font));
        for (family, _lang) in face.families.iter() {
            if !family.is_empty() && seen.insert(family.as_str()) {
                out.push(LoadedFamily {
                    name: family.clone(),
                    source,
                });
            }
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out.into()
}

/// Every family the font system holds, sorted by name, each marked
/// compiled or installed: what `font list`, the console's completion and
/// IPC's `query.fonts` offer. On native it includes the host's installed
/// families, so it builds the font system — the host's font scan — if
/// nothing has yet; the browser lists the compiled families alone.
///
/// Cost: one lock and one reference count for the cached index; on first
/// call, one walk over every face under the font system's read lock.
pub fn loaded_families() -> Arc<[LoadedFamily]> {
    if let Some(index) = FAMILY_INDEX.lock().as_ref() {
        return index.clone();
    }
    let built = build_family_index(acquire_font_system_read("loaded_families").db());
    FAMILY_INDEX.lock().get_or_insert(built).clone()
}

/// The names of [`loaded_families`], owned: for the callers that keep a
/// list. Allocates one `String` per family.
pub fn list_loaded_families() -> Vec<String> {
    loaded_families()
        .iter()
        .map(|family| family.name.clone())
        .collect()
}

/// Whether this machine has `name` installed, as an installed family the
/// font system holds: what tells a missing family from a present one
/// (#329). Always `false` in the browser, which reads no installed font,
/// and for a compiled family's name.
///
/// Cost: [`loaded_families`] and a binary search of it.
pub fn installed_family_loaded(name: &str) -> bool {
    let families = loaded_families();
    families
        .binary_search_by(|family| family.name.as_str().cmp(name))
        .is_ok_and(|at| families[at].source == FamilySource::Installed)
}

/// Every family name a compiled face bears, sorted, with its `AppFont`:
/// the families a map can name on every target. Builds no font system,
/// scans no host font and takes no lock (#329).
///
/// Cost: O(1) once the compiled faces are parsed.
pub fn compiled_families() -> &'static [(String, AppFont)] {
    &compiled().families
}

/// The compiled face `name` names, exactly (case-sensitive), among every
/// family name a compiled face bears; `None` for any other name — an
/// installed family's among them. Builds no font system, scans no host
/// font and takes no lock, so a map's names are read without the host's
/// scan (#329).
///
/// Cost: a binary search of the compiled families.
pub fn app_font_by_family(name: &str) -> Option<AppFont> {
    let families = compiled_families();
    families
        .binary_search_by(|(family, _)| family.as_str().cmp(name))
        .ok()
        .map(|at| families[at].1)
}

/// Whether a compiled face of the family `name` maps every character of
/// `text` to a glyph of its own — whitespace aside, which any face may
/// leave to another — read from the face's own character map. `false`
/// for a name no compiled face bears, an installed family's among them.
/// What decides whether a row that names a family can be drawn in that
/// family's face: a symbol face whose character map lacks the letters of
/// its own name would draw it as `.notdef` boxes.
///
/// Builds no font system and takes no lock: it reads the compiled faces'
/// data. Cost: one character-map parse per face of the
/// family, and one lookup per character of `text`.
pub fn compiled_family_maps(name: &str, text: &str) -> bool {
    use cosmic_text::skrifa::{FontRef as SkrifaFont, MetadataProvider};
    let Some(font) = app_font_by_family(name) else {
        return false;
    };
    let compiled = compiled();
    let Some(ids) = compiled.ids.get(&font) else {
        return false;
    };
    ids.iter().any(|id| {
        compiled
            .db
            .with_face_data(*id, |data, index| {
                let Ok(face) = SkrifaFont::from_index(data, index) else {
                    return false;
                };
                let charmap = face.charmap();
                text.chars()
                    .filter(|c| !c.is_whitespace())
                    .all(|c| charmap.map(c).is_some_and(|glyph| glyph.to_u32() != 0))
            })
            .unwrap_or(false)
    })
}

/// The family name a map stores for the compiled face `app_font`: the
/// first, by name, of the names its face bears, so a face that bears
/// several (a localized one, say) is written under one of them. `None`
/// for [`AppFont::Any`], which names no face. Used wherever a resolved
/// `AppFont` goes back to its name, such as the format's writer. Builds
/// no font system and takes no lock.
///
/// Costs: a scan of the compiled families (about 50). No allocation; the
/// `&'static str` borrows from the compiled faces' index, which lives for
/// the process.
pub fn family_name_of(app_font: AppFont) -> Option<&'static str> {
    compiled_families()
        .iter()
        .find(|(_, family_app_font)| *family_app_font == app_font)
        .map(|(name, _)| name.as_str())
}

/// Look the host up again and bring the font system to what it finds:
/// after it, the font system holds the faces, and breaks ties between them
/// in the order, that a launch would now give it (#402). What `font rescan`
/// does, so a font installed after this process started is drawn, and one
/// uninstalled is not, without a restart (#329). [`scan_host`], then
/// [`adopt_scan`], whose answer it returns. The browser reads no installed
/// font, and has no rescan.
#[cfg(not(target_arch = "wasm32"))]
pub fn rescan_host() -> Vec<String> {
    adopt_scan(scan_host())
}

/// [`rescan_host`], if the font system lacks an installed family among
/// `names`: what opening a map does with the families it names. No scan
/// runs, and nothing changes, when it lacks none.
///
/// Cost: [`loaded_families`]; when a name is missing, [`rescan_host`].
#[cfg(not(target_arch = "wasm32"))]
pub fn rescan_installed<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let missing = names
        .into_iter()
        .any(|name| app_font_by_family(name).is_none() && !installed_family_loaded(name));
    if missing {
        rescan_host()
    } else {
        Vec::new()
    }
}

/// [`rescan_installed`] for the first open at launch: none when the scan
/// that built the font system is the latest this process made
/// ([`host_scanned_since_build`]), since a rescan milliseconds after it
/// can find only a font installed in between — two scans of every
/// installed font's tables where one suffices. Only the launch path
/// calls it: an open later in the session rescans, since a font may have
/// been installed since. Builds the font system if nothing has.
///
/// Cost: [`loaded_families`] while the build's scan is the latest, else
/// [`rescan_installed`] too.
#[cfg(not(target_arch = "wasm32"))]
pub fn rescan_installed_at_launch<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let _ = loaded_families();
    if !host_scanned_since_build() {
        return Vec::new();
    }
    rescan_installed(names)
}

/// The second half of [`rescan_host`]: make the host faces the font system
/// holds the ones `scan` found, and return every family name a face added
/// or removed bears, sorted — empty when nothing changed.
///
/// A face installed since is added; one uninstalled since is removed, and
/// its text is drawn in what a launch without it would; a file with another
/// in its place is both. A face still there keeps its id, so text laid in it
/// stands. What was drawn in a family whose faces changed, or in a face
/// cosmic-text tried last, may now be drawn in another: a projection is
/// told with [`Projector::update_faces`](crate::projection::Projector::update_faces).
/// Nothing the crate keeps outlives a removed face under its id: the font
/// system lets its fonts go, and the glyph caches start again as the
/// generation moves.
///
/// A face held all along whose file could not be read when the font system
/// wanted it, and can be now — its directory was moved away and back, or its
/// volume was not mounted — counts as changed too: a launch now would read
/// it. One that still cannot be read does not.
///
/// When `scan` found the faces held, or a later scan was adopted before it,
/// and no face can be read again, it changes nothing: the face-set
/// generation and the family index stay as they are. Otherwise the new index
/// is published, and the generation moved, before the lock is released
/// (`FAMILY_INDEX`).
///
/// Cost: one walk over the faces found, and the font system's read lock;
/// when they differ from those held, its write lock for one insert or
/// removal per face that differs and one walk to rebuild the family index;
/// and that lock for one read per face that could not be read, where there
/// is one.
#[cfg(not(target_arch = "wasm32"))]
pub fn adopt_scan(mut scan: HostScan) -> Vec<String> {
    let taken = HELD_FACES.lock().has_taken(&mut scan);
    if taken && !acquire_font_system_read("rescan_host").has_unread_faces() {
        return Vec::new();
    }
    let mut font_system = acquire_font_system_write("rescan_host");
    // Asked again under the lock: another rescan may have come between.
    let mut held = HELD_FACES.lock();
    let mut families = std::collections::BTreeSet::new();
    if !held.has_taken(&mut scan) {
        let taken = held.take(scan, font_system.db_mut());
        font_system.set_face_ranks(taken.ranks);
        families.extend(taken.families);
    }
    for id in font_system.read_faces_again() {
        if let Some(face) = font_system.db().face(id) {
            families.extend(face.families.iter().map(|(name, _)| name.clone()));
        }
    }
    if families.is_empty() {
        return Vec::new();
    }
    let index = build_family_index(font_system.db());
    *FAMILY_INDEX.lock() = Some(index);
    FACE_SET_GENERATION.fetch_add(1, Ordering::Release);
    families.into_iter().collect()
}

/// Live fontdb lookup: return the face-canonical family name
/// for `app_font` by consulting the font_system database
/// directly. Returns the **first** family alias the face
/// declares (`face.families.first()`), which is what cosmic-text
/// expects when `Attrs::new().family(Family::Name(...))` is used
/// to pin a face for shaping. Does not allocate when the lookup
/// misses (`?` short-circuits).
///
/// Distinct from [`family_name_of`]: that helper consults the
/// compiled faces' name index (alphabetically-sorted, no
/// `font_system` needed) and is the right shape for the format's
/// writer. `face_family_name_for_pin` is the
/// shape every shaping path wants — same name string the face
/// stores natively, so the cosmic-text `Family::Name` match
/// can't drift.
///
/// Single helper for the three call sites
/// (`measure_glyph_ink_bounds`, `measure_text_block_unbounded`,
/// `font/attrs.rs::resolve_font_family`) that previously
/// hand-rolled the same `COMPILED_FONT_ID_MAP → face → families.first()`
/// chain. The four `?` short-circuits (missing AppFont, empty
/// id list, fontdb face miss, empty families list) all silently
/// fall back to the cosmic-text default — same monospace
/// fallback the shaper uses if the family pin fails to resolve,
/// so the floor we measure matches what the user will eventually
/// see. `build_family_index` warns and skips the same misses on
/// the index-build side; the asymmetry is deliberate (warn once
/// at build, degrade gracefully at every shape).
pub(crate) fn face_family_name_for_pin(
    font_system: &cosmic_text::FontSystem,
    app_font: AppFont,
) -> Option<String> {
    let ids = COMPILED_FONT_ID_MAP.get(&app_font)?;
    let face = font_system.db().face(*ids.first()?)?;
    Some(face.families.first()?.0.clone())
}

/// A compiled family a span is pinned to, resolved once against the font
/// system: the family name cosmic-text matches on, and the weights the
/// compiled faces of that family have (ruling R30 on #278).
///
/// cosmic-text 0.19 keeps a pinned family only through a face of
/// exactly the requested weight, or a variable face whose `wght` axis
/// covers it. A request for a weight the family lacks skips the pin and
/// draws in another face that has that weight: before #228 the CI
/// runner's `DejaVuSans-ExtraLight` for a single-weight face at 200, and
/// now the default face, whose axis covers every weight from 100 to 900. Every
/// shaping path that pins a family therefore asks for
/// [`PinnedFamily::weight_for`] the weight it wants, never the weight
/// itself. The weights and the axes listed are all the weights the
/// family can be drawn at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinnedFamily {
    /// The family name, as the compiled face stores it.
    pub name: String,
    /// The weights of the compiled faces in that family, ascending, each
    /// once: a variable face's default weight among them.
    pub weights: Vec<u16>,
    /// The `wght` axis of each variable compiled face in that family, as
    /// `(lightest, heaviest)`, each once: every weight it spans is one
    /// the family is drawn at. Empty for a family of static faces.
    pub axes: Vec<(u16, u16)>,
    /// The compiled faces in that family: the only faces a span pinned
    /// to it may be drawn in, but for a character none of them holds.
    pub faces: Vec<ID>,
}

impl PinnedFamily {
    /// The weight to ask cosmic-text for when `requested` is wanted:
    /// `requested` itself where one of [`axes`](Self::axes) spans it,
    /// else the one [`nearest_weight`] picks among the family's static
    /// weights and the ends of its axes. O(weights + axes).
    pub fn weight_for(&self, requested: u16) -> u16 {
        // Every family but the default face's is static: no allocation
        // on its path, which the shaping and halo loops take per span.
        if self.axes.is_empty() {
            return nearest_weight(requested, &self.weights);
        }
        if self
            .axes
            .iter()
            .any(|(lightest, heaviest)| (*lightest..=*heaviest).contains(&requested))
        {
            return requested;
        }
        let mut available = self.weights.clone();
        available.extend(
            self.axes
                .iter()
                .flat_map(|(lightest, heaviest)| [*lightest, *heaviest]),
        );
        nearest_weight(requested, &available)
    }
}

/// The weight CSS Fonts 4 §5.2 (step 4, `font-weight`) matches `desired`
/// to among `available`, with no weight synthesized: `desired` itself if
/// a face has it; else, for a desired weight from 400 to 500, the
/// lightest heavier weight up to 500, then the heaviest lighter weight,
/// then the lightest weight above 500; for one below 400, the heaviest
/// lighter weight, then the lightest heavier one; for one above 500, the
/// lightest heavier weight, then the heaviest lighter one. `desired`
/// when `available` is empty. O(available).
pub fn nearest_weight(desired: u16, available: &[u16]) -> u16 {
    if available.is_empty() || available.contains(&desired) {
        return desired;
    }
    let lightest_above = |floor: u16, ceiling: u16| {
        available
            .iter()
            .copied()
            .filter(|&weight| weight > floor && weight <= ceiling)
            .min()
    };
    let heaviest_below = || available.iter().copied().filter(|&weight| weight < desired).max();
    let found = if (400..=500).contains(&desired) {
        lightest_above(desired, 500)
            .or_else(heaviest_below)
            .or_else(|| lightest_above(500, u16::MAX))
    } else if desired < 400 {
        heaviest_below().or_else(|| lightest_above(desired, u16::MAX))
    } else {
        lightest_above(desired, u16::MAX).or_else(heaviest_below)
    };
    found.unwrap_or(desired)
}

/// The compiled family `app_font` pins, with the weights its compiled
/// faces have: `None` where [`face_family_name_for_pin`] finds no name.
///
/// Cost: one walk over every compiled face's `fontdb` record, and one
/// read of each of the family's faces' `fvar` table.
pub(crate) fn pinned_family(
    font_system: &cosmic_text::FontSystem,
    app_font: AppFont,
) -> Option<PinnedFamily> {
    let name = face_family_name_for_pin(font_system, app_font)?;
    let faces: Vec<&cosmic_text::fontdb::FaceInfo> = COMPILED_FONT_ID_MAP
        .values()
        .flat_map(|ids| ids.iter())
        .filter_map(|id| font_system.db().face(*id))
        .filter(|face| face.families.iter().any(|(family, _)| *family == name))
        .collect();
    // A compiled face is read from memory, so none goes unread.
    Some(pin_of(font_system, name, &faces, &mut Vec::new()))
}

/// The installed family `name` pins, with the weights its faces on this
/// machine have, as [`pinned_family`] pins a compiled one: `None` where
/// the font system holds no face of that name — a family this machine
/// lacks, whose text is drawn in the default face, its stand-in (#329).
/// No compiled face bears an installed family's name, and no host face a
/// compiled one's (`shadows_a_compiled_family`), so the two never meet.
///
/// Resolved once per name and font-system state ([`INSTALLED_PINS`]): a
/// shaping path pins per span, and the host's faces are many. The cache
/// never answers for another state — another font system, a face-set
/// generation since moved, a database grown since — and past
/// [`INSTALLED_PINS_HELD`] names it is **evicted** whole, so a name asked
/// again is **recomputed** from the font system: an answer is fresh or
/// recomputed, never another state's or another name's.
///
/// A face whose file cannot be read now is noted in the font system, so
/// that the pin is resolved again once it can be ([`adopt_scan`]).
///
/// Cost: a cache lookup and a copy of the pin; on a miss, one walk over
/// every face in the font system and one read of each of the family's
/// faces' `fvar` table.
pub(crate) fn installed_pinned_family(
    font_system: &mut cosmic_text::FontSystem,
    name: &str,
) -> Option<PinnedFamily> {
    let state = PinState::of(font_system);
    {
        let cache = INSTALLED_PINS.lock();
        if cache.0 == Some(state) {
            if let Some(pin) = cache.1.get(name) {
                return pin.clone();
            }
        }
    }
    let faces: Vec<&cosmic_text::fontdb::FaceInfo> = font_system
        .db()
        .faces()
        .filter(|face| face.families.iter().any(|(family, _)| family == name))
        .collect();
    let mut unread = Vec::new();
    let pin = (!faces.is_empty()).then(|| pin_of(font_system, name.to_string(), &faces, &mut unread));
    unread.into_iter().for_each(|id| font_system.note_unread(id));
    let mut cache = INSTALLED_PINS.lock();
    if cache.0 != Some(state) || cache.1.len() >= INSTALLED_PINS_HELD {
        *cache = (Some(state), FxHashMap::default());
    }
    cache.1.insert(name.into(), pin.clone());
    pin
}

/// The state of a font system an installed pin was resolved against: the
/// font system itself (its `instance`, unique in the process), the
/// face-set generation ([`face_set_generation`], which a rescan moves),
/// and how many faces its database holds (which a face added through
/// `db_mut`, keeping the instance, changes).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
struct PinState {
    instance: u64,
    generation: u64,
    faces: usize,
}

impl PinState {
    /// `font_system`'s state now. O(1).
    fn of(font_system: &cosmic_text::FontSystem) -> Self {
        PinState {
            instance: font_system.instance(),
            generation: face_set_generation(),
            faces: font_system.db().len(),
        }
    }
}

/// How many names [`INSTALLED_PINS`] holds: what a test of its bound
/// reads. Cost: one lock.
#[cfg(test)]
pub(crate) fn installed_pins_held() -> usize {
    INSTALLED_PINS.lock().1.len()
}

/// The most names [`INSTALLED_PINS`] holds before it is evicted whole: a
/// map names a handful of families, so this is never reached by one, and
/// a process that reads maps without end — a fuzzer, an app opening map
/// after map — keeps the cache bounded rather than growing with every
/// name it ever met. An evicted name is recomputed when it is asked
/// again, so no answer depends on the bound.
pub(crate) const INSTALLED_PINS_HELD: usize = 256;

/// [`installed_pinned_family`]'s answers, by family name, for the
/// font-system state they were resolved against ([`PinState`]); emptied
/// when that state is not the one asked about, and when it holds
/// [`INSTALLED_PINS_HELD`] names. Holds no lock but its own while it is
/// read or written.
static INSTALLED_PINS: parking_lot::Mutex<InstalledPins> =
    parking_lot::Mutex::new((None, FxHashMap::with_hasher(rustc_hash::FxBuildHasher)));

/// What [`INSTALLED_PINS`] holds: the state its answers were resolved
/// against, and each name's answer.
type InstalledPins = (Option<PinState>, FxHashMap<Box<str>, Option<PinnedFamily>>);

/// The pin of `name` drawn in `faces`: their weights, the `wght` axes of
/// the variable ones, and their ids, each sorted and once. `unread` gains
/// each face whose file cannot be read, and so may have an axis the pin
/// lacks. Cost: one read of each face's `fvar` table.
fn pin_of(
    font_system: &cosmic_text::FontSystem,
    name: String,
    faces: &[&cosmic_text::fontdb::FaceInfo],
    unread: &mut Vec<ID>,
) -> PinnedFamily {
    let mut weights: Vec<u16> = faces.iter().map(|face| face.weight.0).collect();
    weights.sort_unstable();
    weights.dedup();
    let mut axes: Vec<(u16, u16)> = faces
        .iter()
        .filter_map(|face| {
            let axis = font_system.db().with_face_data(face.id, fallback::weight_axis);
            if axis.is_none() {
                unread.push(face.id);
            }
            axis.flatten()
        })
        .collect();
    axes.sort_unstable();
    axes.dedup();
    let mut ids: Vec<ID> = faces.iter().map(|face| face.id).collect();
    ids.sort_unstable();
    ids.dedup();
    PinnedFamily {
        name,
        weights,
        axes,
        faces: ids,
    }
}

/// Attributes pinning `pin`'s family, at the weight it draws a request
/// for the regular weight (400) at; cosmic-text's defaults when `pin` is
/// `None`. For the measuring paths, which shape at the regular weight.
pub(crate) fn regular_attrs(pin: Option<&PinnedFamily>) -> Attrs<'_> {
    match pin {
        Some(pin) => Attrs::new()
            .family(Family::Name(pin.name.as_str()))
            .weight(cosmic_text::Weight(pin.weight_for(400))),
        None => Attrs::new(),
    }
}

/// Longest one thread waits on **another** thread's hold of
/// `FONT_SYSTEM` before the wait is declared a deadlock and the
/// process panics instead of hanging.
///
/// This bound is for cross-thread waits only. A thread that already
/// holds the lock and asks for it again never waits at all: it is
/// refused on the spot (see `refuse_reentry`), because that case is
/// decidable and a timeout is a poor way to decide it. The earlier
/// design used a 5 s timeout for both, which turned ordinary
/// parallel-test contention into a spurious crash — two tests hold the
/// lock for seconds in a debug build — while taking five seconds to
/// report a genuine re-entrancy bug.
///
/// 60 s sits above any legitimate hold seen under load, and below the
/// point where a hung process stops being diagnosable. A genuinely
/// slower holder than this would be a bug in its own right. Natively
/// the `FreezeWatchdog` aborts a silent UI thread after 10 s, so for
/// the main thread that backstop fires first.
///
/// `pub` so every waiter on this lock reuses the *same* budget rather
/// than duplicating the literal: the metric cache's miss-path acquires,
/// and the app's GPU tests waiting out a capture skipped on a held lock.
pub const FONT_SYSTEM_LOCK_TIMEOUT: Duration = Duration::from_secs(60);

/// What the current thread holds of `FONT_SYSTEM`.
///
/// Thread-local because re-entrancy is, by definition, a thread
/// acquiring a lock it already holds: the answer to "would this
/// acquire deadlock against myself?" is a fact about the calling
/// thread alone, and needs no registry of other threads.
#[derive(Clone, Copy)]
struct Held {
    /// The site that took the write guard this thread holds, if any.
    write_site: Option<&'static str>,
    /// How many read guards this thread holds.
    readers: usize,
}

thread_local! {
    static HELD: Cell<Held> = const { Cell::new(Held { write_site: None, readers: 0 }) };
}

thread_local! {
    /// This thread's id, fetched once. `thread::current()` clones the
    /// thread's handle; the write path wants only the id, on every
    /// acquire.
    static THIS_THREAD: ThreadId = thread::current().id();
}

/// Who holds the write guard right now, across all threads. Read only
/// to make the deadlock panic say *whom* it is waiting on; never
/// consulted to decide anything.
static WRITER: Mutex<Option<(&'static str, ThreadId)>> = Mutex::new(None);

/// Set when a panic starts while a thread holds the write guard,
/// because cosmic-text may have been left mid-mutation. `parking_lot`
/// has no poisoning of its own, so this reproduces what
/// `std::sync::RwLock` does: every later acquire panics rather than
/// shaping against a half-updated font system. Sticky for the life of
/// the process.
static POISONED: AtomicBool = AtomicBool::new(false);

/// Whether a holder has panicked and left `FONT_SYSTEM` poisoned. Once
/// true it stays true, and every acquire helper panics from then on.
///
/// For a caller that catches a panic and wants to know whether
/// carrying on is possible at all: `Renderer::prewarm` re-raises the
/// panic it caught when this says the font system went down with it,
/// because the next frame's first acquire would end the process anyway
/// — with a message about the poison rather than about its cause.
pub fn font_system_poisoned() -> bool {
    POISONED.load(Ordering::SeqCst)
}

/// Update this thread's [`Held`] record. `try_with` rather than
/// `with`: a guard dropped from inside a thread-local destructor runs
/// after `HELD` itself may be gone, and failing to update a record
/// nobody can read any more must not turn into a second panic.
fn update_held(f: impl FnOnce(&mut Held)) {
    let _ = HELD.try_with(|cell| {
        let mut held = cell.get();
        f(&mut held);
        cell.set(held);
    });
}

/// Whether this thread holds the write guard: what `util::test_faces`
/// asks before it fails a test, since a panic under the guard poisons it.
pub(crate) fn font_system_written_here() -> bool {
    HELD.try_with(Cell::get)
        .is_ok_and(|held| held.write_site.is_some())
}

fn current_writer() -> Option<(&'static str, ThreadId)> {
    *WRITER.lock().unwrap_or_else(|p| p.into_inner())
}

fn set_writer(writer: Option<(&'static str, ThreadId)>) {
    *WRITER.lock().unwrap_or_else(|p| p.into_inner()) = writer;
}

/// This thread's id. Falls back to `thread::current()` only inside a
/// thread-local destructor, after `THIS_THREAD` itself is gone.
fn this_thread() -> ThreadId {
    THIS_THREAD
        .try_with(|id| *id)
        .unwrap_or_else(|_| thread::current().id())
}

/// Makes a guard type `!Send` (and `!Sync`) whatever `parking_lot`'s
/// features say. The holding record is thread-local, so a guard
/// released on a thread other than the one that took it would clear
/// the wrong thread's record: the taker would then look re-entrant on
/// its next acquire, or stop being caught when it really is.
/// `parking_lot`'s own guards are `!Send` only while no crate in the
/// graph enables its `parking_lot/send_guard` feature, and Cargo unifies features
/// across the whole graph, so that is not ours to rely on.
type NotSend = PhantomData<*const ()>;

/// Which kind of access an acquire is asking for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Access {
    Read,
    Write,
}

/// Panic if this thread already holds `FONT_SYSTEM` in a way that
/// makes the requested access wait on itself.
///
/// Three cases, all deadlocks by construction and all caught here
/// without waiting:
///
/// - write while holding the write guard;
/// - write while holding a read guard (read-then-write);
/// - read while holding the write guard.
///
/// A read while holding only read guards is fine — it is taken
/// recursively, see [`acquire_font_system_read`].
fn refuse_reentry(site: &'static str, access: Access) {
    let held = HELD.try_with(Cell::get).unwrap_or(Held {
        write_site: None,
        readers: 0,
    });
    if let Some(holder) = held.write_site {
        panic!(
            "FONT_SYSTEM re-entrant acquire (site: {site}): this thread \
             already holds the write guard taken at `{holder}`, so waiting \
             for it can never succeed. Thread the held `&mut FontSystem` \
             into a `*_with` variant instead of re-acquiring."
        );
    }
    if access == Access::Write && held.readers > 0 {
        panic!(
            "FONT_SYSTEM write acquire while holding a read guard (site: \
             {site}): this thread holds {} read guard(s), and a writer \
             cannot proceed until they are released. Drop the read guard \
             first.",
            held.readers
        );
    }
}

/// Panic if a holder panicked mid-mutation. Checked
/// *after* acquiring, because the poisoning thread sets the flag
/// before it releases the lock — a check made before waiting would
/// miss one that happened while we waited.
fn refuse_if_poisoned(site: &'static str) {
    if POISONED.load(Ordering::SeqCst) {
        panic!(
            "FONT_SYSTEM lock is poisoned (site: {site}). A prior \
             holder panicked while holding the guard."
        );
    }
}

/// Exclusive access to the global `FontSystem`.
///
/// Derefs to [`FontSystem`], so it is passed wherever a
/// `&mut FontSystem` is wanted. It exists as a type of its own,
/// rather than handing out `parking_lot`'s guard, to run code on
/// release: clearing this thread's holding record and marking the
/// lock poisoned if the holder is unwinding.
pub struct FontSystemWriteGuard {
    guard: RecursiveRwLockWriteGuard<'static, FontSystem>,
    /// Whether this thread was already unwinding when it took the
    /// guard. Such a guard is taken by cleanup code running *during* a
    /// panic that began elsewhere; that panic cannot have interrupted
    /// a mutation made under this guard, so it must not poison the
    /// lock on release. The same rule `std`'s poison flag applies.
    panicking_at_acquire: bool,
    _not_send: NotSend,
    /// Raises what a test's text was refused for under the lock (#401).
    /// Declared after `guard`, so dropped once the lock is given back.
    #[cfg(any(test, debug_assertions))]
    _refusal: crate::util::test_faces::RaiseRefusal,
}

impl Deref for FontSystemWriteGuard {
    type Target = FontSystem;
    fn deref(&self) -> &FontSystem {
        &self.guard
    }
}

impl DerefMut for FontSystemWriteGuard {
    fn deref_mut(&mut self) -> &mut FontSystem {
        &mut self.guard
    }
}

impl Drop for FontSystemWriteGuard {
    /// Runs before the inner guard is released, so the record is
    /// cleared while the lock is still ours: the next holder cannot
    /// set its record and then have it erased by this one.
    fn drop(&mut self) {
        if thread::panicking() && !self.panicking_at_acquire {
            POISONED.store(true, Ordering::SeqCst);
        }
        set_writer(None);
        update_held(|held| held.write_site = None);
    }
}

/// The font system, taken when it is asked for and given back between:
/// what a placement holds (#308).
///
/// A [`FontSystemWriteGuard`] holds the lock for as long as it lives,
/// which is what startup and the renderer want. A placement would hold
/// it across work that reads the shaped run and no font: a `Repeat` or
/// `Spread` walk, the readable pass, a halves frame's clearance lays and
/// side fill. A frame of 65,000 side copies, or a `Repeat` ring of as
/// many glyphs, held the lock some 5 s that way in a debug build, and
/// test threads queued behind three such holds waited past the 60 s a
/// write acquire waits, under load. A lease gives the lock back for
/// that work ([`unlocked`](Self::unlocked)) and takes it again when a
/// font is next read ([`fonts`](Self::fonts)).
///
/// Holding nothing is one of a lease's two ordinary states, not a
/// broken invariant: [`fonts`](Self::fonts) takes the lock whenever it
/// finds none held, so nothing here can find the lease empty and fail.
/// It takes it as [`acquire_font_system_write`] does, waiting at most
/// [`FONT_SYSTEM_LOCK_TIMEOUT`] and naming the holder past it, and the
/// guard it holds clears its records and poisons on a panic as any
/// write guard does. `!Send`, as that guard is.
///
/// A lease that has given the lock back waits for it, as every write
/// acquire waits, the next time a font is read: it is for work that may
/// wait, not for the renderer's skip-a-frame paths
/// ([`try_acquire_font_system_write`]).
pub struct FontSystemLease {
    /// Where the lease was made: the site each acquire is made under.
    site: &'static str,
    held: Option<FontSystemWriteGuard>,
}

impl FontSystemLease {
    /// A lease for `site`, holding nothing until [`fonts`](Self::fonts)
    /// is first called.
    pub fn new(site: &'static str) -> Self {
        Self { site, held: None }
    }

    /// The font system, the lock taken first when this lease does not
    /// hold it. Cost: an acquire when it does not, nothing when it does.
    pub fn fonts(&mut self) -> &mut FontSystem {
        let site = self.site;
        self.held.get_or_insert_with(|| acquire_font_system_write(site))
    }

    /// Run `f` with the lock given back; the next [`fonts`](Self::fonts)
    /// takes it again. While `f` runs this thread holds no record of the
    /// lock, so `f` may take it itself, and a panic in `f` finds nothing
    /// held, so poisons nothing. Cost: a release, when the lease holds
    /// the lock.
    pub fn unlocked<R>(&mut self, f: impl FnOnce() -> R) -> R {
        self.held = None;
        f()
    }

    /// Whether the lease holds the lock now.
    pub fn holds(&self) -> bool {
        self.held.is_some()
    }
}

/// Shared access to the global `FontSystem`. Read-only; see
/// [`FontSystemWriteGuard`] for why it is a type of its own.
pub struct FontSystemReadGuard {
    guard: RecursiveRwLockReadGuard<'static, FontSystem>,
    _not_send: NotSend,
}

impl Deref for FontSystemReadGuard {
    type Target = FontSystem;
    fn deref(&self) -> &FontSystem {
        &self.guard
    }
}

impl Drop for FontSystemReadGuard {
    fn drop(&mut self) {
        update_held(|held| held.readers = held.readers.saturating_sub(1));
    }
}

/// Record that this thread now holds the write guard, then panic if
/// the lock is poisoned. The wrapper is built *before* the check, so
/// the panic unwinds through [`FontSystemWriteGuard::drop`], which
/// releases the lock and clears the record.
fn adopt_write(
    site: &'static str,
    guard: RecursiveRwLockWriteGuard<'static, FontSystem>,
) -> FontSystemWriteGuard {
    update_held(|held| held.write_site = Some(site));
    set_writer(Some((site, this_thread())));
    let adopted = FontSystemWriteGuard {
        guard,
        panicking_at_acquire: thread::panicking(),
        _not_send: PhantomData,
        #[cfg(any(test, debug_assertions))]
        _refusal: crate::util::test_faces::RaiseRefusal,
    };
    refuse_if_poisoned(site);
    adopted
}

/// Acquire the `FONT_SYSTEM` write guard, panicking with `site` in the
/// message rather than ever waiting forever.
///
/// There are **three sanctioned ways** to take the lock, and no
/// others — `FONT_SYSTEM` is private so a raw `.write()` does not
/// compile:
///
/// 1. **This function**, the default. Used by every call site that
///    must measure or shape and can afford to wait: the
///    metric cache's miss path, and the renderer's border / handle /
///    overlay rebuilds.
/// 2. [`try_acquire_font_system_write`] — non-blocking, for the
///    renderer's interactive paths, which skip a frame on contention
///    rather than stall render.
/// 3. [`acquire_font_system_read`] — shared access, for the family
///    index.
///
/// What each failure looks like, because they are different bugs:
///
/// - **This thread already holds the lock**: panics immediately,
///   naming both sites. No timeout is involved.
/// - **Another thread holds it**: waits, queued fairly behind earlier
///   waiters, for up to `FONT_SYSTEM_LOCK_TIMEOUT` (60 s), then panics
///   naming the holder. Contention between threads is ordinary — the
///   test harness produces plenty — and is never an error by itself.
/// - **A holder panicked mid-mutation**: panics, as a poisoned
///   `std::sync::RwLock` does. A panic that was already unwinding when
///   the guard was taken does not count (see
///   [`FontSystemWriteGuard`]).
///
/// Guard-holding callers that need to measure a nested value must
/// thread their `&mut FontSystem` into a `*_with` variant (see
/// `metric_cache`) rather than re-acquire.
///
/// **No clock on the uncontended path.** `std::time::Instant::now()`
/// traps on `wasm32-unknown-unknown`, and the browser takes only the
/// uncontended path: it has one thread, and re-entrancy is refused
/// before any wait. This function therefore reads no clock itself and
/// leaves timing to the lock's own slow path. `tests/wasm_font_lock.rs`
/// runs this function on wasm32 to keep that true.
///
/// `site` is a short static string naming the call site; it appears
/// in every panic message so the stack makes the culprit obvious even
/// in a stripped release build.
pub fn acquire_font_system_write(site: &'static str) -> FontSystemWriteGuard {
    acquire_font_system_write_with_timeout(site, FONT_SYSTEM_LOCK_TIMEOUT)
}

/// Internal worker for [`acquire_font_system_write`] with a
/// caller-chosen cross-thread ceiling. Exposed so tests can exercise
/// the deadlock panic without waiting the full production budget.
pub fn acquire_font_system_write_with_timeout(site: &'static str, timeout: Duration) -> FontSystemWriteGuard {
    refuse_reentry(site, Access::Write);
    match FONT_SYSTEM.try_write_for(timeout) {
        Some(guard) => adopt_write(site, guard),
        None => {
            let holder = match current_writer() {
                Some((holder_site, thread)) => format!("`{holder_site}` on {thread:?}"),
                None => "reader(s), which hold no write record".to_string(),
            };
            panic!(
                "FONT_SYSTEM write lock not available after {timeout:?} \
                 (site: {site}). It is held by {holder}. Another thread \
                 holding it this long is a deadlock, or a guard held across \
                 blocking work."
            );
        }
    }
}

/// Non-blocking [`acquire_font_system_write`]: `None` when another
/// thread holds the lock, and the caller should skip the frame and try
/// again on the next cycle. That is the one transient it reports.
///
/// The other two failures panic exactly as the blocking form does,
/// because neither clears on a later frame:
///
/// - **This thread already holds it.** "Another thread is mid-shape,
///   try next frame" is a legitimate skip; "this thread already holds
///   it" is a bug that would otherwise skip every frame from then on
///   in silence.
/// - **The lock is poisoned.** Skipping would not keep the process
///   alive: the same frame's blocking acquires — the tree, border and
///   overlay rebuilds and the metric cache's miss path — panic on the
///   poison regardless, so a `None` here only moves the end one call
///   later and files it under contention. `Renderer::prewarm`, the one
///   place that catches a render panic, re-raises it when it left the
///   lock poisoned (see [`font_system_poisoned`]).
pub fn try_acquire_font_system_write(site: &'static str) -> Option<FontSystemWriteGuard> {
    refuse_reentry(site, Access::Write);
    Some(adopt_write(site, FONT_SYSTEM.try_write()?))
}

/// Shared access to the `FontSystem`, with the same never-wait-forever
/// contract as [`acquire_font_system_write`].
///
/// Taken *recursively*: a thread that holds one read guard and asks
/// for a second must not queue behind a writer that is itself waiting
/// for the first, which an ordinary read would do and which deadlocks.
/// `FONT_SYSTEM` is a `RecursiveRwLock` for exactly this, so its plain
/// `try_read_for` already behaves that way. parking_lot 0.13 replaced
/// the old `RwLock::try_read_recursive_for` with that dedicated type.
pub fn acquire_font_system_read(site: &'static str) -> FontSystemReadGuard {
    refuse_reentry(site, Access::Read);
    match FONT_SYSTEM.try_read_for(FONT_SYSTEM_LOCK_TIMEOUT) {
        Some(guard) => {
            update_held(|held| held.readers += 1);
            let adopted = FontSystemReadGuard {
                guard,
                _not_send: PhantomData,
            };
            refuse_if_poisoned(site);
            adopted
        }
        None => {
            let holder = match current_writer() {
                Some((holder_site, thread)) => format!("`{holder_site}` on {thread:?}"),
                None => "an unrecorded holder".to_string(),
            };
            panic!(
                "FONT_SYSTEM read lock not available after {FONT_SYSTEM_LOCK_TIMEOUT:?} \
                 (site: {site}). It is held by {holder}."
            );
        }
    }
}

/// Invoke `closure(app_font, source)` for every entry in
/// [`FONT_SOURCES`]. `Source` is cloned per call because cosmic-text
/// takes it by value when loading.
pub fn do_for_all_sources<F>(mut closure: F)
where
    F: FnMut(AppFont, Source),
{
    for (key, value) in &*FONT_SOURCES {
        closure(*key, value.clone());
    }
}

// `get_font_source` and `get_some_font` stood here: two `pub`
// helpers, each a bare `unwrap()` on the way to a `Source`, and
// neither called from anywhere in the workspace — not the app, not
// maptool, not the benches, not a test. CODE_CONVENTIONS §9 makes a
// bare `unwrap()` outside tests a bug, and §10 says to delete rather
// than to deprecate; dressing two dead functions in `expect` messages
// nobody will ever read is the other thing. `do_for_all_sources`
// above is the live way to reach [`FONT_SOURCES`].

/// Ink bounding box of a shaped glyph string, measured at a specific
/// font size. Sibling of the `measure_max_glyph_advance` scalar
/// measurement (currently in the app-level renderer as pre-existing
/// debt per CODE_CONVENTIONS.md §1; tracked to move here on the way
/// past) — where advance measures just how wide the glyph pushes the
/// pen, ink bounds measure where the visible pixels actually land.
///
/// Consumers — today the color picker's crosshair arms and central
/// preview glyph — use this to compute ink-center-vs-advance-center
/// offsets so they can re-anchor positions that `Align::Center`
/// would otherwise center on the em-box. Without this correction
/// four scripts with four different sidebearings drift four
/// different directions off a shared visual center.
///
/// Coordinates:
/// - `x_min` / `x_max`: pen-relative pixels. `0.0` is the pen
///   origin; `advance` is the pen-end for the shaped string.
///   Sidebearings cause `x_min > 0.0` (left sidebearing) and
///   `x_max < advance` (right sidebearing).
/// - `y_min` / `y_max`: baseline-relative pixels, y-axis pointing
///   down (cosmic-text convention). Negative values sit above the
///   baseline; positive values (descenders) sit below.
/// - `advance`: sum of glyph advances across the shaped string.
/// - `line_y`: baseline-from-buffer-top in pixels at the measurement
///   font size — equals `cosmic_text::LayoutRun::line_y` for the run
///   that produced the ink. Combined with `y_center()` this gives
///   the ink center y inside a rendering box positioned at the
///   buffer's top.
#[derive(Clone, Copy, Debug, Default)]
pub struct InkBounds {
    pub x_min: f32,
    pub y_min: f32,
    pub x_max: f32,
    pub y_max: f32,
    pub advance: f32,
    pub line_y: f32,
}

impl InkBounds {
    /// Horizontal ink center (pen-relative, in pixels).
    pub fn x_center(&self) -> f32 {
        (self.x_min + self.x_max) * 0.5
    }

    /// Vertical ink center (baseline-relative, in pixels).
    pub fn y_center(&self) -> f32 {
        (self.y_min + self.y_max) * 0.5
    }

    /// Horizontal offset of the ink center from the advance center.
    /// Positive means the ink sits right-of the advance center;
    /// negative means left-of. A caller rendering with
    /// `Align::Center` and wanting the ink (not the em-box) to land
    /// at a target x must subtract this from that target.
    pub fn x_offset_from_advance_center(&self) -> f32 {
        self.x_center() - self.advance * 0.5
    }

    /// Vertical offset of the ink center from the rendering box
    /// center, in pixels at the measurement font size. Positive
    /// means ink sits below box-center; a caller wanting the ink
    /// (not the em-box) to land at a target y must subtract this
    /// from that target.
    ///
    /// `font_size` is the size used at measurement (so the box's
    /// height in pixels is `font_size * line_height_mul`).
    /// `line_height_mul` is the height of the rendering bounds
    /// expressed as a multiple of `font_size` — for the color picker
    /// arms today this is `1.5` (bounds = `fs * 1.5`).
    pub fn y_offset_from_box_center(&self, font_size: f32, line_height_mul: f32) -> f32 {
        (self.line_y + self.y_center()) - font_size * line_height_mul * 0.5
    }
}

/// Shape `glyph` through cosmic-text at `font_size` (pinning
/// `font` when `Some`) and return the [`InkBounds`] of the result.
/// Empty / all-whitespace / tofu input yields a zero bounding box.
///
/// `font_system` and `swash_cache` are passed in rather than taken
/// from the global `FONT_SYSTEM` so the primitive composes with
/// existing call sites that already hold the write guard (notably
/// the color picker open path, which measures advances and ink in
/// the same lock scope).
///
/// `y_min` / `y_max` are baseline-relative; `line_y` (also returned
/// on [`InkBounds`]) carries the baseline-from-buffer-top so callers
/// can compute box-relative ink positions via
/// [`InkBounds::y_offset_from_box_center`].
///
/// Costs: allocates a scratch `Buffer`, shapes one line, rasterizes
/// each glyph through `SwashCache::get_image_uncached` (no caching
/// — callers needing repeated access should hold their own cache).
/// Call-once-at-picker-open, not frame-hot.
pub fn measure_glyph_ink_bounds(
    font_system: &mut cosmic_text::FontSystem,
    swash_cache: &mut SwashCache,
    font: Option<AppFont>,
    glyph: &str,
    font_size: f32,
) -> InkBounds {
    let mut buffer = Buffer::new(font_system, Metrics::new(font_size, font_size));

    // Pin the requested AppFont family (if any) so sacred-script
    // glyphs shape against the intended face instead of cosmic-text's
    // default fallback. The family name string must outlive `attrs`,
    // so we hold it in a local binding.
    let pin: Option<PinnedFamily> = font.and_then(|app_font| pinned_family(font_system, app_font));
    let attrs = regular_attrs(pin.as_ref());

    buffer.set_text(glyph, &attrs, Shaping::Advanced, None);
    buffer.shape_until_scroll(font_system, false);
    #[cfg(test)]
    crate::util::test_faces::hold_buffer(&buffer, font_system);

    let mut out = InkBounds::default();
    let mut any_ink = false;
    let mut advance_total = 0.0f32;

    for run in buffer.layout_runs() {
        // Multi-run shapes overwrite — last run wins. Acceptable
        // because the only caller today shapes a single glyph.
        out.line_y = run.line_y;
        for layout_glyph in run.glyphs.iter() {
            advance_total += layout_glyph.w;
            // `physical` bakes the sub-pixel position into `cache_key`
            // so the rasterized placement reflects the same x
            // fractional as the layout. We only use `cache_key` for
            // the swash lookup; ink-bounds math runs against
            // `layout_glyph.x` directly (pen-relative in pixels).
            let physical = layout_glyph.physical((0.0, 0.0), 1.0);
            if let Some(image) = swash_cache.get_image_uncached(font_system, physical.cache_key) {
                if image.placement.width == 0 || image.placement.height == 0 {
                    continue;
                }
                let pen_x = layout_glyph.x;
                let ink_left = pen_x + image.placement.left as f32;
                let ink_right = ink_left + image.placement.width as f32;
                // `placement.top` is positive for ink above baseline;
                // we flip sign so y grows downward (cosmic-text
                // convention) and ink-above-baseline sits at negative
                // y.
                let ink_top = -(image.placement.top as f32);
                let ink_bottom = ink_top + image.placement.height as f32;
                if !any_ink {
                    out.x_min = ink_left;
                    out.x_max = ink_right;
                    out.y_min = ink_top;
                    out.y_max = ink_bottom;
                    any_ink = true;
                } else {
                    out.x_min = out.x_min.min(ink_left);
                    out.x_max = out.x_max.max(ink_right);
                    out.y_min = out.y_min.min(ink_top);
                    out.y_max = out.y_max.max(ink_bottom);
                }
            }
        }
    }

    out.advance = advance_total;
    out
}

/// Whether the rasterizer draws anything for a laid-out glyph: whether
/// the image the renderer asks for it — its color outline, else its color
/// bitmap, else its outline (`SwashCache::get_image_uncached`) — covers a
/// pixel. What tells a glyph with no outline that is drawn all the same,
/// a bitmap emoji, from one that draws nothing: a `.notdef` whose outline
/// is empty, a face that is not loaded (#333).
///
/// Asked at the glyph's face, id, weight and flags, whatever size it is
/// laid at (`face_glyph_draws`): whether a glyph draws is a property of
/// its face's data — a color outline with a layer that has area, a bitmap
/// in some strike — while an image's area grows as its size's square. So
/// a glyph is rasterized small, once, however many sizes a frame probes it
/// at, never at the size it is laid at: a bitmap emoji in a frame at
/// 4,096 points would be an image 4,096 pixels square.
///
/// Cost: one lookup in a per-thread cache, kept as the outline cache is
/// (`cached_outline_bounds`); on a miss, `draws_at`'s rasterizations.
pub fn glyph_draws(
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    glyph: &cosmic_text::LayoutGlyph,
) -> bool {
    face_glyph_draws(
        font_system,
        swash_cache,
        (
            glyph.font_id,
            glyph.glyph_id,
            glyph.font_weight,
            glyph.cache_key_flags,
        ),
    )
}

/// [`glyph_draws`] of glyph `glyph_id` of face `font_id`, at `weight`
/// with `flags`: kept per thread by its font system
/// ([`FontSystem::instance`]) and the rasterizer's key at
/// [`DRAWS_SIZE`], as the outline cache keeps an outline.
///
/// Cost: one hash lookup; on a miss, [`draws_at`]'s rasterizations, and
/// the whole cache let go first if it holds [`OUTLINE_CACHE_ENTRIES`].
pub(crate) fn face_glyph_draws(
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    (font_id, glyph_id, weight, flags): (ID, u16, cosmic_text::fontdb::Weight, CacheKeyFlags),
) -> bool {
    let key_at = |size: f32| CacheKey::new(font_id, glyph_id, size, (0.0, 0.0), weight, flags).0;
    let entry = (font_system.instance(), key_at(DRAWS_SIZE));
    follow_face_set(face_set_generation());
    if let Some(draws) = DRAWS.with(|cache| cache.borrow().get(&entry).copied()) {
        return draws;
    }
    let draws = draws_at(|size| {
        DRAW_READS.with(|reads| reads.set(reads.get() + 1));
        swash_cache
            .get_image_uncached(font_system, key_at(size))
            .is_some_and(|image| image.placement.width > 0 && image.placement.height > 0)
    });
    DRAWS.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() >= OUTLINE_CACHE_ENTRIES {
            cache.clear();
        }
        cache.insert(entry, draws);
    });
    draws
}

/// Whether a glyph draws, `draws(size)` the rasterizer's answer at a size
/// in pixels per em: at [`DRAWS_SIZE`], and where nothing is drawn there,
/// at [`DRAWS_SIZE_AGAIN`] before the glyph is taken to draw nothing.
///
/// The second ask is for a color bitmap too small for the first: the
/// rasterizer scales a strike's bitmap `w` pixels wide to
/// `⌊w · size / ppem⌋`, so at 16 pixels per em one narrower or shorter
/// than a sixteenth of its strike's size (under 7 pixels of a 109-pixel
/// strike) is an image of no pixels, though it is drawn at the sizes a
/// reader sees it at; at 256, only one under a 256th of its strike's
/// size, which no bitmap that is drawn is. An outline with area is
/// drawn at either. A glyph that draws nothing — what a `false` answers
/// — is an empty outline or no image at all, which costs the rasterizer
/// nothing at either size; one that draws is asked once.
///
/// Cost: one ask, or two where the first answers `false`.
pub(crate) fn draws_at(mut draws: impl FnMut(f32) -> bool) -> bool {
    draws(DRAWS_SIZE) || draws(DRAWS_SIZE_AGAIN)
}

/// The size, in pixels per em, [`glyph_draws`] asks the rasterizer at
/// first (`draws_at`): small, so its image is a few hundred pixels.
pub const DRAWS_SIZE: f32 = 16.0;

/// The size [`glyph_draws`] asks again at where [`DRAWS_SIZE`] draws
/// nothing (`draws_at`): one at which a bitmap too small to cover a
/// pixel at [`DRAWS_SIZE`] covers one.
pub const DRAWS_SIZE_AGAIN: f32 = 256.0;

/// The ink of one laid-out glyph: the bounding box of its outline, as
/// its `(min, max)` corners relative to its pen on the baseline, in
/// points at its size, `y` pointing down — where a renderer drawing it
/// at that pen puts its ink, the shaper's offsets included. `None` for
/// a glyph with no outline: a space, a bitmap-only emoji, a face that
/// is not loaded ([`glyph_draws`] tells which of these is drawn).
///
/// Measured from the outline, not a rasterization: unhinted, so it is
/// linear in size and a measure at one size scales to another, and
/// exact to the curve — each Bézier's extrema are solved, so a control
/// point off the curve does not widen it. The flow's ornaments are
/// stepped by it (#291, ruling R31).
///
/// Cost: one lookup in the outline cache (`cached_outline_bounds`);
/// on a miss, one outline scale through `swash_cache`'s scaler and one
/// pass over its commands.
pub fn glyph_outline_ink(
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    glyph: &cosmic_text::LayoutGlyph,
) -> Option<(Vec2, Vec2)> {
    let (key, _, _) = CacheKey::new(
        glyph.font_id,
        glyph.glyph_id,
        glyph.font_size,
        (0.0, 0.0),
        glyph.font_weight,
        glyph.cache_key_flags | CacheKeyFlags::DISABLE_HINTING,
    );
    let (low, high) = cached_outline_bounds(font_system, swash_cache, key)?;
    let offset = Vec2::new(
        glyph.font_size * glyph.x_offset,
        -glyph.font_size * glyph.y_offset,
    );
    // An outline's `y` points up, the canvas's down.
    let min = Vec2::new(low.x, -high.y) + offset;
    let max = Vec2::new(high.x, -low.y) + offset;
    (min.is_finite() && max.is_finite()).then_some((min, max))
}

/// The ink of the character `ch` in the face a laid-out glyph `of` is
/// drawn in, at its size and weight, as [`glyph_outline_ink`] measures a
/// glyph's — relative to the pen on the baseline, `y` pointing down — but
/// for the glyph the face's own character map gives `ch`, unshaped. `None`
/// where the face maps no glyph to `ch`, or draws nothing for it. What a
/// frame's text reads its x-height from, the ink of an `x` (#308).
///
/// Cost: one character-map lookup, and one lookup in the outline cache
/// (`cached_outline_bounds`), an outline scale on a miss.
pub fn face_char_ink(
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    of: &cosmic_text::LayoutGlyph,
    ch: char,
) -> Option<(Vec2, Vec2)> {
    let font = font_system.get_font(of.font_id, of.font_weight)?;
    let glyph_id = font.as_swash().charmap().map(ch);
    if glyph_id == 0 {
        return None;
    }
    let (key, _, _) = CacheKey::new(
        of.font_id,
        glyph_id,
        of.font_size,
        (0.0, 0.0),
        of.font_weight,
        CacheKeyFlags::DISABLE_HINTING,
    );
    let (low, high) = cached_outline_bounds(font_system, swash_cache, key)?;
    // An outline's `y` points up, the canvas's down.
    let min = Vec2::new(low.x, -high.y);
    let max = Vec2::new(high.x, -low.y);
    (min.is_finite() && max.is_finite()).then_some((min, max))
}

/// How many outline bounds `cached_outline_bounds` keeps on a thread
/// before it lets them all go and starts again: a bound on its memory,
/// which a `Fit` that probes many sizes would otherwise grow without one.
/// An entry is a key and two points, some 40 bytes.
pub const OUTLINE_CACHE_ENTRIES: usize = 1 << 16;

/// How many texts this thread has shaped, or tried to, in every face the
/// font system holds: a run with a glyph neither the face its span names nor
/// the fallback list holds, drawn by another face or by none. Such text is
/// drawn otherwise when the installed faces change, and no other is
/// (`projection::ProjectionInput::LastPass`, #402), so a caller reads it
/// before and after a shaping. O(1).
pub fn shapings_in_every_face() -> u64 {
    cosmic_text::shape_work().last_pass
}

/// Start this thread's glyph caches again where the font system's faces
/// have changed since they were last read — `generation`, theirs now
/// ([`face_set_generation`]), is not the one read then — so that they keep
/// nothing of a face that is gone (#402). O(1) while they have not.
pub(crate) fn follow_face_set(generation: u64) {
    if GLYPHS_OF.with(|of| of.replace(generation)) != generation {
        OUTLINE_BOUNDS.with(|cache| cache.borrow_mut().clear());
        DRAWS.with(|cache| cache.borrow_mut().clear());
    }
}

/// How many entries this thread's glyph caches hold: outlines, and
/// whether glyphs draw. What the test of [`follow_face_set`] reads. O(1).
#[cfg(test)]
pub(crate) fn glyphs_kept() -> (usize, usize) {
    (
        OUTLINE_BOUNDS.with(|cache| cache.borrow().len()),
        DRAWS.with(|cache| cache.borrow().len()),
    )
}

/// The outline cache's entries: bounds by font system and scaler key.
type OutlineEntries = rustc_hash::FxHashMap<(u64, CacheKey), Option<(Vec2, Vec2)>>;

thread_local! {
    /// The outline cache (#304): each glyph's outline bounds by its font
    /// system ([`FontSystem::instance`]) and its face, glyph id, size,
    /// weight and flags (its scaler's [`CacheKey`]), `None` for a glyph
    /// with no outline.
    ///
    /// Read and written only through `cached_outline_bounds`, with the
    /// `&mut FontSystem` its caller holds, the locked one's through its
    /// guard: the cache is used under the font-lock discipline
    /// (lib/baumhard/CONVENTIONS.md §B5) and needs no lock of its own. A
    /// face id means a face only within one database, and only for that
    /// database's life; the instance number is the font system's own, given
    /// when it is made with its database, so no entry kept for one font
    /// system answers another, nor a value put in its place (`*guard =`,
    /// `mem::swap`), which brings its own number. A database never reuses
    /// an id, so faces added or removed through `db_mut` cannot make an
    /// entry name another face, and the entries go when a rescan changes
    /// the faces (`follow_face_set`).
    static OUTLINE_BOUNDS: std::cell::RefCell<OutlineEntries> = std::cell::RefCell::default();
    /// Outlines read on this thread: the cache's misses.
    static OUTLINE_READS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Whether each glyph is drawn ([`glyph_draws`], #333), by its font
    /// system and its rasterizer's key, kept as [`OUTLINE_BOUNDS`] is.
    static DRAWS: std::cell::RefCell<rustc_hash::FxHashMap<(u64, CacheKey), bool>> =
        std::cell::RefCell::default();
    /// The face-set generation [`OUTLINE_BOUNDS`] and [`DRAWS`] were last
    /// read at.
    static GLYPHS_OF: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Glyphs rasterized on this thread to learn whether they draw: the
    /// misses of [`glyph_draws`]'s cache.
    static DRAW_READS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many glyphs [`glyph_draws`] has rasterized on this thread (its
/// cache's misses): a work counter, so a test reads what asking cost by
/// difference, never by a clock.
pub fn draw_reads() -> u64 {
    DRAW_READS.with(std::cell::Cell::get)
}

/// How many outlines have been read off their faces on this thread
/// (`cached_outline_bounds`'s misses): a work counter, so a test reads
/// what inking cost by difference, never by a clock.
pub fn outline_reads() -> u64 {
    OUTLINE_READS.with(std::cell::Cell::get)
}

/// The bounds of the outline `key` names, in its own coordinates
/// ([`outline_bounds`]): kept per face, glyph id, size, weight and flags,
/// so each is read off its face once, and the next measure of the same
/// glyph at the same size reads nothing. `None` for a glyph with no
/// outline.
///
/// The size is part of the key, rather than one outline kept per glyph
/// and scaled, because the bounds are solved on the scaled outline, and
/// scaling them afterwards would round differently: the cache answers
/// exactly what a read would.
///
/// Each entry is kept for its font system alone, by the system's
/// instance number ([`FontSystem::instance`]): a face id means a face
/// only within its own database, so an entry kept by id alone would name
/// another face in another font system.
///
/// Cost: one hash lookup; on a miss, one outline scale through
/// `swash_cache`'s scaler and one pass over its commands, and the whole
/// cache let go first if it holds [`OUTLINE_CACHE_ENTRIES`].
pub(crate) fn cached_outline_bounds(
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    key: CacheKey,
) -> Option<(Vec2, Vec2)> {
    let entry = (font_system.instance(), key);
    follow_face_set(face_set_generation());
    if let Some(bounds) = OUTLINE_BOUNDS.with(|cache| cache.borrow().get(&entry).copied()) {
        return bounds;
    }
    OUTLINE_READS.with(|reads| reads.set(reads.get() + 1));
    let bounds = swash_cache
        .get_outline_commands_uncached(font_system, key)
        .and_then(|commands| outline_bounds(&commands));
    OUTLINE_BOUNDS.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() >= OUTLINE_CACHE_ENTRIES {
            cache.clear();
        }
        cache.insert(entry, bounds);
    });
    bounds
}

/// The bounding box of an outline's commands, `(min, max)` in its own
/// coordinates: every point the path passes through, a curve's own
/// extrema included, and not the control points it bends toward. `None`
/// for a path that draws nothing.
///
/// Cost: one pass over `commands`; at most two roots solved per axis
/// per curve.
pub(crate) fn outline_bounds(commands: &[OutlineCommand]) -> Option<(Vec2, Vec2)> {
    let mut bounds: Option<(Vec2, Vec2)> = None;
    let mut take = |p: Vec2| {
        bounds = Some(match bounds {
            Some((min, max)) => (min.min(p), max.max(p)),
            None => (p, p),
        });
    };
    let mut at = Vec2::ZERO;
    let mut start = Vec2::ZERO;
    for command in commands {
        match *command {
            OutlineCommand::MoveTo(to) => {
                at = Vec2::new(to.x, to.y);
                start = at;
                take(at);
            }
            OutlineCommand::LineTo(to) => {
                at = Vec2::new(to.x, to.y);
                take(at);
            }
            OutlineCommand::QuadTo(control, to) => {
                let (c, to) = (Vec2::new(control.x, control.y), Vec2::new(to.x, to.y));
                // B'(t) = 0 where t = (p0 − c) / (p0 − 2c + p1), per axis.
                let denominator = at - 2.0 * c + to;
                for axis in 0..2 {
                    if denominator[axis] != 0.0 {
                        let t = (at[axis] - c[axis]) / denominator[axis];
                        if t > 0.0 && t < 1.0 {
                            let u = 1.0 - t;
                            take(u * u * at + 2.0 * u * t * c + t * t * to);
                        }
                    }
                }
                at = to;
                take(at);
            }
            OutlineCommand::CurveTo(first, second, to) => {
                let (c1, c2, to) = (
                    Vec2::new(first.x, first.y),
                    Vec2::new(second.x, second.y),
                    Vec2::new(to.x, to.y),
                );
                // B'(t)/3 = a·t² + b·t + c, per axis.
                let a = -at + 3.0 * c1 - 3.0 * c2 + to;
                let b = 2.0 * (at - 2.0 * c1 + c2);
                let c = c1 - at;
                for axis in 0..2 {
                    for t in quadratic_roots(a[axis], b[axis], c[axis]).into_iter().flatten() {
                        if t > 0.0 && t < 1.0 {
                            let u = 1.0 - t;
                            take(
                                u * u * u * at + 3.0 * u * u * t * c1 + 3.0 * u * t * t * c2 + t * t * t * to,
                            );
                        }
                    }
                }
                at = to;
                take(at);
            }
            OutlineCommand::Close => at = start,
        }
    }
    bounds
}

/// The real roots of `a·t² + b·t + c = 0`, or of `b·t + c = 0` where
/// `a` is zero; `None` in a slot with no root.
fn quadratic_roots(a: f32, b: f32, c: f32) -> [Option<f32>; 2] {
    if a.abs() <= f32::EPSILON * (b.abs() + c.abs()) {
        return [(b != 0.0).then(|| -c / b), None];
    }
    let discriminant = b * b - 4.0 * a * c;
    if discriminant < 0.0 {
        return [None, None];
    }
    let root = discriminant.sqrt();
    [Some((-b + root) / (2.0 * a)), Some((-b - root) / (2.0 * a))]
}

/// Natural-size measurement of a text block laid out as unbroken
/// single lines — cosmic-text still splits on embedded `\n`.
/// Produced by [`measure_text_block_unbounded`] for callers that
/// want to size a box to fit text rather than reflow text to a
/// fixed width.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TextBlockSize {
    /// Maximum `line_w` across all laid-out runs, in pixels.
    pub width: f32,
    /// `line_count * line_height`, in pixels.
    pub height: f32,
    /// Number of layout runs produced. `0` for empty input.
    pub line_count: u32,
}

impl TextBlockSize {
    /// Zero-sized measurement — what empty input produces. Useful as
    /// an early-return sentinel.
    pub const ZERO: Self = Self {
        width: 0.0,
        height: 0.0,
        line_count: 0,
    };
}

/// Shape `text` through cosmic-text without a width constraint and
/// return its natural [`TextBlockSize`]. Embedded `\n` produces
/// additional lines; the returned `width` is the widest run, and
/// `height = line_count * line_height`.
///
/// `font_system` is passed in — not taken from the global
/// `FONT_SYSTEM` — so the caller controls the lock scope (§B5).
/// `scale` is the font size in px; `line_height` is the absolute
/// line height in px (not a multiplier), applied uniformly to every
/// line. Empty input returns [`TextBlockSize::ZERO`] without shaping.
///
/// `font` pins the cosmic-text [`Family`] so the measurement uses
/// the same face the renderer will eventually shape with. Pass
/// `None` to fall back to cosmic-text's default (typically a
/// monospace) — historical behavior, but a fragile floor for
/// nodes whose `TextRun.font` pins a wider display face. The pin
/// follows the same `COMPILED_FONT_ID_MAP → face.families.first()`
/// path [`measure_glyph_ink_bounds`] uses, so the two measurement
/// primitives agree on which face name to pin.
///
/// Costs: one scratch `Buffer`, one shaping pass, O(lines) fold
/// over `layout_runs`. No rasterization (no `SwashCache` required).
pub fn measure_text_block_unbounded(
    font_system: &mut cosmic_text::FontSystem,
    text: &str,
    scale: f32,
    line_height: f32,
    font: Option<AppFont>,
) -> TextBlockSize {
    if text.is_empty() {
        return TextBlockSize::ZERO;
    }
    let mut buffer = Buffer::new(font_system, Metrics::new(scale, line_height));
    // `None` on both axes = unbounded; measure natural widths.
    buffer.set_size(None, None);

    // Pin the requested AppFont family if any — without this, a
    // node pinned to a wide display face measures as if it were
    // cosmic-text's default monospace and the box undersizes by
    // 30–60%. The family-name string must outlive `attrs`, so
    // we hold it in a local binding.
    let pin: Option<PinnedFamily> = font.and_then(|app_font| pinned_family(font_system, app_font));
    let attrs = regular_attrs(pin.as_ref());

    buffer.set_text(text, &attrs, Shaping::Advanced, None);
    // cosmic-text 0.19 made the setters lazy: `set_text` / `set_size`
    // only mark the buffer dirty, and the raw `layout_runs()` reads
    // whatever was last shaped — nothing, for a fresh buffer. Shape
    // explicitly, or every block measures 0 × 0. 0.18 shaped inside
    // `set_text`, which is why this call was not needed before.
    buffer.shape_until_scroll(font_system, false);
    #[cfg(test)]
    crate::util::test_faces::hold_buffer(&buffer, font_system);

    let mut max_w = 0.0_f32;
    let mut line_count = 0_u32;
    for run in buffer.layout_runs() {
        if run.line_w > max_w {
            max_w = run.line_w;
        }
        line_count += 1;
    }
    TextBlockSize {
        width: max_w,
        height: line_count as f32 * line_height,
        line_count,
    }
}

#[cfg(test)]
mod tests {
    //! The lock's own contract: what it refuses, what it waits for, and
    //! what it records. Inline rather than in `font/tests/` because that
    //! tree is the benchmark-reusable one (§T2.2), and a test that holds
    //! the process-global lock on purpose has no business being iterated
    //! by criterion. The wasm32 half of the contract is
    //! `tests/wasm_font_lock.rs`.

    use super::*;
    use std::panic::{catch_unwind, AssertUnwindSafe};
    use std::process::Command;
    use std::sync::atomic::AtomicBool;
    use std::sync::{mpsc, Arc};
    use std::time::Instant;

    /// Set in a child process to the name of the one scenario it runs.
    /// Poisoning is process-wide and permanent, so a scenario that
    /// poisons the lock — on purpose, or through the bug it is
    /// guarding against — runs in a process of its own rather than
    /// failing every other test in this binary.
    const CHILD_SCENARIO_ENV: &str = "MANDALA_FONT_LOCK_CHILD_SCENARIO";

    /// Whether this process is a child launched for `scenario`.
    fn is_child_for(scenario: &str) -> bool {
        std::env::var(CHILD_SCENARIO_ENV).is_ok_and(|name| name == scenario)
    }

    /// Re-run this test binary filtered to the test `scenario`, with
    /// [`CHILD_SCENARIO_ENV`] set, and require it to print `marker`.
    /// A no-op inside a child, so a child never launches another.
    fn run_child_scenario(scenario: &str, marker: &str) {
        if std::env::var_os(CHILD_SCENARIO_ENV).is_some() {
            return;
        }
        let test_path = format!(
            "{}::{scenario}",
            module_path!()
                .split_once("::")
                .expect("module paths start with the crate")
                .1
        );
        let out = Command::new(std::env::current_exe().expect("the test binary has a path"))
            .args(["--exact", &test_path, "--nocapture", "--test-threads=1"])
            .env(CHILD_SCENARIO_ENV, scenario)
            .output()
            .expect("the test binary must be re-runnable");
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success() && stdout.contains(marker),
            "the `{scenario}` scenario failed:\n{stdout}\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// The message `f` panicked with. Panics itself if `f` does not.
    ///
    /// Every test here that provokes a panic does so *inside* this
    /// helper while holding its guard *outside* it. The guard then
    /// drops after `catch_unwind` has returned, when the thread is no
    /// longer unwinding — dropping it mid-unwind is precisely what
    /// poisons the lock, for the whole process.
    fn panic_message(f: impl FnOnce()) -> String {
        let payload = catch_unwind(AssertUnwindSafe(f)).expect_err("the closure was supposed to panic");
        payload
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
            .expect("the panic payload should be a string")
    }

    /// Hold the write guard on a new thread until told to let go.
    /// Returns once the thread really holds it.
    fn hold_on_another_thread(site: &'static str) -> (mpsc::Sender<()>, thread::JoinHandle<()>) {
        let (held_tx, held_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let holder = thread::spawn(move || {
            let _guard = acquire_font_system_write(site);
            held_tx.send(()).expect("the test is listening");
            // Closed channel and message both mean "let go".
            let _ = release_rx.recv();
        });
        held_rx.recv().expect("the holder should take the lock");
        (release_tx, holder)
    }

    #[test]
    fn test_reentrant_write_panics_at_once_naming_both_sites() {
        let outer = acquire_font_system_write("test::outer");
        let started = Instant::now();
        let message = panic_message(|| {
            let _ = acquire_font_system_write("test::inner");
        });
        let waited = started.elapsed();
        drop(outer);

        assert!(message.contains("re-entrant"), "unexpected message: {message}");
        assert!(
            message.contains("test::outer"),
            "must name the site holding it: {message}"
        );
        assert!(
            message.contains("test::inner"),
            "must name the site asking: {message}"
        );
        // Decided from the thread's own record, so it cannot have
        // waited on a clock. The bound is far below the 60 s ceiling
        // and far above scheduler noise.
        assert!(
            waited < Duration::from_secs(5),
            "a re-entrant acquire waited {waited:?} instead of failing at once"
        );
    }

    #[test]
    fn test_write_while_holding_a_read_guard_panics_at_once() {
        let reader = acquire_font_system_read("test::reader");
        let message = panic_message(|| {
            let _ = acquire_font_system_write("test::writer");
        });
        drop(reader);
        assert!(message.contains("read guard"), "unexpected message: {message}");
    }

    #[test]
    fn test_read_while_holding_the_write_guard_panics_at_once() {
        let writer = acquire_font_system_write("test::writer");
        let message = panic_message(|| {
            let _ = acquire_font_system_read("test::reader");
        });
        drop(writer);
        assert!(message.contains("re-entrant"), "unexpected message: {message}");
    }

    #[test]
    fn test_try_acquire_on_a_thread_that_holds_it_panics_rather_than_skipping() {
        let outer = acquire_font_system_write("test::outer");
        let message = panic_message(|| {
            let _ = try_acquire_font_system_write("test::try");
        });
        drop(outer);
        assert!(
            message.contains("re-entrant"),
            "a same-thread hold must not read as ordinary contention: {message}"
        );
    }

    #[test]
    fn test_nested_reads_on_one_thread_are_allowed() {
        let outer = acquire_font_system_read("test::outer");
        let inner = acquire_font_system_read("test::inner");
        let _faces = inner.db().len();
        drop(inner);
        drop(outer);
    }

    #[test]
    fn test_dropping_the_guard_clears_the_threads_record() {
        drop(acquire_font_system_write("test::first"));
        // Would panic as re-entrant if the first drop left its record.
        drop(acquire_font_system_write("test::second"));
        drop(acquire_font_system_read("test::third"));
        drop(acquire_font_system_write("test::fourth"));
    }

    #[test]
    fn test_try_acquire_is_none_while_another_thread_holds_it() {
        let (release, holder) = hold_on_another_thread("test::holder");
        assert!(
            try_acquire_font_system_write("test::try").is_none(),
            "a hold on another thread is contention, and `try_` reports it as `None`"
        );
        release.send(()).expect("the holder is waiting");
        holder.join().expect("the holder should not panic");
        // Blocking, not `try_`: sibling tests take the lock too, so a
        // `try_` here could lose to one of them and say nothing about
        // this lock.
        drop(acquire_font_system_write("test::after"));
    }

    /// The shape of the failure this design replaced: a long hold with
    /// a queue behind it. Every waiter must come out the other side
    /// with the lock, not with a panic, because contention between
    /// threads is not an error.
    ///
    /// What each waiter checks is an ordering, not a duration: it got
    /// the lock only after the holder was told to let go. A duration
    /// would depend on when the scheduler got round to starting the
    /// waiter's thread, which on a loaded runner is late enough to fail
    /// a lower bound.
    #[test]
    fn test_waiters_queue_behind_a_long_hold_instead_of_failing() {
        let (release, holder) = hold_on_another_thread("test::long_holder");
        let released = Arc::new(AtomicBool::new(false));
        let waiters: Vec<_> = (0..6)
            .map(|_| {
                let released = Arc::clone(&released);
                thread::spawn(move || {
                    let guard = acquire_font_system_write("test::waiter");
                    let after_release = released.load(Ordering::SeqCst);
                    thread::sleep(Duration::from_millis(20));
                    drop(guard);
                    after_release
                })
            })
            .collect();
        // Time for the waiters to park behind the hold. A waiter that
        // has not started yet simply arrives after the release; nothing
        // below depends on how many were parked.
        thread::sleep(Duration::from_millis(300));
        // Set before the release is sent, so a waiter that reads `false`
        // got the lock while the holder still had it.
        released.store(true, Ordering::SeqCst);
        release.send(()).expect("the holder is waiting");
        holder.join().expect("the holder should not panic");
        for waiter in waiters {
            let after_release = waiter
                .join()
                .expect("a waiter panicked instead of waiting its turn");
            assert!(
                after_release,
                "a waiter got the lock while another thread held it"
            );
        }
    }

    #[test]
    fn test_timeout_names_the_site_holding_the_lock() {
        let (release, holder) = hold_on_another_thread("test::named_holder");
        let message = panic_message(|| {
            let _ = acquire_font_system_write_with_timeout("test::impatient", Duration::from_millis(100));
        });
        release.send(()).expect("the holder is waiting");
        holder.join().expect("the holder should not panic");

        assert!(
            message.contains("FONT_SYSTEM write lock not available"),
            "unexpected message: {message}"
        );
        assert!(
            message.contains("test::impatient"),
            "must name the waiter: {message}"
        );
        // The point of recording the holder: a deadlock report that says
        // who is in the way. Sibling tests may be the registered writer
        // at the instant of the panic, so only the format is pinned.
        assert!(
            message.contains("It is held by"),
            "must say who holds it: {message}"
        );
    }

    /// A lease gives the lock back for `unlocked`'s closure and takes it
    /// again when a font is next asked for (#308): another thread takes
    /// and releases the lock while the closure runs; after it the lease
    /// holds nothing until `fonts`, which takes the lock under the
    /// lease's own site.
    ///
    /// Control: with `unlocked` running its closure without giving the
    /// lock back, the other thread waits out its 5 s and panics, red.
    #[test]
    fn test_a_lease_gives_the_lock_back_while_unlocked_and_takes_it_again() {
        let mut lease = FontSystemLease::new("test::lease");
        let _ = lease.fonts().db().len();
        assert!(lease.holds(), "`fonts` takes the lock");
        let other = lease.unlocked(|| {
            thread::spawn(|| {
                drop(acquire_font_system_write_with_timeout(
                    "test::while_unlocked",
                    Duration::from_secs(5),
                ));
            })
            .join()
            .is_ok()
        });
        assert!(other, "another thread takes the lock while it is given back");
        assert!(!lease.holds(), "nothing is held until a font is asked for");
        let _ = lease.fonts().db().len();
        assert_eq!(
            current_writer().map(|(site, _)| site),
            Some("test::lease"),
            "`fonts` takes the lock again, under the lease's site"
        );
        drop(lease);
    }

    /// A panic inside a lease's `unlocked` closure poisons nothing and
    /// strands no record: the lock is not held while the closure runs
    /// (#308). Runs in a child process; see [`CHILD_SCENARIO_ENV`].
    #[test]
    fn test_a_panic_while_a_lease_is_unlocked_does_not_poison() {
        run_child_scenario("test_child_scenario_panic_while_unlocked", "UNLOCKED_SCENARIO_OK");
    }

    /// The child half of the test above. A no-op in an ordinary run.
    #[test]
    fn test_child_scenario_panic_while_unlocked() {
        if !is_child_for("test_child_scenario_panic_while_unlocked") {
            return;
        }
        let unwound = catch_unwind(AssertUnwindSafe(|| {
            let mut lease = FontSystemLease::new("test::unlocked_panic");
            let _ = lease.fonts().db().len();
            lease.unlocked(|| panic!("deliberate: work done unlocked dying"));
        }));
        assert!(unwound.is_err(), "the closure was supposed to panic");
        assert!(!font_system_poisoned(), "nothing was held to poison");
        drop(acquire_font_system_write("test::after_unlocked_panic"));
        println!("UNLOCKED_SCENARIO_OK");
    }

    /// A panic while holding the guard poisons every later acquire.
    /// Runs in a child process; see [`CHILD_SCENARIO_ENV`].
    #[test]
    fn test_panic_while_holding_poisons_later_acquires() {
        run_child_scenario("test_child_scenario_poisoning", "POISON_SCENARIO_OK");
    }

    /// The child half of the test above. A no-op in an ordinary run.
    #[test]
    fn test_child_scenario_poisoning() {
        if !is_child_for("test_child_scenario_poisoning") {
            return;
        }
        let poisoner = thread::spawn(|| {
            let _guard = acquire_font_system_write("test::poisoner");
            panic!("deliberate: a holder dying mid-mutation");
        });
        assert!(poisoner.join().is_err(), "the poisoner was supposed to panic");

        let message = panic_message(|| {
            let _ = acquire_font_system_write("test::victim");
        });
        assert!(message.contains("poisoned"), "unexpected message: {message}");
        let message = panic_message(|| {
            let _ = acquire_font_system_read("test::reading_victim");
        });
        assert!(message.contains("poisoned"), "unexpected message: {message}");
        // Poison never clears, so the non-blocking form does not
        // disguise it as contention: a `None` would only move the end
        // to the frame's next blocking acquire.
        let message = panic_message(|| {
            let _ = try_acquire_font_system_write("test::non_blocking_victim");
        });
        assert!(message.contains("poisoned"), "unexpected message: {message}");
        assert!(
            font_system_poisoned(),
            "the public query must agree with the helpers"
        );
        // And the refusals stranded no record: had one stayed behind,
        // this would read as re-entrant rather than poisoned.
        let message = panic_message(|| {
            let _ = acquire_font_system_write("test::after_the_refusals");
        });
        assert!(
            message.contains("poisoned") && !message.contains("re-entrant"),
            "unexpected message: {message}"
        );
        println!("POISON_SCENARIO_OK");
    }

    /// A guard taken and released by cleanup code that runs *during* an
    /// unwind does not poison the lock: the panic began before the
    /// guard existed, so it cannot have interrupted a mutation made
    /// under it. Runs in a child process, because the bug it guards
    /// against would poison this whole binary.
    #[test]
    fn test_acquire_during_an_unwind_does_not_poison() {
        run_child_scenario("test_child_scenario_acquire_during_unwind", "UNWIND_SCENARIO_OK");
    }

    /// The child half of the test above. A no-op in an ordinary run.
    #[test]
    fn test_child_scenario_acquire_during_unwind() {
        if !is_child_for("test_child_scenario_acquire_during_unwind") {
            return;
        }
        /// Takes and releases the font lock from its destructor, the way
        /// a cache flush or a log line in some `Drop` would.
        struct ShapesOnDrop;
        impl Drop for ShapesOnDrop {
            fn drop(&mut self) {
                assert!(thread::panicking(), "the scenario needs this to run mid-unwind");
                drop(acquire_font_system_write("test::cleanup_during_unwind"));
                drop(try_acquire_font_system_write("test::try_cleanup_during_unwind"));
            }
        }
        let unwinder = thread::spawn(|| {
            let _cleanup = ShapesOnDrop;
            panic!("deliberate: a panic that never touched the font lock");
        });
        assert!(unwinder.join().is_err(), "the unwinder was supposed to panic");
        assert!(
            !font_system_poisoned(),
            "a guard taken during an unwind poisoned the lock on release"
        );
        drop(acquire_font_system_write("test::after_the_unwind"));
        println!("UNWIND_SCENARIO_OK");
    }
}
