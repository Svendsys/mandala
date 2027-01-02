// SPDX-License-Identifier: MPL-2.0

//! The `repeat` placement of a pattern that holds letters (ruling B63.1):
//! round an outline, whole copies on its two halves, each read rightward
//! or down, one letter gap all round; along an open path, whole copies
//! or else whole words, one thread from its left end to its right end,
//! parted at a word where the path runs back for longer than one.

use super::*;

/// The least two letters one straight above the other are set apart, a
/// point of their size: about a third of an x-height ([`Band::air`]).
const STACKED_AIR: f32 = 0.16;

/// How much further apart than it asks for a line sets its letters to end
/// with a whole copy, a point of their size. A line along a path that
/// would open further ends with whole words, few of which stand in the
/// middle of it, opened no further. A ring that its cap opens further is
/// reported cut short.
const MOST_OPENED: f32 = 0.33;

/// [`MOST_OPENED`] of a part of a line that opens for another, which ends
/// with a word wherever its text is: less, for its letters are read beside
/// those of the part before it, and what it has left over is air at the
/// opening.
const PART_OPENED: f32 = 0.16;

/// How much air a line of words keeps to a label on it, a point of its
/// size: about the height of a letter.
const LABEL_AIR: f32 = 0.5;

/// The most steps a line is followed by to find where it passes a label.
const PASS_STEPS: usize = 2048;

/// The most copies of a line a ring tries for the gap nearest the one it
/// asks for.
const COUNTS_TRIED: usize = 6;

/// How many times a ring's budget must still hold its two lines for its
/// work to go on: a gap solved past that takes four lays at most, a ring
/// two solves an offset, and it lays no more than two offsets after.
const PAIRS_HELD: usize = 16;

/// How many times a budget must still hold a line along a path for its
/// work to go on: its whole copies' gap and its words' take five lays at
/// most each past that, and its first ink one.
const LINES_HELD: usize = 12;

/// A pattern parted into its words and what stands between two copies of
/// it: a gap, or marks with their spaces.
struct Pattern {
    /// The words, from the first letter's to the last's, with the marks
    /// written on to them.
    words: Vec<Cluster>,
    /// What stands between two copies.
    between: Vec<Cluster>,
    /// What a line begins with: `between` from its middle on.
    head: Vec<Cluster>,
    /// What a line ends with: `between` to its middle.
    tail: Vec<Cluster>,
    /// The mark in the middle of `between`, which stands where the two
    /// lines meet and both hold; or, with none there, the gap two lines
    /// meet with: the advance of its spaces, and how many they are.
    meeting: Option<(f32, usize)>,
    /// The largest size its letters are set at.
    size: f32,
    /// Whether its line is written right to left, as its first letter is:
    /// its clusters stand here as they are read, and it is laid on the
    /// path's mirror image ([`leftward`]).
    leftward: bool,
    /// The places its words may be parted at: before every cluster of them
    /// but the first that is read after all that stand before it, so that
    /// what is read the other way than the pattern is not cut in the
    /// middle.
    parts: Vec<usize>,
}

impl Pattern {
    /// `None` for a pattern with no letter drawn.
    fn of(run: &ShapedRun) -> Option<Pattern> {
        let clusters = clusters_of(&run.glyphs, 0..run.glyphs.len());
        let letters = run.glyphs.iter().filter(|g| g.letter);
        let size = letters.map(|g| g.size).fold(0.0, f32::max);
        let letter = |c: &Cluster| c.letter && inks(c);
        let first = clusters.iter().position(letter)?;
        let last = clusters.iter().rposition(letter)?;
        let mut between: Vec<Cluster> = clusters[last + 1..]
            .iter()
            .chain(&clusters[..first])
            .cloned()
            .collect();
        let mut words = clusters[first..=last].to_vec();
        // A mark with no space between it and a word is the word's, but
        // for one written on to the words on either side of it.
        if let (Some(open), Some(close)) = (
            between.iter().position(|c| c.blank),
            between.iter().rposition(|c| c.blank),
        ) {
            words.splice(0..0, between.drain(close + 1..));
            words.extend(between.drain(..open));
        }
        let read = |c: &Cluster| {
            run.glyphs[c.glyphs.clone()]
                .iter()
                .map(|g| (g.span, g.bytes.start))
        };
        let mut from: Vec<_> = words.iter().map(|c| read(c).min()).collect();
        for i in (1..from.len()).rev() {
            from[i - 1] = from[i - 1].min(from[i]);
        }
        let mut to = None;
        let parts = (1..words.len())
            .filter(|&i| {
                to = to.max(read(&words[i - 1]).max());
                to < from[i]
            })
            .collect();
        let marks: Vec<usize> = (0..between.len()).filter(|&i| inks(&between[i])).collect();
        let half = marks.len() / 2;
        let (head, tail, meeting) = if marks.len() % 2 == 1 {
            let mid = marks[half];
            (between[mid..].to_vec(), between[..=mid].to_vec(), None)
        } else {
            let (to, from) = if marks.is_empty() {
                (0, between.len())
            } else {
                (marks[half - 1] + 1, marks[half])
            };
            let gap = &between[to..from];
            let blanks = gap.iter().filter(|c| c.blank).count();
            (
                between[from..].to_vec(),
                between[..to].to_vec(),
                Some((gap.iter().map(|c| c.advance).sum(), blanks)),
            )
        };
        Some(Pattern {
            words,
            between,
            head,
            tail,
            meeting,
            size,
            leftward: run.listing.is_some(),
            parts,
        })
    }

    /// `copies` copies, as they stand along a line.
    fn copies(&self, copies: usize) -> Vec<Cluster> {
        let mut line = Vec::new();
        for copy in 0..copies {
            if copy > 0 {
                line.extend(self.between.iter().cloned());
            }
            line.extend(self.words.iter().cloned());
        }
        line
    }

    /// A copy and what stands between it and the next.
    fn copy(&self) -> Vec<Cluster> {
        [&self.words[..], &self.between].concat()
    }

    /// The pattern's space, about as wide as a font's where it holds none.
    fn space(&self) -> f32 {
        let space = self.copy().iter().find(|c| c.blank).map(|c| c.advance);
        space.unwrap_or(0.25 * self.size)
    }

    /// Its shortest words and its longest, of those with a letter: the
    /// least wide and the least tall, for a level stretch and a steep one,
    /// then the widest and the tallest.
    fn measures(&self) -> [[Range<usize>; 2]; 2] {
        let breaks = self.breaks();
        let from = std::iter::once(0).chain(breaks.iter().copied());
        let to = breaks.iter().copied().chain([self.words.len()]);
        let words = from.zip(to).map(|(from, to)| from..to);
        let words: Vec<Range<usize>> = words
            .filter(|word| self.words[word.clone()].iter().any(|c| c.letter))
            .collect();
        let longs = [Vec2::X, Vec2::Y].map(|way| {
            let long = |word: &Range<usize>| -> f32 {
                let inks = self.words[word.clone()].iter().filter_map(|c| c.ink);
                inks.map(|ink| (ink.max - ink.min).dot(way)).sum()
            };
            words.iter().map(long).collect::<Vec<f32>>()
        });
        [1.0, -1.0].map(|sign: f32| {
            longs.each_ref().map(|long| {
                let first = |&a: &usize, &b: &usize| (sign * long[a]).total_cmp(&(sign * long[b]));
                let word = (0..words.len()).min_by(first);
                word.map_or(0..0, |k| words[k].clone())
            })
        })
    }

    /// The furthest a line that goes on with any of its words runs before it
    /// has set a whole one of more than one letter, or its longest where
    /// none has two, along a level line and an upright one, `wanted` between
    /// two letters. O(its clusters).
    fn word(&self, wanted: f32) -> Vec2 {
        let copy = self.copy();
        // Where each word begins and ends, and how many letters it has.
        let mut words: Vec<([Vec2; 2], usize)> = Vec::new();
        let (mut at, mut goes_on) = (Vec2::ZERO, false);
        for (k, cluster) in copy.iter().chain(&copy).enumerate() {
            let tall = cluster.ink.map_or(cluster.advance, |ink| ink.max.y - ink.min.y);
            let to = at + Vec2::new(cluster.advance, tall) + wanted;
            if !cluster.blank {
                if !goes_on || k == copy.len() {
                    words.push(([at, to], 0));
                }
                if let Some((ends, letters)) = words.last_mut() {
                    ends[1] = to;
                    *letters += usize::from(cluster.letter);
                }
            }
            (at, goes_on) = (to, !cluster.blank);
        }
        let most = words.iter().map(|word| word.1).max().unwrap_or(0).min(2);
        let mut whole = None;
        words
            .iter()
            .rev()
            .fold(Vec2::ZERO, |furthest, &([from, to], letters)| {
                whole = if letters >= most { Some(to) } else { whole };
                furthest.max(whole.map_or(Vec2::ZERO, |to| to - from))
            })
    }

    /// The width of its widest ink and the height of its tallest.
    fn ink(&self) -> Vec2 {
        let inks = self.words.iter().filter_map(|c| c.ink);
        inks.map(|ink| ink.max - ink.min).fold(Vec2::ZERO, Vec2::max)
    }

    /// The least two of its letters one above the other are set apart
    /// ([`Band::stacked`]).
    fn stacked(&self) -> f32 {
        STACKED_AIR * self.size
    }

    /// The gap wanted between its letters: the font's own and `spacing`.
    fn wanted(&self, spacing: f32) -> f32 {
        letters_of(&self.words).map_or(0.0, |(_, gap)| gap.max(0.0)) + spacing
    }

    /// `middle` as a line round an outline, from where the two lines meet
    /// to where they meet again.
    fn line(&self, middle: &[Cluster]) -> Vec<Cluster> {
        [&self.head, middle, &self.tail]
            .into_iter()
            .flatten()
            .cloned()
            .collect()
    }

    /// How many glyphs a copy holds.
    fn glyphs(&self) -> usize {
        glyphs_in(&self.words) + glyphs_in(&self.between)
    }

    /// Where a word that may be parted from those before it begins.
    fn breaks(&self) -> Vec<usize> {
        let begins = |&i: &usize| !self.words[i].blank && self.words[i - 1].blank;
        self.parts.iter().copied().filter(begins).collect()
    }
}

fn glyphs_in(clusters: &[Cluster]) -> usize {
    clusters.iter().map(|c| c.glyphs.len()).sum()
}

/// How a placement of repeated letters was laid, for its `trace` and the
/// counters its tests and the fuzzers read.
struct Told {
    #[cfg(any(test, fuzzing))]
    closed: bool,
    /// Its glyphs a copy, and the most it may lay.
    #[cfg(test)]
    bounds: (usize, usize),
    loss: Option<RingLoss>,
    /// Whether its cap cut it.
    capped: bool,
}

fn told(work: &Work, told: Told, placed: &PlacedRun, trace: Option<&mut Trace>) {
    let Told { loss, capped, .. } = told;
    let spent = work.spent.get();
    #[cfg(any(test, fuzzing))]
    if told.closed {
        super::super::MOST_RING_LAY.with(|most| most.set(most.get().max(spent)));
        super::super::CLOSED_STEPS.with(|steps| steps.set(steps.get().saturating_add(spent)));
    } else {
        super::super::MOST_OPEN_LAY.with(|most| most.set(most.get().max(spent)));
        super::super::take_from_line_ceiling(spent);
    }
    #[cfg(test)]
    super::super::note_laid(
        told.closed,
        super::super::LastRing {
            copy: told.bounds.0,
            glyphs: work.glyphs.get(),
            cap: told.bounds.1,
            placed: placed.glyphs.len(),
            spent,
            budget: work.budget.get(),
            tables: work.tables(),
            loss,
            held: (work.reserve(), false),
            again: 0,
        },
        (loss.is_some() && !capped).then(|| spent.saturating_sub(work.budget.get())),
        0,
    );
    if let Some(trace) = trace {
        trace.walked.clone_from(&placed.glyphs);
        trace.spent = spent;
        trace.tables = work.tables();
        trace.budget = work.budget.get();
        trace.glyphs = work.glyphs.get();
        trace.ring = loss;
        trace.capped = capped;
    }
}

/// The two lines of a ring laid at one gap.
#[derive(Clone)]
struct Pair {
    lines: [Tracked; 2],
    gap: f32,
    /// How much further apart their ends are than what stands between
    /// them asks for: less than none where they cross.
    over: f32,
}

/// The two lines' clusters, and how many gaps they hold together.
struct Lines {
    clusters: [Vec<Cluster>; 2],
    steps: usize,
}

impl Lines {
    fn new(pattern: &Pattern, middles: [&[Cluster]; 2]) -> Lines {
        let clusters = middles.map(|middle| pattern.line(middle));
        let steps = clusters.iter().map(|line| gaps_of(line).1).sum::<usize>()
            + pattern.meeting.map_or(0, |(_, blanks)| 2 * (blanks + 1));
        Lines { clusters, steps }
    }
}

/// How far apart the inks `a` and `b` are, `b` further along `way`: where
/// it is not, how far it is behind, as a negative.
fn ahead(a: (Vec2, Vec2), b: (Vec2, Vec2), way: Vec2) -> f32 {
    let on = 0.5 * (b.0 + b.1 - a.0 - a.1).dot(way);
    if on > 0.0 {
        box_gap(a, b)
    } else {
        on
    }
}

/// A ring of repeated letters being laid: its outline's halves, its pattern
/// and the gaps it asks for.
struct LetterRing<'a> {
    lay: Layout<'a>,
    run: &'a ShapedRun,
    pattern: Pattern,
    /// The least gap: the font's own.
    least: f32,
    /// The gap wanted: the font's own and the ring's `spacing`.
    wanted: f32,
    /// Whether the ring's budget stopped its work.
    stopped: Cell<bool>,
}

impl LetterRing<'_> {
    /// The two lines at gap `g`, their first inks where the lines meet at
    /// the upper left, moved along the outline by `skew`.
    fn at(&self, lines: &Lines, g: f32, skew: f32) -> Pair {
        let halves = self.lay.halves;
        let walks = [0, 1].map(|k| self.lay.walk(k, self.run));
        let starts = [halves.junctions[0].0 + skew, halves.junctions[1].0 - skew];
        let h = self.run.line_height;
        // The way from the second line to the first where they meet at `s`
        // along the first's path, a corner there cut across, and what
        // stands between the two's inks.
        let meet = |s: f32| {
            let path = halves.path(0);
            let way = (path.at(s + h).0 - path.at(s - h).0).normalize_or_zero();
            let (advance, blanks) = self.pattern.meeting?;
            Some((way, advance + (blanks + 1) as f32 * g))
        };
        let apart = meet(starts[0]).map_or(0.0, |(way, owed)| {
            // Each line's first ink moved on from where they meet, by as
            // much as sets the two that far apart.
            let firsts = [0, 1].map(|k| {
                let line = &lines.clusters[k];
                let at = line.iter().position(inks).unwrap_or(0);
                &line[at..(at + 1).min(line.len())]
            });
            let short = |d: f32| {
                let boxes = [0, 1].map(|k| {
                    let s = starts[k] + d;
                    self.lay
                        .track(&walks[k], &self.run.glyphs, firsts[k], (s, s), g)
                        .ends
                        .map(|ends| ends.0)
                });
                match boxes {
                    [Some(a), Some(b)] => owed - ahead(b, a, way),
                    _ => 0.0,
                }
            };
            // Off a corner two inks at one place on the outline stand
            // apart, so the lines may start short of it.
            let here = (0.0, short(0.0), ());
            let end = |d: f32| (d, short(d), ());
            let (low, high) = if here.1 > 0.0 {
                (here, end(owed + 4.0 * h))
            } else {
                (end(-2.0 * h), here)
            };
            falsi(
                |d| (short(d), ()),
                low,
                high,
                INK_TOLERANCE,
                INK_TOLERANCE,
                TRACK_ROUNDS,
                &|| self.lay.spent_all(),
            )
            .0
        });
        let laid = [0, 1].map(|k| {
            self.lay.track(
                &walks[k],
                &self.run.glyphs,
                &lines.clusters[k],
                (starts[k] + apart, halves.junctions[k].1),
                g,
            )
        });
        let short = laid[0].short + laid[1].short;
        // Read from ink to ink once the ends are near, along the outline
        // before that.
        let over = match (meet(halves.junctions[0].1), laid[0].ends, laid[1].ends) {
            (Some((way, owed)), Some(a), Some(b)) if short.abs() < 4.0 * h => ahead(a.1, b.1, way) - owed,
            (Some((_, owed)), ..) => short - owed,
            _ => short,
        };
        Pair {
            lines: laid,
            gap: g,
            over,
        }
    }

    /// The two lines at the gap that brings their ends together as their
    /// starts are, what is left between them and where they were to meet
    /// shared by both ends.
    fn solve(&self, lines: &Lines, warm: Option<f32>) -> Pair {
        let stop = || self.spent(lines);
        let end = self.lay.halves.junctions[0].1;
        let solve = |skew: f32, warm: Option<f32>| {
            solve_tracking(
                |g| self.at(lines, g, skew),
                |pair: &Pair| pair.over,
                lines.steps,
                end,
                warm,
                &stop,
            )
            .1
        };
        let laid = solve(0.0, warm.or(Some(self.wanted.max(0.1))));
        let skew = 0.25 * (laid.lines[0].short - laid.lines[1].short);
        if skew.abs() <= 0.5 || stop() {
            return laid;
        }
        solve(skew, Some(laid.gap))
    }

    /// Whether the ring's budget is spent but for what laying `lines` to
    /// the end may take ([`PAIRS_HELD`]).
    fn spent(&self, lines: &Lines) -> bool {
        let [a, b] = [0, 1].map(|k| track_steps(track_lays(&lines.clusters[k])));
        let spent = !self
            .lay
            .work
            .affords(PAIRS_HELD.saturating_mul(a + b + 4 * track_steps(1)));
        self.stopped.set(self.stopped.get() || spent);
        spent
    }

    /// Whether `pair`, `lines` as solved, stands at no less than the least
    /// gap and its lines do not cross.
    fn holds(&self, lines: &Lines, pair: &Pair) -> bool {
        let crossing = line_tolerance(lines.steps, self.lay.halves.junctions[0].1);
        pair.gap >= self.least - GAP_TOLERANCE && pair.over >= -crossing.max(0.05)
    }

    /// As many whole copies a half as bring the gap nearest the one
    /// wanted, never less than the font's own, and whether `cap` glyphs
    /// hold so few that they stand further apart than [`MOST_OPENED`]:
    /// `None` where a half holds none.
    fn whole(&self, cap: usize) -> Option<(Lines, bool)> {
        let most = cap / (2 * self.pattern.glyphs());
        if most == 0 {
            return None;
        }
        let lines = |n: usize| {
            let copies = self.pattern.copies(n);
            Lines::new(&self.pattern, [&copies, &copies])
        };
        // How long a copy is on the halves at the gap wanted, by one and
        // by two: what stands where they meet is left out.
        let halves = self.lay.halves;
        let of = |n: usize| {
            let line = self.pattern.line(&self.pattern.copies(n));
            self.lay
                .reach(0, self.run, &line, halves.junctions[0].0, self.wanted)
        };
        let copy = of(2) - of(1);
        let room = halves.junctions[0].1 - halves.junctions[0].0;
        let mut n = ((room / copy).round() as usize).clamp(1, most);
        let mut best: Option<(f32, usize)> = None;
        // The gap a ring its cap holds copies back from is not short at.
        let near = MOST_OPENED * self.pattern.size;
        // From the count a straight line would hold, on the side the gap
        // wanted is on.
        let mut tried = Vec::new();
        // An outline too long for its floats to tell where a copy ends holds
        // more of them than any cap.
        let mut capped = copy <= 0.0;
        while !tried.contains(&n) && tried.len() < COUNTS_TRIED {
            tried.push(n);
            let at = lines(n);
            if self.spent(&at) {
                break;
            }
            let pair = self.solve(&at, None);
            let miss = pair.gap - self.wanted;
            let holds = self.holds(&at, &pair);
            if holds && best.is_none_or(|(held, _)| miss.abs() < held) {
                best = Some((miss.abs(), n));
            }
            // How many the two lines would hold at the gap wanted, by what
            // these leave: a copy is longer or shorter where the outline
            // runs steep, which the first count does not know.
            let left = pair.over + miss * at.steps as f32;
            let count = (n as f32 * 2.0 * room / (2.0 * room - left).max(copy)).round() as usize;
            n = if count.abs_diff(n) > 1 {
                count
            } else if miss > 0.0 && holds {
                n + 1
            } else {
                n - 1
            };
            if n == 0 || n > most {
                capped |= n > most && miss > near;
                break;
            }
        }
        best.map(|(_, n)| (lines(n), capped))
    }

    /// One copy round both halves, parted at a word, or as many of its
    /// words as they and `cap` glyphs hold; whether any is left out, and
    /// whether `cap` left it out. `None` where they hold no two parts of
    /// it.
    fn parted(&self, cap: usize) -> Option<(Lines, bool, bool)> {
        let words = &self.pattern.words;
        let ends = [words.len()];
        let mut breaks = self.pattern.breaks();
        let long: Vec<f32> = std::iter::once(0.0)
            .chain(words.iter().scan(0.0, |long, c| {
                *long += c.advance + if inks(c) || c.blank { self.least } else { 0.0 };
                Some(*long)
            }))
            .collect();
        // A word longer than a half may be parted anywhere.
        let half = 0.5 * self.lay.halves.length;
        let parts = self.pattern.parts.iter().copied();
        let torn: Vec<usize> = parts.filter(|&i| !words[i].blank).collect();
        self.lay.work.walked(words.len());
        let mut from = 0;
        for to in breaks.clone().into_iter().chain(ends) {
            if long[to] - long[from] > half {
                let [first, end] = [from + 1, to].map(|place| torn.partition_point(|&i| i < place));
                breaks.extend(&torn[first..end]);
            }
            from = to;
        }
        breaks.extend(ends);
        breaks.sort_unstable();
        // One that a half does not hold as it is laid is longer than one.
        self.held(&breaks, &long, cap)
            .or_else(|| self.held(&[&torn[..], &ends].concat(), &long, cap))
    }

    /// The words up to the last of `parts` they are held to, parted at
    /// another of them near their middle, `long` telling how far along
    /// each cluster of them begins; and what [`parted`](Self::parted) says
    /// of them.
    fn held(&self, parts: &[usize], long: &[f32], cap: usize) -> Option<(Lines, bool, bool)> {
        let words = &self.pattern.words;
        let lines = |to: usize| {
            self.lay.work.walked(words.len());
            let end = trimmed(&words[..to]).len();
            let middle = 0.5 * long[to];
            let at = parts
                .iter()
                .copied()
                .filter(|&at| at < end)
                .min_by(|&a, &b| (long[a] - middle).abs().total_cmp(&(long[b] - middle).abs()))?;
            let lines = [trimmed(&words[..at]), &words[at..end]];
            Some(Lines::new(&self.pattern, lines))
        };
        let around = 2 * glyphs_in(&self.pattern.between);
        let within = |part: usize| glyphs_in(&words[..parts[part]]) + around <= cap;
        let fits = |part: usize| {
            within(part)
                && lines(parts[part])
                    .is_some_and(|lines| !self.spent(&lines) && self.holds(&lines, &self.solve(&lines, None)))
        };
        let last = parts.len() - 1;
        if fits(last) {
            return Some((lines(parts[last])?, false, false));
        }
        // The first part alone is no two.
        let (mut held, mut over) = (0, last);
        while over - held > 1 {
            let mid = held + (over - held) / 2;
            if fits(mid) {
                held = mid;
            } else {
                over = mid;
            }
        }
        (held > 0)
            .then(|| lines(parts[held]).map(|lines| (lines, true, !within(over))))
            .flatten()
    }
}

/// `run`, which holds letters, repeated round `outline`, at most `cap`
/// glyphs, its work within a ring's budget: nothing, and truncated, where
/// the ring holds no two parts of it. `None` where no letter of it is
/// drawn, or the outline's halves cannot be measured ([`keeps_r27`]).
///
/// Cost: an inking of the run, the outline's one table, and
/// O(glyphs laid) a lay, [`COUNTS_TRIED`] counts of copies and
/// [`OFFSET_ROUNDS`] offsets of a gap's solve each at most.
#[allow(clippy::too_many_arguments)] // The placement's inputs, the cap and the trace.
pub(in crate::flow::place) fn place_letter_ring(
    run: &ShapedRun,
    outline: &Outline,
    spacing: f32,
    outward: bool,
    flow: &ResolvedText,
    fs: &mut FontSystemLease,
    cap: usize,
    trace: Option<&mut Trace>,
) -> Option<PlacedRun> {
    let read = leftward::read(run);
    let run = read.as_ref().unwrap_or(run);
    let (drawn, centers) = inked_with_bands(run, fs.fonts());
    let pattern = Pattern::of(&drawn)?;
    let level = letter_halves(outline, table_spacing(run, &FitMode::Repeat, flow));
    if lays_nothing(run, &level) {
        return Some(too_long_to_lay(trace, level[0].0.table_samples()));
    }
    let halves = Halves::new(outline, level);
    if keeps_r27(&halves) {
        return None;
    }
    let (glyphs, _) = scaled_by(run, halves.path(0), true, &FitMode::Repeat, spacing, cap);
    let work = Work::new(glyphs).round_an_outline();
    work.tabled([halves.path(0), halves.path(1)]);
    work.inked(run);
    let least = letters_of(&pattern.words).map_or(0.0, |(_, gap)| gap.max(0.0));
    let ring = LetterRing {
        lay: Layout {
            stacked: pattern.stacked(),
            ..Layout::new(&halves, outward, work, centers)
        },
        run: &drawn,
        pattern,
        least,
        wanted: least + spacing,
        stopped: Cell::new(false),
    };
    let one = ring.pattern.line(&ring.pattern.words);
    let lay = &ring.lay;
    let (bound, _) = lay.text_bound(&drawn, one.iter(), []);
    lay.offset_bound.set(bound);
    lay.offset
        .set(lay.estimate(&drawn, [(0, one.as_slice()), (1, one.as_slice())]));
    let (placed, loss, capped) = fs.unlocked(|| {
        let (lines, truncated, capped, one) = match ring.whole(cap) {
            Some((lines, capped)) => (lines, capped, capped, false),
            None => match ring.parted(cap) {
                Some((lines, truncated, capped)) => (lines, truncated, capped, true),
                None => return (PlacedRun::default(), None, false),
            },
        };
        let (_, laid) = solve_offset(
            lay.offset.get(),
            bound,
            halves.offset_tolerance(),
            OFFSET_ROUNDS,
            outward,
            |offset, before: Option<&Pair>| {
                lay.offset.set(offset);
                ring.solve(&lines, before.map(|pair| pair.gap))
            },
            |pair| {
                let reaches: Vec<Reach> = pair
                    .lines
                    .iter()
                    .flat_map(|l| l.reaches.iter().copied())
                    .collect();
                offset_from(&reaches, outward, None)
            },
            &|| ring.spent(&lines),
        );
        // One copy alone where the cap holds no more, and the ring would.
        let alone = one
            && cap < 2 * ring.pattern.glyphs()
            && laid.gap - ring.wanted > MOST_OPENED * ring.pattern.size;
        let (truncated, capped) = (truncated || alone, capped || alone);
        let loss = if capped || (one && truncated && ring.stopped.get()) {
            Some(RingLoss::Short)
        } else {
            ring.stopped.get().then_some(RingLoss::Uneven)
        };
        let [mut glyphs, second] = laid.lines.map(|line| line.glyphs);
        // The mark the two lines meet at is the first line's.
        let shared = |c: Option<&Cluster>| match ring.pattern.meeting {
            None => c.map_or(0, |c| c.glyphs.len()),
            Some(_) => 0,
        };
        let line = &lines.clusters[1];
        glyphs.extend_from_slice(&second[shared(line.first())..second.len() - shared(line.last())]);
        if ring.pattern.leftward {
            leftward::mirror(&mut glyphs, &drawn, leftward::twice_middle(outline));
            leftward::drawn(&drawn, None, &mut glyphs);
        }
        let placed = PlacedRun {
            glyphs,
            truncated,
            pushed: 0.0,
            beads: Vec2::ZERO,
        };
        (placed, loss, capped)
    });
    let (placed, loss) = if placed.glyphs.is_empty() {
        // Cut by its bounds, or because the ring has no room for it.
        let bound = cap < ring.pattern.glyphs() || ring.stopped.get();
        let placed = PlacedRun {
            truncated: true,
            ..placed
        };
        (placed, bound.then_some(RingLoss::Short))
    } else {
        (placed, loss)
    };
    let how = Told {
        #[cfg(any(test, fuzzing))]
        closed: true,
        #[cfg(test)]
        bounds: (ring.pattern.glyphs(), cap),
        loss,
        capped,
    };
    told(&lay.work, how, &placed, trace);
    Some(placed)
}

/// How far from an end of its path a line of repeated letters keeps them:
/// a space and a letter's gap, which grows with how steep the line runs
/// there ([`Band::air`]); how much room the line takes across itself there
/// ([`across`](Self::across)); and which way its letters are read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct EndAir {
    space: f32,
    wanted: f32,
    stacked: f32,
    /// The width of its widest letter, its letters' size, and whether they
    /// are written right to left; and then, whether a word of the other
    /// direction is among them.
    wide: f32,
    size: f32,
    leftward: bool,
    pub(crate) nested: bool,
    /// How far its tallest and its lowest letter reach from the path, the
    /// further of the two.
    tall: f32,
    /// The furthest a line runs before it has set a whole word
    /// ([`Pattern::word`]).
    pub(crate) word: Vec2,
}

impl EndAir {
    fn of(pattern: &Pattern, wanted: f32) -> EndAir {
        EndAir {
            space: pattern.space(),
            wanted,
            stacked: pattern.stacked(),
            wide: pattern.ink().x,
            size: pattern.size,
            leftward: pattern.leftward,
            nested: false,
            tall: 0.0,
            word: Vec2::ZERO,
        }
    }

    /// What a line of `run`, laid with `spacing`, keeps; `None` where no
    /// letter of it is drawn. An inking of the run.
    pub(crate) fn of_line(run: &ShapedRun, spacing: f32, fs: &mut FontSystem) -> Option<EndAir> {
        let (drawn, centers) = inked_with_bands(run, fs);
        let pattern = Pattern::of(&drawn)?;
        let wanted = pattern.wanted(open_spacing(spacing));
        let band = Band {
            offset: 0.0,
            centers: centers.into(),
            stacked: pattern.stacked(),
        };
        let reach = |glyph: &GlyphMetrics| {
            let ink = glyph.ink?;
            let path = band.anchor(glyph, ink);
            Some((path - ink.min.y).max(ink.max.y - path))
        };
        Some(EndAir {
            // `run` is listed as it is drawn, whichever way it is read.
            leftward: leftward::is_leftward(run),
            nested: leftward::is_nested(run),
            tall: drawn.glyphs.iter().filter_map(reach).fold(0.0, f32::max),
            word: pattern.word(wanted),
            ..EndAir::of(&pattern, wanted)
        })
    }

    /// How far apart this line and one beside it lie where they run along
    /// `way`, center to center, for no letter of the one to come nearer a
    /// letter of the other than its own end air: its letters stand
    /// upright, so a level line takes their height, twice what the tallest
    /// or the lowest reaches from the path, whichever is more, for the line
    /// beside it may hold a letter that reaches as far the other way; and
    /// one that climbs or falls takes their width. O(1).
    pub(crate) fn across(&self, way: Vec2) -> f32 {
        let way = way.abs();
        2.0 * self.tall * way.x + self.wide * way.y + self.space + self.wanted
    }

    /// How tall its letters stand, from the lowest to the tallest, as far
    /// from the path to either side as the further of the two. O(1).
    pub(crate) fn tall(&self) -> f32 {
        2.0 * self.tall
    }

    /// The box round its largest letter, middled on the path. O(1).
    pub(crate) fn ink(&self) -> Vec2 {
        Vec2::new(self.wide, self.tall())
    }

    /// At an end where the line runs along `way`.
    pub(crate) fn at(&self, way: Vec2) -> f32 {
        self.space + self.wanted + stacked_air(self.stacked, way, self.wanted)
    }

    /// How its letters are read along `path` as one thread ([`thread`]).
    /// O(its curves).
    pub(crate) fn thread(&self, path: &[Curve]) -> Reading {
        const STEPS: usize = 16;
        let on = if self.leftward { -Vec2::X } else { Vec2::X } + Vec2::Y;
        let step = |curve: &Curve, i: usize| {
            let at = |i: usize| curve.point(i as f32 / STEPS as f32);
            on * (at(i + 1) - at(i))
        };
        let steps: Vec<Vec2> = path
            .iter()
            .flat_map(|curve| (0..STEPS).map(move |i| step(curve, i)))
            .collect();
        thread(&steps, self.wide + self.wanted, self.size)
    }

    /// Whether the letters along `trail`, a piece of a line too short to be
    /// read in more than one stretch, that starts at one of its ends, are
    /// read back along it: as those of the line are, which is read as
    /// `whole` from that end on. Where it goes level it is read as a stretch
    /// of its own; where it climbs or falls, along with its line
    /// ([`LetterLine::stretches`]). O(its curves).
    pub(crate) fn reads_back(&self, trail: &[Curve], whole: Reading) -> bool {
        let own = self.thread(trail);
        if whole.lies && !own.lies {
            whole.back
        } else {
            own.back
        }
    }
}

/// `run`, which holds letters, repeated along an open path, at most `cap`
/// glyphs, its work within a placement's budget: one thread, read from its
/// left end to its right end, parted where the path runs back with room
/// for its longest word ([`LetterLine::stretches`]). Each part holds whole
/// copies, or else whole words, at the font's own gap and `spacing`, and
/// the next goes on with the word after; a word that would lie over one
/// before it is left out ([`LetterLine::apart`]). `None` where no letter of
/// it is drawn.
///
/// Cost: an inking of the run, the path's tables, a lay or two of the
/// longest words for each stretch that may turn, and O(glyphs laid) a lay:
/// one to find how many a stretch holds, and a gap's solve or two.
///
/// It lays nothing where it is `clear`: along an opening for a line that
/// crosses it, nor where it passes a label. The text goes on after them with
/// the word that comes next. The words before and after a label stand as
/// near to it, about a letter's height ([`LetterLine::passes`]), and one that
/// is free to move stands where its line's text reaches both ends: the line
/// is laid at most [`SEATS`] times, each time with the label moved by what
/// the lay before left over. One in an eye too short for a word on each side
/// of its middle stands at the end of it that leaves room for the most text:
/// up to three lays more.
#[allow(clippy::too_many_arguments)] // The placement's inputs, the cap and the trace.
pub(in crate::flow::place) fn place_letter_line(
    run: &ShapedRun,
    curves: &[Curve],
    clear: Clearings<'_>,
    spacing: f32,
    flow: &ResolvedText,
    fs: &mut FontSystemLease,
    cap: usize,
    trace: Option<&mut Trace>,
) -> Option<PlacedRun> {
    let read = leftward::read(run);
    let run = read.as_ref().unwrap_or(run);
    let (drawn, centers) = inked_with_bands(run, fs.fonts());
    let pattern = Pattern::of(&drawn)?;
    let turned = pattern.leftward.then(|| leftward::turned(curves));
    let curves = turned.as_deref().unwrap_or(curves);
    let ahead = ArcPath::open(curves, table_spacing(run, &FitMode::Repeat, flow));
    if ahead.too_long() {
        return Some(too_long_to_lay(trace, ahead.table_samples()));
    }
    let (glyphs, _) = scaled_by(run, &ahead, false, &FitMode::Repeat, spacing, cap);
    let work = Work::new(glyphs);
    work.tabled([&ahead]);
    work.inked(run);
    let back = ahead.reversed();
    let wanted = pattern.wanted(spacing);
    let length = ahead.length();
    let crossed = clear.openings.iter().map(|o| Opening {
        range: ahead.begins(curves, o.start)..ahead.begins(curves, o.end),
        labels: [false; 2],
    });
    let crossed: Vec<Opening> = crossed.collect();
    // As the text's mirror image is laid, where it runs leftward.
    let leftward = pattern.leftward;
    let mirrored = |at: Vec2| {
        if leftward {
            Vec2::new(-at.x, at.y)
        } else {
            at
        }
    };
    let labels: Vec<Rect> = (clear.labels.iter())
        .map(|label| Rect::new(mirrored(label.center()) - 0.5 * label.size, label.size))
        .collect();
    // How far along the path the label that is free to move stands.
    let mut seat = clear.free.map(|(on, _)| ahead.nearest(mirrored(on)));
    // The box of its letters, `s` along: turned with the path where it
    // stands beside it.
    let moved = |s: f32| {
        let ((on, beside), label) = (clear.free?, labels.first()?);
        let (from, to) = (ahead.at(ahead.nearest(mirrored(on))), ahead.at(s));
        let turn = Vec2::new(from.1.dot(to.1), from.1.perp_dot(to.1));
        let beside = mirrored(beside);
        let by = to.0 - from.0 + turn.rotate(beside) - beside;
        Some(Rect::new(label.origin + by, label.size))
    };
    let line = LetterLine {
        run: &drawn,
        copy: pattern.copy(),
        space: pattern.space(),
        words: pattern.measures(),
        ink: pattern.ink(),
        band: Band {
            offset: 0.0,
            centers: centers.into(),
            stacked: pattern.stacked(),
        },
        pattern,
        wanted,
        work,
        cut: Cell::new(false),
        loss: Cell::new(None),
        capped: Cell::new(false),
    };
    let glyphs = fs.unlocked(|| {
        let turned = |stretch: &Stretch| {
            let Stretch {
                range, turns, labels, ..
            } = stretch.clone();
            if !stretch.backward {
                return (&ahead, stretch.clone());
            }
            let there = Stretch {
                range: length - range.end..length - range.start,
                turns: [turns[1], turns[0]],
                labels: [labels[1], labels[0]],
                ..stretch.clone()
            };
            (&back, there)
        };
        let spare = |stretch: &Stretch| {
            let (path, stretch) = turned(stretch);
            line.spare(&line_walk(path, &drawn, false), &stretch, cap)
        };
        let walk = line_walk(&ahead, &drawn, false);
        let stretches = line.stretches(&walk, run.line_height, spare);
        // The line, a label that is free to move `seat` along it; how far on
        // from there the label stands in the middle of its opening, the
        // words on both sides opened alike; and the middle of each part, and
        // how many glyphs it holds.
        let lay = |seat: Option<f32>, labels: &[Rect]| {
            line.cut.set(false);
            line.loss.set(None);
            line.capped.set(false);
            let (mut placed, mut words, mut next) = (Vec::new(), Vec::new(), 0);
            let (free, given) = match seat.and_then(moved) {
                Some(label) => (Some(label), &labels[1..]),
                None => (None, labels),
            };
            let labels = free
                .iter()
                .chain(given)
                .flat_map(|label| line.passes(&walk, *label));
            let openings = Opening::merged(crossed.iter().cloned().chain(labels).collect());
            let (mut on, mut held) = (None, Vec::new());
            for stretch in &stretches {
                let mut spare = Vec::new();
                for part in stretch.parted(&openings) {
                    let middle = 0.5 * (part.range.start + part.range.end);
                    let (path, part) = turned(&part);
                    let walk = line_walk(path, &drawn, false);
                    let laid;
                    (laid, next) = line.stretch(&walk, &part, next, cap - placed.len());
                    words.extend(line.words_in(&laid.glyphs, placed.len()));
                    held.push((middle, laid.glyphs.len()));
                    placed.extend(laid.glyphs);
                    spare.push(laid.spare);
                }
                if let ([Some(before), Some(after)], [_]) = (&spare[..], &openings[..]) {
                    let on_from = Spare::evened(*before, *after);
                    on = Some(if stretch.backward { -on_from } else { on_from });
                }
            }
            (placed, words, on, held)
        };
        if clear.in_eye {
            // By its own label alone: where the others stand may hang on
            // where it does.
            let own = &labels[..labels.len().min(1)];
            let to_an_end = |s: f32| {
                let from = crossed.iter().map(|o| o.range.end).filter(|&end| end <= s);
                let to = crossed.iter().map(|o| o.range.start).filter(|&start| start >= s);
                let eye = from.fold(0.0, f32::max)..to.fold(length, f32::min);
                let mut open = line.passes(&walk, moved(s)?).into_iter();
                let Opening { range: open, .. } = open.find(|o| o.range.contains(&s))?;
                let holds = |range: Range<f32>| {
                    let part = Stretch {
                        range,
                        backward: false,
                        turns: [Some(0.0); 2],
                        labels: [false; 2],
                        parted: true,
                    };
                    spare(&part).is_some()
                };
                if holds(eye.start..open.start) || holds(open.end..eye.end) {
                    return None;
                }
                let beside = |s: f32| -> usize {
                    let held = lay(Some(s), own).3.into_iter();
                    held.filter(|(at, _)| eye.contains(at))
                        .map(|(_, count)| count)
                        .sum()
                };
                let before = line.work.spent.get();
                if beside(s) > 0 || !line.work.affords(3 * (line.work.spent.get() - before)) {
                    return None;
                }
                let ends = [s + eye.start - open.start, s + eye.end - open.end];
                let best = ends.map(|s| (beside(s), s)).into_iter().max_by_key(|end| end.0)?;
                (best.0 > 0).then_some(best.1)
            };
            seat = seat.and_then(to_an_end);
        }
        let mut laid = lay(seat, &labels);
        let cost = line.work.spent.get();
        for _ in 1..SEATS {
            let (Some(s), Some(on)) = (seat.filter(|_| !clear.in_eye), laid.2) else {
                break;
            };
            if on.abs() < SEATED || !line.work.affords(cost) {
                break;
            }
            seat = Some((s + on).clamp(0.0, length));
            laid = lay(seat, &labels);
        }
        let (mut placed, words, ..) = laid;
        if line.pattern.leftward {
            leftward::mirror(&mut placed, &drawn, 0.0);
        }
        let mut placed = line.apart(placed, &words);
        leftward::drawn(&drawn, None, &mut placed);
        placed
    });
    let placed = PlacedRun {
        truncated: glyphs.is_empty() || line.cut.get() || line.loss.get() == Some(RingLoss::Short),
        glyphs,
        pushed: 0.0,
        beads: Vec2::ZERO,
    };
    let how = Told {
        #[cfg(any(test, fuzzing))]
        closed: false,
        #[cfg(test)]
        bounds: (line.pattern.glyphs(), cap),
        loss: line.loss.get(),
        capped: line.capped.get(),
    };
    let mut trace = trace;
    if let Some(trace) = trace.as_deref_mut() {
        trace.seat = seat.map(|s| mirrored(ahead.at(s).0));
    }
    told(&line.work, how, &placed, trace);
    Some(placed)
}

/// How often a line is laid at most for a label that is free to move to
/// come to stand in the middle of its opening, and how near to it is there.
const SEATS: usize = 4;
const SEATED: f32 = 0.5;

/// What a part of a line has left over at the gap wanted, less than none
/// where its first word does not go into it, and how many gaps it has.
#[derive(Clone, Copy)]
struct Spare {
    short: f32,
    gaps: f32,
}

impl Spare {
    /// How far on what lies between two parts moves for the gaps of both to
    /// open alike; nowhere where the two together have no room for theirs.
    fn evened(before: Spare, after: Spare) -> f32 {
        let (short, gaps) = (before.short + after.short, before.gaps + after.gaps);
        if short >= 0.0 && gaps > 0.0 {
            short * before.gaps / gaps - before.short
        } else {
            0.0
        }
    }
}

/// What [`LetterLine::stretch`] laid, and for a part of a line that opens
/// on its way what it has left over.
#[derive(Default)]
struct LaidStretch {
    glyphs: Vec<PlacedGlyph>,
    spare: Option<Spare>,
}

/// How far `path` moves in each of the equal steps a line of letters is
/// read by, a quarter of a line height each or, on a long path, more.
///
/// Cost: at most 513 path lookups; one `Vec`.
fn steps_along(path: &ArcPath, line_height: f32) -> Vec<Vec2> {
    let length = path.length();
    let count = ((4.0 * length / line_height).ceil() as usize).clamp(1, 512);
    let at = |i: usize| path.at(i as f32 * length / count as f32).0;
    let mut from = at(0);
    (1..=count)
        .map(|i| {
            let to = at(i);
            to - std::mem::replace(&mut from, to)
        })
        .collect()
}

/// A run of a line's steps that goes one way along its axis, but for what
/// is too short to be read the other way, from its first step that moves
/// on to its last. Empty where the line begins or ends with a climb.
struct Course {
    steps: Range<usize>,
    backward: bool,
    /// How far it goes.
    long: f32,
    /// Whether it has room for the longest word, once that is known.
    holds: Option<bool>,
}

/// The courses of steps that move `on` along an axis, each at least `least`
/// long. Each goes the other way than the one before it.
///
/// Cost: O(steps).
fn courses(on: &[f32], least: f32) -> Vec<Course> {
    // How far back and how far on the steps have come, and after how many:
    // where a course on begins, and where one back does.
    let (mut low, mut high) = ((0.0, 0), (0.0, 0));
    let mut total = 0.0;
    let mut courses: Vec<Course> = Vec::new();
    for (i, step) in on.iter().enumerate() {
        total += step;
        let here = (total, i + 1);
        if total < low.0 {
            low = here;
        }
        if total > high.0 {
            high = here;
        }
        let was = courses.last().map(|course| course.backward);
        let course = |backward: bool, steps: Range<usize>| Course {
            steps,
            backward,
            long: 0.0,
            holds: None,
        };
        if was != Some(false) && total - low.0 >= least {
            high = here;
            courses.push(course(false, low.1..high.1));
        } else if was != Some(true) && high.0 - total >= least {
            low = here;
            courses.push(course(true, high.1..low.1));
        }
        if let Some(course) = courses.last_mut() {
            course.steps.end = if course.backward { low.1 } else { high.1 };
            course.long = high.0 - low.0;
        }
    }
    for Course { steps, .. } in &mut courses {
        steps.start += on[steps.clone()].iter().take_while(|&&step| step == 0.0).count();
    }
    courses
}

/// Where a line lays nothing: for a line that crosses it, or for a label.
#[derive(Clone)]
struct Opening {
    range: Range<f32>,
    /// Whether a label is what ends the text before it, and what the text
    /// after it begins from.
    labels: [bool; 2],
}

impl Opening {
    /// `openings` in their order along the line, those that meet as one.
    fn merged(mut openings: Vec<Opening>) -> Vec<Opening> {
        openings.sort_by(|a, b| a.range.start.total_cmp(&b.range.start));
        let mut merged: Vec<Opening> = Vec::with_capacity(openings.len());
        for open in openings {
            match merged.last_mut() {
                Some(last) if open.range.start <= last.range.end => {
                    if open.range.end > last.range.end {
                        (last.range.end, last.labels[1]) = (open.range.end, open.labels[1]);
                    }
                }
                _ => merged.push(open),
            }
        }
        merged
    }
}

/// A stretch of a line that is read one way.
#[derive(Clone)]
struct Stretch {
    range: Range<f32>,
    /// Whether it is read back along the path.
    backward: bool,
    /// Where the line turns to be read the other way at its start and at
    /// its end, and goes on there: how far from the turn its letters keep
    /// ([`LetterLine::clear`]).
    turns: [Option<f32>; 2],
    /// Whether it starts and ends at a label, which its words stand close
    /// to: what it has left over is air at its other end.
    labels: [bool; 2],
    /// Whether it is a part of a line that opens on its way (#443): it
    /// holds whole words, in their order, or nothing.
    parted: bool,
}

impl Stretch {
    /// What of it lies between `openings`, in the order it is read: itself,
    /// where none of them is on it. O(`openings`).
    fn parted(&self, openings: &[Opening]) -> Vec<Stretch> {
        let mut parts = vec![self.clone()];
        for Opening { range: open, labels } in openings {
            let Some(last) = parts.last_mut() else { break };
            if open.end <= last.range.start || open.start >= last.range.end {
                continue;
            }
            let mut after = last.clone();
            (last.range.end, last.turns[1], last.labels[1]) = (open.start, Some(0.0), labels[0]);
            (after.range.start, after.turns[0], after.labels[0]) = (open.end, Some(0.0), labels[1]);
            (last.parted, after.parted) = (true, true);
            parts.push(after);
        }
        parts.retain(|part| part.range.start < part.range.end);
        if self.backward {
            parts.reverse();
        }
        parts
    }
}

/// A pattern repeated along an open path.
struct LetterLine<'a> {
    run: &'a ShapedRun,
    pattern: Pattern,
    /// The pattern's [`Pattern::copy`].
    copy: Vec<Cluster>,
    /// Its [`Pattern::space`], its [`Pattern::measures`], and its
    /// [`Pattern::ink`].
    space: f32,
    words: [[Range<usize>; 2]; 2],
    ink: Vec2,
    band: Band,
    /// The gap wanted: the font's own and the line's `spacing`.
    wanted: f32,
    work: Work,
    /// Whether a stretch holds no whole word.
    cut: Cell<bool>,
    /// How the line's budget or its cap left it, and whether its cap did.
    loss: Cell<Option<RingLoss>>,
    capped: Cell<bool>,
}

/// How far apart, a point of its letters' size, the ends of a line lie one
/// above the other at most: such a line is read from its upper end.
const PLUMB: f32 = 0.05;

/// How far `step` goes on where it is level, and nowhere where it climbs or
/// falls.
fn level(step: &Vec2) -> f32 {
    if step.x.abs() > step.y.abs() {
        step.x
    } else {
        0.0
    }
}

/// How a line is read as one thread ([`thread`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Reading {
    /// Whether by its level runs, being somewhere level for two letters, or
    /// by its height.
    lies: bool,
    /// Whether back along its path, which is where it goes from right to
    /// left, or read by its height from bottom to top.
    back: bool,
}

impl Reading {
    /// It, of the same line walked from its other end.
    pub(crate) fn turned(self) -> Reading {
        let back = !self.back;
        Reading { back, ..self }
    }
}

/// How a line that goes `steps`, each letter of which takes `letter` at
/// most, is read as one thread. `size` is its letters'. O(steps).
fn thread(steps: &[Vec2], letter: f32, size: f32) -> Reading {
    let ends: Vec2 = steps.iter().sum();
    let runs = steps
        .iter()
        .map(level)
        .fold((0.0, Vec2::ZERO), |(at, reach), on| {
            let at: f32 = at + on;
            (at, Vec2::new(reach.x.min(at), reach.y.max(at)))
        });
    let lies = runs.1.y - runs.1.x >= 2.0 * letter;
    let (along, across) = if lies { (ends.x, ends.y) } else { (ends.y, ends.x) };
    // Ends one above the other: from the upper to the lower.
    let plumb = along.abs() < PLUMB * size;
    let back = if plumb { across < 0.0 } else { along < 0.0 };
    Reading { lies, back }
}

/// How many distances from a turn [`LetterLine::clear`] tries, and how far
/// apart they lie, as a share of the size.
const CLEARANCES: usize = 16;
const CLEARANCE_STEP: f32 = 0.125;

/// How far one ink of a line may reach over another before its word is
/// left out ([`LetterLine::apart`]), as a share of the size: what two that
/// stand by one another in a bend may touch.
const TOUCHING: f32 = 0.02;

/// How often a part of a line is laid again for its words to end where it
/// does ([`LetterLine::ended`]).
const ENDING_TRIES: usize = 8;

/// The most clusters of a stretch that end with a whole copy, with a whole
/// word and with any, and how far short of its end each ends.
#[derive(Default)]
struct Held {
    copy: Option<(usize, f32)>,
    word: Option<(usize, f32)>,
    any: Option<(usize, f32)>,
    /// The glyphs laid, to the end of the last whole copy, word or
    /// cluster, where the line's cap or its budget ends them.
    cut: Option<Vec<PlacedGlyph>>,
}

impl LetterLine<'_> {
    /// Whether the line's budget is spent but for what laying `clusters`
    /// to the end may take ([`LINES_HELD`]), as many as a [`track`] of
    /// them lays ([`track_lays`]).
    fn spent(&self, clusters: usize) -> bool {
        !self
            .work
            .affords(LINES_HELD.saturating_mul(track_steps(clusters)))
    }

    fn lost(&self, loss: RingLoss) {
        self.loss.set(self.loss.get().max(Some(loss)));
    }

    /// `clusters` from `part`'s start on, their steps counted.
    fn track(&self, walk: &PathWalk<'_>, clusters: &[Cluster], part: (f32, f32), gap: f32) -> Tracked {
        let reads = walk.path.reads();
        let laid = track(walk, &self.run.glyphs, clusters, part, gap, self.band.clone());
        let lays = track_lays(clusters);
        self.work.take(lays + TRACK_CALL_STEPS);
        self.work
            .track_read((walk.path.reads() - reads).saturating_sub(lays));
        laid
    }

    /// The stretches the line along `path` is read in, in the order they are
    /// read, from its [`steps_along`]: one, its loss told, once the budget
    /// is spent.
    ///
    /// The line is one thread, read from its left end to its right end, its
    /// climbs and falls with it. Only a stretch that goes leftward with
    /// room for the pattern's longest word is read its own way, and a climb
    /// or a fall between two that read opposite ways goes with the one that
    /// reads it downward. A line nowhere level for two letters is read from
    /// its top to its bottom by the same rule.
    ///
    /// `spare` is [`Self::spare`] of a stretch of `walk`. The room is that
    /// of the level run and a letter round the bend at either end, so that
    /// the height of a climb beside it has no say.
    ///
    /// Cost: O(steps) and at most three `spare`s for each course that may
    /// turn, two more where it does, and [`Self::clear`] a turn.
    fn stretches(
        &self,
        walk: &PathWalk<'_>,
        line_height: f32,
        spare: impl Fn(&Stretch) -> Option<f32>,
    ) -> Vec<Stretch> {
        let path = walk.path;
        let length = path.length();
        let spent = |backward: bool| {
            self.spent(0).then(|| {
                self.lost(RingLoss::Short);
                vec![Stretch {
                    range: 0.0..length,
                    backward,
                    turns: [None; 2],
                    labels: [false; 2],
                    parted: false,
                }]
            })
        };
        if let Some(whole) = spent(false) {
            return whole;
        }
        let steps = steps_along(path, line_height);
        self.work.walked(steps.len());
        let Reading { lies, back: thread } = thread(&steps, self.ink.x + self.wanted, self.pattern.size);
        // Any step rightward goes with the thread; one leftward goes against
        // it only where it is level, for a climb or a fall goes along.
        let on = |step: &Vec2| {
            if (step.x < 0.0) == thread {
                step.x
            } else {
                level(step)
            }
        };
        // How far each step goes along the axis the line is read by, and
        // how far down, or for one read downward, how far right.
        let (on, off): (Vec<f32>, Vec<f32>) = if lies {
            steps.iter().map(|step| (on(step), step.y)).unzip()
        } else {
            steps.iter().map(|step| (step.y, step.x)).unzip()
        };
        let mut courses = courses(&on, self.least(if lies { Vec2::X } else { Vec2::Y }));
        let bend = self.ink.y + self.wanted;
        let at = |step: usize| length * step as f32 / steps.len() as f32;
        // Whether the line may begin and end with the thread itself, before
        // and after the stretches that turn.
        let mut led = [true; 2];
        loop {
            if let Some(whole) = spent(thread) {
                return whole;
            }
            self.work.walked(2 * steps.len());
            for (end, step) in [0, steps.len()].into_iter().enumerate() {
                let there = if end == 0 { courses.first() } else { courses.last() };
                if there.is_none_or(|course| led[end] && course.backward != thread) {
                    let course = Course {
                        steps: step..step,
                        backward: thread,
                        long: 0.0,
                        holds: None,
                    };
                    courses.insert(if end == 0 { 0 } else { courses.len() }, course);
                }
            }
            // Where each begins: what lies between two is read by the one
            // that reads most of it downward.
            let mut starts = vec![0];
            for pair in courses.windows(2) {
                let sign = if pair[0].backward { -1.0 } else { 1.0 };
                let (mut start, mut most, mut down) = (pair[0].steps.end, 0.0, 0.0);
                let between = pair[0].steps.end..pair[1].steps.start;
                for (step, off) in between.clone().zip(&off[between]) {
                    down += sign * off;
                    if down > most {
                        (start, most) = (step + 1, down);
                    }
                }
                starts.push(start);
            }
            let ends = starts.iter().skip(1).copied().chain([steps.len()]);
            let mut stretches: Vec<Stretch> = starts
                .iter()
                .zip(ends)
                .zip(&courses)
                .map(|((&start, end), course)| Stretch {
                    range: at(start)..at(end),
                    backward: course.backward,
                    turns: [(start > 0).then_some(0.0), (end < steps.len()).then_some(0.0)],
                    labels: [false; 2],
                    parted: false,
                })
                .collect();
            if stretches.len() == 1 {
                return stretches;
            }
            for (course, stretch) in courses.iter_mut().zip(&stretches) {
                let holds = || {
                    let mut stretch = stretch.clone();
                    if course.long > 0.0 {
                        let Range { start, end } = &mut stretch.range;
                        *start = start.max(at(course.steps.start) - bend);
                        *end = end.min(at(course.steps.end) + bend);
                    }
                    spare(&stretch).is_some()
                };
                course.holds = Some(course.holds.unwrap_or_else(holds));
            }
            let short = (0..courses.len())
                .filter(|&k| courses[k].holds == Some(false))
                .min_by(|&a, &b| courses[a].long.total_cmp(&courses[b].long));
            let part = || self.part(walk, &mut stretches, &spare).err();
            let Some(k) = short.or_else(part) else {
                if thread {
                    stretches.reverse();
                }
                return stretches;
            };
            // It goes along with those beside it, which go on as one.
            let short = courses.remove(k);
            if short.long == 0.0 {
                led[usize::from(k > 0)] = false;
            }
            if k > 0 && k < courses.len() {
                let next = courses.remove(k);
                courses[k - 1].steps.end = next.steps.end;
                courses[k - 1].long = courses[k - 1].long.max(next.long);
            }
            for course in courses.iter_mut().take(k + 1).skip(k.saturating_sub(2)) {
                course.holds = None;
            }
        }
    }

    /// Sets how far from each turn between two of `stretches` the letters
    /// keep: each the same, until one has no more to `spare`. The first
    /// that has too little for the space that parts them, otherwise.
    fn part(
        &self,
        walk: &PathWalk<'_>,
        stretches: &mut [Stretch],
        spare: impl Fn(&Stretch) -> Option<f32>,
    ) -> Result<(), usize> {
        let mut spares = Vec::with_capacity(stretches.len());
        for (k, stretch) in stretches.iter().enumerate() {
            spares.push(spare(stretch).ok_or(k)?.max(0.0));
        }
        for k in 1..stretches.len() {
            // What a stretch may give where it begins it may owe again
            // where it ends.
            let after = if k + 1 < stretches.len() { 0.5 } else { 1.0 };
            let most = [spares[k - 1], after * spares[k]];
            let shorter = if most[0] < most[1] { k - 1 } else { k };
            let kept = self.clear(walk, stretches[k].range.start, most).ok_or(shorter)?;
            stretches[k - 1].turns[1] = Some(kept[0]);
            stretches[k].turns[0] = Some(kept[1]);
            spares[k] -= kept[1];
        }
        Ok(())
    }

    /// How much more room `stretch` has than the pattern's longest word
    /// takes. `None` where it has less.
    fn spare(&self, walk: &PathWalk<'_>, stretch: &Stretch, cap: usize) -> Option<f32> {
        self.words[1].iter().try_fold(f32::INFINITY, |least, word| {
            Some(least.min(self.short(walk, stretch, word, cap)?))
        })
    }

    /// How far along `way`, an axis, a stretch goes that holds the
    /// pattern's longest word, at least: a letter, or the word but for a
    /// letter round the bend at either end.
    fn least(&self, way: Vec2) -> f32 {
        let gap = self.wanted + self.band.air(way, self.wanted);
        let letter = self.ink.dot(way);
        let long = |word: &Range<usize>| -> f32 {
            let inks = self.copy[word.clone()].iter().filter_map(|c| c.ink);
            inks.map(|ink| (ink.max - ink.min).dot(way) + gap).sum()
        };
        let long = self.words[1].iter().map(long).fold(0.0, f32::max);
        (long - 2.0 * (letter + gap)).max(letter)
    }

    /// The first cluster of the pattern's shortest word, where `stretch`
    /// has room for it.
    fn fitting(&self, walk: &PathWalk<'_>, stretch: &Stretch, cap: usize) -> Option<usize> {
        let mut short = self.words[0].iter();
        let fitting = short.find(|word| self.short(walk, stretch, word, cap).is_some());
        fitting.map(|word| word.start)
    }

    /// How far `word` at the gap wanted ends before `stretch`'s room does.
    /// `None` where it does not fit.
    fn short(&self, walk: &PathWalk<'_>, stretch: &Stretch, word: &Range<usize>, cap: usize) -> Option<f32> {
        let room = self.room(walk, stretch, word.start)?;
        let held = self.held(walk, (word.start, word.len()), room, cap);
        held.word.filter(|_| held.cut.is_none()).map(|(_, short)| short)
    }

    /// Where on `stretch` the middle of the ink that begins a word stands,
    /// from the pattern's cluster `next` on, and where the last ink ends:
    /// past what is left free at either end ([`air`](Self::air),
    /// [`clear`](Self::clear)). `None` where nothing there is inked.
    fn room(&self, walk: &PathWalk<'_>, stretch: &Stretch, next: usize) -> Option<(f32, f32)> {
        let Range { start, end } = stretch.range;
        let (from, to) = (
            start + stretch.turns[0].unwrap_or_else(|| self.air(walk, start)),
            end - stretch.turns[1].unwrap_or_else(|| self.air(walk, end)),
        );
        let first = next + self.copy[next..].iter().position(inks)?;
        let first = self.track(walk, &self.copy[next..=first], (from, to), self.wanted);
        let (a, _) = first.ends?;
        Some((from + along(walk, a.1 - a.0, from), to))
    }

    /// How far from an end at `s` where the line does not turn the letters
    /// keep: a space and a letter's gap.
    fn air(&self, walk: &PathWalk<'_>, s: f32) -> f32 {
        EndAir::of(&self.pattern, self.wanted).at(walk.path.at(s).1)
    }

    /// Where a line passes `label`, the box of a label's letters: from
    /// where its words keep a letter's height of air to it until they do
    /// again, wherever one of its letters would touch it.
    ///
    /// Cost: at most [`PASS_STEPS`] path lookups and a few more for each
    /// passage: far from the label, a step is as long as the way to it.
    fn passes(&self, walk: &PathWalk<'_>, label: Rect) -> Vec<Opening> {
        let (path, size) = (walk.path, self.pattern.size);
        let air = LABEL_AIR * size;
        let half = 0.5 * (label.size + self.ink);
        let from = |s: f32| {
            self.work.track_read(1);
            ((path.at(s).0 - label.center()).abs() - half).max_element()
        };
        let length = path.length();
        let least = (0.125 * size).max(2.0 * length / PASS_STEPS as f32);
        // Where between `clear` and `within` the air begins.
        let edge = |(mut clear, mut within): (f32, f32)| {
            for _ in 0..12 {
                let middle = 0.5 * (clear + within);
                *(if from(middle) >= air {
                    &mut clear
                } else {
                    &mut within
                }) = middle;
            }
            clear
        };
        let mut passes = Vec::new();
        // Where the passage begins, and whether a letter meets the label.
        let mut within: Option<(f32, bool)> = None;
        let mut s = 0.0;
        for _ in 0..PASS_STEPS {
            let off = from(s);
            // Past a step it is nearer than `least`, and may be clear again.
            let step = if off >= air { (off - air).max(least) } else { least };
            let there = (s + step).min(length);
            match &mut within {
                None if off < air => within = Some((s, off < 0.0)),
                Some((_, meets)) => *meets |= off < 0.0,
                None => {}
            }
            let clear = from(there) >= air;
            if within.is_none() && !clear {
                within = Some((edge((s, there)), false));
            } else if let Some((start, meets)) = within.filter(|_| clear) {
                let end = edge((there, s));
                let ink = |s: f32| along(walk, self.ink, s);
                if meets {
                    passes.push((start + ink(start))..(end - ink(end)));
                }
                within = None;
            }
            s = there;
            if s >= length {
                break;
            }
        }
        if let Some((start, true)) = within {
            passes.push((start + along(walk, self.ink, start))..length);
        }
        let open = |range| Opening {
            range,
            labels: [true; 2],
        };
        passes.into_iter().map(open).collect()
    }

    /// The gap wanted between two letters at `s`.
    fn gap(&self, walk: &PathWalk<'_>, s: f32) -> f32 {
        self.wanted + self.band.air(walk.path.at(s).1, self.wanted)
    }

    /// How far from the turn at `s` the inks before it and after it keep,
    /// at most as far as `most` of each, for the two to stand a space
    /// apart, beside one another or one above the other: each the same,
    /// but that the short arm of a hook keeps the room its word needs, and
    /// the long one makes up for it. Where its arms are nowhere near the
    /// turn so far apart, the least that clears one ink of the other; where
    /// that is nowhere either, as far as a space takes along the line, and
    /// [`apart`](Self::apart) leaves out what lies over another. `None`
    /// where the two have less than that space.
    ///
    /// Cost: at most twice [`CLEARANCES`] pairs of path lookups.
    fn clear(&self, walk: &PathWalk<'_>, s: f32, most: [f32; 2]) -> Option<[f32; 2]> {
        let half = 0.5 * self.space + self.gap(walk, s);
        let step = CLEARANCE_STEP * self.pattern.size;
        let kept = |k: usize| {
            let each = most.map(|most| most.min(half + k as f32 * step));
            [0, 1].map(|arm| each[arm].max(2.0 * half - each[1 - arm]).min(most[arm]))
        };
        let clears = |kept: &[f32; 2], owed: Vec2| {
            self.work.track_read(4);
            let middle = |way: f32, kept: f32| {
                let edge = s + way * kept;
                walk.path.at(edge + way * along(walk, self.ink, edge)).0
            };
            (middle(-1.0, kept[0]) - middle(1.0, kept[1]))
                .abs()
                .cmpge(owed)
                .any()
        };
        if most[0] + most[1] < 2.0 * half {
            return None;
        }
        let least = |owed: Vec2| (0..CLEARANCES).map(kept).find(|kept| clears(kept, owed));
        let spaced = least(self.ink + self.space + self.wanted);
        Some(spaced.or_else(|| least(self.ink)).unwrap_or_else(|| kept(0)))
    }

    /// How many of the pattern's clusters, repeated from cluster `next`
    /// on, end before `end`, the first ink's middle at `start`: at most
    /// `most` of them, and `cap` glyphs.
    ///
    /// Cost: one lay of them.
    fn held(
        &self,
        walk: &PathWalk<'_>,
        (next, most): (usize, usize),
        (start, end): (f32, f32),
        cap: usize,
    ) -> Held {
        let copy = &self.copy;
        let mut held = Held::default();
        let mut glyphs = 0;
        let mut lays = 0;
        let mut lay = InkLay::new(
            walk,
            &self.run.glyphs,
            start,
            0.5 * self.wanted,
            self.band.clone(),
        );
        for laid in 0..most {
            let at = (next + laid) % copy.len();
            glyphs += copy[at].glyphs.len();
            lays += track_lays(&copy[at..=at]);
            self.capped.set(self.capped.get() || glyphs > cap);
            if glyphs > cap || self.spent(lays) {
                // What is laid stands at the gap wanted, and ends short.
                self.lost(RingLoss::Short);
                let whole = [held.copy, held.word, held.any];
                let end = whole.into_iter().flatten().next().map_or(0, |(end, _)| end);
                let kept = (next..next + end).map(|at| copy[at % copy.len()].glyphs.len());
                lay.out.truncate(kept.sum());
                held.cut = Some(lay.out);
                break;
            }
            let reads = walk.path.reads();
            lay.cluster(&copy[at], self.wanted);
            self.work.take(1);
            self.work
                .track_read((walk.path.reads() - reads).saturating_sub(1));
            let Some(last) = lay.last.filter(|_| !copy[at].blank) else {
                continue;
            };
            let short = end - last.center - along(walk, 2.0 * last.half, end);
            // A place that is not a number is past it.
            if short.is_nan() || short < -0.05 {
                break;
            }
            // Not where what stands there is read before what is laid.
            if at + 1 < self.pattern.words.len() && self.pattern.parts.binary_search(&(at + 1)).is_err() {
                continue;
            }
            let here = Some((laid + 1, short));
            held.any = here;
            if copy.get(at + 1).is_none_or(|next| next.blank) {
                held.word = here;
            }
            if at + 1 == self.pattern.words.len() {
                held.copy = here;
            }
        }
        held
    }

    /// The words of a stretch's glyphs `laid`, the first of which is the
    /// line's glyph `first`, each as the glyphs of its clusters, in the
    /// order they are read, whatever order [`track`] laid them in.
    ///
    /// Cost: O(glyphs).
    fn words_in(&self, laid: &[PlacedGlyph], first: usize) -> Vec<Vec<Range<usize>>> {
        // The glyphs of the words of the other direction laid from `at` on.
        let nested = |at: usize| {
            let turned = |glyph: &&PlacedGlyph| self.run.glyphs[glyph.glyph as usize].turn > 0;
            laid[at..]
                .iter()
                .take_while(turned)
                .map(|glyph| glyph.glyph as usize)
        };
        let begins = nested(0)
            .min()
            .or_else(|| laid.first().map(|glyph| glyph.glyph as usize));
        let from = self.copy.iter().position(|c| Some(c.glyphs.start) == begins);
        let from = from.unwrap_or(0);
        // Where each of them stands, while the words read are among them.
        let mut turned: FxHashMap<usize, usize> = FxHashMap::default();
        let mut words: Vec<Vec<Range<usize>>> = Vec::new();
        let (mut at, mut goes_on) = (0, false);
        for k in (0..self.copy.len()).cycle().skip(from) {
            if at >= laid.len() {
                break;
            }
            let Range { start, end } = self.copy[k].glyphs;
            if self.copy[k].turn == 0 {
                turned.clear();
            } else if turned.is_empty() {
                turned.extend(nested(at).zip(at..));
            }
            let stands = first + turned.get(&start).copied().unwrap_or(at);
            let glyphs = stands..stands + (end - start);
            at += end - start;
            match words.last_mut() {
                _ if self.copy[k].blank => {}
                Some(word) if goes_on && k > 0 => word.push(glyphs),
                _ => words.push(vec![glyphs]),
            }
            goes_on = !self.copy[k].blank;
        }
        self.work.walked(laid.len());
        words
    }

    /// `placed` without the words that would lie over what is read before
    /// them, by more than [`TOUCHING`]: where the line comes back within a
    /// letter of itself, or crosses itself, it has room for one of the two.
    /// Its first word stays whatever it does. All of them past the work's
    /// budget.
    ///
    /// Cost: O(glyphs), each ink looked up among those within an ink of it.
    fn apart(&self, placed: Vec<PlacedGlyph>, words: &[Vec<Range<usize>>]) -> Vec<PlacedGlyph> {
        let over = TOUCHING * self.pattern.size;
        let inks = self.copy.iter().filter_map(|c| c.ink);
        let cell = inks
            .map(|ink| (ink.max - ink.min).max_element())
            .fold(over, f32::max);
        // The inks kept, each with its word and its cluster in that, by the
        // cell its middle lies in: no two further apart than a cell meet.
        let mut kept: FxHashMap<[i32; 2], Vec<(Ink, usize, usize)>> = FxHashMap::default();
        let mut out = vec![false; placed.len()];
        for (word, clusters) in words.iter().enumerate() {
            let mut stood = Vec::new();
            let mut lies = false;
            let glyphs = clusters.iter().enumerate();
            for (cluster, at) in glyphs.flat_map(|(k, range)| range.clone().map(move |at| (k, at))) {
                let glyph = &placed[at];
                let Some(ink) = self.run.glyphs[glyph.glyph as usize].ink else {
                    continue;
                };
                let ink = Ink {
                    min: glyph.pos + ink.min,
                    max: glyph.pos + ink.max,
                };
                let middle = (0.5 * (ink.min + ink.max) / cell).floor();
                let [x, y] = [middle.x as i32, middle.y as i32];
                let near =
                    (-1..=1).flat_map(|i| (-1..=1).map(move |j| [x.saturating_add(i), y.saturating_add(j)]));
                let near = near.filter_map(|cell| kept.get(&cell));
                let looked = near.clone().map(Vec::len).sum();
                if !self.work.affords(looked) {
                    return placed;
                }
                self.work.walked(looked);
                lies = word > 0
                    && near.flatten().any(|(other, of, k)| {
                        let shared = ink.max.min(other.max) - ink.min.max(other.min);
                        (*of != word || k + 1 < cluster) && shared.min_element() > over
                    });
                if lies {
                    break;
                }
                stood.push([x, y]);
                kept.entry([x, y]).or_default().push((ink, word, cluster));
            }
            if lies {
                for cell in stood {
                    kept.entry(cell).and_modify(|inks| inks.truncate(inks.len() - 1));
                }
                clusters.iter().for_each(|at| out[at.clone()].fill(true));
            }
        }
        let mut out = out.into_iter();
        placed.into_iter().filter(|_| out.next() == Some(false)).collect()
    }

    /// One stretch, from the pattern's cluster `next` on, or, where the
    /// word there is too long for it, from its shortest: whole copies, as
    /// many as it holds at the gap wanted, opened out evenly to its end
    /// ([`room`](Self::room)); where that would set the letters further
    /// apart than [`MOST_OPENED`], as many whole words as it holds, and
    /// where it holds none, or is all of its line and they leave more than half
    /// of it bare, as much of the next as it does. So few that they would stand
    /// further apart, or a single ink, stand in its middle. With it, the
    /// cluster the next stretch goes on from, where a word begins.
    fn stretch(
        &self,
        walk: &PathWalk<'_>,
        stretch: &Stretch,
        next: usize,
        cap: usize,
    ) -> (LaidStretch, usize) {
        let whole = |glyphs| LaidStretch { glyphs, spare: None };
        let left = |laid: &Tracked, to: f32| {
            laid.ends
                .map_or(0.0, |(_, b)| laid.short - along(walk, b.1 - b.0, to))
        };
        let from = |next: usize| {
            let room = self.room(walk, stretch, next)?;
            Some((next, room, self.held(walk, (next, usize::MAX), room, cap)))
        };
        let Some(mut laid) = from(next) else {
            return (LaidStretch::default(), next);
        };
        if stretch.parted && laid.2.copy.is_none() && laid.2.word.is_none() {
            let word = self.copy[next..].split(|c| c.blank).next().unwrap_or_default();
            let spare = (!self.spent(track_lays(word))).then(|| Spare {
                short: left(&self.track(walk, word, laid.1, self.wanted), laid.1 .1),
                gaps: gaps_of(word).1 as f32,
            });
            let glyphs = Vec::new();
            return (LaidStretch { glyphs, spare }, next);
        }
        if laid.2.cut.is_none() && laid.2.word.is_none() {
            let fitting = self.fitting(walk, stretch, cap);
            laid = fitting.and_then(from).unwrap_or(laid);
        }
        let (next, (start, to), held) = laid;
        if let Some(cut) = held.cut {
            return (whole(cut), next);
        }
        let after = |clusters: usize| {
            let end = (next + clusters) % self.copy.len();
            let rest = self.pattern.words.get(end..).unwrap_or_default();
            rest.iter()
                .position(|c| !c.blank)
                .map_or(0, |blanks| end + blanks)
        };
        // As many clusters opened out to the stretch's end, and the gap
        // that takes: in its middle, at the widest, where that is wider.
        let opens = if stretch.parted { PART_OPENED } else { MOST_OPENED };
        let widest = self.wanted + opens * self.pattern.size;
        // Of what is left over, how much stands before it: in a part of a
        // line none at a label, and none at the end of the line.
        let before = match (stretch.labels, stretch.turns) {
            _ if !stretch.parted => 0.5,
            ([true, false], _) => 0.0,
            ([false, true], _) => 1.0,
            (_, [None, Some(_)]) => 0.0,
            (_, [Some(_), None]) => 1.0,
            _ => 0.5,
        };
        let opened = |(clusters, short): (usize, f32)| {
            let line = self.copy.iter().cycle().skip(next).take(clusters);
            let line: Vec<Cluster> = line.cloned().collect();
            let (_, steps) = gaps_of(&line);
            if steps == 0 && stretch.labels == [false; 2] {
                let middle = 0.5 * (stretch.range.start + stretch.range.end);
                return (self.wanted, self.track(walk, &line, (middle, to), self.wanted));
            }
            let stop = || self.spent(track_lays(&line));
            let laid = solve_tracking(
                |gap| self.track(walk, &line, (start, to), gap),
                |laid| left(laid, to),
                steps,
                to,
                Some((self.wanted + short / steps as f32).max(0.1)),
                &stop,
            );
            if stop() {
                self.lost(RingLoss::Uneven);
            } else if laid.0 > widest {
                let at = |on: f32| self.track(walk, &line, (start + on, to), widest);
                let over = left(&at(0.0), to).max(0.0);
                let shifted = at(before * over);
                if before < 1.0 {
                    return (laid.0, shifted);
                }
                return (
                    laid.0,
                    self.ended(over, shifted, at, |laid| left(laid, to), &stop),
                );
            }
            laid
        };
        if let Some(copies) = held.copy.filter(|_| !stretch.parted) {
            let (gap, laid) = opened(copies);
            if gap <= widest {
                return (whole(laid.glyphs), after(copies.0));
            }
        }
        // A long word is torn, not a whole line left bare before it.
        let bare = |(_, short): &(usize, f32)| stretch.turns == [None; 2] && *short > 0.5 * (to - start);
        let words = held.word.filter(|words| !bare(words));
        self.cut.set(self.cut.get() || words.is_none());
        words.or(held.any).map_or_else(
            || (LaidStretch::default(), next),
            |held| {
                let line = self.copy.iter().cycle().skip(next).take(held.0);
                let spare = stretch.parted.then(|| Spare {
                    short: held.1,
                    gaps: gaps_of(&line.cloned().collect::<Vec<_>>()).1 as f32,
                });
                let glyphs = opened(held).1.glyphs;
                (LaidStretch { glyphs, spare }, after(held.0))
            },
        )
    }

    /// The words of a part of a line, `at` as far on as they end where the
    /// part does: `left` of `laid`, the ones `on` as far as was left over,
    /// tells how far short of it they still end. Their way there is another
    /// than the one they were measured on, so that is taken back from them
    /// until it is no more than what two letters may touch ([`TOUCHING`]).
    /// The nearest that do not reach over, where that is not found.
    ///
    /// Cost: at most [`ENDING_TRIES`] tracks.
    fn ended(
        &self,
        mut on: f32,
        mut laid: Tracked,
        at: impl Fn(f32) -> Tracked,
        left: impl Fn(&Tracked) -> f32,
        stop: &dyn Fn() -> bool,
    ) -> Tracked {
        // How far on they do not reach over, and how far they do.
        let (mut short, mut past) = (0.0, f32::INFINITY);
        for _ in 0..ENDING_TRIES {
            let over = left(&laid);
            if over.abs() <= TOUCHING * self.pattern.size || stop() {
                return laid;
            }
            *(if over > 0.0 { &mut short } else { &mut past }) = on;
            on += over;
            if on <= short || on >= past {
                on = 0.5 * (short + past);
            }
            laid = at(on);
        }
        if left(&laid) < 0.0 {
            return at(short);
        }
        laid
    }
}

/// How far an ink `size` large reaches along the path from its middle at
/// `s`.
fn along(walk: &PathWalk<'_>, size: Vec2, s: f32) -> f32 {
    (0.5 * size).dot(walk.path.at(s).1.abs())
}
