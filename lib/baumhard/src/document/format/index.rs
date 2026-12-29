// SPDX-License-Identifier: MPL-2.0

//! Phase 2 of a load (design B.14 steps 4–9): one parse of the whole
//! text that finds each top-level value, and each node, without
//! building anything.
//!
//! **Each value is captured as an extent**: a `&RawValue` borrowed from
//! the text, which is zero-copy. Capturing one checks its JSON syntax,
//! and serde_json skips a nested value iteratively, so a hostile nesting
//! costs memory proportional to the text and never stack. `nodes` is
//! captured as one extent per element. What this phase holds beside the
//! text is one fat pointer per node and nine per map.
//!
//! **Why index rather than stream.** A loader that built each node as
//! the reader reached it would need the theme, palettes and verbs to
//! come before `nodes` in the text, so the order of the keys would
//! matter: a file run through `jq -S` puts `nodes` first and would no
//! longer load. Indexing reads the node text twice, once here and once
//! to parse it, which is still O(text); in return the order of keys
//! never matters, every node has an exact place in the text, each node
//! is parsed on its own (which is what bounds the reader's nesting
//! count per node, design B.7), and a syntax error anywhere is reported
//! before any semantic one, so a truncated file says it is truncated.
//!
//! Then `format` is read and checked before any other key, wherever it
//! sits in the object, and a key the format does not define is refused
//! only once `format` has said this build reads the file: a newer
//! file's keys may legitimately be unknown here.

use crate::document::bounds::BoundError;
use crate::document::format::context::{offset_at, offset_in, position_at, within};
use crate::document::format::error::{
    render_parse_path, LoadError, LoadErrorKind, NodeContext, Seg, TextPosition,
};
use crate::document::format::rows;
use crate::document::format::spelling::Named;
use crate::document::format::strict;
use serde::de::{self, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_path_to_error::Segment;
use std::fmt;

/// The newest `format` this build reads, and the one it writes.
pub const FORMAT: u64 = 1;

/// The top-level keys of a file, in the order the saver writes them
/// (design B.3).
pub(crate) const TOP_LEVEL_KEYS: [&str; 10] = [
    "format",
    "name",
    "theme",
    "background",
    "palettes",
    "defaults",
    "edits",
    "presentations",
    "verbs",
    "nodes",
];

/// Where `nodes` is in [`TOP_LEVEL_KEYS`]: last, and held apart from
/// the other values' extents.
const NODES: usize = TOP_LEVEL_KEYS.len() - 1;

/// A text, indexed: the extent of each top-level value, and of each
/// node.
pub(crate) struct MapIndex<'t> {
    /// The whole text, which every extent is a slice of.
    pub text: &'t str,
    /// The extent of each top-level key's value but `nodes`, in
    /// [`TOP_LEVEL_KEYS`] order; `None` for a key the text leaves out.
    pub values: [Option<&'t RawValue>; 9],
    /// The extent of each node, in list order.
    pub nodes: Vec<&'t RawValue>,
}

impl<'t> MapIndex<'t> {
    /// The extent of the top-level `key`'s value, if the text has one.
    pub fn value(&self, key: &str) -> Option<&'t RawValue> {
        TOP_LEVEL_KEYS
            .iter()
            .position(|known| *known == key)
            .and_then(|slot| self.values.get(slot).copied().flatten())
    }
}

/// What the top-level visitor has found so far, and what stopped it.
#[derive(Default)]
struct Found<'t> {
    values: [Option<&'t RawValue>; 9],
    nodes: Option<Vec<&'t RawValue>>,
    /// The first key the format does not define.
    unknown: Option<String>,
    /// Every key the format does not define, so that one written twice
    /// is found.
    unknown_seen: crate::document::keyed::KeyedSet<String>,
    /// The key whose value the reader is inside, for the path of an
    /// error it raises there.
    at: Option<String>,
    /// The node the reader is inside, when `at` is `nodes`.
    node: Option<usize>,
    /// A key written twice: what stopped the visitor, if anything did.
    duplicate: Option<String>,
}

/// The top-level object, read key by key into [`Found`].
struct TopLevel<'a, 't>(&'a mut Found<'t>);

impl<'de: 't, 't> DeserializeSeed<'de> for TopLevel<'_, 't> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_map(self)
    }
}

impl<'de: 't, 't> Visitor<'de> for TopLevel<'_, 't> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an object, the map")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let found = self.0;
        while let Some(key) = map.next_key::<String>()? {
            let slot = TOP_LEVEL_KEYS.iter().position(|known| *known == key);
            let repeated = match slot {
                Some(NODES) => found.nodes.is_some(),
                Some(slot) => found.values.get(slot).is_some_and(Option::is_some),
                None => found.unknown_seen.contains(&key),
            };
            if repeated {
                found.duplicate = Some(key);
                return Err(de::Error::custom("a key appears twice"));
            }
            match slot {
                Some(NODES) => map.next_value_seed(Nodes(&mut *found))?,
                Some(slot) => map.next_value_seed(ValueExtent {
                    found: &mut *found,
                    slot,
                    key,
                })?,
                None => map.next_value_seed(Skip {
                    found: &mut *found,
                    key,
                })?,
            }
        }
        Ok(())
    }
}

/// A known top-level key's value, captured as its extent into `slot`.
/// The reader has read the `:` when it hands the value over, so a syntax
/// error from here on is inside the value, and its path is the key.
struct ValueExtent<'a, 't> {
    found: &'a mut Found<'t>,
    slot: usize,
    key: String,
}

impl<'de: 't, 't> DeserializeSeed<'de> for ValueExtent<'_, 't> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        self.found.at = Some(self.key);
        let value = <&'de RawValue>::deserialize(deserializer)?;
        if let Some(entry) = self.found.values.get_mut(self.slot) {
            *entry = Some(value);
        }
        self.found.at = None;
        Ok(())
    }
}

/// A top-level key the format does not define: its value is skipped,
/// and the key remembered for the refusal that follows `format`.
struct Skip<'a, 't> {
    found: &'a mut Found<'t>,
    key: String,
}

impl<'de: 't, 't> DeserializeSeed<'de> for Skip<'_, 't> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        self.found.at = Some(self.key.clone());
        IgnoredAny::deserialize(deserializer)?;
        self.found.at = None;
        if self.found.unknown.is_none() {
            self.found.unknown = Some(self.key.clone());
        }
        self.found.unknown_seen.insert(self.key);
        Ok(())
    }
}

/// The `nodes` array, read element by element as extents.
struct Nodes<'a, 't>(&'a mut Found<'t>);

impl<'de: 't, 't> DeserializeSeed<'de> for Nodes<'_, 't> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        self.0.at = Some("nodes".to_string());
        self.0.nodes = Some(Vec::new());
        deserializer.deserialize_seq(self)
    }
}

impl<'de: 't, 't> Visitor<'de> for Nodes<'_, 't> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an array of nodes")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        let found = self.0;
        let mut nodes = found.nodes.take().unwrap_or_default();
        loop {
            // `node` names an element only once the reader is inside it:
            // an error at a separator, after a trailing comma or at the
            // end of a truncated list is between nodes, inside none.
            found.node = None;
            match seq.next_element_seed(Begun {
                node: &mut found.node,
                index: nodes.len(),
            }) {
                Ok(Some(node)) => nodes.push(node),
                Ok(None) => break,
                Err(error) => {
                    found.nodes = Some(nodes);
                    return Err(error);
                }
            }
        }
        found.node = None;
        found.at = None;
        found.nodes = Some(nodes);
        Ok(())
    }
}

/// One element of `nodes`, read as an extent, which records that the
/// reader is inside element `index` before it reads a byte of it. The
/// list hands an element to its seed only once it has found a byte
/// other than its closing `]` where the element goes — the element's
/// first byte, well formed or not — so an error raised before this runs
/// (a missing `,`, a trailing comma, the end of the text) is between
/// nodes.
struct Begun<'a> {
    node: &'a mut Option<usize>,
    index: usize,
}

impl<'de> DeserializeSeed<'de> for Begun<'_> {
    type Value = &'de RawValue;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<&'de RawValue, D::Error> {
        *self.node = Some(self.index);
        <&'de RawValue>::deserialize(deserializer)
    }
}

/// Phase 2: index `text`, then read `format` and refuse a file this
/// build does not read, a key the format does not define, and a map
/// with no `name`. B.14 steps 4–9, in that order.
pub(crate) fn index(text: &str) -> Result<MapIndex<'_>, LoadError> {
    let mut found = Found::default();
    let mut deserializer = serde_json::Deserializer::from_str(text);
    let read = TopLevel(&mut found)
        .deserialize(&mut deserializer)
        .and_then(|()| deserializer.end());
    if let Err(error) = read {
        return Err(index_refusal(&found, &error));
    }

    let format = found.values[0];
    let Some(format) = format else {
        return Err(LoadError::new(
            String::new(),
            LoadErrorKind::MissingKey {
                key: "format".to_string(),
            },
        ));
    };
    let at_format = |kind| LoadError {
        position: Some(position_at(text, offset_in(text, format.get()).unwrap_or(0))),
        ..LoadError::new("format".to_string(), kind)
    };
    match serde_json::from_str::<u64>(format.get()) {
        Ok(found) if found == FORMAT => {}
        Ok(found) if found > 0 => {
            return Err(at_format(LoadErrorKind::UnsupportedFormat {
                found,
                newest: FORMAT,
            }))
        }
        _ => {
            return Err(at_format(LoadErrorKind::Invalid {
                message: format!(
                    "`format` is a positive integer, and this build reads {FORMAT}; found `{}`",
                    format.get()
                ),
            }))
        }
    }
    if let Some(key) = found.unknown {
        let path = crate::document::format::error::render_path(&[Seg::Name(key.clone())]);
        return Err(LoadError::new(path, LoadErrorKind::UnknownKey { key }));
    }
    if found.values[1].is_none() {
        return Err(LoadError::new(
            String::new(),
            LoadErrorKind::MissingKey {
                key: "name".to_string(),
            },
        ));
    }
    Ok(MapIndex {
        text,
        values: found.values,
        nodes: found.nodes.unwrap_or_default(),
    })
}

/// The [`LoadError`] for an index that the reader stopped: a key
/// written twice, malformed text anywhere, a top level that is not an
/// object, or a `nodes` that is not an array. The position is the
/// reader's, which is already in the whole text, and is named once: the
/// message leaves out the reader's own ` at line L column C`.
///
/// A refusal inside `nodes[i]` — malformed text in the middle of a node
/// — carries the node's context, as every error inside a node does
/// (§7.2), with its index alone: a node whose text is not JSON has no id
/// or text that can be read from it, and the position is exact. One
/// between two nodes or after the last (a missing `,`, a trailing comma,
/// a file cut off after a node) is inside none: its path is `nodes`, and
/// it has no context, never one for a node that does not exist.
fn index_refusal(found: &Found<'_>, error: &serde_json::Error) -> LoadError {
    use serde_json::error::Category;
    let position = reader_position(error.line(), error.column());
    let mut path = String::new();
    let mut node = None;
    if let Some(key) = &found.at {
        let mut segs = vec![Seg::Name(key.clone())];
        segs.extend(found.node.map(Seg::Index));
        path = crate::document::format::error::render_path(&segs);
        node = found.node.map(|index| NodeContext {
            index,
            id: None,
            excerpt: None,
        });
    }
    let kind = if let Some(key) = &found.duplicate {
        path = String::new();
        node = None;
        LoadErrorKind::DuplicateKey { key: key.clone() }
    } else if matches!(error.classify(), Category::Data) {
        LoadErrorKind::Invalid {
            message: without_position(error),
        }
    } else {
        LoadErrorKind::Syntax {
            message: without_position(error),
        }
    };
    LoadError {
        position,
        node,
        ..LoadError::new(path, kind)
    }
}

/// The reader's line and column as a [`TextPosition`], or `None` for
/// the reader's "no position" (line 0).
fn reader_position(line: usize, column: usize) -> Option<TextPosition> {
    (line > 0).then(|| TextPosition {
        line: u32::try_from(line).unwrap_or(u32::MAX),
        column: u32::try_from(column).unwrap_or(u32::MAX),
    })
}

/// Parse the value at `extent` as a `T`, strictly
/// ([`strict::Objects`]: a struct is an object and nothing else), with
/// `prefix` as the path of the value. A refusal names the path inside
/// the value after the prefix, and the reader's position translated to
/// the whole text.
pub(crate) fn parse_extent<'t, T: Deserialize<'t>>(
    text: &'t str,
    extent: &'t RawValue,
    prefix: &[Seg],
) -> Result<T, LoadError> {
    rows::clear_fault();
    let mut deserializer = serde_json::Deserializer::from_str(extent.get());
    let parsed: Result<T, serde_path_to_error::Error<serde_json::Error>> =
        serde_path_to_error::deserialize(strict::Objects(&mut deserializer));
    parsed.map_err(|error| refusal(error, prefix, text, extent.get()))
}

/// The reader's message for `error`, without the ` at line L column C`
/// its `Display` ends with. That place is counted inside the extent the
/// value was read from, not the text; the error's own
/// [`position`](LoadError::position) is the place in the text, and a
/// message names one place, once, in its context.
fn without_position(error: &serde_json::Error) -> String {
    let message = error.to_string();
    if error.line() == 0 {
        return message;
    }
    let suffix = format!(" at line {} column {}", error.line(), error.column());
    match message.strip_suffix(&suffix) {
        Some(stripped) => stripped.to_string(),
        None => message,
    }
}

/// The value at `steps` in `text`, the text of a JSON value, as `text`
/// writes it: how the refusal of a value reads the shape it was written
/// in. `stop` is where in `text` the reader stopped. Of a key written
/// more than once it is the last one that begins before there, the one
/// the reader was inside. `None` when the text holds no such value.
/// O(text) for each step: the error path only.
fn written_at<'t>(text: &'t str, steps: &[Segment], stop: usize) -> Option<&'t str> {
    let begun = |value: &RawValue| offset_in(text, value.get()).is_some_and(|start| start < stop);
    let mut at = text;
    for step in steps {
        let value: &'t RawValue = match step {
            Segment::Seq { index } => serde_json::from_str::<Vec<&'t RawValue>>(at)
                .ok()?
                .get(*index)
                .copied()?,
            Segment::Map { key } | Segment::Enum { variant: key } => {
                serde_json::from_str::<Named<&'t RawValue>>(at)
                    .ok()?
                    .0
                    .into_iter()
                    .rfind(|(name, value)| name == key && begun(value))?
                    .1
            }
            Segment::Unknown => return None,
        };
        at = value.get();
    }
    Some(at)
}

/// Whether the last of `steps`, the path a reader of `text` was at when
/// it said `error`, is the variant of an enum the file writes as a bare
/// string (`"run_overrides": "color"`). The reader's path takes a step
/// into the variant whether the file wrote an object
/// (`{"color": {…}}`), where that step is a key, or a string, where it is
/// the value itself and the text holds nothing under it. So it is the
/// value that says which, not the reader's message. Only the last step
/// can be one: a string holds no further step.
fn ends_in_a_bare_variant(steps: &[Segment], text: &str, error: &serde_json::Error) -> bool {
    let Some((Segment::Enum { .. }, before)) = steps.split_last() else {
        return false;
    };
    let stop = offset_at(text, error.line(), error.column());
    written_at(text, before, stop).is_some_and(|value| value.starts_with('"'))
}

/// The [`LoadError`] for a value that failed to parse, inside `extent`,
/// a slice of `text`. When what failed was a row inside it, which is
/// read by a reader of its own ([`rows`]), the row's fault says the rest
/// of the path and the place: the error is the innermost reader's, at
/// the whole path, at its place in the text.
///
/// The reader's messages are the only place the kind of a data error is
/// written, so the kinds that name a key are read back out of them; the
/// tests pin every message shape this depends on, and a message that is
/// not recognized is an [`Invalid`](LoadErrorKind::Invalid) with the
/// reader's text, which still carries the path.
fn refusal(
    error: serde_path_to_error::Error<serde_json::Error>,
    prefix: &[Seg],
    text: &str,
    extent: &str,
) -> LoadError {
    use serde_json::error::Category;
    let mut steps: Vec<Segment> = error.path().iter().cloned().collect();
    let inner = error.into_inner();
    // The text the innermost reader read, which its path and its place
    // are counted in, and the steps of that path: the extent and all of
    // them, or the row whose fault it is and the last row's.
    let (inner, read, own_steps) = match rows::take_fault(&inner.to_string(), extent) {
        Some(fault) => {
            let own_steps = fault.steps.last().map_or(0, |step| step.iter().len());
            for step in &fault.steps {
                steps.extend(step.iter().cloned());
            }
            let read = (fault.base.0.checked_sub(extent.as_ptr() as usize))
                .and_then(|from| extent.get(from..from + fault.base.1));
            (fault.error, read, own_steps)
        }
        None => (inner, Some(extent), steps.len()),
    };
    let own = &steps[steps.len() - own_steps..];
    if read.is_some_and(|read| ends_in_a_bare_variant(own, read, &inner)) {
        steps.pop();
    }
    let (path, has_unknown_step) = render_parse_path(prefix, &steps);
    // The key the path ends in, whole: a key the file chose may hold a
    // backtick, where the reader's quoted copy of it stops.
    let last_key = match steps.last() {
        Some(Segment::Map { key }) => Some(key.clone()),
        _ => None,
    };
    // What was read is a slice of `text`: the extent by `parse_extent`'s
    // contract (the index borrowed it from `text`), and the row by
    // `take_fault`, which takes a fault only from inside the extent. One
    // outside would be a defect in the loader, never a property of the
    // input. A place made up for it would put the error at the wrong place
    // in silence, and a load never panics (CODE_CONVENTIONS §9), so the
    // error is returned without a position and the broken invariant is
    // logged.
    let start = read.and_then(|read| offset_in(text, read));
    if start.is_none() {
        log::error!(
            "document: a value's reader did not begin inside the text it was read from; \
             reporting the error without a position"
        );
    }
    let position = start.map(|start| within(position_at(text, start), inner.line(), inner.column()));
    let message = without_position(&inner);
    let at = |path: String, kind| LoadError {
        position,
        ..LoadError::new(path, kind)
    };

    if matches!(inner.classify(), Category::Syntax | Category::Eof | Category::Io) {
        // Only the reader's own depth limit reaches here: the text was
        // already read whole by the index. The path is the last value the
        // reader entered, or the prefix when it died on a key.
        let path = if has_unknown_step {
            crate::document::format::error::render_path(prefix)
        } else {
            path
        };
        return at(path, LoadErrorKind::Syntax { message });
    }

    let quoted = |start: &str| {
        message
            .strip_prefix(start)
            .and_then(|rest| rest.split('`').next())
            .map(str::to_string)
    };
    if let Some(quoted_key) = quoted("unknown field `") {
        // The reader has already entered the key: the path ends in it,
        // and its last step is the key whole. The message's copy ends at
        // the key's first backtick, so it is only the fallback.
        let key = last_key.unwrap_or(quoted_key);
        return at(path, LoadErrorKind::UnknownKey { key });
    }
    // A missing or duplicate field is one the schema names, and no
    // schema key holds a backtick, so the message's copy is whole.
    if let Some(key) = quoted("missing field `") {
        return at(path, LoadErrorKind::MissingKey { key });
    }
    if let Some(key) = quoted("duplicate field `") {
        return at(path, LoadErrorKind::DuplicateKey { key });
    }
    // The one bound the reader itself holds: a number past `f32`.
    let past = [f32::INFINITY, f32::NEG_INFINITY].map(BoundError::NotFinite);
    if let Some(error) = past.into_iter().find(|error| error.to_string() == message) {
        return at(path, LoadErrorKind::Bound { error });
    }
    at(path, LoadErrorKind::Invalid { message })
}
