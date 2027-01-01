// SPDX-License-Identifier: MPL-2.0

//! Whole glyphs between two ends (#296, rule 5): the count is whole and
//! the nearer of the two that fit, every gap between two inks the same,
//! the ends' too, one pitch whichever way the path runs, and each end's
//! gap measured to the boxes beside it. The pattern is synthetic — one
//! glyph, advance 6, its ink a 2 × 2 square 2 in from its pen — so its
//! own gap is `6 − 4 + 2 = 4` and every expected position is a closed
//! form of those numbers.

use glam::Vec2;

use crate::flow::shape::Ink;
use crate::flow::tests::support::{close, synthetic};
use crate::flow::{past, place_caps, place_pitched, CapLay, Curve, PathEnd, PlacedRun, Rect, ShapedRun};

/// The fixture's advance, ink square and the gap they leave.
const ADVANCE: f32 = 6.0;
const INK: f32 = 2.0;
const GAP: f32 = ADVANCE - INK;

/// A one-glyph ornament: advance 6, ink the 2 × 2 square 2 in from its
/// pen, 3 above its baseline.
fn dot() -> ShapedRun {
    let mut run = synthetic(&[ADVANCE], 12.0);
    let glyph = &mut run.glyphs[0];
    glyph.letter = false;
    glyph.ink = Some(Ink {
        min: Vec2::new(2.0, -3.0),
        max: Vec2::new(2.0 + INK, -3.0 + INK),
    });
    run
}

/// The canvas box of each placed glyph's ink, by the run's metrics: the
/// pen sits the run's baseline below the glyph's box.
fn inks(run: &ShapedRun, placed: &PlacedRun) -> Vec<Rect> {
    placed
        .glyphs
        .iter()
        .map(|g| {
            let ink = run.glyphs[g.glyph as usize]
                .ink
                .expect("the fixture's glyph is inked");
            let pen = g.pos + Vec2::new(0.0, run.baseline());
            Rect::new(pen + ink.min, ink.max - ink.min)
        })
        .collect()
}

/// The gap between two boxes on the axis they are apart on.
fn apart(a: &Rect, b: &Rect) -> f32 {
    let d = (b.origin - a.max()).max(a.origin - b.max());
    d.max_element()
}

const NO_END: PathEnd<'static> = PathEnd {
    inks: &[],
    stop: None,
    hold: 0.0,
    joined: false,
};

#[test]
fn test_flow_pitched_holds_the_nearer_whole_count_evenly() {
    do_flow_pitched_holds_the_nearer_whole_count_evenly();
}

/// Along 103 units 16 inks fit at their own gap, taking 100 with both end
/// gaps; 17 take 106. 17 needs the smaller change, −3 over 18 gaps against
/// +3 over 17, so 17 are laid, every gap `4 − 1/6`, the two at the ends
/// from the path's ends.
pub fn do_flow_pitched_holds_the_nearer_whole_count_evenly() {
    let run = dot();
    let placed = place_pitched(
        &run,
        &Curve::Line(Vec2::ZERO, Vec2::new(103.0, 0.0)),
        0.0,
        [NO_END; 2],
    );
    let boxes = inks(&run, &placed);
    assert_eq!(
        boxes.len(),
        17,
        "the nearer whole count: 17 (−3 over 18 gaps), not 16 (+3 over 17)"
    );
    let gap = GAP - 3.0 / 18.0;
    close(
        boxes[0].origin.x,
        gap,
        1e-3,
        "the start's gap, from the path's start",
    );
    close(
        103.0 - boxes[16].max().x,
        gap,
        1e-3,
        "the end's gap, to the path's end",
    );
    for pair in boxes.windows(2) {
        close(apart(&pair[0], &pair[1]), gap, 1e-3, "every gap between two inks");
    }
    for b in &boxes {
        close(b.center().y, 0.0, 1e-3, "every ink centered on the path");
    }
}

#[test]
fn test_flow_pitched_keeps_one_ink_gap_in_every_direction() {
    do_flow_pitched_keeps_one_ink_gap_in_every_direction();
}

/// The distance between two boxes where they are apart, `0` where they
/// meet.
fn box_apart(a: &Rect, b: &Rect) -> f32 {
    (b.origin - a.max())
        .max(a.origin - b.max())
        .max(Vec2::ZERO)
        .length()
}

/// A pattern keeps one ink gap whichever way the path runs (rule 5, as
/// ruled on #326): a dash, its ink 4 wide and 1 tall with a natural gap
/// of 2, is laid 103 units across, down and on the diagonal, every two
/// neighbors' boxes the same distance apart. So its centers step 4 + 2
/// across and 1 + 2 down: across 17 dashes, `17·4 + 18·g = 103` at
/// `g = 1.944`, nearer 2 than 16 at 2.294; down 34, `34·1 + 35·g = 103`
/// at `g = 1.971`, nearer than 33 at 2.059.
pub fn do_flow_pitched_keeps_one_ink_gap_in_every_direction() {
    let mut run = dot();
    run.glyphs[0].ink = Some(Ink {
        min: Vec2::new(1.0, -3.0),
        max: Vec2::new(5.0, -2.0),
    });
    let laid = |to: Vec2| {
        let path = Curve::Line(Vec2::ZERO, to);
        let boxes = inks(&run, &place_pitched(&run, &path, 0.0, [NO_END; 2]));
        let gaps: Vec<f32> = boxes.windows(2).map(|p| box_apart(&p[0], &p[1])).collect();
        (boxes, gaps)
    };
    for (to, count, gap) in [
        (Vec2::new(103.0, 0.0), 17, 2.0 - 1.0 / 18.0),
        (Vec2::new(0.0, 103.0), 34, 2.0 - 1.0 / 35.0),
        (Vec2::new(103.0, 103.0) / 2.0_f32.sqrt(), 0, 0.0),
    ] {
        let (boxes, gaps) = laid(to);
        if count > 0 {
            assert_eq!(boxes.len(), count, "the nearer whole count toward {to}");
            close(gaps[0], gap, 1e-3, &format!("the gap toward {to}"));
        }
        for g in &gaps {
            close(*g, gaps[0], 1e-3, &format!("every ink gap toward {to}"));
        }
        assert!(
            (gaps[0] - 2.0).abs() < 0.2,
            "the gap toward {to} is the dash's own 2, and its share of the slack: {}",
            gaps[0]
        );
    }
}

#[test]
fn test_flow_pitched_keeps_marks_that_touch_in_a_row_to_its_beat() {
    do_flow_pitched_keeps_marks_that_touch_in_a_row_to_its_beat();
}

/// Marks whose inks touch in a plain row keep its distance from center to
/// center whichever way the path runs (ruling B52.5), and a pattern asked
/// no spacing shows no gap a row does not: its beat is never wider. A dash
/// 6.2 wide and 1 tall on an advance of 6 is so a line across, its inks
/// touching, and a ladder down, its rungs 5 apart; on the diagonal and
/// round an arch the beat is the same. A bar 4.2 wide and 12 tall on an
/// advance of 4 does not climb over the one before it: down, they only
/// touch, as they do in the row. With a spacing of 3 the beat is 9.
///
/// Controls: every gap kept box to box, as other marks' (`Mark::row`
/// infinite), red (no ladder is laid); a slack above none
/// taken for a line's (`loose` without `unbroken`), red (the line's beat
/// 6.04); a beat kept with no regard to where the inks touch, red (bars
/// 4 apart down).
pub fn do_flow_pitched_keeps_marks_that_touch_in_a_row_to_its_beat() {
    let mark = |wide: f32, tall: f32| {
        let mut run = dot();
        run.glyphs[0].advance = wide - 0.2;
        run.glyphs[0].ink = Some(Ink {
            min: Vec2::new(-0.1, -3.0 - 0.5 * tall),
            max: Vec2::new(wide - 0.1, -3.0 + 0.5 * tall),
        });
        run
    };
    let (dash, bar) = (mark(6.2, 1.0), mark(4.2, 12.0));
    // The least and the most center-to-center distance, and the widest gap
    // between two inks, below zero where they lie over each other.
    let read = |run: &ShapedRun, path: &Curve, spacing: f32| {
        let boxes = inks(run, &place_pitched(run, path, spacing, [NO_END; 2]));
        assert!(boxes.len() >= 8, "precondition: {} marks", boxes.len());
        let (mut least, mut most, mut gap) = (f32::INFINITY, 0.0_f32, f32::NEG_INFINITY);
        for pair in boxes.windows(2) {
            let beat = pair[0].center().distance(pair[1].center());
            (least, most) = (least.min(beat), most.max(beat));
            gap = gap.max(apart(&pair[0], &pair[1]));
        }
        (boxes.len(), least, most, gap)
    };
    let line = |x: f32, y: f32| Curve::Line(Vec2::ZERO, Vec2::new(x, y));
    let arch = Curve::Cubic(
        Vec2::ZERO,
        Vec2::new(0.0, 90.0),
        Vec2::new(120.0, 90.0),
        Vec2::new(120.0, 0.0),
    );
    for (way, path) in [
        ("across", line(103.0, 0.0)),
        ("down", line(0.0, 103.0)),
        ("diagonal", line(75.0, 75.0)),
        ("arch", arch),
    ] {
        let (count, least, most, gap) = read(&dash, &path, 0.0);
        // Round the arch the marks turn, and a beat is read between the
        // centers of their boxes: half a percent of it.
        let same = if way == "arch" { 0.03 } else { 0.02 };
        // Its marks as many as touch, a line across gives of its beat no
        // more than its last mark, and any other what it stands off with
        // too: two beats in all, shared by all of them (#421).
        let given = if way == "across" { 1.0 } else { 2.0 };
        let floor = 6.0 * (1.0 - given / count as f32) - same;
        assert!(
            most - least <= same && most <= 6.0 + 1e-3 && least >= floor,
            "{way}: beats of {least} to {most}, a row's 6"
        );
        match way {
            "across" => assert!(gap <= 0.0, "a line across: a gap of {gap}"),
            "down" => assert!(gap >= 4.5, "a ladder down: {gap} between two rungs"),
            _ => {}
        }
        let (_, least, most, _) = read(&dash, &path, 3.0);
        assert!(
            most - least <= 0.02 && (least - 9.0).abs() <= 0.6,
            "{way}, spaced: beats of {least} to {most}, a row's 6 and 3"
        );
    }
    let (count, least, most, gap) = read(&bar, &line(0.0, 203.0), 0.0);
    assert!(
        least >= 11.8 * (1.0 - 2.0 / count as f32) - 0.02 && most <= 11.8 + 1e-3 && gap <= -0.2 + 1e-3,
        "bars down: {least} to {most} apart, touching as in a row at 11.8"
    );
    let boxes = inks(&bar, &place_pitched(&bar, &arch, 0.0, [NO_END; 2]));
    for pair in boxes.windows(2) {
        let gap = apart(&pair[0], &pair[1]);
        assert!(
            (-0.7..=-0.2 + 0.02).contains(&gap),
            "bars round an arch: {gap}, touching as in a row at -0.2"
        );
    }
}

#[test]
fn test_flow_pitched_measures_each_end_to_the_boxes_beside_it() {
    do_flow_pitched_measures_each_end_to_the_boxes_beside_it();
}

/// The boxes at each end lie off the path's ends: at the start 10 before
/// it, at the end 5 past it. The end glyphs follow them, their inks back
/// past the start and on past the end as far as `stop` allows, so each
/// end's gap to its box is the gap between the inks. With no `stop`, the
/// start glyph's ink comes back to the path's start and no further:
/// 10 from its box, more than the gap it would keep.
pub fn do_flow_pitched_measures_each_end_to_the_boxes_beside_it() {
    let run = dot();
    let path = Curve::Line(Vec2::ZERO, Vec2::new(103.0, 0.0));
    let start = [Rect::new(Vec2::new(-30.0, -10.0), Vec2::new(20.0, 20.0))];
    let end = [Rect::new(Vec2::new(108.0, -10.0), Vec2::new(20.0, 20.0))];
    let laid = |stop: Option<f32>| {
        let ends = [
            PathEnd {
                inks: &start,
                stop,
                hold: 0.0,
                joined: false,
            },
            PathEnd {
                inks: &end,
                stop: Some(0.5 * INK - 5.0),
                hold: 0.0,
                joined: false,
            },
        ];
        inks(&run, &place_pitched(&run, &path, 0.0, ends))
    };
    let boxes = laid(Some(0.5 * INK - 10.0));
    let inner: Vec<f32> = boxes.windows(2).map(|p| apart(&p[0], &p[1])).collect();
    let mean = inner.iter().sum::<f32>() / inner.len() as f32;
    for g in &inner {
        close(*g, mean, 1e-2, "every gap between two inks");
    }
    close(
        apart(&start[0], &boxes[0]),
        mean,
        0.02 * mean,
        "the start's gap, to the box behind the path's start",
    );
    close(
        apart(&boxes[boxes.len() - 1], &end[0]),
        mean,
        0.02 * mean,
        "the end's gap, to the box past the path's end",
    );
    let held = laid(None);
    assert!(
        mean < 9.0,
        "precondition: the gap {mean} is less than the 10 the box lies back, so holding shows"
    );
    close(
        apart(&start[0], &held[0]),
        10.0,
        0.02,
        "held to the path's start, the start glyph's ink reaches the start and no further: the box's 10 back",
    );
}

#[test]
fn test_flow_pitched_measures_the_far_end_of_a_long_path() {
    do_flow_pitched_measures_the_far_end_of_a_long_path();
}

/// A path some 26 000 long holds thousands of inks, and its far end's gap
/// is measured to the box past it as a short path's is: within 2% of the
/// gap the inks are laid at, at every one of twenty lengths. Laid by
/// thousands of `f32` steps, the far end drifted by whole points, and a
/// hair's move of the end moved its glyph by one, so the measure never
/// settled (#296: `stress_long_edges`' long links).
pub fn do_flow_pitched_measures_the_far_end_of_a_long_path() {
    let run = dot();
    for k in 0..20 {
        let length = 26_000.0 + 37.3 * k as f32;
        let path = Curve::Line(Vec2::ZERO, Vec2::new(length, 0.0));
        let end = [Rect::new(Vec2::new(length + 1.0, -10.0), Vec2::new(20.0, 20.0))];
        let ends = [
            NO_END,
            PathEnd {
                inks: &end,
                stop: Some(0.5 * INK - 5.0),
                hold: 0.0,
                joined: false,
            },
        ];
        let boxes = inks(&run, &place_pitched(&run, &path, 0.0, ends));
        assert!(
            boxes.len() > 4000,
            "precondition: thousands of inks ({})",
            boxes.len()
        );
        let near: Vec<f32> = boxes[boxes.len() - 20..]
            .windows(2)
            .map(|p| apart(&p[0], &p[1]))
            .collect();
        let mean = near.iter().sum::<f32>() / near.len() as f32;
        close(
            apart(&boxes[boxes.len() - 1], &end[0]),
            mean,
            0.02 * mean,
            &format!("the far end's gap on a path {length} long"),
        );
    }
}

#[test]
fn test_flow_pitched_lays_no_text_and_no_empty_path() {
    do_flow_pitched_lays_no_text_and_no_empty_path();
}

/// Text has no ink to space by, and a path of no length no room: neither
/// is laid. The same path laid with the inked fixture holds glyphs, so
/// each emptiness is the case's own.
pub fn do_flow_pitched_lays_no_text_and_no_empty_path() {
    let line = Curve::Line(Vec2::ZERO, Vec2::new(103.0, 0.0));
    assert!(
        !place_pitched(&dot(), &line, 0.0, [NO_END; 2]).glyphs.is_empty(),
        "precondition: the dot is laid"
    );
    let text = synthetic(&[ADVANCE, ADVANCE], 12.0);
    assert!(
        place_pitched(&text, &line, 0.0, [NO_END; 2]).glyphs.is_empty(),
        "text is not laid"
    );
    let point = Curve::Line(Vec2::ZERO, Vec2::ZERO);
    assert!(
        place_pitched(&dot(), &point, 0.0, [NO_END; 2]).glyphs.is_empty(),
        "a path of no length holds nothing"
    );
}

/// A path whose far half is its near half mirrored: laid along it, the
/// pattern's last ink lies where its first does, mirrored, when both ends'
/// gaps are the same.
#[cfg(test)]
struct Mirrored {
    path: Curve,
    /// Where its first ink's center lies mirrored to its far half.
    mirror: Box<dyn Fn(Vec2) -> Vec2>,
}

/// An arch `across` wide, its control points `high` up: its far half its
/// near one mirrored left to right.
#[cfg(test)]
fn arch(across: f32, high: f32) -> Mirrored {
    Mirrored {
        path: Curve::Cubic(
            Vec2::ZERO,
            Vec2::new(0.0, high),
            Vec2::new(across, high),
            Vec2::new(across, 0.0),
        ),
        mirror: Box::new(move |p| Vec2::new(across - p.x, p.y)),
    }
}

/// An S `across` wide and `high` tall, level at both ends: its far half
/// its near one turned half round.
#[cfg(test)]
fn ess(across: f32, high: f32) -> Mirrored {
    Mirrored {
        path: Curve::Cubic(
            Vec2::ZERO,
            Vec2::new(0.6 * across, 0.0),
            Vec2::new(0.4 * across, high),
            Vec2::new(across, high),
        ),
        mirror: Box::new(move |p| Vec2::new(across, high) - p),
    }
}

/// Every path of two spreads of 160 is laid from end gap to end gap
/// (#358), whatever its solve meets on the way: the slack solve goes on
/// past a round the lay does not answer — one that moves the slack and
/// moves the lay by less than a thousandth of what the move asks of its
/// gaps, since the inks' places step with the canvas's floats and a small
/// move may leave them where they were — and where the bracket of slacks
/// closes on a jump of the last ink, both sides of it further from the
/// end gap than the tolerance, the inks are laid between the two. The
/// arches are #358's, 1,120.6 + 0.37·i across and 313.77 + 0.5·j high, i
/// below 40 and j below 4; the esses the same steps from 1,500 by 200.
///
/// Of each lay: the solve says its last ink is within the tolerance,
/// 1e-3, of where its end gap puts it, and does not call it uneven; the
/// last ink lies there by the canvas, mirrored where the first does; and
/// every gap between two inks is the pattern's and the slack to a
/// hundredth of a point, which is what the gaps' own refinement leaves
/// round a bend. Which paths meet such a round falls where the canvas's
/// float steps fall, so the spreads are held to how many do: 11 of the
/// arches and 22 of the esses as this is written, 8 and 15 at the least;
/// and that some of each are laid between two lays.
///
/// Controls: the lay between left out, the nearer of the bracket's two
/// laid instead (as at 282bccca), red ("the arch
/// 1130.59 across and 313.76797 high", its last ink 1.5e-3 short). The stop for a
/// round the lay does not answer taken on every path, not only where the
/// path's float steps are wider than the pattern's gaps, red ("the arch
/// 1125.0399 across and 314.76797 high", stopped at its first such round,
/// 1.2e-3 short).
///
/// Not a `do_*` body: it reads what the solve reached through a
/// test-only record (`pitch::SOLVED`), which a bench build does not
/// compile.
#[test]
fn test_flow_pitched_solves_past_a_round_the_lay_does_not_answer() {
    use crate::flow::place::pitch::SOLVED;
    let run = dot();
    type Shape = fn(f32, f32) -> Mirrored;
    let spreads = [
        ("arch", arch as Shape, Vec2::new(1120.6, 313.767_97), 8),
        ("ess", ess as Shape, Vec2::new(1500.0, 200.0), 15),
    ];
    for (name, shape, from, at_least) in spreads {
        let (mut unanswered, mut between) = (0, 0);
        for i in 0..160_u16 {
            let size = from + Vec2::new(0.37 * f32::from(i % 40), 0.5 * f32::from(i / 40));
            let Mirrored { path, mirror } = shape(size.x, size.y);
            // A Bézier is no longer than its control polygon.
            let longest = size.x + 2.0 * size.y;
            assert!(
                2.0 * longest * f32::EPSILON < GAP,
                "precondition: the path's float steps, {} at the most, are narrower than the pattern's gap {GAP}",
                longest * f32::EPSILON
            );
            SOLVED.with(|solved| solved.set(None));
            let placed = place_pitched(&run, &path, 0.0, [NO_END; 2]);
            let solved = SOLVED.with(std::cell::Cell::get).expect("the pattern is laid");
            let what = format!("the {name} {} across and {} high ({solved:?})", size.x, size.y);
            unanswered += usize::from(solved.unanswered > 0);
            between += usize::from(solved.between);
            assert_eq!(
                placed.glyphs.len(),
                solved.count,
                "precondition: {what}: one glyph an ink"
            );
            assert!(
                solved.missed.abs() <= 1e-3 && !solved.uneven,
                "{what}: its last ink is not at its end gap"
            );
            let laid = inks(&run, &placed);
            let (first, last) = (laid[0].center(), laid[laid.len() - 1].center());
            // The tolerance, and the float steps of the places compared.
            let off = (mirror(first) - last).length();
            assert!(
                off <= 1e-3 + 4.0 * longest * f32::EPSILON,
                "{what}: its last ink is {off} from where its first lies mirrored"
            );
            for (k, pair) in laid.windows(2).enumerate() {
                let gap = far_gap(&pair[0], &pair[1]);
                assert!(
                    (gap - f64::from(GAP + solved.slack)).abs() <= 1e-2,
                    "{what}: gap {k} is {gap}"
                );
            }
        }
        assert!(
            unanswered >= at_least && between > 0,
            "precondition: of the spread of the {name}, {unanswered} met a round the lay did not answer, \
             {at_least} at the least, and {between} are laid between two lays"
        );
    }
}

/// A path that folds back on itself at a sharp corner has places no gap
/// reaches: past the fold the inks come back beside the ones before it,
/// and the slack that would lay the last ink at its end gap may be none
/// at all. Such a lay is laid as evenly as was found, and says that it is
/// uneven (#358, `RingLoss::Uneven`): the V below, 616 long to its fold
/// and 332 back, whose worst gap is over a point off the one its slack
/// makes it, where the same path laid out straight keeps every gap and
/// says nothing.
///
/// Controls: with `place_pitched_capped` telling its trace nothing of it,
/// red ("a fold"); with every lay between two taken for even, red
/// likewise.
///
/// Not a `do_*` body: it reads the placement's trace.
#[test]
fn test_flow_pitched_says_where_no_slack_lays_it_evenly() {
    use crate::flow::place::pitch::{place_pitched_capped, SOLVED};
    use crate::flow::place::ring::RingLoss;
    let run = dot();
    let size = 600.0 * (1.0 + 0.0137 * 2.0);
    let [fold, end] = [Vec2::new(0.6, 0.3), Vec2::new(0.05, 0.35)].map(|p| p * size);
    let straight = fold + fold.normalize() * (end - fold).length();
    for (what, to, uneven) in [("a fold", end, true), ("no fold", straight, false)] {
        let path = [Curve::Line(Vec2::ZERO, fold), Curve::Line(fold, to)];
        let mut trace = crate::flow::place::Trace::default();
        let placed = place_pitched_capped(
            &run,
            &path,
            0.0,
            [NO_END; 2],
            crate::flow::MAX_PLACED_GLYPHS,
            Some(&mut trace),
        );
        let solved = SOLVED.with(std::cell::Cell::get).expect("the pattern is laid");
        let laid = inks(&run, &placed);
        let worst = laid
            .windows(2)
            .map(|pair| (far_gap(&pair[0], &pair[1]) - f64::from(GAP + solved.slack)).abs())
            .fold(f64::from(solved.missed.abs()), f64::max);
        assert_eq!(
            worst > 1.0,
            uneven,
            "precondition: {what}: the lay is {worst} off at its worst"
        );
        assert_eq!(
            trace.ring,
            uneven.then_some(RingLoss::Uneven),
            "{what}: whether the placement says it is uneven, {worst} off at its worst"
        );
    }
}

/// Round a turn as tight as its inks, where the last ink moves by far less
/// or by twice what an equal share of each gap asks of it, the slack is
/// solved all the same (#358), in the rounds it has: every lay's last ink
/// within the tolerance, 1e-3, of its end gap, its inks as even as a lay at
/// its slack is — but four of the 48, loops, which say that they are
/// uneven: the smallest, at the origin and off it, a gap of whose three
/// inks no slack brings within a point of the others where they come to
/// the cusp, and two up to 0.004 short where the canvas's floats are 2.4e-4
/// apart. A cusp-like
/// loop some 20 across, at the canvas's origin and 3,000 off it, along
/// which the shares close a tenth of the miss a round and never pass the
/// end; and an S and a bow between two pairs of boxes, along which they
/// step to and fro between two slacks, and one that lays the last ink where
/// its end gap puts it is found for every one all the same, none of them
/// laid between two.
///
/// Controls: the late rounds stepping by the shares alone, red
/// ("a loop: 0 of 12 unsolved at the most", up to 0.02 short); their step
/// not doubled while no slack has passed the end, red ("a loop far off: 1
/// of 12 unsolved", two laid short); a step back across the bracket taken,
/// red ("an S between boxes: 0 of 12 laid between two slacks", three laid
/// so).
///
/// Not a `do_*` body: it reads what the solve reached through a
/// test-only record (`pitch::SOLVED`), which a bench build does not
/// compile.
#[test]
fn test_flow_pitched_solves_round_a_turn_as_tight_as_its_inks() {
    use crate::flow::place::pitch::SOLVED;
    let run = dot();
    let boxes_at = |from: Vec2, to: Vec2| {
        [
            [
                Rect::new(from - Vec2::new(9.0, 6.0), Vec2::new(5.0, 9.0)),
                Rect::new(from - Vec2::new(5.0, 9.0), Vec2::new(9.0, 4.0)),
            ],
            [
                Rect::new(to + Vec2::new(-3.0, 2.0), Vec2::new(5.0, 9.0)),
                Rect::new(to + Vec2::new(3.0, -4.0), Vec2::new(5.0, 9.0)),
            ],
        ]
    };
    let cubic = |[b, c, d]: [Vec2; 3], size: f32, at: Vec2| {
        Curve::Cubic(at, at + b * size, at + c * size, at + d * size)
    };
    let (looped, bent) = (
        [Vec2::new(1.4, 0.9), Vec2::new(-0.6, 0.9), Vec2::new(0.8, 0.0)],
        [Vec2::new(0.6, 0.0), Vec2::new(0.4, 0.5), Vec2::new(1.0, 0.5)],
    );
    // The bow, a quadratic, as the cubic it is.
    let bow = [
        Vec2::new(0.6, 0.066_666_67),
        Vec2::new(0.833_333_3, 0.333_333_34),
        Vec2::new(0.7, 0.8),
    ];
    for (what, shape, size, at, boxed, [unsolved, between]) in [
        ("a loop", looped, 20.0, 0.0, false, [1, 4]),
        ("a loop far off", looped, 20.0, 3000.0, false, [3, 6]),
        ("an S between boxes", bent, 100.0, 0.0, true, [0, 0]),
        ("a bow between boxes", bow, 20.0, 0.0, true, [0, 0]),
    ] {
        let (mut missed, mut halfway) = (Vec::new(), Vec::new());
        for i in 0..12_u8 {
            let size = size * (1.0 + 0.0137 * f32::from(i));
            let at = Vec2::splat(at);
            let path = cubic(shape, size, at);
            let boxes = boxes_at(at, at + shape[2] * size);
            let ends = [0, 1].map(|end| {
                if boxed {
                    PathEnd {
                        inks: &boxes[end],
                        stop: Some(0.5 * INK - 6.0),
                        hold: 0.0,
                        joined: false,
                    }
                } else {
                    NO_END
                }
            });
            SOLVED.with(|solved| solved.set(None));
            place_pitched(&run, &path, 0.0, ends);
            let solved = SOLVED.with(std::cell::Cell::get).expect("the pattern is laid");
            assert!(
                solved.missed.abs() <= 1e-3 || solved.uneven,
                "{what} {size} across is off its end gap and does not say so: {solved:?}"
            );
            if !solved.solved {
                missed.push((size, solved));
            }
            if solved.between {
                halfway.push((size, solved));
            }
        }
        assert!(
            missed.len() <= unsolved,
            "{what}: {unsolved} of 12 unsolved at the most: {missed:?}"
        );
        assert!(
            halfway.len() <= between,
            "{what}: {between} of 12 laid between two slacks at the most: {halfway:?}"
        );
    }
}

#[test]
fn test_flow_pitched_says_where_an_end_gap_is_not_kept() {
    do_flow_pitched_says_where_an_end_gap_is_not_kept();
}

/// A lay with one end gap off says that it is uneven, though every gap
/// between two of its inks is the same (#358, review 6518108571). Along a
/// line between two boxes, a third beside it near one end: as the end gap
/// asked for grows, that end's ink is set past the third box at once, by
/// some points, so that no slack lays the inks to both ends. With the third
/// at the start the start's gap is off, and with it at the end the end's:
/// by more than a point, a lone ink, its other gap kept. So is it, by half
/// a point, at the end of three inks, the gaps between them kept too.
///
/// Measured between the placed ink boxes and the boxes at the ends.
///
/// Controls: with no end gap measured, red ("along 18, a box [9, 3] from
/// its start: it says that it is uneven"); the end's measured and the
/// start's not, red (the same line); a held end that lies short of its gap
/// taken for one that keeps it, red ("its end gaps are [3.82, 0.74]").
pub fn do_flow_pitched_says_where_an_end_gap_is_not_kept() {
    use crate::flow::place::pitch::place_pitched_capped;
    use crate::flow::place::ring::RingLoss;
    use crate::flow::place::Trace;
    let run = dot();
    for (length, beside, at_start, count, off) in [
        (18.0_f32, Vec2::new(9.0, 3.0), true, 1, 1.0..2.0),
        (14.0, Vec2::new(9.0, 3.0), false, 1, 1.0..2.0),
        (17.0, Vec2::new(6.0, 5.0), false, 3, 0.4..0.5),
    ] {
        let what = format!(
            "along {length}, a box {beside} from its {}",
            if at_start { "start" } else { "end" }
        );
        let mirrored = |b: Rect| Rect::new(Vec2::new(length - b.max().x, b.origin.y), b.max() - b.origin);
        let before = Rect::new(Vec2::new(-8.0, -3.0), Vec2::new(5.0, 6.0));
        let third = Rect::new(beside, Vec2::new(6.0, 4.0));
        let (two, one) = if at_start {
            ([before, third], [mirrored(before)])
        } else {
            ([mirrored(before), mirrored(third)], [before])
        };
        let boxes: [&[Rect]; 2] = if at_start { [&two, &one] } else { [&one, &two] };
        let ends = boxes.map(|inks| PathEnd {
            inks,
            stop: None,
            hold: 0.0,
            joined: false,
        });
        let mut trace = Trace::default();
        let placed = place_pitched_capped(
            &run,
            &Curve::Line(Vec2::ZERO, Vec2::new(length, 0.0)),
            0.0,
            ends,
            crate::flow::MAX_PLACED_GLYPHS,
            Some(&mut trace),
        );
        let laid = inks(&run, &placed);
        assert_eq!(laid.len(), count, "precondition: {what}: its inks");
        let end_gap = |ink: &Rect, boxes: &[Rect]| {
            let gaps = boxes.iter().map(|b| far_gap(b, ink));
            gaps.fold(f64::INFINITY, f64::min)
        };
        let gaps = [end_gap(&laid[0], boxes[0]), end_gap(&laid[count - 1], boxes[1])];
        let (kept, other) = if at_start {
            (gaps[1], gaps[0])
        } else {
            (gaps[0], gaps[1])
        };
        for pair in laid.windows(2) {
            let gap = far_gap(&pair[0], &pair[1]);
            assert!(
                (gap - kept).abs() <= 1e-3,
                "precondition: {what}: every other gap is the same: {gap} and {kept}"
            );
        }
        assert!(
            off.contains(&(other - kept).abs()),
            "{what}: its end gaps are {gaps:?}, {off:?} apart"
        );
        assert_eq!(
            trace.ring,
            Some(RingLoss::Uneven),
            "{what}: it says that it is uneven, its end gaps {gaps:?}"
        );
    }
}

#[test]
fn test_flow_pitched_lays_the_more_even_of_what_its_slack_closed_on() {
    do_flow_pitched_lays_the_more_even_of_what_its_slack_closed_on();
}

/// Where no slack lays the inks, they are laid as evenly as was found
/// (#358): between the two lays the slack closed on, or, where that is
/// further off, as the nearer of the two. Along a path that turns back
/// twice, the inks past a turn lie on one of its legs in the one lay and
/// on the next in the other, and between them neither's gaps are kept: one
/// is 2.8 points off there. In the nearer lay, which is laid, every gap is
/// the same and the last ink is 1.2 short of the path's end, and it says
/// that it is uneven.
///
/// Control: the lay between the two kept whatever it is off by, red.
pub fn do_flow_pitched_lays_the_more_even_of_what_its_slack_closed_on() {
    use crate::flow::place::pitch::place_pitched_capped;
    use crate::flow::place::ring::RingLoss;
    use crate::flow::place::Trace;
    let run = dot();
    let turns = [
        Vec2::ZERO,
        Vec2::new(120.0, 50.4),
        Vec2::new(1.2, 92.4),
        Vec2::new(47.0, 92.4),
    ];
    let path: Vec<Curve> = turns.windows(2).map(|w| Curve::Line(w[0], w[1])).collect();
    let mut trace = Trace::default();
    let placed = place_pitched_capped(
        &run,
        &path,
        0.0,
        [NO_END; 2],
        crate::flow::MAX_PLACED_GLYPHS,
        Some(&mut trace),
    );
    let laid = inks(&run, &placed);
    let mut gaps: Vec<f64> = laid.windows(2).map(|pair| far_gap(&pair[0], &pair[1])).collect();
    gaps.sort_by(f64::total_cmp);
    let own = gaps[gaps.len() / 2];
    let off = (own - gaps[0]).max(gaps[gaps.len() - 1] - own);
    let [from_start, from_end] = from_ends(&path, &laid);
    let short = (from_end - from_start).abs();
    assert!(
        off <= 1e-3 && (1.0..1.5).contains(&short),
        "{} inks, a gap {off} off the {own} between most, the last {short} short: 1.2, as in the nearer lay",
        laid.len()
    );
    assert_eq!(trace.ring, Some(RingLoss::Uneven), "it says that it is uneven");
}

/// A path that folds back on itself, 0.6 across and 0.3 down, then most of
/// the way back, `size` times: its two legs each a straight cubic, or
/// nearly.
fn fold(size: f32) -> Vec<Curve> {
    let v = |x: f32, y: f32| Vec2::new(x, y) * size;
    vec![
        Curve::Cubic(Vec2::ZERO, v(0.2, 0.1), v(0.4, 0.2), v(0.6, 0.3)),
        Curve::Cubic(v(0.6, 0.3), v(0.4, 0.31), v(0.2, 0.33), v(0.05, 0.35)),
    ]
}

#[test]
fn test_flow_pitched_says_where_an_end_with_no_box_is_not_kept() {
    do_flow_pitched_says_where_an_end_with_no_box_is_not_kept();
}

/// With nothing beside its ends, a lay's end gaps are measured too, from
/// the path's ends (#358, review 6518108571): along a fold 88.75 across,
/// 16 inks lie with every gap between them the same, and the last a fifth
/// of a point further from the path's end than the first from its start.
/// It says that it is uneven.
///
/// Control: an end with no box taken to be at its gap, red.
pub fn do_flow_pitched_says_where_an_end_with_no_box_is_not_kept() {
    use crate::flow::place::pitch::place_pitched_capped;
    use crate::flow::place::ring::RingLoss;
    use crate::flow::place::Trace;
    let run = dot();
    let path = fold(88.75);
    let mut trace = Trace::default();
    let placed = place_pitched_capped(
        &run,
        &path,
        0.0,
        [NO_END; 2],
        crate::flow::MAX_PLACED_GLYPHS,
        Some(&mut trace),
    );
    let laid = inks(&run, &placed);
    let gaps: Vec<f64> = laid.windows(2).map(|pair| far_gap(&pair[0], &pair[1])).collect();
    assert!(
        gaps.iter().all(|gap| (gap - gaps[0]).abs() <= 1e-3),
        "precondition: every gap between two inks is the same: {gaps:?}"
    );
    let [from_start, from_end] = from_ends(&path, &laid);
    assert!(
        (from_end - from_start).abs() > 0.1,
        "precondition: the ends' inks lie {from_start} and {from_end} from them"
    );
    assert_eq!(
        trace.ring,
        Some(RingLoss::Uneven),
        "it says that it is uneven, its ends' inks {from_start} and {from_end} from them"
    );
}

/// How far the first of `laid` lies from the start of `path`, and the last
/// from its end, center to point.
fn from_ends(path: &[Curve], laid: &[Rect]) -> [f32; 2] {
    let (start, end) = (path[0].point(0.0), path[path.len() - 1].point(1.0));
    [
        laid[0].center().distance(start),
        laid[laid.len() - 1].center().distance(end),
    ]
}

#[test]
fn test_flow_pitched_says_of_every_lay_whether_its_gaps_are_the_same() {
    do_flow_pitched_says_of_every_lay_whether_its_gaps_are_the_same();
}

/// Whatever stopped its solve, a lay says that it is uneven where two of
/// its gaps are further apart than twice the hundredth of a point each is
/// held to (#358, review 6518108571), and does not where they are the same
/// and its two end inks lie as far from the path's ends. Read
/// between the placed ink boxes, over 240 paths: arches, esses, loops,
/// elbows and folds, 40 to 400 across. Some of either kind, so that neither
/// answer stands for all.
///
/// Control: a lay whose slack was solved taken for even with no gap of it
/// looked at, red ("the elbow 47.5 across says that it is uneven, its gaps
/// 0.027 apart").
pub fn do_flow_pitched_says_of_every_lay_whether_its_gaps_are_the_same() {
    use crate::flow::place::pitch::place_pitched_capped;
    use crate::flow::place::ring::RingLoss;
    use crate::flow::place::Trace;
    let run = dot();
    let cubic = |size: f32, [bx, by, cx, cy, dx, dy]: [f32; 6]| {
        let at = |x: f32, y: f32| Vec2::new(x, y) * size;
        vec![Curve::Cubic(Vec2::ZERO, at(bx, by), at(cx, cy), at(dx, dy))]
    };
    type Shape<'a> = &'a dyn Fn(f32) -> Vec<Curve>;
    let shapes: [(&str, Shape); 5] = [
        ("arch", &|size| cubic(size, [0.0, 0.3, 1.0, 0.3, 1.0, 0.0])),
        ("ess", &|size| cubic(size, [0.6, 0.0, 0.4, 0.5, 1.0, 0.5])),
        ("loop", &|size| cubic(size, [1.4, 0.9, -0.6, 0.9, 0.8, 0.0])),
        ("elbow", &|size| {
            let (corner, end) = (Vec2::new(0.6, 0.0) * size, Vec2::new(0.6, 0.4) * size);
            vec![Curve::Line(Vec2::ZERO, corner), Curve::Line(corner, end)]
        }),
        ("fold", &fold),
    ];
    let mut said = [0; 2];
    for (name, shape) in shapes {
        for i in 0..48_u8 {
            let size = 40.0 + 7.5 * f32::from(i);
            let path = shape(size);
            let mut trace = Trace::default();
            let placed = place_pitched_capped(
                &run,
                &path,
                0.0,
                [NO_END; 2],
                crate::flow::MAX_PLACED_GLYPHS,
                Some(&mut trace),
            );
            let (mut least, mut most) = (f64::INFINITY, f64::NEG_INFINITY);
            let laid = inks(&run, &placed);
            for pair in laid.windows(2) {
                let gap = far_gap(&pair[0], &pair[1]);
                (least, most) = (least.min(gap), most.max(gap));
            }
            let apart = most - least;
            let [from_start, from_end] = from_ends(&path, &laid);
            // The hundredth, and the canvas's float steps.
            if apart > 0.021 {
                assert_eq!(
                    trace.ring,
                    Some(RingLoss::Uneven),
                    "the {name} {size} across says that it is uneven, its gaps {apart} apart"
                );
            } else if apart < 1e-3 && (from_start - from_end).abs() < 1e-3 {
                assert_eq!(
                    trace.ring, None,
                    "the {name} {size} across says nothing, its gaps {apart} apart"
                );
            }
            said[usize::from(trace.ring.is_some())] += 1;
        }
    }
    assert!(
        said.iter().all(|&lays| lays >= 40),
        "precondition: lays that say nothing, and lays that say they are uneven: {said:?}"
    );
}

#[test]
fn test_flow_pitched_calls_no_long_line_uneven_for_its_rounding() {
    do_flow_pitched_calls_no_long_line_uneven_for_its_rounding();
}

/// A long line's lay is not called uneven for the rounding of its places
/// (#358): along 400 lines of 16,500 to 22,600, level and slanting, where a
/// float step is 2e-3 of a point, the last ink is set to two of them of
/// where its end gap puts it, or its hold, and that place is itself read to
/// two. Every gap between the placed ink boxes is the same to a hundredth,
/// and the placement says nothing. Half end at a box 20 off, whose gap the
/// slack makes; half at one 900 off, further than that gap, where the
/// path's hold sets the last ink.
///
/// Control: an end gap held to the two tolerances summed and then to two
/// float steps, in place of each to its two, red ("level, 16669.07 long, a
/// box 900 off").
pub fn do_flow_pitched_calls_no_long_line_uneven_for_its_rounding() {
    use crate::flow::place::pitch::place_pitched_capped;
    use crate::flow::place::Trace;
    let run = dot();
    for i in 0..400_u16 {
        let k = f32::from(i);
        let length = 16_500.0 + 15.37 * k;
        for (way, dir) in [("level", Vec2::X), ("slanting", Vec2::new(0.8, 0.6))] {
            for box_at in [20.0, 900.0] {
                let what = format!("{way}, {length} long, a box {box_at} off");
                let end = dir * length;
                let beyond = [Rect::new(end + Vec2::splat(box_at), Vec2::splat(4.0))];
                let held = PathEnd {
                    inks: &beyond,
                    stop: Some(0.5 * INK - 8.0),
                    hold: 6.0 + 0.0137 * (k % 100.0),
                    joined: false,
                };
                let mut trace = Trace::default();
                let placed = place_pitched_capped(
                    &run,
                    &Curve::Line(Vec2::ZERO, end),
                    450.0,
                    [NO_END, held],
                    crate::flow::MAX_PLACED_GLYPHS,
                    Some(&mut trace),
                );
                let laid = inks(&run, &placed);
                let gaps = laid.windows(2).map(|pair| far_gap(&pair[0], &pair[1]));
                let (least, most) = gaps.fold((f64::INFINITY, f64::NEG_INFINITY), |(least, most), gap| {
                    (least.min(gap), most.max(gap))
                });
                assert!(
                    laid.len() > 30 && most - least <= 1e-2,
                    "precondition: {what}: the gaps of {} inks are {least} to {most}",
                    laid.len()
                );
                assert_eq!(trace.ring, None, "{what}: it says nothing");
            }
        }
    }
}

#[test]
fn test_flow_pitched_lays_a_solved_count_before_an_uneven_one() {
    do_flow_pitched_lays_a_solved_count_before_an_uneven_one();
}

/// Of the two counts nearest, one no slack lays evenly gives way to the
/// other where that is laid evenly (#358, review 6518108571; every gap
/// the same comes first, D34): along a line 310.8 long and back, 102 inks
/// lie nearest their natural gaps, but one of them has no place at the
/// fold, and a gap was 4.5 points off. 101 lie there with every gap the
/// same, and it says nothing.
///
/// Control: the count nearest its natural gap laid whether or not its slack
/// is solved, red (102 inks).
pub fn do_flow_pitched_lays_a_solved_count_before_an_uneven_one() {
    use crate::flow::place::pitch::place_pitched_capped;
    use crate::flow::place::Trace;
    let run = dot();
    let to = Vec2::new(310.8, 0.0);
    let path = [Curve::Line(Vec2::ZERO, to), Curve::Line(to, Vec2::ZERO)];
    let mut trace = Trace::default();
    let placed = place_pitched_capped(
        &run,
        &path[..],
        0.0,
        [NO_END; 2],
        crate::flow::MAX_PLACED_GLYPHS,
        Some(&mut trace),
    );
    let laid = inks(&run, &placed);
    let gaps: Vec<f64> = laid.windows(2).map(|pair| far_gap(&pair[0], &pair[1])).collect();
    let least = gaps.iter().copied().fold(f64::INFINITY, f64::min);
    let most = gaps.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    assert_eq!(laid.len(), 101, "one ink fewer than lies nearest its natural gap");
    assert!(most - least <= 1e-3, "every gap the same: {least} to {most}");
    assert_eq!(trace.ring, None, "it says nothing");
}

#[test]
fn test_flow_pitched_keeps_an_uneven_count_where_the_other_is_less_even() {
    do_flow_pitched_keeps_an_uneven_count_where_the_other_is_less_even();
}

/// A count no slack lays evenly gives way to the other only where that
/// lies more evenly (#358, review 6518108571): along the `fold` at 92.5, the
/// 16 inks nearest their natural gaps lie with no gap further than 0.03 of
/// a point off, their last end's, and say so; the other count's last ink
/// lies where its end gap puts it, and one of its gaps is 2.65 off.
///
/// Control: the other count laid wherever its slack is solved, red ("the
/// gaps of 17 inks").
pub fn do_flow_pitched_keeps_an_uneven_count_where_the_other_is_less_even() {
    use crate::flow::place::pitch::place_pitched_capped;
    use crate::flow::place::ring::RingLoss;
    use crate::flow::place::Trace;
    let run = dot();
    let path = fold(92.5);
    let mut trace = Trace::default();
    let placed = place_pitched_capped(
        &run,
        &path,
        0.0,
        [NO_END; 2],
        crate::flow::MAX_PLACED_GLYPHS,
        Some(&mut trace),
    );
    let laid = inks(&run, &placed);
    let gaps: Vec<f64> = laid.windows(2).map(|pair| far_gap(&pair[0], &pair[1])).collect();
    let least = gaps.iter().copied().fold(f64::INFINITY, f64::min);
    let most = gaps.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    assert!(
        most - least <= 0.05,
        "the gaps of {} inks are {least} to {most}",
        laid.len()
    );
    assert_eq!(laid.len(), 16, "the count nearest its natural gap");
    assert_eq!(trace.ring, Some(RingLoss::Uneven), "it says that it is uneven");
}

#[test]
fn test_flow_pitched_sets_a_lone_ink_midway_whatever_its_gap() {
    do_flow_pitched_sets_a_lone_ink_midway_whatever_its_gap();
}

/// An ink whose pattern's gap dwarfs its path lies midway along it (#358):
/// both its end gaps are the same, cut back from the pattern's by the same
/// slack. Along a slant 360 long, at spacings from 10³ to 3 × 10³⁸ — past
/// half the largest `f32`, where two slacks' sum is none — the one dot is
/// set at the middle, to a hundredth of a point; and between two boxes, off
/// either end, as far from the one as from the other.
///
/// Counted from the natural gap, the slack is about as large as the gap,
/// and at 10¹⁰ its floats are a thousand points apart: no two of them lay
/// the ink a path's length apart. And 16 halvings of so wide a bracket left
/// the ink off its path by a 2¹⁵th of the gap, 306,000 round a box 300 by
/// 200 (at 282bccca). A gap wider than its path is counted from the
/// tightest one instead, so its slack is what is left of it.
///
/// Controls: every slack counted from the natural gap, red ("spaced 1e10:
/// the ink's gap to either box is the same: 209.2 and 213.9"). The bracket
/// halved where an equal share would leave a gap below none, in place of
/// the share its two misses say, red ("spaced 1e20": 208.6 and 214.6).
pub fn do_flow_pitched_sets_a_lone_ink_midway_whatever_its_gap() {
    let run = dot();
    let to = Vec2::new(0.6, 0.8) * 360.0;
    for spacing in [1e3_f32, 1e6, 1e10, 1e20, 3e38] {
        let placed = place_pitched(&run, &Curve::Line(Vec2::ZERO, to), spacing, [NO_END; 2]);
        let laid = inks(&run, &placed);
        assert_eq!(
            laid.len(),
            1,
            "spaced {spacing:e}: one ink on a path shorter than a gap"
        );
        let off = (laid[0].center() - to * 0.5).length();
        assert!(
            off <= 1e-2,
            "spaced {spacing:e}: the ink is {off} from the path's middle"
        );
        // A box off either end, neither in line with the path: the gaps to
        // them grow with the place by other than the path's length.
        let boxes = [
            Rect::new(Vec2::new(-60.0, -25.0), Vec2::splat(END_BOX)),
            Rect::new(to + Vec2::new(5.0, 40.0), Vec2::splat(END_BOX)),
        ];
        let (gaps, laid, _) = laid_between(
            &run,
            &[Curve::Line(Vec2::ZERO, to)],
            spacing,
            boxes,
            0.0,
            crate::flow::MAX_PLACED_GLYPHS,
        );
        assert_eq!(laid.len(), 1, "spaced {spacing:e}: one ink between the boxes");
        assert!(
            (gaps[0] - gaps[1]).abs() <= 1e-2,
            "spaced {spacing:e}: the ink's gap to either box is the same: {} and {}",
            gaps[0],
            gaps[1]
        );
    }
}

/// On a path whose floats cannot resolve the pattern's gaps, the solve of
/// a count's slack stops at the first round whose lay does not answer its
/// move (#333, `MOST_UNRESOLVED_UNANSWERED`): no ink moves with the slack
/// there. The dot at its own spacing along a cubic whose control point is
/// 10⁹ away, where the path's floats are some tens of points apart, at
/// the cap of 65,536. The fuzz finding this was found on
/// (`test_a_repeat_of_an_ornament_where_floats_cannot_resolve_its_gaps_stops_solving_them`)
/// lays such a pattern only where a host's face draws its emoji (#401);
/// this one is laid from no face.
///
/// Control: the solve without that stop (`unresolved && unanswered` in
/// `pitch::pitch`), red: it goes on past five such rounds.
///
/// Not a `do_*` body: it reads a test-only counter.
#[test]
fn test_flow_pitched_stops_at_a_round_the_lay_does_not_answer_where_floats_cannot_resolve_its_gaps() {
    use crate::flow::place::pitch::MOST_UNRESOLVED_UNANSWERED;
    let path = Curve::Cubic(
        Vec2::ZERO,
        Vec2::new(0.0, -1.0e9),
        Vec2::ZERO,
        Vec2::new(1000.0, 0.0),
    );
    MOST_UNRESOLVED_UNANSWERED.with(|most| most.set(0));
    let placed = place_pitched(&dot(), &path, 0.0, [NO_END; 2]);
    let unanswered = MOST_UNRESOLVED_UNANSWERED.with(std::cell::Cell::get);
    assert_eq!(
        placed.glyphs.len(),
        crate::flow::MAX_PLACED_GLYPHS,
        "precondition: the cap of the pattern is laid"
    );
    assert!(
        unanswered > 0,
        "precondition: a slack solve meets a round its lay does not answer"
    );
    assert_eq!(
        unanswered, 1,
        "the solve went on past a round its lay did not answer"
    );
}

/// Three of [`dot`] in a row: three inks, each its own gap of
/// [`GAP`] from the next round the pattern.
fn dots() -> ShapedRun {
    let mut run = synthetic(&[ADVANCE; 3], 12.0);
    for glyph in &mut run.glyphs {
        glyph.letter = false;
        glyph.ink = Some(Ink {
            min: Vec2::new(2.0, -3.0),
            max: Vec2::new(2.0 + INK, -3.0 + INK),
        });
    }
    run
}

/// The gap between two boxes, in `f64`: their corners' distance where
/// they are apart across both axes, the wider axis's where across one,
/// below 0 where they overlap. A gap past 1.8 × 10¹⁹ has no `f32` square.
fn far_gap(a: &Rect, b: &Rect) -> f64 {
    let apart = (b.origin - a.max()).max(a.origin - b.max()).as_dvec2();
    if apart.x > 0.0 && apart.y > 0.0 {
        apart.length()
    } else {
        apart.max_element()
    }
}

/// The side of the box at each end of the far lays below.
const END_BOX: f32 = 20.0;

/// A pattern laid between two boxes far off its path's ends, each end's
/// ink free to be centered `back` off the path to keep its gap: the gap of
/// every two neighbors from the first box to the last, in `f64`, and the
/// inks' boxes. The path itself is no longer than placement lays
/// ([`MAX_PATH_LENGTH`](crate::flow::MAX_PATH_LENGTH)) — past that
/// nothing is laid (#363) — and what reaches past the root of the largest
/// `f32` is the lay, back to the boxes its ends are measured to.
fn laid_between(
    run: &ShapedRun,
    path: &[Curve],
    spacing: f32,
    boxes: [Rect; 2],
    back: f32,
    cap: usize,
) -> (Vec<f64>, Vec<Rect>, PlacedRun) {
    use crate::flow::place::pitch::place_pitched_capped;
    let polygon: f64 = path
        .iter()
        .map(|curve| match *curve {
            Curve::Line(a, b) => vec![a, b],
            Curve::Quadratic(a, b, c) => vec![a, b, c],
            Curve::Cubic(a, b, c, d) => vec![a, b, c, d],
        })
        .flat_map(|points| {
            points
                .windows(2)
                .map(|leg| (leg[1].as_dvec2() - leg[0].as_dvec2()).length())
                .collect::<Vec<_>>()
        })
        .sum();
    assert!(
        polygon <= f64::from(crate::flow::MAX_PATH_LENGTH),
        "precondition: the path, {polygon} at the most, is no longer than placement lays"
    );
    let (first, last) = ([boxes[0]], [boxes[1]]);
    let ends = [
        PathEnd {
            inks: &first,
            stop: Some(-back),
            hold: 0.0,
            joined: false,
        },
        PathEnd {
            inks: &last,
            stop: Some(-back),
            hold: 0.0,
            joined: false,
        },
    ];
    let placed = place_pitched_capped(run, path, spacing, ends, cap, None);
    let laid = inks(run, &placed);
    let stops: Vec<Rect> = std::iter::once(boxes[0])
        .chain(laid.iter().copied())
        .chain(std::iter::once(boxes[1]))
        .collect();
    let gaps = stops.windows(2).map(|pair| far_gap(&pair[0], &pair[1])).collect();
    (gaps, laid, placed)
}

/// Every one of `gaps` is their mean, to `within` of it, and the mean is
/// past `spacing`: the pattern's gap and its slack.
fn assert_even(what: &str, gaps: &[f64], spacing: f32, within: f64) {
    let mean = gaps.iter().sum::<f64>() / gaps.len() as f64;
    assert!(
        mean > f64::from(spacing),
        "precondition: {what}: the gaps, {mean} on average, are the pattern's and its slack"
    );
    for (k, gap) in gaps.iter().enumerate() {
        assert!(
            (gap - mean).abs() <= within * mean,
            "{what}: gap {k} of {} is {gap}, the mean {mean}",
            gaps.len()
        );
    }
}

#[test]
fn test_flow_pitched_lays_a_gap_past_the_root_of_the_largest_f32_evenly() {
    do_flow_pitched_lays_a_gap_past_the_root_of_the_largest_f32_evenly();
}

/// A gap past the root of the largest `f32` is laid as evenly as any
/// other (the case CI's fuzz run on #360 comes down to, beside
/// `test_flow_structured_every_face_finding_a_directional_ring_whose_gap_is_past_the_root_of_the_largest_f32`).
/// Along a slant — where two inks are apart across both axes, and their
/// gap is the distance between their corners — 10¹⁸ long, between two
/// boxes 1.56 × 10²⁰ off its ends that its end inks may reach back to, a
/// pattern spaced 3 × 10¹⁹ fits ten gaps at 3 × 10²⁰ and eleven at
/// 3.3 × 10²⁰ in the 3.13 × 10²⁰ between the boxes; ten needs the smaller
/// change, so nine inks are laid, every gap from box to box the same. The
/// inks' own 2 and their natural gap of 4 are below the float steps
/// there.
///
/// The gap's square was taken in `f32`, where it is infinite, and the lay
/// then set every ink at one place. (Until #363 the slant itself was
/// 3.12 × 10²⁰ long, with no ends: a path that long is not laid now, and
/// a gap past the root is reached where the pattern lies back to boxes
/// that far off, or between two ends at a spacing past it —
/// `test_flow_pitched_centers_an_ink_between_two_ends_at_a_gap_past_the_root_of_the_largest_f32`.)
///
/// Control: with the square taken in `f32` alone, red ("9 inks from box
/// to box", 2 laid).
pub fn do_flow_pitched_lays_a_gap_past_the_root_of_the_largest_f32_evenly() {
    let run = dot();
    let (length, off, spacing) = (1e18_f32, 1.56e20_f32, 3e19_f32);
    let dir = Vec2::new(0.6, 0.8);
    let to = dir * length;
    assert!(
        ((GAP + spacing) * (GAP + spacing)).is_infinite(),
        "precondition: the pattern's gap has no `f32` square"
    );
    let boxes = [
        Rect::new(-dir * off - Vec2::splat(END_BOX), Vec2::splat(END_BOX)),
        Rect::new(to + dir * off, Vec2::splat(END_BOX)),
    ];
    let (gaps, laid, placed) = laid_between(
        &run,
        &[Curve::Line(Vec2::ZERO, to)],
        spacing,
        boxes,
        2e20,
        crate::flow::MAX_PLACED_GLYPHS,
    );
    assert_eq!(laid.len(), 9, "9 inks from box to box");
    assert!(!placed.truncated, "the lay holds its nine whole");
    assert_even("along the slant", &gaps, spacing, 1e-5);
}

#[test]
fn test_flow_pitched_centers_an_ink_between_two_ends_at_a_gap_past_the_root_of_the_largest_f32() {
    do_flow_pitched_centers_an_ink_between_two_ends_at_a_gap_past_the_root_of_the_largest_f32();
}

/// A spacing past the root of the largest `f32` on a path placement lays
/// (#363, ruling B42.1 §4): the path holds one ink, and it is set midway
/// between its ends' boxes. Along a slant 4 × 10¹⁸ long, a box 40 off
/// each end, one dot or three spaced 3 × 10¹⁹: one ink, its gap to either
/// box the same, to a hundred-thousandth.
///
/// An end's gap is measured to its boxes (`gap_between`), across both axes
/// their corners' distance, and the solve that sets the ink tries it a
/// whole gap along first: 3 × 10¹⁹ from the box, a distance with no `f32`
/// square. Measured in `f32` alone that try reads infinite and the solve
/// has nothing to step by.
///
/// Control: with `gap_between` measuring in `f32` alone, red ("the ink's
/// gap to either end", 39.6 against 4 × 10¹⁸: it is left at the start).
pub fn do_flow_pitched_centers_an_ink_between_two_ends_at_a_gap_past_the_root_of_the_largest_f32() {
    let (length, spacing) = (4e18_f32, 3e19_f32);
    let dir = Vec2::new(0.6, 0.8);
    let to = dir * length;
    assert!(
        (spacing * spacing).is_infinite() && spacing > length,
        "precondition: the spacing has no `f32` square, and the path is shorter than one gap"
    );
    let boxes = [
        Rect::new(-dir * 40.0 - Vec2::splat(END_BOX), Vec2::splat(END_BOX)),
        Rect::new(to + dir * 40.0, Vec2::splat(END_BOX)),
    ];
    for (what, run) in [("one dot", dot()), ("three dots", dots())] {
        let (gaps, laid, placed) = laid_between(
            &run,
            &[Curve::Line(Vec2::ZERO, to)],
            spacing,
            boxes,
            0.0,
            crate::flow::MAX_PLACED_GLYPHS,
        );
        assert_eq!(laid.len(), 1, "{what}: one ink on a path shorter than a gap");
        assert!(!placed.truncated, "{what}: the lay is whole");
        assert!(
            (gaps[0] - gaps[1]).abs() <= 1e-5 * f64::from(length) && gaps[0] > 0.25 * f64::from(length),
            "{what}: the ink's gap to either end is the same: {} and {}",
            gaps[0],
            gaps[1]
        );
    }
}

#[test]
fn test_flow_pitched_lays_gaps_that_sum_past_the_largest_f32_by_their_mean() {
    do_flow_pitched_lays_gaps_that_sum_past_the_largest_f32_by_their_mean();
}

/// A pattern whose gaps sum past the largest `f32` is laid by their mean
/// all the same (found beside CI's fuzz finding on #360). Three inks
/// spaced 1.2 × 10³⁸, along a line 10¹⁸ long between two boxes
/// 1.5 × 10³⁸ off its ends that its end inks may reach back to: in the
/// 3 × 10³⁸ between the boxes two gaps and an ink take 2.4 × 10³⁸ and
/// three gaps and two inks 3.6 × 10³⁸; three need the smaller change, so
/// two inks are laid, at the thirds from box to box. And the pattern's
/// own gap, which the paths leaving a node's side are fanned by
/// (`pattern_gap`), is that mean.
///
/// The mean was the gaps' `f32` sum over their count, and the sum of
/// three such gaps is infinite: an end gap of infinity fits no ink.
/// (Until #363 the line itself was 3 × 10³⁸ long, with no ends: a path
/// that long is not laid now.)
///
/// Controls: with the mean taken from the `f32` sum alone, red ("2 inks
/// at the thirds from box to box", 4 laid); with `pattern_gap` alone
/// taking it so, red ("the pattern's own gap", infinite).
pub fn do_flow_pitched_lays_gaps_that_sum_past_the_largest_f32_by_their_mean() {
    use crate::flow::pattern_gap;
    let run = dots();
    let (length, off, spacing) = (1e18_f32, 1.5e38_f32, 1.2e38_f32);
    let gap = GAP + spacing;
    assert!(
        gap.is_finite() && (3.0 * gap).is_infinite() && 2.0 * gap < 2.0 * off,
        "precondition: each gap is finite, the three sum past the largest `f32`, and two fit between \
         the boxes"
    );
    let path = Curve::Line(Vec2::new(-0.5 * length, 0.0), Vec2::new(0.5 * length, 0.0));
    let boxes = [
        Rect::new(Vec2::new(-off - END_BOX, -0.5 * END_BOX), Vec2::splat(END_BOX)),
        Rect::new(Vec2::new(off, -0.5 * END_BOX), Vec2::splat(END_BOX)),
    ];
    let (gaps, laid, placed) = laid_between(
        &run,
        &[path],
        spacing,
        boxes,
        2e38,
        crate::flow::MAX_PLACED_GLYPHS,
    );
    assert_eq!(laid.len(), 2, "2 inks at the thirds from box to box");
    assert!(!placed.truncated, "the lay holds its two whole");
    for (k, ink) in laid.iter().enumerate() {
        let third = -off + 2.0 * off / 3.0 * (k + 1) as f32;
        let center = ink.center();
        assert!(
            (center.x - third).abs() <= 1e-5 * off && center.y.abs() <= 12.0,
            "ink {k} sits at a third of the way from box to box, on the line: {center} against {third}"
        );
    }
    assert_even("along the line", &gaps, 0.5 * spacing, 1e-5);
    assert_eq!(
        pattern_gap(&run, spacing),
        Some((gap, Vec2::splat(INK))),
        "the pattern's own gap is the mean of its three, and its size its ink's"
    );
}

#[test]
fn test_flow_pitched_lays_a_gap_past_the_root_of_the_largest_f32_evenly_where_the_path_bends() {
    do_flow_pitched_lays_a_gap_past_the_root_of_the_largest_f32_evenly_where_the_path_bends();
}

/// Where the path bends, an ink is set from the one before it by the gap
/// between their boxes as measured on the path (`gap_between`), and that
/// gap, across both axes, is their corners' distance: the same square as
/// the slant's above, one function up (review 5911092160). A pattern
/// spaced 3 × 10¹⁹ is laid back to two boxes 1.5 × 10²⁰ off the ends of a
/// cubic 10¹⁸ across, and of two lines that meet at a right angle, half
/// that each: nine inks either way, no two at one point, and every gap
/// from box to box within a thousandth of their mean — the two across
/// the path's bend with the rest.
///
/// Measured in `f32` alone the gap is infinite wherever two inks are
/// apart across both axes, and the ink past the bend was set where no
/// gap put it. (Until #363 the cubic was 10²⁵ across and the pattern held
/// to a cap along it: a path that long is not laid now.)
///
/// Control: with `gap_between` measuring in `f32` alone, red on both ("9
/// inks, each at a point of its own": 14 along the cubic, and its cap at
/// 6 points along the two lines).
pub fn do_flow_pitched_lays_a_gap_past_the_root_of_the_largest_f32_evenly_where_the_path_bends() {
    let run = dot();
    let (across, off, spacing, cap) = (1e18_f32, 1.5e20_f32, 3e19_f32, 154);
    assert!(
        ((GAP + spacing) * (GAP + spacing)).is_infinite(),
        "precondition: the pattern's gap has no `f32` square"
    );
    let end_box = Vec2::splat(END_BOX);
    // The cubic leaves straight down and arrives straight down.
    let cubic = [Curve::Cubic(
        Vec2::ZERO,
        Vec2::new(0.0, 0.6 * across),
        Vec2::new(across, -0.3 * across),
        Vec2::new(across, 0.3 * across),
    )];
    let cubic_ends = [
        Rect::new(Vec2::new(0.0, -off) - end_box, end_box),
        Rect::new(Vec2::new(across, 0.3 * across + off), end_box),
    ];
    let turn = Vec2::new(0.5 * across, 0.0);
    let corner = [
        Curve::Line(Vec2::ZERO, turn),
        Curve::Line(turn, Vec2::new(0.5 * across, 0.5 * across)),
    ];
    let corner_ends = [
        Rect::new(Vec2::new(-off, 0.0) - end_box, end_box),
        Rect::new(Vec2::new(0.5 * across, 0.5 * across + off), end_box),
    ];
    for (what, path, boxes) in [
        ("the cubic", &cubic[..], cubic_ends),
        ("the two lines", &corner[..], corner_ends),
    ] {
        let (gaps, laid, placed) = laid_between(&run, path, spacing, boxes, 2e20, cap);
        let mut places: Vec<(u32, u32)> = laid
            .iter()
            .map(|b| (b.center().x.to_bits(), b.center().y.to_bits()))
            .collect();
        places.sort_unstable();
        places.dedup();
        assert_eq!(
            (laid.len(), places.len()),
            (9, 9),
            "along {what}: 9 inks, each at a point of its own"
        );
        assert!(!placed.truncated, "along {what}: the lay holds its nine whole");
        let bent = laid
            .windows(2)
            .filter(|pair| {
                let apart = pair[1].origin - pair[0].max();
                apart.x > 0.0 && apart.y > 0.0
            })
            .count();
        assert!(
            bent >= 1,
            "precondition: along {what} two neighbors lie apart across both axes, across its bend"
        );
        assert_even(&format!("along {what}"), &gaps, spacing, 1e-3);
    }
}

#[test]
fn test_flow_pitched_gaps_an_ink_wider_than_the_root_of_the_largest_f32() {
    do_flow_pitched_gaps_an_ink_wider_than_the_root_of_the_largest_f32();
}

/// The corners' distance takes the inks' own size squared as well as the
/// gap's, and an ink past 1.3 × 10¹⁹ across has no `f32` square either
/// (review 5911092160). No document makes such an ink — a glyph's is a
/// few times its font size — so this holds the arithmetic on a fixture:
/// one ink 4 × 10¹⁹ wide and 2 tall, 6 × 10¹⁹ from the next in a row,
/// 5 × 10¹⁹ of it their spacing, laid back to two
/// boxes 3 × 10²⁰ off the ends of a slant 10¹⁸ long. Its inks are apart
/// across both axes, and every gap from box to box is one gap, to a
/// thousandth.
///
/// With the inks' size squared in `f32`, infinite, the square root was of
/// nothing and each ink was set its own reach along the slant from the
/// last, 2.4 × 10¹⁹ on: overlapping it. (Until #363 the slant itself was
/// 6 × 10²⁰ long: a path that long is not laid now.)
///
/// Control: with the inks' size squared in `f32`, red ("two neighbors
/// apart across both axes").
pub fn do_flow_pitched_gaps_an_ink_wider_than_the_root_of_the_largest_f32() {
    let (wide, spacing, length, off) = (4e19_f32, 5e19_f32, 1e18_f32, 3e20_f32);
    let mut run = synthetic(&[1.25 * wide], 12.0);
    let glyph = &mut run.glyphs[0];
    glyph.letter = false;
    glyph.ink = Some(Ink {
        min: Vec2::new(0.0, -3.0),
        max: Vec2::new(wide, -3.0 + INK),
    });
    assert!(
        (wide * wide).is_infinite() && (spacing * spacing).is_infinite(),
        "precondition: neither the ink's width nor its gap has an `f32` square"
    );
    let dir = Vec2::new(0.6, 0.8);
    let to = dir * length;
    let boxes = [
        Rect::new(-dir * off - Vec2::splat(END_BOX), Vec2::splat(END_BOX)),
        Rect::new(to + dir * off, Vec2::splat(END_BOX)),
    ];
    let (gaps, laid, _) = laid_between(
        &run,
        &[Curve::Line(Vec2::ZERO, to)],
        spacing,
        boxes,
        4e20,
        crate::flow::MAX_PLACED_GLYPHS,
    );
    assert!(
        laid.len() >= 3,
        "precondition: three inks or more are laid from box to box ({})",
        laid.len()
    );
    for pair in laid.windows(2) {
        let apart = pair[1].origin - pair[0].max();
        assert!(
            apart.x > 0.0 && apart.y > 0.0,
            "two neighbors apart across both axes: {:?} and {:?}",
            pair[0],
            pair[1]
        );
    }
    assert_even("along the slant", &gaps, spacing, 1e-3);
}

#[test]
fn test_flow_pitched_leaves_no_end_gap_below_none() {
    do_flow_pitched_leaves_no_end_gap_below_none();
}

/// The least slack a lay is solved to leaves no gap below 0, and an end's
/// gap is one of them: the mean of the pattern's gaps, which as `f32`
/// reckons it — their sum over their count — can read a float under the
/// least of them, where they are equal (review 5911092160 took the mean
/// for dead there; in exact arithmetic it would be). Three inks whose
/// gaps are each 748.39197: their sum rounds down, and the mean reads
/// 748.3919, a float under. Along a path a 32,768th shorter than one ink,
/// with ends an ink may reach back past, none is laid: a path too short
/// for an ink holds none at no gap at all.
///
/// With the least slack set by the least gap between two inks alone, each
/// end's gap may be a float under 0, a 16,384th here, and the ink is laid
/// over both of the path's ends.
///
/// Control: with the least slack the least of the gaps between inks, the
/// mean left out, red (an ink laid).
pub fn do_flow_pitched_leaves_no_end_gap_below_none() {
    use crate::flow::pattern_gap;
    let run = dots();
    let spacing = 744.391_97_f32;
    let gap = GAP + spacing;
    let (mean, _) = pattern_gap(&run, spacing).expect("the pattern has ink");
    assert!(
        mean.to_bits() + 1 == gap.to_bits(),
        "precondition: the mean of three gaps of {gap} reads {mean}, a float under them"
    );
    let short = INK - 2f32.powi(-15);
    assert!(
        short < INK && INK - short < gap - mean,
        "precondition: the path is shorter than an ink, by less than the mean reads under the gap"
    );
    let back = PathEnd {
        inks: &[],
        stop: Some(f32::NEG_INFINITY),
        hold: 0.0,
        joined: false,
    };
    let placed = place_pitched(
        &run,
        &Curve::Line(Vec2::ZERO, Vec2::new(short, 0.0)),
        spacing,
        [back; 2],
    );
    assert!(
        placed.glyphs.is_empty(),
        "an ink laid along a path shorter than it: {:?}",
        placed.glyphs.iter().map(|g| g.pos).collect::<Vec<_>>()
    );
}

#[test]
fn test_flow_pitched_reaches_its_gaps_where_a_path_folds() {
    do_flow_pitched_reaches_its_gaps_where_a_path_folds();
}

/// A gap between two inks is reached where the path folds back on itself
/// (#410), or the lay says that it is uneven: along 400 paths of three legs
/// 20 to 200 long, each running back within 46° of the way the one before
/// it came, straight or bent, dots with a gap of `GAP`. Read between the
/// placed ink boxes, no lay is further than half a point off the gap most
/// of it keeps without saying so, and none by more than its gap and its
/// ink; and no more than 80 are off by so much at all, 73 as this is
/// written: those whose last ink no slack lays at the path's end.
///
/// Control: no place searched for, only refined (`SEARCH_PAST` 1e9), red:
/// 270 are, one by 45 points.
pub fn do_flow_pitched_reaches_its_gaps_where_a_path_folds() {
    use crate::flow::place::pitch::place_pitched_capped;
    use crate::flow::place::ring::RingLoss;
    use crate::flow::place::Trace;
    let run = dot();
    let mut seed = 410_u32;
    let mut next = |least: f32, most: f32| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        least + (most - least) * (seed >> 8) as f32 / (1 << 24) as f32
    };
    let mut far = 0;
    for i in 0..400_u32 {
        let (mut at, mut way) = (Vec2::ZERO, next(0.0, std::f32::consts::TAU));
        let path: Vec<Curve> = (0..3)
            .map(|_| {
                let (from, to) = (at, at + Vec2::from_angle(way) * next(20.0, 200.0));
                way += std::f32::consts::PI + next(-0.8, 0.8);
                at = to;
                if i % 2 == 0 {
                    return Curve::Line(from, to);
                }
                let side = (to - from).perp() * next(-0.3, 0.3);
                Curve::Cubic(from, from.lerp(to, 0.3) + side, from.lerp(to, 0.7) + side, to)
            })
            .collect();
        let mut trace = Trace::default();
        let cap = crate::flow::MAX_PLACED_GLYPHS;
        let placed = place_pitched_capped(&run, &path, 0.0, [NO_END; 2], cap, Some(&mut trace));
        let laid = inks(&run, &placed);
        let mut gaps: Vec<f64> = laid.windows(2).map(|p| far_gap(&p[0], &p[1])).collect();
        assert!(gaps.len() > 5, "precondition: path {i} holds {} gaps", gaps.len());
        gaps.sort_by(f64::total_cmp);
        let own = gaps[gaps.len() / 2];
        let off = (own - gaps[0]).max(gaps[gaps.len() - 1] - own);
        if off > 0.5 {
            far += 1;
            assert_eq!(
                trace.ring,
                Some(RingLoss::Uneven),
                "path {i}: a gap {off} off, in silence"
            );
        }
        assert!(
            off <= f64::from(ADVANCE),
            "path {i}: a gap {off} off the {own} between most"
        );
    }
    assert!(
        (1..=80).contains(&far),
        "{far} of 400 lays have a gap half a point off: 73"
    );
}

/// A lay that passes a loop tighter than its gap says that it is uneven,
/// though its gaps are the same (#410): dots with a gap of `GAP` and 10
/// along 60 paths of a line, a loop back to where it ends, 42 to 66 long,
/// and a line on. How much path a lay leaves bare is its length less what
/// its inks and gaps take: 24 lays keep one gap and leave their whole loop
/// bare, more than two strides. A path that turns once, by whatever angle up
/// to straight back on itself, is no such path: of 724 of them, every lay
/// with one gap, the ends' too, says nothing.
///
/// Controls: a gap let run any way along the path (`MOST_STRIDES` 1e9), red
/// ("loop 0"); let run two strides, red ("a turn of 131").
#[test]
fn test_flow_pitched_says_where_it_passes_a_loop() {
    use crate::flow::place::pitch::place_pitched_capped;
    use crate::flow::place::ring::RingLoss;
    use crate::flow::place::Trace;
    let run = dot();
    // How many inks a lay has, their gap, whether they all keep it, how far
    // the first and the last are from the path's ends, and what it says.
    let lay = |path: &[Curve]| {
        let mut trace = Trace::default();
        let cap = crate::flow::MAX_PLACED_GLYPHS;
        let placed = place_pitched_capped(&run, path, 10.0, [NO_END; 2], cap, Some(&mut trace));
        let laid = inks(&run, &placed);
        let gaps: Vec<f64> = laid.windows(2).map(|p| far_gap(&p[0], &p[1])).collect();
        assert!(gaps.len() > 4, "precondition: {} gaps", gaps.len());
        let even = gaps.iter().all(|gap| (gap - gaps[0]).abs() < 0.01);
        (laid.len(), gaps[0], even, from_ends(path, &laid), trace.ring)
    };
    let mut passed = 0;
    for i in 0..60_u8 {
        let (before, wide) = (60.0 + 1.7 * f32::from(i), 30.0 + 0.3 * f32::from(i));
        let at = Vec2::new(before, 0.0);
        let (out, back) = (Vec2::new(0.8, 0.6) * wide, Vec2::new(-0.8, 0.6) * wide);
        let on = |k: u16| {
            let (t, u) = (f32::from(k) / 256.0, 1.0 - f32::from(k) / 256.0);
            out * 3.0 * u * u * t + back * 3.0 * u * t * t
        };
        let round: f32 = (0..256).map(|k| on(k).distance(on(k + 1))).sum();
        let (count, gap, even, _, said) = lay(&[
            Curve::Line(Vec2::ZERO, at),
            Curve::Cubic(at, at + out, at + back, at),
            Curve::Line(at, at + Vec2::new(100.0, 0.0)),
        ]);
        // As level as the lines are, a stride is a gap and an ink; each end
        // has a gap and half an ink.
        let stride = gap + f64::from(INK);
        let bare = f64::from(before + round + 100.0) - (count as f64) * stride - gap;
        if even && bare > 2.0 * stride {
            passed += 1;
            assert_eq!(said, Some(RingLoss::Uneven), "loop {i}: {bare} of path left bare");
        }
    }
    assert!(
        passed >= 20,
        "precondition: {passed} of 60 lays pass their loop: 24"
    );
    let mut turned = 0;
    for turn in 0..=180_u8 {
        for k in 0..4_u8 {
            let at = Vec2::new(70.0 + 3.3 * f32::from(k), 0.0);
            let on = Vec2::from_angle(f32::from(turn).to_radians()) * 90.0;
            let (.., even, ends, said) = lay(&[Curve::Line(Vec2::ZERO, at), Curve::Line(at, at + on)]);
            if even && (ends[0] - ends[1]).abs() < 1e-3 {
                turned += 1;
                assert_eq!(said, None, "a turn of {turn} at {}", at.x);
            }
        }
    }
    assert!(
        turned >= 400,
        "precondition: {turned} of 724 turns laid with one gap"
    );
}

/// What is left of a path past a place along it is the same path: it starts
/// there, goes through the same points and keeps its end, whatever it is
/// made of; past a place before it, it runs on straight before its start;
/// past its end nothing is left.
///
/// Controls: a cubic cut in the middle of its first half (`Curve::from`),
/// and the place read along the curve it lies in as its parameter (`past`).
#[test]
fn test_flow_what_is_left_of_a_path_is_the_same_path() {
    do_flow_what_is_left_of_a_path_is_the_same_path();
}

/// Benchmarkable body of [`test_flow_what_is_left_of_a_path_is_the_same_path`].
pub fn do_flow_what_is_left_of_a_path_is_the_same_path() {
    let at = |x, y| Vec2::new(x, y);
    let curves = [
        Curve::Line(at(0.0, 0.0), at(0.0, 40.0)),
        Curve::Quadratic(at(0.0, 40.0), at(0.0, 90.0), at(60.0, 90.0)),
        Curve::Cubic(at(60.0, 90.0), at(140.0, 90.0), at(90.0, 150.0), at(160.0, 200.0)),
    ];
    let points = |curves: &[Curve]| -> Vec<Vec2> {
        let along = |c: &Curve| {
            (0..=400_u16)
                .map(|k| c.point(f32::from(k) / 400.0))
                .collect::<Vec<_>>()
        };
        curves.iter().flat_map(along).collect()
    };
    let length = |points: &[Vec2]| points.windows(2).map(|w| w[0].distance(w[1])).sum::<f32>();
    let whole = points(&curves);
    let long = length(&whole);
    for cut in [0.0, 13.0, 40.0, 75.0, 130.0, 200.0, 250.0] {
        let (before, left) = past(&curves, cut, 2.0);
        let left_points = points(&left);
        assert_eq!(before, Some(curves.len() - left.len()), "{cut}");
        assert!(
            (length(&left_points) - (long - cut)).abs() < 0.1,
            "{cut} of {long}: {} left",
            length(&left_points)
        );
        for p in &left_points {
            let off = whole.iter().map(|q| p.distance(*q)).fold(f32::INFINITY, f32::min);
            assert!(off < 0.5, "{cut}: {p} is {off} off the path");
        }
    }
    let (before, left) = past(&curves, -7.0, 2.0);
    assert_eq!((before, left.len()), (None, curves.len() + 1));
    close(left[0].point(0.0).y, -7.0, 1e-3, "a start 7 before it");
    assert_eq!(left[1..], curves);
    assert!(past(&curves, long + 1.0, 2.0).1.is_empty());
}

/// Two caps on a straight line stand each its gap from its end's box where
/// there is room, share what there is where there is less, and are centered
/// on the line's ends where they do not fit along it; one alone never goes
/// past the middle.
///
/// Controls: two caps that do not share (`most`), one let past the middle.
#[test]
fn test_flow_caps_share_a_line_too_short_for_both() {
    do_flow_caps_share_a_line_too_short_for_both();
}

/// Benchmarkable body of [`test_flow_caps_share_a_line_too_short_for_both`].
pub fn do_flow_caps_share_a_line_too_short_for_both() {
    let boxes = |long: f32| {
        [
            [Rect::new(Vec2::new(-10.0, -10.0), Vec2::new(10.0, 20.0))],
            [Rect::new(Vec2::new(long, -10.0), Vec2::new(10.0, 20.0))],
        ]
    };
    let centers = |long: f32, have: [bool; 2]| {
        let inks = boxes(long);
        let caps = [0, 1].map(|at| {
            have[at].then(|| CapLay {
                size: Vec2::new(6.0, 4.0),
                end: PathEnd {
                    inks: &inks[at],
                    stop: None,
                    hold: 0.0,
                    joined: false,
                },
                gap: 5.0,
                beat: 0.0,
            })
        });
        let path = [Curve::Line(Vec2::ZERO, Vec2::new(long, 0.0))];
        place_caps(&path, 2.0, caps).map(|cap| cap.map(|cap| cap.ink.center().x))
    };
    for (long, have, want) in [
        (100.0, [true, true], [Some(8.0), Some(92.0)]),
        (100.0, [false, true], [None, Some(92.0)]),
        (18.0, [true, true], [Some(5.0), Some(13.0)]),
        (10.0, [true, true], [Some(0.0), Some(10.0)]),
        (10.0, [true, false], [Some(5.0), None]),
    ] {
        for (got, want) in centers(long, have).into_iter().zip(want) {
            assert_eq!(got.is_some(), want.is_some(), "{long} {have:?}");
            if let Some((got, want)) = got.zip(want) {
                close(got, want, 0.02, &format!("{long} {have:?}"));
            }
        }
    }
}
