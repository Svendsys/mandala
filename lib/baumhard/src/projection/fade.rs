// SPDX-License-Identifier: MPL-2.0

//! How much of what the lines at a node ask of one another each line of them
//! has, by how opaque they are drawn (#453): a line pushes the others aside
//! in proportion to its opacity, so that nothing jumps as one fades in.

use std::collections::BTreeMap;

/// How many opacities are told apart at one node. Past as many, each counts
/// as the next of as many even steps.
const MOST: usize = 8;

/// Lines at one node, by their opacities: nested sets of them, the first of
/// the most opaque alone, each after it with those of the next lower opacity
/// too, the last of all of them. What a line is to draw it is to find in
/// each set that holds it, as if no other line were there, and to mix by
/// [`Self::parts`]. So what lines of one opacity draw, whatever it is, is
/// what they draw where all are opaque; one at no opacity leaves the others
/// as they are without it; and between the two nothing jumps.
pub(crate) struct Levels {
    /// The least opacity in each set, from the highest down.
    least: Vec<f32>,
    /// Whether they are more than [`MOST`], and read in steps.
    steps: bool,
}

impl Levels {
    /// The sets of lines drawn at `opacities`, from `0` to `1` each. O(n log n).
    pub(crate) fn of(opacities: impl Iterator<Item = f32>) -> Levels {
        let mut least: Vec<f32> = opacities.collect();
        let sort = |least: &mut Vec<f32>| {
            least.sort_by(|a, b| b.total_cmp(a));
            least.dedup();
        };
        sort(&mut least);
        let steps = least.len() > MOST;
        if steps {
            least.iter_mut().for_each(|opacity| *opacity = step(*opacity));
            sort(&mut least);
        }
        Levels { least, steps }
    }

    /// How many sets there are: one where all lines are as opaque, and at
    /// most one more than [`MOST`].
    pub(crate) fn count(&self) -> usize {
        self.least.len()
    }

    /// The first set that holds a line drawn at `opacity`: all after it do.
    fn first(&self, opacity: f32) -> usize {
        let opacity = if self.steps { step(opacity) } else { opacity };
        let last = self.least.len().saturating_sub(1);
        self.least.partition_point(|&least| least > opacity).min(last)
    }

    /// Whether set `at` holds a line drawn at `opacity`.
    pub(crate) fn holds(&self, at: usize, opacity: f32) -> bool {
        self.first(opacity) <= at
    }

    /// Each set, and the least opacity in it.
    pub(crate) fn sets(&self) -> impl Iterator<Item = (usize, f32)> + '_ {
        self.least.iter().copied().enumerate()
    }

    /// The sets a line drawn at `opacity` mixes what it draws from, and its
    /// share of each, all of them together `1`: of each, by how much of its
    /// own opacity lies between that set's least and the next one's. One at
    /// no opacity draws what it would among all of them.
    pub(crate) fn parts(&self, opacity: f32) -> Vec<(usize, f32)> {
        let first = self.first(opacity);
        let own = self.least.get(first).copied().unwrap_or(0.0);
        if own <= 0.0 {
            return vec![(first, 1.0)];
        }
        (first..self.least.len())
            .map(|at| {
                let next = self.least.get(at + 1).copied().unwrap_or(0.0);
                (at, (self.least[at] - next) / own)
            })
            .filter(|part| part.1 > 0.0)
            .collect()
    }
}

/// Gives each of `opacities` the highest of those of one braid with it:
/// `braid` says which of the lines are in one. A line is never half woven,
/// so its braid comes as a whole. O(n log n).
pub(crate) fn together<K: Ord>(opacities: &mut [f32], braid: impl Fn(usize) -> Option<K>) {
    let mut highest: BTreeMap<K, f32> = BTreeMap::new();
    for (at, opacity) in opacities.iter().enumerate() {
        if let Some(braid) = braid(at) {
            let highest = highest.entry(braid).or_default();
            *highest = highest.max(*opacity);
        }
    }
    for (at, opacity) in opacities.iter_mut().enumerate() {
        *opacity = (braid(at).and_then(|braid| highest.get(&braid).copied())).unwrap_or(*opacity);
    }
}

/// The least of [`MOST`] even steps that is no less than `opacity`.
fn step(opacity: f32) -> f32 {
    (opacity * MOST as f32).ceil() / MOST as f32
}

/// The mix of `parts`, each by its share: what they all are where they are
/// one, to the bit. Nothing of none.
pub(crate) fn mixed(parts: impl DoubleEndedIterator<Item = (f32, f32)>) -> f32 {
    let mut parts = parts.rev();
    let last = parts.next().map_or(0.0, |part| part.1);
    last + parts.map(|(share, value)| share * (value - last)).sum::<f32>()
}
