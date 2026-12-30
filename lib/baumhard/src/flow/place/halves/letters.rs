//! The `repeat` placement of a pattern that holds letters (ruling B63.1):
//! round an outline, whole copies on its two halves, each read rightward
//! or down, one letter gap all round; along an open path, whole copies
//! and then whole words, each stretch read rightward or down.

use super::*;

/// The least two letters one straight above the other are set apart, a
/// point of their size: about a third of an x-height ([`Band::air`]).
const STACKED_AIR: f32 = 0.16;

/// How much further apart than it asks for a line sets its letters to end
/// with a whole copy, a point of their size. A line along a path that
/// would open further ends with whole words, and a ring that its cap opens
/// further is reported cut short.
const MOST_OPENED: f32 = 0.33;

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
    /// its clusters stand here in reading order, last glyph first.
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
        let mut clusters = clusters_of(&run.glyphs, 0..run.glyphs.len());
        let leftward = run.buffer.layout_runs().next().is_some_and(|line| line.rtl);
        if leftward {
            clusters.reverse();
        }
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
            leftward,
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

    /// How long a [`Pattern::copy`] is at gap `gap`, `across` measuring an
    /// ink along the line.
    fn long(&self, gap: f32, across: impl Fn(Vec2) -> f32) -> f32 {
        let owes = |c: &Cluster| {
            let gap = if inks(c) || c.blank { gap } else { 0.0 };
            c.ink.map_or(c.advance, |ink| across(ink.max - ink.min)) + gap
        };
        self.copy().iter().map(owes).sum::<f32>().max(f32::MIN_POSITIVE)
    }

    /// What a line along a path leaves free at either end at gap `gap`: a
    /// space, about as wide as a font's where the pattern holds none, and
    /// a letter's gap.
    fn free(&self, gap: f32) -> f32 {
        let space = self.copy().iter().find(|c| c.blank).map(|c| c.advance);
        space.unwrap_or(0.25 * self.size) + gap
    }

    /// The least two of its letters one above the other are set apart
    /// ([`Band::stacked`]).
    fn stacked(&self) -> f32 {
        STACKED_AIR * self.size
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
        let [a, b] = [0, 1].map(|k| track_steps(lines.clusters[k].len()));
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
        let mut from = 0;
        for to in breaks.clone().into_iter().chain(ends) {
            if long[to] - long[from] > half {
                breaks.extend(torn.iter().filter(|&&i| i > from && i < to));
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

/// `placed` mirrored left and right, a cluster's glyphs keeping their
/// order, about half of `twice`: a pattern read leftward is laid as one
/// read rightward along the mirrored path, and turned back.
///
/// Cost: O(glyphs).
fn mirror(placed: &mut [PlacedGlyph], run: &ShapedRun, twice: f32) {
    let mut middles = vec![0.0; run.glyphs.len()];
    for cluster in clusters_of(&run.glyphs, 0..run.glyphs.len()) {
        let middle = cluster
            .ink
            .map_or(0.5 * cluster.advance, |ink| 0.5 * (ink.min.x + ink.max.x));
        for glyph in cluster.glyphs.clone() {
            // How far right of the glyph the cluster's middle lies.
            middles[glyph] = middle - (run.glyphs[glyph].x - cluster.left);
        }
    }
    for glyph in placed {
        glyph.pos.x = twice - glyph.pos.x - 2.0 * middles[glyph.glyph as usize];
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
    let work = Work::new(glyphs);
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
            let rect = outline.rect();
            mirror(&mut glyphs, &drawn, rect.origin.x + rect.max().x);
        }
        let placed = PlacedRun {
            glyphs,
            truncated,
            pushed: 0.0,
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

/// `run`, which holds letters, repeated along an open path, at most `cap`
/// glyphs, its work within a placement's budget: each stretch of it that
/// is read one way holds whole copies and then whole words, at the font's
/// own gap and `spacing`. `None` where no letter of it is drawn.
///
/// Cost: an inking of the run, the path's tables, and O(glyphs laid) a
/// lay: one to find how many a stretch holds, and a gap's solve or two.
#[allow(clippy::too_many_arguments)] // The placement's inputs, the cap and the trace.
pub(in crate::flow::place) fn place_letter_line(
    run: &ShapedRun,
    curves: &[Curve],
    spacing: f32,
    flow: &ResolvedText,
    fs: &mut FontSystemLease,
    cap: usize,
    trace: Option<&mut Trace>,
) -> Option<PlacedRun> {
    let (drawn, centers) = inked_with_bands(run, fs.fonts());
    let pattern = Pattern::of(&drawn)?;
    let turned = |p: Vec2| if pattern.leftward { Vec2::new(-p.x, p.y) } else { p };
    let curves: Vec<Curve> = curves
        .iter()
        .map(|curve| match *curve {
            Curve::Line(a, b) => Curve::Line(turned(a), turned(b)),
            Curve::Quadratic(a, b, c) => Curve::Quadratic(turned(a), turned(b), turned(c)),
            Curve::Cubic(a, b, c, d) => Curve::Cubic(turned(a), turned(b), turned(c), turned(d)),
        })
        .collect();
    let ahead = ArcPath::open(&curves, table_spacing(run, &FitMode::Repeat, flow));
    if ahead.too_long() {
        return Some(too_long_to_lay(trace, ahead.table_samples()));
    }
    let (glyphs, _) = scaled_by(run, &ahead, false, &FitMode::Repeat, spacing, cap);
    let work = Work::new(glyphs);
    work.tabled([&ahead]);
    work.inked(run);
    let back = ahead.reversed();
    let wanted = letters_of(&pattern.words).map_or(0.0, |(_, gap)| gap.max(0.0)) + spacing;
    let length = ahead.length();
    let readings = readings(&ahead, run.line_height);
    work.walked(readings.len());
    let parts = joined(
        readings,
        2.0 * (pattern.long(wanted, |ink| ink.x) + pattern.free(wanted)),
    );
    let line = LetterLine {
        run: &drawn,
        copy: pattern.copy(),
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
        let mut placed = Vec::new();
        for (range, backward) in parts {
            let (path, part) = if backward {
                (&back, (length - range.end, length - range.start))
            } else {
                (&ahead, (range.start, range.end))
            };
            let walk = line_walk(path, &drawn, false);
            placed.extend(line.stretch(&walk, part, cap - placed.len()));
        }
        if line.pattern.leftward {
            mirror(&mut placed, &drawn, 0.0);
        }
        placed
    });
    let placed = PlacedRun {
        truncated: glyphs.is_empty() || line.cut.get() || line.loss.get() == Some(RingLoss::Short),
        glyphs,
        pushed: 0.0,
    };
    let how = Told {
        #[cfg(any(test, fuzzing))]
        closed: false,
        #[cfg(test)]
        bounds: (line.pattern.glyphs(), cap),
        loss: line.loss.get(),
        capped: line.capped.get(),
    };
    told(&line.work, how, &placed, trace);
    Some(placed)
}

/// The stretches of `path` by the way each is read, and whether that is
/// back along it: leftward, or upward where it is steep all along.
fn readings(path: &ArcPath, line_height: f32) -> Vec<(Range<f32>, bool)> {
    let length = path.length();
    let count = ((length / (0.5 * line_height)).ceil() as usize).clamp(1, 512);
    let step = length / count as f32;
    let steps: Vec<Stepped> = (0..count)
        .map(|i| Stepped {
            first: i,
            end: i + 1,
            s: i as f32 * step,
            step,
            dir: path.at((i as f32 + 0.5) * step).1,
            advance: step,
            corner: Vec2::ZERO,
            reading: (0, 0),
            word_break: true,
            letter: true,
        })
        .collect();
    let walk = PathWalk {
        path,
        memo: None,
        work: None,
        line_height,
        outward: false,
        limit: length,
        level: false,
        ornament: false,
        baseline: 0.0,
        pins: &[],
    };
    let mut parts: Vec<(Range<f32>, bool)> = Vec::new();
    for (step, travel) in steps.iter().zip(walk.travels(&steps, line_height)) {
        let backward = travel.is_backward();
        match parts.last_mut() {
            Some((range, was)) if *was == backward => range.end = step.s + step.step,
            _ => parts.push((step.s..step.s + step.step, backward)),
        }
    }
    parts
}

/// The stretches of a line, by the way each is read, each `least` long
/// or the only one: a shorter one is read as its neighbors are, so that a
/// line does not turn about for a word.
fn joined(mut parts: Vec<(Range<f32>, bool)>, least: f32) -> Vec<(Range<f32>, bool)> {
    while parts.len() > 1 {
        let long = |(range, _): &(Range<f32>, bool)| range.end - range.start;
        let Some(k) = (0..parts.len()).min_by(|&a, &b| long(&parts[a]).total_cmp(&long(&parts[b]))) else {
            break;
        };
        if long(&parts[k]) >= least {
            break;
        }
        let (from, to) = (k.saturating_sub(1), (k + 2).min(parts.len()));
        let one = (parts[from].0.start..parts[to - 1].0.end, !parts[k].1);
        parts.splice(from..to, [one]);
    }
    parts
}

/// A pattern repeated along an open path.
struct LetterLine<'a> {
    run: &'a ShapedRun,
    pattern: Pattern,
    /// The pattern's [`Pattern::copy`].
    copy: Vec<Cluster>,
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
    /// to the end may take ([`LINES_HELD`]).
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
        self.work.take(clusters.len() + TRACK_CALL_STEPS);
        self.work
            .track_read((walk.path.reads() - reads).saturating_sub(clusters.len()));
        laid
    }

    /// How many of the pattern's clusters, repeated from `start` on, end
    /// before `end`, at most `cap` glyphs.
    ///
    /// Cost: one lay of them.
    fn held(&self, walk: &PathWalk<'_>, start: f32, end: f32, cap: usize) -> Held {
        let copy = &self.copy;
        let mut held = Held::default();
        let mut glyphs = 0;
        let mut lay = InkLay::new(
            walk,
            &self.run.glyphs,
            start,
            0.5 * self.wanted,
            self.band.clone(),
        );
        for laid in 0.. {
            let at = laid % copy.len();
            glyphs += copy[at].glyphs.len();
            self.capped.set(self.capped.get() || glyphs > cap);
            if glyphs > cap || self.spent(laid) {
                // What is laid stands at the gap wanted, and ends short.
                self.lost(RingLoss::Short);
                let whole = [held.copy, held.word, held.any];
                let end = whole.into_iter().flatten().next().map_or(0, |(end, _)| end);
                let kept = (0..end).map(|at| copy[at % copy.len()].glyphs.len()).sum();
                lay.out.truncate(kept);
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

    /// One stretch: whole copies of the pattern, as many as it holds at
    /// the gap wanted, opened out evenly to its end with a space left free
    /// at either ([`Pattern::free`]); where that would set the letters
    /// further apart than [`MOST_OPENED`], as many whole words as it
    /// holds, and where it holds none, as much of the first as it does. A
    /// single ink stands in its middle.
    fn stretch(&self, walk: &PathWalk<'_>, (from, to): (f32, f32), cap: usize) -> Vec<PlacedGlyph> {
        let free = |s: f32| self.pattern.free(self.wanted) + self.band.air(walk.path.at(s).1, self.wanted);
        let (from, to) = (from + free(from), to - free(to));
        let first = self.copy.iter().position(inks).unwrap_or(0);
        let first = self.track(walk, &self.copy[first..=first], (from, to), self.wanted);
        let Some((a, _)) = first.ends else {
            return Vec::new();
        };
        let start = from + along(walk, a.1 - a.0, from);
        let held = self.held(walk, start, to, cap);
        if let Some(cut) = held.cut {
            return cut;
        }
        // As many clusters opened out to the stretch's end, and the gap
        // that takes.
        let opened = |(clusters, short): (usize, f32)| {
            let line: Vec<Cluster> = self.copy.iter().cycle().take(clusters).cloned().collect();
            let (_, steps) = gaps_of(&line);
            if steps == 0 {
                let middle = 0.5 * (from + to);
                return (self.wanted, self.track(walk, &line, (middle, to), self.wanted));
            }
            let stop = || self.spent(clusters);
            let laid = solve_tracking(
                |gap| self.track(walk, &line, (start, to), gap),
                |laid: &Tracked| {
                    laid.ends
                        .map_or(0.0, |(_, b)| laid.short - along(walk, b.1 - b.0, to))
                },
                steps,
                to,
                Some((self.wanted + short / steps as f32).max(0.1)),
                &stop,
            );
            if stop() {
                self.lost(RingLoss::Uneven);
            }
            laid
        };
        if let Some((gap, laid)) = held.copy.map(opened) {
            if gap <= self.wanted + MOST_OPENED * self.pattern.size {
                return laid.glyphs;
            }
        }
        self.cut.set(self.cut.get() || held.word.is_none());
        held.word
            .or(held.any)
            .map_or_else(Vec::new, |held| opened(held).1.glyphs)
    }
}

/// How far an ink `size` large reaches along the path from its middle at
/// `s`.
fn along(walk: &PathWalk<'_>, size: Vec2, s: f32) -> f32 {
    (0.5 * size).dot(walk.path.at(s).1.abs())
}
