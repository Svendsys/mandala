// SPDX-License-Identifier: MPL-2.0

pub mod attrs_tests;
pub mod color_tests;
pub mod face_coverage_tests;
pub mod fonts_tests;
pub mod hex_tests;
#[cfg(not(target_arch = "wasm32"))]
pub mod host_faces_tests;
#[cfg(test)]
mod license_tests;
pub mod metric_cache_tests;
pub mod metrics_tests;
pub mod name_rules_tests;
pub mod ornament_tests;
pub mod shape_work_tests;
#[cfg(test)]
mod unseen_letter_tests;
