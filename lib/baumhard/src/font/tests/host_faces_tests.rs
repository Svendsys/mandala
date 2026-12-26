// SPDX-License-Identifier: MPL-2.0

//! The order between equal installed faces (`font::host_faces`, #402):
//! read from the faces, the same in whatever order they are found.
//! `tests/installed_fonts.rs` holds what is drawn by it, on hosts of
//! planted fonts.

use cosmic_text::fontdb::{Database, FaceInfo, Source, ID};
use rustc_hash::FxHashMap;
use std::sync::Arc;

use crate::font::fonts::{AppFont, FONT_DATA};
use crate::font::host_faces::ranks;

/// One face of a test's host: its family, its PostScript name, its place in
/// its collection, its file's bytes (`None` where it cannot be read), and
/// the rank it must be given.
type Listed = (&'static str, &'static str, u32, Option<Vec<u8>>, u32);

/// The compiled ornaments' file, declaring `revision` as the whole part of
/// its revision (`head.fontRevision`, big-endian at byte 4 of the table).
fn revised(revision: u16) -> Vec<u8> {
    let (_, data) = FONT_DATA
        .iter()
        .find(|(font, _)| *font == AppFont::MandalaOrnaments)
        .expect("the ornaments are compiled");
    let mut data = data.to_vec();
    let record = data
        .windows(4)
        .position(|tag| tag == b"head")
        .expect("precondition: the face has a head table");
    let at = u32::from_be_bytes(data[record + 8..record + 12].try_into().expect("four bytes"));
    let at = at as usize + 4;
    data[at..at + 2].copy_from_slice(&revision.to_be_bytes());
    data
}

/// Faces that differ in one thing each, in the order they are ranked in.
/// Bytes that are no font have no revision, so the last keys are read
/// without one.
fn listed() -> Vec<Listed> {
    let bytes = |text: &str| Some(text.as_bytes().to_vec());
    vec![
        // By family, then PostScript name, before any revision.
        ("Able", "Z-Regular", 0, Some(revised(1)), 1),
        ("Zeta", "A-Regular", 0, Some(revised(1)), 2),
        // The newest revision first, and a file with none after them.
        ("Zeta", "B-Regular", 3, Some(revised(1)), 9),
        ("Zeta", "B-Regular", 0, Some(revised(9)), 3),
        ("Zeta", "B-Regular", 0, Some(revised(2)), 4),
        // By place in the collection, then length, then bytes; the same
        // face installed twice is ranked once.
        ("Zeta", "B-Regular", 0, bytes("zz"), 5),
        ("Zeta", "B-Regular", 0, bytes("zz"), 5),
        ("Zeta", "B-Regular", 0, bytes("aaa"), 6),
        ("Zeta", "B-Regular", 0, bytes("aab"), 7),
        ("Zeta", "B-Regular", 1, bytes("a"), 8),
        // What cannot be read comes last of its names.
        ("Zeta", "B-Regular", 0, None, 10),
        ("Zeta", "C-Regular", 0, Some(revised(9)), 11),
    ]
}

/// Each face's data, `None` where it cannot be read, and expected rank.
type Expected = FxHashMap<ID, (Option<Vec<u8>>, u32)>;

/// The faces of [`listed`], as a database reads faces, and what is
/// expected of each by its id.
fn host() -> (Vec<FaceInfo>, Expected) {
    let mut db = Database::new();
    let ids = db.load_font_source(Source::Binary(Arc::new(revised(1))));
    let template = db.face(ids[0]).expect("the ornaments load").clone();
    let mut expected = FxHashMap::default();
    let faces = listed()
        .into_iter()
        .map(|(family, name, index, data, rank)| {
            let mut face = template.clone();
            face.families[0].0 = family.to_string();
            face.post_script_name = name.to_string();
            face.index = index;
            face.id = db.push_face_info(face.clone());
            expected.insert(face.id, (data, rank));
            face
        })
        .collect();
    (faces, expected)
}

/// Every order the faces are found in ranks each alike.
///
/// Controls, each a key left out of `ranks`: the names, the revision, the
/// place in the collection, the length and the bytes each turn it red; so
/// does the revision ascending.
#[test]
fn test_host_faces_are_ranked_alike_in_every_order_they_are_found_in() {
    do_host_faces_are_ranked_alike_in_every_order_they_are_found_in();
}

pub fn do_host_faces_are_ranked_alike_in_every_order_they_are_found_in() {
    let (faces, expected) = host();
    let mut found: Vec<&FaceInfo> = faces.iter().collect();
    for turned in [false, true] {
        if turned {
            found.reverse();
        }
        for _ in 0..found.len() {
            found.rotate_left(1);
            let given = ranks(&found, |face| expected[&face.id].0.clone());
            for (face, rank) in found.iter().zip(given) {
                assert_eq!(
                    rank, expected[&face.id].1,
                    "{} {} at {}",
                    face.families[0].0, face.post_script_name, face.index
                );
            }
        }
    }
}
