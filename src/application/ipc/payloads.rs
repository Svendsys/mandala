// SPDX-License-Identifier: MPL-2.0

//! What the events that are built from the document's logs carry
//! (`format/ipc.md` §"Classes"): `document_changed` from the change
//! records, the presentation, edit-animation and verb events from the
//! lifecycle logs — and how two queued events of one class are folded
//! into one. Nothing here compares one document with another.

use baumhard::document::writer::feed::ChangeRecord;
use baumhard::document::writer::ChangeSource;
use baumhard::engine::journal::Touch;
use rustc_hash::FxHashSet;
use serde_json::{json, Value};

use crate::application::document::MindMapDocument;
use crate::application::view::inspect::address_ref;
use crate::application::view::Feed;

use super::envelope::json_len;
use super::events::{Class, Classes, Coalescing, Observed, Queued};

/// The things one event names at most: elements in `touched` or in a
/// selection, node ids in all its `instances`, `anchors` or `sources`
/// together. Past it the list is left out and the event says so
/// (`truncated`).
pub(super) const EVENT_NAMES: usize = 4096;

/// The bytes one event's list takes at most, as the JSON it is sent as.
/// A name can be as long as the map makes it — a palette's, a
/// presentation's — so counting names alone bounds nothing. Past it the
/// list is left out, as past [`EVENT_NAMES`].
pub(super) const EVENT_BYTES: usize = 1 << 20;

/// The bytes of the `null` that stands for a list left out.
const NULL: usize = "null".len();

/// Where the events of `class` keep the list that grows with the
/// change, for the classes that have one.
fn list_path(class: Class) -> Option<&'static str> {
    match class {
        Class::DocumentChanged => Some("/touched"),
        Class::PresentationStarted | Class::PresentationStopped => Some("/instances"),
        Class::EditAnimationStarted | Class::EditAnimationCompleted => Some("/anchors"),
        Class::SelectionChanged => Some("/selection/elements"),
        Class::ModeChanged => Some("/mode/sources"),
        Class::CameraChanged | Class::DocumentReplaced | Class::VerbStarted | Class::VerbFinished => None,
    }
}

/// `name`, one item of an event's list, just made. Every item is made
/// through here, in the closure or loop that turns a node, an element or
/// a note into its JSON, so that what a test counts is the items made and
/// not those that reached a [`Listing`].
pub(crate) fn item(name: Value) -> Value {
    #[cfg(test)]
    work::count_made();
    name
}

/// A list an event carries, held to [`EVENT_NAMES`] and [`EVENT_BYTES`]
/// **as it is built**: the item that passes a limit empties the list and
/// closes it, and whoever fills it stops there. So no event is built
/// whole and measured afterwards. Each item names one thing.
pub(super) struct Listing {
    items: Vec<Value>,
    /// The list's length as JSON, its brackets and commas included.
    bytes: usize,
    /// Whether it passed a limit, and is left out.
    over: bool,
}

impl Listing {
    pub(super) fn new() -> Self {
        Listing::resume(Vec::new(), "[]".len())
    }

    /// The list `items`, `bytes` long, to be filled further.
    fn resume(items: Vec<Value>, bytes: usize) -> Self {
        Listing {
            items,
            bytes,
            over: false,
        }
    }

    /// A list left out.
    fn left_out() -> Self {
        Listing {
            items: Vec::new(),
            bytes: NULL,
            over: true,
        }
    }

    /// The list of `items`, `count` of them: none is read when they are
    /// too many to list, and none past the one that passes a limit.
    pub(super) fn of(count: usize, items: impl Iterator<Item = Value>) -> Self {
        if count > EVENT_NAMES {
            return Listing::left_out();
        }
        let mut list = Listing::new();
        for item in items {
            list.push(item);
            if list.over {
                break;
            }
        }
        list
    }

    /// Append `item`, or leave the list out when it would pass a limit.
    /// Nothing for a list left out already.
    pub(super) fn push(&mut self, item: Value) {
        if self.over {
            return;
        }
        let comma = usize::from(!self.items.is_empty());
        let bytes = self.bytes + comma + json_len(&item);
        if self.items.len() == EVENT_NAMES || bytes > EVENT_BYTES {
            *self = Listing::left_out();
        } else {
            self.bytes = bytes;
            self.items.push(item);
        }
    }

    /// Put the list into `data`, an event of `class` whose other fields
    /// are there, with its `truncated`, and say what the event holds.
    /// `None` for an event of a class that keeps a list and has none now
    /// (a mode with no `sources`). Cost: the other fields, measured.
    pub(super) fn place(list: Option<Listing>, class: Class, data: &mut Value) -> Held {
        let Some(path) = list_path(class) else {
            return Held {
                rest: json_len(data),
                ..Held::default()
            };
        };
        data["truncated"] = Value::Bool(list.as_ref().is_some_and(|list| list.over));
        let slot = list.and_then(|list| Some((list, data.pointer_mut(path)?)));
        let Some((list, slot)) = slot else {
            return Held {
                rest: json_len(data),
                ..Held::default()
            };
        };
        let held = Held {
            named: list.items.len(),
            list: list.bytes,
            rest: 0,
        };
        *slot = Value::Null;
        let rest = json_len(data) - NULL;
        if let Some(slot) = data.pointer_mut(path).filter(|_| !list.over) {
            *slot = Value::Array(list.items);
        }
        Held { rest, ..held }
    }
}

/// What an event holds, as the limits count it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Held {
    /// How many things it names.
    pub(super) named: usize,
    /// The bytes of its list, as JSON; none for an event with no list.
    pub(super) list: usize,
    /// The bytes of its other fields.
    pub(super) rest: usize,
}

impl Held {
    /// The bytes of its `data`, as JSON.
    pub(super) fn bytes(self) -> usize {
        self.list + self.rest
    }
}

/// How many things `data`, an event of `class`, names, counted in it.
#[cfg(any(test, fuzzing))]
pub(super) fn names_in(class: Class, data: &Value) -> usize {
    list_path(class)
        .and_then(|path| data.pointer(path)?.as_array())
        .map_or(0, Vec::len)
}

/// Leave the list out of `data`, an event of `class` that holds `held`:
/// the list is `null` and `truncated` is `true`, and every other field
/// stays. Nothing for an event with no list left to leave out.
pub(super) fn leave_out(class: Class, data: &mut Value, held: &mut Held) {
    if held.list > NULL {
        *held = Listing::place(Some(Listing::left_out()), class, data);
    }
}

/// `data`, an event of `class`, with its list left out ([`leave_out`]);
/// `None` when it has no list left to leave out. The list is not read:
/// what is copied is the other fields.
pub(super) fn without_its_list(class: Class, data: &Value) -> Option<Value> {
    fn without(value: &Value, path: &str) -> Value {
        let Value::Object(fields) = value else {
            return value.clone();
        };
        let (key, below) = match path.split_once('/') {
            Some((key, below)) => (key, Some(below)),
            None => (path, None),
        };
        let copied = |(name, field): (&String, &Value)| {
            let field = match below {
                _ if name != key => field.clone(),
                Some(below) => without(field, below),
                None => Value::Null,
            };
            (name.clone(), field)
        };
        Value::Object(fields.iter().map(copied).collect())
    }
    let path = list_path(class)?;
    data.pointer(path).filter(|list| !list.is_null())?;
    let mut short = without(data, path.trim_start_matches('/'));
    short["truncated"] = Value::Bool(true);
    Some(short)
}

/// What `document_changed` says of the records an observation sees.
pub(super) struct Changed {
    /// Every element they name, once, by its wire name.
    pub(super) touched: Listing,
    /// Whether they rearranged any row of the map, so that an element's
    /// place may have shifted (`ChangeRecord::rearranged`).
    pub(super) structural: bool,
    /// Who made the newest of them.
    pub(super) source: Option<ChangeSource>,
}

/// The records of `feed` and those `doc` still holds that are committed
/// changes of the map above revision `since`. A stage, a cancel and a
/// presentation's write are not committed, and `touched`, `structural`
/// and `source` read none of them.
///
/// An element is listed by its name in the committed map
/// (`Document::committed_addresses`): what an open transaction has staged
/// changes neither the name nor the presence of a committed change. One
/// that a record removed is listed by the address the record kept, the
/// one it had in the committed map before that change.
///
/// Cost: per record, the elements it touched and removed. Each is named
/// once **for each record that touches it** — the names are compared, so
/// that it is listed once — until the list passes a limit ([`Listing`]);
/// after that a record costs O(1).
pub(super) fn document(doc: &MindMapDocument, feed: &Feed, since: u64) -> Changed {
    let records = feed
        .changes
        .iter()
        .chain(doc.pending_changes())
        .filter(|record| record.committed && record.revision.0 > since);
    let mut names = doc.doc().committed_addresses();
    let mut listed = FxHashSet::default();
    let mut list = Listing::new();
    let mut structural = false;
    let mut by = None;
    for record in records {
        let ChangeRecord {
            source,
            touched,
            removed,
            rearranged,
            ..
        } = record;
        #[cfg(test)]
        work::count_read();
        by = Some(*source);
        structural |= rearranged;
        for &(element, touch) in touched {
            if list.over {
                break;
            }
            if touch != Touch::Removed {
                let name = names.address(element).as_ref().and_then(address_ref);
                add(&mut listed, &mut list, name.map(item));
            }
        }
        for (_, address) in removed {
            if list.over {
                break;
            }
            add(&mut listed, &mut list, address_ref(address).map(item));
        }
    }
    Changed {
        touched: list,
        structural,
        source: by,
    }
}

/// Append `name` to `list` when `listed`, the names already in it, has
/// not got it.
fn add(listed: &mut FxHashSet<String>, list: &mut Listing, name: Option<Value>) {
    if let Some(name) = name {
        if listed.insert(name.to_string()) {
            list.push(name);
        }
    }
}

/// How many notes each lifecycle log has ever held, cleared ones
/// included: presentations, verbs, edits.
pub(super) fn logged(now: &Observed<'_>) -> [usize; 3] {
    let feed = now.feed;
    let held = &feed.lifecycles;
    let pending = now.document.map_or([0; 3], |doc| {
        [
            doc.doc().instance_log().len(),
            doc.runs().log().len(),
            doc.pending_edit_notes().len(),
        ]
    });
    [
        feed.cleared[0] + held.instances.len() + pending[0],
        feed.cleared[1] + held.runs.len() + pending[1],
        feed.cleared[2] + held.edits.len() + pending[2],
    ]
}

/// Hand `out` the events for the notes past `seen` in each log, in each
/// log's own order, one at a time, each with its fields and its list: a
/// run of presentation notes of one class is one event, whose entries are
/// built until its list passes a limit.
///
/// Cost: the notes past `seen` of the logs a class in `wanted` is
/// reported from.
pub(super) fn lifecycles(
    doc: &MindMapDocument,
    feed: &Feed,
    seen: [usize; 3],
    wanted: Classes,
    out: &mut dyn FnMut(Class, Value, Option<Listing>),
) {
    let skip = |log: usize| seen[log].saturating_sub(feed.cleared[log]);
    let hears = |classes: [Class; 2]| classes.into_iter().any(|class| wanted.contains(class));

    if hears([Class::VerbStarted, Class::VerbFinished]) {
        for note in feed.lifecycles.runs.iter().chain(doc.runs().log()).skip(skip(1)) {
            #[cfg(test)]
            work::count_read();
            let class = if note.finished {
                Class::VerbFinished
            } else {
                Class::VerbStarted
            };
            if wanted.contains(class) {
                let verb = doc.doc().definitions().verbs.get(usize::from(note.verb.0));
                let data = json!({
                    "run": note.run.0,
                    "verb": verb.map(|verb| verb.id.as_str()),
                    "self": note.self_node.map(|ident| ident.0),
                    "held": note.held,
                    "cancelled": note.cancelled,
                });
                out(class, data, None);
            }
        }
    }

    if hears([Class::EditAnimationStarted, Class::EditAnimationCompleted]) {
        let edits = feed.lifecycles.edits.iter().chain(doc.pending_edit_notes());
        for note in edits.skip(skip(2)) {
            #[cfg(test)]
            work::count_read();
            let class = if note.completed {
                Class::EditAnimationCompleted
            } else {
                Class::EditAnimationStarted
            };
            if wanted.contains(class) {
                let played = &*note.played;
                let anchors = Listing::of(
                    played.anchors.len(),
                    played.anchors.iter().map(|&node| item(Value::from(node))),
                );
                out(
                    class,
                    json!({ "edit": played.edit, "anchors": null }),
                    Some(anchors),
                );
            }
        }
    }

    if hears([Class::PresentationStarted, Class::PresentationStopped]) {
        let instances = feed.lifecycles.instances.iter().chain(doc.doc().instance_log());
        let epoch = doc.doc().presentation_epoch();
        let mut run: Option<(Class, Listing)> = None;
        let mut close = |run: Option<(Class, Listing)>| {
            if let Some((class, list)) = run.filter(|(class, _)| wanted.contains(*class)) {
                let data = json!({ "instances": null, "presentation_epoch": epoch });
                out(class, data, Some(list));
            }
        };
        for note in instances.skip(skip(0)) {
            #[cfg(test)]
            work::count_read();
            let class = if note.ended {
                Class::PresentationStopped
            } else {
                Class::PresentationStarted
            };
            // A run of a class nobody hears ends the one before it all the
            // same: two runs are not one because what lay between them
            // went unheard.
            if run.as_ref().is_none_or(|(open, _)| *open != class) {
                close(run.replace((class, Listing::new())));
            }
            if let Some((_, list)) = run
                .as_mut()
                .filter(|(class, list)| wanted.contains(*class) && !list.over)
            {
                list.push(item(json!({
                    "instance": note.instance.0,
                    "presentation": &*note.presentation,
                    "nodes": [note.node.0],
                    "play": note.play.spelling(),
                })));
            }
        }
        close(run);
    }
}

/// One event for the queued `older` and the `newer` of one class and
/// one document: the newer's fields, with the older's `touched` unioned
/// with its own and `structural` ORed, or its `instances` listed after
/// the older's. A fold that passes a limit ([`Listing`]), or that
/// includes an event already truncated, is truncated.
///
/// The list is the older's, moved, and the set of names in it stays with
/// the event while it waits: a fold costs the newer event's names.
pub(super) fn fold(older: Queued, mut newer: Queued) -> Queued {
    let class = newer.tag.class;
    let key = match class.coalescing() {
        Coalescing::Union => "touched",
        Coalescing::Deltas => "instances",
        Coalescing::Newest | Coalescing::Never => return newer,
    };
    let union = class.coalescing() == Coalescing::Union;
    let mut names = older.tag.names;
    let bytes = older.tag.held.list;
    let mut older = older.event.into_data();
    let data = newer.event.data_mut();
    if union {
        data["structural"] = json!(older["structural"] == true || data["structural"] == true);
    }
    let list = match (older[key].take(), data[key].take()) {
        (Value::Array(items), Value::Array(added)) => {
            if union && names.is_none() {
                names = Some(items.iter().map(Value::to_string).collect());
            }
            let mut list = Listing::resume(items, bytes);
            for item in added {
                match names.as_mut().filter(|_| union) {
                    Some(listed) => add(listed, &mut list, Some(item)),
                    None => list.push(item),
                }
                if list.over {
                    break;
                }
            }
            list
        }
        // Either was truncated already.
        _ => Listing::left_out(),
    };
    newer.tag.names = names.filter(|_| !list.over);
    newer.tag.held = Listing::place(Some(list), class, data);
    newer
}

/// What the events of this thread cost to build: what a test asks after
/// that holds an observation nobody listens to at nothing. Compiled for
/// tests only.
#[cfg(test)]
pub(crate) mod work {
    use std::cell::Cell;

    thread_local! {
        static MADE: Cell<usize> = const { Cell::new(0) };
        static READ: Cell<usize> = const { Cell::new(0) };
    }

    /// One more item made for an event's list ([`super::item`]).
    pub(super) fn count_made() {
        MADE.with(|cell| cell.set(cell.get() + 1));
    }

    /// One more change record or lifecycle note read.
    pub(super) fn count_read() {
        READ.with(|cell| cell.set(cell.get() + 1));
    }

    /// The items made and the records and notes read so far.
    pub(crate) fn so_far() -> (usize, usize) {
        (MADE.with(Cell::get), READ.with(Cell::get))
    }
}
