// SPDX-License-Identifier: MPL-2.0

//! Projection state (design §12.2): what the projector keeps per
//! projected document element, so an update recomputes only what
//! changed and compares against what it wrote, never against a layer.

use std::cell::OnceCell;
use std::sync::Arc;

use glam::Vec2;

use crate::arena::NodeId;
use crate::document::resolve::{CarriedBinding, ResolvedText};
use crate::document::values::{Align, Anchor, Shape, ZoomWindow};
use crate::flow::{Curve, EndAir, Outline, PlacedRun, Reading, Rect, ShapedBox, ShapedRun, TrailEnd};
use crate::gfx_structs::run::GlyphRunData;
use crate::projection::fade::mixed;
use crate::projection::geometry::Opening;
use crate::projection::layers::Layer;
use crate::projection::voice::Cover;

/// What a node's drawn rings take, gathered from all of them (#436): read
/// for every end of every line there, so it is kept with the node
/// ([`NodeState::rings`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct RingInks {
    /// The box round all of them; `None` where it draws no ring.
    pub(crate) reach: Option<Rect>,
    /// Every one.
    pub(crate) inks: Arc<[Rect]>,
    /// The line of the outermost that draws any ([`RingState::line`]): what
    /// a path that ends over a hole in it stops on (#386).
    pub(crate) line: Option<Outline>,
}

/// What the projector keeps for a visible node: the facts it carries
/// down to its subtree, and where it is drawn.
#[derive(Clone, Debug)]
pub(crate) struct NodeState {
    /// The node it hangs from, `None` for a root node.
    pub(crate) parent: Option<NodeId>,
    /// How many nodes are above it: the order phase A carries in.
    pub(crate) depth: usize,
    /// Whether its children are folded away, as last projected.
    pub(crate) folded: bool,
    /// Its group in each layer, by [`Layer::index`]; `None` until the
    /// update that made it visible writes its subtree.
    pub(crate) groups: [Option<NodeId>; 5],
    /// The units it owns: its sections, its frame's rings, its connector
    /// and its links.
    pub(crate) units: Vec<NodeId>,
    /// The palette binding carried to it.
    pub(crate) binding: Option<CarriedBinding>,
    /// Its own opacity times every ancestor's.
    pub(crate) opacity: f32,
    /// The zoom window its sections and rings render in.
    pub(crate) zoom: Option<ZoomWindow>,
    /// Its own fields its carry read and no input kind names — its own
    /// opacity and its zoom window — as last carried: a touch of the node
    /// carries it again only when they changed, so a drag carries
    /// nothing. `None` until it is first carried.
    pub(crate) carried_from: Option<(f32, Option<ZoomWindow>)>,
    /// Its drawn rectangle.
    pub(crate) rect: Rect,
    /// Its resolved shape.
    pub(crate) shape: Shape,
    /// The outline its rings run around.
    pub(crate) outline: Outline,
    /// The side a line between its parent and it takes at the node, where a
    /// sibling hides the one an `auto` anchor would take, `None` where none
    /// does (#453).
    pub(crate) hidden: Option<Anchor>,
    /// What its rings take, gathered by the first that reads it
    /// ([`Projector::rings_of`](crate::projection::Projector::rings_of))
    /// after one of them is placed elsewhere or leaves, which empties it.
    pub(crate) rings: OnceCell<RingInks>,
}

impl NodeState {
    /// A node not yet carried or measured, below `parent` at `depth`.
    pub(crate) fn new(parent: Option<NodeId>, depth: usize) -> Self {
        let rect = Rect::new(Vec2::ZERO, Vec2::ZERO);
        let shape = crate::document::defaults::BUILT_IN.node.shape;
        NodeState {
            parent,
            depth,
            folded: false,
            groups: [None; 5],
            units: Vec::new(),
            binding: None,
            opacity: 1.0,
            zoom: None,
            carried_from: None,
            rect,
            shape,
            outline: crate::flow::outline(rect, shape),
            hidden: None,
            rings: OnceCell::new(),
        }
    }
}

/// Who a glyph element of a layer belongs to: what the reverse map holds.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Owner {
    /// A node's group.
    Group(NodeId),
    /// Slot `slot` of the unit `unit`.
    Run {
        /// The unit.
        unit: NodeId,
        /// Its slot.
        slot: usize,
    },
}

/// One glyph element a unit may draw.
#[derive(Clone, Debug)]
pub(crate) struct RunSlot {
    /// The layer it is drawn in.
    pub(crate) layer: Layer,
    /// The document element it draws: the section, ring, path, cap,
    /// label. Set when the unit resolves.
    pub(crate) element: Option<NodeId>,
    /// Its spans, in the order shaping numbered them: the span a glyph's
    /// span index names. Empty when it draws a `content` text.
    pub(crate) spans: Vec<NodeId>,
    /// Its element in the layer, once written.
    pub(crate) glyph: Option<NodeId>,
    /// What was last written there: what the layer holds, since the
    /// projector writes a run only through its slot.
    pub(crate) written: Option<GlyphRunData>,
    /// What the update wants there: `None` for no element.
    pub(crate) want: Option<GlyphRunData>,
}

impl RunSlot {
    /// An empty slot in `layer`.
    pub(crate) fn new(layer: Layer) -> Self {
        RunSlot {
            layer,
            element: None,
            spans: Vec::new(),
            glyph: None,
            written: None,
            want: None,
        }
    }
}

/// What a flow was shaped from: its spans' texts and resolved styles,
/// every size in points. Two equal keys shape the same run, so a key
/// that did not change reuses the shaping (#241 §3).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RunKey {
    /// The spans, in flow order.
    pub(crate) spans: Vec<(String, ResolvedText)>,
}

/// What a box flow was shaped from: its spans, its minimum size and its
/// alignment — the box's width aligns its lines.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BoxKey {
    /// The spans, in flow order.
    pub(crate) spans: Vec<(String, ResolvedText)>,
    /// The minimum size asked of the box.
    pub(crate) min: Option<Vec2>,
    /// The lines' alignment.
    pub(crate) align: Align,
}

/// A shaped path flow and the key it was shaped from.
#[derive(Clone, Debug)]
pub(crate) struct RunFlow {
    /// Shared with the projector's shaping cache (`projection::shapes`).
    pub(crate) key: Arc<RunKey>,
    pub(crate) shaped: Arc<ShapedRun>,
}

/// A shaped box flow and the key it was shaped from.
#[derive(Clone, Debug)]
pub(crate) struct BoxFlow {
    /// Shared with the projector's shaping cache (`projection::shapes`).
    pub(crate) key: Arc<BoxKey>,
    pub(crate) shaped: Arc<ShapedBox>,
}

/// A path flow as placed: the run it was given, the run placement
/// returned for it, and the placement — each kept, so an unchanged
/// placement reuses its `Arc`s and writes nothing.
#[derive(Clone, Debug)]
pub(crate) struct Placed {
    /// The run placement was given.
    pub(crate) input: Arc<ShapedRun>,
    /// The run the placement refers to: `input`, or the run placement
    /// returned (a `Fit` rescale, a filler or sides appended).
    pub(crate) run: Arc<ShapedRun>,
    /// Where each glyph sits.
    pub(crate) placed: Arc<PlacedRun>,
}

/// A label: its position along its host and its box.
#[derive(Clone, Debug, Default)]
pub(crate) struct LabelState {
    /// The label element.
    pub(crate) id: Option<NodeId>,
    /// Its resolved position along the path.
    pub(crate) t: f32,
    /// Its resolved offset from the path.
    pub(crate) offset: f32,
    /// Its shaping.
    pub(crate) flow: Option<BoxFlow>,
    /// For the label of a path, its shaping and the box of the letters of
    /// it ([`ShapedBox::ink_box`]), read of that: what words keep clear of.
    pub(crate) letters: Option<(Arc<ShapedBox>, Option<Rect>)>,
    /// Where its box centers, once placed.
    pub(crate) center: Option<Vec2>,
}

/// One flow of a path: a body, a cap, a trail or a voice's words.
#[derive(Clone, Debug, Default)]
pub(crate) struct PathFlow {
    /// The element it draws.
    pub(crate) id: Option<NodeId>,
    /// Its shaping.
    pub(crate) flow: Option<RunFlow>,
    /// Its placement.
    pub(crate) placed: Option<Placed>,
}

/// What a section keeps.
#[derive(Clone, Debug, Default)]
pub(crate) struct SectionState {
    /// Its shaping.
    pub(crate) flow: Option<BoxFlow>,
    /// Its box within its node: its offset and its shaped size.
    pub(crate) local: Option<Rect>,
    /// The box round its laid-out glyphs' cells, from its box's top-left
    /// ([`ShapedBox::text_box`](crate::flow::ShapedBox::text_box)), as
    /// last shaped.
    pub(crate) text: Option<Rect>,
    /// That box on the canvas, as last placed: what its node's region is
    /// made of (#332).
    pub(crate) drawn: Option<Rect>,
}

/// What a ring keeps.
#[derive(Clone, Debug, Default)]
pub(crate) struct RingState {
    /// The frame it belongs to.
    pub(crate) frame: Option<NodeId>,
    /// Whether its frame is drawn.
    pub(crate) visible: bool,
    /// Its frame's and its own resolved layout and fit, as last placed.
    pub(crate) resolved: Option<RingResolved>,
    /// Its spans' texts and styles, sizes as resolved (relative).
    pub(crate) spans: Vec<(String, ResolvedText)>,
    /// Its own text style, size as resolved: what a filler and sides are
    /// shaped in.
    pub(crate) text: Option<ResolvedText>,
    /// The flow.
    pub(crate) flow: PathFlow,
    /// The sum of the line heights it and the rings inside it were placed
    /// at, and how many rings that is: what the ring just outside it
    /// clears (`flow::ring_offset` over this prefix). Each ring reads only
    /// the one just inside it, so a frame's rings place in O(rings).
    pub(crate) extent: Option<(f32, u32)>,
    /// The box of each of its placed glyphs' inks, its text's measured
    /// once placed, and none for a glyph that draws nothing (#333): what
    /// its node's paths stop at (#296).
    pub(crate) inks: Vec<Rect>,
    /// The closed line through the middles of its largest beads: the curve
    /// its glyphs are laid along, as far out as it was pushed to clear its
    /// outline, and [`PlacedRun::beads`](crate::flow::PlacedRun::beads)
    /// further. `None` for a ring that is not drawn.
    pub(crate) line: Option<Outline>,
    /// The box round [`Self::inks`], kept beside them so a node's reach
    /// reads one box a ring.
    pub(crate) ink: Option<Rect>,
    /// A text ring's run as placed, and that run with its glyphs' inks
    /// measured: what its inks are read from, measured again only when
    /// placement returns another run (placement returns a text run with
    /// no ink, a run's ink being an ornament's own).
    pub(crate) inked: Option<(Arc<ShapedRun>, Arc<ShapedRun>)>,
}

/// A ring's resolution, besides its spans.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RingResolved {
    /// The frame's fields.
    pub(crate) frame: crate::document::resolve::ResolvedFrame,
    /// The ring's fit, span, sides and spacing.
    pub(crate) ring: crate::document::resolve::ResolvedRing,
}

/// What a connector or a link keeps.
#[derive(Clone, Debug, Default)]
pub(crate) struct LineState {
    /// The node it starts at and the node it ends at.
    pub(crate) ends: Option<(NodeId, NodeId)>,
    /// Whether it is drawn: its own `visible` and both ends visible.
    pub(crate) drawn: bool,
    /// Its fit, spacing and text style.
    pub(crate) resolved: Option<(crate::document::resolve::ResolvedPath, ResolvedText)>,
    /// For a body that holds letters, its shaping and its spacing, and what
    /// a line of it so spaced keeps clear ([`EndAir`]), read of the two.
    pub(crate) air: Option<(Arc<ShapedRun>, f32, Option<EndAir>)>,
    /// For its start and its end cap, its shaping and the box round its ink
    /// ([`Self::cap_ink`](LineState::cap_ink)).
    pub(crate) cap_inks: [Option<(Arc<ShapedRun>, Option<Rect>)>; 2],
    /// How far apart its ends may be: past that it is drawn as two
    /// voices (#316, #421), as it is at any distance by choice (#427).
    pub(crate) beyond: f32,
    /// Whether it is a far line by choice (#427), or by its ends farther
    /// apart than that, as its geometry stage found them.
    pub(crate) apart: bool,
    /// What it draws at each end, while it is a far line (#316, #421): by
    /// choice (#427), its ends too far apart, or its body too many glyphs.
    /// Its curves are then empty, and its first four slots want nothing.
    pub(crate) far: Option<Box<FarState>>,
    /// Its body, its start cap and its end cap.
    pub(crate) flows: [PathFlow; 3],
    /// Its label.
    pub(crate) label: LabelState,
    /// Where it leaves each of its ends, as its geometry stage found it:
    /// what the paths leaving the same side of a node are fanned by.
    pub(crate) attach: [Option<Attach>; 2],
    /// How each end leaves its junction, as the junction was last fanned
    /// (#296).
    pub(crate) fans: [Fanned; 2],
    /// What `fans` mixes, for each end that leaves beside lines of another
    /// opacity (#453): how it leaves among those at least as opaque as each
    /// number, from the highest down. None of an end among lines as opaque.
    pub(crate) among: [Vec<(f32, Fanned)>; 2],
    /// What the nodes that stand in its straight way ask of it, at the other
    /// ends of the lines it leaves each of its nodes beside (V1-B74.11 on
    /// #453), and what the shorter of those lines do that arch, to nest over
    /// them (V1-B74.12).
    pub(crate) past: [super::geometry::Past; 2],
    /// Its control points, whether it is straight, and how often it is to
    /// cross the lines beside it, as its geometry stage read them: what its
    /// junctions are untangled by.
    pub(crate) via: Vec<Vec2>,
    pub(crate) straight: bool,
    pub(crate) crossings: u8,
    /// What its label asks of its band, if it has one, as its geometry
    /// stage read it.
    pub(crate) tag: Option<Tag>,
    /// The labels of the lines of its band, its own with them, in the order
    /// of the lines, as its junction was last fanned (#443); none for a
    /// line in no band.
    pub(crate) tags: Arc<[Tag]>,
    /// Its curves, once placed: empty until then.
    pub(crate) path: Vec<Curve>,
    /// Its body's, its caps' and its label's runs as laid, every glyph:
    /// what its slots want but for what its hide stage leaves out — the
    /// glyphs, and the label, whole, the nodes it does not end at hide
    /// (#332), and the glyphs within its gap of a drawn label (#340), its
    /// own or one beside it in its band. A body of words that repeats is
    /// laid clear of those already ([`Self::opens`]).
    pub(crate) laid: [Option<GlyphRunData>; 4],
}

/// The label of a line in a band, as the lines beside it keep clear of it
/// (#443): the box round its text, the box round its letters, and the zoom
/// window it is drawn in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BandLabel {
    pub(crate) text: Rect,
    pub(crate) letters: Rect,
    pub(crate) zoom: Option<ZoomWindow>,
}

/// A label of a line in a band (#443): what the band's labels find room
/// beside one another by.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Tag {
    /// The line it labels.
    pub(crate) line: NodeId,
    /// Which of the band's lines that is, and how far beside the band's
    /// middle it runs ([`Banded::aside`]).
    pub(crate) at: usize,
    pub(crate) aside: [f32; 2],
    /// How opaque the line is drawn: it parts the labels beside its own as far.
    pub(crate) opacity: f32,
    /// Its box.
    pub(crate) size: Vec2,
    /// How far beside its line it stands, positive as `aside` is, where the
    /// map does not say how far along it; `None` for one whose place the
    /// map gives, which keeps it.
    pub(crate) free: Option<f32>,
}

/// How a far line's trail leaves its node (#427): the free room it takes
/// there.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Lean {
    /// Where it starts.
    pub(crate) stand: super::geometry::Stand,
    /// How far its way turns from the way to the other node.
    pub(crate) turn: f32,
}

/// How one end of a path leaves its junction (#296), as the junction's
/// fan and [`untangle`](super::geometry::untangle) set it: where the paths
/// there are not all as opaque, mixed of what it is among those of each
/// opacity ([`Levels`](super::fade::Levels)).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Fanned {
    /// How far from the middle of its side it starts
    /// ([`places`](super::geometry::Shared)).
    pub(crate) at: Vec2,
    /// The turn from the side's normal.
    pub(crate) turn: f32,
    /// How far out the path runs as it leaves, and how far out its first
    /// glyph is held, its center along the path: as far, but in a band with
    /// caps, as [`fan`](super::geometry::fan) says.
    pub(crate) hold: f32,
    pub(crate) first: f32,
    /// The share of its handles it keeps, from `1`; the path takes the
    /// smaller of its two ends'. All of it for a line of a band, which eases
    /// by its room.
    pub(crate) handles: f32,
    /// How much of the room ahead of it it leaves to the path's other end, as
    /// [`shorts`](super::geometry::shorts) says.
    pub(crate) short: f32,
    /// How long its handles are at least, as times of its way, where it arches
    /// ([`Arch`](super::geometry::Arch)).
    pub(crate) reach: f32,
    /// How far the path is alone on its side, and one of marks: `1`, or as
    /// far as those beside it are not drawn. It answers the turn of its other
    /// end as far ([`answer`](super::geometry::answer)).
    pub(crate) alone: f32,
    /// What of `turn` is from as far as it is alone.
    pub(crate) lean: f32,
    /// How far a line of words leaves the junction, this path or another:
    /// `1` beside one drawn whole, `0` beside none. What is not laid as whole
    /// glyphs is held out as they are as far (#431).
    pub(crate) worded: f32,
    /// Its place among the lines between the same two sides, where there
    /// are more than it (#438).
    pub(crate) band: Option<Banded>,
}

/// A line's place in the band that the lines between the same two sides of
/// the same two nodes draw together (#438): beside the way one line alone
/// would take between them, the band's middle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Banded {
    /// How far beside the middle it runs, positive to the right of the way
    /// from the node of the lower ident to the other, seen on the screen: with
    /// the least air between the band's lines, and with all of it.
    pub(crate) aside: [f32; 2],
    /// How far there is a band: `1`, or as far as the lines beside it are
    /// drawn. As far its middle is the band's, and the line's own way alone
    /// for the rest.
    pub(crate) share: f32,
    /// What the other paths at this end's node leave the band
    /// ([`band_room`](super::geometry::band_room)); the line keeps to the smaller
    /// of its two ends'.
    pub(crate) room: super::geometry::Room,
    /// How the middle leaves this end: its turn from the side's normal, and
    /// how far it runs straight.
    pub(crate) turn: f32,
    pub(crate) lead: f32,
    /// How far from the middle the line starts at this end.
    pub(crate) off: Vec2,
    /// How far the band arches as one past a node in its way
    /// ([`Arch`](super::geometry::Arch)).
    pub(crate) arches: f32,
    /// How it winds about the middle, where the band's lines cross (#443):
    /// it runs side by side with them otherwise.
    pub(crate) weave: Option<super::geometry::Weave>,
    /// How the band opens at this end, where one of its lines has a cap here
    /// (ruling V1-B49.5); `None` where it ends as the fan has it.
    pub(crate) open: Option<Opening>,
}

impl Default for Fanned {
    fn default() -> Self {
        Fanned {
            at: Vec2::ZERO,
            turn: 0.0,
            hold: 0.0,
            first: 0.0,
            handles: 1.0,
            short: 0.0,
            reach: 0.0,
            alone: 0.0,
            lean: 0.0,
            worded: 0.0,
            band: None,
        }
    }
}

impl Fanned {
    /// What an end is that has its share of each of `parts`, in the order of
    /// [`Levels::parts`](super::fade::Levels::parts). Nothing of none.
    pub(crate) fn mixed(parts: &[(f32, Fanned)]) -> Fanned {
        let last = parts.last().map_or_else(Fanned::default, |part| part.1);
        let mix = |of: fn(&Fanned) -> f32| mixed(parts.iter().map(|(share, fan)| (*share, of(fan))));
        let banded = || parts.iter().filter_map(|(share, fan)| Some((*share, fan.band?)));
        // Lines alone in the other parts stand beside nothing there.
        let share = mix(|fan| fan.band.map_or(0.0, |band| band.share));
        let aside = [
            mix(|fan| fan.band.map_or(0.0, |band| band.aside[0])),
            mix(|fan| fan.band.map_or(0.0, |band| band.aside[1])),
        ];
        let within = |of: fn(&Banded) -> f32| mixed(banded().map(|(part, band)| (part / share, of(&band))));
        // Where its band does not open it leaves the node at one point with
        // the others, moved nowhere.
        let opens = || (parts.iter()).map(|(share, fan)| (*share, fan.band.and_then(|band| band.open)));
        let open: f32 = opens().filter(|part| part.1.is_some()).map(|part| part.0).sum();
        let opening = |of: fn(&Opening) -> f32| {
            mixed(opens().map(|(share, opening)| (share, opening.map_or(0.0, |opening| of(&opening)))))
        };
        Fanned {
            at: Vec2::new(mix(|fan| fan.at.x), mix(|fan| fan.at.y)),
            turn: mix(|fan| fan.turn),
            hold: mix(|fan| fan.hold),
            first: mix(|fan| fan.first),
            handles: mix(|fan| fan.handles),
            short: mix(|fan| fan.short),
            reach: mix(|fan| fan.reach),
            alone: mix(|fan| fan.alone),
            lean: mix(|fan| fan.lean),
            worded: mix(|fan| fan.worded),
            band: last.band.map(|band| Banded {
                aside,
                share,
                turn: within(|band| band.turn),
                lead: within(|band| band.lead),
                off: Vec2::new(
                    mix(|fan| fan.band.map_or(0.0, |band| band.off.x)),
                    mix(|fan| fan.band.map_or(0.0, |band| band.off.y)),
                ),
                arches: within(|band| band.arches),
                open: (open > 0.0).then(|| Opening {
                    aside: [opening(|o| o.aside[0]), opening(|o| o.aside[1])],
                    at: mixed(opens().filter_map(|(share, opening)| Some((share / open, opening?.at)))),
                    over: [opening(|o| o.over[0]), opening(|o| o.over[1])],
                }),
                ..band
            }),
        }
    }
}

/// A junction (#296): the paths that leave one side of a node, or with no
/// side the voices at a node.
pub(crate) type JunctionKey = (NodeId, Option<crate::document::values::Anchor>);

/// Where one end of a connector or a link leaves its node (#296):
/// the side of the node's reach box, the side's midpoint and outward
/// normal, and what the paths that share the side are fanned by, each read
/// of its body alone: what its cap asks for is beside them (`cap`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Attach {
    /// The node.
    pub(crate) node: NodeId,
    /// Its ident, which the map's file has: what the way of a band is told by.
    pub(crate) ident: crate::document::ids::NodeIdent,
    /// The side, never [`Anchor::Auto`].
    pub(crate) side: crate::document::values::Anchor,
    /// Whether the side was found, not set: a far line's voice is bound to
    /// none (#427).
    pub(crate) free: bool,
    /// The side's midpoint.
    pub(crate) point: Vec2,
    /// The side's outward normal.
    pub(crate) normal: Vec2,
    /// The least turn between this path and a neighbor leaving the same
    /// point at which their first glyphs clear each other by this path's
    /// own gap. For a line of words a half turn, which no fan opens to: its
    /// words are always held out.
    pub(crate) spread: f32,
    /// How far apart this path's first glyph's center and a neighbor's
    /// must be to clear each other by this path's own gap, side by side
    /// or across a slope: the gap and the glyph's diagonal, what
    /// [`spread`](Self::spread) is reckoned for. For a line of words, the room the
    /// whole line takes across itself ([`EndAir::across`]).
    pub(crate) clear: f32,
    /// Its marks, which a fan holds its first glyphs out to clear; `None` for
    /// a line of words.
    pub(crate) mark: Option<super::geometry::Mark>,
    /// How far the path runs straight from the side before it bends: its
    /// first two glyphs' reach.
    pub(crate) lead: f32,
    /// How tall its glyphs stand, which the air between the lines of a band
    /// is measured by (#438).
    pub(crate) tall: f32,
    /// How far from a node its middle line runs where the node hides none of
    /// its glyphs: half as tall as they stand, and the gap it keeps.
    pub(crate) clears: f32,
    /// What it is made of where the lines beside it cross it (#443); `None`
    /// for one whose text is not repeated, which none crosses.
    pub(crate) strand: Option<super::geometry::Strand>,
    /// What changes with its cap here, where it has one that draws.
    pub(crate) cap: Option<Capped>,
}

/// What the end of a path with a cap is fanned by, the cap its first glyph
/// (ruling V1-B49.5): as the fields of [`Attach`] of the same names, which
/// its body alone gives.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Capped {
    /// How much room the cap takes along the side, and away from it.
    pub(crate) size: Vec2,
    pub(crate) spread: f32,
    pub(crate) clear: f32,
    pub(crate) mark: Option<super::geometry::Mark>,
    pub(crate) lead: f32,
}

impl Attach {
    /// The end as its cap has it, if it has one: what a path in no band
    /// leaves by. The lines of a band run by their bodies, and only open for
    /// a cap ([`Opening`]). O(1).
    pub(crate) fn with_cap(self) -> Attach {
        let Some(cap) = self.cap else { return self };
        Attach {
            spread: cap.spread,
            clear: cap.clear,
            mark: cap.mark,
            lead: cap.lead,
            ..self
        }
    }

    /// The end at the place its fan has for it. O(1).
    pub(crate) fn placed(&self, fan: &Fanned) -> Attach {
        Attach {
            point: self.point + fan.at,
            ..*self
        }
    }

    /// The gap it keeps to a line beside it, and how much room its first
    /// glyph, its cap if it has one, takes across a way that leaves the side
    /// `turn` from its normal. O(1).
    pub(crate) fn beside(&self, turn: f32) -> (f32, f32) {
        let (ahead, across) = turn.sin_cos();
        let over = |size: Vec2| across.abs() * size.x + ahead.abs() * size.y;
        let (gap, body) = match self.mark {
            Some(mark) => (mark.gap, over(Vec2::new(mark.across, mark.ahead))),
            None => ((self.clear - self.tall).max(0.0), self.tall),
        };
        (gap, body.max(self.cap.map_or(0.0, |cap| over(cap.size))))
    }
}

/// One end of a far line (#421): a voice.
#[derive(Clone, Debug, Default)]
pub(crate) struct EndState {
    /// The few beats of the line drawn here, as they are read away from its
    /// node, and as they are read toward it: one of them for a line of
    /// marks; both of one of letters, whose lean says which is drawn. Then
    /// the same two for a steep way, where the text is laid in another
    /// order there ([`TrailLay::read`](crate::flow::TrailLay)).
    pub(crate) trails: [TrailFlow; 4],
    /// The placement of the one drawn.
    pub(crate) trail: Option<Placed>,
    /// The words past its trail.
    pub(crate) words: PathFlow,
    /// Its label.
    pub(crate) label: LabelState,
    /// Where its words center, once placed, or its trail's last ink, or,
    /// with neither, where it is anchored; at the end of a line of one mark,
    /// that mark.
    pub(crate) center: Option<Vec2>,
}

/// A shaping of a trail.
#[derive(Clone, Debug, Default)]
pub(crate) struct TrailFlow {
    pub(crate) flow: Option<RunFlow>,
    /// Its run with its inks.
    pub(crate) inked: Option<Arc<ShapedRun>>,
    /// Whether it is laid from its last glyph back
    /// ([`TrailLay::last`](crate::flow::TrailLay)).
    pub(crate) last: bool,
    /// Whether they are laid in the order they are read in
    /// ([`TrailLay::read`](crate::flow::TrailLay)).
    pub(crate) read: bool,
}

impl EndState {
    /// Whether it has a trail.
    pub(crate) fn trails(&self) -> bool {
        self.trails.iter().any(|trail| trail.inked.is_some())
    }
}

/// What a line drawn as two voices keeps (#316, #421).
#[derive(Clone, Debug, Default)]
pub(crate) struct FarState {
    /// The voice at its start, and the one at its end.
    pub(crate) end: [EndState; 2],
    /// How a line of letters would be read, drawn whole with no path beside
    /// it: what its trails are read by.
    pub(crate) thread: Option<Reading>,
    /// The nodes whose voices' junction each end is in.
    pub(crate) at: [Option<NodeId>; 2],
    /// Where each end's voice starts with nothing in its way: where its
    /// node's outline faces the other node, or, at a set anchor, at that
    /// side's middle (#427).
    pub(crate) own: [super::geometry::Stand; 2],
    /// Where each end's trail starts and how far it turns, to keep clear of
    /// what is there.
    pub(crate) lean: [Lean; 2],
    /// What each end draws with nothing in its way, as laid when the two
    /// were measured against each other (#436): what its node's voices are
    /// leaned from, and what is drawn of one that leans nowhere. The first
    /// alone of a line whose ends share one.
    /// `None` for one that draws nothing.
    pub(crate) voices: [Option<Voice>; 2],
    /// Where its voices stand in each round of giving way (#453), before
    /// any gives way in it.
    pub(crate) rounds: [Round; super::voice::ROUNDS],
    /// Whether its nodes nearly touch, so its ends share one mark in the
    /// middle between them, its start's (#427).
    pub(crate) shared: bool,
    /// How far each end may reach from where it starts on the way to where
    /// the other does, whichever way its trail turns.
    pub(crate) room: [f32; 2],
    /// Its runs as laid, in its voices' slots' order: what its hide stage
    /// leaves its glyphs behind other nodes out of, as it does of
    /// [`LineState::laid`].
    pub(crate) laid: [Option<GlyphRunData>; 6],
}

/// Where the two voices of a far line stand in one round of giving way
/// (#453), and whether they stay there.
#[derive(Clone, Debug, Default)]
pub(crate) struct Round {
    /// How each end's trail leaves its node there.
    pub(crate) lean: [Lean; 2],
    /// What each end covers there, which the voices at other nodes give way
    /// to, as [`Projector::places`](super::Projector) holds it. That of the
    /// one mark of a line whose ends share one is at its start.
    pub(crate) places: [Vec<Cover>; 2],
    /// Whether each end gives that place up to a voice at another node that
    /// stays, as each pass of settling it found
    /// ([`SETTLED`](super::voice::SETTLED)).
    pub(crate) settled: [[bool; super::voice::SETTLED]; 2],
}

impl Round {
    /// Whether its end `k` gives its place up to a voice at another node.
    /// O(1).
    pub(crate) fn gives(&self, k: usize) -> bool {
        self.settled[k][super::voice::SETTLED - 1]
    }
}

impl FarState {
    /// How its end `k` lies with nothing in its way. O(1).
    pub(crate) fn own_lean(&self, k: usize) -> Lean {
        Lean {
            stand: self.own[k],
            turn: 0.0,
        }
    }

    /// Whether the voice at its end `k` goes its own way as `lean` says, so
    /// [`Self::voices`] holds it. O(1).
    pub(crate) fn unleaned(&self, k: usize, lean: Lean) -> bool {
        lean.turn == 0.0 && lean.stand == self.own[k]
    }
}

/// What a far line draws at one of its ends, as it lies (#421).
#[derive(Clone, Debug)]
pub(crate) struct Voice {
    /// What its trail is laid of, the trail, and where that ends.
    pub(crate) run: Arc<ShapedRun>,
    pub(crate) trail: PlacedRun,
    pub(crate) end: TrailEnd,
    /// The boxes of its words, and of its label.
    pub(crate) words: Option<Rect>,
    pub(crate) label: Option<Rect>,
}

/// What a unit is, and what it keeps.
#[derive(Clone, Debug)]
pub(crate) enum UnitBody {
    /// A section: one box run in the sections layer.
    Section(SectionState),
    /// A ring: one path run in the frames layer.
    Ring(Box<RingState>),
    /// A connector or a link: body, start cap, end cap in the
    /// connections layer, its label in the labels layer.
    Line(Box<LineState>),
}

impl UnitBody {
    /// Whether any shaping the unit keeps looked for its text in every
    /// face the font system holds ([`ShapedRun::last_pass`]). O(its flows).
    pub(crate) fn reached_last_pass(&self) -> bool {
        let shaped = |flow: &Option<RunFlow>| flow.as_ref().is_some_and(|flow| flow.shaped.last_pass);
        let run = |flow: &PathFlow| shaped(&flow.flow);
        let boxed = |flow: &Option<BoxFlow>| flow.as_ref().is_some_and(|flow| flow.shaped.last_pass);
        match self {
            UnitBody::Section(section) => boxed(&section.flow),
            UnitBody::Ring(ring) => run(&ring.flow),
            UnitBody::Line(line) => {
                line.flows.iter().any(run)
                    || boxed(&line.label.flow)
                    || line
                        .far
                        .iter()
                        .flat_map(|far| &far.end)
                        .any(|end| run(&end.words) || end.trails.iter().any(|trail| shaped(&trail.flow)))
            }
        }
    }

    /// The two voices the unit draws in place of a path (#421), to change.
    /// O(1).
    pub(crate) fn far_mut(&mut self) -> Option<&mut FarState> {
        match self {
            UnitBody::Line(line) => line.far.as_deref_mut(),
            _ => None,
        }
    }

    /// Drop every shaping the unit keeps, its placements left as they
    /// are: what makes its next resolution shape again, though its keys
    /// are unchanged, when the faces they name have changed (#329,
    /// `Projector::update_faces`). Its placement compares what it lays
    /// with what it laid, so a run that comes out the same writes
    /// nothing. O(its flows).
    pub(crate) fn forget_shapings(&mut self) {
        match self {
            UnitBody::Section(section) => section.flow = None,
            UnitBody::Ring(ring) => ring.flow.flow = None,
            UnitBody::Line(line) => {
                for flow in &mut line.flows {
                    flow.flow = None;
                }
                line.label.flow = None;
                if let Some(far) = &mut line.far {
                    far.voices = [None, None];
                }
                for end in line.far.iter_mut().flat_map(|far| &mut far.end) {
                    for trail in &mut end.trails {
                        trail.flow = None;
                    }
                    end.words.flow = None;
                    end.label.flow = None;
                }
            }
        }
    }
}

/// The layers of a line's slots, in slot order. While it is drawn as
/// two voices, [`VOICE_SLOTS`] come after them (#316).
pub(crate) const LINE_SLOTS: [Layer; 4] = [
    Layer::Connections,
    Layer::Connections,
    Layer::Connections,
    Layer::Labels,
];

/// The layers of a far line's voices: the words and the label at its start,
/// then at its end.
pub(crate) const VOICE_SLOTS: [Layer; 4] = [Layer::Voices; 4];

/// The layers of a far line's two trails (#421), after those.
pub(crate) const TRAIL_SLOTS: [Layer; 2] = [Layer::Connections; 2];

/// A unit: a document element the projector projects into glyph
/// elements of its own — a section, a ring, a connector or a link.
#[derive(Clone, Debug)]
pub(crate) struct ProjectedUnit {
    /// The node whose group holds its glyph elements.
    pub(crate) node: NodeId,
    /// Its glyph elements.
    pub(crate) slots: Vec<RunSlot>,
    /// Slots given up — a far line drawn along its path again — whose
    /// elements the next write removes.
    pub(crate) retired: Vec<RunSlot>,
    /// What it keeps.
    pub(crate) body: UnitBody,
    /// The fields of its own element its resolution read and no input
    /// kind names, as last resolved: a touch of the element resolves it
    /// again only when they changed, and otherwise only places it.
    pub(crate) own: OwnFields,
}

/// The fields of a unit's own element that its resolution reads and that
/// no [`InputKind`](crate::document::deps::InputKind) names. A touch of
/// the element with these unchanged changed only what placement reads
/// — a section's offset, a path's anchors, control points and zoom
/// window — so it is placed and not resolved (B1's granularity note; the
/// review of #317). A label's own fields are all named by an
/// input kind, so it has none here.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum OwnFields {
    /// Not resolved yet.
    #[default]
    Unread,
    /// A section's minimum size and alignment: its shaping key's.
    Section {
        /// Its `min_size`.
        min: Option<Vec2>,
        /// Its `align`.
        align: Option<crate::document::values::Align>,
    },
    /// A ring: nothing beyond what its input kinds name.
    Ring,
    /// A path's visibility, and a link's target.
    Path {
        /// Its `visible`.
        visible: bool,
        /// A link's `to`; `None` for a connector.
        link: Option<NodeId>,
    },
}

impl OwnFields {
    /// The fields `element` holds now, as a unit of its kind reads them.
    pub(crate) fn of(element: &crate::document::element::DocElement) -> OwnFields {
        use crate::document::element::DocElement as E;
        match element {
            E::Section(s) => OwnFields::Section {
                min: s.min_size,
                align: s.align,
            },
            E::Ring(_) => OwnFields::Ring,
            E::Connector(c) => OwnFields::Path {
                visible: c.path.visible,
                link: None,
            },
            E::Link(l) => OwnFields::Path {
                visible: l.path.visible,
                link: Some(l.to),
            },
            _ => OwnFields::Unread,
        }
    }
}

/// The slots a unit of `body`'s kind has.
fn slots_for(body: &UnitBody) -> Vec<RunSlot> {
    match body {
        UnitBody::Section(_) => vec![RunSlot::new(Layer::Sections)],
        UnitBody::Ring(_) => vec![RunSlot::new(Layer::Frames)],
        UnitBody::Line(_) => LINE_SLOTS.iter().map(|&l| RunSlot::new(l)).collect(),
    }
}

impl ProjectedUnit {
    /// A unit of `body` owned by `node`, with the slots its kind has.
    pub(crate) fn new(node: NodeId, body: UnitBody) -> Self {
        ProjectedUnit {
            node,
            slots: slots_for(&body),
            retired: Vec::new(),
            body,
            own: OwnFields::Unread,
        }
    }

    /// Take the slots of a line's two voices: empty, after its own.
    /// O(1).
    pub(crate) fn add_far_slots(&mut self) {
        self.slots.extend(
            VOICE_SLOTS
                .iter()
                .chain(&TRAIL_SLOTS)
                .map(|&layer| RunSlot::new(layer)),
        );
    }

    /// Give those slots up again, those that hold an element retired for
    /// the next write to remove. O(1).
    pub(crate) fn drop_far_slots(&mut self) {
        let gone = self.slots.drain(LINE_SLOTS.len()..);
        self.retired.extend(gone.filter(|slot| slot.glyph.is_some()));
    }
}
