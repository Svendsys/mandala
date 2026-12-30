// SPDX-License-Identifier: MPL-2.0

//! The text editors' view, renderer-free (`MapView::sync_for_test`):
//! the caret moves with typing and a pass that changed nothing — a pan's
//! — writes no chrome; editing a ring re-projects that ring and the paths
//! that stop at its inks, nothing else; the
//! caret follows its owner out of the drawing; NodeEdit's dim stamps
//! every other node once and re-stamps only what a pass rewrote; the
//! section frames outline a node of several sections; the editor's
//! selected range is tinted and the selection tint stands down on what is
//! edited; and the caret and the range are read from the run each owner
//! draws, whether it is a unit of its own or a slot of its path's.

use baumhard::arena::NodeId;
use baumhard::document::element::DocKind;
use baumhard::document::ids::NodeIdent;
use baumhard::document::mutation::compose;
use baumhard::document::mutation::ops::{DocMutation, DocMutatorTree, NodeOp};
use baumhard::document::mutation::step::{DocStep, DocWalk};
use baumhard::document::writer::EditRequest;
use baumhard::engine::anchor::Anchors;
use baumhard::engine::key::BranchKey;
use baumhard::engine::mutator::Mutator;
use baumhard::flow::Rect;
use baumhard::projection::Layer;

use crate::application::app::dispatch::families::text::text_focus;
use crate::application::app::text_edit::tests::text_fixture;
use crate::application::app::text_edit::{TextEditor, TextSession};
use crate::application::app::{ClickHit, InteractionMode};
use crate::application::document::MindMapDocument;
use crate::application::platform::input::{Key, SmolStr};
use crate::application::view::caret::EditorFocus;
use crate::application::view::inspect::{children_of_kind, runs_of};
use crate::application::view::overlay::{DIM_FADE, SELECTION_HIGHLIGHT};
use crate::application::view::MapView;

/// Node `ident`.
fn node(doc: &MindMapDocument, ident: u32) -> NodeId {
    doc.doc().node_by_ident(NodeIdent(ident)).expect("in the fixture")
}

/// The first child of `of` of `kind`.
fn child(doc: &MindMapDocument, of: NodeId, kind: DocKind) -> NodeId {
    children_of_kind(doc.doc(), of, kind)
        .next()
        .expect("in the fixture")
}

/// Type `c` into the open section editor and stage it.
fn type_char(editor: &mut TextEditor, doc: &mut MindMapDocument, c: &str) {
    let session = editor.session_mut().expect("open");
    session.type_key(None, &Key::Character(SmolStr::new(c)));
    assert!(session.stage(doc));
}

/// Where the caret is drawn now.
fn caret_at(view: &MapView) -> glam::Vec2 {
    view.caret().shown().expect("the caret is shown").0
}

/// **The caret moves with typing, and a pan writes nothing.** Typing a
/// character moves it right along the line; a pass with no change — what
/// a pan or a zoom is to the view — places nothing and writes no chrome;
/// the caret moved left goes back.
#[test]
fn test_the_caret_moves_with_typing_and_a_pan_places_nothing() {
    let mut doc = text_fixture();
    let mut view = MapView::for_test(&doc);
    let section = child(&doc, node(&doc, 3), DocKind::Section);
    let mut editor = TextEditor::Open(Box::new(
        TextSession::open(&mut doc, section, false, false).expect("opens"),
    ));
    view.follow_editor(text_focus(&editor));
    let opened = view.sync_for_test(&mut doc).expect("the caret is shown");
    assert!(!opened.chrome.is_empty(), "the caret was written");
    let start = caret_at(&view);

    type_char(&mut editor, &mut doc, "x");
    view.follow_editor(text_focus(&editor));
    view.sync_for_test(&mut doc).expect("typed");
    let typed = caret_at(&view);
    assert!(
        typed.x > start.x,
        "typing moves the caret right: {start} → {typed}"
    );
    assert!((typed.y - start.y).abs() < 0.01, "along the same line");

    let placed = view.caret().placed();
    assert!(
        view.sync_for_test(&mut doc).is_none(),
        "a pan's pass does nothing"
    );
    assert_eq!(view.caret().placed(), placed, "and places no caret");

    editor
        .session_mut()
        .unwrap()
        .apply_action(&crate::application::keybinds::Action::TextEditCursorLeft);
    view.follow_editor(text_focus(&editor));
    view.sync_for_test(&mut doc).expect("the caret moved");
    assert!(caret_at(&view).x < typed.x, "control: moved left, it goes back");
}

/// Whether `element` — what a rewritten run draws — belongs to a path
/// with an end on `node`: a connector or a link (and
/// their caps and labels), by the nodes the path joins in the document.
fn on_a_path_of(doc: &MindMapDocument, element: NodeId, node: NodeId) -> bool {
    use baumhard::document::element::DocElement;
    let mut at = element;
    loop {
        match doc.doc().get(at) {
            Some(DocElement::Connector(_)) => {
                let child = doc.doc().parent(at);
                let parent = child.and_then(|c| doc.doc().parent(c));
                return child == Some(node) || parent == Some(node);
            }
            Some(DocElement::Link(link)) => return doc.doc().parent(at) == Some(node) || link.to == node,
            Some(DocElement::Node(_)) | None => return false,
            Some(_) => match doc.doc().parent(at) {
                Some(parent) => at = parent,
                None => return false,
            },
        }
    }
}

/// Type `text` into `ring` with the single-line editor, sync, and hand
/// back what the pass rewrote, each with the element it draws; the
/// session is canceled and the cancel synced.
fn edit_ring(
    doc: &mut MindMapDocument,
    view: &mut MapView,
    ring: NodeId,
    text: &str,
) -> Vec<(Layer, NodeId, Option<NodeId>)> {
    use crate::application::app::single_line_edit::{LineSession, SingleLineTarget};
    let mut session = LineSession::open(doc, SingleLineTarget::Owner(ring), false).expect("opens");
    session.type_key(&Key::Character(SmolStr::new(text)));
    assert!(session.stage(doc));
    let report = view.sync_for_test(doc).expect("the ring changed");
    let rewritten = report
        .rewritten
        .iter()
        .map(|&(layer, glyph)| (layer, glyph, view.projector().element_of(layer, glyph)))
        .collect();
    session.cancel(doc);
    view.sync_for_test(doc).expect("canceled");
    rewritten
}

/// **Editing a ring re-projects that ring, and the paths of its node,
/// which stop at its inks (#296) — and nothing else** (§6.5; ruling on
/// #249 amending "only that ring"):
///
/// 1. every run the pass rewrote is the ring's own, or a path's with an
///    end on the ring's node — a connector, a link;
/// 2. the ring's own run is among them;
/// 3. an edit of a section of the same node — one that keeps its size,
///    since a node that grows (D5) moves the outline its rings follow —
///    rewrites no run of the ring;
/// 4. a ring edit on another node rewrites nothing of this node's own
///    runs, its sections' and its rings'.
#[test]
fn test_editing_a_ring_reprojects_the_ring_and_the_paths_that_stop_at_it() {
    let mut doc = text_fixture();
    let mut view = MapView::for_test(&doc);
    let (a, b) = (node(&doc, 1), node(&doc, 2));
    let ring = child(&doc, child(&doc, a, DocKind::Frame), DocKind::Ring);

    let rewritten = edit_ring(&mut doc, &mut view, ring, "!");
    for &(layer, glyph, element) in &rewritten {
        let element = element.expect("a rewritten run draws an element");
        assert!(
            element == ring || on_a_path_of(&doc, element, a),
            "{layer:?} {glyph:?} draws {element:?}, which is neither the ring nor a path of its node"
        );
    }
    assert!(
        rewritten.iter().any(|&(_, _, element)| element == Some(ring)),
        "the ring's own run is rewritten"
    );
    // Control for 1: asked of b, which the re-laid link (a to 3) has
    // no end on, the same rule rejects a rewritten run.
    assert!(
        rewritten
            .iter()
            .any(|&(_, _, element)| element.is_some_and(|e| e != ring && !on_a_path_of(&doc, e, b))),
        "control: the rule can reject a run"
    );
    let first = rewritten.clone();

    // A section edit that keeps the node's size — a color: one that grows
    // the node (D5) moves its outline, and with it the ring, as it should.
    let section = child(&doc, a, DocKind::Section);
    let red =
        baumhard::document::values::ColorRef::Rgba(baumhard::document::values::Rgba::opaque(0xff, 0, 0));
    let steps = compose::style_range(
        doc.doc(),
        section,
        0,
        1,
        vec![baumhard::document::mutation::ops::TextOp::SetColor(Some(red))],
    )
    .expect("composes");
    doc.apply_for_test(EditRequest::new(steps, "color"))
        .expect("applies");
    let report = view.sync_for_test(&mut doc).expect("the section changed");
    assert!(
        report
            .rewritten
            .iter()
            .any(|&(layer, glyph)| view.projector().element_of(layer, glyph) == Some(section)),
        "precondition: the section's run is rewritten"
    );
    assert!(
        report
            .rewritten
            .iter()
            .all(|&(layer, glyph)| view.projector().element_of(layer, glyph) != Some(ring)),
        "a section's edit rewrites no run of the ring"
    );

    let own: Vec<(Layer, NodeId)> = runs_of(doc.doc(), view.projector(), view.layers(), a);
    assert!(
        first
            .iter()
            .any(|&(layer, glyph, _)| own.contains(&(layer, glyph))),
        "control for 4: a's own ring edit does rewrite a run of a's"
    );
    let other_ring = child(&doc, child(&doc, b, DocKind::Frame), DocKind::Ring);
    let rewritten = edit_ring(&mut doc, &mut view, other_ring, "!");
    assert!(
        rewritten
            .iter()
            .any(|&(_, _, element)| element == Some(other_ring)),
        "precondition: the other ring is rewritten"
    );
    for &(layer, glyph, _) in &rewritten {
        assert!(
            !own.contains(&(layer, glyph)),
            "{layer:?} {glyph:?} is a's own, and was rewritten"
        );
    }
}

/// Apply `op` to `node`.
fn node_op(doc: &mut MindMapDocument, node: NodeId, op: NodeOp) {
    let mutator = DocMutatorTree::new_with(Mutator::new(
        DocMutation::Node(op),
        BranchKey::new(DocKind::Node, 0),
    ));
    doc.apply_for_test(EditRequest::new(
        vec![DocStep::fixed(DocWalk::new(mutator, Anchors::Nodes(vec![node])))],
        "view::tests_text (node op)",
    ))
    .expect("applies");
}

/// **The caret follows its owner out of the drawing**: folded away,
/// hidden or deleted, the owner draws nothing, and the pass that took it
/// away places the caret again — on nothing, so it hides. The caret is the
/// view's (ruling K1 on #249): it follows a focus handed to it, whatever
/// handed it. Control: an edit of another node places no caret.
#[test]
fn test_the_caret_follows_its_owner_out_of_the_drawing() {
    for removal in ["fold", "hide", "delete"] {
        let mut doc = text_fixture();
        let mut view = MapView::for_test(&doc);
        let (parent, owner_node) = (node(&doc, 1), node(&doc, 2));
        let section = child(&doc, owner_node, DocKind::Section);
        view.follow_editor(Some(EditorFocus {
            owner: section,
            host: owner_node,
            caret: 0,
            anchor: None,
        }));
        view.sync_for_test(&mut doc).expect("the caret is shown");
        assert!(view.caret().shown().is_some());

        let placed = view.caret().placed();
        let steps = compose::insert_text(
            doc.doc(),
            child(&doc, node(&doc, 3), DocKind::Section),
            0,
            "Z".into(),
        )
        .expect("composes");
        doc.apply_for_test(EditRequest::new(steps, "elsewhere"))
            .expect("applies");
        view.sync_for_test(&mut doc).expect("an edit elsewhere");
        assert_eq!(
            view.caret().placed(),
            placed,
            "{removal}: control: elsewhere places nothing"
        );

        match removal {
            "fold" => node_op(&mut doc, parent, NodeOp::SetFolded(true)),
            "hide" => node_op(&mut doc, owner_node, NodeOp::SetHidden(true)),
            _ => {
                let steps = compose::delete(doc.doc(), &[owner_node]).expect("composes");
                doc.apply_for_test(EditRequest::new(steps, "delete"))
                    .expect("applies");
            }
        }
        let gone = view.sync_for_test(&mut doc).expect("the removal is synced");
        assert!(
            view.caret().placed() > placed,
            "{removal}: the caret was placed again"
        );
        assert!(view.caret().shown().is_none(), "{removal}: on nothing, so hidden");
        assert!(!gone.chrome.is_empty(), "{removal}: and its chrome written");
    }
}

/// Whether the run `glyph` of `layer` carries the dim's fade.
fn faded(view: &MapView, layer: Layer, glyph: NodeId) -> bool {
    view.layers()
        .tree(layer)
        .get(glyph)
        .and_then(|n| n.get().glyph_run())
        .is_some_and(|run| run.overrides().fade().contains(&DIM_FADE))
}

/// **NodeEdit dims every other node once, and re-stamps only what a pass
/// rewrote** (§12.5): entering it stamps the sections' and frames' runs of
/// every node but the one edited, at half alpha; an edit of one of them
/// re-stamps that node's run and no other; leaving clears exactly what was
/// stamped. Control: before entering, no run is faded, and the edited
/// node's runs never are.
#[test]
fn test_node_edit_dims_every_other_node_and_restamps_only_what_changed() {
    let mut doc = text_fixture();
    let mut view = MapView::for_test(&doc);
    let (a, b, c) = (node(&doc, 1), node(&doc, 2), node(&doc, 3));
    let runs = |view: &MapView, doc: &MindMapDocument, n: NodeId| {
        runs_of(doc.doc(), view.projector(), view.layers(), n)
    };
    for n in [a, b, c] {
        assert!(
            runs(&view, &doc, n).iter().all(|&(l, g)| !faded(&view, l, g)),
            "control: no fade yet"
        );
    }

    view.follow_node_edit(&InteractionMode::NodeEdit { node: a });
    view.sync_for_test(&mut doc).expect("the dim is stamped");
    for n in [b, c] {
        assert!(
            runs(&view, &doc, n).iter().all(|&(l, g)| faded(&view, l, g)),
            "{n:?} is dimmed"
        );
    }
    assert!(
        runs(&view, &doc, a).iter().all(|&(l, g)| !faded(&view, l, g)),
        "the edited node is not"
    );
    let stamped = view.dim().stamped_runs().len();
    assert_eq!(stamped, runs(&view, &doc, b).len() + runs(&view, &doc, c).len());

    let steps =
        compose::insert_text(doc.doc(), child(&doc, c, DocKind::Section), 0, "Z".into()).expect("composes");
    doc.apply_for_test(EditRequest::new(steps, "type"))
        .expect("applies");
    view.sync_for_test(&mut doc).expect("an edit");
    let c_runs = runs(&view, &doc, c);
    let planned = view.dim().last_planned();
    assert!(!planned.is_empty(), "the rewritten run of c is stamped again");
    assert!(
        planned.iter().all(|run| c_runs.contains(run)),
        "an edit of c re-stamps c's runs and nothing else: {planned:?}"
    );
    assert!(
        runs(&view, &doc, c).iter().all(|&(l, g)| faded(&view, l, g)),
        "c is dimmed again"
    );

    view.follow_node_edit(&InteractionMode::Default);
    view.sync_for_test(&mut doc).expect("the dim is cleared");
    for n in [a, b, c] {
        assert!(
            runs(&view, &doc, n).iter().all(|&(l, g)| !faded(&view, l, g)),
            "cleared"
        );
    }
    assert!(view.dim().stamped_runs().is_empty());
}

/// The runs of `node` that carry the dim's fade now.
fn faded_runs(view: &MapView, doc: &MindMapDocument, node: NodeId) -> Vec<(Layer, NodeId)> {
    runs_of(doc.doc(), view.projector(), view.layers(), node)
        .into_iter()
        .filter(|&(layer, glyph)| faded(view, layer, glyph))
        .collect()
}

/// Edit `node`'s first section, so the next pass rewrites its run.
fn edit_section_of(doc: &mut MindMapDocument, node: NodeId) {
    let steps =
        compose::insert_text(doc.doc(), child(doc, node, DocKind::Section), 0, "Z".into()).expect("composes");
    doc.apply_for_test(EditRequest::new(steps, "type"))
        .expect("applies");
}

/// **A pass that leaves NodeEdit and rewrites a dimmed run leaves no
/// fade behind** (review of #399): the transition is planned before the
/// pass's changes are read, so the rewritten run of `c` is not stamped
/// under the mode the pass leaves, and nothing is stamped that the dim no
/// longer tracks.
///
/// Control: the same edit in a pass that stays in NodeEdit leaves `c`
/// dimmed — the rewrite is re-stamped, so an empty answer below is the
/// leave's, not a rewrite that lost its stamp. And, seen red: the changes
/// read against the state before the transition (the code this replaced)
/// leaves `c`'s section run faded with the dim tracking nothing.
#[test]
fn test_leaving_node_edit_in_a_pass_that_rewrites_a_dimmed_run_clears_it() {
    let (mut doc, mut view, a, c) = {
        let doc = text_fixture();
        let view = MapView::for_test(&doc);
        let (a, c) = (node(&doc, 1), node(&doc, 3));
        (doc, view, a, c)
    };
    view.follow_node_edit(&InteractionMode::NodeEdit { node: a });
    view.sync_for_test(&mut doc).expect("the dim is stamped");

    edit_section_of(&mut doc, c);
    view.sync_for_test(&mut doc).expect("an edit");
    let c_runs = runs_of(doc.doc(), view.projector(), view.layers(), c);
    assert_eq!(
        faded_runs(&view, &doc, c),
        c_runs,
        "control: staying, c is dimmed"
    );

    edit_section_of(&mut doc, c);
    view.follow_node_edit(&InteractionMode::Default);
    view.sync_for_test(&mut doc).expect("leave and edit");
    assert_eq!(faded_runs(&view, &doc, c), Vec::new(), "no fade on c");
    assert!(view.dim().stamped_runs().is_empty(), "and the dim tracks nothing");
}

/// **NodeEdit moved from one node to another in a pass that rewrites the
/// new one leaves it undimmed**, and dims the one it left: the rewritten
/// run of `b` is read against `b` being edited.
///
/// Control, seen red: the changes read against the state before the
/// transition — `b`'s rewritten run is stamped under `a`.
#[test]
fn test_moving_node_edit_to_a_node_rewritten_in_the_same_pass_leaves_it_undimmed() {
    let mut doc = text_fixture();
    let mut view = MapView::for_test(&doc);
    let (a, b) = (node(&doc, 1), node(&doc, 2));
    view.follow_node_edit(&InteractionMode::NodeEdit { node: a });
    view.sync_for_test(&mut doc).expect("the dim is stamped");
    assert!(
        !faded_runs(&view, &doc, b).is_empty(),
        "precondition: b is dimmed"
    );

    edit_section_of(&mut doc, b);
    view.follow_node_edit(&InteractionMode::NodeEdit { node: b });
    view.sync_for_test(&mut doc).expect("move and edit");
    assert_eq!(
        faded_runs(&view, &doc, b),
        Vec::new(),
        "the node edited now is not dimmed"
    );
    let a_runs = runs_of(doc.doc(), view.projector(), view.layers(), a);
    assert_eq!(faded_runs(&view, &doc, a), a_runs, "the node left is");
}

/// **A node that joins `excluded` in a pass that rewrites its run keeps no
/// fade under the selection's tint**: no two overlays stamp one run.
///
/// Control, seen red: the changes read against the state before the
/// transition — `c`'s rewritten run is stamped under the old `excluded`,
/// and wears both the fade and the tint.
#[test]
fn test_a_node_joining_excluded_while_its_run_is_rewritten_is_not_dimmed() {
    let mut doc = text_fixture();
    let mut view = MapView::for_test(&doc);
    let (a, c) = (node(&doc, 1), node(&doc, 3));
    view.follow_node_edit(&InteractionMode::NodeEdit { node: a });
    view.sync_for_test(&mut doc).expect("the dim is stamped");
    assert!(
        !faded_runs(&view, &doc, c).is_empty(),
        "precondition: c is dimmed"
    );

    edit_section_of(&mut doc, c);
    doc.selection.select_only(c);
    view.sync_for_test(&mut doc).expect("select and edit");
    assert_eq!(faded_runs(&view, &doc, c), Vec::new(), "c is tinted, not dimmed");
    assert!(
        view.dim()
            .stamped_runs()
            .iter()
            .all(|run| !runs_of(doc.doc(), view.projector(), view.layers(), c).contains(run)),
        "and the dim does not track c"
    );
}

/// An outline model with round numbers: cells 8 wide, rows 16 high, the
/// horizontal stroke 8 below its run's top and the vertical 4 right of
/// its left edge, each one unit thick. It stood 6 above, 8 below, 4 left
/// and 4 right of what it outlined.
fn round_model() -> crate::application::view::outline::StrokeModel {
    crate::application::view::outline::StrokeModel {
        advance: 8.0,
        pitch: 16.0,
        h_center: 8.0,
        h_half: 0.5,
        v_center: 4.0,
        v_half: 0.5,
        h_stride: 8.0,
        v_stride: 16.0,
    }
}

/// Whether two boxes share more than a touch.
fn crosses(a: Rect, b: Rect) -> bool {
    const TOUCH: f32 = 1e-2;
    a.origin.x < b.max().x - TOUCH
        && b.origin.x < a.max().x - TOUCH
        && a.origin.y < b.max().y - TOUCH
        && b.origin.y < a.max().y - TOUCH
}

/// A box from `(x, y)` to `(x2, y2)`.
fn rect(x: f32, y: f32, x2: f32, y2: f32) -> Rect {
    Rect::new(glam::Vec2::new(x, y), glam::Vec2::new(x2 - x, y2 - y))
}

/// `fixtures/frames.mandala.json`: three nodes of three sections spaced as
/// a node lays them, each in one ring round them all — node 1 a sharp
/// rectangle, node 2 a rounded one, node 3 an ellipse.
fn frames_fixture() -> MindMapDocument {
    let path = format!(
        "{}/src/application/app/dispatch/families/fixtures/frames.mandala.json",
        env!("CARGO_MANIFEST_DIR")
    );
    MindMapDocument::load(&path, baumhard::document::writer::DEFAULT_HISTORY_LIMIT)
        .expect("the fixture loads")
}

/// **A frame's strokes stand between the section's box and its rings'
/// ink, never across it** (rulings on #249), row by row on one section
/// box `(0, 0)–(100, 20)`:
///
/// - **room**: ink far off on every side — each stroke stands where the
///   outline always stood, outside the box;
/// - **tight**: ink 6 above — the top stroke stands between the box and
///   the ink, clear of both;
/// - **flush**: ink right on the box's top edge — no room, so the top
///   stroke hugs the box from inside, touching neither the ink nor
///   crossing it, and is drawn;
/// - **into**: ink beyond the top edge that reaches into the box — the top
///   stroke goes inside the box, under the ink, and is drawn;
/// - **over**: ink centered on the box, lying across its top edge — no
///   placement keeps the top stroke clear of it, so that side is not
///   drawn, and the others are;
/// - **letters**: the section's letters 8 inside its top, ink reaching 3
///   into it — the top stroke goes inside, between the ink and the
///   letters, a stroke's width off them;
/// - **no room**: the letters 2 inside the top, ink reaching 3 into it —
///   no stroke fits between them without crossing one or the other, so
///   the top is not drawn;
/// - **part**: the same over the box's left third only — the top is drawn
///   over the rest;
/// - **empty**: a section with no letters, ink reaching 8 into it from
///   above and from below — both strokes hug, the top above the bottom,
///   and both are drawn;
/// - **empty, no room**: ink reaching 14 into it from both — each stroke
///   stops at the box's middle line, neither past the other, and neither
///   is drawn, the ink lying over both.
///
/// Controls, seen red: no middle line, the depth of an empty section
/// unbounded, puts the last row's top at 14.5 and its bottom at 5.5; no
/// check of the cells draws the top of "over", "no room" and "part". The
/// last row's outline has no height, so no line of it is laid.
#[test]
fn test_a_frames_strokes_stand_between_its_section_and_its_rings_ink() {
    use crate::application::view::frames::{place, THIN};
    use crate::application::view::outline::lay;
    let model = round_model();
    let section = rect(0.0, 0.0, 100.0, 20.0);
    let letters = |top: f32| Some(rect(2.0, top, 98.0, 18.0));
    let far = vec![
        rect(0.0, -40.0, 100.0, -30.0),
        rect(0.0, 50.0, 100.0, 60.0),
        rect(-40.0, 0.0, -30.0, 20.0),
        rect(130.0, 0.0, 140.0, 20.0),
    ];
    let into = vec![rect(0.0, -8.0, 100.0, 3.0)];
    let pinched = |by: f32| vec![rect(0.0, -20.0, 100.0, by), rect(0.0, 20.0 - by, 100.0, 40.0)];
    // Each row: its name, its letters, its inks, the span its top stroke's
    // center lies in, and whether its top is drawn — wholly, or not at
    // all, or in part.
    type Row = (&'static str, Option<Rect>, Vec<Rect>, (f32, f32), Option<bool>);
    let rows: [Row; 10] = [
        ("room", None, far, (-6.0, -6.0), Some(true)),
        (
            "tight",
            None,
            vec![rect(0.0, -10.0, 100.0, -6.0)],
            (-5.5, -0.5),
            Some(true),
        ),
        (
            "flush",
            None,
            vec![rect(0.0, -5.0, 100.0, 0.0)],
            (0.5, 0.5),
            Some(true),
        ),
        ("into", None, into.clone(), (3.5, 10.0), Some(true)),
        (
            "over",
            None,
            vec![rect(0.0, -8.0, 100.0, 12.0)],
            (-6.0, -1.0),
            Some(false),
        ),
        ("letters", letters(8.0), into.clone(), (3.5, 6.5), Some(true)),
        ("no room", letters(2.0), into, (1.0, 1.0), Some(false)),
        (
            "part",
            letters(2.0),
            vec![rect(0.0, -8.0, 33.0, 3.0)],
            (1.0, 1.0),
            None,
        ),
        ("empty", None, pinched(8.0), (8.5, 8.5), Some(true)),
        ("empty, no room", None, pinched(14.0), (10.0, 10.0), Some(false)),
    ];
    for (row, text, inks, (from, to), top_drawn) in rows {
        let strokes = place(section, text, &inks, &model);
        assert!(
            from - 1e-3 <= strokes.top && strokes.top <= to + 1e-3,
            "{row}: the top stroke lies in {from}..{to}: {strokes:?}"
        );
        assert!(
            strokes.top <= strokes.bottom && strokes.left < strokes.right,
            "{row}: no stroke passes the one across from it: {strokes:?}"
        );
        let lines = lay(&strokes, &model, &THIN, &inks);
        // The top's cells between its corners: where each begins, and
        // whether it is drawn. The ink reaches no corner's arm.
        let step = lines[0].size / 14.0 * model.advance;
        let inner: Vec<(f32, bool)> = (1..lines[0].cells.len().max(1) - 1)
            .map(|k| {
                let cell = &lines[0].cells[k];
                (lines[0].origin.x + k as f32 * step + cell.offset.x, cell.drawn)
            })
            .collect();
        let drawn = inner.iter().filter(|cell| cell.1).count();
        match top_drawn {
            Some(true) => assert_eq!(drawn, inner.len(), "{row}: the top is drawn"),
            Some(false) => assert_eq!(drawn, 0, "{row}: the top is not drawn"),
            None => {
                assert!(
                    inner.is_sorted_by_key(|cell| cell.1) && drawn > 0,
                    "{row}: one part of it is not drawn: {inner:?}"
                );
                let from = inner[inner.len() - drawn].0;
                assert!(
                    (33.0..=33.0 + 9.0).contains(&from),
                    "{row}: the top is drawn from the first cell clear of the ink: {from}"
                );
            }
        }
        if !row.starts_with("empty") {
            for side in [1, 2, 3] {
                assert!(
                    lines[side].cells.iter().all(|cell| cell.drawn),
                    "{row}: side {side} is drawn"
                );
            }
        }
    }
}

/// **A cell left alone between two undrawn ones is not drawn**
/// (third-round ruling 3 on #249): it would read as a speck, not as part
/// of a frame. On an outline 96 by 96 of cells 8 wide and rows 16 high,
/// its left corners' arms reaching to 4 along the edges and to 8 down the
/// side, row by row: the ink on its top edge or its left side, and which
/// cells of that line are left — of the edge's, corners among them, or the
/// side's rows.
///
/// - **lone**: ink on both sides of one free cell of the top edge — it
///   stays undrawn, and the corners, each with ink beside it, are drawn;
/// - **two**: room for two between the inks — both are drawn;
/// - **beside a corner**: a cell with only the drawn corner beside it is
///   drawn; with ink on that corner too, it is not;
/// - **a side's**: the same of a side's rows, its corners being its end
///   rows' neighbors;
/// - **with no corners**, on a frame too long and flat for them: the same
///   of an edge's cells, and its end cell, with one neighbor, is drawn.
///
/// Controls, seen red: the lone cells kept, which drew cell 6 of the first
/// row's edge between eleven undrawn ones; a side's end rows taken to have
/// no neighbor beyond them, which dropped the row beside its corner; and
/// the lone cells kept where there are no corners.
#[test]
fn test_a_cell_alone_between_undrawn_ones_is_not_drawn() {
    use crate::application::view::frames::THIN;
    use crate::application::view::outline::{lay, Strokes};
    let strokes = Strokes {
        origin: glam::Vec2::ZERO,
        top: 0.0,
        bottom: 96.0,
        left: 0.0,
        right: 96.0,
    };
    let along = |from: f32, to: f32| rect(from, -2.0, to, 2.0);
    let down = |from: f32, to: f32| rect(-2.0, from, 2.0, to);
    let rows: [(&str, usize, Vec<Rect>, Vec<usize>); 8] = [
        ("lone", 0, vec![along(5.0, 43.0), along(53.0, 91.0)], vec![0, 12]),
        (
            "two",
            0,
            vec![along(5.0, 43.0), along(61.0, 91.0)],
            vec![0, 6, 7, 12],
        ),
        ("beside a corner", 0, vec![along(13.0, 91.0)], vec![0, 1, 12]),
        (
            "beside an undrawn corner",
            0,
            vec![along(-2.0, 2.0), along(13.0, 91.0)],
            vec![12],
        ),
        (
            "a side's lone",
            2,
            vec![down(9.0, 39.0), down(57.0, 87.0)],
            vec![],
        ),
        (
            "a side's two",
            2,
            vec![down(9.0, 39.0), down(73.0, 87.0)],
            vec![2, 3],
        ),
        ("a side's, beside a corner", 2, vec![down(25.0, 87.0)], vec![0]),
        (
            "a side's, beside an undrawn corner",
            2,
            vec![down(1.0, 2.0), down(25.0, 87.0)],
            vec![],
        ),
    ];
    for (row, side, inks, want) in rows {
        let line = &lay(&strokes, &round_model(), &THIN, &inks)[side];
        assert_eq!(line.size, 14.0, "precondition: laid at the model's size");
        let drawn: Vec<usize> = (0..line.cells.len()).filter(|&k| line.cells[k].drawn).collect();
        assert_eq!(drawn, want, "{row}, of {} cells", line.cells.len());
    }
    let flat = Strokes {
        origin: glam::Vec2::ZERO,
        top: 0.0,
        bottom: 20.0,
        left: 0.0,
        right: 100_000.0,
    };
    let inks = [along(110.0, 480.0), along(600.0, 99_990.0)];
    let edge = &lay(&flat, &round_model(), &THIN, &inks)[0];
    assert!(
        edge.cells.iter().all(|cell| cell.glyph == THIN.horizontal),
        "precondition: no corners"
    );
    let drawn: Vec<usize> = (0..edge.cells.len()).filter(|&k| edge.cells[k].drawn).collect();
    assert_eq!(drawn, [0], "with no corners, of {} cells", edge.cells.len());
}

/// The boxes the letters of `section` ink, on the canvas: read from the run
/// the section layer draws, not by what the frames read them with.
fn drawn_letters(view: &MapView, section: NodeId) -> Vec<Rect> {
    use baumhard::gfx_structs::run::RunShape;
    let mut fonts = baumhard::font::fonts::FontSystemLease::new("test");
    let mut swash = glyphon::SwashCache::new();
    let mut inks = Vec::new();
    for (layer, glyph) in view.projector().glyphs_of(section) {
        let arena = view.layers().tree(layer).arena();
        let Some(run) = arena[glyph].get().glyph_run() else { continue };
        let RunShape::Box(shaped) = run.shaped() else { continue };
        for line in shaped.buffer.layout_runs() {
            let pen = run.origin() + glam::Vec2::new(0.0, line.line_y);
            for glyph in line.glyphs {
                let ink = baumhard::font::fonts::glyph_outline_ink(fonts.fonts(), &mut swash, glyph);
                if let Some((lo, hi)) = ink {
                    inks.push(Rect::new(pen + glam::Vec2::new(glyph.x, 0.0) + lo, hi - lo));
                }
            }
        }
    }
    inks
}

/// The box the letters of node 1's `k`th section ink, on the canvas.
fn letters_of(view: &MapView, doc: &MindMapDocument, k: usize) -> Rect {
    let section = children_of_kind(doc.doc(), node(doc, 1), DocKind::Section)
        .nth(k)
        .expect("the section");
    drawn_letters(view, section)
        .into_iter()
        .reduce(|a, b| a.union(&b))
        .expect("letters")
}

/// One glyph of an outline as the renderer draws it: which of its run's
/// glyphs it is, the box of its ink, and whether it is drawn at all.
struct Inked {
    /// The box of its outline's ink, on the canvas.
    ink: Rect,
    /// Whether its fade leaves it visible.
    drawn: bool,
}

/// The glyphs of an outline's `run`, inked from the font — not from the
/// outline's own model of its strokes — at `offsets` and faded by `fades`,
/// each empty where nothing is overridden.
fn inked(
    run: &baumhard::gfx_structs::run::GlyphRunData,
    offsets: &[glam::Vec2],
    fades: &[f32],
    fonts: &mut baumhard::font::fonts::FontSystemLease,
) -> Vec<Inked> {
    use baumhard::gfx_structs::run::RunShape;
    let mut swash = glyphon::SwashCache::new();
    let RunShape::Box(shaped) = run.shaped() else { panic!("an outline's run is a box run") };
    let mut out = Vec::new();
    for line in shaped.buffer.layout_runs() {
        for glyph in line.glyphs {
            let k = out.len();
            let (lo, hi) = baumhard::font::fonts::glyph_outline_ink(fonts.fonts(), &mut swash, glyph)
                .expect("a box-drawing glyph has ink");
            let pen = run.origin()
                + glam::Vec2::new(glyph.x, line.line_y)
                + offsets.get(k).copied().unwrap_or_default();
            out.push(Inked {
                ink: Rect::new(pen + lo, hi - lo),
                drawn: fades.get(k).is_none_or(|&fade| fade > 0.0),
            });
        }
    }
    out
}

/// The strokes of an outline's line of `glyphs`, a box each with whether
/// it is drawn: a cell's whole ink, and of the corners — the two end
/// glyphs of the top edge (`edge` 0) or the bottom one (1) — the arm along
/// the edge and the arm to the side, `thick` wide each: the box round both
/// holds the empty quarter between them.
fn strokes_of(glyphs: &[Inked], edge: Option<usize>, thick: f32) -> Vec<(Rect, bool)> {
    let mut out = Vec::new();
    for (k, glyph) in glyphs.iter().enumerate() {
        let (lo, hi) = (glyph.ink.origin, glyph.ink.max());
        let Some(edge) = edge.filter(|_| k == 0 || k + 1 == glyphs.len()) else {
            out.push((glyph.ink, glyph.drawn));
            continue;
        };
        let level = if edge == 0 {
            rect(lo.x, lo.y, hi.x, lo.y + thick)
        } else {
            rect(lo.x, hi.y - thick, hi.x, hi.y)
        };
        let upright = if k == 0 {
            rect(lo.x, lo.y, lo.x + thick, hi.y)
        } else {
            rect(hi.x - thick, lo.y, hi.x, hi.y)
        };
        out.extend([(level, glyph.drawn), (upright, glyph.drawn)]);
    }
    out
}

/// Hold every frame of `at` — the node edited, whose frames `view` shows —
/// to what it keeps clear of: `inks`, the boxes its rings' and all its
/// sections' letters ink. Of every glyph the chrome holds for a frame,
/// inked here from the font:
///
/// - one that is drawn touches none of them, corners by their arms;
/// - one that is not would have — its ink, or a corner's arm, comes within
///   about half a stroke's width of one, as far as a cell's stroke is taken
///   to reach past its ends — or stands alone between two such.
///
/// Returns how many are not drawn.
fn hold_frames_clear(view: &MapView, inks: &[Rect], at: &str) -> usize {
    use crate::application::view::frames::{HEAVY, THIN};
    // Inked under the lease and asserted once it is given back.
    let frames: Vec<([Vec<Inked>; 4], bool)> = {
        let mut fonts = baumhard::font::fonts::FontSystemLease::new("test");
        let shown = view.frames().shown().iter();
        let slots = view.frames().runs().iter().zip(shown);
        slots
            .filter_map(|(slot, shown)| Some((slot, shown.as_ref()?)))
            .map(|(slot, shown)| {
                let glyphs = slot.map(|id| {
                    let run = view.chrome().arena()[id].get().glyph_run().expect("a run");
                    let over = run.overrides();
                    inked(run, over.offset(), over.fade(), &mut fonts)
                });
                let first = shown.lines[0].cells[0].glyph;
                (glyphs, ![THIN.horizontal, HEAVY.horizontal].contains(&first))
            })
            .collect()
    };
    let mut undrawn = 0;
    for (k, (all, cornered)) in frames.iter().enumerate() {
        let at = format!("{at}, frame {k}");
        // An edge's stroke's thickness, which no upright's exceeds.
        let thick = all[0][1].ink.size.y;
        let crowded = |stroke: Rect| {
            let (lo, hi, by) = (stroke.origin, stroke.max(), thick * 0.6);
            let near = rect(lo.x - by, lo.y - by, hi.x + by, hi.y + by);
            inks.iter().any(|ink| crosses(near, *ink))
        };
        for (side, glyphs) in all.iter().enumerate() {
            let edge = (side < 2 && *cornered).then_some(side);
            for (stroke, drawn) in strokes_of(glyphs, edge, thick) {
                let ink = inks.iter().find(|ink| crosses(stroke, **ink));
                assert!(
                    !drawn || ink.is_none(),
                    "{at}: side {side} crosses a letter: {stroke:?}, {ink:?}"
                );
            }
            // Whether the glyph beside `k`, or the corner beside a side's
            // end row, is drawn; past a line with no corners there is none
            // to miss.
            let corner = |edge: usize| {
                let ends = &all[edge];
                ends[if side == 2 { 0 } else { ends.len() - 1 }].drawn
            };
            let beside = |k: Option<usize>, edge: usize| match k.and_then(|k| glyphs.get(k)) {
                Some(glyph) => glyph.drawn,
                None => !cornered || (side >= 2 && corner(edge)),
            };
            for (k, glyph) in glyphs.iter().enumerate() {
                let alone = !beside(k.checked_sub(1), 0) && !beside(Some(k + 1), 1);
                let is_corner = edge.is_some() && (k == 0 || k + 1 == glyphs.len());
                if glyph.drawn {
                    assert!(!alone || is_corner, "{at}: glyph {k} of side {side} is alone");
                    continue;
                }
                undrawn += 1;
                let over = if is_corner {
                    let arms = strokes_of(glyphs, edge, thick);
                    let first = if k == 0 { 0 } else { arms.len() - 2 };
                    arms[first..first + 2].iter().any(|arm| crowded(arm.0))
                } else {
                    crowded(glyph.ink)
                };
                let between = || {
                    let mut beside = [k.checked_sub(1), Some(k + 1)]
                        .into_iter()
                        .flatten()
                        .filter_map(|k| glyphs.get(k));
                    alone && !is_corner && beside.all(|glyph| crowded(glyph.ink))
                };
                assert!(
                    over || between(),
                    "{at}: glyph {k} of side {side} is undrawn though there was room: {:?}",
                    glyph.ink
                );
            }
        }
    }
    undrawn
}

/// The boxes the letters of every section of `at` ink, on the canvas.
fn sections_inks(view: &MapView, doc: &MindMapDocument, at: NodeId) -> Vec<Rect> {
    children_of_kind(doc.doc(), at, DocKind::Section)
        .flat_map(|section| drawn_letters(view, section))
        .collect()
}

/// **A NodeEdit frame never crosses its node's ring, and draws all it has
/// room for** (rulings on #249), on a sharp rectangle, a rounded one and an
/// ellipse ([`frames_fixture`]), thin and with each section focused: every
/// glyph of every frame [clear](hold_frames_clear) of the ring's ink and of
/// all the sections' letters, or undrawn for one of them.
///
/// Precondition: on the rounded rectangle or the ellipse some glyph is not
/// drawn, so the rule has something to hold: there a section's corners
/// stick out past the outline.
///
/// Control, seen red: every cell drawn. No corner here meets the ring by its
/// arm down the side alone; that control is
/// [`test_section_frames_cross_no_letter_of_another_section`]'s.
#[test]
fn test_section_frames_never_cross_their_rings_ink() {
    use crate::application::view::frames::ring_inks;
    let mut doc = frames_fixture();
    let mut view = MapView::for_test(&doc);
    let mut undrawn = [0; 3];
    for ident in 1..=3 {
        let a = node(&doc, ident);
        doc.selection.clear();
        view.follow_node_edit(&InteractionMode::NodeEdit { node: a });
        let sections: Vec<NodeId> = children_of_kind(doc.doc(), a, DocKind::Section).collect();
        for focus in [None, Some(0), Some(1), Some(2)] {
            if let Some(k) = focus {
                doc.selection.select_only(sections[k]);
            }
            view.sync_for_test(&mut doc).expect("the frames are drawn");
            let mut inks = ring_inks(doc.doc(), view.projector(), a);
            assert!(!inks.is_empty(), "precondition: the ring inks");
            assert_eq!(view.frames().runs().len(), 3, "one per section");
            inks.extend(sections_inks(&view, &doc, a));
            let at = format!("node {ident}, focus {focus:?}");
            undrawn[ident as usize - 1] += hold_frames_clear(&view, &inks, &at);
        }
    }
    assert_eq!(undrawn[0], 0, "a sharp outline leaves room for every side");
    assert!(
        undrawn[1] + undrawn[2] > 0,
        "precondition: a section's corner sticks out past a rounded outline"
    );
}

/// A map of one node whose sections are `sections`: each its text, its
/// size, its offset and its least width.
fn sections_map(sections: &[(&str, f32, [f32; 2], f32)]) -> MindMapDocument {
    let sections: Vec<serde_json::Value> = sections
        .iter()
        .map(|(text, size, offset, width)| {
            serde_json::json!({
                "offset": offset,
                "min_size": [width, 0.0],
                "spans": [{"text": text, "size": size}],
            })
        })
        .collect();
    let node = serde_json::json!({"id": 1, "position": [0.0, 0.0], "sections": sections});
    let map = serde_json::json!({"format": 1, "name": "sections", "nodes": [node]}).to_string();
    MindMapDocument::from_json_str(&map, None, baumhard::document::writer::DEFAULT_HISTORY_LIMIT)
        .expect("the map loads")
}

/// **A frame crosses no letter of any of its node's sections**
/// (seventh-round ruling on #249), whichever is focused, or none: every
/// glyph of every frame [clear](hold_frames_clear) of all their letters, or
/// undrawn for one of them, on
///
/// - **stacked**: two sections with no gap between their boxes, descenders
///   above capitals, at 14 and at 24 pt, and three — there is room between
///   the letters, so every glyph is drawn;
/// - **beside**: two whose boxes touch side by side, at 14 and at 24 pt;
/// - **across**: two that overlap in part — letters win, and some glyph is
///   not drawn;
/// - **lines**: one of three lines, the frame of another running over its
///   second and its third;
/// - **grown**: two stacked, 100,000 units wide, whose strokes are thicker
///   than the space between the letters — only what lies over a letter is
///   not drawn, of the wide edges' thousand cells no more than a few, and
///   the cells over the wide gap in a line are drawn.
///
/// Controls, seen red: the other sections' letters not among the inks (the
/// code this replaced), on the first row, or among those a frame is placed
/// by and not those it is laid among, on the fourth; the section's own not
/// among the latter, on the eighth; the first line's letters alone read, on
/// the seventh; one box round a section's letters in
/// their place, another's or its own, which left the cells over the wide gap
/// undrawn; and the corners checked by the arm along their edge alone, on the
/// sixth.
#[test]
fn test_section_frames_cross_no_letter_of_another_section() {
    let wide = 100_000.0;
    let gap = format!("gypsy{}gypsy", " ".repeat(400));
    let gap = gap.as_str();
    let rows: [(&str, MindMapDocument, Option<bool>); 10] = [
        (
            "stacked, 14 pt",
            sections_map(&[("gypsy", 14.0, [0.0, 0.0], 0.0), ("HEAD", 14.0, [0.0, 16.8], 0.0)]),
            Some(true),
        ),
        (
            "stacked, 24 pt",
            sections_map(&[("gypsy", 24.0, [0.0, 0.0], 0.0), ("HEAD", 24.0, [0.0, 28.8], 0.0)]),
            Some(true),
        ),
        (
            "three stacked",
            sections_map(&[
                ("gypsy", 14.0, [0.0, 0.0], 0.0),
                ("HEAD", 14.0, [0.0, 16.8], 0.0),
                ("gypsy", 14.0, [0.0, 33.6], 0.0),
            ]),
            Some(true),
        ),
        (
            "beside, 14 pt",
            sections_map(&[
                ("HEAD", 14.0, [0.0, 0.0], 40.0),
                ("gypsy", 14.0, [40.0, 0.0], 0.0),
            ]),
            None,
        ),
        (
            "beside, 24 pt",
            sections_map(&[
                ("HEAD", 24.0, [0.0, 0.0], 68.0),
                ("gypsy", 24.0, [68.0, 0.0], 0.0),
            ]),
            None,
        ),
        (
            "across, 14 pt",
            sections_map(&[
                ("gypsy gypsy", 14.0, [0.0, 0.0], 0.0),
                ("HEAD HEAD", 14.0, [30.0, 9.0], 0.0),
            ]),
            Some(false),
        ),
        (
            "lines, 14 pt",
            sections_map(&[
                ("gypsy\ngypsy\ngypsy", 14.0, [0.0, 0.0], 0.0),
                ("HEAD", 14.0, [25.0, 33.6], 0.0),
            ]),
            Some(false),
        ),
        (
            "grown, 14 pt",
            sections_map(&[
                ("gypsy", 14.0, [0.0, 0.0], wide),
                ("HEAD", 14.0, [0.0, 16.8], wide),
            ]),
            Some(false),
        ),
        (
            "grown, 24 pt",
            sections_map(&[
                ("gypsy", 24.0, [0.0, 0.0], wide),
                ("HEAD", 24.0, [0.0, 28.8], wide),
            ]),
            Some(false),
        ),
        (
            "grown, a gap",
            sections_map(&[(gap, 14.0, [0.0, 0.0], wide), ("HEAD", 14.0, [0.0, 16.8], wide)]),
            Some(false),
        ),
    ];
    for (row, mut doc, whole) in rows {
        let mut view = MapView::for_test(&doc);
        let a = node(&doc, 1);
        view.follow_node_edit(&InteractionMode::NodeEdit { node: a });
        let sections: Vec<NodeId> = children_of_kind(doc.doc(), a, DocKind::Section).collect();
        for focus in std::iter::once(None).chain((0..sections.len()).map(Some)) {
            if let Some(k) = focus {
                doc.selection.select_only(sections[k]);
            }
            view.sync_for_test(&mut doc).expect("the frames are drawn");
            let inks = sections_inks(&view, &doc, a);
            let undrawn = hold_frames_clear(&view, &inks, &format!("{row}, focus {focus:?}"));
            if let Some(whole) = whole {
                assert_eq!(undrawn == 0, whole, "{row}, focus {focus:?}: {undrawn} undrawn");
            }
            assert!(
                !row.starts_with("grown") || undrawn < 40,
                "{row}, focus {focus:?}: {undrawn} undrawn"
            );
        }
    }
}

/// **A section too far off changes nothing of a frame, and is left out**
/// (#249): a frame given only the sections within
/// [`reach_of`](crate::application::view::outline::reach_of) its box is the
/// frame given them all, cell for cell — on boxes as large as a line and up
/// to 1e6 units along either side and both, whose glyphs grow as much,
/// thin and heavy, with the letter of another section on each side of the
/// box and at each corner, from right on it to twice that reach off it.
///
/// Preconditions: at each size some letter within the reach changes the
/// frame, and one past it is left out.
///
/// Control, seen red: the reach of glyphs that do not grow.
#[test]
fn test_a_section_out_of_reach_changes_nothing_of_a_frame() {
    use crate::application::view::frames::{framed, gather, Lettered, HEAVY, THIN};
    use crate::application::view::outline::{reach_of, StrokeModel};
    let mut fonts = baumhard::font::fonts::FontSystemLease::new("test");
    let models = [&THIN, &HEAVY].map(|style| StrokeModel::of(style, &mut fonts));
    drop(fonts);
    let letter = glam::Vec2::new(7.0, 10.0);
    let long = [17.0, 1e4, 1e5, 1e6];
    let boxes = long
        .into_iter()
        .flat_map(|long| [(long, 17.0), (40.0, long), (long, long)]);
    for (w, h) in boxes {
        let size = glam::Vec2::new(w, h);
        for (focused, model) in [(false, &models[0]), (true, &models[1])] {
            let reach = reach_of(size, model);
            let (mut changed, mut skipped) = (false, false);
            // The frame of the box with letters of its own, and, `at` from
            // its top left, a section of one letter.
            let frame = |at: Option<glam::Vec2>, reach: f32| {
                let own = rect(1.0, 4.0, 12.0, 14.0);
                let mut drawn = vec![Lettered::new(Rect::new(glam::Vec2::ZERO, size), vec![own])];
                drawn.extend(at.map(|at| {
                    let inked = Rect::new(glam::Vec2::ZERO, letter);
                    Lettered::new(Rect::new(at, letter), vec![inked])
                }));
                let mut near = Vec::new();
                gather(&mut near, &drawn, 0, reach);
                let left_out = near.is_empty();
                (framed(&drawn[0], &mut near, model, focused), left_out)
            };
            let alone = frame(None, reach).0;
            for step in 0..=80 {
                let off = reach * step as f32 / 40.0;
                // Beyond each edge at its start and its middle, and beyond
                // two corners.
                let (before, after) = (-letter - off, size + off);
                let spots = [
                    (2.0, before.y),
                    (w * 0.5, before.y),
                    (2.0, after.y),
                    (w * 0.5, after.y),
                    (before.x, 2.0),
                    (before.x, h * 0.5),
                    (after.x, 2.0),
                    (after.x, h * 0.5),
                    (before.x, before.y),
                    (after.x, after.y),
                ];
                for (x, y) in spots {
                    let at = Some(glam::Vec2::new(x, y));
                    let (with, left_out) = frame(at, reach);
                    let (all, _) = frame(at, f32::INFINITY);
                    assert_eq!(with, all, "{w}x{h}, focused {focused}: a letter at {x}, {y}");
                    changed |= all != alone;
                    skipped |= left_out;
                }
            }
            assert!(
                changed && skipped,
                "precondition: {w}x{h}: one changes it {changed}, one is left out {skipped}"
            );
        }
    }
}

/// **A frame is given the letters of the sections near it only** (#249): on
/// a node of 40 sections of 50 letters, stacked, all the frames together are
/// given no more than four sections' letters each, two above and two below.
///
/// Control, seen red: every other section's gathered (the code this
/// replaced), 39 for each.
#[test]
fn test_a_frame_is_given_the_letters_near_it_only() {
    let text = "garden".repeat(9)[..50].to_string();
    let sections: Vec<_> = (0..40)
        .map(|k| (text.as_str(), 14.0, [0.0, k as f32 * 16.8], 0.0))
        .collect();
    let mut doc = sections_map(&sections);
    let mut view = MapView::for_test(&doc);
    view.follow_node_edit(&InteractionMode::NodeEdit { node: node(&doc, 1) });
    view.sync_for_test(&mut doc).expect("the frames are drawn");
    let given = view.frames().gathered;
    assert!(
        (39 * 2 * 50..=40 * 4 * 50).contains(&given),
        "{given} inks for 40 frames"
    );
}

/// **A frame follows the letters it keeps clear of** (seventh-round ruling
/// 3 on #249): in a fixed-width face, X Typewriter's, a `g` typed over an
/// `a` leaves the text's box as it was and inks a descender. Typed into the
/// upper of two sections it moves a frame to where a view that never showed
/// the `a` has it: its neighbor's, whose top stroke stands between the two
/// lines, and, with the lines so near that its bottom stroke hugs its own
/// letters, its own.
///
/// Control, seen red: the frames looked at again only where the projector
/// says geometry moved (the code this replaced), which left both as they
/// stood round the `a`.
#[test]
fn test_section_frames_follow_a_letter_typed_over_one_as_wide() {
    for (whose, k, below) in [("its own", 0, 9.0), ("its neighbor's", 1, 13.0)] {
        let map = format!(
            r#"{{"format":1,"name":"g","nodes":[{{"id":1,"position":[0.0,0.0],"sections":[{{"spans":[{{"text":"aa","font":"X Typewriter","size":14.0}}]}},{{"offset":[0.0,{below:.1}],"spans":[{{"text":"aa","font":"X Typewriter","size":14.0}}]}}]}}]}}"#
        );
        let mut doc =
            MindMapDocument::from_json_str(&map, None, baumhard::document::writer::DEFAULT_HISTORY_LIMIT)
                .expect("the map loads");
        let mut view = MapView::for_test(&doc);
        let a = node(&doc, 1);
        let upper = child(&doc, a, DocKind::Section);
        let mode = InteractionMode::NodeEdit { node: a };
        let mut editor = TextEditor::Open(Box::new(
            TextSession::open(&mut doc, upper, false, false).expect("opens"),
        ));
        view.follow_node_edit(&mode);
        view.follow_editor(text_focus(&editor));
        view.sync_for_test(&mut doc).expect("the frames are drawn");
        let text_box = |view: &MapView| {
            let (_, shaped) = view.projector().section_box(upper).expect("drawn");
            shaped.text_box()
        };
        let shown = |view: &MapView| view.frames().shown().to_vec();
        let (boxed, stood) = (text_box(&view), shown(&view));
        let inked = letters_of(&view, &doc, 0);

        let session = editor.session_mut().expect("open");
        session.apply_action(&crate::application::keybinds::Action::TextEditDeleteBack);
        session.type_key(None, &Key::Character(SmolStr::new("g")));
        assert!(session.stage(&mut doc));
        view.follow_editor(text_focus(&editor));
        view.sync_for_test(&mut doc).expect("typed");
        assert_eq!(
            text_box(&view),
            boxed,
            "precondition: the text's box is as it was"
        );
        let typed = letters_of(&view, &doc, 0);
        assert!(
            typed.max().y > inked.max().y + 1.0,
            "precondition: a descender: {inked:?}, {typed:?}"
        );

        let mut fresh = MapView::for_test(&doc);
        fresh.follow_node_edit(&mode);
        fresh.follow_editor(text_focus(&editor));
        fresh.sync_for_test(&mut doc);
        let (now, want) = (shown(&view), shown(&fresh));
        assert_ne!(stood[k], want[k], "precondition: the `g` moves {whose} frame");
        assert_eq!(now[k], want[k], "{whose} frame follows the `g`");
    }
}

/// **A section's emoji are its own letters** (third-round ruling 4 on
/// #249): a bitmap emoji has no outline and is drawn all the same, so the
/// box of a section's ink holds its cell, as a ring's emoji's ink is its
/// cell — alone, where the section would otherwise read as one with no
/// letters, and before a word, whose letters begin past it. The emoji is
/// the one the compiled faces hold.
///
/// Control, seen red: the outlines alone read
/// (`baumhard::font::fonts::glyph_outline_ink`, the code this replaced) —
/// no ink at all for the first section, and the second's from its `r` on.
#[test]
fn test_a_sections_emoji_are_its_letters() {
    use crate::application::view::frames::{letter_inks, place};
    let doc = MindMapDocument::from_json_str(
        r#"{"format":1,"name":"e","nodes":[{"id":1,"position":[0.0,0.0],"sections":[{"spans":[{"text":"🌸🌸"}]},{"offset":[0.0,60.0],"spans":[{"text":"🌸 rose"}]}]}]}"#,
        None,
        baumhard::document::writer::DEFAULT_HISTORY_LIMIT,
    )
    .expect("the map loads");
    let view = MapView::for_test(&doc);
    let sections: Vec<NodeId> = children_of_kind(doc.doc(), node(&doc, 1), DocKind::Section).collect();
    // Read under the lease and asserted once it is given back.
    let read: Vec<(Rect, Option<Rect>, f32, bool)> = {
        let mut fonts = baumhard::font::fonts::FontSystemLease::new("test");
        let mut swash = glyphon::SwashCache::new();
        sections
            .iter()
            .map(|&section| {
                let (_, shaped) = view.projector().section_box(section).expect("drawn");
                let line = shaped.buffer.layout_runs().next().expect("a line");
                let glyph = &line.glyphs[0];
                let outlined =
                    baumhard::font::fonts::glyph_outline_ink(fonts.fonts(), &mut swash, glyph).is_some();
                let cell = Rect::new(
                    glam::Vec2::new(glyph.x, line.line_top),
                    glam::Vec2::new(glyph.w, line.line_height),
                );
                let end = line.glyphs.last().map_or(0.0, |last| last.x + last.w);
                let ink = letter_inks(view.projector(), section, &mut fonts, &mut swash)
                    .into_iter()
                    .reduce(|a, b| a.union(&b));
                (cell, ink, end, outlined)
            })
            .collect()
    };
    let model = round_model();
    for (k, (cell, ink, end, outlined)) in read.into_iter().enumerate() {
        assert!(!outlined, "precondition: the emoji has no outline");
        let ink = ink.unwrap_or_else(|| panic!("section {k} draws its emoji"));
        assert!(
            (ink.origin - cell.origin).abs().max_element() < 0.01 && ink.max().y >= cell.max().y - 0.01,
            "section {k}: its ink {ink:?} begins with its emoji's cell {cell:?}"
        );
        assert!(
            ink.max().x > end - 3.0,
            "section {k}: and ends with its last letter"
        );
        // A ring's ink over the section's left edge: the stroke that hugs
        // stays clear of the emoji.
        let section = Rect::new(glam::Vec2::ZERO, glam::Vec2::new(end, cell.size.y));
        let reaching = rect(-20.0, 0.0, 6.0, cell.size.y);
        let strokes = place(section, Some(ink), &[reaching], &model);
        assert!(
            strokes.left + model.v_half <= ink.origin.x,
            "section {k}: the left stroke keeps off its emoji: {strokes:?}, {ink:?}"
        );
    }
}

/// **A frame keeps every side the ring's letters leave it room for**
/// (second-round ruling 1 on #249): on [`frames_fixture`]'s sharp node the
/// ring's cells reach units into its section boxes and its letters hardly
/// at all, so every cell of all four sides of all three frames is drawn,
/// thin and heavy.
///
/// Control, seen red: `Projector::ring_inks` answering each letter's cell,
/// advance by line height — the fallback this replaced.
#[test]
fn test_section_frames_keep_the_sides_real_ink_leaves_room_for() {
    let mut doc = frames_fixture();
    let mut view = MapView::for_test(&doc);
    let a = node(&doc, 1);
    view.follow_node_edit(&InteractionMode::NodeEdit { node: a });
    let sections: Vec<NodeId> = children_of_kind(doc.doc(), a, DocKind::Section).collect();
    assert_eq!(sections.len(), 3, "precondition: three frames");
    for focus in [None, Some(0), Some(1), Some(2)] {
        if let Some(k) = focus {
            doc.selection.select_only(sections[k]);
        }
        view.sync_for_test(&mut doc).expect("the frames are drawn");
        for (k, frame) in view.frames().shown().iter().flatten().enumerate() {
            for (side, line) in frame.lines.iter().enumerate() {
                assert!(
                    !line.cells.is_empty(),
                    "section {k}, side {side}, focus {focus:?}"
                );
                assert!(
                    line.cells.iter().all(|cell| cell.drawn),
                    "section {k}, side {side}, focus {focus:?}: {line:?}"
                );
            }
        }
    }
}

/// **The section frames outline a node of several sections, the focused
/// one heavy**, and follow the node and the focus; a pass that changed
/// nothing writes none; a node of one section has none, as on `main`.
#[test]
fn test_section_frames_outline_a_node_of_several_sections() {
    let mut doc = text_fixture();
    let mut view = MapView::for_test(&doc);
    let a = node(&doc, 1);
    view.follow_node_edit(&InteractionMode::NodeEdit { node: a });
    let entered = view.sync_for_test(&mut doc).expect("the frames are drawn");
    assert!(!entered.chrome.is_empty());
    let shown = |view: &MapView| view.frames().shown().iter().filter(|f| f.is_some()).count();
    assert_eq!(shown(&view), 2, "one per section");
    assert!(view.frames().shown().iter().flatten().all(|frame| !frame.focused));

    let second = children_of_kind(doc.doc(), a, DocKind::Section)
        .nth(1)
        .expect("two sections");
    doc.selection.select_only(second);
    view.sync_for_test(&mut doc).expect("the focus moved");
    assert_eq!(
        view.frames().shown()[1].as_ref().map(|frame| frame.focused),
        Some(true),
        "the selected one is heavy"
    );
    assert!(view.sync_for_test(&mut doc).is_none(), "a pan writes no frame");

    view.follow_node_edit(&InteractionMode::NodeEdit { node: node(&doc, 3) });
    view.sync_for_test(&mut doc).expect("the frames are hidden");
    assert_eq!(shown(&view), 0, "a node of one section has none");
    assert_eq!(view.frames().slots(), 2, "the pool keeps its slots");
}

/// **An editor's selected range is tinted, and the selection tint stands
/// down on what is edited**: a shift-select colors exactly its glyphs of
/// the section's run; the node the selection names is no target while
/// its section is edited. Control: with no anchor no range is stamped, and
/// once the editor closes the selection tint is back.
#[test]
fn test_the_editors_range_is_tinted_and_the_selection_stands_down() {
    let mut doc = text_fixture();
    let mut view = MapView::for_test(&doc);
    let a = node(&doc, 1);
    let section = child(&doc, a, DocKind::Section);
    doc.selection.select_only(a);
    view.sync_for_test(&mut doc).expect("selected");
    assert!(view.highlighted().contains(&a), "precondition: a is tinted");

    let focus = |anchor| EditorFocus {
        owner: section,
        host: a,
        caret: 3,
        anchor,
    };
    view.follow_editor(Some(focus(None)));
    view.sync_for_test(&mut doc).expect("the editor opened");
    assert!(
        !view.highlighted().contains(&a),
        "the selection tint stands down on what is edited"
    );
    assert!(
        view.range_tint().stamped().is_none(),
        "control: no anchor, no range"
    );

    view.follow_editor(Some(focus(Some(1))));
    view.sync_for_test(&mut doc).expect("a range");
    let (layer, glyph, range) = view
        .range_tint()
        .stamped()
        .cloned()
        .expect("the range is stamped");
    assert_eq!(range, 1..3, "graphemes 1..3 of `Headline` are its glyphs 1..3");
    let run = view
        .layers()
        .tree(layer)
        .get(glyph)
        .and_then(|n| n.get().glyph_run())
        .expect("a run");
    let colors = run.overrides().color();
    assert_eq!(colors[1..3], [Some(SELECTION_HIGHLIGHT); 2]);
    assert_eq!((colors[0], colors[3]), (None, None), "exactly the range");

    view.follow_editor(None);
    view.sync_for_test(&mut doc).expect("the editor closed");
    assert!(view.highlighted().contains(&a), "control: the tint is back");
    assert!(view.range_tint().stamped().is_none());
}

/// **The caret and the range are read from the owner's own run** — for a
/// ring, a unit of its own, and for what is a slot of its path's unit:
/// a connector's content, its cap and its label, a far line's label. At each owner the caret before its first
/// grapheme and after its last are drawn apart, a range of two graphemes
/// of a longer owner covers glyphs, and no two owners put the caret before
/// their first grapheme in one place (a sibling slot's run is not the
/// owner's).
///
/// Control, seen red: looking the run up by the owner's id alone
/// (`Projector::glyphs_of(owner)`, the code this replaced) finds no run for
/// a label or a cap, so the caret falls back to where the
/// owner is drawn whatever the caret is, and the range covers nothing.
#[test]
fn test_the_caret_and_range_are_read_from_each_owners_own_run() {
    use crate::application::view::caret::{caret_place, range_glyphs};
    let doc = text_fixture();
    let view = MapView::for_test(&doc);
    let (a, b) = (node(&doc, 1), node(&doc, 2));
    let connector = child(&doc, b, DocKind::Connector);
    let far = children_of_kind(doc.doc(), a, DocKind::Link)
        .nth(1)
        .expect("node 1's second link is a far line");
    let owners = [
        (
            "the ring",
            child(&doc, child(&doc, a, DocKind::Frame), DocKind::Ring),
            15,
        ),
        ("the connector's content", connector, 1),
        ("the connector's cap", child(&doc, connector, DocKind::CapEnd), 1),
        ("the connector's label", child(&doc, connector, DocKind::Label), 5),
        ("the far line's label", child(&doc, far, DocKind::Label), 3),
    ];
    let mut firsts: Vec<(&str, glam::Vec2)> = Vec::new();
    for (what, owner, len) in owners {
        let place = |caret| {
            caret_place(doc.doc(), view.projector(), view.layers(), owner, caret)
                .unwrap_or_else(|| panic!("{what} is drawn"))
                .0
        };
        let (first, last) = (place(0), place(len));
        assert!(
            first.distance(last) > 0.5,
            "{what}: the caret before and after its text is drawn in one place, {first}"
        );
        if len > 2 {
            assert!(
                range_glyphs(doc.doc(), view.projector(), view.layers(), owner, 0, 2).is_some(),
                "{what}: a range of its text covers glyphs"
            );
        }
        for &(other, at) in &firsts {
            assert!(
                first.distance(at) > 0.5,
                "{what} puts its caret where {other} does, {first}"
            );
        }
        firsts.push((what, first));
    }
}

/// The centers of the clusters `owner`'s path run places, in text order,
/// the first copy's — each with its grapheme index in the owner's one
/// span (an ASCII span: a byte is a grapheme) — and the run's advance.
fn cluster_centers(view: &MapView, owner: NodeId) -> (Vec<(usize, glam::Vec2)>, f32) {
    use baumhard::gfx_structs::run::RunShape;
    let (layer, glyph) = view.projector().glyphs_of(owner)[0];
    let run = view
        .layers()
        .tree(layer)
        .get(glyph)
        .and_then(|n| n.get().glyph_run())
        .expect("a run");
    let RunShape::Path { run: shaped, placed } = run.shaped() else { panic!("a path run") };
    let mut centers: Vec<(usize, glam::Vec2)> = Vec::new();
    for g in &placed.glyphs {
        let metrics = &shaped.glyphs[g.glyph as usize];
        if !metrics.grapheme_start || centers.iter().any(|&(k, _)| k == metrics.bytes.start) {
            continue;
        }
        let center = run.origin() + g.pos + glam::Vec2::new(metrics.advance * 0.5, shaped.line_height * 0.5);
        centers.push((metrics.bytes.start, center));
    }
    centers.sort_by_key(|&(k, _)| k);
    let advance = shaped.glyphs.first().map_or(0.0, |g| g.advance);
    (centers, advance)
}

/// **On a ring's reversed line the caret stays between its neighbors**
/// (review of #399): the fixture's ring lays its second line reversed
/// against its path (the readable rule, D33: along the bottom the path
/// runs left, the text right), and for every `k` the caret before grapheme
/// `k` lies on the segment between the centers of clusters `k - 1` and
/// `k` — which a caret that ran the wrong way along a stretch, or sat
/// between the wrong pair, would not.
///
/// Control, seen red: the centers taken in reverse order.
#[test]
fn test_the_caret_on_a_reversed_ring_line_lies_between_its_neighbors() {
    use crate::application::view::caret::caret_place;
    let doc = text_fixture();
    let view = MapView::for_test(&doc);
    let ring = child(&doc, child(&doc, node(&doc, 1), DocKind::Frame), DocKind::Ring);
    let (centers, _) = cluster_centers(&view, ring);
    assert!(centers.len() > 3, "precondition: the ring places its text");
    // The second line runs over the lower-left half, where the clockwise
    // path runs leftward and up: laid reversed, it still reads left to
    // right and down.
    let middle = view.projector().node_rect(node(&doc, 1)).expect("drawn").center();
    let lower: Vec<glam::Vec2> = centers
        .iter()
        .map(|&(_, c)| c)
        .filter(|c| c.y > middle.y + 1.0)
        .collect();
    assert!(
        lower.windows(2).any(|pair| pair[1].x > pair[0].x + 1.0),
        "precondition: the second line is laid along the bottom, reading right"
    );
    for k in 1..centers.len() {
        let (before, after) = (centers[k - 1].1, centers[k].1);
        let at = caret_place(doc.doc(), view.projector(), view.layers(), ring, centers[k].0)
            .expect("placed")
            .0;
        let off = at.distance(before) + at.distance(after) - before.distance(after);
        assert!(
            off < 0.01,
            "caret {k} is not between clusters {} and {k}: {at}",
            k - 1
        );
    }
}

/// **A caret in a frame's text written right to left stands between its
/// neighbors** (#430), in the verse and in a text with a word written left
/// to right in it, whose letters run back along the ring; and before one
/// Hebrew letter alone it stands to its right, after it to its left.
///
/// Controls, each seen red: the walk stopped at the first grapheme before
/// the last (`g <= prev`), which loses what follows a Latin word; and the
/// lone letter's half step taken to the right.
#[test]
fn test_a_caret_in_right_to_left_ring_text_stands_between_its_neighbors() {
    use crate::application::view::caret::caret_place;
    let ringed = |text: &str, size: [f32; 2], fit: &str| {
        let map = serde_json::json!({"format": 1, "name": "Leftward", "nodes": [{
            "id": 1,
            "position": [0.0, 0.0],
            "min_size": size,
            "sections": [{"spans": [{"text": "a"}]}],
            "frame": {"fit": fit, "rings": [{"size": 0.1, "spans": [{"text": text}]}]}
        }]});
        let loaded = baumhard::document::format::load(&map.to_string()).expect("the map loads");
        MindMapDocument::new(loaded, None, baumhard::document::writer::DEFAULT_HISTORY_LIMIT)
    };
    let ring_of = |doc: &MindMapDocument| child(doc, child(doc, node(doc, 1), DocKind::Frame), DocKind::Ring);
    for (text, fit) in [
        ("בראשית ברא אלהים את השמים", "fit"),
        ("שלום Mandala לכל העולם", "fit"),
        ("שלום Mandala ✦ ", "repeat"),
    ] {
        let doc = ringed(text, [300.0, 180.0], fit);
        let view = MapView::for_test(&doc);
        let ring = ring_of(&doc);
        let (centers, _) = cluster_centers(&view, ring);
        // By letter: a Hebrew one takes two bytes.
        let centers: Vec<(usize, glam::Vec2)> = centers
            .into_iter()
            .map(|(byte, center)| (text[..byte].chars().count(), center))
            .collect();
        assert!(
            centers.len() + 4 > text.chars().count(),
            "precondition: {text:?} is whole"
        );
        for pair in centers.windows(2) {
            let ((_, before), (k, after)) = (pair[0], pair[1]);
            let at = caret_place(doc.doc(), view.projector(), view.layers(), ring, k)
                .expect("placed")
                .0;
            let off = at.distance(before) + at.distance(after) - before.distance(after);
            assert!(
                off < 0.05,
                "{text:?}: caret {k} between {before} and {after}: {at}"
            );
        }
    }
    let doc = ringed("ש", [600.0, 60.0], "repeat");
    let view = MapView::for_test(&doc);
    let ring = ring_of(&doc);
    let mark = view.projector().ring_inks(ring)[0].center();
    let place = |caret| {
        caret_place(doc.doc(), view.projector(), view.layers(), ring, caret)
            .expect("placed")
            .0
    };
    let (before, after) = (place(0), place(1));
    assert!(
        after.x < mark.x && mark.x < before.x,
        "right and left of {mark}: {before} then {after}"
    );
}

/// **On a `Repeat` path the caret stays with the first copy**: the
/// connector's content `─` is laid copy after copy, and the caret after
/// its one grapheme sits half a cell past the first copy, not past the
/// last.
///
/// Control, seen red: without the walk's stop at a repeated grapheme,
/// every copy is a cluster and the caret lands on the last.
#[test]
fn test_the_caret_on_a_repeat_path_stays_with_the_first_copy() {
    use crate::application::view::caret::caret_place;
    use baumhard::gfx_structs::run::RunShape;
    let doc = text_fixture();
    let view = MapView::for_test(&doc);
    let connector = child(&doc, node(&doc, 2), DocKind::Connector);
    let (layer, glyph) = view.projector().glyphs_of(connector)[0];
    let run = view
        .layers()
        .tree(layer)
        .get(glyph)
        .and_then(|n| n.get().glyph_run())
        .expect("a run");
    let RunShape::Path { run: shaped, placed } = run.shaped() else { panic!("a path run") };
    assert!(placed.glyphs.len() > 3, "precondition: the content repeats");
    let advance = shaped.glyphs[placed.glyphs[0].glyph as usize].advance;
    let first =
        run.origin() + placed.glyphs[0].pos + glam::Vec2::new(advance * 0.5, shaped.line_height * 0.5);
    let at = caret_place(doc.doc(), view.projector(), view.layers(), connector, 1)
        .expect("placed")
        .0;
    assert!(
        at.distance(first) <= advance * 0.5 + 0.01,
        "caret 1 is next to the first copy at {first}: {at}"
    );
}

/// **A one-cluster owner's caret steps the way its text reads there**
/// (review of #399): with node 2 moved under node 1 its connector runs
/// down, and the one-glyph cap's carets before and after it sit above and
/// below it, on its column — not beside it.
///
/// Control, seen red: the step taken along `x` whatever the path does.
#[test]
fn test_a_one_cluster_caret_steps_along_a_steep_path() {
    use crate::application::view::caret::caret_place;
    let mut doc = text_fixture();
    let b = node(&doc, 2);
    node_op(&mut doc, b, NodeOp::SetPosition(glam::Vec2::new(0.0, 400.0)));
    let view = MapView::for_test(&doc);
    let connector = child(&doc, b, DocKind::Connector);
    let cap = child(&doc, connector, DocKind::CapEnd);
    let place = |caret| {
        caret_place(doc.doc(), view.projector(), view.layers(), cap, caret)
            .expect("placed")
            .0
    };
    let (before, after) = (place(0), place(1));
    assert!(
        (before.x - after.x).abs() < 0.01 && after.y - before.y > 1.0,
        "above and below the cap: {before} then {after}"
    );
}

/// **A line too long to follow is found where its words are** (#316,
/// #421): it has no path, so the caret in its own text and in its start's
/// cap goes to its start's words, the one in its end's cap to its end's,
/// and the camera centers on it at its start's — not at a point between its ends,
/// where nothing is drawn.
///
/// Controls, each seen red: `far_marks` left out of `fallback_place`,
/// no caret in a cap; its end's mark given for its start's; and left out
/// of `selection_center`, nothing to center on.
#[test]
fn test_a_line_too_long_to_follow_is_found_at_its_words() {
    use crate::application::app::dispatch::cross_dispatch::selection_center;
    use crate::application::view::caret::caret_place;
    let map = serde_json::json!({"format": 1, "name": "Far", "defaults": {"far_beyond": 500.0}, "nodes": [
        {"id": 1, "position": [0.0, 0.0], "links": [{"to": 2,
            "cap_start": {"spans": [{"text": "o"}]}, "cap_end": {"spans": [{"text": ">"}]}}],
            "sections": [{"spans": [{"text": "one"}]}]},
        {"id": 2, "position": [2000.0, 0.0], "sections": [{"spans": [{"text": "two"}]}]},
    ]});
    let loaded = baumhard::document::format::load(&map.to_string()).expect("the map loads");
    let mut doc = MindMapDocument::new(loaded, None, baumhard::document::writer::DEFAULT_HISTORY_LIMIT);
    let view = MapView::for_test(&doc);
    let link = child(&doc, node(&doc, 1), DocKind::Link);
    let projector = view.projector();
    assert!(
        projector.curve(link).is_none(),
        "precondition: too long to follow"
    );
    let [start, end] = projector.far_marks(link).expect("both its words");
    assert!(end.x - start.x > 500.0, "precondition: far apart");
    let place = |owner| {
        caret_place(doc.doc(), projector, view.layers(), owner, 0)
            .expect("placed")
            .0
    };
    assert_eq!(place(child(&doc, link, DocKind::CapStart)), start);
    assert_eq!(place(child(&doc, link, DocKind::CapEnd)), end);
    assert!(place(link).distance(start) < 30.0, "beside its first marker");
    doc.selection.select_only(link);
    assert_eq!(selection_center(&doc, &view), Some(start));
}

/// **A double-click on a voice follows its line to the other node, wherever
/// on the voice it is** (#427): of two nodes near one another, one named
/// "To" and one at length, side by side and aslant, every point of the
/// voice at each end leads to the node its words name. The outer end of the
/// long words lies nearer the short voice's center than its own.
///
/// Control, seen red: the end chosen by the nearer of the voices' centers
/// (the code this replaced) stays at the node the long words stand by.
#[test]
fn test_a_far_line_is_followed_from_any_point_of_its_words() {
    use crate::application::app::dispatch::cross_dispatch::DispatchHit;
    use crate::application::app::dispatch::families::text::follow_far_line;
    for (name, dx, dy) in [
        ("a time to weep", 240, 0),
        ("a time to weep", 240, 40),
        ("a time to break down, and a time", 320, 0),
        ("a time to break down, and a time", 240, 80),
    ] {
        let map = serde_json::json!({"format": 1, "name": "Near", "nodes": [
            {"id": 1, "position": [0, 0], "links": [{"to": 2, "far": true}],
                "sections": [{"spans": [{"text": "To"}]}]},
            {"id": 2, "position": [dx, dy], "sections": [{"spans": [{"text": name}]}]},
        ]});
        let loaded = baumhard::document::format::load(&map.to_string()).expect("the map loads");
        let doc = MindMapDocument::new(loaded, None, baumhard::document::writer::DEFAULT_HISTORY_LIMIT);
        let mut view = MapView::for_test(&doc);
        let (one, two) = (node(&doc, 1), node(&doc, 2));
        let link = child(&doc, one, DocKind::Link);
        let marks = view.projector().far_marks(link).expect("both ends drawn");
        let grid = (-100..dx + 100)
            .step_by(4)
            .flat_map(|x| (-60..dy + 100).step_by(4).map(move |y| (x, y)));
        let on_line: Vec<glam::Vec2> = grid
            .map(|(x, y)| glam::Vec2::new(x as f32, y as f32))
            .filter(|&at| view.hit(at).map(|h| h.element) == Some(link))
            .collect();
        let mut by_center = 0;
        for (end, other) in [(0, two), (1, one)] {
            // The voice is what holds together from its center out.
            let mut voice = vec![marks[end]];
            let (mut rest, mut from) = (on_line.clone(), 0);
            while let Some(&at) = voice.get(from) {
                let (near, far) = rest.into_iter().partition(|p| p.distance(at) < 14.0);
                voice.extend::<Vec<_>>(near);
                (rest, from) = (far, from + 1);
            }
            let of = format!("{name}, {dx} {dy} away, end {end}");
            assert!(voice.len() > 5, "precondition: a voice to click: {of}");
            let there = view.projector().node_rect(other).expect("drawn").center();
            for at in voice {
                by_center += usize::from(at.distance(marks[1 - end]) < at.distance(marks[end]));
                let hit = DispatchHit {
                    element: Some(link),
                    canvas_pos: at,
                    click_hit: ClickHit::Element(link),
                    held_by: None,
                };
                assert_eq!(follow_far_line(&view, &hit), Some(there), "{of}, at {at}");
            }
        }
        assert!(
            by_center > 0,
            "precondition: a point nearer the other's center: {name}"
        );
    }
}

/// **A one-cluster ring's caret steps along the side it sits beside**
/// (second-round ruling 5 on #249), on a rectangle ten times as wide as it
/// is tall and one ten times as tall, the ring's first mark at the top's
/// left end or halfway up the left side: beside the top the carets before
/// and after it stand left and right of it, level; beside the left side
/// above and below it. A ring of letters has no `start`: its first letter
/// stands at the top, whatever the file says.
///
/// Control, seen red: the tangent taken square to the line from the node's
/// center, right on a circle only — at the wide rectangle's corner that
/// line runs nearly along the top, so the carets stood above and below the
/// mark.
#[test]
fn test_a_one_cluster_rings_caret_steps_along_its_nodes_side() {
    use crate::application::view::caret::caret_place;
    for (text, size, start, level) in [
        ("\u{2022}", [600.0, 60.0], "top-left", true),
        ("\u{2022}", [600.0, 60.0], "left", false),
        ("\u{2022}", [60.0, 600.0], "top-left", true),
        ("\u{2022}", [60.0, 600.0], "left", false),
        ("x", [600.0, 60.0], "left", true),
        ("x", [60.0, 600.0], "left", true),
    ] {
        let row = format!("{text:?} round {size:?} from {start}");
        let map = serde_json::json!({"format": 1, "name": "One", "nodes": [{
            "id": 1,
            "position": [0.0, 0.0],
            "min_size": size,
            "sections": [{"spans": [{"text": "a"}]}],
            "frame": {"fit": "repeat", "start": start, "rings": [{"size": 0.3, "spans": [{"text": text}]}]}
        }]});
        let loaded = baumhard::document::format::load(&map.to_string()).expect("the map loads");
        let doc = MindMapDocument::new(loaded, None, baumhard::document::writer::DEFAULT_HISTORY_LIMIT);
        let view = MapView::for_test(&doc);
        let ring = child(&doc, child(&doc, node(&doc, 1), DocKind::Frame), DocKind::Ring);
        let mark = view.projector().ring_inks(ring)[0].center();
        let place = |caret| {
            caret_place(doc.doc(), view.projector(), view.layers(), ring, caret)
                .expect("placed")
                .0
        };
        let (before, after) = (place(0), place(1));
        let step = after - before;
        if level {
            assert!(
                step.y.abs() < 0.01 && before.x < mark.x && mark.x < after.x,
                "{row}: left and right of {mark}: {before} then {after}"
            );
        } else {
            assert!(
                step.x.abs() < 0.01 && before.y < mark.y && mark.y < after.y,
                "{row}: above and below {mark}: {before} then {after}"
            );
        }
    }
}

/// **While the section editor is open in NodeEdit the status line counts
/// the section being edited** (review of #399): `editing: 1 — section [2
/// of 2]`, from the editor's focus though nothing is selected — and it
/// says nothing of picking or of keys, which an open editor gives other
/// meanings. Control: with the editor closed and nothing of the node
/// selected, the place is `-`.
#[test]
fn test_the_node_edit_status_line_counts_the_section_being_edited() {
    let mut doc = text_fixture();
    let mut view = MapView::for_test(&doc);
    let a = node(&doc, 1);
    let second = children_of_kind(doc.doc(), a, DocKind::Section)
        .nth(1)
        .expect("two sections");
    view.follow_node_edit(&InteractionMode::NodeEdit { node: a });
    doc.selection.select_only(node(&doc, 3));
    view.sync_for_test(&mut doc).expect("the mode is entered");
    assert_eq!(
        view.status(&doc),
        Some("editing: 1 \u{2014} section [- of 2]"),
        "control: nothing of the node focused"
    );
    let editor = TextEditor::Open(Box::new(
        TextSession::open(&mut doc, second, false, false).expect("opens"),
    ));
    view.follow_editor(text_focus(&editor));
    doc.selection.select_only(node(&doc, 3));
    view.sync_for_test(&mut doc).expect("the editor is followed");
    let line = view.status(&doc).expect("a line");
    assert_eq!(line, "editing: 1 \u{2014} section [2 of 2]");
    assert!(!line.contains("pick") && !line.contains("Enter"), "{line}");
}

/// The four lines [`outline::lay`](crate::application::view::outline::lay)
/// lays for `strokes` in `style`, with no ink about, shaped and inked: its
/// glyphs as drawn, and the size each line is shaped at.
fn laid(
    strokes: &crate::application::view::outline::Strokes,
    model: &crate::application::view::outline::StrokeModel,
    style: &crate::application::view::outline::OutlineStyle,
    fonts: &mut baumhard::font::fonts::FontSystemLease,
) -> [(Vec<Inked>, f32); 4] {
    use baumhard::gfx_structs::mutator::GfxMutation;
    use baumhard::gfx_structs::run::{RunOverrideOp, RunShape};
    crate::application::view::outline::lay(strokes, model, style, &[]).map(|line| {
        let mutations = line.mutations(fonts);
        let count = line.cells.len();
        let (mut offsets, mut fades) = (vec![glam::Vec2::ZERO; count], vec![1.0; count]);
        for mutation in &mutations[1..] {
            match mutation {
                GfxMutation::RunOverrides(RunOverrideOp::Offset { range, value }) => {
                    offsets[range.clone()].fill(*value);
                }
                GfxMutation::RunOverrides(RunOverrideOp::Fade { range, value }) => {
                    fades[range.clone()].fill(*value);
                }
                other => panic!("a line sets its run, then its overrides: {other:?}"),
            }
        }
        let GfxMutation::RunSet(run) = &mutations[0] else { panic!("a line sets its run first") };
        let RunShape::Box(shaped) = run.shaped() else { panic!("a box run") };
        let size = shaped
            .buffer
            .layout_runs()
            .find_map(|line| line.glyphs.first().map(|glyph| glyph.font_size))
            .unwrap_or_default();
        let glyphs = inked(run, &offsets, &fades, fonts);
        assert_eq!(glyphs.len(), count, "one glyph a cell");
        (glyphs, size)
    })
}

/// **An outline's sides meet its corners, and nothing of it runs past
/// one** (reviews of #399), in the frames' thin and heavy glyphs and the
/// rubber band's, on boxes from less than a glyph to a hundred thousand
/// units across — every half unit of height and of width up to thirty
/// among them, where a lone row or cell lies over the corners' arms — each
/// glyph inked from the font:
///
/// - **the corners stand where the strokes meet**: an edge's first and
///   last glyph reach out to the left and the right strokes' outer sides;
///   only an outline past the cap along one axis and short along the other
///   has none;
/// - **no overrun**: no glyph reaches past any of the four strokes — but
///   for the hair a box-drawing glyph reaches past its cell to meet the
///   next one, a seventieth of its size;
/// - **no gap**: along each stroke, its own glyphs and the corners at its
///   ends together leave no gap at all in a frame, each running over the
///   end of the next ([`LAP`](crate::application::view::outline::LAP)) from
///   the stroke across it at one end to the one at the other, and in the
///   band no more than a dash's;
/// - only a frame whose glyphs would be smaller than a run is laid at is
///   not drawn.
///
/// Controls, seen red: a frame's rows counted by their length rather than
/// what they ink, which left a hairline of 0.17 units between two (the code
/// this replaced), or by all they ink, which left two only meeting, and a
/// darker line between them on the screen; the sides' rows counted by the
/// point size rather than the line height they are laid at, which left each
/// side a fifth longer than its edges; the clamp to the smallest size not
/// checked, nor checked for the short edges of a box too long for corners,
/// and a corner's arm not measured against the width, on the boxes a tenth, a
/// fifth and a third of a unit across; a cell or a row not kept within the
/// strokes, refused where it would pass one (the code this replaced), which
/// left the small bands' sides open; a corner's arm held to the width more
/// strictly than the rows are counted, on the box an arm wide; the corners
/// laid whether or not their arms fit, on the two long, thin boxes; their
/// short lines counted by what a cell inks, which laid two smaller cells one
/// over the other; and a cell longer than its span begun at the one stroke
/// rather than centered between the two, which ran past the other on the
/// strokes 7.72 by 312.5 and 21,400 by 42.8.
#[test]
fn test_an_outlines_sides_meet_its_corners() {
    use crate::application::view::band::BAND;
    use crate::application::view::frames::{HEAVY, THIN};
    use crate::application::view::outline::{lay, StrokeModel, Strokes, LAP, OUTLINE_SIZE_PT};
    // Shaped and inked under the lease and asserted once it is given back,
    // so a failure does not poison the font system for the tests beside it.
    let mut fonts = baumhard::font::fonts::FontSystemLease::new("test");
    let mut outlines = Vec::new();
    for (name, style) in [("thin", &THIN), ("heavy", &HEAVY), ("band", &BAND)] {
        let model = StrokeModel::of(style, &mut fonts);
        // Strokes at the distances an outline stands at, round boxes; and
        // for the frames, which may hug, strokes nearer than any box's.
        let mut boxes = vec![
            (1.0, 1.0),
            (3.0, 2.0),
            (9.0, 9.0),
            (17.0, 61.0),
            (40.0, 10.0),
            (102.5, 28.8),
            (300.0, 120.0),
        ];
        let halves = (0..60).map(|k| k as f32 * 0.5);
        boxes.extend(halves.flat_map(|short| [(short, 100.0), (100.0, short)]));
        boxes.extend([(100_000.0, 60_000.0), (100_000.0, 2.0), (1.0, 100_000.0)]);
        let mut rows: Vec<(String, Strokes)> = boxes
            .into_iter()
            .map(|(w, h)| {
                let strokes = Strokes::around(rect(0.0, 0.0, w, h), model.standing());
                (format!("{name} {w}x{h}"), strokes)
            })
            .collect();
        if name != "band" {
            for (w, h) in [
                (0.1, 40.0),
                (0.2, 100_000.0),
                (0.35, 40.0),
                // One cell between the corners, longer than what it spans.
                (7.72, 312.5),
                (21_400.0, 42.8),
                (5.0, 40.0),
                (90.0, 3.0),
                (90.0, 0.0),
            ] {
                let strokes = Strokes {
                    origin: glam::Vec2::ZERO,
                    top: 0.0,
                    bottom: h,
                    left: 0.0,
                    right: w,
                };
                rows.push((format!("{name} strokes {w}x{h}"), strokes));
            }
            // As wide as a corner's arm, less what counting whole rows
            // allows for rounding.
            let arm = model.v_center.max(model.advance - model.v_center);
            let strokes = Strokes {
                origin: glam::Vec2::ZERO,
                top: 0.0,
                bottom: model.pitch,
                left: 0.0,
                right: arm / 1.0009,
            };
            rows.push((format!("{name} an arm wide"), strokes));
        }
        for (row, s) in rows {
            let cornered = lay(&s, &model, style, &[])[0]
                .cells
                .first()
                .map(|cell| cell.glyph == style.corners[0]);
            let lines = laid(&s, &model, style, &mut fonts);
            outlines.push((row, s, model, cornered, lines));
        }
    }
    drop(fonts);
    for (row, s, model, cornered, lines) in outlines {
        let undrawn = ["strokes 0.1x40", "strokes 0.2x100000", "strokes 90x0"]
            .iter()
            .any(|flat| row.ends_with(flat));
        assert_eq!(cornered.is_none(), undrawn, "{row}: whether it is drawn");
        let long = row.ends_with(" 100000x2") || row.ends_with(" 1x100000");
        assert_eq!(cornered == Some(false), long, "{row}: whether it has corners");
        if long {
            let short = if s.right > s.bottom { 2 } else { 0 };
            assert_eq!(
                lines[short].0.len(),
                1,
                "{row}: a line shorter than a cell is one smaller"
            );
        }
        // What a run's glyph positions, each the sum of the advances before
        // it, are off by this far out: a unit at 100,000.
        let rounding = 9e-6 * (s.right - s.left).max(s.bottom - s.top);
        for (side, (glyphs, size)) in lines.iter().enumerate() {
            let hair = size / 70.0 + rounding;
            // Smaller glyphs have thinner strokes, and the larger ones past
            // the band's cap thicker.
            let scale = size / OUTLINE_SIZE_PT;
            let (h, v) = (model.h_half * scale + hair, model.v_half * scale + hair);
            let out = rect(s.left - v, s.top - h, s.right + v, s.bottom + h);
            for glyph in glyphs {
                assert!(glyph.drawn, "{row}: side {side}: with no ink about all is drawn");
                let (lo, hi) = (glyph.ink.origin, glyph.ink.max());
                assert!(
                    lo.cmpge(out.origin).all() && hi.cmple(out.max()).all(),
                    "{row}: side {side} runs past a stroke: {:?} of {s:?}",
                    glyph.ink
                );
            }
        }
        let Some(cornered) = cornered else { continue };
        for (glyphs, size) in lines[..2].iter().filter(|_| cornered) {
            let (first, last) = (&glyphs[0], &glyphs[glyphs.len() - 1]);
            let thick = model.v_half * size / OUTLINE_SIZE_PT;
            let slack = 0.02 * (size / OUTLINE_SIZE_PT).max(1.0) + rounding;
            assert!(
                (first.ink.origin.x - (s.left - thick)).abs() < slack
                    && (last.ink.max().x - (s.right + thick)).abs() < slack,
                "{row}: its corners stand on the left and right strokes: {:?} {:?} of {s:?}",
                first.ink,
                last.ink
            );
        }
        for (side, (glyphs, size)) in lines.iter().enumerate() {
            let axis = if side < 2 { 0 } else { 1 };
            let mut inks: Vec<Rect> = glyphs.iter().map(|glyph| glyph.ink).collect();
            let (mut from, to) = if side < 2 {
                (s.left, s.right)
            } else {
                (s.top, s.bottom)
            };
            if side >= 2 && cornered {
                for edge in [0, 1] {
                    let ends = &lines[edge].0;
                    inks.push(ends[if side == 2 { 0 } else { ends.len() - 1 }].ink);
                }
            }
            inks.sort_by(|a, b| a.origin[axis].total_cmp(&b.origin[axis]));
            // A side with no rows is its corners' arms alone.
            let size = if glyphs.is_empty() { lines[0].1 } else { *size };
            let scale = size / OUTLINE_SIZE_PT;
            let most = if row.starts_with("band") {
                size * 0.12
            } else {
                // What an ink's end is read to, at the size it is shaped at.
                scale.max(1.0) / 64.0
            } + rounding;
            // In a frame, each ink runs over the next one's end, as near as the
            // model's inks were read.
            let lap = if row.starts_with("band") {
                0.0
            } else {
                LAP * scale - scale.max(1.0) / 64.0
            };
            let mut to = to;
            if !cornered {
                // The stroke across it covers its end by half its thickness.
                let across = &lines[2 - side / 2 * 2];
                let half = if side < 2 { model.v_half } else { model.h_half };
                let half = half * across.1 / OUTLINE_SIZE_PT;
                (from, to) = (from + half, to - half);
            }
            for (k, ink) in inks.into_iter().enumerate() {
                let most = if k == 0 { most } else { most - lap };
                let gap = ink.origin[axis] - from;
                assert!(
                    gap <= most,
                    "{row}: side {side} has a gap of {gap} at {from}, more than {most}"
                );
                from = from.max(ink.max()[axis]);
            }
            assert!(
                from >= to - most,
                "{row}: side {side} ends at {from}, short of {to}"
            );
        }
    }
}

/// **An outline has one weight, and its joints are alike** (third-round
/// rulings 1 and 2 on #249), over boxes of three hundred sizes, thin,
/// heavy and the band:
///
/// - its four lines are laid at one size, so its edges, corners and sides
///   are as thick as each other; a frame's is at most 14 pt, whose strokes
///   are as thick as the ink checks take them to be, and the band's 14;
/// - each cell begins as far after the one before it as any other in its
///   line, so what they overlap by is shared by the joints: less than a
///   cell over the number of them, past what a cell's stride is short of it;
/// - a frame's rows overlap by that alone: whole rows span its height;
/// - it is laid alike 300,000 units out and near the furthest a coordinate
///   may lie: the same cells at the same size (fourth-round ruling 2).
///
/// Controls, seen red: the sides fitted on their own, from what the
/// corners' arms leave of the height, which laid them at down to half the
/// edges' size; the size not held to 1; the remainder all in the last
/// cell (the band before this); the band's dashes counted by what they ink,
/// which closes the gaps between two; and the strokes measured from the
/// canvas's origin, not their own, which lost the far ones their size.
#[test]
fn test_an_outline_has_one_weight_and_its_joints_are_alike() {
    use crate::application::view::band::BAND;
    use crate::application::view::frames::{HEAVY, THIN};
    use crate::application::view::outline::{lay, StrokeModel, Strokes, OUTLINE_SIZE_PT};
    for (name, style) in [("thin", &THIN), ("heavy", &HEAVY), ("band", &BAND)] {
        let model = StrokeModel::of(style, &mut baumhard::font::fonts::FontSystemLease::new("test"));
        if name == "band" {
            assert_eq!(
                (model.h_stride, model.v_stride),
                (model.advance, model.pitch),
                "a dash's own gap stands between two"
            );
        }
        for k in 0..300 {
            // The heights in thousandths past a whole number of rows too,
            // which rounding could lay at more than their size.
            let (w, h) = (
                k as f32 * 1.7,
                model.pitch * (k / 30) as f32 + (k % 30) as f32 * 0.55,
            );
            let (w, h) = (w + 1.0, if k % 30 == 0 { h + 0.01 } else { h });
            let s = Strokes {
                origin: glam::Vec2::ZERO,
                top: 0.0,
                bottom: h.max(if name == "band" { OUTLINE_SIZE_PT } else { 0.0 }),
                left: 0.0,
                right: w.max(if name == "band" { model.advance } else { 0.0 }),
            };
            let row = format!("{name} {s:?}");
            let lines = lay(&s, &model, style, &[]);
            if lines[0].cells.is_empty() {
                assert!(name != "band" && h < 1.0, "{row}: only a flat frame is not drawn");
                continue;
            }
            let size = lines[0].size;
            assert!(size <= OUTLINE_SIZE_PT, "{row}: laid at {size}");
            for far in [300_000.0, 9.9e8] {
                let origin = glam::Vec2::splat(far);
                for (side, (there, here)) in lay(&Strokes { origin, ..s }, &model, style, &[])
                    .iter()
                    .zip(&lines)
                    .enumerate()
                {
                    assert_eq!(there.size, here.size, "{row}, at {far}: side {side}'s size");
                    assert_eq!(there.cells, here.cells, "{row}, at {far}: side {side}'s cells");
                    assert!(
                        (there.origin - origin - here.origin).abs().max_element() <= far * 1.3e-7,
                        "{row}, at {far}: side {side} lies where it did: {}",
                        there.origin
                    );
                }
            }
            if name == "band" {
                assert_eq!(size, OUTLINE_SIZE_PT, "{row}");
            }
            for (side, line) in lines.iter().enumerate() {
                if line.cells.is_empty() {
                    // A side with no rows is its corners' arms alone.
                    continue;
                }
                assert_eq!(line.size, size, "{row}: side {side} is as heavy as the top");
                let axis = if side < 2 { 0 } else { 1 };
                let step = size / OUTLINE_SIZE_PT * if side < 2 { model.advance } else { model.pitch };
                let joints = if side < 2 {
                    line.cells.len() - 1
                } else {
                    line.cells.len() + 1
                };
                // What a cell's stride is short of it by.
                let bare = if side < 2 {
                    model.advance - model.h_stride
                } else {
                    model.pitch - model.v_stride
                } * size
                    / OUTLINE_SIZE_PT;
                let share = step / joints as f32 + bare + 0.02;
                let laps: Vec<f32> = line
                    .cells
                    .windows(2)
                    .map(|pair| pair[0].offset[axis] - pair[1].offset[axis])
                    .collect();
                for lap in &laps {
                    assert!(
                        (-0.02..=share).contains(lap) && (lap - laps[0]).abs() < 0.02,
                        "{row}: side {side}: a joint overlaps {lap}, of {share} at most and {} at the first",
                        laps[0]
                    );
                    assert!(
                        side < 2 || name == "band" || (lap - bare).abs() < 0.02,
                        "{row}: whole rows"
                    );
                }
            }
        }
    }
}

/// **No cell leaves an outline's strokes, wherever its glyphs draw them**
/// (fourth-round ruling 3 on #249): the compiled faces draw a box-drawing
/// stroke through the middle of its cell, and there a side's rows, spread
/// over its corners' arms, end short of the strokes across it; a face that
/// draws it off the middle leaves one arm so short that a lone row over both
/// would run past it. On two such models, the strokes high and left in their
/// cells and low and right, every row and every cell between the corners of
/// small bands and frames lies between the strokes it runs between, or, longer
/// than that, centered on them and within their thickness; and each, a corner
/// too, begins no further after the one before it than the model's stride,
/// less than its cell in these.
///
/// Controls, seen red: a row not moved in from past the stroke after it,
/// which laid the one row of the band 14.2 by 18.7 from 4.3 to 21.1; one not
/// moved in from past the stroke before it; the rows, and the cells,
/// counted by their length rather than what they ink; and a cell longer than
/// its span begun at the one stroke.
#[test]
fn test_no_cell_leaves_the_strokes_of_an_off_center_face() {
    use crate::application::view::band::BAND;
    use crate::application::view::frames::THIN;
    use crate::application::view::outline::{lay, StrokeModel, Strokes, OUTLINE_SIZE_PT};
    let models = [(5.0, 2.5), (11.8, 5.9)].map(|(h_center, v_center)| StrokeModel {
        advance: 8.4,
        pitch: 16.8,
        h_center,
        h_half: 0.5,
        v_center,
        v_half: 0.5,
        h_stride: 8.2,
        v_stride: 16.4,
    });
    let sizes = (0..80).map(|k| 14.2 + k as f32 * 0.7);
    let boxes = sizes.flat_map(|long| {
        [
            (14.2, long),
            (long, 14.2),
            (14.2, 18.7),
            (8.3, long),
            (long, 16.6),
        ]
    });
    for (w, h) in boxes {
        for ((name, style), model) in [("band", &BAND), ("thin", &THIN)]
            .into_iter()
            .flat_map(|style| models.map(|model| (style, model)))
        {
            let strokes = Strokes {
                origin: glam::Vec2::ZERO,
                top: 0.0,
                bottom: h,
                left: 0.0,
                right: w,
            };
            for (side, line) in lay(&strokes, &model, style, &[]).iter().enumerate() {
                let scale = line.size / OUTLINE_SIZE_PT;
                let (from, step, span, half) = if line.upright {
                    (line.origin.y, model.pitch * scale, h, model.h_half * scale)
                } else {
                    (line.origin.x, model.advance * scale, w, model.v_half * scale)
                };
                // How far past each of the strokes across it a cell may lie:
                // half of what it is longer than its span by, if it is, which
                // their thickness covers.
                let over = ((step - span) * 0.5).max(0.0);
                let past = over + 0.01;
                let begins = |k: usize| {
                    let offset = line.cells[k].offset;
                    from + k as f32 * step + offset.x + offset.y
                };
                // Where each cell of the stroke begins, its corners' too.
                let mut all: Vec<f32> = (0..line.cells.len()).map(begins).collect();
                let mut stride = model.h_stride * scale;
                if line.upright {
                    all.insert(0, -model.h_center * scale);
                    all.push(h - model.h_center * scale);
                    stride = model.v_stride * scale;
                }
                for pair in all.windows(2) {
                    assert!(
                        pair[1] - pair[0] <= stride + 0.02,
                        "{name} {w}x{h}, strokes at {}: side {side}'s cells at {pair:?} are more than {stride} apart",
                        model.h_center
                    );
                }
                for (k, cell) in line.cells.iter().enumerate() {
                    if style.corners.contains(&cell.glyph) {
                        continue;
                    }
                    let at = begins(k);
                    assert!(
                        over <= half,
                        "{name} {w}x{h}: side {side}: {over} past, of {half}"
                    );
                    assert!(
                        at >= -past && at + step <= span + past,
                        "{name} {w}x{h}, strokes at {}: side {side}'s cell {k} lies at {at} to {}",
                        model.h_center,
                        at + step
                    );
                }
            }
        }
    }
}

/// **A node's frames are laid alike wherever it is** (fourth-round ruling
/// 2 on #249): three sections of 12 pt text, 40 units apart, on a node at
/// the origin and at 300,000 units out — each side of each frame holds the
/// same number of cells, at the same size to the rounding of a ring's inks
/// there, which are read on the canvas. Near the furthest a coordinate may
/// lie an ink is known to 64 units, so there the frames are only held to
/// be finite.
///
/// Control, seen red: the rows a side holds counted again from where its
/// corners' arms end, on the canvas (the code this replaced), which gave
/// a frame there two rows a side for the one it has at the origin.
#[test]
fn test_a_nodes_frames_are_laid_alike_far_from_the_origin() {
    let frames = |at: f32, ring: &str| {
        let sections: Vec<String> = (0..3)
            .map(|k| {
                format!(
                    r#"{{"offset":[0.0,{}.0],"spans":[{{"text":"Garden","size":12.0}}]}}"#,
                    k * 40
                )
            })
            .collect();
        let map = format!(
            r#"{{"format":1,"name":"far","nodes":[{{"id":1,"position":[{at:.1},{at:.1}],"sections":[{}]{ring}}}]}}"#,
            sections.join(",")
        );
        let mut doc =
            MindMapDocument::from_json_str(&map, None, baumhard::document::writer::DEFAULT_HISTORY_LIMIT)
                .expect("the map loads");
        let mut view = MapView::for_test(&doc);
        view.follow_node_edit(&InteractionMode::NodeEdit { node: node(&doc, 1) });
        view.sync_for_test(&mut doc).expect("the frames are drawn");
        let shown: Vec<_> = view.frames().shown().iter().flatten().cloned().collect();
        assert_eq!(shown.len(), 3, "precondition: three frames");
        shown
    };
    let ring = r#","frame":{"rings":[{"size":0.1,"spans":[{"text":"roses, thyme and lavender"}]}]}"#;
    for ring in ["", ring] {
        let here = frames(0.0, ring);
        for (k, (there, here)) in frames(300_000.0, ring).iter().zip(&here).enumerate() {
            for (side, (there, here)) in there.lines.iter().zip(&here.lines).enumerate() {
                assert_eq!(there.cells.len(), here.cells.len(), "frame {k}, side {side}");
                assert!(
                    (there.size - here.size).abs() < 0.1,
                    "frame {k}, side {side}: its size"
                );
            }
        }
        for frame in frames(9.9e8, ring) {
            for line in &frame.lines {
                assert!(line.origin.is_finite() && line.size.is_finite(), "{line:?}");
                assert!(line.cells.iter().all(|cell| cell.offset.is_finite()), "{line:?}");
            }
        }
    }
}

/// **A frame's cells are capped as the band's are** (fourth-round ruling 1
/// on #249): a section's `min_size` can make its box as large as a canvas,
/// and on sections 1e6 and 1e9 units across, along each axis and both, a
/// frame's lines hold no more cells than
/// [`MAX_CELLS`](crate::application::view::outline::MAX_CELLS), the
/// longest holding that many, larger, so that they span it, up to the
/// largest font size there is; what is drawn of them, as thick as it is
/// then, touches none of the section's own letters; and the frame of the
/// small section beside it is no larger than 14 pt, as ever.
///
/// Controls, seen red: sixteen times as many cells laid; no more laid but
/// their size not grown, which left them spread out with gaps between; the
/// section's own letters not among the inks its frame is laid among; and a
/// stroke's thickness taken as measured at 14 pt.
#[test]
fn test_a_frames_cells_are_capped() {
    use crate::application::view::frames::{HEAVY, THIN};
    use crate::application::view::outline::{StrokeModel, MAX_CELLS, OUTLINE_SIZE_PT};
    use baumhard::font::fonts::MAX_FONT_SIZE_PT;
    let mut fonts = baumhard::font::fonts::FontSystemLease::new("test");
    let models = [&THIN, &HEAVY].map(|style| StrokeModel::of(style, &mut fonts));
    drop(fonts);
    for [w, h] in [[1e6, 20.0], [20.0, 1e6], [1e9, 20.0], [20.0, 1e9], [1e9, 1e9]] {
        let map = format!(
            r#"{{"format":1,"name":"wide","nodes":[{{"id":1,"position":[0.0,0.0],"sections":[{{"min_size":[{w:.1},{h:.1}],"spans":[{{"text":"a"}}]}},{{"offset":[0.0,60.0],"spans":[{{"text":"b"}}]}}]}}]}}"#
        );
        let mut doc =
            MindMapDocument::from_json_str(&map, None, baumhard::document::writer::DEFAULT_HISTORY_LIMIT)
                .expect("the map loads");
        let mut view = MapView::for_test(&doc);
        let letters = letters_of(&view, &doc, 0);
        view.follow_node_edit(&InteractionMode::NodeEdit { node: node(&doc, 1) });
        view.sync_for_test(&mut doc).expect("the frames are drawn");
        let shown: Vec<_> = view.frames().shown().iter().flatten().cloned().collect();
        assert_eq!(shown.len(), 2, "precondition: two frames");
        let model = models[usize::from(shown[0].focused)];
        let most = shown[0].lines.iter().map(|line| line.cells.len()).max();
        assert!(
            most.is_some_and(|most| (MAX_CELLS - 1..=MAX_CELLS + 1).contains(&most)),
            "{w}x{h}: the longest line holds {most:?} cells"
        );
        for (side, line) in shown[0].lines.iter().enumerate() {
            let scale = line.size / OUTLINE_SIZE_PT;
            let (step, span) = if line.upright {
                (model.pitch, h)
            } else {
                (model.advance, w)
            };
            assert!(
                line.size == MAX_FONT_SIZE_PT || (line.cells.len() + 1) as f32 * step * scale >= span,
                "{w}x{h}: side {side}'s {} cells of {} pt span it",
                line.cells.len(),
                line.size
            );
            for (k, cell) in line.cells.iter().enumerate().filter(|(_, cell)| cell.drawn) {
                let at = line.origin + cell.offset;
                let stroke = if line.upright {
                    let (x, y) = (
                        at.x + model.v_center * scale,
                        at.y + k as f32 * model.pitch * scale,
                    );
                    let half = model.v_half * scale;
                    rect(x - half, y, x + half, y + model.pitch * scale)
                } else {
                    let (x, y) = (
                        at.x + k as f32 * model.advance * scale,
                        at.y + model.h_center * scale,
                    );
                    let half = model.h_half * scale;
                    rect(x, y - half, x + model.advance * scale, y + half)
                };
                assert!(
                    !crosses(stroke, letters),
                    "{w}x{h}: side {side}'s cell {k}, {stroke:?}, crosses the section's letters, {letters:?}"
                );
            }
        }
        for line in &shown[1].lines {
            assert!(line.size <= OUTLINE_SIZE_PT, "{w}x{h}: the small section's frame");
        }
    }
}

/// **A stroke is kept clear of a letter by the thickness it is drawn at**
/// (fourth-round ruling 1 on #249): on a frame 100,000 units wide, whose
/// glyphs are some twelve times their size and its strokes as much
/// thicker, a letter 4 units under the top stroke's middle leaves the cell
/// over it undrawn, one beyond that thickness does not, and the same
/// letter under a frame at its own size does not either; and the same of
/// the left stroke of a frame as tall.
///
/// Control, seen red: a stroke's half thickness taken as measured at 14 pt
/// whatever its glyphs' size (the code this replaced), which drew the cell
/// through the letter 4 units off.
#[test]
fn test_a_grown_stroke_keeps_clear_of_a_letter() {
    use crate::application::view::frames::THIN;
    use crate::application::view::outline::{lay, Strokes, OUTLINE_SIZE_PT};
    let model = round_model();
    for (side, long, half) in [
        (0, (100_000.0, 400.0), model.h_half),
        (2, (400.0, 200_000.0), model.v_half),
    ] {
        for (name, (right, bottom), off, missing) in [
            ("grown, near", long, 4.0, true),
            ("grown, clear", long, 14.0 * half, false),
            ("at its own size", (400.0, 400.0), 4.0, false),
        ] {
            let strokes = Strokes {
                origin: glam::Vec2::ZERO,
                top: 0.0,
                bottom,
                left: 0.0,
                right,
            };
            let letter = if side == 0 {
                rect(200.0, off, 206.0, off + 8.0)
            } else {
                rect(off, 200.0, off + 6.0, 208.0)
            };
            let line = &lay(&strokes, &model, &THIN, &[letter])[side];
            assert_eq!(
                line.size > 11.0 * OUTLINE_SIZE_PT,
                name != "at its own size",
                "precondition: side {side}, {name}: {}",
                line.size
            );
            assert_eq!(
                line.cells.iter().any(|cell| !cell.drawn),
                missing,
                "side {side}, {name}: a letter {off} units off a stroke {} thick",
                2.0 * half * line.size / OUTLINE_SIZE_PT
            );
        }
    }
}

/// **The rubber band's glyphs keep one size, and their number is capped**
/// (second-round ruling 4 on #249): on every box whose edges hold no more
/// than [`MAX_CELLS`](crate::application::view::outline::MAX_CELLS) cells
/// all four lines are laid at 14 pt; on larger ones the longest, counted
/// in cells, holds the cap, larger, and the others no more — past the
/// largest font size there is too.
///
/// Controls, seen red: the band laid [`Sizing::Fitted`], whose sizes
/// follow the box; no cap on the count; and none past the largest size.
///
/// [`Sizing::Fitted`]: crate::application::view::outline::Sizing::Fitted
#[test]
fn test_the_rubber_bands_glyphs_keep_one_size_and_are_capped() {
    use crate::application::view::band::BAND;
    use crate::application::view::outline::{lay, StrokeModel, Strokes, MAX_CELLS, OUTLINE_SIZE_PT};
    let model = StrokeModel::of(&BAND, &mut baumhard::font::fonts::FontSystemLease::new("test"));
    let around = |w: f32, h: f32| Strokes::around(rect(0.0, 0.0, w, h), model.standing());
    for k in 0..200 {
        let (w, h) = (k as f32 * 1.7, k as f32 * 2.3 + 6.0);
        for (side, line) in lay(&around(w, h), &model, &BAND, &[]).iter().enumerate() {
            assert!(!line.cells.is_empty(), "{w}x{h}: side {side} is laid");
            assert_eq!(line.size, OUTLINE_SIZE_PT, "{w}x{h}: side {side}");
        }
    }
    for (w, h, full) in [
        (1.0e6, 1.0e6, 0),
        (1.0e4, 1.0e6, 2),
        (1.0e6, 10.0, 0),
        (1.0e8, 1.0e8, 0),
    ] {
        let far = lay(&around(w, h), &model, &BAND, &[]);
        for (side, line) in far.iter().enumerate() {
            let beside_a_corner = usize::from(line.cells[0].glyph == BAND.corners[0]);
            let cells = line.cells.len() - beside_a_corner;
            assert!(cells <= MAX_CELLS + 1, "{w}x{h}: side {side} holds {cells}");
            if side == full {
                assert!(
                    cells + 2 > MAX_CELLS,
                    "{w}x{h}: side {side} holds the cap: {cells}"
                );
                assert!(line.size > OUTLINE_SIZE_PT, "{w}x{h}: side {side} is laid larger");
            }
        }
    }
}
