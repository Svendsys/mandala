// SPDX-License-Identifier: MPL-2.0

//! The IPC event stream over the app's own funnels (V1-E2, #254):
//! what `document_changed` lists for a change, a theme switch and a
//! delete; the presentation, edit-animation and verb events of the runs
//! that start them, on an app clock the test moves; and how queued
//! events are folded.

use baumhard::arena::NodeId;
use baumhard::document::element::DocKind;
use baumhard::document::ids::NodeIdent;
use baumhard::document::mutation::compose;
use baumhard::document::mutation::ops::{DocMutation, NodeOp, SectionOp, SpanOp, ThemeOp};
use baumhard::document::mutation::step::DocStep;
use baumhard::document::presentation::parse_presentations;
use baumhard::document::writer::transaction::TransactionKind;
use baumhard::document::writer::{ChangeSource, EditRequest};
use baumhard::gfx_structs::camera::Camera2D;
use glam::Vec2;
use serde_json::{json, Value};

use crate::application::app::InteractionMode;
use crate::application::clock::{AppClock, ClockMode};
use crate::application::document::tests_common::{load_map, testament};
use crate::application::document::{Interaction, MindMapDocument};
use crate::application::edits::EditRegistry;
use crate::application::ipc::event_work as work;
use crate::application::ipc::events::{Change, Class, Classes, Driver, Observed, Session, Tracker};
use crate::application::platform::input::{Key, SmolStr};
use crate::application::view::inspect::{address_ref, children_of_kind, element_ref};
use crate::application::view::Feed;

use super::animation;
use super::dispatch::families::edits::{run_edit, Undrawn};
use super::dispatch::families::verbs::Host;
use super::text_edit::tests::text_fixture;
use super::text_edit::TextSession;

mod oracle;

/// What the stream reads besides the document.
struct Stage {
    doc: MindMapDocument,
    feed: Feed,
    camera: Camera2D,
    mode: InteractionMode,
}

impl Stage {
    fn new(doc: MindMapDocument) -> Self {
        Stage {
            doc,
            feed: Feed::default(),
            camera: Camera2D::new(800, 600),
            mode: InteractionMode::Default,
        }
    }

    /// What the view does at a sync.
    fn drain(&mut self) {
        self.doc.drain_lifecycles(&mut self.feed.lifecycles);
        self.feed.changes.extend(self.doc.take_changes());
    }

    fn now(&self) -> Observed<'_> {
        Observed {
            document: Some(&self.doc),
            feed: &self.feed,
            camera: &self.camera,
            mode: &self.mode,
        }
    }

    /// A tracker past its baseline.
    fn tracker(&self) -> Tracker {
        let mut tracker = Tracker::default();
        let (_, changes) = tracker.changes(&self.now(), all(), Driver::App);
        assert!(changes.is_empty(), "the first look is the baseline");
        tracker
    }

    fn observe(&self, tracker: &mut Tracker) -> Vec<Change> {
        tracker.changes(&self.now(), all(), Driver::App).1
    }

    fn apply(&mut self, steps: Vec<DocStep>) {
        self.doc
            .apply(
                EditRequest {
                    steps,
                    label: "test".into(),
                },
                ChangeSource::Console,
            )
            .expect("applies");
    }

    fn node(&self, ident: u32) -> NodeId {
        self.doc.doc().node_by_ident(NodeIdent(ident)).expect("a node")
    }
}

fn all() -> Classes {
    Class::ALL.into_iter().collect()
}

/// Each change as its class and its `data` without `revision`.
fn events(changes: &[Change]) -> Vec<(&'static str, Value)> {
    changes
        .iter()
        .map(|change| {
            let mut data = change.data.clone();
            data.as_object_mut().expect("an object").remove("revision");
            (change.class.name(), data)
        })
        .collect()
}

fn names(events: &[(&'static str, Value)]) -> Vec<&'static str> {
    events.iter().map(|(name, _)| *name).collect()
}

/// `touched` as strings, sorted.
fn touched(data: &Value) -> Vec<String> {
    let mut names: Vec<String> = data["touched"]
        .as_array()
        .expect("touched")
        .iter()
        .map(Value::to_string)
        .collect();
    names.sort();
    names
}

/// One change of three nodes is one event that lists exactly those
/// three, and moved no structure.
#[test]
fn test_a_change_of_several_nodes_is_one_event_listing_them() {
    let mut stage = Stage::new(testament());
    let nodes: Vec<NodeId> = {
        let doc = stage.doc.doc();
        doc.children(doc.root())
            .flat_map(|top| std::iter::once(top).chain(doc.children(top)))
            .filter(|&id| doc.get(id).is_some_and(|e| e.kind() == DocKind::Node))
            .take(3)
            .collect()
    };
    assert_eq!(nodes.len(), 3);
    let mut tracker = stage.tracker();
    let steps = compose::set(
        stage.doc.doc(),
        DocKind::Node,
        vec![DocMutation::Node(NodeOp::SetOpacity(0.5))],
        &nodes,
    )
    .expect("composes");
    stage.apply(steps);
    stage.drain();
    let events = events(&stage.observe(&mut tracker));
    assert_eq!(names(&events), ["document_changed"]);
    let mut expected: Vec<String> = nodes
        .iter()
        .map(|&node| {
            let ident = crate::application::view::inspect::ident_of(stage.doc.doc(), node).expect("ident");
            json!({ "node": ident.0 }).to_string()
        })
        .collect();
    expected.sort();
    assert_eq!(touched(&events[0].1), expected);
    assert_eq!(events[0].1["structural"], json!(false));
    assert_eq!(events[0].1["source"], json!("console"));
}

/// Switching the theme variant lists the theme.
#[test]
fn test_a_theme_switch_lists_the_theme() {
    let mut stage = Stage::new(load_map("theme_demo"));
    let theme = {
        let doc = stage.doc.doc();
        doc.children(doc.root())
            .find(|&id| doc.get(id).is_some_and(|e| e.kind() == DocKind::Theme))
            .expect("a theme")
    };
    let mut tracker = stage.tracker();
    let steps = compose::set(
        stage.doc.doc(),
        DocKind::Theme,
        vec![DocMutation::Theme(ThemeOp::SetActive(1))],
        &[theme],
    )
    .expect("composes");
    stage.apply(steps);
    stage.drain();
    let events = events(&stage.observe(&mut tracker));
    assert_eq!(names(&events), ["document_changed"]);
    assert_eq!(events[0].1["touched"], json!([{ "theme": true }]));
    assert_eq!(events[0].1["structural"], json!(false));
}

/// A deleted node is listed by the address it had, with `structural`,
/// and everything removed with it by the name `element_ref` gave it
/// before it left.
#[test]
fn test_a_delete_lists_the_removed_elements_by_the_addresses_they_had() {
    let mut stage = Stage::new(testament());
    // Every node with all it holds, one at a time: portals, spans and
    // several channels among them.
    let mut checked = 0;
    let tops: Vec<NodeId> = {
        let doc = stage.doc.doc();
        doc.children(doc.root())
            .filter(|&id| doc.get(id).is_some_and(|e| e.kind() == DocKind::Node))
            .collect()
    };
    for node in tops {
        // Every element of the map by name, as it stands: a delete also
        // takes links other nodes hold to what it removes.
        let doc = stage.doc.doc();
        let mut all_elements = vec![doc.root()];
        let mut at = 0;
        while at < all_elements.len() {
            all_elements.extend(doc.children(all_elements[at]));
            at += 1;
        }
        let before: std::collections::HashMap<NodeId, Value> = all_elements
            .iter()
            .map(|&id| (id, element_ref(doc, id)))
            .collect();
        let deleted = element_ref(doc, node).to_string();
        let mut tracker = stage.tracker();
        let steps = compose::delete(stage.doc.doc(), &[node]).expect("composes");
        stage.apply(steps);
        stage.drain();
        let pending: Vec<Value> = stage
            .feed
            .changes
            .iter()
            .flat_map(|record| record.removed.iter())
            .map(|(id, address)| {
                let name = address_ref(address).expect("a removed element has a name");
                assert_eq!(name, before[id], "the name {id} had");
                name
            })
            .collect();
        let events = events(&stage.observe(&mut tracker));
        assert_eq!(names(&events), ["document_changed"]);
        assert_eq!(events[0].1["structural"], json!(true));
        let listed = touched(&events[0].1);
        for name in &pending {
            assert!(listed.contains(&name.to_string()), "{name} of {listed:?}");
        }
        assert!(listed.contains(&deleted), "{deleted} of {listed:?}");
        checked += pending.len();
        stage.feed.changes.clear();
    }
    assert!(checked > 100, "only {checked} removed elements were checked");
}

/// A map whose node 1 holds `go` on its click and `lift` on its hover,
/// with a held `while` presentation and an animated edit.
const MAP: &str = r##"{"format":1,"name":"events",
"edits":[{"id":"slow","name":"Slow","reach":"self","target":"node","mutations":[{"node":{"nudge":[0.0,100.0]}}],"animate":{"ms":1000}}],
"presentations":[
 {"id":"p","name":"P","play":"while","target":"node","mutations":[{"node":{"set_opacity":0.5}}],"animate":{"ms":100},"return":{"ms":200}},
 {"id":"o","name":"O","play":"once","target":"node","mutations":[{"node":{"set_opacity":0.25}}],"animate":{"ms":50},"return":{"ms":50}},
 {"id":"i","name":"I","play":"once","target":"node","mutations":[{"node":{"set_opacity":0.75}}]}
],
"verbs":[
 {"id":"go","name":"Go","steps":[{"present":"p","on":"self"}]},
 {"id":"swap","name":"Swap","steps":[{"present":"o","on":"self"},{"wait":100},{"stop":"o","on":"self"},{"present":"p","on":{"nodes":[5]}}]},
 {"id":"flash","name":"Flash","steps":[{"present":"i","on":"self"}]},
 {"id":"lift","name":"Lift","steps":[{"present":"p","on":"self"},{"wait":300},{"present":"p","on":{"nodes":[5]}}]}
],
"nodes":[
 {"id":1,"position":[0,0],"on":{"hover":"lift"},"sections":[{"spans":[{"text":"one"}]}]},
 {"id":5,"position":[900,0],"sections":[{"spans":[{"text":"five"}]}]}
]}"##;

fn map() -> MindMapDocument {
    MindMapDocument::from_json_str(MAP, None, 50).expect("the test map loads")
}

fn clock() -> (AppClock, f64) {
    let mut clock = AppClock::default();
    clock.set_mode(ClockMode::Virtual);
    let now = clock.now_ms();
    (clock, now)
}

/// A presentation that goes in and is taken off is `presentation_started`
/// and, once it has played its way out, `presentation_stopped`, in that
/// order, each with the presentation epoch; `document_revision` does not
/// move. The verb that started it is reported too.
#[test]
fn test_presentation_events_follow_the_instance_on_the_virtual_clock() {
    let mut stage = Stage::new(map());
    let mut tracker = stage.tracker();
    let (mut clock, start) = clock();
    let edits = EditRegistry::new(Vec::new(), Vec::new());
    let one = stage.node(1);
    Host {
        doc: &mut stage.doc,
        drawn: &mut Undrawn,
        edits: &edits,
    }
    .invoke("go", Some(one), false, start)
    .expect("runs");
    let revision = stage.doc.revision();
    let started = events(&stage.observe(&mut tracker));
    assert_eq!(
        names(&started),
        ["verb_started", "verb_finished", "presentation_started"]
    );
    let instance = json!({ "instance": 0, "presentation": "p", "nodes": [1], "play": "while" });
    let epoch = stage.doc.doc().presentation_epoch();
    assert_eq!(
        started[2].1,
        json!({ "instances": [instance], "presentation_epoch": epoch, "truncated": false })
    );
    assert_eq!(started[0].1["verb"], json!("go"));
    assert_eq!(started[0].1["self"], json!(1));
    assert_eq!(started[1].1["cancelled"], json!(false));

    stage.doc.stop_presentation("p", &[one], start);
    stage.drain();
    assert!(
        stage.observe(&mut tracker).is_empty(),
        "leaving, it has not fully ended"
    );
    clock.advance_to(start + 1_000.0);
    animation::tick(Some(&mut stage.doc), &mut Undrawn, &edits, &clock);
    let stopped = events(&stage.observe(&mut tracker));
    assert_eq!(names(&stopped), ["presentation_stopped"]);
    assert_eq!(stopped[0].1["instances"], json!([instance]));
    assert_eq!(stage.doc.revision(), revision, "a presentation commits nothing");
}

/// A hover's held run released before its `wait` is over is
/// `verb_finished` with `cancelled: true`.
#[test]
fn test_a_held_verb_released_early_is_finished_cancelled() {
    let mut stage = Stage::new(map());
    let mut tracker = stage.tracker();
    let edits = EditRegistry::new(Vec::new(), Vec::new());
    let one = stage.node(1);
    let hover = |stage: &mut Stage, on: Option<NodeId>| {
        Host {
            doc: &mut stage.doc,
            drawn: &mut Undrawn,
            edits: &edits,
        }
        .hover(on, 0.0)
    };
    hover(&mut stage, Some(one));
    let started = events(&stage.observe(&mut tracker));
    assert_eq!(names(&started), ["verb_started", "presentation_started"]);
    assert_eq!(started[0].1["held"], json!(true));
    assert_eq!(started[0].1["cancelled"], json!(false));
    hover(&mut stage, None);
    let finished = events(&stage.observe(&mut tracker));
    assert_eq!(names(&finished), ["verb_finished"]);
    assert_eq!(
        finished[0].1,
        json!({ "run": started[0].1["run"], "verb": "lift", "self": 1, "held": true, "cancelled": true })
    );
}

/// An animated edit is `edit_animation_started` with the edit and the
/// nodes it runs at, and `edit_animation_completed` when its time is
/// up; drained into the feed between, each is reported once.
#[test]
fn test_an_animated_edit_reports_its_start_and_completion() {
    let mut stage = Stage::new(map());
    let mut tracker = stage.tracker();
    let (mut clock, start) = clock();
    let edits = EditRegistry::new(Vec::new(), Vec::new());
    let one = stage.node(1);
    run_edit(
        &mut stage.doc,
        &mut Undrawn,
        &edits,
        "slow",
        Some(&[one]),
        ChangeSource::Edit,
        start,
    )
    .expect("starts");
    let anchored = json!({ "edit": "slow", "anchors": [1], "truncated": false });
    let started = events(&stage.observe(&mut tracker));
    assert_eq!(started, [("edit_animation_started", anchored.clone())]);
    stage.drain();
    assert!(
        stage.observe(&mut tracker).is_empty(),
        "once, wherever the note is held"
    );
    clock.advance_to(start + 2_000.0);
    animation::tick(Some(&mut stage.doc), &mut Undrawn, &edits, &clock);
    let completed = events(&stage.observe(&mut tracker));
    assert_eq!(
        names(&completed),
        ["document_changed", "edit_animation_completed"]
    );
    assert_eq!(completed[1].1, anchored);
}

/// The queued events of one class are one: `touched` unioned and
/// `structural` ORed; presentation notes listed together, a restart
/// staying behind the stop it follows.
#[test]
fn test_queued_events_fold_into_one_without_crossing_a_stop() {
    let mut stage = Stage::new(map());
    let mut session = Session::default();
    session.subscribe(all(), false);
    session.baseline(&stage.now());
    let drained = |session: &mut Session| {
        let mut out = Vec::new();
        while let Some(queued) = session.pop_pending() {
            let event = serde_json::to_value(&queued.event).expect("serializes");
            out.push((
                event["event"].as_str().expect("a class").to_string(),
                event["data"].clone(),
            ));
        }
        out
    };

    let (one, five) = (stage.node(1), stage.node(5));
    let create = compose::create_root(stage.doc.doc(), glam::Vec2::new(10.0, 10.0)).expect("composes");
    stage.apply(create);
    stage.drain();
    session.observe(&stage.now(), Driver::App);
    stage.feed = Feed::default();
    let steps = compose::set(
        stage.doc.doc(),
        DocKind::Node,
        vec![DocMutation::Node(NodeOp::SetOpacity(0.5))],
        &[one],
    )
    .expect("composes");
    stage.apply(steps);
    stage.drain();
    session.observe(&stage.now(), Driver::App);
    let events = drained(&mut session);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].1["structural"], json!(true), "the first was");
    assert_eq!(events[0].1["document_revision"], json!(2), "the newest");
    let listed = touched(&events[0].1);
    assert!(listed.contains(&json!({ "node": 1 }).to_string()), "{listed:?}");
    assert!(listed.len() > 1, "and the created node: {listed:?}");

    let edits = EditRegistry::new(Vec::new(), Vec::new());
    let start_on = |stage: &mut Stage, node: NodeId| {
        Host {
            doc: &mut stage.doc,
            drawn: &mut Undrawn,
            edits: &edits,
        }
        .invoke("go", Some(node), false, 0.0)
        .expect("runs");
    };
    session.unsubscribe(None);
    session.subscribe(
        [Class::PresentationStarted, Class::PresentationStopped]
            .into_iter()
            .collect(),
        false,
    );
    session.baseline(&stage.now());
    start_on(&mut stage, one);
    session.observe(&stage.now(), Driver::App);
    start_on(&mut stage, five);
    session.observe(&stage.now(), Driver::App);
    let (mut clock, start) = clock();
    stage.doc.stop_presentation("p", &[one], start);
    clock.advance_to(start + 1_000.0);
    animation::tick(Some(&mut stage.doc), &mut Undrawn, &edits, &clock);
    session.observe(&stage.now(), Driver::App);
    start_on(&mut stage, one);
    session.observe(&stage.now(), Driver::App);
    let events = drained(&mut session);
    let shape: Vec<(&str, Vec<u64>)> = events
        .iter()
        .map(|(class, data)| {
            let nodes = data["instances"]
                .as_array()
                .expect("instances")
                .iter()
                .map(|instance| instance["nodes"][0].as_u64().expect("a node"))
                .collect();
            (class.as_str(), nodes)
        })
        .collect();
    assert_eq!(
        shape,
        [
            ("presentation_started", vec![1, 5]),
            ("presentation_stopped", vec![1]),
            ("presentation_started", vec![1]),
        ]
    );
}

/// An event the controller had no room for goes back in front, folded
/// with a newer one of its class.
#[test]
fn test_a_requeued_change_is_folded_with_the_newer_one() {
    let mut stage = Stage::new(map());
    let mut session = Session::default();
    session.subscribe(all(), false);
    session.baseline(&stage.now());
    let (one, five) = (stage.node(1), stage.node(5));
    let change = |stage: &mut Stage, node: NodeId| {
        let steps = compose::set(
            stage.doc.doc(),
            DocKind::Node,
            vec![DocMutation::Node(NodeOp::SetOpacity(0.5))],
            &[node],
        )
        .expect("composes");
        stage.apply(steps);
        stage.drain();
    };
    change(&mut stage, one);
    session.observe(&stage.now(), Driver::App);
    let held = session.pop_pending().expect("an event");
    stage.feed = Feed::default();
    change(&mut stage, five);
    session.observe(&stage.now(), Driver::App);
    session.requeue(held);
    let first = session.pop_pending().expect("one event");
    assert!(session.pop_pending().is_none());
    let data = serde_json::to_value(&first.event).expect("serializes")["data"].clone();
    assert_eq!(
        touched(&data),
        [json!({ "node": 1 }).to_string(), json!({ "node": 5 }).to_string()]
    );
    assert_eq!(data["document_revision"], json!(2));
}

/// The events `stage` owes `tracker`, by class, with what each names of
/// the instances: `(instance, ...)`.
fn instances(changes: &[Change], class: Class) -> Vec<u64> {
    changes
        .iter()
        .filter(|change| change.class == class)
        .flat_map(|change| change.data["instances"].as_array().cloned().unwrap_or_default())
        .map(|instance| instance["instance"].as_u64().expect("a number"))
        .collect()
}

/// Run the verb `id` on node 1 at `now_ms`.
fn invoke(stage: &mut Stage, edits: &EditRegistry, id: &str, now_ms: f64) {
    let one = stage.node(1);
    Host {
        doc: &mut stage.doc,
        drawn: &mut Undrawn,
        edits,
    }
    .invoke(id, Some(one), false, now_ms)
    .expect("runs");
}

/// An animated edit begun after an instant one, both in one observation:
/// `touched` is what was committed, not what the open transaction has
/// staged.
#[test]
fn test_a_stage_in_the_same_observation_is_not_listed() {
    let mut stage = Stage::new(map());
    let mut tracker = stage.tracker();
    let edits = EditRegistry::new(Vec::new(), Vec::new());
    let (one, five) = (stage.node(1), stage.node(5));
    let steps = compose::set(
        stage.doc.doc(),
        DocKind::Node,
        vec![DocMutation::Node(NodeOp::SetOpacity(0.5))],
        &[one],
    )
    .expect("composes");
    stage.apply(steps);
    run_edit(
        &mut stage.doc,
        &mut Undrawn,
        &edits,
        "slow",
        Some(&[five]),
        ChangeSource::Edit,
        0.0,
    )
    .expect("starts");
    let events = events(&stage.observe(&mut tracker));
    assert_eq!(names(&events), ["document_changed", "edit_animation_started"]);
    assert_eq!(events[0].1["touched"], json!([{ "node": 1 }]));
    assert_eq!(events[0].1["source"], json!("console"));
}

/// A map whose node 1 has three sections, of one span, two and one, and
/// a presentation that moves a section to another channel.
const SECTIONS: &str = r##"{"format":1,"name":"sections",
"presentations":[
 {"id":"turn","name":"T","play":"hold","target":"sections","filter":{"fields":[[{"channel":0},{"Equals":false}]]},"mutations":[{"section":{"set_channel":9}}]}
],
"nodes":[
 {"id":1,"position":[0,0],"sections":[
  {"channel":0,"spans":[{"text":"a"}]},
  {"channel":1,"spans":[{"text":"b"},{"text":"c","weight":"bold"}]},
  {"channel":2,"spans":[{"text":"d"}]}]},
 {"id":5,"position":[900,0],"sections":[{"spans":[{"text":"five"}]}]}
]}"##;

/// **An event names what was committed, in the committed map.** A span of
/// section 1 is changed and committed; before the stream looks,
/// something that is not committed rearranges the map under the name: a
/// stage that removes section 0, section 1 or the node, or puts section 0
/// behind the rest; one of those on a base call that removes another
/// section; a presentation that puts section 0 behind the rest, alone and on a stage. The event names
/// the same span every time, as it does with nothing on the map, and
/// says nothing of the stage; taking it all back reports nothing.
///
/// Controls, each seen red: with names read from the tree as it stands,
/// removing section 0 lists section 0, and removing section 1 or the node
/// lists nothing; with the stage alone read back, the base call's removal
/// shifts the name; with the presentations left out, theirs does.
#[test]
fn test_a_committed_change_is_named_in_the_committed_map() {
    #[derive(Clone, Copy, Debug)]
    enum Act {
        Remove(usize),
        Behind(usize),
        Delete,
        Present,
    }
    use Act::{Behind, Delete, Present, Remove};
    // What goes into the base, what is staged, what plays.
    let cases: [&[(bool, Act)]; 11] = [
        &[],
        &[(false, Remove(0))],
        &[(false, Remove(1))],
        &[(false, Remove(2))],
        &[(false, Behind(0))],
        &[(false, Behind(1))],
        &[(false, Delete)],
        &[(true, Remove(0)), (false, Remove(1))],
        &[(true, Behind(0)), (false, Remove(0))],
        &[(false, Present)],
        &[(true, Remove(2)), (false, Behind(1)), (false, Present)],
    ];
    for case in cases {
        let mut stage = Stage::new(MindMapDocument::from_json_str(SECTIONS, None, 50).expect("loads"));
        let mut tracker = stage.tracker();
        let one = stage.node(1);
        let sections: Vec<NodeId> = children_of_kind(stage.doc.doc(), one, DocKind::Section).collect();
        let span = children_of_kind(stage.doc.doc(), sections[1], DocKind::Span)
            .nth(1)
            .expect("a second span");
        let steps = compose::set(
            stage.doc.doc(),
            DocKind::Span,
            vec![DocMutation::Span(SpanOp::SetText("changed".into()))],
            &[span],
        )
        .expect("composes");
        stage.apply(steps);

        let edits = case.iter().any(|(_, act)| !matches!(act, Present));
        if edits {
            assert!(stage.doc.begin(
                ChangeSource::Input,
                TransactionKind::Interactive,
                Interaction::Drag
            ));
        }
        for &(base, act) in case {
            let doc = stage.doc.doc();
            let steps = match act {
                Remove(at) => compose::remove(doc, DocKind::Section, &[sections[at]]),
                Behind(at) => compose::set(
                    doc,
                    DocKind::Section,
                    vec![DocMutation::Section(SectionOp::SetChannel(8))],
                    &[sections[at]],
                ),
                Delete => compose::delete(doc, &[one]),
                Present => {
                    let def = doc.definitions().presentations[0].clone();
                    stage.doc.start_presentation(&def, &[one], 0.0).expect("starts");
                    continue;
                }
            }
            .expect("composes");
            let req = EditRequest {
                steps,
                label: "test".into(),
            };
            if base {
                stage.doc.apply_in(Interaction::Drag, req).expect("applies");
            } else {
                stage.doc.stage(Interaction::Drag, req).expect("stages");
            }
        }
        let mut changed = stage.observe(&mut tracker);
        changed.retain(|change| change.class == Class::DocumentChanged);
        let changed = events(&changed);
        assert_eq!(names(&changed), ["document_changed"], "{case:?}");
        assert_eq!(
            changed[0].1["touched"],
            json!([{ "node": 1, "section": 1, "span": 1 }]),
            "{case:?}"
        );
        assert_eq!(
            changed[0].1["structural"],
            json!(false),
            "{case:?}: a stage's is not"
        );
        assert_eq!(changed[0].1["source"], json!("console"), "{case:?}");
        assert_eq!(edits, stage.doc.cancel(Interaction::Drag));
        assert!(
            stage.observe(&mut tracker).is_empty(),
            "{case:?}: a cancel is no change"
        );
    }
}

/// `steps` as a request.
fn request(steps: Vec<DocStep>) -> EditRequest {
    EditRequest {
        steps,
        label: "test".into(),
    }
}

/// The map of [`SECTIONS`], its node 1 and that node's sections.
fn sections() -> (Stage, NodeId, Vec<NodeId>) {
    let stage = Stage::new(MindMapDocument::from_json_str(SECTIONS, None, 50).expect("loads"));
    let one = stage.node(1);
    let sections = children_of_kind(stage.doc.doc(), one, DocKind::Section).collect();
    (stage, one, sections)
}

/// **A transaction is one change**: what left the map in any part of it
/// is listed by the name it had before all of it, by the commit and by a
/// redo, and what one part put in and a later one took out is listed by
/// neither.
///
/// Controls, each seen red: with each part's removals named before that
/// part, section 1 is not listed; with what no committed map held kept,
/// the added section is.
#[test]
fn test_a_transaction_of_several_parts_names_its_removals_before_it() {
    let interaction = Interaction::Drag;
    let begin = |stage: &mut Stage| {
        assert!(stage
            .doc
            .begin(ChangeSource::Input, TransactionKind::Interactive, interaction));
    };
    let remove = |stage: &Stage, own: &[NodeId]| {
        request(compose::remove(stage.doc.doc(), DocKind::Section, own).expect("composes"))
    };
    let told = |stage: &Stage, tracker: &mut Tracker| {
        let events = events(&stage.observe(tracker));
        assert_eq!(names(&events), ["document_changed"]);
        assert_eq!(events[0].1["structural"], json!(true));
        touched(&events[0].1)
    };

    let (mut stage, _, own) = sections();
    let mut tracker = stage.tracker();
    begin(&mut stage);
    let first = remove(&stage, &own[..1]);
    stage.doc.apply_in(interaction, first).expect("applies");
    let second = remove(&stage, &own[1..2]);
    stage.doc.stage(interaction, second).expect("stages");
    stage.doc.commit(interaction).expect("commits");
    let removed = [
        r#"{"node":1,"section":0,"span":0}"#,
        r#"{"node":1,"section":0}"#,
        r#"{"node":1,"section":1,"span":0}"#,
        r#"{"node":1,"section":1,"span":1}"#,
        r#"{"node":1,"section":1}"#,
    ];
    assert_eq!(told(&stage, &mut tracker), removed);
    stage.doc.undo().expect("undoes");
    assert_eq!(told(&stage, &mut tracker), removed, "put back where they were");
    stage.doc.redo().expect("redoes");
    assert_eq!(told(&stage, &mut tracker), removed);

    let (mut stage, one, own) = sections();
    let mut tracker = stage.tracker();
    begin(&mut stage);
    let add = compose::add_section(stage.doc.doc(), one, Some(own[2]), &[]).expect("composes");
    stage.doc.apply_in(interaction, request(add)).expect("applies");
    let added = children_of_kind(stage.doc.doc(), one, DocKind::Section)
        .nth(3)
        .expect("the added section");
    let taken = remove(&stage, &[added, own[2]]);
    stage.doc.stage(interaction, taken).expect("stages");
    stage.doc.commit(interaction).expect("commits");
    let removed = [r#"{"node":1,"section":2,"span":0}"#, r#"{"node":1,"section":2}"#];
    assert_eq!(told(&stage, &mut tracker), removed);
    stage.doc.undo().expect("undoes");
    assert_eq!(told(&stage, &mut tracker), removed, "put back where it was");
    stage.doc.redo().expect("redoes");
    assert_eq!(told(&stage, &mut tracker), removed);
}

/// **A name that may be out of date says so.** Section 2 is changed, and
/// then something shifts the sections: one before it is removed, moved
/// behind it, or added. One observation of both names it as it stands;
/// an observation each, folded, keeps the name it had at the first. The
/// event is `structural` either way, at the newer revision, and the node
/// it names is the same one. Where the second change shifts nothing, no
/// name is out of date and the event is not `structural`.
///
/// Controls, each seen red: with `structural` read from the kinds of
/// touch, a section moved behind the others is not; with the older
/// event's `structural` alone kept by a fold, none is.
#[test]
fn test_a_name_that_may_be_out_of_date_comes_with_structural() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Then {
        Remove,
        Behind,
        Add,
        InPlace,
    }
    for (then, now_at) in [
        (Then::Remove, 1),
        (Then::Behind, 1),
        (Then::Add, 3),
        (Then::InPlace, 2),
    ] {
        for folded in [false, true] {
            let case = format!("{then:?}, folded: {folded}");
            let (mut stage, one, own) = sections();
            let mut session = Session::default();
            session.subscribe([Class::DocumentChanged].into_iter().collect(), false);
            session.baseline(&stage.now());
            let section = |stage: &Stage, op: SectionOp, on: NodeId| {
                compose::set(
                    stage.doc.doc(),
                    DocKind::Section,
                    vec![DocMutation::Section(op)],
                    &[on],
                )
                .expect("composes")
            };
            let steps = section(&stage, SectionOp::Nudge(Vec2::ONE), own[2]);
            stage.apply(steps);
            if folded {
                session.observe(&stage.now(), Driver::App);
            }
            let doc = stage.doc.doc();
            let steps = match then {
                Then::Remove => compose::remove(doc, DocKind::Section, &own[..1]).expect("composes"),
                Then::Behind => section(&stage, SectionOp::SetChannel(9), own[0]),
                Then::Add => compose::add_section(doc, one, None, &[]).expect("composes"),
                Then::InPlace => section(&stage, SectionOp::Nudge(Vec2::ONE), own[0]),
            };
            stage.apply(steps);
            session.observe(&stage.now(), Driver::App);
            let queued = session.pop_pending().expect("an event");
            assert!(session.pop_pending().is_none(), "{case}: one event");
            let data = serde_json::to_value(&queued.event).expect("serializes")["data"].clone();
            let now = element_ref(stage.doc.doc(), own[2]);
            assert_eq!(
                now,
                json!({ "node": 1, "section": now_at }),
                "precondition: {case}"
            );
            let named = if folded {
                json!({ "node": 1, "section": 2 })
            } else {
                now
            };
            assert!(touched(&data).contains(&named.to_string()), "{case}: {data}");
            assert_eq!(data["structural"], json!(then != Then::InPlace), "{case}");
            assert_eq!(data["document_revision"], json!(2), "{case}");
            assert_eq!(stage.node(1), one, "{case}");
        }
    }
}

/// A verb that stops an instance already at its end, then starts another
/// before a tick, reports both ends and starts.
#[test]
fn test_an_instance_stopped_at_its_end_is_reported_stopped() {
    let mut stage = Stage::new(map());
    let mut tracker = stage.tracker();
    let (mut clock, start) = clock();
    let edits = EditRegistry::new(Vec::new(), Vec::new());
    invoke(&mut stage, &edits, "swap", start);
    let mut seen = stage.observe(&mut tracker);
    clock.advance_to(start + 106.0);
    animation::tick(Some(&mut stage.doc), &mut Undrawn, &edits, &clock);
    seen.extend(stage.observe(&mut tracker));
    assert_eq!(instances(&seen, Class::PresentationStarted), [0, 1]);
    assert_eq!(instances(&seen, Class::PresentationStopped), [0]);
}

/// A `once` that takes no time is started and stopped.
#[test]
fn test_an_instant_once_is_started_and_stopped() {
    let mut stage = Stage::new(map());
    let mut tracker = stage.tracker();
    let edits = EditRegistry::new(Vec::new(), Vec::new());
    invoke(&mut stage, &edits, "flash", 0.0);
    let seen = stage.observe(&mut tracker);
    assert_eq!(instances(&seen, Class::PresentationStarted), [0]);
    assert_eq!(instances(&seen, Class::PresentationStopped), [0]);
}

/// An instance whose node the history can no longer bring back is
/// stopped.
#[test]
fn test_an_instance_of_a_node_that_is_gone_for_good_is_stopped() {
    let mut stage = Stage::new(MindMapDocument::from_json_str(MAP, None, 1).expect("loads"));
    let mut tracker = stage.tracker();
    let edits = EditRegistry::new(Vec::new(), Vec::new());
    invoke(&mut stage, &edits, "go", 0.0);
    let one = stage.node(1);
    let steps = compose::delete(stage.doc.doc(), &[one]).expect("composes");
    stage.apply(steps);
    let mut seen = stage.observe(&mut tracker);
    assert!(
        instances(&seen, Class::PresentationStopped).is_empty(),
        "undoable"
    );
    // The history holds one entry: the next change frees the node.
    let create = compose::create_root(stage.doc.doc(), glam::Vec2::ZERO).expect("composes");
    stage.apply(create);
    seen = stage.observe(&mut tracker);
    assert_eq!(instances(&seen, Class::PresentationStopped), [0]);
}

/// **An instance that ends while its node is out of the map is reported
/// stopped at its end** (#408), though nothing owes a frame: the first
/// tick at or past the end reports it, once, and none before it.
///
/// Control, seen red: with an absent instance passed over by the tick,
/// nothing is reported.
#[test]
fn test_an_instance_that_ends_with_its_node_deleted_is_stopped() {
    let mut stage = Stage::new(map());
    let mut tracker = stage.tracker();
    let (mut clock, start) = clock();
    let edits = EditRegistry::new(Vec::new(), Vec::new());
    let once = parse_presentations(
        r#"{"presentations":[{"id":"o","name":"O","play":"once","target":"node",
        "mutations":[{"node":{"set_opacity":0.5}}],"animate":{"ms":40},"return":{"ms":40}}]}"#,
    )
    .expect("reads")
    .remove(0);
    let one = stage.node(1);
    let id = stage
        .doc
        .start_presentation(&once, &[one], start)
        .expect("starts")[0]
        .0;
    let steps = compose::delete(stage.doc.doc(), &[one]).expect("composes");
    stage.apply(steps);
    let mut stopped = Vec::new();
    for ms in [16.0, 32.0, 48.0, 64.0, 80.0, 96.0] {
        clock.advance_to(start + ms);
        assert!(!stage.doc.animations_moving(), "no frame is owed at {ms} ms");
        animation::tick(Some(&mut stage.doc), &mut Undrawn, &edits, &clock);
        for instance in instances(&stage.observe(&mut tracker), Class::PresentationStopped) {
            stopped.push((ms, instance));
        }
    }
    assert_eq!(stopped, [(80.0, id)]);
}

/// A held run released after its last step was not canceled.
#[test]
fn test_a_held_verb_released_after_its_steps_is_not_cancelled() {
    let mut stage = Stage::new(map());
    let mut tracker = stage.tracker();
    let (mut clock, start) = clock();
    let edits = EditRegistry::new(Vec::new(), Vec::new());
    let one = stage.node(1);
    let hover = |stage: &mut Stage, on: Option<NodeId>, now_ms: f64| {
        Host {
            doc: &mut stage.doc,
            drawn: &mut Undrawn,
            edits: &edits,
        }
        .hover(on, now_ms)
    };
    hover(&mut stage, Some(one), start);
    clock.advance_to(start + 1_000.0);
    animation::tick(Some(&mut stage.doc), &mut Undrawn, &edits, &clock);
    stage.observe(&mut tracker);
    hover(&mut stage, None, start + 1_000.0);
    let events = events(&stage.observe(&mut tracker));
    assert_eq!(names(&events), ["verb_finished"]);
    assert_eq!(events[0].1["cancelled"], json!(false));
}

/// The view clears its feed once per loop: what began and ended after a
/// clear is still reported.
#[test]
fn test_lifecycles_are_reported_after_the_feed_is_cleared() {
    let mut stage = Stage::new(map());
    let mut tracker = stage.tracker();
    let edits = EditRegistry::new(Vec::new(), Vec::new());
    for expected in [0, 1] {
        invoke(&mut stage, &edits, "flash", 0.0);
        stage.drain();
        let seen = stage.observe(&mut tracker);
        assert_eq!(instances(&seen, Class::PresentationStarted), [expected]);
        stage.feed.clear();
    }
}

/// A replaced document numbers its logs from the start, and all it logs
/// is reported.
#[test]
fn test_a_new_documents_lifecycles_are_reported_from_its_first() {
    let mut stage = Stage::new(map());
    let mut tracker = stage.tracker();
    let edits = EditRegistry::new(Vec::new(), Vec::new());
    invoke(&mut stage, &edits, "flash", 0.0);
    stage.observe(&mut tracker);
    // It has logged before anything looks at it.
    stage.doc = map();
    invoke(&mut stage, &edits, "flash", 0.0);
    let seen = stage.observe(&mut tracker);
    assert_eq!(instances(&seen, Class::PresentationStarted), [0]);
}

/// An animated edit another change finishes is completed.
#[test]
fn test_an_edit_finished_by_another_change_is_completed() {
    let mut stage = Stage::new(map());
    let mut tracker = stage.tracker();
    let edits = EditRegistry::new(Vec::new(), Vec::new());
    let one = stage.node(1);
    run_edit(
        &mut stage.doc,
        &mut Undrawn,
        &edits,
        "slow",
        Some(&[one]),
        ChangeSource::Edit,
        0.0,
    )
    .expect("starts");
    stage.observe(&mut tracker);
    let create = compose::create_root(stage.doc.doc(), glam::Vec2::ZERO).expect("composes");
    stage.apply(create);
    let events = events(&stage.observe(&mut tracker));
    assert!(
        names(&events).contains(&"edit_animation_completed"),
        "{:?}",
        names(&events)
    );
}

/// With only the starts subscribed, a stop between two starts still
/// parts them into two events.
#[test]
fn test_an_unheard_stop_still_parts_two_starts() {
    let mut stage = Stage::new(map());
    let mut tracker = Tracker::default();
    let wanted: Classes = [Class::PresentationStarted].into_iter().collect();
    tracker.changes(&stage.now(), wanted, Driver::App);
    let edits = EditRegistry::new(Vec::new(), Vec::new());
    invoke(&mut stage, &edits, "flash", 0.0);
    invoke(&mut stage, &edits, "flash", 0.0);
    let (_, changes) = tracker.changes(&stage.now(), wanted, Driver::App);
    assert_eq!(changes.len(), 2);
}

/// No event folds across a document swap, subscribed to
/// `document_replaced` or not.
#[test]
fn test_no_event_is_folded_across_a_replaced_document() {
    let mut stage = Stage::new(map());
    let mut session = Session::default();
    session.subscribe(
        [Class::DocumentChanged, Class::PresentationStarted]
            .into_iter()
            .collect(),
        false,
    );
    session.baseline(&stage.now());
    let edits = EditRegistry::new(Vec::new(), Vec::new());
    let change_and_present = |stage: &mut Stage, session: &mut Session| {
        let one = stage.node(1);
        let steps = compose::set(
            stage.doc.doc(),
            DocKind::Node,
            vec![DocMutation::Node(NodeOp::SetOpacity(0.5))],
            &[one],
        )
        .expect("composes");
        stage.apply(steps);
        invoke(stage, &edits, "go", 0.0);
        session.observe(&stage.now(), Driver::App);
    };
    change_and_present(&mut stage, &mut session);
    // Held over the swap: the transport had no room for it.
    let held = session.pop_pending().expect("queued");
    stage.doc = map();
    session.observe(&stage.now(), Driver::App);
    change_and_present(&mut stage, &mut session);
    session.requeue(held);
    let mut classes = Vec::new();
    while let Some(queued) = session.pop_pending() {
        let event = serde_json::to_value(&queued.event).expect("serializes");
        classes.push(event["event"].as_str().expect("a class").to_string());
    }
    assert_eq!(
        classes,
        [
            "document_changed",
            "presentation_started",
            "document_changed",
            "presentation_started"
        ]
    );
}

/// The most one event names (`format/ipc.md` §"Long lists").
const NAMES: usize = 4096;

/// A map of [`NAMES`] and eight more root nodes, with an edit, a
/// presentation and a verb that presents it on all of them.
fn big() -> Stage {
    let nodes: Vec<String> = (1..=NAMES + 8)
        .map(|id| format!(r#"{{"id":{id},"position":[{id},0]}}"#))
        .collect();
    let all_ids: Vec<String> = (1..=NAMES + 8).map(|id| id.to_string()).collect();
    let map = format!(
        r#"{{"format":1,"name":"big",
"edits":[{{"id":"slow","name":"Slow","reach":"self","target":"node","mutations":[{{"node":{{"nudge":[0.0,1.0]}}}}],"animate":{{"ms":10}}}}],
"presentations":[{{"id":"p","name":"P","play":"hold","target":"node","mutations":[{{"node":{{"set_opacity":0.5}}}}]}}],
"verbs":[{{"id":"all","name":"All","steps":[{{"present":"p","on":{{"nodes":[{}]}}}}]}}],
"nodes":[{}]}}"#,
        all_ids.join(","),
        nodes.join(",")
    );
    Stage::new(MindMapDocument::from_json_str(&map, None, 2).expect("loads"))
}

/// The first `count` root nodes of [`big`].
fn first(stage: &Stage, count: usize) -> Vec<NodeId> {
    let doc = stage.doc.doc();
    doc.children(doc.root())
        .filter(|&id| doc.get(id).is_some_and(|e| e.kind() == DocKind::Node))
        .take(count)
        .collect()
}

fn fade(stage: &mut Stage, nodes: &[NodeId], opacity: f32) {
    let steps = compose::set(
        stage.doc.doc(),
        DocKind::Node,
        vec![DocMutation::Node(NodeOp::SetOpacity(opacity))],
        nodes,
    )
    .expect("composes");
    stage.apply(steps);
}

/// An event names [`NAMES`] things; with one more its list is `null`,
/// it says so, and every other field stays.
#[test]
fn test_a_list_too_long_for_one_event_is_left_out() {
    for (count, truncated) in [(NAMES, false), (NAMES + 1, true)] {
        let mut stage = big();
        let mut tracker = stage.tracker();
        let nodes = first(&stage, count);
        let length = |list: &Value| list.as_array().map(Vec::len);
        let expected = (!truncated).then_some(count);

        fade(&mut stage, &nodes, 0.25);
        stage.mode = InteractionMode::Reparent {
            sources: nodes.clone(),
        };
        let changes = events(&stage.observe(&mut tracker));
        assert_eq!(names(&changes), ["document_changed", "mode_changed"]);
        let [changed, mode] = [&changes[0].1, &changes[1].1];
        assert_eq!(length(&changed["touched"]), expected, "{count}");
        assert_eq!(changed["structural"], json!(false));
        assert_eq!(changed["source"], json!("console"));
        assert_eq!(length(&mode["mode"]["sources"]), expected);
        assert_eq!(mode["mode"]["kind"], json!("Reparent"));
        for data in [changed, mode] {
            assert_eq!(data["truncated"], json!(truncated), "{count}");
        }
    }
}

/// A selection of more than [`NAMES`] elements is reported with its
/// count and no element list; `query.selection` still lists them.
#[test]
fn test_a_selection_too_long_for_one_event_keeps_its_count() {
    for (count, truncated) in [(NAMES, false), (NAMES + 1, true)] {
        let mut stage = big();
        let mut tracker = stage.tracker();
        let nodes = first(&stage, count);
        stage.doc.selection.set(nodes);
        let changes = events(&stage.observe(&mut tracker));
        assert_eq!(names(&changes), ["selection_changed"]);
        let data = &changes[0].1;
        assert_eq!(data["selection"]["count"], json!(count));
        assert_eq!(
            data["selection"]["elements"].as_array().map(Vec::len),
            (!truncated).then_some(count)
        );
        assert_eq!(data["truncated"], json!(truncated), "{count}");
        assert_eq!(
            stage.doc.ipc_selection_json()["elements"]
                .as_array()
                .map(Vec::len),
            Some(count),
            "query.selection lists them all"
        );
    }
}

/// The presentation and edit-animation events leave their lists out the
/// same way.
#[test]
fn test_too_many_instances_or_anchors_are_left_out() {
    let mut stage = big();
    let mut tracker = stage.tracker();
    let edits = EditRegistry::new(Vec::new(), Vec::new());
    let nodes = first(&stage, NAMES + 1);
    Host {
        doc: &mut stage.doc,
        drawn: &mut Undrawn,
        edits: &edits,
    }
    .invoke("all", None, false, 0.0)
    .expect("runs");
    run_edit(
        &mut stage.doc,
        &mut Undrawn,
        &edits,
        "slow",
        Some(&nodes),
        ChangeSource::Edit,
        0.0,
    )
    .expect("starts");
    let changes = stage.observe(&mut tracker);
    for (class, key) in [
        (Class::PresentationStarted, "instances"),
        (Class::EditAnimationStarted, "anchors"),
    ] {
        let data = &changes
            .iter()
            .find(|change| change.class == class)
            .expect("an event")
            .data;
        assert_eq!(data[key], Value::Null, "{}", class.name());
        assert_eq!(data["truncated"], json!(true));
    }
}

/// The bytes of a list, or of the events that wait, as the format states
/// them.
const LIST_BYTES: usize = 1 << 20;
const QUEUE_BYTES: usize = 16 << 20;

/// A map of 1,000 nodes, with a presentation and a verb whose ids are
/// `id` long; the verb presents the presentation on every node.
fn long_names(id: usize) -> Stage {
    let nodes: Vec<String> = (1..=1_000)
        .map(|id| format!(r#"{{"id":{id},"position":[{id},0]}}"#))
        .collect();
    let on: Vec<String> = (1..=1_000).map(|id| id.to_string()).collect();
    let (presentation, verb) = ("p".repeat(id), "v".repeat(id));
    let map = format!(
        r#"{{"format":1,"name":"long",
"presentations":[{{"id":"{presentation}","name":"P","play":"hold","target":"node","mutations":[{{"node":{{"set_opacity":0.5}}}}]}}],
"verbs":[{{"id":"{verb}","name":"V","steps":[{{"present":"{presentation}","on":{{"nodes":[{}]}}}}]}}],
"nodes":[{}]}}"#,
        on.join(","),
        nodes.join(",")
    );
    Stage::new(MindMapDocument::from_json_str(&map, None, 2).expect("loads"))
}

/// **An event's list is bounded in bytes as in names**, and one past the
/// bound is sent without it, not dropped: 1,000 instances of a
/// presentation whose id is 100,000 bytes long, which would be 100 MB, or
/// 8,000 bytes long, which the queue would hold. An id short enough that
/// the 1,000 fit is listed 1,000 times.
///
/// Controls, each seen red: with neither the list's bytes nor the
/// queue's counted, the event is over 100,000,000 bytes; with the list's
/// alone not counted, the one of 8,000 is.
#[test]
fn test_a_list_is_bounded_in_bytes() {
    for (id, fits) in [(900, true), (8_000, false), (100_000, false)] {
        let mut stage = long_names(id);
        let mut session = Session::default();
        session.subscribe([Class::PresentationStarted].into_iter().collect(), false);
        session.baseline(&stage.now());
        invoke(
            &mut stage,
            &EditRegistry::new(Vec::new(), Vec::new()),
            &"v".repeat(id),
            0.0,
        );
        session.observe(&stage.now(), Driver::App);
        let queued = session.pop_pending().expect("an event");
        let event = serde_json::to_string(&queued.event).expect("serializes");
        assert!(event.len() < LIST_BYTES + 1_000, "{} bytes", event.len());
        let event: Value = serde_json::from_str(&event).expect("reads");
        let data = &event["data"];
        assert_eq!(data["instances"].as_array().map(Vec::len), fits.then_some(1_000));
        assert_eq!(data["truncated"], json!(!fits));
        assert_eq!(
            data["presentation_epoch"],
            json!(stage.doc.doc().presentation_epoch())
        );
        assert!(session.pop_pending().is_none());
    }
}

/// **What waits is bounded in bytes**, whatever holds them: 400 runs of a
/// verb whose id is 64,000 bytes long are 800 events and 51 MB, of which
/// the queue keeps the newest 16 MiB.
///
/// Control, seen red: with events and names alone counted, all 800 wait.
#[test]
fn test_the_events_that_wait_are_bounded_in_bytes() {
    let id = 64_000;
    let mut stage = long_names(id);
    let edits = EditRegistry::new(Vec::new(), Vec::new());
    let mut session = Session::default();
    session.subscribe(
        [Class::VerbStarted, Class::VerbFinished].into_iter().collect(),
        false,
    );
    session.baseline(&stage.now());
    for _ in 0..400 {
        invoke(&mut stage, &edits, &"v".repeat(id), 0.0);
        session.observe(&stage.now(), Driver::App);
    }
    let (mut bytes, mut runs) = (0, Vec::new());
    while let Some(queued) = session.pop_pending() {
        let event = serde_json::to_value(&queued.event).expect("serializes");
        bytes += event["data"].to_string().len();
        runs.push(event["data"]["run"].as_u64().expect("a run"));
    }
    assert!(bytes <= QUEUE_BYTES, "{bytes} bytes waited");
    assert!(
        bytes > QUEUE_BYTES - 2 * id,
        "{bytes} bytes: more was dropped than the bound asks"
    );
    assert_eq!(runs.last(), Some(&399), "the oldest went, not the newest");
    assert!(runs.is_sorted());
}

/// The items made for lists, and the records and notes read, while `f`
/// runs.
fn work_of(f: impl FnOnce()) -> (usize, usize) {
    let before = work::so_far();
    f();
    let after = work::so_far();
    (after.0 - before.0, after.1 - before.1)
}

/// **No list is built past its limit**, to be measured afterwards. One
/// whose length is known is not built at all when it is too long — a
/// mode's `sources`, an edit's `anchors`, a selection — and one that is
/// found as it is built stops at the item that passes the limit: the
/// elements of a change, instances, counted in names and in bytes.
///
/// What is counted is the items made, not those a list was handed.
///
/// Controls, each seen red: with a list's count not asked first; with
/// items made after the list is closed, of instances and of elements; and
/// with a mode's `sources`, a selection's `elements` or an edit's
/// `anchors` gathered whole and handed over after.
#[test]
fn test_no_list_is_built_past_its_limit() {
    let edits = EditRegistry::new(Vec::new(), Vec::new());
    let hear = |stage: &Stage, tracker: &mut Tracker, class: Class| {
        let mut reported = Vec::new();
        let (listed, _) = work_of(|| {
            reported = tracker
                .changes(&stage.now(), [class].into_iter().collect(), Driver::App)
                .1;
        });
        assert_eq!(reported.len(), 1, "{}", class.name());
        assert_eq!(reported[0].data["truncated"], json!(true), "{}", class.name());
        listed
    };

    let mut stage = big();
    let nodes = first(&stage, NAMES + 8);
    let mut tracker = stage.tracker();
    fade(&mut stage, &nodes, 0.25);
    assert_eq!(hear(&stage, &mut tracker, Class::DocumentChanged), NAMES + 1);
    stage.mode = InteractionMode::Connect {
        sources: nodes.clone(),
    };
    assert_eq!(hear(&stage, &mut tracker, Class::ModeChanged), 0);
    stage.doc.selection.set(nodes.clone());
    assert_eq!(hear(&stage, &mut tracker, Class::SelectionChanged), 0);
    invoke(&mut stage, &edits, "all", 0.0);
    assert_eq!(hear(&stage, &mut tracker, Class::PresentationStarted), NAMES + 1);
    run_edit(
        &mut stage.doc,
        &mut Undrawn,
        &edits,
        "slow",
        Some(&nodes),
        ChangeSource::Edit,
        0.0,
    )
    .expect("starts");
    assert_eq!(hear(&stage, &mut tracker, Class::EditAnimationStarted), 0);

    let mut stage = long_names(100_000);
    let mut tracker = stage.tracker();
    invoke(&mut stage, &edits, &"v".repeat(100_000), 0.0);
    assert_eq!(
        hear(&stage, &mut tracker, Class::PresentationStarted),
        LIST_BYTES / 100_000 + 1
    );
}

/// **An observation nobody listens to builds and reads nothing**: with
/// every class differing at once and nothing subscribed, no item of a
/// list is built and no record or note read, and the counters advance as
/// they do for a listener; the next one, for everybody, reports nothing
/// of it. Heard, the same changes are built and read.
///
/// Control, seen red: with the notes read before a class is asked for,
/// the count is not zero.
#[test]
fn test_an_observation_nobody_hears_builds_and_reads_nothing() {
    let edits = EditRegistry::new(Vec::new(), Vec::new());
    for heard in [Classes::default(), all()] {
        let mut stage = Stage::new(map());
        let mut tracker = stage.tracker();
        let before = tracker.revisions(&stage.now()).revision;
        let one = stage.node(1);
        invoke(&mut stage, &edits, "go", 0.0);
        run_edit(
            &mut stage.doc,
            &mut Undrawn,
            &edits,
            "slow",
            Some(&[one]),
            ChangeSource::Edit,
            0.0,
        )
        .expect("starts");
        fade(&mut stage, &[one], 0.25);
        stage.doc.selection.set(vec![one]);
        stage.camera.zoom = 2.0;
        stage.mode = InteractionMode::Connect { sources: vec![one] };
        let mut reported = Vec::new();
        let work = work_of(|| {
            let (revisions, changes) = tracker.changes(&stage.now(), heard, Driver::App);
            assert_eq!(revisions.revision, before + 1);
            reported = changes;
        });
        if heard.is_empty() {
            assert!(reported.is_empty());
            assert_eq!(work, (0, 0));
        } else {
            let classes: Vec<&str> = reported.iter().map(|change| change.class.name()).collect();
            assert_eq!(
                classes,
                [
                    "document_changed",
                    "selection_changed",
                    "camera_changed",
                    "mode_changed",
                    "verb_started",
                    "verb_finished",
                    "edit_animation_started",
                    "edit_animation_completed",
                    "presentation_started"
                ]
            );
            assert!(work.0 >= 5 && work.1 >= 6, "{work:?}");
        }
        assert!(stage.observe(&mut tracker).is_empty(), "seen, heard or not");
    }
}

/// The `document_changed` events `stage` owes `tracker`; it reports
/// nothing else but a selection.
fn changed(stage: &Stage, tracker: &mut Tracker) -> Vec<Value> {
    events(&stage.observe(tracker))
        .into_iter()
        .filter(|(name, _)| *name != "selection_changed")
        .map(|(name, data)| {
            assert_eq!(name, "document_changed");
            data
        })
        .collect()
}

/// **An editor's commit is a change of the document, by the user**: a new
/// node typed into and committed is one `document_changed`, source
/// `input`, that lists the node. Its open, every stage of its text and a
/// cancel report nothing.
///
/// Controls, each seen red: with a cancel that commits, it is reported;
/// with the session's source `edit`, the event says so.
#[test]
fn test_a_new_nodes_editor_reports_its_commit_alone() {
    for commit in [true, false] {
        let mut stage = Stage::new(text_fixture());
        let mut tracker = stage.tracker();
        let mut session = TextSession::open_orphan(&mut stage.doc, Vec2::new(40.0, 40.0)).expect("opens");
        assert!(
            changed(&stage, &mut tracker).is_empty(),
            "opening commits nothing"
        );
        for text in ["a", "b"] {
            session.type_key(None, &Key::Character(SmolStr::new(text)));
            assert!(session.stage(&mut stage.doc));
            assert!(changed(&stage, &mut tracker).is_empty(), "nor does a stage");
        }
        let node = element_ref(stage.doc.doc(), session.node());
        if commit {
            session.commit(&mut stage.doc).expect("commits");
        } else {
            session.cancel(&mut stage.doc);
        }
        let changed = changed(&stage, &mut tracker);
        if !commit {
            assert_eq!(changed, Vec::<Value>::new());
            continue;
        }
        let [event] = changed.as_slice() else {
            panic!("one event: {changed:?}");
        };
        assert_eq!(event["source"], json!("input"));
        assert_eq!(event["structural"], json!(true));
        assert!(
            event["touched"].as_array().expect("a list").contains(&node),
            "{event}"
        );
    }
}

/// The same for the single-line editor, on a label that was not there: a
/// path has none, and the editor inserts it. The commit lists the label;
/// the open, the stages and a cancel report nothing.
///
/// Controls, each seen red: the same two.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn test_a_new_labels_editor_reports_its_commit_alone() {
    use super::single_line_edit::{LineSession, SingleLineTarget};

    for commit in [true, false] {
        let mut stage = Stage::new(text_fixture());
        let mut tracker = stage.tracker();
        let one = stage.node(1);
        let host = children_of_kind(stage.doc.doc(), one, DocKind::Link)
            .find(|&link| {
                matches!(
                    SingleLineTarget::label_of(stage.doc.doc(), link),
                    Ok(SingleLineTarget::NewLabel { .. })
                )
            })
            .expect("a line link with no label");
        let mut session =
            LineSession::open(&mut stage.doc, SingleLineTarget::NewLabel { host }, false).expect("opens");
        assert!(session.created_label());
        assert!(
            changed(&stage, &mut tracker).is_empty(),
            "opening commits nothing"
        );
        for text in ["a", "b"] {
            session.type_key(&Key::Character(SmolStr::new(text)));
            assert!(session.stage(&mut stage.doc));
            assert!(changed(&stage, &mut tracker).is_empty(), "nor does a stage");
        }
        let label = element_ref(stage.doc.doc(), session.owner());
        if commit {
            session.commit(&mut stage.doc).expect("commits");
        } else {
            session.cancel(&mut stage.doc);
        }
        let changed = changed(&stage, &mut tracker);
        if !commit {
            assert_eq!(changed, Vec::<Value>::new());
            continue;
        }
        let [event] = changed.as_slice() else {
            panic!("one event: {changed:?}");
        };
        assert_eq!(event["source"], json!("input"));
        assert_eq!(event["structural"], json!(true));
        assert!(
            event["touched"].as_array().expect("a list").contains(&label),
            "{event}"
        );
    }
}

/// `mode_changed` carries the mode as `query.mode` does, in every one of
/// its forms; `NodeEdit` names its node, and none once the node is gone.
///
/// Control, seen red: with `NodeEdit` projected without its `node`.
#[test]
fn test_mode_changed_carries_each_mode() {
    let mut stage = Stage::new(map());
    let mut tracker = stage.tracker();
    let (one, five) = (stage.node(1), stage.node(5));
    let sources = vec![five, one];
    let resized = InteractionMode::Resize {
        target: super::ResizeTarget::Node(five),
    };
    let resized_json = resized.to_ipc_json(Some(stage.doc.doc()));
    assert_eq!(resized_json["kind"], json!("Resize"));
    for (mode, expected) in [
        (
            InteractionMode::NodeEdit { node: five },
            json!({ "kind": "NodeEdit", "node": 5 }),
        ),
        (
            InteractionMode::NodeEdit { node: one },
            json!({ "kind": "NodeEdit", "node": 1 }),
        ),
        (
            InteractionMode::Reparent {
                sources: sources.clone(),
            },
            json!({ "kind": "Reparent", "sources": [5, 1] }),
        ),
        (
            InteractionMode::Connect { sources },
            json!({ "kind": "Connect", "sources": [5, 1] }),
        ),
        (resized, resized_json),
        (InteractionMode::Default, json!({ "kind": "Default" })),
    ] {
        stage.mode = mode;
        assert_eq!(stage.mode.to_ipc_json(Some(stage.doc.doc())), expected);
        let reported = events(&stage.observe(&mut tracker));
        assert_eq!(names(&reported), ["mode_changed"]);
        assert_eq!(reported[0].1, json!({ "mode": expected, "truncated": false }));
        assert!(stage.observe(&mut tracker).is_empty(), "reported once");
    }

    let steps = compose::delete(stage.doc.doc(), &[one]).expect("composes");
    stage.apply(steps);
    stage.mode = InteractionMode::NodeEdit { node: one };
    let reported = events(&stage.observe(&mut tracker));
    assert_eq!(names(&reported), ["document_changed", "mode_changed"]);
    assert_eq!(reported[1].1["mode"], json!({ "kind": "NodeEdit", "node": null }));
}
