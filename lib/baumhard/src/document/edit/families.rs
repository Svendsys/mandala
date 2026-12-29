// SPDX-License-Identifier: MPL-2.0

//! Rewriting the font family an edit or a presentation names: what the
//! map's one op on its definitions,
//! [`MapOp::ReplaceFontFamily`](crate::document::mutation::ops::MapOp::ReplaceFontFamily),
//! does to each (design §5.7, #392). The writing counterpart of
//! [`EditDef::fonts`] and
//! [`PresentationDef::fonts`](crate::document::presentation::PresentationDef::fonts),
//! which find the families: a text op's `set_font`, and a filter's
//! `font`.
//!
//! A verb names no family of its own — its steps run edits and
//! presentations by index — so what it runs is rewritten where it is
//! defined, and the verb is not touched.
//!
//! Every type is walked by name, as `mentions` walks it: structs are
//! destructured without `..` and enums are matched without a wildcard, so
//! a field or a step added to the format fails to compile here until it
//! is rewritten or listed as naming none. The exceptions are a filter's
//! tests and the ops that are no text op, which `mentions` lists one by
//! one; `test_the_rewrite_reaches_every_family_the_report_finds` holds
//! the two walks to the same names.

use crate::document::edit::{EditBody, EditDef, Filter, Mutations, MutatorAst};
use crate::document::format;
use crate::document::format::edits::{
    FieldDto, FilterDto, FrameOpDto, InstructionDto, LabelOpDto, MutationDto, MutatorDto, NodeOpDto,
    RingOpDto, SectionOpDto, SpanOpDto, TextOpDto,
};
use crate::document::ids::Definitions;
use crate::document::presentation::{PresentationBody, PresentationDef};
use crate::document::values::{FamilyName, FontRef};

impl Definitions {
    /// Whether an edit or a presentation names the installed family
    /// `family`. One walk of each, up to the first that does; no
    /// allocation but for the names of installed families they write.
    pub(in crate::document) fn name_family(&self, family: &FamilyName) -> bool {
        self.name_any(|name| names(name, family))
    }

    /// Whether an edit or a presentation names any installed family. As
    /// [`Self::name_family`].
    pub(in crate::document) fn name_installed(&self) -> bool {
        self.name_any(|name| matches!(format::font(name), Ok(FontRef::Installed(_))))
    }

    /// Whether an edit or a presentation names a family `wanted` holds
    /// for.
    fn name_any(&self, wanted: impl Fn(&str) -> bool) -> bool {
        let mut named = false;
        self.edits.iter().any(|edit| {
            edit.fonts(|name| named |= wanted(name));
            named
        }) || self.presentations.iter().any(|presentation| {
            presentation.fonts(|name| named |= wanted(name));
            named
        })
    }

    /// Write `to` wherever an edit or a presentation names the installed
    /// family `from`. Nothing else of a definition changes, and none is
    /// added, removed or moved, so every index into the lists, and the
    /// verbs' own index, stays right. One walk of each definition.
    pub(in crate::document) fn replace_family(&mut self, from: &FamilyName, to: &str) {
        let Definitions {
            edits,
            presentations,
            verbs: _,
            verb_ids: _,
        } = self;
        let mut replace = |name: &mut String| {
            if names(name, from) {
                to.clone_into(name);
            }
        };
        for edit in edits {
            edit.families_mut(&mut replace);
        }
        for presentation in presentations {
            presentation.families_mut(&mut replace);
        }
    }
}

/// Whether `name`, as a definition writes it, is the installed family
/// `family`, by the rule that reads every name a map writes
/// ([`format::font`]).
fn names(name: &str, family: &FamilyName) -> bool {
    matches!(format::font(name), Ok(FontRef::Installed(named)) if named == *family)
}

impl EditDef {
    /// Calls `family` with each font family name this edit writes, to
    /// rewrite: the names [`Self::fonts`] reports, in no promised order.
    fn families_mut(&mut self, family: &mut impl FnMut(&mut String)) {
        let EditDef {
            id: _,
            name: _,
            description: _,
            reach: _,
            target: _,
            filter,
            body,
            animate: _,
        } = self;
        if let Some(Filter(filter)) = filter {
            filter_families(filter, family);
        }
        match body {
            EditBody::Mutations(Mutations(mutations)) => mutation_families(mutations, family),
            EditBody::Mutator(MutatorAst(mutator)) => mutator_families(mutator, family),
            EditBody::Handler(_) => {}
        }
    }
}

impl PresentationDef {
    /// [`EditDef::families_mut`], for a presentation. A glyph-layer body
    /// names no family.
    fn families_mut(&mut self, family: &mut impl FnMut(&mut String)) {
        let PresentationDef {
            id: _,
            name: _,
            description: _,
            play: _,
            layer: _,
            target: _,
            filter,
            body,
            animate: _,
            ret: _,
        } = self;
        if let Some(Filter(filter)) = filter {
            filter_families(filter, family);
        }
        match body {
            PresentationBody::Mutations(Mutations(mutations)) => mutation_families(mutations, family),
            PresentationBody::Glyph(_) => {}
        }
    }
}

/// A mutator's families: every macro's and every `repeat_while` test's,
/// at any depth. Iterative.
fn mutator_families(root: &mut MutatorDto, family: &mut impl FnMut(&mut String)) {
    let mut open = vec![root];
    while let Some(mutator) = open.pop() {
        match mutator {
            MutatorDto::Void {
                kind: _,
                channel: _,
                children,
            } => open.extend(children),
            MutatorDto::Macro {
                kind: _,
                channel: _,
                mutations,
                children,
            } => {
                mutation_families(mutations, family);
                open.extend(children);
            }
            MutatorDto::Instruction {
                kind: _,
                channel: _,
                instruction,
                children,
            } => {
                match instruction {
                    InstructionDto::RepeatWhile(filter) => filter_families(filter, family),
                    InstructionDto::RepeatWhileAlwaysTrue => {}
                }
                open.extend(children);
            }
        }
    }
}

/// A filter's families: its `font` tests'. A field that names another
/// thing is `mentions`' to list.
fn filter_families(filter: &mut FilterDto, family: &mut impl FnMut(&mut String)) {
    let FilterDto {
        fields,
        always_match: _,
    } = filter;
    for (field, _) in fields {
        if let FieldDto::Font(name) = field {
            family(name);
        }
    }
}

fn mutation_families(mutations: &mut [MutationDto], family: &mut impl FnMut(&mut String)) {
    for op in mutations.iter_mut().filter_map(text_op) {
        match op {
            TextOpDto::SetFont(Some(name)) => family(name),
            TextOpDto::SetFont(None)
            | TextOpDto::SetColor(_)
            | TextOpDto::SetSize(_)
            | TextOpDto::GrowSize(_)
            | TextOpDto::ScaleSize(_)
            | TextOpDto::SetWeight(_)
            | TextOpDto::SetItalic(_) => {}
        }
    }
}

/// The text style op `mutation` is, whatever it is written on.
fn text_op(mutation: &mut MutationDto) -> Option<&mut TextOpDto> {
    match mutation {
        MutationDto::Node(NodeOpDto::Text(op))
        | MutationDto::Section(SectionOpDto::Text(op))
        | MutationDto::Span(SpanOpDto::Text(op))
        | MutationDto::Frame(FrameOpDto::Text(op))
        | MutationDto::Ring(RingOpDto::Text(op))
        | MutationDto::Label(LabelOpDto::Text(op))
        | MutationDto::Cap(op) => Some(op),
        MutationDto::Node(_)
        | MutationDto::Section(_)
        | MutationDto::Span(_)
        | MutationDto::Frame(_)
        | MutationDto::Ring(_)
        | MutationDto::Label(_)
        | MutationDto::Path(_)
        | MutationDto::PortalEnd(_) => None,
    }
}
