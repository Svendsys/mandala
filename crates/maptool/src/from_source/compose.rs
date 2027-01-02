// SPDX-License-Identifier: MPL-2.0

//! The map of a [`Plan`], colored, lettered and framed: a mandala. The
//! repository stands in the middle, its branches round it, their arms round
//! those, and the leaves on an outer rim ([`round`]). Every line between two
//! of them is the source that binds the two ([`code`]), in letters that grow
//! smaller from the middle out.

use baumhard::font::fonts::{acquire_font_system_write, app_font_by_family, measure_text_block_unbounded};
use baumhard::font::metric_cache::glyph_advance;
use serde_json::{json, Value};
use std::collections::BTreeSet;

use super::choose::{Arm, Plan};
use super::code::{self, Line};
use super::model::{Kind, Model};
use super::round::{self, Hung, Pair, Side};

pub const FONT: &str = "Galatia SIL";
const NIGHT: &str = "#07070e";
const TITLE: &str = "#fff1d0";
const GOLD: &str = "#f2d08a";
const BRONZE: &str = "#c9a86a";
const VIOLET: &str = "#8f86c8";
const TYPE: &str = "#f4ead2";
/// A branch's own color, the heaviest first.
const HUES: [&str; 8] = [
    "#78cfc6", "#ee90ac", "#7fb2ee", "#8fc97e", "#f0a080", "#bd9ff0", "#c8cf7a", "#f2c078",
];

const LEAF_SIZE: f64 = 52.0;
/// The letters of a line to a branch, to an arm and to a leaf, and of one
/// that says a relation.
const CODE: [f64; 4] = [46.0, 38.0, 31.0, 24.0];
/// A node with a frame: its height, how far its rings reach past it, and
/// the size of its letters.
const ROOT: (f64, f64, f64) = (460.0, 165.0, 150.0);
const ROOT_WIDTH: f64 = 800.0;
const BRANCH: (f64, f64, f64) = (210.0, 66.0, 74.0);
const ARM: (f64, f64, f64) = (140.0, 36.0, 54.0);
/// How much of a definition the line to a leaf may say, in bytes.
const LEAF_SAYS: usize = 200;
/// The longest declaration a line to a branch is made long enough for.
const DECLARED: usize = 16;
/// Two leaves that stand in a relation stand no further apart than this.
const NEAR: usize = 6;

/// A map being written.
struct Map<'a> {
    model: &'a Model,
    nodes: Vec<Value>,
    lines: Vec<Line>,
    /// The names in rings so far: a map says each once.
    said: BTreeSet<&'a str>,
    /// The functions a line says already.
    told: BTreeSet<usize>,
}

/// A leaf on the map.
struct Leaf {
    item: usize,
    id: usize,
    hung: Hung,
}

/// The map of `plan`, in the saver's spelling.
pub fn compose(model: &Model, plan: &Plan) -> Result<String, String> {
    let arms = || plan.branches.iter().flat_map(|branch| &branch.arms);
    let leaves: Vec<usize> = arms().flat_map(|arm| arm.leaves.iter().copied()).collect();
    let mut map = Map {
        model,
        nodes: Vec::new(),
        lines: Vec::new(),
        said: leaves
            .iter()
            .map(|leaf| model.items[*leaf].name.as_str())
            .collect(),
        // What a leaf is or holds is its own line's to say.
        told: leaves
            .iter()
            .flat_map(|leaf| {
                let text = definition(model, *leaf);
                let says = move |item: &usize| {
                    let at = text.find(&model.items[*item].signature);
                    at.is_some_and(|at| at < LEAF_SAYS)
                };
                std::iter::once(*leaf).chain(held(model, *leaf).filter(says))
            })
            .collect(),
    };
    // Lines from the branch itself run out between its arms.
    let ordered: Vec<Vec<&Arm>> = plan
        .branches
        .iter()
        .map(|branch| {
            let (mut noded, own): (Vec<&Arm>, Vec<&Arm>) =
                branch.arms.iter().partition(|arm| arm.node.is_some());
            let middle = noded.len() / 2;
            noded.splice(middle..middle, own);
            noded
        })
        .collect();
    let petals: Vec<round::Petal> = plan
        .branches
        .iter()
        .zip(&ordered)
        .map(|(branch, arms)| round::Petal {
            size: (plan.root != Some(branch.item)).then(|| framed(branch_size(&branch.label), BRANCH.1)),
            line: declared(&model.items[branch.item].signature),
            arms: arms
                .iter()
                .map(|arm| round::Arm {
                    size: arm
                        .node
                        .as_ref()
                        .map(|(_, label, _)| framed(arm_size(label), ARM.1)),
                    leaves: arm
                        .leaves
                        .iter()
                        .map(|leaf| leaf_size(&model.items[*leaf].name))
                        .collect(),
                })
                .collect(),
        })
        .collect();
    let laid = round::lay(framed((ROOT_WIDTH, ROOT.0), ROOT.1), &petals)
        .ok_or("the map has no room for its nodes; ask for fewer with --nodes")?;

    let root = map.node(&plan.title, (0.0, 0.0), (ROOT_WIDTH, ROOT.0), ROOT.2, TITLE);
    let (inner, outer) = (map.words(&plan.names, 78), map.words(&plan.others, 112));
    map.nodes[root - 1]["frame"] = json!({ "rings": rings([
        inner.map(|text| letters(&text, 0.085, GOLD, "✦")),
        outer.map(|text| letters(&text, 0.068, BRONZE, "·")),
        Some(ornament("✦ ", 0.055, &format!("{VIOLET}b8"), 7.0)),
    ]) });
    let mut hung = Vec::new();
    for (at, ((branch, arms), laid)) in plan.branches.iter().zip(&ordered).zip(&laid).enumerate() {
        let hue = HUES[at % HUES.len()];
        let mut holder = root;
        if let Some(place) = &laid.node {
            let size = branch_size(&branch.label);
            holder = map.node(&branch.label, place.place.middle, size, BRANCH.2, hue);
            let names = map.words(&branch.names, 56);
            map.nodes[holder - 1]["frame"] = json!({ "rings": rings([
                names.map(|text| letters(&text, 0.15, &format!("{hue}d0"), "✦")),
                Some(ornament("✦ ", 0.1, &format!("{hue}90"), 7.0)),
            ]) });
            let module = model.items[branch.item].kind != Kind::Package;
            let source = map.telling(branch.item, if module { &branch.names } else { &[] });
            map.connect(holder, root, place, source, CODE[0], hue);
        }
        for (arm, laid) in arms.iter().zip(&laid.arms) {
            let mut stem = holder;
            if let (Some((item, label, names)), Some(place)) = (&arm.node, &laid.node) {
                stem = map.node(label, place.place.middle, arm_size(label), ARM.2, hue);
                let words = map.words(names, 44);
                map.nodes[stem - 1]["frame"] = json!({ "rings": rings([
                    Some(match words {
                        Some(text) => letters(&text, 0.165, &format!("{hue}b0"), "·"),
                        None => ornament("· ", 0.165, &format!("{hue}90"), 4.0),
                    }),
                ]) });
                let source = map.telling(*item, names);
                map.connect(stem, holder, place, source, CODE[1], &format!("{hue}f0"));
            }
            for (leaf, place) in arm.leaves.iter().zip(&laid.leaves) {
                let thing = &model.items[*leaf];
                let color = match thing.kind {
                    Kind::Type => TYPE.to_string(),
                    _ => between(hue, TYPE),
                };
                let id = map.node(
                    &thing.name,
                    place.place.middle,
                    place.place.size,
                    LEAF_SIZE,
                    &color,
                );
                map.connect(
                    id,
                    stem,
                    place,
                    definition(model, *leaf),
                    CODE[2],
                    &format!("{hue}e0"),
                );
                hung.push(Leaf {
                    item: *leaf,
                    id,
                    hung: *place,
                });
            }
        }
    }
    map.relate(plan, hung);
    map.finish(&plan.title)
}

/// The size of a box of `size` with its rings, which reach `past` it.
fn framed(size: Pair, past: f64) -> Pair {
    (size.0 + 2.0 * past, size.1 + 2.0 * past)
}

fn branch_size(label: &str) -> Pair {
    ((measure(label, BRANCH.2).0 + 130.0).max(310.0), BRANCH.0)
}

/// How long a line to a branch is that has room for its `declaration`, set
/// level and set upright, or nothing where no line is made that long.
fn declared(declaration: &str) -> Pair {
    let letters = declaration.chars().count();
    let fits = |long: f64| if letters <= DECLARED { long } else { 0.0 };
    (
        fits(advance(declaration, CODE[0])),
        fits(1.15 * 1.2 * CODE[0] * letters as f64),
    )
}

fn arm_size(label: &str) -> Pair {
    ((measure(label, ARM.2).0 + 84.0).max(210.0), ARM.0)
}

fn leaf_size(name: &str) -> Pair {
    let (wide, high) = measure(name, LEAF_SIZE);
    (wide + 24.0, high)
}

/// The items that `item` holds.
fn held(model: &Model, item: usize) -> impl Iterator<Item = usize> + '_ {
    (item + 1..model.items.len()).filter(move |other| model.items[*other].parent == Some(item))
}

/// A leaf's definition, a function's with its body, and after it the
/// signatures of the functions it holds, but for those it says already.
fn definition(model: &Model, item: usize) -> String {
    let own = &model.items[item];
    let mut text = match own.body.as_str() {
        "" => own.signature.clone(),
        body => format!("{} {body}", own.signature),
    };
    for public in [true, false] {
        let held = held(model, item).map(|function| &model.items[function]);
        for function in held.filter(|function| function.public == public) {
            if text.len() < 600 && !text.contains(&function.signature) {
                text.push(' ');
                text.push_str(&function.signature);
            }
        }
    }
    text
}

impl<'a> Map<'a> {
    /// Add a node of `size` about `middle` and return its id.
    fn node(&mut self, text: &str, middle: Pair, size: Pair, letters: f64, color: &str) -> usize {
        let id = self.nodes.len() + 1;
        let (_, tall) = measure(text, letters);
        self.nodes.push(json!({
            "id": id,
            "position": [(middle.0 - size.0 / 2.0).round(), (middle.1 - size.1 / 2.0).round()],
            "min_size": [size.0.round(), size.1.round()],
            "shape": "ellipse",
            "sections": [{
                "offset": [0, ((size.1 - tall) / 2.0).round()],
                "min_size": [size.0.round(), 0],
                "align": "center",
                "font": FONT,
                "size": letters,
                "color": color,
                "spans": [{ "text": text }],
            }],
        }));
        id
    }

    /// Hang node `id` from `parent` by a line of `source`.
    fn connect(&mut self, id: usize, parent: usize, hung: &Hung, source: String, size: f64, color: &str) {
        let node = &mut self.nodes[id - 1];
        node["parent"] = json!(parent);
        node["connector"] = json!({ "color": color, "anchors": [hung.from.name(), hung.to.name()] });
        self.lines.push(Line {
            at: format!("/nodes/{}/connector", id - 1),
            node: id as u32,
            link: false,
            source,
            size,
        });
    }

    /// What the source says `item` is, and after it the functions of
    /// `names` that no line says yet: more than a line has room for.
    fn telling(&mut self, item: usize, names: &[usize]) -> String {
        let mut text = self.model.items[item].signature.clone();
        for name in names {
            if text.chars().count() > 260 {
                break;
            }
            let signature = &self.model.items[*name].signature;
            if !signature.is_empty() && self.told.insert(*name) {
                if !text.is_empty() {
                    text.push(' ');
                }
                text.push_str(signature);
            }
        }
        text
    }

    /// As many of the names of `items` not said yet as `letters` letters
    /// hold, on two lines that are as long: a ring's.
    fn words(&mut self, items: &[usize], letters: usize) -> Option<String> {
        let mut lines = [String::new(), String::new()];
        let long = |line: &str| line.chars().count();
        for item in items {
            let name = self.model.items[*item].name.as_str();
            let line = usize::from(long(&lines[1]) < long(&lines[0]));
            let line = &mut lines[line];
            if long(line) + long(name) > letters / 2 || !self.said.insert(name) {
                continue;
            }
            if !line.is_empty() {
                line.push_str(" · ");
            }
            line.push_str(name);
        }
        lines
            .iter()
            .any(|line| !line.is_empty())
            .then(|| lines.join("\n").trim_end().to_string())
    }

    /// Draw the strongest relations between leaves that stand near each
    /// other, each the words that make it, along an arc outside the rim. Of
    /// two that would cross the stronger is drawn, and one a leaf.
    fn relate(&mut self, plan: &Plan, mut leaves: Vec<Leaf>) {
        let angle = |leaf: &Leaf| {
            let (x, y) = leaf.hung.place.middle;
            (y / 0.75).atan2(x)
        };
        leaves.sort_by(|a, b| angle(a).total_cmp(&angle(b)));
        let count = leaves.len();
        let mut drawn: Vec<(usize, usize, Pair)> = Vec::new();
        for (from, to, text) in &plan.relations {
            if drawn.len() >= count / 7 {
                break;
            }
            let find = |item: &usize| leaves.iter().position(|leaf| leaf.item == *item);
            let (Some(from), Some(to)) = (find(from), find(to)) else { continue };
            // The shorter way round from the one to the other.
            let way = (to + count - from) % count;
            let (first, far) = if way <= count - way {
                (from, way)
            } else {
                (to, count - way)
            };
            let clear = |(other, long, _): &(usize, usize, Pair)| {
                let apart = (other + count - first) % count;
                let back = (first + count - other) % count;
                apart > far || back > *long || back + far < *long || apart + long < far
            };
            let met = |(other, long, _): &(usize, usize, Pair)| {
                let apart = (other + count - first) % count;
                let back = (first + count - other) % count;
                apart > far && back > *long
                    || apart > 0 && apart + long < far
                    || back > 0 && back + far < *long
            };
            if far > NEAR || !drawn.iter().all(|other| clear(other) && met(other)) {
                continue;
            }
            let (a, b) = (&leaves[from], &leaves[to]);
            let wide = advance(text, 1.0) / text.chars().count().max(1) as f64;
            let (leave, arrive) = (a.hung.to.opposite(), b.hung.to.opposite());
            let (start, end) = (a.hung.place.at(leave), b.hung.place.at(arrive));
            let middle = ((start.0 + end.0) / 2.0, (start.1 + end.1) / 2.0);
            let chord = (end.0 - start.0).hypot(end.1 - start.1).max(1.0);
            let mut out = ((start.1 - end.1) / chord, (end.0 - start.0) / chord);
            if out.0 * middle.0 + out.1 * middle.1 < 0.0 {
                out = (-out.0, -out.1);
            }
            let past = |point: Pair| (point.0 - middle.0) * out.0 + (point.1 - middle.1) * out.1;
            // Beyond every name it goes round, and every line that is inside.
            let between = (0..=far).flat_map(|step| {
                let place = &leaves[(first + step) % count].hung.place;
                [Side::Top, Side::Right, Side::Bottom, Side::Left].map(|side| past(place.at(side)))
            });
            let inside = drawn
                .iter()
                .filter(|(other, long, _)| (other + count - first) % count + long < far)
                .map(|(_, _, peak)| past(*peak));
            let least = between.chain(inside).fold(0.0, f64::max) + 60.0;
            // How many of its letters an arc holds at the size of one.
            let holds = |bulge: f64| {
                let peak = (middle.0 + out.0 * bulge, middle.1 + out.1 * bulge);
                let half = |(a, b): (Pair, Pair)| {
                    let (across, down) = ((b.0 - a.0).abs(), (b.1 - a.1).abs());
                    1.1 * (across * across + down * down) / (across * wide + down * 1.2).max(1.0)
                };
                half((start, peak)) + half((peak, end))
            };
            let bulge = (0.28 * chord).max(least);
            let size = holds(bulge) * 0.9 / text.chars().count() as f64;
            // One too long for its arc or lost on it is not drawn.
            if !(CODE[3]..1.5 * CODE[3]).contains(&size) {
                continue;
            }
            let size = size.min(1.3 * CODE[3]).round();
            drawn.push((first, far, (middle.0 + out.0 * bulge, middle.1 + out.1 * bulge)));
            let (id, to) = (a.id, b.id);
            self.nodes[id - 1]["links"] = json!([{
                "to": to, "color": format!("{VIOLET}b0"),
                "anchors": [leave.name(), arrive.name()],
                "control_points": [[(out.0 * bulge).round(), (out.1 * bulge).round()]],
            }]);
            self.lines.push(Line {
                at: format!("/nodes/{}/links/0", id - 1),
                node: id as u32,
                link: true,
                source: text.clone(),
                size,
            });
        }
    }

    /// The map's file, each line cut to its length. A relation its line has
    /// no room for is not drawn.
    fn finish(self, title: &str) -> Result<String, String> {
        let mut map = json!({ "format": 1, "name": title, "background": NIGHT, "nodes": self.nodes });
        let (mut document, cut) = code::write(&mut map, &self.lines)?;
        let broken = self.lines.iter().zip(cut).filter(|(line, cut)| line.link && *cut);
        let broken: Vec<usize> = broken.map(|(line, _)| line.node as usize - 1).collect();
        if !broken.is_empty() {
            for node in broken {
                if let Some(node) = map["nodes"][node].as_object_mut() {
                    node.remove("links");
                }
            }
            document = baumhard::document::format::file::load("the map drawn", map.to_string().as_bytes())?;
        }
        document.save_json().map_err(|e| e.to_string())
    }
}

/// The color halfway between two.
fn between(one: &str, other: &str) -> String {
    let part = |color: &str, at: usize| u32::from_str_radix(&color[at..at + 2], 16).unwrap_or(0);
    [1, 3, 5].iter().fold("#".to_string(), |color, at| {
        format!("{color}{:02x}", (part(one, *at) + part(other, *at)) / 2)
    })
}

fn letters(text: &str, size: f64, color: &str, side: &str) -> Value {
    json!({ "fit": { "fit": { "min": 0.6, "max": 1.15 } }, "size": size, "font": FONT, "color": color,
        "sides": { "content": side, "color": format!("{}90", &color[..7]) }, "spans": [{ "text": text }] })
}

fn ornament(text: &str, size: f64, color: &str, spacing: f64) -> Value {
    json!({ "fit": "repeat", "size": size, "font": FONT, "color": color, "spacing": spacing, "spans": [{ "text": text }] })
}

/// The rings there are, from the inside out.
fn rings<const N: usize>(rings: [Option<Value>; N]) -> Vec<Value> {
    let mut rings: Vec<Value> = rings.into_iter().flatten().collect();
    for (channel, ring) in rings.iter_mut().enumerate() {
        ring["channel"] = json!(channel);
    }
    rings
}

/// How wide and how tall `text` is at `size`.
fn measure(text: &str, size: f64) -> (f64, f64) {
    let face = app_font_by_family(FONT);
    let mut fonts = acquire_font_system_write("maptool::from_source");
    let block = measure_text_block_unbounded(&mut fonts, text, size as f32, size as f32 * 1.2, face);
    #[cfg(test)]
    baumhard::util::test_faces::hold_text(text, face, &mut fonts);
    (f64::from(block.width), f64::from(block.height))
}

/// How wide `word` is at `size`, letter by letter.
pub fn advance(word: &str, size: f64) -> f64 {
    let face = app_font_by_family(FONT);
    let width = word
        .chars()
        .map(|letter| f64::from(glyph_advance(face, size as f32, letter.encode_utf8(&mut [0; 4]))))
        .sum();
    #[cfg(test)]
    baumhard::util::test_faces::hold_text(
        word,
        face,
        &mut acquire_font_system_write("maptool::from_source tests"),
    );
    width
}
