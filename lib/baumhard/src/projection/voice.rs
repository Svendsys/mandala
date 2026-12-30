// SPDX-License-Identifier: MPL-2.0

//! A far voice (#421): what a line drawn as portals draws at each of its
//! ends. The line itself, for a few beats, growing smaller and fainter on
//! its way to the other node — its *trail* — and past them, small and in
//! its color, the first words of the node it leads to.
//!
//! What keeps the voices of a map apart: two at one node each turn a
//! little from their own way where they would meet, by what [`Taken`]
//! holds of what is round the node; the two of one line, which face each
//! other, draw no more than fits between them ([`share`]).

use glam::Vec2;
use rustc_hash::FxHashMap;
use unicode_segmentation::UnicodeSegmentation;

use crate::arena::NodeId;
use crate::document::element::{DocElement, DocKind};
use crate::document::resolve::{resolve_text_in, Binding, Input as DocInput, ResolvedText};
use crate::document::values::{FontSize, Rgba};
use crate::engine::tree::Tree;
use crate::flow::{Curve, Rect, ShapedRun, TrailEnd};
use crate::projection::geometry::{left_normal, reach};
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
const FAINTEST: f32 = 0.3;

/// The words' size, as a share of the line's glyphs' size.
const WORDS_SIZE: f32 = 0.95;

/// How opaque the words are, as a share of the line's own color.
const WORDS_ALPHA: f32 = 0.75;

/// The most characters of the other node's text the words quote.
const WORDS_LEN: usize = 24;

/// The gap between a trail's last ink and the words, as a share of the
/// words' size.
const WORDS_GAP: f32 = 0.4;

/// The height of the words' ink, about, as a share of their size: a line's
/// box is mostly leading.
const WORDS_HIGH: f32 = 0.75;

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
            let t = k as f32 / (count - 1).max(1) as f32;
            let style = dimmed(style, 1.0 - SHRINK * t, 1.0 - (1.0 - FAINTEST) * t);
            (beat.clone(), style)
        })
        .collect()
}

/// The first words of `text`: as many whole ones as [`WORDS_LEN`]
/// characters hold, no further than the line that brings it to two, and
/// ` …` where there is more. `None` for a text of blanks.
fn opening(text: &str) -> Option<String> {
    let text = text.trim();
    let mut words = String::new();
    let mut count = 0;
    let mut more = false;
    let mut lines = text.lines();
    'lines: while let Some(line) = lines.next() {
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
            more = lines.next().is_some();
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
/// color. `None` for a node with no text. Records what it reads: the
/// rows and the text it looks for them in, and the style of the span
/// their font is.
///
/// Cost: O(the node's sections and spans, and their text, as far as the
/// first section that holds any).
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
        reads.push(ProjectionInput::Text(section));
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
    let size = Vec2::new(size.x, WORDS_HIGH * points);
    let last = end.ink;
    let clear = (size + last.size) * 0.5 + Vec2::splat(WORDS_GAP * points);
    // The way out, as far as the side of the square round it.
    let way = end.dir / end.dir.abs().max_element().max(f32::EPSILON);
    let center = last.origin + last.size * 0.5 + way * clear;
    Rect::new(center - size * 0.5, size)
}

/// What the line's own label covers beside a trail: off its middle by the
/// label's `offset`, as beside any line; with none, just clear of the
/// trail's marks, so that its line's `gap` hides none of them, on the side
/// its words do not lean to.
pub(crate) fn label_box(end: &TrailEnd, label: Vec2, offset: f32, gap: f32, points: f32) -> Rect {
    // A line's box is mostly leading.
    let size = Vec2::new(label.x, 0.7 * label.y);
    let ((on, along), dir) = (end.mid, end.dir);
    let mut off = left_normal(along);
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
    let clear = reach(off, label_reach(label, gap, points)) + reach(off, end.first);
    Rect::new(on + off * clear - size * 0.5, size)
}

/// The box a trail's marks keep out of round a label `label` large: that
/// its line's `gap` keeps them out of, and a little more.
fn label_reach(label: Vec2, gap: f32, points: f32) -> Vec2 {
    label + Vec2::splat(2.0 * gap.max(0.0) + LABEL_GAP * points)
}

/// A trail this close to level has its label above it.
const LEVEL: f32 = 0.1;
/// What stands a label off its trail's marks past its line's gap, in the
/// trail's sizes.
const LABEL_GAP: f32 = 0.1;

/// The turns a voice may take from its own way to keep clear of what is
/// round it, the nearest first: its own, then either way by
/// [`TURN_STEP`] more at a time, as far as [`TURNS`] steps.
pub(crate) fn turns() -> impl Iterator<Item = f32> {
    std::iter::once(0.0).chain((1..=TURNS).flat_map(|k| [1.0, -1.0].map(|side| side * k as f32 * TURN_STEP)))
}

/// Six degrees.
const TURN_STEP: f32 = std::f32::consts::PI / 30.0;
const TURNS: usize = 12;

/// How far a trail reaches from where its line is anchored, at most and
/// whichever way it leans.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Extent {
    /// Where its first ink may lie at the furthest.
    start: f32,
    /// How far each beat goes on at most, and all of them.
    each: f32,
    all: f32,
    /// How many beats it has.
    count: usize,
    /// The size of its last ink, and half the diagonal of its largest.
    last: Vec2,
    widest: f32,
}

impl Extent {
    /// Of the trail `run` of `count` beats, its first ink no further out
    /// than `start` but for its own size, its beats `spacing` further
    /// apart than their letters set them. O(its glyphs).
    pub(crate) fn of(run: &ShapedRun, count: usize, start: f32, spacing: f32) -> Self {
        let slack = loose(run.line_height / 1.2);
        let (mut longest, mut all, mut inks, mut last) = (0.0_f32, 0.0, 0_usize, Vec2::ZERO);
        let mut widest = 0.0_f32;
        let mut step = 0.0;
        for g in &run.glyphs {
            // A blank widens the beat before it.
            let mut more = g.advance.max(0.0);
            if let Some(ink) = g.ink {
                last = ink.max - ink.min;
                widest = widest.max(0.5 * last.length());
                more = (g.advance - last.x).max(0.0) + last.length() + spacing.max(0.0);
                step = 0.0;
                inks += 1;
            }
            all += more;
            step += more;
            longest = longest.max(step);
        }
        let (count, first) = (count.max(1), run.glyphs.iter().find_map(|g| g.ink));
        Self {
            start: start + first.map_or(0.0, |i| (i.max - i.min).length()),
            each: longest * inks.div_ceil(count) as f32 + slack,
            all: all + 0.5 * slack * count as f32,
            count,
            last,
            widest,
        }
    }

    /// How far all of it reaches.
    fn reach(&self) -> f32 {
        self.start + self.all
    }

    /// How far along `axis`, a unit way, it reaches with words of `size`,
    /// shaped `points` high, past it.
    pub(crate) fn with_words(&self, axis: Vec2, size: Vec2, points: f32) -> f32 {
        let size = Vec2::new(size.x, WORDS_HIGH * points);
        let clear = (size + self.last) * 0.5 + Vec2::splat(WORDS_GAP * points);
        self.reach() + axis.abs().dot(clear + 0.5 * size)
    }

    /// How far along `axis`, a unit way, a label of `size` beside its
    /// middle reaches, `offset` off it.
    pub(crate) fn with_label(&self, axis: Vec2, size: Vec2, offset: f32, gap: f32, points: f32) -> f32 {
        let off = 0.5 * label_reach(size, gap, points).length() + self.widest;
        let off = offset.abs().max(off);
        self.start + 0.5 * self.all + off + axis.abs().dot(0.5 * size)
    }
}

/// The air two facing voices leave between them, in their sizes.
const FACING_AIR: f32 = 1.5;

/// What the two voices of a line draw whose anchors are `distance` apart
/// (#421): whether their words, and how many beats of each trail. All of
/// it where that leaves air between the two, given how far each reaches
/// `with` its words; else no words, and of the trails as many beats as
/// leave it, as many of the one as of the other; and where not one beat
/// of each does, a beat or more at the start alone, for a line is drawn.
///
/// Each reaches no further than its [`Extent`], whichever way it turns, so
/// a line across the middle of the air parts them.
pub(crate) fn share(distance: f32, points: f32, trails: [Extent; 2], with: [f32; 2]) -> (bool, [usize; 2]) {
    let room = distance - FACING_AIR * points;
    let [a, b] = trails;
    if with[0] + with[1] <= room {
        return (true, [a.count, b.count]);
    }
    if a.reach() + b.reach() <= room {
        return (false, [a.count, b.count]);
    }
    let fits = |room: f32, each: f32| (room / each.max(f32::MIN_POSITIVE)).floor() as usize;
    let both = fits(room - a.start - b.start, a.each + b.each);
    if both > 0 {
        return (false, [both.min(a.count), both.min(b.count)]);
    }
    (false, [fits(room - a.start, a.each).clamp(1, a.count), 0])
}

/// A part of what a voice covers: the ink of a beat of its trail, or a
/// text — its words' box, or its label's.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Cover {
    pub(crate) rect: Rect,
    pub(crate) text: bool,
}

/// What the voices of a node keep clear of, in a grid: each a box, and
/// the air it asks of a trail beside it; of a text beside it, and beside
/// a text or another node, a voice keeps its own ([`Self::hits`]).
#[derive(Clone, Debug)]
pub(crate) struct Taken {
    cell: f32,
    cells: FxHashMap<(i32, i32), Vec<Obstacle>>,
    /// Those over more than [`TAKEN_CELLS`] cells, tried by every voice.
    large: Vec<Obstacle>,
}

#[derive(Clone, Copy, Debug)]
struct Obstacle {
    rect: Rect,
    air: f32,
    /// Whether a trail too keeps its own air from it.
    wide: bool,
}

/// The most cells one box is held in, and the most a query looks in.
const TAKEN_CELLS: i64 = 256;

impl Taken {
    /// An empty one for voices of `points` at most.
    pub(crate) fn new(points: f32) -> Self {
        Self {
            cell: (2.0 * points).max(1.0),
            cells: FxHashMap::default(),
            large: Vec::new(),
        }
    }

    /// The cells `rect` lies in: its first, and its last.
    fn span(&self, rect: &Rect) -> [(i32, i32); 2] {
        [rect.origin, rect.max()].map(|p| {
            let c = (p / self.cell).floor();
            (c.x as i32, c.y as i32)
        })
    }

    /// Hold `rect`, with `air` round it, or, `wide`, the air of what comes
    /// near. O(its cells, [`TAKEN_CELLS`] at most).
    pub(crate) fn add(&mut self, rect: Rect, air: f32, wide: bool) {
        let obstacle = Obstacle { rect, air, wide };
        let [low, high] = self.span(&rect);
        let across = i64::from(high.0) - i64::from(low.0) + 1;
        let down = i64::from(high.1) - i64::from(low.1) + 1;
        if across.saturating_mul(down) > TAKEN_CELLS {
            self.large.push(obstacle);
            return;
        }
        for x in low.0..=high.0 {
            for y in low.1..=high.1 {
                self.cells.entry((x, y)).or_default().push(obstacle);
            }
        }
    }

    /// How often `covers` comes nearer than it may to what is held: a
    /// text nearer than `air`, a beat nearer than that to a wide one, and
    /// than what any other asks for. No further than `stop`. O(the boxes
    /// in the cells of `covers`, and the large ones).
    pub(crate) fn hits(&self, covers: &[Cover], air: f32, stop: usize) -> usize {
        let mut hits = 0;
        for cover in covers {
            let near = |o: &Obstacle| {
                let air = if o.wide || cover.text {
                    air.max(o.air)
                } else {
                    o.air
                };
                let (low, high) = (cover.rect.origin - air, cover.rect.max() + air);
                let end = o.rect.max();
                low.x < end.x && o.rect.origin.x < high.x && low.y < end.y && o.rect.origin.y < high.y
            };
            hits += self.large.iter().filter(|o| near(o)).count();
            // The air an obstacle asks for is less than half a cell.
            let [low, high] = self.span(&cover.rect.grown(air.max(0.5 * self.cell)));
            let mut looked = 0;
            'cells: for x in low.0..=high.0 {
                for y in low.1..=high.1 {
                    if hits >= stop {
                        return stop;
                    }
                    looked += 1;
                    if looked > TAKEN_CELLS {
                        break 'cells;
                    }
                    // Of the cells both lie in, in the first alone.
                    let first = |o: &&Obstacle| {
                        let [own, _] = self.span(&o.rect);
                        (own.0.max(low.0), own.1.max(low.1)) == (x, y)
                    };
                    let held = self.cells.get(&(x, y)).into_iter().flatten();
                    hits += held.filter(first).filter(|o| near(o)).count();
                }
            }
        }
        hits.min(stop)
    }
}

/// The most trails one node's voices try between them past the first of
/// each: past it, the rest go their own way.
pub(crate) const MOST_TRIES: usize = 4096;
