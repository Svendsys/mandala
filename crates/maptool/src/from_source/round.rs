// SPDX-License-Identifier: MPL-2.0

//! The places of a mandala: a root in the middle, its petals on an ellipse
//! about it, their arms on a second, and the leaves on an outer rim that
//! closes all the way round, evenly spaced.
//!
//! Every radius follows what stands on it. The rings grow together until
//! the rim has room for its leaves and no two boxes touch, so the smallest
//! that will do is the one that is drawn.

use std::f64::consts::TAU;

use baumhard::flow::LINE_HEIGHT_FACTOR;

/// A point, or a width and a height.
pub type Pair = (f64, f64);

/// What a leaf has of the rim, at the least.
const STEP: f64 = 128.0;
/// The air between two arms and between two petals, in leaves.
const ARM_AIR: f64 = 0.5;
const PETAL_AIR: f64 = 1.5;
/// What an arm has of the rim however few leaves it bears, in leaves.
const ARM_LEAST: f64 = 1.7;
/// From the root to its petals, from those to their arms, and from the
/// arms to the rim, of the smallest map.
const REACHES: [f64; 3] = [420.0, 340.0, 720.0];
/// How far up and down the rings reach, of how far across: a screen is
/// wider than it is high.
const FLAT: f64 = 0.86;
/// How far apart two boxes stand, at the least.
const AIR: f64 = 26.0;
/// How far each row of names that would touch stands beyond the one before.
const ROW: f64 = 64.0;
const ROWS: usize = 5;
/// How many sizes of a map are tried, each a little larger.
const TRIES: usize = 90;

/// A leaf may stand aside of its arm where the way to it has less than this
/// of the way its fan leaves by: about where another side of the arm faces
/// it.
const ASIDE: f64 = 0.8;
/// How far ahead a leaf lies at the least for its line not to hook back to it.
const HOOK: f64 = 0.2;

/// How much longer a line is than the way straight to its end, about.
const BENT: f64 = 1.1;
/// How much of a line its frames keep free of letters, about.
const FREE: f64 = 40.0;
/// How wide a line is with the air about it.
const WIDE: f64 = 60.0;

/// A side of a box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Top,
    Right,
    Bottom,
    Left,
}

impl Side {
    pub fn name(self) -> &'static str {
        match self {
            Side::Top => "top",
            Side::Right => "right",
            Side::Bottom => "bottom",
            Side::Left => "left",
        }
    }

    pub fn opposite(self) -> Side {
        match self {
            Side::Top => Side::Bottom,
            Side::Right => Side::Left,
            Side::Bottom => Side::Top,
            Side::Left => Side::Right,
        }
    }

    /// Which way it faces.
    pub fn out(self) -> Pair {
        match self {
            Side::Top => (0.0, -1.0),
            Side::Right => (1.0, 0.0),
            Side::Bottom => (0.0, 1.0),
            Side::Left => (-1.0, 0.0),
        }
    }
}

/// A box by its middle and its size.
#[derive(Clone, Copy, Debug)]
pub struct Place {
    pub middle: Pair,
    pub size: Pair,
}

impl Place {
    /// The middle of its `side`.
    pub fn at(&self, side: Side) -> Pair {
        let out = side.out();
        (
            self.middle.0 + out.0 * self.size.0 / 2.0,
            self.middle.1 + out.1 * self.size.1 / 2.0,
        )
    }

    fn near(&self, other: &Place, air: f64) -> bool {
        (self.middle.0 - other.middle.0).abs() < (self.size.0 + other.size.0) / 2.0 + air
            && (self.middle.1 - other.middle.1).abs() < (self.size.1 + other.size.1) / 2.0 + air
    }
}

/// One petal to lay: the size of its own box, if it has one, how long the
/// line to it is at the least and at the most where it runs level and where
/// it runs upright, and its arms.
pub struct Petal {
    pub size: Option<Pair>,
    pub least: Pair,
    pub most: Pair,
    pub arms: Vec<Arm>,
}

/// An arm to lay: the size of its own box, if it has one, how long the line
/// to it is at the most, as [`Petal::most`] says it, and its leaves.
pub struct Arm {
    pub size: Option<Pair>,
    pub most: Pair,
    pub leaves: Vec<Leaf>,
}

/// A leaf to lay: the size of its box, and how long the line to it is at the
/// most.
pub struct Leaf {
    pub size: Pair,
    pub most: Pair,
}

/// A box and the line to it: the side it leaves what it hangs from by, and
/// the one it arrives at.
#[derive(Clone, Copy, Debug)]
pub struct Hung {
    pub place: Place,
    pub from: Side,
    pub to: Side,
}

/// Where a petal stands.
pub struct LaidPetal {
    pub node: Option<Hung>,
    pub arms: Vec<LaidArm>,
}

/// Where an arm stands.
pub struct LaidArm {
    pub node: Option<Hung>,
    pub leaves: Vec<Hung>,
}

/// An ellipse by its two radii.
#[derive(Clone, Copy)]
struct Ellipse(f64, f64);

impl Ellipse {
    fn at(self, turn: f64) -> Pair {
        (self.0 * turn.cos(), self.1 * turn.sin())
    }

    /// This one, `reach` further out with a box of half size `half` on it.
    fn beyond(self, reach: f64, half: Pair) -> Ellipse {
        Ellipse(self.0 + reach + half.0, self.1 + reach * FLAT + half.1)
    }
}

/// How far along an ellipse its points lie, by their angles.
struct Course(Vec<f64>);

impl Course {
    const PARTS: usize = 2048;

    fn of(ellipse: Ellipse) -> Course {
        let point = |at: usize| ellipse.at(at as f64 / Self::PARTS as f64 * TAU);
        let mut long = vec![0.0];
        for at in 0..Self::PARTS {
            let (a, b) = (point(at), point(at + 1));
            long.push(long[at] + (b.0 - a.0).hypot(b.1 - a.1));
        }
        Course(long)
    }

    fn length(&self) -> f64 {
        self.0[Self::PARTS]
    }

    /// The angle of the point that is `share` of the whole way round.
    fn turn(&self, share: f64) -> f64 {
        let (round, share) = (share.floor(), share - share.floor());
        let far = share * self.length();
        let at = self.0.partition_point(|long| *long <= far).clamp(1, Self::PARTS);
        let (before, after) = (self.0[at - 1], self.0[at]);
        let part = (far - before) / (after - before).max(f64::EPSILON);
        (round + (at as f64 - 1.0 + part) / Self::PARTS as f64) * TAU
    }
}

/// How much of the rim an arm and a petal have, in leaves, their air with
/// them.
fn arm_share(arm: &Arm) -> f64 {
    (arm.leaves.len() as f64).max(if arm.size.is_some() { ARM_LEAST } else { 0.0 }) + ARM_AIR
}

fn petal_share(petal: &Petal) -> f64 {
    petal.arms.iter().map(arm_share).sum::<f64>() + PETAL_AIR
}

/// The petals in the order they stand round the root, clockwise from the
/// right, and the share of the rim the first begins at: the heaviest in
/// the middle of the right, the next in the middle of the left, and the
/// rest above and below so that both weigh as much.
fn order(petals: &[Petal]) -> (Vec<usize>, f64) {
    let share = |at: &usize| petal_share(&petals[*at]);
    let mut heaviest: Vec<usize> = (0..petals.len()).collect();
    heaviest.sort_by(|a, b| share(b).total_cmp(&share(a)).then(a.cmp(b)));
    let whole: f64 = heaviest.iter().map(share).sum();
    let (poles, rest) = heaviest.split_at(heaviest.len().min(2));
    let mut halves = [Vec::new(), Vec::new()];
    let weight = |half: &[usize]| half.iter().map(share).sum::<f64>();
    for petal in rest {
        let half = usize::from(weight(&halves[1]) < weight(&halves[0]));
        // The lighter ones at the ends of it, next to the heaviest petals.
        let at = halves[half].len().div_ceil(2);
        halves[half].insert(at, *petal);
    }
    let [below, above] = halves;
    let first = share(&poles[0]);
    let second = poles.get(1).map_or(whole / 2.0, |second| {
        first / 2.0 + weight(&below) + share(second) / 2.0
    });
    let turn = (second - whole / 2.0) / 2.0;
    let round = std::iter::once(poles[0])
        .chain(below)
        .chain(poles.get(1).copied())
        .chain(above)
        .collect();
    (round, (-first / 2.0 - turn) / whole)
}

/// Lay `petals` about a root of `size`. `None` only where no size of the
/// map keeps all its boxes apart.
///
/// Cost: [`TRIES`] sizes at the most, and for each every box and every line
/// is held against all before it: O(boxes² + lines²), of which two lines are
/// followed point by point only where their boxes meet.
pub fn lay(root: Pair, petals: &[Petal]) -> Option<Vec<LaidPetal>> {
    let mut grown = 1.0;
    for _ in 0..TRIES {
        if let Some(laid) = try_lay(root, petals, grown) {
            return Some(laid);
        }
        grown *= 1.04;
    }
    None
}

fn half(boxes: impl Iterator<Item = Pair>) -> Pair {
    let most = boxes.fold((0.0, 0.0), |most: Pair, size| {
        (most.0.max(size.0), most.1.max(size.1))
    });
    (most.0 / 2.0, most.1 / 2.0)
}

/// [`lay`] with the ways between the rings `grown` times their least.
fn try_lay(root: Pair, petals: &[Petal], grown: f64) -> Option<Vec<LaidPetal>> {
    let [to_petals, to_arms, to_rim] = REACHES.map(|reach| reach * grown);
    let (round, start) = order(petals);
    let whole: f64 = petals.iter().map(petal_share).sum();
    let to_petals = to_petals.max(longest(petals, &round, start, whole));
    let petal_half = half(petals.iter().filter_map(|petal| petal.size));
    let arms = || petals.iter().flat_map(|petal| &petal.arms);
    let arm_half = half(arms().filter_map(|arm| arm.size));
    let center = Ellipse(root.0 / 2.0, root.1 / 2.0);
    let first = match petal_half {
        (0.0, 0.0) => center,
        _ => center.beyond(to_petals, petal_half),
    };
    let inner = Ellipse(first.0 + petal_half.0, first.1 + petal_half.1);
    let second = match arm_half {
        (0.0, 0.0) => inner,
        _ => inner.beyond(to_arms, arm_half),
    };
    let rim = Ellipse(second.0 + arm_half.0, second.1 + arm_half.1).beyond(to_rim, (0.0, 0.0));
    let course = Course::of(rim);
    if course.length() < whole * STEP {
        return None;
    }

    // The angle of each petal, of each arm, and of each leaf.
    let mut at = start * whole;
    let turn = |at: f64| course.turn(at / whole);
    let mut petal_turns = vec![0.0; petals.len()];
    let mut arm_turns: Vec<Vec<f64>> = vec![Vec::new(); petals.len()];
    let mut leaf_turns: Vec<Vec<Vec<f64>>> = vec![Vec::new(); petals.len()];
    for petal in &round {
        let share = petal_share(&petals[*petal]);
        petal_turns[*petal] = turn(at + share / 2.0);
        let mut arm_at = at + PETAL_AIR / 2.0;
        for arm in &petals[*petal].arms {
            let share = arm_share(arm);
            arm_turns[*petal].push(turn(arm_at + share / 2.0));
            let spread = (share - ARM_AIR) / arm.leaves.len() as f64;
            let leaf = |leaf: usize| turn(arm_at + ARM_AIR / 2.0 + (leaf as f64 + 0.5) * spread);
            leaf_turns[*petal].push((0..arm.leaves.len()).map(leaf).collect());
            arm_at += share;
        }
        at += share;
    }

    let on_first = round
        .iter()
        .filter_map(|petal| Some((*petal, petals[*petal].size?)));
    let (on_first, sizes): (Vec<usize>, Vec<Pair>) = on_first.unzip();
    let turns = on_first.iter().map(|petal| petal_turns[*petal]).collect();
    let mut petal_places = vec![None; petals.len()];
    for (petal, place) in on_first.iter().zip(apart(first, turns, &sizes)?) {
        petal_places[*petal] = Some(place);
    }
    let on_second = round.iter().flat_map(|petal| {
        let arms = petals[*petal].arms.iter().enumerate();
        arms.filter_map(move |(arm, it)| Some(((*petal, arm), it.size?)))
    });
    let (on_second, sizes): (Vec<(usize, usize)>, Vec<Pair>) = on_second.unzip();
    let turns = on_second
        .iter()
        .map(|(petal, arm)| arm_turns[*petal][*arm])
        .collect();
    let mut arm_places: Vec<Vec<Option<Place>>> =
        petals.iter().map(|petal| vec![None; petal.arms.len()]).collect();
    for ((petal, arm), place) in on_second.iter().zip(apart(second, turns, &sizes)?) {
        arm_places[*petal][*arm] = Some(place);
    }

    let middle = Place {
        middle: (0.0, 0.0),
        size: root,
    };
    let stems: Vec<Place> = petal_places.iter().flatten().copied().collect();
    let stems: Vec<Place> = stems
        .into_iter()
        .chain(arm_places.iter().flatten().flatten().copied())
        .collect();
    let hang = |from: &Place, places: &[(Place, Option<Side>)]| {
        let lines = Lines {
            others: &stems,
            laid: Vec::new(),
        };
        lines.hang(from, places).into_iter()
    };
    let on_first: Vec<(Place, Option<Side>)> = petal_places
        .iter()
        .flatten()
        .map(|place| (*place, None))
        .collect();
    let mut petal_lines = hang(&middle, &on_first);
    let mut petal_nodes: Vec<Option<Hung>> = Vec::new();
    for place in &petal_places {
        petal_nodes.push(place.and_then(|_| petal_lines.next()));
    }
    let mut names = Names::default();
    let mut drawn: Vec<Bow> = Vec::new();
    let mut laid: Vec<Option<LaidPetal>> = petals.iter().map(|_| None).collect();
    for petal in &round {
        let node = petal_nodes[*petal];
        let holder = node.map_or(middle, |node| node.place);
        // The points of each arm's leaves, and the side they leave it by:
        // what hangs from one box leaves it by one side, but for a leaf that
        // stands aside of it where its line would else cross another, and for
        // those of the root, which stand all round.
        let fans: Vec<(Vec<Pair>, Side)> = leaf_turns[*petal]
            .iter()
            .zip(&arm_places[*petal])
            .map(|(turns, place)| {
                let points: Vec<Pair> = turns.iter().map(|turn| rim.at(*turn)).collect();
                let sum = points
                    .iter()
                    .fold((0.0, 0.0), |sum, point| (sum.0 + point.0, sum.1 + point.1));
                let count = points.len() as f64;
                let side = toward(&place.unwrap_or(holder), (sum.0 / count, sum.1 / count));
                (points, side)
            })
            .collect();
        let held = arm_places[*petal].iter().zip(&fans);
        let held: Vec<(Place, Option<Side>)> = held
            .filter_map(|(place, (_, side))| Some(((*place)?, Some(*side))))
            .collect();
        let arm_lines: Vec<Hung> = hang(&holder, &held).collect();
        drawn.extend(arm_lines.iter().map(|arm| {
            let (from, to) = (holder.at(arm.from), arm.place.at(arm.to));
            line((from, arm.from.out()), (to, arm.to.out()))
        }));
        let mut arm_lines = arm_lines.into_iter();
        let about = petals[*petal].size.is_none();
        let mut arms = Vec::new();
        for ((arm, place), (points, side)) in petals[*petal].arms.iter().zip(&arm_places[*petal]).zip(&fans) {
            let node = place.and_then(|_| arm_lines.next());
            let stem = place.unwrap_or(holder);
            let all_round = place.is_none() && about;
            let ahead = |point: &Pair| {
                let way = (point.0 - stem.middle.0, point.1 - stem.middle.1);
                (way.0 * side.out().0 + way.1 * side.out().1) / way.0.hypot(way.1).max(1.0)
            };
            let fan = |aside: f64| -> Vec<(Side, Bow)> {
                let leaf = |point: &Pair| {
                    let from = match all_round || ahead(point) <= aside {
                        true => toward(&stem, *point),
                        false => *side,
                    };
                    let back = from.opposite().out();
                    (from, line((stem.at(from), from.out()), (*point, back)))
                };
                points.iter().map(leaf).collect()
            };
            let crossed = |fan: &[(Side, Bow)]| -> usize {
                let taken = node.map(|node| node.to);
                let of = |at: usize| {
                    let (from, line) = &fan[at];
                    let before = fan[..at].iter().map(|(_, line)| line);
                    let crossed = drawn.iter().chain(before).filter(|other| cross(line, other));
                    let hooks = from == side && ahead(&points[at]) < HOOK;
                    crossed.count() + usize::from(Some(*from) == taken) + usize::from(hooks)
                };
                (0..fan.len()).map(of).sum()
            };
            // None stands aside, or the furthest aside alone, or the two
            // furthest, and so on: the first by which the fewest lines cross
            // or hook back to a leaf that hardly lies ahead of their side.
            let mut asides: Vec<f64> = points.iter().map(ahead).filter(|ahead| *ahead < ASIDE).collect();
            asides.push(-2.0);
            asides.sort_by(f64::total_cmp);
            let fans: Vec<Vec<(Side, Bow)>> = asides.into_iter().map(fan).collect();
            let fan = fans.iter().min_by_key(|fan| crossed(fan))?;
            // Of two neighbors the first hung is the nearer one: they are hung
            // from the end by which fewer of their lines run along each other.
            let hang = |back: bool| {
                let (mut names, count) = (names.clone(), points.len());
                let mut leaves = vec![None; count];
                for at in (0..count).map(|at| if back { count - 1 - at } else { at }) {
                    leaves[at] = Some(names.hang(points[at], arm.leaves[at].size, fan[at].0)?);
                }
                let leaves: Vec<Hung> = leaves.into_iter().flatten().collect();
                let way = |leaf: &Hung| {
                    let (from, to) = (stem.at(leaf.from), leaf.place.at(leaf.to));
                    line((from, leaf.from.out()), (to, leaf.to.out()))
                };
                let ways: Vec<Bow> = leaves.iter().map(way).collect();
                let beside = |at: usize| {
                    ways[..at]
                        .iter()
                        .map(|other| along(&ways[at], other))
                        .sum::<usize>()
                };
                Some(((0..count).map(beside).sum::<usize>(), names, leaves, ways))
            };
            let hung = [false, true].into_iter().filter_map(hang);
            let (_, hung, leaves, ways) = hung.min_by_key(|(beside, ..)| *beside)?;
            names = hung;
            drawn.extend(ways);
            arms.push(LaidArm { node, leaves });
        }
        laid[*petal] = Some(LaidPetal { node, arms });
    }
    let boxes: Vec<Place> = std::iter::once(middle).chain(stems).chain(names.boxes).collect();
    let touch = |at: usize| boxes[..at].iter().any(|other| boxes[at].near(other, AIR));
    (!(0..boxes.len()).any(touch)).then(|| laid.into_iter().flatten().collect())
}

/// The length of a line that is to come no nearer. Not infinite: no part of
/// its way is to be no number.
pub const ENDLESS: Pair = (f64::MAX, f64::MAX);

/// A box of a whole round, the one it hangs from, and how long its line is
/// at the most.
struct Stand {
    hung: Hung,
    stem: usize,
    most: Pair,
}

/// Bring each box of a round laid whose line says too little for its way
/// nearer to what it hangs from: as far as it has to come, or as far as it
/// touches nothing and no line crosses another for it, or comes to run beside
/// one for more than half its way.
///
/// Cost: what [`lay`] has for one size, a dozen times at the most for each
/// box that comes nearer.
pub fn nearer(root: Pair, petals: &[Petal], mut laid: Vec<LaidPetal>) -> Vec<LaidPetal> {
    const STEPS: usize = 12;
    let middle = Place {
        middle: (0.0, 0.0),
        size: root,
    };
    let middle = Hung {
        place: middle,
        from: Side::Top,
        to: Side::Top,
    };
    let mut stands = vec![Stand {
        hung: middle,
        stem: 0,
        most: (0.0, 0.0),
    }];
    let mut stand = |hung: Hung, stem: usize, most: Pair| {
        stands.push(Stand { hung, stem, most });
        stands.len() - 1
    };
    for (petal, laid) in petals.iter().zip(&laid) {
        let holder = laid.node.map_or(0, |node| stand(node, 0, petal.most));
        for (arm, laid) in petal.arms.iter().zip(&laid.arms) {
            let stem = laid.node.map_or(holder, |node| stand(node, holder, arm.most));
            for (leaf, hung) in arm.leaves.iter().zip(&laid.leaves) {
                stand(*hung, stem, leaf.most);
            }
        }
    }
    let way = |from: &Place, hung: &Hung| {
        let (a, b) = (from.at(hung.from), hung.place.at(hung.to));
        line((a, hung.from.out()), (b, hung.to.out()))
    };
    let mut lines: Vec<Bow> = (stands.iter())
        .map(|stand| way(&stands[stand.stem].hung.place, &stand.hung))
        .collect();
    for at in 1..stands.len() {
        let Stand { hung, stem, most } = stands[at];
        let from = stands[stem].hung.place;
        let (start, end) = (from.at(hung.from), hung.place.at(hung.to));
        let (across, down) = ((end.0 - start.0).abs(), (end.1 - start.1).abs());
        let chord = across.hypot(down).max(1.0);
        let most = (across * most.0 + down * most.1) / (BENT * chord * chord) + FREE / chord;
        if most >= 1.0 {
            continue;
        }
        let bears: Vec<usize> = (1..stands.len())
            .filter(|other| stands[*other].stem == at)
            .collect();
        for step in 0..STEPS {
            let share = most + (1.0 - most) * step as f64 / STEPS as f64;
            let moved = (
                (end.0 - start.0) * (share - 1.0),
                (end.1 - start.1) * (share - 1.0),
            );
            let mut hung = hung;
            hung.place.middle.0 += moved.0;
            hung.place.middle.1 += moved.1;
            let mut new = vec![(at, stem, way(&from, &hung))];
            new.extend((bears.iter()).map(|leaf| (*leaf, at, way(&hung.place, &stands[*leaf].hung))));
            let old = || (1..stands.len()).filter(|other| new.iter().all(|(new, ..)| new != other));
            let others = || (0..stands.len()).filter(|other| *other != at);
            let clear = others().all(|other| !hung.place.near(&stands[other].hung.place, AIR))
                && old().all(|other| !lines[other].over(&hung.place, WIDE))
                && new.iter().enumerate().all(|(count, (to, stem, line))| {
                    let rest = new[..count].iter().map(|(.., line)| line);
                    let apart = |other: &usize| other != to && other != stem;
                    // A short line may lie beside the start of a longer one all its way.
                    let beside = |other: &Bow| {
                        let along = |line| along_from(0, line, other);
                        along(line) > along(&lines[*to]).max(6)
                    };
                    !old()
                        .map(|other| &lines[other])
                        .chain(rest)
                        .any(|other| cross(line, other) || beside(other))
                        && !others()
                            .filter(apart)
                            .any(|other| line.over(&stands[other].hung.place, WIDE))
                });
            if clear {
                for (at, _, line) in new {
                    lines[at] = line;
                }
                stands[at].hung = hung;
                break;
            }
        }
    }
    let mut stands = stands.into_iter().skip(1).map(|stand| stand.hung);
    for petal in &mut laid {
        petal.node = petal.node.and_then(|_| stands.next());
        for arm in &mut petal.arms {
            arm.node = arm.node.and_then(|_| stands.next());
            arm.leaves = stands.by_ref().take(arm.leaves.len()).collect();
        }
    }
    laid
}

/// How far from the root its petals stand for the line to each to have room,
/// by about where round the root each is.
fn longest(petals: &[Petal], round: &[usize], start: f64, whole: f64) -> f64 {
    let mut at = start;
    let reach = round.iter().map(|petal| {
        let share = petal_share(&petals[*petal]) / whole;
        let way = ((at + share / 2.0) * TAU).sin_cos();
        at += share;
        let (down, across) = (way.0.abs(), way.1.abs());
        let (level, upright) = petals[*petal].least;
        (across * level + down * upright) / (across + FLAT * down)
    });
    reach.fold(0.0, f64::max)
}

/// Boxes of `sizes` on `ellipse` near `turns`, neighbors pushed apart until
/// none touch. `None` where it has no room for them.
fn apart(ellipse: Ellipse, mut turns: Vec<f64>, sizes: &[Pair]) -> Option<Vec<Place>> {
    let place = |turns: &[f64], at: usize| Place {
        middle: ellipse.at(turns[at]),
        size: sizes[at],
    };
    let count = turns.len();
    for _ in 0..600 {
        let mut still = true;
        for at in 0..count {
            let next = (at + 1) % count;
            if at != next && place(&turns, at).near(&place(&turns, next), 1.5 * AIR) {
                still = false;
                turns[at] -= 0.004;
                turns[next] += 0.004;
            }
        }
        if still {
            return Some((0..count).map(|at| place(&turns, at)).collect());
        }
    }
    None
}

/// The side of `from` that faces `to`.
fn toward(from: &Place, to: Pair) -> Side {
    let (across, down) = (to.0 - from.middle.0, to.1 - from.middle.1);
    match (across.abs() >= 0.8 * down.abs(), across >= 0.0, down >= 0.0) {
        (true, true, _) => Side::Right,
        (true, false, _) => Side::Left,
        (false, _, true) => Side::Bottom,
        (false, _, false) => Side::Top,
    }
}

/// One way to lay a line: the sides it leaves and arrives by, the points it
/// runs through, and how easy it is, the more the better.
#[derive(Clone, Copy)]
struct Way {
    ease: f64,
    leave: Side,
    arrive: Side,
    line: Bow,
}

/// The lines laid so far from one box, each by the points it runs
/// through, and the boxes that no line may meet.
struct Lines<'a> {
    others: &'a [Place],
    laid: Vec<Bow>,
}

impl Lines<'_> {
    /// Hang `places` from `from`: each by the sides that bend its line the
    /// least, arriving not by the one its own leaves leave by, and clear of
    /// the other boxes and of the lines before it if it can. The line that
    /// has the straightest way is the first to choose. Where that leaves one
    /// without a clear way, each line in turn goes first, by each of its
    /// easiest ways, and the easiest whole is the one taken.
    fn hang(mut self, from: &Place, places: &[(Place, Option<Side>)]) -> Vec<Hung> {
        const WAYS: usize = 4;
        let alone: Vec<Vec<Way>> = places.iter().map(|place| self.ways(from, place)).collect();
        let mut order: Vec<usize> = (0..places.len()).collect();
        order.sort_by(|a, b| alone[*b][0].ease.total_cmp(&alone[*a][0].ease).then(a.cmp(b)));
        let (mut best, clear) = self.hang_after(None, &order, from, places);
        if !clear {
            for (at, ways) in alone.iter().enumerate() {
                for way in &ways[..WAYS] {
                    let (hung, _) = self.hang_after(Some((at, way)), &order, from, places);
                    if hung.0 > best.0 {
                        best = hung;
                    }
                }
            }
        }
        best.1.into_iter().flatten().collect()
    }

    /// Hang `places` in `order`, but for the `first`, which has its way: how
    /// easy the whole is, and whether no line meets anything.
    fn hang_after(
        &mut self,
        first: Option<(usize, &Way)>,
        order: &[usize],
        from: &Place,
        places: &[(Place, Option<Side>)],
    ) -> ((f64, Vec<Option<Hung>>), bool) {
        let mut hung = vec![None; places.len()];
        let (mut whole, mut clear) = (0.0, true);
        self.laid.clear();
        let rest = order
            .iter()
            .filter(|at| first.is_none_or(|(first, _)| first != **at));
        let rest = rest.map(|at| (*at, None));
        for (at, way) in first.map(|(at, way)| (at, Some(*way))).into_iter().chain(rest) {
            let (place, _) = places[at];
            let way = way.unwrap_or_else(|| self.ways(from, &places[at])[0]);
            clear &= self.meets(&way.line, &place) == 0.0;
            whole += way.ease;
            self.laid.push(way.line);
            hung[at] = Some(Hung {
                place,
                from: way.leave,
                to: way.arrive,
            });
        }
        ((whole, hung), clear)
    }

    /// Every way from `from` to a place, the easiest first.
    fn ways(&self, from: &Place, (to, taken): &(Place, Option<Side>)) -> Vec<Way> {
        const ALL: [Side; 4] = [Side::Right, Side::Left, Side::Top, Side::Bottom];
        let mut ways = Vec::new();
        for leave in ALL {
            for arrive in ALL.into_iter().filter(|side| Some(*side) != *taken) {
                let (a, b) = (from.at(leave), to.at(arrive));
                let (across, down) = (b.0 - a.0, b.1 - a.1);
                let long = across.hypot(down).max(1.0);
                let (out, back) = (leave.out(), arrive.out());
                let leaves = (across * out.0 + down * out.1) / long;
                let arrives = -(across * back.0 + down * back.1) / long;
                let line = line((a, out), (b, back));
                let ease = leaves.min(arrives) + 0.2 * (leaves + arrives) - self.meets(&line, to);
                ways.push(Way {
                    ease,
                    leave,
                    arrive,
                    line,
                });
            }
        }
        ways.sort_by(|a, b| b.ease.total_cmp(&a.ease));
        ways
    }

    /// What `line` to the box `to` meets: another box, which weighs the
    /// most, another line that it crosses, or one that it runs along once
    /// both have parted, which weighs more the longer it does.
    fn meets(&self, line: &Bow, to: &Place) -> f64 {
        let here = |point: &Pair| Place {
            middle: *point,
            size: (40.0, 40.0),
        };
        let others = || self.others.iter().filter(|other| other.middle != to.middle);
        let boxed = line.points[1..20]
            .iter()
            .any(|point| others().any(|other| here(point).near(other, 0.0)));
        let by: Vec<&Bow> = self.laid.iter().filter(|laid| line.near(laid, CLOSE)).collect();
        let far = line.points[8..].iter().filter(|point| {
            let mut laid = by.iter().flat_map(|laid| laid.points[8..].windows(2));
            laid.any(|step| off(**point, step) < CLOSE)
        });
        let crossed = self.laid.iter().any(|laid| cross(line, laid));
        let weight = |met: bool, weight: f64| f64::from(u8::from(met)) * weight;
        weight(boxed, 4.0) + weight(crossed, 2.0) + 0.3 * far.count() as f64
    }
}

/// How near two lines are that run along each other.
const CLOSE: f64 = 55.0;

/// For how many of its points `one` runs along `other` once both have parted.
fn along(one: &Bow, other: &Bow) -> usize {
    along_from(8, one, other)
}

/// The same with all that `other` has `from` one of its points on.
fn along_from(from: usize, one: &Bow, other: &Bow) -> usize {
    let beside = |point: &&Pair| {
        other.points[from..]
            .windows(2)
            .any(|step| off(**point, step) < CLOSE)
    };
    let near = one.near(other, CLOSE);
    one.points[8..]
        .iter()
        .filter(|point| near && beside(point))
        .count()
}

/// How far a point is from a step of a line.
fn off(point: Pair, step: &[Pair]) -> f64 {
    let (a, b) = (step[0], step[1]);
    let way = (b.0 - a.0, b.1 - a.1);
    let along = (point.0 - a.0) * way.0 + (point.1 - a.1) * way.1;
    let share = (along / (way.0 * way.0 + way.1 * way.1).max(1.0)).clamp(0.0, 1.0);
    (point.0 - a.0 - share * way.0).hypot(point.1 - a.1 - share * way.1)
}

/// Whether two lines cross, but for where both leave one place, whether their
/// fans turn them as far as they ask or to an arch.
fn cross(one: &Bow, other: &Bow) -> bool {
    let turn = |a: Pair, b: Pair, c: Pair| (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
    let parted = |a: &[Pair], b: &[Pair]| {
        turn(a[0], a[1], b[0]) * turn(a[0], a[1], b[1]) < 0.0
            && turn(b[0], b[1], a[0]) * turn(b[0], b[1], a[1]) < 0.0
    };
    let met = |one: &[Pair], other: &[Pair]| {
        let mut steps = one[1..].windows(2);
        steps.any(|step| other[1..].windows(2).any(|other| parted(step, other)))
    };
    one.near(other, 0.0) && (met(&one.points, &other.points) || met(&one.arched, &other.arched))
}

/// A line by points along it, and the corners of the box they lie in.
#[derive(Clone, Copy)]
pub struct Bow {
    pub points: [Pair; 21],
    /// The same where the fan turns it twice as far, to a round arch.
    arched: [Pair; 21],
    low: Pair,
    high: Pair,
}

impl Bow {
    /// Whether the boxes of two lines come within `air` of each other:
    /// where not, neither do the lines.
    fn near(&self, other: &Bow, air: f64) -> bool {
        let apart = |low: f64, high: f64| low > high + air;
        !(apart(self.low.0, other.high.0)
            || apart(other.low.0, self.high.0)
            || apart(self.low.1, other.high.1)
            || apart(other.low.1, self.high.1))
    }

    /// Whether a line so `wide` along it may touch `place`, whether its fan
    /// turns it as far as it asks or to an arch.
    pub fn over(&self, place: &Place, wide: f64) -> bool {
        let half = ((place.size.0 + wide) / 2.0, (place.size.1 + wide) / 2.0);
        let mut steps = self.points.windows(2).chain(self.arched.windows(2));
        steps.any(|step| {
            // What of the step lies between two sides of the box, and then
            // between the other two.
            let between = |a: f64, b: f64, half: f64, (from, to): Pair| {
                let way = b - a;
                match way.abs() < f64::EPSILON {
                    true if a.abs() < half => (from, to),
                    true => (1.0, 0.0),
                    false => {
                        let (one, other) = ((-half - a) / way, (half - a) / way);
                        (from.max(one.min(other)), to.min(one.max(other)))
                    }
                }
            };
            let (a, b) = (step[0], step[1]);
            let of = |at: Pair| (at.0 - place.middle.0, at.1 - place.middle.1);
            let (a, b) = (of(a), of(b));
            let part = between(a.1, b.1, half.1, between(a.0, b.0, half.0, (0.0, 1.0)));
            part.0 < part.1
        })
    }
}

/// How far from square to its side a line of a fan leaves toward its end: no
/// further than the way there.
const SPLAY: f64 = 40.0 * std::f64::consts::PI / 180.0;

/// Points along the line from one place to another, each a point and the way
/// out of it, near to how the map draws it: it leaves turned to where it goes,
/// as one of a fan, and arrives square to the side, and each end holds its way
/// for about half of how far the other lies ahead of it.
pub fn line((a, out): (Pair, Pair), (b, back): (Pair, Pair)) -> Bow {
    let way = (b.0 - a.0, b.1 - a.1);
    let run = |turn: f64| {
        [
            a,
            handle(a, out, way, turn),
            handle(b, back, (-way.0, -way.1), 0.0),
            b,
        ]
    };
    bow(run(1.0), run(2.0))
}

/// The handle of a line's end that goes `out` of its side, turned by `turn` of
/// how far off that its `way` goes.
fn handle(from: Pair, out: Pair, way: Pair, turn: f64) -> Pair {
    let off = (out.0 * way.1 - out.1 * way.0).atan2(out.0 * way.0 + out.1 * way.1);
    let (sin, cos) = (turn * off).clamp(-SPLAY, SPLAY).sin_cos();
    let out = (out.0 * cos - out.1 * sin, out.0 * sin + out.1 * cos);
    let ahead = (out.0 * way.0 + out.1 * way.1).abs();
    let reach = 0.5523 * ahead.max(way.0.hypot(way.1) / 3.0);
    (from.0 + out.0 * reach, from.1 + out.1 * reach)
}

/// The line of a cubic by its ends and handles, and of where its fan turns it
/// twice as far.
fn bow(points: [Pair; 4], arched: [Pair; 4]) -> Bow {
    let run = |cubic: [Pair; 4]| -> [Pair; 21] {
        std::array::from_fn(|at| {
            let t = at as f64 / 20.0;
            let u = 1.0 - t;
            let parts = [u * u * u, 3.0 * t * u * u, 3.0 * t * t * u, t * t * t];
            let along = |way: [f64; 4]| way.iter().zip(parts).map(|(way, part)| way * part).sum::<f64>();
            (along(cubic.map(|at| at.0)), along(cubic.map(|at| at.1)))
        })
    };
    let points = run(points);
    let corner = |most: fn(f64, f64) -> f64| {
        let far = points.iter().copied();
        far.reduce(|a, b| (most(a.0, b.0), most(a.1, b.1)))
            .unwrap_or_default()
    };
    Bow {
        points,
        arched: run(arched),
        low: corner(f64::min),
        high: corner(f64::max),
    }
}

/// Where the turns of a line whose letters are `size` begin: the map draws
/// it straight out of each end as far as two lines of its letters are high, or
/// a quarter of the way between the ends where that is less.
pub fn led(ends: [(Pair, Pair); 2], size: f64) -> [(Pair, Pair); 2] {
    let [(a, _), (b, _)] = ends;
    let lead = (2.0 * f64::from(LINE_HEIGHT_FACTOR) * size).min(0.25 * (b.0 - a.0).hypot(b.1 - a.1));
    ends.map(|(at, out)| ((at.0 + out.0 * lead, at.1 + out.1 * lead), out))
}

/// The parts of the line from one place to another through `points`, as the
/// map draws it where its turns begin at `led`: square to both sides, and by
/// each point along the line through those on either side of it.
pub fn arc(ends: [Pair; 2], led: [(Pair, Pair); 2], points: &[Pair]) -> Vec<Bow> {
    let [(a, out), (b, back)] = led;
    let all = [&[a], points, &[b]].concat();
    let to = |from: usize, to: usize| (all[to].0 - all[from].0, all[to].1 - all[from].1);
    let by = |at: usize, last: usize, next: usize| {
        let way = to(last, next);
        (all[at].0 + way.0 / 6.0, all[at].1 + way.1 / 6.0)
    };
    let end = all.len() - 1;
    let part = |at: usize| {
        let leave = match at {
            0 => handle(a, out, to(0, 1), 0.0),
            _ => by(at, at - 1, at + 1),
        };
        let arrive = match at + 1 == end {
            true => handle(b, back, to(end, at), 0.0),
            false => by(at + 1, at + 2, at),
        };
        [all[at], leave, arrive, all[at + 1]]
    };
    let straight = |from: Pair, to: Pair| [from, from, to, to];
    let parts = [straight(ends[0], a)].into_iter().chain((0..end).map(part));
    parts
        .chain([straight(b, ends[1])])
        .map(|part| bow(part, part))
        .collect()
}

/// The points of a round way outside from where one end's turn begins to
/// where the other's does, each a point and the way out, that goes at least as
/// far out of each as `least`:
/// half an ellipse between two that go out the same way, and three quarters
/// of a round between two that go out across each other. An end that lies
/// back runs level until it joins.
pub fn about(ends: [(Pair, Pair); 2], least: [f64; 2]) -> Vec<Pair> {
    let along = |way: Pair, out: Pair| way.0 * out.0 + way.1 * out.1;
    let to = |from: Pair, to: Pair| (to.0 - from.0, to.1 - from.1);
    let go = |at: Pair, out: Pair, far: f64| (at.0 + out.0 * far, at.1 + out.1 * far);
    let [(a, out), (b, back)] = ends;
    let way = to(a, b);
    // How far the turn at an end reaches, and where the way is farthest out,
    // each with its heading there.
    let (reach, stops) = if out == back {
        let ahead = along(way, out);
        let across = go(way, out, -ahead);
        let wide = across.0.hypot(across.1);
        let deep = least[0].max(ahead.max(0.0) + 0.46 * wide);
        let heading = (across.0 / wide, across.1 / wide);
        (
            0.55 * wide,
            vec![(go(go(a, out, deep), heading, wide / 2.0), heading)],
        )
    } else {
        let chord = way.0.hypot(way.1);
        let reach = 0.5 * chord;
        // Neither of its sides is so short that the way is pinched there.
        let deep = |least: f64, ahead: f64| least.max(reach + (0.7 * chord + ahead).max(0.0));
        let low = go(go(a, out, deep(least[0], along(way, out))), back, reach);
        let high = go(go(b, back, deep(least[1], -along(way, back))), out, reach);
        (reach, vec![(low, back), (high, (-out.0, -out.1))])
    };
    // The points of an end's level run from where the turn begins, the legs
    // of it longer the farther they are from there.
    let level = |(at, out): (Pair, Pair), stop: Pair| {
        let mut rest = along(to(at, stop), out) - reach;
        let mut points = Vec::new();
        if rest > 0.4 * reach {
            points.push(go(at, out, rest));
            let mut leg = 0.75 * reach;
            while rest > 2.0 * leg {
                rest -= leg;
                leg *= 2.0;
                points.push(go(at, out, rest));
            }
        }
        points
    };
    let (first, last) = (
        level(ends[0], stops[0].0),
        level(ends[1], stops[stops.len() - 1].0),
    );
    let mut turns = vec![(first.first().copied().unwrap_or(a), out)];
    turns.extend(&stops);
    turns.push((last.first().copied().unwrap_or(b), (-back.0, -back.1)));
    let mut points: Vec<Pair> = first.into_iter().rev().collect();
    for turn in turns.windows(2) {
        let [(from, leave), (stop, arrive)] = [turn[0], turn[1]];
        let way = to(from, stop);
        let (far, wide) = (along(way, leave), along(way, arrive));
        let legs = (0.7 * (far + wide) / reach).round().max(2.0);
        points.extend((1..legs as usize).map(|leg| {
            let (sin, cos) = (leg as f64 / legs * std::f64::consts::FRAC_PI_2).sin_cos();
            go(go(from, leave, far * sin), arrive, wide * (1.0 - cos))
        }));
        points.push(stop);
    }
    points.pop();
    points.extend(last);
    points
}

/// The names on the rim so far, and the last stretch of the line to each.
#[derive(Clone, Default)]
struct Names {
    boxes: Vec<Place>,
    stalks: Vec<Place>,
}

impl Names {
    /// Hang a name of `size` on the rim at `point`, its line coming from a
    /// box's side `from`: on the rim itself, or in the first row beyond it
    /// where it touches nothing.
    fn hang(&mut self, point: Pair, size: Pair, from: Side) -> Option<Hung> {
        let out = from.out();
        for row in 0..ROWS {
            let far = row as f64 * ROW;
            let middle = (
                point.0 + out.0 * (size.0 / 2.0 + far),
                point.1 + out.1 * (size.1 / 2.0 + far),
            );
            let place = Place { middle, size };
            let long = 240.0 + far;
            let foot = place.at(from.opposite());
            let stalk = Place {
                middle: (foot.0 - out.0 * long / 2.0, foot.1 - out.1 * long / 2.0),
                size: (
                    30.0 + (long - 30.0) * out.0.abs(),
                    30.0 + (long - 30.0) * out.1.abs(),
                ),
            };
            let free = !self.boxes.iter().any(|other| place.near(other, AIR))
                && !self.stalks.iter().any(|other| place.near(other, 4.0))
                && !self.boxes.iter().any(|other| stalk.near(other, 4.0));
            if free {
                self.boxes.push(place);
                self.stalks.push(stalk);
                return Some(Hung {
                    place,
                    from,
                    to: from.opposite(),
                });
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bow(from: &Place, to: &Hung) -> Bow {
        let end = |place: &Place, side: Side| (place.at(side), side.out());
        line(end(from, to.from), end(&to.place, to.to))
    }

    /// A line leans out of the fan it starts in and comes square to the side
    /// it ends at.
    #[test]
    fn test_line_leans_as_it_leaves_and_is_square_as_it_comes() {
        let points = line(((0.0, 0.0), (1.0, 0.0)), ((400.0, 300.0), (-1.0, 0.0))).points;
        let slope = |from: usize| {
            let (a, b) = (points[from], points[from + 1]);
            (b.1 - a.1) / (b.0 - a.0)
        };
        assert!(slope(0) > 0.5 && slope(19) < 0.2, "{} {}", slope(0), slope(19));
    }

    /// The lines from one box to those about it each go their own way: none
    /// crosses another or runs along it. The first stand as the modules of a
    /// large package do; of the second, each line's own easiest way is not
    /// the easiest for all.
    #[test]
    fn test_hang_keeps_lines_apart() {
        let large = [
            (-344.0, 1945.0, 210.0),
            (-946.0, 1434.0, 250.0),
            (-1256.0, 1015.0, 256.0),
            (-1456.0, 566.0, 210.0),
            (-1548.0, 1.0, 210.0),
            (-1408.0, -754.0, 287.0),
            (-946.0, -1484.0, 273.0),
            (-269.0, -2043.0, 210.0),
        ];
        let close = [
            (1160.0, 210.0, 240.0),
            (1100.0, 620.0, 240.0),
            (720.0, 930.0, 240.0),
            (210.0, 1240.0, 240.0),
            (-590.0, 830.0, 240.0),
            (-710.0, 490.0, 240.0),
            (-640.0, 290.0, 240.0),
        ];
        for (about, wide, leaves) in [(&large[..], 472.0, Some(Side::Left)), (&close[..], 400.0, None)] {
            let from = Place {
                middle: (0.0, 0.0),
                size: (wide, 210.0),
            };
            let taken = |to: Pair| leaves.unwrap_or_else(|| toward(&from, to));
            let place = |(across, down, wide): &(f64, f64, f64)| Place {
                middle: (*across, *down),
                size: (*wide, 140.0),
            };
            let places: Vec<(Place, Option<Side>)> = (about.iter().map(place))
                .map(|place| (place, Some(taken(place.middle))))
                .collect();
            let others: Vec<Place> = (places.iter().map(|(place, _)| *place)).chain([from]).collect();
            let lines = Lines {
                others: &others,
                laid: Vec::new(),
            };
            let drawn: Vec<Bow> = (lines.hang(&from, &places).iter().map(|to| bow(&from, to))).collect();
            assert_eq!(drawn.len(), about.len());
            for (at, one) in drawn.iter().enumerate() {
                for (before, other) in drawn[..at].iter().enumerate() {
                    let beside = |point: &&Pair| {
                        other.points[8..]
                            .windows(2)
                            .any(|step| off(**point, step) < CLOSE)
                    };
                    let along = one.points[8..].iter().filter(beside).count();
                    assert!(!cross(one, other) && along == 0, "{before} and {at}: {along}");
                }
            }
        }
    }

    /// A line touches a place that only the arch its fan may turn it to
    /// runs over, and one that lies between two of its points.
    #[test]
    fn test_over_sees_the_arch_and_between_the_points() {
        let drawn = line(((-3643.0, 108.0), (-1.0, 0.0)), ((-9637.0, -314.0), (1.0, 0.0)));
        let under = Place {
            middle: (-6633.5, -312.0),
            size: (293.0, 62.0),
        };
        assert!(drawn.over(&under, WIDE));
        let (from, to) = (drawn.points[9], drawn.points[10]);
        let speck = |down: f64| Place {
            middle: ((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0 + down),
            size: (1.0, 1.0),
        };
        assert!(drawn.over(&speck(0.0), 1.0) && !drawn.over(&speck(2000.0), 1.0));

        // A line that starts between the two shapes, and leaves through the
        // arch, crosses it.
        let mid = |way: &[Pair; 21]| ((way[9].0 + way[10].0) / 2.0, (way[9].1 + way[10].1) / 2.0);
        let (near, far) = (mid(&drawn.points), mid(&drawn.arched));
        let out = (far.0 - near.0, far.1 - near.1);
        let along = |share: f64| (near.0 + share * out.0, near.1 + share * out.1);
        let long = out.0.hypot(out.1);
        let out = (out.0 / long, out.1 / long);
        let through = line((along(0.5), out), (along(2.0), (-out.0, -out.1)));
        assert!(cross(&drawn, &through) && cross(&through, &drawn));
    }

    /// A line leaves turned to where it goes, but by no more than the map
    /// turns one of a fan, and arrives square to the side it arrives by.
    #[test]
    fn test_line_leaves_turned_and_arrives_square() {
        for (down, turned) in [(500.0, 26.6), (1500.0, 40.0)] {
            let line = line(((0.0, 0.0), (1.0, 0.0)), ((1000.0, down), (-1.0, 0.0))).points;
            let way = |a: Pair, b: Pair| (b.1 - a.1).atan2(b.0 - a.0).to_degrees();
            assert!((way(line[0], line[1]) - turned).abs() < 5.0, "{:?}", line[1]);
            assert!(way(line[19], line[20]).abs() < 8.0, "{:?}", line[19]);
        }
    }

    /// Each box of a round but the root, and where the line to it comes from.
    fn stood(root: Pair, laid: &[LaidPetal]) -> Vec<(Place, Hung)> {
        let middle = Place {
            middle: (0.0, 0.0),
            size: root,
        };
        let mut all = Vec::new();
        for petal in laid {
            let petal_node = petal.node.unwrap();
            all.push((middle, petal_node));
            for arm in &petal.arms {
                all.extend(arm.node.map(|node| (petal_node.place, node)));
                let stem = arm.node.unwrap_or(petal_node).place;
                all.extend(arm.leaves.iter().map(|leaf| (stem, *leaf)));
            }
        }
        all
    }

    /// The boxes of a round before and after [`nearer`], of which none has come
    /// to touch another or the root, and no line to cross another.
    fn brought(root: Pair, petals: &[Petal]) -> Vec<((Place, Hung), (Place, Hung))> {
        let laid = lay(root, petals).unwrap();
        let before = stood(root, &laid);
        let after = stood(root, &nearer(root, petals, laid));
        let crossed = |all: &[(Place, Hung)], a: usize, b: usize| {
            cross(&bow(&all[a].0, &all[a].1), &bow(&all[b].0, &all[b].1))
        };
        for (at, (_, one)) in after.iter().enumerate() {
            let (x, y) = one.place.middle;
            assert!(x.is_finite() && y.is_finite(), "{at} stands nowhere");
            assert!(!one.place.near(&after[0].0, AIR), "{at} touches the root");
            for (old, (_, other)) in after[..at].iter().enumerate() {
                assert!(!one.place.near(&other.place, AIR), "{at} touches {old}");
                assert!(
                    !crossed(&after, at, old) || crossed(&before, at, old),
                    "{at} now crosses {old}"
                );
            }
        }
        before.into_iter().zip(after).collect()
    }

    /// A box whose line has little to say stands as near to what it hangs
    /// from as that asks for, one whose line has enough stays, and nothing
    /// comes to touch or to cross. With two petals of two arms, some lines run
    /// exactly level.
    #[test]
    fn test_nearer_brings_in_what_has_little_to_say() {
        for (count, leaves, little, least) in [(5, 2, 400.0, 14), (5, 4, 300.0, 1), (2, 2, 150.0, 0)] {
            let leaf = |at: usize| Leaf {
                size: (200.0, 100.0),
                most: if at == 0 { (little, little) } else { ENDLESS },
            };
            let arm = |_| Arm {
                size: Some((240.0, 140.0)),
                most: ENDLESS,
                leaves: (0..leaves).map(leaf).collect(),
            };
            let petals: Vec<Petal> = (0..count)
                .map(|_| Petal {
                    size: Some((400.0, 200.0)),
                    least: (0.0, 0.0),
                    most: ENDLESS,
                    arms: (0..if count == 2 { 2 } else { 3 }).map(arm).collect(),
                })
                .collect();
            let arms = petals[0].arms.len();
            let way = |(from, to): &(Place, Hung)| {
                let (a, b) = (from.at(to.from), to.place.at(to.to));
                (b.0 - a.0).hypot(b.1 - a.1)
            };
            let mut came = 0;
            for (at, (was, is)) in brought((500.0, 300.0), &petals).iter().enumerate() {
                // A petal, then its arms, each before its leaves.
                let within = at % (1 + arms * (1 + leaves));
                if within > 0 && (within - 1) % (1 + leaves) == 1 {
                    let (was, is) = (way(was), way(is));
                    assert!(was > 600.0 && is >= little / BENT, "{was} to {is}");
                    came += usize::from(is < 1.4 * little);
                } else {
                    assert_eq!(was.1.place.middle, is.1.place.middle);
                }
            }
            assert!(came >= least, "only {came} came as near as they could");
        }
    }

    /// The same of a round as uneven as a real crate's: a leaf that would come
    /// nearer across another's line stays on its side of it.
    #[test]
    fn test_nearer_crosses_no_line_of_an_uneven_round() {
        // Each petal's arms: whether the arm has a box, and its leaves, each by
        // its width and how long its line is at the most, 0 for any length.
        type Arms<'a> = &'a [(bool, &'a [(u16, u16)])];
        let round: [Arms; 10] = [
            &[
                (true, &[(450, 0), (390, 2000), (480, 800), (670, 2400)]),
                (false, &[(150, 0), (210, 1400), (270, 1500)]),
                (true, &[(150, 3300), (140, 800), (170, 200)]),
                (
                    true,
                    &[
                        (230, 0),
                        (300, 2500),
                        (500, 1700),
                        (310, 3600),
                        (510, 1900),
                        (420, 0),
                    ],
                ),
            ],
            &[
                (true, &[(270, 1100), (300, 1800), (200, 7300)]),
                (
                    true,
                    &[
                        (190, 800),
                        (140, 0),
                        (240, 4300),
                        (240, 4100),
                        (320, 1200),
                        (210, 4500),
                    ],
                ),
                (
                    true,
                    &[
                        (290, 2600),
                        (180, 1000),
                        (200, 700),
                        (180, 1500),
                        (220, 1700),
                        (140, 0),
                    ],
                ),
            ],
            &[(
                false,
                &[
                    (260, 7800),
                    (280, 1700),
                    (240, 0),
                    (370, 2500),
                    (370, 2400),
                    (220, 2400),
                ],
            )],
            &[(
                false,
                &[
                    (290, 0),
                    (340, 2800),
                    (260, 0),
                    (280, 2700),
                    (340, 0),
                    (440, 6500),
                ],
            )],
            &[(
                false,
                &[(120, 0), (140, 0), (300, 0), (350, 6100), (100, 500), (190, 500)],
            )],
            &[
                (
                    false,
                    &[
                        (140, 0),
                        (200, 600),
                        (240, 2200),
                        (180, 5300),
                        (240, 7500),
                        (200, 2200),
                    ],
                ),
                (true, &[(170, 200)]),
            ],
            &[(
                false,
                &[
                    (200, 8900),
                    (60, 1400),
                    (290, 900),
                    (450, 1400),
                    (460, 800),
                    (580, 400),
                ],
            )],
            &[(false, &[(140, 0), (220, 600), (240, 0), (250, 8500), (380, 1300)])],
            &[(
                false,
                &[
                    (250, 5000),
                    (320, 2800),
                    (490, 1800),
                    (410, 1700),
                    (540, 800),
                    (600, 1000),
                ],
            )],
            &[(false, &[(250, 400), (150, 3600)])],
        ];
        let leaf = |&(wide, most): &(u16, u16)| Leaf {
            size: (f64::from(wide), 62.0),
            most: match f64::from(most) {
                0.0 => ENDLESS,
                most => (most / 2.7, most),
            },
        };
        let petals: Vec<Petal> = (round.iter())
            .map(|arms| Petal {
                size: Some((550.0, 424.0)),
                least: (250.0, 760.0),
                most: ENDLESS,
                arms: (arms.iter())
                    .map(|(boxed, leaves)| Arm {
                        size: boxed.then_some((282.0, 212.0)),
                        most: ENDLESS,
                        leaves: leaves.iter().map(leaf).collect(),
                    })
                    .collect(),
            })
            .collect();
        let brought = brought((1700.0, 1190.0), &petals);
        let came =
            |((_, was), (_, is)): &&((Place, Hung), (Place, Hung))| was.place.middle != is.place.middle;
        assert!(brought.iter().filter(came).count() > 10);
    }
}
