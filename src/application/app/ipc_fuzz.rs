// SPDX-License-Identifier: MPL-2.0

//! The IPC fuzz properties (design D29; TEST_CONVENTIONS §T14): a
//! controller's bytes are an untrusted input, so any bytes read as
//! protocol-2 frames, and run against a loaded document, hold to:
//!
//! - **no panic**, in the line reader, the frame decoder, the registry, a
//!   command or the events it causes;
//! - **a malformed frame is answered**, with an error reply, and the
//!   frames after it are read: it never ends the session;
//! - **no dropped connection**: the reader that splits a connection into
//!   lines yields every line, an over-long one as such, and reads on;
//! - **bounded memory**: the reader keeps no line past its cap, a refusal
//!   is no longer than the frame it refuses and a fixed allowance, and
//!   the event queue stays within its bounds;
//! - **bounded time per frame**, which the harness's per-input timeout
//!   checks;
//! - **the event stream keeps its promises**: every event is a class the
//!   registry reserves, `revision` never goes back, in the replies or in
//!   the events as they are read, a replaced document included, and
//!   every `document_changed` lists elements by name.
//!
//! The commands run against [`FuzzApp`]: a real document, loaded from the
//! format's fullest fixture, with no renderer. A console line runs its
//! verb on the document and the effect the verb asked for, a verb runs
//! through the verb runner, `Undo` and `Redo` take the history and
//! `clock.step` runs heartbeats on the virtual clock; what needs a window
//! or a GPU answers as it does with none, and no file is touched.
//!
//! The controller of [`check_dispatch`] reads its events at an empty line.
//! A line of spaces is its queue refusing one: the oldest event is taken
//! out, and put back after the next request. The session's queue is held
//! to [`QUEUE`], bounds small enough to be passed.
//!
//! The fuzz targets (`fuzz/fuzz_targets/ipc_*.rs`) compile this module
//! and are thin wrappers over [`check_frames`] and [`check_dispatch`];
//! `tests` replays the committed seeds and every finding in `./test.sh`.

use std::io::BufReader;

use baumhard::arena::NodeId;
use baumhard::document::ids::NodeIdent;
use baumhard::document::writer::ChangeSource;
use baumhard::gfx_structs::camera::Camera2D;
use serde_json::{json, Value};
use web_time::Instant;

use crate::application::capture::plan::CaptureRequest;
use crate::application::capture::record::{RecordDestination, Started, Summary};
use crate::application::capture::{CaptureError, Destination};
use crate::application::clock::{AppClock, ClockMode, ClockRefusal, StepRequest, Stepped};
use crate::application::console::commands::clock::ClockLine;
use crate::application::console::commands::edit::EditLine;
use crate::application::console::commands::present::PresentLine;
use crate::application::console::commands::verb::VerbLine;
use crate::application::console::parser::{parse, Args, ParseResult};
use crate::application::console::{ConsoleEffects, ConsoleSideEffect, ExecResult, LineOutcome};
use crate::application::document::selection::every_node;
use crate::application::document::MindMapDocument;
use crate::application::edits::EditRegistry;
use crate::application::ipc::events::{Bounds, Class, Driver, Observed, Queued, Session, Tally};
use crate::application::ipc::injected::{Overloaded, Pacing, Sample};
use crate::application::ipc::space::Point;
use crate::application::ipc::{
    decode_line, execute, read_capped_line, ActionOutcome, CommandTarget, Decoded, Injected, LineRead,
    SceneView, Screenshot, Settling, ShellState, INBOUND_LINE_CAP,
};
use crate::application::keybinds::Action;
use crate::application::macros::MacroStep;
use crate::application::presentations::PresentationRegistry;
use crate::application::view::Feed;

use super::console_input::exec::LEAVE_ANIMATION_RUNNING;
use super::dispatch::families::edits::{run_edit, Undrawn};
use super::dispatch::families::verbs::Host;
use super::step::{run_step, Beat, Steps};
use super::InteractionMode;

/// The map commands run against: the format's fullest fixture.
const MAP: &str = include_str!("../../../lib/baumhard/src/document/format/fixtures/full.mandala.json");

/// The frames of one input that are read.
const MAX_FRAMES: usize = 32;

/// How much longer than its frame a refusal may be: the fixed text, the
/// id's cap and, for an unknown command, the closest name.
const REPLY_ALLOWANCE: usize = 4096;

/// What [`check_dispatch`]'s session queue holds at most: events, the
/// things they name, their bytes.
const QUEUE: Bounds = Bounds {
    events: 8,
    names: 24,
    bytes: 1536,
};

/// The heartbeats one input's steps run between them, so that a step's
/// size is not the input's run time.
const HEARTBEATS: u64 = 4096;

/// The line cap [`check_frames`] also reads under, to reach the
/// over-long line without a megabyte of input.
const SHORT_LINE_CAP: usize = 64;

/// Read `bytes` as the lines of a connection and decode each.
///
/// Cost: the input read twice and one JSON parse per line.
pub(crate) fn check_frames(bytes: &[u8]) -> Result<(), String> {
    check_lines(bytes, SHORT_LINE_CAP)?;
    check_lines(bytes, INBOUND_LINE_CAP)?;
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

/// Read `bytes` with the connection's line reader under `cap`, through a
/// buffer the input's length picks, and hold what it yields to the input
/// split at its newlines.
fn check_lines(bytes: &[u8], cap: usize) -> Result<(), String> {
    let mut reader = BufReader::with_capacity(1 + bytes.len() % 97, bytes);
    let mut line = Vec::new();
    // A newline at the end closes the last line and opens none.
    let mut expected = bytes.strip_suffix(b"\n").unwrap_or(bytes).split(|&b| b == b'\n');
    if bytes.is_empty() {
        expected.next();
    }
    loop {
        let read = read_capped_line(&mut reader, &mut line, cap).map_err(|error| error.to_string())?;
        let held = match (read, expected.next()) {
            (LineRead::Eof, None) => return Ok(()),
            (LineRead::Line, Some(sent)) => sent.len() <= cap && line == sent,
            (LineRead::Oversized, Some(sent)) => sent.len() > cap && line.is_empty(),
            _ => false,
        };
        if !held {
            return Err(format!("the line reader under {cap} bytes lost its place"));
        }
    }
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

/// What a run of [`check_dispatch`] got to.
#[derive(Debug, Default)]
pub(crate) struct Reached {
    /// What the queue folded, shortened and dropped.
    pub(crate) tally: Tally,
    /// Events taken out and put back.
    pub(crate) put_back: usize,
    /// Heartbeats at which the clock moved something.
    pub(crate) moved: usize,
    /// `clock.wait`s that resolved.
    pub(crate) resumed: usize,
    /// The console effects applied, by name.
    pub(crate) effects: Vec<&'static str>,
}

/// Run the frames of `bytes` against a loaded document, the session
/// subscribed to every class; the input turns `verbose` on with
/// `events.subscribe`.
pub(crate) fn check_dispatch(bytes: &[u8]) -> Result<Reached, String> {
    let mut app = FuzzApp::new()?;
    let mut session = Session::default();
    session.narrow(QUEUE);
    session.subscribe(Class::ALL.into_iter().collect(), false);
    session.baseline(&app.now());
    let mut revision = 0;
    let mut heard = 0;
    let mut held: Option<Queued> = None;
    let mut put_back = 0;
    let mut resumed = 0;
    for (index, line) in bytes.split(|&b| b == b'\n').take(MAX_FRAMES).enumerate() {
        let request = match decode_line(line, index as u64, 1) {
            Decoded::Blank if line.is_empty() => {
                read_events(&mut session, &mut held, &mut heard)
                    .map_err(|why| format!("frame {index}: {why}"))?;
                continue;
            }
            Decoded::Blank => {
                if held.is_none() {
                    held = session.pop_pending();
                }
                continue;
            }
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
        // What the loop asks of a held `clock.wait` after its frame.
        if let Some(reply) = session.resolve_wait(Instant::now(), app.settling()) {
            if !reply_value(&reply)?["ok"].is_boolean() {
                return Err(format!("frame {index}: a wait's reply with no `ok`"));
            }
            resumed += 1;
        }
        // The loop's observation, after which the feed has been seen.
        session.observe(&app.now(), Driver::App);
        app.feed.clear();
        if let Some(queued) = held.take() {
            session.requeue(queued);
            put_back += 1;
        }
        let (held, counted) = (session.waiting(), session.recounted());
        let within = held.events <= QUEUE.events && held.names <= QUEUE.names && held.bytes <= QUEUE.bytes;
        if !within || held != counted {
            return Err(format!(
                "frame {index}: the queue holds {held:?}, counted {counted:?}, and may hold {QUEUE:?}"
            ));
        }
    }
    read_events(&mut session, &mut held, &mut heard)?;
    Ok(Reached {
        tally: session.tally(),
        put_back,
        moved: app.moved,
        resumed,
        effects: app.effects,
    })
}

/// The controller takes every event that waits for it, the one its queue
/// had refused first. `heard` is the `revision` of the last one it read.
fn read_events(session: &mut Session, held: &mut Option<Queued>, heard: &mut u64) -> Result<(), String> {
    if let Some(queued) = held.take() {
        session.requeue(queued);
    }
    while let Some(queued) = session.pop_pending() {
        check_event(&reply_value(&queued.event)?, heard)?;
    }
    Ok(())
}

fn check_event(event: &Value, heard: &mut u64) -> Result<(), String> {
    let name = event["event"].as_str().unwrap_or_default();
    let Some(class) = Class::parse(name) else {
        return Err(format!("an event of no class: {event}"));
    };
    let data = &event["data"];
    let Some(revision) = data["revision"].as_u64() else {
        return Err(format!("an event with no `revision`: {event}"));
    };
    if revision < *heard {
        return Err(format!("an event behind `revision` {heard}: {event}"));
    }
    *heard = revision;
    if class == Class::DocumentChanged {
        let named = match data["truncated"].as_bool() {
            Some(true) => data["touched"].is_null(),
            Some(false) => data["touched"]
                .as_array()
                .is_some_and(|touched| touched.iter().all(Value::is_object)),
            None => false,
        };
        if !named || !data["structural"].is_boolean() {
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
    presentations: PresentationRegistry,
    changed: bool,
    /// Heartbeats left to this input's steps.
    heartbeats: u64,
    moved: usize,
    effects: Vec<&'static str>,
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
            presentations: PresentationRegistry::bundled(),
            changed: false,
            heartbeats: HEARTBEATS,
            moved: 0,
            effects: Vec::new(),
        })
    }

    fn settling(&self) -> Settling {
        Settling {
            continuing: false,
            redraw_owed: false,
            virtual_clock: self.clock.is_virtual(),
            animating: self.doc.animations_moving(),
            looping: false,
        }
    }

    fn now(&self) -> Observed<'_> {
        Observed {
            document: Some(&self.doc),
            feed: &self.feed,
            camera: &self.camera,
            mode: &self.mode,
        }
    }

    /// What the view does at a sync.
    fn drain(&mut self) {
        self.doc.drain_lifecycles(&mut self.feed.lifecycles);
        self.feed.changes.extend(self.doc.take_changes());
    }

    /// Apply what a console line's verb asked for, as the console's
    /// executor does where no window is needed for it.
    fn apply(&mut self, effect: ConsoleSideEffect) -> Result<(), String> {
        let now = self.clock.now_ms();
        let applied = match effect {
            ConsoleSideEffect::Edit(EditLine::Apply { id, nodes }) => {
                let on = self.nodes(&nodes)?;
                let on = (!on.is_empty()).then_some(on.as_slice());
                run_edit(
                    &mut self.doc,
                    &mut Undrawn,
                    &self.edits,
                    &id,
                    on,
                    ChangeSource::Console,
                    now,
                )?;
                "edit"
            }
            ConsoleSideEffect::Present(PresentLine::Start { id, nodes }) => {
                let on = self.nodes_or_selected(&nodes)?;
                let found = self.presentations.find(self.doc.doc(), &id);
                let def = found.map(|(def, _)| def.clone()).ok_or("no such presentation")?;
                self.doc
                    .start_presentation(&def, &on, now)
                    .map_err(|error| error.to_string())?;
                "present"
            }
            ConsoleSideEffect::Present(PresentLine::Stop { id, nodes }) => {
                let on = self.nodes_or_selected(&nodes)?;
                self.doc.stop_presentation(&id, &on, now);
                "stop"
            }
            ConsoleSideEffect::Verb(VerbLine::Run { id, node }) => {
                let on = match node {
                    Some(ident) => self.nodes(&[ident])?.first().copied(),
                    None => None,
                };
                self.invoke(&id, on)?;
                "verb"
            }
            ConsoleSideEffect::ReplaceDocument(doc) => {
                self.doc = *doc;
                self.feed = Feed::default();
                "replace"
            }
            ConsoleSideEffect::SetInteractionMode(mode) => {
                self.mode = mode;
                "mode"
            }
            ConsoleSideEffect::Clock(ClockLine::Mode(mode)) => {
                self.clock.set_mode(mode);
                "clock mode"
            }
            ConsoleSideEffect::Clock(ClockLine::Step(request)) => {
                self.step_clock(request).map_err(|why| format!("{why:?}"))?;
                "clock step"
            }
            // Lines that report and change nothing.
            ConsoleSideEffect::Edit(EditLine::List | EditLine::Help(_) | EditLine::Inspect(_))
            | ConsoleSideEffect::Present(PresentLine::List)
            | ConsoleSideEffect::Verb(VerbLine::List)
            | ConsoleSideEffect::Clock(ClockLine::Status) => "report",
            // Each by name, so that a new effect is decided here and not
            // passed over.
            ConsoleSideEffect::SetFpsDisplay(_)
            | ConsoleSideEffect::Screenshot(_)
            | ConsoleSideEffect::Record(_)
            | ConsoleSideEffect::RescanFonts
            | ConsoleSideEffect::Picker(_)
            | ConsoleSideEffect::OpenEditor(_) => {
                return Err("the fuzzed app has no window".to_string());
            }
        };
        self.effects.push(applied);
        Ok(())
    }

    fn nodes(&self, idents: &[u32]) -> Result<Vec<NodeId>, String> {
        let doc = self.doc.doc();
        idents
            .iter()
            .map(|&ident| {
                doc.node_by_ident(NodeIdent(ident))
                    .ok_or_else(|| format!("no node {ident}"))
            })
            .collect()
    }

    fn nodes_or_selected(&self, idents: &[u32]) -> Result<Vec<NodeId>, String> {
        if idents.is_empty() {
            return Ok(self.doc.selection.iter().collect());
        }
        self.nodes(idents)
    }

    fn invoke(&mut self, verb: &str, on: Option<NodeId>) -> Result<(), String> {
        let now = self.clock.now_ms();
        Host {
            doc: &mut self.doc,
            drawn: &mut Undrawn,
            edits: &self.edits,
        }
        .invoke(verb, on, false, now)
        .map(|_| ())
    }
}

impl Steps for FuzzApp {
    fn now_ms(&self) -> f64 {
        self.clock.now_ms()
    }

    fn next_frame_due(&self) -> Option<f64> {
        None
    }

    fn beat(&mut self, _: Beat, at_ms: f64) {
        self.clock.advance_to(at_ms);
        if super::animation::tick(Some(&mut self.doc), &mut Undrawn, &self.edits, &self.clock) {
            self.moved += 1;
        }
        self.drain();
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
        self.drain();
        ActionOutcome::Handled
    }

    fn run_console_line(&mut self, line: &str) -> Option<LineOutcome> {
        let (command, args) = match parse(line) {
            ParseResult::Ok { cmd, args } => (cmd, args),
            ParseResult::Empty => return Some(LineOutcome::Blank),
            ParseResult::Unknown(head) => return Some(LineOutcome::Unknown(head)),
        };
        // The verbs that read and write files; a `new` that names no
        // path writes none.
        if matches!(command.name, "open" | "save") || (command.name == "new" && !args.is_empty()) {
            return Some(LineOutcome::Ran(ExecResult::err(
                "the fuzzed app touches no file",
            )));
        }
        if !LEAVE_ANIMATION_RUNNING.contains(&command.name) {
            self.doc.finish_animation();
        }
        self.changed = true;
        let (mut result, effect) = {
            let mut map = self.doc.suspended();
            let mut effects = ConsoleEffects::new(&mut map);
            let result = (command.execute)(&Args::new(&args), &mut effects);
            (result, effects.side_effect.take())
        };
        if let Some(effect) = effect {
            if let Err(why) = self.apply(effect) {
                result = ExecResult::err(why);
            }
        }
        self.drain();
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
        let ran = self.invoke(verb, on);
        self.drain();
        ran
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

    fn step_clock(&mut self, request: StepRequest) -> Result<Stepped, ClockRefusal> {
        if !self.clock.is_virtual() {
            return Err(ClockRefusal::Real);
        }
        // The input's budget, spent; a step past it is refused.
        self.heartbeats = self
            .heartbeats
            .checked_sub(request.frames())
            .ok_or(ClockRefusal::Stepping)?;
        let frames_run = run_step(self, request);
        self.changed = true;
        Ok(Stepped {
            now_ms: self.clock.now_ms(),
            frames_run,
        })
    }
}

#[cfg(test)]
mod tests;
