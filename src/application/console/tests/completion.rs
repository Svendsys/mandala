// SPDX-License-Identifier: MPL-2.0

//! Completion-engine tests — verifies that the completion path emits
//! the expected suggestions for command-name prefixes, kv keys, kv
//! values, and unknown commands.

use super::fixtures::{load_test_doc, select_first_path};
use crate::application::console::completion::complete;
use crate::application::console::ConsoleContext;
use crate::application::document::selection::every_node;

#[test]
fn test_complete_command_name_prefix() {
    let doc = load_test_doc();
    let ctx = ConsoleContext::from_document(&doc);
    let results = complete("he", 2, &ctx);
    assert!(results.iter().any(|c| c.text == "help"));
}

#[test]
fn test_complete_command_name_empty_input() {
    let doc = load_test_doc();
    let ctx = ConsoleContext::from_document(&doc);
    let results = complete("", 0, &ctx);
    assert!(results.iter().any(|c| c.text == "help"));
    // Non-applicable commands (e.g. `path` without a path selected)
    // should be hidden.
    assert!(!results.iter().any(|c| c.text == "path"));
}

#[test]
fn test_complete_path_kv_keys() {
    let mut doc = load_test_doc();
    let _ = select_first_path(&mut doc);
    let ctx = ConsoleContext::from_document(&doc);
    let results = complete("path ", 5, &ctx);
    let names: Vec<&str> = results.iter().map(|c| c.text.as_str()).collect();
    assert!(names.contains(&"content="));
    assert!(names.contains(&"anchors="));
    assert!(names.contains(&"straight"));
}

#[test]
fn test_complete_path_kv_values() {
    let mut doc = load_test_doc();
    let _ = select_first_path(&mut doc);
    let ctx = ConsoleContext::from_document(&doc);
    let results = complete("path visible=", 13, &ctx);
    let names: Vec<&str> = results.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(names, ["true", "false"]);
}

#[test]
fn test_complete_unknown_command_returns_empty_for_args() {
    let doc = load_test_doc();
    let ctx = ConsoleContext::from_document(&doc);
    // "wibble " has a trailing space so cursor is at token 1.
    let results = complete("wibble ", 7, &ctx);
    assert!(results.is_empty());
}

/// `frame ring <i> colors=` completes the last color of its list, after
/// the ones before it, and offers no `reset`, which is none of a list;
/// `color=` offers it.
///
/// Controls (each seen red, then reverted): the rows without the colors
/// before them; the rows of the whole list as one color.
#[test]
fn test_complete_a_list_of_colors() {
    let mut doc = load_test_doc();
    let node = every_node(doc.doc()).next().expect("a node");
    doc.selection.select_only(node);
    let ctx = ConsoleContext::from_document(&doc);
    let texts = |line: &str| -> Vec<String> {
        let rows = complete(line, line.len(), &ctx);
        rows.into_iter().map(|row| row.text).collect()
    };
    let one = texts("frame ring 0 color=palette(");
    assert_eq!(one.len(), 3, "precondition: the palette's fields");
    let after = texts("frame ring 0 colors=#ff0000,palette(");
    let want: Vec<String> = one.iter().map(|row| format!("#ff0000,{row}")).collect();
    assert_eq!(after, want);
    assert!(texts("frame ring 0 color=").contains(&"reset".to_string()));
    assert!(texts("frame ring 0 colors=").iter().all(|row| row != "reset"));
}
