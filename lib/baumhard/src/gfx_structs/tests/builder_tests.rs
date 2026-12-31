// SPDX-License-Identifier: MPL-2.0

//! Pure-data tests for the [builder](crate::engine::builder) over the
//! glyph instantiation. The `BuildError` paths an element type with
//! no geometry takes live in `engine::tests::builder_tests`.
//!
//! Follows the `do_*()` / `test_*()` split (§T2.2): every `do_*` body
//! has a bench entry in `benches/test_bench.rs`.

use crate::core::primitives::Discriminated;
use crate::engine::builder::{build, BuildError, InstructionSpec, MutatorNode};
use crate::engine::element::TreeElement;
use crate::engine::mutator::{Instruction, MutatorType};
use crate::engine::predicate::Predicate;
use crate::gfx_structs::area::GlyphAreaCommand;
use crate::gfx_structs::element::GfxElement;
use crate::gfx_structs::mutator::{GfxMutation, GfxMutator};

/// The AST over the glyph instantiation.
type Node = MutatorNode<GfxElement, GfxMutation>;

// =============================================================
// Tree shapes.
// =============================================================

#[test]
fn test_void_root_with_no_children() {
    do_void_root_with_no_children();
}

/// Tree rooted at a `Void` with no children produces an empty root.
pub fn do_void_root_with_no_children() {
    let node: Node = MutatorNode::Void {
        kind: (),
        channel: 42,
        children: vec![],
    };
    let mt = build(&node).unwrap();
    let root = mt.arena().get(mt.root()).unwrap().get();
    assert!(matches!(root, GfxMutator::Void { key } if key.channel == 42));
    assert_eq!(mt.root().children(mt.arena()).count(), 0);
}

#[test]
fn test_single_as_tree_root_carries_its_mutation() {
    do_single_as_tree_root_carries_its_mutation();
}

/// A `Single` can sit at the tree root, and builds with its channel and
/// its mutation.
pub fn do_single_as_tree_root_carries_its_mutation() {
    let nudge = GfxMutation::area_command(GlyphAreaCommand::NudgeRight(1.0));
    let node: Node = MutatorNode::Single {
        kind: (),
        channel: 7,
        mutation: nudge.clone(),
    };
    let mt = build(&node).unwrap();
    match mt.arena().get(mt.root()).unwrap().get() {
        GfxMutator::Single { key, mutation } => {
            assert_eq!(key.channel, 7);
            assert_eq!(*mutation, nudge);
        }
        other => panic!("expected Single, got {other:?}"),
    }
}

#[test]
fn test_instruction_with_children_mirrors_scope_topology() {
    do_instruction_with_children_mirrors_scope_topology();
}

/// `Instruction` with children mirrors the `SelfAndDescendants`
/// scope-topology shape: the root Instruction wraps one Macro child.
/// The walker descends into Instruction children the same way it
/// descends into Void children.
pub fn do_instruction_with_children_mirrors_scope_topology() {
    let node: Node = MutatorNode::Instruction {
        kind: (),
        channel: 0,
        instruction: InstructionSpec::RepeatWhileAlwaysTrue,
        mutation: None,
        children: vec![MutatorNode::Macro {
            kind: (),
            channel: 0,
            mutations: vec![GfxMutation::area_command(GlyphAreaCommand::NudgeRight(1.0))],
            children: vec![],
        }],
    };
    let mt = build(&node).unwrap();
    let root = mt.arena().get(mt.root()).unwrap().get();
    assert!(matches!(root.variant(), MutatorType::Instruction));
    assert!(
        matches!(root, GfxMutator::Instruction { mutation: None, .. }),
        "an Instruction without a mutation builds with no payload"
    );
    let child_ids: Vec<_> = mt.root().children(mt.arena()).collect();
    assert_eq!(child_ids.len(), 1);
    let child = mt.arena().get(child_ids[0]).unwrap().get();
    assert!(matches!(child.variant(), MutatorType::Macro));
}

#[test]
fn test_instruction_spec_repeat_while_always_true_materializes_predicate() {
    do_instruction_spec_repeat_while_always_true_materializes_predicate();
}

/// `InstructionSpec::RepeatWhileAlwaysTrue` materializes to a real
/// `Instruction::RepeatWhile(always_true())` without needing the
/// consumer to spell the predicate out.
pub fn do_instruction_spec_repeat_while_always_true_materializes_predicate() {
    let node: Node = MutatorNode::Instruction {
        kind: (),
        channel: 5,
        instruction: InstructionSpec::RepeatWhileAlwaysTrue,
        mutation: None,
        children: vec![],
    };
    let mt = build(&node).unwrap();
    match mt.arena().get(mt.root()).unwrap().get() {
        GfxMutator::Instruction {
            instruction: Instruction::RepeatWhile(predicate),
            key,
            ..
        } => {
            assert_eq!(key.channel, 5);
            assert!(predicate.always_match);
        }
        other => panic!("expected Instruction::RepeatWhile, got {other:?}"),
    }
}

#[test]
fn test_instruction_spec_spatial_descend_carries_its_point() {
    do_instruction_spec_spatial_descend_carries_its_point();
}

/// `InstructionSpec::SpatialDescend` carries its point through to
/// `Instruction::SpatialDescend` for the glyph instantiation, which is
/// spatial. (Its refusal for a non-spatial element type, from the same
/// JSON, is `test_spatial_descend_builds_only_for_a_spatial_element`.)
pub fn do_instruction_spec_spatial_descend_carries_its_point() {
    use crate::util::ordered_vec2::OrderedVec2;
    let node: Node = MutatorNode::Instruction {
        kind: (),
        channel: 0,
        instruction: InstructionSpec::SpatialDescend(OrderedVec2::new_f32(3.0, 4.0)),
        mutation: None,
        children: vec![],
    };
    let mt = build(&node).unwrap();
    match mt.arena().get(mt.root()).unwrap().get() {
        GfxMutator::Instruction {
            instruction: Instruction::SpatialDescend(point),
            ..
        } => assert_eq!(*point, OrderedVec2::new_f32(3.0, 4.0)),
        other => panic!("expected Instruction::SpatialDescend, got {other:?}"),
    }
}

// =============================================================
// Refused shapes — every AST no mutator tree can express is a
// `BuildError`, never a panic: these ASTs arrive from JSON (custom
// mutations in a map, widget specs), and the build runs on an
// interactive path. Each refusal is paired with its control — the
// nearest shape that does build — so the error is pinned to the
// shape and not to the fixture.
// =============================================================

#[test]
fn test_spatial_descend_builds_only_for_a_spatial_element() {
    do_spatial_descend_builds_only_for_a_spatial_element();
}

/// The engine refuses `SpatialDescend` for an element type with no
/// geometry when the mutator tree is built, so its walker never meets
/// one. The **same JSON**, but for the `kind` each element type names
/// its kinds with, builds for the glyph instantiation, which is
/// spatial — the negative control that pins the refusal to the
/// element type and not to the AST.
pub fn do_spatial_descend_builds_only_for_a_spatial_element() {
    use crate::engine::tests::test_element::{TestElement, TestMutation};
    let src = |kind: &str| {
        format!(
            r#"{{
                "Instruction": {{
                    "kind": {kind},
                    "channel": 0,
                    "instruction": {{ "SpatialDescend": {{ "x": 1.0, "y": 2.0 }} }}
                }}
            }}"#
        )
    };
    // Checked at compile time: the precondition is a property of the
    // two types, not of a value.
    const {
        assert!(
            !TestElement::SPATIAL && GfxElement::SPATIAL,
            "precondition: the two element types differ"
        )
    };

    let for_test: MutatorNode<TestElement, TestMutation> =
        serde_json::from_str(&src(r#""Plain""#)).expect("parse for TestElement");
    assert_eq!(build(&for_test).err(), Some(BuildError::SpatialOnNonSpatial));

    let for_glyph: Node = serde_json::from_str(&src("null")).expect("parse for GfxElement");
    let mt = build(&for_glyph).expect("the same AST builds for a spatial element");
    assert!(matches!(
        mt.arena().get(mt.root()).unwrap().get(),
        GfxMutator::Instruction {
            instruction: Instruction::SpatialDescend(_),
            ..
        }
    ));
}

// =============================================================
// JSON roundtrip — the AST's load-bearing purpose is deserializing
// from JSON (a map's edits, future user scripts). Drift in serde
// renames / variant shapes must surface here rather than when a map
// is read.
// =============================================================

#[test]
fn test_json_instruction_mutation_defaults_to_none() {
    do_json_instruction_mutation_defaults_to_none();
}

/// `Instruction.mutation` defaults to `None` when
/// omitted — scope-topology shapes (RepeatWhile over descendants)
/// don't need an explicit mutation payload on the instruction node
/// itself, and we want the JSON to reflect that.
pub fn do_json_instruction_mutation_defaults_to_none() {
    let src = r#"{
        "Instruction": {
            "kind": null, "channel": 0,
            "instruction": "RepeatWhileAlwaysTrue"
        }
    }"#;
    let node: Node = serde_json::from_str(src).expect("parse MutatorNode");
    let MutatorNode::Instruction { mutation, .. } = node else {
        panic!("expected Instruction");
    };
    assert!(mutation.is_none());
}

#[test]
fn test_json_instruction_spec_map_children_materializes_correctly() {
    do_json_instruction_spec_map_children_materializes_correctly();
}

/// `InstructionSpec::MapChildren` round-trips through JSON and
/// materializes to `Instruction::MapChildren` via
/// `into_instruction`. Guards the seam authors rely on when
/// declaring MapChildren-shaped mutators in JSON.
pub fn do_json_instruction_spec_map_children_materializes_correctly() {
    let src = r#"{
        "Instruction": {
            "kind": null, "channel": 3,
            "instruction": "MapChildren"
        }
    }"#;
    let node: Node = serde_json::from_str(src).expect("parse MutatorNode");
    let MutatorNode::Instruction {
        channel, instruction, ..
    } = node
    else {
        panic!("expected Instruction");
    };
    assert_eq!(channel, 3);
    // Materialize the InstructionSpec into a concrete Instruction and
    // verify the variant pairs with the walker primitive.
    let inst = instruction.clone().into_instruction();
    assert!(matches!(inst, Instruction::MapChildren));
}

// =============================================================
// Full serialize <-> deserialize round-trips — catches accidental
// serde field renames / shape drift that a one-way parse test
// would miss (parse-only tests can't see a serialize-side rename
// until a downstream consumer trips on it).
// =============================================================

/// Helper: round-trip a MutatorNode through serde_json and assert
/// the result parses back to a structurally identical value. Uses
/// `serde_json::Value` for comparison so field-order drift doesn't
/// spuriously fail.
fn assert_mutator_node_json_round_trips(node: &Node) {
    let first = serde_json::to_string(node).expect("first serialize");
    let reparsed: Node = serde_json::from_str(&first).expect("reparse");
    let second = serde_json::to_string(&reparsed).expect("second serialize");
    let v1: serde_json::Value = serde_json::from_str(&first).unwrap();
    let v2: serde_json::Value = serde_json::from_str(&second).unwrap();
    assert_eq!(v1, v2, "MutatorNode JSON drifted across round-trip");
}

#[test]
fn test_json_round_trip_macro_with_literal_mutations_preserves_shape() {
    do_json_round_trip_macro_with_literal_mutations_preserves_shape();
}

pub fn do_json_round_trip_macro_with_literal_mutations_preserves_shape() {
    // The pure-data shape that scope::self_only produces — a Macro
    // on channel 0 carrying its mutations.
    let node = MutatorNode::Macro {
        kind: (),
        channel: 0,
        mutations: vec![
            GfxMutation::area_command(GlyphAreaCommand::NudgeRight(3.0)),
            GfxMutation::area_command(GlyphAreaCommand::GrowFont(1.5)),
        ],
        children: vec![],
    };
    assert_mutator_node_json_round_trips(&node);
}

#[test]
fn test_json_round_trip_instruction_map_children_preserves_shape() {
    do_json_round_trip_instruction_map_children_preserves_shape();
}

pub fn do_json_round_trip_instruction_map_children_preserves_shape() {
    let node = MutatorNode::Instruction {
        kind: (),
        channel: 7,
        instruction: InstructionSpec::MapChildren,
        mutation: None,
        children: vec![MutatorNode::Single {
            kind: (),
            channel: 3,
            mutation: GfxMutation::area_command(GlyphAreaCommand::NudgeRight(1.0)),
        }],
    };
    assert_mutator_node_json_round_trips(&node);
}

#[test]
fn test_json_round_trip_repeat_while_predicate_preserves_shape() {
    do_json_round_trip_repeat_while_predicate_preserves_shape();
}

/// `Predicate<GfxElement>` survives the AST's JSON round-trip with its
/// glyph field vocabulary — the element type fixes what a predicate's
/// fields mean, and the AST carries them verbatim.
pub fn do_json_round_trip_repeat_while_predicate_preserves_shape() {
    use crate::engine::predicate::Comparator;
    use crate::gfx_structs::element::GfxElementField;
    let node: Node = MutatorNode::Instruction {
        kind: (),
        channel: 0,
        instruction: InstructionSpec::RepeatWhile(Predicate {
            fields: vec![(GfxElementField::Channel(4), Comparator::equals())],
            always_match: false,
        }),
        mutation: None,
        children: vec![],
    };
    assert_mutator_node_json_round_trips(&node);
}
