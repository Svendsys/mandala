// SPDX-License-Identifier: MPL-2.0

//! Declarative mutator-tree DSL.
//!
//! A [`MutatorNode`](crate::engine::builder::MutatorNode) is a serde-friendly AST mirroring the four
//! [`Mutator`](crate::engine::mutator::Mutator) variants that carry
//! payloads and drive walks. [`build`](crate::engine::builder::build())
//! walks it recursively into a mutator tree, returning a
//! [`BuildError`](crate::engine::builder::BuildError) for an AST no
//! mutator tree can express. An authored mutator is a `MutatorNode`.

mod ast;
mod build;

pub use ast::{InstructionSpec, MutatorNode};
pub use build::{build, BuildError};
