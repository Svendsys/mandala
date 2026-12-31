// SPDX-License-Identifier: MPL-2.0

//! The `act` family: the dispatch bridge (`format/ipc.md` §`act`).
//!
//! CODE_CONVENTIONS §2's "reach for the existing seam" made
//! wire-visible. Each command is one existing funnel reached through
//! [`CommandTarget`](crate::application::ipc::CommandTarget):
//! `act.action` is `dispatch_action`, `act.console` is the console's
//! parse → execute → side-effect drain, `act.macro` is the macro
//! dispatcher's gated step loop, and `act.verb` is the runner a node's
//! click takes (`dispatch::families::verbs`). There is no parallel control path,
//! so an IPC-driven change takes the same arms, leaves the same undo
//! entries and passes the same privilege gates as the keystroke,
//! console line or bound macro it stands in for.
//!
//! Every handler validates the whole request before it touches the
//! app. A malformed request is refused without side effects, and the
//! refusal does not depend on whether the app has finished starting.

use serde_json::{json, Value};

use crate::application::console::{ExecResult, LineOutcome};
use crate::application::ipc::envelope::{code, Reply};
use crate::application::ipc::registry::{
    Call, CommandSpec, Family, ParamSpec, ParamType, ResultSpec, Support,
};
use crate::application::ipc::space::{Point, Space};
use crate::application::ipc::ActionOutcome;
use crate::application::keybinds::Action;
use crate::application::macros::MacroStep;

/// An `Action`'s serde form: a string for a unit variant, a
/// `{"Variant": payload}` object for a payload variant.
const ACTION_SHAPE: ParamType = ParamType::OneOf(&[ParamType::String, ParamType::Object]);

/// Why `act.console` is refused on the browser: the console's parse
/// and verbs compile there, but the shell that executes a line
/// (`app::console_input`) is native-only until console parity lands
/// (CONCEPTS §6 "Console"). The other two `act` commands run on both.
pub(super) const CONSOLE_NATIVE_ONLY: &str = "the browser has no console runtime; `act.console` is \
                                              native-only until the console shell reaches the browser \
                                              (CONCEPTS §6 \"Console\"). `act.action`, `act.macro` \
                                              and `act.verb` run on both targets";

pub(super) const FAMILY: Family = Family {
    name: "act",
    commands: &[
        CommandSpec {
            name: "act.action",
            summary: "Dispatch one Action through dispatch_action, exactly as a key binding fires it.",
            params: &[
                ParamSpec::new(
                    "action",
                    ACTION_SHAPE,
                    true,
                    "The Action, in the externally tagged form macro Action steps use: a string for a \
                     unit variant (\"Undo\"), a {\"Variant\": payload} object for a payload variant.",
                ),
                ParamSpec::new(
                    "x",
                    ParamType::Number,
                    false,
                    "Pointer x, in `space`. With `y`, the cursor stands there for this dispatch only and \
                     the dispatch carries what the click hit test finds under it, as a mouse press does.",
                ),
                ParamSpec::new(
                    "y",
                    ParamType::Number,
                    false,
                    "Pointer y, in `space`. Sent with `x`.",
                ),
                ParamSpec::new(
                    "space",
                    ParamType::String,
                    false,
                    "Coordinate space of `x`/`y`: \"canvas\" (default) or \"surface\".",
                ),
            ],
            result: &[
                ResultSpec::new(
                    "outcome",
                    ParamType::String,
                    "\"handled\" or \"unhandled\": the funnel's DispatchOutcome. Unhandled means the \
                     Action did not run.",
                ),
                ResultSpec::new(
                    "reason",
                    ParamType::String,
                    "Why an unhandled Action did not run, when its arm declined for a stated reason \
                     (a FastResizeStart no button holds; a PanCanvas while a drag or pan runs); \
                     null otherwise.",
                ),
            ],
            support: Support::Everywhere,
            run: action,
        },
        CommandSpec {
            name: "act.console",
            summary: "Run one console line through the console's own parse, execute and effect drain, \
                      without opening the console.",
            params: &[ParamSpec::new(
                "line",
                ParamType::String,
                true,
                "The line, as typed at the console prompt.",
            )],
            result: &[ResultSpec::new(
                "output",
                ParamType::Array,
                "The verb's output lines, as strings; empty for a blank line or a silent verb.",
            )],
            support: Support::NativeOnly(CONSOLE_NATIVE_ONLY),
            run: console,
        },
        CommandSpec {
            name: "act.macro",
            summary: "Run a registered macro under its own tier, or an anonymous step list at the User tier.",
            params: &[
                ParamSpec::new(
                    "macro_id",
                    ParamType::String,
                    false,
                    "Run the registered macro with this id. Exactly one of macro_id / steps.",
                ),
                ParamSpec::new(
                    "steps",
                    ParamType::Array,
                    false,
                    "Run these steps, in the on-disk step form ({\"kind\": \"Action\" | \
                     \"Edit\" | \"ConsoleLine\", …}). Exactly one of macro_id / steps.",
                ),
            ],
            result: &[ResultSpec::new(
                "ran",
                ParamType::Boolean,
                "Whether at least one step executed. A privilege-gate abort is a \
                 macro_gate_rejected warning.",
            )],
            support: Support::Everywhere,
            run: run_macro,
        },
        CommandSpec {
            name: "act.verb",
            summary: "Run one of the open map's verbs, on a node or on none, as a trigger runs it.",
            params: &[
                ParamSpec::new(
                    "verb",
                    ParamType::String,
                    true,
                    "The verb's id, as the map's `verbs` list gives it (format/verbs.md).",
                ),
                ParamSpec::new(
                    "node",
                    ParamType::Integer,
                    false,
                    "The id of the node to run it on: its `self`. Required by a verb that acts on \
                     `self`, its children, its descendants or a channel within it.",
                ),
            ],
            result: &[ResultSpec::new(
                "changes_the_map",
                ParamType::Boolean,
                "Whether the verb has an `edit` or a `theme` step, its own or one of a verb it runs: a \
                 change of the map, one history entry per step; a verb without one is a performance.",
            )],
            support: Support::Everywhere,
            run: verb,
        },
    ],
};

fn action(call: &mut Call<'_>) -> Reply {
    let action = match parse_action(call) {
        Ok(action) => action,
        Err(reply) => return reply,
    };
    if let Some(message) = native_only_refusal(&action, cfg!(target_arch = "wasm32")) {
        return call.error(code::UNSUPPORTED, message, Some(json!({ "action": action })));
    }
    let pointer = match parse_pointer(call) {
        Ok(pointer) => pointer,
        Err(reply) => return reply,
    };
    let Some(app) = call.drive() else {
        return call.no_document();
    };
    let outcome = app.dispatch_action(action, pointer);
    call.ok(action_reply(outcome))
}

/// The `act.action` reply for what the funnel reported: `outcome`, and
/// the `reason` a refusing arm gave, `null` otherwise (#194).
fn action_reply(outcome: ActionOutcome) -> Value {
    match outcome {
        ActionOutcome::Handled => json!({ "outcome": "handled", "reason": null }),
        ActionOutcome::Unhandled => json!({ "outcome": "unhandled", "reason": null }),
        ActionOutcome::Refused(reason) => json!({ "outcome": "unhandled", "reason": reason }),
    }
}

/// Why `action` is refused on the browser, if it is: an `Action` whose
/// body is `NativeOnly` (`keybinds::WasmCompatibility`) has nothing
/// to run there — the cross-platform dispatcher would answer
/// `unhandled`, which is also what "nothing to do" says, so the
/// honest answer is the refusal `describe`'s `supported` promises
/// for a whole command, here for the one action. Pure in `browser`
/// so the native test suite checks both targets' answers.
fn native_only_refusal(action: &Action, browser: bool) -> Option<String> {
    use crate::application::keybinds::WasmCompatibility;
    (browser && action.wasm_compatibility() == WasmCompatibility::NativeOnly).then(|| {
        format!(
            "{action:?} is native-only: its body needs a system the browser does not have yet \
             (`WasmCompatibility::NativeOnly`, work_plans/WASM_CONVERGENCE.md). On the browser, \
             `act.action` runs only the `Compatible` actions; a keystroke, a gesture or a macro step \
             there runs any action's cross-platform half, and a native-only half answers unhandled"
        )
    })
}

/// The `action` parameter as an [`Action`]. Deserialization is serde's,
/// the same as for a macro step's `action`, so an unknown variant or a
/// mistyped payload is refused naming what serde expected.
fn parse_action(call: &Call<'_>) -> Result<Action, Reply> {
    let raw = call
        .param("action")
        .ok_or_else(|| call.invalid_params("action", "missing `action`"))?;
    serde_json::from_value(raw.clone()).map_err(|e| {
        call.invalid_params(
            "action",
            format!(
                "not an Action: {e}. Unit variants are strings (\"ZoomIn\"); payload variants are \
                 {{\"Variant\": payload}} objects"
            ),
        )
    })
}

/// The optional synthetic pointer: `x` and `y` together, in `space`
/// (default `canvas`).
pub(super) fn parse_pointer(call: &Call<'_>) -> Result<Option<Point>, Reply> {
    parse_point(call, ("x", "y"), Space::Canvas)
}

/// A position sent as the parameter pair `names`, qualified by the
/// `space` parameter, or `default` without one. `None` when neither
/// half was sent; half a pair, a `space` with no pair, an unknown
/// space word and a coordinate past `f32`'s range are each
/// `invalid_params`, naming the offender.
pub(super) fn parse_point(
    call: &Call<'_>,
    names: (&str, &str),
    default: Space,
) -> Result<Option<Point>, Reply> {
    let (x_name, y_name) = names;
    let coordinate = |name: &str| call.param(name).and_then(Value::as_f64);
    let space = call.str_param("space");
    let (x, y) = match (coordinate(x_name), coordinate(y_name)) {
        (Some(x), Some(y)) => (x, y),
        (None, None) if space.is_some() => {
            return Err(call.invalid_params(
                "space",
                format!("`space` qualifies a pointer position; send it with `{x_name}` and `{y_name}`"),
            ))
        }
        (None, None) => return Ok(None),
        (Some(_), None) => {
            return Err(call.invalid_params(y_name, format!("`{x_name}` and `{y_name}` are sent together")))
        }
        (None, Some(_)) => {
            return Err(call.invalid_params(x_name, format!("`{x_name}` and `{y_name}` are sent together")))
        }
    };
    let space = match space {
        None => default,
        Some(word) => Space::parse(word)
            .ok_or_else(|| call.invalid_params("space", format!("`space` must be {}", Space::WORDS)))?,
    };
    // Positions are f32 everywhere downstream; a coordinate past
    // f32's range would arrive as infinity and poison the camera math.
    let (x, y) = (x as f32, y as f32);
    for (name, value) in [(x_name, x), (y_name, y)] {
        if !value.is_finite() {
            return Err(call.invalid_params(name, format!("`{name}` is out of range for a position")));
        }
    }
    Ok(Some(Point { x, y, space }))
}

fn console(call: &mut Call<'_>) -> Reply {
    let Some(line) = call.str_param("line") else {
        return call.invalid_params("line", "missing `line`");
    };
    let Some(app) = call.drive() else {
        return call.no_document();
    };
    let Some(outcome) = app.run_console_line(line) else {
        return call.no_document();
    };
    match console_output(outcome) {
        Ok(output) => call.ok(json!({ "output": output })),
        Err(message) => call.error(code::CONSOLE_ERROR, message, None),
    }
}

/// A console line's outcome as `act.console` reports it: the output
/// lines, or the console's own failure text. A blank line succeeds
/// with no output, as it does at the prompt.
fn console_output(outcome: LineOutcome) -> Result<Vec<String>, String> {
    if let Some(failure) = outcome.failure() {
        return Err(failure);
    }
    Ok(match outcome {
        LineOutcome::Ran(ExecResult::Ok(text)) => text.lines().map(str::to_owned).collect(),
        LineOutcome::Ran(ExecResult::Lines(lines)) => lines.into_iter().map(|line| line.text).collect(),
        LineOutcome::Blank | LineOutcome::Unknown(_) | LineOutcome::Ran(ExecResult::Err(_)) => Vec::new(),
    })
}

fn run_macro(call: &mut Call<'_>) -> Reply {
    enum Run {
        Registered(String),
        Steps(Vec<MacroStep>),
    }
    let run = match (call.str_param("macro_id"), call.param("steps")) {
        (Some(_), Some(_)) => {
            return call.invalid_params("steps", "send exactly one of `macro_id` / `steps`, not both")
        }
        (None, None) => return call.invalid_params("macro_id", "send one of `macro_id` / `steps`"),
        (Some(id), None) => Run::Registered(id.to_owned()),
        (None, Some(steps)) => match serde_json::from_value::<Vec<MacroStep>>(steps.clone()) {
            Ok(steps) => Run::Steps(steps),
            Err(e) => {
                return call.invalid_params(
                    "steps",
                    format!(
                        "not a step list: {e}. Each step is {{\"kind\": \"Action\", \"action\": …}}, \
                         {{\"kind\": \"Edit\", \"id\": …}} or {{\"kind\": \"ConsoleLine\", \"line\": …}} \
                         (format/macros.md)"
                    ),
                )
            }
        },
    };
    let ran = match run {
        Run::Registered(id) => {
            match call.observe() {
                None => return call.no_document(),
                Some(app) if !app.has_macro(&id) => {
                    return call.error(
                        code::NOT_FOUND,
                        format!("no macro '{id}' is registered in any tier"),
                        None,
                    )
                }
                Some(_) => {}
            }
            let Some((app, session)) = call.drive_with_session() else {
                return call.no_document();
            };
            app.run_macro(&id, &mut |now| session.observe_step(&now))
        }
        Run::Steps(steps) => {
            let Some((app, session)) = call.drive_with_session() else {
                return call.no_document();
            };
            app.run_macro_steps(&steps, &mut |now| session.observe_step(&now))
        }
    };
    call.ok(json!({ "ran": ran }))
}

/// `act.verb`: the map verb `verb` on the node `node`, or on none,
/// through the runner every trigger takes. Refused before anything runs:
/// a missing or mistyped parameter (`invalid_params`), a verb or a node
/// the open map does not have (`not_found`), and a verb that acts on the
/// node it is run on, sent with no `node` (`invalid_params`, naming
/// `node`).
fn verb(call: &mut Call<'_>) -> Reply {
    let Some(id) = call.str_param("verb").map(str::to_owned) else {
        return call.invalid_params("verb", "missing `verb`");
    };
    let node = match call.param("node") {
        None => None,
        Some(value) => match value.as_u64().and_then(|n| u32::try_from(n).ok()) {
            Some(node) => Some(node),
            None => return call.invalid_params("node", "`node` is a node id: a whole number from 1"),
        },
    };
    let changes_the_map = {
        let Some(doc) = call.observe().and_then(|app| app.document()) else {
            return call.no_document();
        };
        let doc = doc.doc();
        let definitions = doc.definitions();
        let Some((_, def)) = definitions.verb_by_id(&id) else {
            return call.error(
                code::NOT_FOUND,
                format!("the map defines no verb `{id}`"),
                Some(json!({ "verb": id })),
            );
        };
        if let Some(node) = node {
            if doc
                .node_by_ident(baumhard::document::ids::NodeIdent(node))
                .is_none()
            {
                return call.error(
                    code::NOT_FOUND,
                    format!("no node has the id {node}"),
                    Some(json!({ "node": node })),
                );
            }
        } else if def.needs_self(definitions) {
            return call.invalid_params(
                "node",
                format!("verb `{id}` acts on the node it is run on: send `node`"),
            );
        }
        def.changes_the_map(definitions)
    };
    let Some(app) = call.drive() else {
        return call.no_document();
    };
    match app.run_verb(&id, node) {
        Ok(()) => call.ok(json!({ "changes_the_map": changes_the_map })),
        Err(message) => call.error(code::INTERNAL, message, Some(json!({ "verb": id }))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::console::parser::{parse, Args, ParseResult};
    use crate::application::console::ConsoleEffects;
    use crate::application::document::tests_common::load_test_doc;
    use crate::application::ipc::registry::tests::run_detached;

    /// **`act.action` says why a refused Action did not run** (#194): an
    /// unhandled outcome, with the arm's reason. A `FastResizeStart`
    /// dispatched with a target holds no button, so it is refused, and
    /// this is how an agent learns that rather than only that nothing
    /// happened. The controls: a plain `Unhandled` and a `Handled` carry
    /// `reason: null`, so the field is not filled in for every reply.
    #[test]
    fn test_an_action_reply_carries_the_refusal_reason_and_only_that() {
        assert_eq!(
            action_reply(ActionOutcome::Refused("nothing holds this gesture")),
            json!({ "outcome": "unhandled", "reason": "nothing holds this gesture" })
        );
        assert_eq!(
            action_reply(ActionOutcome::Unhandled),
            json!({ "outcome": "unhandled", "reason": null })
        );
        assert_eq!(
            action_reply(ActionOutcome::Handled),
            json!({ "outcome": "handled", "reason": null })
        );
    }

    /// Every refusal below happens before the app is touched, so it
    /// is the same reply whether or not the app has started; detached
    /// is the strictest place to check that.
    fn refused(frame: &str) -> (String, String) {
        let (reply, repaint) = run_detached(frame);
        assert!(!repaint, "{frame}: a refused request drives nothing");
        assert_eq!(reply["ok"], json!(false), "{frame}");
        (
            reply["error"]["code"].as_str().expect("code").to_owned(),
            reply["error"]["data"]["param"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        )
    }

    /// A native-only action is refused on the browser, naming the
    /// action, and only there: the same action runs on native, and a
    /// `Compatible` one is refused nowhere. The font Actions split as
    /// decided on #329: `RescanFonts` reads the host's installed fonts,
    /// which the browser has none of, so the browser's `act.action
    /// RescanFonts` is refused `unsupported`; `ReplaceFontFamily` edits
    /// the map and runs on both. Control: flipping either one's `wasm`
    /// classification turns its line red.
    #[test]
    fn test_a_native_only_action_is_refused_on_the_browser_only() {
        let refused = native_only_refusal(&Action::OpenConsole, true).expect("OpenConsole is native-only");
        assert!(
            refused.contains("OpenConsole") && refused.contains("native-only"),
            "{refused}"
        );
        assert_eq!(native_only_refusal(&Action::OpenConsole, false), None);
        assert_eq!(native_only_refusal(&Action::ZoomIn, true), None);
        assert_eq!(native_only_refusal(&Action::ZoomIn, false), None);
        assert!(native_only_refusal(&Action::RescanFonts, true).is_some());
        let replace = Action::ReplaceFontFamily {
            family: "Nope Sans".into(),
            with: "Norse".into(),
        };
        assert!(native_only_refusal(&replace, true).is_none());
    }

    /// A malformed `action` payload is a structured `invalid_params`,
    /// never a panic (issue #63's acceptance criterion).
    #[test]
    fn test_a_malformed_action_is_invalid_params_naming_action() {
        for frame in [
            r#"{"id":1,"cmd":"act.action","action":"NoSuchAction"}"#,
            r#"{"id":1,"cmd":"act.action","action":"zoom_in"}"#,
            r#"{"id":1,"cmd":"act.action","action":{"OpenDocument":7}}"#,
            r#"{"id":1,"cmd":"act.action","action":{"ZoomIn":null,"Undo":null}}"#,
            r#"{"id":1,"cmd":"act.action","action":{}}"#,
        ] {
            assert_eq!(
                refused(frame),
                ("invalid_params".into(), "action".into()),
                "{frame}"
            );
        }
    }

    /// Both serde shapes an `Action` has are accepted, unit and payload:
    /// past parsing, a detached run reaches the app check.
    #[test]
    fn test_both_action_shapes_parse() {
        for frame in [
            r#"{"id":1,"cmd":"act.action","action":"ZoomIn"}"#,
            r#"{"id":1,"cmd":"act.action","action":{"OpenDocument":"/tmp/m.mandala.json"}}"#,
            r#"{"id":1,"cmd":"act.action","action":"DoubleClickActivate","x":1,"y":2.5,"space":"surface"}"#,
        ] {
            let (reply, _) = run_detached(frame);
            assert_eq!(reply["error"]["code"], json!("no_document"), "{frame}");
        }
    }

    #[test]
    fn test_a_half_or_mis_spaced_pointer_is_refused_naming_the_offender() {
        for (frame, param) in [
            (r#"{"id":1,"cmd":"act.action","action":"ZoomIn","x":1}"#, "y"),
            (r#"{"id":1,"cmd":"act.action","action":"ZoomIn","y":1}"#, "x"),
            (
                r#"{"id":1,"cmd":"act.action","action":"ZoomIn","space":"canvas"}"#,
                "space",
            ),
            (
                r#"{"id":1,"cmd":"act.action","action":"ZoomIn","x":1,"y":1,"space":"world"}"#,
                "space",
            ),
            (
                r#"{"id":1,"cmd":"act.action","action":"ZoomIn","x":1e300,"y":1}"#,
                "x",
            ),
            (
                r#"{"id":1,"cmd":"act.action","action":"ZoomIn","x":"1","y":1}"#,
                "x",
            ),
        ] {
            assert_eq!(refused(frame), ("invalid_params".into(), param.into()), "{frame}");
        }
    }

    #[test]
    fn test_act_macro_takes_exactly_one_of_macro_id_and_steps() {
        assert_eq!(
            refused(r#"{"id":1,"cmd":"act.macro"}"#),
            ("invalid_params".into(), "macro_id".into())
        );
        assert_eq!(
            refused(r#"{"id":1,"cmd":"act.macro","macro_id":"m","steps":[]}"#),
            ("invalid_params".into(), "steps".into())
        );
        assert_eq!(
            refused(r#"{"id":1,"cmd":"act.macro","id_":"m"}"#),
            ("invalid_params".into(), "id_".into()),
            "a stray parameter is named"
        );
    }

    #[test]
    fn test_a_malformed_step_list_is_invalid_params_naming_steps() {
        for frame in [
            r#"{"id":1,"cmd":"act.macro","steps":[{"kind":"Teleport"}]}"#,
            r#"{"id":1,"cmd":"act.macro","steps":[{"kind":"Action","action":"NoSuchAction"}]}"#,
            r#"{"id":1,"cmd":"act.macro","steps":[{"kind":"ConsoleLine"}]}"#,
            r#"{"id":1,"cmd":"act.macro","steps":["Undo"]}"#,
        ] {
            assert_eq!(
                refused(frame),
                ("invalid_params".into(), "steps".into()),
                "{frame}"
            );
        }
        let (reply, _) = run_detached(
            r#"{"id":1,"cmd":"act.macro","steps":[{"kind":"Action","action":"Undo"},{"kind":"ConsoleLine","line":"help"},{"kind":"Edit","id":"m","target":{"node_id":12}}]}"#,
        );
        assert_eq!(
            reply["error"]["code"],
            json!("no_document"),
            "a well-formed list of every step kind parses"
        );
    }

    /// Run `line` through the console's parse and execute against the
    /// testament fixture, the half of `execute_console_line` that
    /// needs no renderer, and hand back the outcome it would return.
    fn console_outcome(line: &str) -> LineOutcome {
        let mut doc = load_test_doc();
        match parse(line) {
            ParseResult::Empty => LineOutcome::Blank,
            ParseResult::Unknown(head) => LineOutcome::Unknown(head),
            ParseResult::Ok { cmd, args } => {
                let mut effects = ConsoleEffects::new(&mut doc);
                LineOutcome::Ran((cmd.execute)(&Args::new(&args), &mut effects))
            }
        }
    }

    /// `act.console` running a line its verb refuses answers with the
    /// refusal as a `console_error` — the same text the console prints,
    /// the verb naming itself — and the document is left as it was:
    /// `mode node-edit` with nothing selected.
    #[test]
    fn test_act_console_reports_a_verbs_refusal() {
        let mut doc = crate::application::document::tests_common::testament();
        doc.selection.clear();
        let revision = doc.revision();
        let ParseResult::Ok { cmd, args } = parse("mode node-edit") else {
            panic!("`mode node-edit` must parse");
        };
        let mut effects = ConsoleEffects::new(&mut doc);
        let outcome = LineOutcome::Ran((cmd.execute)(&Args::new(&args), &mut effects));
        drop(effects);
        assert!(!outcome.applied(), "a refused line did not apply");
        let message = console_output(outcome).expect_err("the refusal is an error reply");
        assert!(
            message.starts_with("mode node-edit: "),
            "the verb names itself: {message}"
        );
        assert_eq!(doc.revision(), revision);
    }

    /// `act.console`'s result mapping, against real verbs on the
    /// fixture document: output lines for a verb that prints, the
    /// console's own message for an unknown verb and for a verb that
    /// fails, and an empty success for a blank line.
    #[test]
    fn test_console_output_maps_each_outcome_the_way_the_console_shows_it() {
        let help = console_output(console_outcome("help")).expect("help succeeds");
        assert!(help.len() > 1, "help prints a table: {help:?}");
        assert!(
            help.iter().all(|line| !line.contains('\n')),
            "one element per line"
        );

        assert_eq!(
            console_output(console_outcome("frobnicate now")),
            Err("unknown command: frobnicate".to_string())
        );

        let failed = console_output(console_outcome("zoom clear"));
        assert!(
            failed.as_ref().is_err_and(|m| !m.is_empty()),
            "`zoom clear` fails with the verb's message: {failed:?}"
        );

        assert_eq!(console_output(LineOutcome::Blank), Ok(Vec::new()));
        assert!(console_outcome("help").applied());
        for not_applied in ["frobnicate now", "zoom clear", "   "] {
            assert!(
                !console_outcome(not_applied).applied(),
                "`{not_applied}` did not apply, so a file Action or macro step running it is not Handled"
            );
        }
        assert_eq!(
            console_output(LineOutcome::Ran(ExecResult::Ok("a\nb".into()))),
            Ok(vec!["a".to_string(), "b".to_string()]),
            "a multi-line Ok splits into lines"
        );
        assert_eq!(
            console_output(LineOutcome::Ran(ExecResult::Ok(String::new()))),
            Ok(Vec::new()),
            "a silent success has no output lines"
        );
    }
}
