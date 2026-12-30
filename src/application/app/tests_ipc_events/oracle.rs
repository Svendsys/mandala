// SPDX-License-Identifier: MPL-2.0

//! `document_changed` against an oracle that reads no record and no
//! journal: random histories of applies, transactions of several parts,
//! undos, redos and presentations, with the committed map copied and its
//! elements named by counting after every step. What each event lists is
//! held to what the copies say changed.

use std::collections::BTreeSet;

use baumhard::document::element::DocElement;
use baumhard::document::ids::Document;
use baumhard::document::writer::feed::{ElementAddress, ADDRESS_STEPS};
use rustc_hash::FxHashMap;

use super::*;

/// Two nodes with sections on channels of their own, one with two on one,
/// links among them, a child node, and presentations that move sections
/// to other channels.
const ORACLE: &str = r##"{"format":1,"name":"oracle",
"presentations":[
 {"id":"turn","name":"T","play":"while","target":"sections","filter":{"fields":[[{"channel":0},{"Equals":false}]]},"mutations":[{"section":{"set_channel":9}}],"animate":{"ms":50},"return":{"ms":50}},
 {"id":"back","name":"B","play":"hold","target":"sections","mutations":[{"section":{"set_channel":4}}]}
],
"nodes":[
 {"id":1,"position":[0,0],"sections":[
  {"channel":0,"spans":[{"text":"a"}]},
  {"channel":1,"spans":[{"text":"b"},{"text":"c","weight":"bold"}]},
  {"channel":2,"spans":[{"text":"d"}]}],
  "links":[{"to":2},{"to":5}]},
 {"id":2,"position":[300,0],"sections":[{"channel":0,"spans":[{"text":"x"}]},{"channel":0,"spans":[{"text":"y"}]}],"links":[{"to":1}]},
 {"id":3,"parent":2,"position":[600,0],"sections":[{"channel":3,"spans":[{"text":"x"}]}],"links":[{"to":1},{"to":2}]},
 {"id":5,"position":[900,0],"sections":[{"spans":[{"text":"five"}]}]}
]}"##;

/// The committed map: each element's name, counted from the root, its
/// value and its parent.
type Committed = FxHashMap<NodeId, (String, DocElement, Option<NodeId>)>;

/// The map `doc` holds with nothing playing on it and nothing open.
fn committed(doc: &Document) -> Committed {
    let doc = &*doc.without_presentations();
    let mut out = Committed::default();
    let mut pending = vec![(doc.root(), None, Vec::<(DocKind, u32)>::new())];
    while let Some((id, node, path)) = pending.pop() {
        let mut counts: FxHashMap<DocKind, u32> = FxHashMap::default();
        for child in doc.children(id) {
            let element = doc.get(child).expect("a child");
            let count = counts.entry(element.kind()).or_default();
            let (node, path) = match (element, node) {
                (DocElement::Node(data), _) => (Some(data.ident), Vec::new()),
                (_, None) => (None, Vec::new()),
                (_, Some(_)) => (node, [path.as_slice(), &[(element.kind(), *count)]].concat()),
            };
            *count += 1;
            pending.push((child, node, path));
        }
        let mut steps = [None; ADDRESS_STEPS];
        for (slot, step) in steps.iter_mut().zip(path) {
            *slot = Some(step);
        }
        let element = doc.get(id).expect("an element");
        let address = ElementAddress {
            node,
            kind: element.kind(),
            path: steps,
            palette: None,
        };
        let name = address_ref(&address).expect("a name").to_string();
        out.insert(id, (name, element.clone(), doc.parent(id)));
    }
    out
}

/// A generator of its own, so that a seed is a history for good.
struct Random(u32);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 >> 16) as usize % n
    }

    fn one_of(&mut self, list: &[NodeId]) -> Option<NodeId> {
        (!list.is_empty()).then(|| list[self.below(list.len())])
    }
}

/// An edit of `doc` as it stands, or `None` for one that does not
/// compose there. Of the elements in it, `last` is the committed map's:
/// a section that is not among them, which an open transaction put in,
/// is as likely as not to be taken out again.
fn edit(doc: &Document, last: &Committed, random: &mut Random) -> Option<EditRequest> {
    let of = |kind: DocKind| -> Vec<NodeId> {
        doc.root()
            .descendants(doc.tree().arena())
            .filter(|&id| doc.get(id).is_some_and(|element| element.kind() == kind))
            .collect()
    };
    let (sections, nodes) = (of(DocKind::Section), of(DocKind::Node));
    let section = |op: SectionOp, on: NodeId| {
        compose::set(doc, DocKind::Section, vec![DocMutation::Section(op)], &[on])
    };
    let staged = sections.iter().copied().find(|id| !last.contains_key(id));
    if let Some(staged) = staged.filter(|_| random.below(2) == 0) {
        return compose::remove(doc, DocKind::Section, &[staged])
            .ok()
            .map(request);
    }
    let steps = match random.below(12) {
        0 | 1 => section(SectionOp::Nudge(Vec2::ONE), random.one_of(&sections)?),
        2..=4 => compose::remove(doc, DocKind::Section, &[random.one_of(&sections)?]),
        5 => section(SectionOp::SetChannel(random.below(10)), random.one_of(&sections)?),
        6 => compose::add_section(doc, random.one_of(&nodes)?, None, &[]),
        7 => compose::remove(doc, DocKind::Link, &[random.one_of(&of(DocKind::Link))?]),
        8 => compose::connect(
            doc,
            &[random.one_of(&nodes)?],
            random.one_of(&nodes)?,
            random.below(2) == 0,
        ),
        9 if nodes.len() > 3 => compose::delete(doc, &[random.one_of(&nodes)?]),
        10 => compose::create_child(doc, random.one_of(&nodes)?, Vec2::ZERO),
        _ => compose::reparent(doc, &[random.one_of(&nodes)?], random.one_of(&nodes)?),
    };
    steps.ok().map(request)
}

/// What the observations not yet delivered owe their one event.
#[derive(Default)]
struct Owed {
    /// The names it has to list: of each element an observation saw
    /// changed, in the last of its maps; of each one that left, in the
    /// map before the change that took it.
    names: BTreeSet<String>,
    /// Every name a map it covers has.
    known: BTreeSet<String>,
    /// Whether an element's name differs between two of those maps, or
    /// one of them is without it.
    shifted: bool,
    observations: usize,
}

impl Owed {
    /// One observation, of the maps `line`, the oldest what the last one
    /// ended with.
    fn observe(&mut self, line: &[Committed]) {
        let end = line.last().expect("a map");
        self.observations += 1;
        for map in line {
            self.known.extend(map.values().map(|(name, ..)| name.clone()));
        }
        for pair in line.windows(2) {
            let (before, after) = (&pair[0], &pair[1]);
            for (id, was) in before {
                match after.get(id) {
                    None => {
                        self.names.insert(was.0.clone());
                        self.shifted = true;
                    }
                    Some(is) => {
                        self.shifted |= is.0 != was.0;
                        if (&is.1, is.2) != (&was.1, was.2) {
                            self.names.extend(end.get(id).map(|(name, ..)| name.clone()));
                        }
                    }
                }
            }
            for id in after.keys().filter(|id| !before.contains_key(id)) {
                self.shifted = true;
                self.names.extend(end.get(id).map(|(name, ..)| name.clone()));
            }
        }
    }
}

/// How often the histories met what the assertions are about.
#[derive(Debug, Default)]
struct Met {
    events: usize,
    folded_and_shifted: usize,
    steady: usize,
    /// Commits of several parts that took more than one element.
    removals_in_parts: usize,
    /// Commits that took out again what one of their base calls had put in.
    put_in_and_out: usize,
}

/// **An event lists what the committed map's copies say changed, by the
/// names they say.** Over random histories: every element that changed or
/// left is listed under its name; no name is listed that no committed map
/// had; and while `structural` is `false`, every element has the name it
/// had, through every map the event covers, so a name listed is never out
/// of date without it. A node's id is one node's for good. With a
/// transaction open, the reader still gives every element the name in the
/// map before it.
///
/// The histories hold the cases the names go wrong in, and the counts at
/// the end say so.
///
/// Controls, each seen red: with a transaction's removals named before
/// the part that made them; with what one part put in and a later one
/// took out listed; with `structural` read from the kinds of touch.
#[test]
fn test_events_agree_with_copies_of_the_committed_map() {
    const SEEDS: u32 = 120;
    const STEPS: usize = 60;
    let interaction = Interaction::Drag;
    let mut met = Met::default();
    for seed in 0..SEEDS {
        let mut random = Random(seed.wrapping_mul(2_654_435_761).wrapping_add(7));
        let mut stage = Stage::new(MindMapDocument::from_json_str(ORACLE, None, 6).expect("loads"));
        let mut session = Session::default();
        session.subscribe([Class::DocumentChanged].into_iter().collect(), false);
        session.baseline(&stage.now());
        let mut now = 0.0;
        let mut line = vec![committed(stage.doc.doc())];
        let mut owed = Owed::default();
        let mut ids: FxHashMap<String, NodeId> = FxHashMap::default();
        // How many base calls and stages the open transaction has taken,
        // and the elements the base calls put in that no map has.
        let mut parts = 0;
        let mut put_in: Vec<NodeId> = Vec::new();
        for step in 0..STEPS {
            let case = format!("seed {seed}, step {step}");
            let open = stage.doc.open_interaction().is_some();
            let last = line.last().expect("a map");
            let revision = stage.doc.revision();
            match random.below(20) {
                0..=2 if !open => {
                    if let Some(req) = edit(stage.doc.doc(), last, &mut random) {
                        let _ = stage.doc.apply(req, ChangeSource::Console);
                    }
                }
                3..=5 if !open => {
                    parts = 0;
                    put_in.clear();
                    assert!(stage
                        .doc
                        .begin(ChangeSource::Input, TransactionKind::Interactive, interaction));
                }
                act @ (0..=5 | 17..) if open => {
                    if let Some(req) = edit(stage.doc.doc(), last, &mut random) {
                        let done = if act % 2 == 0 {
                            stage.doc.apply_in(interaction, req)
                        } else {
                            stage.doc.stage(interaction, req)
                        };
                        parts += usize::from(done.is_ok());
                        if act % 2 == 0 {
                            let doc = stage.doc.doc();
                            let held = doc.root().descendants(doc.tree().arena());
                            put_in.extend(held.filter(|id| !last.contains_key(id)));
                        }
                    }
                }
                6..=8 if open => {
                    let _ = stage.doc.commit(interaction);
                }
                9 if open => {
                    stage.doc.cancel(interaction);
                }
                10 | 11 if !open || random.below(3) == 0 => {
                    stage.doc.undo();
                }
                12 if !open || random.below(3) == 0 => {
                    stage.doc.redo();
                }
                13 | 14 => {
                    let definitions = &stage.doc.doc().definitions().presentations;
                    let definition = definitions[random.below(definitions.len())].clone();
                    let node = stage
                        .doc
                        .doc()
                        .node_by_ident(NodeIdent(1 + random.below(3) as u32));
                    let on: Vec<NodeId> = node.into_iter().collect();
                    if random.below(2) == 0 {
                        let _ = stage.doc.start_presentation(&definition, &on, now);
                    } else {
                        stage.doc.stop_presentation(definition.id.as_str(), &on, now);
                    }
                }
                15 => {
                    now += 25.0;
                    stage.doc.tick_presentations(now);
                }
                16 => stage.drain(),
                _ => {}
            }

            if stage.doc.open_interaction().is_some() {
                let mut names = stage.doc.doc().committed_addresses();
                for (id, (name, ..)) in last {
                    let read = names.address(*id).as_ref().and_then(address_ref);
                    assert_eq!(read.map(|name| name.to_string()).as_ref(), Some(name), "{case}");
                }
            } else {
                let map = committed(stage.doc.doc());
                for (id, (name, element, _)) in &map {
                    if element.kind() == DocKind::Node {
                        assert_eq!(ids.entry(name.clone()).or_insert(*id), id, "{case}: {name}");
                    }
                }
                if open && parts > 1 {
                    let gone = last.keys().filter(|id| !map.contains_key(id)).count();
                    met.removals_in_parts += usize::from(gone > 1);
                    let out = put_in.iter().any(|id| !map.contains_key(id));
                    met.put_in_and_out += usize::from(out && stage.doc.revision() != revision);
                }
                if map != *last {
                    line.push(map);
                }
            }

            if random.below(5) == 0 {
                session.observe(&stage.now(), Driver::App);
                owed.observe(&line);
                line.drain(..line.len() - 1);
            }
            if random.below(8) != 0 {
                continue;
            }
            let owed = std::mem::take(&mut owed);
            let Some(queued) = session.pop_pending() else {
                assert!(owed.names.is_empty(), "{case}: no event for {:?}", owed.names);
                continue;
            };
            assert!(session.pop_pending().is_none(), "{case}: one event");
            let data = &serde_json::to_value(&queued.event).expect("serializes")["data"];
            let listed: BTreeSet<String> = touched(data).into_iter().collect();
            let missing: Vec<&String> = owed.names.difference(&listed).collect();
            assert!(missing.is_empty(), "{case}: {missing:?} not in {data}");
            let unknown: Vec<&String> = listed.difference(&owed.known).collect();
            assert!(unknown.is_empty(), "{case}: no map had {unknown:?} of {data}");
            let structural = data["structural"] == json!(true);
            assert!(structural || !owed.shifted, "{case}: names shifted under {data}");
            met.events += 1;
            met.folded_and_shifted += usize::from(owed.observations > 1 && owed.shifted);
            met.steady += usize::from(!structural);
        }
    }
    let Met {
        events,
        folded_and_shifted,
        steady,
        removals_in_parts,
        put_in_and_out,
    } = met;
    assert!(
        events > 300
            && folded_and_shifted > 50
            && steady > 20
            && removals_in_parts > 30
            && put_in_and_out > 10,
        "{met:?}"
    );
}
