// SPDX-License-Identifier: MPL-2.0

//! `from-source` on repositories made up for the test, each a checkout of
//! its own.

use std::path::Path;
use std::process::Command;

use baumhard::util::test_temp::TempDir;
use serde_json::Value;

use super::checkout::{SourceFile, MAX_FILE_BYTES, MAX_TOTAL_BYTES};
use super::model::{Item, Kind, Model, Relation};
use super::{draw, from_source, Reader, MAX_NODES, MIN_NODES, NODES};

/// Run git in `dir`, away from the configuration of whoever runs the test.
fn git(dir: &Path, args: &[&str]) {
    let run = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("git runs");
    assert!(
        run.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&run.stderr)
    );
}

/// `files` written in their order to a folder `plot` and added to a new
/// repository there.
fn checkout(files: &[(String, String)]) -> TempDir {
    let dir = TempDir::new("from-source");
    let root = dir.join("plot");
    for (path, text) in files {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    git(&root, &["init", "-q"]);
    git(&root, &["add", "-A"]);
    dir
}

fn file(path: &str, text: &str) -> (String, String) {
    (path.to_string(), text.to_string())
}

/// A package `name` of one file.
fn package(name: &str, text: &str) -> Vec<(String, String)> {
    vec![
        file(
            &format!("{name}/Cargo.toml"),
            &format!("[package]\nname = \"{name}\"\n"),
        ),
        file(&format!("{name}/src/lib.rs"), text),
    ]
}

/// A workspace of `packages` packages, each of `modules` modules, no two
/// of one size: types that use each other, their functions, and a name of
/// any length up to one that no level could hold.
fn workspace(packages: usize, modules: usize) -> Vec<(String, String)> {
    let mut files = Vec::new();
    for p in 0..packages {
        files.push(file(
            &format!("p{p}/Cargo.toml"),
            &format!("[package]\nname = \"pack{p}\"\n"),
        ));
        for m in 0..modules {
            let mut text = String::new();
            for t in 0..(p * 7 + m * 3) % 11 {
                let long = "Long".repeat((t * 5 + m) % 23);
                let other = format!("P{p}M{m}T{}", t / 2);
                text.push_str(&format!(
                    "pub struct P{p}M{m}T{t} {{ pub first: Option<{other}>, pub second: Vec<(u32, String)> }}\n\
                     pub enum {long}E{p}x{m}x{t} {{ One(P{p}M{m}T{t}), Two }}\n"
                ));
                // Every fourth module has no function to frame it with.
                if m % 4 != 3 {
                    text.push_str(&format!(
                        "impl P{p}M{m}T{t} {{ pub fn grow_{t}_in_{m}(&self, other: &{other}) -> bool {{\n true\n }} }}\n"
                    ));
                }
            }
            files.push(file(&format!("p{p}/src/mod{m}.rs"), &text));
        }
        let main = format!("pub fn start_{p}(count: usize) -> usize {{\n count\n}}\n");
        files.push(file(&format!("p{p}/src/lib.rs"), &main));
    }
    files
}

fn drawn(files: &[(String, String)], nodes: usize) -> (Vec<Value>, String) {
    let dir = checkout(files);
    let (map, account) = from_source(&dir.join("plot"), nodes).unwrap();
    (nodes_of(&map), account)
}

fn nodes_of(map: &str) -> Vec<Value> {
    serde_json::from_str::<Value>(map).unwrap()["nodes"]
        .as_array()
        .unwrap()
        .clone()
}

/// What a node says.
fn said(node: &Value) -> &str {
    node["sections"][0]["spans"][0]["text"].as_str().unwrap()
}

fn titles(nodes: &[Value]) -> Vec<&str> {
    nodes.iter().map(said).collect()
}

/// A node's box with its frame: a ring's line is half as high again as its
/// letters.
fn reach(node: &Value) -> [f64; 4] {
    let pair = |key: &str| [0, 1].map(|at| node[key][at].as_f64().unwrap());
    let ([x, y], [width, height]) = (pair("position"), pair("min_size"));
    let rings = node["frame"]["rings"].as_array().cloned().unwrap_or_default();
    let size: f64 = rings.iter().map(|ring| ring["size"].as_f64().unwrap()).sum();
    let out = 1.5 * size * width.min(height);
    [x - out, y - out, x + width + out, y + height + out]
}

/// The two halves meet in the model alone: a reader of a language that
/// does not exist, and its words on the map.
#[test]
fn test_from_source_draws_what_any_reader_reads() {
    struct Beds;
    impl Reader for Beds {
        fn reads(&self, path: &str) -> bool {
            path.ends_with(".bed")
        }
        fn read(&self, files: &[SourceFile]) -> (Model, Vec<(String, String)>) {
            let mut model = Model::default();
            let mut item = |kind, name: &str, parent, signature: &str| {
                let (name, signature) = (name.to_string(), signature.to_string());
                model.add(Item {
                    kind,
                    name,
                    parent,
                    signature,
                    lines: 9,
                    public: true,
                })
            };
            let garden = item(Kind::Package, "garden", None, "");
            let mut plants = Vec::new();
            for file in files {
                let bed = item(Kind::Module, file.path.trim_end_matches(".bed"), Some(garden), "");
                for line in file.text.lines() {
                    plants.push(item(Kind::Type, line.split(' ').next().unwrap(), Some(bed), line));
                }
            }
            model.relate(plants[0], plants[1], Relation::Uses, 3);
            (model, vec![("weeds.bed".to_string(), "pulled".to_string())])
        }
    }
    let dir = checkout(&[
        file("roses.bed", "Damask is pink\nMoss is mossy"),
        file("herbs.bed", "Thyme creeps\nSage stands"),
        file("rake.tool", "Handle of ash"),
    ]);
    let (map, account) = draw(&dir.join("plot"), "plot", NODES, &Beds).unwrap();
    let nodes = nodes_of(&map);
    let titles = titles(&nodes);
    for title in ["garden", "roses", "herbs", "Damask", "Moss", "Thyme", "Sage"] {
        assert!(titles.contains(&title), "{title} is not among {titles:?}");
    }
    assert!(map.contains("is pink"), "the source of Damask is on its line");
    assert!(!map.contains("Handle"), "no reader read the rake");
    assert!(account.contains("4 of 4 types drawn, 0 left out\n"), "{account}");
    assert!(account.ends_with("skipped weeds.bed: pulled\n"), "{account}");
}

/// The same files give the same bytes, whichever was written to the disk
/// first.
#[test]
fn test_from_source_is_the_same_map_every_time() {
    let mut files = workspace(4, 5);
    let one = checkout(&files);
    files.reverse();
    let other = checkout(&files);
    let [one, other] = [one, other].map(|dir| from_source(&dir.join("plot"), 60).unwrap());
    assert!(one == other, "two maps of one source differ");
}

/// Whatever the repository's shape and the count allowed: no more nodes
/// than that, no frame without a ring, and no two nodes, frames included,
/// one over the other.
#[test]
fn test_from_source_nodes_keep_to_the_count_and_never_touch() {
    for (packages, modules) in [(1, 1), (1, 9), (2, 1), (5, 4), (13, 3)] {
        for count in [MIN_NODES, 37, NODES, MAX_NODES] {
            let (nodes, _) = drawn(&workspace(packages, modules), count);
            let of = format!("{packages} packages of {modules} modules in {count} nodes");
            assert!((2..=count).contains(&nodes.len()), "{of}: {}", nodes.len());
            let bare = |node: &&Value| node["frame"]["rings"].as_array().is_some_and(Vec::is_empty);
            assert_eq!(
                nodes.iter().find(bare).map(said),
                None,
                "{of}: a frame of no ring"
            );
            let boxes: Vec<[f64; 4]> = nodes.iter().map(reach).collect();
            for (at, a) in boxes.iter().enumerate() {
                for (to, b) in boxes.iter().enumerate().skip(at + 1) {
                    let apart = a[2] <= b[0] || b[2] <= a[0] || a[3] <= b[1] || b[3] <= a[1];
                    assert!(apart, "{of}: {} touches {}", said(&nodes[at]), said(&nodes[to]));
                }
            }
        }
    }
}

/// Every word of the map, ornaments aside, stands in the source.
#[test]
fn test_from_source_makes_no_word_up() {
    fn strings<'a>(value: &'a Value, key: &str, out: &mut Vec<&'a str>) {
        match value {
            Value::Object(map) => map.iter().for_each(|(key, value)| strings(value, key, out)),
            Value::Array(all) => all.iter().for_each(|value| strings(value, key, out)),
            Value::String(text) if key == "text" || key == "content" => out.push(text),
            _ => {}
        }
    }
    let files = workspace(3, 4);
    let source: String = files
        .iter()
        .map(|(path, text)| format!("{path} {text} "))
        .collect();
    let (nodes, _) = drawn(&files, NODES);
    // A ring's letters, and the ornament of its `sides`, which is `content`.
    let mut texts = Vec::new();
    nodes.iter().for_each(|node| strings(node, "", &mut texts));
    assert!(texts.len() > nodes.len(), "the lines and the rings are read too");
    for word in texts.iter().flat_map(|text| text.split_whitespace()) {
        let known = word == "plot" || !word.contains(char::is_alphanumeric) || source.contains(word);
        assert!(known, "{word} is nowhere in the source");
    }
}

/// Tests, generated and vendored code stay out, and so does what git does
/// not track.
#[test]
fn test_from_source_reads_the_repositorys_own_code_alone() {
    let mut files = package(
        "seed",
        "pub struct Kept;\n#[cfg(test)]\nmod checks { pub struct Inline; }\n",
    );
    for (path, name) in [
        ("tests/all.rs", "Whole"),
        ("vendor/dep/lib.rs", "Foreign"),
        ("src/tests.rs", "Beside"),
    ] {
        files.push(file(&format!("seed/{path}"), &format!("pub struct {name};")));
    }
    files.push(file(
        "seed/src/made.rs",
        "// @generated by a tool\npub struct Made;",
    ));
    let dir = checkout(&files);
    std::fs::write(dir.join("plot/seed/src/new.rs"), "pub struct Untracked;").unwrap();
    let (map, _) = from_source(&dir.join("plot"), NODES).unwrap();
    assert!(map.contains("Kept"));
    for name in ["Inline", "Whole", "Foreign", "Beside", "Made", "Untracked"] {
        assert!(!map.contains(name), "{name} is on the map");
    }
}

/// A file that cannot be read is named with the reason, and the rest is
/// drawn.
#[test]
fn test_from_source_names_and_skips_a_file_it_cannot_read() {
    let mut files = package("seed", "pub struct Kept;");
    files.push(file("seed/src/broken.rs", "pub struct Broken {"));
    files.push(file(
        "seed/src/deep.rs",
        &format!("const DEEP: u8 = {}0{};", "(".repeat(90_000), ")".repeat(90_000)),
    ));
    files.push(file("seed/src/huge.rs", &" ".repeat(MAX_FILE_BYTES as usize + 1)));
    let (nodes, account) = drawn(&files, NODES);
    assert!(titles(&nodes).contains(&"Kept"));
    let skipped: Vec<&str> = account
        .lines()
        .filter(|line| line.starts_with("skipped "))
        .collect();
    assert_eq!(skipped.len(), 3, "{account}");
    for (line, (path, why)) in skipped.iter().zip([
        ("broken", ""),
        ("deep", "nested too deeply"),
        ("huge", "larger than 2 MiB"),
    ]) {
        assert!(
            line.starts_with(&format!("skipped seed/src/{path}.rs: ")) && line.ends_with(why),
            "{line}"
        );
    }
}

/// A tracked link is not followed out of the repository, neither a file's
/// nor a folder's.
#[cfg(unix)]
#[test]
fn test_from_source_follows_no_link() {
    let dir = checkout(&package("seed", "pub struct Kept;"));
    std::fs::create_dir(dir.join("outside")).unwrap();
    std::fs::write(dir.join("outside/secret.rs"), "pub struct Secret;").unwrap();
    let source = dir.join("plot/seed/src");
    std::fs::create_dir(source.join("deep")).unwrap();
    std::fs::write(source.join("deep/secret.rs"), "pub struct Shallow;").unwrap();
    std::os::unix::fs::symlink(dir.join("outside/secret.rs"), source.join("link.rs")).unwrap();
    git(&dir.join("plot"), &["add", "-A"]);
    std::fs::remove_dir_all(source.join("deep")).unwrap();
    std::os::unix::fs::symlink(dir.join("outside"), source.join("deep")).unwrap();
    let (map, account) = from_source(&dir.join("plot"), NODES).unwrap();
    assert!(map.contains("Kept") && !map.contains("Secret"));
    assert!(
        account.contains("skipped seed/src/deep/secret.rs: a link"),
        "{account}"
    );
}

/// What cannot be drawn at all is refused with the reason.
#[test]
fn test_from_source_refuses_what_it_cannot_draw() {
    let bare = TempDir::new("from-source");
    assert_eq!(from_source(bare.path(), NODES).unwrap_err(), "not a git checkout");
    assert!(from_source(&bare.join("gone"), NODES)
        .unwrap_err()
        .starts_with("cannot open it: "));
    let other = checkout(&[file("main.py", "print('no')")]);
    let refused = from_source(&other.join("plot"), NODES).unwrap_err();
    assert!(refused.contains("only Rust is known"), "{refused}");
}

/// The help names the numbers the tool holds to.
#[test]
fn test_from_source_help_names_its_bounds() {
    let help = crate::USAGE.split_whitespace().collect::<Vec<_>>().join(" ");
    for says in [
        format!("from {MIN_NODES} to {MAX_NODES}, {NODES} unless told"),
        format!("larger than {} MiB", MAX_FILE_BYTES >> 20),
        format!("more than {} MiB of source", MAX_TOTAL_BYTES >> 20),
    ] {
        assert!(help.contains(&says), "the help does not say: {says}");
    }
}
