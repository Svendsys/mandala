// SPDX-License-Identifier: MPL-2.0

//! The pipeline, renderer-free (`MapView::sync_for_test`): what a sync
//! does when nothing changed, which runs the selection tint stamps and
//! re-stamps, and that selection and the click hit chain read the
//! projector.

use std::collections::BTreeSet;

use baumhard::arena::NodeId;
use baumhard::document::element::DocKind;
use baumhard::document::mutation::compose;
use baumhard::document::writer::EditRequest;

use super::inspect::{children_of_kind, element_bounds, runs_of};
use super::MapView;
use crate::application::document::selection::every_node;
use crate::application::document::tests_common::testament;
use crate::application::document::MindMapDocument;

/// A node's own runs, as a set the stamp report can be compared with.
fn runs(view: &MapView, doc: &MindMapDocument, node: NodeId) -> BTreeSet<(usize, NodeId)> {
    runs_of(doc.doc(), view.projector(), view.layers(), node)
        .into_iter()
        .map(|(layer, id)| (layer.index(), id))
        .collect()
}

fn stamped(report: &super::SyncReport) -> BTreeSet<(usize, NodeId)> {
    report
        .stamped
        .iter()
        .map(|&(layer, id)| (layer.index(), id))
        .collect()
}

/// Two drawn top-level nodes of the testament map, each with runs of its
/// own and a section with text.
fn two_drawn_roots(doc: &MindMapDocument, view: &MapView) -> (NodeId, NodeId) {
    let roots: Vec<NodeId> = doc
        .doc()
        .children(doc.doc().root())
        .filter(|&id| doc.doc().get(id).map(|e| e.kind()) == Some(DocKind::Node))
        .filter(|&id| !runs(view, doc, id).is_empty())
        .collect();
    assert!(
        roots.len() >= 2,
        "the testament map has two drawn top-level nodes"
    );
    (roots[0], roots[1])
}

/// A child under `parent`: an edit that touches `parent`'s subtree.
fn add_child(doc: &mut MindMapDocument, parent: NodeId) {
    let steps = compose::create_child(doc.doc(), parent, glam::Vec2::new(0.0, 120.0)).expect("composes");
    doc.apply_for_test(EditRequest {
        steps,
        label: "child".into(),
    })
    .expect("applies");
}

/// Text typed into `node`'s first section: an edit that rewrites the
/// node's own runs.
fn type_into(doc: &mut MindMapDocument, node: NodeId) {
    let section = children_of_kind(doc.doc(), node, DocKind::Section)
        .next()
        .expect("a section");
    let steps = compose::insert_text(doc.doc(), section, 0, "Z".into()).expect("composes");
    doc.apply_for_test(EditRequest {
        steps,
        label: "type".into(),
    })
    .expect("applies");
}

/// A frame with nothing to do — no change, the same selection — runs
/// nothing: no projector update, no stamp. Negative control: one change
/// makes the same call do work.
#[test]
fn test_a_sync_with_nothing_changed_does_nothing() {
    let mut doc = testament();
    let mut view = MapView::for_test(&doc);
    assert!(view.sync_for_test(&mut doc).is_none(), "nothing changed");
    assert!(view.sync_for_test(&mut doc).is_none(), "still nothing");
    let (a, _) = two_drawn_roots(&doc, &view);
    add_child(&mut doc, a);
    let report = view.sync_for_test(&mut doc).expect("a change is synced");
    assert!(report.projected > 0, "the projector wrote the change");
    assert!(
        view.sync_for_test(&mut doc).is_none(),
        "and the next frame is quiet again"
    );
}

/// Selecting a node stamps exactly its own runs; moving the selection
/// clears the old node's runs and stamps the new one's, and nothing
/// else; selecting the same node again stamps nothing.
#[test]
fn test_the_tint_stamps_the_selection_and_only_the_runs_that_change() {
    let mut doc = testament();
    let mut view = MapView::for_test(&doc);
    let (a, b) = two_drawn_roots(&doc, &view);

    doc.selection.select_only(a);
    let first = view.sync_for_test(&mut doc).expect("the selection changed");
    assert_eq!(first.projected, 0, "a selection is not a document change");
    assert_eq!(stamped(&first), runs(&view, &doc, a));
    assert_eq!(view.highlighted(), [a]);

    doc.selection.select_only(b);
    let moved = view.sync_for_test(&mut doc).expect("the selection moved");
    let expected: BTreeSet<_> = runs(&view, &doc, a)
        .union(&runs(&view, &doc, b))
        .copied()
        .collect();
    assert_eq!(
        stamped(&moved),
        expected,
        "a's runs cleared, b's stamped, nothing else"
    );

    doc.selection.select_only(b);
    assert!(
        view.sync_for_test(&mut doc).is_none(),
        "the same selection stamps nothing"
    );
}

/// An edit re-stamps the tint only on the runs it rewrote of a selected
/// node: an edit elsewhere leaves the selected node's runs alone, and
/// typing into the selected node re-stamps its runs (the negative
/// control — the re-stamp is the projector's runs, not a fixed set).
#[test]
fn test_an_edit_restamps_only_the_selected_runs_it_rewrote() {
    let mut doc = testament();
    let mut view = MapView::for_test(&doc);
    let (a, b) = two_drawn_roots(&doc, &view);
    doc.selection.select_only(a);
    view.sync_for_test(&mut doc).expect("stamped");

    add_child(&mut doc, b);
    let elsewhere = view.sync_for_test(&mut doc).expect("the edit is synced");
    assert!(elsewhere.projected > 0);
    let a_runs = runs(&view, &doc, a);
    assert!(
        stamped(&elsewhere).is_disjoint(&a_runs),
        "an edit under another node re-stamps none of the selected node's runs"
    );

    type_into(&mut doc, a);
    let here = view.sync_for_test(&mut doc).expect("the edit is synced");
    let a_runs = runs(&view, &doc, a);
    assert!(
        !stamped(&here).is_empty() && stamped(&here).is_subset(&a_runs),
        "typing into the selected node re-stamps its rewritten runs: {:?} of {:?}",
        stamped(&here),
        a_runs
    );
}

/// A click selects through the projector's hit test: the middle of a
/// node's drawn box hits that node or an element of it, and selection
/// resolves it to the node or one of its paths; a point off the map
/// hits nothing.
#[test]
fn test_a_click_resolves_through_the_projectors_hit() {
    use crate::application::app::{compute_click_hit, ClickHit};
    let doc = testament();
    let mut view = MapView::for_test(&doc);
    let (a, _) = two_drawn_roots(&doc, &view);
    let rect = element_bounds(doc.doc(), view.projector(), view.layers(), a).expect("drawn");
    let middle = rect.origin + rect.size / 2.0;
    let hit = view.hit(middle).expect("the middle of a drawn node hits");
    assert_eq!(doc.doc().owning_node(hit.element), Some(hit.node));
    match compute_click_hit(Some(&doc), Some(&mut view), middle) {
        ClickHit::Element(element) => assert_eq!(doc.doc().owning_node(element), Some(hit.node)),
        ClickHit::Empty => panic!("a click on a drawn node selects something"),
    }
    assert_eq!(
        compute_click_hit(Some(&doc), Some(&mut view), glam::Vec2::new(-1.0e7, -1.0e7)),
        ClickHit::Empty
    );
}

/// Undo and redo move the document through its writer and the view
/// follows: the node a child edit added is drawn, gone after Undo, and
/// back after Redo.
#[test]
fn test_undo_and_redo_reach_the_layers() {
    let mut doc = testament();
    let mut view = MapView::for_test(&doc);
    let (a, _) = two_drawn_roots(&doc, &view);
    let before = every_node(doc.doc()).count();
    add_child(&mut doc, a);
    view.sync_for_test(&mut doc).expect("synced");
    assert_eq!(every_node(doc.doc()).count(), before + 1);
    // The child is the parent's last node child (`Placement::Last`), and
    // its connector is drawn.
    let added = children_of_kind(doc.doc(), a, DocKind::Node)
        .last()
        .expect("the child");
    let connector = children_of_kind(doc.doc(), added, DocKind::Connector)
        .next()
        .expect("its connector");
    assert!(
        !view.projector().glyphs_of(connector).is_empty(),
        "the new connector is drawn"
    );

    assert!(doc.undo().is_some());
    view.sync_for_test(&mut doc).expect("the undo is synced");
    assert_eq!(every_node(doc.doc()).count(), before);
    assert!(
        view.projector().glyphs_of(connector).is_empty(),
        "the undone connector draws nothing"
    );

    assert!(doc.redo().is_some());
    view.sync_for_test(&mut doc).expect("the redo is synced");
    assert_eq!(every_node(doc.doc()).count(), before + 1);
    let restored = children_of_kind(doc.doc(), a, DocKind::Node)
        .last()
        .expect("the child is back");
    let connector = children_of_kind(doc.doc(), restored, DocKind::Connector)
        .next()
        .expect("with its connector");
    assert!(
        !view.projector().glyphs_of(connector).is_empty(),
        "and drawn again"
    );
}

/// The color the overlays left on `glyph`'s first glyph, in `layer`.
#[cfg(not(target_arch = "wasm32"))]
fn tint_of(view: &MapView, layer: usize, glyph: NodeId) -> Option<baumhard::document::values::Rgba> {
    let tree = view.layers().tree(baumhard::projection::Layer::ALL[layer]);
    let run = tree.get(glyph)?.get().glyph_run()?;
    run.overrides().color().first().copied().flatten()
}

/// **The reparent and connect target tint stamps exactly the hovered
/// node's runs, in its own color, beside the selection's**, and clearing
/// it clears exactly those. The selection's stamp is not touched: its
/// runs keep the selection's color throughout (the control — a tint that
/// overwrote or cleared every stamp would change them).
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn test_the_target_tint_stamps_the_hovered_node_beside_the_selection() {
    use super::overlay::{SELECTION_HIGHLIGHT, TARGET_HIGHLIGHT};
    let mut doc = testament();
    let mut view = MapView::for_test(&doc);
    let (a, b) = two_drawn_roots(&doc, &view);
    doc.selection.select_only(a);
    view.sync_for_test(&mut doc).expect("the selection is stamped");
    let selected = |view: &MapView, doc: &MindMapDocument| {
        runs(view, doc, a)
            .into_iter()
            .all(|(layer, glyph)| tint_of(view, layer, glyph) == Some(SELECTION_HIGHLIGHT))
    };
    assert!(
        selected(&view, &doc),
        "precondition: a carries the selection's tint"
    );

    view.set_hover_target(Some(b));
    assert_eq!(view.hover_target(), Some(b));
    let report = view.sync_for_test(&mut doc).expect("the tint changed");
    assert_eq!(
        stamped(&report),
        runs(&view, &doc, b),
        "b's runs, and nothing else"
    );
    for (layer, glyph) in runs(&view, &doc, b) {
        assert_eq!(tint_of(&view, layer, glyph), Some(TARGET_HIGHLIGHT));
    }
    assert!(selected(&view, &doc), "the selection's stamp is untouched");

    view.set_hover_target(None);
    assert_eq!(view.hover_target(), None);
    let report = view.sync_for_test(&mut doc).expect("the tint went");
    assert_eq!(
        stamped(&report),
        runs(&view, &doc, b),
        "only b's runs are cleared"
    );
    for (layer, glyph) in runs(&view, &doc, b) {
        assert_eq!(tint_of(&view, layer, glyph), None);
    }
    assert!(selected(&view, &doc));
    assert!(
        view.sync_for_test(&mut doc).is_none(),
        "and the next pass is quiet"
    );
}

/// **A mode's source tint goes on the sources only, in place of their
/// selection tint, and gives it back when the mode ends.** With `a` and
/// `b` selected and `a` the one source, `a`'s runs turn the source color
/// in one pass — its selection stamp cleared before the source stamp, so
/// the source's wins — while `b` keeps the selection's (the control: a
/// tint on every selected node would turn `b` too). Ending the mode turns
/// `a` back, in one pass the other way.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn test_the_source_tint_replaces_the_selections_on_the_sources_only() {
    use super::overlay::{SELECTION_HIGHLIGHT, SOURCE_HIGHLIGHT};
    use crate::application::app::InteractionMode;
    let mut doc = testament();
    let mut view = MapView::for_test(&doc);
    let (a, b) = two_drawn_roots(&doc, &view);
    doc.selection.set([a, b]);
    view.sync_for_test(&mut doc).expect("the selection is stamped");
    let tinted = |view: &MapView, doc: &MindMapDocument, node: NodeId, color| {
        runs(view, doc, node)
            .into_iter()
            .all(|(layer, glyph)| tint_of(view, layer, glyph) == Some(color))
    };
    assert!(
        tinted(&view, &doc, a, SELECTION_HIGHLIGHT),
        "precondition: a is selected"
    );

    view.follow_mode(&InteractionMode::Reparent { sources: vec![a] });
    view.sync_for_test(&mut doc).expect("the source tint changed");
    assert!(
        tinted(&view, &doc, a, SOURCE_HIGHLIGHT),
        "a wears the source tint"
    );
    assert!(
        tinted(&view, &doc, b, SELECTION_HIGHLIGHT),
        "b keeps the selection's"
    );

    view.follow_mode(&InteractionMode::Default);
    view.sync_for_test(&mut doc).expect("the source tint went");
    assert!(
        tinted(&view, &doc, a, SELECTION_HIGHLIGHT),
        "a is the selection's again"
    );
    assert!(tinted(&view, &doc, b, SELECTION_HIGHLIGHT));
}

/// **A hovered target that becomes selected wears the selection's tint,
/// and keeps it when the hover leaves** (review 5821011650, probe P2):
/// one tint per node holds in the view, not only where the hover is set.
/// `a` is the mode's source; `b` is hovered, then selected while the
/// pointer stands still (`SelectAll`, a sibling move), then the hover
/// leaves. Control: before `b` is selected it wears the target tint, so
/// the hover did stamp it.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn test_a_hovered_target_that_is_selected_keeps_the_selections_tint() {
    use super::overlay::{SELECTION_HIGHLIGHT, TARGET_HIGHLIGHT};
    use crate::application::app::InteractionMode;
    let mut doc = testament();
    let mut view = MapView::for_test(&doc);
    let (a, b) = two_drawn_roots(&doc, &view);
    doc.selection.select_only(a);
    view.follow_mode(&InteractionMode::Reparent { sources: vec![a] });
    view.set_hover_target(Some(b));
    view.sync_for_test(&mut doc).expect("the tints are stamped");
    let tinted = |view: &MapView, doc: &MindMapDocument, color| {
        runs(view, doc, b)
            .into_iter()
            .all(|(layer, glyph)| tint_of(view, layer, glyph) == Some(color))
    };
    assert!(
        tinted(&view, &doc, TARGET_HIGHLIGHT),
        "control: b wears the target tint"
    );

    doc.selection.set([a, b]);
    view.sync_for_test(&mut doc).expect("the selection changed");
    assert!(
        tinted(&view, &doc, SELECTION_HIGHLIGHT),
        "selected, b wears the selection's"
    );
    view.set_hover_target(None);
    view.sync_for_test(&mut doc);
    assert!(
        tinted(&view, &doc, SELECTION_HIGHLIGHT),
        "and keeps it when the hover leaves"
    );
}

/// **A rescan that found a font reshapes the view in one pass that loses
/// nothing** (#329, the review of #390): a change made just before the
/// rescan, not yet synced, reaches the change feed — the IPC event
/// stream's source — and the reparent mode the view was following, its
/// sources and its status line, are still the view's after it.
///
/// Control: replacing the view, as the rescan did before
/// (`MapView::load`, here `MapView::for_test`), turns both arms red: the
/// feed is empty and the mode is gone.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn test_a_rescan_that_found_a_font_keeps_the_feed_and_the_mode() {
    use crate::application::app::InteractionMode;
    let mut doc = MindMapDocument::from_json_str(
        r#"{"format":1,"name":"f","nodes":[{"id":1,"position":[0.0,0.0],"font":"Nope Sans","sections":[{"spans":[{"text":"a"}]}]},{"id":2,"position":[300.0,0.0],"sections":[{"spans":[{"text":"b"}]}]}]}"#,
        None,
        50,
    )
    .expect("the map loads");
    let mut view = MapView::for_test(&doc);
    let a = doc
        .doc()
        .node_by_ident(baumhard::document::ids::NodeIdent(1))
        .expect("node 1");
    view.follow_mode(&InteractionMode::Reparent { sources: vec![a] });
    view.sync_for_test(&mut doc);
    let before = view.pending_feed().changes.len();
    let revision = doc.create_root_for_test();
    view.faces_added_for_test(&mut doc, &["Nope Sans".to_string()]);
    assert!(
        view.pending_feed().changes[before.min(view.pending_feed().changes.len())..]
            .iter()
            .any(|record| record.revision == revision),
        "the change made just before the rescan reaches the feed"
    );
    assert_eq!(view.sources(), [a], "the mode's sources survive");
    assert!(view.mode_line.is_some(), "and its status line");
}

/// A sync takes the document's lifecycle logs into the feed whether or
/// not anyone reads them, so a log holds no more than what happened
/// since the last sync; clearing the feed drops them and counts them.
#[test]
fn test_a_sync_drains_the_lifecycle_logs() {
    let mut doc = MindMapDocument::from_json_str(
        r#"{"format":1,"name":"f","nodes":[{"id":1,"position":[0.0,0.0]}]}"#,
        None,
        50,
    )
    .expect("the map loads");
    let mut view = MapView::for_test(&doc);
    let node = doc
        .doc()
        .node_by_ident(baumhard::document::ids::NodeIdent(1))
        .expect("node 1");
    let dim = baumhard::document::presentation::parse_presentations(
        r#"{"presentations":[{"id":"dim","name":"Dim","play":"hold","target":"node",
        "mutations":[{"node":{"set_opacity":0.5}}]}]}"#,
    )
    .expect("reads")
    .remove(0);
    doc.start_presentation(&dim, &[node], 0.0).expect("starts");
    assert_eq!(doc.doc().instance_log().len(), 1);
    view.sync_for_test(&mut doc);
    assert!(doc.doc().instance_log().is_empty());
    assert_eq!(view.pending_feed().lifecycles.instances.len(), 1);
    view.clear_feed();
    assert!(view.pending_feed().lifecycles.instances.is_empty());
    assert_eq!(view.pending_feed().cleared, [1, 0, 0]);
}

/// `src/application/app/dispatch/families/fixtures/<name>.mandala.json`.
fn families_fixture(name: &str) -> MindMapDocument {
    let path = format!(
        "{}/src/application/app/dispatch/families/fixtures/{name}.mandala.json",
        env!("CARGO_MANIFEST_DIR")
    );
    MindMapDocument::load(&path, baumhard::document::writer::DEFAULT_HISTORY_LIMIT)
        .expect("the fixture loads")
}

/// **NodeEdit's status line is built again only when the node, the focus
/// or its sections change** (second-round ruling 6 on #249): not by a pass
/// that changes nothing — a pan's, a frame with nothing to do — nor by one
/// that changes the document elsewhere or the text of a section, nor by a
/// focus that moves between two things that are no section of the node;
/// but by each of a section picked, a section added and another node
/// edited. The status itself is borrowed (`MapView::status`), so reading
/// it allocates nothing.
///
/// Control, seen red: the line built on every pass (the code this
/// replaced), which built one for the first pass that changed nothing; and
/// the sections never counted again, which missed the one added.
#[test]
fn test_the_node_edit_line_is_built_only_when_what_it_says_changes() {
    use crate::application::app::InteractionMode;
    use baumhard::document::ids::NodeIdent;
    let mut doc = families_fixture("text");
    let mut view = MapView::for_test(&doc);
    let node =
        |doc: &MindMapDocument, ident| doc.doc().node_by_ident(NodeIdent(ident)).expect("in the fixture");
    let (a, b, c) = (node(&doc, 1), node(&doc, 2), node(&doc, 3));
    let sections: Vec<NodeId> = children_of_kind(doc.doc(), a, DocKind::Section).collect();
    view.sync_for_test(&mut doc);
    assert_eq!(view.place_lines, 0, "none outside the mode");
    assert_eq!(view.status(&doc), None);

    view.follow_node_edit(&InteractionMode::NodeEdit { node: a });
    // What each step does, and whether the line is built again for it.
    type Step<'a> = (
        &'a str,
        &'a dyn Fn(&mut MindMapDocument, &mut MapView),
        bool,
        &'a str,
    );
    let steps: [Step; 9] = [
        ("the mode entered", &|_, _| {}, true, "[- of 2]"),
        ("nothing", &|_, _| {}, false, "[- of 2]"),
        (
            "another node typed into",
            &|doc, _| type_into(doc, c),
            false,
            "[- of 2]",
        ),
        (
            "its own section typed into",
            &|doc, _| type_into(doc, a),
            false,
            "[- of 2]",
        ),
        (
            "a node selected",
            &|doc, _| {
                doc.selection.select_only(c);
            },
            false,
            "[- of 2]",
        ),
        (
            "a section picked",
            &|doc, _| {
                doc.selection.select_only(sections[1]);
            },
            true,
            "[2 of 2]",
        ),
        ("nothing again", &|_, _| {}, false, "[2 of 2]"),
        (
            "a section added before them",
            &|doc, _| {
                let steps = compose::add_section(doc.doc(), a, None, &[]).expect("composes");
                doc.apply_for_test(EditRequest {
                    steps,
                    label: "section".into(),
                })
                .expect("applies");
            },
            true,
            "[3 of 3]",
        ),
        (
            "another node edited",
            &|_, view| view.follow_node_edit(&InteractionMode::NodeEdit { node: b }),
            true,
            "editing: 2",
        ),
    ];
    for (what, step, builds, says) in steps {
        let before = view.place_lines;
        step(&mut doc, &mut view);
        view.sync_for_test(&mut doc);
        assert_eq!(view.place_lines - before, u64::from(builds), "{what}");
        let line = view.status(&doc).expect("a line");
        assert!(line.ends_with(says), "{what}: {line:?}");
    }
    view.follow_node_edit(&InteractionMode::Default);
    view.sync_for_test(&mut doc);
    assert_eq!(view.status(&doc), None, "gone with the mode");
}

/// **Every outline is drawn opaque** (rulings after the fourth round on
/// #249): every glyph of the rubber band — on one a row tall, whose side's
/// one row lies over both its corners' arms, and on a larger one — and of
/// NodeEdit's section frames, thin and heavy, is in a color of full alpha,
/// at full opacity, so that where two overlap, only the pixels a stroke
/// covers in part, along its sides, are drawn brighter.
///
/// Control, seen red: a translucent alpha, as the band had (200) and the
/// thin frame (150).
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn test_every_outline_is_opaque() {
    use crate::application::app::InteractionMode;
    use baumhard::document::ids::NodeIdent;
    use baumhard::gfx_structs::run::RunShape;
    let mut doc = families_fixture("frames");
    let node = doc.doc().node_by_ident(NodeIdent(1)).expect("in the fixture");
    let section = children_of_kind(doc.doc(), node, DocKind::Section)
        .next()
        .expect("a section");
    doc.selection.select_only(section);
    let mut view = MapView::for_test(&doc);
    view.follow_node_edit(&InteractionMode::NodeEdit { node });
    view.sync_for_test(&mut doc).expect("the frames are drawn");
    let heavy = view.frames.shown().iter().flatten().filter(|frame| frame.focused);
    assert_eq!(heavy.count(), 1, "precondition: one frame is heavy");
    assert!(view.frames.shown().iter().flatten().count() > 1, "and one thin");
    let opaque = |view: &MapView, id: NodeId, row: &str| {
        let run = view.chrome.arena()[id].get().glyph_run().expect("a run");
        assert_eq!(run.opacity(), 1.0, "{row}");
        let RunShape::Box(shaped) = run.shaped() else { panic!("a box run") };
        let alphas: Vec<Option<u8>> = shaped
            .buffer
            .layout_runs()
            .flat_map(|line| {
                line.glyphs
                    .iter()
                    .map(|glyph| glyph.color_opt.map(|color| color.a()))
            })
            .collect();
        assert!(
            alphas.iter().all(|&alpha| alpha == Some(255)),
            "{row}: {alphas:?}"
        );
        alphas.len()
    };
    let runs: Vec<NodeId> = view.frames.runs().iter().flatten().copied().collect();
    let drawn: usize = runs.iter().map(|&id| opaque(&view, id, "a frame's line")).sum();
    assert!(drawn > runs.len(), "precondition: the frames have glyphs");
    for size in [glam::Vec2::new(150.0, 6.0), glam::Vec2::new(150.0, 90.0)] {
        let band = baumhard::flow::Rect::new(glam::Vec2::new(-300.0, -200.0), size);
        let mutators = view.band_mutators(Some(band));
        let journal = view.journal_chrome(&mutators).expect("the band is drawn");
        journal.discard(&mut view.chrome);
        for id in view.band {
            assert!(
                opaque(&view, id, "the band's line") > 0,
                "precondition: it has glyphs"
            );
        }
    }
}

/// **Faces added measure and lay the outlines again** (second-round ruling
/// 7 on #249): with NodeEdit's frames and a rubber band out, both placed by
/// strokes measured wrong — what a face replaced by another would have left
/// — a rescan that found a font leaves each as a fresh view lays it, its
/// runs written again; and without one a pass leaves them alone. With both
/// measured right, what a face that draws the same glyphs in the same
/// places leaves (third-round ruling 5), the frames stay where they are and
/// every run of them is shaped again all the same: the face it was shaped
/// in may not be the one that draws it now.
///
/// Controls, seen red: the models kept when faces are added, the frames'
/// and then the band's; and the frames that did not move left as they were
/// shaped (`SectionFrames::update` asking `same` alone).
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn test_faces_added_measure_the_outlines_again() {
    use super::outline::StrokeModel;
    use crate::application::app::InteractionMode;
    use baumhard::document::ids::NodeIdent;
    let mut doc = families_fixture("frames");
    let a = doc.doc().node_by_ident(NodeIdent(1)).expect("in the fixture");
    let wrong = StrokeModel {
        advance: 5.0,
        pitch: 11.0,
        h_center: 3.0,
        h_half: 1.0,
        v_center: 1.0,
        v_half: 1.0,
        h_stride: 5.0,
        v_stride: 11.0,
    };
    let band = baumhard::flow::Rect::new(glam::Vec2::new(-300.0, -200.0), glam::Vec2::new(150.0, 90.0));
    // The view of the map with its frames and its band drawn, its outlines
    // measured as `model` says.
    let drawn = |doc: &mut MindMapDocument, model: Option<StrokeModel>| {
        let mut view = MapView::for_test(doc);
        view.frames.models = model.map(|model| [model; 2]);
        view.band_model = model;
        view.follow_node_edit(&InteractionMode::NodeEdit { node: a });
        view.sync_for_test(doc).expect("the frames are drawn");
        let mutators = view.band_mutators(Some(band));
        let journal = view.journal_chrome(&mutators).expect("the band is drawn");
        journal.discard(&mut view.chrome);
        view.band_rect = Some(band);
        view
    };
    let origins = |view: &MapView| {
        view.band
            .map(|id| view.chrome.arena()[id].get().glyph_run().expect("a run").origin())
    };
    let mut right = drawn(&mut doc, None);
    let mut view = drawn(&mut doc, Some(wrong));
    assert!(
        view.frames.shown() != right.frames.shown() && origins(&view) != origins(&right),
        "precondition: strokes measured wrong are laid elsewhere"
    );
    assert!(view.sync_for_test(&mut doc).is_none(), "a pass leaves them alone");

    let report = view
        .faces_added_for_test(&mut doc, &["Nope Sans".to_string()])
        .expect("the outlines are laid again");
    assert!(
        view.frames.shown() == right.frames.shown(),
        "the frames are laid again"
    );
    assert_eq!(origins(&view), origins(&right), "and the band");
    for run in view.frames.runs().iter().flatten().chain(&view.band) {
        assert!(report.chrome.contains(run), "each run is shaped again");
    }
    assert!(view.sync_for_test(&mut doc).is_none(), "once");

    let laid = right.frames.shown().to_vec();
    assert!(laid.iter().flatten().count() == 3, "precondition: three frames");
    let report = right
        .faces_added_for_test(&mut doc, &["Nope Sans".to_string()])
        .expect("the outlines are shaped again");
    assert!(right.frames.shown() == laid, "nothing of the frames moved");
    for run in right.frames.runs().iter().flatten() {
        assert!(
            report.chrome.contains(run),
            "each run is shaped again, moved or not"
        );
    }
}
