// SPDX-License-Identifier: MPL-2.0

//! The map of a [`Plan`], colored, lettered and framed: a mandala. The
//! repository stands in the middle, its branches round it, their arms round
//! those, and the leaves on an outer rim ([`round`]). Every line between two
//! of them is the source that binds the two ([`code`]), in letters that grow
//! smaller from the middle out.

use baumhard::font::fonts::{acquire_font_system_write, app_font_by_family, measure_text_block_unbounded};
use baumhard::font::metric_cache::glyph_advance;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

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
const ROOT: (f64, f64, f64) = (690.0, 250.0, 225.0);
const ROOT_WIDTH: f64 = 1200.0;
const BRANCH: (f64, f64, f64) = (260.0, 82.0, 92.0);
const ARM: (f64, f64, f64) = (140.0, 36.0, 54.0);
/// How many letters a line to a branch or to an arm has to choose from.
const SAYS: usize = 700;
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
    /// The functions and the types a line says already, and whatever else
    /// of the source one does.
    told: BTreeSet<usize>,
    given: BTreeSet<&'a str>,
}

/// A leaf on the rim.
struct Leaf {
    item: usize,
    hung: Hung,
}

/// A relation drawn: the items it binds, the sides of their boxes it runs
/// between, how far its two points lie from a third and two thirds of the
/// straight way, and its words and their size.
struct Arc<'a> {
    from: usize,
    to: usize,
    sides: (Side, Side),
    points: [Pair; 2],
    text: &'a str,
    size: f64,
}

/// The map of `plan`, in the saver's spelling, and the leaves whose lines are
/// not full, each with the part of its way that is covered, as its line
/// stands and were it opened no further than a full one. A leaf in `near`
/// has its line that many times as long as its source would be, and is in no
/// relation along the rim, which would hold it there.
pub fn compose(
    model: &Model,
    plan: &Plan,
    near: &BTreeMap<usize, f64>,
) -> Result<(String, Vec<(usize, code::Covers)>), String> {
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
        given: BTreeSet::new(),
        // What a leaf is or holds is its own line's to say.
        told: leaves
            .iter()
            .flat_map(|leaf| {
                let text = definition(model, plan, *leaf).join(" ");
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
    // What the line to each branch and to each of its arms says: that to the
    // branch has more to choose from, and chooses last.
    let mut told: Vec<(Vec<String>, VecDeque<Vec<String>>)> = Vec::new();
    for (branch, arms) in plan.branches.iter().zip(&ordered) {
        let noded = arms.iter().filter_map(|arm| arm.node.as_ref());
        let arms = noded.map(|(item, _, names)| map.telling(*item, names)).collect();
        let own = match plan.root == Some(branch.item) {
            true => Vec::new(),
            false => map.telling(branch.item, &branch.names),
        };
        told.push((own, arms));
    }
    let mut petals: Vec<round::Petal> = plan
        .branches
        .iter()
        .zip(&ordered)
        .zip(&told)
        .map(|((branch, arms), (own, told))| round::Petal {
            size: (plan.root != Some(branch.item)).then(|| framed(branch_size(&branch.label), BRANCH.1)),
            most: long(&own.join(" "), CODE[0]),
            least: declared(&model.items[branch.item].signature),
            arms: arms
                .iter()
                .scan(told.iter(), |told, arm| {
                    let says = arm.node.as_ref().and_then(|_| told.next());
                    Some((arm, says))
                })
                .map(|(arm, says)| round::Arm {
                    most: says.map_or((0.0, 0.0), |says| long(&says.join(" "), CODE[1])),
                    size: arm
                        .node
                        .as_ref()
                        .map(|(_, label, _)| framed(arm_size(label), ARM.1)),
                    leaves: arm
                        .leaves
                        .iter()
                        .map(|leaf| {
                            let source = long(&definition(model, plan, *leaf).join(" "), CODE[2]);
                            let part = near.get(leaf).unwrap_or(&1.0);
                            round::Leaf {
                                size: leaf_size(&model.items[*leaf].name),
                                most: (source.0 * part, source.1 * part),
                            }
                        })
                        .collect(),
                })
                .collect(),
        })
        .collect();
    let laid = round::lay(framed((ROOT_WIDTH, ROOT.0), ROOT.1), &petals)
        .ok_or("the map has no room for its nodes; ask for fewer with --nodes")?;
    let places = laid
        .iter()
        .flat_map(|petal| &petal.arms)
        .flat_map(|arm| &arm.leaves);
    let items = ordered.iter().flatten().flat_map(|arm| &arm.leaves);
    let on_rim = items.zip(places).map(|(item, hung)| Leaf {
        item: *item,
        hung: *hung,
    });
    let arcs = arcs(plan, near, on_rim.collect());
    // What an arc runs to stays on the rim.
    let items = ordered.iter().flatten().flat_map(|arm| &arm.leaves);
    let leaves = petals.iter_mut().flat_map(|petal| &mut petal.arms);
    for (item, leaf) in items.zip(leaves.flat_map(|arm| &mut arm.leaves)) {
        if arcs.iter().any(|arc| [arc.from, arc.to].contains(item)) {
            leaf.most = round::ENDLESS;
        }
    }
    let laid = round::nearer(framed((ROOT_WIDTH, ROOT.0), ROOT.1), &petals, laid);

    let root = map.node(&plan.title, (0.0, 0.0), (ROOT_WIDTH, ROOT.0), ROOT.2, TITLE);
    let (inner, outer) = (map.words(&plan.names, 78), map.words(&plan.others, 112));
    map.nodes[root - 1]["frame"] = json!({ "rings": rings([
        inner.map(|text| letters(&text, 0.085, GOLD, "✦")),
        outer.map(|text| letters(&text, 0.068, BRONZE, "·")),
        Some(ornament("✦ ", 0.055, &format!("{VIOLET}b8"), 7.0)),
    ]) });
    let mut ids = BTreeMap::new();
    let told = told.into_iter();
    for (at, (((branch, arms), laid), (own, mut told))) in plan
        .branches
        .iter()
        .zip(&ordered)
        .zip(&laid)
        .zip(told)
        .enumerate()
    {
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
            map.connect(holder, root, place, own, CODE[0], hue);
        }
        for (arm, laid) in arms.iter().zip(&laid.arms) {
            let mut stem = holder;
            if let (Some((_, label, names)), Some(place)) = (&arm.node, &laid.node) {
                stem = map.node(label, place.place.middle, arm_size(label), ARM.2, hue);
                let words = map.words(names, 44);
                map.nodes[stem - 1]["frame"] = json!({ "rings": rings([
                    Some(match words {
                        Some(text) => letters(&text, 0.165, &format!("{hue}b0"), "·"),
                        None => ornament("· ", 0.165, &format!("{hue}90"), 4.0),
                    }),
                ]) });
                let source = told.pop_front().unwrap_or_default();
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
                    definition(model, plan, *leaf),
                    CODE[2],
                    &format!("{hue}e0"),
                );
                ids.insert(*leaf, id);
            }
        }
    }
    for arc in arcs {
        let (Some(from), Some(to)) = (ids.get(&arc.from), ids.get(&arc.to)) else { continue };
        map.nodes[from - 1]["links"] = json!([{
            "to": to, "color": format!("{VIOLET}b0"),
            "anchors": [arc.sides.0.name(), arc.sides.1.name()],
            "control_points": arc.points.map(|point| [point.0.round(), point.1.round()]),
        }]);
        map.lines.push(Line {
            at: format!("/nodes/{}/links/0", from - 1),
            node: *from as u32,
            link: true,
            source: vec![arc.text.to_string()],
            spare: false,
            size: arc.size,
        });
    }
    let (map, short) = map.finish(&plan.title)?;
    let short = ids.iter().filter_map(|(leaf, id)| Some((*leaf, *short.get(id)?)));
    Ok((map, short.collect()))
}

/// The size of a box of `size` with its rings, which reach `past` it.
fn framed(size: Pair, past: f64) -> Pair {
    (size.0 + 2.0 * past, size.1 + 2.0 * past)
}

fn branch_size(label: &str) -> Pair {
    ((measure(label, BRANCH.2).0 + 160.0).max(385.0), BRANCH.0)
}

/// How long a line to a branch is that has room for its `declaration`, set
/// level and set upright, or nothing where no line is made that long.
fn declared(declaration: &str) -> Pair {
    let letters = declaration.chars().count();
    let fits = |long: f64| if letters <= DECLARED { long } else { 0.0 };
    let (level, upright) = long(declaration, CODE[0]);
    (fits(level), fits(1.15 * upright))
}

/// How long `text` is at `size` set level and set upright.
fn long(text: &str, size: f64) -> Pair {
    (advance(text, size), 1.2 * size * text.chars().count() as f64)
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

/// All that stands in `item`, at any depth: a folder that nothing declares may
/// hold but another.
fn below(model: &Model, item: usize) -> Vec<usize> {
    let mut within = vec![false; model.items.len()];
    within[item] = true;
    let inside = |at: &usize| {
        within[*at] = model.items[*at].parent.is_some_and(|parent| within[parent]);
        within[*at]
    };
    (item + 1..model.items.len()).filter(inside).collect()
}

/// A leaf's definition, a function's with its body, after it the signatures
/// of the functions it holds, but for those it says already, and then what
/// else the source says of it, but for what an arc of `plan` may.
fn definition(model: &Model, plan: &Plan, item: usize) -> Vec<String> {
    let own = &model.items[item];
    let mut pieces = vec![match own.body.as_str() {
        "" => own.signature.clone(),
        body => format!("{} {body}", own.signature),
    }];
    let arcs = |text: &str| plan.relations.iter().any(|(.., arc)| arc == text);
    let of = |public: bool| {
        let held = held(model, item).map(|function| &model.items[function]);
        held.filter(move |function| function.public == public)
            .map(|function| &function.signature)
    };
    let more = own.more.iter().filter(|more| !arcs(more));
    for piece in of(true).chain(of(false)).chain(more) {
        let long: usize = pieces.iter().map(String::len).sum();
        if long < 600 && !piece.is_empty() && !pieces.iter().any(|text| text.contains(piece.as_str())) {
            pieces.push(piece.clone());
        }
    }
    pieces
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
    fn connect(
        &mut self,
        id: usize,
        parent: usize,
        hung: &Hung,
        source: Vec<String>,
        size: f64,
        color: &str,
    ) {
        let node = &mut self.nodes[id - 1];
        node["parent"] = json!(parent);
        node["connector"] = json!({ "color": color, "anchors": [hung.from.name(), hung.to.name()] });
        self.lines.push(Line {
            at: format!("/nodes/{}/connector", id - 1),
            node: id as u32,
            link: false,
            source,
            spare: size != CODE[2],
            size,
        });
    }

    /// What the source says `item` is, after it the functions of `names`,
    /// then what else is said of `item` and all that stands in it, its types
    /// first, each only where no line says it yet, or what is said of it
    /// again where all is: more than a line has room for.
    fn telling(&mut self, item: usize, names: &[usize]) -> Vec<String> {
        let model = self.model;
        let own = &model.items[item];
        let mut pieces = vec![own.signature.clone()];
        let mut long = own.signature.chars().count();
        let types = held(model, item).filter(|other| model.items[*other].kind == Kind::Type);
        let items = |places: Vec<usize>| {
            places
                .into_iter()
                .map(|at| (Some(at), model.items[at].signature.as_str()))
        };
        let more = own.more.iter().map(|more| (None, more.as_str()));
        let first = items(names.to_vec()).chain(more).chain(items(types.collect()));
        for (at, piece) in first.chain(items(held(model, item).collect())) {
            if long > SAYS {
                break;
            }
            let new = match at {
                Some(at) => self.told.insert(at),
                None => self.given.insert(piece),
            };
            if new && !piece.is_empty() {
                long += piece.chars().count();
                pieces.push(piece.to_string());
            }
        }
        pieces.retain(|piece| !piece.is_empty());
        if pieces.is_empty() {
            let below = below(model, item).into_iter().map(|at| &model.items[at]);
            let again = below.flat_map(|item| std::iter::once(&item.signature).chain(&item.more));
            let again = own.more.iter().chain(again);
            pieces.extend(again.filter(|piece| !piece.is_empty()).take(SAYS).cloned());
        }
        pieces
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

    /// The map's file, each line cut to its length, and the nodes whose lines
    /// are not full, with what is covered. A relation its line has no room for
    /// is not drawn, and the lines at either end of it are cut again: where one
    /// less shares their side, they run another way.
    fn finish(self, title: &str) -> Result<(String, BTreeMap<usize, code::Covers>), String> {
        let mut map = json!({ "format": 1, "name": title, "background": NIGHT, "nodes": self.nodes });
        let (mut lines, mut short) = (self.lines, BTreeMap::new());
        loop {
            let (mut document, covers) = code::write(&mut map, &lines)?;
            let mut freed = BTreeSet::new();
            for (line, covers) in lines.iter().zip(covers) {
                let node = line.node as usize;
                if !line.link {
                    short.insert(node, covers);
                } else if covers[0] < code::FULL {
                    freed.extend(ends(&map, line));
                    map["nodes"][node - 1]["links"] = json!([]);
                }
            }
            if freed.is_empty() {
                short.retain(|_, covers| covers[1] < code::FULL);
                return Ok((document.save_json().map_err(|e| e.to_string())?, short));
            }
            lines.retain(|line| ends(&map, line).iter().any(|end| freed.contains(end)));
        }
    }
}

/// The two nodes that `line` joins in `map`, a file's tree, or none where it
/// was taken out.
fn ends(map: &Value, line: &Line) -> Vec<u64> {
    let node = &map["nodes"][line.node as usize - 1];
    let other = if line.link {
        &node["links"][0]["to"]
    } else {
        &node["parent"]
    };
    let other = other.as_u64();
    other.map_or(Vec::new(), |other| vec![u64::from(line.node), other])
}

/// The strongest relations between leaves that stand near each
/// other, each the words that make it, along an arc outside the rim. Of
/// two that would cross the stronger is drawn, and one a leaf; none to a leaf
/// in `near`.
fn arcs<'a>(plan: &'a Plan, near: &BTreeMap<usize, f64>, mut leaves: Vec<Leaf>) -> Vec<Arc<'a>> {
    let angle = |leaf: &Leaf| {
        let (x, y) = leaf.hung.place.middle;
        (y / 0.75).atan2(x)
    };
    leaves.sort_by(|a, b| angle(a).total_cmp(&angle(b)));
    let count = leaves.len();
    let mut drawn: Vec<(usize, usize, [Pair; 2])> = Vec::new();
    let mut arcs = Vec::new();
    for (from, to, text) in &plan.relations {
        if drawn.len() >= count / 7 {
            break;
        }
        if near.contains_key(from) || near.contains_key(to) {
            continue;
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
        let clear = |(other, long, _): &(usize, usize, [Pair; 2])| {
            let apart = (other + count - first) % count;
            let back = (first + count - other) % count;
            apart > far || back > *long || back + far < *long || apart + long < far
        };
        let met = |(other, long, _): &(usize, usize, [Pair; 2])| {
            let apart = (other + count - first) % count;
            let back = (first + count - other) % count;
            apart > far && back > *long || apart > 0 && apart + long < far || back > 0 && back + far < *long
        };
        if far > NEAR || !drawn.iter().all(|other| clear(other) && met(other)) {
            continue;
        }
        let (a, b) = (&leaves[from], &leaves[to]);
        let wide = advance(text, 1.0) / text.chars().count().max(1) as f64;
        let (leave, arrive) = (a.hung.to.opposite(), b.hung.to.opposite());
        let (start, end) = (a.hung.place.at(leave), b.hung.place.at(arrive));
        // No arc goes round from a side to one that faces the other way.
        if leave == arrive.opposite() {
            continue;
        }
        let chord = (end.0 - start.0).hypot(end.1 - start.1);
        // Beyond every name it goes round, and every line that is inside.
        let names = (0..=far).flat_map(|step| {
            let place = &leaves[(first + step) % count].hung.place;
            [Side::Top, Side::Right, Side::Bottom, Side::Left].map(|side| place.at(side))
        });
        let inside = drawn
            .iter()
            .filter(|(other, long, _)| (other + count - first) % count + long < far)
            .flat_map(|(_, _, points)| *points);
        let inside: Vec<Pair> = names.chain(inside).collect();
        // So far ahead of an end, and so little toward the other, that the arc
        // leaves square to the side.
        let ahead = |at: Pair, (x, y): Pair, other: Pair| {
            let past = |to: &Pair| (to.0 - at.0) * x + (to.1 - at.1) * y;
            let least = inside.iter().map(past).fold(0.0, f64::max) + 60.0;
            let deep = least.max(past(&other).max(0.0) + 0.28 * chord);
            let aside = (other.0 - at.0) * y + (other.1 - at.1) * x;
            let aside = (0.15 * aside).clamp(-0.4 * deep, 0.4 * deep);
            (at.0 + x * deep + y * aside, at.1 + y * deep + x * aside)
        };
        let points = [ahead(start, leave.out(), end), ahead(end, arrive.out(), start)];
        let course = round::arc((start, leave.out()), points, (end, arrive.out()));
        // How many of its letters a step of it holds at the size of one.
        let holds = |step: &[Pair]| {
            let (across, down) = ((step[1].0 - step[0].0).abs(), (step[1].1 - step[0].1).abs());
            (across * across + down * down) / (across * wide + down * 1.2).max(f64::EPSILON)
        };
        let steps = course.iter().flat_map(|part| part.points.windows(2));
        let size = steps.map(holds).sum::<f64>() * 0.9 / text.chars().count() as f64;
        // One too long for its arc or lost on it is not drawn.
        if !(CODE[3]..1.5 * CODE[3]).contains(&size) {
            continue;
        }
        let size = size.min(1.3 * CODE[3]).round();
        // Nor one that touches a name on its way.
        let mut others = leaves
            .iter()
            .filter(|leaf| ![a.item, b.item].contains(&leaf.item));
        if others.any(|leaf| course.iter().any(|part| part.over(&leaf.hung.place, size))) {
            continue;
        }
        drawn.push((first, far, points));
        let third = |from: f64, to: f64, at: usize| from + (to - from) * (at + 1) as f64 / 3.0;
        arcs.push(Arc {
            from: a.item,
            to: b.item,
            sides: (leave, arrive),
            points: std::array::from_fn(|at| {
                let on = (third(start.0, end.0, at), third(start.1, end.1, at));
                (points[at].0 - on.0, points[at].1 - on.1)
            }),
            text,
            size,
        });
    }
    arcs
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
