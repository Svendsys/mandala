// SPDX-License-Identifier: MPL-2.0

//! A `repeat` ring laid clear of its outline (#400, ruling B52.2;
//! design §6.4): the search for the least push, the measure it reads, and
//! the rings it lays. Read of a drawn map: `ring_clear_tests` of the
//! projection.

use glam::Vec2;

#[cfg(test)]
use super::halves_tests::with_seam;
use super::halves_tests::{clearance, REACH_TOLERANCE};
use super::support::{real_run, style, with_fonts};
use crate::document::values::{Direction, Edge, FitMode, Percent, Shape, StartPoint};
use crate::flow::place::clear::CLOSE;
#[cfg(test)]
use crate::flow::place::clear::{least_clear, short_of, sure_push, LAYS};
#[cfg(test)]
use crate::flow::place::ring::MOST_RING_STEPS_OVERRIDE;
#[cfg(test)]
use crate::flow::place::{LAST_RING, MOST_RING_SEARCH};
use crate::flow::{
    inked, offset, outline, place_on_closed, place_ring_clear, placed_inks, Outline, PlacedRun, Rect,
    RingLayout, ShapedRun,
};

/// The outlines rings are laid round: sharp, rounded, a pill and an
/// ellipse, of the sizes a node is.
fn outlines() -> Vec<Outline> {
    let sizes = [(90.0, 90.0), (260.0, 60.0), (100.0, 180.0), (317.0, 211.0)];
    let shapes = [0, 25, 100]
        .map(|radius| Shape::Rectangle {
            radius: Percent::new(radius),
        })
        .into_iter()
        .chain([Shape::Ellipse]);
    shapes
        .flat_map(|shape| {
            sizes.map(|(w, h)| outline(Rect::new(Vec2::new(40.0, -30.0), Vec2::new(w, h)), shape))
        })
        .collect()
}

const TOP: StartPoint = StartPoint {
    edge: Edge::Top,
    at: 0.0,
};

/// How near the nearest ink of `placed` stands to `path` (negative: how
/// far it reaches in), by the outline's plain geometry ([`clearance`]).
fn nearest(run: &ShapedRun, placed: &PlacedRun, path: &Outline) -> f32 {
    placed_inks(run, placed)
        .map(|ink| clearance(path, (ink.origin, ink.max())))
        .fold(f32::INFINITY, f32::min)
}

#[test]
fn test_flow_clear_a_repeat_ring_clears_its_outline() {
    do_flow_clear_a_repeat_ring_clears_its_outline();
}

/// Rings of ornaments and of letters round every one of `outlines`:
/// every ink's box clears the outline, by the outline's plain geometry;
/// the push is the least about it — a ring pushed at all has an ink within
/// twice `CLOSE` of the outline, or crosses it laid that much nearer in,
/// twice for a search ended by `LAYS` — and most ornaments' are pushed,
/// most letters' not.
///
/// Controls, each red: the first lay kept, where the ring was to run, as
/// until B52.2 (an ink of `─` 0.20 into a sharp 90 × 90); the first push
/// that clears kept (0.51 off a sharp 260 × 60, and clear nearer in).
pub fn do_flow_clear_a_repeat_ring_clears_its_outline() {
    let mut pushed = [0; 2];
    let texts = ["─", "● ", "◆", "¤ · ", "HELLO ", "jail (qg) "];
    for (k, text) in texts.into_iter().enumerate() {
        let letters = usize::from(k >= 4);
        for points in [10.8, 27.0] {
            let flow = style(points);
            for path in &outlines() {
                let what = format!("{text:?} at {points} round {path:?}");
                with_fonts(|fs| {
                    let run = real_run(text, &flow, fs);
                    let inks = inked(&run, fs.fonts());
                    let whole = RingLayout::whole();
                    let way = Direction::Clockwise;
                    let (_, placed) = place_ring_clear(&run, &inks, path, TOP, way, &whole, &flow, fs);
                    let off = nearest(&inks, &placed, path);
                    assert!(!placed.glyphs.is_empty() && !placed.truncated, "{what}: laid");
                    assert!(off >= -REACH_TOLERANCE, "{what}: an ink {} into it", -off);
                    if placed.pushed == 0.0 {
                        return;
                    }
                    pushed[letters] += 1;
                    if off <= 2.0 * CLOSE + REACH_TOLERANCE {
                        return;
                    }
                    let nearer = offset(path, placed.pushed - 2.0 * CLOSE);
                    let fit = &FitMode::Repeat;
                    let (_, crosses) = place_on_closed(&run, &nearer, TOP, way, fit, &whole, true, &flow, fs);
                    assert!(
                        nearest(&inks, &crosses, path) < 0.0,
                        "{what}: pushed {}, {off} off it, and clear nearer in",
                        placed.pushed
                    );
                });
            }
        }
    }
    let each = 2 * outlines().len();
    assert!(
        pushed[0] > 2 * each && pushed[1] < each,
        "ornaments' rings pushed: {}, letters': {}",
        pushed[0],
        pushed[1]
    );
}

/// A ring too short for one whole copy of its phrase is pushed as any
/// other: by about what it falls short, whatever its node's width.
///
/// Control: a lay cut by its path read as one stopped by its budget,
/// and so laid at the sure push, as before #417's review: red, a ring
/// 0.02 short pushed 78.8.
#[test]
fn test_flow_clear_a_phrase_longer_than_its_ring_is_pushed_by_what_it_is_short() {
    let texts = [
        ("a time to weep, a time to laugh · ", 14.0, 0.0),
        ("To see a World in a Grain of Sand ✦ ", 16.0, 0.0),
        ("🌸·", 12.0, 60.0),
    ];
    let (mut too_short, mut pushed) = (0, 0);
    for (text, points, spacing) in texts {
        let flow = style(points);
        for shape in [
            Shape::Rectangle {
                radius: Percent::new(25),
            },
            Shape::Ellipse,
        ] {
            for w in 20..=120 {
                let node = Rect::new(Vec2::ZERO, Vec2::new(w as f32, 30.0));
                let path = &offset(&outline(node, shape), 6.0);
                with_fonts(|fs| {
                    let run = real_run(text, &flow, fs);
                    let inks = inked(&run, fs.fonts());
                    let layout = RingLayout {
                        spacing,
                        ..RingLayout::whole()
                    };
                    let (way, fit) = (Direction::Clockwise, &FitMode::Repeat);
                    let (_, first) = place_on_closed(&run, path, TOP, way, fit, &layout, true, &flow, fs);
                    let (_, placed) = place_ring_clear(&run, &inks, path, TOP, way, &layout, &flow, fs);
                    let short = -nearest(&inks, &first, path).min(0.0);
                    assert!(
                        placed.pushed <= 2.0 * short + 1.0,
                        "{text:?} round {path:?}: pushed {} for {short}",
                        placed.pushed
                    );
                    too_short += usize::from(first.truncated);
                    pushed += usize::from(first.truncated && placed.pushed > 0.0);
                });
            }
        }
    }
    assert!(too_short > 100 && pushed > 10, "{too_short} cut, {pushed} pushed");
}

/// The search ends, whatever its lays answer: after at most [`LAYS`] and
/// two more, and with a lay that clears wherever the sure push does. Lays
/// that need a fixed push, at every size; lays that fall short by nearly as
/// much after each step, as a wide mark that slides round a sharp corner
/// does, whose push is found and not left at the sure one; lays whose need
/// jumps with the push, as a ring's marks do; lays that never clear, that
/// clear only at the sure push, that answer no number, and that are cut
/// short, which are laid once more, further out by what they were short,
/// and only where they cross there too once at the sure push. The search
/// says whether it found its push or was left at the sure one.
///
/// Controls, each red: no lay at `sure` after the search; a cut lay
/// searched on, or laid at `sure` at once; the search's word for a lay at
/// `sure` that it was found; the steps out not doubled, the sliding mark's push 100.
#[test]
fn test_flow_clear_the_search_for_the_least_push_ends() {
    const SURE: f32 = 100.0;
    let search = |lay: &dyn Fn(f32) -> (f32, bool)| {
        let mut lays = 0;
        let (ended, found) = least_clear(SURE, |pushed| {
            lays += 1;
            let (short, cut) = lay(pushed);
            ((pushed, short), short, cut)
        });
        assert!(lays <= LAYS + 2, "{lays} lays");
        assert_eq!(found, ended.0 != SURE, "found at {}", ended.0);
        (ended, lays)
    };
    for need in [0.02, 0.3, 1.0, 7.77, 60.0] {
        let ((pushed, _), lays) = search(&|pushed| (need - pushed, false));
        assert!(
            (pushed - need).abs() <= CLOSE && lays <= 2,
            "{need}: {pushed} in {lays}"
        );
    }
    assert_eq!(search(&|_| (-3.0, false)), ((0.0, -3.0), 1), "clear at once");
    assert_eq!(
        search(&|_| (f32::NEG_INFINITY, false)).0 .0,
        0.0,
        "nothing that draws"
    );
    // A mark that slides: each unit out leaves it a fifth less short.
    let ((pushed, _), _) = search(&|p| (4.0 - 0.2 * p, false));
    assert!((20.0..=20.5).contains(&pushed), "a sliding mark: {pushed}");
    // Jumps: at 2.6 the need falls from 5 to nothing, 2 to spare.
    let ((pushed, _), _) = search(&|p| (if p < 2.6 { 5.0 - p } else { -2.0 }, false));
    assert!((2.6..=2.6 + CLOSE).contains(&pushed), "a jump: {pushed}");
    // A need that wavers as the push grows, of many pitches and depths.
    for pitch in [0.013, 0.11, 0.7, 3.1] {
        for depth in [0.4, 2.0, 9.0] {
            let lay = |p: f32| (4.0 - p + depth * (p / pitch).sin(), false);
            let ((pushed, short), _) = search(&lay);
            assert!(
                short <= 0.0101,
                "pitch {pitch}, depth {depth}: {short} at {pushed}"
            );
        }
    }
    assert_eq!(search(&|_| (1.0, false)).0 .0, SURE, "never clear");
    let only = |p: f32| (if p < SURE { 0.02 } else { 0.0 }, false);
    assert_eq!(search(&only), ((SURE, 0.0), LAYS + 1), "clear at the last");
    assert_eq!(search(&|_| (f32::NAN, false)).0 .0, 0.0, "not a number");
    let near = 4.0 + CLOSE;
    assert_eq!(search(&|p| (4.0 - p, true)), ((near, 4.0 - near), 2), "cut short");
    let ((pushed, _), lays) = search(&|p| (4.0 - 0.2 * p, true));
    assert_eq!((pushed, lays), (SURE, 3), "cut short, and crossing again");
}

/// What the search measures an ink by says clear where the outline's plain
/// geometry does ([`clearance`]): boxes of many sizes set all round every
/// one of [`outlines`], from inside it to well off it, are short of
/// clearing it where they reach into it, and not where they stand off it.
///
/// Control: the bend read as a point (`bend` `ZERO`), red.
#[test]
fn test_flow_clear_an_ink_is_short_where_it_reaches_into_the_outline() {
    let (mut into, mut off) = (0, 0);
    for path in outlines() {
        let (center, reach) = (path.rect().center(), 0.5 * path.rect().size);
        for step in 0..72 {
            let way = Vec2::from_angle(step as f32 * std::f32::consts::TAU / 72.0);
            for size in [(2.0, 2.0), (20.0, 1.5), (1.0, 17.0), (15.0, 12.0)].map(Vec2::from) {
                for far in 0..24 {
                    let at = center + way * (reach * (0.9 + 0.04 * far as f32) + far as f32);
                    let ink = Rect::new(at - 0.5 * size, size);
                    let stands = clearance(&path, (ink.origin, ink.max()));
                    let short = short_of(&path, &ink);
                    if stands.abs() < 0.02 {
                        continue;
                    }
                    assert_eq!(
                        stands < 0.0,
                        short > 0.0,
                        "{ink:?} {stands} off {path:?}: {short}"
                    );
                    into += usize::from(stands < 0.0);
                    off += usize::from(stands > 0.0);
                }
            }
        }
    }
    assert!(into > 5_000 && off > 5_000, "{into} in, {off} off");
}

/// A ring laid at the sure push clears, of ornaments, letters and one word with
/// no break, round every one of [`outlines`] and round flat ones.
///
/// Control: the sure push a fiftieth of itself, red: an ink of `● ` 0.39
/// into a sharp 317 × 211.
#[test]
fn test_flow_clear_a_ring_at_the_sure_push_clears() {
    let flat = [(400.0, 4.0), (3.0, 90.0)]
        .map(|(w, h)| outline(Rect::new(Vec2::ZERO, Vec2::new(w, h)), Shape::Ellipse));
    for text in ["─", "● ", "HELLO ", "jail (qg) ", "WWWWWWWW"] {
        let flow = style(27.0);
        for path in outlines().iter().chain(&flat) {
            with_fonts(|fs| {
                let run = real_run(text, &flow, fs);
                let inks = inked(&run, fs.fonts());
                let far = offset(path, sure_push(&inks, path));
                let (whole, fit) = (RingLayout::whole(), &FitMode::Repeat);
                let way = Direction::Clockwise;
                let (_, placed) = place_on_closed(&run, &far, TOP, way, fit, &whole, true, &flow, fs);
                let off = nearest(&inks, &placed, path);
                assert!(off >= 0.0, "{text:?} round {path:?}: {off}");
            });
        }
    }
}

/// `text` at `size` laid clear of `path` ([`place_ring_clear`]), with its
/// inks and the glyph steps its lays took together ([`MOST_RING_SEARCH`]).
#[cfg(test)]
fn searched(text: &str, size: f32, path: &Outline) -> (ShapedRun, PlacedRun, usize) {
    with_fonts(|fs| {
        let flow = style(size);
        let run = real_run(text, &flow, fs);
        let inks = inked(&run, fs.fonts());
        MOST_RING_SEARCH.with(|most| most.set(0));
        let whole = RingLayout::whole();
        let (_, placed) = place_ring_clear(&run, &inks, path, TOP, Direction::Clockwise, &whole, &flow, fs);
        (inks, placed, MOST_RING_SEARCH.with(std::cell::Cell::get))
    })
}

/// #410: the lays of one ring in search of its push share what one ring may
/// take ([`MOST_RING_STEPS`](crate::flow::place::ring::MOST_RING_STEPS)):
/// with that set at 1 to 9 times what one lay of the ring takes, they take
/// less than four times it together, and the ring clears its outline
/// still. Where the bound ended the search before one cleared, the ring
/// stands within five points of where it is laid with no bound, or says
/// that it is uneven (review 6575415921): before, each was laid at the
/// sure push, tens of points out, and said nothing. With no bound the same
/// rings take more than it. Counted in steps.
///
/// Controls: the steps before not counted against the bound, red (`─` round
/// the sharp 260 × 60: 5,944 steps where a lay is 1,948); a search ended
/// laid at the sure push at once, red; one laid there said to be found, red.
#[test]
fn test_flow_clear_the_lays_of_one_ring_share_its_bound() {
    let (mut cut, mut near, mut far) = (0, 0, 0);
    for text in ["─", "● ", "✦·"] {
        for path in &outlines() {
            let (_, least, free) = searched(text, 27.0, path);
            let last = || LAST_RING.with(std::cell::Cell::get).expect("a ring is laid");
            let one = last().spent;
            for lays in [1, 2, 3, 5, 9] {
                let most = one * lays;
                let (inks, placed, spent) =
                    with_seam(&MOST_RING_STEPS_OVERRIDE, most, || searched(text, 27.0, path));
                let what = format!("{text:?} round {path:?}, {lays} lays' {most} steps");
                assert!(spent < 4 * most, "{what}: {spent}");
                assert!(
                    nearest(&inks, &placed, path) >= -REACH_TOLERANCE,
                    "{what}: crosses"
                );
                cut += usize::from(spent < free);
                if spent != free && placed.pushed > 0.0 {
                    let sure = placed.pushed == sure_push(&inks, path);
                    assert!(
                        !sure || last().loss.is_some(),
                        "{what}: far off, and says nothing"
                    );
                    assert!(
                        sure || placed.pushed < least.pushed + 5.0,
                        "{what}: {} out, {} where it is found",
                        placed.pushed,
                        least.pushed
                    );
                    near += usize::from(!sure);
                    far += usize::from(sure);
                }
            }
        }
    }
    assert!(cut > 20, "precondition: the bound ends {cut} searches");
    assert!(near > 3 * far, "{near} rings by their outlines, {far} far off");
}

/// #410: a ring so far out that the floats of its outline are coarser than
/// the push that surely clears it is laid once, at that push: what an ink
/// is short by there is the rounding of its place, not its distance. A
/// ring of `─` round a node of 90 points 10⁹ from the origin, which was
/// laid twice; and the ring of the map that took six minutes to load, `·`
/// 10⁹ out from a node of a point, laid eleven times, here with the
/// most a ring may take set at 300,000 steps. Nearer the origin the ring is searched for as before.
///
/// Control: every ring searched for, red.
#[test]
fn test_flow_clear_a_ring_its_floats_cannot_measure_is_laid_once() {
    const MOST: usize = 300_000;
    let sharp = Shape::Rectangle {
        radius: Percent::new(0),
    };
    let node = |at: f32, across: f32| outline(Rect::new(Vec2::splat(at), Vec2::splat(across)), sharp);
    let rings = [
        ("─", 8.0, node(1e9, 90.0), true),
        ("·", 0.2, offset(&node(0.0, 1.0), 1e9), true),
        ("─", 8.0, node(1e6, 90.0), false),
        ("─", 8.0, node(0.0, 90.0), false),
    ];
    for (text, size, path, once) in rings {
        let (inks, placed, spent) =
            with_seam(&MOST_RING_STEPS_OVERRIDE, MOST, || searched(text, size, &path));
        let last = LAST_RING
            .with(std::cell::Cell::get)
            .expect("a ring is laid")
            .spent;
        let what = format!("{text:?} round {path:?}: {spent} steps, {last} the last lay's");
        assert_eq!(spent == last, once, "{what}");
        assert_eq!(placed.pushed == sure_push(&inks, &path), once, "{what}");
        assert!(spent <= 2 * MOST, "{what}");
    }
}
