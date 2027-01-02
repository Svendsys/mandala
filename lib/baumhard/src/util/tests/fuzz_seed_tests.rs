// SPDX-License-Identifier: MPL-2.0

//! The fuzz targets and their committed seeds, held to the properties on
//! the stable toolchain (TEST_CONVENTIONS §T14). `fuzz/` is outside the
//! workspace and is built only on nightly, so this is where `./test.sh`
//! sees it: every target in `fuzz/fuzz_targets/` is a row of [`TARGETS`]
//! and calls that row's property function, every row has a target, its
//! bin entry and its seeds, and every seed passes its target's
//! properties — and a seed named for what it holds holds it. Beside
//! them: `fuzz/Cargo.lock` locks every package it shares with the
//! workspace at a version and source the workspace's lockfile does, and
//! every input `scripts/fuzz.sh` feeds a target fits that target's
//! `-max_len`; and the fuzz workflow's paths filter names every package
//! that lockfile takes from this repository. Native only: it reads the
//! files.

use std::collections::{BTreeMap, BTreeSet};

use crate::document::tests::format_fuzz::{self, generate, MAX_GENERATED_ROWS};
use crate::flow::tests::flow_fuzz;
use crate::gfx_structs::mutator::GfxMutation;
use crate::gfx_structs::run::RunOverrideOp;
use crate::gfx_structs::tests::glyph_layer_fuzz;
use crate::util::doc_fixtures::repo_path;
use crate::util::test_skip::note_skipped;
use crate::util::tests::choices::Choices;

/// A target's property function.
type Check = fn(&[u8]) -> Result<(), String>;

/// Every fuzz target: its name, the property function its file calls (as
/// the file spells the call's last two segments) and the function.
const TARGETS: [(&str, &str, Check); 14] = [
    (
        "load_raw",
        "format_fuzz::check_load_bytes",
        format_fuzz::check_load_bytes,
    ),
    (
        "load_structured",
        "format_fuzz::check_structured",
        format_fuzz::check_structured,
    ),
    (
        "flow_raw",
        "flow_fuzz::check_flow_bytes",
        flow_fuzz::check_flow_bytes,
    ),
    (
        "flow_structured",
        "flow_fuzz::check_flow_structured",
        flow_fuzz::check_flow_structured,
    ),
    (
        "flow_structured_every_face",
        "flow_fuzz::check_flow_structured_every_face",
        flow_fuzz::check_flow_structured_every_face,
    ),
    (
        "glyph_mutation_raw",
        "glyph_layer_fuzz::check_glyph_mutations_json",
        glyph_layer_fuzz::check_glyph_mutations_json,
    ),
    (
        "glyph_mutation_structured",
        "glyph_layer_fuzz::check_glyph_mutations_structured",
        glyph_layer_fuzz::check_glyph_mutations_structured,
    ),
    (
        "projection_edits",
        "projection_fuzz::check_projection_edits",
        crate::projection::tests::projection_fuzz::check_projection_edits,
    ),
    (
        "edits_raw",
        "edit_fuzz::check_edits_json",
        crate::document::tests::edit_fuzz::check_edits_json,
    ),
    (
        "edits_structured",
        "edit_fuzz::check_edits_structured",
        crate::document::tests::edit_fuzz::check_edits_structured,
    ),
    (
        "presentations_raw",
        "presentation_fuzz::check_presentations_json",
        crate::document::tests::presentation_fuzz::check_presentations_json,
    ),
    (
        "presentations_structured",
        "presentation_fuzz::check_presentations_structured",
        crate::document::tests::presentation_fuzz::check_presentations_structured,
    ),
    (
        "verbs_raw",
        "verb_fuzz::check_verbs_json",
        crate::document::tests::verb_fuzz::check_verbs_json,
    ),
    (
        "verbs_structured",
        "verb_fuzz::check_verbs_structured",
        crate::document::tests::verb_fuzz::check_verbs_structured,
    ),
];

/// The targets whose properties are the app's or maptool's, which baumhard
/// cannot call: each with the call its file makes. Their own tests replay
/// their seeds (`src/application/app/ipc_fuzz/tests.rs`,
/// `crates/maptool/src/from_source_fuzz.rs`).
const APP_TARGETS: [(&str, &str); 3] = [
    ("ipc_frames", "ipc_fuzz::check_frames"),
    ("ipc_dispatch", "ipc_fuzz::check_dispatch"),
    ("from_source", "from_source_fuzz::check_source"),
];

/// Every target's name.
fn target_names() -> BTreeSet<String> {
    TARGETS
        .iter()
        .map(|(name, _, _)| *name)
        .chain(APP_TARGETS.iter().map(|(name, _)| *name))
        .map(str::to_string)
        .collect()
}

/// The files directly in `dir`, by name, sorted.
fn files(dir: &std::path::Path) -> Vec<(String, Vec<u8>)> {
    let mut out: Vec<(String, Vec<u8>)> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{} must be readable: {e}", dir.display()))
        .map(|entry| entry.expect("a directory entry").path())
        .filter(|path| path.is_file())
        .map(|path| {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            (name, std::fs::read(&path).unwrap())
        })
        .collect();
    out.sort();
    out
}

#[test]
fn test_every_fuzz_seed_holds_its_targets_properties() {
    let fuzz = repo_path("fuzz");
    let declared: BTreeSet<String> = files(&fuzz.join("fuzz_targets"))
        .into_iter()
        .filter_map(|(name, _)| name.strip_suffix(".rs").map(str::to_string))
        .collect();
    assert_eq!(
        declared,
        target_names(),
        "the targets in fuzz/fuzz_targets/ and these tables name the same set"
    );
    let manifest = std::fs::read_to_string(fuzz.join("Cargo.toml")).unwrap();
    for (name, call, check) in TARGETS {
        let source = std::fs::read_to_string(fuzz.join("fuzz_targets").join(format!("{name}.rs"))).unwrap();
        assert!(source.contains(call), "{name}.rs calls {call}");
        assert!(
            manifest.contains(&format!("name = \"{name}\"")),
            "fuzz/Cargo.toml declares {name}"
        );
        let seeds = files(&fuzz.join("seeds").join(name));
        assert!(!seeds.is_empty(), "{name} has seeds");
        for (seed, bytes) in &seeds {
            check(bytes).unwrap_or_else(|why| panic!("{name}/{seed}: {why}"));
        }
    }
    for (name, call) in APP_TARGETS {
        let source = std::fs::read_to_string(fuzz.join("fuzz_targets").join(format!("{name}.rs"))).unwrap();
        assert!(source.contains(call), "{name}.rs calls {call}");
        assert!(
            manifest.contains(&format!("name = \"{name}\"")),
            "fuzz/Cargo.toml declares {name}"
        );
        assert!(
            !files(&fuzz.join("seeds").join(name)).is_empty(),
            "{name} has seeds"
        );
    }
}

/// flow_structured_every_face's seeds named `pins_<face>_<seed>` pin that
/// face (#228, #297): its spans or its flow's style name it, read
/// over the target's own list of faces, so the corpus starts from inputs
/// that meet each face `flow_fuzz::later_faces` adds to
/// flow_structured's — the ornament fallback's and the default face — and
/// every one of them has a seed named for it.
/// The seeds are `Choices::seeded(<seed>)`'s choices, replayed; adding
/// the default face to the list moved every earlier seed's faces, so they
/// were drawn again (#228).
/// Controls: the seeds read over flow_structured's list instead, red on
/// each; the emoji's seeds left out, red on `MandalaEmoji`; the default
/// face's left out, red on `InterVariable`.
#[test]
fn test_the_every_face_flow_seeds_pin_the_faces_they_are_named_for() {
    let faces = flow_fuzz::every_face();
    let mut named: Vec<crate::font::fonts::AppFont> = Vec::new();
    for (name, bytes) in files(&repo_path("fuzz/seeds/flow_structured_every_face")) {
        let pinned = flow_fuzz::check_flow_generated_in(&mut Choices::new(&bytes), &faces)
            .unwrap_or_else(|why| panic!("{name}: {why}"));
        let want = if name.starts_with("pins_mandala_emoji_") {
            crate::font::fonts::AppFont::MandalaEmoji
        } else if name.starts_with("pins_mandala_ornaments_") {
            crate::font::fonts::AppFont::MandalaOrnaments
        } else if name.starts_with("pins_inter_variable_") {
            crate::font::fallback::DEFAULT_FACE.0
        } else {
            continue;
        };
        named.push(want);
        assert!(pinned.contains(&want), "{name} pins {pinned:?}, not {want:?}");
    }
    for font in &flow_fuzz::later_faces().collect::<Vec<_>>() {
        assert!(
            named.contains(font),
            "no seed is named for {font:?}, so the corpus need not meet it ({named:?})"
        );
    }
}

#[test]
fn test_the_structured_loader_seeds_hold_the_shapes_they_are_named_for() {
    let seeds = files(&repo_path("fuzz/seeds/load_structured"));
    let mut named = 0;
    let mut bounded_seeds: BTreeSet<String> = BTreeSet::new();
    let mut past_seeds: BTreeSet<String> = BTreeSet::new();
    let (mut reordered, mut tampered, mut reordered_backgrounds) = (Vec::new(), Vec::new(), Vec::new());
    let mut tamper_reads: BTreeMap<&str, format_fuzz::TamperRead> = BTreeMap::new();
    for (name, bytes) in &seeds {
        let got = format_fuzz::check_generated(&mut Choices::new(bytes), MAX_GENERATED_ROWS)
            .unwrap_or_else(|why| panic!("{name}: {why}"));
        if got.reordered {
            reordered.push(name.as_str());
            if name.starts_with("background_") {
                reordered_backgrounds.push(name.as_str());
            }
        }
        if got.tampered {
            tampered.push(name.as_str());
        }
        if let Some(read) = &got.tamper {
            tamper_reads.insert(name.as_str(), read.clone());
        }
        if let Some(outcome) = name.strip_prefix("outcome_") {
            assert_eq!(got.outcome.replacen(": ", "_", 1), outcome, "{name}");
            named += 1;
            continue;
        }
        let spec = generate(&mut Choices::new(bytes), MAX_GENERATED_ROWS);
        let nodes = &spec.nodes;
        let holds = match name.as_str() {
            n if n.starts_with("deep_chain_links") => {
                nodes.len() >= 4000
                    && nodes.iter().enumerate().all(|(k, node)| {
                        node.parent == (k > 0).then(|| nodes[k - 1].id) && (k == 0 || node.links.len() == 1)
                    })
            }
            "wide_fan" => {
                nodes.len() >= 4000 && nodes[1..].iter().all(|node| node.parent == Some(nodes[0].id))
            }
            "dense_empty_sections_empty_rings_far_links" => {
                nodes[0].links.len() >= 3000
                    && nodes[0]
                        .content
                        .iter()
                        .any(|(key, value)| key == "sections" && value.matches("{}").count() >= 3000)
                    && nodes[0]
                        .content
                        .iter()
                        .any(|(key, value)| key == "frame" && value.matches("{}").count() >= 3000)
            }
            "random_tree_1024" => nodes.len() == 1024,
            // A link from a node to its own child, beside the child's
            // connector to it, the two of very different widths (#346):
            // each timed the fuzz target out while untangling them.
            n if n.starts_with("line_link_beside_connector_") => {
                got.outcome == "none: loaded"
                    && nodes.iter().any(|node| {
                        node.links.iter().zip(&node.link_tails).any(|(&to, tail)| {
                            !tail.contains(r#""far""#)
                                && nodes.iter().any(|child| {
                                    child.id == to
                                        && child.parent == Some(node.id)
                                        && child.content.iter().any(|(key, _)| key == "connector")
                                })
                        })
                    })
            }
            // Two nodes, one over the other, and far lines alone between
            // them by the thousand (#436): each timed the fuzz target out
            // while their voices were laid again and again, or, with no
            // room round their nodes, looked at one another.
            n if n.starts_with("many_far_lines_") => {
                got.outcome.ends_with(": loaded")
                    && nodes.len() == 2
                    && nodes[0].links.len() >= 1000
                    && nodes[0].link_tails.iter().all(|tail| tail == r#", "far": true"#)
            }
            // A connector with a cap and a link beside it, between two
            // nodes at one place (#386): it opened along a way of no
            // length, into curves that were not numbers.
            "caps_on_touching_nodes" => {
                got.outcome == "none: loaded"
                    && nodes.iter().any(|node| {
                        let holds = |name: &str, what: &str| {
                            let named = node.content.iter().find(|(key, _)| key == name);
                            named.is_some_and(|(_, value)| value.contains(what))
                        };
                        holds("connector", "cap_start")
                            && !holds("position", "")
                            && node.links.iter().any(|&to| node.parent == Some(to))
                    })
            }
            // A map with a background that loads (V1-B12): a literal,
            // and a theme variable. `check_generated` draws the
            // background, after its own steps, so it is read from there.
            "background_literal" => {
                matches!(got.background, Some(format_fuzz::Background::Literal(_)))
                    && got.outcome == "none: loaded"
            }
            "background_var" => {
                matches!(got.background, Some(format_fuzz::Background::Var(_)))
                    && got.outcome == "none: loaded"
            }
            // A map that loads and whose two tamper edits both fire, at
            // two different arms (`TamperRead::faults` lists only the
            // edits that changed the document), so the step's edits are
            // reached from a committed seed and not only in a fuzzing run.
            "tamper_two_edits" => {
                got.outcome == "none: loaded"
                    && got
                        .tamper
                        .as_ref()
                        .is_some_and(|read| read.faults.len() == 2 && read.faults[0] != read.faults[1])
            }
            // A bounded field written past its bound, refused as `Bound`
            // at its path, so a dropped check fails on the seed itself.
            n if n.starts_with("bounded_") && n.ends_with("_past") => {
                let field = n["bounded_".len()..n.len() - "_past".len()].replace('_', " ");
                let named_field = spec.bounded.map(|name| name.replace('_', " "));
                past_seeds.insert(field.clone());
                named_field.as_deref() == Some(field.as_str())
                    && matches!(spec.fault, format_fuzz::Fault::Content { kind: "Bound", .. })
            }
            // A bounded field written inside its bound: one choice from
            // the value just past it.
            n if n.starts_with("bounded_") => {
                let field = n.trim_start_matches("bounded_").replace('_', " ");
                let named_field = spec.bounded.map(|name| name.replace('_', " "));
                bounded_seeds.insert(field.clone());
                named_field.as_deref() == Some(field.as_str()) && spec.fault == format_fuzz::Fault::None
            }
            other => panic!("{other}: a seed whose name says nothing it holds"),
        };
        assert!(holds, "{name} holds what it is named for");
        named += 1;
    }
    assert_eq!(named, seeds.len());
    assert!(named >= 20, "precondition: the seeds are read ({named})");
    // The steps after the map are a seed's to take too: the corpus keeps
    // a seed that loads the map again in another key order, one that
    // tampers with the loaded document, and a background whose place in
    // the key order is shuffled — so a change to the choice sequence
    // that drops one of them fails here, not only in a fuzzing run.
    assert!(
        !reordered.is_empty() && !tampered.is_empty() && !reordered_backgrounds.is_empty(),
        "the corpus reorders {reordered:?}, tampers {tampered:?}, and reorders a background in {reordered_backgrounds:?}"
    );
    // A tampered seed makes edits that fire, not only draws the step: an
    // edit whose fault has no arm for its target's kind changes nothing,
    // and a corpus of those reaches none of the step's arms.
    assert!(
        tamper_reads.values().any(|read| !read.faults.is_empty()),
        "a tampered seed makes at least one edit that fires: {tamper_reads:?}"
    );
    // **A seed makes the edits it made.** The named seeds' fired arms and
    // bounds, as they were when each seed was written — the two
    // `outcome_*` seeds before backgrounds existed — so a change to the
    // order the tamper step draws its choices in, which reads other edits
    // and another bound from the same bytes, fails here.
    for (seed, faults, small) in [
        ("outcome_none_loaded", vec![], 42),
        ("outcome_structure_loaded", vec![], 40),
        ("tamper_two_edits", vec![5, 1], 25),
    ] {
        assert_eq!(
            tamper_reads.get(seed),
            Some(&format_fuzz::TamperRead { faults, small }),
            "{seed} reads the tamper edits and the bound it was written with"
        );
    }
    let fields: BTreeSet<String> = format_fuzz::BOUNDED_FIELDS
        .iter()
        .map(|field| field.name.replace('_', " "))
        .collect();
    assert_eq!(
        bounded_seeds, fields,
        "a seed for every bounded field, and no other"
    );
    assert_eq!(
        past_seeds, fields,
        "a past-bound seed for every bounded field, and no other"
    );
}

#[test]
fn test_the_structured_glyph_mutation_seeds_hold_the_values_they_are_named_for() {
    let seeds = files(&repo_path("fuzz/seeds/glyph_mutation_structured"));
    assert!(seeds.len() >= 9, "precondition: the seeds are read");
    for (name, bytes) in &seeds {
        let (_, _, assigned) = glyph_layer_fuzz::generate(&mut Choices::new(bytes));
        let scale = |pred: fn(f32) -> bool| {
            assigned
                .iter()
                .any(|(_, m)| matches!(m, GfxMutation::RunOverrides(RunOverrideOp::Scale { value, .. }) if pred(*value)))
        };
        let holds = match name.as_str() {
            "scale_nan" => scale(f32::is_nan),
            "scale_infinite" => scale(f32::is_infinite),
            "scale_zero" => scale(|v| v == 0.0),
            "scale_negative" => scale(|v| v < 0.0 && v.is_finite()),
            "scale_huge" => scale(|v| v.is_finite() && v >= 1e30),
            "offset_nan" => assigned
                .iter()
                .any(|(_, m)| matches!(m, GfxMutation::RunOverrides(RunOverrideOp::Offset { value, .. }) if value.is_nan())),
            "offset_infinite" => assigned.iter().any(|(_, m)| {
                matches!(m, GfxMutation::RunOverrides(RunOverrideOp::Offset { value, .. }) if !value.is_finite() && !value.is_nan())
            }),
            "origin_nan" => assigned.iter().any(|(_, m)| matches!(m, GfxMutation::RunOrigin(v) if v.is_nan())),
            "range_to_usize_max" => assigned.iter().any(|(_, m)| {
                matches!(m, GfxMutation::RunOverrides(RunOverrideOp::Scale { range, .. } | RunOverrideOp::Offset { range, .. })
                    if range.start == 0 && range.end == usize::MAX)
            }),
            other => panic!("{other}: a seed whose name says nothing it holds"),
        };
        assert!(holds, "{name} holds what it is named for");
    }
}

/// A lockfile's packages: each name with every `(version, source)` it is
/// locked at (`source` is `None` for a path package). Reads the
/// `[[package]]` tables' `name`, `version` and `source` lines, which is
/// all of a `Cargo.lock` this needs.
fn locked(text: &str) -> BTreeMap<String, BTreeSet<(String, Option<String>)>> {
    let mut out: BTreeMap<String, BTreeSet<(String, Option<String>)>> = BTreeMap::new();
    for table in text.split("[[package]]").skip(1) {
        let field = |key: &str| {
            table.lines().find_map(|line| {
                line.strip_prefix(key)
                    .and_then(|rest| rest.strip_prefix(" = \""))
                    .and_then(|rest| rest.strip_suffix('"'))
                    .map(str::to_string)
            })
        };
        let name = field("name").expect("every locked package has a name");
        let version = field("version").expect("every locked package has a version");
        out.entry(name).or_default().insert((version, field("source")));
    }
    out
}

/// Each package `fuzz` locks at a version or source the workspace does
/// not lock it at, named. A package the workspace locks at two versions
/// may be locked at either; one only `fuzz/` uses (libfuzzer-sys, the
/// fuzz package itself) is not compared.
fn lock_drift(root: &str, fuzz: &str) -> Vec<String> {
    let root = locked(root);
    locked(fuzz)
        .into_iter()
        .filter_map(|(name, versions)| {
            let workspace = root.get(&name)?;
            (!versions.is_subset(workspace))
                .then(|| format!("{name}: fuzz/ locks {versions:?}, the workspace {workspace:?}"))
        })
        .collect()
}

/// One locked package: its name, version and source (`None` for a path
/// package).
type Locked = (String, String, Option<String>);

/// The names baumhard's manifest lists only as dev-dependencies: a
/// workspace lockfile locks a member's dev-dependencies, while
/// `fuzz/Cargo.lock`, where baumhard is a path dependency and no
/// member, does not. Reads each dependency table's keys
/// (`name = ...` and `name.workspace = true`).
fn dev_only_dependencies(manifest: &str) -> BTreeSet<String> {
    let (mut dev, mut other) = (BTreeSet::new(), BTreeSet::new());
    let mut table = String::new();
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            table = line.to_string();
            continue;
        }
        if !table.ends_with("dependencies]") {
            continue;
        }
        let name: String = line
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        if name.is_empty() || !line[name.len()..].trim_start().starts_with(['=', '.']) {
            continue;
        }
        if table.ends_with("dev-dependencies]") {
            dev.insert(name);
        } else {
            other.insert(name);
        }
    }
    dev.difference(&other).cloned().collect()
}

/// The packages `from` depends on directly in the lockfile `text`, its
/// entries named in `skip` left out, and every package they reach in
/// turn: the `dependencies = [...]` lists, each entry `"name"`,
/// `"name version"` or `"name version (source)"`, followed from one
/// `[[package]]` table to the next, iteratively. `Err` names an entry
/// that resolves to no table, or to more than one.
fn lock_closure(
    text: &str,
    from: &str,
    skip: &BTreeSet<String>,
) -> Result<(BTreeSet<Locked>, BTreeSet<Locked>), String> {
    let tables: Vec<(Locked, Vec<String>)> = text
        .split("[[package]]")
        .skip(1)
        .map(|table| {
            let field = |key: &str| {
                table.lines().find_map(|line| {
                    line.strip_prefix(key)
                        .and_then(|rest| rest.strip_prefix(" = \""))
                        .and_then(|rest| rest.strip_suffix('"'))
                        .map(str::to_string)
                })
            };
            let dependencies = table
                .split_once("dependencies = [")
                .map(|(_, rest)| rest.split(']').next().unwrap_or_default())
                .unwrap_or_default()
                .split('"')
                .skip(1)
                .step_by(2)
                .map(str::to_string)
                .collect();
            (
                (
                    field("name").unwrap_or_default(),
                    field("version").unwrap_or_default(),
                    field("source"),
                ),
                dependencies,
            )
        })
        .collect();
    let find = |entry: &str| -> Result<usize, String> {
        let mut words = entry.split(' ');
        let name = words.next().unwrap_or_default();
        let version = words.next();
        let found: Vec<usize> = (0..tables.len())
            .filter(|&k| tables[k].0 .0 == name && version.is_none_or(|v| tables[k].0 .1 == v))
            .collect();
        match found.as_slice() {
            [k] => Ok(*k),
            _ => Err(format!(
                "`{entry}` names {} locked packages, not one",
                found.len()
            )),
        }
    };
    let start = find(from)?;
    let mut stack: Vec<usize> = Vec::new();
    for entry in &tables[start].1 {
        if !skip.contains(entry.split(' ').next().unwrap_or_default()) {
            stack.push(find(entry)?);
        }
    }
    let direct: BTreeSet<Locked> = stack.iter().map(|&k| tables[k].0.clone()).collect();
    let mut seen: BTreeSet<usize> = BTreeSet::new();
    while let Some(k) = stack.pop() {
        if seen.insert(k) {
            for entry in &tables[k].1 {
                stack.push(find(entry)?);
            }
        }
    }
    Ok((direct, seen.into_iter().map(|k| tables[k].0.clone()).collect()))
}

/// How `fuzz/Cargo.lock` fails to lock baumhard's build as the
/// workspace's lockfile `root` does, each named: a **path package** of
/// baumhard's build (baumhard itself, and every workspace member its
/// closure reaches — `workspace-hack`, `mandala_derive`) does not depend
/// on the same packages in both; an entry of baumhard's dependency
/// closure in `fuzz` names no table (a package deleted, or never added);
/// or a package of that closure is not locked by `root` at the same
/// version and source.
///
/// The closure is walked in `fuzz`'s own edges, not the workspace's: a
/// lockfile records the dependencies the features its own workspace
/// enables, so the root lock's `js-sys` lists `futures-util` (a feature
/// the app turns on) where the fuzz lock's does not, and the root's
/// closure of baumhard holds packages a fuzz build never compiles. A
/// path package's list is the exception, and is compared: it is read
/// off a manifest in this repository, so a change to that manifest
/// changes both lockfiles' lists or leaves one stale — which is how
/// V1-C3's regenerated `workspace-hack` (it dropped `regex`) passed
/// this check, built every crate offline, and failed every
/// `cargo fuzz --locked` build in CI.
///
/// `dev_only` maps each path package to the names its manifest lists
/// only as dev-dependencies, which a workspace lockfile locks for a
/// member and `fuzz/Cargo.lock`, where none is a member, does not; a
/// path package of the closure without an entry is itself a problem.
fn fuzz_lock_problems(root: &str, fuzz: &str, dev_only: &BTreeMap<String, BTreeSet<String>>) -> Vec<String> {
    let mut problems = Vec::new();
    let none = BTreeSet::new();
    let (_, closure) = match lock_closure(fuzz, "baumhard", dev_only.get("baumhard").unwrap_or(&none)) {
        Ok(found) => found,
        Err(why) => return vec![format!("fuzz/Cargo.lock: {why}")],
    };
    let path_packages = std::iter::once("baumhard".to_string()).chain(
        closure
            .iter()
            .filter(|(_, _, source)| source.is_none())
            .map(|(name, _, _)| name.clone()),
    );
    for package in path_packages {
        let Some(skip) = dev_only.get(&package) else {
            problems.push(format!("{package} is a path package with no manifest read"));
            continue;
        };
        let workspace_direct = match lock_closure(root, &package, skip) {
            Ok((direct, _)) => direct,
            Err(why) => {
                problems.push(format!("Cargo.lock: {why}"));
                continue;
            }
        };
        let fuzz_direct = match lock_closure(fuzz, &package, skip) {
            Ok((direct, _)) => direct,
            Err(why) => {
                problems.push(format!("fuzz/Cargo.lock: {why}"));
                continue;
            }
        };
        for (name, version, _) in workspace_direct.symmetric_difference(&fuzz_direct) {
            let side = if fuzz_direct.iter().any(|(n, v, _)| n == name && v == version) {
                "fuzz/Cargo.lock alone"
            } else {
                "Cargo.lock alone"
            };
            problems.push(format!("{package} depends on {name} {version} in {side}"));
        }
    }
    let workspace = locked(root);
    for (name, version, source) in closure {
        let held = workspace
            .get(&name)
            .is_some_and(|locked| locked.contains(&(version.clone(), source.clone())));
        if !held {
            problems.push(format!("{name} {version} is not locked so by Cargo.lock"));
        }
    }
    problems
}

/// Ask cargo whether `fuzz/Cargo.lock` satisfies `fuzz/Cargo.toml` as it
/// stands, for the host the fuzz jobs run on.
fn check_the_fuzz_lockfile_is_current() {
    let manifest = repo_path("fuzz/Cargo.toml");
    let asked = std::process::Command::new(env!("CARGO"))
        .args(["metadata", "--offline", "--locked", "--format-version", "1"])
        .args(["--filter-platform", "x86_64-unknown-linux-gnu", "--manifest-path"])
        .arg(&manifest)
        .output()
        .expect("cargo runs");
    let said = String::from_utf8_lossy(&asked.stderr);
    if asked.status.success() {
        return;
    }
    assert!(
        !said.contains("--locked was passed") && said.contains("--offline"),
        "fuzz/Cargo.lock does not satisfy fuzz/Cargo.toml (refresh it as this test's doc says):\n{said}"
    );
    note_skipped("the fuzz lockfile's freshness: the fuzz crate's dependencies are not downloaded");
}

/// `fuzz/Cargo.lock` builds baumhard with the dependencies the
/// workspace's `Cargo.lock` does: a fuzz run on other versions would
/// hold other code to the properties (review of #293, blocking item 3,
/// and round 3). Three ways it can drift, all held here: a package both
/// lock at another version or source; a package of baumhard's
/// dependency closure that `fuzz/Cargo.lock` lacks — which `cargo fuzz`,
/// having no `--locked`, would resolve afresh at the newest compatible
/// version; and a workspace member of that closure whose dependency list
/// differs, as a regenerated `workspace-hack` leaves it. (`scripts/fuzz.sh`
/// also refuses to run when the fuzz lockfile would have to change.)
/// `fuzz/` is outside the workspace, so nothing else keeps the two in
/// step. **To refresh it** after the root lockfile or a member's
/// manifest changes: copy `Cargo.lock` over `fuzz/Cargo.lock`, then run
/// `cargo metadata --offline --format-version 1 > /dev/null` in `fuzz/`
/// (on its nightly, which `fuzz/rust-toolchain.toml` selects). Cargo
/// adds the fuzz-only packages (`arbitrary`, `libfuzzer-sys`, the fuzz
/// package itself), drops what a fuzz build never compiles, and keeps
/// every shared version; check the fuzz-only versions in the diff.
/// (`cargo update -p mandala-fuzz`, the recipe this said before, fails
/// on the copied lockfile: the root lockfile has no `mandala-fuzz` for
/// `-p` to name.)
///
/// A lockfile that lags `fuzz/Cargo.toml` shows in neither file's text
/// when only a feature changed, so cargo is asked: `metadata --locked`,
/// offline. Where the fuzz crate's dependencies were never downloaded it
/// cannot answer, and that half is skipped with a note; CI's fuzz jobs
/// build with `--locked`.
#[test]
fn test_the_fuzz_lockfile_locks_what_the_workspace_locks() {
    check_the_fuzz_lockfile_is_current();

    let root = std::fs::read_to_string(repo_path("Cargo.lock")).unwrap();
    let fuzz = std::fs::read_to_string(repo_path("fuzz/Cargo.lock")).unwrap();
    let workspace = locked(&root);
    let shared = locked(&fuzz)
        .keys()
        .filter(|name| workspace.contains_key(*name))
        .count();
    assert!(
        shared >= 50,
        "precondition: the two lockfiles share packages ({shared})"
    );
    let drift = lock_drift(&root, &fuzz);
    assert!(
        drift.is_empty(),
        "fuzz/Cargo.lock has drifted from Cargo.lock:\n{}",
        drift.join("\n")
    );
    // Negative control: one shared package moved to another version.
    let version = locked(&fuzz)["serde_json"]
        .iter()
        .next()
        .map(|(version, _)| version.clone())
        .expect("precondition: both lockfiles lock serde_json");
    let moved = fuzz.replacen(
        &format!("name = \"serde_json\"\nversion = \"{version}\""),
        &format!("name = \"serde_json\"\nversion = \"{version}9\""),
        1,
    );
    assert_ne!(moved, fuzz, "precondition: the control edits the text");
    assert_eq!(lock_drift(&root, &moved).len(), 1, "a moved version is drift");

    // The closure: every package baumhard's build reaches is locked, as
    // the workspace locks it.
    let dev_only = path_package_dev_only();
    let baumhard = &dev_only["baumhard"];
    assert!(
        baumhard.contains("criterion") && !baumhard.contains("serde"),
        "precondition: the dev-only dependencies are read ({baumhard:?})"
    );
    assert!(
        dev_only.contains_key("workspace-hack"),
        "precondition: every member's manifest is read ({:?})",
        dev_only.keys().collect::<Vec<_>>()
    );
    assert!(
        dev_only.get("cosmic-text").is_some_and(BTreeSet::is_empty),
        "precondition: the patched path package is read, with no dev-only names ({:?})",
        dev_only.keys().collect::<Vec<_>>()
    );
    let problems = fuzz_lock_problems(&root, &fuzz, &dev_only);
    assert!(
        problems.is_empty(),
        "fuzz/Cargo.lock does not lock baumhard's build as Cargo.lock does:\n{}",
        problems.join("\n")
    );
    let (direct, closure) = lock_closure(&fuzz, "baumhard", baumhard).unwrap();
    assert!(
        direct.iter().any(|(name, _, _)| name == "path-slash") && closure.len() >= 50,
        "precondition: baumhard's closure is walked ({} direct, {} in all)",
        direct.len(),
        closure.len()
    );
    // Negative controls, each of which the shared-package check above
    // passes. A direct dependency's table deleted:
    let table = |text: &str, name: &str| {
        let start = text
            .find(&format!("[[package]]\nname = \"{name}\"\n"))
            .unwrap_or_else(|| panic!("precondition: the lockfile locks {name}"));
        let end = text[start + 1..]
            .find("[[package]]")
            .map_or(text.len(), |at| start + 1 + at);
        (start, end)
    };
    let (start, end) = table(&fuzz, "path-slash");
    let deleted = format!("{}{}", &fuzz[..start], &fuzz[end..]);
    assert!(
        lock_drift(&root, &deleted).is_empty(),
        "precondition: the shared check misses it"
    );
    let found = fuzz_lock_problems(&root, &deleted, &dev_only);
    assert!(
        found.len() == 1 && found[0].contains("`path-slash` names 0 locked packages"),
        "a deleted table is found: {found:?}"
    );
    // A dependency baumhard gained that the fuzz lockfile never added:
    // its table and its entry in baumhard's list both absent.
    let (start, end) = table(&deleted, "baumhard");
    let entry = deleted[start..end].replacen(" \"path-slash\",\n", "", 1);
    assert_ne!(
        entry,
        deleted[start..end],
        "precondition: the control edits baumhard's list"
    );
    let never = format!("{}{entry}{}", &deleted[..start], &deleted[end..]);
    assert!(
        lock_drift(&root, &never).is_empty(),
        "precondition: the shared check misses it"
    );
    let found = fuzz_lock_problems(&root, &never, &dev_only);
    assert!(
        found
            .iter()
            .any(|problem| problem.starts_with("baumhard depends on path-slash")
                && problem.ends_with("in Cargo.lock alone")),
        "a dependency never added is found: {found:?}"
    );
    // A member of baumhard's build whose manifest dropped a dependency
    // the fuzz lockfile still lists — V1-C3's `workspace-hack`, which
    // lost `regex`: every package stays locked at its version, so both
    // checks above pass, and `cargo fuzz --locked` refuses to build.
    let (start, end) = table(&fuzz, "workspace-hack");
    let hack = &fuzz[start..end];
    let first = hack
        .split_once("dependencies = [\n")
        .map(|(head, _)| head.len() + "dependencies = [\n".len())
        .expect("precondition: workspace-hack lists dependencies");
    let stale = format!(
        "{}{} \"path-slash\",\n{}{}",
        &fuzz[..start],
        &hack[..first],
        &hack[first..],
        &fuzz[end..]
    );
    assert!(
        lock_drift(&root, &stale).is_empty(),
        "precondition: the shared check misses it"
    );
    let found = fuzz_lock_problems(&root, &stale, &dev_only);
    assert!(
        found.len() == 1
            && found[0].starts_with("workspace-hack depends on path-slash")
            && found[0].ends_with("in fuzz/Cargo.lock alone"),
        "a stale edge of a member is found: {found:?}"
    );
}

/// Every path package's dev-only dependency names, by package name.
/// A workspace member's are each `Cargo.toml` under `lib/` and
/// `crates/`, read for its `[package]` name and
/// [`dev_only_dependencies`]. A package the root manifest's
/// `[patch.crates-io]` takes from a path (`vendor/cosmic-text`, V1-B14)
/// is no member, so neither lockfile locks a dev-dependency of it: its
/// set is empty, keyed by the name its own manifest declares.
fn path_package_dev_only() -> BTreeMap<String, BTreeSet<String>> {
    let mut out = BTreeMap::new();
    for dir in ["lib", "crates"] {
        let root = repo_path(dir);
        for entry in std::fs::read_dir(&root).expect("the member directories list") {
            let manifest = entry.expect("an entry").path().join("Cargo.toml");
            let Ok(text) = std::fs::read_to_string(&manifest) else { continue };
            out.insert(package_name(&text, &manifest), dev_only_dependencies(&text));
        }
    }
    for dir in
        patched_paths(&std::fs::read_to_string(repo_path("Cargo.toml")).expect("the root manifest reads"))
    {
        let manifest = repo_path(&dir).join("Cargo.toml");
        let text =
            std::fs::read_to_string(&manifest).unwrap_or_else(|e| panic!("{}: {e}", manifest.display()));
        out.insert(package_name(&text, &manifest), BTreeSet::new());
    }
    out
}

/// The `[package]` name a manifest declares; `manifest` is where it was
/// read from, for the panic when it declares none.
fn package_name(text: &str, manifest: &std::path::Path) -> String {
    text.split("[package]")
        .nth(1)
        .and_then(|package| {
            package.lines().find_map(|line| {
                line.trim()
                    .strip_prefix("name = \"")
                    .and_then(|rest| rest.strip_suffix('"'))
            })
        })
        .unwrap_or_else(|| panic!("{} names its package", manifest.display()))
        .to_string()
}

/// Where each package this repository holds lives, by package name, as
/// a directory relative to the repository root: the workspace members
/// under `lib/` and `crates/`, the paths the root manifest's
/// `[patch.crates-io]` names, and `fuzz/` itself.
fn path_package_dirs() -> BTreeMap<String, String> {
    let mut dirs = vec!["fuzz".to_string()];
    for parent in ["lib", "crates"] {
        for entry in std::fs::read_dir(repo_path(parent)).expect("the member directories list") {
            let name = entry.expect("an entry").file_name();
            dirs.push(format!("{parent}/{}", name.to_string_lossy()));
        }
    }
    dirs.extend(patched_paths(
        &std::fs::read_to_string(repo_path("Cargo.toml")).expect("the root manifest reads"),
    ));
    dirs.into_iter()
        .filter_map(|dir| {
            let manifest = repo_path(&dir).join("Cargo.toml");
            let text = std::fs::read_to_string(&manifest).ok()?;
            Some((package_name(&text, &manifest), dir))
        })
        .collect()
}

/// The entries of a workflow's one `paths:` filter, unquoted.
fn workflow_paths(workflow: &str) -> Vec<String> {
    workflow
        .lines()
        .skip_while(|line| line.trim() != "paths:")
        .skip(1)
        .map_while(|line| line.trim().strip_prefix("- "))
        .map(|entry| entry.trim_matches('"').to_string())
        .collect()
}

/// Each of `packages` whose source no entry of `filter` covers, named
/// with its directory: a package whose code could change without the
/// filter seeing it. The source is covered by the whole directory
/// (`<dir>/**`) or by its `src/` (`<dir>/src/**`); an entry for a
/// manifest or a build script alone is not enough. A package with no
/// known directory is named as such.
fn unwatched(packages: &BTreeSet<String>, dirs: &BTreeMap<String, String>, filter: &[String]) -> Vec<String> {
    packages
        .iter()
        .filter_map(|name| match dirs.get(name) {
            None => Some(format!("{name}: no directory in this repository declares it")),
            Some(dir) => {
                let covers =
                    |entry: &String| *entry == format!("{dir}/**") || *entry == format!("{dir}/src/**");
                (!filter.iter().any(covers))
                    .then(|| format!("{name}: neither `{dir}/**` nor `{dir}/src/**` is in the filter"))
            }
        })
        .collect()
}

/// **The fuzz workflow's paths filter sees every package its build
/// takes from this repository.** Those are the packages
/// `fuzz/Cargo.lock` lists with no `source`; a change to one that the
/// filter of `.github/workflows/fuzz.yml` does not name would run no
/// smoke. The vendored cosmic-text and the workspace-hack were missed
/// that way until #357.
///
/// Controls: an entry taken out of the workflow's filter fails this,
/// naming the package, and so does one narrowed to less than the
/// source (`lib/baumhard/src/**` gone with the manifest and the build
/// script still listed; `lib/guarded_file/**` narrowed to its
/// `Cargo.toml`); the last assertion holds the same on the filter as
/// read, less its `vendor/` entries, so a check that sees no gap
/// anywhere cannot pass.
#[test]
fn test_the_fuzz_workflow_watches_every_path_package_of_its_lockfile() {
    let lock = std::fs::read_to_string(repo_path("fuzz/Cargo.lock")).expect("fuzz/Cargo.lock reads");
    let packages: BTreeSet<String> = locked(&lock)
        .into_iter()
        .filter(|(_, locks)| locks.iter().any(|(_, source)| source.is_none()))
        .map(|(name, _)| name)
        .collect();
    assert!(
        packages.contains("baumhard")
            && packages.contains("mandala-fuzz")
            && packages.contains("cosmic-text"),
        "precondition: the lockfile's path packages are read ({packages:?})"
    );
    let workflow =
        std::fs::read_to_string(repo_path(".github/workflows/fuzz.yml")).expect("the fuzz workflow reads");
    let filter = workflow_paths(&workflow);
    assert!(
        filter.iter().any(|entry| entry == "fuzz/**"),
        "precondition: the workflow's paths filter is read ({filter:?})"
    );
    let dirs = path_package_dirs();
    assert_eq!(
        unwatched(&packages, &dirs, &filter),
        Vec::<String>::new(),
        "fuzz.yml's `paths:` misses a package its build reads"
    );
    let without_vendor: Vec<String> = filter
        .iter()
        .filter(|entry| !entry.starts_with("vendor/"))
        .cloned()
        .collect();
    assert_eq!(
        unwatched(&packages, &dirs, &without_vendor),
        vec![
            "cosmic-text: neither `vendor/cosmic-text/**` nor `vendor/cosmic-text/src/**` is in the filter"
                .to_string()
        ],
        "a filter that misses one is caught, and only that one"
    );
}

/// The paths of the root manifest's `[patch.crates-io]` entries, as
/// written there (relative to the repository root). The table's header
/// is matched as a whole line: the manifest names it in a comment above
/// it too.
fn patched_paths(manifest: &str) -> Vec<String> {
    manifest
        .lines()
        .skip_while(|line| line.trim() != "[patch.crates-io]")
        .skip(1)
        .take_while(|line| !line.trim_start().starts_with('['))
        .filter_map(|line| {
            let (_, rest) = line.split_once("path = \"")?;
            Some(rest.split_once('"')?.0.to_string())
        })
        .collect()
}

/// `scripts/fuzz.sh`'s `-max_len` for each target, from its
/// `<target>) MAX_LEN=<n> ;;` arms.
fn max_lens(script: &str) -> BTreeMap<String, usize> {
    script
        .lines()
        .filter_map(|line| {
            let (target, rest) = line.trim().split_once(") MAX_LEN=")?;
            let length = rest.strip_suffix(" ;;")?.parse().ok()?;
            Some((target.to_string(), length))
        })
        .collect()
}

/// The directories `scripts/fuzz.sh` reads as `target`'s corpus besides
/// `fuzz/corpus/` (written by the run) and `fuzz/seeds/<target>`: the
/// quoted `lib/` paths of the `CORPORA+=(` lines under each `case` arm
/// whose pattern matches `target`, and whether such an arm links the
/// repository's `maps/*.mandala.json`.
fn script_corpora(script: &str, target: &str) -> (Vec<String>, bool) {
    let mut arm: Option<String> = None;
    let mut dirs = Vec::new();
    let mut maps = false;
    for line in script.lines() {
        let trimmed = line.trim();
        if let Some(pattern) = trimmed.strip_suffix(')') {
            let is_arm = !pattern.is_empty()
                && pattern
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c == '_' || c == '*');
            if is_arm {
                arm = Some(pattern.to_string());
                continue;
            }
        }
        let matches = arm
            .as_deref()
            .is_some_and(|pattern| match pattern.strip_suffix('*') {
                Some(prefix) => target.starts_with(prefix),
                None => pattern == target,
            });
        if !matches {
            continue;
        }
        if trimmed.starts_with("CORPORA+=(") {
            dirs.extend(
                trimmed
                    .split('"')
                    .filter(|part| part.starts_with("lib/"))
                    .map(str::to_string),
            );
        }
        maps |= trimmed.contains("maps/*.mandala.json");
    }
    (dirs, maps)
}

/// Every input `scripts/fuzz.sh` feeds a target fits that target's
/// `-max_len`: libFuzzer cuts a longer one to the ceiling without a
/// word, so a seed past it would be read as some other, truncated input
/// (review of #293, optional item i).
#[test]
fn test_every_fuzz_input_fits_its_targets_max_len() {
    let script = std::fs::read_to_string(repo_path("scripts/fuzz.sh")).unwrap();
    let lengths = max_lens(&script);
    assert_eq!(
        lengths.keys().cloned().collect::<BTreeSet<String>>(),
        target_names(),
        "scripts/fuzz.sh sets a -max_len for exactly the targets"
    );
    let mut longest = 0;
    for name in &target_names() {
        let name = name.as_str();
        let ceiling = lengths[name];
        let (dirs, maps) = script_corpora(&script, name);
        if name.starts_with("load_") {
            assert!(
                dirs.len() == 2 && maps,
                "precondition: {name} reads the fixtures, the findings and the maps ({dirs:?}, {maps})"
            );
        }
        let mut inputs = files(&repo_path("fuzz/seeds").join(name));
        for dir in &dirs {
            inputs.extend(files(&repo_path(dir)));
        }
        let map_dir = repo_path("maps");
        if maps && map_dir.is_dir() {
            inputs.extend(
                files(&map_dir)
                    .into_iter()
                    .filter(|(file, _)| file.ends_with(".mandala.json")),
            );
        }
        for (file, bytes) in &inputs {
            longest = longest.max(bytes.len());
            assert!(
                bytes.len() <= ceiling,
                "{name}: {file} is {} bytes, past its -max_len of {ceiling}",
                bytes.len()
            );
        }
    }
    assert!(
        longest > 32_768,
        "precondition: the deep-chain seeds are read ({longest} bytes the longest)"
    );
}
