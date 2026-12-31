// SPDX-License-Identifier: MPL-2.0

//! Typed AST for the mutator-tree DSL. The variants here are what
//! [`build`](super::build()) walks to produce a
//! [`MutatorTree<E, M>`](crate::engine::tree::MutatorTree) ready for
//! `apply_to`. The AST is generic over the element type `E`, which fixes
//! the predicate vocabulary, and the payload `M`, which fixes the
//! mutations — so one JSON authoring surface serves every
//! instantiation, and the element type is fixed by where the AST is
//! used, never guessed. See `super` for the high-level
//! tour and CONVENTIONS §B2 for why the tree mutates rather than
//! rebuilds.

use crate::engine::element::TreeElement;
use crate::engine::mutation::Mutation;
use crate::engine::mutator::Instruction;
use crate::engine::predicate::Predicate;
use crate::util::ordered_vec2::OrderedVec2;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// One node in the mutator-tree DSL. Variants map 1:1 to
/// [`Mutator`](crate::engine::mutator::Mutator) constructors.
///
/// Every variant carries the `kind` half of the
/// [key](crate::engine::key::BranchKey) its mutator routes on, beside
/// the channel half: a node's `kind` and `channel` together are its
/// key. Both are required in JSON; for an element type whose kind is
/// `()` — the glyph trees — `kind` is written `null`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(bound(serialize = "M: Serialize", deserialize = "M: DeserializeOwned"))]
pub enum MutatorNode<E: TreeElement, M: Mutation<E>> {
    /// `Mutator::Void` — no mutation, just structural grouping.
    /// Children are inserted in key order, equal keys in declaration
    /// order.
    Void {
        /// The kind half of the routing key.
        kind: E::Kind,
        /// The channel half of the routing key. The walker descends
        /// only where a target's key matches.
        channel: usize,
        /// Inner mutator nodes inserted in key order under
        /// this grouping. Empty by default so a bare structural
        /// `Void` need not declare an empty list.
        #[serde(default)]
        children: Vec<MutatorNode<E, M>>,
    },
    /// `Mutator::Single` — one mutation on one channel.
    Single {
        /// The kind half of the routing key.
        kind: E::Kind,
        /// The channel half of the routing key.
        channel: usize,
        /// The mutation applied to the matched target.
        mutation: M,
    },
    /// `Mutator::Macro` — flat batch of mutations on one channel.
    /// Macros can't nest their own mutation list — that's
    /// mutation-level nesting, which this AST doesn't model.
    /// `children` lets a Macro carry child mutator nodes in the
    /// arena (for the `SelfAndDescendants` scope shape: Macro at root
    /// applies to the anchor, with an `Instruction(RepeatWhile)`
    /// child walking descendants). Defaults to empty so the overwhelming
    /// "flat Macro" case stays terse.
    Macro {
        /// The kind half of the routing key.
        kind: E::Kind,
        /// The channel half of the routing key, for the whole macro
        /// batch.
        channel: usize,
        /// The mutations, applied to the matched target in order.
        mutations: Vec<M>,
        /// Optional inner nodes expanded after the macro. The
        /// `SelfAndDescendants` shape uses one
        /// `Instruction(RepeatWhile)` child to walk descendants.
        /// Empty default keeps the common flat-Macro case terse.
        #[serde(default)]
        children: Vec<MutatorNode<E, M>>,
    },
    /// `Mutator::Instruction` — recursive evaluation driver
    /// (`RepeatWhile` etc.) wrapping inner children.
    Instruction {
        /// The kind half of the routing key.
        kind: E::Kind,
        /// The channel half of the routing key. The walker descends
        /// only where a target's key matches.
        channel: usize,
        /// Which `Instruction` variant drives the recursive walk
        /// (`RepeatWhile`, `SpatialDescend`, `MapChildren`).
        instruction: InstructionSpec<E>,
        /// Optional per-step mutation applied to the current
        /// target before descending. Defaults to `None`, so
        /// `Instruction` nodes that only drive walking need not carry
        /// a payload.
        #[serde(default)]
        mutation: Option<M>,
        /// Inner mutator nodes evaluated against each visited
        /// target during the walk. Empty default for terse JSON.
        #[serde(default)]
        children: Vec<MutatorNode<E, M>>,
    },
}

/// Serializable shadow of [`Instruction`].
///
/// The variants are intentionally 1:1 with [`Instruction`] except for
/// `RepeatWhileAlwaysTrue`, which is sugar: it serializes as a plain
/// named variant instead of forcing every JSON author to write out a
/// full always-true [`Predicate`]. The seam is preserved — a later
/// format revision can collapse the sugar into a serde alias without
/// breaking existing documents.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(bound = "")]
#[non_exhaustive]
pub enum InstructionSpec<E: TreeElement> {
    /// `Instruction::RepeatWhile(Predicate::always_true())`.
    RepeatWhileAlwaysTrue,
    /// `Instruction::RepeatWhile(predicate)`.
    RepeatWhile(Predicate<E>),
    /// `Instruction::SpatialDescend(point)`. Refused by
    /// [`build`](super::build()) for an element type that is not
    /// [`SPATIAL`](crate::engine::element::TreeElement::SPATIAL).
    SpatialDescend(OrderedVec2),
    /// `Instruction::MapChildren` — unit variant, no payload. Pairs
    /// this instruction node's mutator children with the current
    /// target's children by sibling position (zip), independent of
    /// key. The opt-in alternative to key-based alignment for
    /// per-index targeting.
    MapChildren,
}

impl<E: TreeElement> InstructionSpec<E> {
    /// The [`Instruction`] this spec stands for. O(1); moves the
    /// predicate of a `RepeatWhile`.
    pub fn into_instruction(self) -> Instruction<E> {
        match self {
            InstructionSpec::RepeatWhileAlwaysTrue => Instruction::RepeatWhile(Predicate::always_true()),
            InstructionSpec::RepeatWhile(p) => Instruction::RepeatWhile(p),
            InstructionSpec::SpatialDescend(point) => Instruction::SpatialDescend(point),
            InstructionSpec::MapChildren => Instruction::MapChildren,
        }
    }
}
