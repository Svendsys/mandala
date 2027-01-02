// SPDX-License-Identifier: MPL-2.0

//! The files of a checked-out repository, found by walking its folder
//! and read as text. No program is run, git neither: a repository's own
//! configuration can name commands for git to run, and its index can name
//! files anywhere on the machine.

use std::fs::{symlink_metadata, File};
use std::io::Read as _;
use std::path::{Path, PathBuf};

/// The largest file read. Past it a file is named and skipped.
pub const MAX_FILE_BYTES: u64 = 2 << 20;
/// The most source read in all. Past it nothing is drawn: a map of an
/// unknown part of a repository would be passed off as the whole.
pub const MAX_TOTAL_BYTES: u64 = 128 << 20;
/// How many folders deep the walk goes. A deeper one is named and skipped.
pub const MAX_DEPTH: usize = 64;
/// The most files and folders looked at. Past it nothing is drawn, as
/// with [`MAX_TOTAL_BYTES`].
pub const MAX_ENTRIES: usize = 1_000_000;

/// One file of the repository.
pub struct SourceFile {
    /// Relative to the directory, `/` between its parts.
    pub path: String,
    pub text: String,
}

/// What was read of a checkout.
pub struct Checkout {
    /// In the order of their paths, whatever order the disk keeps.
    pub files: Vec<SourceFile>,
    /// A file that was not read, and why.
    pub skipped: Vec<(String, String)>,
}

/// Read the files under `dir` that `wanted` says are to be read, tracked
/// by git or not. What the walk leaves out is [`walk`]'s to say. A
/// directory that is not in a git checkout is refused, so that a wrong
/// path is not walked; nothing of `.git` is read.
///
/// Costs: one walk of the folder, and the reading of every wanted file.
pub fn read(dir: &Path, wanted: impl Fn(&str) -> bool) -> Result<Checkout, String> {
    let root = dir.canonicalize().map_err(|e| format!("cannot open it: {e}"))?;
    if !root.is_dir() {
        return Err("not a directory".into());
    }
    if !root
        .ancestors()
        .any(|at| symlink_metadata(at.join(".git")).is_ok())
    {
        return Err("not a git checkout".into());
    }
    let Walked { paths, skipped } = walk(&root, wanted, MAX_ENTRIES)?;
    let mut checkout = Checkout {
        files: Vec::new(),
        skipped,
    };
    let mut total = 0;
    for path in paths {
        let mut bytes = Vec::new();
        let read = File::open(root.join(&path))
            .and_then(|file| file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes));
        if let Err(e) = read {
            checkout.skipped.push((path, e.to_string()));
            continue;
        }
        if bytes.len() as u64 > MAX_FILE_BYTES {
            checkout
                .skipped
                .push((path, format!("larger than {} MiB", MAX_FILE_BYTES >> 20)));
            continue;
        }
        total += bytes.len() as u64;
        if total > MAX_TOTAL_BYTES {
            return Err(format!(
                "more than {} MiB of source; name a directory inside it",
                MAX_TOTAL_BYTES >> 20
            ));
        }
        match String::from_utf8(bytes) {
            Ok(text) => checkout.files.push(SourceFile { path, text }),
            Err(_) => checkout.skipped.push((path, "not UTF-8".into())),
        }
    }
    Ok(checkout)
}

/// What a walk found.
#[derive(Debug)]
struct Walked {
    /// The wanted files, relative to the root, sorted.
    paths: Vec<String>,
    /// As [`Checkout::skipped`].
    skipped: Vec<(String, String)>,
}

/// Walk `root` and take the files that `wanted` asks for. Left out are a
/// link, a folder whose name starts with a dot, one that a build wrote (it
/// holds a `CACHEDIR.TAG`, or is the `target` beside a `Cargo.toml`), and
/// one below the root that holds a `.git` (another checkout). More than
/// `most` entries are a refusal.
///
/// The disk keeps the entries of a folder in any order, so the paths are
/// sorted: the same source is the same map on every machine.
fn walk(root: &Path, wanted: impl Fn(&str) -> bool, most: usize) -> Result<Walked, String> {
    let mut found = Walked {
        paths: Vec::new(),
        skipped: Vec::new(),
    };
    let mut seen = 0;
    // A folder, its path as the map tells it, and how deep it is.
    let mut folders: Vec<(PathBuf, String, usize)> = vec![(root.to_path_buf(), String::new(), 0)];
    while let Some((folder, told, depth)) = folders.pop() {
        let below = |name: &str| match told.as_str() {
            "" => name.to_string(),
            told => format!("{told}/{name}"),
        };
        let has = |name: &str| symlink_metadata(folder.join(name)).is_ok();
        if depth > 0 && has(".git") {
            found.skipped.push((told, "another checkout".into()));
            continue;
        }
        if depth > 0 && has("CACHEDIR.TAG") {
            continue;
        }
        let entries = match std::fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(e) if depth == 0 => return Err(format!("cannot list it: {e}")),
            Err(e) => {
                found.skipped.push((told, e.to_string()));
                continue;
            }
        };
        for entry in entries {
            seen += 1;
            if seen > most {
                return Err(format!(
                    "more than {most} files and folders; name a directory inside it"
                ));
            }
            // `file_type` is the entry's own, and follows no link.
            let (entry, kind) = match entry.and_then(|entry| entry.file_type().map(|kind| (entry, kind))) {
                Ok(read) => read,
                Err(e) => {
                    found.skipped.push((told.clone(), e.to_string()));
                    continue;
                }
            };
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                let path = below(&name.to_string_lossy());
                if kind.is_dir() || wanted(&path) {
                    found.skipped.push((path, "its name is not UTF-8".into()));
                }
                continue;
            };
            let path = below(name);
            // Only where a link leads is asked, and nothing there is read.
            let linked = kind.is_symlink() && entry.path().is_dir();
            if (kind.is_dir() || linked) && (name.starts_with('.') || name == "target" && has("Cargo.toml")) {
                continue;
            }
            if kind.is_dir() {
                if depth == MAX_DEPTH {
                    let why = format!("more than {MAX_DEPTH} folders deep");
                    found.skipped.push((path, why));
                    continue;
                }
                folders.push((entry.path(), path, depth + 1));
            } else if linked || wanted(&path) {
                match kind.is_file() {
                    true => found.paths.push(path),
                    false if kind.is_symlink() => {
                        found
                            .skipped
                            .push((path, "a link; links are not followed".into()));
                    }
                    false => found.skipped.push((path, "not a regular file".into())),
                }
            }
        }
    }
    found.paths.sort();
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use baumhard::util::test_temp::scratch_dir;

    /// The walk ends at its bounds: with one entry too many nothing is
    /// drawn, and a folder too deep is named, not entered.
    #[test]
    fn test_walk_keeps_its_bounds() {
        let root = scratch_dir("from-source-walk");
        for file in ["a.rs", "b.rs", "c/d.rs"] {
            let path = root.join(file);
            std::fs::create_dir_all(path.parent().expect("it is in the root")).expect("a folder");
            std::fs::write(path, "").expect("a file");
        }
        let all = walk(&root, |_| true, 4).expect("four entries are four");
        assert_eq!(all.paths, ["a.rs", "b.rs", "c/d.rs"]);
        let refusal = walk(&root, |_| true, 3).expect_err("four entries are more than three");
        assert!(refusal.contains("more than 3 files and folders"), "{refusal}");

        // `c` is the first folder; the last one is a folder too deep.
        let deep = root.join("c").join(vec!["d"; MAX_DEPTH].join("/"));
        std::fs::create_dir_all(&deep).expect("the folders");
        std::fs::write(deep.join("far.rs"), "").expect("a file");
        std::fs::write(deep.with_file_name("near.rs"), "").expect("a file");
        let found = walk(&root, |_| true, MAX_ENTRIES).expect("it is walked");
        assert!(found.paths.iter().any(|path| path.ends_with("/near.rs")));
        assert!(!found.paths.iter().any(|path| path.ends_with("/far.rs")));
        assert_eq!(found.skipped.len(), 1, "{:?}", found.skipped);
        assert!(found.skipped[0].1.contains("64 folders"), "{:?}", found.skipped);
    }
}
