// SPDX-License-Identifier: MPL-2.0

//! Field editing II (V1-C6, #247): the paths between nodes — a node's
//! connector, the line to its parent, and its links — their caps and
//! labels, and whether each is drawn as a far line (design §5.1, §5.6,
//! §6.1, D8, D13, D22, D34).
//!
//! **What each edit reaches.** Nodes, connectors and links are what can
//! be selected (`document::selection`); a cap and a label are reached through the path that holds them.
//!
//! | Edit | Reaches |
//! |---|---|
//! | [`set`], [`geometry`], [`caps`], [`far`] | the selected connectors and links |
//! | [`label`], [`delete_label`] | the labels of the selected connectors and links |
//!
//! An edit whose selection reaches nothing it edits is refused, naming
//! what to select.
//!
//! **Content is text** (D8): what a path or a cap draws is its spans, or its `content` when it has none. Width and line style
//! are content and size (D13): a dotted line is `content="·"`, a heavy
//! one `content="━"`. There are no presets.
//!
//! **Geometry** (D34): a path is the default curve between its two ends,
//! or passes through its control points, or is `straight`, one segment
//! from side midpoint to side midpoint. [`Geometry::Straight`] makes it
//! straight, which drops its points; [`Geometry::Curve`] makes it the
//! default curve again, its points cleared; [`Geometry::Reset`] gives
//! back every field a path inherits, and its geometry and anchors, but
//! keeps what it holds — its spans, caps and label — and whether it is
//! drawn, whether it is drawn as a far line and the zoom it draws in,
//! which are `path visible=`, `path far` and `zoom`'s.
//!
//! **A size and a color are the whole text's** ([`text`]):
//! a span of the path with a color of its own gives it up, and a size
//! keeps the proportions its spans have. Its caps and its label are texts
//! of their own.

use baumhard::arena::NodeId;
use baumhard::document::element::{CapData, DocElement, DocKind, LabelData, LabelStyle, SpanData};
use baumhard::document::ids::Document;
use baumhard::document::mutation::compose;
use baumhard::document::mutation::ops::{DocMutation, LabelOp, PathOp};
use baumhard::document::values::{Anchor, ColorRef, FitMode};
use baumhard::engine::structure::Subtree;

use super::section::plain;
use super::style::Font;
use super::{text, Groups, Steps};
use crate::application::document::selection::kind_of;
use crate::application::document::MindMapDocument;
use crate::application::view::handles::{is_path, path_data};
use crate::application::view::inspect::children_of_kind;

/// The selected connectors and links, in selection order, or the refusal
/// `verb` answers with when there is none.
fn paths(doc: &MindMapDocument, verb: &str) -> Result<Vec<NodeId>, String> {
    let d = doc.doc();
    let paths: Vec<NodeId> = doc.selection.iter().filter(|&id| is_path(d, id)).collect();
    if paths.is_empty() {
        return Err(format!("{verb}: select a connector or a link"));
    }
    Ok(paths)
}

/// The steps that set `mutations` on every one of `paths`: one walk per
/// kind among them (connectors, links).
fn on_paths(doc: &Document, paths: &[NodeId], mutations: Vec<DocMutation>) -> Steps {
    let mut groups = Groups::default();
    for &path in paths {
        groups.add(doc, path, (), || mutations.clone());
    }
    groups.steps(doc)
}

/// What `path <key>=<value> …` sets on each selected path: each field
/// given, `None` inside it to inherit.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct PathFields {
    /// The text it draws when it has no spans.
    pub content: Option<Option<String>>,
    pub fit: Option<Option<FitMode>>,
    /// The extra space between its glyphs.
    pub spacing: Option<Option<f32>>,
    /// Its text size, in points.
    pub size: Option<Option<f32>>,
    pub color: Option<Option<ColorRef>>,
    /// Where it attaches at its start and at its end.
    pub anchors: Option<(Anchor, Anchor)>,
    /// How often it crosses the lines beside it.
    pub crossings: Option<u8>,
    /// Whether it is drawn.
    pub visible: Option<bool>,
}

impl PathFields {
    /// The ops it makes on the path itself, in the order its fields are
    /// listed: every field but the size and the color, its text's.
    fn ops(&self) -> Vec<DocMutation> {
        let mut ops = Vec::new();
        ops.extend(self.content.clone().map(PathOp::SetContent));
        ops.extend(self.fit.clone().map(PathOp::SetFit));
        ops.extend(self.spacing.map(PathOp::SetSpacing));
        ops.extend(self.anchors.map(|(from, to)| PathOp::SetAnchors(from, to)));
        ops.extend(self.crossings.map(PathOp::SetCrossings));
        ops.extend(self.visible.map(PathOp::SetVisible));
        ops.into_iter().map(DocMutation::Path).collect()
    }
}

/// The steps that set `fields` on every selected connector and link.
pub(crate) fn set(doc: &MindMapDocument, fields: &PathFields) -> Steps {
    if matches!(&fields.content, Some(Some(text)) if text.is_empty()) {
        return Err("path: give the text it draws, or `none` to inherit".to_string());
    }
    let ops = fields.ops();
    if ops.is_empty() && fields.size.is_none() && fields.color.is_none() {
        let keys = "content=, fit=, spacing=, size=, color=, anchors=, crossings= or visible=";
        return Err(format!("path: give {keys}"));
    }
    let paths = paths(doc, "path")?;
    let mut steps = on_paths(doc.doc(), &paths, ops)?;
    steps.extend(on_texts(doc.doc(), &paths, fields.size, fields.color)?);
    Ok(steps)
}

/// The steps that give the whole text of every one of `paths` the size
/// and the color given ([`text::restyle`]).
fn on_texts(
    doc: &Document,
    paths: &[NodeId],
    size: Option<Option<f32>>,
    color: Option<Option<ColorRef>>,
) -> Steps {
    let font = Font {
        size,
        ..Font::default()
    };
    text::restyle(doc, paths, color, &font).map_err(|e| e.to_string())
}

/// What [`geometry`] makes of a path's shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Geometry {
    /// One straight segment between its ends; its control points are
    /// dropped (`PathOp::SetStraight`).
    Straight,
    /// The default curve between its ends: not straight, no control
    /// points.
    Curve,
    /// Every field it inherits inherited again, its geometry the default
    /// curve that crosses none beside it, and both anchors `auto`; its text's words, its caps, label,
    /// `visible`, `far` and zoom kept.
    Reset,
}

impl Geometry {
    /// The ops it makes on the path itself; [`geometry`] clears its
    /// text's size and color.
    fn ops(self) -> Vec<DocMutation> {
        let curve = [PathOp::SetControlPoints(Vec::new()), PathOp::SetStraight(false)];
        let ops: Vec<PathOp> = match self {
            Geometry::Straight => vec![PathOp::SetStraight(true)],
            Geometry::Curve => curve.to_vec(),
            Geometry::Reset => [
                PathOp::SetContent(None),
                PathOp::SetFit(None),
                PathOp::SetSpacing(None),
                PathOp::SetAnchors(Anchor::Auto, Anchor::Auto),
                PathOp::SetCrossings(0),
            ]
            .into_iter()
            .chain(curve)
            .collect(),
        };
        ops.into_iter().map(DocMutation::Path).collect()
    }
}

/// The steps that make `what` of every selected connector and
/// link: straight, the default curve, or its defaults back.
pub(crate) fn geometry(doc: &MindMapDocument, what: Geometry) -> Steps {
    let paths = paths(doc, "path")?;
    let mut steps = on_paths(doc.doc(), &paths, what.ops())?;
    if what == Geometry::Reset {
        steps.extend(on_texts(doc.doc(), &paths, Some(None), Some(None))?);
    }
    Ok(steps)
}

/// The steps that draw every selected connector and link as a far line
/// (`Some(true)`), draw each whole again (`Some(false)`), or, for `None`,
/// turn that over: whole when all of them are far by choice, and far
/// otherwise.
pub(crate) fn far(doc: &MindMapDocument, to: Option<bool>) -> Steps {
    let d = doc.doc();
    let paths = paths(doc, "path far")?;
    let is_far = |&id: &NodeId| path_data(d, id).is_some_and(|path| path.far);
    let to = to.unwrap_or_else(|| !paths.iter().all(is_far));
    on_paths(d, &paths, vec![DocMutation::Path(PathOp::SetFar(to))])
}

/// The links from `sources` to `target`, in the document's order: what
/// connecting them (`compose::connect`) leaves selected.
pub(crate) fn links_to(doc: &Document, sources: &[NodeId], target: NodeId) -> Vec<NodeId> {
    sources
        .iter()
        .flat_map(|&source| doc.children(source))
        .filter(|&id| matches!(doc.get(id), Some(DocElement::Link(link)) if link.to == target))
        .collect()
}

/// The child of `kind` of `owner`, if it has one: a cap, a label.
fn child(doc: &Document, owner: NodeId, kind: DocKind) -> Option<NodeId> {
    children_of_kind(doc, owner, kind).next()
}

/// `root` holding one span of `text`.
fn holding(root: DocElement, text: &str) -> Subtree<DocElement> {
    Subtree {
        root,
        children: plain(text)
            .into_iter()
            .map(|span| Subtree::leaf(DocElement::Span(span)))
            .collect(),
    }
}

/// The steps that give every one of `paths` the child `make` builds, or
/// the spans of `spans` on the one it has: the child of `kind` is
/// inserted where a path has none — one insert per kind of path — and
/// its spans replaced where it has one.
fn give(
    doc: &Document,
    paths: &[NodeId],
    kind: DocKind,
    spans: &[SpanData],
    make: impl Fn() -> Subtree<DocElement>,
) -> Steps {
    let mut held = Vec::new();
    let mut bare = Groups::default();
    for &path in paths {
        match child(doc, path, kind) {
            Some(existing) => held.push(existing),
            None => bare.add(doc, path, (), Vec::new),
        }
    }
    let mut steps = compose::replace_spans(doc, &held, spans).map_err(|e| e.to_string())?;
    for (_, owners) in bare.members() {
        let parent = owners.first().and_then(|&owner| kind_of(doc, owner));
        if let Some(parent) = parent {
            steps.extend(compose::insert(doc, parent, &owners, make()).map_err(|e| e.to_string())?);
        }
    }
    Ok(steps)
}

/// The steps that set one cap, of `kind`, on every one of `paths`: its
/// one span holding `text`, inserted where a path has no such cap; or,
/// for `None`, the cap removed where one has it.
fn cap(doc: &Document, paths: &[NodeId], kind: DocKind, text: Option<&str>) -> Steps {
    match text {
        Some("") => Err("path cap: give a cap's text, or `none` to remove it".to_string()),
        Some(text) => {
            let root = || match kind {
                DocKind::CapStart => DocElement::CapStart(CapData::default()),
                _ => DocElement::CapEnd(CapData::default()),
            };
            give(doc, paths, kind, &plain(text), || holding(root(), text))
        }
        None => {
            let caps: Vec<NodeId> = paths.iter().filter_map(|&path| child(doc, path, kind)).collect();
            compose::remove(doc, kind, &caps).map_err(|e| e.to_string())
        }
    }
}

/// The steps that set the start cap (`start`) and the end cap (`end`)
/// of every selected connector and link, each given: a text makes
/// the cap one span of it, inserting the cap where there is none, and
/// `None` inside removes it.
pub(crate) fn caps(doc: &MindMapDocument, start: Option<Option<&str>>, end: Option<Option<&str>>) -> Steps {
    if start.is_none() && end.is_none() {
        return Err("path cap: give start= or end=".to_string());
    }
    let paths = paths(doc, "path cap")?;
    let d = doc.doc();
    let mut steps = Vec::new();
    for (kind, text) in [(DocKind::CapStart, start), (DocKind::CapEnd, end)] {
        if let Some(text) = text {
            steps.extend(cap(d, &paths, kind, text)?);
        }
    }
    Ok(steps)
}

/// What `label <key>=<value> …` sets on each selected path's label:
/// each field given, `None` inside `t` and `offset` to inherit.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct LabelFields {
    /// Its text, as one span; a path with no label is given one.
    pub text: Option<String>,
    /// Its place along the path, from 0 to 1.
    pub t: Option<Option<f32>>,
    /// Its distance from the path.
    pub offset: Option<Option<f32>>,
}

impl LabelFields {
    /// The ops it makes on a label.
    fn ops(&self) -> Vec<DocMutation> {
        let mut ops = Vec::new();
        ops.extend(self.t.map(LabelOp::SetT));
        ops.extend(self.offset.map(LabelOp::SetOffset));
        ops.into_iter().map(DocMutation::Label).collect()
    }

    /// A new label with these fields.
    fn label(&self) -> LabelData {
        LabelData {
            style: LabelStyle {
                t: self.t.flatten(),
                offset: self.offset.flatten(),
                ..LabelStyle::default()
            },
        }
    }
}

/// The steps that set `fields` on the label of every selected connector
/// and link. With a text, a path with no label is given one holding
/// it, with the label's other fields; without one, only the paths that
/// have a label are reached, and a selection whose paths have none is
/// refused.
pub(crate) fn label(doc: &MindMapDocument, fields: &LabelFields) -> Steps {
    let paths = paths(doc, "label")?;
    let d = doc.doc();
    let ops = fields.ops();
    match &fields.text {
        Some(text) if text.is_empty() => {
            Err("label: give the label's text, or `label delete` to remove it".to_string())
        }
        Some(text) => {
            let mut steps = give(d, &paths, DocKind::Label, &plain(text), || {
                holding(DocElement::Label(fields.label()), text)
            })?;
            let held: Vec<NodeId> = paths
                .iter()
                .filter_map(|&path| child(d, path, DocKind::Label))
                .collect();
            steps.extend(compose::set(d, DocKind::Label, ops, &held).map_err(|e| e.to_string())?);
            Ok(steps)
        }
        None if ops.is_empty() => Err("label: give text=, t=, offset= or delete".to_string()),
        None => {
            let held: Vec<NodeId> = paths
                .iter()
                .filter_map(|&path| child(d, path, DocKind::Label))
                .collect();
            if held.is_empty() {
                return Err("label: no selected path has a label; `label text=` gives it one".to_string());
            }
            compose::set(d, DocKind::Label, ops, &held).map_err(|e| e.to_string())
        }
    }
}

/// The steps that remove the label of every selected connector and
/// link that has one.
pub(crate) fn delete_label(doc: &MindMapDocument) -> Steps {
    let paths = paths(doc, "label")?;
    let d = doc.doc();
    let held: Vec<NodeId> = paths
        .iter()
        .filter_map(|&path| child(d, path, DocKind::Label))
        .collect();
    compose::remove(d, DocKind::Label, &held).map_err(|e| e.to_string())
}
