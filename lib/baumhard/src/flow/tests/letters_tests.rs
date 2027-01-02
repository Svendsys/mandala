// SPDX-License-Identifier: MPL-2.0

//! Repeated letters (#425, ruling B63.1): what a person sees of a ring and
//! of a connector of them, measured from the ink each placed glyph draws
//! (its outline, read here) over seeded random outlines and lines.
//!
//! What is expected is said of the picture and of the text: how far apart
//! two neighbors' ink stands, which way the next one lies, what the lines
//! spell. No gap, count or stretch is taken from the placement.

use std::ops::Range;

use glam::Vec2;

use crate::document::values::{Direction, Edge, FitMode, Percent, Shape, StartPoint};
use crate::flow::path::ArcPath;
use crate::flow::place::{place_on_closed_traced, place_on_open_traced, Trace};
use crate::flow::tests::halves_tests::{center, gap, inks};
use crate::flow::tests::support::{real_run, style, with_fonts};
use crate::flow::{
    outline, Curve, GlyphMetrics, Outline, PlacedGlyph, PlacedRun, Rect, RingLayout, ShapedRun,
};

/// The least that two letters one above the other stand apart, a point of
/// their size: about a third of an x-height, judged by eye on #425.
const STACKED: f32 = 0.16;

/// How far off its place an ink may stand unseen, a point of its size.
const UNSEEN: f32 = 0.03;

/// How much further apart two letters may stand across a sharp corner, a
/// point of their size: an ink set past it is a step off the one before.
const ROUND_A_CORNER: f32 = 0.2;

/// The patterns laid: words, one word, a long phrase, words parted by a
/// mark, and words read right to left.
const PATTERNS: [&str; 6] = [
    "a season ",
    "season",
    "to everything there is ",
    "a season · ",
    "HELLO WORLD ",
    "שלום עולם ",
];

/// A generator of the cases (xorshift).
struct Seeded(u32);

impl Seeded {
    /// One of `from..to`.
    fn within(&mut self, from: f32, to: f32) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        from + (to - from) * (self.0 as f32 / u32::MAX as f32)
    }

    fn one<'a, T>(&mut self, of: &'a [T]) -> &'a T {
        &of[(self.within(0.0, of.len() as f32) as usize).min(of.len() - 1)]
    }
}

/// An ink of a placement: what it is of, where, and whether a space
/// stands before it.
#[derive(Clone, Copy, Debug)]
struct Ink {
    glyph: char,
    at: (Vec2, Vec2),
    after_space: bool,
}

/// Two neighbors, as a reader sees them.
struct Neighbors {
    gap: f32,
    /// How steep the way from one to the other is: 0 level, 1 straight up
    /// or down.
    steep: f32,
    letters: bool,
    apart: bool,
    /// Whether a sharp corner of the outline lies between them.
    corner: bool,
    what: String,
}

fn neighbors(a: &Ink, b: &Ink, apart: bool) -> Neighbors {
    let way = center(b.at) - center(a.at);
    Neighbors {
        gap: gap(a.at, b.at),
        steep: way.y.abs() / way.length(),
        letters: a.glyph.is_alphanumeric() && b.glyph.is_alphanumeric(),
        apart,
        corner: false,
        what: format!(
            "{}{}{} at {}",
            a.glyph,
            if apart { " " } else { "" },
            b.glyph,
            center(a.at)
        ),
    }
}

/// A placement read back: its inks in reading order, and how much apart
/// the font sets this text's letters in a row, at least and on average.
struct Read {
    run: ShapedRun,
    placed: PlacedRun,
    trace: Trace,
    inks: Vec<Ink>,
}

impl Read {
    fn of(text: &str, run: ShapedRun, placed: PlacedRun, trace: Trace) -> Read {
        let mut read = Vec::new();
        let mut after_space = false;
        for (glyph, at) in placed.glyphs.iter().zip(inks(&run, &placed)) {
            let bytes = run.glyphs[glyph.glyph as usize].bytes.clone();
            match at {
                Some(at) => {
                    let glyph = text[bytes].chars().next().expect("a glyph is of some text");
                    read.push(Ink {
                        glyph,
                        at,
                        after_space,
                    });
                    after_space = false;
                }
                None => after_space = true,
            }
        }
        Read {
            run,
            placed,
            trace,
            inks: read,
        }
    }

    /// The inks read one after the other from `range`, each with the next.
    fn pairs(&self, range: Range<usize>) -> Vec<Neighbors> {
        self.inks[range]
            .windows(2)
            .map(|two| neighbors(&two[0], &two[1], two[1].after_space))
            .collect()
    }

    /// How long the font sets the longest word of the run's text.
    fn longest_word(&self, text: &str) -> f32 {
        let words = text.split_inclusive(' ').scan(0, |from, word| {
            *from += word.len();
            Some(*from - word.len()..*from)
        });
        let long = |word: Range<usize>| -> f32 {
            let glyphs = self.run.glyphs.iter();
            let of = glyphs.filter(|g| word.contains(&g.bytes.start));
            of.map(|g| g.advance).sum()
        };
        words.map(long).fold(0.0, f32::max)
    }

    /// How wide the run's first space, or tab, is.
    fn space(&self, text: &str) -> f32 {
        let space = |g: &&GlyphMetrics| matches!(&text[g.bytes.clone()], " " | "\t");
        self.run.glyphs.iter().find(space).map_or(0.0, |g| g.advance)
    }

    /// The average gap between two letters of one word as the font sets
    /// them in a row.
    fn natural(&self, text: &str) -> f32 {
        let row = PlacedRun {
            glyphs: (0..self.run.glyphs.len())
                .map(|k| PlacedGlyph {
                    glyph: k as u32,
                    pos: Vec2::ZERO,
                })
                .collect(),
            ..PlacedRun::default()
        };
        let boxes = inks(&self.run, &row);
        let gaps: Vec<f32> = (1..boxes.len())
            .filter_map(|k| {
                let letter = |k: usize| {
                    text[self.run.glyphs[k].bytes.clone()]
                        .chars()
                        .all(char::is_alphanumeric)
                };
                let (a, b) = (boxes[k - 1]?, boxes[k]?);
                let from = self.run.glyphs[k].x - self.run.glyphs[k - 1].x;
                (letter(k - 1) && letter(k)).then_some(from + b.0.x - a.1.x)
            })
            .collect();
        gaps.iter().sum::<f32>() / gaps.len() as f32
    }
}

fn words_of(inks: &[Ink]) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    for ink in inks {
        if words.is_empty() || ink.after_space {
            words.push(String::new());
        }
        words.last_mut().expect("just pushed").push(ink.glyph);
    }
    words
}

/// Checks that `pairs` are set as evenly as a reader sees them at `size`,
/// whose space is `space` wide: every two letters that lie level equally
/// far apart, every two one above the other [`STACKED`] at least, those
/// between between, words (and marks) a space and a gap further, and two
/// with a corner between them at most [`ROUND_A_CORNER`] further. The
/// letter gap, or `None` where no two letters lie level.
fn assert_even(what: &str, pairs: &[Neighbors], size: f32, space: f32) -> Option<f32> {
    let unseen = UNSEEN * size;
    let mut level: Vec<f32> = pairs
        .iter()
        .filter(|p| p.letters && !p.apart && p.steep < 0.3)
        .map(|p| p.gap)
        .collect();
    level.sort_by(f32::total_cmp);
    let letter = *level.get(level.len() / 2)?;
    for p in pairs {
        let set = if p.apart { space + 2.0 * letter } else { letter };
        let upright = set + (STACKED * size - letter).max(0.0);
        let most = if p.corner {
            upright + ROUND_A_CORNER * size
        } else {
            upright
        };
        assert!(
            p.gap >= set - unseen && p.gap <= most + unseen,
            "{what}: {} stand {} apart, where {set} to {most} is even",
            p.what,
            p.gap
        );
        if p.corner {
            continue;
        }
        let level = STACKED * size * p.steep * p.steep < letter - 2.0 * unseen;
        assert!(
            !level || p.gap <= set + unseen,
            "{what}: {} stand {} apart on the level, where {set} is even",
            p.what,
            p.gap
        );
        assert!(
            p.steep < 0.98 || p.gap >= 0.9 * upright - unseen,
            "{what}: {} stand {} apart one above the other, where {upright} is even",
            p.what,
            p.gap
        );
    }
    Some(letter)
}

/// Checks that each of a line's `inks` lies on from the one before it, the
/// way it is read: rightward (`onward` 1) or leftward (−1), or down.
fn assert_reads_on(what: &str, inks: &[Ink], onward: f32) {
    for pair in inks.windows(2) {
        let way = center(pair[1].at) - center(pair[0].at);
        assert!(
            onward * way.x > 0.0 || way.y > 0.0,
            "{what}: from {:?} to {:?} is neither onward nor down",
            pair[0],
            pair[1]
        );
    }
}

struct Ring {
    what: String,
    text: &'static str,
    points: f32,
    spacing: f32,
    /// Whether the outline has corners.
    sharp: bool,
    outline: Outline,
}

fn ring(ring: &Ring, from: StartPoint, direction: Direction) -> Read {
    let flow = style(ring.points);
    let layout = RingLayout {
        spacing: ring.spacing,
        ..RingLayout::whole()
    };
    let (run, placed, trace) = with_fonts(|fs| {
        let run = real_run(ring.text, &flow, fs);
        let mut trace = Trace::default();
        let (rescaled, placed) = place_on_closed_traced(
            &run,
            &ring.outline,
            from,
            direction,
            &FitMode::Repeat,
            &layout,
            true,
            &flow,
            fs,
            Some(&mut trace),
        );
        (rescaled.unwrap_or(run), placed, trace)
    });
    Read::of(ring.text, run, placed, trace)
}

const TOP: StartPoint = StartPoint {
    edge: Edge::Top,
    at: 0.5,
};

/// The rings of a sweep: every pattern round `each` outlines, ellipses and
/// boxes sharp and rounded, small and wide and tall, a third of them with
/// a `spacing`.
fn rings(each: usize) -> impl Iterator<Item = Ring> {
    let mut seeded = Seeded(0x425);
    PATTERNS
        .into_iter()
        .cycle()
        .take(each * PATTERNS.len())
        .map(move |text| {
            let (wide, tall) = *seeded.one(&[(460.0, 320.0), (460.0, 320.0), (110.0, 90.0)]);
            let size = Vec2::new(seeded.within(60.0, wide), seeded.within(40.0, tall));
            let shape = *seeded.one(&[
                Shape::Ellipse,
                Shape::Rectangle {
                    radius: Percent::new(0),
                },
                Shape::Rectangle {
                    radius: Percent::new(30),
                },
                Shape::Rectangle {
                    radius: Percent::new(100),
                },
            ]);
            let points = seeded.within(9.0, 20.0);
            let spacing = *seeded.one(&[0.0, 0.0, 3.0]);
            Ring {
                what: format!("{text:?} at {points} spaced {spacing} round {shape:?} of {size}"),
                text,
                points,
                spacing,
                sharp: matches!(shape, Shape::Rectangle { radius } if radius == Percent::new(0)),
                outline: outline(Rect::new(Vec2::new(-40.0, 25.0), size), shape),
            }
        })
}

/// The two lines `inks` are laid as, the first from the upper left round
/// by the right: they part where one ink lies furthest from the next.
fn lines_of(inks: &[Ink]) -> (&[Ink], &[Ink]) {
    let apart = |k: usize| center(inks[k].at).distance(center(inks[k - 1].at));
    let at = (1..inks.len())
        .max_by(|&a, &b| apart(a).total_cmp(&apart(b)))
        .expect("a ring holds two inks or more");
    inks.split_at(at)
}

/// Every ink of a ring's two lines with the next all round: along the
/// first, back along the second, and where they meet.
fn all_round(ring: &Ring, first: &[Ink], second: &[Ink]) -> Vec<Neighbors> {
    let rect = ring.outline.rect();
    let sides = |ink: &Ink| {
        let (p, low, high) = (center(ink.at), rect.origin, rect.max());
        [p.x < low.x, p.y < low.y, p.x > high.x, p.y > high.y]
    };
    let round = |a: &Ink, b: &Ink, apart: bool| Neighbors {
        corner: ring.sharp && sides(a) != sides(b),
        ..neighbors(a, b, apart)
    };
    let mut pairs: Vec<Neighbors> = [first, second]
        .iter()
        .flat_map(|line| line.windows(2))
        .map(|two| round(&two[0], &two[1], two[1].after_space))
        .collect();
    let spaced = ring.text.contains(char::is_whitespace);
    for (a, b) in [
        (first[0], second[0]),
        (first[first.len() - 1], second[second.len() - 1]),
    ] {
        pairs.push(round(&a, &b, spaced));
    }
    pairs
}

/// Ruling B63.1, points 1 to 5, over random rings: letters evenly apart
/// all round, where the two lines meet no less than elsewhere; words and
/// marks a space further; each line read rightward (leftward, for words
/// read so) or down; whole copies on both, or whole words of one; no ink
/// in the node, nor one off the ring; and no `start` or `direction` that
/// moves a glyph.
///
/// Controls, each red for the words quoted: pairs set by the length of the
/// curve between them, not from ink to ink ("stand 2.61 apart, where 0.90
/// to 1.68 is even"); no air added between letters one above the other
/// ("one above the other"); both lines begun where they meet ("stand 0
/// apart"); one copy parted anywhere ("no run of whole words of one
/// copy"); a pattern read leftward laid as any other ("neither onward nor
/// down"); the lines laid on the outline itself ("in the node"); the least
/// gap not the font's ("tighter than the font's own"); one half given a
/// copy fewer ("as many copies a half").
#[test]
fn test_flow_letters_a_ring_reads_as_one_even_flow() {
    let (mut level, mut copies, mut parted) = (0, 0, 0);
    for ring_ in rings(16) {
        let what = &ring_.what;
        let read = ring(&ring_, TOP, Direction::Clockwise);
        let size = ring_.points;
        assert!(read.inks.len() >= 2 && !read.trace.capped, "{what}: laid");
        let (first, second) = lines_of(&read.inks);

        let spaced = ring_.text.contains(' ');
        let pairs = all_round(&ring_, first, second);
        let space = read.space(ring_.text);
        if let Some(letter) = assert_even(what, &pairs, size, space) {
            level += 1;
            let least = read.natural(ring_.text);
            assert!(
                letter >= least - UNSEEN * size,
                "{what}: letters {letter} apart, tighter than the font's own {least}"
            );
        }

        let onward = if ring_.text.starts_with('ש') { -1.0 } else { 1.0 };
        assert_reads_on(what, first, onward);
        assert_reads_on(what, second, onward);

        let copy: Vec<String> = ring_.text.split_whitespace().map(String::from).collect();
        // Of a pattern without a space, each copy a word.
        let words = |line: &[Ink]| -> Vec<String> {
            let words = words_of(line).into_iter().filter(|word| word != "·");
            if spaced {
                return words.collect();
            }
            let letters: Vec<char> = words.collect::<String>().chars().collect();
            let copies = letters.chunks(ring_.text.chars().count());
            copies.map(|copy| copy.iter().collect()).collect()
        };
        let (upper, lower) = (words(first), words(second));
        let phrase: Vec<String> = copy.iter().filter(|word| *word != "·").cloned().collect();
        let whole =
            |line: &[String]| !line.is_empty() && line.chunks(phrase.len()).all(|laid| laid == phrase);
        if whole(&upper) && whole(&lower) {
            assert_eq!(upper.len(), lower.len(), "{what}: as many copies a half");
            assert!(!read.placed.truncated, "{what}: whole, and said to be cut");
            copies += 1;
        } else {
            let one = [upper, lower].concat();
            let torn = phrase.len() == 1;
            assert!(
                if torn {
                    phrase[0].starts_with(&one.concat())
                } else {
                    phrase.starts_with(&one)
                },
                "{what}: {one:?} is no run of whole words of one copy"
            );
            assert_eq!(
                read.placed.truncated,
                one.concat().len() < phrase.concat().len(),
                "{what}: says whether a word is left out"
            );
            parted += 1;
        }

        let path = ArcPath::closed(&ring_.outline, TOP, Direction::Clockwise, 1.0);
        let around: Vec<Vec2> = (0..=(2.0 * path.length()) as usize)
            .map(|k| path.at((0.5 * k as f32).min(path.length())).0)
            .collect();
        let middle = ring_.outline.rect().center();
        for ink in &read.inks {
            let from = |p: &Vec2| p.distance(center(ink.at));
            let near = *around
                .iter()
                .min_by(|a, b| from(a).total_cmp(&from(b)))
                .expect("an outline has points");
            // It may touch the outline.
            let hair = Vec2::splat(UNSEEN * size);
            let at = (ink.at.0 + hair, ink.at.1 - hair);
            let off = around
                .iter()
                .map(|&p| gap(at, (p, p)))
                .fold(f32::INFINITY, f32::min);
            assert!(
                off > 0.0 && center(ink.at).distance(middle) > near.distance(middle),
                "{what}: {ink:?} is in the node"
            );
            assert!(off < 1.5 * size, "{what}: {ink:?} is {off} off the ring");
        }

        let from = StartPoint {
            edge: Edge::Left,
            at: 0.2,
        };
        let turned = ring(&ring_, from, Direction::CounterClockwise);
        assert!(
            turned.placed == read.placed,
            "{what}: `start` and `direction` moved it"
        );
    }
    assert!(
        level > 60 && copies > 50 && parted > 5,
        "the sweep has level letters on {level} rings, whole copies on {copies}, one copy on {parted}"
    );
}

/// A ring's letters stand as near the font's own gap and the ring's
/// `spacing` as whole copies let them: no other number of copies a half
/// comes nearer, but one that set them tighter than the font does.
///
/// Control: with the first number of copies tried kept, red (2.31 apart
/// where one copy fewer a half sets them 2.88, of 2.86 wanted).
#[test]
fn test_flow_letters_a_ring_holds_the_copies_that_bring_its_gap_nearest() {
    for (w, spacing) in [
        (200.0, 0.0),
        (330.0, 0.0),
        (460.0, 0.0),
        (460.0, 4.0),
        (700.0, 2.0),
    ] {
        let shape = Shape::Rectangle {
            radius: Percent::new(30),
        };
        let text = PATTERNS[0];
        let ring_ = Ring {
            what: format!("{w} across, spaced {spacing}"),
            text,
            points: 14.0,
            spacing,
            sharp: false,
            outline: outline(Rect::new(Vec2::ZERO, Vec2::new(w, 0.5 * w)), shape),
        };
        let read = ring(&ring_, TOP, Direction::Clockwise);
        let wanted = read.natural(text) + spacing;
        let mut gaps: Vec<f32> = read
            .inks
            .windows(2)
            .map(|two| neighbors(&two[0], &two[1], two[1].after_space))
            .filter(|p| p.letters && !p.apart && p.steep < 0.3)
            .map(|p| p.gap)
            .collect();
        gaps.sort_by(f32::total_cmp);
        let gap = gaps[gaps.len() / 2];
        // The same length of ring with one copy more or less a half: what
        // the gap would be, a copy being so long at the gap it has.
        let steps = read.run.glyphs.len() as f32;
        let copy = read.run.glyphs.iter().map(|g| g.advance).sum::<f32>() / steps + gap - read.natural(text);
        let copies = (read.placed.glyphs.len() as f32 / (2.0 * steps)).round();
        let miss = (gap - wanted).abs();
        let seen = UNSEEN * ring_.points;
        for (held, other) in [
            ("more", gap - copy / (copies + 1.0)),
            ("fewer", gap + copy / (copies - 1.0).max(0.5)),
        ] {
            assert!(
                other < read.natural(text) + seen || (other - wanted).abs() > miss - seen,
                "{}: letters {gap} apart, {wanted} wanted, where one copy {held} a half sets them {other}",
                ring_.what
            );
        }
    }
}

/// `text` repeated at `points` along `path`, `spacing` more between its
/// letters.
fn along(text: &str, points: f32, path: &[Curve], spacing: f32) -> Read {
    let flow = style(points);
    let (run, placed, trace) = with_fonts(|fs| {
        let run = real_run(text, &flow, fs);
        let mut trace = Trace::default();
        let fit = &FitMode::Repeat;
        let (rescaled, placed) = place_on_open_traced(&run, path, fit, spacing, &flow, fs, Some(&mut trace));
        (rescaled.unwrap_or(run), placed, trace)
    });
    Read::of(text, run, placed, trace)
}

/// How far `ink`'s box reaches past its center along `way`.
fn reach(ink: &Ink, way: Vec2) -> f32 {
    (0.5 * (ink.at.1 - ink.at.0)).dot(way.abs())
}

/// A short word with a long one after it, along a line of every length from
/// room for the short one alone to room for both: the text takes half of it at
/// least, the long word torn where it has to be, and reads on in its order.
///
/// Control: whole words laid whatever they leave bare ("leaves bare").
#[test]
fn test_flow_letters_a_long_word_is_torn_rather_than_a_line_left_bare() {
    let points = 12.0;
    for text in [
        "fn parse_action_attrs(variant",
        "mod client; fn",
        "mod map; fn warnings(doc:",
    ] {
        let letters: String = text.split_whitespace().collect();
        let mut torn = 0;
        for step in 8..80 {
            let long = 0.25 * step as f32 * points;
            let read = along(
                text,
                points,
                &[Curve::Line(Vec2::ZERO, Vec2::new(long, 0.0))],
                0.0,
            );
            let what = format!("{text:?} along {long}");
            let (Some(first), Some(last)) = (read.inks.first(), read.inks.last()) else {
                panic!("{what}: nothing is laid");
            };
            let laid = last.at.1.x - first.at.0.x;
            assert!(
                laid + points >= 0.5 * long,
                "{what}: {laid} of text leaves bare the rest"
            );
            let words = words_of(&read.inks);
            let reads = words.concat();
            // From whichever word it starts.
            assert!(
                letters.repeat(2 + reads.len() / letters.len()).contains(&reads),
                "{what}: reads {reads:?}"
            );
            let whole = |word: &String| text.split_whitespace().any(|w| w == word);
            torn += usize::from(!words.iter().all(whole));
        }
        assert!(torn > 0, "{text:?}: no line tears a word");
    }
}

/// Ruling B63.1, point 6, along random straight lines, level and steep,
/// and drawn either way: every two letters the same distance apart, one
/// above the other as in a ring; words whole; read rightward (leftward,
/// for words read so) or down; as much air at one end as at the other,
/// and at least half a space's; and a whole copy at its end, unless that
/// opened its letters by more than a quarter of their size.
///
/// Controls, each red for the words quoted: no air added between letters
/// one above the other ("one above the other"); whole copies never opened
/// ("ends with a part of a copy"); a line ended in the middle of a word
/// ("whole words, in their order"); no space left free at an end ("left
/// free at its ends"); a line read against the way it is drawn, or a
/// pattern read leftward laid as any other ("neither onward nor down").
#[test]
fn test_flow_letters_a_line_is_evenly_set_and_ends_with_a_word() {
    let mut seeded = Seeded(0x6361);
    let (mut whole, mut hanging, mut steep) = (0, 0, 0);
    for text in PATTERNS.into_iter().cycle().take(32 * PATTERNS.len()) {
        let points = seeded.within(9.0, 20.0);
        let turn = seeded.within(0.0, std::f32::consts::TAU);
        let long = seeded.within(14.0, 45.0) * points;
        let spacing = *seeded.one(&[0.0, 0.0, 3.0]);
        let from = Vec2::new(30.0, -70.0);
        let to = from + long * Vec2::from_angle(turn);
        let what = &format!("{text:?} at {points} spaced {spacing} from {from} to {to}");
        let read = along(text, points, &[Curve::Line(from, to)], spacing);
        assert!(!read.inks.is_empty() && !read.trace.capped, "{what}: laid");

        let pairs = read.pairs(0..read.inks.len());
        let letters = || pairs.iter().filter(|p| p.letters && !p.apart).map(|p| p.gap);
        let (least, most) = letters().fold((f32::INFINITY, 0.0f32), |(a, b), g| (a.min(g), b.max(g)));
        assert!(
            most - least <= 2.0 * UNSEEN * points,
            "{what}: letters {least} to {most} apart"
        );
        let down = (to - from).normalize().y.abs();
        if down > 0.9 {
            steep += 1;
            assert!(
                least >= (STACKED * down * down - UNSEEN) * points,
                "{what}: letters one above the other {least} apart"
            );
        }
        let tight = read.natural(text) + spacing;
        assert!(
            least >= tight - UNSEEN * points,
            "{what}: letters {least} apart, tighter than the font's own and its spacing, {tight}"
        );

        let onward = if text.starts_with('ש') { -1.0 } else { 1.0 };
        assert_reads_on(what, &read.inks, onward);

        let copy: Vec<&str> = text.split_whitespace().collect();
        let laid = words_of(&read.inks);
        if copy.len() == 1 {
            let copies = laid.concat();
            assert!(
                copies.len() % copy[0].len() == 0 && copies == copy[0].repeat(copies.len() / copy[0].len()),
                "{what}: {copies:?} is not whole words"
            );
        } else {
            for (k, word) in laid.iter().enumerate() {
                assert_eq!(
                    word,
                    copy[k % copy.len()],
                    "{what}: whole words, in their order: {laid:?}"
                );
            }
        }

        // The air at either end, from the end to the nearest ink's edge.
        let way = (to - from).normalize();
        let (first, last) = (read.inks[0], read.inks[read.inks.len() - 1]);
        let flat = |p: Vec2| (p - from).dot(way).clamp(0.0, long);
        let air = |ink: &Ink| flat(center(ink.at)).min(long - flat(center(ink.at))) - reach(ink, way);
        let (a, b) = (air(&first), air(&last));
        assert!(
            a.min(b) >= 0.1 * points,
            "{what}: {a} and {b} left free at its ends"
        );

        let mark = copy.contains(&"·");
        let words = copy.len() - usize::from(mark);
        let ends = laid.iter().filter(|word| *word != "·").count() % words == 0;
        if ends {
            whole += 1;
        } else if laid.len() > copy.len() {
            // What the hanging words take, shared out over the letters of
            // the whole copies, on top of what already opens them.
            let kept: Vec<&Ink> = {
                let words = laid.len() - laid.len() % copy.len();
                let mut word = 0;
                read.inks
                    .iter()
                    .enumerate()
                    .take_while(|(k, ink)| {
                        word += usize::from(*k > 0 && ink.after_space);
                        word < words
                    })
                    .map(|(_, ink)| ink)
                    .collect()
            };
            let held = kept.len() - usize::from(mark);
            let hang = center(last.at).distance(center(kept[held - 1].at));
            let opened = least - tight + hang / (held + laid.len()) as f32;
            assert!(
                opened > 0.25 * points,
                "{what}: ends with a part of a copy, where whole ones open its letters by {opened}: {laid:?}"
            );
            hanging += 1;
        }
    }
    assert!(
        whole > 60 && hanging > 5 && steep > 20,
        "the sweep has whole ends on {whole} lines, hanging words on {hanging}, and {steep} steep"
    );
}

/// How far along `path` each of `inks` stands, by the nearest of close
/// steps.
fn places(path: &[Curve], inks: &[Ink]) -> Vec<f32> {
    let path = ArcPath::open(path, 1.0);
    let steps = 2000;
    let walked: Vec<(f32, Vec2)> = (0..=steps)
        .map(|k| path.length() * k as f32 / steps as f32)
        .map(|s| (s, path.at(s).0))
        .collect();
    inks.iter()
        .map(|ink| {
            let off = |at: &Vec2| at.distance_squared(center(ink.at));
            let nearest = |a: &&(f32, Vec2), b: &&(f32, Vec2)| off(&a.1).total_cmp(&off(&b.1));
            walked.iter().min_by(nearest).expect("a path has steps").0
        })
        .collect()
}

/// The runs of inks, by where each stands along its path ([`places`]),
/// that are read one after the other along it: a line that turns to read
/// the other way begins another.
fn threads(at: &[f32]) -> Vec<Range<usize>> {
    let beside = |k: usize| {
        let (from, to) = (at[k - 1].min(at[k]), at[k - 1].max(at[k]));
        !at.iter().any(|&other| from < other && other < to)
    };
    let mut runs = Vec::new();
    let mut from = 0;
    for k in 1..at.len() {
        let back = k > from + 1 && (at[k] > at[k - 1]) != (at[k - 1] > at[k - 2]);
        if back || !beside(k) {
            runs.push(from..k);
            from = k;
        }
    }
    runs.push(from..at.len());
    runs
}

/// Checks that `read`, of `text` along `path`, is one thread that goes
/// along it (`on`) or against it.
fn assert_one_thread(what: &str, read: &Read, path: &[Curve], on: bool) {
    let at = places(path, &read.inks);
    assert!(at.len() > 2, "{what}: laid");
    assert_eq!(threads(&at).len(), 1, "{what}: one thread, at {at:?}");
    assert_eq!(
        at[1] > at[0],
        on,
        "{what}: read from its left end to its right end, or from its top"
    );
}

/// Letters repeated along a bent path that runs rightward all along are
/// one thread, read from its left end, and stand as evenly as round a
/// ring, up its climbs too.
///
/// Controls, each red for the words quoted: pairs set by the length of the
/// curve between them, not from ink to ink ("where 0.96 to 2.06 is even");
/// a line read the way it is drawn ("read from its left end").
#[test]
fn test_flow_letters_a_bent_line_is_evenly_set() {
    let mut seeded = Seeded(0xbe47);
    let mut level = 0;
    for text in PATTERNS.into_iter().cycle().take(10 * PATTERNS.len()) {
        let points = seeded.within(9.0, 16.0);
        let to = Vec2::new(seeded.within(300.0, 600.0), seeded.within(-260.0, 260.0));
        let path = [level_ended(to)];
        let what = &format!("{text:?} at {points} along {path:?}");
        let read = along(text, points, &path, 0.0);
        assert_one_thread(what, &read, &path, !text.starts_with('ש'));
        let pairs = read.pairs(0..read.inks.len());
        level += usize::from(assert_even(what, &pairs, points, read.space(text)).is_some());
    }
    assert!(level > 40, "letters lie level on {level} of the paths");
}

/// A connector's curve from the origin to `to` that leaves and arrives
/// level: it never runs back.
fn level_ended(to: Vec2) -> Curve {
    let half = 0.5 * to.x;
    Curve::Cubic(Vec2::ZERO, Vec2::new(half, 0.0), Vec2::new(half, to.y), to)
}

/// While a node is dragged, a line of letters is read from its left end to
/// its right end: however tall its climb grows, however long its level
/// ends, and though a short part of it leans back; and it turns round just
/// where its ends change places, by way of one that hangs straight down.
///
/// Nor does a climb's height tell whether a stub beside it turns.
///
/// Controls, the first three red for "read from its left end": a climb read
/// down once it is taller than its ends are wide; a line read the way it is
/// drawn; one that hangs straight down read rightward; a climb that counts
/// as room for the stub's word ("is read in as many threads").
#[test]
fn test_flow_letters_a_drag_never_flips_a_line() {
    let points = 14.0;
    for text in PATTERNS {
        let on = !text.starts_with('ש');
        let check = |what: &str, path: Curve, on: bool| {
            let what = &format!("{what}: {text:?} along {path:?}");
            assert_one_thread(what, &along(text, points, &[path], 0.0), &[path], on);
        };
        for k in -20..=20 {
            let tall = 20.0 * k as f32;
            check("its climb grows", level_ended(Vec2::new(150.0, tall)), on);
        }
        for k in 0..=30 {
            let end = 10.0 * k as f32;
            let across = Vec2::new(100.0 + 2.0 * end, -160.0);
            let hold = Vec2::new(60.0 + end, 0.0);
            let path = Curve::Cubic(Vec2::ZERO, hold, across - hold, across);
            check("its level ends grow", path, on);
        }
        // A back of 20, less than any of the words, whatever the climb.
        for k in 0..=20 {
            let across = Vec2::new(120.0, 20.0 * k as f32 - 200.0);
            let hold = Vec2::new(110.0, 0.0);
            let path = Curve::Cubic(Vec2::ZERO, hold, across - hold, across);
            check("a part leans back", path, on);
        }
        let mut turned = 0;
        for k in -30..=30 {
            let to = Vec2::new(10.0 * k as f32, -160.0);
            // Nowhere level for two letters, or hardly so: read down.
            if to.x.abs() > 90.0 {
                check("its ends change places", level_ended(to), (to.x > 0.0) == on);
            } else if to.x.abs() < 20.0 {
                check("it hangs", level_ended(to), false);
            } else {
                turned += 1;
            }
        }
        assert!(turned < 20, "a drag across tells, but for {turned} places");
        // A stub that a tall climb sets off from, round two like corners.
        for k in 2..=30 {
            let stub = 5.0 * k as f32;
            let turns = |tall: f32| {
                let v = |x: f32, y: f32| Vec2::new(stub + x, y);
                let path = [
                    Curve::Line(Vec2::ZERO, v(0.0, 0.0)),
                    Curve::Cubic(v(0.0, 0.0), v(6.0, 0.0), v(10.0, 4.0), v(10.0, 10.0)),
                    Curve::Line(v(10.0, 10.0), v(10.0, tall - 10.0)),
                    Curve::Cubic(
                        v(10.0, tall - 10.0),
                        v(10.0, tall - 4.0),
                        v(6.0, tall),
                        v(0.0, tall),
                    ),
                    Curve::Line(v(0.0, tall), v(-300.0, tall)),
                ];
                threads(&places(&path, &along(text, points, &path, 0.0).inks)).len()
            };
            let (low, high) = (turns(50.0), turns(400.0));
            assert_eq!(
                low, high,
                "a climb beside a stub of {stub} grows: {text:?} is read in as many threads"
            );
        }
    }
}

/// Whether each of `inks`, `copy`'s words over and over, begins a word.
fn begins(copy: &[&str], inks: &[Ink]) -> Vec<bool> {
    let (mut word, mut letter) = (0, 0);
    inks.iter()
        .map(|ink| {
            if letter == copy[word % copy.len()].chars().count() {
                (word, letter) = (word + 1, 0);
            }
            // A mark between two copies does not begin a thread.
            if copy[word % copy.len()] == "·" && ink.glyph != '·' {
                word += 1;
            }
            letter += 1;
            letter == 1
        })
        .collect()
}

/// The parts of `path` that run level: from, to, and how far each goes
/// `onward`, 1 for rightward and -1 for leftward.
fn level_parts(path: &[Curve], onward: f32) -> Vec<(f32, f32, f32)> {
    let walked = ArcPath::open(path, 1.0);
    let step = walked.length() / 1000.0;
    let mut level: Vec<(f32, f32, f32)> = Vec::new();
    for k in 0..1000 {
        let (from, to) = (k as f32 * step, (k + 1) as f32 * step);
        let way = walked.at(to).0 - walked.at(from).0;
        if way.x.abs() <= way.y.abs() {
            continue;
        }
        let run = onward * way.x;
        match level.last_mut() {
            Some((_, end, long)) if from - *end < 0.5 * step && *long * run > 0.0 => {
                (*end, *long) = (to, *long + run);
            }
            _ => level.push((from, to, run)),
        }
    }
    level
}

/// How much room the level `part` of `path` has for letters: its own
/// length and, at either end, that of its bend as far as `bend`, up to
/// where the path runs back.
fn room_of(path: &[Curve], part: &(f32, f32, f32), bend: f32) -> f32 {
    let walked = ArcPath::open(path, 1.0);
    let step = 0.05 * bend;
    let round = |from: f32, way: f32| {
        let at = |k: usize| from + way * k as f32 * step;
        let onward = |k: &usize| {
            let on = walked.at(at(k + 1)).0.x - walked.at(at(*k)).0.x;
            way * on * (walked.at(part.1).0.x - walked.at(part.0).0.x) > 0.0
        };
        (0..20).take_while(onward).count() as f32 * step
    };
    part.1 - part.0 + round(part.0, -1.0) + round(part.1, 1.0)
}

/// Checks a line of `text` along `path`, one that may turn back, against
/// what a reader sees of the path; how many threads it is read in, and
/// whether that was told beforehand:
///
/// - where the path runs level for two of the longest word, it is read
///   rightward (leftward, for words read so), and what lies between two
///   such that run opposite ways, rightward or down;
/// - where it runs back for less than half of the longest word at once, it
///   is one thread, read from its left end;
/// - whole words in their order, each thread set evenly, and where two
///   meet, a space and no ink against another.
fn assert_turns(text: &str, points: f32, path: &[Curve]) -> (usize, bool) {
    let what = &format!("{text:?} at {points} along {path:?}");
    let read = along(text, points, path, 0.0);
    assert!(!read.trace.capped && !read.placed.truncated, "{what}: laid whole");
    let onward = if text.starts_with('ש') { -1.0 } else { 1.0 };
    let at = places(path, &read.inks);
    let copy: Vec<&str> = text.split_whitespace().collect();
    let space = read.space(text);
    // A thread of one letter goes no way of its own: the space that parts
    // it from its neighbors' words tells it from them. (A pattern without
    // a space is one word, and a thread holds more than a letter of it.)
    let begins = begins(&copy, &read.inks);
    let parted = |&k: &usize| {
        let (one, other) = (&read.inks[k - 1], &read.inks[k]);
        begins[k] && space > 0.0 && !other.after_space && gap(one.at, other.at) >= 0.9 * space
    };
    let runs: Vec<Range<usize>> = threads(&at)
        .into_iter()
        .flat_map(|run| {
            let mut ends: Vec<usize> = (run.start + 1..run.end).filter(parted).collect();
            ends.push(run.end);
            let starts = [run.start].into_iter().chain(ends.clone());
            starts.zip(ends).map(|(from, to)| from..to).collect::<Vec<_>>()
        })
        .collect();

    let walked = ArcPath::open(path, 1.0);
    let level = level_parts(path, onward);
    let word = read.longest_word(text);
    let ends = onward * (walked.at(walked.length()).0 - walked.at(0.0).0).x;
    let back = level.iter().map(|(_, _, long)| -long * ends.signum());
    let told = back.fold(0.0, f32::max) < 0.5 * word && ends.abs() > points;
    if told {
        assert_one_thread(what, &read, path, ends > 0.0);
    }

    let long: Vec<_> = level
        .iter()
        .filter(|(.., long)| long.abs() > 2.0 * word)
        .collect();
    for k in 1..at.len() {
        let same = runs.iter().any(|run| run.contains(&k) && run.contains(&(k - 1)));
        if !same {
            continue;
        }
        let way = center(read.inks[k].at) - center(read.inks[k - 1].at);
        let within = |from: f32, to: f32| from <= at[k].min(at[k - 1]) && at[k].max(at[k - 1]) <= to;
        let pair = (read.inks[k - 1], read.inks[k]);
        if long.iter().any(|&&(from, to, _)| within(from, to)) {
            assert!(onward * way.x > 0.0, "{what}: {pair:?} runs backward");
        }
        let between = long
            .windows(2)
            .any(|two| two[0].2 * two[1].2 < 0.0 && within(two[0].1, two[1].0));
        if between {
            let on = onward * way.x > 0.0 || way.y > 0.0;
            assert!(on, "{what}: {pair:?} is neither onward nor down");
        }
    }

    let mut next = 0;
    for run in &runs {
        // A mark between two copies does not begin a thread.
        next += usize::from(copy[next % copy.len()] == "·");
        let laid = words_of(&read.inks[run.clone()]);
        for word in &laid {
            let whole = copy[next % copy.len()];
            assert!(
                word == whole || copy.len() == 1 && *word == whole.repeat(word.len() / whole.len()),
                "{what}: whole words, in their order: {laid:?}"
            );
            next += 1;
        }
    }
    for run in &runs {
        assert_even(what, &read.pairs(run.clone()), points, space);
    }
    let mut order: Vec<usize> = (0..at.len()).collect();
    order.sort_by(|&a, &b| at[a].total_cmp(&at[b]));
    for two in order.windows(2) {
        let (a, b) = (two[0], two[1]);
        if runs.iter().any(|run| run.contains(&a) && run.contains(&b)) {
            continue;
        }
        let (one, other) = (&read.inks[a], &read.inks[b]);
        let apart = gap(one.at, other.at);
        assert!(
            apart >= 0.9 * space,
            "{what}: {one:?} and {other:?} meet at a turn, {apart} apart"
        );
        let half = |ink: &Ink| 0.5 * (ink.at.1 - ink.at.0).min_element();
        let along = at[b] - at[a] - half(one) - half(other);
        assert!(
            along >= space,
            "{what}: {one:?} and {other:?} meet at a turn without a space, {along} of {space}"
        );
    }
    (runs.len(), told)
}

/// Letters repeated along paths that turn back: the three of #428's
/// review, a U-turn, hooks and S-curves, drawn either way and mirrored
/// ([`assert_turns`]).
///
/// Controls, each red for the words quoted: one thread however far it
/// runs back ("runs backward"); a climb between two stretches given to
/// the later ("neither onward nor down"); a back shorter than the longest
/// word read its own way ("laid whole"); a steep step leftward counted
/// against the thread ("one thread"); no room kept at a turn ("meet at a
/// turn"); a line whose ends lie one above the other read from its lower
/// ("read from its upper end").
#[test]
fn test_flow_letters_a_line_that_turns_back_reads_onward() {
    let v = Vec2::new;
    let phrase = PATTERNS[2];
    let cubic = |[b, c, d]: [Vec2; 3]| Curve::Cubic(Vec2::ZERO, b, c, d);
    let review = [
        (phrase, [v(220.0, 0.0), v(220.0, 120.0), v(0.0, 120.0)]),
        (phrase, [v(300.0, 0.0), v(330.0, 90.0), v(60.0, 110.0)]),
        ("depends on ", [v(420.0, 0.0), v(-220.0, 160.0), v(200.0, 160.0)]),
    ];
    for (text, stops) in review {
        let (threads, _) = assert_turns(text, 14.0, &[cubic(stops)]);
        assert!(threads > 1, "{text:?} along {stops:?} turns");
    }
    // Its ends one above the other, it is read from the upper one, which
    // ever way it is drawn.
    let stops = review[0].1;
    for path in [
        cubic(stops),
        Curve::Cubic(stops[2], stops[1], stops[0], Vec2::ZERO),
    ] {
        let read = along(phrase, 14.0, &[path], 0.0);
        let (first, last) = (read.inks[0], read.inks[read.inks.len() - 1]);
        assert!(first.at.1.y < last.at.0.y, "{path:?}: read from its upper end");
    }

    let mut seeded = Seeded(0x7b2c);
    let (mut turned, mut one) = (0, 0);
    for text in PATTERNS.into_iter().cycle().take(30 * PATTERNS.len()) {
        let points = seeded.within(9.0, 16.0);
        let wide = seeded.within(150.0, 600.0);
        let tall = seeded.within(50.0, 300.0);
        let stops = if seeded.within(0.0, 1.0) < 0.5 {
            let (over, end) = (seeded.within(-60.0, 60.0), seeded.within(-0.3, 0.5));
            [v(wide, 0.0), v(wide + over, tall), v(end * wide, tall)]
        } else {
            let (back, end) = (seeded.within(-0.5, 0.4), seeded.within(0.4, 0.9));
            [v(wide, 0.0), v(back * wide, tall), v(end * wide, tall)]
        };
        let flip = v(*seeded.one(&[1.0, -1.0]), *seeded.one(&[1.0, -1.0]));
        let mut path = cubic(stops.map(|stop| stop * flip));
        if seeded.within(0.0, 1.0) < 0.5 {
            if let Curve::Cubic(a, b, c, d) = path {
                path = Curve::Cubic(d, c, b, a);
            }
        }
        let (threads, told) = assert_turns(text, points, &[path]);
        turned += usize::from(threads > 1);
        one += usize::from(told);
    }
    assert!(
        turned > 60 && one > 10,
        "the sweep has {turned} lines that turn and {one} that go on in one thread"
    );
}

/// Beside a node a line runs level for a word or two before it turns: no
/// whole word there is laid backward where the pattern's longest has room,
/// at the length the font sets it, a space and two gaps between the end and
/// the bend, and a letter in the bend, and such a run holds a word, but
/// where another part of the line fills its place. Random S lines and hooks
/// with such ends, drawn either way and mirrored. And where few letters
/// stand there, they stand no further apart than a line is opened.
///
/// Controls, each red for the words quoted: a level end that has to be as
/// long as the word and a space, the level run alone as its room, or as much
/// kept free on it at the turn as beyond ("is laid backward"); few letters
/// opened out from end to end ("apart, and stand alone"); a line's last
/// word left out ("nothing stands in").
#[test]
fn test_flow_letters_a_short_end_beside_a_node_reads_onward() {
    let v = Vec2::new;
    let mut seeded = Seeded(0x51ed);
    let (mut roomy, mut along_with, mut taken) = (0, 0, 0);
    for text in PATTERNS.into_iter().cycle().take(40 * PATTERNS.len()) {
        let points = seeded.within(9.0, 20.0);
        let level = along(
            text,
            points,
            &[Curve::Line(Vec2::ZERO, v(60.0 * points, 0.0))],
            0.0,
        );
        // With the space after it, about as wide as a font's in a pattern
        // that holds none.
        let space = if level.space(text) > 0.0 { 0.0 } else { 0.25 };
        let word = level.longest_word(text) + space * points;
        let stub = [seeded.within(0.3, 2.2), seeded.within(0.3, 2.2)].map(|words| words * word);
        let tall = seeded.within(3.0, 16.0) * points;
        let flip = v(*seeded.one(&[1.0, -1.0]), *seeded.one(&[1.0, -1.0]));
        let hold = seeded.within(1.0, 12.0) * points;
        let (from, across) = (v(stub[0], 0.0), seeded.within(-25.0, 4.0) * points);
        // An S line comes back to go on; a hook goes back along itself.
        let (to, back) = if seeded.within(0.0, 1.0) < 0.6 {
            (v(stub[0] + across, tall), -hold)
        } else {
            (v(stub[0], tall), hold)
        };
        let end = to - v(stub[1] * back.signum(), 0.0);
        let mut path = [
            Curve::Line(Vec2::ZERO * flip, from * flip),
            Curve::Cubic(
                from * flip,
                (from + v(hold, 0.0)) * flip,
                (to + v(back, 0.0)) * flip,
                to * flip,
            ),
            Curve::Line(to * flip, end * flip),
        ];
        if seeded.within(0.0, 1.0) < 0.5 {
            path.reverse();
            path = path.map(|curve| match curve {
                Curve::Line(a, b) => Curve::Line(b, a),
                Curve::Cubic(a, b, c, d) => Curve::Cubic(d, c, b, a),
                other => other,
            });
        }
        let what = &format!("{text:?} at {points} along {path:?}");
        let read = along(text, points, &path, 0.0);
        let onward = if text.starts_with('ש') { -1.0 } else { 1.0 };
        let at = places(&path, &read.inks);
        let table = crate::flow::path::ArcPath::open(&path, 1.0);
        let copy: Vec<&str> = text.split_whitespace().collect();
        let begins = begins(&copy, &read.inks);
        let starts: Vec<usize> = (0..at.len()).filter(|&k| begins[k]).collect();
        let ends = starts.iter().skip(1).copied().chain([at.len()]);
        let parts = level_parts(&path, onward);
        // The word, that space, a gap before it and one after it, and an
        // end of the word round the bend.
        let has_room = |part: &(f32, f32, f32)| room_of(&path, part, 0.7 * points) >= word + 0.35 * points;
        for part in parts.iter().filter(|part| has_room(part)) {
            // Unless another part of the line reads within a letter of it.
            if !at.iter().any(|at| part.0 <= *at && *at <= part.1) {
                let on = [0.25, 0.5, 0.75].map(|share| table.at(part.0 + share * (part.1 - part.0)).0);
                let near = |on: &Vec2| {
                    let off = |ink: &Ink| (on.clamp(ink.at.0, ink.at.1) - on).length();
                    read.inks.iter().any(|ink| off(ink) < points)
                };
                let filled = on.iter().any(near);
                assert!(
                    filled,
                    "{what}: nothing stands in {part:?}, where {word} has room"
                );
                taken += 1;
            }
            roomy += 1;
        }
        for (start, end) in starts.iter().copied().zip(ends) {
            let inks = &read.inks[start..end];
            let backward = inks.windows(2).all(|two| {
                let way = center(two[1].at) - center(two[0].at);
                onward * way.x < 0.0 && way.x.abs() > way.y.abs()
            });
            if inks.len() < 2 || !backward {
                continue;
            }
            let middle = 0.5 * (at[start] + at[end - 1]);
            let within = |part: &&(f32, f32, f32)| part.0 <= middle && middle <= part.1;
            let Some(part) = parts.iter().find(within) else {
                continue;
            };
            assert!(
                !has_room(part),
                "{what}: {:?} is laid backward, where {word} has room in {part:?}",
                words_of(inks)
            );
            along_with += 1;
        }
        for (k, pair) in read.pairs(0..at.len()).iter().enumerate() {
            // Next to a sharp turn a letter clears those before the turn, too.
            let (from, to) = (at[k].min(at[k + 1]) - points, at[k].max(at[k + 1]) + points);
            let one = |part: &(f32, f32, f32)| part.0 <= from && to <= part.1;
            if !pair.letters || begins[k + 1] || !parts.iter().any(one) {
                continue;
            }
            let widest = read.natural(text) + (STACKED + 0.45) * points;
            assert!(
                pair.gap <= widest,
                "{what}: letters {} apart, and stand alone",
                pair.gap
            );
        }
    }
    assert!(
        roomy > 200 && along_with > 10 && 50 * taken < roomy,
        "the sweep has {roomy} level parts with room for a word, {taken} of them taken by another part \
         of the line, and {along_with} words that go along"
    );
}

/// Patterns of other scripts and marks lie as evenly: words read leftward
/// with an ornament, square signs written with spaces and without, a line
/// break and a tab between words.
///
/// Control: the letters set by their advances, red ("is even").
#[test]
fn test_flow_letters_every_script_is_evenly_set() {
    // A tab reaches the next of its text's stops: one, of one width, and
    // wide enough to round a small outline's corner whole.
    let small = (90.0, 60.0);
    let large = (240.0, 150.0);
    let texts = [
        ("עת לכל ✦ ", small),
        ("\u{13000}\u{13153} \u{131CB}\u{13216} ", small),
        ("\u{13000}\u{13153}\u{131CB}\u{13216}", small),
        ("a\nseason ", small),
        ("season\t", large),
    ];
    let mut level = 0;
    for (text, least) in texts {
        for (size, points) in [(least, 11.0), (large, 14.0)] {
            for radius in [30, 100] {
                let radius = Percent::new(radius);
                let rect = Rect::new(Vec2::ZERO, Vec2::from(size));
                let ring_ = Ring {
                    what: format!("{text:?} at {points} round {size:?}, {radius:?}"),
                    text,
                    points,
                    spacing: 0.0,
                    sharp: false,
                    outline: outline(rect, Shape::Rectangle { radius }),
                };
                let what = &ring_.what;
                let read = ring(&ring_, TOP, Direction::Clockwise);
                assert!(read.inks.len() >= 2 && !read.trace.capped, "{what}: laid");
                let (first, second) = lines_of(&read.inks);
                let pairs = all_round(&ring_, first, second);
                level += usize::from(assert_even(what, &pairs, points, read.space(text)).is_some());
            }
            let wide = Vec2::new(size.0 * 2.0, 0.0);
            let bent = level_ended(Vec2::new(size.0 * 2.0, -size.1));
            for path in [Curve::Line(Vec2::ZERO, wide), bent] {
                let what = &format!("{text:?} at {points} along {path:?}");
                let read = along(text, points, &[path], 0.0);
                assert!(!read.trace.capped, "{what}: laid");
                assert_one_thread(what, &read, &[path], !text.starts_with('ע'));
                let pairs = read.pairs(0..read.inks.len());
                level += usize::from(assert_even(what, &pairs, points, read.space(text)).is_some());
            }
        }
    }
    assert!(level > 30, "letters lie level in {level} of them");
}

/// An emoji of several characters among letters, whose pictures have no
/// outline to read, stands whole and as evenly as a letter, by its cell:
/// round a ring and along a line.
///
/// Control: the cell of a glyph with no outline not read, so that it is
/// laid as a space, red ("torn at").
#[test]
fn test_flow_letters_an_emoji_is_evenly_set() {
    let points = 12.0;
    let emoji = "🌸\u{200d}🌸\u{200d}🌸";
    // Its cluster's cell, as one ink of the emoji's bytes.
    let read = |text: &str, read: &Read| -> Vec<Ink> {
        let from = text.find(emoji).expect("the text holds it");
        let drawn = inks(&read.run, &read.placed);
        let (mut all, mut after_space): (Vec<Ink>, bool) = (Vec::new(), false);
        let mut pictures = 0;
        for (of, ink) in read.placed.glyphs.iter().zip(drawn) {
            let glyph = &read.run.glyphs[of.glyph as usize];
            let first = text[glyph.bytes.clone()]
                .chars()
                .next()
                .expect("a glyph is of some text");
            let cell = (of.pos, of.pos + Vec2::new(glyph.advance, read.run.line_height));
            if first.is_whitespace() {
                after_space = true;
            } else if !glyph.bytes.contains(&from) {
                let at = ink.expect("a letter is drawn");
                all.push(Ink {
                    glyph: first,
                    at,
                    after_space,
                });
                after_space = false;
            } else if pictures % 3 == 0 {
                all.push(Ink {
                    glyph: first,
                    at: cell,
                    after_space,
                });
                (pictures, after_space) = (pictures + 1, false);
            } else {
                let last = all.last_mut().expect("its first picture");
                assert!(
                    (last.at.1.x - cell.0.x).abs() < 0.01,
                    "{text:?}: torn at {}",
                    cell.0
                );
                last.at.1 = cell.1;
                pictures += 1;
            }
        }
        assert!(pictures > 6 && pictures % 3 == 0, "{text:?}: {pictures} pictures");
        all
    };
    for text in ["a season 🌸\u{200d}🌸\u{200d}🌸 ", "so🌸\u{200d}🌸\u{200d}🌸"] {
        let rect = Rect::new(Vec2::ZERO, Vec2::new(240.0, 150.0));
        let radius = Percent::new(60);
        let ring_ = Ring {
            what: format!("{text:?} round"),
            text,
            points,
            spacing: 0.0,
            sharp: false,
            outline: outline(rect, Shape::Rectangle { radius }),
        };
        let round = ring(&ring_, TOP, Direction::Clockwise);
        let bent = level_ended(Vec2::new(480.0, -150.0));
        let line = along(text, points, &[bent], 0.0);
        assert!(!round.trace.capped && !line.trace.capped, "{text:?}: laid");
        let laid = read(text, &round);
        let (first, second) = lines_of(&laid);
        let pairs = all_round(&ring_, first, second);
        assert!(assert_even(&ring_.what, &pairs, points, round.space(text)).is_some());
        let laid = read(text, &line);
        let pairs: Vec<Neighbors> = laid
            .windows(2)
            .map(|two| neighbors(&two[0], &two[1], two[1].after_space))
            .collect();
        let what = format!("{text:?} along {bent:?}");
        assert!(assert_even(&what, &pairs, points, line.space(text)).is_some());
    }
}

/// Two of `inks` of which one lies over the other by more than `over` each
/// way.
fn one_over_another(inks: &[Ink], over: f32) -> Option<(&Ink, &Ink)> {
    let lies = |a: &Ink, b: &Ink| (a.at.1.min(b.at.1) - a.at.0.max(b.at.0)).min_element() > over;
    let mut pairs = (0..inks.len()).flat_map(|i| (i + 1..inks.len()).map(move |j| (&inks[i], &inks[j])));
    pairs.find(|(a, b)| lies(a, b))
}

/// How far the barest place of a path lies from the nearest of `inks`, and
/// that place.
fn barest(path: &[Curve], inks: &[Ink]) -> (f32, Vec2) {
    let table = crate::flow::path::ArcPath::open(path, 1.0);
    let bare = |s: f32| {
        let at = table.at(s).0;
        let off = |ink: &Ink| (at.clamp(ink.at.0, ink.at.1) - at).length();
        (inks.iter().map(off).fold(f32::INFINITY, f32::min), at)
    };
    let steps = (0..=(table.length() / 4.0) as usize).map(|k| bare(k as f32 * 4.0));
    steps.max_by(|a, b| a.0.total_cmp(&b.0)).unwrap()
}

/// No letter lies over another, however sharp a line's turns and wherever
/// it crosses itself, along random connectors, needles narrower than a
/// line is high, and zigzags; and no place on it is bare further than a
/// word reaches. A line that turns sharply back holds every word that a
/// longer way round the turn makes room for.
///
/// Controls: turns with no room for a space parted by no more than that
/// along the line, and no word left out, as before #428's review ("one
/// letter lies over another"); no word left out alone, for the same words;
/// words left out well before they touch ("bare at"); such turns parted by
/// no more than a space, the words over one another left out ("a word left
/// out").
#[test]
fn test_flow_letters_no_letter_lies_over_another() {
    let mut seeded = Seeded(0x6b63);
    let doubled_back = (
        "a season \u{2726} ",
        19.47,
        vec![
            Curve::Cubic(
                Vec2::ZERO,
                Vec2::new(-165.0, 0.0),
                Vec2::new(-361.0, 81.0),
                Vec2::new(-412.0, 94.0),
            ),
            Curve::Cubic(
                Vec2::new(-412.0, 94.0),
                Vec2::new(-463.0, 107.0),
                Vec2::new(-260.0, 80.0),
                Vec2::new(-304.0, 80.0),
            ),
        ],
    );
    let random = (0..200).map(|n| {
        let text = *seeded.one(&[
            "a season \u{2726} ",
            "to everything there is ",
            "season ",
            "HELLO WORLD ",
        ]);
        let points = seeded.within(9.0, 20.0);
        let mut to = |x: f32, y: f32| Vec2::new(seeded.within(-x, x), seeded.within(-y, y));
        let path = match n % 3 {
            // A connector with bent control points.
            0 => {
                let end = to(500.0, 300.0);
                vec![Curve::Cubic(
                    Vec2::ZERO,
                    to(350.0, 200.0),
                    end + to(350.0, 200.0),
                    end,
                )]
            }
            // One narrower than a line is high.
            1 => {
                let end = to(300.0, 60.0);
                vec![Curve::Cubic(
                    Vec2::ZERO,
                    to(500.0, 60.0),
                    end + to(500.0, 60.0),
                    end,
                )]
            }
            // A zigzag.
            _ => {
                let mut at = Vec2::ZERO;
                let mut on = || {
                    let from = at;
                    at += to(300.0, 120.0);
                    Curve::Line(from, at)
                };
                (0..4).map(|_| on()).collect()
            }
        };
        (text, points, path)
    });
    for (text, points, path) in std::iter::once(doubled_back.clone()).chain(random) {
        let read = along(text, points, &path, 0.0);
        let what = format!("{text:?} at {points} along {path:?}");
        let over = one_over_another(&read.inks, 0.03 * points);
        assert!(over.is_none(), "{what}: one letter lies over another: {over:?}");
        let (far, at) = barest(&path, &read.inks);
        let long = read.longest_word(text);
        assert!(
            far <= 1.25 * long,
            "{what}: bare at {at}, {far} off the next letter, the longest word {long}"
        );
    }
    let (text, points, path) = doubled_back;
    let whole = along(text, points, &path, 0.0).inks.len();
    assert!(
        whole >= 38,
        "a word left out where a longer way round the turn clears it: {whole} letters"
    );
}
