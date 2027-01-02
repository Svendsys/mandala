// SPDX-License-Identifier: MPL-2.0

//! The projection's fuzz properties held to account (TEST_CONVENTIONS
//! §T14): the loader targets' maps are mostly inside the projection's work
//! bound and both sides of it are reached (ruling B7.3), and the bound
//! refuses what it is there to refuse.

use serde_json::json;

use crate::document::bounds::MAX_CANVAS_COORD;
use crate::document::element::DocElement;
use crate::flow::tests::flow_fuzz::INPUT_STEPS;
use crate::flow::tests::flow_fuzz::MAX_FRAME_GLYPHS;
use crate::flow::LINE_HEIGHT_FACTOR;
use crate::projection::tests::maps::{load_map, node};
use crate::projection::tests::projection_fuzz::{
    check_projects, count_lays_afresh, frame_steps, lies_within, most_shaping, projection_counts,
    repeat_glyphs, rings_within_their_work, under_ceiling, widest_advance, within_bound, EXTENT,
    FRAME_STEPS_A_LAY, MAX_SHAPING, MAX_UNITS, MAX_UNTANGLE_SAMPLES, MOST_RING_GLYPHS, MOST_RING_LINE_HEIGHT,
    RING_LAYS_A_CHECK, RING_PUSH, RING_SETUP_STEPS, RING_STEPS_A_GLYPH,
};
use crate::projection::tests::support::Projected;
use crate::util::tests::choices::Choices;

#[test]
fn test_most_structured_loader_maps_are_projected() {
    let (projected0, skipped0, _) = projection_counts();
    let mut loaded = 0;
    for seed in 0..120 {
        let mut c = Choices::seeded(0x0B7_0000 + seed);
        let generated = crate::document::tests::format_fuzz::check_generated(
            &mut c,
            crate::document::tests::format_fuzz::MAX_GENERATED_ROWS,
        )
        .unwrap_or_else(|why| panic!("seed {seed}: {why}"));
        if generated.outcome.ends_with("loaded") {
            loaded += 1;
        }
    }
    // The counts are this thread's: exactly what this sweep added.
    let (projected, skipped, _) = projection_counts();
    let (projected, skipped) = (projected - projected0, skipped - skipped0);
    assert!(loaded > 20, "the sweep loads maps: {loaded}");
    assert!(projected > 0, "some loaded maps are projected");
    eprintln!("projection of structured loader maps: {projected} projected, {skipped} skipped");
    assert!(
        skipped * 2 < projected + skipped,
        "under half the loaded maps are skipped ({skipped} of {})",
        projected + skipped
    );
}

#[test]
fn test_the_projection_bound_refuses_far_coordinates_a_second_text_ring_and_too_many_units() {
    let ring = |id: u32, x: f32| {
        node(
            id,
            None,
            json!({"position": [x, 0.0], "frame": {"rings": [{"spans": [{"text": "one ring"}]}]}}),
        )
    };
    assert!(
        within_bound(&load_map(json!({"nodes": [ring(1, 0.0)]}))),
        "one ring of text near the origin is inside"
    );
    assert!(
        !within_bound(&load_map(json!({"nodes": [ring(1, EXTENT * 2.0)]}))),
        "a node past the extent is outside"
    );
    assert!(
        !within_bound(&load_map(json!({"nodes": [ring(1, 0.0), ring(2, 300.0)]}))),
        "a second ring of text is outside"
    );
    let chain = |nodes: u32| {
        let records: Vec<_> = (1..=nodes)
            .map(|id| match id {
                1 => node(id, None, json!({})),
                _ => node(id, Some(id - 1), json!({"connector": {}})),
            })
            .collect();
        load_map(json!({ "nodes": records }))
    };
    // A chain of n nodes draws n - 1 connectors.
    let most = MAX_UNITS as u32 + 1;
    assert!(
        within_bound(&chain(most)),
        "a chain of {} connectors is inside",
        most - 1
    );
    assert!(!within_bound(&chain(most + 1)), "one connector more is outside");
}

/// A map of one node `fields` gives, the bound's cases' common shape.
fn one_node(fields: serde_json::Value) -> serde_json::Value {
    json!({"nodes": [node(1, None, fields)]})
}

/// The maps the bound is held to by name, each with whether it is inside
/// (rulings B47.1, B47.2):
/// `test_the_projection_bound_holds_a_nodes_drawn_rectangle_and_a_frames_outline`
/// asserts that, and
/// `test_every_ring_the_bound_admits_lies_within_the_extent` projects those
/// inside. The frame's cases: its node's rectangle grown by its `inset`, a
/// `gap` for each ring inside its outermost and those rings' line heights,
/// each with the most a ring may be pushed out ([`RING_PUSH`], #400),
/// as the projection grows its outline (`stages::clearance`), within
/// `EXTENT`, at it and a unit past it; a ring inside that lays text by
/// direction alone takes a line height, and is a ring of text. The
/// rectangle's: a section's `offset` and box grow it (D5), the box's lines
/// `LINE_HEIGHT_FACTOR` times their size high and its characters the widest
/// advance across, a tab eight; the review's probes of #378 are among them,
/// each outside. A `spacing` parts a placement's glyphs and moves no
/// outline: a map with one at the canvas bound is inside.
fn bound_cases() -> Vec<(String, serde_json::Value, bool)> {
    // A ring that lays its text once, so that how far out it lies is all
    // that can hold it outside; the cases of `spacing` lay one `Repeat`.
    let ring = json!({"fit": "spread", "size": 0.25, "spans": [{"text": "·"}]});
    let repeat = json!({"fit": "repeat", "size": 0.25, "spans": [{"text": "·"}]});
    let framed = |frame: serde_json::Value| one_node(json!({"min_size": [100.0, 40.0], "frame": frame}));
    // The node's far side is 100 along `x`: an outline reaching
    // `EXTENT - 100` past it reaches `EXTENT`.
    let edge = f64::from(EXTENT) - 100.0;
    let height = (1.0 + RING_PUSH) * f64::from(MOST_RING_LINE_HEIGHT);
    let text = json!({"spans": [{"text": "a"}]});
    // Spaced, so that its glyphs are few wherever it lies (ruling B47.3).
    let vertical = json!({"fit": "repeat", "size": 1.0, "spacing": 1600.0, "vertical": "|"});
    let corners = json!({"fit": "repeat", "size": 1.0, "spacing": 1600.0, "corners": ["+", "+", "+", "+"]});
    let path = |end: serde_json::Value| {
        let mut far = json!({"position": [500.0, 0.0]});
        for (key, value) in end.as_object().into_iter().flatten() {
            far[key] = value.clone();
        }
        json!({"nodes": [node(1, None, json!({})), node(2, Some(1), far)]})
    };
    let mut spaced = repeat.clone();
    spaced["spacing"] = json!(MAX_CANVAS_COORD);
    // The review's probes (#378): a dot ring at the least size round a
    // node its one section draws past the extent, tall and wide, and the
    // ellipse of several rings of `vertical` alone.
    let dust = json!({"fit": "repeat", "size": 0.000001, "spans": [{"text": "·"}]});
    let grown = |text: String, start: &str| {
        one_node(json!({
            "min_size": [1.0, 1.0],
            "sections": [{"size": 4096.0, "spans": [{"text": text}]}],
            "frame": {"inset": 0.0, "start": start, "rings": [dust.clone()]},
        }))
    };
    let ellipse = |rings: usize| {
        let rings = vec![json!({"fit": "repeat", "size": 0.000001, "vertical": "|"}); rings];
        one_node(json!({
            "position": [-4000.0, -4000.0],
            "min_size": [8000.0, 8000.0],
            "shape": "ellipse",
            "frame": {"inset": 0.0, "gap": 0.0, "rings": rings},
        }))
    };
    // A section at `offset`, `min_size` large, under a dot ring.
    let section = |offset: [f64; 2], size: [f64; 2]| {
        one_node(json!({
            "min_size": [1.0, 1.0],
            "sections": [{"offset": offset, "min_size": size}],
            "frame": {"inset": 0.0, "rings": [ring.clone()]},
        }))
    };
    // A node of one section of `text` at `size`, no frame: its rectangle
    // is its box.
    let boxed =
        |text: &str, size: f64| one_node(json!({"sections": [{"size": size, "spans": [{"text": text}]}]}));
    // Ten characters across at a size whose bound is the extent, less and
    // more a part in a thousand; eleven lines down the same.
    let widest = f64::from(widest_advance());
    let across = f64::from(EXTENT) / (10.0 * widest);
    let down = f64::from(EXTENT) / (11.0 * f64::from(LINE_HEIGHT_FACTOR));
    let cases = vec![
        (
            "an inset of nothing",
            framed(json!({"inset": 0.0, "rings": [ring.clone()]})),
            true,
        ),
        (
            "an inset at the extent",
            framed(json!({"inset": edge, "rings": [ring.clone()]})),
            true,
        ),
        (
            "an inset past the extent",
            framed(json!({"inset": edge + 1.0, "rings": [ring.clone()]})),
            false,
        ),
        (
            "an inset at the canvas bound",
            framed(json!({"inset": MAX_CANVAS_COORD, "rings": [ring.clone()]})),
            false,
        ),
        (
            "two gaps at the extent",
            framed(json!({"inset": 0.0, "gap": edge / 2.0, "rings": [{}, {}, ring.clone()]})),
            true,
        ),
        (
            "two gaps past the extent",
            framed(json!({"inset": 0.0, "gap": edge / 2.0 + 1.0, "rings": [{}, {}, ring.clone()]})),
            false,
        ),
        (
            "a gap at the canvas bound",
            framed(json!({"inset": 0.0, "gap": MAX_CANVAS_COORD, "rings": [{}, ring.clone()]})),
            false,
        ),
        (
            "a gap at the canvas bound, its frame of one ring",
            framed(json!({"inset": 0.0, "gap": MAX_CANVAS_COORD, "rings": [ring.clone()]})),
            true,
        ),
        (
            "an empty inner ring at the extent",
            framed(json!({"inset": edge, "gap": 0.0, "rings": [{}, ring.clone()]})),
            true,
        ),
        (
            "an inner ring of text at the extent",
            framed(json!({"inset": edge - height, "gap": 0.0, "rings": [text.clone(), {}]})),
            true,
        ),
        (
            "an inner ring of text past the extent",
            framed(json!({"inset": edge - height + 1.0, "gap": 0.0, "rings": [text.clone(), {}]})),
            false,
        ),
        (
            "a ring of text at the canvas bound",
            framed(json!({"inset": MAX_CANVAS_COORD, "rings": [text.clone()]})),
            false,
        ),
        (
            "a default gap past the extent",
            json!({
                "defaults": {"frame": {"gap": MAX_CANVAS_COORD}},
                "nodes": [node(1, None, json!({"frame": {"inset": 0.0, "rings": [{}, ring.clone()]}}))],
            }),
            false,
        ),
        (
            "a ring's spacing at the canvas bound",
            framed(json!({"rings": [spaced]})),
            true,
        ),
        (
            "a frame's spacing at the canvas bound",
            framed(json!({"spacing": MAX_CANVAS_COORD, "rings": [repeat.clone()]})),
            true,
        ),
        (
            "a connector's spacing at the canvas bound",
            path(json!({"connector": {"spacing": MAX_CANVAS_COORD}})),
            true,
        ),
        (
            "a link's spacing at the canvas bound",
            path(json!({"links": [{"to": 1, "spacing": MAX_CANVAS_COORD}]})),
            true,
        ),
        // A ring that lays text by direction alone (#324).
        (
            "an inner vertical ring at the extent",
            framed(json!({"inset": edge - height, "gap": 0.0, "rings": [vertical.clone(), {}]})),
            true,
        ),
        (
            "an inner vertical ring past the extent",
            framed(json!({"inset": edge - height + 1.0, "gap": 0.0, "rings": [vertical.clone(), {}]})),
            false,
        ),
        (
            "an inner corners ring at the extent",
            framed(json!({"inset": edge - height, "gap": 0.0, "rings": [corners.clone(), {}]})),
            true,
        ),
        (
            "an inner corners ring past the extent",
            framed(json!({"inset": edge - height + 1.0, "gap": 0.0, "rings": [corners.clone(), {}]})),
            false,
        ),
        (
            "a vertical ring beside a ring of text",
            framed(json!({"inset": 0.0, "rings": [vertical.clone(), ring.clone()]})),
            false,
        ),
        (
            "two corners rings",
            framed(json!({"inset": 0.0, "rings": [corners.clone(), corners.clone()]})),
            false,
        ),
        (
            "a vertical ring of the most characters",
            framed(json!({"rings": [{"fit": "spread", "vertical": "|".repeat(MAX_FRAME_GLYPHS)}]})),
            true,
        ),
        (
            "a vertical ring of a character more",
            framed(json!({"rings": [{"fit": "spread", "vertical": "|".repeat(MAX_FRAME_GLYPHS + 1)}]})),
            false,
        ),
        (
            "corners of a character more, the four together",
            framed(
                json!({"rings": [{"fit": "spread", "corners": ["+".repeat(MAX_FRAME_GLYPHS - 2), "+", "+", "+"]}]}),
            ),
            false,
        ),
        // The rectangle the ring is laid round (D5).
        (
            "a section to the extent",
            section([4000.0, 0.0], [4192.0, 10.0]),
            true,
        ),
        (
            "a section past the extent",
            section([4000.0, 0.0], [4193.0, 10.0]),
            false,
        ),
        (
            "a section's offset and size alone past the extent",
            section([f64::from(EXTENT), 0.0], [f64::from(EXTENT), 10.0]),
            false,
        ),
        (
            "ten characters to the extent",
            boxed(&"M".repeat(10), across * 0.999),
            true,
        ),
        (
            "ten characters past the extent",
            boxed(&"M".repeat(10), across * 1.001),
            false,
        ),
        (
            "ten tabs past the extent",
            boxed(&"\t".repeat(10), across / 8.0 * 1.001),
            false,
        ),
        (
            "eleven lines to the extent",
            boxed(&"a\n".repeat(10), down * 0.999),
            true,
        ),
        (
            "eleven lines past the extent",
            boxed(&"a\n".repeat(10), down * 1.001),
            false,
        ),
        // The review's probes (#378).
        (
            "a 30,000-line section",
            grown("a\n".repeat(30_000), "bottom"),
            false,
        ),
        ("a 30,000-character line", grown("M".repeat(30_000), "top"), false),
        (
            "an inner vertical ring the bound read no height for",
            framed(
                json!({"inset": 0.0, "gap": 0.0, "rings": [{"fit": "repeat", "size": 1.0, "vertical": "|"}, ring.clone()]}),
            ),
            false,
        ),
        (
            "an inner corners ring the bound read no height for",
            framed(
                json!({"inset": 0.0, "gap": 0.0, "rings": [{"fit": "repeat", "size": 1.0, "corners": ["+", "+", "+", "+"]}, ring.clone()]}),
            ),
            false,
        ),
        // Inside where it lies, outside for its work (ruling B47.3).
        ("the ellipse of one ring of vertical alone", ellipse(1), false),
        ("the ellipse of four rings of vertical alone", ellipse(4), false),
        // A default ignorable a face maps an em wide, which the shaper lays
        // as a glyph at no advance (the review of #378): 6,191 glyphs laid,
        // 41 copies, and every glyph of a copy is one the bound counts.
        (
            "a ring of `·` and 150 U+180E",
            one_node(json!({
                "position": [-350.0, -350.0],
                "min_size": [700.0, 700.0],
                "shape": "ellipse",
                "frame": {"inset": 0.0, "gap": 0.0, "rings": [
                    {"fit": "repeat", "size": 0.25, "spans": [{"text": format!("·{}", "\u{180E}".repeat(150))}]},
                ]},
            })),
            false,
        ),
        // A path is drawn from the rectangles of its ends.
        (
            "a connector from a node its section draws past the extent",
            json!({"nodes": [
                node(1, None, json!({"min_size": [1.0, 1.0], "sections": [{"size": 4096.0, "spans": [{"text": "a\n".repeat(30_000)}]}]})),
                node(2, Some(1), json!({"position": [-6000.0, 0.0], "connector": {"fit": "repeat", "size": 0.5, "spans": [{"text": "·"}]}})),
            ]}),
            false,
        ),
    ];
    cases
        .into_iter()
        .map(|(what, map, inside)| (what.to_string(), map, inside))
        .collect()
}

/// The bound is on what a map's work grows with — its coordinates, its
/// rings of text, its units — and so on where a node is drawn and how far
/// out a frame's rings lie (rulings B47.1, B47.2; [`bound_cases`]). The
/// loader holds an `inset`, a `gap`, an `offset` and a `min_size` to the
/// canvas bound (#364) and a text to its bytes, but a ring that far out is
/// past what the cap of a placement (R41) bounds the work of: the cap
/// bounds its glyphs, and far out each glyph reads its path a thousand
/// times (`test_every_repeat_ring_the_bound_admits_fits_the_share`).
///
/// Controls, each run and seen red, the cases each names: with no frame's
/// outline held (`outline_near`) — #370's carve-out — the nine past the
/// extent or at the canvas bound by an `inset`, a `gap` or an inner ring;
/// with it a unit wider, the five a unit past it; with the inner rings'
/// line heights not counted, the three inner rings past the extent; with
/// them counted for a ring that lays no glyph too, "two gaps at the extent"
/// and "an empty inner ring at the extent"; with a frame's own `gap` read
/// and not its defaults', "a default gap past the extent"; with the
/// rectangle read from `min_size` alone, as before ruling B47.2, the eight
/// it draws past the extent — both sections, the ten characters, tabs and
/// lines, both of the review's sections and the connector; with a node's
/// own rectangle not held, the four with no frame among them; with no line
/// height for a ring of `vertical` or `corners` alone, "an inner vertical
/// ring past the extent" and its corners twin; with those texts not counted
/// as text, the five with a second ring of text or one too long, the
/// review's inner corners ring among them; with the widest advance read as
/// an em, the ten characters and the ten tabs past the extent; with a tab
/// read as one character, the tabs; with no line height in a box, "eleven
/// lines past the extent"; with no `Repeat` ring's work bounded (ruling
/// B47.3), "the ellipse of one ring of vertical alone" and "a ring of `·`
/// and 150 U+180E"; with a copy's glyphs counted as those that advance, the
/// latter; with the most glyphs halved, or a ring's `spacing` not read, "an
/// inner vertical ring at the extent". The review's probes held outside by
/// more than one rule go red with them together: its inner vertical ring
/// and the ellipse of one with neither the texts by direction nor the work
/// bounded, the ellipse of four with neither those texts' line heights nor
/// their count nor the work.
#[test]
fn test_the_projection_bound_holds_a_nodes_drawn_rectangle_and_a_frames_outline() {
    // Every case read, and every one the bound gets wrong named, whichever
    // text of it shapes past its ceiling.
    let read = |doc: &crate::document::ids::Document| (within_bound(doc), lies_within(doc));
    let wrong: Vec<String> = bound_cases()
        .into_iter()
        .filter(|(_, map, inside)| read(&load_map(map.clone())) != (*inside, *inside))
        .map(|(what, _, inside)| format!("{what} (inside: {inside})"))
        .collect();
    assert!(wrong.is_empty(), "the bound reads these wrong: {wrong:#?}");
}

/// How many rings and nodes [`rings_within_the_extent`] read, and the
/// furthest any reached past the origin.
#[derive(Default)]
struct Reached {
    rings: usize,
    nodes: usize,
    furthest: f32,
}

/// The end-to-end property of the bound (rulings B47.2, B47.3), read from
/// the projection: every node of `p` is drawn within `EXTENT`; every ring's
/// ink lies within `EXTENT` and its own line height twice — its outline is
/// within `EXTENT`, its glyphs stand on it a line high, and a glyph's ink
/// may stand past its line (a `|` round an ellipse at the extent inked 0.61
/// past its outline, a line of 0.6), which the second line holds and still
/// sets a ring at the extent apart from one past it, which the bound's
/// probes put 10⁸ out; and every `Repeat` ring lays no more glyphs than
/// [`repeat_glyphs`] read for it. Where the rings lie, what the bound reads
/// of a frame (`outline_reach`) and of a node (`drawn_bound`) is not
/// consulted. Adds what it read to `reached`; `Err` names the first node
/// or ring past it.
fn rings_within_the_extent(p: &Projected, reached: &mut Reached) -> Result<(), String> {
    use crate::projection::state::UnitBody;
    let within = |near: glam::Vec2, far: glam::Vec2, slack: f32| {
        let most = EXTENT + slack;
        near.is_finite() && far.is_finite() && near.min_element() >= -most && far.max_element() <= most
    };
    for (id, n) in &p.projector.nodes {
        reached.nodes += 1;
        reached.furthest = reached
            .furthest
            .max(n.rect.max().max_element())
            .max(-n.rect.origin.min_element());
        if !within(n.rect.origin, n.rect.max(), 0.0) {
            return Err(format!("node {id:?} is drawn at {:?}", n.rect));
        }
    }
    for (id, unit) in &p.projector.units {
        let UnitBody::Ring(ring) = &unit.body else {
            continue;
        };
        let (Some(ink), Some(placed)) = (ring.ink, ring.flow.placed.as_ref()) else {
            continue;
        };
        reached.rings += 1;
        reached.furthest = reached
            .furthest
            .max(ink.max().max_element())
            .max(-ink.origin.min_element());
        if !within(ink.origin, ink.max(), 2.0 * placed.run.line_height) {
            return Err(format!(
                "ring {id:?} is inked at {ink:?}, its line {} high",
                placed.run.line_height
            ));
        }
        // No more glyphs than the bound read for a `Repeat` ring.
        let bound = ring
            .frame
            .and_then(|frame| repeat_glyphs(p.doc.tree(), frame, *id));
        if let Some(bound) = bound.filter(|&bound| placed.placed.glyphs.len() > bound) {
            return Err(format!(
                "ring {id:?} lays {} glyphs, its bound {bound}",
                placed.placed.glyphs.len()
            ));
        }
    }
    Ok(())
}

/// Every map of the bound's cases ([`bound_cases`]) and of the reach's
/// ([`reach_cases`]) that the bound admits, projected, draws every node
/// within `EXTENT` and every ring's ink within `EXTENT` and its own line
/// height, twice for ink past its line ([`rings_within_the_extent`];
/// ruling B47.2), and lays each ring within the work the bound read for it
/// — a `Repeat` ring no more glyphs than its bound and no more steps than
/// `RING_STEPS_A_GLYPH` a glyph of it and `RING_SETUP_STEPS`, a frame laid
/// by halves no more than `FRAME_STEPS_A_LAY` ([`rings_within_their_work`],
/// which every check of a fuzz run makes too; ruling B47.3). The grid of the
/// densest rings is held to the same where it is projected
/// (`test_every_repeat_ring_the_bound_admits_fits_the_share`). The
/// review's probes are among the cases, each outside, so each is held to
/// it only as a control lets it in. Some ring reaches the extent's last
/// hundredth, so the property is read where it can fail.
///
/// Controls, each run and seen red, the maps each names: with the bound
/// reading the rectangle from `min_size` alone, six it then admits —
/// "a 30,000-line section", a node drawn 147,416,300 high, the review's
/// 30,000-character line, 110,952,560 across, the connector from the
/// first, both sections and "eleven lines past the extent"; with a node's
/// own rectangle not held, that connector and those lines; with no line
/// height in a box, those lines; with no frame's outline held
/// (`outline_near`, #370's carve-out), the four with a ring inked 7·10⁸
/// out; with a frame's own `gap` read and not its defaults', "a default
/// gap past the extent"; with the bound a unit wider, "a section past the
/// extent", a node drawn 8,193 across; with no reach in a `Repeat` ring's
/// perimeter, "an inner vertical ring at the extent", 14 glyphs laid of 5
/// bounded; with a copy's glyphs counted as those that advance, "a ring of
/// `·` and 150 U+180E", 6,191 glyphs laid of 71 bounded, on both
/// properties.
#[test]
fn test_every_ring_the_bound_admits_lies_within_the_extent() {
    let maps = bound_cases().into_iter().map(|(what, map, _)| (what, map)).chain(
        reach_cases()
            .into_iter()
            .map(|(what, map)| (what.to_string(), map)),
    );
    let mut reached = Reached::default();
    let mut admitted = 0;
    // Every map admitted read, and every one drawn past the extent named.
    let mut past = Vec::new();
    for (what, map) in maps {
        let doc = load_map(map);
        if !within_bound(&doc) {
            continue;
        }
        admitted += 1;
        count_lays_afresh();
        let p = Projected::new(doc);
        if let Err(why) = rings_within_the_extent(&p, &mut reached) {
            past.push(format!("{what}: {why}"));
        }
        if let Err(why) = rings_within_their_work(&p) {
            past.push(format!("{what}: {why}"));
        }
    }
    assert!(past.is_empty(), "admitted, and drawn past the extent: {past:#?}");
    eprintln!(
        "{admitted} maps admitted: {} nodes and {} rings, the furthest {} out",
        reached.nodes, reached.rings, reached.furthest
    );
    assert!(
        reached.rings >= 10 && reached.furthest >= EXTENT * 0.99,
        "the property is read at the extent: {} rings, the furthest {} out",
        reached.rings,
        reached.furthest
    );
}

/// A map of one node `across` wide and high, of `shape`, its frame one
/// `ring` `inset` out.
fn ringed(across: f64, shape: &serde_json::Value, inset: f64, ring: &serde_json::Value) -> serde_json::Value {
    one_node(json!({
        "min_size": [across, across],
        "shape": shape,
        "frame": {"inset": inset, "gap": 0.0, "rings": [ring.clone()]},
    }))
}

/// The densest `Repeat` rings the bound admits (rulings B47.3, B47.4),
/// each at the edge of [`MOST_RING_GLYPHS`]: `(name, map, the same ring a
/// unit further out)`. The edge is found where the test runs, not pinned:
/// the largest whole node, up to the row's, that the bound admits the ring
/// round at all, then the furthest whole `inset` it admits round that
/// (`edge`). `·` at a quarter of a node 1 across, the least size, round an
/// ellipse, a sharp and a rounded rectangle; `MANDALA ` the same way round
/// an ellipse; `*` at a twentieth of a node up to 1,000 across; `·` spaced,
/// and a ring of `|` laid by direction spaced, whose `spacing` is what
/// bounds their glyphs; `—` spaced at a quarter of a node up to 1,000
/// across, which steps by a hair of ink where the outline runs steep
/// (`least_steps`), and a ring of `-` laid by direction round a sharp
/// rectangle up to 1,000 across, whose runs step by less than its advance;
/// and the two of a fallback face the sweeps found most steps a glyph in
/// (`RING_STEPS_A_GLYPH`): `🌸·` at a quarter of a node up to 1,000 across,
/// and `·\u{200B}`, whose U+200B the shaper hides and the bound reads as
/// stepping nothing; and `🌸·` round a sharp rectangle as large, which took
/// the most steps in search of its push (`RING_SEARCH_STEPS`). Every row is of text the compiled faces draw, so each
/// edge lies where it does on every host.
fn densest_admitted_rings() -> Vec<(String, serde_json::Value, serde_json::Value)> {
    let ellipse = json!("ellipse");
    let dots = json!({"fit": "repeat", "size": 0.25, "spans": [{"text": "·"}]});
    let blossom = json!({"fit": "repeat", "size": 0.25, "spans": [{"text": "🌸·"}]});
    let rows = [
        ("`·` round an ellipse", 1.0, ellipse.clone(), dots.clone()),
        (
            "`·` round a sharp rectangle",
            1.0,
            json!({"rectangle": {"radius": 0}}),
            dots.clone(),
        ),
        (
            "`·` round a rounded rectangle",
            1.0,
            json!({"rectangle": {"radius": 30}}),
            dots,
        ),
        (
            "`MANDALA ` round an ellipse",
            1.0,
            ellipse.clone(),
            json!({"fit": "repeat", "size": 0.25, "spans": [{"text": "MANDALA "}]}),
        ),
        (
            "`*` round an ellipse",
            1000.0,
            ellipse.clone(),
            json!({"fit": "repeat", "size": 0.05, "spans": [{"text": "*"}]}),
        ),
        (
            "`·` spaced round an ellipse",
            1.0,
            ellipse.clone(),
            json!({"fit": "repeat", "size": 0.25, "spacing": 0.3, "spans": [{"text": "·"}]}),
        ),
        (
            "a ring of `|` by direction, spaced, round an ellipse",
            1.0,
            ellipse.clone(),
            json!({"fit": "repeat", "size": 0.25, "spacing": 2.0, "vertical": "|"}),
        ),
        (
            "`—` spaced round an ellipse",
            1000.0,
            ellipse.clone(),
            json!({"fit": "repeat", "size": 0.25, "spacing": 1.0, "spans": [{"text": "—"}]}),
        ),
        (
            "a ring of `-` by direction, spaced, round a sharp rectangle",
            1000.0,
            json!({"rectangle": {"radius": 0}}),
            json!({"fit": "repeat", "size": 0.25, "spacing": 2.0, "vertical": "-"}),
        ),
        ("`🌸·` round an ellipse", 1000.0, ellipse.clone(), blossom.clone()),
        (
            "`🌸·` round a sharp rectangle",
            1000.0,
            json!({"rectangle": {"radius": 0}}),
            blossom,
        ),
        (
            "`·\\u{200B}` round an ellipse",
            1000.0,
            ellipse,
            json!({"fit": "repeat", "size": 0.05, "spans": [{"text": "·\u{200B}"}]}),
        ),
    ];
    rows.into_iter()
        .map(|(name, most_across, shape, ring)| {
            let inside =
                |across: f64, inset: f64| within_bound(&load_map(ringed(across, &shape, inset, &ring)));
            assert!(inside(1.0, 0.0), "{name}: outside round a node 1 across");
            let across = edge(1.0, most_across, |across| inside(across, 0.0));
            let inset = edge(0.0, f64::from(EXTENT), |inset| inside(across, inset));
            (
                format!("{name} {across} across, {inset} out"),
                ringed(across, &shape, inset, &ring),
                ringed(across, &shape, inset + 1.0, &ring),
            )
        })
        .collect()
}

/// The largest whole `x` from `least` to `most` for which `inside` holds,
/// where it holds at `least`: a bisection, so where `inside` is not
/// monotone it is some whole `x` that holds with `x + 1` not, or `most`.
/// O(log(most − least)) calls of `inside`.
fn edge(least: f64, most: f64, inside: impl Fn(f64) -> bool) -> f64 {
    if inside(most) {
        return most;
    }
    let (mut lo, mut hi) = (least, most);
    while hi - lo > 1.0 {
        let mid = ((lo + hi) / 2.0).floor();
        if inside(mid) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lo
}

/// The maps the review of #378 measured under ASan, inside the bound before
/// ruling B47.3, each a `Repeat` ring laid to or near the cap, and its time
/// of a check (`cargo fuzz run load_raw <file> -- -runs=1`).
fn measured_rings() -> Vec<(&'static str, serde_json::Value)> {
    let ellipse = json!("ellipse");
    let dots = json!({"fit": "repeat", "size": 0.25, "spans": [{"text": "·"}]});
    let bars = json!({"fit": "repeat", "size": 0.25, "vertical": "|"});
    let extent = f64::from(EXTENT) - 1.0;
    vec![
        (
            "dots round an ellipse out to the extent, 5.9 s",
            ringed(1.0, &ellipse, extent, &dots),
        ),
        (
            "a ring of `|` out to the extent, 66 s",
            ringed(1.0, &ellipse, extent, &bars),
        ),
        (
            "the review's 8,000 ellipse, one 1e-6 ring of `|`, 64 s",
            one_node(json!({
                "position": [-4000.0, -4000.0],
                "min_size": [8000.0, 8000.0],
                "shape": "ellipse",
                "frame": {"inset": 0.0, "gap": 0.0, "rings": [{"fit": "repeat", "size": 0.000001, "vertical": "|"}]},
            })),
        ),
        (
            "dots 1,300 out, 52,210 glyphs, 40 s",
            ringed(1.0, &ellipse, 1300.0, &dots),
        ),
        (
            "a ring of `|` 3,050 out, 118 s",
            ringed(1.0, &ellipse, 3050.0, &bars),
        ),
    ]
}

/// The bound's arithmetic (ruling B47.3): a ring of [`MOST_RING_GLYPHS`]
/// glyphs, at [`RING_STEPS_A_GLYPH`] a glyph and [`RING_SETUP_STEPS`], laid
/// [`RING_LAYS_A_CHECK`] times, fits `INPUT_STEPS`, and one of a glyph more
/// does not.
#[test]
fn test_the_most_ring_glyphs_fill_the_inputs_share() {
    let lays = |glyphs: usize| RING_LAYS_A_CHECK * (RING_STEPS_A_GLYPH * glyphs + RING_SETUP_STEPS);
    assert!(
        lays(MOST_RING_GLYPHS) <= INPUT_STEPS,
        "{} steps",
        lays(MOST_RING_GLYPHS)
    );
    assert!(
        lays(MOST_RING_GLYPHS + 1) > INPUT_STEPS,
        "{} steps",
        lays(MOST_RING_GLYPHS + 1)
    );
}

/// The check's after-edit read of the work bound's property (ruling
/// B47.4): a map the bound admits, whose check's edit keeps it inside the
/// bound and lays its ring again, is held to its work after the edit as
/// before it (`updated`, `laid_within`). The map is a ring of `🌸·` at a
/// quarter of an ellipse 1,000 across, at the furthest whole `inset` the
/// bound admits it (`edge`, found where the test runs; the emoji face is a
/// compiled one), and bare nodes, whose count seeds the check's choices. What
/// a count leads to changes with every edit the check learns, so the test
/// looks for it: the first count, of at most `COUNTS`, whose check changes
/// the ring and lays it again. The check projects that map (one projected,
/// none skipped, cut short or left), and no count's check fails.
/// `LAID_AFTER` holds what the property itself recorded
/// at its read after the check's last change — `updated`'s after-edit read
/// of the transaction's commit or cancel, which lays the ring again too:
/// a lay of the ring heavy enough that a quarter of the rate would refuse
/// it.
///
/// Controls, run and seen red: with `updated`'s after-edit call alone at a
/// quarter of the rate (reading four times the steps laid), the check
/// fails at 26 bare nodes, "took 111788 glyph steps, past the 46208 its own
/// bound allows it"; with that call removed, and with `laid_within` returning
/// the steps without calling the property, "no after-edit read saw the ring
/// laid again", every count's `Some(0)`.
#[test]
fn test_the_ring_an_edit_lays_again_is_held_to_its_work() {
    use crate::projection::tests::projection_fuzz::{projection_left, LAID_AFTER};
    /// One in nine of the first 64 lays the ring again so.
    const COUNTS: u64 = 256;
    let map = |inset: f64, bare: u64| {
        let mut nodes = vec![json!({
            "id": 1,
            "position": [0.0, 0.0],
            "min_size": [1000.0, 1000.0],
            "shape": "ellipse",
            "frame": {"inset": inset, "gap": 0.0, "rings": [{"fit": "repeat", "size": 0.25, "spans": [{"text": "🌸·"}]}]},
        })];
        // The bare nodes set the arena's length the check's choices are
        // seeded by.
        for id in 2..2 + bare {
            nodes.push(json!({"id": id, "position": [10.0, 10.0]}));
        }
        let text = serde_json::to_string(
            &json!({"format": 1, "name": "an edit that lays a ring again", "nodes": nodes}),
        )
        .expect("the map serializes");
        crate::document::format::load(&text).expect("the map loads")
    };
    let inset = edge(0.0, f64::from(EXTENT), |inset| within_bound(&map(inset, 0)));
    let quarter = RING_STEPS_A_GLYPH / 4 * MOST_RING_GLYPHS + RING_SETUP_STEPS;
    let mut seen = Vec::new();
    for bare in 0..COUNTS {
        let doc = map(inset, bare);
        assert!(within_bound(&doc), "the map is inside the bound");
        // The counts are this thread's: exactly what this check adds.
        let ((projected, skipped, cut), left) = (projection_counts(), projection_left());
        check_projects(&doc).unwrap_or_else(|why| panic!("{bare} bare nodes: the check: {why}"));
        let ((projected_now, skipped_now, cut_now), left_now) = (projection_counts(), projection_left());
        let laid = LAID_AFTER.with(std::cell::Cell::get);
        if laid.is_some_and(|steps| steps > quarter) {
            assert_eq!(
                (
                    projected_now - projected,
                    skipped_now - skipped,
                    cut_now - cut,
                    left_now - left
                ),
                (1, 0, 0, 0),
                "the map is projected through its edit"
            );
            return;
        }
        seen.push(laid);
    }
    panic!(
        "no after-edit read saw the ring laid again past a quarter of the rate, {quarter} steps: {seen:?}"
    );
}

/// Every one of the densest `Repeat` rings the bound admits
/// ([`densest_admitted_rings`]), projected, lays no more glyphs than the
/// bound read for it and takes no more than [`RING_STEPS_A_GLYPH`] a glyph
/// of that and [`RING_SETUP_STEPS`] (`LAST_RING`, `LAST_DIRECTIONAL`;
/// ruling B47.3), as every check of a fuzz run holds it
/// ([`rings_within_their_work`]), and draws within the extent
/// ([`rings_within_the_extent`]); each a unit further out is outside. The
/// rings the review measured under ASan ([`measured_rings`]) and the
/// three loader findings of a ring far out are outside, so none is laid.
///
/// One of them, `🌸·` round a sharp rectangle, is pushed out to clear it,
/// and laid several times for that (#400): what its lays took together is
/// held to `RING_SEARCH_STEPS` by the same property.
///
/// Under ASan (`cargo fuzz run load_raw <file> -- -runs=1`, the load
/// average some 3), against `FUZZ_TIMEOUT_SECONDS`, 20 s, each input's run
/// as libFuzzer reports it: `🌸·` round an ellipse 1,000 across, the most
/// steps a lay, 0.73 s; `—` spaced round one 32 across, 0.21 s; `·` round
/// an ellipse, 0.07 s.
///
/// Controls, each run and seen red: with no `Repeat` ring's work bounded,
/// every measured ring inside; with the most glyphs halved, `MANDALA ` a
/// unit further out refused for 54 glyphs, not past the 99 the edge was
/// found against; with a ring's `spacing` not read, the ring of `|`
/// outside round a node 1 across; with a ring by direction stepped by its
/// advance, the ring of `-`, found 611 out round a node 1,000 across,
/// laying 116 glyphs of 99 bounded; with a copy's least steps doubled, `·`
/// round an ellipse, 2 out, 101 of 88; with every cluster stepped by its
/// advance, as the bound read it before ruling B47.4, `—`, 1,959 out,
/// 459 of 99; with a quarter of `RING_STEPS_A_GLYPH`, `—` spaced round an
/// ellipse 1,000 across, 344 out, 47,370 steps a lay of 46,400 allowed;
/// with a quarter of it held here, `🌸·`, 32,861 steps against 96 a glyph
/// of 99 and 8,192, and in the check's own property, 32,861 of 17,696; with
/// half of `RING_SEARCH_STEPS`, `🌸·` round a sharp rectangle, 101,894
/// steps in search of its push of 84,269; with
/// no reach in a ring's perimeter, the dots out to the extent and 1,300 out
/// inside. With no `RING_STEP_SLACK` no ring here lays past its bound: the
/// slack is held by the sweeps it is stated from and by every check's
/// property.
#[test]
fn test_every_repeat_ring_the_bound_admits_fits_the_share() {
    use crate::flow::{LAST_DIRECTIONAL, LAST_RING};
    let findings: [(&str, &[u8]); 3] = [
        (
            "the finding of #374",
            include_bytes!(
                "../../document/tests/fuzz_findings/a_ring_too_far_out_to_project_in_time.mandala.json"
            ),
        ),
        (
            "the finding of #375",
            include_bytes!(
                "../../document/tests/fuzz_findings/a_ring_spaced_too_far_out_to_project_in_time.mandala.json"
            ),
        ),
        (
            "the finding of #382",
            include_bytes!(
                "../../document/tests/fuzz_findings/a_ring_unspaced_too_far_out_to_project_in_time.mandala.json"
            ),
        ),
    ];
    let mut outside: Vec<(String, crate::document::ids::Document)> = measured_rings()
        .into_iter()
        .map(|(what, map)| (what.to_string(), load_map(map)))
        .collect();
    for (what, bytes) in findings {
        let text = std::str::from_utf8(bytes).expect("the finding is text");
        outside.push((
            what.to_string(),
            crate::document::format::load(text).expect("the finding loads"),
        ));
    }
    let admitted: Vec<String> = outside
        .iter()
        .filter(|(_, doc)| within_bound(doc))
        .map(|(what, _)| what.clone())
        .collect();
    assert!(admitted.is_empty(), "inside the bound: {admitted:?}");
    let grid = densest_admitted_rings();
    let mut reached = Reached::default();
    let mut searched = 0;
    for (what, map, further) in &grid {
        // The edge is the work bound's, not the extent's: a unit further
        // out the ring may lay more than `MOST_RING_GLYPHS`.
        let further = load_map(further.clone());
        assert!(!within_bound(&further), "{what}, a unit further out, is inside");
        let further_frame = further
            .tree()
            .descendants()
            .find(|&id| matches!(further.tree().arena()[id].get(), DocElement::Frame(_)))
            .unwrap_or_else(|| panic!("{what}: a frame"));
        let further_ring = further_frame
            .children(further.tree().arena())
            .next()
            .unwrap_or_else(|| panic!("{what}: a ring"));
        let further_glyphs = repeat_glyphs(further.tree(), further_frame, further_ring);
        assert!(
            further_glyphs.is_some_and(|glyphs| glyphs > MOST_RING_GLYPHS),
            "{what}, a unit further out, is outside for {further_glyphs:?} glyphs, not past {MOST_RING_GLYPHS}"
        );
        let doc = load_map(map.clone());
        assert!(within_bound(&doc), "{what} is outside");
        let frame = doc
            .tree()
            .descendants()
            .find(|&id| matches!(doc.tree().arena()[id].get(), DocElement::Frame(_)))
            .unwrap_or_else(|| panic!("{what}: a frame"));
        let ring = frame
            .children(doc.tree().arena())
            .next()
            .unwrap_or_else(|| panic!("{what}: a ring"));
        let bound =
            repeat_glyphs(doc.tree(), frame, ring).unwrap_or_else(|| panic!("{what}: a `Repeat` ring"));
        LAST_RING.with(|last| last.set(None));
        LAST_DIRECTIONAL.with(|last| last.set(None));
        count_lays_afresh();
        let projected = Projected::new(doc);
        rings_within_the_extent(&projected, &mut reached).unwrap_or_else(|why| panic!("{what}: {why}"));
        // What every check of a fuzz run holds the ring to.
        rings_within_their_work(&projected).unwrap_or_else(|why| panic!("{what}: {why}"));
        drop(projected);
        let (placed, spent) = LAST_RING
            .with(std::cell::Cell::get)
            .map(|ring| (ring.placed, ring.spent))
            .or_else(|| LAST_DIRECTIONAL.with(std::cell::Cell::get))
            .unwrap_or_else(|| panic!("{what}: a ring is laid"));
        eprintln!("{what}: {placed} glyphs of {bound} bounded, {spent} steps");
        assert!(bound <= MOST_RING_GLYPHS, "{what}: {bound} glyphs bounded");
        assert!(placed <= bound, "{what}: {placed} glyphs laid, {bound} bounded");
        assert!(
            spent <= RING_STEPS_A_GLYPH * bound + RING_SETUP_STEPS,
            "{what}: {spent} steps, past {RING_STEPS_A_GLYPH} a glyph of {bound} and {RING_SETUP_STEPS}"
        );
        let search = crate::flow::MOST_RING_SEARCH.with(std::cell::Cell::get);
        searched = searched.max(search);
    }
    eprintln!("the most steps in search of a push: {searched}");
    assert!(
        searched > 2 * (RING_STEPS_A_GLYPH * MOST_RING_GLYPHS + RING_SETUP_STEPS),
        "a ring searched for its push took {searched} steps, no more than two lays may"
    );
}

/// A map of one ellipse node `across` wide and high, about the origin, its
/// frame one ring of `text` laid `fit` at `size`, with `sides` its side
/// ornament where it has one.
fn framed_text(
    across: f64,
    fit: serde_json::Value,
    size: f64,
    text: &str,
    sides: Option<&str>,
) -> serde_json::Value {
    let mut ring = json!({"fit": fit, "size": size, "spans": [{"text": text}]});
    if let Some(sides) = sides {
        ring["sides"] = json!({"content": sides});
    }
    one_node(json!({
        "position": [-across / 2.0, -across / 2.0],
        "min_size": [across, across],
        "shape": "ellipse",
        "frame": {"inset": 0.0, "gap": 0.0, "rings": [ring]},
    }))
}

/// Text of `n` characters, `pattern` repeated.
fn text_of(pattern: &str, n: usize) -> String {
    pattern.chars().cycle().take(n).collect()
}

/// The frames laid by halves the bound admitted before ruling B47.3 held a
/// frame's work to the lays a check makes, each measured under ASan, its
/// time of a check (`cargo fuzz run load_raw <file> -- -runs=1`), three
/// lays: an ornament of 60 characters on 80 letters laid `fit`, and on 151
/// characters of seven scripts laid `once`, round an ellipse 1,000 across.
/// The times are of the texts then measured, which held ideographs, Arabic
/// and an emoji no compiled face draws; these hold as many scripts, each
/// drawn by a compiled face.
fn measured_frames() -> Vec<(&'static str, serde_json::Value)> {
    let heavy = text_of("✦क🌸Aא", 60);
    vec![
        (
            "80 letters `fit`, a 60-character ornament, 18.4 s",
            framed_text(
                1000.0,
                json!({"fit": {"min": 0.25, "max": 4.0}}),
                0.05,
                &text_of("MANDALA mindmap glyph ring text ", 80),
                Some(&heavy),
            ),
        ),
        (
            "151 characters of seven scripts `once`, a 60-character ornament, 6.0 s",
            framed_text(
                1000.0,
                json!({"once": {"filler": "·"}}),
                0.05,
                &text_of("Aאक🌸𓀀 Ωж", 151),
                Some(&heavy),
            ),
        ),
    ]
}

/// The densest frames laid by halves the bound admits (ruling B47.3), by
/// the steps their lay took in the sweep `FRAME_STEPS_A_GLYPH` is stated
/// from: 151 letters `spread` round an ellipse 1,000 across, the most steps
/// a lay; and 40 letters `spread` with a `✦` round one 100 across, the
/// nearest its bound. (151 characters of seven scripts `once` with a `✦`,
/// the slowest the sweep found, is excluded since #387: no one face draws
/// its seven scripts, so its side shapings may pay `.notdef` passes the
/// bound does not count — [`seven_scripts_with_sides`].)
fn densest_admitted_frames() -> Vec<(&'static str, serde_json::Value)> {
    let latin = text_of("MANDALA mindmap glyph ring text ", 151);
    vec![
        (
            "151 letters `spread`, 1,000 across",
            framed_text(1000.0, json!("spread"), 0.05, &latin, None),
        ),
        (
            "40 letters `spread`, a `✦`, 100 across",
            framed_text(
                100.0,
                json!("spread"),
                0.5,
                &text_of("MANDALA mindmap glyph ring text ", 40),
                Some("✦"),
            ),
        ),
    ]
}

/// 151 characters of seven scripts `once` with a `✦` round an ellipse 100
/// across: the slowest frame the sweep `FRAME_STEPS_A_GLYPH` is stated
/// from found the bound to admit, most of its time shaping its text in the
/// faces its scripts fall back to, which no step counts.
fn seven_scripts_with_sides() -> serde_json::Value {
    framed_text(
        100.0,
        json!({"once": {"filler": "·"}}),
        0.5,
        &text_of("Aאक🌸𓀀 Ωж", 151),
        Some("✦"),
    )
}

/// A frame laid by halves is laid once in each projection a check makes,
/// up to [`RING_LAYS_A_CHECK`], and its work is held to that (ruling
/// B47.3), not to the one lay the flow harnesses budget a frame for. Each
/// measured frame ([`measured_frames`]) took no more than the input's
/// share in one lay, which the old bound admitted it for, and takes more
/// in ten: the bound holds it outside. Each of the densest frames the
/// bound admits ([`densest_admitted_frames`]), projected, takes no more
/// than [`frame_steps`] reckons for it (`LAST_FRAME`) — the rates still
/// hold these two, though not every frame — and ten of its lays fit the
/// share, as every check of a fuzz run holds of every frame it
/// lays ([`rings_within_their_work`]). The seven scripts with a side ornament
/// ([`seven_scripts_with_sides`]) are excluded, the cost of the bound
/// reading a line in one face (#387): with no face that maps all of a
/// text, it cannot tell where a cluster none draws whole would fall, and a
/// frame that may shape such a line again is excluded, not counted.
///
/// Controls, each run and seen red: with no frame's work bounded, the
/// first measured frame inside; with its side ornament's glyphs not
/// counted, the same; with one lay given the whole share, as the flow
/// harnesses give it, the same; with a quarter of
/// `FRAME_STEPS_A_SIDE_GLYPH`, the 40 letters with a `✦` past their bound;
/// with a third of `FRAME_STEPS_A_GLYPH`, the 151 letters past theirs;
/// with a quarter of `FRAME_STEPS_A_LAY` allowed in the check's own
/// property, the 151 letters, 20,853 steps a lay of 11,609 allowed.
#[test]
fn test_every_text_frame_the_bound_admits_fits_the_share() {
    use crate::flow::LAST_FRAME;
    let lay = |doc: crate::document::ids::Document, what: &str| {
        LAST_FRAME.with(|last| last.set(None));
        drop(Projected::new(doc));
        LAST_FRAME
            .with(std::cell::Cell::get)
            .unwrap_or_else(|| panic!("{what}: a frame is laid"))
            .1
    };
    for (k, (what, map)) in measured_frames().into_iter().enumerate() {
        let doc = load_map(map);
        assert!(!lies_within(&doc), "{what}: inside the bound");
        let spent = lay(doc, what);
        eprintln!("{what}: {spent} steps a lay");
        assert!(
            spent <= INPUT_STEPS,
            "{what}: {spent} steps a lay, past the share in one"
        );
        // The first is past the share in ten lays by its counted steps;
        // the second by its time, its shaping in many faces counted by
        // none (see `FRAME_STEPS_A_LAY`).
        if k == 0 {
            assert!(
                RING_LAYS_A_CHECK * spent > INPUT_STEPS,
                "{what}: ten lays of {spent} steps within the share"
            );
        }
    }
    assert!(
        !lies_within(&load_map(seven_scripts_with_sides())),
        "the seven scripts with a side ornament: inside the bound"
    );
    for (what, map) in densest_admitted_frames() {
        let doc = load_map(map);
        assert!(within_bound(&doc), "{what}: outside the bound");
        let frame = doc
            .tree()
            .descendants()
            .find(|&id| matches!(doc.tree().arena()[id].get(), DocElement::Frame(_)))
            .unwrap_or_else(|| panic!("{what}: a frame"));
        let ring = frame
            .children(doc.tree().arena())
            .next()
            .unwrap_or_else(|| panic!("{what}: a ring"));
        let bound = frame_steps(doc.tree(), frame, ring).unwrap_or_else(|| panic!("{what}: laid by halves"));
        LAST_FRAME.with(|last| last.set(None));
        count_lays_afresh();
        let projected = Projected::new(doc);
        // What every check of a fuzz run holds the frame to.
        rings_within_their_work(&projected).unwrap_or_else(|why| panic!("{what}: {why}"));
        drop(projected);
        let spent = LAST_FRAME
            .with(std::cell::Cell::get)
            .unwrap_or_else(|| panic!("{what}: a frame is laid"))
            .1;
        eprintln!("{what}: {spent} steps a lay, {bound} bounded");
        assert!(spent <= bound, "{what}: {spent} steps a lay, {bound} bounded");
        assert!(
            RING_LAYS_A_CHECK * spent <= INPUT_STEPS,
            "{what}: ten lays of {spent} steps past the share"
        );
    }
}

/// A cluster whose advances sum to less than nothing is read as stepping
/// back, as placement steps it (the verification review of #378): a text
/// cluster is a box, and `PathWalk::take` does not floor a box's step, so
/// `least_steps` reads `ab` with its `a` given an advance of three line
/// heights back as stepping that far back, past the `b`'s step on; an
/// ornament's step `take` floors, so `··` so given reads its second `·`
/// alone. A copy whose least step is not more than nothing gains no ground
/// the bound can count, and `glyphs_round` reads the cap for it; a copy
/// that steps on is bounded as its perimeter over its step, with the
/// slack. The runs are shaped with the font lease dropped before any
/// assert, so a failure here poisons nothing.
///
/// Controls, run and seen red: with a text cluster's step floored at
/// nothing, `ab` reads its `b`'s step alone, 12.2 on where it steps 59.8
/// back; with no cap for a step that is not more than nothing, a copy
/// stepping back reads none of its own glyphs, only the 3 past them.
#[test]
fn test_a_cluster_whose_advances_sum_negative_is_read_as_stepping_back() {
    use crate::document::resolve::ResolvedText;
    use crate::document::values::{FontSize, Rgba, Weight};
    use crate::flow::{shape_run, FlowSpan, MAX_PLACED_GLYPHS};
    use crate::font::fonts::{AppFont, FontSystemLease};
    use crate::projection::tests::projection_fuzz::{glyphs_round, least_steps, RING_STEP_SLACK};
    crate::font::fonts::init();
    let style = ResolvedText {
        font: AppFont::Any.into(),
        size: FontSize::Pt(20.0),
        color: Rgba::opaque(255, 255, 255),
        weight: Weight::NORMAL,
        italic: false,
    };
    let (mut text, mut dots) = {
        let mut lease = FontSystemLease::new("a cluster that steps back");
        let shaped = |text: &str, lease: &mut FontSystemLease| {
            let span = FlowSpan {
                text,
                style: &style,
                link: None,
            };
            shape_run(&[span], 1.0, lease)
        };
        (shaped("ab", &mut lease), shaped("··", &mut lease))
    };
    assert_eq!((text.glyphs.len(), dots.glyphs.len()), (2, 2), "two glyphs each");
    let back = -3.0 * text.line_height;
    let b = f64::from(text.glyphs[1].advance.min(text.line_height));
    text.glyphs[0].advance = back;
    let (steps, clusters) = least_steps(&text);
    assert_eq!(clusters, 2);
    assert!(
        (steps - (f64::from(back) + b)).abs() < 1e-3,
        "`ab` with its `a` {back} back read {steps}, not {} + {b}",
        back
    );
    assert!(steps < 0.0, "`ab` steps back, {steps}");
    let second = least_steps(&dots).0 / 2.0;
    dots.glyphs[0].advance = back;
    let (steps, _) = least_steps(&dots);
    assert!(
        (steps - second).abs() < 1e-3,
        "`··` with its first `·` {back} back read {steps}, not the second's {second}"
    );
    assert_eq!(
        glyphs_round(1_000.0, -1.0, 3),
        MAX_PLACED_GLYPHS,
        "a copy stepping back"
    );
    assert_eq!(
        glyphs_round(1_000.0, 0.0, 3),
        MAX_PLACED_GLYPHS,
        "a copy stepping nothing"
    );
    let on = (1_000.0 / 10.0 * RING_STEP_SLACK).ceil() as usize + 3;
    assert_eq!(glyphs_round(1_000.0, 10.0, 3), on, "a copy stepping on");
}

/// A side ornament of default ignorables lays no more glyphs than the bound
/// reads for it (the review of #378; ruling B47.4), on whatever faces the
/// host holds: each ornament a `·` and 20 of one code point of
/// [`DEFAULT_IGNORABLE`] — U+180E, which a face may map an em wide and the
/// shaper hide; U+180F, which on a host whose faces map it the shaper hides
/// and on one whose faces do not it lays as a `.notdef`; U+200B, U+FE0F and
/// a tag; and a Hangul filler and a shorthand format control, which
/// harfrust lays as any other character — round an ellipse 1,000 across,
/// its ring of `MANDALA` laid `spread`. Projected, each ring places no more
/// glyphs than its text's characters and `frame_glyphs`' count of its
/// ornament's. Reading these code points as advancing by nothing is a lower
/// bound on what the shaper lays, so the property holds whether it hides
/// them or lays them: it is not a fact about this host's faces. Every one
/// of the table's code points is read so (`narrowest_char`), and some
/// ornament lays a hundred glyphs and more, so the count is read where it
/// can fail.
///
/// Control, run and seen red on this container, whose Unifont maps U+180E
/// an em wide: with no code point read as advancing by nothing, the
/// ornament of U+180E lays 406 glyphs where the bound reads 7 and 126. On
/// the same fonts less Unifont, as CI's runner has them, the property
/// holds and U+180F's ornament lays 238 glyphs of its bound's cap.
#[test]
fn test_a_side_ornament_of_default_ignorables_lays_within_its_bound() {
    use crate::projection::state::UnitBody;
    use crate::projection::tests::projection_fuzz::{face_metrics, frame_glyphs, DEFAULT_IGNORABLE};
    // Any face: the bound holds whether a host's faces map these code
    // points or not, and U+200B's ornament, hidden on every host, lays a
    // hundred glyphs by itself.
    let _any = crate::util::test_faces::any_face();
    let mut past = Vec::new();
    let mut most = 0;
    for c in [
        '\u{180E}',
        '\u{180F}',
        '\u{200B}',
        '\u{FE0F}',
        '\u{E0041}',
        '\u{3164}',
        '\u{1BCA0}',
    ] {
        let sides = format!("·{}", c.to_string().repeat(20));
        let what = format!("an ornament of U+{:04X}", u32::from(c));
        let doc = load_map(framed_text(
            1000.0,
            json!("spread"),
            0.05,
            "MANDALA",
            Some(&sides),
        ));
        let p = Projected::new(doc);
        let tree = p.doc.tree();
        for (&id, unit) in &p.projector.units {
            let UnitBody::Ring(ring) = &unit.body else {
                continue;
            };
            let Some(frame) = ring.frame else {
                continue;
            };
            let (text, ornament) =
                frame_glyphs(tree, frame, id).unwrap_or_else(|| panic!("{what}: laid by halves"));
            let placed = ring.flow.placed.as_ref().map_or(0, |p| p.placed.glyphs.len());
            eprintln!("{what}: {placed} glyphs laid, {text} of text and {ornament} of its ornament bounded");
            most = most.max(placed.saturating_sub(text));
            if placed > text + ornament {
                past.push(format!(
                    "{what}: {placed} glyphs laid, {text} + {ornament} bounded"
                ));
            }
        }
    }
    assert!(past.is_empty(), "laid past the bound: {past:#?}");
    assert!(most >= 100, "the most an ornament laid was {most} glyphs");
    let faces = face_metrics();
    let mut read = 0;
    for &(first, last) in &DEFAULT_IGNORABLE {
        for c in (first..=last).filter_map(char::from_u32) {
            read += 1;
            assert_eq!(
                faces.narrowest_char(&crate::document::values::FontRef::DEFAULT, c),
                0.0,
                "U+{:04X} read as advancing",
                u32::from(c)
            );
        }
    }
    assert_eq!(
        read, 4_174,
        "the code points of `Default_Ignorable_Code_Point` read"
    );
}

/// The maps the bound's reach is held to by the projection's
/// (`test_the_bound_reads_no_less_reach_than_the_projection_grows_an_outline_by`),
/// each a frame of rings inside its outermost: where their line heights
/// are at their most — rings of a node 5,000 across at its whole size, a
/// `Fit` free to scale up, a size from the map's ring defaults — where
/// they hold no span or a span of no text, where they lay text by
/// direction alone (#324), and where the frame's `inset` and `gap` are the
/// map's defaults'.
fn reach_cases() -> Vec<(&'static str, serde_json::Value)> {
    let big = |frame: serde_json::Value| json!({"nodes": [node(1, None, json!({"min_size": [5000.0, 5000.0], "frame": frame}))]});
    let whole = json!({"size": 1.0, "spans": [{"text": "MANDALA"}]});
    vec![
        (
            "rings at their whole size",
            big(json!({"inset": 3.0, "gap": 2.0, "rings": [whole.clone(), whole.clone(), {}]})),
        ),
        (
            "a fit free to scale up",
            big(json!({"rings": [
                {"fit": {"fit": {"min": 0.5, "max": 4.0}}, "size": 0.5, "spans": [{"text": "A"}]},
                {},
            ]})),
        ),
        (
            "a size from the ring defaults",
            json!({
                "defaults": {"ring": {"size": 1.0}},
                "nodes": [node(1, None, json!({"min_size": [5000.0, 5000.0], "frame": {"rings": [
                    {"spans": [{"text": "MANDALA"}]},
                    {},
                ]}}))],
            }),
        ),
        (
            "empty rings and a span of no text inside",
            big(
                json!({"gap": 5.0, "rings": [{}, {"spans": [{"text": ""}]}, {}, {}, {"spans": [{"text": "·"}]}]}),
            ),
        ),
        (
            "a ring of vertical alone at its whole size",
            big(
                json!({"inset": 3.0, "gap": 2.0, "rings": [{"fit": "repeat", "size": 1.0, "vertical": "|"}, {}]}),
            ),
        ),
        (
            "a ring of corners alone at its whole size",
            big(json!({"inset": 3.0, "gap": 2.0, "rings": [
                {"fit": "repeat", "size": 1.0, "corners": ["+", "+", "+", "+"]},
                {},
            ]})),
        ),
        (
            "an ornament's ring pushed out, at its whole size",
            json!({"nodes": [node(1, None, json!({
                "min_size": [5000.0, 5000.0],
                "shape": {"rectangle": {"radius": 0}},
                "frame": {"rings": [{"fit": "repeat", "size": 1.0, "spans": [{"text": "🌸·"}]}, {}]},
            }))]}),
        ),
        (
            "the inset and the gap the defaults'",
            json!({
                "defaults": {"frame": {"inset": 40.0, "gap": 30.0}},
                "nodes": [node(1, None, json!({"min_size": [100.0, 100.0], "frame": {"rings": [{}, {}, whole.clone()]}}))],
            }),
        ),
    ]
}

/// The bound reads a frame's reach no shorter than the projection grows
/// its outermost ring's outline by (ruling B47.1): its `inset`, its `gap`
/// a ring inside it and those rings' line heights as they were placed
/// (`RingState::extent`), over [`reach_cases`]. Where the ring then lies
/// is held end to end by
/// `test_every_ring_the_bound_admits_lies_within_the_extent`.
///
/// Controls: with the bound counting no ring's line height, red on the
/// rings at their whole size (4,922.2 grown, 7 read); with no line height
/// for a ring of `vertical` or `corners` alone, red on the ring of
/// `vertical` (4,920.2 grown, 5 read); with a frame's own `gap` read and
/// not its defaults', red on the defaults' (100 grown, 40 read).
#[test]
fn test_the_bound_reads_no_less_reach_than_the_projection_grows_an_outline_by() {
    use crate::projection::state::UnitBody;
    use crate::projection::tests::projection_fuzz::outline_reach;
    for (what, map) in reach_cases() {
        let doc = load_map(map);
        let frame = doc
            .tree()
            .descendants()
            .find(|&id| {
                matches!(
                    doc.tree().arena()[id].get(),
                    crate::document::element::DocElement::Frame(_)
                )
            })
            .unwrap_or_else(|| panic!("{what}: a frame"));
        let reach = outline_reach(doc.tree(), frame);
        let projected = Projected::new(doc);
        let mut rings: Vec<_> = projected
            .projector
            .units
            .iter()
            .filter_map(|(&id, unit)| match &unit.body {
                UnitBody::Ring(ring) if ring.frame == Some(frame) => Some((id, ring)),
                _ => None,
            })
            .collect();
        rings.sort_by_key(|(id, _)| *id);
        assert!(rings.len() > 1, "{what}: rings inside its outermost");
        let (_, outermost) = rings[rings.len() - 1];
        let (_, inside) = rings[rings.len() - 2];
        let resolved = &outermost
            .resolved
            .as_ref()
            .unwrap_or_else(|| panic!("{what}: placed"))
            .frame;
        let (heights, count) = inside.extent.unwrap_or_else(|| panic!("{what}: placed inside"));
        let grown =
            f64::from(resolved.inset) + f64::from(heights) + f64::from(count) * f64::from(resolved.gap);
        eprintln!("{what}: grown {grown}, {reach} read");
        // The projection sums in `f32`, which may round a sum up.
        assert!(
            grown <= reach * (1.0 + 4.0 * f64::from(f32::EPSILON)),
            "{what}: the projection grows its outline {grown}, the bound reads {reach}"
        );
    }
}

/// `copies` of the first seed's map (`line_link_beside_connector_1`), a
/// flower for the keycap no compiled face holds, side by side, 3,000
/// apart: a node 5,182.7 above its two children, with a link at the
/// default link size to one of them, beside its connector. The link lays its
/// text once, so that a check reaches the ceiling on its untangling before
/// that on its lines' glyphs (`MAX_LINE_STEPS`), however the line bends.
fn seed_copies(copies: u32) -> crate::document::ids::Document {
    let mut nodes = Vec::new();
    for k in 0..copies {
        let (x, id) = (3000.0 * k as f64 - 3000.0, 10 * k + 10);
        nodes.push(json!({"id": id, "position": [x, 5182.7446],
            "links": [{"to": id + 7, "fit": "once"}]}));
        nodes.push(json!({"id": id + 7, "parent": id, "position": [x, 0.0],
            "sections": [{"channel": 2, "spans": [{"text": "🌸", "size": 12.5}]}, {"channel": 3}, {"channel": 3}]}));
        nodes.push(
            json!({"id": id + 3, "parent": id, "position": [x, 0.0], "sections": [], "frame": {"rings": []},
            "connector": {"spans": []}}),
        );
    }
    load_map(json!({"defaults": {"link": {"size": 0.5}}, "nodes": nodes}))
}

/// What `check_projects` did with `doc`: whether it projected it, and
/// whether it abandoned it as cut short, and the samples `untangle` and
/// `band_room` took.
fn checked(doc: &crate::document::ids::Document) -> (bool, bool, usize) {
    use crate::projection::geometry::UNTANGLE_SAMPLED;
    let (projected0, _, cut0) = projection_counts();
    UNTANGLE_SAMPLED.with(|c| c.set(0));
    check_projects(doc).unwrap();
    let (projected, _, cut) = projection_counts();
    (
        projected > projected0,
        cut > cut0,
        UNTANGLE_SAMPLED.with(std::cell::Cell::get),
    )
}

#[test]
fn test_a_map_whose_untangling_reaches_the_ceiling_is_abandoned_and_counted() {
    // One copy of the first seed's map takes fewer samples in a check than
    // `MAX_UNTANGLE_SAMPLES`, and is projected and checked; three take
    // more, and the check is abandoned when they reach it, counted as cut
    // short and not as projected, and no more samples are taken than the
    // ceiling, nor fewer by more than the lane that would have passed it —
    // here at most three curves at the sampling's cap (#346).
    // The failing inputs are a ceiling of 900,000, which abandons the
    // one copy; samples never taken from it, which projects the three; and
    // samples not counted, though a cut means about the ceiling was
    // sampled.
    for doc in [seed_copies(1), seed_copies(3)] {
        assert!(within_bound(&doc), "precondition: inside the coordinate bound");
    }
    let (projected, cut, taken) = checked(&seed_copies(1));
    assert!(
        projected && !cut && 0 < taken && taken <= MAX_UNTANGLE_SAMPLES,
        "one copy: projected {projected}, cut {cut}, {taken} samples"
    );
    let (projected, cut, taken) = checked(&seed_copies(3));
    assert!(
        !projected && cut && (MAX_UNTANGLE_SAMPLES - 3 * 65_536..=MAX_UNTANGLE_SAMPLES).contains(&taken),
        "three copies: projected {projected}, cut {cut}, {taken} samples"
    );
}

#[test]
fn test_the_untangle_ceiling_is_unset_but_for_a_check() {
    // A test that does not set the harness's ceiling untangles in full:
    // unset on a fresh thread, unset and unmarked again once a check is
    // done — one cut short, and one that panics — and so a frame's
    // ceiling (#400), the lines' (#424) and the shaping's (#383). The failing inputs are any
    // ceiling left set after a check, and a ceiling and its mark cleared
    // only when a check returns.
    use crate::flow::{FRAME_CEILING, FRAME_CUT, LINE_CEILING, LINE_CUT};
    use crate::projection::geometry::{UNTANGLE_CEILING, UNTANGLE_CUT};
    use crate::projection::stages::SHAPE_CEILING;
    let clear = || {
        (
            SHAPE_CEILING.get(),
            (
                UNTANGLE_CEILING.with(std::cell::Cell::get),
                UNTANGLE_CUT.with(std::cell::Cell::get),
            ),
            (
                FRAME_CEILING.with(std::cell::Cell::get),
                FRAME_CUT.with(std::cell::Cell::get),
            ),
            (
                LINE_CEILING.with(std::cell::Cell::get),
                LINE_CUT.with(std::cell::Cell::get),
            ),
        )
    };
    let unset = (None, (None, false), (None, false), (None, false));
    assert_eq!(clear(), unset, "unset on a fresh thread");
    let (_, cut, _) = checked(&seed_copies(3));
    assert!(cut, "precondition: the check was cut short");
    assert_eq!(clear(), unset, "unset after a check cut short");
    let panicked = std::panic::catch_unwind(|| {
        under_ceiling(|| {
            UNTANGLE_CUT.with(|cut| cut.set(true));
            FRAME_CUT.with(|cut| cut.set(true));
            LINE_CUT.with(|cut| cut.set(true));
            assert!(SHAPE_CEILING.get().is_some(), "precondition: a check has one");
            panic!("a check that panics");
        })
    });
    assert!(panicked.is_err(), "precondition: the check panicked");
    assert_eq!(clear(), unset, "unset after a check that panicked");
}

/// `lines` links at size 1, each between two nodes of its own 5,000 apart,
/// so that no two of them meet at a node and none is untangled.
fn lone_lines(lines: u32) -> crate::document::ids::Document {
    let nodes: Vec<_> = (0..lines)
        .flat_map(|k| {
            let (y, id) = (30.0 * f64::from(k) - 4000.0, 2 * k + 1);
            [
                json!({"id": id, "position": [-2500.0, y],
                    "links": [{"to": id + 1, "size": 1.0, "spans": [{"text": "a line of words "}]}]}),
                json!({"id": id + 1, "position": [2500.0 + f64::from(k), y]}),
            ]
        })
        .collect();
    load_map(json!({ "nodes": nodes }))
}

/// **The lines of a check are held together to `MAX_LINE_STEPS`** (#424):
/// a map of a few long lines is projected and checked, one of many is
/// abandoned when their lays pass the ceiling and counted as cut short,
/// though nothing in it is untangled.
///
/// Controls, each run and seen red: what a line's lay takes not taken from
/// the ceiling; the ceiling at 20,000, which abandons the few.
#[test]
fn test_a_map_whose_lines_pass_their_ceiling_is_abandoned_and_counted() {
    for (lines, whole) in [(2, true), (250, false)] {
        let doc = lone_lines(lines);
        assert!(within_bound(&doc), "precondition: inside the bound");
        assert_eq!(checked(&doc), (whole, !whole, 0), "{lines} lines");
    }
}

/// **A check cut short lays no line any more** (#424): whichever ceiling
/// marked it, what is left of the projection under way lays no line's
/// body, which is most of its work.
///
/// Controls, each run and seen red: `memo::laid` laying whatever is
/// marked; and `cut_short` not reading one of the marks, one at a time.
#[test]
fn test_a_check_cut_short_lays_no_further_line() {
    use crate::flow::{FRAME_CUT, LINE_CUT, MOST_OPEN_LAY};
    use crate::projection::geometry::UNTANGLE_CUT;
    use crate::projection::stages::{shaping_counted, SHAPE_CEILING};
    let doc = lone_lines(3);
    // So that the count is past a ceiling of nothing.
    Projected::new(doc.clone());
    assert!(shaping_counted() > 0, "precondition: this thread has shaped");
    let most = |mark: Option<fn()>| {
        let (steps, cut) = under_ceiling(|| {
            if let Some(mark) = mark {
                mark();
            }
            MOST_OPEN_LAY.set(0);
            Projected::new(doc.clone());
            MOST_OPEN_LAY.get()
        });
        assert_eq!(cut, mark.is_some());
        steps
    };
    assert!(most(None) > 1000, "precondition: the lines take steps");
    let marks: [(fn(), &str); 4] = [
        (|| UNTANGLE_CUT.set(true), "untangling"),
        (|| FRAME_CUT.set(true), "a frame"),
        (|| LINE_CUT.set(true), "the lines"),
        (|| SHAPE_CEILING.set(Some(0)), "shaping"),
    ];
    for (mark, of) in marks {
        assert_eq!(most(Some(mark)), 0, "cut short by {of}");
    }
}

/// **The seed of 400 near links is abandoned before a line is laid**
/// (#424): one node with a link to each of 400 nodes 5,000 away, whose
/// untangling and lays took 24 s of a fuzz run's 20. Its untangling
/// reaches the ceiling in the first projection, which then lays none of
/// its lines.
///
/// Control, run and seen red: `memo::laid` laying whatever is marked.
#[test]
fn test_the_seed_of_many_near_links_is_abandoned_early() {
    use crate::projection::geometry::UNTANGLE_SAMPLED;
    let path = crate::util::doc_fixtures::repo_path("fuzz/seeds/load_raw/many_near_links.mandala.json");
    let bytes = std::fs::read(path).unwrap();
    let (projected, skipped, cut) = projection_counts();
    UNTANGLE_SAMPLED.with(|sampled| sampled.set(0));
    crate::flow::LAST_PITCHED.set(None);
    crate::document::tests::format_fuzz::check_load_bytes(&bytes).unwrap();
    assert_eq!(projection_counts(), (projected, skipped, cut + 1), "cut short");
    assert!(UNTANGLE_SAMPLED.with(std::cell::Cell::get) <= MAX_UNTANGLE_SAMPLES);
    assert_eq!(crate::flow::LAST_PITCHED.get(), None, "no line is laid");
}

/// A frame laid by halves is held to its share of a check however it was
/// laid (#400): the rates the bound admits it by reckon neither the lays
/// of a search for a nearer place nor what a tall rectangle takes, so a
/// check lays it under a ceiling. 30 letters `once` with a `✦` round an
/// ellipse 1,000 across, searched for a nearer place, take more than
/// [`frame_steps`] reckons and less than `FRAME_STEPS_A_LAY`: the check
/// projects them in full. 150 letters `once` round a rounded rectangle 30 ×
/// 700 take more than the share where nothing stops them; a check stops
/// them past it, by no more than the engine's own bound on what a frame
/// does past its budget (`overshoot_steps`), and is abandoned and counted
/// as cut short — and so is a second check of the same map, which is not
/// given the placement the first cut short.
///
/// Controls, each run and seen red: no ceiling set, or none read as the
/// frame works (68,861 steps fail the check's own property); a cut not
/// marked; a cut placement kept for the next check (the second is
/// projected); [`frame_steps`] allowed a lay (the 30 letters fail it); and
/// half the ceiling (the 30 letters are cut short).
#[test]
fn test_a_frame_past_its_share_of_a_check_is_cut_short_and_counted() {
    use crate::flow::LAST_FRAME;
    let letters = |n| text_of("MANDALA mindmap glyph ring text ", n);
    let spent = || LAST_FRAME.with(std::cell::Cell::take).expect("a frame is laid").1;
    let reckoned = |doc: &crate::document::ids::Document| {
        let tree = doc.tree();
        let ring = tree
            .descendants()
            .find(|&id| matches!(tree.arena()[id].get(), DocElement::Ring(_)))
            .expect("a ring");
        frame_steps(tree, ring.parent(tree.arena()).expect("a frame"), ring).expect("laid by halves")
    };

    let searched = load_map(framed_text(1000.0, json!("once"), 0.5, &letters(30), Some("✦")));
    let (projected, cut, _) = checked(&searched);
    let (took, reckons) = (spent(), reckoned(&searched));
    eprintln!("30 letters searched: {took} steps a lay, {reckons} reckoned");
    assert!(projected && !cut, "30 letters: projected {projected}, cut {cut}");
    assert!(
        reckons < took && took <= FRAME_STEPS_A_LAY,
        "30 letters: {took} steps a lay, {reckons} reckoned"
    );

    let tall = load_map(one_node(json!({
        "position": [0.0, 0.0],
        "min_size": [30.0, 700.0],
        "shape": {"rectangle": {"radius": 5}},
        "sections": [{"spans": [{"text": "abc"}]}],
        "frame": {"inset": 0.0, "gap": 0.0, "rings": [
            {"fit": "once", "size": 0.5, "spans": [{"text": letters(150)}]},
        ]},
    })));
    assert!(
        within_bound(&tall),
        "precondition: the bound admits the tall frame"
    );
    drop(Projected::new(tall.clone()));
    let took = spent();
    eprintln!(
        "150 letters round 30 × 700: {took} steps a lay, {} reckoned",
        reckoned(&tall)
    );
    assert!(
        took > FRAME_STEPS_A_LAY,
        "precondition: {took} steps where nothing stops it"
    );
    // What the engine may take past a budget, its tables being built within
    // the share.
    let past = crate::flow::tests::support::with_fonts(|fs| {
        let run = crate::flow::tests::halves_tests::spans_run(&[(letters(150), 8.0)], fs);
        crate::flow::overshoot_steps(&run, None, false, 0, 0)
    });
    for check in ["first", "second"] {
        let (projected, cut, _) = checked(&tall);
        assert!(
            !projected && cut,
            "the {check} check: projected {projected}, cut {cut}"
        );
        if check == "first" {
            let took = spent();
            eprintln!("the {check} check: {took} steps, at most {past} past the share");
            assert!(
                FRAME_STEPS_A_LAY < took && took <= FRAME_STEPS_A_LAY + past,
                "the {check} check: {took} steps, {FRAME_STEPS_A_LAY} its share and at most {past} past it"
            );
        }
    }
}

#[test]
fn test_the_untangle_ceiling_is_not_overshot() {
    // A junction of 128 thin straight paths, each sampled at the cap, so
    // that its first round alone would take twice the ceiling and more: under
    // the ceiling, `untangle` takes at most the ceiling, less at most what
    // it holds at once, whose taking would have passed it, and marks the
    // check. The failing inputs are the ceiling taken from after a part's
    // samples are, and samples not counted.
    use crate::projection::geometry::{untangle, Lane, Sides, HELD_SAMPLES, UNTANGLE_SAMPLED};
    use glam::Vec2;
    let lanes: Vec<Lane> = (0..128)
        .map(|k| Lane {
            start: (Vec2::new(k as f32, 0.0), Vec2::Y, 0.0),
            hold: 0.0,
            sides: Sides::Alike,
            end: (Vec2::new(k as f32, 2000.0), -Vec2::Y, 0.0),
            via: Vec::new(),
            width: 0.01,
            straight: true,
            band: None,
            nest: false,
            keeps: 0.0,
        })
        .collect();
    UNTANGLE_SAMPLED.with(|c| c.set(0));
    let (_, cut) = under_ceiling(|| untangle(&lanes, false));
    let sampled = UNTANGLE_SAMPLED.with(std::cell::Cell::get);
    assert!(
        cut && 128 * 65_536 > 2 * MAX_UNTANGLE_SAMPLES,
        "precondition: cut, and one round twice the ceiling"
    );
    assert!(
        (MAX_UNTANGLE_SAMPLES - HELD_SAMPLES..=MAX_UNTANGLE_SAMPLES).contains(&sampled),
        "{sampled} samples taken under a ceiling of {MAX_UNTANGLE_SAMPLES}"
    );
}

/// The two loader seeds the untangling's ceiling was made for (#346), each
/// a link beside a connector: each is checked in full, not cut short, as it
/// was found and with a narrow `x` for the first's text, a keycap emoji:
/// no compiled face holds one (#401), and the wider its node is drawn, the
/// fewer samples the check takes.
///
/// Controls, each run and seen red: the ceiling set at 400,000, the first
/// cut short with its `x`; at 90,000, the first cut short as it was found.
#[test]
fn test_both_seeds_of_the_untangling_timeout_are_projected_in_full() {
    use crate::document::tests::format_fuzz::{check_structured, structured_map};
    const KEYCAP: &str = "\u{fe0f}\u{20e3}";
    let dir = crate::util::doc_fixtures::repo_path("fuzz/seeds/load_structured");
    for (seed, keycaps) in [
        ("line_link_beside_connector_1", 1),
        ("line_link_beside_connector_2", 0),
    ] {
        let bytes = std::fs::read(dir.join(seed)).unwrap();
        let (projected0, _, cut0) = projection_counts();
        check_structured(&bytes).unwrap();
        let (projected, _, cut) = projection_counts();
        assert_eq!(
            (projected - projected0, cut - cut0),
            (1, 0),
            "{seed}: projected as found, not cut"
        );
        let map = structured_map(&bytes);
        assert_eq!(
            map.matches(KEYCAP).count(),
            keycaps,
            "precondition: {seed}'s keycaps"
        );
        let doc = crate::document::format::load(&map.replace(KEYCAP, "x")).unwrap();
        let (projected, cut, taken) = checked(&doc);
        assert!(projected && !cut, "{seed}: projected, not cut ({taken} samples)");
    }
}

/// **Both seeds of the far lines' timeout are projected in full, one voice
/// a line** (#436): two nodes, one over the other, and 1,793 and 1,355 far
/// lines between them, each drawn as the one mark its two voices share.
/// The check projects each map several times, and laid 12 voices a line
/// each time.
///
/// Control, run and seen red: `face` trying its lengths whatever `apart`
/// says.
#[test]
fn test_both_seeds_of_the_far_lines_timeout_lay_one_voice_a_line() {
    use crate::document::tests::format_fuzz::{check_structured, structured_map};
    use crate::projection::stages::VOICE_LAYS;
    let dir = crate::util::doc_fixtures::repo_path("fuzz/seeds/load_structured");
    for (seed, lines) in [("many_far_lines_1", 1793), ("many_far_lines_2", 1355)] {
        let bytes = std::fs::read(dir.join(seed)).unwrap();
        let (projected, skipped, cut) = projection_counts();
        check_structured(&bytes).unwrap();
        assert_eq!(
            projection_counts(),
            (projected + 1, skipped, cut),
            "{seed}: projected, not skipped or cut short"
        );
        let doc = crate::document::format::load(&structured_map(&bytes)).unwrap();
        VOICE_LAYS.set(0);
        let p = Projected::new(doc);
        assert_eq!(VOICE_LAYS.get(), lines, "{seed}");
        assert!(p.projector.trails.made <= 1, "{seed}: one trail for all of them");
    }
}

/// **Voices with no room look at no more than their node's tries pay
/// for**: a third seed (#436), of 1,521 far lines between two nodes at one
/// place. As fuzzed, its check moved them apart, whose voices then lay one
/// over the other, and of the 4,096 ways a node's voices tried, each looked
/// at some 14,000 boxes of the voices before it. What a check draws moves
/// with every edit added to it, so the nodes stand apart here to begin with.
///
/// Control, run and seen red: what a way looks at not taken from the
/// tries (`dear` nothing).
#[test]
fn test_voices_with_no_room_look_at_what_their_tries_pay_for() {
    use crate::document::tests::format_fuzz::{check_structured, structured_map};
    use crate::projection::voice::{FREE_VOICES, LOOKS_A_TRY, MOST_LOOKED, MOST_TRIES};
    let path = crate::util::doc_fixtures::repo_path("fuzz/seeds/load_structured/many_far_lines_3");
    let bytes = std::fs::read(path).unwrap();
    let (projected, skipped, cut) = projection_counts();
    check_structured(&bytes).unwrap();
    assert_eq!(projection_counts(), (projected + 1, skipped, cut));
    let mut map: serde_json::Value = serde_json::from_str(&structured_map(&bytes)).unwrap();
    assert_eq!(
        map["nodes"][1]["position"],
        json!([0.0, 0.0]),
        "both at one place"
    );
    map["nodes"][1]["position"] = json!([100.0, 0.0]);
    MOST_LOOKED.set(0);
    Projected::new(load_map(map));
    let most = MOST_LOOKED.get();
    assert!(most > 1_000_000, "precondition: they lie over each other: {most}");
    // What a way has for nothing, and what it is paid for past that.
    assert!(most <= MOST_TRIES * (FREE_VOICES + LOOKS_A_TRY), "{most} boxes");
}

/// **A connector's body that reshapes is held to its bound, its reshape
/// counted** (#387). Before #387 no property of the projection read a
/// connector's or a link's body at all: `MOST_RING_LAY` is a closed
/// path's, and a body is laid along an open one. Now every body's lay is
/// recorded (`flow::OPEN_LAYS`) and held to the most it may take
/// ([`bodies_laid`](crate::projection::tests::projection_fuzz::bodies_laid),
/// its one reshape included).
///
/// A connector in `fit` of "Ἐν ἀρχῇ\tἦν ὁ λόγος", 30 points across, whose tab
/// makes each round of its fit shape again, laid at every budget from what
/// it spends before its first round to what it spends whole (the budget
/// seam, which its bound reads too, `halves::frame_budget`): its lay is
/// always within its bound with its one reshape, and the map's work
/// property holds; at some budgets a round's reshape crosses the budget,
/// and the lay is past its bound read with no reshape.
///
/// Controls, each run and seen red: `open_work_steps` with no reshape,
/// the body's lay past its bound; `place` counting no open lay
/// (`MOST_OPEN_LAY`), nothing laid to hold; `fit_to` charging no
/// reshape, no budget crossed by one.
#[test]
fn test_a_connector_body_that_reshapes_is_held_to_its_bound() {
    use crate::document::values::FitMode;
    use crate::flow::tests::halves_tests::with_seam;
    use crate::flow::BUDGET_OVERRIDE;
    use crate::projection::state::UnitBody;
    use crate::projection::tests::projection_fuzz::bodies_laid;
    let doc = load_map(json!({"nodes": [
        node(1, None, json!({"min_size": [40.0, 40.0]})),
        node(2, Some(1), json!({"position": [0.0, 90.0], "min_size": [40.0, 40.0], "connector": {
            "fit": "fit", "size": 16.0, "spans": [{"text": "Ἐν ἀρχῇ\tἦν ὁ λόγος"}]
        }})),
    ]}));
    // The body's lay at `budget`: the projection, what its lay took, and
    // under the same seam, its bound and the map's property.
    let laid_at = |budget: usize| {
        with_seam(&BUDGET_OVERRIDE, budget, || {
            count_lays_afresh();
            let p = Projected::new(doc.clone());
            let bodies = bodies_laid();
            let [(laid, bound)] = bodies[..] else {
                panic!("precondition: its one body is laid once along its path: {bodies:?}");
            };
            let held = rings_within_their_work(&p);
            (p, laid, bound, held)
        })
    };
    let (_, first, _, _) = laid_at(1);
    let (p, whole, _, _) = laid_at(usize::MAX / 4);
    assert!(
        first > 0 && whole > first,
        "precondition: its body is laid along its path"
    );
    let reshape = p
        .projector
        .units
        .values()
        .find_map(|unit| match &unit.body {
            UnitBody::Line(line) => {
                let (resolved, style) = line.resolved.as_ref()?;
                let body = line.flows[0].flow.as_ref()?;
                assert!(
                    matches!(resolved.fit, FitMode::Fit { .. }),
                    "precondition: its body is in `fit`"
                );
                let mut lease = crate::font::fonts::FontSystemLease::new("the test's prediction");
                Some(crate::flow::path_reshape_steps(
                    &body.shaped,
                    &resolved.fit,
                    style,
                    lease.fonts(),
                ))
            }
            _ => None,
        })
        .expect("precondition: the map holds its connector");
    assert!(reshape > 0, "precondition: a reshape is predicted");
    // At every budget from what it spends before its first round to what
    // it spends whole: within its bound, and the map's property holds.
    let mut crossed = 0;
    for step in 0..=40 {
        let budget = first + (whole - first) * step / 40;
        let (_, laid, bound, held) = laid_at(budget);
        assert!(
            laid <= bound,
            "budget {budget}: the body's lay within its bound, {laid} against {bound}"
        );
        assert!(held.is_ok(), "budget {budget}: the map's work property: {held:?}");
        if laid > bound - reshape {
            crossed += 1;
            eprintln!(
                "budget {budget}: the body took {laid}, its bound {bound}, {} with no reshape",
                bound - reshape
            );
        }
    }
    assert!(
        crossed > 0,
        "precondition: at some budget the body's reshape runs past it, past its bound with no reshape"
    );
}

/// **Each ring's lay and each body's is held to its own bound** (#397): of
/// two in one map, a long one and a short one, the short one's lay a step
/// past its own bound is found, far within the long one's as it is. Before
/// #397 each was held to the most any ring, or any body, of the map may
/// take, which a longer one beside it hid.
///
/// What a lay took is its own count, and not the most so far: each one's is
/// what it takes in a map of its own (projected on a thread of its own,
/// whose memos hold no placement), whichever of the two is laid first.
///
/// Controls, each run and seen red: a ring, and a body, held to the most
/// allowed any of its map, each on the short one's step past; `steps_of`
/// leaving the count as it stood, each one's own count; no ring's lay, and
/// no body's, recorded, its map's property.
#[test]
fn test_each_lay_is_held_to_its_own_bound() {
    use crate::flow::OPEN_LAYS;
    use crate::projection::stages::RING_LAYS;
    use crate::projection::tests::projection_fuzz::{bodies_laid, rings_laid};
    use std::thread;
    let words = |times: usize| "the long way round ".repeat(times);
    let ring = |id: u32, size: f64, text: &str| {
        node(
            id,
            None,
            json!({
                "position": [size * 8.0, 0.0],
                "min_size": [size, size],
                "frame": {"inset": 4.0, "gap": 0.0, "rings": [
                    {"fit": "repeat", "spans": [{"text": text}]}
                ]},
            }),
        )
    };
    let rings = |sizes: &[(u32, f64, &str)]| json!({"nodes": sizes.iter().map(|&(id, size, text)| ring(id, size, text)).collect::<Vec<_>>()});
    let body = |id: u32, far: f64, text: String| {
        node(
            id,
            Some(1),
            json!({"position": [far, 0.0], "min_size": [40.0, 40.0], "connector": {
                "fit": "once", "size": 16.0, "spans": [{"text": text}]
            }}),
        )
    };
    let bodies = |texts: &[(u32, f64, usize)]| {
        let hub = node(1, None, json!({"min_size": [40.0, 40.0]}));
        let lines = texts.iter().map(|&(id, far, times)| body(id, far, words(times)));
        json!({"nodes": std::iter::once(hub).chain(lines).collect::<Vec<_>>()})
    };
    type Read = fn(&Projected) -> Vec<(usize, usize)>;
    let laid = |map: serde_json::Value, read: Read| {
        count_lays_afresh();
        let p = Projected::new(load_map(map));
        let lays = read(&p);
        (p, lays)
    };
    let of_rings: Read = |p| {
        rings_laid(p)
            .into_iter()
            .map(|(_, steps, allowed)| (steps, allowed))
            .collect()
    };
    let of_bodies: Read = |_| bodies_laid();
    // A ring is the shorter by the glyphs its bound reads of it, and not by
    // its way round: a pattern of two fills its whole with copies.
    let (short, long) = ((1, 1500.0, "the long way round "), (2, 40.0, "· "));
    let (near, far) = ((3, 300.0, 1), (2, -3000.0, 12));
    for (what, both, alone, read) in [
        (
            "ring",
            [rings(&[short, long]), rings(&[long, short])],
            [rings(&[short]), rings(&[long])],
            of_rings,
        ),
        (
            "body",
            [bodies(&[near, far]), bodies(&[far, near])],
            [bodies(&[near]), bodies(&[far])],
            of_bodies,
        ),
    ] {
        // A thread of its own holds no placement memoized for another map.
        let alone = alone.map(|map| thread::scope(|s| s.spawn(|| laid(map, read).1).join().unwrap()));
        let own = alone.concat();
        let [(steps, allowed), (most, room)] = own[..] else {
            panic!("precondition: {what}: each alone, laid once: {own:?}");
        };
        assert!(
            steps != most && allowed + 1 < room,
            "precondition: {what}: a short one and a long, of counts apart: {own:?}"
        );
        let held = |map: serde_json::Value| {
            let (p, lays) = laid(map, read);
            let mut by_bound = lays.clone();
            by_bound.sort_by_key(|&(_, allowed)| allowed);
            assert_eq!(by_bound, own, "{what}: each one's own count");
            assert_eq!(rings_within_their_work(&p).map(|_| ()), Ok(()), "{what}: as laid");
            // The short one's lay, a step past its own bound.
            let past = allowed + 1;
            RING_LAYS.with_borrow_mut(|lays| {
                lays.iter_mut()
                    .flatten()
                    .filter(|lay| what == "ring" && lay.1 == steps)
                    .for_each(|lay| lay.1 = past);
            });
            OPEN_LAYS.with_borrow_mut(|lays| {
                lays.iter_mut()
                    .flatten()
                    .filter(|lay| what == "body" && lay.steps == steps)
                    .for_each(|lay| lay.steps = past);
            });
            let why = rings_within_their_work(&p).map(|_| ()).expect_err(&format!(
                "{what}: a step past its own bound, within the long one's"
            ));
            assert!(
                why.contains(&format!("took {past} glyph steps, past the {allowed} its own")),
                "{what}: {why}"
            );
            lays
        };
        let [one, other] = both.map(|map| thread::scope(|s| s.spawn(|| held(map)).join().unwrap()));
        assert_ne!(
            one, other,
            "precondition: {what}: each is laid first in one of the maps"
        );
    }
}

/// Sections of one text each, side by side, one on each of as many nodes.
fn sections(texts: &[String]) -> crate::document::ids::Document {
    let nodes: Vec<_> = texts
        .iter()
        .zip(1..)
        .map(|(text, id)| {
            json!({"id": id, "position": [0.0, 20.0 * f64::from(id) - 4000.0],
                "sections": [{"spans": [{"text": text}]}]})
        })
        .collect();
    load_map(json!({ "nodes": nodes }))
}

/// A letter under `marks` marks, 17 at least, more than the shaper keeps
/// an answer for: shaped in every face at every shaping.
fn marked(letter: u32, marks: u32) -> String {
    let letter = char::from_u32('a' as u32 + letter % 26).unwrap();
    let marks = (0..marks).map(|k| char::from_u32(0x300 + k % 0x40).unwrap());
    std::iter::once(letter).chain(marks).collect()
}

/// `count` different letters from the `from`th on that no face draws: code
/// points of a plane Unicode assigns none of.
fn undrawn(from: u32, count: u32) -> String {
    (from..from + count)
        .map(|k| char::from_u32(0x5_0000 + k).unwrap())
        .collect()
}

/// **What a check shapes is held to `MAX_SHAPING`** (#383), for the worst
/// map the bound admits of each kind: sections of letters under many
/// marks, shaped whole in every face, whose work is bytes; and sections of
/// different letters no face draws, asked of every face, whose work is
/// questions. A section or two of either is projected and checked; a
/// hundred are abandoned and counted as cut short, and shape no more than
/// the ceiling and one text past it, by the bound's reckoning of one. A
/// second check of the map goes as the first: it is given none of the
/// flows the first shaped as nothing.
///
/// Controls, each run and seen red: the ceiling reading the questions
/// alone (the marks are projected) and the bytes alone (the undrawn
/// letters are); `cut_short` not reading the ceiling; `to_shape` giving
/// every text, whatever is cut (each kind shapes past the bound); and the
/// flows of a check cut short shared with the next (the second check
/// projects the map).
#[test]
fn test_a_map_whose_shaping_passes_its_ceiling_is_abandoned_and_counted() {
    let _any = crate::util::test_faces::any_face();
    let marks = |k: u32| marked(k, 17 + k / 26);
    let letters = |k: u32| undrawn(40 * k, 40);
    type Text<'a> = &'a dyn Fn(u32) -> String;
    let kinds: [(&str, Text, bool); 2] = [("marks", &marks, true), ("undrawn letters", &letters, false)];
    for (name, text, in_bytes) in kinds {
        for (count, whole) in [(1, true), (100, false)] {
            let texts: Vec<String> = (0..count).map(text).collect();
            let doc = sections(&texts);
            assert!(
                within_bound(&doc),
                "precondition: {count} {name} are inside the bound"
            );
            let before = cosmic_text::shape_work();
            let (projected, cut, _) = checked(&doc);
            let took = cosmic_text::shape_work().since(before);
            let (bytes, asked) = (took.bytes_shaped, took.coverage_probes);
            assert_eq!(
                (projected, cut),
                (whole, !whole),
                "{count} {name}: {bytes} bytes, {asked} asked"
            );
            let other = if in_bytes { asked } else { bytes };
            assert!(
                whole || other < MAX_SHAPING / 2,
                "precondition: {count} {name} pass it by one count: {bytes} bytes, {asked} asked"
            );
            let past = texts.iter().map(|text| most_shaping(text)).max().unwrap();
            assert!(
                bytes + asked <= MAX_SHAPING + past,
                "{count} {name}: {bytes} bytes, {asked} asked"
            );
            let (projected, cut, _) = checked(&doc);
            assert_eq!((projected, cut), (whole, !whole), "{count} {name}, again");
        }
    }
}

/// **No shaping of a text takes more than the bound reckons** (#383,
/// `most_shaping`), as a run or a box, its first face one that draws most
/// of it or one that draws next to none, no answer kept: words one face
/// draws, many short lines, punctuation the shaper looks for ligatures in,
/// words in scripts of several, letters no face draws, letters under more
/// marks than an answer is kept for, and such a cluster making the shaper
/// take the whole of a long word, or of what punctuation and a blank join
/// to it, in every face.
///
/// Controls, each run and seen red: a word's plain bytes reckoned once
/// beside a cluster that is not; a blank beside punctuation ending a word;
/// the questions left out; the fallback families, which the shaper takes
/// twice, left out; a plain byte reckoned once; the questions of the plain
/// letters left out; a line's ellipsis left out; and the ligature probes left
/// out, or reckoned at one a mark.
#[test]
fn test_no_text_shapes_for_more_than_the_bound_reckons() {
    use crate::document::values::Align;
    use crate::flow::{shape_box, shape_run, FlowSpan};
    use crate::font::fallback::DEFAULT_FACE;
    use crate::font::fonts::{AppFont, FontSystemLease};
    use crate::projection::stages::shaping_counted;
    let _any = crate::util::test_faces::any_face();
    crate::font::fonts::init();
    let run = |from: u32, count: u32, step: u32| -> String {
        (0..count)
            .filter_map(|k| char::from_u32(from + k * step))
            .collect()
    };
    let marked_undrawn = format!("{}{}", undrawn(0, 1), &marked(0, 17)[1..]);
    let texts = [
        ("a letter", "a".into()),
        ("ASCII", (' '..='~').collect()),
        ("ASCII words", "a line of words, 12 (or so) ".repeat(20)),
        ("words of one letter", "a 1 ".repeat(100)),
        ("punctuation", "( ! ) - \" ".repeat(50)),
        ("ligature probes", "-#".repeat(12_400)),
        ("a probe a letter", "$".repeat(300)),
        ("tabs and breaks", "a\tb\nc\t\t(\n\nd ".repeat(20)),
        ("lines", "a\n\n".repeat(100)),
        ("controls", (1..32).filter_map(char::from_u32).collect()),
        ("Latin extended", run(0x1E00, 120, 1)),
        ("Greek extended", run(0x1F80, 120, 1)),
        ("Hebrew", "שלום עולם ".repeat(20)),
        ("Hangul", run(0xAC00, 200, 29)),
        ("two bytes a letter", run(0xA1, 340, 5)),
        ("three bytes a letter", run(0x800, 200, 265)),
        ("undrawn", undrawn(0, 200)),
        ("a word each", (0..60).map(|k| undrawn(k, 1) + " ").collect()),
        ("marked", marked(0, 17)),
        ("marked undrawn", marked_undrawn.clone()),
        ("many marks", marked(0, 150)),
        ("marked in a long word", "a".repeat(40) + &marked_undrawn),
        (
            "a mark newer than the shaper's data",
            "a".repeat(80) + "\u{113CE}",
        ),
        (
            "marked past a bracket",
            marked_undrawn.clone() + "( " + &"a".repeat(40),
        ),
        ("marked before a bracket", "a".repeat(40) + " )" + &marked_undrawn),
        ("marked and undrawn", marked_undrawn.clone() + &undrawn(0, 60)),
    ];
    let first_faces = [
        DEFAULT_FACE.0,
        AppFont::MandalaOrnaments,
        AppFont::MandalaEmoji,
        AppFont::RCRocketRegular,
        AppFont::Skullphabet,
        AppFont::NotoSansEgyptianHieroglyphsRegular,
    ];
    for (name, text) in &texts {
        let most = most_shaping(text);
        let mut lease = FontSystemLease::new("a test of the projection's work bound");
        let mut worst = (0, None);
        for font in first_faces {
            let style = crate::flow::tests::support::style_in(font, 20.0);
            let spans = [FlowSpan {
                text,
                style: &style,
                link: None,
            }];
            for boxed in [false, true] {
                // Forgets the answers of the shapings before.
                lease.fonts().db_mut();
                let before = shaping_counted();
                if boxed {
                    drop(shape_box(&spans, None, Align::Center, &mut lease));
                } else {
                    drop(shape_run(&spans, 1.0, &mut lease));
                }
                let took = shaping_counted() - before;
                if took > worst.0 {
                    worst = (took, Some((font, boxed)));
                }
            }
        }
        // Before an assertion, which would leave the lock poisoned.
        drop(lease);
        assert!(worst.0 <= most, "{name}: {worst:?}, reckoned {most}");
    }
}

/// **A map with a text that could pass the shaping ceiling in one shaping
/// is outside the bound** (#383), wherever a flow takes the text from; the
/// same map with a short one is inside it.
///
/// Controls, each run and seen red: the rule not read; the text of the
/// spans, a ring's `vertical`, its `corners`, and each of a connector's, a
/// link's and the defaults' two contents left out, one at a time.
#[test]
fn test_a_text_past_the_shaping_ceiling_takes_its_map_out_of_the_bound() {
    use serde_json::Value;
    let _any = crate::util::test_faces::any_face();
    let on = |more: Value| {
        let mut nodes = json!([{"id": 1, "position": [0.0, 0.0]},
            {"id": 2, "parent": 1, "position": [400.0, 500.0]}, {"id": 3, "position": [900.0, 0.0]}]);
        for (key, value) in more.as_object().unwrap() {
            nodes[1][key] = value.clone();
        }
        json!({ "nodes": nodes })
    };
    fn halves(text: &str) -> (&str, &str) {
        let half = text.chars().count() / 2;
        text.split_at(text.chars().take(half).map(char::len_utf8).sum())
    }
    type Map<'a> = &'a dyn Fn(&str) -> Value;
    let places: [(&str, Map); 8] = [
        ("a section's spans", &|t| {
            let (a, b) = halves(t);
            on(json!({"sections": [{"spans": [{"text": a}, {"text": b}]}]}))
        }),
        ("a ring's vertical and a corner", &|t| {
            let (a, b) = halves(t);
            on(json!({"frame": {"rings": [{"fit": "spread", "vertical": a, "corners": ["a", b, "a", "a"]}]}}))
        }),
        ("a connector's content", &|t| {
            on(json!({"connector": {"content": t}}))
        }),
        ("a link's content", &|t| {
            on(json!({"links": [{"to": 3, "content": t}]}))
        }),
        ("a link's spans", &|t| {
            on(json!({"links": [{"to": 3, "spans": [{"text": t}]}]}))
        }),
        ("a label", &|t| {
            on(json!({"links": [{"to": 3, "label": {"spans": [{"text": t}]}}]}))
        }),
        (
            "the connectors' default",
            &|t| json!({"defaults": {"connector": {"content": t}}, "nodes": []}),
        ),
        (
            "the links' default",
            &|t| json!({"defaults": {"link": {"content": t}}, "nodes": []}),
        ),
    ];
    // No longer than it has to be, in the faces there are.
    let past = |count: &u32| most_shaping(&undrawn(0, *count)) > MAX_SHAPING;
    let long = undrawn(0, (1..).find(past).unwrap());
    for (name, map) in places {
        assert!(within_bound(&load_map(map("éé"))), "{name}, short");
        assert!(!within_bound(&load_map(map(&long))), "{name}, long");
    }
}
