// SPDX-License-Identifier: MPL-2.0

//! `from-source`: draw a checked-out repository as a map.
//!
//! Two halves with one plain model ([`model`]) between them. A [`Reader`]
//! knows a language and turns its files into items and relations
//! ([`rust`] is the one there is). The other half knows maps: [`choose`]
//! picks what a map has room for, [`round`] gives each its place, [`compose`]
//! colors and letters it, and [`code`] cuts each line of source to its way.
//! The source is data: it is read and parsed, and nothing of it is run.

use std::path::Path;

pub(crate) mod checkout;
pub(crate) mod choose;
mod code;
pub(crate) mod compose;
mod model;
mod round;
pub(crate) mod rust;
#[cfg(test)]
mod tests;

use checkout::SourceFile;
use model::Model;

/// The nodes a map has unless told otherwise.
pub const NODES: usize = 120;
/// The fewest nodes a map may be held to: the root and a little around it.
pub const MIN_NODES: usize = 10;
/// The most. Past it a map is no picture any more.
pub const MAX_NODES: usize = 400;

/// One language's half of the work.
pub(crate) trait Reader {
    /// Whether the file at `path`, relative to the repository, is one to
    /// read. Tests, generated and vendored code are not.
    fn reads(&self, path: &str) -> bool;

    /// The model of `files`, which are in the order of their paths, and
    /// of each file that could not be read, its path and why.
    fn read(&self, files: &[SourceFile]) -> (Model, Vec<(String, String)>);
}

/// Draw the repository checked out at `dir` in at most `nodes` nodes:
/// the map's text, and the account of what was drawn and what was not.
pub fn from_source(dir: &Path, nodes: usize) -> Result<(String, String), String> {
    let root = dir.canonicalize().map_err(|e| format!("cannot open it: {e}"))?;
    let folder = root.file_name().map_or_else(String::new, |name| {
        name.to_string_lossy().replace(char::is_control, " ")
    });
    draw(&root, &folder, nodes, &rust::Rust)
}

/// [`from_source`] with the `reader` given. `folder` names a repository
/// that has no name of its own.
fn draw(root: &Path, folder: &str, nodes: usize, reader: &dyn Reader) -> Result<(String, String), String> {
    let checkout = checkout::read(root, |path| reader.reads(path))?;
    let (model, unread) = reader.read(&checkout.files);
    let mut skipped = checkout.skipped;
    skipped.extend(unread);
    skipped.sort();
    let plan = choose::choose(&model, folder, nodes)
        .ok_or("no source here that can be read: of the languages, only Rust is known")?;
    let map = compose::compose(&model, &plan)?;
    let mut account = plan.account(&model);
    for (path, why) in skipped {
        account.push_str(&format!("skipped {}: {why}\n", path.escape_debug()));
    }
    Ok((map, account))
}
