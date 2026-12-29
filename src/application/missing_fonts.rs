// SPDX-License-Identifier: MPL-2.0

//! The missing-font prompt (#329): what the app tells the user when a
//! map names installed font families this machine lacks, and the two
//! ways out it offers — install the font, then rescan; or pick a
//! replacement, which rewrites the map's references to the family, those
//! of the edits and presentations it defines included, as one undoable
//! edit.
//!
//! The report itself is the document's
//! ([`baumhard::document::fonts::missing_families`]), computed when it is
//! asked for; the notice is kept true to the map by the document after
//! every change that can alter what is missing
//! (`MindMapDocument::refresh_font_notice`). This module says it:
//!
//! - **[`on_open`]**, when a map is opened (at startup, and by `open` /
//!   `new`), before its view is projected: on native, one rescan of the
//!   host if the map lacks a family, so a font installed since launch is
//!   drawn without a restart; then the notice.
//! - **The notice** ([`notice`]), on the status line, on both targets,
//!   until the user dismisses it (`ExitMode`, the status line's own
//!   dismissal) or resolves the last missing family, and again whenever
//!   what is missing changes — an undo that brings a family back, a
//!   `font family=` that names one. A family that differs from a loaded
//!   one only in case, or begins exactly one, is offered as what was
//!   probably meant ([`suggestion`]): a name a map can hold need not be
//!   installed anywhere (#329), so a typo is not refused, and this is
//!   where it shows.
//! - **The prompt** (`report_lines`, `replace_line`): on native the
//!   console opens with the report and a pre-filled
//!   `font replace "<family>" ` line, its completion offering every
//!   family a map can name. It does not hold the map: the map is drawn
//!   and loaded behind it, and Escape closes it like any console.
//!   The browser has no console shell (CLAUDE.md "Dual-target status"),
//!   so there it is the notice, and the same choice over IPC
//!   (`query.fonts`, `act.action ReplaceFontFamily`).
//! - **The replacement** ([`replace`]), one request through the writer,
//!   which the console's `font replace`, the `ReplaceFontFamily` Action
//!   and IPC share.

use baumhard::document::fonts::{missing_families, MissingFamily, STAND_IN};
use baumhard::document::values::FontRef;
use baumhard::document::writer::ChangeSource;

#[cfg(not(target_arch = "wasm32"))]
use crate::application::console::OutputLine;
use crate::application::document::MindMapDocument;
use crate::application::fields::{self, Refused};

/// What opening `doc` does about the fonts it names, before its view is
/// projected: on native, look the host up again if the font system
/// lacks an installed family it names
/// (`baumhard::font::fonts::rescan_installed`, native only), so a
/// font installed since this process started is drawn; then set the
/// notice. Returns the families still missing.
///
/// `at_launch` is the first open, at startup: there the font system has
/// just been built with a scan of the host, so the rescan is skipped
/// while that scan is the latest
/// (`baumhard::font::fonts::rescan_installed_at_launch`) — one scan at
/// launch, not two back to back. Every later open (`open`, `new`)
/// rescans.
///
/// A map that names only compiled families returns at once: no rescan,
/// no font system read. The browser reads no installed font, so there
/// every installed family a map names is missing.
///
/// Cost: [`missing_families`]; when one is missing on native, one host
/// font scan, unless `at_launch` and the build's scan is the latest.
pub(crate) fn on_open(doc: &mut MindMapDocument, at_launch: bool) -> Vec<MissingFamily> {
    #[cfg_attr(target_arch = "wasm32", allow(unused_mut))]
    let mut missing = missing_families(doc.doc());
    #[cfg(target_arch = "wasm32")]
    let _ = at_launch;
    #[cfg(not(target_arch = "wasm32"))]
    if !missing.is_empty() {
        let names = missing.iter().map(|missing| missing.family.as_str());
        let changed = if at_launch {
            baumhard::font::fonts::rescan_installed_at_launch(names)
        } else {
            baumhard::font::fonts::rescan_installed(names)
        };
        if !changed.is_empty() {
            log::info!("fonts: the host's fonts have changed since they were last read: {changed:?}");
            // Asked again: a rescan also drops a family uninstalled since.
            missing = missing_families(doc.doc());
        }
    }
    if !missing.is_empty() {
        log::warn!(
            "fonts: this map names {} this machine lacks, drawn in {STAND_IN}: {}",
            plural(missing.len(), "font", "fonts"),
            names(&missing)
        );
    }
    doc.note_missing_fonts(&missing);
    missing
}

/// The status line's notice for `missing`: `None` when nothing is.
/// Short, because it is a status line; each family that looks like a
/// typo of a loaded one is followed by what was probably meant
/// ([`suggestion`]). O(the names' length), and one scan of the loaded
/// families per missing one.
pub(crate) fn notice(missing: &[MissingFamily]) -> Option<String> {
    if missing.is_empty() {
        return None;
    }
    Some(format!(
        "{} missing, drawn in {STAND_IN}: {}",
        plural(missing.len(), "font", "fonts"),
        missing
            .iter()
            .map(|missing| {
                let name = missing.family.as_str();
                match suggestion(name) {
                    Some(meant) => format!("\"{name}\" (did you mean \"{meant}\"?)"),
                    None => format!("\"{name}\""),
                }
            })
            .collect::<Vec<_>>()
            .join(", ")
    ))
}

/// The loaded family `name` probably meant, when it is not one: the one
/// whose name differs from it only in case, else the one loaded family
/// whose name begins with it, ignoring case (`Galatia` for
/// `Galatia SIL`). `None` for a loaded family's own name, and where no
/// family, or more than one, begins with it. What a family that is not
/// installed here — which a map may hold, so a typo is not refused — is
/// offered (#329, the review of #390).
///
/// Cost: [`loaded_families`](baumhard::font::fonts::loaded_families) and
/// one scan of it.
pub(crate) fn suggestion(name: &str) -> Option<String> {
    let families = baumhard::font::fonts::loaded_families();
    if families.iter().any(|family| family.name == name) {
        return None;
    }
    if let Some(family) = families
        .iter()
        .find(|family| family.name.eq_ignore_ascii_case(name))
    {
        return Some(family.name.clone());
    }
    let lower = name.to_lowercase();
    let mut begun = families
        .iter()
        .filter(|family| family.name.to_lowercase().starts_with(&lower));
    match (begun.next(), begun.next()) {
        (Some(family), None) if !lower.is_empty() => Some(family.name.clone()),
        _ => None,
    }
}

/// What the console says after setting the family `font`, when this
/// machine does not have it: that its text is drawn in the stand-in, and
/// what was probably meant ([`suggestion`]). `None` for a compiled face
/// and for an installed family this machine has. One body for every
/// verb that sets a family. Cost: [`suggestion`], for an installed
/// family this machine lacks.
pub(crate) fn not_installed(font: &FontRef) -> Option<String> {
    let FontRef::Installed(family) = font else {
        return None;
    };
    let name = family.as_str();
    if baumhard::font::fonts::installed_family_loaded(name) {
        return None;
    }
    Some(match suggestion(name) {
        Some(meant) => {
            format!("\"{name}\" is not installed here, drawn in {STAND_IN} (did you mean \"{meant}\"?)")
        }
        None => format!("\"{name}\" is not installed here, drawn in {STAND_IN}"),
    })
}

/// The prompt's report: which families are missing, where the map names
/// them, what their text is drawn in, and the two ways out. One line
/// each.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn report_lines(missing: &[MissingFamily]) -> Vec<OutputLine> {
    let mut lines = vec![OutputLine::plain(format!(
        "This map names {} this machine lacks. Its text is drawn in {STAND_IN} until you choose:",
        plural(missing.len(), "font", "fonts")
    ))];
    for family in missing {
        let mut line = format!(
            "  \"{}\" — {}",
            family.family,
            plural(family.elements, "element", "elements")
        );
        if !family.definitions.is_empty() {
            line.push_str(&format!("; also named by {}", family.definitions.join(", ")));
        }
        lines.push(OutputLine::plain(line));
    }
    lines.push(OutputLine::plain(
        "Install it, then `font rescan` (or open the map again);",
    ));
    lines.push(OutputLine::plain(
        "or replace it: `font replace \"<family>\" <font>`, one edit that undo reverts. Esc closes this.",
    ));
    lines
}

/// The console line the prompt is opened with: `font replace "<family>" `
/// for the first missing family, so the completion offers the fonts it
/// could be replaced with. `None` when nothing is missing.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn replace_line(missing: &[MissingFamily]) -> Option<String> {
    missing
        .first()
        .map(|family| format!("font replace \"{}\" ", family.family))
}

/// Replace every reference `doc`'s map makes to the installed family
/// `family`, in its elements and in the edits and presentations it
/// defines, with `with`, a family a map can name, as one request through
/// the writer — one undo entry, whose undo restores them all — declared
/// by `source`; then set the notice to what is still missing. `Ok(false)`
/// when the map names `family` nowhere. The one body of the console's
/// `font replace`, the `ReplaceFontFamily` Action and IPC.
///
/// Errors: `family` that is a compiled face's name or no family name, a
/// `with` that cannot be one, and whatever the writer refuses.
///
/// Cost: one walk of the tree and one of the definitions for the steps,
/// the request, and
/// [`missing_families`].
pub(crate) fn replace(
    doc: &mut MindMapDocument,
    family: &str,
    with: &str,
    source: ChangeSource,
) -> Result<bool, Refused> {
    let from = match baumhard::document::format::font(family) {
        Ok(FontRef::Installed(from)) => from,
        Ok(FontRef::Compiled(_)) => {
            return Err(Refused::Because(format!(
                "font replace: '{family}' is compiled in, not an installed family"
            )))
        }
        Err(fault) => return Err(Refused::Because(format!("font replace: '{family}': {fault}"))),
    };
    let to = baumhard::document::format::font(with)
        .map_err(|fault| Refused::Because(format!("font replace: '{with}': {fault}")))?;
    let steps =
        baumhard::document::fonts::replace_steps(doc.doc(), &from, &to).map_err(|error| error.to_string());
    let applied = fields::apply(doc, steps, "font replace", source)?;
    let missing = missing_families(doc.doc());
    doc.note_missing_fonts(&missing);
    Ok(applied)
}

/// What a rescan of the host's fonts did ([`rescan`]).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct Rescan {
    /// Every family a face was added or removed of, sorted; empty when the
    /// host's fonts are as they were. Whatever drew in one of them, or in
    /// a face only tried last, may be drawn otherwise now, so the caller
    /// hands them to the open view (`MapView::faces_changed`).
    pub(crate) changed: Vec<String>,
    /// What happened, in one line for the console.
    pub(crate) report: String,
}

/// Look the host up again and bring the font system to the fonts installed
/// on it now (`baumhard::font::fonts::rescan_host`), whether or not `doc`'s
/// map lacks one: what `font rescan` and the `RescanFonts` Action do once
/// the user has installed or removed a font. Sets the notice to what the
/// map lacks after it. Native only: the browser reads no installed font.
///
/// Cost: one host font scan and [`missing_families`].
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn rescan(doc: &mut MindMapDocument) -> Rescan {
    use baumhard::font::fonts::{installed_family_loaded, loaded_families, rescan_host};
    let before = loaded_families();
    let changed = rescan_host();
    let still = missing_families(doc.doc());
    doc.note_missing_fonts(&still);
    let (mut found, mut updated, mut removed) = (Vec::new(), Vec::new(), Vec::new());
    for family in &changed {
        if !installed_family_loaded(family) {
            removed.push(family.as_str());
        } else if before.iter().any(|loaded| loaded.name == *family) {
            updated.push(family.as_str());
        } else {
            found.push(family.as_str());
        }
    }
    let did = [("found", found), ("updated", updated), ("removed", removed)]
        .into_iter()
        .filter(|(_, families)| !families.is_empty())
        .map(|(what, families)| format!("{what} {}", some_of(&families)))
        .collect::<Vec<_>>();
    let did = if did.is_empty() {
        "the installed fonts have not changed".to_string()
    } else {
        did.join("; ")
    };
    let lacks = doc.font_notice().unwrap_or("no font is missing");
    Rescan {
        report: format!("font rescan: {did}; {lacks}"),
        changed,
    }
}

/// `families`, comma-separated, the first `NAMED` of them by name and
/// the rest by their number: a rescan after a font package was installed
/// can find hundreds.
#[cfg(not(target_arch = "wasm32"))]
fn some_of(families: &[&str]) -> String {
    /// The most families named.
    const NAMED: usize = 8;
    let named = families[..families.len().min(NAMED)].join(", ");
    match families.len().saturating_sub(NAMED) {
        0 => named,
        more => format!("{named} and {more} more"),
    }
}

/// `query.fonts`' reply for `doc` (`format/ipc.md` §`query.fonts`):
/// every loaded family and its source, the installed families the map
/// names and whether this machine has each, the names of those it lacks,
/// and the stand-in their text is drawn in. Read-only.
///
/// Cost: the family index (the host's font scan, if nothing has paid
/// for it) and [`installed_families`](baumhard::document::fonts::installed_families).
pub(crate) fn ipc_json(doc: &MindMapDocument) -> serde_json::Value {
    use baumhard::font::fonts::{installed_family_loaded, loaded_families, FamilySource};
    let families: Vec<serde_json::Value> = loaded_families()
        .iter()
        .map(|family| {
            serde_json::json!({
                "name": family.name,
                "source": match family.source {
                    FamilySource::Compiled(_) => "compiled",
                    FamilySource::Installed => "installed",
                },
            })
        })
        .collect();
    let mut missing = Vec::new();
    let named: Vec<serde_json::Value> = baumhard::document::fonts::installed_families(doc.doc())
        .into_iter()
        .map(|named| {
            let installed = installed_family_loaded(named.family.as_str());
            if !installed {
                missing.push(named.family.to_string());
            }
            serde_json::json!({
                "family": named.family.as_str(),
                "installed": installed,
                "elements": named.elements,
                "definitions": named.definitions,
            })
        })
        .collect();
    serde_json::json!({
        "families": families,
        "named": named,
        "missing": missing,
        "stand_in": STAND_IN,
    })
}

/// The missing families' names, quoted and comma-separated.
fn names(missing: &[MissingFamily]) -> String {
    missing
        .iter()
        .map(|missing| format!("\"{}\"", missing.family))
        .collect::<Vec<_>>()
        .join(", ")
}

/// `n` and the noun for one or for many: `1 font`, `2 fonts`.
fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::application::console::parser::{parse, Args, ParseResult};
    use crate::application::console::{ConsoleEffects, ConsoleSideEffect, ExecResult};

    /// A map naming the installed family `Nope Sans` on a node and a
    /// span, `Other Missing` on a span, and the compiled `Public Pixel`
    /// on another. Neither installed family is installed anywhere this
    /// runs.
    const MAP: &str = r#"{"format":1,"name":"f","nodes":[{"id":1,"position":[0.0,0.0],"font":"Nope Sans","sections":[{"spans":[{"text":"a","font":"Nope Sans"},{"text":"b","font":"Other Missing"},{"text":"c","font":"Public Pixel"}]}]}]}"#;

    fn doc() -> MindMapDocument {
        MindMapDocument::from_json_str(MAP, None, 50).expect("the map loads")
    }

    /// Run the console line `line` on `doc`: its message, or its refusal,
    /// and the side effect it asked for.
    fn line(doc: &mut MindMapDocument, line: &str) -> (Result<String, String>, Option<ConsoleSideEffect>) {
        let ParseResult::Ok { cmd, args } = parse(line) else {
            panic!("{line:?} does not parse");
        };
        let mut effects = ConsoleEffects::new(doc);
        let result = match (cmd.execute)(&Args::new(&args), &mut effects) {
            ExecResult::Ok(message) => Ok(message),
            ExecResult::Lines(lines) => Ok(lines.into_iter().map(|l| l.text).collect::<Vec<_>>().join("\n")),
            ExecResult::Err(message) => Err(message),
        };
        (result, effects.side_effect.take())
    }

    /// **Opening a map that names fonts this machine lacks says so**: the
    /// notice names both families, by name, sorted, with the stand-in;
    /// a map that names only compiled families gets none, and the
    /// status line's dismissal clears it. Controls: the compiled map,
    /// through the same `on_open`, leaves no notice; `on_open` not noting
    /// what is missing turns the notice arm red.
    #[test]
    fn test_opening_a_map_with_missing_fonts_sets_the_notice() {
        let mut doc = doc();
        let missing = on_open(&mut doc, false);
        assert_eq!(
            missing.iter().map(|m| m.family.to_string()).collect::<Vec<_>>(),
            ["Nope Sans", "Other Missing"]
        );
        assert_eq!(
            doc.font_notice(),
            Some("2 fonts missing, drawn in Inter Variable: \"Nope Sans\", \"Other Missing\"")
        );
        let mut compiled = MindMapDocument::from_json_str(
            r#"{"format":1,"name":"f","nodes":[{"id":1,"position":[0.0,0.0],"font":"Public Pixel"}]}"#,
            None,
            50,
        )
        .expect("the map loads");
        assert!(on_open(&mut compiled, false).is_empty());
        assert_eq!(compiled.font_notice(), None, "control: nothing is missing");
        doc.dismiss_status();
        assert_eq!(doc.font_notice(), None, "dismissed with the status line");
    }

    /// Every glyph `doc` draws, as its face, glyph id and position on its
    /// line.
    fn drawn(doc: &MindMapDocument) -> Vec<String> {
        use baumhard::gfx_structs::element::GfxElement;
        use baumhard::gfx_structs::run::RunShape;
        use baumhard::projection::{GlyphLayers, Layer, Projector};

        let mut layers = GlyphLayers::new();
        let mut fonts = baumhard::font::fonts::FontSystemLease::new("missing_fonts test");
        Projector::project_full(doc.doc(), &mut layers, &mut fonts);
        baumhard::util::test_faces::hold_layers(&layers, &mut fonts);
        let mut glyphs = Vec::new();
        for layer in Layer::ALL {
            let tree = layers.tree(layer);
            for node in tree.root().descendants(tree.arena()) {
                let GfxElement::GlyphRun { run, .. } = tree.arena()[node].get() else {
                    continue;
                };
                let RunShape::Box(shaped) = run.shaped() else {
                    continue;
                };
                for line in shaped.buffer.layout_runs() {
                    glyphs.extend(
                        line.glyphs
                            .iter()
                            .map(|g| format!("{:?} {} {}", g.font_id, g.glyph_id, g.x)),
                    );
                }
            }
        }
        glyphs
    }

    /// **A map naming a family the app no longer bundles** (#407), here
    /// `Evilz`, opens, draws it in the stand-in, reports it and offers a
    /// replacement, as any family the machine lacks. Controls: the map
    /// naming a compiled family draws other glyphs than the unpinned one;
    /// `Evilz` read as that family (`format::font` answering
    /// `Public Pixel` for it) turns the stand-in and report arms red.
    #[test]
    fn test_a_map_naming_a_removed_family_opens_draws_in_the_stand_in_and_offers_a_replacement() {
        let map = |font: &str| {
            let json = format!(
                r#"{{"format":1,"name":"f","nodes":[{{"id":1,"position":[0.0,0.0],{font}"sections":[{{"spans":[{{"text":"Removed"}}]}}]}}]}}"#
            );
            MindMapDocument::from_json_str(&json, None, 50).expect("the map loads")
        };
        let mut removed = map(r#""font":"Evilz","#);
        let unpinned = drawn(&map(""));
        assert!(!unpinned.is_empty(), "the text is drawn");
        assert_ne!(
            drawn(&map(r#""font":"Public Pixel","#)),
            unpinned,
            "control: another family draws other glyphs"
        );
        assert_eq!(drawn(&removed), unpinned, "drawn in the stand-in");

        let missing = on_open(&mut removed, false);
        assert_eq!(
            removed.font_notice(),
            Some("1 font missing, drawn in Inter Variable: \"Evilz\"")
        );
        assert_eq!(replace_line(&missing).as_deref(), Some("font replace \"Evilz\" "));
        let (answer, _) = line(&mut removed, "font replace \"Evilz\" Norse");
        assert_eq!(
            answer,
            Ok("font replace: \"Evilz\" is now Norse; no font is missing".to_string())
        );
    }

    /// **The prompt's report says which, where, in what, and how out**:
    /// a heading, a line per family with its count, and the two ways
    /// out; the pre-filled line names the first family. Control: the
    /// report counting no element turns the first family's line red.
    #[test]
    fn test_the_prompt_reports_each_missing_family_and_both_ways_out() {
        let missing = baumhard::document::fonts::missing_families(doc().doc());
        let lines: Vec<String> = report_lines(&missing).into_iter().map(|l| l.text).collect();
        assert_eq!(
            lines.len(),
            5,
            "a heading, two families and the two ways out: {lines:?}"
        );
        assert_eq!(
            lines[0],
            "This map names 2 fonts this machine lacks. Its text is drawn in Inter Variable until you choose:"
        );
        assert_eq!(lines[1], "  \"Nope Sans\" — 2 elements");
        assert_eq!(lines[2], "  \"Other Missing\" — 1 element");
        assert!(
            lines[3].contains("font rescan") && lines[4].contains("font replace"),
            "{lines:?}"
        );
        assert_eq!(
            replace_line(&missing).as_deref(),
            Some("font replace \"Nope Sans\" ")
        );
        assert_eq!(replace_line(&[]), None, "control: nothing to prompt for");
    }

    /// **The replacement reaches the edits and presentations a map
    /// defines** (#392): the report names each that asks for the family
    /// and claims nothing a replacement leaves; `font replace` rewrites
    /// the elements and the definitions as one undo entry, so no font is
    /// missing after it, although one of the two families is named by
    /// definitions alone; undo brings the notice back and redo clears it.
    /// Controls: `replace_steps` without its map step turns the answer and
    /// the saved file red; `touched_names_installed` or `touched_style`
    /// not answering for a change of the definitions turns the notice
    /// after the undo or the redo red.
    #[test]
    fn test_font_replace_rewrites_the_definitions_in_the_same_edit() {
        let json = r#"{"format":1,"name":"f",
          "edits":[{"id":"e","name":"E","reach":"subtree","target":"spans","mutations":[{"span":{"text":{"set_font":"Nope Sans"}}}]}],
          "presentations":[{"id":"p","name":"P","play":"hold","target":"spans","mutations":[{"span":{"text":{"set_font":"Only Defined"}}}]}],
          "nodes":[{"id":1,"position":[0.0,0.0],"font":"Nope Sans"}]}"#;
        let mut doc = MindMapDocument::from_json_str(json, None, 50).expect("the map loads");
        let missing = on_open(&mut doc, false);
        let lines: Vec<String> = report_lines(&missing).into_iter().map(|l| l.text).collect();
        assert_eq!(
            lines[1..3],
            [
                "  \"Nope Sans\" — 1 element; also named by edit `e`",
                "  \"Only Defined\" — 0 elements; also named by presentation `p`"
            ]
        );
        let before = baumhard::document::format::save(doc.doc()).expect("saves");
        let depth = doc.doc().history().count();
        let (answer, _) = line(&mut doc, "font replace \"Nope Sans\" Norse");
        assert_eq!(
            answer,
            Ok(
                "font replace: \"Nope Sans\" is now Norse; 1 font missing, drawn in Inter Variable: \
                 \"Only Defined\""
                    .to_string()
            )
        );
        let (answer, _) = line(&mut doc, "font replace \"Only Defined\" Norse");
        assert_eq!(
            answer,
            Ok("font replace: \"Only Defined\" is now Norse; no font is missing".to_string())
        );
        assert_eq!(doc.doc().history().count(), depth + 2, "one undo entry each");
        let after = baumhard::document::format::save(doc.doc()).expect("saves");
        assert_eq!(
            after,
            before
                .replace("\"Nope Sans\"", "\"Norse\"")
                .replace("\"Only Defined\"", "\"Norse\"")
        );
        assert_eq!(doc.font_notice(), None);
        let only = Some("1 font missing, drawn in Inter Variable: \"Only Defined\"");
        doc.undo();
        assert_eq!(doc.font_notice(), only, "a definition names it again");
        doc.redo();
        assert_eq!(doc.font_notice(), None, "and names it no more");
        doc.undo();
        doc.undo();
        assert_eq!(
            baumhard::document::format::save(doc.doc()).expect("saves"),
            before
        );
    }

    /// **`font replace` is the replacement's body on the console**: it
    /// rewrites every reference as one undo entry and says what is still
    /// missing; it refuses a compiled family as the one to replace, and a
    /// name that cannot be one as the replacement, applying nothing.
    /// Controls: the refusals leave the history where it was.
    #[test]
    fn test_font_replace_rewrites_the_map_and_reports_what_is_still_missing() {
        let mut doc = doc();
        on_open(&mut doc, false);
        let depth = doc.doc().history().count();
        let (refused, _) = line(&mut doc, "font replace \"Public Pixel\" Norse");
        assert_eq!(
            refused,
            Err("font replace: 'Public Pixel' is compiled in, not an installed family".to_string())
        );
        let (refused, _) = line(&mut doc, "font replace \"Nope Sans\" \"\"");
        assert!(refused.is_err(), "{refused:?}");
        assert_eq!(doc.doc().history().count(), depth, "the refusals applied nothing");
        let (answer, _) = line(&mut doc, "font replace \"Nope Sans\" Norse");
        assert_eq!(
            answer,
            Ok(
                "font replace: \"Nope Sans\" is now Norse; 1 font missing, drawn in Inter Variable: \
                 \"Other Missing\""
                    .to_string()
            )
        );
        assert_eq!(doc.doc().history().count(), depth + 1, "one undo entry");
        let saved = baumhard::document::format::save(doc.doc()).expect("saves");
        assert!(
            !saved.contains("Nope Sans") && saved.matches("\"Norse\"").count() == 2,
            "{saved}"
        );
        let (answer, _) = line(&mut doc, "font replace \"Other Missing\" \"Galatia SIL\"");
        assert_eq!(
            answer,
            Ok("font replace: \"Other Missing\" is now Galatia SIL; no font is missing".to_string())
        );
        assert_eq!(doc.font_notice(), None);
    }

    /// **Every font row is the font-picker form** (#329): the family's
    /// name in the console's face, then a sample in the family's own
    /// face — on a compiled family whose face maps every character of
    /// the sample, and on no other row. Checked on every completion row
    /// and every `font list` line, against the families' character maps:
    /// `Noto Sans Egyptian Hieroglyphs` (which maps no `Aa`) has none,
    /// `skullphabet` (whose `Aa` are skulls, but mapped) and
    /// `Inter Variable` have theirs, and an installed family has none,
    /// where this machine has one — none here skips that arm with a note,
    /// and fails where `MANDALA_REQUIRE_FONTCONFIG_HOSTS` is set, as CI
    /// sets it.
    ///
    /// Controls: `sample_face` sampling every family turns the
    /// `Noto Sans Egyptian Hieroglyphs` arm red; dropping the sample on
    /// every row turns the `Inter Variable` arm red; giving installed rows
    /// the sample of a compiled family (`sample` ignoring the source)
    /// turns the installed arm red on a machine with an installed family.
    #[test]
    fn test_every_font_row_is_its_name_then_a_sample_the_face_can_draw() {
        use crate::application::console::commands::font::font_family_completions;
        use crate::application::console::FONT_SAMPLE;
        use baumhard::font::fonts::{compiled_family_maps, loaded_families, FamilySource};
        let expected = |name: &str| -> Option<String> {
            match loaded_families()
                .iter()
                .find(|family| family.name == name)
                .map(|f| f.source)
            {
                Some(FamilySource::Compiled(_)) => {
                    compiled_family_maps(name, FONT_SAMPLE).then(|| name.to_string())
                }
                Some(FamilySource::Installed) | None => None,
            }
        };
        let rows = font_family_completions("");
        assert!(!rows.is_empty(), "the completion offers families");
        for row in &rows {
            assert_eq!(
                row.sample_face,
                expected(&row.display),
                "the completion row of {}",
                row.display
            );
        }
        let row = |name: &str| {
            rows.iter()
                .find(|row| row.display == name)
                .unwrap_or_else(|| panic!("{name} is offered"))
                .sample_face
                .clone()
        };
        assert_eq!(
            row("Noto Sans Egyptian Hieroglyphs"),
            None,
            "a face that maps no sample shows none"
        );
        assert_eq!(row("skullphabet").as_deref(), Some("skullphabet"));
        assert_eq!(row("Inter Variable").as_deref(), Some("Inter Variable"));
        let installed = rows
            .iter()
            .filter(|row| row.hint.as_deref() == Some("installed"))
            .count();
        if installed == 0 {
            assert!(
                std::env::var_os("MANDALA_REQUIRE_FONTCONFIG_HOSTS").is_none(),
                "no installed family is loaded, so the installed arm went untested"
            );
            baumhard::util::test_skip::note_skipped(
                "the font rows met no installed family this machine has; that arm is untested here",
            );
        }
        let ParseResult::Ok { cmd, args } = parse("font list") else {
            panic!("font list parses");
        };
        let mut doc = doc();
        let mut effects = ConsoleEffects::new(&mut doc);
        let ExecResult::Lines(lines) = (cmd.execute)(&Args::new(&args), &mut effects) else {
            panic!("font list lists");
        };
        assert_eq!(lines.len(), loaded_families().len(), "one line per family");
        for (line, family) in lines.iter().zip(loaded_families().iter()) {
            assert_eq!(
                line.sample_face,
                expected(&family.name),
                "the font list line of {}",
                family.name
            );
        }
    }

    /// `font rescan` asks the executor for the rescan, which reports and
    /// projects (`console_input::exec`); the verb itself changes nothing.
    /// Control: the verb asking for no side effect turns it red.
    #[test]
    fn test_font_rescan_asks_for_the_rescan() {
        let mut doc = doc();
        let (answer, effect) = line(&mut doc, "font rescan");
        assert_eq!(answer, Ok(String::new()));
        assert!(
            matches!(effect, Some(ConsoleSideEffect::RescanFonts)),
            "{effect:?}"
        );
    }

    /// `font list` marks every installed family `(installed)` and no
    /// compiled one. On a host with no installed family the mark is
    /// untested, and the test says so. Control: an installed family's
    /// line without its mark turns that line red.
    #[test]
    fn test_font_list_marks_the_installed_families() {
        use baumhard::font::fonts::{loaded_families, FamilySource};
        let mut doc = doc();
        let (listed, _) = line(&mut doc, "font list");
        let listed = listed.expect("font list");
        let families = loaded_families();
        let rows: Vec<&str> = listed.lines().collect();
        assert_eq!(rows.len(), families.len(), "one row per loaded family");
        for (row, family) in rows.iter().zip(families.iter()) {
            let want = match family.source {
                FamilySource::Compiled(_) => family.name.clone(),
                FamilySource::Installed => format!("{}  (installed)", family.name),
            };
            assert_eq!(*row, want);
        }
        if !families
            .iter()
            .any(|family| family.source == FamilySource::Installed)
        {
            baumhard::util::test_skip::note_skipped(
                "missing_fonts: no installed family on this host, so `font list`'s mark is untested",
            );
        }
    }
}
