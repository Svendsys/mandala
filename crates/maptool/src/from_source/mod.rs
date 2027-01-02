// SPDX-License-Identifier: MPL-2.0

//! `from-source`: draw a checked-out repository as a map.
//!
//! Two halves with one plain model ([`model`]) between them. A [`Reader`]
//! knows a language and turns its files into items and relations
//! ([`rust`] is the one there is). The other half knows maps: [`choose`]
//! picks what a map has room for, [`round`] gives each its place, [`compose`]
//! colors and letters it, and [`code`] cuts each line of source to its way.
//! The source is data: it is found by [`checkout`]'s own walk, read and
//! parsed. Nothing of it is run, and no program is run over it.

use std::collections::{BTreeMap, BTreeSet};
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
use model::{Kind, Model};

/// The nodes a map has unless told otherwise.
pub const NODES: usize = 120;
/// The fewest nodes a map may be held to: the root and a little around it.
pub const MIN_NODES: usize = 10;
/// The most. The round of a map grows with its nodes, and the source of a
/// line does not: a little past this, lines cross on most repositories, and
/// further on many stand on ways several times as long as what they say.
pub const MAX_NODES: usize = 130;

/// How often a map is composed anew for its short lines, at the most: their
/// leaves give their seats to the next best while one of these is refilled,
/// then are brought in to what their lines cover, and those that still float
/// are dropped.
const ROUNDS: usize = 8;

/// The skipped files named where there is nothing to draw.
const MOST_NAMED: usize = 10;

/// Whether `letter` is one that is not seen and changes what is: a control
/// character, a mark that turns the direction of the text around it, or one
/// that ends a line.
fn unseen(letter: char) -> bool {
    letter.is_control()
        || matches!(letter, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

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
    let folder = root
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().replace(unseen, " "));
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
    let found = !checkout.files.is_empty();
    let mut short = BTreeSet::new();
    let mut near = BTreeMap::new();
    let choose = |short: &BTreeSet<usize>| choose::choose(&model, folder, nodes, short);
    let mut plan = choose(&short).ok_or_else(|| nothing(&model, found, &skipped))?;
    let (mut map, mut left) = compose::compose(&model, &plan, &near)?;
    for _ in 0..ROUNDS {
        let floats = |(leaf, covers): &&(usize, code::Covers)| {
            covers[0] < code::LEAST && (near.is_empty() || near.contains_key(leaf))
        };
        let floating: BTreeSet<usize> = left.iter().filter(floats).map(|(leaf, _)| *leaf).collect();
        if left.is_empty() || (near.is_empty() && floating.is_empty()) {
            break;
        }
        let out = &short | &floating;
        let seats = |plan: &choose::Plan| plan.shown(&model).len();
        let next = choose(&out).filter(|next| {
            !floating.is_empty() && (!near.is_empty() || seats(next) + floating.len() > seats(&plan))
        });
        if next.is_none() || !near.is_empty() {
            for (leaf, covers) in &left {
                *near.entry(*leaf).or_insert(1.0) *= covers[1];
            }
        }
        if let Some(next) = next {
            (plan, short) = (next, out);
        }
        (map, left) = compose::compose(&model, &plan, &near)?;
    }
    let mut account = plan.account(&model);
    for (path, why) in skipped {
        account.push_str(&format!("skipped {}: {why}\n", path.escape_debug()));
    }
    Ok((map, account))
}

/// Why there is nothing to draw: `found` says whether any file was read at
/// all, and `skipped` are those that were not.
fn nothing(model: &Model, found: bool, skipped: &[(String, String)]) -> String {
    let why = match found {
        false if skipped.is_empty() => {
            return "no source here that can be read: of the languages, only Rust is known".into();
        }
        false => "no file here could be read",
        true if !model.items.iter().any(|item| item.kind == Kind::Package) => {
            "no Cargo.toml here names a package"
        }
        true => "the source read here defines no type and no function that can be drawn, only macros, constants or nothing",
    };
    let named = skipped.iter().take(MOST_NAMED);
    let named = named.map(|(path, why)| format!("\nskipped {}: {why}", path.escape_debug()));
    let more = match skipped.len().saturating_sub(MOST_NAMED) {
        0 => String::new(),
        more => format!("\nand {more} more"),
    };
    format!("{why}{}{more}", named.collect::<String>())
}
