// SPDX-License-Identifier: MPL-2.0

//! The files the browser's bound on a file's length is held to —
//! shared by `tests/format_memory.rs`, which reads them natively, and
//! the wasm32 probe (`tests/wasm_font_lock/probe.rs`), which measures
//! them in a real WebAssembly engine, under the allocator and the
//! pointer width the browser has. What a map costs once it is drawn is
//! `drawn_memory`'s, beside the glyph layers it is drawn into.
//!
//! **What a file costs before anything is counted.** The counts are
//! known once the text is read, so the length of the text has a bound of
//! its own, derived from the same budget:
//! `WASM32_LOAD_BYTES_PER_TEXT_BYTE` is the most a load, and the save
//! after it, needs per byte of the file. [`TEXT_SHAPES`] are the
//! costliest files per byte, and [`check_text`] pins the constant to
//! them.
//!
//! **Measured at the worst point.** Every container doubles as it
//! grows, so what it holds per entry depends on where in its growth it
//! is. Each shape is measured just past a power of two of what it is
//! dense in, right after its largest container has doubled.

use crate::document::format::{load, save, WASM32_LOAD_BYTES_PER_TEXT_BYTE};
use crate::document::ids::Document;
use crate::document::writer::Budget;

/// The text shapes: few elements, a long text, or a header that is all
/// text and no element.
pub const TEXT_SHAPES: [&str; 3] = [
    // One node, one span, one long text.
    "text",  // A theme of 4096 variables in as many variants as the length takes.
    "theme", // One palette of many groups.
    "palettes",
];

/// The text length each text shape is measured just past.
pub const TEXT_POINT: usize = (1 << 22) + 1;

/// The text of a text shape about `length` bytes long.
pub fn text_text(shape: &str, length: usize) -> String {
    let one = r#"{"id":1,"position":[0,0]}"#;
    let mut text = String::with_capacity(length + 256);
    match shape {
        "text" => {
            text.push_str(
                r#"{"format":1,"name":"m","nodes":[{"id":1,"position":[0,0],"sections":[{"spans":[{"text":""#,
            );
            let fill = length.saturating_sub(text.len() + 8);
            text.extend(std::iter::repeat_n('a', fill));
            text.push_str(r#""}]}]}]}"#);
        }
        "theme" => {
            // Variables `v0`.. in every variant; variants `a0`, `a1`, ...
            // until the text is long enough.
            const VARIABLES: usize = 4096;
            text.push_str(r#"{"format":1,"name":"m","theme":{"active":"a0","variants":{"#);
            let mut variant = 0;
            while text.len() < length {
                if variant > 0 {
                    text.push(',');
                }
                text.push_str(&format!(r#""a{variant}":{{"#));
                for v in 0..VARIABLES {
                    if v > 0 {
                        text.push(',');
                    }
                    text.push_str(&format!(r##""v{v}":"#000000""##));
                }
                text.push('}');
                variant += 1;
            }
            text.push_str(&format!("}}}},\"nodes\":[{one}]}}"));
        }
        _ => {
            // "palettes": one palette of groups naming one variable.
            text.push_str(
                r##"{"format":1,"name":"m","theme":{"active":"a","variants":{"a":{"a":"#000000"}}},"palettes":{"p":["##,
            );
            let mut group = 0;
            while text.len() < length {
                if group > 0 {
                    text.push(',');
                }
                text.push_str(r#"{"frame":"var(a)","text":"var(a)"}"#);
                group += 1;
            }
            text.push_str(&format!("]}},\"nodes\":[{one}]}}"));
        }
    }
    text
}

/// What the limit counts of `doc`, as the document keeps it.
pub fn counted(doc: &Document) -> Budget {
    doc.derived().budget
}

/// How many elements `doc` holds, its root included, and how many
/// definitions: what the builder counts as an element.
pub fn elements_of(doc: &Document) -> u64 {
    let definitions = doc.definitions();
    (doc.tree().descendants().count()
        + definitions.edits.len()
        + definitions.presentations.len()
        + definitions.verbs.len()) as u64
}

/// The cost `measured` shows per byte of a file: the most any text shape
/// needs per byte, loading it or saving it after.
pub fn cost_per_byte(measured: &[Measured]) -> f64 {
    measured
        .iter()
        .map(|m| (m.load as f64 / m.text_in as f64).max(m.both as f64 / m.text() as f64))
        .fold(0.0, f64::max)
}

/// Whether [`WASM32_LOAD_BYTES_PER_TEXT_BYTE`] is the cost `measured`
/// shows, rounded up to a whole byte. Every text shape must have been
/// measured.
pub fn check_text(measured: &[Measured]) -> Result<(), String> {
    for shape in TEXT_SHAPES {
        if !measured.iter().any(|m| m.shape == shape) {
            return Err(format!("{shape} was not measured"));
        }
    }
    let cost = cost_per_byte(measured);
    let pinned = WASM32_LOAD_BYTES_PER_TEXT_BYTE as f64;
    if !(cost <= pinned && pinned - cost < 1.0) {
        return Err(format!(
            "a file costs {cost:.2} bytes per byte; WASM32_LOAD_BYTES_PER_TEXT_BYTE is {pinned}: pin it again"
        ));
    }
    Ok(())
}

/// What loading and saving one text shape needs in memory.
#[derive(Clone, Debug)]
pub struct Measured {
    /// The shape.
    pub shape: String,
    /// The text read.
    pub text_in: u64,
    /// The text written.
    pub text_out: u64,
    /// The peak while it loads, the text included.
    pub load: u64,
    /// The peak while it loads and is then saved.
    pub both: u64,
}

impl Measured {
    /// The line a measuring process reports.
    pub fn line(&self) -> String {
        format!(
            "MEASURED {} {} {} {} {}",
            self.shape, self.text_in, self.text_out, self.load, self.both
        )
    }

    /// The measurement a [`Self::line`] reports.
    pub fn parse(line: &str) -> Option<Measured> {
        let mut words = line.strip_prefix("MEASURED ")?.split(' ');
        let shape = words.next()?.to_string();
        let mut number = || words.next()?.parse::<u64>().ok();
        Some(Measured {
            shape,
            text_in: number()?,
            text_out: number()?,
            load: number()?,
            both: number()?,
        })
    }

    /// The longer of the text read and the text written.
    pub fn text(&self) -> u64 {
        self.text_in.max(self.text_out)
    }
}

/// Load and save the text shape `shape`, reporting the peaks `peak`
/// reads after each against `base`, the heap before the text was made.
/// `peak` reads a high-water mark: the allocator's on native, the
/// module's memory on wasm32.
pub fn measure(shape: &str, base: u64, peak: impl Fn() -> u64) -> Measured {
    let text = text_text(shape, TEXT_POINT);
    let text_in = text.len() as u64;
    let doc = load(&text).unwrap_or_else(|error| panic!("{shape}: {error}"));
    let load_peak = peak().saturating_sub(base);
    drop(text);
    let saved = save(&doc).unwrap_or_else(|error| panic!("{shape}: {error}"));
    let both = peak().saturating_sub(base);
    Measured {
        shape: shape.to_string(),
        text_in,
        text_out: saved.len() as u64,
        load: load_peak,
        both,
    }
}
