// SPDX-License-Identifier: MPL-2.0

//! A far voice (#421): what a far line draws at each of its
//! ends. The line itself, for a few beats, growing smaller and fainter on
//! its way to the other node — its *trail* — and past them, small and in
//! its color, the first words of the node it leads to.
//!
//! What keeps the voices of a map apart: one starts where its node's
//! outline faces the other node, and moves along it, and turns, where it
//! would meet what `Taken` holds of what is round the node — the
//! lines there, the voices placed before it — or its texts would meet
//! another node or, wherever that leaves it room, a line drawn whole
//! (`Projector::lean`). Of two at different nodes that come too near each
//! other in those places, one stays (`stays`) and the other is leaned
//! again, clear of it (`Projector::give_way`), twice over (`ROUNDS`),
//! for two that did may meet where they went. The two of one line, which
//! face each other, draw no more than fits between them as they lie, and
//! neither goes where it would reach past its share of the air between
//! them (`Projector::face`, `furthest`).

use glam::Vec2;
use rustc_hash::{FxHashMap, FxHashSet};
use unicode_bidi::{BidiInfo, Level};
use unicode_segmentation::UnicodeSegmentation;

use crate::arena::NodeId;
use crate::document::element::{DocElement, DocKind};
use crate::document::resolve::{resolve_text_in, Binding, Input as DocInput, ResolvedText};
use crate::document::values::{FontSize, Rgba};
use crate::engine::tree::Tree;
use crate::flow::{is_paragraph_separator, Curve, Rect, TrailEnd};
use crate::projection::geometry::{left_normal, reach, Stand};
use crate::projection::input::{ProjectionInput, Reads};

/// How long a trail is, in sizes of the line's glyphs, and the fewest and
/// the most inks it is made of.
pub(crate) const LENGTH: f32 = 6.5;
const FEWEST: usize = 7;
const MOST: usize = 24;

/// The fewest beats its trail is shortened to before its words go.
pub(crate) const SHORTEST: usize = 5;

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

/// The air a voice's texts wish for from a line drawn whole, as a share of
/// the size of its glyphs (#450): nearer, the line reads as touching them.
/// No more than the air they keep from all else, which is at least this.
pub(crate) const LINE_AIR: f32 = 0.5;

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

/// What a trail is shaped from ([`trail_spans`]).
pub(crate) struct TrailSpans {
    /// Its spans, one a beat.
    pub(crate) spans: Vec<(String, ResolvedText)>,
    /// Whether it is laid from the last of its glyphs back, not from its
    /// first ([`TrailLay::last`](crate::flow::TrailLay)).
    pub(crate) last: bool,
    /// Whether its glyphs are laid in the order they are read in, not the
    /// one they are drawn in ([`TrailLay::read`](crate::flow::TrailLay)).
    pub(crate) read: bool,
}

/// The beats a trail is shaped from, of a body's `spans`: its characters in
/// their own styles, over and over, from the body's start, to be read away
/// from its node; or, with `back`, up to the body's end, to be read toward
/// it. Each blank is between the characters it is between in the text.
/// None for a body of blanks.
///
/// Each is smaller and fainter than the one laid before it, so the trail
/// fades away from its node whichever way it is read. With nothing in it
/// read from right to left, one read `back` is shaped with its characters
/// turned about. With such a script its text is left as it is written, for
/// its letters may join, and its beats fade in the order they are drawn in;
/// on a `steep` way those of a text written right to left in the order they
/// are read in, a word of the other direction with the rest, as its line
/// goes there ([`TrailLay::read`](crate::flow::TrailLay)).
///
/// Cost: O(the body's characters and `count`).
pub(crate) fn trail_spans(
    spans: &[(String, ResolvedText)],
    count: usize,
    back: bool,
    steep: bool,
) -> TrailSpans {
    let line = one_line(spans.iter().map(|(text, _)| text.as_str()));
    let bidi = BidiInfo::new(&line, None);
    let mixed = bidi.has_rtl();
    let mut graphemes: Vec<(&str, &ResolvedText)> = spans
        .iter()
        .flat_map(|(text, style)| text.graphemes(true).map(move |grapheme| (grapheme, style)))
        .collect();
    if back && !mixed {
        graphemes.reverse();
    }
    // The characters, each with the blanks the trail comes to after it:
    // the ones before the first come after the last, as the text goes
    // round.
    let mut beats: Vec<(String, &ResolvedText)> = Vec::new();
    let mut before = String::new();
    for (grapheme, style) in graphemes {
        match beats.last_mut() {
            _ if !grapheme.trim().is_empty() => beats.push((grapheme.to_owned(), style)),
            Some((beat, _)) => beat.push_str(grapheme),
            None => before.push_str(grapheme),
        }
    }
    if let Some((beat, _)) = beats.last_mut() {
        beat.push_str(&before);
    }
    let whole = count.next_multiple_of(beats.len().max(1));
    let from = if back && mixed { whole - count } else { 0 };
    let mut beats: Vec<_> = beats.iter().cloned().cycle().skip(from).take(count).collect();
    // How many beats are laid before each.
    let mut before: Vec<usize> = (0..beats.len()).collect();
    let (mut last, mut read) = (false, false);
    if let Some(base) = bidi.paragraphs.first().filter(|_| mixed).map(|p| p.level) {
        let letter = |(beat, _): &(String, _)| beat.contains(char::is_alphanumeric);
        read = steep && base.is_rtl() && beats.iter().any(letter);
        last = if read { back } else { base.is_rtl() != back };
        let mut drawn = drawn_order(&mut beats, base);
        if read {
            drawn.sort_unstable();
        }
        if last {
            drawn.reverse();
        }
        for (k, beat) in drawn.into_iter().enumerate() {
            before[beat] = k;
        }
    }
    let spans = beats
        .into_iter()
        .zip(before)
        .map(|((beat, style), k)| {
            let t = k as f32 / (count - 1).max(1) as f32;
            let style = dimmed(style, 1.0 - SHRINK * t, 1.0 - (1.0 - FAINTEST) * t);
            (beat, style)
        })
        .collect();
    TrailSpans { spans, last, read }
}

/// `parts` as they are shaped on one line: each paragraph separator a space.
fn one_line<'a>(parts: impl Iterator<Item = &'a str>) -> String {
    let space = |c| if is_paragraph_separator(c) { ' ' } else { c };
    parts.flat_map(str::chars).map(space).collect()
}

/// The order `beats`, on one line, are drawn in from left to right. Where
/// they would be a line of the other direction than `base`, that of the
/// text they are cut from, a mark that draws nothing is put before them to
/// make them one of that. O(their text).
fn drawn_order(beats: &mut [(String, &ResolvedText)], base: Level) -> Vec<usize> {
    let read = |beats: &[(String, &ResolvedText)]| one_line(beats.iter().map(|(beat, _)| beat.as_str()));
    let mut line = read(beats);
    let mut marked = 0;
    if BidiInfo::new(&line, None).paragraphs.first().map(|p| p.level) != Some(base) {
        let mark = if base.is_rtl() { '\u{200F}' } else { '\u{200E}' };
        if let Some((beat, _)) = beats.first_mut() {
            beat.insert(0, mark);
            marked = mark.len_utf8();
        }
        line = read(beats);
    }
    let levels = BidiInfo::new(&line, None).levels;
    let mut start = 0;
    let levels: Vec<Level> = beats
        .iter()
        .map(|(beat, _)| {
            // Of its character, not of the mark before the first.
            let level = levels.get(start + std::mem::take(&mut marked)).copied();
            start += one_line(std::iter::once(beat.as_str())).len();
            level.unwrap_or(base)
        })
        .collect();
    BidiInfo::reorder_visual(&levels)
}

/// The first words of a text of these `chars`: as many whole ones as
/// [`WORDS_LEN`] characters hold, no further than the line that brings it
/// to two, and ` …` where there is more; of a first word longer than that,
/// as many of its characters. `None` for a text of blanks. Reads `chars`
/// no further than what it says is decided by, however long they are.
fn opening(chars: impl Iterator<Item = char>) -> Option<String> {
    let text = head(chars);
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

/// Of a text of these `chars`, as far as an [`opening`] can depend on: its
/// blanks at the start left out, each run of them after that one, a new
/// line where it holds any, and no more of it than two characters past
/// [`WORDS_LEN`], or few more. O(the chars it reads).
fn head(chars: impl Iterator<Item = char>) -> String {
    let mut head = String::new();
    let mut blank = None;
    // Counted anew each time it is twice as long.
    let mut look = 2 * WORDS_LEN;
    for c in chars {
        if c.is_whitespace() {
            blank = if c == '\n' || blank == Some('\n') {
                Some('\n')
            } else {
                Some(' ')
            };
            continue;
        }
        if !head.is_empty() {
            head.extend(blank);
        }
        blank = None;
        head.push(c);
        if head.len() >= look {
            // The last may yet go on.
            if head.graphemes(true).nth(WORDS_LEN + 2).is_some() {
                break;
            }
            look = 2 * head.len();
        }
    }
    head
}

/// What names a node at the far end of its lines ([`name`]).
pub(crate) struct Name {
    /// Its first text's first words, and the style of the span they begin
    /// in; `None` for a node with no text.
    text: Option<(String, ResolvedText)>,
    /// What it was found from: the node's row and its text, and that style.
    pub(crate) reads: Vec<ProjectionInput>,
}

impl Name {
    /// The words at the far end of a line whose glyphs there are in `own`:
    /// in the node's font and the line's color. `None` for a node with no
    /// text. O(the words).
    pub(crate) fn words(&self, own: &ResolvedText) -> Option<(String, ResolvedText)> {
        let (words, font) = self.text.clone()?;
        let line = dimmed(own, WORDS_SIZE, WORDS_ALPHA);
        let style = ResolvedText {
            size: line.size,
            color: line.color,
            ..font
        };
        Some((words, style))
    }
}

/// What names `node`: the same for every line that leads to it.
///
/// Cost: O(the node's blank sections, and their spans; and of the first
/// with a text its spans and characters as far as the words are decided).
pub(crate) fn name(tree: &Tree<DocElement>, node: NodeId) -> Name {
    #[cfg(test)]
    crate::projection::stages::NODE_READS.with(|reads| reads.set(reads.get() + 1));
    let mut reads = Vec::new();
    let text = first_words(tree, node, &mut reads);
    Name { text, reads }
}

/// The first words of `node` and the style of the span they begin in, with
/// what they are read from in `reads`: [`name`]'s, at its cost.
fn first_words(
    tree: &Tree<DocElement>,
    node: NodeId,
    reads: &mut Vec<ProjectionInput>,
) -> Option<(String, ResolvedText)> {
    let arena = tree.arena();
    let of = |id: NodeId, kind: DocKind| id.children(arena).filter(move |&c| arena[c].get().kind() == kind);
    reads.push(ProjectionInput::Doc(DocInput::Row(node)));
    reads.push(ProjectionInput::Text(node));
    for section in of(node, DocKind::Section) {
        // The span the first of the words is in.
        let mut first = None;
        let chars = of(section, DocKind::Span)
            .filter_map(|span| match arena[span].get() {
                DocElement::Span(data) => Some(data.text.chars().map(move |c| (span, c))),
                _ => None,
            })
            .flatten()
            .inspect(|&(span, c)| {
                if first.is_none() && !c.is_whitespace() {
                    first = Some(span);
                }
            })
            .map(|(_, c)| c);
        let Some(words) = opening(chars) else {
            continue;
        };
        let font = resolve_text_in(tree, first?, Binding::Climb, &mut Reads(reads));
        return Some((words, font));
    }
    None
}

/// The path a trail about `length` long takes from `stand`: straight out
/// of its node, then straight toward `toward`, turned by `turn` from there;
/// a `straight` line's straight there from the start.
pub(crate) fn trail_path(stand: &Stand, turn: f32, toward: Vec2, length: f32, straight: bool) -> Vec<Curve> {
    let way = (toward - stand.point).try_normalize().unwrap_or(stand.normal);
    let way = Vec2::from_angle(turn).rotate(way);
    // Never back over its own node.
    let across = way - stand.normal * way.dot(stand.normal);
    let way = match across.try_normalize() {
        Some(across) if way.dot(stand.normal) < LEAST_OUTWARD => {
            stand.normal * LEAST_OUTWARD + across * (1.0 - LEAST_OUTWARD * LEAST_OUTWARD).sqrt()
        }
        _ => way,
    };
    let from = stand.point;
    if straight {
        return vec![Curve::Line(from, from + way * length)];
    }
    let bend = from + stand.normal * (LEAN * length);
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

/// The ways a voice may leave its node, the nearest its own first, each
/// how far along its side or its node's outline it starts from its own
/// place and how far it turns: ever further along, no more than `half`
/// either way, and ever further turned, by [`TURN_STEP`] at a time as far
/// as [`TURNS`] steps either way. One `outward`, `1.0` or `-1.0` along, is
/// where the way itself goes, and is the nearer of the two; neither is with
/// `0.0`. O([`WAYS`]).
pub(crate) fn ways(points: f32, half: f32, outward: f32) -> Vec<(f32, f32)> {
    let step = (0.5 * points).max(half / SHIFTS as f32);
    let shifts = (half / step) as i32;
    let mut ways = Vec::with_capacity(WAYS);
    for shift in -shifts..=shifts {
        for turn in -TURNS..=TURNS {
            let back = shift as f32 * outward < 0.0;
            // A trail that starts aside still points at its other node, and
            // one turned far points elsewhere: a turn costs ever more.
            let along = shift.unsigned_abs() as f32 * if back { 3.0 } else { 2.0 };
            let turned = turn.unsigned_abs() as f32;
            let way = (shift as f32 * step, turn as f32 * TURN_STEP);
            ways.push((along + turned + 0.25 * turned * turned, way));
        }
    }
    ways.sort_by(|a, b| a.0.total_cmp(&b.0));
    ways.into_iter().map(|(_, way)| way).collect()
}

/// Six degrees.
const TURN_STEP: f32 = std::f32::consts::PI / 30.0;
const TURNS: i32 = 12;
/// The most steps along its side or its outline a voice starts from its own
/// place.
const SHIFTS: i32 = 8;
/// The most ways a voice may take.
const WAYS: usize = (2 * SHIFTS as usize + 1) * (2 * TURNS as usize + 1);

/// How many beats over something else a text over another node, or over a
/// text of a voice elsewhere, counts as: hidden, or unread.
pub(crate) const TEXT_MET: usize = 4;

/// The air two facing voices leave between them, in their sizes.
pub(crate) const FACING_AIR: f32 = 1.5;

/// How far along `axis`, a unit way, the furthest of `boxes` reaches from
/// `from`: none for no boxes, or for those behind it. O(`boxes`).
pub(crate) fn furthest(boxes: impl Iterator<Item = Rect>, from: Vec2, axis: Vec2) -> f32 {
    let to = |b: Rect| (b.center() - from).dot(axis) + reach(axis, b.size);
    boxes.map(to).fold(0.0, f32::max)
}

/// The air a beat leaves to a beat of another voice, in its size.
pub(crate) const BEAT_AIR: f32 = 0.3;

/// A part of what a voice covers: the ink of a beat of its trail, or a
/// text — its words' box, or its label's.
#[derive(Clone, Copy, Debug, PartialEq)]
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
    /// Whether a voice placed before draws it.
    voice: bool,
}

/// How many boxes a way tried looked at: those of the voices placed
/// before it, and all others, what near lines draw above all.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Looks {
    voices: usize,
    others: usize,
}

impl Looks {
    /// How many ways more it is paid for as: one for every
    /// [`LOOKS_A_TRY`] past [`FREE_VOICES`] and [`FREE_OTHERS`]. O(1).
    pub(crate) fn dear(self) -> usize {
        let past = self.voices.saturating_sub(FREE_VOICES) + self.others.saturating_sub(FREE_OTHERS);
        past / LOOKS_A_TRY
    }

    #[cfg(test)]
    pub(crate) fn all(self) -> usize {
        self.voices + self.others
    }

    /// These and `more`. O(1).
    pub(crate) fn and(self, more: Self) -> Self {
        Self {
            voices: self.voices + more.voices,
            others: self.others + more.others,
        }
    }

    /// Count `held` among them. O(those).
    fn add(&mut self, held: &[Obstacle]) {
        let voices = held.iter().filter(|o| o.voice).count();
        self.voices += voices;
        self.others += held.len() - voices;
    }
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
        self.hold(Obstacle {
            rect,
            air,
            wide,
            voice: false,
        });
    }

    /// Hold what a voice covers, with `air` round each. O([`Self::add`]
    /// of each).
    pub(crate) fn add_voice(&mut self, covers: &[Cover], air: f32) {
        for &Cover { rect, text } in covers {
            self.hold(Obstacle {
                rect,
                air,
                wide: text,
                voice: true,
            });
        }
    }

    fn hold(&mut self, obstacle: Obstacle) {
        let [low, high] = self.span(&obstacle.rect);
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
    /// than what any other asks for. No further than `stop`. With it, the
    /// boxes looked at to say so, which its caller pays for
    /// ([`Looks::dear`]). O(the boxes in the cells of `covers`, and the
    /// large ones).
    pub(crate) fn hits(&self, covers: &[Cover], air: f32, stop: usize) -> (usize, Looks) {
        let (mut hits, mut looks) = (0, Looks::default());
        for cover in covers {
            let near = |o: &Obstacle| {
                let air = if o.wide || cover.text {
                    air.max(o.air)
                } else {
                    o.air
                };
                closer(&cover.rect, &o.rect, air)
            };
            looks.add(&self.large);
            hits += self.large.iter().filter(|o| near(o)).count();
            // The air an obstacle asks for is less than half a cell.
            let [low, high] = self.span(&cover.rect.grown(air.max(0.5 * self.cell)));
            let mut looked = 0;
            'cells: for x in low.0..=high.0 {
                for y in low.1..=high.1 {
                    if hits >= stop {
                        return (stop, looks);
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
                    let held = self.cells.get(&(x, y)).map_or(&[][..], |held| held);
                    looks.add(held);
                    #[cfg(test)]
                    LOOKED.with(|n| n.set(n.get() + held.len()));
                    hits += held.iter().filter(first).filter(|o| near(o)).count();
                }
            }
        }
        (hits.min(stop), looks)
    }
}

/// Whether less than `air` is between `a` and `b`. O(1).
fn closer(a: &Rect, b: &Rect, air: f32) -> bool {
    let (low, high, end) = (a.origin - air, a.max() + air, b.max());
    low.x < end.x && b.origin.x < high.x && low.y < end.y && b.origin.y < high.y
}

/// Whether `a`, what one voice covers, comes nearer than it may to `b`, what
/// another does: a text and anything nearer than `air`, two beats nearer
/// than `beat_air`. O(`a` by `b`).
pub(crate) fn meet(a: &[Cover], b: &[Cover], air: f32, beat_air: f32) -> bool {
    a.iter().any(|a| {
        let air = |b: &Cover| if a.text || b.text { air } else { beat_air };
        b.iter().any(|b| closer(&a.rect, &b.rect, air(b)))
    })
}

/// The box round `covers`, or `None` for none. O(those).
pub(crate) fn around(covers: &[Cover]) -> Option<Rect> {
    covers.iter().map(|c| c.rect).reduce(|a, b| a.union(&b))
}

/// Whether, of two voices at different nodes that come too near each other,
/// `a` stays and `b` gives way (#453); each is where it starts, the box
/// round its place ([`around`]), and which end of which line it is. The one
/// that starts nearer the other's place stays: the other runs over where it
/// starts, further from its own node, and has room aside there. Of two as
/// near, the one further left stays, then the one higher. Each is decided
/// between the two alone, so nothing further off changes it. O(1).
pub(crate) fn stays(a: (Vec2, Rect, (NodeId, usize)), b: (Vec2, Rect, (NodeId, usize))) -> bool {
    let (at, other) = (a.1.center(), b.1.center());
    let order = a.0.distance(other).total_cmp(&b.0.distance(at));
    let left = at.x.total_cmp(&other.x).then(at.y.total_cmp(&other.y));
    order.then(left).then(a.2.cmp(&b.2)).is_lt()
}

/// How often it is settled which voices give way: the first time to all that
/// stay by [`stays`], and then to those of them alone that did not give way
/// the time before, for one that leaves its place is in nobody's way. In a
/// row of voices each over the next, every other one so keeps its place,
/// and those between have its room to go aside in. An odd number: after an
/// even one, of a longer row, both of two that meet could stay.
pub(crate) const SETTLED: usize = 3;

/// How often the voices give way: the first time out of the places they take
/// as if none were elsewhere, and once more out of those they then stand in,
/// where two that gave way went to the same.
pub(crate) const ROUNDS: usize = 2;

/// The places of voices at other nodes one node's voices have come by.
#[derive(Clone, Debug)]
pub(crate) struct Elsewhere {
    ends: FxHashSet<(NodeId, usize)>,
    /// All they cover, and their texts alone.
    all: Taken,
    texts: Taken,
    air: f32,
}

/// The most places of voices at other nodes one node's voices keep clear
/// of: past it there is no room to go to, and they stay where they are.
pub(crate) const MOST_ELSEWHERE: usize = 256;

impl Elsewhere {
    /// Of none, for voices of `points` at most.
    pub(crate) fn new(points: f32) -> Self {
        Self {
            ends: FxHashSet::default(),
            all: Taken::new(points),
            texts: Taken::new(points),
            air: BEAT_AIR * points,
        }
    }

    /// Hold `place`, what the voice at the end `end` covers, if it is not
    /// held yet: whether there are no more than [`MOST_ELSEWHERE`].
    /// O(`place`).
    pub(crate) fn hold(&mut self, end: (NodeId, usize), place: &[Cover]) -> bool {
        if self.ends.insert(end) {
            self.all.add_voice(place, self.air);
            let texts: Vec<Cover> = place.iter().filter(|c| c.text).copied().collect();
            self.texts.add_voice(&texts, self.air);
        }
        self.ends.len() <= MOST_ELSEWHERE
    }

    /// How often `covers` comes nearer than it may to what is held, as
    /// [`Taken::hits`] counts it, a text beside a text [`TEXT_MET`] times;
    /// and the boxes looked at. O(as `hits`).
    pub(crate) fn hits(&self, covers: &[Cover], air: f32) -> (usize, Looks) {
        let (hits, looks) = self.all.hits(covers, air, usize::MAX);
        let texts: Vec<Cover> = covers.iter().filter(|c| c.text).copied().collect();
        let (read, more) = self.texts.hits(&texts, air, usize::MAX);
        (hits + (TEXT_MET - 1) * read, looks.and(more))
    }
}

/// The most trails one node's voices try between them past the first of
/// each: past it, the rest go their own way. One that looks at many boxes
/// counts as more than one ([`Looks::dear`]).
pub(crate) const MOST_TRIES: usize = 4096;

/// How many boxes a way tried looks at, past those it has for nothing,
/// cost as much as one way more, of [`MOST_TRIES`] and of [`MOST_ASKS`]
/// alike (#436).
pub(crate) const LOOKS_A_TRY: usize = 128;

/// How many boxes of the voices placed before it a way tried looks at for
/// nothing: more than twice what the fullest hub of a map as it is drawn
/// was seen to hold there, so its voices lean as they would without a
/// price. Voices that find no room lie one over the other, some fifteen
/// thousand boxes deep, and each way the next one tries there looks at all
/// of them again.
pub(crate) const FREE_VOICES: usize = 4096;

/// How many boxes of all else it looks at for nothing. The near lines of
/// a map as it is drawn hold some thousands where a voice tries, and there
/// is no end to those of small glyphs beside far lines of large ones.
pub(crate) const FREE_OTHERS: usize = 16_384;

/// What one node's voices spend between them, at most, to keep clear of
/// lines drawn whole: one for each way tried past one clear of all else,
/// and one for every [`BOXES_AN_ASK`] boxes held at the texts and the beats
/// asked about. Past it they are laid over what lines there are.
pub(crate) const MOST_ASKS: usize = 4096;

/// How many boxes of lines at a text cost a voice as much as one way tried.
pub(crate) const BOXES_AN_ASK: usize = 64;

#[cfg(test)]
thread_local! {
    /// How many boxes [`Taken::hits`] has looked at on this thread.
    pub(crate) static LOOKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The most boxes one node's voices have looked at on this thread,
    /// each time they were leaned apart.
    pub(crate) static MOST_LOOKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The most boxes one way tried has looked at on this thread.
    pub(crate) static MOST_A_WAY: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// What ways were paid for as past the one they are, on this thread
    /// ([`Looks::dear`]).
    pub(crate) static DEAR: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests {
    use super::{opening, trail_spans, FontSize, ResolvedText};
    use crate::flow::tests::support::style;

    /// **The words read no more of a node's text than they are decided
    /// by**, a word or a node of any length, and say what the whole says.
    ///
    /// Control, seen red: `head` reading on to the end of its text.
    #[test]
    fn test_voice_words_read_a_bounded_part_of_a_text() {
        let long = [
            "a".repeat(1_000_000),
            "é".repeat(1_000_000),
            "a time to weep ".repeat(100_000),
            "one\nword\n".repeat(100_000),
            "e\u{301}".repeat(1_000_000),
        ];
        for text in long {
            let read = std::cell::Cell::new(0);
            let said = opening(text.chars().inspect(|_| read.set(read.get() + 1)));
            let read = read.get();
            let start: String = text.chars().take(200).collect();
            assert!(read <= 200, "{read} characters read of {start:?}");
            assert_eq!(said, opening(start.chars()), "{start:?}");
            assert!(said.is_some_and(|said| said.ends_with(" …")), "{start:?}");
        }
    }

    /// **A trail of words reads as they do**, from the body's start or
    /// back from its end: every blank is between the characters it is
    /// between in the text, one at the text's end or start between two
    /// rounds of it.
    ///
    /// Control, seen red: a blank going with the character before it in
    /// the text, both ways (`rive rrive r`), and a leading one dropped.
    #[test]
    fn test_a_trail_keeps_the_blanks_of_its_words_in_their_places() {
        let read = |parts: &[&str], count: usize, back: bool| {
            let spans: Vec<_> = parts
                .iter()
                .map(|part| ((*part).to_owned(), style(12.0)))
                .collect();
            let beats = trail_spans(&spans, count, back, false).spans;
            assert_eq!(beats.len(), count, "{parts:?}");
            let walked: String = beats.into_iter().map(|(beat, _)| beat).collect();
            if back {
                walked.chars().rev().collect()
            } else {
                walked
            }
        };
        assert_eq!(read(&["river "], 10, false), "river river ");
        assert_eq!(read(&["river "], 10, true), " river river");
        assert_eq!(read(&["a ti", "me ", "to "], 7, false), "a time to ");
        assert_eq!(read(&["a ti", "me ", "to "], 7, true), " a time to");
        assert_eq!(read(&[" sea"], 6, false), "sea sea ");
        assert_eq!(read(&[" sea"], 6, true), " sea sea");
    }

    /// **A trail with right-to-left letters keeps its text as it is written**
    /// and fades in the order it is laid in: from the body's start away from
    /// its node, or up to the body's end, a whole word next to the node; on
    /// lines of the body's own direction, whatever letters a cut one holds.
    ///
    /// Controls, each seen red: the beats faded as they are written; a trail
    /// read back cut from the body's start; no mark put before one of the
    /// other direction.
    #[test]
    fn test_a_trail_of_right_to_left_letters_fades_as_it_is_laid() {
        // Its text, where it is laid from, and its beats from there out.
        let of = |text: &str, count: usize, back: bool, steep: bool| {
            let trail = trail_spans(&[(text.to_owned(), style(12.0))], count, back, steep);
            assert_eq!(trail.read, steep && !text.starts_with('c'), "{text}");
            let text: String = trail.spans.iter().map(|s| s.0.as_str()).collect();
            let mut laid: Vec<_> = trail.spans.iter().collect();
            let size = |s: &ResolvedText| match s.size {
                FontSize::Pt(size) | FontSize::Rel(size) => size,
            };
            laid.sort_by(|a, b| size(&b.1).total_cmp(&size(&a.1)));
            let laid: String = laid.iter().map(|s| s.0.trim()).collect();
            (text, trail.last, laid)
        };
        let read = |text: &str, count: usize, back: bool| of(text, count, back, false);
        let want = |text: &str, last: bool, laid: &str| (text.to_owned(), last, laid.to_owned());
        // Leftward from its node, from its rightmost glyph on.
        assert_eq!(read("אבג ", 5, false), want("אבג אב", true, "אבגאב"));
        assert_eq!(read("אבג ", 5, true), want("בג אבג ", false, "גבאגב"));
        assert_eq!(read("אב cd ", 6, false), want("אב cd אב ", true, "אבdcאב"));
        assert_eq!(read("cd אב ", 6, false), want("cd אב cd ", false, "cdבאcd"));
        assert_eq!(
            read("cd אב ", 6, true),
            want("\u{200E}אב cd אב ", true, "אבdc\u{200E}אב")
        );
        assert_eq!(read("אב cd ", 2, true), want("\u{200F}cd ", false, "\u{200F}cd"));
        // On a steep way as it is read, where it is written right to left.
        assert_eq!(of("אב cd ", 6, false, true), want("אב cd אב ", false, "אבcdאב"));
        assert_eq!(
            of("אב cd ", 6, true, true),
            want("\u{200F}cd אב cd ", true, "dcבאd\u{200F}c")
        );
        assert_eq!(of("cd אב ", 6, false, true), read("cd אב ", 6, false));
    }
}
