// SPDX-License-Identifier: MPL-2.0

//! A line that arrives over a gap in a ring ends on the ring's own line
//! (#386, rulings V1-B49.2 and V1-B49.3): its last glyph goes in until it
//! keeps its own gap to the nearest bead, or until it stands level with the
//! middles of the ring's largest beads, whichever comes first. Read from the
//! inks the projector laid and where it placed them, never from the ring's
//! line as the projector holds it: the tests say what is drawn.

use glam::Vec2;
use serde_json::{json, Value};

use super::connector_tests::{gap, inks, median, ring_inks};
use super::corpus::insert_ring_inside;
use super::maps::{ident, kid, kids, load_map, merged, node, text_section};
use super::support::Projected;
use crate::arena::NodeId;
use crate::document::element::DocKind;
use crate::document::mutation::ops::{DocMutation, LayoutOp, NodeOp, RingOp, SpanOp};
use crate::document::tests::writer_support::{request, single};
use crate::flow::Rect;
use crate::projection::stages::gap_and_size;
use crate::projection::state::UnitBody;

/// How far off the level of the beads a glyph's middle may stand on them,
/// canvas units.
pub(super) const LEVEL: f32 = 0.05;

/// A ring that repeats `text`, `spacing` apart.
pub(super) fn ring(text: &str, spacing: f32, more: Value) -> Value {
    let own = json!({
        "fit": "repeat", "size": 0.25, "spacing": spacing, "spans": [{"text": text}]
    });
    merged(own, more)
}

/// A hub, node 1, and node 2 at `at`, `size` large and with `frame`, its
/// connector drawn with `content`.
fn arriving(at: [f32; 2], size: [f32; 2], frame: Value, content: &str) -> Projected {
    Projected::new(load_map(json!({"nodes": [
        node(1, None, json!({"min_size": [160.0, 60.0], "sections": [text_section("hub")]})),
        node(2, Some(1), json!({
            "position": at, "min_size": size, "sections": [{"spans": []}], "frame": frame,
            "connector": {"content": content},
        })),
    ]})))
}

/// How a line ends at a node.
#[derive(Clone, Copy, Debug)]
pub(super) struct End {
    /// The middle of its ink there, from the middle of the node.
    pub(super) at: Vec2,
    /// From that ink to the nearest ink of the node's rings.
    pub(super) near: f32,
    /// The gap it keeps: that between its own inks, a far trail's natural one.
    pub(super) own: f32,
    /// How far out of the node its middle stands past the middles of the
    /// largest beads on that side; negative further in.
    pub(super) past: f32,
    /// How deep that side's largest bead and that ink are together.
    pub(super) deep: f32,
}

impl End {
    /// Whether it keeps its own gap to the nearest bead.
    pub(super) fn keeps(&self) -> bool {
        (0.95..=1.05).contains(&(self.near / self.own))
    }

    /// Whether it stands level with the largest beads.
    pub(super) fn level(&self) -> bool {
        self.past.abs() <= LEVEL
    }
}

/// The end of the connector of node 2 at it, which arrives on the side that
/// `normal` points out of: a straight side of a ring.
fn end(p: &Projected, normal: Vec2) -> End {
    let id = ident(&p.doc, 2);
    let UnitBody::Line(line) = &p.projector.units[&kid(&p.doc, id, DocKind::Connector)].body else {
        panic!("a connector");
    };
    let own = inks(line.flows[0].placed.as_ref().expect("a drawn line"));
    stands(p, id, normal, &own, own[own.len() - 1])
}

/// How the line whose inks are `own` stands by its end ink `last` at the
/// node `id`, on the side that `normal` points out of.
pub(super) fn stands(p: &Projected, id: NodeId, normal: Vec2, own: &[Rect], last: Rect) -> End {
    let beads = ring_inks(&p.projector, id);
    let rect = p.projector.nodes[&id].rect;
    // The beads of that side: those whose middle lies beyond the node's own
    // side or on it, by no more than half the bead inside it.
    let out = |r: &Rect| (r.center() - rect.center()).dot(normal);
    let (half, along) = (0.5 * rect.size.dot(normal.abs()), normal.perp().abs());
    let side: Vec<&Rect> = beads
        .iter()
        .filter(|b| {
            let (deep, aside) = (b.size.dot(normal.abs()), (b.center() - rect.center()).dot(along));
            out(b) > half - deep && aside.abs() < 0.5 * rect.size.dot(along) - deep
        })
        .collect();
    let deepest = side.iter().map(|b| b.size.dot(normal.abs())).fold(0.0, f32::max);
    let large: Vec<f32> = side
        .iter()
        .filter(|b| b.size.dot(normal.abs()) > 0.99 * deepest)
        .map(|b| out(b))
        .collect();
    assert!(!large.is_empty(), "precondition: beads on the side");
    End {
        at: last.center() - rect.center(),
        near: beads.iter().map(|b| gap(&last, b)).fold(f32::INFINITY, f32::min),
        own: median(own.windows(2).map(|w| gap(&w[0], &w[1])).collect()),
        past: out(&last) - median(large),
        deep: deepest + last.size.dot(normal.abs()),
    }
}

/// Every end over a sweep of the node's width, which moves the beads along
/// the side under the line, keeps its gap or stands level with the largest
/// beads, nearer neither than it may; and the sweep meets both, and ends
/// whose nearest bead is further than their gap.
fn holds_over_widths(frame: &Value, content: &str) {
    let (mut kept, mut level) = (0, 0);
    for step in 0..40_u16 {
        let size = [180.0 + 1.5 * f32::from(step), 80.0];
        let p = arriving([80.0 - 0.5 * size[0], 400.0], size, frame.clone(), content);
        let end = end(&p, -Vec2::Y);
        assert!(
            end.near > 0.95 * end.own && end.past > -LEVEL && (end.keeps() || end.level()),
            "{frame} {content} {size:?}: {end:?}"
        );
        if end.level() {
            level += 1;
        } else {
            kept += 1;
        }
    }
    assert!(
        kept > 2 && level > 2,
        "precondition: {frame} {content}: {kept} ends at a bead, {level} over a hole"
    );
}

/// Round a ring that runs outside the node's drawn rectangle, a line that
/// arrives over a hole ends in the ring, not inside the node.
///
/// Control: the epic's sources as they stood before (a36aac26), whose end
/// goes on to the node's drawn rectangle.
#[test]
fn test_projection_a_line_over_a_hole_ends_in_a_ring_outside_the_rectangle() {
    for (text, spacing, content) in [("◆", 24.0, "·"), ("◆·", 24.0, "·"), ("◆", 60.0, "✦")] {
        let frame = json!({"inset": 6.0, "rings": [ring(text, spacing, json!({}))]});
        holds_over_widths(&frame, content);
    }
}

/// And in a ring whose beads stand on the node's own outline, half inside
/// its drawn rectangle: the line goes in past that rectangle's side.
///
/// Control: the epic's sources as they stood before (a36aac26), whose end
/// stops before the rectangle, short of the ring.
#[test]
fn test_projection_a_line_over_a_hole_ends_in_a_ring_inset_into_the_rectangle() {
    let sides = json!({"vertical": "◆", "corners": ["◇", "◇", "◇", "◇"]});
    for (spacing, content) in [(24.0, "·"), (60.0, "✦")] {
        let frame = json!({"inset": 0.0, "rings": [ring("◆", spacing, sides.clone())]});
        holds_over_widths(&frame, content);
    }
}

/// Of two rings a line ends in the outer one.
///
/// Control: the line of the innermost ring (`rings_of`, first for last).
#[test]
fn test_projection_a_line_over_a_hole_ends_in_the_outermost_ring() {
    let rings = [ring("·", 2.0, json!({})), ring("◆", 24.0, json!({}))];
    let (mut level, outer) = (0, rings[1].clone());
    for step in 0..40_u16 {
        let size = [180.0 + 1.5 * f32::from(step), 80.0];
        let p = arriving(
            [80.0 - 0.5 * size[0], 400.0],
            size,
            json!({"inset": 6.0, "gap": 6.0, "rings": rings}),
            "·",
        );
        let end = end(&p, -Vec2::Y);
        assert!(
            end.past > -LEVEL && (end.keeps() || end.level()),
            "{outer} {size:?}: {end:?}"
        );
        level += u16::from(end.level());
    }
    assert!(level > 2, "precondition: {level} ends over a hole");
}

/// The ends at a sparse ring, 200 wide, of a line drawn with `✦` and `far`
/// or near, as the node it leads to is dragged past below it, 2 units at a
/// time: of each step the end before and after, where both stand on the
/// ring's straight bottom.
fn dragged(width: f32, far: bool) -> Vec<[End; 2]> {
    const REACH: f32 = 320.0;
    let frame = json!({"inset": 6.0, "rings": [ring("◆", 24.0, json!({}))]});
    let mut p = Projected::new(load_map(json!({"nodes": [
        node(1, None, json!({
            "min_size": [width, 80.0], "sections": [{"spans": []}], "frame": frame,
        })),
        node(2, Some(1), json!({
            "position": [-REACH, 400.0], "min_size": [80.0, 40.0], "sections": [{"spans": []}],
            "connector": {"content": "✦", "far": far},
        })),
    ]})));
    let (hub, leaf) = (ident(&p.doc, 1), ident(&p.doc, 2));
    let line = kid(&p.doc, leaf, DocKind::Connector);
    let (mut steps, mut before) = (Vec::new(), None::<End>);
    for step in 0..=(REACH as u16 + 50) {
        let to = Vec2::new(-REACH + 2.0 * f32::from(step), 400.0);
        let moved = single(DocKind::Node, DocMutation::Node(NodeOp::SetPosition(to)));
        p.apply(request(moved, vec![leaf], "drag"))
            .expect("the drag applies");
        let UnitBody::Line(state) = &p.projector.units[&line].body else {
            panic!("a connector");
        };
        let placed = match &state.far {
            Some(voices) => voices.end[0].trail.as_ref(),
            None => state.flows[0].placed.as_ref(),
        };
        let own = inks(placed.expect("a drawn line"));
        let mut end = stands(&p, hub, Vec2::Y, &own, own[0]);
        if far {
            // A trail's inks stand further apart than it does from the ring.
            end.own = gap_and_size(state).0;
        }
        // The corners' beads stand elsewhere.
        let now = (end.at.y > 40.0 && end.at.x.abs() < 0.5 * width - 20.0).then_some(end);
        steps.extend(before.zip(now).map(|(a, b)| [a, b]));
        before = now;
    }
    assert!(
        steps.len() > 100,
        "precondition: {} steps on one side",
        steps.len()
    );
    steps
}

/// Whether `end` keeps its gap or stands level with the ring, and goes no
/// further in.
fn stands_well(end: &End) -> bool {
    end.near > 0.95 * end.own && end.past > -LEVEL && (end.keeps() || end.level())
}

/// A node dragged past the one its line arrives at: a near line's end moves
/// less than the drag, at a bead and over a hole alike; the trail of a far
/// one, which slides along the ring, steps no further than from resting on a
/// bead to level with it (ruling V1-B49.4).
///
/// Controls: the epic's sources as they stood before (a36aac26), and the
/// place a line stops at rounded to four units (`Projector::stop`), red on
/// the near one; that of a voice's trail alone 4 units further in (`voice`),
/// red on the far one.
#[test]
fn test_projection_a_drag_moves_a_near_end_evenly_and_a_far_one_by_no_more_than_a_bead() {
    let mut met = [false; 2];
    for width in [180.0, 192.0, 204.0, 216.0, 228.0] {
        for [a, b] in dragged(width, false) {
            assert!(stands_well(&a) && stands_well(&b), "near, {width}: {a:?} {b:?}");
            assert!(a.at.distance(b.at) < 1.0, "near, {width}: {a:?} to {b:?}");
            met[usize::from(b.level())] = true;
        }
    }
    assert!(
        met[0] && met[1],
        "precondition: near ends at a bead and over a hole: {met:?}"
    );
    let (mut dropped, mut most) = (0, 0.0_f32);
    for [a, b] in dragged(200.0, true) {
        assert!(stands_well(&a) && stands_well(&b), "far: {a:?} {b:?}");
        let (step, bead) = (a.at.distance(b.at), 0.5 * a.deep.max(b.deep));
        assert!(
            step < bead + 2.0,
            "far: {step} for a bead of {bead}: {a:?} to {b:?}"
        );
        dropped += u8::from(step > 2.0);
        most = most.max(step);
    }
    assert!(
        dropped > 0,
        "precondition: the trail comes over a bead and a hole: {most}"
    );
}

/// Every edit that moves the line a ring runs on, or its beads, lays the
/// lines that end there again: the layers kept up to date equal a full
/// projection, for a line drawn whole and for the far one's voices.
///
/// Controls: an edited ring not told to the lines there (`reach_changed`);
/// for the ring put inside it, the last added ring's line (`rings_of`).
#[test]
fn test_projection_an_edited_ring_moves_the_end_over_its_hole_as_a_reload_does() {
    for far in [false, true] {
        let frame = json!({"inset": 6.0, "rings": [ring("◆", 24.0, json!({}))]});
        let mut p = arriving([-30.0, 400.0], [213.0, 80.0], frame, "·");
        if far {
            p = Projected::new(load_map(json!({"nodes": [
                node(1, None, json!({"min_size": [160.0, 60.0], "sections": [text_section("hub")]})),
                node(2, Some(1), json!({
                    "position": [-30.0, 400.0], "min_size": [213.0, 80.0],
                    "sections": [{"spans": []}],
                    "frame": {"inset": 6.0, "rings": [ring("◆", 24.0, json!({}))]},
                    "connector": {"content": "·", "far": true},
                })),
            ]})));
        }
        let id = ident(&p.doc, 2);
        let of = kids(&p.doc, kid(&p.doc, id, DocKind::Frame), DocKind::Ring)[0];
        let span = kid(&p.doc, of, DocKind::Span);
        let space = |by| DocMutation::Ring(RingOp::Layout(LayoutOp::SetSpacing(Some(by))));
        let say = |text: &str| DocMutation::Span(SpanOp::SetText(text.into()));
        let size = |w, h| DocMutation::Node(NodeOp::SetMinSize(Some(Vec2::new(w, h))));
        for (kind, edit, target) in [
            (DocKind::Ring, space(40.0), of),
            (DocKind::Ring, space(17.0), of),
            (DocKind::Span, say("·"), span),
            (DocKind::Span, say("· ◆"), span),
            (DocKind::Node, size(240.0, 80.0), id),
            (DocKind::Node, size(240.0, 130.0), id),
        ] {
            let what = format!("far {far}: {edit:?}");
            p.apply(request(single(kind, edit), vec![target], "edit"))
                .unwrap_or_else(|why| panic!("{what}: {why:?}"));
            p.check().unwrap_or_else(|why| panic!("{what}: {why}"));
        }
        // A ring put inside it: the outermost is no longer the last added.
        let inside = insert_ring_inside(&p.doc, of, "·".into(), "a ring inside it").expect("a ring");
        p.apply(inside).expect("the ring is inserted");
        p.check()
            .unwrap_or_else(|why| panic!("far {far}: a ring inside it: {why}"));
    }
}
