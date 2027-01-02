// SPDX-License-Identifier: MPL-2.0

//! The demo maps' frames held to the readable flow's structure, read
//! from their placed glyphs' inks (#291, ruling R44.8): the structural
//! subset of the checker the E7 review ran by hand, so that "the demo
//! maps pass the checker" is reproducible from the branch.
//!
//! The maps are projected as `tests_gpu_demo_maps` projects them for
//! drawing — every node a box, each ring on the outline past the rings
//! inside it — and each glyph's ink is its rasterized image's box at
//! eight times its size, on the canvas: geometry from the glyphs, never
//! pixels of a frame (TEST_CONVENTIONS: no pixel assertions). Three
//! properties, each a distance between inks:
//!
//! - **Each junction is a visible break** (ruling R33.1): a two-line
//!   frame's lines' end inks are at least two word gaps apart at each
//!   junction, of the mean of the lines' mean word gaps.
//! - **No two elements' inks overlap** (ruling R38.1): no ink of one
//!   run — a frame's text, its sides, a ring, a path, a section — lies
//!   over another's by more than half a pixel at the camera that frames
//!   the map.
//! - **A frame's sides are even** (ruling R33.1): round each junction,
//!   the gaps between the ornament's inks and its two joins to the text
//!   are within [`EVEN`] of one another.
//!
//! It draws nothing, so it runs wherever the GPU suite's module is
//! compiled, adapter or none.

use baumhard::arena::NodeId;
use baumhard::document::element::DocElement;
use baumhard::document::format::load;
use baumhard::document::ids::Document;
use baumhard::document::resolve::resolve_node;
use baumhard::document::values::{FontRef, Shape, ZoomWindow};
use baumhard::flow::FILLER_SPAN;
use baumhard::font::fallback::fallback_families;
use baumhard::gfx_structs::run::{GlyphRunData, RunShape};
use baumhard::projection::{GlyphLayers, Layer, Projector};
use baumhard::util::test_faces::hold_layers;
use glam::Vec2;
use glyphon::{CacheKey, SwashCache};
use serde_json::json;

use super::tests_gpu_demo_maps::{camera_on, demo_maps, project, with_fonts};

/// How far apart a frame's side gaps and joins may be, the widest over
/// the narrowest: the placement sets them equal, to a thousandth of a
/// point, box to box; an ink rasterized at eight times its size and
/// measured box to box differs by a fraction of a pixel from the box the
/// placement measured.
const EVEN: f32 = 1.3;

/// How many of the lines' mean word gaps a junction's end inks are
/// apart at the least (ruling R33.1).
const JUNCTION_WORD_GAPS: f32 = 2.0;

/// One glyph's ink, a canvas rectangle.
#[derive(Clone, Copy, Debug)]
struct Ink {
    min: Vec2,
    max: Vec2,
}

impl Ink {
    /// The distance between two boxes, 0 where they meet.
    fn gap(&self, other: &Ink) -> f32 {
        let d = (other.min - self.max).max(self.min - other.max).max(Vec2::ZERO);
        d.length()
    }

    /// How deep two boxes overlap, along the axis they overlap least on;
    /// 0 where they do not.
    fn overlap(&self, other: &Ink) -> f32 {
        let o = self.max.min(other.max) - self.min.max(other.min);
        if o.x > 0.0 && o.y > 0.0 {
            o.x.min(o.y)
        } else {
            0.0
        }
    }

    fn center(&self) -> Vec2 {
        (self.min + self.max) * 0.5
    }
}

/// A placed glyph as the checker reads it: its ink (`None` for a glyph
/// with none, a space), its pen's x, whether it is blank, and whether
/// it is a side ornament's (the filler span's).
type Read = (Option<Ink>, f32, bool, bool);

/// [`read_with`] under a font guard of its own: a checker that held one
/// for a whole map would keep every other test from the fonts until it was
/// done.
fn read(run: &GlyphRunData, swash: &mut SwashCache) -> Vec<Read> {
    with_fonts(|fs| read_with(run, fs.fonts(), swash))
}

/// Every placed glyph of a path run, read; a box run is one ink, its
/// bounds.
fn read_with(run: &GlyphRunData, fs: &mut glyphon::FontSystem, swash: &mut SwashCache) -> Vec<Read> {
    let RunShape::Path { run: shaped, placed } = run.shaped() else {
        let (min, max) = run.bounds();
        return vec![(Some(Ink { min, max }), min.x, false, false)];
    };
    let layout: Vec<_> = shaped.layout_glyphs().collect();
    let baseline = shaped.baseline();
    let origin = run.origin();
    let scales = run.overrides().scale();
    let offsets = run.overrides().offset();
    placed
        .glyphs
        .iter()
        .enumerate()
        .map(|(i, g)| {
            let metrics = &shaped.glyphs[g.glyph as usize];
            let laid = layout[g.glyph as usize];
            let scale = scales.get(i).copied().unwrap_or(1.0);
            let offset = offsets.get(i).copied().unwrap_or(Vec2::ZERO);
            let pen = origin + g.pos + Vec2::new(0.0, baseline);
            let center = origin + g.pos + Vec2::new(metrics.advance, shaped.line_height) * 0.5;
            let pen = center + (pen - center) * scale + offset;
            let size = laid.font_size * scale;
            let canvas = pen + Vec2::new(size * laid.x_offset, -size * laid.y_offset);
            // Rasterized at eight times the size, so a pixel's rounding is
            // an eighth of a canvas point, not a whole one.
            const OVER: f32 = 8.0;
            let (key, _, _) = CacheKey::new(
                laid.font_id,
                laid.glyph_id,
                size * OVER,
                (0.0, 0.0),
                laid.font_weight,
                laid.cache_key_flags,
            );
            let ink = swash.get_image_uncached(fs, key).and_then(|image| {
                let p = image.placement;
                (p.width > 0 && p.height > 0).then(|| {
                    let min = canvas + Vec2::new(p.left as f32, -(p.top as f32)) / OVER;
                    Ink {
                        min,
                        max: min + Vec2::new(p.width as f32, p.height as f32) / OVER,
                    }
                })
            });
            (ink, pen.x, metrics.blank, metrics.span == FILLER_SPAN)
        })
        .collect()
}

/// A frame's text split into its lines: the placement lists the first
/// half's line, then the second's, each from the left junction round to
/// the right, so a line ends where the pen jumps back across the frame.
fn lines_of(text: &[Read], jump: f32) -> Vec<Vec<(Option<Ink>, bool)>> {
    let mut lines: Vec<Vec<(Option<Ink>, bool)>> = vec![Vec::new()];
    let mut last_x = f32::NEG_INFINITY;
    for &(ink, x, blank, _) in text {
        if x < last_x - jump {
            lines.push(Vec::new());
        }
        last_x = x;
        if let Some(line) = lines.last_mut() {
            line.push((ink, blank));
        }
    }
    lines
}

/// A line's word gaps: from the last ink before a space to the first
/// after it.
fn word_gaps(line: &[(Option<Ink>, bool)]) -> Vec<f32> {
    let mut gaps = Vec::new();
    let (mut prev, mut spaced): (Option<Ink>, bool) = (None, false);
    for &(ink, blank) in line {
        if blank {
            spaced = true;
            continue;
        }
        let Some(ink) = ink else { continue };
        if let (Some(p), true) = (prev, spaced) {
            gaps.push(p.gap(&ink));
        }
        prev = Some(ink);
        spaced = false;
    }
    gaps
}

/// The widest of `values` over the narrowest; 1 for fewer than two.
fn spread(values: &[f32]) -> f32 {
    let min = values.iter().copied().fold(f32::INFINITY, f32::min);
    let max = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    if values.len() < 2 {
        1.0
    } else {
        max / min
    }
}

/// The junctions the demo maps' two-line frames have, each of which the
/// checker measures: ten, two in each of five frames. A frame it cannot
/// read as two lines is skipped, and would otherwise pass unseen (review
/// 5739829769).
const DEMO_JUNCTIONS: usize = 10;

/// R44.8: the demo maps hold the checker's structure — every two-line
/// frame's junctions a break of two word gaps or more, no two elements'
/// inks overlapping, and every frame's sides even round each junction.
///
/// Controls: with a junction's break wanted at one word gap
/// (`JUNCTION_WORD_GAPS` in the placement halved), red on the
/// junctions; with a side's copies laid at their floor gap rather than
/// their solved one, red on the sides; with `lines_of`'s jump threshold
/// a tenth of its own, so that no frame reads as two lines, red on the
/// precondition.
#[test]
fn test_demo_maps_hold_the_readable_structure() {
    let maps = demo_maps();
    assert!(
        maps.len() >= 4,
        "the README's demo maps must be found, else this would pass over none: {maps:?}"
    );
    let mut faults: Vec<String> = Vec::new();
    let (mut junctions, mut arcs, mut elements) = (0, 0, 0);
    for (name, path) in maps {
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let doc = load(&text).unwrap_or_else(|e| panic!("{name} must load: {e}"));
        let projected = with_fonts(|fs| project(&doc, fs));
        let zoom = camera_on(projected.bounds).zoom;
        let mut swash = SwashCache::new();
        let read: Vec<Vec<Read>> = projected.runs.iter().map(|run| read(run, &mut swash)).collect();
        // Each element's inks: a frame's text and its sides apart.
        let mut inks: Vec<(String, Vec<Ink>)> = Vec::new();
        for (glyphs, label) in read.iter().zip(&projected.labels) {
            let (sides, own): (Vec<&Read>, Vec<&Read>) = glyphs.iter().partition(|g| g.3);
            inks.push((label.clone(), own.iter().filter_map(|g| g.0).collect()));
            if !sides.is_empty() {
                inks.push((
                    format!("{label} sides"),
                    sides.iter().filter_map(|g| g.0).collect(),
                ));
            }
            if !label.starts_with("frame") {
                continue;
            }
            let text: Vec<Read> = own.into_iter().copied().collect();
            let lines = lines_of(&text, 50.0 / zoom.max(1e-3));
            let first = |l: &Vec<(Option<Ink>, bool)>| l.iter().find_map(|g| g.0);
            let last = |l: &Vec<(Option<Ink>, bool)>| l.iter().rev().find_map(|g| g.0);
            let [top, bottom] = lines.as_slice() else {
                continue;
            };
            let (Some(a), Some(b), Some(c), Some(d)) = (first(top), first(bottom), last(top), last(bottom))
            else {
                continue;
            };
            // The mean of the lines' mean word gaps, of the lines that
            // have one, as the placement measures a break.
            let means: Vec<f32> = [top, bottom]
                .iter()
                .map(|line| word_gaps(line))
                .filter(|gaps| !gaps.is_empty())
                .map(|gaps| gaps.iter().sum::<f32>() / gaps.len() as f32)
                .collect();
            if means.is_empty() {
                continue;
            }
            let word = means.iter().sum::<f32>() / means.len() as f32;
            for (junction, p, q) in [("top-left", a, b), ("bottom-right", c, d)] {
                junctions += 1;
                let ratio = p.gap(&q) / word;
                if ratio.is_nan() || ratio < JUNCTION_WORD_GAPS {
                    faults.push(format!(
                        "{name} {label} {junction} junction: ends {:.1}px apart, ×{ratio:.2} the lines' mean word gap {:.1}px",
                        p.gap(&q) * zoom,
                        word * zoom
                    ));
                }
            }
            // The sides round each junction: each ornament ink the arc of
            // the junction it is nearer, in the order laid; the gaps
            // between them and the joins to the text's nearest inks.
            let side: Vec<Ink> = sides.iter().filter_map(|g| g.0).collect();
            let text_inks: Vec<Ink> = text.iter().filter_map(|g| g.0).collect();
            let near = |ink: &Ink| text_inks.iter().map(|t| ink.gap(t)).fold(f32::INFINITY, f32::min);
            let meets = [0.5 * (a.center() + b.center()), 0.5 * (c.center() + d.center())];
            for (k, meet) in meets.iter().enumerate() {
                let other = meets[1 - k];
                let arc: Vec<Ink> = side
                    .iter()
                    .copied()
                    .filter(|o| o.center().distance(*meet) <= o.center().distance(other))
                    .collect();
                let (Some(head), Some(tail)) = (arc.first(), arc.last()) else {
                    continue;
                };
                arcs += 1;
                let mut spaced: Vec<f32> = arc.windows(2).map(|w| w[0].gap(&w[1])).collect();
                spaced.extend([near(head), near(tail)]);
                if spread(&spaced).is_nan() || spread(&spaced) > EVEN {
                    faults.push(format!(
                        "{name} {label} sides round junction {k}: {} inks, gaps and joins {:?}px, ×{:.2} apart",
                        arc.len(),
                        spaced.iter().map(|g| (g * zoom * 10.0).round() / 10.0).collect::<Vec<_>>(),
                        spread(&spaced)
                    ));
                }
            }
        }
        // No ink of one element over another's.
        for i in 0..inks.len() {
            elements += 1;
            for j in i + 1..inks.len() {
                let worst = inks[i]
                    .1
                    .iter()
                    .flat_map(|a| inks[j].1.iter().map(move |b| a.overlap(b)))
                    .fold(0.0_f32, f32::max);
                if worst > 0.5 / zoom {
                    faults.push(format!(
                        "{name}: {} and {} overlap by {:.1}px",
                        inks[i].0,
                        inks[j].0,
                        worst * zoom
                    ));
                }
            }
        }
    }
    assert!(
        junctions >= DEMO_JUNCTIONS && arcs > 0 && elements > 0,
        "precondition: the maps' frames are checked ({junctions} junctions, at least {DEMO_JUNCTIONS}; {arcs} side arcs, {elements} elements)"
    );
    assert!(
        faults.is_empty(),
        "{} faults:\n{}",
        faults.len(),
        faults.join("\n")
    );
}

/// Every glyph `run` was shaped into, as the checker's face property
/// reads it: the text it draws, its face and its glyph id. A path run's
/// placed glyphs are copies of these, so a face every shaped glyph is
/// drawn in is the face every placed one is drawn in.
fn shaped_glyphs(run: &GlyphRunData) -> Vec<(String, glyphon::fontdb::ID, u16)> {
    let buffer = match run.shaped() {
        RunShape::Path { run: shaped, .. } => &shaped.buffer,
        RunShape::Box(shaped) => &shaped.buffer,
    };
    buffer
        .layout_runs()
        .flat_map(|line| {
            line.glyphs
                .iter()
                .map(|g| (line.text[g.start..g.end].to_string(), g.font_id, g.glyph_id))
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The compiled faces a demo map may draw a glyph in: every compiled
/// face of each family it pins (`fonts`: a bold span is drawn in its
/// family's bold face), read by name from the font system as a pin is
/// matched, and the fallback's (#228, #297): the default face, the
/// ornament faces and the script faces.
fn allowed_faces(fs: &glyphon::FontSystem, fonts: &[FontRef]) -> Vec<glyphon::fontdb::ID> {
    let compiled = &baumhard::font::fonts::COMPILED_FONT_ID_MAP;
    let families_of = |ids: &[glyphon::fontdb::ID]| -> Vec<String> {
        ids.iter()
            .filter_map(|id| fs.db().face(*id))
            .flat_map(|face| face.families.iter().map(|(name, _)| name.clone()))
            .collect()
    };
    let pinned: Vec<String> = fonts
        .iter()
        .filter_map(|font| font.compiled().and_then(|font| compiled.get(&font)))
        .flat_map(|ids| families_of(ids))
        .collect();
    let mut allowed: Vec<glyphon::fontdb::ID> = compiled
        .values()
        .filter(|ids| families_of(ids).iter().any(|family| pinned.contains(family)))
        .flat_map(|ids| ids.iter().copied())
        .collect();
    for (font, _) in fallback_families() {
        allowed.extend(compiled.get(font).into_iter().flat_map(|ids| ids.iter().copied()));
    }
    allowed
}

/// (i) No demo map draws a glyph in a face it did not ask for (#228,
/// #297): every glyph of every run, text, ornament and connector alike,
/// is drawn in a compiled face of a family the map pins, or in a face of
/// the fallback — the default face, an ornament face, a script face —
/// and none is a `.notdef`. So the four README images show the same
/// glyphs on every install and in the browser. On native the font system
/// holds the host's faces too, after the compiled ones (#228), so the
/// first half, a glyph in a face not compiled in, guards that no demo
/// glyph reaches one.
///
/// The halves past "compiled" are what keep the property from passing on
/// any host: a glyph no listed face holds is drawn as the first face's
/// empty box, and a glyph only an unlisted compiled face holds is drawn
/// in whichever comes first in cosmic-text's order, a decorative face the
/// map never named.
///
/// Controls: with the ornament families left out of the fallback list,
/// red on the demo maps' `✦`, `❦` and `🌸`, drawn as `.notdef`s or in a
/// decorative face; before #228, with the host's faces hidden, red on
/// the connectors' `~`, drawn in a decorative face.
#[test]
fn test_demo_maps_draw_every_glyph_in_a_face_they_pin_or_the_fallback() {
    let maps = demo_maps();
    assert!(
        maps.len() >= 4,
        "the README's demo maps must be found, else this would pass over none: {maps:?}"
    );
    let compiled: Vec<glyphon::fontdb::ID> = baumhard::font::fonts::COMPILED_FONT_ID_MAP
        .values()
        .flat_map(|ids| ids.iter().copied())
        .collect();
    let mut faults: Vec<String> = Vec::new();
    let (mut glyphs, mut unpinned) = (0, 0);
    for (name, path) in maps {
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let doc = load(&text).unwrap_or_else(|e| panic!("{name} must load: {e}"));
        let projected = with_fonts(|fs| project(&doc, fs));
        unpinned += usize::from(projected.fonts.contains(&FontRef::DEFAULT));
        with_fonts(|fs| {
            let fs = fs.fonts();
            let allowed = allowed_faces(fs, &projected.fonts);
            for (run, label) in projected.runs.iter().zip(&projected.labels) {
                for (text, face, glyph) in shaped_glyphs(run) {
                    glyphs += 1;
                    let named = fs
                        .db()
                        .face(face)
                        .map_or_else(|| format!("{face:?}"), |f| f.post_script_name.clone());
                    if !compiled.contains(&face) {
                        faults.push(format!("{name} {label}: {text:?} drawn in the host face {named}"));
                    } else if !allowed.contains(&face) {
                        faults.push(format!(
                            "{name} {label}: {text:?} drawn in {named}, a face the map does not pin"
                        ));
                    } else if glyph == 0 {
                        faults.push(format!("{name} {label}: {text:?} drawn as {named}'s .notdef"));
                    }
                }
            }
        });
    }
    assert!(glyphs > 0, "precondition: the maps' glyphs are read ({glyphs})");
    assert!(
        unpinned > 0,
        "precondition: a demo map has a span that pins no face, which only the fallback may draw"
    );
    faults.sort();
    faults.dedup();
    assert!(
        faults.is_empty(),
        "{} glyphs not drawn in a face the map pins or the fallback:\n{}",
        faults.len(),
        faults.join("\n")
    );
}

/// The README's demo maps and the four maps converted from the old format
/// (#244), each by name: what the connector checks read.
fn connector_maps() -> Vec<(String, std::path::PathBuf)> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("maps");
    let mut maps = demo_maps();
    for name in ["palette_cascade", "stress_long_edges", "testament", "theme_demo"] {
        maps.push((name.to_string(), root.join(format!("{name}.mandala.json"))));
    }
    maps
}

/// The text of each of [`connector_maps`], by name.
fn connector_texts() -> Vec<(String, String)> {
    connector_maps()
        .into_iter()
        .map(|(name, path)| {
            let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
            (name, text)
        })
        .collect()
}

/// Lines that arrive over the gaps in sparse rings (#386), which no
/// shipped map draws: one outside its node's drawn rectangle, one whose
/// beads stand on the node's own outline, and two of which the outer one
/// is the sparse one; each under a line of dots and under one of stars
/// with an arrow at both its ends.
fn gap_fixture() -> String {
    let sparse = |more: serde_json::Value| {
        let mut ring = json!({"fit": "repeat", "size": 0.25, "spacing": 26.0, "spans": [{"text": "◆"}]});
        for (key, value) in more.as_object().into_iter().flatten() {
            ring[key] = value.clone();
        }
        ring
    };
    let dots = json!({"fit": "repeat", "size": 0.2, "spans": [{"text": "·"}]});
    let corners = json!({"vertical": "◆", "corners": ["◇", "◇", "◇", "◇"]});
    let frames = [
        json!({"inset": 6.0, "rings": [sparse(json!({}))]}),
        json!({"inset": 0.0, "rings": [sparse(corners)]}),
        json!({"inset": 4.0, "gap": 4.0, "rings": [dots, sparse(json!({}))]}),
    ];
    let dotted = json!({"content": "·"});
    let arrowed = json!({"content": "✦", "spacing": 4.0, "cap_start": {"spans": [{"text": "▲"}]},
        "cap_end": {"spans": [{"text": "▼"}]}});
    let widths = [180.0, 190.0, 200.0, 210.0];
    let lines: Vec<_> = [dotted, arrowed]
        .into_iter()
        .flat_map(|line| widths.map(|width| (line.clone(), width)))
        .collect();
    // Each line from a hub of its own, so that no two share a side or cross.
    let mut nodes = Vec::new();
    for (at, frame) in frames.iter().enumerate() {
        for (column, (line, width)) in lines.iter().enumerate() {
            let hub = 1 + 2 * (lines.len() * at + column);
            let (x, y) = (300.0 * column as f64, 600.0 * at as f64);
            nodes.push(
                json!({"id": hub, "position": [x - 80.0, y], "min_size": [160.0, 60.0],
                "sections": [{"spans": [{"text": "hub"}]}]}),
            );
            nodes.push(
                json!({"id": hub + 1, "parent": hub, "position": [x - 0.5 * width, y + 320.0],
                "min_size": [width, 80.0], "sections": [{"spans": []}], "frame": frame,
                "connector": line}),
            );
        }
    }
    json!({"format": 1, "name": "gaps", "nodes": nodes}).to_string()
}

/// Whether `ink` stands on the line of the ring whose inks `frame` holds,
/// over a hole in it on the side `normal` points out of: its middle level,
/// within `slack`, with those of the ring's largest beads there, and one of
/// those on either side of it. Of several rings that is the outermost one.
/// Read on a straight side: on a curved one the beads beside a hole stand
/// further in than the line between them.
fn on_ring_line(ink: &Ink, frame: &[Ink], normal: Vec2, slack: f32) -> bool {
    let across = Vec2::new(-normal.y, normal.x);
    let out = |i: &Ink| i.center().dot(normal);
    let deep = |i: &Ink| (i.max - i.min).dot(normal.abs());
    // The beads that stand outermost, by their outer edges.
    let edge = |i: &Ink| out(i) + 0.5 * deep(i);
    let outermost = frame.iter().map(edge).fold(f32::NEG_INFINITY, f32::max);
    let beads: Vec<&Ink> = frame.iter().filter(|i| outermost - edge(i) <= slack).collect();
    let asides = || beads.iter().map(|i| (i.center() - ink.center()).dot(across));
    asides().any(|a| a < 0.0)
        && asides().any(|a| a > 0.0)
        && beads.iter().all(|i| (out(i) - out(ink)).abs() <= slack)
}

/// A drawn connector or link as the real projector drew it (#296):
/// its inks in order as laid, a cap one ink at its end of them, its curves,
/// its body's first glyph's
/// face and size, and at each end the node it attaches to; and the inks
/// its layer holds: those laid, less the ones the nodes it does not end
/// at hide (#332) and the ones within its gap of its own drawn label
/// (#340).
struct DrawnPath {
    name: String,
    inks: Vec<Ink>,
    drawn: Vec<Ink>,
    /// Whether a cap stands at each end.
    capped: [bool; 2],
    curves: Vec<baumhard::flow::Curve>,
    style: String,
    /// Whether its pattern holds letters, and so runs as a line of words.
    words: bool,
    ends: [NodeId; 2],
    /// Whether it is one straight segment, which leaves and arrives along
    /// its own line rather than its sides' normals.
    straight: bool,
    /// How often it asks the lines beside it to cross.
    crossings: u8,
    /// The zoom window its body renders in.
    zoom: Option<ZoomWindow>,
    /// Its label as laid, if it has one: the box round its text's cells
    /// (`text_cells`), and whether the labels layer draws it.
    label: Option<(Ink, bool)>,
}

/// The box round the cells of the glyphs a box run draws, each its
/// advance by its line's height, no glyph of whitespace; `None` for a run
/// that draws none, or a path run.
fn text_cells(run: &GlyphRunData) -> Option<Ink> {
    let RunShape::Box(shaped) = run.shaped() else {
        return None;
    };
    let mut out: Option<Ink> = None;
    for line in shaped.buffer.layout_runs() {
        let text = line.text;
        for g in line
            .glyphs
            .iter()
            .filter(|g| g.w > 0.0 && !text[g.start..g.end].trim().is_empty())
        {
            let min = run.origin() + Vec2::new(g.x, line.line_top);
            let max = min + Vec2::new(g.w, line.line_height);
            out = Some(out.map_or(Ink { min, max }, |a| Ink {
                min: a.min.min(min),
                max: a.max.max(max),
            }));
        }
    }
    out
}

/// Every node's frame inks, by node: its rings', or for a node that
/// draws none its drawn rectangle — every node's, a path's end or not.
type Frames = std::collections::HashMap<NodeId, Vec<Ink>>;

/// Every connector and link of `doc` — its inks as laid, and as its
/// layer draws them — and the inks of every node's frame, through the
/// projector the app draws with
/// (`Projector::project_full`) and each glyph's rasterized ink (`read`);
/// and the zoom of the camera that frames the rings and the paths' ends.
fn drawn_paths(doc: &Document) -> (Vec<DrawnPath>, Frames, f32) {
    let mut layers = GlyphLayers::new();
    let projector = with_fonts(|fs| {
        let projector = Projector::project_full(doc, &mut layers, fs);
        hold_layers(&layers, fs);
        projector
    });
    let tree = doc.tree();
    let parent = |id: NodeId| tree.node(id).and_then(|n| n.parent());
    let node_of = |mut id: NodeId| loop {
        if matches!(doc.get(id), Some(DocElement::Node(_))) {
            return Some(id);
        }
        id = parent(id)?;
    };
    let mut swash = SwashCache::new();
    let mut frames: Frames = Default::default();
    let mut paths = Vec::new();
    let mut lines: Vec<NodeId> = Vec::new();
    let mut caps: Vec<(NodeId, usize, Ink)> = Vec::new();
    for layer in [Layer::Frames, Layer::Connections] {
        let t = layers.tree(layer);
        for glyph in t.root().descendants(t.arena()) {
            let Some(run) = t.arena()[glyph].get().glyph_run() else {
                continue;
            };
            let Some(element) = projector.element_of(layer, glyph) else {
                continue;
            };
            let mut inks_of = |run: &GlyphRunData| -> Vec<Ink> {
                read(run, &mut swash).into_iter().filter_map(|g| g.0).collect()
            };
            let inks = inks_of(run);
            match (layer, doc.get(element)) {
                (Layer::Frames, _) => {
                    if let Some(node) = node_of(element) {
                        frames.entry(node).or_default().extend(inks);
                    }
                }
                (_, Some(cap @ (DocElement::CapStart(_) | DocElement::CapEnd(_)))) => {
                    let end = usize::from(matches!(cap, DocElement::CapEnd(_)));
                    if let (Some(line), false) = (parent(element), inks.is_empty()) {
                        caps.push((line, end, ink_bounds(&inks)));
                    }
                }
                (_, Some(DocElement::Connector(_))) | (_, Some(DocElement::Link(_))) => {
                    let Some(own) = node_of(element) else { continue };
                    let ends = match doc.get(element) {
                        Some(DocElement::Link(link)) => [own, link.to],
                        _ => match parent(own).and_then(node_of) {
                            Some(up) => [up, own],
                            None => continue,
                        },
                    };
                    let RunShape::Path { run: shaped, .. } = run.shaped() else { continue };
                    let style = shaped.layout_glyphs().next().map_or(String::new(), |g| {
                        format!(
                            "glyph {} of face {:?} at {:.1}pt",
                            g.glyph_id, g.font_id, g.font_size
                        )
                    });
                    let ident = |n: NodeId| match doc.get(n) {
                        Some(DocElement::Node(data)) => data.ident.0,
                        _ => 0,
                    };
                    lines.push(element);
                    paths.push(DrawnPath {
                        capped: [false; 2],
                        name: format!("{}>{}", ident(ends[0]), ident(ends[1])),
                        inks: projector.laid(element).map_or_else(|| inks.clone(), &mut inks_of),
                        drawn: inks,
                        zoom: run.zoom(),
                        label: projector.laid_label(element).and_then(text_cells).map(|text| {
                            let drawn = projector
                                .glyphs_of(element)
                                .iter()
                                .any(|(layer, _)| *layer == Layer::Labels);
                            (text, drawn)
                        }),
                        curves: projector.curve(element).map(<[_]>::to_vec).unwrap_or_default(),
                        style,
                        words: shaped
                            .buffer
                            .lines
                            .iter()
                            .any(|line| line.text().contains(char::is_alphabetic)),
                        ends,
                        straight: match doc.get(element) {
                            Some(DocElement::Connector(c)) => c.path.straight,
                            Some(DocElement::Link(l)) => l.path.straight,
                            _ => false,
                        },
                        crossings: match doc.get(element) {
                            Some(DocElement::Connector(c)) => c.path.crossings,
                            Some(DocElement::Link(l)) => l.path.crossings,
                            _ => 0,
                        },
                    });
                }
                _ => {}
            }
        }
    }
    for p in paths.iter_mut().filter(|p| p.words) {
        for inks in [&mut p.inks, &mut p.drawn] {
            along(&p.curves, inks);
        }
    }
    for (line, end, ink) in caps {
        let Some(p) = lines.iter().position(|&l| l == line).map(|at| &mut paths[at]) else {
            continue;
        };
        p.capped[end] = true;
        for inks in [&mut p.inks, &mut p.drawn] {
            inks.insert(if end == 0 { 0 } else { inks.len() }, ink);
        }
    }
    for node in paths.iter().flat_map(|p| p.ends) {
        if let (std::collections::hash_map::Entry::Vacant(slot), Some(rect)) =
            (frames.entry(node), projector.node_rect(node))
        {
            slot.insert(vec![Ink {
                min: rect.origin,
                max: rect.max(),
            }]);
        }
    }
    let all: Vec<Ink> = frames.values().flatten().copied().collect();
    let min = all.iter().fold(Vec2::splat(f32::INFINITY), |a, i| a.min(i.min));
    let max = all
        .iter()
        .fold(Vec2::splat(f32::NEG_INFINITY), |a, i| a.max(i.max));
    let zoom = camera_on((min, max)).zoom;
    // Every other node too — one that draws no frame and is no path's end
    // still has a box a path must keep out of: its drawn rectangle.
    let mut stack = vec![doc.root()];
    while let Some(id) = stack.pop() {
        if let (Some(DocElement::Node(_)), std::collections::hash_map::Entry::Vacant(slot), Some(rect)) =
            (doc.get(id), frames.entry(id), projector.node_rect(id))
        {
            slot.insert(vec![Ink {
                min: rect.origin,
                max: rect.max(),
            }]);
        }
        stack.extend(doc.children(id));
    }
    (paths, frames, zoom)
}

/// `inks`, listed along the path `curves` from its start to its end, each
/// where the path comes nearest its middle. A line of words lists its
/// letters as its text reads, which runs against the path wherever the
/// path runs leftward (`format/schema.md`, "A connector reads stretch by
/// stretch"), one stretch or all of it.
fn along(curves: &[baumhard::flow::Curve], inks: &mut [Ink]) {
    const STEPS: usize = 256;
    let way: Vec<Vec2> = curves
        .iter()
        .flat_map(|c| (0..=STEPS).map(move |s| c.point(s as f32 / STEPS as f32)))
        .collect();
    inks.sort_by_cached_key(|ink| {
        (0..way.len()).min_by(|&a, &b| {
            let from = |at: usize| way[at].distance_squared(ink.center());
            from(a).total_cmp(&from(b))
        })
    });
}

/// The box round `inks`.
fn ink_bounds(inks: &[Ink]) -> Ink {
    inks.iter().skip(1).fold(inks[0], |a, b| Ink {
        min: a.min.min(b.min),
        max: a.max.max(b.max),
    })
}

/// The side of `reach` whose line `point` lies nearest: its midpoint and
/// outward normal.
fn side_of(reach: &Ink, point: Vec2) -> (Vec2, Vec2) {
    let c = (reach.min + reach.max) * 0.5;
    [
        (
            Vec2::new(c.x, reach.min.y),
            -Vec2::Y,
            (point.y - reach.min.y).abs(),
        ),
        (
            Vec2::new(reach.max.x, c.y),
            Vec2::X,
            (point.x - reach.max.x).abs(),
        ),
        (
            Vec2::new(c.x, reach.max.y),
            Vec2::Y,
            (point.y - reach.max.y).abs(),
        ),
        (
            Vec2::new(reach.min.x, c.y),
            -Vec2::X,
            (point.x - reach.min.x).abs(),
        ),
    ]
    .into_iter()
    .min_by(|a, b| a.2.total_cmp(&b.2))
    .map(|(m, n, _)| (m, n))
    .unwrap_or((c, -Vec2::Y))
}

/// The pairs of paths that share a side which (h) does not hold yet, each
/// by map and the two paths' names, and why (#326, put to the owner): no
/// curve from the shared point keeps them apart without routing round a
/// node, which #296 does not do.
///
/// - **On the way.** One path's far end lies on the other's way: its
///   node sits between the junction and the other's node, its end on the
///   line the other must cross, so the other meets it however it curves.
///
/// A pair listed here that keeps clear is a fault too, and so is one that
/// no two paths sharing a side are, so the list only shrinks.
const UNROUTED: &[(&str, &str, &str)] = &[
    ("stress_long_edges", "5>120", "5>119"),
    ("stress_long_edges", "5>121", "5>119"),
    ("stress_long_edges", "5>121", "5>120"),
    ("stress_long_edges", "5>121", "6>121"),
];

/// The ends of lines of words that (a) does not hold yet, each by map, the
/// path's name and its end: 0 its start, 1 its end. The engine opens a line
/// of words for its last word to end where its path does, which widens the
/// gaps between its words and not the air at its ends; so an end of a line
/// opened this far stands nearer its node than its words stand apart. #462,
/// which gives every line of a side its own start, rewrites (a) for it.
///
/// An end listed here that keeps its air is a fault too, and so is one that
/// no line of words has, so the list only shrinks.
const OPENED_SHORT: &[(&str, &str, usize)] = &[
    ("mandala", "108>111", 1),
    ("mandala", "13>11", 0),
    ("mandala", "13>11", 1),
    ("mandala", "93>96", 1),
];

/// The least distance between an ink of `a` and an ink of `b`, of those
/// nearer than `within`, and where it is; `within`, nowhere, where none
/// is. A grid of cells `within`
/// wide and as wide as the largest ink holds `b`'s inks, so each of
/// `a`'s is measured to those of the nine cells round its own alone:
/// two paths of thousands of glyphs each are compared in O(inks).
fn nearest_between(a: &[Ink], b: &[Ink], within: f32) -> (f32, Option<Vec2>) {
    let largest = b
        .iter()
        .chain(a)
        .map(|i| (i.max - i.min).max_element())
        .fold(0.0_f32, f32::max);
    let cell = (within + largest).max(1e-3);
    let key = |p: Vec2| ((p.x / cell).floor() as i64, (p.y / cell).floor() as i64);
    let mut grid: std::collections::HashMap<(i64, i64), Vec<usize>> = Default::default();
    for (j, ink) in b.iter().enumerate() {
        grid.entry(key(ink.center())).or_default().push(j);
    }
    let mut best = (within, None);
    for ink in a {
        let (x, y) = key(ink.center());
        for dx in -1..=1 {
            for dy in -1..=1 {
                for &j in grid.get(&(x + dx, y + dy)).into_iter().flatten() {
                    let gap = ink.gap(&b[j]);
                    if gap < best.0 {
                        best = (gap, Some(ink.center()));
                    }
                }
            }
        }
    }
    best
}

/// Whether any line between the two nodes `ends` asks the lines there to
/// cross, which then all do (#443).
fn cross(paths: &[DrawnPath], [a, b]: [NodeId; 2]) -> bool {
    let between = |p: &&DrawnPath| p.ends == [a, b] || p.ends == [b, a];
    paths.iter().filter(between).any(|p| p.crossings > 0)
}

fn median(mut v: Vec<f32>) -> f32 {
    v.sort_by(f32::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(0.0)
}

/// Whether the gap at `i` of `gaps`, those between a line's letters as
/// laid, parts two words of it: more than half the widest of them.
fn parts_words(gaps: &[f32], i: usize) -> bool {
    gaps[i] > 0.5 * gaps.iter().copied().fold(0.0, f32::max)
}

/// The air a line of words owes a frame, its letters `inks`: the least and
/// the most of it at an end that leaves along `normal`. It is the space
/// that parts its words, less a letter's own gap, within ×0.8–1.2 (the
/// frame has no letter of the line to part from); and where the line
/// climbs or falls, its letters stacked, the widest gap between two letters
/// of a word more at the most. An end may come nearer by 5% of the least:
/// a line opened to fill its path has wider gaps between its words, and the
/// same air at its ends ([`OPENED_SHORT`]).
fn words_air(inks: &[Ink], normal: Vec2) -> (f32, f32) {
    let gaps: Vec<f32> = inks.windows(2).map(|w| w[0].gap(&w[1])).collect();
    let (words, letters): (Vec<usize>, Vec<usize>) = (0..gaps.len()).partition(|&i| parts_words(&gaps, i));
    let at = |of: &[usize]| -> Vec<f32> { of.iter().map(|&i| gaps[i]).collect() };
    let air = median(at(&words)) - median(at(&letters));
    let stacked = at(&letters).into_iter().fold(0.0, f32::max) * normal.y.abs();
    (0.95 * 0.8 * air, 1.2 * (air + stacked))
}

/// How far a line of words goes from one of its letters `inks` to the next,
/// in the mean, and how steep it runs: the share of its way that goes up or
/// down, 0 for a level line and 1 for an upright one.
fn words_step(inks: &[Ink]) -> (f32, f32) {
    let steps = inks.windows(2).map(|w| w[1].center() - w[0].center());
    let (far, way) = steps.fold((0.0, Vec2::ZERO), |(far, way), step| {
        (far + step.length(), way + step.abs())
    });
    (far / (inks.len() - 1) as f32, way.y / (way.x + way.y).max(1e-3))
}

/// The checker's raster: an ink is measured to an eighth of a canvas point
/// (`read`), so a direction measured between two inks `d` apart is good
/// to the angle an eighth subtends at `d`.
fn raster_degrees(d: f32) -> f32 {
    (0.125 / d.max(1e-3)).atan().to_degrees()
}

/// One end of a drawn path, measured: where it sits, the paths that share
/// its side, and how it meets its frame.
struct End {
    path: usize,
    /// Which end: 0 its start, 1 its end.
    k: usize,
    /// Its side's midpoint and outward normal, on the frame's ink box.
    mid: Vec2,
    normal: Vec2,
    /// Where the path starts at this end, the way it leaves in, and how far
    /// that turns from the normal, degrees.
    start: Vec2,
    way: Vec2,
    turn: f32,
}

/// #296's measures, as the #291 checker named them, on every connector
/// and link the real projector draws in the demo maps and the
/// converted maps:
///
/// - **(a)** both end gaps, from the end glyph's ink to the nearest ink of
///   its node's frame (or its drawn rectangle, for a node with none), are
///   0.8–1.2× the path's own median gap between inks — or, over a hole in
///   a ring, further from every bead and the glyph's middle on the ring's own
///   line, level with the middles of its largest beads (ruling V1-B49.2) —
///   but where paths
///   share the side, whose first glyphs are held out until they clear each
///   other (rule 4: "no glyph overlaps"). One held out further than that is
///   held to what holds it: as far out as its end glyph, the nearest
///   neighbor's would stand at most ×1.35 the gap the two need from it, so
///   that no line hangs further from its node than its neighbors ask (#450).
///   A side that a line of words shares, held out whatever its turn (B66.1),
///   is measured by (h) instead. A line of words keeps the air between its
///   words (`words_air`), measured from the side's line: the frame's
///   nearest ink may be a low letter of its ring. The ends that do not yet
///   are listed (`OPENED_SHORT`);
/// - **(g)** each end glyph sits off its side's midpoint by at most half a
///   step and its last step runs within 10° of the side's normal — or,
///   where the paths that share the side are fanned, the path starts on
///   the midpoint, within half a pixel, and its end glyph lies in the cone
///   between the normal and its turn, which is at most 65° (#450): an end
///   that turns toward where its line goes is so fanned, alone or not. Where
///   a corner of the ring stands above the side's own ink, the end glyph comes
///   past the midpoint, which lies on the outermost, to its gap (a) from that
///   ink: it then lies on the path carried straight on. The
///   last two letters of a line of words sit off the midpoint by at most
///   half a step each, in place of the step's direction, and a fanned one's
///   end letter off its cone by as much: no two letters are as tall;
/// - **(h)** where paths share a side, no glyph of one comes nearer a
///   glyph of another than ×0.8 their own gap, anywhere along either
///   (rule 4: "no glyph overlaps", ruled on #326 to hold over the whole
///   path). Lines that cross on purpose (#443) pass between each other's
///   glyphs, so of two such none overlaps, and no more is asked;
/// - **(j)** the paths of one style (glyph, face, size) are gapped within
///   ±10% of their mean ink gap (rule 5, its pitch read as the gap
///   between inks, box to box, as ruled on #326). A line of words is
///   stepped within it instead, letter to letter (`words_step`), of the
///   mean of those of its style that run as steep as it, by 0.05 of their
///   way: letters are taller than they are wide, so the steeper a line, the
///   longer its steps.
///
/// Distances are the inks' as `read` rasterizes them, at eight times
/// their size; every threshold is the #291 checker's, the cone's widened
/// by what that raster resolves.
///
/// A cap is the last glyph of its line (ruling V1-B49.5): (a) measures the
/// line's end by it, and asks the same of the gap between it and the glyph
/// before it.
///
/// Controls: with the reach a node's drawn rectangle (`Projector::reach`
/// ignoring the rings), red on (a), (g) and (h); with no lead
/// (`path_through`'s `lead` 0), red on (g); with the pitch laid as a
/// `repeat` walk (`place_on_open`), red on (a) and (h); with every path of a
/// fan held out half as far (`fan`), red on (h), and ×1.6 as far, red on (a);
/// with the hold gone, red on the precondition that some end is held out; with
/// a path's lean (`lean`) let to 75° and to 2° short of its way, red on (g);
/// with a path carried on past its end level instead of straight (`Open::at`),
/// red on (a) and (g) at testament's rings of diamonds;
/// with a line stopped at its node's drawn rectangle instead of the ring's
/// own line (`Projector::stop`), or half a unit or 2 short of that line or
/// 2 past it, red on (a) at the gap fixture's rings; with a cap centered on
/// its path's end, or the body laid as if it had none, red on (a) there;
/// with a text ring's inks read as its glyphs' boxes, red on (a) and (g) at
/// ecclesiastes' text frame; with no fan, red on the precondition that some
/// end is fanned. On genesis' lines of words:
/// with no space in their end air (`EndAir::at`), red on (a); with their
/// letters laid 6 units off their path, red on (g); with one line's spacing
/// at 3, red on (j). On cords' and braids' lines that cross: opened for
/// each other nowhere (`Wave::opens`), red on (h); with their letters laid
/// 16 units low (`InkLay::cluster`), red on (g) at the fanned ends too.
/// With the letters of a line of words left as its text lists them (`along`
/// gone), red on (a) and (g) at mandala's lines that run leftward; with one
/// of its lines opened by 15% more than those beside it, red on (j); with an
/// end off `OPENED_SHORT`, or one that keeps its air on it, red on (a).
#[test]
fn test_maps_hold_the_connector_rules() {
    /// The furthest a curve turns from its side's normal, in degrees (#450).
    const TURN_CAP: f32 = 65.0;
    /// The furthest the end glyph of a path held out stands from a glyph of
    /// its nearest neighbor as far out, as a share of the gap they need.
    const HELD_BESIDE: f32 = 1.35;
    /// How near to each other in `words_step`'s steepness two lines of words
    /// run alike.
    const LIKE: f32 = 0.05;
    let mut faults: Vec<String> = Vec::new();
    /// How far from the ring's line a glyph stands on it, canvas units: what
    /// the raster resolves.
    const ON_LINE: f32 = 0.25;
    let (mut measured, mut fanned, mut held, mut held_words, mut worded, mut crossed) = (0, 0, 0, 0, 0, 0);
    let mut over_holes = [0; 2];
    // Which `UNROUTED` entries a pair of paths that share a side met.
    let mut visited = vec![false; UNROUTED.len()];
    // Which `OPENED_SHORT` entries an end of a line of words met.
    let mut met = vec![false; OPENED_SHORT.len()];
    // How many lines of words were measured beside another as steep.
    let mut beside_like = 0;
    let mut maps = connector_texts();
    maps.push(("gaps in rings".to_string(), gap_fixture()));
    for (name, text) in maps {
        let doc = load(&text).unwrap_or_else(|e| panic!("{name} must load: {e}"));
        let (paths, frames, zoom) = drawn_paths(&doc);
        let own: Vec<f32> = paths
            .iter()
            .map(|p| median(p.inks.windows(2).map(|w| w[0].gap(&w[1])).collect()))
            .collect();
        let pitch: Vec<f32> = paths
            .iter()
            .map(|p| {
                median(
                    p.inks
                        .windows(2)
                        .map(|w| w[0].center().distance(w[1].center()))
                        .collect(),
                )
            })
            .collect();
        let end_ink = |p: &DrawnPath, k: usize| {
            if k == 0 {
                p.inks[0]
            } else {
                p.inks[p.inks.len() - 1]
            }
        };
        let next_ink = |p: &DrawnPath, k: usize| {
            if k == 0 {
                p.inks[1]
            } else {
                p.inks[p.inks.len() - 2]
            }
        };
        // Every end, and the ends that share each side.
        let mut ends: Vec<End> = Vec::new();
        let mut sides: std::collections::HashMap<(NodeId, [i32; 2]), Vec<usize>> = Default::default();
        for (i, p) in paths.iter().enumerate() {
            if p.inks.len() < 3 || p.curves.is_empty() {
                continue;
            }
            for k in 0..2 {
                let (first, last) = (p.curves[0], p.curves[p.curves.len() - 1]);
                let (start, tangent) = if k == 0 {
                    (first.point(0.0), first.derivative(0.0))
                } else {
                    (last.point(1.0), -last.derivative(1.0))
                };
                let (mid, normal) = side_of(&ink_bounds(&frames[&p.ends[k]]), start);
                let way = tangent.normalize_or_zero();
                let turn = way.dot(normal).clamp(-1.0, 1.0).acos().to_degrees();
                let key = (
                    p.ends[k],
                    [(mid.x * 10.0).round() as i32, (mid.y * 10.0).round() as i32],
                );
                sides.entry(key).or_default().push(ends.len());
                ends.push(End {
                    path: i,
                    k,
                    mid,
                    normal,
                    start,
                    way,
                    turn,
                });
            }
        }
        // The end glyph of an end's path as it would stand `reach` along the
        // path from the end.
        let ink_at = |end: &End, reach: f32| -> Option<Ink> {
            let p = &paths[end.path];
            let ink = end_ink(p, end.k);
            let (count, steps) = (p.curves.len(), 64);
            let at = (0..=count * steps).find_map(|s| {
                let s = if end.k == 0 { s } else { count * steps - s };
                let curve = (s / steps).min(count - 1);
                let point = p.curves[curve].point((s - curve * steps) as f32 / steps as f32);
                (point.distance(end.start) >= reach).then_some(point)
            })?;
            let off = at - ink.center();
            Some(Ink {
                min: ink.min + off,
                max: ink.max + off,
            })
        };
        // Whether a line of words shares each end's side, and how near its
        // end glyph a glyph of another path there would come that stood as
        // far out, as a share of the wider of their two gaps: what it is
        // held out for.
        let mut with_words = vec![false; ends.len()];
        let mut beside = vec![f32::INFINITY; ends.len()];
        for members in sides.values().filter(|m| m.len() > 1) {
            let words = members.iter().any(|&e| paths[ends[e].path].words);
            for &e in members {
                with_words[e] = words;
                let ink = end_ink(&paths[ends[e].path], ends[e].k);
                let reach = ink.center().distance(ends[e].start);
                beside[e] = members
                    .iter()
                    .filter(|&&o| ends[o].path != ends[e].path)
                    .filter_map(|&o| {
                        let gap = own[ends[e].path].max(own[ends[o].path]);
                        Some(ink.gap(&ink_at(&ends[o], reach)?) / gap)
                    })
                    .fold(f32::INFINITY, f32::min);
            }
        }
        for (e, end) in ends.iter().enumerate() {
            measured += 1;
            let p = &paths[end.path];
            let (ink, next) = (end_ink(p, end.k), next_ink(p, end.k));
            let tag = format!("{name} {} end {}", p.name, end.k);
            // (a)
            let near = frames[&p.ends[end.k]]
                .iter()
                .map(|f| ink.gap(f))
                .fold(f32::INFINITY, f32::min);
            let ratio = near / own[end.path];
            if with_words[e] {
                held_words += 1;
            } else if p.words {
                worded += 1;
                let half = (ink.max - ink.min) * 0.5;
                let air = (ink.center() - end.mid).dot(end.normal) - half.dot(end.normal.abs());
                let (least, most) = words_air(&p.inks, end.normal);
                let listed = OPENED_SHORT
                    .iter()
                    .position(|&l| l == (name.as_str(), p.name.as_str(), end.k));
                if let Some(entry) = listed {
                    met[entry] = true;
                }
                if listed.is_some() && air >= least {
                    faults.push(format!(
                        "(a) {tag}: listed as opened, and keeps its air: remove it from OPENED_SHORT"
                    ));
                } else if air > most || (air < least && listed.is_none()) {
                    faults.push(format!(
                        "(a) {tag}: {air:.2} from its frame's side, a line of words that owes it {least:.2} to {most:.2} (canvas units)"
                    ));
                }
            } else if ratio > 1.2 && on_ring_line(&ink, &frames[&p.ends[end.k]], end.normal, ON_LINE) {
                over_holes[usize::from(p.capped[end.k])] += 1;
            } else if ratio > 1.2 && beside[e].is_finite() {
                held += 1;
                if beside[e] > HELD_BESIDE {
                    faults.push(format!(
                        "(a) {tag}: {near:.2} from its frame, ×{ratio:.2} its own gap {:.2}, and its nearest neighbor ×{:.2} from it as far out (canvas units)",
                        own[end.path], beside[e]
                    ));
                }
            } else if !(0.8..=1.2).contains(&ratio) {
                faults.push(format!(
                    "(a) {tag}: {near:.2} from its frame, ×{ratio:.2} its own gap {:.2} (canvas units)",
                    own[end.path]
                ));
            }
            let step = ink.gap(&next) / own[end.path];
            if p.capped[end.k] && !p.words && !(0.8..=1.2).contains(&step) {
                faults.push(format!(
                    "(a) {tag}: its cap ×{step:.2} the line's own gap from the glyph before it"
                ));
            }
            // (g), but for the direction a straight path leaves and arrives
            // in, which is its own line's.
            if p.straight {
                let off = end.start.distance(end.mid) * zoom;
                if off > 0.5 {
                    faults.push(format!(
                        "(g) {tag}: straight, starts {off:.2}px off its side's midpoint"
                    ));
                }
            } else if end.turn > 0.5 {
                fanned += 1;
                let reach = ink.center() - end.start;
                let from = |way: Vec2| {
                    reach
                        .normalize_or_zero()
                        .dot(way)
                        .clamp(-1.0, 1.0)
                        .acos()
                        .to_degrees()
                };
                let cone = from(end.normal);
                let off = end.start.distance(end.mid) * zoom;
                let mut slack = 0.5 + raster_degrees(reach.length());
                if p.words {
                    slack += (0.5 * pitch[end.path]).atan2(reach.length()).to_degrees();
                }
                // The point lies on the frame's outermost ink. Where a corner
                // of its ring stands above the side's own, the end glyph
                // comes past the point to its gap from that, straight on.
                let astray = if reach.dot(end.normal) < 0.0 {
                    from(-end.way) > slack
                } else {
                    cone > end.turn + slack
                };
                if off > 0.5 || astray || end.turn > TURN_CAP + 0.01 {
                    faults.push(format!(
                        "(g) {tag}: fanned {:.1}°, starts {off:.2}px off its side's midpoint, its end glyph {cone:.1}° off the normal",
                        end.turn
                    ));
                }
            } else {
                let across = Vec2::new(-end.normal.y, end.normal.x);
                let aside = |ink: &Ink| (ink.center() - end.mid).dot(across).abs();
                let off = aside(&ink);
                let step = next.center() - ink.center();
                let angle = step
                    .normalize_or_zero()
                    .dot(end.normal)
                    .clamp(-1.0, 1.0)
                    .acos()
                    .to_degrees();
                let crooked = if p.words {
                    aside(&next) > 0.5 * pitch[end.path]
                } else {
                    angle > 10.0 + raster_degrees(step.length())
                };
                if off > 0.5 * pitch[end.path] || crooked {
                    faults.push(format!(
                        "(g) {tag}: {off:.2} off its side's midpoint (half a step {:.2}), its last step {angle:.1}° off the normal",
                        0.5 * pitch[end.path]
                    ));
                }
            }
        }
        // (h) every glyph of each two paths that share a side.
        for members in sides.values().filter(|m| m.len() > 1) {
            for (x, &a) in members.iter().enumerate() {
                for &b in &members[x + 1..] {
                    let (ea, eb) = (&ends[a], &ends[b]);
                    if ea.path == eb.path {
                        continue;
                    }
                    let gap = own[ea.path].max(own[eb.path]);
                    let (pa, pb) = (&paths[ea.path], &paths[eb.path]);
                    let (nearest, at) = nearest_between(&pa.inks, &pb.inks, gap);
                    let same = pa.ends == pb.ends || pa.ends == [pb.ends[1], pb.ends[0]];
                    if same && cross(&paths, pa.ends) {
                        crossed += 1;
                        if nearest <= 0.0 {
                            faults.push(format!(
                                "(h) {name} {} and {}: they cross, and their glyphs meet at {:.0?}",
                                pa.name,
                                pb.name,
                                at.unwrap_or_default()
                            ));
                        }
                        continue;
                    }
                    let listed = UNROUTED.iter().position(|&(map, x, y)| {
                        map == name && ((x == pa.name && y == pb.name) || (x == pb.name && y == pa.name))
                    });
                    if let Some(entry) = listed {
                        visited[entry] = true;
                    }
                    let listed = listed.is_some();
                    if listed && nearest >= 0.8 * gap {
                        faults.push(format!(
                            "(h) {name} {} and {}: listed as unrouted, and keep clear: remove them from UNROUTED",
                            pa.name, pb.name
                        ));
                    } else if !listed && nearest < 0.8 * gap {
                        faults.push(format!(
                            "(h) {name} {} and {}: their glyphs {nearest:.2} apart at {:.0?}, ×{:.2} their own gap {gap:.2} (canvas units)",
                            pa.name,
                            pb.name,
                            at.unwrap_or_default(),
                            nearest / gap
                        ));
                    }
                }
            }
        }
        // (j) one style, one ink gap; of words as steep, one step.
        type Steps = Vec<(usize, f32, f32)>;
        let mut styles: std::collections::BTreeMap<(&str, bool), Steps> = Default::default();
        for (i, p) in paths.iter().enumerate().filter(|(_, p)| p.inks.len() >= 3) {
            let (gap, steep) = if p.words {
                words_step(&p.inks)
            } else {
                (own[i], 0.0)
            };
            styles
                .entry((p.style.as_str(), p.words))
                .or_default()
                .push((i, gap, steep));
        }
        for ((style, words), lines) in &styles {
            for &(i, gap, steep) in lines {
                let like = lines.iter().filter(|(.., other)| (other - steep).abs() <= LIKE);
                let (count, sum) = like.fold((0, 0.0), |(n, sum), (_, gap, _)| (n + 1, sum + gap));
                beside_like += usize::from(*words && count > 1);
                let (mean, name_of) = (sum / count as f32, &paths[i].name);
                let off = (gap / mean - 1.0).abs();
                if off > 0.10 {
                    faults.push(format!(
                        "(j) {name} {name_of} {style}: {} {gap:.2}, {:.1}% off the mean {mean:.2} of the {count} paths like it",
                        if *words { "steps of" } else { "an ink gap of" },
                        off * 100.0
                    ));
                }
            }
        }
    }
    // An entry no two paths that share a side met — the map renumbered,
    // a path moved to another side — is checked by nothing.
    for (&(map, x, y), _) in UNROUTED.iter().zip(&visited).filter(|(_, &v)| !v) {
        faults.push(format!(
            "(h) {map} {x} and {y}: listed as unrouted, and no two paths that share a side are those"
        ));
    }
    for (&(map, path, k), _) in OPENED_SHORT.iter().zip(&met).filter(|(_, &v)| !v) {
        faults.push(format!(
            "(a) {map} {path} end {k}: listed as opened, and no line of words ends there"
        ));
    }
    // The faults first: a break says which rule it breaks.
    faults.sort();
    assert!(
        faults.is_empty(),
        "{} faults:\n{}",
        faults.len(),
        faults.join("\n")
    );
    assert!(
        measured > 0 && fanned > 0 && held > 0 && held_words > 0 && worded > 0 && beside_like > 0 && crossed > 0 && over_holes.iter().all(|&n| n > 2),
        "precondition: ends are measured ({measured}), some over a hole in a ring, bare and capped ({over_holes:?}), some fanned ({fanned}), some held out ({held}), some beside a line of words ({held_words}), some a line of words' ({worded}), some of those as steep as another ({beside_like}), and some lines cross ({crossed})"
    );
}

/// No connector or link passes through another node (the owner's
/// answer on #326, which fixes the maps rather than routing round a
/// node): no glyph of a path lies inside the reach — the box round the
/// frame's inks, or the drawn rectangle; for an ellipse, the ellipse in
/// that box (`inside_region`) — of a node other than its own two, on the
/// demo maps, testament and theme_demo — each path as laid, before any
/// node hides its glyphs (#332), since this holds the maps' layout.
/// `stress_long_edges` is left out: its long edges cross the rows they
/// span by design.
///
/// Controls: with Border Toolkit's children back in the two rows they had,
/// the second row straight under the first, red on testament: the paths
/// to the second row pass through the first. With Ishmael's sons back in
/// their row 158 units above him, red on testament: a row that near its
/// parent takes the paths to its far ends in at their sides, through
/// their neighbors. With frames' node 3, which draws no frame and is no
/// path's end, moved across the tilde link (to `[-60, -25]`), red on
/// frames: every node has a reach, not only the paths' ends. With
/// genesis' node 21, the star its second day's line starts from, moved 60
/// units into the ellipse it stands on the edge of, red on genesis.
#[test]
fn test_maps_draw_no_path_through_another_node() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("maps");
    let mut maps = demo_maps();
    for name in ["testament", "theme_demo"] {
        maps.push((name.to_string(), root.join(format!("{name}.mandala.json"))));
    }
    let mut faults: Vec<String> = Vec::new();
    let mut checked = 0;
    for (name, path) in maps {
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let doc = load(&text).unwrap_or_else(|e| panic!("{name} must load: {e}"));
        let (paths, frames, _) = drawn_paths(&doc);
        let reaches: Vec<(NodeId, Ink, bool)> = frames
            .iter()
            .filter(|(_, inks)| !inks.is_empty())
            .map(|(node, inks)| {
                let ellipse = resolve_node(doc.tree(), *node, &mut ()).shape == Shape::Ellipse;
                (*node, ink_bounds(inks), ellipse)
            })
            .collect();
        for p in &paths {
            let through = p.inks.iter().find_map(|ink| {
                reaches
                    .iter()
                    .find(|(node, reach, ellipse)| {
                        !p.ends.contains(node) && inside_region(ink, reach, *ellipse)
                    })
                    .map(|(node, ..)| (ink.center(), *node))
            });
            checked += p.inks.len();
            if let Some((at, node)) = through {
                faults.push(format!(
                    "{name} {}: a glyph at {at:.0?} inside node {node:?}'s reach",
                    p.name
                ));
            }
        }
    }
    assert!(checked > 0, "precondition: path glyphs are read");
    assert!(
        faults.is_empty(),
        "{} paths pass through another node:\n{}",
        faults.len(),
        faults.join("\n")
    );
}

/// Whether `ink` lies inside a node's region by more than its edge: its
/// reach box, or for an ellipse the ellipse inscribed in that box — the
/// point of the ink nearest the ellipse's center strictly inside it.
fn inside_region(ink: &Ink, reach: &Ink, ellipse: bool) -> bool {
    if ink.overlap(reach) <= 0.0 {
        return false;
    }
    if !ellipse {
        return true;
    }
    let center = (reach.min + reach.max) * 0.5;
    let half = (reach.max - reach.min) * 0.5;
    let nearest = center.clamp(ink.min, ink.max);
    ((nearest - center) / half).length() < 1.0
}

/// Whether a zoom window `node` holds `path`: every zoom `path` renders
/// at, `node` renders at too — an open bound holds any. Stated here on its
/// own, apart from the projector's.
fn holds(node: Option<ZoomWindow>, path: Option<ZoomWindow>) -> bool {
    let Some(node) = node else { return true };
    let path = path.unwrap_or(ZoomWindow { min: None, max: None });
    let low = node.min.is_none_or(|n| path.min.is_some_and(|p| n <= p));
    let high = node.max.is_none_or(|n| path.max.is_some_and(|p| n >= p));
    low && high
}

/// A node's region (#332) as its layers draw it, in two parts — the box
/// round its sections' glyph cells, each laid-out glyph's advance by its
/// line's height, no glyph of whitespace; and the box round its rings'
/// rasterized inks, and whether that part is an ellipse — with the node's
/// opacity carried down the tree from its own and its ancestors', and its
/// zoom window.
struct Region {
    text: Option<Ink>,
    rings: Option<(Ink, bool)>,
    opacity: f32,
    zoom: Option<ZoomWindow>,
}

/// Every node's region that has a part.
fn regions(doc: &Document) -> std::collections::HashMap<NodeId, Region> {
    let mut layers = GlyphLayers::new();
    let projector = with_fonts(|fs| {
        let projector = Projector::project_full(doc, &mut layers, fs);
        hold_layers(&layers, fs);
        projector
    });
    let tree = doc.tree();
    let node_of = |mut id: NodeId| loop {
        if matches!(doc.get(id), Some(DocElement::Node(_))) {
            return Some(id);
        }
        id = tree.node(id).and_then(|n| n.parent())?;
    };
    let mut boxes: std::collections::HashMap<NodeId, (Option<Ink>, Option<Ink>)> = Default::default();
    let join = |a: Option<Ink>, b: Ink| {
        Some(a.map_or(b, |a| Ink {
            min: a.min.min(b.min),
            max: a.max.max(b.max),
        }))
    };
    let mut swash = SwashCache::new();
    for layer in [Layer::Sections, Layer::Frames] {
        let t = layers.tree(layer);
        for glyph in t.root().descendants(t.arena()) {
            let Some(run) = t.arena()[glyph].get().glyph_run() else {
                continue;
            };
            let Some(node) = projector.element_of(layer, glyph).and_then(node_of) else {
                continue;
            };
            let entry = boxes.entry(node).or_default();
            match run.shaped() {
                RunShape::Box(_) => {
                    if let Some(cells) = text_cells(run) {
                        entry.0 = join(entry.0, cells);
                    }
                }
                RunShape::Path { .. } => {
                    for ink in read(run, &mut swash).into_iter().filter_map(|g| g.0) {
                        entry.1 = join(entry.1, ink);
                    }
                }
            }
        }
    }
    // A node's opacity times every ancestor's, carried down from the root.
    let opacity = |node: NodeId| {
        let mut product = 1.0f32;
        let mut at = Some(node);
        while let Some(id) = at {
            if let Some(DocElement::Node(data)) = doc.get(id) {
                product *= data.opacity.clamp(0.0, 1.0);
            }
            at = tree.node(id).and_then(|n| n.parent());
        }
        product
    };
    boxes
        .into_iter()
        .filter(|(_, (text, rings))| text.is_some() || rings.is_some())
        .map(|(node, (text, rings))| {
            let ellipse = resolve_node(tree, node, &mut ()).shape == Shape::Ellipse;
            let zoom = match doc.get(node) {
                Some(DocElement::Node(data)) => data.zoom,
                _ => None,
            };
            let region = Region {
                text,
                rings: rings.map(|r| (r, ellipse)),
                opacity: opacity(node),
                zoom,
            };
            (node, region)
        })
        .collect()
}

/// A fixture for the labels' hidden direction, which no shipped map
/// exercises: Alpha's connector to Omega carries a label at its middle,
/// and a third node, Over, sits on it.
const LABEL_FIXTURE: &str = r#"{"format": 1, "name": "a label under a node", "nodes": [
    {"id": 1, "position": [0.0, 0.0], "sections": [{"size": 24, "spans": [{"text": "Alpha"}]}]},
    {"id": 2, "parent": 1, "position": [800.0, 0.0], "sections": [{"size": 24, "spans": [{"text": "Omega"}]}],
     "connector": {"straight": true, "label": {"t": 0.5, "spans": [{"text": "a label on the path"}]}}},
    {"id": 3, "position": [360.0, -6.0], "sections": [{"size": 24, "spans": [{"text": "Over"}]}]}
]}"#;

/// Nodes hide the glyphs of the paths behind them, and no others (#332),
/// on every map the connector rules are checked on: no glyph a path's
/// layer draws lies inside the region of a node other than its own two
/// that is drawn wherever the path is — opacity above 0, carried down the
/// tree, and a zoom window that `holds` the path's — the box round its
/// text's cells, or the box round its rings' inks by its outline
/// (`regions`, `inside_region`); and every glyph it leaves out lies within
/// its own gap of one, measured as the projector measures it but from the
/// rasterized inks: a quarter of the gap more, for the slack a `repeat`
/// path spreads over its gaps, and half a point for the raster.
///
/// A path's label is held the same way: no label the labels layer draws
/// has its text's cells (`text_cells`) inside such a region, and every
/// label laid and not drawn meets one, within half a point for the
/// raster. Testament draws labels and hides none, as does every shipped
/// map, so the hidden direction is held on a fixture built here — a
/// label under a third node's text — rather than on a demo map changed to
/// carry one. And a path's own label, drawn, wins over its line (#340):
/// no glyph the path's body draws (its caps, read as their own elements,
/// are not held here) comes within its own gap of the label's text
/// cells — three quarters of it, for the raster — and a glyph left out
/// near no other node lies within the margin of its own label; some label
/// on these maps is drawn on its own path (testament's).
///
/// Controls: with a node's region its text alone, red on the glyphs drawn
/// inside its rings on `stress_long_edges`; with the margin three gaps,
/// red on the glyphs left out that no node is near; with `hide` leaving
/// every glyph in, red on the precondition; with a label never hidden, red
/// on the fixture's label drawn inside the region; with every label hidden,
/// red on testament's labels left out with no node there.
#[test]
fn test_maps_hide_only_the_glyphs_behind_other_nodes() {
    let mut faults: Vec<String> = Vec::new();
    let (mut hidden, mut labels, mut labels_behind, mut on_path) = (0, 0, 0, 0);
    let mut maps = connector_texts();
    maps.push(("a label under a node".to_string(), LABEL_FIXTURE.to_string()));
    for (name, text) in maps {
        let doc = load(&text).unwrap_or_else(|e| panic!("{name} must load: {e}"));
        let (paths, _, _) = drawn_paths(&doc);
        let regions = regions(&doc);
        for p in &paths {
            let others: Vec<(Ink, bool)> = regions
                .iter()
                .filter(|(node, r)| !p.ends.contains(node) && r.opacity > 0.0 && holds(r.zoom, p.zoom))
                .flat_map(|(_, r)| r.text.map(|t| (t, false)).into_iter().chain(r.rings))
                .collect();
            let own = median(p.inks.windows(2).map(|w| w[0].gap(&w[1])).collect());
            let margin = own * 1.25 + 0.5;
            // The path's own label, drawn: text that wins over its line (#340).
            let label = p.label.filter(|&(_, drawn)| drawn).map(|(text, _)| text);
            if label.is_some_and(|text| p.inks.iter().any(|i| i.gap(&text) <= margin)) {
                on_path += 1;
            }
            for ink in &p.drawn {
                if let Some((reach, _)) = others.iter().find(|(r, ellipse)| inside_region(ink, r, *ellipse)) {
                    faults.push(format!(
                        "{name} {}: a glyph drawn at {:.0?} inside the region at {:.0?}",
                        p.name,
                        ink.center(),
                        reach.min
                    ));
                }
                if label.is_some_and(|text| ink.gap(&text) < own * 0.75) {
                    faults.push(format!(
                        "{name} {}: a glyph drawn at {:.0?} within its gap of its own label",
                        p.name,
                        ink.center()
                    ));
                }
            }
            let left_out = p
                .inks
                .iter()
                .filter(|i| !p.drawn.iter().any(|d| d.min == i.min && d.max == i.max));
            for ink in left_out {
                hidden += 1;
                if label.is_some_and(|text| ink.gap(&text) <= margin) {
                    continue;
                }
                if !others.iter().any(|(r, _)| ink.gap(r) <= margin) {
                    faults.push(format!(
                        "{name} {}: a glyph at {:.0?} left out, no other node within {margin:.2}",
                        p.name,
                        ink.center()
                    ));
                }
            }
            if let Some((text, drawn)) = p.label {
                labels += 1;
                let inside = others
                    .iter()
                    .any(|(r, ellipse)| inside_region(&text, r, *ellipse));
                let near = others.iter().any(|(r, _)| text.gap(r) <= 0.5);
                if drawn && inside {
                    faults.push(format!(
                        "{name} {}: its label drawn inside a node's region",
                        p.name
                    ));
                }
                if inside || !drawn {
                    labels_behind += 1;
                }
                if !drawn && !near {
                    faults.push(format!(
                        "{name} {}: its label left out, no other node there",
                        p.name
                    ));
                }
            }
        }
    }
    assert!(hidden > 0, "precondition: some path runs behind a node");
    assert!(labels > 0, "precondition: some path has a label");
    assert!(labels_behind > 0, "precondition: some label is behind a node");
    assert!(on_path > 0, "precondition: some label is drawn on its own path");
    assert!(
        faults.is_empty(),
        "{} faults:\n{}",
        faults.len(),
        faults.join("\n")
    );
}
