// SPDX-License-Identifier: MPL-2.0

//! Text written right to left along a path (#430, ruling B65.1): the
//! mirror image of a text written left to right.
//!
//! Two oracles. **A twin**: the same letters written once left to right
//! and once right to left, by the Unicode overrides, are the same inks, so
//! each ink of the one lies where the other's mirror image does. **A
//! reader**: a Hebrew text, a mixed one too, is read back from where its
//! inks lie on the outline, word by word and letter by letter.

use std::f32::consts::{PI, TAU};

use glam::Vec2;

use crate::document::values::{Direction, Edge, FitMode, LineSpan, Percent, Rgba, Shape, StartPoint};
use crate::flow::place::{place_on_closed_traced, place_on_open_traced, Trace};
use crate::flow::shape::FILLER_SPAN;
use crate::flow::tests::halves_tests::{center, inks};
use crate::flow::tests::support::{real_run, style, with_fonts};
use crate::flow::{outline, shape_run, Curve, FlowSpan, Outline, PlacedRun, Rect, RingLayout, ShapedRun};

/// Words the default face sets alike in both directions: no kerned pair
/// and no ligature.
const WORDS: &str = "hound mill hood nihil loom hum";

/// Where every outline here lies: not at the origin, and not about 0.
const CORNER: Vec2 = Vec2::new(-40.0, 25.0);

const RECT: Shape = Shape::Rectangle {
    radius: Percent::new(0),
};
const ROUND: Shape = Shape::Rectangle {
    radius: Percent::new(40),
};

fn round(shape: Shape, wide: f32, tall: f32) -> Outline {
    outline(Rect::new(CORNER, Vec2::new(wide, tall)), shape)
}

/// `text` in spans of its words, each of `points` in turn, forced to be
/// written `leftward` or not.
fn forced(text: &str, points: &[f32], leftward: bool) -> ShapedRun {
    let marks = if leftward {
        "\u{200F}\u{202E}"
    } else {
        "\u{200E}\u{202D}"
    };
    let text = format!("{marks}{text}\u{202C}");
    let styles: Vec<_> = points.iter().map(|&points| style(points)).collect();
    let parts: Vec<&str> = if points.len() == 1 {
        vec![&text]
    } else {
        text.split_inclusive(' ').collect()
    };
    let spans: Vec<FlowSpan<'_>> = parts
        .into_iter()
        .zip(styles.iter().cycle())
        .map(|(text, style)| FlowSpan {
            text,
            style,
            link: None,
        })
        .collect();
    with_fonts(|fs| shape_run(&spans, 1.0, fs))
}

/// The middle of the top side, where a frame's ring starts.
const TOP: StartPoint = StartPoint {
    edge: Edge::Top,
    at: 0.5,
};

/// A path a text is laid along.
enum TestPath {
    Ring(Outline, bool),
    Line(Vec<Curve>),
}

/// `run` laid along `path`: the run it is laid from, and where.
fn laid(
    run: ShapedRun,
    path: &TestPath,
    fit: &FitMode,
    layout: &RingLayout,
) -> (ShapedRun, PlacedRun, Trace) {
    let mut trace = Trace::default();
    let flow = style(16.0);
    let (own, placed) = with_fonts(|fs| match path {
        TestPath::Ring(outline, outward) => place_on_closed_traced(
            &run,
            outline,
            TOP,
            Direction::Clockwise,
            fit,
            layout,
            *outward,
            &flow,
            fs,
            Some(&mut trace),
        ),
        TestPath::Line(curves) => {
            place_on_open_traced(&run, curves, fit, layout.spacing, &flow, fs, Some(&mut trace))
        }
    });
    (own.unwrap_or(run), placed, trace)
}

/// What each letter of a placement takes: its ink, or with `boxes`, for a
/// text laid by its letters' boxes, its advance at its ink's height. In
/// the order they are placed in, a ring's text as it is read; or, with
/// `boxes`, in the order they are written in.
fn drawn(run: &ShapedRun, placed: &PlacedRun, boxes: bool) -> Vec<(Vec2, Vec2)> {
    let mut drawn: Vec<_> = placed.glyphs.iter().zip(inks(run, placed)).collect();
    if boxes {
        drawn.sort_by_key(|(glyph, _)| run.glyphs[glyph.glyph as usize].bytes.start);
    }
    drawn
        .into_iter()
        .filter_map(|(glyph, ink)| {
            let (mut min, mut max) = ink?;
            if boxes {
                min.x = glyph.pos.x;
                max.x = min.x + run.glyphs[glyph.glyph as usize].advance;
            }
            Some((min, max))
        })
        .collect()
}

/// `points` along the path through the middle of [`CORNER`]'s mirror.
fn line_through(points: &[(f32, f32)]) -> (Vec<Curve>, Vec<Curve>) {
    let line = |way: f32| -> Vec<Curve> {
        points
            .windows(2)
            .map(|two| {
                Curve::Line(
                    Vec2::new(way * two[0].0, two[0].1),
                    Vec2::new(way * two[1].0, two[1].1),
                )
            })
            .collect()
    };
    (line(1.0), line(-1.0))
}

/// Letters written right to left lie where the mirror image of the same
/// letters written left to right does, each to a hundredth of a point:
/// round ellipses, boxes and thin outlines, laid outward and inward,
/// `once`, `spread`, `fit` and `repeat`, with sides, in two sizes, and cut
/// for want of room; and along level, steep and bent lines.
///
/// Control: with `leftward::read` never relisting a run, red
/// ("Ellipse … Once"); with its inks mirrored about their boxes' middles,
/// not their own, red.
#[test]
fn test_flow_leftward_is_the_mirror_image_of_left_to_right() {
    let once = FitMode::Once { filler: None };
    let fit = FitMode::Fit { min: 0.2, max: 4.0 };
    let sided = |span: f32| RingLayout {
        span: LineSpan::new(span).expect("a fraction"),
        sides: Some(("✦ · ".into(), Rgba::opaque(255, 0, 0))),
        ..RingLayout::whole()
    };
    let mut cases = Vec::new();
    for (shape, wide, tall) in [
        (Shape::Ellipse, 330.0, 210.0),
        (Shape::Ellipse, 150.0, 260.0),
        (Shape::Ellipse, 420.0, 34.0),
        (RECT, 300.0, 180.0),
        (RECT, 360.0, 26.0),
        (ROUND, 280.0, 190.0),
        // Too small for the text: cut.
        (Shape::Ellipse, 110.0, 80.0),
        (RECT, 100.0, 60.0),
    ] {
        for outward in [true, false] {
            for fit in [&once, &FitMode::Spread, &fit, &FitMode::Repeat] {
                for layout in [RingLayout::whole(), sided(1.0), sided(0.0)] {
                    let what = format!("{shape:?} {wide}x{tall}, outward {outward}, {fit:?}, {layout:?}");
                    let ring = || TestPath::Ring(round(shape, wide, tall), outward);
                    cases.push((what, ring(), ring(), fit.clone(), layout));
                }
            }
        }
    }
    for points in [
        &[(0.0, 0.0), (420.0, 0.0)][..],
        &[(0.0, 0.0), (40.0, 420.0)],
        &[(0.0, 0.0), (-50.0, -420.0)],
        &[(0.0, 0.0), (150.0, -20.0), (110.0, 160.0), (320.0, 150.0)],
        &[(0.0, 0.0), (90.0, 10.0)],
    ] {
        for fit in [&once, &FitMode::Spread, &fit, &FitMode::Repeat] {
            let (there, back) = line_through(points);
            let what = format!("along {points:?}, {fit:?}");
            cases.push((
                what,
                TestPath::Line(there),
                TestPath::Line(back),
                fit.clone(),
                RingLayout::whole(),
            ));
        }
    }
    let (mut cut, mut sides) = (0, 0);
    for (what, path, mirrored, fit, layout) in &cases {
        for points in [&[13.0][..], &[12.0, 17.0]] {
            let what = format!("{what}, of {points:?}");
            let (left, right) = (forced(WORDS, points, false), forced(WORDS, points, true));
            let advances = |run: &ShapedRun| -> Vec<f32> {
                let mut glyphs: Vec<_> = run.glyphs.iter().collect();
                glyphs.sort_by_key(|glyph| (glyph.span, glyph.bytes.start));
                glyphs.iter().map(|glyph| glyph.advance).collect()
            };
            assert_eq!(advances(&left), advances(&right), "precondition: {what}: twins");
            let (left, there, trace) = laid(left, path, fit, layout);
            let (right, back, _) = laid(right, mirrored, fit, layout);
            assert_eq!(there.truncated, back.truncated, "{what}: cut alike");
            cut += usize::from(there.truncated);
            sides += usize::from(trace.side_arcs > 0);
            let twice = match path {
                TestPath::Ring(outline, _) => outline.rect().origin.x + outline.rect().max().x,
                TestPath::Line(_) => 0.0,
            };
            // Along a line each letter stands by its box, but for repeated
            // ones.
            let boxes = matches!(path, TestPath::Line(_)) && !matches!(fit, FitMode::Repeat);
            let (there, back) = (drawn(&left, &there, boxes), drawn(&right, &back, boxes));
            assert_eq!(there.len(), back.len(), "{what}: as many inks");
            for (k, ((min, max), ink)) in there.into_iter().zip(back).enumerate() {
                let twin = (Vec2::new(twice - max.x, min.y), Vec2::new(twice - min.x, max.y));
                assert!(
                    twin.0.distance(ink.0) < 0.01 && twin.1.distance(ink.1) < 0.01,
                    "{what}: ink {k} at {ink:?}, its twin's mirror image at {twin:?}"
                );
            }
        }
    }
    assert!(cut > 10, "precondition: {cut} are cut");
    assert!(sides > 50, "precondition: {sides} have sides");
}

/// A word of a text as it was read back.
#[derive(Debug)]
struct Word {
    text: String,
    /// Where each of its letters lies.
    letters: Vec<Vec2>,
    /// Whether it is written left to right.
    rightward: bool,
}

/// The words of `text` a placement of it draws, in the order they are
/// written in: what a reader is to find.
fn words(text: &str, run: &ShapedRun, placed: &PlacedRun) -> Vec<Word> {
    let mut letters: Vec<(usize, Vec2)> = Vec::new();
    for (glyph, ink) in placed.glyphs.iter().zip(inks(run, placed)) {
        let of = &run.glyphs[glyph.glyph as usize];
        if let (Some(ink), true) = (ink, of.span != FILLER_SPAN) {
            letters.push((of.bytes.start, center(ink)));
        }
    }
    letters.sort_by_key(|&(byte, _)| byte);
    let mut from = 0;
    let mut words = Vec::new();
    for word in text.split_inclusive(' ') {
        let bytes = from..from + word.len();
        from = bytes.end;
        let letters: Vec<Vec2> = letters
            .iter()
            .filter(|(byte, _)| bytes.contains(byte))
            .map(|&(_, at)| at)
            .collect();
        if !letters.is_empty() {
            words.push(Word {
                text: word.trim().into(),
                letters,
                rightward: word.is_ascii(),
            });
        }
    }
    words
}

/// The step a word of a placement takes at its middle, the way it is
/// written: of the longer part of one parted where its path turns, as a
/// word with no room on either side of the turn is along a line.
fn middle_step(word: &Word) -> Vec2 {
    let steps: Vec<Vec2> = word.letters.windows(2).map(|two| two[1] - two[0]).collect();
    let least = steps
        .iter()
        .map(|step| step.length())
        .fold(f32::INFINITY, f32::min);
    let part = steps
        .split(|step| step.length() > 4.0 * least)
        .max_by_key(|part| part.len())
        .expect("two letters or more");
    part[part.len() / 2]
}

/// Checks that every word reads: down where it runs steep, else the way
/// it is written. How many of the words written left to right run level,
/// and how many steep.
fn assert_words_read(what: &str, words: &[Word]) -> (usize, usize) {
    let (mut rightward, mut downward) = (0, 0);
    for word in words.iter().filter(|word| word.letters.len() > 1) {
        let step = middle_step(word);
        let whole = word.letters[word.letters.len() - 1] - word.letters[0];
        let way = if word.rightward { 1.0 } else { -1.0 };
        // Between the two, within some ten degrees, and round a corner,
        // either is right.
        let level = |step: Vec2| step.x.abs() > 1.5 * step.y.abs();
        let steep = |step: Vec2| step.y.abs() > 1.5 * step.x.abs();
        if level(step) && level(whole) {
            assert!(step.x * way > 0.0, "{what}: {word:?} is read the wrong way");
            rightward += usize::from(word.rightward);
        } else if steep(step) && steep(whole) {
            assert!(step.y > 0.0, "{what}: {word:?} is read upward");
            downward += usize::from(word.rightward);
        }
    }
    (rightward, downward)
}

/// The two lines `words` lie as round an outline of [`CORNER`], as a
/// reader of a text written right to left takes them: each word's letters
/// by how far round they lie from the top right, over the top and down
/// the left side for the first line, down the right side and along the
/// bottom for the second.
fn two_lines(words: &[Word], shape: Shape, size: Vec2) -> [Vec<(&Word, Vec<f32>)>; 2] {
    let half = 0.5 * size;
    let middle = CORNER + half;
    // Where the outline turns from level to steep.
    let junction = match shape {
        Shape::Ellipse => (size.y / size.x).atan(),
        _ => 0.25 * PI,
    };
    let round = |at: Vec2| {
        let at = (at - middle) / half;
        ((-at.y).atan2(at.x) - junction).rem_euclid(TAU)
    };
    let mut lines = [Vec::new(), Vec::new()];
    for word in words {
        let around: Vec<f32> = word.letters.iter().map(|&at| round(at)).collect();
        let first = around[around.len() / 2] < PI;
        // From the line's start on, a letter beside the junction a little
        // before it.
        let along: Vec<f32> = around
            .into_iter()
            .map(|at| if first { at } else { TAU - at })
            .map(|at| if at > 1.5 * PI { at - TAU } else { at })
            .collect();
        assert!(
            along.iter().all(|at| (-0.1..PI + 0.1).contains(at)),
            "{word:?} lies on one line: {along:?}"
        );
        lines[usize::from(!first)].push((word, along));
    }
    lines
}

/// Checks that a line's words follow one another from its start on, and
/// each word's letters: but for words written left to right on a level
/// stretch, whose letters run back, and which stand in their own order
/// where several stand side by side. That each runs the way it should is
/// [`assert_words_read`]'s to say.
fn assert_line_reads(what: &str, line: &[(&Word, Vec<f32>)]) {
    let backward = |along: &[f32]| along.first() > along.last();
    // One cut to its first letter runs as the word beside it does.
    let may = |(word, along): &(&Word, Vec<f32>)| backward(along) || word.rightward && along.len() == 1;
    let mut expected: Vec<f32> = Vec::new();
    for group in line.chunk_by(|a, b| may(a) && may(b)) {
        let mut along: Vec<f32> = group.iter().flat_map(|(_, along)| along.clone()).collect();
        if group.iter().any(|(_, along)| backward(along)) {
            assert!(
                group.iter().all(|(word, _)| word.rightward),
                "{what}: {group:?} runs back"
            );
            along.reverse();
        }
        expected.extend(along);
    }
    assert!(
        expected.is_sorted(),
        "{what}: the line {:?} reads on from its start: {expected:?}",
        line.iter().map(|(word, _)| &word.text).collect::<Vec<_>>()
    );
}

/// The first verse of Genesis, and texts with words written left to right
/// in them: at their end, side by side, and a number.
const TEXTS: [&str; 4] = [
    "בראשית ברא אלהים את השמים ואת הארץ",
    "שלום Mandala לכל העולם 2026 וברכה",
    "שלום לכל Mandala Rust Baumhard העולם כולו",
    "ברכה ושלום לכל העולם hello world",
];

/// A Hebrew frame reads as a reader of Hebrew takes it (ruling B65.1): its
/// first line from the top right over the top, leftward, and down the left
/// side; its second from there down the right side and leftward along the
/// bottom; a word written left to right in its own order where it lies
/// level, downward where it is steep; and one cut keeps the start of its
/// text. Round ellipses and boxes, `once`, `spread` and `fit`, with sides
/// and without.
///
/// Controls: with `leftward::read` never relisting a run, red ("read
/// upward"); with `InkLay::nested` answering `None`, red ("Mandala" is
/// "read the wrong way"); with it answering that nothing is steep, red
/// ("Mandala" is "read upward").
#[test]
fn test_flow_leftward_a_frame_reads_from_the_top_right() {
    let fit = FitMode::Fit { min: 0.2, max: 4.0 };
    let once = FitMode::Once { filler: None };
    let sides = RingLayout {
        sides: Some(("✦".into(), Rgba::opaque(255, 0, 0))),
        ..RingLayout::whole()
    };
    let (mut level, mut steep, mut cut) = (0, 0, 0);
    for text in TEXTS {
        for (shape, wide, tall) in [
            (Shape::Ellipse, 330.0, 220.0),
            (Shape::Ellipse, 210.0, 340.0),
            (Shape::Ellipse, 250.0, 240.0),
            (RECT, 300.0, 190.0),
            (RECT, 160.0, 300.0),
            (RECT, 460.0, 60.0),
            (Shape::Ellipse, 150.0, 90.0),
            (RECT, 110.0, 80.0),
            // Too small for the text: cut.
            (RECT, 70.0, 45.0),
            (Shape::Ellipse, 80.0, 60.0),
        ] {
            for (fit, layout) in [
                (&once, RingLayout::whole()),
                (&FitMode::Spread, sides.clone()),
                (&fit, RingLayout::whole()),
            ] {
                let what = format!("{text:?} round {shape:?} {wide}x{tall}, {fit:?}");
                let run = with_fonts(|fs| real_run(text, &style(15.0), fs));
                let ring = TestPath::Ring(round(shape, wide, tall), true);
                let (run, placed, _) = laid(run, &ring, fit, &layout);
                let found = words(text, &run, &placed);
                let (l, s) = assert_words_read(&what, &found);
                level += l;
                steep += s;
                let lines = two_lines(&found, shape, Vec2::new(wide, tall));
                for line in &lines {
                    assert_line_reads(&what, line);
                }
                // The first line holds the text's start, the second what
                // follows, each its words in order and none left out: a
                // line with no room is cut at its own end.
                let read = |line: &[(&Word, Vec<f32>)]| -> Vec<String> {
                    line.iter().map(|(word, _)| word.text.clone()).collect()
                };
                let source: Vec<&str> = text.split(' ').collect();
                let (first, second) = (read(&lines[0]), read(&lines[1]));
                assert_eq!(first, source[..first.len()], "{what}: the first line");
                let rest = &source[first.len()..];
                let from = rest
                    .iter()
                    .position(|word| Some(word) == second.first().map(|w| w as &str).as_ref());
                assert!(
                    from.is_some_and(|from| (from == 0 || placed.truncated) && {
                        rest[from..].iter().zip(&second).filter(|(a, b)| *a == b).count() == second.len()
                    }),
                    "{what}: the second line {second:?} after {first:?}"
                );
                if placed.truncated {
                    cut += 1;
                    continue;
                }
                assert_eq!(first.len() + second.len(), source.len(), "{what}: whole");
                let letters: usize = found.iter().map(|word| word.letters.len()).sum();
                assert_eq!(
                    letters,
                    text.chars().filter(|c| *c != ' ').count(),
                    "{what}: every letter"
                );
            }
        }
    }
    assert!(
        level > 20,
        "precondition: {level} words written rightward lie level"
    );
    assert!(
        steep > 20,
        "precondition: {steep} words written rightward run steep"
    );
    assert!(cut > 4, "precondition: {cut} are cut");
}

/// Along a line, and round a ring of copies, a mixed text's words each
/// read as in a frame, whichever way the line runs; a repeated text's too.
///
/// Controls: with `leftward::read` never relisting a run, red ("read
/// upward"); with `PathStretch::set_order` setting none, red ("read the
/// wrong way").
#[test]
fn test_flow_leftward_a_line_reads_leftward_and_down() {
    let fit = FitMode::Fit { min: 0.2, max: 4.0 };
    let once = FitMode::Once { filler: None };
    let mut paths = Vec::new();
    for points in [
        &[(0.0, 0.0), (430.0, 0.0)][..],
        &[(0.0, 0.0), (-430.0, 30.0)],
        &[(0.0, 0.0), (40.0, 430.0)],
        &[(0.0, 0.0), (-40.0, -430.0)],
        &[(0.0, 0.0), (170.0, -20.0), (120.0, 170.0), (330.0, 150.0)],
        &[(330.0, 150.0), (230.0, 160.0), (270.0, -60.0), (100.0, -80.0)],
    ] {
        let line = || TestPath::Line(line_through(points).0);
        for fit in [&once, &FitMode::Spread, &fit] {
            paths.push((format!("along {points:?}, {fit:?}"), line(), fit.clone()));
        }
    }
    let (mut level, mut steep) = (0, 0);
    for text in TEXTS {
        for (what, path, fit) in &paths {
            let what = format!("{text:?} {what}");
            let run = with_fonts(|fs| real_run(text, &style(12.0), fs));
            let (run, placed, _) = laid(run, path, fit, &RingLayout::whole());
            let found = words(text, &run, &placed);
            assert!(!found.is_empty(), "precondition: {what}: laid");
            let (l, s) = assert_words_read(&what, &found);
            level += l;
            steep += s;
            // A cut keeps the text's start.
            let source: Vec<&str> = text.split(' ').take(found.len()).collect();
            let kept: Vec<&str> = found.iter().map(|word| word.text.as_str()).collect();
            assert_eq!(kept, source, "{what}: the start");
        }
    }
    assert!(
        level > 10,
        "precondition: {level} words written rightward lie level"
    );
    assert!(
        steep > 10,
        "precondition: {steep} words written rightward run steep"
    );
}
