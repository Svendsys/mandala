// SPDX-License-Identifier: MPL-2.0

//! `cascade` lays a tree out as a family tree (#339): every family under
//! its own parent, generations in line, and no line behind a ring, over a
//! real projection.

use std::cell::Cell;
use std::sync::Arc;

use glam::Vec2;
use rustc_hash::FxHashMap;
use serde_json::{json, Value};

use crate::arena::NodeId;
use crate::document::edit::{parse_edits, EditDef};
use crate::document::element::{DocElement, DocKind};
use crate::document::format::load;
use crate::document::ids::Document;
use crate::document::tests::format_support::node as element;
use crate::document::tests::writer_support::saved;
use crate::document::values::Anchor;
use crate::document::writer::transaction::TransactionKind::Animated;
use crate::document::writer::ChangeSource;
use crate::edit_handlers::{
    line_drop, registry, CLEAR_STEP, FAMILY_GAP, FAMILY_RING_GAP, LINE_CHANNEL, PLAIN_ROW, REACHED, RING_GAP,
    ROW_GAP, SIBLING_GAP,
};
use crate::engine::anchor::Anchors;
use crate::engine::interpolate::Snap;
use crate::flow::{Curve, Rect, ShapedBox};
use crate::projection::tests::hide_tests::left_out;
use crate::projection::tests::layout_tests::{asked, drawn, lay, sized, stars, verses, Given};
use crate::projection::tests::maps::{ident, kid, kids, load_map, node};
use crate::projection::tests::support::Projected;
use crate::projection::{Footprint, Geometry};
use crate::util::test_faces::any_face;

/// What a node of a [`family_tree`] draws outside its rectangle.
#[derive(Clone, Copy, PartialEq)]
enum Drawn {
    /// Nothing.
    Bare,
    /// A light ring, [`stars`].
    Light,
    /// Three wide rings, [`verses`].
    Wide,
}

use Drawn::{Bare, Light, Wide};

/// How the nodes of a [`family_tree`] are sized and ringed: a name, and a
/// list its nodes take in turn.
type Sizes = (&'static str, &'static [([f32; 2], Drawn)]);

/// `lone` has one tall and widely ringed node among seven, `two` a tall one
/// beside every flat one: lines of the flat ones fan out beside it.
const SIZES: [Sizes; 8] = [
    ("light", &[([180.0, 64.0], Light)]),
    ("square", &[([100.0, 100.0], Light)]),
    ("tall", &[([70.0, 160.0], Light)]),
    (
        "mixed",
        &[
            ([180.0, 64.0], Light),
            ([240.0, 120.0], Wide),
            ([120.0, 48.0], Light),
            ([90.0, 200.0], Light),
            ([320.0, 60.0], Light),
        ],
    ),
    ("two", &[([120.0, 48.0], Light), ([90.0, 200.0], Light)]),
    (
        "lone",
        &[
            ([180.0, 64.0], Light),
            ([180.0, 64.0], Light),
            ([180.0, 64.0], Light),
            ([100.0, 220.0], Wide),
            ([180.0, 64.0], Light),
            ([180.0, 64.0], Light),
            ([180.0, 64.0], Light),
        ],
    ),
    (
        "broad",
        &[
            ([320.0, 60.0], Light),
            ([200.0, 200.0], Wide),
            ([140.0, 40.0], Light),
        ],
    ),
    ("bare", &[([160.0, 48.0], Bare), ([90.0, 90.0], Bare)]),
];

/// Node 1 over `levels` generations of nodes in `sizes`, `fan` to a family,
/// numbered breadth first; a generation wider than 40 has families only
/// under the first, the middle and the last node of the one above.
fn family_tree(fan: u32, levels: u32, sizes: &[([f32; 2], Drawn)]) -> Value {
    let line = json!({"fit": "repeat", "size": 15.0, "spans": [{"text": "✦ · "}]});
    let made = |i: u32, parent: Option<u32>| {
        let (size, draws) = sizes[i as usize % sizes.len()];
        let mut more = json!({"shape": "ellipse"});
        match draws {
            Bare => {}
            Light => more["frame"] = stars(),
            Wide => more["frame"] = verses(),
        }
        if parent.is_some() {
            more["connector"] = line.clone();
        }
        sized(i, parent, [40.0 * i as f32, 3.0 * i as f32], size, more)
    };
    let mut nodes = vec![made(1, None)];
    let mut children: Vec<Vec<usize>> = vec![Vec::new()];
    let mut last = vec![0];
    for _ in 0..levels {
        let parents = match last.len() * fan as usize {
            0..=40 => last,
            _ => vec![last[0], last[last.len() / 2], last[last.len() - 1]],
        };
        last = Vec::new();
        for parent in parents {
            for _ in 0..fan {
                let i = nodes.len();
                nodes.push(made(i as u32 + 1, Some(parent as u32 + 1)));
                children.push(Vec::new());
                children[parent].push(i);
                last.push(i);
            }
        }
    }
    // A map lists a subtree after its root.
    let (mut listed, mut pending) = (Vec::new(), vec![0]);
    while let Some(next) = pending.pop() {
        listed.push(nodes[next].clone());
        pending.extend(children[next].iter().rev());
    }
    json!({ "nodes": listed })
}

/// What keeps the tree under node 1 of `p` from reading as a family tree.
fn flaws(p: &Projected) -> Vec<String> {
    let of = |node: NodeId| p.projector.footprint(node).expect("drawn");
    let mut found = Vec::new();
    // Each generation from left to right, every node with its parent.
    let mut above = vec![ident(&p.doc, 1)];
    for depth in 1.. {
        let row: Vec<(NodeId, NodeId)> = above
            .iter()
            .flat_map(|&up| kids(&p.doc, up, DocKind::Node).into_iter().map(move |i| (i, up)))
            .collect();
        if row.is_empty() {
            break;
        }
        let top = |&(i, _): &(NodeId, NodeId)| of(i).bounds().origin.y;
        let highest = row.iter().map(top).fold(f32::INFINITY, f32::min);
        // A ring's box differs by a fraction of a unit from place to place.
        for i in row.iter().filter(|i| top(i) - highest > 1.0) {
            found.push(format!("{depth}: a top {} out of line", top(i) - highest));
        }
        let bottom = |&i: &NodeId| of(i).bounds().max().y;
        let lowest = above.iter().map(bottom).fold(f32::NEG_INFINITY, f32::max);
        let ringed = row.iter().any(|&(i, _)| of(i).rings.is_some());
        let (space, least) = (highest - lowest, if ringed { LINE_CHANNEL } else { ROW_GAP });
        if space < least - 1.0 {
            found.push(format!("{depth}: {space} below the one above"));
        }
        for pair in row.windows(2) {
            let [a, b] = [of(pair[0].0), of(pair[1].0)];
            let (rects, all) = match pair[0].1 == pair[1].1 {
                true => (SIBLING_GAP, RING_GAP),
                false => (FAMILY_GAP, FAMILY_RING_GAP),
            };
            let beside = b.rect.origin.x - a.rect.max().x - rects;
            let clear = b.bounds().origin.x - a.bounds().max().x - all;
            if beside.min(clear) < -1.0 {
                found.push(format!("{depth}: {beside}, {clear} too near its neighbor"));
            }
        }
        for family in row.chunk_by(|a, b| a.1 == b.1) {
            let ends = [family[0], family[family.len() - 1]].map(|(i, _)| of(i).rect);
            let aside = (ends[0].origin.x + ends[1].max().x) / 2.0 - of(family[0].1).rect.center().x;
            if aside.abs() > 0.1 {
                found.push(format!("{depth}: a family {aside} beside its parent"));
            }
        }
        for &(i, _) in &row {
            match left_out(p, kid(&p.doc, i, DocKind::Connector)) {
                0 => {}
                hidden => found.push(format!("{depth}: {hidden} glyphs of a line hidden")),
            }
        }
        above = row.into_iter().map(|(i, _)| i).collect();
    }
    found
}

/// Hold that a [`family_tree`] of each `(fan, levels, sizes)`, cascaded from
/// its root, reads as one.
fn reads_as_a_tree(cases: impl IntoIterator<Item = (u32, u32, &'static Sizes)>) {
    let _faces = any_face();
    for (fan, levels, (name, sizes)) in cases {
        let mut p = Projected::new(load_map(family_tree(fan, levels, sizes)));
        lay(&mut p, "cascade", 1, false);
        let found = flaws(&p);
        assert!(found.is_empty(), "{name}, {levels} levels of {fan}: {found:#?}");
    }
}

/// The [`Sizes`] called `name`.
fn sizes(name: &str) -> &'static Sizes {
    SIZES.iter().find(|sizes| sizes.0 == name).expect("a name")
}

/// **A cascade reads as a family tree** (B29.2 on #339): each family
/// centered under its own parent and apart from the next, each generation's
/// tops in one line, and no glyph of a line behind a ring. One and two levels
/// of 2 to 12 children, every [`SIZES`] among them.
///
/// Controls: with the families packed by their first generation alone,
/// cousins meet; with a gap that does not grow with the spread, lines of
/// families of five and more run behind rings.
#[test]
fn test_a_cascade_of_two_generations_reads_as_a_family_tree() {
    let each =
        |levels: u32| (2..=12).map(move |fan| (fan, levels, (fan * 3 + levels) as usize % SIZES.len()));
    reads_as_a_tree(
        (1..=2)
            .flat_map(each)
            .map(|(fan, levels, k)| (fan, levels, &SIZES[k])),
    );
}

/// **The same three and four levels deep**, where a parent stands beside
/// taller cousins and below their rings: the cases in which one of the
/// spaces a cascade keeps for its lines was seen to be needed.
///
/// Controls: with only siblings set apart for their lines, and not cousins,
/// lines run behind a taller cousin; so do they without
/// [`LINE_TURN`](crate::edit_handlers::LINE_TURN).
#[test]
fn test_a_deep_cascade_reads_as_a_family_tree() {
    reads_as_a_tree([
        (3, 3, sizes("light")),
        (4, 3, sizes("broad")),
        (5, 3, sizes("mixed")),
        (2, 4, sizes("lone")),
        (3, 4, sizes("bare")),
        (4, 4, sizes("two")),
    ]);
}

/// **The outer lines of a wide family pass below a node beside its parent
/// that hangs lower than it** (the review of #452): a short parent with two
/// tall childless siblings, to its right and then to its left, its family
/// reaching under them.
///
/// Controls: without the room for the line below that node, 9, 13, 5 and 1 of
/// its glyphs are behind it; with room for it to come just to the node's corner,
/// and not [`RING_GAP`] short of it, the 1 still is; with the families' right
/// lines alone given it, the 9 to the left are.
#[test]
fn test_a_line_passes_below_a_node_beside_its_parent() {
    let _faces = any_face();
    let line = json!({"fit": "repeat", "size": 15.0, "spans": [{"text": "✦ · "}]});
    let made = |i: u32, parent: Option<u32>, size: [f32; 2], frame: Value| {
        let mut more = json!({"shape": "ellipse", "frame": frame});
        if parent.is_some() {
            more["connector"] = line.clone();
        }
        sized(i, parent, [40.0 * i as f32, 3.0 * i as f32], size, more)
    };
    let cases = [
        ([173.0, 51.0], [90.0, 182.0], verses(), 6, [250.0, 60.0]),
        ([173.0, 51.0], [180.0, 180.0], stars(), 8, [250.0, 60.0]),
        ([90.0, 40.0], [90.0, 182.0], stars(), 7, [160.0, 60.0]),
        ([240.0, 60.0], [90.0, 182.0], stars(), 3, [250.0, 60.0]),
    ];
    for (short, tall, ring, sons, son) in cases {
        for before in [false, true] {
            let mut family = vec![made(2, Some(1), short, stars())];
            family.extend((0..sons).map(|k| made(10 + k, Some(2), son, stars())));
            let beside = [3, 4].map(|i| made(i, Some(1), tall, ring.clone()));
            family.splice(if before { 0..0 } else { family.len()..family.len() }, beside);
            family.insert(0, made(1, None, [180.0, 60.0], stars()));
            let mut p = Projected::new(load_map(json!({ "nodes": family })));
            lay(&mut p, "cascade", 1, false);
            let found = flaws(&p);
            assert!(
                found.is_empty(),
                "{sons} under {short:?} by {tall:?}, {before}: {found:#?}"
            );
        }
    }
}

/// **The demo map `orchard`, cascaded from its house** (the review of
/// #449): its five families stood stacked under each other.
///
/// Controls: with the families packed by their first generation alone, the
/// second's nodes meet; with the subtrees not centered on their parent, a
/// family stands beside it.
#[test]
fn test_orchard_cascades_into_a_family_tree() {
    let _faces = any_face();
    let map = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../maps/demos/orchard.mandala.json"
    ));
    let mut p = Projected::new(load(map).expect("orchard loads"));
    assert!(!flaws(&p).is_empty(), "precondition: it is no such tree as saved");
    lay(&mut p, "cascade", 1, false);
    let found = flaws(&p);
    assert!(found.is_empty(), "{found:#?}");
}

/// **One generation of at most [`PLAIN_ROW`] nodes without rings keeps
/// [`ROW_GAP`]**, however wide they are; a longer one stands as far down as
/// its outer lines need.
///
/// It keeps it too where it goes to the side of a node in the way.
///
/// Controls: with the rule for short rows out, four wide nodes stand lower;
/// with it for rows of any length, five stand too high; without it for the
/// steps to the side, the four go down instead.
#[test]
fn test_a_short_row_without_rings_keeps_the_old_gap() {
    let _faces = any_face();
    for sons in [2, PLAIN_ROW as u32, PLAIN_ROW as u32 + 1] {
        let map = family_tree(sons, 1, &[([400.0, 40.0], Bare)]);
        let mut p = Projected::new(load_map(map));
        lay(&mut p, "cascade", 1, false);
        let [one, last] = [1, sons + 1].map(|i| drawn(&p, i).rect);
        let aside = last.center().x - one.center().x;
        assert_eq!(aside, (400.0 + SIBLING_GAP) * (sons - 1) as f32 / 2.0, "{sons}");
        let gap = last.origin.y - one.max().y;
        let want = match sons as usize <= PLAIN_ROW {
            true => ROW_GAP,
            false => line_drop(aside, None, last.size),
        };
        assert!((gap - want).abs() < 0.01, "{sons} sons: {gap}, not {want}");
        assert_eq!(want > ROW_GAP, sons as usize > PLAIN_ROW, "precondition: {want}");
    }
    // Four, and a node over the left end of where they belong.
    let mut map = family_tree(PLAIN_ROW as u32, 1, &[([400.0, 40.0], Bare)]);
    let mut free = Projected::new(load_map(map.clone()));
    lay(&mut free, "cascade", 1, false);
    let first = drawn(&free, 2).rect.origin;
    let beside = first + Vec2::new(CLEAR_STEP / 2.0 - 100.0, 0.0);
    let nodes = map["nodes"].as_array_mut().expect("nodes");
    nodes.push(sized(900, None, beside.to_array(), [100.0, 40.0], json!({})));
    let mut p = Projected::new(load_map(map));
    lay(&mut p, "cascade", 1, false);
    assert_eq!(drawn(&p, 2).rect.origin - first, Vec2::new(CLEAR_STEP, 0.0));
}

/// **A tree that makes way for a node keeps its lines clear of its own
/// rings** (the review of #449): it goes to the side only as far as its
/// lines have the room below the anchor to come down, and farther down
/// where they need it. A node stands right under node 1, or below it to
/// one side.
///
/// Control: with every step to the side counted at every depth, lines run
/// behind the rings of the siblings they pass.
#[test]
fn test_a_cascade_that_makes_way_hides_no_line() {
    let _faces = any_face();
    let cases = [
        ("light", 3, 1, [100.0, 80.0], 0.0),
        ("light", 3, 1, [300.0, 80.0], 0.0),
        ("light", 5, 1, [100.0, 80.0], 0.0),
        ("square", 4, 1, [200.0, 80.0], 300.0),
        ("light", 3, 2, [100.0, 80.0], 0.0),
    ];
    for (name, fan, levels, size, aside) in cases {
        let mut map = family_tree(fan, levels, sizes(name).1);
        let mut free = Projected::new(load_map(map.clone()));
        lay(&mut free, "cascade", 1, false);
        let [one, first] = [1, 2].map(|i| drawn(&free, i).rect);
        // In the middle of the height the first generation takes.
        let at = [
            one.center().x + aside - size[0] / 2.0,
            first.center().y - size[1] / 2.0,
        ];
        let nodes = map["nodes"].as_array_mut().expect("nodes");
        nodes.push(sized(900, None, at, size, json!({})));
        let mut p = Projected::new(load_map(map));
        lay(&mut p, "cascade", 1, false);
        let case = format!("{name}, {levels} levels of {fan}, {size:?} at {aside}");
        let moved = drawn(&p, 2).rect.origin - first.origin;
        assert!(moved.length() > 1.0, "precondition: {case} is in the way");
        // It may stand to the side of node 1: only its lines are asked.
        for i in 2..=(1..=levels).map(|l| fan.pow(l)).sum::<u32>() + 1 {
            let line = kid(&p.doc, ident(&p.doc, i), DocKind::Connector);
            assert_eq!(left_out(&p, line), 0, "{case}, moved {moved}: the line of {i}");
        }
    }
}

/// **A cascade's places hang on the map alone** (#339): laid out fresh,
/// again after an undo, and on the map saved before it and loaded again,
/// every node goes to the same place.
///
/// Control: with the region of a node that moves up kept where it was, the
/// places after the undo differ from the first.
#[test]
fn test_a_cascade_goes_to_the_same_places_after_an_undo_and_a_reload() {
    let _faces = any_face();
    let map = family_tree(4, 2, sizes("mixed").1);
    let places = |p: &Projected| {
        (1..=21)
            .map(|i| element(&p.doc, i).1.position)
            .collect::<Vec<Vec2>>()
    };
    let mut p = Projected::new(load_map(map));
    let (start, text) = (places(&p), saved(&p.doc));
    lay(&mut p, "cascade", 1, false);
    let want = places(&p);
    assert_ne!(want, start, "precondition: the layout moves them");

    p.doc.undo();
    p.sync_and_discard();
    assert_eq!(places(&p), start, "undone");
    lay(&mut p, "cascade", 1, false);
    assert_eq!(places(&p), want, "again after an undo");
    p.check().unwrap();

    let mut again = Projected::new(load(&text).expect("it loads again"));
    lay(&mut again, "cascade", 1, false);
    assert_eq!(places(&again), want, "after a reload");
}

/// What each node draws, on a map with nothing in the way: every question
/// about a place is counted and answered with nothing.
struct Open(Given, Cell<usize>);

impl Geometry for Open {
    fn node_rect(&self, node: NodeId) -> Option<Rect> {
        self.0.node_rect(node)
    }
    fn section_box(&self, _: NodeId) -> Option<(Vec2, &Arc<ShapedBox>)> {
        None
    }
    fn curve(&self, _: NodeId) -> Option<&[Curve]> {
        None
    }
    fn label_pos(&self, _: NodeId) -> Option<Vec2> {
        None
    }
    fn footprint(&self, node: NodeId) -> Option<Footprint> {
        self.0.footprint(node)
    }
    fn footprints_meeting(&self, _: Rect) -> Vec<NodeId> {
        self.1.set(self.1.get() + 1);
        Vec::new()
    }
}

/// **A cascade's work grows with the nodes it lays out**, whatever the
/// tree's shape, and a deep one does not run out of stack: a chain, a chain
/// with a leaf beside every node, and one row, of 4,000 nodes each, take at
/// most a fixed number of steps per node.
///
/// Control: with every subtree of a row read to its full depth instead of
/// all but the deepest, the chain with leaves takes some thousand per node.
#[test]
fn test_a_cascades_work_grows_with_its_nodes() {
    const NODES: u32 = 4_000;
    type Shape = (&'static str, fn(u32) -> u32);
    let shapes: [Shape; 3] = [
        ("chain", |i| i - 1),
        ("chain with leaves", |i| i - 1 - i % 2),
        ("row", |_| 1),
    ];
    for (name, parent) in shapes {
        let nodes: Vec<Value> = (1..=NODES)
            .map(|i| node(i, (i > 1).then(|| parent(i)), json!({})))
            .collect();
        let doc: Document = load_map(json!({ "nodes": nodes }));
        let rect = Rect::new(Vec2::ZERO, Vec2::new(100.0, 40.0));
        let each = (1..=NODES).map(|i| (ident(&doc, i), Footprint::from(rect)));
        let open = Open(Given(each.collect::<FxHashMap<_, _>>()), Cell::new(0));
        REACHED.set(0);
        let _request = asked(&doc, &open, "cascade", 1);
        let (reached, asked) = (REACHED.get(), open.1.get());
        assert!(reached >= NODES as usize, "{name}: precondition: it is counted");
        assert!(reached <= 24 * NODES as usize, "{name}: {reached} steps");
        assert!(asked < 2 * NODES as usize, "{name}: {asked} questions");
    }
}

/// Node 1 over 2 and 3, 5 under 3, and a hidden 4; another tree, 11 under
/// 10, and a link from 2 to 10. The lines give sides, all but 5's.
fn sided_map() -> Value {
    let line = |from: &str, to: &str| json!({"connector": {"anchors": [from, to]}});
    let mut two = line("bottom", "left");
    two["connector"]["color"] = json!("#ff0000");
    two["connector"]["control_points"] = json!([[12.0, -7.0]]);
    two["connector"]["crossings"] = json!(2);
    two["links"] = json!([{"to": 10, "anchors": ["top", "bottom"]}]);
    let mut hidden = line("left", "right");
    hidden["hidden"] = json!(true);
    let made =
        |i: u32, parent: Option<u32>, at: [f32; 2], more: Value| sized(i, parent, at, [120.0, 48.0], more);
    json!({ "nodes": [
        made(1, None, [0.0, 0.0], json!({})),
        made(2, Some(1), [600.0, 0.0], two),
        made(3, Some(1), [-600.0, 0.0], line("auto", "top")),
        made(5, Some(3), [-900.0, 0.0], json!({})),
        made(4, Some(1), [0.0, -600.0], hidden),
        made(10, None, [3000.0, 0.0], json!({})),
        made(11, Some(10), [3000.0, 300.0], line("right", "left")),
    ]})
}

/// The line from node `i` to its parent, or its first link.
fn line_of(doc: &Document, i: u32, kind: DocKind) -> DocElement {
    let line = kid(doc, ident(doc, i), kind);
    doc.get(line).expect("the line").clone()
}

/// The two sides `line` is given.
fn sides(line: &DocElement) -> (Anchor, Anchor) {
    line.as_path().expect("a path").anchors
}

/// The bundled `cascade`.
fn bundled_cascade() -> EditDef {
    parse_edits(include_str!("../../../../../assets/edits.json"))
        .expect("the bundled edits read")
        .into_iter()
        .find(|def| def.id.as_str() == "cascade")
        .expect("a cascade")
}

/// **A cascade frees the sides of the lines it lays, and of no other**
/// (V1-B74.13 on #453): both ends, in the cascade's own entry, so one undo
/// gives the map back as it was; the projection kept up to date draws what
/// a full one draws.
///
/// Controls: with no walk for the lines, their sides stay; with the walk
/// over every line of the map, the hidden node's, the other tree's and the
/// link's are lost.
#[test]
fn test_a_cascade_frees_the_sides_of_the_lines_it_lays() {
    let _faces = any_face();
    let mut p = Projected::new(load_map(sided_map()));
    let text = saved(&p.doc);
    let of = |p: &Projected, i| line_of(&p.doc, i, DocKind::Connector);
    let before: Vec<DocElement> = [2, 4, 11].map(|i| of(&p, i)).to_vec();
    let link = line_of(&p.doc, 2, DocKind::Link);
    let free = (Anchor::Auto, Anchor::Auto);

    lay(&mut p, "cascade", 1, false);
    for i in [2, 3, 5] {
        assert_eq!(sides(&of(&p, i)), free, "the line of {i}");
    }
    let mut want = before[0].clone();
    match &mut want {
        DocElement::Connector(line) => line.path.anchors = free,
        other => panic!("{other:?}"),
    }
    assert_eq!(of(&p, 2), want, "nothing else of the line changes");
    assert_eq!(of(&p, 4), before[1], "a node not laid");
    assert_eq!(of(&p, 11), before[2], "another tree");
    assert_eq!(line_of(&p.doc, 2, DocKind::Link), link, "a link");
    p.check().unwrap();
    let after = saved(&p.doc);

    p.doc.undo();
    p.sync_and_discard();
    assert_eq!(saved(&p.doc), text, "one undo");
    p.check().unwrap();
    p.doc.redo();
    p.sync_and_discard();
    assert_eq!(saved(&p.doc), after, "redone");
    p.check().unwrap();
}

/// **A line that is `auto` already is not written**: the cascade's walks
/// name only the lines that give a side, and there is no such walk where
/// none does.
///
/// Control: with every laid line named, the walk names 5's too, and one
/// stands after a first cascade.
#[test]
fn test_a_cascade_writes_only_the_lines_that_give_a_side() {
    let _faces = any_face();
    let mut p = Projected::new(load_map(sided_map()));
    let lines = |p: &Projected| {
        let at = [ident(&p.doc, 1)];
        let walks = bundled_cascade()
            .walks(&p.doc, &p.projector, &registry(), &at)
            .expect("it lays");
        let connector = |id: &NodeId| p.doc.get(*id).is_some_and(|e| e.kind() == DocKind::Connector);
        let mut lines = Vec::new();
        for walk in walks {
            let Anchors::Nodes(at) = walk.anchors else { panic!("a walk at nodes") };
            lines.extend(at.into_iter().filter(connector));
        }
        lines
    };
    let line = |p: &Projected, i| kid(&p.doc, ident(&p.doc, i), DocKind::Connector);
    assert_eq!(lines(&p), [line(&p, 2), line(&p, 3)]);
    lay(&mut p, "cascade", 1, false);
    assert_eq!(lines(&p), []);
}

/// **An animated cascade swings its lines round as the nodes go**: the
/// bundled edit frees the sides from its first frame on; a save in the
/// middle gives the map as it was, and an undo there leaves it so.
///
/// Control: with `"snap": "start"` taken from the bundled edit, the sides
/// stand in the middle as before.
#[test]
fn test_an_animated_cascade_frees_the_sides_from_its_start() {
    let _faces = any_face();
    let def = bundled_cascade();
    let snap = def.animate.expect("it animates").snap;
    assert_eq!(snap, Snap::Start);
    let mut p = Projected::new(load_map(sided_map()));
    let text = saved(&p.doc);
    let start = element(&p.doc, 2).1.position;
    let request = def
        .request(&p.doc, &p.projector, &registry(), &[ident(&p.doc, 1)])
        .expect("it lays");
    let tx = p.doc.begin(ChangeSource::Action, Animated).expect("it begins");
    p.doc.stage(&tx, request).expect("it stages");
    p.doc.stage_progress(&tx, 0.5, snap).expect("half way");
    p.sync_and_discard();
    let half = element(&p.doc, 2).1.position;
    assert_ne!(half, start, "the node is on its way");
    let line = line_of(&p.doc, 2, DocKind::Connector);
    assert_eq!(sides(&line), (Anchor::Auto, Anchor::Auto), "half way");
    p.check().unwrap();
    assert_eq!(p.doc.save_json().expect("it saves"), text, "a save half way");
    assert_eq!(element(&p.doc, 2).1.position, half, "and it goes on");

    p.doc.undo();
    p.sync_and_discard();
    assert_eq!(saved(&p.doc), text, "undone half way");
    p.check().unwrap();
    p.doc.redo();
    p.sync_and_discard();
    let line = line_of(&p.doc, 2, DocKind::Connector);
    assert_eq!(sides(&line), (Anchor::Auto, Anchor::Auto), "redone");
    assert_ne!(element(&p.doc, 2).1.position, half, "redone to its end");
    p.check().unwrap();
}
