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
//! ([`HeldFaces`](crate::font::host_faces::HeldFaces)). So a rescan ends
//! with the faces, and the ranks, a launch would now begin with: a face
//! installed since is added, one uninstalled since is removed, and a file
//! with another in its place is a face removed and another added. A face
//! that is still there keeps its id, so what was laid in it stays as it is.
//!
//! **A font file is mapped into memory in two places, and reading a page
//! the file no longer has ends the process** (`format/fonts.md` "Installed
//! families"). Every scan, at launch and at a rescan, maps each installed
//! font for the moment fontdb reads its names; and cosmic-text keeps the
//! file of a font it draws in mapped. What is read here, of the faces a scan
//! found, is copied instead: a file cut short then is a file that cannot be
//! read.
//!
//! **A file is told from another at its path by what the file system says of
//! it** (`Version`), so a file that was only touched (`chmod`, another
//! link to it, a restore) counts as a new one: telling the two apart would
//! need the content of every installed font at every launch. **A file that
//! changes while the host is read** is the exception: what was read of it and
//! what is then said of it may be of two files. So a file changed no earlier
//! than the read began is read again, and known by its content as well
//! (`Content`), until a later scan finds it unchanged since.
//!
//! **A file that cannot be read says nothing**, neither that it changed nor
//! that it did not: its directory was moved away since the scan found it, or
//! its volume is not mounted. So a face held is held on, with whatever doubt
//! it was held in and in its place among those of its names, until a scan can
//! read its file and finds it another. A face no scan held before is taken as
//! the host listed it, and again once its file can be read. That is of a file
//! the scan lists. One it does not list, because it is gone or because fontdb
//! could not read it, is not held after it: a launch now would not have it.

use std::collections::{BTreeMap, BTreeSet};
use std::hash::Hasher;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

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
    /// The version of the file now at `path`. Cost: one `stat`.
    fn of(path: &Path) -> std::io::Result<Version> {
        let data = std::fs::metadata(path)?;
        Ok(Version {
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

    /// When the file last changed, as far as its file system tells. On Unix
    /// that is the change of the file itself, which no program can set, so a
    /// modification time copied from elsewhere, or in the future, says
    /// nothing here.
    #[cfg(unix)]
    fn changed(&self) -> Option<SystemTime> {
        let (_, seconds, nanos) = self.file;
        let whole = Duration::from_secs(u64::try_from(seconds).ok()?);
        SystemTime::UNIX_EPOCH.checked_add(whole + Duration::from_nanos(u64::try_from(nanos).ok()?))
    }

    /// When the file last changed, as far as its file system tells.
    #[cfg(not(unix))]
    fn changed(&self) -> Option<SystemTime> {
        self.modified.max(self.created)
    }

    /// Whether the file may have changed at `since` or later
    /// ([`changed_since`]): so it may where its file system gives no time.
    fn changed_since(&self, since: SystemTime) -> bool {
        self.changed().is_none_or(|changed| changed_since(changed, since))
    }
}

/// Whether a file last changed at `changed` may have changed at `since` or
/// later. A file system writes a time down in its own steps, down from the
/// true one: a time of whole seconds may be two seconds early (FAT's step),
/// any other a tick of the system's clock (10 ms at the slowest).
///
/// The two times are of one clock where the file system is this machine's. A
/// file server whose clock is behind can give a file changed during the read
/// a time before it, and such a change is found once the file changes again,
/// or at the next launch. So is one on a system that is not Unix, where the
/// standard library says of a file when it was made and when it was last
/// written, and not when it last changed: a file copied over with the older
/// file's length and a time before the read, as Windows' `CopyFile` keeps
/// its source's, says nothing of the copy. One renamed into place is found
/// there too, by its directory.
fn changed_since(changed: SystemTime, since: SystemTime) -> bool {
    let whole = changed
        .duration_since(SystemTime::UNIX_EPOCH)
        .is_ok_and(|time| time.subsec_nanos() == 0);
    let step = Duration::from_millis(if whole { 2000 } else { 20 });
    changed.checked_add(step).is_none_or(|latest| latest >= since)
}

/// The most links one path is followed through: as many as Linux follows, so
/// links that name each other are not walked for as long as a path may be.
pub(crate) const LINKS: u32 = 40;

/// Whether a directory `path` is in changed at `since` or later
/// ([`changed_since`]): one renamed into place brings files that say of
/// themselves that they are as old as ever. Where a directory on the way is
/// a link, the directories of what it names are asked too, and so on through
/// a chain, up to `links` of them: a link turned to another directory
/// changes the directory the link is in, and no other. `seen` keeps each
/// directory's answer; one that is there and cannot be asked may have
/// changed. Cost: one `stat` and one read of a link per directory
/// not yet in it.
pub(crate) fn moved_since(
    path: &Path,
    since: SystemTime,
    links: u32,
    seen: &mut FxHashMap<PathBuf, bool>,
) -> bool {
    let Some(dir) = path.parent() else {
        return false;
    };
    if let Some(&moved) = seen.get(dir) {
        return moved;
    }
    let own = match Version::of(dir) {
        Ok(version) => version.changed_since(since),
        // Gone since: the directory it was in has changed, and says so.
        Err(why) => why.kind() != ErrorKind::NotFound,
    };
    let moved = own
        || moved_since(dir, since, links, seen)
        || links > 0
            && std::fs::read_link(dir).is_ok_and(|named| {
                // Named from the directory the link is in. The child stands
                // for any: what is asked is the directory and those above.
                let named = dir.parent().unwrap_or(Path::new("")).join(named).join("_");
                moved_since(&named, since, links - 1, seen)
            });
    seen.insert(dir.to_path_buf(), moved);
    moved
}

/// What is known of what a file holds, beside its [`Version`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Content {
    /// The version tells it: the file changed so long before the scan that
    /// the same version is the same content.
    Versioned,
    /// The content is this one ([`Content::of`]), and the same version may
    /// come to stand for another: the file changed so near the scan that the
    /// scan may have fallen between two writes of one tick of the clock.
    Read(u64),
    /// As [`Content::Read`], but the file could not be read.
    Unread,
}

impl Content {
    /// What tells `data` from other content of a file; `None` is a file that
    /// cannot be read.
    fn of(data: Option<&[u8]>) -> Content {
        let Some(data) = data else {
            return Content::Unread;
        };
        let mut hasher = std::hash::DefaultHasher::new();
        hasher.write(data);
        Content::Read(hasher.finish())
    }
}

/// The faces of the file at `path` that holds `data`, as fontdb reads them.
/// Cost: one read of each face's names.
fn faces_of(path: &Path, data: Vec<u8>) -> Vec<FaceInfo> {
    let mut read = Database::new();
    read.load_font_source(Source::Binary(Arc::new(data)));
    read.faces()
        .map(|face| FaceInfo {
            source: Source::File(path.to_path_buf()),
            ..face.clone()
        })
        .collect()
}

/// Where a face of the host is: its file, and its place in a collection. A
/// host has one face at each.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Place {
    path: PathBuf,
    index: u32,
}

/// What a scan could tell of the face at a [`Place`].
struct Seen {
    /// The version of its file, or `None` where the file system does not
    /// say; its content is never [`Content::Versioned`] then.
    version: Option<Version>,
    content: Content,
    /// Whether its file could not be read when its rank needed it.
    unranked: bool,
}

impl Seen {
    /// Whether the face held as `self` is the one a later scan saw as
    /// `now`. What that scan could not read tells nothing, so it is; what
    /// only `self` could not read is new, so it is not: the face may be
    /// another, or of another rank. O(1).
    fn is_still(&self, now: &Seen) -> bool {
        let version = match (&self.version, &now.version) {
            (Some(held), Some(now)) => held == now,
            _ => true,
        };
        let content = match (self.content, now.content) {
            (Content::Versioned, _) | (_, Content::Unread) => true,
            (held, now) => held == now,
        };
        version && content && (now.unranked || !self.unranked)
    }
}

/// One face a scan found.
struct Found {
    place: Place,
    seen: Seen,
    face: FaceInfo,
    rank: u32,
}

/// What one look at the host found: every installed face that may join the
/// font system, with its rank among them.
pub struct HostScan {
    /// Which of this process's scans it is, from 1: a later one saw the
    /// host later.
    number: u64,
    /// In the order the host lists them, each once.
    faces: Vec<Found>,
}

impl HostScan {
    /// What scan `number` found, `host` holding the faces it read, less
    /// those that shadow a compiled family ([`shadows_a_compiled_family`]).
    /// `since` is a time before the first of them was read.
    ///
    /// A file that is gone by now is as one the host does not list. One that
    /// is there and cannot be read has the faces `host` read of it, which may
    /// be of the file before it, so their content is [`Content::Unread`].
    ///
    /// Cost: one walk over the faces, a `stat` per file and per directory
    /// above one, [`ranks`], and one read of each file that changed since,
    /// or is in a directory that did. `read` reads a file, or answers `None`
    /// where it cannot be read.
    pub(crate) fn of(
        number: u64,
        host: &Database,
        since: SystemTime,
        mut read: impl FnMut(&Path) -> Option<Vec<u8>>,
    ) -> HostScan {
        /// What a scan makes of one file.
        struct FileFound {
            version: Option<Version>,
            content: Content,
            /// Its faces, where they were read again, until they are taken.
            again: Option<Vec<FaceInfo>>,
        }
        let mut dirs: FxHashMap<PathBuf, bool> = FxHashMap::default();
        // `None` for a file that is gone.
        let mut files: FxHashMap<&Path, Option<FileFound>> = FxHashMap::default();
        let mut places: FxHashSet<Place> = FxHashSet::default();
        let mut found = Vec::new();
        for face in host.faces() {
            let (Source::File(path) | Source::SharedFile(path, _)) = &face.source else {
                continue;
            };
            let file = files.entry(path.as_path()).or_insert_with(|| {
                let version = match Version::of(path) {
                    Ok(version) => Some(version),
                    Err(why) if matches!(why.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                        return None;
                    }
                    Err(_) => None,
                };
                let own = version
                    .as_ref()
                    .is_none_or(|version| version.changed_since(since));
                if !own && !moved_since(path, since, LINKS, &mut dirs) {
                    return Some(FileFound {
                        version,
                        content: Content::Versioned,
                        again: None,
                    });
                }
                let data = read(path);
                let content = match &data {
                    Some(_) if !own => Content::Versioned,
                    data => Content::of(data.as_deref()),
                };
                Some(FileFound {
                    version,
                    content,
                    again: data.map(|data| faces_of(path, data)),
                })
            });
            let Some(file) = file else {
                continue;
            };
            let faces = match &mut file.again {
                // All of the file's, with the first `host` has of it.
                Some(faces) => std::mem::take(faces),
                None => vec![face.clone()],
            };
            for face in faces {
                if shadows_a_compiled_family(&face) {
                    log::debug!(
                        "fonts: skipped {}: it bears a compiled family's name",
                        face.post_script_name
                    );
                    continue;
                }
                let place = Place {
                    path: path.clone(),
                    index: face.index,
                };
                // A directory listed twice lists its files twice.
                if places.insert(place.clone()) {
                    found.push((place, file.version.clone(), file.content, face));
                }
            }
        }
        let files: Vec<(&FaceInfo, &Path, u64)> = found
            .iter()
            .map(|(place, version, _, face)| {
                let len = version.as_ref().map_or(0, |version| version.len);
                (face, place.path.as_path(), len)
            })
            .collect();
        let ranks = ranks(&files, read);
        HostScan {
            number,
            faces: found
                .into_iter()
                .zip(ranks)
                .map(|((place, version, content, face), (rank, unranked))| Found {
                    place,
                    seen: Seen {
                        version,
                        content,
                        unranked,
                    },
                    face,
                    rank,
                })
                .collect(),
        }
    }
}

#[cfg(test)]
impl HostScan {
    /// As if each file held `content`, its version staying what it is.
    pub(crate) fn forge_content(&mut self, content: u64) {
        self.faces
            .iter_mut()
            .for_each(|found| found.seen.content = Content::Read(content));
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

/// The names a face is ranked by before all else: its family's, then its
/// PostScript name. A face's rank depends on those of its names alone.
type Names<'a> = (Option<&'a str>, &'a str);

/// The [`Names`] of `face`.
fn names(face: &FaceInfo) -> Names<'_> {
    let family = face.families.first().map(|(name, _)| name.as_str());
    (family, face.post_script_name.as_str())
}

/// What the heads of two faces of the same names are ordered by: whether the
/// file could not be read, the newest revision first, and the place in a
/// collection.
type Head = (bool, std::cmp::Reverse<Option<i32>>, u32);

/// The rank of each of `faces`, from 1, and whether its file could not be
/// read where the rank needed it: the order between faces cosmic-text finds
/// equal ([module docs](self)). Each face is given with its file and that
/// file's length; `read` reads a file. The order is a function of the faces
/// alone, in whatever order they are given, and two are ranked alike only
/// where they are the same face of byte-identical files. A face whose file
/// cannot be read, or is no longer as long as it was, comes after those of
/// its names that can.
///
/// Cost: two sorts, and one read of each file that has a face sharing its
/// family and PostScript name with another. Files are read a length at a
/// time, and one is kept only beside those of its length: only two of one
/// length can hold the same bytes.
pub(crate) fn ranks(
    faces: &[(&FaceInfo, &Path, u64)],
    mut read: impl FnMut(&Path) -> Option<Vec<u8>>,
) -> Vec<(u32, bool)> {
    let names = |face: usize| names(faces[face].0);
    // Each file that must be read, by its length, with the faces it is for.
    let mut files: BTreeMap<u64, BTreeMap<&Path, Vec<usize>>> = BTreeMap::new();
    let namesakes = parted((0..faces.len()).collect(), names).filter(|alike| alike.len() > 1);
    for face in namesakes.flatten() {
        let (_, path, len) = faces[face];
        files.entry(len).or_default().entry(path).or_default().push(face);
    }
    let mut heads: Vec<Head> = vec![(false, std::cmp::Reverse(None), 0); faces.len()];
    // Among the faces of one length, names and head, whose bytes come first.
    let mut ties = vec![0_usize; faces.len()];
    for (len, files) in files {
        let mut data: FxHashMap<usize, Option<Arc<Vec<u8>>>> = FxHashMap::default();
        for (path, faces_of_it) in files {
            let file = read(path).filter(|file| file.len() as u64 == len).map(Arc::new);
            for face in faces_of_it {
                let index = faces[face].0.index;
                let revision = file.as_ref().and_then(|file| revision(file, index));
                heads[face] = (file.is_none(), std::cmp::Reverse(revision), index);
                data.insert(face, file.clone());
            }
        }
        for alike in parted(data.keys().copied().collect(), |face| (names(face), heads[face])) {
            for (tie, same) in parted(alike, |face| data[&face].as_deref()).enumerate() {
                same.into_iter().for_each(|face| ties[face] = tie);
            }
        }
    }
    let mut ranks = vec![(0, false); faces.len()];
    let order = |face: usize| (names(face), heads[face], faces[face].2, ties[face]);
    for (rank, alike) in (1..).zip(parted((0..faces.len()).collect(), order)) {
        for face in alike {
            ranks[face] = (rank, heads[face].0);
        }
    }
    ranks
}

/// One host face the font system holds.
struct Held {
    id: ID,
    /// What is known of it, by the scans taken in.
    seen: Seen,
    /// Its rank among the faces held.
    rank: u32,
}

/// The host faces the font system holds, and the scan they are of.
pub(crate) struct HeldFaces {
    /// The number of the last scan taken in; 0 before the first.
    scan: u64,
    faces: FxHashMap<Place, Held>,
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
            faces: FxHashMap::with_hasher(rustc_hash::FxBuildHasher),
        }
    }

    /// Settle the doubt a face is held in where `scan` is certain of its
    /// file: compare what the file holds now with what it held, once. The
    /// same, the version alone tells it from now on. Another, or a file that
    /// cannot be read, and the scan is as certain of it no more: what it saw
    /// is what is read now, which [`Seen::is_still`] compares. Cost: one read
    /// of each such file.
    fn settle(&mut self, scan: &mut HostScan) {
        let mut read: FxHashMap<&Path, Content> = FxHashMap::default();
        for Found { place, seen, .. } in &mut scan.faces {
            let Some(held) = self.faces.get_mut(place) else {
                continue;
            };
            let held = &mut held.seen;
            let versions = held.version.is_none() || held.version == seen.version;
            if seen.content != Content::Versioned || held.content == Content::Versioned || !versions {
                continue;
            }
            let path = place.path.as_path();
            let now = *read
                .entry(path)
                .or_insert_with(|| Content::of(std::fs::read(path).ok().as_deref()));
            if now == held.content && now != Content::Unread {
                held.version.clone_from(&seen.version);
                held.content = Content::Versioned;
            } else {
                seen.content = now;
            }
        }
    }

    /// Whether the face held where `found` is is still the one there
    /// ([`Seen::is_still`]). O(1).
    fn holds(&self, found: &Found) -> bool {
        self.faces
            .get(&found.place)
            .is_some_and(|held| held.seen.is_still(&found.seen))
    }

    /// Whether `scan` has nothing to say: it finds the faces held, or the
    /// host was looked at again since and that look was taken in. O(the
    /// scan's faces), and [`Self::settle`].
    pub(crate) fn has_taken(&mut self, scan: &mut HostScan) -> bool {
        if scan.number <= self.scan {
            return true;
        }
        self.settle(scan);
        let same = scan.faces.len() == self.faces.len() && scan.faces.iter().all(|found| self.holds(found));
        if same {
            self.scan = scan.number;
        }
        same
    }

    /// Bring `db` to the faces `scan` found: remove each one held that it
    /// did not find, and add each one it found that is not held. A face in
    /// both keeps its id.
    ///
    /// Among faces of the same names none of which is new, the order is the
    /// one they have, whether or not the scan could read them all: it is a
    /// function of the faces alone. Beside a new one, a face the scan could
    /// not read is ranked as it ranked it, until a scan can.
    ///
    /// Cost: [`Self::settle`], and one sort of the faces found.
    pub(crate) fn take(&mut self, mut scan: HostScan, db: &mut Database) -> Taken {
        self.settle(&mut scan);
        let mut families: BTreeSet<String> = BTreeSet::new();
        let mut name = |face: &FaceInfo| {
            families.extend(face.families.iter().map(|(name, _)| name.clone()));
        };
        let mut kept = Vec::with_capacity(scan.faces.len());
        for found in scan.faces {
            let held = match self.holds(&found) {
                true => self.faces.remove(&found.place),
                false => None,
            };
            kept.push((found, held));
        }
        let new: FxHashSet<Names> = kept
            .iter()
            .filter(|(_, held)| held.is_none())
            .map(|(found, _)| names(&found.face))
            .collect();
        // Whether the scan's order of a face's names stands, or theirs.
        let again: Vec<bool> = kept
            .iter()
            .map(|(found, _)| new.contains(&names(&found.face)))
            .collect();
        let order = |at: usize| {
            let (found, held) = &kept[at];
            let rank = match held {
                Some(held) if !again[at] => held.rank,
                _ => found.rank,
            };
            (names(&found.face), rank)
        };
        let mut places = vec![0; kept.len()];
        for (rank, alike) in (1..).zip(parted((0..kept.len()).collect(), order)) {
            alike.into_iter().for_each(|at| places[at] = rank);
        }
        // What is left was not found: removed before anything is added, so
        // no face is held beside the one that replaced its file.
        for held in std::mem::take(&mut self.faces).into_values() {
            if let Some(face) = db.face(held.id) {
                log::debug!("fonts: removed {}", face.post_script_name);
                name(face);
            }
            db.remove_face(held.id);
        }
        let mut ranks = Vec::with_capacity(kept.len());
        for ((found, held), (again, rank)) in kept.into_iter().zip(again.into_iter().zip(places)) {
            let held = match held {
                Some(mut held) => {
                    held.rank = rank;
                    if again {
                        held.seen.unranked = found.seen.unranked;
                    }
                    held
                }
                None => {
                    name(&found.face);
                    Held {
                        id: db.push_face_info(found.face),
                        seen: found.seen,
                        rank,
                    }
                }
            };
            ranks.push((held.id, rank));
            self.faces.insert(found.place, held);
        }
        self.scan = scan.number;
        Taken {
            ranks,
            families: families.into_iter().collect(),
        }
    }
}
