// SPDX-License-Identifier: MPL-2.0

//! The layouts keep nodes clear of what other nodes draw, their rings
//! included (#339): `flower` and `cascade` over a real projection, whose
//! regions are the ones that hide paths.

use glam::Vec2;
use rustc_hash::FxHashMap;
use serde_json::{json, Value};

use crate::arena::NodeId;
use crate::document::edit::parse_edits;
use crate::document::ids::Document;
use crate::document::tests::format_support::node as element;
use crate::document::tests::writer_support::place;
use crate::document::writer::{ChangeSource, EditRequest};
use crate::edit_handlers::{registry, LINE_CHANNEL, RADIAL_PADDING, RING_GAP, ROW_GAP, SIBLING_GAP};
use crate::flow::{Curve, Rect, ShapedBox};
use crate::gfx_structs::shape::NodeShape;
use crate::projection::tests::hide_tests::{left_out, path_of};
use crate::projection::tests::maps::{ident, load_map, node};
use crate::projection::tests::support::Projected;
use crate::projection::{Footprint, Geometry};
use crate::util::test_faces::any_face;

/// A layout's view of a projection in which every node is its rectangle
/// alone: the rule before #339, which each test's precondition runs.
struct Rectangles<'p>(&'p dyn Geometry);

impl Geometry for Rectangles<'_> {
    fn node_rect(&self, node: NodeId) -> Option<Rect> {
        self.0.node_rect(node)
    }
    fn section_box(&self, section: NodeId) -> Option<(Vec2, &std::sync::Arc<ShapedBox>)> {
        self.0.section_box(section)
    }
    fn curve(&self, path: NodeId) -> Option<&[Curve]> {
        self.0.curve(path)
    }
    fn label_pos(&self, label: NodeId) -> Option<Vec2> {
        self.0.label_pos(label)
    }
    fn footprints_meeting(&self, rect: Rect) -> Vec<NodeId> {
        self.0.footprints_meeting(rect)
    }
}

/// A view in which each node draws what it is given.
pub(super) struct Given(pub(super) FxHashMap<NodeId, Footprint>);

impl Geometry for Given {
    fn node_rect(&self, node: NodeId) -> Option<Rect> {
        self.0.get(&node).map(|drawn| drawn.rect)
    }
    fn section_box(&self, _: NodeId) -> Option<(Vec2, &std::sync::Arc<ShapedBox>)> {
        None
    }
    fn curve(&self, _: NodeId) -> Option<&[Curve]> {
        None
    }
    fn label_pos(&self, _: NodeId) -> Option<Vec2> {
        None
    }
    fn footprint(&self, node: NodeId) -> Option<Footprint> {
        self.0.get(&node).copied()
    }
    fn footprints_meeting(&self, _: Rect) -> Vec<NodeId> {
        let mut every: Vec<NodeId> = self.0.keys().copied().collect();
        every.sort_unstable();
        every
    }
}

/// The request `handler` makes at node `at` of `doc`, over `geometry`.
pub(super) fn asked(doc: &Document, geometry: &dyn Geometry, handler: &str, at: u32) -> EditRequest {
    let file = format!(
        r#"{{"edits":[{{"id":"e","name":"E","reach":"self","target":"node","handler":"{handler}"}}]}}"#
    );
    let def = parse_edits(&file).unwrap().remove(0);
    def.request(doc, geometry, &registry(), &[ident(doc, at)])
        .unwrap()
}

/// Run `handler` at node `at` over `geometry`, or over the projection
/// itself, and project what it wrote.
pub(super) fn lay(p: &mut Projected, handler: &str, at: u32, rectangles: bool) {
    let request = if rectangles {
        asked(&p.doc, &Rectangles(&p.projector), handler, at)
    } else {
        asked(&p.doc, &p.projector, handler, at)
    };
    p.apply(request).unwrap();
}

/// What node `i` takes up as `p` draws it.
pub(super) fn drawn(p: &Projected, i: u32) -> Footprint {
    p.projector.footprint(ident(&p.doc, i)).expect("drawn")
}

/// Where nodes `ids` are.
fn at(doc: &Document, ids: &[u32]) -> Vec<Vec2> {
    ids.iter().map(|&i| element(doc, i).1.position).collect()
}

/// The pairs of `ids` whose drawings meet.
fn meeting(p: &Projected, ids: &[u32]) -> Vec<(u32, u32)> {
    let mut found = Vec::new();
    for (k, &a) in ids.iter().enumerate() {
        for &b in &ids[k + 1..] {
            if drawn(p, a).meets(&drawn(p, b)) {
                found.push((a, b));
            }
        }
    }
    found
}

/// Two rings `inset` out from the node, far wider than a layout's gaps.
fn wide(inset: f32) -> Value {
    let ring = json!({"fit": "repeat", "size": 0.2, "spans": [{"text": "·"}]});
    json!({"inset": inset, "gap": 20.0, "rings": [ring, ring]})
}

/// Node `i`, `size` at `at`, with `more` of its fields.
pub(super) fn sized(i: u32, parent: Option<u32>, at: [f32; 2], size: [f32; 2], more: Value) -> Value {
    let mut fields = json!({"position": at, "min_size": size});
    for (key, value) in more.as_object().expect("fields") {
        fields[key] = value.clone();
    }
    node(i, parent, fields)
}

/// The distance and the angle, in degrees, of each of `ids` from node 1's
/// center.
fn round_one(p: &Projected, ids: &[u32]) -> Vec<(f32, f32)> {
    let center = drawn(p, 1).rect.center();
    ids.iter()
        .map(|&i| {
            let to = drawn(p, i).rect.center() - center;
            (to.length(), to.y.atan2(to.x).to_degrees())
        })
        .collect()
}

/// Whether `petals` ([`round_one`]) are a regular flower: one radius, one
/// spacing.
fn even(petals: &[(f32, f32)]) -> bool {
    let steps: Vec<f32> = petals
        .windows(2)
        .map(|w| (w[1].1 - w[0].1).rem_euclid(360.0))
        .collect();
    petals.iter().all(|p| (p.0 - petals[0].0).abs() < 0.1) && steps.iter().all(|s| (s - steps[0]).abs() < 0.1)
}

/// Where node 9 is beside node 1.
const NEAR: [f32; 2] = [290.0, -100.0];

/// Node 1 and its three sons, and node 9 at `nine`: at [`NEAR`], to the
/// right of them, its rings reach over where the rectangle rule puts a son.
fn beside_a_ring(nine: [f32; 2]) -> Projected {
    let sons = (2..5).map(|i| sized(i, Some(1), [-600.0, 100.0 * i as f32], [100.0, 40.0], json!({})));
    let mut nodes = vec![sized(1, None, [0.0, 0.0], [100.0, 40.0], json!({}))];
    nodes.extend(sons);
    nodes.push(sized(9, None, nine, [200.0, 240.0], json!({"frame": wide(60.0)})));
    Projected::new(load_map(json!({ "nodes": nodes })))
}

/// **A flower keeps its petals out of a neighbor's rings** (#339). Node 9's
/// rings reach some 100 units past its rectangle, over a place the
/// rectangle rule puts one of node 1's sons at; no son is laid there, and
/// the flower stays even.
///
/// Control, run here: by rectangles alone a son is laid inside the ring,
/// its rectangle clear of node 9's.
#[test]
fn test_a_flower_keeps_clear_of_a_neighbors_rings() {
    let _faces = any_face();
    let all = [1, 2, 3, 4, 9];
    let mut before = beside_a_ring(NEAR);
    lay(&mut before, "flower", 1, true);
    assert!(
        meeting(&before, &all).iter().any(|&(_, b)| b == 9),
        "control: by rectangles, a son is in the ring"
    );
    let mut p = beside_a_ring(NEAR);
    lay(&mut p, "flower", 1, false);
    assert_eq!(meeting(&p, &all), [], "nothing meets");
    let petals = round_one(&p, &[2, 3, 4]);
    assert!(even(&petals), "an even flower: {petals:?}");
    p.check().unwrap();
}

/// **A flower round a node with wide rings stays even and outside them**
/// (#339): eight sons at one radius and 45° apart, each at least
/// [`RING_GAP`] from the rings of the node they are round.
///
/// Controls: by rectangles alone, run here, sons sit in the ring; with
/// the base radius the rectangles' alone, the sons beside the ring are
/// nearer than the gap.
#[test]
fn test_a_flower_round_a_wide_ring_is_even_and_outside_it() {
    let _faces = any_face();
    let sons: Vec<u32> = (2..10).collect();
    let map = || {
        let mut nodes = vec![sized(
            1,
            None,
            [0.0, 0.0],
            [300.0, 160.0],
            json!({"shape": "ellipse", "frame": wide(40.0)}),
        )];
        for &i in &sons {
            nodes.push(sized(
                i,
                Some(1),
                [-900.0, 60.0 * i as f32],
                [100.0, 40.0],
                json!({}),
            ));
        }
        Projected::new(load_map(json!({ "nodes": nodes })))
    };
    let all: Vec<u32> = (1..10).collect();
    let mut before = map();
    lay(&mut before, "flower", 1, true);
    assert!(
        meeting(&before, &all).iter().any(|&(a, _)| a == 1),
        "control: by rectangles, a son is in the ring"
    );
    let mut p = map();
    lay(&mut p, "flower", 1, false);
    assert_eq!(meeting(&p, &all), [], "nothing meets");
    let petals = round_one(&p, &sons);
    assert!(even(&petals), "an even flower: {petals:?}");
    assert!(
        ((petals[1].1 - petals[0].1).abs() - 45.0).abs() < 0.1,
        "the full circle"
    );
    let ring = drawn(&p, 1).bounds();
    for &i in &sons {
        let son = drawn(&p, i).bounds();
        let (over, under) = (ring.origin - son.max(), son.origin - ring.max());
        let gap = over.max(under).max_element();
        assert!(gap >= RING_GAP - 0.1, "son {i} is {gap} from the ring");
    }
    p.check().unwrap();
}

/// **A flower whose center is inside a neighbor's rings is still a
/// flower** (#339): every petal's line runs through the rings it starts
/// in, which nothing can help, so the petals keep one radius and one
/// spacing, clear of the rings themselves.
///
/// Control: with a line through a ring counted as one through a node, no
/// regular arrangement is clear, and each petal went out along its own
/// ray.
#[test]
fn test_a_flower_inside_a_neighbors_rings_stays_even() {
    let _faces = any_face();
    let mut nodes = vec![sized(1, None, [0.0, 0.0], [100.0, 40.0], json!({}))];
    nodes.extend((2..6).map(|i| sized(i, Some(1), [-900.0, 100.0 * i as f32], [100.0, 40.0], json!({}))));
    nodes.push(sized(
        9,
        None,
        [130.0, -100.0],
        [200.0, 240.0],
        json!({"frame": wide(60.0)}),
    ));
    let mut p = Projected::new(load_map(json!({ "nodes": nodes })));
    assert_eq!(
        meeting(&p, &[1, 9]),
        [(1, 9)],
        "precondition: node 1 is in the ring"
    );
    lay(&mut p, "flower", 1, false);
    let sons = [2, 3, 4, 5];
    assert_eq!(meeting(&p, &[2, 3, 4, 5, 9]), [], "no son is in it");
    let petals = round_one(&p, &sons);
    assert!(even(&petals), "an even flower: {petals:?}");
}

/// **A flower's lines pass no ring where a turn of it avoids that**
/// (#339): node 9 draws a ring over the first petal's line and over no
/// petal, and the flower is turned at the same radius.
///
/// Controls: with the first arrangement whose petals are clear taken, the
/// first petal stayed at the top; with no ring drawn, run here, it is.
#[test]
fn test_a_flower_turns_its_lines_off_a_ring() {
    let mut nodes = vec![sized(1, None, [0.0, 0.0], [100.0, 40.0], json!({}))];
    nodes.extend((2..5).map(|i| sized(i, Some(1), [0.0, 0.0], [100.0, 40.0], json!({}))));
    nodes.push(sized(9, None, [0.0, 0.0], [10.0, 10.0], json!({})));
    let doc = load_map(json!({ "nodes": nodes }));
    let radius = 100.0 + RADIAL_PADDING;
    let first = |rings: Option<(Rect, NodeShape)>| {
        let mut given: FxHashMap<NodeId, Footprint> = (1..5)
            .map(|i| {
                let rect = Rect::new(Vec2::ZERO, Vec2::new(100.0, 40.0));
                (ident(&doc, i), rect.into())
            })
            .collect();
        let rect = Rect::new(Vec2::new(-20.0, -60.0), Vec2::splat(10.0));
        let ringed = Footprint {
            rect,
            text: None,
            rings,
        };
        given.insert(ident(&doc, 9), ringed);
        let mut laid = doc.clone();
        let request = asked(&laid, &Given(given), "flower", 1);
        laid.apply(request, ChangeSource::Edit).unwrap();
        at(&laid, &[2])[0]
    };
    let top = Vec2::new(0.0, -radius);
    assert!(
        (first(None) - top).length() < 0.1,
        "control: no ring, straight up"
    );
    let ring = Rect::new(Vec2::new(-30.0, -70.0), Vec2::new(90.0, 40.0));
    let turned = first(Some((ring, NodeShape::Rectangle)));
    assert!((turned - top).length() > 1.0, "turned off the ring: {turned}");
    assert!(
        (turned.length() - radius).abs() < 0.1,
        "at the same radius: {turned}"
    );
}

/// **A cascade keeps its rows and its siblings clear of each other's
/// rings** (#339): node 1 and its son 3 have wide rings; the tops of what
/// the row under node 1 draws are at one height, every node of the map is
/// clear of every other, siblings that draw nothing outside their
/// rectangles keep the old gap, and 3 stands farther from 2, whose lines
/// turn aside beside it.
///
/// Controls: by rectangles alone, run here, the rings overlap the sons
/// and the parent; with the sibling gap left as it was, 3's rings meet its
/// neighbor's; with no room for the lines beside a node, 3 stands as near to
/// 2 as to 4; with the tops of rectangles instead of rings in one line, the
/// row is uneven.
#[test]
fn test_a_cascade_keeps_clear_of_rings() {
    let _faces = any_face();
    let map = || {
        let plain = |i, parent| {
            sized(
                i,
                Some(parent),
                [-900.0, 100.0 * i as f32],
                [120.0, 40.0],
                json!({}),
            )
        };
        let ringed = |i, parent, at| sized(i, parent, at, [160.0, 80.0], json!({"frame": wide(40.0)}));
        let nodes = json!([
            ringed(1, None, [0.0, 0.0]),
            plain(2, 1),
            plain(6, 2),
            plain(7, 2),
            ringed(3, Some(1), [900.0, 900.0]),
            plain(4, 1),
            plain(5, 1),
        ]);
        Projected::new(load_map(json!({ "nodes": nodes })))
    };
    let all: Vec<u32> = (1..8).collect();
    let mut before = map();
    lay(&mut before, "cascade", 1, true);
    let met = meeting(&before, &all);
    assert!(met.contains(&(1, 3)) && met.contains(&(2, 3)), "control: {met:?}");
    let mut p = map();
    lay(&mut p, "cascade", 1, false);
    assert_eq!(meeting(&p, &all), [], "nothing meets");
    let [two, three, four, five] = [2, 3, 4, 5].map(|i| drawn(&p, i));
    for other in [three, four, five] {
        let level = other.bounds().origin.y - two.bounds().origin.y;
        assert!(level.abs() < 0.01, "one row: {level}");
    }
    let gap = five.rect.origin.x - four.rect.max().x;
    assert!(
        (gap - SIBLING_GAP).abs() < 0.01,
        "ring-less siblings keep their gap: {gap}"
    );
    let ring = four.bounds().origin.x - three.bounds().max().x;
    assert!((ring - RING_GAP).abs() < 0.01, "the ring keeps its own: {ring}");
    let turn = three.bounds().origin.x - two.bounds().max().x;
    assert!(turn > 2.0 * RING_GAP, "and more beside 2's lines: {turn}");
    p.check().unwrap();
}

/// The stars round a lightly ringed node, as in the sample of #339.
pub(super) fn stars() -> Value {
    json!({"fit": "repeat", "rings": [{"size": 0.2, "spans": [{"text": "✦ "}]}]})
}

/// The three rings round a widely ringed node of that sample.
pub(super) fn verses() -> Value {
    json!({"fit": "fit", "gap": 9.0, "rings": [
        {"size": 0.13, "sides": {"content": "✦"}, "spans": [
            {"text": "To every thing there is a season, and a time to every purpose under the heaven "}]},
        {"fit": "repeat", "size": 0.12, "spans": [{"text": "a time to plant, and a time to pluck up "}]},
        {"fit": "repeat", "spacing": 9.0, "size": 0.07, "spans": [{"text": "✦ "}]},
    ]})
}

/// Node 1, of size `parent` and with `more` of its fields, over a row of
/// `sons` lightly ringed sons, the one at `heavy` widely ringed, cascaded;
/// and how many glyphs of each son's line are hidden.
fn cascaded(parent: [f32; 2], more: Value, sons: u32, heavy: Option<u32>) -> (Projected, Vec<usize>) {
    let mut nodes = vec![sized(1, None, [0.0, 0.0], parent, more)];
    for k in 0..sons {
        let (size, frame) = match heavy == Some(k) {
            true => ([240.0, 120.0], verses()),
            false => ([180.0, 64.0], stars()),
        };
        let line = json!({"fit": "repeat", "size": 15.0, "spans": [{"text": "✦ · "}]});
        let more = json!({"shape": "ellipse", "frame": frame, "connector": line});
        nodes.push(sized(
            2 + k,
            Some(1),
            [-900.0 + 30.0 * k as f32, 400.0],
            size,
            more,
        ));
    }
    let mut p = Projected::new(load_map(json!({ "nodes": nodes })));
    lay(&mut p, "cascade", 1, false);
    let hidden = (2..2 + sons).map(|i| left_out(&p, path_of(&p, i))).collect();
    (p, hidden)
}

/// **No line from a parent to its row is hidden behind a sibling's rings**
/// (#339): rows of three and four lightly ringed sons, none of them widely
/// ringed or one, in every place, under a parent with wide, light or no
/// rings. A row without rings keeps the old gap, under light rings too.
///
/// Controls: with the gap that only keeps the rings apart, the channel is
/// too narrow, and with a drop that does not grow with the spread either,
/// lines run behind a sibling's rings; with every row given the channel, the
/// last rows move.
#[test]
fn test_a_cascades_lines_keep_clear_of_the_rows_rings() {
    let _faces = any_face();
    let ringed = |rings: Value| json!({"shape": "ellipse", "frame": rings});
    let parents = [
        ("wide", [360.0, 200.0], ringed(verses())),
        ("light", [200.0, 80.0], ringed(stars())),
        ("bare", [200.0, 80.0], json!({"shape": "ellipse"})),
    ];
    let (mut behind, mut channels) = (Vec::new(), Vec::new());
    for (name, size, more) in &parents {
        for sons in 3..=4 {
            for heavy in std::iter::once(None).chain((0..sons).map(Some)) {
                let (p, hidden) = cascaded(*size, more.clone(), sons, heavy);
                if hidden.iter().any(|&n| n > 0) {
                    behind.push((*name, sons, heavy, hidden));
                }
                let [parent, first] = [1, 2].map(|i| drawn(&p, i).bounds());
                channels.push(first.origin.y - parent.max().y);
            }
        }
    }
    assert!(behind.is_empty(), "lines run behind rings: {behind:?}");
    // A widely ringed son sets the others farther aside, so their lines
    // need more.
    assert!(
        channels.iter().all(|c| *c > LINE_CHANNEL - 0.01),
        "the channel at least: {channels:?}"
    );

    let plain = |i| sized(i, Some(1), [-900.0, 100.0 * i as f32], [120.0, 40.0], json!({}));
    for (_, size, more) in &parents[1..] {
        let nodes = json!([
            sized(1, None, [0.0, 0.0], *size, more.clone()),
            plain(2),
            plain(3)
        ]);
        let mut p = Projected::new(load_map(json!({ "nodes": nodes })));
        lay(&mut p, "cascade", 1, false);
        let gap = drawn(&p, 2).rect.origin.y - drawn(&p, 1).rect.max().y;
        assert!((gap - ROW_GAP).abs() < 0.01, "a row without rings: {gap}");
    }
}

/// **What a layout gives hangs on the map alone** (#339): laid on a map
/// just loaded, on one whose ringed neighbor was drawn elsewhere and then
/// moved there, and again after an undo, the sons land in the same places.
///
/// Control: with a region left where it was first drawn, the second flower
/// was laid through the ring.
#[test]
fn test_a_layout_over_rings_hangs_on_the_map_alone() {
    let _faces = any_face();
    let sons = [2, 3, 4];
    let mut fresh = beside_a_ring(NEAR);
    let start = at(&fresh.doc, &sons);
    lay(&mut fresh, "flower", 1, false);
    let want = at(&fresh.doc, &sons);
    assert_ne!(want, start, "precondition: the layout moves them");

    let mut moved = beside_a_ring([3000.0, 3000.0]);
    let nine = ident(&moved.doc, 9);
    moved.apply(place(vec![nine], NEAR.into())).unwrap();
    lay(&mut moved, "flower", 1, false);
    assert_eq!(at(&moved.doc, &sons), want, "after the ring was brought there");

    fresh.doc.undo();
    fresh.sync_and_discard();
    assert_eq!(at(&fresh.doc, &sons), start, "undone");
    lay(&mut fresh, "flower", 1, false);
    assert_eq!(at(&fresh.doc, &sons), want, "again after an undo");
    fresh.check().unwrap();
}

/// **A footprint's own geometry**: a segment crosses it exactly when a
/// point of the segment is inside a part of it, by a dense walk along
/// random segments; and the empty corner of an ellipse's rings is no part
/// of it, nor is a shared edge.
///
/// Controls: with an ellipse's box tested as a box, the walk disagrees;
/// with `meets` reading the boxes alone, the corner met.
#[test]
fn test_a_footprint_is_met_and_crossed_by_its_shapes() {
    let rect = Rect::new(Vec2::new(-20.0, -10.0), Vec2::new(40.0, 20.0));
    let hull = Rect::new(Vec2::new(-100.0, -60.0), Vec2::new(200.0, 120.0));
    let text = Rect::new(Vec2::new(0.0, -8.0), Vec2::new(130.0, 16.0));
    for shape in [NodeShape::Rectangle, NodeShape::Ellipse] {
        let drawn = Footprint {
            rect,
            text: Some(text),
            rings: Some((hull, shape)),
        };
        let inside = |p: Vec2| {
            let within = |r: Rect| r.origin.x < p.x && p.x < r.max().x && r.origin.y < p.y && p.y < r.max().y;
            let ring = match shape {
                NodeShape::Rectangle => within(hull),
                NodeShape::Ellipse => (p / Vec2::new(100.0, 60.0)).length() < 1.0,
            };
            within(rect) || within(text) || ring
        };
        let (mut crossed, mut clear) = (0, 0);
        for k in 0..2000_u32 {
            let along =
                |a: u32, b: u32| Vec2::new((k * a % 401) as f32 - 200.0, (k * b % 301) as f32 - 150.0);
            let (a, b) = (along(7919, 104_729), along(15_485, 32_452));
            // A segment that only grazes is told apart by neither walk.
            let deep = |by: f32| (0..=2000).any(|t| inside(a.lerp(b, t as f32 / 2000.0) * by));
            if deep(1.01) != deep(0.99) {
                continue;
            }
            assert_eq!(drawn.crossed_by(a, b), deep(1.0), "{shape:?} {a} to {b}");
            crossed += usize::from(deep(1.0));
            clear += usize::from(!deep(1.0));
        }
        assert!(crossed > 200 && clear > 200, "both kinds: {crossed} and {clear}");
        let corner: Footprint = Rect::new(Vec2::new(80.0, 45.0), Vec2::splat(15.0)).into();
        assert_eq!(
            drawn.meets(&corner),
            shape == NodeShape::Rectangle,
            "{shape:?}'s corner"
        );
        assert_eq!(corner.meets(&drawn), drawn.meets(&corner), "symmetric");
        let touching: Footprint = Rect::new(Vec2::new(130.0, -8.0), Vec2::splat(16.0)).into();
        assert!(!drawn.meets(&touching), "a shared edge");
        let moved = drawn.at(Vec2::new(480.0, -10.0));
        assert_eq!(
            moved.bounds().origin,
            drawn.bounds().origin + Vec2::new(500.0, 0.0)
        );
        assert_eq!(moved.overhang(), (Vec2::new(80.0, 50.0), Vec2::new(110.0, 50.0)));
    }
}
