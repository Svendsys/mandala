// SPDX-License-Identifier: MPL-2.0

//! The files of a checked-out repository: those git tracks, read as text
//! and never run.

use std::io::Read as _;
use std::path::Path;
use std::process::{Command, Stdio};

/// The largest file read. Past it a file is named and skipped.
pub const MAX_FILE_BYTES: u64 = 2 << 20;
/// The most source read in all. Past it nothing is drawn: a map of an
/// unknown part of a repository would be passed off as the whole.
pub const MAX_TOTAL_BYTES: u64 = 128 << 20;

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

/// Read the files under `dir` that git tracks and `wanted` says are to be
/// read. A directory that is no git checkout is refused. A link is not
/// followed, neither a file's nor one of the directories on its way, so
/// nothing outside `dir` is read.
///
/// Costs: one run of `git ls-files`, and the reading of every wanted file.
pub fn read(dir: &Path, wanted: impl Fn(&str) -> bool) -> Result<Checkout, String> {
    let root = dir.canonicalize().map_err(|e| format!("cannot open it: {e}"))?;
    if !root.is_dir() {
        return Err("not a directory".into());
    }
    let mut checkout = Checkout {
        files: Vec::new(),
        skipped: Vec::new(),
    };
    let mut total = 0;
    for path in tracked(&root)? {
        if !wanted(&path) {
            continue;
        }
        let full = root.join(&path);
        // A tracked file may be gone from the tree, and a link may stand
        // in its place or in that of a directory above it.
        match full.canonicalize() {
            Ok(real) if real == full && real.is_file() => {}
            Ok(_) => {
                checkout
                    .skipped
                    .push((path, "a link, or under one; links are not followed".into()));
                continue;
            }
            Err(e) => {
                checkout.skipped.push((path, e.to_string()));
                continue;
            }
        }
        let mut bytes = Vec::new();
        let read =
            std::fs::File::open(&full).and_then(|file| file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes));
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

/// The paths git tracks under `root`, sorted, each once. Links and
/// submodules are not among them, and neither is a path that is not
/// UTF-8.
///
/// The repository's own configuration is data too, and git runs the
/// commands some of it names. Listing the index runs at most the
/// file-system monitor, which is switched off here.
fn tracked(root: &Path) -> Result<Vec<String>, String> {
    let output = Command::new("git")
        .args(["-c", "core.fsmonitor=false", "ls-files", "--stage", "-z"])
        .current_dir(root)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("cannot run git, which says what files belong to it: {e}"))?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr);
        return Err(
            match said.lines().find(|line| line.contains("not a git repository")) {
                Some(_) => "not a git checkout".into(),
                None => format!(
                    "git cannot list its files: {}",
                    said.lines().next().unwrap_or("no reason given")
                ),
            },
        );
    }
    let mut paths: Vec<String> = output
        .stdout
        .split(|byte| *byte == 0)
        .filter_map(|entry| std::str::from_utf8(entry).ok())
        // `<mode> <object> <stage>\t<path>`, where a regular file's mode
        // starts with `100`.
        .filter(|entry| entry.starts_with("100"))
        .filter_map(|entry| Some(entry.split_once('\t')?.1.to_string()))
        .collect();
    paths.sort();
    paths.dedup();
    if paths.is_empty() {
        return Err("git tracks no files here".into());
    }
    Ok(paths)
}
