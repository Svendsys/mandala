// SPDX-License-Identifier: MPL-2.0

//! The `GlyphRun` element: its construction, its bounds, and the
//! glyph mutations that change it (`RunSet`, `RunOrigin`, `RunOpacity`,
//! `RunOverrides`). What a run does among the other element types
//! (interpolation, predicates, hit-testing, journals, the wire) is in
//! `glyph_layer_tests`.
//!
//! Runs are built from **synthetic** shapes — advances, positions and
//! spans the test chooses — so expected bounds are literals worked by
//! hand and no test shapes text through the font system it would
//! otherwise be checking against (TEST_CONVENTIONS §T13, shape 6). The
//! one exception is a run's own colors, which are what shaping records
//! of each span's color: that test shapes for real, and its expected
//! colors are the literals its spans are given.
//!
//! Follows the `do_*()` / `test_*()` split (§T2.2); the tests that
//! drive a `debug_assert!` are plain `#[test]`s, a panic being the
//! subject (baumhard CONVENTIONS §B8).

use std::ops::Range;
use std::sync::Arc;

use glam::Vec2;

use crate::document::values::{Rgba, ZoomWindow};
use crate::engine::element::TreeElement;
use crate::engine::mutation::Mutation;
use crate::flow::tests::support::synthetic;
use crate::flow::{PlacedGlyph, PlacedRun, ShapedBox, FILLER_SPAN};
use crate::font::{Buffer, Metrics};
use crate::gfx_structs::element::GfxElement;
use crate::gfx_structs::mutator::GfxMutation;
use crate::gfx_structs::run::{GlyphOverrides, GlyphRunData, RunError, RunOverrideOp, RunShape};

/// A path shape: a synthetic run with these `advances` and
/// `line_height`, placed as `placed` says: `(glyph index, top-left)`.
/// The glyph index is into the run's glyphs, so `placed` can reuse one,
/// as `Repeat` does.
pub fn path_shape(advances: &[f32], line_height: f32, placed: &[(u32, Vec2)]) -> RunShape {
    RunShape::Path {
        run: Arc::new(synthetic(advances, line_height)),
        placed: Arc::new(PlacedRun {
            glyphs: placed
                .iter()
                .map(|&(glyph, pos)| PlacedGlyph { glyph, pos })
                .collect(),
            truncated: false,
            pushed: 0.0,
            beads: Vec2::ZERO,
        }),
    }
}

/// A box shape of `size` with `glyphs` laid-out glyphs, all in span 0.
pub fn box_shape(size: Vec2, glyphs: usize) -> RunShape {
    RunShape::Box(Arc::new(ShapedBox {
        buffer: Arc::new(Buffer::new_empty(Metrics::new(10.0, 12.0))),
        size,
        glyph_spans: (0..glyphs).map(|i| (0, i..i + 1)).collect(),
        last_pass: false,
    }))
}

/// The four-glyph path shape most tests use. Glyph boxes are `advance ×
/// 20` at their top-left:
///
/// ```text
/// g0  advance 10  at (100, 50)   x 100..110  y 50..70
/// g1  advance 12  at (110, 50)   x 110..122  y 50..70
/// g2  advance  0  at (110, 50)   a mark on g1: no width
/// g3  advance  8  at (122, 70)   x 122..130  y 70..90
/// ```
///
/// Their union is `(100, 50)` to `(130, 90)`: top-left `(100, 50)`, size
/// `(30, 40)`.
pub fn four_glyph_shape() -> RunShape {
    path_shape(
        &[10.0, 12.0, 0.0, 8.0],
        20.0,
        &[
            (0, Vec2::new(100.0, 50.0)),
            (1, Vec2::new(110.0, 50.0)),
            (2, Vec2::new(110.0, 50.0)),
            (3, Vec2::new(122.0, 70.0)),
        ],
    )
}

/// A run of `shape` at `origin`, opaque, with no overrides and no zoom
/// window.
pub fn run_of(shape: RunShape, origin: Vec2) -> GlyphRunData {
    GlyphRunData::new(shape, origin, GlyphOverrides::none(), 1.0, None).unwrap()
}

/// A `GlyphRun` element (channel 0, id 5) holding the four-glyph shape
/// at the origin.
pub fn four_glyph_element() -> GfxElement {
    GfxElement::new_run(run_of(four_glyph_shape(), Vec2::ZERO), 0, 5)
}

/// Apply `mutation` to `element` the way the walker does.
pub fn apply(element: &mut GfxElement, mutation: GfxMutation) {
    mutation.apply_to(element, &());
}

/// The names of the fields of `a` and `b` that differ: `shaped`
/// (identity), `origin`, `overrides`, `opacity`, `zoom`, `bounds`.
/// Compared field by field through the public accessors, so a test can
/// say "this mutation changed exactly these".
pub fn changed_run_fields(a: &GlyphRunData, b: &GlyphRunData) -> Vec<&'static str> {
    let mut changed = Vec::new();
    if a.shaped() != b.shaped() {
        changed.push("shaped");
    }
    if a.origin() != b.origin() {
        changed.push("origin");
    }
    if a.overrides() != b.overrides() {
        changed.push("overrides");
    }
    if a.opacity() != b.opacity() {
        changed.push("opacity");
    }
    if a.zoom() != b.zoom() {
        changed.push("zoom");
    }
    if a.bounds() != b.bounds() {
        changed.push("bounds");
    }
    changed
}

const RED: Rgba = Rgba::new(255, 0, 0, 255);

// ── construction ──────────────────────────────────────────────────

#[test]
fn test_run_construction_validates_override_lengths() {
    do_run_construction_validates_override_lengths();
}

/// Overrides are empty or exactly as long as the placed glyphs, and
/// anything else is a construction error. "Placed" is the placement's
/// glyph count: a `Repeat`ed run with two shaped glyphs placed five
/// times takes five, not two; a box takes its laid-out glyph count.
pub fn do_run_construction_validates_override_lengths() {
    let build = |shape: RunShape, len: Option<usize>| {
        let overrides = len.map_or_else(GlyphOverrides::none, GlyphOverrides::new);
        GlyphRunData::new(shape, Vec2::ZERO, overrides, 1.0, None)
    };

    let four = four_glyph_shape();
    assert!(build(four.clone(), None).is_ok(), "no overrides");
    assert!(build(four.clone(), Some(4)).is_ok(), "one per placed glyph");
    assert_eq!(
        build(four.clone(), Some(3)).unwrap_err(),
        RunError::OverrideLength {
            overrides: 3,
            glyphs: 4
        },
        "one short"
    );
    assert_eq!(
        build(four, Some(5)).unwrap_err(),
        RunError::OverrideLength {
            overrides: 5,
            glyphs: 4
        },
        "one over"
    );

    // Two shaped glyphs, five placed: the length follows the placement.
    let repeated = || {
        path_shape(
            &[10.0, 10.0],
            20.0,
            &[
                (0, Vec2::new(0.0, 0.0)),
                (1, Vec2::new(10.0, 0.0)),
                (0, Vec2::new(20.0, 0.0)),
                (1, Vec2::new(30.0, 0.0)),
                (0, Vec2::new(40.0, 0.0)),
            ],
        )
    };
    assert_eq!(repeated().glyph_count(), 5, "the fixture reuses glyph indices");
    assert!(build(repeated(), Some(5)).is_ok(), "five placed glyphs");
    assert!(
        build(repeated(), Some(2)).is_err(),
        "the shaped glyph count is not the length"
    );

    let boxed = || box_shape(Vec2::new(80.0, 30.0), 3);
    assert!(build(boxed(), Some(3)).is_ok(), "a box's laid-out glyphs");
    assert!(build(boxed(), Some(4)).is_err());
}

// ── bounds ────────────────────────────────────────────────────────

#[test]
fn test_run_bounds_are_the_union_of_the_placed_glyph_boxes() {
    do_run_bounds_are_the_union_of_the_placed_glyph_boxes();
}

/// A path run's bounds are the union of its placed glyphs' boxes
/// (`pos .. pos + (advance, line_height)`) shifted by the origin; a
/// combining mark's zero-width box adds nothing; a reused glyph index
/// is boxed once per placement; a placement naming a glyph the run
/// lacks, or at a position that is not finite, adds nothing. A box
/// run's bounds are its shaped size at the origin. A run with nothing
/// to box has no spatial bounds at all.
pub fn do_run_bounds_are_the_union_of_the_placed_glyph_boxes() {
    let at = |origin: Vec2| run_of(four_glyph_shape(), origin);
    assert_eq!(
        at(Vec2::ZERO).bounds(),
        (Vec2::new(100.0, 50.0), Vec2::new(30.0, 40.0))
    );
    assert_eq!(
        at(Vec2::new(5.0, -10.0)).bounds(),
        (Vec2::new(105.0, 40.0), Vec2::new(30.0, 40.0)),
        "the origin offsets every glyph"
    );

    // Two glyphs placed four times, as `Repeat` places them: the last
    // copy ends at x = 40.
    let repeated = run_of(
        path_shape(
            &[10.0, 10.0],
            20.0,
            &[
                (0, Vec2::new(0.0, 0.0)),
                (1, Vec2::new(10.0, 0.0)),
                (0, Vec2::new(20.0, 0.0)),
                (1, Vec2::new(30.0, 0.0)),
            ],
        ),
        Vec2::ZERO,
    );
    assert_eq!(repeated.bounds(), (Vec2::ZERO, Vec2::new(40.0, 20.0)));

    // A glyph index past the run, and a position that is not finite,
    // are skipped; the one real glyph is the bounds.
    let degenerate = run_of(
        path_shape(
            &[10.0],
            20.0,
            &[
                (9, Vec2::new(-500.0, -500.0)),
                (0, Vec2::new(f32::NAN, 0.0)),
                (0, Vec2::new(f32::INFINITY, 0.0)),
                (0, Vec2::new(3.0, 4.0)),
            ],
        ),
        Vec2::ZERO,
    );
    assert_eq!(degenerate.bounds(), (Vec2::new(3.0, 4.0), Vec2::new(10.0, 20.0)));

    let boxed = run_of(box_shape(Vec2::new(80.0, 30.0), 3), Vec2::new(7.0, 9.0));
    assert_eq!(boxed.bounds(), (Vec2::new(7.0, 9.0), Vec2::new(80.0, 30.0)));

    // Nothing placed, and only a mark (a box with no width): no box.
    let empty = GfxElement::new_run(run_of(path_shape(&[10.0], 20.0, &[]), Vec2::ZERO), 0, 1);
    assert_eq!(empty.spatial_bounds(), None);
    let mark = GfxElement::new_run(
        run_of(path_shape(&[0.0], 20.0, &[(0, Vec2::ZERO)]), Vec2::ZERO),
        0,
        1,
    );
    assert_eq!(mark.spatial_bounds(), None, "a zero-width box is not a box");
    let element = GfxElement::new_run(at(Vec2::ZERO), 0, 1);
    assert_eq!(
        element.spatial_bounds(),
        Some((Vec2::new(100.0, 50.0), Vec2::new(30.0, 40.0))),
        "the element answers with the run's bounds"
    );
}

// ── RunOrigin / RunOpacity / RunSet ───────────────────────────────

#[test]
fn test_run_origin_moves_the_bounds_and_nothing_else() {
    do_run_origin_moves_the_bounds_and_nothing_else();
}

/// `RunOrigin` sets the origin and the bounds follow; the shaping,
/// overrides, opacity and zoom are untouched.
pub fn do_run_origin_moves_the_bounds_and_nothing_else() {
    let mut element = GfxElement::new_run(
        GlyphRunData::new(
            four_glyph_shape(),
            Vec2::ZERO,
            GlyphOverrides::new(4),
            0.5,
            Some(ZoomWindow {
                min: Some(1.0),
                max: None,
            }),
        )
        .unwrap(),
        0,
        5,
    );
    let before = element.glyph_run().unwrap().clone();
    apply(&mut element, GfxMutation::RunOrigin(Vec2::new(50.0, 60.0)));
    let after = element.glyph_run().unwrap();
    assert_eq!(after.origin(), Vec2::new(50.0, 60.0));
    assert_eq!(
        after.bounds(),
        (Vec2::new(150.0, 110.0), Vec2::new(30.0, 40.0)),
        "the union of the glyph boxes, moved by the origin"
    );
    assert_eq!(changed_run_fields(&before, after), vec!["origin", "bounds"]);
}

#[test]
fn test_run_opacity_sets_only_the_opacity() {
    do_run_opacity_sets_only_the_opacity();
}

/// `RunOpacity` sets the opacity; the bounds do not move.
pub fn do_run_opacity_sets_only_the_opacity() {
    let mut element = GfxElement::new_run(run_of(four_glyph_shape(), Vec2::new(5.0, 6.0)), 0, 5);
    let before = element.glyph_run().unwrap().clone();
    apply(&mut element, GfxMutation::RunOpacity(0.25));
    let after = element.glyph_run().unwrap();
    assert_eq!(after.opacity(), 0.25);
    assert_eq!(changed_run_fields(&before, after), vec!["opacity"]);
}

#[test]
fn test_run_set_replaces_the_run_and_recomputes_its_bounds() {
    do_run_set_replaces_the_run_and_recomputes_its_bounds();
}

/// `RunSet` replaces the whole payload: a path run becomes a box run,
/// with its own overrides, opacity and zoom window, and the bounds are
/// the new run's, not the old run's moved.
pub fn do_run_set_replaces_the_run_and_recomputes_its_bounds() {
    let mut element = four_glyph_element();
    let replacement = GlyphRunData::new(
        box_shape(Vec2::new(80.0, 30.0), 2),
        Vec2::new(7.0, 9.0),
        GlyphOverrides::new(2),
        0.5,
        Some(ZoomWindow {
            min: None,
            max: Some(3.0),
        }),
    )
    .unwrap();
    apply(&mut element, GfxMutation::RunSet(Box::new(replacement.clone())));
    let after = element.glyph_run().unwrap();
    assert!(after == &replacement, "the whole payload is the replacement");
    assert_eq!(after.bounds(), (Vec2::new(7.0, 9.0), Vec2::new(80.0, 30.0)));
    assert_eq!(after.overrides().len(), 2);
    assert_eq!(after.opacity(), 0.5);
    assert_eq!(
        element.channel(),
        0,
        "the element's own metadata is not the payload"
    );
    assert_eq!(element.unique_id(), 5);
}

#[test]
fn test_run_set_reuses_the_override_buffers() {
    do_run_set_reuses_the_override_buffers();
}

/// `RunSet` writes its payload into the run it replaces
/// ([`Clone::clone_from`]): a second payload with overrides as long as
/// the first's leaves the run's three override vectors where the first
/// put them — no allocation, which assigning a fresh clone cannot avoid
/// (it allocates while the old vectors still live).
pub fn do_run_set_reuses_the_override_buffers() {
    let payload = |origin: Vec2, op: RunOverrideOp| {
        let mut run = GlyphRunData::new(four_glyph_shape(), origin, GlyphOverrides::new(4), 1.0, None)
            .expect("one override per placed glyph");
        run.apply_override(&op);
        run
    };
    let buffers = |element: &GfxElement| {
        let o = element.glyph_run().expect("a run").overrides();
        (
            o.offset().as_ptr() as usize,
            o.color().as_ptr() as usize,
            o.scale().as_ptr() as usize,
        )
    };
    let mut element = four_glyph_element();
    let first = payload(
        Vec2::ZERO,
        RunOverrideOp::Scale {
            range: 0..2,
            value: 2.0,
        },
    );
    apply(&mut element, GfxMutation::RunSet(Box::new(first.clone())));
    assert!(
        element.glyph_run().expect("a run").same_state(&first),
        "the first payload is the run"
    );
    let before = buffers(&element);
    let second = payload(
        Vec2::new(5.0, 7.0),
        RunOverrideOp::Color {
            range: 1..3,
            value: Some(RED),
        },
    );
    assert!(!second.same_state(&first), "precondition: the payloads differ");
    apply(&mut element, GfxMutation::RunSet(Box::new(second.clone())));
    let after = element.glyph_run().expect("a run");
    assert!(after == &second, "the whole payload is the replacement");
    assert_eq!(
        buffers(&element),
        before,
        "a second RunSet of overrides as long reallocated the run's buffers"
    );
}

// ── overrides ─────────────────────────────────────────────────────

/// The run of `shape`, with `ops` applied through the mutation.
fn with_ops(shape: RunShape, ops: Vec<RunOverrideOp>) -> GfxElement {
    with_ops_on(&GfxElement::new_run(run_of(shape, Vec2::ZERO), 0, 5), ops)
}

/// A clone of `base` with `ops` applied through the mutation. The clone
/// shares `base`'s shaping, so the two compare by state.
fn with_ops_on(base: &GfxElement, ops: Vec<RunOverrideOp>) -> GfxElement {
    let mut element = base.clone();
    for op in ops {
        apply(&mut element, GfxMutation::RunOverrides(op));
    }
    element
}

#[test]
fn test_run_override_ops_write_their_range_and_materialize_the_rest_neutral() {
    do_run_override_ops_write_their_range_and_materialize_the_rest_neutral();
}

/// Each op writes only its own vector over only its range. The first
/// write to a run without overrides materializes `GlyphOverrides::new`
/// for all of it — so the other three vectors are there, neutral — and a
/// later op on another vector keeps what the first wrote. `Clear` drops
/// them all.
pub fn do_run_override_ops_write_their_range_and_materialize_the_rest_neutral() {
    let offset = Vec2::new(4.0, 5.0);
    let neutral_offsets = [Vec2::ZERO; 4];
    let neutral_colors: [Option<Rgba>; 4] = [None; 4];
    let neutral_scales = [1.0_f32; 4];

    let base = four_glyph_element();
    let element = with_ops_on(
        &base,
        vec![RunOverrideOp::Offset {
            range: 1..3,
            value: offset,
        }],
    );
    let run = element.glyph_run().unwrap();
    assert_eq!(run.overrides().len(), 4, "materialized to the placed glyph count");
    assert_eq!(
        run.overrides().offset(),
        &[Vec2::ZERO, offset, offset, Vec2::ZERO]
    );
    assert_eq!(
        run.overrides().color(),
        &neutral_colors,
        "colors materialized neutral"
    );
    assert_eq!(
        run.overrides().scale(),
        &neutral_scales,
        "scales materialized neutral"
    );
    assert_eq!(run.overrides().fade(), &[1.0; 4], "fades materialized neutral");
    assert_eq!(
        changed_run_fields(base.glyph_run().unwrap(), run),
        vec!["overrides"],
        "an override op changes the overrides and nothing else, the bounds included"
    );

    let element = with_ops(
        four_glyph_shape(),
        vec![RunOverrideOp::Color {
            range: 0..2,
            value: Some(RED),
        }],
    );
    let run = element.glyph_run().unwrap();
    assert_eq!(run.overrides().color(), &[Some(RED), Some(RED), None, None]);
    assert_eq!(run.overrides().offset(), &neutral_offsets);
    assert_eq!(run.overrides().scale(), &neutral_scales);

    let element = with_ops(
        four_glyph_shape(),
        vec![RunOverrideOp::Scale {
            range: 3..4,
            value: 2.5,
        }],
    );
    let run = element.glyph_run().unwrap();
    assert_eq!(run.overrides().scale(), &[1.0, 1.0, 1.0, 2.5]);
    assert_eq!(run.overrides().offset(), &neutral_offsets);
    assert_eq!(run.overrides().color(), &neutral_colors);

    // Ops compose: a color over glyphs 0..2 after an offset over 1..3
    // leaves the offsets where they were.
    let element = with_ops(
        four_glyph_shape(),
        vec![
            RunOverrideOp::Offset {
                range: 1..3,
                value: offset,
            },
            RunOverrideOp::Color {
                range: 0..2,
                value: Some(RED),
            },
        ],
    );
    let run = element.glyph_run().unwrap();
    assert_eq!(
        run.overrides().offset(),
        &[Vec2::ZERO, offset, offset, Vec2::ZERO]
    );
    assert_eq!(run.overrides().color(), &[Some(RED), Some(RED), None, None]);

    // `value: None` returns a colored glyph to its own color.
    let element = with_ops(
        four_glyph_shape(),
        vec![
            RunOverrideOp::Color {
                range: 0..4,
                value: Some(RED),
            },
            RunOverrideOp::Color {
                range: 1..3,
                value: None,
            },
        ],
    );
    assert_eq!(
        element.glyph_run().unwrap().overrides().color(),
        &[Some(RED), None, None, Some(RED)]
    );

    // Clear drops every override.
    let element = with_ops(
        four_glyph_shape(),
        vec![
            RunOverrideOp::Scale {
                range: 0..4,
                value: 3.0,
            },
            RunOverrideOp::Clear,
        ],
    );
    let run = element.glyph_run().unwrap();
    assert!(run.overrides().is_empty());
    assert_eq!(run.overrides(), &GlyphOverrides::none());
}

#[test]
fn test_run_fade_writes_its_range_beside_the_other_overrides_and_clear_resets_it() {
    do_run_fade_writes_its_range_beside_the_other_overrides_and_clear_resets_it();
}

/// **The fade channel** (V1-C8, ruling K2 on #249). A `Fade` writes only
/// the fade of its range, and the first write materializes it neutral —
/// `1.0` — on every glyph, as each other vector is materialized; the
/// other ops leave it at `1.0`, a fade beside a color and a scale keeps
/// all three, and `Clear` drops it with the rest. `same_state` counts
/// it: two runs that differ in fade alone are not the same state, and
/// two that agree are (the control).
pub fn do_run_fade_writes_its_range_beside_the_other_overrides_and_clear_resets_it() {
    let base = GfxElement::new_run(run_of(four_glyph_shape(), Vec2::ZERO), 0, 5);
    let faded = with_ops_on(
        &base,
        vec![RunOverrideOp::Fade {
            range: 1..3,
            value: 0.5,
        }],
    );
    let run = faded.glyph_run().unwrap();
    assert_eq!(run.overrides().fade(), &[1.0, 0.5, 0.5, 1.0]);
    assert_eq!(run.overrides().offset(), &[Vec2::ZERO; 4]);
    assert_eq!(run.overrides().color(), &[None; 4]);
    assert_eq!(run.overrides().scale(), &[1.0; 4]);

    let colored = with_ops(
        four_glyph_shape(),
        vec![RunOverrideOp::Color {
            range: 0..1,
            value: Some(RED),
        }],
    );
    assert_eq!(
        colored.glyph_run().unwrap().overrides().fade(),
        &[1.0; 4],
        "another op materializes the fade neutral"
    );

    let all = with_ops(
        four_glyph_shape(),
        vec![
            RunOverrideOp::Color {
                range: 0..2,
                value: Some(RED),
            },
            RunOverrideOp::Scale {
                range: 1..2,
                value: 2.0,
            },
            RunOverrideOp::Fade {
                range: 0..4,
                value: 0.5,
            },
        ],
    );
    let run = all.glyph_run().unwrap();
    assert_eq!(run.overrides().color(), &[Some(RED), Some(RED), None, None]);
    assert_eq!(run.overrides().scale(), &[1.0, 2.0, 1.0, 1.0]);
    assert_eq!(
        run.overrides().fade(),
        &[0.5; 4],
        "beside the color and the scale"
    );

    let mut cleared = all.clone();
    apply(&mut cleared, GfxMutation::RunOverrides(RunOverrideOp::Clear));
    assert_eq!(cleared.glyph_run().unwrap().overrides(), &GlyphOverrides::none());

    // Of one shaping, so the runs compare by state alone.
    let other = with_ops_on(
        &base,
        vec![RunOverrideOp::Fade {
            range: 1..3,
            value: 0.25,
        }],
    );
    assert!(!faded.same_state(&other), "a fade alone tells two runs apart");
    let again = with_ops_on(
        &base,
        vec![RunOverrideOp::Fade {
            range: 1..3,
            value: 0.5,
        }],
    );
    assert!(
        faded.same_state(&again),
        "control: an equal fade is the same state"
    );
}

#[test]
fn test_run_fade_has_no_json_spelling() {
    do_run_fade_has_no_json_spelling();
}

/// A fade is the view's own and no file can name one: it does not
/// serialize, and a mutation that spells one does not parse. Control:
/// a scale, its neighbor, round-trips.
pub fn do_run_fade_has_no_json_spelling() {
    let fade = GfxMutation::RunOverrides(RunOverrideOp::Fade {
        range: 0..1,
        value: 0.5,
    });
    assert!(serde_json::to_string(&fade).is_err(), "a fade does not serialize");
    assert!(
        serde_json::from_str::<GfxMutation>(
            r#"{"RunOverrides":{"Fade":{"range":{"start":0,"end":1},"value":0.5}}}"#
        )
        .is_err(),
        "and a file cannot name one"
    );
    let scale = GfxMutation::RunOverrides(RunOverrideOp::Scale {
        range: 0..1,
        value: 0.5,
    });
    let wire = serde_json::to_string(&scale).unwrap();
    assert_eq!(serde_json::from_str::<GfxMutation>(&wire).unwrap(), scale);
}

#[test]
fn test_run_override_ranges_are_clamped_to_the_placed_glyphs() {
    do_run_override_ranges_are_clamped_to_the_placed_glyphs();
}

/// A range is clamped to the placed glyph count: one that runs past the
/// end writes up to it; one that starts past the end, runs backward or
/// is empty writes nothing — and does not even materialize the
/// overrides. The count is the **placed** glyphs: on a run that reuses
/// glyph indices, a range reaches past the shaped glyph count.
pub fn do_run_override_ranges_are_clamped_to_the_placed_glyphs() {
    let element = with_ops(
        four_glyph_shape(),
        vec![RunOverrideOp::Scale {
            range: 2..usize::MAX,
            value: 9.0,
        }],
    );
    assert_eq!(
        element.glyph_run().unwrap().overrides().scale(),
        &[1.0, 1.0, 9.0, 9.0],
        "a range past the end writes up to the end"
    );

    let none = four_glyph_element();
    for (name, range) in [
        ("past the end", 4..9),
        ("far past the end", 100..200),
        ("backward", Range { start: 3, end: 1 }),
        ("empty", 2..2),
    ] {
        let element = with_ops_on(
            &none,
            vec![RunOverrideOp::Offset {
                range,
                value: Vec2::new(1.0, 1.0),
            }],
        );
        assert!(
            element.same_state(&none),
            "a range {name} writes nothing and leaves the run exactly as it was"
        );
    }

    // Five placements of two shaped glyphs.
    let repeated = path_shape(
        &[10.0, 10.0],
        20.0,
        &[
            (0, Vec2::new(0.0, 0.0)),
            (1, Vec2::new(10.0, 0.0)),
            (0, Vec2::new(20.0, 0.0)),
            (1, Vec2::new(30.0, 0.0)),
            (0, Vec2::new(40.0, 0.0)),
        ],
    );
    let element = with_ops(
        repeated,
        vec![RunOverrideOp::Scale {
            range: 3..99,
            value: 2.0,
        }],
    );
    assert_eq!(
        element.glyph_run().unwrap().overrides().scale(),
        &[1.0, 1.0, 1.0, 2.0, 2.0],
        "the range indexes placed glyphs, which outnumber the shaped ones"
    );
}

#[test]
fn test_run_override_ops_skip_filler_glyphs() {
    do_run_override_ops_skip_filler_glyphs();
}

/// A glyph whose span is `FILLER_SPAN` is padding the placement added
/// (a `Once` frame's filler). A range op passes over it: the text
/// around it is written and it keeps its neutral override. `Clear` and
/// the unaddressed glyphs are unaffected.
pub fn do_run_override_ops_skip_filler_glyphs() {
    let mut shaped = synthetic(&[10.0, 10.0, 10.0, 10.0], 20.0);
    shaped.glyphs[2].span = FILLER_SPAN;
    shaped.glyphs[3].span = FILLER_SPAN;
    let placed = (0..4)
        .map(|i| PlacedGlyph {
            glyph: i,
            pos: Vec2::new(10.0 * i as f32, 0.0),
        })
        .collect();
    let shape = RunShape::Path {
        run: Arc::new(shaped),
        placed: Arc::new(PlacedRun {
            glyphs: placed,
            truncated: false,
            pushed: 0.0,
            beads: Vec2::ZERO,
        }),
    };
    let target = Vec2::new(3.0, 3.0);
    let element = with_ops(
        shape.clone(),
        vec![
            RunOverrideOp::Offset {
                range: 0..4,
                value: target,
            },
            RunOverrideOp::Color {
                range: 1..4,
                value: Some(RED),
            },
            RunOverrideOp::Scale {
                range: 0..4,
                value: 2.0,
            },
        ],
    );
    let overrides = element.glyph_run().unwrap().overrides();
    assert_eq!(overrides.offset(), &[target, target, Vec2::ZERO, Vec2::ZERO]);
    assert_eq!(overrides.color(), &[None, Some(RED), None, None]);
    assert_eq!(overrides.scale(), &[2.0, 2.0, 1.0, 1.0]);

    // Only filler in range: nothing to write.
    let element = with_ops(
        shape.clone(),
        vec![RunOverrideOp::Offset {
            range: 2..4,
            value: target,
        }],
    );
    assert!(
        element.glyph_run().unwrap().overrides().is_empty(),
        "a range over filler only writes nothing, so it does not even materialize the overrides"
    );
    let untouched = with_ops(shape, vec![]);
    assert!(element.same_state(&untouched), "the run is exactly as it was");
}

// ── own colors ────────────────────────────────────────────────────

#[test]
fn test_run_own_colors_follow_the_glyphs_the_run_draws() {
    do_run_own_colors_follow_the_glyphs_the_run_draws();
}

/// A run's own colors — the colors its glyphs are drawn in with no
/// override, which a glyph-layer presentation fades from — are indexed
/// as its overrides are: a box run's in layout order, a path run's per
/// placed glyph, so a placement that reorders, repeats or names a glyph
/// the layout lacks has its colors follow it. Shaped for real, two spans
/// in two colors (the second half transparent); expected values are
/// those literals.
pub fn do_run_own_colors_follow_the_glyphs_the_run_draws() {
    use crate::document::values::Align;
    use crate::flow::tests::support::{style, with_fonts};
    use crate::flow::{shape_box, shape_run, FlowSpan};

    const FIRST: Rgba = Rgba::new(0x10, 0x20, 0x30, 0xff);
    const SECOND: Rgba = Rgba::new(0xa0, 0xb0, 0xc0, 0x80);
    let (mut first, mut second) = (style(20.0), style(20.0));
    first.color = FIRST;
    second.color = SECOND;
    let spans = [
        FlowSpan {
            text: "ab",
            style: &first,
            link: None,
        },
        FlowSpan {
            text: "cd",
            style: &second,
            link: None,
        },
    ];
    let (boxed, run) = with_fonts(|fs| {
        (
            shape_box(&spans, None, Align::Left, fs),
            shape_run(&spans, 1.0, fs),
        )
    });
    assert_eq!(
        (boxed.glyph_spans.len(), run.glyphs.len()),
        (4, 4),
        "precondition: one glyph a letter"
    );

    let boxed = RunShape::Box(Arc::new(boxed));
    assert_eq!(
        boxed.own_colors(),
        [Some(FIRST), Some(FIRST), Some(SECOND), Some(SECOND)],
        "a box run's glyphs, in layout order, each in its span's color"
    );

    let placed = [3, 0, 0, 2, 9]
        .into_iter()
        .map(|glyph| PlacedGlyph {
            glyph,
            pos: Vec2::ZERO,
        })
        .collect();
    let path = RunShape::Path {
        run: Arc::new(run),
        placed: Arc::new(PlacedRun {
            glyphs: placed,
            truncated: false,
            pushed: 0.0,
            beads: Vec2::ZERO,
        }),
    };
    assert_eq!(
        path.own_colors(),
        [Some(SECOND), Some(FIRST), Some(FIRST), Some(SECOND), None],
        "a path run's placed glyphs, each the color of the glyph it places; none for one the layout lacks"
    );
}

// ── clone_from ────────────────────────────────────────────────────

#[test]
fn test_run_clone_from_reuses_the_override_buffers() {
    do_run_clone_from_reuses_the_override_buffers();
}

/// `clone_from` copies a run over another field by field: the result
/// equals the source, and the override vectors are written into the
/// target's own, so a run copied over one with overrides as long keeps
/// its buffers — no allocation, which a fresh clone assigned in its place
/// cannot avoid (it allocates while the old vectors still live). A
/// source without overrides empties them, and the capacity stays.
pub fn do_run_clone_from_reuses_the_override_buffers() {
    let run = |origin: Vec2, op: RunOverrideOp, opacity: f32, zoom: Option<ZoomWindow>| {
        let mut run = GlyphRunData::new(four_glyph_shape(), origin, GlyphOverrides::new(4), opacity, zoom)
            .expect("one override per placed glyph");
        run.apply_override(&op);
        run
    };
    let buffers = |run: &GlyphRunData| {
        let o = run.overrides();
        (
            o.offset().as_ptr() as usize,
            o.color().as_ptr() as usize,
            o.scale().as_ptr() as usize,
        )
    };
    // Every field differs between the two, so a field the copy leaves
    // behind is a difference the checks below see.
    let mut kept = run(
        Vec2::ZERO,
        RunOverrideOp::Scale {
            range: 0..2,
            value: 2.0,
        },
        1.0,
        None,
    );
    let source = run(
        Vec2::new(5.0, 7.0),
        RunOverrideOp::Color {
            range: 1..3,
            value: Some(RED),
        },
        0.4,
        Some(ZoomWindow {
            min: Some(0.5),
            max: Some(3.0),
        }),
    );
    assert_ne!(
        kept.opacity(),
        source.opacity(),
        "precondition: the opacities differ"
    );
    assert_ne!(
        kept.zoom(),
        source.zoom(),
        "precondition: the zoom windows differ"
    );
    assert_ne!(kept.origin(), source.origin(), "precondition: the origins differ");
    assert_ne!(
        kept.overrides(),
        source.overrides(),
        "precondition: the overrides differ"
    );
    let before = buffers(&kept);
    kept.clone_from(&source);
    assert_eq!(kept.opacity(), source.opacity(), "clone_from copies the opacity");
    assert_eq!(kept.zoom(), source.zoom(), "clone_from copies the zoom window");
    assert!(kept.same_state(&source), "clone_from copies every field");
    assert_eq!(kept, source, "and the derived ones");
    assert_eq!(
        buffers(&kept),
        before,
        "clone_from over overrides as long reallocated a buffer"
    );

    // The same through the overrides alone.
    let mut overrides = kept.overrides().clone();
    let neutral = GlyphOverrides::new(4);
    assert_ne!(overrides, neutral, "precondition: the overrides are set");
    let before = (
        overrides.offset().as_ptr(),
        overrides.color().as_ptr(),
        overrides.scale().as_ptr(),
    );
    overrides.clone_from(&neutral);
    assert_eq!(overrides, neutral, "clone_from copies the overrides");
    assert_eq!(
        (
            overrides.offset().as_ptr(),
            overrides.color().as_ptr(),
            overrides.scale().as_ptr()
        ),
        before,
        "GlyphOverrides::clone_from reallocated a buffer"
    );

    // No overrides: the target's are emptied.
    let plain = GlyphRunData::new(four_glyph_shape(), Vec2::ZERO, GlyphOverrides::none(), 1.0, None)
        .expect("no overrides");
    kept.clone_from(&plain);
    assert!(kept.same_state(&plain), "clone_from of a run with no overrides");
    assert!(kept.overrides().is_empty(), "the overrides are emptied");
}

// ── element metadata ──────────────────────────────────────────────

#[test]
fn test_run_element_answers_position_and_flags_like_any_element() {
    do_run_element_answers_position_and_flags_like_any_element();
}

/// A run's element position is the top-left of its bounds, and setting
/// it moves the run so that is where its bounds start (the origin shifts
/// by the difference); flags, channel and id are the element's own, as
/// for an area.
pub fn do_run_element_answers_position_and_flags_like_any_element() {
    use crate::core::primitives::{Flag, Flaggable};
    let mut element = GfxElement::new_run(run_of(four_glyph_shape(), Vec2::new(5.0, 5.0)), 3, 11);
    assert_eq!(element.position(), Vec2::new(105.0, 55.0));
    element.set_position(Vec2::new(0.0, 0.0));
    assert_eq!(element.position(), Vec2::ZERO);
    assert_eq!(
        element.glyph_run().unwrap().origin(),
        Vec2::new(-100.0, -50.0),
        "the origin is the shift that puts the bounds at the position"
    );
    assert_eq!(element.channel(), 3);
    assert_eq!(element.unique_id(), 11);
    assert!(!element.flag_is_set(Flag::Focused));
    element.set_flag(Flag::Focused);
    assert!(element.flag_is_set(Flag::Focused));
    element.clear_flag(Flag::Focused);
    assert!(!element.flag_is_set(Flag::Focused));
    assert_eq!(format!("{element:?}"), "GlyphRun(id=11, ch=3, glyphs=4)");
    assert!(element.glyph_area().is_none() && element.glyph_model().is_none());
}

// ── mismatches ────────────────────────────────────────────────────

#[test]
fn test_run_mutations_leave_other_elements_alone_and_other_mutations_leave_runs_alone() {
    do_run_mutations_leave_other_elements_alone_and_other_mutations_leave_runs_alone();
}

/// Area and model mutations that reach a run change nothing,
/// as they change nothing at a `Void`; the element is exactly as it was.
pub fn do_run_mutations_leave_other_elements_alone_and_other_mutations_leave_runs_alone() {
    use crate::gfx_structs::area::GlyphAreaCommand;
    use crate::gfx_structs::model::GlyphModelCommand;
    let run = four_glyph_element();
    let mut target = run.clone();
    apply(
        &mut target,
        GfxMutation::area_command(GlyphAreaCommand::NudgeRight(10.0)),
    );
    apply(
        &mut target,
        GfxMutation::model_command(GlyphModelCommand::NudgeDown(1.0)),
    );
    assert!(
        target.same_state(&run),
        "area and model mutations leave a run alone"
    );
}

#[test]
fn test_authored_run_mutations_leave_other_elements_unchanged() {
    do_authored_run_mutations_leave_other_elements_unchanged();
}

/// The three authored mutations (`RunOrigin`, `RunOpacity`,
/// `RunOverrides`) come from authored input, so they reach elements of every kind: at
/// any element but their own they change nothing, in every build
/// profile, and never assert (ruling R18 on #240). Each is first shown
/// to change an element of its own kind, so "unchanged" is not just a
/// mutation that never does anything.
pub fn do_authored_run_mutations_leave_other_elements_unchanged() {
    use crate::gfx_structs::area::GlyphArea;
    use crate::gfx_structs::model::GlyphModel;

    let area =
        || GfxElement::new_area_non_indexed(GlyphArea::new(1.0, 10.0, Vec2::ZERO, Vec2::new(10.0, 10.0)), 0);
    let model = || GfxElement::new_model_non_indexed(GlyphModel::new(), 0, 1);
    let void = || GfxElement::new_void(0);
    let authored: Vec<(&str, GfxMutation)> = vec![
        ("RunOrigin", GfxMutation::RunOrigin(Vec2::new(1.0, 2.0))),
        ("RunOpacity", GfxMutation::RunOpacity(0.25)),
        (
            "RunOverrides",
            GfxMutation::RunOverrides(RunOverrideOp::Offset {
                range: 0..2,
                value: Vec2::new(1.0, 1.0),
            }),
        ),
    ];
    for (name, mutation) in authored {
        let own = four_glyph_element();
        let others = vec![("area", area()), ("model", model()), ("void", void())];
        let mut changed = own.clone();
        apply(&mut changed, mutation.clone());
        assert!(
            !changed.same_state(&own),
            "{name} changes an element of its own kind"
        );

        for (kind, element) in others {
            let mut target = element.clone();
            apply(&mut target, mutation.clone());
            assert!(
                target.same_state(&element),
                "{name} at {kind} leaves the element unchanged"
            );
        }
    }
}

/// `RunSet` comes only from projection and is never authored: landing
/// on the wrong element is a projection bug, so a debug build asserts.
/// (A release build leaves the element unchanged, as the authored three
/// do in both.)
#[cfg(all(test, debug_assertions))]
mod projection_only_refusals {
    use super::*;
    use crate::gfx_structs::area::GlyphArea;
    use crate::gfx_structs::model::GlyphModel;

    fn an_area() -> GfxElement {
        GfxElement::new_area_non_indexed(GlyphArea::new(1.0, 10.0, Vec2::ZERO, Vec2::new(10.0, 10.0)), 0)
    }

    fn run_set() -> GfxMutation {
        GfxMutation::RunSet(Box::new(run_of(four_glyph_shape(), Vec2::ZERO)))
    }

    #[test]
    #[should_panic(expected = "reached a GlyphArea")]
    fn test_a_run_set_at_an_area_trips_the_debug_assert() {
        apply(&mut an_area(), run_set());
    }

    #[test]
    #[should_panic(expected = "reached a GlyphModel")]
    fn test_a_run_set_at_a_model_trips_the_debug_assert() {
        let mut model = GfxElement::new_model_non_indexed(GlyphModel::new(), 0, 1);
        apply(&mut model, run_set());
    }

    #[test]
    #[should_panic(expected = "reached a Void")]
    fn test_a_run_set_at_a_void_trips_the_debug_assert() {
        apply(&mut GfxElement::new_void(0), run_set());
    }
}

/// The release-profile half of the above: `RunSet` at the wrong element
/// changes nothing. Runs only in a release test build.
#[cfg(all(test, not(debug_assertions)))]
#[test]
fn test_projection_only_mutations_at_the_wrong_element_change_nothing_in_release() {
    use crate::gfx_structs::area::GlyphArea;
    let mut area =
        GfxElement::new_area_non_indexed(GlyphArea::new(1.0, 10.0, Vec2::ZERO, Vec2::new(10.0, 10.0)), 0);
    let before = area.clone();
    apply(
        &mut area,
        GfxMutation::RunSet(Box::new(run_of(four_glyph_shape(), Vec2::ZERO))),
    );
    assert!(area.same_state(&before));
}
