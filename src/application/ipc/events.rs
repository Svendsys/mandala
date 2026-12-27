// SPDX-License-Identifier: MPL-2.0

//! The event stream and the revision counters (`format/ipc.md`
//! §`events`).
//!
//! **Observation.** A [`Tracker`] is handed a read-only [`Observed`]
//! view of the app at the points the event loop already passes through,
//! remembers what it saw last, and reports the difference. A keystroke,
//! a console line and an IPC command are therefore all seen the same
//! way, and a 200-step macro is one difference. The document's own
//! revision (`Document::revision`) is what makes "the model changed" a
//! comparison of two integers rather than a walk. **What changed is
//! never worked out by comparing two documents**: `document_changed` is
//! built from the change records (`ChangeRecord`), and the presentation,
//! edit-animation and verb events from the logs their runtimes keep
//! ([`Feed`], and what the document has not yet handed the view;
//! [`super::payloads`]).
//!
//! **Three counters.** `document_revision` is the document's: committed
//! model changes, untouched by a selection, the camera or a
//! presentation; `presentation_epoch` is the presentation layer's; a replaced
//! document starts its own, which `document_replaced` announces with the
//! new document's generation. `revision` is this module's: it advances
//! once per observation in which *any* event class had something to
//! report, so a view-only change (a zoom, a selection) moves it while the
//! document's stays put, and it is monotonic per process. An observation
//! is the unit: two changes between two observations advance `revision`
//! once.
//!
//! **Delivery** is the main thread's: observations queue
//! [`Event`]s in a [`Session`], and the transport offers them to the
//! controller after the replies of the drain that produced them
//! (`transport::IpcServer::drain`). Events never pause execution. A
//! queue the controller is not draining is coalesced rather than grown
//! ([`Class::coalescing`]).

use std::collections::VecDeque;

use rustc_hash::FxHashSet;
use serde_json::{json, Value};

use baumhard::arena::NodeId;
use baumhard::document::writer::ChangeSource;
use baumhard::gfx_structs::camera::Camera2D;

use crate::application::app::InteractionMode;
use crate::application::document::MindMapDocument;
use crate::application::view::Feed;

use super::envelope::{Event, Reply};
use super::payloads::{self, Held, Listing};
use super::space::camera_json;
use super::wait::{PendingWait, Settling};

/// Events a session holds back before the oldest is dropped. A
/// `verbose` subscription can reach it, and a client that stops reading
/// while edit animations or verbs keep running, whose events are never
/// folded into each other. What is dropped can be of any class.
const PENDING_CAP: usize = 4096;

/// Things the events held back name among them before the oldest is
/// dropped, beside [`PENDING_CAP`].
const PENDING_NAMES: usize = 65_536;

/// Bytes the events held back take among them, their `data` as JSON,
/// before the oldest is dropped, beside [`PENDING_CAP`]: a name is as
/// long as the map makes it. No event the outbound cap would let through
/// is too large to wait.
const PENDING_BYTES: usize = 16 << 20;
const _: () = assert!(PENDING_BYTES >= super::envelope::OUTBOUND_FRAME_CAP);

/// The three transport-level classes, with what `describe` says they
/// mean: never subscription-gated, and not [`Class`]es.
pub(crate) const TRANSPORT_EVENTS: &[(&str, &str)] = &[
    (
        "connection_rejected",
        "Sent to a refused connection instead of `hello` while another controller is attached; then closed.",
    ),
    (
        "hello",
        "The greeting on accept: protocol, app, version, pid, and the loaded map's path (null before the first load).",
    ),
    (
        "shutdown",
        "Best-effort notice, before the socket closes, that the app is exiting.",
    ),
];

/// Whether `word` names one of the [`TRANSPORT_EVENTS`].
pub(crate) fn is_transport_event(word: &str) -> bool {
    TRANSPORT_EVENTS.iter().any(|(name, _)| *name == word)
}

/// A subscribable event class. The three transport-level classes
/// (`hello`, `shutdown`, `connection_rejected`) are not here: they
/// are never subscription-gated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Class {
    DocumentChanged,
    DocumentReplaced,
    SelectionChanged,
    CameraChanged,
    ModeChanged,
    PresentationStarted,
    PresentationStopped,
    EditAnimationStarted,
    EditAnimationCompleted,
    VerbStarted,
    VerbFinished,
}

/// What a queued event of a class does with a newer one of it, when the
/// subscription is not `verbose`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Coalescing {
    /// The newer event carries the whole state: it replaces the older.
    Newest,
    /// `touched` is unioned and `structural` ORed.
    Union,
    /// The `instances` of both are listed, the older first.
    Deltas,
    /// Each event is one start or end of one thing: both are kept.
    Never,
}

impl Class {
    /// Every class, in `describe` order (by name).
    pub(crate) const ALL: [Class; 11] = [
        Class::CameraChanged,
        Class::DocumentChanged,
        Class::DocumentReplaced,
        Class::EditAnimationCompleted,
        Class::EditAnimationStarted,
        Class::ModeChanged,
        Class::PresentationStarted,
        Class::PresentationStopped,
        Class::SelectionChanged,
        Class::VerbFinished,
        Class::VerbStarted,
    ];

    /// The wire name.
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Class::DocumentChanged => "document_changed",
            Class::DocumentReplaced => "document_replaced",
            Class::SelectionChanged => "selection_changed",
            Class::CameraChanged => "camera_changed",
            Class::ModeChanged => "mode_changed",
            Class::PresentationStarted => "presentation_started",
            Class::PresentationStopped => "presentation_stopped",
            Class::EditAnimationStarted => "edit_animation_started",
            Class::EditAnimationCompleted => "edit_animation_completed",
            Class::VerbStarted => "verb_started",
            Class::VerbFinished => "verb_finished",
        }
    }

    /// What `describe` says the class means.
    pub(crate) const fn doc(self) -> &'static str {
        match self {
            Class::DocumentChanged => {
                "A committed document change: data carries revision, document_revision, the source (action, console, ipc, input, edit, verb, undo or redo), touched (the elements changed, by their names in the committed map), structural (true when elements were inserted, removed or given another place: a section, span or link number in touched may then be out of date, so read the whole node again; its id stays good) and truncated (true when touched passed a limit and is null)."
            }
            Class::DocumentReplaced => {
                "An open or new replaced the document: data carries revision, document_revision, generation and the new path."
            }
            Class::SelectionChanged => "The selection changed: data carries revision, the selection, as query.selection reports it, and truncated (true when its elements passed a limit and are null).",
            Class::CameraChanged => "The camera moved or the surface resized: data carries revision and the camera, as query.camera reports it.",
            Class::ModeChanged => "The interaction mode changed: data carries revision, the mode, as query.mode reports it under interaction_mode, and truncated (true when its sources passed a limit and are null).",
            Class::PresentationStarted => {
                "Presentation instances began: data carries revision, presentation_epoch, instances (each {instance, presentation, nodes, play}) and truncated (true when instances passed a limit and is null)."
            }
            Class::PresentationStopped => {
                "Presentation instances have fully ended: the same data as presentation_started."
            }
            Class::EditAnimationStarted => {
                "An animated edit began: data carries revision, edit (its id), anchors (the node ids it runs at) and truncated (true when anchors passed a limit and is null)."
            }
            Class::EditAnimationCompleted => {
                "An animated edit was committed: the same data as edit_animation_started."
            }
            Class::VerbStarted => {
                "A map verb was run: data carries revision, run, verb, self (a node id or null), held and cancelled (false)."
            }
            Class::VerbFinished => {
                "A verb's run is over: the data of verb_started, with cancelled true when a held run was released with steps not yet run."
            }
        }
    }

    pub(crate) const fn coalescing(self) -> Coalescing {
        match self {
            Class::DocumentChanged => Coalescing::Union,
            Class::DocumentReplaced | Class::SelectionChanged | Class::CameraChanged | Class::ModeChanged => {
                Coalescing::Newest
            }
            Class::PresentationStarted | Class::PresentationStopped => Coalescing::Deltas,
            Class::EditAnimationStarted
            | Class::EditAnimationCompleted
            | Class::VerbStarted
            | Class::VerbFinished => Coalescing::Never,
        }
    }

    /// The class whose queued event a newer one of this class must not be
    /// moved across: a restart never reaches the client ahead of the stop
    /// it follows. No fold crosses a document swap either, which is the
    /// queue's to hold, by each event's generation.
    pub(crate) const fn barrier(self) -> Option<Class> {
        match self {
            Class::PresentationStarted => Some(Class::PresentationStopped),
            Class::PresentationStopped => Some(Class::PresentationStarted),
            _ => None,
        }
    }

    /// The class named `word`, if any.
    pub(crate) fn parse(word: &str) -> Option<Class> {
        Class::ALL.into_iter().find(|class| class.name() == word)
    }

    const fn bit(self) -> u16 {
        1 << self as u16
    }
}

/// A set of [`Class`]es.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Classes(u16);

impl Classes {
    pub(crate) fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub(crate) fn contains(self, class: Class) -> bool {
        self.0 & class.bit() != 0
    }

    pub(crate) fn insert(&mut self, class: Class) {
        self.0 |= class.bit();
    }

    pub(crate) fn remove(&mut self, other: Classes) {
        self.0 &= !other.0;
    }

    /// The members, in [`Class::ALL`] order.
    pub(crate) fn iter(self) -> impl Iterator<Item = Class> {
        Class::ALL.into_iter().filter(move |class| self.contains(*class))
    }
}

impl FromIterator<Class> for Classes {
    fn from_iter<I: IntoIterator<Item = Class>>(iter: I) -> Self {
        let mut set = Classes::default();
        for class in iter {
            set.insert(class);
        }
        set
    }
}

/// What the app looks like at an observation point: the parts every
/// event class reads, borrowed. Built by the app side from the state
/// it holds (the event loop's, or a handler context's), so a macro
/// step can be observed from inside the funnel that runs it.
pub(crate) struct Observed<'a> {
    /// `None` before a document exists.
    pub(crate) document: Option<&'a MindMapDocument>,
    /// What the view has drained from the document since the event loop
    /// last cleared it (`view::MapView::pending_feed`). What the document
    /// has not yet handed the view is read from the document itself.
    pub(crate) feed: &'a Feed,
    pub(crate) camera: &'a Camera2D,
    pub(crate) mode: &'a InteractionMode,
}

/// The counters, as a reply carries them (`format/ipc.md` §Reply).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub(crate) struct Revisions {
    /// This module's counter: advances when any event class had
    /// something to report.
    pub(crate) revision: u64,
    /// The document's counter (`MindMapDocument::revision`).
    pub(crate) document_revision: u64,
    /// The presentation layer's counter
    /// (`Document::presentation_epoch`).
    pub(crate) presentation_epoch: u64,
}

/// Who is driving the app at an observation. Decides the `source` a
/// `document_changed` reports when the change was an agent's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Driver {
    /// The app's own input handlers, whose changes carry their source.
    App,
    /// An IPC command.
    Ipc,
}

/// A camera, as the tracker compares it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct CameraKey {
    position: (f32, f32),
    zoom: f32,
    viewport: (u32, u32),
}

impl CameraKey {
    fn of(camera: &Camera2D) -> Self {
        CameraKey {
            position: (camera.position.x, camera.position.y),
            zoom: camera.zoom,
            viewport: camera.viewport_size,
        }
    }
}

/// What the last observation saw.
struct Seen {
    generation: u64,
    document_revision: u64,
    selection: Vec<NodeId>,
    camera: CameraKey,
    mode: InteractionMode,
    /// How far into each of the lifecycle logs the tracker has read:
    /// presentations, verbs, edits.
    logged: [usize; 3],
}

/// One event an observation produced, before it is queued.
pub(crate) struct Change {
    pub(crate) class: Class,
    /// The generation of the document it was observed on.
    pub(crate) generation: u64,
    pub(crate) data: Value,
    /// What `data` holds, as the queue counts it.
    held: Held,
}

impl Change {
    /// The event of `class` whose fields are `data`, its list left `null`
    /// there, and whose list is `list`.
    fn new(class: Class, generation: u64, mut data: Value, list: Option<Listing>) -> Self {
        let held = Listing::place(list, class, &mut data);
        Change {
            class,
            generation,
            data,
            held,
        }
    }
}

/// Remembers what the app looked like at the last observation and
/// reports what differs. Lives as long as the process: its
/// `revision` must not restart when a controller reconnects.
#[derive(Default)]
pub(crate) struct Tracker {
    seen: Option<Seen>,
    revision: u64,
}

impl Tracker {
    /// The counters as of the last observation. `document_revision`
    /// is read from `now` rather than remembered, so it is exact.
    pub(crate) fn revisions(&self, now: &Observed<'_>) -> Revisions {
        Revisions {
            revision: self.revision,
            document_revision: now.document.map_or(0, |doc| doc.revision().0),
            presentation_epoch: now.document.map_or(0, |doc| doc.doc().presentation_epoch()),
        }
    }

    /// Compare `now` with what was seen last. The first observation
    /// only records a baseline: whatever the app already looked like
    /// is not a change.
    ///
    /// Advances `revision` once if any class has something to report,
    /// and hands `out` the events for the classes in `wanted` that do,
    /// their payloads stamped with the new revision — one at a time, so
    /// that an observation never holds more of them than one. A class
    /// outside `wanted` still counts toward `revision` and is still marked
    /// seen: a later subscription reports changes from then on, not the
    /// history. The lifecycle logs' events keep the order their runtime
    /// logged them in, one event per run of one class.
    ///
    /// Cost: integer, selection, camera and mode comparisons; for a class
    /// that differs, what is remembered of it — a copy of the selection,
    /// into the buffer of the last, or of the mode; and for one that
    /// differs and is in `wanted`, its event and the records and notes not
    /// yet seen that it is built from. With nothing in `wanted` no record,
    /// note or element name is read, and no event built.
    pub(crate) fn observe(
        &mut self,
        now: &Observed<'_>,
        wanted: Classes,
        driver: Driver,
        out: &mut dyn FnMut(Change),
    ) -> Revisions {
        let generation = now.document.map_or(0, MindMapDocument::generation);
        let document_revision = now.document.map_or(0, |doc| doc.revision().0);
        let selection = now.document.map_or(&[][..], |doc| doc.selection.items());
        let camera = CameraKey::of(now.camera);

        let Some(seen) = self.seen.as_mut() else {
            self.seen = Some(Seen {
                generation,
                document_revision,
                selection: selection.to_vec(),
                camera,
                mode: now.mode.clone(),
                logged: payloads::logged(now),
            });
            return self.revisions(now);
        };

        let replaced = seen.generation != generation;
        // A new document numbers its own logs from the start.
        if replaced {
            seen.logged = [0; 3];
        }
        let document = !replaced && seen.document_revision != document_revision;
        let selected = replaced || seen.selection != selection;
        let moved = seen.camera != camera;
        let moded = seen.mode != *now.mode;
        let logged = payloads::logged(now);
        let lifecycles = logged.iter().zip(seen.logged).any(|(&all, seen)| all > seen);
        let any = replaced || document || selected || moved || moded || lifecycles;
        if !any {
            seen.logged = logged;
            return self.revisions(now);
        }
        self.revision += 1;
        let revision = self.revision;
        let mut push = |class: Class, mut data: Value, list: Option<Listing>| {
            data["revision"] = json!(revision);
            out(Change::new(class, generation, data, list));
        };

        if let (true, Some(doc), true) = (document, now.document, wanted.contains(Class::DocumentChanged)) {
            let changed = payloads::document(doc, now.feed, seen.document_revision);
            let source = match driver {
                Driver::Ipc => ChangeSource::Ipc.name(),
                Driver::App => changed
                    .source
                    .map_or(ChangeSource::Input.name(), ChangeSource::name),
            };
            push(
                Class::DocumentChanged,
                json!({
                    "document_revision": document_revision,
                    "source": source,
                    "touched": null,
                    "structural": changed.structural,
                }),
                Some(changed.touched),
            );
        }
        if replaced && wanted.contains(Class::DocumentReplaced) {
            push(
                Class::DocumentReplaced,
                json!({
                    "document_revision": document_revision,
                    "generation": generation,
                    "path": now.document.and_then(|doc| doc.file_path.as_deref()),
                }),
                None,
            );
        }
        if selected && wanted.contains(Class::SelectionChanged) {
            let mut list = Listing::new();
            let selection = now.document.map_or_else(
                || json!({ "count": 0, "elements": null }),
                |doc| {
                    doc.ipc_selection(|count, elements| {
                        list = Listing::of(count, elements);
                        Value::Null
                    })
                },
            );
            push(
                Class::SelectionChanged,
                json!({ "selection": selection }),
                Some(list),
            );
        }
        if moved && wanted.contains(Class::CameraChanged) {
            push(
                Class::CameraChanged,
                json!({ "camera": camera_json(now.camera) }),
                None,
            );
        }
        if moded && wanted.contains(Class::ModeChanged) {
            let mut list = None;
            let doc = now.document.map(MindMapDocument::doc);
            let mode = now.mode.ipc_json(doc, |count, sources| {
                list = Some(Listing::of(count, sources));
                Value::Null
            });
            push(Class::ModeChanged, json!({ "mode": mode }), list);
        }
        if let (true, Some(doc)) = (lifecycles, now.document) {
            payloads::lifecycles(doc, now.feed, seen.logged, wanted, &mut push);
        }
        seen.generation = generation;
        seen.document_revision = document_revision;
        if selected {
            seen.selection.clear();
            seen.selection.extend_from_slice(selection);
        }
        seen.camera = camera;
        if moded {
            seen.mode = now.mode.clone();
        }
        seen.logged = logged;
        self.revisions(now)
    }

    /// [`Self::observe`], its events gathered: how a test reads them.
    #[cfg(test)]
    pub(crate) fn changes(
        &mut self,
        now: &Observed<'_>,
        wanted: Classes,
        driver: Driver,
    ) -> (Revisions, Vec<Change>) {
        let mut changes = Vec::new();
        let revisions = self.observe(now, wanted, driver, &mut |change| changes.push(change));
        (revisions, changes)
    }
}

/// What a controller asked to hear.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Subscriptions {
    pub(crate) classes: Classes,
    /// Report every observation separately, macro steps included,
    /// instead of coalescing.
    pub(crate) verbose: bool,
}

/// An event waiting for the controller's queue to have room.
pub(crate) struct Queued {
    pub(crate) event: Event,
    pub(crate) tag: Tag,
}

/// What the queue knows of a waiting event beside its frame.
pub(crate) struct Tag {
    pub(super) class: Class,
    /// The generation of its document: events of two are never folded.
    pub(super) generation: u64,
    /// What it holds, as the queue's bounds count it.
    pub(super) held: Held,
    /// The names in its `touched`, once a fold has needed them.
    pub(super) names: Option<FxHashSet<String>>,
}

/// One IPC connection's state, owned by the transport and lent to each
/// command: the process-lifetime [`Tracker`], the controller's
/// subscriptions and the events not yet delivered — and the
/// controller's pending `clock.wait` (`super::wait`), which lives here
/// because it lives exactly as long as the controller does.
#[derive(Default)]
pub(crate) struct Session {
    tracker: Tracker,
    subscriptions: Subscriptions,
    queue: Queue,
    wait: Option<PendingWait>,
}

/// The events not yet delivered, oldest first, held to [`Bounds`].
#[derive(Default)]
struct Queue {
    pending: VecDeque<Queued>,
    /// The things `pending` names, all told.
    named: usize,
    /// The bytes `pending` takes, all told.
    bytes: usize,
    /// The bounds, where a harness narrows them to reach them.
    #[cfg(any(test, fuzzing))]
    narrowed: Option<Bounds>,
    /// What the queue has done, for a harness to ask after.
    #[cfg(any(test, fuzzing))]
    tally: Tally,
}

/// The most that waits in a [`Session`]'s queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Bounds {
    /// Events.
    pub(crate) events: usize,
    /// Things they name among them.
    pub(crate) names: usize,
    /// Bytes of their `data` as JSON among them.
    pub(crate) bytes: usize,
}

/// Counts of what a [`Session`]'s queue did with what waited in it.
#[cfg(any(test, fuzzing))]
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Tally {
    /// Events folded into one.
    pub(crate) folded: usize,
    /// Events whose list was left out because the event alone passed a
    /// bound.
    pub(crate) shortened: usize,
    /// Events dropped past the bound on the events.
    pub(crate) dropped: usize,
    /// Events dropped past the bound on the things named.
    pub(crate) dropped_by_names: usize,
    /// Events dropped past the bound on the bytes.
    pub(crate) dropped_by_bytes: usize,
}

#[cfg(any(test, fuzzing))]
impl Session {
    /// Hold the queue to `bounds`.
    pub(crate) fn narrow(&mut self, bounds: Bounds) {
        self.queue.narrowed = Some(bounds);
    }

    /// What waits in the queue, as it is counted.
    pub(crate) fn waiting(&self) -> Bounds {
        Bounds {
            events: self.queue.pending.len(),
            names: self.queue.named,
            bytes: self.queue.bytes,
        }
    }

    /// What waits in the queue, counted again from each event's `data`.
    pub(crate) fn recounted(&self) -> Bounds {
        let mut bounds = Bounds {
            events: 0,
            names: 0,
            bytes: 0,
        };
        for queued in &self.queue.pending {
            bounds.events += 1;
            bounds.names += payloads::names_in(queued.tag.class, queued.event.data());
            bounds.bytes += super::envelope::json_len(queued.event.data());
        }
        bounds
    }

    /// What the queue has done so far.
    pub(crate) fn tally(&self) -> Tally {
        self.queue.tally
    }
}

impl Session {
    /// A new controller: no subscriptions, nothing queued, no wait
    /// pending — a disconnect cancels the departed controller's. The
    /// tracker, and with it the revision, carries on.
    pub(crate) fn reset_controller(&mut self) {
        self.subscriptions = Subscriptions::default();
        self.queue.retain(|_| false);
        self.wait = None;
    }

    /// The controller's pending `clock.wait`.
    pub(crate) fn wait(&self) -> Option<&PendingWait> {
        self.wait.as_ref()
    }

    /// Hold `wait`'s reply back until it resolves. The caller has
    /// checked that none is pending: waits are exclusive.
    pub(crate) fn hold_wait(&mut self, wait: PendingWait) {
        self.wait = Some(wait);
    }

    /// The pending wait's reply, when it is due at `now` given `app`,
    /// which also ends the wait.
    pub(crate) fn resolve_wait(&mut self, now: web_time::Instant, app: Settling) -> Option<Reply> {
        let reply = self.wait.as_ref()?.resolve(now, app)?;
        self.wait = None;
        Some(reply)
    }

    pub(crate) fn subscriptions(&self) -> Subscriptions {
        self.subscriptions
    }

    /// Whether any class is subscribed. The event loop observes the
    /// app between commands only when this is true.
    pub(crate) fn is_subscribed(&self) -> bool {
        !self.subscriptions.classes.is_empty()
    }

    /// Add `classes`, and set the verbose level.
    pub(crate) fn subscribe(&mut self, classes: Classes, verbose: bool) {
        for class in classes.iter() {
            self.subscriptions.classes.insert(class);
        }
        self.subscriptions.verbose = verbose;
    }

    /// Drop `classes` (all of them when `None`), and any event of a
    /// dropped class still waiting.
    pub(crate) fn unsubscribe(&mut self, classes: Option<Classes>) {
        let dropped = classes.unwrap_or(self.subscriptions.classes);
        self.subscriptions.classes.remove(dropped);
        self.queue.retain(|class| !dropped.contains(class));
        if self.subscriptions.classes.is_empty() {
            self.subscriptions.verbose = false;
        }
    }

    /// Observe the app and queue what the subscribed classes report.
    /// Returns the counters, which a reply carries.
    pub(crate) fn observe(&mut self, now: &Observed<'_>, driver: Driver) -> Revisions {
        let Session {
            tracker,
            subscriptions,
            queue,
            ..
        } = self;
        tracker.observe(now, subscriptions.classes, driver, &mut |change| {
            queue.push(change, subscriptions.verbose);
        })
    }

    /// Take the first look at the app, when there has not been one:
    /// whatever it already looks like is the baseline, not a change.
    /// A no-op afterwards.
    pub(crate) fn baseline(&mut self, now: &Observed<'_>) {
        if self.tracker.seen.is_none() {
            self.observe(now, Driver::App);
        }
    }

    /// Observe between the steps of a macro, which only a `verbose`
    /// subscription asks for: an observation per step, none coalesced.
    pub(crate) fn observe_step(&mut self, now: &Observed<'_>) {
        if self.subscriptions.verbose {
            self.observe(now, Driver::Ipc);
        }
    }

    /// The oldest waiting event, for the transport to offer.
    pub(crate) fn pop_pending(&mut self) -> Option<Queued> {
        self.queue.take(0)
    }

    /// Put back an event the controller's queue had no room for, ahead
    /// of everything that waited behind it — unless an event of its class
    /// and document has queued meanwhile, short of its
    /// [`Class::barrier`], which it is then folded into as
    /// [`Class::coalescing`] says.
    pub(crate) fn requeue(&mut self, queued: Queued) {
        self.queue.put_back(queued, self.subscriptions.verbose);
    }
}

impl Queue {
    /// Queue `change`, folded into the newest waiting event of its class
    /// as [`Class::coalescing`] says, unless the subscription is
    /// `verbose`, that event is of another document or a
    /// [`Class::barrier`] was queued since.
    fn push(&mut self, change: Change, verbose: bool) {
        let Change {
            class,
            generation,
            data,
            held,
        } = change;
        let mut queued = Queued {
            tag: Tag {
                class,
                generation,
                held,
                names: None,
            },
            event: Event::change(class.name(), data),
        };
        if !verbose && class.coalescing() != Coalescing::Never {
            if let Some(at) = self.pending.iter().rposition(|older| older.tag.class == class) {
                let barred = self.pending[at].tag.generation != generation
                    || self
                        .pending
                        .iter()
                        .skip(at + 1)
                        .any(|since| Some(since.tag.class) == class.barrier());
                if let Some(older) = (!barred).then(|| self.take(at)).flatten() {
                    queued = self.fold(older, queued);
                }
            }
        }
        self.insert(self.pending.len(), queued);
    }

    /// Put `queued` back: see [`Session::requeue`].
    fn put_back(&mut self, queued: Queued, verbose: bool) {
        let class = queued.tag.class;
        let newer = (!verbose && class.coalescing() != Coalescing::Never)
            .then(|| {
                self.pending.iter().position(|waiting| {
                    Some(waiting.tag.class) == class.barrier() || waiting.tag.class == class
                })
            })
            .flatten()
            .filter(|&at| {
                let tag = &self.pending[at].tag;
                tag.class == class && tag.generation == queued.tag.generation
            });
        match newer.and_then(|at| self.take(at).map(|newer| (at, newer))) {
            Some((at, newer)) => {
                let folded = self.fold(queued, newer);
                self.insert(at, folded);
            }
            None => self.insert(0, queued),
        }
    }

    /// One event of the two ([`payloads::fold`]).
    fn fold(&mut self, older: Queued, newer: Queued) -> Queued {
        #[cfg(any(test, fuzzing))]
        {
            self.tally.folded += 1;
        }
        payloads::fold(older, newer)
    }

    /// Put `queued` in at `at`, then drop the oldest events past a bound.
    /// One that passes a bound by itself is kept with its list left out,
    /// as an event past a limit of its own is; one that still does is
    /// longer than any frame the transport sends
    /// ([`PENDING_BYTES`]), and is dropped rather than every other event.
    fn insert(&mut self, at: usize, mut queued: Queued) {
        let bounds = self.bounds();
        let alone = |held: Held| held.named > bounds.names || held.bytes() > bounds.bytes;
        let Tag {
            class, held, names, ..
        } = &mut queued.tag;
        if alone(*held) {
            payloads::leave_out(*class, queued.event.data_mut(), held);
            *names = None;
            #[cfg(any(test, fuzzing))]
            {
                self.tally.shortened += 1;
            }
        }
        if alone(queued.tag.held) {
            log::error!(
                "ipc: a `{}` event of {} bytes is dropped: it is over the queue's {}",
                queued.tag.class.name(),
                queued.tag.held.bytes(),
                bounds.bytes
            );
            #[cfg(any(test, fuzzing))]
            {
                self.tally.dropped_by_bytes += 1;
            }
            return;
        }
        self.named += queued.tag.held.named;
        self.bytes += queued.tag.held.bytes();
        self.pending.insert(at, queued);
        loop {
            let (events, names) = (self.pending.len() > bounds.events, self.named > bounds.names);
            if !events && !names && self.bytes <= bounds.bytes {
                return;
            }
            if self.take(0).is_none() {
                return;
            }
            #[cfg(any(test, fuzzing))]
            {
                let tally = &mut self.tally;
                match (events, names) {
                    (true, _) => tally.dropped += 1,
                    (_, true) => tally.dropped_by_names += 1,
                    _ => tally.dropped_by_bytes += 1,
                }
            }
        }
    }

    /// Take the waiting event at `at` out of the queue.
    fn take(&mut self, at: usize) -> Option<Queued> {
        let queued = self.pending.remove(at)?;
        self.named -= queued.tag.held.named;
        self.bytes -= queued.tag.held.bytes();
        Some(queued)
    }

    /// Drop the waiting events of the classes `keep` does not hold for.
    fn retain(&mut self, keep: impl Fn(Class) -> bool) {
        self.pending.retain(|queued| keep(queued.tag.class));
        let held = || self.pending.iter().map(|queued| queued.tag.held);
        let (named, bytes) = (held().map(|held| held.named).sum(), held().map(Held::bytes).sum());
        (self.named, self.bytes) = (named, bytes);
    }

    /// The most the queue holds.
    fn bounds(&self) -> Bounds {
        #[cfg(any(test, fuzzing))]
        if let Some(narrowed) = self.narrowed {
            return narrowed;
        }
        Bounds {
            events: PENDING_CAP,
            names: PENDING_NAMES,
            bytes: PENDING_BYTES,
        }
    }
}

#[cfg(test)]
pub(crate) mod fixture {
    //! An app for the event layer to look at, behind the
    //! `CommandTarget` seam: a real document, a real camera and a
    //! real interaction mode, with the funnels an event test drives
    //! (a console line, a macro's steps) reduced to the document
    //! change they stand for. A real `IpcCommandTarget` needs a GPU
    //! renderer, which only the GPU-backed tier of `TEST_CONVENTIONS`
    //! §T8 builds (`app/tests_gpu.rs` drives the real one).

    use serde_json::{json, Value};

    use super::Observed;
    use crate::application::app::InteractionMode;
    use crate::application::console::{ExecResult, LineOutcome};
    use crate::application::document::MindMapDocument;
    use crate::application::ipc::injected::{Overloaded, Pacing, Sample};
    use crate::application::ipc::space::Point;
    use crate::application::ipc::{CommandTarget, Injected, SceneView, Screenshot, ShellState};
    use crate::application::keybinds::Action;
    use crate::application::macros::MacroStep;
    use crate::application::view::Feed;
    use baumhard::gfx_structs::camera::Camera2D;

    pub(crate) struct EventsApp {
        pub(crate) doc: MindMapDocument,
        /// What was drained from `doc`, as the view keeps it for an
        /// observation (`view::MapView::pending_feed`).
        pub(crate) feed: Feed,
        pub(crate) camera: Camera2D,
        pub(crate) mode: InteractionMode,
        /// Whether the funnels reported a pixel change.
        pub(crate) changed: bool,
        pub(crate) clock: crate::application::clock::AppClock,
    }

    impl EventsApp {
        pub(crate) fn new() -> Self {
            EventsApp {
                doc: MindMapDocument::new_blank(None, 50),
                feed: Feed::default(),
                camera: Camera2D::new(800, 600),
                mode: InteractionMode::Default,
                changed: false,
                clock: crate::application::clock::AppClock::default(),
            }
        }
    }

    impl EventsApp {
        /// One committed change, its records drained as the view drains
        /// them.
        pub(crate) fn change(&mut self) {
            self.doc.create_root_for_test();
            self.feed.changes.extend(self.doc.take_changes());
        }
    }

    impl CommandTarget for EventsApp {
        fn dispatch_action(&mut self, _: Action, _: Option<Point>) -> crate::application::ipc::ActionOutcome {
            panic!("an event test must not dispatch an Action");
        }
        /// Every console line stands for one committed document
        /// change, whatever it says.
        fn run_console_line(&mut self, _: &str) -> Option<LineOutcome> {
            self.change();
            self.changed = true;
            Some(LineOutcome::Ran(ExecResult::Ok(String::new())))
        }
        fn has_macro(&self, _: &str) -> bool {
            false
        }
        fn run_macro(&mut self, _: &str, _: &mut dyn FnMut(Observed<'_>)) -> bool {
            panic!("an event test must not run a registered macro");
        }
        /// One document change per step, observed after each, as the
        /// real step loop does.
        fn run_verb(&mut self, _: &str, _: Option<u32>) -> Result<(), String> {
            panic!("an event test runs no verb");
        }
        fn run_macro_steps(&mut self, steps: &[MacroStep], after_step: &mut dyn FnMut(Observed<'_>)) -> bool {
            for _ in steps {
                self.change();
                after_step(Observed {
                    document: Some(&self.doc),
                    feed: &self.feed,
                    camera: &self.camera,
                    mode: &self.mode,
                });
            }
            self.changed = true;
            !steps.is_empty()
        }
        fn observed(&self) -> Option<Observed<'_>> {
            Some(Observed {
                document: Some(&self.doc),
                feed: &self.feed,
                camera: &self.camera,
                mode: &self.mode,
            })
        }
        fn changed_view(&self) -> bool {
            self.changed
        }
        fn document(&self) -> Option<&MindMapDocument> {
            Some(&self.doc)
        }
        fn shell_state(&self, which: ShellState) -> Value {
            json!({ "shell_state": format!("{which:?}") })
        }
        fn scene(&self) -> Option<SceneView<'_>> {
            panic!("an event test must not read the scene");
        }
        fn hit_test(&mut self, _: Point) -> Option<Value> {
            panic!("an event test must not hit-test the scene");
        }
        fn surface_point(&self, _: Point) -> (f64, f64) {
            panic!("an event test must not place a pointer");
        }
        fn inject(&mut self, _: Vec<Sample>, _: Pacing) -> Result<Injected, Overloaded> {
            panic!("an event test must not inject input");
        }
        fn injected_pending(&self) -> usize {
            panic!("an event test must not read the injected-input queue");
        }
        fn capture(
            &mut self,
            _: &crate::application::capture::plan::CaptureRequest,
            _: crate::application::capture::Destination,
            _: bool,
        ) -> Option<Result<Screenshot, crate::application::capture::CaptureError>> {
            panic!("an event test must not take a screenshot");
        }
        fn record_start(
            &mut self,
            _: &crate::application::capture::plan::CaptureRequest,
            _: u32,
            _: u32,
            _: crate::application::capture::record::RecordDestination,
        ) -> Option<
            Result<crate::application::capture::record::Started, crate::application::capture::CaptureError>,
        > {
            panic!("an event test must not start a recording");
        }
        fn record_stop(
            &mut self,
        ) -> Result<crate::application::capture::record::Summary, crate::application::capture::CaptureError>
        {
            panic!("an event test must not stop a recording");
        }
        fn clock(&self) -> &crate::application::clock::AppClock {
            &self.clock
        }
        fn set_clock_mode(
            &mut self,
            _: crate::application::clock::ClockMode,
        ) -> Result<bool, crate::application::clock::ClockRefusal> {
            panic!("an event test must not switch the clock");
        }
        fn step_clock(
            &mut self,
            _: crate::application::clock::StepRequest,
        ) -> Result<crate::application::clock::Stepped, crate::application::clock::ClockRefusal> {
            panic!("an event test must not step the clock");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use baumhard::document::writer::{ChangeSource, EditRequest};

    /// A world to observe: a document, the change records drained from
    /// it, a camera and a mode, that a test edits between observations.
    struct World {
        doc: MindMapDocument,
        feed: Feed,
        camera: Camera2D,
        mode: InteractionMode,
    }

    impl World {
        fn new() -> Self {
            World {
                doc: MindMapDocument::new_blank(None, 50),
                feed: Feed::default(),
                camera: Camera2D::new(800, 600),
                mode: InteractionMode::Default,
            }
        }

        /// One committed change, made by `source`, its records drained
        /// as the view drains them.
        fn change(&mut self, source: ChangeSource) {
            let steps = baumhard::document::mutation::compose::create_root(self.doc.doc(), glam::Vec2::ZERO)
                .expect("composes");
            self.doc
                .apply(
                    EditRequest {
                        steps,
                        label: "test".into(),
                    },
                    source,
                )
                .expect("applies");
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
    }

    const ALL: fn() -> Classes = || Class::ALL.into_iter().collect();

    fn names(changes: &[Change]) -> Vec<&'static str> {
        changes.iter().map(|change| change.class.name()).collect()
    }

    fn find(changes: &[Change], class: Class) -> &Value {
        &changes
            .iter()
            .find(|change| change.class == class)
            .unwrap_or_else(|| panic!("no {} among {:?}", class.name(), names(changes)))
            .data
    }

    /// A tracker already past its baseline, so the next observation
    /// can report.
    fn baselined(world: &World) -> Tracker {
        let mut tracker = Tracker::default();
        let (_, changes) = tracker.changes(&world.now(), ALL(), Driver::App);
        assert!(changes.is_empty(), "the first look is the baseline, not a change");
        tracker
    }

    #[test]
    fn test_class_names_are_unique_snake_case_and_round_trip() {
        let mut seen = std::collections::HashSet::new();
        for class in Class::ALL {
            assert!(seen.insert(class.name()), "{} twice", class.name());
            assert!(class.name().chars().all(|c| c.is_ascii_lowercase() || c == '_'));
            assert!(!class.doc().trim().is_empty());
            assert_eq!(Class::parse(class.name()), Some(class));
        }
        assert_eq!(
            Class::parse("hello"),
            None,
            "transport classes are not subscribable"
        );
        let by_name: Vec<&str> = Class::ALL.iter().map(|c| c.name()).collect();
        let mut sorted = by_name.clone();
        sorted.sort_unstable();
        assert_eq!(by_name, sorted, "ALL is in describe (name) order");
    }

    #[test]
    fn test_classes_is_a_set_over_the_classes() {
        let mut set = Classes::default();
        assert!(set.is_empty());
        set.insert(Class::CameraChanged);
        set.insert(Class::ModeChanged);
        set.insert(Class::CameraChanged);
        assert_eq!(
            set.iter().collect::<Vec<_>>(),
            [Class::CameraChanged, Class::ModeChanged]
        );
        set.remove([Class::CameraChanged].into_iter().collect());
        assert!(!set.contains(Class::CameraChanged) && set.contains(Class::ModeChanged));
    }

    #[test]
    fn test_the_first_observation_is_a_baseline_and_a_quiet_one_changes_nothing() {
        let world = World::new();
        let mut tracker = Tracker::default();
        let (first, changes) = tracker.changes(&world.now(), ALL(), Driver::App);
        assert!(changes.is_empty());
        assert_eq!(
            first,
            Revisions {
                revision: 0,
                document_revision: 0,
                presentation_epoch: 0
            }
        );
        let (second, changes) = tracker.changes(&world.now(), ALL(), Driver::App);
        assert!(changes.is_empty());
        assert_eq!(second, first, "looking again advances nothing");
    }

    #[test]
    fn test_a_document_change_reports_both_counters_and_the_source() {
        let mut world = World::new();
        let mut tracker = baselined(&world);
        world.change(ChangeSource::Console);
        let (revisions, changes) = tracker.changes(&world.now(), ALL(), Driver::App);
        assert_eq!(names(&changes), ["document_changed"]);
        assert_eq!(
            find(&changes, Class::DocumentChanged),
            &json!({
                "revision": 1,
                "document_revision": 1,
                "source": "console",
                "structural": true,
                "truncated": false,
                "touched": [{ "node": 1 }, { "node": 1, "section": 0 }],
            })
        );
        assert_eq!(
            revisions,
            Revisions {
                revision: 1,
                document_revision: 1,
                presentation_epoch: 0
            }
        );
    }

    /// A presentation playing on the map raises no event by itself, and
    /// a change made under it is reported as the change's own: the
    /// record the layer adds after it, for what it now shows, is never
    /// the source.
    ///
    /// Control, seen red: with the source read off the newest record,
    /// whoever made it, the change below is reported as
    /// `"presentation"`.
    #[test]
    fn test_a_change_under_a_presentation_is_the_changes_own() {
        use baumhard::document::element::DocKind;
        use baumhard::document::mutation::ops::{DocMutation, NodeOp};
        use baumhard::document::presentation::parse_presentations;

        let mut world = World::new();
        world.change(ChangeSource::Action);
        let node = crate::application::document::selection::every_node(world.doc.doc())
            .next()
            .expect("the change made a node");
        let mut tracker = baselined(&world);
        let dim = parse_presentations(
            r#"{"presentations":[{"id":"dim","name":"Dim","play":"hold","target":"node",
            "mutations":[{"node":{"set_opacity":0.5}}]}]}"#,
        )
        .expect("reads")
        .remove(0);
        world.doc.start_presentation(&dim, &[node], 0.0).expect("starts");
        world.feed.changes = world.doc.take_changes();
        assert_eq!(
            world.feed.changes.last().map(|record| record.source),
            Some(ChangeSource::Presentation),
            "precondition: the start is on the feed, for the view"
        );
        let (revisions, changes) = tracker.changes(&world.now(), ALL(), Driver::App);
        assert_eq!(names(&changes), ["presentation_started"]);
        assert_eq!(
            revisions,
            Revisions {
                revision: 1,
                document_revision: 1,
                presentation_epoch: world.doc.doc().presentation_epoch()
            },
            "a presentation commits nothing"
        );

        // The node moves under the presentation: the layer records what
        // it shows there now, after the change's own record.
        let steps = baumhard::document::mutation::compose::set(
            world.doc.doc(),
            DocKind::Node,
            vec![DocMutation::Node(NodeOp::Nudge(glam::Vec2::new(10.0, 0.0)))],
            &[node],
        )
        .expect("composes");
        world
            .doc
            .apply(
                EditRequest {
                    steps,
                    label: "nudge".into(),
                },
                ChangeSource::Console,
            )
            .expect("applies");
        world.feed.changes = world.doc.take_changes();
        let sources: Vec<ChangeSource> = world.feed.changes.iter().map(|record| record.source).collect();
        assert_eq!(
            sources,
            [ChangeSource::Console, ChangeSource::Presentation],
            "precondition: the layer's record is the newest"
        );
        let (_, changes) = tracker.changes(&world.now(), ALL(), Driver::App);
        assert_eq!(names(&changes), ["document_changed"]);
        assert_eq!(
            find(&changes, Class::DocumentChanged),
            &json!({
                "revision": 2,
                "document_revision": 2,
                "source": "console",
                "structural": false,
                "truncated": false,
                "touched": [{ "node": 1 }],
            })
        );
    }

    #[test]
    fn test_an_agents_command_is_the_source_whatever_funnel_it_went_through() {
        let mut world = World::new();
        let mut tracker = baselined(&world);
        world.change(ChangeSource::Console);
        let (_, changes) = tracker.changes(&world.now(), ALL(), Driver::Ipc);
        assert_eq!(find(&changes, Class::DocumentChanged)["source"], json!("ipc"));
    }

    #[test]
    fn test_a_class_nobody_asked_for_still_moves_the_revision_but_reports_nothing() {
        let mut world = World::new();
        let mut tracker = baselined(&world);
        world.change(ChangeSource::Action);
        let (revisions, changes) = tracker.changes(&world.now(), Classes::default(), Driver::App);
        assert!(changes.is_empty());
        assert_eq!(
            revisions.revision, 1,
            "the counter does not depend on who is listening"
        );
        let (_, again) = tracker.changes(&world.now(), ALL(), Driver::App);
        assert!(
            again.is_empty(),
            "subscribing later reports from then on, not the history"
        );
    }

    #[test]
    fn test_two_changes_between_observations_advance_the_revision_once() {
        let mut world = World::new();
        let mut tracker = baselined(&world);
        world.change(ChangeSource::Action);
        world.change(ChangeSource::Action);
        world.camera.zoom = 2.0;
        let (revisions, changes) = tracker.changes(&world.now(), ALL(), Driver::App);
        assert_eq!(names(&changes), ["document_changed", "camera_changed"]);
        assert_eq!(
            revisions,
            Revisions {
                revision: 1,
                document_revision: 2,
                presentation_epoch: 0
            }
        );
        assert_eq!(find(&changes, Class::DocumentChanged)["revision"], json!(1));
    }

    #[test]
    fn test_a_view_change_moves_the_revision_and_leaves_the_document_revision() {
        let mut world = World::new();
        world.change(ChangeSource::Action);
        let mut tracker = baselined(&world);
        let node = crate::application::document::selection::every_node(world.doc.doc())
            .next()
            .expect("the node just made");
        world.doc.selection.select_only(node);
        let (revisions, changes) = tracker.changes(&world.now(), ALL(), Driver::App);
        assert_eq!(names(&changes), ["selection_changed"]);
        let ident = crate::application::view::inspect::ident_of(world.doc.doc(), node)
            .expect("a node")
            .0;
        assert_eq!(
            find(&changes, Class::SelectionChanged)["selection"],
            json!({ "count": 1, "elements": [{ "node": ident }] })
        );
        assert_eq!(
            revisions,
            Revisions {
                revision: 1,
                document_revision: 1,
                presentation_epoch: 0
            }
        );
    }

    #[test]
    fn test_a_camera_change_carries_its_projection() {
        let mut world = World::new();
        let mut tracker = baselined(&world);
        world.camera.zoom = 2.0;
        world.camera.position = glam::Vec2::new(5.0, -7.0);
        let (_, changes) = tracker.changes(&world.now(), ALL(), Driver::App);
        assert_eq!(names(&changes), ["camera_changed"]);
        assert_eq!(
            find(&changes, Class::CameraChanged)["camera"],
            camera_json(&world.camera)
        );
    }

    #[test]
    fn test_a_surface_resize_is_a_camera_change() {
        let mut world = World::new();
        let mut tracker = baselined(&world);
        world.camera.viewport_size = (1024, 768);
        let (_, changes) = tracker.changes(&world.now(), ALL(), Driver::App);
        assert_eq!(names(&changes), ["camera_changed"]);
    }

    #[test]
    fn test_a_replaced_document_reports_its_path_and_generation() {
        let mut world = World::new();
        world.change(ChangeSource::Action);
        world.change(ChangeSource::Action);
        let mut tracker = baselined(&world);
        let next = MindMapDocument::new_blank(Some("maps/next.mandala.json".into()), 50);
        let generation = next.generation();
        assert_ne!(generation, world.doc.generation());
        world.doc = next;
        world.feed.changes.clear();
        let (revisions, changes) = tracker.changes(&world.now(), ALL(), Driver::App);
        assert_eq!(
            names(&changes),
            ["document_replaced", "selection_changed"],
            "a replaced document is not a change of the one before it"
        );
        assert_eq!(
            find(&changes, Class::DocumentReplaced),
            &json!({
                "revision": 1,
                "document_revision": 0,
                "generation": generation,
                "path": "maps/next.mandala.json",
            })
        );
        assert_eq!(
            revisions.document_revision, 0,
            "the new document counts its own changes"
        );
        assert_eq!(revisions.revision, 1, "the stream's counter carries on");
    }

    #[test]
    fn test_a_session_starts_silent_and_subscribing_is_per_class() {
        let mut session = Session::default();
        assert!(!session.is_subscribed());
        session.subscribe([Class::DocumentChanged].into_iter().collect(), false);
        session.subscribe([Class::CameraChanged].into_iter().collect(), true);
        let subscribed = session.subscriptions();
        assert_eq!(
            subscribed.classes.iter().collect::<Vec<_>>(),
            [Class::CameraChanged, Class::DocumentChanged]
        );
        assert!(subscribed.verbose);
        session.unsubscribe(Some([Class::CameraChanged].into_iter().collect()));
        assert_eq!(
            session.subscriptions().classes.iter().collect::<Vec<_>>(),
            [Class::DocumentChanged]
        );
        session.unsubscribe(None);
        assert!(!session.is_subscribed());
        assert!(
            !session.subscriptions().verbose,
            "verbose goes with the last subscription"
        );
    }

    fn drain(session: &mut Session) -> Vec<(&'static str, Value)> {
        let mut out = Vec::new();
        while let Some(queued) = session.pop_pending() {
            out.push((
                queued.tag.class.name(),
                serde_json::to_value(&queued.event).expect("serializes")["data"].clone(),
            ));
        }
        out
    }

    #[test]
    fn test_unflushed_events_coalesce_to_the_newest_per_class() {
        let mut world = World::new();
        let mut session = Session::default();
        session.subscribe(ALL(), false);
        session.baseline(&world.now());
        for _ in 0..3 {
            world.change(ChangeSource::Action);
            session.observe(&world.now(), Driver::App);
        }
        world.camera.zoom = 3.0;
        session.observe(&world.now(), Driver::App);
        let events = drain(&mut session);
        let order: Vec<&str> = events.iter().map(|(name, _)| *name).collect();
        assert_eq!(order, ["document_changed", "camera_changed"]);
        assert_eq!(
            events[0].1["document_revision"],
            json!(3),
            "the final state, once"
        );
    }

    #[test]
    fn test_a_verbose_session_keeps_every_observation() {
        let mut world = World::new();
        let mut session = Session::default();
        session.subscribe([Class::DocumentChanged].into_iter().collect(), true);
        session.baseline(&world.now());
        for _ in 0..3 {
            world.change(ChangeSource::Action);
            session.observe_step(&world.now());
        }
        let revisions: Vec<Value> = drain(&mut session)
            .into_iter()
            .map(|(_, data)| data["document_revision"].clone())
            .collect();
        assert_eq!(revisions, [json!(1), json!(2), json!(3)]);
    }

    #[test]
    fn test_a_quiet_session_does_not_observe_between_steps() {
        let mut world = World::new();
        let mut session = Session::default();
        session.subscribe([Class::DocumentChanged].into_iter().collect(), false);
        session.baseline(&world.now());
        world.change(ChangeSource::Action);
        session.observe_step(&world.now());
        assert!(drain(&mut session).is_empty());
    }

    #[test]
    fn test_unsubscribing_drops_the_events_still_waiting() {
        let mut world = World::new();
        let mut session = Session::default();
        session.subscribe(ALL(), false);
        session.baseline(&world.now());
        world.change(ChangeSource::Action);
        world.camera.zoom = 3.0;
        session.observe(&world.now(), Driver::App);
        session.unsubscribe(Some([Class::CameraChanged].into_iter().collect()));
        let order: Vec<&str> = drain(&mut session).iter().map(|(name, _)| *name).collect();
        assert_eq!(order, ["document_changed"]);
    }

    #[test]
    fn test_a_requeued_event_goes_out_first_and_a_newer_one_replaces_it() {
        let mut world = World::new();
        let mut session = Session::default();
        session.subscribe(ALL(), false);
        session.baseline(&world.now());
        world.change(ChangeSource::Action);
        session.observe(&world.now(), Driver::App);
        let held = session.pop_pending().expect("queued");
        world.camera.zoom = 3.0;
        session.observe(&world.now(), Driver::App);
        session.requeue(held);
        let order: Vec<&str> = drain(&mut session).iter().map(|(name, _)| *name).collect();
        assert_eq!(order, ["document_changed", "camera_changed"]);

        world.change(ChangeSource::Action);
        session.observe(&world.now(), Driver::App);
        let held = session.pop_pending().expect("queued");
        world.change(ChangeSource::Action);
        session.observe(&world.now(), Driver::App);
        session.requeue(held);
        let events = drain(&mut session);
        assert_eq!(
            events.len(),
            1,
            "the newer document_changed replaced the held one"
        );
        assert_eq!(events[0].1["document_revision"], json!(3));
    }

    #[test]
    fn test_a_new_controller_starts_clean_but_the_revision_carries_on() {
        let mut world = World::new();
        let mut session = Session::default();
        session.subscribe(ALL(), true);
        session.baseline(&world.now());
        world.change(ChangeSource::Action);
        let before = session.observe(&world.now(), Driver::App);
        session.reset_controller();
        assert!(!session.is_subscribed());
        assert!(drain(&mut session).is_empty());
        world.change(ChangeSource::Action);
        let after = session.observe(&world.now(), Driver::App);
        assert_eq!(
            after.revision,
            before.revision + 1,
            "the counter is the process's"
        );
    }

    #[test]
    fn test_a_verbose_queue_is_bounded() {
        let mut world = World::new();
        let mut session = Session::default();
        session.subscribe([Class::DocumentChanged].into_iter().collect(), true);
        session.baseline(&world.now());
        for _ in 0..PENDING_CAP + 10 {
            world.change(ChangeSource::Action);
            session.observe_step(&world.now());
        }
        let events = drain(&mut session);
        assert_eq!(events.len(), PENDING_CAP);
        assert_eq!(
            events.last().expect("events").1["document_revision"],
            json!(PENDING_CAP + 10),
            "the oldest were dropped, not the newest"
        );
    }

    /// A `document_changed` as observed on the first document, naming
    /// the nodes `ids`.
    fn changed(ids: std::ops::Range<u32>) -> Change {
        let touched = Listing::of(ids.len(), ids.map(|id| json!({ "node": id })));
        let data = json!({ "touched": null, "structural": false });
        Change::new(Class::DocumentChanged, 0, data, Some(touched))
    }

    /// A `presentation_started` of the instances of the nodes `ids`.
    fn started(ids: std::ops::Range<u32>) -> Change {
        let entries = ids.clone().map(|id| json!({ "instance": id, "nodes": [id] }));
        let data = json!({ "instances": null });
        Change::new(
            Class::PresentationStarted,
            0,
            data,
            Some(Listing::of(ids.len(), entries)),
        )
    }

    /// Queue `change` as an observation does.
    fn queue(session: &mut Session, change: Change) {
        session.queue.push(change, session.subscriptions.verbose);
    }

    fn payloads_of(session: &mut Session) -> Vec<Value> {
        drain(session).into_iter().map(|(_, data)| data).collect()
    }

    /// A fold that passes the most one event names leaves the list out,
    /// and so does every fold into it, or of it, after.
    #[test]
    fn test_a_fold_past_the_limit_is_truncated_and_stays_so() {
        for (build, key) in [
            (changed as fn(std::ops::Range<u32>) -> Change, "touched"),
            (started, "instances"),
        ] {
            let mut session = Session::default();
            queue(&mut session, build(0..3_000));
            queue(&mut session, build(3_000..4_096));
            let held = session.pop_pending().expect("one");
            assert_eq!(held.tag.held.named, 4_096, "{key}");
            assert_eq!(
                serde_json::to_value(&held.event).expect("serializes")["data"]["truncated"],
                json!(false)
            );
            session.requeue(held);
            queue(&mut session, build(4_096..4_097));
            queue(&mut session, build(0..1));
            let data = payloads_of(&mut session);
            assert_eq!(data.len(), 1);
            assert_eq!(data[0][key], Value::Null, "{key}");
            assert_eq!(data[0]["truncated"], json!(true), "{key}");

            // Held back and then joined to a newer one, it is truncated
            // still.
            queue(&mut session, build(0..4_097));
            let held = session.pop_pending().expect("one");
            queue(&mut session, build(0..1));
            session.requeue(held);
            let data = payloads_of(&mut session);
            assert_eq!(data.len(), 1);
            assert_eq!(data[0][key], Value::Null, "{key}");
        }
    }

    /// A fold adds the newer event's names to the set the older keeps: a
    /// name both have is listed once.
    #[test]
    fn test_a_fold_keeps_the_names_of_the_waiting_event() {
        let mut session = Session::default();
        queue(&mut session, changed(0..3));
        queue(&mut session, changed(2..4));
        queue(&mut session, changed(0..5));
        let held = session.pop_pending().expect("one");
        assert_eq!(held.tag.names.as_ref().map(|names| names.len()), Some(5));
        assert_eq!(held.tag.held.named, 5);
        let data = serde_json::to_value(&held.event).expect("serializes")["data"].clone();
        assert_eq!(data["touched"].as_array().map(Vec::len), Some(5));
    }

    /// The waiting events name [`PENDING_NAMES`] things at most among
    /// them: past it the oldest is dropped.
    #[test]
    fn test_the_queue_is_bounded_by_the_names_in_it() {
        let mut session = Session::default();
        session.subscribe(ALL(), true);
        for event in 0..16 {
            queue(&mut session, changed(event * 4_096..(event + 1) * 4_096));
        }
        assert_eq!(session.queue.pending.len(), 16, "16 x 4096 is the bound");
        queue(&mut session, changed(0..1));
        let data = payloads_of(&mut session);
        assert_eq!(data.len(), 16);
        assert_eq!(data[0]["touched"][0], json!({ "node": 4_096 }), "the oldest went");
        assert_eq!((session.queue.named, session.queue.bytes), (0, 0));
    }

    /// A `presentation_started` of one instance whose presentation's id is
    /// `id` bytes long.
    fn long(id: usize) -> Change {
        let instance = json!({ "presentation": "p".repeat(id) });
        let data = json!({ "instances": null, "presentation_epoch": 7 });
        let list = Listing::of(1, std::iter::once(instance));
        Change::new(Class::PresentationStarted, 0, data, Some(list))
    }

    /// A list takes [`payloads::EVENT_BYTES`] of JSON to the byte, folded
    /// as well as built: at the bound it is sent, one byte past it it is
    /// left out, and the other fields stay.
    #[test]
    fn test_a_list_is_bounded_to_the_byte() {
        let around = r#"[{"presentation":""}]"#.len();
        for (over, truncated) in [(0, false), (1, true)] {
            let mut session = Session::default();
            session.subscribe(ALL(), false);
            queue(&mut session, long(payloads::EVENT_BYTES - around + over));
            // The comma between two entries is counted.
            let half = (payloads::EVENT_BYTES - 1) / 2 - around + 1;
            let rest = payloads::EVENT_BYTES - 1 - (half + around - 1) - (around - 1);
            let mut folded = Session::default();
            folded.subscribe(ALL(), false);
            queue(&mut folded, long(half));
            queue(&mut folded, long(rest + over));
            for (session, entries) in [(&mut session, 1), (&mut folded, 2)] {
                assert_eq!(session.waiting(), session.recounted());
                let [data] = <[Value; 1]>::try_from(payloads_of(session)).expect("one event");
                assert_eq!(data["truncated"], json!(truncated), "{entries} {over}");
                assert_eq!(data["presentation_epoch"], json!(7));
                assert_eq!(
                    data["instances"].as_array().map(Vec::len),
                    (!truncated).then_some(entries)
                );
                if !truncated {
                    assert_eq!(data["instances"].to_string().len(), payloads::EVENT_BYTES);
                }
            }
        }
    }

    /// The queue's count of its names and bytes is the count of what is in
    /// it, through a fold, an event put back, a drop and an unsubscribe.
    ///
    /// Control, seen red: with the bytes of a folded event taken as the
    /// newer one's.
    #[test]
    fn test_the_queue_counts_what_is_in_it() {
        let mut session = Session::default();
        session.subscribe(ALL(), false);
        let counted = |session: &Session| {
            assert_eq!(session.waiting(), session.recounted());
            session.waiting()
        };
        queue(&mut session, changed(0..3));
        queue(&mut session, started(0..2));
        queue(&mut session, changed(2..9));
        let folded = counted(&session);
        assert_eq!((folded.events, folded.names), (2, 11));
        let oldest = session.pop_pending().expect("one");
        assert_eq!(counted(&session).events, 1);
        queue(&mut session, started(5..6));
        session.requeue(oldest);
        assert_eq!(counted(&session).names, 12);
        session.narrow(Bounds {
            bytes: counted(&session).bytes,
            events: 8,
            names: 64,
        });
        queue(&mut session, started(6..7));
        let dropped = counted(&session);
        assert!(session.tally().dropped_by_bytes > 0, "{dropped:?}");
        session.unsubscribe(Some(ALL()));
        assert_eq!(counted(&session).bytes, 0);
    }

    /// An event that alone passes a bound of the queue is kept, its list
    /// left out, and takes no other event with it.
    ///
    /// Control, seen red: without that, the queue drops what waited, and
    /// the event itself.
    #[test]
    fn test_an_event_over_the_queues_bound_is_shortened_not_dropped() {
        let mut session = Session::default();
        session.subscribe(ALL(), true);
        session.narrow(Bounds {
            events: 8,
            names: 8,
            bytes: 1_000,
        });
        queue(&mut session, changed(0..1));
        queue(&mut session, long(2_000));
        queue(&mut session, changed(0..9));
        assert_eq!(session.waiting(), session.recounted());
        let data = payloads_of(&mut session);
        let truncated: Vec<&Value> = data.iter().map(|data| &data["truncated"]).collect();
        assert_eq!(truncated, [&json!(false), &json!(true), &json!(true)]);
        assert_eq!(data[1]["presentation_epoch"], json!(7));
        assert_eq!(session.tally().shortened, 2);
    }
}
