// SPDX-License-Identifier: MPL-2.0

//! Hit testing (#241 §6, ruling B7.1): through the layers top-down to a
//! glyph's element and span, then the nodes' bodies by their shape; and
//! the body index's cost on a move.

use glam::Vec2;
use serde_json::json;

use crate::arena::NodeId;
use crate::document::element::DocKind;
use crate::document::mutation::ops::{DocMutation, NodeOp};
use crate::document::tests::writer_support::{request, single};
use crate::flow::Rect;
use crate::gfx_structs::run::RunShape;
use crate::gfx_structs::shape::NodeShape;
use crate::projection::hit::{cell_count, cells, is_rectangle, span, BodyIndex, RectTree, RECTS_READ};
use crate::projection::tests::maps::{huge_box, ident, kid, kids, load_map, node, HUGE_LENGTHS};
use crate::projection::tests::support::Projected;
use crate::projection::Layer;

/// The canvas center of glyph `index` of the box run `unit` wrote.
fn box_glyph_center(p: &Projected, unit: NodeId, index: usize) -> Vec2 {
    let run = p.projector.units[&unit].slots[0].written.clone().unwrap();
    let RunShape::Box(shaped) = run.shaped() else { unreachable!("a section is a box run") };
    let mut at = 0;
    for line in shaped.buffer.layout_runs() {
        for glyph in line.glyphs.iter() {
            if at == index {
                return run.origin()
                    + Vec2::new(glyph.x + glyph.w * 0.5, line.line_top + line.line_height * 0.5);
            }
            at += 1;
        }
    }
    unreachable!("the run has glyph {index}")
}

/// A node with one section of two spans, the second linked, and a large
/// minimum size, so its body reaches well past its text: the projected
/// map, the node, the section and its two spans.
fn linked_node() -> (Projected, NodeId, NodeId, NodeId, NodeId) {
    let doc = load_map(json!({"nodes": [node(1, None, json!({
        "position": [100.0, 100.0],
        "min_size": [400.0, 300.0],
        "sections": [{"spans": [
            {"text": "plain "},
            {"text": "linked", "link": {"url": "https://example.com"}}
        ]}]
    }))]}));
    let node = ident(&doc, 1);
    let section = kid(&doc, node, DocKind::Section);
    let spans = kids(&doc, section, DocKind::Span);
    (Projected::new(doc), node, section, spans[0], spans[1])
}

#[test]
fn test_projection_a_click_on_a_linked_span_finds_that_span() {
    let (mut p, node, section, plain, linked) = linked_node();
    let spans = {
        let run = p.projector.units[&section].slots[0].written.clone().unwrap();
        let RunShape::Box(shaped) = run.shaped() else { unreachable!() };
        shaped.glyph_spans.clone()
    };
    let first_linked = spans.iter().position(|(span, _)| *span == 1).unwrap();
    let point = box_glyph_center(&p, section, first_linked);
    let hit = p.projector.hit(&mut p.layers, point).expect("a glyph is there");
    assert_eq!(hit.node, node);
    assert_eq!(hit.element, section, "the section's run");
    assert_eq!(hit.span, Some(linked), "the linked span");
    assert_eq!(hit.glyph, Some(first_linked), "its first glyph");
    // The control: a glyph of the other span names that span.
    let point = box_glyph_center(&p, section, 0);
    let hit = p.projector.hit(&mut p.layers, point).unwrap();
    assert_eq!(hit.span, Some(plain), "the first glyph is the plain span's");
}

#[test]
fn test_projection_a_click_on_empty_canvas_hits_nothing() {
    let (mut p, node, ..) = linked_node();
    assert_eq!(
        p.projector.hit(&mut p.layers, Vec2::new(-500.0, -500.0)),
        None,
        "nothing is there"
    );
    // The control: the same projection hits the node inside its body.
    assert_eq!(
        p.projector
            .hit(&mut p.layers, Vec2::new(150.0, 150.0))
            .map(|h| h.node),
        Some(node)
    );
}

#[test]
fn test_projection_a_click_on_a_nodes_empty_interior_hits_the_node() {
    let doc = load_map(json!({"nodes": [node(1, None, json!({
        "position": [0.0, 0.0],
        "min_size": [300.0, 200.0],
        "shape": "ellipse",
        "sections": [{"spans": [{"text": "x"}]}],
        "frame": {"rings": [{"fit": "repeat", "spans": [{"text": "·"}]}]}
    }))]}));
    let node = ident(&doc, 1);
    let mut p = Projected::new(doc);
    let inside = Vec2::new(150.0, 100.0);
    for layer in Layer::ALL {
        assert_eq!(
            p.layers.tree_mut(layer).descendant_at(inside),
            None,
            "no glyph of the {layer:?} layer is under the point: it is the empty interior"
        );
    }
    let hit = p
        .projector
        .hit(&mut p.layers, inside)
        .expect("the node's body holds it");
    assert_eq!(
        (hit.node, hit.element, hit.span, hit.glyph),
        (node, node, None, None)
    );
    // The control: the far corner of the node's rectangle is outside its
    // ellipse, and no glyph is there — nothing is hit.
    let corner = Vec2::new(297.0, 197.0);
    for layer in Layer::ALL {
        assert_eq!(
            p.layers.tree_mut(layer).descendant_at(corner),
            None,
            "no glyph at the corner"
        );
    }
    assert_eq!(
        p.projector.hit(&mut p.layers, corner),
        None,
        "outside the ellipse"
    );
}

#[test]
fn test_projection_a_moved_nodes_body_rewrites_only_its_own_cells() {
    let nodes: Vec<_> = (0..60u32)
        .map(|i| {
            node(
                i + 1,
                None,
                json!({
                    "position": [(i % 10) as f32 * 300.0, (i / 10) as f32 * 300.0],
                    "min_size": [100.0, 100.0]
                }),
            )
        })
        .collect();
    let doc = load_map(json!({ "nodes": nodes }));
    let moved = ident(&doc, 12);
    let mut p = Projected::new(doc);
    let before = p.projector.bodies.cell_writes;
    p.apply(request(
        single(
            DocKind::Node,
            DocMutation::Node(NodeOp::Nudge(Vec2::new(10.0, 0.0))),
        ),
        vec![moved],
        "nudge",
    ))
    .unwrap();
    let writes = p.projector.bodies.cell_writes - before;
    // A 100 × 100 node in one 256-unit cell leaves it and joins it again.
    assert_eq!(writes, 2, "one cell left and one joined, of sixty nodes' cells");
    assert_eq!(
        p.projector
            .hit(&mut p.layers, Vec2::new(300.0 + 105.0, 350.0))
            .map(|h| h.node),
        Some(moved),
        "the body moved with it"
    );
}

/// Whether a glyph of `layer` is drawn at `point`: the layer's BVH finds
/// one, as [`Projector::hit`](crate::projection::Projector::hit) asks it.
fn drawn_at(p: &mut Projected, layer: Layer, point: Vec2) -> bool {
    p.layers.tree_mut(layer).descendant_at(point).is_some()
}

/// A label drawn over a connection is hit before it: the labels layer is
/// above the connections layer. A path's own glyphs stop short of its own
/// label (#340), so the connection under the label is another path's: a
/// straight connector run up and down through the label's center.
#[test]
fn test_projection_a_label_over_a_connection_is_hit_before_it() {
    // Node 2 under node 1, far to its right, so its connector runs level
    // between them and its label sits on it, half-way.
    let nodes = vec![
        node(1, None, json!({"sections": [{"spans": [{"text": "from"}]}]})),
        node(
            2,
            Some(1),
            json!({
                "position": [600.0, 0.0],
                "sections": [{"spans": [{"text": "to"}]}],
                "connector": {"label": {"t": 0.5, "spans": [{"text": "WWWW"}]}}
            }),
        ),
    ];
    let level = Projected::new(load_map(json!({ "nodes": nodes.clone() })));
    let connector = kid(&level.doc, ident(&level.doc, 2), DocKind::Connector);
    let at = level
        .projector
        .label_pos(kid(&level.doc, connector, DocKind::Label))
        .expect("the label is placed");
    // Node 4 under node 3, straight below it through the label's center.
    let mut nodes = nodes;
    nodes.push(node(
        3,
        None,
        json!({"position": [at.x - 5.0, at.y - 300.0], "min_size": [10.0, 10.0]}),
    ));
    nodes.push(node(
        4,
        Some(3),
        json!({
            "position": [at.x - 5.0, at.y + 300.0],
            "min_size": [10.0, 10.0],
            "connector": {"straight": true}
        }),
    ));
    let doc = load_map(json!({ "nodes": nodes }));
    let two = ident(&doc, 2);
    let label = kid(&doc, kid(&doc, two, DocKind::Connector), DocKind::Label);
    let mut p = Projected::new(doc);
    let center = p.projector.label_pos(label).expect("the label is placed");
    // A point both layers draw a glyph at: the label's glyphs lie on the
    // connection's.
    let mut both = None;
    'scan: for dy in -8..=8 {
        for dx in -24..=24 {
            let point = center + Vec2::new(dx as f32, dy as f32);
            if drawn_at(&mut p, Layer::Labels, point) && drawn_at(&mut p, Layer::Connections, point) {
                both = Some(point);
                break 'scan;
            }
        }
    }
    let point = both.expect("a glyph of each layer is under one point near the label");
    let hit = p.projector.hit(&mut p.layers, point).expect("glyphs are there");
    assert_eq!(
        hit.element, label,
        "the labels layer is above the connections layer"
    );
    assert_eq!(hit.node, two, "the label is its connector's node's");
    // The control: asked in draw order — bottom-up — the same point is
    // the connection's, so the order decides the answer.
    let bottom_up = Layer::ALL
        .iter()
        .find(|&&layer| drawn_at(&mut p, layer, point))
        .copied();
    assert_eq!(
        bottom_up,
        Some(Layer::Connections),
        "bottom-up, the connection is found first"
    );
}

/// `node_at` asks the bodies alone: a point on a connector's glyphs, off
/// every body, is a hit but no node; a point in a body is that node,
/// whatever glyph is drawn there (the control: `node_at` is not `None`
/// everywhere).
#[test]
fn test_projection_node_at_reads_the_bodies_and_not_the_glyphs() {
    let doc = load_map(json!({"nodes": [
        node(1, None, json!({"sections": [{"spans": [{"text": "from"}]}]})),
        node(2, Some(1), json!({
            "position": [600.0, 0.0],
            "sections": [{"spans": [{"text": "to"}]}]
        })),
    ]}));
    let two = ident(&doc, 2);
    let connector = kid(&doc, two, DocKind::Connector);
    let mut p = Projected::new(doc);
    let rect = p.projector.node_rect(two).expect("the node is drawn");
    let mut on_path = None;
    'scan: for x in 0..600 {
        for y in -8..=8 {
            let point = Vec2::new(x as f32, rect.center().y + y as f32);
            if drawn_at(&mut p, Layer::Connections, point)
                && p.projector.nodes_in(Rect::new(point, Vec2::ZERO)).is_empty()
            {
                on_path = Some(point);
                break 'scan;
            }
        }
    }
    let point = on_path.expect("a connector glyph lies off both bodies");
    let hit = p.projector.hit(&mut p.layers, point).expect("the glyph is hit");
    assert_eq!(hit.element, connector);
    assert_eq!(p.projector.node_at(point), None, "no body holds it");
    assert_eq!(
        p.projector.node_at(rect.center()),
        Some(two),
        "control: a body does"
    );
}

#[test]
fn test_projection_a_click_inside_a_nested_body_hits_the_innermost_node() {
    // Node 2, node 1's child, has its body wholly inside its parent's.
    let doc = load_map(json!({"nodes": [
        node(1, None, json!({
            "position": [0.0, 0.0],
            "min_size": [600.0, 400.0],
            "sections": [{"spans": [{"text": "outer"}]}]
        })),
        node(2, Some(1), json!({
            "position": [200.0, 150.0],
            "min_size": [200.0, 150.0],
            "sections": [{"spans": [{"text": "inner"}]}]
        })),
    ]}));
    let (outer, inner) = (ident(&doc, 1), ident(&doc, 2));
    let mut p = Projected::new(doc);
    let point = Vec2::new(380.0, 280.0);
    for layer in Layer::ALL {
        assert!(
            !drawn_at(&mut p, layer, point),
            "no glyph of the {layer:?} layer is under the point"
        );
    }
    let hit = p.projector.hit(&mut p.layers, point).expect("two bodies hold it");
    assert_eq!(
        (hit.node, hit.element),
        (inner, inner),
        "the innermost body, the smaller"
    );
    // The control: a point inside the outer body only is the outer node's,
    // so both bodies are in the index and the inner one wins by size.
    let hit = p
        .projector
        .hit(&mut p.layers, Vec2::new(580.0, 380.0))
        .expect("the outer body holds it");
    assert_eq!(hit.node, outer, "outside the inner body, the outer node");
}

/// A small deterministic generator for the rubber-band oracle: the same
/// maps and rectangles on every run.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 33
    }

    /// A whole number in `0..n`.
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    /// A canvas coordinate in `lo..hi`, on a whole unit so that edges can
    /// meet exactly.
    fn coord(&mut self, lo: i64, hi: i64) -> f32 {
        (lo + self.below((hi - lo) as u64) as i64) as f32
    }
}

/// What a rubber band over `rect` must find, worked out with no index:
/// every node the generator made, tested against the rectangle and the
/// shape the generator gave it. Inclusive of edges.
fn covered_by_brute_force(bodies: &[(NodeId, Rect, bool)], rect: Rect) -> Vec<NodeId> {
    let mut out: Vec<NodeId> = bodies
        .iter()
        .filter(|(_, body, ellipse)| {
            let (min, max) = (rect.origin, rect.max());
            let (bmin, bmax) = (body.origin, body.max());
            if body.size.x <= 0.0 || body.size.y <= 0.0 {
                return false;
            }
            if max.x < bmin.x || min.x > bmax.x || max.y < bmin.y || min.y > bmax.y {
                return false;
            }
            if !ellipse {
                return true;
            }
            // The point of the rectangle nearest the ellipse's center,
            // inside the ellipse or on it.
            let c = body.origin + body.size * 0.5;
            let r = body.size * 0.5;
            let q = Vec2::new(c.x.clamp(min.x, max.x), c.y.clamp(min.y, max.y));
            let d = (q - c) / r;
            d.x * d.x + d.y * d.y <= 1.0
        })
        .map(|(id, ..)| *id)
        .collect();
    out.sort_unstable();
    out
}

/// A [`RectTree`] passes every rectangle a query meets, edges included,
/// and none it is clear of, whatever joined it and left it before, in
/// whatever order (#420).
///
/// Controls: with an item's bounds joined only to the item right above
/// it, or the branches above a place the last item took left as they
/// were, red on a rectangle not passed; with an item passed on its
/// branch's bounds and not its own, red on one passed that is clear.
#[test]
fn test_projection_a_rect_tree_passes_what_a_query_meets_alone() {
    let mut rng = Lcg(0x4200);
    let mut tree = RectTree::default();
    let mut held: Vec<(u32, Rect)> = Vec::new();
    let mut met = 0;
    for step in 0..4000u32 {
        if rng.below(5) < 2 && !held.is_empty() {
            let (item, _) = held.swap_remove(rng.below(held.len() as u64) as usize);
            tree.remove(item);
        } else if held.len() < 40 {
            let at = Vec2::new(rng.coord(-300, 300), rng.coord(-300, 300));
            let rect = Rect::new(at, Vec2::new(rng.coord(0, 80), rng.coord(0, 80)));
            tree.add(step, rect);
            held.push((step, rect));
        }
        let at = Vec2::new(rng.coord(-300, 300), rng.coord(-300, 300));
        let rect = Rect::new(at, Vec2::new(rng.coord(0, 80), rng.coord(0, 80)));
        let mut passed = Vec::new();
        tree.any_near(rect, |item| {
            passed.push(item);
            false
        });
        passed.sort_unstable();
        // Whole coordinates, so the edges compare exactly and no two
        // rectangles are apart by less than one.
        let mut want: Vec<u32> = held
            .iter()
            .filter(|(_, r)| r.origin.cmple(rect.max()).all() && rect.origin.cmple(r.max()).all())
            .map(|&(item, _)| item)
            .collect();
        want.sort_unstable();
        met += want.len();
        assert_eq!(passed, want, "step {step}: what {rect:?} meets of {}", held.len());
        assert_eq!(tree.is_empty(), held.is_empty(), "step {step}");
    }
    assert!(met > 1000, "precondition: the queries meet something, {met}");
}

/// The branches of a [`RectTree`] shrink as what they held leaves: a query
/// far from all that is left is told so at the root, in one step, wherever
/// in the tree the ones that left were (#420).
///
/// Control: with a branch joined to what it held before and not made again
/// from its item's own bounds, red: the root still reaches where the query
/// is.
#[test]
fn test_projection_a_rect_tree_shrinks_as_its_items_leave() {
    let side = Vec2::splat(10.0);
    let row = |i: u32| if i.is_multiple_of(2) { 0.0 } else { 5000.0 };
    let mut tree = RectTree::default();
    for i in 0..40u32 {
        tree.add(i, Rect::new(Vec2::new(i as f32 * 20.0, row(i)), side));
    }
    let read = |tree: &RectTree<u32>| {
        RECTS_READ.set(0);
        let far = Rect::new(Vec2::ZERO, Vec2::new(800.0, 10.0));
        let mut passed = 0;
        tree.any_near(far, |_| {
            passed += 1;
            false
        });
        (passed, RECTS_READ.get())
    };
    let (passed, before) = read(&tree);
    assert!(
        passed == 20 && before > 20,
        "precondition: {passed} of 40 met, {before} read"
    );
    for i in (0..40).step_by(2) {
        tree.remove(i);
    }
    assert_eq!(read(&tree), (0, 1), "nothing left is near: the root says so");
}

/// A random map of `count` nodes, some ellipses, some large enough to
/// leave the cell grid, and every node's body as the generator made it.
fn random_bodies(rng: &mut Lcg, count: u32) -> (Projected, Vec<(NodeId, Rect, bool)>) {
    let mut made = Vec::new();
    let nodes: Vec<_> = (1..=count)
        .map(|i| {
            let at = Vec2::new(rng.coord(-3000, 3000), rng.coord(-3000, 3000));
            let size = if rng.below(10) == 0 {
                Vec2::new(rng.coord(2500, 5000), rng.coord(2500, 5000))
            } else {
                Vec2::new(rng.coord(1, 600), rng.coord(1, 600))
            };
            let ellipse = rng.below(3) == 0;
            made.push((i, at, size, ellipse));
            let mut fields = json!({"position": [at.x, at.y], "min_size": [size.x, size.y]});
            if ellipse {
                fields["shape"] = json!("ellipse");
            }
            node(i, None, fields)
        })
        .collect();
    let doc = load_map(json!({ "nodes": nodes }));
    let bodies = made
        .into_iter()
        .map(|(i, at, size, ellipse)| (ident(&doc, i), Rect::new(at, size), ellipse))
        .collect();
    (Projected::new(doc), bodies)
}

/// `Projector::nodes_in` is an index over the bodies and must answer as
/// a scan of every body would: over random maps and random rectangles,
/// rectangles that only touch a body's edge, and zero-area rectangles at
/// a body's corner and inside it.
#[test]
fn test_projection_nodes_in_agrees_with_a_scan_of_every_body() {
    let mut rng = Lcg(0x5eed);
    let mut asked = 0;
    let mut found_any = 0;
    for _ in 0..12 {
        let (p, bodies) = random_bodies(&mut rng, 40);
        for &(id, body, _) in &bodies {
            assert_eq!(
                p.projector.node_rect(id),
                Some(body),
                "the body is the generator's"
            );
        }
        let mut rects = Vec::new();
        for _ in 0..40 {
            let at = Vec2::new(rng.coord(-4000, 4000), rng.coord(-4000, 4000));
            let size = Vec2::new(rng.coord(0, 3000), rng.coord(0, 3000));
            rects.push(Rect::new(at, size));
        }
        for &(_, body, _) in bodies.iter().take(8) {
            // Ending exactly on the body's left edge, starting exactly on
            // its right, and the two zero-area points.
            rects.push(Rect::new(
                body.origin - Vec2::new(50.0, 0.0),
                Vec2::new(50.0, 10.0),
            ));
            rects.push(Rect::new(
                Vec2::new(body.max().x, body.origin.y),
                Vec2::new(40.0, 40.0),
            ));
            rects.push(Rect::new(body.origin, Vec2::ZERO));
            rects.push(Rect::new(body.origin + body.size * 0.5, Vec2::ZERO));
        }
        for rect in rects {
            let want = covered_by_brute_force(&bodies, rect);
            assert_eq!(p.projector.nodes_in(rect), want, "a rubber band over {rect:?}");
            asked += 1;
            found_any += usize::from(!want.is_empty());
        }
    }
    assert!(
        found_any > asked / 4 && found_any < asked,
        "the corpus must hold both hits and misses: {found_any} of {asked}"
    );
}

/// Of nodes with neither text nor rings, `Projector::footprints_meeting`
/// answers as a scan of every body's drawn rectangle would: insides overlapping, a shared edge not, and the
/// outline shape not consulted — an ellipse's corners count. Over random
/// maps and rectangles, and rectangles that only touch a body's edge.
///
/// Control: answered by `nodes_in`, the shape test and the inclusive
/// edges disagree with the scan.
#[test]
fn test_projection_footprints_meeting_agrees_with_a_scan_of_every_rectangle() {
    let mut rng = Lcg(0x6eed);
    let (mut asked, mut found_any, mut edges) = (0, 0, 0);
    for _ in 0..12 {
        let (p, bodies) = random_bodies(&mut rng, 40);
        let mut rects = Vec::new();
        for _ in 0..40 {
            let at = Vec2::new(rng.coord(-4000, 4000), rng.coord(-4000, 4000));
            let size = Vec2::new(rng.coord(0, 3000), rng.coord(0, 3000));
            rects.push(Rect::new(at, size));
        }
        for &(_, body, _) in bodies.iter().take(8) {
            rects.push(Rect::new(
                body.origin - Vec2::new(50.0, 0.0),
                Vec2::new(50.0, 10.0),
            ));
            rects.push(Rect::new(
                Vec2::new(body.max().x, body.origin.y),
                Vec2::new(40.0, 40.0),
            ));
            rects.push(Rect::new(body.origin, Vec2::new(1.0, 1.0)));
            edges += 2;
        }
        for rect in rects {
            let mut want: Vec<NodeId> = bodies
                .iter()
                .filter(|(_, b, _)| {
                    rect.origin.x < b.max().x
                        && b.origin.x < rect.max().x
                        && rect.origin.y < b.max().y
                        && b.origin.y < rect.max().y
                })
                .map(|(id, _, _)| *id)
                .collect();
            want.sort_unstable();
            assert_eq!(
                p.projector.footprints_meeting(rect),
                want,
                "rectangles meeting {rect:?}"
            );
            asked += 1;
            found_any += usize::from(!want.is_empty());
        }
    }
    assert!(
        edges > 0 && found_any > asked / 4 && found_any < asked,
        "hits and misses: {found_any} of {asked}"
    );
}

/// `Projector::footprints_meeting` finds a node by its text's box and its
/// rings' as by its rectangle (#339): as a scan of the box round each part
/// of every node's footprint would, over nodes with rings, and rectangles
/// about as large as the rings are wide.
///
/// Control: with only the drawn rectangles asked, or only one part of the
/// regions, a rectangle inside a ring finds nothing.
#[test]
fn test_projection_footprints_meeting_finds_a_node_by_its_rings_and_text() {
    let _faces = crate::util::test_faces::any_face();
    let mut rng = Lcg(0x7eed);
    let nodes: Vec<_> = (1..=30)
        .map(|i| {
            let fields = json!({
                "position": [rng.coord(-1500, 1500), rng.coord(-1500, 1500)],
                "min_size": [rng.coord(1, 300), rng.coord(1, 300)],
                "shape": if rng.below(2) == 0 { json!("ellipse") } else { json!({"rectangle": {"radius": 0}}) },
                "frame": {"inset": rng.coord(5, 80), "rings": [
                    {"fit": "repeat", "size": 0.25, "spans": [{"text": "·"}]}
                ]},
                "sections": [{"offset": [-rng.coord(0, 200), 0.0], "spans": [{"text": "words"}]}],
            });
            node(i, None, fields)
        })
        .collect();
    let doc = load_map(json!({ "nodes": nodes }));
    let ids: Vec<NodeId> = (1..=30).map(|i| ident(&doc, i)).collect();
    let p = Projected::new(doc);
    let footprints: Vec<_> = ids
        .iter()
        .map(|&id| (id, p.projector.footprint(id).unwrap()))
        .collect();
    let meets = |a: Rect, b: Rect| {
        a.origin.x < b.max().x && b.origin.x < a.max().x && a.origin.y < b.max().y && b.origin.y < a.max().y
    };
    let (mut by_rings, mut by_text, mut none) = (0, 0, 0);
    for _ in 0..600 {
        let at = Vec2::new(rng.coord(-1700, 1700), rng.coord(-1700, 1700));
        let rect = Rect::new(at, Vec2::splat(rng.coord(1, 60)));
        let mut want: Vec<NodeId> = Vec::new();
        for (id, f) in &footprints {
            let rings = f.rings.expect("each has rings").0;
            let text = f.text.expect("each has text");
            if [f.rect, text, rings].into_iter().any(|part| meets(rect, part)) {
                want.push(*id);
                by_rings += usize::from(!meets(rect, f.rect) && !meets(rect, text));
                by_text += usize::from(!meets(rect, f.rect) && !meets(rect, rings));
            }
        }
        want.sort_unstable();
        assert_eq!(p.projector.footprints_meeting(rect), want, "meeting {rect:?}");
        none += usize::from(want.is_empty());
    }
    assert!(
        by_rings > 20 && by_text > 5 && none > 20,
        "every kind: {by_rings}, {by_text} and {none}"
    );
}

/// A rubber band visits only the cells it covers and tries only the
/// bodies listed there: over a grid of a hundred far-apart nodes, a band
/// around one tries that one, not the hundred.
#[test]
fn test_projection_nodes_in_visits_only_the_cells_it_covers() {
    let nodes: Vec<_> = (0..100u32)
        .map(|i| {
            node(
                i + 1,
                None,
                json!({
                    "position": [(i % 10) as f32 * 1000.0, (i / 10) as f32 * 1000.0],
                    "min_size": [100.0, 100.0]
                }),
            )
        })
        .collect();
    let doc = load_map(json!({ "nodes": nodes }));
    let target = ident(&doc, 34);
    let p = Projected::new(doc);
    // Node 34 is at (3000, 3000); the band runs from (2990, 2990) to
    // (3120, 3120), which cells 11 and 12 cover each way at 256 units.
    let rect = Rect::new(Vec2::new(2990.0, 2990.0), Vec2::new(130.0, 130.0));
    p.projector.bodies.within_cells.set(0);
    p.projector.bodies.within_tried.set(0);
    assert_eq!(p.projector.nodes_in(rect), vec![target]);
    assert_eq!(p.projector.bodies.within_cells.get(), 4, "the band's four cells");
    assert_eq!(
        p.projector.bodies.within_tried.get(),
        1,
        "the one body listed in them, of a hundred"
    );
}

/// A span of the body index's cells: its first and its last.
type Span = ((i32, i32), (i32, i32));

/// A span of cells is counted exactly, whatever its size (#364): each
/// count here is written out, not worked out, and the rows run from one
/// cell through the first counts an `i64` cannot hold to the whole grid,
/// whose 2⁶⁴ cells are the one count given as `u64::MAX`. A span that ends
/// before it starts holds none.
///
/// Controls: with the count the product of the two spans in `i64`, as it
/// was, a negative count read as none, as its signed comparisons read it:
/// a debug build panics at "the least square past an i64" (attempt to
/// multiply with overflow), and a release build, which wraps the product,
/// is red on that row, which it counts as 0. With the product wrapped in
/// `u64`, red on the whole grid; with a span that ends before it starts
/// given a length, red on "ends before it starts across"; with a span's
/// last cell not counted, red on "one cell".
#[test]
fn test_projection_a_span_of_cells_is_counted_whatever_its_size() {
    const MIN: i32 = i32::MIN;
    const MAX: i32 = i32::MAX;
    let rows: [(Span, u64, &str); 13] = [
        (((0, 0), (0, 0)), 1, "one cell"),
        (((-3, -2), (4, 5)), 64, "eight by eight, the most a body lists"),
        (((0, 0), (8, 7)), 72, "one column more"),
        (((MIN, 0), (MAX, 0)), 4_294_967_296, "one row of the whole grid"),
        (
            ((0, 0), (MAX, MAX)),
            4_611_686_018_427_387_904,
            "a quarter of the grid",
        ),
        (
            ((-1_518_500_250, -1_518_500_250), (1_518_500_248, 1_518_500_248)),
            9_223_372_030_926_249_001,
            "the largest square an i64 counts",
        ),
        (
            ((-1_518_500_250, -1_518_500_250), (1_518_500_249, 1_518_500_249)),
            9_223_372_037_000_250_000,
            "the least square past an i64",
        ),
        (
            ((MIN, 0), (MAX, MAX)),
            9_223_372_036_854_775_808,
            "half the grid, one past an i64",
        ),
        (
            ((MIN, MIN), (MAX, MAX - 1)),
            18_446_744_069_414_584_320,
            "the grid less a row, the largest exact count",
        ),
        (
            ((MIN, MIN), (MAX, MAX)),
            u64::MAX,
            "the whole grid, one more than a u64 counts",
        ),
        (((6, 0), (4, 9)), 0, "ends before it starts across"),
        (((0, 6), (9, 4)), 0, "ends before it starts down"),
        (((10, 10), (0, 0)), 0, "ends before it starts both ways"),
    ];
    for ((from, to), want, what) in rows {
        assert_eq!(cell_count(from, to), want, "{what}: {from:?} to {to:?}");
    }
}

/// How many cells the span from `from` to `to` holds, in `i128`, which
/// holds the whole grid's 2⁶⁴ with room: what a rectangle's count is held
/// to, by arithmetic that cannot overflow.
fn counted_wide((x0, y0): (i32, i32), (x1, y1): (i32, i32)) -> i128 {
    (i128::from(x1) - i128::from(x0) + 1) * (i128::from(y1) - i128::from(y0) + 1)
}

/// The rectangles past the cells that the index's tests set and ask with:
/// [`huge_box`] of each of [`HUGE_LENGTHS`], and one as large as `f32`
/// goes.
fn past_the_cells() -> Vec<Rect> {
    let mut rects: Vec<Rect> = HUGE_LENGTHS.into_iter().map(huge_box).collect();
    rects.push(Rect::new(Vec2::splat(-f32::MAX / 2.0), Vec2::splat(f32::MAX)));
    rects
}

/// A rectangle lists its cells while they are at most 64, and none past
/// that, however far past (#364): the box round a ring set out from its
/// node by each length #364 was found at, 4·10¹¹ to 4·10³⁷ — which the
/// index holds whatever the loader admits — and one as
/// large as `f32` goes, span more cells than an `i64` counts and list
/// none. The edges: the largest box that lists its cells and the one a
/// column wider; the largest length whose box an `i64` still counts,
/// 8.8·10¹⁸ cells; a box whose far corner is past `f32`, held in the
/// grid's last cell; and a rectangle that is not finite, which has no
/// span at all.
///
/// Controls: as the count's. A debug build panics at the first length,
/// and a release build is red on its count, 0 for 9765624606250003969.
/// With the count taken in `f64`, red on the count of the box 3.8·10¹¹
/// out; with the rule's comparison made in `i64` again, red on "lists no
/// cells"; with the grid's last cell one step nearer, red on the cells of
/// the box 6·10¹¹ out; with a far corner past `f32` given no span, red on
/// the grid's last cell; with a span given to a rectangle that is not
/// finite, red on it; with the rule at 63 cells, or at 72, red on the two
/// boxes beside it.
#[test]
fn test_projection_a_rectangle_past_the_cells_lists_none() {
    const MIN: i32 = i32::MIN;
    const MAX: i32 = i32::MAX;
    let most = Rect::new(Vec2::ZERO, Vec2::splat(2047.0));
    assert_eq!(
        cells(most),
        Some(((0, 0), (7, 7))),
        "eight cells by eight are listed"
    );
    let wider = Rect::new(Vec2::ZERO, Vec2::new(2048.0, 2047.0));
    assert_eq!(
        span(wider),
        Some(((0, 0), (8, 7))),
        "precondition: a column wider"
    );
    assert_eq!(cells(wider), None, "seventy-two cells are not listed");

    let (from, to) = span(huge_box(3.8e11)).expect("a finite rectangle has a span");
    assert_eq!(
        cell_count(from, to),
        8_813_477_043_437_506_561,
        "the box 3.8e11 out, the largest here an i64 counts"
    );

    // The spans of the first two lengths, written out; every larger box is
    // the whole grid.
    let spans = [
        ((-1_562_499_968, -1_562_499_968), (1_562_499_968, 1_562_499_968)),
        ((-1_953_124_992, -1_953_124_992), (1_953_124_992, 1_953_124_992)),
    ];
    for (k, rect) in past_the_cells().into_iter().enumerate() {
        let (from, to) = span(rect).expect("a finite rectangle has a span");
        let whole = ((MIN, MIN), (MAX, MAX));
        assert_eq!(
            (from, to),
            spans.get(k).copied().unwrap_or(whole),
            "the cells of {rect:?}"
        );
        assert_eq!(
            i128::from(cell_count(from, to)),
            counted_wide(from, to).min(i128::from(u64::MAX)),
            "the cells of {rect:?}, counted"
        );
        assert_eq!(cells(rect), None, "{rect:?} lists no cells");
    }

    let far = Rect::new(Vec2::splat(f32::MAX), Vec2::splat(f32::MAX));
    assert!(!far.max().is_finite(), "precondition: its far corner is past f32");
    assert_eq!(
        cells(far),
        Some(((MAX, MAX), (MAX, MAX))),
        "held in the grid's last cell"
    );

    for rect in [
        Rect::new(Vec2::splat(f32::NEG_INFINITY), Vec2::splat(10.0)),
        Rect::new(Vec2::ZERO, Vec2::splat(f32::INFINITY)),
        Rect::new(Vec2::new(f32::NAN, 0.0), Vec2::splat(10.0)),
        Rect::new(Vec2::ZERO, Vec2::new(10.0, f32::NAN)),
    ] {
        assert_eq!(span(rect), None, "{rect:?} is not finite and has no span");
    }
}

/// A body past the cells takes the rule the index has for more cells than
/// it lists (#364): it is kept apart, written into no cell, and tried by
/// every query — found at a point far from every other body, found by a
/// rubber band and by a layout's rectangle, the larger of two bodies
/// holding one point — and taken out, it leaves the index as it was. A
/// body that is not finite is kept apart the same way.
///
/// Controls: as the count's. A debug build panics at the first body, and
/// a release build is red on the precondition that the body lists no
/// cells (past which the index would file it under every cell it covers,
/// some 10¹⁹ of them). And each rule of the index broken in turn: a body
/// kept apart also written into a cell, or not kept at all; the bodies
/// kept apart left out of a point's candidates, or of a rectangle's, or
/// passed twice; a rectangle's cells left out; the larger of two bodies
/// taken; the rectangle test of a layout's query turned round; a body
/// kept apart left in the index, or in its list, when taken out; a body
/// that is not finite dropped. Each is red on the assertion it is named
/// in.
#[test]
fn test_projection_a_body_past_the_cells_is_kept_apart_and_tried_by_every_query() {
    let doc = load_map(json!({"nodes": [node(1, None, json!({})), node(2, None, json!({}))]}));
    let (huge, small) = (ident(&doc, 1), ident(&doc, 2));
    let mut both = vec![huge, small];
    both.sort_unstable();
    let near = Rect::new(Vec2::new(10.0, 10.0), Vec2::new(20.0, 20.0));
    // Inside every body here, and a thousand cells from the small one's.
    let far = Vec2::new(3.0e5, -2.0e5);
    let at_far = Rect::new(far, Vec2::splat(1.0));
    let mut alone = BodyIndex::default();
    alone.set(small, near, NodeShape::Rectangle);
    assert_eq!(
        alone.cell_writes, 1,
        "precondition: the small body is in one cell"
    );
    for rect in past_the_cells() {
        assert_eq!(
            cells(rect),
            None,
            "precondition: {rect:?} lists no cells; listed, it would be filed under every one"
        );
        let mut index = BodyIndex::default();
        index.set(small, near, NodeShape::Rectangle);
        index.set(huge, rect, NodeShape::Rectangle);
        assert_eq!(
            index.cell_writes, 1,
            "the body past the cells is written into none"
        );
        assert_eq!(index.get(huge), Some((rect, NodeShape::Rectangle)), "and is kept");
        assert_eq!(index.at(far), Some(huge), "found far from any listed body");
        assert_eq!(
            index.at(near.center()),
            Some(small),
            "of two bodies holding a point, the smaller"
        );
        assert_eq!(index.within(at_far), vec![huge], "a rubber band far out");
        assert_eq!(index.within(near), both, "a rubber band over both");
        assert_eq!(index.meeting(at_far), vec![huge], "a rectangle far out meets it");
        let mut found = Vec::new();
        let taken = index.any_within(at_far, |node| {
            found.push(node);
            false
        });
        assert!(!taken, "no body taken, so none is said to be");
        assert_eq!(found, vec![huge], "passed once, from the list apart");

        index.remove(huge);
        assert_eq!(index.get(huge), None, "taken out, it is not kept");
        assert_eq!(index.same_as(&alone), Ok(()), "and the index is as it was");
    }

    // A body that is not finite has no span, and is kept apart as well.
    let endless = Rect::new(Vec2::ZERO, Vec2::splat(f32::INFINITY));
    let inside = Rect::new(Vec2::new(3.0e5, 2.0e5), Vec2::splat(1.0));
    let mut index = BodyIndex::default();
    index.set(huge, endless, NodeShape::Rectangle);
    assert_eq!(
        index.within(inside),
        vec![huge],
        "a body that is not finite is tried by a query"
    );
}

/// A query past the cells tries every body, by the rule for a rectangle
/// spanning more cells than the index lists (#364): a rubber band, and a
/// layout's rectangle, as large as each length #364 was found at, which
/// the index holds whatever the loader admits, answer
/// as a scan of every body does.
///
/// Controls: as the count's. A debug build panics at the first query,
/// and a release build is red on the precondition that the rectangle
/// lists no cells (past which the query would visit every one). With a
/// query past the cells handed no body, red on the rubber band; with the
/// rectangle test of a layout's query turned round, red on the
/// rectangles meeting.
#[test]
fn test_projection_a_query_past_the_cells_tries_every_body() {
    let mut rng = Lcg(0x364);
    let (p, bodies) = random_bodies(&mut rng, 40);
    let mut every: Vec<NodeId> = bodies.iter().map(|(id, ..)| *id).collect();
    every.sort_unstable();
    for rect in past_the_cells() {
        assert_eq!(
            cells(rect),
            None,
            "precondition: {rect:?} lists no cells; listed, a query would visit every one"
        );
        assert_eq!(
            covered_by_brute_force(&bodies, rect),
            every,
            "precondition: {rect:?} covers every body"
        );
        assert_eq!(p.projector.nodes_in(rect), every, "a rubber band over {rect:?}");
        assert_eq!(
            p.projector.footprints_meeting(rect),
            every,
            "rectangles meeting {rect:?}"
        );
    }
}

/// `Rect::grown` is closed over the rectangles the indices take
/// ([`is_rectangle`], #364): a rectangle — finite, at the edges of
/// `f32`, reaching +∞ as grown past `f32` gives one, with a size of +∞,
/// with a center past `f32`, empty, or at ±∞ — grown by any length from
/// −∞ to +∞, and by one that is no number, is a rectangle, and so is
/// that grown again by any of them. What the hide stage relies on to
/// hand the paths' index no box that is no rectangle.
///
/// Controls: with `grown` saturating only an axis whose center is
/// finite, as it first did, red on the finite box grown by 1.8·10³⁸, then
/// by −10³⁰: a center of +∞ less a width of +∞, an origin that is no
/// number. With an axis at ±∞ grown as it always was, red on the
/// rectangle reaching +∞ shrunk by +∞ — a point at +∞ — then grown by
/// 1.8·10³⁸, its origin +∞ less a width of +∞.
#[test]
fn test_projection_a_rectangle_grown_by_any_length_is_a_rectangle() {
    let (max, inf, nan) = (f32::MAX, f32::INFINITY, f32::NAN);
    let rect = |x: f32, y: f32, w: f32, h: f32| Rect::new(Vec2::new(x, y), Vec2::new(w, h));
    let near = rect(10.0, -20.0, 30.0, 4.0);
    let rectangles = [
        near,
        rect(-max, -max, 1.0e38, 1.0e38),
        rect(max - 1.0e38, max - 1.0e38, 1.0e38, 1.0e38),
        near.grown(1.8e38),
        rect(0.0, 0.0, inf, 10.0),
        rect(3.0e38, 0.0, 1.0e38, 10.0),
        rect(5.0, 5.0, 0.0, 0.0),
        rect(-inf, 0.0, 10.0, 10.0),
        rect(inf, 0.0, 10.0, 10.0),
        rect(inf, 0.0, inf, 10.0),
        rect(0.0, -inf, 10.0, 10.0),
    ];
    let lengths = [
        -inf, -max, -1.8e38, -1.0e30, -5.0, -0.0, 0.0, 5.0, 1.0e9, 1.0e30, 1.7e38, 1.8e38, max, inf, nan,
    ];
    for r in rectangles {
        assert!(is_rectangle(r), "precondition: {r:?} is a rectangle");
        for a in lengths {
            let once = r.grown(a);
            assert!(is_rectangle(once), "{r:?} grown by {a} is a rectangle: {once:?}");
            for b in lengths {
                let twice = once.grown(b);
                assert!(
                    is_rectangle(twice),
                    "{r:?} grown by {a}, then by {b}, is a rectangle: {twice:?}"
                );
            }
        }
    }
}

/// A query that is no rectangle on the canvas finds nothing (#364): one
/// with a part that is no number — its origin, its size, or its far
/// corner (an origin of −∞ and a size of +∞) — or one whose size is
/// negative, which a [`Rect`] never has and which is not normalized into
/// the rectangle its corners span. A rubber band and a layout's rectangle
/// of each find no node — not the round one, the square one, or the one
/// too large for the cells — where a rectangle round all three finds all
/// three, and so does one reaching +∞, a rectangle that far: a glyph's
/// box grown past what an `f32` holds is one, as `Rect::grown` saturates.
///
/// Controls: with such a query given candidates, as it was, a negative
/// size meets the node too large for the cells, which every query tries,
/// red on the layout's rectangle. With that and the shape's check of its
/// corners' order both taken out, the corner that is no number panics on
/// the round node (`f32::clamp`). With no part of a query let reach +∞,
/// red on the rectangle reaching it. With `Rect::grown` as it was, its
/// far corner no number, red on the rubber band of the box grown by
/// `f32::MAX`. The shape's check alone is held by its own test.
#[test]
fn test_projection_a_query_that_is_no_rectangle_finds_nothing() {
    let doc = load_map(json!({"nodes": [
        node(1, None, json!({"position": [0.0, 0.0], "min_size": [100.0, 40.0], "shape": "ellipse"})),
        node(2, None, json!({"position": [300.0, 0.0], "min_size": [100.0, 40.0]})),
        node(3, None, json!({"position": [0.0, 2000.0], "min_size": [1.0e5, 1.0e5]})),
    ]}));
    let mut every: Vec<NodeId> = (1..=3).map(|id| ident(&doc, id)).collect();
    every.sort_unstable();
    let p = Projected::new(doc);
    let (rect, _) = p
        .projector
        .bodies
        .get(ident(&p.doc, 3))
        .expect("node 3 has a body");
    assert_eq!(
        cells(rect),
        None,
        "precondition: node 3 is too large for the cells"
    );
    let round = Rect::new(Vec2::splat(-1.0e3), Vec2::splat(2.0e5));
    assert_eq!(
        p.projector.nodes_in(round),
        every,
        "precondition: a rectangle round all three finds them"
    );
    let spanned = Rect::new(Vec2::splat(1.0e4), Vec2::splat(5.0e4));
    assert_eq!(
        p.projector.nodes_in(spanned),
        vec![ident(&p.doc, 3)],
        "precondition: the rectangle the negative sizes' corners span finds node 3"
    );
    let nan = f32::NAN;
    let inf = f32::INFINITY;
    let queries = [
        (
            "a corner that is no number",
            Rect::new(Vec2::new(nan, -1.0e3), Vec2::splat(2.0e5)),
        ),
        (
            "a size that is no number",
            Rect::new(Vec2::splat(-1.0e3), Vec2::new(2.0e5, nan)),
        ),
        (
            "a far corner that is no number",
            Rect::new(Vec2::splat(-inf), Vec2::splat(inf)),
        ),
        // Inside node 3, the node too large for the cells, which every
        // query tries.
        (
            "a negative size across",
            Rect::new(Vec2::new(6.0e4, 1.0e4), Vec2::new(-5.0e4, 5.0e4)),
        ),
        (
            "a negative size down",
            Rect::new(Vec2::new(1.0e4, 6.0e4), Vec2::new(5.0e4, -5.0e4)),
        ),
        (
            "a negative size both ways",
            Rect::new(Vec2::splat(6.0e4), Vec2::splat(-5.0e4)),
        ),
    ];
    // One reaching infinity is a rectangle that far, and finds what it
    // covers: a glyph's box grown past f32 among them, which
    // `Rect::grown` saturates (#364).
    let glyph = Rect::new(Vec2::splat(10.0), Vec2::splat(10.0));
    let reaching = [
        ("reaching +inf", Rect::new(Vec2::splat(-1.0e3), Vec2::splat(inf))),
        ("of a glyph's box grown by f32::MAX", glyph.grown(f32::MAX)),
        ("of a glyph's box grown by +inf", glyph.grown(inf)),
    ];
    for (what, rect) in reaching {
        assert_eq!(p.projector.nodes_in(rect), every, "a rubber band {what}");
        assert_eq!(
            p.projector.footprints_meeting(rect),
            every,
            "a layout's rectangle {what}"
        );
    }
    for (what, rect) in queries {
        assert_eq!(
            p.projector.nodes_in(rect),
            Vec::<NodeId>::new(),
            "a rubber band with {what}"
        );
        assert_eq!(
            p.projector.footprints_meeting(rect),
            Vec::<NodeId>::new(),
            "a layout's rectangle with {what}"
        );
    }
}
