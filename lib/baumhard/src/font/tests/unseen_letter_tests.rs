// SPDX-License-Identifier: MPL-2.0

//! A letter no face has is seen (V1-B76.6, #456;
//! `vendor/cosmic-text/src/notdef.rs`): it is the box of the face that
//! lacks it, or the default face's where that one draws nothing for it,
//! and what is meant not to be seen stays unseen.

use cosmic_text::fontdb::ID;
use cosmic_text::{Buffer, FontSystem, Shaping, Weight, Wrap};

use super::shape_work_tests::{family_in, merging, private_font_system};
use crate::flow::tests::support::raster_box;
use crate::font::fallback::DEFAULT_FACE;
use crate::font::fonts::AppFont;
use crate::font::{Attrs, Family, LayoutGlyph, Metrics};

const SIZE: f32 = 20.0;

/// A font system of the default face and `font`'s, the default face's
/// family named for the generic one as the app names it; and `font`'s
/// family.
fn beside_the_default(font: AppFont) -> (FontSystem, String) {
    let (default, default_family) = DEFAULT_FACE;
    let mut fs = match font == default {
        true => private_font_system(&[default]),
        false => private_font_system(&[default, font]),
    };
    fs.db_mut().set_sans_serif_family(default_family);
    let family = family_in(&fs, font);
    (fs, family)
}

/// The glyphs of `text` in `attrs`, in order.
fn laid(fs: &mut FontSystem, attrs: &Attrs<'_>, text: &str) -> Vec<LayoutGlyph> {
    let metrics = Metrics::new(SIZE, 24.0);
    let mut buffer = Buffer::new_empty(metrics);
    buffer.set_wrap(Wrap::None);
    buffer.set_size(None, None);
    buffer.set_rich_text([(text, attrs.clone())], attrs, Shaping::Advanced, None);
    buffer.shape_until_scroll(fs, false);
    buffer.layout_runs().flat_map(|run| run.glyphs.to_vec()).collect()
}

/// What tells one drawn box from another: its face, its glyph, its
/// advance, and the box of its ink.
fn look(fs: &mut FontSystem, glyph: &LayoutGlyph) -> (ID, u16, f32, Option<(glam::Vec2, glam::Vec2)>) {
    (
        glyph.font_id,
        glyph.glyph_id,
        glyph.w,
        raster_box(fs, glyph, SIZE),
    )
}

/// The one glyph of `glyphs` that lies over `missing` in `text`.
fn over<'a>(glyphs: &'a [LayoutGlyph], text: &str, missing: &str) -> &'a LayoutGlyph {
    let at = text
        .find(missing)
        .expect("precondition: the text holds the letter");
    let over: Vec<_> = glyphs.iter().filter(|glyph| glyph.start == at).collect();
    assert_eq!(over.len(), 1, "precondition: {missing:?} is one glyph: {over:?}");
    over[0]
}

/// In every compiled face, at two weights, with and without letter
/// spacing, and with either merge, a letter no face has draws something:
/// what the face itself has for a missing letter, or, where that is
/// empty, exactly what the default face lays for the letter in text of
/// its own, which is the oracle. Each of the two is met, and the faces
/// with nothing of their own are those the ruling names, among others.
///
/// Controls, each red: no box laid (the letter draws nothing in the faces
/// named); every missing letter given the default face's (a face with a
/// box of its own loses it); the advance left as the face's; and no
/// letter spacing added. The default face's box is as wide at every
/// weight, so none shows at which weight its advance is read.
///
/// (No `do_*` twin: a font system a face.)
#[test]
fn test_a_letter_no_face_has_is_seen_in_every_face() {
    let (mut own, mut given) = (Vec::new(), Vec::new());
    for font in crate::flow::tests::flow_fuzz::every_face() {
        let (mut fs, family) = beside_the_default(font);
        let plain = Attrs::new();
        for (weight, spacing) in [(400, 0.0), (700, 0.0), (400, 0.25)] {
            let attrs = plain.clone().weight(Weight(weight)).letter_spacing(spacing);
            for missing in ["\u{4e00}", "\u{10fffe}"] {
                let text = format!("ab{missing}cd");
                let default = laid(&mut fs, &attrs.clone().family(Family::SansSerif), &text);
                let default = look(&mut fs, over(&default, &text, missing));
                assert_eq!(default.1, 0, "precondition: no face has {missing:?}");
                let of_face = attrs.clone().family(Family::Name(&family));
                for reference in [false, true] {
                    let glyphs = merging(reference, || laid(&mut fs, &of_face, &text));
                    let glyph = over(&glyphs, &text, missing);
                    let drawn = look(&mut fs, glyph);
                    assert!(drawn.3.is_some(), "{font:?}, {missing:?}: nothing is drawn");
                    let face_has_a_box = {
                        let id = fs.db().faces().map(|face| (face.id, &face.families));
                        let id = id
                            .filter(|(_, names)| names.iter().any(|(name, _)| *name == family))
                            .map(|(id, _)| id)
                            .next()
                            .expect("precondition: the face is held");
                        let mut of_its_own = glyph.clone();
                        of_its_own.font_id = id;
                        raster_box(&mut fs, &of_its_own, SIZE).map(|_| id)
                    };
                    match face_has_a_box {
                        Some(id) => {
                            assert_eq!(drawn.0, id, "{font:?}, {missing:?}: its own box");
                            own.push(font);
                        }
                        None => {
                            assert_eq!(drawn, default, "{font:?}, {missing:?}: the default face's box");
                            given.push(font);
                        }
                    }
                }
            }
        }
    }
    own.dedup();
    given.dedup();
    for named in [
        AppFont::GalatiaSIL,
        AppFont::MandalaOrnaments,
        AppFont::Skullphabet,
        AppFont::FasterOne,
        AppFont::African,
    ] {
        assert!(
            given.contains(&named),
            "precondition: {named:?} draws nothing: {given:?}"
        );
    }
    assert!(own.len() > 5, "precondition: other faces have a box: {own:?}");
}

/// What is meant not to be seen is laid as the face lays it, with no box:
/// a space, a control character, a joiner, a mark of direction, a
/// variation selector, a filler, and a format control, alone in a word and
/// after a letter no face has, which is one box with it or without it.
///
/// Control, red: every missing character taken for one to be seen.
///
/// (No `do_*` twin: it reads each glyph back from the rasterizer.)
#[test]
fn test_what_is_meant_not_to_be_seen_stays_unseen() {
    let (mut fs, family) = beside_the_default(AppFont::GalatiaSIL);
    let attrs = Attrs::new();
    let attrs = attrs.family(Family::Name(&family));
    let mut missing = 0;
    for hidden in
        "\u{20}\u{a0}\u{2003}\u{3000}\u{1}\u{7f}\u{80}\u{ad}\u{34f}\u{200b}\u{200c}\u{200d}\u{200e}\u{2060}\
                   \u{fe0e}\u{fe0f}\u{feff}\u{e0100}\u{115f}\u{1160}\u{3164}\u{ffa0}\u{2800}\u{fff9}\u{1bca0}"
            .chars()
    {
        for (word, boxes) in [
            (format!("a{hidden}b"), 0),
            (format!("{hidden}"), 0),
            (format!("a\u{4e00}{hidden}b"), 1),
        ] {
            let glyphs = laid(&mut fs, &attrs, &word);
            missing += glyphs.iter().filter(|glyph| glyph.glyph_id == 0).count() - boxes;
            let drawn = glyphs
                .iter()
                .filter(|glyph| glyph.glyph_id == 0 && raster_box(&mut fs, glyph, SIZE).is_some())
                .count();
            assert_eq!(drawn, boxes, "{word:?}: {glyphs:?}");
        }
    }
    assert!(missing > 0, "precondition: the face lacks some of them");
}

/// A cluster of several characters no face has is as many boxes as the
/// default face lays for it, and a mark the face has over a letter it
/// lacks leaves the letter its box.
///
/// Control, red: one box for a cluster at most.
///
/// (No `do_*` twin: it reads each glyph back from the rasterizer.)
#[test]
fn test_a_cluster_no_face_has_is_boxed_for_each_letter() {
    let (mut fs, family) = beside_the_default(AppFont::GalatiaSIL);
    let attrs = Attrs::new();
    let mut boxes = |family: Family<'_>, text: &str| {
        let glyphs = laid(&mut fs, &attrs.clone().family(family), text);
        glyphs
            .iter()
            .filter(|glyph| glyph.glyph_id == 0 && raster_box(&mut fs, glyph, SIZE).is_some())
            .count()
    };
    for (text, count) in [
        ("a\u{1f469}\u{200d}\u{1f4bb}b", 2),
        ("a\u{4e00}\u{301}b", 1),
        ("a\u{5d0}\u{5b8}b", 2),
    ] {
        assert_eq!(
            boxes(Family::SansSerif, text),
            count,
            "precondition, the default: {text:?}"
        );
        assert_eq!(boxes(Family::Name(&family), text), count, "{text:?}");
    }
}
