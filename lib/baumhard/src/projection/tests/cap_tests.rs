// SPDX-License-Identifier: MPL-2.0

//! A cap is the last glyph of its line (ruling V1-B49.5): it stands where
//! the line's own last glyph would, by its own ink, and the body runs up to
//! it as to one glyph more of itself. Read from the inks the projector laid.

use glam::Vec2;
use serde_json::{json, Value};

use super::connector_tests::{gap, inks, median, ring_inks};
use super::corpus::structure;
use super::maps::{ident, kid, kids, load_map, merged, node, text_section};
use super::ring_gap_tests::{ring, stands, End, LEVEL};
use super::support::Projected;
use crate::arena::NodeId;
use crate::document::element::{CapData, DocElement, DocKind, SpanData};
use crate::document::mutation::ops::{DocMutation, LayoutOp, NodeOp, RingOp, SpanOp, TextOp};
use crate::document::tests::writer_support::{request, single};
use crate::document::values::FontSize;
use crate::document::writer::EditRequest;
use crate::engine::structure::{StructOp, Subtree};
use crate::engine::tree::Placement;
use crate::flow::Rect;
use crate::projection::stages::gap_and_size;
use crate::projection::state::{LineState, UnitBody};

/// What a cap of `text` says in a map.
fn cap(text: &str) -> Value {
    json!({"spans": [{"text": text}]})
}

/// Node 1, 160 by 60 at the origin, and under it node 2, `size` large with
/// its top 400 down and with `frame`, its connector as `line` says.
fn under(size: [f32; 2], frame: &Value, line: Value) -> Projected {
    Projected::new(load_map(json!({"nodes": [
        node(1, None, json!({"min_size": [160.0, 60.0], "sections": [text_section("hub")],
            "frame": {"inset": 4.0, "rings": [{"fit": "repeat", "spans": [{"text": "·"}]}]}})),
        node(2, Some(1), json!({
            "position": [80.0 - 0.5 * size[0], 400.0], "min_size": size,
            "sections": [{"spans": []}], "frame": frame, "connector": line,
        })),
    ]})))
}

/// The line that the connector or link `id` is.
fn state(p: &Projected, id: NodeId) -> &LineState {
    let UnitBody::Line(line) = &p.projector.units[&id].body else {
        panic!("a line");
    };
    line
}

/// The connector of the node named `of`.
fn connector(p: &Projected, of: u32) -> NodeId {
    kid(&p.doc, ident(&p.doc, of), DocKind::Connector)
}

/// The inks of a line's body, and the boxes round those of its caps.
type Drawn = (Vec<Rect>, [Option<Rect>; 2]);

/// The inks of the body of `line`, and the boxes round those of its caps.
fn drawn(line: &LineState) -> Drawn {
    let of = |k: usize| line.flows[k].placed.as_ref().map_or_else(Vec::new, inks);
    let cap = |k: usize| {
        of(k).into_iter().reduce(|a, b| {
            let (from, to) = (a.origin.min(b.origin), a.max().max(b.max()));
            Rect::new(from, to - from)
        })
    };
    (of(0), [cap(1), cap(2)])
}

/// That the body of `line`, which runs straight down, ends at its caps: no
/// ink of it lies past one or over it, and each keeps from the next of its
/// inks the gap those keep between each other.
fn ends_at_its_caps(line: &LineState, what: &str) {
    let (body, caps) = drawn(line);
    let own = median(body.windows(2).map(|w| gap(&w[0], &w[1])).collect());
    for (at, cap) in caps.iter().enumerate() {
        let Some(cap) = cap else { continue };
        let next = if at == 0 { body[0] } else { body[body.len() - 1] };
        let before = |ink: &Rect| match at {
            0 => ink.origin.y - cap.max().y,
            _ => cap.origin.y - ink.max().y,
        };
        let step = before(&next);
        assert!(
            body.iter().all(|ink| before(ink) > -0.01) && (step - own).abs() < 0.05 * own + 0.01,
            "{what}: cap {at} is {step} from a body whose inks are {own} apart"
        );
    }
}

/// Over a sweep of the node's width, which moves the beads along the side
/// under the line, a cap keeps its line's gap to the nearest bead, or stands
/// level with the ring's largest beads over a hole between them; and the body
/// ends at it.
///
/// Controls: a cap centered on the path's end, a body laid as if it had no
/// cap (`line_place`), and the ring's line read four units coarse (`stop`).
#[test]
fn test_projection_a_cap_stands_where_its_line_ends() {
    let corners = json!({"vertical": "◆", "corners": ["◇", "◇", "◇", "◇"]});
    let frames = [
        json!({"inset": 6.0, "rings": [ring("◆", 40.0, json!({}))]}),
        json!({"inset": 0.0, "rings": [ring("◆", 40.0, corners)]}),
    ];
    for frame in &frames {
        for content in ["✦", "·", "│"] {
            let (mut kept, mut level) = (0, 0);
            for step in 0..30_u16 {
                let size = [180.0 + 2.0 * f32::from(step), 80.0];
                let p = under(size, frame, json!({"content": content, "cap_end": cap("▼")}));
                let what = format!("{frame} {content} {size:?}");
                let line = state(&p, connector(&p, 2));
                let (body, caps) = drawn(line);
                let arrow = caps[1].expect("a cap");
                let end = End {
                    own: gap_and_size(line).0,
                    ..stands(&p, ident(&p.doc, 2), -Vec2::Y, &body, arrow)
                };
                // Marks that show no gap along a row stand off a border by
                // half of what shows between them along the path.
                let keeps = match content {
                    "│" => end.near > 0.0 && end.near < arrow.size.y,
                    _ => end.keeps(),
                };
                assert!(end.past > -LEVEL && (keeps || end.level()), "{what}: {end:?}");
                ends_at_its_caps(line, &what);
                if end.level() {
                    level += 1;
                } else {
                    kept += 1;
                }
            }
            assert!(
                kept > 2 && level > 2,
                "precondition: {frame} {content}: {kept} caps at a bead, {level} over a hole"
            );
        }
    }
}

/// At a node without a ring a cap keeps its line's gap to the node's side,
/// and at both ends alike, of a connector and of a link.
///
/// Controls: a cap centered on the path's end, the body laid as if it had no
/// cap (`line_place`), and a start cap left out of `caps_at`.
#[test]
fn test_projection_both_caps_keep_the_gap_of_a_line_and_of_a_link() {
    let own = json!({"cap_start": cap("▲"), "cap_end": cap("▼")});
    let bare = |id, y: f32, more: Value| {
        let node_of = json!({"position": [0.0, y], "min_size": [160.0, 60.0],
            "frame": {"rings": []}, "sections": [text_section("bare")]});
        node(id, None, merged(node_of, more))
    };
    for content in ["✦", "·"] {
        let line = merged(own.clone(), json!({"content": content}));
        let link = merged(own.clone(), json!({"to": 2, "spans": [{"text": content}]}));
        let mut child = bare(2, 400.0, json!({"connector": line}));
        child["parent"] = json!(1);
        let maps = [
            (DocKind::Connector, 2, vec![bare(1, 0.0, json!({})), child]),
            (
                DocKind::Link,
                1,
                vec![bare(1, 0.0, json!({"links": [link]})), bare(2, 400.0, json!({}))],
            ),
        ];
        for (kind, of, nodes) in maps {
            let p = Projected::new(load_map(json!({ "nodes": nodes })));
            let what = format!("{kind:?} {content}");
            let line = state(&p, kid(&p.doc, ident(&p.doc, of), kind));
            let caps = drawn(line).1.map(|cap| cap.expect("a cap"));
            let sides = [1, 2].map(|id| {
                let id = ident(&p.doc, id);
                assert!(ring_inks(&p.projector, id).is_empty(), "precondition: no ring");
                p.projector.nodes[&id].rect
            });
            let gaps = [
                caps[0].origin.y - sides[0].max().y,
                sides[1].origin.y - caps[1].max().y,
            ];
            let want = gap_and_size(line).0;
            assert!(
                gaps.iter().all(|g| (g - want).abs() < 0.05 * want),
                "{what}: caps {gaps:?} from their nodes, a line whose gap is {want}"
            );
            ends_at_its_caps(line, &what);
        }
    }
}

/// A line too short for a body keeps its caps: one on the line between its
/// nodes, and two each at its own end of it.
///
/// Controls: no cap where the body has no room, and two caps let past each
/// other (`place_caps`).
#[test]
fn test_projection_a_line_too_short_for_a_body_keeps_its_caps() {
    let frame = json!({"rings": []});
    for tight in [4.0, 9.0, 14.0, 20.0] {
        for both in [false, true] {
            let mut line = json!({"content": "✦", "cap_end": cap("▼")});
            if both {
                line["cap_start"] = cap("▲");
            }
            let p = Projected::new(load_map(json!({"nodes": [
                node(1, None, json!({"min_size": [160.0, 60.0], "sections": [{"spans": []}],
                    "frame": frame})),
                node(2, Some(1), json!({"position": [0.0, 60.0 + tight], "min_size": [160.0, 60.0],
                    "sections": [{"spans": []}], "frame": frame, "connector": line})),
            ]})));
            let (body, caps) = drawn(state(&p, connector(&p, 2)));
            let what = format!("{tight} apart, both {both}: {body:?} {caps:?}");
            assert_eq!(caps.map(|cap| cap.is_some()), [both, true], "{what}");
            for ink in caps.iter().flatten() {
                let at = ink.center();
                assert!(
                    at.y > 59.9 && at.y < 60.1 + tight && (at.x - 80.0).abs() < 0.1,
                    "{what}"
                );
            }
            if let [Some(a), Some(b)] = caps {
                assert!(a.center().y < b.center().y, "{what}");
            }
            let clear = |ink: &Rect| caps.iter().flatten().all(|cap| gap(cap, ink) > 0.0);
            assert!(body.iter().all(clear), "{what}");
        }
    }
}

/// A node dragged past the one its line arrives at, 2 units at a time: the
/// cap there moves less than the drag, at a bead and over a hole alike, and
/// stands at each step where a reload puts it.
///
/// Controls: the place a cap may go in to rounded to four units (`stop`),
/// and a cap centered on the path's end.
#[test]
fn test_projection_a_drag_moves_a_cap_evenly() {
    let frame = json!({"inset": 6.0, "rings": [ring("◆", 24.0, json!({}))]});
    let mut met = [0; 2];
    for width in [180.0, 192.0, 204.0, 216.0, 228.0] {
        let mut p = Projected::new(load_map(json!({"nodes": [
            node(1, None, json!({
                "min_size": [width, 80.0], "sections": [{"spans": []}], "frame": frame,
            })),
            node(2, Some(1), json!({
                "position": [-200.0, 400.0], "min_size": [80.0, 40.0], "sections": [{"spans": []}],
                "connector": {"content": "✦", "cap_start": cap("▲")},
            })),
        ]})));
        let (hub, leaf) = (ident(&p.doc, 1), ident(&p.doc, 2));
        let mut before = None::<End>;
        for step in 0..200_u16 {
            let to = Vec2::new(-200.0 + 2.0 * f32::from(step), 400.0);
            let moved = single(DocKind::Node, DocMutation::Node(NodeOp::SetPosition(to)));
            p.apply(request(moved, vec![leaf], "drag"))
                .expect("the drag applies");
            if step % 20 == 0 {
                p.check().unwrap_or_else(|why| panic!("{width} {to}: {why}"));
            }
            let line = state(&p, connector(&p, 2));
            let (body, caps) = drawn(line);
            let now = End {
                own: gap_and_size(line).0,
                ..stands(&p, hub, Vec2::Y, &body, caps[0].expect("a cap"))
            };
            assert!(
                now.past > -LEVEL && (now.keeps() || now.level()),
                "{width} {to}: {now:?}"
            );
            if let Some(before) = before.replace(now) {
                assert!(
                    before.at.distance(now.at) < 1.0,
                    "{width} {to}: {before:?} to {now:?}"
                );
            }
            met[usize::from(now.level())] += 1;
        }
    }
    assert!(
        met[0] > 2 && met[1] > 2,
        "precondition: at a bead and over a hole: {met:?}"
    );
}

/// `edit` applied to `p`, whose layers then equal a reload's, and the line
/// `line` laid anew by it: no longer as it was `before`.
fn step(p: &mut Projected, line: NodeId, before: &mut Drawn, edit: EditRequest, what: &str) {
    p.apply(edit).unwrap_or_else(|why| panic!("{what}: {why:?}"));
    p.check().unwrap_or_else(|why| panic!("{what}: {why}"));
    let now = drawn(state(p, line));
    assert_ne!(now, *before, "precondition: {what} moves something");
    *before = now;
}

/// Adding a cap, changing what it says and how large, changing the ring
/// under it and taking it away again each lay its line as a reload does.
///
/// Controls: the ends of the body without the cap among what its lay is kept
/// by, and a cap's ink kept when its text changes (`read_cap`).
#[test]
fn test_projection_an_edited_cap_lays_its_line_as_a_reload_does() {
    for content in ["✦", "│", "see "] {
        let frame = json!({"inset": 6.0, "rings": [ring("◆", 40.0, json!({}))]});
        let mut p = under([190.0, 80.0], &frame, json!({"content": content}));
        let line = connector(&p, 2);
        let of = kids(
            &p.doc,
            kid(&p.doc, ident(&p.doc, 2), DocKind::Frame),
            DocKind::Ring,
        )[0];
        let mut before = drawn(state(&p, line));
        for kind in [DocKind::CapEnd, DocKind::CapStart] {
            let data = CapData::default();
            let subtree = Subtree {
                root: match kind {
                    DocKind::CapEnd => DocElement::CapEnd(data),
                    _ => DocElement::CapStart(data),
                },
                children: vec![Subtree::leaf(DocElement::Span(SpanData {
                    text: "▼".into(),
                    style: Default::default(),
                    link: None,
                }))],
            };
            let add = StructOp::Insert {
                subtree,
                at: Placement::Last,
            };
            step(
                &mut p,
                line,
                &mut before,
                structure(add, DocKind::Connector, line, "add"),
                &format!("{content} added"),
            );
            let own = kid(&p.doc, line, kind);
            let span = kid(&p.doc, own, DocKind::Span);
            let say = DocMutation::Span(SpanOp::SetText("◆".into()));
            step(
                &mut p,
                line,
                &mut before,
                request(single(DocKind::Span, say), vec![span], "say"),
                &format!("{content} said"),
            );
            let size = DocMutation::Cap(TextOp::SetSize(Some(FontSize::Pt(30.0))));
            step(
                &mut p,
                line,
                &mut before,
                request(single(kind, size), vec![own], "size"),
                &format!("{content} larger"),
            );
        }
        for by in [24.0, 17.0, 60.0] {
            let space = DocMutation::Ring(RingOp::Layout(LayoutOp::SetSpacing(Some(by))));
            step(
                &mut p,
                line,
                &mut before,
                request(single(DocKind::Ring, space), vec![of], "space"),
                &format!("{content} spaced"),
            );
        }
        for kind in [DocKind::CapStart, DocKind::CapEnd] {
            let own = kid(&p.doc, line, kind);
            step(
                &mut p,
                line,
                &mut before,
                structure(StructOp::Remove, kind, own, "remove"),
                &format!("{content} removed"),
            );
        }
    }
}

/// Lines that share a side stand clear of each other with their caps as
/// they do without.
///
/// Control: the caps left out of what a line's end is held out by
/// (`line_ends`).
#[test]
fn test_projection_caps_of_lines_that_share_a_side_stand_clear_of_each_other() {
    for count in [2_u16, 3, 5] {
        let mut nodes = vec![node(
            1,
            None,
            json!({"min_size": [160.0, 60.0],
            "sections": [text_section("hub")]}),
        )];
        for k in 0..count {
            let x = 200.0 * (f32::from(k) - 0.5 * f32::from(count - 1));
            nodes.push(node(
                u32::from(k) + 2,
                Some(1),
                json!({
                    "position": [x, 400.0], "min_size": [160.0, 60.0], "sections": [{"spans": []}],
                    "connector": {"content": "·", "cap_start": cap("▲")},
                }),
            ));
        }
        let p = Projected::new(load_map(json!({ "nodes": nodes })));
        let caps: Vec<Rect> = (0..count)
            .map(|k| drawn(state(&p, connector(&p, u32::from(k) + 2))).1[0].expect("a cap"))
            .collect();
        let own = gap_and_size(state(&p, connector(&p, 2))).0;
        for (k, a) in caps.iter().enumerate() {
            for b in &caps[k + 1..] {
                assert!(gap(a, b) > 0.8 * own, "{count} lines, {own} their gap: {caps:?}");
            }
        }
    }
}
