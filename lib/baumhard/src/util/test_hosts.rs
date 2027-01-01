// SPDX-License-Identifier: MPL-2.0

//! Hosts whose installed fonts a test plants, and a process of its own to
//! read one in (#329, #402).
//!
//! What fonts a process finds installed is fixed by its environment, and
//! its font state is built once, so a test about the host's fonts runs its
//! body in a child of its own test binary
//! ([`in_a_child`](crate::util::test_hosts::in_a_child)) whose fontconfig
//! names directories the test fills
//! ([`Host`](crate::util::test_hosts::Host)): with copies of a compiled
//! face, renamed so that no compiled face bears their family.
//!
//! fontdb reads `FONTCONFIG_FILE` on Linux alone, so elsewhere such a test
//! is skipped with a note, and fails where the host is required
//! ([`reads_its_host`](crate::util::test_hosts::reads_its_host)).
//!
//! Native only, and not `cfg(test)`-gated, for the reason `test_temp` is
//! not: `mandala`'s tests plant hosts too.

use std::path::{Path, PathBuf};

use cosmic_text::skrifa::{FontRef, MetadataProvider};

use crate::util::test_skip;
use crate::util::test_temp::TempDir;

/// Set in a child process: which body it runs.
const CHILD: &str = "MANDALA_TEST_HOST_CHILD";

/// Set in a child on a planted host: the directory it may plant faces in.
const FONT_DIR: &str = "MANDALA_TEST_HOST_FONTS";

/// Set where a planted host must be read (CI's Linux runner).
const REQUIRE_HOSTS: &str = "MANDALA_REQUIRE_FONTCONFIG_HOSTS";

/// The body this process runs, where it is a child [`in_a_child`] started.
pub fn child() -> Option<String> {
    std::env::var(CHILD).ok()
}

/// The directory `fonts` of the planted host this process runs on
/// ([`Host::run`]). Panics on any other.
pub fn font_dir() -> PathBuf {
    PathBuf::from(std::env::var_os(FONT_DIR).expect("a child on a planted host"))
}

/// Run this test binary again for the test `test`, with the child variable set
/// to `what` and `envs` beside it; its standard output's `REPORT` lines.
/// The child must succeed.
pub fn in_a_child(test: &str, what: &str, envs: &[(&str, &Path)]) -> Vec<String> {
    let exe = std::env::current_exe().expect("the test binary");
    let mut command = std::process::Command::new(&exe);
    command
        .args(["--exact", test, "--nocapture", "--test-threads=1"])
        .env(CHILD, what);
    for (key, value) in envs {
        command.env(key, value);
    }
    let out = command.output().expect("the test binary runs");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        out.status.success(),
        "{what}: {stdout}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    stdout
        .lines()
        .filter_map(|line| line.split_once("REPORT ").map(|(_, report)| report.to_string()))
        .collect()
}

/// A fontconfig file that lists `dirs` as the host's font directories,
/// in that order.
fn fontconfig(dirs: &[&Path]) -> String {
    let dirs: String = dirs
        .iter()
        .map(|dir| format!("<dir>{}</dir>", dir.display()))
        .collect();
    format!(
        "<?xml version=\"1.0\"?>\n<!DOCTYPE fontconfig SYSTEM \"fonts.dtd\">\n<fontconfig>{dirs}</fontconfig>\n"
    )
}

/// The compiled Noto Sans Hebrew's file.
pub fn hebrew() -> Vec<u8> {
    std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/font/fonts/noto-sans-hebrew-font/NotoSansHebrew-Regular.ttf"
    ))
    .expect("the compiled Hebrew face")
}

/// A copy of the compiled face `data` a host could install as a family of
/// its own: every `Noto` in its `name` table spelled `by`, so with `Host`
/// Noto Sans Hebrew becomes the installed family `Host Sans Hebrew`,
/// which no compiled face bears. The outlines are the compiled face's.
/// Byte for byte the same every run; the table checksums are left stale,
/// which nothing that loads a face checks.
pub fn respelled(data: &[u8], by: &[u8; 4]) -> Vec<u8> {
    let u16_at = |at: usize| u16::from_be_bytes([data[at], data[at + 1]]) as usize;
    let u32_at =
        |at: usize| u32::from_be_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]) as usize;
    let mut out = data.to_vec();
    let name = (0..u16_at(4))
        .map(|i| 12 + 16 * i)
        .find(|&record| &data[record..record + 4] == b"name")
        .map(|record| u32_at(record + 8)..u32_at(record + 8) + u32_at(record + 12))
        .expect("precondition: the face has a name table");
    let table = &mut out[name];
    let wide = by.map(|byte| [0, byte]).concat();
    let spellings: [(&[u8], &[u8]); 2] = [(b"\0N\0o\0t\0o", &wide), (b"Noto", by)];
    for (from, to) in spellings {
        let mut at = 0;
        while at + from.len() <= table.len() {
            if &table[at..at + from.len()] == from {
                table[at..at + from.len()].copy_from_slice(to);
                at += from.len();
            } else {
                at += 1;
            }
        }
    }
    out
}

/// `data`, a copy of the compiled Noto Sans Hebrew, with the character
/// map's Hebrew-letter segment (U+05D0–U+05EA) moved up one code point,
/// in every format 4 subtable: so the face also maps U+05EB
/// ([`UNASSIGNED`]), which Unicode leaves unassigned and no compiled face
/// maps — a cluster only this face can draw, which is what a measurement
/// cached before it was installed would get wrong. The segment's glyphs
/// are found through its range offset, so each code point maps to its
/// neighbor's glyph, and the next segment starts at U+05F0, so the
/// segments stay sorted.
pub fn mapping_unassigned(data: &[u8]) -> Vec<u8> {
    let u16_at = |data: &[u8], at: usize| u16::from_be_bytes([data[at], data[at + 1]]) as usize;
    let u32_at =
        |at: usize| u32::from_be_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]) as usize;
    let mut out = data.to_vec();
    let cmap = (0..u16_at(data, 4))
        .map(|i| 12 + 16 * i)
        .find(|&record| &data[record..record + 4] == b"cmap")
        .map(|record| u32_at(record + 8))
        .expect("precondition: the face has a character map");
    let mut moved = 0;
    for k in 0..u16_at(data, cmap + 2) {
        let table = cmap + u32_at(cmap + 4 + 8 * k + 4);
        if u16_at(data, table) != 4 {
            continue;
        }
        let segments = u16_at(data, table + 6) / 2;
        let (ends, starts) = (table + 14, table + 16 + 2 * segments);
        for i in 0..segments {
            if u16_at(data, starts + 2 * i) == 0x05D0 && u16_at(data, ends + 2 * i) == 0x05EA {
                out[starts + 2 * i..starts + 2 * i + 2].copy_from_slice(&0x05D1u16.to_be_bytes());
                out[ends + 2 * i..ends + 2 * i + 2].copy_from_slice(&0x05EBu16.to_be_bytes());
                moved += 1;
            }
        }
    }
    assert!(
        moved > 0,
        "precondition: the face maps the Hebrew letters in one segment"
    );
    out
}

/// `data`, a copy of the compiled Noto Sans Hebrew, whose character map
/// holds `letters` and nothing else, each drawn as the same glyph, and
/// whose layout tables (`GDEF`, `GPOS`, `GSUB`) bear tags nothing looks
/// for: so what the shaper draws a text with is told by the map alone.
/// A letter is a character, or one with the variation selector it is
/// mapped together with, and not alone.
pub fn mapping_only(data: &[u8], letters: &[&str]) -> Vec<u8> {
    const GLYPH: u16 = 20;
    let u32_at =
        |at: usize| u32::from_be_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]) as usize;
    let mut letters = letters.to_vec();
    letters.sort_unstable();
    // A group of a format 12 subtable a character, a selector record of a
    // format 14 one a variation, with the list of its one character.
    let (mut groups, mut selectors, mut lists) = (Vec::new(), Vec::new(), Vec::new());
    let varied = letters.iter().filter(|letter| letter.chars().count() > 1).count();
    for letter in &letters {
        let code = |at| letter.chars().nth(at).map(|c: char| u32::from(c).to_be_bytes());
        let character = code(0).expect("a letter");
        match code(1) {
            None => groups.extend([character, character, u32::from(GLYPH).to_be_bytes()].concat()),
            Some(selector) => {
                let list = u32::try_from(10 + 11 * varied + lists.len()).expect("a few letters");
                selectors.extend(&selector[1..]);
                selectors.extend([0, list].map(u32::to_be_bytes).concat());
                lists.extend(1u32.to_be_bytes());
                lists.extend(&character[1..]);
                lists.extend(GLYPH.to_be_bytes());
            }
        }
    }
    let count = |n: usize| u32::try_from(n).expect("a few letters").to_be_bytes();
    let plain = [
        &[0, 12, 0, 0][..],
        &count(16 + groups.len()),
        &[0; 4],
        &count(groups.len() / 12),
        &groups,
    ]
    .concat();
    let variations = [
        &[0, 14][..],
        &count(10 + selectors.len() + lists.len()),
        &count(varied),
        &selectors,
        &lists,
    ]
    .concat();
    // The two tables' platforms, encodings and places.
    let map = [
        &[0, 0, 0, 2, 0, 0, 0, 5][..],
        &count(20 + plain.len()),
        &[0, 3, 0, 10],
        &count(20),
        &plain,
        &variations,
    ]
    .concat();

    let mut out = data.to_vec();
    for record in (0..usize::from(u16::from_be_bytes([data[4], data[5]]))).map(|i| 12 + 16 * i) {
        match &data[record..record + 4] {
            b"cmap" => {
                let (at, length) = (u32_at(record + 8), u32_at(record + 12));
                assert!(
                    map.len() <= length,
                    "precondition: the map fits where the old one was"
                );
                out[at..at + map.len()].copy_from_slice(&map);
            }
            // Still in the order of their tags.
            b"GDEF" | b"GPOS" | b"GSUB" => out[record + 3] = b'A',
            _ => {}
        }
    }
    out
}

/// A code point Unicode leaves unassigned, inside the Hebrew block: no
/// compiled face maps it, and the planted face does
/// ([`mapping_unassigned`]).
pub const UNASSIGNED: &str = "\u{05EB}";

/// The letter shin, which the compiled Hebrew face and every copy of it
/// draw.
pub const SHIN: &str = "\u{05E9}";

/// `data`, a single TrueType face, with its space's advance set to 0: a
/// face that can measure no tab stop.
pub fn zero_width_space(data: &[u8]) -> Vec<u8> {
    let u16_at = |at: usize| usize::from(u16::from_be_bytes([data[at], data[at + 1]]));
    let space = FontRef::new(data)
        .expect("precondition: the face parses")
        .charmap()
        .map(' ')
        .expect("precondition: the face maps the space")
        .to_u32() as usize;
    let long = u16_at(table(data, b"hhea").0 + 34);
    assert!(
        space < long,
        "precondition: the space has an advance of its own in hmtx"
    );
    let at = table(data, b"hmtx").0 + 4 * space;
    let mut out = data.to_vec();
    out[at..at + 2].copy_from_slice(&0u16.to_be_bytes());
    out
}

/// `data`, a single TrueType face, as a symbol font: its character map is
/// replaced by one Windows Symbol (3, 0) subtable that lists the glyph of
/// each printable ASCII character the face maps at U+F000 above it, and
/// nothing else.
pub fn symbol_encoded(data: &[u8]) -> Vec<u8> {
    listing_ascii(data, 0, 0xF020, &[])
}

/// `data`, a single TrueType face, lacking the characters of `lacks`: its
/// character map is replaced by one Windows Unicode (3, 1) subtable that
/// lists the printable ASCII characters the face maps, without those, and
/// nothing else.
pub fn lacking(data: &[u8], lacks: &[char]) -> Vec<u8> {
    listing_ascii(data, 1, 0x20, lacks)
}

/// `data` with its character map replaced by one Windows subtable of
/// `encoding` that lists the glyph of each printable ASCII character the
/// face maps, `lacks` left out, the space's at `first` and the rest after
/// it.
fn listing_ascii(data: &[u8], encoding: u16, first: u16, lacks: &[char]) -> Vec<u8> {
    let font = FontRef::new(data).expect("precondition: the face parses");
    let charmap = font.charmap();
    let glyphs: Vec<u16> = (' '..='~')
        .map(|c| match charmap.map(c) {
            Some(glyph) if !lacks.contains(&c) => glyph.to_u32() as u16,
            _ => 0,
        })
        .collect();
    let count = glyphs.len() as u16;
    let last = first + count - 1;
    // A format 4 subtable of two segments: the characters, whose glyphs
    // stand in the array after the segments, and the closing U+FFFF.
    let mut subtable: Vec<u16> = vec![4, 32 + 2 * count, 0, 4, 4, 1, 0];
    subtable.extend([last, 0xFFFF, 0, first, 0xFFFF, 0, 1, 4, 0]);
    subtable.extend(glyphs);
    let mut cmap: Vec<u8> = [0u16, 1, 3, encoding, 0, 12]
        .into_iter()
        .flat_map(u16::to_be_bytes)
        .collect();
    cmap.extend(subtable.into_iter().flat_map(u16::to_be_bytes));
    let record = table(data, b"cmap").1;
    let mut out = data.to_vec();
    out.resize(out.len().next_multiple_of(4), 0);
    let at = u32::try_from(out.len()).expect("a font's length");
    out[record + 8..record + 12].copy_from_slice(&at.to_be_bytes());
    out[record + 12..record + 16].copy_from_slice(&(cmap.len() as u32).to_be_bytes());
    out.extend(cmap);
    out
}

/// Where `data`'s table `tag` starts, and where its directory record does.
fn table(data: &[u8], tag: &[u8; 4]) -> (usize, usize) {
    let record = (0..usize::from(u16::from_be_bytes([data[4], data[5]])))
        .map(|i| 12 + 16 * i)
        .find(|&record| &data[record..record + 4] == tag)
        .expect("precondition: the face has the table");
    let at = u32::from_be_bytes([
        data[record + 8],
        data[record + 9],
        data[record + 10],
        data[record + 11],
    ]);
    (at as usize, record)
}

/// `data` declaring another revision (`head.fontRevision`), `whole` as its
/// whole part.
pub fn revised(data: &[u8], whole: u16) -> Vec<u8> {
    with_field(data, b"head", whole)
}

/// `data` declaring another weight (`OS/2.usWeightClass`).
pub fn weighing(data: &[u8], weight: u16) -> Vec<u8> {
    with_field(data, b"OS/2", weight)
}

/// `data` with `value` at byte 4 of its table `tag`.
fn with_field(data: &[u8], tag: &[u8; 4], value: u16) -> Vec<u8> {
    let u32_at =
        |at: usize| u32::from_be_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]) as usize;
    let table = (0..usize::from(u16::from_be_bytes([data[4], data[5]])))
        .map(|i| 12 + 16 * i)
        .find(|&record| &data[record..record + 4] == tag)
        .map(|record| u32_at(record + 8))
        .expect("precondition: the face has the table");
    let mut out = data.to_vec();
    out[table + 4..table + 6].copy_from_slice(&value.to_be_bytes());
    out
}

/// `data` as a variable font: a table `fvar` beside its own that declares
/// one axis, `wght` from 100 to 900 with 400 as it is, and no table that
/// says how an outline varies, so it draws alike at every weight. `data` has
/// none of its own.
pub fn varying(data: &[u8]) -> Vec<u8> {
    let fixed = |whole: i32| (whole << 16).to_be_bytes();
    let mut fvar = Vec::new();
    // Version 1.0, one axis of 20 bytes at 16, no instance (of 8 bytes).
    for field in [1u16, 0, 16, 2, 1, 20, 0, 8] {
        fvar.extend(field.to_be_bytes());
    }
    fvar.extend(b"wght");
    fvar.extend([fixed(100), fixed(400), fixed(900)].concat());
    // No flags, and a name the font does not have.
    fvar.extend([0u16, 256].map(u16::to_be_bytes).concat());

    let tables = usize::from(u16::from_be_bytes([data[4], data[5]]));
    let mut records: Vec<[u8; 16]> = data[12..12 + 16 * tables].as_chunks().0.to_vec();
    assert!(
        records.iter().all(|record| &record[..4] != b"fvar"),
        "precondition: the face is not variable"
    );
    // Every table stands one record further on.
    for record in &mut records {
        let at = u32::from_be_bytes([record[8], record[9], record[10], record[11]]) + 16;
        record[8..12].copy_from_slice(&at.to_be_bytes());
    }
    let body = &data[12 + 16 * tables..];
    let padding = body.len().next_multiple_of(4) - body.len();
    let at = 12 + 16 * (tables + 1) + body.len() + padding;
    let mut own = [0; 16];
    own[..4].copy_from_slice(b"fvar");
    own[8..12].copy_from_slice(&u32::try_from(at).expect("a font's length").to_be_bytes());
    own[12..].copy_from_slice(&u32::try_from(fvar.len()).expect("a table's length").to_be_bytes());
    records.push(own);
    records.sort();

    let mut out = data[..12].to_vec();
    out[4..6].copy_from_slice(
        &u16::try_from(records.len())
            .expect("a font's tables")
            .to_be_bytes(),
    );
    out.extend(records.concat());
    out.extend(body);
    out.resize(at, 0);
    out.extend(fvar);
    out
}

/// A host whose installed fonts are what a test plants: a fontconfig that
/// names directories of its own, and a home directory with none.
pub struct Host {
    scratch: TempDir,
}

impl Host {
    /// A host that lists `dirs`, each empty, in that order. The body its
    /// child runs may plant faces in the one named `fonts` ([`font_dir`]).
    pub fn new(label: &str, dirs: &[&str]) -> Host {
        let host = Host {
            scratch: TempDir::new(label),
        };
        for dir in dirs.iter().chain(&["home"]) {
            std::fs::create_dir_all(host.dir(dir)).expect("a scratch directory");
        }
        host.list(dirs);
        host
    }

    /// Its directory `name`.
    pub fn dir(&self, name: &str) -> PathBuf {
        self.scratch.path().join(name)
    }

    /// List `dirs` as its font directories, in that order.
    pub fn list(&self, dirs: &[&str]) {
        let dirs: Vec<PathBuf> = dirs.iter().map(|dir| self.dir(dir)).collect();
        let dirs: Vec<&Path> = dirs.iter().map(PathBuf::as_path).collect();
        std::fs::write(self.dir("fonts.conf"), fontconfig(&dirs)).expect("a fontconfig file");
    }

    /// The `REPORT` lines of the test `test` run on this host, `what` its
    /// child body.
    pub fn run(&self, test: &str, what: &str) -> Vec<String> {
        let home = self.dir("home");
        in_a_child(
            test,
            what,
            &[
                ("FONTCONFIG_FILE", &self.dir("fonts.conf")),
                (FONT_DIR, &self.dir("fonts")),
                ("HOME", &home),
                ("XDG_CONFIG_HOME", &home.join(".config")),
                ("XDG_DATA_HOME", &home.join(".local/share")),
            ],
        )
    }
}

/// The host's faces by PostScript name, in the order its directories list
/// them.
pub fn host_listing() -> Vec<String> {
    let mut host = cosmic_text::fontdb::Database::new();
    host.load_system_fonts();
    host.faces().map(|face| face.post_script_name.clone()).collect()
}

/// Whether a child read the host it was given, `listed` being the faces it
/// lists and `planted` those the host has. Where it did not, the test is
/// skipped with a note, and failed where `MANDALA_REQUIRE_FONTCONFIG_HOSTS` is set.
pub fn reads_its_host(listed: &str, planted: &[&str]) -> bool {
    let read: Vec<String> = serde_json::from_str(listed).unwrap_or_default();
    if read == planted {
        return true;
    }
    assert!(
        std::env::var_os(REQUIRE_HOSTS).is_none(),
        "precondition: the child's host font index holds {planted:?}, not {listed}"
    );
    test_skip::note_skipped(
        "this target does not read FONTCONFIG_FILE, so what a test does on a host it plants is unproven",
    );
    false
}
