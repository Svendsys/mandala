// SPDX-License-Identifier: MPL-2.0

//! The addresses elements have in the committed map: what the IPC event
//! stream names a committed change by (V1-E2, ruling E2.3 §1 on #254).
//!
//! The tree holds more than the committed map. An open transaction's base
//! calls and stage stand on it, and the presentations on top of those
//! ([`presentation::layer`](crate::document::presentation::layer)), and
//! each may have removed, moved or re-channeled elements. None of that is
//! committed: a cancel takes it back, a stop does. So an address is read
//! in the arrangement before all of it, through the journals that hold
//! it ([`ArrangementBefore`](crate::engine::journal::ArrangementBefore)),
//! and never from the tree as it stands.
//!
//! The commit itself reads through it too: a transaction is one change,
//! so what it removed is named in the arrangement before all of its parts
//! (`removed_from_the_map`).

use crate::arena::NodeId;
use crate::document::element::{DocElement, DocKind};
use crate::document::ids::Document;
use crate::document::writer::feed::{
    address_path, ident_of, owned_by_the_map, ElementAddress, ADDRESS_STEPS,
};
use crate::document::writer::transaction::removed_by;
use crate::engine::journal::{ArrangementBefore, Journal};
use crate::engine::tree::Tree;
use log::error;
use rustc_hash::FxHashMap;

/// A reader of the addresses elements have in the committed map
/// ([`Document::committed_addresses`]).
pub struct CommittedAddresses<'d> {
    tree: &'d Tree<DocElement>,
    committed: ArrangementBefore<'d, DocElement>,
    /// Per parent read, the place among its kind of each child before its
    /// child nodes.
    ranks: FxHashMap<NodeId, FxHashMap<NodeId, u32>>,
}

impl Document {
    /// A reader of the addresses elements have in the committed map,
    /// whatever an open transaction has staged and whatever plays on top.
    /// It is the one reader an event names a committed change by.
    ///
    /// Cost: one pass over what the open transaction and the playing
    /// instances rearranged; O(their count) when they rearranged nothing.
    pub fn committed_addresses(&self) -> CommittedAddresses<'_> {
        let open = self.writer.open.iter().flat_map(|open| open.journals());
        CommittedAddresses::before(&self.tree, open.chain(self.presentations.journals()))
    }
}

/// What `journals`, the parts of the transaction being committed, oldest
/// first and all written to `tree`, took out of the committed map: each
/// element once, with the address it had there before the first of them.
/// One that a part put in and a later part took out was never in it and
/// is left out (ruling E2.3 §1 on #254).
///
/// Cost: the journals' touches, and for each element removed
/// [`CommittedAddresses::address`]'s: the rows of its owning node and of
/// what lies between them, each read up to its first child node, once,
/// and once more for each part that rearranged it.
pub(super) fn removed_from_the_map(
    tree: &Tree<DocElement>,
    journals: &[Journal<DocElement>],
) -> Vec<(NodeId, ElementAddress)> {
    let mut names = CommittedAddresses::before(tree, journals);
    journals
        .iter()
        .flat_map(removed_by)
        .filter_map(|id| Some((id, names.address(id)?)))
        .collect()
}

impl<'d> CommittedAddresses<'d> {
    /// A reader of the addresses in the arrangement before `journals`,
    /// as [`ArrangementBefore::new`] takes them.
    fn before(
        tree: &'d Tree<DocElement>,
        journals: impl IntoIterator<Item = &'d Journal<DocElement>>,
    ) -> Self {
        CommittedAddresses {
            tree,
            committed: ArrangementBefore::new(journals),
            ranks: FxHashMap::default(),
        }
    }

    /// The address of `element`, or `None` for one the committed map does
    /// not hold: removed by a committed change, or put in by one that is
    /// not committed.
    ///
    /// Cost: at most [`ADDRESS_STEPS`] parents, and each one's row, read
    /// once per reader however many of its children are asked for, up to
    /// its first child node.
    pub fn address(&mut self, element: NodeId) -> Option<ElementAddress> {
        let CommittedAddresses {
            tree,
            committed,
            ranks,
        } = self;
        let tree: &Tree<DocElement> = tree;
        if !committed.contains(tree, element) {
            return None;
        }
        // An element's kind, a node's ident and a palette's name are the
        // same in every arrangement: no operation changes them.
        let state = |id: NodeId| tree.arena().get(id).map(|node| node.get());
        let kind_of = |id: NodeId| state(id).map(DocElement::kind);
        let found = state(element)?;
        if owned_by_the_map(found.kind()) {
            return Some(ElementAddress::new(found, None, [None; ADDRESS_STEPS]));
        }
        let mut lost = false;
        let (path, node) = address_path(
            element,
            kind_of,
            |id| committed.parent(tree, id),
            |parent, id, _| {
                let row = ranks.entry(parent).or_insert_with(|| {
                    let front = committed.row_front(tree, parent, |e| e.kind() != DocKind::Node);
                    let mut counts: FxHashMap<DocKind, u32> = FxHashMap::default();
                    front
                        .into_iter()
                        .filter_map(|child| {
                            let count = counts.entry(kind_of(child)?).or_default();
                            *count += 1;
                            Some((child, *count - 1))
                        })
                        .collect()
                });
                row.get(&id).copied().unwrap_or_else(|| {
                    lost = true;
                    0
                })
            },
        );
        if lost {
            // The journals say where every element stood; one that is in
            // no row it hung from has no name to give.
            error!("document: {element} is in no row of the committed map");
            return None;
        }
        Some(ElementAddress::new(found, ident_of(state(node)), path))
    }
}
