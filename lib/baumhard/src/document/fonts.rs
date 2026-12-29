// SPDX-License-Identifier: MPL-2.0

//! The installed font families a map names, and what to do when this
//! machine lacks one (#329).
//!
//! A map may name a family no compiled face bears: an installed one,
//! held by its name ([`FontRef::Installed`](crate::document::values::FontRef::Installed)). Opening the map never
//! fails for it. Where the machine has the family, its text is drawn in
//! its faces; where it does not, in the **stand-in**, the default face
//! ([`STAND_IN`](crate::document::fonts::STAND_IN)), at the span's own weight and slant, until the user
//! decides — installing the font, which a rescan picks up, or picking a
//! replacement, which [`replace_steps`](crate::document::fonts::replace_steps) makes one undoable edit. Saving
//! writes a family nobody replaced back as it was named.
//!
//! [`missing_families`](crate::document::fonts::missing_families) is the report: one walk of the tree, nothing
//! stored, so it is right after any edit, undo or redo without an index
//! to keep. It asks the font system which installed families this
//! machine has only when the map names one, so a map that names only
//! compiled families costs no host font scan.
//!
//! **What a map names is what it would save.** An element is read as the
//! map has it, never as a playing presentation shows it
//! ([`Document::own`](crate::document::ids::Document::own)): a
//! presentation is no part of the map, so it neither adds a family to
//! the report nor has its text written by a replacement. The
//! edits and presentations the map *defines* are part of it: they are
//! reported ([`NamedFamily::definitions`](crate::document::fonts::NamedFamily::definitions))
//! and rewritten in the same undo entry, by the map element's own op
//! ([`MapOp::ReplaceFontFamily`](crate::document::mutation::ops::MapOp::ReplaceFontFamily),
//! design §5.7, #392). A verb names no family itself: it runs edits and
//! presentations, which are rewritten where they are defined.
//!
//! A presentation that is playing when its definition is rewritten keeps
//! the body it was started with until it ends; the next start after that
//! reads the definition as it then stands.

use crate::arena::NodeId;
use crate::document::deps::InputKind;
use crate::document::element::{DefaultsData, DocKind, TextStyle};
use crate::document::ids::{defaults, Document};
use crate::document::mutation::compose;
use crate::document::mutation::error::MutationError;
use crate::document::mutation::ops::{DefaultsOp, DocMutation, MapOp, TextOp};
use crate::document::mutation::step::DocStep;
use crate::document::values::{FamilyName, FontRef};
use crate::document::writer::feed::ChangeRecord;
use crate::engine::journal::Touch;
use crate::font::fallback::DEFAULT_FACE;

/// The face a missing family's text is drawn in until the user installs
/// the family or picks a replacement: the default face, `Inter Variable`,
/// at the span's own weight and slant (its `wght` axis spans every
/// weight; an italic span is skewed, as default text is).
pub const STAND_IN: &str = DEFAULT_FACE.1;

/// An installed family a map names, and where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NamedFamily {
    /// The family name.
    pub family: FamilyName,
    /// How many of the map's elements name it in their own text style —
    /// the map's, not what a presentation shows — each of the defaults'
    /// text styles counted as one.
    pub elements: usize,
    /// The edits and presentations that name it, as `edit `id`` or
    /// `presentation `id``, in the order the map lists them. A
    /// replacement rewrites them too.
    pub definitions: Vec<String>,
}

/// A family a map names that this machine lacks: its text is drawn in
/// [`STAND_IN`] until the user installs it or picks a replacement.
pub type MissingFamily = NamedFamily;

/// Every installed family `doc` names, sorted by name: what a map asks of
/// the machine it is opened on. Reads no font system.
///
/// Cost: one walk of the tree (iterative, no work per depth), one look
/// per element at each presentation applied on the document, one name
/// comparison per element that names an installed family against the
/// families found so far, and one walk of each definition.
pub fn installed_families(doc: &Document) -> Vec<NamedFamily> {
    let mut found: Vec<NamedFamily> = Vec::new();
    let mut count = |family: &FamilyName| match found.iter_mut().find(|named| named.family == *family) {
        Some(named) => named.elements += 1,
        None => found.push(NamedFamily {
            family: family.clone(),
            elements: 1,
            definitions: Vec::new(),
        }),
    };
    for id in doc.tree().descendants() {
        let Some(element) = doc.own(id) else { continue };
        if let Some(family) = element
            .text_style()
            .and_then(|style| style.font.as_ref())
            .and_then(FontRef::installed)
        {
            count(family);
        }
    }
    for style in defaults_styles(doc.defaults()) {
        if let Some(family) = style.font.as_ref().and_then(FontRef::installed) {
            count(family);
        }
    }
    let definitions = doc.definitions();
    let mut named_by = |owner: String, name: &str| {
        let Ok(FontRef::Installed(family)) = crate::document::format::font(name) else {
            return;
        };
        let at = match found.iter().position(|named| named.family == family) {
            Some(at) => at,
            None => {
                found.push(NamedFamily {
                    family,
                    elements: 0,
                    definitions: Vec::new(),
                });
                found.len() - 1
            }
        };
        if !found[at].definitions.contains(&owner) {
            found[at].definitions.push(owner);
        }
    };
    for edit in &definitions.edits {
        edit.fonts(|name| named_by(format!("edit `{}`", edit.id), name));
    }
    for presentation in &definitions.presentations {
        presentation.fonts(|name| named_by(format!("presentation `{}`", presentation.id), name));
    }
    found.sort_by(|a, b| a.family.cmp(&b.family));
    found
}

/// Every installed family `doc` names that this machine lacks, sorted by
/// name: the families whose text is drawn in [`STAND_IN`], what the
/// missing-font prompt lists and IPC's `query.fonts` reports. Empty for a
/// map that names only compiled families, which costs no font system.
/// In the browser, which reads no installed font, every installed family
/// is missing.
///
/// Cost: [`installed_families`], and when the map names one, the font
/// system's family index ([`installed_family_loaded`](crate::font::fonts::installed_family_loaded))
/// — the host's font scan, if nothing has paid for it yet.
pub fn missing_families(doc: &Document) -> Vec<MissingFamily> {
    let mut named = installed_families(doc);
    if !named.is_empty() {
        named.retain(|named| !crate::font::fonts::installed_family_loaded(named.family.as_str()));
    }
    named
}

/// The steps of the one edit that rewrites every reference `doc`'s map
/// makes to the installed family `from` — every element's own text
/// style, each of the defaults', and the edits and presentations it
/// defines — to `to`, a compiled face or another family a map can name.
/// One request of these steps is one undo entry,
/// and its undo restores every reference.
///
/// The steps are one walk per element kind that names `from` (a
/// [`compose::set`] of `SetFont(to)` on its elements), one replace of
/// the defaults where they name it, and one op on the map element where
/// a definition does. Built from the map, not from what a presentation
/// shows on it (the module docs).
///
/// Errors: [`MutationError::AnyFont`] for a `to` no file can name — the
/// default face. Empty when `from` is named nowhere, or `to` is `from`.
///
/// Cost: one walk of the tree, with one look per element at each
/// presentation applied on the document, one allocation per element that
/// names `from`, and one walk of the definitions.
pub fn replace_steps(doc: &Document, from: &FamilyName, to: &FontRef) -> Result<Vec<DocStep>, MutationError> {
    if !crate::document::place::nameable_font(to) {
        return Err(MutationError::AnyFont {
            at: Default::default(),
        });
    }
    if to.installed() == Some(from) {
        return Ok(Vec::new());
    }
    let names = |style: &TextStyle| style.font.as_ref().and_then(FontRef::installed) == Some(from);
    let mut groups: Vec<(DocKind, Vec<NodeId>)> = Vec::new();
    for id in doc.tree().descendants() {
        let Some(element) = doc.own(id) else { continue };
        if !element.text_style().is_some_and(names) {
            continue;
        }
        let kind = element.kind();
        match groups.iter_mut().find(|(group, _)| *group == kind) {
            Some((_, ids)) => ids.push(id),
            None => groups.push((kind, vec![id])),
        }
    }
    let mut steps = Vec::new();
    for (kind, ids) in groups {
        let Some(mutation) = TextOp::SetFont(Some(to.clone())).on(kind) else {
            continue;
        };
        steps.extend(compose::set(doc, kind, vec![mutation], &ids)?);
    }
    if let Some((id, data)) = defaults(doc.tree()) {
        if defaults_styles(data).any(names) {
            let mut replaced = data.clone();
            for style in defaults_styles_mut(&mut replaced) {
                if names(style) {
                    style.font = Some(to.clone());
                }
            }
            steps.extend(compose::set(
                doc,
                DocKind::Defaults,
                vec![DocMutation::Defaults(DefaultsOp::Replace(Box::new(replaced)))],
                &[id],
            )?);
        }
    }
    if doc.definitions().name_family(from) {
        let replace = MapOp::ReplaceFontFamily {
            from: from.clone(),
            to: to.clone(),
        };
        steps.extend(compose::set(
            doc,
            DocKind::Map,
            vec![DocMutation::Map(replace)],
            &[doc.root()],
        )?);
    }
    Ok(steps)
}

/// Whether the change `records` describe left an installed family named
/// where it wrote: an element they put in the tree or changed names one
/// in its own text style as it now is, or they changed the defaults or
/// the definitions and those name one. What tells a caller that keeps
/// the missing-font notice whether a change can have added a missing
/// family, without the walk of [`missing_families`]: a change that writes no installed family
/// cannot add one. (Whether it took one away the records cannot say — an
/// element removed is no longer readable — so a caller that knows a
/// family is missing asks [`missing_families`] again on any change of
/// style; [`touched_style`].)
///
/// Cost: one read per element the records touched, as [`Document::own`]
/// reads it, and one walk of the definitions for a record that changed
/// them.
pub fn touched_names_installed(doc: &Document, records: &[ChangeRecord]) -> bool {
    let names_installed = |style: &TextStyle| style.font.as_ref().and_then(FontRef::installed).is_some();
    records.iter().any(|record| {
        let defined = record
            .inputs
            .iter()
            .any(|(_, kind)| *kind == InputKind::Definitions);
        (defined && doc.definitions().name_installed())
            || record.touched.iter().any(|(id, touch)| match touch {
                Touch::Field | Touch::Inserted | Touch::Moved => doc.own(*id).is_some_and(|element| {
                    if element.kind() == DocKind::Defaults {
                        defaults_styles(doc.defaults()).any(names_installed)
                    } else {
                        element.text_style().is_some_and(names_installed)
                    }
                }),
                Touch::Removed => false,
            })
    })
}

/// Whether the change `records` describe can have changed which fonts
/// the map names at all: one wrote an element's style, the defaults or
/// the definitions, or put an element in the tree or took one out. A
/// change of placement, palette binding, row or theme alone cannot.
/// Cost: one look per element the records touched; no allocation.
pub fn touched_style(records: &[ChangeRecord]) -> bool {
    records.iter().any(|record| {
        record
            .touched
            .iter()
            .any(|(_, touch)| matches!(touch, Touch::Inserted | Touch::Removed))
            || record.inputs.iter().any(|(_, kind)| {
                matches!(
                    kind,
                    InputKind::Style | InputKind::Defaults | InputKind::Definitions
                )
            })
    })
}

/// The defaults' text styles: the node's, a section's, a frame's, a
/// ring's, a label's and a span's.
fn defaults_styles(defaults: &DefaultsData) -> impl Iterator<Item = &TextStyle> {
    [
        &defaults.node.text,
        &defaults.section,
        &defaults.frame.text,
        &defaults.ring.text,
        &defaults.label.text,
        &defaults.span,
    ]
    .into_iter()
}

/// [`defaults_styles`], to change.
fn defaults_styles_mut(defaults: &mut DefaultsData) -> impl Iterator<Item = &mut TextStyle> {
    [
        &mut defaults.node.text,
        &mut defaults.section,
        &mut defaults.frame.text,
        &mut defaults.ring.text,
        &mut defaults.label.text,
        &mut defaults.span,
    ]
    .into_iter()
}
