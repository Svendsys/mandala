// SPDX-License-Identifier: MPL-2.0

//! The lines of a map, each a piece of source set along its whole way.
//!
//! How much of a text a path holds depends on every bend of it and on the
//! face of its letters, so nothing is guessed: the map is laid out as the
//! app lays it out, each line is asked how far its text came, and the text
//! is cut there, at a whole token. Where no cut of it fills its path, its
//! letters are set a little larger or smaller, and a text too short even so
//! is set between spaces, which leave its path no room to say it again.

use baumhard::arena::NodeId;
use baumhard::document::element::{DocElement, SpanData};
use baumhard::document::format::file;
use baumhard::document::ids::{Document, NodeIdent};
use baumhard::document::mutation::compose::replace_spans;
use baumhard::document::values::FontSize;
use baumhard::document::writer::{ChangeSource, EditRequest};
use baumhard::flow::{chain_point, Curve, PlacedGlyph, ShapedRun, LINE_HEIGHT_FACTOR};
use baumhard::font::fonts::{glyph_outline_ink, init, FontSystemLease};
use baumhard::font::{LayoutGlyph, SwashCache};
use baumhard::gfx_structs::run::RunShape;
use baumhard::glam::Vec2;
use baumhard::projection::{GlyphLayers, Projector};
use serde_json::{json, Value};
use std::collections::BTreeSet;

use super::compose::{advance, FONT};

/// How often a line is laid out at the most.
const ROUNDS: usize = 40;

/// The part of its path that a line covers: as it stands, and were it opened
/// no further than [`OPENED`].
pub type Covers = [f64; 2];

/// How much of its path a line has to cover, from its first letter to its
/// last, to be a full one: of what words have room on, for a frame at an
/// end of it keeps its rings clear of them.
pub const FULL: f64 = 0.9;

/// How much of its path the line to a leaf has to cover: with less it floats
/// between the two it joins, and another leaf is drawn in place of it where
/// there is one.
pub const LEAST: f64 = 0.75;

/// The steps that the letters of a line grow and shrink by where no end of
/// its source fills its path, how far they may, and how near to each other
/// a size too small and one too large are left. Where they have grown by more
/// than `GROWN`, the next longer text in letters a little smaller is tried as
/// well, and the one whose letters are nearer to the size asked for is taken.
const STEP: f64 = 1.04;
pub const SCALES: (f64, f64) = (0.78, 1.25);
const NEAR: f64 = 1.012;
const GROWN: f64 = 1.08;

/// How much further apart than in running text the letters of a full line
/// stand at the most, in shares of their size. The engine opens a line for
/// its words to end where its path does, up to three times as far; one that
/// it opens further than this is too short, so that no line looks loose
/// beside another.
const OPENED: f64 = 0.05;

/// What the engine keeps between two letters one above the other, and a
/// little, in shares of their size.
const STACKED: f32 = 0.165;

/// A line of the map being written.
pub struct Line {
    /// Where its connector or link stands in the map.
    pub at: String,
    /// The node it hangs from or leaves, and whether it is that node's link.
    pub node: u32,
    pub link: bool,
    /// The pieces of source it is made of, in their order: as much of them
    /// as the line has room for is what it says. The first is never left
    /// out for the next but where it is `spare`.
    pub source: Vec<String>,
    pub spare: bool,
    /// The size of its letters.
    pub size: f64,
}

impl Line {
    /// The size of its letters set `scale` times as large, as a map says it.
    fn sized(&self, scale: f64) -> f64 {
        (self.size * scale * 10.0).round() / 10.0
    }
}

/// How the text of a line came out where it was laid.
struct Laid {
    /// How far into its text it came, in bytes.
    reach: usize,
    /// How far along its path its last letter lies from its first.
    covers: f64,
    /// How much of that is its letters standing further apart than
    /// [`OPENED`].
    loose: f64,
    came: Came,
}

#[derive(Clone, Copy, PartialEq)]
enum Came {
    /// Not a word of it did.
    Not,
    /// Once and whole.
    Once,
    /// Once, from its first word on, but not to its last.
    Part,
    /// From some other word on: it is a little too long.
    Turned,
    /// So often: it is too short.
    Again(usize),
}

/// What has been found out about a line so far.
struct Cut {
    /// What its source is made of, and that as one text.
    pieces: Vec<String>,
    source: String,
    /// Whether its first piece may be left out.
    spare: bool,
    /// Where its source may end, and how good an end each is.
    ends: Vec<(usize, usize)>,
    /// How many bytes of the source, and how many spaces, its path holds,
    /// as far as can be told before they are laid.
    room: f64,
    spaces: f64,
    /// How much of its path words cover that are repeated along all of it,
    /// or the most that was seen covered.
    most: f64,
    /// How much of the source it says.
    says: usize,
    /// The most of the source that was found too short, and the least that
    /// was found too long.
    short: usize,
    long: usize,
    /// The longest text found too short with any of its pieces, and the
    /// shortest found too long.
    under: String,
    over: String,
    way: Way,
    /// How many times as large as asked for its letters are, and the
    /// largest found too small and the least found too large for what it
    /// says.
    scale: f64,
    small: f64,
    large: f64,
    /// How many spaces stand at either end.
    air: usize,
    /// What came out once and whole and covered the most of its path: how
    /// much, in letters how many times as large, and the text.
    best: Option<(Covers, f64, String)>,
    /// How much of its path it covers, if it says once and whole what it
    /// says: as it stands, and were it opened no further than [`OPENED`].
    covers: Option<Covers>,
    done: bool,
    /// Whether that is laid out as well, for the lines beside it to run as
    /// they will, and whether it is cut a second time, as they run so.
    laid: bool,
    again: bool,
}

/// What is being tried for a line.
#[derive(Clone, Copy, PartialEq)]
enum Way {
    /// Other ends of its source.
    Ends,
    /// The longest text found too short, in larger letters.
    Larger,
    /// The shortest found too long, in smaller ones.
    Smaller,
    /// Air about the longest found too short.
    Air,
}

impl Cut {
    fn new(line: &Line, room: f64, spaces: f64, most: f64) -> Cut {
        let mut cut = Cut {
            pieces: line.source.clone(),
            source: String::new(),
            spare: line.spare,
            ends: Vec::new(),
            room,
            spaces,
            most,
            says: 0,
            short: 0,
            long: 0,
            under: String::new(),
            over: String::new(),
            way: Way::Ends,
            scale: 1.0,
            small: 1.0,
            large: 1.0,
            air: 0,
            best: None,
            covers: None,
            done: false,
            laid: false,
            again: false,
        };
        cut.begin(room);
        cut
    }

    /// Begin with its pieces as they are now, and with as much of them as
    /// its path may have `room` for.
    fn begin(&mut self, room: f64) {
        self.source = self.pieces.join(" ");
        self.ends = ends(&self.source);
        (self.short, self.long) = (0, self.source.len() + 1);
        let says = self.end(room as usize).or(self.end(self.source.len()));
        self.says = says.unwrap_or(0);
        self.done = self.says == 0;
    }

    /// The best end of a text of no more than `most` bytes, of those not
    /// tried yet: one that closes a clause where one is near, or else a word.
    /// One that only begins something is taken where there is no more to say.
    fn end(&self, most: usize) -> Option<usize> {
        let most = most.min(self.long.saturating_sub(1));
        let last = |level: usize| {
            let fits = self
                .ends
                .iter()
                .filter(|(end, good)| (self.short + 1..=most).contains(end) && *good >= level);
            fits.map(|(end, _)| *end).max()
        };
        let near = |end: &usize, share: f64| *end as f64 >= share * most as f64;
        last(3)
            .filter(|end| near(end, 0.8))
            .or(last(2).filter(|end| near(end, 0.75)))
            .or(last(1))
            .or(last(0).filter(|_| self.short == 0 && !(self.spare && self.pieces.len() > 1)))
    }

    /// Take the next end between what was too short and what was too long,
    /// one of at most `most` bytes where there is one.
    fn next(&mut self, most: usize) {
        let middle = (self.short + self.long) / 2;
        let least = || {
            let mut ends = self
                .ends
                .iter()
                .filter(|(_, good)| *good > 0)
                .map(|(end, _)| *end);
            ends.find(|end| (self.short + 1..self.long).contains(end))
        };
        match self.end(most).or_else(|| self.end(middle)).or_else(least) {
            Some(end) => self.says = end,
            None => self.stuck(),
        }
    }

    /// No end of its source fills its path: go on without the piece that is
    /// too long for what is left of it, or else with larger letters.
    fn stuck(&mut self) {
        if self.short > self.under.len() {
            self.under = self.source[..self.short].to_string();
        }
        if let Some(over) = self.source.get(..self.long) {
            if self.over.is_empty() || over.len() < self.over.len() {
                self.over = over.to_string();
            }
        }
        let mut until = 0;
        let long = self.pieces.iter().position(|piece| {
            until += piece.len() + 1;
            until > self.short + 1
        });
        // Of a piece of more than one statement, those that fit stay.
        let begun = long.and_then(|at| {
            let before: usize = self.pieces[..at].iter().map(|piece| piece.len() + 1).sum();
            let piece = &self.pieces[at];
            let whole = |end: &usize| piece[..*end].ends_with(';') && before + end <= self.short;
            let most = ends(piece).into_iter().map(|(end, _)| end).filter(whole).max();
            most.filter(|end| *end < piece.len()).map(|end| (at, end))
        });
        if let Some((at, end)) = begun {
            let rest = self.pieces[at].split_off(end);
            self.pieces.insert(at + 1, rest.trim_start().to_string());
        }
        let long = begun.map(|(at, _)| at + 1).or(long);
        let Some(at) = long.filter(|at| *at > 0 || self.spare) else {
            return self.turn(Way::Larger);
        };
        // And without those after it whose first end lies as far.
        let before: usize = self.pieces[..at].iter().map(|piece| piece.len() + 1).sum();
        let (long, mut first) = (self.long, true);
        let fits = |piece: &String| {
            let end = ends(piece).into_iter().find(|(_, good)| *good > 0);
            end.is_some_and(|(end, _)| before + end < long)
        };
        let rest = self.pieces.split_off(at).into_iter();
        let rest = rest.skip_while(|piece| std::mem::take(&mut first) || !fits(piece));
        self.pieces.extend(rest);
        if self.pieces.len() > at {
            let room = 1.3 * self.under.len() as f64;
            self.begin(room.max(self.room));
        } else {
            self.turn(Way::Larger);
        }
    }

    /// Go over to `way`, or to the next one that there is a text for.
    fn turn(&mut self, way: Way) {
        if let Some((covers, scale, text)) = self.best.take_if(|_| way == Way::Air) {
            (self.says, self.source) = (text.len(), text);
            (self.covers, self.scale, self.done) = (Some(covers), scale, true);
            return;
        }
        let text = if way == Way::Smaller {
            &self.over
        } else {
            &self.under
        };
        self.way = way;
        match way {
            _ if !text.is_empty() => {
                self.source = text.clone();
                self.says = self.source.len();
                (self.scale, self.small, self.large, self.air) = match way {
                    Way::Smaller => (1.0 / STEP, 0.0, 1.0, 0),
                    Way::Air => (self.scale, 0.0, 0.0, 1),
                    _ => (STEP, 1.0, f64::MAX, 0),
                };
            }
            Way::Larger => self.turn(Way::Smaller),
            Way::Smaller => self.turn(Way::Air),
            _ => self.done = true,
        }
    }

    /// Try the next size between those too small and those too large.
    fn resize(&mut self) {
        let next = match (self.small, self.large) {
            (0.0, large) => large / STEP,
            (small, f64::MAX) if small < SCALES.1 => (small * STEP).min(SCALES.1),
            (small, large) if large < f64::MAX && large / small > NEAR => (small * large).sqrt(),
            _ => 0.0,
        };
        match self.way {
            _ if next > SCALES.0 => self.scale = next,
            Way::Larger => self.turn(Way::Smaller),
            _ => {
                self.scale = if self.under.is_empty() { 1.0 } else { SCALES.1 };
                self.turn(Way::Air);
            }
        }
    }

    /// Take in how the line came out.
    fn learn(&mut self, laid: &Laid) {
        self.most = self.most.max(laid.covers);
        let covers = [0.0, laid.loose].map(|loose| (laid.covers - loose) / self.most.max(1.0));
        let short = match laid.came {
            Came::Once if self.way == Way::Air => {
                // Twice as much air where that too leaves every word its
                // place, for a path a little longer to hold none twice.
                self.done = self.covers.replace(covers).is_some();
                if !self.done {
                    (self.small, self.air) = (self.air as f64, 2 * self.air);
                }
                return;
            }
            Came::Once if covers[1] >= FULL && laid.loose == 0.0 => {
                // Much larger letters, where a text too long may do with
                // letters a little smaller: the nearer size is taken.
                let larger = self.best.as_ref().filter(|(covers, ..)| covers[1] >= FULL);
                let nearer = larger.is_some_and(|(_, scale, _)| scale * self.scale < 1.0);
                if nearer {
                    return self.turn(Way::Air);
                }
                if self.way == Way::Larger && self.scale > GROWN {
                    self.best = Some((covers, self.scale, self.source[..self.says].to_string()));
                    return self.turn(Way::Smaller);
                }
                (self.covers, self.done) = (Some(covers), true);
                return;
            }
            Came::Once => {
                // Full as it stands before all, and then the least open.
                let worth = |covers: &Covers| (covers[0] >= FULL, covers[1]);
                if self
                    .best
                    .as_ref()
                    .is_none_or(|(most, ..)| worth(&covers) > worth(most))
                {
                    self.best = Some((covers, self.scale, self.source[..self.says].to_string()));
                }
                true
            }
            Came::Again(_) => true,
            _ => false,
        };
        match self.way {
            Way::Ends if short => {
                let times = if let Came::Again(times) = laid.came {
                    times
                } else {
                    1
                };
                self.short = self.says;
                self.next(self.says * (times + 1) / 2 + 1);
            }
            Way::Ends => {
                self.long = self.says;
                self.next(match laid.came {
                    Came::Part => laid.reach,
                    Came::Turned => self.says - 1,
                    _ => (1.3 * self.room) as usize,
                });
            }
            // The air stands between it and its next words: enough of it
            // leaves them no place, and too much some of its own.
            Way::Air if self.covers.is_some() => (self.air, self.done) = (self.small as usize, true),
            Way::Air => {
                let bound = if short { &mut self.small } else { &mut self.large };
                *bound = self.air as f64;
                self.air = match (self.small, self.large) {
                    (small, 0.0) => 2 * small as usize,
                    (small, large) => ((small + large) / 2.0) as usize,
                };
                self.done = self.air as f64 <= self.small || self.air as f64 > 4.0 * self.spaces;
            }
            Way::Larger | Way::Smaller => {
                let bound = if short { &mut self.small } else { &mut self.large };
                *bound = self.scale;
                self.resize();
            }
        }
    }

    /// What it says, with its air, and without a comma at its end, which lies
    /// so low that it would stand nearer a node than any letter, and off the
    /// middle of its side. Another mark that it ends with has a space after
    /// it: without one the engine takes the mark for what parts two copies of
    /// the text, and draws it in none that stands alone.
    fn text(&self) -> String {
        let (air, says) = (" ".repeat(self.air), &self.source[..self.says]);
        let says = says.trim_end_matches(',');
        let mark = self.air == 0 && says.ends_with(|end: char| !end.is_alphanumeric());
        format!("{air}{says}{}{air}", if mark { " " } else { "" })
    }
}

/// Write the texts of `lines` into `map`, a file's tree, and return the
/// document of it and how much of its path each line covers, as it stands and
/// were it opened no further than [`OPENED`]: none where it did not come out
/// whole.
///
/// Cost: the whole map is laid out once, for the course of each line, and
/// after that each line alone, as often as its text has to be cut again:
/// [`ROUNDS`] times at the most. So it grows with the map and with the
/// letters on its lines, and not with the one times the other.
pub fn write(map: &mut Value, lines: &[Line]) -> Result<(Document, Vec<Covers>), String> {
    for line in lines {
        let source = line.source.first().map_or("", |piece| piece.as_str());
        set(map, line, &source[..token(source).unwrap_or(0)], 1.0);
    }
    let load = |map: &Value| file::load("the map drawn", map.to_string().as_bytes());
    let mut document = load(map)?;
    document.set_history_limit(0);
    init();
    let mut layers = GlyphLayers::new();
    let mut fonts = FontSystemLease::new("maptool::from_source");
    let mut projector = Projector::project_full(&document, &mut layers, &mut fonts);
    #[cfg(test)]
    baumhard::util::test_faces::hold_layers(&layers, &mut fonts);
    drop(fonts);
    let paths: Vec<Option<NodeId>> = lines.iter().map(|line| path(&document, line)).collect();
    let started = lines.iter().zip(&paths);
    let started = started.map(|(line, path)| begin(&projector, line, *path));
    let mut cuts: Vec<Cut> = started.collect();
    for _ in 0..ROUNDS {
        let mut steps = Vec::new();
        for ((line, cut), path) in lines.iter().zip(&cuts).zip(&paths) {
            if let (false, Some(path)) = (cut.laid, path) {
                let mut spans = document.children(*path);
                let span = spans.find_map(|child| match document.get(child) {
                    Some(DocElement::Span(span)) => Some(span.clone()),
                    _ => None,
                });
                let Some(span) = span else { continue };
                let mut span = SpanData {
                    text: cut.text(),
                    ..span
                };
                span.style.size = Some(FontSize::Pt(line.sized(cut.scale) as f32));
                let spans = [span];
                steps.extend(replace_spans(&document, &[*path], &spans).map_err(|e| e.to_string())?);
            }
        }
        if steps.is_empty() {
            // As one line is cut, those that share a side with it may move,
            // and hold less than they did.
            let mut moved = false;
            for ((line, cut), path) in lines.iter().zip(&mut cuts).zip(&paths) {
                let laid = path.and_then(|path| came(&projector, path, line.sized(cut.scale)));
                let holds = laid.is_some_and(|laid| laid.came == Came::Once);
                if cut.covers.is_none() || holds {
                    continue;
                }
                if cut.again {
                    cut.covers = None;
                } else {
                    let most = cut.most;
                    *cut = begin(&projector, line, *path);
                    (cut.again, cut.most, moved) = (true, most, true);
                }
            }
            if !moved {
                break;
            }
            continue;
        }
        let request = EditRequest::new(steps, "cut the lines");
        document
            .apply(request, ChangeSource::Action)
            .map_err(|e| e.to_string())?;
        let changes = document.take_changes();
        let mut fonts = FontSystemLease::new("maptool::from_source");
        projector.update(&document, &changes, &mut layers, &mut fonts);
        #[cfg(test)]
        baumhard::util::test_faces::hold_layers(&layers, &mut fonts);
        drop(fonts);
        for ((line, cut), path) in lines.iter().zip(&mut cuts).zip(&paths) {
            if cut.done {
                cut.laid = true;
                continue;
            }
            match path.and_then(|path| came(&projector, path, line.sized(cut.scale))) {
                Some(laid) => cut.learn(&laid),
                None => cut.done = true,
            }
        }
    }
    for (line, cut) in lines.iter().zip(&cuts) {
        set(map, line, &cut.text(), cut.scale);
    }
    Ok((
        load(map)?,
        cuts.iter().map(|cut| cut.covers.unwrap_or_default()).collect(),
    ))
}

/// The first cut of `line`, whose path is laid out as `path`: as much of its
/// source as that path may have room for.
fn begin(projector: &Projector, line: &Line, path: Option<NodeId>) -> Cut {
    let course = path.and_then(|path| projector.curve(path)).map(course);
    let held = |wide: f64| {
        course
            .as_ref()
            .map_or(0.0, |course| held(course, wide, line.size))
    };
    let some: String = line.source.join(" ").chars().take(120).collect();
    let long = some.chars().count().max(1) as f64;
    let bytes = some.len() as f64 / long;
    let room = held(advance(&some, line.size) / long) * bytes;
    let most = path.and_then(|path| came(projector, path, line.size));
    let most = most.map_or(0.0, |laid| laid.covers);
    Cut::new(line, room, held(advance(" ", line.size)), most)
}

/// Give `line` its `text`, in letters `scale` times its size.
fn set(map: &mut Value, line: &Line, text: &str, scale: f64) {
    if let Some(path) = map.pointer_mut(&line.at) {
        path["fit"] = json!("repeat");
        path["size"] = json!(line.sized(scale));
        path["spans"] = json!([{ "text": text, "font": FONT }]);
    }
}

/// The connector or the link that `line` is.
fn path(document: &Document, line: &Line) -> Option<NodeId> {
    let node = document.node_by_ident(NodeIdent(line.node))?;
    document.children(node).find(|child| {
        matches!(
            (document.get(*child), line.link),
            (Some(DocElement::Connector(_)), false) | (Some(DocElement::Link(_)), true)
        )
    })
}

/// How far the text on `path`, in letters of `size`, came. O(its letters).
fn came(projector: &Projector, path: NodeId, size: f64) -> Option<Laid> {
    let RunShape::Path { run, placed } = projector.laid(path)?.shaped() else {
        return None;
    };
    // Each letter of the text that is drawn, and where in it it ends.
    let text = run.buffer.layout_runs().next().map_or("", |line| line.text);
    let ends: Vec<Option<usize>> = run
        .layout_glyphs()
        .map(|glyph| {
            text.get(glyph.start..glyph.end)
                .filter(|letter| !letter.trim().is_empty())
                .map(|_| glyph.end)
        })
        .collect();
    let came: Vec<usize> = placed
        .glyphs
        .iter()
        .filter_map(|glyph| *ends.get(glyph.glyph as usize)?)
        .collect();
    let (all, each) = (
        ends.iter().flatten().count(),
        came.iter().collect::<BTreeSet<_>>().len(),
    );
    let course = course(projector.curve(path)?);
    let glyphs: Vec<_> = run.layout_glyphs().collect();
    let stands = |place: &PlacedGlyph| {
        let wide = glyphs.get(place.glyph as usize).map_or(0.0, |glyph| glyph.w);
        let middle = place.pos + Vec2::new(wide, size as f32 * LINE_HEIGHT_FACTOR) / 2.0;
        let apart = |point: &&(Vec2, f64)| point.0.distance_squared(middle);
        let near = course.iter().min_by(|a, b| apart(a).total_cmp(&apart(b)));
        near.map_or(0.0, |(_, far)| *far)
    };
    let drawn: Vec<_> = placed
        .glyphs
        .iter()
        .filter(|glyph| matches!(ends.get(glyph.glyph as usize), Some(Some(_))))
        .collect();
    let covers = match (drawn.first(), drawn.last()) {
        (Some(first), Some(last)) => (stands(last) - stands(first)).abs() + 0.6 * size,
        _ => 0.0,
    };
    let loose = (opened(run, &drawn) - OPENED * size).max(0.0) * each as f64;
    let reach = came.iter().copied().max().unwrap_or(0);
    Some(Laid {
        covers,
        loose,
        reach,
        came: match came.first() {
            None => Came::Not,
            Some(_) if each < came.len() => Came::Again(came.len().div_ceil(each)),
            first if first != ends.iter().flatten().next() || !came.is_sorted() => Came::Turned,
            _ if each < all => Came::Part,
            _ => Came::Once,
        },
    })
}

/// How much further apart than in running text the middle two letters of
/// `placed` stand, of those of one word. Two that stand one above the other
/// are never nearer than [`STACKED`], so up to that they tell nothing.
/// O(its letters).
fn opened(run: &ShapedRun, placed: &[&PlacedGlyph]) -> f64 {
    let (mut fonts, mut cache) = (FontSystemLease::new("maptool::from_source"), SwashCache::new());
    let glyphs: Vec<_> = run.layout_glyphs().collect();
    let mut ink = |glyph: &LayoutGlyph| glyph_outline_ink(fonts.fonts(), &mut cache, glyph);
    let inks: Vec<_> = glyphs.iter().map(|glyph| ink(glyph)).collect();
    let middle = |mut gaps: Vec<f32>| {
        gaps.sort_by(f32::total_cmp);
        gaps.get(gaps.len() / 2).copied()
    };
    let inked = |at: usize| Some((inks.get(at).copied()??, glyphs[at]));
    let own = (1..glyphs.len()).filter_map(|at| {
        let ((a, one), (b, two)) = (inked(at - 1)?, inked(at)?);
        Some(two.x + b.0.x - one.x - a.1.x)
    });
    let own = middle(own.collect()).unwrap_or(0.0);
    let gaps = placed.windows(2).filter_map(|two| {
        let (at, to) = (two[0].glyph as usize, two[1].glyph as usize);
        let (((low, high), glyph), ((least, most), _)) = (inked(at)?, inked(to)?);
        let gap = (two[1].pos + least - two[0].pos - high).max(two[0].pos + low - two[1].pos - most);
        let tells = gap.x >= gap.y || gap.y > STACKED * glyph.font_size;
        (at.abs_diff(to) == 1).then_some(if tells { gap.max_element() } else { own })
    });
    f64::from(middle(gaps.collect()).unwrap_or(own) - own)
}

/// The course of `path`: its points, and how far along it each lies.
fn course(path: &[Curve]) -> Vec<(Vec2, f64)> {
    const PARTS: usize = 256;
    let mut long = 0.0;
    let mut course: Vec<(Vec2, f64)> = Vec::new();
    for point in (0..=PARTS).filter_map(|at| chain_point(path, at as f32 / PARTS as f32)) {
        long += course
            .last()
            .map_or(0.0, |(last, _)| f64::from(last.distance(point)));
        course.push((point, long));
    }
    course
}

/// How many letters as wide as `wide` a path of this `course` holds at
/// `size`: an upright letter takes of it what it is wide or tall, by its
/// slope.
fn held(course: &[(Vec2, f64)], wide: f64, size: f64) -> f64 {
    let tall = size * f64::from(LINE_HEIGHT_FACTOR);
    let part = |two: &[(Vec2, f64)]| {
        let (way, far) = ((two[1].0 - two[0].0).abs(), two[1].1 - two[0].1);
        far * far / (f64::from(way.x) * wide + f64::from(way.y) * tall).max(1e-6)
    };
    course.windows(2).map(part).sum()
}

/// Where `text` may be cut, and how good an end each token of it makes: 3
/// where it closes a clause, 2 where it is a word, 1 for any other and for
/// a word that goes on, and 0 where it only begins something. None is at a
/// mark that stands alone: a line takes one at the end of its text for what
/// parts two copies of it, and sets it before the first word.
///
/// Costs: one pass over `text`, no further than the token that passes
/// [`MOST_TEXT`].
fn ends(text: &str) -> Vec<(usize, usize)> {
    let mut ends = Vec::new();
    let mut at = 0;
    // Whether anything since the last blank is a letter or a digit.
    let mut says = false;
    while let Some(first) = text[at..].chars().next().filter(|_| at < MOST_TEXT) {
        let rest = &text[at..];
        let Some(long) = token(rest) else { break };
        at += long;
        let last = rest[..long].rsplit(char::is_whitespace).next().unwrap_or("");
        says = (says && last.len() == long) || last.contains(char::is_alphanumeric);
        let next = text[at..].trim_start().chars().next();
        let level = match first {
            _ if first.is_whitespace() => continue,
            _ if !says => continue,
            ',' | ';' | ')' | '}' | '>' | ']' => 3,
            _ if first == '=' || next == Some('=') || OPENERS.contains(&&rest[..long]) => 0,
            // What follows belongs to it.
            _ if matches!(next, Some(':' | '(' | '<' | '!' | '.')) => 1,
            '"' | '\'' | '_' => 2,
            _ if first.is_alphanumeric() => 2,
            _ => 1,
        };
        ends.push((at, level));
    }
    ends
}

/// How much of a text [`ends`] looks at, in bytes: more than any line has
/// room for.
const MOST_TEXT: usize = 8192;

/// The words that only begin something.
const OPENERS: [&str; 20] = [
    "as", "async", "const", "dyn", "else", "enum", "fn", "for", "if", "impl", "in", "let", "match", "mod",
    "mut", "pub", "struct", "trait", "use", "where",
];

/// How long the token at the head of `text` is, or nothing where a literal
/// has no end.
fn token(text: &str) -> Option<usize> {
    let run = |fits: &dyn Fn(char) -> bool| text.find(|letter: char| !fits(letter)).unwrap_or(text.len());
    let word = |letter: char| letter.is_alphanumeric() || letter == '_';
    let first = text.chars().next()?;
    if first.is_whitespace() {
        return Some(run(&char::is_whitespace));
    }
    // A text in quotes, raw or not, is one token.
    let head = run(&|letter| matches!(letter, 'r' | 'b' | 'c'));
    // Only a raw one has marks; they are not counted again at each `#`.
    let marks = match text[..head].ends_with('r') {
        true => text[head..].len() - text[head..].trim_start_matches('#').len(),
        false => 0,
    };
    let open = head + marks;
    if head <= 2 && text[open..].starts_with('"') {
        if text[..head].ends_with('r') {
            let close = format!("\"{}", "#".repeat(marks));
            return text[open + 1..]
                .find(&close)
                .map(|end| open + 1 + end + close.len());
        }
        let mut skip = false;
        let end = text[open + 1..].char_indices().find(|(_, letter)| {
            let ends = *letter == '"' && !skip;
            skip = *letter == '\\' && !skip;
            ends
        });
        return end.map(|(end, _)| open + 1 + end + 1);
    }
    if first == '\'' {
        let mut letters = text.char_indices().skip(1);
        let (_, letter) = letters.next()?;
        if letter == '\\' {
            let past = 2 + letters.next()?.1.len_utf8();
            return text[past..].find('\'').map(|end| past + end + 1);
        }
        return match letters.next() {
            Some((at, '\'')) => Some(at + 1),
            _ => Some(1 + text[1..].find(|letter| !word(letter)).unwrap_or(text.len() - 1)),
        };
    }
    if word(first) {
        return Some(run(&word));
    }
    let two = ["->", "=>", "::", "&&", "||", "==", "!=", "<=", ">=", ".."];
    Some(
        two.iter()
            .find(|two| text.starts_with(**two))
            .map_or(first.len_utf8(), |two| two.len()),
    )
}

#[cfg(test)]
mod tests {
    use super::{ends, MOST_TEXT};

    /// What a name is set to follows its `=`: a cut at either only begins.
    #[test]
    fn test_ends_before_a_value_only_begin() {
        let text = "seed = {path=\"./seed\"}";
        let ends = ends(text);
        let ends: Vec<_> = ends.iter().map(|(end, good)| (&text[..*end], *good)).collect();
        assert_eq!(
            ends,
            [
                ("seed", 0),
                ("seed = {path", 0),
                ("seed = {path=", 0),
                ("seed = {path=\"./seed\"", 2),
                (text, 3),
            ]
        );
    }

    /// A text without a blank is gone over once, and no further than a line
    /// can take. The token that passes the bound is whole.
    #[test]
    fn test_ends_of_a_long_text_without_a_blank() {
        let long = "a+".repeat(MOST_TEXT / 4);
        let most = ends(&long);
        assert_eq!(most.len(), long.len(), "each token of it is an end");
        let longer = "abc+".repeat(MOST_TEXT * 64);
        let (last, _) = *ends(&longer).last().expect("it has ends");
        assert_eq!(last, MOST_TEXT);
        let word = format!("{}{}", "+a".repeat(MOST_TEXT / 2 - 1), "b".repeat(MOST_TEXT));
        assert_eq!(ends(&word).last().expect("it has ends").0, word.len());
        // Nothing but marks says nothing.
        assert_eq!(ends(&"#".repeat(MOST_TEXT * 64)), []);
    }
}
