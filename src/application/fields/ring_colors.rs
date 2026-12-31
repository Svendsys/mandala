// SPDX-License-Identifier: MPL-2.0

//! Colors that cycle along a ring's text (#255, ruling B75.3): `frame
//! ring <i> colors=<color>,<color>,…` deals the colors over the ring's
//! visible glyphs in order ([`deal`]), and `color=` takes them back
//! ([`gather`]).
//!
//! **The colors are the ring's spans.** The format has no key for them:
//! a dealt ring holds one span for every run of glyphs of one color, so
//! what the map saves is what it draws, and any other tool reads it.
//! White space, and a cluster of zero-width characters alone, draws
//! nothing: it takes no color out of the list, and stays in the span of
//! the glyph before it.
//!
//! **A ring of ornaments that repeats has no seam.** What is repeated round the
//! outline is the whole text, so where the colors do not come out even
//! with one copy, the copies beside each other would clash: three colors
//! over `✦ ` would all be the first. The text is therefore written out
//! as often as it takes for the last copy to end on the last color: the
//! least common multiple of the two. Before that it is cut down to the
//! shortest text whose copies it is, and the list to its shortest cycle,
//! so dealing twice writes no more than dealing once. A ring of any
//! other fit draws its text once, which is dealt over as it stands. Its
//! spans do not say that they were copies: a ring dealt while it
//! repeated and then given another fit keeps them all, unless the line
//! that sets the fit gives its color or its text too.
//!
//! **A ring of letters is not one loop but two lines**, each of whole
//! copies of the text and each read from its own start, so there the
//! colors run even along each line, and where the two lines meet the
//! same color stands on both sides, as the same letter does. The lines
//! hold whole copies of the text as written out, so a dealt ring may
//! hold another number of words than the undealt one, its letters set
//! wider or closer.

use baumhard::document::bounds::check_ornament;
use baumhard::document::element::{SpanData, TextStyle};
use baumhard::document::values::{ColorRef, LinkTarget};
use baumhard::flow::MAX_PLACED_GLYPHS;
use baumhard::util::grapheme_chad::take_graphemes;

/// The most spans [`deal`] writes. A path places far more glyphs, but
/// each span is shaped as a run of its own: rings of tens of thousands
/// hold the app up for seconds.
const MAX_DEALT_SPANS: usize = 1 << 12;

/// The most bytes [`deal`] writes, each span's link and font included:
/// four for each glyph one path places. One cluster may hold any number
/// of combining marks, so the glyphs alone bound no memory.
const MAX_DEALT_BYTES: usize = 4 * MAX_PLACED_GLYPHS;

/// Whether `text` has something to draw: a character that is neither
/// white space nor zero-width. O(its length).
pub(super) fn draws(text: &str) -> bool {
    text.chars()
        .any(|c| check_ornament(c.encode_utf8(&mut [0; 4])).is_ok())
}

/// One grapheme cluster of a ring's text, with the span it is of.
#[derive(Clone, Copy)]
struct Glyph<'a> {
    text: &'a str,
    span: &'a SpanData,
}

impl Glyph<'_> {
    /// Whether it draws something, and so takes a color.
    fn visible(&self) -> bool {
        draws(self.text)
    }

    /// Whether it draws as `other` does, their colors aside. O(its text).
    fn same(&self, other: &Glyph) -> bool {
        self.text == other.text
            && (std::ptr::eq(self.span, other.span)
                || (colorless(&self.span.style) == colorless(&other.span.style)
                    && self.span.link == other.span.link))
    }
}

/// `style` without its color.
fn colorless(style: &TextStyle) -> TextStyle {
    TextStyle {
        color: None,
        ..style.clone()
    }
}

/// The grapheme clusters of `spans`, in order. O(their text).
fn glyphs(spans: &[SpanData]) -> Vec<Glyph<'_>> {
    spans
        .iter()
        .flat_map(|span| {
            let mut rest = span.text.as_str();
            std::iter::from_fn(move || {
                let (text, _) = take_graphemes(rest, 1);
                rest = &rest[text.len()..];
                (!text.is_empty()).then_some(Glyph { text, span })
            })
        })
        .collect()
}

/// The length of the shortest prefix of `items` that `items` is whole
/// copies of: all of it when there is none. O(its length) calls of
/// `same` (the prefix function).
fn period<T>(items: &[T], same: impl Fn(&T, &T) -> bool) -> usize {
    let len = items.len();
    // The length of the longest proper prefix that also ends at each item.
    let mut border = vec![0usize; len];
    for at in 1..len {
        let mut k = border[at - 1];
        while k > 0 && !same(&items[at], &items[k]) {
            k = border[k - 1];
        }
        border[at] = k + usize::from(same(&items[at], &items[k]));
    }
    let shortest = len - border.last().copied().unwrap_or(0);
    match shortest > 0 && len.is_multiple_of(shortest) {
        true => shortest,
        false => len,
    }
}

/// The spans that `glyphs` make, each glyph in the color paired with it:
/// neighbors that draw alike and share a color, a style and a link are
/// one span. O(their text).
fn spans<'a>(glyphs: impl Iterator<Item = (Glyph<'a>, Option<ColorRef>)>) -> Vec<SpanData> {
    let mut out: Vec<SpanData> = Vec::new();
    // The span the last glyph came from, and its color: nearly every
    // glyph is settled by it without comparing styles.
    let mut last: Option<(&SpanData, Option<ColorRef>)> = None;
    for (glyph, color) in glyphs {
        let joins = last.is_some_and(|(span, before)| {
            before == color
                && (std::ptr::eq(span, glyph.span)
                    || (colorless(&span.style) == colorless(&glyph.span.style)
                        && span.link == glyph.span.link))
        });
        match out.last_mut() {
            Some(span) if joins => span.text.push_str(glyph.text),
            _ => out.push(SpanData {
                text: glyph.text.to_string(),
                style: TextStyle {
                    color,
                    ..glyph.span.style.clone()
                },
                link: glyph.span.link.clone(),
            }),
        }
        last = Some((glyph.span, color));
    }
    out
}

/// The bytes a copy of `span` takes besides its text: its link and its
/// font. O(1).
fn copied(span: &SpanData) -> usize {
    let link = match &span.link {
        Some(LinkTarget::Url(url)) => url.len(),
        Some(LinkTarget::Verb(_)) | None => 0,
    };
    let font = span.style.font.as_ref().and_then(|font| font.family());
    link + font.map_or(0, str::len)
}

/// The greatest number that divides both.
fn gcd(a: usize, b: usize) -> usize {
    match b {
        0 => a,
        _ => gcd(b, a % b),
    }
}

/// `text`, a ring's spans, with `colors` dealt over its visible glyphs in
/// order ([module docs](self)), written out until the colors come out
/// even when the ring `repeats`. Every color a span had is replaced; its
/// other style and its link are kept.
///
/// Refused: no colors, a text with nothing to color, and one that would
/// be written out to more glyphs than one path places
/// ([`MAX_PLACED_GLYPHS`]), to more than [`MAX_DEALT_SPANS`] spans or to
/// more than [`MAX_DEALT_BYTES`] bytes: all three are reckoned before any
/// of it is written.
///
/// Cost: O(the text and what is written).
pub(crate) fn deal(text: &[SpanData], colors: &[ColorRef], repeats: bool) -> Result<Vec<SpanData>, String> {
    let colors = &colors[..period(colors, PartialEq::eq)];
    if colors.is_empty() {
        return Err("colors= needs a color".to_string());
    }
    let mut unit = glyphs(text);
    if repeats {
        unit.truncate(period(&unit, Glyph::same));
    }
    let visible = unit.iter().filter(|glyph| glyph.visible()).count();
    if visible == 0 {
        return Err("its text has no glyph to color".to_string());
    }
    let copies = match repeats {
        true => colors.len() / gcd(visible, colors.len()),
        false => 1,
    };
    // What one copy takes at most: a span starts at each glyph with a
    // color of its own, and where the text's own spans part.
    let (mut starts, mut bytes) = (0usize, 0usize);
    let mut before: Option<&SpanData> = None;
    for glyph in &unit {
        let same = before.is_some_and(|span| std::ptr::eq(span, glyph.span));
        if !same || (colors.len() > 1 && glyph.visible()) {
            starts += 1;
            bytes = bytes.saturating_add(copied(glyph.span));
        }
        bytes = bytes.saturating_add(glyph.text.len());
        before = Some(glyph.span);
    }
    for (one, of, most) in [
        (unit.len(), "glyphs", MAX_PLACED_GLYPHS),
        (starts, "spans", MAX_DEALT_SPANS),
        (bytes, "bytes", MAX_DEALT_BYTES),
    ] {
        let written = one.saturating_mul(copies);
        if written > most {
            return Err(format!(
                "its text would take {written} {of} ({visible} to color, {} in the list), \
                 and colors= writes at most {most}",
                colors.len()
            ));
        }
    }
    let mut dealt = 0usize;
    let glyphs = std::iter::repeat_n(&unit, copies).flatten().map(|&glyph| {
        dealt += usize::from(glyph.visible());
        // White space is in the color of the glyph before it, and at the
        // start of the text of the one after.
        (glyph, Some(colors[dealt.saturating_sub(1) % colors.len()]))
    });
    Ok(spans(glyphs))
}

/// `text`, a ring's spans, in no color of their own, neighbors that then
/// draw alike joined into one; cut down to the shortest text whose
/// copies it is when the ring `repeats`, so what [`deal`] wrote out is
/// gone again. O(the text).
pub(crate) fn gather(text: &[SpanData], repeats: bool) -> Vec<SpanData> {
    let mut unit = glyphs(text);
    if repeats {
        unit.truncate(period(&unit, Glyph::same));
    }
    spans(unit.into_iter().map(|glyph| (glyph, None)))
}
