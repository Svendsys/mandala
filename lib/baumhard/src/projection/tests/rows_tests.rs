// SPDX-License-Identifier: MPL-2.0

//! No line goes to an `auto` side that a sibling hides (#453, ruling
//! B74.3).

use glam::Vec2;
use serde_json::{json, Value};

use crate::document::element::DocKind;
use crate::document::mutation::compose;
use crate::document::mutation::ops::{DocMutation, NodeOp};
use crate::document::tests::writer_support::{place, request, single};
use crate::document::values::Anchor;
use crate::document::writer::EditRequest;
use crate::flow::Rect;
use crate::projection::rows::{hidden_sides, Tried};
use crate::projection::tests::maps::{ident, kid, load_map, merged, node};
use crate::projection::tests::side_by_side_tests::state;
use crate::projection::tests::support::Projected;

/// A quarter turn to the right, `times` over, of a box about the origin.
fn turned(rect: Rect, times: usize) -> Rect {
    (0..times).fold(rect, |r, _| Rect {
        origin: Vec2::new(-r.max().y, r.origin.x),
        size: Vec2::new(r.size.y, r.size.x),
    })
}

/// The box of `size` about `center`.
fn about(center: Vec2, size: Vec2) -> Rect {
    Rect {
        origin: center - size * 0.5,
        size,
    }
}

/// A row beyond any side of its parent is entered alike, by the sides that
/// face it, though the ray says a flank for the outer ones: whatever the
/// order of the children.
///
/// Controls, both red: no side is hidden; only the half to one side of the
/// middle is looked at.
#[test]
fn test_projection_a_level_row_is_entered_by_the_sides_that_face_the_parent() {
    let facing = [Anchor::Top, Anchor::Right, Anchor::Bottom, Anchor::Left];
    let (own, size) = (Vec2::new(140.0, 50.0), Vec2::new(150.0, 50.0));
    for (times, facing) in facing.into_iter().enumerate() {
        let parent = turned(about(Vec2::ZERO, own), times);
        let row = |k: usize| turned(about(Vec2::new((k as f32 - 3.0) * 190.0, 110.0), size), times);
        let mut children: Vec<Rect> = (0..7).map(row).collect();
        let sides = hidden_sides(parent, &children, |_, _, _| Tried::default());
        for (k, side) in sides.iter().enumerate() {
            let expected = (!(2..=4).contains(&k)).then_some(facing);
            assert_eq!(*side, expected, "child {k}, turned {times} times");
        }
        children.reverse();
        let mut back = hidden_sides(parent, &children, |_, _, _| Tried::default());
        back.reverse();
        assert_eq!(back, sides, "turned {times} times, from the last to the first");
    }
}

/// Children in a ring round their parent hide none of each other's sides,
/// and nor do two that stand to either side of it.
///
/// Control: a sibling farther along the row counted as one that hides, red.
#[test]
fn test_projection_children_in_a_ring_keep_the_sides_the_ray_says() {
    let parent = about(Vec2::ZERO, Vec2::new(140.0, 50.0));
    let ring = |k: usize| {
        let at = Vec2::from_angle(k as f32 * std::f32::consts::TAU / 9.0) * Vec2::new(420.0, 300.0);
        about(at, Vec2::new(120.0, 50.0))
    };
    let ring: Vec<Rect> = (0..9).map(ring).collect();
    assert_eq!(hidden_sides(parent, &ring, |_, _, _| Tried::default()), [None; 9]);
    let arms = [-300.0, 300.0].map(|x| about(Vec2::new(x, 90.0), Vec2::new(120.0, 50.0)));
    assert_eq!(hidden_sides(parent, &arms, |_, _, _| Tried::default()), [None; 2]);
}

/// The boxes of a ring of twelve round a parent, as a flower lays them.
fn flower() -> Vec<Rect> {
    let petal = |k: usize| {
        let at = Vec2::from_angle(k as f32 * std::f32::consts::TAU / 12.0) * 330.0;
        about(at, Vec2::new(120.0, 44.0))
    };
    (0..12).map(petal).collect()
}

/// The petals of a flower bend alike, each to the side the ray says. Only
/// one whose way runs through a node turns, and its neighbors and the ones
/// that mirror them with it; none does where the turned way of one of those
/// runs through a node.
///
/// Controls, each red: petals turned as the children of a row are; a petal
/// turned though another's turned way is blocked; those across the parent
/// turned without the ones that mirror them.
#[test]
fn test_projection_the_petals_of_a_flower_bend_alike() {
    let (parent, flower) = (about(Vec2::ZERO, Vec2::new(140.0, 50.0)), flower());
    let sides = |hidden: Option<usize>, blocked: Option<usize>| {
        hidden_sides(parent, &flower, |i, _, _| Tried {
            hidden: hidden == Some(i),
            blocked: blocked == Some(i),
        })
    };
    assert_eq!(sides(None, None), [None; 12], "free");
    let turned: Vec<usize> = (0..12).filter(|&i| sides(Some(1), None)[i].is_some()).collect();
    assert_eq!(turned, [1, 5, 7, 11], "one runs through a node");
    for &other in &turned {
        assert_eq!(sides(Some(1), Some(other)), [None; 12], "{other} blocked");
    }
}

/// The map of a parent with a level row of seven beneath, node 10 to node 16,
/// the connector of the child `at` with `more` over the others', and a link
/// from the parent to the first child.
fn row_of_seven(at: usize, more: Value) -> Value {
    let blank = |x: f32, y: f32, w: f32| json!({"sections": [], "position": [x, y], "min_size": [w, 50.0]});
    let line = json!({"size": 14.0, "content": "\u{b7}"});
    let link = json!({"links": [merged(line.clone(), json!({"to": 10}))]});
    let mut nodes = vec![node(1, None, merged(blank(-70.0, -25.0, 140.0), link))];
    for k in 0..7 {
        let own = if k == at { more.clone() } else { json!({}) };
        let own = json!({"connector": merged(line.clone(), own)});
        let at = blank((k as f32 - 3.0) * 190.0 - 75.0, 115.0, 150.0);
        nodes.push(node(10 + k as u32, Some(1), merged(at, own)));
    }
    json!({ "nodes": nodes })
}

/// The sides that the connector of each child of [`row_of_seven`] takes, at
/// the parent and at the child.
fn taken(p: &Projected) -> Vec<[Anchor; 2]> {
    let of = |k: u32| state(p, kid(&p.doc, ident(&p.doc, 10 + k), DocKind::Connector));
    (0..7)
        .map(|k| of(k).attach.map(|end| end.expect("an end").side))
        .collect()
}

/// Every child of a level row is entered from above, a link beside a
/// connector goes with it, and a side the map gives stays.
///
/// Controls, each red: no side hidden; the ends of a link left to the ray; a
/// side the map gives replaced as an `auto` one is.
#[test]
fn test_projection_a_row_is_entered_from_above_but_where_the_map_says() {
    let p = Projected::new(load_map(row_of_seven(6, json!({"anchors": ["auto", "right"]}))));
    let entered: Vec<Anchor> = taken(&p).iter().map(|ends| ends[1]).collect();
    let mut expected = [Anchor::Top; 7];
    expected[6] = Anchor::Right;
    assert_eq!(entered, expected);
    let link = state(&p, kid(&p.doc, ident(&p.doc, 1), DocKind::Link));
    let link = link.attach.map(|end| end.expect("an end").side);
    assert_eq!(link, taken(&p)[0]);
}

/// How often each end of each line of a row of seven changes its side while
/// the child 15 is carried from `from` to `to` in small steps.
fn carried(from: Vec2, to: Vec2) -> [[usize; 2]; 7] {
    let mut p = Projected::new(load_map(row_of_seven(0, json!({}))));
    let child = ident(&p.doc, 15);
    let steps = ((to - from).length() / 4.0) as usize;
    p.apply(place(vec![child], from)).unwrap();
    let mut was = taken(&p);
    let mut changes = [[0; 2]; 7];
    for step in 1..=steps {
        p.apply(place(vec![child], from.lerp(to, step as f32 / steps as f32)))
            .unwrap();
        if step % 25 == 0 {
            p.check()
                .unwrap_or_else(|e| panic!("step {step} from {from} to {to}: {e}"));
        }
        let now = taken(&p);
        for (count, (now, was)) in changes.iter_mut().zip(now.iter().zip(&was)) {
            for end in 0..2 {
                count[end] += usize::from(now[end] != was[end]);
            }
        }
        was = now;
    }
    changes
}

/// A child carried slowly down through its row and out below, or along the
/// row from one end to the other, changes the side it is entered by once at
/// most, and its siblings keep theirs: nothing flickers.
///
/// Controls, both red: a child hidden only where a sibling reaches out as
/// far as its middle lies, so that it is free again farther out; a child far
/// below the row taken for one of a column that the row's end starts.
#[test]
fn test_projection_a_child_carried_through_its_row_changes_side_once() {
    let ways = [
        ("down", Vec2::new(305.0, 27.0), Vec2::new(305.0, 700.0)),
        ("along", Vec2::new(-900.0, 115.0), Vec2::new(900.0, 115.0)),
    ];
    for (way, from, to) in ways {
        let mut changes = carried(from, to);
        assert!(changes[5][1] <= 1, "{way}: {changes:?}");
        changes[5] = [0; 2];
        assert_eq!(changes, [[0; 2]; 7], "{way}, the siblings");
    }
}

/// The row stands otherwise once a child comes, goes, hangs elsewhere, is
/// hidden or folded away, and an update says so as a fresh load does.
///
/// Controls, each red: the parent of a child that goes not looked at again;
/// that of one hung elsewhere.
#[test]
fn test_projection_a_row_is_looked_at_again_when_a_child_comes_or_goes() {
    // Two children, the nearer to the middle one the outer's only hider.
    let two = || {
        let mut map = row_of_seven(0, json!({}));
        let nodes = map["nodes"].as_array_mut().unwrap();
        nodes.retain(|n| [1, 14, 15].contains(&n["id"].as_u64().unwrap()));
        nodes[0]["links"] = json!([]);
        nodes[1]["position"] = json!([80.0, 115.0]);
        nodes[2]["position"] = json!([405.0, 115.0]);
        let root = json!({"sections": [], "position": [3000.0, 0.0], "min_size": [90.0, 50.0]});
        nodes.push(node(2, None, root));
        Projected::new(load_map(map))
    };
    let entered = |p: &Projected| {
        let line = state(p, kid(&p.doc, ident(&p.doc, 15), DocKind::Connector));
        line.attach[1].expect("an end").side
    };
    type Step = fn(&Projected) -> EditRequest;
    let steps: [(&str, Step); 4] = [
        ("deleted", |p| {
            EditRequest::new(compose::delete(&p.doc, &[ident(&p.doc, 14)]).unwrap(), "delete")
        }),
        ("hung elsewhere", |p| {
            let steps = compose::reparent(&p.doc, &[ident(&p.doc, 14)], ident(&p.doc, 2)).unwrap();
            EditRequest::new(steps, "hang")
        }),
        ("hidden", |p| {
            let hide = DocMutation::Node(NodeOp::SetHidden(true));
            request(single(DocKind::Node, hide), vec![ident(&p.doc, 14)], "hide")
        }),
        ("moved away", |p| {
            place(vec![ident(&p.doc, 14)], Vec2::new(-300.0, 115.0))
        }),
    ];
    for (what, edit) in steps {
        let mut p = two();
        assert_eq!(entered(&p), Anchor::Top, "precondition: {what}");
        let edit = edit(&p);
        p.apply(edit).unwrap();
        assert_eq!(entered(&p), Anchor::Left, "{what}");
        p.check().unwrap_or_else(|e| panic!("{what}: {e}"));
        p.doc.undo().expect("a revision to undo");
        p.sync_and_discard();
        assert_eq!(entered(&p), Anchor::Top, "{what}, undone");
        p.check().unwrap_or_else(|e| panic!("{what}, undone: {e}"));
    }
}

/// No child of a row is entered from above where the way there would run
/// through a node that the one the ray says keeps clear of: none of the row
/// is, then. They are again once that node is moved away, hidden or deleted,
/// and not once that is undone.
///
/// Controls, each red: what stands on the turned way not looked at; a family
/// not looked at again where a node that is none of it moved; nor where one
/// was deleted.
#[test]
fn test_projection_no_side_is_turned_through_another_node() {
    let mut map = row_of_seven(0, json!({}));
    let post = json!({"sections": [], "position": [480.0, 20.0], "min_size": [40.0, 30.0]});
    map["nodes"].as_array_mut().unwrap().push(node(3, None, post));
    let mut p = Projected::new(load_map(map));
    let post = ident(&p.doc, 3);
    let above = |p: &Projected| taken(p).iter().filter(|ends| ends[1] == Anchor::Top).count();
    assert_eq!(above(&p), 5, "the post in the way");
    let hide = DocMutation::Node(NodeOp::SetHidden(true));
    let steps = [
        place(vec![post], Vec2::new(480.0, -400.0)),
        request(single(DocKind::Node, hide), vec![post], "hide"),
        EditRequest::new(compose::delete(&p.doc, &[post]).unwrap(), "delete"),
    ];
    for req in steps {
        let what = req.label.clone();
        p.apply(req).unwrap();
        assert_eq!(above(&p), 7, "{what}");
        p.check().unwrap_or_else(|e| panic!("{what}: {e}"));
        p.doc.undo().expect("a revision to undo");
        p.sync_and_discard();
        assert_eq!(above(&p), 5, "{what}, undone");
        p.check().unwrap_or_else(|e| panic!("{what}, undone: {e}"));
    }
}
