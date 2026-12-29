// SPDX-License-Identifier: MPL-2.0

//! Installed font families a map names (#329): the report of where it
//! names each ([`installed_families`], [`missing_families`]) and the one
//! undoable edit that replaces one ([`replace_steps`]). Both over a chain
//! as deep as memory allows are `deep_tests`'
//! `do_document_deep_chain_reports_and_replaces_an_installed_family`,
//! which the wasm32 probe and the benches share.

use crate::arena::NodeId;
use crate::document::deps::InputKind;
use crate::document::element::{DocElement, DocKind};
use crate::document::fonts::{
    installed_families, missing_families, replace_steps, touched_names_installed, touched_style, NamedFamily,
};
use crate::document::format::{self, load};
use crate::document::ids::{Document, NodeIdent};
use crate::document::mutation::compose;
use crate::document::mutation::error::MutationError;
use crate::document::mutation::ops::{DocMutation, MapOp};
use crate::document::tests::edit_fuzz::check_font_replacement;
use crate::document::tests::presentation_fuzz::LIFECYCLE_MS;
use crate::document::values::{FamilyName, FontRef, PresentationId};
use crate::document::writer::{ChangeSource, EditRequest};
use crate::font::fonts::AppFont;
use crate::projection::tests::support::Projected;
use std::sync::Arc;

/// A map that names the installed family `Nope Sans` on a node, a
/// section, two spans and all six of the defaults' text styles — the
/// node's, a section's, a frame's, a ring's, a label's and a span's —
/// `Other Missing` on one span, and the compiled `Public Pixel` on
/// another; an edit and a presentation name `Nope Sans` too. No machine
/// this runs on has either installed family.
const MAP: &str = r#"{"format":1,"name":"fonts",
  "defaults":{"node":{"font":"Nope Sans"},"section":{"font":"Nope Sans"},"frame":{"font":"Nope Sans"},"ring":{"font":"Nope Sans"},"label":{"font":"Nope Sans"},"span":{"font":"Nope Sans"}},
  "edits":[{"id":"e","name":"E","reach":"subtree","target":"spans","mutations":[{"span":{"text":{"set_font":"Nope Sans"}}}]}],
  "presentations":[{"id":"p","name":"P","play":"hold","target":"spans","mutations":[{"span":{"text":{"set_font":"Nope Sans"}}}]}],
  "nodes":[
    {"id":1,"position":[0.0,0.0],"font":"Nope Sans","sections":[
      {"font":"Nope Sans","spans":[{"text":"a","font":"Nope Sans"},{"text":"b","font":"Other Missing"}]},
      {"spans":[{"text":"c","font":"Nope Sans"},{"text":"d","font":"Public Pixel"}]}]}]}"#;

/// The installed family `name`.
fn family(name: &str) -> FamilyName {
    match format::font(name) {
        Ok(FontRef::Installed(family)) => family,
        other => panic!("precondition: {name:?} is an installed family, not {other:?}"),
    }
}

/// Every element's own font, in tree order, then each of the defaults'
/// six text styles' — the node's, a section's, a frame's, a ring's, a
/// label's and a span's — read field by field here, not through the
/// walk the code under test uses.
fn fonts(doc: &Document) -> Vec<(NodeId, Option<FontRef>)> {
    let mut out: Vec<(NodeId, Option<FontRef>)> = doc
        .tree()
        .descendants()
        .filter_map(|id| Some((id, doc.get(id)?.text_style()?.font.clone())))
        .collect();
    let defaults = doc.defaults();
    for style in [
        &defaults.node.text,
        &defaults.section,
        &defaults.frame.text,
        &defaults.ring.text,
        &defaults.label.text,
        &defaults.span,
    ] {
        out.push((doc.root(), style.font.clone()));
    }
    out
}

/// The report's rows, as `(family, elements, definitions)`.
fn rows(named: &[NamedFamily]) -> Vec<(String, usize, Vec<String>)> {
    named
        .iter()
        .map(|named| {
            (
                named.family.to_string(),
                named.elements,
                named.definitions.clone(),
            )
        })
        .collect()
}

#[test]
fn test_the_report_names_every_installed_family_and_counts_where_the_map_names_it() {
    // Exact counts: `Nope Sans` on the node, the first section, two
    // spans and the defaults' six text styles is 10; `Other Missing` on
    // one span is 1; the compiled family is not listed; the edit and the
    // presentation that name `Nope Sans` are listed by id. Neither family
    // is installed anywhere this runs, so the missing report is the same.
    // Controls: counting only spans turns the first count red at 8;
    // skipping the defaults turns it red at 4; dropping any one of the
    // six from `defaults_styles` turns it red at 9; listing a compiled
    // family adds a row; not walking the presentations drops its id.
    let doc = load(MAP).expect("the map loads");
    let expected = vec![
        (
            "Nope Sans".to_string(),
            10,
            vec!["edit `e`".to_string(), "presentation `p`".to_string()],
        ),
        ("Other Missing".to_string(), 1, Vec::new()),
    ];
    assert_eq!(rows(&installed_families(&doc)), expected);
    assert_eq!(
        rows(&missing_families(&doc)),
        expected,
        "neither is installed here"
    );
}

#[test]
fn test_a_map_that_names_only_compiled_families_reports_none() {
    // Control: the same report on a map without an installed family is
    // empty, so the rows above come from what the map names; and its own
    // control, the tree walk counting compiled faces under their names
    // too, turns the first arm red.
    let doc = load(r#"{"format":1,"name":"f","nodes":[{"id":1,"position":[0.0,0.0],"font":"Public Pixel","sections":[{"spans":[{"text":"a","font":"Galatia SIL"}]}]}]}"#)
        .expect("the map loads");
    assert!(installed_families(&doc).is_empty());
    assert!(missing_families(&doc).is_empty());
}

#[test]
fn test_a_replacement_rewrites_every_reference_as_one_edit_that_undo_reverts() {
    // #329: picking a replacement rewrites the map's references to the
    // family — every element that names it in its own style, the
    // defaults, and the edit and the presentation (#392) — as one
    // request: one history entry, whose undo restores every reference
    // exactly and whose redo makes them the replacement again. Nothing
    // else is touched: `Other Missing` and `Public Pixel` keep their
    // spans. So the report no longer lists the family, and lists it
    // again, both definitions with it, after the undo.
    //
    // Controls: `replace_steps` without the defaults' step turns the
    // defaults arms red (still `Nope Sans`); dropping any one of the six
    // from `defaults_styles_mut` turns that style's arm red; with one
    // request per kind
    // instead of one request, the history grows by 4 and turns its arm
    // red; a step that sets every element's font turns the untouched arm
    // red; without the map element's step the report lists the family
    // with no element and both definitions.
    let mut doc = load(MAP).expect("the map loads");
    let before = fonts(&doc);
    let listed = rows(&installed_families(&doc));
    let history = doc.history().count();
    let from = family("Nope Sans");
    let to = FontRef::Compiled(AppFont::PublicPixel);
    let named = before
        .iter()
        .filter(|(_, font)| font.as_ref().and_then(FontRef::installed) == Some(&from))
        .count();
    assert_eq!(named, 10, "precondition: the map names the family ten times");
    let steps = replace_steps(&doc, &from, &to).expect("the steps");
    doc.apply(EditRequest::new(steps, "font replace"), ChangeSource::Action)
        .expect("the replacement applies");
    let after = fonts(&doc);
    assert_eq!(doc.history().count(), history + 1, "one undo entry");
    for ((id, was), (_, now)) in before.iter().zip(&after) {
        if was.as_ref().and_then(FontRef::installed) == Some(&from) {
            assert_eq!(
                now.as_ref(),
                Some(&to),
                "{id:?}: the reference is the replacement"
            );
        } else {
            assert_eq!(
                now, was,
                "{id:?}: an element that named another face is untouched"
            );
        }
    }
    assert_eq!(
        rows(&installed_families(&doc)),
        vec![("Other Missing".to_string(), 1, Vec::new())],
        "nothing in the map names it any more"
    );
    doc.undo().expect("the replacement undoes");
    assert_eq!(fonts(&doc), before, "undo restores every reference");
    assert_eq!(rows(&installed_families(&doc)), listed, "the definitions' too");
    doc.redo().expect("the replacement redoes");
    assert_eq!(fonts(&doc), after, "redo makes them the replacement again");
    assert_eq!(
        rows(&installed_families(&doc)),
        vec![("Other Missing".to_string(), 1, Vec::new())]
    );
}

/// Definitions that name `Nope Sans` at every place one can: written by
/// an op on each kind of element that has a text style, asked for by an
/// edit's filter and a presentation's, and inside a mutator two levels
/// down, by a macro and by a `repeat_while`. It is also an edit's name,
/// a presentation's description and the text an edit writes, which are
/// no font. `Other Missing` is named beside it.
const SITES: &str = r#"{"format":1,"name":"Nope Sans",
  "edits":[
    {"id":"ops","name":"Nope Sans","reach":"self","target":"node","mutator":
      {"void":{"kind":"node","channel":0,"children":[
        {"macro":{"kind":"node","channel":0,"mutations":[{"node":{"text":{"set_font":"Nope Sans"}}}]}},
        {"macro":{"kind":"section","channel":0,"mutations":[{"section":{"text":{"set_font":"Nope Sans"}}}]}},
        {"macro":{"kind":"frame","channel":0,"mutations":[{"frame":{"text":{"set_font":"Nope Sans"}}}]}},
        {"macro":{"kind":"ring","channel":0,"mutations":[{"ring":{"text":{"set_font":"Nope Sans"}}}]}},
        {"macro":{"kind":"label","channel":0,"mutations":[{"label":{"text":{"set_font":"Nope Sans"}}}]}},
        {"macro":{"kind":"cap_start","channel":0,"mutations":[
          {"cap":{"set_font":"Nope Sans"}},{"cap":{"set_font":"Other Missing"}},{"cap":{"set_font":null}}]}}]}}},
    {"id":"spans","name":"S","reach":"subtree","target":"spans","mutations":[
      {"span":{"text":{"set_font":"Nope Sans"}}},{"span":{"set_text":"Nope Sans"}}]},
    {"id":"filter","name":"F","reach":"subtree","target":"spans",
      "filter":{"fields":[[{"font":"Nope Sans"},{"Equals":false}],[{"font":"Other Missing"},{"Equals":true}]]},
      "mutations":[{"span":{"text":{"set_size":20.0}}}]},
    {"id":"mutator","name":"M","reach":"self","target":"node","mutator":
      {"void":{"kind":"node","channel":0,"children":[
        {"instruction":{"kind":"node","channel":0,"instruction":
          {"repeat_while":{"fields":[[{"font":"Nope Sans"},{"Equals":true}]]}},"children":[
            {"macro":{"kind":"span","channel":0,"mutations":[{"span":{"text":{"set_font":"Nope Sans"}}}]}}]}}]}}}],
  "presentations":[{"id":"p","name":"P","description":"Nope Sans","play":"hold","target":"spans",
    "filter":{"fields":[[{"font":"Nope Sans"},{"Equals":true}]]},
    "mutations":[{"span":{"text":{"set_font":"Nope Sans"}}}]}],
  "nodes":[{"id":1,"position":[0.0,0.0],"sections":[{"spans":[{"text":"Nope Sans"}]}]}]}"#;

#[test]
fn test_the_rewrite_reaches_every_family_the_report_finds() {
    // #392: the walk that rewrites the definitions reaches every name
    // the walk that reports them finds, and nothing that is no font. The
    // map the replacement leaves is held to the file: the text it saved
    // to before with the new name at every `font` and `set_font` and
    // nothing else changed; that loads back, and undo and redo save to
    // the two texts to the byte (`check_font_replacement`).
    //
    // Controls: `families_mut` passing over an edit's filter, a
    // presentation's filter, a presentation's mutations, a `repeat_while`
    // or a macro, or `text_op` over any one element's text op, each leaves
    // the old name at that place, and turns this red.
    let doc = load(SITES).expect("the map loads");
    let mut named = 0;
    for edit in &doc.definitions().edits {
        edit.fonts(|name| named += usize::from(name == "Nope Sans"));
    }
    for presentation in &doc.definitions().presentations {
        presentation.fonts(|name| named += usize::from(name == "Nope Sans"));
    }
    let written = SITES.matches(r#"font":"Nope Sans""#).count();
    assert_eq!(
        (named, written),
        (12, 12),
        "precondition: the report finds every one"
    );
    check_font_replacement(doc).unwrap_or_else(|why| panic!("{why}"));
}

#[test]
fn test_only_a_replacement_the_definitions_name_changes_them() {
    // The definitions are one shared value on the map element. A
    // replacement they do not name, and every other change of the map
    // element, leaves that very value; one they name writes another, and
    // its undo puts the first back, not a copy. The records say which:
    // `InputKind::Definitions` is what tells a caller that keeps the
    // missing-font notice to look again.
    // Controls: `MapOp::ReplaceFontFamily` rewriting without asking
    // whether a definition names the family turns the direct arm red;
    // `replace_steps` adding its step always turns the count of steps
    // red; dropping `InputKind::Definitions` from `deps::classify`, from
    // `touched_style` or from `touched_names_installed` turns the
    // record arms red.
    let mut doc = load(MAP).expect("the map loads");
    let first = Arc::clone(doc.shared_definitions());
    let to = FontRef::Compiled(AppFont::PublicPixel);
    let other = family("Other Missing");
    let defined = |doc: &mut Document| {
        let records = doc.take_changes();
        (
            records
                .iter()
                .flat_map(|record| &record.inputs)
                .any(|(_, kind)| *kind == InputKind::Definitions),
            touched_style(&records),
            touched_names_installed(doc, &records),
        )
    };
    let on_the_map = |doc: &Document, op: MapOp| {
        compose::set(doc, DocKind::Map, vec![DocMutation::Map(op)], &[doc.root()]).expect("the steps")
    };

    let steps = replace_steps(&doc, &other, &to).expect("the steps");
    assert_eq!(steps.len(), 1, "one step, on the one span");
    doc.apply(EditRequest::new(steps, "font replace"), ChangeSource::Action)
        .expect("the replacement applies");
    let direct = MapOp::ReplaceFontFamily {
        from: other,
        to: to.clone(),
    };
    for op in [direct, MapOp::SetName("renamed".to_string())] {
        doc.take_changes();
        let steps = on_the_map(&doc, op);
        doc.apply(EditRequest::new(steps, "map"), ChangeSource::Action)
            .expect("the op applies");
        assert!(!defined(&mut doc).0, "no definition changed");
    }
    assert!(
        Arc::ptr_eq(doc.shared_definitions(), &first),
        "nor was one copied"
    );

    // Only the definitions name it now, so a record that did not say they
    // changed would say nothing.
    let from = family("Nope Sans");
    let op = MapOp::ReplaceFontFamily { from, to };
    let steps = on_the_map(&doc, op);
    doc.apply(EditRequest::new(steps, "definitions"), ChangeSource::Action)
        .expect("the op applies");
    assert!(!Arc::ptr_eq(doc.shared_definitions(), &first));
    assert_eq!(
        defined(&mut doc),
        (true, true, false),
        "changed, and naming no installed family"
    );
    doc.undo().expect("undone");
    assert!(
        Arc::ptr_eq(doc.shared_definitions(), &first),
        "the undo puts the first back"
    );
    assert_eq!(defined(&mut doc), (true, true, true), "which names one again");
}

#[test]
fn test_a_playing_presentation_keeps_its_body_until_it_ends_when_its_definition_is_rewritten() {
    // #392: what plays was read off its definition when it started. A
    // replacement, its undo and its redo while `p` plays change what `p`
    // *is*, not what is playing: every span goes on showing the font it
    // was started with, and the map under it is the replacement's. The
    // next start after it has ended reads the definition as it then
    // stands; a start while it plays restarts what plays. Through all of
    // it the layers kept up to date equal a full projection.
    // Control: `Definitions::replace_family` passing over the
    // presentations turns the last start red (`Nope Sans` again).
    let mut projected = Projected::new(load(MAP).expect("the map loads"));
    let from = family("Nope Sans");
    let to = FontRef::Compiled(AppFont::PublicPixel);
    let node = projected.doc.node_by_ident(NodeIdent(1)).expect("the node");
    let shown = |doc: &Document| -> Vec<Option<FontRef>> {
        doc.tree()
            .descendants()
            .filter_map(|id| match doc.get(id)? {
                DocElement::Span(span) => Some(span.style.font.clone()),
                _ => None,
            })
            .collect()
    };
    let old = vec![Some(FontRef::Installed(from.clone())); 4];
    let new = vec![Some(to.clone()); 4];
    let p = PresentationId(0);
    let start = |doc: &mut Document, now: f64| {
        doc.start_defined(p, &[node], now)
            .expect("the map defines it")
            .expect("it starts")
    };
    let step = |projected: &mut Projected, when: &str| {
        projected.sync_and_discard();
        projected.check().unwrap_or_else(|why| panic!("{when}: {why}"));
    };
    start(&mut projected.doc, 0.0);
    projected.doc.tick_presentations(1.0);
    step(&mut projected, "started");
    assert_eq!(shown(&projected.doc), old, "precondition: it plays");

    let steps = replace_steps(&projected.doc, &from, &to).expect("the steps");
    projected
        .doc
        .apply(EditRequest::new(steps, "font replace"), ChangeSource::Action)
        .expect("the replacement applies");
    step(&mut projected, "replaced");
    assert_eq!(shown(&projected.doc), old, "it plays on as it was started");
    projected.doc.undo().expect("undone");
    step(&mut projected, "undone");
    assert_eq!(shown(&projected.doc), old);
    projected.doc.redo().expect("redone");
    step(&mut projected, "redone");
    assert_eq!(shown(&projected.doc), old);
    start(&mut projected.doc, 1.5);
    step(&mut projected, "restarted");
    assert_eq!(shown(&projected.doc), old, "a restart is of what plays");

    assert_eq!(projected.doc.stop_defined(p, &[node], 2.0), 1, "it is stopped");
    projected.doc.tick_presentations(LIFECYCLE_MS);
    assert_eq!(projected.doc.presentations().count(), 0, "and over");
    step(&mut projected, "over");
    assert_eq!(
        installed_families(&projected.doc).len(),
        1,
        "the map under it names only the other family"
    );
    start(&mut projected.doc, LIFECYCLE_MS + 1.0);
    projected.doc.tick_presentations(LIFECYCLE_MS + 2.0);
    step(&mut projected, "started again");
    assert_eq!(
        shown(&projected.doc),
        new,
        "the next start reads the rewritten definition"
    );
}

#[test]
fn test_a_playing_presentation_neither_counts_nor_is_written_by_a_replacement() {
    // A presentation writes the tree it plays on, so while `p` plays every
    // span shows `Nope Sans`, the two that name another face included.
    // The report counts what the map names, and the replacement writes
    // what the map names: neither span is written, and once the
    // presentation is over both are as the map had them. And what the
    // replacement wrote names no installed family, though the spans it
    // wrote still show one.
    // Control: a walk reading the element as shown (`Document::get`)
    // instead of as the map has it (`Document::own`) turns its arm red —
    // the report at 12 elements, the replacement at `Other Missing` and
    // `Public Pixel` gone from the map, `touched_names_installed` at the
    // family the written spans show.
    let mut doc = load(MAP).expect("the map loads");
    let before = fonts(&doc);
    let from = family("Nope Sans");
    let named = |doc: &Document| {
        fonts(doc)
            .iter()
            .filter(|(_, font)| font.as_ref().and_then(FontRef::installed) == Some(&from))
            .count()
    };
    let node = doc.node_by_ident(NodeIdent(1)).expect("the node");
    doc.start_defined(PresentationId(0), &[node], 0.0)
        .expect("the map defines it")
        .expect("it starts");
    doc.tick_presentations(1.0);
    assert_eq!(named(&doc), 12, "precondition: every span shows the family");
    assert_eq!(
        installed_families(&doc)[0].elements,
        10,
        "the map names it ten times"
    );
    let to = FontRef::Compiled(AppFont::PublicPixel);
    let steps = replace_steps(&doc, &from, &to).expect("the steps");
    doc.take_changes();
    doc.apply(EditRequest::new(steps, "font replace"), ChangeSource::Action)
        .expect("the replacement applies");
    let records = doc.take_changes();
    assert!(
        records
            .iter()
            .flat_map(|record| &record.touched)
            .any(|(id, _)| doc
                .get(*id)
                .and_then(|element| element.text_style()?.font.as_ref()?.installed())
                == Some(&from)),
        "precondition: a written span still shows the family"
    );
    assert!(
        !touched_names_installed(&doc, &records),
        "the map names no installed family where it was written"
    );
    let map = doc.without_presentations();
    for ((id, was), (_, now)) in before.iter().zip(fonts(&map)) {
        let expected = match was.as_ref().and_then(FontRef::installed) == Some(&from) {
            true => Some(to.clone()),
            false => was.clone(),
        };
        assert_eq!(now, expected, "{id:?}: only what the map names is written");
    }
}

#[test]
fn test_a_replacement_may_be_an_installed_family_and_never_the_default_face() {
    // A replacement is any family a map can name: another installed one
    // is, the default face is not (a file cannot name it), and replacing
    // a family with itself, or one the map names nowhere, is no step.
    // Controls: `replace_steps` not refusing a face no file can name turns
    // the default-face arm red; not returning early for a family replaced
    // by itself turns the self-replacement arm red.
    let doc = load(MAP).expect("the map loads");
    let from = family("Nope Sans");
    let other = FontRef::Installed(family("Other Missing"));
    assert!(!replace_steps(&doc, &from, &other).expect("the steps").is_empty());
    assert!(matches!(
        replace_steps(&doc, &from, &FontRef::DEFAULT),
        Err(MutationError::AnyFont { .. })
    ));
    assert!(replace_steps(&doc, &from, &FontRef::Installed(from.clone()))
        .expect("the steps")
        .is_empty());
    assert!(replace_steps(&doc, &family("Named Nowhere"), &other)
        .expect("the steps")
        .is_empty());
}
