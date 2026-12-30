// SPDX-License-Identifier: MPL-2.0

//! The wheel's glyphs and its overlay tree: every mark's ink lies where
//! its look has it, and a changed tree is the tree a fresh wheel would
//! have, on the glyphs shaped once.

use std::sync::Arc;

use baumhard::flow::laid_ink;
use baumhard::font::fonts::FontSystemLease;
use baumhard::gfx_structs::mutator::GfxMutator;
use baumhard::gfx_structs::run::{GlyphRunData, RunShape};
use baumhard::gfx_structs::tree::{GfxMutatorTree, GfxTree};
use glam::Vec2;

use super::super::look::{Mark, Shown, MARKS};
use super::super::marks::Marks;
use super::{shown, wheels, GROUNDS};

fn shape() -> Marks {
    Marks::shape(&mut FontSystemLease::new("color wheel marks test"))
}

/// The tree's two runs: the wheel's and the hex value's.
fn runs(tree: &GfxTree) -> [&GlyphRunData; 2] {
    let runs: Vec<_> = tree
        .root()
        .children(tree.arena())
        .filter_map(|id| tree.arena().get(id)?.get().glyph_run())
        .collect();
    runs.try_into().expect("two runs")
}

/// The ink of glyph `index` of `run` on the window, from its top left to
/// its bottom right, as its overrides draw it.
fn ink(run: &GlyphRunData, index: usize, fonts: &mut FontSystemLease) -> (Vec2, Vec2) {
    let RunShape::Path { run: shaped, placed } = run.shaped() else {
        panic!("the wheel's runs are placed glyphs");
    };
    let glyph = placed.glyphs[index];
    let laid = shaped
        .layout_glyphs()
        .nth(glyph.glyph as usize)
        .expect("a placed glyph is one of the shaped");
    assert_ne!(laid.glyph_id, 0, "glyph {index} is drawn by no face");
    let line = (shaped.baseline(), shaped.line_height);
    let ink = laid_ink(fonts.fonts(), &mut glyphon::SwashCache::new(), laid, line)
        .expect("every glyph of the wheel has ink");
    let middle = Vec2::new(laid.w, shaped.line_height) * 0.5;
    let (offset, scale) = (run.overrides().offset()[index], run.overrides().scale()[index]);
    let corner = Vec2::new(0.0, shaped.baseline());
    let on_window = |at: Vec2| run.origin() + glyph.pos + offset + middle + (corner + at - middle) * scale;
    (on_window(ink.min), on_window(ink.max))
}

/// How many mutations `mutator` carries.
fn mutations(mutator: &GfxMutatorTree) -> usize {
    mutator
        .root()
        .descendants(mutator.arena())
        .filter_map(|id| mutator.arena().get(id))
        .map(|node| match node.get() {
            GfxMutator::Macro { mutations, .. } => mutations.len(),
            _ => 0,
        })
        .sum()
}

/// Every mark is one glyph with ink, in a face compiled into the app
/// (`Marks::shape` holds the shaping to those), its middle at its look's
/// center, and as large as its look says: the pointer is over the mark it
/// picks.
#[test]
fn test_every_marks_ink_lies_where_its_look_has_it() {
    let marks = shape();
    let mut fonts = FontSystemLease::new("color wheel marks test");
    for wheel in [wheels()[0], wheels()[7]] {
        let mut shown = shown((200.0, 0.6, 0.8), GROUNDS[0]);
        shown.wheel = wheel;
        let tree = marks.tree(&shown);
        let [drawn, hex] = runs(&tree);
        for index in 0..MARKS {
            let mark = Mark::at(index);
            let look = shown.look(mark);
            let (min, max) = ink(drawn, index, &mut fonts);
            let off = ((min + max) * 0.5).distance(look.center);
            assert!(off < 0.05, "{mark:?} is drawn {off} px off");
            let long = (max - min).max_element();
            match mark {
                Mark::Letter(_) => assert!(
                    (0.8..1.6).contains(&(long / look.size)),
                    "{mark:?}: {long} for {}",
                    look.size
                ),
                _ => assert!(
                    (long - look.size).abs() < 0.05,
                    "{mark:?}: {long} for {}",
                    look.size
                ),
            }
            assert_eq!(drawn.overrides().color()[index], Some(look.color));
        }
        // The hex value stands about its center, inside the innermost ring.
        let digits: Vec<_> = (0..7).map(|index| ink(hex, index, &mut fonts)).collect();
        for pair in digits.windows(2) {
            assert!(pair[0].1.x < pair[1].0.x, "the digits stand apart, in order");
        }
        let middle = (digits[0].0.x + digits[6].1.x) * 0.5;
        assert!((middle - wheel.center.x).abs() < wheel.hex_px * 0.15);
        for (min, max) in digits {
            assert!(
                min.y > wheel.heart().y + wheel.heart_side() * 0.5,
                "under the heart"
            );
            for corner in [min, max] {
                assert!(corner.distance(wheel.center) < wheel.ring_radius(0.0));
            }
        }
    }
}

/// A tree changed from one choice to the next, over a round of hovers, a
/// value, a move and a resize, is at each step the tree a fresh wheel would
/// have, and still on the glyphs shaped when the wheel opened.
#[test]
fn test_a_changed_wheel_is_the_wheel_a_fresh_one_draws() {
    let marks = shape();
    let mut was = shown((0.0, 0.0, 0.0), GROUNDS[0]);
    let mut tree = marks.tree(&was);
    let RunShape::Path { run: opened, .. } = runs(&tree)[0].shaped().clone() else {
        panic!("the wheel's run is placed glyphs");
    };
    let mut steps: Vec<Shown> = (0..12)
        .map(|step| shown((step as f32 * 31.0, step as f32 / 11.0, 1.0), GROUNDS[0]))
        .collect();
    steps.push(shown((40.0, 0.5, 0.2), GROUNDS[0]));
    steps.push(shown((40.0, 0.5, 0.2), GROUNDS[1]));
    for wheel in [wheels()[1], wheels()[8]] {
        let mut next = steps[steps.len() - 1];
        next.wheel = wheel;
        next.on_heart = !next.on_heart;
        steps.push(next);
    }
    for now in steps {
        marks.mutator(Some(&was), &now).apply_to(&mut tree, &());
        let fresh = marks.tree(&now);
        for (changed, fresh) in runs(&tree).into_iter().zip(runs(&fresh)) {
            let (RunShape::Path { run, placed }, RunShape::Path { placed: wanted, .. }) =
                (changed.shaped(), fresh.shaped())
            else {
                panic!("the wheel's runs are placed glyphs");
            };
            assert_eq!(
                placed.glyphs, wanted.glyphs,
                "from {:?} to {:?}",
                was.hsv, now.hsv
            );
            assert_eq!(
                changed.overrides(),
                fresh.overrides(),
                "from {:?} to {:?}",
                was.hsv,
                now.hsv
            );
            assert!(Arc::ptr_eq(run, &opened), "nothing is shaped again");
        }
        was = now;
    }
}

/// What a hover writes: a few marks' size and color, not the wheel. An
/// unchanged wheel writes nothing.
#[test]
fn test_a_hover_writes_few_glyphs() {
    let marks = shape();
    let was = shown((100.0, 0.5, 0.8), GROUNDS[0]);
    assert_eq!(mutations(&marks.mutator(Some(&was), &was)), 0);
    let all = mutations(&marks.mutator(None, &was));
    assert!(all >= 3 * MARKS, "{all} for the {MARKS} marks");
    let now = shown((104.0, 0.53, 0.8), GROUNDS[0]);
    let hover = mutations(&marks.mutator(Some(&was), &now));
    assert!(
        hover > 0 && hover <= 100,
        "{hover} of the {all} a whole wheel takes"
    );
}
