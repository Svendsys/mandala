// SPDX-License-Identifier: MPL-2.0

//! Repeated letters (#425, ruling B63.1): what a person sees of a ring and
//! of a connector of them, measured from the ink each placed glyph draws
//! (its outline, read here) over seeded random outlines and lines.
//!
//! What is expected is said of the picture and of the text: how far apart
//! two neighbors' ink stands, which way the next one lies, what the lines
//! spell. No gap, count or stretch is taken from the placement.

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

    /// How wide the run's space is.
    fn space(&self, text: &str) -> f32 {
        let space = |g: &&GlyphMetrics| &text[g.bytes.clone()] == " ";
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

        // Round the ring: along the first line, and back along the second.
        let spaced = ring_.text.contains(' ');
        let rect = ring_.outline.rect();
        let sides = |ink: &Ink| {
            let (p, low, high) = (center(ink.at), rect.origin, rect.max());
            [p.x < low.x, p.y < low.y, p.x > high.x, p.y > high.y]
        };
        let round = |a: &Ink, b: &Ink, apart: bool| Neighbors {
            corner: ring_.sharp && sides(a) != sides(b),
            ..neighbors(a, b, apart)
        };
        let mut pairs: Vec<Neighbors> = [first, second]
            .iter()
            .flat_map(|line| line.windows(2))
            .map(|two| round(&two[0], &two[1], two[1].after_space))
            .collect();
        for (a, b) in [
            (first[0], second[0]),
            (first[first.len() - 1], second[second.len() - 1]),
        ] {
            pairs.push(round(&a, &b, spaced));
        }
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

        let pairs: Vec<Neighbors> = read
            .inks
            .windows(2)
            .map(|two| neighbors(&two[0], &two[1], two[1].after_space))
            .collect();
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

/// Whether the ink read `k`th stands beside the one read before it: where
/// a line turns to read the other way, others stand between.
fn beside(at: &[f32], k: usize) -> bool {
    let (from, to) = (at[k - 1].min(at[k]), at[k - 1].max(at[k]));
    !at.iter().any(|&other| from < other && other < to)
}

/// Letters repeated along a bent path that runs rightward all along stand
/// as evenly as round a ring, up to where a climb is read its own way.
///
/// Control: with pairs set by the length of the curve between them, not
/// from ink to ink, red ("stand 0.54 apart, where 0.96 to 2.06 is even").
#[test]
fn test_flow_letters_a_bent_line_is_evenly_set() {
    let mut seeded = Seeded(0xbe47);
    let mut level = 0;
    for text in PATTERNS.into_iter().cycle().take(10 * PATTERNS.len()) {
        let points = seeded.within(9.0, 16.0);
        let to = Vec2::new(seeded.within(300.0, 600.0), seeded.within(-260.0, 260.0));
        let path = [Curve::Cubic(
            Vec2::ZERO,
            Vec2::new(0.5 * to.x, 0.0),
            Vec2::new(0.5 * to.x, to.y),
            to,
        )];
        let what = &format!("{text:?} at {points} along {path:?}");
        let read = along(text, points, &path, 0.0);
        let at = places(&path, &read.inks);
        let pairs: Vec<Neighbors> = (1..at.len())
            .filter(|&k| beside(&at, k))
            .map(|k| neighbors(&read.inks[k - 1], &read.inks[k], read.inks[k].after_space))
            .collect();
        level += usize::from(assert_even(what, &pairs, points, read.space(text)).is_some());
    }
    assert!(level > 40, "letters lie level on {level} of the paths");
}
