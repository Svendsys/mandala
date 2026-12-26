// SPDX-License-Identifier: MPL-2.0

//! What the writer's change feed costs, counted rather than timed: a
//! removed element's address is found by walking back through the
//! siblings of its own key, so the work follows the journal and the run
//! the element stood in, never the length of a row, and each sibling is
//! walked through once however many of its run leave together (rule 5,
//! rulings R36 and R37 on #238). A transaction's commit reads the front
//! of a row instead, what stands before the child nodes, once per part
//! that rearranged it. Reads the `cfg(test)` step counters of
//! `document::writer::feed`, of `RowsBefore::prev`'s inner loops and of
//! `ArrangementBefore::row_front`, so
//! these are plain tests (TEST_CONVENTIONS §T2.2, a `cfg(test)` sibling
//! carries no bench row).

use crate::arena::NodeId;
use crate::document::element::{DocElement, DocKind, LinkData};
use crate::document::mutation::compose::{create_root, delete, remove, remove_links};
use crate::document::shape::cardinality;
use crate::document::tests::test_support::{example, path_data, DocumentBuilder};
use crate::document::tests::writer_support::{assert_consistent, children_of};
use crate::document::values::LinkKind;
use crate::document::writer::feed::{steps, ADDRESS_STEPS};
use crate::document::writer::transaction::TransactionKind;
use crate::document::writer::{ChangeSource, EditRequest};
use crate::engine::journal::tests_support::row_steps;
use glam::Vec2;

/// How long the rows are that a change must not read.
const WIDE: usize = 1_000;

/// The siblings `f` made the feed read, and the siblings the reads
/// passed inside `RowsBefore::prev` and `ArrangementBefore::row_front`.
fn steps_of(f: impl FnOnce()) -> usize {
    let before = steps::taken() + row_steps();
    f();
    steps::taken() + row_steps() - before
}

/// A map of two root nodes, the first holding [`WIDE`] line links to the
/// second: one run of one key, [`WIDE`] long.
fn linked() -> (crate::document::ids::Document, NodeId, Vec<NodeId>) {
    let mut builder = DocumentBuilder::new();
    let root = builder.root();
    let holder = builder.node(root);
    let target = builder.node(root);
    let links = (0..WIDE)
        .map(|_| {
            builder.add(
                holder,
                DocElement::Link(LinkData {
                    to: target,
                    kind: LinkKind::Line,
                    path: path_data(),
                }),
            )
        })
        .collect();
    (builder.build().unwrap(), holder, links)
}

/// [`WIDE`] links of one node removed together — in an apply, its redo,
/// a stage, and a delete of the node that holds them and its redo — each
/// cost about one sibling per link: every walk back stops at the link
/// ranked just before it. Without the memo each would walk back to the
/// start of the run, about half a million siblings. Every rank is still
/// the one the link had.
#[test]
fn test_writer_feed_walks_a_long_run_once() {
    let bound = 2 * WIDE + 8;
    let (mut doc, holder, links) = linked();
    let unlink = |links: &[NodeId]| EditRequest::new(vec![remove_links(links.to_vec())], "unlink");

    let applied = steps_of(|| {
        doc.apply(unlink(&links), ChangeSource::Action).unwrap();
    });
    assert!(applied <= bound, "the apply: {applied}");
    let records = doc.take_changes();
    let ranks: Vec<Option<(DocKind, u32)>> = links
        .iter()
        .map(|link| {
            records[0]
                .removed
                .iter()
                .find(|(id, _)| id == link)
                .and_then(|(_, address)| address.path[0])
        })
        .collect();
    assert_eq!(
        ranks,
        (0..WIDE as u32)
            .map(|rank| Some((DocKind::Link, rank)))
            .collect::<Vec<_>>(),
        "each link's own rank"
    );
    doc.undo().unwrap();
    let redone = steps_of(|| {
        doc.redo().unwrap();
    });
    assert!(redone <= bound, "the redo: {redone}");
    doc.undo().unwrap();

    let tx = doc
        .begin(ChangeSource::Input, TransactionKind::Interactive)
        .unwrap();
    let staged = steps_of(|| {
        doc.stage(&tx, unlink(&links)).unwrap();
    });
    assert!(staged <= bound, "the stage: {staged}");
    doc.cancel(tx);

    let deleted = steps_of(|| {
        let steps = delete(&doc, &[holder]).unwrap();
        doc.apply(EditRequest::new(steps, "delete"), ChangeSource::Action)
            .unwrap();
    });
    assert!(deleted <= bound, "the delete: {deleted}");
    doc.undo().unwrap();
    let redone = steps_of(|| {
        doc.redo().unwrap();
    });
    assert!(redone <= bound, "the delete's redo: {redone}");
    assert_consistent(&doc, "after the long runs");
}

/// The elements of the longest chain the shape rules let hang below a
/// node, its child nodes aside: asked of [`cardinality`] for one sample
/// element of each kind, and of each kind of link.
fn longest_chain_below_a_node() -> usize {
    let (builder, ids) = example();
    let tree = builder.tree();
    let samples: Vec<&DocElement> = tree.descendants().map(|id| tree.arena()[id].get()).collect();
    fn below(parent: &DocElement, samples: &[&DocElement]) -> usize {
        DocKind::ALL
            .into_iter()
            .filter(|&kind| kind != DocKind::Node)
            .filter(|&kind| {
                cardinality(parent, true, kind).is_some() || cardinality(parent, false, kind).is_some()
            })
            .flat_map(|kind| {
                let of_kind = samples.iter().filter(move |sample| sample.kind() == kind);
                // A link's row depends on whether it is a line or a
                // portal, so both are asked.
                of_kind.take(if kind == DocKind::Link { usize::MAX } else { 1 })
            })
            .map(|child| 1 + below(child, samples))
            .max()
            .unwrap_or(0)
    }
    below(tree.arena()[ids.a].get(), &samples)
}

/// A removed element's address climbs to its owning node and no
/// further: one parent read per step of its path, at most
/// [`ADDRESS_STEPS`], with the node a thousand child nodes down. No
/// element can be deeper below its node than an address holds, so none
/// is cut short; the deepest, a span in a portal end's label, is among
/// those removed here.
#[test]
fn test_writer_feed_climbs_to_the_owning_node_only() {
    assert_eq!(longest_chain_below_a_node(), ADDRESS_STEPS);

    let mut builder = DocumentBuilder::new();
    let root = builder.root();
    let target = builder.node(root);
    let mut deep = builder.node(root);
    for _ in 0..WIDE {
        deep = builder.node(deep);
    }
    let portal = builder.link(deep, target, LinkKind::Portal);
    let end = portal.children(builder.tree().arena()).next().unwrap();
    builder.span(end, "marker");
    let label = builder.add(end, DocElement::Label(Default::default()));
    let label_span = builder.span(label, "label");
    let mut doc = builder.build().unwrap();

    let before = steps::parents();
    doc.apply(
        EditRequest::new(vec![remove_links(vec![portal])], "unlink"),
        ChangeSource::Action,
    )
    .unwrap();
    let read = steps::parents() - before;

    let records = doc.take_changes();
    let lengths: Vec<usize> = records[0]
        .removed
        .iter()
        .map(|(_, address)| address.path.iter().flatten().count())
        .collect();
    let deepest = records[0]
        .removed
        .iter()
        .find(|(id, _)| *id == label_span)
        .map(|(_, address)| address.path);
    assert_eq!(
        deepest,
        Some([
            Some((DocKind::Link, 0)),
            Some((DocKind::PortalEnd, 0)),
            Some((DocKind::Label, 0)),
            Some((DocKind::Span, 0)),
        ])
    );
    // The link, its two ends, the marker span, the label and its span.
    assert_eq!(lengths.iter().sum::<usize>(), 1 + 2 + 2 + 3 + 3 + 4);
    assert_eq!(read, lengths.iter().sum::<usize>(), "one parent read per step");
}

/// A map of [`WIDE`] root nodes, the first of which holds [`WIDE`]
/// sections and one link to the second.
fn wide() -> (crate::document::ids::Document, Vec<NodeId>, NodeId) {
    let mut builder = DocumentBuilder::new();
    let root = builder.root();
    let nodes: Vec<NodeId> = (0..WIDE).map(|_| builder.node(root)).collect();
    for channel in 0..WIDE {
        builder.section(nodes[0], channel);
    }
    let link = builder.add(
        nodes[0],
        DocElement::Link(LinkData {
            to: nodes[1],
            kind: LinkKind::Line,
            path: path_data(),
        }),
    );
    (builder.build().unwrap(), nodes, link)
}

/// Ranking an element of a node whose row holds a thousand child nodes
/// steps over none of them: they come after everything the node draws
/// (ruling E2.1 on #254). The second of two links behind [`SECTIONS`]
/// sections reads its neighbor and the section before the links' run,
/// neither a section more nor a child node.
#[test]
fn test_writer_feed_never_walks_a_nodes_child_nodes() {
    const SECTIONS: usize = 64;
    let mut builder = DocumentBuilder::new();
    let root = builder.root();
    let holder = builder.node(root);
    let target = builder.node(root);
    for channel in 0..SECTIONS {
        builder.section(holder, channel);
    }
    let links: Vec<NodeId> = (0..2)
        .map(|_| {
            builder.add(
                holder,
                DocElement::Link(LinkData {
                    to: target,
                    kind: LinkKind::Line,
                    path: path_data(),
                }),
            )
        })
        .collect();
    for _ in 0..WIDE {
        builder.node(holder);
    }
    let mut doc = builder.build().unwrap();
    assert_eq!(
        children_of(&doc, holder, DocKind::Node).len(),
        WIDE,
        "precondition"
    );

    let removed = steps_of(|| {
        doc.apply(
            EditRequest::new(vec![remove_links(vec![links[1]])], "unlink"),
            ChangeSource::Action,
        )
        .unwrap();
    });
    assert!(removed <= 2, "the links' own run: {removed}");
    let records = doc.take_changes();
    let address = records[0]
        .removed
        .iter()
        .find(|(id, _)| *id == links[1])
        .map(|(_, address)| address.path[0]);
    assert_eq!(address, Some(Some((DocKind::Link, 1))));
}

/// Deleting one of a thousand root nodes, undoing the create of another,
/// and removing the one link behind a thousand sections each read a
/// sibling or two — a node is named by its id and ranks nothing, and a
/// link's run is one link long — where reading the rows would read a
/// thousand. The precondition is that the rows are that long.
#[test]
fn test_writer_feed_reads_the_run_not_the_row() {
    let (mut doc, nodes, link) = wide();
    assert_eq!(
        children_of(&doc, doc.root(), DocKind::Node).len(),
        WIDE,
        "precondition"
    );
    assert_eq!(
        children_of(&doc, nodes[0], DocKind::Section).len(),
        WIDE,
        "precondition"
    );

    let deleted = steps_of(|| {
        let steps = delete(&doc, &[nodes[WIDE / 2]]).unwrap();
        doc.apply(EditRequest::new(steps, "delete"), ChangeSource::Action)
            .unwrap();
    });
    assert_eq!(deleted, 0, "a removed node ranks nothing");

    let steps = create_root(&doc, Vec2::ZERO).unwrap();
    doc.apply(EditRequest::new(steps, "create"), ChangeSource::Action)
        .unwrap();
    let undone = steps_of(|| {
        doc.undo().unwrap();
    });
    assert!(
        undone <= 1,
        "the undone node's section is first in its row: {undone}"
    );

    let unlinked = steps_of(|| {
        doc.apply(
            EditRequest::new(vec![remove_links(vec![link])], "unlink"),
            ChangeSource::Action,
        )
        .unwrap();
    });
    assert!(unlinked <= 1, "the link is alone in its run: {unlinked}");
    let records = doc.take_changes();
    let address = records
        .last()
        .and_then(|record| record.removed.iter().find(|(id, _)| *id == link))
        .map(|(_, address)| address.path[0]);
    assert_eq!(
        address,
        Some(Some((DocKind::Link, 0))),
        "and its rank is still found"
    );
    assert_consistent(&doc, "after the wide changes");
}

/// Committing a transaction whose base call and stage each took sections
/// out of one node names all of them from one read of what that node's
/// row holds before its thousand child nodes: that front as it stands,
/// and once more per part. Its undo removes nothing and its redo walks
/// back through the sections. None steps over a child node.
///
/// Control, seen red: with the row read whole, the commit steps over
/// three thousand.
#[test]
fn test_writer_feed_a_commits_removals_read_a_rows_front_once() {
    const SECTIONS: usize = 64;
    let mut builder = DocumentBuilder::new();
    let root = builder.root();
    let holder = builder.node(root);
    let sections: Vec<NodeId> = (0..SECTIONS)
        .map(|channel| builder.section(holder, channel))
        .collect();
    for _ in 0..WIDE {
        builder.node(holder);
    }
    let mut doc = builder.build().unwrap();
    let take = |doc: &crate::document::ids::Document, own: &[NodeId]| {
        EditRequest::new(remove(doc, DocKind::Section, own).unwrap(), "remove")
    };
    let tx = doc
        .begin(ChangeSource::Input, TransactionKind::Interactive)
        .unwrap();
    doc.apply_in(&tx, take(&doc, &sections[..10])).unwrap();
    doc.stage(&tx, take(&doc, &sections[20..30])).unwrap();
    doc.take_changes();
    let commit = steps_of(|| {
        doc.commit(tx).unwrap();
    });
    assert!(commit <= 3 * (SECTIONS + 1), "the commit: {commit}");
    let mut named: Vec<Option<(DocKind, u32)>> = doc.take_changes()[0]
        .removed
        .iter()
        .map(|(_, address)| address.path[0])
        .collect();
    named.sort_by_key(|step| step.map(|(_, rank)| rank));
    let expected: Vec<Option<(DocKind, u32)>> = (0..10)
        .chain(20..30)
        .map(|rank| Some((DocKind::Section, rank)))
        .collect();
    assert_eq!(named, expected);
    let undone = steps_of(|| {
        doc.undo().unwrap();
    });
    assert_eq!(undone, 0, "the undo takes nothing out");
    let redone = steps_of(|| {
        doc.redo().unwrap();
    });
    assert!(redone <= SECTIONS, "the redo: {redone}");
}
