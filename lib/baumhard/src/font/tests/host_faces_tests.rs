// SPDX-License-Identifier: MPL-2.0

//! The order between equal installed faces (`font::host_faces`, #402):
//! read from the faces, the same in whatever order they are found.
//! `tests/installed_fonts.rs` holds what is drawn by it, on hosts of
//! planted fonts.

use cosmic_text::fontdb::{Database, FaceInfo, Source, ID};
use rustc_hash::FxHashMap;
use std::path::{Path, PathBuf};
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

/// Each face's file, its data, `None` where it cannot be read, and expected
/// rank.
type Expected = FxHashMap<ID, (PathBuf, Option<Vec<u8>>, u32)>;

/// The faces of [`listed`], as a database reads faces, and what is
/// expected of each by its id.
fn host() -> (Vec<FaceInfo>, Expected) {
    let mut db = Database::new();
    let ids = db.load_font_source(Source::Binary(Arc::new(revised(1))));
    let template = db.face(ids[0]).expect("the ornaments load").clone();
    let mut expected = FxHashMap::default();
    let faces = listed()
        .into_iter()
        .enumerate()
        .map(|(file, (family, name, index, data, rank))| {
            let mut face = template.clone();
            face.families[0].0 = family.to_string();
            face.post_script_name = name.to_string();
            face.index = index;
            face.id = db.push_face_info(face.clone());
            expected.insert(face.id, (PathBuf::from(format!("{file}.ttf")), data, rank));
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
            let files: Vec<(&FaceInfo, &Path, u64)> = found
                .iter()
                .map(|face| {
                    let (path, data, _) = &expected[&face.id];
                    let len = data.as_ref().map_or(7, |data| data.len() as u64);
                    (*face, path.as_path(), len)
                })
                .collect();
            let given = ranks(&files, |path| {
                let of = expected.values().find(|(own, ..)| own == path);
                of.and_then(|(_, data, _)| data.clone())
            });
            for (face, given) in found.iter().zip(given) {
                let (_, data, rank) = &expected[&face.id];
                // Only a file its rank asked for is known not to be read.
                assert_eq!(
                    given,
                    (*rank, data.is_none()),
                    "{} {} at {}",
                    face.families[0].0,
                    face.post_script_name,
                    face.index
                );
            }
        }
    }
}

/// Every file is read once however many of its faces share their names with
/// others, and only where one does; and one whose length is not what it was
/// said to be counts as not read.
///
/// Control: `ranks` reading a file for each face turns the count red, and
/// taking a file of another length the last assertion.
#[test]
fn test_ranking_reads_each_file_once() {
    do_ranking_reads_each_file_once();
}

pub fn do_ranking_reads_each_file_once() {
    let (faces, _) = host();
    let copies = ["one.ttc", "two.ttc", "three.ttc"].map(PathBuf::from);
    let data = revised(1);
    let collection: Vec<FaceInfo> = (0..10)
        .map(|index| FaceInfo {
            post_script_name: format!("Face-{index}"),
            index,
            ..faces[0].clone()
        })
        .collect();
    let reads = |copies: &[PathBuf], len: usize| {
        let files: Vec<(&FaceInfo, &Path, u64)> = copies
            .iter()
            .flat_map(|path| collection.iter().map(|face| (face, path.as_path(), len as u64)))
            .collect();
        let mut read = Vec::new();
        let ranks = ranks(&files, |path| {
            read.push(path.to_path_buf());
            Some(data.clone())
        });
        read.sort();
        (read, ranks)
    };
    let (read, ranks) = reads(&copies[..1], data.len());
    assert_eq!(read, Vec::<PathBuf>::new(), "a collection by itself is not read");
    assert_eq!(ranks.last(), Some(&(10, false)));
    let (read, ranks) = reads(&copies, data.len());
    let mut each = copies.to_vec();
    each.sort();
    assert_eq!(read, each, "installed three times, each file is read once");
    let first: Vec<(u32, bool)> = (1..=10).map(|rank| (rank, false)).collect();
    assert_eq!(ranks, first.repeat(3), "and the copies are ranked alike");
    let (_, ranks) = reads(&copies, data.len() + 1);
    assert!(
        ranks.iter().all(|(_, unread)| *unread),
        "a file cut short since is none"
    );
}

/// Scan `number` of `host`, read from `since` on, its files as they are.
#[cfg(not(target_arch = "wasm32"))]
fn scan_of(number: u64, host: &Database, since: std::time::SystemTime) -> crate::font::host_faces::HostScan {
    let read = |path: &Path| std::fs::read(path).ok();
    crate::font::host_faces::HostScan::of(number, host, since, read)
}

/// **A file that changes while the host is read is taken as it became**, and
/// a rescan has nothing more to say of it. A file whose time is no earlier
/// than any scan — a clock put back since — is told by its content instead:
/// no rescan reports it while it stays as it is, and the first after it
/// changes does.
///
/// Controls: `HostScan::of` reading no file again turns "as it became" red
/// (the old family's name, for good), and one that asks only the file's own
/// time "a directory in its place"; a content that matches no other turns
/// "unchanged" red, one that is not compared "another content under the same
/// version", and `settle` confirming none "settled".
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn test_a_file_that_changes_while_the_host_is_read_is_taken_as_it_became() {
    use crate::font::host_faces::HeldFaces;
    use crate::util::test_hosts::{hebrew, respelled};
    use std::time::{Duration, SystemTime};
    let dir = crate::util::test_temp::TempDir::new("host_faces");
    let path = dir.path().join("a.ttf");
    let write = |name: &[u8; 4]| std::fs::write(&path, respelled(&hebrew(), name)).expect("a font");
    let read = || {
        let mut host = Database::new();
        host.load_fonts_dir(dir.path());
        host
    };
    let held_in =
        |db: &Database| -> Vec<String> { db.faces().map(|face| face.families[0].0.clone()).collect() };
    write(b"Oldd");
    let since = SystemTime::now();
    let host = read();
    // An installer replaces the file between its being read and its version.
    write(b"Neww");
    let (mut held, mut db) = (HeldFaces::new(), Database::new());
    held.take(scan_of(1, &host, since), &mut db);
    assert_eq!(held_in(&db), ["Neww Sans Hebrew"], "as it became");

    // Scans for which every file may still be changing.
    let always = SystemTime::UNIX_EPOCH;
    assert!(held.has_taken(&scan_of(2, &read(), always)), "unchanged");
    assert!(held.has_taken(&scan_of(3, &read(), always)), "unchanged again");
    write(b"Last");
    let scan = scan_of(4, &read(), always);
    assert!(!held.has_taken(&scan), "changed");
    assert_eq!(
        held.take(scan, &mut db).families,
        ["Last Sans Hebrew", "Neww Sans Hebrew"]
    );

    // A directory renamed into place, whose file says it is old.
    let (sub, spare) = (dir.path().join("sub"), dir.path().join("spare"));
    for (dir, name) in [(&sub, b"Subb"), (&spare, b"Spar")] {
        std::fs::create_dir(dir).expect("a directory");
        std::fs::write(dir.join("b.ttf"), respelled(&hebrew(), name)).expect("a font");
    }
    std::fs::remove_file(&path).expect("the first file goes");
    // Past the step a file system writes times down in.
    std::thread::sleep(Duration::from_millis(100));
    let since = SystemTime::now();
    let mut host = Database::new();
    host.load_fonts_dir(&sub);
    std::fs::rename(&sub, dir.path().join("gone")).expect("the directory goes");
    std::fs::rename(&spare, &sub).expect("another takes its place");
    held.take(scan_of(5, &host, since), &mut db);
    assert_eq!(held_in(&db), ["Spar Sans Hebrew"], "a directory in its place");
    std::fs::remove_dir_all(dir.path().join("gone")).expect("it goes");
    std::fs::remove_dir_all(&sub).expect("it goes");
    write(b"Last");
    held.take(scan_of(6, &read(), always), &mut db);

    // The same version under another content: two writes in one tick.
    let later = SystemTime::now() + Duration::from_secs(60);
    let mut other = scan_of(7, &read(), always);
    other.forge_content(1);
    assert!(!held.has_taken(&other), "another content under the same version");
    held.take(other, &mut db);
    let settled = scan_of(8, &read(), later);
    assert!(!held.has_taken(&settled), "and once the version is certain");
    held.take(settled, &mut db);
    assert!(held.has_taken(&scan_of(9, &read(), later)));

    // A content kept, and confirmed by a scan that is certain of the version:
    // the face stays the one it was.
    write(b"Same");
    held.take(scan_of(10, &read(), always), &mut db);
    let ids: Vec<ID> = db.faces().map(|face| face.id).collect();
    assert!(held.has_taken(&scan_of(11, &read(), later)), "settled");
    assert_eq!(db.faces().map(|face| face.id).collect::<Vec<_>>(), ids);
}

/// **A directory reached through a chain of links is asked for at every link
/// on the way.** `home/fonts` is a link to `profiles/current`, a link to
/// `store/v1`, as a per-user Nix profile is laid out: an upgrade turns the
/// second, which changes `profiles` alone, and every file under `store` says
/// it is old. One made while the host is read is found, whichever link it
/// turns.
///
/// The directory of the scratch directory is every other test's too, and one
/// that writes there makes the answer right for the wrong reason, so each
/// case is run until none has.
///
/// Controls: `moved_since` following no link turns the second link's case
/// red, the old family held, and following one alone, the third's.
#[cfg(unix)]
#[test]
fn test_a_directory_behind_a_chain_of_links_is_asked_for_at_each() {
    use crate::font::host_faces::HeldFaces;
    use crate::util::test_hosts::{hebrew, respelled};
    use std::os::unix::fs::symlink;
    use std::time::{Duration, SystemTime};
    /// Longer than the step a file system writes times down in.
    const STEP: Duration = Duration::from_millis(100);
    let turn = |link: &Path, to: &str| {
        let beside = link.with_file_name("beside");
        symlink(to, &beside).expect("a link");
        std::fs::rename(&beside, link).expect("it takes the other's place");
    };
    // Each link of the chain, and what the upgrade turns it to.
    let links = [
        ("home/fonts", "../profiles/next"),
        ("profiles/current", "../channels/next"),
        ("channels/stable", "../store/v2"),
    ];
    for (link, to) in links {
        let mut quiet = false;
        for _ in 0..100 {
            let dir = crate::util::test_temp::TempDir::new("links");
            let at = |name: &str| dir.path().join(name);
            for name in ["home", "profiles", "channels", "store/v1", "store/v2"] {
                std::fs::create_dir_all(at(name)).expect("a directory");
            }
            for (version, family) in [("store/v1", b"Oldd"), ("store/v2", b"Neww")] {
                std::fs::write(at(version).join("a.ttf"), respelled(&hebrew(), family)).expect("a font");
            }
            for (link, to) in [
                ("home/fonts", "../profiles/current"),
                ("profiles/current", "../channels/stable"),
                ("channels/stable", "../store/v1"),
                ("profiles/next", "../store/v2"),
                ("channels/next", "../store/v2"),
            ] {
                symlink(to, at(link)).expect("a link");
            }
            std::thread::sleep(STEP);
            let since = SystemTime::now();
            let mut host = Database::new();
            host.load_fonts_dir(at("home/fonts"));
            turn(&at(link), to);
            let (mut held, mut db) = (HeldFaces::new(), Database::new());
            held.take(scan_of(1, &host, since), &mut db);
            let families: Vec<&str> = db.faces().map(|face| face.families[0].0.as_str()).collect();
            assert_eq!(families, ["Neww Sans Hebrew"], "{link} turned to {to}");
            let shared = std::fs::metadata(dir.path().parent().expect("a directory above"));
            let changed = shared.and_then(|above| above.modified()).expect("its time");
            quiet = changed + STEP / 2 < since;
            if quiet {
                break;
            }
        }
        assert!(quiet, "precondition: {link}: no other test wrote beside this one");
    }
}

/// **A face whose rank needed a file that could not be read is another face
/// once it can be**: its file went between its being found and its being
/// read, its directory moved away, and is the same file when it is back, so
/// the version cannot tell. The next scan ranks it by what it reads, and so
/// must be taken; one that cannot read it either says nothing.
///
/// Control: `HostScan::of` not keeping in the face's key that its file went
/// unread turns "readable again" red: the older version stays first.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn test_a_face_ranked_without_its_file_is_ranked_again_once_it_can_be_read() {
    do_a_face_ranked_without_its_file_is_ranked_again_once_it_can_be_read();
}

#[cfg(not(target_arch = "wasm32"))]
pub fn do_a_face_ranked_without_its_file_is_ranked_again_once_it_can_be_read() {
    use crate::font::host_faces::{HeldFaces, HostScan};
    use crate::util::test_hosts::{hebrew, respelled, revised};
    use std::time::{Duration, SystemTime};
    let dir = crate::util::test_temp::TempDir::new("unread_rank");
    let twin = respelled(&hebrew(), b"Twin");
    for (name, revision) in [("new.ttf", 9), ("old.ttf", 1)] {
        std::fs::write(dir.path().join(name), revised(&twin, revision)).expect("a font");
    }
    let later = SystemTime::now() + Duration::from_secs(60);
    let mut host = Database::new();
    host.load_fonts_dir(dir.path());
    let without = |number| {
        let read = |path: &Path| (!path.ends_with("new.ttf")).then(|| std::fs::read(path).ok())?;
        HostScan::of(number, &host, later, read)
    };
    // The face tried first, by its file.
    let first = |taken: &crate::font::host_faces::Taken, db: &Database| {
        let (id, _) = taken
            .ranks
            .iter()
            .min_by_key(|(_, rank)| rank)
            .expect("two faces");
        let Source::File(path) = &db.face(*id).expect("held").source else { panic!("of a file") };
        path.file_name().expect("a name").to_owned()
    };
    let (mut held, mut db) = (HeldFaces::new(), Database::new());
    let taken = held.take(without(1), &mut db);
    assert_eq!(
        first(&taken, &db),
        "old.ttf",
        "precondition: the other is not read"
    );
    assert!(held.has_taken(&without(2)), "still not readable");
    let again = scan_of(3, &host, later);
    assert!(!held.has_taken(&again), "readable again");
    let taken = held.take(again, &mut db);
    assert_eq!(first(&taken, &db), "new.ttf", "the newest revision first");
    assert!(held.has_taken(&scan_of(4, &host, later)), "and once");
}
