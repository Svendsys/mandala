// SPDX-License-Identifier: MPL-2.0

//! What of a repository goes on its map: the nodes by what matters most,
//! the words of the rings, and the relations worth a line.

use std::collections::{BTreeMap, BTreeSet};

use super::model::{Item, Kind, Model, Relation};

/// The longest name a leaf may have, in letters.
const LONGEST_NAME: usize = 30;
/// The most leaves one branch carries.
const MOST_LEAVES: usize = 6;
/// The names a ring may be given: more than the largest has
/// room for, since a map says each of them once.
const RING_NAMES: usize = 60;

/// A branch: a package or a module, and what hangs from it.
pub struct Branch {
    pub item: usize,
    pub label: String,
    /// Functions it holds, the most telling first.
    pub names: Vec<usize>,
    pub arms: Vec<Arm>,
}

/// A part of a branch. One without a node of its own hangs its leaves
/// from the branch.
pub struct Arm {
    pub node: Option<(usize, String, Vec<usize>)>,
    /// Types and functions, in the order of the source.
    pub leaves: Vec<usize>,
}

/// What goes on the map.
pub struct Plan {
    /// The repository's name.
    pub title: String,
    /// The one item that is all of the map, where one is. A branch of this
    /// item has no node: what it holds hangs from the root.
    pub root: Option<usize>,
    /// Functions from all of it, the most telling first.
    pub names: Vec<usize>,
    /// Types that got no node, the most telling first.
    pub others: Vec<usize>,
    /// The heaviest first.
    pub branches: Vec<Branch>,
    /// Leaves that stand in a relation, and the source that says so, the
    /// strongest first.
    pub relations: Vec<(usize, usize, String)>,
}

impl Plan {
    /// What was drawn and what was not, a line for each kind of item.
    pub fn account(&self, model: &Model) -> String {
        let mut shown = self.shown(model);
        // The root wears the name of the repository's own package.
        let own = |item: &Item| item.kind == Kind::Package && item.name == self.title;
        shown.extend(model.items.iter().position(own));
        let mut account = String::new();
        for (kind, one, many) in [
            (Kind::Package, "package", "packages"),
            (Kind::Module, "module", "modules"),
            (Kind::Type, "type", "types"),
            (Kind::Function, "function", "functions"),
        ] {
            let all = model.items.iter().filter(|item| item.kind == kind).count();
            let drawn = shown
                .iter()
                .filter(|item| model.items[**item].kind == kind)
                .count();
            let noun = if all == 1 { one } else { many };
            account.push_str(&format!(
                "{drawn} of {all} {noun} drawn, {} left out\n",
                all - drawn
            ));
        }
        account
    }

    /// Every item that has a node.
    pub fn shown(&self, model: &Model) -> BTreeSet<usize> {
        let mut shown = BTreeSet::new();
        for branch in &self.branches {
            if self.root != Some(branch.item) || model.items[branch.item].kind == Kind::Package {
                shown.insert(branch.item);
            }
            for arm in &branch.arms {
                shown.extend(arm.node.iter().map(|(item, _, _)| *item));
                shown.extend(&arm.leaves);
            }
        }
        shown
    }
}

/// What the choosing knows of each item, by its place in the model.
struct Weighed<'a> {
    model: &'a Model,
    /// The items whose source is too short for the line to a leaf.
    short: &'a BTreeSet<usize>,
    children: Vec<Vec<usize>>,
    /// The lines of an item and of all it holds.
    lines: Vec<usize>,
    /// How much an item tells of its repository.
    worth: Vec<f64>,
    /// The leaves an item holds, itself and its modules.
    leaves: Vec<usize>,
}

impl<'a> Weighed<'a> {
    fn of(model: &'a Model, short: &'a BTreeSet<usize>) -> Self {
        let count = model.items.len();
        let mut users = vec![0_usize; count];
        for (_, to, _) in model.relations.keys() {
            users[*to] += 1;
        }
        let mut bearers: BTreeMap<&str, usize> = BTreeMap::new();
        for item in &model.items {
            *bearers.entry(&item.name).or_default() += 1;
        }
        let mut weighed = Self {
            model,
            short,
            children: vec![Vec::new(); count],
            lines: model.items.iter().map(|item| item.lines).collect(),
            worth: Vec::new(),
            leaves: vec![0; count],
        };
        // An item comes after what holds it, so the way back meets every
        // child before its parent.
        for (place, item) in model.items.iter().enumerate().rev() {
            if let Some(parent) = item.parent {
                weighed.lines[parent] += weighed.lines[place];
                weighed.children[parent].push(place);
            }
        }
        for (place, item) in model.items.iter().enumerate() {
            weighed.children[place].reverse();
            // Many things of one name tell nothing by it.
            let rare = 1.0 / bearers[item.name.as_str()] as f64;
            let size = (1.0 + weighed.lines[place] as f64).sqrt();
            let open = if item.public { 1.0 } else { 0.4 };
            weighed
                .worth
                .push(size * (2.0 + users[place] as f64).ln() * open * rare);
        }
        for place in (0..count).rev() {
            weighed.leaves[place] += usize::from(weighed.is_leaf(place));
            if let Some(parent) = model.items[place].parent {
                weighed.leaves[parent] += weighed.leaves[place];
            }
        }
        weighed
    }

    /// Whether `place` can be a leaf: a type, or a public function that no
    /// type holds, of a name that a map has room for and not too short.
    fn is_leaf(&self, place: usize) -> bool {
        let item = &self.model.items[place];
        let free = item
            .parent
            .is_some_and(|parent| self.model.items[parent].kind != Kind::Type);
        let fits = !self.short.contains(&place)
            && !item.signature.is_empty()
            && item.name.chars().count() <= LONGEST_NAME;
        fits && (item.kind == Kind::Type || item.kind == Kind::Function && item.public && free)
    }

    /// What `place` holds, all the way down, or only directly.
    fn held(&self, place: usize, deep: bool) -> Vec<usize> {
        let mut held = Vec::new();
        let mut open = self.children[place].clone();
        while let Some(child) = open.pop() {
            held.push(child);
            let item = &self.model.items[child];
            if deep || item.kind == Kind::Type {
                open.extend(&self.children[child]);
            }
        }
        held.sort_unstable();
        held
    }

    /// Order `places` by their worth, the most first; of two alike the
    /// one the source has first.
    fn by_worth(&self, places: &mut [usize]) {
        places.sort_by(|a, b| self.worth[*b].total_cmp(&self.worth[*a]).then(a.cmp(b)));
    }

    /// The functions among `held` of the most telling names, the public
    /// ones first, and one of each name.
    fn names(&self, held: &[usize]) -> Vec<usize> {
        let telling = |place: &usize| {
            let item = &self.model.items[*place];
            let length = item.name.chars().count();
            item.kind == Kind::Function && (4..=20).contains(&length)
        };
        // A name of two words or more says what is done, and to what.
        let worth = |place: usize| {
            let one = !self.model.items[place].name.contains('_');
            self.worth[place] * if one { 0.4 } else { 1.0 }
        };
        let mut places: Vec<usize> = held.iter().copied().filter(telling).collect();
        let hidden = |place: usize| !self.model.items[place].public;
        places.sort_by(|a, b| {
            hidden(*a)
                .cmp(&hidden(*b))
                .then(worth(*b).total_cmp(&worth(*a)))
                .then(a.cmp(b))
        });
        let mut seen = BTreeSet::new();
        places.retain(|place| seen.insert(self.model.items[*place].name.as_str()));
        places.truncate(RING_NAMES);
        places
    }

    /// The module of `place` that is at least three quarters of it.
    fn main_part(&self, place: usize) -> Option<usize> {
        let mut held = self.children[place].iter().copied();
        held.find(|child| {
            self.model.items[*child].kind == Kind::Module && self.lines[*child] * 4 >= self.lines[place] * 3
        })
    }

    /// Part `place` into at most `most` parts that each hold a leaf: its
    /// heaviest modules, a module that is parted giving way to its own. A
    /// part is a module and whether it stands for all it holds or only for
    /// what it holds directly.
    fn parts(&self, place: usize, most: usize) -> Vec<(usize, bool)> {
        let mut parts = vec![(place, true)];
        while parts.len() < most {
            let heaviest = parts
                .iter()
                .enumerate()
                .filter(|(_, (place, deep))| *deep && !self.modules(*place).is_empty());
            let Some(at) = heaviest
                .max_by_key(|(at, part)| (self.weight(part), std::cmp::Reverse(*at)))
                .map(|(at, _)| at)
            else {
                break;
            };
            let (place, _) = parts.remove(at);
            parts.extend(self.split(place));
        }
        self.heaviest(parts, most)
    }

    /// The parts of a repository that is one package: its modules, and
    /// those of the module that is most of it.
    fn stems(&self, package: usize, most: usize) -> Vec<(usize, bool)> {
        let mut parts = self.split(package);
        if let Some(main) = self
            .main_part(package)
            .filter(|main| !self.modules(*main).is_empty())
        {
            parts.retain(|(place, _)| *place != main);
            parts.extend(self.split(main));
        }
        self.heaviest(parts, most)
    }

    /// The modules directly in `place` that hold a leaf.
    fn modules(&self, place: usize) -> Vec<usize> {
        let held = self.children[place].iter().copied();
        held.filter(|child| self.model.items[*child].kind == Kind::Module && self.leaves[*child] > 0)
            .collect()
    }

    /// `place` for what it holds directly, and each of its modules.
    fn split(&self, place: usize) -> Vec<(usize, bool)> {
        let direct = self.children[place].iter().any(|child| self.is_leaf(*child));
        let own = direct.then_some((place, false));
        own.into_iter()
            .chain(self.modules(place).into_iter().map(|module| (module, true)))
            .collect()
    }

    fn weight(&self, (place, deep): &(usize, bool)) -> usize {
        match deep {
            true => self.lines[*place],
            false => self.children[*place]
                .iter()
                .filter(|child| self.is_leaf(**child))
                .map(|child| self.lines[*child])
                .sum(),
        }
    }

    fn heaviest(&self, mut parts: Vec<(usize, bool)>, most: usize) -> Vec<(usize, bool)> {
        parts.sort_by_key(|part| (std::cmp::Reverse(self.weight(part)), part.0));
        parts.truncate(most.max(1));
        parts
    }
}

/// Share `seats` among `weights`, one at a time to whoever has the least
/// for its weight, nobody getting more than its `most`.
fn share(seats: usize, weights: &[f64], most: &[usize]) -> Vec<usize> {
    let mut shares = vec![0; weights.len()];
    for _ in 0..seats {
        let open = (0..shares.len()).filter(|at| shares[*at] < most[*at]);
        let claim = |at: &usize| weights[*at] / (shares[*at] as f64 + 1.0);
        let Some(next) = open.max_by(|a, b| claim(a).total_cmp(&claim(b)).then(b.cmp(a))) else {
            break;
        };
        shares[next] += 1;
    }
    shares
}

/// Choose at most `nodes` nodes of `model`, none of the `short` a leaf.
/// `None` where it holds nothing else that can be drawn.
pub fn choose(model: &Model, folder: &str, nodes: usize, short: &BTreeSet<usize>) -> Option<Plan> {
    let weighed = Weighed::of(model, short);
    let mut packages: Vec<usize> = (0..model.items.len())
        .filter(|place| model.items[*place].kind == Kind::Package && weighed.leaves[*place] > 0)
        .collect();
    packages.sort_by_key(|place| (std::cmp::Reverse(weighed.lines[*place]), *place));
    let sole = match packages[..] {
        [only] => Some(&model.items[only].name),
        _ => None,
    };
    let title = model
        .name
        .as_ref()
        .or(sole)
        .map_or(folder, |name| name)
        .to_string();
    let (root, stems) = match packages[..] {
        [] => return None,
        // One package is the repository: its parts are the branches.
        [only] => (Some(only), weighed.stems(only, (nodes / 12).clamp(2, 10))),
        _ => {
            let stems = packages.iter().take(nodes / 4).map(|place| {
                // The repository's own package would say its name again; the
                // part of it that is most of it says more.
                let named = model.items[*place].name == title;
                match weighed.main_part(*place).filter(|_| named) {
                    Some(part) => (part, true),
                    None => (*place, true),
                }
            });
            (None, stems.collect())
        }
    };
    // Of the nodes the root and the branches leave, each branch gets by the
    // root of its size: a large one more, a small one enough to be seen.
    let left = nodes.saturating_sub(1 + stems.len());
    let weights: Vec<f64> = stems
        .iter()
        .map(|(place, _)| (weighed.lines[*place] as f64).sqrt())
        .collect();
    let most: Vec<usize> = stems
        .iter()
        .map(|(place, _)| (weighed.leaves[*place] * 5 / 4).min(left.div_ceil(2)))
        .collect();
    let shares = share(left, &weights, &most);

    let mut branches = Vec::new();
    for ((place, deep), seats) in stems.into_iter().zip(shares) {
        let wanted = ((seats as f64 / 4.6).round() as usize).clamp(1, 12);
        let parts = if deep {
            weighed.parts(place, wanted)
        } else {
            vec![(place, false)]
        };
        // A branch of one part is that part, and its leaves are its own.
        let noded = |part: usize| parts.len() > 1 && part != place;
        let seats = seats.saturating_sub(parts.iter().filter(|(part, _)| noded(*part)).count());
        let mut leaves: Vec<Vec<usize>> = Vec::new();
        for (part, deep) in &parts {
            let mut held = weighed.held(*part, *deep);
            held.retain(|place| weighed.is_leaf(*place));
            weighed.by_worth(&mut held);
            let mut said = BTreeSet::new();
            held.retain(|place| said.insert(model.items[*place].name.as_str()));
            leaves.push(held);
        }
        let weights: Vec<f64> = leaves
            .iter()
            .map(|held| {
                held.iter()
                    .take(MOST_LEAVES)
                    .map(|place| weighed.worth[*place])
                    .sum()
            })
            .collect();
        let most: Vec<usize> = leaves.iter().map(|held| held.len().min(MOST_LEAVES)).collect();
        let arms = parts
            .iter()
            .zip(leaves)
            .zip(share(seats, &weights, &most))
            .filter(|(_, seats)| *seats > 0);
        // Of two parts of one name each says what it is a part of.
        let label = |part: usize| {
            let item = &model.items[part];
            let alike = parts
                .iter()
                .filter(|(other, _)| model.items[*other].name == item.name)
                .count()
                > 1;
            match item.parent.filter(|_| alike) {
                Some(parent) => format!("{}/{}", model.items[parent].name, item.name),
                None => item.name.clone(),
            }
        };
        let arms = arms.map(|(((part, deep), mut leaves), seats)| {
            leaves.truncate(seats);
            leaves.sort_unstable();
            let node =
                noded(*part).then(|| (*part, label(*part), weighed.names(&weighed.held(*part, *deep))));
            Arm { node, leaves }
        });
        let mut arms: Vec<Arm> = arms.collect();
        arms.sort_by_key(|arm| arm.node.as_ref().map(|(item, _, _)| *item));
        branches.push(Branch {
            item: place,
            label: model.items[place].name.clone(),
            names: weighed.names(&weighed.held(place, deep)),
            arms,
        });
    }
    branches.retain(|branch| !branch.arms.is_empty());
    // The only branch there is is all of the repository that is drawn.
    let root = match &branches[..] {
        [] => return None,
        [only] => Some(only.item),
        _ => root,
    };
    let everything: Vec<usize> = (0..model.items.len()).collect();
    let mut plan = Plan {
        title,
        root,
        names: weighed.names(&everything),
        others: Vec::new(),
        branches,
        relations: Vec::new(),
    };
    let shown = plan.shown(model);
    let mut others: Vec<usize> = everything;
    others.retain(|place| {
        let item = &model.items[*place];
        item.kind == Kind::Type && item.public && !shown.contains(place) && item.name.chars().count() <= 20
    });
    weighed.by_worth(&mut others);
    others.truncate(RING_NAMES);
    plan.others = others;
    plan.relations = relations(model, &plan);
    Some(plan)
}

/// How the types among the leaves stand to each other, the strongest first:
/// what a type's functions do is the type's. One that no piece of the
/// source says on its own is left out.
fn relations(model: &Model, plan: &Plan) -> Vec<(usize, usize, String)> {
    let leaves: BTreeSet<usize> = plan
        .branches
        .iter()
        .flat_map(|b| &b.arms)
        .flat_map(|arm| arm.leaves.iter().copied())
        .collect();
    let holder = |place: usize| match model.items[place].parent {
        Some(parent) if model.items[parent].kind == Kind::Type => parent,
        _ => place,
    };
    let mut strength: BTreeMap<(usize, usize), (usize, &str)> = BTreeMap::new();
    for ((from, to, relation), tie) in &model.relations {
        let (from, to) = (holder(*from), holder(*to));
        let types = [from, to]
            .iter()
            .all(|place| model.items[*place].kind == Kind::Type);
        if from != to && types && leaves.contains(&from) && leaves.contains(&to) {
            let times = if *relation == Relation::Implements {
                tie.times + 8
            } else {
                tie.times
            };
            let (all, text) = strength.entry((from, to)).or_default();
            *all += times;
            if text.is_empty() {
                *text = &tie.text;
            }
        }
    }
    let mut strongest: Vec<_> = strength.into_iter().collect();
    strongest.retain(|(_, (_, text))| !text.is_empty());
    strongest.sort_by_key(|(pair, (times, _))| (std::cmp::Reverse(*times), *pair));
    let said = |((from, to), (_, text)): ((usize, usize), (usize, &str))| (from, to, text.to_string());
    strongest.into_iter().map(said).collect()
}
