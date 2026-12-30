// SPDX-License-Identifier: MPL-2.0

//! TextFlow tests: shaping and its span mapping, outlines and the
//! arc-length walk, placement geometry, and the fit modes' end
//! conditions. Geometric assertions only — positions, distances and
//! counts, never pixels (TEST_CONVENTIONS §T10).

/// A frame's work budget: past it, and `untouched`'s share of it.
#[cfg(test)]
mod budget_tests;
/// The classes of height a frame's touch checks can hold, placed where
/// it lies, and what is held back for them (#371).
#[cfg(test)]
mod class_reach_tests;
/// A `repeat` ring laid clear of its outline (#400).
pub mod clear_tests;
/// Directional rings (#324).
pub mod directional_tests;
/// A sided frame lays its sides far from the origin wherever the
/// coordinates hold its glyphs apart (#362).
#[cfg(test)]
mod far_sides_tests;
/// A frame that keeps R27's placement counts its `Once` filler's shaping
/// (#387).
#[cfg(all(test, not(target_arch = "wasm32")))]
mod filler_tests;
pub mod fit_tests;
/// TextFlow's fuzz properties, which the `fuzz/` targets call
/// (TEST_CONVENTIONS §T14).
pub mod flow_fuzz;
#[cfg(test)]
mod flow_fuzz_tests;
pub mod halves_tests;
/// Text written right to left along a path (#430).
#[cfg(test)]
mod leftward_tests;
/// Repeated letters, round a ring and along a line (#425).
#[cfg(test)]
mod letters_tests;
/// The longest path placement lays (#363).
pub mod limit_tests;
pub mod lines_tests;
/// What the allocation count of `ArcPath::nearest` runs (#394).
pub mod nearest_alloc;
/// The place along a path nearest a point (#394).
#[cfg(test)]
mod nearest_tests;
/// A placement along an open path's work budget (#313).
#[cfg(test)]
mod open_budget_tests;
/// A placement along an open path counts its reshapes (#387).
#[cfg(all(test, not(target_arch = "wasm32")))]
mod open_reshape_tests;
pub mod outline_tests;
pub mod pitch_tests;
pub mod place_tests;
pub mod readable_tests;
/// The exact work removals of #309, each pinned by its counter.
#[cfg(test)]
mod removal_tests;
/// A size-only reshape lays the run's shaping out again (#304).
#[cfg(test)]
mod reshape_tests;
/// A `Repeat` ring's work budget: past it, and what it holds back.
#[cfg(test)]
mod ring_budget_tests;
pub mod shape_tests;
/// A frame's side ornament counts its lays' path reads (#313).
#[cfg(test)]
mod side_reads_tests;
/// Fixtures: resolved styles, real and synthetic runs.
pub(crate) mod support;
/// A frame's work counted by kind of outline (#309).
#[cfg(test)]
mod work_tests;
