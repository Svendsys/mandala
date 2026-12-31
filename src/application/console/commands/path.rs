// SPDX-License-Identifier: MPL-2.0

//! `path` — the selected connectors and links, on the one writer
//! (V1-C6, #247; design §5.6, §6.1, D8, D13, D34). One line is one
//! request, so one undo entry, however many paths are selected.
//!
//! - `path content=… fit=… spacing=… size=… color=… anchors=…
//!   crossings=… visible=…` sets those fields. Content is text (D8): `content="·"`
//!   dots the line and `content="━"` makes it heavy (D13); `content=none`
//!   inherits. `size=` and `color=` are the whole text's, as `font` and
//!   `color` give them (`crate::application::fields::text`). `anchors=
//!   <from>,<to>` names where it attaches at each end;
//! - `path straight` makes each one straight segment, dropping its
//!   control points; `path curve` makes it the default curve again;
//! - `path reset` gives back every field it inherits, the default curve,
//!   beside its band's lines and not across them, and `auto` anchors: its
//!   spans keep their words, face, weight and slant and give up a color or
//!   a size of their own. Its caps, label, visibility, `far` and zoom stay;
//! - `path cap start=… end=…` sets a cap's text, one span, or removes it
//!   with `none`;
//! - `path far on` draws each one as a far line — a short fading trail
//!   and the other node's words at each end — however near its ends are,
//!   `path far off` draws it whole again, and `path far toggle` turns
//!   that over: whole when all of them are far, far otherwise;
//! - `path edit` opens the single-line editor on the one selected path's
//!   content spans, and `path label edit` on its label — inserted first
//!   when it has none (V1-C8; ruling K3 on #249).
//!
//! Values are read in the console's spellings
//! (`crate::application::fields::values`); `reset` inherits.

use super::Command;
use crate::application::console::parser::Args;
use crate::application::console::predicates::path_selected;
use crate::application::console::spec::descent::Stop;
use crate::application::console::spec::kvs::{self, Pair};
use crate::application::console::spec::route::{self, Routes};
use crate::application::console::spec::{
    free, free_words, usage, Bare, Form, Grammar, Key, Subverb, Vocabulary, Word,
};
use crate::application::console::{ConsoleEffects, ExecResult};
use crate::application::fields::path::{self, Geometry, PathFields};
use crate::application::fields::values;

const RESET: &[Word] = &[Word::new("reset", "inherit")];
const NONE: &[Word] = &[Word::new("none", "inherit the content")];
const NO_CAP: &[Word] = &[Word::new("none", "remove the cap")];
const BOOLS: &[Word] = &[Word::bare("true"), Word::bare("false")];

/// The fit modes a path takes, as the file names them.
pub(super) const FITS: &[Word] = &[
    Word::new("once", "the text once; `once:<filler>` fills the rest"),
    Word::new("repeat", "the text repeated along the path"),
    Word::new("spread", "the text once, spread to the ends"),
    Word::new("fit", "the text once, scaled to fit; `fit:<min>,<max>`"),
    Word::new("reset", "inherit"),
];

const KEYS: &[Key] = &[
    Key::new(
        "content",
        "the text it draws when it has no spans",
        free_words("text", NONE),
    ),
    Key::new("fit", "what its text does along it", free_words("mode", FITS)),
    Key::new(
        "spacing",
        "the extra space between its glyphs",
        free_words("px", RESET),
    ),
    Key::new("size", "its text size, in points", free_words("pt", RESET)),
    Key::new("color", "its text color", super::color::COLOR_VOCAB),
    Key::new(
        "anchors",
        "where it attaches at its start and end, <from>,<to>: each auto, top, right, bottom or left",
        free("from,to"),
    ),
    Key::new(
        "crossings",
        "how often it and the lines beside it cross each other: 0 side by side, 1 an infinity sign, 3 a chain, up to 12",
        free("n"),
    ),
    Key::new("visible", "whether it is drawn", Vocabulary::Words(BOOLS)),
    Key::new(
        "start",
        "the cap at its start: its text, one span",
        free_words("text", NO_CAP),
    ),
    Key::new(
        "end",
        "the cap at its end: its text, one span",
        free_words("text", NO_CAP),
    ),
];

/// The keys the bare form reads, in the order help lists them.
const FIELD_KEYS: &[&str] = &[
    "content",
    "fit",
    "spacing",
    "size",
    "color",
    "anchors",
    "crossings",
    "visible",
];

const SUBVERBS: &[Subverb] = &[
    Subverb::bare(
        "straight",
        "geometry",
        "one straight segment, its control points dropped",
    ),
    Subverb::bare(
        "curve",
        "geometry",
        "the default curve, its control points cleared",
    ),
    Subverb::bare(
        "reset",
        "geometry",
        "every field inherited, the default curve, auto anchors",
    ),
    Subverb::bare("cap", "caps", "set or remove the caps at its ends")
        .taking(&[Form::opt(&["start", "end"])]),
    Subverb::nested(
        "far",
        "far line",
        "a trail and the other node's words at each end, in place of the line",
        &FAR,
    ),
    Subverb::bare(
        "edit",
        "editor",
        "edit the path's content in the single-line editor",
    ),
    Subverb::nested("label", "editor", "edit the path's label", &LABEL),
];

const FAR_SUBVERBS: &[Subverb] = &[
    Subverb::bare("on", "far line", "draw each as a far line, however near its ends"),
    Subverb::bare("off", "far line", "draw each whole again"),
    Subverb::bare(
        "toggle",
        "far line",
        "draw each whole when all are far lines, and as a far line otherwise",
    ),
];

/// `path far …`: `on`, `off` and `toggle`.
pub static FAR: Grammar = Grammar {
    label: "path far",
    subverb_sets: &[FAR_SUBVERBS],
    key_sets: &[],
    bare: None,
};

const LABEL_SUBVERBS: &[Subverb] = &[Subverb::bare(
    "edit",
    "editor",
    "edit the label in the single-line editor; a path with none gets one",
)];

/// `path label …`: its one subverb, `edit`.
pub static LABEL: Grammar = Grammar {
    label: "path label",
    subverb_sets: &[LABEL_SUBVERBS],
    key_sets: &[],
    bare: None,
};

pub static GRAMMAR: Grammar = Grammar {
    label: "path",
    subverb_sets: &[SUBVERBS],
    key_sets: &[KEYS],
    bare: Some(Bare::new("fields", &[Form::opt(FIELD_KEYS)])),
};

/// Which handler each declared subverb runs (`spec::route`).
#[derive(Clone, Copy)]
enum Route {
    Straight,
    Curve,
    Reset,
    Cap,
    Edit,
}

const ROUTES: &Routes<Route> = &[
    ("straight", Route::Straight),
    ("curve", Route::Curve),
    ("reset", Route::Reset),
    ("cap", Route::Cap),
    ("edit", Route::Edit),
];

/// The names [`ROUTES`] handles, for the registry test in
/// `console::spec::tests`.
#[cfg(test)]
pub(crate) fn routed_names() -> Vec<&'static str> {
    route::names(ROUTES)
}

/// Which handler each subverb of [`LABEL`] runs.
#[derive(Clone, Copy)]
enum LabelRoute {
    Edit,
}

const LABEL_ROUTES: &Routes<LabelRoute> = &[("edit", LabelRoute::Edit)];

/// The names [`LABEL_ROUTES`] handles, for the registry test in
/// `console::spec::tests`.
#[cfg(test)]
pub(crate) fn label_routed_names() -> Vec<&'static str> {
    route::names(LABEL_ROUTES)
}

/// Which handler each subverb of [`FAR`] runs.
#[derive(Clone, Copy)]
enum FarRoute {
    On,
    Off,
    Toggle,
}

const FAR_ROUTES: &Routes<FarRoute> = &[
    ("on", FarRoute::On),
    ("off", FarRoute::Off),
    ("toggle", FarRoute::Toggle),
];

/// The names [`FAR_ROUTES`] handles, for the registry test in
/// `console::spec::tests`.
#[cfg(test)]
pub(crate) fn far_routed_names() -> Vec<&'static str> {
    route::names(FAR_ROUTES)
}

pub const COMMAND: Command = Command {
    name: "path",
    aliases: &[],
    summary: "Set the selected connectors' and links' content, fit, spacing, size, color, anchors and caps; straighten, curve or reset them, or draw them as far lines",
    applicable: path_selected,
    grammar: &GRAMMAR,
    synonyms: &["connector", "edge", "line", "body", "glyph", "dotted", "dashed", "anchor", "arrow", "far", "infinity", "braid", "weave"],
    execute: execute_path,
};

fn execute_path(args: &Args, eff: &mut ConsoleEffects) -> ExecResult {
    let descent = match super::descend(&GRAMMAR, args) {
        Ok(descent) => descent,
        Err(refused) => return refused,
    };
    let pairs = match kvs::read_strict(&descent, args) {
        Ok(pairs) => pairs,
        Err(msg) => return ExecResult::err(msg),
    };
    let subverb = match descent.stop {
        Stop::Matched(subverb) => subverb,
        _ if pairs.is_empty() => return ExecResult::err(usage::no_arguments_message(&GRAMMAR)),
        _ => {
            let steps = fields(eff, &pairs).and_then(|fields| path::set(eff.document(), &fields));
            return super::edit(eff, steps, "path");
        }
    };
    if std::ptr::eq(descent.level, &LABEL) {
        return match route::lookup(LABEL_ROUTES, subverb) {
            Some(LabelRoute::Edit) => edit_path(eff, true),
            None => ExecResult::err(route::miss(descent.level, subverb)),
        };
    }
    if std::ptr::eq(descent.level, &FAR) {
        let to = match route::lookup(FAR_ROUTES, subverb) {
            Some(FarRoute::On) => Some(true),
            Some(FarRoute::Off) => Some(false),
            Some(FarRoute::Toggle) => None,
            None => return ExecResult::err(route::miss(descent.level, subverb)),
        };
        let steps = path::far(eff.document(), to);
        return super::edit(eff, steps, "path far");
    }
    let doc = eff.document();
    let (steps, label) = match route::lookup(ROUTES, subverb) {
        Some(Route::Straight) => (path::geometry(doc, Geometry::Straight), "path straight"),
        Some(Route::Curve) => (path::geometry(doc, Geometry::Curve), "path curve"),
        Some(Route::Reset) => (path::geometry(doc, Geometry::Reset), "path reset"),
        Some(Route::Cap) => {
            let cap = |key| kvs::value(&pairs, key).map(values::content);
            let (start, end) = (cap("start"), cap("end"));
            (
                path::caps(
                    doc,
                    start.as_ref().map(Option::as_deref),
                    end.as_ref().map(Option::as_deref),
                ),
                "path cap",
            )
        }
        Some(Route::Edit) => return edit_path(eff, false),
        None => return ExecResult::err(route::miss(descent.level, subverb)),
    };
    super::edit(eff, steps, label)
}

/// `path edit` and `path label edit`: the single-line editor on the one
/// selected connector's or link's content spans, or on its label.
fn edit_path(eff: &mut ConsoleEffects, on_label: bool) -> ExecResult {
    use crate::application::console::EditorOpen;
    let verb = if on_label { "path label edit" } else { "path edit" };
    let doc = eff.document();
    let path = match super::only_selected(doc) {
        Some(only) if crate::application::view::handles::is_path(doc.doc(), only) => only,
        _ => return ExecResult::err(format!("{verb}: select one connector or link")),
    };
    match on_label {
        true => super::open_editor(
            eff,
            EditorOpen::Label(path),
            "path label edit: opening the editor",
        ),
        false => super::open_editor(eff, EditorOpen::Line(path), "path edit: opening the editor"),
    }
}

/// The fields a `path` line's keys set, each from its last occurrence
/// (`kvs::value`).
fn fields(eff: &ConsoleEffects, pairs: &[Pair]) -> Result<PathFields, String> {
    let read = |key: &str| kvs::value(pairs, key);
    let number = |value| values::or_reset(value, values::number);
    Ok(PathFields {
        content: read("content").map(values::content),
        fit: read("fit")
            .map(|v| values::or_reset(v, values::fit))
            .transpose()?,
        spacing: read("spacing").map(number).transpose()?,
        size: read("size").map(number).transpose()?,
        color: read("color")
            .map(|v| values::color(eff.document().doc(), v))
            .transpose()?,
        anchors: read("anchors").map(values::anchors).transpose()?,
        crossings: read("crossings").map(values::crossings).transpose()?,
        visible: read("visible").map(values::boolean).transpose()?,
    })
}
