// SPDX-License-Identifier: MPL-2.0

//! CLI-style console for Mandala.
//!
//! Input is tokenized shell-style — whitespace splits, `"quoted
//! strings"` preserve spaces, and `key=value` tokens are first-class.
//! A verb that changes the map hands an `EditRequest` to the document's
//! one writer (`MindMapDocument::apply`); the view brings the canvas up
//! to date from the change feed after the line, whatever the verb did.
//! A verb that opens an editor — `section edit`, `frame ring <i> edit`,
//! `path edit`, `path label edit` — hands the app what to open
//! ([`ConsoleSideEffect::OpenEditor`]), and the console closes on it.
//!
//! Completion is contextual and prefix-matched. The popup recomputes
//! on every keystroke; `↑`/`↓` move the highlight (falling back to
//! command history when the popup is empty), `Tab` accepts the
//! highlighted row, `Esc` dismisses the popup, then the console.

use crate::application::common::FpsDisplayMode;
use crate::application::document::MindMapDocument;

pub mod commands;
pub mod completion;
pub mod parser;
pub mod predicates;
pub mod spec;
pub mod visuals;

#[cfg(test)]
pub(in crate::application::console) mod tests;

// Re-exports kept narrow — only what crosses module boundaries is
// surfaced. The rest stays reachable via the submodule path for
// grep-ability.
#[allow(unused_imports)]
pub use parser::{parse, tokenize, Args, ParseResult};

/// Read-only view of app state for applicability checks, completion,
/// and informational commands (e.g. `help`).
pub struct ConsoleContext<'a> {
    pub document: &'a MindMapDocument,
}

impl<'a> ConsoleContext<'a> {
    /// Convenience constructor — the shape the app event loop uses.
    pub fn from_document(document: &'a MindMapDocument) -> Self {
        Self { document }
    }
}

/// One out-of-band effect a console command can request the
/// dispatcher to perform after the command's `MindMapDocument`
/// mutations land. All variants are mutually exclusive — a
/// single command produces at most one transition / state write.
/// `close_console` lives outside the enum because it's orthogonal
/// (a transition can leave the console open or close it).
pub enum ConsoleSideEffect {
    /// Forward `mode` to `Renderer::set_fps_display`. Set by
    /// `fps on` (Snapshot), `fps debug` (Debug), `fps off` (Off).
    SetFpsDisplay(FpsDisplayMode),
    /// Wholesale document swap. Set by `open` and `new`. The
    /// dispatcher installs the document and projects it whole
    /// (`view::MapView::load`), so nothing of the old one's layers,
    /// selection or overlay outlives the swap.
    ///
    /// **Boxed.** A whole document is by far the largest payload here,
    /// and every effect is returned by value, so the enum would
    /// otherwise be a document wide for all of them.
    ReplaceDocument(Box<MindMapDocument>),
    /// Flip the high-level interaction mode. Mirrors the
    /// `SetFpsDisplay` precedent: a UI-state transition that doesn't
    /// pass through `Action` because the console verb already IS the
    /// user-named effect. Set by `mode default`.
    SetInteractionMode(crate::application::app::InteractionMode),
    /// Take a screenshot. Set by the `screenshot` verb, which only
    /// reads the line; the executor hands it to the screenshot engine
    /// and the engine's report becomes the line's output. Draws
    /// nothing and mutates nothing, so it costs no rebuild.
    Screenshot(commands::screenshot::ScreenshotLine),
    /// Start or stop a frame-sequence recording. Set by the `record`
    /// verb, which only reads the line; the executor hands it to the
    /// recorder and the recorder's report becomes the line's output.
    /// Draws nothing the window shows and mutates nothing, so it costs
    /// no rebuild.
    Record(commands::record::RecordLine),
    /// Read, switch or step the app clock. Set by the `clock` verb,
    /// which only reads the line; the executor hands it to the clock's
    /// switch or its step (`app::heartbeat`) and the report becomes the
    /// line's output. A step runs frames and owes the window one; a
    /// read or a switch changes nothing a frame shows.
    Clock(commands::clock::ClockLine),
    /// List, run, describe or inspect an edit. Set by the `edit` verb,
    /// which only reads the line; the executor runs it against the
    /// app's edit registry and the open map (`app::console_input`), and
    /// its report becomes the line's output.
    Edit(commands::edit::EditLine),
    /// Start, stop or list presentations. Set by the `present` verb,
    /// which only reads the line; the executor runs it against the
    /// app's presentation registry and the open map, on the app clock
    /// (`app::console_input`), and its report becomes the line's output.
    Present(commands::present::PresentLine),
    /// Run or list the map's verbs. Set by the `verb` verb, which only
    /// reads the line; the executor runs it through the verb runner on
    /// the open map, on the app clock (`app::console_input`), and its
    /// report becomes the line's output.
    Verb(commands::verb::VerbLine),
    /// Bring the font system to the fonts installed on the host now. Set
    /// by `font rescan`, which only reads the line; the executor rescans
    /// (`missing_fonts::rescan`), reshapes the units the changed faces may
    /// draw otherwise (`MapView::faces_changed`), and its report becomes
    /// the line's output (#329, #402).
    RescanFonts,
    /// Open the contextual color picker, the standalone palette, or
    /// close the open one. Set by the `color` verb's picker subverbs; the
    /// executor hands it to the picker's session
    /// (`app::color_picker_flow::session`), whose report — a refusal of
    /// a busy writer, a selection that takes no such color — becomes the
    /// line's output.
    Picker(commands::color::PickerLine),
    /// Open a text editor. Set by `section edit`, `frame ring <i> edit`,
    /// `path edit` and `path label edit`; the executor opens it
    /// (`dispatch::families::text`), and a refusal — a busy writer (D28),
    /// an owner the single-line editor does not edit — becomes the line's
    /// output and leaves the console open.
    OpenEditor(EditorOpen),
}

/// What [`ConsoleSideEffect::OpenEditor`] opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorOpen {
    /// The section text editor on this section.
    Section(baumhard::arena::NodeId),
    /// The single-line editor on this owner: a ring, or a path's content.
    Line(baumhard::arena::NodeId),
    /// The single-line editor on the label of this path — inserted when it
    /// has none (ruling K3 on #249).
    Label(baumhard::arena::NodeId),
}

impl std::fmt::Debug for ConsoleSideEffect {
    /// Test-friendly variant tag without recursing into the
    /// (non-Debug) `MindMapDocument` payload. Tests use
    /// `matches!(eff.side_effect, ConsoleSideEffect::X(_))` so
    /// the variant discrimination is what matters.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SetFpsDisplay(m) => f.debug_tuple("SetFpsDisplay").field(m).finish(),
            Self::ReplaceDocument(_) => write!(f, "ReplaceDocument(<doc>)"),
            Self::SetInteractionMode(m) => f.debug_tuple("SetInteractionMode").field(m).finish(),
            Self::Screenshot(line) => f.debug_tuple("Screenshot").field(line).finish(),
            Self::Record(line) => f.debug_tuple("Record").field(line).finish(),
            Self::Clock(line) => f.debug_tuple("Clock").field(line).finish(),
            Self::Edit(line) => f.debug_tuple("Edit").field(line).finish(),
            Self::Present(line) => f.debug_tuple("Present").field(line).finish(),
            Self::Verb(line) => f.debug_tuple("Verb").field(line).finish(),
            Self::RescanFonts => write!(f, "RescanFonts"),
            Self::Picker(line) => f.debug_tuple("Picker").field(line).finish(),
            Self::OpenEditor(open) => f.debug_tuple("OpenEditor").field(open).finish(),
        }
    }
}

/// Mutable handles handed to `execute`. The dispatcher reads
/// [`Self::side_effect`] and [`Self::close_console`] after the
/// command returns; a change to the map goes through
/// [`Self::document_mut`] to the document's writer.
///
/// There is no "did the verb change the map" flag: the change feed is
/// that record. After every line the dispatcher syncs the view, which
/// does nothing when the feed is empty (`view::MapView::sync`), so a
/// verb that only reads — `help`, `fps` — costs no projection, and a
/// verb cannot forget to ask for one.
pub struct ConsoleEffects<'a> {
    document: &'a mut MindMapDocument,
    /// Out-of-band transition / state write the dispatcher should
    /// perform after the command. Mutually exclusive — at most
    /// one effect per command.
    pub side_effect: Option<ConsoleSideEffect>,
    /// Close the console after the command, even on success
    /// (e.g. `quit`, or after a modal handoff that takes the
    /// user out of the console). Orthogonal to `side_effect`.
    pub close_console: bool,
}

impl<'a> ConsoleEffects<'a> {
    pub fn new(document: &'a mut MindMapDocument) -> Self {
        Self {
            document,
            side_effect: None,
            close_console: false,
        }
    }

    /// Read the document.
    pub fn document(&self) -> &MindMapDocument {
        self.document
    }

    /// Take the document exclusively: to apply an edit through its
    /// writer, or to save it.
    pub fn document_mut(&mut self) -> &mut MindMapDocument {
        self.document
    }
}

/// Outcome of a single `execute` call. All variants eventually
/// manifest as a line in the console scrollback; `Err` and `Ok`
/// differ only in the color they render.
#[derive(Debug)]
pub enum ExecResult {
    /// Success with an optional message to append to the scrollback.
    /// Commands that didn't produce notable output return
    /// `Ok(String::new())` — the dispatcher suppresses empty Ok
    /// lines.
    Ok(String),
    /// Failed execution with a diagnostic message.
    Err(String),
    /// Emit multiple output lines. Each line carries an optional
    /// pinned font family — a line that names a face can shape in it,
    /// while help text leaves it `None` and shapes in the console
    /// default.
    Lines(Vec<OutputLine>),
}

/// The diagnostic code a failed console line is logged under when a
/// caller other than the prompt ran it (a file Action, a macro step,
/// an IPC command): `log::warn!(code = LINE_FAILED_CODE; …)`. An IPC
/// reply carries it as a `console_error` warning, matching the
/// `console_error` error code `act.console` answers with, so an agent
/// can branch on a console failure however the line was reached. A code
/// is API there (`format/ipc.md` §Warnings).
pub const LINE_FAILED_CODE: &str = "console_error";

/// The diagnostic code `Action::SaveDocument` logs when no file path
/// is bound, so there is nothing to save to. A save-as fixes it. An IPC
/// reply carries it as a `save_unbound` warning (`format/ipc.md`
/// §Warnings).
pub const SAVE_UNBOUND_CODE: &str = "save_unbound";

/// The diagnostic code `Action::SaveDocument` logs when writing the
/// bound file failed: the disk, the path, permissions. An IPC reply
/// carries it as a `save_failed` warning.
pub const SAVE_FAILED_CODE: &str = "save_failed";

/// What running one console line produced, before anything renders
/// it. The console modal folds it into its scrollback. The IPC
/// `act.console` command returns it to the client. Neither path
/// changes what the verb did.
#[derive(Debug)]
#[must_use = "a console line's outcome is its only report: print it, log it, or return it"]
pub enum LineOutcome {
    /// The line was blank, so nothing ran.
    Blank,
    /// The line's head names no verb. Carries the head token.
    Unknown(String),
    /// A verb ran and returned this.
    Ran(ExecResult),
}

impl LineOutcome {
    /// Whether the line did what it asked: a verb ran and did not
    /// report a failure. A blank line, an unknown verb and a verb
    /// error did not apply.
    pub fn applied(&self) -> bool {
        matches!(self, LineOutcome::Ran(ExecResult::Ok(_) | ExecResult::Lines(_)))
    }

    /// The failure text the console shows for this outcome, or
    /// `None` when the line succeeded or was blank. One spelling,
    /// shared by the scrollback, the log and the IPC reply.
    pub fn failure(&self) -> Option<String> {
        match self {
            LineOutcome::Unknown(head) => Some(format!("unknown command: {head}")),
            LineOutcome::Ran(ExecResult::Err(message)) => Some(message.clone()),
            LineOutcome::Blank | LineOutcome::Ran(ExecResult::Ok(_) | ExecResult::Lines(_)) => None,
        }
    }
}

/// The sample a font row draws in the family it names, after the name:
/// the standard font-picker form, in which the name itself is in the
/// console's face so it always reads, and the sample shows the face.
/// Drawn only where the family's compiled face maps every character of
/// it ([`crate::application::console::commands::font::sample_face`]).
pub const FONT_SAMPLE: &str = "Aa";

/// What separates a row's text from its [`FONT_SAMPLE`], in the
/// console's face.
pub const FONT_SAMPLE_GAP: &str = "  ";

/// One line of multi-line console output, in the console's face.
/// `sample_face` is the family a [`FONT_SAMPLE`] after the text is drawn
/// in, or `None` for no sample — set by `font list`, so each compiled
/// family that can draw it shows what it looks like.
#[derive(Clone, Debug, Default)]
pub struct OutputLine {
    pub text: String,
    pub sample_face: Option<String>,
}

impl OutputLine {
    /// Plain text, console default font.
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            sample_face: None,
        }
    }
}

impl ExecResult {
    pub fn ok_empty() -> Self {
        ExecResult::Ok(String::new())
    }
    pub fn ok_msg(s: impl Into<String>) -> Self {
        ExecResult::Ok(s.into())
    }
    pub fn err(s: impl Into<String>) -> Self {
        ExecResult::Err(s.into())
    }
    /// Convenience for command handlers that emit plain
    /// console-default-font output. Mirrors the pre-collapse
    /// `Lines(Vec<String>)` ergonomics so existing call sites
    /// stay one-liners.
    pub fn lines<I, S>(lines: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        ExecResult::Lines(lines.into_iter().map(OutputLine::plain).collect())
    }
}

/// One rendered line in the scrollback. Colored at render time by
/// variant, and drawn in the console's face. The `Output` variant
/// additionally carries an optional `sample_face` — set by `font list`
/// so a [`FONT_SAMPLE`] after a family's name is drawn in that family.
/// `Input` echoes and `Error` lines carry none.
#[derive(Clone, Debug)]
pub enum ConsoleLine {
    /// Echo of a user-entered command (`> path anchors=top,auto`).
    Input(String),
    /// Normal output line from a command.
    Output {
        text: String,
        /// The family a [`FONT_SAMPLE`] after the text is drawn in,
        /// or `None` for no sample ([`OutputLine::sample_face`]).
        sample_face: Option<String>,
    },
    /// Error output from a failed command.
    Error(String),
}

/// Console UI state. Mirrors the `PaletteState` shape — either
/// `Closed` or `Open { ... }`, with the whole line-editor +
/// scrollback living in the `Open` arm.
#[derive(Clone, Debug)]
pub enum ConsoleState {
    Closed,
    Open {
        /// Current input buffer. Not shell-expanded; that happens at
        /// `parse` time on Enter.
        input: String,
        /// Grapheme-cluster index into `input` where the cursor
        /// sits. Edits go through `baumhard::util::grapheme_chad`
        /// helpers (`insert_str_at_grapheme`, `delete_grapheme_at`,
        /// `count_grapheme_clusters`, `find_byte_index_of_grapheme`)
        /// so ZWJ emoji / flag sequences / combining marks are
        /// treated as single cursor cells — per CODE_CONVENTIONS §1.
        cursor: usize,
        /// Past commands, oldest first. Up/Down scrolls an index into
        /// this vec; appended on every `Enter`.
        history: Vec<String>,
        /// `None` while editing a fresh line; `Some(idx)` after the
        /// user pressed Up — then subsequent Up/Down walks the
        /// history, restoring to a fresh empty line when we scroll
        /// past the newest entry.
        history_idx: Option<usize>,
        /// Rendered scrollback (echoed commands + output). The
        /// renderer shows the trailing N lines.
        scrollback: Vec<ConsoleLine>,
        /// Computed completion candidates. Recomputed on every input
        /// change (and after Tab accepts one) so the popup always
        /// matches the current context; cleared on submit and on Esc.
        completions: Vec<completion::Completion>,
        /// Which completion is highlighted. `None` when there are no
        /// completions; `Some(0)`, the top row, whenever a recompute
        /// finds any.
        completion_idx: Option<usize>,
        /// Scrollback view offset. `0` means "pinned to the bottom"
        /// (the trailing N lines fill the visible window). `N` means
        /// "the visible window's bottom edge sits N lines above the
        /// newest line" — i.e. the user has scrolled up by N. Clamped
        /// at read time against
        /// `scrollback.len().saturating_sub(MAX_CONSOLE_SCROLLBACK_ROWS)`
        /// so growing scrollback can never strand the offset
        /// out-of-range. Reset to `0` on any input change or new
        /// scrollback arrival so the next command shows in view.
        scroll_offset: usize,
        /// Mousewheel-line accumulator. Wheel deltas arrive as fixed
        /// pixel amounts (or per-platform line counts) that are
        /// rarely a clean multiple of one line. We accumulate the
        /// fractional remainder here so a slow scroll with
        /// sub-line-per-tick deltas still moves at all.
        wheel_accum: f32,
    },
}

impl ConsoleState {
    pub fn is_open(&self) -> bool {
        matches!(self, ConsoleState::Open { .. })
    }

    /// Construct a fresh open state seeded with the given history.
    /// The dispatcher in `app.rs` owns `history` across sessions and
    /// passes the persisted list in here on every open.
    pub fn open(history: Vec<String>) -> Self {
        ConsoleState::Open {
            input: String::new(),
            cursor: 0,
            history,
            history_idx: None,
            scrollback: Vec::new(),
            completions: Vec::new(),
            completion_idx: None,
            scroll_offset: 0,
            wheel_accum: 0.0,
        }
    }
}

/// Hard cap for persisted history length. The file is rotated when
/// the on-disk size exceeds `2 * MAX_HISTORY`.
pub const MAX_HISTORY: usize = 500;
