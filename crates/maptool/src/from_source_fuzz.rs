// SPDX-License-Identifier: MPL-2.0

//! What `from-source` holds whatever source it is given: the properties of
//! the fuzz target `from_source` (TEST_CONVENTIONS §T14), on the stable
//! toolchain, and its committed seeds replayed.
//!
//! It stands beside [`crate::from_source`] and not in it, as the target
//! compiles both files itself: `maptool` is a binary crate.

use std::collections::{BTreeMap, BTreeSet};

use baumhard::document::format::file;
use serde_json::Value;

use crate::from_source::checkout::SourceFile;
use crate::from_source::{choose, compose, rust::Rust, Reader, MIN_NODES, NODES};

#[cfg(test)]
mod tests;

/// What starts the line before each file of an input; its path follows.
const MARK: &str = "//// ";
/// The folder a repository without a name is called by.
const FOLDER: &str = "plot";

/// What an input came to.
#[derive(Debug, Default, PartialEq)]
pub struct Reached {
    /// The items read.
    pub items: usize,
    /// Why each file that was not read was skipped.
    pub skipped: Vec<String>,
    /// The nodes of the map, if the source has one.
    pub nodes: usize,
}

/// The files of an input, by path: at each line [`MARK`] another one
/// begins. What stands before the first is a package's root file, and that
/// package has a manifest unless the input brings one.
fn files_of(bytes: &[u8]) -> Vec<SourceFile> {
    let text = String::from_utf8_lossy(bytes);
    let mut files = BTreeMap::from([(
        "Cargo.toml".to_string(),
        "[package]\nname = \"seed\"\n".to_string(),
    )]);
    let mut path = "src/lib.rs";
    let mut own = String::new();
    for line in text.split_inclusive('\n') {
        if let Some(next) = line.strip_prefix(MARK) {
            files.insert(path.to_string(), std::mem::take(&mut own));
            path = next.trim_end_matches('\n');
        } else {
            own.push_str(line);
        }
    }
    files.insert(path.to_string(), own);
    files
        .into_iter()
        .filter(|(path, _)| Rust.reads(path))
        .map(|(path, text)| SourceFile { path, text })
        .collect()
}

/// The words of `text`: what stands between two characters no name has.
fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|word| !word.is_empty())
}

/// Every text of a map: its letters', its rings' and its ornaments'.
fn texts<'a>(value: &'a Value, out: &mut Vec<&'a str>) {
    match value {
        Value::Object(map) => {
            for (key, value) in map {
                match value.as_str() {
                    Some(text) if key == "text" || key == "content" => out.push(text),
                    _ => texts(value, out),
                }
            }
        }
        Value::Array(all) => all.iter().for_each(|value| texts(value, out)),
        _ => {}
    }
}

/// Read `bytes` as the files of a repository and draw it. Nothing panics;
/// a second reading gives the same model; each item comes after the one
/// that holds it, and a relation is between two items; each text is one
/// line, and every word of it stands in the source; no choice is over its
/// nodes; and the map loads, has that many nodes, and says no word the
/// source does not have.
pub fn check_source(bytes: &[u8]) -> Result<Reached, String> {
    let files = files_of(bytes);
    let (model, skipped) = Rust.read(&files);
    let again = Rust.read(&files);
    if format!("{again:?}") != format!("{:?}", (&model, &skipped)) {
        return Err("a second reading gives another model".into());
    }
    let known: BTreeSet<&str> = files
        .iter()
        .flat_map(|file| words(&file.path).chain(words(&file.text)))
        .chain([FOLDER])
        .collect();
    let invented = |text: &str| words(text).find(|word| !known.contains(word)).map(str::to_string);
    for (at, item) in model.items.iter().enumerate() {
        if item.parent.is_some_and(|parent| parent >= at) {
            return Err(format!("item {at} stands before the one that holds it"));
        }
        for text in [&item.name, &item.signature, &item.body]
            .into_iter()
            .chain(&item.more)
        {
            if text.contains(['\n', '\r']) {
                return Err(format!("item {at} says more than a line: {text:?}"));
            }
            if let Some(word) = invented(text) {
                return Err(format!("item {at} says {word:?}, which no source does"));
            }
        }
    }
    for ((from, to, _), tie) in &model.relations {
        if from == to || *from.max(to) >= model.items.len() {
            return Err(format!("a relation of {from} to {to}"));
        }
        if let Some(word) = invented(&tie.text) {
            return Err(format!("a relation says {word:?}, which no source does"));
        }
    }
    let mut reached = Reached {
        items: model.items.len(),
        skipped: skipped.into_iter().map(|(_, why)| why).collect(),
        nodes: 0,
    };
    let Some(plan) = choose::choose(&model, FOLDER, NODES, &BTreeSet::new()) else {
        return Ok(reached);
    };
    if plan.account(&model).lines().count() != 4 {
        return Err("the account is not a line for each kind".into());
    }
    let plan = choose::choose(&model, FOLDER, MIN_NODES, &BTreeSet::new())
        .ok_or("fewer nodes, and nothing to draw")?;
    let (map, _) = compose::compose(&model, &plan, &BTreeMap::new())?;
    file::load("the map", map.as_bytes()).map_err(|refusal| format!("the map does not load: {refusal}"))?;
    let map: Value = serde_json::from_str(&map).map_err(|e| e.to_string())?;
    reached.nodes = map["nodes"].as_array().map_or(0, Vec::len);
    if !(1..=MIN_NODES).contains(&reached.nodes) {
        return Err(format!("{} nodes where {MIN_NODES} are the most", reached.nodes));
    }
    let mut said = Vec::new();
    texts(&map, &mut said);
    match said.into_iter().find_map(invented) {
        Some(word) => Err(format!("the map says {word:?}, which no source does")),
        None => Ok(reached),
    }
}
