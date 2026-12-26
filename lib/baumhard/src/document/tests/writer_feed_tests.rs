// SPDX-License-Identifier: MPL-2.0

//! What a change record carries for the projector beside its touches
//! (ruling B7.2 on #241): the resolution input kinds each element the
//! change left in the tree with another value touched
//! ([`ChangeRecord::inputs`](crate::document::writer::feed::ChangeRecord::inputs)),
//! and every parent whose children row it rearranged
//! ([`ChangeRecord::rows`](crate::document::writer::feed::ChangeRecord::rows)).
//! Both are read from the journals the change wrote, in the direction
//! it went. And the address the feed's reader names a committed change by
//! ([`Document::committed_addresses`]), with changes that are not
//! committed on top.
//!
//! Follows the `do_*()` / `test_*()` split (§T2.2): every `do_*` body
//! has a bench entry in `benches/test_bench.rs`.

use crate::arena::NodeId;
use crate::document::deps::InputKind;
use crate::document::element::{DocElement, DocKind};
use crate::document::ids::Document;
use crate::document::mutation::compose::{add_section, create_root, delete, remove, reparent};
use crate::document::mutation::ops::{DocMutation, NodeOp, SectionOp, SpanOp, TextOp};
use crate::document::presentation::parse_presentations;
use crate::document::tests::writer_support::{built, children_of, request, single};
use crate::document::values::{ColorRef, Rgba};
use crate::document::writer::feed::{ChangeRecord, ElementAddress, ADDRESS_STEPS};
use crate::document::writer::transaction::TransactionKind;
use crate::document::writer::{ChangeSource, EditRequest};
use crate::engine::interpolate::Snap;
use crate::engine::journal::Touch;
use crate::engine::key::BranchKey;
use crate::engine::mutator::Mutator;
use crate::engine::structure::StructOp;
use glam::Vec2;
use rustc_hash::{FxHashMap, FxHashSet};

/// The request that colors every span of `spans` `rgba`.
fn color_spans(spans: Vec<NodeId>, rgba: Rgba) -> EditRequest {
    request(
        single(
            DocKind::Span,
            DocMutation::Span(SpanOp::Text(TextOp::SetColor(Some(ColorRef::Rgba(rgba))))),
        ),
        spans,
        "color",
    )
}

/// The `(element, kind)` pairs a record's inputs name, as a set.
fn kinds(record: &ChangeRecord) -> FxHashSet<(NodeId, InputKind)> {
    record.inputs.iter().copied().collect()
}

#[test]
fn test_writer_feed_reports_input_kinds_and_undo_and_redo_report_them_again() {
    do_writer_feed_reports_input_kinds_and_undo_and_redo_report_them_again();
}

/// An edit's record names, for each element it changed, the input kinds
/// it touched: a span's color is its style, a node's palette its binding,
/// and a node's position no input at all, so a drag dirties no
/// resolution. The undo's record and the redo's name the same kinds as
/// the edit's. Which direction each compares its images in is not held
/// here: `inputs_changed` is symmetric in its two images, so no
/// assertion could tell (`feed::field_inputs`).
pub fn do_writer_feed_reports_input_kinds_and_undo_and_redo_report_them_again() {
    let (mut doc, ids) = built();
    let edit = EditRequest::new(
        [
            color_spans(vec![ids.a_title_span], Rgba::opaque(1, 2, 3)),
            request(
                single(DocKind::Node, DocMutation::Node(NodeOp::SetPalette(None))),
                vec![ids.a],
                "unbind",
            ),
            request(
                single(
                    DocKind::Node,
                    DocMutation::Node(NodeOp::Nudge(Vec2::new(5.0, 0.0))),
                ),
                vec![ids.d],
                "nudge",
            ),
        ]
        .into_iter()
        .flat_map(|req| req.steps)
        .collect(),
        "three",
    );
    doc.apply(edit, ChangeSource::Action).unwrap();
    let expected: FxHashSet<_> = [
        (ids.a_title_span, InputKind::Style),
        (ids.a, InputKind::PaletteBinding),
    ]
    .into_iter()
    .collect();
    let records = doc.take_changes();
    assert_eq!(records.len(), 1);
    assert!(
        records[0].touched.contains(&(ids.d, Touch::Field)),
        "the nudge is a touch: the fixture moved d"
    );
    assert_eq!(
        kinds(&records[0]),
        expected,
        "a color is style, a palette a binding, a position no input"
    );
    assert!(records[0].rows.is_empty(), "no row was rearranged");

    doc.undo().unwrap();
    let records = doc.take_changes();
    assert_eq!(records[0].source, ChangeSource::Undo);
    assert_eq!(
        kinds(&records[0]),
        expected,
        "the undo reports the kinds the edit did"
    );
    doc.redo().unwrap();
    let records = doc.take_changes();
    assert_eq!(kinds(&records[0]), expected, "and so does the redo");
}

#[test]
fn test_writer_feed_says_which_records_committed() {
    do_writer_feed_says_which_records_committed();
}

/// A record says whether it is a committed change: an apply, a commit,
/// an undo and a redo are; a stage, an apply into a base and a cancel are
/// not, though a stage after an apply carries the same revision.
///
/// Control, seen red: with every record marked committed, the stage's is.
pub fn do_writer_feed_says_which_records_committed() {
    let (mut doc, ids) = built();
    let recolor = || color_spans(vec![ids.a_title_span], Rgba::opaque(1, 2, 3));
    let other = || color_spans(vec![ids.b_span], Rgba::opaque(4, 5, 6));
    let committed = |doc: &mut crate::document::ids::Document| -> Vec<bool> {
        doc.take_changes().iter().map(|record| record.committed).collect()
    };
    doc.apply(recolor(), ChangeSource::Action).unwrap();
    let tx = doc
        .begin(ChangeSource::Input, TransactionKind::Interactive)
        .unwrap();
    doc.stage(&tx, other()).unwrap();
    let records = doc.take_changes();
    assert_eq!(records[0].revision, records[1].revision, "precondition");
    assert_eq!(
        records.iter().map(|record| record.committed).collect::<Vec<_>>(),
        [true, false]
    );
    doc.apply_in(&tx, recolor()).unwrap();
    assert!(committed(&mut doc).iter().all(|&c| !c), "into the base");
    doc.cancel(tx);
    assert!(committed(&mut doc).iter().all(|&c| !c), "the cancel");
    let tx = doc
        .begin(ChangeSource::Input, TransactionKind::Interactive)
        .unwrap();
    doc.stage(&tx, other()).unwrap();
    doc.take_changes();
    assert!(doc.commit(tx).is_some());
    assert_eq!(committed(&mut doc), [true]);
    doc.undo().unwrap();
    assert_eq!(committed(&mut doc), [true]);
    doc.redo().unwrap();
    assert_eq!(committed(&mut doc), [true]);
}

#[test]
fn test_writer_feed_a_stage_replacing_a_stage_reports_both_journals() {
    do_writer_feed_a_stage_replacing_a_stage_reports_both_journals();
}

/// A stage replaces the one before it: its record names what the earlier
/// stage's journal took back and what its own journal wrote, so a reader
/// re-resolves the span the first stage colored as well as the span the
/// second one does.
pub fn do_writer_feed_a_stage_replacing_a_stage_reports_both_journals() {
    let (mut doc, ids) = built();
    let tx = doc
        .begin(ChangeSource::Input, TransactionKind::Interactive)
        .unwrap();
    doc.stage(&tx, color_spans(vec![ids.a_title_span], Rgba::opaque(1, 2, 3)))
        .unwrap();
    let first = doc.take_changes();
    assert_eq!(
        kinds(&first[0]),
        [(ids.a_title_span, InputKind::Style)].into_iter().collect(),
        "the first stage colors the title span"
    );
    doc.stage(&tx, color_spans(vec![ids.b_span], Rgba::opaque(4, 5, 6)))
        .unwrap();
    let second = doc.take_changes();
    assert_eq!(second.len(), 1, "one record for the second stage");
    assert_eq!(
        kinds(&second[0]),
        [
            (ids.a_title_span, InputKind::Style),
            (ids.b_span, InputKind::Style)
        ]
        .into_iter()
        .collect(),
        "the span taken back and the span colored"
    );
    doc.cancel(tx);
}

#[test]
fn test_writer_feed_removing_a_first_section_reports_its_nodes_row() {
    do_writer_feed_removing_a_first_section_reports_its_nodes_row();
}

/// Removing a node's first section rearranges the node's row — its
/// second section is now its first, and takes the palette's title color —
/// so the record names the node among its rows, though the node's own
/// value did not change. The undo, which puts the section back, names it
/// too.
pub fn do_writer_feed_removing_a_first_section_reports_its_nodes_row() {
    let (mut doc, ids) = built();
    let remove = request(
        crate::document::mutation::ops::DocMutatorTree::new_with(Mutator::new_structure(
            StructOp::Remove,
            BranchKey::new(DocKind::Section, 0),
        )),
        vec![ids.a_title],
        "remove the title",
    );
    doc.apply(remove, ChangeSource::Action).unwrap();
    let records = doc.take_changes();
    assert!(
        records[0].touched.contains(&(ids.a_title, Touch::Removed)),
        "the fixture removed the title"
    );
    assert!(
        !records[0].touched.iter().any(|&(id, _)| id == ids.a),
        "the node itself is not touched: only its row says what changed"
    );
    assert!(records[0].rows.contains(&ids.a), "a's row: {:?}", records[0].rows);
    doc.undo().unwrap();
    let records = doc.take_changes();
    assert!(
        records[0].rows.contains(&ids.a),
        "the undo puts the title back into a's row"
    );
}

#[test]
fn test_writer_feed_a_move_reports_both_parents() {
    do_writer_feed_a_move_reports_both_parents();
}

/// Re-parenting `c` from `b` to `d` rearranges both rows, and the record
/// names both parents; the undo moves it back and names them again.
pub fn do_writer_feed_a_move_reports_both_parents() {
    let (mut doc, ids) = built();
    let steps = reparent(&doc, &[ids.c], ids.d).unwrap();
    doc.apply(EditRequest::new(steps, "move c"), ChangeSource::Action)
        .unwrap();
    let records = doc.take_changes();
    assert!(
        records[0].touched.contains(&(ids.c, Touch::Moved)),
        "the fixture re-parented c"
    );
    let rows: FxHashSet<NodeId> = records[0].rows.iter().copied().collect();
    assert!(
        rows.contains(&ids.b) && rows.contains(&ids.d),
        "the old parent and the new: {rows:?}"
    );
    doc.undo().unwrap();
    let records = doc.take_changes();
    let rows: FxHashSet<NodeId> = records[0].rows.iter().copied().collect();
    assert!(
        rows.contains(&ids.b) && rows.contains(&ids.d),
        "both again on the way back: {rows:?}"
    );
}

#[test]
fn test_writer_feed_a_move_and_a_restyle_in_one_request_report_the_style() {
    do_writer_feed_a_move_and_a_restyle_in_one_request_report_the_style();
}

/// Re-parenting `c` and setting its text size in one request leaves `c`
/// re-parented ([`Touch::Moved`]) with another value: its record names
/// its style (ruling B7.5 on #241), and so do the undo's and the redo's. The move alone names no style of `c`: the
/// control that the kind comes from the restyle, not from the move.
pub fn do_writer_feed_a_move_and_a_restyle_in_one_request_report_the_style() {
    use crate::document::values::FontSize;
    let (mut doc, ids) = built();
    let mut steps = reparent(&doc, &[ids.c], ids.d).unwrap();
    steps.extend(
        request(
            single(
                DocKind::Node,
                DocMutation::Node(NodeOp::Text(TextOp::SetSize(Some(FontSize::Pt(40.0))))),
            ),
            vec![ids.c],
            "restyle",
        )
        .steps,
    );
    doc.apply(
        EditRequest::new(steps, "move and restyle c"),
        ChangeSource::Action,
    )
    .unwrap();
    let records = doc.take_changes();
    assert!(
        records[0].touched.contains(&(ids.c, Touch::Moved)),
        "the fixture re-parented c"
    );
    assert!(
        kinds(&records[0]).contains(&(ids.c, InputKind::Style)),
        "a re-parented element's restyle is reported: {:?}",
        records[0].inputs
    );
    doc.undo().unwrap();
    let records = doc.take_changes();
    assert!(
        kinds(&records[0]).contains(&(ids.c, InputKind::Style)),
        "and by its undo"
    );
    doc.redo().unwrap();
    let records = doc.take_changes();
    assert!(
        kinds(&records[0]).contains(&(ids.c, InputKind::Style)),
        "and by its redo"
    );

    // The control: the move alone.
    let (mut doc, ids) = built();
    let steps = reparent(&doc, &[ids.c], ids.d).unwrap();
    doc.apply(EditRequest::new(steps, "move c"), ChangeSource::Action)
        .unwrap();
    let records = doc.take_changes();
    assert!(
        !kinds(&records[0]).contains(&(ids.c, InputKind::Style)),
        "a move alone changes no style of c: {:?}",
        records[0].inputs
    );
}

/// The address of every element of `doc`, counted out from the root of a
/// document with nothing open and nothing playing: what an address is,
/// read from nothing the reader under test uses.
fn counted_addresses(doc: &Document) -> Vec<(NodeId, ElementAddress)> {
    let mut out = Vec::new();
    let no_path: Vec<(DocKind, u32)> = Vec::new();
    let mut pending = vec![(doc.root(), None, no_path)];
    while let Some((id, node, path)) = pending.pop() {
        let mut counts: FxHashMap<DocKind, u32> = FxHashMap::default();
        for child in doc.children(id) {
            let element = doc.get(child).unwrap();
            let count = counts.entry(element.kind()).or_default();
            let (node, path) = match (element, node) {
                (DocElement::Node(data), _) => (Some(data.ident), Vec::new()),
                (_, None) => (None, Vec::new()),
                (_, Some(_)) => {
                    let mut path = path.clone();
                    path.push((element.kind(), *count));
                    (node, path)
                }
            };
            *count += 1;
            pending.push((child, node, path));
        }
        let mut steps = [None; ADDRESS_STEPS];
        for (at, &step) in path.iter().enumerate() {
            steps[at] = Some(step);
        }
        let element = doc.get(id).unwrap();
        let address = ElementAddress {
            node,
            kind: element.kind(),
            path: steps,
            palette: match element {
                DocElement::Palette(palette) => Some(palette.name.to_string()),
                _ => None,
            },
        };
        out.push((id, address));
    }
    out
}

/// The steps that put the section `id` on `channel`.
fn channel_step(id: NodeId, channel: usize) -> EditRequest {
    request(
        single(
            DocKind::Section,
            DocMutation::Section(SectionOp::SetChannel(channel)),
        ),
        vec![id],
        "channel",
    )
}

#[test]
fn test_writer_feed_addresses_are_of_the_committed_map() {
    do_writer_feed_addresses_are_of_the_committed_map();
}

/// Every element of the map keeps the address it has in the committed
/// map while a transaction and a presentation rearrange the tree on top
/// of it: a base call that puts the first section behind the second and
/// one that removes the second, a stage that moves a node with its links
/// to another parent and creates a node, an animated stage of a delete on
/// both sides of its snap, a presentation that moves the section `a_body`
/// before `a_title`, and them together. An element that is not committed
/// has no address. Once committed, the addresses are those of the new
/// arrangement, and the removed ones have none.
///
/// Controls, each seen red: with the base calls, the stage or the
/// presentations left out of the reader; with the newest journal read
/// back last.
pub fn do_writer_feed_addresses_are_of_the_committed_map() {
    let (mut doc, ids) = built();
    let committed = counted_addresses(&doc);
    assert_eq!(
        committed.len(),
        doc.root().descendants(doc.tree().arena()).count()
    );
    let holds = |doc: &Document, committed: &[(NodeId, ElementAddress)], case: &str| {
        let mut names = doc.committed_addresses();
        for (id, address) in committed {
            assert_eq!(names.address(*id).as_ref(), Some(address), "{case}: {id}");
        }
        let known: FxHashSet<NodeId> = committed.iter().map(|&(id, _)| id).collect();
        let mut more = 0;
        for id in doc.root().descendants(doc.tree().arena()) {
            if !known.contains(&id) {
                assert_eq!(names.address(id), None, "{case}: {id} is not committed");
                more += 1;
            }
        }
        more
    };
    assert_eq!(holds(&doc, &committed, "as loaded"), 0);

    let turn = parse_presentations(
        r#"{"presentations":[{"id":"turn","name":"T","play":"hold","target":"sections",
"filter":{"fields":[[{"channel":0},{"Equals":false}]]},"mutations":[{"section":{"set_channel":7}}]}]}"#,
    )
    .unwrap()
    .remove(0);
    doc.start_presentation(&turn, &[ids.a], 0.0).unwrap();
    assert_eq!(
        children_of(&doc, ids.a, DocKind::Section),
        [ids.a_body, ids.a_title],
        "precondition: the presentation turned the sections round"
    );
    assert_eq!(holds(&doc, &committed, "a presentation"), 0);

    let tx = doc
        .begin(ChangeSource::Input, TransactionKind::Interactive)
        .unwrap();
    doc.apply_in(&tx, channel_step(ids.a_title, 5)).unwrap();
    holds(&doc, &committed, "a base call");
    let steps = remove(&doc, DocKind::Section, &[ids.a_body]).unwrap();
    doc.apply_in(&tx, EditRequest::new(steps, "remove")).unwrap();
    holds(&doc, &committed, "two base calls");
    let mut steps = reparent(&doc, &[ids.b], ids.d).unwrap();
    steps.extend(create_root(&doc, Vec2::ZERO).unwrap());
    doc.stage(&tx, EditRequest::new(steps, "move")).unwrap();
    assert!(
        holds(&doc, &committed, "a stage on them") > 0,
        "precondition: the stage put elements in"
    );
    doc.stop_presentation("turn", &[ids.a], 1.0);
    doc.tick_presentations(1.0);
    holds(&doc, &committed, "the transaction alone");
    doc.commit(tx).unwrap();
    let after = counted_addresses(&doc);
    assert_ne!(after, committed, "precondition: the commit rearranged the map");
    assert_eq!(holds(&doc, &after, "committed"), 0);
    let mut names = doc.committed_addresses();
    assert_eq!(names.address(ids.a_body), None, "removed for good");
    assert_eq!(names.address(ids.a_body_span), None, "and what it held");

    doc.undo().unwrap();
    let tx = doc.begin(ChangeSource::Edit, TransactionKind::Animated).unwrap();
    let steps = delete(&doc, &[ids.c, ids.d]).unwrap();
    doc.stage(&tx, EditRequest::new(steps, "delete")).unwrap();
    for (t, removed) in [(0.5, false), (1.0, true), (0.25, false)] {
        doc.stage_progress(&tx, t, Snap::End).unwrap();
        assert_eq!(!doc.tree().contains(ids.portal), removed, "precondition: at {t}");
        assert_eq!(holds(&doc, &committed, "an animated stage"), 0);
    }
    doc.cancel(tx);
    assert_eq!(holds(&doc, &committed, "canceled"), 0);
}

#[test]
fn test_writer_feed_a_transactions_removals_are_named_before_it() {
    do_writer_feed_a_transactions_removals_are_named_before_it();
}

/// A transaction of several parts is one change of the map, so its
/// commit's record names what left by the address it had **before the
/// transaction**, not before the part that took it out; so do its redo
/// and, from the other side, its undo. What one part put in and a later
/// one took out was in no committed map, and none of the three names it.
/// Checked against the addresses counted in the map on either side.
///
/// Each record says it rearranged rows, which a commit that changes a
/// value alone, and one that moves a section to a channel that keeps its
/// place, do not.
///
/// Controls, each seen red: with each part's removals named before that
/// part, the second section is listed as the first; with what the map did
/// not hold kept, the added section is listed; with an undo's removals
/// named journal by journal, it is listed too; with a redo's, the second
/// section is listed as the first; with `rearranged` read from the kinds
/// of touch, a section moved behind another rearranges nothing.
pub fn do_writer_feed_a_transactions_removals_are_named_before_it() {
    type Part = fn(&Document, [NodeId; 3], &[NodeId]) -> EditRequest;
    let remove_one: Part =
        |doc, own, _| EditRequest::new(remove(doc, DocKind::Section, &[own[0]]).unwrap(), "remove one");
    let remove_two: Part =
        |doc, own, _| EditRequest::new(remove(doc, DocKind::Section, &[own[1]]).unwrap(), "remove two");
    let behind: Part = |_, own, _| channel_step(own[0], 8);
    let add: Part = |doc, own, _| EditRequest::new(add_section(doc, own[2], None, &[]).unwrap(), "add");
    let remove_added: Part = |doc, _, added| {
        EditRequest::new(
            remove(doc, DocKind::Section, &[added[0]]).unwrap(),
            "remove the new",
        )
    };
    let delete_node: Part = |doc, own, _| EditRequest::new(delete(doc, &[own[2]]).unwrap(), "delete");
    // The base calls and, last, the stage; and how many elements the
    // commit and the undo each remove from the map.
    let cases: [(&[Part], [usize; 2]); 7] = [
        (&[remove_one, remove_two], [4, 0]),
        (&[behind, remove_two], [2, 0]),
        (&[add, remove_added], [0, 0]),
        (&[add, remove_one], [2, 1]),
        (&[add, add], [0, 2]),
        (&[add, remove_added, remove_one, remove_two], [4, 0]),
        (&[remove_one, delete_node], [33, 0]),
    ];
    for (at, (parts, leaving)) in cases.into_iter().enumerate() {
        let (mut doc, ids) = built();
        let own = [ids.a_title, ids.a_body, ids.a];
        let mut committed = counted_addresses(&doc);
        let first = committed.clone();
        doc.take_changes();
        let tx = doc
            .begin(ChangeSource::Input, TransactionKind::Interactive)
            .unwrap();
        for (i, part) in parts.iter().enumerate() {
            let added: Vec<NodeId> = children_of(&doc, ids.a, DocKind::Section)
                .into_iter()
                .filter(|id| !first.iter().any(|(known, _)| known == id))
                .collect();
            let req = part(&doc, own, &added);
            if i + 1 < parts.len() {
                doc.apply_in(&tx, req).unwrap();
            } else {
                doc.stage(&tx, req).unwrap();
            }
        }
        doc.take_changes();
        doc.commit(tx).unwrap();
        let mut step = |doc: &mut Document, what: &str| {
            let after = counted_addresses(doc);
            let held: FxHashSet<NodeId> = after.iter().map(|&(id, _)| id).collect();
            let expected: FxHashMap<NodeId, ElementAddress> = std::mem::replace(&mut committed, after)
                .into_iter()
                .filter(|(id, _)| !held.contains(id))
                .collect();
            let records = doc.take_changes();
            assert_eq!(records.len(), 1, "case {at}: {what}");
            assert!(records[0].rearranged, "case {at}: {what}");
            let listed = records[0].removed.len();
            let removed: FxHashMap<NodeId, ElementAddress> = records[0].removed.iter().cloned().collect();
            assert_eq!(removed, expected, "case {at}: {what}");
            assert_eq!(listed, expected.len(), "case {at}: {what}: each once");
            listed
        };
        let removed = step(&mut doc, "the commit");
        assert_eq!(removed, leaving[0], "precondition: case {at}");
        doc.undo().unwrap();
        assert_eq!(step(&mut doc, "the undo"), leaving[1], "precondition: case {at}");
        doc.redo().unwrap();
        assert_eq!(step(&mut doc, "the redo"), removed, "case {at}");
    }

    let (mut doc, ids) = built();
    for (req, rearranged) in [
        (color_spans(vec![ids.a_title_span], Rgba::opaque(1, 2, 3)), false),
        (channel_step(ids.a_body, 6), false),
        (channel_step(ids.a_title, 7), true),
    ] {
        let tx = doc
            .begin(ChangeSource::Input, TransactionKind::Interactive)
            .unwrap();
        doc.stage(&tx, req).unwrap();
        doc.commit(tx).unwrap();
        doc.undo().unwrap();
        doc.redo().unwrap();
        let records = doc.take_changes();
        let committed: Vec<bool> = records
            .iter()
            .filter(|record| record.committed)
            .map(|record| record.rearranged)
            .collect();
        assert_eq!(committed, [rearranged; 3]);
    }
}
