// SPDX-License-Identifier: MPL-2.0

//! The maps the browser's memory limit is held to: what a map needs once
//! it is loaded, projected and copied by the renderer. The wasm32 probe
//! (`tests/wasm_font_lock/probe.rs`) draws them in a real WebAssembly
//! engine, under the allocator and the pointer width the browser has,
//! and `tests/wasm_font_lock.rs` judges what it reports.
//!
//! **What a drawn map costs** (ruling B20.1 on #320). A map in the
//! browser is loaded, projected and copied by the renderer, and all
//! three are in memory together. The limit reads that from two counts:
//! `elements × WASM32_BYTES_PER_ELEMENT + string bytes ×
//! WASM32_BYTES_PER_STRING_BYTE`
//! ([`Budget::cost`](crate::document::writer::Budget::cost)). Each of
//! [`DRAWN_SHAPES`] is dense in one kind of content, and [`check_drawn`]
//! holds what each needs under what the limit counts for it. The shapes
//! are those whose cost a count bounds. A frame that repeats its glyphs,
//! a very long line and a deep stack of nodes on one place draw as many
//! glyphs as they are long, whatever the counts say: those are not the
//! limit's (#420, #316, #414), and no shape here is one.
//!
//! **Where each is measured.** Every container doubles as it grows, so
//! what a map needs per element, or per byte, depends on where it stands
//! between two doublings. The elements are taken just past a power of
//! two, the costliest place; so is the most that the limit accepts,
//! whose 262,144 elements are one. The text is taken at a quarter of the
//! most the limit accepts, so that it stands where that text stands: a
//! shorter one just past a power of two needs more per byte (456), and
//! still less in all.

use crate::document::format::{
    load, WASM32_BYTES_PER_ELEMENT, WASM32_BYTES_PER_STRING_BYTE, WASM32_MEMORY_BUDGET,
};
use crate::document::tests::format_memory_shapes::counted;
use crate::font::fonts::FontSystemLease;
use crate::gfx_structs::element::GfxElement;
use crate::gfx_structs::run::GlyphRunData;
use crate::projection::{GlyphLayers, Layer, Projector};
use rustc_hash::FxHashMap;

/// The drawn shapes: the costliest maps per element that a count
/// bounds, and the costliest per byte of text.
pub const DRAWN_SHAPES: [&str; 8] = [
    // Every node under node 1: a node and a connector each.
    "fan",
    // Each node under the one before: the tree as deep as the map.
    "chain",
    // A laid-out tree, twenty children to a parent, a word of its own on
    // each: the costliest per element of all.
    "tree",
    // That tree with every connector drawn at its two nodes only, a trail
    // and the words of the other node at each (#421).
    "far_tree",
    // One node holding every ring, one glyph each and no two of one size.
    "one_rings",
    // One node holding every section.
    "one_sections",
    // Sections of 100 spans, each a glyph at a size of its own.
    "sizes",
    // One node, one span, one long text of words.
    "words",
];

/// The elements a shape is measured with: just past a power of two
/// of elements.
const DRAWN_ELEMENTS: u32 = (1 << 14) + 1;

/// The elements `"tree"` is measured with: fewer, since each of its
/// nodes is shaped and laid by itself.
const TREE_ELEMENTS: u32 = (1 << 11) + 1;

/// The text length `"words"` is measured with: a quarter of the longest
/// text the limit accepts, two doublings under it.
const DRAWN_TEXT: usize = (WASM32_MEMORY_BUDGET / WASM32_BYTES_PER_STRING_BYTE / 4) as usize;

/// `length` letters and spaces, the same for one `seed` and unlike for
/// another, so that nodes share no shaping.
fn words(seed: u32, length: usize) -> String {
    let mut text = String::with_capacity(length);
    let mut state = seed.wrapping_mul(2_654_435_761);
    while text.len() < length {
        state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        text.push(char::from(b'a' + ((state >> 16) % 26) as u8));
        if (state >> 24).is_multiple_of(6) && text.len() + 1 < length {
            text.push(' ');
        }
    }
    text
}

/// One node named `id`, under `parent` when that is not 0, with
/// `content` after its position.
fn node(id: u32, parent: u32, position: [u32; 2], content: &str) -> String {
    let parent = match parent {
        0 => String::new(),
        parent => format!(r#","parent":{parent}"#),
    };
    let [x, y] = position;
    format!(r#"{{"id":{id}{parent},"position":[{x},{y}]{content}}}"#)
}

/// `count` rows, each `row` of its index, separated by commas.
fn rows(count: u32, row: impl Fn(u32) -> String) -> String {
    (0..count).map(row).collect::<Vec<_>>().join(",")
}

/// The text of a drawn shape.
pub fn drawn_text(shape: &str) -> String {
    let n = DRAWN_ELEMENTS;
    let one = |content: String| format!("{},{}", node(1, 0, [0, 0], &content), node(2, 0, [300, 0], ""));
    let nodes = match shape {
        // A node and its connector are two elements.
        "fan" => rows(n.div_ceil(2), |i| node(i + 1, i.min(1), [0, 0], "")),
        "chain" => rows(n.div_ceil(2), |i| node(i + 1, i, [0, 0], "")),
        // A node, its connector, its section and its span are four.
        "tree" | "far_tree" => rows(TREE_ELEMENTS.div_ceil(4), |i| {
            let parent = if i == 0 { 0 } else { (i - 1) / 20 * 20 + 1 };
            let label = words(i + 1, 3);
            let content = format!(r#","sections":[{{"spans":[{{"text":"{label}"}}]}}]"#);
            node(i + 1, parent, [i % 40 * 200, i / 40 * 80], &content)
        }),
        "one_rings" => {
            // A ring and its span are two elements.
            let rings = rows(n.div_ceil(2), |i| {
                let size = 0.5 + f64::from(i) * 1e-5;
                format!(r#"{{"fit":"fit","size":{size:.5},"spans":[{{"text":"x"}}]}}"#)
            });
            one(format!(r#","min_size":[200,60],"frame":{{"rings":[{rings}]}}"#))
        }
        "one_sections" => one(format!(r#","sections":[{}]"#, rows(n, |_| "{}".to_string()))),
        "sizes" => rows(n.div_ceil(100), |i| {
            let spans = rows(100, |j| {
                let size = 10.0 + f64::from((i * 100 + j) % 977) / 100.0;
                format!(r#"{{"text":"a","size":{size}}}"#)
            });
            node(
                i + 1,
                i.min(1),
                [0, 0],
                &format!(r#","sections":[{{"spans":[{spans}]}}]"#),
            )
        }),
        "words" => {
            let text = words(1, DRAWN_TEXT);
            one(format!(r#","sections":[{{"spans":[{{"text":"{text}"}}]}}]"#))
        }
        other => panic!("no drawn shape is named {other}"),
    };
    let defaults = match shape {
        "far_tree" => r#""defaults":{"portal_beyond":1},"#,
        _ => "",
    };
    format!(r#"{{"format":1,"name":"m",{defaults}"nodes":[{nodes}]}}"#)
}

/// One element of a layer, as the renderer keeps it: where each layer
/// has it, and its run's data (`src/application/renderer/layers/`).
struct Slot {
    _id: crate::arena::NodeId,
    _layers: [Option<u32>; 5],
    _run: Option<(GlyphRunData, u64)>,
}

/// What the renderer keeps of `layers`: a slot for each element, and
/// where each element's slot is.
fn renderer_copy(layers: &GlyphLayers) -> Vec<(Vec<Slot>, FxHashMap<crate::arena::NodeId, u32>)> {
    let copy = |layer: &Layer| {
        let tree = layers.tree(*layer);
        let arena = tree.arena();
        let count = arena.live_count();
        let mut slots = Vec::with_capacity(count);
        let mut places = FxHashMap::with_capacity_and_hasher(count, Default::default());
        for id in tree.root().descendants(arena) {
            places.insert(id, slots.len() as u32);
            let run = match arena[id].get() {
                GfxElement::GlyphRun { run, .. } => Some((GlyphRunData::clone(run), 0)),
                _ => None,
            };
            slots.push(Slot {
                _id: id,
                _layers: [None; 5],
                _run: run,
            });
        }
        (slots, places)
    };
    Layer::ALL.iter().map(copy).collect()
}

/// What one map needs in memory, drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Drawn {
    /// The shape.
    pub shape: String,
    /// The elements the limit counts.
    pub elements: u64,
    /// The bytes of strings the limit counts.
    pub text: u64,
    /// The peak while it is loaded, projected and copied.
    pub peak: u64,
}

impl Drawn {
    /// The line a measuring process reports.
    pub fn line(&self) -> String {
        format!(
            "DRAWN {} {} {} {}",
            self.shape, self.elements, self.text, self.peak
        )
    }

    /// The measurement a [`Self::line`] reports.
    pub fn parse(line: &str) -> Option<Drawn> {
        let mut words = line.strip_prefix("DRAWN ")?.split(' ');
        let shape = words.next()?.to_string();
        let mut number = || words.next()?.parse::<u64>().ok();
        Some(Drawn {
            shape,
            elements: number()?,
            text: number()?,
            peak: number()?,
        })
    }
}

/// Load `shape`, project it and copy it as the renderer does, reporting
/// the most memory `peak` saw above what it reads once the fonts are
/// loaded: those are the program's, not the map's.
pub fn draw(shape: &str, peak: impl Fn() -> u64) -> Drawn {
    let mut fonts = FontSystemLease::new("drawn_memory::draw");
    // The first flow takes the font lock and builds what every map uses.
    let small = load(r#"{"format":1,"name":"m","nodes":[{"id":1,"position":[0,0],"sections":[{"spans":[{"text":"a"}]}]}]}"#).unwrap_or_else(|error| panic!("{error}"));
    let _ = Projector::project_full(&small, &mut GlyphLayers::new(), &mut fonts);
    drop(small);
    let base = peak();
    let text = drawn_text(shape);
    let doc = load(&text).unwrap_or_else(|error| panic!("{shape}: {error}"));
    drop(text);
    let mut layers = GlyphLayers::new();
    let projector = Projector::project_full(&doc, &mut layers, &mut fonts);
    let copy = renderer_copy(&layers);
    let peak = peak().saturating_sub(base);
    drop((copy, projector));
    let budget = counted(&doc);
    Drawn {
        shape: shape.to_string(),
        elements: budget.elements,
        text: budget.text,
        peak,
    }
}

/// Whether the limit's two costs, `per_element` and `per_string_byte`,
/// cover what every map in `drawn` needs. The first map they do not
/// cover is the error.
fn costs_cover(drawn: &[Drawn], per_element: u64, per_string_byte: u64) -> Result<(), String> {
    for m in drawn {
        let counted = m.elements * per_element + m.text * per_string_byte;
        if m.peak > counted {
            return Err(format!(
                "{}: drawn, it needs {} bytes, and {per_element} for each of its {} elements with \
                 {per_string_byte} for each of its {} bytes of strings is {counted}",
                m.shape, m.peak, m.elements, m.text
            ));
        }
    }
    Ok(())
}

/// Whether `drawn`, every one of [`DRAWN_SHAPES`], holds the limit's two
/// costs: [`WASM32_BYTES_PER_ELEMENT`] and
/// [`WASM32_BYTES_PER_STRING_BYTE`] cover every map, and half of either
/// does not. The second half is what shows that something was drawn: a
/// probe that measured nothing would find any cost enough.
pub fn check_drawn(drawn: &[Drawn]) -> Result<(), String> {
    for shape in DRAWN_SHAPES {
        if !drawn.iter().any(|m| m.shape == shape) {
            return Err(format!("{shape} was not drawn"));
        }
    }
    let (element, string) = (WASM32_BYTES_PER_ELEMENT, WASM32_BYTES_PER_STRING_BYTE);
    costs_cover(drawn, element, string)
        .map_err(|why| format!("{why}: the browser's limit accepts maps it cannot hold"))?;
    for (name, element, string) in [
        ("WASM32_BYTES_PER_ELEMENT", element / 2, string),
        ("WASM32_BYTES_PER_STRING_BYTE", element, string / 2),
    ] {
        if costs_cover(drawn, element, string).is_ok() {
            return Err(format!(
                "half of {name} covers every map drawn: either the maps are not drawn as they \
                 were, or a map now costs far less and the browser may open larger ones"
            ));
        }
    }
    Ok(())
}
