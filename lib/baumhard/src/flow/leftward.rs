// SPDX-License-Identifier: MPL-2.0

//! Text written right to left along a path (#430, ruling B65.1): the
//! rule that says which text it is, and what lays it as the mirror image
//! of a text written left to right.
//!
//! A path's text is laid by code that reads its run's glyphs one after
//! another, the first of them at the text's start: a frame's parting into
//! two lines, a cut that keeps the start, a stretch laid back to front. A
//! line of Hebrew or Arabic is drawn from its end to its start, so its
//! run is **relisted** ([`read`]): its clusters in the order they are
//! read, each cluster's glyphs still in the order they are drawn. It is
//! then laid along the path's mirror image as any other text is, and what
//! was laid is **mirrored** back: each cluster about its own middle, its
//! ink's where the code sets inks apart ([`mirror`]) and its box's where it
//! sets boxes ([`mirror_boxes`]), so that every gap is kept and no letter
//! is drawn the wrong way round. What a placement returns lists the run's
//! glyphs as they are drawn again ([`drawn`]).
//!
//! **Words of the other direction** inside such a text — a Latin name, a
//! number — keep their own order on a level stretch, as in any line of
//! mixed text, and read downward with the rest of the text on a steep one.
//! Each glyph of a relisted run says how deep it is nested in text of the
//! other direction ([`GlyphMetrics::turn`]), and what is laid on a level
//! stretch is put in the order [`reordered`] gives: the Unicode
//! Bidirectional Algorithm's own rule for a line (UAX #9, L2).
//!
//! **What this costs a frame's budget**: a word laid twice is charged for
//! both lays (`place_halves`' `track_lays`). Relisting, mirroring and
//! listing back are a few passes over the run once a placement, whatever
//! its fitting does, and count, as shaping the run does, to no lay.

use std::sync::Arc;

use glam::Vec2;
use unicode_bidi::level::MAX_IMPLICIT_DEPTH;
use unicode_bidi::{BidiInfo, Level};

use crate::flow::curve::Curve;
use crate::flow::outline::Outline;
use crate::flow::place::{clusters_of, Cluster, PlacedGlyph};
use crate::flow::shape::{word_breaks, GlyphMetrics, ShapedRun};
use crate::font::LayoutGlyph;
use crate::util::grapheme_chad;

/// How a run's glyphs are listed where it is not as they are drawn: what
/// puts the drawn order back.
#[derive(Clone, Debug)]
pub(crate) struct Listing {
    /// For each glyph as listed, its index as drawn.
    order: Vec<u32>,
    /// Each glyph's [`GlyphMetrics::word_break`] as drawn, by its index
    /// as drawn.
    breaks: Vec<bool>,
}

impl Listing {
    /// For each glyph as listed, its index as drawn.
    pub(crate) fn order(&self) -> &[u32] {
        &self.order
    }
}

/// Whether `run`'s text is written right to left: its paragraph's own
/// direction, as its first strong letter sets it. The one rule for every
/// text along a path, a ring's, a frame's and a connector's. A run that
/// holds no letter has no reading direction (ruling R29) and is not.
///
/// Cost: O(glyphs) at most.
pub(crate) fn is_leftward(run: &ShapedRun) -> bool {
    run.glyphs.iter().any(|glyph| glyph.letter)
        && run.buffer.layout_runs().next().is_some_and(|line| line.rtl)
}

/// Whether `run`'s text is written right to left ([`is_leftward`]) with a
/// word of the other direction in it: one that a level stretch and a steep
/// one lay in two orders. O(its glyphs).
pub(crate) fn is_nested(run: &ShapedRun) -> bool {
    let mut lines = run.buffer.layout_runs().take(1);
    is_leftward(run) && lines.any(|line| line.glyphs.iter().any(|glyph| glyph.level.number() > 1))
}

/// `run` with its glyphs listed as its text is read, where that is right
/// to left ([`is_leftward`]); `None` for any other.
///
/// Cost: [`relisted`]'s.
pub(crate) fn read(run: &ShapedRun) -> Option<ShapedRun> {
    (run.listing.is_none() && is_leftward(run)).then(|| relisted(run))
}

/// `run`, whose glyphs are listed as they are drawn, with those of its
/// text listed as they are read, each with its
/// [`turn`](GlyphMetrics::turn). A line past the text's — a filler, a
/// side ornament — is listed by the same rule where it holds a letter: it
/// stands in a text written right to left, one of its own that is written
/// left to right a word of the other direction there. One that holds none
/// is listed as drawn, an ornament's being mirrored with its path.
///
/// Cost: O(glyphs · log glyphs), a grapheme walk and a word-boundary walk
/// of each line's text, and a copy of the run.
fn relisted(run: &ShapedRun) -> ShapedRun {
    let mut order: Vec<u32> = Vec::with_capacity(run.glyphs.len());
    let mut glyphs: Vec<GlyphMetrics> = Vec::with_capacity(run.glyphs.len());
    let mut breaks = Vec::new();
    let mut first = 0;
    for (at, line) in run.buffer.layout_runs().enumerate() {
        let laid: Vec<&LayoutGlyph> = if line.rtl {
            line.glyphs.iter().rev().collect()
        } else {
            line.glyphs.iter().collect()
        };
        let end = (first + laid.len()).min(run.glyphs.len());
        // What holds no letter is an ornament's, with no way it is read.
        let read = at == 0 || run.glyphs[first..end].iter().any(|glyph| glyph.letter);
        // Each cluster as drawn: its glyphs, the byte it starts at, and
        // how deep it is nested in text of the other direction: its level
        // past that of a text written right to left, the first; where the
        // line's own is written left to right, a level deeper inside one.
        let mut clusters: Vec<Listed> = clusters_of(&run.glyphs, first..end)
            .into_iter()
            .map(|cluster| {
                let glyphs = &laid[cluster.glyphs.start - first..cluster.glyphs.end - first];
                let nested = glyphs.iter().map(|g| g.level.number()).min().unwrap_or(1);
                Listed {
                    start: glyphs.iter().map(|g| g.start).min().unwrap_or(0),
                    turn: match (read, line.rtl) {
                        (true, true) => nested.saturating_sub(1),
                        (true, false) => nested + 1,
                        (false, _) => 0,
                    },
                    glyphs: cluster.glyphs,
                }
            })
            .collect();
        if read {
            clusters.sort_by_key(|cluster| cluster.start);
        }
        // Where the text may be parted between two clusters now beside
        // each other: as `shape::glyph_metrics` reads it, where the later
        // of the two starts.
        let starts: Vec<usize> = grapheme_chad::grapheme_byte_starts(line.text).collect();
        word_breaks(line.text, &mut breaks);
        let mut before: Option<usize> = None;
        for cluster in &clusters {
            let grapheme = starts.partition_point(|&start| start <= cluster.start);
            let parted = before.is_none_or(|before| {
                starts
                    .get(before.max(grapheme).wrapping_sub(1))
                    .is_some_and(|start| breaks.binary_search(start).is_ok())
            });
            before = Some(grapheme);
            for index in cluster.glyphs.clone() {
                order.push(index as u32);
                let mut glyph = run.glyphs[index].clone();
                glyph.word_break = parted && index == cluster.glyphs.start;
                glyph.turn = cluster.turn;
                glyphs.push(glyph);
            }
        }
        first = end;
    }
    ShapedRun {
        glyphs,
        listing: Some(Arc::new(Listing {
            order,
            breaks: run.glyphs.iter().map(|glyph| glyph.word_break).collect(),
        })),
        ..run.clone()
    }
}

/// A cluster [`relisted`] lists.
struct Listed {
    glyphs: std::ops::Range<usize>,
    start: usize,
    turn: u8,
}

/// `run` listed as the run `like` is: a reshape's result by the run it
/// reshaped. Cost: [`relisted`]'s where `like` is relisted, else none.
pub(crate) fn listed_like(run: ShapedRun, like: &ShapedRun) -> ShapedRun {
    if like.listing.is_some() {
        relisted(&run)
    } else {
        run
    }
}

/// What a placement of `listed` ([`read`]) returns, its glyphs listed as
/// they are drawn, as a renderer reads them: `run`, where it returns a run
/// of its own, and `placed`, laid from that or from `listed`, naming its
/// glyphs there. The placed glyphs are listed as the text is read, a word
/// of the other direction laid the other way round among them, so that
/// a caret between two of them, and a range of them, are what they are in
/// the text.
///
/// Cost: O(glyphs + placed glyphs), and a sort of each such word.
pub(crate) fn drawn(
    listed: &ShapedRun,
    run: Option<ShapedRun>,
    placed: &mut [PlacedGlyph],
) -> Option<ShapedRun> {
    let read = run.as_ref().unwrap_or(listed);
    if let Some(listing) = &read.listing {
        // Which stretch of nested clusters each glyph is in, from 1; 0 for
        // none.
        let mut stretch = 0;
        let mut nested = false;
        let stretches: Vec<u32> = read
            .glyphs
            .iter()
            .map(|glyph| {
                stretch += u32::from(glyph.turn > 0 && !nested);
                nested = glyph.turn > 0;
                if nested {
                    stretch
                } else {
                    0
                }
            })
            .collect();
        let of = |glyph: &PlacedGlyph| stretches.get(glyph.glyph as usize).copied().unwrap_or(0);
        // A glyph set once more is another copy's, and starts a word anew.
        let mut set = vec![0; read.glyphs.len()];
        let mut words = 0;
        let mut from = 0;
        while from < placed.len() {
            words += 1;
            let word = of(&placed[from]);
            let len = placed[from..]
                .iter()
                .take_while(|glyph| {
                    word > 0
                        && of(glyph) == word
                        && std::mem::replace(&mut set[glyph.glyph as usize], words) != words
                })
                .count();
            placed[from..from + len].sort_by_key(|glyph| glyph.glyph);
            from += len.max(1);
        }
        for glyph in placed {
            if let Some(&index) = listing.order.get(glyph.glyph as usize) {
                glyph.glyph = index;
            }
        }
    }
    let mut run = run?;
    if let Some(listing) = run.listing.take() {
        let mut glyphs: Vec<(u32, GlyphMetrics)> = listing.order.iter().copied().zip(run.glyphs).collect();
        glyphs.sort_by_key(|(index, _)| *index);
        run.glyphs = glyphs
            .into_iter()
            .zip(&listing.breaks)
            .map(|((_, mut glyph), &word_break)| {
                glyph.word_break = word_break;
                glyph.turn = 0;
                glyph
            })
            .collect();
    }
    Some(run)
}

/// The order clusters listed as they are read are laid in on a level
/// stretch, each given as how deep it is nested in text of the other
/// direction and whether it is a space: for each place, the cluster it
/// takes. From the deepest nesting up, every run of clusters nested so
/// deep or deeper is turned about (UAX #9, L2); the spaces at the
/// stretch's end stay there (L1). `None` where that is the order they are
/// read in, as where nothing is nested.
///
/// Cost: O(clusters · the deepest nesting).
pub(crate) fn reordered(clusters: &[(u8, bool)]) -> Option<Vec<usize>> {
    let end = clusters
        .iter()
        .rposition(|&(_, blank)| !blank)
        .map_or(0, |last| last + 1);
    if clusters[..end].iter().all(|&(turn, _)| turn == 0) {
        return None;
    }
    // The deepest nesting is one past the deepest level there is; the two
    // are then turned about as one.
    let deepest = Level::new(MAX_IMPLICIT_DEPTH).ok()?;
    let levels: Vec<Level> = clusters
        .iter()
        .enumerate()
        .map(|(at, &(turn, _))| match at < end {
            true => Level::new(turn).unwrap_or(deepest),
            false => Level::ltr(),
        })
        .collect();
    let order = BidiInfo::reorder_visual(&levels);
    (!order.is_sorted()).then_some(order)
}

/// How far right `outline`'s middle lies, twice over: what [`mirror`]
/// turns a ring's text about.
pub(crate) fn twice_middle(outline: &Outline) -> f64 {
    let rect = outline.rect();
    2.0 * f64::from(rect.origin.x) + f64::from(rect.size.x)
}

/// Turns `placed`, whose inks were laid from `run` along a path mirrored
/// left to right, about the path's own middle, half of `twice` to the
/// right: each cluster set so that its ink, unturned, lies where its laid
/// ink's mirror image does. A cluster with no measured ink is turned about
/// its box's middle. One whose mirror image is no finite point, round an
/// outline that lies nowhere, stays where it was laid.
///
/// Cost: O(the run's glyphs + placed glyphs).
pub(crate) fn mirror(placed: &mut [PlacedGlyph], run: &ShapedRun, twice: f64) {
    mirror_about(placed, run, twice, |cluster| {
        cluster
            .ink
            .map_or(0.5 * cluster.advance, |ink| 0.5 * (ink.min.x + ink.max.x))
    });
}

/// [`mirror`] for clusters laid by their boxes, as a text along an open
/// path is: each cluster's box, unturned, where its laid box's mirror
/// image is, so that its letters stand as far apart as its font sets them.
pub(crate) fn mirror_boxes(placed: &mut [PlacedGlyph], run: &ShapedRun, twice: f64) {
    mirror_about(placed, run, twice, |cluster| 0.5 * cluster.advance);
}

/// Turns `placed` as [`mirror`] does, each cluster about its `middle`, from
/// its left edge.
fn mirror_about(placed: &mut [PlacedGlyph], run: &ShapedRun, twice: f64, middle: impl Fn(&Cluster) -> f32) {
    // The middle of each glyph's cluster from the glyph's own pen.
    let mut middles = vec![0.0; run.glyphs.len()];
    for cluster in clusters_of(&run.glyphs, 0..run.glyphs.len()) {
        let middle = middle(&cluster);
        for glyph in cluster.glyphs.clone() {
            middles[glyph] = middle - (run.glyphs[glyph].x - cluster.left);
        }
    }
    for glyph in placed {
        let middle = f64::from(middles[glyph.glyph as usize]);
        let x = (twice - f64::from(glyph.pos.x) - 2.0 * middle) as f32;
        if x.is_finite() {
            glyph.pos.x = x;
        }
    }
}

/// `curves` mirrored left to right about 0: where a text written right to
/// left is laid along an open path. Cost: O(curves); one `Vec`.
pub(crate) fn turned(curves: &[Curve]) -> Vec<Curve> {
    let turned = |p: Vec2| Vec2::new(-p.x, p.y);
    curves
        .iter()
        .map(|curve| match *curve {
            Curve::Line(a, b) => Curve::Line(turned(a), turned(b)),
            Curve::Quadratic(a, b, c) => Curve::Quadratic(turned(a), turned(b), turned(c)),
            Curve::Cubic(a, b, c, d) => Curve::Cubic(turned(a), turned(b), turned(c), turned(d)),
        })
        .collect()
}
