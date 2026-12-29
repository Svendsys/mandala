// SPDX-License-Identifier: MPL-2.0

//! What a document needs, as wasm32 limits a map by it
//! ([`MAX_MAP_COST`]): how many elements it holds and how many bytes of
//! text, and the one sum of both ([`Budget::cost`]).
//!
//! A load refuses a map past the limit; the writer refuses an edit that
//! would leave a document past it, so a browser that opened a map never
//! traps on editing it. The element count is the loader's own
//! (`format`'s builder counts each element it appends, and each
//! definition it reads): the writer starts from that count and moves it
//! by the elements each journal puts into the tree or takes out of it.
//! The text is every string an element holds — the span texts, and the
//! names, URLs, contents and fillers beside them
//! ([`text_bytes`](crate::document::writer::budget::text_bytes)) — moved
//! the same way. Neither is ever recounted by a walk after load.
//!
//! [`MAX_MAP_COST`]: crate::document::format::MAX_MAP_COST

use crate::document::element::{
    DefaultsData, DirectionalGlyphs, DocElement, FlowStyle, FrameData, FrameStyle, MapData, PaletteData,
    PortalEndData, PortalEndStyle, RingData, RingLayoutStyle, RingStyle, SpanData, TextStyle, ThemeData,
    ThemeVariant,
};
use crate::document::format::{WASM32_BYTES_PER_ELEMENT, WASM32_BYTES_PER_STRING_BYTE};
use crate::document::values::{FitMode, FontRef, LinkTarget, Sides};
use std::fmt;

/// How large a document is: what the limit on its memory is read from.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Budget {
    /// The elements in the tree, the map included, and the definitions
    /// beside it, as the loader counts them.
    pub elements: u64,
    /// The bytes of every string the elements in the tree hold.
    pub text: u64,
}

impl Budget {
    /// The memory the document needs in a browser, in bytes: loaded,
    /// projected and copied by the renderer. An estimate from the two
    /// counts and their measured costs, and what
    /// [`MAX_MAP_COST`](crate::document::format::MAX_MAP_COST) limits.
    /// O(1).
    pub fn cost(&self) -> u64 {
        let elements = self.elements.saturating_mul(WASM32_BYTES_PER_ELEMENT);
        elements.saturating_add(self.text.saturating_mul(WASM32_BYTES_PER_STRING_BYTE))
    }

    /// `element` entering the tree. O(its strings).
    pub(super) fn enter(&mut self, element: &DocElement) {
        self.elements = self.elements.saturating_add(1);
        self.text = self.text.saturating_add(text_bytes(element));
    }

    /// `element` leaving the tree. O(its strings).
    pub(super) fn leave(&mut self, element: &DocElement) {
        self.elements = self.elements.saturating_sub(1);
        self.text = self.text.saturating_sub(text_bytes(element));
    }
}

/// How a document past the limit is described to a person, by a load's
/// refusal and an edit's alike: what it holds, what that needs, and what
/// the browser allows. The need is rounded up and the limit down, so the
/// first always reads as the larger.
pub(crate) fn write_over(f: &mut fmt::Formatter<'_>, budget: &Budget, max: u64) -> fmt::Result {
    write!(
        f,
        "{} elements (nodes, labels, links and so on) and {} of text, \
         which needs about {} of memory. The browser allows {}.",
        grouped(budget.elements),
        size_up(budget.text),
        size_up(budget.cost()),
        size_down(max),
    )
}

const KB: u64 = 1024;
const MB: u64 = 1024 * KB;

/// `bytes` as a person reads a size, rounded up: `900 bytes`, `12 KB`,
/// `2,048 MB`.
pub(crate) fn size_up(bytes: u64) -> String {
    size(bytes, bytes.div_ceil(unit(bytes)))
}

/// [`size_up`], rounded down.
pub(crate) fn size_down(bytes: u64) -> String {
    size(bytes, bytes / unit(bytes))
}

/// The unit `bytes` is shown in.
fn unit(bytes: u64) -> u64 {
    match bytes {
        MB.. => MB,
        KB.. => KB,
        _ => 1,
    }
}

/// `count` of `bytes`' [`unit()`]s, with the unit's name.
fn size(bytes: u64, count: u64) -> String {
    let name = match unit(bytes) {
        MB => "MB",
        KB => "KB",
        _ => "bytes",
    };
    format!("{} {name}", grouped(count))
}

/// `n` with a comma between each three digits: `262,145`.
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// The bytes of every string `element` holds: the installed font family
/// its text style names, a span's text and URL, the
/// map's name, the theme's variable and variant names, a palette's name,
/// a path's or a portal end's content, a fit mode's filler — on the
/// element and, for the defaults, in every style they carry. Every
/// struct that holds a string is taken apart field by field, with no
/// rest pattern, so a string field added to one is a compile error here.
///
/// O(the element's strings); reads lengths only.
pub fn text_bytes(element: &DocElement) -> u64 {
    element.text_style().map_or(0, text_style) + strings(element)
}

/// [`text_bytes`] but for the installed font family the element's own text
/// style names, which [`text_style`] counts.
fn strings(element: &DocElement) -> u64 {
    match element {
        // The definitions are counted as elements by the loader, and their
        // text is not counted: a font family's name is all that changes in
        // them.
        DocElement::Map(MapData {
            name,
            background: _,
            definitions: _,
        }) => len(name),
        DocElement::Theme(ThemeData {
            variables,
            variants,
            active: _,
        }) => {
            let variables: u64 = variables.iter().map(|name| len(name.as_str())).sum();
            let variants: u64 = variants
                .iter()
                .map(|ThemeVariant { name, values: _ }| len(name))
                .sum();
            variables + variants
        }
        DocElement::Palette(PaletteData { name, groups: _ }) => len(name.as_str()),
        DocElement::Defaults(defaults) => {
            let DefaultsData {
                node,
                section,
                frame,
                ring,
                connector,
                link,
                label,
                portal_end,
                span,
                portal_beyond: _,
            } = &**defaults;
            text_style(&node.text)
                + text_style(section)
                + text_style(&frame.text)
                + text_style(&ring.text)
                + text_style(&label.text)
                + text_style(span)
                + frame_style(frame)
                + ring_style(ring)
                + flow(connector)
                + flow(link)
                + portal_end_style(portal_end)
        }
        DocElement::Span(SpanData { text, style: _, link }) => {
            len(text)
                + match link {
                    Some(LinkTarget::Url(url)) => len(url),
                    Some(LinkTarget::Verb(_)) | None => 0,
                }
        }
        DocElement::Frame(FrameData { style }) => frame_style(style),
        DocElement::Ring(RingData {
            channel: _,
            style,
            directional,
        }) => ring_style(style) + directional.as_deref().map_or(0, directional_glyphs),
        DocElement::Connector(connector) => flow(&connector.path.flow),
        DocElement::Link(link) => flow(&link.path.flow),
        DocElement::PortalEnd(PortalEndData { end: _, style }) => portal_end_style(style),
        DocElement::Section(_)
        | DocElement::CapStart(_)
        | DocElement::CapEnd(_)
        | DocElement::Label(_)
        | DocElement::Node(_) => 0,
    }
}

/// A text style's strings: the installed font family it names (#329), by
/// its name's length; a compiled face holds none. The name is shared
/// between the elements of a load that name it, so this counts it once
/// for each — an upper bound, as the budget wants.
fn text_style(style: &TextStyle) -> u64 {
    let TextStyle {
        font,
        size: _,
        color: _,
        weight: _,
        italic: _,
    } = style;
    font.as_ref()
        .and_then(FontRef::installed)
        .map_or(0, |family| len(family.as_str()))
}

/// A string's length in bytes.
fn len(text: &str) -> u64 {
    u64::try_from(text.len()).unwrap_or(u64::MAX)
}

/// A fit mode's filler.
fn fit(mode: &Option<FitMode>) -> u64 {
    match mode {
        Some(FitMode::Once { filler: Some(filler) }) => len(filler),
        Some(FitMode::Once { filler: None } | FitMode::Repeat | FitMode::Spread | FitMode::Fit { .. })
        | None => 0,
    }
}

fn flow(style: &FlowStyle) -> u64 {
    let FlowStyle {
        fit: mode,
        spacing: _,
        size: _,
        color: _,
        content,
    } = style;
    fit(mode) + content.as_deref().map_or(0, len)
}

fn frame_style(style: &FrameStyle) -> u64 {
    let FrameStyle {
        visible: _,
        start: _,
        direction: _,
        fit: mode,
        gap: _,
        inset: _,
        ring_layout,
        text: _,
    } = style;
    fit(mode) + ring_layout_style(ring_layout)
}

fn ring_style(style: &RingStyle) -> u64 {
    let RingStyle {
        fit: mode,
        ring_layout,
        text: _,
    } = style;
    fit(mode) + ring_layout_style(ring_layout)
}

/// A ring's glyphs by direction (#324): their texts.
fn directional_glyphs(glyphs: &DirectionalGlyphs) -> u64 {
    let DirectionalGlyphs { vertical, corners } = glyphs;
    vertical.as_deref().map_or(0, len) + corners.iter().flatten().map(|c| len(c)).sum::<u64>()
}

/// A ring's layout: its `sides` ornament's text (#291).
fn ring_layout_style(style: &RingLayoutStyle) -> u64 {
    let RingLayoutStyle {
        span: _,
        sides,
        spacing: _,
    } = style;
    match sides {
        Some(Sides::On { content, color: _ }) => len(content),
        Some(Sides::Off) | None => 0,
    }
}

fn portal_end_style(style: &PortalEndStyle) -> u64 {
    let PortalEndStyle {
        border_t: _,
        offset: _,
        color: _,
        size: _,
        content,
    } = style;
    content.as_deref().map_or(0, len)
}
