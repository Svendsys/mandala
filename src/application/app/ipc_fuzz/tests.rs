// SPDX-License-Identifier: MPL-2.0

//! The committed seeds and findings of the IPC fuzz targets, replayed
//! on stable (TEST_CONVENTIONS §T14).

use baumhard::util::doc_fixtures::repo_path;

use super::{check_dispatch, check_frames, Reached};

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

/// What the seed `name` of the dispatch target gets to.
fn reached(name: &str) -> Reached {
    let bytes = std::fs::read(repo_path("fuzz/seeds/ipc_dispatch").join(name)).expect(name);
    check_dispatch(&bytes).unwrap_or_else(|why| panic!("{name}: {why}"))
}

/// The target reaches what a controller that reads slowly, time and a
/// console line's effect lead to (ruling E2.2 on #254); a seed for each.
///
/// Controls, seen red: the queue drained after every request, the bounds
/// left at the session's own, a step that runs no heartbeat, no wait
/// asked for, the effect dropped, a refused event put back behind the
/// newer ones, a `revision` that restarts with a replaced document, and a
/// queue that counts no bytes.
#[test]
fn test_the_dispatch_seeds_reach_folding_the_bounds_time_and_effects() {
    let folding = reached("folding");
    assert!(folding.tally.folded > 0 && folding.put_back > 0, "{folding:?}");
    let first = reached("put_back_first");
    assert!(first.tally.folded == 0 && first.put_back == 1, "{first:?}");
    let bounds = reached("queue_bounds");
    assert!(bounds.tally.dropped > 0, "{bounds:?}");
    let names = reached("queue_names");
    assert!(names.tally.dropped_by_names > 0, "{names:?}");
    let bytes = reached("queue_bytes");
    assert!(bytes.tally.dropped_by_bytes > 0, "{bytes:?}");
    let alone = reached("queue_one_too_long");
    assert!(alone.tally.shortened > 0, "{alone:?}");
    let time = reached("time");
    assert!(time.moved > 0 && time.resumed == 1, "{time:?}");
    let effects = reached("console_effects");
    assert_eq!(
        effects.effects,
        [
            "edit",
            "present",
            "stop",
            "verb",
            "mode",
            "clock mode",
            "clock mode",
            "clock step",
            "report",
            "replace"
        ],
        "{effects:?}"
    );
}
