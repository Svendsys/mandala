use crate::{Attrs, Font, FontMatchAttrs, HashMap, ShapeBuffer};
use alloc::boxed::Box;
use alloc::collections::BTreeSet;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::fmt;
use core::ops::{Deref, DerefMut};
use fontdb::{FaceInfo, Query, Style};
use skrifa::raw::{ReadError, TableProvider as _};
use skrifa::MetadataProvider;

// re-export fontdb and harfrust
pub use fontdb;
pub use harfrust;

use super::fallback::{Fallback, Fallbacks, MonospaceFallbackInfo, PlatformFallback};

// The fields are used in the derived Ord implementation for sorting fallback candidates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct FontMatchKey {
    pub(crate) not_emoji: bool,
    pub(crate) font_weight_diff: u16,
    pub(crate) font_stretch_diff: u16,
    pub(crate) font_style_diff: u8,
    pub(crate) font_weight: u16,
    pub(crate) font_stretch: u16,
    // MANDALA PATCH: decides before `id` ([`FontSystem::set_face_ranks`]).
    pub(crate) rank: u32,
    pub(crate) id: fontdb::ID,
    pub(crate) variable_weight_match: bool,
}

impl FontMatchKey {
    fn new(
        attrs: &Attrs,
        face: &FaceInfo,
        db: &fontdb::Database,
        rank: u32,
        // MANDALA PATCH: gains `face` where its file cannot be read.
        unread: &mut BTreeSet<fontdb::ID>,
    ) -> FontMatchKey {
        // TODO: smarter way of detecting emoji
        let not_emoji = !face.post_script_name.contains("Emoji");
        let font_weight_diff = attrs.weight.0.abs_diff(face.weight.0);

        let variable_weight_match = font_weight_diff != 0
            && db.with_face_data(face.id, |font_data, face_index| {
                let font_ref = skrifa::FontRef::from_index(font_data, face_index).ok()?;
                let axis = font_ref.axes().get_by_tag(skrifa::Tag::new(b"wght"))?;
                let w = attrs.weight.0 as f32;
                Some(w >= axis.min_value() && w <= axis.max_value())
            })
            // MANDALA PATCH: noted, see `unread`.
            .unwrap_or_else(|| {
                unread.insert(face.id);
                None
            }) == Some(true);
        let font_weight = face.weight.0;
        let font_stretch_diff = attrs.stretch.to_number().abs_diff(face.stretch.to_number());
        let font_stretch = face.stretch.to_number();
        let font_style_diff = match (attrs.style, face.style) {
            (Style::Normal, Style::Normal)
            | (Style::Italic, Style::Italic)
            | (Style::Oblique, Style::Oblique) => 0,
            (Style::Italic, Style::Oblique) | (Style::Oblique, Style::Italic) => 1,
            (Style::Normal, Style::Italic)
            | (Style::Normal, Style::Oblique)
            | (Style::Italic, Style::Normal)
            | (Style::Oblique, Style::Normal) => 2,
        };
        let id = face.id;
        FontMatchKey {
            not_emoji,
            font_weight_diff,
            font_stretch_diff,
            font_style_diff,
            font_weight,
            font_stretch,
            rank,
            id,
            variable_weight_match,
        }
    }
}

/// MANDALA PATCH: the face `query` picks, by rank ([`FontSystem::set_face_ranks`])
/// among the faces it cannot tell apart: those of the same family name,
/// stretch, slant and weight, of which [`fontdb::Database::query`] returns
/// the first it holds. Cost: that query and, where faces are ranked, one
/// more walk over the faces.
fn query_ranked(
    db: &fontdb::Database,
    ranks: &HashMap<fontdb::ID, u32>,
    query: &Query<'_>,
) -> Option<fontdb::ID> {
    let first = db.query(query)?;
    if ranks.is_empty() {
        return Some(first);
    }
    let picked = db.face(first)?;
    let bears = |face: &FaceInfo, name: &str| face.families.iter().any(|(own, _)| own == name);
    let name = query
        .families
        .iter()
        .map(|family| db.family_name(family))
        .find(|name| bears(picked, name))?;
    db.faces()
        .filter(|face| {
            (face.stretch, face.style, face.weight) == (picked.stretch, picked.style, picked.weight)
                && bears(face, name)
        })
        .map(|face| face.id)
        .min_by_key(|id| (ranks.get(id).copied().unwrap_or(0), *id))
}

struct FontCachedCodepointSupportInfo {
    supported: Vec<u32>,
    not_supported: Vec<u32>,
}

impl FontCachedCodepointSupportInfo {
    const SUPPORTED_MAX_SZ: usize = 512;
    const NOT_SUPPORTED_MAX_SZ: usize = 1024;

    fn new() -> Self {
        Self {
            supported: Vec::with_capacity(Self::SUPPORTED_MAX_SZ),
            not_supported: Vec::with_capacity(Self::NOT_SUPPORTED_MAX_SZ),
        }
    }

    #[inline(always)]
    fn unknown_has_codepoint(
        &mut self,
        font_codepoints: &[u32],
        codepoint: u32,
        supported_insert_pos: usize,
        not_supported_insert_pos: usize,
    ) -> bool {
        let ret = font_codepoints.contains(&codepoint);
        if ret {
            // don't bother inserting if we are going to truncate the entry away
            if supported_insert_pos != Self::SUPPORTED_MAX_SZ {
                self.supported.insert(supported_insert_pos, codepoint);
                self.supported.truncate(Self::SUPPORTED_MAX_SZ);
            }
        } else {
            // don't bother inserting if we are going to truncate the entry away
            if not_supported_insert_pos != Self::NOT_SUPPORTED_MAX_SZ {
                self.not_supported
                    .insert(not_supported_insert_pos, codepoint);
                self.not_supported.truncate(Self::NOT_SUPPORTED_MAX_SZ);
            }
        }
        ret
    }

    #[inline(always)]
    fn has_codepoint(&mut self, font_codepoints: &[u32], codepoint: u32) -> bool {
        match self.supported.binary_search(&codepoint) {
            Ok(_) => true,
            Err(supported_insert_pos) => match self.not_supported.binary_search(&codepoint) {
                Ok(_) => false,
                Err(not_supported_insert_pos) => self.unknown_has_codepoint(
                    font_codepoints,
                    codepoint,
                    supported_insert_pos,
                    not_supported_insert_pos,
                ),
            },
        }
    }
}

// MANDALA PATCH: the next `FontSystem::instance`.
static NEXT_INSTANCE: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(1);

/// Access to the system fonts.
pub struct FontSystem {
    /// MANDALA PATCH: this value's own number ([`FontSystem::instance`]).
    instance: u64,

    /// The locale of the system.
    locale: String,

    /// The underlying font database.
    db: fontdb::Database,

    /// MANDALA PATCH: each ranked face's rank
    /// ([`FontSystem::set_face_ranks`]).
    face_ranks: HashMap<fontdb::ID, u32>,

    /// MANDALA PATCH: the faces whose file could not be read, or held no
    /// font, when it was wanted ([`FontSystem::read_faces_again`]).
    unread: BTreeSet<fontdb::ID>,

    /// Cache for loaded fonts from the database.
    font_cache: HashMap<(fontdb::ID, fontdb::Weight), Option<Arc<Font>>>,

    /// Sorted unique ID's of all Monospace fonts in DB
    monospace_font_ids: Vec<fontdb::ID>,

    /// Sorted unique ID's of all Monospace fonts in DB per script.
    /// A font may support multiple scripts of course, so the same ID
    /// may appear in multiple map value vecs.
    per_script_monospace_font_ids: HashMap<[u8; 4], Vec<fontdb::ID>>,

    /// Cache for font codepoint support info
    font_codepoint_support_info_cache: HashMap<fontdb::ID, FontCachedCodepointSupportInfo>,

    /// Cache for font matches.
    font_matches_cache: HashMap<FontMatchAttrs, Arc<Vec<FontMatchKey>>>,

    /// Scratch buffer for shaping and laying out.
    pub(crate) shape_buffer: ShapeBuffer,

    /// Buffer for use in `FontFallbackIter`.
    pub(crate) monospace_fallbacks_buffer: BTreeSet<MonospaceFallbackInfo>,

    /// Cache for shaped runs
    #[cfg(feature = "shape-run-cache")]
    pub shape_run_cache: crate::ShapeRunCache,

    /// List of fallbacks
    pub(crate) dyn_fallback: Box<dyn Fallback>,

    /// List of fallbacks
    pub(crate) fallbacks: Fallbacks,
}

impl fmt::Debug for FontSystem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FontSystem")
            .field("locale", &self.locale)
            .field("db", &self.db)
            .finish_non_exhaustive()
    }
}

impl FontSystem {
    const FONT_MATCHES_CACHE_SIZE_LIMIT: usize = 256;
    /// Create a new [`FontSystem`], that allows access to any installed system fonts
    ///
    /// # Timing
    ///
    /// This function takes some time to run. On the release build, it can take up to a second,
    /// while debug builds can take up to ten times longer. For this reason, it should only be
    /// called once, and the resulting [`FontSystem`] should be shared.
    pub fn new() -> Self {
        Self::new_with_fonts(core::iter::empty())
    }

    /// Create a new [`FontSystem`] with a pre-specified set of fonts.
    pub fn new_with_fonts(fonts: impl IntoIterator<Item = fontdb::Source>) -> Self {
        let locale = Self::get_locale();
        log::debug!("Locale: {locale}");

        let mut db = fontdb::Database::new();

        Self::load_fonts(&mut db, fonts.into_iter());

        //TODO: configurable default fonts
        db.set_monospace_family("Noto Sans Mono");
        db.set_sans_serif_family("Open Sans");
        db.set_serif_family("DejaVu Serif");

        Self::new_with_locale_and_db_and_fallback(locale, db, PlatformFallback)
    }

    /// Create a new [`FontSystem`] with a pre-specified locale, font database and font fallback list.
    pub fn new_with_locale_and_db_and_fallback(
        locale: String,
        db: fontdb::Database,
        impl_fallback: impl Fallback + 'static,
    ) -> Self {
        let mut monospace_font_ids = db
            .faces()
            .filter(|face_info| {
                face_info.monospaced && !face_info.post_script_name.contains("Emoji")
            })
            .map(|face_info| face_info.id)
            .collect::<Vec<_>>();
        monospace_font_ids.sort();

        let mut per_script_monospace_font_ids: HashMap<[u8; 4], BTreeSet<fontdb::ID>> =
            HashMap::default();

        if cfg!(feature = "monospace_fallback") {
            for &id in &monospace_font_ids {
                db.with_face_data(id, |font_data, face_index| {
                    let face = skrifa::FontRef::from_index(font_data, face_index)?;
                    for script in face
                        .gpos()?
                        .script_list()?
                        .script_records()
                        .iter()
                        .chain(face.gsub()?.script_list()?.script_records().iter())
                    {
                        per_script_monospace_font_ids
                            .entry(script.script_tag().into_bytes())
                            .or_default()
                            .insert(id);
                    }
                    Ok::<_, ReadError>(())
                });
            }
        }

        let per_script_monospace_font_ids = per_script_monospace_font_ids
            .into_iter()
            .map(|(k, v)| (k, Vec::from_iter(v)))
            .collect();

        let fallbacks = Fallbacks::new(&impl_fallback, &[], &locale);

        Self {
            instance: NEXT_INSTANCE.fetch_add(1, core::sync::atomic::Ordering::Relaxed),
            locale,
            db,
            monospace_font_ids,
            per_script_monospace_font_ids,
            face_ranks: HashMap::default(),
            unread: BTreeSet::default(),
            font_cache: HashMap::default(),
            font_matches_cache: HashMap::default(),
            font_codepoint_support_info_cache: HashMap::default(),
            monospace_fallbacks_buffer: BTreeSet::default(),
            #[cfg(feature = "shape-run-cache")]
            shape_run_cache: crate::ShapeRunCache::default(),
            shape_buffer: ShapeBuffer::default(),
            dyn_fallback: Box::new(impl_fallback),
            fallbacks,
        }
    }

    /// Create a new [`FontSystem`] with a pre-specified locale and font database.
    pub fn new_with_locale_and_db(locale: String, db: fontdb::Database) -> Self {
        Self::new_with_locale_and_db_and_fallback(locale, db, PlatformFallback)
    }

    /// MANDALA PATCH (V1-B14, #304): a number no other `FontSystem` made
    /// in this process has, given when this one is made. A face id means a
    /// face only within one database, and every `FontSystem` is made with
    /// its database, so a cache keyed by face ids keys by this too: a
    /// value put in another's place, by assignment or `mem::swap`, brings
    /// its own number, and no entry kept for the other can answer it. (A
    /// database's ids are never reused, so `db_mut` keeps the number.)
    pub fn instance(&self) -> u64 {
        self.instance
    }

    /// Get the locale.
    pub fn locale(&self) -> &str {
        &self.locale
    }

    /// Get the database.
    pub const fn db(&self) -> &fontdb::Database {
        &self.db
    }

    /// Get a mutable reference to the database.
    pub fn db_mut(&mut self) -> &mut fontdb::Database {
        self.font_matches_cache.clear();
        // MANDALA PATCH: which faces draw a code point may change with it.
        self.shape_buffer.coverage.clear();
        &mut self.db
    }

    /// MANDALA PATCH (V1-B54, #402): give faces the ranks that decide
    /// between faces equal in everything else a match compares — emoji or
    /// not, weight, stretch and slant — lowest first; a face with no rank
    /// has 0. The id still decides between equal ranks, so with none given
    /// faces match as published, in the order they were loaded. `ranks`
    /// replaces every rank given before.
    ///
    /// Call it after changing the database's faces ([`Self::db_mut`]): it
    /// also lets go of what is kept for a face the database no longer
    /// holds, the loaded font among it, so such a face can no longer be
    /// drawn from this font system.
    ///
    /// Cost: one walk over the ranks and one over the kept fonts; every
    /// kept match list is dropped.
    pub fn set_face_ranks(&mut self, ranks: impl IntoIterator<Item = (fontdb::ID, u32)>) {
        self.font_matches_cache.clear();
        self.shape_buffer.coverage.clear();
        self.face_ranks = ranks.into_iter().collect();
        let held = |id: &fontdb::ID| self.db.face(*id).is_some();
        self.font_cache.retain(|(id, _), _| held(id));
        self.font_codepoint_support_info_cache
            .retain(|id, _| held(id));
        self.monospace_font_ids.retain(held);
        for ids in self.per_script_monospace_font_ids.values_mut() {
            ids.retain(held);
        }
        self.unread.retain(held);
        self.shape_buffer.forget_faces(held);
    }

    /// MANDALA PATCH (V1-B54, #402): whether some face's file could not be
    /// read when it was wanted, and has not been since. O(1).
    pub fn has_unread_faces(&self) -> bool {
        !self.unread.is_empty()
    }

    /// MANDALA PATCH (V1-B54, #402): note that the file of the face `id`
    /// could not be read, by a caller that read it through [`Self::db`], and
    /// keeps what it made without it until [`Self::read_faces_again`]
    /// answers the face. O(log n).
    pub fn note_unread(&mut self, id: fontdb::ID) {
        self.unread.insert(id);
    }

    /// MANDALA PATCH (V1-B54, #402): the faces whose file could not be read
    /// when it was wanted, and can be now. A failed load is kept, and so is
    /// a match made without the file, so such a face is not drawn, or not at
    /// the weights it has, however long its file has been back; for each one
    /// answered here both are let go. A face that still cannot be loaded is
    /// not answered, and is asked again at the next call.
    ///
    /// Cost: one read of each such face's file; when one is answered, every
    /// kept match list is dropped.
    #[cfg(feature = "std")]
    pub fn read_faces_again(&mut self) -> Vec<fontdb::ID> {
        let mut read = Vec::new();
        for id in core::mem::take(&mut self.unread) {
            let failed = |((face, _), font): (&(fontdb::ID, _), &Option<_>)| {
                *face == id && Option::is_none(font)
            };
            let loads = if self.font_cache.iter().any(failed) {
                // SAFETY: as in `get_font`, whose load this repeats.
                let shared = unsafe { self.db.make_shared_face_data(id) }.is_some();
                shared
                    && self
                        .db
                        .face(id)
                        .map(|face| face.weight)
                        .and_then(|weight| Font::new(&self.db, id, weight))
                        .is_some()
            } else {
                self.db.with_face_data(id, |_, _| ()).is_some()
            };
            if loads {
                read.push(id);
            } else if self.db.face(id).is_some() {
                self.unread.insert(id);
            }
        }
        if !read.is_empty() {
            self.font_cache
                .retain(|(id, _), font| font.is_some() || !read.contains(id));
            self.font_matches_cache.clear();
            self.shape_buffer.coverage.clear();
        }
        read
    }

    /// MANDALA PATCH: how many fonts, code point answers and shape plans
    /// are kept for the face `id`: what a test counts to hold that none is
    /// kept for one that is gone.
    #[doc(hidden)]
    pub fn kept_for(&self, id: fontdb::ID) -> [usize; 3] {
        [
            self.font_cache.keys().filter(|(face, _)| *face == id).count(),
            usize::from(self.font_codepoint_support_info_cache.contains_key(&id)),
            self.shape_buffer.plans_of(id),
        ]
    }

    /// Consume this [`FontSystem`] and return the locale and database.
    pub fn into_locale_and_db(self) -> (String, fontdb::Database) {
        (self.locale, self.db)
    }

    /// Get a font by its ID and weight.
    pub fn get_font(&mut self, id: fontdb::ID, weight: fontdb::Weight) -> Option<Arc<Font>> {
        self.font_cache
            .entry((id, weight))
            .or_insert_with(|| {
                #[cfg(feature = "std")]
                unsafe {
                    self.db.make_shared_face_data(id);
                }
                if let Some(font) = Font::new(&self.db, id, weight) {
                    Some(Arc::new(font))
                } else {
                    // MANDALA PATCH: see `read_faces_again`.
                    self.unread.insert(id);
                    log::warn!(
                        "failed to load font '{}'",
                        self.db.face(id)?.post_script_name
                    );
                    None
                }
            })
            .clone()
    }

    pub fn is_monospace(&self, id: fontdb::ID) -> bool {
        self.monospace_font_ids.binary_search(&id).is_ok()
    }

    pub fn get_monospace_ids_for_scripts(
        &self,
        scripts: impl Iterator<Item = [u8; 4]>,
    ) -> Vec<fontdb::ID> {
        let mut ret = scripts
            .filter_map(|script| self.per_script_monospace_font_ids.get(&script))
            .flat_map(|ids| ids.iter().copied())
            .collect::<Vec<_>>();
        ret.sort();
        ret.dedup();
        ret
    }

    #[inline(always)]
    pub fn get_font_supported_codepoints_in_word(
        &mut self,
        id: fontdb::ID,
        weight: fontdb::Weight,
        word: &str,
    ) -> Option<usize> {
        self.get_font(id, weight).map(|font| {
            let code_points = font.unicode_codepoints();
            let cache = self
                .font_codepoint_support_info_cache
                .entry(id)
                .or_insert_with(FontCachedCodepointSupportInfo::new);
            word.chars()
                .filter(|ch| cache.has_codepoint(code_points, u32::from(*ch)))
                .count()
        })
    }

    pub fn get_font_matches(&mut self, attrs: &Attrs<'_>) -> Arc<Vec<FontMatchKey>> {
        // Clear the cache first if it reached the size limit
        if self.font_matches_cache.len() >= Self::FONT_MATCHES_CACHE_SIZE_LIMIT {
            log::trace!("clear font mache cache");
            self.font_matches_cache.clear();
        }

        self.font_matches_cache
            //TODO: do not create AttrsOwned unless entry does not already exist
            .entry(attrs.into())
            .or_insert_with(|| {
                #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
                let now = std::time::Instant::now();

                // MANDALA PATCH: by rank (`FontSystem::set_face_ranks`)
                // before id, here and in the query below.
                let rank = |id| self.face_ranks.get(&id).copied().unwrap_or(0);
                let mut font_match_keys = self
                    .db
                    .faces()
                    .map(|face| FontMatchKey::new(attrs, face, &self.db, rank(face.id), &mut self.unread))
                    .collect::<Vec<_>>();

                // Sort so we get the keys with weight_offset=0 first
                font_match_keys.sort();

                // db.query is better than above, but returns just one font
                let query = Query {
                    families: &[attrs.family],
                    weight: attrs.weight,
                    stretch: attrs.stretch,
                    style: attrs.style,
                };

                if let Some(id) = query_ranked(&self.db, &self.face_ranks, &query) {
                    if let Some(i) = font_match_keys
                        .iter()
                        .enumerate()
                        .find(|(_i, key)| key.id == id)
                        .map(|(i, _)| i)
                    {
                        // if exists move to front
                        let match_key = font_match_keys.remove(i);
                        font_match_keys.insert(0, match_key);
                    } else if let Some(face) = self.db.face(id) {
                        // else insert in front
                        let match_key = FontMatchKey::new(attrs, face, &self.db, rank(id), &mut self.unread);
                        font_match_keys.insert(0, match_key);
                    } else {
                        log::error!("Could not get face from db, that should've been there.");
                    }
                }

                #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
                {
                    let elapsed = now.elapsed();
                    log::debug!("font matches for {attrs:?} in {elapsed:?}");
                }

                Arc::new(font_match_keys)
            })
            .clone()
    }

    #[cfg(feature = "std")]
    fn get_locale() -> String {
        sys_locale::get_locale().unwrap_or_else(|| {
            log::warn!("failed to get system locale, falling back to en-US");
            String::from("en-US")
        })
    }

    #[cfg(not(feature = "std"))]
    fn get_locale() -> String {
        String::from("en-US")
    }

    #[cfg(feature = "std")]
    fn load_fonts(db: &mut fontdb::Database, fonts: impl Iterator<Item = fontdb::Source>) {
        #[cfg(not(target_arch = "wasm32"))]
        let now = std::time::Instant::now();

        db.load_system_fonts();

        for source in fonts {
            db.load_font_source(source);
        }

        #[cfg(not(target_arch = "wasm32"))]
        log::debug!(
            "Parsed {} font faces in {}ms.",
            db.len(),
            now.elapsed().as_millis()
        );
    }

    #[cfg(not(feature = "std"))]
    fn load_fonts(db: &mut fontdb::Database, fonts: impl Iterator<Item = fontdb::Source>) {
        for source in fonts {
            db.load_font_source(source);
        }
    }
}

/// A value borrowed together with an [`FontSystem`]
#[derive(Debug)]
pub struct BorrowedWithFontSystem<'a, T> {
    pub(crate) inner: &'a mut T,
    pub(crate) font_system: &'a mut FontSystem,
}

impl<T> Deref for BorrowedWithFontSystem<'_, T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        self.inner
    }
}

impl<T> DerefMut for BorrowedWithFontSystem<'_, T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.inner
    }
}
