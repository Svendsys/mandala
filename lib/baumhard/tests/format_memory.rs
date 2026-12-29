// SPDX-License-Identifier: MPL-2.0

//! What a file costs in memory while it loads and is saved, measured
//! natively, and wasm32's bound on a file's length held to it (design
//! §C.8, ruling B20.1 on #320).
//!
//! **Why.** On wasm32 the address space is 4 GiB, and a failed
//! allocation traps and kills the page. What limits a map there is what
//! it needs once drawn, counted from its elements and strings
//! (`MAX_MAP_COST`), and nothing is counted until the file is read. So
//! [`MAX_MAP_BYTES`] refuses, before that, a file whose text alone would
//! take more than the same budget to read.
//!
//! **What this measures.** The files the format allows that cost the
//! most per byte, at their worst point of growth, loaded and then saved,
//! under a counting allocator: the requested bytes at the peak. A change
//! that makes a file costlier than `WASM32_LOAD_BYTES_PER_TEXT_BYTE` per
//! byte fails here.
//!
//! **What it does not.** Requested bytes are not the allocator's
//! footprint: wasm32's `dlmalloc` adds a header and rounding to each
//! allocation, copies on a `realloc` it cannot do in place, and leaves
//! freed chunks it cannot reuse for a larger request. The wasm32 probe
//! (`tests/wasm_font_lock.rs`, the `memory_*` scenarios) measures the
//! same files by the module's own memory, which counts all of that, and
//! pins the constant; its `drawn_*` scenarios hold the limit's two costs
//! to drawn maps.
//!
//! **One process per file.** The allocator's peak cannot be reset, so
//! the test runs itself again for each, and each child reports one line.

use baumhard::document::format::{
    MAX_MAP_BYTES, WASM32_LOAD_BYTES_PER_TEXT_BYTE, WASM32_MAX_MAP_BYTES, WASM32_MEMORY_BUDGET,
};
use baumhard::document::tests::format_memory_shapes::{
    cost_per_byte, measure, Measured, TEXT_POINT, TEXT_SHAPES,
};
use cap::Cap;
use std::alloc::System;

#[global_allocator]
static ALLOCATOR: Cap<System> = Cap::new(System, usize::MAX);

/// Set in a child: the map it measures.
const SHAPE: &str = "MANDALA_FORMAT_MEMORY_SHAPE";

/// Run this test again for `shape`, and read what it measured.
fn measured_in_a_child(shape: &str) -> Measured {
    let exe = std::env::current_exe().expect("the test binary");
    let out = std::process::Command::new(&exe)
        .args([
            "--exact",
            "test_the_length_of_a_file_is_bounded_by_what_a_load_costs",
            "--nocapture",
        ])
        .env(SHAPE, shape)
        .output()
        .expect("the test binary runs");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{shape}: {stdout}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    stdout
        .lines()
        .find_map(Measured::parse)
        .unwrap_or_else(|| panic!("{shape} reported nothing:\n{stdout}"))
}

#[test]
fn test_the_length_of_a_file_is_bounded_by_what_a_load_costs() {
    if let Ok(shape) = std::env::var(SHAPE) {
        let base = ALLOCATOR.allocated() as u64;
        let measured = measure(&shape, base, || ALLOCATOR.max_allocated() as u64);
        println!("{}", measured.line());
        return;
    }

    assert_eq!(
        WASM32_MAX_MAP_BYTES,
        WASM32_MEMORY_BUDGET / WASM32_LOAD_BYTES_PER_TEXT_BYTE
    );
    #[cfg(target_arch = "wasm32")]
    assert_eq!(MAX_MAP_BYTES, Some(WASM32_MAX_MAP_BYTES));
    #[cfg(not(target_arch = "wasm32"))]
    assert_eq!(MAX_MAP_BYTES, None);

    let mut all = Vec::new();
    for shape in TEXT_SHAPES {
        let m = measured_in_a_child(shape);
        println!(
            "{shape}: {} bytes read, {} written, peaks {} loading and {} saving",
            m.text_in, m.text_out, m.load, m.both
        );
        // Precondition: the file is as long as it was meant to be, so
        // the process's own baseline is noise beside it.
        assert!(
            m.text_in >= TEXT_POINT as u64 - 256,
            "precondition: {shape} is {} bytes",
            m.text_in
        );
        all.push(m);
    }
    // The pin comes from wasm32's measurement (the probe), which is the
    // higher: here, every file must simply be within it.
    let cost = cost_per_byte(&all);
    assert!(
        cost <= WASM32_LOAD_BYTES_PER_TEXT_BYTE as f64,
        "a file costs {cost:.2} bytes per byte, past WASM32_LOAD_BYTES_PER_TEXT_BYTE"
    );
}
