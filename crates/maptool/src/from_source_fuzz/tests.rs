// SPDX-License-Identifier: MPL-2.0

//! The committed seeds, replayed on the stable toolchain.

use super::{check_source, Reached};
use crate::from_source::MIN_NODES;

/// Each seed holds the properties, and comes to what it is named for.
#[test]
fn test_the_from_source_seeds_hold_the_properties() {
    let seeds = baumhard::util::doc_fixtures::repo_path("fuzz/seeds/from_source");
    let reached = |name: &str| {
        let bytes = std::fs::read(seeds.join(name)).expect(name);
        check_source(&bytes).unwrap_or_else(|why| panic!("{name}: {why}"))
    };
    for seed in std::fs::read_dir(&seeds).unwrap() {
        reached(&seed.unwrap().file_name().to_string_lossy());
    }
    let one = reached("one_file");
    assert!(one.skipped.is_empty() && one.nodes > 5, "{one:?}");
    let two = reached("two_packages");
    assert!(two.skipped.is_empty() && two.nodes == MIN_NODES, "{two:?}");
    let broken = reached("broken_beside_whole");
    assert!(broken.skipped.len() == 1 && broken.nodes > 1, "{broken:?}");
    let within = reached("nested_to_the_bound");
    assert!(within.skipped.is_empty() && within.nodes > 1, "{within:?}");
    let past = reached("nested_past_the_bound");
    assert_eq!(past.skipped, ["nested too deeply"]);
    let path = reached("control_character_in_a_path");
    assert_eq!(path.skipped, ["a control character in its path"]);
    let marks = reached("marks_in_a_macro");
    assert!(marks.skipped.is_empty() && marks.nodes > 1, "{marks:?}");
    let noted = reached("manifest_with_comments");
    assert!(noted.skipped.is_empty() && noted.nodes > 1, "{noted:?}");
    let torn = reached("manifest_that_is_no_toml").skipped;
    assert!(torn.len() == 1 && torn[0].starts_with("not TOML: "), "{torn:?}");
    let turned = reached("turned_marks");
    assert_eq!(turned.skipped, ["a control character in its path"]);
    assert!(turned.nodes > 1, "{turned:?}");
    assert_eq!(
        reached("nothing"),
        Reached {
            items: 1,
            ..Reached::default()
        }
    );
}
