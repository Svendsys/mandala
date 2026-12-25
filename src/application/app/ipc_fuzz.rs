// SPDX-License-Identifier: MPL-2.0

//! The IPC fuzz properties (design D29; TEST_CONVENTIONS §T14): a
//! controller's bytes are an untrusted input, so any bytes read as
//! protocol-2 frames, and run against a loaded document, hold to:
//!
//! - **no panic**, in the frame decoder, the registry, a command or the
//!   events it causes;
//! - **a malformed frame is answered**, with an error reply, and the
//!   frames after it are read: it never ends the session;
//! - **bounded memory per frame**: a refusal is no longer than the frame
//!   it refuses and a fixed allowance;
//! - **bounded time per frame**, which the harness's per-input timeout
//!   checks;
//! - **the event stream keeps its promises**: every event is a class the
//!   registry reserves, `revision` never goes back, and every
//!   `document_changed` lists elements by name.
//!
//! The commands run against [`FuzzApp`]: a real document, loaded from the
//! format's fullest fixture, with no renderer. A console line runs its
//! verb on the document, a verb runs through the verb runner, `Undo` and
//! `Redo` take the history; what needs a window or a GPU answers as it
//! does with none.
//!
//! The fuzz targets (`fuzz/fuzz_targets/ipc_*.rs`) compile this module
//! and are thin wrappers over [`check_frames`] and [`check_dispatch`];
//! `tests` replays the committed seeds and every finding in `./test.sh`.

use baumhard::arena::NodeId;
use baumhard::document::ids::NodeIdent;
use baumhard::gfx_structs::camera::Camera2D;
use serde_json::{json, Value};

use crate::application::capture::plan::CaptureRequest;
use crate::application::capture::record::{RecordDestination, Started, Summary};
use crate::application::capture::{CaptureError, Destination};
use crate::application::clock::{AppClock, ClockMode, ClockRefusal, StepRequest, Stepped};
use crate::application::console::parser::{parse, Args, ParseResult};
use crate::application::console::{ConsoleEffects, ExecResult, LineOutcome};
use crate::application::document::selection::every_node;
use crate::application::document::MindMapDocument;
use crate::application::edits::EditRegistry;
use crate::application::ipc::events::{Class, Observed, Session};
use crate::application::ipc::injected::{Overloaded, Pacing, Sample};
use crate::application::ipc::space::Point;
use crate::application::ipc::{
    decode_line, execute, ActionOutcome, CommandTarget, Decoded, Injected, SceneView, Screenshot, ShellState,
    INBOUND_LINE_CAP,
};
use crate::application::keybinds::Action;
use crate::application::macros::MacroStep;
use crate::application::view::Feed;

use super::dispatch::families::edits::Undrawn;
use super::dispatch::families::verbs::Host;
use super::InteractionMode;

/// The map commands run against: the format's fullest fixture.
const MAP: &str = include_str!("../../../lib/baumhard/src/document/format/fixtures/full.mandala.json");

/// The frames of one input that are read.
const MAX_FRAMES: usize = 32;

/// How much longer than its frame a refusal may be: the fixed text, the
/// id's cap and, for an unknown command, the closest name.
const REPLY_ALLOWANCE: usize = 4096;

/// Read `bytes` as the lines of a connection and decode each.
///
/// Cost: one JSON parse per line.
pub(crate) fn check_frames(bytes: &[u8]) -> Result<(), String> {
    for (index, line) in bytes.split(|&b| b == b'\n').take(MAX_FRAMES).enumerate() {
        match decode_line(line, index as u64, 1) {
            Decoded::Blank => {}
            Decoded::Request(request) => {
                if request.id.to_string().len() > line.len() + REPLY_ALLOWANCE {
                    return Err(format!("frame {index}: the id outgrew the frame"));
                }
            }
            Decoded::Rejected(reply) => check_refusal(&reply_value(&reply)?, line.len())
                .map_err(|why| format!("frame {index}: {why}"))?,
        }
    }
    Ok(())
}

fn reply_value(reply: &impl serde::Serialize) -> Result<Value, String> {
    serde_json::to_value(reply).map_err(|error| format!("a reply does not serialize: {error}"))
}

fn check_refusal(reply: &Value, frame: usize) -> Result<(), String> {
    if reply["ok"] != json!(false) || !reply["error"]["code"].is_string() {
        return Err(format!("not an error reply: {reply}"));
    }
    // A parser's message may quote a byte of the frame escaped.
    let length = reply.to_string().len();
    if length > 6 * frame.min(INBOUND_LINE_CAP) + REPLY_ALLOWANCE {
        return Err(format!("a refusal of {length} bytes for a frame of {frame}"));
    }
    Ok(())
}

/// Run the frames of `bytes` against a loaded document, the session
/// subscribed to every class — verbose when the input's first byte is
/// odd.
pub(crate) fn check_dispatch(bytes: &[u8]) -> Result<(), String> {
    let mut app = FuzzApp::new()?;
    let mut session = Session::default();
    session.subscribe(
        Class::ALL.into_iter().collect(),
        bytes.first().is_some_and(|b| b % 2 == 1),
    );
    session.baseline(&app.now());
    let mut revision = 0;
    for (index, line) in bytes.split(|&b| b == b'\n').take(MAX_FRAMES).enumerate() {
        let request = match decode_line(line, index as u64, 1) {
            Decoded::Blank => continue,
            Decoded::Rejected(reply) => {
                check_refusal(&reply_value(&reply)?, line.len())
                    .map_err(|why| format!("frame {index}: {why}"))?;
                continue;
            }
            Decoded::Request(request) => request,
        };
        app.changed = false;
        if let Some(reply) = execute(&request, Some(&mut app), &mut session).reply {
            let reply = reply_value(&reply)?;
            if !reply["ok"].is_boolean() {
                return Err(format!("frame {index}: a reply with no `ok`: {reply}"));
            }
            if let Some(at) = reply["revision"].as_u64() {
                if at < revision {
                    return Err(format!("frame {index}: `revision` went back to {at}"));
                }
                revision = at;
            }
        }
        while let Some(queued) = session.pop_pending() {
            check_event(&reply_value(&queued.event)?).map_err(|why| format!("frame {index}: {why}"))?;
        }
        app.drain();
    }
    Ok(())
}

fn check_event(event: &Value) -> Result<(), String> {
    let name = event["event"].as_str().unwrap_or_default();
    let Some(class) = Class::parse(name) else {
        return Err(format!("an event of no class: {event}"));
    };
    if !event["data"]["revision"].is_u64() {
        return Err(format!("an event with no `revision`: {event}"));
    }
    if class == Class::DocumentChanged {
        let named = event["data"]["touched"]
            .as_array()
            .is_some_and(|touched| touched.iter().all(Value::is_object));
        if !named || !event["data"]["structural"].is_boolean() {
            return Err(format!("a `document_changed` without its names: {event}"));
        }
    }
    Ok(())
}

/// The app a fuzzed command runs against: a document and no window.
struct FuzzApp {
    doc: MindMapDocument,
    feed: Feed,
    camera: Camera2D,
    mode: InteractionMode,
    clock: AppClock,
    edits: EditRegistry,
    changed: bool,
}

impl FuzzApp {
    fn new() -> Result<Self, String> {
        let mut clock = AppClock::default();
        clock.set_mode(ClockMode::Virtual);
        let mut doc = MindMapDocument::from_json_str(MAP, None, 50)?;
        // A selection, so that the console's verbs have something to act
        // on.
        let selected: Vec<NodeId> = every_node(doc.doc()).take(2).collect();
        doc.selection.set(selected);
        Ok(FuzzApp {
            doc,
            feed: Feed::default(),
            camera: Camera2D::new(800, 600),
            mode: InteractionMode::Default,
            clock,
            edits: EditRegistry::bundled(),
            changed: false,
        })
    }

    fn now(&self) -> Observed<'_> {
        Observed {
            document: Some(&self.doc),
            feed: &self.feed,
            camera: &self.camera,
            mode: &self.mode,
        }
    }

    /// What the view does at a sync, and the loop after it.
    fn drain(&mut self) {
        self.feed = Feed::default();
        self.doc.drain_lifecycles(&mut self.feed.lifecycles);
        self.feed.changes = self.doc.take_changes();
    }

    fn host<'a>(doc: &'a mut MindMapDocument, edits: &'a EditRegistry, drawn: &'a mut Undrawn) -> Host<'a> {
        Host { doc, drawn, edits }
    }
}

impl CommandTarget for FuzzApp {
    fn dispatch_action(&mut self, action: Action, _: Option<Point>) -> ActionOutcome {
        let ran = match action {
            Action::Undo => self.doc.undo().is_some(),
            Action::Redo => self.doc.redo().is_some(),
            _ => return ActionOutcome::Unhandled,
        };
        self.changed |= ran;
        ActionOutcome::Handled
    }

    fn run_console_line(&mut self, line: &str) -> Option<LineOutcome> {
        let (command, args) = match parse(line) {
            ParseResult::Ok { cmd, args } => (cmd, args),
            ParseResult::Empty => return Some(LineOutcome::Blank),
            ParseResult::Unknown(head) => return Some(LineOutcome::Unknown(head)),
        };
        self.changed = true;
        let result: ExecResult = {
            let mut map = self.doc.suspended();
            let mut effects = ConsoleEffects::new(&mut map);
            (command.execute)(&Args::new(&args), &mut effects)
        };
        Some(LineOutcome::Ran(result))
    }

    fn has_macro(&self, _: &str) -> bool {
        false
    }

    fn run_macro(&mut self, _: &str, _: &mut dyn FnMut(Observed<'_>)) -> bool {
        false
    }

    fn run_macro_steps(&mut self, steps: &[MacroStep], after_step: &mut dyn FnMut(Observed<'_>)) -> bool {
        for step in steps.iter().take(MAX_FRAMES) {
            match step {
                MacroStep::Action { action } => {
                    self.dispatch_action(action.clone(), None);
                }
                MacroStep::ConsoleLine { line } => {
                    self.run_console_line(line);
                }
                _ => {}
            }
            after_step(self.now());
        }
        true
    }

    fn run_verb(&mut self, verb: &str, node: Option<u32>) -> Result<(), String> {
        let on: Option<NodeId> = match node {
            Some(ident) => Some(
                self.doc
                    .doc()
                    .node_by_ident(NodeIdent(ident))
                    .ok_or_else(|| format!("no node {ident}"))?,
            ),
            None => None,
        };
        self.changed = true;
        let mut drawn = Undrawn;
        let now = self.clock.now_ms();
        Self::host(&mut self.doc, &self.edits, &mut drawn)
            .invoke(verb, on, false, now)
            .map(|_| ())
    }

    fn changed_view(&self) -> bool {
        self.changed
    }

    fn observed(&self) -> Option<Observed<'_>> {
        Some(self.now())
    }

    fn document(&self) -> Option<&MindMapDocument> {
        Some(&self.doc)
    }

    fn shell_state(&self, which: ShellState) -> Value {
        json!({ "state": format!("{which:?}") })
    }

    fn scene(&self) -> Option<SceneView<'_>> {
        None
    }

    fn hit_test(&mut self, _: Point) -> Option<Value> {
        None
    }

    fn surface_point(&self, _: Point) -> (f64, f64) {
        (0.0, 0.0)
    }

    fn inject(&mut self, _: Vec<Sample>, _: Pacing) -> Result<Injected, Overloaded> {
        Err(Overloaded { pending: 0 })
    }

    fn injected_pending(&self) -> usize {
        0
    }

    fn capture(
        &mut self,
        _: &CaptureRequest,
        _: Destination,
        _: bool,
    ) -> Option<Result<Screenshot, CaptureError>> {
        None
    }

    fn record_start(
        &mut self,
        _: &CaptureRequest,
        _: u32,
        _: u32,
        _: RecordDestination,
    ) -> Option<Result<Started, CaptureError>> {
        None
    }

    fn record_stop(&mut self) -> Result<Summary, CaptureError> {
        Err(CaptureError::Internal("nothing is recording".into()))
    }

    fn clock(&self) -> &AppClock {
        &self.clock
    }

    fn set_clock_mode(&mut self, mode: ClockMode) -> Result<bool, ClockRefusal> {
        Ok(self.clock.set_mode(mode))
    }

    fn step_clock(&mut self, _: StepRequest) -> Result<Stepped, ClockRefusal> {
        Err(ClockRefusal::Stepping)
    }
}

#[cfg(test)]
mod tests;
