// SPDX-License-Identifier: MPL-2.0

//! The change feed: one [`ChangeRecord`]
//! per change the writer makes, drained by
//! [`Document::take_changes`](crate::document::ids::Document::take_changes).
//!
//! A record names what changed — every element the change touched, with
//! how — and nothing about values: whoever reads the feed reads the
//! document as it now stands for each touched element (the projector,
//! V1-B7). An element that left the tree cannot be read any more, so a
//! record also carries the [address](crate::document::writer::feed::ElementAddress)
//! each removed element had, captured when it left; that is what the IPC
//! event stream reports it by (V1-E2).
//!
//! **What changed for the readers rides along** (ruling B7.2 on #241). A
//! reader of the current state cannot tell which of an element's
//! resolution inputs a change touched, nor which parent a removed
//! subtree hung from, and the projector needs both: it re-resolves only
//! the readers of what changed
//! ([`inputs_changed`](crate::document::deps::inputs_changed)), and a children row
//! that gained or lost an element (which section is a node's first)
//! dirties the readers of that row. So a record also carries
//! [`inputs`](crate::document::writer::feed::ChangeRecord::inputs) and
//! [`rows`](crate::document::writer::feed::ChangeRecord::rows), read from
//! the journals' own images and positions by
//! `effects` — never from the
//! document, which it is not given.

use crate::arena::NodeId;
use crate::document::deps::{inputs_changed, InputKind};
use crate::document::element::{DocElement, DocKind};
use crate::document::ids::NodeIdent;
use crate::document::writer::{ChangeSource, Revision};
use crate::engine::journal::{Journal, Touch};
use crate::engine::tree::Tree;
use rustc_hash::FxHashMap;

/// One change the writer made: an apply, a stage, a commit, a cancel,
/// a base call of a transaction, an interpolation step of an animated
/// one, an undo or a redo.
#[derive(Clone, Debug, PartialEq)]
pub struct ChangeRecord {
    /// Who made it. An undo is [`ChangeSource::Undo`] and a redo
    /// [`ChangeSource::Redo`], whoever asked for them; a transaction's
    /// records carry the source it was begun with.
    pub source: ChangeSource,
    /// The document's revision once the change was made. A stage, a
    /// cancel and a base call leave it where it was; an apply, a commit,
    /// an undo and a redo advance it.
    pub revision: Revision,
    /// Whether this records a committed change of the map: an apply, a
    /// commit, an undo or a redo. `false` for a stage, an apply into an
    /// open transaction's base, a cancel and a presentation's write. The
    /// revision cannot say it: a stage carries the current one, which a
    /// commit earlier in the same span of records may have advanced.
    pub committed: bool,
    /// Every element the change touched, with what happened to it, in the
    /// direction the change went: an element an undo takes out of the
    /// tree is [`Touch::Removed`], one it puts back
    /// [`Touch::Inserted`]. An element is named once per journal the
    /// change wrote, so a change that writes several — a commit, the undo
    /// of a transaction, a stage that replaces an earlier one — can name
    /// it more than once.
    pub touched: Vec<(NodeId, Touch)>,
    /// Every element the change took out of the tree, each once, with the
    /// address it had there. A committed change is one change however many
    /// parts it was made in — a transaction's commit, its undo, its redo —
    /// so its removals are named in the committed map **before all of
    /// it**, and an element one part put in and a later part took out is
    /// in no committed map and not named.
    pub removed: Vec<(NodeId, ElementAddress)>,
    /// Whether the change rearranged any row
    /// ([`Journal::rearranges`]): it inserted, removed or re-parented an
    /// element, or gave one another place among its siblings. While this
    /// is `false`, every [`ElementAddress`] read before the change is
    /// still its element's after it.
    pub rearranged: bool,
    /// For every element the change left in the tree with both images —
    /// changed in place ([`Touch::Field`]) or re-parented
    /// ([`Touch::Moved`]), which can change its fields in the same journal
    /// (ruling B7.5 on #241) — each kind of resolution input the change
    /// touched: [`inputs_changed`] of its image before the change and its
    /// image after, in the direction the change went (an undo compares
    /// the edit's after-image with its before-image). An inserted element
    /// has no earlier reader and a removed one no later one, so neither is
    /// named here. An element named once per journal the change wrote can
    /// be named once per journal here.
    pub inputs: Vec<(NodeId, InputKind)>,
    /// Every element whose children row the change rearranged: the parent
    /// before and the parent after of each element the change inserted,
    /// removed or re-parented — of a subtree, its top's, the elements
    /// under it keeping their parents. A parent that is both is named once
    /// per element. A move that keeps its parent is a field change of its
    /// key, not a row here: it arrives in [`Self::inputs`] as
    /// [`InputKind::ParentRow`].
    pub rows: Vec<NodeId>,
}

/// What `journal`, written forward — or backward when `back` — changed
/// for the readers of the document: the input kinds of each element it
/// left in the tree with both images, changed or re-parented, appended to
/// `inputs`, and every
/// parent whose row it rearranged, appended to `rows`
/// ([`ChangeRecord::inputs`], [`ChangeRecord::rows`]).
///
/// Reads the journal alone — its images and its positions. It is not
/// given the document, so a record costs no walk of it, whatever the
/// document's size (ruling B7.2 on #241). Cost: O(the journal's
/// touches), each a hash lookup or two and one [`inputs_changed`] of two
/// images. No clone.
pub(super) fn effects(
    journal: &Journal<DocElement>,
    back: bool,
    inputs: &mut Vec<(NodeId, InputKind)>,
    rows: &mut Vec<NodeId>,
) {
    for (id, touch) in journal.touched() {
        if matches!(touch, Touch::Field | Touch::Moved) {
            field_inputs(journal, id, back, inputs);
        }
        if let Some((before, after)) = journal.parents(id) {
            rows.extend(before);
            if after != before {
                rows.extend(after);
            }
        }
    }
}

/// The input kinds a change to `id` touched, from `journal`'s two images
/// of it in the direction `back` names, appended to `inputs`. Nothing for
/// an element the journal holds no images of. O(1); no clone.
///
/// The direction is carried for the ruling's contract (B7.2): an undo
/// compares the edit's after-image with its before-image. While
/// [`inputs_changed`] is symmetric in its two images no reader can tell
/// the two directions apart, so no test can observe it; an input kind
/// that is not symmetric would make it observable.
pub(in crate::document) fn field_inputs(
    journal: &Journal<DocElement>,
    id: NodeId,
    back: bool,
    inputs: &mut Vec<(NodeId, InputKind)>,
) {
    let (Some(before), Some(after)) = (journal.before(id), journal.after(id)) else {
        return;
    };
    let (from, to) = if back { (after, before) } else { (before, after) };
    inputs.extend(inputs_changed(from, to).map(|kind| (id, kind)));
}

/// The most steps lie between a node and an element of it: a link, one
/// of its portal ends, that end's label, a span of it.
pub const ADDRESS_STEPS: usize = 4;

/// Where an element is, as its names go: the node it belongs to, and the
/// way down from that node to it. A record keeps the one each removed
/// element had before it left; [`Document::committed_addresses`] reads
/// the one an element has in the committed map.
///
/// [`Document::committed_addresses`]: crate::document::ids::Document::committed_addresses
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ElementAddress {
    /// The id of the node it belongs to — for a node, its own id;
    /// `None` for an element of the map's own row (the theme, a palette,
    /// the defaults).
    pub node: Option<NodeIdent>,
    /// What it is.
    pub kind: DocKind,
    /// The elements on the way down from the node to it, itself last:
    /// each one's kind and its place among the siblings of that kind
    /// under its parent, counted from `0`. Filled from the front; empty
    /// for a node and for an element of the map's own row (ruling E2.1
    /// on #254).
    pub path: [Option<(DocKind, u32)>; ADDRESS_STEPS],
    /// A palette's name; `None` for every other kind.
    pub palette: Option<String>,
}

impl ElementAddress {
    /// The address of `element`, reached from the node `node` names by
    /// `path`.
    pub(super) fn new(
        element: &DocElement,
        node: Option<NodeIdent>,
        path: [Option<(DocKind, u32)>; ADDRESS_STEPS],
    ) -> Self {
        ElementAddress {
            node,
            kind: element.kind(),
            path,
            palette: match element {
                DocElement::Palette(palette) => Some(palette.name.to_string()),
                _ => None,
            },
        }
    }
}

/// Whether an element of `kind` stands in the map's own row, or is the
/// map: no node owns it.
pub(super) fn owned_by_the_map(kind: DocKind) -> bool {
    matches!(
        kind,
        DocKind::Map | DocKind::Theme | DocKind::Palette | DocKind::Defaults
    )
}

/// Where the rows that removed elements are read from.
pub(super) enum Arrangement<'j> {
    /// The tree as it stands: the elements are still in it, about to be
    /// taken out by a revert, a replay or an interpolation step.
    Current,
    /// The arrangement before `journal`, which the tree has just left:
    /// a request's journal, closed with its removals done.
    Before(&'j Journal<DocElement>),
}

/// The address of each of `leaving` — elements in `tree` in the
/// arrangement `rows` names, in pre-order, as a journal's touches name
/// them — in that arrangement, the ranks of the element's ancestors
/// within its node read there too.
///
/// Cost: per element, one climb to the node it belongs to
/// ([`address_path`]), at most [`ADDRESS_STEPS`] parents and never per
/// level of the tree (§20 rule 11) — and, for an element other than a
/// node, it and each ancestor below its node are ranked by walking back
/// through the siblings of their own kind alone, each walked through once
/// per call however many leave together (a memo of the ranks found)
/// ([`RowsBefore::prev`](crate::engine::journal::RowsBefore::prev) in the arrangement before a journal, the arena
/// otherwise). No row is read whole, and a walk never steps over a
/// node's child nodes, which come after everything else in its row: the
/// work is the journal's, and the same-kind run of each element ranked.
/// Allocates the result and each rank.
pub(super) fn addresses(
    tree: &Tree<DocElement>,
    leaving: impl IntoIterator<Item = NodeId>,
    rows: Arrangement<'_>,
) -> Vec<(NodeId, ElementAddress)> {
    let arena = tree.arena();
    let journal = match rows {
        Arrangement::Current => None,
        Arrangement::Before(journal) => Some(journal),
    };
    let reader = journal.map(Journal::rows_before);
    // The element at `id` in the arrangement read: the journal's
    // before-image when it changed it, the arena's otherwise.
    let state = |id: NodeId| -> Option<&DocElement> {
        journal
            .and_then(|journal| journal.before(id))
            .or_else(|| arena.get(id).map(|node| node.get()))
    };
    // Where `id` hung in that arrangement: its parent in the arena, or —
    // at the top of a subtree the journal took out — the parent the
    // journal recorded.
    let parent_of = |id: NodeId| -> Option<NodeId> {
        arena.node(id)?.parent().or_else(|| {
            journal
                .and_then(|journal| journal.parents(id))
                .and_then(|(before, _)| before)
        })
    };
    // The sibling right before `id` under `parent`, in the arrangement
    // read.
    let prev = |parent: NodeId, id: NodeId| -> Option<NodeId> {
        #[cfg(test)]
        steps::count();
        match &reader {
            Some(reader) => reader.prev(tree, parent, id),
            None => arena.node(id)?.previous_sibling(),
        }
    };
    // The rank of every sibling this call has walked through, and the
    // siblings of the walk under way.
    let mut ranks: FxHashMap<NodeId, u32> = FxHashMap::default();
    let mut passed: Vec<NodeId> = Vec::new();
    // A row is sorted by key, kind first, so the siblings of one kind
    // are a run, and a rank is the distance back to the run's start.
    // Walk back to it, or to a sibling this call has ranked already,
    // then rank every sibling passed.
    let mut rank = |parent: NodeId, id: NodeId, kind: DocKind| -> u32 {
        if let Some(&rank) = ranks.get(&id) {
            return rank;
        }
        passed.clear();
        let mut at = id;
        let mut base = 0;
        loop {
            passed.push(at);
            match prev(parent, at).filter(|&b| state(b).map(DocElement::kind) == Some(kind)) {
                Some(before) => match ranks.get(&before) {
                    Some(&rank) => {
                        base = rank + 1;
                        break;
                    }
                    None => at = before,
                },
                None => break,
            }
        }
        let mut found = base;
        for &sibling in passed.iter().rev() {
            ranks.insert(sibling, found);
            found += 1;
        }
        found - 1
    };
    let mut out = Vec::new();
    for id in leaving {
        let Some(element) = state(id) else {
            continue;
        };
        // The map's own row has no way down from a node.
        let address = if owned_by_the_map(element.kind()) {
            ElementAddress::new(element, None, [None; ADDRESS_STEPS])
        } else {
            let (path, node) = address_path(id, |at| state(at).map(DocElement::kind), parent_of, &mut rank);
            ElementAddress::new(element, ident_of(state(node)), path)
        };
        out.push((id, address));
    }
    out
}

/// The ident of `element` when it is a node.
pub(super) fn ident_of(element: Option<&DocElement>) -> Option<NodeIdent> {
    element.and_then(DocElement::as_node).map(|node| node.ident)
}

/// The [`path`](ElementAddress::path) of the element at `id`, which a
/// node owns, and that node: the kind and rank of each element on the
/// way down from the node to `id`, `id` included, and nothing for a node
/// itself.
///
/// It climbs from `id` and stops at the owning node, so **it reads at
/// most [`ADDRESS_STEPS`] parents**, one per step of the path, however
/// deep that node sits. No element is further below its node than that:
/// the shape rules' longest chain is a portal link, one of its ends, the
/// end's label and the label's span.
///
/// `kind_of`, `parent_of` and `rank` read the arrangement the address is
/// of.
pub(super) fn address_path(
    id: NodeId,
    kind_of: impl Fn(NodeId) -> Option<DocKind>,
    parent_of: impl Fn(NodeId) -> Option<NodeId>,
    mut rank: impl FnMut(NodeId, NodeId, DocKind) -> u32,
) -> ([Option<(DocKind, u32)>; ADDRESS_STEPS], NodeId) {
    let mut path = [None; ADDRESS_STEPS];
    let mut depth = 0;
    let mut here = id;
    while depth < ADDRESS_STEPS {
        let Some(kind) = kind_of(here).filter(|&kind| kind != DocKind::Node) else {
            break;
        };
        #[cfg(test)]
        steps::count_parent();
        let Some(parent) = parent_of(here) else {
            break;
        };
        path[depth] = Some((kind, rank(parent, here, kind)));
        depth += 1;
        here = parent;
    }
    // A climb that stopped short of the node would leave a path that
    // looks like a name and is not the element's.
    debug_assert!(
        kind_of(here) == Some(DocKind::Node),
        "a climb from {id} ended below its node"
    );
    path[..depth].reverse();
    (path, here)
}

/// `touch` as seen from the other side of its journal: what an undo does
/// to an element the edit inserted is to remove it.
pub(super) fn reversed(touch: Touch) -> Touch {
    match touch {
        Touch::Inserted => Touch::Removed,
        Touch::Removed => Touch::Inserted,
        other => other,
    }
}

/// How many siblings [`addresses`] has stepped back through on this
/// thread, and how many parents its climbs to the owning nodes have
/// read: what the tests that hold it to the journal read. Compiled for
/// tests only.
#[cfg(test)]
pub(crate) mod steps {
    use std::cell::Cell;

    thread_local! {
        static STEPS: Cell<usize> = const { Cell::new(0) };
        static PARENTS: Cell<usize> = const { Cell::new(0) };
    }

    /// One more sibling read.
    pub(super) fn count() {
        STEPS.with(|cell| cell.set(cell.get() + 1));
    }

    /// The siblings read on this thread so far.
    pub(crate) fn taken() -> usize {
        STEPS.with(Cell::get)
    }

    /// One more parent read on the way up to an owning node.
    pub(super) fn count_parent() {
        PARENTS.with(|cell| cell.set(cell.get() + 1));
    }

    /// The parents read on this thread so far by those climbs.
    pub(crate) fn parents() -> usize {
        PARENTS.with(Cell::get)
    }
}
