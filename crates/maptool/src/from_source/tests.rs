// SPDX-License-Identifier: MPL-2.0

//! `from-source` on repositories made up for the test, each a checkout of
//! its own.

use baumhard::arena::NodeId;
use baumhard::document::element::DocElement;
use baumhard::document::format::file as format;
use baumhard::document::ids::{Document, NodeIdent};
use baumhard::flow::{chain_point, Curve};
use baumhard::font::fonts::{init, FontSystemLease};
use baumhard::gfx_structs::run::RunShape;
use baumhard::glam::Vec2;
use baumhard::projection::{GlyphLayers, Projector};
use baumhard::util::test_faces::hold_layers;
use baumhard::util::test_temp::TempDir;
use serde_json::Value;

use super::checkout::{SourceFile, MAX_DEPTH, MAX_ENTRIES, MAX_FILE_BYTES, MAX_TOTAL_BYTES};
use super::model::{Item, Kind, Model, Relation};
use super::rust::Rust;
use super::{draw, from_source, Reader, MAX_NODES, MIN_NODES, NODES};

/// `files` written in their order to a folder `plot`, which an empty
/// `.git` makes a checkout.
fn checkout(files: &[(String, String)]) -> TempDir {
    let dir = TempDir::new("from-source");
    let root = dir.join("plot");
    for (path, text) in files {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    std::fs::create_dir_all(root.join(".git")).unwrap();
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
        let mut main = format!("pub fn start_{p}(count: usize) -> usize {{\n count\n}}\n");
        (0..modules).for_each(|m| main.push_str(&format!("pub mod mod{m};\n")));
        files.push(file(&format!("p{p}/src/lib.rs"), &main));
    }
    files
}

fn drawn(files: &[(String, String)], nodes: usize) -> (Vec<Value>, String) {
    let dir = checkout(files);
    let (map, account) = from_source(&dir.join("plot"), nodes).unwrap();
    (nodes_of(&map), account)
}

/// The text of every line of a map: of its connectors, and then of its
/// links.
fn lines(nodes: &[Value]) -> [Vec<&str>; 2] {
    let text = |line: &'_ Value| -> Option<usize> { line["spans"].as_array().map(Vec::len) };
    ["connector", "links"].map(|key| {
        let held = nodes.iter().filter_map(|node| match &node[key] {
            Value::Array(links) => Some(links.iter().collect()),
            Value::Null => None,
            line => Some(vec![line]),
        });
        held.flat_map(|lines: Vec<&Value>| lines)
            .map(|line| {
                assert_eq!(text(line), Some(1), "a line that is not one text: {line}");
                line["spans"][0]["text"].as_str().unwrap()
            })
            .collect()
    })
}

/// `map` laid out as the app lays it out.
fn projected(map: &str) -> (Document, Projector) {
    let document = format::load("the map", map.as_bytes()).unwrap();
    init();
    let mut layers = GlyphLayers::new();
    let mut fonts = FontSystemLease::new("maptool::from_source::tests");
    let projector = Projector::project_full(&document, &mut layers, &mut fonts);
    hold_layers(&layers, &mut fonts);
    (document, projector)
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
    const TIE: &str =
        "Chive stands beside Damask from the first warm day of spring until the last of the roses is \
                       cut, and the one keeps the greenfly off the leaves of the other; through the dry \
                       weeks of summer one can of water is enough for the two of them, for the leaves of the \
                       rose shade the roots of the herb; come \
                       autumn both are cut to the ground, and the bed is dug over and left under straw until \
                       the first of them is up again";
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
                    body: String::new(),
                    more: Vec::new(),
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
            let plant = |name: &str| {
                *plants
                    .iter()
                    .find(|plant| model.items[**plant].name == name)
                    .unwrap()
            };
            let (chive, damask) = (plant("Chive"), plant("Damask"));
            model.relate(chive, damask, Relation::Uses, 3, TIE);
            (model, vec![("weeds.bed".to_string(), "pulled".to_string())])
        }
    }
    let dir = checkout(&[
        file("roses.bed", "Damask is pink until the first frost\nMoss is mossy"),
        file(
            "herbs.bed",
            "Thyme creeps\nSage stands\nDill waves\nMint spreads\nChive sprouts as the last of the snow goes",
        ),
        file("rake.tool", "Handle of ash"),
    ]);
    let (map, account) = draw(&dir.join("plot"), "plot", NODES, &Beds).unwrap();
    let nodes = nodes_of(&map);
    let titles = titles(&nodes);
    for title in ["garden", "roses", "herbs", "Damask", "Moss", "Thyme", "Sage"] {
        assert!(titles.contains(&title), "{title} is not among {titles:?}");
    }
    assert!(map.contains("is pink"), "the source of Damask is on its line");
    let [_, links] = lines(&nodes);
    assert!(links.iter().any(|link| link.trim() == TIE), "{links:?}");
    assert!(!map.contains("Handle"), "no reader read the rake");
    assert!(account.contains("7 of 7 types drawn, 0 left out\n"), "{account}");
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
        for count in [MIN_NODES, 37, NODES] {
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

/// Every line of a map is source: it says what binds the two it joins, as
/// the source words it.
#[test]
fn test_from_source_lines_say_what_binds_two() {
    let mut files = package("seed", "pub(crate) mod inner;\npub mod bark;\nmod root;\n");
    files.push(file(
        "seed/src/inner.rs",
        "pub struct Leaf { pub stem: std::collections::BTreeMap<std::path::PathBuf, Vec<std::rc::Rc<std::cell::RefCell<std::option::Option<std::boxed::Box<Stem>>>>>> }\npub struct Stem { width: u8 }\nimpl Stem { pub fn grow(&mut self) {} }\n",
    ));
    files.push(file(
        "seed/src/bark.rs",
        "pub struct Bark; pub enum Moss { Green, Gray }",
    ));
    files.push(file(
        "seed/src/root.rs",
        "pub struct Tap; pub trait Drinks { fn sip(&self); }",
    ));
    files.extend(package(
        "tool",
        "pub struct Rake; pub struct Spade; pub struct Hoe;",
    ));
    files.push(file("src/lib.rs", "use seed::Leaf;\nuse std::fmt;\n"));
    files.push(file(
        "Cargo.toml",
        "[package]\nname = \"plot\"\n[dependencies]\nseed = \"1\"\ntool = \"2\" # dig\n",
    ));
    let (nodes, _) = drawn(&files, NODES);
    let [held, links] = lines(&nodes);
    let held: Vec<&str> = held.iter().map(|line| line.trim()).collect();
    for says in [
        "use seed::Leaf",
        "pub(crate) mod inner;",
        "struct Leaf { stem: std",
        "struct Stem { width: u8 } fn grow(&mut self",
        "struct Rake;",
    ] {
        assert!(
            held.iter().any(|line| line.contains(says)),
            "{says} is not in {held:?}"
        );
    }
    assert!(held.contains(&"tool = \"2\""), "no comment is said: {held:?}");
    assert_eq!(
        links.iter().map(|link| link.trim()).collect::<Vec<_>>(),
        ["stem: std::collections::BTreeMap<std::path::PathBuf, Vec<std::rc::Rc<std::cell::RefCell<std::option::Option<std::boxed::Box<Stem>>>>>>"]
    );
}

/// No line stands empty or is filled up with ornaments, each ends with a
/// whole word, and the app draws each letter of it once, in order, from the
/// one end of its way to the other.
#[test]
fn test_from_source_lines_are_cut_to_their_way() {
    let files = workspace(4, 4);
    let source: String = files.iter().map(|(_, text)| text.as_str()).collect();
    let dir = checkout(&files);
    let (map, _) = from_source(&dir.join("plot"), 90).unwrap();
    let nodes = nodes_of(&map);
    let [held, links] = lines(&nodes);
    assert_eq!(held.len(), nodes.len() - 1, "a node hangs by no line");
    assert!(!links.is_empty(), "the map draws no relation");
    for line in held.iter().chain(&links) {
        let word = line.split_whitespace().last().unwrap();
        let whole = source.match_indices(word).any(|(at, _)| {
            let next = source[at + word.len()..].chars().next();
            !word.ends_with(char::is_alphanumeric)
                || !next.is_some_and(|next| next.is_alphanumeric() || next == '_')
        });
        assert!(whole, "{line:?} ends within a word");
    }

    let (document, projector) = projected(&map);
    let mut seen = 0;
    for id in document.tree().descendants() {
        if !matches!(
            document.get(id),
            Some(DocElement::Connector(_) | DocElement::Link(_))
        ) {
            continue;
        }
        let RunShape::Path { run, placed } = projector.laid(id).unwrap().shaped() else {
            panic!("a line with no way");
        };
        let text = run.buffer.layout_runs().next().unwrap().text;
        let all: Vec<&str> = run
            .layout_glyphs()
            .map(|glyph| &text[glyph.start..glyph.end])
            .collect();
        let drawn = placed.glyphs.iter().map(|glyph| all[glyph.glyph as usize]);
        let letters = |text: String| text.replace(' ', "");
        let drawn: String = drawn.collect();
        assert_eq!(letters(drawn), letters(text.to_string()));
        let covers = covered(&projector, id);
        assert!(covers > 0.65, "{text:?} leaves its way bare: {covers}");
        // A relation that could say no more is not drawn.
        if matches!(document.get(id), Some(DocElement::Link(_))) {
            assert!(
                covers > 0.85,
                "{text:?} is drawn on a way it does not fill: {covers}"
            );
        }
        seen += 1;
    }
    assert_eq!(seen, held.len() + links.len());
}

/// A line that has more to say does not end where it has only begun to.
#[test]
fn test_from_source_lines_do_not_end_at_a_beginning() {
    let names: Vec<String> = (1..6).map(|long| format!("bed{}", "_dug".repeat(long))).collect();
    // More functions than the map has nodes for: some are left to be said.
    let dig =
        |at: usize| format!("pub fn dig_{at}(deep: u8, wide: u8) -> Vec<(u32, String)> {{ Vec::new() }}\n");
    let digs: String = (0..8).map(dig).collect();
    let mut files: Vec<_> = names.iter().flat_map(|name| package(name, &digs)).collect();
    // Each path is longer than its line, so that the cut falls within it.
    let needs = names
        .iter()
        .map(|name| format!("{name} = {{path=\"{}{name}\"}}\n", "./".repeat(25)));
    files.push(file(
        "Cargo.toml",
        &format!("[workspace.dependencies]\n{}", needs.collect::<String>()),
    ));
    let (nodes, _) = drawn(&files, MIN_NODES);
    let [held, links] = lines(&nodes);
    for line in held.iter().chain(&links) {
        let line = line.trim_end();
        let begun = line.ends_with('=') || line.ends_with("path");
        assert!(!begun, "{line:?} only begins to say something");
    }
}

/// How many lines of source `map` has, and which of them cross.
fn crossed(map: &str) -> (usize, Vec<(usize, usize)>) {
    let (document, projector) = projected(map);
    let ways: Vec<Vec<_>> = (document.tree().descendants())
        .filter(|id| matches!(document.get(*id), Some(DocElement::Connector(_))))
        .map(|id| {
            let way = projector.curve(id).unwrap();
            // But for its ends, where a fan is drawn together.
            (2..=38)
                .map(|at| chain_point(way, at as f32 / 40.0).unwrap())
                .collect()
        })
        .collect();
    let steps = |at: usize| ways[at].windows(2);
    let meet = |one: usize, other: usize| {
        steps(one).any(|a| {
            steps(other).any(|b| {
                let beside = |line: &[Vec2], point: Vec2| (line[1] - line[0]).perp_dot(point - line[0]);
                beside(a, b[0]) * beside(a, b[1]) < 0.0 && beside(b, a[0]) * beside(b, a[1]) < 0.0
            })
        })
    };
    let pairs = (0..ways.len()).flat_map(|one| (0..one).map(move |other| (one, other)));
    (
        ways.len(),
        pairs.filter(|(one, other)| meet(*one, *other)).collect(),
    )
}

/// How much of its way the line `id` covers, from its first letter to its
/// last.
fn covered(projector: &Projector, id: NodeId) -> f32 {
    let RunShape::Path { placed, .. } = projector.laid(id).unwrap().shaped() else {
        panic!("a line with no way");
    };
    // What a frame's rings hold clear at its end is not the line's.
    let way = projector.curve(id).unwrap();
    let points: Vec<Vec2> = (0..=200)
        .map(|at| chain_point(way, at as f32 / 200.0).unwrap())
        .collect();
    let stands = |at: usize| {
        let place = placed.glyphs[at].pos;
        let far = |at: &usize| points[*at].distance_squared(place + Vec2::new(8.0, 20.0));
        (0..=200).min_by(|a, b| far(a).total_cmp(&far(b))).unwrap()
    };
    let long = |from: usize, to: usize| -> f32 {
        let steps = points[from..=to].windows(2);
        steps.map(|step| step[0].distance(step[1])).sum()
    };
    let (from, to) = (stands(0), stands(placed.glyphs.len() - 1));
    // The last letter is as wide as the others on the whole.
    let letters = placed.glyphs.len() as f32;
    long(from.min(to), from.max(to)) / long(0, 200) * letters / (letters - 1.0)
}

/// Each name or frame of `map` that a line which is not its own touches:
/// what the node says, and what the one the line is held by does. A name is
/// its box, a frame the ellipse its rings reach to.
fn stood_on(map: &str) -> Vec<(String, String)> {
    let (document, projector) = projected(map);
    let nodes = nodes_of(map);
    let ident = |node: &Value| node["id"].as_u64().unwrap();
    let mut met = Vec::new();
    for node in &nodes {
        let held = document.node_by_ident(NodeIdent(ident(node) as u32)).unwrap();
        for child in document.children(held) {
            let (other, size) = match document.get(child) {
                Some(DocElement::Connector(_)) => (&node["parent"], &node["connector"]["size"]),
                Some(DocElement::Link(_)) => (&node["links"][0]["to"], &node["links"][0]["size"]),
                _ => continue,
            };
            let (own, half) = (
                [ident(node), other.as_u64().unwrap()],
                size.as_f64().unwrap() / 3.0,
            );
            let way = projector.curve(child).unwrap();
            let points: Vec<Vec2> = (0..=400)
                .filter_map(|at| chain_point(way, at as f32 / 400.0))
                .collect();
            for stands in nodes.iter().filter(|stands| !own.contains(&ident(stands))) {
                let [left, top, right, bottom] = reach(stands);
                let (wide, high) = ((right - left) / 2.0 + half, (bottom - top) / 2.0 + half);
                let touched = points.iter().any(|point| {
                    let across = (f64::from(point.x) - (left + right) / 2.0).abs() / wide;
                    let down = (f64::from(point.y) - (top + bottom) / 2.0).abs() / high;
                    match stands["frame"].is_null() {
                        true => across < 1.0 && down < 1.0,
                        false => across.hypot(down) < 1.0,
                    }
                });
                if touched {
                    met.push((said(stands).to_string(), said(node).to_string()));
                }
            }
        }
    }
    met
}

/// No line of source crosses another: not in a wide fan at the side of the
/// round, nor in one at its top, nor on the largest round.
#[test]
fn test_from_source_lines_do_not_cross() {
    for (packages, modules) in [(1, 3), (1, 5), (1, 9), (2, 3), (3, 4)] {
        let dir = checkout(&workspace(packages, modules));
        for nodes in [NODES, MAX_NODES] {
            let (map, _) = from_source(&dir.join("plot"), nodes).unwrap();
            let (lines, crossed) = crossed(&map);
            assert!(
                lines > 10 && crossed.is_empty(),
                "{packages} of {modules}, {nodes} nodes: {crossed:?}"
            );
        }
    }
}

/// How much more sharply than a round over its ends the line `way` turns
/// anywhere, over as far as one of its letters is high: a half round between
/// two that go out the same way, whose ends' own headings are `outs`, and
/// three quarters of one between two that go out across each other.
fn sharpest(way: &[Curve], outs: [Vec2; 2], letter: f32) -> f32 {
    const STEPS: usize = 400;
    let points: Vec<Vec2> = (0..=STEPS)
        .map(|at| chain_point(way, at as f32 / STEPS as f32).unwrap())
        .collect();
    let long: f32 = points.windows(2).map(|two| two[0].distance(two[1])).sum();
    let over = points[STEPS] - points[0];
    let wide = match outs[0] == outs[1] {
        true => over.perp_dot(outs[0]).abs(),
        false => over.length(),
    };
    let apart = (letter / long * STEPS as f32).ceil() as usize;
    let heads: Vec<Vec2> = points.windows(2).map(|two| two[1] - two[0]).collect();
    let turns = heads
        .iter()
        .zip(&heads[apart..])
        .map(|(a, b)| a.angle_to(*b).abs());
    turns.fold(0.0, f32::max) / (2.0 * apart as f32 * long / STEPS as f32 / wide)
}

/// A relation's line leaves and arrives square to the sides it runs between,
/// and stands away from them over all of its way, however far one of the two
/// lies behind the other. It is one round gesture: nowhere does it turn much
/// more sharply than a round over the same ends.
#[test]
fn test_from_source_relations_leave_square_to_their_sides() {
    let (mut seen, mut behind) = (0, 0);
    for (packages, modules) in [(4, 4), (5, 4)] {
        let dir = checkout(&workspace(packages, modules));
        for nodes in [60, 90] {
            let (map, _) = from_source(&dir.join("plot"), nodes).unwrap();
            let (document, projector) = projected(&map);
            for node in nodes_of(&map).iter().filter(|node| node["links"].is_array()) {
                let at = format!("{packages} of {modules}, {nodes} nodes: {}", said(node));
                let held = NodeIdent(node["id"].as_u64().unwrap() as u32);
                let mut drawn = document.children(document.node_by_ident(held).unwrap());
                let id = drawn
                    .find(|id| matches!(document.get(*id), Some(DocElement::Link(_))))
                    .unwrap();
                let way = projector.curve(id).unwrap();
                let point = |share: f32| chain_point(way, share).unwrap();
                let apart = (point(1.0) - point(0.0)).abs();
                let outs = [0, 1].map(|end| match node["links"][0]["anchors"][end].as_str().unwrap() {
                    "top" => -Vec2::Y,
                    "right" => Vec2::X,
                    "bottom" => Vec2::Y,
                    _ => -Vec2::X,
                });
                let sharp = sharpest(way, outs, node["links"][0]["size"].as_f64().unwrap() as f32);
                assert!(sharp < 2.2, "{at}: turns {sharp} times as sharply as a round");
                for (end, (from, to)) in [(0.0, 0.01), (1.0, 0.99)].into_iter().enumerate() {
                    let out = outs[end];
                    let leaves = (point(to) - point(from)).normalize().dot(out);
                    assert!(leaves > 0.99, "{at}: end {end} leaves aslant, {leaves}");
                    let least = (1..100).map(|at| (point(at as f32 / 100.0) - point(from)).dot(out));
                    let other = (point(1.0 - from) - point(from)).dot(out);
                    assert!(
                        least.fold(f32::MAX, f32::min) > other.min(0.0),
                        "{at}: end {end} goes back behind its side"
                    );
                    behind += usize::from(other.abs() > 0.2 * apart.max_element());
                }
                seen += 1;
            }
        }
    }
    assert!(seen > 4 && behind > 2, "{seen} relations, {behind} behind a side");
}

/// However many nodes there are, no line runs over a name or a frame that is
/// not its own, and none floats between two that it does not reach: a leaf
/// with too little source for its line is not the one that is drawn.
#[test]
fn test_from_source_lines_reach_their_own_names_alone() {
    for (packages, modules) in [(5, 4), (8, 3), (1, 20)] {
        let dir = checkout(&workspace(packages, modules));
        for nodes in [MIN_NODES, 40, NODES, MAX_NODES] {
            let at = format!("{packages} of {modules}, {nodes} nodes");
            let (map, _) = from_source(&dir.join("plot"), nodes).unwrap();
            let stood = stood_on(&map);
            assert!(stood.is_empty(), "{at}: {stood:?}");
            let (document, projector) = projected(&map);
            let mut lines = 0;
            // A module is drawn for what it holds, however short its own line.
            for node in nodes_of(&map).iter().filter(|node| node["frame"].is_null()) {
                let held = NodeIdent(node["id"].as_u64().unwrap() as u32);
                for child in document.children(document.node_by_ident(held).unwrap()) {
                    if let Some(DocElement::Connector(_) | DocElement::Link(_)) = document.get(child) {
                        let (covers, name) = (covered(&projector, child), said(node));
                        assert!(covers > 0.65, "{at}: the line of {name} floats: {covers}");
                        lines += 1;
                    }
                }
            }
            assert!(lines > 0, "{at}: no line");
            if nodes >= NODES {
                let (_, crossed) = crossed(&map);
                assert!(crossed.is_empty(), "{at}: {crossed:?}");
            }
        }
    }
}

/// A leaf with little source gives its seat to another alone: where there is
/// none to take it, all are drawn, and the line of each reaches its name.
#[test]
fn test_from_source_keeps_short_leaves_where_no_other_is() {
    let names = ["Red", "Green", "Blue", "Yellow", "Pink", "Cyan"];
    let dir = checkout(&package(
        "hues",
        &names.map(|name| format!("pub struct {name};\n")).concat(),
    ));
    let (map, _) = from_source(&dir.join("plot"), NODES).unwrap();
    let nodes = nodes_of(&map);
    let titles = titles(&nodes);
    assert!(names.iter().all(|name| titles.contains(name)), "{titles:?}");
    let (document, projector) = projected(&map);
    for name in names {
        let node = nodes.iter().find(|node| said(node) == name).unwrap();
        let held = NodeIdent(node["id"].as_u64().unwrap() as u32);
        let mut held = document.children(document.node_by_ident(held).unwrap());
        let line = held.find(|child| matches!(document.get(*child), Some(DocElement::Connector(_))));
        let covers = covered(&projector, line.unwrap());
        assert!(covers > 0.75, "the line of {name} floats: {covers}");
    }
}

/// No `mod` line declares a folder that holds modules and no file of its own:
/// its line says what stands below it.
#[test]
fn test_from_source_draws_a_line_to_a_folder_nothing_declares() {
    let mut files = package("plot", "pub struct Bed;\n");
    files.push(file(
        "plot/build/deep/probe.rs",
        "use core::fmt::Debug;\npub struct Rake {\n    pub teeth: usize,\n}\n",
    ));
    let (nodes, _) = drawn(&files, NODES);
    let titles = titles(&nodes);
    assert!(titles.contains(&"deep"), "{titles:?}");
    let [held, links] = lines(&nodes);
    let blank = |line: &&&str| line.trim().is_empty();
    assert_eq!(held.iter().chain(&links).filter(blank).count(), 0, "{held:?}");
}

/// How much further apart than in running text each line's letters stand, in
/// shares of their size: the middle one of its steps from a letter of a word
/// to the next, where the line lies so level that a step is as long as the
/// letter is wide. Lines with fewer than eight such steps are left out.
fn openings(map: &str) -> Vec<f32> {
    let (document, projector) = projected(map);
    let opening = |id: NodeId| {
        let RunShape::Path { run, placed } = projector.laid(id)?.shaped() else {
            return None;
        };
        let text = run.buffer.layout_runs().next()?.text;
        let glyphs: Vec<_> = run.layout_glyphs().collect();
        let steps = placed.glyphs.windows(2).filter_map(|two| {
            let (one, next) = (glyphs[two[0].glyph as usize], glyphs[two[1].glyph as usize]);
            let way = two[1].pos - two[0].pos;
            let word = one.end == next.start && !text[one.start..next.end].contains(' ');
            (word && way.y.abs() < 0.2 * way.x.abs()).then(|| (way.length() - one.w) / one.font_size)
        });
        let mut steps: Vec<f32> = steps.collect();
        steps.sort_by(f32::total_cmp);
        (steps.len() >= 8).then(|| steps[steps.len() / 2])
    };
    let lines = document.tree().descendants().filter(|id| {
        let held = document.get(*id);
        matches!(held, Some(DocElement::Connector(_) | DocElement::Link(_)))
    });
    lines.filter_map(opening).collect()
}

/// The letters of one line stand as close as those of the next: a text the
/// engine would have to draw apart is not one a line is given.
#[test]
fn test_from_source_lines_are_evenly_spaced() {
    let dir = checkout(&workspace(4, 4));
    let (map, _) = from_source(&dir.join("plot"), 90).unwrap();
    let mut open = openings(&map);
    open.sort_by(f32::total_cmp);
    let (least, most) = (open[open.len() / 10], open[open.len() - 1 - open.len() / 10]);
    assert!(
        open.len() > 20 && most - least < 0.1,
        "{least} to {most}: {open:?}"
    );
}

/// On the largest round as on the usual one, a line says as much as its way
/// holds: of a hundred at the most five stand drawn apart.
#[test]
fn test_from_source_lines_fill_the_largest_round() {
    let dir = checkout(&workspace(5, 8));
    for nodes in [NODES, MAX_NODES] {
        let (map, _) = from_source(&dir.join("plot"), nodes).unwrap();
        let nodes = nodes_of(&map);
        let [held, _] = lines(&nodes);
        let blank = |line: &str| {
            line.split(|letter| letter != ' ')
                .filter(|run| run.len() > 2)
                .map(str::len)
                .sum::<usize>()
        };
        let apart: Vec<&&str> = held.iter().filter(|line| blank(line) * 10 > line.len()).collect();
        assert!(held.len() > 100 && apart.len() * 20 <= held.len(), "{apart:?}");
    }
}

/// A function's line goes on with its body, each literal as it is written,
/// and of a long body no more is kept than a line could say.
#[test]
fn test_from_source_keeps_the_head_of_a_body() {
    let dig = "pub fn dig() -> &'static str {\n    // softly\n    \"two  spaces\"\n}\n";
    let long = format!("pub fn long() {{ {} }}\n", "dig(); ".repeat(5000));
    let files = package("plot", &format!("{dig}{long}"));
    let files: Vec<SourceFile> = (files.into_iter())
        .map(|(path, text)| SourceFile { path, text })
        .collect();
    let (model, _) = Rust.read(&files);
    let body = |name: &str| &model.items.iter().find(|item| item.name == name).unwrap().body;
    assert_eq!(body("dig"), "{ \"two  spaces\" }");
    let kept = body("long");
    assert!(
        kept.starts_with("{ dig(); dig();") && kept.len() < 2000,
        "{}",
        kept.len()
    );
}

/// The map is a round: the types stand all the way about the middle, and
/// the whole is a little wider than it is high, for many packages and for
/// one.
#[test]
fn test_from_source_is_round() {
    for (packages, modules) in [(1, 5), (5, 4)] {
        let of = format!("{packages} packages of {modules} modules");
        let (nodes, _) = drawn(&workspace(packages, modules), NODES);
        let boxes: Vec<[f64; 4]> = nodes.iter().map(reach).collect();
        let far =
            |side: usize, most: fn(f64, f64) -> f64| boxes.iter().map(|it| it[side]).reduce(most).unwrap();
        let wide = far(2, f64::max) - far(0, f64::min);
        let high = far(3, f64::max) - far(1, f64::min);
        assert!((1.05..1.7).contains(&(wide / high)), "{of}: {wide} by {high}");
        let root = nodes.iter().position(|node| node["parent"].is_null()).unwrap();
        let middle = |at: usize| [0, 1].map(|side| (boxes[at][side] + boxes[at][side + 2]) / 2.0);
        let center = middle(root);
        let mut parts = [0; 8];
        for at in (0..nodes.len()).filter(|at| nodes[*at]["frame"].is_null()) {
            let [x, y] = middle(at);
            let turn = ((y - center[1]) / high).atan2((x - center[0]) / wide) / std::f64::consts::TAU;
            parts[(turn.rem_euclid(1.0) * 8.0) as usize % 8] += 1;
        }
        assert!(parts.iter().all(|part| *part > 0), "{of}: {parts:?}");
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
        ("src/target/mod.rs", "Aimed"),
        ("target/debug/out.rs", "Built"),
        ("made/CACHEDIR.TAG", ""),
        ("made/lib.rs", "Cached"),
        (".hidden/lib.rs", "Hidden"),
        ("other/.git/HEAD", ""),
        ("other/src/lib.rs", "Nested"),
        ("linked/.git", ""),
        ("linked/src/lib.rs", "Worktree"),
    ] {
        files.push(file(&format!("seed/{path}"), &format!("pub struct {name};")));
    }
    files.push(file(
        "seed/src/made.rs",
        "// @generated by a tool\npub struct Made;",
    ));
    let dir = checkout(&files);
    let (map, account) = from_source(&dir.join("plot"), NODES).unwrap();
    // `target` is a build's folder beside a `Cargo.toml` alone.
    assert!(map.contains("Kept") && map.contains("Aimed"));
    for name in [
        "Inline", "Whole", "Foreign", "Beside", "Made", "Built", "Cached", "Hidden", "Nested", "Worktree",
    ] {
        assert!(!map.contains(name), "{name} is on the map");
    }
    for folder in ["linked", "other"] {
        let says = format!("skipped seed/{folder}: another checkout\n");
        assert!(account.contains(&says), "{account}");
    }
    assert_eq!(account.matches("skipped ").count(), 2, "{account}");
}

/// What git keeps of a repository is data as well, and none of it is read:
/// no command that its configuration names is run, and no path that its
/// index names is opened.
#[cfg(unix)]
#[test]
fn test_from_source_takes_nothing_from_git() {
    let dir = checkout(&package("seed", "pub struct Kept;"));
    let (git, ran) = (dir.join("plot/.git"), dir.join("ran"));
    let secret = dir.join("secret.rs");
    std::fs::write(&secret, "pub struct Secret;").unwrap();
    for folder in ["objects", "refs"] {
        std::fs::create_dir(git.join(folder)).unwrap();
    }
    std::fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    // A promised object that is not there sends git to the remote, through
    // the command that the repository names.
    let command = format!("touch {}", ran.display());
    std::fs::write(
        git.join("config"),
        format!(
            "[core]\nrepositoryformatversion = 1\nfsmonitor = {command}\nsshCommand = {command}\n\
             [extensions]\npartialClone = origin\n\
             [remote \"origin\"]\nurl = ssh://none/none\npromisor = true\n"
        ),
    )
    .unwrap();
    // One entry, a regular file, under the absolute path; the checksum of
    // zeros is one git takes for not written.
    let path = secret.to_str().unwrap().as_bytes();
    let mut index = b"DIRC\0\0\0\x02\0\0\0\x01".to_vec();
    index.extend([0; 24]);
    index.extend([0, 0, 0x81, 0xa4]);
    index.extend([0; 32]);
    index.extend((path.len() as u16).to_be_bytes());
    index.extend(path);
    index.resize(12 + (62 + path.len()) / 8 * 8 + 8, 0);
    index.extend([0; 20]);
    std::fs::write(git.join("index"), index).unwrap();

    let (map, account) = from_source(&dir.join("plot"), NODES).unwrap();
    assert!(map.contains("Kept") && !map.contains("Secret"));
    assert!(!account.contains("skipped"), "{account}");
    assert!(!ran.exists(), "a command of the repository's was run");
}

/// The files are read in the order of their paths, whatever order they
/// came to the disk in.
#[test]
fn test_from_source_reads_in_the_order_of_the_paths() {
    let names = ["m", "a", "z", "k", "b", "y", "c", "x", "d", "w"];
    let files: Vec<_> = names
        .iter()
        .flat_map(|name| [format!("{name}/lib.rs"), format!("{name}.rs")])
        .map(|path| file(&path, ""))
        .collect();
    let dir = checkout(&files);
    let read = super::checkout::read(&dir.join("plot"), |_| true).unwrap();
    let paths: Vec<String> = read.files.into_iter().map(|file| file.path).collect();
    let mut sorted: Vec<String> = files.into_iter().map(|(path, _)| path).collect();
    sorted.sort();
    assert_eq!(paths, sorted);
}

/// A `#` is an attribute's with a bracket after it. Any other is source,
/// and is drawn.
#[test]
fn test_from_source_keeps_the_marks_of_a_macro() {
    let body = "quote!(#a #(#b),* #!c #{d})";
    let text = format!("pub struct Kept;\n#[inline]\npub fn made() {{ #![allow(unused)] {body} }}");
    let source = SourceFile {
        path: "src/lib.rs".into(),
        text,
    };
    let manifest = SourceFile {
        path: "Cargo.toml".into(),
        text: "[package]\nname = \"seed\"".into(),
    };
    let (model, skipped) = Rust.read(&[manifest, source]);
    assert_eq!(skipped, []);
    let made = model.items.iter().find(|item| item.name == "made").unwrap();
    assert_eq!(made.body, format!("{{ {body} }}"));
}

/// A package is named by what its `Cargo.toml` says as TOML, however that
/// is spelled, and a file that is none is named.
#[test]
fn test_from_source_reads_a_manifest_as_toml() {
    let named = |manifest: &str| {
        let manifest = SourceFile {
            path: "Cargo.toml".into(),
            text: manifest.into(),
        };
        let (model, skipped) = Rust.read(&[manifest]);
        let packages = model.items.into_iter().filter(|item| item.kind == Kind::Package);
        let said: Vec<_> = packages.map(|item| (item.name, item.signature)).collect();
        (said, skipped)
    };
    for (manifest, says) in [
        (
            "[package] # comment\nname = \"seed\" # its own",
            "name = \"seed\"",
        ),
        ("[ package ]\nedition = \"2021\"\nname='seed'", "name='seed'"),
        ("package.name = \"seed\"", "name = \"seed\""),
        ("package = { name = \"seed\" }", "name = \"seed\""),
    ] {
        let seed = vec![("seed".to_string(), says.to_string())];
        assert_eq!(named(manifest), (seed, vec![]), "{manifest}");
    }
    let quoted = "[workspace]\nsays = \"\"\"\n[package]\nname = \"no\"\n\"\"\"";
    for none in [quoted, "[package]\nname = 3", "[package]\nname = \"a\\u202eb\""] {
        assert_eq!(named(none), (vec![], vec![]), "{none}");
    }
    let (said, skipped) = named("[package\nname = \"seed\"");
    assert_eq!(said, []);
    assert!(
        skipped.len() == 1 && skipped[0].1.starts_with("not TOML: "),
        "{skipped:?}"
    );
}

/// A mark that turns the text around it, or ends a line, does not reach
/// the map, from a literal, a path, a manifest or the folder's name.
#[test]
fn test_from_source_draws_no_mark_that_is_not_seen() {
    let marks = [
        '\u{61c}', '\u{200e}', '\u{200f}', '\u{2028}', '\u{2029}', '\u{202a}', '\u{202e}', '\u{2066}',
        '\u{2069}',
    ];
    for mark in marks {
        let files = [
            (
                "Cargo.toml",
                "[workspace.dependencies]\na = { path = \"?a\" }\nb = \"?\"".into(),
            ),
            ("a/Cargo.toml", "[package]\nname = \"a\"".into()),
            (
                "a/src/lib.rs",
                "pub struct Kept;\npub fn first() { say(\"one?two\") }".to_string(),
            ),
            ("a/src/b?.rs", "pub struct Lost;".into()),
            ("b/Cargo.toml", "[package]\nname = \"b\"".into()),
            ("b/src/lib.rs", "pub struct Other;".into()),
        ];
        let put = |text: &str| text.replace('?', &mark.to_string());
        let files: Vec<_> = files
            .iter()
            .map(|(path, text)| file(&put(path), &put(text)))
            .collect();
        let dir = checkout(&files);
        let root = dir.join(&format!("plot{mark}x"));
        std::fs::rename(dir.join("plot"), &root).unwrap();
        let (map, account) = from_source(&root, NODES).unwrap();
        assert!(map.contains("Kept") && map.contains("plot x"), "{map}");
        assert!(!map.contains(mark) && !account.contains(mark), "{mark:?}");
        assert!(account.contains("a control character in its path"), "{account}");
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

/// A link is not followed out of the repository, neither a file's nor a
/// folder's.
#[cfg(unix)]
#[test]
fn test_from_source_follows_no_link() {
    let dir = checkout(&package("seed", "pub struct Kept;"));
    std::fs::create_dir(dir.join("outside")).unwrap();
    std::fs::write(dir.join("outside/secret.rs"), "pub struct Secret;").unwrap();
    let source = dir.join("plot/seed/src");
    std::os::unix::fs::symlink(dir.join("outside/secret.rs"), source.join("link.rs")).unwrap();
    std::os::unix::fs::symlink(dir.join("outside"), source.join("deep")).unwrap();
    let (map, account) = from_source(&dir.join("plot"), NODES).unwrap();
    assert!(map.contains("Kept") && !map.contains("Secret"));
    for link in ["deep", "link.rs"] {
        let says = format!("skipped seed/src/{link}: a link; links are not followed\n");
        assert!(account.contains(&says), "{account}");
    }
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

    // Rust that was read, and has nothing of what is drawn.
    let refused = |files: &[(String, String)]| {
        let dir = checkout(files);
        from_source(&dir.join("plot"), NODES).unwrap_err()
    };
    let macros = refused(&package("seed", "#[macro_export]\nmacro_rules! one { () => {} }"));
    assert!(macros.contains("only macros, constants or nothing"), "{macros}");
    let loose = refused(&[file("main.rs", "pub struct Loose;")]);
    assert!(loose.contains("no Cargo.toml here names a package"), "{loose}");
    // The one file that there is does not parse, and is named.
    let broken = refused(&package("seed", "pub struct Broken {"));
    assert!(broken.contains("\nskipped seed/src/lib.rs: "), "{broken}");
    let huge = refused(&[file("lib.rs", &" ".repeat(MAX_FILE_BYTES as usize + 1))]);
    assert!(
        huge.starts_with("no file here could be read\nskipped lib.rs: larger"),
        "{huge}"
    );
    let mut many = package("seed", "");
    many.extend((0..14).map(|n| file(&format!("seed/src/m{n:02}.rs"), "struct {")));
    let many = refused(&many);
    assert!(
        many.contains("m09.rs") && !many.contains("m10.rs") && many.ends_with("\nand 4 more"),
        "{many}"
    );
}

/// The help names the numbers the tool holds to.
#[test]
fn test_from_source_help_names_its_bounds() {
    let help = crate::USAGE.split_whitespace().collect::<Vec<_>>().join(" ");
    for says in [
        format!("from {MIN_NODES} to {MAX_NODES}, {NODES} unless told"),
        format!("larger than {} MiB", MAX_FILE_BYTES >> 20),
        format!("more than {} MiB of source", MAX_TOTAL_BYTES >> 20),
        format!("more than {MAX_DEPTH} folders deep"),
        format!("more than {MAX_ENTRIES} files and folders"),
    ] {
        assert!(help.contains(&says), "the help does not say: {says}");
    }
}
