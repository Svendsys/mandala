// SPDX-License-Identifier: MPL-2.0

//! `ArcPath::nearest` allocates nothing (#394, review of #398), on any
//! kind of piece: where a far line leaves its node is the nearest place on
//! the outline to the way it goes, sought on every frame of a drag there.
//!
//! Counted by `allocation_counter`, on the measuring thread alone, in a
//! binary of its own (`tests/arena_alloc.rs` says why). The fixture's own
//! building allocates and is counted too, so a zero is the search's, not
//! a counter that saw nothing.

use allocation_counter::measure;
use baumhard::flow::tests::nearest_alloc::{every_nearest, nearest_fixture};

/// Control: a table's sample distances collected into a `Vec` is red.
#[test]
fn test_no_nearest_point_search_allocates() {
    let mut fixture = None;
    let built = measure(|| fixture = Some(nearest_fixture()));
    assert!(
        built.count_total > 0,
        "precondition: building the paths allocates, and the count sees it"
    );
    let fixture = fixture.expect("built above");
    let mut sum = 0.0;
    let searched = measure(|| sum = every_nearest(&fixture));
    assert!(sum > 0.0, "precondition: the searches ran");
    assert_eq!(
        searched.count_total, 0,
        "a nearest-point search allocates nothing, and these allocated {} bytes",
        searched.bytes_total
    );
}
