// SPDX-License-Identifier: MPL-2.0

//! Per-command `applicable` predicate tests — verifies that commands
//! hide / show themselves correctly based on the current selection.

use super::fixtures::{load_test_doc, select_first_path};
use crate::application::console::commands::command_by_name;
use crate::application::console::ConsoleContext;

#[test]
fn test_applicability_path_hidden_without_a_path() {
    let doc = load_test_doc();
    let ctx = ConsoleContext::from_document(&doc);
    let cmd = command_by_name("path").unwrap();
    assert!(!(cmd.applicable)(&ctx));
}

#[test]
fn test_applicability_path_visible_with_a_path() {
    let mut doc = load_test_doc();
    let _ = select_first_path(&mut doc);
    let ctx = ConsoleContext::from_document(&doc);
    let cmd = command_by_name("path").unwrap();
    assert!((cmd.applicable)(&ctx));
}

/// `link` links the selected nodes, so a path alone does not admit it,
/// where it does admit `path` (the test above). Control: a node admits
/// `link`.
#[test]
fn test_applicability_link_hidden_with_a_path_alone() {
    let link = command_by_name("link").unwrap();
    let mut doc = load_test_doc();
    let _ = select_first_path(&mut doc);
    assert!(!(link.applicable)(&ConsoleContext::from_document(&doc)));
    let node = crate::application::document::selection::every_node(doc.doc())
        .next()
        .expect("a node");
    doc.selection.select_only(node);
    assert!((link.applicable)(&ConsoleContext::from_document(&doc)), "control");
}

#[test]
fn test_applicability_help_always_true() {
    let doc = load_test_doc();
    let ctx = ConsoleContext::from_document(&doc);
    let cmd = command_by_name("help").unwrap();
    assert!((cmd.applicable)(&ctx));
}
