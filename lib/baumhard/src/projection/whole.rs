// SPDX-License-Identifier: MPL-2.0

//! Where the lines drawn whole are (#427): what the texts of the voices
//! of far lines (`projection::voice`) are not laid over,
//! wherever those lines' ends are, for text with a line through it reads
//! as struck out, nor their beats over a glyph of (#450).
//!
//! A line is where it was laid, what a node hides of it included: a
//! voice's texts keep clear of that node first. No line is laid by where a
//! voice is, so what is here never follows from what is read here.

use rustc_hash::FxHashMap;

use crate::arena::NodeId;
use crate::flow::Rect;
use crate::gfx_structs::run::{GlyphRunData, RunShape};
use crate::projection::behind::{meet, Cell};
use crate::projection::hit::{cell_count, cells, span};
use crate::projection::stages::glyph_ink;

/// The glyphs of one run of a line, from one to another in the order they
/// were laid, both of them; for a label, `[0, 0]`.
type Glyphs = [usize; 2];

/// Glyphs that follow each other, of the run at `run` of a line's.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Stretch {
    run: usize,
    glyphs: Glyphs,
}

/// What a line has in one cell: how many boxes ([`line_boxes`]) lie there,
/// the box round them, and the glyphs they are found again from. The boxes
/// are not kept: a line has several for each of its glyphs, in each cell
/// they touch.
#[derive(Clone, Debug, PartialEq)]
struct Strip {
    round: Rect,
    boxes: usize,
    of: Vec<Stretch>,
}

/// A line drawn whole.
#[derive(Debug)]
struct Laid {
    /// Its runs as they were laid, which it shares with what is drawn, and
    /// the size of its glyphs.
    runs: Box<[GlyphRunData]>,
    points: f32,
    /// Whether another line leaves a side it leaves.
    fanned: bool,
    /// The cells it has anything in.
    cells: Box<[Cell]>,
}

/// Each line drawn whole, by the cells of the body index's grid its glyphs
/// and its label lie in.
#[derive(Debug, Default)]
pub(crate) struct WholeLines {
    lines: FxHashMap<NodeId, Laid>,
    cells: FxHashMap<Cell, FxHashMap<NodeId, Strip>>,
    /// What each line has that is too large for the cells: tried by every
    /// query.
    large: FxHashMap<NodeId, Strip>,
    /// How many strips and boxes [`Self::through`] tried: what the test of
    /// a voice in a crowd of lines reads. Test builds only.
    #[cfg(test)]
    pub(crate) tried: std::cell::Cell<usize>,
}

/// What a line has in each cell, with the boxes themselves; under `None`,
/// what is too large for the cells.
type Boxes = FxHashMap<Option<Cell>, (Strip, Vec<Rect>)>;

/// The [`Boxes`] of the line laid as `runs`. O(its boxes and their cells).
fn boxes_by_cell(runs: &[GlyphRunData], points: f32) -> Boxes {
    let mut here = Boxes::default();
    let mut add = |cell: Option<Cell>, now: Stretch, b: Rect| {
        let (strip, boxes) = here.entry(cell).or_insert_with(|| {
            let of = Vec::with_capacity(1);
            (
                Strip {
                    round: b,
                    boxes: 0,
                    of,
                },
                Vec::new(),
            )
        });
        strip.round = strip.round.union(&b);
        strip.boxes += 1;
        boxes.push(b);
        match strip.of.last_mut() {
            Some(last) if last.run == now.run && now.glyphs[0] <= last.glyphs[1] => {
                last.glyphs[1] = now.glyphs[1];
            }
            _ => strip.of.push(now),
        }
    };
    for (run, laid) in runs.iter().enumerate() {
        run_boxes(laid, points, None, |glyphs, b| {
            let now = Stretch { run, glyphs };
            match cells(b) {
                Some(((x0, y0), (x1, y1))) => {
                    for x in x0..=x1 {
                        (y0..=y1).for_each(|y| add(Some((x, y)), now, b));
                    }
                }
                None => add(None, now, b),
            }
        });
    }
    here
}

impl WholeLines {
    /// Set where the line `id` is: its `runs` as laid, its glyphs `points`
    /// in size; no run for one not drawn whole; and `fanned` where another
    /// line leaves a side it leaves. Adds to `changed` the box
    /// round what it has in each cell where that is not what it had, and
    /// round what it had. O(its boxes, and its old and new cells).
    pub(crate) fn set(
        &mut self,
        id: NodeId,
        runs: Vec<GlyphRunData>,
        points: f32,
        fanned: bool,
        changed: &mut Vec<Rect>,
    ) {
        let mut same = true;
        let mut had = match self.lines.remove(&id) {
            Some(was) => {
                same = was.fanned == fanned;
                for cell in was.cells {
                    if let Some(lines) = self.cells.get_mut(&cell) {
                        lines.remove(&id);
                        if lines.is_empty() {
                            self.cells.remove(&cell);
                        }
                    }
                }
                self.large.remove(&id);
                boxes_by_cell(&was.runs, was.points)
            }
            None => Boxes::default(),
        };
        let has = boxes_by_cell(&runs, points);
        let at = has.keys().copied().flatten().collect();
        for (cell, (strip, boxes)) in has {
            let was = had.remove(&cell);
            if !same || was.as_ref().is_none_or(|(_, old)| *old != boxes) {
                changed.extend(was.map(|(was, _)| was.round));
                changed.push(strip.round);
            }
            match cell {
                Some(cell) => self.cells.entry(cell).or_default().insert(id, strip),
                None => self.large.insert(id, strip),
            };
        }
        changed.extend(had.into_values().map(|(was, _)| was.round));
        if !runs.is_empty() {
            let laid = Laid {
                runs: runs.into(),
                points,
                fanned,
                cells: at,
            };
            self.lines.insert(id, laid);
        }
    }

    /// Whether a line runs through `text`; and how many boxes the strips
    /// that meet it hold, which is what a search is charged for asking: by
    /// what lies at the text alone, so a change anywhere else charges it
    /// nothing. O(the lines in the text's cells, and those boxes, which it
    /// finds again); a text of more cells than hold a line scans those
    /// instead.
    pub(crate) fn through(&self, text: Rect) -> (bool, usize) {
        self.meets(text, |_, _, _| true)
    }

    /// Whether a glyph of a line, or a line's label, lies over `mark`, a
    /// glyph's ink, or a line of a fan passes nearer than `air`. A line on
    /// its own may pass `mark` between two of its glyphs (#450): among
    /// several, what does so is lost (B74.7). And what asking costs, as for
    /// [`Self::through`].
    pub(crate) fn over(&self, mark: Rect, air: f32) -> (bool, usize) {
        self.meets(mark.grown(air), |fanned, [from, to], b| {
            fanned || from == to && meet(b, &mark)
        })
    }

    /// Whether `text` meets a box of a line that is `of` those asked for,
    /// given whether the line is of a fan, the box's glyphs and the box; and
    /// what asking costs. Cost: [`Self::through`].
    fn meets(&self, text: Rect, of: impl Fn(bool, Glyphs, &Rect) -> bool) -> (bool, usize) {
        let (mut met, mut held) = (false, 0);
        let mut ask = |(id, strip): (&NodeId, &Strip)| {
            #[cfg(test)]
            self.tried.set(self.tried.get() + 1);
            if meet(&strip.round, &text) {
                held += strip.boxes;
                if met {
                    return;
                }
                #[cfg(test)]
                self.tried.set(self.tried.get() + strip.boxes);
                let Some(line) = self.lines.get(id) else {
                    return;
                };
                for part in &strip.of {
                    let run = &line.runs[part.run];
                    run_boxes(run, line.points, Some(part.glyphs), |g, b| {
                        met |= meet(&b, &text) && of(line.fanned, g, &b);
                    });
                }
            }
        };
        self.large.iter().for_each(&mut ask);
        let Some((low, high)) = span(text) else {
            return (met, held);
        };
        if cell_count(low, high) <= self.cells.len() as u64 {
            for x in low.0..=high.0 {
                for y in low.1..=high.1 {
                    let lines = self.cells.get(&(x, y)).into_iter();
                    lines.flatten().for_each(&mut ask);
                }
            }
        } else {
            let within = |c: &Cell| (low.0..=high.0).contains(&c.0) && (low.1..=high.1).contains(&c.1);
            let near = self.cells.iter().filter(|(c, _)| within(c));
            near.flat_map(|(_, l)| l).for_each(&mut ask);
        }
        (met, held)
    }

    /// Every box of every line, from the runs it was laid as: what
    /// [`Self::through`] is held to. Test builds only.
    #[cfg(test)]
    pub(crate) fn all_boxes(&self) -> Vec<Rect> {
        let boxes = |line: &Laid| line_boxes(line.runs.iter(), line.points);
        self.lines.values().flat_map(boxes).collect()
    }

    /// Whether `self` and `other` hold the same lines in the same cells,
    /// each with the same boxes: what the oracle compares with a full
    /// projection's. `Err` names a line they differ at. Test builds only.
    #[cfg(test)]
    pub(crate) fn same_as(&self, other: &WholeLines) -> Result<(), String> {
        if self.large != other.large {
            return Err("what is too large for the cells differs".into());
        }
        for (cell, lines) in self.cells.iter().chain(&other.cells) {
            let (kept, full) = (self.cells.get(cell), other.cells.get(cell));
            if let Some(id) = lines
                .keys()
                .find(|id| kept.and_then(|l| l.get(id)) != full.and_then(|l| l.get(id)))
            {
                return Err(format!("{id:?} differs in {cell:?}"));
            }
        }
        for (id, line) in &self.lines {
            let boxes = |line: &Laid| line_boxes(line.runs.iter(), line.points);
            if other.lines.get(id).map(boxes) != Some(boxes(line)) {
                return Err(format!("{id:?} is laid elsewhere"));
            }
            let holds = |c: &Cell| self.cells.get(c).is_some_and(|l| l.contains_key(id));
            if other.lines[id].fanned != line.fanned {
                return Err(format!("{id:?} is in a fan in one of them"));
            }
            if !line.cells.iter().all(holds) {
                return Err(format!("{id:?} is not in every cell it is said to be in"));
            }
        }
        if self.lines.len() != other.lines.len() {
            return Err("a line is not here".into());
        }
        let held: usize = self.cells.values().map(FxHashMap::len).sum();
        if held != self.lines.values().map(|l| l.cells.len()).sum::<usize>() {
            return Err("a line is in a cell it is not said to be in".into());
        }
        Ok(())
    }
}

/// The most steps the way between two glyphs that follow each other is
/// boxed in: past as many of the line's sizes they are apart enough for
/// words between them not to read as struck out.
const STEPS: f32 = 8.0;

/// Where a line laid as `runs`, its glyphs `points` in size, is: the ink of
/// each glyph and the box round its label; and what is between each glyph
/// and the next along the line, in boxes no longer than its size, for a
/// line of dots runs through a word that fits between two of them. O(its
/// glyphs).
pub(crate) fn line_boxes<'a>(runs: impl Iterator<Item = &'a GlyphRunData>, points: f32) -> Vec<Rect> {
    let mut boxes = Vec::new();
    for run in runs {
        run_boxes(run, points, None, |_, b| boxes.push(b));
    }
    boxes
}

/// The boxes [`line_boxes`] has of one run, or of some of its glyphs, each
/// with the glyphs it is of. O(those glyphs).
fn run_boxes(run: &GlyphRunData, points: f32, of: Option<Glyphs>, mut add: impl FnMut(Glyphs, Rect)) {
    let (shaped, placed) = match run.shaped() {
        RunShape::Box(label) => {
            if let Some(text) = label.text_box() {
                add([0, 0], Rect::new(run.origin() + text.origin, text.size));
            }
            return;
        }
        RunShape::Path { run, placed } => (run, placed),
    };
    let [from, to] = of.unwrap_or([0, placed.glyphs.len().saturating_sub(1)]);
    let mut last: Option<(usize, Rect)> = None;
    for (i, g) in placed.glyphs.iter().enumerate().take(to + 1).skip(from) {
        let Some(ink) = glyph_ink(shaped, g) else {
            continue;
        };
        if let Some((before, last)) = last {
            let (from, way) = (last.center(), ink.center() - last.center());
            let steps = (way.length() / points.max(1.0)).ceil();
            if steps <= STEPS {
                let at = |i: f32| Rect::new(from + way * (i / steps.max(1.0)), glam::Vec2::ZERO);
                for step in 0..steps as u32 {
                    add([before, i], at(step as f32).union(&at(step as f32 + 1.0)));
                }
            }
        }
        add([i, i], ink);
        last = Some((i, ink));
    }
}
