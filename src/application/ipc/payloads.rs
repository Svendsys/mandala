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

use super::events::{Class, Classes, Coalescing, Observed};

/// What `document_changed` says of the records an observation sees.
pub(super) struct Changed {
    /// Every element they name, once, by its wire name.
    pub(super) touched: Vec<Value>,
    /// Whether they inserted, removed or re-parented anything.
    pub(super) structural: bool,
    /// Who made the newest of them.
    pub(super) source: Option<ChangeSource>,
}

/// The records of `feed` and those `doc` still holds that are changes of
/// the map above revision `since`: a presentation's writes change no
/// map, and a stage and a cancel leave the revision where it was.
///
/// An element a record names and a later one removed is listed by the
/// address the removal kept.
///
/// Cost: the records' elements, each named once (`ChangeNames`).
pub(super) fn document(doc: &MindMapDocument, feed: &Feed, since: u64) -> Changed {
    let records = feed
        .changes
        .iter()
        .chain(doc.pending_changes())
        .filter(|record| record.source != ChangeSource::Presentation && record.revision.0 > since);
    let mut names = ChangeNames::new(doc.doc());
    let mut listed = Listed::default();
    let mut changed = Changed {
        touched: Vec::new(),
        structural: false,
        source: None,
    };
    for record in records {
        let ChangeRecord {
            source,
            touched,
            removed,
            ..
        } = record;
        changed.source = Some(*source);
        for &(element, touch) in touched {
            changed.structural |= touch != Touch::Field;
            if touch != Touch::Removed {
                listed.add(&mut changed.touched, names.name(element));
            }
        }
        for (_, address) in removed {
            changed.structural = true;
            listed.add(&mut changed.touched, removed_ref(address));
        }
    }
    changed
}

/// The names already in a `touched` list.
#[derive(Default)]
struct Listed(FxHashSet<String>);

impl Listed {
    fn add(&mut self, list: &mut Vec<Value>, name: Option<Value>) {
        if let Some(name) = name {
            if self.0.insert(name.to_string()) {
                list.push(name);
            }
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
/// order: a run of presentation notes of one class is one event.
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
            if wanted.contains(class) {
                events.push((
                    class,
                    object(json!({ "instances": instances, "presentation_epoch": epoch })),
                ));
            }
        }
    };
    for note in instances {
        let class = if note.ended {
            Class::PresentationStopped
        } else {
            Class::PresentationStarted
        };
        let entry = json!({
            "instance": note.instance.0,
            "presentation": note.presentation,
            "nodes": [note.node.0],
            "play": note.play.spelling(),
        });
        match open.as_mut() {
            Some((run, entries)) if *run == class => entries.push(entry),
            _ => {
                close(open.take(), &mut events);
                open = Some((class, vec![entry]));
            }
        }
    }
    close(open, &mut events);
    events
}

/// One payload for the queued `older` and the `newer` of one class.
pub(super) fn fold(class: Class, older: Value, mut newer: Value) -> Value {
    let list = |value: &Value, key: &str| value[key].as_array().cloned().unwrap_or_default();
    match class.coalescing() {
        Coalescing::Union => {
            let mut listed = Listed::default();
            let mut touched = Vec::new();
            for name in list(&older, "touched").into_iter().chain(list(&newer, "touched")) {
                listed.add(&mut touched, Some(name));
            }
            newer["touched"] = Value::Array(touched);
            newer["structural"] = json!(older["structural"] == true || newer["structural"] == true);
        }
        Coalescing::Deltas => {
            let mut instances = list(&older, "instances");
            instances.extend(list(&newer, "instances"));
            newer["instances"] = Value::Array(instances);
        }
        Coalescing::Newest | Coalescing::Never => {}
    }
    newer
}
