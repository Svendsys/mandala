// SPDX-License-Identifier: MPL-2.0

//! The shape rules: the full example passes, and each row of the table
//! is broken once. Each rejection test first checks the row it is about
//! to break is valid — the negative control — then breaks it and
//! expects the error that names the break.

use crate::arena::NodeId;
use crate::document::element::{
    CapData, DocElement, DocKind, FrameData, LabelData, MapData, RingData, ThemeData,
};
use crate::document::shape::{validate_row, validate_shape, Cardinality, RowError, ShapeError};
use crate::document::tests::test_support::{example, span, DocumentBuilder};
use crate::engine::tree::Tree;

/// `validate_shape` at `id` in `builder`'s tree, as the row error it
/// reports for `id` — it never reports one for another element.
fn check(builder: &DocumentBuilder, id: NodeId) -> Result<(), RowError> {
    match validate_shape(builder.tree(), id) {
        Ok(()) => Ok(()),
        Err(ShapeError::Row { element, error }) => {
            assert_eq!(element, id, "the error names the element judged");
            Err(error)
        }
        Err(other) => panic!("not a row error: {other:?}"),
    }
}

/// `child`'s position among `parent`'s children.
fn position(builder: &DocumentBuilder, parent: NodeId, child: NodeId) -> usize {
    parent
        .children(builder.tree().arena())
        .position(|c| c == child)
        .unwrap()
}

#[test]
fn test_document_shape_accepts_the_full_example() {
    do_document_shape_accepts_the_full_example();
}

pub fn do_document_shape_accepts_the_full_example() {
    let (builder, _) = example();
    let kinds: Vec<DocKind> = builder
        .tree()
        .descendants()
        .map(|id| builder.tree().arena()[id].get().kind())
        .collect();
    for kind in DocKind::ALL {
        assert!(
            kinds.contains(&kind),
            "the example must hold a {kind:?}, or it accepts less than it claims"
        );
    }
    for id in builder.tree().descendants() {
        assert_eq!(
            check(&builder, id),
            Ok(()),
            "{:?}",
            builder.tree().arena()[id].get().kind()
        );
    }
    assert!(builder.build().is_ok());
    // The rejection tests below lean on this: they build the example
    // again and use the ids of an earlier build.
    assert_eq!(example().1, example().1);
}

#[test]
fn test_document_shape_map_row() {
    do_document_shape_map_row();
}

/// Map: Theme exactly 1, Palette*, Defaults exactly 1, Node*; nothing
/// else; the root is a map and no other element is.
pub fn do_document_shape_map_row() {
    let (mut builder, ids) = example();
    let root = builder.root();
    assert_eq!(check(&builder, root), Ok(()));

    builder.add(root, DocElement::Theme(ThemeData::default()));
    assert_eq!(
        check(&builder, root),
        Err(RowError::Count {
            kind: DocKind::Theme,
            found: 2,
            allowed: Cardinality::Exactly(1),
        })
    );

    let (mut builder, _) = example();
    let defaults = builder.defaults_id();
    let mut tree = builder.tree().clone();
    tree.remove_subtree(defaults).unwrap();
    assert_eq!(
        validate_shape(&tree, root),
        Err(ShapeError::Row {
            element: root,
            error: RowError::Count {
                kind: DocKind::Defaults,
                found: 0,
                allowed: Cardinality::Exactly(1),
            },
        })
    );

    let section = builder.add(root, DocElement::Section(Default::default()));
    assert_eq!(
        check(&builder, root),
        Err(RowError::ChildNotAllowed {
            parent_kind: DocKind::Map,
            position: position(&builder, root, section),
            child_kind: DocKind::Section,
        })
    );

    let (mut builder, _) = example();
    let inner = builder.add(ids.a, DocElement::Map(MapData::default()));
    assert_eq!(check(&builder, inner), Err(RowError::MapNotRoot));

    let not_a_map: Tree<DocElement> = Tree::new_non_indexed_with(span("x"));
    assert_eq!(
        validate_shape(&not_a_map, not_a_map.root()),
        Err(ShapeError::Row {
            element: not_a_map.root(),
            error: RowError::RootNotMap { kind: DocKind::Span },
        })
    );
}

#[test]
fn test_document_shape_node_row() {
    do_document_shape_node_row();
}

/// Node: Section*, Frame ≤ 1, Connector exactly 1 under a node and none
/// on a root, Link*, Node*.
pub fn do_document_shape_node_row() {
    let (mut builder, ids) = example();
    assert_eq!(check(&builder, ids.a), Ok(()));
    builder.add(ids.a, DocElement::Frame(FrameData::default()));
    assert_eq!(
        check(&builder, ids.a),
        Err(RowError::Count {
            kind: DocKind::Frame,
            found: 2,
            allowed: Cardinality::AtMost(1),
        })
    );

    // A connector on a root node.
    let (mut builder, ids) = example();
    assert_eq!(check(&builder, ids.d), Ok(()));
    let connector = builder.connector(ids.d);
    assert_eq!(
        check(&builder, ids.d),
        Err(RowError::ChildNotAllowed {
            parent_kind: DocKind::Node,
            position: position(&builder, ids.d, connector),
            child_kind: DocKind::Connector,
        })
    );

    // A child node with no connector, and one with two.
    let (builder, ids) = example();
    assert_eq!(check(&builder, ids.c), Ok(()));
    let mut tree = builder.tree().clone();
    tree.remove_subtree(ids.c_connector).unwrap();
    assert_eq!(
        validate_shape(&tree, ids.c),
        Err(ShapeError::Row {
            element: ids.c,
            error: RowError::Count {
                kind: DocKind::Connector,
                found: 0,
                allowed: Cardinality::Exactly(1),
            },
        })
    );
    let (mut builder, ids) = example();
    builder.connector(ids.c);
    assert_eq!(
        check(&builder, ids.c),
        Err(RowError::Count {
            kind: DocKind::Connector,
            found: 2,
            allowed: Cardinality::Exactly(1),
        })
    );

    // A node holding a span.
    let (mut builder, ids) = example();
    let stray = builder.span(ids.d, "stray");
    assert!(matches!(
        check(&builder, ids.d),
        Err(RowError::ChildNotAllowed { position: p, child_kind: DocKind::Span, .. })
            if p == position(&builder, ids.d, stray)
    ));
}

#[test]
fn test_document_shape_section_row() {
    do_document_shape_section_row();
}

/// Section: Span* only.
pub fn do_document_shape_section_row() {
    let (mut builder, ids) = example();
    builder.span(ids.a_title, "another");
    assert_eq!(check(&builder, ids.a_title), Ok(()));
    let ring = builder.add(ids.a_title, DocElement::Ring(RingData::default()));
    assert_eq!(
        check(&builder, ids.a_title),
        Err(RowError::ChildNotAllowed {
            parent_kind: DocKind::Section,
            position: position(&builder, ids.a_title, ring),
            child_kind: DocKind::Ring,
        })
    );
}

#[test]
fn test_document_shape_frame_row() {
    do_document_shape_frame_row();
}

/// Frame: Ring* only.
pub fn do_document_shape_frame_row() {
    let (mut builder, ids) = example();
    builder.add(
        ids.frame,
        DocElement::Ring(RingData {
            channel: 1,
            ..Default::default()
        }),
    );
    assert_eq!(check(&builder, ids.frame), Ok(()));
    let stray = builder.span(ids.frame, "stray");
    assert_eq!(
        check(&builder, ids.frame),
        Err(RowError::ChildNotAllowed {
            parent_kind: DocKind::Frame,
            position: position(&builder, ids.frame, stray),
            child_kind: DocKind::Span,
        })
    );
}

#[test]
fn test_document_shape_span_holder_rows() {
    do_document_shape_span_holder_rows();
}

/// Ring, CapStart, CapEnd, Label: Span* only.
pub fn do_document_shape_span_holder_rows() {
    let (builder, ids) = example();
    let holders = [ids.ring, ids.b_cap, ids.b_label];
    let mut cap_end = None;
    for id in ids.b_connector.children(builder.tree().arena()) {
        if builder.tree().arena()[id].get().kind() == DocKind::CapEnd {
            cap_end = Some(id);
        }
    }
    for holder in holders.into_iter().chain(cap_end) {
        let (mut builder, _) = example();
        builder.span(holder, "fine");
        assert_eq!(check(&builder, holder), Ok(()));
        let label = builder.add(holder, DocElement::Label(LabelData::default()));
        let kind = builder.tree().arena()[holder].get().kind();
        assert_eq!(
            check(&builder, holder),
            Err(RowError::ChildNotAllowed {
                parent_kind: kind,
                position: position(&builder, holder, label),
                child_kind: DocKind::Label,
            })
        );
    }
}

#[test]
fn test_document_shape_connector_row() {
    do_document_shape_connector_row();
}

/// Connector: Span*, CapStart ≤ 1, CapEnd ≤ 1, Label ≤ 1.
pub fn do_document_shape_connector_row() {
    let (mut builder, ids) = example();
    assert_eq!(check(&builder, ids.b_connector), Ok(()));
    builder.add(ids.b_connector, DocElement::CapStart(CapData::default()));
    assert_eq!(
        check(&builder, ids.b_connector),
        Err(RowError::Count {
            kind: DocKind::CapStart,
            found: 2,
            allowed: Cardinality::AtMost(1),
        })
    );
    let (mut builder, ids) = example();
    let ring = builder.add(ids.b_connector, DocElement::Ring(RingData::default()));
    assert_eq!(
        check(&builder, ids.b_connector),
        Err(RowError::ChildNotAllowed {
            parent_kind: DocKind::Connector,
            position: position(&builder, ids.b_connector, ring),
            child_kind: DocKind::Ring,
        })
    );
}

#[test]
fn test_document_shape_link_row() {
    do_document_shape_link_row();
}

/// Link: Span*, CapStart ≤ 1, CapEnd ≤ 1, Label ≤ 1; nothing else.
pub fn do_document_shape_link_row() {
    let (mut builder, ids) = example();
    assert_eq!(check(&builder, ids.line), Ok(()));
    builder.add(ids.line, DocElement::Label(LabelData::default()));
    assert_eq!(
        check(&builder, ids.line),
        Err(RowError::Count {
            kind: DocKind::Label,
            found: 2,
            allowed: Cardinality::AtMost(1),
        })
    );
    let (mut builder, ids) = example();
    let ring = builder.add(ids.line, DocElement::Ring(RingData::default()));
    assert_eq!(
        check(&builder, ids.line),
        Err(RowError::ChildNotAllowed {
            parent_kind: DocKind::Link,
            position: position(&builder, ids.line, ring),
            child_kind: DocKind::Ring,
        })
    );
}

#[test]
fn test_document_shape_leaf_rows() {
    do_document_shape_leaf_rows();
}

/// Span, Theme, Palette, Defaults: no children at all.
pub fn do_document_shape_leaf_rows() {
    let (builder, ids) = example();
    let palette = builder
        .root()
        .children(builder.tree().arena())
        .find(|&c| builder.tree().arena()[c].get().kind() == DocKind::Palette)
        .unwrap();
    for leaf in [
        ids.a_title_span,
        builder.theme_id(),
        palette,
        builder.defaults_id(),
    ] {
        let (mut builder, _) = example();
        assert_eq!(check(&builder, leaf), Ok(()));
        let child = builder.span(leaf, "below");
        let kind = builder.tree().arena()[leaf].get().kind();
        assert_eq!(
            check(&builder, leaf),
            Err(RowError::ChildNotAllowed {
                parent_kind: kind,
                position: position(&builder, leaf, child),
                child_kind: DocKind::Span,
            })
        );
    }
}

#[test]
fn test_document_validate_row_is_order_independent_and_names_no_id() {
    do_document_validate_row_is_order_independent_and_names_no_id();
}

/// `validate_row` judges a row given as elements, in any order, as a
/// detached subtree's row is: a node's
/// connector rule follows the `under_node` it is given; a child out of
/// place is named by its position in the row as given.
pub fn do_document_validate_row_is_order_independent_and_names_no_id() {
    use crate::document::tests::test_support::node_data;
    let (builder, ids) = example();

    let node = DocElement::Node(node_data(9));
    let connector = builder.tree().arena()[ids.b_connector].get().clone();
    assert_eq!(validate_row(&node, false, true, [&connector]), Ok(()));
    assert_eq!(
        validate_row(&node, false, true, []),
        Err(RowError::Count {
            kind: DocKind::Connector,
            found: 0,
            allowed: Cardinality::Exactly(1),
        })
    );
    assert_eq!(
        validate_row(&node, false, false, [&span("x"), &connector]),
        Err(RowError::ChildNotAllowed {
            parent_kind: DocKind::Node,
            position: 0,
            child_kind: DocKind::Span,
        })
    );
    assert_eq!(
        validate_row(&node, false, false, [&connector]),
        Err(RowError::ChildNotAllowed {
            parent_kind: DocKind::Node,
            position: 0,
            child_kind: DocKind::Connector,
        }),
        "a root node holds no connector"
    );
}

#[test]
fn test_document_shape_checks_only_its_own_row() {
    do_document_shape_checks_only_its_own_row();
}

/// A broken row below is the business of the element that holds it: the
/// node above a broken section passes, and the section does not.
pub fn do_document_shape_checks_only_its_own_row() {
    let (mut builder, ids) = example();
    builder.add(ids.a_title, DocElement::Ring(RingData::default()));
    assert_eq!(check(&builder, ids.a), Ok(()));
    assert!(check(&builder, ids.a_title).is_err());
    assert!(builder.build().is_err(), "build checks every row");
}
