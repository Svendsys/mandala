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

/// How many tokens of a function's body a model keeps.
pub const MOST_BODY: usize = 120;

/// One named thing of the source.
#[derive(Clone, Debug)]
pub struct Item {
    pub kind: Kind,
    /// As the source spells it.
    pub name: String,
    /// The item that holds it. Always earlier in [`Model::items`].
    pub parent: Option<usize>,
    /// What the source says it is, as the source words it, on one line: a
    /// type's whole definition, a function's without its body, a module's
    /// declaration, and for a package the words by which the repository
    /// takes it in. Empty where there is none to quote.
    pub signature: String,
    /// What follows the signature of a function: its body, or the first
    /// [`MOST_BODY`] tokens of it, worded the same way. Empty for the rest.
    pub body: String,
    /// What else the source says of it, each on one line and worded the
    /// same way: what a module takes from elsewhere, and what a type
    /// implements, each as it is declared.
    pub more: Vec<String>,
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

/// How often a [`Relation`] is found, and the words that make it.
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct Tie {
    pub times: usize,
    /// The shortest piece of the source that says it on its own. Empty
    /// where there is none to quote.
    pub text: String,
}

/// The items of a repository and how they stand to each other. That one
/// item holds another is its [`Item::parent`].
#[derive(Default, Debug)]
pub struct Model {
    /// What the repository calls itself, where it says.
    pub name: Option<String>,
    /// Every item, each after the one that holds it.
    pub items: Vec<Item>,
    /// Every relation, by from, to and kind.
    pub relations: BTreeMap<(usize, usize, Relation), Tie>,
}

impl Model {
    /// Add `item` and return its place. O(1).
    pub fn add(&mut self, item: Item) -> usize {
        debug_assert!(item.parent.is_none_or(|parent| parent < self.items.len()));
        self.items.push(item);
        self.items.len() - 1
    }

    /// Count `times` more of `from` standing in `relation` to `to`, said
    /// by `text` if that is not empty. An item has no relation to itself.
    /// O(log relations).
    pub fn relate(&mut self, from: usize, to: usize, relation: Relation, times: usize, text: &str) {
        if from != to {
            let tie = self.relations.entry((from, to, relation)).or_default();
            tie.times += times;
            if !text.is_empty() && (tie.text.is_empty() || text.len() < tie.text.len()) {
                tie.text = text.to_string();
            }
        }
    }
}
