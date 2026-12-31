// SPDX-License-Identifier: MPL-2.0

//! Installed font families a map names (#329), in processes of their
//! own: what reading a map costs in host font scans, and what a family
//! the machine lacks is drawn in before it is installed, and after a
//! rescan finds it.
//!
//! Each test runs its body in a child process of this binary, so the
//! process-wide font state — the font system, built once; the count of
//! host scans — starts empty and nothing another test does reaches it.
//! The rescan test's child reads a fontconfig that names directories of
//! its own — a face that shadows a compiled family, a face that does
//! not, and one empty until the test plants a face in it — as #327's
//! `font_state` hosts do.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use baumhard::document::fonts::{installed_families, missing_families, STAND_IN};
use baumhard::document::format::{load, save};
use baumhard::font::fonts::{
    adopt_scan, face_set_generation, host_scans, rescan_host, rescan_installed, rescan_installed_at_launch,
    scan_host, FontSystemLease,
};
use baumhard::gfx_structs::run::RunShape;
use baumhard::projection::{GlyphLayers, Layer, Projector};
use baumhard::util::test_hosts::{
    self, font_dir, hebrew, host_listing, in_a_child, mapping_unassigned, reads_its_host, respelled, revised,
    varying, weighing, Host, SHIN, UNASSIGNED,
};
use cosmic_text::fontdb::ID;

/// The repository root.
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A one-node map whose spans are `spans`, each `(text, font, weight)`;
/// a `None` font names none.
fn map(spans: &[(&str, Option<&str>, u16)]) -> String {
    let spans: Vec<String> = spans
        .iter()
        .map(|(text, font, weight)| {
            let font = font.map_or(String::new(), |font| {
                format!(r#","font":{}"#, serde_json::json!(font))
            });
            format!(
                r#"{{"text":{}{font},"weight":{weight}}}"#,
                serde_json::json!(text)
            )
        })
        .collect();
    format!(
        r#"{{"format":1,"name":"fonts","nodes":[{{"id":1,"position":[0.0,0.0],"sections":[{{"spans":[{}]}}]}}]}}"#,
        spans.join(",")
    )
}

#[test]
fn test_reading_a_map_scans_no_host_font_and_asking_what_is_missing_scans_once() {
    // #329, the finding routed from #353: loading a map that named a font
    // built the whole font system, the host's font scan included, though
    // a load can be judged on the compiled faces' names alone. Now the
    // loader, the saver and the name checks read only those, so reading
    // and writing maps — naming compiled families, installed ones, or
    // none — scans nothing; asking which installed families this machine
    // lacks scans once, and only for a map that names one.
    //
    // Controls: `format::font` resolving names through the loaded-family
    // index (`loaded_families`) instead of the compiled one turns the
    // first count red at 1; `missing_families` asking the font system for
    // a map that names only compiled families turns the second red; a
    // second scan per question (no cached index) turns the last red at 2.
    if test_hosts::child().as_deref() == Some("scan") {
        let compiled = map(&[("Lord", Some("Public Pixel"), 700), ("God", None, 400)]);
        let installed = map(&[
            ("Lord", Some("Nope Sans"), 400),
            ("God", Some("Galatia SIL"), 400),
        ]);
        for text in [&compiled, &installed] {
            let doc = load(text).expect("the map loads");
            let saved = save(&doc).expect("the map saves");
            let again = load(&saved).expect("the saved map loads");
            assert_eq!(installed_families(&doc), installed_families(&again));
        }
        let doc = load(&compiled).expect("the map loads");
        println!("REPORT read {}", host_scans());
        assert!(missing_families(&doc).is_empty());
        println!("REPORT compiled-only {}", host_scans());
        let doc = load(&installed).expect("the map loads");
        let missing: Vec<String> = missing_families(&doc)
            .iter()
            .map(|missing| missing.family.to_string())
            .collect();
        println!("REPORT missing {missing:?}");
        println!("REPORT asked {}", host_scans());
        let _ = missing_families(&doc);
        println!("REPORT asked again {}", host_scans());
        return;
    }
    let report = in_a_child(
        "test_reading_a_map_scans_no_host_font_and_asking_what_is_missing_scans_once",
        "scan",
        &[],
    );
    assert_eq!(
        report,
        [
            "read 0",
            "compiled-only 0",
            r#"missing ["Nope Sans"]"#,
            "asked 1",
            "asked again 1",
        ],
        "host font scans, in a fresh process"
    );
}

/// The installed family the rescan test plants.
const PLANTED: &str = "Host Sans Hebrew";

/// Every glyph `text` projects to, as `text face weight`: the face by
/// PostScript name, the weight the shaper drew it at.
fn drawn(text: &str) -> Vec<String> {
    let doc = load(text).expect("the map loads");
    let mut layers = GlyphLayers::new();
    let mut fonts = FontSystemLease::new("tests/installed_fonts");
    Projector::project_full(&doc, &mut layers, &mut fonts);
    glyphs(&layers, &mut fonts)
}

/// Every glyph `layers` hold, as [`drawn`] lists them.
fn glyphs(layers: &GlyphLayers, fonts: &mut FontSystemLease) -> Vec<String> {
    let fs = fonts.fonts();
    let mut out = Vec::new();
    for layer in Layer::ALL {
        let tree = layers.tree(layer);
        for id in tree.root().descendants(tree.arena()) {
            let Some(run) = tree.arena()[id].get().glyph_run() else {
                continue;
            };
            // A box's lines, or a path's run (a link's body, its caps).
            let buffer = match run.shaped() {
                RunShape::Box(shaped) => &shaped.buffer,
                RunShape::Path { run, .. } => &run.buffer,
            };
            for line in buffer.layout_runs() {
                for glyph in line.glyphs {
                    let face = fs
                        .db()
                        .face(glyph.font_id)
                        .map(|face| face.post_script_name.clone());
                    out.push(format!(
                        "{} {} {}",
                        line.text.get(glyph.start..glyph.end).unwrap_or("?"),
                        face.unwrap_or_default(),
                        glyph.font_weight.0
                    ));
                }
            }
        }
    }
    out
}

/// Every face the font system holds, as its id and `id name`, in the
/// database's order — the order it iterates in.
fn faces() -> Vec<(ID, String)> {
    let mut fonts = FontSystemLease::new("tests/installed_fonts::faces");
    fonts
        .fonts()
        .db()
        .faces()
        .map(|face| (face.id, format!("{:?} {}", face.id, face.post_script_name)))
        .collect()
}

#[test]
fn test_a_missing_family_draws_in_the_stand_in_until_installed_and_rescanned() {
    // #329: a map naming a family this machine lacks loads, reports it
    // missing, and draws its text in the stand-in, the default face, at
    // the span's weight. Once the family is installed, a rescan adds its
    // faces, renumbering none the font system holds, and the map, projected
    // again, draws in it — and so does a projection kept from before,
    // updated for the found family alone (`Projector::update_faces`). A
    // rescan that finds nothing new changes nothing: the faces and the
    // face-set generation are exactly as they were. Two rescans that
    // overlap — both looking at the host before either adds — add the face
    // once and move the generation once.
    //
    // The child's fontconfig names three directories, in order: the
    // compiled Noto Sans Hebrew unrenamed, which shadows a compiled family
    // and so is kept out when the font system is built; a renamed copy of
    // Noto Sans Devanagari (`Host Sans Devanagari`), a host face that
    // joins it; and one empty until the child plants a renamed copy of
    // Noto Sans Hebrew in it (`Host Sans Hebrew`). The host is an adversary
    // only where fontdb reads `FONTCONFIG_FILE` (Linux), so a target where
    // the host index is not what the fontconfig names skips with a note,
    // and fails where `MANDALA_REQUIRE_FONTCONFIG_HOSTS` is set, as CI sets
    // it.
    //
    // Controls: `rescan_installed` adding no face turns the "after
    // install" arm red (still missing, still the stand-in);
    // `rescan_installed` bumping the generation unconditionally turns the
    // "nothing new" arms red; `font_pin` ignoring an installed family
    // turns the drawing after the rescan red (Noto Sans Hebrew, the
    // compiled fallback); `shadows_a_compiled_family` answering `true`
    // for every face turns the found list red; a path not drawn keeping its
    // shapings (no `forget_shapings` in `path_resolve`'s undrawn branch)
    // turns the link arm red, its Hebrew still the compiled fallback's; the
    // metric caches keyed without the face-set generation turn the measured
    // arm red (`true false true`, the stale `.notdef` advance);
    // `forget_shapings` dropping nothing turns the kept projection's arm
    // red (its Hebrew still the compiled fallback's);
    // `HeldFaces::has_taken` never finding the faces held turns the overlap
    // arm red (the generation moved again).
    if test_hosts::child().as_deref() == Some("rescan") {
        let dir = font_dir();
        println!("REPORT host {:?}", host_listing());
        let text = map(&[("Shalom ", Some(PLANTED), 700), ("שלום", Some(PLANTED), 400)]);
        let doc = load(&text).expect("the map loads");
        let names = |doc: &baumhard::document::ids::Document| -> Vec<String> {
            missing_families(doc)
                .iter()
                .map(|missing| missing.family.to_string())
                .collect()
        };
        println!("REPORT missing {:?}", names(&doc));
        println!("REPORT before {:?}", drawn(&text));
        // A link and a far one drawn in the planted family, whose
        // target is hidden across the rescan and shown after it: a path not
        // drawn reads no text, so the rescan does not reach it, and it must
        // shape anew when it is drawn again.
        let mut link_doc = load(&link_map()).expect("the link map loads");
        link_doc.take_changes();
        let mut link_layers = GlyphLayers::new();
        let mut link_view = {
            let mut fonts = FontSystemLease::new("tests/installed_fonts::link");
            Projector::project_full(&link_doc, &mut link_layers, &mut fonts)
        };
        set_hidden(&mut link_doc, &mut link_view, &mut link_layers, true);
        // A projection kept across the rescan, as an open map's view is.
        let mut kept_layers = GlyphLayers::new();
        let mut kept = {
            let mut fonts = FontSystemLease::new("tests/installed_fonts::kept");
            Projector::project_full(&doc, &mut kept_layers, &mut fonts)
        };
        let (faces_before, generation_before) = (faces(), face_set_generation());
        println!(
            "REPORT held {:?}",
            faces_before
                .iter()
                .filter(|(_, face)| face.contains(" HostSans"))
                .map(|(_, face)| face.split_once(' ').map_or(face.as_str(), |(_, name)| name))
                .collect::<Vec<_>>()
        );
        println!("REPORT rescan-1 {:?}", rescan_installed([PLANTED]));
        println!(
            "REPORT unchanged-1 {} {}",
            faces() == faces_before,
            face_set_generation() == generation_before
        );
        // Measured before the family is installed: a cluster no face maps.
        let measure = || {
            (
                baumhard::font::metric_cache::glyph_advance(None, 16.0, UNASSIGNED),
                baumhard::font::metric_cache::glyph_ink(None, 16.0, UNASSIGNED).advance,
            )
        };
        let unmapped = measure();
        std::fs::write(
            dir.join("HostSansHebrew.ttf"),
            respelled(&mapping_unassigned(&hebrew()), b"Host"),
        )
        .expect("a planted face");
        // Two rescans that overlap: both look at the host before either
        // adds what it found.
        let (first, second) = (scan_host(), scan_host());
        println!("REPORT rescan-2 {:?}", adopt_scan(first));
        // Measured again once it is: the planted face maps it to the glyph
        // of tav, whose advance the compiled Hebrew face measures.
        let tav = baumhard::font::metric_cache::glyph_advance(None, 16.0, "\u{05EA}");
        println!(
            "REPORT measured {} {} {}",
            unmapped != (tav, tav),
            measure() == (tav, tav),
            unmapped.0 != tav
        );
        let after = faces();
        let added: Vec<&(ID, String)> = after.iter().filter(|face| !faces_before.contains(face)).collect();
        println!(
            "REPORT kept {} added {:?} generation {}",
            faces_before.iter().all(|face| after.contains(face)),
            added
                .iter()
                .map(|(_, face)| face.split_once(' ').map_or(face.as_str(), |(_, name)| name))
                .collect::<Vec<_>>(),
            face_set_generation() - generation_before
        );
        // The kept projection, told the family's faces came: what the view
        // of an open map does after a rescan that found it.
        {
            let mut fonts = FontSystemLease::new("tests/installed_fonts::update_faces");
            let _ = kept.update_faces(&doc, &[], &[PLANTED], &mut kept_layers, &mut fonts);
            println!("REPORT updated {:?}", glyphs(&kept_layers, &mut fonts));
        }
        {
            let mut fonts = FontSystemLease::new("tests/installed_fonts::link_faces");
            let _ = link_view.update_faces(&link_doc, &[], &[PLANTED], &mut link_layers, &mut fonts);
        }
        set_hidden(&mut link_doc, &mut link_view, &mut link_layers, false);
        {
            let mut fonts = FontSystemLease::new("tests/installed_fonts::link_glyphs");
            let hebrew: Vec<String> = glyphs(&link_layers, &mut fonts)
                .into_iter()
                .filter(|glyph| glyph.starts_with(|c: char| ('\u{0590}'..='\u{05FF}').contains(&c)))
                .collect();
            println!("REPORT link {hebrew:?}");
        }
        let (faces_first, generation_first) = (faces(), face_set_generation());
        println!(
            "REPORT overlap {:?} {} {}",
            adopt_scan(second),
            faces() == faces_first,
            face_set_generation() == generation_first
        );
        let (faces_found, generation_found) = (faces(), face_set_generation());
        println!("REPORT rescan-3 {:?}", rescan_installed([PLANTED]));
        println!(
            "REPORT unchanged-3 {} {}",
            faces() == faces_found,
            face_set_generation() == generation_found
        );
        let doc = load(&text).expect("the map loads again");
        println!("REPORT missing-after {:?}", names(&doc));
        println!("REPORT after {:?}", drawn(&text));
        return;
    }
    let host = Host::new("installed_fonts", &["shadowing", "joining", "fonts"]);
    std::fs::write(host.dir("shadowing").join("NotoSansHebrew-Regular.ttf"), hebrew())
        .expect("a shadowing face");
    let devanagari = std::fs::read(
        root().join("lib/baumhard/src/font/fonts/noto-sans-devanagari-font/NotoSansDevanagari-Regular.ttf"),
    )
    .expect("the compiled Devanagari face");
    std::fs::write(
        host.dir("joining").join("HostSansDevanagari.ttf"),
        respelled(&devanagari, b"Host"),
    )
    .expect("a joining face");
    let report = host.run(
        "test_a_missing_family_draws_in_the_stand_in_until_installed_and_rescanned",
        "rescan",
    );
    if !reads_its_host(
        report[0].trim_start_matches("host "),
        &["NotoSansHebrew-Regular", "HostSansDevanagari-Regular"],
    ) {
        return;
    }
    let line = |prefix: &str| -> &str {
        report
            .iter()
            .find_map(|line| line.strip_prefix(prefix))
            .unwrap_or_else(|| panic!("the child reports {prefix:?}: {report:?}"))
    };
    let stand_in = "InterVariable";
    assert_eq!(
        STAND_IN, "Inter Variable",
        "precondition: the stand-in is the default face"
    );
    assert_eq!(
        line("missing "),
        r#"["Host Sans Hebrew"]"#,
        "before it is installed"
    );
    let before = parse_list(line("before "));
    let latin: Vec<&String> = before
        .iter()
        .filter(|glyph| glyph.starts_with(|c: char| c.is_ascii_alphabetic()))
        .collect();
    assert_eq!(
        latin.len(),
        6,
        "precondition: every Latin glyph is read ({before:?})"
    );
    for glyph in &latin {
        assert!(
            glyph.ends_with(&format!(" {stand_in} 700")),
            "a missing family's Latin text is the stand-in's, at its span's weight: {glyph}"
        );
    }
    assert!(
        before
            .iter()
            .any(|glyph| glyph.contains(" NotoSansHebrew-Regular ")),
        "the Hebrew is the compiled fallback's while the family is missing: {before:?}"
    );
    assert_eq!(
        line("held "),
        r#"["HostSansDevanagari-Regular"]"#,
        "the host face that shadows no compiled family joins the font system"
    );
    assert_eq!(line("rescan-1 "), "[]");
    assert_eq!(
        line("unchanged-1 "),
        "true true",
        "a rescan that finds nothing changes nothing"
    );
    assert_eq!(line("rescan-2 "), r#"["Host Sans Hebrew"]"#);
    assert_eq!(
        line("kept "),
        r#"true added ["HostSansHebrew-Regular"] generation 1"#,
        "the rescan adds the planted face, renumbering none, and moves the generation once"
    );
    assert_eq!(
        line("measured "),
        "true true true",
        "a cluster measured before the rescan is measured again after it, in the face it added"
    );
    assert_eq!(
        line("overlap "),
        "[] true true",
        "an overlapping rescan adds nothing the first added, and moves no generation"
    );
    assert_eq!(line("rescan-3 "), "[]");
    assert_eq!(
        line("unchanged-3 "),
        "true true",
        "a second rescan changes nothing"
    );
    assert_eq!(
        line("missing-after "),
        "[]",
        "the installed family is no longer missing"
    );
    let after = parse_list(line("after "));
    let link = parse_list(line("link "));
    let drawn = |letter: char| link.iter().filter(|glyph| glyph.starts_with(letter)).count();
    assert_eq!(
        "שלום".chars().map(drawn).collect::<Vec<_>>(),
        [1; 4],
        "precondition: the body of the line drawn whole is read ({link:?})"
    );
    assert_eq!(
        "דה".chars().map(drawn).collect::<Vec<_>>(),
        [2; 2],
        "precondition: the far line's label is read, at both its ends ({link:?})"
    );
    assert!(
        "בג".chars().all(|letter| drawn(letter) >= 10),
        "precondition: its trails are read, its body's letters over and over ({link:?})"
    );
    let stale: Vec<&String> = link
        .iter()
        .filter(|glyph| !glyph.contains(" HostSansHebrew-Regular "))
        .collect();
    assert!(
        stale.is_empty(),
        "links hidden across the rescan draw in the found family once shown; still in another face: {stale:?}"
    );
    assert_eq!(
        parse_list(line("updated ")),
        after,
        "the projection kept across the rescan, updated for the found family, draws what a full projection does"
    );
    let hebrew: Vec<&String> = after
        .iter()
        .filter(|glyph| !glyph.starts_with(|c: char| c.is_ascii()))
        .collect();
    assert_eq!(
        hebrew.len(),
        4,
        "precondition: every Hebrew glyph is read ({after:?})"
    );
    for glyph in &hebrew {
        assert!(
            glyph.contains(" HostSansHebrew-Regular "),
            "the installed family draws its text once found: {glyph}"
        );
    }
}

#[test]
fn test_the_first_open_at_launch_rescans_nothing_the_build_just_scanned() {
    // #329, the review of #390: at launch the font system is built with a
    // scan of the host, and the first map's missing families would be
    // looked up again milliseconds later — two scans of every installed
    // font where one suffices. `rescan_installed_at_launch` skips the
    // second while the build's scan is the latest; once anything has
    // scanned since, it rescans, as every later open does.
    //
    // Control: `rescan_installed_at_launch` calling `rescan_installed`
    // unconditionally turns the first two counts red (2 and 3).
    if test_hosts::child().as_deref() == Some("launch") {
        let text = map(&[("Lord", Some("Nope Sans"), 400)]);
        let doc = load(&text).expect("the map loads");
        let missing: Vec<String> = missing_families(&doc)
            .iter()
            .map(|missing| missing.family.to_string())
            .collect();
        println!("REPORT built {}", host_scans());
        let names = || missing.iter().map(String::as_str);
        println!(
            "REPORT at-launch {:?} {}",
            rescan_installed_at_launch(names()),
            host_scans()
        );
        println!("REPORT at-launch-again {}", {
            let _ = rescan_installed_at_launch(names());
            host_scans()
        });
        println!("REPORT rescan {:?} {}", rescan_installed(names()), host_scans());
        println!("REPORT at-launch-after {}", {
            let _ = rescan_installed_at_launch(names());
            host_scans()
        });
        return;
    }
    let report = in_a_child(
        "test_the_first_open_at_launch_rescans_nothing_the_build_just_scanned",
        "launch",
        &[],
    );
    assert_eq!(
        report,
        [
            "built 1",
            "at-launch [] 1",
            "at-launch-again 1",
            "rescan [] 2",
            "at-launch-after 3",
        ],
        "host font scans, in a fresh process"
    );
}

/// A map of two nodes and two links from the first to the second, each
/// in the planted family: one whose body is four Hebrew letters, and a
/// far one whose trail and label are two each.
fn link_map() -> String {
    let font = serde_json::json!(PLANTED);
    format!(
        r#"{{"format":1,"name":"link","nodes":[{{"id":1,"position":[0.0,0.0],"sections":[{{"spans":[{{"text":"a"}}]}}],"links":[{{"to":2,"spans":[{{"text":"שלום","font":{font}}}]}},{{"to":2,"far":true,"spans":[{{"text":"בג","font":{font}}}],"label":{{"spans":[{{"text":"דה","font":{font}}}]}}}}]}},{{"id":2,"position":[600.0,0.0],"sections":[{{"spans":[{{"text":"b"}}]}}]}}]}}"#
    )
}

/// Hide or show node 2 of `doc` through the writer, and bring `projector`
/// and `layers` up to date with the change.
fn set_hidden(
    doc: &mut baumhard::document::ids::Document,
    projector: &mut Projector,
    layers: &mut GlyphLayers,
    hidden: bool,
) {
    use baumhard::document::element::DocKind;
    use baumhard::document::ids::NodeIdent;
    use baumhard::document::mutation::compose;
    use baumhard::document::mutation::ops::{DocMutation, NodeOp};
    use baumhard::document::writer::{ChangeSource, EditRequest};
    let node = doc.node_by_ident(NodeIdent(2)).expect("node 2");
    let steps = compose::set(
        doc,
        DocKind::Node,
        vec![DocMutation::Node(NodeOp::SetHidden(hidden))],
        &[node],
    )
    .expect("the steps");
    doc.apply(EditRequest::new(steps, "hide"), ChangeSource::Action)
        .expect("the change applies");
    let changes = doc.take_changes();
    let mut fonts = FontSystemLease::new("tests/installed_fonts::set_hidden");
    let _ = projector.update(doc, &changes, layers, &mut fonts);
}

/// A list a child printed with `{:?}`, read back.
fn parse_list(text: &str) -> Vec<String> {
    serde_json::from_str(text).unwrap_or_else(|error| panic!("a list: {error}: {text}"))
}

/// Every glyph `layers` hold, as `cluster face weight glyph advance`: all
/// that says how it is drawn but the face's id, which another process does
/// not share.
fn laid_in(layers: &GlyphLayers, fonts: &mut FontSystemLease) -> Vec<String> {
    let fs = fonts.fonts();
    let mut out = Vec::new();
    for layer in Layer::ALL {
        let tree = layers.tree(layer);
        for id in tree.root().descendants(tree.arena()) {
            let Some(run) = tree.arena()[id].get().glyph_run() else {
                continue;
            };
            let buffer = match run.shaped() {
                RunShape::Box(shaped) => &shaped.buffer,
                RunShape::Path { run, .. } => &run.buffer,
            };
            for line in buffer.layout_runs() {
                for glyph in line.glyphs {
                    out.push(format!(
                        "{} {} {} {} {}",
                        line.text.get(glyph.start..glyph.end).unwrap_or("?"),
                        fs.db()
                            .face(glyph.font_id)
                            .map_or("(no face)", |face| face.post_script_name.as_str()),
                        glyph.font_weight.0,
                        glyph.glyph_id,
                        glyph.w
                    ));
                }
            }
        }
    }
    out
}

/// [`laid_in`] of a full projection of `text`.
fn laid(text: &str) -> Vec<String> {
    let doc = load(text).expect("the map loads");
    let mut layers = GlyphLayers::new();
    let mut fonts = FontSystemLease::new("tests/installed_fonts::laid");
    Projector::project_full(&doc, &mut layers, &mut fonts);
    laid_in(&layers, &mut fonts)
}

/// `list` as [`parse_list`] reads it. (`{:?}` escapes an unassigned code
/// point as JSON does not.)
fn as_list(list: &[String]) -> String {
    serde_json::to_string(list).expect("a list of strings")
}

/// The words of the one glyph of `glyphs` ([`laid_in`]) that draws
/// `cluster` at weight 400: the cluster, its face, weight, glyph id and
/// advance.
fn the_glyph<'a>(glyphs: &'a [String], cluster: &str) -> Vec<&'a str> {
    let found: Vec<Vec<&str>> = glyphs
        .iter()
        .map(|glyph| glyph.split(' ').collect::<Vec<&str>>())
        .filter(|words| words[0] == cluster && words[words.len() - 3] == "400")
        .collect();
    let [glyph] = found.as_slice() else {
        panic!("one glyph draws {cluster:?} at 400: {glyphs:?}");
    };
    glyph.clone()
}

#[test]
fn test_equal_host_faces_are_tried_alike_in_every_directory_order() {
    // #402: which of two installed faces draws a character no compiled
    // face holds, where weight, stretch and slant leave them equal, was
    // the one loaded first — the order the host's directories list their
    // files in, so two launches could lay a map differently. The same is
    // true of a family a span names, installed twice in two versions. Here
    // two hosts have the same four files in four directories, listed one
    // way and the other: two families that both map U+05EB, and two
    // revisions of a third. Both draw the character in the family first by
    // name, and the named family in its newest revision.
    //
    // Controls: `complete_font_system` ranking no face turns the two hosts
    // apart, both lines; cosmic-text's `query_ranked` answering with
    // `db.query` alone turns the named family's line alone.
    const TEST: &str = "test_equal_host_faces_are_tried_alike_in_every_directory_order";
    const DIRS: [&str; 4] = ["zeta", "old", "able", "new"];
    const LISTED: [&str; 4] = [
        "ZetaSansHebrew-Regular",
        "TwinSansHebrew-Regular",
        "AbleSansHebrew-Regular",
        "TwinSansHebrew-Regular",
    ];
    if test_hosts::child().as_deref() == Some("order") {
        println!("REPORT host {:?}", host_listing());
        let text = map(&[
            (UNASSIGNED, None, 400),
            (SHIN, Some("Twin Sans Hebrew"), 400),
            ("\u{05E8}", None, 400),
        ]);
        println!("REPORT laid {}", as_list(&laid(&text)));
        return;
    }
    let host = Host::new("order", &DIRS);
    let mapped = mapping_unassigned(&hebrew());
    for (dir, face) in [
        ("zeta", respelled(&mapped, b"Zeta")),
        ("able", respelled(&mapped, b"Able")),
        ("old", revised(&respelled(&hebrew(), b"Twin"), 1)),
        // Its letters are each drawn as the one before.
        ("new", revised(&respelled(&mapped, b"Twin"), 2)),
    ] {
        std::fs::write(host.dir(dir).join("face.ttf"), face).expect("a planted face");
    }
    let mut answers = Vec::new();
    for turned in [false, true] {
        let (mut dirs, mut listed) = (DIRS, LISTED);
        if turned {
            dirs.reverse();
            listed.reverse();
        }
        host.list(&dirs);
        let report = host.run(TEST, "order");
        let [read, laid] = report.as_slice() else {
            panic!("the child reports two lines: {report:?}");
        };
        if !reads_its_host(read.trim_start_matches("host "), &listed) {
            return;
        }
        answers.push(parse_list(laid.trim_start_matches("laid ")));
    }
    assert_eq!(
        answers[0], answers[1],
        "two hosts with the same fonts, their directories listed the other way round, draw alike"
    );
    assert_eq!(
        the_glyph(&answers[0], UNASSIGNED)[1],
        "AbleSansHebrew-Regular",
        "the family first by name draws what no compiled face holds"
    );
    let (named, resh) = (the_glyph(&answers[0], SHIN), the_glyph(&answers[0], "\u{05E8}"));
    assert_eq!(
        (named[1], resh[1]),
        ("TwinSansHebrew-Regular", "NotoSansHebrew-Regular"),
        "precondition: the named family draws its letter, and the compiled face the other"
    );
    assert_eq!(
        named[3], resh[3],
        "the named family's newest revision draws it: its shin is the glyph of a resh"
    );
}

#[test]
fn test_a_rescan_draws_every_character_as_a_launch_would() {
    // #402: a rescan leaves the font system with the faces, in the order,
    // that a launch on the same host begins with, and an open map's
    // projection, told what changed, draws as both do. Through a font
    // later by name installed, then one first by name (with one more family
    // and a byte-identical copy beside it), nothing changed, a file with
    // another version of the same length and time in its place, and the
    // font uninstalled. After each, the kept projection, a full one, and a
    // full one in a process launched on that host are the same glyphs;
    // nothing is drawn in a face that is gone, nor can be; and the family
    // named, once uninstalled, is missing.
    //
    // Controls: a rescan leaving the ranks as the build gave them turns
    // "a later family" red, against the launch; `HeldFaces::take` removing no
    // face turns "replaced" red; `Version` keeping only the length and the
    // time of modification turns it red too (the rescan finds nothing);
    // `update_faces` reaching no `LastPass` reader turns the kept
    // projection red at "installed", the character of the node that names
    // no installed family still the old family's; `set_face_ranks` keeping
    // the fonts of a face that is gone turns its `get_font` red;
    // `has_taken` never finding the faces held turns "nothing changed" red;
    // `set_face_ranks` keeping the code point answers or the shape plans of
    // a face that is gone turns the count of what is kept red.
    const TEST: &str = "test_a_rescan_draws_every_character_as_a_launch_would";
    const ABLE: &str = "Able Sans Hebrew";
    // The named family's letter in one node, and in another, which names no
    // installed family, the character only an installed face draws.
    let text = || {
        let section = |spans: serde_json::Value| serde_json::json!([{ "spans": spans }]);
        serde_json::json!({"format": 1, "name": "rescan", "nodes": [
            {"id": 1, "position": [0.0, 0.0],
             "sections": section(serde_json::json!([{"text": SHIN, "font": ABLE}]))},
            {"id": 2, "position": [400.0, 0.0],
             "sections": section(serde_json::json!([
                {"text": UNASSIGNED}, {"text": UNASSIGNED, "weight": 700}, {"text": "plain"}
             ]))},
        ]})
        .to_string()
    };
    match test_hosts::child().as_deref() {
        Some("launch") => {
            println!("REPORT {}", as_list(&laid(&text())));
            return;
        }
        Some("rescan") => {}
        _ => {
            let host = Host::new("rescan", &["fonts"]);
            std::fs::write(
                host.dir("fonts").join("zeta.ttf"),
                respelled(&mapping_unassigned(&hebrew()), b"Zeta"),
            )
            .expect("a planted face");
            let report = host.run(TEST, "rescan");
            reads_its_host(report[0].trim_start_matches("host "), &["ZetaSansHebrew-Regular"]);
            return;
        }
    }
    let listed = host_listing();
    println!("REPORT host {listed:?}");
    if listed != ["ZetaSansHebrew-Regular"] {
        return;
    }
    let dir = font_dir();
    let doc = load(&text()).expect("the map loads");
    let mut layers = GlyphLayers::new();
    let mut projector = {
        let mut fonts = FontSystemLease::new("tests/installed_fonts::rescan");
        Projector::project_full(&doc, &mut layers, &mut fonts)
    };
    let mut follow = |changed: &[String]| {
        let changed: Vec<&str> = changed.iter().map(String::as_str).collect();
        let mut fonts = FontSystemLease::new("tests/installed_fonts::follow");
        projector
            .update_faces(&doc, &[], &changed, &mut layers, &mut fonts)
            .discard(&mut layers);
        laid_in(&layers, &mut fonts)
    };
    // The kept projection's glyphs, held to a full projection's and to a
    // launch's.
    let settled = |state: &str, kept: Vec<String>| -> Vec<String> {
        let launched = in_a_child(TEST, "launch", &[]);
        assert_eq!(
            laid(&text()),
            parse_list(&launched[0]),
            "{state}: a full projection after the rescan, and a launch"
        );
        assert_eq!(
            kept,
            parse_list(&launched[0]),
            "{state}: the kept projection, and a launch"
        );
        assert!(
            !kept.iter().any(|glyph| glyph.contains("(no face)")),
            "{state}: no glyph is drawn in a face that is gone: {kept:?}"
        );
        kept
    };
    let missing = || -> Vec<String> {
        missing_families(&load(&text()).expect("the map loads"))
            .iter()
            .map(|missing| missing.family.to_string())
            .collect()
    };
    let named = |name: &str| -> Vec<ID> {
        faces()
            .into_iter()
            .filter(|(_, face)| face.ends_with(name))
            .map(|(id, _)| id)
            .collect()
    };
    let first = settled("at launch", follow(&[]));
    assert_eq!(
        the_glyph(&first, UNASSIGNED)[1],
        "ZetaSansHebrew-Regular",
        "precondition: the one host face draws what no compiled face holds"
    );
    assert_eq!(missing(), [ABLE]);
    let zeta = named("ZetaSansHebrew-Regular");

    // Installed: a family later by name, which takes nothing.
    std::fs::write(
        dir.join("zulu.ttf"),
        respelled(&mapping_unassigned(&hebrew()), b"Zulu"),
    )
    .expect("a planted face");
    let changed = rescan_host();
    assert_eq!(changed, ["Zulu Sans Hebrew"], "a later family");
    assert_eq!(
        settled("a later family", follow(&changed)),
        first,
        "a family later by name than the one that draws takes nothing from it"
    );

    // Installed: a family first by name, a copy of its file, and another.
    let able = revised(&respelled(&mapping_unassigned(&hebrew()), b"Able"), 1);
    std::fs::write(dir.join("able.ttf"), &able).expect("a planted face");
    std::fs::write(dir.join("copy.ttf"), &able).expect("its copy");
    std::fs::write(
        dir.join("mike.ttf"),
        respelled(&mapping_unassigned(&hebrew()), b"Mike"),
    )
    .expect("another");
    let changed = rescan_host();
    assert_eq!(changed, [ABLE, "Mike Sans Hebrew"], "installed");
    let glyphs = settled("installed", follow(&changed));
    for cluster in [UNASSIGNED, SHIN] {
        assert_eq!(
            the_glyph(&glyphs, cluster)[1],
            "AbleSansHebrew-Regular",
            "installed: the family first by name draws {cluster:?}"
        );
    }
    assert_eq!(missing(), Vec::<String>::new());
    assert_eq!(
        named("ZetaSansHebrew-Regular"),
        zeta,
        "a face still there keeps its id"
    );

    // Nothing changed: no generation, no shaping, no glyph written.
    let (generation, shapes) = (face_set_generation(), cosmic_text::shape_work().shapes);
    assert_eq!(rescan_host(), Vec::<String>::new(), "nothing changed");
    let kept = follow(&[]);
    assert_eq!(
        (face_set_generation(), cosmic_text::shape_work().shapes),
        (generation, shapes),
        "a rescan that finds the faces held shapes nothing"
    );
    assert_eq!(kept, glyphs);

    // Another version in its place, of the same length and time, that
    // draws the letter otherwise and no longer maps U+05EB.
    std::fs::remove_file(dir.join("copy.ttf")).expect("the copy goes");
    let path = dir.join("able.ttf");
    let modified = std::fs::metadata(&path)
        .and_then(|data| data.modified())
        .expect("its time");
    let gone = named("AbleSansHebrew-Regular");
    assert_eq!(gone.len(), 2, "precondition: the face and its copy are held");
    // What the font system keeps for the face that draws: fonts, code point
    // answers and shape plans. cosmic-text asks for the second only of
    // monospaced text, which nothing here is, so it is asked for here.
    // Which of the two draws is the one the directory lists first, a file
    // system's own order: `able.ttf` alone answers where it is that one, the
    // copy's file being gone, and both where it is the copy, held already.
    {
        let mut fonts = FontSystemLease::new("tests/installed_fonts::asked");
        let asked = gone.iter().filter_map(|id| {
            let weight = cosmic_text::fontdb::Weight(400);
            fonts
                .fonts()
                .get_font_supported_codepoints_in_word(*id, weight, SHIN)
        });
        assert_ne!(asked.count(), 0, "precondition: the face that draws is asked");
    }
    let kept_for_gone = || -> Vec<usize> {
        let mut fonts = FontSystemLease::new("tests/installed_fonts::kept_for");
        let kept = gone.iter().map(|id| fonts.fonts().kept_for(*id));
        kept.fold(vec![0; 3], |sum, kept| {
            sum.iter().zip(kept).map(|(sum, kept)| sum + kept).collect()
        })
    };
    assert!(
        !kept_for_gone().contains(&0),
        "precondition: each is kept for a face that draws: {:?}",
        kept_for_gone()
    );
    let newer = revised(&respelled(&hebrew(), b"Able"), 2);
    assert_eq!(newer.len(), able.len(), "precondition: of the same length");
    // Installed by rename, which leaves the old file whole for its readers.
    let beside = font_dir().with_file_name("newer.ttf");
    std::fs::write(&beside, newer).expect("the newer version");
    std::fs::File::options()
        .write(true)
        .open(&beside)
        .and_then(|file| file.set_modified(modified))
        .expect("the time put back");
    std::fs::rename(&beside, &path).expect("the newer version takes its place");
    let changed = rescan_host();
    assert_eq!(changed, [ABLE], "replaced");
    assert_eq!(kept_for_gone(), [0; 3], "nothing is kept for a face that is gone");
    let replaced = settled("replaced", follow(&changed));
    let shin = the_glyph(&replaced, SHIN);
    assert_eq!(
        (the_glyph(&replaced, UNASSIGNED)[1], shin[1]),
        ("MikeSansHebrew-Regular", "AbleSansHebrew-Regular"),
        "replaced: the next family draws what the newer version no longer holds"
    );
    assert_ne!(
        shin,
        the_glyph(&glyphs, SHIN),
        "the letter is the newer version's"
    );
    let now = named("AbleSansHebrew-Regular");
    assert!(
        now.len() == 1 && !gone.contains(&now[0]),
        "another version is another face: {gone:?}, then {now:?}"
    );
    {
        let mut fonts = FontSystemLease::new("tests/installed_fonts::gone");
        for id in &gone {
            assert!(
                fonts
                    .fonts()
                    .get_font(*id, cosmic_text::fontdb::Weight(400))
                    .is_none(),
                "nothing can be drawn in a face that is gone"
            );
        }
    }

    // Uninstalled: the family is missing, its text back in the fallback.
    std::fs::remove_file(&path).expect("the face goes");
    let changed = rescan_host();
    assert_eq!(changed, [ABLE], "uninstalled");
    let glyphs = settled("uninstalled", follow(&changed));
    assert_eq!(
        the_glyph(&glyphs, SHIN)[1],
        "NotoSansHebrew-Regular",
        "uninstalled: the letter is the compiled face's again"
    );
    assert_eq!(missing(), [ABLE], "a map that names it reports it missing");
}

#[test]
fn test_a_directory_listed_twice_holds_each_font_once() {
    // A host may list a directory twice, or a directory and one inside it,
    // and then finds each font of it twice. Each is held once, and a rescan
    // of the host as it was finds nothing.
    //
    // Control: `HostScan::of` keeping both turns it red, at the faces held
    // and at the rescan, which reports the family every time.
    const TEST: &str = "test_a_directory_listed_twice_holds_each_font_once";
    if test_hosts::child().as_deref() == Some("twice") {
        println!("REPORT {}", as_list(&host_listing()));
        let held = faces()
            .iter()
            .filter(|(_, face)| face.ends_with("ZetaSansHebrew-Regular"))
            .count();
        let generation = face_set_generation();
        let changed = [rescan_host(), rescan_host()];
        println!("REPORT {held} {changed:?} {}", face_set_generation() - generation);
        return;
    }
    let host = Host::new("twice", &["fonts"]);
    std::fs::write(host.dir("fonts").join("zeta.ttf"), respelled(&hebrew(), b"Zeta"))
        .expect("a planted face");
    host.list(&["fonts", "fonts"]);
    let report = host.run(TEST, "twice");
    if reads_its_host(&report[0], &["ZetaSansHebrew-Regular"; 2]) {
        assert_eq!(report[1], "1 [[], []] 0");
    }
}

/// Longer than the step a file system writes times down in, 20 ms at the
/// slowest of those a test runs on (`font::host_faces`): a scan begun this
/// long after a font file changed tells the file by its version alone.
const PAST_THE_STEP: Duration = Duration::from_millis(100);

/// Have the font system hold the faces of the font file at `path` in doubt:
/// put a file of the same bytes in its place, and take in a scan begun within
/// the step of that, which cannot tell the file by its version alone. A scan
/// that took longer than the step may have begun outside it, so it is
/// dropped, and another file put there. `family` is what the scan taken in
/// must find changed, and nothing else.
fn hold_in_doubt(path: &Path, family: &str) {
    let data = std::fs::read(path).expect("the font");
    let beside = font_dir().with_file_name("beside.ttf");
    for _ in 0..1000 {
        std::fs::write(&beside, &data).expect("a font of the same bytes");
        std::fs::rename(&beside, path).expect("it takes the other's place");
        let look = scan_host();
        let ended = SystemTime::now();
        let changed = std::fs::metadata(path).and_then(|data| data.modified());
        if changed.expect("its time") + Duration::from_millis(20) >= ended {
            assert_eq!(
                adopt_scan(look),
                [family],
                "precondition: the scan is taken in, and holds the file put there"
            );
            return;
        }
    }
    panic!("precondition: no scan ended within the step of the file's time");
}

#[test]
fn test_a_font_that_could_not_be_read_for_a_while_is_drawn_after_a_rescan() {
    // A font's directory is moved away and back, or its volume was not
    // mounted: the file is the one it was, but cosmic-text keeps the failed
    // load. A rescan that finds it readable again says so, and the map is
    // laid as a launch lays it; one that finds it still away changes nothing,
    // however often.
    //
    // The font system finds out in one of two places, and each is the only
    // one on a host of its own. "matched": which faces are tried at a weight
    // was settled by other text while the font was there, so only loading it
    // fails. "varying": a family of two variable fonts, the one that goes
    // the nearer to 700 by its own weight. Text at 400 has read both axes and
    // loaded the other. Which is tried at 700 is settled while the nearer has
    // no axis to read, so the other draws the letter, and nothing tries to
    // load the one away.
    //
    // A face is held in one of two ways, and each host is run in both,
    // whatever the machine's pace: "certain", by a scan begun long after its
    // file changed, or "in doubt", by one begun so soon after that the file's
    // content is kept beside its version, and compared at the next scan.
    //
    // `HeldFaces::settle` taking a file it cannot read for one that changed
    // turns "still away" red on both hosts in doubt, and on neither certain
    // (what CI met, where the child started within the step of the planting).
    //
    // Controls: `adopt_scan` not asking for faces to read again turns "back"
    // red on both hosts (nothing reported, U+05EB still `.notdef`), and
    // moving the generation whenever there is one turns "still away" red.
    // `FontSystem::get_font` noting no face turns "back" red on "matched",
    // and `read_faces_again` keeping the failed load, or the code point found
    // drawn by no face, its glyphs. `FontMatchKey::new` noting none turns
    // "back" red on "varying", and `read_faces_again` keeping the lists of
    // faces to try, its glyphs.
    const TEST: &str = "test_a_font_that_could_not_be_read_for_a_while_is_drawn_after_a_rescan";
    const ZETA: &str = "Zeta Sans Hebrew";
    let child = test_hosts::child();
    let (host, held) = match child.as_deref().and_then(|child| child.split_once(", ")) {
        Some(child) => child,
        None => {
            let zeta = respelled(&mapping_unassigned(&hebrew()), b"Zeta");
            // It maps each letter to another glyph than `zeta` does.
            let stays = varying(&respelled(&hebrew(), b"Zeta"));
            let nearer = varying(&weighing(&zeta, 600));
            for (what, goes, stays) in [("matched", zeta, None), ("varying", nearer, Some(stays))] {
                for held in ["certain", "in doubt"] {
                    let host = Host::new("away", &["fonts"]);
                    let dir = host.dir("fonts").join("sub");
                    std::fs::create_dir(&dir).expect("a directory");
                    std::fs::write(dir.join("zeta.ttf"), &goes).expect("a planted face");
                    if let Some(stays) = &stays {
                        std::fs::write(host.dir("fonts").join("stays.ttf"), stays).expect("a planted face");
                    }
                    std::thread::sleep(PAST_THE_STEP);
                    let report = host.run(TEST, &format!("{what}, {held}"));
                    let planted = 1 + usize::from(stays.is_some());
                    reads_its_host(&report[0], &["ZetaSansHebrew-Regular"; 2][..planted]);
                }
            }
            return;
        }
    };
    let text = match host {
        "matched" => map(&[(UNASSIGNED, None, 400), (UNASSIGNED, None, 700)]),
        _ => map(&[(SHIN, Some(ZETA), 700)]),
    };
    if held == "launched" {
        println!("REPORT {}", as_list(&laid(&text)));
        return;
    }
    println!("REPORT {}", as_list(&host_listing()));
    let planted = if host == "matched" { 1 } else { 2 };
    if host_listing() != vec!["ZetaSansHebrew-Regular"; planted] {
        return;
    }
    let (here, away) = (font_dir().join("sub"), font_dir().with_file_name("away"));
    let launched = parse_list(&in_a_child(TEST, &format!("{host}, launched"), &[])[0]);
    assert!(
        launched
            .iter()
            .all(|glyph| glyph.contains(" ZetaSansHebrew-Regular ")),
        "precondition: a launch draws it: {launched:?}"
    );
    // The font system is built, and three later looks at the host taken,
    // each certain of every file, while the font is there.
    assert!(
        faces()
            .iter()
            .any(|(_, face)| face.ends_with("ZetaSansHebrew-Regular")),
        "precondition: the font system holds it"
    );
    if held == "in doubt" {
        hold_in_doubt(&here.join("zeta.ttf"), ZETA);
        std::thread::sleep(PAST_THE_STEP);
    }
    let looks = [scan_host(), scan_host(), scan_host()];
    let doc = load(&text).expect("the map loads");
    laid(&match host {
        "matched" => map(&[("plain", None, 400), ("plain", None, 700)]),
        _ => map(&[(SHIN, Some(ZETA), 400)]),
    });
    std::fs::rename(&here, &away).expect("the font goes away");
    let mut layers = GlyphLayers::new();
    let mut projector = {
        let mut fonts = FontSystemLease::new("tests/installed_fonts::away");
        Projector::project_full(&doc, &mut layers, &mut fonts)
    };
    let without = laid(&text);
    assert_ne!(without, launched, "precondition: it cannot be drawn while away");
    let generation = face_set_generation();
    for look in looks {
        assert_eq!(adopt_scan(look), Vec::<String>::new(), "still away");
    }
    assert_eq!(face_set_generation(), generation, "still away");

    std::fs::rename(&away, &here).expect("the font comes back");
    let changed = rescan_host();
    assert_eq!(changed, ["Zeta Sans Hebrew"], "back");
    let kept = {
        let mut fonts = FontSystemLease::new("tests/installed_fonts::back");
        projector
            .update_faces(&doc, &[], &["Zeta Sans Hebrew"], &mut layers, &mut fonts)
            .discard(&mut layers);
        laid_in(&layers, &mut fonts)
    };
    assert_eq!(laid(&text), launched, "a full projection, and a launch");
    assert_eq!(kept, launched, "the kept projection, and a launch");
    assert_eq!(rescan_host(), Vec::<String>::new(), "and once");
}
