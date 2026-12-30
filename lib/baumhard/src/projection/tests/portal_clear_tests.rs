// SPDX-License-Identifier: MPL-2.0

//! Portal ends kept clear of the paths leaving their node (#394): an end
//! whose `border_t` is unset takes the nearest place along its node's
//! outline that the node's connectors, its line links and its ends whose
//! `border_t` is set leave free, as far out as the end reaches
//! (`geometry::portal_walls`, `geometry::held_clear`), and an end whose
//! `border_t` is set sits where it says. Read from what the projector
//! placed — glyph inks from the placed runs' metrics — and every
//! projector test ends on the oracle, the two sweeps after an edit to
//! each layout.

use glam::Vec2;
use serde_json::{json, Value};

use crate::arena::NodeId;
use crate::document::element::DocKind;
use crate::document::resolve::{resolve_portal_end, BorderPoint};
use crate::flow::{Curve, Rect};
use crate::projection::geometry::{
    held_apart, held_clear, held_round, marker_size, on_outline, portal_along, portal_point, portal_walls,
    reach, Leaving, RoundEnd,
};
use crate::projection::stages::MARKER_AIR;
use crate::projection::state::{Placed, UnitBody};
use crate::projection::tests::maps::{ident, kid, kids, load_map, node, text_section};
use crate::projection::tests::support::Projected;

/// The canvas box of each inked glyph of `placed`: its pen the run's
/// baseline below its box's corner, its ink about the pen as shaped.
fn inks(placed: &Placed) -> Vec<Rect> {
    let baseline = placed.run.baseline();
    placed
        .placed
        .glyphs
        .iter()
        .filter_map(|g| {
            let ink = placed.run.glyphs[g.glyph as usize].ink?;
            let pen = g.pos + Vec2::new(0.0, baseline);
            Some(Rect::new(pen + ink.min, ink.max - ink.min))
        })
        .collect()
}

/// Whether any box of `a` overlaps any of `b`, edges that only meet
/// apart.
fn touch(a: &[Rect], b: &[Rect]) -> bool {
    a.iter().any(|a| {
        b.iter().any(|b| {
            a.origin.x < b.max().x
                && b.origin.x < a.max().x
                && a.origin.y < b.max().y
                && b.origin.y < a.max().y
        })
    })
}

/// The issue's map: node 1, "One", at the origin, with a child, node 2,
/// at (300, 0), and a portal to node 3 at (600, 0) whose end at node 1 is
/// `end` — so the connector to node 2 and the portal toward node 3 leave
/// one side of node 1.
fn issue_map(end: Value) -> Projected {
    Projected::new(load_map(json!({"nodes": [
        node(1, None, json!({"sections": [text_section("One")], "links": [
            {"to": 3, "kind": "portal", "ends": [end, {}]}
        ]})),
        node(2, Some(1), json!({"position": [300.0, 0.0], "sections": [text_section("Two")]})),
        node(3, None, json!({"position": [600.0, 0.0], "sections": [text_section("Three")]})),
    ]})))
}

/// Node 1's portal link.
fn portal_of(p: &Projected) -> NodeId {
    kid(&p.doc, ident(&p.doc, 1), DocKind::Link)
}

/// The inks of the end at node 1 of `portal`'s marker, and where it
/// centers.
fn marker(p: &Projected, portal: NodeId) -> (Vec<Rect>, Vec2) {
    let UnitBody::Portal(state) = &p.projector.units[&portal].body else {
        panic!("a portal");
    };
    let end = &state.end[0];
    (
        inks(end.marker.placed.as_ref().expect("its marker is placed")),
        end.center.expect("its end is placed"),
    )
}

/// The inks of node 2's connector: its body and its caps.
fn connector_inks(p: &Projected) -> Vec<Rect> {
    let connector = kid(&p.doc, ident(&p.doc, 2), DocKind::Connector);
    let UnitBody::Line(line) = &p.projector.units[&connector].body else {
        panic!("a drawn connector");
    };
    line.flows
        .iter()
        .filter_map(|f| f.placed.as_ref())
        .flat_map(inks)
        .collect()
}

/// Where the end at node 1 of `portal`, `border_t` unset, faces and where
/// it is held: its places along node 1's outline.
fn faced_and_held(p: &Projected, portal: NodeId) -> (f32, f32) {
    let UnitBody::Portal(state) = &p.projector.units[&portal].body else {
        panic!("a portal");
    };
    (state.at[0].expect("its end faces node 3").along, state.held[0])
}

/// Where `portal_place` centers the end at node 1 of `portal`'s marker at
/// `along`: the outline's point there, moved by the end's offset and
/// the marker's reach along the normal.
fn center_at(p: &Projected, portal: NodeId, along: f32) -> Vec2 {
    let UnitBody::Portal(state) = &p.projector.units[&portal].body else {
        panic!("a portal");
    };
    let end = &state.end[0];
    let id = end.marker.id.expect("its marker element");
    let offset = resolve_portal_end(p.doc.tree(), id, &mut ()).offset;
    let outline = p.projector.nodes[&ident(&p.doc, 1)].outline;
    let (point, normal) = portal_point(&outline, along, offset);
    let size = marker_size(&end.marker.flow.as_ref().expect("shaped").shaped);
    let run = &end.marker.flow.as_ref().expect("shaped").shaped;
    let off = p.projector.stand_off(ident(&p.doc, 1), run, normal);
    point + normal * (off + reach(normal, size))
}

/// **A portal end with `border_t` unset does not sit on a connector that
/// leaves the same side of its node** — the issue's reproduction: the
/// portal toward node 3 faces node 1's right side's midpoint, where the
/// connector to node 2 leaves; its marker's ink is held clear of the
/// connector's.
///
/// Precondition: where it faces, the marker's ink would touch the
/// connector's — the map reproduces the issue.
///
/// Control: `held_clear` returning `held_apart` (the walls ignored) is
/// red at the assertion.
#[test]
fn test_projection_a_portal_end_keeps_clear_of_a_connector_leaving_its_side() {
    let mut p = issue_map(json!({}));
    let portal = portal_of(&p);
    let (own, center) = marker(&p, portal);
    let connector = connector_inks(&p);
    assert!(
        !own.is_empty() && connector.len() >= 4,
        "precondition: the marker and the connector draw ink, {} and {}",
        own.len(),
        connector.len()
    );
    let (faced, held) = faced_and_held(&p, portal);
    let shift = center_at(&p, portal, faced) - center;
    let there: Vec<Rect> = own.iter().map(|r| Rect::new(r.origin + shift, r.size)).collect();
    assert!(
        touch(&there, &connector),
        "precondition: where it faces, {faced}, the marker's ink would touch the connector's"
    );
    assert!(
        !touch(&own, &connector),
        "the marker, held at {held} from {faced}, centered at {center}, touches the connector's ink"
    );
    p.check().unwrap();
}

/// **A portal's marker stands clear of its ring's ink** (ruling B61.1 on
/// #421), on whichever side its end sits, square on or toward a corner:
/// its ink is `MARKER_AIR` of its size from the box round the ring's inks,
/// as far on one side as on another, for a marker that the font sets
/// nearer than that.
///
/// Controls: `stand_off` answering none is red, and so is one measured to
/// the marker's box instead of its ink.
#[test]
fn test_projection_a_portal_marker_stands_clear_of_its_rings_ink() {
    for (x, y) in [
        (900.0, 0.0),
        (0.0, 900.0),
        (-900.0, 0.0),
        (0.0, -900.0),
        (700.0, 500.0),
    ] {
        let ringed = json!({"min_size": [160.0, 120.0],
            "frame": {"fit": "repeat", "rings": [{"size": 0.12, "spans": [{"text": "\u{2756} "}]}]},
            "links": [{"to": 3, "kind": "portal"}]});
        let p = Projected::new(load_map(json!({"nodes": [
            node(1, None, ringed),
            node(3, None, json!({"position": [x, y]})),
        ]})));
        let ring = p.projector.reach(ident(&p.doc, 1)).expect("placed");
        assert!(ring.size.y > 120.0, "precondition: the ring goes round: {ring:?}");
        let (own, _) = marker(&p, portal_of(&p));
        let own = own.into_iter().reduce(|a, b| a.union(&b)).expect("it draws ink");
        let gap = (ring.origin - own.max())
            .max(own.origin - ring.max())
            .max_element();
        let air = MARKER_AIR * own.size.max_element();
        assert!(
            (gap - air).abs() < 0.5,
            "toward ({x}, {y}): {gap} from the ring's ink, not {air}"
        );
    }
}

/// **An end whose `border_t` is set sits exactly where it says**, a
/// connector there or not: at the place the issue's portal faces, on the
/// connector's start, it is drawn at the outline's point `border_t` of
/// the way round, as `portal_place` sets it, and no wall moves it.
///
/// Control: an end with `border_t` set read as one with it unset (held
/// clear like one) is red at the first assertion.
#[test]
fn test_projection_a_portal_end_at_its_border_t_is_drawn_there_over_a_connector() {
    let free = issue_map(json!({}));
    let (faced, _) = faced_and_held(&free, portal_of(&free));
    let outline = free.projector.nodes[&ident(&free.doc, 1)].outline;
    let (_, perimeter) = portal_along(&outline, BorderPoint::Auto, Vec2::ZERO);
    let border_t = faced / perimeter;
    let mut p = issue_map(json!({"border_t": border_t}));
    let portal = portal_of(&p);
    let (own, center) = marker(&p, portal);
    let want = center_at(&p, portal, border_t * perimeter);
    assert!(
        center.distance(want) < 1e-3,
        "the end at border_t {border_t} centers at {center}, not {want}"
    );
    assert!(
        touch(&own, &connector_inks(&p)),
        "precondition of the claim that it is not moved: it sits on the connector's ink"
    );
    p.check().unwrap();
}

/// **A drag's first write keeps a held end where it is drawn**: the
/// `(border_t, offset)` the drag's inverse (`Projector::portal_place_at`,
/// #395) reads off the issue's end, held clear of the connector, at its
/// drawn center, written, draws it there again — set, its `border_t` is
/// taken as given, on the arc a held end is placed along, so the grab
/// does not jump.
///
/// Control: the inverse not taking off the marker's reach is red.
#[test]
fn test_projection_a_held_end_given_the_border_t_its_drag_reads_stays_put() {
    use crate::document::mutation::ops::{DocMutation, PortalEndOp};
    use crate::document::tests::writer_support::{request, single};
    let mut p = issue_map(json!({}));
    let portal = portal_of(&p);
    let (faced, held) = faced_and_held(&p, portal);
    assert!(
        (faced - held).abs() > 1.0,
        "precondition: the end is held off where it faces, {held} from {faced}"
    );
    let (_, center) = marker(&p, portal);
    let UnitBody::Portal(state) = &p.projector.units[&portal].body else {
        panic!("a portal");
    };
    let end = state.end[0].marker.id.expect("its marker element");
    let (border_t, offset) = p
        .projector
        .portal_place_at(&p.doc, end, false, center)
        .expect("a drawn end");
    for (op, why) in [
        (PortalEndOp::SetBorderT(Some(border_t)), "set its border_t"),
        (PortalEndOp::SetOffset(Some(offset)), "set its offset"),
    ] {
        let mutation = single(DocKind::PortalEnd, DocMutation::PortalEnd(op));
        p.apply(request(mutation, vec![end], why)).unwrap();
    }
    let (_, after) = marker(&p, portal);
    assert!(
        after.distance(center) < 1e-2,
        "given border_t {border_t} and offset {offset}, the end moved from {center} to {after}"
    );
    p.check().unwrap();
}

/// **The end is held again when the paths leaving its node change, and
/// the update equals a fresh projection.** Node 2 moved below node 1
/// takes its connector off node 1's right side: the end, which nothing
/// about the portal itself moved, goes back to where it faces; moved
/// back, it is held clear again.
///
/// Preconditions, that each move moves the end: held off where it faces
/// at first, where it faces with node 2 below, held as at first with
/// node 2 back.
///
/// Control: phase C not holding a node's portal ends again after
/// fanning its sides is red at the first `check`.
#[test]
fn test_projection_a_portal_end_is_held_again_when_a_connector_leaves_its_side() {
    use crate::document::mutation::ops::{DocMutation, NodeOp};
    use crate::document::tests::writer_support::{request, single};
    let mut p = issue_map(json!({}));
    let portal = portal_of(&p);
    let (faced, held) = faced_and_held(&p, portal);
    assert!(
        (faced - held).abs() > 1.0,
        "precondition: the end is held off where it faces, {held} from {faced}"
    );
    let two = ident(&p.doc, 2);
    for (to, clear) in [(Vec2::new(0.0, 300.0), false), (Vec2::new(300.0, 0.0), true)] {
        let mutation = single(DocKind::Node, DocMutation::Node(NodeOp::SetPosition(to)));
        p.apply(request(mutation, vec![two], "move node 2")).unwrap();
        p.check().unwrap();
        let (faced, now) = faced_and_held(&p, portal);
        // Within a rounding: an end clear of every wall is placed from its
        // stretch's start and back.
        if clear {
            assert!(
                (now - held).abs() < 1e-3,
                "precondition: moved back, the end is held where it was, {held}, not {now}"
            );
        } else {
            assert!(
                (now - faced).abs() < 1e-3,
                "precondition: with no path on its side, the end sits where it faces, {faced}, not {now}"
            );
        }
    }
}

/// **The end is held again when a path leaving its node is fanned again
/// at the path's other end**, and the update equals a fresh projection:
/// node 4, a child of node 2, moved to node 2's left joins the side the
/// connector from node 1 arrives at, whose fan there turns that
/// connector's curve — near node 1 too, where the portal end keeps
/// clear of it. Nothing at node 1 itself was touched.
///
/// Precondition: the move holds the end at another place.
///
/// Control: phase C not holding the portal ends at a path's other end
/// when its fan changes is red at the `check`.
#[test]
fn test_projection_a_portal_end_is_held_again_when_a_path_is_fanned_at_its_far_end() {
    use crate::document::mutation::ops::{DocMutation, NodeOp};
    use crate::document::tests::writer_support::{request, single};
    let mut p = Projected::new(load_map(json!({"nodes": [
        node(1, None, json!({"sections": [text_section("One")], "links": [
            {"to": 3, "kind": "portal"}
        ]})),
        node(2, Some(1), json!({"position": [250.0, -60.0], "sections": [text_section("Two")]})),
        node(4, Some(2), json!({"position": [250.0, 100.0], "sections": [text_section("Four")]})),
        node(3, None, json!({"position": [600.0, -100.0], "sections": [text_section("Three")]})),
    ]})));
    let portal = portal_of(&p);
    let (_, before) = faced_and_held(&p, portal);
    let four = ident(&p.doc, 4);
    let mutation = single(
        DocKind::Node,
        DocMutation::Node(NodeOp::SetPosition(Vec2::new(100.0, -60.0))),
    );
    p.apply(request(mutation, vec![four], "move node 4 to node 2's left"))
        .unwrap();
    p.check().unwrap();
    let (_, after) = faced_and_held(&p, portal);
    assert_ne!(after, before, "precondition: the move holds the end elsewhere");
}

/// Node 1 with two portals to node 3 at (600, 0), so that their ends at
/// node 1 face one place: the first's end there is `end`, the second's has
/// no `border_t`. And both portals, in that order.
fn two_portals(end: Value) -> (Projected, [NodeId; 2]) {
    let p = Projected::new(load_map(json!({"nodes": [
        node(1, None, json!({"sections": [text_section("One")], "links": [
            {"to": 3, "kind": "portal", "ends": [end, {}]}, {"to": 3, "kind": "portal"}
        ]})),
        node(3, None, json!({"position": [600.0, 0.0], "sections": [text_section("Three")]})),
    ]})));
    let links = kids(&p.doc, ident(&p.doc, 1), DocKind::Link);
    let portals = [links[0], links[1]];
    (p, portals)
}

/// Where both ends of [`two_portals`] face, as a fraction of node 1's
/// outline.
fn faced_border_t() -> f32 {
    let (p, portals) = two_portals(json!({}));
    let outline = p.projector.nodes[&ident(&p.doc, 1)].outline;
    let (_, perimeter) = portal_along(&outline, BorderPoint::Auto, Vec2::ZERO);
    faced_and_held(&p, portals[1]).0 / perimeter
}

/// **An end with no `border_t` keeps clear of one whose `border_t` is
/// set** (#394, second review of #398): the first end set where both face
/// is drawn there, and the second is held off it, its marker's ink clear
/// of the first's.
///
/// Precondition: where the second faces, its marker's ink would touch the
/// first's.
///
/// Controls: the set end not walled off is red at the last assertion; the
/// set end held with the others, as one with no `border_t` is, is red at
/// its place.
#[test]
fn test_projection_a_portal_end_keeps_clear_of_one_whose_border_t_is_set() {
    let border_t = faced_border_t();
    let (mut p, [set, unset]) = two_portals(json!({"border_t": border_t}));
    let (_, perimeter) = portal_along(
        &p.projector.nodes[&ident(&p.doc, 1)].outline,
        BorderPoint::Auto,
        Vec2::ZERO,
    );
    let (fixed, fixed_center) = marker(&p, set);
    let want = center_at(&p, set, border_t * perimeter);
    assert!(
        fixed_center.distance(want) < 1e-3,
        "the end set at {border_t} centers at {fixed_center}, not {want}"
    );
    let (own, center) = marker(&p, unset);
    let (faced, held) = faced_and_held(&p, unset);
    let shift = center_at(&p, unset, faced) - center;
    let there: Vec<Rect> = own.iter().map(|r| Rect::new(r.origin + shift, r.size)).collect();
    assert!(
        touch(&there, &fixed),
        "precondition: where it faces, {faced}, its ink would touch the set end's"
    );
    assert!(
        !touch(&own, &fixed),
        "the end held at {held} from {faced} touches the one set at {}",
        border_t * perimeter
    );
    p.check().unwrap();
}

/// **The end is held again when another at its node is set, moved or
/// unset**, and each update equals a fresh projection: the first end set
/// where the second faces, moved round to node 1's far corner, and unset.
///
/// Preconditions, that each edit moves the second end: held off where it
/// faces by the first end's whole width once it is set there, where it
/// faces with the first moved away, and half as far off with the two held
/// apart alike.
///
/// Controls: an end with a `border_t` left out of its node's junction is
/// red at the first precondition; its junction not marked when it is set
/// where it already faces is red at the first `check`.
#[test]
fn test_projection_a_portal_end_is_held_again_when_another_is_set_or_unset() {
    use crate::document::mutation::ops::{DocMutation, PortalEndOp};
    use crate::document::tests::writer_support::{request, single};
    let border_t = faced_border_t();
    let (mut p, [first, second]) = two_portals(json!({}));
    let end = |p: &Projected| {
        let UnitBody::Portal(state) = &p.projector.units[&first].body else {
            panic!("a portal");
        };
        state.end[0].marker.id.expect("its marker element")
    };
    let mut off = Vec::new();
    for to in [Some(border_t), Some(0.99), None] {
        let mutation = single(
            DocKind::PortalEnd,
            DocMutation::PortalEnd(PortalEndOp::SetBorderT(to)),
        );
        let id = end(&p);
        p.apply(request(mutation, vec![id], "set the first end's border_t"))
            .unwrap();
        p.check().unwrap();
        let (faced, held) = faced_and_held(&p, second);
        off.push((held - faced).abs());
    }
    let UnitBody::Portal(state) = &p.projector.units[&first].body else {
        panic!("a portal");
    };
    let width = state.at[0].expect("its end is on node 1's outline").width;
    for (off, want) in off.iter().zip([width, 0.0, 0.5 * width]) {
        assert!(
            (off - want).abs() < 1e-2,
            "precondition: the second end is {off} off where it faces, not {want}"
        );
    }
}

/// **A set end drawn past where the others reach, or further in, is no
/// wall to them**: with the first end set where both face and moved 200
/// out, or 200 in, nothing of it is where the second is drawn, which sits
/// where it faces. Moved out by less than the second end reaches, it is
/// one.
///
/// Control: a set end walled off however far out it is drawn is red.
#[test]
fn test_projection_a_set_portal_end_drawn_out_of_reach_is_no_wall() {
    let border_t = faced_border_t();
    for (offset, clear) in [(200.0_f32, false), (-200.0, false), (4.0, true)] {
        let (mut p, [_, unset]) = two_portals(json!({"border_t": border_t, "offset": offset}));
        let (faced, held) = faced_and_held(&p, unset);
        assert_eq!(
            (held - faced).abs() > 1.0,
            clear,
            "the set end moved {offset} out: the other is held at {held}, facing {faced}"
        );
        p.check().unwrap();
    }
}

/// The distance between two places round an outline `perimeter` long,
/// the shorter way.
fn round(a: f32, b: f32, perimeter: f32) -> f32 {
    let d = (a - b).rem_euclid(perimeter);
    d.min(perimeter - d)
}

/// **With no walls, or walls that leave no room, `held_clear` is
/// `held_apart` bit for bit**, so a node no path leaves holds its portal
/// ends as before #394.
///
/// Control: the no-walls branch holding the ends on an outline one
/// longer is red.
#[test]
fn test_projection_held_clear_with_no_walls_is_held_apart() {
    let rows: [(&[(f32, f32)], f32); 4] = [
        (&[(0.0, 10.0), (10.0, 10.0), (11.0, 10.0), (12.0, 10.0)], 1000.0),
        (&[(2.0, 10.0), (995.0, 10.0)], 1000.0),
        (&[(0.0, 10.0), (100.0, 20.0), (104.0, 20.0)], 1000.0),
        (&[(3.0, 7.0), (40.0, 30.0), (41.5, 12.0), (90.0, 25.0)], 97.5),
    ];
    for (ends, perimeter) in rows {
        let apart = held_apart(ends, perimeter);
        let none = held_clear(ends, &[], perimeter);
        let whole = held_clear(ends, &[(10.0, perimeter + 1.0)], perimeter);
        for k in 0..ends.len() {
            assert_eq!(
                none[k].to_bits(),
                apart[k].to_bits(),
                "no walls: end {k} at {} not {}",
                none[k],
                apart[k]
            );
            assert_eq!(
                whole[k].to_bits(),
                apart[k].to_bits(),
                "a wall round the whole outline: end {k} at {} not {}",
                whole[k],
                apart[k]
            );
        }
    }
}

/// **An end facing into a wall takes the nearer of its edges' free
/// places, the later on a tie, as near as the wall allows** — half its
/// width past the edge — and ends that meet past an edge are held apart
/// there. Ends facing 10 into a wall 40 wide from its counterclockwise
/// edge, 20 (its middle) and 30 go to 475, 525 and 535.
///
/// Control: a tie going counterclockwise is red.
#[test]
fn test_projection_held_clear_takes_the_nearer_free_place_past_a_wall() {
    let ends = [(490.0, 10.0), (500.0, 10.0), (510.0, 10.0)];
    let held = held_clear(&ends, &[(500.0, 40.0)], 1000.0);
    for (k, want) in [475.0_f32, 525.0, 535.0].into_iter().enumerate() {
        assert!(
            (held[k] - want).abs() < 1e-3,
            "end {k}, facing {}, held at {} not {want}: {held:?}",
            ends[k].0,
            held[k]
        );
    }
}

/// Whether every one of `held` clears every wall by half its own width,
/// and its neighbors by half their widths summed, round an outline
/// `perimeter` long.
fn all_clear(ends: &[(f32, f32)], held: &[f32], walls: &[(f32, f32)], perimeter: f32) -> Result<(), String> {
    for (k, (&(_, width), &at)) in ends.iter().zip(held).enumerate() {
        for &(center, wall) in walls {
            let need = 0.5 * (width + wall);
            let apart = round(at, center, perimeter);
            if apart < need - 1e-3 {
                return Err(format!(
                    "end {k} at {at} is {apart} from the wall at {center}, needs {need}"
                ));
            }
        }
        for (j, (&(_, other), &there)) in ends.iter().zip(held).enumerate().skip(k + 1) {
            let need = 0.5 * (width + other);
            let apart = round(at, there, perimeter);
            if apart < need - 1e-3 {
                return Err(format!("ends {k} and {j} are {apart} apart, need {need}"));
            }
        }
    }
    Ok(())
}

/// **A stretch between two walls too short for the ends facing into it
/// spills one across a wall, and every end clears every wall** — three
/// ends 20 wide facing the middle of a stretch 40 long: two stay, packed
/// from wall to wall, the third is carried past the clockwise wall (the
/// two ways tie) to the stretch beyond it.
///
/// Control: no spill (the overflow kept, packed) is red.
#[test]
fn test_projection_held_clear_spills_an_end_past_a_wall_to_clear_them_all() {
    let walls = [(100.0, 20.0), (160.0, 20.0)];
    let ends = [(130.0, 20.0), (130.0, 20.0), (130.0, 20.0)];
    let held = held_clear(&ends, &walls, 1000.0);
    all_clear(&ends, &held, &walls, 1000.0).unwrap_or_else(|e| panic!("{e}: {held:?}"));
    for (k, want) in [120.0_f32, 140.0, 180.0].into_iter().enumerate() {
        assert!(
            (held[k] - want).abs() < 1e-3,
            "end {k} held at {} not {want}: {held:?}",
            held[k]
        );
    }
}

/// **Ends the free outline cannot hold are packed tight, centered on
/// their stretch, and over both its walls alike** — four ends 20 wide in
/// the one stretch 60 long a wall 40 wide leaves: 20 apart, centered on
/// the stretch's middle, each wall overlapped by 10.
///
/// Control: the packed ends set against the counterclockwise wall, not
/// centered, is red.
#[test]
fn test_projection_held_clear_packs_ends_the_outline_cannot_hold_centered() {
    let walls = [(50.0, 40.0)];
    let ends = [(100.0, 20.0), (100.0, 20.0), (100.0, 20.0), (100.0, 20.0)];
    let held = held_clear(&ends, &walls, 100.0);
    assert!(
        all_clear(&ends, &held, &walls, 100.0).is_err(),
        "precondition: they cannot all clear the wall"
    );
    // Round from the wall's clockwise edge, 70.
    let from: Vec<f32> = held.iter().map(|&h| (h - 70.0).rem_euclid(100.0)).collect();
    for (k, want) in [0.0_f32, 20.0, 40.0, 60.0].into_iter().enumerate() {
        assert!(
            (from[k] - want).abs() < 1e-3,
            "end {k} is {} past the wall, not {want}: {held:?}",
            from[k]
        );
    }
}

/// **Ends the free outline cannot hold share the overflow between the
/// stretches**: four ends 50 wide facing one of two stretches 80 long go
/// two to each, each pair packed 50 apart and centered on its stretch —
/// over each wall by 10 at most, not three in one stretch over its walls
/// by 35.
///
/// Control: an end moved only to a stretch with room for it whole is
/// red.
#[test]
fn test_projection_held_clear_shares_an_overflow_between_stretches() {
    let walls = [(0.0, 20.0), (100.0, 20.0)];
    let ends = [(50.0, 50.0); 4];
    let held = held_clear(&ends, &walls, 200.0);
    let mut sorted = held.clone();
    sorted.sort_by(f32::total_cmp);
    for (k, want) in [25.0_f32, 75.0, 125.0, 175.0].into_iter().enumerate() {
        assert!(
            (sorted[k] - want).abs() < 1e-3,
            "the ends, in order round the outline, are at {sorted:?}, not 25, 75, 125 and 175"
        );
    }
}

/// The issue's map grown into a hub: connectors to three nodes off its
/// right, the outer two curving away along its top and bottom, and one
/// to a node below; three portals facing its right side and its bottom.
fn hub_map() -> Projected {
    Projected::new(load_map(json!({"nodes": [
        node(1, None, json!({"sections": [text_section("The hub of this map")], "links": [
            {"to": 6, "kind": "portal"}, {"to": 7, "kind": "portal"}, {"to": 8, "kind": "portal"}
        ]})),
        node(2, Some(1), json!({"position": [300.0, -120.0], "sections": [text_section("North-east")]})),
        node(3, Some(1), json!({"position": [300.0, 0.0], "sections": [text_section("East")]})),
        node(4, Some(1), json!({"position": [300.0, 120.0], "sections": [text_section("South-east")]})),
        node(5, Some(1), json!({"position": [0.0, 200.0], "sections": [text_section("South")]})),
        node(6, None, json!({"position": [650.0, 10.0], "sections": [text_section("Far east")]})),
        node(7, None, json!({"position": [650.0, 60.0], "sections": [text_section("Far east, lower")]})),
        node(8, None, json!({"position": [10.0, 450.0], "sections": [text_section("Far south")]})),
    ]})))
}

/// **Portal ends keep clear of the whole of each path near their node,
/// not only its straight lead**: at the hub, connectors that curve away
/// along its sides past their leads, and three portal ends, none of whose
/// markers' ink touches any connector's.
///
/// Precondition: where they face, some marker's ink would touch a
/// connector's.
///
/// Control: the walls read from each path's first curve alone — its
/// straight lead — is red at the assertion.
#[test]
fn test_projection_portal_ends_keep_clear_of_paths_curving_along_their_node() {
    let mut p = hub_map();
    let hub = ident(&p.doc, 1);
    let portals = kids(&p.doc, hub, DocKind::Link);
    assert_eq!(portals.len(), 3, "precondition: three portals");
    let connectors: Vec<Rect> = (2..=5)
        .flat_map(|n| {
            let connector = kid(&p.doc, ident(&p.doc, n), DocKind::Connector);
            let UnitBody::Line(line) = &p.projector.units[&connector].body else {
                panic!("a drawn connector");
            };
            line.flows
                .iter()
                .filter_map(|f| f.placed.as_ref())
                .flat_map(inks)
                .collect::<Vec<_>>()
        })
        .collect();
    let mut faced_touch = false;
    for &portal in &portals {
        let (own, center) = marker(&p, portal);
        let (faced, held) = faced_and_held(&p, portal);
        let shift = center_at(&p, portal, faced) - center;
        let there: Vec<Rect> = own.iter().map(|r| Rect::new(r.origin + shift, r.size)).collect();
        faced_touch |= touch(&there, &connectors);
        assert!(
            !touch(&own, &connectors),
            "the marker held at {held} from {faced}, centered at {center}, touches a connector's ink"
        );
    }
    assert!(
        faced_touch,
        "precondition: where they face, some marker's ink would touch a connector's"
    );
    p.check().unwrap();
}

/// **Ends never overlap ends whenever their widths fit the perimeter**,
/// though a stretch is left overflowing: the review's probe, two walls
/// 2 wide leaving two stretches 48 long, and three ends 30 wide facing
/// one of them. Two must share a stretch and overlap its walls; none may
/// overlap another end, as the widths, 90, fit the perimeter, 100.
///
/// Control: the ends left as the stretches pack them, not held apart
/// after, is red.
#[test]
fn test_projection_held_clear_keeps_ends_off_each_other_when_a_stretch_overflows() {
    let walls = [(0.0, 2.0), (50.0, 2.0)];
    let ends = [(25.0, 30.0); 3];
    let held = held_clear(&ends, &walls, 100.0);
    for k in 0..3 {
        for j in k + 1..3 {
            let apart = round(held[k], held[j], 100.0);
            assert!(
                apart >= 30.0 - 1e-3,
                "ends {k} and {j} are {apart} apart, need 30: {held:?}"
            );
        }
    }
}

/// By how much each of `held` is over the walls, summed: for each end and
/// wall, half their widths summed less the distance between them.
fn over_walls(ends: &[(f32, f32)], held: &[f32], walls: &[(f32, f32)], perimeter: f32) -> f32 {
    ends.iter()
        .zip(held)
        .flat_map(|(&(_, width), &at)| {
            walls
                .iter()
                .map(move |&(center, wall)| (0.5 * (width + wall) - round(at, center, perimeter)).max(0.0))
        })
        .sum()
}

/// **An overflowing stretch pushes no end of another onto a wall while
/// that end's stretch has room**: the second review's probe, six ends 30
/// wide round an outline 200 long whose walls, 2 wide, leave stretches
/// 48, 32, 64 and 48 long. Three face the first, which holds one: one
/// goes to the last, two stay and overflow. The end in the 32-long
/// stretch between them and two that fill the next has 2 to move in: it
/// takes those, clear of both its walls, the end past the seam gives way
/// too, and the two that overflow take the rest.
///
/// Controls: the ends of every stretch unbounded in the fallback, as
/// plain `held_apart` holds them, is red at end 3, held at 70, over the
/// wall at 84 by 2; the fallback's ends left as the stretches pack them is
/// red at the ends apart.
#[test]
fn test_projection_held_clear_keeps_a_clear_end_clear_beside_an_overflowing_stretch() {
    let walls = [(0.0, 2.0), (50.0, 2.0), (84.0, 2.0), (150.0, 2.0)];
    let ends = [
        (25.0, 30.0),
        (25.0, 30.0),
        (25.0, 30.0),
        (60.0, 30.0),
        (117.0, 30.0),
        (117.0, 30.0),
    ];
    let held = held_clear(&ends, &walls, 200.0);
    all_clear(&ends[3..4], &held[3..4], &walls, 200.0)
        .unwrap_or_else(|e| panic!("end 3 has room in its stretch: {e}: {held:?}"));
    all_clear(&ends, &held, &[], 200.0).unwrap_or_else(|e| panic!("{e}: {held:?}"));
    let over = over_walls(&ends, &held, &walls, 200.0);
    assert!(over <= 12.0 + 1e-3, "over the walls by {over} in all: {held:?}");
    for (k, want) in [178.0_f32, 8.0, 38.0, 68.0, 102.0, 132.0].into_iter().enumerate() {
        assert!(
            round(held[k], want, 200.0) < 1e-3,
            "end {k} held at {} not {want}: {held:?}",
            held[k]
        );
    }
}

/// **Where the ends cannot all be apart within their stretches' walls,
/// the walls yield, by the least in all, and the ends stay apart**: four
/// walls 2 wide leave four stretches 48 long round an outline 200 long;
/// two ends 45 wide face the first, of which one goes to the second, over
/// it with the end 36 wide there, and one more end 36 wide is in each of
/// the other two. The two sharing a stretch need 81, and what is free
/// between the ends either side, moved as far off as their walls allow,
/// is 48, the two walls' 4, and 3 and 12 of their stretches: 67. So those
/// two go over their walls by the 14 more, not by less, and not onto the
/// two between them.
///
/// Control: each end put back within its bounds after the fit is red at
/// the ends apart.
#[test]
fn test_projection_held_clear_lets_walls_yield_before_ends_overlap() {
    let walls = [(0.0, 2.0), (50.0, 2.0), (100.0, 2.0), (150.0, 2.0)];
    let ends = [
        (25.0, 45.0),
        (25.0, 45.0),
        (75.0, 36.0),
        (125.0, 36.0),
        (175.0, 36.0),
    ];
    let held = held_clear(&ends, &walls, 200.0);
    all_clear(&ends, &held, &[], 200.0).unwrap_or_else(|e| panic!("{e}: {held:?}"));
    // The two that share the second stretch, and the two either side.
    let alone: Vec<usize> = (0..5)
        .filter(|&k| k == 3 || (k < 2 && held[k] < 50.0) || k == 4)
        .collect();
    assert_eq!(
        alone.len(),
        3,
        "precondition: one end in each other stretch: {held:?}"
    );
    let over: f32 = alone
        .iter()
        .map(|&k| over_walls(&ends[k..=k], &held[k..=k], &walls, 200.0))
        .sum();
    assert!(
        (over - 14.0).abs() < 1e-2,
        "the ends either side are over their walls by {over} in all, not 14: {held:?}"
    );
}

/// [`held_round`]'s places as [`held_clear`] gives them: on the outline,
/// and rounded.
fn held_there(ends: &[RoundEnd], perimeter: f64) -> Vec<f32> {
    held_round(ends, perimeter)
        .into_iter()
        .map(|place| on_outline(place, perimeter))
        .collect()
}

/// **Bounds that cannot all be met are left by the least in all, not by
/// the least squares**: two unbounded ends 40 wide between an end 20 wide
/// held to 0 or more and one held to 99 or less, whose centers must be 100
/// apart. One of the bounds is left by 1, wherever else the four would
/// rather be: their moves alone would put them 3.75 on, the last over its
/// bound by 4.75.
///
/// Control: a block whose bounds cannot all be met placed at its mean
/// alone is red.
#[test]
fn test_projection_held_round_leaves_its_bounds_by_the_least_in_all() {
    let end = |at: f64, width: f64, bounds| RoundEnd { at, width, bounds };
    let ends = [
        end(0.0, 20.0, Some((0.0, 30.0))),
        end(40.0, 40.0, None),
        end(80.0, 40.0, None),
        end(95.0, 20.0, Some((94.0, 99.0))),
    ];
    let held = held_there(&ends, 1000.0);
    for (k, want) in [0.0_f32, 30.0, 70.0, 100.0].into_iter().enumerate() {
        assert!(
            round(held[k], want, 1000.0) < 1e-3,
            "end {k} held at {} not {want}: {held:?}",
            held[k]
        );
    }
}

/// **Ends that fill the outline are held apart across its seam too**:
/// four ends 25 wide round an outline 100 long, the widest free stretch
/// before the first of them, by a hair. Held on the line cut there, the
/// first three push the first back past the cut, over the last by 3.2;
/// the line cut elsewhere pushes no end over another.
///
/// Control: the first cut's line kept, whatever it pushes across the cut,
/// is red.
#[test]
fn test_projection_held_apart_holds_ends_that_fill_the_outline_across_the_seam() {
    let ends = [(0.0, 25.0), (10.0, 25.0), (40.0, 25.0), (69.9, 25.0)];
    let held = held_apart(&ends, 100.0);
    all_clear(&ends, &held, &[], 100.0).unwrap_or_else(|e| panic!("{e}: {held:?}"));
}

/// Random numbers of `0..1`, in millionths, from `seed`.
fn units(mut seed: u32) -> impl FnMut() -> f64 {
    move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        f64::from(seed % 1_000_000) / 1_000_000.0
    }
}

/// `n` ends round an outline `perimeter` long, at random places, that just
/// fill it: one `narrow` wide, the others of random widths, scaled to take
/// the rest. Only rounding each width to an `f32` leaves them over the
/// perimeter or short of it, by half a rounding of it at most.
fn filled_ring(unit: &mut impl FnMut() -> f64, n: usize, perimeter: f32, narrow: f64) -> Vec<(f32, f32)> {
    let length = f64::from(perimeter);
    let raw: Vec<f64> = (1..n).map(|_| 0.1 + unit()).collect();
    let scale = (length - narrow) / raw.iter().sum::<f64>();
    let mut ends: Vec<(f32, f32)> = std::iter::once(narrow)
        .chain(raw.iter().map(|w| w * scale))
        .map(|width| ((unit() * length) as f32, width as f32))
        .collect();
    ends.sort_by(|a, b| a.0.total_cmp(&b.0));
    ends
}

/// The most by which any two neighbors of `ends`, in their order round an
/// outline `perimeter` long, overlap where they are held, in `f64`: half
/// their widths summed less how far apart their places are.
fn most_overlap(ends: &[(f32, f32)], held: &[f32], perimeter: f32) -> f64 {
    let (n, perimeter) = (ends.len(), f64::from(perimeter));
    (0..n)
        .map(|i| {
            let j = (i + 1) % n;
            let on = (f64::from(held[j]) - f64::from(held[i])).rem_euclid(perimeter);
            0.5 * (f64::from(ends[i].1) + f64::from(ends[j].1)) - on.min(perimeter - on)
        })
        .fold(0.0, f64::max)
}

/// The most that ends which fit may overlap by where they are held: the
/// tolerance — a hundred-thousandth of the perimeter, a hundredth of the
/// narrowest end at most, two roundings of the perimeter at least — and
/// the one rounding that the places of two ends are off by together.
fn overlap_allowed(perimeter: f32, narrow: f64) -> f64 {
    let (length, rounding) = (f64::from(perimeter), f64::from(f32::EPSILON * perimeter));
    (1e-5 * length).min(0.01 * narrow).max(2.0 * rounding) + rounding
}

/// **Many ends that just fill a long outline are held apart too**, one of
/// them narrow, so that the tolerance is no more than four roundings of
/// the perimeter: 160 ends round 20 000, whose widths summed one by one in
/// `f32` round by more than that; and 400 round 200 000, whose levels
/// summed in `f32` for the one level nearest all of them put it off, and the
/// draws of the ends from it, summed up to a cut, off by as much for each.
///
/// Controls: the widths summed in `f32` is red at the first, by 137.6, the
/// ring read as too full and left as its first cut holds it; a block's
/// levels summed in `f32` is red at the second, by 33.6, the wrong cut
/// found.
#[test]
fn test_projection_held_apart_holds_many_ends_that_just_fill_a_long_outline() {
    for (seed, n, perimeter, narrow) in [(56, 160, 20_000.0_f32, 0.8), (38_809, 400, 200_000.0, 8.0)] {
        let ends = filled_ring(&mut units(seed), n, perimeter, narrow);
        let widths: f64 = ends.iter().map(|e| f64::from(e.1)).sum();
        assert!(
            widths <= f64::from(perimeter),
            "precondition: {n} ends fit, {widths} wide"
        );
        let over = most_overlap(&ends, &held_apart(&ends, perimeter), perimeter);
        let allowed = overlap_allowed(perimeter, narrow);
        assert!(
            over <= allowed,
            "{n} ends round {perimeter} overlap by {over}, not {allowed} at most"
        );
    }
}

/// **Nor do any that just fill it, in 1200 random rings**: 160 ends round
/// 20 000, 400 round 200 000, and from two to sixty round outlines from 100
/// to a million long, the narrowest from a millionth of the outline to an
/// even share of it. Their widths, each rounded to an `f32`, come to a hair
/// more than the outline in half of them: those fit it too.
///
/// Precondition: a third of the rings are such a hair over.
///
/// Controls: the widths summed in `f32`; the ends packed tight in `f32`; and
/// a tolerance with no floor for rounding, with which a ring a hair over is
/// read as too full, are each red.
#[test]
fn test_projection_held_apart_holds_any_ends_that_just_fill_the_outline() {
    let mut unit = units(423);
    let (mut hair, mut wrong) = (0, Vec::new());
    for ring in 0..1200 {
        let (n, perimeter, narrow) = match ring % 4 {
            0 => (160, 20_000.0, 0.8),
            1 if ring % 8 == 1 => (400, 200_000.0, 8.0),
            _ => {
                let n = 2 + (59.0 * unit()) as usize;
                let perimeter = 100.0 * 10_f64.powf(4.0 * unit()) as f32;
                let share = 10_f64.powf(-6.0 * unit()) / n as f64;
                (n, perimeter, f64::from(perimeter) * share.max(1e-6))
            }
        };
        let ends = filled_ring(&mut unit, n, perimeter, narrow);
        hair += usize::from(ends.iter().map(|e| f64::from(e.1)).sum::<f64>() > f64::from(perimeter));
        let over = most_overlap(&ends, &held_apart(&ends, perimeter), perimeter);
        let allowed = overlap_allowed(perimeter, narrow);
        if over > allowed {
            wrong.push(format!(
                "ring {ring}, {n} ends round {perimeter}: by {over}, not {allowed}"
            ));
        }
    }
    assert!(hair > 400, "precondition: only {hair} rings are a hair over");
    assert!(
        wrong.is_empty(),
        "{} rings overlap: {}",
        wrong.len(),
        wrong[..wrong.len().min(5)].join("; ")
    );
}

/// **Ends that just fill the stretch they face stay in it**, on an outline
/// 20 000 long whose other stretch is free: an end 1 wide and 100 alike,
/// facing a free 8050 between two walls, whose widths summed one by one in
/// `f32` come to more than it by over the tolerance; and one 0.01 wide and
/// 100 alike facing 12 850, whose widths, each rounded to an `f32`, do come
/// to more than it, by less than a thousandth. One end was passed on across
/// a wall at the first.
///
/// Controls: each stretch's widths summed in `f32` is red at the first, and
/// a tolerance with no floor for rounding, for what a stretch overflows by,
/// at the second: one end past a wall.
#[test]
fn test_projection_held_clear_keeps_ends_that_just_fill_their_stretch_in_it() {
    let perimeter = 20_000.0_f32;
    for (free, narrow, hair) in [(8050.0_f32, 1.0_f32, false), (12_850.0, 0.01, true)] {
        let walls = [(0.0, 10.0), (free + 10.0, 10.0)];
        let width = (free - narrow) / 100.0;
        let mut ends = vec![(5.0, narrow)];
        ends.extend((0..100).map(|i| (5.0 + free * (i as f32 + 0.5) / 100.0, width)));
        let widths: f64 = ends.iter().map(|e| f64::from(e.1)).sum();
        assert_eq!(
            widths > f64::from(free),
            hair,
            "precondition: {widths} wide, {free} free"
        );
        let held = held_clear(&ends, &walls, perimeter);
        let away: Vec<usize> = (0..ends.len())
            .filter(|&k| !(5.0..=5.0 + free).contains(&held[k]))
            .collect();
        assert!(
            away.is_empty(),
            "{free} free: ends {away:?} left the stretch they fill"
        );
        let allowed = overlap_allowed(perimeter, f64::from(narrow));
        let over = over_walls(&ends, &held, &walls, perimeter);
        assert!(
            f64::from(over) <= 2.0 * allowed,
            "{free} free: over the walls by {over} in all"
        );
        let over = most_overlap(&ends, &held, perimeter);
        assert!(
            over <= allowed,
            "{free} free: ends overlap by {over}, not {allowed} at most"
        );
    }
}

/// **An end is over a wall by more than the tolerance, not by less**. Held
/// just clear of a wall, it is read as clear of it: round an outline 1000
/// long, an end 59.57 wide facing into a wall goes to its nearer edge, and
/// pushes the end facing the outline before that, a ten-thousandth wide,
/// on; and one 59.55 wide is held so on a wall across the start. In the
/// third row the two ends are together some 1.7 roundings wider than the
/// stretch they fill, and stay in it, over its walls by half of that each.
/// In the fourth, the narrowest of three is pushed over a wall by its whole
/// width, 0.024, two roundings of the perimeter and a hundredth: it is
/// taken to the nearest free place, past that wall.
///
/// Controls: half the tolerance, for how far an end is over a wall, is red
/// at the third, the narrow end read as on the wall and taken past it; twice
/// the tolerance is red at the fourth, the narrow end left where it is.
#[test]
fn test_projection_held_clear_reads_an_end_held_at_a_wall_as_clear_of_it() {
    let rows: [Layout; 4] = [
        (
            &[(8.7, 1e-4), (14.09, 59.57)],
            &[(36.4, 41.7)],
            1000.0,
            &[955.98, 985.765],
        ),
        (
            &[(37.89, 1e-4), (72.84, 59.55)],
            &[(93.54, 71.18)],
            1000.0,
            &[998.4, 28.175],
        ),
        (
            &[(37227.68, 76826.12), (58824.38, 0.021494506)],
            &[(5970.4624, 928.1604), (27345.516, 2672.4575)],
            100_000.0,
            &[67094.055, 5507.122],
        ),
        (
            &[
                (25385.748, 0.023974614),
                (30144.871, 34499.1),
                (81127.24, 56255.445),
            ],
            &[(3465.3748, 4657.2334), (42586.465, 4589.693)],
            100_000.0,
            &[44881.313, 23042.805, 73009.05],
        ),
    ];
    held_as_wanted(&rows);
}

/// **An end held at the outline's start is held at 0, not at the
/// perimeter**: it is one point, drawn the same by either number, and 0 is
/// the one in the range the places are given in. The first of two ends, 0.7
/// and 2.1 wide, that push each other to 0 and 1.4, a hair before the start
/// in `f64`: with no walls, and clear of one far off. And the third of
/// three that go to a free place, there a hair before the start.
///
/// Control: a place rounded up to the perimeter left there is red.
#[test]
fn test_projection_held_apart_holds_an_end_at_the_start_not_the_perimeter() {
    let ends = [(0.2, 0.7), (1.199_999_9, 2.1)];
    for walls in [&[][..], &[(50.0, 10.0)]] {
        let held = held_clear(&ends, walls, 100.0);
        assert!(
            held[0] < 1e-6 && (held[1] - 1.4).abs() < 1e-6,
            "held at {held:?}, not 0 and 1.4, round {walls:?}"
        );
    }
    let held = held_clear(
        &[
            (160.31683, 0.0069452208),
            (164.50583, 337.33185),
            (189.38928, 26.830528),
        ],
        &[
            (366.63147, 16.685509),
            (227.58617, 7.740614),
            (76.72067, 14.713909),
            (41.005142, 8.649889),
            (321.75583, 2.4961836),
        ],
        414.81995,
    );
    assert_eq!(held[2], 0.0, "the third end, of those held at {held:?}");
}

/// Ends, walls, the outline's perimeter, and where the ends are held.
type Layout = (&'static [(f32, f32)], &'static [(f32, f32)], f32, &'static [f32]);

/// Each of `rows`' ends are held where it says, to within three roundings
/// of the perimeter.
#[track_caller]
fn held_as_wanted(rows: &[Layout]) {
    let mut wrong = Vec::new();
    for (row, &(ends, walls, perimeter, want)) in rows.iter().enumerate() {
        let held = held_clear(ends, walls, perimeter);
        let by = 3.0 * f32::EPSILON * perimeter;
        assert_eq!(held.len(), want.len(), "row {row}");
        if held.iter().zip(want).any(|(&a, &b)| round(a, b, perimeter) > by) {
            wrong.push(format!("row {row}: held at {held:?}, not {want:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("; "));
}

/// **What is summed along the outline is summed in `f64`**, the walls'
/// edges, the stretches and what they hold: ends and walls in whole units
/// of some length, all but the last, so that an end has as far to go either
/// way, or fits just what is free, but for the rounding of what it is given
/// as. One more `f32`, in any of these sums, tips that the other way:
///
/// 0. an end centered on a wall, as far from either edge: it goes clockwise;
/// 1. the same, the other edge the one that rounds;
/// 2. one that faces a free place narrower than it is, as near to that past
///    either wall beside it: it goes clockwise, to the stretch that runs
///    past the outline's start;
/// 3. one that faces the stretch that does, too narrow for it, as near to
///    the other stretch either way;
/// 4. as the third, but no stretch it can go to runs past the start on the
///    way there;
/// 5. three ends 17 units wide that walls leave 16, two of them passed on;
/// 6. three held round the whole outline, one stretch being too full, the
///    narrowest pushed over a wall and taken past it.
///
/// Controls, each one sum rounded to an `f32`: a wall's start is red at 0;
/// its end, at 1; the last stretch's end, at 2; a stretch's length, at 3;
/// how far an end faces from a stretch's start, at 4; the widths of the
/// stretch an end is passed from, and those of the one it is passed to, each
/// at 5; the places held round the whole outline, at 6.
#[test]
fn test_projection_held_clear_sums_nothing_in_f32() {
    held_as_wanted(&[
        (
            &[(365.73798, 109.7214)],
            &[(365.73798, 36.5738)],
            804.6236,
            &[438.88556],
        ),
        (&[(101.4, 31.2)], &[(101.4, 7.8)], 468.0, &[120.9]),
        (
            &[(465.6, 38.8)],
            &[(485.0, 29.1), (446.2, 29.1)],
            533.5,
            &[518.95],
        ),
        (
            &[(34.5748, 242.02359)],
            &[(138.2992, 34.5748), (898.94476, 34.5748)],
            968.09436,
            &[276.5984],
        ),
        (
            &[(122.9736, 30.7434)],
            &[(138.3453, 15.3717), (107.6019, 15.3717)],
            245.9472,
            &[161.40286],
        ),
        (
            &[(322.08682, 138.0372), (391.1054, 207.0558), (414.1116, 46.0124)],
            &[(46.0124, 46.0124), (345.09302, 69.0186), (437.11783, 46.0124)],
            529.14264,
            &[506.13644, 212.80736, 86.27326],
        ),
        (
            &[
                (20397.867, 25377.406),
                (56847.863, 0.025138367),
                (90318.43, 73099.04),
            ],
            &[(38606.758, 1523.5743)],
            100_000.0,
            &[25156.29, 39368.535, 75918.07],
        ),
    ]);
}

/// **An end taken to a free place joins the others there in the order of
/// the places they face, and of two that face one place the first is the
/// first of them**, however each came to be there. Four that face one
/// place, the last two alike, the second of those taken after the other;
/// five that do; and two alike facing the outline's start, one of them held
/// clockwise of it at first and the other taken there.
///
/// Controls: the place that the end taken faces found from the free one in
/// `f32` is red at all three; the same in `f64`, not by the turn that place
/// is on, at the last.
#[test]
fn test_projection_held_clear_keeps_ends_that_face_one_place_in_order() {
    let unit = 44.1515_f64;
    let on = |units: f64| (unit * units) as f32;
    let both = |(along, width): (f64, f64)| (on(along), on(width));
    let ends = [(0.0, 0.0), (0.0, 3.0), (0.0, 2.0), (0.0, 0.0)].map(both);
    let held = held_clear(&ends, &[(17.0, 3.0), (1.0, 2.0)].map(both), on(20.0));
    let want = [0.0, 3.5, 6.0, 0.0].map(on);
    assert!(
        held.iter().zip(want).all(|(&a, b)| round(a, b, on(20.0)) < 1e-2),
        "held at {held:?}, not {want:?}"
    );
    held_as_wanted(&[
        (
            &[
                (735.94635, 576.6803),
                (735.94635, 93.45769),
                (735.94635, 25.129366),
                (735.94635, 25.129366),
            ],
            &[
                (180.5765, 15.975548),
                (57.69224, 16.965761),
                (464.8594, 8.405458),
                (0.0, 18.695162),
            ],
            797.4488,
            &[593.04974, 235.29312, 96.505775, 121.63514],
        ),
        (
            &[
                (869.1026, 279.8369),
                (869.1026, 2.0293572),
                (869.1026, 2.0293572),
                (869.1026, 1314.0729),
                (869.1026, 68.334335),
            ],
            &[
                (704.311, 6.8019757),
                (1613.9645, 0.38527212),
                (625.7188, 7.5593085),
                (1109.2124, 0.95336705),
                (0.0, 2.0422132),
            ],
            1692.9661,
            &[446.7479, 587.681, 589.7104, 1247.7615, 245.99904],
        ),
    ]);
}

/// **"Fits" is read to within the tolerance, from either side of it**: an
/// end facing a free 110 between two walls with one that makes the two
/// wider than that by a little stays there when the little is less than the
/// tolerance, and goes past the wall when it is more. Three tolerances: a
/// hundred-thousandth of an outline 1000 long, 0.01; a hundredth of an end
/// half a unit wide, 0.005; and two roundings of an outline a million long,
/// 0.238.
///
/// Controls: half of `TOUCH` is red at the first row and twice it at the
/// second; half of `TOUCH_OF_END` at the third and twice it at the fourth; a
/// floor of one rounding at the fifth and of three at the sixth.
#[test]
fn test_projection_held_clear_reads_fits_to_within_the_tolerance_and_no_more() {
    let walls = [(50.0, 20.0), (180.0, 20.0)];
    for (row, (perimeter, narrow, little, stays)) in [
        (1000.0_f32, 20.0_f32, 0.0075_f32, true),
        (1000.0, 20.0, 0.015, false),
        (1000.0, 0.5, 0.003_75, true),
        (1000.0, 0.5, 0.0075, false),
        (1_000_000.0, 0.5, 0.18, true),
        (1_000_000.0, 0.5, 0.3, false),
    ]
    .into_iter()
    .enumerate()
    {
        let ends = [(65.0, narrow), (110.0, 110.0 - narrow + little)];
        let held = held_clear(&ends, &walls, perimeter);
        let want = if stays {
            60.0 + 0.5 * narrow
        } else {
            40.0 - 0.5 * narrow
        };
        assert!(
            (held[0] - want).abs() < 0.1,
            "row {row}: {little} wider than the stretch, held at {held:?}, the first not at {want}"
        );
    }
}

/// **An end goes to the nearest stretch it fits, to within the tolerance**,
/// as one it faces is read as fitting it: an end 83.7 wide facing a free
/// 15, the next stretch clockwise just its 83.7 long, but for what the
/// walls' places round off, and 54.2 away; the other way it would go 80.2.
/// And round a random layout in whole units, the end as wide as what is free
/// between two walls.
///
/// Controls: a stretch with room for an end only where its width is no more
/// than what is free, exactly, is red at both, the end past the stretch it
/// fits.
#[test]
fn test_projection_held_clear_passes_an_end_to_a_stretch_it_just_fits() {
    held_as_wanted(&[
        (
            &[(172.8, 83.7)],
            &[(148.6, 28.4), (181.45, 7.3), (280.55, 23.5)],
            1000.0,
            &[226.95],
        ),
        (
            &[(4.2051, 8.4102)],
            &[(84.102005, 4.2051), (21.025501, 12.6153), (4.2051, 12.6153)],
            96.7173,
            &[90.40965],
        ),
    ]);
}

/// **And to a free place it fits, to within the tolerance and no more**: in
/// units of 36 round 28 of them, the first of three ends, 2 wide, on a wall
/// after the visits, and a free 2 between two walls, less a little. Less
/// 0.0075, under the tolerance of 0.01, it goes there; less 0.015 it does
/// not. In the last row an end is put at a free place itself that is 0.003
/// too short for it, and is held in its middle, over what is either side by
/// as much.
///
/// Controls: only a free place no shorter than the end, exactly, is red at
/// the second; one shorter by up to twice the tolerance, at the third; an
/// end put against one side of a place too short for it, at the last.
#[test]
fn test_projection_held_clear_takes_an_end_to_a_free_place_it_just_fits() {
    let unit = 36.0_f32;
    for (little, want) in [(0.0_f32, 576.0_f32), (0.0075, 575.996_3), (0.015, 393.0)] {
        let ends = [
            (unit, 2.0 * unit),
            (13.0 * unit, 9.0 * unit),
            (26.0 * unit, 6.0 * unit),
        ];
        let walls = [
            (3.0 * unit, unit),
            (23.0 * unit, 2.0 * unit),
            (8.0 * unit, 2.0 * unit),
            (19.0 * unit, 4.0 * unit + 2.0 * little),
            (13.0 * unit, 4.0 * unit),
        ];
        let held = held_clear(&ends, &walls, 28.0 * unit);
        assert!(
            (held[0] - want).abs() < 1e-3,
            "{little} short: the first held at {} not {want}: {held:?}",
            held[0]
        );
    }
    let held = held_clear(
        &[
            (103.726, 66.681),
            (118.544, 88.908),
            (140.771, 44.454),
            (348.223, 81.499),
            (377.859, 81.499),
            (407.495, 7.409),
        ],
        &[
            (37.045, 29.636),
            (66.681, 7.409),
            (392.677, 7.409),
            (0.0, 29.636),
            (207.452, 14.818),
            (281.542, 29.642),
        ],
        429.722,
    );
    assert!(
        (held[5] - 263.018).abs() < 5e-4,
        "the last held at {}, not 263.018: {held:?}",
        held[5]
    );
}

/// **Ends meant to fill a stretch are never read as wider than it, however
/// what they are given as rounds**: 20 000 outlines from 1000 to 140 000
/// long, two walls just before the start, and one to three ends that fill
/// all but what is between those two, with one a few millionths of the
/// outline wide. Each number is rounded to an `f32`, and nothing else is.
/// None goes to the free place between the walls.
///
/// Preconditions: in some hundreds of the layouts what is so rounded makes
/// the ends wider than the stretch by over one rounding of the perimeter,
/// and in none by over two: the tolerance's floor.
///
/// Control: a floor of one rounding is red, 410 layouts.
#[test]
fn test_projection_held_clear_reads_what_is_meant_to_fit_as_fitting() {
    let mut unit = units(405);
    let (mut over, mut most, mut gone) = (0, 0.0_f64, 0);
    for layout in 0..20_000 {
        let length = 1024.0 * f64::from(1 << (layout % 8)) * (1.03 + 0.02 * unit());
        let mut wall = |from: f64| (length * (from + 0.005 * unit()), length * 0.004 * (0.2 + unit()));
        let (before, after) = (wall(0.98), wall(0.99));
        let start = after.0 + 0.5 * after.1;
        let free = length + before.0 - 0.5 * before.1 - start;
        let narrow = length * (1e-6 + 9e-6 * unit());
        let raw: Vec<f64> = (0..1 + (3.0 * unit()) as usize).map(|_| 0.1 + unit()).collect();
        let scale = (free - narrow) / raw.iter().sum::<f64>();
        let mut ends: Vec<(f32, f32)> = std::iter::once(narrow)
            .chain(raw.iter().map(|w| w * scale))
            .map(|width| {
                let along = (start + free * (0.01 + 0.98 * unit())).rem_euclid(length);
                (along as f32, width as f32)
            })
            .collect();
        ends.sort_by(|a, b| a.0.total_cmp(&b.0));
        let walls = [before, after].map(|(along, width)| (along as f32, width as f32));
        let perimeter = length as f32;
        let edge = |(along, width): (f32, f32), side: f64| f64::from(along) + side * f64::from(width);
        let free = f64::from(perimeter) + edge(walls[0], -0.5) - edge(walls[1], 0.5);
        let widths: f64 = ends.iter().map(|e| f64::from(e.1)).sum();
        let rounding = f64::from(f32::EPSILON) * f64::from(perimeter);
        over += usize::from(widths - free > rounding);
        most = most.max((widths - free) / rounding);
        let held = held_clear(&ends, &walls, perimeter);
        gone += usize::from(held.iter().any(|at| (walls[0].0..walls[1].0).contains(at)));
    }
    assert!(over > 200, "precondition: {over} layouts over by a rounding");
    assert!(most < 2.0, "precondition: over by {most} roundings");
    assert_eq!(gone, 0, "layouts with an end gone from the stretch it is to fill");
}

/// **Every shed spares more than it adds by the tolerance**, which is what
/// bounds how many there are ([`held_clear`]): in 30 000 layouts of two to
/// five walls round outlines from 1000 to 100 000 long, each stretch filled
/// with one to three ends, or left free, and then one end wider by a part
/// of the tolerance or a few times it. The sheds end, and are no more than
/// four times the widths summed over the tolerance.
///
/// And an end no stretch has room for, seven units wide round an outline of
/// 20 that two walls leave twice six, stays in the one it faces: its going
/// would add as much as it spares, but for a rounding.
///
/// Precondition: thousands of the layouts shed an end.
///
/// Controls: an end passed to any stretch it fits to within the tolerance,
/// whatever that adds; and one passed where it spares more than it adds by
/// any amount, are each red.
#[test]
fn test_projection_held_clear_sheds_only_what_spares_more_than_it_adds() {
    use crate::projection::geometry::LEAST_GAIN;
    let held = held_clear(&[(63.03, 147.07)], &[(294.14, 84.04), (84.04, 84.04)], 420.2);
    assert!((held[0] - 399.19).abs() < 1e-3, "held at {held:?}");

    let mut unit = units(405);
    let (mut shedding, mut wrong) = (0, Vec::new());
    for layout in 0..30_000 {
        let length = [1000.0_f64, 20_000.0, 100_000.0][layout % 3];
        let m = 2 + (4.0 * unit()) as usize;
        let mut walls: Vec<(f64, f64)> = (0..m)
            .map(|_| (length * unit(), 0.01 + 0.05 * length * unit()))
            .collect();
        walls.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut ends: Vec<(f32, f32)> = Vec::new();
        for j in 0..m {
            let next = if j + 1 == m {
                (walls[0].0 + length, walls[0].1)
            } else {
                walls[j + 1]
            };
            let start = walls[j].0 + 0.5 * walls[j].1;
            let free = next.0 - 0.5 * next.1 - start;
            if free < 1.0 || unit() < 0.3 {
                continue;
            }
            let narrow = 0.01 + 0.1 * unit();
            let raw: Vec<f64> = (0..1 + (3.0 * unit()) as usize).map(|_| 0.1 + unit()).collect();
            let scale = (free - narrow) / raw.iter().sum::<f64>();
            let mut widths: Vec<f64> = std::iter::once(narrow)
                .chain(raw.iter().map(|w| w * scale))
                .collect();
            if unit() < 0.5 {
                let least = (0.01 * narrow).max(2.0 * f64::from(f32::EPSILON) * length);
                widths[1] += 3.0 * unit() * least;
            }
            ends.extend(widths.iter().map(|&width| {
                let along = (start + free * unit()).rem_euclid(length);
                (along as f32, width as f32)
            }));
        }
        ends.sort_by(|a, b| a.0.total_cmp(&b.0));
        let walls: Vec<(f32, f32)> = walls.iter().map(|w| (w.0 as f32, w.1 as f32)).collect();
        LEAST_GAIN.with(|gain| gain.set(f64::INFINITY));
        let (_, shed) = read_and_shed(&ends, &walls, length as f32);
        let gain = LEAST_GAIN.with(std::cell::Cell::get);
        shedding += usize::from(shed > 0);
        let widths: f64 = ends.iter().map(|e| f64::from(e.1)).sum();
        let bound = 4.0 * widths / (2.0 * f64::from(f32::EPSILON) * length.max(widths));
        // Its own sums round off far less than a thousandth of it.
        if gain < 0.999 || shed as f64 > bound {
            wrong.push(format!("layout {layout}: {shed} shed, the least by {gain}"));
        }
    }
    assert!(
        shedding > 3_000,
        "precondition: only {shedding} layouts shed an end"
    );
    assert!(
        wrong.is_empty(),
        "{} layouts: {}",
        wrong.len(),
        wrong[..wrong.len().min(5)].join("; ")
    );
}

/// The ends' places nearest `ends`' in all — the least squares — that
/// keep each its bounds and each two neighbors round an outline
/// `perimeter` long half their widths summed apart, by Dykstra's
/// alternating projections: `x` is projected onto each constraint in turn,
/// each time with what that constraint last moved it by put back. It
/// shares nothing with the isotonic fit but the problem.
fn projected(ends: &[RoundEnd], perimeter: f64) -> Vec<f64> {
    let n = ends.len();
    let mut x: Vec<f64> = ends.iter().map(|e| e.at).collect();
    let mut apart = vec![(0.0_f64, 0.0_f64); n];
    let mut within = vec![0.0_f64; n];
    for _ in 0..3000 {
        for i in 0..n {
            let j = (i + 1) % n;
            let seam = if j == 0 { perimeter } else { 0.0 };
            let need = 0.5 * (ends[i].width + ends[j].width);
            let (a, b) = (x[i] + apart[i].0, x[j] + apart[i].1);
            let push = (0.5 * (need - (b + seam - a))).max(0.0);
            apart[i] = (push, -push);
            (x[i], x[j]) = (a - push, b + push);
        }
        for i in 0..n {
            if let Some((low, high)) = ends[i].bounds {
                let a = x[i] + within[i];
                x[i] = a.clamp(low, high);
                within[i] = a - x[i];
            }
        }
    }
    x
}

/// **`held_round` finds the least squares of the moves**: 200 rings of
/// three to six ends of random widths, filling from half of the outline to
/// all of it but a thousandth, about half of them bounded round a
/// placement that holds them all apart, are held where Dykstra's
/// alternating projections put them.
///
/// Controls: the first cut's line kept whatever it pushes across the cut,
/// and a block placed at its mean whatever its bounds, are each red.
#[test]
fn test_projection_held_round_is_the_least_squares_of_the_moves() {
    let mut unit = units(398);
    let perimeter = 100.0_f64;
    for ring in 0..200 {
        let n = 3 + (unit() * 4.0) as usize;
        let fill = [50.0, 80.0, 95.0, 99.9][ring % 4];
        let raw: Vec<f64> = (0..n).map(|_| 5.0 + 35.0 * unit()).collect();
        let sum: f64 = raw.iter().sum();
        let widths: Vec<f64> = raw.iter().map(|w| w * fill / sum).collect();
        // A placement that holds them all apart, from a random turn on:
        // each just past the one before, by an even share of what is free.
        let mut from = 20.0 * unit();
        let mut ends: Vec<RoundEnd> = widths
            .iter()
            .map(|&width| {
                let there = from + 0.5 * width;
                from += width + (perimeter - fill) / n as f64;
                let bounds = (unit() < 0.5).then(|| (there - 6.0 * unit(), there + 6.0 * unit()));
                RoundEnd {
                    at: 0.0,
                    width,
                    bounds,
                }
            })
            .collect();
        let mut places: Vec<f64> = (0..n).map(|_| perimeter * unit()).collect();
        places.sort_by(f64::total_cmp);
        for (end, at) in ends.iter_mut().zip(places) {
            end.at = at;
        }
        let held = held_there(&ends, 100.0);
        let want = projected(&ends, perimeter);
        for k in 0..n {
            assert!(
                round(held[k], want[k].rem_euclid(perimeter) as f32, 100.0) < 1e-2,
                "ring {ring}: end {k} held at {}, the least squares are at {:?}: {ends:?} at {held:?}",
                held[k],
                want
            );
        }
    }
}

/// **Ends whose widths do not fit the outline are held as its first cut
/// holds them**: three, 110 wide in all round an outline 100 long, whose
/// widest free stretch is before the second. It stays at the cut's one
/// side with the third, just touching, about their places, and the first
/// at its own, over the second; no cut whose ends overlap less is looked
/// for.
///
/// Control: the cut found directly here too is red.
#[test]
fn test_projection_held_apart_keeps_the_first_cut_where_the_widths_do_not_fit() {
    use crate::projection::geometry::LINES_HELD;
    let before = LINES_HELD.with(std::cell::Cell::get);
    let held = held_apart(&[(0.0, 45.0), (40.0, 45.0), (60.0, 20.0)], 100.0);
    assert_eq!(LINES_HELD.with(std::cell::Cell::get) - before, 1, "cuts tried");
    for (k, want) in [0.0_f32, 33.75, 66.25].into_iter().enumerate() {
        assert!(
            round(held[k], want, 100.0) < 1e-3,
            "end {k} held at {} not {want}: {held:?}",
            held[k]
        );
    }
}

/// **Two ends nearer than just touching by no more than the tolerance,
/// `TOUCH` of the perimeter, are left so; by more, they are held apart**:
/// two ends 100 wide round an outline 1000 long, one bounded to 0 and one
/// to 900 and a little more, so that across the seam they are nearer than
/// 100 by that little. A hundredth is what `TOUCH` allows there: at half of
/// it each stays within its bounds, and at twice it the second yields to
/// 900. An end of no width between them makes the tolerance no narrower.
///
/// Controls: a `TOUCH` of 0 is red at the first row, as is one that takes
/// the end of no width for the narrowest; a `TOUCH` ten times as large, or
/// a tolerance of the narrowest end alone, at the second.
#[test]
fn test_projection_held_round_reads_ends_within_the_tolerance_as_touching() {
    for (little, want) in [(0.005_f64, 900.005_f32), (0.02, 900.0)] {
        let end = |at: f64, low: f64, high: f64| RoundEnd {
            at,
            width: 100.0,
            bounds: Some((low, high)),
        };
        let bare = RoundEnd {
            at: 100.0,
            width: 0.0,
            bounds: None,
        };
        let ends = [end(10.0, 0.0, 0.0), bare, end(500.0, 900.0 + little, 950.0)];
        let held = held_there(&ends, 1000.0);
        assert!(
            round(held[0], 0.0, 1000.0) < 1e-3 && (held[2] - want).abs() < 1e-3,
            "{little} nearer than touching, the ends are held at {held:?}, not 0 and {want}"
        );
    }
}

/// **An end whose bound is the one level all would be held at is read both
/// ways**: with the third end bounded to 75 or less, the level of all
/// three as one block is that bound, less the widths before it. Read as
/// drawn up, it leaves the cut where it was, though the third end pushes
/// the first across it; read as drawn down, it finds the cut that parts
/// no two that push.
///
/// Control: only the first reading tried is red.
#[test]
fn test_projection_held_round_reads_a_bound_at_the_common_level_both_ways() {
    let end = |at: f64, width: f64, bounds| RoundEnd { at, width, bounds };
    let ends = [
        end(30.0, 10.0, None),
        end(40.0, 25.0, None),
        end(90.0, 45.0, Some((70.0, 75.0))),
    ];
    let held = held_there(&ends, 100.0);
    for (k, want) in [22.5_f32, 40.0, 75.0].into_iter().enumerate() {
        assert!(
            round(held[k], want, 100.0) < 1e-3,
            "end {k} held at {} not {want}: {held:?}",
            held[k]
        );
    }
}

/// **The work of [`held_round`] grows as a sort's does**: for 200, 400
/// and 800 ends — spread at random or piled on one place, bounded or not,
/// their widths leaving the outline room or not — at most three cuts are
/// tried, where one an end was, and each bound is put in a block at most
/// once for each doubling of the block it is in: `b · log2 b` times in all
/// for `b` bounds, once more for the block of all of them, in each line.
///
/// Preconditions: some layout tries a second cut, and with bounds; and
/// some moves bounds between blocks.
///
/// Controls: every cut tried in turn until one overlaps no ends is red at
/// the cuts; the later block always taking the earlier one's bounds in is
/// red at the bounds.
#[test]
fn test_projection_held_round_grows_as_a_sort_with_its_ends() {
    use crate::projection::geometry::{BOUNDS_HANDLED, LINES_HELD};
    let mut unit = units(398);
    let perimeter = 1000.0_f64;
    let (mut again, mut joined) = (false, false);
    for n in [200_usize, 400, 800] {
        for fill in [0.95_f64, 0.999, 1.1] {
            for (piled, bounded) in [(false, false), (false, true), (true, true)] {
                let raw: Vec<f64> = (0..n).map(|_| 0.2 + unit()).collect();
                let sum: f64 = raw.iter().sum();
                let mut places: Vec<f64> = (0..n)
                    .map(|_| {
                        if piled {
                            0.5 * perimeter
                        } else {
                            perimeter * unit()
                        }
                    })
                    .collect();
                places.sort_by(f64::total_cmp);
                let ends: Vec<RoundEnd> = raw
                    .iter()
                    .zip(places)
                    .map(|(w, at)| RoundEnd {
                        at,
                        width: w * fill * perimeter / sum,
                        bounds: bounded.then(|| (at - 200.0 * unit(), at + 200.0 * unit())),
                    })
                    .collect();
                LINES_HELD.with(|lines| lines.set(0));
                BOUNDS_HANDLED.with(|bounds| bounds.set(0));
                held_round(&ends, 1000.0);
                let lines = LINES_HELD.with(std::cell::Cell::get);
                let handled = BOUNDS_HANDLED.with(std::cell::Cell::get);
                let row = format!("{n} ends, fill {fill}, piled {piled}, bounded {bounded}");
                assert!(lines <= 3, "{row}: {lines} cuts tried");
                let bounds = if bounded { 2 * n } else { 0 };
                let sort = bounds as f32 * (bounds.max(1) as f32).log2();
                assert!(
                    handled as f32 <= (lines + 1) as f32 * sort,
                    "{row}: {bounds} bounds handled {handled} times in {lines} lines, a sort's are {sort}"
                );
                again |= bounded && lines > 1;
                joined |= handled > (lines + 1) * bounds;
            }
        }
    }
    assert!(again, "precondition: a second cut tried with bounds");
    assert!(joined, "precondition: bounds moved between blocks");
}

/// **A stretch sheds to the nearest stretch with room, either way**: the
/// review's probe, three walls 10 wide round an outline 300 long, three
/// ends 40 wide facing 80 in a stretch 90 long and two 45 wide filling
/// the next one clockwise. The first end goes counterclockwise across
/// the one wall at the seam, to 275 — not clockwise across the full
/// stretch and its ends to 225.
///
/// Control: the shed always going clockwise is red.
#[test]
fn test_projection_held_clear_sheds_counterclockwise_to_the_nearer_room() {
    let walls = [(0.0, 10.0), (100.0, 10.0), (200.0, 10.0)];
    let ends = [
        (80.0, 40.0),
        (80.0, 40.0),
        (80.0, 40.0),
        (150.0, 45.0),
        (150.0, 45.0),
    ];
    let held = held_clear(&ends, &walls, 300.0);
    for (k, want) in [275.0_f32, 35.0, 75.0, 127.5, 172.5].into_iter().enumerate() {
        assert!(
            (held[k] - want).abs() < 1e-3,
            "end {k}, facing {}, held at {} not {want}: {held:?}",
            ends[k].0,
            held[k]
        );
    }
}

/// Which of `ends`, held at `held`, are over a wall though a whole free
/// place for them stands open, clear of every wall and of every other end
/// where it is held: found by trying each place just past an edge of
/// each, the nearest to that edge of any free place along it.
fn left_on_a_wall(ends: &[(f32, f32)], held: &[f32], walls: &[(f32, f32)], perimeter: f32) -> Vec<usize> {
    let clear = |at: f32, width: f32, of: &[(f32, f32)], by: f32| {
        of.iter()
            .all(|&(there, other)| round(at, there, perimeter) >= 0.5 * (width + other) - by)
    };
    (0..ends.len())
        .filter(|&k| {
            let width = ends[k].1;
            let mut blocked = walls.to_vec();
            blocked.extend((0..ends.len()).filter(|&j| j != k).map(|j| (held[j], ends[j].1)));
            // A place counts as free with a ten-thousandth to spare, so
            // that what is one only by a rounding does not.
            !clear(held[k], width, walls, 0.003)
                && blocked.iter().any(|&(there, other)| {
                    let off = 0.5 * (width + other) + 1e-4;
                    clear(there + off, width, &blocked, 0.0) || clear(there - off, width, &blocked, 0.0)
                })
        })
        .collect()
}

/// **No end is left on a wall while a whole free place for it stands
/// open**: the third review's two layouts, the fourth's two, and seven
/// more, round an outline 200 long, each held as worked out here.
///
/// In the first, one round of visits leaves three ends in a stretch 75.5
/// long, the second over the wall at 88 by 15.75, though 117.5 is free; a
/// second round takes it there. In the second, one round leaves both ends
/// in the stretch 96 long, over a wall by a half each; a second takes the
/// first to 148, and the second fits alone. In the third, no visit sheds
/// more, and the third end, too wide for any stretch, pushes the first
/// over the wall at 171 and the second over the one at 4, though 187.5 is
/// free for the first: it goes there, and the rounds going on, the second
/// is held clear. In the fourth, an end so taken is pushed over a wall
/// again, and is put at a free place itself.
///
/// In the fifth, more than one end is on a wall beside a free place, and
/// the one with least far to go is taken first, not the first of them. In
/// the sixth, the last end's nearest free places are as far either way,
/// and it goes clockwise. In the next four, an end is held in the free
/// place nearest the one it faces: before it, after it, before it across
/// the outline's start, and after it across the outline's start. In the
/// last, that is the free place before it, though another starts later round
/// the outline.
///
/// Controls: one round of visits is red at the second; no end taken to a
/// free place's stretch at the third, every one put at it itself; none put
/// at it itself at the fourth; one round and none of either at the first;
/// the first end on a wall taken, however far it has to go, at the fifth;
/// a tie read counterclockwise at the sixth; at the next four in turn, no
/// free place looked up after the one faced, none before it, none before it
/// across the start, none after it across the start; and, at the last, only
/// the free place that starts last looked up as the one before it.
#[test]
fn test_projection_held_clear_leaves_no_end_on_a_wall_beside_a_free_place() {
    type Row = (&'static [(f32, f32)], &'static [(f32, f32)], &'static [f32]);
    let rows: [Row; 11] = [
        (
            &[(7.0, 24.0), (45.0, 25.0), (102.0, 58.0), (161.0, 30.0)],
            &[(6.0, 6.0), (88.0, 7.0), (103.0, 4.0), (163.0, 5.0), (186.0, 7.0)],
            &[75.75, 117.5, 34.75, 145.5],
        ),
        (
            &[(33.0, 46.0), (137.0, 51.0)],
            &[(18.0, 10.0), (122.0, 6.0), (176.0, 4.0)],
            &[148.0, 48.5],
        ),
        (
            &[(8.0, 28.0), (40.0, 66.0), (180.0, 73.0)],
            &[(131.0, 6.0), (4.0, 5.0), (171.0, 4.0), (80.0, 2.0)],
            &[187.5, 39.5, 109.0],
        ),
        (
            &[
                (122.9788, 146.92012),
                (152.67297, 11.426931),
                (164.98416, 18.527027),
            ],
            &[
                (152.0562, 2.052255),
                (191.32361, 2.886005),
                (64.6406, 2.173685),
                (99.6826, 2.867382),
                (79.6492, 2.166251),
                (36.2404, 2.13522),
                (171.87181, 2.906027),
                (178.1802, 2.495577),
                (35.720802, 2.124242),
                (114.231, 2.8519979),
                (96.9678, 2.650344),
                (10.2008, 2.380787),
                (43.043, 2.059789),
                (95.808205, 2.908876),
            ],
            &[142.6716, 57.8403, 25.3952],
        ),
        (
            &[(130.0, 20.0), (155.0, 40.0), (165.0, 85.0), (175.0, 25.0)],
            &[(10.0, 10.0), (90.0, 10.0), (135.0, 10.0), (175.0, 10.0)],
            &[111.25, 65.0, 163.75, 27.5],
        ),
        (
            &[(0.0, 80.0), (50.0, 80.0), (155.0, 10.0)],
            &[(10.0, 10.0), (40.0, 10.0), (70.0, 10.0), (165.0, 10.0)],
            &[195.0, 115.0, 50.0],
        ),
        (
            &[(15.0, 5.0), (20.0, 70.0), (90.0, 75.0)],
            &[
                (105.0, 10.0),
                (15.0, 10.0),
                (75.0, 10.0),
                (90.0, 10.0),
                (135.0, 10.0),
            ],
            &[97.5, 175.0, 47.5],
        ),
        (
            &[(80.0, 75.0), (165.0, 85.0), (185.0, 5.0)],
            &[
                (165.0, 10.0),
                (180.0, 10.0),
                (195.0, 10.0),
                (50.0, 10.0),
                (135.0, 10.0),
            ],
            &[97.5, 17.5, 172.5],
        ),
        (
            &[(5.0, 10.0), (30.0, 75.0), (65.0, 5.0)],
            &[
                (20.0, 10.0),
                (75.0, 10.0),
                (0.0, 10.0),
                (150.0, 10.0),
                (95.0, 10.0),
            ],
            &[190.0, 45.0, 85.0],
        ),
        (
            &[(15.0, 55.0), (130.0, 75.0), (180.0, 15.0)],
            &[
                (155.0, 10.0),
                (60.0, 10.0),
                (25.0, 10.0),
                (115.0, 10.0),
                (90.0, 10.0),
            ],
            &[192.5, 127.5, 37.5],
        ),
        (
            &[(15.0, 5.0), (65.0, 70.0), (90.0, 70.0)],
            &[
                (10.0, 10.0),
                (185.0, 10.0),
                (30.0, 10.0),
                (155.0, 10.0),
                (75.0, 10.0),
                (15.0, 10.0),
            ],
            &[2.5, 45.0, 115.0],
        ),
    ];
    let mut wrong = Vec::new();
    for (row, (ends, walls, want)) in rows.into_iter().enumerate() {
        let held = held_clear(ends, walls, 200.0);
        let left = left_on_a_wall(ends, &held, walls, 200.0);
        if !left.is_empty() {
            wrong.push(format!("row {row}: ends {left:?} are left on a wall: {held:?}"));
        }
        if held.iter().zip(want).any(|(&a, &b)| round(a, b, 200.0) > 1e-3) {
            wrong.push(format!("row {row}: held at {held:?}, not {want:?}"));
        }
        all_clear(ends, &held, &[], 200.0).unwrap_or_else(|e| panic!("row {row}: {e}: {held:?}"));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("; "));
}

/// **Nor in any of 20 000 layouts**: one to seven ends round one to six
/// walls, and one to twenty-four, many of them narrow, round one to
/// sixteen, half of them facing one part of the outline, their widths a
/// fifth to nine tenths of it. None is left on a wall beside a whole free
/// place for it, and no two overlap.
///
/// Precondition: a quarter of the layouts leave some end on a wall, there
/// being no such place.
///
/// Controls: one round of visits and none taken or put at a free place,
/// 942 layouts; more rounds and none of either, 380; none put, 4.
#[test]
fn test_projection_held_clear_leaves_no_end_on_a_wall_beside_a_free_place_in_any_layout() {
    let mut seed = 394_u32;
    let mut unit = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed % 1_000_000) as f32 / 1_000_000.0
    };
    let perimeter = 200.0_f32;
    let (mut left, mut walled) = (Vec::new(), 0);
    for layout in 0..20_000 {
        let crowded = layout % 2 == 1;
        let (most_ends, most_walls, wall) = if crowded {
            (24.0, 16.0, 1.0)
        } else {
            (7.0, 6.0, 8.0)
        };
        let n = 1 + (unit() * most_ends) as usize;
        let walls: Vec<(f32, f32)> = (0..1 + (unit() * most_walls) as usize)
            .map(|_| (perimeter * unit(), 2.0 + wall * unit()))
            .collect();
        let raw: Vec<f32> = (0..n)
            .map(|_| {
                if crowded && unit() < 0.6 {
                    0.05 + 0.1 * unit()
                } else {
                    0.2 + unit()
                }
            })
            .collect();
        let (sum, fill) = (raw.iter().sum::<f32>(), 0.2 + 0.7 * unit());
        let part = perimeter * unit();
        let mut ends: Vec<(f32, f32)> = raw
            .iter()
            .map(|w| {
                let at = if unit() < 0.5 {
                    perimeter * unit()
                } else {
                    (part + 30.0 * unit()) % perimeter
                };
                (at, w * fill * perimeter / sum)
            })
            .collect();
        ends.sort_by(|a, b| a.0.total_cmp(&b.0));
        let held = held_clear(&ends, &walls, perimeter);
        all_clear(&ends, &held, &[], perimeter)
            .unwrap_or_else(|e| panic!("layout {layout}: {e}: {ends:?} at {held:?}"));
        walled += usize::from(over_walls(&ends, &held, &walls, perimeter) > 0.01);
        if !left_on_a_wall(&ends, &held, &walls, perimeter).is_empty() {
            left.push(layout);
        }
    }
    assert!(
        walled > 5_000,
        "precondition: only {walled} layouts leave an end on a wall"
    );
    assert!(
        left.is_empty(),
        "{} layouts leave an end on a wall beside a free place, the first {:?}",
        left.len(),
        &left[..left.len().min(5)]
    );
}

/// **Two ends alike that face one place are held in their order, whatever
/// their widths round off**: ends and walls laid out in whole units round an
/// outline of 40, 24 and 20 of them, the unit such that its multiples round,
/// and in one that is whole itself. The third and fourth ends face one place
/// and are as wide as each other, and both go counterclockwise to the
/// start: the fourth is held at it, the third before it, in each.
///
/// Control: the place that the end taken faces found from the free one in
/// `f32` is red at the three units that round, the two in each other's
/// places.
#[test]
fn test_projection_held_clear_holds_two_ends_alike_in_their_order() {
    let mut wrong = Vec::new();
    for (unit, turn) in [
        (54.401_61_f64, 40.0),
        (34.112_21, 24.0),
        (10.580_45, 20.0),
        (4.0, 24.0),
    ] {
        let on = |units: f64| (unit * units) as f32;
        let both = |(along, width): (f64, f64)| (on(along), on(width));
        let ends = [
            (0.0, 0.0),
            (1.0, 0.0),
            (1.0, 1.0),
            (1.0, 1.0),
            (3.0, 1.0),
            (4.0, 1.0),
            (4.0, 1.0),
            (5.0, 0.0),
        ]
        .map(both);
        let walls = [(5.0, 3.0), (1.0, 1.0), (6.0, 2.0)].map(both);
        let want = [turn - 1.5, 1.5, turn - 1.0, 0.0, 2.0, 3.0, 7.5, 3.5].map(on);
        let perimeter = on(turn);
        let held = held_clear(&ends, &walls, perimeter);
        if held.iter().zip(want).any(|(&a, b)| round(a, b, perimeter) > 1e-2) {
            wrong.push(format!("round {perimeter}: held at {held:?}, not {want:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("; "));
}

/// What [`held_clear`] reads for `ends` round `walls`: every end, wall,
/// stretch and gap, each time, and every bound its fit handles. And how
/// many ends it sheds.
fn read_and_shed(ends: &[(f32, f32)], walls: &[(f32, f32)], perimeter: f32) -> (usize, usize) {
    use crate::projection::geometry::{BOUNDS_HANDLED, ENDS_SHED, ENTRIES_READ};
    for count in [&BOUNDS_HANDLED, &ENDS_SHED, &ENTRIES_READ] {
        count.with(|n| n.set(0));
    }
    held_clear(ends, walls, perimeter);
    let [bounds, shed, entries] =
        [&BOUNDS_HANDLED, &ENDS_SHED, &ENTRIES_READ].map(|count| count.with(std::cell::Cell::get));
    (bounds + entries, shed)
}

/// **Taking ends off the walls grows with the square of the ends, not the
/// cube**: all [`held_clear`] reads, the walk over the stretches for each
/// shed among it, for 200, 400 and 800 ends. First the review's layout: an
/// outline 1322 long, an end 510 wide centered in the second of three
/// stretches 300 long, the others narrow and spread over the first and
/// third, so that a third of them, one after the other, are taken to the
/// free 220 further on, and none is shed. Then ends a tenth wider in all
/// than the outline, facing one part of it, a quarter as many walls, so
/// that nearly every end is shed.
///
/// Controls: every end over a wall gone round the outline for, each pass,
/// as before, is red on the first; each shed followed by a walk over the
/// stretches for every end is red on the second.
#[test]
fn test_projection_held_clear_grows_with_the_square_of_its_ends() {
    let mut seed = 398_u32;
    let mut unit = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed % 1_000_000) as f32 / 1_000_000.0
    };
    for n in [200_usize, 400, 800] {
        let half = n / 2;
        let mut taken = vec![(451.0_f32, 510.0_f32)];
        for i in 0..half {
            let along = 300.0 * (i as f32 + 0.5) / half as f32;
            taken.extend([along, 602.0 + along].map(|at| (at, 294.0 / half as f32)));
        }
        let narrow = [(300.5, 1.0), (601.5, 1.0), (952.0, 100.0), (1272.0, 100.0)];
        let m = n / 4;
        let raw: Vec<f32> = (0..n).map(|_| 0.2 + unit()).collect();
        let sum: f32 = raw.iter().sum();
        let mut shed: Vec<(f32, f32)> = raw
            .iter()
            .map(|w| (300.0 + 30.0 * unit(), w * 1100.0 / sum))
            .collect();
        let many: Vec<(f32, f32)> = (0..m)
            .map(|j| (1000.0 * (j as f32 + 0.8 * unit()) / m as f32, 100.0 / m as f32))
            .collect();
        for ends in [&mut taken, &mut shed] {
            ends.sort_by(|a, b| a.0.total_cmp(&b.0));
        }
        let (read, _) = read_and_shed(&taken, &narrow, 1322.0);
        let square = taken.len() * (taken.len() + narrow.len());
        assert!(
            read <= 4 * square,
            "{n} ends taken: {read} read, the square is {square}"
        );
        assert!(
            read > square / 2,
            "precondition: many passes, but {read} read, the square is {square}"
        );
        let (read, sheds) = read_and_shed(&shed, &many, 1000.0);
        let square = n * (n + m);
        assert!(
            2 * read <= square,
            "{n} ends shed: {read} read, the square is {square}"
        );
        assert!(sheds > n / 2, "precondition: only {sheds} of {n} ends shed");
    }
}

/// **A stretch no end of which can go walks no other**: 200, 400 and 800
/// stretches 8 long, an end 10 wide in each, so all overflow and none has
/// room to spare another. All that is read grows with the stretches.
///
/// Control: every stretch asked for a place for each overflowing one's
/// outermost ends is red.
#[test]
fn test_projection_held_clear_walks_no_stretch_for_an_end_that_cannot_go() {
    for m in [200_usize, 400, 800] {
        let walls: Vec<(f32, f32)> = (0..m).map(|j| (12.0 * j as f32, 4.0)).collect();
        let ends: Vec<(f32, f32)> = walls.iter().map(|w| (w.0 + 6.0, 10.0)).collect();
        let (read, shed) = read_and_shed(&ends, &walls, 12.0 * m as f32);
        assert_eq!(shed, 0, "precondition: no end goes");
        assert!(read <= 20 * m, "{m} stretches: {read} read");
    }
}

/// **An end is over a wall by a part of its own width, however long the
/// outline is**: the fourth review's three ends 11 wide, facing one free
/// stretch between two walls, too short for all three, on an outline 200
/// long and on two far longer. On each an end is shed, and all three are
/// clear of both walls to within a hundredth of an end, or an `f32`'s two
/// roundings there.
///
/// Controls: a tolerance that is the present part of the perimeter however
/// narrow the ends sheds none on the two long outlines, and leaves the
/// outer two over the walls, by 0.75 on the first. The tolerance is held
/// from both sides in
/// `test_projection_held_clear_reads_fits_to_within_the_tolerance_and_no_more`.
#[test]
fn test_projection_held_clear_reads_a_long_outline_to_within_a_part_of_an_end() {
    let ends = [(115.0, 11.0), (120.0, 11.0), (121.0, 11.0)];
    for (perimeter, wall, want_shed, want) in [
        (200.0_f32, 141.5, 1, [89.5, 115.0, 126.0]),
        (200_040.0, 141.5, 1, [89.5, 115.0, 126.0]),
        (2_000_040.0, 126.0, 2, [115.0, 136.5, 147.5]),
    ] {
        let walls = [(100.0, 10.0), (wall, 10.0)];
        let held = held_clear(&ends, &walls, perimeter);
        let (_, shed) = read_and_shed(&ends, &walls, perimeter);
        let row = format!("perimeter {perimeter}: held at {held:?}, {shed} shed");
        assert_eq!(shed, want_shed, "{row}");
        let rounding = 2.0 * f32::EPSILON * perimeter;
        let over = over_walls(&ends, &held, &walls, perimeter);
        assert!(over <= rounding.max(0.11), "{row}: {over} over the walls");
        assert!(
            held.iter().zip(want).all(|(a, b)| (a - b).abs() <= rounding),
            "{row}, not {want:?}"
        );
    }
}

/// [`held_clear`]'s places, and how many ends it shed. Found on a thread
/// of its own, so that a loop with no end fails here rather than hanging
/// the run.
fn held_in_time(ends: &[(f32, f32)], walls: &[(f32, f32)], perimeter: f32) -> (Vec<f32>, usize) {
    use crate::projection::geometry::ENDS_SHED;
    let (done, wait) = std::sync::mpsc::channel();
    let (ends, walls) = (ends.to_vec(), walls.to_vec());
    std::thread::spawn(move || {
        let held = held_clear(&ends, &walls, perimeter);
        // The receiver is gone only once this test has failed.
        let _ = done.send((held, ENDS_SHED.with(std::cell::Cell::get)));
    });
    wait.recv_timeout(std::time::Duration::from_secs(60))
        .expect("the visits end")
}

/// **The visits end whatever the widths are**: five ends, some 1e30 times
/// as wide in all as the outline is long, round eight walls; three ends
/// wider in all than the outline beside three so narrow that no part of
/// them is as much as the `f64` sums of the wide ones round off; and three
/// some 1e10 times as wide beside three narrow ones, whose sums are rounded
/// by more than any part of the perimeter. Two stretches could pass an end
/// to each other for such a rounding, over and over; no more ends are shed
/// than there are.
///
/// Controls: a tolerance with no floor for rounding sheds 13 of the six
/// ends of the second; one of the perimeter alone, not of the widths
/// summed, passes them on without end at the last.
#[test]
fn test_projection_held_clear_ends_whatever_the_widths() {
    type Row = (&'static [(f32, f32)], &'static [(f32, f32)]);
    let rows: [Row; 3] = [
        (
            &[
                (24.343, 3.9573333e31),
                (56.6446, 8.0968856e31),
                (61.065205, 2.3190652e31),
                (88.8222, 5.480267e31),
                (169.21739, 1.4645007e30),
            ],
            &[
                (194.5534, 3.448742),
                (16.5106, 4.274684),
                (46.9594, 4.80452),
                (136.379, 2.9932818),
                (52.5946, 4.605308),
                (26.8918, 2.144663),
                (123.19321, 4.772663),
                (169.9944, 4.568744),
            ],
        ),
        (
            &[
                (36.8281, 54.42419),
                (47.98658, 1.192357e-12),
                (54.84496, 2.320379e-13),
                (56.70097, 3.820384e-14),
                (190.1647, 161.312),
                (197.033, 80.84229),
            ],
            &[
                (21.03813, 2.526107),
                (79.21041, 7.737092),
                (186.5141, 3.53349),
                (36.65179, 3.33418),
            ],
        ),
        (
            &[
                (90.84825, 1.619408e12),
                (113.7182, 0.008468936),
                (119.7797, 0.0002126764),
                (172.218, 0.0006775404),
                (181.5618, 1.497787e12),
                (184.7302, 8.121812e11),
            ],
            &[(185.1608, 2.942834), (14.17689, 4.308786)],
        ),
    ];
    for (row, (ends, walls)) in rows.into_iter().enumerate() {
        let (held, shed) = held_in_time(ends, walls, 200.0);
        assert!(shed <= ends.len(), "row {row}: {shed} ends shed");
        assert!(
            held.len() == ends.len() && held.iter().all(|at| (0.0..=200.0).contains(at)),
            "row {row}: each end has a place on the outline: {held:?}"
        );
    }
}

/// **The holds end for an outline no map has**: one end round an outline
/// so short that half a width is no `f32`, as the fourth review found, which
/// is held against the wall it faces into, to an `f32`'s rounding there; and
/// three ends round an outline of no length, and of a length that is no
/// number, which are held apart as on an open line, no walls asked.
///
/// Control: the wall's start rounded to an `f32` is red at the first.
#[test]
fn test_projection_held_clear_ends_whatever_the_perimeter() {
    let ends = [(1.267e-41, 3.841e-42)];
    let walls = [(1.2724e-41, 1.845e-42)];
    let perimeter = 3.4857e-41;
    let (held, shed) = held_in_time(&ends, &walls, perimeter);
    assert!(shed <= 1, "{shed} ends shed");
    let half = 0.5 * (f64::from(ends[0].1) + f64::from(walls[0].1));
    let want = (f64::from(walls[0].0) - half) as f32;
    assert_eq!(held, [want]);

    let ends = [(5.0, 10.0), (5.0, 10.0), (50.0, 10.0)];
    for perimeter in [0.0, -200.0, f32::NAN, f32::INFINITY] {
        let (held, _) = held_in_time(&ends, &[(5.0, 10.0), (50.0, 10.0)], perimeter);
        assert_eq!(held, [0.0, 10.0, 50.0], "perimeter {perimeter}");
    }
}

/// **A width that is not a positive, finite number is read as 0**: an end
/// of one beside three others on an outline 200 long is held, and the
/// others are, as with a width of 0; and so beside five ends far wider than
/// the outline, the fourth review's case.
///
/// Controls: the widths taken as they are is red at both, some ends held at
/// no number for a width of `-inf`; only the infinite kept, and only the
/// negative, at the first.
#[test]
fn test_projection_held_clear_reads_a_width_that_is_no_length_as_none() {
    let walls = [(100.0, 10.0), (141.5, 10.0)];
    let with = |width: f32| [(115.0, 11.0), (118.0, width), (120.0, 11.0), (121.0, 11.0)];
    let (none, _) = held_in_time(&with(0.0), &walls, 200.0);
    let wide = |width: f32| {
        [
            (24.343, 3.9573333e31),
            (56.6446, 8.0968856e31),
            (61.065205, 2.3190652e31),
            (88.8222, 5.480267e31),
            (120.0, width),
            (169.21739, 1.4645007e30),
        ]
    };
    let (far_none, _) = held_in_time(&wide(0.0), &walls, 200.0);
    for width in [f32::NEG_INFINITY, f32::INFINITY, f32::NAN, -5.0] {
        let (held, _) = held_in_time(&with(width), &walls, 200.0);
        assert_eq!(held, none, "width {width}");
        let (held, _) = held_in_time(&wide(width), &walls, 200.0);
        assert_eq!(held, far_none, "width {width}, beside ends far wider");
    }
}

/// A rectangle 50 by 20 at the origin, its corners square.
fn box_50_20() -> crate::flow::Outline {
    crate::flow::outline(
        Rect::new(Vec2::ZERO, Vec2::new(50.0, 20.0)),
        crate::document::values::Shape::Rectangle {
            radius: crate::document::values::Percent::new(0),
        },
    )
}

/// Whether every whole place from `from` to `to` along an outline lies
/// within one of `walls`.
fn walled(walls: &[(f32, f32)], from: f32, to: f32) -> bool {
    (from as i32..=to as i32).all(|s| {
        walls
            .iter()
            .any(|&(at, width)| (s as f32 - at).abs() <= 0.5 * width + 1e-3)
    })
}

/// **A path as long as a lay draws is walled where it runs along the
/// node**: a line 2 above the top side of a box 50 by 20, running from
/// `-1e13` to `1e13`, walls the whole top side, as one from `-1e3` to
/// `1e3` does — the halvings reach down to the piece next to the node.
///
/// Control: 24 halvings at most, not 64, is red.
#[test]
fn test_projection_portal_walls_reach_along_a_path_as_long_as_a_lay_draws() {
    for reach in [1e3_f32, 1e13] {
        let path = Leaving {
            curves: vec![Curve::Line(Vec2::new(-reach, -2.0), Vec2::new(reach, -2.0))],
            radius: 1.0,
        };
        let walls = portal_walls(&box_50_20(), &[path], (0.0, 20.0));
        assert!(
            walled(&walls, 0.0, 50.0),
            "the line {reach} long leaves the top side unwalled: {} walls",
            walls.len()
        );
    }
}

/// **One path's walls stop at `WALL_SAMPLE_CAP` points**, as its doc
/// says: a line 2 above the top side of a box 100 000 by 20, all of it
/// within the band, is walled from its start for some thousands of
/// steps, and not halfway along.
///
/// Control: a cap of 2²⁰ points, which the line's samples stay under, is
/// red at the second assertion.
#[test]
fn test_projection_portal_walls_stop_at_the_sample_cap() {
    let wide = crate::flow::outline(
        Rect::new(Vec2::ZERO, Vec2::new(100_000.0, 20.0)),
        crate::document::values::Shape::Rectangle {
            radius: crate::document::values::Percent::new(0),
        },
    );
    let path = Leaving {
        curves: vec![Curve::Line(Vec2::new(0.0, -2.0), Vec2::new(100_000.0, -2.0))],
        radius: 1.0,
    };
    let walls = portal_walls(&wide, &[path], (0.0, 20.0));
    assert!(
        walled(&walls, 0.0, 3000.0),
        "the line's first 3000 steps are not walled: {} walls",
        walls.len()
    );
    assert!(
        !walled(&walls, 50_000.0, 50_000.0),
        "halfway along the line is walled, past the cap: {} walls",
        walls.len()
    );
}

/// **A curve with no finite speed bound is halved, not passed over**: a
/// quadratic from the right side's midpoint of a box 50 by 20, through
/// `(3e38, 10)` to `(-3e38, 10)` — legs past the largest `f32` — walls
/// the place it leaves from, 60 round from the top side's start.
///
/// Control: such a piece passed over is red.
#[test]
fn test_projection_portal_walls_halve_a_curve_with_no_finite_speed_bound() {
    let path = Leaving {
        curves: vec![Curve::Quadratic(
            Vec2::new(50.0, 10.0),
            Vec2::new(3e38, 10.0),
            Vec2::new(-3e38, 10.0),
        )],
        radius: 1.0,
    };
    let walls = portal_walls(&box_50_20(), &[path], (0.0, 20.0));
    assert!(
        walled(&walls, 60.0, 60.0),
        "the place the curve leaves from is not walled: {walls:?}"
    );
}

/// **Ink inside the node is walled as far in as an end drawn inward
/// reaches**: a line 8 inside the top side of a box 50 by 20 walls the
/// top side for ends reaching 10 in, and not for ends that reach out
/// only.
///
/// Control: the band's inner edge read as the outline is red.
#[test]
fn test_projection_portal_walls_reach_inward_for_ends_drawn_inward() {
    let path = || Leaving {
        curves: vec![Curve::Line(Vec2::new(5.0, 8.0), Vec2::new(45.0, 8.0))],
        radius: 1.0,
    };
    let inward = portal_walls(&box_50_20(), &[path()], (-10.0, 20.0));
    assert!(
        walled(&inward, 10.0, 40.0),
        "the line 8 inside is not walled for ends reaching 10 in: {inward:?}"
    );
    let outward = portal_walls(&box_50_20(), &[path()], (0.0, 20.0));
    assert!(
        !walled(&outward, 10.0, 40.0),
        "precondition: for ends reaching out only, it is not walled there"
    );
}

/// **A portal end keeps clear of a line link leaving its side**, as of a
/// connector: the issue's map with node 2 linked to by a line, not a
/// child.
///
/// Precondition: where it faces, the marker's ink would touch the line's.
///
/// Control: `held_clear` ignoring the walls is red.
#[test]
fn test_projection_a_portal_end_keeps_clear_of_a_line_link_leaving_its_side() {
    let mut p = Projected::new(load_map(json!({"nodes": [
        node(1, None, json!({"sections": [text_section("One")], "links": [
            {"to": 3, "kind": "portal"}, {"to": 2, "kind": "line"}
        ]})),
        node(2, None, json!({"position": [300.0, 0.0], "sections": [text_section("Two")]})),
        node(3, None, json!({"position": [600.0, 0.0], "sections": [text_section("Three")]})),
    ]})));
    let links = kids(&p.doc, ident(&p.doc, 1), DocKind::Link);
    let (mut portal, mut line_inks) = (None, Vec::new());
    for id in links {
        match &p.projector.units[&id].body {
            UnitBody::Portal(_) => portal = Some(id),
            UnitBody::Line(line) => {
                line_inks = line
                    .flows
                    .iter()
                    .filter_map(|f| f.placed.as_ref())
                    .flat_map(inks)
                    .collect()
            }
            _ => {}
        }
    }
    let portal = portal.expect("the portal");
    assert!(line_inks.len() >= 4, "precondition: the line link draws ink");
    let (own, center) = marker(&p, portal);
    let (faced, held) = faced_and_held(&p, portal);
    let shift = center_at(&p, portal, faced) - center;
    let there: Vec<Rect> = own.iter().map(|r| Rect::new(r.origin + shift, r.size)).collect();
    assert!(
        touch(&there, &line_inks),
        "precondition: where it faces, {faced}, the marker's ink would touch the line's"
    );
    assert!(
        !touch(&own, &line_inks),
        "the marker, held at {held} from {faced}, touches the line link's ink"
    );
    p.check().unwrap();
}

/// The ink of the end at node 1 of `portal`: its marker's glyphs, and its
/// label's box when it has one.
fn end_ink(p: &Projected, portal: NodeId) -> Vec<Rect> {
    let UnitBody::Portal(state) = &p.projector.units[&portal].body else {
        panic!("a portal");
    };
    let end = &state.end[0];
    let mut out = inks(end.marker.placed.as_ref().expect("its marker is placed"));
    if let (Some(center), Some(flow)) = (end.label.center, end.label.flow.as_ref()) {
        out.push(Rect::new(center - 0.5 * flow.shaped.size, flow.shaped.size));
    }
    out
}

/// **Swept round the node, ends keep clear of the path and of each
/// other**: node 2, a child of node 1, at sixteen angles round it; two
/// portals from node 1 — one with a label — toward nodes a little either
/// side of node 2's direction, so they face the side its connector
/// leaves; on node 1 drawn as a rectangle and as an ellipse. In every
/// layout no marker's ink, and no label's box, touches the connector's
/// ink, and the two ends' inks do not touch each other; and node 2, moved
/// from there to the next angle, leaves what a fresh projection makes.
///
/// Precondition: where they face, some end's marker would touch the
/// connector's ink in some layout.
///
/// Controls: `held_clear` returning `held_apart` is red at the
/// connector; the ends in a stretch moved in from its walls but not held
/// apart from each other is red at the two ends; phase C not holding a
/// node's portal ends again after fanning its sides is red at the `check`.
#[test]
fn test_projection_portal_ends_swept_round_their_node_keep_clear_of_its_path_and_each_other() {
    use crate::document::mutation::ops::{DocMutation, NodeOp};
    use crate::document::tests::writer_support::{request, single};
    let mut faced_touch = false;
    for shape in [json!(null), json!("ellipse")] {
        for step in 0..16 {
            for skew in [-0.3_f32, 0.0, 0.3] {
                let angle = step as f32 * std::f32::consts::TAU / 16.0;
                let at = |turn: f32, far: f32| {
                    let d = Vec2::from_angle(angle + turn) * far;
                    json!([d.x, d.y])
                };
                let mut one = json!({"sections": [text_section("Node one")], "links": [
                    {"to": 3, "kind": "portal", "ends": [{"label": {"spans": [{"text": "out"}]}}, {}]},
                    {"to": 4, "kind": "portal"}
                ]});
                if !shape.is_null() {
                    one["shape"] = shape.clone();
                }
                let mut p = Projected::new(load_map(json!({"nodes": [
                    node(1, None, one),
                    node(2, Some(1), json!({"position": at(0.0, 260.0), "sections": [text_section("Two")]})),
                    node(3, None, json!({"position": at(skew, 600.0), "sections": [text_section("Three")]})),
                    node(4, None, json!({"position": at(skew + 0.2, 600.0), "sections": [text_section("Four")]})),
                ]})));
                let row = format!("shape {shape}, angle {angle}, skew {skew}");
                let connector = connector_inks(&p);
                let portals = kids(&p.doc, ident(&p.doc, 1), DocKind::Link);
                let mut own = Vec::new();
                for &portal in &portals {
                    let ink = end_ink(&p, portal);
                    let (_, center) = marker(&p, portal);
                    let (faced, _) = faced_and_held(&p, portal);
                    let shift = center_at(&p, portal, faced) - center;
                    let there: Vec<Rect> = ink.iter().map(|r| Rect::new(r.origin + shift, r.size)).collect();
                    faced_touch |= touch(&there, &connector);
                    own.push(ink);
                }
                assert!(
                    !touch(&own[0], &own[1]),
                    "{row}: the two ends at node 1 touch each other"
                );
                for ink in &own {
                    assert!(
                        !touch(ink, &connector),
                        "{row}: an end at node 1 touches the connector's ink"
                    );
                }
                let next = Vec2::from_angle(angle + std::f32::consts::TAU / 16.0) * 260.0;
                let mutation = single(DocKind::Node, DocMutation::Node(NodeOp::SetPosition(next)));
                let two = ident(&p.doc, 2);
                p.apply(request(mutation, vec![two], "move node 2 to the next angle"))
                    .unwrap();
                p.check()
                    .unwrap_or_else(|e| panic!("{row}, node 2 moved on: {e}"));
            }
        }
    }
    assert!(
        faced_touch,
        "precondition: where they face, some end would touch the connector's ink"
    );
}

/// One layout of the crowded sweep: node 1, with a child in each of the
/// directions `paths`, 400 away, and a portal toward each of `portals`,
/// 900 away, in degrees; and, before those, when `set` is one, a portal
/// whose end at node 1 is set there. `over` are the portals, numbered as
/// in `portals`, whose ends there is no room for clear of the paths and
/// the set end.
struct Crowd {
    shape: &'static str,
    text: &'static str,
    paths: &'static [f32],
    portals: &'static [f32],
    set: Option<f32>,
    over: &'static [usize],
}

impl Crowd {
    /// The layout, projected.
    fn projected(&self) -> Projected {
        let at = |degrees: f32, far: f32| {
            let d = Vec2::from_angle(degrees.to_radians()) * far;
            json!([d.x, d.y])
        };
        let mut links: Vec<Value> = self
            .set
            .iter()
            .map(|border_t| json!({"to": 100, "kind": "portal", "ends": [{"border_t": border_t}, {}]}))
            .collect();
        links.extend(
            (100..)
                .zip(self.portals)
                .map(|(id, _)| json!({"to": id, "kind": "portal"})),
        );
        let mut one = json!({"sections": [text_section(self.text)], "links": links});
        if self.shape != "rectangle" {
            one["shape"] = json!(self.shape);
        }
        let mut nodes = vec![node(1, None, one)];
        nodes.extend((2..).zip(self.paths).map(|(id, &a)| {
            node(
                id,
                Some(1),
                json!({"position": at(a, 400.0), "sections": [text_section("C")]}),
            )
        }));
        nodes.extend((100..).zip(self.portals).map(|(id, &a)| {
            node(
                id,
                None,
                json!({"position": at(a, 900.0), "sections": [text_section("P")]}),
            )
        }));
        Projected::new(load_map(json!({"nodes": nodes})))
    }
}

/// **Where the paths and a set end leave some ends no room, the others
/// stay clear of them, and no two ends touch**: on a rectangle and an
/// ellipse, with and without an end whose `border_t` is set, exactly the
/// ends each row names touch the ink of a path or of the set end, which
/// is what makes the row crowded. Then the last of those ends is set where
/// it faces and unset, and the first path's node moved a twelfth of a turn
/// on: each of the three leaves what a fresh projection makes.
///
/// Controls: an end's node not marked when the end is set where it faces
/// is red at the first two edits' `check`, and phase C not holding a
/// node's portal ends again after fanning its sides at the third's. And,
/// by row: the fallback holding every end unbounded, as plain
/// `held_apart`, puts ends the row does not name on a path in rows 0 and
/// 1; no fallback leaves other ends on a path than the row names in all
/// six.
#[test]
fn test_projection_portal_ends_crowded_round_their_node_stay_clear_where_there_is_room() {
    use crate::document::mutation::ops::{DocMutation, NodeOp, PortalEndOp};
    use crate::document::tests::writer_support::{request, single};
    let rows = [
        Crowd {
            shape: "rectangle",
            text: "The hub of it",
            paths: &[150.0, 105.0, 300.0, 0.0, 180.0],
            portals: &[105.0, 110.0, 30.0, 345.0, 15.0],
            set: None,
            over: &[1, 2],
        },
        Crowd {
            shape: "rectangle",
            text: "The hub",
            paths: &[300.0, 330.0, 120.0],
            portals: &[300.0, 0.0, 270.0],
            set: Some(0.1),
            over: &[0],
        },
        Crowd {
            shape: "rectangle",
            text: "The hub",
            paths: &[120.0, 15.0, 105.0, 270.0],
            portals: &[75.0, 80.0, 30.0, 165.0],
            set: Some(0.45),
            over: &[0, 2],
        },
        Crowd {
            shape: "ellipse",
            text: "The hub",
            paths: &[90.0, 315.0, 255.0],
            portals: &[270.0, 270.0, 315.0],
            set: None,
            over: &[0, 1],
        },
        Crowd {
            shape: "ellipse",
            text: "The hub of it",
            paths: &[345.0, 90.0],
            portals: &[300.0, 305.0, 75.0, 270.0, 135.0],
            set: None,
            over: &[0],
        },
        Crowd {
            shape: "ellipse",
            text: "The hub of all of it",
            paths: &[45.0, 315.0],
            portals: &[45.0, 50.0, 55.0, 315.0, 120.0, 135.0, 270.0],
            set: Some(0.9),
            over: &[2, 5],
        },
    ];
    let mut wrong = Vec::new();
    for (row, crowd) in rows.iter().enumerate() {
        let mut p = crowd.projected();
        let mut taken = Vec::new();
        for id in (2..).take(crowd.paths.len()) {
            let connector = kid(&p.doc, ident(&p.doc, id), DocKind::Connector);
            let UnitBody::Line(line) = &p.projector.units[&connector].body else {
                panic!("a connector");
            };
            taken.extend(line.flows.iter().filter_map(|f| f.placed.as_ref()).flat_map(inks));
        }
        let mut ends: Vec<Vec<Rect>> = kids(&p.doc, ident(&p.doc, 1), DocKind::Link)
            .into_iter()
            .map(|portal| end_ink(&p, portal))
            .collect();
        if crowd.set.is_some() {
            taken.extend(ends.remove(0));
        }
        assert_eq!(ends.len(), crowd.portals.len(), "row {row}: an end a portal");
        for a in 0..ends.len() {
            for b in a + 1..ends.len() {
                if touch(&ends[a], &ends[b]) {
                    wrong.push(format!("row {row}: ends {a} and {b} touch"));
                }
            }
        }
        let over: Vec<usize> = (0..ends.len()).filter(|&k| touch(&ends[k], &taken)).collect();
        if over != crowd.over {
            wrong.push(format!(
                "row {row}: ends {over:?} touch a path or the set end, not {:?}",
                crowd.over
            ));
        }
        let portals = kids(&p.doc, ident(&p.doc, 1), DocKind::Link);
        let at = crowd.over[crowd.over.len() - 1] + usize::from(crowd.set.is_some());
        let UnitBody::Portal(state) = &p.projector.units[&portals[at]].body else {
            panic!("a portal");
        };
        let end = state.end[0].marker.id.expect("its marker element");
        let outline = p.projector.nodes[&ident(&p.doc, 1)].outline;
        let (_, perimeter) = portal_along(&outline, BorderPoint::Auto, Vec2::ZERO);
        let faces = faced_and_held(&p, portals[at]).0 / perimeter;
        let set = |to| {
            single(
                DocKind::PortalEnd,
                DocMutation::PortalEnd(PortalEndOp::SetBorderT(to)),
            )
        };
        let on = Vec2::from_angle((crowd.paths[0] + 30.0).to_radians()) * 400.0;
        let moved = single(DocKind::Node, DocMutation::Node(NodeOp::SetPosition(on)));
        let two = ident(&p.doc, 2);
        for (mutation, id, why) in [
            (set(Some(faces)), end, "set an end's border_t"),
            (set(None), end, "unset it"),
            (moved, two, "move the first path's node"),
        ] {
            p.apply(request(mutation, vec![id], why)).unwrap();
            if let Err(e) = p.check() {
                wrong.push(format!("row {row}, {why}: {e}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("; "));
}
