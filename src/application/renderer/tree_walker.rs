// SPDX-License-Identifier: MPL-2.0

//! Hot-path walker turning a Baumhard `GfxTree`
//! into shaped text buffers for glyphon. Lives renderer-side because
//! `Buffer::new → set_size → set_rich_text → shape_until_scroll` is
//! renderer territory. Per CODE_CONVENTIONS §1, styled-region →
//! cosmic-text spans go through `baumhard::font::attrs`.

use glam::Vec2;

use baumhard::font::attrs::{rich_text_spans_into, RegionFamilies};
use baumhard::font::{buffer, Align, Attrs, Color, FontSystem, SHAPING_ADVANCED};
use baumhard::gfx_structs::element::GfxElement;

use super::MindMapTextBuffer;

/// Shared tree → cosmic-text buffer walker.
///
/// Shape a single `GfxElement` into its buffer set: what the overlay
/// rebuild (`overlay_dispatch::reshape_overlays`) does for an area
/// whose reuse key changed. `Void` /
/// `GlyphModel` elements (no text-bearing payload) yield
/// nothing — same fast-skip the full walker uses.
pub(super) fn shape_one_element_into_buffers(
    element: &GfxElement,
    offset: Vec2,
    font_system: &mut FontSystem,
    yield_buffer: &mut dyn FnMut(usize, MindMapTextBuffer),
) {
    let area = match element.glyph_area() {
        Some(a) => a,
        None => return, // Void and GlyphModel nodes carry no text.
    };

    if area.text.is_empty() {
        return;
    }

    let scale = area.scale.0;
    let line_height = area.line_height.0;
    let bound_x = area.render_bounds.x.0;
    let bound_y = area.render_bounds.y.0;

    // Pre-resolve every region's family-name string and byte range
    // once; reuse the result across the main glyph + every halo
    // stamp so neither the `font_system.db().face(...)` lookups nor
    // the grapheme walk that turns cluster ranges into byte ranges
    // re-runs per stamp. Lives in baumhard so the styled-region →
    // cosmic-text bridge has a single owner.
    let families = RegionFamilies::resolve(&area.text, &area.regions, font_system);
    // Declared after `families` so it drops first: the spans borrow
    // out of it.
    let mut spans: Vec<(&str, Attrs)> = Vec::new();

    let alignment = if area.align_center {
        Some(Align::Center)
    } else {
        None
    };

    // Helper to shape one buffer at an offset and yield it. The
    // wrap mode stays at cosmic-text's default `Wrap::WordOrGlyph`
    // — `Word` mode silently dropped supplementary-plane glyphs
    // (e.g. picker Egyptian hieroglyphs) whose shaped advance
    // exceeded the cell box.
    let mut shape_and_yield = |spans: &[(&str, Attrs)], x_off: f32, y_off: f32, fs: &mut FontSystem| {
        let mut buffer = buffer::create(fs, scale, line_height);
        buffer.set_size(Some(bound_x), Some(bound_y));
        buffer.set_rich_text(spans.iter().cloned(), &Attrs::new(), SHAPING_ADVANCED, alignment);
        buffer.shape_until_scroll(fs, false);
        #[cfg(test)]
        baumhard::util::test_faces::hold_buffer(&buffer, fs);
        let text_buffer = MindMapTextBuffer {
            buffer,
            pos: MindMapTextBuffer::stamp_pos((area.position.x.0, area.position.y.0), (x_off, y_off), offset),
        };
        yield_buffer(element.unique_id(), text_buffer);
    };

    // Halos first — DFS yield order means later buffers render on
    // top, so emitting halos before the main glyph puts them
    // visually behind. The stamp geometry is canonical in
    // baumhard (`OutlineStyle::offsets`); the per-region attrs
    // construction is canonical in
    // `baumhard::font::attrs::rich_text_spans_into`. Every stamp
    // shapes the *same* span list — only the buffer position
    // differs — so the list is built once outside the loop rather
    // than once per offset.
    if let Some(outline) = area.halo() {
        let halo_color = Color::rgba(
            outline.color[0],
            outline.color[1],
            outline.color[2],
            outline.color[3],
        );
        rich_text_spans_into(&families, scale, line_height, Some(halo_color), &mut spans);
        for (dx, dy) in outline.offsets() {
            shape_and_yield(&spans, dx, dy, font_system);
        }
    }

    // Main glyph. Always emitted last so it sits on top of any
    // halos. Refills the same span buffer, which by now already
    // holds the capacity the halo pass grew it to.
    rich_text_spans_into(&families, scale, line_height, None, &mut spans);
    shape_and_yield(&spans, 0.0, 0.0, font_system);
}
