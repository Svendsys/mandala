// SPDX-License-Identifier: MPL-2.0

//! Where the lines drawn whole are (#427): what the texts of the voices
//! of far lines ([`voice`](crate::projection::voice)) are not laid over,
//! wherever those lines' ends are, for text with a line through it reads
//! as struck out.
//!
//! A line is where it was laid, what a node hides of it included: a
//! voice's texts keep clear of that node first. No line is laid by where a
//! voice is, so what is here never follows from what is read here.

use rustc_hash::FxHashMap;

use crate::arena::NodeId;
use crate::flow::Rect;
use crate::gfx_structs::run::{GlyphRunData, RunShape};
use crate::projection::behind::meet;
use crate::projection::hit::{cell_count, cells, span};
use crate::projection::stages::glyph_ink;

/// A grid cell, as the body index numbers them.
type Cell = (i32, i32);

/// What a line has in one cell: each box of its glyphs or its label that
/// lies there, and the box round them.
#[derive(Clone, Debug, PartialEq)]
struct Strip {
    round: Rect,
    boxes: Vec<Rect>,
}

impl Strip {
    fn add(&mut self, b: Rect) {
        self.round = self.round.union(&b);
        self.boxes.push(b);
    }
}

/// Each line drawn whole, by the cells of the body index's grid its glyphs
/// and its label lie in.
#[derive(Debug, Default)]
pub(crate) struct WholeLines {
    /// Each line's cells.
    of: FxHashMap<NodeId, Vec<Cell>>,
    cells: FxHashMap<Cell, FxHashMap<NodeId, Strip>>,
    /// What each line has that is too large for the cells: tried by every
    /// query.
    large: FxHashMap<NodeId, Strip>,
    /// How many strips and boxes [`Self::through`] tried: what the test of
    /// a voice in a crowd of lines reads. Test builds only.
    #[cfg(test)]
    pub(crate) tried: std::cell::Cell<usize>,
}

impl WholeLines {
    /// Set where the line `id` is: `boxes`, none for one not drawn whole.
    /// Adds to `changed` the box round what it has in each cell where that
    /// is not what it had, and round what it had. O(its boxes, and its old
    /// and new cells).
    pub(crate) fn set(&mut self, id: NodeId, boxes: &[Rect], changed: &mut Vec<Rect>) {
        let mut here: FxHashMap<Cell, Strip> = FxHashMap::default();
        let mut large: Option<Strip> = None;
        let strip = |b: &Rect| Strip {
            round: *b,
            boxes: vec![*b],
        };
        for b in boxes {
            match cells(*b) {
                Some(((x0, y0), (x1, y1))) => {
                    for x in x0..=x1 {
                        for y in y0..=y1 {
                            here.entry((x, y))
                                .and_modify(|s| s.add(*b))
                                .or_insert_with(|| strip(b));
                        }
                    }
                }
                None => match &mut large {
                    Some(s) => s.add(*b),
                    None => large = Some(strip(b)),
                },
            }
        }
        for cell in self.of.remove(&id).unwrap_or_default() {
            if here.contains_key(&cell) {
                continue;
            }
            if let Some(lines) = self.cells.get_mut(&cell) {
                changed.extend(lines.remove(&id).map(|was| was.round));
                if lines.is_empty() {
                    self.cells.remove(&cell);
                }
            }
        }
        if !here.is_empty() {
            self.of.insert(id, here.keys().copied().collect());
        }
        let mut settle = |was: Option<Strip>, now: Option<&Strip>| {
            if was.as_ref() != now {
                changed.extend(was.iter().chain(now).map(|s| s.round));
            }
        };
        for (cell, now) in here {
            let lines = self.cells.entry(cell).or_default();
            settle(lines.get(&id).cloned(), Some(&now));
            lines.insert(id, now);
        }
        settle(self.large.remove(&id), large.as_ref());
        if let Some(large) = large {
            self.large.insert(id, large);
        }
    }

    /// Whether a line runs through `text`; and how many boxes the strips
    /// that meet it hold, which is what a search is charged for asking: by
    /// what lies at the text alone, so a change anywhere else charges it
    /// nothing. O(the lines in the text's cells, and those boxes); a text
    /// of more cells than hold a line scans those instead.
    pub(crate) fn through(&self, text: Rect) -> (bool, usize) {
        let (mut met, mut held) = (false, 0);
        let mut ask = |strip: &Strip| {
            #[cfg(test)]
            self.tried.set(self.tried.get() + 1);
            if meet(&strip.round, &text) {
                held += strip.boxes.len();
                #[cfg(test)]
                self.tried
                    .set(self.tried.get() + if met { 0 } else { strip.boxes.len() });
                met = met || strip.boxes.iter().any(|b| meet(b, &text));
            }
        };
        self.large.values().for_each(&mut ask);
        let Some((low, high)) = span(text) else {
            return (met, held);
        };
        if cell_count(low, high) <= self.cells.len() as u64 {
            for x in low.0..=high.0 {
                for y in low.1..=high.1 {
                    let lines = self.cells.get(&(x, y)).into_iter();
                    lines.flat_map(|l| l.values()).for_each(&mut ask);
                }
            }
        } else {
            let within = |c: &Cell| (low.0..=high.0).contains(&c.0) && (low.1..=high.1).contains(&c.1);
            let near = self.cells.iter().filter(|(c, _)| within(c));
            near.flat_map(|(_, l)| l.values()).for_each(&mut ask);
        }
        (met, held)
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
        for (id, cells) in &self.of {
            let holds = |c: &Cell| self.cells.get(c).is_some_and(|l| l.contains_key(id));
            if !cells.iter().all(holds) {
                return Err(format!("{id:?} is not in every cell it is said to be in"));
            }
        }
        let held: usize = self.cells.values().map(FxHashMap::len).sum();
        if held != self.of.values().map(Vec::len).sum::<usize>() {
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
        let (shaped, placed) = match run.shaped() {
            RunShape::Box(label) => {
                let text = label.text_box();
                boxes.extend(text.map(|t| Rect::new(run.origin() + t.origin, t.size)));
                continue;
            }
            RunShape::Path { run, placed } => (run, placed),
        };
        let mut last: Option<Rect> = None;
        for ink in placed.glyphs.iter().filter_map(|g| glyph_ink(shaped, g)) {
            if let Some(last) = last {
                let (from, way) = (last.center(), ink.center() - last.center());
                let steps = (way.length() / points.max(1.0)).ceil();
                if steps <= STEPS {
                    let at = |i: f32| Rect::new(from + way * (i / steps.max(1.0)), glam::Vec2::ZERO);
                    boxes.extend((0..steps as u32).map(|i| at(i as f32).union(&at(i as f32 + 1.0))));
                }
            }
            boxes.push(ink);
            last = Some(ink);
        }
    }
    boxes
}
