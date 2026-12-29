// SPDX-License-Identifier: MPL-2.0

//! A far voice (#421): what a line drawn as portals draws at each of its
//! ends. The line itself, for a few beats, growing smaller and fainter on
//! its way to the other node — its *trail* — and past them, small and in
//! its color, the first words of the node it leads to.

use glam::Vec2;
use unicode_segmentation::UnicodeSegmentation;

use crate::arena::NodeId;
use crate::document::element::{DocElement, DocKind};
use crate::document::resolve::{resolve_text_in, Binding, Input as DocInput, ResolvedText};
use crate::document::values::{FontSize, Rgba};
use crate::engine::tree::Tree;
use crate::flow::{Curve, Rect, TrailEnd};
use crate::projection::geometry::{label_center, reach};
use crate::projection::input::{ProjectionInput, Reads};
use crate::projection::state::Attach;

/// How long a trail is, in sizes of the line's glyphs, and the fewest and
/// the most inks it is made of.
const LENGTH: f32 = 6.5;
const FEWEST: usize = 7;
const MOST: usize = 24;

/// How much wider its last gap is than its first, as a share of the
/// size: a line coming apart.
const LOOSE: f32 = 0.25;

/// How much smaller than its first ink a trail's last is, as a share of
/// the first.
const SHRINK: f32 = 0.45;

/// How opaque a trail's last ink is, as a share of its first.
const FAINTEST: f32 = 0.2;

/// The words' size, as a share of the line's glyphs' size.
const WORDS_SIZE: f32 = 0.95;

/// How opaque the words are, as a share of the line's own color.
const WORDS_ALPHA: f32 = 0.75;

/// The most characters of the other node's text the words quote.
const WORDS_LEN: usize = 24;

/// The gap between a trail's last ink and the words, as a share of the
/// words' size.
const WORDS_GAP: f32 = 0.4;

/// The least the way a trail leans to goes outward from its side, as the
/// cosine of the angle between them.
const LEAST_OUTWARD: f32 = 0.35;

/// How far a trail goes straight out before it bends to its way, and how
/// far its way's own handle reaches, as a share of its length.
const LEAN: f32 = 0.35;

/// `style` at `size` times its size and `alpha` times as opaque.
fn dimmed(style: &ResolvedText, size: f32, alpha: f32) -> ResolvedText {
    let points = match style.size {
        FontSize::Pt(points) | FontSize::Rel(points) => points,
    };
    let Rgba([r, g, b, a]) = style.color;
    ResolvedText {
        size: FontSize::Pt(points * size),
        color: Rgba([r, g, b, (f32::from(a) * alpha).round() as u8]),
        ..style.clone()
    }
}

/// The spans a trail is shaped from, one a beat, of a body's `spans`: its
/// characters in their own styles, over and over, each smaller and
/// fainter than the one before; from the body's end back with `back`, as
/// the line comes in there. Empty for a body of blanks.
pub(crate) fn trail_spans(
    spans: &[(String, ResolvedText)],
    count: usize,
    back: bool,
) -> Vec<(String, ResolvedText)> {
    // The characters, each with the blanks after it.
    let mut beats: Vec<(String, &ResolvedText)> = Vec::new();
    for (text, style) in spans {
        for grapheme in text.graphemes(true) {
            match beats.last_mut() {
                Some((beat, _)) if grapheme.trim().is_empty() => beat.push_str(grapheme),
                None if grapheme.trim().is_empty() => {}
                _ => beats.push((grapheme.to_owned(), style)),
            }
        }
    }
    if back {
        beats.reverse();
    }
    (0..count)
        .zip(beats.iter().cycle())
        .map(|(k, (beat, style))| {
            let t = k as f32 / (count - 1) as f32;
            let style = dimmed(style, 1.0 - SHRINK * t, 1.0 - (1.0 - FAINTEST) * t);
            (beat.clone(), style)
        })
        .collect()
}

/// The first words of `text`: as many whole ones as [`WORDS_LEN`]
/// characters hold, no further than its first line where that holds two,
/// and ` …` where there is more. `None` for a text of blanks.
fn opening(text: &str) -> Option<String> {
    let text = text.trim();
    let mut words = String::new();
    let mut count = 0;
    let mut more = false;
    'lines: for line in text.lines() {
        for word in line.split_whitespace() {
            let room = WORDS_LEN.saturating_sub(words.graphemes(true).count() + usize::from(count > 0));
            if word.graphemes(true).count() > room {
                if count == 0 {
                    words.extend(word.graphemes(true).take(WORDS_LEN));
                }
                more = true;
                break 'lines;
            }
            if count > 0 {
                words.push(' ');
            }
            words.push_str(word);
            count += 1;
        }
        if count > 1 {
            more = text.lines().count() > 1;
            break;
        }
    }
    if words.is_empty() {
        return None;
    }
    if more {
        // A comma or a dash the cut leaves hanging goes with it.
        let whole = words.trim_end_matches([',', ';', ':', '-', '–', '—', ' ']).len();
        if whole > 0 {
            words.truncate(whole);
        }
        words.push_str(" …");
    }
    Some(words)
}

/// The words that name `node` at the far end of a line whose glyphs there
/// are in `own`: its first text's first words, in its font and the line's
/// color. `None` for a node with no text.
pub(crate) fn words(
    tree: &Tree<DocElement>,
    node: NodeId,
    own: &ResolvedText,
    reads: &mut Vec<ProjectionInput>,
) -> Option<(String, ResolvedText)> {
    let arena = tree.arena();
    let of = |id: NodeId, kind: DocKind| -> Vec<NodeId> {
        id.children(arena)
            .filter(|&c| arena[c].get().kind() == kind)
            .collect()
    };
    reads.push(ProjectionInput::Doc(DocInput::Row(node)));
    for section in of(node, DocKind::Section) {
        reads.push(ProjectionInput::Doc(DocInput::Row(section)));
        let mut text = String::new();
        let mut first = None;
        for span in of(section, DocKind::Span) {
            if let DocElement::Span(data) = arena[span].get() {
                if first.is_none() && !data.text.trim().is_empty() {
                    first = Some(span);
                }
                text.push_str(&data.text);
            }
        }
        if let (Some(span), Some(words)) = (first, opening(&text)) {
            let font = resolve_text_in(tree, span, Binding::Climb, &mut Reads(reads));
            let line = dimmed(own, WORDS_SIZE, WORDS_ALPHA);
            let style = ResolvedText {
                size: line.size,
                color: line.color,
                ..font
            };
            return Some((words, style));
        }
    }
    None
}

/// The path a trail about `length` long takes from `attach`: out of its
/// side turned by `turn`, as the line leaves it, then straight toward
/// `toward`, turned by `lean` from there; a `straight` line's straight
/// there from the start.
pub(crate) fn trail_path(
    attach: &Attach,
    (turn, lean): (f32, f32),
    toward: Vec2,
    length: f32,
    straight: bool,
) -> Vec<Curve> {
    let way = (toward - attach.point).try_normalize().unwrap_or(attach.normal);
    let way = Vec2::from_angle(lean).rotate(way);
    // Never back over its own node.
    let across = way - attach.normal * way.dot(attach.normal);
    let way = match across.try_normalize() {
        Some(across) if way.dot(attach.normal) < LEAST_OUTWARD => {
            attach.normal * LEAST_OUTWARD + across * (1.0 - LEAST_OUTWARD * LEAST_OUTWARD).sqrt()
        }
        _ => way,
    };
    let from = attach.point;
    if straight {
        return vec![Curve::Line(from, from + way * length)];
    }
    let out = Vec2::from_angle(turn).rotate(attach.normal);
    let bend = from + out * (LEAN * length);
    let to = bend + way * (LEAN * length);
    vec![Curve::Quadratic(from, bend, to)]
}

/// How many inks a trail has whose line's glyphs, of size `points`, come
/// `beat` apart.
pub(crate) fn beats(beat: f32, points: f32) -> usize {
    let each = beat * (1.0 - 0.5 * SHRINK) + 0.5 * loose(points);
    let count = (LENGTH * points / each).round();
    (count as usize).clamp(FEWEST, MOST)
}

/// How much wider the last gap of a trail of glyphs of size `points` is
/// than its first.
pub(crate) fn loose(points: f32) -> f32 {
    LOOSE * points
}

/// The box round the words of `size`, shaped `points` high, past a
/// trail's end: the way it ends runs on into their middle, clear of its
/// last ink by [`WORDS_GAP`].
pub(crate) fn words_box(end: &TrailEnd, size: Vec2, points: f32) -> Rect {
    // Their ink's height, about: a line's box is mostly leading.
    let size = Vec2::new(size.x, 0.75 * points);
    let last = end.ink;
    let clear = (size + last.size) * 0.5 + Vec2::splat(WORDS_GAP * points);
    // The way out, as far as the side of the square round it.
    let way = end.dir / end.dir.abs().max_element().max(f32::EPSILON);
    let center = last.origin + last.size * 0.5 + way * clear;
    Rect::new(center - size * 0.5, size)
}

/// What the line's own label covers beside a trail that ends going `dir`:
/// off its middle by the label's `offset`, as beside any line; with none,
/// just clear of the trail's marks, on the side its words do not lean to.
pub(crate) fn label_box(path: &[Curve], label: Vec2, dir: Vec2, offset: f32, points: f32) -> Rect {
    // A line's box is mostly leading.
    let size = Vec2::new(label.x, 0.7 * label.y);
    let on = label_center(path, 0.5, 0.0);
    let mut off = label_center(path, 0.5, 1.0) - on;
    if offset != 0.0 {
        return Rect::new(on + off * offset - size * 0.5, size);
    }
    let wrong = if dir.y.abs() < LEVEL {
        off.y > 0.0
    } else {
        off.x * dir.x < 0.0
    };
    if wrong {
        off = -off;
    }
    let clear = reach(off, size) + LABEL_GAP * points;
    Rect::new(on + off * clear - size * 0.5, size)
}

/// A trail this close to level has its label above it.
const LEVEL: f32 = 0.1;
/// The air between a trail's middle and its label, in the trail's sizes.
const LABEL_GAP: f32 = 0.4;

/// The turns a voice may take from its own way to keep clear of what is
/// round it, the nearest first: its own, then either way by
/// [`TURN_STEP`] more at a time, as far as [`TURNS`] steps.
pub(crate) fn turns() -> impl Iterator<Item = f32> {
    std::iter::once(0.0).chain((1..=TURNS).flat_map(|k| [1.0, -1.0].map(|side| side * k as f32 * TURN_STEP)))
}

/// Six degrees.
const TURN_STEP: f32 = std::f32::consts::PI / 30.0;
const TURNS: usize = 12;

/// What a voice covers: its trail's inks and its words' box.
#[derive(Clone, Debug, Default)]
pub(crate) struct Covers(pub(crate) Vec<Rect>);

impl Covers {
    /// How much of it lies within `air` of `other`.
    pub(crate) fn meets(&self, other: &Rect, air: f32) -> usize {
        let near = |own: &&Rect| {
            let (a, b) = (own.origin - air, own.max() + air);
            a.x < other.max().x && other.origin.x < b.x && a.y < other.max().y && other.origin.y < b.y
        };
        self.0.iter().filter(near).count()
    }
}
