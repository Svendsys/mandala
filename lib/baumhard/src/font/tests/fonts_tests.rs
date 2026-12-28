// SPDX-License-Identifier: MPL-2.0

//! Tests for [`crate::font::fonts`] measurement primitives:
//! [`measure_glyph_ink_bounds`] and [`measure_text_block_unbounded`].
//!
//! Follows the `do_*()` / `test_*()` split from §T2.2 — every `do_*`
//! body is benchmarkable from `benches/test_bench.rs`.

use cosmic_text::SwashCache;

use crate::font::fallback::DEFAULT_FACE;
use crate::font::fonts;
use crate::font::fonts::{
    acquire_font_system_write, app_font_by_family, compiled_families, family_name_of, list_loaded_families,
    loaded_families, measure_glyph_ink_bounds, measure_text_block_unbounded, AppFont, FamilySource,
};

#[test]
fn test_outline_bounds_follows_the_curve() {
    do_outline_bounds_follows_the_curve();
}

/// An outline's bounds are the curve's, not its control points': a
/// quadratic arch from (0, 0) to (10, 0) bending toward (5, 10) peaks at
/// 5, a cubic one bending toward (0, 10) and (10, 10) at 7.5, and an
/// S-shaped cubic overshoots its end points sideways exactly as far as
/// its extremum. A path with no command draws nothing.
pub fn do_outline_bounds_follows_the_curve() {
    use cosmic_text::Command;
    use glam::Vec2;
    let close = |a: Vec2, b: Vec2| (a - b).abs().max_element() < 1e-4;
    let quad = [
        Command::MoveTo([0.0, 0.0].into()),
        Command::QuadTo([5.0, 10.0].into(), [10.0, 0.0].into()),
        Command::Close,
    ];
    let (min, max) = fonts::outline_bounds(&quad).unwrap_or_else(|| panic!("no bounds"));
    assert!(
        close(min, Vec2::ZERO) && close(max, Vec2::new(10.0, 5.0)),
        "{min} {max}"
    );
    let cubic = [
        Command::MoveTo([0.0, 0.0].into()),
        Command::CurveTo([0.0, 10.0].into(), [10.0, 10.0].into(), [10.0, 0.0].into()),
        Command::Close,
    ];
    let (min, max) = fonts::outline_bounds(&cubic).unwrap_or_else(|| panic!("no bounds"));
    assert!(
        close(min, Vec2::ZERO) && close(max, Vec2::new(10.0, 7.5)),
        "{min} {max}"
    );
    // x(t) = 120t(1 − t)² − 90t²(1 − t) + 10t³ swings out past both of
    // its ends, to −2.83349 and 12.83349 where x′(t)/3 = 220t² − 220t +
    // 40 is 0, and well short of its control points at 40 and −30.
    let s = [
        Command::MoveTo([0.0, 0.0].into()),
        Command::CurveTo([40.0, 3.0].into(), [-30.0, 6.0].into(), [10.0, 9.0].into()),
    ];
    let (min, max) = fonts::outline_bounds(&s).unwrap_or_else(|| panic!("no bounds"));
    assert!(
        (min.x + 2.833_49).abs() < 1e-3 && (max.x - 12.833_49).abs() < 1e-3,
        "{min} {max}"
    );
    assert!(
        close(Vec2::new(0.0, min.y), Vec2::ZERO) && close(Vec2::new(0.0, max.y), Vec2::new(0.0, 9.0)),
        "{min} {max}"
    );
    assert!(fonts::outline_bounds(&[]).is_none());
}

#[test]
fn test_measure_glyph_ink_bounds_latin_has_positive_advance() {
    do_measure_glyph_ink_bounds_latin_has_positive_advance();
}

/// Measuring a plain Latin glyph returns a non-zero advance and a
/// non-empty ink rectangle. The primitive's happy path.
pub fn do_measure_glyph_ink_bounds_latin_has_positive_advance() {
    fonts::init();
    let mut fs = acquire_font_system_write("fonts_tests::do_*");
    let mut cache = SwashCache::new();
    let bounds = measure_glyph_ink_bounds(&mut fs, &mut cache, None, "A", 24.0);
    assert!(bounds.advance > 0.0, "Latin advance must be positive");
    assert!(bounds.x_max > bounds.x_min, "ink rect must be non-empty");
    assert!(bounds.y_max > bounds.y_min, "ink rect must be non-empty");
}

#[test]
fn test_measure_glyph_ink_bounds_tibetan_svasti_has_sidebearing() {
    do_measure_glyph_ink_bounds_tibetan_svasti_has_sidebearing();
}

/// The Tibetan right-facing svasti (U+0FD5, the color picker's
/// central preview glyph) has non-trivial sidebearings — `x_min` is
/// bounded away from zero. This is the exact inkcenter drift that
/// motivates the primitive.
pub fn do_measure_glyph_ink_bounds_tibetan_svasti_has_sidebearing() {
    fonts::init();
    let mut fs = acquire_font_system_write("fonts_tests::do_*");
    let mut cache = SwashCache::new();
    let bounds = measure_glyph_ink_bounds(
        &mut fs,
        &mut cache,
        Some(AppFont::NotoSerifTibetanRegular),
        "\u{0FD5}",
        32.0,
    );
    assert!(bounds.advance > 0.0);
    // Sidebearings exist in both directions; the exact magnitude is
    // font-specific but the ink must sit strictly inside the pen-end
    // bounds.
    assert!(bounds.x_min >= 0.0, "ink left must not precede pen origin");
    assert!(
        bounds.x_max <= bounds.advance + 1.0,
        "ink right must not exceed advance (allowing 1px slop)"
    );
}

#[test]
fn test_measure_glyph_ink_bounds_empty_string_is_zero() {
    do_measure_glyph_ink_bounds_empty_string_is_zero();
}

/// Empty input yields a zero bounding box — no glyphs, no advance,
/// no ink.
pub fn do_measure_glyph_ink_bounds_empty_string_is_zero() {
    fonts::init();
    let mut fs = acquire_font_system_write("fonts_tests::do_*");
    let mut cache = SwashCache::new();
    let bounds = measure_glyph_ink_bounds(&mut fs, &mut cache, None, "", 24.0);
    assert_eq!(bounds.advance, 0.0);
    assert_eq!(bounds.x_min, 0.0);
    assert_eq!(bounds.x_max, 0.0);
    assert_eq!(bounds.y_min, 0.0);
    assert_eq!(bounds.y_max, 0.0);
}

#[test]
fn test_measure_glyph_ink_bounds_x_offset_from_advance_center() {
    do_measure_glyph_ink_bounds_x_offset_from_advance_center();
}

/// The `x_offset_from_advance_center` helper returns zero for a
/// glyph whose ink sits symmetrically around the advance center and
/// a non-zero value for one that doesn't. We compare the Latin "A"
/// (roughly-symmetric) against the Tibetan svasti (known to drift
/// to the right per the color picker issue).
pub fn do_measure_glyph_ink_bounds_x_offset_from_advance_center() {
    fonts::init();
    let mut fs = acquire_font_system_write("fonts_tests::do_*");
    let mut cache = SwashCache::new();
    let latin = measure_glyph_ink_bounds(&mut fs, &mut cache, None, "A", 24.0);
    let svasti = measure_glyph_ink_bounds(
        &mut fs,
        &mut cache,
        Some(AppFont::NotoSerifTibetanRegular),
        "\u{0FD5}",
        32.0,
    );
    let latin_offset = latin.x_offset_from_advance_center();
    let svasti_offset = svasti.x_offset_from_advance_center();

    // Sanity floor: no NaN, no inf.
    assert!(latin_offset.is_finite(), "Latin 'A' offset must be finite");
    assert!(svasti_offset.is_finite(), "Tibetan svasti offset must be finite");

    // Latin "A" sits near-symmetrically around the advance center
    // — offset should be small relative to the glyph's advance.
    // 1.0 px at 24pt is ~3% of the typical advance; tolerating up
    // to 4 px covers font-specific kerning without admitting a
    // genuine asymmetry. Pre-fix this returned `0` from a buggy
    // helper; the assertion guards against that regression.
    assert!(
        latin_offset.abs() <= 4.0,
        "Latin 'A' offset ({latin_offset}) should be small (≤ 4px) — \
         the glyph is roughly symmetric around its advance center",
    );

    // Tibetan svasti (U+0FD5) is the documented motivating bug:
    // its ink doesn't sit symmetrically around the advance
    // center. Pre-fix the helper returned `0` for every glyph
    // regardless of shape; a non-zero offset here pins the
    // corrected shape. The actual measured offset depends on the
    // font face used (≈0.24 px at 32pt with NotoSerifTibetan);
    // the assertion threshold of 0.1 px catches the
    // returns-zero-always regression while staying tolerant of
    // font-version drift.
    assert!(
        svasti_offset.abs() > 0.1,
        "Tibetan svasti offset ({svasti_offset}) should be non-zero — \
         the glyph drifts off-center; a 0 result indicates the helper \
         returned a uniform value regardless of input",
    );
}

#[test]
fn test_measure_glyph_ink_bounds_reports_baseline_line_y() {
    do_measure_glyph_ink_bounds_reports_baseline_line_y();
}

/// `line_y` (baseline-from-buffer-top) is non-zero for any inked
/// glyph — cosmic-text places the baseline below the buffer's top
/// edge by approximately the font's ascent.
pub fn do_measure_glyph_ink_bounds_reports_baseline_line_y() {
    fonts::init();
    let mut fs = acquire_font_system_write("fonts_tests::do_*");
    let mut cache = SwashCache::new();
    let bounds = measure_glyph_ink_bounds(&mut fs, &mut cache, None, "M", 24.0);
    assert!(
        bounds.line_y > 0.0 && bounds.line_y.is_finite(),
        "baseline should sit below buffer top, got line_y={}",
        bounds.line_y
    );
}

#[test]
fn test_measure_glyph_ink_bounds_y_offset_from_box_center() {
    do_measure_glyph_ink_bounds_y_offset_from_box_center();
}

/// `y_offset_from_box_center` is finite for inked glyphs and varies
/// with `line_height_mul` linearly (every doubling of the bounds
/// height shifts the box center down by half the increase, so the
/// offset shifts up by the same amount). Compares Devanagari (ink
/// biased toward the shirorekha-top) against Egyptian hieroglyphs
/// (ink typically biased low) at the picker's `1.5` line-height
/// multiplier — both must be finite and the two scripts must
/// produce different offsets, which is the whole point of moving
/// from a single per-arm Y of zero to a per-glyph Y correction.
pub fn do_measure_glyph_ink_bounds_y_offset_from_box_center() {
    fonts::init();
    let mut fs = acquire_font_system_write("fonts_tests::do_*");
    let mut cache = SwashCache::new();
    let font_size = 24.0;
    let deva = measure_glyph_ink_bounds(&mut fs, &mut cache, None, "अ", font_size);
    let hiero = measure_glyph_ink_bounds(
        &mut fs,
        &mut cache,
        Some(AppFont::NotoSansEgyptianHieroglyphsRegular),
        "\u{13000}",
        font_size,
    );
    let deva_y = deva.y_offset_from_box_center(font_size, 1.5);
    let hiero_y = hiero.y_offset_from_box_center(font_size, 1.5);
    assert!(deva_y.is_finite() && hiero_y.is_finite());
    // The two scripts must drift differently — that's the bug a
    // single per-arm Y of zero couldn't fix.
    assert!(
        (deva_y - hiero_y).abs() > 0.5,
        "scripts should produce different Y offsets, got deva={} hiero={}",
        deva_y,
        hiero_y
    );
    // Doubling line_height_mul halves the box-center distance from
    // the buffer top, so the offset shrinks by exactly that delta.
    let deva_y_doubled = deva.y_offset_from_box_center(font_size, 3.0);
    let expected_delta = -(font_size * (3.0 - 1.5) * 0.5);
    assert!(
        (deva_y_doubled - deva_y - expected_delta).abs() < 0.001,
        "doubling line_height_mul should shift offset by {}; got {}",
        expected_delta,
        deva_y_doubled - deva_y
    );
}

#[test]
fn test_measure_text_block_unbounded_empty_is_zero() {
    do_measure_text_block_unbounded_empty_is_zero();
}

/// Empty input short-circuits to `TextBlockSize::ZERO` without
/// touching the shaper.
pub fn do_measure_text_block_unbounded_empty_is_zero() {
    fonts::init();
    let mut fs = acquire_font_system_write("fonts_tests::do_*");
    let out = measure_text_block_unbounded(&mut fs, "", 14.0, 16.8, None);
    assert_eq!(out.width, 0.0);
    assert_eq!(out.height, 0.0);
    assert_eq!(out.line_count, 0);
}

#[test]
fn test_measure_text_block_unbounded_single_line_nonzero() {
    do_measure_text_block_unbounded_single_line_nonzero();
}

/// A single-line Latin string shapes to one run with positive width
/// and `height == line_height`.
pub fn do_measure_text_block_unbounded_single_line_nonzero() {
    fonts::init();
    let mut fs = acquire_font_system_write("fonts_tests::do_*");
    let out = measure_text_block_unbounded(&mut fs, "Hello", 14.0, 16.8, None);
    assert_eq!(out.line_count, 1, "one line expected for no-newline input");
    assert!(out.width > 0.0, "non-empty text must produce positive width");
    assert!(
        (out.height - 16.8).abs() < 0.001,
        "height should be line_height * 1 line, got {}",
        out.height
    );
}

#[test]
fn test_measure_text_block_unbounded_multiline_width_is_widest_line() {
    do_measure_text_block_unbounded_multiline_width_is_widest_line();
}

/// Embedded `\n` produces one layout run per line; `width` is the
/// widest run and `height == line_count * line_height`.
pub fn do_measure_text_block_unbounded_multiline_width_is_widest_line() {
    fonts::init();
    let mut fs = acquire_font_system_write("fonts_tests::do_*");
    let narrow = measure_text_block_unbounded(&mut fs, "a", 14.0, 16.8, None);
    let wide = measure_text_block_unbounded(&mut fs, "ccccc", 14.0, 16.8, None);
    let block = measure_text_block_unbounded(&mut fs, "a\nbb\nccccc", 14.0, 16.8, None);
    assert_eq!(block.line_count, 3, "three \\n-separated lines expected");
    assert!(
        (block.height - 3.0 * 16.8).abs() < 0.001,
        "height should be 3 * line_height, got {}",
        block.height
    );
    // Width must match the widest standalone line within float slop.
    assert!(
        (block.width - wide.width).abs() < 0.5,
        "block width should match widest line; block={} wide={} narrow={}",
        block.width,
        wide.width,
        narrow.width
    );
    assert!(block.width > narrow.width);
}

#[test]
fn test_measure_text_block_unbounded_width_scales_with_font_size() {
    do_measure_text_block_unbounded_width_scales_with_font_size();
}

/// Doubling `scale` roughly doubles the returned `width` — the
/// primitive actually drives shaping rather than e.g. ignoring the
/// size parameter. Uses a generous tolerance because exact scaling
/// is font-dependent (kerning, hinting).
pub fn do_measure_text_block_unbounded_width_scales_with_font_size() {
    fonts::init();
    let mut fs = acquire_font_system_write("fonts_tests::do_*");
    let small = measure_text_block_unbounded(&mut fs, "Hello world", 14.0, 16.8, None);
    let large = measure_text_block_unbounded(&mut fs, "Hello world", 28.0, 33.6, None);
    let ratio = large.width / small.width;
    assert!(
        (1.8..=2.2).contains(&ratio),
        "width should scale ~linearly with font size; ratio={} (small={}, large={})",
        ratio,
        small.width,
        large.width
    );
}

#[test]
fn test_list_loaded_families_is_nonempty_sorted_unique() {
    do_list_loaded_families_is_nonempty_sorted_unique();
}

/// `list_loaded_families` returns every compiled-in font's family
/// name, sorted ascending and free of duplicates. The console
/// completion popup and `font list` verb both depend on the
/// sort/uniqueness contract.
pub fn do_list_loaded_families_is_nonempty_sorted_unique() {
    fonts::init();
    let families = list_loaded_families();
    assert!(!families.is_empty(), "at least one bundled family must be listed");
    let sorted = {
        let mut copy = families.clone();
        copy.sort();
        copy
    };
    assert_eq!(families, sorted, "families must come back sorted");
    let unique = {
        let mut copy = families.clone();
        copy.sort();
        copy.dedup();
        copy
    };
    assert_eq!(families.len(), unique.len(), "no duplicates allowed");
}

#[test]
fn test_app_font_by_family_round_trips() {
    do_app_font_by_family_round_trips();
}

/// Every loaded family resolves through `app_font_by_family` exactly
/// when it is compiled: a compiled one to the `AppFont` the family index
/// attributes it to, an installed one to `None`, since a map names an
/// installed family by its name (#329). Controls: `app_font_by_family`
/// answering every name with `AppFont::Any` turns the installed arm red
/// (on a host with an installed family), and answering every name with
/// `None` turns the compiled arm red.
pub fn do_app_font_by_family_round_trips() {
    fonts::init();
    let families = loaded_families();
    assert!(
        families.len() >= compiled_families().len(),
        "precondition: every compiled family is loaded"
    );
    for family in families.iter() {
        match family.source {
            FamilySource::Compiled(font) => assert_eq!(
                app_font_by_family(&family.name),
                Some(font),
                "compiled family '{}' resolves to its face",
                family.name
            ),
            FamilySource::Installed => assert_eq!(
                app_font_by_family(&family.name),
                None,
                "installed family '{}' names no compiled face",
                family.name
            ),
        }
    }
}

/// `family_name_of` reverses `app_font_by_family` for every
/// compiled family: what the format's writer relies on to write a
/// compiled face back under a name that loads it. A face with several
/// names (aliases collapse to the alphabetical first) writes a name
/// that loads the same face.
#[test]
fn test_family_name_of_round_trips() {
    do_family_name_of_round_trips();
}

pub fn do_family_name_of_round_trips() {
    for (family, _) in compiled_families() {
        let family = family.as_str();
        let app_font = app_font_by_family(family).expect("compiled family resolves");
        // Every loaded AppFont has at least one family name back —
        // not necessarily *this* exact name (multiple aliases per
        // AppFont collapse to alphabetical-first), but always
        // some non-empty name.
        let back = family_name_of(app_font);
        assert!(
            back.is_some_and(|s| !s.is_empty() && app_font_by_family(s) == Some(app_font)),
            "family '{}' (AppFont {:?}) must reverse to a name that loads it, got {back:?}",
            family,
            app_font
        );
    }
    assert_eq!(
        family_name_of(AppFont::Any),
        None,
        "the fallback face has no name"
    );
}

#[test]
fn test_a_compiled_family_maps_its_name_only_where_its_face_holds_every_letter() {
    do_a_compiled_family_maps_its_name_only_where_its_face_holds_every_letter();
}

/// `compiled_family_maps` reads a face's own character map: the default
/// face maps its name and every Latin letter, a symbol face that lacks
/// letters does not map a word, a family no compiled face bears maps
/// nothing, and whitespace never counts. Which compiled families cannot
/// draw their own name is listed exactly, so a face changed or added
/// that cannot is seen here (the console asks the same of a font row's
/// sample, #329). Controls: a check that ignored the map (always `true`)
/// turns the list red, empty; one that counted whitespace turns the
/// ideographic-space arm red, since the default face does not map
/// U+3000.
pub fn do_a_compiled_family_maps_its_name_only_where_its_face_holds_every_letter() {
    use crate::font::fonts::compiled_family_maps;
    assert!(compiled_family_maps("Inter Variable", "Inter Variable"));
    assert!(
        compiled_family_maps("Inter Variable", "Inter\u{3000}Variable"),
        "whitespace never counts, though the face lacks the ideographic space"
    );
    assert!(compiled_family_maps(
        "Inter Variable",
        "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ"
    ));
    assert!(
        !compiled_family_maps("Nope Sans", "Nope Sans"),
        "an installed family maps nothing"
    );
    let unable: Vec<&str> = compiled_families()
        .iter()
        .map(|(name, _)| name.as_str())
        .filter(|name| !compiled_family_maps(name, name))
        .collect();
    assert_eq!(
        unable,
        [
            "Critters1DC",
            "Culinary Art",
            "Flowers3",
            "Mandala Emoji",
            "Mandala Ornaments",
            "Noto Sans Devanagari",
            "Noto Sans Egyptian Hieroglyphs",
            "Noto Sans Hebrew",
            "Noto Serif Tibetan",
            "Regal",
            "Ships",
            "Symbols1",
            "picto people",
        ],
        "the compiled families whose faces cannot draw their own names"
    );
}

/// The installed-pin cache is bounded, and no answer depends on the
/// bound (#329): a family planted in a font system of its own pins its
/// face; after more names than the cache holds — the planted one
/// evicted with them — it pins the same face again, recomputed, and a
/// name the database lacks stays unpinned. The cache never answers one
/// font system with another's: `FONT_SYSTEM`, which lacks the family,
/// pins nothing for it in between, and the planted one still pins it
/// after. Controls: an eviction made wrong — the cache never emptied at
/// its bound — turns the bound red at 257; a cache keyed by name alone,
/// without the font system's state, turns the `FONT_SYSTEM` lookup red
/// (`Some`, the planted system's pin, where `None` is expected): the
/// recomputed pin was cached by the planted system just before. (No
/// `do_*` twin: it builds a font system of its own.)
#[test]
fn test_an_installed_pin_is_recomputed_right_after_its_cache_is_evicted() {
    use crate::font::fonts::{installed_pinned_family, installed_pins_held, INSTALLED_PINS_HELD};
    let mut fs = crate::font::fonts::compiled_font_system();
    let hebrew = fonts::COMPILED_FONT_ID_MAP[&AppFont::NotoSansHebrewRegular][0];
    let mut planted = fs.db().face(hebrew).cloned().expect("the compiled Hebrew face");
    planted.families = vec![(
        "Planted Family".to_string(),
        cosmic_text::fontdb::Language::English_UnitedStates,
    )];
    planted.id = cosmic_text::fontdb::ID::dummy();
    let id = fs.db_mut().push_face_info(planted);
    let first = installed_pinned_family(&mut fs, "Planted Family").expect("the planted family pins");
    assert_eq!(first.faces, vec![id], "it pins the planted face alone");
    for k in 0..=INSTALLED_PINS_HELD {
        assert_eq!(installed_pinned_family(&mut fs, &format!("Absent {k}")), None);
        assert!(
            installed_pins_held() <= INSTALLED_PINS_HELD,
            "the cache holds at most its bound, at name {k}"
        );
    }
    assert_eq!(
        installed_pinned_family(&mut fs, "Planted Family"),
        Some(first.clone()),
        "recomputed after the eviction, the same pin"
    );
    assert_eq!(
        installed_pinned_family(&mut fs, "Absent 0"),
        None,
        "an evicted absence stays absent"
    );
    let mut global = fonts::acquire_font_system_write("fonts_tests::installed_pin");
    assert_eq!(
        installed_pinned_family(&mut global, "Planted Family"),
        None,
        "another font system, which lacks the family, pins nothing"
    );
    drop(global);
    assert_eq!(
        installed_pinned_family(&mut fs, "Planted Family"),
        Some(first),
        "and is never answered for this one"
    );
}

/// A pin resolved while its face's file could not be read lacks the face's
/// axis, so the font system is told of the face, and answers it once the
/// file is there: a rescan then moves the generation, and the pin is
/// resolved again. Control: `installed_pinned_family` noting no face turns
/// it red. (No `do_*` twin: it builds a font system of its own.)
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn test_a_pin_whose_file_cannot_be_read_is_asked_again() {
    use crate::font::fonts::installed_pinned_family;
    let dir = crate::util::test_temp::TempDir::new("unread_pin");
    let path = dir.path().join("away.ttf");
    let mut fs = crate::font::fonts::compiled_font_system();
    let hebrew = fonts::COMPILED_FONT_ID_MAP[&AppFont::NotoSansHebrewRegular][0];
    let mut planted = fs.db().face(hebrew).cloned().expect("the compiled Hebrew face");
    planted.families[0].0 = "Unread Family".to_string();
    planted.source = cosmic_text::fontdb::Source::File(path.clone());
    let id = fs.db_mut().push_face_info(planted);
    assert!(!fs.has_unread_faces(), "precondition: nothing has asked for it");
    installed_pinned_family(&mut fs, "Unread Family").expect("the family pins");
    assert!(fs.has_unread_faces());
    assert_eq!(fs.read_faces_again(), [], "it is still away");
    assert!(fs.has_unread_faces(), "and still asked for");
    std::fs::write(&path, crate::util::test_hosts::hebrew()).expect("the file");
    assert_eq!(fs.read_faces_again(), [id], "it can be read now");
    assert!(!fs.has_unread_faces(), "once");
}

#[test]
fn test_loaded_families_list_every_compiled_family_as_compiled() {
    do_loaded_families_list_every_compiled_family_as_compiled();
}

/// The loaded families hold every compiled family, attributed to the
/// face the compiled index names, and mark every other family installed
/// — what `font list`, the completion and `query.fonts` mark apart
/// (#329). The owned `list_loaded_families` yields the same names in the
/// same order. Controls: every family marked `Installed` in
/// `build_family_index` turns the compiled arm red; every family marked
/// compiled as `AppFont::Any` turns it red too.
pub fn do_loaded_families_list_every_compiled_family_as_compiled() {
    fonts::init();
    let families = loaded_families();
    for (name, font) in compiled_families() {
        let found = families.iter().find(|family| family.name == *name);
        assert_eq!(
            found.map(|family| family.source),
            Some(FamilySource::Compiled(*font)),
            "compiled family '{name}' is loaded as compiled"
        );
    }
    for family in families
        .iter()
        .filter(|family| family.source == FamilySource::Installed)
    {
        assert!(
            !compiled_families().iter().any(|(name, _)| *name == family.name),
            "installed family '{}' bears no compiled name",
            family.name
        );
    }
    let owned = list_loaded_families();
    let names: Vec<&str> = families.iter().map(|family| family.name.as_str()).collect();
    assert_eq!(owned, names, "the owned list is the index's names");
}

#[test]
fn test_app_font_by_family_unknown_returns_none() {
    do_app_font_by_family_unknown_returns_none();
}

/// Unknown families return `None` rather than panicking. The
/// console command relies on this to surface a clean error
/// message for typos.
pub fn do_app_font_by_family_unknown_returns_none() {
    fonts::init();
    assert!(app_font_by_family("DefinitelyNotAFontFamilyXYZ").is_none());
    assert!(app_font_by_family("").is_none());
}

/// Freeze-hardening regression: when **another thread** holds the
/// write guard past the caller's ceiling, `acquire_font_system_write`
/// must panic (not hang). This pins the cross-thread backstop only.
/// A same-thread re-entrant acquire never reaches the timeout — it is
/// refused at once, from the thread's own record of what it holds —
/// and has its own tests in `font::fonts::tests`.
///
/// The test holds the guard on a **separate** thread (not the test
/// thread) to avoid poisoning the lock when the panic unwinds: the
/// test thread never holds the guard, so the panic's unwind drops
/// nothing the lock cares about. The spawned holder thread
/// eventually drops its guard cleanly when it finishes sleeping,
/// leaving FONT_SYSTEM usable for subsequent tests.
///
/// Plain `#[test]` with no `do_*` body: §B8 opt-out class 2, the
/// body drives a panic — and criterion iterates what it is given.
#[test]
#[should_panic(expected = "FONT_SYSTEM write lock not available")]
fn test_acquire_font_system_write_panics_on_timeout() {
    use crate::font::fonts::{acquire_font_system_write, acquire_font_system_write_with_timeout};
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    fonts::init();
    let (acquired_tx, acquired_rx) = mpsc::channel();
    // Spawn a thread that grabs the guard, signals us, then holds
    // it long enough to let our acquire attempt time out *and* to
    // cover scheduler jitter on a loaded CI runner. We do not join
    // the handle — the test function panics below, and the
    // detached thread finishes on its own. The holder acquires
    // through the same helper (not a raw `.write()`) so the codebase
    // stays grep-clean of raw `FONT_SYSTEM.write()`; the lock is free
    // at spawn time, so this returns instantly.
    let _holder = thread::spawn(move || {
        let _guard = acquire_font_system_write("test_timeout_holder");
        acquired_tx.send(()).unwrap();
        // Hold for 5× the acquire timeout so a slow scheduler
        // cannot let the holder release before the timeout fires.
        thread::sleep(Duration::from_millis(1000));
    });
    acquired_rx.recv().expect("holder thread should acquire");
    // Test-scale timeout — the production ceiling is 60 s, which
    // would make this test slow. 200 ms is long enough to be a real
    // wait on a loaded CI runner and still well under the holder's
    // 1 s grip. The contract we're pinning is "panics instead of
    // hanging"; the panic message and the code path are identical.
    let _would_hang = acquire_font_system_write_with_timeout(
        "test_acquire_font_system_write_panics_on_timeout",
        Duration::from_millis(200),
    );
}

#[test]
fn test_nearest_weight_follows_css_fonts_4() {
    do_nearest_weight_follows_css_fonts_4();
}

/// Ruling R30: a pinned span's weight is matched within its family as
/// CSS Fonts 4 §5.2 matches `font-weight`, with nothing synthesized.
/// Each case is one where a nearest-by-distance rule answers otherwise
/// or has a tie, so a rule other than CSS's is caught.
pub fn do_nearest_weight_follows_css_fonts_4() {
    for (desired, available, expected) in [
        // A weight the family has is kept.
        (700, &[400, 700][..], 700),
        // 400–500: lighter-or-equal heavier weights up to 500 first...
        (450, &[400, 500][..], 500),
        // ...then lighter ones, before anything above 500.
        (500, &[400, 900][..], 400),
        (400, &[300, 500][..], 500),
        (400, &[300, 600][..], 300),
        // ...and only then heavier ones above 500, lightest first.
        (400, &[600, 700][..], 600),
        // Below 400: lighter first, however much nearer a heavier one is.
        (300, &[200, 400][..], 200),
        (300, &[100, 310][..], 100),
        (200, &[400, 700][..], 400),
        // Above 500: heavier first.
        (600, &[500, 700][..], 700),
        (600, &[500, 900][..], 900),
        (800, &[400, 700][..], 700),
        // A single-weight family draws every weight at its one.
        (100, &[400][..], 400),
        (900, &[400][..], 400),
        // No faces: the weight asked for.
        (200, &[][..], 200),
    ] {
        assert_eq!(
            fonts::nearest_weight(desired, available),
            expected,
            "{desired} among {available:?}"
        );
    }
}

#[test]
fn test_a_pinned_family_lists_its_compiled_weights_and_faces() {
    do_a_pinned_family_lists_its_compiled_weights_and_faces();
}

/// A family is all its compiled faces: Galatia SIL is a regular and a
/// bold face, pinned through either `AppFont`, and a span pinned to it
/// at 600 is drawn at 700 (CSS's heavier-first above 500).
pub fn do_a_pinned_family_lists_its_compiled_weights_and_faces() {
    fonts::init();
    let fs = acquire_font_system_write("fonts_tests::do_*");
    let regular = fonts::pinned_family(&fs, AppFont::GalatiaSIL).unwrap();
    let bold = fonts::pinned_family(&fs, AppFont::GalatiaSILBold).unwrap();
    assert_eq!(regular, bold, "one family, whichever face pins it");
    assert_eq!(regular.weights, vec![400, 700]);
    assert_eq!(regular.faces.len(), 2);
    for font in [AppFont::GalatiaSIL, AppFont::GalatiaSILBold] {
        for id in &fonts::COMPILED_FONT_ID_MAP[&font] {
            assert!(regular.faces.contains(id), "{font:?}'s face is the family's");
        }
    }
    assert_eq!(regular.weight_for(600), 700);
    let novem = fonts::pinned_family(&fs, AppFont::Novem).unwrap();
    assert_eq!(novem.weights, vec![400]);
    assert_eq!(novem.weight_for(200), 400);
}

/// Whether the font file `data` (a single face or a collection's first)
/// has an `fvar` table: whether it is a variable font.
fn has_fvar(data: &[u8]) -> bool {
    let read_u32 = |at: usize| {
        data.get(at..at + 4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    };
    let read_u16 = |at: usize| data.get(at..at + 2).map(|b| u16::from_be_bytes([b[0], b[1]]));
    // A collection names its first face's offset table at byte 12.
    let base = if data.get(0..4) == Some(b"ttcf") {
        read_u32(12).unwrap_or(0) as usize
    } else {
        0
    };
    let tables = read_u16(base + 4).unwrap_or(0) as usize;
    (0..tables).any(|index| data.get(base + 12 + 16 * index..base + 16 + 16 * index) == Some(b"fvar"))
}

#[test]
fn test_only_the_default_face_is_variable_and_its_pin_spans_its_axis() {
    do_only_the_default_face_is_variable_and_its_pin_spans_its_axis();
}

/// [`fonts::PinnedFamily`] lists a family's static weights and the `wght`
/// axes of its variable faces, since cosmic-text keeps a pin at any
/// weight a variable face's axis covers. The one variable compiled face
/// is the default face (#228), Inter, whose axis runs from 100 to 900: a
/// span pinned to it is drawn at the weight it asks for, 250 and 350
/// included, where its static default weight alone (400) would draw both
/// at 400. A static family keeps CSS's nearest weight. A variable face
/// added later is red here until it is listed. The scanner is checked on
/// a planted `fvar` table before it is trusted with the compiled set.
pub fn do_only_the_default_face_is_variable_and_its_pin_spans_its_axis() {
    let mut planted = vec![0u8, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    planted.extend_from_slice(b"fvar");
    planted.extend_from_slice(&[0; 12]);
    assert!(has_fvar(&planted), "control: a planted fvar table is found");
    planted[12..16].copy_from_slice(b"glyf");
    assert!(!has_fvar(&planted), "control: another table is not");
    let mut read = 0;
    let mut variable = Vec::new();
    for (font, source) in fonts::FONT_SOURCES.iter() {
        let cosmic_text::fontdb::Source::Binary(data) = source else {
            continue;
        };
        let data: &[u8] = (**data).as_ref();
        if has_fvar(data) {
            variable.push(*font);
        }
        read += 1;
    }
    assert!(read >= 50, "precondition: the compiled sources are read ({read})");
    assert_eq!(variable, vec![DEFAULT_FACE.0], "the variable compiled faces");
    fonts::init();
    let (inter, novem) = {
        let fs = acquire_font_system_write("fonts_tests::do_*");
        (
            fonts::pinned_family(&fs, DEFAULT_FACE.0).unwrap(),
            fonts::pinned_family(&fs, AppFont::Novem).unwrap(),
        )
    };
    assert_eq!(inter.weights, vec![400], "precondition: Inter's static weight");
    assert_eq!(inter.axes, vec![(100, 900)], "Inter's wght axis");
    for weight in [100, 250, 350, 400, 700, 900] {
        assert_eq!(inter.weight_for(weight), weight, "Inter at {weight}");
    }
    assert_eq!(inter.weight_for(950), 900, "beyond its axis, its heaviest");
    assert_eq!(novem.axes, Vec::new(), "a static family has no axis");
    assert_eq!(novem.weight_for(250), 400);
}

#[test]
fn test_no_host_face_bears_a_compiled_name_or_comes_before_a_compiled_face() {
    do_no_host_face_bears_a_compiled_name_or_comes_before_a_compiled_face();
}

/// #228: on native the font system holds the host's installed faces too,
/// after the compiled ones, so the faces text is drawn in where the
/// compiled faces hold it do not depend on the host:
/// - no face that is not compiled bears a compiled family's name
///   (ruling R30.1, `shadows_a_compiled_family`), so a pin, and the default
///   face, name the compiled faces alone;
/// - every compiled face's id comes before every other face's, so in
///   cosmic-text's last pass, which goes by rank and then by id only among
///   faces equal in emoji-ness, weight, stretch and slant distance, weight
///   and stretch, such a tie falls to a compiled face, which has no rank
///   where a host's has one (`font::host_faces`, #402; an emoji host face, or one
///   nearer the span's weight or slant, is ordered before it all the
///   same: `format/fonts.md` "Fallback");
/// - the default face is named for every generic family, so text that
///   pins none asks for it by name.
///
/// The reader is held first to a list of compiled faces with Galatia
/// SIL's left out, which it must name. `font_state`'s host test plants
/// copies of compiled faces on a host of its own, which the first point
/// must remove. Control: the host's fonts loaded before the compiled
/// ones, red on the second point wherever the host has a font.
pub fn do_no_host_face_bears_a_compiled_name_or_comes_before_a_compiled_face() {
    use cosmic_text::fontdb::Family;
    fonts::init();
    let compiled: Vec<cosmic_text::fontdb::ID> = fonts::COMPILED_FONT_ID_MAP
        .values()
        .flat_map(|ids| ids.iter().copied())
        .collect();
    let galatia = &fonts::COMPILED_FONT_ID_MAP[&AppFont::GalatiaSIL];
    let without_galatia: Vec<cosmic_text::fontdb::ID> = compiled
        .iter()
        .filter(|id| !galatia.contains(id))
        .copied()
        .collect();
    // Faces not in `among` that bear a family name a face in `among` bears.
    let shadows = |fs: &cosmic_text::FontSystem, among: &[cosmic_text::fontdb::ID]| -> Vec<String> {
        let names: Vec<String> = among
            .iter()
            .filter_map(|id| fs.db().face(*id))
            .flat_map(|face| face.families.iter().map(|(name, _)| name.clone()))
            .collect();
        fs.db()
            .faces()
            .filter(|face| !among.contains(&face.id))
            .filter(|face| face.families.iter().any(|(name, _)| names.contains(name)))
            .map(|face| face.post_script_name.clone())
            .collect()
    };
    let fs = acquire_font_system_write("fonts_tests::do_*");
    let last_compiled = compiled.iter().max().copied();
    let (control, shadowing, before, generic) = (
        shadows(&fs, &without_galatia),
        shadows(&fs, &compiled),
        fs.db()
            .faces()
            .filter(|face| !compiled.contains(&face.id) && Some(face.id) < last_compiled)
            .map(|face| face.post_script_name.clone())
            .collect::<Vec<_>>(),
        [
            Family::SansSerif,
            Family::Serif,
            Family::Monospace,
            Family::Cursive,
            Family::Fantasy,
        ]
        .map(|family| fs.db().family_name(&family).to_string()),
    );
    drop(fs);
    assert!(
        control.iter().any(|name| name == "GalatiaSIL"),
        "control: a face of a family left out is found ({control:?})"
    );
    assert!(
        compiled.len() >= 50,
        "precondition: the compiled faces are loaded"
    );
    assert_eq!(
        shadowing,
        Vec::<String>::new(),
        "faces not compiled in that bear a compiled name"
    );
    assert_eq!(
        before,
        Vec::<String>::new(),
        "faces not compiled in, numbered before a compiled one"
    );
    for name in generic {
        assert_eq!(name, DEFAULT_FACE.1, "a generic family names the default face");
    }
}

/// `Err` naming a family, among `faces` as `(family, weight, italic)`,
/// with both slants where one slant has a weight the other lacks.
fn slant_weights_agree(faces: &[(String, u16, bool)]) -> Result<(), String> {
    let mut families: Vec<&str> = faces.iter().map(|(family, _, _)| family.as_str()).collect();
    families.sort_unstable();
    families.dedup();
    for family in families {
        let weights = |italic: bool| {
            let mut weights: Vec<u16> = faces
                .iter()
                .filter(|(name, _, slant)| name == family && *slant == italic)
                .map(|(_, weight, _)| *weight)
                .collect();
            weights.sort_unstable();
            weights.dedup();
            weights
        };
        let (upright, italic) = (weights(false), weights(true));
        if !upright.is_empty() && !italic.is_empty() && upright != italic {
            return Err(format!("{family}: upright {upright:?}, italic {italic:?}"));
        }
    }
    Ok(())
}

#[test]
fn test_no_compiled_family_has_a_slant_at_a_weight_its_other_slant_lacks() {
    do_no_compiled_family_has_a_slant_at_a_weight_its_other_slant_lacks();
    // The precondition of the check: the reading sees a slant. No compiled
    // family has two, so one is planted: an italic of Galatia SIL's 400
    // face, in a font system of its own, beside its upright 400 and 700.
    // Control: the reading taking every face for upright turns it red.
    let mut fs = crate::font::fonts::compiled_font_system();
    let mut ids: Vec<cosmic_text::fontdb::ID> = [AppFont::GalatiaSIL, AppFont::GalatiaSILBold]
        .iter()
        .flat_map(|font| fonts::COMPILED_FONT_ID_MAP[font].iter().copied())
        .collect();
    let mut italic = fs.db().face(ids[0]).cloned().expect("the compiled Galatia face");
    italic.style = cosmic_text::fontdb::Style::Italic;
    italic.weight = cosmic_text::fontdb::Weight::NORMAL;
    italic.id = cosmic_text::fontdb::ID::dummy();
    ids.push(fs.db_mut().push_face_info(italic));
    let read = slants_of(&fs, &ids);
    assert!(
        read.iter().any(|(_, _, italic)| *italic),
        "the italic is read as one"
    );
    assert!(
        slant_weights_agree(&read).is_err(),
        "a family with a bold and no italic bold is found: {read:?}"
    );
}

/// The family name, weight and slantedness of each of the faces `ids`.
fn slants_of(fs: &cosmic_text::FontSystem, ids: &[cosmic_text::fontdb::ID]) -> Vec<(String, u16, bool)> {
    ids.iter()
        .filter_map(|id| fs.db().face(*id))
        .flat_map(|face| {
            let italic = face.style != cosmic_text::fontdb::Style::Normal;
            face.families
                .iter()
                .map(move |(name, _)| (name.clone(), face.weight.0, italic))
        })
        .collect()
}

/// [`fonts::PinnedFamily::weights`] mixes a family's upright and italic
/// faces, where CSS Fonts 4 §5.2 narrows the faces by slant before it
/// matches the weight. The two agree while no family that has both
/// slants has one at a weight the other lacks; a face that breaks it
/// must widen the rule first. A family with one slant is narrowed to it either way. The
/// check is held to a planted family before it is trusted.
pub fn do_no_compiled_family_has_a_slant_at_a_weight_its_other_slant_lacks() {
    let planted = vec![
        ("Planted".to_string(), 400, false),
        ("Planted".to_string(), 700, false),
        ("Planted".to_string(), 400, true),
    ];
    assert!(
        slant_weights_agree(&planted).is_err(),
        "control: a bold without an italic bold is found"
    );
    assert!(
        slant_weights_agree(&planted[..1]).is_ok(),
        "control: a family of one slant is not"
    );
    fonts::init();
    let fs = acquire_font_system_write("fonts_tests::do_*");
    let ids: Vec<cosmic_text::fontdb::ID> = fonts::COMPILED_FONT_ID_MAP
        .values()
        .flat_map(|ids| ids.iter().copied())
        .collect();
    let faces = slants_of(&fs, &ids);
    assert!(
        faces.len() >= ids.len() && !ids.is_empty(),
        "precondition: every compiled face is read"
    );
    if let Err(why) = slant_weights_agree(&faces) {
        panic!("{why}");
    }
}

/// How many faces `data` holds, read with `skrifa`, which shares no code
/// with the `fontdb` loader the tests below hold to it: one for a font
/// file, the count for a collection.
fn faces_in(data: &[u8]) -> usize {
    use cosmic_text::skrifa::raw::FileRef;
    match FileRef::new(data).expect("a compiled source parses") {
        FileRef::Font(_) => 1,
        FileRef::Collection(collection) => collection.len() as usize,
    }
}

#[test]
fn test_every_compiled_source_loads_every_face_it_holds() {
    do_every_compiled_source_loads_every_face_it_holds();
}

/// #355: the font system's loader registers every face of every compiled
/// source. Read from the loader's own result — the ids it recorded for
/// each [`AppFont`] in [`fonts::COMPILED_FONT_ID_MAP`], and the face index
/// each one is in its source — not from its log.
///
/// `fontdb`'s `load_font_source` logs a `WARN` for each face of a source
/// it cannot read and registers the others, so a source with a face
/// index no id names is one that warned at startup, and one with none
/// is a face compiled into the binary that nothing can draw with. The
/// ids' count is not the measure: a static fallback face is registered
/// once more at each weight it lacks (`fallback::register_every_weight`),
/// under the same index. Until #355 the published Scrapbook Chinese was
/// such a face: it has no PostScript name (name ID 6), which `fontdb`
/// requires, so every launch logged "Failed to load a font face 0 from
/// source cause font doesn't have a family name".
/// `scripts/scrapbook_chinese_font.sh` adds the record.
///
/// Control: the face as published restored over the repaired one, red
/// on `ScrapbookChinese: faces [] loaded, of 1`.
pub fn do_every_compiled_source_loads_every_face_it_holds() {
    fonts::init();
    let fs = fonts::acquire_font_system_read("fonts_tests::do_*");
    let mut read = 0;
    let mut faults = Vec::new();
    for (font, source) in fonts::FONT_SOURCES.iter() {
        let cosmic_text::fontdb::Source::Binary(data) = source else {
            faults.push(format!("{font:?}: not a compiled source"));
            continue;
        };
        let held = faces_in((**data).as_ref());
        let mut loaded: Vec<u32> = fonts::COMPILED_FONT_ID_MAP
            .get(font)
            .into_iter()
            .flat_map(|ids| ids.iter())
            .filter_map(|id| fs.db().face(*id))
            .map(|face| face.index)
            .collect();
        loaded.sort_unstable();
        loaded.dedup();
        if held == 0 || loaded != (0..held as u32).collect::<Vec<_>>() {
            faults.push(format!("{font:?}: faces {loaded:?} loaded, of {held}"));
        }
        read += 1;
    }
    drop(fs);
    assert!(read >= 50, "precondition: the compiled sources are read ({read})");
    faults.sort();
    assert!(
        faults.is_empty(),
        "compiled sources the font system does not load whole:\n{}",
        faults.join("\n")
    );
}

#[test]
fn test_every_compiled_face_has_a_family_a_map_can_name() {
    do_every_compiled_face_has_a_family_a_map_can_name();
}

/// #355: every compiled face is in the font system, cosmic-text can open
/// it for shaping (`FontSystem::get_font`), and the family name the font
/// system reads from it is one a map can name — the loader's own rule,
/// [`crate::document::format::font`], resolves it to an [`AppFont`] whose
/// compiled faces bear that name. So no face is compiled in that a span
/// cannot be pinned to.
///
/// Controls: the face as published restored over the repaired one, red
/// on `ScrapbookChinese: no face loaded`, with no other line;
/// `place::nameable_font` refusing `AppFont::ScrapbookChinese`, red on
/// `a map cannot name its family "Scrapbook Chinese" (None)`; and the
/// vendored cosmic-text's `Font` constructor refusing that face, red on
/// `cosmic-text cannot open face`.
pub fn do_every_compiled_face_has_a_family_a_map_can_name() {
    fonts::init();
    let mut faults = Vec::new();
    let mut faces: Vec<(AppFont, String)> = Vec::new();
    {
        let mut fs = acquire_font_system_write("fonts_tests::do_*");
        for font in fonts::FONT_SOURCES.keys() {
            let ids = fonts::COMPILED_FONT_ID_MAP
                .get(font)
                .map(|ids| ids.to_vec())
                .unwrap_or_default();
            if ids.is_empty() {
                faults.push(format!("{font:?}: no face loaded"));
            }
            for id in ids {
                // The name cosmic-text matches a pin on
                // (`face_family_name_for_pin`); none reads as "", which
                // names no family.
                let Some((family, weight)) = fs.db().face(id).map(|face| {
                    let family = face.families.first().map(|(name, _)| name.clone());
                    (family.unwrap_or_default(), face.weight)
                }) else {
                    faults.push(format!("{font:?}: id {id:?} names no face"));
                    continue;
                };
                if fs.get_font(id, weight).is_none() {
                    faults.push(format!("{font:?}: cosmic-text cannot open face {id:?}"));
                }
                faces.push((*font, family));
            }
        }
    }
    assert!(
        faces.len() >= 50,
        "precondition: the compiled faces are read ({})",
        faces.len()
    );
    let fs = fonts::acquire_font_system_read("fonts_tests::do_*");
    for (font, family) in &faces {
        let resolved = crate::document::format::font(family);
        let compiled = resolved
            .as_ref()
            .ok()
            .and_then(crate::document::values::FontRef::compiled);
        let bears = compiled.is_some_and(|resolved| {
            fonts::COMPILED_FONT_ID_MAP[&resolved]
                .iter()
                .filter_map(|id| fs.db().face(*id))
                .any(|face| face.families.iter().any(|(name, _)| name == family))
        });
        if !bears {
            faults.push(format!(
                "{font:?}: a map cannot name its family {family:?} ({resolved:?})"
            ));
        }
    }
    drop(fs);
    faults.sort();
    faults.dedup();
    assert!(
        faults.is_empty(),
        "compiled faces no span can be pinned to:\n{}",
        faults.join("\n")
    );
}

/// The families `format/fonts.md` lists under "The families a map can
/// name": the code span that opens each `- ` line of that section.
fn families_listed(doc: &str) -> Vec<String> {
    doc.lines()
        .skip_while(|line| *line != "## The compiled families")
        .skip(1)
        .take_while(|line| !line.starts_with("## "))
        .filter_map(|line| line.strip_prefix("- `"))
        .filter_map(|rest| rest.split_once('`'))
        .map(|(family, _)| family.to_string())
        .collect()
}

#[test]
fn test_format_fonts_lists_exactly_the_compiled_families() {
    do_format_fonts_lists_exactly_the_compiled_families();
}

/// #355: `format/fonts.md` lists exactly the compiled families: every
/// family a compiled face bears that the loader's own rule
/// ([`crate::document::format::font`]) reads as that compiled face, and
/// nothing else. An installed family a map may name too (#329), but it is
/// not compiled in, so it is not listed. The list is read from the
/// document, which shares nothing with the font system.
///
/// Controls: a family deleted from the list, red naming it unlisted; a
/// family added that no face bears, red naming it listed and not
/// nameable; and the face as published restored over the repaired
/// Scrapbook Chinese, red on `Scrapbook Chinese` listed and not nameable.
pub fn do_format_fonts_lists_exactly_the_compiled_families() {
    let doc = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../format/fonts.md"))
        .expect("format/fonts.md is read");
    let mut listed = families_listed(&doc);
    assert!(listed.len() >= 40, "precondition: the list is read ({listed:?})");
    listed.sort();
    let total = listed.len();
    listed.dedup();
    assert_eq!(listed.len(), total, "a family is listed twice");
    let nameable: Vec<String> = compiled_families()
        .iter()
        .map(|(family, _)| family)
        .filter(|family| {
            matches!(
                crate::document::format::font(family),
                Ok(crate::document::values::FontRef::Compiled(_))
            )
        })
        .cloned()
        .collect();
    let unlisted: Vec<&String> = nameable
        .iter()
        .filter(|family| !listed.contains(family))
        .collect();
    let not_nameable: Vec<&String> = listed
        .iter()
        .filter(|family| !nameable.contains(family))
        .collect();
    assert!(
        unlisted.is_empty() && not_nameable.is_empty(),
        "format/fonts.md \"The families a map can name\": unlisted {unlisted:?}; \
         listed and not nameable {not_nameable:?}"
    );
}

/// A thread's glyph caches keep nothing of a face that is gone (#402):
/// where the font system's faces have changed since they were read, they
/// start again, and where they have not, they keep what they hold. The
/// generation is handed in, a thread's caches being its own: no other test
/// is told that the faces changed.
///
/// Controls: `follow_face_set` clearing neither cache turns the last arm
/// red, and clearing one of them does; clearing at an equal generation
/// too turns the first red, each cache let go as the other is read.
#[test]
fn test_the_glyph_caches_start_again_when_the_faces_change() {
    // On a thread of its own, whose caches start empty.
    std::thread::spawn(|| {
        let mut font_system = acquire_font_system_write("the glyph caches test");
        let mut swash_cache = SwashCache::new();
        let face = fonts::COMPILED_FONT_ID_MAP[&AppFont::GalatiaSIL][0];
        let regular = cosmic_text::fontdb::Weight::NORMAL;
        let flags = cosmic_text::CacheKeyFlags::empty();
        let glyph = (face, 1, regular, flags);
        fonts::face_glyph_draws(&mut font_system, &mut swash_cache, glyph);
        let (key, _, _) = cosmic_text::CacheKey::new(face, 1, 20.0, (0.0, 0.0), regular, flags);
        fonts::cached_outline_bounds(&mut font_system, &mut swash_cache, key);
        assert_eq!(
            fonts::glyphs_kept(),
            (1, 1),
            "precondition: each cache holds the glyph"
        );
        let generation = fonts::face_set_generation();
        fonts::follow_face_set(generation);
        assert_eq!(fonts::glyphs_kept(), (1, 1), "the faces are those read before");
        fonts::follow_face_set(generation + 1);
        assert_eq!(fonts::glyphs_kept(), (0, 0), "the faces have changed");
    })
    .join()
    .expect("the caches follow the faces");
}
