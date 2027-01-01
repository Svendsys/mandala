// SPDX-License-Identifier: MIT OR Apache-2.0

//! MANDALA PATCH (V1-B76, #456). Which faces can draw the clusters a run
//! still lacks, told from their character maps, so that the fallback loop
//! (`shape::shape_run`) does not ask a face to shape a run it can add
//! nothing to.
//!
//! The published loop shapes the whole run in every face, in fallback
//! order, until no cluster is missing. A letter no face has is never
//! found, so it cost one shaping in each face held.
//!
//! **The maps rule a face out and never in.** A missing cluster is turned
//! into what a face must have to draw it ([`Need`]), and a face that lacks
//! that is passed over. Any other face shapes the run as published, and
//! its shaping decides. So the faces shaped in, and the order of them, are
//! the published loop's with some left out that would have changed
//! nothing, and the run is drawn as it was. This rests on one property of
//! fonts: none turns the missing glyph into a glyph that draws.
//!
//! **Each face is asked about each letter once** ([`Coverage`]), and the
//! answer kept with the font system that holds the faces.

use alloc::{vec, vec::Vec};
use core::ops::Range;

use crate::{Font, FontSystem, HashMap};

/// A code point, with the variation selector right after it, if one is: a
/// face can map the two together and not the code point alone.
pub(crate) type Letter = (char, Option<char>);

/// The most letters a font system keeps answers for. At the next one all
/// are let go, and asked again when they are next wanted.
pub(crate) const MOST_LETTERS: usize = 16_384;

/// What the faces of one font system answered about letters. Its faces
/// must not change under it: the font system clears it when they may
/// ([`FontSystem::db_mut`], [`FontSystem::set_face_ranks`],
/// [`FontSystem::read_faces_again`]).
///
/// Holds at most [`MOST_LETTERS`] letters, each with two bits a face asked.
#[derive(Default)]
pub(crate) struct Coverage {
    /// The place of each face's bits in an [`Answers`], by when it was
    /// first asked about a letter.
    faces: HashMap<fontdb::ID, usize>,
    letters: HashMap<Letter, Answers>,
}

/// What has been answered about one letter.
#[derive(Default)]
struct Answers {
    /// Which faces were asked, and which of them have it: a bit for each.
    faces: Vec<(u64, u64)>,
    /// Whether no face has it, once every face was asked.
    nobody: Option<bool>,
}

impl Coverage {
    pub(crate) fn clear(&mut self) {
        self.faces.clear();
        self.letters.clear();
    }

    /// How many letters answers are kept for.
    pub(crate) fn letters(&self) -> usize {
        self.letters.len()
    }

    /// The answers about `letter`, made room for.
    fn answers(&mut self, letter: Letter) -> &mut Answers {
        if self.letters.len() >= MOST_LETTERS && !self.letters.contains_key(&letter) {
            self.letters.clear();
        }
        self.letters.entry(letter).or_default()
    }

    /// Whether `font` may draw `letter` ([`Font::maps`]), asked of it at
    /// most once and each time it is asked counted in `probes`.
    fn has(&mut self, font: &Font, letter: Letter, probes: &mut u64) -> bool {
        let next = self.faces.len();
        let face = *self.faces.entry(font.id()).or_insert(next);
        let (word, bit) = (face / 64, 1 << (face % 64));
        let answers = self.answers(letter);
        if answers.faces.len() <= word {
            answers.faces.resize(word + 1, (0, 0));
        }
        let (asked, has) = &mut answers.faces[word];
        if *asked & bit == 0 {
            *probes += 1;
            *asked |= bit;
            if font.maps(letter) {
                *has |= bit;
            }
        }
        *has & bit != 0
    }

    /// Whether it is known that no face has `letter`.
    fn nobody_has(&self, letter: Letter) -> bool {
        self.letters
            .get(&letter)
            .is_some_and(|answers| answers.nobody == Some(true))
    }

    /// Learn whether any face of `font_system` has `letter`, asking those
    /// not asked yet until one has. O(1) once it is known, and until then
    /// O(faces).
    fn ask_every_face(
        font_system: &mut FontSystem,
        letter: Letter,
        weight: fontdb::Weight,
        probes: &mut u64,
    ) {
        let answers = font_system.shape_buffer.coverage.answers(letter);
        if answers.nobody.is_some() {
            return;
        }
        if answers.faces.iter().any(|(_, has)| *has != 0) {
            answers.nobody = Some(false);
            return;
        }
        let ids: Vec<fontdb::ID> = font_system.db().faces().map(|face| face.id).collect();
        let nobody = !ids.into_iter().any(|id| {
            font_system
                .get_font(id, weight)
                .is_some_and(|font| font_system.shape_buffer.coverage.has(&font, letter, probes))
        });
        font_system.shape_buffer.coverage.answers(letter).nobody = Some(nobody);
    }
}

/// What a face must have to draw one missing cluster: a letter of each
/// set. With no set, nothing is known, and every face may draw it.
pub(crate) struct Need(Vec<Vec<Letter>>);

impl Need {
    /// Whether `font` may draw the cluster.
    pub(crate) fn may_be_met(&self, coverage: &mut Coverage, font: &Font, probes: &mut u64) -> bool {
        self.0
            .iter()
            .all(|set| set.iter().any(|&letter| coverage.has(font, letter, probes)))
    }

    /// Whether it is known that no face draws the cluster: of one set, no
    /// face has any letter.
    fn is_hopeless(&self, coverage: &Coverage) -> bool {
        self.0
            .iter()
            .any(|set| set.iter().all(|&letter| coverage.nobody_has(letter)))
    }

    /// Learn whether any face has what the cluster needs, so that
    /// [`Self::is_hopeless`] answers it from then on.
    pub(crate) fn settle(&self, font_system: &mut FontSystem, weight: fontdb::Weight, probes: &mut u64) {
        for &letter in self.0.iter().flatten() {
            Coverage::ask_every_face(font_system, letter, weight, probes);
        }
    }

    /// What `cluster` ([`cluster`]) needs, in text that runs right to left
    /// if `rtl`.
    #[cfg(feature = "swash")]
    fn of(cluster: &str, rtl: bool) -> Self {
        letters::need(cluster, rtl).map_or(Self(Vec::new()), Self)
    }

    /// Without `swash`'s character data nothing is told of a cluster.
    #[cfg(not(feature = "swash"))]
    fn of(_cluster: &str, _rtl: bool) -> Self {
        Self(Vec::new())
    }
}

/// What the clusters of `line`'s run `run` that start at `missing` need to
/// be drawn, those known to be drawn by no face left out: with none left,
/// no further face changes the run.
///
/// O(missing), and one analysis for each cluster that differs from those
/// before it.
pub(crate) fn needs(
    coverage: &Coverage,
    line: &str,
    run: Range<usize>,
    missing: &[usize],
    rtl: bool,
) -> Vec<Need> {
    let mut seen: HashMap<&str, ()> = HashMap::default();
    let mut needs = Vec::new();
    for &at in missing {
        let text = if at < run.start {
            None
        } else {
            line.get(at..run.end)
        };
        let Some(text) = text.filter(|text| !text.is_empty()) else {
            // Not a place shaping gives a cluster: nothing is known of it.
            return vec![Need(Vec::new())];
        };
        let cluster = cluster(text);
        if seen.insert(cluster, ()).is_none() {
            needs.push(Need::of(cluster, rtl));
        }
    }
    needs.retain(|need| !need.is_hopeless(coverage));
    needs
}

/// The start of `text` up to where its first character's cluster ends at
/// the latest: that character, the marks and joiners after it, and the
/// Hangul vowels and finals, which may compose with it or not. Marks with
/// no character before them may be shaped with the one after them, which
/// is taken in too; and so is a character too new to tell a mark by.
#[cfg(feature = "swash")]
fn cluster(text: &str) -> &str {
    let mut alone = text.chars().next().is_some_and(letters::is_mark);
    let mut follows = |c: char| {
        letters::is_mark(c)
            || letters::is_too_new(c)
            || c == '\u{200D}'
            || matches!(c, '\u{1160}'..='\u{11FF}')
            || core::mem::take(&mut alone)
    };
    let end = text.char_indices().skip(1).find(|&(_, c)| !follows(c));
    end.map_or(text, |(at, _)| &text[..at])
}

#[cfg(not(feature = "swash"))]
fn cluster(text: &str) -> &str {
    text
}

/// What a letter can be drawn through other than its own entry in a
/// character map, as harfrust has it: the parts it decomposes to and the
/// letters it composes to with the marks on it, the one it is mirrored
/// to, and the few it is replaced by.
#[cfg(feature = "swash")]
mod letters {
    use super::{Letter, Vec};
    use alloc::vec;
    use swash::text::{Category, Codepoint as _};

    /// Most characters of a cluster that is analyzed; of a longer one
    /// nothing is known.
    const LONGEST: usize = 16;

    /// Compositions `swash`'s tables lack and harfrust makes, or passes
    /// through: a first part, a second and what they make. Those newer
    /// than Unicode 13, then those that normalization never composes.
    #[rustfmt::skip]
    const COMPOSED: [(char, char, char); 24] = [
        ('\u{105D2}', '\u{307}', '\u{105C9}'), ('\u{105DA}', '\u{307}', '\u{105E4}'),
        ('\u{11382}', '\u{113C9}', '\u{11383}'), ('\u{11384}', '\u{113BB}', '\u{11385}'),
        ('\u{1138B}', '\u{113C2}', '\u{1138E}'), ('\u{11390}', '\u{113C9}', '\u{11391}'),
        ('\u{113C2}', '\u{113C2}', '\u{113C5}'), ('\u{113C2}', '\u{113B8}', '\u{113C7}'),
        ('\u{113C2}', '\u{113C9}', '\u{113C8}'), ('\u{1611E}', '\u{1611E}', '\u{16121}'),
        ('\u{1611E}', '\u{16129}', '\u{16122}'), ('\u{1611E}', '\u{1611F}', '\u{16123}'),
        ('\u{16129}', '\u{1611F}', '\u{16124}'), ('\u{1611E}', '\u{16120}', '\u{16125}'),
        ('\u{16121}', '\u{1611F}', '\u{16126}'), ('\u{16122}', '\u{1611F}', '\u{16127}'),
        ('\u{16121}', '\u{16120}', '\u{16128}'), ('\u{16D67}', '\u{16D67}', '\u{16D68}'),
        ('\u{16D63}', '\u{16D67}', '\u{16D69}'), ('\u{16D69}', '\u{16D67}', '\u{16D6A}'),
        ('\u{9AF}', '\u{9BC}', '\u{9DF}'),
        ('\u{1D158}', '\u{1D165}', '\u{1D15F}'), ('\u{1D1B9}', '\u{1D165}', '\u{1D1BB}'),
        ('\u{1D1BA}', '\u{1D165}', '\u{1D1BC}'),
    ];

    pub(super) fn is_mark(c: char) -> bool {
        matches!(
            c.category(),
            Category::NonspacingMark | Category::SpacingMark | Category::EnclosingMark
        )
    }

    /// Whether `swash` has no category for `c`, which it says as `Other`,
    /// where harfrust, whose tables are newer, may have it for a mark: it
    /// is assigned after Unicode 13. The ideographs are none, nor is
    /// anything from U+1F000 on, pictures and ideographs again.
    pub(super) fn is_too_new(c: char) -> bool {
        c < '\u{1F000}'
            && !matches!(c, '\u{3400}'..='\u{9FFF}')
            && c.category() == Category::Other
    }

    fn is_variation_selector(c: char) -> bool {
        matches!(c, '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}')
    }

    /// Whether harfrust draws nothing for `c` where a face lacks it.
    fn is_ignorable(c: char) -> bool {
        matches!(c, '\u{AD}' | '\u{34F}' | '\u{61C}' | '\u{17B4}'..='\u{17B5}' | '\u{180B}'..='\u{180F}'
            | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}'
            | '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}' | '\u{FFF0}'..='\u{FFF8}'
            | '\u{1D173}'..='\u{1D17A}' | '\u{E0000}'..='\u{E0FFF}')
    }

    /// The canonical composition of `a` and `b`.
    ///
    /// A Hangul syllable is made here: `swash` 0.2.10 makes an invalid
    /// `char` of some pairs of jamo.
    fn compose(a: char, b: char) -> Option<char> {
        let (first, second) = (u32::from(a), u32::from(b));
        match (first, second) {
            (0x1100..=0x1112, 0x1161..=0x1175) => {
                char::from_u32(0xAC00 + ((first - 0x1100) * 21 + (second - 0x1161)) * 28)
            }
            (0xAC00..=0xD7A3, 0x11A8..=0x11C2) if (first - 0xAC00) % 28 == 0 => {
                char::from_u32(first + second - 0x11A7)
            }
            (_, 0x1100..=0x11FF) => None,
            _ => COMPOSED
                .iter()
                .find(|row| (row.0, row.1) == (a, b))
                .map(|row| row.2)
                .or_else(|| char::compose(a, b)),
        }
    }

    /// The full canonical decomposition of `c`, added to `parts`.
    fn decompose(c: char, parts: &mut Vec<char>) {
        match COMPOSED.iter().find(|row| row.2 == c) {
            Some(&(a, b, _)) => {
                decompose(a, parts);
                decompose(b, parts);
            }
            None => parts.extend(c.decompose()),
        }
    }

    fn add(set: &mut Vec<char>, c: char) {
        if !set.contains(&c) {
            set.push(c);
        }
    }

    /// What a face must have to draw `cluster`, a letter of each set, or
    /// `None` where nothing is known.
    ///
    /// The first character is needed: itself, its first part, one it
    /// composes to, or one it is replaced by. So is each mark right after
    /// it that takes part in no composition, for a cluster with any glyph
    /// missing is missing. What a face lacks beyond that is for its
    /// shaping to say. Nothing is known with a character in it that may be
    /// a mark and may be none ([`is_too_new`]).
    pub(super) fn need(cluster: &str, rtl: bool) -> Option<Vec<Vec<Letter>>> {
        let chars: Vec<char> = cluster.chars().take(LONGEST + 1).collect();
        let first = *chars.first()?;
        if chars.len() > LONGEST || is_ignorable(first) || chars[1..].iter().any(|&c| is_too_new(c)) {
            return None;
        }

        let parts_of = |c: char| {
            let mut parts = Vec::new();
            decompose(c, &mut parts);
            parts
        };
        // A character is mirrored before it is composed with its marks.
        let mirrored = |c: char| if rtl { mirrors(c) } else { Vec::new() };
        let mut all = Vec::new();
        for c in chars.iter().flat_map(|&c| [vec![c], mirrored(c)].concat()) {
            add(&mut all, c);
            for part in parts_of(c) {
                add(&mut all, part);
            }
        }
        // Every composition of any two of them, and what takes part in one.
        let (mut made, mut used) = (Vec::new(), Vec::new());
        let mut next = 0;
        while next < all.len() {
            for other in 0..=next {
                for (a, b) in [(all[next], all[other]), (all[other], all[next])] {
                    if let Some(c) = compose(a, b) {
                        add(&mut all, c);
                        add(&mut made, c);
                        used.extend([a, b]);
                    }
                }
            }
            next += 1;
        }

        let mut base = Vec::new();
        for c in [vec![first], mirrored(first)].concat() {
            add(&mut base, c);
            add(&mut base, parts_of(c)[0]);
        }
        for c in made.into_iter().chain(stand_ins(first)) {
            add(&mut base, c);
        }
        let is_thai = |c: char| matches!(c, '\u{E00}'..='\u{E7F}');
        let thai = is_thai(first);
        let hebrew = matches!(first, '\u{590}'..='\u{5FF}' | '\u{FB1D}'..='\u{FB4F}');
        let marked = chars.len() > 1 || is_mark(first);
        // A mark moves these to the forms old fonts have for them.
        if thai && marked {
            base.extend(('\u{F700}'..='\u{F71A}').chain('\u{F884}'..='\u{F89E}'));
        }
        // And these have forms that are parts of one another, which
        // normalization never composes.
        if hebrew && (marked || parts_of(first).len() > 1) {
            base.extend('\u{FB1D}'..='\u{FB4F}');
        }

        let selected = |at: usize| {
            let selector = chars.get(at + 1).copied().filter(|&c| is_variation_selector(c));
            selector.map(|selector| (chars[at], Some(selector)))
        };
        let letters = |set: Vec<char>, at: usize| -> Vec<Letter> {
            set.into_iter().map(|c| (c, None)).chain(selected(at)).collect()
        };
        let mut sets = vec![letters(base, 0)];
        let in_cluster = |&(_, &c): &(usize, &char)| is_mark(c) || c == '\u{200D}';
        for (at, &mark) in chars.iter().enumerate().skip(1).take_while(in_cluster) {
            let parts = parts_of(mark);
            let composes = used.contains(&mark) || parts.iter().any(|part| used.contains(part));
            // A Thai mark is moved to such a form on any base.
            let other_form = thai || hebrew || is_thai(mark);
            if is_mark(mark) && !is_ignorable(mark) && !composes && !other_form {
                let mut set = vec![mark];
                add(&mut set, parts[0]);
                sets.push(letters(set, at));
            }
        }
        Some(sets)
    }

    /// What harfrust draws for `c` where a face lacks it.
    fn stand_ins(c: char) -> Vec<char> {
        match c {
            '\t' | '\u{A0}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}' => vec![' '],
            '\u{2011}' => vec!['\u{2010}'],
            '\u{E33}' => vec!['\u{E4D}'],
            '\u{EB3}' => vec!['\u{ECD}'],
            _ => Vec::new(),
        }
    }

    /// What harfrust may draw `c` as in text that runs right to left.
    fn mirrors(c: char) -> Vec<char> {
        let mut mirrors: Vec<char> = c.mirror().into_iter().collect();
        if matches!(c, '\u{2E55}'..='\u{2E5C}') {
            // Newer than `swash`'s tables, and each other's mirror.
            mirrors.extend('\u{2E55}'..='\u{2E5C}');
        }
        mirrors
    }
}
