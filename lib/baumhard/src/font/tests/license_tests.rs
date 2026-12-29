// SPDX-License-Identifier: MPL-2.0

//! Every bundled face's `info.txt` states a license with terms (#407):
//! the face is compiled into the app, so what permits handing it on has
//! to be written beside it.

use std::path::{Path, PathBuf};

/// The licenses whose name alone says their terms. Creative Commons is
/// named with its variant: some of its variants forbid what the app does.
const NAMED_LICENSES: [&str; 3] = [
    "SIL Open Font License",
    "Bitstream Vera Fonts license",
    "Creative Commons (by-sa)",
];

/// The directories let through although their `info.txt` states no
/// terms, each with why. Whether these two faces stay is the owner's to
/// decide (#407); neither is to grow.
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
