// SPDX-License-Identifier: MPL-2.0

//! What the rings of the selected nodes' frames are drawn with, and
//! where each value comes from (`frame show`; #255, ruling B75.2).
//!
//! The document keeps a value only where it was set, and
//! `document::resolve` answers with the value alone. [`show`] walks the
//! same tiers in the same order — for a ring its own style, its frame's,
//! its node's text for the font, the palette for the color, the map's
//! defaults, the built-in ones — and keeps the tier that answered
//! ([`Tier`]). `test_every_tier_answers_as_the_resolver_does` holds the
//! two walks to one answer.

use std::collections::VecDeque;

use baumhard::arena::NodeId;
use baumhard::document::bounds::check_ornament;
use baumhard::document::defaults::BUILT_IN;
use baumhard::document::element::{
    DefaultsData, DirectionalGlyphs, DocElement, DocKind, FrameStyle, PaletteGroup, RingStyle, SpanData,
};
use baumhard::document::format;
use baumhard::document::ids::{palette, Document};
use baumhard::document::resolve::{resolve_frame, resolve_ring};
use baumhard::document::values::{
    ColorRef, FitMode, FontRef, FontSize, PaletteField, PlainColor, Rgba, Sides, VarId,
};
use baumhard::util::grapheme_chad::take_graphemes;

use super::ring_colors::draws;
use super::values;
use crate::application::document::MindMapDocument;
use crate::application::view::inspect::{children_of_kind, element_text};

/// The glyphs of a ring's text one line prints.
const MAX_TEXT: usize = 60;
/// The values one line prints: a ring whose spans differ has several.
const MAX_VALUES: usize = 8;

/// Where a value of a ring comes from, nearest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tier {
    /// A span of the ring's text.
    Spans,
    /// The ring.
    Ring,
    /// Its frame.
    Frame,
    /// The text style of the node, which gives a ring its font alone.
    Node,
    /// The palette that colors the node.
    Palette,
    /// The map's defaults, for a ring's text, a frame's or any text's.
    Defaults,
    /// `BUILT_IN`: nothing in the map says.
    BuiltIn,
}

impl Tier {
    /// The words a line names it by.
    fn words(self) -> &'static str {
        match self {
            Tier::Spans => "its spans",
            Tier::Ring => "the ring",
            Tier::Frame => "the frame",
            Tier::Node => "the node's text",
            Tier::Palette => "the palette",
            Tier::Defaults => "the map's defaults",
            Tier::BuiltIn => "built in",
        }
    }
}

/// What a color at some tier is read through on its way to a value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Through {
    /// The theme variable that holds the value.
    var: Option<VarId>,
    /// Whether a color set elsewhere names a field of the palette.
    palette: bool,
}

/// One value with where it comes from, as a line prints them.
type Sourced = (String, String);

/// One ring with every element its values may come from.
struct Tiers<'a> {
    doc: &'a Document,
    ring: &'a RingStyle,
    frame: &'a FrameStyle,
    node_font: Option<&'a FontRef>,
    /// The palette group that colors the node, if one does.
    group: Option<&'a PaletteGroup>,
    defaults: &'a DefaultsData,
}

impl<'a> Tiers<'a> {
    /// The tiers of ring `id`; `None` for an id that is not a ring of a
    /// frame of a node. O(the climb to the node's palette).
    fn of(doc: &'a Document, id: NodeId) -> Option<Self> {
        let DocElement::Ring(ring) = doc.get(id)? else {
            return None;
        };
        let DocElement::Frame(frame) = doc.get(doc.parent(id)?)? else {
            return None;
        };
        let node = doc.owning_node(id)?;
        let DocElement::Node(data) = doc.get(node)? else {
            return None;
        };
        Some(Tiers {
            doc,
            ring: &ring.style,
            frame: &frame.style,
            node_font: data.style.text.font.as_ref(),
            group: palette_group(doc, node),
            defaults: doc.defaults(),
        })
    }

    /// The first tier of `own` — the ring's value and the frame's — and
    /// `defaults` that sets one, else the built-in value.
    fn first<T>(own: [Option<T>; 2], defaults: [Option<T>; 2], built_in: T) -> (T, Tier) {
        let [ring, frame] = own;
        let set = ring.map(|value| (value, Tier::Ring));
        set.or_else(|| frame.map(|value| (value, Tier::Frame)))
            .or_else(|| {
                let value = defaults.into_iter().flatten().next()?;
                Some((value, Tier::Defaults))
            })
            .unwrap_or((built_in, Tier::BuiltIn))
    }

    fn fit(&self) -> (FitMode, Tier) {
        Self::first(
            [self.ring.fit.clone(), self.frame.fit.clone()],
            [self.defaults.ring.fit.clone(), self.defaults.frame.fit.clone()],
            BUILT_IN.frame.fit,
        )
    }

    fn spacing(&self) -> (f32, Tier) {
        Self::first(
            [self.ring.ring_layout.spacing, self.frame.ring_layout.spacing],
            [
                self.defaults.ring.ring_layout.spacing,
                self.defaults.frame.ring_layout.spacing,
            ],
            BUILT_IN.frame.spacing,
        )
    }

    fn size(&self) -> (FontSize, Tier) {
        Self::first(
            [self.ring.text.size, self.frame.text.size],
            [self.defaults.ring.text.size, self.defaults.frame.text.size],
            BUILT_IN.ring.text.size,
        )
    }

    /// The font of `span`, or of a ring that has none.
    fn font(&self, span: Option<&SpanData>) -> (FontRef, Tier) {
        let defaults = self.defaults;
        [
            (span.and_then(|span| span.style.font.as_ref()), Tier::Spans),
            (self.ring.text.font.as_ref(), Tier::Ring),
            (self.frame.text.font.as_ref(), Tier::Frame),
            (self.node_font, Tier::Node),
            (span.and(defaults.span.font.as_ref()), Tier::Defaults),
            (defaults.ring.text.font.as_ref(), Tier::Defaults),
            (defaults.frame.text.font.as_ref(), Tier::Defaults),
            (defaults.node.text.font.as_ref(), Tier::Defaults),
        ]
        .into_iter()
        .find_map(|(font, tier)| Some((font?.clone(), tier)))
        .unwrap_or((BUILT_IN.ring.text.font, Tier::BuiltIn))
    }

    /// The color of `span`, or of a ring that has none. A color that
    /// names a variable the theme lacks, or a palette nothing binds,
    /// sets nothing.
    fn color(&self, span: Option<&SpanData>) -> (Rgba, Tier, Through) {
        let defaults = self.defaults;
        let own = [
            (span.and_then(|span| span.style.color), Tier::Spans),
            (self.ring.text.color, Tier::Ring),
            (self.frame.text.color, Tier::Frame),
        ];
        let mapped = [
            (defaults.ring.text.color, Tier::Defaults),
            (defaults.frame.text.color, Tier::Defaults),
        ];
        let read = |(color, tier): (Option<ColorRef>, Tier)| {
            let (rgba, through) = self.read(color?)?;
            Some((rgba, tier, through))
        };
        own.into_iter()
            .find_map(read)
            .or_else(|| {
                let (rgba, through) = self.read(ColorRef::Palette(PaletteField::Frame))?;
                let through = Through {
                    palette: false,
                    ..through
                };
                Some((rgba, Tier::Palette, through))
            })
            .or_else(|| mapped.into_iter().find_map(read))
            .unwrap_or((BUILT_IN.ring.text.color, Tier::BuiltIn, Through::default()))
    }

    /// The sides ornament, where it comes from, and its color with where
    /// that comes from: the ring's when it has none of its own. Unset at
    /// every tier, a `once` filler is the sides. `None` for none.
    fn sides(&self) -> Option<(String, Tier, (Rgba, Tier, Through))> {
        let defaults = self.defaults;
        let built_in = BUILT_IN.frame.sides;
        let (set, tier) = Self::first(
            [
                self.ring.ring_layout.sides.as_ref(),
                self.frame.ring_layout.sides.as_ref(),
            ],
            [
                defaults.ring.ring_layout.sides.as_ref(),
                defaults.frame.ring_layout.sides.as_ref(),
            ],
            &built_in,
        );
        let (content, color, tier) = match (set, tier, self.fit()) {
            (_, Tier::BuiltIn, (FitMode::Once { filler: Some(filler) }, from)) => (filler, None, from),
            (Sides::On { content, color }, ..) => (content.clone(), *color, tier),
            (Sides::Off, ..) => return None,
        };
        check_ornament(&content).ok()?;
        let color = match color.and_then(|color| self.read(color)) {
            Some((rgba, through)) => (rgba, tier, through),
            None => self.color(None),
        };
        Some((content, tier, color))
    }

    /// The value of `color`, and what it is read through; `None` for one
    /// that names what the map does not have.
    fn read(&self, color: ColorRef) -> Option<(Rgba, Through)> {
        let (plain, palette) = match color {
            ColorRef::Rgba(rgba) => (PlainColor::Rgba(rgba), false),
            ColorRef::Var(var) => (PlainColor::Var(var), false),
            ColorRef::Palette(field) => {
                let group = self.group?;
                let plain = match field {
                    PaletteField::Frame => group.frame,
                    PaletteField::Text => group.text,
                    PaletteField::Title => group.title.unwrap_or(group.text),
                };
                (plain, true)
            }
        };
        let theme = self.doc.theme();
        Some(match plain {
            PlainColor::Rgba(rgba) => (rgba, Through { var: None, palette }),
            PlainColor::Var(var) => {
                let variant = theme.variants.get(usize::from(theme.active))?;
                let rgba = *variant.values.get(usize::from(var.0))?;
                (
                    rgba,
                    Through {
                        var: Some(var),
                        palette,
                    },
                )
            }
        })
    }

    /// Where a color comes from, in words: `the theme's `ink`, set by
    /// the ring`.
    fn color_source(&self, tier: Tier, through: Through) -> String {
        let var = through
            .var
            .and_then(|var| self.doc.theme().variables.get(usize::from(var.0)));
        let mut source = String::new();
        if let Some(name) = var {
            source.push_str(&format!("the theme's `{name}`, set by "));
        }
        if through.palette {
            source.push_str("the palette, set by ");
        }
        source.push_str(tier.words());
        source
    }
}

/// The palette group that colors `node`: of the palette bound nearest
/// above it, the group as many levels in as the node is below, at most
/// the last. O(the climb).
fn palette_group(doc: &Document, node: NodeId) -> Option<&PaletteGroup> {
    let (mut at, mut steps) = (node, 0usize);
    loop {
        let DocElement::Node(data) = doc.get(at)? else {
            return None;
        };
        if let Some(id) = data.palette {
            let groups = &palette(doc.tree(), id)?.groups;
            return groups.get(steps.min(groups.len().checked_sub(1)?));
        }
        at = doc.parent(at)?;
        steps += 1;
    }
}

/// The fit ring `ring` is drawn with when it sets none of its own.
pub(super) fn inherited_fit(doc: &Document, ring: NodeId) -> FitMode {
    let Some(tiers) = Tiers::of(doc, ring) else {
        return BUILT_IN.frame.fit;
    };
    let bare = RingStyle {
        fit: None,
        ..tiers.ring.clone()
    };
    Tiers { ring: &bare, ..tiers }.fit().0
}

/// `values` as one line prints them: each once, in the order they come,
/// what neighbors share a source said once, at most [`MAX_VALUES`].
fn line(name: &str, values: impl IntoIterator<Item = Sourced>) -> String {
    let mut kept: Vec<Sourced> = Vec::new();
    let mut more = false;
    for value in values {
        if kept.contains(&value) {
            continue;
        }
        if kept.len() == MAX_VALUES {
            more = true;
            break;
        }
        kept.push(value);
    }
    let mut out = format!("  {name}: ");
    let mut kept = VecDeque::from(kept);
    while let Some((value, source)) = kept.pop_front() {
        out.push_str(&value);
        match kept.front() {
            Some((_, next)) if *next == source => {}
            _ => out.push_str(&format!(" ({source})")),
        }
        if !kept.is_empty() || more {
            out.push_str(", ");
        }
    }
    if more {
        out.push('…');
    }
    out
}

/// The lines of ring `ring`, under `heading`. O(its spans).
fn ring_lines(doc: &Document, ring: NodeId, heading: String, out: &mut Vec<String>) {
    let Some(tiers) = Tiers::of(doc, ring) else {
        return;
    };
    out.push(heading);
    let own = |value: String| (value, Tier::Ring.words().to_string());
    let paint =
        |(rgba, tier, through): (Rgba, Tier, Through)| (format::hex(rgba), tiers.color_source(tier, through));
    let (fit, _) = tiers.fit();
    let (directional, sides) = match fit {
        FitMode::Repeat => (resolve_ring(doc.tree(), ring, &mut ()).directional, None),
        _ => (DirectionalGlyphs::default(), tiers.sides()),
    };
    let text = element_text(doc, ring);
    let mut said = if text.is_empty() {
        "  text: none".to_string()
    } else {
        let (shown, cut) = take_graphemes(&text, MAX_TEXT);
        line(
            "text",
            [own(format!("\"{shown}{}\"", if cut { "…" } else { "" }))],
        )
    };
    if !draws(&text) {
        said.push_str(match (&directional.vertical, &directional.corners, &sides) {
            (Some(_), ..) => "; its vertical text is laid all round",
            (None, Some(_), _) => "; its corners alone draw, where the outline turns as a box",
            (None, None, Some(_)) => "; the ring draws nothing, its sides included",
            (None, None, None) => "; the ring draws nothing",
        });
    }
    out.push(said);
    if let Some(vertical) = directional.vertical {
        out.push(line(
            "vertical",
            [own(format!("\"{vertical}\"")), paint(tiers.color(None))],
        ));
    }
    if let Some(corners) = directional.corners {
        let corners = format!("\"{}\"", corners.join(" "));
        out.push(line("corners", [own(corners), paint(tiers.color(None))]));
    }
    if let Some((content, tier, color)) = sides {
        let content = (format!("\"{content}\""), tier.words().to_string());
        out.push(line("sides", [content, paint(color)]));
    }

    let spans: Vec<Option<&SpanData>> = children_of_kind(doc, ring, DocKind::Span)
        .filter_map(|id| match doc.get(id) {
            Some(DocElement::Span(span)) => Some(Some(span)),
            _ => None,
        })
        .collect();
    let spans = if spans.is_empty() { vec![None] } else { spans };
    let plain = |value: String, tier: Tier| (value, tier.words().to_string());
    out.push(line(
        "font",
        spans.iter().map(|span| {
            let (font, tier) = tiers.font(*span);
            plain(font.family().unwrap_or("the default face").to_string(), tier)
        }),
    ));
    let (size, tier) = tiers.size();
    let size = match size {
        FontSize::Rel(size) => size.to_string(),
        FontSize::Pt(size) => format!("{size} pt"),
    };
    out.push(line("size", [plain(size, tier)]));
    out.push(line("color", spans.iter().map(|span| paint(tiers.color(*span)))));
    let (fit, tier) = tiers.fit();
    out.push(line("fit", [plain(values::fit_text(&fit), tier)]));
    let (spacing, tier) = tiers.spacing();
    out.push(line("spacing", [plain(spacing.to_string(), tier)]));
}

/// `frame show`: for each ring of the selected nodes' frames, outermost
/// first, its text, font, size, color, fit and spacing as drawn, each
/// with where it comes from. A ring is named by the index `frame ring`
/// takes, which counts from the innermost, and by its node when several
/// have a frame. The texts it draws besides its own have a line each,
/// with their color: `vertical` and `corners` where it repeats, `sides`
/// where it does not. A ring that draws nothing says so. The font and the color of a ring whose spans differ
/// are listed. Refused when no selected node has a frame.
///
/// Cost: O(the rings' spans), and for each ring the climb to the node's
/// palette.
pub(crate) fn show(doc: &MindMapDocument) -> Result<Vec<String>, String> {
    let d = doc.doc();
    let frames = super::frame::frames(doc)?;
    let several = frames.len() > 1;
    let mut lines = Vec::new();
    for frame in frames {
        let of = match d.owning_node(frame).and_then(|node| d.get(node)) {
            Some(DocElement::Node(data)) if several => format!("node {}, ", data.ident.0),
            _ => String::new(),
        };
        let hidden = match resolve_frame(d.tree(), frame, &mut ()).visible {
            true => "",
            false => " (hidden: the frame is off)",
        };
        let rings: Vec<NodeId> = children_of_kind(d, frame, DocKind::Ring).collect();
        if rings.is_empty() {
            lines.push(format!("{of}frame: no rings"));
        }
        for (index, &ring) in rings.iter().enumerate().rev() {
            ring_lines(d, ring, format!("{of}frame ring {index}{hidden}"), &mut lines);
        }
    }
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use baumhard::document::ids::NodeIdent;
    use baumhard::document::resolve::resolve_text;
    use baumhard::document::writer::DEFAULT_HISTORY_LIMIT;
    use baumhard::font::fonts::{loaded_families, FamilySource};

    use super::*;

    /// The elements that can set a value of a ring, nearest first: the
    /// keys the test gives each, and the tier it is. `defaults.span` is
    /// the nearest default for a font and none for a color.
    const TIERS: [(&str, Tier); 9] = [
        ("span", Tier::Spans),
        ("ring", Tier::Ring),
        ("frame", Tier::Frame),
        ("node", Tier::Node),
        ("palette", Tier::Palette),
        ("defaults.span", Tier::Defaults),
        ("defaults.ring", Tier::Defaults),
        ("defaults.frame", Tier::Defaults),
        ("defaults.node", Tier::Defaults),
    ];

    /// A map of one node with one ring of one span, where exactly the
    /// tiers whose bit `set` holds give a value, each one of its own.
    fn map(set: usize, families: &[&str]) -> String {
        let keys = |tier: &str| {
            let at = TIERS.iter().position(|(name, _)| *name == tier).expect("a tier");
            let n = at + 1;
            let font = format!(r#""font": "{}""#, families[at]);
            let color = format!(r##""color": "#0000{n:02x}""##);
            let layout =
                format!(r#""size": 0.{n}, "spacing": {n}.0, "fit": {{"once": {{"filler": "{n}"}}}}"#);
            let sides = format!(r##""sides": {{"content": "s{n}", "color": "#00{n:02x}00"}}"##);
            match tier {
                _ if set & (1 << at) == 0 => String::new(),
                "span" => format!(", {font}, {color}"),
                "palette" => r#", "palette": "p""#.to_string(),
                "node" | "defaults.node" | "defaults.span" => format!(", {font}"),
                _ => format!(", {font}, {color}, {layout}, {sides}"),
            }
        };
        let object = |tier: &str| format!("{{{}}}", keys(tier).trim_start_matches(", "));
        format!(
            r##"{{"format": 1, "name": "t",
                "palettes": {{"p": [{{"frame": "#000005", "text": "#ffffff"}}]}},
                "defaults": {{"span": {}, "ring": {}, "frame": {}, "node": {}}},
                "nodes": [{{"id": 1, "position": [0.0, 0.0]{}{},
                    "frame": {{"rings": [{{"spans": [{{"text": "a"{}}}]{}}}]{}}}}}]}}"##,
            object("defaults.span"),
            object("defaults.ring"),
            object("defaults.frame"),
            object("defaults.node"),
            keys("node"),
            keys("palette"),
            keys("span"),
            keys("ring"),
            keys("frame"),
        )
    }

    /// **The tiers `frame show` walks answer with the values the ring is
    /// drawn with**: for every set of the nine tiers, each giving values
    /// no other gives, the walk's font, size, color, fit, spacing and sides
    /// are the resolver's, and the tier it names is the one that gave them.
    ///
    /// Controls (each seen red, then reverted): the palette after the
    /// defaults; the node's font passed over; `defaults.span` passed
    /// over; the frame's defaults before the ring's; `defaults.ring`'s sides
    /// passed over; the ring's color for the sides'; a tier misnamed.
    #[test]
    fn test_every_tier_answers_as_the_resolver_does() {
        let loaded = loaded_families();
        let families: Vec<&str> = loaded
            .iter()
            .filter(|family| family.source != FamilySource::Installed)
            .map(|family| family.name.as_str())
            .filter(|name| format::font(name).is_ok() && !name.contains(['"', '\\']))
            .take(TIERS.len())
            .collect();
        assert_eq!(families.len(), TIERS.len(), "a family of its own for each tier");
        for set in 0..1usize << TIERS.len() {
            let json = map(set, &families);
            let doc = MindMapDocument::from_json_str(&json, None, DEFAULT_HISTORY_LIMIT)
                .unwrap_or_else(|e| panic!("{json}: {e:?}"));
            let d = doc.doc();
            let node = d.node_by_ident(NodeIdent(1)).expect("the node");
            let frame = children_of_kind(d, node, DocKind::Frame).next().expect("a frame");
            let ring = children_of_kind(d, frame, DocKind::Ring).next().expect("a ring");
            let span = children_of_kind(d, ring, DocKind::Span).next().expect("a span");
            let Some(DocElement::Span(data)) = d.get(span) else {
                panic!("a span");
            };
            let tiers = Tiers::of(d, ring).expect("the ring's tiers");
            // The nearest tier of `of` that is set.
            let nearest = |of: &[&str]| {
                let mut each = TIERS.iter().enumerate();
                each.find(|(at, (name, _))| set & (1 << at) != 0 && of.contains(name))
                    .map_or(Tier::BuiltIn, |(_, (_, tier))| *tier)
            };
            let all: Vec<&str> = TIERS.iter().map(|(name, _)| *name).collect();
            let fonts: Vec<&str> = all.iter().copied().filter(|name| *name != "palette").collect();
            let layout = ["ring", "frame", "defaults.ring", "defaults.frame"];
            let colors = [
                "span",
                "ring",
                "frame",
                "palette",
                "defaults.ring",
                "defaults.frame",
            ];

            let drawn = resolve_text(d.tree(), span, &mut ());
            let laid = resolve_ring(d.tree(), ring, &mut ());
            assert_eq!(tiers.font(Some(data)), (drawn.font, nearest(&fonts)), "{json}");
            let (color, tier, through) = tiers.color(Some(data));
            assert_eq!((color, tier), (drawn.color, nearest(&colors)), "{json}");
            assert_eq!(through, Through::default(), "{json}");
            assert_eq!(tiers.size(), (drawn.size, nearest(&layout)), "{json}");
            assert_eq!(tiers.fit(), (laid.fit, nearest(&layout)), "{json}");
            assert_eq!(tiers.spacing(), (laid.spacing, nearest(&layout)), "{json}");
            let sides = tiers.sides().map(|(content, tier, (color, from, _))| {
                assert_eq!((tier, from), (nearest(&layout), nearest(&layout)), "{json}");
                (content, color)
            });
            let laid = laid.sides.map(|sides| (sides.content, sides.color));
            assert_eq!(sides, laid, "{json}");

            // A ring of no span: the ring's own text style.
            let drawn = resolve_text(d.tree(), ring, &mut ());
            let bare = ["span", "defaults.span"];
            let fonts: Vec<&str> = fonts.into_iter().filter(|name| !bare.contains(name)).collect();
            assert_eq!(tiers.font(None), (drawn.font, nearest(&fonts)), "{json}");
            let (color, tier, _) = tiers.color(None);
            assert_eq!((color, tier), (drawn.color, nearest(&colors[1..])), "{json}");
        }
    }
}
