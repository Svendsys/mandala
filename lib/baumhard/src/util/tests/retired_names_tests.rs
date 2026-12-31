// SPDX-License-Identifier: MPL-2.0

//! The names of what V1 replaced stay gone: no file of the repository
//! names a retired concept, except where a test proves one is refused
//! ([`REFUSAL_TESTS`]) and the design history under `work_plans/`.
//!
//! A path that compiles cannot name a deleted item, but prose, string
//! literals, map keys and shell scripts can, and nothing else would
//! notice. A second reason is the next writer: a concept removed on
//! purpose is easily written again under its old name by someone who
//! never read why it went, and the failure message says why and what
//! to write instead.
//!
//! **To retire a name**, add it to a group of [`RETIRED`], or add a
//! group with its reason and its replacement. A name that is a word of
//! plain English or an identifier in use does not belong here: the
//! match is by name, not by meaning.

use std::path::{Path, PathBuf};

use crate::util::doc_fixtures::repo_path;

/// Whether Markdown is held to [`RETIRED`] too. The documents are
/// rewritten for V1 by V1-E4 (#256), which turns this on; until then
/// only the groups marked [`Group::in_markdown`] are looked for there.
const HOLD_MARKDOWN: bool = false;

/// Retired names that went for one reason and have one replacement.
struct Group {
    /// The names, each matched as a whole token ([`names`]).
    names: &'static [&'static str],
    /// Why they are gone.
    reason: &'static str,
    /// What to write instead.
    instead: &'static str,
    /// Held in Markdown already, before [`HOLD_MARKDOWN`] is on.
    in_markdown: bool,
}

/// Every retired name, with its reason and its replacement.
const RETIRED: &[Group] = &[
    Group {
        names: &["mindmap::"],
        reason: "the old model was a second source of truth beside the drawn tree",
        instead: "the `document::` module of baumhard",
        in_markdown: true,
    },
    Group {
        names: &[
            "MindMap",
            "MindNode",
            "MindEdge",
            "MindSection",
            "NodeLayout",
            "TextRun",
            "text_runs",
            "GlyphBorderConfig",
            "GlyphConnectionConfig",
            "CustomBorderGlyphs",
            "EdgeLabelConfig",
            "layout_type",
        ],
        reason: "the old model was a second source of truth beside the drawn tree",
        instead: "`Document`, its `Element`s and their style groups (`document::`)",
        in_markdown: false,
    },
    Group {
        names: &[".mindmap.json"],
        reason: "V1 has one format, and no reader of the old one",
        instead: "a `.mandala.json` map",
        in_markdown: false,
    },
    Group {
        names: &["unknown_keys", "MAX_UNKNOWN_KEYS"],
        reason: "a key the format does not have is refused, not carried through a save",
        instead: "the loader's named error",
        in_markdown: false,
    },
    Group {
        names: &["parent_id", "derive_parent_id"],
        reason: "containment is the tree itself, not a field beside it",
        instead: "the element's parent in the arena",
        in_markdown: false,
    },
    Group {
        names: &[
            "parent_child",
            "cross_link",
            "edge_type",
            "SetEdgeType",
            "set_edge_type",
        ],
        reason: "a connector to the parent and a link between any two nodes are two concepts (D22)",
        instead: "a node's `connector`, or a `link` element",
        in_markdown: false,
    },
    Group {
        names: &["cascade_rename", "fresh_child_id", "assign_dewey_ids"],
        reason: "an id is a number that never changes; it says nothing of the place in the tree",
        instead: "the element's stable id",
        in_markdown: false,
    },
    Group {
        names: &["sync_node_from_tree"],
        reason: "an edit writes the document and the drawing follows; nothing is read back",
        instead: "`Document::apply`",
        in_markdown: false,
    },
    Group {
        names: &[
            "flat_mutations",
            "mutator_reach",
            "MutatorReach",
            "covers_reach",
            "target_scope",
            "TargetScope",
            "MutationBehavior",
            "CustomMutation",
            "CustomMutationIn",
            "CustomMutationOut",
            "custom_mutation_bindings",
            "custom_mutations",
            "build_mutation_registry",
            "AnimationTiming",
            "AnimationInstance",
        ],
        reason: "a mutation said twice what it reaches, and mixed an edit with a presentation",
        instead: "an edit (`edits`, `edit_bindings`) or a presentation; its selector says what it reaches",
        in_markdown: false,
    },
    Group {
        names: &[
            "DynamicMutationHandler",
            "register_builtin_handlers",
            "mutator_builder",
            "PlatformContext",
            "DocumentAction",
            "TriggerBinding",
            "flower-layout",
            "tree-cascade",
        ],
        reason: "a handler wrote the model behind the mutation's back, and a node named it by string",
        instead: "an edit handler that returns the edit (`edit_handlers`), fired by a verb",
        in_markdown: false,
    },
    Group {
        names: &[
            "BuildContext",
            "NoRuntime",
            "CellField",
            "area_delta_from_template",
            "MutationSrc",
            "MutationListSrc",
            "CountSrc",
            "ChannelSrc",
        ],
        reason: "a mutator AST had holes for the application to fill, which no map and no code did",
        instead: "the mutations themselves in the `MutatorNode`, or an edit handler (`edit_handlers`)",
        in_markdown: false,
    },
    Group {
        names: &["RotateWhile"],
        reason: "it did nothing; it comes back when it is built (V2, #265)",
        instead: "`RepeatWhile`, or a presentation",
        in_markdown: false,
    },
    Group {
        names: &[
            "UndoAction",
            "ReparentUndoData",
            "mark_dirty",
            "with_source",
            "mutate_node_with",
            "mutate_edge",
        ],
        reason: "each edit wrote its own inverse and its own dirty flag, and could forget either",
        instead: "`Document::apply` or a transaction, which record the inverse and the revision",
        in_markdown: false,
    },
    Group {
        names: &[
            "rebuild_all",
            "rebuild_scene_only",
            "RebuildTier",
            "RebuildContext",
            "canvas_dispatch",
            "CanvasDispatch",
            "build_mindmap_tree",
            "MindMapTree",
            "scene_rebuild",
            "scene_builder",
            "tree_builder",
            "RenderScene",
        ],
        reason: "a change is applied to the drawn tree in place; no tier is rebuilt",
        instead: "the projection, which re-derives what the changed elements feed",
        in_markdown: false,
    },
    Group {
        names: &[
            "border_preview",
            "color_picker_preview",
            "label_edit_preview",
            "portal_text_edit_preview",
            "rect_select_preview",
            "active_toggles",
            "reapply_active_toggles",
        ],
        reason: "each preview had its own side state, laid over the model by its own code",
        instead: "the one live transaction (D28), or a presentation",
        in_markdown: false,
    },
    Group {
        names: &["apply_drag_delta", "ThrottledDrag"],
        reason: "a drag wrote the drawn tree and the model separately, and they could differ",
        instead: "the live transaction a drag holds until its release",
        in_markdown: false,
    },
    Group {
        names: &[
            "SetEdgeAnchor",
            "set_edge_anchor",
            "SetEdgeBodyGlyph",
            "set_edge_body_glyph",
            "SetEdgeCap",
            "set_edge_cap",
            "ResetEdge",
            "reset_edge",
        ],
        reason: "a line is one glyph pattern on a path, for a connector and a link alike",
        instead: "`SetPathAnchor`, `SetPathContent`, `SetPathCap`, `ResetPath`",
        in_markdown: false,
    },
    Group {
        names: &[
            "SetEdgeLabelText",
            "set_edge_label_text",
            "SetEdgeLabelPosition",
            "set_edge_label_position",
        ],
        reason: "a label is an element of its own on a path",
        instead: "`SetLabelText`, `SetLabelPosition`",
        in_markdown: false,
    },
    Group {
        names: &[
            "SetBorderField",
            "set_border_field",
            "CycleBorderPreset",
            "cycle_border_preset",
            "ToggleBorderVisible",
            "toggle_border_visible",
            "SetBorderPreview",
            "set_border_preview",
            "CommitBorderPreview",
            "commit_border_preview",
            "CancelBorderPreview",
            "cancel_border_preview",
        ],
        reason: "a border is a frame of rings, each a text; there are no presets (D8)",
        instead: "the same Action with `Frame` for `Border` (`SetFrameField`, `CycleFrameContent`)",
        in_markdown: false,
    },
    Group {
        names: &["range_kv"],
        reason: "a range of text is a selection, and has its own verb",
        instead: "`range`",
        in_markdown: false,
    },
    Group {
        names: &[
            "portal",
            "portals",
            "Portal",
            "Portals",
            "LinkKind",
            "PortalEnd",
            "portal_end",
            "portal_beyond",
            "border_t",
            "SetEdgeDisplayMode",
            "set_edge_display_mode",
        ],
        reason:
            "a link has one form, a line; a far line's fading trails and words say what a marker did (B64)",
        instead: "`far: true` on a connector or a link, `defaults.far_beyond`, `ToggleFar`, \
                  `path far on|off|toggle`, `link <node> far`",
        in_markdown: false,
    },
];

/// A test that hands the app a retired name to prove it is refused:
/// the file, the names it may say, and what it proves.
const REFUSAL_TESTS: &[(&str, &[&str], &str)] = &[
    (
        "src/application/keybinds/tests.rs",
        &[
            "cycle_border_preset",
            "toggle_border_visible",
            "set_border_field",
            "set_border_preview",
            "SetEdgeType",
            "set_edge_type",
            "cross_link",
        ],
        "a user's old key binding is an unknown key: named in the log and dropped",
    ),
    (
        "src/application/macros/tests.rs",
        &["CustomMutation"],
        "a macro step of the old name does not read",
    ),
    (
        "lib/baumhard/src/document/tests/format_reject_tests.rs",
        &["border_t"],
        "a link with a key of the old format is refused by name",
    ),
];

/// This file, which has to say every name.
const SELF: &str = "lib/baumhard/src/util/tests/retired_names_tests.rs";

/// Directories the walk does not enter: build output, vendored
/// sources, the design history, version control, fuzz artifacts, and
/// other checkouts nested under `.claude/worktrees/`.
const SKIPPED_DIRS: &[&str] = &[
    "target",
    "vendor",
    "dist",
    "work_plans",
    ".git",
    "corpus",
    "artifacts",
    "worktrees",
    "node_modules",
];

/// The files of the repository a person reads or the build compiles:
/// Rust, Markdown, TOML, shell, JSON, YAML and HTML.
fn repository_files() -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if path.is_dir() {
                if !SKIPPED_DIRS.contains(&name.as_str()) {
                    walk(&path, out);
                }
            } else if ["rs", "md", "toml", "sh", "json", "yml", "yaml", "html"]
                .iter()
                .any(|ext| name.ends_with(&format!(".{ext}")))
            {
                out.push(path);
            }
        }
    }
    let mut out = Vec::new();
    walk(&repo_path(""), &mut out);
    out
}

/// Whether `line` says `token` as a whole name. An edge of the token
/// that is an identifier character must not touch another one, so
/// `MindMap` is found in `MindMap::new` and not in `MindMapDocument`.
/// An edge that is not one bounds itself, so `.mindmap.json` is found
/// at the end of a file's name.
fn names(line: &str, token: &str) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let opens_a_word = token.chars().next().is_some_and(word);
    let ends_a_word = token.chars().next_back().is_some_and(word);
    line.match_indices(token).any(|(at, _)| {
        let before = line[..at].chars().next_back().is_some_and(word);
        let after = line[at + token.len()..].chars().next().is_some_and(word);
        !(opens_a_word && before || ends_a_word && after)
    })
}

/// Every retired name `files` (repo-relative path, text) says and may
/// not, as the line a failure prints: where, the name, the reason and
/// the replacement. `hold_markdown` is [`HOLD_MARKDOWN`], passed in so
/// the control can read both settings.
fn retired_names_in(files: &[(String, String)], hold_markdown: bool) -> Vec<String> {
    let mut found = Vec::new();
    for (relative, text) in files.iter().filter(|(relative, _)| relative != SELF) {
        let markdown = relative.ends_with(".md");
        for group in RETIRED {
            if markdown && !hold_markdown && !group.in_markdown {
                continue;
            }
            // Most files say no name of a group: look at the whole text
            // before looking at its lines.
            for name in group.names.iter().filter(|name| text.contains(**name)) {
                if REFUSAL_TESTS
                    .iter()
                    .any(|(file, allowed, _)| file == relative && allowed.contains(name))
                {
                    continue;
                }
                for (row, _) in text.lines().enumerate().filter(|(_, line)| names(line, name)) {
                    found.push(format!(
                        "{relative}:{}: `{name}` is retired: {}. Write instead: {}.",
                        row + 1,
                        group.reason,
                        group.instead
                    ));
                }
            }
        }
    }
    found
}

/// The planted file `relative` holding `text`.
fn planted(relative: &str, text: &str) -> Vec<(String, String)> {
    vec![(relative.to_string(), text.to_string())]
}

/// **No file says a retired name** outside the tests that prove one is
/// refused and the design history in `work_plans/`: Rust, shell, JSON,
/// TOML, workflow and HTML files, and Markdown for the names already
/// held there ([`HOLD_MARKDOWN`]).
///
/// Preconditions: the walk read the repository (more than five hundred
/// files, this one and one of each extension the issue names among
/// them), and every allowance is still in use, so a moved test cannot
/// leave a hole behind.
#[test]
fn test_no_retired_concept_reappears() {
    let root = repo_path("");
    let files: Vec<(String, String)> = repository_files()
        .into_iter()
        .filter_map(|path| {
            let text = std::fs::read_to_string(&path).ok()?;
            let relative = path
                .strip_prefix(&root)
                .ok()?
                .to_string_lossy()
                .replace('\\', "/");
            Some((relative, text))
        })
        .collect();
    let read = |relative: &str| files.iter().find(|(file, _)| file == relative);
    assert!(
        files.len() > 500
            && [
                SELF,
                "test.sh",
                "config/default_keybinds.json",
                ".github/workflows/test.yml",
                "CONCEPTS.md",
            ]
            .iter()
            .all(|file| read(file).is_some()),
        "precondition: the walk read the repository ({} files)",
        files.len()
    );
    for (file, allowed, proves) in REFUSAL_TESTS {
        let text = &read(file).unwrap_or_else(|| panic!("no file {file}: {proves}")).1;
        for name in *allowed {
            assert!(
                text.lines().any(|line| names(line, name)),
                "{file} no longer says `{name}`; take it off `REFUSAL_TESTS`"
            );
        }
    }

    let found = retired_names_in(&files, HOLD_MARKDOWN);
    assert!(
        found.is_empty(),
        "{} retired name(s):\n  {}",
        found.len(),
        found.join("\n  ")
    );
}

/// **A retired name is reported with its reason and its replacement**,
/// in each kind of file, and only as a whole name: the negative control
/// of [`test_no_retired_concept_reappears`], and its boundary cases.
#[test]
fn test_a_planted_retired_name_is_reported_with_its_reason() {
    let found = retired_names_in(
        &planted("src/application/x.rs", "fn f() {}\nlet m = MindMap::new();\n"),
        false,
    );
    assert_eq!(
        found,
        vec![
            "src/application/x.rs:2: `MindMap` is retired: the old model was a second source of \
             truth beside the drawn tree. Write instead: `Document`, its `Element`s and their \
             style groups (`document::`)."
        ],
        "the file, the line, the name, the reason and the replacement"
    );

    // Whole names only. Each line is one boundary case.
    for (line, says) in [
        ("MindMap", true),
        ("`MindMap`", true),
        ("MindMap::new", true),
        ("Vec<MindMap>", true),
        ("MindMapDocument", false),
        ("OldMindMap", false),
        ("MindMap_2", false),
        ("a portal,", true),
        ("teleportal", false),
        ("portal_x", false),
        ("crate::mindmap::loader", true),
        ("/// see mindmap::", true),
        ("xmindmap::loader", false),
        ("a mindmap: a tree", false),
        ("maps/testament.mindmap.json", true),
        ("*.mindmap.json", true),
        (".mindmap.jsonl", false),
        ("mindmap.json", false),
        ("\"id\": \"flower-layout\"", true),
        ("sunflower-layout", false),
    ] {
        let found = retired_names_in(&planted("a.json", line), false);
        assert_eq!(!found.is_empty(), says, "`{line}`: {found:?}");
    }

    // Every name of the list is found in every kind of file of the scope.
    for file in ["a.rs", "a.sh", "a.json", ".github/workflows/a.yml"] {
        for name in RETIRED.iter().flat_map(|group| group.names) {
            assert_eq!(
                retired_names_in(&planted(file, &format!("({name})")), false).len(),
                1,
                "`{name}` in {file}"
            );
        }
    }

    // Markdown: only what is held there already, until the switch is on.
    let prose = planted("format/x.md", "a `portal` of `mindmap::loader`");
    assert_eq!(retired_names_in(&prose, false).len(), 1, "`mindmap::` alone");
    assert_eq!(retired_names_in(&prose, true).len(), 2, "both");

    // An allowance covers its own names in its own file, and no more.
    let (file, _, _) = REFUSAL_TESTS[1];
    assert!(retired_names_in(&planted(file, "CustomMutation"), false).is_empty());
    assert_eq!(retired_names_in(&planted(file, "MindMap"), false).len(), 1);
    assert_eq!(
        retired_names_in(&planted("src/x.rs", "CustomMutation"), false).len(),
        1
    );
}

/// **No name of the list is a live name of the engine**: the glyph
/// model family stays (D24), so listing one of its names is an error
/// of the list. The engine's own names are read here, not retyped, so
/// a rename there breaks this test's build and not its meaning.
#[test]
fn test_the_glyph_model_family_is_not_retired() {
    let short = |path: &'static str| path.rsplit("::").next().unwrap_or(path);
    let kept = [
        short(std::any::type_name::<crate::gfx_structs::model::GlyphModel>()),
        short(std::any::type_name::<crate::gfx_structs::model::GlyphMatrix>()),
        short(std::any::type_name::<crate::gfx_structs::model::GlyphLine>()),
        short(std::any::type_name::<crate::gfx_structs::model::GlyphComponent>()),
        short(std::any::type_name::<crate::gfx_structs::model::GlyphModelCommand>()),
        short(std::any::type_name::<crate::gfx_structs::model::DeltaGlyphModel>()),
        "ModelDelta",
        "ModelCommand",
    ];
    assert!(kept.contains(&"GlyphModel"), "{kept:?}");
    for name in RETIRED.iter().flat_map(|group| group.names) {
        assert!(!kept.contains(name), "`{name}` is kept by decision D24");
    }
}
