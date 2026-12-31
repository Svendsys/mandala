// SPDX-License-Identifier: MPL-2.0

//! Differential oracle over the whole console grammar.
//!
//! Three views of every verb — what it accepts, what it rejects and
//! with which exact words, and what its completion popup offers —
//! recorded as data so a refactor of the machinery underneath is
//! answerable in one place. The corpus lives in
//! [`super::oracle_corpus`]; the pinned answers in
//! [`super::oracle_expected`]; the comparison is the three tests at
//! the bottom of this file.
//!
//! This exists because the console's grammar was hand-written two
//! to four times per verb (parse, complete, usage, hints) and the
//! copies drifted. The oracle is what makes "the framework changed
//! nothing a user can see" a checkable claim rather than a hope.
//!
//! # What the oracle does not see
//!
//! [`exec_signature`] renders the [`ExecResult`] and nothing else.
//! It drops the [`ConsoleEffects`] the verb filled in — the side
//! effect, the `close_console` flag, the undo entry — and it drops
//! the mutated document, which it then throws away. So a row
//! pinned as `"OK …"` says the verb accepted the line and worded
//! its acknowledgment that way; it does not say a write landed,
//! and the six rows whose verbs answer `ExecResult::ok_empty()`
//! (`color pick|bg|text|border`, `color picker on|off`) pin
//! nothing beyond `"OK "` itself — for those the side effect the
//! signature discards *is* the whole behavior.
//!
//! That is the deliberate scope: accepts / rejects with which
//! words / what the popup offers. It is not a substitute for the
//! per-verb tests that assert against the document, and a green
//! oracle is not evidence that a mutation is correct. Widening the
//! signature to cover effects and document state would make it
//! one, and is the obvious next move on this file.

use crate::application::console::completion::complete;
use crate::application::console::parser::{parse, Args, ParseResult};
use crate::application::console::{ConsoleContext, ConsoleEffects, ExecResult};
use crate::application::document::selection::every_node;
use crate::application::document::tests_common::testament;
use crate::application::document::MindMapDocument;
use crate::application::view::inspect::children_of_kind;
use baumhard::document::element::DocKind;

/// Selection fixtures the corpus runs each line under.
#[derive(Clone, Copy)]
pub enum Sel {
    None,
    Node,
    TwoSectionNode,
    Multi,
    Path,
}

/// The testament map with `sel` selected.
pub fn doc_for(sel: Sel) -> MindMapDocument {
    let mut doc = testament();
    // Unbound, so a bare `save` in the corpus is refused rather than
    // writing over the committed map.
    doc.file_path = None;
    let nodes: Vec<_> = every_node(doc.doc()).collect();
    match sel {
        Sel::None => {}
        Sel::Node => {
            doc.selection.select_only(nodes[0]);
        }
        Sel::TwoSectionNode => {
            let node = *nodes
                .iter()
                .find(|&&n| children_of_kind(doc.doc(), n, DocKind::Section).count() >= 2)
                .expect("the testament map has a node with two sections");
            doc.selection.select_only(node);
        }
        Sel::Multi => {
            doc.selection.set(nodes.iter().copied().take(2));
        }
        Sel::Path => {
            let path = nodes
                .iter()
                .find_map(|&n| children_of_kind(doc.doc(), n, DocKind::Connector).next())
                .expect("the testament map has a connector");
            doc.selection.select_only(path);
        }
    }
    doc
}

/// Run one line and render its outcome as a single stable string.
pub fn exec_signature(line: &str, sel: Sel) -> String {
    let mut doc = doc_for(sel);
    let (cmd, tokens) = match parse(line) {
        ParseResult::Ok { cmd, args } => (cmd, args),
        ParseResult::Empty => return "PARSE-EMPTY".to_string(),
        ParseResult::Unknown(s) => return format!("PARSE-UNKNOWN {s}"),
    };
    let mut eff = ConsoleEffects::new(&mut doc);
    let res = (cmd.execute)(&Args::new(&tokens), &mut eff);
    match res {
        ExecResult::Ok(m) => format!("OK {}", escape(&m)),
        ExecResult::Lines(ls) => format!(
            "LINES {}",
            escape(&ls.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n"))
        ),
        ExecResult::Err(m) => format!("ERR {}", escape(&m)),
    }
}

/// Render the completion popup for `line` (cursor at end) as a
/// single stable string.
pub fn completion_signature(line: &str, sel: Sel) -> String {
    let doc = doc_for(sel);
    let ctx = ConsoleContext::from_document(&doc);
    let out = complete(line, line.len(), &ctx);
    if out.is_empty() {
        return "-".to_string();
    }
    out.iter()
        .map(|c| {
            let mut s = c.text.clone();
            if c.display != c.text {
                s.push_str(&format!("/{}", c.display));
            }
            if let Some(h) = &c.hint {
                s.push_str(&format!(" [{}]", h));
            }
            if let Some(f) = &c.sample_face {
                s.push_str(&format!(" <{}>", f));
            }
            escape(&s)
        })
        .collect::<Vec<_>>()
        .join(" ; ")
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\n', "\\n")
}

/// Every corpus line's outcome still reads exactly the way it was
/// pinned. Positional: expectation N answers corpus line N.
#[test]
fn test_console_oracle_execution_outcomes_are_unchanged() {
    let corpus = super::oracle_corpus::EXEC_CORPUS;
    let expected = super::oracle_expected::EXEC_EXPECTED;
    assert_eq!(
        corpus.len(),
        expected.len(),
        "EXEC_CORPUS and EXEC_EXPECTED must stay the same length"
    );
    for (i, ((sel, line), want)) in corpus.iter().zip(expected).enumerate() {
        assert_eq!(
            &exec_signature(line, *sel),
            want,
            "oracle row {i} drifted for input {line:?}"
        );
    }
}

/// The one outcome that ends in bytes this machine chose still
/// *opens* the way it was pinned — the pinned string is a prefix
/// of the signature rather than the whole of it, and stops where
/// the console stops and `libc::strerror_r` begins. See
/// [`super::oracle_corpus::EXEC_PREFIX_CORPUS`], which also
/// records why the three `border show` rows that used to sit
/// beside it are pinned whole instead: a prefix is the weaker
/// check, so it is spent on the row that needs it and on no
/// other.
#[test]
fn test_console_oracle_locale_bearing_readout_opens_unchanged() {
    let corpus = super::oracle_corpus::EXEC_PREFIX_CORPUS;
    let expected = super::oracle_expected::EXEC_PREFIX_EXPECTED;
    assert_eq!(corpus.len(), expected.len());
    for (i, ((sel, line), want)) in corpus.iter().zip(expected).enumerate() {
        let got = exec_signature(line, *sel);
        assert!(
            got.starts_with(want),
            "oracle prefix row {i} drifted for input {line:?}\n  want prefix: {want}\n  got:         {got}"
        );
    }
}

/// Every corpus line's completion popup still offers exactly the
/// rows, hints and insert texts it was pinned with.
#[test]
fn test_console_oracle_completions_are_unchanged() {
    let corpus = super::oracle_corpus::COMPLETION_CORPUS;
    let expected = super::oracle_expected::COMPLETION_EXPECTED;
    assert_eq!(
        corpus.len(),
        expected.len(),
        "COMPLETION_CORPUS and COMPLETION_EXPECTED must stay the same length"
    );
    for (i, ((sel, line), want)) in corpus.iter().zip(expected).enumerate() {
        assert_eq!(
            &completion_signature(line, *sel),
            want,
            "oracle completion row {i} drifted for input {line:?}"
        );
    }
}

/// The font vocabulary the pinned tables deliberately leave out —
/// it enumerates the faces this process loaded, which on native
/// include the *host's* installed fonts, so a byte-pin would assert
/// something about the machine rather than about the console. Pinned
/// structurally instead.
///
/// Two slots offer it, `font family=<TAB>` and `frame ring <i>
/// font=<TAB>`, from one body
/// ([`crate::application::console::commands::font::font_family_completions`]),
/// and it offers exactly the families a map can name
/// (`format::font`), which is what `family=` accepts: every loaded one,
/// compiled or installed (#329), an installed one hinted `installed`. A
/// second body once lacked the quoting asserted below, so 43 of a host's
/// 77 families tab-accepted into a line the verb refused.
#[test]
fn test_console_oracle_font_vocabularies_track_the_loaded_families() {
    let loaded = baumhard::font::fonts::loaded_families();
    let families: Vec<&str> = loaded
        .iter()
        .map(|family| family.name.as_str())
        .filter(|family| baumhard::document::format::font(family).is_ok())
        .collect();
    assert!(
        !families.is_empty(),
        "the font system must be initialized for this fixture"
    );

    let doc = doc_for(Sel::Node);
    let ctx = ConsoleContext::from_document(&doc);
    for (line, sentinels) in [
        ("font family=", &["reset"][..] as &[&str]),
        ("frame ring 0 font=", &["reset"]),
    ] {
        let all = complete(line, line.len(), &ctx);
        let (extra, rows): (Vec<_>, Vec<_>) = all
            .into_iter()
            .partition(|c| sentinels.contains(&c.display.as_str()));
        assert_eq!(
            extra.iter().map(|c| c.display.as_str()).collect::<Vec<_>>(),
            sentinels,
            "`{line}<TAB>` offers exactly its non-family rows"
        );
        assert_eq!(
            rows.iter().map(|c| c.display.as_str()).collect::<Vec<_>>(),
            families,
            "`{line}<TAB>` offers one row per family a map can name"
        );
        // The sample's face is the fourth channel
        // `completion_signature` renders, and the only one no
        // pinned row exercises — every corpus line whose popup
        // carries a family is a font vocabulary, and those are
        // excluded from the byte-pins for the host-dependence
        // reason above. `is_some()` alone left the channel
        // effectively unchecked: replacing every family tag with
        // one constant sentinel kept all four oracle tests green.
        // The row's sample must be in *its own* family, not merely
        // some family — on a compiled family whose face maps every
        // character of the sample; a face that lacks one, and an
        // installed family, show no sample, never `.notdef` boxes
        // (#329's font-picker form: the name is in the console's
        // face). Control: sampling every row in its family turns the
        // symbol faces' rows red.
        for c in &rows {
            let compiled = loaded.iter().any(|f| {
                f.name == c.display && matches!(f.source, baumhard::font::fonts::FamilySource::Compiled(_))
            });
            let own = compiled
                && baumhard::font::fonts::compiled_family_maps(
                    &c.display,
                    crate::application::console::FONT_SAMPLE,
                );
            assert_eq!(
                c.sample_face.as_deref(),
                own.then_some(c.display.as_str()),
                "each family row of `{line}<TAB>` samples its own face where the face can"
            );
            // Tab-accept has to produce a line the verb accepts.
            // A family whose name carries whitespace is one token
            // only when quoted, so the inserted text quotes it and
            // the displayed label does not.
            let want = if c.display.chars().any(char::is_whitespace) {
                format!("\"{}\"", c.display)
            } else {
                c.display.clone()
            };
            assert_eq!(
                c.text, want,
                "`{line}<TAB>` must insert a parseable token for {:?}",
                c.display
            );
            // An installed family is marked apart from the compiled
            // ones (#329). Control: no hint on any row turns an
            // installed row red, where the host has one.
            let installed = loaded.iter().any(|family| {
                family.name == c.display && family.source == baumhard::font::fonts::FamilySource::Installed
            });
            assert_eq!(
                c.hint.as_deref(),
                installed.then_some("installed"),
                "`{line}<TAB>` marks {:?} by where it comes from",
                c.display
            );
        }
    }
}
