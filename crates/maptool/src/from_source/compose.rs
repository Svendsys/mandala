// SPDX-License-Identifier: MPL-2.0

//! The map of a [`Plan`], placed, colored and lettered.
//!
//! The repository stands in the middle, its branches to its left and its
//! right, their arms beyond them, and the leaves furthest out on one oval.
//! Every leaf has a level of its own, and so has every arm and branch:
//! the run of levels its leaves take. That is what keeps any two nodes
//! apart, whatever the repository, and what lets the line to a leaf run
//! near enough to level to be read, for the line is the leaf's own source.

use baumhard::document::format::file;
use baumhard::font::fonts::{acquire_font_system_write, app_font_by_family, measure_text_block_unbounded};
use baumhard::font::metric_cache::glyph_advance;
use serde_json::{json, Value};
use std::collections::BTreeSet;

use super::choose::{Branch, Plan};
use super::model::{Kind, Model};

const FONT: &str = "Galatia SIL";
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

/// The height of a leaf's level.
const LEVEL: f64 = 64.0;
const LEAF_SIZE: f64 = 34.0;
const CODE_SIZE: f64 = 17.0;
/// What the levels of two arms, and of two branches, stand apart.
const ARM_GAP: f64 = 34.0;
const BRANCH_GAP: f64 = 90.0;
/// A node with a frame: its height, how far its rings reach past it, and
/// the size of its letters.
const ROOT: (f64, f64, f64) = (460.0, 165.0, 150.0);
const ROOT_WIDTH: f64 = 800.0;
const BRANCH: (f64, f64, f64) = (180.0, 62.0, 56.0);
const ARM: (f64, f64, f64) = (114.0, 32.0, 38.0);

/// A node or a path's text laid on a map, as its file says it.
struct Map<'a> {
    model: &'a Model,
    plan: &'a Plan,
    nodes: Vec<Value>,
    /// The names said already: a map says each once.
    said: BTreeSet<&'a str>,
}

/// Where a leaf stands: what a relation's line goes round.
struct Leaf {
    item: usize,
    id: usize,
    right: bool,
    /// The far end of its name from the middle, and its level.
    edge: f64,
    y: f64,
}

/// The map of `plan`, in the saver's spelling.
pub fn compose(model: &Model, plan: &Plan) -> Result<String, String> {
    let drawn = plan
        .branches
        .iter()
        .flat_map(|branch| &branch.arms)
        .flat_map(|arm| &arm.leaves);
    let said = drawn.map(|leaf| model.items[*leaf].name.as_str()).collect();
    let mut map = Map {
        model,
        plan,
        nodes: Vec::new(),
        said,
    };
    let root = map.node(
        None,
        &plan.title,
        (0.0, 0.0),
        (ROOT_WIDTH, ROOT.0),
        ROOT.2,
        TITLE,
        Value::Null,
    );
    let (inner, outer) = (map.words(&plan.names, 78), map.words(&plan.others, 112));
    map.nodes[root - 1]["frame"] = json!({ "rings": rings([
        inner.map(|text| letters(&text, 0.085, GOLD, "✦")),
        outer.map(|text| letters(&text, 0.068, BRONZE, "·")),
        Some(ornament("✦ ", 0.055, &format!("{VIOLET}b8"), 7.0)),
    ]) });

    let wings = wings(plan);
    let half = wings.iter().map(|wing| height(wing)).fold(0.0, f64::max) / 2.0;
    let mut leaves = Vec::new();
    for (right, wing) in [(false, &wings[0]), (true, &wings[1])] {
        // The shorter wing is opened out to the height of the other, so the
        // two end on one outline.
        let spare = (2.0 * half - height(wing)) / (wing.len() as f64 + 1.0);
        let mut top = -half + spare;
        for part in wing {
            let tall = part.height();
            map.branch(part, (top, tall, half), root, right, &mut leaves);
            top += tall + BRANCH_GAP + spare;
        }
    }
    relate(&mut map, &leaves, half);
    let text =
        json!({ "format": 1, "name": plan.title, "background": NIGHT, "nodes": map.nodes }).to_string();
    let mut document = file::load("the map drawn", text.as_bytes())?;
    document.save_json().map_err(|e| e.to_string())
}

/// A branch on one wing: all of it, or where it hangs from the root, some
/// of its arms' leaves.
struct Part<'a> {
    branch: &'a Branch,
    hue: &'static str,
    /// The branch's arms on this wing, each with the leaves it has here.
    arms: Vec<(usize, Vec<usize>)>,
}

impl Part<'_> {
    fn height(&self) -> f64 {
        let arms: f64 = self
            .arms
            .iter()
            .map(|(_, leaves)| arm_height(leaves.len()) + ARM_GAP)
            .sum();
        (arms - ARM_GAP).max(BRANCH.0 + 2.0 * BRANCH.1)
    }
}

fn arm_height(leaves: usize) -> f64 {
    (leaves as f64 * LEVEL).max(ARM.0 + 2.0 * ARM.1)
}

fn height(wing: &[Part]) -> f64 {
    wing.iter().map(|part| part.height() + BRANCH_GAP).sum::<f64>() - BRANCH_GAP
}

/// The branches shared between the left and the right so that both are as
/// tall, each wing's heaviest in its middle.
fn wings(plan: &Plan) -> [Vec<Part<'_>>; 2] {
    let mut wings = [Vec::new(), Vec::new()];
    let mut parts = Vec::new();
    for (at, branch) in plan.branches.iter().enumerate() {
        let hue = HUES[at % HUES.len()];
        let all = |side: Option<usize>| {
            let arms = branch.arms.iter().enumerate().map(|(at, arm)| {
                let leaves = arm
                    .leaves
                    .iter()
                    .enumerate()
                    .filter(|(at, _)| side.is_none_or(|side| at % 2 == side));
                (at, leaves.map(|(_, leaf)| *leaf).collect::<Vec<_>>())
            });
            let mut arms: Vec<_> = arms.filter(|(_, leaves)| !leaves.is_empty()).collect();
            // Lines from the branch itself run out between the arms, which
            // rise and fall on either side of them.
            if let Some(own) = arms.iter().position(|(at, _)| branch.arms[*at].node.is_none()) {
                let own = arms.remove(own);
                let heights: Vec<f64> = arms.iter().map(|(_, leaves)| arm_height(leaves.len())).collect();
                let lean = |at: &usize| {
                    (heights[..*at].iter().sum::<f64>() - heights[*at..].iter().sum::<f64>()).abs()
                };
                let middle = (0..=arms.len())
                    .min_by(|a, b| lean(a).total_cmp(&lean(b)))
                    .unwrap_or(0);
                arms.insert(middle, own);
            }
            Part { branch, hue, arms }
        };
        // What hangs from the root hangs from both its sides.
        if plan.root == Some(branch.item) || plan.branches.len() == 1 {
            for (side, wing) in wings.iter_mut().enumerate() {
                let part = all(Some(side));
                if !part.arms.is_empty() {
                    wing.push(part);
                }
            }
        } else {
            parts.push(all(None));
        }
    }
    parts.sort_by(|a, b| b.height().total_cmp(&a.height()));
    for part in parts {
        // As many on the one as on the other, where that costs little.
        let full = |wing: &[Part]| height(wing) + 2.0 * BRANCH_GAP * wing.len() as f64;
        let side = usize::from(full(&wings[1]) < full(&wings[0]));
        // Always at the end that keeps the heavier ones inside.
        let wing = &mut wings[side];
        let at = if wing.len() % 2 == side { 0 } else { wing.len() };
        wing.insert(at, part);
    }
    wings
}

/// How far out the oval of half height `half` is at the level `y`, of its
/// widest.
fn oval(y: f64, half: f64) -> f64 {
    (1.0 - (y / (half * 1.05)).powi(2)).max(0.0).sqrt()
}

impl<'a> Map<'a> {
    /// Add a node of `size` about `middle` and return its id.
    #[allow(clippy::too_many_arguments)]
    fn node(
        &mut self,
        parent: Option<usize>,
        text: &str,
        middle: (f64, f64),
        size: (f64, f64),
        letters: f64,
        color: &str,
        connector: Value,
    ) -> usize {
        let id = self.nodes.len() + 1;
        let (_, tall) = measure(text, letters);
        let mut node = json!({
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
        });
        if let Some(parent) = parent {
            node["parent"] = json!(parent);
            node["connector"] = connector;
        }
        self.nodes.push(node);
        id
    }

    /// As many of `names` not said yet as `letters` letters hold, on two
    /// lines that are as long: a ring's.
    fn words(&mut self, names: &'a [String], letters: usize) -> Option<String> {
        let mut lines = [String::new(), String::new()];
        let long = |line: &str| line.chars().count();
        for name in names {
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

    /// Lay `part` on the levels from `top` on, `tall` in all.
    #[allow(clippy::too_many_arguments)]
    fn branch(
        &mut self,
        part: &Part<'a>,
        (top, tall, half): (f64, f64, f64),
        root: usize,
        right: bool,
        leaves: &mut Vec<Leaf>,
    ) {
        let out = if right { 1.0 } else { -1.0 };
        let (near, far) = if right {
            ("left", "right")
        } else {
            ("right", "left")
        };
        let (branch, hue) = (part.branch, part.hue);
        let y = top + tall / 2.0;
        // A low map swings out less than a tall one.
        let swing = (half / 1100.0).clamp(0.3, 1.0);
        // Each tier starts beyond the one before it.
        let rooted = self.plan.root == Some(branch.item);
        let wide = (measure(&branch.label, BRANCH.2).0 + 130.0).max(310.0);
        let beside = y.abs() < (ROOT.0 + BRANCH.0) / 2.0 + ROOT.1 + BRANCH.1 + 60.0;
        let clear = if beside {
            ROOT_WIDTH / 2.0 + ROOT.1 + 200.0
        } else {
            130.0
        };
        let inner = (60.0 + 560.0 * swing * oval(y, half)).max(clear) + BRANCH.1;
        let (holder, side) = if rooted {
            (root, ROOT_WIDTH / 2.0 + ROOT.1)
        } else {
            let connector = json!({
                "fit": "repeat", "spacing": 8.0, "size": 28.0, "color": format!("{hue}c8"),
                "content": "✦", "anchors": ["auto", near],
            });
            let middle = (out * (inner + wide / 2.0), y);
            let id = self.node(
                Some(root),
                &branch.label,
                middle,
                (wide, BRANCH.0),
                BRANCH.2,
                hue,
                connector,
            );
            let names = self.words(&branch.names, 56);
            self.nodes[id - 1]["frame"] = json!({ "rings": rings([
                names.map(|text| letters(&text, 0.15, &format!("{hue}d0"), "✦")),
                Some(ornament("✦ ", 0.1, &format!("{hue}90"), 7.0)),
            ]) });
            (id, inner + wide + BRANCH.1)
        };
        let arms_from = side + 190.0;

        let used: f64 = part.arms.iter().map(|(_, leaves)| arm_height(leaves.len())).sum();
        let gap = (tall - used) / part.arms.len() as f64;
        let mut level = top + gap / 2.0;
        for (at, held) in &part.arms {
            let arm = &branch.arms[*at];
            let tall = arm_height(held.len());
            let arm_y = level + tall / 2.0;
            let (mut stem, mut edge) = (holder, side);
            if let Some((_, label, names)) = &arm.node {
                let wide = (measure(label, ARM.2).0 + 84.0).max(210.0);
                let from = (620.0 + 900.0 * swing * oval(arm_y, half)).max(arms_from) + ARM.1;
                // The arms above and below rise out of the branch's top and
                // foot, and only those beside it out of its side.
                let leave = match arm_y - y {
                    up if up < -1.8 * BRANCH.0 => "top",
                    down if down > 1.8 * BRANCH.0 => "bottom",
                    _ => far,
                };
                let connector = json!({
                    "fit": "repeat", "spacing": 7.0, "size": 28.0, "color": format!("{hue}b0"),
                    "content": "·", "anchors": [if rooted { far } else { leave }, near],
                });
                let middle = (out * (from + wide / 2.0), arm_y);
                stem = self.node(Some(holder), label, middle, (wide, ARM.0), ARM.2, hue, connector);
                let names = self.words(names, 44);
                self.nodes[stem - 1]["frame"] = json!({ "rings": rings([
                    Some(match names {
                        Some(text) => letters(&text, 0.165, &format!("{hue}b0"), "·"),
                        None => ornament("· ", 0.165, &format!("{hue}90"), 4.0),
                    }),
                ]) });
                edge = from + wide + ARM.1;
            }
            let first = arm_y - (held.len() as f64 - 1.0) * LEVEL / 2.0;
            for (row, item) in held.iter().enumerate() {
                let leaf_y = first + row as f64 * LEVEL;
                let from = (1380.0 + 1000.0 * swing * oval(leaf_y, half)).max(edge + 520.0);
                // Lines that leave one side together start a little way out.
                let length = run(from - edge, leaf_y - arm_y);
                let length = length - (36.0 * (held.len() as f64 - 1.0)).min(length / 4.0);
                let connector = code(&source(self.model, *item), length, hue, [far, near]);
                let thing = &self.model.items[*item];
                let (wide, high) = measure(&thing.name, LEAF_SIZE);
                let wide = wide + 24.0;
                let middle = (out * (from + wide / 2.0), leaf_y);
                let color = if thing.kind == Kind::Type {
                    TYPE.to_string()
                } else {
                    between(hue, TYPE)
                };
                let id = self.node(
                    Some(stem),
                    &thing.name,
                    middle,
                    (wide, high),
                    LEAF_SIZE,
                    &color,
                    connector,
                );
                leaves.push(Leaf {
                    item: *item,
                    id,
                    right,
                    edge: from + wide,
                    y: leaf_y,
                });
            }
            level += tall + gap;
        }
    }
}

/// Draw the strongest relations between leaves of one wing, outside the
/// oval, where nothing stands in their way. Of two that would cross, the
/// stronger is drawn.
fn relate(map: &mut Map, leaves: &[Leaf], half: f64) {
    let mut drawn: Vec<(usize, usize)> = Vec::new();
    let mut ends = vec![0; leaves.len()];
    for (from, to) in &map.plan.relations {
        if drawn.len() >= (leaves.len() / 6).max(3) {
            break;
        }
        let find = |item: &usize| leaves.iter().position(|leaf| leaf.item == *item);
        let (Some(from), Some(to)) = (find(from), find(to)) else { continue };
        let (upper, lower) = (from.min(to), from.max(to));
        let far = leaves[lower].y - leaves[upper].y > half * 0.6;
        // Leaves stand in order of their levels, one wing after the other.
        let meets = drawn.iter().any(|(top, end)| {
            (*top, *end) == (upper, lower)
                || *top < upper && upper < *end && *end < lower
                || upper < *top && *top < lower && lower < *end
        });
        if leaves[from].right != leaves[to].right || far || meets || ends[from].max(ends[to]) > 1 {
            continue;
        }
        drawn.push((upper, lower));
        ends[from] += 1;
        ends[to] += 1;
    }
    // Each runs outside those it goes round.
    drawn.sort_by_key(|(upper, lower)| (lower - upper, *upper));
    let mut lanes: Vec<f64> = Vec::new();
    for (at, (upper, lower)) in drawn.iter().enumerate() {
        let (a, b) = (&leaves[*upper], &leaves[*lower]);
        let widest = leaves[*upper..=*lower]
            .iter()
            .map(|leaf| leaf.edge)
            .fold(0.0, f64::max);
        let inside = drawn[..at]
            .iter()
            .zip(&lanes)
            .filter(|((top, end), _)| upper <= top && end <= lower);
        let lane = inside
            .map(|(_, lane)| lane + 48.0)
            .fold(widest + 70.0 + 0.06 * (b.y - a.y), f64::max);
        lanes.push(lane);
        let (side, out) = if a.right { ("right", 1.0) } else { ("left", -1.0) };
        let bulge = out * (lane - (a.edge + b.edge) / 2.0);
        let link = json!({
            "to": b.id, "fit": "repeat", "spacing": 9.0, "size": 18.0, "color": format!("{VIOLET}a8"),
            "content": "∙", "anchors": [side, side], "control_points": [[bulge.round(), 0]],
        });
        let node = &mut map.nodes[a.id - 1];
        match node.get_mut("links").and_then(Value::as_array_mut) {
            Some(links) => links.push(link),
            None => node["links"] = json!([link]),
        }
    }
}

/// The source a leaf's line is made of: its definition, and after it
/// those of the functions it holds.
fn source(model: &Model, item: usize) -> String {
    let held = model
        .items
        .iter()
        .skip(item + 1)
        .filter(|other| other.parent == Some(item) && other.public);
    let held = held.map(|function| function.signature.as_str());
    std::iter::once(model.items[item].signature.as_str())
        .chain(held)
        .take(40)
        .collect::<Vec<_>>()
        .join(" ")
}

/// A line of `length` made of as much of `source` as it has room for,
/// whole words, set to end where the line ends.
fn code(source: &str, length: f64, hue: &str, anchors: [&str; 2]) -> Value {
    let (mut wide, mut end) = (0.0, 0);
    let (mut text, mut room) = ("", 2.0 * advance(" ", CODE_SIZE));
    // A line may end after a word and where a bracket opens, never in a word.
    for piece in source.split_inclusive([' ', '<', '(']) {
        room += advance(piece, CODE_SIZE);
        if room > length * 1.05 {
            break;
        }
        end += piece.len();
        // Better a little short at the end of a clause than full in one.
        let clause = piece.trim_end().ends_with([',', ';', '}', ')', '>']);
        if room < length * 0.8 || clause || wide < length * 0.8 {
            (text, wide) = (source[..end].trim_end(), room);
        }
    }
    let mut text = format!(" {text} ");
    // What is too short even set large is followed by dots to the end.
    let fit = if wide * 1.3 < length {
        text.push_str("· ");
        json!({ "once": { "filler": "· " } })
    } else {
        json!({ "fit": { "min": 0.6, "max": 1.3 } })
    };
    json!({ "fit": fit, "size": CODE_SIZE, "color": format!("{hue}b0"),
        "anchors": anchors, "spans": [{ "text": text, "font": FONT }] })
}

/// How long a line is that leaves and arrives level, `across` and `down`.
fn run(across: f64, down: f64) -> f64 {
    let at = |t: f64| {
        let u = 1.0 - t;
        let handle = across * 0.5523;
        (
            3.0 * u * u * t * handle + 3.0 * u * t * t * (across - handle) + t * t * t * across,
            (3.0 * u * t * t + t * t * t) * down,
        )
    };
    let points: Vec<(f64, f64)> = (0..=32).map(|step| at(f64::from(step) / 32.0)).collect();
    points
        .windows(2)
        .map(|pair| (pair[1].0 - pair[0].0).hypot(pair[1].1 - pair[0].1))
        .sum()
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

fn advance(word: &str, size: f64) -> f64 {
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
