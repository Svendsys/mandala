// SPDX-License-Identifier: MPL-2.0

//! The projection's tests: the oracle, the dependency kinds, reshaping
//! against re-placing, hit testing, depth, and the bench bodies.

/// Lines that arch past the nodes in their way (#453).
#[cfg(test)]
mod arch_tests;
/// A band opens for its caps (#386).
#[cfg(test)]
mod band_cap_tests;
/// Caps stand where their line ends (#386).
#[cfg(test)]
mod cap_tests;
/// `cascade` lays out family trees (#339).
#[cfg(test)]
mod cascade_tests;
/// Connector geometry: sides, curves, fans and a junction's paths held
/// clear of each other.
#[cfg(test)]
mod connector_tests;
pub mod corpus;
/// A chain as deep as memory allows.
pub mod deep_tests;
/// Maps with everything near everything (#420).
#[cfg(test)]
mod dense_tests;
/// One test per kind of dependency.
#[cfg(test)]
mod dependency_tests;
/// The oracle's comparison, and its controls.
#[cfg(test)]
mod equivalent_tests;
/// Lines that fade in beside others (#453).
#[cfg(test)]
mod fade_tests;
/// Far lines: drawn at their two ends alone (#316, #427).
#[cfg(test)]
mod far_line_tests;
/// Nodes hide the paths behind them (#332).
#[cfg(test)]
mod hide_tests;
/// Hit testing.
#[cfg(test)]
mod hit_tests;
/// The inverse of a label's placement, which a drag writes from.
#[cfg(test)]
mod inverse_tests;
/// The layouts over what nodes draw, rings included (#339).
#[cfg(test)]
mod layout_tests;
/// Maps written as `.mandala.json`, and their elements found again.
pub mod maps;
/// The work bound's count of the shaper's `.notdef` passes (#387), on the
/// compiled faces alone.
#[cfg(all(test, not(target_arch = "wasm32")))]
mod notdef_bound_tests;
/// The oracle's sweeps over the corpus.
#[cfg(test)]
mod oracle_tests;
/// A glyph-layer presentation's body as run mutations, spelled op by
/// op.
#[cfg(test)]
mod presentation_glyph_tests;
/// The projection's fuzz properties: a loaded map projects, and
/// edit sequences keep it equal to a full projection.
pub mod projection_fuzz;
/// The fuzz properties' own tests.
#[cfg(test)]
mod projection_fuzz_tests;
/// The bench bodies: a full projection, an update, and a rubber band's
/// query.
pub mod projection_tests;
/// Text rings kept clear of the node they frame (#400).
#[cfg(test)]
mod ring_clear_tests;
/// A line over a gap in a ring ends on the ring's own line (#386).
#[cfg(test)]
mod ring_gap_tests;
/// Rows of children, entered alike (#453).
#[cfg(test)]
mod rows_tests;
/// The shaping cache: one shaping per key (#304, ruling B7.4).
#[cfg(test)]
mod shape_cache_tests;
/// A long span's shaping work, counted (#304).
#[cfg(test)]
mod shaping_work_tests;
/// Lines between the same two sides, side by side (#438).
#[cfg(test)]
mod side_by_side_tests;
/// The binding carried down, counted.
#[cfg(test)]
mod steps_tests;
/// The projected document and the oracle's check.
pub mod support;
/// Lines that leave toward where they go, in one gesture (#450).
#[cfg(test)]
mod toward_tests;
/// Far voices: what a far line draws at its ends (#421).
#[cfg(test)]
mod voice_place_tests;
#[cfg(test)]
mod voice_tests;
/// Lines that cross on purpose (#443).
#[cfg(test)]
mod weave_tests;
/// Lines of words that share a side (#431).
#[cfg(test)]
mod word_fan_tests;
