// SPDX-License-Identifier: MPL-2.0

//! What an error says beside its path: the excerpt that names a node,
//! the escaping that keeps text from the file out of the line an error
//! is printed on, the position, and how the three render.

use crate::document::format::context::{
    excerpt, position_at, shown, within, EXCERPT_BYTES, EXCERPT_GRAPHEMES,
};
use crate::document::format::error::Seg;
use crate::document::format::index::parse_extent;
use crate::document::format::presentations::RunOverrideDto;
use crate::document::format::spelling::Named;
use crate::document::format::{
    LoadError, LoadErrorKind, NodeContext, SaveError, SaveErrorKind, TextPosition,
};
use crate::document::tests::format_text::{map_of, map_with, node_of, rejection};

/// The characters an error must never print raw: C0, DEL, C1, the line
/// and paragraph separators, and the bidi controls.
fn is_dangerous(c: char) -> bool {
    c.is_control() || matches!(c, '\u{2028}' | '\u{2029}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

#[test]
fn test_an_excerpt_is_cut_at_a_grapheme_never_inside_one() {
    // 31 letters, then `e` with a combining acute accent: the 32nd
    // grapheme is two characters, so the 32nd *character* is the `e`
    // alone, and a cut by characters would part it from its accent.
    let text = format!("{}e\u{301}xyz", "a".repeat(31));
    let cut = excerpt(&text);
    assert_eq!(cut, format!("{}e\u{301}…", "a".repeat(31)));
    // Exactly the limit is not cut, and carries no ellipsis.
    let exact = format!("{}e\u{301}", "a".repeat(31));
    assert_eq!(excerpt(&exact), exact);
    assert_eq!(EXCERPT_GRAPHEMES, 32);
}

#[test]
fn test_an_excerpt_escapes_controls_quotes_separators_and_bidi() {
    // A right-to-left override would make the rest of the message read
    // backwards in a terminal; a newline would start a forged line.
    assert_eq!(
        excerpt("abc\u{202E}def\nx\"y\\z\u{2028}\u{85}\u{9b}\u{7f}"),
        "abc\\u202edef\\nx\\\"y\\\\z\\u2028\\u0085\\u009b\\u007f"
    );
    // Text with none of them is shown as it is, right-to-left included.
    assert_eq!(excerpt("שלום עולם"), "שלום עולם");
}

#[test]
fn test_text_shown_in_a_message_has_no_raw_control_but_keeps_its_quotes() {
    let hostile = "red\u{1b}[31m\u{2066}evil\u{2069}\r\n\"quoted\"";
    let rendered = shown(hostile).to_string();
    assert_eq!(rendered, "red\\u001b[31m\\u2066evil\\u2069\\r\\n\"quoted\"");
    assert!(!rendered.chars().any(is_dangerous), "{rendered:?}");
    // Every kind that carries text from the file renders it through the
    // same escape.
    let error = LoadError::new(
        "nodes[0].color".to_string(),
        LoadErrorKind::UnknownVariable {
            name: hostile.to_string(),
        },
    );
    let rendered = error.to_string();
    assert!(!rendered.chars().any(is_dangerous), "{rendered:?}");
}

#[test]
fn test_an_error_renders_its_path_message_and_context() {
    let error = LoadError {
        path: "nodes[3].channel".to_string(),
        node: Some(NodeContext {
            index: 3,
            id: Some(15),
            excerpt: Some("Abel".to_string()),
        }),
        position: Some(TextPosition { line: 7, column: 5 }),
        kind: LoadErrorKind::SiblingsOutOfOrder {
            previous_channel: 2,
            previous_id: Some(12),
        },
    };
    assert_eq!(
        error.to_string(),
        "nodes[3].channel: siblings are listed in ascending channel, and the sibling before this one \
         (node 12) has channel 2 (node 15 \"Abel\", line 7)"
    );
    // Each part that is absent is left out; with none, so is the
    // parenthesis; with no path, so is the prefix.
    let no_id = LoadError {
        node: Some(NodeContext {
            index: 3,
            id: None,
            excerpt: None,
        }),
        position: Some(TextPosition { line: 7, column: 5 }),
        ..error.clone()
    };
    assert!(no_id.to_string().ends_with("has channel 2 (line 7)"), "{no_id}");
    let bare = LoadError::new(String::new(), LoadErrorKind::ByteOrderMark);
    assert_eq!(
        bare.to_string(),
        "the text starts with a byte-order mark, which a map does not have: save it as UTF-8 without a BOM"
    );
    let save = SaveError {
        path: "nodes[2].sections[0].size".to_string(),
        node: Some(NodeContext {
            index: 2,
            id: Some(9),
            excerpt: None,
        }),
        kind: SaveErrorKind::SizeInRing,
    };
    assert!(save.to_string().ends_with("its text (node 9)"), "{save}");
}

#[test]
fn test_a_position_is_one_based_and_translates_out_of_an_extent() {
    let text = "{\n  \"a\": [\n    {\"id\": 1}\n  ]\n}\n";
    let extent = text.find("{\"id\"").unwrap();
    let base = position_at(text, extent);
    assert_eq!(base, TextPosition { line: 3, column: 5 });
    assert_eq!(position_at(text, 0), TextPosition { line: 1, column: 1 });
    // The reader's line 1 is the extent's own line, offset by where the
    // extent starts on it; a later line keeps the reader's column.
    assert_eq!(within(base, 1, 3), TextPosition { line: 3, column: 7 });
    assert_eq!(within(base, 2, 4), TextPosition { line: 4, column: 4 });
    // Line 0 is the reader's "no position".
    assert_eq!(within(base, 0, 0), base);
}

#[test]
fn test_an_excerpt_is_bounded_in_bytes_as_well_as_in_clusters() {
    // One cluster of any length: a letter and 100,000 combining marks.
    // It is cut at a character boundary at the byte bound: `a` and 127
    // marks of two bytes each are 255 bytes, and one more is 257.
    let one_cluster = format!("a{}", "\u{301}".repeat(100_000));
    assert_eq!(excerpt(&one_cluster), format!("a{}…", "\u{301}".repeat(127)));
    // Clusters of 25 bytes each: ten fit in the bound, the eleventh does
    // not, and is left whole rather than parted.
    let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}";
    assert_eq!(family.len(), 25);
    assert_eq!(excerpt(&family.repeat(40)), format!("{}…", family.repeat(10)));
    // Short clusters still stop at 32.
    assert_eq!(excerpt(&"€".repeat(100)), format!("{}…", "€".repeat(32)));
    assert_eq!(EXCERPT_BYTES, 256);
    // And an error on a node holding the long cluster stays short.
    let json = map_of(&format!(
        r#","sections":[{{"spans":[{{"text":"{one_cluster}"}}]}}],"color":"var(nope)""#
    ));
    let error = rejection(&json);
    assert_eq!(
        (error.path.as_str(), &error.kind),
        (
            "nodes[0].color",
            &LoadErrorKind::UnknownVariable {
                name: "nope".to_string()
            }
        )
    );
    let rendered = error.to_string();
    assert!(rendered.len() < 512, "{} bytes: {rendered}", rendered.len());
}

#[test]
fn test_a_key_from_the_file_is_escaped_in_a_path_wherever_it_is() {
    // Every character a message must not print raw, in a key, spelled
    // as JSON escapes in the file and read as the characters.
    let key = r"x\u202e\u2028\u0085\u007f\u009b\u2066\u001by";
    let in_path = format!(r#"["{key}"]"#);
    // An unknown key in a node.
    let error = rejection(&map_of(&format!(r#","{key}":1"#)));
    assert_eq!(error.path, format!("nodes[0]{in_path}"));
    assert!(
        matches!(error.kind, LoadErrorKind::UnknownKey { .. }),
        "{error:?}"
    );
    let rendered = error.to_string();
    assert!(!rendered.chars().any(is_dangerous), "{rendered:?}");
    // An unknown key at the top.
    let error = rejection(&map_with(&format!(r#","{key}":1"#), &node_of(1, "")));
    assert_eq!(error.path, in_path);
    assert!(
        matches!(error.kind, LoadErrorKind::UnknownKey { .. }),
        "{error:?}"
    );
    let rendered = error.to_string();
    assert!(!rendered.chars().any(is_dangerous), "{rendered:?}");
    // A palette name refused for what it holds, at its own path.
    let error = rejection(&map_with(
        &format!(r#","palettes":{{"{key}":[{{"frame":"var(bg)","text":"var(fg)"}}]}}"#),
        &node_of(1, ""),
    ));
    assert_eq!(
        (error.path.as_str(), &error.kind),
        (
            format!("palettes{in_path}").as_str(),
            &LoadErrorKind::NameNotPrintable { code_point: 0x202E }
        )
    );
    let rendered = error.to_string();
    assert!(!rendered.chars().any(is_dangerous), "{rendered:?}");
}

#[test]
fn test_a_content_error_inside_a_value_names_its_place_once() {
    // The reader's ` at line L column C` counts inside the value it read
    // (here node 4's own line), not the text: it is left out, and the
    // place is the error's position, shown once in its context.
    let nodes = format!(
        "{},\n{},\n{},\n{}",
        node_of(1, ""),
        node_of(2, ""),
        node_of(3, ""),
        r#"{"id":4,"position":"x"}"#
    );
    let error = rejection(&map_with("", &nodes));
    assert_eq!(error.path, "nodes[3].position");
    assert!(matches!(error.kind, LoadErrorKind::Invalid { .. }), "{error:?}");
    assert_eq!(error.position.map(|p| p.line), Some(4));
    let rendered = error.to_string();
    assert!(!rendered.contains("at line"), "{rendered}");
    assert_eq!(rendered.matches("line ").count(), 1, "{rendered}");
    // The same in a header value.
    let error = rejection(&map_with(r#","verbs":[{"id":1,"name":"v"}]"#, &node_of(1, "")));
    assert_eq!(error.path, "verbs[0].id");
    assert!(matches!(error.kind, LoadErrorKind::Invalid { .. }), "{error:?}");
    assert!(!error.to_string().contains("at line"), "{error}");
}

#[test]
fn test_an_error_the_index_raises_names_its_place_once() {
    // A syntax error in node 2's line, which the index finds reading the
    // whole text: the message leaves out the reader's position, and the
    // context names the line once.
    let nodes = format!("{},\n{}", node_of(1, ""), r#"{"id":2 "position":[0,0]}"#);
    let error = rejection(&map_with("", &nodes));
    assert_eq!(error.path, "nodes[1]");
    assert!(matches!(error.kind, LoadErrorKind::Syntax { .. }), "{error:?}");
    assert_eq!(error.position.map(|p| p.line), Some(2));
    let rendered = error.to_string();
    assert!(!rendered.contains("at line"), "{rendered}");
    assert_eq!(rendered.matches("line ").count(), 1, "{rendered}");
    // A data error the index finds: a top level that is not an object.
    let error = rejection(r#"["format", 1]"#);
    assert!(matches!(error.kind, LoadErrorKind::Invalid { .. }), "{error:?}");
    let rendered = error.to_string();
    assert!(!rendered.contains("at line"), "{rendered}");
    assert_eq!(rendered.matches("line ").count(), 1, "{rendered}");
}

#[test]
fn test_an_error_inside_a_row_inside_a_row_names_its_full_path_and_its_exact_place() {
    // Each row is checked by a reader of its own (`format/rows.rs`): an
    // error three rows down — a span of the label of a link — is still
    // named at its whole path and its exact line and column.
    let link = r#"{"to":2,"kind":"line","label":{"spans":[{"text":"a"},{"text":"b","italic":"x"}]}}"#;
    let node = format!(r#"{{"id":1,"position":[0,0],"links":[{{"to":2,"kind":"line"}},{link}]}}"#);
    let nodes = format!("{},\n{}", node_of(2, ""), node);
    let json = map_with("", &nodes);
    let error = rejection(&json);
    assert_eq!(error.path, "nodes[1].links[1].label.spans[1].italic");
    assert!(matches!(error.kind, LoadErrorKind::Invalid { .. }), "{error:?}");
    // The reader stopped on the value `"x"`: its line is node 1's, and
    // its column is where that value ends in the whole text.
    let line_start = json.find(r#"{"id":1"#).expect("node 1");
    let at = json.find(r#""x""#).expect("the bad value") + 3 - line_start;
    assert_eq!(
        error.position,
        Some(TextPosition {
            line: 2,
            column: u32::try_from(at).unwrap()
        })
    );
    let rendered = error.to_string();
    assert!(!rendered.contains("at line"), "{rendered}");
}

#[test]
fn test_a_broken_reader_invariant_is_an_error_without_a_position_never_a_panic() {
    // `parse_extent` is handed an extent that is not a slice of the text:
    // a defect of the loader, never a property of the input. A load
    // never panics (CODE_CONVENTIONS §9): the error is returned, at its
    // path, with no position rather than a wrong one.
    use crate::document::format::dto::NodeDto;
    use crate::document::format::error::Seg;
    use crate::document::format::index::parse_extent;
    use serde_json::value::RawValue;
    let text = r#"{"id":1,"position":[0,0]}"#;
    let foreign = RawValue::from_string(r#"{"id":"x","position":[0,0]}"#.to_string()).unwrap();
    let error = parse_extent::<NodeDto>(text, &foreign, &[Seg::Key("nodes"), Seg::Index(0)])
        .expect_err("the foreign node does not read");
    assert_eq!(error.path, "nodes[0].id");
    assert!(matches!(error.kind, LoadErrorKind::Invalid { .. }), "{error:?}");
    assert_eq!(error.position, None);
}

#[test]
fn test_an_unknown_key_is_named_whole_even_when_it_holds_a_backtick() {
    // The reader quotes an unknown key between backticks; a key the file
    // chose may hold one, so the kind takes the key from the path.
    let error = rejection(&map_of(r#","fr`me":1"#));
    assert_eq!(
        (error.path.as_str(), &error.kind),
        (
            r#"nodes[0]["fr`me"]"#,
            &LoadErrorKind::UnknownKey {
                key: "fr`me".to_string()
            }
        )
    );
    assert!(error.to_string().contains("fr`me"), "{error}");
    // Inside a row, which a reader of its own reads.
    let error = rejection(&map_of(r#","sections":[{"spans":[{"text":"a","x`y`":1}]}]"#));
    assert_eq!(
        (error.path.as_str(), &error.kind),
        (
            r#"nodes[0].sections[0].spans[0]["x`y`"]"#,
            &LoadErrorKind::UnknownKey {
                key: "x`y`".to_string()
            }
        )
    );
    // Control: a plain key is named as it is, at a plain path.
    let error = rejection(&map_of(r#","frame_":1"#));
    assert_eq!(
        (error.path.as_str(), &error.kind),
        (
            "nodes[0].frame_",
            &LoadErrorKind::UnknownKey {
                key: "frame_".to_string()
            }
        )
    );
}

/// A name an edit gives that this build does not have — a handler's —
/// comes from the file, and its refusal shows it as file text is: every
/// control, line separator and bidi control escaped (CI's load_raw
/// finding on #365, a handler `flo` and U+202E, which the refusal printed
/// raw; `fuzz_findings/a_handler_name_shown_raw.mandala.json`).
///
/// Control: `InvalidEdit`'s message shown as written, red.
#[test]
fn test_an_edits_name_from_the_file_is_escaped_in_its_refusal() {
    let name = r"flo\u202e\u2028\u0085\u007f\u009b\u2066\u001by";
    let error = rejection(&map_with(
        &format!(r#","edits":[{{"id":"e","name":"E","reach":"self","target":"node","handler":"{name}"}}]"#),
        &node_of(1, ""),
    ));
    assert_eq!(error.path, "edits[0].handler", "{error:?}");
    assert!(
        matches!(error.kind, LoadErrorKind::InvalidEdit { .. }),
        "{error:?}"
    );
    let rendered = error.to_string();
    assert!(!rendered.chars().any(is_dangerous), "{rendered:?}");
    assert!(rendered.contains(name), "the name is shown, escaped: {rendered}");
}

/// An enum's variant is a step of the path where the file writes it as a
/// key, `{"color": {…}}`, and not where the file writes the enum as a
/// string, `"color"`: a string holds nothing a path could name, and the
/// path ends at the string itself (CI's load_raw finding on #398;
/// `fuzz_findings/a_payload_variant_written_as_a_string.mandala.json`).
/// Which it is, the value says. The reader's message does not: it quotes
/// the file.
///
/// Controls, each red: the step kept always (rows 1, 2 and 6); the step
/// dropped always (rows 3, 4, 5 and 7); the step dropped where the
/// message holds `unit variant` instead of where the value is a string
/// (row 3); a row's value looked for in the whole extent rather than in
/// the row (row 6).
#[test]
fn test_a_variant_is_a_step_of_the_path_only_where_the_file_writes_a_key() {
    let glyph = |op: &str| {
        let presentation = format!(
            r#"{{"id":"p","name":"P","play":"once","layer":"glyph","target":"node","glyph":[{op}]}}"#
        );
        map_with(&format!(r#","presentations":[{presentation}]"#), &node_of(1, ""))
    };
    let link = |to: &str| {
        map_of(&format!(
            r#","sections":[{{"spans":[{{"text":"a"}},{{"text":"b","link":{to}}}]}}]"#
        ))
    };
    let op = "presentations[0].glyph[0]";
    let span = "nodes[0].sections[0].spans[1]";
    let rows = [
        // The string is the whole enum, and it is where the path ends.
        (
            glyph(r#"{"run_overrides":"color"}"#),
            format!("{op}.run_overrides"),
        ),
        (glyph(r#""run_overrides""#), op.to_string()),
        // An object, whose key is the variant: a payload of the wrong
        // type, one that quotes the words of the other refusal, one where
        // none belongs, and one that lacks a key.
        (
            glyph(r#"{"run_overrides":{"color":"unit variant"}}"#),
            format!("{op}.run_overrides.color"),
        ),
        (
            glyph(r#"{"run_overrides":{"clear":1}}"#),
            format!("{op}.run_overrides.clear"),
        ),
        (
            glyph(r#"{"run_overrides":{"scale":{"range":[0,1]}}}"#),
            format!("{op}.run_overrides.scale"),
        ),
        // Both, inside a row, which a reader of its own reads.
        (link(r#""url""#), format!("{span}.link")),
        (link(r#"{"url":1}"#), format!("{span}.link.url")),
    ];
    let wrong: Vec<String> = (1..)
        .zip(rows)
        .filter_map(|(n, (map, path))| {
            let error = rejection(&map);
            (error.path != path).then(|| format!("row {n}, at `{path}`: {error}"))
        })
        .collect();
    assert_eq!(wrong, Vec::<String>::new());
}

/// Of a name written twice, the shape is read from the one the reader was
/// inside, wherever the other stands: an object of names keeps repeats.
///
/// Controls, each red: the first one read; the last one read.
#[test]
fn test_a_variants_shape_is_read_from_the_name_the_reader_was_inside() {
    let path = |text: &str| {
        let extent = serde_json::from_str(text).unwrap();
        let read = parse_extent::<Named<RunOverrideDto>>(text, extent, &[Seg::Key("names")]);
        read.expect_err("a variant that carries a value, written as a string")
            .path
    };
    assert_eq!(path("{\"a\": {\"clear\": null},\n \"a\": \"color\"}"), "names.a");
    assert_eq!(
        path("{\"a\":\n \"color\",\n \"a\": {\"clear\": null}}"),
        "names.a"
    );
}
