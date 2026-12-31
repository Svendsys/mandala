// SPDX-License-Identifier: MPL-2.0

//! The walker that turns a [`MutatorNode`] into a concrete
//! [`MutatorTree<E, M>`], refusing an AST that cannot mean anything
//! with a [`BuildError`] rather than a panic.

use crate::arena::NodeId;
use crate::engine::element::TreeElement;
use crate::engine::key::BranchKey;
use crate::engine::mutation::Mutation;
use crate::engine::mutator::Mutator;
use crate::engine::tree::{MutatorTree, Placement, TreeError};
use std::fmt;

use super::ast::{InstructionSpec, MutatorNode};

/// Why [`build`] refused an AST. Neither variant depends on the target
/// tree, so an AST that builds once builds every time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuildError {
    /// An [`InstructionSpec::SpatialDescend`] for an element type whose
    /// [`SPATIAL`](TreeElement::SPATIAL) is `false`. Refused here so
    /// the walker never meets one.
    SpatialOnNonSpatial,
    /// The mutator tree refused an insertion. The builder inserts only
    /// under nodes it has just created, so this names a defect in the
    /// builder rather than in the AST.
    Tree(TreeError),
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BuildError::SpatialOnNonSpatial => {
                f.write_str("SpatialDescend on an element type without spatial bounds")
            }
            BuildError::Tree(e) => write!(f, "the mutator tree refused an insertion: {e}"),
        }
    }
}

/// Build a [`MutatorTree<E, M>`] from `node`, which becomes the tree's
/// root. Every child is inserted in key order
/// ([`MutatorTree::insert_child`] with [`Placement::Last`]), so the
/// tree holds the sorted-children invariant whatever order the AST
/// declares its children in; children with equal keys keep their
/// declaration order.
///
/// Errors: the [`BuildError`] met first anywhere in the AST; no partial
/// tree is returned.
///
/// Cost: O(nodes), plus the sibling scan of each sorted insert — none
/// for children declared in ascending key order.
pub fn build<E, M>(node: &MutatorNode<E, M>) -> Result<MutatorTree<E, M>, BuildError>
where
    E: TreeElement,
    M: Mutation<E>,
{
    let mut mt = MutatorTree::new_with(materialize_node(node)?);
    let root = mt.root();
    append_children(node, root, &mut mt)?;
    Ok(mt)
}

/// The mutator `node` stands for, without its children.
fn materialize_node<E, M>(node: &MutatorNode<E, M>) -> Result<Mutator<E, M>, BuildError>
where
    E: TreeElement,
    M: Mutation<E>,
{
    Ok(match node {
        MutatorNode::Void { kind, channel, .. } => Mutator::new_void(BranchKey::new(*kind, *channel)),
        MutatorNode::Single {
            kind,
            channel,
            mutation,
        } => Mutator::new(mutation.clone(), BranchKey::new(*kind, *channel)),
        MutatorNode::Macro {
            kind,
            channel,
            mutations,
            ..
        } => Mutator::new_macro(mutations.clone(), BranchKey::new(*kind, *channel)),
        MutatorNode::Instruction {
            kind,
            channel,
            instruction,
            mutation,
            ..
        } => {
            if matches!(instruction, InstructionSpec::SpatialDescend(_)) && !E::SPATIAL {
                return Err(BuildError::SpatialOnNonSpatial);
            }
            Mutator::Instruction {
                key: BranchKey::new(*kind, *channel),
                instruction: instruction.clone().into_instruction(),
                mutation: mutation.clone(),
            }
        }
    })
}

/// Insert the subtrees of `node`'s children under `parent` in key
/// order, each after any sibling with an equal key — so equal keys keep
/// their declaration order.
fn append_children<E, M>(
    node: &MutatorNode<E, M>,
    parent: NodeId,
    mt: &mut MutatorTree<E, M>,
) -> Result<(), BuildError>
where
    E: TreeElement,
    M: Mutation<E>,
{
    let children = match node {
        MutatorNode::Void { children, .. }
        | MutatorNode::Macro { children, .. }
        | MutatorNode::Instruction { children, .. } => children.as_slice(),
        MutatorNode::Single { .. } => &[],
    };
    for child in children {
        let id = mt
            .insert_child(parent, materialize_node(child)?, Placement::Last)
            .map_err(BuildError::Tree)?;
        append_children(child, id, mt)?;
    }
    Ok(())
}
