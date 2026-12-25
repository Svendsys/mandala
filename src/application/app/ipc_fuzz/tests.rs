// SPDX-License-Identifier: MPL-2.0

//! The committed seeds and findings of the IPC fuzz targets, replayed
//! on stable (TEST_CONVENTIONS §T14).

use baumhard::util::doc_fixtures::repo_path;

use super::{check_dispatch, check_frames};

/// Every file of `directory`, by name.
fn files(directory: &str) -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<(String, Vec<u8>)> = std::fs::read_dir(repo_path(directory))
        .unwrap_or_else(|error| panic!("{directory}: {error}"))
        .map(|entry| {
            let path = entry.expect("an entry").path();
            let bytes = std::fs::read(&path).expect("a seed reads");
            (path.display().to_string(), bytes)
        })
        .collect();
    files.sort();
    assert!(!files.is_empty(), "{directory} holds no seed");
    files
}

#[test]
fn test_the_frame_seeds_hold_the_frame_properties() {
    for (name, bytes) in files("fuzz/seeds/ipc_frames") {
        check_frames(&bytes).unwrap_or_else(|why| panic!("{name}: {why}"));
    }
}

#[test]
fn test_the_dispatch_seeds_hold_the_dispatch_properties() {
    for (name, bytes) in files("fuzz/seeds/ipc_dispatch") {
        check_dispatch(&bytes).unwrap_or_else(|why| panic!("{name}: {why}"));
    }
}
