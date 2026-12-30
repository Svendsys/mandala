// SPDX-License-Identifier: MPL-2.0

//! `link <node> [far]` — a link from every selected node to the node
//! with that id, on the one writer (design §5.3, §8). One line is one
//! request, so one undo entry, however many nodes are selected; the
//! links become the selection.
//!
//! A selected node that links there already keeps the link it has, and
//! no node links to itself. With `far` each link is drawn as a far line —
//! a short fading trail and the other node's words at each end —
//! however near the two nodes are, a link already there included.

use baumhard::arena::NodeId;
use baumhard::document::element::DocKind;
use baumhard::document::mutation::compose;

use super::Command;
use crate::application::console::parser::Args;
use crate::application::console::predicates::node_selected;
use crate::application::console::spec::{free, usage, Bare, Form, Grammar, Slot, Vocabulary, Word};
use crate::application::console::{ConsoleEffects, ExecResult};
use crate::application::fields::path::links_to;
use crate::application::fields::{self, node_named};

const FAR: &[Word] = &[Word::new(
    "far",
    "a trail and the other node's words at each end, in place of the line",
)];

pub static GRAMMAR: Grammar = Grammar {
    label: "link",
    subverb_sets: &[],
    key_sets: &[],
    bare: Some(Bare::new(
        "links",
        &[Form::slots(&[
            Slot::req(free("node-id")),
            Slot::opt(Vocabulary::Words(FAR)),
        ])],
    )),
};

pub const COMMAND: Command = Command {
    name: "link",
    aliases: &[],
    summary: "Link the selected nodes to the node with an id, as a line or as a far line",
    applicable: node_selected,
    grammar: &GRAMMAR,
    synonyms: &["cross-link", "connect", "far"],
    execute: execute_link,
};

fn execute_link(args: &Args, eff: &mut ConsoleEffects) -> ExecResult {
    if let Err(refused) = super::descend(&GRAMMAR, args) {
        return refused;
    }
    let Some(word) = args.positional(0) else {
        return ExecResult::err(usage::no_arguments_message(&GRAMMAR));
    };
    let Ok(ident) = word.parse::<u32>() else {
        return ExecResult::err(format!("link: '{word}' is not a node id"));
    };
    let far = match args.positional(1) {
        None => false,
        Some("far") => true,
        Some(other) => return ExecResult::err(format!("link: '{other}' is not `far`")),
    };
    let doc = eff.document();
    let target = match node_named(doc.doc(), ident) {
        Ok(target) => target,
        Err(why) => return ExecResult::err(format!("link: {why}")),
    };
    let sources: Vec<NodeId> = fields::selected(doc, DocKind::Node);
    if sources.is_empty() {
        return ExecResult::err("link: select the nodes to link from");
    }
    let steps = compose::connect(doc.doc(), &sources, target, far).map_err(|e| e.to_string());
    let result = super::edit(eff, steps, "link");
    if matches!(result, ExecResult::Err(_)) {
        return result;
    }
    let links = links_to(eff.document().doc(), &sources, target);
    if !links.is_empty() {
        eff.document_mut().selection.set(links);
    }
    result
}
