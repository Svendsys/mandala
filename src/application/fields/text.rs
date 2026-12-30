// SPDX-License-Identifier: MPL-2.0

//! **What a whole text is given** (#440): one rule for every verb,
//! Action, paste and picker that gives a color, a face, a size, a weight
//! or a slant to an element rather than to a range of its letters.
//!
//! | Element | Its text |
//! |---|---|
//! | a node | its sections and their spans |
//! | a section, a ring, a label, a cap | its spans |
//! | a connector, a link | its spans, and the `content` it draws with none |
//! | a frame, a span | itself |
//!
//! A node's frame and rings, and a path's label and caps, are texts of
//! their own, which [`restyle`] leaves alone. So is **an element that is
//! among those restyled inside another of them** — a selected section of
//! a selected node: it is counted and set for itself.
//!
//! **A color, a face, a weight or a slant is what the whole text then
//! has.** The element takes it, and what is inside gives up its own, so
//! it inherits what was given; clearing the field clears it inside as
//! well. The faces, weights and slants of a path have nowhere to be but
//! on its spans, which take them.
//!
//! **A size keeps the text's proportions.** The size most of its letters
//! have, the first of them at a tie, becomes the size asked for; every
//! other size in it is multiplied by the same factor, inside the
//! format's bounds. A text of one size takes the new one, and asking a
//! second time changes nothing. Clearing the size clears it inside.
//!
//! **Only the elements' own fields are read and written** — never what a
//! presentation, a hover or the theme gives them. And what is cleared is
//! not chosen by what is set now: the color picker computes a stage's
//! steps while the stage before it is applied, and that one is taken
//! back before they run.

use baumhard::arena::NodeId;
use baumhard::document::bounds::clamp_font_size_pt;
use baumhard::document::element::{DocElement, DocKind};
use baumhard::document::ids::Document;
use baumhard::document::mutation::error::MutationError;
use baumhard::document::mutation::ops::{DocMutation, PathOp, TextOp};
use baumhard::document::mutation::step::DocStep;
use baumhard::document::resolve::{resolve_text, ResolvedText};
use baumhard::document::values::{ColorRef, FontSize};
use baumhard::util::grapheme_chad::count_grapheme_clusters;
use rustc_hash::FxHashSet;

use super::style::{text_op, Font};
use super::Groups;
use crate::application::document::selection::kind_of;
use crate::application::view::inspect::children_of_kind;

/// What an element takes from [`restyle`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Part {
    /// It is one of those restyled: every field given.
    Whole,
    /// It is inside one: its own fields cleared, its size scaled.
    Inside,
    /// It is a span of a path: as [`Part::Inside`], but the face, the
    /// weight and the slant are set on it.
    OnPath,
}

impl Part {
    /// The mutations an element of `kind` takes for `color`, `font` and
    /// `size`, its own share of the font's.
    fn mutations(
        self,
        kind: DocKind,
        color: Option<Option<ColorRef>>,
        font: &Font,
        size: Option<Option<f32>>,
    ) -> Vec<DocMutation> {
        if matches!(kind, DocKind::Connector | DocKind::Link) {
            let size = size.map(PathOp::SetSize);
            let color = color.map(PathOp::SetColor);
            return size.into_iter().chain(color).map(DocMutation::Path).collect();
        }
        let mut font = font.clone();
        if self == Part::Inside {
            font.family = font.family.map(|_| None);
            font.weight = font.weight.map(|_| None);
            font.italic = font.italic.map(|_| None);
        }
        font.size = size;
        let color = color.map(|color| color.filter(|_| self == Part::Whole));
        font.ops()
            .into_iter()
            .chain(color.map(TextOp::SetColor))
            .filter_map(|op| text_op(kind, op))
            .collect()
    }
}

/// The steps that give the whole text of every one of `elements` the
/// `color` and the `font` ([module docs](self)); a field that is `None`
/// is not touched. Elements with no text style of their own are skipped,
/// and no field given is no step. One walk per element kind and distinct
/// value.
///
/// Cost: the elements' text when a size is given, and otherwise their
/// sections and spans.
pub(crate) fn restyle(
    doc: &Document,
    elements: &[NodeId],
    color: Option<Option<ColorRef>>,
    font: &Font,
) -> Result<Vec<DocStep>, MutationError> {
    let chosen: FxHashSet<NodeId> = elements.iter().copied().collect();
    let mut groups = Groups::default();
    for &element in elements {
        let Some(kind) = kind_of(doc, element) else { continue };
        let on_path = matches!(kind, DocKind::Connector | DocKind::Link);
        let parts = parts(doc, element, |id| chosen.contains(&id));
        let sizes = font.size.map(|asked| sizes(doc, &parts, asked));
        for (at, &(id, _)) in parts.iter().enumerate() {
            let part = match at {
                0 => Part::Whole,
                _ if on_path => Part::OnPath,
                _ => Part::Inside,
            };
            let size = sizes.as_ref().map(|sizes| sizes[at]);
            let kind = kind_of(doc, id).unwrap_or(kind);
            groups.add(doc, id, (part, size.map(|s| s.map(f32::to_bits))), || {
                part.mutations(kind, color, font, size)
            });
        }
    }
    groups.walks(doc)
}

/// `element` and what its text is made of, each after the one it
/// inherits from, whose index it is with; an element `apart` names is
/// left out with what is inside it. A node's sections come before all of
/// their spans, and each kind is in the document's order. O(the text's
/// sections and spans).
fn parts(doc: &Document, element: NodeId, apart: impl Fn(NodeId) -> bool) -> Vec<(NodeId, usize)> {
    let mut parts = vec![(element, 0)];
    let mut at = 0;
    while let Some(&(id, _)) = parts.get(at) {
        let holds = match kind_of(doc, id) {
            Some(DocKind::Node) => Some(DocKind::Section),
            Some(
                DocKind::Section
                | DocKind::Ring
                | DocKind::Label
                | DocKind::CapStart
                | DocKind::CapEnd
                | DocKind::Connector
                | DocKind::Link,
            ) => Some(DocKind::Span),
            _ => None,
        };
        if let Some(holds) = holds {
            let inside = children_of_kind(doc, id, holds).filter(|&child| !apart(child));
            parts.extend(inside.map(|child| (child, at)));
        }
        at += 1;
    }
    parts
}

/// The size, in points, that each of `parts` ([`parts`]) has of its own
/// once their text has the size `asked`: `None` inherits. The first takes
/// one unless `asked` clears it; the others keep having one where they
/// have one, unless it is the size they would inherit. O(the text).
fn sizes(doc: &Document, parts: &[(NodeId, usize)], asked: Option<f32>) -> Vec<Option<f32>> {
    let Some(asked) = asked else {
        return vec![None; parts.len()];
    };
    // Points in every element that reaches here; a ring's fraction is
    // not a font's size (`frame ring <i> size=`).
    let points = |size: FontSize| match size {
        FontSize::Pt(size) | FontSize::Rel(size) => size,
    };
    let now = |id| points(resolve_text(doc.tree(), id, &mut ()).size);
    // Each size with the letters that have it, in the order first met.
    let mut letters: Vec<(f32, usize)> = Vec::new();
    for &(id, _) in parts {
        let Some(DocElement::Span(span)) = doc.get(id) else { continue };
        let count = letters_in(&span.text);
        if count == 0 {
            continue;
        }
        let size = now(id);
        match letters.iter_mut().find(|(known, _)| *known == size) {
            Some((_, sum)) => *sum += count,
            None => letters.push((size, count)),
        }
    }
    let first = now(parts[0].0);
    let most = letters
        .iter()
        .copied()
        .reduce(|most, next| if next.1 > most.1 { next } else { most })
        .map_or(first, |(size, _)| size);
    let factor = asked / most;
    let scaled = |size: f32| match size == most {
        true => asked,
        false => clamp_font_size_pt(size * factor),
    };
    // The size of the element itself is one of the text's only where
    // letters have it; otherwise it is what is typed there next.
    let own = match letters.iter().any(|&(size, _)| size == first) {
        true => scaled(first),
        false => asked,
    };
    let mut drawn = vec![own];
    let mut sizes = vec![Some(own)];
    for &(id, from) in &parts[1..] {
        let own = doc
            .get(id)
            .and_then(DocElement::text_style)
            .and_then(|style| style.size)
            .map(|size| scaled(points(size)))
            .filter(|&size| size != drawn[from]);
        drawn.push(own.unwrap_or(drawn[from]));
        sizes.push(own);
    }
    sizes
}

/// The letters of `text`: its grapheme clusters that are not white
/// space. O(its length).
fn letters_in(text: &str) -> usize {
    text.split_whitespace().map(count_grapheme_clusters).sum()
}

/// What the text of `element` is seen in: the resolved style of its
/// first span with a letter in it, or its own when it has none — a
/// path's `content` draws with that. O(the text's sections and spans, and
/// the white space before that letter).
pub(crate) fn seen(doc: &Document, element: NodeId) -> ResolvedText {
    let first = parts(doc, element, |_| false)
        .into_iter()
        .map(|(id, _)| id)
        .find(|&id| matches!(doc.get(id), Some(DocElement::Span(span)) if !span.text.trim().is_empty()));
    resolve_text(doc.tree(), first.unwrap_or(element), &mut ())
}
