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
use serde_json::{json, Map, Value};

use crate::application::document::MindMapDocument;
use crate::application::view::inspect::{removed_ref, ChangeNames};
use crate::application::view::Feed;

use super::events::{Class, Classes, Coalescing, Observed, Queued};

/// The things one event names at most: elements in `touched` or in a
/// selection, node ids in all its `instances`, `anchors` or `sources`
/// together. Past it the list is left out and the event says so
/// (`truncated`).
pub(super) const EVENT_NAMES: usize = 4096;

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

/// How many things `data`, an event of `class`, names: none when its
/// list is left out. O(the instances) for a presentation class, O(1)
/// otherwise.
pub(super) fn named(class: Class, data: &Value) -> usize {
    let list = list_path(class)
        .and_then(|path| data.pointer(path))
        .and_then(Value::as_array);
    let Some(list) = list else {
        return 0;
    };
    match class {
        Class::PresentationStarted | Class::PresentationStopped => list
            .iter()
            .map(|instance| instance["nodes"].as_array().map_or(0, Vec::len))
            .sum(),
        _ => list.len(),
    }
}

/// Leave the list out of `data`, an event of `class`: the list is `null`
/// and `truncated` is `true`, and every other field stays. Whether there
/// was a list to leave out.
pub(super) fn leave_out(class: Class, data: &mut Value) -> bool {
    let Some(list) = list_path(class).and_then(|path| data.pointer_mut(path)) else {
        return false;
    };
    if list.is_null() {
        return false;
    }
    *list = Value::Null;
    data["truncated"] = Value::Bool(true);
    true
}

/// Hold a new event of `class` to [`EVENT_NAMES`], and give it its
/// `truncated` when its class has one.
pub(super) fn bound(class: Class, data: &mut Value) {
    if list_path(class).is_none() {
        return;
    }
    if named(class, data) > EVENT_NAMES {
        leave_out(class, data);
    } else if data.get("truncated").is_none() {
        data["truncated"] = Value::Bool(false);
    }
}

/// What `document_changed` says of the records an observation sees.
pub(super) struct Changed {
    /// Every element they name, once, by its wire name. Naming stops one
    /// past [`EVENT_NAMES`], which is enough for [`bound`] to leave the
    /// list out.
    pub(super) touched: Vec<Value>,
    /// Whether they inserted, removed or re-parented anything.
    pub(super) structural: bool,
    /// Who made the newest of them.
    pub(super) source: Option<ChangeSource>,
}

/// The records of `feed` and those `doc` still holds that are committed
/// changes of the map above revision `since`. A stage, a cancel and a
/// presentation's write are not committed, and `touched`, `structural`
/// and `source` read none of them.
///
/// An element a record names and a later one removed is listed by the
/// address the removal kept, a stage's removal included: the stage may be
/// canceled, and then no later event would name the element.
///
/// Cost: the records' elements, each named once (`ChangeNames`) until
/// more than [`EVENT_NAMES`] are, and only read for `structural` after;
/// the removals of the uncommitted records too, when an element named is
/// not in the map.
pub(super) fn document(doc: &MindMapDocument, feed: &Feed, since: u64) -> Changed {
    let all = || feed.changes.iter().chain(doc.pending_changes());
    let records = all().filter(|record| record.committed && record.revision.0 > since);
    let mut names = ChangeNames::new(doc.doc());
    let mut listed = FxHashSet::default();
    let mut list = Vec::new();
    // The elements changed that the map does not hold now.
    let mut absent = FxHashSet::default();
    let mut structural = false;
    let mut by = None;
    for record in records {
        let ChangeRecord {
            source,
            touched,
            removed,
            ..
        } = record;
        by = Some(*source);
        for &(element, touch) in touched {
            structural |= touch != Touch::Field;
            if touch != Touch::Removed && list.len() <= EVENT_NAMES {
                let name = names.name(element);
                if name.is_none() {
                    absent.insert(element);
                }
                add(&mut listed, &mut list, name);
            }
        }
        for (element, address) in removed {
            structural = true;
            absent.remove(element);
            if list.len() <= EVENT_NAMES {
                add(&mut listed, &mut list, removed_ref(address));
            }
        }
    }
    if !absent.is_empty() {
        let staged_out = all()
            .filter(|record| !record.committed)
            .flat_map(|record| &record.removed);
        for (element, address) in staged_out {
            if list.len() <= EVENT_NAMES && absent.remove(element) {
                add(&mut listed, &mut list, removed_ref(address));
            }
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
fn add(listed: &mut FxHashSet<String>, list: &mut Vec<Value>, name: Option<Value>) {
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

/// The events for the notes past `seen` in each log, in each log's own
/// order: a run of presentation notes of one class is one event, whose
/// entries stop one past [`EVENT_NAMES`], which is enough for [`bound`]
/// to leave the list out.
pub(super) fn lifecycles(
    doc: &MindMapDocument,
    feed: &Feed,
    seen: [usize; 3],
    wanted: Classes,
) -> Vec<(Class, Map<String, Value>)> {
    let skip = |log: usize| seen[log].saturating_sub(feed.cleared[log]);
    let mut events: Vec<(Class, Map<String, Value>)> = Vec::new();
    let object = |value: Value| match value {
        Value::Object(map) => map,
        _ => Map::new(),
    };

    let runs = feed.lifecycles.runs.iter().chain(doc.runs().log()).skip(skip(1));
    for note in runs {
        let class = if note.finished {
            Class::VerbFinished
        } else {
            Class::VerbStarted
        };
        if wanted.contains(class) {
            let verb = doc.doc().definitions().verbs.get(usize::from(note.verb.0));
            events.push((
                class,
                object(json!({
                    "run": note.run.0,
                    "verb": verb.map(|verb| verb.id.as_str()),
                    "self": note.self_node.map(|ident| ident.0),
                    "held": note.held,
                    "cancelled": note.cancelled,
                })),
            ));
        }
    }

    let edits = feed
        .lifecycles
        .edits
        .iter()
        .chain(doc.pending_edit_notes())
        .skip(skip(2));
    for note in edits {
        let class = if note.completed {
            Class::EditAnimationCompleted
        } else {
            Class::EditAnimationStarted
        };
        if wanted.contains(class) {
            events.push((
                class,
                object(json!({ "edit": note.played.edit, "anchors": note.played.anchors })),
            ));
        }
    }

    let instances = feed
        .lifecycles
        .instances
        .iter()
        .chain(doc.doc().instance_log())
        .skip(skip(0));
    let epoch = doc.doc().presentation_epoch();
    let mut open: Option<(Class, Vec<Value>)> = None;
    let close = |run: Option<(Class, Vec<Value>)>, events: &mut Vec<(Class, Map<String, Value>)>| {
        if let Some((class, instances)) = run {
            events.push((
                class,
                object(json!({ "instances": instances, "presentation_epoch": epoch })),
            ));
        }
    };
    for note in instances {
        let class = if note.ended {
            Class::PresentationStopped
        } else {
            Class::PresentationStarted
        };
        if !wanted.contains(class) {
            // Its run still ends here: two runs of one class are not one
            // because what lay between them went unheard.
            close(open.take(), &mut events);
            continue;
        }
        let entry = || {
            json!({
                "instance": note.instance.0,
                "presentation": note.presentation,
                "nodes": [note.node.0],
                "play": note.play.spelling(),
            })
        };
        match open.as_mut() {
            // Each entry names one node.
            Some((run, entries)) if *run == class => {
                if entries.len() <= EVENT_NAMES {
                    entries.push(entry());
                }
            }
            _ => {
                close(open.take(), &mut events);
                open = Some((class, vec![entry()]));
            }
        }
    }
    close(open, &mut events);
    events
}

/// One event for the queued `older` and the `newer` of one class and
/// one document: the newer's fields, with the older's `touched` unioned
/// with its own and `structural` ORed, or its `instances` listed after
/// the older's. A fold that passes [`EVENT_NAMES`], or that includes an
/// event already [truncated](leave_out), is truncated.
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
    let mut names = older.tag.names;
    let held = older.tag.named;
    let mut older = older.event.into_data();
    let data = newer.event.data_mut();
    if class.coalescing() == Coalescing::Union {
        data["structural"] = json!(older["structural"] == true || data["structural"] == true);
    }
    match (older[key].take(), data[key].take()) {
        (Value::Array(mut list), Value::Array(added)) => {
            if class.coalescing() == Coalescing::Union {
                let listed = names.get_or_insert_with(|| list.iter().map(Value::to_string).collect());
                for name in added {
                    add(listed, &mut list, Some(name));
                }
                newer.tag.named = list.len();
            } else {
                list.extend(added);
                newer.tag.named += held;
            }
            data[key] = Value::Array(list);
            if newer.tag.named <= EVENT_NAMES {
                newer.tag.names = names;
                return newer;
            }
            leave_out(class, data);
        }
        // Either was truncated already.
        _ => data["truncated"] = Value::Bool(true),
    }
    newer.tag.named = 0;
    newer.tag.names = None;
    newer
}
