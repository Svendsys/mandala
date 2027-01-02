// SPDX-License-Identifier: MPL-2.0

//! Any bytes read as a repository's files and drawn as a map, with every
//! property of `from_source_fuzz::check_source` (TEST_CONVENTIONS §T14;
//! #463).
//!
//! `maptool` is a binary crate, so the target compiles its module itself.

#![no_main]
// The module is compiled whole, and this target calls one function.
#![allow(dead_code, unused_imports)]

#[cfg(fuzzing)]
compile_error!(
    "proc-macro2 reads no positions under `--cfg fuzzing`, and every quote \
     would be empty: build with `--no-cfg-fuzzing`, as scripts/fuzz.sh does"
);

#[path = "../../crates/maptool/src/from_source/mod.rs"]
mod from_source;
#[path = "../../crates/maptool/src/from_source_fuzz.rs"]
mod from_source_fuzz;

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
    if let Err(why) = from_source_fuzz::check_source(bytes) {
        panic!("{why}");
    }
});
