// SPDX-License-Identifier: MPL-2.0

//! Any bytes read as protocol-2 frames and run against a loaded document,
//! with every property of `application::app::ipc_fuzz::check_dispatch`
//! (TEST_CONVENTIONS §T14; design D29, #254).
//!
//! `mandala` is a binary crate, so the target compiles the app's module
//! tree itself to reach the properties.

#![no_main]
// The app's tree is compiled whole, and this target calls one function.
#![allow(dead_code, unused_imports)]

#[path = "../../src/application/mod.rs"]
mod application;

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
    if let Err(why) = application::app::ipc_fuzz::check_dispatch(bytes) {
        panic!("{why}");
    }
});
