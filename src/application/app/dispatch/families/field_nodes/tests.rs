// SPDX-License-Identifier: MPL-2.0

//! Field editing I, through both of its surfaces, on one fixture
//! (`../fixtures/field.mandala.json`): every Action through the
//! family's body ([`super::run`], what `dispatch` runs before it syncs
//! the view) and every console form through its verb's `execute` (what
//! `execute_console_line` and IPC `act.console` run before they sync).
//!
//! **The expectations are written by hand**, as the lines of the
//! fixture each edit changes: a case lists `(old, new)` replacements of
//! the fixture's text, and the document the edit makes must save to
//! exactly that text. They are not the output of a run (TEST_CONVENTIONS
//! §T13 rule 2). Each case is also exactly one history entry, and one
//! undo gives back the fixture's bytes.

use baumhard::arena::NodeId;
use baumhard::document::element::DocKind;
use baumhard::document::format;
use baumhard::document::ids::NodeIdent;
use baumhard::document::writer::DEFAULT_HISTORY_LIMIT;

use super::run;
use crate::application::app::dispatch::cross_dispatch::DispatchOutcome;
use crate::application::app::dispatch::families::projected::Projected;
use crate::application::clipboard;
use crate::application::console::parser::{parse, Args, ParseResult};
use crate::application::console::{ConsoleEffects, ExecResult};
use crate::application::document::MindMapDocument;
use crate::application::keybinds::{Action, ColorAxis, FontSlot, FramePreviewTarget, ZoomBound};
use crate::application::view::inspect::children_of_kind;

/// The fixture every case starts from.
const FIXTURE: &str = include_str!("../fixtures/field.mandala.json");

/// The fixture, loaded, with nothing selected.
fn fixture() -> MindMapDocument {
    MindMapDocument::from_json_str(FIXTURE, None, DEFAULT_HISTORY_LIMIT).expect("the fixture loads")
}

/// The map as it saves.
fn bytes(doc: &MindMapDocument) -> String {
    format::save(doc.doc()).expect("saves")
}

/// The node with file id `ident`.
fn node(doc: &MindMapDocument, ident: u32) -> NodeId {
    doc.doc().node_by_ident(NodeIdent(ident)).expect("the node")
}

/// The first child of `kind` of node `ident`, or its `nth` section.
fn child(doc: &MindMapDocument, ident: u32, kind: DocKind, nth: usize) -> NodeId {
    children_of_kind(doc.doc(), node(doc, ident), kind)
        .nth(nth)
        .expect("the child")
}

/// What a case selects.
#[derive(Clone, Copy)]
enum Select {
    Node(u32),
    Nodes(&'static [u32]),
    Section(u32, usize),
    /// Grapheme clusters `start..end` of a node's first section.
    Range(u32, usize, usize),
    Connector(u32),
    Link(u32),
}

fn select(doc: &mut MindMapDocument, what: Select) {
    match what {
        Select::Node(id) => {
            let id = node(doc, id);
            doc.selection.select_only(id);
        }
        Select::Nodes(ids) => {
            let ids: Vec<NodeId> = ids.iter().map(|&id| node(doc, id)).collect();
            doc.selection.set(ids);
        }
        Select::Section(id, nth) => {
            let section = child(doc, id, DocKind::Section, nth);
            doc.selection.select_only(section);
        }
        Select::Range(id, start, end) => {
            let section = child(doc, id, DocKind::Section, 0);
            doc.selection.select_range(section, start, end);
        }
        Select::Connector(id) => {
            let connector = child(doc, id, DocKind::Connector, 0);
            doc.selection.select_only(connector);
        }
        Select::Link(id) => {
            let link = child(doc, id, DocKind::Link, 0);
            doc.selection.select_only(link);
        }
    }
}

/// What a case runs.
#[derive(Clone, Copy)]
enum Input {
    /// A console line, through its verb.
    Line(&'static str),
    /// An Action, through the family's body.
    Act(fn() -> Action),
}

/// Run `input` on `doc`: `Ok` with what a console line printed, or the
/// Action's outcome; `Err` with a console line's refusal.
fn run_input(doc: &mut MindMapDocument, input: Input) -> Result<String, String> {
    match input {
        Input::Line(line) => run_line(doc, line),
        Input::Act(action) => match run(&action(), doc) {
            DispatchOutcome::Handled => Ok("handled".to_string()),
            other => Err(format!("{other:?}")),
        },
    }
}

/// Run console `line` through its verb, as `execute_console_line` does.
pub(super) fn run_line(doc: &mut MindMapDocument, line: &str) -> Result<String, String> {
    let ParseResult::Ok { cmd, args } = parse(line) else {
        return Err(format!("{line:?} does not parse"));
    };
    let mut effects = ConsoleEffects::new(doc);
    match (cmd.execute)(&Args::new(&args), &mut effects) {
        ExecResult::Ok(message) => Ok(message),
        ExecResult::Lines(lines) => Ok(lines.into_iter().map(|l| l.text).collect::<Vec<_>>().join("\n")),
        ExecResult::Err(message) => Err(message),
    }
}

/// The fixture with `edits` made, in order, each `old` occurring exactly
/// once in the text as the edits before it left it.
fn expected(edits: &[(&str, &str)]) -> String {
    let mut text = FIXTURE.to_string();
    for (old, new) in edits {
        assert_eq!(
            text.matches(old).count(),
            1,
            "an expectation's {old:?} is not unique"
        );
        text = text.replacen(old, new, 1);
    }
    text
}

/// One case: a name, a selection, an input and the fixture lines it
/// changes.
struct Case {
    name: &'static str,
    select: Select,
    input: Input,
    edits: &'static [(&'static str, &'static str)],
}

const N1: Select = Select::Node(1);
const N2: Select = Select::Node(2);
const N3: Select = Select::Node(3);

/// Node 1's lines, as the fixture spells them.
const N1_COLOR: &str = r#"      "color": "var(fg)",
"#;
const N1_FRAME: &str = r#""frame": {"fit": "repeat", "rings": [{"spans": [{"text": "─"}]}]}"#;
/// Node 2's rounded outline.
const N2_SHAPE: &str = r#"      "shape": {"rectangle": {"radius": 25}},
"#;
const N3_SECTIONS: &str = r#""sections": [{"spans": [{"text": "plain"}]}],"#;
const N3_ZOOM: &str = r#"      "zoom": {"min": 0.25},
"#;

/// Every console form and every Action of the family.
const CASES: &[Case] = &[
    // ── node ──
    Case {
        name: "node resize",
        select: N1,
        input: Input::Line("node resize 120 80"),
        edits: &[(N1_COLOR, "      \"min_size\": [120.0, 80.0],\n      \"color\": \"var(fg)\",\n")],
    },
    Case {
        name: "node fit",
        select: N2,
        input: Input::Line("node fit"),
        edits: &[("      \"min_size\": [200.0, 60.0],\n", "")],
    },
    Case {
        name: "node fields on two nodes",
        select: Select::Nodes(&[1, 3]),
        input: Input::Line("node shape=ellipse palette=warm folded=true hidden=true opacity=0.5"),
        edits: &[
            (
                N1_COLOR,
                "      \"shape\": \"ellipse\",\n      \"palette\": \"warm\",\n      \"folded\": true,\n      \"hidden\": true,\n      \"opacity\": 0.5,\n      \"color\": \"var(fg)\",\n",
            ),
            (
                N3_ZOOM,
                "      \"shape\": \"ellipse\",\n      \"palette\": \"warm\",\n      \"zoom\": {\"min\": 0.25},\n      \"folded\": true,\n      \"hidden\": true,\n      \"opacity\": 0.5,\n",
            ),
        ],
    },
    Case {
        name: "node shape=rectangle squares a rounded node",
        select: N2,
        input: Input::Line("node shape=rectangle"),
        edits: &[(N2_SHAPE, "      \"shape\": {\"rectangle\": {\"radius\": 0}},\n")],
    },
    Case {
        name: "node radius",
        select: N1,
        input: Input::Line("node radius=25"),
        edits: &[(N1_COLOR, "      \"shape\": {\"rectangle\": {\"radius\": 25}},\n      \"color\": \"var(fg)\",\n")],
    },
    Case {
        name: "node channel",
        select: N3,
        input: Input::Line("node channel=3"),
        edits: &[("\"id\": 3,\n", "\"id\": 3,\n      \"channel\": 3,\n")],
    },
    // ── section ──
    Case {
        name: "section move by a delta",
        select: Select::Section(1, 1),
        input: Input::Line("section move dx=5 dy=-5"),
        edits: &[("\"offset\": [0.0, 40.0]", "\"offset\": [5.0, 35.0]")],
    },
    Case {
        name: "section move to an offset",
        select: Select::Section(1, 1),
        input: Input::Line("section move x=1 y=2"),
        edits: &[("\"offset\": [0.0, 40.0]", "\"offset\": [1.0, 2.0]")],
    },
    Case {
        name: "section resize by index",
        select: N1,
        input: Input::Line("section resize w=100 h=30 section=0"),
        edits: &[("[{\"spans\": [{\"text\": \"Title\"}]}", "[{\"min_size\": [100.0, 30.0], \"spans\": [{\"text\": \"Title\"}]}")],
    },
    Case {
        name: "section resize fill",
        select: N2,
        input: Input::Line("section resize fill"),
        edits: &[("{\"min_size\": [180.0, 40.0], \"spans\"", "{\"spans\"")],
    },
    Case {
        name: "section align",
        select: N2,
        input: Input::Line("section align=center"),
        edits: &[("[180.0, 40.0], \"spans\"", "[180.0, 40.0], \"align\": \"center\", \"spans\"")],
    },
    Case {
        name: "section text",
        select: N3,
        input: Input::Line("section text \"two words\""),
        edits: &[("{\"text\": \"plain\"}", "{\"text\": \"two words\"}")],
    },
    Case {
        name: "section add first",
        select: N3,
        input: Input::Line("section add at=0 text=first"),
        edits: &[(N3_SECTIONS, "\"sections\": [{\"spans\": [{\"text\": \"first\"}]}, {\"spans\": [{\"text\": \"plain\"}]}],")],
    },
    Case {
        name: "section add last",
        select: N3,
        input: Input::Line("section add text=second"),
        edits: &[(N3_SECTIONS, "\"sections\": [{\"spans\": [{\"text\": \"plain\"}]}, {\"spans\": [{\"text\": \"second\"}]}],")],
    },
    Case {
        name: "section delete",
        select: Select::Section(1, 1),
        input: Input::Line("section delete"),
        edits: &[(", {\"channel\": 1, \"offset\": [0.0, 40.0], \"spans\": [{\"text\": \"body\"}]}", "")],
    },
    Case {
        name: "section split",
        select: N3,
        input: Input::Line("section split at=2"),
        edits: &[(N3_SECTIONS, "\"sections\": [{\"spans\": [{\"text\": \"pl\"}]}, {\"spans\": [{\"text\": \"ain\"}]}],")],
    },
    // ── frame ──
    Case {
        name: "frame fields",
        select: N1,
        input: Input::Line("frame start=top direction=ccw fit=once:· gap=2 inset=4"),
        edits: &[(
            N1_FRAME,
            "\"frame\": {\"start\": \"top\", \"direction\": \"counterclockwise\", \"fit\": {\"once\": {\"filler\": \"·\"}}, \"gap\": 2.0, \"inset\": 4.0, \"rings\": [{\"spans\": [{\"text\": \"─\"}]}]}",
        )],
    },
    Case {
        name: "frame ring layout fields",
        select: N1,
        input: Input::Line("frame span=natural sides=✦ spacing=2"),
        edits: &[(
            "{\"fit\": \"repeat\", \"rings\"",
            "{\"fit\": \"repeat\", \"span\": \"natural\", \"sides\": \"✦\", \"spacing\": 2.0, \"rings\"",
        )],
    },
    Case {
        name: "frame reset takes a field away",
        select: N1,
        input: Input::Line("frame fit=reset"),
        edits: &[("{\"fit\": \"repeat\", \"rings\"", "{\"rings\"")],
    },
    Case {
        name: "frame sides off",
        select: N1,
        input: Input::Line("frame sides=false"),
        edits: &[("{\"fit\": \"repeat\", \"rings\"", "{\"fit\": \"repeat\", \"sides\": false, \"rings\"")],
    },
    Case {
        name: "frame ring color",
        select: N1,
        input: Input::Line("frame ring 0 color=#ff0000"),
        edits: &[("\"rings\": [{\"spans\"", "\"rings\": [{\"color\": \"#ff0000\", \"spans\"")],
    },
    Case {
        name: "frame start at an edge",
        select: N1,
        input: Input::Line("frame start=left:0.25 fit=fit:0.5,1.5"),
        edits: &[(
            N1_FRAME,
            "\"frame\": {\"start\": {\"edge\": \"left\", \"at\": 0.25}, \"fit\": {\"fit\": {\"min\": 0.5, \"max\": 1.5}}, \"rings\": [{\"spans\": [{\"text\": \"─\"}]}]}",
        )],
    },
    Case {
        name: "frame off",
        select: N1,
        input: Input::Line("frame off"),
        edits: &[("\"frame\": {\"fit\"", "\"frame\": {\"visible\": false, \"fit\"")],
    },
    Case {
        name: "frame on gives a frame",
        select: N3,
        input: Input::Line("frame on"),
        edits: &[(N3_SECTIONS, "\"sections\": [{\"spans\": [{\"text\": \"plain\"}]}],\n      \"frame\": {\"fit\": \"repeat\", \"rings\": [{\"spans\": [{\"text\": \"─\"}], \"vertical\": \"│\", \"corners\": [\"┌\", \"┐\", \"┘\", \"└\"]}]},")],
    },
    Case {
        name: "frame ring add",
        select: N1,
        input: Input::Line("frame ring add text=two size=0.1"),
        edits: &[("{\"text\": \"─\"}]}]}", "{\"text\": \"─\"}]}, {\"size\": 0.1, \"spans\": [{\"text\": \"two\"}]}]}")],
    },
    Case {
        name: "frame ring add to a node with none",
        select: N3,
        input: Input::Line("frame ring add text=poem"),
        edits: &[(N3_SECTIONS, "\"sections\": [{\"spans\": [{\"text\": \"plain\"}]}],\n      \"frame\": {\"rings\": [{\"spans\": [{\"text\": \"poem\"}]}]},")],
    },
    Case {
        name: "frame ring set",
        select: N1,
        input: Input::Line("frame ring 0 text=═ size=0.2 fit=spread"),
        edits: &[("\"rings\": [{\"spans\": [{\"text\": \"─\"}]}]", "\"rings\": [{\"fit\": \"spread\", \"size\": 0.2, \"spans\": [{\"text\": \"═\"}]}]")],
    },
    Case {
        name: "frame ring delete",
        select: N1,
        input: Input::Line("frame ring 0 delete"),
        edits: &[(N1_FRAME, "\"frame\": {\"fit\": \"repeat\"}")],
    },
    // ── color, font, zoom ──
    Case {
        name: "color on two nodes",
        select: Select::Nodes(&[1, 3]),
        input: Input::Line("color text=#ff0000"),
        edits: &[
            ("\"color\": \"var(fg)\"", "\"color\": \"#ff0000\""),
            (N3_ZOOM, "      \"zoom\": {\"min\": 0.25},\n      \"color\": \"#ff0000\",\n"),
        ],
    },
    Case {
        name: "color of a frame and its rings",
        select: N1,
        input: Input::Line("color border=#00ff00 ring=var(accent)"),
        edits: &[(
            N1_FRAME,
            "\"frame\": {\"fit\": \"repeat\", \"color\": \"#00ff00\", \"rings\": [{\"color\": \"var(accent)\", \"spans\": [{\"text\": \"─\"}]}]}",
        )],
    },
    Case {
        name: "color reset on a connector",
        select: Select::Connector(2),
        input: Input::Line("color text=reset"),
        edits: &[(",\n      \"connector\": {\"color\": \"var(accent)\"}", "")],
    },
    Case {
        name: "color of a link",
        select: Select::Link(3),
        input: Input::Line("color border=palette(text)"),
        edits: &[("{\"to\": 2}", "{\"to\": 2, \"color\": \"palette(text)\"}")],
    },
    Case {
        name: "color of a range across clusters",
        select: Select::Range(2, 1, 3),
        input: Input::Line("color text=#ff0000"),
        edits: &[(
            "\"spans\": [{\"text\": \"a🌸‍🌸‍🌸é̂b\"}]",
            "\"spans\": [{\"text\": \"a\"}, {\"text\": \"🌸‍🌸‍🌸é̂\", \"color\": \"#ff0000\"}, {\"text\": \"b\"}]",
        )],
    },
    Case {
        name: "font on a node",
        select: N1,
        input: Input::Line("font size=20 weight=bold italic=true"),
        edits: &[(N1_COLOR, "      \"size\": 20.0,\n      \"color\": \"var(fg)\",\n      \"weight\": \"bold\",\n      \"italic\": true,\n")],
    },
    Case {
        name: "font family",
        select: N3,
        input: Input::Line("font family=Novem"),
        edits: &[(N3_ZOOM, "      \"zoom\": {\"min\": 0.25},\n      \"font\": \"Novem\",\n")],
    },
    Case {
        name: "font size on a connector",
        select: Select::Connector(2),
        input: Input::Line("font size=9"),
        edits: &[("\"connector\": {\"color\"", "\"connector\": {\"size\": 9.0, \"color\"")],
    },
    Case {
        name: "zoom both bounds",
        select: N2,
        input: Input::Line("zoom min=0.5 max=2"),
        edits: &[(N2_SHAPE, "      \"shape\": {\"rectangle\": {\"radius\": 25}},\n      \"zoom\": {\"min\": 0.5, \"max\": 2.0},\n")],
    },
    Case {
        name: "zoom keeps the other bound",
        select: N3,
        input: Input::Line("zoom max=4"),
        edits: &[(N3_ZOOM, "      \"zoom\": {\"min\": 0.25, \"max\": 4.0},\n")],
    },
    Case {
        name: "zoom unset takes a bound away",
        select: N3,
        input: Input::Line("zoom min=unset max=3"),
        edits: &[(N3_ZOOM, "      \"zoom\": {\"max\": 3.0},\n")],
    },
    Case {
        name: "zoom clear",
        select: N3,
        input: Input::Line("zoom clear"),
        edits: &[(N3_ZOOM, "")],
    },
    // ── range, theme, defaults ──
    Case {
        name: "range across clusters",
        select: N2,
        input: Input::Line("range 1 3 weight=bold italic=true"),
        edits: &[(
            "\"spans\": [{\"text\": \"a🌸‍🌸‍🌸é̂b\"}]",
            "\"spans\": [{\"text\": \"a\"}, {\"text\": \"🌸‍🌸‍🌸é̂\", \"weight\": \"bold\", \"italic\": true}, {\"text\": \"b\"}]",
        )],
    },
    Case {
        name: "theme variant",
        select: N1,
        input: Input::Line("theme variant light"),
        edits: &[("\"active\": \"dark\"", "\"active\": \"light\"")],
    },
    Case {
        name: "theme set in the active variant",
        select: N1,
        input: Input::Line("theme set accent=#000000"),
        edits: &[("\"accent\": \"#30b082\"", "\"accent\": \"#000000\"")],
    },
    Case {
        name: "theme set in a named variant",
        select: N1,
        input: Input::Line("theme set fg=#ffffff variant=light"),
        edits: &[("\"fg\": \"#1b1b1b\"", "\"fg\": \"#ffffff\"")],
    },
    Case {
        name: "defaults",
        select: N1,
        input: Input::Line("defaults frame.fit=repeat ring.size=0.2 span.weight=bold section.size=reset"),
        edits: &[(
            "    \"section\": {\n      \"size\": 14.0\n    }\n",
            "    \"frame\": {\n      \"fit\": \"repeat\"\n    },\n    \"ring\": {\n      \"size\": 0.2\n    },\n    \"span\": {\n      \"weight\": \"bold\"\n    }\n",
        )],
    },
    // ── the Actions ──
    Case {
        name: "SetColor",
        select: N3,
        input: Input::Act(|| Action::SetColor {
            axis: ColorAxis::Text,
            value: "var(accent)".into(),
        }),
        edits: &[(N3_ZOOM, "      \"zoom\": {\"min\": 0.25},\n      \"color\": \"var(accent)\",\n")],
    },
    Case {
        name: "SetFont",
        select: N3,
        input: Input::Act(|| Action::SetFont {
            slot: FontSlot::Weight,
            value: "700".into(),
        }),
        edits: &[(N3_ZOOM, "      \"zoom\": {\"min\": 0.25},\n      \"weight\": \"bold\",\n")],
    },
    Case {
        name: "SetFontFamily",
        select: N3,
        input: Input::Act(|| Action::SetFontFamily("Galatia SIL".into())),
        edits: &[(N3_ZOOM, "      \"zoom\": {\"min\": 0.25},\n      \"font\": \"Galatia SIL\",\n")],
    },
    Case {
        name: "SetZoom",
        select: N3,
        input: Input::Act(|| Action::SetZoom {
            bound: ZoomBound::Min,
            value: "unset".into(),
        }),
        edits: &[(N3_ZOOM, "")],
    },
    Case {
        name: "ClearZoom",
        select: N3,
        input: Input::Act(|| Action::ClearZoom),
        edits: &[(N3_ZOOM, "")],
    },
    Case {
        name: "SetFrameField",
        select: N1,
        input: Input::Act(|| Action::SetFrameField {
            field: "inset".into(),
            value: "3".into(),
        }),
        edits: &[("{\"fit\": \"repeat\", \"rings\"", "{\"fit\": \"repeat\", \"inset\": 3.0, \"rings\"")],
    },
    Case {
        name: "SetFrameField span",
        select: N1,
        input: Input::Act(|| Action::SetFrameField {
            field: "span".into(),
            value: "0.5".into(),
        }),
        edits: &[("{\"fit\": \"repeat\", \"rings\"", "{\"fit\": \"repeat\", \"span\": 0.5, \"rings\"")],
    },
    Case {
        name: "SetFrameField sides with a color",
        select: N1,
        input: Input::Act(|| Action::SetFrameField {
            field: "sides".into(),
            value: r#"{"content": "·", "color": "var(accent)"}"#.into(),
        }),
        edits: &[(
            "{\"fit\": \"repeat\", \"rings\"",
            "{\"fit\": \"repeat\", \"sides\": {\"content\": \"·\", \"color\": \"var(accent)\"}, \"rings\"",
        )],
    },
    Case {
        name: "CycleFrameContent",
        select: N1,
        input: Input::Act(|| Action::CycleFrameContent),
        edits: &[(
            "{\"text\": \"─\"}]}",
            "{\"text\": \"━\"}], \"vertical\": \"┃\", \"corners\": [\"┏\", \"┓\", \"┛\", \"┗\"]}",
        )],
    },
    Case {
        name: "CycleFrameContent gives a frame",
        select: N3,
        input: Input::Act(|| Action::CycleFrameContent),
        edits: &[(N3_SECTIONS, "\"sections\": [{\"spans\": [{\"text\": \"plain\"}]}],\n      \"frame\": {\"fit\": \"repeat\", \"rings\": [{\"spans\": [{\"text\": \"─\"}], \"vertical\": \"│\", \"corners\": [\"┌\", \"┐\", \"┘\", \"└\"]}]},")],
    },
    Case {
        name: "ToggleFrameVisible",
        select: N1,
        input: Input::Act(|| Action::ToggleFrameVisible),
        edits: &[("\"frame\": {\"fit\"", "\"frame\": {\"visible\": false, \"fit\"")],
    },
    Case {
        name: "ToggleFrameVisible gives a frame",
        select: N3,
        input: Input::Act(|| Action::ToggleFrameVisible),
        edits: &[(N3_SECTIONS, "\"sections\": [{\"spans\": [{\"text\": \"plain\"}]}],\n      \"frame\": {\"fit\": \"repeat\", \"rings\": [{\"spans\": [{\"text\": \"─\"}], \"vertical\": \"│\", \"corners\": [\"┌\", \"┐\", \"┘\", \"└\"]}]},")],
    },
    Case {
        name: "SetSectionOffsetDelta",
        select: Select::Section(1, 1),
        input: Input::Act(|| Action::SetSectionOffsetDelta {
            dx: "-1".into(),
            dy: "2".into(),
        }),
        edits: &[("\"offset\": [0.0, 40.0]", "\"offset\": [-1.0, 42.0]")],
    },
    Case {
        name: "SetSectionOffsetAbs",
        select: Select::Section(1, 1),
        input: Input::Act(|| Action::SetSectionOffsetAbs {
            x: "7".into(),
            y: "8".into(),
        }),
        edits: &[("\"offset\": [0.0, 40.0]", "\"offset\": [7.0, 8.0]")],
    },
    Case {
        name: "SetSectionSizeAbs",
        select: N3,
        input: Input::Act(|| Action::SetSectionSizeAbs {
            w: "50".into(),
            h: "20".into(),
        }),
        edits: &[("{\"spans\": [{\"text\": \"plain\"}]}", "{\"min_size\": [50.0, 20.0], \"spans\": [{\"text\": \"plain\"}]}")],
    },
    Case {
        name: "SetSectionSizeFillParent",
        select: N2,
        input: Input::Act(|| Action::SetSectionSizeFillParent),
        edits: &[("{\"min_size\": [180.0, 40.0], \"spans\"", "{\"spans\"")],
    },
    Case {
        name: "SetSectionText",
        select: N2,
        input: Input::Act(|| Action::SetSectionText { text: "one".into() }),
        edits: &[("{\"text\": \"a🌸‍🌸‍🌸é̂b\"}", "{\"text\": \"one\"}")],
    },
    Case {
        name: "AddSection",
        select: N3,
        input: Input::Act(|| Action::AddSection {
            at: "".into(),
            text: "".into(),
        }),
        edits: &[(N3_SECTIONS, "\"sections\": [{\"spans\": [{\"text\": \"plain\"}]}, {}],")],
    },
    Case {
        name: "DeleteSection",
        select: Select::Section(1, 0),
        input: Input::Act(|| Action::DeleteSection),
        edits: &[("[{\"spans\": [{\"text\": \"Title\"}]}, {", "[{")],
    },
    Case {
        name: "SplitSection",
        select: N3,
        input: Input::Act(|| Action::SplitSection {
            at_grapheme: "1".into(),
        }),
        edits: &[(N3_SECTIONS, "\"sections\": [{\"spans\": [{\"text\": \"p\"}]}, {\"spans\": [{\"text\": \"lain\"}]}],")],
    },
];

/// **Every Action and every console form of the field family makes the
/// document its case expects, as exactly one history entry, and one undo
/// gives back the fixture's bytes.** Precondition: the fixture saves
/// back to its own bytes, so a difference is the edit's.
#[test]
fn test_every_field_edit_makes_its_expected_document_in_one_entry() {
    assert_eq!(
        bytes(&fixture()),
        FIXTURE,
        "the fixture is in the saver's spelling"
    );
    for case in CASES {
        let mut doc = fixture();
        select(&mut doc, case.select);
        let entries = doc.doc().history().count();
        let ran = run_input(&mut doc, case.input);
        assert!(ran.is_ok(), "{}: ran, not {ran:?}", case.name);
        assert_eq!(
            bytes(&doc),
            expected(case.edits),
            "{}: the saved document",
            case.name
        );
        assert_eq!(
            doc.doc().history().count(),
            entries + 1,
            "{}: exactly one entry",
            case.name
        );
        doc.undo();
        assert_eq!(bytes(&doc), FIXTURE, "{}: undo gives back the fixture", case.name);
    }
}

/// **`node fit` clears the minimum size, and the node is then drawn at
/// the size of its text, following it** (D5). Node 2's minimum size is
/// larger than its short text: its drawn rectangle is that size; after
/// `node fit` it is smaller in both directions, and a longer text
/// widens it. Control: before the fit the same longer text does not
/// change the drawn rectangle, which the minimum size still holds.
#[test]
fn test_node_fit_draws_the_node_at_the_size_of_its_text() {
    let mut doc = fixture();
    let mut p = Projected::new(&mut doc);
    let n2 = node(&doc, 2);
    let rect = |p: &Projected| p.projector.node_rect(n2).expect("node 2 is drawn").size;
    assert_eq!(
        rect(&p),
        glam::Vec2::new(200.0, 60.0),
        "drawn at its minimum size"
    );

    doc.selection.select_only(n2);
    run_line(&mut doc, "section text abc").expect("the text applies");
    p.sync(&mut doc);
    assert_eq!(
        rect(&p),
        glam::Vec2::new(200.0, 60.0),
        "control: under the minimum size a longer text changes nothing"
    );

    run_line(&mut doc, "node fit").expect("node fit applies");
    p.sync(&mut doc);
    let fitted = rect(&p);
    assert!(
        fitted.x < 200.0 && fitted.y < 60.0,
        "fitted to its text, smaller than the minimum it had: {fitted}"
    );
    run_line(
        &mut doc,
        "section text \"a much longer line of text than before\"",
    )
    .expect("applies");
    p.sync(&mut doc);
    let grown = rect(&p);
    assert!(
        grown.x > fitted.x,
        "the drawn size follows the text: {grown} after {fitted}"
    );
    assert_eq!(grown.y, fitted.y, "one line still");
}

/// **`theme variant` re-projects exactly the elements that read a theme
/// variable.** In the fixture node 1's color is `var(fg)`, which both
/// its sections inherit, and node 2's connector is `var(accent)`; nothing
/// else reads a variable. Switching the variant writes the glyphs of
/// those three and of nothing else — node 1's ring, node 2's section,
/// node 3's section and the link are untouched. Control: an edit to node
/// 3's text writes node 3's section and the link that leaves its box, so
/// the comparison can see elements outside the variable's readers.
#[test]
fn test_theme_variant_reprojects_exactly_the_variable_readers() {
    let mut doc = fixture();
    let mut p = Projected::new(&mut doc);
    let mut readers = vec![
        child(&doc, 1, DocKind::Section, 0),
        child(&doc, 1, DocKind::Section, 1),
        child(&doc, 2, DocKind::Connector, 0),
    ];
    readers.sort();
    run_line(&mut doc, "theme variant light").expect("the switch applies");
    assert_eq!(p.sync(&mut doc), readers, "exactly the variable readers");

    let mut own = vec![
        child(&doc, 3, DocKind::Section, 0),
        child(&doc, 3, DocKind::Link, 0),
    ];
    own.sort();
    doc.selection.select_only(node(&doc, 3));
    run_line(&mut doc, "section text other").expect("applies");
    assert_eq!(p.sync(&mut doc), own, "control: another edit writes its own");
}

/// **`range` styles by grapheme cluster and leaves the spans
/// normalized.** Node 2's text is `a`, a five-code-point emoji, an `é`
/// with a combining circumflex, and `b`: four clusters. `range 1 3`
/// bolds the emoji and the marked `é` whole — three spans — and `range 0 4`
/// then bolds the rest, after which the normalization merges the four
/// equal spans into one. Control: a range counted in code points would
/// cut inside the emoji, which the first span list rules out.
#[test]
fn test_range_styles_by_grapheme_and_normalizes() {
    use baumhard::document::element::DocElement;
    let mut doc = fixture();
    doc.selection.select_only(node(&doc, 2));
    let section = child(&doc, 2, DocKind::Section, 0);
    let spans = |doc: &MindMapDocument| -> Vec<(String, bool)> {
        children_of_kind(doc.doc(), section, DocKind::Span)
            .filter_map(|id| match doc.doc().get(id) {
                Some(DocElement::Span(span)) => Some((span.text.clone(), span.style.weight.is_some())),
                _ => None,
            })
            .collect()
    };
    run_line(&mut doc, "range 1 3 weight=bold").expect("applies");
    let emoji = "\u{1F338}\u{200D}\u{1F338}\u{200D}\u{1F338}";
    let marked = "\u{e9}\u{302}";
    assert_eq!(
        spans(&doc),
        vec![
            ("a".to_string(), false),
            (format!("{emoji}{marked}"), true),
            ("b".to_string(), false),
        ]
    );
    run_line(&mut doc, "range 0 4 weight=bold").expect("applies");
    assert_eq!(
        spans(&doc),
        vec![(format!("a{emoji}{marked}b"), true)],
        "one span"
    );
    assert_eq!(doc.doc().history().count(), 2, "one entry each");
}

/// **A frame preview is a transaction: cancelled, it leaves the document
/// byte for byte as it was and the history as it was; committed, it is
/// one entry.** A second preview replaces the first rather than adding
/// to it, and while one is open the document refuses every other edit
/// (D28), on the console line and as the Action's reason. The Actions
/// and the console reach the same transaction.
///
/// Controls: the preview does change the document while open, so the
/// byte comparison after the cancel is one an unreverted preview fails;
/// and with the preview gone the refused edit applies.
#[test]
fn test_a_frame_preview_cancels_to_nothing_and_commits_as_one_entry() {
    use crate::application::document::{Interaction, TRANSACTION_OPEN_STATUS};
    let mut doc = fixture();
    doc.selection.select_only(node(&doc, 1));
    let entries = doc.doc().history().count();

    run_line(&mut doc, "frame preview fit=spread").expect("the preview stages");
    assert_eq!(doc.open_interaction(), Some(Interaction::FramePreview));
    assert_ne!(bytes(&doc), FIXTURE, "control: the preview shows");
    assert_eq!(
        run_line(&mut doc, "color text=#ff0000"),
        Err(TRANSACTION_OPEN_STATUS.to_string()),
        "another edit is refused while the preview is open"
    );
    assert_eq!(
        run(&Action::CycleFrameContent, &mut doc),
        DispatchOutcome::Refused(TRANSACTION_OPEN_STATUS),
        "an Action too, with the reason"
    );
    run_line(&mut doc, "frame cancel").expect("the cancel runs");
    assert_eq!(bytes(&doc), FIXTURE, "cancelled: byte for byte as before");
    assert_eq!(doc.doc().history().count(), entries, "and no entry");
    assert_eq!(doc.open_interaction(), None);
    run_line(&mut doc, "color text=#ff0000").expect("control: with no preview the edit applies");
    doc.undo();

    let set_preview = |field: &str, value: &str| Action::SetFramePreview {
        target_kind: FramePreviewTarget::Node,
        field: field.into(),
        value: value.into(),
    };
    assert_eq!(
        run(&set_preview("inset", "9"), &mut doc),
        DispatchOutcome::Handled
    );
    assert_eq!(run(&set_preview("gap", "2"), &mut doc), DispatchOutcome::Handled);
    assert_eq!(
        run(&Action::CommitFramePreview, &mut doc),
        DispatchOutcome::Handled
    );
    assert_eq!(
        bytes(&doc),
        expected(&[(
            "{\"fit\": \"repeat\", \"rings\"",
            "{\"fit\": \"repeat\", \"gap\": 2.0, \"rings\""
        )]),
        "the second preview replaced the first"
    );
    assert_eq!(doc.doc().history().count(), entries + 1, "committed: one entry");
    assert_eq!(
        run(&Action::CommitFramePreview, &mut doc),
        DispatchOutcome::Unhandled,
        "nothing left to commit"
    );
    assert_eq!(
        run(&Action::CancelFramePreview, &mut doc),
        DispatchOutcome::Unhandled
    );
    doc.undo();
    assert_eq!(bytes(&doc), FIXTURE, "and one undo takes it back");
}

/// **A frame preview begun while an edit animates finishes the edit,
/// and outlives the edit's end** (D28; review of #331, where the
/// animated edit and #330's preview shared one transaction slot). The
/// preview's `begin` fast-forwards the edit and commits it, the first
/// entry; a tick past the edit's old end time leaves the preview open;
/// and `frame commit` makes the second entry.
///
/// Control: with the edit's tick ending whatever the shared slot held,
/// the tick at the old end time committed the preview, and the
/// `frame commit` found nothing to commit.
#[test]
fn test_a_frame_preview_during_an_animated_edit_outlives_the_edits_end() {
    use crate::application::app::dispatch::families::edits::{run_edit, Undrawn};
    use crate::application::document::Interaction;
    use crate::application::edits::EditRegistry;
    use baumhard::document::writer::ChangeSource;
    let mut doc = fixture();
    doc.selection.select_only(node(&doc, 1));
    let entries = doc.doc().history().count();
    let nudge = baumhard::document::edit::parse_edits(
        r#"{"edits":[{"id":"nudge","name":"Nudge","reach":"self","target":"node","mutations":[{"node":{"nudge":[50.0,0.0]}}],"animate":{"ms":400}}]}"#,
    )
    .expect("the edit reads");
    let registry = EditRegistry::new(nudge, Vec::new());
    run_edit(
        &mut doc,
        &mut Undrawn,
        &registry,
        "nudge",
        None,
        ChangeSource::Edit,
        0.0,
    )
    .expect("the edit starts");
    doc.tick_animation(100.0);
    assert!(doc.is_animating(), "precondition: the edit is part way");

    run_line(&mut doc, "frame preview fit=spread").expect("the preview stages");
    assert!(!doc.is_animating(), "the preview's begin finished the edit");
    assert_eq!(doc.doc().history().count(), entries + 1, "the edit's entry");

    assert!(!doc.tick_animation(1000.0), "no animation is left to write");
    assert_eq!(
        doc.open_interaction(),
        Some(Interaction::FramePreview),
        "the preview is still open past the edit's end"
    );
    run_line(&mut doc, "frame commit").expect("the commit runs");
    assert_eq!(doc.doc().history().count(), entries + 2, "the preview's entry");
    assert_eq!(doc.open_interaction(), None);
}

/// **A frame preview never ends another interaction's transaction.**
/// With a transaction another interaction opened, `frame commit` and
/// `frame cancel` find no preview and leave it open, and a preview is
/// refused as busy. Control: the same commit ends a preview.
#[test]
fn test_a_frame_preview_leaves_another_interactions_transaction_alone() {
    use crate::application::document::Interaction;
    use baumhard::document::writer::transaction::TransactionKind;
    use baumhard::document::writer::ChangeSource;
    let mut doc = fixture();
    doc.selection.select_only(node(&doc, 1));
    assert!(doc.begin(
        ChangeSource::Input,
        TransactionKind::Interactive,
        Interaction::Test
    ));
    assert!(run_line(&mut doc, "frame commit").is_err());
    assert!(run_line(&mut doc, "frame cancel").is_err());
    assert!(run_line(&mut doc, "frame preview gap=1").is_err(), "busy");
    assert_eq!(doc.open_interaction(), Some(Interaction::Test), "still open");
    assert!(doc.cancel(Interaction::Test));
    run_line(&mut doc, "frame preview gap=1").expect("control: a preview opens");
    run_line(&mut doc, "frame commit").expect("control: and commits");
    assert_eq!(doc.open_interaction(), None);
}

/// **`font family=` takes exactly the faces a map's `font` key takes**
/// (`format::font`): a compiled family is set on the node, an installed
/// one too, by its name, whether or not this machine has it (#329), and
/// a name the loader refuses — one that holds a control character — is
/// refused with the reason, applying nothing. Controls: the accepted
/// faces are ones the loader reads, and the refusal changes no revision;
/// `values::font` taking a refused name as a reset turns the refusal arm
/// red.
#[test]
fn test_font_family_takes_what_the_loader_takes() {
    let face = baumhard::font::fonts::compiled_families()
        .iter()
        .map(|(name, _)| name.as_str())
        .find(|family| baumhard::document::format::font(family).is_ok())
        .expect("a compiled face")
        .to_string();
    let mut doc = fixture();
    doc.selection.select_only(node(&doc, 3));
    let line = format!("font family=\"{face}\"");
    run_line(&mut doc, &line).expect("a compiled face is taken");
    assert!(
        bytes(&doc).contains(&format!("\"font\": \"{face}\"")),
        "{face} is saved"
    );
    run_line(&mut doc, "font family=\"Nope Sans\"").expect("an installed family is taken");
    assert!(
        bytes(&doc).contains("\"font\": \"Nope Sans\""),
        "Nope Sans is saved by its name"
    );
    let revision = doc.revision();
    assert!(run_line(&mut doc, "font family=\"Bell\u{7}\"").is_err());
    assert_eq!(doc.revision(), revision, "a refused face applies nothing");
    assert_eq!(
        run(&Action::SetFontFamily("Bell\u{7}".into()), &mut doc),
        DispatchOutcome::Unhandled
    );
}

/// **`ReplaceFontFamily` rewrites the map's references to an installed
/// family as one undo entry** (#329), whatever is selected, and leaves
/// the missing-font notice saying what is still missing; undo restores
/// the family. The family is named on two nodes and a section, so the
/// replacement's steps are of two kinds. Controls: `missing_fonts::replace`
/// applying one request per step turns the one-entry arm red (two
/// entries); a family the map names nowhere applies nothing and is
/// `Unhandled`.
#[test]
fn test_replace_font_family_is_one_undo_entry_across_the_map() {
    let mut doc = fixture();
    doc.selection.select_only(node(&doc, 3));
    run_line(&mut doc, "font family=\"Nope Sans\"").expect("an installed family is taken");
    doc.selection.select_only(node(&doc, 1));
    run_line(&mut doc, "font family=\"Nope Sans\"").expect("on a second node");
    doc.selection.select_only(child(&doc, 3, DocKind::Section, 0));
    run_line(&mut doc, "font family=\"Nope Sans\"").expect("on a section");
    assert_eq!(
        bytes(&doc).matches("\"font\": \"Nope Sans\"").count(),
        3,
        "precondition: two nodes and a section"
    );
    doc.selection.clear();
    let depth = doc.doc().history().count();
    let replace = Action::ReplaceFontFamily {
        family: "Nope Sans".into(),
        with: "Public Pixel".into(),
    };
    assert_eq!(run(&replace, &mut doc), DispatchOutcome::Handled);
    assert_eq!(doc.doc().history().count(), depth + 1, "one undo entry");
    let saved = bytes(&doc);
    assert!(
        !saved.contains("Nope Sans"),
        "every reference is rewritten: {saved}"
    );
    assert_eq!(saved.matches("\"font\": \"Public Pixel\"").count(), 3);
    assert_eq!(doc.font_notice(), None, "nothing is missing any more");
    doc.undo();
    assert_eq!(
        bytes(&doc).matches("\"font\": \"Nope Sans\"").count(),
        3,
        "undo restores all three"
    );
    assert_eq!(
        run(&replace, &mut doc),
        DispatchOutcome::Handled,
        "and it runs again"
    );
    assert_eq!(
        run(
            &Action::ReplaceFontFamily {
                family: "Named Nowhere".into(),
                with: "Public Pixel".into(),
            },
            &mut doc
        ),
        DispatchOutcome::Unhandled,
        "a family the map names nowhere changes nothing"
    );
}

/// **Elements that receive the same thing are one walk; elements that
/// receive different things are one walk each.** Two nodes given one
/// color are one step; two nodes whose zoom windows come out different
/// — node 3 keeps its own `min` — are two, and two whose windows come
/// out equal are one again. Control: a grouping that never merged would
/// give the color two steps.
#[test]
fn test_a_field_edit_is_one_walk_per_distinct_value() {
    use crate::application::fields::style;
    use baumhard::document::values::{ColorRef, Rgba};
    let mut doc = fixture();
    select(&mut doc, Select::Nodes(&[1, 3]));
    let red = Some(ColorRef::Rgba(Rgba::opaque(255, 0, 0)));
    let steps = style::color(&doc, ColorAxis::Text, red).expect("the color builds");
    assert_eq!(
        steps.len(),
        3,
        "two nodes, one color: a walk of the nodes, one of their sections, one of the spans"
    );
    let steps = style::zoom(&doc, style::Zoom::bound(ZoomBound::Max, Some(4.0))).expect("the zoom builds");
    assert_eq!(
        steps.len(),
        2,
        "two windows: node 1's opens below, node 3's keeps 0.25"
    );
    let steps = style::zoom(&doc, style::Zoom::CLEAR).expect("the clear builds");
    assert_eq!(steps.len(), 1, "two equal windows: one walk");
}

/// **A first preview the writer refuses leaves no transaction open**:
/// `frame preview gap=-1` is refused by the gap's bound after its
/// transaction began, and the document is as it was — bytes, history,
/// nothing open — and takes the next edit. A refused later preview, from
/// the console or a keybind's Action, keeps the stage before it.
/// Control: the cancel of the empty transaction is what this holds;
/// without it the color line after the refusal is refused as busy.
#[test]
fn test_a_refused_preview_leaves_nothing_locked_and_keeps_the_stage_before() {
    use crate::application::document::Interaction;
    let mut doc = fixture();
    doc.selection.select_only(node(&doc, 1));
    let entries = doc.doc().history().count();
    assert!(
        run_line(&mut doc, "frame preview gap=-1").is_err(),
        "a negative gap is refused"
    );
    assert_eq!(
        doc.open_interaction(),
        None,
        "the transaction it began is cancelled"
    );
    assert_eq!(bytes(&doc), FIXTURE);
    assert_eq!(doc.doc().history().count(), entries);
    run_line(&mut doc, "color text=#ff0000").expect("the document is not left locked");
    doc.undo();

    run_line(&mut doc, "frame preview gap=2").expect("a preview stages");
    let staged = bytes(&doc);
    assert!(run_line(&mut doc, "frame preview gap=-1").is_err());
    let inset = Action::SetFramePreview {
        target_kind: FramePreviewTarget::Node,
        field: "inset".into(),
        value: "-3".into(),
    };
    assert_eq!(
        run(&inset, &mut doc),
        DispatchOutcome::Unhandled,
        "an Action's refusal too"
    );
    assert_eq!(bytes(&doc), staged, "the stage before them stands");
    assert_eq!(doc.open_interaction(), Some(Interaction::FramePreview));
    run_line(&mut doc, "frame cancel").expect("cancels");
    assert_eq!(bytes(&doc), FIXTURE);
}

/// **A preview of the map's default frame is the same transaction**:
/// `frame preview target=defaults` stages the defaults replaced with the
/// frame field changed, which cancels to the bytes before it with no
/// entry, and `SetFramePreview` with `defaults` commits as one entry
/// that one undo takes back. No selection is needed. Control: while
/// staged the bytes differ, so the cancel's comparison can fail.
#[test]
fn test_a_default_frame_preview_cancels_to_nothing_and_commits_as_one_entry() {
    let mut doc = fixture();
    let entries = doc.doc().history().count();
    run_line(&mut doc, "frame preview target=defaults fit=spread").expect("stages");
    assert!(
        bytes(&doc).contains("\"fit\": \"spread\""),
        "control: the default frame previews"
    );
    run_line(&mut doc, "frame cancel").expect("cancels");
    assert_eq!(bytes(&doc), FIXTURE, "cancelled: byte for byte");
    assert_eq!(doc.doc().history().count(), entries);

    let gap = Action::SetFramePreview {
        target_kind: FramePreviewTarget::Defaults,
        field: "gap".into(),
        value: "3".into(),
    };
    assert_eq!(run(&gap, &mut doc), DispatchOutcome::Handled);
    assert_eq!(
        run(&Action::CommitFramePreview, &mut doc),
        DispatchOutcome::Handled
    );
    assert_eq!(
        bytes(&doc),
        expected(&[(
            "      \"size\": 14.0\n    }\n",
            "      \"size\": 14.0\n    },\n    \"frame\": {\n      \"gap\": 3.0\n    }\n"
        )]),
        "the default frame's gap"
    );
    assert_eq!(doc.doc().history().count(), entries + 1, "committed: one entry");
    doc.undo();
    assert_eq!(bytes(&doc), FIXTURE);
}

/// **A ring added to several frames takes each frame's own last
/// channel**, so a frame saves alike whatever was selected beside it:
/// node 1's rings are on channel 0 and node 2's on 3, and `frame ring
/// add` on both gives node 1's new ring channel 0 (written as nothing)
/// and node 2's channel 3. Control: node 2's new ring does carry its
/// channel, so the comparison sees one.
#[test]
fn test_a_ring_added_to_several_frames_takes_each_frames_channel() {
    let map = r#"{"format": 1, "name": "c", "nodes": [
        {"id": 1, "position": [0.0, 0.0], "frame": {"rings": [{"spans": [{"text": "a"}]}]}},
        {"id": 2, "position": [0.0, 300.0], "frame": {"rings": [{"channel": 3, "spans": [{"text": "b"}]}]}}
    ]}"#;
    let mut doc = MindMapDocument::from_json_str(map, None, DEFAULT_HISTORY_LIMIT).expect("loads");
    select(&mut doc, Select::Nodes(&[1, 2]));
    run_line(&mut doc, "frame ring add text=new").expect("applies");
    let saved = bytes(&doc);
    assert!(
        saved.contains(r#""rings": [{"spans": [{"text": "a"}]}, {"spans": [{"text": "new"}]}]"#),
        "node 1's new ring is on its channel: {saved}"
    );
    assert!(
        saved.contains(
            r#"{"channel": 3, "spans": [{"text": "b"}]}, {"channel": 3, "spans": [{"text": "new"}]}"#
        ),
        "node 2's new ring is on its own: {saved}"
    );
}

/// **A font on a path's spans and a selected span is one document,
/// whichever is selected first**: `font size=20 weight=bold` on a
/// connector with a span and a section's span sets the connector's size
/// and its span's weight, and the selected span's size and weight. A
/// path's spans take no size, a selected span does, so the two are
/// grouped apart. Control: one key for both makes the first one met
/// decide for the other — the size lands on the connector's span, or
/// leaves the selected span.
#[test]
fn test_a_font_on_a_paths_spans_and_a_selected_span_does_not_depend_on_the_order() {
    use baumhard::document::element::DocElement;
    use baumhard::document::values::{FontSize, Weight};
    const MAP: &str = r#"{"format": 1, "name": "t", "nodes": [
        {"id": 1, "position": [0.0, 0.0], "sections": [{"spans": [{"text": "a"}]}]},
        {"id": 2, "parent": 1, "position": [300.0, 0.0], "sections": [{"spans": [{"text": "b"}]}],
         "connector": {"spans": [{"text": "·"}]}}
    ]}"#;
    let style = |doc: &MindMapDocument, span: NodeId| match doc.doc().get(span) {
        Some(DocElement::Span(span)) => (span.style.size, span.style.weight),
        _ => panic!("a span"),
    };
    let mut saved = Vec::new();
    for connector_first in [true, false] {
        let mut doc =
            MindMapDocument::from_json_str(MAP, None, DEFAULT_HISTORY_LIMIT).expect("the map loads");
        let connector = child(&doc, 2, DocKind::Connector, 0);
        let on_path = children_of_kind(doc.doc(), connector, DocKind::Span)
            .next()
            .expect("the connector's span");
        let section = child(&doc, 1, DocKind::Section, 0);
        let selected = children_of_kind(doc.doc(), section, DocKind::Span)
            .next()
            .expect("the section's span");
        doc.selection.set(match connector_first {
            true => vec![connector, selected],
            false => vec![selected, connector],
        });
        run_line(&mut doc, "font size=20 weight=bold").expect("the font applies");
        let order = if connector_first {
            "connector first"
        } else {
            "span first"
        };
        assert_eq!(
            style(&doc, selected),
            (Some(FontSize::Pt(20.0)), Some(Weight::BOLD)),
            "{order}: the selected span takes the size and the weight"
        );
        assert_eq!(
            style(&doc, on_path),
            (None, Some(Weight::BOLD)),
            "{order}: the connector's span takes the weight and no size"
        );
        saved.push(bytes(&doc));
    }
    assert_eq!(saved[0], saved[1], "the same document either way");
}

/// **Both frame preview targets take the same fields**, read by
/// `FrameField::read` whichever the target: every frame field stages on
/// the selected node's frame and on the map's default frame, #291's
/// per-frame `span`, `sides` and `spacing` among them, and `visible`,
/// which is not a frame field, is refused by both. The default frame's
/// `span`, `sides` and `spacing` commit as one entry with the bytes
/// written here. Control: reading the defaults target as `defaults
/// frame.<key>=` took `visible` there and not on a node.
#[test]
fn test_both_frame_preview_targets_take_the_same_fields() {
    use crate::application::fields::frame::FIELD_KEYS;
    let samples = [
        ("start", "top-left"),
        ("direction", "ccw"),
        ("fit", "spread"),
        ("gap", "2"),
        ("inset", "1"),
        ("span", "natural"),
        ("sides", "✦"),
        ("spacing", "2"),
    ];
    assert_eq!(samples.map(|(key, _)| key), FIELD_KEYS, "a sample of every field");
    let preview = |target_kind, field: &str, value: &str| Action::SetFramePreview {
        target_kind,
        field: field.into(),
        value: value.into(),
    };
    let mut doc = fixture();
    doc.selection.select_only(node(&doc, 1));
    for target in [FramePreviewTarget::Node, FramePreviewTarget::Defaults] {
        for (key, value) in samples {
            assert_eq!(
                run(&preview(target, key, value), &mut doc),
                DispatchOutcome::Handled,
                "{target:?} previews {key}={value}"
            );
            assert_eq!(
                run(&Action::CancelFramePreview, &mut doc),
                DispatchOutcome::Handled
            );
        }
        assert_eq!(
            run(&preview(target, "visible", "false"), &mut doc),
            DispatchOutcome::Unhandled,
            "{target:?}: visible is not a frame field"
        );
        assert_eq!(bytes(&doc), FIXTURE, "{target:?}: every preview cancelled");
    }

    let entries = doc.doc().history().count();
    run_line(
        &mut doc,
        "frame preview target=defaults span=natural sides=✦ spacing=2",
    )
    .expect("stages");
    run_line(&mut doc, "frame commit").expect("commits");
    assert_eq!(
        bytes(&doc),
        expected(&[(
            "      \"size\": 14.0\n    }\n",
            "      \"size\": 14.0\n    },\n    \"frame\": {\n      \"span\": \"natural\",\n      \"sides\": \"✦\",\n      \"spacing\": 2.0\n    }\n"
        )]),
        "the default frame's span, sides and spacing"
    );
    assert_eq!(doc.doc().history().count(), entries + 1, "one entry");
    doc.undo();
    assert_eq!(bytes(&doc), FIXTURE);
}

/// **The missing-font notice follows the map through edits, undo and
/// redo** (#329, the review of #390). `font family="Nope Sans"` on a map
/// that names only compiled families raises it, naming the family, and
/// its message says the family is not installed and is drawn in the
/// stand-in; the `SetFontFamily` Action — the keybinds' and IPC's route
/// — raises it with what a typo probably meant; replacing a family
/// clears it from the notice; undoing the replacement brings it back;
/// redoing clears it again. A notice the user dismissed stays dismissed
/// across a change that leaves what is missing as it was. An animated edit
/// that names a missing family, committed by the next animated edit's
/// `begin` (the writer yields it, D28), updates the notice too.
///
/// Controls: `run_edit` not refreshing after its `begin` turns the
/// animated arm red; `undo` not refreshing the notice turns the undo arm red
/// (the notice still without `Nope Sans`); the notice shown whenever it
/// is recomputed, whether or not what is missing changed, turns the
/// dismissed arm red; no notice refresh after `apply` turns the first
/// notice arm red (`None`); the `font` verb dropping the hint from its
/// message turns the first arm red (`font: applied`).
#[test]
fn test_the_missing_font_notice_follows_edits_undo_and_redo() {
    let mut doc = fixture();
    assert_eq!(
        doc.font_notice(),
        None,
        "precondition: the fixture names no installed family"
    );
    doc.selection.select_only(node(&doc, 3));
    let said = run_line(&mut doc, "font family=\"Nope Sans\"").expect("an installed family is taken");
    assert_eq!(
        said,
        "font: applied; \"Nope Sans\" is not installed here, drawn in Inter Variable"
    );
    assert_eq!(
        doc.font_notice(),
        Some("1 font missing, drawn in Inter Variable: \"Nope Sans\"")
    );
    doc.dismiss_status();
    doc.selection.select_only(node(&doc, 1));
    run_line(&mut doc, "font family=\"Nope Sans\"").expect("on a second node");
    assert_eq!(
        doc.font_notice(),
        None,
        "the same family missing on one more node: still dismissed"
    );
    assert_eq!(
        run(&Action::SetFontFamily("public pixel".into()), &mut doc),
        DispatchOutcome::Handled
    );
    let both = "2 fonts missing, drawn in Inter Variable: \"Nope Sans\", \"public pixel\" (did you mean \"Public Pixel\"?)";
    assert_eq!(doc.font_notice(), Some(both), "a new family missing shows again");
    let replace = Action::ReplaceFontFamily {
        family: "Nope Sans".into(),
        with: "Norse".into(),
    };
    assert_eq!(run(&replace, &mut doc), DispatchOutcome::Handled);
    let one = "1 font missing, drawn in Inter Variable: \"public pixel\" (did you mean \"Public Pixel\"?)";
    assert_eq!(doc.font_notice(), Some(one));
    doc.undo();
    assert_eq!(
        doc.font_notice(),
        Some(both),
        "undo brings the replaced family back"
    );
    doc.redo();
    assert_eq!(doc.font_notice(), Some(one), "redo replaces it again");
    let said = run_line(&mut doc, "font family=Galatia").expect("a prefix is a name a map can hold");
    assert!(
        said.ends_with(
            "\"Galatia\" is not installed here, drawn in Inter Variable (did you mean \"Galatia SIL\"?)"
        ),
        "{said}"
    );
    // An animated edit that names a missing family, staged, then committed
    // by the next animated edit's `begin`.
    let animated = |doc: &mut MindMapDocument, ident: u32| {
        use baumhard::document::mutation::{compose, ops::TextOp};
        let at = node(doc, ident);
        let font = baumhard::document::format::font("Animated Gone").expect("a family name");
        let mutation = TextOp::SetFont(Some(font))
            .on(DocKind::Node)
            .expect("a node's text op");
        let steps = compose::set(doc.doc(), DocKind::Node, vec![mutation], &[at]).expect("the steps");
        let animate = baumhard::document::edit::Animate {
            ms: 1_000,
            delay_ms: 0,
            easing: baumhard::document::edit::Easing::Linear,
            snap: baumhard::engine::interpolate::Snap::End,
        };
        doc.run_edit(
            baumhard::document::writer::EditRequest::new(steps, "animated font"),
            Some((
                animate,
                crate::application::document::AnimatedAs {
                    edit: "animated font".into(),
                    anchors: Vec::new(),
                },
            )),
            baumhard::document::writer::ChangeSource::Action,
            0.0,
        )
        .expect("the animated edit is staged");
    };
    animated(&mut doc, 3);
    assert!(
        !doc.font_notice()
            .is_some_and(|notice| notice.contains("Animated Gone")),
        "precondition: staged, not committed"
    );
    animated(&mut doc, 1);
    assert!(
        doc.font_notice()
            .is_some_and(|notice| notice.contains("\"Animated Gone\"")),
        "the edit the next one's begin committed is in the notice: {:?}",
        doc.font_notice()
    );
}

/// A map with a text of several styles on everything that holds one:
/// node 1's two sections, with a ring of a color of its own; node 2's
/// connector, its spans, its cap and its label.
const STYLED: &str = r##"{"format": 1, "name": "t", "defaults": {"section": {"size": 14.0}}, "nodes": [
    {"id": 1, "position": [0.0, 0.0], "min_size": [200.0, 100.0],
     "frame": {"rings": [{"color": "#aa0000", "spans": [{"text": "·", "color": "#00aa00"}, {"text": "-"}]}]},
     "sections": [
        {"spans": [{"text": "Head", "size": 28.0, "color": "#111111", "weight": 700}, {"text": " and a body"}]},
        {"size": 21.0, "color": "#222222", "italic": true, "spans": [{"text": "aside", "font": "LiberationMono"}]}
     ]},
    {"id": 2, "parent": 1, "position": [300.0, 0.0], "min_size": [100.0, 50.0], "sections": [{"spans": [{"text": "b"}]}],
     "connector": {"color": "#333333", "spans": [{"text": "·"}, {"text": "-", "color": "#444444", "size": 24.0}],
        "cap_end": {"color": "#555555", "spans": [{"text": ">", "color": "#666666"}]},
        "label": {"color": "#777777", "spans": [{"text": "yes", "color": "#888888"}]}}}
]}"##;

/// [`STYLED`], loaded.
fn styled() -> MindMapDocument {
    MindMapDocument::from_json_str(STYLED, None, DEFAULT_HISTORY_LIMIT).expect("the map loads")
}

/// The size `id`'s text is drawn at, in points.
fn size_of(doc: &MindMapDocument, id: NodeId) -> f32 {
    use baumhard::document::values::FontSize;
    match baumhard::document::resolve::resolve_text(doc.doc().tree(), id, &mut ()).size {
        FontSize::Pt(size) | FontSize::Rel(size) => size,
    }
}

/// The spans under `id`, in document order.
fn spans(doc: &MindMapDocument, id: NodeId) -> Vec<NodeId> {
    id.descendants(doc.doc().tree().arena())
        .filter(|&id| doc.doc().get(id).map(|e| e.kind()) == Some(DocKind::Span))
        .collect()
}

/// The color each span under `id` is drawn in, as hex.
fn colors(doc: &MindMapDocument, id: NodeId) -> Vec<String> {
    let of = |id| baumhard::document::resolve::resolve_text(doc.doc().tree(), id, &mut ()).color;
    spans(doc, id).into_iter().map(|id| format::hex(of(id))).collect()
}

/// **A color given to an element is what its whole text then has**
/// (#440): a span or a section inside it with a color of its own gives
/// it up, in the one entry, and one undo brings each back — from the
/// `color` line, `path color=`, `frame ring color=`, and `path reset`.
/// The texts beside it keep theirs: a node's ring, a path's cap and its
/// label.
///
/// Controls: without the parts inside, every first list keeps the color
/// it had; every case's list is of several colors before.
#[test]
fn test_a_color_is_the_whole_texts_and_one_undo_brings_every_part_back() {
    let red = "#ff0000".to_string();
    let part = |doc: &MindMapDocument, what: &str| match what {
        "ring" => children_of_kind(doc.doc(), child(doc, 1, DocKind::Frame, 0), DocKind::Ring)
            .next()
            .expect("the ring"),
        "node" => child(doc, 1, DocKind::Section, 0),
        "aside" => child(doc, 1, DocKind::Section, 1),
        "cap" => children_of_kind(doc.doc(), child(doc, 2, DocKind::Connector, 0), DocKind::CapEnd)
            .next()
            .expect("the cap"),
        "label" => children_of_kind(doc.doc(), child(doc, 2, DocKind::Connector, 0), DocKind::Label)
            .next()
            .expect("the label"),
        _ => child(doc, 2, DocKind::Connector, 0),
    };
    let own = |doc: &MindMapDocument, what: &str| {
        let id = part(doc, what);
        let direct: Vec<NodeId> = children_of_kind(doc.doc(), id, DocKind::Span).collect();
        direct
            .into_iter()
            .map(|id| {
                format::hex(baumhard::document::resolve::resolve_text(doc.doc().tree(), id, &mut ()).color)
            })
            .collect::<Vec<_>>()
    };
    let all = ["ring", "node", "aside", "cap", "label", "path"];
    // What is selected, the line, and the texts it colors.
    let cases: [(&str, &str, &[&str]); 9] = [
        ("whole node", "color text=#ff0000", &["node", "aside"]),
        ("aside", "color text=#ff0000", &["aside"]),
        ("whole node", "color ring=#ff0000", &["ring"]),
        ("whole node", "frame ring 0 color=#ff0000", &["ring"]),
        ("whole node", "color border=#ff0000", &[]),
        ("path", "color text=#ff0000", &["path"]),
        ("path", "path color=#ff0000", &["path"]),
        ("label", "color text=#ff0000", &["label"]),
        ("cap", "color text=#ff0000", &["cap"]),
    ];
    for (selected, line, reached) in cases {
        let mut doc = styled();
        let before = bytes(&doc);
        let was: Vec<Vec<String>> = all.iter().map(|what| own(&doc, what)).collect();
        let id = match selected {
            "whole node" => node(&doc, 1),
            other => part(&doc, other),
        };
        doc.selection.select_only(id);
        run_line(&mut doc, line).expect(line);
        for (what, was) in all.iter().zip(&was) {
            let now = own(&doc, what);
            match reached.contains(what) {
                true => assert!(
                    now.iter().all(|c| *c == red),
                    "{selected}, {line}: {what} is {now:?}"
                ),
                false => assert_eq!(&now, was, "{selected}, {line}: {what} is a text of its own"),
            }
        }
        assert_eq!(doc.doc().history().count(), 1, "{line}: one entry");
        assert!(doc.undo().is_some(), "{line}: undone");
        assert_eq!(bytes(&doc), before, "{line}: one undo brings every part back");
    }

    // Cleared, a text follows its theme, its parts included.
    let mut doc = styled();
    let plain = format::hex(
        baumhard::document::resolve::resolve_text(doc.doc().tree(), node(&doc, 1), &mut ()).color,
    );
    let n1 = node(&doc, 1);
    doc.selection.select_only(n1);
    run_line(&mut doc, "color text=reset").expect("clears");
    assert_eq!(own(&doc, "node"), [plain.clone(), plain.clone()]);
    assert_eq!(own(&doc, "aside"), [plain]);
    for line in ["path color=reset", "path reset"] {
        let mut doc = styled();
        let path = part(&doc, "path");
        doc.selection.select_only(path);
        run_line(&mut doc, line).expect(line);
        let drawn = own(&doc, "path");
        assert_eq!(drawn[0], drawn[1], "{line}: the parts are one color");
        assert_ne!(drawn[0], "#333333", "{line}: and not the path's own");
    }
}

/// **What a person has selected decides** (#440, rule 3): with a node
/// and one section of it selected, both take the color; a span selected
/// alone changes and the one beside it does not; and a selected range of
/// a section changes only what is in it. A verb that sets the color on
/// one element by its exact mutation does that and no more (rule 6).
///
/// Control: the last assertion is the rule put into the mutation itself.
#[test]
fn test_only_the_selected_part_of_a_text_is_colored() {
    use baumhard::document::mutation::compose;
    use baumhard::document::mutation::ops::{DocMutation, NodeOp, TextOp};
    use baumhard::document::values::{ColorRef, Rgba};
    let mut doc = styled();
    let section = child(&doc, 1, DocKind::Section, 0);
    let n1 = node(&doc, 1);
    let was = colors(&doc, n1);
    doc.selection.set(vec![n1, section]);
    run_line(&mut doc, "color text=#ff0000").expect("colors");
    assert_eq!(
        colors(&doc, n1)[..3],
        ["#ff0000", "#ff0000", "#ff0000"].map(String::from)
    );
    assert!(doc.undo().is_some());

    let head = spans(&doc, section)[0];
    doc.selection.select_only(head);
    run_line(&mut doc, "color text=#ff0000").expect("colors");
    let now = colors(&doc, n1);
    assert_eq!((now[0].as_str(), &now[1..]), ("#ff0000", &was[1..]));
    assert!(doc.undo().is_some());

    // " and" of "Head and a body".
    doc.selection.select_range(section, 4, 8);
    run_line(&mut doc, "color text=#ff0000").expect("colors");
    let now = colors(&doc, section);
    assert_eq!(now, [was[0].clone(), "#ff0000".to_string(), was[1].clone()]);
    assert!(doc.undo().is_some());

    let red = Some(ColorRef::Rgba(Rgba::opaque(255, 0, 0)));
    let exact = vec![DocMutation::Node(NodeOp::Text(TextOp::SetColor(red)))];
    let steps = compose::set(doc.doc(), DocKind::Node, exact, &[n1]).expect("the mutation builds");
    super::super::super::super::super::fields::apply(
        &mut doc,
        Ok(steps),
        "exact",
        baumhard::document::writer::ChangeSource::Input,
    )
    .expect("applies");
    let now = colors(&doc, n1);
    assert_eq!((&now[0], now[1].as_str(), &now[2]), (&was[0], "#ff0000", &was[2]));
}

/// **A font's face, weight and slant are the whole text's as its color
/// is** (#440), given and cleared.
///
/// Control: before, the heading is bold, the aside slanted and in a face
/// of its own.
#[test]
fn test_a_face_a_weight_and_a_slant_are_the_whole_texts() {
    use baumhard::document::values::Weight;
    let drawn = |doc: &MindMapDocument| {
        let all = [0, 1].map(|nth| spans(doc, child(doc, 1, DocKind::Section, nth)));
        all.concat()
            .into_iter()
            .map(|id| {
                let text = baumhard::document::resolve::resolve_text(doc.doc().tree(), id, &mut ());
                (text.font, text.weight, text.italic)
            })
            .collect::<Vec<_>>()
    };
    let mut doc = styled();
    let was = drawn(&doc);
    assert!(
        was[0].1 == Weight::BOLD && was[2].2 && was[2].0 != was[0].0,
        "control: {was:?}"
    );
    let n1 = node(&doc, 1);
    doc.selection.select_only(n1);
    run_line(&mut doc, "font weight=300 italic=true family=LiberationMono").expect("the font applies");
    let now = drawn(&doc);
    assert!(
        now.iter()
            .all(|text| *text == (was[2].0.clone(), Weight::new(300).expect("a weight"), true)),
        "{now:?}"
    );
    run_line(&mut doc, "font weight=reset italic=reset family=reset").expect("the font clears");
    let now = drawn(&doc);
    assert!(
        now.iter()
            .all(|text| *text == (was[1].0.clone(), was[1].1, false)),
        "{now:?}"
    );
}

/// **A size keeps a text's proportions** (#440, rule 7): the size most
/// of its letters have becomes the size asked for and the others follow
/// by the same factor; asked again it changes nothing; what is selected
/// takes exactly the size; the format's bounds hold; and cleared, every
/// part follows the theme. A path's text does the same, its label not.
///
/// Controls: one size for every part gives 28, 28, 28; the element's own
/// size as the one that counts gives the connector 28, 48.
#[test]
fn test_a_size_keeps_the_proportions_of_a_text() {
    let drawn = |doc: &MindMapDocument, ident| {
        children_of_kind(doc.doc(), node(doc, ident), DocKind::Section)
            .flat_map(|section| spans(doc, section))
            .map(|id| size_of(doc, id))
            .collect::<Vec<_>>()
    };
    // Node 1: "Head" at 28, " and a body" at 14 — 8 letters, the most —
    // and "aside" at 21.
    let mut doc = styled();
    let n1 = node(&doc, 1);
    assert_eq!(drawn(&doc, 1), [28.0, 14.0, 21.0], "control");
    doc.selection.select_only(n1);
    run_line(&mut doc, "font size=28").expect("sizes");
    assert_eq!(drawn(&doc, 1), [56.0, 28.0, 42.0]);
    let once = bytes(&doc);
    run_line(&mut doc, "font size=28").expect("sizes again");
    assert_eq!(bytes(&doc), once, "a second time changes nothing");
    run_line(&mut doc, "font size=4096").expect("the largest size");
    assert_eq!(
        drawn(&doc, 1),
        [4096.0, 4096.0, 4096.0],
        "inside the format's bounds"
    );
    run_line(&mut doc, "font size=reset").expect("clears");
    assert_eq!(drawn(&doc, 1), [14.0, 14.0, 14.0]);

    // The aside selected beside its node is its own text, whichever was
    // selected first.
    for node_first in [true, false] {
        let mut doc = styled();
        let aside = child(&doc, 1, DocKind::Section, 1);
        doc.selection.set(match node_first {
            true => vec![n1, aside],
            false => vec![aside, n1],
        });
        run_line(&mut doc, "font size=28").expect("sizes");
        assert_eq!(drawn(&doc, 1), [56.0, 28.0, 28.0], "node first: {node_first}");
    }

    // A selected range takes exactly the size, its heading too.
    let mut doc = styled();
    let section = child(&doc, 1, DocKind::Section, 0);
    doc.selection.select_range(section, 0, 15);
    run_line(&mut doc, "font size=20").expect("sizes");
    assert_eq!(drawn(&doc, 1), [20.0, 20.0, 21.0]);

    // A path whose first of two letters is at 12 and the second at 24:
    // the first counts at a tie.
    let mut doc = styled();
    let path = child(&doc, 2, DocKind::Connector, 0);
    let label = size_of(&doc, spans(&doc, path)[3]);
    let on_path = |doc: &MindMapDocument| {
        let own: Vec<NodeId> = children_of_kind(doc.doc(), path, DocKind::Span).collect();
        own.into_iter().map(|id| size_of(doc, id)).collect::<Vec<_>>()
    };
    assert_eq!(on_path(&doc), [12.0, 24.0], "control");
    doc.selection.select_only(path);
    run_line(&mut doc, "path size=36").expect("sizes");
    assert_eq!(on_path(&doc), [36.0, 72.0]);
    assert_eq!(
        size_of(&doc, spans(&doc, path)[3]),
        label,
        "the label is a text of its own"
    );
}

/// **Copy, Cut and Paste of a path's color, and the wheel's first color,
/// speak of the whole text** (#440): what is copied, and what the wheel
/// opens on, is the color the text is seen in — its first letter's, not
/// the element's own beneath it — a paste gives it to every part, a cut
/// clears it from every part, and copying a path that was just pasted
/// gives back what was pasted.
///
/// Control: the label's own color is not the one its text is drawn in.
#[test]
fn test_a_copied_color_and_the_wheels_first_are_the_one_seen() {
    use crate::application::fields::{apply, style};
    use baumhard::document::writer::ChangeSource;
    let mut doc = styled();
    let path = child(&doc, 2, DocKind::Connector, 0);
    let label = children_of_kind(doc.doc(), path, DocKind::Label)
        .next()
        .expect("the label");
    let resolved = |doc: &MindMapDocument, id| {
        format::hex(baumhard::document::resolve::resolve_text(doc.doc().tree(), id, &mut ()).color)
    };
    assert_eq!(resolved(&doc, label), "#777777", "control: its own");
    assert_eq!(colors(&doc, label), ["#888888"], "control: what is seen");
    let take = |doc: &MindMapDocument, cut| {
        clipboard::take(doc.doc(), &doc.selection, cut)
            .expect("the steps build")
            .expect("a path has a color")
    };
    doc.selection.select_only(label);
    assert_eq!(take(&doc, false).0.text, "#888888");
    let seen = |doc: &MindMapDocument, axis| {
        format::hex(style::color_seen(doc.doc(), &doc.selection, axis).expect("a color"))
    };
    assert_eq!(seen(&doc, ColorAxis::Text), "#888888");
    let (n1, section) = (node(&doc, 1), child(&doc, 1, DocKind::Section, 0));
    doc.selection.select_only(n1);
    assert_eq!(seen(&doc, ColorAxis::Text), "#111111", "the heading's");
    assert_eq!(seen(&doc, ColorAxis::Ring), "#00aa00", "the ring's first part's");
    doc.selection.select_range(section, 6, 9);
    assert_eq!(
        seen(&doc, ColorAxis::Text),
        colors(&doc, section)[1],
        "the range's first letter's"
    );

    doc.selection.select_only(path);
    let before = bytes(&doc);
    let own = |doc: &MindMapDocument| {
        let own: Vec<NodeId> = children_of_kind(doc.doc(), path, DocKind::Span).collect();
        own.into_iter().map(|id| resolved(doc, id)).collect::<Vec<_>>()
    };
    let steps = clipboard::paste(doc.doc(), &doc.selection, "#ff0000", None);
    apply(
        &mut doc,
        steps.map_err(|e| e.to_string()),
        "Paste",
        ChangeSource::Input,
    )
    .expect("pastes");
    assert_eq!(own(&doc), ["#ff0000", "#ff0000"]);
    assert_eq!(
        take(&doc, false).0.text,
        "#ff0000",
        "what was pasted is what is copied"
    );
    assert!(doc.undo().is_some());
    assert_eq!(bytes(&doc), before, "one undo");
    let steps = take(&doc, true).1;
    apply(&mut doc, Ok(steps), "Cut", ChangeSource::Input).expect("cuts");
    let cleared = own(&doc);
    assert_eq!(cleared[0], cleared[1], "every part is cleared");
    assert_ne!(cleared[0], "#333333");
}
