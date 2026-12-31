// SPDX-License-Identifier: MPL-2.0

//! Far voices (#421): what a far line draws at each of its
//! ends — its trail, and past it the first words of the node it leads to
//! — read from the drawn runs, and held to a full projection by the
//! oracle after every edit.

use glam::Vec2;
use serde_json::{json, Value};

use crate::arena::NodeId;
use crate::document::element::{DocElement, DocKind, SpanData};
use crate::document::mutation::compose;
use crate::document::mutation::ops::{DocMutation, NodeOp, SectionOp, SpanOp, TextOp};
use crate::document::tests::writer_support::{request, single};
use crate::document::values::{FontRef, Rgba};
use crate::document::writer::EditRequest;
use crate::engine::structure::Subtree;
use crate::flow::{Curve, Rect};
use crate::font::fonts::{AppFont, FontSystemLease};
use crate::gfx_structs::run::{GlyphRunData, RunShape};
use crate::projection::geometry::{boxes_along, Leaving};
use crate::projection::input::{Dependent, Stage};
use crate::projection::stages::glyph_ink;
use crate::projection::state::{Lean, LineState, UnitBody, LINE_SLOTS};
use crate::projection::tests::maps::{ident, kid, load_map, merged, node, text_section};
use crate::projection::tests::support::Projected;
use crate::projection::voice::{
    DEAR, FACING_AIR, FREE_OTHERS, LOOKED, LOOKS_A_TRY, MOST_A_WAY, MOST_LOOKED, MOST_TRIES,
};

/// One end of a far line, as its runs draw it.
#[derive(Clone, Debug)]
pub(super) struct Voice {
    /// Each beat of its trail left drawn, from its node out: its ink, and
    /// its color.
    pub(super) beats: Vec<(Rect, Rgba)>,
    /// Its words: their text, the ink round them, and their color.
    pub(super) words: Option<(String, Rect, Rgba)>,
    /// The box round its label's text, less its leading.
    label: Option<Rect>,
}

impl Voice {
    /// The boxes of all it draws.
    pub(super) fn boxes(&self) -> Vec<Rect> {
        let beats = self.beats.iter().map(|b| b.0);
        beats
            .chain(self.words.as_ref().map(|w| w.1))
            .chain(self.label)
            .collect()
    }

    /// Its words' text, empty with none drawn.
    pub(super) fn said(&self) -> &str {
        self.words.as_ref().map_or("", |w| &w.0)
    }
}

/// The line of `path`.
pub(super) fn line(p: &Projected, path: NodeId) -> &LineState {
    match &p.projector.units[&path].body {
        UnitBody::Line(line) => line,
        _ => panic!("a line"),
    }
}

/// Each ink a path run draws, and its color.
fn inks(run: &GlyphRunData) -> Vec<(Rect, Rgba)> {
    let RunShape::Path { run: shaped, placed } = run.shaped() else {
        panic!("a run along a path");
    };
    let colors: Vec<Rgba> = shaped
        .layout_glyphs()
        .map(crate::gfx_structs::run::own_color)
        .collect();
    let of = |g: &crate::flow::PlacedGlyph| Some((glyph_ink(shaped, g)?, colors[g.glyph as usize]));
    placed.glyphs.iter().filter_map(of).collect()
}

/// What `path`, a far line, draws at each end: read from its
/// elements' runs, so what its hide stage leaves out is not there.
pub(super) fn voices(p: &Projected, path: NodeId) -> [Voice; 2] {
    let slots = &p.projector.units[&path].slots;
    let run = |k: usize| {
        let slot = &slots[LINE_SLOTS.len() + k];
        let tree = p.layers.tree(slot.layer);
        let run = tree.get(slot.glyph?)?.get().glyph_run()?;
        (run.shaped().glyph_count() > 0).then_some(run)
    };
    let far = line(p, path).far.as_ref().expect("a far line");
    [0, 1].map(|k| Voice {
        beats: run(4 + k).map_or_else(Vec::new, inks),
        words: run(2 * k).map(|r| {
            let drawn = inks(r);
            let all = drawn.iter().map(|d| d.0).reduce(|a, b| a.union(&b));
            let flow = far.end[k].words.flow.as_ref().expect("the words' run");
            let all = all.expect("words draw ink");
            (flow.key.spans[0].0.clone(), text_of(all), drawn[0].1)
        }),
        label: run(2 * k + 1).map(|r| {
            let RunShape::Box(label) = r.shaped() else {
                panic!("a label's box");
            };
            let text = label.text_box().expect("a label's text");
            text_of(Rect::new(r.origin() + text.origin, text.size))
        }),
    })
}

/// Of a line's box, which is mostly leading, what its letters fill.
fn text_of(line: Rect) -> Rect {
    let leading = Vec2::new(0.0, 0.15 * line.size.y);
    Rect::new(line.origin + leading, line.size - 2.0 * leading)
}

/// Whether the voice at the end `k` of `path` keeps out of something's way.
pub(super) fn aside(p: &Projected, path: NodeId, k: usize) -> bool {
    let far = line(p, path).far.as_ref().expect("far");
    let own = Lean {
        stand: far.own[k],
        turn: 0.0,
    };
    far.lean[k] != own
}

/// How far apart `a` and `b` are along the axis that parts them most; less
/// than zero for two that overlap.
fn apart(a: &Rect, b: &Rect) -> f32 {
    let gap = (a.origin - b.max()).max(b.origin - a.max());
    gap.max_element()
}

/// How far apart the nearest of `a` and `b` are.
pub(super) fn nearest(a: &[Rect], b: &[Rect]) -> f32 {
    let pairs = a.iter().flat_map(|a| b.iter().map(|b| apart(a, b)));
    pairs.fold(f32::INFINITY, f32::min)
}

/// How much air is left between the voices of `path`, on the way between
/// where each starts with nothing in its way.
fn facing(p: &Projected, path: NodeId) -> f32 {
    let [a, b] = line(p, path).far.as_ref().expect("far").own;
    let axis = (b.point - a.point).normalize();
    let past = |r: &Rect, way: Vec2| r.center().dot(way) + (0.5 * r.size).dot(way.abs());
    let [one, two] = voices(p, path).map(|v| v.boxes());
    let furthest = |boxes: Vec<Rect>, way: Vec2, own: Vec2| {
        let reach = boxes
            .iter()
            .map(|r| past(r, way))
            .fold(f32::NEG_INFINITY, f32::max);
        reach.max(own.dot(way))
    };
    -furthest(two, -axis, b.point) - furthest(one, axis, a.point)
}

/// Node 1, saying `one`, and node 2 at `at`, saying `two`, joined by the
/// link `link` from node 1; every line of the map far that is longer
/// than `beyond`.
pub(super) fn pair(at: Vec2, beyond: f32, [one, two]: [&str; 2], link: Value) -> Value {
    let link = merged(json!({"to": 2}), link);
    json!({"defaults": {"far_beyond": beyond}, "nodes": [
        node(1, None, json!({"links": [link], "sections": [text_section(one)]})),
        node(2, None, json!({"position": [at.x, at.y], "sections": [text_section(two)]})),
    ]})
}

/// The link of node 1.
pub(super) fn link(p: &Projected) -> NodeId {
    kid(&p.doc, ident(&p.doc, 1), DocKind::Link)
}

/// Apply `op` to the node numbered `id`, held to a full projection.
pub(super) fn edit(p: &mut Projected, id: u32, op: NodeOp) {
    let at = vec![ident(&p.doc, id)];
    p.apply(request(single(DocKind::Node, DocMutation::Node(op)), at, "node"))
        .unwrap();
    p.check().unwrap();
}

/// **The words are the other node's first whole ones**, 24 characters of
/// them at most and an ellipsis where there is more; a hanging comma or
/// dash goes with what is cut; a first line of one word is read on. A
/// node of blanks, or none, has its trail alone.
#[test]
fn test_voice_quotes_the_first_whole_words() {
    for (text, want) in [
        ("Origins", "Origins"),
        ("a time to weep", "a time to weep"),
        ("  a  time\tto weep ", "a time to weep"),
        // 24 characters, and one more.
        ("abcd efgh ijkl mnop qrstu", "abcd efgh ijkl mnop …"),
        ("abcd efgh ijkl mnop qrst", "abcd efgh ijkl mnop qrst"),
        ("a time to break down, and a time", "a time to break down …"),
        ("a time to break down —— and more", "a time to break down …"),
        ("the first line\nthe second", "the first line …"),
        ("One\nand another", "One and another"),
        // One word longer than that is cut between clusters, whole ones.
        ("ééééééééééééééééééééééééé", "éééééééééééééééééééééééé …"),
        ("   \n ", ""),
    ] {
        let p = Projected::new(load_map(pair(
            Vec2::new(2_000.0, 0.0),
            500.0,
            ["one", text],
            json!({}),
        )));
        let [start, end] = voices(&p, link(&p));
        assert_eq!(start.said(), want, "of {text:?}");
        assert_eq!(end.said(), "one");
        assert!(start.beats.len() >= 7, "its trail: {}", start.beats.len());
    }
}

/// **A trail is the line, and dies away toward its words**: its first beat
/// in the line's own color and at its size, each after it smaller and
/// fainter, down to about half the size and never to nothing; the words
/// past its last, in the line's color dimmed and the other node's font.
/// The end that comes in starts from the line's last span, and leaves
/// from its own node the same way.
#[test]
fn test_voice_dies_away_toward_its_words() {
    let dressed = json!({
        "size": 24.0, "spacing": 4.0,
        "spans": [{"text": "■", "color": "#ff0000"}, {"text": "■", "color": "#0000ff"}],
    });
    let map = pair(Vec2::new(2_000.0, 0.0), 500.0, ["one", "two"], dressed);
    let p = Projected::new(load_map(map));
    let path = link(&p);
    let nodes = [1, 2].map(|n| p.projector.node_rect(ident(&p.doc, n)).expect("placed"));
    let ends = voices(&p, path);
    let [red, blue] = [[255, 0, 0], [0, 0, 255]];
    for (k, (voice, colors)) in ends.iter().zip([[red, blue], [blue, red]]).enumerate() {
        let side = if k == 0 { 1.0 } else { -1.0 };
        let beats = &voice.beats;
        for (i, (_, Rgba([r, g, b, _]))) in beats.iter().enumerate() {
            assert_eq!([*r, *g, *b], colors[i % 2], "end {k}, beat {i}");
        }
        assert_eq!(beats[0].1 .0[3], 255, "the first as opaque as the line");
        let out = |r: &Rect| side * (r.center().x - nodes[k].center().x);
        for pair in beats.windows(2) {
            let ([(a, from), (b, to)], [r, g]) = (
                [pair[0], pair[1]],
                [pair[0].0, pair[1].0].map(|r| r.size.max_element()),
            );
            assert!(to.0[3] < from.0[3], "fainter: {from:?} then {to:?}");
            assert!(g < r, "smaller: {r} then {g}");
            assert!(out(&a) < out(&b) && apart(&a, &b) > 0.0, "further out, and apart");
        }
        let last = beats.last().unwrap();
        assert!((64..=96).contains(&last.1 .0[3]), "still seen: {:?}", last.1);
        let shrunk = last.0.size.max_element() / beats[0].0.size.max_element();
        assert!((0.45..0.65).contains(&shrunk), "about half: {shrunk}");
        let (_, words, Rgba([r, g, b, a])) = voice.words.clone().expect("its words");
        assert_eq!([r, g, b], colors[0], "in the color its line has there");
        assert!(a > last.1 .0[3] && a < 255, "dimmed, and read: {a}");
        assert!(out(&words) > out(&last.0), "past the trail");
        let air = apart(&words, &last.0);
        assert!((2.0..24.0).contains(&air), "begins where the trail ends: {air}");
        assert!(
            (words.center().y - last.0.center().y).abs() < 6.0,
            "level with it"
        );
    }
}

/// **The words follow the node they name, in place**: its text, its font,
/// its place, and whether it is there, each edit equal to a full
/// projection, undone and redone too — what the update reads of the other
/// node is what the voice draws.
///
/// Controls, each seen red: the voice's reads of the other node's text
/// dropped, and its style reads.
#[test]
fn test_voice_follows_the_node_it_names() {
    let mut map = pair(Vec2::new(2_000.0, 0.0), 500.0, ["one", "two"], json!({}));
    let nodes = map["nodes"].as_array_mut().unwrap();
    nodes[1]["sections"] = json!([text_section("  "), text_section("two")]);
    nodes[1]["parent"] = json!(3);
    // As large whatever its text: no move of its own tells the line.
    nodes[1]["min_size"] = json!([600.0, 300.0]);
    nodes.insert(1, node(3, None, json!({"position": [2_000.0, 900.0]})));
    let mut p = Projected::new(load_map(map));
    let path = link(&p);
    assert_eq!(
        voices(&p, path)[0].said(),
        "two",
        "its first section is of blanks"
    );
    let two = ident(&p.doc, 2);
    let sections = crate::projection::tests::maps::kids(&p.doc, two, DocKind::Section);
    let spans = [0, 1].map(|k| kid(&p.doc, sections[k], DocKind::Span));
    let text = |t: &str| single(DocKind::Span, DocMutation::Span(SpanOp::SetText(t.into())));
    let font = |f: AppFont| TextOp::SetFont(Some(FontRef::from(f)));
    let of_node = |op| single(DocKind::Node, DocMutation::Node(op));
    let face = |p: &Projected| {
        let far = line(p, path).far.as_ref().expect("far");
        let flow = far.end[0].words.flow.as_ref().expect("its words");
        flow.key.spans[0].1.font.clone()
    };
    let steps = [
        (text("a time to dance"), spans[1], "a time to dance"),
        (text("first of all"), spans[0], "first of all"),
        (text(""), spans[0], "a time to dance"),
        (
            of_node(NodeOp::Text(font(AppFont::PublicPixel))),
            two,
            "a time to dance",
        ),
        (
            single(
                DocKind::Section,
                DocMutation::Section(SectionOp::Text(font(AppFont::Pinewood))),
            ),
            sections[1],
            "a time to dance",
        ),
        (
            single(
                DocKind::Span,
                DocMutation::Span(SpanOp::Text(font(AppFont::GalatiaSIL))),
            ),
            spans[1],
            "a time to dance",
        ),
        (
            of_node(NodeOp::SetPosition(Vec2::new(-300.0, 2_000.0))),
            two,
            "a time to dance",
        ),
        (of_node(NodeOp::SetFolded(true)), ident(&p.doc, 3), ""),
        (
            of_node(NodeOp::SetFolded(false)),
            ident(&p.doc, 3),
            "a time to dance",
        ),
        (text(" "), spans[1], ""),
    ];
    for (i, (mutation, at, want)) in steps.into_iter().enumerate() {
        let before = p.projector.far_marks(path).map(|_| (voices(&p, path), face(&p)));
        p.apply(request(mutation, vec![at], "edit")).unwrap();
        for turn in ["done", "undone", "redone"] {
            match turn {
                "undone" => assert!(p.doc.undo().is_some()),
                "redone" => assert!(p.doc.redo().is_some()),
                _ => {}
            }
            p.sync_and_discard();
            p.check().unwrap_or_else(|e| panic!("step {i} {turn}: {e}"));
        }
        let drawn = p.projector.far_marks(path).is_some();
        assert_eq!(drawn, i != 7, "step {i}: drawn while its node is");
        if !drawn {
            continue;
        }
        let now = voices(&p, path);
        assert_eq!(now[0].said(), want, "step {i}");
        let Some((was, font)) = before else {
            continue;
        };
        match i {
            3 => assert!(font != face(&p), "in its node's font"),
            4 => assert!(font != face(&p), "in its section's, which wins over it"),
            5 => assert!(font != face(&p), "in its span's, over both"),
            6 => {
                let ways =
                    [&was, &now].map(|v| v[0].words.as_ref().unwrap().1.center() - v[0].beats[0].0.center());
                assert!(
                    ways[0].x > 0.0 && ways[1].y > ways[1].x.abs(),
                    "toward it: {ways:?}"
                );
            }
            _ => {}
        }
    }
}

/// **A node's text is one read of a line that quotes it**, however many
/// blank sections come before it: with one read of each, a load with many
/// such lines cost the square of the sections. And a span that comes to
/// one of them, or goes, is quoted at once.
///
/// Controls, each seen red: each section read by itself; the text not
/// marked where a section's row changes.
#[test]
fn test_voice_reads_a_nodes_text_once_whatever_its_sections() {
    let far = |blanks: usize| {
        let mut map = pair(Vec2::new(2_000.0, 0.0), 500.0, ["one", "two"], json!({}));
        let mut sections = vec![json!({}); blanks];
        sections.push(text_section("two"));
        map["nodes"][1]["sections"] = json!(sections);
        // As large whatever its text: no move of its own tells the line.
        map["nodes"][1]["min_size"] = json!([600.0, 4_000.0]);
        let p = Projected::new(load_map(map));
        assert_eq!(voices(&p, link(&p))[0].said(), "two");
        p
    };
    let read = |p: &Projected| p.projector.deps.read_by(Dependent::new(link(p), Stage::Place));
    let mut p = far(40);
    assert!(read(&p) > 0, "it reads something");
    assert_eq!(read(&p), read(&far(1)));

    let (path, two) = (link(&p), ident(&p.doc, 2));
    let third = crate::projection::tests::maps::kids(&p.doc, two, DocKind::Section)[2];
    let span = Subtree::leaf(DocElement::Span(SpanData {
        text: "here".into(),
        style: Default::default(),
        link: None,
    }));
    let steps = compose::insert(&p.doc, DocKind::Section, &[third], span).unwrap();
    p.apply(EditRequest::new(steps, "insert a span")).unwrap();
    p.check().unwrap();
    assert_eq!(voices(&p, path)[0].said(), "here");
    assert!(p.doc.undo().is_some());
    p.sync_and_discard();
    p.check().unwrap();
    assert_eq!(voices(&p, path)[0].said(), "two");
}

/// **The two voices of one line never touch, and the words are the
/// message** (B64.4), at any distance and any way, however short: all of
/// both where they truly fit, as they lie; nearer, the trails shorten
/// first, evenly, to five beats; then the words go, both at once, and the
/// trails take back their room; and there is always air between them, a
/// size and a half of the line's glyphs. Nodes nearer than leaves room for
/// one beat of each have one between them.
///
/// Controls, each seen red: both voices whole whatever the distance; no
/// air asked for between them; twice the air; the words gone first; the
/// words kept to the last beat; the words gone from the start alone.
#[test]
fn test_voice_two_of_one_line_share_what_is_between_them() {
    let texts = ["a time to break down", "to build up"];
    for (way, label) in [
        (Vec2::X, false),
        (Vec2::Y, false),
        (Vec2::new(0.8, 0.6), false),
        (Vec2::X, true),
        (Vec2::Y, true),
    ] {
        let mut dressed = json!({"size": 20.0, "spacing": 4.0, "spans": [{"text": "■"}]});
        if label {
            dressed["label"] = json!({"spans": [{"text": "because"}]});
        }
        let mut p = Projected::new(load_map(pair(way * 1_500.0, 0.0, texts, dressed)));
        let path = link(&p);
        let whole = voices(&p, path)[0].beats.len();
        assert!(whole >= 7, "{way}: {whole} beats whole");
        // At each step out: how many beats, whether it has its words, its
        // end's label.
        let mut seen: Vec<(usize, bool, bool)> = Vec::new();
        let mut least = f32::MAX;
        for step in 0..110 {
            let far = 110.0 + 10.0 * step as f32;
            edit(&mut p, 2, NodeOp::SetPosition(way * far));
            let nodes = [1, 2].map(|n| p.projector.node_rect(ident(&p.doc, n)).expect("placed"));
            if apart(&nodes[0], &nodes[1]) <= 0.0 {
                continue;
            }
            let [a, b] = voices(&p, path);
            let count = [a.beats.len(), b.beats.len()];
            assert_eq!(a.words.is_some(), b.words.is_some(), "{way} {far}: both, or none");
            if count[1] == 0 {
                assert_eq!((count[0], a.words.is_some()), (1, false), "{way} {far}: one mark");
                assert!(seen.iter().all(|s| s.0 == 1), "{way} {far}: nearest alone");
                seen.push((1, false, false));
                continue;
            }
            assert_eq!(
                count[0], count[1],
                "{way} {far}: as many of the one as of the other"
            );
            assert_eq!(a.label.is_some(), label, "{way} {far}: the start's label stays");
            seen.push((count[0], a.words.is_some(), b.label.is_some()));
            let air = facing(&p, path);
            assert!(air >= 30.0 - 0.01, "{way} {far}: air between them, {air}");
            least = least.min(air);
        }
        assert!(least < 45.0, "{way}: no more air than is asked for: {least}");
        let words = seen.iter().position(|s| s.1).expect("words in the end");
        let (short, said) = seen.split_at(words);
        assert!(said.iter().all(|s| s.1), "{way}: once said, said: {seen:?}");
        assert!(short.is_sorted(), "{way}: longer for more room: {short:?}");
        // The label at the end goes last before the words do.
        let lone = said.iter().take_while(|s| label && !s.2).count();
        for run in [&said[..lone], &said[lone..]] {
            assert!(run.iter().all(|s| s.2 == run[0].2), "{way}: {seen:?}");
            assert!(run.is_sorted(), "{way}: longer for more room: {run:?}");
            assert!(
                run.first().is_none_or(|s| s.0 == 5),
                "{way}: words from five on: {run:?}"
            );
        }
        assert_eq!(
            seen.last(),
            Some(&(whole, true, label)),
            "{way}: whole in the end"
        );
        let last = short.last().expect("wordless near by").0;
        assert!(last > 5, "{way}: the words' room is the trails': {last}");
    }
}

/// **The words stay where they fit**: the line on the left of the two maps
/// this look was judged by, whose voices leave a third of the way between
/// their nodes free with the words of both.
///
/// Control, seen red: each voice's reach taken half as long again as it is.
#[test]
fn test_voice_keeps_the_words_that_fit() {
    let ring = |text: &str, size: f32| json!({"fit": "repeat", "rings": [{"font": "Galatia SIL", "size": size, "spans": [{"text": text}]}]});
    let said = |text: &str, down: f32, wide: f32, size: f32| {
        json!([{"offset": [0.0, down], "min_size": [wide, 0.0], "align": "center",
            "font": "Galatia SIL", "size": size, "spans": [{"text": text}]}])
    };
    for (x, body, size, spacing) in [(-1_500.0, "∙", 24.0, 10.0), (-1_750.0, "❦", 30.0, 6.0)] {
        let map = json!({"defaults": {"far_beyond": 800.0}, "nodes": [
            {"id": 1, "position": [-255.0, -117.5], "min_size": [510.0, 235.0], "shape": "ellipse",
                "sections": said("To every thing\nthere is a season", 60.0, 510.0, 48.0),
                "frame": ring("and a time to every purpose under the heaven: ", 0.1617)},
            {"id": 2, "parent": 1, "position": [x, -60.0], "min_size": [367.5, 101.0], "shape": "ellipse",
                "sections": said("a time to be born", 30.0, 367.5, 34.0), "frame": ring("✦ ", 0.198),
                "connector": {"fit": "repeat", "spacing": spacing, "size": size, "content": body,
                    "anchors": ["auto", "auto"], "straight": true}},
        ]});
        let p = Projected::new(load_map(map));
        let path = kid(&p.doc, ident(&p.doc, 2), DocKind::Connector);
        let both = voices(&p, path);
        let said = [both[0].said(), both[1].said()];
        assert_eq!(said, ["a time to be born", "To every thing …"], "{body}");
        let air = facing(&p, path);
        assert!(air >= FACING_AIR * size, "{body}: with air between them, {air}");
    }
}

/// **Voices that turn aside never meet across the middle**: ten lines
/// between two crowded nodes, just far enough apart for the words of both,
/// or nearer, each voice turned from the ones beside it; no two of one
/// line come nearer than those of a line alone.
///
/// Control, seen red: a voice leaned to wherever its node has room.
#[test]
fn test_voice_turned_aside_keeps_its_half_of_the_way() {
    let mut turned = 0;
    for way in [Vec2::X, Vec2::Y, Vec2::new(0.8, 0.6), Vec2::new(-0.5, 0.87)] {
        let links = vec![json!({"to": 2, "size": 20.0, "spacing": 4.0}); 10];
        let texts = ["a time to break down", "a time to cast away stones, and more"];
        let map = json!({"defaults": {"far_beyond": 0.0}, "nodes": [
            node(1, None, json!({"links": links, "sections": [text_section(texts[0])]})),
            node(2, None, json!({"position": [2_000.0, 0.0], "sections": [text_section(texts[1])]})),
        ]});
        let mut p = Projected::new(load_map(map));
        let paths = crate::projection::tests::maps::kids(&p.doc, ident(&p.doc, 1), DocKind::Link);
        for far in [400.0, 500.0, 600.0, 700.0, 800.0, 900.0, 1_000.0, 1_100.0] {
            edit(&mut p, 2, NodeOp::SetPosition(way * far));
            for (i, &path) in paths.iter().enumerate() {
                let air = facing(&p, path);
                assert!(
                    air >= 30.0 - 0.01,
                    "{way} {far}: line {i}: air between them, {air}"
                );
                turned += usize::from([0, 1].iter().any(|&k| aside(&p, path, k)));
            }
        }
    }
    assert!(turned > 100, "precondition: they turn aside: {turned}");
}

/// The first mark of a line's own body that `path` draws,
/// near or far, and how many marks it draws there.
fn first_mark(p: &Projected, path: NodeId) -> (Option<Rect>, usize) {
    let line = line(p, path);
    let placed = match &line.far {
        Some(far) => far.end[0].trail.as_ref(),
        None => line.flows[0].placed.as_ref(),
    };
    let placed = placed.expect("a drawn body");
    // A line of letters is laid by their inks, and kept as it was shaped.
    let run = crate::flow::inked(&placed.run, FontSystemLease::new("first_mark").fonts());
    let marks: Vec<Rect> = placed
        .placed
        .glyphs
        .iter()
        .filter_map(|g| glyph_ink(&run, g))
        .collect();
    (marks.first().copied(), marks.len())
}

/// **A far line starts where the line would**: its first mark as far from
/// its node as the line's own, of a body whose marks touch no less, which
/// stands off the steeper it runs; with no ring, with one, and with one
/// whose inks lie back from where the line starts. A line of letters keeps
/// its first a space and a letter's gap from where it starts, whatever
/// lies back from there, and so does its trail.
///
/// Controls, each seen red: a trail's first mark not stood off a steep
/// start; one held to where its path starts, whatever lies back from it;
/// a trail of letters laid as one of marks is; one with no air kept.
#[test]
fn test_voice_starts_where_the_line_does() {
    let ring = |size: f32, text: &str| json!({"fit": "repeat", "rings": [{"size": size, "spans": [{"text": text}]}]});
    let frames = [
        Value::Null,
        ring(0.1, "■ "),
        ring(0.6, "■·········"),
        ring(0.6, "■·····"),
    ];
    for body in ["─", "═", "—", "■", "·", "X", "river ", "a ✦ "] {
        for at in [
            Vec2::new(0.0, 900.0),
            Vec2::new(300.0, 900.0),
            Vec2::new(900.0, 0.0),
        ] {
            for frame in &frames {
                let first = [50_000.0, 300.0].map(|beyond| {
                    // Its side set: with none, a voice faces the other node
                    // from wherever that is, and is bound to no side.
                    let side = if at.y > 0.0 {
                        ["bottom", "top"]
                    } else {
                        ["right", "left"]
                    };
                    let dressed = json!({"size": 20.0, "straight": true, "anchors": side,
                        "spans": [{"text": body}]});
                    let mut map = pair(at, beyond, ["one", "two"], dressed);
                    if !frame.is_null() {
                        map["nodes"][0]["frame"] = frame.clone();
                    }
                    let p = Projected::new(load_map(map));
                    first_mark(&p, link(&p)).0.expect("a drawn mark")
                });
                let off = if body.contains(char::is_alphabetic) {
                    // Along the side's normal, from its nearest ink: a line
                    // carries its letters by their band, a trail each by its
                    // middle, a tenth of their size apart.
                    let near = |m: &Rect| if at.y > 0.0 { m.origin.y } else { m.origin.x };
                    0.4 * (near(&first[0]) - near(&first[1])).abs()
                } else {
                    // The line's own beat gives a little, to fill its way.
                    first[0].center().distance(first[1].center())
                };
                assert!(off < 1.0, "{body} to {at}, {frame}: {off}, {first:?}");
            }
        }
    }
}

/// A letter a run along a path draws: where its ink centers, what it is,
/// where that lies in the run's text, how high it is, and how opaque.
type Letter = (Vec2, String, std::ops::Range<usize>, f32, u8);

/// The letters and marks `run` draws, in the order they are laid.
fn letters(run: &GlyphRunData) -> Vec<Letter> {
    let RunShape::Path { run: shaped, placed } = run.shaped() else {
        panic!("a run along a path");
    };
    let text = shaped.buffer.lines[0].text();
    let glyphs: Vec<_> = shaped.layout_glyphs().collect();
    let of = |g: &crate::flow::PlacedGlyph| {
        let at = glyphs[g.glyph as usize];
        let alpha = crate::gfx_structs::run::own_color(at).0[3];
        let ink = glyph_ink(shaped, g)?.center();
        Some((
            ink,
            text[at.start..at.end].to_owned(),
            at.start..at.end,
            at.font_size,
            alpha,
        ))
    };
    placed.glyphs.iter().filter_map(of).collect()
}

/// `letters` as they follow one another, with a blank between two that do
/// not in their text.
fn walked(letters: &[Letter]) -> String {
    let mut walked = String::new();
    let mut before: Option<&std::ops::Range<usize>> = None;
    for (_, letter, at, ..) in letters {
        if before.is_some_and(|b| b.end != at.start && at.end != b.start) {
            walked.push(' ');
        }
        walked.push_str(letter);
        before = Some(at);
    }
    walked
}

/// **The letters of a far line's trail are read as those of its line are
/// where it lies, and fade away from its node**: as it leaves and as it
/// comes in; rightward, leftward, straight up and down, up a steep curve,
/// and out of a side that faces away; in words of either direction, and of
/// both, with a mark among them. Each is smaller and fainter than the one
/// before it on the way out, and a word is whole next to the node wherever
/// the line has it whole there.
///
/// The oracle is the same line drawn whole: walked from the same end, it
/// comes to the same letters in the same order.
///
/// Controls, each seen red: [`Projector::voice`](crate::projection::stages)
/// reading a trail by its end alone, by its own way alone, with the thread
/// of the other end, and against it (every way); the beats of a text with
/// right-to-left letters fading in the order they are written, or laid
/// from the far one in; a trail read toward its node holding the start of
/// its text; a trail of mixed words without the mark of the text's own
/// direction; one laid down a steep way in the order it is drawn in.
#[test]
fn test_voice_reads_as_its_line_does_and_fades_outward() {
    let (latin, hebrew) = ("Galatia SIL", "Noto Sans Hebrew");
    let bodies: [&[(&str, &str)]; 8] = [
        &[("river ", latin)],
        &[("a time to weep ", latin)],
        &[("season ✦ ", latin)],
        &[("שלום ", hebrew)],
        &[("עת לבכות ", hebrew)],
        &[("שלום ✦ ", hebrew)],
        &[("שלום ", hebrew), ("river ", latin)],
        &[("river ", latin), ("שלום ", hebrew)],
    ];
    let ways: [(f32, f32, Value); 9] = [
        (1_500.0, 0.0, json!({})),
        (-1_500.0, 0.0, json!({})),
        (0.0, 1_500.0, json!({})),
        (0.0, -1_500.0, json!({})),
        (0.0, -1_500.0, json!({"straight": true})),
        (900.0, -1_500.0, json!({"anchors": ["top", "bottom"]})),
        (-900.0, -1_500.0, json!({"anchors": ["top", "bottom"]})),
        (1_500.0, 100.0, json!({"anchors": ["left", "right"]})),
        (-1_500.0, 100.0, json!({"anchors": ["right", "left"]})),
    ];
    let mut wrong = Vec::new();
    for body in bodies {
        let spans: Vec<Value> = body
            .iter()
            .map(|(text, font)| json!({"text": text, "font": font}))
            .collect();
        for (x, y, set) in &ways {
            let dressed = merged(
                json!({"size": 20.0, "fit": "repeat", "spans": spans.clone()}),
                set.clone(),
            );
            let [near, far] = [50_000.0, 300.0].map(|beyond| {
                let map = pair(Vec2::new(*x, *y), beyond, ["one", "two"], dressed.clone());
                Projected::new(load_map(map))
            });
            let run = |p: &Projected, slot: usize| {
                let slot = &p.projector.units[&link(p)].slots[slot];
                let tree = p.layers.tree(slot.layer);
                let run = slot.glyph.and_then(|g| tree.get(g)?.get().glyph_run());
                letters(run.expect("a drawn run"))
            };
            // The whole line's letters along its way.
            let path = &line(&near, link(&near)).path;
            let on = |at: Vec2| {
                let far = |i: &usize| {
                    let curve = &path[i / 1_000];
                    curve.point((i % 1_000) as f32 / 1_000.0).distance(at)
                };
                (0..1_000 * path.len()).min_by(|a, b| far(a).total_cmp(&far(b)))
            };
            let mut whole: Vec<(Option<usize>, Letter)> =
                run(&near, 0).into_iter().map(|l| (on(l.0), l)).collect();
            whole.sort_by_key(|l| l.0);
            for k in 0..2 {
                let what = format!("{body:?} to {x}, {y}, {set}, end {k}");
                let trail = run(&far, LINE_SLOTS.len() + 4 + k);
                assert!(trail.len() >= 4, "{what}: precondition: {trail:?}");
                let from = line(&far, link(&far)).far.as_ref().expect("far").own[k].point;
                for pair in trail.windows(2) {
                    if pair[0].0.distance(from) >= pair[1].0.distance(from) {
                        wrong.push(format!("{what}: laid inward"));
                    }
                    if pair[0].3 <= pair[1].3 || pair[0].4 <= pair[1].4 {
                        wrong.push(format!("{what}: fades inward: {pair:?}"));
                        break;
                    }
                }
                let near: Vec<Letter> = match k {
                    0 => whole.iter().map(|l| l.1.clone()).take(2 * trail.len()).collect(),
                    _ => whole
                        .iter()
                        .rev()
                        .map(|l| l.1.clone())
                        .take(2 * trail.len())
                        .collect(),
                };
                let (trail, near) = (walked(&trail), walked(&near));
                // The line of a side that faces away has turned round after a
                // word or so, where a trail goes straight on. Of a text read
                // both ways, a word that is cut shows its end that is read
                // last, not the one its line comes to first.
                let mut words = trail.split(' ');
                let same = match body {
                    _ if *y == 100.0 => {
                        let word = words.find(|word| word.contains(char::is_alphabetic));
                        near.split(' ').take(2).any(|near| Some(near) == word)
                    }
                    [_] => near.contains(&trail),
                    // Down a steep way a text written right to left is read
                    // as it is written, whole.
                    [("שלום ", _), _] if *x == 0.0 || *y < 0.0 => near.contains(&trail),
                    _ => words.all(|word| near.contains(word)),
                };
                if !same {
                    wrong.push(format!("{what}: {trail:?} where the line has {near:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}: {}", wrong.len(), wrong.join("\n"));
}

/// **A short line's marks do not give way to the air at its ends**: a line
/// of touching marks straight down draws as many as its way holds, and
/// more with more room, never fewer.
///
/// Control, seen red: the air at the ends counted in what a count of marks
/// needs.
#[test]
fn test_voice_a_short_line_keeps_its_marks() {
    let mut p = Projected::new(load_map(pair(
        Vec2::new(0.0, 500.0),
        50_000.0,
        ["one", "two"],
        json!({"size": 20.0, "spans": [{"text": "─"}]}),
    )));
    let path = link(&p);
    let high = p.projector.node_rect(ident(&p.doc, 1)).expect("placed").size.y;
    let mut before = 0;
    for gap in 1..=120 {
        edit(&mut p, 2, NodeOp::SetPosition(Vec2::new(0.0, high + gap as f32)));
        let count = first_mark(&p, path).1;
        // As it drew before its ends had air (#419).
        if let Some(want) = [(5, 2), (8, 2), (10, 2), (12, 2), (15, 3)]
            .iter()
            .find(|w| w.0 == gap)
            .map(|w| w.1)
        {
            assert_eq!(count, want, "{gap} between");
        }
        assert!(count >= before, "{gap} between: {count} after {before}");
        before = count;
    }
    assert!(before >= 10, "precondition: a line in the end: {before}");
}

/// **A far line of blanks has its words and its label**, where its trail
/// would end, and is found there: a line with no mark to draw is still
/// drawn.
///
/// Control, seen red: a voice with no trail left out.
#[test]
fn test_voice_of_a_blank_line_has_its_words() {
    let link = json!({"spans": [{"text": " "}], "label": {"spans": [{"text": "why"}]}});
    let mut p = Projected::new(load_map(pair(Vec2::new(900.0, 0.0), 300.0, ["one", "two"], link)));
    let path = self::link(&p);
    for at in [
        Vec2::new(900.0, 0.0),
        Vec2::new(0.0, 900.0),
        Vec2::new(700.0, 700.0),
    ] {
        edit(&mut p, 2, NodeOp::SetPosition(at));
        let own = [1, 2].map(|n| p.projector.reach(ident(&p.doc, n)).expect("placed"));
        for (k, voice) in voices(&p, path).iter().enumerate() {
            assert!(voice.beats.is_empty(), "nothing to lay");
            let (said, words, _) = voice.words.as_ref().expect("its words");
            assert_eq!(said, ["two", "one"][k]);
            let label = voice.label.expect("its label");
            assert!(apart(words, &label) > 0.0, "apart: {words:?}, {label:?}");
            assert!(apart(words, &own[k]) > 40.0, "off its node, as past a trail");
            let end = &line(&p, path).far.as_ref().expect("far").end[k];
            let center = end.center.expect("where it is found");
            assert!(
                apart(words, &Rect::new(center, Vec2::ZERO)) < 0.0,
                "{center} in {words:?}"
            );
        }
    }
}

/// **Voices at one node keep apart**, words and labels included, with air
/// round every text, and off their own node: more than a dozen lines from
/// it to nodes in one quarter of the map round it, and two to one node.
///
/// Controls, each seen red: no trail leaned at all; the air of a text not
/// asked for; the voices at a node not leaned again after a line there is
/// laid.
#[test]
fn test_voice_several_at_one_node_keep_apart() {
    let to = |k: u32| Vec2::from_angle(k as f32 * 0.17 - 0.7) * (2_000.0 + 100.0 * k as f32);
    let mut links: Vec<Value> = (0..11)
        .map(|k| json!({"to": 10 + k, "size": 16.0, "spacing": 12.0}))
        .collect();
    links.push(links[4].clone());
    links[2]["label"] = json!({"spans": [{"text": "and"}]});
    let hub = json!({"min_size": [240.0, 200.0], "sections": [text_section("the hub")], "links": links,
        "frame": {"fit": "repeat", "rings": [{"size": 0.1, "spans": [{"text": "■ "}]}]}});
    let mut nodes = vec![node(1, None, hub)];
    nodes.extend((0..11).map(|k| {
        let at = to(k);
        let said = text_section(["a time to weep", "to laugh", "a season"][k as usize % 3]);
        node(
            10 + k,
            None,
            json!({"position": [at.x, at.y], "sections": [said]}),
        )
    }));
    let mut p = Projected::new(load_map(
        json!({"defaults": {"far_beyond": 500.0}, "nodes": nodes}),
    ));
    let hub = ident(&p.doc, 1);
    let own = p.projector.reach(hub).expect("placed");
    let paths = crate::projection::tests::maps::kids(&p.doc, hub, DocKind::Link);
    let all: Vec<Voice> = paths.iter().map(|&path| voices(&p, path)[0].clone()).collect();
    for (i, a) in all.iter().enumerate() {
        let words = a.words.as_ref().expect("its words").1;
        assert!(apart(&words, &own) > 8.0, "voice {i} off its node");
        for (j, b) in all.iter().enumerate().skip(i + 1) {
            let texts = |v: &Voice| v.boxes().split_off(v.beats.len());
            let (a_texts, b_texts) = (texts(a), texts(b));
            let air = nearest(&a_texts, &b.boxes()).min(nearest(&b_texts, &a.boxes()));
            assert!(air > 12.0, "voices {i} and {j}: air round a text, {air}");
            // Past the two its side's fan holds clear.
            let past = |v: &Voice| v.beats[2..].iter().map(|b| b.0).collect::<Vec<_>>();
            let air = nearest(&past(a), &past(b));
            assert!(air > 0.0, "voices {i} and {j}: trails apart, {air}");
        }
    }
    let label = all[2].label.expect("its label");
    assert_eq!(all[2].beats.len(), all[1].beats.len(), "which hides none of it");
    let beats: Vec<Rect> = all[2].beats.iter().map(|b| b.0).collect();
    assert!(nearest(&[label], &beats) > 0.0, "off its trail");
    assert!(apart(&label, &own) > 0.0, "off its node's ring");
    // Longer or shorter words at one far node, and the voices beside it
    // make room or come back, as a full projection has them.
    let ends_at = |p: &Projected| -> Vec<Rect> {
        let last = |&path: &NodeId| voices(p, path)[0].beats.last().expect("a trail").0;
        paths.iter().map(last).collect()
    };
    let mut others = 0;
    let long = "wherever the wind may go";
    for (k, said) in (1..9).flat_map(|k| [(k, " "), (k, long)]) {
        let section = kid(&p.doc, ident(&p.doc, 10 + k), DocKind::Section);
        let span = kid(&p.doc, section, DocKind::Span);
        let before = ends_at(&p);
        let to = single(DocKind::Span, DocMutation::Span(SpanOp::SetText(said.into())));
        p.apply(request(to, vec![span], "edit")).unwrap();
        p.sync_and_discard();
        p.check()
            .unwrap_or_else(|e| panic!("node {k} says {said:?}: {e}"));
        let moved = before.iter().zip(&ends_at(&p)).filter(|(a, b)| a != b).count();
        others += moved.saturating_sub(1);
    }
    assert!(others > 0, "precondition: an edit moves a voice beside its own");
}

/// **A voice bound to a side goes behind a node its texts cannot keep
/// clear of, as a line does**: its words whole, of its trail what is
/// behind it alone.
///
/// Control, seen red: a far line's runs written as laid.
#[test]
fn test_voice_goes_behind_a_node_in_its_way() {
    let mut map = pair(
        Vec2::new(2_000.0, 0.0),
        500.0,
        ["one", "two"],
        json!({"size": 20.0, "anchors": ["right", "left"]}),
    );
    let small = json!({"position": [0.0, 900.0], "min_size": [40.0, 40.0],
        "sections": [{"spans": [{"text": "■", "size": 30.0}]}]});
    // Wider and higher than its words can go, from within its trail on.
    let wall = json!({"position": [0.0, 9_000.0], "min_size": [60.0, 40.0],
        "sections": [{"spans": [{"text": "■ ■ ■ ■ ■\n".repeat(25), "size": 30.0}]}]});
    let nodes = map["nodes"].as_array_mut().unwrap();
    nodes.extend([node(3, None, small), node(4, None, wall)]);
    let mut p = Projected::new(load_map(map));
    let path = link(&p);
    let [clear, _] = voices(&p, path);
    let onto = |p: &mut Projected, at: Vec2| {
        let size = p.projector.node_rect(ident(&p.doc, 3)).unwrap().size;
        edit(p, 3, NodeOp::SetPosition(at - size * 0.5));
        voices(p, path)[0].clone()
    };
    let words = clear.words.as_ref().unwrap().1;
    let high = p.projector.node_rect(ident(&p.doc, 4)).unwrap().size.y;
    let from = clear.beats[clear.beats.len() * 6 / 10].0.origin.x;
    let behind = Vec2::new(from, words.center().y - 0.5 * high);
    edit(&mut p, 4, NodeOp::SetPosition(behind));
    let on_words = voices(&p, path)[0].clone();
    edit(&mut p, 4, NodeOp::SetPosition(Vec2::new(0.0, 9_000.0)));
    assert!(on_words.words.is_none(), "its words, whole");
    assert!(
        on_words.beats.len() * 2 > clear.beats.len(),
        "its trail before the node stays"
    );
    let middle = clear.beats[clear.beats.len() / 2].0.center();
    let on_trail = onto(&mut p, middle);
    let left = on_trail.beats.len();
    assert!(
        left > 0 && left < clear.beats.len(),
        "what is behind it alone: {left}"
    );
    let back = onto(&mut p, Vec2::new(0.0, 900.0));
    assert_eq!(back.beats, clear.beats, "whole again");
    assert_eq!(back.said(), "two");
}

/// **A crowd of voices draws and tries no more than it is let**: at a node
/// 700 far lines lead from, all one way, each draws a trail of 24 beats
/// at most and its words, and between them they try
/// [`MOST_TRIES`] turns past the first of each: those past it go their
/// own way, and look at nothing: twice the lines look at a quarter more
/// boxes at most.
///
/// Controls, each seen red: one try in 32 counted down; the voices past
/// the last try looking round them all the same.
#[test]
fn test_voice_a_crowd_is_bounded() {
    let crowd = |lines: usize| {
        let links = vec![json!({"to": 2}); lines];
        let map = json!({"defaults": {"far_beyond": 500.0}, "nodes": [
            node(1, None, json!({"links": links, "sections": [text_section("one")]})),
            node(2, None, json!({"position": [9_000.0, 0.0], "sections": [text_section(&"w ".repeat(40))]})),
        ]});
        LOOKED.with(|n| n.set(0));
        let p = Projected::new(load_map(map));
        (p, LOOKED.with(std::cell::Cell::get))
    };
    let (half, (p, all)) = (crowd(350).1, crowd(700));
    assert!(half > 0, "the first look round them");
    assert!(
        all * 4 < half * 5,
        "350 lines look at {half} boxes, and 700 at {all}"
    );
    let paths = crate::projection::tests::maps::kids(&p.doc, ident(&p.doc, 1), DocKind::Link);
    let mut turned = 0;
    for &path in &paths {
        let [a, b] = voices(&p, path);
        assert!(a.beats.len() <= 24 && b.beats.len() <= 24);
        assert!(a.said().chars().count() <= 26, "{:?}", a.said());
        turned += usize::from(aside(&p, path, 0));
    }
    assert!(turned > 0, "the first keep apart");
    // A voice that turns tries one turn at least, one among many most.
    assert!(turned < MOST_TRIES / 8, "the rest go their own way: {turned}");
}

/// A node `far` far lines leave all round, of letters `size` high, and
/// `near` lines of letters `small` high to nodes some 330 away.
fn hub(far: u32, size: f32, near: u32, small: f32) -> Projected {
    let round = |k: u32, of: u32, r: f32| {
        let (sin, cos) = (std::f32::consts::TAU * k as f32 / of as f32).sin_cos();
        json!([r * cos, r * sin])
    };
    let mut links = vec![];
    let mut others = vec![];
    for k in 0..far {
        links.push(json!({"to": 10_000 + k, "size": size}));
        let words = text_section("a time to every purpose");
        let fields = json!({"position": round(k, far, 9_000.0), "sections": [words]});
        others.push(node(10_000 + k, None, fields));
    }
    for k in 0..near {
        links.push(json!({"to": 10 + k, "size": small}));
        let fields = json!({"position": round(k, near, 330.0), "sections": [text_section("near")]});
        others.push(node(10 + k, None, fields));
    }
    let mut nodes = vec![node(
        1,
        None,
        json!({"links": links, "sections": [text_section("hub")]}),
    )];
    nodes.extend(others);
    let map = json!({"defaults": {"far_beyond": 1_500.0}, "nodes": nodes});
    for count in [&DEAR, &MOST_A_WAY, &MOST_LOOKED] {
        count.set(0);
    }
    Projected::new(load_map(map))
}

/// **The voices of a hub as it is drawn pay nothing for the lines round
/// it** (#436): with some dozens of far lines, and near lines among them,
/// or with hundreds, each tries as many ways as it would without any
/// price on what it looks at.
///
/// Controls, each seen red: nothing free of all else than voices, and
/// nothing free of voices.
#[test]
fn test_near_lines_cost_the_voices_of_a_hub_nothing() {
    for (far, near) in [(12, 5), (36, 11), (200, 11)] {
        hub(far, 20.0, near, 14.0);
        let most = MOST_A_WAY.get();
        assert!(most > LOOKS_A_TRY, "precondition: {far} and {near}: {most}");
        assert_eq!(DEAR.get(), 0, "{far} far lines, {near} near");
    }
}

/// **Many near lines beside many far ones are paid for** (#436): where a
/// way looks at more of their boxes than [`FREE_OTHERS`], it counts as
/// several, so the node's voices look at no more than their tries pay for.
///
/// Control, seen red: near lines' boxes never priced.
#[test]
fn test_voices_among_many_near_lines_look_at_what_their_tries_pay_for() {
    hub(60, 120.0, 250, 1.0);
    let (way, all) = (MOST_A_WAY.get(), MOST_LOOKED.get());
    assert!(way > 2 * FREE_OTHERS, "precondition: {way} boxes a way");
    // What a way has for nothing, and what it is paid for past that.
    assert!(all <= MOST_TRIES * (FREE_OTHERS + LOOKS_A_TRY), "{all} boxes");
}

/// **What the lines at a node hold clear of its voices is bounded by the
/// place, not by how many they are**: of 4,000 that leave one point no
/// more boxes lie round it than twice what 400 give, and each holds the
/// ink it stands for.
///
/// Controls, each seen red: a box for every step of every path; the first
/// box of a place kept as it is, not grown to hold the next.
#[test]
fn test_voice_near_lines_hold_no_more_than_their_place() {
    let own = Rect::new(Vec2::splat(-20.0), Vec2::splat(40.0));
    let fan = |paths: usize| -> Vec<Leaving> {
        let way = |k: usize| Vec2::from_angle(k as f32 / paths as f32) * 400.0;
        let path = |k: usize| Leaving {
            curves: vec![Curve::Line(Vec2::ZERO, way(k))],
            radius: 8.0,
        };
        (0..paths).map(path).collect()
    };
    let boxes = [400, 1_000].map(|n| boxes_along(&fan(n), own, 100.0));
    assert!(
        boxes[0].len() > 100 && boxes[1].len() < 2 * boxes[0].len(),
        "{} boxes of 400 lines, {} of 4,000",
        boxes[0].len(),
        boxes[1].len()
    );
    for path in fan(400) {
        let on = path.curves[0].point(0.1);
        let ink = Rect::new(on - 2.0, Vec2::splat(4.0));
        let holds = |b: &Rect| (b.union(&ink).size - b.size).max_element() <= 1e-3;
        assert!(boxes[0].iter().any(holds), "{on} lies in none");
    }
}

/// Whether every whole place from `from` to `to` along x at `y` lies in
/// one of `boxes`.
fn boxed(boxes: &[Rect], from: f32, to: f32, y: f32) -> bool {
    (from as i32..=to as i32).all(|x| {
        let on = Vec2::new(x as f32, y);
        boxes
            .iter()
            .any(|b| on.cmpge(b.origin - 1e-3).all() && on.cmple(b.max() + 1e-3).all())
    })
}

/// A path of one `curve`, 1 wide either side.
fn thin(curve: Curve) -> [Leaving; 1] {
    [Leaving {
        curves: vec![curve],
        radius: 1.0,
    }]
}

/// **A path as long as a lay draws is boxed where it runs along the
/// node**: a line 2 above a node 50 wide, running from `-1e13` to `1e13`,
/// is boxed all along it, as one from `-1e3` to `1e3` is — the halvings
/// reach down to the piece next to the node.
///
/// Control: 24 halvings at most, not 64, is red.
#[test]
fn test_boxes_along_reach_along_a_path_as_long_as_a_lay_draws() {
    let own = Rect::new(Vec2::ZERO, Vec2::new(50.0, 20.0));
    for far in [1e3_f32, 1e13] {
        let path = thin(Curve::Line(Vec2::new(-far, -2.0), Vec2::new(far, -2.0)));
        let boxes = boxes_along(&path, own, 20.0);
        assert!(boxed(&boxes, 0.0, 50.0, -2.0), "{far}: {} boxes", boxes.len());
    }
}

/// **One path is boxed at no more than `NEAR_SAMPLE_CAP` points**: a line
/// along a node 100,000 wide is boxed from its start for more than a
/// thousand steps, and not halfway along.
///
/// Control: a cap of 2²⁰ points is red at the second assertion.
#[test]
fn test_boxes_along_stop_at_the_sample_cap() {
    let own = Rect::new(Vec2::ZERO, Vec2::new(100_000.0, 20.0));
    let path = thin(Curve::Line(Vec2::new(0.0, -2.0), Vec2::new(100_000.0, -2.0)));
    let boxes = boxes_along(&path, own, 20.0);
    assert!(boxed(&boxes, 0.0, 1_000.0, -2.0), "{} boxes", boxes.len());
    assert!(!boxed(&boxes, 50_000.0, 50_000.0, -2.0), "{} boxes", boxes.len());
}

/// **A curve with no finite speed bound is halved, not passed over**: a
/// quadratic from a node's right side through `(3e38, 10)` to
/// `(-3e38, 10)` — legs past the largest `f32` — is boxed where it leaves.
///
/// Control: such a piece passed over is red.
#[test]
fn test_boxes_along_halve_a_curve_with_no_finite_speed_bound() {
    let own = Rect::new(Vec2::ZERO, Vec2::new(50.0, 20.0));
    let on = |x: f32| Vec2::new(x, 10.0);
    let path = thin(Curve::Quadratic(on(50.0), on(3e38), on(-3e38)));
    let boxes = boxes_along(&path, own, 20.0);
    assert!(boxed(&boxes, 50.0, 50.0, 10.0), "{boxes:?}");
}
