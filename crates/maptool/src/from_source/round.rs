// SPDX-License-Identifier: MPL-2.0

//! The places of a mandala: a root in the middle, its petals on an ellipse
//! about it, their arms on a second, and the leaves on an outer rim that
//! closes all the way round, evenly spaced.
//!
//! Every radius follows what stands on it. The rings grow together until
//! the rim has room for its leaves and no two boxes touch, so the smallest
//! that will do is the one that is drawn.

use std::f64::consts::TAU;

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

/// A leaf may stand aside of its arm where the way to it has less than this
/// of the way its fan leaves by: about where another side of the arm faces
/// it.
const ASIDE: f64 = 0.8;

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
/// line to it is at the least where it runs level and where it runs
/// upright, and its arms.
pub struct Petal {
    pub size: Option<Pair>,
    pub line: Pair,
    pub arms: Vec<Arm>,
}

/// An arm to lay: the size of its own box, if it has one, and those of its
/// leaves.
pub struct Arm {
    pub size: Option<Pair>,
    pub leaves: Vec<Pair>,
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
pub fn lay(root: Pair, petals: &[Petal]) -> Option<Vec<LaidPetal>> {
    let mut grown = 1.0;
    for _ in 0..90 {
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
                    crossed.count() + usize::from(Some(*from) == taken)
                };
                (0..fan.len()).map(of).sum()
            };
            // None stands aside, or the furthest aside alone, or the two
            // furthest, and so on: the first by which the fewest lines cross.
            let mut asides: Vec<f64> = points.iter().map(ahead).filter(|ahead| *ahead < ASIDE).collect();
            asides.push(-2.0);
            asides.sort_by(f64::total_cmp);
            let fans: Vec<Vec<(Side, Bow)>> = asides.into_iter().map(fan).collect();
            let fan = fans.iter().min_by_key(|fan| crossed(fan))?;
            let mut leaves = Vec::new();
            for ((point, size), (from, _)) in points.iter().zip(&arm.leaves).zip(fan) {
                leaves.push(names.hang(*point, *size, *from)?);
            }
            drawn.extend(leaves.iter().map(|leaf: &Hung| {
                let (from, to) = (stem.at(leaf.from), leaf.place.at(leaf.to));
                line((from, leaf.from.out()), (to, leaf.to.out()))
            }));
            arms.push(LaidArm { node, leaves });
        }
        laid[*petal] = Some(LaidPetal { node, arms });
    }
    let boxes: Vec<Place> = std::iter::once(middle).chain(stems).chain(names.boxes).collect();
    let touch = |at: usize| boxes[..at].iter().any(|other| boxes[at].near(other, AIR));
    (!(0..boxes.len()).any(touch)).then(|| laid.into_iter().flatten().collect())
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
        let (level, upright) = petals[*petal].line;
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
    /// has the straightest way is the first to choose.
    fn hang(mut self, from: &Place, places: &[(Place, Option<Side>)]) -> Vec<Hung> {
        let mut order: Vec<usize> = (0..places.len()).collect();
        let ease = |at: &usize| self.ways(from, &places[*at])[0].0;
        order.sort_by(|a, b| ease(b).total_cmp(&ease(a)).then(a.cmp(b)));
        let mut hung = vec![None; places.len()];
        for at in order {
            let (_, from, to, line) = self.ways(from, &places[at])[0];
            self.laid.push(line);
            let place = places[at].0;
            hung[at] = Some(Hung { place, from, to });
        }
        hung.into_iter().flatten().collect()
    }

    /// Every way from `from` to a place, the easiest first.
    fn ways(&self, from: &Place, (to, taken): &(Place, Option<Side>)) -> Vec<(f64, Side, Side, Bow)> {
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
                let ease = leaves.min(arrives) + 0.2 * (leaves + arrives) - 2.0 * self.meets(&line, to);
                ways.push((ease, leave, arrive, line));
            }
        }
        ways.sort_by(|a, b| b.0.total_cmp(&a.0));
        ways
    }

    /// Whether `line` to the box `to` meets another box, which counts
    /// double, or runs along another line once both have parted.
    fn meets(&self, line: &Bow, to: &Place) -> f64 {
        let here = |point: &Pair| Place {
            middle: *point,
            size: (40.0, 40.0),
        };
        let others = || self.others.iter().filter(|other| other.middle != to.middle);
        let boxed = line[1..20]
            .iter()
            .any(|point| others().any(|other| here(point).near(other, 0.0)));
        let far = &line[8..];
        let lined = far.iter().any(|point| {
            let laid = self.laid.iter().flat_map(|laid| &laid[8..]);
            laid.into_iter().any(|other| here(point).near(&here(other), 20.0))
        });
        f64::from(u8::from(boxed)) * 2.0 + f64::from(u8::from(lined))
    }
}

/// Whether two lines cross, but for where both leave one place.
fn cross(one: &Bow, other: &Bow) -> bool {
    let turn = |a: Pair, b: Pair, c: Pair| (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
    let parted = |a: &[Pair], b: &[Pair]| {
        turn(a[0], a[1], b[0]) * turn(a[0], a[1], b[1]) < 0.0
            && turn(b[0], b[1], a[0]) * turn(b[0], b[1], a[1]) < 0.0
    };
    let steps = || other[1..].windows(2);
    one[1..]
        .windows(2)
        .any(|step| steps().any(|other| parted(step, other)))
}

/// A line by points along it.
type Bow = [Pair; 21];

/// Points along the line from one place to another that leaves and arrives
/// square to their sides, each a point and the way out of it.
fn line((a, out): (Pair, Pair), (b, back): (Pair, Pair)) -> Bow {
    let reach = 0.5523 * (b.0 - a.0).hypot(b.1 - a.1).max(1.0);
    let c = (a.0 + out.0 * reach, a.1 + out.1 * reach);
    let d = (b.0 + back.0 * reach, b.1 + back.1 * reach);
    std::array::from_fn(|at| {
        let t = at as f64 / 20.0;
        let u = 1.0 - t;
        let parts = [u * u * u, 3.0 * t * u * u, 3.0 * t * t * u, t * t * t];
        let along = |way: [f64; 4]| way.iter().zip(parts).map(|(way, part)| way * part).sum::<f64>();
        (along([a.0, c.0, d.0, b.0]), along([a.1, c.1, d.1, b.1]))
    })
}

/// The names on the rim so far, and the last stretch of the line to each.
#[derive(Default)]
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
