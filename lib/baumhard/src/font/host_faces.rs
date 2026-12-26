// SPDX-License-Identifier: MPL-2.0

//! The host's installed faces in the font system (native only): which of
//! them it holds, and the order that decides between two that are equal in
//! all else (#402).
//!
//! **The order** is read from the faces themselves, never from where or
//! when they were found. cosmic-text chooses among faces by weight,
//! stretch, slant and whether they are emoji faces; where two are equal in
//! all of those it takes the one of the lower rank, and the ranks are given
//! here (`ranks`): by family name, then PostScript name, then the
//! newest revision, then place in a font collection, then the bytes of the
//! file. Two faces that tie in all of that are the same face installed
//! twice, and draw alike whichever is taken. Until #402 the tie went to the
//! face loaded first, which is the order the host's directories list their
//! files in: a restart, or a font installed while the app ran, could lay
//! the same map otherwise. The compiled faces have no rank and come before
//! every host face, in the order the build lists them.
//!
//! **What is held** is what the last scan of the host found, whichever
//! that was — the one the font system was built with, or a rescan's
//! ([`HeldFaces`](crate::font::host_faces::HeldFaces)). So a rescan ends with the faces, and the ranks, a
//! launch would now begin with: a face installed since is added, one
//! uninstalled since is removed, and a file replaced in place is a face
//! removed and another added. A face that is still there keeps its id, so
//! what was laid in it stays as it is.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use cosmic_text::fontdb::{Database, FaceInfo, Source, ID};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::font::fonts::shadows_a_compiled_family;

/// A version of a file: what differs between a font file and another put
/// at its path.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Version {
    len: u64,
    modified: Option<SystemTime>,
    /// The file's own number and when it last changed, which hold a file
    /// written over with its length and its time of modification kept
    /// apart from the one before.
    #[cfg(unix)]
    file: (u64, i64, i64),
    #[cfg(not(unix))]
    created: Option<SystemTime>,
}

impl Version {
    /// The version of the file now at `path`, or `None` where it cannot be
    /// read. Cost: one `stat`.
    fn of(path: &Path) -> Option<Version> {
        let data = std::fs::metadata(path).ok()?;
        Some(Version {
            len: data.len(),
            modified: data.modified().ok(),
            #[cfg(unix)]
            file: {
                use std::os::unix::fs::MetadataExt;
                (data.ino(), data.ctime(), data.ctime_nsec())
            },
            #[cfg(not(unix))]
            created: data.created().ok(),
        })
    }
}

/// Which face of the host a face is: its file, the version of it, and its
/// place in a collection. Two scans that find a face of the same key found
/// the same face.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct FaceKey {
    path: PathBuf,
    version: Option<Version>,
    index: u32,
}

/// What one look at the host found: every installed face that may join the
/// font system, with its rank among them.
pub struct HostScan {
    /// Which of this process's scans it is, from 1: a later one saw the
    /// host later.
    number: u64,
    /// In the order the host lists them, each once.
    faces: Vec<(FaceKey, FaceInfo, u32)>,
}

impl HostScan {
    /// What scan `number` found, `host` holding the faces it read, less
    /// those that shadow a compiled family ([`shadows_a_compiled_family`]).
    ///
    /// Cost: one walk over the faces, a `stat` per file, and [`ranks`].
    pub(crate) fn of(number: u64, host: &Database) -> HostScan {
        let mut versions: FxHashMap<&Path, Option<Version>> = FxHashMap::default();
        let mut seen: FxHashSet<FaceKey> = FxHashSet::default();
        let (mut keys, mut faces) = (Vec::new(), Vec::new());
        for face in host.faces() {
            let (Source::File(path) | Source::SharedFile(path, _)) = &face.source else {
                continue;
            };
            if shadows_a_compiled_family(face) {
                log::debug!(
                    "fonts: skipped {}: it bears a compiled family's name",
                    face.post_script_name
                );
                continue;
            }
            let version = versions
                .entry(path.as_path())
                .or_insert_with(|| Version::of(path))
                .clone();
            let key = FaceKey {
                path: path.clone(),
                version,
                index: face.index,
            };
            // A directory listed twice lists its files twice.
            if seen.insert(key.clone()) {
                keys.push(key);
                faces.push(face);
            }
        }
        let ranks = ranks(&faces, |face| {
            host.with_face_data(face.id, |data, _| data.to_vec())
        });
        HostScan {
            number,
            faces: keys
                .into_iter()
                .zip(faces)
                .zip(ranks)
                .map(|((key, face), rank)| (key, face.clone(), rank))
                .collect(),
        }
    }
}

/// `group` in parts, those of the lowest `key` first. Each member's key is
/// read once, so whatever a key is read from cannot change under the order.
fn parted<K: Ord>(group: Vec<usize>, key: impl Fn(usize) -> K) -> impl Iterator<Item = Vec<usize>> {
    let mut parts: BTreeMap<K, Vec<usize>> = BTreeMap::new();
    for member in group {
        parts.entry(key(member)).or_default().push(member);
    }
    parts.into_values()
}

/// The revision the font `data` declares, of its face at `index`
/// (`head.fontRevision`, a 16.16 fixed number's bits), or `None` where it
/// has none to read. Cost: one parse of the table directory.
fn revision(data: &[u8], index: u32) -> Option<i32> {
    use cosmic_text::skrifa::raw::TableProvider;
    let font = cosmic_text::skrifa::FontRef::from_index(data, index).ok()?;
    Some(font.head().ok()?.font_revision().to_bits())
}

/// The rank of each of `faces`, from 1, `data` reading a face's file: the
/// order between faces cosmic-text finds equal ([module docs](self)). It
/// is a function of the faces alone, in whatever order they are given, and
/// two are ranked alike only where they are the same face of byte-identical
/// files. A face whose file cannot be read comes after those of its names
/// that can.
///
/// Cost: one sort by name; and for each set of faces that share a family
/// and a PostScript name, one read of each one's file, whose bytes are
/// compared only where the revision, the place in a collection and the
/// length are equal too.
pub(crate) fn ranks(faces: &[&FaceInfo], data: impl Fn(&FaceInfo) -> Option<Vec<u8>>) -> Vec<u32> {
    let mut ranks = vec![0; faces.len()];
    let mut next = 1;
    let mut rank = |alike: Vec<usize>| {
        for face in alike {
            ranks[face] = next;
        }
        next += 1;
    };
    let names = |face: usize| {
        let family = faces[face].families.first().map(|(name, _)| name.as_str());
        (family, faces[face].post_script_name.as_str())
    };
    for namesakes in parted((0..faces.len()).collect(), names) {
        if namesakes.len() == 1 {
            rank(namesakes);
            continue;
        }
        let files: FxHashMap<usize, Option<Vec<u8>>> =
            namesakes.iter().map(|&face| (face, data(faces[face]))).collect();
        let head = |face: usize| {
            let (index, file) = (faces[face].index, files[&face].as_deref());
            (
                file.is_none(),
                std::cmp::Reverse(file.and_then(|file| revision(file, index))),
                index,
                file.map(<[u8]>::len),
            )
        };
        for alike in parted(namesakes, head) {
            parted(alike, |face| files[&face].as_deref()).for_each(&mut rank);
        }
    }
    ranks
}

/// The host faces the font system holds, and the scan they are of.
pub(crate) struct HeldFaces {
    /// The number of the last scan taken in; 0 before the first.
    scan: u64,
    ids: FxHashMap<FaceKey, ID>,
}

/// What taking a scan in changed.
pub(crate) struct Taken {
    /// Every host face's rank now.
    pub(crate) ranks: Vec<(ID, u32)>,
    /// Every family name a face added or removed bears, sorted.
    pub(crate) families: Vec<String>,
}

impl HeldFaces {
    /// None, before the first scan.
    pub(crate) const fn new() -> HeldFaces {
        HeldFaces {
            scan: 0,
            ids: FxHashMap::with_hasher(rustc_hash::FxBuildHasher),
        }
    }

    /// Whether `scan` has nothing to say: it finds the faces held, or the
    /// host was looked at again since and that look was taken in. O(the
    /// scan's faces).
    pub(crate) fn has_taken(&mut self, scan: &HostScan) -> bool {
        if scan.number <= self.scan {
            return true;
        }
        let same = scan.faces.len() == self.ids.len()
            && scan.faces.iter().all(|(key, _, _)| self.ids.contains_key(key));
        if same {
            self.scan = scan.number;
        }
        same
    }

    /// Bring `db` to the faces `scan` found: remove each one held that it
    /// did not find, and add each one it found that is not held. A face in
    /// both keeps its id. O(the faces held and found).
    pub(crate) fn take(&mut self, scan: HostScan, db: &mut Database) -> Taken {
        let mut held = std::mem::take(&mut self.ids);
        let mut families: BTreeSet<String> = BTreeSet::new();
        let mut name = |face: &FaceInfo| {
            families.extend(face.families.iter().map(|(name, _)| name.clone()));
        };
        let mut found = Vec::with_capacity(scan.faces.len());
        for (key, face, rank) in scan.faces {
            let id = held.remove(&key);
            found.push((key, face, rank, id));
        }
        // What is left was not found: removed before anything is added, so
        // no face is held beside the one that replaced its file.
        for id in held.into_values() {
            if let Some(face) = db.face(id) {
                log::debug!("fonts: removed {}", face.post_script_name);
                name(face);
            }
            db.remove_face(id);
        }
        let mut ranks = Vec::with_capacity(found.len());
        for (key, face, rank, id) in found {
            let id = id.unwrap_or_else(|| {
                name(&face);
                db.push_face_info(face)
            });
            ranks.push((id, rank));
            self.ids.insert(key, id);
        }
        self.scan = scan.number;
        Taken {
            ranks,
            families: families.into_iter().collect(),
        }
    }
}
