// SPDX-License-Identifier: MPL-2.0

//! A frame laid outward keeps its every ink off the outline it runs round:
//! a text frame by its band curve (#400, ruling B52.1; `format/schema.md`,
//! "A frame's text sits on one curve"), a `repeat` ring by the one distance
//! it is pushed out by (ruling B52.2, "A `repeat` ring stands clear of its
//! outline" there). Read of the projector as a drawn map holds it: the
//! boxes [`Projector::ring_inks`](crate::projection::Projector::ring_inks)
//! answers, and one frame's outlines as the rasterizer is given them,
//! against the plain rectangles of the node and its sections.
//!
//! A directional ring is not held here: its marks clear, but its corner
//! glyph's box covers the corner it is drawn round.

use cosmic_text::{CacheKey, CacheKeyFlags, Command};
use glam::Vec2;
use serde_json::{json, Value};

use super::maps::{ident, kids, load_map, node, text_section};
use super::projection_fuzz::rings_clear_their_outlines;
use super::support::Projected;
use crate::arena::NodeId;
use crate::document::element::DocKind;
use crate::document::mutation::ops::{DocMutation, LayoutOp, NodeOp, PathOp, RingOp, SpanOp};
use crate::document::tests::writer_support::{request, single};
use crate::flow::tests::halves_tests::{clearance, REACH_TOLERANCE};
use crate::flow::{offset, Outline, Rect};
use crate::font::SwashCache;
use crate::projection::state::UnitBody;

/// The texts the corner sweep lays: capitals, ascenders and descenders,
/// brackets taller than any letter, and ornaments with no letter at all.
const TEXTS: [&str; 6] = [
    "HHHHHH HHHHHH HHHHH",
    "MANDALA MAKES WALKS",
    "the quick brown fox jumps over the lazy dog and runs away into the night",
    "[jail] {Hj}| Qq|gg]",
    "● ● ●",
    "─ ─ ─ ─",
];

/// The sharp rectangle `rect` as an outline.
fn sharp(rect: Rect) -> Outline {
    Outline::RoundedRect { rect, radius: 0.0 }
}

/// The nodes of a map that lays every one of [`TEXTS`] round sharp nodes
/// of several sizes, plain and with a side ornament, `Once` and `Fit`, at
/// `frame`'s inset and gap, in `rings` rings of the text; and how many.
fn corner_map(frame: &Value, rings: usize) -> (Vec<Value>, u32) {
    let mut nodes = Vec::new();
    let mut id = 0;
    for text in TEXTS {
        for (size, scale) in [
            ([90.0, 90.0], 0.3),
            ([130.0, 110.0], 0.1),
            ([100.0, 180.0], 0.25),
            ([260.0, 60.0], 0.16),
            ([317.0, 211.0], 0.12),
            ([400.0, 300.0], 0.4),
        ] {
            for (fit, sides) in [("once", None), ("fit", None), ("once", Some("✦"))] {
                let mut ring = json!({"size": scale, "fit": fit, "spans": [{"text": text}]});
                if let Some(sides) = sides {
                    ring["sides"] = json!(sides);
                }
                let mut frame = frame.clone();
                frame["rings"] = json!(vec![ring; rings]);
                id += 1;
                nodes.push(node(
                    id,
                    None,
                    json!({
                        "position": [3000.0 * f64::from(id % 12), 3000.0 * f64::from(id / 12)],
                        "min_size": size, "sections": [{"spans": []}], "frame": frame,
                    }),
                ));
            }
        }
    }
    (nodes, id)
}

/// The fixture #400 names, the dispatch tests' frames map: every ink of
/// the ring round its sharp node clears the node's rectangle and so every
/// section's box in it, which the rectangle holds.
///
/// Control: the band curve laid 1 nearer the outline than its inks want
/// (`offset_from`), red: an ink 0.84 into the node.
#[test]
fn test_projection_the_frames_fixture_keeps_its_ring_off_its_sharp_node() {
    let doc = crate::document::format::load(include_str!(
        "../../../../../src/application/app/dispatch/families/fixtures/frames.mandala.json"
    ))
    .expect("the fixture loads");
    let p = Projected::new(doc);
    let id = ident(&p.doc, 1);
    let rect = p.projector.node_rect(id).expect("node 1 is drawn");
    assert_eq!(
        p.projector.nodes[&id].outline,
        sharp(rect),
        "precondition: node 1's outline is its rectangle"
    );
    let boxes: Vec<Rect> = kids(&p.doc, id, DocKind::Section)
        .into_iter()
        .filter_map(|section| p.projector.section_rect(section))
        .collect();
    assert!(!boxes.is_empty(), "precondition: node 1 has a drawn section");
    let frame = kids(&p.doc, id, DocKind::Frame)[0];
    let inks: Vec<Rect> = kids(&p.doc, frame, DocKind::Ring)
        .into_iter()
        .flat_map(|ring| p.projector.ring_inks(ring).to_vec())
        .collect();
    assert!(
        inks.len() > 15,
        "precondition: its ring is laid ({} inks)",
        inks.len()
    );
    for ink in inks {
        for kept in std::iter::once(&rect).chain(&boxes) {
            let off = clearance(&sharp(*kept), (ink.origin, ink.max()));
            assert!(
                off >= -REACH_TOLERANCE,
                "the ink {ink:?} is {} into {kept:?}",
                -off
            );
        }
    }
}

/// Text frames of several texts round sharp nodes of several sizes, their
/// letters large beside the corners they turn: every ink box of every
/// ring stands off the outline its ring runs round, at `inset` and `gap`
/// none and some, the first ring and the ones outside it, side ornaments
/// among them; the nearest ink of most lies on it, so none is held off by
/// floating the frame.
///
/// Control: each ink's reach taken as its box's ellipse's again
/// (`Reach::of`, its `bends` read as `None`), red: a letter 1.39 into the
/// node 400 × 300.
#[test]
fn test_projection_a_text_frame_turns_a_sharp_corner_clear_of_it() {
    for (frame, rings) in [
        (json!({"inset": 0.0, "gap": 0.0}), 1),
        (json!({"inset": 6.0, "gap": 3.0}), 2),
    ] {
        let (nodes, count) = corner_map(&frame, rings);
        let p = Projected::new(load_map(json!({ "nodes": nodes })));
        let inset = frame["inset"].as_f64().unwrap_or(0.0) as f32;
        let held = rings_clear_their_outlines(&p).unwrap_or_else(|why| panic!("{frame}: {why}"));
        assert!(
            held >= 1_500 * rings,
            "precondition: {frame}: the sweep lays its frames' inks ({held})"
        );
        // The first ring's nearest ink, against the rectangle grown by the
        // inset alone.
        let mut touching = 0;
        for id in 1..=count {
            let id = ident(&p.doc, id);
            let rect = p.projector.node_rect(id).expect("drawn");
            let ring = kids(&p.doc, kids(&p.doc, id, DocKind::Frame)[0], DocKind::Ring)[0];
            let nearest = p
                .projector
                .ring_inks(ring)
                .iter()
                .map(|ink| clearance(&sharp(rect), (ink.origin, ink.max())) - inset)
                .fold(f32::INFINITY, f32::min);
            assert!(
                nearest >= -REACH_TOLERANCE,
                "{frame}: node {id:?}: an ink {} into its inset",
                -nearest
            );
            touching += u32::from(nearest <= REACH_TOLERANCE);
        }
        assert!(
            touching * 10 >= count * 9,
            "{frame}: only {touching} of {count} frames touch the outline: the rest float off it"
        );
    }
}

/// Frames whose offset is hard to settle: a letter crossing a corner of
/// the node, or a side arc that takes one more copy, changes what the
/// frame wants by many times what the curve moved by. No ink of any lies in
/// its node, and each keeps its side copies. Its nearest ink lies on the
/// node, or no further off it than at the nearest place found for the
/// frame.
///
/// Controls, each red: the frame kept where the rounds before left it
/// (`Layout::nearest` not run: 15 of the frames, the one round 386 × 249
/// 11.1 off it, the one round 353 × 101 with 4 inks of its 24); no offset
/// further out tried for the copies that cross (its `across` goal: ten
/// lose an arc's copies); no halving back from the offset the climb finds
/// (15, by up to 11.1); the climb ended short of the offset the frame
/// stood at (386 × 249, 11.1); the halving stopped with the climb, at
/// `CLOSED_IN_STEPS` (259 × 254, 3.36); a climb by all of what is wanted,
/// not half (185 × 155, 0.43). And of the rounds before: 12 offsets tried
/// in closing in, not `CLOSING_ROUNDS` (185 × 155, 0.55); no bracket round
/// the answer (`Tried::next`), or the least miss kept on either side of
/// the outline (`nearer`): 304 × 295 loses five copies; the clearance
/// grown afresh at each offset (`Layout::clear_at`: 259 × 254, 3.5).
#[test]
fn test_projection_a_text_frame_whose_offset_jumps_stands_as_near_as_its_inks_clear() {
    let hard = [
        // The node, the ring's size, fit, span, text and sides; the most
        // its nearest ink may stand off the node, and its inks.
        (([216, 208], 0.51, "once", 0.0, "LEFT HAND", ""), 0.0, 8),
        (([189, 222], 0.51, "once", 0.0, TEXTS[0], ""), 0.0, 9),
        (([179, 33], 0.46, "fit", 0.0, TEXTS[1], "✦"), 0.2, 28),
        (([259, 254], 0.41, "once", 0.5, TEXTS[3], "✦"), 0.0, 18),
        (([353, 101], 0.19, "fit", 0.5, TEXTS[5], "✦"), 0.2, 24),
        (([407, 282], 0.31, "once", 0.0, TEXTS[5], "✦"), 0.0, 27),
        (([415, 118], 0.25, "fit", 0.0, TEXTS[5], "✦"), 0.0, 30),
        (([362, 229], 0.05, "fit", 0.0, TEXTS[5], "✦"), 0.0, 86),
        (([414, 251], 0.23, "spread", 0.0, TEXTS[5], "✦"), 0.0, 38),
        (([76, 61], 0.35, "once", 0.0, TEXTS[5], "✦"), 0.0, 21),
        (([310, 212], 0.07, "spread", 0.0, TEXTS[5], "✦"), 0.0, 117),
        (([55, 123], 0.42, "spread", 0.5, "jjj ggg", "✦"), 0.0, 17),
        (
            ([184, 284], 0.5, "fit", 0.5, "roses, thyme and lavender", "─═"),
            0.1,
            28,
        ),
        (([238, 254], 0.52, "once", 0.5, TEXTS[1], "|"), 0.0, 20),
        (([185, 155], 0.3, "spread", 0.5, "LEFT HAND", "|"), 0.4, 35),
        (([240, 147], 0.51, "spread", 0.0, TEXTS[5], "─═"), 0.9, 40),
        (([304, 295], 0.3, "spread", 0.5, TEXTS[0], "|"), 1.2, 27),
        (([393, 238], 0.27, "once", 0.5, TEXTS[5], "✦"), 3.7, 19),
        (([390, 207], 0.35, "fit", 0.0, TEXTS[5], "✦"), 7.5, 15),
        (([386, 249], 0.49, "fit", 0.0, TEXTS[5], "✦"), 9.7, 10),
    ];
    let mut missed = Vec::new();
    for ((size, scale, fit, span, text, sides), most, inks) in hard {
        let span = if span > 0.0 { json!(span) } else { json!("natural") };
        let mut ring = json!({"size": scale, "fit": fit, "span": span, "spans": [{"text": text}]});
        if !sides.is_empty() {
            ring["sides"] = json!(sides);
        }
        let p = Projected::new(load_map(json!({"nodes": [node(1, None, json!({
            "min_size": size, "sections": [{"spans": []}],
            "frame": {"inset": 0.0, "gap": 0.0, "rings": [ring]},
        }))]})));
        let id = ident(&p.doc, 1);
        let rect = p.projector.node_rect(id).expect("drawn");
        let ring = kids(&p.doc, kids(&p.doc, id, DocKind::Frame)[0], DocKind::Ring)[0];
        let laid = p.projector.ring_inks(ring);
        let nearest = laid
            .iter()
            .map(|ink| clearance(&sharp(rect), (ink.origin, ink.max())))
            .fold(f32::INFINITY, f32::min);
        if !(-REACH_TOLERANCE..=most + REACH_TOLERANCE).contains(&nearest) || laid.len() < inks {
            missed.push(format!("round {size:?}: {nearest} off it, {} inks", laid.len()));
        }
    }
    assert!(
        missed.is_empty(),
        "none in its node, and none further off it, nor with fewer inks, than held to: {missed:#?}"
    );
}

/// `repeat` rings of ornaments and of letters round nodes of three shapes,
/// two to a frame, at `inset` and `gap` none and some: every ink box of
/// every ring stands off the outline its ring runs round, the outer ring's
/// off the inner ring's as pushed; and the nearest ink of nearly every
/// first ring that is pushed lies on its node's outline, so it is pushed
/// no further than it needs.
///
/// Controls, each red: no ring pushed out (`least_clear` answering its
/// first lay), and a ring's push left out of its extent.
#[test]
fn test_projection_a_repeat_ring_stands_clear_of_its_outline() {
    for (inset, gap) in [(0.0, 0.0), (6.0, 3.0)] {
        let mut nodes = Vec::new();
        let mut id = 0;
        for text in ["─", "✦ ", "● ", "═·", "MANDALA ", "Jail (gQ) ", "WWWWWWWW"] {
            for (size, scale) in [([90.0, 90.0], 0.3), ([260.0, 60.0], 0.2), ([400.0, 300.0], 0.1)] {
                for shape in [
                    json!({"rectangle": {"radius": 0}}),
                    json!({"rectangle": {"radius": 25}}),
                    json!("ellipse"),
                ] {
                    let ring = json!({"size": scale, "fit": "repeat", "spans": [{"text": text}]});
                    id += 1;
                    nodes.push(node(
                        id,
                        None,
                        json!({
                            "position": [3000.0 * f64::from(id % 8), 3000.0 * f64::from(id / 8)],
                            "min_size": size, "shape": shape, "sections": [{"spans": []}],
                            "frame": {"inset": inset, "gap": gap, "rings": [ring, ring]},
                        }),
                    ));
                }
            }
        }
        let count = id;
        let p = Projected::new(load_map(json!({ "nodes": nodes })));
        let held = rings_clear_their_outlines(&p).unwrap_or_else(|why| panic!("inset {inset}: {why}"));
        assert!(
            held > 3_000,
            "precondition: inset {inset}: the rings are laid ({held} inks)"
        );
        let (mut moved, mut off) = (0, Vec::new());
        for id in 1..=count {
            let id = ident(&p.doc, id);
            let ring = kids(&p.doc, kids(&p.doc, id, DocKind::Frame)[0], DocKind::Ring)[0];
            let outline = offset(&p.projector.nodes[&id].outline, inset);
            let nearest = p
                .projector
                .ring_inks(ring)
                .iter()
                .map(|ink| clearance(&outline, (ink.origin, ink.max())))
                .fold(f32::INFINITY, f32::min);
            // A ring that clears where it is set, as letters mostly do, is
            // not pushed. A mark that jumps as its ring moves may leave a
            // pushed one a step off.
            let out = pushed(&p, ring);
            moved += usize::from(out > 0.0);
            if out > 0.0 && nearest > 0.1 + REACH_TOLERANCE {
                off.push((id, out, nearest));
            }
        }
        assert!(
            off.len() * 10 <= moved,
            "inset {inset}: {} of {moved} rings pushed out float off their outline: {off:?}",
            off.len()
        );
    }
}

/// What `ring` was pushed out by, as it is placed.
fn pushed(p: &Projected, ring: NodeId) -> f32 {
    let Some(UnitBody::Ring(state)) = p.projector.units.get(&ring).map(|unit| &unit.body) else {
        panic!("{ring:?} is a ring");
    };
    state.flow.placed.as_ref().expect("it is placed").placed.pushed
}

/// A node resized under two `repeat` rings of `─`, and its inner ring
/// respaced: each ring is laid again at the push it now wants, the outer
/// one past the inner one's, and the layers kept up to date equal a full
/// projection.
///
/// Control: the ring outside marked only when a line height changed, not a
/// push (`ring_place`'s `changed`), red once the inner ring is respaced:
/// the outer one stays where the old push set it.
#[test]
fn test_projection_a_resized_node_pushes_its_repeat_rings_again() {
    let ring = json!({"size": 0.2, "fit": "repeat", "spans": [{"text": "─"}]});
    let mut p = Projected::new(load_map(json!({"nodes": [node(1, None, json!({
        "min_size": [160.0, 100.0], "sections": [{"spans": []}],
        "frame": {"inset": 0.0, "gap": 2.0, "rings": [ring, ring]},
    }))]})));
    let id = ident(&p.doc, 1);
    let rings = kids(&p.doc, kids(&p.doc, id, DocKind::Frame)[0], DocKind::Ring);
    let mut before: Vec<f32> = rings.iter().map(|ring| pushed(&p, *ring)).collect();
    assert!(
        before[0] > 0.25,
        "precondition: the first ring is pushed: {before:?}"
    );
    for size in [
        Vec2::new(231.0, 100.0),
        Vec2::new(90.0, 170.0),
        Vec2::new(320.0, 240.0),
    ] {
        let resize = single(DocKind::Node, DocMutation::Node(NodeOp::SetMinSize(Some(size))));
        p.apply(request(resize, vec![id], "resize"))
            .expect("the resize applies");
        p.check().unwrap_or_else(|why| panic!("{size}: {why}"));
        rings_clear_their_outlines(&p).unwrap_or_else(|why| panic!("{size}: {why}"));
        let now: Vec<f32> = rings.iter().map(|ring| pushed(&p, *ring)).collect();
        assert_ne!(now[0], before[0], "precondition: {size}: the push changes");
        before = now;
    }
    let respace = single(
        DocKind::Ring,
        DocMutation::Ring(RingOp::Layout(LayoutOp::SetSpacing(Some(9.0)))),
    );
    p.apply(request(respace, vec![rings[0]], "respace"))
        .expect("the respacing applies");
    p.check().unwrap_or_else(|why| panic!("respaced: {why}"));
    rings_clear_their_outlines(&p).unwrap_or_else(|why| panic!("respaced: {why}"));
    assert_ne!(
        pushed(&p, rings[0]),
        before[0],
        "precondition: respaced: the push changes"
    );
}

/// Where every glyph `unit`, a ring or a connector, draws of its own text
/// is placed.
fn glyphs_at(p: &Projected, unit: NodeId) -> Vec<Vec2> {
    let flow = match p.projector.units.get(&unit).map(|unit| &unit.body) {
        Some(UnitBody::Ring(ring)) => &ring.flow,
        Some(UnitBody::Line(line)) => &line.flows[0],
        _ => panic!("{unit:?} is a ring or a line"),
    };
    let placed = &flow.placed.as_ref().expect("it is placed").placed;
    placed.glyphs.iter().map(|glyph| glyph.pos).collect()
}

/// A ring and a connector that repeat letters (ruling B63.1) are laid again
/// in place by every edit that moves them, and by it alone: the node
/// resized, its child moved, the ring and then the connector respaced, the
/// connector's text changed and changed back. After each, the layers kept
/// up to date equal a full projection, and what the edit is about stands
/// elsewhere.
///
/// Controls, each red at the first edit ("resized"): a ring placed once
/// not placed again; a connector placed once not placed again.
#[test]
fn test_projection_repeated_letters_follow_every_edit() {
    let mut p = Projected::new(load_map(json!({"nodes": [
        node(1, None, json!({
            "min_size": [220.0, 90.0], "sections": [{"spans": []}],
            "frame": {"rings": [{"size": 0.16, "fit": "repeat", "spans": [{"text": "a season "}]}]},
        })),
        node(2, Some(1), json!({
            "position": [420.0, 160.0], "sections": [text_section("two")],
            "connector": {"fit": "repeat", "size": 14.0, "spans": [{"text": "a season "}]},
        })),
    ]})));
    let (owner, child) = (ident(&p.doc, 1), ident(&p.doc, 2));
    let ring = kids(&p.doc, kids(&p.doc, owner, DocKind::Frame)[0], DocKind::Ring)[0];
    let line = kids(&p.doc, child, DocKind::Connector)[0];
    let span = kids(&p.doc, line, DocKind::Span)[0];
    let node_op = |op| single(DocKind::Node, DocMutation::Node(op));
    let path_op = |op| single(DocKind::Connector, DocMutation::Path(op));
    let say = |text: &str| single(DocKind::Span, DocMutation::Span(SpanOp::SetText(text.into())));
    let spaced = RingOp::Layout(LayoutOp::SetSpacing(Some(9.0)));
    let resized = Some(Vec2::new(150.0, 210.0));
    // Each edit, the element it is of, and whether it lays the ring and
    // the connector elsewhere.
    let edits = [
        ("resized", node_op(NodeOp::SetMinSize(resized)), owner, true, true),
        (
            "moved",
            node_op(NodeOp::SetPosition(Vec2::new(300.0, -240.0))),
            child,
            false,
            true,
        ),
        (
            "the ring spaced",
            single(DocKind::Ring, DocMutation::Ring(spaced)),
            ring,
            true,
            false,
        ),
        (
            "the line spaced",
            path_op(PathOp::SetSpacing(Some(5.0))),
            line,
            false,
            true,
        ),
        ("its text changed", say("word "), span, false, true),
        ("its text back", say("a season "), span, false, true),
    ];
    for (what, edit, of, moves_ring, moves_line) in edits {
        let before = [ring, line].map(|unit| glyphs_at(&p, unit));
        assert!(
            before.iter().all(|glyphs| glyphs.len() > 20),
            "precondition: {what}: both are laid"
        );
        p.apply(request(edit, vec![of], what)).expect("the edit applies");
        p.check().unwrap_or_else(|why| panic!("{what}: {why}"));
        let moved = [ring, line].map(|unit| glyphs_at(&p, unit));
        assert_eq!(
            moved[0] != before[0],
            moves_ring,
            "{what}: the ring laid elsewhere"
        );
        assert_eq!(
            moved[1] != before[1],
            moves_line,
            "{what}: the line laid elsewhere"
        );
    }
}

/// The frame #400's defect was measured on — `HHHHHH HHHHHH HHHHH` laid
/// `Once` at 27 points round a sharp 90 × 90 node — read from the glyphs'
/// real outlines, as the rasterizer is given them, not from their boxes:
/// no point of any lies in the node.
///
/// Control: each ink's reach taken as its box's ellipse's again
/// (`Reach::of`, its `bends` read as `None`), red: an `H`'s outline 1.5
/// into the node.
#[test]
fn test_projection_a_letter_turning_a_sharp_corner_draws_nothing_in_the_node() {
    let p = Projected::new(load_map(json!({"nodes": [node(1, None, json!({
        "min_size": [90.0, 90.0], "sections": [{"spans": []}],
        "frame": {"inset": 0.0, "gap": 0.0, "rings": [
            {"size": 0.3, "fit": "once", "spans": [{"text": TEXTS[0]}]},
        ]},
    }))]})));
    let id = ident(&p.doc, 1);
    let rect = p.projector.node_rect(id).expect("drawn");
    let ring = kids(&p.doc, kids(&p.doc, id, DocKind::Frame)[0], DocKind::Ring)[0];
    let UnitBody::Ring(ring) = &p.projector.units[&ring].body else {
        panic!("a ring's unit is a ring");
    };
    let flow = ring.flow.placed.as_ref().expect("the ring is placed");
    let laid: Vec<_> = flow.run.layout_glyphs().collect();
    let mut cache = SwashCache::new();
    let mut fonts = super::support::fonts();
    let (mut points, mut letters) = (Vec::new(), 0);
    for g in &flow.placed.glyphs {
        let glyph = laid[g.glyph as usize];
        let flags = glyph.cache_key_flags | CacheKeyFlags::DISABLE_HINTING;
        let (key, _, _) = CacheKey::new(
            glyph.font_id,
            glyph.glyph_id,
            glyph.font_size,
            (0.0, 0.0),
            glyph.font_weight,
            flags,
        );
        let pen = g.pos + Vec2::new(0.0, flow.run.baseline());
        let Some(commands) = cache.get_outline_commands(fonts.fonts(), key) else {
            continue;
        };
        letters += usize::from(!commands.is_empty());
        for command in commands {
            // An `H` is drawn of straight lines alone, so its corners are
            // its outline's extremes.
            let to = match command {
                Command::MoveTo(to) | Command::LineTo(to) => to,
                Command::Close => continue,
                curve => panic!("precondition: an H has no curve ({curve:?})"),
            };
            points.push(pen + Vec2::new(to.x, -to.y));
        }
    }
    drop(fonts);
    assert!(
        letters >= 10 && points.len() >= 12 * letters,
        "precondition: the frame draws its letters ({letters}, {} points)",
        points.len()
    );
    for at in points {
        let off = clearance(&sharp(rect), (at, at));
        assert!(
            off >= -REACH_TOLERANCE,
            "an H's outline is {} into the node at {at}",
            -off
        );
    }
}

/// The curve a frame's text needs moves with its node's size, its inset
/// and its text, and what is drawn under the frame, and where a connector
/// stops at it, with the curve: brought through each edit by the update
/// alone, the layers equal a full projection's, and every ink still
/// stands off the outline.
///
/// Control: the ring's place stage marking neither its geometry nor its
/// node's reach changed (`ring_place`), red at the ring's new text: the
/// connector has 164 glyphs, where a full projection places 165.
#[test]
fn test_projection_a_moved_band_curve_reaches_what_it_hides_and_what_stops_at_it() {
    use crate::document::mutation::ops::{DocMutation, FrameOp, NodeOp, SpanOp};
    use crate::document::tests::writer_support::{request, single};
    let framed = json!({
        "position": [0.0, 0.0], "min_size": [90.0, 90.0], "sections": [text_section("a")],
        "frame": {"inset": 0.0, "gap": 0.0, "rings": [
            {"size": 0.3, "fit": "once", "spans": [{"text": TEXTS[0]}]},
        ]},
    });
    let away = json!({
        "position": [500.0, 340.0], "min_size": [80.0, 40.0], "connector": {},
        "sections": [text_section("b")],
    });
    let mut p = Projected::new(load_map(json!({
        "nodes": [node(1, None, framed), node(2, Some(1), away)]
    })));
    let id = ident(&p.doc, 1);
    let frame = kids(&p.doc, id, DocKind::Frame)[0];
    let ring = kids(&p.doc, frame, DocKind::Ring)[0];
    let span = kids(&p.doc, ring, DocKind::Span)[0];
    let inks = |p: &Projected| p.projector.ring_inks(ring).to_vec();
    let mut before = inks(&p);
    let resized = |side: f32| {
        let size = Vec2::new(side, 90.0);
        (
            id,
            single(DocKind::Node, DocMutation::Node(NodeOp::SetMinSize(Some(size)))),
        )
    };
    // The last two move the ring and no node: what stops at it hears of it
    // from the ring alone.
    for (what, (target, edit)) in [
        ("120 wide", resized(120.0)),
        ("60 wide", resized(60.0)),
        (
            "another text",
            (
                span,
                single(
                    DocKind::Span,
                    DocMutation::Span(SpanOp::SetText("MMMMMMMM".into())),
                ),
            ),
        ),
        (
            "an inset",
            (
                frame,
                single(DocKind::Frame, DocMutation::Frame(FrameOp::SetInset(Some(7.0)))),
            ),
        ),
    ] {
        p.apply(request(edit, vec![target], what))
            .unwrap_or_else(|why| panic!("{what}: {why:?}"));
        p.check().unwrap_or_else(|why| panic!("{what}: {why}"));
        rings_clear_their_outlines(&p).unwrap_or_else(|why| panic!("{what}: {why}"));
        let now = inks(&p);
        assert_ne!(now, before, "precondition: {what}: the ring is laid again");
        before = now;
    }
}
