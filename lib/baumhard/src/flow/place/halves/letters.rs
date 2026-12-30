//! The `repeat` placement of a pattern that holds letters (ruling B63.1):
//! round an outline, whole copies on its two halves, each read rightward
//! or down, one letter gap all round; along an open path, whole copies
//! and then whole words, each stretch read rightward or down.

use super::*;

/// The least two letters one straight above the other are set apart, a
/// point of their size: about a quarter of an x-height ([`Band::air`]).
const STACKED_AIR: f32 = 0.16;

/// How much further apart than it asks for a line along a path sets its
/// letters to end with a whole copy, a point of their size: about a third
/// of the size with the font's own gap. A line that would open further
/// ends with whole words.
const MOST_OPENED: f32 = 0.33;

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
    /// Whether it is read right to left, as most of its letters are: its
    /// clusters stand here in reading order, last glyph first.
    leftward: bool,
}

impl Pattern {
    /// `None` for a pattern with no letter drawn.
    fn of(run: &ShapedRun) -> Option<Pattern> {
        let mut clusters = clusters_of(&run.glyphs, 0..run.glyphs.len());
        let letters = || {
            run.glyphs
                .iter()
                .zip(run.layout_glyphs())
                .filter(|(g, _)| g.letter)
        };
        let leftward = 2 * letters().filter(|(_, l)| l.level.is_rtl()).count() > letters().count();
        if leftward {
            clusters.reverse();
        }
        let size = letters().map(|(g, _)| g.size).fold(0.0, f32::max);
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

    /// Where the words may be parted: before each word but the first.
    fn breaks(&self) -> Vec<usize> {
        (1..self.words.len())
            .filter(|&i| !self.words[i].blank && self.words[i - 1].blank)
            .collect()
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

struct LetterRing<'a> {
    lay: Layout<'a>,
    run: &'a ShapedRun,
    pattern: Pattern,
    /// The least gap: the font's own.
    least: f32,
    /// The gap wanted: the font's own and the ring's `spacing`.
    wanted: f32,
}

impl LetterRing<'_> {
    /// The two lines at gap `g`, their first inks where the lines meet at
    /// the upper left, moved along the outline by `skew`.
    fn at(&self, lines: &Lines, g: f32, skew: f32) -> Pair {
        let halves = self.lay.halves;
        let walks = [0, 1].map(|k| self.lay.walk(k, self.run));
        let starts = [halves.junctions[0].0 + skew, halves.junctions[1].0 - skew];
        // What stands between the two lines' inks where they meet, the
        // outline running there as steep as it does.
        let meet = |s: f32| {
            let dir = halves.path(0).at(s).1;
            let air = self.lay.band().air(dir, g);
            let (advance, blanks) = self.pattern.meeting?;
            Some(advance + (blanks + 1) as f32 * g + air)
        };
        let owed = meet(starts[0]);
        let apart = owed.map_or(0.0, |owed| {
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
                    [Some(a), Some(b)] => owed - box_gap(a, b),
                    _ => 0.0,
                }
            };
            let far = owed + self.run.line_height * 4.0;
            falsi(
                |d| (short(d), ()),
                (0.0, owed, ()),
                (far, short(far), ()),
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
        let over = match (meet(halves.junctions[0].1), laid[0].ends, laid[1].ends) {
            (Some(owed), Some(a), Some(b)) if short > 0.0 => box_gap(a.1, b.1) - owed,
            (Some(owed), ..) => short - owed,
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
        let end = self.lay.halves.junctions[0].1;
        let solve = |skew: f32, warm: Option<f32>| {
            solve_tracking(
                |g| self.at(lines, g, skew),
                |pair: &Pair| pair.over,
                lines.steps,
                end,
                warm,
                &|| self.lay.spent_all(),
            )
            .1
        };
        let laid = solve(0.0, warm.or(Some(self.wanted.max(0.1))));
        let skew = 0.25 * (laid.lines[0].short - laid.lines[1].short);
        if skew.abs() <= 0.5 {
            return laid;
        }
        solve(skew, Some(laid.gap))
    }

    fn holds(&self, pair: &Pair) -> bool {
        pair.gap >= self.least - GAP_TOLERANCE && pair.over >= -0.05
    }

    /// As many whole copies a half as bring the gap nearest the one
    /// wanted, never less than the font's own: `None` where a half holds
    /// none.
    fn whole(&self, most: usize) -> Option<Lines> {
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
        // From the count a straight line would hold, on the side the gap
        // wanted is on.
        let mut tried = Vec::new();
        while !tried.contains(&n) && tried.len() < 6 {
            tried.push(n);
            let pair = self.solve(&lines(n), None);
            let miss = pair.gap - self.wanted;
            if self.holds(&pair) && best.is_none_or(|(held, _)| miss.abs() < held) {
                best = Some((miss.abs(), n));
            }
            n = if miss > 0.0 && self.holds(&pair) {
                n + 1
            } else {
                n - 1
            };
            if n == 0 || n > most {
                break;
            }
        }
        best.map(|(_, n)| lines(n))
    }

    /// One copy round both halves, parted at a word, or as many of its
    /// words as they hold; and whether any is left out.
    fn parted(&self) -> Option<(Lines, bool)> {
        let words = &self.pattern.words;
        let mut breaks = self.pattern.breaks();
        let long = |from: usize, to: usize| -> f32 {
            words[from..to]
                .iter()
                .map(|c| {
                    c.advance
                        + if inks(c) || c.blank {
                            self.least.max(0.0)
                        } else {
                            0.0
                        }
                })
                .sum()
        };
        let half = 0.5 * self.lay.halves.length;
        // A word longer than a half may be parted anywhere.
        let mut all: Vec<usize> = vec![0];
        all.append(&mut breaks);
        all.push(words.len());
        let mut parts = Vec::new();
        for pair in all.windows(2) {
            if long(pair[0], pair[1]) > half {
                parts.extend((pair[0] + 1..pair[1]).filter(|&i| !words[i].blank));
            }
            parts.push(pair[1]);
        }
        let lines = |to: usize| {
            let middle = 0.5 * long(0, to);
            let at = parts.iter().copied().filter(|&at| at < to).min_by(|&a, &b| {
                (long(0, a) - middle)
                    .abs()
                    .total_cmp(&(long(0, b) - middle).abs())
            })?;
            Some(Lines::new(
                &self.pattern,
                [trimmed(&words[..at]), &words[at..trimmed(&words[..to]).len()]],
            ))
        };
        let fits = |i: usize| lines(parts[i]).is_some_and(|lines| self.holds(&self.solve(&lines, None)));
        let last = parts.len() - 1;
        if fits(last) {
            return Some((lines(parts[last])?, false));
        }
        let (mut held, mut over) = (0, last);
        while over - held > 1 && !self.lay.spent_all() {
            let mid = held + (over - held) / 2;
            if fits(mid) {
                held = mid;
            } else {
                over = mid;
            }
        }
        (held > 0)
            .then(|| lines(parts[held]).map(|lines| (lines, true)))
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

/// `run`, which holds letters, repeated round `outline`: `None` where the
/// ring holds no two words of it, or its halves cannot be told apart.
#[allow(clippy::too_many_arguments)]
pub(in crate::flow::place) fn place_letter_ring(
    run: &ShapedRun,
    outline: &Outline,
    spacing: f32,
    outward: bool,
    flow: &ResolvedText,
    fs: &mut FontSystemLease,
    cap: usize,
) -> Option<PlacedRun> {
    let halves = Halves::of(outline, table_spacing(run, &FitMode::Repeat, flow));
    if lays_nothing(run, &halves.level) || keeps_r27(&halves) {
        return None;
    }
    let work = Work::new(glyph_cap());
    let (drawn, centers) = inked_with_bands(run, fs.fonts());
    let pattern = Pattern::of(&drawn)?;
    let least = letters_of(&pattern.words)?.1;
    let least = least.max(0.0);
    let ring = LetterRing {
        lay: Layout {
            stacked: pattern.stacked(),
            ..Layout::new(&halves, outward, work, centers)
        },
        run: &drawn,
        pattern,
        least,
        wanted: least + spacing,
    };
    let one = ring.pattern.line(&ring.pattern.words);
    let lay = &ring.lay;
    let (bound, _) = lay.text_bound(&drawn, one.iter(), []);
    lay.offset_bound.set(bound);
    lay.offset
        .set(lay.estimate(&drawn, [(0, one.as_slice()), (1, one.as_slice())]));
    let glyphs: usize = one.iter().map(|c| c.glyphs.len()).sum();
    fs.unlocked(|| {
        let (lines, truncated) = match ring.whole((cap / (2 * glyphs.max(1))).max(1)) {
            Some(lines) => (lines, false),
            None => ring.parted()?,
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
            &|| lay.spent_all(),
        );
        let [mut placed, second] = laid.lines.map(|line| line.glyphs);
        // The mark the two lines meet at is the first line's.
        let shared = |c: Option<&Cluster>| match ring.pattern.meeting {
            None => c.map_or(0, |c| c.glyphs.len()),
            Some(_) => 0,
        };
        let line = &lines.clusters[1];
        placed.extend_from_slice(&second[shared(line.first())..second.len() - shared(line.last())]);
        if ring.pattern.leftward {
            let rect = outline.rect();
            mirror(&mut placed, &drawn, rect.origin.x + rect.max().x);
        }
        Some(PlacedRun {
            glyphs: placed,
            truncated,
            pushed: 0.0,
        })
    })
}

/// `run`, which holds letters, repeated along an open path: each stretch
/// of it that is read one way holds whole copies and then whole words, at
/// the font's own gap and `spacing`. `None` where it holds no word.
pub(in crate::flow::place) fn place_letter_line(
    run: &ShapedRun,
    curves: &[Curve],
    spacing: f32,
    flow: &ResolvedText,
    fs: &mut FontSystemLease,
    cap: usize,
) -> Option<PlacedRun> {
    let (drawn, centers) = inked_with_bands(run, fs.fonts());
    let centers: Rc<[f32]> = centers.into();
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
    let table = table_spacing(run, &FitMode::Repeat, flow);
    let ahead = ArcPath::open(&curves, table);
    if ahead.too_long() {
        return None;
    }
    let back: Vec<Curve> = curves
        .iter()
        .rev()
        .map(|curve| match *curve {
            Curve::Line(a, b) => Curve::Line(b, a),
            Curve::Quadratic(a, b, c) => Curve::Quadratic(c, b, a),
            Curve::Cubic(a, b, c, d) => Curve::Cubic(d, c, b, a),
        })
        .collect();
    let back = ArcPath::open(&back, table);
    let gap = letters_of(&pattern.words)?.1.max(0.0) + spacing;
    let length = ahead.length();
    let parts = joined(
        readings(&ahead, run.line_height),
        2.0 * (pattern.long(gap, |ink| ink.x) + pattern.free(gap)),
    );
    fs.unlocked(|| {
        let mut placed = Vec::new();
        for (range, backward) in parts {
            let (path, from, to) = if backward {
                (&back, length - range.end, length - range.start)
            } else {
                (&ahead, range.start, range.end)
            };
            let walk = line_walk(path, &drawn, false);
            let band = Band {
                offset: 0.0,
                centers: centers.clone(),
                stacked: pattern.stacked(),
            };
            placed.extend(lay_stretch(&walk, &drawn, &pattern, (from, to), gap, &band, cap));
        }
        if pattern.leftward {
            mirror(&mut placed, &drawn, 0.0);
        }
        (!placed.is_empty()).then_some(PlacedRun {
            glyphs: placed,
            truncated: false,
            pushed: 0.0,
        })
    })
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

/// One stretch: whole copies of the pattern, as many as it holds at
/// `wanted`, opened out evenly to its end with a space left free at either
/// ([`Pattern::free`]); where that would set the letters further apart than
/// [`MOST_OPENED`], as many whole words as it holds. A single ink stands in
/// its middle.
fn lay_stretch(
    walk: &PathWalk<'_>,
    run: &ShapedRun,
    pattern: &Pattern,
    (from, to): (f32, f32),
    wanted: f32,
    band: &Band,
    cap: usize,
) -> Vec<PlacedGlyph> {
    let copy = pattern.copy();
    let size: usize = copy.iter().map(|c| c.glyphs.len()).sum();
    let free = |s: f32| pattern.free(wanted) + band.air(walk.path.at(s).1, wanted);
    let (from, to) = (from + free(from), to - free(to));
    let lay = |clusters: &[Cluster], s: f32, gap: f32| {
        track(walk, &run.glyphs, clusters, (s, to), gap, band.clone())
    };
    // Half an ink's reach along the path, where the first or last stands.
    let reach = |b: InkBox, s: f32| ((b.1 - b.0) * 0.5).dot(walk.path.at(s).1.abs());
    let first = copy.iter().position(inks).unwrap_or(0);
    let Some((a, _)) = lay(&copy[first..=first], from, wanted).ends else {
        return Vec::new();
    };
    let start = from + reach(a, from);
    // Under none where the line runs past the stretch's end.
    let left = |laid: &Tracked| laid.ends.map_or(0.0, |(_, b)| laid.short - reach(b, to));
    // No fewer than it holds, however steep it runs.
    let least = pattern.long(wanted, Vec2::min_element);
    let copies = (((to - from) / least).ceil().max(0.0) as usize + 1).min(cap / size.max(1) + 1);
    let all: Vec<Cluster> = std::iter::repeat_n(&copy, copies).flatten().cloned().collect();
    let held = |ends: &[usize]| {
        let held = ends.partition_point(|&end| left(&lay(&all[..end], start, wanted)) >= -0.05);
        held.checked_sub(1).map(|last| &all[..ends[last]])
    };
    // `line` opened out to the stretch's end, and the gap that takes.
    let opened = |line: &[Cluster]| {
        let (_, steps) = gaps_of(line);
        if steps == 0 {
            return (wanted, lay(line, 0.5 * (from + to), wanted));
        }
        solve_tracking(
            |gap| lay(line, start, gap),
            left,
            steps,
            to,
            Some(wanted.max(0.1)),
            &|| false,
        )
    };
    let whole: Vec<usize> = (0..copies)
        .map(|n| n * copy.len() + pattern.words.len())
        .collect();
    if let Some(line) = held(&whole) {
        let (gap, laid) = opened(line);
        if gap <= wanted + MOST_OPENED * pattern.size {
            return laid.glyphs;
        }
    }
    let words: Vec<usize> = (1..=all.len())
        .filter(|&i| !all[i - 1].blank && (i == all.len() || all[i].blank || i % copy.len() == 0))
        .collect();
    held(&words).map_or_else(Vec::new, |line| opened(line).1.glyphs)
}
