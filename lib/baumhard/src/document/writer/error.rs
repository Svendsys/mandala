// SPDX-License-Identifier: MPL-2.0

//! [`ApplyError`]: why the writer refused a change. A refusal leaves the
//! document as it was, but for the one change D28 makes first: an
//! animated transaction open when the change arrived is finished and
//! committed before the change is tried.

use crate::document::mutation::error::MutationError;
use crate::document::writer::budget::write_over;
use crate::document::writer::{Budget, ChangeSource};
use std::fmt;

/// Why [`Document::apply`](crate::document::ids::Document::apply), a
/// transaction call or [`Document::begin`](crate::document::ids::Document::begin)
/// refused. Nothing of the refused change is applied: nothing was, or
/// everything that was is undone. An animated transaction that was open
/// when an `apply` or a `begin` arrived stays committed, since D28
/// finishes and commits it before the change is tried; a refused source
/// is refused before that.
#[derive(Clone, Debug, PartialEq)]
pub enum ApplyError {
    /// An interactive transaction is open — a text editor session, a
    /// drag or a resize, the color picker, a frame preview — and the
    /// change would cut across it (D28). The caller shows a short status
    /// message; the change is not queued.
    TransactionOpen,
    /// The transaction named is not the open one: it was committed,
    /// cancelled, cancelled by an undo or a redo, or fast-forwarded and
    /// committed when another change arrived during its animation.
    TransactionClosed,
    /// [`Document::stage_progress`](crate::document::ids::Document::stage_progress)
    /// on a transaction that is not animated.
    NotAnimated,
    /// A change declared a source no change may declare:
    /// [`ChangeSource::Undo`] and [`ChangeSource::Redo`] belong to the
    /// history's own moves, [`ChangeSource::Presentation`] to the
    /// presentation layer, which never enters the history.
    Source(ChangeSource),
    /// The request failed validation, before its walks or after them
    /// (`mutation::validate`, `validate_applied`), or one of its walks
    /// failed. Names the element and what is wrong with it.
    Invalid(MutationError),
    /// The request inserts a node, and no node id is left to issue: the
    /// counter has reached
    /// [`MAX_NODE_IDENT`](crate::document::bounds::MAX_NODE_IDENT). An id
    /// is never wrapped, saturated or issued twice.
    IdentSpaceExhausted {
        /// The highest id a node may carry.
        max: u32,
    },
    /// The change would leave the document needing more memory than this
    /// target allows ([`MAX_MAP_COST`](crate::document::format::MAX_MAP_COST),
    /// wasm32 only): the same limit a load is held to.
    ///
    /// The length of the file a save would write is not judged here:
    /// [`check_savable`](crate::document::format::check_savable) refuses
    /// one past [`MAX_MAP_BYTES`](crate::document::format::MAX_MAP_BYTES),
    /// and an accepted edit can in principle reach it. Counting it
    /// exactly at every edit would take a per-node cache of lengths beside
    /// the tree (rule 4) or a full serialization per edit (rule 5), and a
    /// document within this limit is far shorter in practice. Ruled so
    /// (R36 on #238, recorded on #230); the one exception to "a savable
    /// document stays savable" (R11).
    OverBudget {
        /// What the document would hold.
        budget: Budget,
        /// The most memory it may need, in bytes.
        max: u64,
    },
}

impl fmt::Display for ApplyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ApplyError::TransactionOpen => {
                f.write_str("another change is in progress; finish or cancel it first")
            }
            ApplyError::TransactionClosed => f.write_str("the change in progress has already ended"),
            ApplyError::NotAnimated => f.write_str("the change in progress is not an animation"),
            ApplyError::Source(source) => write!(f, "a change cannot declare the source {}", source.name()),
            ApplyError::Invalid(error) => write!(f, "{error}"),
            ApplyError::IdentSpaceExhausted { max } => {
                write!(
                    f,
                    "no node id is left to issue: every id up to {max} has been used"
                )
            }
            ApplyError::OverBudget { budget, max } => {
                f.write_str("this change would make the map too large for the browser: it would hold ")?;
                write_over(f, budget, *max)?;
                f.write_str(" The desktop app has no such limit.")
            }
        }
    }
}

impl std::error::Error for ApplyError {}

impl From<MutationError> for ApplyError {
    fn from(error: MutationError) -> Self {
        ApplyError::Invalid(error)
    }
}
