// SPDX-License-Identifier: MPL-2.0

//! The authored-edit fuzz properties (design D29, amendment on #250;
//! TEST_CONVENTIONS §T14): edits a map, a user or the app defines are an
//! untrusted-input surface, so any bytes read as an edits file, and edits
//! built from choices, hold to:
//!
//! - **no panic**, in the reader, the resolution, the request or the
//!   writer;
//! - **bounded time**: the definition bounds (32 levels, 65,536 parts)
//!   cap what an edit can ask for, and no step repeats past them — the
//!   harness's per-input timeout is the check;
//! - **a refusal names its JSON path**: an edit that does not read is
//!   refused under `edits[i]`;
//! - **all or nothing**: an edit that reads, run on a map, either
//!   applies whole — and undo takes the map back to the byte — or is
//!   refused and leaves the map as it was;
//! - **the same under what plays** (ruling D2.1 §2 on #251): built
//!   from the map itself and run with presentations playing on every
//!   kind of element, it leaves the history, image for image, and the
//!   saved bytes it leaves with none, as do its undo and its redo
//!   ([`presentation_fuzz::check_edit_under`]);
//! - **a font replacement reaches the definitions** (#392): in a map
//!   that defines the edits, replacing each installed family it names
//!   writes the new name wherever a `font` or a `set_font` spelled the
//!   old one, and nothing else, as one history entry
//!   (`check_font_replacement`).
//!
//! The fuzz targets (`fuzz/fuzz_targets/edits_*.rs`) are thin wrappers
//! over [`check_edits_json`] and [`check_edits_structured`]; the sweep in
//! `edit_fuzz_tests` runs the generator on stable, in `./test.sh`.

use crate::arena::NodeId;
use crate::document::bounds::MAX_ANIMATE_MS;
use crate::document::edit::parse_edits;
use crate::document::element::{DocElement, DocKind};
use crate::document::fonts::{installed_families, replace_steps};
use crate::document::format::{load, save, LoadErrorKind};
use crate::document::ids::Document;
use crate::document::tests::presentation_fuzz;
use crate::document::values::Shape;
use crate::document::writer::transaction::TransactionKind;
use crate::document::writer::{ChangeSource, EditRequest};
use crate::edit_handlers::registry;
use crate::engine::interpolate::Snap;
use crate::flow::{Curve, Rect, ShapedBox};
use crate::projection::{Footprint, Geometry};
use crate::util::tests::choices::Choices;
use glam::Vec2;
use rustc_hash::FxHashMap;
use std::sync::Arc;

/// Where nodes are drawn, for a test or a fuzz run: each node a 100 × 40
/// box at its position, and the rings round it where it has any (#339).
pub struct Boxes(pub FxHashMap<NodeId, Rect>, pub FxHashMap<NodeId, Footprint>);

impl Boxes {
    /// Every node of `doc` drawn at its position. Iterative.
    pub fn of(doc: &Document) -> Self {
        let mut rects = FxHashMap::default();
        let mut pending = vec![doc.root()];
        while let Some(id) = pending.pop() {
            if let Some(DocElement::Node(data)) = doc.get(id) {
                rects.insert(id, Rect::new(data.position, Vec2::new(100.0, 40.0)));
            }
            pending.extend(doc.children(id));
        }
        Boxes(rects, FxHashMap::default())
    }

    /// [`Boxes::of`], with an elliptic ring 10 to 50 units out round every
    /// other node in id order, the one ringed farther than the next.
    pub fn ringed(doc: &Document) -> Self {
        let mut drawn = Self::of(doc);
        let mut nodes: Vec<NodeId> = drawn.0.keys().copied().collect();
        nodes.sort_unstable();
        for (k, node) in nodes.into_iter().step_by(2).enumerate() {
            let out = 10.0 * (5 - k % 5) as f32;
            let rect = drawn.0[&node];
            let ringed = Footprint::from(rect).with_rings(rect.grown(out), Shape::Ellipse);
            drawn.1.insert(node, ringed);
        }
        drawn
    }
}

impl Geometry for Boxes {
    fn node_rect(&self, node: NodeId) -> Option<Rect> {
        self.0.get(&node).copied()
    }
    fn footprint(&self, node: NodeId) -> Option<Footprint> {
        let bare = || self.0.get(&node).map(|&rect| Footprint::from(rect));
        self.1.get(&node).copied().or_else(bare)
    }
    fn section_box(&self, _: NodeId) -> Option<(Vec2, &Arc<ShapedBox>)> {
        None
    }
    fn curve(&self, _: NodeId) -> Option<&[Curve]> {
        None
    }
    fn label_pos(&self, _: NodeId) -> Option<Vec2> {
        None
    }
    fn footprints_meeting(&self, rect: Rect) -> Vec<NodeId> {
        let mut found: Vec<NodeId> = self
            .0
            .iter()
            .filter(|(node, b)| {
                let b = self.1.get(node).map_or(**b, Footprint::bounds);
                rect.origin.x < b.max().x
                    && b.origin.x < rect.max().x
                    && rect.origin.y < b.max().y
                    && b.origin.y < rect.max().y
            })
            .map(|(&node, _)| node)
            .collect();
        found.sort_unstable();
        found
    }
}

/// The map edits are run on: the format's fullest fixture.
const MAP: &str = include_str!("../format/fixtures/full.mandala.json");

/// Every property of `bytes` read as an edits file.
pub fn check_edits_json(bytes: &[u8]) -> Result<(), String> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Ok(());
    };
    check_text(text, false, &[0.5], true)
}

/// [`check_edits_json`] for a text, with each edit run under what plays
/// built from the map as it is drawn: the control that shows the
/// differential property can fail.
pub fn check_edits_built_from_what_plays(text: &str) -> Result<(), String> {
    check_text(text, false, &[0.5], false)
}

/// Every property of the edits file `bytes` choose.
pub fn check_edits_structured(bytes: &[u8]) -> Result<(), String> {
    check_edits_generated(&mut Choices::new(bytes))
}

/// [`check_edits_structured`] for choices from any source: the file's
/// properties, its animated runs at two progress points the choices
/// draw, and the same edits read inside a map, its `nodes` before or
/// after them.
pub fn check_edits_generated(choices: &mut Choices<'_>) -> Result<(), String> {
    let file = generate(choices);
    let progress = [
        choices.below(1001) as f32 / 1000.0,
        choices.below(1001) as f32 / 1000.0,
    ];
    let nodes_first = choices.one_in(2);
    check_text(&file, true, &progress, true)?;
    check_in_a_map(&file, nodes_first)
}

/// A map's `edits` read as an edits file's do: both read, or both are
/// refused with the same kind at the same path — whatever comes before
/// them in the map. `file` is one of [`generate`]'s.
fn check_in_a_map(file: &str, nodes_first: bool) -> Result<(), String> {
    let list = file
        .strip_prefix(r#"{"edits":"#)
        .and_then(|rest| rest.strip_suffix('}'))
        .ok_or("a generated file is `{\"edits\":[…]}`")?;
    let nodes = r#""nodes":[{"id":1,"position":[0,0]}]"#;
    let map = if nodes_first {
        format!(r#"{{"format":1,"name":"t",{nodes},"edits":{list}}}"#)
    } else {
        format!(r#"{{"format":1,"name":"t","edits":{list},{nodes}}}"#)
    };
    match (parse_edits(file), load(&map)) {
        (Ok(_), Ok(map)) => check_font_replacement(map),
        (Err(a), Err(b)) if a.kind == b.kind && a.path == b.path => Ok(()),
        (file_read, map_read) => Err(format!(
            "an edits file and a map read the same edits apart: {:?} and {:?}\n{map}",
            file_read.err(),
            map_read.err()
        )),
    }
}

/// Replacing the installed families `doc` names, held to the text the map
/// saves to: each family in turn is replaced as `font replace` replaces
/// it, by a compiled face and by an installed family, and the map must
/// then save to the text it saved to before with that family's name
/// changed at every `font` and `set_font` and nothing else ([`renamed`]),
/// read back to a map that says the same, and no longer list the family;
/// the replacement is one history entry, whose undo and redo save to the
/// two texts to the byte.
pub(crate) fn check_font_replacement(mut doc: Document) -> Result<(), String> {
    let saved = |doc: &Document| save(doc).map_err(|error| format!("the map saves: {error}"));
    let read = |text: &str| -> Result<serde_json::Value, String> {
        serde_json::from_str(text).map_err(|error| format!("a save is JSON: {error}"))
    };
    for named in installed_families(&doc) {
        let from = &named.family;
        for to in ["Public Pixel", "Fuzzed Replacement"] {
            let before = saved(&doc)?;
            let entries = doc.history().count();
            let face = crate::document::format::font(to).map_err(|fault| format!("{to}: {fault:?}"))?;
            let steps =
                replace_steps(&doc, from, &face).map_err(|error| format!("{from} to {to}: {error}"))?;
            doc.apply(EditRequest::new(steps, "font replace"), ChangeSource::Action)
                .map_err(|error| format!("{from} to {to} was refused: {error}"))?;
            let after = saved(&doc)?;
            let expected = renamed(read(&before)?, from.as_str(), to);
            if read(&after)? != expected {
                return Err(format!(
                    "{from} to {to} left other text than the new name at every font:\n{after}\nfrom\n{before}"
                ));
            }
            let again = load(&after).map_err(|error| format!("{from} to {to} does not load: {error}"))?;
            if saved(&again)? != after || again.definitions() != doc.definitions() {
                return Err(format!("{from} to {to} loads back as another map:\n{after}"));
            }
            if installed_families(&doc).iter().any(|left| left.family == *from) {
                return Err(format!(
                    "{from} is still named after its replacement by {to}:\n{after}"
                ));
            }
            if doc.history().count() != entries + 1 {
                return Err(format!("{from} to {to} is not one history entry"));
            }
            doc.undo().ok_or("the replacement undoes")?;
            if saved(&doc)? != before {
                return Err(format!("undoing {from} to {to} left another map"));
            }
            doc.redo().ok_or("the replacement redoes")?;
            if saved(&doc)? != after {
                return Err(format!("redoing {from} to {to} left another map"));
            }
            doc.undo().ok_or("the replacement undoes again")?;
        }
    }
    Ok(())
}

/// `value`, a saved map, with `to` for `from` at every key that names a
/// font: `font` and `set_font`. Read off the file, not off the types the
/// replacement walks. Iterative.
fn renamed(mut value: serde_json::Value, from: &str, to: &str) -> serde_json::Value {
    let mut open = vec![&mut value];
    while let Some(value) = open.pop() {
        match value {
            serde_json::Value::Array(items) => open.extend(items),
            serde_json::Value::Object(fields) => {
                for (key, value) in fields {
                    if matches!(key.as_str(), "font" | "set_font") && value.as_str() == Some(from) {
                        *value = to.into();
                    } else {
                        open.push(value);
                    }
                }
            }
            _ => {}
        }
    }
    value
}

/// Run `request` as an animated edit on `doc`: begin, stage, write each
/// of `progress`, commit — or cancel when the stage is refused, which
/// must leave the map as it was.
fn run_animated(
    doc: &mut Document,
    request: EditRequest,
    progress: &[f32],
    snap: Snap,
) -> Result<(), String> {
    let before = save(doc).map_err(|error| format!("the map saves: {error}"))?;
    let tx = doc
        .begin(ChangeSource::Edit, TransactionKind::Animated)
        .map_err(|error| format!("an animated edit did not begin: {error}"))?;
    if doc.stage(&tx, request).is_err() {
        doc.cancel(tx);
        let after = save(doc).map_err(|error| format!("the map saves: {error}"))?;
        return if after == before {
            Ok(())
        } else {
            Err("a refused stage, cancelled, left the map changed".to_string())
        };
    }
    for &t in progress {
        doc.stage_progress(&tx, t, snap)
            .map_err(|error| format!("progress {t} was refused: {error}"))?;
    }
    doc.commit(tx);
    Ok(())
}

/// The properties, on the edits file `text`; `generated` when it is one
/// of [`generate`]'s, which are always JSON of the file's shape, so a
/// refusal must be inside an edit. Each edit is run instantly and
/// animated through `progress`, and the two must end in the same map
/// and the same history; and it is run under a performance, where it
/// must leave what it leaves with none (built from the map itself when
/// `from_the_map`).
fn check_text(text: &str, generated: bool, progress: &[f32], from_the_map: bool) -> Result<(), String> {
    let edits = match parse_edits(text) {
        Ok(edits) => edits,
        Err(error) => {
            let inside = error.path.starts_with("edits[");
            if generated && !inside {
                return Err(format!(
                    "a generated edit was refused outside its path: {error}\n{text}"
                ));
            }
            // A refusal with no path is about the whole text: one that is
            // not JSON, or not an object, or an object that lacks `edits`.
            let about_the_whole = matches!(
                error.kind,
                LoadErrorKind::Syntax { .. }
                    | LoadErrorKind::Invalid { .. }
                    | LoadErrorKind::MissingKey { .. }
                    | LoadErrorKind::ByteOrderMark
            );
            if !generated && error.path.is_empty() && !about_the_whole {
                return Err(format!("a refusal names no path into the file: {error}"));
            }
            return Ok(());
        }
    };
    let mut doc = load(MAP).map_err(|error| format!("the map loads: {error}"))?;
    let handlers = registry();
    let anchors: Vec<NodeId> = doc
        .children(doc.root())
        .filter(|&id| doc.get(id).is_some_and(|e| e.kind() == DocKind::Node))
        .collect();
    let before = save(&doc).map_err(|error| format!("the map saves: {error}"))?;
    // The map as it was loaded, and the same with a performance on it.
    let pristine = doc.clone();
    let performed = presentation_fuzz::performed(&pristine, &anchors)?;
    for edit in &edits {
        presentation_fuzz::check_edit_under(
            pristine.clone(),
            performed.clone(),
            edit,
            &anchors,
            from_the_map,
        )
        .map_err(|why| format!("edit `{}` under a performance: {why}", edit.id))?;
        let geometry = Boxes::ringed(&doc);
        let revision = doc.revision();
        let Ok(request) = edit.request(&doc, &geometry, &handlers, &anchors) else {
            if doc.revision() != revision {
                return Err(format!("edit `{}` was refused, and the map changed", edit.id));
            }
            continue;
        };
        let mut animated = doc.clone();
        let applied = doc.apply(request, ChangeSource::Edit);
        let now =
            save(&doc).map_err(|error| format!("edit `{}`: the map no longer saves: {error}", edit.id))?;
        let again = edit
            .request(&animated, &geometry, &handlers, &anchors)
            .map_err(|error| format!("edit `{}` resolved once, then not: {error}", edit.id))?;
        let snap = edit.animate.map_or(Snap::End, |a| a.snap);
        run_animated(&mut animated, again, progress, snap)
            .map_err(|error| format!("edit `{}`: {error}", edit.id))?;
        let animated_now = save(&animated).map_err(|error| format!("the map saves: {error}"))?;
        if animated_now != now || animated.history().count() != doc.history().count() {
            return Err(format!(
                "edit `{}`: animated, it ended apart from the instant run",
                edit.id
            ));
        }
        match applied {
            Ok(_) if doc.revision() != revision => {
                doc.undo();
                let undone = save(&doc).map_err(|error| format!("the map saves: {error}"))?;
                if undone != before {
                    return Err(format!("edit `{}`: undo did not take the map back", edit.id));
                }
            }
            // Applied and changed nothing, or refused: as it was.
            _ if now != before => {
                return Err(format!("edit `{}` changed the map without an entry", edit.id));
            }
            _ => {}
        }
    }
    Ok(())
}

/// Reaches, as the file spells them.
const REACHES: [&str; 6] = ["self", "children", "descendants", "subtree", "parent", "siblings"];

/// Targets, as the file spells them, each with how a mutation its
/// elements take begins.
pub(crate) const TARGETS: [(&str, &str); 8] = [
    ("node", r#"{"node""#),
    ("sections", r#"{"section""#),
    ("spans", r#"{"span""#),
    ("frame", r#"{"frame""#),
    ("rings", r#"{"ring""#),
    ("connector", r#"{"path""#),
    ("links", r#"{"path""#),
    ("labels", r#"{"label""#),
];

/// Kinds a mutator node can be keyed on.
const KINDS: [&str; 8] = [
    "node",
    "section",
    "span",
    "frame",
    "ring",
    "connector",
    "link",
    "label",
];

/// One mutation of each element, some at their bounds and past them.
pub(crate) const MUTATIONS: [&str; 28] = [
    r#"{"node":{"nudge":[50.0,0.0]}}"#,
    r#"{"node":{"set_position":[1e30,0.0]}}"#,
    r#"{"node":{"set_shape":{"rectangle":{"radius":250}}}}"#,
    r#"{"node":{"set_palette":"mono"}}"#,
    r#"{"node":{"set_click":"glow"}}"#,
    r#"{"node":{"set_opacity":-3.0}}"#,
    r#"{"node":"toggle_folded"}"#,
    r#"{"node":{"set_channel":4294967296}}"#,
    r#"{"section":{"set_offset":[4.0,4.0]}}"#,
    r#"{"section":{"text":{"set_color":"var(accent)"}}}"#,
    r#"{"span":{"text":{"grow_size":2.0}}}"#,
    r#"{"span":{"text":{"scale_size":1e30}}}"#,
    r#"{"span":{"insert_text":{"at":18446744073709551615,"text":"é"}}}"#,
    r#"{"span":{"delete_text":{"start":3,"end":1}}}"#,
    r#"{"span":{"set_link":{"verb":"nope"}}}"#,
    r#"{"frame":{"set_fit":{"fit":{"min":2.0,"max":1.0}}}}"#,
    r#"{"frame":{"layout":{"set_sides":"✦"}}}"#,
    r#"{"ring":{"text":{"set_size":0.5}}}"#,
    r#"{"path":{"set_control_points":[[1.0,2.0],[3.0,4.0],[5.0,6.0]]}}"#,
    r#"{"path":{"move_control_point":{"index":7,"to":[1.0,1.0]}}}"#,
    r#"{"path":{"set_color":"palette(frame)"}}"#,
    r#"{"cap":{"set_font":"Novem"}}"#,
    r#"{"span":{"text":{"set_font":"Nope"}}}"#,
    r#"{"node":{"text":{"set_font":"Nope"}}}"#,
    r#"{"label":{"text":{"set_font":"Nope"}}}"#,
    r#"{"label":{"set_t":2.0}}"#,
    r#"{"path":{"set_far":true}}"#,
    r#"{"path":{"set_crossings":3}}"#,
];

/// Filter fields.
pub(crate) const FIELDS: [&str; 9] = [
    r#"[{"kind":"span"},{"Equals":false}]"#,
    r#"[{"font_size":{"pt":12.0}},{"GreaterThan":false}]"#,
    r#"[{"color":"var(accent)"},{"Equals":true}]"#,
    r#"[{"palette":"rainbow"},{"Exists":false}]"#,
    r#"[{"on_click":"reveal"},{"Equals":false}]"#,
    r#"[{"font":"Nope"},{"Equals":false}]"#,
    r#"[{"font":"Nope"},{"Equals":true}]"#,
    r#"[{"fit":"repeat"},{"Equals":false}]"#,
    r#"[{"channel":1},{"LessThan":true}]"#,
];

/// An edits file of up to four edits, each built from `choices`.
pub fn generate(choices: &mut Choices<'_>) -> String {
    let count = 1 + choices.below(4);
    let edits: Vec<String> = (0..count).map(|i| edit(choices, i)).collect();
    format!(r#"{{"edits":[{}]}}"#, edits.join(","))
}

/// One edit.
fn edit(choices: &mut Choices<'_>, i: u32) -> String {
    let reach = choices.pick(&REACHES);
    let (target, takes) = *choices.pick(&TARGETS);
    let mut out = format!(r#"{{"id":"e{i}","name":"E","reach":"{reach}","target":"{target}""#);
    if choices.one_in(3) {
        let fields: Vec<&str> = (0..choices.below(3)).map(|_| *choices.pick(&FIELDS)).collect();
        out.push_str(&format!(r#","filter":{{"fields":[{}]}}"#, fields.join(",")));
    }
    match choices.below(8) {
        0 => {}
        1..=3 => {
            // Half the lists hold only mutations the target takes, so that
            // a sweep runs them; the others are mostly refused.
            let fitting: Vec<&str> = match choices.one_in(2) {
                true => MUTATIONS
                    .iter()
                    .copied()
                    .filter(|m| m.starts_with(takes))
                    .collect(),
                false => MUTATIONS.to_vec(),
            };
            let mutations: Vec<&str> = (0..choices.below(4)).map(|_| *choices.pick(&fitting)).collect();
            out.push_str(&format!(r#","mutations":[{}]"#, mutations.join(",")));
        }
        4..=6 => {
            // Past the definition bound (32) and past the JSON reader's
            // own limit (about 42 levels of mutator), where only the
            // depth scan answers. Half are short: a long one is nearly
            // always refused for one of its levels.
            let depth = 1 + match choices.one_in(2) {
                true => choices.below(2),
                false => choices.below(45),
            };
            out.push_str(&format!(
                r#","mutator":{}"#,
                mutator(choices, target.trim_end_matches('s'), depth)
            ));
        }
        _ => out.push_str(&format!(
            r#","handler":"{}""#,
            choices.pick(&["flower", "cascade", "spiral"])
        )),
    }
    if choices.one_in(2) {
        // Mostly short, sometimes at the bound and one past it.
        let ms = match choices.below(8) {
            0 => MAX_ANIMATE_MS,
            1 => MAX_ANIMATE_MS + 1,
            _ => choices.below(1000),
        };
        out.push_str(&format!(
            r#","animate":{{"ms":{ms},"delay_ms":{},"easing":"{}","snap":"{}"}}"#,
            choices.below(100),
            choices.pick(&["linear", "ease_in", "ease_out", "ease_in_out"]),
            choices.pick(&["start", "end"])
        ));
    }
    out.push('}');
    out
}

/// A mutator `depth` levels deep along one branch, with a sibling or two
/// on the way. Its root is mostly `root`, the kind the edit's target is:
/// any other is refused. Iterative: the levels are
/// built inside out.
fn mutator(choices: &mut Choices<'_>, root: &str, depth: u32) -> String {
    let mut inner: Option<String> = None;
    for level in 1..=depth {
        let fits = level == depth && !choices.one_in(4);
        let kind = match fits {
            true => root,
            false => *choices.pick(&KINDS),
        };
        let channel = choices.below(3);
        let mut children: Vec<String> = inner.take().into_iter().collect();
        if choices.one_in(4) {
            children.push(format!(
                r#"{{"void":{{"kind":"{}","channel":0}}}}"#,
                choices.pick(&KINDS)
            ));
        }
        let children = format!(r#","children":[{}]"#, children.join(","));
        inner = Some(match choices.below(4) {
            0 => format!(r#"{{"void":{{"kind":"{kind}","channel":{channel}{children}}}}}"#),
            1 => format!(
                r#"{{"macro":{{"kind":"{kind}","channel":{channel},"mutations":[{}]{children}}}}}"#,
                choices.pick(&MUTATIONS)
            ),
            _ => format!(
                r#"{{"instruction":{{"kind":"{kind}","channel":{channel},"instruction":{}{children}}}}}"#,
                choices.pick(&[
                    r#""repeat_while_always_true""#,
                    r#"{"repeat_while":{"fields":[[{"kind":"node"},{"Equals":false}]]}}"#,
                    r#"{"repeat_while":{"fields":[[{"font":"Nope"},{"Equals":false}]]}}"#,
                ])
            ),
        });
    }
    inner.unwrap_or_default()
}
