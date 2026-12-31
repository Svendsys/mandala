// SPDX-License-Identifier: MPL-2.0

//! Lines of words that leave one side of a node, or arrive at one (#431,
//! ruling B66.1): each held out to where the whole of it clears its
//! neighbors. Read from the inks the projector placed.

use glam::Vec2;
use serde_json::{json, Value};

use crate::arena::NodeId;
use crate::document::element::DocKind;
use crate::document::mutation::ops::{DocMutation, SpanOp};
use crate::document::tests::writer_support::{request, single};
use crate::flow::{inked, Curve, PlacedGlyph, Rect};
use crate::projection::state::{LineState, UnitBody};
use crate::projection::tests::connector_tests::line;
use crate::projection::tests::maps::{ident, kid, load_map, node};
use crate::projection::tests::support::{fonts, Projected};

/// Words with tall letters and low ones, their first letters both.
const WORDS: [&str; 5] = [
    "the first day ✦ ",
    "joy and gladness ✦ ",
    "light by day ✦ ",
    "every living thing ✦ ",
    "yet a little while ✦ ",
];

/// What the lines between those of words may hold: marks, by each fit.
const MARKS: [(&str, &str); 4] = [
    ("·", "repeat"),
    ("✦ · ✦ · ✦ · ✦", "once"),
    ("✦ · ✦ · ✦ · ✦", "spread"),
    ("✦ · ✦ · ✦ · ✦", "fit"),
];

/// A fan at node 1: its far nodes, whether they stand to the right or
/// below, how far off, and whether their lines leave node 1 or arrive.
#[derive(Clone, Copy, Debug)]
struct Fan {
    lines: usize,
    level: bool,
    far: f32,
    arrives: bool,
    /// Every other line is of marks: their text and its fit.
    marks: Option<(&'static str, &'static str)>,
    /// The far nodes stand to one side of node 1's middle, not about it.
    aside: bool,
}

impl Fan {
    /// The text of line `k` and its fit.
    fn text(&self, k: usize) -> (&'static str, &'static str) {
        match self.marks {
            Some(marks) if k % 2 == 1 => marks,
            _ => (WORDS[k % WORDS.len()], "repeat"),
        }
    }

    fn map(&self) -> Value {
        let (sides, step) = if self.level {
            (["right", "left"], 130.0)
        } else {
            (["bottom", "top"], 220.0)
        };
        let mut nodes = vec![node(1, None, json!({"min_size": [160.0, 80.0]}))];
        for k in 0..self.lines {
            let middle = if self.aside {
                0.0
            } else {
                0.5 * (self.lines - 1) as f32
            };
            let across = (k as f32 - middle) * step;
            let at = if self.level {
                [self.far, across]
            } else {
                [across, self.far]
            };
            let (text, fit) = self.text(k);
            let mut path = json!({
                "size": 17.0,
                "fit": fit,
                "spans": [{"text": text}],
                "anchors": if self.arrives { [sides[1], sides[0]] } else { sides },
            });
            let mut fields = json!({"min_size": [120.0, 40.0], "position": at});
            if self.arrives {
                path["to"] = json!(1);
                fields["links"] = json!([path]);
            } else {
                fields["connector"] = path;
            }
            nodes.push(node(10 + k as u32, (!self.arrives).then_some(1), fields));
        }
        json!({ "nodes": nodes })
    }

    /// The element of line `k`.
    fn id(&self, p: &Projected, k: usize) -> NodeId {
        let kind = if self.arrives {
            DocKind::Link
        } else {
            DocKind::Connector
        };
        kid(&p.doc, ident(&p.doc, 10 + k as u32), kind)
    }
}

/// A line of a fan at node 1, read there: its hold and whether that is a
/// quarter of its chord, as far as it may go; the point it leaves and which
/// way; its inks.
struct Read {
    hold: f32,
    turn: f32,
    capped: bool,
    from: Vec2,
    way: Vec2,
    inks: Vec<Rect>,
}

impl Read {
    /// How far out along its own way the line's nearest ink stands.
    fn begins(&self) -> f32 {
        let out = |r: &Rect| (r.center() - self.from).dot(self.way);
        self.inks.iter().map(out).fold(f32::INFINITY, f32::min)
    }
}

fn read(p: &Projected, fan: &Fan, k: usize) -> Read {
    let id = fan.id(p, k);
    let (_, curves) = line(&p.projector, id);
    let Some(UnitBody::Line(state)) = p.projector.units.get(&id).map(|u| &u.body) else {
        panic!("a drawn line");
    };
    let state: &LineState = state;
    let (first, last) = (&curves[0], &curves[curves.len() - 1]);
    let chord = first.point(0.0).distance(last.point(1.0));
    let (from, way) = if fan.arrives {
        (last.point(1.0), -last.derivative(1.0))
    } else {
        (first.point(0.0), first.derivative(0.0))
    };
    let fanned = state.fans[usize::from(fan.arrives)];
    let hold = fanned.hold;
    Read {
        hold,
        turn: fanned.turn,
        capped: hold >= 0.25 * chord - 1e-3,
        from,
        way: way.normalize(),
        inks: inks(p, id),
    }
}

/// The inks of line `id`'s placed glyphs.
pub(super) fn inks(p: &Projected, id: NodeId) -> Vec<Rect> {
    let (body, _) = line(&p.projector, id);
    // A run of words is shaped with no inks of its own.
    let run = inked(&body.run, fonts().fonts());
    let ink = |g: &PlacedGlyph| {
        let ink = run.glyphs[g.glyph as usize].ink?;
        let pen = g.pos + Vec2::new(0.0, run.baseline());
        Some(Rect::new(pen + ink.min, ink.max - ink.min))
    };
    body.placed.glyphs.iter().filter_map(ink).collect()
}

/// How far two boxes lie over each other: the lesser of their common
/// width and height, negative where they are apart.
pub(super) fn over(a: &Rect, b: &Rect) -> f32 {
    (a.max().min(b.max()) - a.origin.max(b.origin)).min_element()
}

/// No two letters of two lines of a fan overlap, for 2 to 9 lines of words,
/// or of words and marks of each fit by turns, at a level side and a turned
/// one, leaving and arriving, near and far, the far nodes about its middle
/// and all to one side of it; each begins where its hold ends, and they leave
/// in the order their far nodes stand in, none crossing another. Five and
/// more that all bend to one side within 300 units have no room to, and are
/// not asked about. Only a line held out by a quarter of its chord, as far as
/// it may go, may still meet a neighbor, and it still begins there.
#[test]
fn test_projection_no_letter_of_a_fan_of_words_meets_its_neighbor() {
    let (mut clear, mut capped) = ([0; 5], 0);
    let mut met = Vec::new();
    for lines in 2..=9 {
        for bits in 0..16 * clear.len() {
            let on = |bit: usize| bits >> bit & 1 == 1;
            let fan = Fan {
                lines,
                level: on(0),
                far: if on(1) { 420.0 } else { 1000.0 },
                arrives: on(2),
                aside: on(3),
                marks: (bits >> 4).checked_sub(1).map(|k| MARKS[k]),
            };
            // As little room have eight below and as near, four to a side,
            // with marks as tall as the letters between them.
            let tall = fan.marks.is_some_and(|m| m != MARKS[0]);
            let bent = fan.aside && lines > 4 || !fan.level && tall && lines > 7;
            if fan.far < 1000.0 && bent {
                continue;
            }
            let p = Projected::new_shared(load_map(fan.map()));
            let read: Vec<Read> = (0..lines).map(|k| read(&p, &fan, k)).collect();
            let turned = |k: usize| read[k + 1].turn - read[k].turn;
            assert!(
                (0..lines - 1).all(|k| turned(k) * turned(0) > 0.0),
                "{fan:?}: the lines leave in the order of their far nodes, turned {:?}",
                read.iter().map(|r| r.turn).collect::<Vec<_>>()
            );
            for (k, line) in read.iter().enumerate() {
                let begins = line.begins();
                assert!(line.hold > 0.0, "{fan:?}: line {k} is not held out");
                // Marks laid once end where they do.
                let ends = fan.arrives && fan.text(k).1 == "once";
                assert!(
                    begins >= line.hold - 0.01 && (ends || begins <= line.hold + 40.0),
                    "{fan:?}: line {k} is held out {} and begins at {begins}",
                    line.hold
                );
                for (j, other) in read.iter().enumerate().skip(k + 1) {
                    if line.capped || other.capped {
                        capped += 1;
                        continue;
                    }
                    clear[bits >> 4] += 1;
                    let most = line
                        .inks
                        .iter()
                        .flat_map(|a| other.inks.iter().map(move |b| over(a, b)))
                        .fold(f32::NEG_INFINITY, f32::max);
                    if most > 0.0 {
                        met.push(format!("{fan:?}: lines {k} and {j} overlap by {most}"));
                    }
                }
            }
        }
    }
    assert!(
        met.is_empty(),
        "{} pairs, of them {:#?}",
        met.len(),
        &met[..met.len().min(12)]
    );
    assert!(
        clear.iter().all(|&n| n > 200) && capped > 0,
        "precondition: {clear:?} pairs of lines not capped, {capped} capped"
    );
}

/// The placed fan, line by line, for telling that an edit moved it.
fn starts(p: &Projected, fan: &Fan, of: impl Iterator<Item = usize>) -> Vec<(f32, Vec<Curve>)> {
    of.map(|k| (read(p, fan, k).hold, line(&p.projector, fan.id(p, k)).1.to_vec()))
        .collect()
}

/// Edits in place equal a full projection: a line that leaves a fan of
/// words and joins it again, and one that turns from marks to words, to
/// lower words and back. Its neighbors of dots are held out further for it,
/// then less far, and then as before; marks of any other fit are held out
/// for the words, and only for them.
#[test]
fn test_projection_a_fan_of_words_edited_in_place_is_as_laid_whole() {
    use crate::document::mutation::compose;
    use crate::document::writer::EditRequest;
    for (level, arrives) in [(true, false), (true, true), (false, false)] {
        let fan = Fan {
            lines: 5,
            level,
            far: 1000.0,
            arrives,
            marks: None,
            aside: false,
        };
        let mut p = Projected::new(load_map(fan.map()));
        let five = starts(&p, &fan, 0..5);
        let middle = ident(&p.doc, 12);
        let steps = compose::delete(&p.doc, &[middle]).unwrap();
        p.apply(EditRequest::new(steps, "delete a line's node")).unwrap();
        p.check().unwrap();
        let others = [0, 1, 3, 4];
        let four = starts(&p, &fan, others.into_iter());
        assert!(
            four.iter().zip(others).all(|(a, k)| a.0 < five[k].0 - 1.0),
            "{fan:?}: with fewer neighbors each is held out less"
        );
        assert!(p.doc.undo().is_some(), "the deletion is undone");
        p.sync_and_discard();
        p.check().unwrap();
        assert_eq!(starts(&p, &fan, 0..5), five, "{fan:?}: joined again");

        // Marks all, then one line of them words, then marks again.
        for (marks, fit) in MARKS {
            let mut map = fan.map();
            for k in 1..=5 {
                let node = &mut map["nodes"][k];
                let path = if arrives {
                    &mut node["links"][0]
                } else {
                    &mut node["connector"]
                };
                path["spans"] = json!([{"text": marks}]);
                path["fit"] = json!(fit);
            }
            let mut p = Projected::new(load_map(map));
            let span = kid(&p.doc, fan.id(&p, 2), DocKind::Span);
            let mut say = |text: &str| {
                let edit = single(DocKind::Span, DocMutation::Span(SpanOp::SetText(text.into())));
                p.apply(request(edit, vec![span], "other text")).unwrap();
                p.check().unwrap();
                let out: Vec<(f32, f32)> = [0, 1, 3, 4]
                    .map(|k| read(&p, &fan, k))
                    .map(|line| (line.hold, line.begins()))
                    .to_vec();
                (starts(&p, &fan, 0..5), out)
            };
            let ((before, near), (tall, held)) = (say(marks), say(WORDS[1]));
            let ((low, _), (back, again)) = (say("sea "), say(marks));
            assert_eq!(
                (&back, &again),
                (&before, &near),
                "{fan:?}: {fit} marks as before"
            );
            let further = |a: &[(f32, Vec<Curve>)], b: &[(f32, Vec<Curve>)]| {
                a.iter().zip(b).all(|(a, b)| a.0 > b.0 + 1.0)
            };
            assert!(
                fit != "repeat" || further(&tall, &low) && further(&low, &before),
                "{fan:?}: beside words, dots are held out further, and more beside taller ones"
            );
            assert!(
                held.iter().all(|&(hold, begins)| begins >= hold - 0.01),
                "{fan:?}: beside words {fit} marks begin where the hold ends: {held:?}"
            );
            assert!(
                fit == "repeat"
                    || arrives && fit == "once"
                    || near.iter().all(|&(hold, begins)| begins < hold - 1.0),
                "{fan:?}: beside marks {fit} marks do not: {near:?}"
            );
        }
    }
}
