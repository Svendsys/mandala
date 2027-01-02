// SPDX-License-Identifier: MPL-2.0

//! Every bundled face's `info.txt` states a license with terms (#407):
//! the face is compiled into the app, so what permits handing it on has
//! to be written beside it, and `build.sh` ships it with the built app.

use std::path::{Path, PathBuf};

/// The licenses whose name alone says their terms. Creative Commons is
/// named with its variant: some of its variants forbid what the app does.
const NAMED_LICENSES: [&str; 3] = [
    "SIL Open Font License",
    "Bitstream Vera Fonts license",
    "Creative Commons (by-sa)",
];

/// The directories let through although their `info.txt` states no
/// terms, each with why. The owner has decided to keep both faces ("Keep
/// both fonts", #377); the list is not to grow.
const KNOWN_EXCEPTIONS: [(&str, &str); 2] = [
    (
        "dense-letters-font",
        "labeled \"Public Domain\"; the file holds no license record that says so",
    ),
    (
        "rc-rocket-font",
        "labeled \"Public Domain\"; the file's license records are empty",
    ),
];

/// Why the `info.txt` text `info` states no license with terms, or `None`
/// when it does: its `license:` line names one of [`NAMED_LICENSES`], or
/// a `terms: "<words>" (<source>)` line quotes the terms and says where
/// from. O(length).
fn license_fault(info: &str) -> Option<&'static str> {
    let mut lines = info.trim_start_matches('\u{feff}').lines();
    let Some(license) = lines.clone().find_map(|l| l.strip_prefix("license: ")) else {
        return Some("no `license:` line");
    };
    if NAMED_LICENSES.iter().any(|name| license.starts_with(name)) {
        return None;
    }
    let quoted = lines.any(|line| {
        line.strip_prefix("terms: \"")
            .and_then(|rest| rest.split_once("\" ("))
            .is_some_and(|(words, source)| {
                !words.trim().is_empty() && source.strip_suffix(')').is_some_and(|s| !s.trim().is_empty())
            })
    });
    (!quoted).then_some("a label alone, with no quoted terms and source")
}

/// Every directory under `dir` that holds a font file, its `misc/` aside.
fn face_directories(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut holds_a_font = false;
    for entry in std::fs::read_dir(dir).expect("the fonts directory reads") {
        let path = entry.expect("a directory entry").path();
        if path.is_dir() {
            if path.file_name().is_some_and(|name| name != "misc") {
                face_directories(&path, out);
            }
        } else {
            holds_a_font |= path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("ttf") || e.eq_ignore_ascii_case("otf"));
        }
    }
    if holds_a_font {
        out.push(dir.to_path_buf());
    }
}

/// **A bare label is no license**, and the forms that are one pass.
/// Controls: `license_fault` accepting any `license:` line turns the
/// refusals red; accepting a `terms:` line with no source, the
/// `Postcardware` one; naming `Creative Commons` with no variant, its two.
#[test]
fn test_a_bare_label_states_no_license() {
    for refused in [
        "license: Freeware\nlink: https://example.org",
        "license: Public Domain",
        "license: Creative Commons",
        "license: Creative Commons (by-nc-nd) Attribution Non-commercial No Derivatives",
        "license: Postcardware\nterms: \"Share it.\"",
        "license: Freeware\nterms: \"\" (somewhere)",
        "link: https://example.org",
    ] {
        assert!(license_fault(refused).is_some(), "{refused:?}");
    }
    for accepted in [
        "\u{feff}license: SIL Open Font License (OFL)\n",
        "license: Creative Commons (by-sa) Attribution Share Alike",
        "license: Freeware\nterms: \"Share it.\" (misc/terms.txt)\n",
    ] {
        assert_eq!(license_fault(accepted), None, "{accepted:?}");
    }
}

/// **Every bundled face's `info.txt` states a license with terms** (#407),
/// but for [`KNOWN_EXCEPTIONS`], which are held to still need theirs.
/// Controls: a bundled face's `terms:` line removed turns it red; so does
/// an exception taken off the list.
#[test]
fn test_every_bundled_face_states_a_license_with_terms() {
    let fonts = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/font/fonts");
    let mut directories = Vec::new();
    face_directories(&fonts, &mut directories);
    assert!(directories.len() >= 20, "the walk found the faces");
    let mut excepted = 0;
    for directory in directories {
        let name = directory.file_name().and_then(|n| n.to_str()).expect("a name");
        let info = std::fs::read_to_string(directory.join("info.txt"))
            .unwrap_or_else(|e| panic!("{name}: info.txt: {e}"));
        let fault = license_fault(&info);
        match KNOWN_EXCEPTIONS.iter().find(|(excepted, _)| *excepted == name) {
            Some((_, why)) => {
                assert!(fault.is_some(), "{name} is no longer an exception ({why})");
                excepted += 1;
            }
            None => assert_eq!(fault, None, "{name}"),
        }
    }
    assert_eq!(
        excepted,
        KNOWN_EXCEPTIONS.len(),
        "every exception names a bundled face"
    );
}

/// The formats a font comes in under `misc/`, which are not license texts.
const FONT_FORMATS: [&str; 7] = ["ttf", "otf", "woff", "woff2", "pfb", "pfm", "afm"];

/// The files under `dir`, at any depth.
fn files_under(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("a directory reads") {
        let path = entry.expect("a directory entry").path();
        if path.is_dir() {
            files_under(&path, out);
        } else {
            out.push(path);
        }
    }
}

/// **Every bundled face's license texts ship with the built app** (#377):
/// `build.sh`'s step for them, run as it is written there, puts each
/// face's `info.txt` and every file of its `misc/` that is no font into
/// `font-licenses/<face>/`, and nothing else; and `build.sh` runs it for
/// the native output and for `dist`. Controls: the step's `misc/*.txt`
/// narrowed to `misc/OFL.txt`, or its call for `dist` removed, turns it red.
#[test]
fn test_every_bundled_face_ships_its_license_texts() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let script = std::fs::read_to_string(root.join("build.sh")).expect("build.sh reads");
    for call in [
        "\ncopy_font_licenses \"$OUTPUT_DIR\"\n",
        "\ncopy_font_licenses dist\n",
    ] {
        assert!(script.contains(call), "build.sh runs {call:?}");
    }
    let (_, body) = script
        .split_once("\ncopy_font_licenses() {\n")
        .expect("build.sh defines the step");
    let (body, _) = body.split_once("\n}\n").expect("the step ends");

    let out = std::env::temp_dir().join(format!("mandala-font-licenses-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let status = std::process::Command::new("bash")
        .arg("-c")
        .arg(format!(
            "set -euo pipefail\ncopy_font_licenses() {{\n{body}\n}}\ncopy_font_licenses \"$1\""
        ))
        .arg("bash")
        .arg(&out)
        .current_dir(&root)
        .status()
        .expect("bash runs");
    assert!(status.success(), "the step failed: {status}");

    let mut directories = Vec::new();
    face_directories(&root.join("lib/baumhard/src/font/fonts"), &mut directories);
    assert!(!directories.is_empty(), "the walk found the faces");
    let mut expected = Vec::new();
    for directory in directories {
        let shipped = out
            .join("font-licenses")
            .join(directory.file_name().expect("a name"));
        let mut texts = vec![directory.join("info.txt")];
        if directory.join("misc").is_dir() {
            files_under(&directory.join("misc"), &mut texts);
        }
        for text in texts {
            let format = text.extension().and_then(|e| e.to_str()).unwrap_or_default();
            if FONT_FORMATS.iter().any(|f| format.eq_ignore_ascii_case(f)) {
                continue;
            }
            let copy = shipped.join(text.file_name().expect("a name"));
            let original = std::fs::read(&text).expect("the text reads");
            assert!(
                std::fs::read(&copy).is_ok_and(|bytes| bytes == original),
                "{} does not ship as {}",
                text.display(),
                copy.display()
            );
            expected.push(copy);
        }
    }
    let mut shipped = Vec::new();
    files_under(&out.join("font-licenses"), &mut shipped);
    expected.sort();
    shipped.sort();
    assert_eq!(shipped, expected, "the folder holds the texts and nothing else");
    std::fs::remove_dir_all(&out).expect("the scratch folder is removed");
}
