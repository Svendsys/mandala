// SPDX-License-Identifier: MPL-2.0

//! Validation of document mutations, in two halves.
//!
//! **Before a walk**, [`validate`](crate::document::mutation::validate::validate)
//! judges a mutator tree against the document it is about to apply to,
//! from the mutator alone: every payload matches its mutator's kind,
//! every literal is in its bound ([`document::bounds`](crate::document::bounds)),
//! every reference — a verb, a palette, a theme variable or variant, a
//! palette group, a link's target — exists, and every structural command
//! is one the document allows. Nothing is applied when it refuses.
//! [`validate_for_presentation`](crate::document::mutation::validate::validate_for_presentation)
//! also refuses every structural command (D17).
//!
//! **After the steps of a request**,
//! [`validate_applied`](crate::document::mutation::validate::validate_applied)
//! judges what the walks did, from their journal: what only the walk
//! knows — which element a key reached — decides these. The rows the
//! structural commands changed and the nodes they moved or inserted
//! keep the shape rules, a link whose kind changed holds the children
//! its kind needs, an inserted link leads to another node, and every
//! text size the request wrote is in the unit its place takes, so an
//! edit never leaves a map a load would refuse. It runs once the last
//! step has run, because a request's intermediate states need not be
//! valid: a line link switched to a portal holds its first portal end
//! for one step before it holds both (ruling R10 on #237).

use crate::arena::NodeId;
use crate::document::bounds::{
    check_canvas_coord, check_channel, check_control_points, check_extent, check_fit, check_font_size_pt,
    check_non_negative, check_ornament, check_rel_size, check_unit_interval, check_zoom_window, BoundError,
};
use crate::document::element::{
    DefaultsData, DocElement, DocKind, FlowStyle, FrameStyle, LabelStyle, NodeStyle, PaletteGroup, PathData,
    PortalEndStyle, RingLayoutStyle, TextStyle,
};
use crate::document::ids::{owning_node, Document, NodeIdent};
use crate::document::mutation::error::{MutationError, MutatorPath, StructureRule};
use crate::document::mutation::ops::{
    DefaultsOp, DocMutation, DocMutatorTree, FrameOp, LabelOp, LayoutOp, LinkOp, MapOp, NodeOp, PaletteOp,
    PathOp, PortalEndOp, RingOp, SectionOp, SpanOp, TextOp, ThemeOp,
};
use crate::document::place::{name_fault, nameable_font, sizes_its_own_text, Unit};
use crate::document::shape::validate_shape;
use crate::document::values::{
    check_link_url, ColorRef, FitMode, FontRef, FontSize, LinkKind, LinkRefusal, LinkTarget, PaletteId,
    PlainColor, Sides, StartPoint, VarId, VerbId, ZoomWindow,
};
use crate::engine::journal::{Journal, Touch};
use crate::engine::key::BranchKey;
use crate::engine::membership::Membership;
use crate::engine::mutator::{Instruction, Mutator};
use crate::engine::structure::{StructOp, Subtree};
use crate::engine::tree::Tree;
use glam::Vec2;
use rustc_hash::FxHashSet;

/// Judge `mutator` against `doc` before it is applied. See the module
/// docs for what is checked; the first refusal is returned, naming the
/// mutator by its path from the root.
///
/// Cost: one pass over the mutator tree, each literal checked once; an
/// inserted subtree is walked once more by the shape check. A palette
/// group index reads the palettes once. Allocates the path being walked
/// (as deep as the mutator tree).
pub fn validate(mutator: &DocMutatorTree, doc: &Document) -> Result<(), MutationError> {
    Validator::new(doc, false).run(mutator)
}

/// How [`validate`] judges `element` as the root of an inserted subtree:
/// the element rules alone, without the structural ones that an insert
/// meets first. For a test of a rule that no insert reaches today — a
/// theme or a palette can only be inserted into the map row, which
/// [`StructureRule::MapRow`](crate::document::mutation::error::StructureRule::MapRow)
/// refuses before any element is judged.
#[cfg(test)]
pub(crate) fn judge_element(doc: &Document, element: &DocElement) -> Result<(), MutationError> {
    Validator::new(doc, false).element(element, None)
}

/// [`validate`], and refuse every structural command: a presentation
/// changes fields only (D17). Hiding a node and fading it are fields,
/// so a presentation can still conceal and reveal.
///
/// Cost: [`validate`]'s.
pub fn validate_for_presentation(mutator: &DocMutatorTree, doc: &Document) -> Result<(), MutationError> {
    Validator::new(doc, true).run(mutator)
}

/// The walk over a mutator tree, with what the document says the
/// references may name.
struct Validator<'d> {
    doc: &'d Document,
    presentation: bool,
    /// The mutator path being walked.
    path: Vec<usize>,
    /// The subtree path, inside an insert.
    subtree: Option<Vec<usize>>,
}

impl<'d> Validator<'d> {
    fn new(doc: &'d Document, presentation: bool) -> Self {
        Validator {
            doc,
            presentation,
            path: Vec::new(),
            subtree: None,
        }
    }

    /// Where the walk is, for an error.
    fn at(&self) -> MutatorPath {
        MutatorPath {
            mutator: self.path.clone(),
            subtree: self.subtree.clone(),
        }
    }

    fn bound<T>(&self, field: &'static str, result: Result<T, BoundError>) -> Result<(), MutationError> {
        result.map(drop).map_err(|error| MutationError::Bound {
            at: self.at(),
            field,
            error,
        })
    }

    fn missing(&self, what: &'static str, index: usize) -> MutationError {
        MutationError::Missing {
            at: self.at(),
            what,
            index,
        }
    }

    /// Judge every mutator of `mutator`, in pre-order, keeping the path
    /// from the root in step. Iterative, with an explicit stack, so a
    /// mutator tree as deep as the document — a map-borne edit is
    /// untrusted (D29) — costs no call stack (§20 rule 11).
    fn run(mut self, mutator: &DocMutatorTree) -> Result<(), MutationError> {
        let arena = mutator.arena();
        // (mutator, its depth below the root, its position among its
        // siblings).
        let mut pending: Vec<(NodeId, usize, usize)> = vec![(mutator.root(), 0, 0)];
        while let Some((id, depth, position)) = pending.pop() {
            self.path.truncate(depth.saturating_sub(1));
            if depth > 0 {
                self.path.push(position);
            }
            self.judge(mutator, id)?;
            let count = id.children(arena).count();
            for (back, child) in id.children(arena).rev().enumerate() {
                pending.push((child, depth + 1, count - 1 - back));
            }
        }
        Ok(())
    }

    /// Judge the mutator at `id` itself.
    fn judge(&mut self, tree: &DocMutatorTree, id: NodeId) -> Result<(), MutationError> {
        let Some(node) = tree.get(id) else {
            return Ok(());
        };
        let mutator = node.get();
        let key = mutator.key();
        match mutator {
            Mutator::Void { .. } => {}
            Mutator::Single { mutation, .. } => self.payload(tree, id, mutation, key)?,
            Mutator::Macro { mutations, .. } => {
                for mutation in mutations {
                    self.payload(tree, id, mutation, key)?;
                }
            }
            Mutator::Instruction {
                instruction,
                mutation,
                ..
            } => {
                if !matches!(instruction, Instruction::RepeatWhile(_)) {
                    return Err(MutationError::Instruction { at: self.at() });
                }
                if let Some(mutation) = mutation {
                    self.payload(tree, id, mutation, key)?;
                }
            }
            Mutator::Structure { op, .. } => {
                if self.presentation {
                    return Err(MutationError::PresentationStructure { at: self.at() });
                }
                self.structure(op, key)?;
            }
        }
        Ok(())
    }

    /// Judge one payload on the mutator `id`, keyed `key`.
    fn payload(
        &self,
        tree: &DocMutatorTree,
        id: NodeId,
        mutation: &DocMutation,
        key: BranchKey<DocKind>,
    ) -> Result<(), MutationError> {
        let kind = key.kind;
        if !mutation.applies_to(kind) {
            return Err(MutationError::PayloadKind {
                at: self.at(),
                kind,
                payload: mutation.name(),
            });
        }
        match mutation {
            DocMutation::Map(MapOp::SetName(_)) => Ok(()),
            DocMutation::Map(MapOp::SetBackground(background)) => self.background(background),
            DocMutation::Map(MapOp::ReplaceFontFamily { from: _, to }) => self.font(Some(to)),
            DocMutation::Theme(op) => self.theme(op),
            DocMutation::Palette(PaletteOp::SetGroup { index, group }) => {
                // The group must exist in some palette; a palette the
                // walk reaches that is shorter is left as it is (see
                // `ops`).
                if !self.doc.palettes().any(|(_, p)| *index < p.groups.len()) {
                    return Err(self.missing("palette group", *index));
                }
                self.palette_group(group)
            }
            DocMutation::Defaults(DefaultsOp::Replace(defaults)) => self.defaults(defaults),
            DocMutation::Node(op) => self.node_op(op),
            DocMutation::Section(op) => match op {
                SectionOp::SetOffset(offset) => self.canvas("section.offset", *offset),
                SectionOp::Nudge(delta) => self.finite("section.nudge", *delta),
                SectionOp::SetMinSize(size) => self.extent("section.min_size", *size),
                SectionOp::SetAlign(_) => Ok(()),
                SectionOp::SetChannel(channel) => self.bound("section.channel", check_channel(*channel)),
                SectionOp::Text(op) => self.text_op(op, Unit::of_tier(DocKind::Section)),
            },
            DocMutation::Span(op) => match op {
                SpanOp::SetText(_) | SpanOp::InsertText { .. } => Ok(()),
                SpanOp::DeleteText { start, end } => {
                    if start > end {
                        return Err(MutationError::InvertedRange {
                            at: self.at(),
                            start: *start,
                            end: *end,
                        });
                    }
                    Ok(())
                }
                SpanOp::SetLink(link) => self.link_target(link.as_ref()),
                SpanOp::Text(op) => self.text_op(op, Unit::of_place(DocKind::Span, None)),
            },
            DocMutation::Frame(op) => match op {
                FrameOp::SetVisible(_) | FrameOp::SetDirection(_) => Ok(()),
                FrameOp::SetStart(start) => self.start(start.as_ref()),
                FrameOp::SetFit(fit) => self.fit("frame.fit", fit.as_ref()),
                FrameOp::SetGap(gap) => self.length("frame.gap", *gap),
                FrameOp::SetInset(inset) => self.length("frame.inset", *inset),
                FrameOp::Layout(op) => self.layout_op("frame", op),
                FrameOp::Text(op) => self.text_op(op, Unit::of_tier(DocKind::Frame)),
            },
            DocMutation::Ring(op) => match op {
                RingOp::SetFit(fit) => self.fit("ring.fit", fit.as_ref()),
                RingOp::Layout(op) => self.layout_op("ring", op),
                RingOp::SetChannel(channel) => self.bound("ring.channel", check_channel(*channel)),
                RingOp::Text(op) => self.text_op(op, Unit::of_tier(DocKind::Ring)),
                RingOp::SetVertical(vertical) => self.vertical(vertical.as_deref()),
                RingOp::SetCorners(corners) => self.corners(corners.as_ref()),
            },
            DocMutation::Path(op) => self.path_op(op),
            DocMutation::Link(LinkOp::SetKind(link_kind)) => self.kind_switch(tree, id, *link_kind),
            DocMutation::Cap(op) => self.text_op(op, Unit::of_tier(DocKind::CapStart)),
            DocMutation::Label(op) => match op {
                LabelOp::SetT(t) => self.unit_interval("label.t", *t),
                LabelOp::SetOffset(offset) => self.canvas_scalar("label.offset", *offset),
                LabelOp::Text(op) => self.text_op(op, Unit::of_tier(DocKind::Label)),
            },
            DocMutation::PortalEnd(op) => match op {
                PortalEndOp::SetBorderT(t) => self.unit_interval("portal_end.border_t", *t),
                PortalEndOp::SetOffset(offset) => self.canvas_scalar("portal_end.offset", *offset),
                PortalEndOp::SetColor(color) => self.color(color.as_ref()),
                PortalEndOp::SetSize(size) => self.points("portal_end.size", *size),
                PortalEndOp::SetContent(_) => Ok(()),
            },
        }
    }

    fn theme(&self, op: &ThemeOp) -> Result<(), MutationError> {
        let theme = self.doc.theme();
        match op {
            ThemeOp::SetActive(variant) => self.variant(usize::from(*variant), theme.variants.len()),
            ThemeOp::SetValue { variant, var, .. } => {
                self.variant(usize::from(*variant), theme.variants.len())?;
                self.var(*var)
            }
        }
    }

    fn variant(&self, index: usize, count: usize) -> Result<(), MutationError> {
        if index < count {
            Ok(())
        } else {
            Err(self.missing("theme variant", index))
        }
    }

    fn var(&self, var: VarId) -> Result<(), MutationError> {
        if usize::from(var.0) < self.doc.theme().variables.len() {
            Ok(())
        } else {
            Err(self.missing("theme variable", usize::from(var.0)))
        }
    }

    fn verb(&self, verb: Option<VerbId>) -> Result<(), MutationError> {
        match verb {
            Some(verb) if usize::from(verb.0) >= self.doc.definitions().verbs.len() => {
                Err(self.missing("verb", usize::from(verb.0)))
            }
            _ => Ok(()),
        }
    }

    fn palette(&self, palette: Option<PaletteId>) -> Result<(), MutationError> {
        match palette {
            Some(palette) if !self.doc.palettes().any(|(id, _)| id == palette) => {
                Err(self.missing("palette", usize::from(palette.0)))
            }
            _ => Ok(()),
        }
    }

    fn color(&self, color: Option<&ColorRef>) -> Result<(), MutationError> {
        match color {
            Some(ColorRef::Var(var)) => self.var(*var),
            _ => Ok(()),
        }
    }

    fn plain(&self, color: &PlainColor) -> Result<(), MutationError> {
        match color {
            PlainColor::Var(var) => self.var(*var),
            PlainColor::Rgba(_) => Ok(()),
        }
    }

    /// A background: a variable the theme has, or an opaque literal
    /// (the loader's rule, so a mutation cannot leave a map a load
    /// refuses).
    fn background(&self, color: &PlainColor) -> Result<(), MutationError> {
        match color {
            PlainColor::Rgba(rgba) if rgba.0[3] != u8::MAX => Err(MutationError::TranslucentBackground {
                at: self.at(),
                alpha: rgba.0[3],
            }),
            other => self.plain(other),
        }
    }

    fn palette_group(&self, group: &PaletteGroup) -> Result<(), MutationError> {
        self.plain(&group.frame)?;
        self.plain(&group.text)?;
        group.title.as_ref().map_or(Ok(()), |title| self.plain(title))
    }

    /// A link: to a verb the document has, or to an address of a scheme
    /// a link may open (the loader's rule, so a mutation cannot leave a
    /// map a load refuses).
    fn link_target(&self, link: Option<&LinkTarget>) -> Result<(), MutationError> {
        match link {
            Some(LinkTarget::Verb(verb)) => self.verb(Some(*verb)),
            Some(LinkTarget::Url(url)) => check_link_url(url).map(drop).map_err(|refusal| match refusal {
                LinkRefusal::Scheme(scheme) => MutationError::LinkScheme {
                    at: self.at(),
                    scheme: scheme.to_string(),
                },
                LinkRefusal::MailHeader { name } => MutationError::LinkMailHeader {
                    at: self.at(),
                    name: name.into_owned(),
                },
                LinkRefusal::MailControl { name, found } => MutationError::LinkMailControl {
                    at: self.at(),
                    name: name.into_owned(),
                    found,
                },
            }),
            None => Ok(()),
        }
    }

    fn canvas(&self, field: &'static str, value: Vec2) -> Result<(), MutationError> {
        self.bound(field, check_canvas_coord(value.x))?;
        self.bound(field, check_canvas_coord(value.y))
    }

    fn canvas_scalar(&self, field: &'static str, value: Option<f32>) -> Result<(), MutationError> {
        value.map_or(Ok(()), |v| self.bound(field, check_canvas_coord(v)))
    }

    fn finite(&self, field: &'static str, value: Vec2) -> Result<(), MutationError> {
        for v in [value.x, value.y] {
            if !v.is_finite() {
                return self.bound(field, Err::<(), _>(BoundError::NotFinite(v)));
            }
        }
        Ok(())
    }

    fn extent(&self, field: &'static str, size: Option<Vec2>) -> Result<(), MutationError> {
        match size {
            Some(size) => {
                self.bound(field, check_extent(size.x))?;
                self.bound(field, check_extent(size.y))
            }
            None => Ok(()),
        }
    }

    /// A length on the canvas — a frame's `gap` or `inset`, a `spacing` —
    /// held to the bound the loader holds it to, so every value an edit
    /// writes loads again (#364).
    fn length(&self, field: &'static str, value: Option<f32>) -> Result<(), MutationError> {
        value.map_or(Ok(()), |v| self.bound(field, check_extent(v)))
    }

    fn unit_interval(&self, field: &'static str, value: Option<f32>) -> Result<(), MutationError> {
        value.map_or(Ok(()), |v| self.bound(field, check_unit_interval(v)))
    }

    fn points(&self, field: &'static str, value: Option<f32>) -> Result<(), MutationError> {
        value.map_or(Ok(()), |v| self.bound(field, check_font_size_pt(v)))
    }

    fn zoom(&self, field: &'static str, zoom: Option<&ZoomWindow>) -> Result<(), MutationError> {
        zoom.map_or(Ok(()), |z| self.bound(field, check_zoom_window(z.min, z.max)))
    }

    fn fit(&self, field: &'static str, fit: Option<&FitMode>) -> Result<(), MutationError> {
        match fit {
            Some(FitMode::Fit { min, max }) => self.bound(field, check_fit(*min, *max)),
            // A filler is held to the sides' bounds, since round a frame
            // it is its sides when they are unset (ruling R35.4).
            Some(FitMode::Once { filler: Some(filler) }) => self.bound(field, check_ornament(filler)),
            _ => Ok(()),
        }
    }

    fn start(&self, start: Option<&StartPoint>) -> Result<(), MutationError> {
        start.map_or(Ok(()), |s| self.bound("frame.start", check_unit_interval(s.at)))
    }

    /// A size in the unit `unit` takes, within that unit's bound.
    fn size(&self, field: &'static str, size: Option<FontSize>, unit: Unit) -> Result<(), MutationError> {
        let Some(size) = size else {
            return Ok(());
        };
        if !unit.admits(size) {
            return Err(MutationError::Unit {
                at: self.at(),
                field,
                size,
            });
        }
        match size {
            FontSize::Pt(v) => self.bound(field, check_font_size_pt(v)),
            FontSize::Rel(v) => self.bound(field, check_rel_size(v)),
        }
    }

    fn text_style(&self, style: &TextStyle, unit: Unit) -> Result<(), MutationError> {
        self.font(style.font.as_ref())?;
        self.size("text.size", style.size, unit)?;
        self.color(style.color.as_ref())
    }

    /// A face that names a font a file can write ([`nameable_font`]):
    /// never the fallback, `AppFont::Any`, which no map stores (ruling
    /// R11.2 on #236). An installed family, present here or not, is one
    /// (#329).
    fn font(&self, font: Option<&FontRef>) -> Result<(), MutationError> {
        if font.is_some_and(|font| !nameable_font(font)) {
            Err(MutationError::AnyFont { at: self.at() })
        } else {
            Ok(())
        }
    }

    fn text_op(&self, op: &TextOp, unit: Unit) -> Result<(), MutationError> {
        match op {
            TextOp::SetFont(font) => self.font(font.as_ref()),
            TextOp::SetWeight(_) | TextOp::SetItalic(_) => Ok(()),
            TextOp::SetSize(size) => self.size("text.size", *size, unit),
            TextOp::GrowSize(delta) => {
                if delta.is_finite() {
                    Ok(())
                } else {
                    self.bound("text.grow_size", Err::<(), _>(BoundError::NotFinite(*delta)))
                }
            }
            TextOp::ScaleSize(factor) => {
                if !factor.is_finite() {
                    self.bound("text.scale_size", Err::<(), _>(BoundError::NotFinite(*factor)))
                } else if *factor <= 0.0 {
                    self.bound(
                        "text.scale_size",
                        Err::<(), _>(BoundError::Below {
                            value: *factor,
                            min: 0.0,
                            inclusive: false,
                        }),
                    )
                } else {
                    Ok(())
                }
            }
            TextOp::SetColor(color) => self.color(color.as_ref()),
        }
    }

    fn node_op(&self, op: &NodeOp) -> Result<(), MutationError> {
        match op {
            NodeOp::SetPosition(position) => self.canvas("node.position", *position),
            NodeOp::Nudge(delta) => self.finite("node.nudge", *delta),
            NodeOp::SetMinSize(size) => self.extent("node.min_size", *size),
            NodeOp::SetShape(_) | NodeOp::SetFolded(_) | NodeOp::ToggleFolded | NodeOp::SetHidden(_) => {
                Ok(())
            }
            NodeOp::SetChannel(channel) => self.bound("node.channel", check_channel(*channel)),
            NodeOp::SetPalette(palette) => self.palette(*palette),
            NodeOp::SetZoom(zoom) => self.zoom("node.zoom", zoom.as_ref()),
            NodeOp::SetOpacity(opacity) => self.bound("node.opacity", check_unit_interval(*opacity)),
            NodeOp::SetClick(verb) | NodeOp::SetHover(verb) => self.verb(*verb),
            NodeOp::Text(op) => self.text_op(op, Unit::of_tier(DocKind::Node)),
        }
    }

    fn path_op(&self, op: &PathOp) -> Result<(), MutationError> {
        match op {
            PathOp::SetFit(fit) => self.fit("path.fit", fit.as_ref()),
            PathOp::SetSpacing(spacing) => self.length("path.spacing", *spacing),
            PathOp::SetSize(size) => self.points("path.size", *size),
            PathOp::SetColor(color) => self.color(color.as_ref()),
            PathOp::SetContent(_)
            | PathOp::SetAnchors(..)
            | PathOp::SetVisible(_)
            | PathOp::SetStraight(_) => Ok(()),
            PathOp::SetControlPoints(points) => self.control_points(points, false),
            PathOp::MoveControlPoint { index, to } => {
                // The point must be one a path can have; whether the
                // path reached has it is the walk's (see `ops`).
                self.bound(
                    "path.control_points",
                    check_control_points(index.saturating_add(1), false),
                )?;
                self.canvas("path.control_points", *to)
            }
            PathOp::SetZoom(zoom) => self.zoom("path.zoom", zoom.as_ref()),
        }
    }

    fn control_points(&self, points: &[Vec2], straight: bool) -> Result<(), MutationError> {
        self.bound(
            "path.control_points",
            check_control_points(points.len(), straight),
        )?;
        points
            .iter()
            .try_for_each(|point| self.canvas("path.control_points", *point))
    }

    fn flow(&self, flow: &FlowStyle) -> Result<(), MutationError> {
        self.fit("path.fit", flow.fit.as_ref())?;
        self.length("path.spacing", flow.spacing)?;
        self.points("path.size", flow.size)?;
        self.color(flow.color.as_ref())
    }

    fn path_data(&self, path: &PathData) -> Result<(), MutationError> {
        self.flow(&path.flow)?;
        self.control_points(&path.control_points, path.straight)?;
        self.zoom("path.zoom", path.zoom.as_ref())
    }

    fn node_style(&self, style: &NodeStyle) -> Result<(), MutationError> {
        self.text_style(&style.text, Unit::of_tier(DocKind::Node))
    }

    fn frame_style(&self, style: &FrameStyle) -> Result<(), MutationError> {
        self.start(style.start.as_ref())?;
        self.fit("frame.fit", style.fit.as_ref())?;
        self.length("frame.gap", style.gap)?;
        self.length("frame.inset", style.inset)?;
        self.layout("frame", &style.ring_layout)?;
        self.text_style(&style.text, Unit::of_tier(DocKind::Frame))
    }

    /// A frame's or a ring's layout (`tier` names which): its spacing
    /// `>= 0`, its sides' ornament not empty and its color a variable
    /// the map has. A span is in range by construction.
    fn layout(&self, tier: &'static str, layout: &RingLayoutStyle) -> Result<(), MutationError> {
        self.spacing(tier, layout.spacing)?;
        self.sides(tier, layout.sides.as_ref())
    }

    /// One change to a frame's or a ring's layout, as [`layout`](Self::layout).
    fn layout_op(&self, tier: &'static str, op: &LayoutOp) -> Result<(), MutationError> {
        match op {
            LayoutOp::SetSpan(_) => Ok(()),
            LayoutOp::SetSides(sides) => self.sides(tier, sides.as_ref()),
            LayoutOp::SetSpacing(spacing) => self.spacing(tier, *spacing),
        }
    }

    fn spacing(&self, tier: &'static str, spacing: Option<f32>) -> Result<(), MutationError> {
        let field = if tier == "frame" {
            "frame.spacing"
        } else {
            "ring.spacing"
        };
        self.length(field, spacing)
    }

    fn sides(&self, tier: &'static str, sides: Option<&Sides>) -> Result<(), MutationError> {
        let Some(Sides::On { content, color }) = sides else {
            return Ok(());
        };
        let field = if tier == "frame" {
            "frame.sides"
        } else {
            "ring.sides"
        };
        self.bound(field, check_ornament(content))?;
        self.color(color.as_ref())
    }

    /// A ring's vertical text (#324): an ornament's, as its sides are.
    fn vertical(&self, vertical: Option<&str>) -> Result<(), MutationError> {
        vertical.map_or(Ok(()), |text| self.bound("ring.vertical", check_ornament(text)))
    }

    /// A ring's corners (#324): each an ornament's, a refusal naming
    /// which.
    fn corners(&self, corners: Option<&[String; 4]>) -> Result<(), MutationError> {
        const FIELDS: [&str; 4] = [
            "ring.corners[0]",
            "ring.corners[1]",
            "ring.corners[2]",
            "ring.corners[3]",
        ];
        corners
            .into_iter()
            .flatten()
            .zip(FIELDS)
            .try_for_each(|(corner, field)| self.bound(field, check_ornament(corner)))
    }

    fn label_style(&self, style: &LabelStyle) -> Result<(), MutationError> {
        self.unit_interval("label.t", style.t)?;
        self.canvas_scalar("label.offset", style.offset)?;
        self.text_style(&style.text, Unit::of_tier(DocKind::Label))
    }

    fn portal_end_style(&self, style: &PortalEndStyle) -> Result<(), MutationError> {
        self.unit_interval("portal_end.border_t", style.border_t)?;
        self.canvas_scalar("portal_end.offset", style.offset)?;
        self.color(style.color.as_ref())?;
        self.points("portal_end.size", style.size)
    }

    /// Every default, each in the unit its tier serves: the frame's and
    /// the ring's relative, every other one in points (ruling R10 on
    /// #237).
    fn defaults(&self, defaults: &DefaultsData) -> Result<(), MutationError> {
        self.node_style(&defaults.node)?;
        self.text_style(&defaults.section, Unit::of_tier(DocKind::Section))?;
        self.frame_style(&defaults.frame)?;
        self.fit("ring.fit", defaults.ring.fit.as_ref())?;
        self.layout("ring", &defaults.ring.ring_layout)?;
        self.text_style(&defaults.ring.text, Unit::of_tier(DocKind::Ring))?;
        self.flow(&defaults.connector)?;
        self.flow(&defaults.link)?;
        self.label_style(&defaults.label)?;
        self.portal_end_style(&defaults.portal_end)?;
        self.text_style(&defaults.span, Unit::of_tier(DocKind::Span))?;
        defaults.portal_beyond.map_or(Ok(()), |v| {
            self.bound("defaults.portal_beyond", check_non_negative(v))
        })
    }

    /// A name an author chose, held to the rule a file's names are
    /// ([`name_fault`]), so that an edit never makes a map `save` refuses.
    fn name(&self, what: &'static str, name: &str) -> Result<(), MutationError> {
        match name_fault(name) {
            None => Ok(()),
            Some(fault) => Err(MutationError::Name {
                at: self.at(),
                what,
                fault,
            }),
        }
    }

    /// One element of an inserted subtree, under `parent` (its parent in
    /// the subtree; `None` for the subtree's root).
    fn element(&self, element: &DocElement, parent: Option<DocKind>) -> Result<(), MutationError> {
        match element {
            DocElement::Node(node) => {
                if node.ident != NodeIdent::UNASSIGNED {
                    return Err(MutationError::AssignedIdent {
                        at: self.at(),
                        ident: node.ident,
                    });
                }
                self.bound("node.channel", check_channel(node.channel))?;
                self.canvas("node.position", node.position)?;
                self.extent("node.min_size", node.min_size)?;
                self.node_style(&node.style)?;
                self.palette(node.palette)?;
                self.zoom("node.zoom", node.zoom.as_ref())?;
                self.bound("node.opacity", check_unit_interval(node.opacity))?;
                self.verb(node.on.click)?;
                self.verb(node.on.hover)
            }
            DocElement::Section(section) => {
                self.bound("section.channel", check_channel(section.channel))?;
                self.canvas("section.offset", section.offset)?;
                self.extent("section.min_size", section.min_size)?;
                self.text_style(&section.text, Unit::of_tier(DocKind::Section))
            }
            DocElement::Span(span) => {
                if span.style.size.is_some() && !sizes_its_own_text(DocKind::Span, parent) {
                    return Err(MutationError::RingSpanSize { at: self.at() });
                }
                self.text_style(&span.style, Unit::of_place(DocKind::Span, parent))?;
                self.link_target(span.link.as_ref())
            }
            DocElement::Frame(frame) => self.frame_style(&frame.style),
            DocElement::Ring(ring) => {
                self.bound("ring.channel", check_channel(ring.channel))?;
                self.fit("ring.fit", ring.style.fit.as_ref())?;
                self.layout("ring", &ring.style.ring_layout)?;
                self.text_style(&ring.style.text, Unit::of_tier(DocKind::Ring))?;
                let directional = ring.directional.as_deref();
                self.vertical(directional.and_then(|d| d.vertical.as_deref()))?;
                self.corners(directional.and_then(|d| d.corners.as_ref()))
            }
            DocElement::Connector(connector) => self.path_data(&connector.path),
            DocElement::Link(link) => {
                if self.doc.get(link.to).map(DocElement::kind) != Some(DocKind::Node) {
                    return Err(MutationError::LinkTarget {
                        at: self.at(),
                        to: link.to,
                    });
                }
                self.path_data(&link.path)
            }
            DocElement::CapStart(cap) | DocElement::CapEnd(cap) => {
                self.text_style(&cap.text, Unit::of_tier(DocKind::CapStart))
            }
            DocElement::Label(label) => self.label_style(&label.style),
            DocElement::PortalEnd(end) => self.portal_end_style(&end.style),
            DocElement::Theme(theme) => {
                for variant in &theme.variants {
                    self.name("theme variant", &variant.name)?;
                }
                for variable in &theme.variables {
                    self.name("theme variable", variable.as_str())?;
                }
                Ok(())
            }
            DocElement::Palette(palette) => self.name("palette", palette.name.as_str()),
            DocElement::Map(_) => Ok(()),
            DocElement::Defaults(defaults) => self.defaults(defaults),
        }
    }

    /// Every element of an inserted subtree, in pre-order, naming each
    /// by its path in the subtree. Iterative, with an explicit stack: an
    /// inserted subtree is as deep as its caller makes it, and depth
    /// costs no call stack (§20 rule 11).
    fn walk_subtree(&mut self, subtree: &Subtree<DocElement>) -> Result<(), MutationError> {
        // (element, its parent's kind, its depth below the subtree's
        // root, its position among its siblings).
        let mut pending: Vec<(&Subtree<DocElement>, Option<DocKind>, usize, usize)> =
            vec![(subtree, None, 0, 0)];
        while let Some((node, parent, depth, position)) = pending.pop() {
            if let Some(path) = self.subtree.as_mut() {
                path.truncate(depth.saturating_sub(1));
                if depth > 0 {
                    path.push(position);
                }
            }
            self.element(&node.root, parent)?;
            let kind = Some(node.root.kind());
            for (position, child) in node.children.iter().enumerate().rev() {
                pending.push((child, kind, depth + 1, position));
            }
        }
        Ok(())
    }

    /// Judge a structural command keyed `key`.
    fn structure(&mut self, op: &StructOp<DocElement>, key: BranchKey<DocKind>) -> Result<(), MutationError> {
        let refuse = |this: &Self, rule| Err(MutationError::Structure { at: this.at(), rule });
        let map_row = matches!(key.kind, DocKind::Theme | DocKind::Palette | DocKind::Defaults);
        match op {
            StructOp::Insert { subtree, .. } => {
                let inserted = subtree.root.kind();
                if inserted == DocKind::Map {
                    return refuse(self, StructureRule::Map);
                }
                if key.kind == DocKind::Map && inserted != DocKind::Node {
                    return refuse(self, StructureRule::MapRow);
                }
                Document::validate_subtree(subtree)
                    .map_err(|error| MutationError::Subtree { at: self.at(), error })?;
                self.subtree = Some(Vec::new());
                let result = self.walk_subtree(subtree);
                self.subtree = None;
                result
            }
            StructOp::Remove => {
                if key.kind == DocKind::Map {
                    refuse(self, StructureRule::Map)
                } else if map_row {
                    refuse(self, StructureRule::MapRow)
                } else {
                    Ok(())
                }
            }
            StructOp::Move { to, .. } => {
                if key.kind != DocKind::Node {
                    return refuse(self, StructureRule::MoveNotANode);
                }
                let destination = self.doc.get(*to).map(DocElement::kind);
                if !matches!(destination, Some(DocKind::Node | DocKind::Map)) {
                    return refuse(self, StructureRule::MoveDestination);
                }
                Ok(())
            }
            StructOp::Split { .. } | StructOp::Merge => {
                if key.kind == DocKind::Span {
                    Ok(())
                } else {
                    refuse(self, StructureRule::SplitMergeNotASpan)
                }
            }
        }
    }

    /// A `SetKind` on the mutator `id` comes with a `Remove` for every
    /// kind of child the new kind does not hold, as children of the same
    /// mutator: the structural half of the switch, which the composite
    /// builder [`set_link_kind`](crate::document::mutation::compose::set_link_kind)
    /// writes. Whether the link ends up with the children its kind needs
    /// is [`validate_applied`]'s, once every step has run.
    fn kind_switch(&self, tree: &DocMutatorTree, id: NodeId, kind: LinkKind) -> Result<(), MutationError> {
        let required: &[BranchKey<DocKind>] = match kind {
            LinkKind::Portal => &[
                BranchKey::new(DocKind::Span, 0),
                BranchKey::new(DocKind::CapStart, 0),
                BranchKey::new(DocKind::CapEnd, 0),
                BranchKey::new(DocKind::Label, 0),
            ],
            LinkKind::Line => &[
                BranchKey::new(DocKind::PortalEnd, 0),
                BranchKey::new(DocKind::PortalEnd, 1),
            ],
        };
        let removes = |key: &BranchKey<DocKind>| {
            id.children(tree.arena()).any(|child| {
                matches!(
                    tree.arena()[child].get(),
                    Mutator::Structure { key: k, op: StructOp::Remove } if k == key
                )
            })
        };
        if required.iter().all(removes) {
            Ok(())
        } else {
            Err(MutationError::BareKindSwitch { at: self.at(), kind })
        }
    }
}

/// Judge what the steps of a request did, from `journal`, against
/// `tree` as they left it. See the module docs.
///
/// - `validate_shape` on every parent a node left or joined
///   ([`Journal::parents`]) that is still in the tree, and on every node
///   that joined a row — inserted at the top of its subtree, or moved —
///   since a node's connector rule depends on where it sits;
/// - `validate_shape` on every link whose kind changed;
/// - every inserted link — at the top of an inserted subtree or nested
///   inside one — leads to a node in the tree other than its own;
/// - every inserted or changed element's text size is in the unit its
///   place takes: relative in a frame and a ring, points everywhere
///   else, and none at all on a span inside a ring.
///
/// What left the tree is told apart by the journal's touches: a
/// `Removed` element is skipped, and so is a parent that one of them
/// names. Where a link leads is answered by a `Membership` memo,
/// which climbs through each ancestor once over all the links.
///
/// Errors: [`MutationError::Shape`], [`MutationError::SelfLink`],
/// [`MutationError::DanglingLink`], [`MutationError::PlacedUnit`],
/// [`MutationError::PlacedRingSpanSize`]. The caller undoes the request
/// on any of them.
///
/// Cost: proportional to the journal: per touched element O(1) checks,
/// one row pass per changed parent, each parent judged once (a hash set
/// of them), and per inserted link one owning-node step and an
/// amortized O(1) membership question. Nothing per element grows with
/// its depth (§20 rule 11).
pub fn validate_applied(tree: &Tree<DocElement>, journal: &Journal<DocElement>) -> Result<(), MutationError> {
    let removed: FxHashSet<NodeId> = journal
        .touched()
        .filter(|&(_, touch)| touch == Touch::Removed)
        .map(|(id, _)| id)
        .collect();
    let mut judged: FxHashSet<NodeId> = FxHashSet::default();
    let mut shape = |id: NodeId| -> Result<(), MutationError> {
        if !removed.contains(&id) && judged.insert(id) {
            validate_shape(tree, id).map_err(MutationError::Shape)?;
        }
        Ok(())
    };
    let mut members = Membership::default();
    for (id, touch) in journal.touched() {
        if touch == Touch::Removed {
            if let Some((Some(parent), _)) = journal.parents(id) {
                shape(parent)?;
            }
            continue;
        }
        if let Some((before, after)) = journal.parents(id) {
            for parent in [before, after].into_iter().flatten() {
                shape(parent)?;
            }
            if after.is_some() {
                shape(id)?;
            }
        }
        let Some(element) = tree.get(id).map(|n| n.get()) else {
            continue;
        };
        if let DocElement::Link(link) = element {
            let switched =
                matches!(journal.before(id), Some(DocElement::Link(before)) if before.kind != link.kind);
            if switched {
                shape(id)?;
            }
            if touch == Touch::Inserted {
                let target_is_node = tree.get(link.to).map(|n| n.get().kind()) == Some(DocKind::Node)
                    && members.contains(tree, link.to);
                if !target_is_node {
                    return Err(MutationError::DanglingLink {
                        link: id,
                        to: link.to,
                    });
                }
                if owning_node(tree, id) == Some(link.to) {
                    return Err(MutationError::SelfLink { link: id });
                }
            }
        }
        placed_size(tree, id, element)?;
    }
    Ok(())
}

/// The element at `id`'s own text size, if it sets one, is in the unit
/// its place takes, and a span inside a ring sets none. O(1).
fn placed_size(tree: &Tree<DocElement>, id: NodeId, element: &DocElement) -> Result<(), MutationError> {
    let Some(size) = element.text_style().and_then(|style| style.size) else {
        return Ok(());
    };
    let kind = element.kind();
    let parent = id
        .parent(tree.arena())
        .and_then(|p| tree.get(p))
        .map(|n| n.get().kind());
    if !sizes_its_own_text(kind, parent) {
        return Err(MutationError::PlacedRingSpanSize { element: id });
    }
    let unit = Unit::of_place(kind, parent);
    if unit.admits(size) {
        Ok(())
    } else {
        Err(MutationError::PlacedUnit { element: id, size })
    }
}
