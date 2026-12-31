// SPDX-License-Identifier: MPL-2.0

pub mod arena_utils_tests;
/// The choice source of the structure-aware fuzz targets
/// (TEST_CONVENTIONS §T14).
pub mod choices;
#[cfg(test)]
mod choices_tests;
pub mod color_tests;
/// A test's check run again on the compiled faces alone, in a child
/// process (#387). Spawns its own test binary, which wasm32 cannot.
#[cfg(all(test, not(target_arch = "wasm32")))]
pub(crate) mod compiled_faces;
/// The fuzz targets and their seeds, held to the properties on stable.
/// Reads `fuzz/` off the filesystem, which wasm32 does not have.
#[cfg(all(test, not(target_arch = "wasm32")))]
mod fuzz_seed_tests;
pub mod geometry_tests;
pub mod grapheme_chad_tests;
pub mod ordered_vec2_tests;
pub mod primes_test;
/// No file says the name of a concept V1 retired. Reads the repository
/// off the filesystem, which wasm32 does not have.
#[cfg(all(test, not(target_arch = "wasm32")))]
mod retired_names_tests;
/// No production code records the saved state but the save path.
/// Reads the repository off the filesystem, which wasm32 does not have.
#[cfg(all(test, not(target_arch = "wasm32")))]
mod saved_state_tests;
pub mod shortest_float_tests;
// Follows `util::rust_source`'s own gate: it reads files off the
// filesystem, which wasm32 does not have.
#[cfg(not(target_arch = "wasm32"))]
pub mod rust_source_tests;
/// The guard that holds a test's text to the compiled faces (#401).
#[cfg(test)]
mod test_faces_tests;
