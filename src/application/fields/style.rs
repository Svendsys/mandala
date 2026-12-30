// SPDX-License-Identifier: MPL-2.0

//! Style across the selection: `color`, `font` and `zoom`, applied to
//! every selected element whatever its kind — nodes, sections, paths
//! (connectors and links), labels and caps — and to a
//! selected range of a section's text ([`Selection::range`]).
//!
//! | Selected | `text` color | `border` color | `ring` color | font | zoom |
//! |---|---|---|---|---|---|
//! | a node | its text | its frame's | each ring's | its text | its window |
//! | a section | its text | — | — | its text | — |
//! | a range of a section | the spans in it | — | — | the spans in it | — |
//! | a connector or a link | its text | its text | — | its text | its window |
//! | a label or a cap | its text | its text | — | its text | — |
//!
//! **An element's text is the whole of it** ([`text`](super::text)):
//! what is given to the element is what every part of its text then has,
//! a part with a value of its own included, and a size keeps the text's
//! proportions. A selected range takes exactly what is given.
//!
//! `border` on a path, a label or a cap is `text`, as on
//! `main`, where each had one color. A key that reaches nothing selected
//! is refused, naming the key.
//!
//! [`Selection::range`]: crate::application::document::Selection::range

use baumhard::arena::NodeId;
use baumhard::document::element::{DocElement, DocKind};
use baumhard::document::ids::Document;
use baumhard::document::mutation::compose;
use baumhard::document::mutation::ops::{
    DocMutation, FrameOp, LabelOp, NodeOp, PathOp, RingOp, SectionOp, SpanOp, TextOp,
};
use baumhard::document::resolve::resolve_text;
use baumhard::document::values::{ColorRef, FontRef, FontSize, Rgba, Weight, ZoomWindow};

use super::{text, Groups, Steps};
use crate::application::document::selection::kind_of;
use crate::application::document::{MindMapDocument, Selection};
use crate::application::keybinds::{ColorAxis, ZoomBound};
use crate::application::view::inspect::children_of_kind;

/// `op` as the mutation of an element of `kind` that holds a text
/// style, or `None` for a kind that holds none of its own.
pub(crate) fn text_op(kind: DocKind, op: TextOp) -> Option<DocMutation> {
    Some(match kind {
        DocKind::Node => DocMutation::Node(NodeOp::Text(op)),
        DocKind::Section => DocMutation::Section(SectionOp::Text(op)),
        DocKind::Span => DocMutation::Span(SpanOp::Text(op)),
        DocKind::Frame => DocMutation::Frame(FrameOp::Text(op)),
        DocKind::Ring => DocMutation::Ring(RingOp::Text(op)),
        DocKind::Label => DocMutation::Label(LabelOp::Text(op)),
        DocKind::CapStart | DocKind::CapEnd => DocMutation::Cap(op),
        _ => return None,
    })
}

/// The selection's range, when it has one and its element is a section.
fn range(doc: &MindMapDocument) -> Option<(NodeId, usize, usize)> {
    range_of(doc.doc(), &doc.selection)
}

/// `selection`'s range, when it has one and its element is a section of
/// `doc`.
fn range_of(doc: &Document, selection: &Selection) -> Option<(NodeId, usize, usize)> {
    selection
        .range()
        .filter(|&(section, _, _)| kind_of(doc, section) == Some(DocKind::Section))
}

/// The frame of `node`, if it has one.
pub(crate) fn frame_of(doc: &Document, node: NodeId) -> Option<NodeId> {
    children_of_kind(doc, node, DocKind::Frame).next()
}

/// The steps that set color `axis` to `color` (`None` inherits) on
/// every selected element it reaches.
pub(crate) fn color(doc: &MindMapDocument, axis: ColorAxis, color: Option<ColorRef>) -> Steps {
    color_of(doc.doc(), &doc.selection, axis, color)
}

/// [`color`] on `selection` rather than the document's own: what the
/// color picker stages on the selection it was opened on (V1-C7), which
/// holds while it is open whatever selects something else.
pub(crate) fn color_of(
    d: &Document,
    selection: &Selection,
    axis: ColorAxis,
    color: Option<ColorRef>,
) -> Steps {
    let key: &'static str = axis.into();
    if let (ColorAxis::Text, Some((section, start, end))) = (axis, range_of(d, selection)) {
        return compose::style_range(d, section, start, end, vec![TextOp::SetColor(color)])
            .map_err(|e| e.to_string());
    }
    let mut reached = Vec::new();
    for id in selection.iter() {
        let Some(kind) = kind_of(d, id) else { continue };
        match (kind, axis) {
            (
                DocKind::Connector | DocKind::Link | DocKind::Label | DocKind::CapStart | DocKind::CapEnd,
                ColorAxis::Text | ColorAxis::Border,
            )
            | (DocKind::Node | DocKind::Section | DocKind::Span, ColorAxis::Text)
            | (DocKind::Frame | DocKind::Ring, ColorAxis::Border)
            | (DocKind::Ring, ColorAxis::Ring) => reached.push(id),
            (DocKind::Node, ColorAxis::Border) => reached.extend(frame_of(d, id)),
            (DocKind::Node | DocKind::Frame, ColorAxis::Ring) => reached.extend(rings_of(d, id)),
            _ => {}
        }
    }
    if reached.is_empty() {
        return Err(format!("color {key}: nothing selected takes a {key} color"));
    }
    text::restyle(d, &reached, Some(color), &Font::default()).map_err(|e| e.to_string())
}

/// The rings of `element`, a frame or a node with one.
fn rings_of(d: &Document, element: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    let frame = match kind_of(d, element) {
        Some(DocKind::Node) => frame_of(d, element),
        _ => Some(element),
    };
    frame
        .into_iter()
        .flat_map(|frame| children_of_kind(d, frame, DocKind::Ring))
}

/// The color `selection` is seen in on `axis`, as the document resolves
/// it: the first selected element's text ([`text::seen`]), or that of
/// the first letter of a selected range; a node's frame for its border,
/// and its first ring for its rings. `None` for an empty selection.
/// Read by the color picker alone, which the browser cannot open.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(crate) fn color_seen(d: &Document, selection: &Selection, axis: ColorAxis) -> Option<Rgba> {
    let first = selection.iter().next()?;
    if let (ColorAxis::Text, Some((section, start, _))) = (axis, range_of(d, selection)) {
        let at = compose::span_ranges(d, section)
            .into_iter()
            .find(|&(_, _, end)| start < end)
            .map_or(section, |(span, _, _)| span);
        return Some(resolve_text(d.tree(), at, &mut ()).color);
    }
    let owner = match (kind_of(d, first), axis) {
        (Some(DocKind::Node), ColorAxis::Border) => frame_of(d, first),
        (Some(DocKind::Node | DocKind::Frame), ColorAxis::Ring) => rings_of(d, first).next(),
        _ => None,
    };
    Some(text::seen(d, owner.unwrap_or(first)).color)
}

/// What a `font` line or Action sets: each field given, `None` inside
/// the field to inherit.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Font {
    pub family: Option<Option<FontRef>>,
    pub size: Option<Option<f32>>,
    pub weight: Option<Option<Weight>>,
    pub italic: Option<Option<bool>>,
}

impl Font {
    /// The text ops it makes, size in points, in the order the fields
    /// are listed.
    pub(crate) fn ops(&self) -> Vec<TextOp> {
        let mut ops = Vec::new();
        ops.extend(self.family.clone().map(TextOp::SetFont));
        ops.extend(self.size.map(|size| TextOp::SetSize(size.map(FontSize::Pt))));
        ops.extend(self.weight.map(TextOp::SetWeight));
        ops.extend(self.italic.map(TextOp::SetItalic));
        ops
    }
}

/// The steps that set `font` on every selected element.
pub(crate) fn font(doc: &MindMapDocument, font: Font) -> Steps {
    let d = doc.doc();
    if let Some((section, start, end)) = range(doc) {
        return compose::style_range(d, section, start, end, font.ops()).map_err(|e| e.to_string());
    }
    let reached: Vec<NodeId> = doc
        .selection
        .iter()
        .filter(|&id| {
            matches!(
                kind_of(d, id),
                Some(
                    DocKind::Node
                        | DocKind::Section
                        | DocKind::Span
                        | DocKind::Connector
                        | DocKind::Link
                        | DocKind::Label
                        | DocKind::CapStart
                        | DocKind::CapEnd
                )
            )
        })
        .collect();
    let steps = text::restyle(d, &reached, None, &font).map_err(|e| e.to_string())?;
    if steps.is_empty() {
        return Err("font: nothing selected takes these font fields".to_string());
    }
    Ok(steps)
}

/// The zoom window an element of `doc` holds now.
fn window_of(doc: &Document, id: NodeId) -> Option<ZoomWindow> {
    match doc.get(id) {
        Some(DocElement::Node(node)) => node.zoom,
        Some(DocElement::Connector(connector)) => connector.path.zoom,
        Some(DocElement::Link(link)) => link.path.zoom,
        _ => None,
    }
}

/// A change to zoom windows: each bound given is set, `None` inside
/// opening it; a bound not given keeps each element's own. Both opened
/// is no window.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Zoom {
    pub min: Option<Option<f32>>,
    pub max: Option<Option<f32>>,
}

impl Zoom {
    /// Both bounds opened: `zoom clear`.
    pub(crate) const CLEAR: Zoom = Zoom {
        min: Some(None),
        max: Some(None),
    };

    /// One bound, set to `value`.
    pub(crate) fn bound(bound: ZoomBound, value: Option<f32>) -> Zoom {
        match bound {
            ZoomBound::Min => Zoom {
                min: Some(value),
                ..Zoom::default()
            },
            ZoomBound::Max => Zoom {
                max: Some(value),
                ..Zoom::default()
            },
        }
    }
}

/// The steps that apply `change` to every selected node's and path's
/// zoom window, one walk per distinct window that results.
pub(crate) fn zoom(doc: &MindMapDocument, change: Zoom) -> Steps {
    let d = doc.doc();
    let mut groups = Groups::default();
    for id in doc.selection.iter() {
        let kind = kind_of(d, id);
        if !matches!(kind, Some(DocKind::Node | DocKind::Connector | DocKind::Link)) {
            continue;
        }
        let old = window_of(d, id).unwrap_or(ZoomWindow { min: None, max: None });
        let window = ZoomWindow {
            min: change.min.unwrap_or(old.min),
            max: change.max.unwrap_or(old.max),
        };
        let window = (window.min.is_some() || window.max.is_some()).then_some(window);
        // Keyed by the window's bits: elements whose windows are equal
        // share a walk.
        let bits = window.map(|w| (w.min.map(f32::to_bits), w.max.map(f32::to_bits)));
        groups.add(d, id, bits, || {
            vec![match kind {
                Some(DocKind::Node) => DocMutation::Node(NodeOp::SetZoom(window)),
                _ => DocMutation::Path(PathOp::SetZoom(window)),
            }]
        });
    }
    if groups.is_empty() {
        return Err("zoom: select a node, a connector or a link".to_string());
    }
    groups.steps(d)
}
