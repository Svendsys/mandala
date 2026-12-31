// SPDX-License-Identifier: MPL-2.0

//! Console line execution and Ctrl+S save. Split from the dispatcher
//! so the command-runner concern (parse → execute → drain effects)
//! lives independently from the per-keystroke edit logic.

use crate::application::color_picker::ColorPickerState;
use crate::application::console::commands::Command;
use crate::application::console::parser::{parse, Args, ParseResult};
use crate::application::console::{ConsoleEffects, ConsoleSideEffect, ConsoleState, ExecResult, LineOutcome};
use crate::application::document::MindMapDocument;
use crate::application::view::MapView;

use super::super::input_context::InputHandlerContext;
use super::super::DragState;
use super::{push_scrollback_error, push_scrollback_output, push_scrollback_output_with_sample};

/// What one [`execute_console_line`] did.
#[must_use = "a console line's outcome is its only report: print it, log it, or return it"]
pub(in crate::application::app) struct LineRun {
    /// What the verb produced.
    pub(in crate::application::app) outcome: LineOutcome,
    /// Whether anything the window draws may have changed: a synced
    /// change, any side effect (the FPS overlay included), or the
    /// console closing. A caller deciding whether to request a redraw
    /// reads this rather than assuming one.
    pub(in crate::application::app) changed_view: bool,
}

/// The verbs that leave an animated edit running: `clock`, which
/// drives it (a step is how a virtual clock moves it); `help`, `fps`,
/// `mode`, `screenshot` and `record`, which change nothing of the map;
/// `save`, which writes the map as committed, a running edit not yet in
/// it (§9); `edit`, whose `apply` settles in the edit funnel and whose
/// `inspect` reports the animation; and `verb`, whose map verbs run as a
/// trigger runs them — an `edit` or a `theme` step settles as any apply does, and a
/// presentation started settles nothing (`dispatch::families::verbs`).
/// Every other verb settles it.
pub(in crate::application::app) const LEAVE_ANIMATION_RUNNING: [&str; 9] = [
    "clock",
    "help",
    "fps",
    "mode",
    "screenshot",
    "record",
    "save",
    "edit",
    "verb",
];

/// Parse and execute a console line against `ctx`, and return what the
/// verb produced. `None` when no document is loaded, because every verb
/// runs against one. Takes the one `ConsoleSideEffect` the verb
/// returned — an FPS mode, a mode flip, a document replacement, a
/// recording or a clock step — and performs it here, then brings the
/// view up to date with whatever the line changed (`MapView::sync`,
/// which does nothing when the line changed nothing).
///
/// The one entry point for every caller: the console prompt, the
/// file-path Actions, a macro `ConsoleLine` step, and the IPC
/// `act.console` command. Each takes the same `InputHandlerContext`,
/// so a field the drain needs is threaded in one place, not four.
///
/// **Writes nothing to the scrollback.** Rendering the outcome is the
/// caller's decision, because the callers do not agree on where it
/// goes. Only the prompt prints the outcome into the console, through
/// [`print_console_line`]. The others log a failure through
/// [`log_console_line`], and IPC also returns the outcome in its
/// reply. No caller but the prompt touches the scrollback
/// (`format/ipc.md` §act).
///
/// An animated edit still running is settled — fast-forwarded and
/// committed — before the verb runs, so a verb that reads a value to
/// build its change reads the map the edit leaves (D28), unless the
/// verb is one of [`LEAVE_ANIMATION_RUNNING`].
///
/// `#[must_use]` here as well as on [`LineRun`]: the lint does not
/// reach through the `Option` this returns, so without it a bare call
/// that drops the line's only report would compile clean.
#[must_use = "a console line's outcome is its only report: print it, log it, or return it"]
pub(in crate::application::app) fn execute_console_line(
    ctx: &mut InputHandlerContext<'_>,
    line: &str,
) -> Option<LineRun> {
    let doc = ctx.document.as_mut()?;
    if line.trim().is_empty() {
        return Some(LineRun {
            outcome: LineOutcome::Blank,
            changed_view: false,
        });
    }
    let (cmd, args) = match parse(line) {
        ParseResult::Ok { cmd, args } => (cmd, args),
        ParseResult::Empty => {
            return Some(LineRun {
                outcome: LineOutcome::Blank,
                changed_view: false,
            })
        }
        ParseResult::Unknown(head) => {
            return Some(LineRun {
                outcome: LineOutcome::Unknown(head),
                changed_view: false,
            })
        }
    };
    let cmd: &'static Command = cmd;
    // Settle an animated edit first, as `dispatch_compatible` does for
    // an Action, unless the verb leaves it running.
    if !LEAVE_ANIMATION_RUNNING.contains(&cmd.name) {
        doc.finish_animation();
    }
    // A verb reads the map itself, not what a presentation shows on it:
    // the layer is aside while it executes, and back before its side
    // effect is taken — a screenshot, a recording and a clock step show
    // what is drawn (`dispatch::the_map`).
    let (result, side_effect, close_after) = {
        let mut map = doc.suspended();
        let mut effects = ConsoleEffects::new(&mut map);
        let result = (cmd.execute)(&Args::new(&args), &mut effects);
        (result, effects.side_effect.take(), effects.close_console)
    };

    // A recording's report is the line's output, and is taken here: it
    // starts or ends a recording and changes nothing the window draws,
    // so there is no console state to move.
    if let Some(ConsoleSideEffect::Record(line)) = &side_effect {
        let outcome = LineOutcome::Ran(super::record::take(ctx, line));
        return Some(LineRun {
            outcome,
            changed_view: false,
        });
    }

    // So is the clock's. A step runs frames, so it owes the window one
    // showing where it left the app; a read or a switch shows nothing
    // new.
    if let Some(ConsoleSideEffect::Clock(line)) = &side_effect {
        let (result, changed_view) = super::clock::take(ctx, *line);
        return Some(LineRun {
            outcome: LineOutcome::Ran(result),
            changed_view,
        });
    }

    // So is a font rescan's: what it found, and what is still missing.
    // One that changed the faces lays again what they may draw otherwise,
    // so the window owes a frame.
    if let Some(ConsoleSideEffect::RescanFonts) = &side_effect {
        let (result, changed_view) = rescan_fonts(ctx);
        return Some(LineRun {
            outcome: LineOutcome::Ran(result),
            changed_view,
        });
    }

    // So is an edit's: what it lists, describes or ran. One that ran
    // changed the map, which the sync below draws.
    let mut edit_report = None;
    if let Some(ConsoleSideEffect::Edit(line)) = &side_effect {
        edit_report = Some(super::edits::take(ctx, line));
    }
    // And a presentation's: what it started, stopped or lists. What it
    // started shows at once, which the sync below draws.
    if let Some(ConsoleSideEffect::Present(line)) = &side_effect {
        edit_report = Some(super::presentations::take(ctx, line));
    }
    // And a map verb's: what it ran, or the verbs it lists. What it ran
    // shows at once, which the sync below draws.
    if let Some(ConsoleSideEffect::Verb(line)) = &side_effect {
        edit_report = Some(super::verbs::take(ctx, line));
    }
    if let Some(result) = edit_report {
        let synced = match (ctx.document.as_mut(), ctx.view.as_mut()) {
            (Some(doc), Some(view)) => view.sync(doc, ctx.renderer),
            _ => false,
        };
        return Some(LineRun {
            outcome: LineOutcome::Ran(result),
            changed_view: synced,
        });
    }

    // So is the color picker's: it opened, or why it did not — a busy
    // writer (D28), a selection that takes no such color. One that
    // opened closes the console, as on `main`, and its wheel is drawn by
    // the next frame; one refused leaves the console open on the reason.
    if let Some(ConsoleSideEffect::Picker(line)) = &side_effect {
        let result = super::super::color_picker_flow::session::take(ctx, *line);
        let ran = matches!(result, ExecResult::Ok(_));
        if ran && close_after {
            *ctx.console_state = ConsoleState::Closed;
            ctx.renderer.rebuild_console_overlay_buffers(ctx.app_scene, None);
        }
        return Some(LineRun {
            outcome: LineOutcome::Ran(result),
            changed_view: true,
        });
    }

    // So is an editor's: it opened, or why it did not — a busy writer
    // (D28), an owner the editor does not edit. One that opened closes
    // the console; one refused leaves the console open on the reason.
    if let Some(ConsoleSideEffect::OpenEditor(open)) = &side_effect {
        let result = match super::super::dispatch::families::text::open_from_console(ctx, *open) {
            Ok(()) => result,
            Err(why) => ExecResult::err(why),
        };
        if matches!(result, ExecResult::Ok(_)) && close_after {
            *ctx.console_state = ConsoleState::Closed;
            ctx.renderer.rebuild_console_overlay_buffers(ctx.app_scene, None);
        }
        return Some(LineRun {
            outcome: LineOutcome::Ran(result),
            changed_view: true,
        });
    }

    // A screenshot's report is the line's output, so it is taken here,
    // before anything else could run, and replaces the verb's silent
    // `Ok`. It draws through a camera of its own and changes nothing
    // the window draws.
    if let Some(ConsoleSideEffect::Screenshot(screenshot)) = &side_effect {
        let outcome = LineOutcome::Ran(super::screenshot::take(ctx, screenshot));
        return Some(LineRun {
            outcome,
            changed_view: false,
        });
    }

    let had_side_effect = side_effect.is_some();
    if let Some(effect) = side_effect {
        apply_side_effect(ctx, effect);
    }
    // Whatever the line changed — an edit through the writer, nothing
    // at all — the view catches up from the change feed. A swapped
    // document was projected whole as it was installed, so its sync
    // finds nothing to do.
    let synced = match (ctx.document.as_mut(), ctx.view.as_mut()) {
        (Some(doc), Some(view)) => view.sync(doc, ctx.renderer),
        _ => false,
    };
    if close_after {
        *ctx.console_state = ConsoleState::Closed;
        ctx.renderer.rebuild_console_overlay_buffers(ctx.app_scene, None);
    }
    Some(LineRun {
        outcome: LineOutcome::Ran(result),
        changed_view: synced || had_side_effect || close_after,
    })
}

/// Look the host up again and bring the font system to the fonts installed
/// now (`missing_fonts::rescan`): `font rescan`, and the `RescanFonts`
/// Action, which runs as that line. A rescan that added or removed a face
/// reshapes the units it may draw otherwise (`MapView::faces_changed`), in
/// one pass of the view that also delivers any change not yet synced, and
/// an open console, whose transcript holds text of the map's; one that
/// found the fonts as they were changes nothing. Returns the report and
/// whether the view changed.
fn rescan_fonts(ctx: &mut InputHandlerContext<'_>) -> (ExecResult, bool) {
    let Some(doc) = ctx.document.as_mut() else {
        return (ExecResult::err("font rescan: no map is open"), false);
    };
    let rescan = crate::application::missing_fonts::rescan(doc);
    if !rescan.changed.is_empty() {
        match ctx.view.as_mut() {
            Some(view) => {
                view.faces_changed(doc, ctx.renderer, &rescan.changed);
            }
            None => *ctx.view = Some(MapView::load(doc, ctx.renderer)),
        }
        follow_faces(ctx);
    }
    (ExecResult::ok_msg(rescan.report), !rescan.changed.is_empty())
}

/// Lay an open console again where the installed faces changed since its
/// overlay was laid (`Renderer::overlays_follow_faces`): its text can hold
/// any character, so another face may draw it, and one it is laid in may be
/// gone. Both places a line changes the faces from come here, `font rescan`
/// ([`rescan_fonts`]) and a map opened in place of another
/// ([`install_document`]); the third place, the launch, has no console yet,
/// and the browser reads no installed font. The color picker needs none of
/// it: it draws fixed glyphs, each held by a compiled face.
fn follow_faces(ctx: &mut InputHandlerContext<'_>) {
    let Some(doc) = ctx.document.as_ref() else {
        return;
    };
    if matches!(ctx.console_state, ConsoleState::Open { .. }) && !ctx.renderer.overlays_follow_faces() {
        super::rebuild_console_overlay(ctx.console_state, doc, ctx.app_scene, ctx.renderer, ctx.keybinds);
    }
}

/// Perform the side effect a verb asked for. The nine that are a
/// line's whole report (`Record`, `Clock`, `Edit`, `Present`, `Verb`,
/// `Picker`, `OpenEditor`, `Screenshot`, `RescanFonts`) are taken by
/// [`execute_console_line`] before this is reached.
fn apply_side_effect(ctx: &mut InputHandlerContext<'_>, effect: ConsoleSideEffect) {
    match effect {
        ConsoleSideEffect::ReplaceDocument(new_doc) => install_document(ctx, *new_doc),
        // The decree bus clears the overlay buffers when toggled off;
        // the renderer re-shapes them on the next frame when toggled on.
        ConsoleSideEffect::SetFpsDisplay(mode) => ctx.renderer.set_fps_display(mode),
        ConsoleSideEffect::SetInteractionMode(mode) => {
            *ctx.interaction_mode = mode;
            ctx.renderer.set_mode_status_text(None);
        }
        // Per CODE_CONVENTIONS §9 (interactive paths must not panic),
        // log + soft-skip instead of `unreachable!`.
        ConsoleSideEffect::Screenshot(_)
        | ConsoleSideEffect::Picker(_)
        | ConsoleSideEffect::Record(_)
        | ConsoleSideEffect::Clock(_)
        | ConsoleSideEffect::Edit(_)
        | ConsoleSideEffect::Present(_)
        | ConsoleSideEffect::Verb(_)
        | ConsoleSideEffect::OpenEditor(_)
        | ConsoleSideEffect::RescanFonts => {
            log::error!("console: {effect:?} reached the side-effect handler; it is taken before — ignoring");
        }
    }
}

/// Install `new_doc` in place of the open document — `open` and `new`
/// — and project it whole (`MapView::load`).
///
/// Every interaction in flight names elements, a hit or a layer of the
/// document just replaced, so none of it survives the swap: a pending
/// drag, a remembered click, an open picker, the interaction mode.
/// Reachable whenever the swap does not come from the prompt, which
/// the key-stealing modals otherwise guard: an IPC `act.console
/// "open …"`, or a file Action bound to a mouse gesture.
///
/// The window's cursor icon is deliberately left alone: it can still
/// show a button hand from the old document until the pointer next
/// moves, when `event_cursor_moved` recomputes it.
fn install_document(ctx: &mut InputHandlerContext<'_>, new_doc: MindMapDocument) {
    let doc = ctx.document.insert(new_doc);
    // Before the view is projected: a font installed since launch is
    // found by the rescan, and drawn by this projection (#329).
    let missing = crate::application::missing_fonts::on_open(doc, false);
    *ctx.view = Some(MapView::load(doc, ctx.renderer));
    if super::open_missing_font_prompt(ctx.console_state, ctx.console_history, doc, &missing) {
        super::rebuild_console_overlay(ctx.console_state, doc, ctx.app_scene, ctx.renderer, ctx.keybinds);
    }
    follow_faces(ctx);
    if ctx.color_picker_state.is_open() {
        // Its wheel goes with it: nothing else takes down the overlay of a
        // picker closed here.
        *ctx.color_picker_state = ColorPickerState::Closed;
        super::super::color_picker_flow::rebuild_color_picker_overlay(
            ctx.color_picker_state,
            ctx.app_scene,
            ctx.renderer,
        );
    }
    *ctx.drag_state = DragState::None;
    *ctx.last_click = None;
    *ctx.interaction_mode = super::super::InteractionMode::Default;
    ctx.renderer.set_mode_status_text(None);
}

/// Print what [`execute_console_line`] produced to the console
/// prompt that submitted the line: output lines in their pinned
/// faces, a failure in the error color.
///
/// **The scrollback is the prompt's own transcript.** This is its only
/// writer. Every other caller of [`execute_console_line`] reports
/// through [`log_console_line`] instead: a key-bound file Action, a
/// macro step, and the IPC `act.console` / `act.action` /
/// `act.macro` commands. Those callers do not own the console. They
/// can fire while it is open (an IPC command, or a mouse binding),
/// and a line pushed into the scrollback from outside would show
/// output the user never typed for, in an overlay nothing rebuilds
/// until their next keystroke.
pub(in crate::application::app) fn print_console_line(
    outcome: LineOutcome,
    console_state: &mut ConsoleState,
) {
    if let Some(failure) = outcome.failure() {
        push_scrollback_error(console_state, failure);
        return;
    }
    match outcome {
        LineOutcome::Ran(ExecResult::Ok(s)) if !s.is_empty() => push_scrollback_output(console_state, s),
        LineOutcome::Ran(ExecResult::Lines(lines)) => {
            for line in lines {
                push_scrollback_output_with_sample(console_state, line.text, line.sample_face);
            }
        }
        // Blank lines, empty successes, and the failures handled above.
        _ => {}
    }
}

/// Report what [`execute_console_line`] produced for a caller that is
/// not the console prompt (see [`print_console_line`] for why such a
/// caller never writes the scrollback).
///
/// A failure is `warn!`ed, so a bound `open` of a missing file still
/// says why it did nothing (§9). Under `--ipc` the same line is the
/// command's reply warning. Successful output has no reader and is
/// dropped.
pub(in crate::application::app) fn log_console_line(line: &str, outcome: &LineOutcome) {
    if let Some(failure) = outcome.failure() {
        // The line is the user's (or a macro author's) text, the
        // failure echoes the token it rejected, and either may name a
        // file: a release build keeps this record, so both halves are
        // home-collapsed and excerpted — the failure at the wider
        // `FAILURE_WIDTH`, since it carries the diagnosis (§9).
        log::warn!(
            code = crate::application::console::LINE_FAILED_CODE;
            "console: `{}` failed: {}",
            baumhard::util::log::console_line_excerpt(line),
            baumhard::util::log::failure_excerpt(&failure)
        );
    }
}

/// Write the document to its bound `file_path` (`MindMapDocument::save_to`:
/// its `save_json`, written through a temporary file and a rename, then
/// `mark_saved`), and report the outcome to the log. This is the body of
/// `Action::SaveDocument` (`Ctrl+S` by default). When no path is bound
/// it `warn!`s a hint pointing at `save <path>` and leaves the document
/// as it was.
///
/// It reports through the log only, never the console scrollback, for
/// the reason [`print_console_line`] gives: the Action is not the
/// console prompt, and under `--ipc` it can fire while the console is
/// open. The `save` verb typed at the prompt reports through its own
/// `ExecResult`. Each failure carries a code, so a caller collecting
/// diagnostics can tell "nothing is bound" (fixable with a save-as)
/// from a write that failed.
///
/// Returns whether the document was written.
pub(in crate::application::app) fn save_document_to_bound_path(doc: &mut MindMapDocument) -> bool {
    use crate::application::console::{SAVE_FAILED_CODE, SAVE_UNBOUND_CODE};
    let Some(path) = doc.file_path.clone() else {
        log::warn!(code = SAVE_UNBOUND_CODE; "save: no file path bound; use `save <path>` to choose one");
        return false;
    };
    match doc.save_to(&path) {
        Ok(()) => true,
        Err(e) => {
            log::error!(code = SAVE_FAILED_CODE; "save: {}", baumhard::util::log::collapse_home_in(&e));
            false
        }
    }
}

#[cfg(test)]
mod tests {
    /// Every verb that leaves an animated edit running is a verb the
    /// console has, by its own name: a renamed verb cannot silently
    /// start settling. Control: a misspelled entry is not found.
    #[test]
    fn test_every_verb_that_leaves_an_animation_running_is_a_verb() {
        let named = |name: &str| {
            crate::application::console::commands::command_by_name(name).is_some_and(|cmd| cmd.name == name)
        };
        for name in super::LEAVE_ANIMATION_RUNNING {
            assert!(named(name), "`{name}` is a verb");
        }
        assert!(!named("clocks"), "control");
    }

    use super::*;

    /// A failed line run by anything but the prompt is logged under
    /// `LINE_FAILED_CODE`, the code an IPC reply carries it as. A line
    /// that worked logs nothing.
    #[test]
    fn test_log_console_line_warns_a_failure_under_its_code_and_nothing_else() {
        use baumhard::util::log::capture::capture;

        baumhard::util::test_logger::install();
        let ((), captured) =
            capture(|| log_console_line("frobnicate-5d1e", &LineOutcome::Unknown("frobnicate-5d1e".into())));
        assert_eq!(captured.records.len(), 1, "{captured:?}");
        assert_eq!(
            captured.records[0].code.as_deref(),
            Some(crate::application::console::LINE_FAILED_CODE)
        );
        assert!(captured.records[0]
            .message
            .contains("unknown command: frobnicate-5d1e"));

        let ((), captured) = capture(|| {
            log_console_line("help", &LineOutcome::Ran(ExecResult::Ok("fine".into())));
            log_console_line("", &LineOutcome::Blank);
        });
        assert!(
            captured.records.is_empty(),
            "success and blank lines report nothing: {captured:?}"
        );
    }

    /// `SaveDocument`'s three outcomes, each with the code a caller can
    /// branch on: no bound path, a write that fails, and a write that
    /// succeeds and leaves the document clean.
    #[test]
    fn test_save_to_bound_path_reports_each_outcome_under_its_code() {
        use crate::application::console::{SAVE_FAILED_CODE, SAVE_UNBOUND_CODE};
        use baumhard::util::log::capture::capture;

        baumhard::util::test_logger::install();
        let mut doc = MindMapDocument::new_blank(None, 50);
        doc.create_root_for_test();
        let (saved, captured) = capture(|| save_document_to_bound_path(&mut doc));
        assert!(!saved);
        assert_eq!(captured.records[0].code.as_deref(), Some(SAVE_UNBOUND_CODE));

        let dir = baumhard::util::test_temp::TempDir::new("save-codes");
        doc.file_path = Some(
            dir.path()
                .join("missing-dir/m.mandala.json")
                .display()
                .to_string(),
        );
        let (saved, captured) = capture(|| save_document_to_bound_path(&mut doc));
        assert!(!saved, "a parent that does not exist cannot be written into");
        assert_eq!(captured.records[0].code.as_deref(), Some(SAVE_FAILED_CODE));
        assert!(doc.is_dirty(), "a failed save leaves the work unsaved");

        doc.file_path = Some(dir.path().join("m.mandala.json").display().to_string());
        let (saved, captured) = capture(|| save_document_to_bound_path(&mut doc));
        assert!(
            saved && !doc.is_dirty(),
            "a written save leaves the document clean"
        );
        assert!(captured.records.is_empty(), "{captured:?}");
    }
}
