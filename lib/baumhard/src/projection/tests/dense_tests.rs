// SPDX-License-Identifier: MPL-2.0

//! Maps with everything near everything (#420): labeled, linked nodes piled
//! on one point, as an imported map is before it is laid out, and one
//! parent with many labeled children. What a projection of one does and
//! keeps, and what an edit of one node in it does, grows in step with the
//! map, not with its pairs: held as counts for each node, the same bound at
//! two sizes.

use glam::Vec2;
use serde_json::{json, Value};

use crate::document::element::DocKind;
use crate::document::ids::Document;
use crate::document::mutation::ops::{DocMutation, NodeOp};
use crate::document::tests::writer_support::{request, single};
use crate::projection::geometry::{UNTANGLE_LISTED, UNTANGLE_MEASURED};
use crate::projection::hit::RECTS_READ;
use crate::projection::tests::maps::{ident, load_map, node, text_section};
use crate::projection::tests::support::Projected;

/// What a projection did, or an edit did to it, for each node of the map,
/// rounded up.
#[derive(Debug, Clone, Copy)]
struct Work {
    /// The dependencies recorded, all told.
    dependencies: usize,
    /// The regions tried against a glyph's or a label's box.
    regions: usize,
    /// The rectangles read in the trees that hold the regions of a cell.
    read: usize,
    /// The lanes read in the cells round a lane's, keeping a fan clear.
    lanes: usize,
    /// The points measured one against another, keeping a fan clear.
    points: usize,
}

/// The [`Work`] since this was last asked.
fn work(p: &Projected) -> Work {
    let nodes = p.projector.nodes.len();
    let each = |count: usize| count.div_ceil(nodes);
    Work {
        dependencies: each(p.projector.dependency_count()),
        regions: each(p.projector.regions.take_tried()),
        read: each(RECTS_READ.take()),
        lanes: each(UNTANGLE_LISTED.take()),
        points: each(UNTANGLE_MEASURED.take()),
    }
}

/// `count` children of node 1, each labeled its own way, child `k` at
/// `at(k)`.
fn children(count: u32, at: impl Fn(u32) -> [f32; 2]) -> Document {
    let mut nodes: Vec<Value> = vec![node(1, None, json!({ "sections": [text_section("root")] }))];
    nodes.extend((0..count).map(|k| {
        let label = text_section(&format!("n{k}"));
        node(k + 2, Some(1), json!({ "position": at(k), "sections": [label] }))
    }));
    load_map(json!({ "nodes": nodes }))
}

/// Edit one node.
fn edit(p: &mut Projected, id: u32, op: NodeOp) {
    let target = ident(&p.doc, id);
    p.apply(request(
        single(DocKind::Node, DocMutation::Node(op)),
        vec![target],
        "edit",
    ))
    .unwrap();
}

/// Hold a full projection of `doc`, and each edit of one node in it, to
/// `most` for each node, and, where `checked`, each edit in place to a full
/// projection.
fn held(what: &str, doc: Document, most: Work, checked: bool) {
    let holds = |step: &str, did: Work| {
        let over = did.dependencies > most.dependencies
            || did.regions > most.regions
            || did.read > most.read
            || did.lanes > most.lanes
            || did.points > most.points;
        assert!(
            !over,
            "{what}, {step}: {did:?} for each node, of at most {most:?}"
        );
    };
    RECTS_READ.set(0);
    UNTANGLE_LISTED.set(0);
    UNTANGLE_MEASURED.set(0);
    let mut p = Projected::new(doc);
    let did = work(&p);
    assert!(
        did.points > 0,
        "precondition: {what}: the fan's lanes are measured"
    );
    holds("a full projection", did);
    let nudged = Vec2::new(7.0, 3.0);
    for (step, id, op) in [
        ("one child moved", 5, NodeOp::Nudge(nudged)),
        ("the parent moved", 1, NodeOp::Nudge(nudged)),
        ("one child faded out", 6, NodeOp::SetOpacity(0.0)),
        ("one child faded in", 6, NodeOp::SetOpacity(1.0)),
    ] {
        edit(&mut p, id, op);
        holds(step, work(&p));
        if checked {
            p.check().unwrap();
            work(&p);
        }
    }
}

/// Labeled children piled on one point, beside their parent: at 60 and at
/// 120 of them, a projection keeps and tries no more for each, and so does
/// an edit of one of them, of the parent, or of whether one is drawn.
///
/// Controls: with every pair of lanes measured in a cell rather than each
/// lane up to the first near it, red on the lanes and the points; with a
/// dependency recorded for each node a path's glyph meets, red on the
/// dependencies; with the regions over a glyph all asked, not up to the
/// first that hides it, red on the regions; with no branch of a cell's
/// regions passed over, red on the rectangles read.
#[test]
fn test_projection_a_pile_of_linked_nodes_costs_in_step_with_its_nodes() {
    for count in [60, 120] {
        let most = Work {
            dependencies: 30,
            regions: 8,
            read: 100,
            lanes: 10,
            points: 100,
        };
        held(
            &format!("{count} on one point"),
            children(count, |_| [300.0, 0.0]),
            most,
            true,
        );
    }
}

/// One parent's labeled children, laid out in rows of ten: at 40 and at
/// 80 of them, a projection and an edit cost no more for each, though the
/// paths all leave the one side together and pass over the rows between.
/// The edits of the 40 are held to a full projection too; of the 80, which
/// take most of the time, the counts alone.
///
/// Controls: with every pair of lanes measured in a cell, red on the lanes
/// read; with no branch of a cell's regions passed over, red on the
/// rectangles read.
#[test]
fn test_projection_a_wide_fan_costs_in_step_with_its_children() {
    for count in [40, 80] {
        let most = Work {
            dependencies: 30,
            regions: 40,
            read: 1000,
            lanes: 2000,
            points: 15000,
        };
        let at = |k| [(k % 10) as f32 * 200.0, (k / 10) as f32 * 80.0];
        held(
            &format!("a fan of {count}"),
            children(count, at),
            most,
            count == 40,
        );
    }
}
