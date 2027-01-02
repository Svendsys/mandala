// SPDX-License-Identifier: MPL-2.0

//! Connector geometry (#296): the side a path attaches at, the curve it
//! runs along, where its glyphs stop at a frame, the fan of the paths
//! that share a side. Each property is read
//! from what the projector placed — glyph inks from the placed runs'
//! metrics, read here and not through the projector's own reading of
//! them — and every projector test ends on the oracle.

use glam::Vec2;
use serde_json::{json, Value};

use crate::arena::NodeId;
use crate::document::element::DocKind;
use crate::document::values::Anchor;
use crate::flow::{place_pitched, Curve, Outline, PathEnd, Rect, LAST_PITCHED};
use crate::projection::geometry::{
    path_through, side_point, side_toward, untangle, untangle_holding, Lane, NearGrid, Nearby, Samples,
    Sides, CLEARANCE, HELD_SAMPLES, SPLAY_CAP, UNTANGLE_CLOSE, UNTANGLE_GRIDDED, UNTANGLE_GRIDS,
    UNTANGLE_HELD, UNTANGLE_LISTED, UNTANGLE_MEASURED, UNTANGLE_ROUNDS, UNTANGLE_SAMPLED, UNTANGLE_SCRATCH,
};
use crate::projection::state::{LineState, Placed, UnitBody};
use crate::projection::tests::maps::{ident, kid, load_map, node, text_section};
use crate::projection::tests::support::Projected;
use crate::projection::Projector;
use crate::util::tests::choices::Choices;

/// A ring of middle dots `size` of the node's shorter side, round a node
/// at least `w × h`.
fn dotted(w: f32, h: f32) -> Value {
    json!({
        "min_size": [w, h],
        "frame": {"inset": 4.0, "rings": [{"fit": "repeat", "size": 0.25, "spans": [{"text": "·"}]}]}
    })
}

/// `fields` with `more` merged in.
fn with(mut fields: Value, more: Value) -> Value {
    if let (Some(out), Some(more)) = (fields.as_object_mut(), more.as_object()) {
        for (k, v) in more {
            out.insert(k.clone(), v.clone());
        }
    }
    fields
}

/// The canvas box of each inked glyph of `placed`: its pen the run's
/// baseline below its box's corner, its ink about the pen as shaped.
pub(super) fn inks(placed: &Placed) -> Vec<Rect> {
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

/// The gap between two boxes, 0 where they meet.
pub(super) fn gap(a: &Rect, b: &Rect) -> f32 {
    (b.origin - a.max())
        .max(a.origin - b.max())
        .max(Vec2::ZERO)
        .length()
}

/// The median of `values`.
pub(super) fn median(mut values: Vec<f32>) -> f32 {
    values.sort_by(f32::total_cmp);
    values[values.len() / 2]
}

/// A drawn line's body placement and curves.
pub(super) fn line(projector: &Projector, id: NodeId) -> (&Placed, &[Curve]) {
    let Some(UnitBody::Line(line)) = projector.units.get(&id).map(|u| &u.body) else {
        panic!("{id:?} is a drawn line");
    };
    (
        line.flows[0].placed.as_ref().expect("its body is placed"),
        &line.path,
    )
}

/// Every ink of every ring `node` draws.
pub(super) fn ring_inks(projector: &Projector, node: NodeId) -> Vec<Rect> {
    projector.nodes[&node]
        .units
        .iter()
        .filter_map(|u| match &projector.units[u].body {
            UnitBody::Ring(ring) => ring.flow.placed.as_ref(),
            _ => None,
        })
        .flat_map(inks)
        .collect()
}

/// The line the outermost ring `node` draws runs on.
fn ring_line(projector: &Projector, node: NodeId) -> Option<Outline> {
    projector.nodes[&node]
        .units
        .iter()
        .filter_map(|u| match &projector.units[u].body {
            UnitBody::Ring(ring) if !ring.inks.is_empty() => Some(ring),
            _ => None,
        })
        .max_by_key(|ring| ring.extent.map(|(_, place)| place))?
        .line
}

/// The box round `boxes`.
fn bounds(boxes: &[Rect]) -> Rect {
    boxes.iter().skip(1).fold(boxes[0], |a, b| a.union(b))
}

/// The angle between two directions, degrees.
fn degrees(a: Vec2, b: Vec2) -> f32 {
    a.angle_to(b).abs().to_degrees()
}

#[test]
fn test_projection_auto_side_is_the_one_the_ray_leaves_through() {
    // A box 400 wide and 40 tall about the origin. Toward (300, 60) the
    // right side's midpoint is the nearer, 117 off against the bottom's
    // 301, but the ray leaves through the bottom: 60 over a half height of
    // 20 is past 300 over a half width of 200.
    let wide = Rect::new(Vec2::new(-200.0, -20.0), Vec2::new(400.0, 40.0));
    assert_eq!(
        side_toward(wide, Anchor::Auto, Vec2::new(300.0, 60.0)),
        Anchor::Bottom
    );
    assert_eq!(
        side_toward(wide, Anchor::Auto, Vec2::new(300.0, 20.0)),
        Anchor::Right
    );
    assert_eq!(
        side_toward(wide, Anchor::Auto, Vec2::new(-300.0, -20.0)),
        Anchor::Left
    );
    assert_eq!(
        side_toward(wide, Anchor::Auto, Vec2::new(10.0, -21.0)),
        Anchor::Top
    );
    assert_eq!(
        side_toward(wide, Anchor::Left, Vec2::new(300.0, 60.0)),
        Anchor::Left,
        "a side named is kept"
    );
}

#[test]
fn test_projection_a_path_leaves_and_arrives_square_and_passes_its_points() {
    // From a right side at the origin to a left side 300 on and 60 down,
    // through a wave: up 30 a third of the way, down 30 two thirds.
    let (p0, p1) = (Vec2::ZERO, Vec2::new(300.0, 60.0));
    let via = [Vec2::new(0.0, -30.0), Vec2::new(0.0, 30.0)];
    let curves = path_through((p0, Vec2::X, 0.0), (p1, -Vec2::X, 0.0), &via, 1.0, Sides::Alike);
    assert_eq!(curves.len(), 3, "a cubic from each point to the next");
    assert!(
        degrees(curves[0].derivative(0.0), Vec2::X) < 0.01,
        "it leaves square to its side"
    );
    assert!(
        degrees(curves[2].derivative(1.0), Vec2::X) < 0.01,
        "it arrives square to its side"
    );
    for (k, v) in via.iter().enumerate() {
        let at = p0 + (p1 - p0) * ((k + 1) as f32 / 3.0) + *v;
        assert!(curves[k].point(1.0).distance(at) < 1e-3, "through point {k}");
        assert!(
            curves[k + 1].point(0.0).distance(at) < 1e-3,
            "point {k} starts the next curve"
        );
        let (into, out) = (curves[k].derivative(1.0), curves[k + 1].derivative(0.0));
        assert!(
            into.distance(out) < 1e-3 * into.length(),
            "no kink at point {k}: {into} into, {out} out"
        );
    }
    // With none, an S between two facing sides as deep as they are apart:
    // its handles reach 0.5523 of the 300 the far end lies on.
    let s = path_through((p0, Vec2::X, 0.0), (p1, -Vec2::X, 0.0), &[], 1.0, Sides::Alike);
    let Curve::Cubic(_, c1, c2, _) = s[0] else { panic!("one cubic") };
    assert!(
        (c1 - Vec2::new(165.69, 0.0)).length() < 0.01,
        "the start's handle: {c1}"
    );
    assert!(
        (c2 - Vec2::new(300.0 - 165.69, 60.0)).length() < 0.01,
        "the end's handle: {c2}"
    );
    // Each end runs straight for its own lead: 20 at the start, which a
    // fan holds out, and none at the end, which no other path shares.
    let led = path_through((p0, Vec2::X, 20.0), (p1, -Vec2::X, 0.0), &[], 1.0, Sides::Alike);
    assert_eq!(
        led.first(),
        Some(&Curve::Line(p0, Vec2::new(20.0, 0.0))),
        "the start's lead: {led:?}"
    );
    assert!(
        matches!(led.last(), Some(Curve::Cubic(.., end)) if *end == p1),
        "no lead at the end: {led:?}"
    );
}

/// Node 1 and its child node 2 beside it, each in a ring of dots, the
/// child's connector a line of dots.
fn two_frames() -> Projected {
    Projected::new(load_map(json!({"nodes": [
        node(1, None, with(dotted(160.0, 60.0), json!({"sections": [text_section("one")]}))),
        node(2, Some(1), with(dotted(160.0, 60.0), json!({
            "position": [420.0, 140.0],
            "sections": [text_section("two")],
            "connector": {"size": 14.0}
        }))),
    ]})))
}

#[test]
fn test_projection_a_connector_stops_at_its_frames_outermost_ink() {
    let mut p = two_frames();
    let (one, two) = (ident(&p.doc, 1), ident(&p.doc, 2));
    let connector = kid(&p.doc, two, DocKind::Connector);
    let (body, curves) = line(&p.projector, connector);
    let own = inks(body);
    assert!(
        own.len() >= 8,
        "precondition: a connector of some length, {} glyphs",
        own.len()
    );
    let between = median(own.windows(2).map(|w| gap(&w[0], &w[1])).collect());
    let pitch = median(
        own.windows(2)
            .map(|w| w[0].center().distance(w[1].center()))
            .collect(),
    );
    let frames = [ring_inks(&p.projector, one), ring_inks(&p.projector, two)];
    assert!(
        !frames[0].is_empty() && !frames[1].is_empty(),
        "precondition: both nodes draw their rings"
    );
    let reaches = [bounds(&frames[0]), bounds(&frames[1])];
    for (k, label, end_ink, at) in [(0, "start", own[0], 0.0), (1, "end", own[own.len() - 1], 1.0)] {
        let frame = &frames[k];
        // The ink gap to the frame, against the connector's own (rule 5).
        let near = frame
            .iter()
            .map(|f| gap(&end_ink, f))
            .fold(f32::INFINITY, f32::min);
        let ratio = near / between;
        assert!(
            (0.8..=1.2).contains(&ratio),
            "the {label} glyph is {near} from its frame's ink, ×{ratio} its own gap {between}"
        );
        // At the midpoint of the frame's side facing the other node, and
        // square to it (rule 1).
        let side = side_toward(reaches[k], Anchor::Auto, reaches[1 - k].center());
        let (mid, normal) = side_point(reaches[k], side);
        let across = Vec2::new(-normal.y, normal.x);
        let start = if at == 0.0 {
            curves[0].point(0.0)
        } else {
            curves[curves.len() - 1].point(1.0)
        };
        assert!(
            start.distance(mid) < 1e-2,
            "the path's {label} is its frame's side midpoint {mid}, not {start}"
        );
        let off = (end_ink.center() - mid).dot(across).abs();
        assert!(
            off <= 0.5 * pitch,
            "the {label} glyph is {off} off its side's midpoint, half a step is {}",
            0.5 * pitch
        );
        let curve = if at == 0.0 {
            curves[0]
        } else {
            curves[curves.len() - 1]
        };
        let travel = curve.derivative(at);
        let square = if at == 0.0 { normal } else { -normal };
        assert!(
            degrees(travel, square) <= 10.0,
            "the {label} runs {}° off its side's normal",
            degrees(travel, square)
        );
        // Nothing of the connector on the frame.
        for ink in &own {
            for f in frame {
                assert!(
                    gap(ink, f) > 0.0,
                    "a connector glyph {ink:?} touches its frame's ink {f:?}"
                );
            }
        }
    }
    p.check().unwrap();
}

/// Two nodes framed by a ring of `+` and `#` in African (#333), whose
/// outline of `#` is empty
/// ([`UNDRAWN`](crate::flow::tests::support::UNDRAWN)), which the test's
/// precondition reads from the rasterizer. Node 2 is node 1's child, below
/// it, joined by a connector from node 1's bottom side to node 2's top:
/// the sides a line-high box reaches furthest past a plus.
fn undrawn_frames() -> Projected {
    let ring = |w: f32, h: f32| {
        json!({
            "min_size": [w, h],
            "frame": {"inset": 4.0, "rings": [
                {"fit": "repeat", "size": 0.25, "font": "African", "spans": [{"text": "+#"}]}
            ]}
        })
    };
    Projected::new(load_map(json!({"nodes": [
        node(1, None, with(ring(160.0, 60.0), json!({"sections": [text_section("one")]}))),
        node(2, Some(1), with(ring(160.0, 60.0), json!({
            "position": [0.0, 260.0],
            "sections": [text_section("two")],
            "connector": {"size": 14.0}
        }))),
    ]})))
}

/// Each drawn and each undrawn ring glyph of `node`, on the canvas: a
/// drawn glyph's box the rasterizer's image of it, as the renderer asks
/// for it, at its pen — read here from the rasterizer, not through the
/// engine's own reading of it; an undrawn one's, what a glyph with no
/// outline was inked as before #333, its advance by its run's line height.
fn rasterized_ring(p: &mut Projected, node: NodeId) -> (Vec<Rect>, Vec<Rect>) {
    let fs = p.fonts.fonts();
    let (mut drawn, mut undrawn) = (Vec::new(), Vec::new());
    for u in &p.projector.nodes[&node].units {
        let UnitBody::Ring(ring) = &p.projector.units[u].body else {
            continue;
        };
        let Some(placed) = ring.flow.placed.as_ref() else {
            continue;
        };
        let run = &placed.run;
        let laid: Vec<_> = run.layout_glyphs().cloned().collect();
        for g in &placed.placed.glyphs {
            let (metrics, laid) = (&run.glyphs[g.glyph as usize], &laid[g.glyph as usize]);
            if metrics.blank {
                continue;
            }
            let pen = g.pos + Vec2::new(0.0, run.baseline());
            // At the glyph's own size: its image's box is compared with
            // the ink the projector keeps of it, laid at that size.
            match crate::flow::tests::support::raster_box(fs, laid, laid.font_size) {
                Some((min, max)) => drawn.push(Rect::new(pen + min, max - min)),
                _ => undrawn.push(Rect::new(g.pos, Vec2::new(metrics.advance, run.line_height))),
            }
        }
    }
    (drawn, undrawn)
}

/// The box round `node`'s drawn rings' inks, as the projector keeps it:
/// what its paths attach to (#296).
fn ring_reach(projector: &Projector, node: NodeId) -> Option<Rect> {
    projector.nodes[&node]
        .units
        .iter()
        .filter_map(|u| match &projector.units[u].body {
            UnitBody::Ring(ring) => ring.ink,
            _ => None,
        })
        .reduce(|a, b| a.union(&b))
}

/// A ring holding a glyph the rasterizer draws nothing for reaches
/// exactly as far as its drawn inks (#333): the box round each node's
/// ring inks, what its paths attach to, is the box round the images the
/// rasterizer draws of its glyphs, each edge within the pixel the image
/// rounds its ink out to; and the connector leaves and reaches the
/// midpoints of those boxes' facing sides.
///
/// Preconditions: each ring holds glyphs the rasterizer draws nothing
/// for, and their boxes — what such a glyph was inked as before #333 —
/// reach past the drawn ones by more than a pixel, so the reach they
/// would make is not the drawn inks'. Control: a glyph with no outline
/// inked as its box whatever it draws, the rule before #333, red: each
/// node's reach 6.6 past its drawn inks ("node 1's reach Rect { .. } is
/// its drawn inks' Rect { .. }, within a pixel: 6.625 off"); with that
/// assertion stepped past, the connector's start 6.6 below its drawn
/// inks' bottom midpoint.
#[test]
fn test_projection_a_ring_reaches_as_far_as_its_drawn_inks() {
    let mut p = undrawn_frames();
    let (one, two) = (ident(&p.doc, 1), ident(&p.doc, 2));
    let rasters = [rasterized_ring(&mut p, one), rasterized_ring(&mut p, two)];
    p.release();
    for (k, (drawn, undrawn)) in rasters.iter().enumerate() {
        let node = k + 1;
        assert!(
            !drawn.is_empty() && !undrawn.is_empty(),
            "precondition: node {node}'s ring draws some glyphs and not others ({} and {})",
            drawn.len(),
            undrawn.len()
        );
        let inked = bounds(drawn);
        let boxed = undrawn.iter().fold(inked, |a, b| a.union(b));
        let past = (inked.origin - boxed.origin)
            .max(boxed.max() - inked.max())
            .max_element();
        assert!(
            past > 2.0,
            "precondition: node {node}'s undrawn glyphs' boxes reach {past} past its drawn inks"
        );
        let reach = ring_reach(&p.projector, ident(&p.doc, node as u32))
            .unwrap_or_else(|| panic!("node {node} has a reach"));
        let off = (reach.origin - inked.origin)
            .abs()
            .max((reach.max() - inked.max()).abs())
            .max_element();
        assert!(
            off <= 1.0,
            "node {node}'s reach {reach:?} is its drawn inks' {inked:?}, within a pixel: {off} off"
        );
    }
    // The connector leaves and reaches the midpoints of its drawn inks'
    // facing sides (#296, rule 1).
    let connector = kid(&p.doc, two, DocKind::Connector);
    let (_, curves) = line(&p.projector, connector);
    let drawn = [bounds(&rasters[0].0), bounds(&rasters[1].0)];
    let ends = [curves[0].point(0.0), curves[curves.len() - 1].point(1.0)];
    for (k, label) in [(0, "start"), (1, "end")] {
        let side = side_toward(drawn[k], Anchor::Auto, drawn[1 - k].center());
        let (mid, _) = side_point(drawn[k], side);
        assert!(
            ends[k].distance(mid) <= 1.0,
            "the connector's {label} {} is its drawn inks' {side:?} midpoint {mid}, within a pixel",
            ends[k]
        );
    }
    p.check().unwrap();
}

/// [`Projector::ring_inks`] is each drawn glyph of a **text** ring as the
/// rasterizer draws it (V1-C8): one box a drawn glyph, in order, each edge
/// within the pixel its image rounds out to — and no blank's. A section
/// and a ring that is hidden have none.
///
/// Precondition: the letters' cells, advance by line height, stand more
/// than a pixel past their inks, so a box of the cell would not pass.
/// Control, seen red: the accessor answering each glyph's cell.
#[test]
fn test_projection_ring_inks_are_a_text_rings_drawn_letters() {
    let framed = |id: u32, visible: bool| {
        node(
            id,
            None,
            json!({
                "position": [400.0 * id as f32, 0.0],
                "min_size": [160.0, 60.0],
                "sections": [text_section("garden")],
                "frame": {"visible": visible, "rings": [{"size": 0.25, "spans": [{"text": "roses, thyme"}]}]}
            }),
        )
    };
    let mut p = Projected::new(load_map(json!({"nodes": [framed(1, true), framed(2, false)]})));
    let (shown, hidden) = (ident(&p.doc, 1), ident(&p.doc, 2));
    let (drawn, _) = rasterized_ring(&mut p, shown);
    p.release();
    let ring_of = |p: &Projected, node: NodeId| kid(&p.doc, kid(&p.doc, node, DocKind::Frame), DocKind::Ring);
    let ring = ring_of(&p, shown);
    let Some(UnitBody::Ring(state)) = p.projector.units.get(&ring).map(|u| &u.body) else {
        panic!("a ring");
    };
    let placed = state.flow.placed.as_ref().expect("the ring is placed");
    let line = placed.run.line_height;
    let inks = p.projector.ring_inks(ring);
    assert_eq!(
        inks.len(),
        11,
        "a box for each letter and the comma, none for the space"
    );
    assert_eq!(inks.len(), drawn.len(), "one a glyph the rasterizer draws");
    for (k, (ink, image)) in inks.iter().zip(&drawn).enumerate() {
        assert!(
            line - image.size.y > 2.0,
            "precondition: glyph {k}'s cell is {line} tall, its image {}",
            image.size.y
        );
        let off = (ink.origin - image.origin)
            .abs()
            .max((ink.max() - image.max()).abs())
            .max_element();
        assert!(
            off <= 1.0,
            "glyph {k}'s ink {ink:?} is its image's box {image:?}: {off} off"
        );
    }
    assert!(
        p.projector.ring_inks(ring_of(&p, hidden)).is_empty(),
        "a hidden frame's ring inks nothing"
    );
    let section = kid(&p.doc, shown, DocKind::Section);
    assert!(p.projector.ring_inks(section).is_empty(), "a section is no ring");
    p.check().unwrap();
}

/// A ring respaced moves its inks along its sides and keeps the box round
/// them: the connector whose end gap is measured to the nearest of them is
/// laid again all the same (the review of #326). Node 1 above node 2, so
/// the connector leaves 1's bottom side, along which the respacing slides
/// its dots. The ring is directional: its inks clear the outline where
/// they are set, where a plain `repeat` ring is pushed out by what its
/// inks want at their new places (ruling B52.2), and its box with it.
#[test]
fn test_projection_a_respaced_ring_lays_its_connector_again() {
    use crate::document::mutation::ops::{DocMutation, LayoutOp, RingOp};
    use crate::document::tests::writer_support::{request, single};
    let mut above = with(dotted(160.0, 60.0), json!({"sections": [text_section("one")]}));
    above["frame"]["rings"][0]["vertical"] = json!("·");
    let mut p = Projected::new(load_map(json!({"nodes": [
        node(1, None, above),
        node(2, Some(1), with(dotted(160.0, 60.0), json!({
            "position": [0.0, 240.0],
            "sections": [text_section("two")],
            "connector": {"size": 14.0}
        }))),
    ]})));
    let one = ident(&p.doc, 1);
    let ring = kid(&p.doc, kid(&p.doc, one, DocKind::Frame), DocKind::Ring);
    let box_of = |p: &Projected| match &p.projector.units[&ring].body {
        UnitBody::Ring(state) => (state.ink, state.inks.clone()),
        _ => panic!("a ring"),
    };
    let before = box_of(&p);
    let edit = single(
        DocKind::Ring,
        DocMutation::Ring(RingOp::Layout(LayoutOp::SetSpacing(Some(0.7)))),
    );
    p.apply(request(edit, vec![ring], "respace the ring")).unwrap();
    let after = box_of(&p);
    assert_eq!(
        before.0, after.0,
        "precondition: the box round the ring's inks stays"
    );
    assert_ne!(before.1, after.1, "precondition: the respacing moves the inks");
    p.check().unwrap();
}

/// A connector dropped with its node reads nothing after: its ends read
/// its nodes' reach, and a later change of the parent's ring — which
/// moves the reach — must not reach the connector that is gone. Before
/// its ends' reads were dropped with it, that change marked its
/// geometry after the phase it runs in, and the debug build panicked.
#[test]
fn test_projection_a_dropped_connector_reads_no_reach() {
    use crate::document::mutation::compose;
    use crate::document::mutation::ops::{DocMutation, SpanOp};
    use crate::document::tests::writer_support::{request, single};
    let mut p = two_frames();
    let (one, two) = (ident(&p.doc, 1), ident(&p.doc, 2));
    let steps = compose::delete(&p.doc, &[two]).unwrap();
    p.apply(crate::document::writer::EditRequest::new(
        steps,
        "delete the child",
    ))
    .unwrap();
    p.check().unwrap();
    let ring = kid(&p.doc, kid(&p.doc, one, DocKind::Frame), DocKind::Ring);
    let span = kid(&p.doc, ring, DocKind::Span);
    let edit = single(DocKind::Span, DocMutation::Span(SpanOp::SetText("✦".into())));
    p.apply(request(edit, vec![span], "another ring")).unwrap();
    p.check().unwrap();
}

#[test]
fn test_projection_a_straight_connector_is_one_segment_between_midpoints() {
    // Node 2 beside and below node 1, its connector straight: one segment
    // from node 1's side midpoint to node 2's, its glyphs on it.
    let mut p = Projected::new(load_map(json!({"nodes": [
        node(1, None, dotted(160.0, 60.0)),
        node(2, Some(1), with(dotted(160.0, 60.0), json!({
            "position": [420.0, 140.0],
            "connector": {"straight": true, "size": 14.0}
        }))),
    ]})));
    let connector = kid(&p.doc, ident(&p.doc, 2), DocKind::Connector);
    let (body, curves) = line(&p.projector, connector);
    let [Curve::Line(from, to)] = curves else {
        panic!("one straight segment: {curves:?}");
    };
    let (a, b) = (from.to_owned(), to.to_owned());
    let glyphs = inks(body);
    assert!(glyphs.len() > 3, "precondition: glyphs laid: {}", glyphs.len());
    let off = |q: Vec2| ((q - a).perp_dot(b - a) / (b - a).length()).abs();
    for g in &glyphs {
        assert!(
            off(g.center()) < 1e-2,
            "a glyph {} off the segment",
            off(g.center())
        );
    }
    p.check().unwrap();
}

/// Node 1 with children below it at `xs`, each a dotted connector.
fn fan_of(xs: &[f32]) -> Projected {
    fan_of_glyph(xs, 260.0, "")
}

/// [`fan_of`], the children's tops at `y` and each connector of
/// `content` where it is not empty.
fn fan_of_glyph(xs: &[f32], y: f32, content: &str) -> Projected {
    let mut nodes = vec![node(
        1,
        None,
        with(dotted(200.0, 60.0), json!({"position": [-100.0, -30.0]})),
    )];
    for (k, &x) in xs.iter().enumerate() {
        nodes.push(node(
            10 + k as u32,
            Some(1),
            with(
                dotted(120.0, 50.0),
                json!({"position": [x - 60.0, y], "connector": if content.is_empty() {
                    json!({"size": 14.0})
                } else {
                    json!({"size": 14.0, "content": content})
                }}),
            ),
        ));
    }
    Projected::new(load_map(json!({ "nodes": nodes })))
}

/// The connectors of node 1's children at `xs`, left to right: their
/// curves and first inks.
fn branches(p: &Projected, count: usize) -> Vec<(Vec<Curve>, Vec<Rect>)> {
    (0..count)
        .map(|k| {
            let connector = kid(&p.doc, ident(&p.doc, 10 + k as u32), DocKind::Connector);
            let (body, curves) = line(&p.projector, connector);
            (curves.to_vec(), inks(body))
        })
        .collect()
}

#[test]
fn test_projection_paths_that_share_a_side_leave_one_point_fanned() {
    // Two children below, one to each side: both leave the parent's
    // bottom midpoint, turned apart evenly, each toward its own child, by
    // as little as clears their first glyphs.
    let mut p = fan_of(&[-260.0, 260.0]);
    let pair = branches(&p, 2);
    let start = pair[0].0[0].point(0.0);
    assert!(
        start.distance(pair[1].0[0].point(0.0)) < 1e-3,
        "one point: {start} and {}",
        pair[1].0[0].point(0.0)
    );
    let turns: Vec<f32> = pair
        .iter()
        .map(|b| Vec2::Y.angle_to(b.0[0].derivative(0.0)).to_degrees())
        .collect();
    assert!(
        turns[0] > 1.0 && turns[1] < -1.0,
        "each turned toward its own child: {turns:?}"
    );
    assert!(
        (turns[0] + turns[1]).abs() < 0.01,
        "turned apart evenly: {turns:?}"
    );
    assert!(
        turns[0] <= SPLAY_CAP.to_degrees() + 0.01,
        "within the cap: {turns:?}"
    );
    let own = median(pair[0].1.windows(2).map(|w| gap(&w[0], &w[1])).collect());
    let first = gap(&pair[0].1[0], &pair[1].1[0]);
    assert!(
        first >= 0.8 * own,
        "their first glyphs {first} apart, their own gap {own}"
    );
    p.check().unwrap();
    // One child alone, well ahead, leaves along the normal and arrives so.
    // One on a slant of some 60° leans toward its way at both ends, as it
    // would with siblings beside it (#450). Control: a lone path given no
    // lean, red.
    for (x, least, most) in [(100.0, 0.0, 0.01), (400.0, 20.0, SPLAY_CAP.to_degrees())] {
        let mut lone = fan_of(&[x]);
        let one = &branches(&lone, 1)[0].0;
        for along in [one[0].derivative(0.0), one[one.len() - 1].derivative(1.0)] {
            // To the right of straight down is a turn to the left.
            let turn = -Vec2::Y.angle_to(along).to_degrees();
            assert!(
                (least - 0.01..=most).contains(&turn),
                "alone at {x}, turned {turn}°"
            );
        }
        lone.check().unwrap();
    }
    // Seven children whose ways lie ahead turn no further than the cap, the
    // outermost to it. Nearer, the outermost lean past it toward theirs
    // (#450).
    let xs = [-480.0, -320.0, -160.0, 0.0, 160.0, 320.0, 480.0];
    for (y, leans) in [(900.0, false), (260.0, true)] {
        let mut wide = fan_of_glyph(&xs, y, "");
        let seven = branches(&wide, 7);
        let most = seven
            .iter()
            .map(|b| degrees(Vec2::Y, b.0[0].derivative(0.0)))
            .fold(0.0_f32, f32::max);
        let past = most - SPLAY_CAP.to_degrees();
        assert!(
            if leans { past > 1.0 } else { past.abs() < 0.01 },
            "seven children {y} below, the outermost turned {most}°"
        );
        // The turn alone no longer clears their first glyphs: each path is
        // held straight on past the point until they clear. Along the whole
        // of each path, no glyph comes nearer another's than their own gap
        // allows.
        clear_along(&seven, "seven children in a row");
        wide.check().unwrap();
    }
}

#[test]
fn test_projection_a_held_fan_clears_its_neighbors_across_the_slope() {
    // Thirteen children in a row, as testament's Joktan's: the fan at its
    // cap, each two neighbors 6.7° apart, so each path is held straight on
    // past the point. Turned that far from the normal, two neighbors' first
    // glyphs stand side by side across a slope, where an upright box
    // reaches as far as its diagonal: they clear each other only held out
    // as far as the turn between them is reckoned for.
    let xs: Vec<f32> = (-6..=6).map(|k| k as f32 * 130.0).collect();
    let mut row = fan_of_glyph(&xs, 900.0, "■");
    let thirteen = branches(&row, 13);
    let most = thirteen
        .iter()
        .map(|b| degrees(Vec2::Y, b.0[0].derivative(0.0)))
        .fold(0.0_f32, f32::max);
    assert!(
        (most - SPLAY_CAP.to_degrees()).abs() < 0.01,
        "precondition: the outermost at the cap: {most}°"
    );
    let connector = kid(&row.doc, ident(&row.doc, 10), DocKind::Connector);
    let Some(UnitBody::Line(first)) = row.projector.units.get(&connector).map(|u| &u.body) else {
        panic!("the first branch is a drawn line");
    };
    let (hold, lead) = (first.fans[0].hold, first.attach[0].map_or(0.0, |a| a.lead));
    assert!(hold > 0.0, "precondition: a fan at the cap is held out: {hold}");
    let point = thirteen[0].0[0].point(0.0);
    let near = |b: &(Vec<Curve>, Vec<Rect>)| -> Vec<Rect> {
        b.1.iter()
            .filter(|r| r.center().distance(point) <= hold + lead)
            .copied()
            .collect()
    };
    let own = median(
        thirteen
            .iter()
            .flat_map(|b| b.1.windows(2).map(|w| gap(&w[0], &w[1])))
            .collect(),
    );
    for k in 0..12 {
        let (a, b) = (near(&thirteen[k]), near(&thirteen[k + 1]));
        let nearest = a
            .iter()
            .flat_map(|x| b.iter().map(move |y| gap(x, y)))
            .fold(f32::INFINITY, f32::min);
        assert!(
            !a.is_empty() && !b.is_empty() && nearest >= 0.8 * own,
            "branches {k} and {} have glyphs {nearest} apart near the point, their own gap {own}",
            k + 1
        );
    }
    clear_along(&thirteen, "thirteen children in a row");
    row.check().unwrap();
}

/// Node 1 with seven children 230 below it at ±480, ±320, ±160 and 0,
/// those in `straight` with straight connectors: a capped fan with paths
/// that do not turn.
fn seven_with_straight(straight: &[usize]) -> Projected {
    let xs = [-480.0_f32, -320.0, -160.0, 0.0, 160.0, 320.0, 480.0];
    let mut nodes = vec![node(
        1,
        None,
        with(dotted(200.0, 60.0), json!({"position": [-100.0, -30.0]})),
    )];
    for (k, &x) in xs.iter().enumerate() {
        let connector = if straight.contains(&k) {
            json!({"size": 14.0, "straight": true})
        } else {
            json!({"size": 14.0})
        };
        nodes.push(node(
            10 + k as u32,
            Some(1),
            with(
                dotted(120.0, 50.0),
                json!({"position": [x - 60.0, 260.0], "connector": connector}),
            ),
        ));
    }
    Projected::new(load_map(json!({ "nodes": nodes })))
}

#[test]
fn test_projection_a_straight_path_in_a_fan_is_fanned_round() {
    // Seven children at the cap, each in turn the one whose connector is
    // straight: its segment leaves in the direction it points, which no
    // fan turns, so the others are ordered and turned round that
    // direction and held out as any capped fan's are. No glyph of one
    // comes nearer another's than their own gap allows, along the whole
    // of every path. The failing inputs are a straight path given a slot
    // of the even fan it does not take, its neighbors turned for that
    // slot running through its glyphs, and a hold reckoned for the fan's
    // step alone, which two straight neighbors nearer than it outrun.
    // Then two neighbors straight, nearer each other than the fan's
    // step: held out as far as those two need.
    let singles = (0..7).map(|k| vec![k]);
    for straight in singles.chain([vec![0, 1], vec![5, 6], vec![2, 3]]) {
        let mut p = seven_with_straight(&straight);
        let seven = branches(&p, 7);
        for &k in &straight {
            let [Curve::Line(..)] = seven[k].0[..] else {
                panic!("precondition: child {k}'s connector is one segment");
            };
        }
        clear_along(&seven, &format!("children {straight:?} straight"));
        p.check().unwrap();
    }
}

/// Node 1 with a child at each of `children`: its center, and whether its
/// connector is straight.
fn children_at(children: &[(Vec2, bool)]) -> Projected {
    let mut nodes = vec![node(
        1,
        None,
        with(dotted(200.0, 60.0), json!({"position": [-100.0, -30.0]})),
    )];
    for (k, &(center, straight)) in children.iter().enumerate() {
        nodes.push(node(
            10 + k as u32,
            Some(1),
            with(
                dotted(120.0, 50.0),
                json!({"position": [center.x - 60.0, center.y - 25.0],
                       "connector": {"size": 14.0, "straight": straight}}),
            ),
        ));
    }
    Projected::new(load_map(json!({ "nodes": nodes })))
}

/// Child `k`'s connector's hold at node 1, its inks, and its chord.
fn held_branch(p: &Projected, k: u32) -> (f32, Vec<Rect>, f32) {
    let connector = kid(&p.doc, ident(&p.doc, 10 + k), DocKind::Connector);
    let Some(UnitBody::Line(state)) = p.projector.units.get(&connector).map(|u| &u.body) else {
        panic!("child {k}'s connector is a drawn line");
    };
    let (body, curves) = line(&p.projector, connector);
    let chord = curves[0].point(0.0).distance(curves[curves.len() - 1].point(1.0));
    (state.fans[0].hold, inks(body), chord)
}

#[test]
fn test_projection_two_straight_paths_near_each_other_hold_only_themselves() {
    // Child 10's curved connector leaves node 1's bottom far to the left;
    // children 11 and 12 have straight connectors, 12's moved toward 11's
    // direction until the two leave as one. Only the two straight paths
    // are held out the further for it, each no further than a quarter of
    // its chord, as far as it can carry, and the more continuously the
    // nearer they come: child 10 keeps its hold and its glyphs at every
    // step. Then a curved child 13 sorted between the two straight ones,
    // whose room closes as they meet: it is held out as its own room
    // needs, never past a quarter of its chord, and keeps its glyphs, as
    // does child 10. The failing inputs are one hold for
    // the whole side, the nearest pair's (child 10 drawn with no glyph from
    // x = 130), and a pair's hold not capped (none from x = 125); and the
    // fan's step narrowed for the whole side to fit the path between.
    let alone = held_branch(&children_at(&[(Vec2::new(-400.0, 300.0), false)]), 0);
    let mut first: Option<f32> = None;
    let mut last_pair = 0.0_f32;
    for x in [160.0, 140.0, 130.0, 125.0, 123.0, 122.0, 121.5, 121.0] {
        let mut p = children_at(&[
            (Vec2::new(-400.0, 300.0), false),
            (Vec2::new(40.0, 300.0), true),
            (Vec2::new(x, 800.0), true),
        ]);
        let (hold, glyphs, _) = held_branch(&p, 0);
        assert!(
            glyphs.len() * 2 >= alone.1.len(),
            "x = {x}: child 10 lays {} glyphs, against {} alone",
            glyphs.len(),
            alone.1.len()
        );
        let first = *first.get_or_insert(hold);
        assert!(
            hold <= 1.1 * first,
            "x = {x}: child 10's hold {hold}, against {first} with the pair apart"
        );
        for k in [1, 2] {
            let (pair_hold, pair_glyphs, chord) = held_branch(&p, k);
            assert!(
                pair_hold <= 0.25 * chord + 1e-3 && !pair_glyphs.is_empty(),
                "x = {x}: child {} held {pair_hold} out of a chord {chord}, {} glyphs",
                10 + k,
                pair_glyphs.len()
            );
            if k == 2 {
                assert!(
                    pair_hold + 1e-3 >= last_pair.min(0.25 * chord),
                    "x = {x}: the hold falls as the two meet, short of its cap: {pair_hold} after {last_pair}"
                );
                last_pair = pair_hold;
            }
        }
        p.check().unwrap();
    }
    // A curved path between the two straight ones: its child far out
    // along the direction halfway between theirs, so that it sorts between.
    let between = |x: f32| {
        let (a, b) = (Vec2::new(40.0, 245.0), Vec2::new(x, 745.0));
        let halfway = (a.normalize() + b.normalize()).normalize();
        Vec2::new(0.0, 30.0) + halfway * 1500.0 + Vec2::new(0.0, 25.0)
    };
    for x in [200.0, 160.0, 140.0, 130.0, 125.0, 122.0] {
        let mut p = children_at(&[
            (Vec2::new(-400.0, 300.0), false),
            (Vec2::new(40.0, 300.0), true),
            (Vec2::new(x, 800.0), true),
            (between(x), false),
        ]);
        let (hold, glyphs, chord) = held_branch(&p, 0);
        assert!(
            glyphs.len() * 2 >= alone.1.len() && hold <= 0.1 * chord,
            "x = {x}, a path between: child 10 held {hold}, {} glyphs",
            glyphs.len()
        );
        let (between_hold, between_glyphs, chord) = held_branch(&p, 3);
        assert!(
            between_hold <= 0.25 * chord + 1e-3 && !between_glyphs.is_empty(),
            "x = {x}: child 13 held {between_hold} out of a chord {chord}, {} glyphs",
            between_glyphs.len()
        );
        p.check().unwrap();
    }
}

/// The least distance between a glyph of one of `branches` and a glyph
/// of another, against the median gap between a branch's own glyphs: no
/// two branches of one junction nearer than 0.8 of it, anywhere along
/// them (#296, rule 4, as ruled on #326).
fn clear_along(branches: &[(Vec<Curve>, Vec<Rect>)], what: &str) {
    let own = median(
        branches
            .iter()
            .flat_map(|b| b.1.windows(2).map(|w| gap(&w[0], &w[1])))
            .collect(),
    );
    for (i, a) in branches.iter().enumerate() {
        for (j, b) in branches.iter().enumerate().skip(i + 1) {
            let (nearest, at) =
                a.1.iter()
                    .flat_map(|x| b.1.iter().map(move |y| (gap(x, y), x.center())))
                    .fold((f32::INFINITY, Vec2::ZERO), |m, g| if g.0 < m.0 { g } else { m });
            assert!(
                nearest >= 0.8 * own,
                "{what}: branches {i} and {j} have glyphs {nearest} apart at {at}, their own gap {own}"
            );
        }
    }
}

/// Node 1, 240 by 60, and three children 240 by 60 in a row far to its
/// right and 200 below it, one behind another along the way to them:
/// `stress_long_edges`' rows, where the paths to the further children
/// pass the nearer ones' ends.
fn far_row() -> Projected {
    let mut nodes = vec![node(1, None, dotted(240.0, 60.0))];
    for (k, x) in [5440.0, 5760.0, 6080.0].into_iter().enumerate() {
        nodes.push(node(
            10 + k as u32,
            Some(1),
            with(
                dotted(240.0, 60.0),
                json!({"position": [x, 200.0], "connector": {"size": 14.0}}),
            ),
        ));
    }
    Projected::new(load_map(json!({ "nodes": nodes })))
}

#[test]
fn test_projection_the_paths_of_a_junction_keep_clear_along_their_length() {
    // Three paths leave node 1's right side for three children in a row
    // along their way. Leaving and arriving square, their long curves
    // would run on top of one another into the nearer children's ends;
    // each turns toward its child sooner, and keeps clear of the others.
    let mut p = far_row();
    let three = branches(&p, 3);
    clear_along(&three, "a row along the way");
    p.check().unwrap();
}

#[test]
fn test_projection_a_moved_branch_turns_its_neighbors() {
    use crate::document::mutation::ops::{DocMutation, NodeOp};
    use crate::document::tests::writer_support::{request, single};
    // A child moved from the right of its sibling to its left swaps their
    // turns: the sibling, which nothing touched, is laid again.
    let mut p = fan_of(&[-260.0, 260.0]);
    let before = branches(&p, 2)[0].0[0].derivative(0.0);
    let moved = ident(&p.doc, 11);
    let to = Vec2::new(-600.0, 260.0);
    let mutation = single(DocKind::Node, DocMutation::Node(NodeOp::SetPosition(to)));
    p.apply(request(mutation, vec![moved], "move a child across its sibling"))
        .unwrap();
    let after = branches(&p, 2)[0].0[0].derivative(0.0);
    assert!(
        degrees(before, after) > 1.0,
        "the untouched sibling turned: {before} then {after}"
    );
    p.check().unwrap();
}

/// Every point of [`Samples::along`].
fn sample(curves: &[Curve], step: f32, skip: f32) -> Vec<Vec2> {
    let taken = Samples::along(curves, step, skip);
    taken.points(0..taken.len()).collect()
}

/// Every point of a lane's fixed samples.
fn fixed_points(lane: &Lane) -> Vec<Vec2> {
    let fixed = crate::projection::geometry::fixed_samples(lane);
    fixed.points(0..fixed.len()).collect()
}

/// [`NearGrid::near_lanes`] of a grid filled with `samples`.
fn near_lanes(
    samples: &[Vec<Vec2>],
    widths: &[f32],
    fresh: &[bool],
    before: &[Option<usize>],
) -> Vec<Option<usize>> {
    let mut grid = NearGrid::new(widths);
    for (k, points) in samples.iter().enumerate() {
        grid.insert(k, points);
    }
    grid.near_lanes(samples, fresh, before)
}

/// The pairs of `samples`, each `(lower, higher)`, nearer than
/// [`CLEARANCE`] times the wider of their `widths`, each pair measured
/// point by point: what [`NearGrid::near_lanes`] answers from one grid, for each
/// lane one of them.
fn near_pairwise(samples: &[Vec<Vec2>], widths: &[f32]) -> rustc_hash::FxHashSet<(usize, usize)> {
    let mut pairs = rustc_hash::FxHashSet::default();
    for k in 0..samples.len() {
        for j in k + 1..samples.len() {
            let need = CLEARANCE * widths[k].max(widths[j]);
            let close = samples[k]
                .iter()
                .any(|p| samples[j].iter().any(|q| q.distance(*p) < need));
            if close {
                pairs.insert((k, j));
            }
        }
    }
    pairs
}

/// Of each of `lanes` lanes, one it is near in `pairs`: the first after
/// it, round again to the first.
fn one_near(pairs: &rustc_hash::FxHashSet<(usize, usize)>, lanes: usize) -> Vec<Option<usize>> {
    (0..lanes)
        .map(|k| {
            (1..lanes)
                .map(|by| (k + by) % lanes)
                .find(|&j| pairs.contains(&(k.min(j), k.max(j))))
        })
        .collect()
}

/// `got`, a lane near each lane or none, against `pairs`, every near
/// pair: a lane is given one exactly where it is in a pair, and one it is
/// near.
fn assert_near(got: &[Option<usize>], pairs: &rustc_hash::FxHashSet<(usize, usize)>, what: &str) {
    for (k, near) in got.iter().enumerate() {
        let right = match *near {
            Some(j) => pairs.contains(&(k.min(j), k.max(j))),
            None => pairs.iter().all(|&(a, b)| a != k && b != k),
        };
        assert!(
            right,
            "lane {k} is given {near:?}, the near pairs are {pairs:?}: {what}"
        );
    }
}

/// A small deterministic source of numbers in `0..100`.
fn scatter(mut seed: u32) -> impl FnMut() -> f32 {
    move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed % 10_000) as f32 / 100.0
    }
}

#[test]
fn test_projection_near_lanes_finds_a_lane_near_each_as_measured_point_by_point() {
    // Lanes of scattered points and of differing widths, some crowded and
    // some apart, some of them fresh: one grid of their points, and what
    // was found of two lanes not fresh carried from before, give a lane
    // near each exactly where measuring each pair point by point finds
    // one. The failing inputs are a grid as wide as one lane's own
    // distance, which misses a pair held apart by the wider of the two, a
    // pair of a fresh lane carried rather than measured, a lane whose one
    // near lane moved off left without its next, and a lane clear before
    // that a fresh one came to left clear.
    let mut next = scatter(0x9e37_79b9);
    let (mut some_near, mut some_clear, mut some_carried) = (0, 0, 0);
    let (mut some_lost, mut some_met) = (0, 0);
    for _ in 0..300 {
        let lanes = 2 + (next() as usize) % 7;
        let samples: Vec<Vec<Vec2>> = (0..lanes)
            .map(|_| {
                (0..(1 + next() as usize % 12))
                    .map(|_| Vec2::new(next(), next()))
                    .collect()
            })
            .collect();
        let widths: Vec<f32> = (0..lanes).map(|_| 0.5 + next() * 0.08).collect();
        let want = near_pairwise(&samples, &widths);
        let all = vec![true; lanes];
        assert_near(
            &near_lanes(&samples, &widths, &all, &vec![None; lanes]),
            &want,
            &format!("every lane fresh: lanes {samples:?}, widths {widths:?}"),
        );
        // Some lanes moved since `before` was measured, at their old
        // places: what is carried is only what they could not change.
        let fresh: Vec<bool> = (0..lanes).map(|_| next() < 50.0).collect();
        let moved: Vec<Vec<Vec2>> = samples
            .iter()
            .zip(&fresh)
            .map(|(points, &f)| {
                if f {
                    points
                        .iter()
                        .map(|p| *p + Vec2::new(next() - 50.0, 0.0))
                        .collect()
                } else {
                    points.clone()
                }
            })
            .collect();
        let before = one_near(&near_pairwise(&moved, &widths), lanes);
        let now = one_near(&want, lanes);
        for k in (0..lanes).filter(|&k| !fresh[k]) {
            some_carried += usize::from(before[k].is_some_and(|j| !fresh[j]));
            some_lost += usize::from(before[k].is_some_and(|j| fresh[j]) && now[k].is_some());
            some_met += usize::from(before[k].is_none() && now[k].is_some());
        }
        assert_near(
            &near_lanes(&samples, &widths, &fresh, &before),
            &want,
            &format!("fresh {fresh:?}: lanes {samples:?}, widths {widths:?}"),
        );
        some_near += now.iter().flatten().count();
        some_clear += lanes - now.iter().flatten().count();
    }
    assert!(
        [some_near, some_clear, some_carried, some_lost, some_met]
            .iter()
            .all(|&n| n > 0),
        "precondition: lanes near ({some_near}), clear ({some_clear}), carried ({some_carried}), \
         without the lane they were near ({some_lost}) and newly met ({some_met})"
    );
}

#[test]
fn test_projection_nearby_answers_a_part_at_a_time_as_from_one_grid() {
    // Short lanes scattered over some forty cells each way, of one to three
    // curves, thin and wide: with every lane fresh, the plane gone through
    // in parts of at most 60 samples gives each the very lane that one grid
    // of them all gives it; with some moved since, and what was
    // found of the others carried, a lane near it exactly where measuring
    // each pair point by point finds one. A third of them each lie at the
    // origin, and 10⁷ and 9·10⁸ out, where points are rounded to a whole
    // unit and to 64. The failing inputs, each run and seen red, are the
    // parts gridded with no cell round them, the first lane near taken from
    // whichever part is read first, and a curve's bend, or its points'
    // rounding, left out of where a stretch of it may lie.
    let mut next = scatter(0x2545_f491);
    let (mut some_near, mut some_clear, mut some_carried, mut parted) = (0, 0, 0, 0);
    for case in 0..300 {
        let count = 2 + next() as usize % 8;
        let widths: Vec<f32> = (0..count).map(|_| 1.0 + next() * 0.03).collect();
        let out = Vec2::new([0.0, 1e7, 9e8][case % 3], 0.0);
        let lay = |next: &mut dyn FnMut() -> f32, width: f32| {
            let mut from = out + Vec2::new(next() * 3.0 - 150.0, next() * 3.0 - 150.0);
            let round = from;
            let of = 1 + next() as usize % 3;
            let mut at = || round + Vec2::new(next() - 50.0, next() - 50.0);
            let mut curves = Vec::new();
            for of in 0..of {
                let to = at();
                curves.push(match of {
                    0 => Curve::Cubic(from, at(), at(), to),
                    1 => Curve::Quadratic(from, at(), to),
                    _ => Curve::Line(from, to),
                });
                from = to;
            }
            Samples::along(&curves, 0.25 * width, width)
        };
        let lanes: Vec<Samples> = widths.iter().map(|&w| lay(&mut next, w)).collect();
        let points = |lanes: &[Samples]| -> Vec<Vec<Vec2>> {
            (lanes.iter())
                .map(|of| of.points(0..of.len()).collect())
                .collect()
        };
        let near = |held: usize, fresh: &[bool], before: &[Option<usize>]| {
            Nearby::new(&widths, Vec::new(), lanes.clone(), held).lanes(fresh, before)
        };
        let (all, none) = (vec![true; count], vec![None; count]);
        parted += usize::from(lanes.iter().map(Samples::len).sum::<usize>() > 60);
        let got = near(60, &all, &none);
        assert_eq!(
            got,
            near(usize::MAX, &all, &none),
            "case {case}: {lanes:?}, widths {widths:?}"
        );
        let want = near_pairwise(&points(&lanes), &widths);
        assert_near(&got, &want, &format!("case {case}: {lanes:?}, widths {widths:?}"));

        let fresh: Vec<bool> = (0..count).map(|_| next() < 40.0).collect();
        let moved: Vec<Samples> = (lanes.iter().zip(&widths).zip(&fresh))
            .map(|((lane, &w), &f)| if f { lay(&mut next, w) } else { lane.clone() })
            .collect();
        let before = one_near(&near_pairwise(&points(&moved), &widths), count);
        let got = near(60, &fresh, &before);
        assert_near(
            &got,
            &want,
            &format!("case {case}, fresh {fresh:?}: {lanes:?}, widths {widths:?}"),
        );
        some_near += got.iter().flatten().count();
        some_clear += count - got.iter().flatten().count();
        some_carried += (0..count)
            .filter(|&k| !fresh[k] && before[k].is_some_and(|j| !fresh[j]))
            .count();
    }
    assert!(
        [some_near, some_clear, some_carried].iter().all(|&n| n > 20) && parted > 100,
        "precondition: lanes near ({some_near}), clear ({some_clear}) and carried ({some_carried}), \
         and maps read in parts ({parted})"
    );
}

#[test]
fn test_projection_untangle_holds_no_more_however_long_its_lanes_are() {
    // A hundred paths fanned from one point to a row 5,000 and 60,000 long:
    // the samples along them grow with their length, to many times what a
    // junction may hold, and what it holds does not pass that and a few
    // stretches of each path. Nor are they taken many times over for that:
    // a round takes them at most one and a half times, the cells round each
    // part twice. The failing inputs, each run and seen red, are every
    // lane's samples held at once, however many they are, and each part
    // read with forty cells round it, not two.
    for (wide, times) in [(5_000.0, 4), (60_000.0, 40)] {
        let lanes = fanned_lanes(100, wide, 40.0);
        let all = all_samples(&lanes);
        for counter in [&UNTANGLE_HELD, &UNTANGLE_SAMPLED, &UNTANGLE_GRIDS] {
            counter.set(0);
        }
        untangle(&lanes, false);
        let (most, sampled, rounds) = (UNTANGLE_HELD.get(), UNTANGLE_SAMPLED.get(), UNTANGLE_GRIDS.get());
        assert!(
            all > times * HELD_SAMPLES && sampled > all,
            "precondition: {wide} wide: {all} samples, {sampled} taken"
        );
        assert!(
            most <= HELD_SAMPLES + 16 * lanes.len(),
            "{wide} wide: {most} samples and stretches held at once, of {all}"
        );
        assert!(
            2 * sampled <= 3 * rounds * all,
            "{wide} wide: {sampled} samples taken in {rounds} rounds, of {all}"
        );
    }
}

#[test]
fn test_projection_untangle_takes_no_more_however_far_out_its_lanes_lie() {
    // The same hundred paths, moved out as far as a map may lie, where points
    // are rounded to 64 units: a round takes each sample, or reads it to tell
    // which part it lies in, six times at most, as the parts are halved a few
    // times and each reads a sample once. The failing input, run and seen
    // red, is a stretch of samples kept in every part its rounding may reach
    // and not read: 143 times at the second of these.
    let far = crate::document::bounds::MAX_CANVAS_COORD;
    for out in [
        Vec2::X * 3e7,
        Vec2::splat(0.2 * far),
        Vec2::X * far,
        Vec2::splat(-far),
    ] {
        let mut lanes = fanned_lanes(100, 5_000.0, 40.0);
        for lane in &mut lanes {
            lane.start.0 += out;
            lane.end.0 += out;
        }
        let all = all_samples(&lanes);
        for counter in [&UNTANGLE_SAMPLED, &UNTANGLE_GRIDS] {
            counter.set(0);
        }
        untangle(&lanes, false);
        let (sampled, rounds) = (UNTANGLE_SAMPLED.get(), UNTANGLE_GRIDS.get());
        assert!(all > 3 * HELD_SAMPLES, "precondition: {out}: {all} samples");
        assert!(
            sampled <= 6 * rounds * all,
            "{out}: {sampled} samples taken in {rounds} rounds, of {all}"
        );
    }
}

/// [`untangle`] as it reads, each round measuring every pair of lanes
/// afresh: what the rounds that measure only the halved lanes again
/// answer.
fn untangle_afresh(lanes: &[Lane]) -> Vec<f32> {
    let mut handles = vec![1.0_f32; lanes.len()];
    if lanes.len() < 2 {
        return handles;
    }
    let widths: Vec<f32> = lanes.iter().map(|lane| lane.width).collect();
    let mut best = (usize::MAX, handles.clone());
    for _ in 0..UNTANGLE_ROUNDS {
        let samples: Vec<Vec<Vec2>> = lanes
            .iter()
            .zip(&handles)
            .map(|(lane, &h)| {
                let curves = if lane.straight {
                    vec![Curve::Line(lane.start.0, lane.end.0)]
                } else {
                    path_through(lane.start, lane.end, &lane.via, h, lane.sides)
                };
                sample(&curves, 0.25 * lane.width, CLEARANCE * lane.hold.max(lane.width))
            })
            .collect();
        let mut near = vec![false; lanes.len()];
        for (k, j) in near_pairwise(&samples, &widths) {
            near[k] = true;
            near[j] = true;
        }
        let count = near.iter().filter(|&&n| n).count();
        if count < best.0 {
            best = (count, handles.clone());
        }
        if count == 0 {
            break;
        }
        for (k, h) in handles.iter_mut().enumerate() {
            if near[k] && !lanes[k].straight {
                *h = (*h * 0.5).max(1.0 / 4096.0);
            }
        }
    }
    best.1
}

/// `count` paths from one point down to a row `wide` across, `straight`
/// as the flag says: the lanes of a junction.
fn row_lanes(count: usize, wide: f32, straight: impl Fn(usize) -> bool) -> Vec<Lane> {
    (0..count)
        .map(|k| Lane {
            start: (Vec2::ZERO, Vec2::Y, 4.0),
            hold: 0.0,
            sides: Sides::Facing(Vec2::Y, [0.0; 2], 0.0),
            end: (
                Vec2::new(k as f32 * wide / count as f32 - 0.5 * wide, 400.0),
                -Vec2::Y,
                4.0,
            ),
            via: Vec::new(),
            width: 3.0,
            straight: straight(k),
            band: None,
            nest: false,
            keeps: 0.0,
        })
        .collect()
}

#[test]
fn test_projection_untangle_answers_as_measuring_every_pair_each_round() {
    // Rows narrow and wide, some paths straight, two lying on one line
    // from the junction so that they never clear: measuring again only
    // the lanes a round halved finds the handles that measuring every
    // pair afresh each round finds.
    for (count, wide) in [(3, 30.0), (7, 60.0), (12, 300.0), (20, 120.0)] {
        let mut lanes = row_lanes(count, wide, |k| k % 5 == 3);
        lanes[1].end.0 = lanes[0].end.0 * 0.5;
        assert_eq!(
            untangle(&lanes, false),
            untangle_afresh(&lanes),
            "{count} paths {wide} wide"
        );
    }
    // Junctions drawn at random, some paths straight and some through a
    // point, crowded enough that rounds run: among them pairs of straight
    // paths too near each other, carried from round to round since
    // neither is ever halved, and paths halved together, one passing
    // where the other was the round before. The failing inputs are a
    // carried pair dropped, and a halved path's old points left in the
    // grid, each found near a curve that is no longer there.
    let mut next = scatter(2 * 7919);
    let (mut carried, mut rounds) = (0, 0);
    for case in 0..200 {
        let count = 2 + (next() as usize) % 6;
        let lanes: Vec<Lane> = (0..count)
            .map(|_| {
                let end = Vec2::new((next() - 50.0) * 4.0, 20.0 + next() * 3.0);
                let leaves = Vec2::from_angle((next() - 50.0) * 0.012).rotate(Vec2::Y);
                Lane {
                    start: (Vec2::ZERO, leaves, 4.0),
                    hold: 0.0,
                    sides: Sides::Facing(Vec2::Y, [0.0; 2], 0.0),
                    end: (end, -Vec2::Y, 4.0),
                    via: if next() < 80.0 {
                        vec![Vec2::new((next() - 50.0) * 2.0, next() - 50.0)]
                    } else {
                        Vec::new()
                    },
                    width: 3.0,
                    straight: next() < 15.0,
                    band: None,
                    nest: false,
                    keeps: 0.0,
                }
            })
            .collect();
        UNTANGLE_GRIDS.with(|c| c.set(0));
        let got = untangle(&lanes, false);
        rounds += UNTANGLE_GRIDS.with(std::cell::Cell::get);
        // Two straight lanes too near each other: a pair carried.
        let straight: Vec<Vec<Vec2>> = lanes
            .iter()
            .filter(|lane| lane.straight)
            .map(|lane| {
                let line = [Curve::Line(lane.start.0, lane.end.0)];
                sample(&line, 0.25 * lane.width, CLEARANCE * lane.hold.max(lane.width))
            })
            .collect();
        let widths = vec![3.0; straight.len()];
        carried += usize::from(!near_pairwise(&straight, &widths).is_empty());
        assert_eq!(got, untangle_afresh(&lanes), "case {case}: {lanes:?}");
        let by_parts = untangle_holding(&lanes, false, 100);
        assert_eq!(by_parts, got, "case {case}, a part at a time: {lanes:?}");
    }
    assert!(
        carried > 0 && rounds > 400,
        "precondition: straight pairs too near ({carried}) and rounds after the first ({rounds} in all)"
    );
}

/// How many samples the first round of [`untangle`] has of `lanes`.
fn all_samples(lanes: &[Lane]) -> usize {
    (lanes.iter())
        .map(|lane| {
            let curves = path_through(lane.start, lane.end, &lane.via, 1.0, lane.sides);
            Samples::along(&curves, 0.25 * lane.width, CLEARANCE * lane.hold).len()
        })
        .sum()
}

/// `count` paths fanned out of one point, held out `hold`, to a row
/// `wide` across and 600 below: the lanes of a junction at its cap.
fn fanned_lanes(count: usize, wide: f32, hold: f32) -> Vec<Lane> {
    (0..count)
        .map(|k| {
            let turn = (k as f32 / (count - 1) as f32 - 0.5) * 2.0 * SPLAY_CAP;
            Lane {
                start: (Vec2::ZERO, Vec2::from_angle(-turn).rotate(Vec2::Y), 4.0 + hold),
                hold,
                sides: Sides::Alike,
                end: (
                    Vec2::new(k as f32 * wide / (count - 1) as f32 - 0.5 * wide, 600.0),
                    -Vec2::Y,
                    4.0,
                ),
                via: Vec::new(),
                width: 3.0,
                straight: false,
                band: None,
                nest: false,
                keeps: 0.0,
            }
        })
        .collect()
}

#[test]
fn test_projection_untangle_measures_again_only_what_it_moved() {
    // Eight paths fanned to a wide row, all clear of each other but two
    // whose far ends lie on one line from the point, so that every round
    // runs and halves those two alone: a round after the first grids and
    // measures again only the lanes it halved, so the whole untangling
    // grids no more points than the first round and that pair's own
    // untangling between them, and once the samples of the others that no
    // halving moves — not every lane's, every round.
    let mut lanes = fanned_lanes(8, 1600.0, 40.0);
    lanes[1].end.0 = lanes[0].end.0 * 0.5;
    lanes[1].start.1 = lanes[0].start.1;
    let pair: Vec<Lane> = lanes.iter().take(2).cloned().collect();
    let gridded = |lanes: &[Lane]| {
        UNTANGLE_GRIDS.with(|count| count.set(0));
        UNTANGLE_GRIDDED.with(|count| count.set(0));
        let handles = untangle_holding(lanes, false, usize::MAX);
        (
            handles,
            UNTANGLE_GRIDS.with(std::cell::Cell::get),
            UNTANGLE_GRIDDED.with(std::cell::Cell::get),
        )
    };
    let (pair_handles, pair_rounds, pair_points) = gridded(&pair);
    let (handles, rounds, points) = gridded(&lanes);
    assert!(
        rounds == UNTANGLE_ROUNDS && pair_rounds == UNTANGLE_ROUNDS,
        "precondition: every round runs: {rounds}, {pair_rounds}"
    );
    assert!(
        handles[2..].iter().all(|&h| h == 1.0) && handles[..2] == pair_handles[..],
        "precondition: the pair alone is halved: {handles:?}"
    );
    let first: usize = lanes[2..]
        .iter()
        .map(|lane| {
            let curves = path_through(lane.start, lane.end, &lane.via, 1.0, lane.sides);
            sample(&curves, 0.25 * lane.width, CLEARANCE * lane.hold.max(lane.width)).len()
        })
        .sum();
    let fixed: usize = lanes[2..].iter().map(|lane| fixed_points(lane).len()).sum();
    assert!(
        points == first + fixed + pair_points,
        "{points} points gridded: the six clear lanes' {first} and {fixed} once, and the pair's {pair_points}"
    );
}

/// [`untangle`] of `lanes`, and what it did: its rounds, the samples it
/// gridded, the points it measured another lane's against, and the points
/// of another lane it measured them against. In one grid, however many
/// samples they have.
fn untangle_counted(lanes: &[Lane]) -> (Vec<f32>, [usize; 4]) {
    for counter in [
        &UNTANGLE_GRIDS,
        &UNTANGLE_GRIDDED,
        &UNTANGLE_CLOSE,
        &UNTANGLE_MEASURED,
    ] {
        counter.with(|c| c.set(0));
    }
    let handles = untangle_holding(lanes, false, usize::MAX);
    let read =
        |counter: &'static std::thread::LocalKey<std::cell::Cell<usize>>| counter.with(std::cell::Cell::get);
    (
        handles,
        [
            read(&UNTANGLE_GRIDS),
            read(&UNTANGLE_GRIDDED),
            read(&UNTANGLE_CLOSE),
            read(&UNTANGLE_MEASURED),
        ],
    )
}

#[test]
fn test_projection_untangle_work_does_not_grow_with_how_thin_a_lane_is() {
    // A wide path and two thin ones beside it, straight and 2,000 long,
    // none near another: the wide one 5 from the first thin one, which is
    // 1 from the second; upright, turned half a radian, and diagonal. The
    // thin ones are an eighth as wide as the wide one, a sixty-fourth, a
    // thousandth: the thinner they are, the more points they are sampled
    // in, to the sampling's cap of 65,536 a curve, ten times the wide
    // lane's and more. Yet a point is measured against at most the 22
    // points a straight lane sampled every quarter of its width has in the
    // nine of its own fine cells round it (their diagonal over its step,
    // and one), and each point at most twice — not against every point in
    // the coarse cells as wide as the wide path's distance, which the thin
    // lanes' own points fill (#346: a link a twenty-fourth as wide as the
    // connector beside it timed the loader's fuzz target out). The
    // failing inputs are the coarse cells alone, and fine cells as wide as
    // the coarse ones.
    for turn in [0.0_f32, 0.5, std::f32::consts::FRAC_PI_4] {
        for thinner in [8.0, 64.0, 1024.0] {
            let at = |x: f32, y: f32| Vec2::from_angle(turn).rotate(Vec2::new(x, y));
            let lane = |x: f32, width: f32| Lane {
                start: (at(x, 0.0), at(0.0, 1.0), 4.0),
                hold: 0.0,
                sides: Sides::Alike,
                end: (at(x, 2000.0), -at(0.0, 1.0), 4.0),
                via: Vec::new(),
                width,
                straight: true,
                band: None,
                nest: false,
                keeps: 0.0,
            };
            let lanes = [lane(0.0, 3.0), lane(5.0, 3.0 / thinner), lane(6.0, 3.0 / thinner)];
            let (handles, [rounds, gridded, close, measured]) = untangle_counted(&lanes);
            assert!(
                rounds == 1 && handles == [1.0; 3] && gridded > 10 * 2000 * 4 / 3,
                "precondition: {turn}, {thinner}: one round, all clear, the thin lanes finely sampled: {rounds}, {handles:?}, {gridded}"
            );
            // The thin lanes run beside the wide one, so their points are
            // measured against it, and counted.
            assert!(
                close > 0 && measured > 0,
                "precondition: {turn}, {thinner}: points measured: {close}, {measured}"
            );
            assert!(
                measured <= 22 * close && close <= 2 * gridded,
                "{turn}, {thinner}: {measured} points measured against {close} times, of {gridded} gridded"
            );
        }
    }
}

#[test]
fn test_projection_untangle_measures_a_point_only_against_lanes_near_it() {
    // A wide path and 4, 16, then 32 thin ones fanned from one point to
    // ends 40 apart, 2,000 below, all straight, and held out far enough
    // to be clear of each other: they share the coarse cells round the
    // junction and part within some of them. A point is measured against
    // a lane at most once, and only against a lane with points in the
    // nine coarse cells round it — cells as wide as the widest path's
    // distance — however many paths the junction has; and the lanes near
    // each cell of a path are listed in one step for each lane read in
    // the nine cells round it, whatever the lanes listed already (on
    // #347). The failing inputs are each pair measured over the whole of
    // one lane once the two share any coarse cells, which measures every
    // point of a path against every other path of the junction, the paths
    // squared; and the list searched for each lane before it is added,
    // the lanes of a cell squared, and a crowded junction's cubed.
    for count in [4, 16, 32] {
        let lane = |x: f32, width: f32| Lane {
            start: (Vec2::ZERO, Vec2::Y, 4.0),
            hold: 20.0,
            sides: Sides::Alike,
            end: (Vec2::new(x, 2000.0), -Vec2::Y, 4.0),
            via: Vec::new(),
            width,
            straight: true,
            band: None,
            nest: false,
            keeps: 0.0,
        };
        let lanes: Vec<Lane> = std::iter::once(lane(-400.0, 3.0))
            .chain((0..count).map(|k| lane(k as f32 * 40.0, 0.1)))
            .collect();
        UNTANGLE_LISTED.with(|c| c.set(0));
        let (handles, [rounds, _, close, _]) = untangle_counted(&lanes);
        let listed = UNTANGLE_LISTED.with(std::cell::Cell::get);
        assert!(
            rounds == 1 && handles.iter().all(|&h| h == 1.0) && close > 0,
            "precondition: {count} paths: one round, all clear, the junction measured: {rounds}, {close}"
        );
        // Each lane's points, and the lanes with points in each coarse cell.
        let samples: Vec<Vec<Vec2>> = lanes
            .iter()
            .map(|lane| {
                let line = [Curve::Line(lane.start.0, lane.end.0)];
                sample(&line, 0.25 * lane.width, CLEARANCE * lane.hold.max(lane.width))
            })
            .collect();
        let side = CLEARANCE * 3.0;
        let cell = |p: Vec2| ((p.x / side).floor() as i64, (p.y / side).floor() as i64);
        let mut held: rustc_hash::FxHashMap<(i64, i64), rustc_hash::FxHashSet<usize>> = Default::default();
        for (k, points) in samples.iter().enumerate() {
            for &p in points {
                held.entry(cell(p)).or_default().insert(k);
            }
        }
        let near: usize = samples
            .iter()
            .enumerate()
            .flat_map(|(k, points)| points.iter().map(move |&p| (k, p)))
            .map(|(k, p)| {
                let (x, y) = cell(p);
                let mut lanes: rustc_hash::FxHashSet<usize> = Default::default();
                for dx in -1..=1 {
                    for dy in -1..=1 {
                        lanes.extend(
                            held.get(&(x + dx, y + dy))
                                .into_iter()
                                .flatten()
                                .filter(|&&j| j != k),
                        );
                    }
                }
                lanes.len()
            })
            .sum();
        assert!(
            close <= near,
            "{count} paths: {close} points measured against a lane, of {near} with the lane near them"
        );
        // Every lane is fresh in the one round: each reads, for each of its
        // cells, the lanes in the nine round it.
        let read: usize = samples
            .iter()
            .map(|points| {
                let cells: rustc_hash::FxHashSet<(i64, i64)> = points.iter().map(|&p| cell(p)).collect();
                cells
                    .iter()
                    .map(|&(x, y)| {
                        (-1..=1)
                            .flat_map(|dx| (-1..=1).map(move |dy| (x + dx, y + dy)))
                            .map(|at| held.get(&at).map_or(0, |lanes| lanes.len()))
                            .sum::<usize>()
                    })
                    .sum::<usize>()
            })
            .sum();
        assert_eq!(
            listed, read,
            "{count} paths: steps listing the lanes near each cell"
        );
    }
}

/// Two paths from one point to one point along one line, as a link
/// and the connector beside it: one as wide as a connector, one as thin
/// as a link at the default size. Its leads are as `refan` gives them.
fn coincident_lanes() -> Vec<Lane> {
    let lane = |width: f32, lead: f32| Lane {
        start: (Vec2::ZERO, Vec2::Y, lead + 3.2),
        hold: 3.2,
        sides: Sides::Alike,
        end: (Vec2::new(0.0, 5000.0), -Vec2::Y, lead),
        via: Vec::new(),
        width,
        straight: false,
        band: None,
        nest: false,
        keeps: 0.0,
    };
    vec![lane(3.457, 6.914), lane(0.144, 0.288)]
}

#[test]
fn test_projection_untangle_stops_when_no_round_can_part_its_paths() {
    // Two paths that arrive at one point along one line meet in every
    // round, whatever their handles, along the leads they arrive on: no
    // round can part them, so the first is the only one, and its samples
    // the only ones gridded, but for those no halving moves, once more —
    // not fourteen rounds of each path's, the thin one at the sampling's
    // cap (#346: 140 rounds and 9.3 million points sampled, gridded and
    // taken out again in one check of the loader's fuzz target). A third
    // path clear of them leaves the count as it is. The pair keeps its
    // curves, as every round would keep them.
    //
    // Junctions drawn at random, some of their paths sharing one far end
    // along one lead, as many from them sharing a far end on another lead
    // that halving parts: what is kept is what every round would keep.
    // The failing inputs are the fourteen rounds, and a stop at the first
    // round with paths too near, whether or not a later one parts them.
    let pair = coincident_lanes();
    let mut three = pair.clone();
    three.push(Lane {
        start: (Vec2::new(-1000.0, 0.0), Vec2::Y, 4.0),
        hold: 3.2,
        sides: Sides::Alike,
        end: (Vec2::new(-3000.0, 4000.0), -Vec2::Y, 4.0),
        via: Vec::new(),
        width: 3.457,
        straight: false,
        band: None,
        nest: false,
        keeps: 0.0,
    });
    for lanes in [pair, three] {
        let first: usize = lanes
            .iter()
            .map(|lane| {
                let curves = path_through(lane.start, lane.end, &lane.via, 1.0, lane.sides);
                sample(&curves, 0.25 * lane.width, CLEARANCE * lane.hold.max(lane.width)).len()
            })
            .sum();
        let fixed: usize = lanes.iter().map(|lane| fixed_points(lane).len()).sum();
        let (handles, [rounds, gridded, _, _]) = untangle_counted(&lanes);
        assert!(
            handles[..2] == [1.0, 1.0] && first > 65_536,
            "precondition: {} paths: the pair keeps its curves, the thin one sampled at the cap: {handles:?}, {first}",
            lanes.len()
        );
        assert!(
            rounds == 1 && gridded == first + fixed,
            "{} paths: {rounds} rounds, {gridded} points gridded, {first} in the first, {fixed} fixed",
            lanes.len()
        );
    }
    let mut next = scatter(3 * 7919);
    let (mut stopped, mut parted) = (0, 0);
    for case in 0..200 {
        // Junctions drawn as in the test of `untangle` against every pair
        // measured afresh, some paths arriving at one shared end along one
        // lead.
        let shared = Vec2::new((next() - 50.0) * 4.0, 25.0);
        let count = 2 + (next() as usize) % 6;
        let lanes: Vec<Lane> = (0..count)
            .map(|_| {
                let end = if next() < 40.0 {
                    shared
                } else {
                    Vec2::new((next() - 50.0) * 4.0, 20.0 + next() * 3.0)
                };
                let leaves = Vec2::from_angle((next() - 50.0) * 0.012).rotate(Vec2::Y);
                Lane {
                    start: (Vec2::ZERO, leaves, 4.0),
                    hold: 0.0,
                    sides: Sides::Facing(Vec2::Y, [0.0; 2], 0.0),
                    end: (end, -Vec2::Y, 4.0),
                    via: if next() < 80.0 {
                        vec![Vec2::new((next() - 50.0) * 2.0, next() - 50.0)]
                    } else {
                        Vec::new()
                    },
                    width: 3.0,
                    straight: next() < 15.0,
                    band: None,
                    nest: false,
                    keeps: 0.0,
                }
            })
            .collect();
        let (handles, [rounds, ..]) = untangle_counted(&lanes);
        assert_eq!(handles, untangle_afresh(&lanes), "case {case}: {lanes:?}");
        let by_parts = untangle_holding(&lanes, false, 100);
        assert_eq!(by_parts, handles, "case {case}, a part at a time: {lanes:?}");
        let kept: Vec<Vec<Vec2>> = lanes
            .iter()
            .zip(&handles)
            .map(|(lane, &h)| {
                let curves = if lane.straight {
                    vec![Curve::Line(lane.start.0, lane.end.0)]
                } else {
                    path_through(lane.start, lane.end, &lane.via, h, lane.sides)
                };
                sample(&curves, 0.25 * lane.width, CLEARANCE * lane.hold.max(lane.width))
            })
            .collect();
        let widths: Vec<f32> = lanes.iter().map(|lane| lane.width).collect();
        stopped += usize::from(rounds < UNTANGLE_ROUNDS && !near_pairwise(&kept, &widths).is_empty());
        parted += usize::from(handles.iter().any(|&h| h < 1.0));
    }
    assert!(
        stopped > 0 && parted > 0,
        "precondition: junctions stopped early ({stopped}) and junctions parted by halving ({parted})"
    );
}

/// A junction's samples do not move with where it lies (#356): a lane's
/// curves sampled from its skip on keep the same samples at the origin and
/// moved 2²³ to 2⁶³ units of their own scale from it, where every control
/// point is still exactly a float, so the curves are the same curves —
/// `sample` measures how far along a sample lies in the curve's own frame
/// (`flow::Local`). Summed between points as large as where the curve
/// lies, that distance counted their rounding: far out the skip was
/// reached early, and more samples were kept than at the origin.
///
/// Control: `sample` measuring along between its points as `f32`, where
/// they lie, red far out (2,627 samples kept 2²³ from the origin, against
/// 2,598 at it).
#[test]
fn test_projection_a_far_out_junction_keeps_the_samples_it_keeps_at_the_origin() {
    for scale in [0, 10, 20, 30, 40] {
        // A unit at which every control point, moved by `far`, is a float.
        let unit = 2f32.powi(scale);
        let far = 2f32.powi(scale + 23);
        let cubic = |at: f32| {
            let point = |x: f32, y: f32| Vec2::new(at + x * unit, at + y * unit);
            Curve::Cubic(
                point(0.0, 0.0),
                point(3_000.0, -2_000.0),
                point(7_000.0, 2_000.0),
                point(10_000.0, 0.0),
            )
        };
        let lead = |at: f32| Curve::Line(Vec2::splat(at), Vec2::new(at + 64.0 * unit, at));
        let (step, skip) = (4.0 * unit, 2_000.0 * unit);
        let kept = |at: f32| sample(&[lead(at), cubic(at)], step, skip).len();
        let (here, there) = (kept(0.0), kept(far));
        let all = sample(&[lead(0.0), cubic(0.0)], step, 0.0).len();
        assert!(
            here > 0 && here < all,
            "precondition: the skip keeps some samples and drops some ({here} of {all})"
        );
        assert_eq!(
            here,
            there,
            "at 2^{} from the origin: {there} samples kept, against {here} at it",
            scale + 23
        );
    }
}

/// How far along `curve` its points at `t = i / n` lie, `i` from 0 below
/// `n` (each `t` an `f32`, as `sample` takes them): the polyline through
/// them, in `f64`, the oracle `sample` is held to (#356). It shares no
/// arithmetic with `sample`: a point is found by de Casteljau's
/// construction on the control points' offsets from the start, where
/// `sample` takes the Bernstein form (`flow::Local`).
fn along_polyline(curve: &Curve, n: usize) -> (Vec<f64>, f64) {
    let points: Vec<glam::DVec2> = match *curve {
        Curve::Line(a, b) => vec![a, b],
        Curve::Quadratic(a, b, c) => vec![a, b, c],
        Curve::Cubic(a, b, c, d) => vec![a, b, c, d],
    }
    .into_iter()
    .map(|p| p.as_dvec2() - curve.point(0.0).as_dvec2())
    .collect();
    let reach = points.iter().map(|p| p.length()).fold(0.0, f64::max);
    let at = |t: f64| {
        let mut row = points.clone();
        while row.len() > 1 {
            row = row.windows(2).map(|w| w[0] + (w[1] - w[0]) * t).collect();
        }
        row[0]
    };
    let mut along = Vec::with_capacity(n);
    let (mut last, mut walked) = (glam::DVec2::ZERO, 0.0_f64);
    for i in 0..n {
        let here = at(f64::from(i as f32 / n as f32));
        walked += (here - last).length();
        last = here;
        along.push(walked);
    }
    (along, reach)
}

/// How far along a curve `sample` measures each sample is the polyline
/// through its samples, to the bound `sample` states (#356): within
/// `(n + 1)·2⁻⁴⁷·(R + L)`, at every distance from the origin. Lines,
/// quadratics and cubics 100 to 409,600 across, at the origin and every
/// hundredfold from 10⁶ to 10²² from it, at a step of a 37th, a 1,000th
/// and a 60,000th of their size (up to `SAMPLE_CAP` samples), each with
/// its skip set at the distance its oracle (`along_polyline`) gives a
/// third and two thirds of the way along: the first sample kept lies at
/// or past the skip, and the one before it short of it, each to within
/// that bound. A curve sampled fewer than three times is left out: far
/// out, where the floats set its control points onto one, it is a point.
///
/// Controls, both red already at the origin: `along` summed in `f32` (a
/// line 100 across at 1,000 samples, its skip at 33.3: the sample before
/// it kept); its distance summed between its points as `f32`, where they
/// lie, as before #356 (a cubic 100 across at 1,287 samples, its skip at
/// 33.81273: the sample at it dropped).
#[test]
fn test_projection_a_samples_distance_along_is_its_polyline_at_every_magnitude() {
    let (mut checked, mut inside) = (0usize, 0usize);
    for at in std::iter::once(0.0_f32).chain((6..=22).step_by(2).map(|k| 10f32.powi(k))) {
        for doubled in 0..=12 {
            let size = 100.0 * (1u32 << doubled) as f32;
            let p = |x: f32, y: f32| Vec2::new(at + x * size, at + y * size);
            let curves = [
                Curve::Line(p(0.0, 0.0), p(0.8, 0.6)),
                Curve::Quadratic(p(0.0, 0.0), p(0.5, 1.0), p(1.0, 0.0)),
                Curve::Cubic(p(0.0, 0.0), p(0.3, -0.2), p(0.7, 0.2), p(1.0, 0.0)),
            ];
            for curve in &curves {
                for samples in [37.0_f32, 1_000.0, 60_000.0] {
                    let step = size / samples;
                    let n = sample(std::slice::from_ref(curve), step, 0.0).len();
                    if n < 3 {
                        continue;
                    }
                    let (along, reach) = along_polyline(curve, n);
                    let length = along[n - 1];
                    let bound = (n + 1) as f64 * 2f64.powi(-47) * (reach + length);
                    for j in [n / 3, 2 * n / 3] {
                        let skip = along[j] as f32;
                        let kept = sample(std::slice::from_ref(curve), step, skip).len();
                        let first = n - kept;
                        let skip = f64::from(skip);
                        let past = first == n || along[first] >= skip - bound;
                        let short = first == 0 || along[first - 1] < skip + bound;
                        assert!(
                            past && short,
                            "{curve:?} at {n} samples, skip {skip}: the first kept is {first}, along {:?}, past {bound}",
                            &along[first.saturating_sub(1)..(first + 1).min(n)]
                        );
                        checked += 1;
                        inside += usize::from(first > 0 && first < n);
                    }
                }
            }
        }
    }
    assert_eq!(
        checked, 954,
        "every curve with three samples or more is checked twice"
    );
    assert_eq!(inside, checked, "precondition: every skip lies inside its curve");
}

#[test]
fn test_projection_a_lanes_fixed_samples_are_in_every_round() {
    // What the stop rests on: every sample `fixed_samples` reads is one
    // that every round of `untangle` takes, bit for bit, at every share of
    // the handles a round can give, 1 down to 1/4096. Curved lanes drawn
    // at random, their length near the distance a round's samples start
    // from, where whether the last lead's are taken is decided: widths
    // from a hundredth to 40, held out up to ten widths, through 0 to 2
    // points, leads of any length, far from the origin and near it. The
    // failing input is the last lead's samples read whenever the chord of
    // the curves before it reaches that distance (#346, on #347).
    let mut next = scatter(0x1234_5678);
    let offsets = [0.0_f32, 1.0e3, 1.0e5, 1.0e6, 4.0e6, 1.6e7];
    let (mut with_last, mut without_last) = (0, 0);
    for case in 0..20_000 {
        let at = Vec2::new(
            offsets[next() as usize % offsets.len()],
            offsets[next() as usize % offsets.len()],
        );
        let width = [0.01_f32, 0.05, 0.144, 1.0, 3.457, 40.0][next() as usize % 6];
        let hold = [0.0, 0.5, 2.0, 10.0][next() as usize % 4] * width;
        let skip = CLEARANCE * hold.max(width);
        let length = skip * (0.5 + next() / 10.0);
        let turn = |n: f32| Vec2::from_angle((n - 50.0) * 0.0628);
        let via = match next() as usize % 4 {
            0 => Vec::new(),
            1 => vec![Vec2::ZERO],
            2 => vec![Vec2::new(next() - 50.0, next() - 50.0) * length / 50.0],
            _ => vec![
                Vec2::new(next() - 50.0, 0.0) * length / 10.0,
                Vec2::new(0.0, next() - 50.0) * length / 10.0,
            ],
        };
        let lane = Lane {
            start: (at, turn(next()).rotate(Vec2::Y), next() * length / 100.0),
            hold,
            sides: Sides::Alike,
            end: (
                at + turn(next()).rotate(Vec2::Y) * length,
                turn(next()).rotate(-Vec2::Y),
                next() * length / 100.0,
            ),
            via,
            width,
            straight: false,
            band: None,
            nest: false,
            keeps: 0.0,
        };
        let fixed = fixed_points(&lane);
        let curves = path_through(lane.start, lane.end, &lane.via, 1.0, lane.sides);
        let first = match curves.first() {
            Some(lead @ Curve::Line(..)) => sample(&[*lead], 0.25 * width, skip).len(),
            _ => 0,
        };
        if matches!(curves.last(), Some(Curve::Line(..))) {
            if fixed.len() > first {
                with_last += 1;
            } else {
                without_last += 1;
            }
        }
        for k in 0..=12 {
            let taken: rustc_hash::FxHashSet<(u32, u32)> = sample(
                &path_through(lane.start, lane.end, &lane.via, 0.5_f32.powi(k), Sides::Alike),
                0.25 * width,
                skip,
            )
            .iter()
            .map(|p| (p.x.to_bits(), p.y.to_bits()))
            .collect();
            assert!(
                fixed
                    .iter()
                    .all(|p| taken.contains(&(p.x.to_bits(), p.y.to_bits()))),
                "case {case}: a fixed sample not taken at share 2^-{k}: {lane:?}"
            );
        }
    }
    assert!(
        with_last > 0 && without_last > 0,
        "precondition: last leads read ({with_last}) and not ({without_last})"
    );
}

#[test]
fn test_projection_fixed_samples_keeps_its_rounding_margin_back() {
    // The margin `fixed_samples` keeps back for rounding, held where it
    // decides (#356): lanes of one cubic and a last lead, the cubic's first
    // three control points one point, so that it moves fastest into its
    // end and its last sample falls short of it by all three steps the
    // stop allows — and, its parameter an `f32` up to 2⁻²⁵ short of
    // `1 − 1/n`, by a little more. 48 of them along the x axis, 6,000 to
    // 21,557 steps long, each held out so that a round's samples start
    // from its chord less three steps, or from the nearest distance under
    // it that a hold gives. In 8 the round at full handles does not take
    // the last lead, though in exact arithmetic the chord less three steps
    // reaches the skip: the margin is what keeps the stop from reading it.
    // A 65,536th of the chord nearer, fourteen margins, and the stop reads
    // the last lead of every one, as every round takes it.
    //
    // No junction makes such a lane. Its start has no direction, and its
    // end's is a third longer than a unit, so that the handles put the
    // cubic's second and third control points on its first. With unit
    // directions the handle into the last lead is at most 0.5523 of its
    // curve's chord, that curve's last sample falls short by not much
    // more than half the three steps, and the rest is many times the
    // margin of a lane of a few curves.
    //
    // The failing input is the margin zeroed: the stop then reads the last
    // lead of the 8, which their round at full handles does not take.
    let width = 1.0_f32;
    let step = 0.25 * width;
    let lead = 1.0_f32;
    // 1/√0.5523, the handles' share: the end's handle reaches the start.
    let long = 1.345_589_2_f32;
    let taken = |lane: &Lane, k: i32| {
        sample(
            &path_through(lane.start, lane.end, &lane.via, 0.5_f32.powi(k), Sides::Alike),
            step,
            CLEARANCE * lane.hold.max(lane.width),
        )
    };
    let same = |p: &Vec2, q: &Vec2| p.x.to_bits() == q.x.to_bits() && p.y.to_bits() == q.y.to_bits();
    let mut past = 0;
    for case in 0..48 {
        let span = step * (6_000 + 331 * case) as f32;
        let mut lane = Lane {
            start: (Vec2::ZERO, Vec2::ZERO, 0.0),
            hold: 0.0,
            sides: Sides::Alike,
            end: (Vec2::new(span + long * lead, 0.0), Vec2::new(-long, 0.0), lead),
            via: Vec::new(),
            width,
            straight: false,
            band: None,
            nest: false,
            keeps: 0.0,
        };
        let curves = path_through(lane.start, lane.end, &lane.via, 1.0, lane.sides);
        let [Curve::Cubic(a, b, c, d), last @ Curve::Line(..)] = curves[..] else {
            panic!("precondition: case {case} is one cubic and a last lead: {curves:?}");
        };
        let chord = (d.as_dvec2() - a.as_dvec2()).length();
        assert!(
            a == b && f64::from(a.distance(c)) <= 1.0e-6 * chord,
            "precondition: case {case}: the cubic's first three control points meet: {curves:?}"
        );
        // The longest hold whose skip is at most the chord less three steps.
        let reach = chord - 3.0 * f64::from(step);
        let mut hold = (reach / f64::from(CLEARANCE)) as f32;
        while f64::from(CLEARANCE * hold) > reach {
            hold = f32::from_bits(hold.to_bits() - 1);
        }
        lane.hold = hold;
        assert!(
            f64::from(CLEARANCE * hold) > reach * (1.0 - 2f64.powi(-22)),
            "precondition: case {case}: the skip is within two floats of the chord less three steps"
        );
        // A 65,536th of the chord nearer: fourteen margins clear of it.
        let nearer = Lane {
            hold: hold * (1.0 - 2f32.powi(-16)),
            ..lane.clone()
        };
        for (lane, clear) in [(&lane, false), (&nearer, true)] {
            let fixed = fixed_points(lane);
            for k in 0..=12 {
                let round = taken(lane, k);
                assert!(
                    fixed.iter().all(|p| round.iter().any(|q| same(p, q))),
                    "case {case}: a fixed sample not taken at share 2^-{k}: {lane:?}"
                );
            }
            if clear {
                assert!(
                    fixed.iter().any(|p| same(p, &last.point(0.0))),
                    "case {case}: a skip a 65,536th of the chord under it and the last lead is read: {lane:?}"
                );
            }
        }
        if !taken(&lane, 0).iter().any(|q| same(q, &last.point(0.0))) {
            past += 1;
        }
    }
    assert_eq!(
        past, 8,
        "the lanes whose chord less three steps reaches the skip, and whose round at full handles \
         does not take the last lead"
    );
}

#[test]
fn test_projection_fixed_samples_keeps_a_margin_for_each_curve() {
    // The part of `fixed_samples`' margin that grows with the curves, held
    // where it decides (#356, ruling B37.1 §3): a lane whose chords, as
    // the condition adds them in `f32`, sum to more than they are. A first
    // lead just past 2²⁸ long, where an `f32` is 32 apart, then 600 cubics
    // up and down between two points 16.25 apart: each joins a sum that
    // can only step by 32, and rounds it up by 15.75. The condition's sum
    // is 9,450 past the chords' own, 295 units in its last place. What
    // the condition allows a round to fall short by, three steps a cubic
    // and three of the lead's length over the cap, is 8,635 more than a
    // round does: 270 units. The 25 between is more than the margin's
    // constant, 7. The skip is set at the first float no round reaches,
    // so that all of the 25 stand between the condition's sum and it.
    //
    // It takes hundreds of curves and no fewer. A sum's rounding outgrows
    // a curve's three steps only past 2²⁵ steps; a round samples a curve
    // at most 65,536 times, so what carries the sum there is allowed two
    // of its length over that count or more, 512 times what one addition
    // can round by.
    //
    // No junction makes this lane: its far end's direction is three long,
    // so that its last lead takes the rest of the way. And what it holds
    // is that the part is needed, not its size: the margin at these 601
    // curves is more than 24 units, where the constant is 7; and a
    // 4,096th of the chord nearer the stop reads the last lead, which
    // bounds the part under three and a half units a curve, where the
    // argument in `fixed_samples`' doc gives `1 + 2⁻¹⁴` and the code keeps
    // two.
    //
    // The failing inputs are the margin's part for each curve dropped,
    // its constant alone kept, and a margin of 24 units whatever the
    // curves: the stop then reads a last lead no round takes.
    let width = 1.0_f32;
    let step = 0.25 * width;
    let far = 2f32.powi(28) + 1024.0;
    let rise = 16.25_f32;
    let cubics = 600;
    let end = Vec2::new(4.0 * far, 0.0);
    // Point `k` as `path_through` sets it, `k / 600` of the way to `end`,
    // moved onto `(far, rise)` or `(far, 0)` in turn.
    let via: Vec<Vec2> = (1..cubics)
        .map(|k| {
            let along = end * (k as f32 / cubics as f32);
            Vec2::new(far, if k % 2 == 1 { rise } else { 0.0 }) - along
        })
        .collect();
    let mut lane = Lane {
        start: (Vec2::ZERO, Vec2::X, far),
        hold: 0.0,
        sides: Sides::Alike,
        end: (end, Vec2::new(-3.0, 0.0), far),
        via,
        width,
        straight: false,
        band: None,
        nest: false,
        keeps: 0.0,
    };
    let curves = path_through(lane.start, lane.end, &lane.via, 1.0, lane.sides);
    let Some((last @ Curve::Line(..), before)) = curves.split_last() else {
        panic!("precondition: the lane ends on a last lead");
    };
    assert!(
        before.len() == cubics + 1 && before[0] == Curve::Line(Vec2::ZERO, Vec2::new(far, 0.0)),
        "precondition: a first lead just past 2^28 long, then 600 cubics"
    );
    for (k, curve) in before[1..].iter().enumerate() {
        let (low, high) = (Vec2::new(far, 0.0), Vec2::new(far, rise));
        let (a, d) = if k % 2 == 0 { (low, high) } else { (high, low) };
        assert_eq!(
            *curve,
            Curve::Cubic(a, a, d, d),
            "precondition: cubic {k} runs straight between the two points, at rest at each"
        );
    }
    for k in 1..=12 {
        assert_eq!(
            path_through(lane.start, lane.end, &lane.via, 0.5_f32.powi(k), Sides::Alike),
            curves,
            "precondition: the curves are the same at share 2^-{k}"
        );
    }
    // The chords as the condition adds them, and as they are.
    let chord = |curve: &Curve| curve.point(0.0).distance(curve.point(1.0));
    let summed = before.iter().fold(0.0_f32, |sum, curve| sum + chord(curve));
    let exact: f64 = before.iter().map(|curve| f64::from(chord(curve))).sum();
    let unit = f64::from(f32::EPSILON) * f64::from(summed);
    assert!(
        f64::from(summed) - exact > 290.0 * unit,
        "precondition: the chords' f32 sum {summed} is 290 units or more past their sum {exact}"
    );
    // What the condition allows a round to fall short by: three steps a
    // cubic, and three of the lead's length over the cap.
    let allowed = 3.0 * f64::from(far) / 65_536.0 + cubics as f64 * 3.0 * f64::from(step);
    let taken = |lane: &Lane, k: i32| {
        sample(
            &path_through(lane.start, lane.end, &lane.via, 0.5_f32.powi(k), Sides::Alike),
            step,
            CLEARANCE * lane.hold.max(lane.width),
        )
    };
    let bits = |p: &Vec2| (p.x.to_bits(), p.y.to_bits());
    // The least hold whose skip a round does not reach: the first float
    // past what it measures to the last lead. Every round measures the
    // same, its curves being the same.
    let takes_last = |hold: f32| {
        let held = Lane { hold, ..lane.clone() };
        taken(&held, 0).iter().any(|q| bits(q) == bits(&last.point(0.0)))
    };
    let (mut reached, mut hold) = (
        ((exact - allowed) / f64::from(CLEARANCE)) as f32,
        summed / CLEARANCE,
    );
    assert!(
        takes_last(reached) && !takes_last(hold),
        "precondition: a round reaches the chords' sum less what the condition allows, and not their f32 sum"
    );
    while hold.to_bits() - reached.to_bits() > 1 {
        let between = f32::from_bits(reached.to_bits().midpoint(hold.to_bits()));
        if takes_last(between) {
            reached = between;
        } else {
            hold = between;
        }
    }
    lane.hold = hold;
    let needed = (f64::from(summed) - allowed - f64::from(CLEARANCE * hold)) / unit;
    assert!(
        needed > 24.5,
        "precondition: the condition's sum, less what it allows, is {needed} units past the skip, \
         24.5 or more"
    );
    let nearer = Lane {
        hold: hold * (1.0 - 2f32.powi(-12)),
        sides: Sides::Alike,
        ..lane.clone()
    };
    for (lane, clear) in [(&lane, false), (&nearer, true)] {
        let fixed = fixed_points(lane);
        for k in 0..=12 {
            let round: rustc_hash::FxHashSet<(u32, u32)> = taken(lane, k).iter().map(bits).collect();
            assert!(
                fixed.iter().all(|p| round.contains(&bits(p))),
                "a fixed sample not taken at share 2^-{k}, held out {}",
                lane.hold
            );
        }
        if clear {
            assert!(
                fixed.iter().any(|p| bits(p) == bits(&last.point(0.0))),
                "a skip a 4,096th of the chord under it and the last lead is read"
            );
        }
    }
}

/// A lane to a point `across` away along the x axis, leaving along
/// `leaves` and arriving along the axis, so that the handle at its far
/// end reaches on past it: with `across` at 1.2·10¹⁹, the leg between its
/// one cubic's handles is past the square root of the largest `f32`.
fn overreaching_lane(across: f32, leaves: Vec2) -> Lane {
    Lane {
        start: (Vec2::ZERO, leaves, 0.5),
        hold: 0.0,
        sides: Sides::Alike,
        end: (Vec2::new(across, 0.0), Vec2::X, 2.0),
        via: Vec::new(),
        width: 1.0,
        straight: false,
        band: None,
        nest: false,
        keeps: 0.0,
    }
}

#[test]
fn test_projection_fixed_samples_reads_no_last_lead_past_a_skipped_curve() {
    // A round takes no sample of a curve whose reach is not finite, and
    // adds no distance for it (`sample`); the stop's chord says nothing of
    // such a curve (#356, ruling B37.1 §1). A lane 1.2·10¹⁹ long: at full
    // handles and at half, the leg between its cubic's handles is past the
    // square root of the largest `f32`, its distance is not finite, and
    // the round takes nothing of the lane; from a quarter of its handles
    // on the round walks it and takes the last lead. So the last lead is
    // in some rounds and not in others, and `fixed_samples` reads none of
    // it.
    // The failing input is the stop asked without regard to the reach: it
    // reads the last lead by the chord, 1.2·10¹⁹ against a skip of 1.25.
    let step = 0.25;
    let taken = |lane: &Lane, k: i32| {
        sample(
            &path_through(lane.start, lane.end, &lane.via, 0.5_f32.powi(k), Sides::Alike),
            step,
            CLEARANCE * lane.hold.max(lane.width),
        )
    };
    let same = |p: &Vec2, q: &Vec2| p.x.to_bits() == q.x.to_bits() && p.y.to_bits() == q.y.to_bits();
    let lane = overreaching_lane(1.2e19, -Vec2::X);
    let curves = path_through(lane.start, lane.end, &lane.via, 1.0, lane.sides);
    let [_, Curve::Cubic(_, b, c, _), last @ Curve::Line(..)] = curves[..] else {
        panic!("precondition: a lead, one cubic and a last lead: {curves:?}");
    };
    assert!(
        b.is_finite() && c.is_finite() && !b.distance(c).is_finite(),
        "precondition: at full handles the leg from {b} to {c} has no finite distance"
    );
    assert!(
        taken(&lane, 0).is_empty() && taken(&lane, 1).is_empty(),
        "precondition: the rounds at full and at half handles take nothing"
    );
    assert!(
        taken(&lane, 2).iter().any(|q| same(q, &last.point(0.0))),
        "precondition: the round at a quarter of the handles takes the last lead"
    );
    let fixed = fixed_points(&lane);
    assert!(
        !fixed.iter().any(|p| same(p, &last.point(0.0))),
        "the last lead of a lane a round skips a curve of is read: {fixed:?}"
    );
    for k in 0..=12 {
        let round = taken(&lane, k);
        assert!(
            fixed.iter().all(|p| round.iter().any(|q| same(p, q))),
            "a fixed sample not taken at share 2^-{k}"
        );
    }
    // A lane under half as long, its polygon a hundredth under the bound:
    // every round walks its cubic, and its last lead is read.
    let lane = overreaching_lane(5.7e18, -Vec2::X);
    let curves = path_through(lane.start, lane.end, &lane.via, 1.0, lane.sides);
    let last = curves[2];
    let fixed = fixed_points(&lane);
    assert!(
        fixed.iter().any(|p| same(p, &last.point(0.0))),
        "the last lead of a lane 5.7e18 long, which every round walks, is not read"
    );
    for k in 0..=12 {
        let round = taken(&lane, k);
        assert!(
            fixed.iter().all(|p| round.iter().any(|q| same(p, q))),
            "the shorter lane: a fixed sample not taken at share 2^-{k}"
        );
    }
}

#[test]
fn test_projection_fixed_samples_holds_its_bound_on_a_curves_polygon() {
    // The bound `fixed_samples` keeps on a curve's polygon, held from both
    // sides (#356, review 5910335535): the float `2⁶⁴ − 7·2⁴⁰`, the first
    // under which the argument in its doc shows no round passing over the
    // curve. Two lanes with no first lead, each one cubic at rest at its
    // start, along the x axis.
    //
    // The first ends at the bound, at rest there too: its polygon is the
    // bound itself, every round walks it, and its last lead is read. The
    // failing input is the bound one float lower: the last lead is not
    // read, where every round takes it.
    //
    // The second ends at the square root of the largest `f32`, its far
    // handle a float and a half of that past it: the polygon reads `2⁶⁴`,
    // seven floats over the bound, and the rounds at full and at half
    // handles find the leg between the handles too long and take nothing.
    // Its last lead is not read. The failing input is the bound at `2⁶⁴`:
    // the last lead is read, where two rounds do not take it.
    //
    // The six floats between the two rest on the argument.
    let step = 0.25;
    let taken = |lane: &Lane, k: i32| {
        sample(
            &path_through(lane.start, lane.end, &lane.via, 0.5_f32.powi(k), Sides::Alike),
            step,
            CLEARANCE * lane.hold.max(lane.width),
        )
    };
    let bits = |p: &Vec2| (p.x.to_bits(), p.y.to_bits());
    let lane_to = |end: (Vec2, Vec2, f32)| Lane {
        start: (Vec2::ZERO, Vec2::ZERO, 0.0),
        hold: 0.0,
        sides: Sides::Alike,
        end,
        via: Vec::new(),
        width: 1.0,
        straight: false,
        band: None,
        nest: false,
        keeps: 0.0,
    };
    // The polygon as the stop reckons it.
    let polygon = |lane: &Lane| {
        let curves = path_through(lane.start, lane.end, &lane.via, 1.0, lane.sides);
        let [Curve::Cubic(a, b, c, d), last @ Curve::Line(..)] = curves[..] else {
            panic!("precondition: one cubic and a last lead: {curves:?}");
        };
        (
            2.0 * (a.distance(b) + c.distance(d)) + a.distance(d),
            last.point(0.0),
        )
    };
    let bound = f32::from_bits(2f32.powi(64).to_bits() - 7);
    let root = f32::MAX.sqrt();
    assert!(
        bound.to_bits() + 6 == root.to_bits(),
        "precondition: the bound is six floats under the square root of the largest f32"
    );

    let at_bound = lane_to((Vec2::new(bound, 0.0), Vec2::ZERO, 2.0));
    let (reads, last) = polygon(&at_bound);
    assert_eq!(
        reads.to_bits(),
        bound.to_bits(),
        "precondition: the first lane's polygon is the bound"
    );
    let fixed = fixed_points(&at_bound);
    for k in 0..=12 {
        let points = taken(&at_bound, k);
        let round: rustc_hash::FxHashSet<(u32, u32)> = points.iter().map(bits).collect();
        assert!(
            points.len() >= 65_535 && round.contains(&bits(&last)),
            "precondition: the round at share 2^-{k} walks the first lane, at the sampling's cap, \
             and takes its last lead ({} points)",
            points.len()
        );
        assert!(
            fixed.iter().all(|p| round.contains(&bits(p))),
            "the first lane: a fixed sample not taken at share 2^-{k}"
        );
    }
    assert!(
        fixed.iter().any(|p| bits(p) == bits(&last)),
        "the last lead of a lane whose polygon is the bound, which every round walks, is not read"
    );

    let over = 1.5 * 3.0 / 0.5523 * 2f32.powi(-24);
    let past_bound = lane_to((Vec2::new(root, 0.0), Vec2::new(over, 0.0), 2.0));
    let (reads, last) = polygon(&past_bound);
    assert_eq!(
        reads.to_bits(),
        2f32.powi(64).to_bits(),
        "precondition: the second lane's polygon reads 2^64"
    );
    assert!(
        taken(&past_bound, 0).is_empty() && taken(&past_bound, 1).is_empty(),
        "precondition: the rounds at full and at half handles take nothing of the second lane"
    );
    assert!(
        taken(&past_bound, 2).iter().any(|q| bits(q) == bits(&last)),
        "precondition: the round at a quarter of the handles takes its last lead"
    );
    let fixed = fixed_points(&past_bound);
    assert!(
        !fixed.iter().any(|p| bits(p) == bits(&last)),
        "the last lead of a lane whose polygon reads 2^64, which two rounds pass over, is read"
    );
}

#[test]
fn test_projection_untangle_answers_as_its_rounds_beside_a_skipped_curve() {
    // What the stop is for (#347), on a junction it used to answer wrongly
    // (#356, ruling B37.1 §1): two paths that one halving parts, beside
    // two to one point 1.2·10¹⁹ away, whose curves a round at full handles
    // skips. The far paths' last leads meet; read as taken in every round,
    // they made two paths too near in every round to come, as many as the
    // first round found, and the rounds stopped there, at full handles.
    // No round takes those samples at the handles the far paths keep.
    let near = |x: f32, turn: f32| Lane {
        start: (Vec2::ZERO, Vec2::from_angle(turn).rotate(Vec2::Y), 4.0),
        hold: 0.0,
        sides: Sides::Alike,
        end: (Vec2::new(x, 20.0), -Vec2::Y, 4.0),
        via: Vec::new(),
        width: 3.0,
        straight: false,
        band: None,
        nest: false,
        keeps: 0.0,
    };
    let lanes = vec![
        near(-40.0, 1.2),
        near(-30.0, -1.2),
        overreaching_lane(1.2e19, -Vec2::X),
        overreaching_lane(1.2e19, -Vec2::Y),
    ];
    let every_round = untangle_afresh(&lanes);
    assert_eq!(
        every_round,
        [0.5, 0.5, 1.0, 1.0],
        "precondition: measured every round, one halving parts the two near paths"
    );
    assert_eq!(
        untangle(&lanes, false),
        every_round,
        "the stop's answer against every round's"
    );
}

#[test]
fn test_projection_near_lanes_finds_the_near_past_the_last_cell() {
    // Points 2·10¹⁹ out along x, either way, where a point's cell is past
    // the largest index or the least and is held at it: the cells round
    // one are looked up without stepping past that index, and the grid
    // finds the pairs that measuring point by point finds (#356, review
    // 5910335535). Three lanes of points up the line: the first from 0 to
    // 1.2 and the second from 1.3 to 2.4, a tenth apart, so that with
    // cells 1.25 on a side they share no cell and are near only across
    // one's edge; the third 1,000 further on.
    //
    // The failing inputs: a neighbor's index found by adding to the
    // largest, or to the least with the largest alone held — an overflow,
    // which a debug build stops at — and one cell looked in for the nine,
    // which finds no pair.
    let widths = [1.0_f32; 3];
    let side = CLEARANCE * widths[0];
    for out in [2.0e19_f32, -2.0e19] {
        let run = |from: f32, count: usize| -> Vec<Vec2> {
            (0..count)
                .map(|k| Vec2::new(out, from + 0.1 * k as f32))
                .collect()
        };
        let samples = vec![run(0.0, 13), run(1.3, 12), run(1_000.0, 13)];
        assert!(
            (out / side).abs() > i64::MAX as f32,
            "precondition: at {out}, the points' cells are past the last index"
        );
        let rows = |lane: &[Vec2]| -> Vec<f32> { lane.iter().map(|p| (p.y / side).floor()).collect() };
        assert!(
            rows(&samples[0]).iter().all(|&row| row == 0.0)
                && rows(&samples[1]).iter().all(|&row| row == 1.0),
            "precondition: the first lane's points lie in one row of cells, the second's in the next"
        );
        let pairwise = near_pairwise(&samples, &widths);
        assert_eq!(
            pairwise.iter().copied().collect::<Vec<_>>(),
            [(0, 1)],
            "precondition: at {out}, the first two lanes are near, the third clear of both"
        );
        assert_near(
            &near_lanes(&samples, &widths, &[true; 3], &[None; 3]),
            &pairwise,
            &format!("at {out}"),
        );
    }
}

#[test]
fn test_projection_untangle_takes_every_round_on_two_paths_that_meet_along_their_curves() {
    // Two curved paths leaving one point the same way, held out past
    // their first lead, to far ends on one line from it, the near one a
    // link at the default size: they meet through their curves in every
    // round, and through no sample a halving cannot move, so `untangle`
    // takes every round, each sampling the thin path's curve again at the
    // sampling's cap (on #347). What holds for such a junction is the
    // bound: at most `UNTANGLE_ROUNDS` rounds, each sampling each lane's
    // curves at most to the cap — not one round, as for the seeds' pair,
    // whose paths meet along a lead.
    let lane = |width: f32, end: f32| Lane {
        start: (Vec2::ZERO, Vec2::Y, 44.0),
        hold: 40.0,
        sides: Sides::Alike,
        end: (Vec2::new(0.0, end), -Vec2::Y, 2.0 * width),
        via: Vec::new(),
        width,
        straight: false,
        band: None,
        nest: false,
        keeps: 0.0,
    };
    let lanes = [lane(3.457, 5000.0), lane(0.144, 2500.0)];
    let curves: usize = lanes
        .iter()
        .map(|l| path_through(l.start, l.end, &l.via, 1.0, Sides::Alike).len())
        .sum();
    let (handles, [rounds, gridded, _, _]) = untangle_counted(&lanes);
    assert_eq!(handles, [1.0, 1.0], "the first round's curves kept");
    assert!(
        rounds == UNTANGLE_ROUNDS && gridded > (UNTANGLE_ROUNDS - 1) * 65_536,
        "every round, the thin path at the cap each: {rounds} rounds, {gridded} points gridded"
    );
    assert!(
        gridded <= UNTANGLE_ROUNDS * 65_536 * curves,
        "{gridded} points gridded, past {UNTANGLE_ROUNDS} rounds of {curves} curves at the cap"
    );
}

#[test]
fn test_projection_untangle_keeps_one_stamp_a_lane_on_a_very_wide_side() {
    // Four thousand paths on one side, as a node with that many children
    // in a row has: what untangling them allocates to know which lanes it
    // has met grows with the paths, one stamp each a round, not with
    // their pairs — 16 million entries a round as a table of pairs, which
    // past 46 340 paths no longer fits a 32-bit address space. Each path
    // here is short and clear of the others, so one round settles them
    // and no stop is read (`always_near` runs only when a round leaves a
    // path too near): exactly one stamp a path a round. The failing
    // inputs are a table of pairs, and stamps not counted.
    let count = 4096;
    let lanes: Vec<Lane> = (0..count)
        .map(|k| {
            let at = Vec2::new(k as f32 * 40.0, 0.0);
            Lane {
                start: (at, Vec2::Y, 4.0),
                hold: 0.0,
                sides: Sides::Alike,
                end: (at + Vec2::new(0.0, 30.0), -Vec2::Y, 4.0),
                via: Vec::new(),
                width: 3.0,
                straight: false,
                band: None,
                nest: false,
                keeps: 0.0,
            }
        })
        .collect();
    UNTANGLE_GRIDS.with(|c| c.set(0));
    UNTANGLE_SCRATCH.with(|c| c.set(0));
    let handles = untangle(&lanes, false);
    let (rounds, scratch) = (
        UNTANGLE_GRIDS.with(std::cell::Cell::get),
        UNTANGLE_SCRATCH.with(std::cell::Cell::get),
    );
    assert!(
        rounds >= 1 && handles.iter().all(|&h| h == 1.0),
        "precondition: the paths are measured and clear: {rounds} rounds"
    );
    assert_eq!(
        scratch,
        rounds * count,
        "entries over {rounds} rounds for {count} paths"
    );
}

/// How one end of a connector lies, read from the placed inks.
#[derive(Debug)]
struct EndRead {
    /// How far its end ink's gap to the boxes beside it is from the one
    /// between two of its inks, none of it where the end's limit holds it.
    off: f32,
    /// How far along the path from the end its ink's center lies.
    along: f32,
    /// The end's gap, and the one it is owed: the median gap between two
    /// inks; of a glyph that touches the next in a row none on the level,
    /// and up to half its beat the steeper its path runs there.
    gap: f32,
    own: f32,
}

/// The two ends of the connector `state` lays, or `None` where it lays
/// fewer than `at_least` inks; and whether its lay says that it is uneven.
/// The gaps are read between the placed ink boxes, and the way along on the
/// path's points. What the lay says is read from laying it again, from the
/// same boxes and limits: the same glyphs, or a panic.
fn ends_read(p: &Projected, state: &LineState, at_least: usize) -> Option<([EndRead; 2], bool)> {
    let body = state.flows[0].placed.as_ref()?;
    let own = inks(body);
    if own.len() < at_least {
        return None;
    }
    let (Some((from, to)), [Some(start), Some(end)]) = (state.ends, state.attach) else {
        panic!("a drawn line has its ends");
    };
    // A glyph whose ink is as wide as its advance touches the next in a row:
    // it is laid by a beat, no gap at its ends (ruling B52.5).
    // But where the path runs steeply it stands half a beat off, of the
    // beat as it is drawn (#421).
    let touching = own[0].size.x >= body.run.glyphs[0].advance;
    let between = if touching {
        0.0
    } else {
        median(own.windows(2).map(|w| gap(&w[0], &w[1])).collect())
    };
    let boxes = [from, to].map(|node| {
        let rings = ring_inks(&p.projector, node);
        if rings.is_empty() {
            vec![p.projector.nodes[&node].rect]
        } else {
            rings
        }
    });
    // Where the end glyph's center stops over a hole in a ring: on the line
    // the outermost one runs on.
    let (first, last) = (&state.path[0], &state.path[state.path.len() - 1]);
    let ways = [
        (from, first.point(0.0), first.derivative(0.0)),
        (to, last.point(1.0), -last.derivative(1.0)),
    ];
    let normals = [start.normal, end.normal];
    let stops = [0, 1].map(|k| {
        let (node, at, out) = (ways[k].0, ways[k].1, ways[k].2.normalize_or(Vec2::X));
        let line = ring_line(&p.projector, node)?;
        Some(line.crossing(at, out, out.dot(normals[k]) < 0.0))
    });
    let ends = [0, 1].map(|k| PathEnd {
        inks: &boxes[k],
        stop: stops[k],
        hold: state.fans[k].hold,
        joined: false,
    });
    let spacing = state
        .resolved
        .as_ref()
        .expect("a placed line is resolved")
        .0
        .spacing;
    let again = place_pitched(&body.run, &state.path, spacing, ends);
    assert_eq!(
        again, *body.placed,
        "precondition: laid again, it is laid the same"
    );
    let uneven = LAST_PITCHED
        .with(std::cell::Cell::get)
        .is_some_and(|last| last.2.is_some());

    let points: Vec<Vec2> = state
        .path
        .iter()
        .flat_map(|c| (0..=2000_u16).map(move |i| c.point(f32::from(i) / 2000.0)))
        .collect();
    let ways = [0, 1].map(|k| {
        let ink = if k == 0 { own[0] } else { own[own.len() - 1] };
        let (first, towards) = if k == 0 {
            (points[0], state.path[0].derivative(0.0))
        } else {
            let last = state.path.len() - 1;
            (points[points.len() - 1], -state.path[last].derivative(1.0))
        };
        let towards = towards.normalize_or(Vec2::X);
        let center = ink.center();
        // Back past the end it lies on straight; else at the nearest point
        // of the path, walked to from the end.
        let on = (center - first).dot(towards);
        let along = if on < 0.0 {
            on
        } else {
            let (mut walked, mut nearest) = (0.0, (f32::INFINITY, 0.0));
            for i in 1..points.len() {
                let at = |i: usize| {
                    if k == 0 {
                        points[i]
                    } else {
                        points[points.len() - 1 - i]
                    }
                };
                let (a, step) = (at(i - 1), at(i) - at(i - 1));
                let t = if step == Vec2::ZERO {
                    0.0
                } else {
                    ((center - a).dot(step) / step.length_squared()).clamp(0.0, 1.0)
                };
                let off = (a + step * t).distance(center);
                if off < nearest.0 {
                    nearest = (off, walked + step.length() * t);
                }
                walked += step.length();
            }
            nearest.1
        };
        (ink, towards, along)
    });
    // The median, as of the gaps: a bend sets two inks further apart.
    let beat = median(
        own.windows(2)
            .map(|w| w[0].center().distance(w[1].center()))
            .collect(),
    );
    let reads = [0, 1].map(|k| {
        let (ink, towards, along) = ways[k];
        let owed = if touching {
            0.5 * beat * (2.0 * towards.y.abs()).min(1.0)
        } else {
            between
        };
        let half = 0.5 * (ink.max() - ink.origin);
        let edge = (half.x / towards.x.abs().max(1e-6))
            .min(half.y / towards.y.abs().max(1e-6))
            .min(half.max_element());
        let limit = stops[k].unwrap_or(edge).max(if state.fans[k].hold > 0.0 {
            state.fans[k].hold
        } else {
            f32::NEG_INFINITY
        });
        let near = boxes[k]
            .iter()
            .map(|b| gap(&ink, b))
            .fold(f32::INFINITY, f32::min);
        // Held by its limit, to a thousandth of the way there: how far
        // along the path's own table puts a point.
        let off = if along <= limit + 1e-2 + 1e-3 * along.abs() {
            (owed - near).max(0.0)
        } else {
            (near - owed).abs()
        };
        EndRead {
            off,
            along,
            gap: near,
            own: owed,
        }
    });
    Some((reads, uneven))
}

/// Every drawn line's state, in tree order.
fn lines(p: &Projected) -> Vec<&LineState> {
    p.doc
        .tree()
        .descendants()
        .filter_map(|id| match p.projector.units.get(&id).map(|u| &u.body) {
            Some(UnitBody::Line(line)) => Some(&**line),
            _ => None,
        })
        .collect()
}

/// A connector leaves its frame where its hold puts it, not points past it
/// (#358, review 6518108571's map): two children of one node, the one's
/// connector a line of `─` 984 long that leaves beside the other's. The
/// other is why it is held 34.1 out, where its gap is more than its own.
///
/// Control: a held end taken for one off its gap, red ("the other says
/// nothing"). An end found by the refinement alone, which once started a
/// line points past its hold here, turns
/// `test_flow_pitched_calls_no_long_line_uneven_for_its_rounding` red.
///
/// Not a `do_*` body: it reads what the lay says through a test-only
/// record (`flow::LAST_PITCHED`).
#[test]
fn test_projection_a_held_connector_starts_at_its_hold() {
    let framed = |text: &str, w: f32, h: f32| {
        json!({
            "min_size": [w, h],
            "frame": {"inset": 4.0, "rings": [{"fit": "repeat", "size": 0.25, "spans": [{"text": text}]}]}
        })
    };
    let p = Projected::new(load_map(json!({"nodes": [
        node(1, None, framed("~", 73.0, 64.0)),
        node(2, Some(1), with(framed("·", 258.0, 41.0), json!({
            "position": [669.0, -442.0],
            "connector": {"content": "─", "fit": "repeat", "size": 40.0, "anchors": ["auto", "bottom"]}
        }))),
        node(3, Some(1), with(framed("·", 132.0, 40.0), json!({
            "position": [264.0, -218.0],
            "connector": {"content": "· ✦", "fit": "repeat", "size": 52.0, "anchors": ["auto", "bottom"]}
        }))),
    ]})));
    let connector = kid(&p.doc, ident(&p.doc, 2), DocKind::Connector);
    let Some(UnitBody::Line(state)) = p.projector.units.get(&connector).map(|u| &u.body) else {
        panic!("the connector is a drawn line");
    };
    let hold = state.fans[0].hold;
    let ([start, end], _) = ends_read(&p, state, 30).expect("a connector of thirty inks");
    assert!(
        hold > 20.0 && start.gap > start.own + 1.0,
        "precondition: it is held out, further than its gap asks: {hold}, {start:?}"
    );
    assert!(
        (start.along - hold).abs() <= 0.05,
        "its first ink lies {} along, held {hold} out",
        start.along
    );
    assert!(end.off <= 1e-2, "its last ink keeps its gap: {end:?}");
    // The other is held out as far, its gap more than its own there, and
    // even: held where its limit puts it, an end is not off.
    let other = kid(&p.doc, ident(&p.doc, 3), DocKind::Connector);
    let Some(UnitBody::Line(state)) = p.projector.units.get(&other).map(|u| &u.body) else {
        panic!("the other connector is a drawn line");
    };
    let ([start, _], uneven) = ends_read(&p, state, 4).expect("a connector of four inks");
    assert!(
        start.gap > start.own + 1.5,
        "precondition: the other is held out, further than its gap asks: {start:?}"
    );
    assert!(!uneven, "the other says nothing");
}

/// A map of two to six nodes, near or far from each other, most of them
/// framed, each but the first joined to one before it by a connector of
/// one glyph over and over: straight, or curved, or through a point.
fn ordinary_map(c: &mut Choices) -> Value {
    let count = 2 + c.below(5);
    let mut fields = Vec::new();
    let mut parents = Vec::new();
    for i in 0..count {
        let (w, h) = (40 + c.below(240), 30 + c.below(90));
        let mut node = json!({"min_size": [w, h]});
        if !c.one_in(4) {
            let (size, text) = (*c.pick(&[0.12, 0.25, 0.4]), *c.pick(&["·", "~", "─", "✦ "]));
            node["frame"] =
                json!({"inset": 4.0, "rings": [{"fit": "repeat", "size": size, "spans": [{"text": text}]}]});
        }
        if i > 0 {
            let (x, y) = (c.below(1400) as f32 - 700.0, c.below(1000) as f32 - 500.0);
            let (text, size) = (
                *c.pick(&["─", "·", "~", "•", "→"]),
                *c.pick(&[8.0, 14.0, 24.0, 40.0, 72.0]),
            );
            node["position"] = json!([x, y]);
            node["connector"] = json!({"content": text, "fit": "repeat", "size": size});
            if c.one_in(4) {
                node["connector"]["straight"] = json!(true);
            } else if c.one_in(3) {
                let via = [c.below(160) as f32 - 80.0, c.below(160) as f32 - 80.0];
                node["connector"]["control_points"] = json!([via]);
            }
        }
        fields.push(node);
        parents.push((i > 0).then(|| 1 + c.below(i)));
    }
    // Depth first, as a map lists its nodes.
    let mut nodes = Vec::new();
    let mut stack = vec![1];
    while let Some(id) = stack.pop() {
        let at = id as usize - 1;
        nodes.push(node(id, parents[at], fields[at].take()));
        stack.extend((1..=count).rev().filter(|&k| parents[k as usize - 1] == Some(id)));
    }
    json!({ "nodes": nodes })
}

/// On ordinary maps, no connector's end is off its gap in silence (#358,
/// review 6518108571): over 240 random maps, every connector of eight inks
/// or more keeps at each end the gap its inks keep between them, to a
/// fiftieth of a point, or is held there by its frame or its junction's
/// hold with no less a gap — or says that it is uneven. All but one in a
/// hundred of the ends keep it, whatever the lay says of its other gaps.
///
/// Controls: an end found as it was, red ("19 of 1222 ends are off their
/// gap"); a lay whose slack was solved taken for even, red ("map 33: a
/// connector's start is 0.046 off, and it says nothing").
///
/// Not a `do_*` body: it reads what the lay says through a test-only
/// record (`flow::LAST_PITCHED`).
#[test]
fn test_projection_no_connector_end_is_off_in_silence() {
    let (mut ends, mut held, mut off) = (0, 0, 0);
    for seed in 1..=240_u64 {
        let p = Projected::new_shared(load_map(ordinary_map(&mut Choices::seeded(seed * 7919))));
        for state in lines(&p) {
            let Some((reads, uneven)) = ends_read(&p, state, 8) else {
                continue;
            };
            for (which, read) in ["start", "end"].iter().zip(&reads) {
                ends += 1;
                held += usize::from(read.gap > read.own + 0.1);
                if read.off > 0.02 {
                    off += 1;
                    assert!(
                        uneven,
                        "map {seed}: a connector's {which} is {} off, and it says nothing: {read:?}",
                        read.off
                    );
                }
            }
        }
    }
    assert!(
        ends >= 800 && held >= 40,
        "precondition: {ends} ends, {held} of them held out"
    );
    assert!(100 * off <= ends, "{off} of {ends} ends are off their gap");
}

/// A connector too short for its pattern, curled round in the little room
/// between two nodes, lays the inks that fit it and no more (#410): a
/// single rule 72 points large between two nodes 68 apart, and one 24
/// large between two that lie on each other. The place of its second ink
/// was found on the first, and so of each after it, as many as a lay may
/// hold: one blot of them, or too many for a line, which was then drawn as
/// a far one. No ink stands where the one before it does.
///
/// Control: no place searched for (`mended` as `found.max(s)`), red (the
/// second is not laid along its path).
#[test]
fn test_projection_a_connector_shorter_than_its_ink_lays_no_heap_of_them() {
    let maps = [
        ([134.0, 92.0], [-261.0, 19.0], [193.0, 77.0], 72.0),
        ([118.0, 50.0], [-74.0, -35.0], [124.0, 120.0], 24.0),
    ];
    for (parent, position, child, size) in maps {
        let p = Projected::new(load_map(json!({"nodes": [
            node(1, None, json!({"min_size": parent})),
            node(3, Some(1), json!({
                "position": position,
                "min_size": child,
                "connector": {"content": "─", "fit": "repeat", "size": size}
            })),
        ]})));
        let connector = kid(&p.doc, ident(&p.doc, 3), DocKind::Connector);
        let Some(UnitBody::Line(state)) = p.projector.units.get(&connector).map(|u| &u.body) else {
            panic!("the connector is a drawn line");
        };
        let Some(laid) = state.flows[0].placed.as_ref() else {
            panic!("the connector of size {size} is laid along its path");
        };
        let glyphs = &laid.placed.glyphs;
        assert!(
            (1..=8).contains(&glyphs.len()),
            "{} inks of size {size}",
            glyphs.len()
        );
        for pair in glyphs.windows(2) {
            assert!(
                pair[0].pos.distance(pair[1].pos) > 1.0,
                "two inks of size {size} stand on one point: {pair:?}"
            );
        }
    }
}
