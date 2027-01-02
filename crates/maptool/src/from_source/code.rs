// SPDX-License-Identifier: MPL-2.0

//! The lines of a map, each a piece of source set along its whole way.
//!
//! How much of a text a path holds depends on every bend of it and on the
//! face of its letters, so nothing is guessed: the map is laid out as the
//! app lays it out, each line is asked how far its text came, and the text
//! is cut there, at a whole token. A text too short for its path stands in
//! the middle of it, once, and the rest of the path is air.

use baumhard::document::element::DocElement;
use baumhard::document::format::file;
use baumhard::document::ids::{Document, NodeIdent};
use baumhard::flow::{chain_point, Curve, LINE_HEIGHT_FACTOR};
use baumhard::font::fonts::{init, FontSystemLease};
use baumhard::gfx_structs::run::RunShape;
use baumhard::glam::Vec2;
use baumhard::projection::{GlyphLayers, Projector};
use serde_json::{json, Value};
use std::collections::BTreeSet;

use super::compose::{advance, FONT};

/// How often the lines are laid out at the most.
const ROUNDS: usize = 16;
/// The most of a source that is tried, in bytes: no line holds as much.
const MOST: usize = 500;

/// A line of the map being written.
pub struct Line {
    /// Where its connector or link stands in the map.
    pub at: String,
    /// The node it hangs from or leaves, and whether it is that node's link.
    pub node: u32,
    pub link: bool,
    /// The source it is made of: as much of it as the line has room for is
    /// what it says.
    pub source: String,
    /// The size of its letters.
    pub size: f64,
}

/// What of a line was laid out.
struct Laid {
    /// How far into its text it came, in bytes.
    reach: usize,
    /// How its text came out.
    came: Came,
    /// How much of the path its text takes, as far as can be told before
    /// it is laid.
    full: f64,
    /// How many spaces the path would hold.
    spaces: f64,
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
    /// Once and again: it is too short.
    Again,
}

/// What has been found out about a line so far.
struct Cut {
    /// Where its source may end, and how good an end each is.
    ends: Vec<(usize, usize)>,
    /// How much of the source it says.
    says: usize,
    /// The most of the source that was found too short, and the least that
    /// was found too long.
    short: usize,
    long: usize,
    /// How many spaces stand at either end.
    air: usize,
    done: bool,
}

impl Cut {
    fn new(source: &str) -> Cut {
        let ends = ends(source);
        let most = MOST.min(source.len());
        let mut cut = Cut {
            ends,
            says: 0,
            short: 0,
            long: most + 1,
            air: 0,
            done: false,
        };
        cut.says = cut.end(most).unwrap_or(0);
        cut
    }

    /// The best end of a text of no more than `most` bytes, of those not
    /// tried yet: one that closes a clause where one is near, or else a word.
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
            .filter(|end| near(end, 0.86))
            .or(last(2).filter(|end| near(end, 0.75)))
            .or(last(1))
            .or(last(0).filter(|_| self.short == 0))
    }

    /// Say less, or what was too short with air about it, or be done.
    fn less(&mut self, most: usize) {
        self.long = self.says;
        match self.end(most).or(self.end(self.long)) {
            Some(end) => self.says = end,
            None if self.short > 0 => (self.says, self.air) = (self.short, 1),
            None => self.done = true,
        }
    }

    /// Take in how the line came out.
    fn learn(&mut self, laid: &Laid) {
        match (laid.came, self.air) {
            (Came::Once, _) => self.done = true,
            (Came::Part, 0) => self.less(laid.reach),
            (Came::Turned, 0) => self.less(self.says - 1),
            (Came::Not, 0) => {
                let room = (1.3 * self.says as f64 / laid.full) as usize;
                self.less(room.min(self.says * 9 / 10));
            }
            (Came::Again, 0) => {
                self.short = self.says;
                match self.end((self.says as f64 / laid.full) as usize) {
                    Some(end) => self.says = end,
                    None => self.air = (0.45 * laid.spaces * (1.0 - laid.full)).max(1.0) as usize,
                }
            }
            // The air stands between it and its next words, so more of it
            // leaves them no place, but where the path runs back.
            (_, air) if air as f64 > 4.0 * laid.spaces => self.done = true,
            (_, air) => self.air = 2 * air,
        }
    }
}

/// Write the texts of `lines` into `map`, a file's tree, and return the
/// document of it and which lines do not say all of their source.
pub fn write(map: &mut Value, lines: &[Line]) -> Result<(Document, Vec<bool>), String> {
    let mut cuts: Vec<Cut> = lines.iter().map(|line| Cut::new(&line.source)).collect();
    for _ in 0..ROUNDS {
        for (line, cut) in lines.iter().zip(&cuts) {
            set(map, line, &line.source[..cut.says], cut.air);
        }
        let (_, laid) = lay(map, lines)?;
        for (cut, laid) in cuts.iter_mut().zip(&laid) {
            match laid {
                Some(laid) if !cut.done => cut.learn(laid),
                _ => cut.done = true,
            }
        }
        if cuts.iter().all(|cut| cut.done) {
            break;
        }
    }
    let (document, laid) = lay(map, lines)?;
    let broken = |at: usize| {
        let all = laid[at].as_ref().is_some_and(|laid| laid.came == Came::Once);
        !all || cuts[at].says < lines[at].source.len()
    };
    Ok((document, (0..lines.len()).map(broken).collect()))
}

/// Give `line` its `text`, with so much `air` at either end.
fn set(map: &mut Value, line: &Line, text: &str, air: usize) {
    if let Some(path) = map.pointer_mut(&line.at) {
        path["fit"] = json!("repeat");
        path["size"] = json!(line.size);
        path["spans"] = json!([{ "text": format!("{air}{text}{air}", air = " ".repeat(air)), "font": FONT }]);
    }
}

/// Lay `map` out as the app does, and say how far the text of each line
/// came.
fn lay(map: &Value, lines: &[Line]) -> Result<(Document, Vec<Option<Laid>>), String> {
    let document = file::load("the map drawn", map.to_string().as_bytes())?;
    init();
    let mut layers = GlyphLayers::new();
    let mut fonts = FontSystemLease::new("maptool::from_source");
    let projector = Projector::project_full(&document, &mut layers, &mut fonts);
    #[cfg(test)]
    baumhard::util::test_faces::hold_layers(&layers, &mut fonts);
    drop(fonts);
    let laid = lines.iter().map(|line| {
        let node = document.node_by_ident(NodeIdent(line.node))?;
        let path = document.children(node).find(|child| {
            matches!(
                (document.get(*child), line.link),
                (Some(DocElement::Connector(_)), false) | (Some(DocElement::Link(_)), true)
            )
        })?;
        let RunShape::Path { run, placed } = projector.laid(path)?.shaped() else {
            return None;
        };
        let course = course(projector.curve(path)?);
        let held = |wide: f64| held(&course, wide, line.size);
        let some: String = line.source.chars().take(120).collect();
        let long = some.chars().count().max(1) as f64;
        let room = held(advance(&some, line.size) / long);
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
        Some(Laid {
            reach: came.iter().copied().max().unwrap_or(0),
            came: match came.first() {
                None => Came::Not,
                Some(_) if each < came.len() => Came::Again,
                first if first != ends.iter().flatten().next() || !came.is_sorted() => Came::Turned,
                _ if each < all => Came::Part,
                _ => Came::Once,
            },
            full: match each < came.len() {
                true => each as f64 / came.len() as f64,
                false => all as f64 / room.max(1.0),
            },
            spaces: held(advance(" ", line.size)),
        })
    });
    let laid = laid.collect();
    Ok((document, laid))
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
/// where it closes a clause, 2 where it is a word, 1 for any other, and 0
/// where it only begins something.
fn ends(text: &str) -> Vec<(usize, usize)> {
    let mut ends = Vec::new();
    let mut at = 0;
    while let Some(first) = text[at..].chars().next() {
        let rest = &text[at..];
        let Some(long) = token(rest) else { break };
        at += long;
        let level = match first {
            _ if first.is_whitespace() => continue,
            ',' | ';' | ')' | '}' | '>' | ']' => 3,
            _ if OPENERS.contains(&&rest[..long]) => 0,
            '"' | '\'' | '_' => 2,
            _ if first.is_alphanumeric() => 2,
            _ => 1,
        };
        ends.push((at, level));
    }
    ends
}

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
    let marks = text[head..].len() - text[head..].trim_start_matches('#').len();
    let open = head + marks;
    if head <= 2 && text[open..].starts_with('"') && (marks == 0 || text[..head].ends_with('r')) {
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
            return text[3.min(text.len())..].find('\'').map(|end| 3 + end + 1);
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
