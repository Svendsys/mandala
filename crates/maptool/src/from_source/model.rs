// SPDX-License-Identifier: MPL-2.0

//! The plain model between a [`Reader`](super::Reader), which knows a
//! language and nothing of maps, and the map's side ([`super::choose`],
//! [`super::compose`]), which knows maps and no language.

use std::collections::BTreeMap;

/// What an [`Item`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// A part of the repository that is built and named on its own.
    Package,
    /// A named part of a package or of another module.
    Module,
    /// A named type.
    Type,
    /// A named function, free or belonging to a type.
    Function,
}

/// One named thing of the source.
#[derive(Clone, Debug)]
pub struct Item {
    pub kind: Kind,
    /// As the source spells it.
    pub name: String,
    /// The item that holds it. Always earlier in [`Model::items`].
    pub parent: Option<usize>,
    /// Its definition as the source words it, on one line: a type's whole
    /// definition, a function's without its body. Empty where there is
    /// none to quote.
    pub signature: String,
    /// How many lines of source are its own, those of the items it holds
    /// not counted.
    pub lines: usize,
    /// Whether it may be used from outside what holds it.
    pub public: bool,
}

/// How one item stands to another.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Relation {
    /// The first is an implementation of the second.
    Implements,
    /// The first names the second.
    Uses,
}

/// The items of a repository and how they stand to each other. That one
/// item holds another is its [`Item::parent`].
#[derive(Default, Debug)]
pub struct Model {
    /// What the repository calls itself, where it says.
    pub name: Option<String>,
    /// Every item, each after the one that holds it.
    pub items: Vec<Item>,
    /// How often each relation is found, by from, to and kind.
    pub relations: BTreeMap<(usize, usize, Relation), usize>,
}

impl Model {
    /// Add `item` and return its place. O(1).
    pub fn add(&mut self, item: Item) -> usize {
        debug_assert!(item.parent.is_none_or(|parent| parent < self.items.len()));
        self.items.push(item);
        self.items.len() - 1
    }

    /// Count `times` more of `from` standing in `relation` to `to`. An
    /// item has no relation to itself. O(log relations).
    pub fn relate(&mut self, from: usize, to: usize, relation: Relation, times: usize) {
        if from != to {
            *self.relations.entry((from, to, relation)).or_default() += times;
        }
    }
}
