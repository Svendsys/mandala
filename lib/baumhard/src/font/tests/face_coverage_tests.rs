// SPDX-License-Identifier: MPL-2.0

//! Which faces the shaper asks to draw what a run still lacks (V1-B76,
//! #456; `vendor/cosmic-text/src/coverage.rs`). The published loop shapes
//! such a run in every face held, so text of a script with no font costs
//! its letters times the faces. The patched one reads each face's
//! character map first, each letter of each face once, and passes over a
//! face that has nothing the run lacks.
//!
//! That the text is drawn as the published loop draws it is held by
//! `font::tests::shape_work_tests`, whose oracle and random differential
//! shape both ways. Here are the counted steps
//! ([`cosmic_text::ShapeWork`]), what bounds the kept answers, and that no
//! face is passed over for a cluster it draws.

use cosmic_text::fontdb::Weight;
use cosmic_text::mandala_test_hooks::{letters_kept, passes_over};
use cosmic_text::{FontSystem, ShapeWork};

use super::shape_work_tests::{family_in, glyph_ids, merging, private_font_system, shaped_in_family};
use crate::font::fonts::AppFont;

/// Words no compiled face draws whole, a kind of cluster each: letters
/// alone, one with a combining mark, one with a variation selector, a
/// conjunct, a keycap, and emoji joined into one. None begins with a
/// letter of one before it, so that each has something left to ask.
pub const UNDRAWN_WORDS: [&str; 7] = [
    "\u{4e00}\u{4e8c}\u{4e09}",
    "\u{ac00}\u{b098}",
    "\u{4e03}\u{0301}",
    "\u{845b}\u{e0100}",
    "\u{0995}\u{09cd}\u{09b7}\u{09bf}",
    "1\u{20e3}",
    "\u{1f9d1}\u{200d}\u{1f9bd}",
];

/// The face the words are set in, and one more: a font system of few
/// faces.
const FEW: [AppFont; 2] = [AppFont::GalatiaSIL, AppFont::MandalaOrnaments];

/// `text` in the first face of [`FEW`], shaped in `fs`: its glyph ids,
/// and the shaper's work.
fn work_of(fs: &mut FontSystem, text: &str) -> (Vec<u16>, ShapeWork) {
    let family = family_in(fs, FEW[0]);
    let (buffer, work) = shaped_in_family(fs, &family, text);
    (glyph_ids(&buffer), work)
}

#[test]
fn test_text_no_face_draws_is_shaped_as_often_with_few_faces_as_with_many() {
    do_text_no_face_draws_is_shaped_as_often_with_few_faces_as_with_many();
}

/// Each of [`UNDRAWN_WORDS`], the first time a font system meets it, is
/// shaped as often, and the same bytes of it, in a font system of two
/// faces as in one of every compiled face, and in no fallback face; what
/// grows with the faces is the questions to their character maps, for
/// each face one a letter at most and one for what the letter decomposes
/// to. The second time no face is asked, nor taken in its turn to be
/// passed over. The preconditions: the word has a cluster no face draws,
/// and the published loop shapes it in more faces where there are more.
///
/// Controls, each red: no face passed over; the answers not kept; and
/// what no face has not noted (`Need::settle`), which leaves every face
/// to be taken again the second time.
pub fn do_text_no_face_draws_is_shaped_as_often_with_few_faces_as_with_many() {
    let every_face = crate::flow::tests::flow_fuzz::every_face();
    let (mut few, mut many) = (private_font_system(&FEW), private_font_system(&every_face));
    let faces = [&few, &many].map(|fs| fs.db().faces().count() as u64);
    for word in UNDRAWN_WORDS {
        let published = merging(true, || [work_of(&mut few, word), work_of(&mut many, word)]);
        assert!(
            published[1].0.contains(&0),
            "precondition: some cluster of {word:?} is drawn by no compiled face"
        );
        let [few_rounds, many_rounds] = [0, 1].map(|i| published[i].1.fallback_rounds);
        assert!(
            few_rounds > 0 && many_rounds > 10 * few_rounds,
            "precondition: the published loop shapes {word:?} in every face: {few_rounds} and {many_rounds}"
        );

        let first = [work_of(&mut few, word).1, work_of(&mut many, word).1];
        let shaped = first.map(|work| (work.shapes, work.bytes_shaped, work.fallback_rounds));
        assert_eq!(
            shaped[0], shaped[1],
            "{word:?}: shapings, bytes shaped and fallback faces, with {} faces and with {}",
            faces[0], faces[1]
        );
        assert_eq!(shaped[1].2, 0, "{word:?} is shaped in a fallback face");
        let letters = word.chars().count() as u64;
        for (work, faces) in first.iter().zip(faces) {
            assert!(
                work.coverage_probes > 0 && work.coverage_probes <= 2 * letters * faces,
                "{word:?}: {} questions of {faces} faces about {letters} letters",
                work.coverage_probes
            );
        }
        let again = [work_of(&mut few, word).1, work_of(&mut many, word).1];
        assert_eq!(
            again.map(|work| (work.coverage_probes, work.fallback_faces)),
            [(0, 0); 2],
            "{word:?}: that no face draws it is kept, so the second time none is asked or taken"
        );
    }
}

#[test]
fn test_a_word_is_shaped_once_for_each_script_a_face_draws_of_it() {
    do_a_word_is_shaped_once_for_each_script_a_face_draws_of_it();
}

/// A word of letters some faces draw and some letters none does is shaped
/// in the faces that draw some of it, and in no other: an alef, a ka and
/// an ideograph in a Latin face, with every compiled face held, take two
/// fallback faces, and the same two again, where the published loop shapes
/// the word in every face, both times.
///
/// Controls, each red: no face passed over; the answers not kept.
pub fn do_a_word_is_shaped_once_for_each_script_a_face_draws_of_it() {
    let mut fs = private_font_system(&crate::flow::tests::flow_fuzz::every_face());
    let word = "a\u{05d0}\u{0915}\u{4e00}";
    let (published, work) = merging(true, || work_of(&mut fs, word));
    assert!(
        work.fallback_rounds > 20,
        "precondition: the published loop shapes the word in every face: {} of them",
        work.fallback_rounds
    );
    for time in ["first", "second"] {
        let (glyphs, work) = work_of(&mut fs, word);
        assert_eq!(glyphs, published, "the {time} time, drawn as published");
        assert_eq!(
            glyphs.iter().filter(|&&glyph| glyph == 0).count(),
            1,
            "precondition: no face draws the ideograph alone: {glyphs:?}"
        );
        assert_eq!(
            work.fallback_rounds, 2,
            "the {time} time: a face for the alef and one for the ka"
        );
        let asked = work.coverage_probes > 0;
        assert_eq!(asked, time == "first", "the {time} time: {work:?}");
    }
}

#[test]
fn test_the_answers_kept_are_bounded_and_go_with_the_faces() {
    do_the_answers_kept_are_bounded_and_go_with_the_faces();
}

/// A font system asked about more distinct letters than it keeps answers
/// for never keeps more than that many (B76.3), still answers a letter it
/// has let go, and keeps none once its database is handed out to change
/// or its faces are ranked anew.
///
/// Controls, each red: no bound (16,896 letters kept); the answers left
/// in `FontSystem::db_mut`; and in `FontSystem::set_face_ranks`. That
/// `FontSystem::read_faces_again` lets them go is held by
/// `tests/installed_fonts.rs`.
pub fn do_the_answers_kept_are_bounded_and_go_with_the_faces() {
    let mut fs = private_font_system(&FEW[..1]);
    let face = fs.db().faces().next().expect("precondition: one face").id;
    let ask = |fs: &mut FontSystem, line: &str| {
        let starts: Vec<usize> = line.char_indices().map(|(at, _)| at).collect();
        passes_over(fs, face, line, 0, line.len(), &starts, false, Weight::NORMAL)
    };
    let most = letters_kept(&fs).1;
    let letters: Vec<char> = ('\u{4e00}'..='\u{9fff}').collect();
    assert!(
        letters.len() > most,
        "precondition: more letters are asked about than {most}"
    );
    let mut kept = 0;
    for chunk in letters.chunks(512) {
        let line: String = chunk.iter().collect();
        assert_eq!(ask(&mut fs, &line), Some(true), "a Latin face has no ideograph");
        let now = letters_kept(&fs).0;
        assert!(now <= most, "{now} letters kept, over the most, {most}");
        kept = kept.max(now);
    }
    assert!(kept > most / 2, "precondition: the answers are kept: {kept}");
    assert_eq!(ask(&mut fs, "\u{4e00}a"), Some(false), "it has the letter a");

    fs.db_mut();
    assert_eq!(letters_kept(&fs).0, 0, "the database may have changed");
    ask(&mut fs, "a");
    assert_eq!(letters_kept(&fs).0, 1, "precondition: an answer is kept again");
    fs.set_face_ranks([]);
    assert_eq!(letters_kept(&fs).0, 0, "the faces were ranked anew");
}

#[test]
fn test_a_place_that_is_no_cluster_passes_over_no_face() {
    do_a_place_that_is_no_cluster_passes_over_no_face();
}

/// A missing place shaping does not give a cluster — before the run, at
/// its end, or within a character — tells nothing of what a face needs,
/// so no face is passed over for it, and the published reasoning decides
/// (#304 review, shape.rs:757). The precondition: for the ideograph alone
/// the face is passed over.
///
/// Control: such a place skipped rather than answered, red.
pub fn do_a_place_that_is_no_cluster_passes_over_no_face() {
    let mut fs = private_font_system(&FEW[..1]);
    let face = fs.db().faces().next().expect("precondition: one face").id;
    let line = "ab\u{4e00}cd";
    let mut ask = |missing: &[usize]| passes_over(&mut fs, face, line, 2, 5, missing, false, Weight::NORMAL);
    assert_eq!(
        ask(&[2]),
        Some(true),
        "precondition: a Latin face has no ideograph"
    );
    for (what, place) in [
        ("before the run", 1),
        ("within a character", 3),
        ("at the end", 5),
    ] {
        assert_eq!(ask(&[2, place]), Some(false), "a missing place {what}");
    }
}

/// What each letter of `bases` is shaped with, in
/// `test_no_face_is_passed_over_for_a_cluster_it_draws`: nothing, a mark
/// it composes with or not, two in either order, a variation selector,
/// joiners, and a mark of another script.
#[cfg(test)]
const FOLLOWERS: [&str; 16] = [
    "",
    "\u{0301}",
    "\u{0308}",
    "\u{0323}",
    "\u{0323}\u{0308}",
    "\u{0308}\u{0323}",
    "\u{0338}",
    "\u{20e3}",
    "\u{fe0f}",
    "\u{fe0f}\u{20e3}",
    "\u{fe00}",
    "\u{200d}\u{1f4bb}",
    "\u{05bc}",
    "\u{093c}",
    "\u{0e33}",
    "\u{1161}\u{11a8}",
];

/// No compiled face is passed over for a cluster that face draws
/// (B76.2): each letter of a few from every script the shaper treats
/// apart, with each of [`FOLLOWERS`], alone and after U+202E, and each
/// word of `shape_work_tests::FRAGMENTS`, is shaped in each compiled face
/// with no other held, and where it draws the cluster whole, its character
/// map does not rule the face out. Held to have said something: most clusters a face
/// does not draw are passed over.
///
/// Controls, each red: what is drawn in a missing letter's stead left out;
/// a letter's first part; the guard for a cluster begun by a character drawn as
/// nothing; and a mark that composes asked for as one that does not.
///
/// (No `do_*` twin: it shapes some thousand clusters in every face.)
#[test]
fn test_no_face_is_passed_over_for_a_cluster_it_draws() {
    let bases = "aeIoU\u{e9}\u{1ed9}\u{3b1}\u{1fb3}\u{438}\u{439}\u{5d0}\u{5e9}\u{fb2a}\u{627}\u{622}\u{628}\u{915}\u{958}\
                 \u{9ac}\u{9df}\u{9cb}\u{b95}\u{bca}\u{d2e}\u{e01}\u{e33}\u{e81}\u{eb3}\u{f40}\u{f69}\u{1000}\u{1780}\
                 \u{1100}\u{ac00}\u{ac01}\u{3042}\u{304c}\u{4e00}\u{f900}(<\u{ab}\u{2200}\u{2260}\u{2e55}\u{2011}\u{2126}1#\
                 \u{2726}\u{2764}\u{1f338}\u{1f468}\u{13000}\u{10fffe}\u{301}\u{200d}";
    let words: Vec<String> = bases
        .chars()
        .flat_map(|base| FOLLOWERS.map(|follower| format!("{base}{follower}")))
        .chain(super::shape_work_tests::FRAGMENTS.iter().map(ToString::to_string))
        .flat_map(|word| [format!("\u{202e}{word}"), word])
        .collect();
    let (mut drawn, mut passed, mut asked) = (0, 0, 0);
    let mut wrong = Vec::new();
    for app_font in crate::flow::tests::flow_fuzz::every_face() {
        let mut fs = private_font_system(&[app_font]);
        let (face, family) = {
            let face = fs.db().faces().next().expect("precondition: one face").id;
            (face, family_in(&fs, app_font))
        };
        for word in &words {
            let (buffer, _) = merging(true, || shaped_in_family(&mut fs, &family, word));
            // Each cluster's range, whether it runs right to left, and
            // whether it is drawn.
            let mut clusters: Vec<(usize, bool, bool)> = Vec::new();
            for glyph in buffer.layout_runs().flat_map(|run| run.glyphs.iter()) {
                let draws = glyph.glyph_id != 0;
                match clusters.iter_mut().find(|cluster| cluster.0 == glyph.start) {
                    Some(cluster) => cluster.2 &= draws,
                    None => clusters.push((glyph.start, glyph.level.is_rtl(), draws)),
                }
            }
            for (start, rtl, draws) in clusters {
                // The run a cluster lies in ends at a blank at the latest.
                let end = word[start..]
                    .char_indices()
                    .skip(1)
                    .find(|(_, c)| c.is_whitespace())
                    .map_or(word.len(), |(at, _)| start + at);
                let over = passes_over(&mut fs, face, word, start, end, &[start], rtl, Weight::NORMAL);
                match (draws, over) {
                    (true, Some(true)) => wrong.push(format!("{app_font:?}: {word:?} at {start}")),
                    (true, _) => drawn += 1,
                    (false, Some(true)) => passed += 1,
                    (false, _) => asked += 1,
                }
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} passed over though drawn: {wrong:#?}",
        wrong.len()
    );
    assert!(
        drawn > 1_000 && passed > 10 * asked,
        "precondition: faces draw clusters ({drawn}), and are passed over for most they do not ({passed}, {asked} asked)"
    );
}

/// A face that holds a letter in another form than the text has it is
/// not passed over (B76.2): the shaper composes and decomposes letters,
/// mirrors them in text that runs right to left, and puts other letters
/// in place of a few, so a face without the letter itself can draw it.
/// Each text is set in a face with none of its letters, beside one whose
/// character map holds only the letters given ([`test_hosts::mapping_only`]);
/// that one draws it, as the published loop has it.
///
/// Controls, each red, in `vendor/cosmic-text/src/coverage.rs`: no
/// compositions; the jamo not taken into the cluster; the Thai and Hebrew
/// forms left out; no longest cluster; no letter mapped together with its
/// selector; no mirrored letter; a mark with no base read alone; the
/// table `COMPOSED` not read; and, each for its cases alone, a mirrored
/// letter not composed, the Hebrew forms left out of one letter, a mark
/// newer than `swash`'s tables read as no mark, and a Thai mark asked for
/// as itself.
///
/// (No `do_*` twin: it builds a font system a text.)
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn test_a_face_with_a_letter_in_another_form_is_not_passed_over() {
    use crate::util::test_hosts;
    use cosmic_text::fontdb::Source;
    let long = format!("a{}\u{301}", "\u{334}".repeat(17));
    let cases: [(&str, &str, &[&str]); 23] = [
        ("a base and a mark as one letter", "a\u{301}", &["\u{e1}"]),
        ("the same in text right to left", "\u{202e}a\u{301}", &["\u{e1}"]),
        (
            "a base and the second of two marks",
            "s\u{323}\u{307}",
            &["\u{1e63}", "\u{1e69}"],
        ),
        ("a letter as its parts", "\u{1e69}", &["s", "\u{323}", "\u{307}"]),
        ("jamo as a syllable", "\u{1100}\u{1161}\u{11a8}", &["\u{ac01}"]),
        (
            "a syllable as jamo",
            "\u{ac01}",
            &["\u{1100}", "\u{1161}", "\u{11a8}"],
        ),
        (
            "a letter newer than the tables",
            "\u{105d2}\u{307}",
            &["\u{105c9}"],
        ),
        ("its parts", "\u{105c9}", &["\u{105d2}", "\u{307}"]),
        ("a Hebrew letter with its dot", "\u{5e9}\u{5c1}", &["\u{fb2a}"]),
        (
            "a Thai letter without its foot",
            "\u{e0d}\u{e38}",
            &["\u{f70f}", "\u{e38}"],
        ),
        ("a letter and its variation", "\u{4e00}\u{fe00}", &["\u{4e00}"]),
        (
            "the two mapped together only",
            "\u{4e00}\u{fe00}",
            &["\u{4e00}\u{fe00}"],
        ),
        (
            "a mark before its base, right to left",
            "\u{202e}\u{301}a",
            &["\u{e1}"],
        ),
        ("a mirrored bracket", "\u{202e}\u{2045}", &["\u{2046}"]),
        ("a hyphen that does not break", "\u{2011}", &["\u{2010}"]),
        ("a wide space", "\u{2003}", &[" "]),
        (
            "a mark after what draws nothing",
            "\u{ad}\u{301}",
            &[" ", "\u{301}"],
        ),
        (
            "a letter under more marks than are read",
            &long,
            &["\u{e1}", "\u{334}"],
        ),
        (
            "a mirrored sign and its stroke as one",
            "\u{202e}\u{22a3}\u{338}",
            &["\u{22a2}", "\u{22ac}"],
        ),
        (
            "a Hebrew letter with two dots, as one with a dot and the other",
            "\u{fb2c}",
            &["\u{fb49}", "\u{5c1}"],
        ),
        (
            "the same with the other dot",
            "\u{fb2d}",
            &["\u{fb49}", "\u{5c2}"],
        ),
        (
            "a letter and the second of two marks, the first a new one",
            "E\u{1ace}\u{330}",
            &["\u{1e1a}", "\u{1ace}"],
        ),
        (
            "a Thai mark moved aside on what is no Thai letter",
            "\u{1f491}\u{200d}\u{e38}",
            &["\u{1f491}", "\u{f718}"],
        ),
    ];
    let (mut wrong, mut unfit) = (Vec::new(), Vec::new());
    for (what, text, letters) in cases {
        let mut fs = private_font_system(&FEW[1..]);
        let family = family_in(&fs, FEW[1]);
        let alone = glyph_ids(&shaped_in_family(&mut fs, &family, text).0);
        assert!(
            alone.contains(&0),
            "precondition: {what}: the first face lacks it: {alone:?}"
        );
        let face = test_hosts::mapping_only(&test_hosts::hebrew(), letters);
        fs.db_mut()
            .load_font_source(Source::Binary(std::sync::Arc::new(face)));
        let mut shaped = || glyph_ids(&shaped_in_family(&mut fs, &family, text).0);
        let published = merging(true, &mut shaped);
        if published.contains(&0) {
            unfit.push(format!("{what}: {published:?}"));
        }
        let ours = shaped();
        if ours != published {
            wrong.push(format!("{what}: {ours:?}, not {published:?}"));
        }
    }
    assert!(
        unfit.is_empty(),
        "precondition: the second face draws it: {unfit:#?}"
    );
    assert!(wrong.is_empty(), "drawn otherwise than published: {wrong:#?}");
}
