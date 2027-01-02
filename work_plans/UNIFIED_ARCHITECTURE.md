# Unified Architecture — one mutation engine for data and view

**Status:** design, under review. Nothing here is implemented yet.
**Epics:** V1 (this design), #230, and V2 (deferred features), #258 —
indexed in [`UNIFIED_ARCHITECTURE_ISSUES.md`](./UNIFIED_ARCHITECTURE_ISSUES.md).
**Delivery:** an integration branch, `epic/unified-mutations`; `main`
receives one switch-over merge when V1 is complete (§17).
**Compatibility:** none. The app has no users. The file format, the
mutation format, the in-memory model and every internal API are
redesigned to fit one architecture; nothing is kept to cater to the
current shape.

This document is the single reference every V1 sub-issue points to.
Where a sub-issue and this document disagree, this document wins
until it is amended — and it is amended in the same PR that changes
the decision, never after.

---

## §0 Decision log

The decisions below were made with the project owner and are not
reopened by implementation sub-issues. Each names the section that
develops it.

| # | Decision | § |
|---|---|---|
| D1 | The document itself becomes a baumhard `Tree`, mutated by the same engine as the glyph trees. No reverse sync from view to data, ever. | §3, §5 |
| D2 | Text is a sequence of **span** elements (text + style), not ranges over a string. | §5, §6 |
| D3 | Structure is the tree in memory; in the file it is a flat pre-order list naming parents (D30). Nodes carry a compact integer `id`, used for references (a node's `parent` among them) and external addressing. In memory, identity is the arena `NodeId`. | §5, §7 |
| D4 | The file format is strict, typed JSON with a single `format` integer; nodes are flat (D30). Unknown fields are a load error. | §7 |
| D5 | A saved node `size` is the user's explicit size and acts as a **minimum**; the node grows to fit its content. Fitted sizes are derived, never saved. | §5, §12 |
| D6 | Two kinds of map behavior, separate types in code and separate lists in the file: **Edits** (change the map, saved, undoable) and **Presentations** (perform the map, never saved). | §10 |
| D7 | A map exposes **verbs**: named step sequences that triggers, links, the console and IPC invoke. Map verbs replace the map- and node-level macro tiers. | §11 |
| D8 | Frames, connections, sections and labels are all **TextFlows**: spans laid out in a box or along a path. A frame is text along the node's outline; a connection is text along its curve. | §6 |
| D9 | Glyphs are never rotated. Curves are made by **positioning** upright glyphs, the way ASCII art makes curves. | §6 |
| D10 | Frame fit mode, start point and direction are per-frame settings. Frames hold rings (stanzas). Frame font size is relative to the node's size. There is no "grow the node" fit mode for frames; `fit` scales both font size and spacing so the text goes around exactly once. | §6 |
| D11 | Corner radius is a percentage of half the node's shorter side: 0% sharp, 100% fully round (circle on a square, pill on a rectangle). Capped at 100. | §6 |
| D12 | **One background; every other color comes from glyphs** (replaces "the node background stays a shader fill, shaped to match the frame, with a configurable soft fade"; owner, recorded on #230, V1-B12 #298). The owner: "screw background colors for nodes. It's not necessary, and it would break the ascii art feel. Let's just go for a single background color, default black, and all other colors come from glyphs". A map has exactly one `background`, a literal or a theme variable, `#000000` when unset, and every frame is cleared to it. Every other pixel a map draws is a glyph's: text, frames, rings, connectors, links, labels, ornaments. No node, section or palette group has a fill, the glyph layers have no fill element, and the renderer has no content fill pass. A literal background is opaque (an alpha is refused); a theme variable's alpha is not applied. | §5.6, §7.1, §13.3 |
| D13 | Deleted, not deferred: node `notes`, underline, node `layout`, `show_shadow` (shadow is deferred to V2), border `padding`, edge `width`, edge `line_style`, the `OnKey` trigger, `corner_radius_percent` / `frame_thickness` as they exist today (replaced by D10/D11). Edge width and line style are expressed through connection content and relative size. | §5 |
| D14 | Kept and made real: bold, italic, per-span font size, hyperlinks (links target a URL or a verb), node-level hover. | §5, §11 |
| D15 | Every stage after load does work proportional to what changed. No full-scene rebuild, scan or signature pass on an edit. | §2, §12, §13 |
| D16 | Delivery on an integration branch; `main` gets one merge. `main` is frozen for the duration — no fixes land there. Features may be temporarily absent on the branch between the cut-over and their sub-issue; `main` never sees that. | §17 |
| D17 | Presentations change fields only — never structure — but they may **hide** nodes and change their **opacity**, so a map can expand sequentially for the viewer. | §5.6, §10.2 |
| D18 | Undo history is bounded: default 50 entries, configurable in the user's `settings.json`. | §8.2 |
| D19 | The file extension is `.mandala.json`. | §7.2 |
| D20 | Keys bound to map verbs wait for the V2 trigger design. | §11.2 |
| D21 | The theme stores its variants and the *name* of the active one; the live values are read from the active variant, never stored as a second copy. | §5.3, §7 |
| D22 | A path is always a line: a Connector (the line to the parent) and a Link (a line to any other node) differ in where they end, not in form. A parent-child relation not drawn whole is a connector with `far: true` (D36). `edge_type` no longer exists. Replaces "shown as a portal is a hidden connector plus a portal link": there is no portal (owner, #427, ruling B64.1). | §5.6 |
| D23 | Neither pan nor zoom re-projects anything; screen-space min/max connection font sizes are dropped from V1 (V2-13). | §12.4 |
| D24 | `GlyphModel` (and its `GlyphMatrix` / `GlyphLine` / `GlyphComponent` family, its commands and deltas) stays, as a first-class part of the glyph instantiation: models are stamped onto an area and have their own operations, and they are meant for building animations. V1 keeps them working and tested; it adds no use of them. Stamping models from presentations is V2-14. | §4.2, §18 |
| D25 | A Frame element is **shown unless it says otherwise**: the built-in `visible` is `true`. A node with no Frame element draws no frame. | §5.6, §7 |
| D26 | Box flows (sections, labels) break lines at `\n` only; the box grows to fit (D5). Automatic wrapping is not in V1. | §6.1 |
| D27 | A verb target naming a node id that does not exist is **skipped at run time with a logged warning**, never a load error. Deleting a node a verb names is an ordinary delete. | §11.1 |
| D28 | **One open transaction, and who yields.** While an interactive transaction is open (text editor session, drag or resize, color picker, frame preview), any other `apply` or `begin` is refused and the user sees a short status message; a verb's `Edit` step in that state is skipped with a warning. An animated edit is not interactive: any new `apply` or `begin` first fast-forwards it to its end and commits it, then proceeds. | §9 |
| D29 | **Untrusted input is fuzzed, permanently.** Maps are shared with strangers, so every untrusted-input boundary (the `.mandala.json` loader, map-borne edits, presentations and verbs, shaping of arbitrary text, IPC frames) has a coverage-guided fuzz target (`fuzz/`, cargo-fuzz, outside the workspace), run as a short smoke on PRs and nightly once V1 is on `main`. Every finding becomes a stable regression test in `./test.sh`. Infrastructure and the loader target: V1-B8 (#278). | §16, §20 |
| D30 | **The file's node list is flat** (amends D3/D4; owner, #236). `nodes` is one array in depth-first pre-order; a node names its parent by `id` in `parent` (absent on a root) and has no `children` key. Pre-order is the one spelling and is checked in one pass; sibling order is order of appearance, so a subtree is one contiguous block. JSON nesting no longer grows with tree depth, and depth has **no bound of its own** (owner, #236 R13): like map size, it is limited only by memory. Every tree walk is iterative and linear in depth (§20 rule 11). | §7, §20 |
| D31 | **A saved node is a block, one line per key** (owner, #236 Q2 option B, R20). After the two-space pretty-printed header, each node is `    {`, then one line per key it has (six spaces, `"key": value` in compact form, in schema order), then `    }`. A value never spans two lines, so a changed key is one changed line, and edits to keys of one node that are not on adjacent lines merge cleanly. Two edits to neighboring keys, or an edit to a node's last key while another branch appends a key after it, are one git conflict, as for any line-based text. The layout lives in the saver's writer alone. | §7.1 |
| D32 | **New ids start above every id the map names** (amends §5.2's id rule; owner, #236 Q3 option B, R20). The counter is still not saved. At load it starts one above the highest node id and above every node id a verb or presentation target names, so a verb or presentation can never be silently retargeted to a new node after a reload. The named ids come from one hook, `ids::idents_named_by`, which V1-D1 to V1-D3 (#250–#252) extend when definitions gain targets. | §5.2, §7.2 |
| D33 | **Path text is readable** (owner, #291; rulings R25, R25.1, R26, R27, R28, R31, R32, R33, R33.1, R34, B52.2, B52.5, B65.1). Every path flow reads left to right or top to bottom, and a text written right to left is its mirror image, right to left or top to bottom (B65.1, #430; §6.2 step 7). The owner, on the README samples: "In the sample images, the words are always backwards at the bottom. It's impossible to read basically. Can we instead try to make the text always straight forward?" Asked whether to keep the old look as an option: "Readable always, no option (Recommended)". **A frame's text is two lines along the outline's diagonal halves** (R27, R32, R33, R33.1, R34): a ring in `once`, `spread` or `fit` is parted into two lines as R27 parts it — the owner: "Couldn't it be formatted smarter like, defining lines for each halve, rather than one line that must be fitted to both" — and `fit` sizes it against the level parts of the outline (R27, R28); each line then follows its half of the outline split on the diagonal, the first from the top-left over the top and down the right side, the second down the left side and along the bottom, glyphs upright, so every steep run reads down — the owner: "It should follow the path of its halve, this should be adjustable in the solution". Each line is tracked evenly by its letters' inks (R31's pairwise rule, R32); `span` sets how far along its half it reaches, from its font's own gap at `natural` to the whole half at `whole`; each junction is a break of two word gaps, and `sides` sets an ornament in it (R33.1). **A pattern and a connector read stretch by stretch** (R25, R25.1, R26): on a `repeat` ring and on every connector, a leftward or upward stretch's glyphs are placed in reverse, so a loop reads like a seal, and a word is never torn across two stretches. It is the only behavior, with no field and no option. | §6.2, §6.4 |
| D34 | **Connector geometry** (owner, #296, answered on #326). Control points are points the path passes through, at most 8, each an offset from its place along the line between the ends (amends §5.6's "0, 1 or 2 Bézier control points"); a path may instead be `straight`, one segment between its ends' side midpoints, with no control points; at a shared side it keeps the direction it leaves in, and the others fan round it, each path held out as its own neighbors need and never past a quarter of its chord (#326 review); two straight paths that leave a side in exactly one direction cannot be told apart and overlap, a question put to the owner. A connector's `repeat` ornament is whole glyphs with every gap between two inks the same, box to box, whichever way the path runs (amends §6.2/§6.4's box-step walk that cut its last copy). The paths that leave one side of a node fan from its midpoint and keep clear of each other along their whole length, so an insert or a remove there lays that side's paths again, and a drag that keeps their order lays the one dragged (amends the ruling that a connector never reads its parent's row, B7.5 on #241). | §5.6, §6.4, §12.3 |
| D35 | **Replacing a font also rewrites the definitions that name it** (owner, #392; the one exception to §5.7). `font replace` rewrites an installed family in the map's edits and presentations, and so in what its verbs run, in the same undo step as the elements. The definitions moved from beside the tree into the Map element, so the change goes through the one engine as an op and is journaled and undone like any other. | §5.7, §9 |
| D36 | **A far line is drawn at its two ends alone** (owner, #316, #421, #427). A connector or a link is far when it says so (`far: true`, ruling B64.1), when its two ends, as laid out, lie further apart than a distance in map units, or when its lay needs more than 16,384 glyphs, where that lay stops (ruling B19.1). The distance is a map-wide default a map can override (`defaults.far_beyond`, built in 50,000, with no maximum; ruling B19.1). At each of its nodes it draws a far voice (ruling B61.1): a trail of the line itself that grows smaller and dimmer toward the other node, and past it that node's first words. An unanchored voice starts where its node faces the other (B64.3); where room is short the trails shorten before the words go (B64.4); its texts keep clear of other nodes, and of two voices at different nodes that come too near each other one stays where it is and the other gives way (B64.5, B74.1), and, as the weakest wish, of every line drawn whole (B64.7); its trail goes farther rather than through a fan of lines (B74.7); two nodes that nearly touch share one mark (B64.6). It holds no place on a side, so when a line crosses the limit its neighbors may straighten a little (B64.2, replacing "no other line moves"). Only the drawing differs: the model, the file and edits keep the line. This replaces the portal, a second form of a link with a marker of its own at each end (`kind`, `ends`, `border_t`, `◈`), which is gone, and with it, on purpose, placing an end by hand and a caption per end. | §6.2, §12.1, §12.3 |

---

## §1 Why

Research for this design (October 2026) found that baumhard's
mutation system — the part of the project with the most thought in
it — is used only for the view, while the data model is edited by
hand-written Rust. The two have drifted since the second day of the
project. The specific findings:

1. **The engine is generic in name only.** `Tree<T, M>` has type
   parameters, but the walker (`walk_tree_from`), `MutatorTree::apply_to`,
   `Predicate`, `GfxMutator`, `Mutation`, `MutatorNode` and
   `mutator_builder::build` are all written against `GfxElement`
   and its `GlyphArea` / `GlyphModel` fields. Baumhard *cannot*
   mutate anything but glyphs. An agent that wanted to change data
   through a mutation had nothing to call — the technical root of the
   drift.
2. **The model is not a tree.** `MindMap.nodes` is a flat
   `HashMap<String, MindNode>` plus `edges: Vec<MindEdge>`. Structure
   is stored three times — `parent_id`, `parent_child` edges and the
   Dewey id — and reparent already lets them disagree
   (`format/ids.md` §"ID stability across reparent").
3. **Writes have no funnel.** About 70 non-test sites write the model
   directly, under 13 `UndoAction` variants and four undo-envelope
   helpers. Animation ticks, edge-handle drag drains and the load-time
   grow passes write with neither undo nor `mark_dirty`. A
   multi-selection edit pushes one undo entry per target.
4. **The node tree is rebuilt on nearly every commit** — including
   every advancing animation tick and every hover-target change in
   Reparent/Connect mode — and the renderer re-shapes every node
   buffer each time. The eight canvas roles re-run their data pass
   over the whole model and diff by signature; that is the one place
   "mutate, don't rebuild" is practiced.
5. **Custom mutations never run on the walker.** Only "flat" mutator
   shapes are accepted (`flat_mutations`); channels, filtering
   predicates, `Repeat`, `MapChildren` and runtime holes are skipped
   with a log line. Persistent results reach the model through
   `document/custom/sync.rs`, 1,059 lines of heuristics that reverse
   a lossy projection. Animations interpolate position only, and the
   nudge vocabulary is defined three times. CONCEPTS §4,
   `format/mutations.md` and `mutation inspect` all describe a walker
   path that does not exist.
6. **The model carries debt beyond the split.** Dead fields (`layout`,
   `notes`, `corner_radius_percent`, `frame_thickness`, `show_shadow`,
   edge `width` / `line_style`, border `padding`); dropped fields (run
   bold/italic/underline/hyperlink, per-run size collapsed to a max,
   border and connection `font`, control points past the second);
   every enum, color and font family kept as a `String` and parsed
   inside projection passes, colors theme-resolved four to six times
   per node per build; derived data persisted (grown `size`,
   `color_schema.level`, baked colors, fork-on-edit copies of canvas
   defaults); var refs that never resolve in border colors and palette
   groups; whole-struct rather than per-field default inheritance.
7. **Every border and connection glyph is its own `GlyphArea`,
   shaped as its own cosmic-text buffer.** That shape cannot carry
   text-bearing frames or connections at any useful density.

How it happened: the serde model existed before the tree bridge; the
tree bridge was built *from* it; the drag milestone on 2026-04-10
settled on "preview on the tree, commit to the model, rebuild", and
every later feature copied it. The written rules said "where
possible", §B2 was read as an arena-reuse rule, and the walker-based
apply path was deferred on 2026-04-17 and never scheduled.

The fix is not a patch to any one of these. It is one architecture in
which they cannot occur.

---

## §2 Principles

These are the tests every V1 sub-issue's review applies.

1. **One engine.** Every state change in the app — to the map's data
   or to what is drawn — is a baumhard mutator tree applied by the
   walker to a baumhard tree. There is no second way to change state.
2. **One home per fact.** A fact is stored once. Anything that can be
   computed from stored facts (tree structure, theme depth, fitted
   sizes, resolved colors, sibling order) is computed and never
   saved.
3. **Typed at rest.** Strings are parsed once, at load, into enums,
   RGBA values, font references and theme-variable indices. No
   projection, drag drain or frame parses a string. (A font reference is
   a compiled face, or an installed family held by its name and shared
   across the load, #329.)
4. **Work proportional to change.** After load, every stage handles
   exactly what changed: a document journal names the touched
   elements, the projector re-projects those and their dependents,
   the glyph journal names the touched glyph elements, and the
   renderer reshapes or re-places exactly those. Panning does
   nothing to any tree.
5. **The data and the view agree exactly.** Every document field has
   exactly one projection. Nothing is stored that is not drawn or
   used; nothing is drawn that is not stored or derived from stored
   facts.
6. **Changing the map and performing the map are different things,
   and the code makes it impossible to confuse them** (§10).
7. **Both targets, always.** Everything in this design compiles and
   runs on native and wasm32. The CLAUDE.md "Dual-target status"
   carve-outs are unchanged by it, and it adds none.
8. **Interactive paths never panic** (CODE_CONVENTIONS §9 is
   unchanged). A malformed mutator degrades to a no-op with a
   diagnostic; it never aborts an apply half-way, because the journal
   guarantees an apply is all-or-nothing (§8).

---

## §3 Overview

```
 Edit mutators ─┐   (actions · console · IPC · drags · edit handlers · verbs)
                │   walker: kind+channel routing, anchored → Journal
                ▼
 Document  =  Tree<DocElement, DocMutation>  ◀── load / save ──▶  .mandala.json (§7)
                │
 Presentation layer (§10): presentation mutators re-applied on top; never saved
                │
                │  Journal ⊕ dependency index (§12) → dirty set
                ▼  projector — forward only
 Glyph mutators ── walker ──▶ glyph layers  =  Tree<GfxElement, GfxMutation> per layer
                │                       │
                │                       └── glyph Journal → reshape / re-place set (§13)
 View-only glyph mutators                ▼
 (selection, dimming, hover chrome,   renderer: TextFlow runs → GPU, on the map's one background
  glyph-layer presentations,
  console, color picker)
```

The same engine — one tree type, one walker, one mutator language,
one journal — runs in two instantiations: the **document**, which is
saved, and the **glyph layers**, which are drawn. Data only ever
flows downward. Nothing reads the glyph layers to learn what the
document is.

Four flows, end to end:

- **An edit** (recolor the selection): the action builds one
  `DocMutation` mutator anchored at every selected node →
  `Document::apply` walks it, journals the touched fields → one undo
  entry → the projector maps the journal through the dependency
  index (the nodes, their frames, the connections whose color
  inherits from them) → glyph mutators update exactly those glyph
  elements → the renderer reshapes exactly those runs.
- **A drag**: a transaction (§9). Each drain frame reverts the
  previous frame's journal and applies `position += total_delta` —
  two small journals, the same projection path. Release commits one
  undo entry; Escape reverts.
- **A hover presentation**: the trigger invokes a verb (§11); the
  verb starts a presentation (§10) on the hovered node; the
  presentation layer applies it, animated, on top of the document;
  projection is the same as for an edit; the document is never
  marked changed. Leaving the node plays it back out.
- **Load**: parse (§7) → build the document tree → one full
  projection into the glyph layers → shape every run once. This is
  the only full pass in the life of a document.

---

## §4 The engine (baumhard)

Everything in this section lives in `lib/baumhard` and is generic.
The glyph instantiation is the first client; the document is the
second. Neither is special-cased in the engine.

### §4.1 Elements and routing keys

```rust
pub trait TreeElement: Clone {
    type Kind: Copy + Ord + Eq + Hash + Debug;
    type Inherited: Clone + Debug;          // carried down every walk (§4.2)
    fn key(&self) -> BranchKey<Self::Kind>;
    fn inherit(&self, parent: &Self::Inherited) -> Self::Inherited;
    fn void() -> Self;
}

#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct BranchKey<K> { pub kind: K, pub channel: usize }
```

(The full trait, with caches, spatial bounds, state comparison and
split / merge, is specified in V1-A1 to A4. **The code blocks in this
section are illustrative; the exact signatures are those of V1-A1 to
A4**: for example `apply_at(tree, &Anchors, seed_for) -> Result<(),
TreeError>` and the journaled `apply_at_journaled(…, &mut
JournalBuilder<E>)`, a `Journal` closed from a `JournalBuilder` whose
`revert` / `replay` return `Result`, `StructOp::Move { to: NodeId, at
}`, and `Merge` absorbing the next equal-key sibling.)

The walker routes on `(kind, channel)`, not on channel alone. A
mutator addressed to `(Section, 0)` cannot land on `(Node, 0)` or
`(Link, 0)` under the same parent. This removes the class of problem
the current section fan-out hack in `document/custom/mod.rs` exists
for, and lets one parent hold children of several kinds whose channel
spaces are independent.

**Sorted-children invariant.** A parent's children are always kept in
`BranchKey` order (stable among equal keys). Structural commands
(§4.4) insert at the right place. The walker therefore merges a
mutator row against a target row by walking both sibling lists in
step, with no `Vec` allocation and no sort — today's walker collects
and sorts both rows at every visited node (`collect_sorted_children`).

### §4.2 Mutations and mutators

```rust
pub trait Mutation<E: TreeElement>: Clone {
    /// Apply to one element. Mutations know nothing about journals:
    /// the walker records the element's before-image the first time
    /// it touches the element within a journal (§4.5). `inherited`
    /// is the target's parent's inherited state (below).
    fn apply_to(&self, target: &mut E, inherited: &E::Inherited);
}

pub enum Mutator<E: TreeElement, M: Mutation<E>> {
    Void        { key: BranchKey<E::Kind> },
    Single      { key: BranchKey<E::Kind>, mutation: M },
    Macro       { key: BranchKey<E::Kind>, mutations: Vec<M> },
    Instruction { key: BranchKey<E::Kind>, instruction: Instruction<E>, mutation: Option<M> },
    Structure   { key: BranchKey<E::Kind>, op: StructOp<E> },
}
pub type MutatorTree<E, M> = /* arena of Mutator<E, M> + root */;
```

**Inherited state.** Some mutations need a value their element
inherits rather than stores — "grow font by 2 pt" on a span with no
size of its own must grow the size it displays. The walker therefore
carries `E::Inherited` down every walk: a mutation receives its
target's parent's state (after the parent's own mutations in the same
walk), and the walker computes `inherit` for the children. The state
lives on the walker's stack — no allocation per visited node. Glyph
trees use `()`; the document uses the resolved text size and whether
the walk is inside a frame (V1-B3).

`GfxMutator` becomes `Mutator<GfxElement, GfxMutation>` (today's
`Mutation` enum is renamed `GfxMutation`); the document uses
`Mutator<DocElement, DocMutation>` (§5). The glyph instantiation has a
single element kind (`Kind = ()`), so glyph routing stays
channel-only, exactly as today; kinds matter for the document. Instructions keep their
meaning: `RepeatWhile(Predicate)`, `MapChildren`, and
`SpatialDescend(point)` — the last available only for element types
that implement `Spatial` (glyph elements do; document elements do
not). `RotateWhile`, a reserved and never-implemented stub today, is
removed from V1 and documented in the V2 epic.

### §4.3 Predicates, the AST and the builder

`Predicate` becomes `Predicate<E>` over a per-element field selector
(`E::Field`), with the existing `Comparator` set. The `MutatorNode`
AST, `Repeat`, runtime holes (`SectionContext`, renamed
`BuildContext`) and `build` become generic over `(E, M)`. One JSON
authoring surface therefore serves document edits, presentations in
document vocabulary, and glyph-layer presentations; the element type
is fixed by where the mutator is used, never guessed.

### §4.4 Anchored walks and structural commands

```rust
impl<E, M> MutatorTree<E, M> {
    pub fn apply_at(&self, tree: &mut Tree<E>, anchors: &[NodeId], journal: &mut Journal<E>);
}
```

A walk starts at its anchors — typically the selection — and the
mutator's root applies to each anchor whose **kind** matches (the
root's channel is not compared). Work is proportional to the reached
subtree, never to the whole tree. Relative anchors resolve to
concrete anchors before the walk: `ParentOf` to the distinct parents,
`SiblingsOf` to each node's same-kind siblings excluding itself. When
a mutator reaches below its root, an anchor whose ancestor is also an
anchor is dropped, so a subtree mutation reaches every element exactly
once. Each anchor's inherited-state seed is computed before any anchor
is walked.

**Structural commands** are a first-class mutator variant:

```rust
pub enum StructOp<E> {
    Insert { subtree: Subtree<E>, at: Placement },   // child of the target
    Remove,                                           // the target and its subtree
    Move   { to: AnchorRef, at: Placement },          // re-parent the target
    Split  { at: E::SplitPoint },                     // e.g. a span at a grapheme
    Merge  { with: Sibling },                         // e.g. two adjacent equal-style spans
}
```

They apply in a **second phase**: the walk collects `(target, op)` in
walk order and applies them after it ends, so the walk never iterates
a sibling list it is changing. Removal **detaches** rather than
frees: the subtree stays in the arena, owned by the journal entry,
so undo re-attaches the same `NodeId`s and every reference to them
stays valid. The arena slot is freed when the journal entry leaves
the history. The arena's per-slot generations (V1-A6, #290) make any
stale `NodeId` detectable: a removed node's id never reads the node
that takes its slot.

### §4.5 Journals

```rust
pub struct Journal<E: TreeElement> { entries: Vec<Entry<E>> }
enum Entry<E> {
    Field  { node: NodeId, before: E, after: E },
    Insert { node: NodeId, parent: NodeId, prev: Option<NodeId> },
    Remove { node: NodeId, parent: NodeId, prev: Option<NodeId> },  // subtree kept detached
    Move   { node: NodeId, from: (NodeId, Option<NodeId>), to: (NodeId, Option<NodeId>) },
}
impl<E> Journal<E> {
    pub fn revert(&self, tree: &mut Tree<E>);   // exact inverse, newest first
    pub fn replay(&self, tree: &mut Tree<E>);   // exact forward, oldest first
    pub fn touched(&self) -> impl Iterator<Item = (NodeId, Touch)>;
}
```

- A field entry is written once per element per journal: the
  **walker** records `before` immediately before its first
  `apply_to` on that element, and `after` is read when the journal
  closes. A mutator that touches a node many times costs one entry,
  and no `Mutation` implementation can forget to journal.
- `revert` and `replay` are exact. Undo and redo are `revert` and
  `replay`; nothing is re-evaluated, so an undo can never disagree
  with what the edit did.
- `touched()` is what the projector (§12), the IPC event stream
  (§14) and the renderer (§13, for the glyph journal) consume.
- Elements are kept small enough that a before/after clone is cheap:
  text lives in span children (§5), not in nodes.

### §4.6 Interpolation

```rust
pub trait Interpolate: Sized { fn lerp(from: &Self, to: &Self, t: f32) -> Self; }
```

Implemented for scalars, `Vec2`, sizes and RGBA. Each element type
declares which of its fields interpolate; the rest switch at a
declared point (`snap: start | end`, default `end`). Given a journal
(`before`, `after` per touched element), an animation at progress `t`
writes `lerp(before, after, t)` field-wise. This is what makes any
numeric, position or color change animate (§10) without per-field
animation code.

### §4.7 Cost rules the engine keeps

- No allocation per visited node on the walk (sorted-children
  invariant).
- No string compares or hashing on the walk; keys are `Copy` integers.
- Journals allocate per touched element, not per visited element.
- Every new primitive in this section ships a bench entry beside it
  (baumhard CONVENTIONS §B8); `cargo check --workspace --benches`
  proves they build. Benchmarks are not run by agents (CLAUDE.md §6),
  and no performance claim is made — work removed is stated as a fact
  visible in the diff.

---

## §5 The document

The document is `Tree<DocElement, DocMutation>` (§4), owned by a
`Document` type in `lib/baumhard/src/document/`, which replaces
`MindMap` and the free-standing model under
`lib/baumhard/src/mindmap/model/`. `MindMapDocument` in the app keeps
what is genuinely app state — selection, camera, mode, the open
transaction, the presentation runtime — and holds a `Document`.

### §5.1 Shape

```
Map                       (root; exactly one)
├─ Theme                  variants (name → variables: name → RGBA), active (a variant name)
├─ Palette*               ordered color groups (frame / text / title per depth)
├─ Defaults               per-field defaults for frames, rings, connectors, links, labels, spans
└─ Node*                  roots, in sibling order
    ├─ Section*           a box TextFlow
    │   └─ Span*
    ├─ Frame?             the node's outline TextFlows
    │   └─ Ring*          one stanza per ring, innermost first
    │       └─ Span*
    ├─ Connector?         the line to the parent (absent on roots)
    │   ├─ Span*          the line's content ("─", "·", a line of poetry)
    │   ├─ CapStart? / CapEnd?  → Span*
    │   └─ Label?         → Span*
    ├─ Link*              a line to another node
    │   └─ Span* / CapStart? / CapEnd? / Label?
    └─ Node*              children, in sibling order
```

Each element kind has its own channel space (§4.1). Sibling order is
the arena order, which the sorted-children invariant keeps within a
`(kind, channel)` key in insertion order; reordering siblings is a
`Move` with a `Placement`.

**What this removes:** `parent_id`, `parent_child` edges, Dewey ids,
`edge_type`, the `MindMap.nodes` map and its key-equals-`id` check,
`color_schema.level` (depth is the tree), `theme_variables` as a
persisted copy of a variant (the live variant is a field naming it),
fork-on-edit copies of defaults, and the section-level trigger
bindings (triggers are node-level, D14).

### §5.2 Identity

- **In memory:** the arena `NodeId`. Selection, transactions,
  journals, the projection map, presentations and link targets hold
  `NodeId`s. No string is hashed to find an element.
- **On disk and from outside:** a node carries `id: u32`, unique within
  the map and not reused, as the id rule below says. It exists so
  links and verbs can reference nodes in the file, and so the console,
  IPC and `mandalactl` can name a node. One `id → NodeId` index serves
  those external callers and the loader; no internal path consults
  it.
- A node inserted by a mutation carries the reserved ident `0`
  (unassigned); `Document::apply` assigns the next id in tree order.
- **The id rule:** at load the counter starts one above the highest
  node id and above every node id a verb or presentation target names
  (D32, §7.2); within a session it only increases, so an id is never
  reused while the document is open. The counter is not saved (§2.2):
  after a save and reload, the id of a deleted node that nothing in
  the map names may be issued again, if it was at the top of the
  range. Ids do not encode structure, so moving a node never renames
  anything.

### §5.3 Typed values

| Concept | Type | Replaces |
|---|---|---|
| Color | `ColorRef = Rgba([u8;4]) \| Var(VarId) \| Palette(PaletteField)` | hex / `var(--x)` strings resolved per build |
| Font | `FontRef = Compiled(AppFont) \| Installed(FamilyName)`: a compiled face, or an installed family held by its name, shared across the load (#329; amended by the owner's decision on that issue: "People should be able to use fonts that are installed on their machines") | family-name strings scanned per run per build |
| Font size | `FontSize = Pt(f32) \| Rel(f32)` — `Rel` is a fraction of the node's shorter side (frames only) | `size_pt` collapsed to a max |
| Shape | `Shape::{Rectangle { radius: Percent }, Ellipse}` | `shape: String` parsed twice per node per build |
| Anchors | `Anchor::{Auto, Top, Right, Bottom, Left}` | `anchor_from` / `anchor_to` strings matched per frame |
| Far line | `far: bool` (D36) | `display_mode` string compared per pass |
| Weight, style | `Weight`, `italic: bool` | dropped run flags |
| Link target | `LinkTarget::{Url(String), Verb(VerbId)}` | `hyperlink` string with no renderer |

`Palette(field)` resolves against the node's palette binding at the
node's **depth**, computed from the tree. A theme-variant switch is
one mutation of `Theme.active`; the dependency index (§12) knows
which elements read which variables.

### §5.4 Style inheritance

Every style field on every element is an `Option`. Resolution is
**per field**, never per struct:

```
element field → owning node's field (for spans: section → node) → node's palette binding
             → Defaults → built-in default
```

**The palette tier.** A node bound to a palette (`palette: p`)
colors itself and its descendants by depth, for every field that is
`None` up to that tier: group = `depth(node) − depth(binding node)`,
clamped to the last group; the nearest ancestor-or-self binding wins.
Field mapping: frame and ring text color ←
group `frame`; section text color ← group `text`, except the node's
first section (lowest channel), which takes group `title` when the
group sets one. Connectors, links and labels are not palette-colored.
An explicit `ColorRef::Palette(field)` written on any element resolves
against the same binding.

A node that sets only a frame's `fit` still inherits everything else
from `Defaults`; editing one field never copies a default into the
element. Resolved values are computed by the projector, cached in
projection state, and invalidated through the dependency index (§12)
— never recomputed on every pass.

### §5.5 Size (D5)

`Node.min_size: Option<Vec2>` is the size the user set by resizing.
The drawn size is `max(min_size, fitted content size)`, where the
fitted size comes from measuring sections (§6.4). Fitted sizes live
in projection state, never in the document, and are recomputed only
when a section's spans, fonts or sizes change. `Section` has the same
`min_size` semantics within its node.

### §5.6 Element fields (summary)

The authoritative field list is `format/schema.md` (rewritten in
V1); this is the shape.

- **Map:** `name`, and `background` (D12): the one color behind the
  whole canvas, a literal or a theme variable, black when unset, not
  inherited by anything.
- **Node:** `id`, `position`, `min_size?`, `shape`, `palette?`, `zoom?` (min/max),
  `folded`, `hidden`, `opacity`, `on { click?, hover? }` (verb refs,
  §11), and text defaults (`font?`, `size?`, `color?`) inherited by
  its spans.
  - `hidden: bool` (default `false`): the node, its subtree, its
    connector and every link touching the subtree are not projected
    and cannot be hit. Unlike `folded`, which collapses a node's
    descendants and keeps the node, `hidden` removes the node itself.
  - `opacity: f32` in `0.0..=1.0` (default `1.0`): multiplies the
    alpha of everything the node draws — frame, sections,
    connector — and **multiplies down the subtree**, so fading a
    node fades its descendants. Interpolates.
  - Both exist mainly for presentations (D17, §10.2): a sequential
    reveal is a `hold` presentation that sets `hidden` / `opacity`
    on the nodes still to come, stopped node by node.
- **Section:** `offset`, `min_size?`, `align?`, text defaults.
- **Frame:** `visible`, `start`, `direction`, `fit`, `gap` (between
  rings), `inset` (distance from the outline), text defaults.
- **Ring:** `size?` (a `Rel` font size), `fit?` (overrides the
  frame's), text defaults.
- **Span:** `text`, `font?`, `size?`, `color?`, `weight?`, `italic?`,
  `link?`.
- **Connector / Link:** `anchors`, `control_points` (points
  the path passes through, at most 8, D34), `straight` (one segment
  between the ends' side midpoints, with no control points, D34), `fit`,
  `spacing?`,
  `size?`, `color?`, `content?` (drawn when the path has no spans),
  `visible`, `far` (drawn at its two ends alone, D36), `zoom?`; a Link
  also has `to: NodeRef`.
- **Label:** `t` (position along the path), `offset`, text defaults.

### §5.7 Definitions: carried by the Map element, changed in one way

Edits, presentations and verbs (§10, §11) are definitions: loaded,
validated, saved, and invoked. There is no in-app authoring for them in
V1 (V2 epic). They are not tree elements: the Map element holds them, as
one shared value read through `Document::definitions`.

One thing changes them in V1 (D35): replacing a font family rewrites the
family wherever an edit or a presentation names it, with every element
that does, in the same undo step. It is an op on the Map element
(`MapOp::ReplaceFontFamily`), journaled and undone as every other op is.
No definition is added, removed or moved by it, so the indexes that verbs
and triggers hold stay valid; the definitions are copied only when one
names the family. A presentation that is playing keeps the body it was
started with until it ends. No other op writes them, and no map-borne
edit can: the file has no spelling for an op on the Map element.

---

## §6 TextFlow — all text, one primitive

### §6.1 The concept

> **A TextFlow is a sequence of spans plus a layout.**

| Where | Layout |
|---|---|
| Section, Label | **Box** — breaks lines at `\n` only, grows the box (§5.5, D26) |
| Frame ring | **Closed path** — the node's outline, offset outward per ring |
| Connector, Link | **Open path** — the connection curve |

One content model (spans), one shaping cache, one placement
primitive, one renderer path (§13). A frame can hold a poem; a
connection can be a line of verse from parent to child. Box-drawing
glyphs (`─`, `━`, `═`) are ordinary content, not presets.

### §6.2 Upright glyphs, positioned along a path (D9)

Glyphs are never rotated. A path flow is shaped once as a single
line (cosmic-text gives each glyph's advance), then placed:

1. Walk the path by arc length from the flow's start point in its
   direction.
2. Each glyph occupies a step. There are two rules, one per kind of
   flow (ruling R28):
   - **The box step** — a `repeat` ring and every connector (step 4):
     its length depends on the direction of travel θ at that point,
     `step = |cos θ| · advance + |sin θ| · line_height`.
     Along a horizontal stretch glyphs sit side by side; along a
     vertical stretch they stack one line apart; on a curve the two
     blend — the way ASCII art builds a curve. An ornament steps by
     its ink instead (ruling R31, §6.4).
   - **The level step** — a frame's text line (step 5): the step runs
     the path until it has moved the glyph's advance horizontally, so
     from one pen to the next is the advance plus the line's gap,
     measured along x, as the text was shaped: `step = advance / cos θ`
     on a straight stretch. The box step would space letters out
     wherever the outline curves — by 70% at a 16° slope, the line
     height being twice an advance or more. A line lies where
     `|cos θ| ≥ cos 45°` (step 5), so the level step is at most `√2`
     advances along the path, and neighbors sit side by side, offset
     only vertically: their boxes, and so their ink, cannot overlap.
3. The glyph's center sits on the path, offset along the outward
   normal by half its extent, so text sits on the outline rather
   than across it — on a level step straight up or down, as far as
   clears the outline along the normal, so the offset keeps the
   spacing. Ring *k* is placed on the outline offset outward
   by `inset + Σ(thickness of rings < k) + k · gap`. **A `repeat` ring
   is pushed out from there by one constant** (ruling B52.2 on #400),
   the same all round it, the least at which the ink box of every glyph
   clears that outline; its thickness is its line height and its push.
   Set by a box's half extent alone, an ink's corner crossed at a sharp
   or round corner of the outline, by up to 3.6 pt in the shipped maps.
   A ring of letters has no rule of its own: what an ink overhangs its
   line's box by is in its ink box. The marks change with the constant
   (the ring grows longer), so it is searched for, not solved
   (`flow/place/clear.rs`): the ring is laid, the constant moves by what
   its worst ink was short (doubled each time it falls short again) or
   had to spare, and after a few lays by halves, at most 10 lays and
   one more at a distance that clears whatever the marks do. Marks may jump as the ring moves, so what is
   found is the least about it. A directional ring
   (§6.4) is offset with its outline's corners kept
   (`offset_keeping_corners`): a sharp rectangle grows into a sharp
    rectangle, so its corners are where its sides meet. It clears as it
    is laid, and is not pushed.
    A connector's or a line link's lay sets at most 16,384 glyphs
    (`MAX_LINE_GLYPHS`): one that needs more stops there and is drawn as
    far voices instead (D36, #316, #421).
4. **Every stretch reads left to right or top to bottom** (D33, #291).
   This step places a `repeat` ring and every connector; a frame's
   text is two lines instead (step 5). An ornament, with no letter or
   digit, has no reading direction and is placed as walked (§6.4). Walked in text order, glyphs on
   a leftward stretch would read backward and on an upward one bottom
   to top, since they are never rotated. So placement is two phases
   (rulings R25, R25.1, R26):
   - **The walk.** Steps 1–3 and the fit mode (§6.4) decide which
     glyphs are placed and where each one's step starts. The path
     splits into **stretches**, maximal runs of one direction of
     travel, each step classed by its dominant direction: *rightward*
     where `cos θ > ε`, *leftward* where `cos θ < −ε`, otherwise
     *downward* or *upward* by `sin θ` (`y` grows downward), with
     `ε = cos 45°` — so the steep sides of a circle or an ellipse read
     top to bottom, as a rectangle's do, and so does a connector steeper
     than 45°. The hysteresis: a run of steep steps is a vertical
     stretch only when it spans at least 3 line heights, or is the
     whole placement. A shorter one — a tight turn through vertical, the
     tip of a flat ellipse — makes no stretch of its own; each of its
     steps joins the horizontal stretch whose way it moves (the sign of
     `cos θ`), and a step with no horizontal motion joins the one that
     reads it top to bottom (rightward going down, leftward going up). A
     glyph belongs to the stretch its step is in, with one exception:
   - **Whole words** (ruling R26). A boundary between two stretches that
     falls inside a word moves to the word's start or end, whichever
     moves fewer glyphs, so the word lies in one stretch: torn next to a
     reversed stretch, its head and tail would land at that stretch's
     two ends. A word break is a Unicode word boundary (UAX #29) with
     whitespace on one side or a word on both, so punctuation stays on
     its word ("heaven:"). A boundary moves at most one word and never
     takes more than half of a stretch's glyphs — except from the first
     or last stretch, beside the path's start, which may give up all but
     one, so a flow's last word is never left with its tail alone at the
     start. A word too long to move so stays parted (each part still
     reads forward), as does one whose taker would find room only in a
     neighbor read the other way.
   - **The lay.** The same glyphs are laid forward along the path in
     **reading order**, stretch after stretch in the order the path
     visits them, each leftward and upward stretch's glyphs last to
     first; rightward and downward stretches keep their order. Each
     stretch keeps to the part of the path it held in the walk, so none
     runs into its neighbor's direction and reads backward there. A
     reversed stretch need not take the length it took walked (a wide
     glyph moved onto a vertical part steps the line height, not its
     advance) and a moved word takes room, so a stretch that needs more
     room borrows it from a neighbor read the same way, where it still
     reads forward. Text that ends short of the path keeps its last
     stretch to where the path runs on that stretch's way: past the
     turn of an S or a U, a moved word would read backward. Its spacing
     is solved within its part; §6.4 says how
     each mode ends. Where the stretches cannot each keep to their parts,
     they are laid on one from the next with one uniform spacing.

   On a loop this reads like a seal: the top left to right, the right
   side top to bottom, the bottom left to right, the left side top to
   bottom. A placement keeps the walk's glyph order, so a glyph's index
   — what hit testing, the span mapping, run overrides and the caret
   read — means what it meant; only positions move.
5. **A frame's text is two lines** (D33, ruling R27). The owner, seeing
   step 4 fit one line around a whole frame: "Couldn't it be formatted
   smarter like, defining lines for each halve, rather than one line
   that must be fitted to both"; of the options put to them, "Sides
   clear, auto split (Recommended)". A ring whose fit mode is `once`,
   `spread` or `fit` holds text, not a pattern, and is set as two
   lines; this replaces step 4 for it.
   - **The halves.** The outline is split at its leftmost and rightmost
     points — at mid-height of a rounded rectangle's sides — into a top
     half, walked left to right over the top, and a bottom half, walked
     left to right along the bottom. Each half's **span** is where its
     direction is level-dominant, `|cos θ| ≥ cos 45°` (step 4's `ε`).
     The steep sides between the spans stay clear: no glyph stacks
     there.
   - **The parting.** The text is parted into a top line and a bottom
     line at a word break (step 4's: punctuation stays on its word). An
     explicit line break parts it there; any further line break reads
     as a space. Otherwise it parts where the lines balance best: of
     every word break, the one whose larger fill ratio — a line's
     advances over its span — is least. A text with no word break is
     one line, on top. The whitespace at the parting and at each line's
     ends is not placed.
   - **The lines.** Each line is laid by steps 2–3, with the level
     step, along its half's span, reading left to right, centered on
     the span's arc-length midpoint — as much of the span before it as
     after — and both share one size. Every measure of a line is a level
     one: the parting balances advances against each span's width, and
     `fit`'s scale, `spread`'s gap and `once`'s centering are taken
     with level steps. The owner's coordinator, on the renders with the
     box step: "It looks uneven and will be the first thing the owner
     notices" (ruling R28). §6.4 says how each mode sizes and spaces
     them. A
     placement lists the top line's glyphs, then the bottom's, in text
     order.
6. **Each line follows its half** (D33, rulings R32, R33, R33.1, R34;
   `flow/place/halves.rs`). The owner, on step 5's renders: "It should
   follow the path of its halve, this should be adjustable in the
   solution. But the point here was to demo the text actually taking
   the shape of our nodes." Step 5 still parts the text, and sizes a
   `fit` frame; this step lays the two lines. A `once` or `spread`
   frame's lines are parted as step 5 parts them but never cut to its
   level span: a line's room is its diagonal half less the junction
   clearance (ruling R34).
   - **The diagonal halves** (ruling R33). The outline is split at its
     support points in the directions `(−1, −1)` and `(1, 1)`
     (`Outline::support`): on an ellipse where the tangent runs at 45°,
     on a rounded rectangle its top-left and bottom-right corner arcs'
     midpoints, on a sharp one the corners. This is the reading of R33's
     "in its own aspect" that keeps every horizontal run reading
     rightward, chosen over the bounding box's diagonal, which on a
     wide ellipse would start the second half leftward. The first line
     takes the
     upper-right half, from the top-left junction clockwise over the
     top and down the right side to the bottom-right junction; the
     second the lower-left half, from the top-left junction down the
     left side and along the bottom. Glyphs stay upright, so every
     steep run reads down and every level one right.
   - **Even tracking** (ruling R32). A line is laid with one ink gap
     `g` between every two neighboring letters — box to box between
     their inks, by the pairwise rule an ornament steps by (ruling
     R31, §6.4), a zero gap included — and a space's advance plus `2g`
     between words. Its first and last ink centers sit on its part's
     ends; `g` is solved by bisection, the line's length growing with
     it.
   - **The span** (ruling R32). `span` (`"natural"`, `"whole"`, or a
     number between) sets each line's part of its half. At `natural`
     the line is tracked at its font's own gap (its letters' mean side
     bearings) and centered on its half's apex (the support point
     straight up or down, where step 5 centers it) — by bisection, the
     arc either side of the apex equal; a natural line that would reach
     into a junction's clearance is slid along its half rather than
     pressed. At `whole` each end is at its half's junction less the
     clearance; in between each end moves by arc length that part of the
     way from natural to whole (`na + (lo − na) · span`), so the ends
     only move outward as the span grows. The built-in span is `whole`.
   - **Each junction is a break** (ruling R33.1). At the whole span,
     the two lines' nearest end inks at a junction are at least two
     word gaps apart, of the mean of the lines that have one
     (`JUNCTION_WORD_GAPS`; a line of one word has none, its letter
     gaps the span's alone, and with none on either line two letter
     gaps stand for one), so where one line ends and the other begins
     reads at a glance; with
     `sides`, the junction also holds one whole copy of the ornament at
     its own floor gap, the test the ornament's own lay makes. Each
     line keeps its own clearance from each junction, grown round by
     round and shared among the lines whose drawing back parts the
     ends there — on a long flat outline, where both halves run side by
     side, only the one whose end moves away — a round that would press
     a line it left unpressed halved, so the clearance is approached
     from below; a junction stops growing when no line's drawing back
     parts its ends, or a round it grew leaves them no further apart —
     measured, where they overlap, by how deep, so that drawing them
     out of an overlap counts. The break is held at the span laid
     (ruling R35.1): the clearance found at whole grows on below it
     until the break holds there, box to box, so a line at a narrower
     span still lies within its part at whole. Two end inks whose
     outward normals turn more than 135° apart are lines stacked across
     a thin outline, not lines meeting, and need only not touch.
   - **Sides** (ruling R33.1). An ornament closes each break: whole
     copies, at least one, laid by the pairwise rule from the lines'
     end inks so every gap and both joins are equal — the count whose
     gap is nearest the lines' mean letter gap — on the text's own
     center line, its ink no taller than the text's x-height. It is
     shaped into the run as a line of its own, as a `once` filler is.
   - **No line is laid tighter than its font, and no two inks touch.**
     Step 5's sizes stand wherever the halves hold the frame: every
     line at its font's gap, each junction a break, no two inks
     touching. Where they do not — a long `sides` ornament taking most
     of a half, the crowded text of a flat outline, inward lines round
     an outline thinner than they are (`halves_hold_on_every_aspect`,
     rulings R34 and R35.2) — the last resorts follow: a `fit` frame is
     shrunk, within its bounds, to the largest size that holds; a line
     its half less the clearance holds even so by nothing — a `once` or
     `spread` line at its size, a `fit` line at its least — is cut at
     its end to what its half holds, the placement reporting the cut;
     and what is left unheld even so is reported in the trace, never
     silent. A line its half holds is not cut (ruling R34), so a break
     left short, or inks touching, with every line held, is reported
     rather than cut; a side ornament whose copies would touch the text
     or one another is left out of its break, and reported.
   - **Every last resort is bounded in work** (ruling R35.3). A
     shrink's probe first looks whether its lines fit their halves less
     a share of the clearance of the largest size held, one `track` a
     line, and only then grows the clearance, from that share rather
     than from nothing, halving a round that would press a line once at
     most; the size held is kept rather than built again. A clearance
     search lays each line once for each part of its half it tries.
     And a frame's work takes at most its budget of glyph steps:
     `STEPS_PER_GLYPH` (3,000, nine times the most a glyph of the aspect
     sweep's frames takes) a glyph of its text, cut at a cluster to
     `MAX_PLACED_GLYPHS`, and at least `TRACK_BUDGET` (400,000, nine
     times the sweep's worst frame; rulings R44.2, R47.1, amending
     R43.3, and #304), so at most 3,000 × 65,536 — a bound per glyph,
     not a limit on a text's length. A step is a unit of all of a
     frame's work, each kind weighted to about one `track` step's time
     (ruling R46.1): its tracking and side lays, its shaping and inking,
     its touch checks and R27's walks, each counted as it runs (#304): a
     reshape at a size shapes nothing, each distinct one-code-point
     `.notdef` is counted a pass of the shaper through every face, a
     `.notdef` cluster of several code points a pass a glyph of its line
     (a pass shapes its whole run in each face), and an inking reads each
     distinct glyph once. A side ornament's lays count their path's
     reads too, `SIDE_READS_A_STEP` (4) to a step past the step a cluster
     (#313): far from the origin a copy's cluster reads its path fifteen
     to twenty times where it reads it once at the origin, and a read of
     the band curve with the pairwise rule's try at it is dearer than a
     ring's. A line's lay (`track`) counts its path's reads past one a
     cluster, `TRACK_READS_A_STEP` (8) to a step (ruling B18.1 §2): a
     line's cluster reads its path about once at the origin, which its
     step a cluster weighs, and eleven to thirteen times far from it. The budget is read before every lay, build and reshape and
     before each copy of a side ornament, which is laid only while the
     frame can afford it — the most it may take, `SIDE_CLUSTER_READS`
     reads a cluster — and the touch check of its arc's copies after, at
     `touch_looks` looks a box of the classes of height the check holds
     (an arc it cannot afford is left empty, or keeps the copies it has
     where their gaps are equal, and is reported as left empty or kept
     short; rulings R48.2, R50.5, R51.2), the check's looks the inks near
     each box, whatever the tallest (ruling R50.1), and a few for each
     class of height (ruling R51.2), `untouched` runs within it, and
     a frame overshoots it by `overshoot_steps` at most (ruling R47.2):
     what runs before it is first read — the frame's setup, R27's first
     reshape and one build's shaping and inking — a lay of each line,
     and the touch checks that end the frame; one that reaches it keeps
     the best it has laid,
     cut to the inks that touch nothing where two still touch, and its
     trace reports what is left unheld. A glyph step takes a path lookup
     or a few, 64 at most (ruling R43.1).
   - **A `once` filler** is not drawn by the frame: round a frame it
     plays the part `sides` does, so the resolver gives it to the
     frame as its `sides` when `sides` is unset all the way down (ruling
     R34); an explicit `sides`, `false` included, wins.
   - **An outline too large for its length to be an `f32`** is laid
     shrunk about its center until its length is one, its positions
     grown back, so every position stays finite.
7. **A text written right to left is the mirror image** (D33, ruling
   B65.1, #430; `flow/leftward.rs`). Steps 4 to 6 speak of a text written
   left to right. One whose paragraph is written right to left, as its
   first strong letter sets it, was laid by them too, in the order its
   glyphs are drawn: along the bottom of a frame it read backward, its
   lines began at the wrong end, and a steep side read upward. It is now
   laid as they say on the left-right mirror image of its path, its
   clusters listed in the order they are read, and turned about, each
   cluster about its own middle so that its letters are not turned:
   level stretches read leftward and steep ones downward; a frame's first
   line takes the upper-left half from the junction at the top right, its
   second the lower-right one, and the breaks lie there and at the bottom
   left. The rule is one and in one place, for frames, `repeat` rings and
   connectors in every fit mode. A word of the other direction in such a
   text keeps its own order on a level stretch (the Unicode Bidirectional
   Algorithm's rule for a line, L2) and reads downward on a steep one; in
   a frame it is laid whole one way, by how its path runs under its
   middle. A text written left to right is laid as before, to the byte,
   one that holds words written right to left included.

### §6.3 Outlines and corner radius (D11)

The outline is derived from the node's drawn rectangle and its shape:

- `Rectangle { radius }`: a rounded rectangle whose corner radius is
  `radius% × (min(width, height) / 2)`. 0% gives sharp corners; 100%
  gives a circle on a square node and a pill (straight sides,
  semicircular ends) on a wide one. Values are capped at 100.
- `Ellipse`: the inscribed ellipse.

A node draws no fill (D12): its outline is drawn only by its frame's
glyphs, and the canvas behind it is the map's one background.

### §6.4 Fit modes (D10)

When a flow's text is shorter or longer than its path:

| Mode | Behavior | Frames | Connectors |
|---|---|---|---|
| `once { filler? }` | Text placed once from the start; the rest of the path gets the filler span repeated, or nothing. On a frame: two lines at the declared size along the diagonal halves (§6.2 step 6), cut only where a half cannot hold its line; the filler is the frame's `sides` when `sides` is unset | ✓ | ✓ |
| `repeat` | Text repeated until the path is full. Along a connector an ornament (text with ink and no letter) is a whole number of glyphs, every gap between two inks the same box to box whichever way the path runs, the end gaps among them (D34), two inks the font sets touching a row's beat apart instead (B52.5), and text with letters is cut at a grapheme boundary; around a frame the ring holds a whole number of repetitions, evenly spaced, and closes without a seam (rulings R29, R31) | ✓ | ✓ (default — a `─` pattern) |
| `spread` | Text placed once with extra spacing distributed so it ends exactly at the path's end. On a frame: as `once`; how far each line reaches is its `span` | ✓ | ✓ |
| `fit { min, max }` | Font size **and** spacing are scaled so the text fills the path exactly once (algorithm below). On a frame: one size for both lines, the largest at which each fits its level span (§6.2 step 5), laid along the diagonal halves (step 6) | ✓ (default) | ✓ |

**There is no "grow the node" mode for frames.** Ring font size is
relative to the node's size (D10), so the text's length and the
outline's perimeter scale together; growing the node never makes the
text fit. `fit` is the mode that answers "the poem, exactly once, as
large as the frame holds it" — on a frame, in two lines, over the top
and along the bottom (§6.2 step 5). (Box flows — sections and labels — grow their
box, D5.)

**The `fit` algorithm.** Let `L` be the flow's natural length along
the path at its declared size (the sum of §6.2 steps), and `P` the
path's length. Every step scales linearly with font size, so a scale
factor `s` gives length `s · L`.

1. `s = clamp(P / L, min, max)` (defaults `min = 0.5`, `max = 2.0`;
   both are multiples of the ring's declared size).
2. Lay the text out at `s ×` the declared size.
3. The remaining difference `P − s · L` — zero unless step 1 clamped
   — is distributed as equal extra spacing between glyphs (negative
   when the text is too long), so the last glyph ends exactly at the
   path's end.
4. If the text is still too long at `min` with spacing reduced to
   zero gap between glyph extents, it is cut at the last grapheme
   boundary that fits. Spacing never goes below zero gap: glyphs
   never overlap.

`start` (a point on the outline: a corner or a side plus a fraction) and
`direction` (clockwise / counter-clockwise) are per frame, and apply to
a `repeat` ring of ornaments only (rulings R27, B63.1): a frame's text
always reads over the top and then along the bottom (§6.2 step 5), so on
a ring in another mode, and on one that repeats letters, they are kept,
saved and ignored — the loader does not refuse them. Connectors start at
their source end. On a ring of ornaments they decide where the pattern
begins and which way it runs: it is not read, so its marks stand in the
pattern's order all round (ruling R29), and clockwise they run right to
left along the bottom.

**A ring closes without a seam** (ruling R29). Cut at its last
repetition, a `repeat` ring around a closed outline left a stray part of
a pattern, or a gap, where it closed (the README's "a time to plant"
ring read `❦❦❦❦❦❦❦❦❦❦ ❦`). Around a closed outline `repeat` places as
many whole repetitions as fit, and spreads the slack evenly as spacing:
every two consecutive clusters are one gap apart, the seam from the last
back round to the first included. An ornament is spaced by its ink, the
seam too (ruling R31, below). A ring too short for one whole repetition
is cut as a connector is.

**A pattern that holds letters is laid as lines** (ruling B63.1, #425).
Walked and closed as an ornament is, its stretches left a word's width
open wherever the way of reading turned, and tore words over the corners.
So a `repeat` ring with a letter or a digit in its text is laid as the two
lines of a frame's text are, by the same code (`flow/place/halves.rs`; what
is a pattern's own is in `halves/letters.rs`): the upper right half and the
lower left, mirrored for a pattern read right to left, whole copies on
both, as many as bring the one gap between letters nearest the font's own
and the ring's `spacing`, never under the font's own. Where the halves meet
stands what stands between two copies. A half too short for a copy parts
one between two words round the ring, and a shorter ring holds the words it
can. Letters one above another have a least gap of their own
(`STACKED_AIR`), which text rings do not: it would move the rings of maps
that are drawn. Along a connector or a link the same line is one thread,
read from its left end to its right end (`LetterLine::stretches`), whole
copies opened out to its ends by at most a third of the size
(`MOST_OPENED`), else whole words, the last torn where whole ones would
leave more than half of it bare. Its climbs and falls go along at any
height, so that nothing flips while a node is dragged. A stretch that runs
leftward against the thread with room for the pattern's longest word is
read its own way: the line parts at a word there, and goes on with the
next, a space from it. A climb between two stretches that read opposite
ways goes with the one that reads it downward, and a line nowhere level for
two letters is read downward. For a pattern read leftward all of it is
mirrored. Each solve is under the budget of
the paragraphs below, and `start` and `direction` say nothing of it.

A ring's work is budgeted as a frame's is (#310): `max(TRACK_BUDGET,
STEPS_PER_GLYPH × glyphs)` glyph steps for the `glyphs` glyphs it will
lay, as a frame's for its text's (rulings B17.1a, B17.2a) — estimated
before it is laid, the outline's length over one copy's advance, rounded
up, times a copy's glyphs, and at most its cap, the most glyphs it lays:
`MAX_PLACED_GLYPHS` in a map, and in the flow fuzzers the most that fit
what an input may take (`MAX_RING_GLYPHS`). Its work is counted in its
path's reads (`READS_A_STEP` to a step) and the glyphs it sets
(`GLYPHS_A_STEP`) — an ornament's glyph set by its ink where the
outline's floats barely move it reads the path a thousand times or more.
The budget is read before every cluster the ring's walks lay or measure,
and what its last lay takes whatever is spent is held back as the copies
are laid (`phase_two_steps`, and the run on a walk stopped there would
take, `run_on_reads`), so a ring takes at most its budget, its setup and
one cluster more (`ring_overshoot`). A ring whose budget is spent, or
whose cap is reached, is laid as far as it got — short of the outline,
or round it unclosed, or closed but uneven — and its trace says which;
it is never capped silently.

Every placement along an open path — a connector's or a line link's, in
every fit mode — is budgeted as a ring is (#313): `max(TRACK_BUDGET,
STEPS_PER_GLYPH × glyphs)` for the `glyphs` it will lay, at most its
cap — a `repeat` the copies its path holds, as a ring; `once`, `spread`
and `fit` their text, and `once` with a filler the copies of the filler
the path past its text holds besides — its work counted in its path's
reads and the glyphs it sets, its reading-order lay held back for as its
clusters are laid. Its walks read the budget before every cluster, and
`fit` before each measure of its text as read and each round of its
scale, which read none as they go, holding back what phase 2 would take
of the glyphs; so it takes at most its budget, its setup and one cluster
more (`ring_overshoot`, of its widest cluster). A connector's ornament
laid as whole glyphs (`place_pitched`) is budgeted so too, by the glyphs
a round of its pattern's pitch along the path holds, its path's reads,
the gaps between boxes it measures and the glyphs it places counted, and
held back for before it counts each ink and each round of its slack, so
it takes no more than its budget but for its setup and its path's table,
counted before it first reads it. A placement its budget stops, or its
cap, is laid as far as it got — its text or its copies short of the
path, or its spacing or its scale not solved to the end — and its trace
says which (`short`, `uneven`); it is never cut short silently. Its
shaping — `fit`'s reshapes, a filler's — is not counted, as a ring's is
not: it is bounded by the text, not by the path.

An ornament — a flow with no letter or digit, such as `✦ ·` or `─` —
has no reading direction, so no part of it is reversed (§6.2 step 4):
it is placed as walked. Reversed, a glyph-and-space ornament would meet
itself space against space, or glyph against glyph, wherever the
reading turned.

**An ornament steps by its ink** (ruling R31). Stepped by line-high
boxes, an ornament's glyphs parted further on a ring's steep sides than
on its level ones — by the line height less the ink's — and its gaps
ran from 6 to 36 px around one ring of the README's scenes. Shaping
measures each ornament glyph's ink from its outline (unhinted, exact to
the curve: `GlyphMetrics::ink`); text keeps its boxes (step 2). Then:

- A glyph's step is its ink box's extent along the chord (step 2's rule,
  with the ink's width and height for `advance` and `line_height`) plus
  its side bearings, `advance − ink width`, which do not turn with the
  path. A space has no ink, and steps its advance: on a steep side too,
  not a whole line.
- A glyph's ink is centered on the path its left bearing plus half its
  extent into its step, where a line would set it; on a closed path it
  is pushed outward by the support of the ellipse its ink box bounds,
  along the normal of the chord across its own reach — on a side the
  box's half-extent, as text's; round a turn it turns with the normal,
  so the ink's center traces a convex path round a sharp corner, where
  the box's corner reach would swing it out past the side and back. So
  the box's corner crosses the path there; the ring's one constant
  (§6.2 step 3, ruling B52.2) is what keeps it off the outline, and
  moves every ink alike, so the gaps below are the pattern's still.
- Each glyph after the first is then set where its ink is as far from
  the last glyph's as a line would set them — the last's right bearing,
  every space's advance and every gap between steps since, and its own
  left bearing — measured as the distance between the two ink boxes.
  Where the path runs straight that is where the step put it; where it
  turns — a tight corner pushed outward, two inks either side of a
  sharp one — the step alone would not keep it. The distance is found
  by the distance between the centers, which grows continuously as the
  glyph moves on around a convex outline where the boxes' own gap
  stands still as one slides past the other's corner: a few rounds,
  each solving the centers' distance that leaves the gap the last
  round left, so the glyph moves continuously with the glyphs before
  it, as the ring's spacing solve needs.
- Two inks the font sets touching or over each other in a row, as it
  does `──`, keep a beat instead (ruling B52.5, `kept_gap`): their
  centers lie as far apart as in that row, plus the spacing, all the way
  round, corners included, and never nearer than where the inks just
  touch. Held touching round a ring, a `─` would be a solid bar down
  each side; kept to a beat it is a line along the top, a staircase on a
  curve and rungs down the sides, and tall marks do not climb over each
  other. An open path keeps the same beat.
- A ring's seam is that same gap: the copies are spread until the last
  glyph's ink is as far from the first's as owed. Where two inks touch in a row and no
  spacing is asked, the ring takes a copy more than leaves a gap and
  draws every beat nearer by an even share, so that its level sides show
  none (B52.5). The last space, or a
  glyph whose ink was set further on than its steps, may step past the
  path's end; its ink is then where the path begins again. An ink that
  leaves a sharp corner behind it may move many times as far as the
  spacing does, or jump, along a stretch where its gap stays as it is,
  so that no one spacing closes the seam (#367): such an ink is set
  within that stretch, where the seam closes. A ring that closes
  neither way (one so large that its floats cannot) reports it.

Every two consecutive inks are so as far apart, measured box to box —
or, of two that touch on a line, center to center — wherever the ring
runs: as far as the font sets them on a line, plus the spacing. `Fit` predicts an ornament's length the same way.

**A directional ring** (#324). A `repeat` ring with a `vertical` text
or `corners` lays its spans where the outline runs level, its
`vertical` text where it runs steep, and a corner where it turns as a
box does, so `─ │ ┌ ┐ ┘ └` round a rectangle reads as a box — the
owner's option (c) on #322. Glyphs stay upright (D9); this replaces
step 4's walk and lay for such a ring (`format/schema.md`, "Directional
ring"):

- **Runs.** The outline is parted at its four diagonal support points,
  where it runs at 45°, into four runs: the top and the bottom level,
  the two sides steep. The choice changes there and nowhere else.
- **A box's turn.** A turn is a box's where a corner set there would lie
  on the outline: where the corner its two sides meet at, run straight
  on, lies within half a line height of the outline's turn — a sharp
  corner, or an arc up to about a glyph wide; not a wider arc, nor an
  ellipse's tip taller than about a line. A side between two box turns
  runs straight, from its box's corner to the next.
- **Hysteresis.** A run shorter than three line heights that ends on a
  curve is no run of its own: its neighbors take it, parted where the
  outline faces straight out. A side between two box turns is a side
  however short.
- **Corners.** Set at box turns only, cell to cell with their neighbors
  — on the level text's baseline, centered on the vertical text's box —
  and all four or none: none where the cap cannot hold them all, or
  where a side too short to part them would set two over each other.
- **Spacing.** Each run lays whole glyphs, its gaps measured along the
  way it reads, every gap the spans' own as a line sets two of them
  plus `spacing`, the end gaps — to a corner, or to where the outline
  turns — included. A run holds as many glyphs as leave no gap looser
  than that, and presses what is left evenly into its gaps: never
  looser, so box-drawing strokes never part.
- **Cap and budget.** Its corners first, then each run a share of what
  the cap leaves by what it needs, a run that lays less passing the
  rest on, and a run its share cut laid again where that lays more. Its
  work — its reshape, its path's reads and the glyphs it sets — is
  budgeted as a `repeat` ring's (#310); a ring its budget stops, or its
  cap holds, says so (`RingLoss::Short`).

**A frame's lines** (ruling R27; §6.2 step 5). The modes act on the
two lines, each against its own span, with no gap below zero between
glyph extents. This is how the lines are parted and sized; they are
then laid along the diagonal halves (rulings R32, R33, R33.1; §6.2
step 6), where `spread`'s spacing and `once`'s centering and filler
give way to the span and the sides:

- `fit`: the largest scale in `[min, max]` at which each line, laid
  with no extra spacing, fits its span — found by bisection on the
  lines' advances times the reshape's size factors, then reshaped; a
  reshape that lays a line longer than predicted shrinks the scale by
  the overrun and reshapes again, a bounded number of times, never
  below `min`. Text too long even at `min` keeps the top line whole —
  it is parted again to take the most words that fit there — and the
  bottom line is cut at the last grapheme boundary that fits (step 4).
  Only with an explicit line break, or a first word that alone
  overruns the top, can the top line be cut too.
- `spread`: each line spread over its whole span, its first step at
  the span's start and its last ending at the span's end.
- `once`: each line at its declared size, centered on its span; a
  filler fills the rest of each span with whole copies, on both sides
  of each line, never touching it.

**The modes and the readable lay** (rulings R25, R25.1, R26). On a
`repeat` ring and on a connector, the fit mode acts in the walk; the lay then keeps its end condition. Under
`Spread` and `Fit` each stretch ends where its part of the path does,
so the last ends where the walk ended, at the path's end. Under `Once`
and `Repeat` each keeps the walk's spacing where that fits its part,
and takes less where not. Spacing never goes below a zero gap. Where
even no gap passes the path's end — the cases with no slack: a full
`Repeat`, `Once` with a filler — the placement is cut at the last
grapheme boundary that fits, as `fit` step 4 cuts: whole filler copies
or repeat clusters from the end first, the text only if none is left
(then last-read cluster first). This is the one case in which the
placed glyphs differ from the walk's: at the end, by the cut clusters
only. `Fit` measures `L` as the text will be read — every torn word
moved whole, and a stretch that would run on into one read the other
way counted as overrunning — when it chooses its scale, so it keeps the
whole text, every word whole, and cuts only at `min` (step 4); when
spreading the rest moves glyphs between stretches so that the text as
read no longer fits, it shrinks the scale by the overrun and reshapes
again, a bounded number of times.

### §6.5 What is shaped, and when

- A flow is shaped when its spans, fonts or sizes change — and only
  then. Moving a node re-places its flows without reshaping; resizing
  re-places box flows and re-shapes `Rel`-sized rings (their font
  size changed), for that node only.
- Box-flow measurement (the fitted size, §5.5) comes from the same
  shaping and is cached with it.
- Hit testing maps a placed glyph back to its span through the
  projection map, which is how a click on a linked span finds its
  link (§11).

---

## §7 The file format

This section is the normative summary of the format. Field-level
detail (every object's keys, value spellings, bounds and the error
kinds) is in `format/schema.md`. Where the two say the same thing they
must agree exactly. The implementation is
`lib/baumhard/src/document/format/`.

### §7.1 Shape

A map is one strict, typed JSON object (D4). It holds these top-level
keys, in the order the saver writes them:

- `format`: an integer, `1`;
- `name`;
- `theme`: absent is the one spelling of the empty theme;
- `background` (D12): absent is the one spelling of black, the
  default, and it is read after the theme it may name;
- `palettes`;
- `defaults`;
- `edits`, `presentations` and `verbs`: definitions (§10, §11);
- `nodes`.

Only `format` and `name` are required. Every object denies keys it
does not define.

**The node list is flat** (D30). `nodes` holds every node exactly
once, in depth-first pre-order. A node with no `parent` key is a
top-level node; one with `"parent": p` hangs from the node whose `id`
is `p`. No key says where a node is: there is no `children` key and no
depth. A node's own content (sections, frame, connector, links) is
nested inside it, at most 9 JSON levels below the node object, by the
schema. The tree is not nested, so neither the format nor the loader
bounds its depth.

**Pre-order is checked, not repaired.** A node's `parent` must be on
the chain of the node listed before it: that node, or one of its
ancestors. Anything else is refused at the node's `parent`:
- `ParentIsSelf`: the node names itself;
- `ParentNotEarlier`: no earlier node has that id;
- `ParentNotOnChain`: the parent's subtree has already ended. The
  message lists the ids a node here could name, nearest first, at most
  8.

So every subtree is one contiguous block of the list, and no cycle,
orphan or second parent can be written.

**Rows are listed in the order the map keeps them, or refused.** The
following are in ascending `channel`, and equal channels keep the
order written:
- sibling nodes, and the top-level nodes among themselves;
- a node's `sections`;
- a frame's `rings`.

One whose channel is below the one before it is refused
(`SiblingsOutOfOrder`). Neither the loader nor the saver ever sorts a
row. `links` and `spans` have no channel; their order is the order
written.

**The saved layout** (D31):
- The header is pretty-printed with two spaces.
- Each node is a block: `    {` on its own line, then one line per
  key the node has, then `    }`.
- A key line is six spaces and `"key": value`. The value is in compact
  form, with `", "` between members and `": "` after each key, and it
  never spans two lines.
- Keys come in the node table's order, so `id` and then `parent` lead
  every block.

A two-node map, exactly as the saver writes it:

```json
{
  "format": 1,
  "name": "Genesis",
  "nodes": [
    {
      "id": 1,
      "position": [0.0, 0.0],
      "sections": [{"spans": [{"text": "In the beginning", "size": 24.0, "weight": "bold"}]}],
      "links": [{"to": 2, "kind": "line"}]
    },
    {
      "id": 2,
      "parent": 1,
      "position": [320.0, -80.0],
      "sections": [{"spans": [{"text": "the heaven"}]}],
      "connector": {"spans": [{"text": "·"}]}
    }
  ]
}
```

A changed key is one changed line in a diff. Edits to keys of one
node that are not on adjacent lines merge cleanly. Two edits to
neighboring keys are one git conflict, as for any line-based text. So
is an edit to a node's last key while another branch appends a key
after it, because the append adds a `,` to that line. A moved subtree
is a moved block of lines. `grep '"parent": 7,'` finds a node's children.
`format/schema.md` ends with a larger example, the fixture
`tree.mandala.json`.

### §7.2 Rules

- **One document, one text.** A document saves to exactly one text,
  byte for byte. A text loads if and only if it spells a valid
  document. The only alternative spellings are at the JSON level
  (whitespace, string escapes, number forms, key order) and the few
  value spellings `format/schema.md` lists. The order of the node list
  is part of the document.
- **Strict.** These are load errors that name the JSON path:
  - an unknown key, or a wrong type (`null` is not an absent key);
  - a duplicate key;
  - a reference that names nothing (a `parent`, a link's `to`, a verb,
    a palette, a theme variable). A font family is not such a reference
    (#329, the owner's decision on that issue: a map that names a family
    the machine lacks "never fails to load"): a name no compiled face
    bears is an installed family, which the machine opening the map may
    lack. Only a name that cannot be one is refused — empty, holding a
    control or bidi character, or longer than 256 bytes;
  - a number outside its bound, which is never clamped.

  The first error ends the load and no partial document is returned.
  Nothing unknown is preserved, and there is no skipped-construct
  report.
- **Typed on read.** `"var(accent)"`, palette names, font families,
  shapes, anchors, fit modes, weights and verb references become their
  typed forms (§5.3) while the file is read. The document never holds
  the string forms, but for an installed font family, which is held by
  the name the file gives it (#329).
- **The text.**
  - It must be UTF-8.
  - A byte-order mark is refused (`ByteOrderMark`).
  - CR LF is accepted. The saver writes LF only, ending with exactly
    one newline.
  - Key order is never significant to the loader.
- **Identity.**
  - Every node has an `id` in `1..=4294967294` (`MAX_NODE_IDENT`).
  - Ids are unique: a repeated id is `DuplicateId`, which names where
    the id first appears.
  - Ids are written as the document holds them and never renumbered,
    and they say nothing about structure.
  - A link's `to` names any node but the link's own (`DanglingLink`,
    `SelfLink`). It is resolved after the last node, so it may name a
    later node.
  - Verb and presentation targets are not resolved at load: a missing
    node is skipped when the step runs (D27).
- **The id counter** (D32, §5.2) is not saved. A load starts it one
  above the highest node id and above every node id a verb or
  presentation target names. `ids::first_free_ident` applies the rule.
  `ids::idents_named_by` is its one source of named ids:
  - It runs once when a document is made, a load included, and stores
    no field.
  - It names nothing today, because definitions have no targets until
    V1-D1 to V1-D3 (#250–#252), which extend it there and nowhere
    else.
  - `parent` and `to` need no entry. They must name a node of the map
    on load and in `check_savable`, so no saved file can hold one that
    does not. The writer (B4) removes the links into a removed node in
    the same request.
- **Names.** Theme variants and variables, palettes, and the ids of
  edits, presentations and verbs must be non-empty (`EmptyName`). They
  may not hold a C0 or C1 control, DEL or a bidi control
  (`NameNotPrintable`). Names are compared byte for byte, without
  normalization. A name that is not a plain identifier is quoted in
  paths (`palettes["My Palette"][0].frame`).
- **Loading: three linear passes.** No pass recurses on the depth of
  the tree.
  1. *Gates:* `MAX_MAP_BYTES`, then the byte-order mark, then UTF-8.
  2. *Index:* one parse captures each top-level value, and each node,
     as a borrowed `&RawValue`. A JSON syntax error anywhere in the
     text is reported here. Then `format` is checked, wherever it sits:
     a positive integer other than `1` is `UnsupportedFormat`. Only
     after that is an unknown top-level key refused.
  3. *Build:*
     - The top-level values are read in the order §7.1 lists them.
     - Each node is read from its own extent and appended, so one node
       is read at a time.
     - A row is checked where it stands, then read one item at a time
       as each element is appended (`Rows`), however many items a node
       holds.
     - A node's row of child elements is shape-checked when the node
       leaves the chain, so each element is checked once.
     - Links resolve last.
     - The document takes the loader's ident index
       (`Document::from_loaded`).

  The ident maps are keyed (below). Every append is O(1), because a
  row is never out of order.
- **Errors.** A `LoadError` is `{ path, node, position, kind }`.
  - **`path`** is the JSON path from the root. It addresses a node by
    its place in the list (`nodes[3].frame.rings[0]`), never by its
    id.
  - **`node`** is `NodeContext { index, id, excerpt }`, present on
    every error inside `nodes[i]`. If the rest of the node does not
    read, the id is read on its own. The excerpt is the first span of
    the lowest-channel section, else of the first ring. It is cut at
    32 grapheme clusters or 256 bytes, whichever comes first.
  - **`position`** is `TextPosition { line, column }`, 1-based, with
    the column in bytes. It is exact for an error the JSON reader
    finds. For an error found after the node is read, it is the line
    of the node's opening `{`.
  - **Rendered**, an error in `format/schema.md`'s example map reads
    `nodes[2].parent: no node before this one has the id 3; a parent
    comes before its children (node 5 "the firmament", line 63)`.
  - File text in a message (the excerpt, names, keys and reader
    messages) has every control, line separator and bidi control
    escaped.
  - Which error is first is fixed:
    1. the gates;
    2. syntax;
    3. `format`;
    4. the other top-level keys;
    5. the nodes in list order, and within a node, reader errors first,
       in text order;
    6. the links.

  A `SaveError` is `{ path, node, kind }`, with the same `path` and
  `node`.
- **Saving.**
  - `save_to(&Document, &mut impl Write)` streams. It writes the
    header, then each node's block as the arena's pre-order walk
    reaches it, so one node's DTO exists at a time and no text is
    cloned. A failing writer is `SaveErrorKind::Io` at that node.
  - `save(&Document) -> Result<String, SaveError>` is `save_to` into a
    buffer.
  - **Deterministic output:**
    - keys in schema order;
    - name-keyed objects in ascending byte order of the name;
    - `f32` values in their shortest round-trip form;
    - U+2028, U+2029, the bidi controls, DEL (U+007F) and the C1
      controls (U+0080–U+009F, U+0085 among them) escaped as
      `\uXXXX`, lowercase hex (R23), so no control character stands
      raw in a saved file.

    An unchanged document saves byte-identically.
  - **Nothing derived is written**: no fitted sizes, depth, child
    lists, resolved colors or copied defaults. An unset optional key
    is omitted, and so are the defaults `format/schema.md` lists.
  - **`check_savable(&Document)`** refuses, with the path the value
    would have, any document whose file would not load. `save_to`, and
    so `save`, calls it first and writes nothing on a refusal.
    - It hands each node to the loader's own builder, so the two
      cannot disagree.
    - It holds one node at a time (`Keep::OneNode`): each node is
      built, checked and freed before the next.
    - It runs the full build only when it cannot decide alone, for a
      refusal about ids, parents or links (`OneNode::Unsure`). That
      build names exactly the error a load would.
- **One rule per place-dependent value.** The loader and
  `check_savable` judge what a file may say. B3's `validate` and
  `validate_applied` judge what an edit may make. Both call the same
  predicates:
  - in `document::place`: a text size's `Unit`, `sizes_its_own_text`
    (a span in a ring sets no size), `nameable_font` and `name_fault`;
  - in `document::bounds`: `check_channel` (a channel is at most
    `MAX_CHANNEL`, 4294967295) and `check_zoom_window` (each zoom
    bound is above 0, and `min` is not above `max`).
- **Keyed id maps.** File ids and names are chosen by whoever wrote
  the file, so every map or set keyed by one is a `document::keyed`
  `KeyedMap` or `KeyedSet`. That covers the loader's node ids, verb
  ids, definition ids, font names and unknown top-level keys, and the
  document's ident index. The hash is SipHash-2-4 under a per-process
  key from `getrandom` (in the browser, `crypto.getRandomValues`).
  With no system randomness, the key falls back to std's
  `RandomState`, with a warning.
- **Platform limits** (ruling B20.1 on #320). On wasm32, memory is the
  only limit, and there is one: what a map needs once it is loaded,
  projected and copied by the renderer, `elements × 8 KB + string bytes
  × 400` (`WASM32_BYTES_PER_ELEMENT`, `WASM32_BYTES_PER_STRING_BYTE`,
  held to the wasm32 probe's measurements), is at most the 2 GiB of
  `WASM32_MEMORY_BUDGET` (`MAX_MAP_COST`). Each verb, edit and
  presentation counts as one element. A map past it is refused with how
  large it is and how large a map may be (`OverBudget`); an edit that
  would take a map past it is refused too, and so is a save.

  What a map needs is known only once its text is read, so
  `MAX_MAP_BYTES`, 357,913,941 bytes, refuses before parsing a text the
  same budget could not read (`TooLarge`): a load needs at most
  `WASM32_LOAD_BYTES_PER_TEXT_BYTE`, 6 bytes, per byte of it.

  Both are `None` on native, where a load's elements are bounded only
  by the arena's slot count, `ARENA_MAX_ELEMENTS` (4,294,967,294;
  V1-A7 #301; `TooManyElements`). Nothing checks memory during a
  projection: the few shapes that need more than in proportion are
  #420's, #316's and #414's. Tree depth has no limit. A
  count that an index addresses (palettes, theme variables and
  variants, verbs, edits, presentations) is at most 65,536.
- **Versioning.** `format` is `1`. Any change that a format-1 reader
  would refuse, or would read differently, bumps it. A newer file is
  refused as `UnsupportedFormat` before anything in it but its JSON
  syntax is judged.
- **Extension.** `.mandala.json` (D19), so a file in the old format is
  never mistaken for one in the new. The WASM build's `?map=`
  parameter and every tool accept only this extension.

### §7.3 What happens to existing maps and tools

- The repository's maps (`maps/*.mindmap.json` and the test fixtures
  still in the old format) are converted **once**, in the cut-over
  sub-issue, by a throwaway script that is not committed. The
  converted maps are checked by screenshot against the old app's
  rendering. The conversion carries no fill across (D12): a node's
  `style.background_color`, a palette group's `background` and an
  override of either are dropped, and `canvas.background_color`
  becomes the map's `background` — a literal as it is (made opaque),
  a `var(--name)` as `var(name)` of the theme the conversion builds.
  So the converted maps are checked against the old app's rendering
  with the node fills left out. The format's own fixtures
  (`lib/baumhard/src/document/format/fixtures/`) are already in this
  format, and every one of them saves back byte for byte.
- `maps/testament.mind` (the miMind original) and every legacy path
  are deleted:
  - the baumhard loader's legacy shapes, with `mindmap/loader.rs`'s
    own `MAX_MAP_BYTES` (§7.2);
  - `maptool convert` (`--legacy`, `--portals`, `--sections`);
  - `format/migration.md`;
  - `format/legacy-schema.md`, which is where B2 moved the old schema
    when `format/schema.md` became this format's reference;
  - `crates/maptool/src/migration_advice.rs`;
  - the legacy custom-mutation shape (`mutations` + `target_scope`);
  - `unknown_keys.rs`, with `MAX_UNKNOWN_KEYS`.
- `maptool` is rebuilt as a client of `Document` (§14): `show`,
  `grep`, `export` and `verify` read through it; `apply` runs its
  command and writes through `Document::apply`.

---

## §8 One writer

### §8.1 The API

```rust
impl Document {
    pub fn apply(&mut self, req: EditRequest, source: ChangeSource) -> Result<Revision, ApplyError>;
    pub fn undo(&mut self) -> Option<Revision>;
    pub fn redo(&mut self) -> Option<Revision>;
    // §9
    pub fn begin(&mut self, source: ChangeSource) -> Result<Transaction, ApplyError>;
    pub fn stage(&mut self, tx: &Transaction, req: EditRequest) -> Result<(), ApplyError>;
    pub fn commit(&mut self, tx: Transaction) -> Option<Revision>;
    pub fn cancel(&mut self, tx: Transaction);
}

pub struct EditRequest { pub mutator: DocMutatorTree, pub anchors: Anchors, pub label: String }
```

(Illustrative, as in §4: the exact signatures are V1-B4's.)

`Document::apply` is the **only** way the document changes after
load. Actions, console verbs, IPC, drags, the text editor, the color
picker, frame previews, edit handlers, animated edits and verbs all
build an `EditRequest` and call it (or the transaction API, §9).

### §8.2 Guarantees

- **All or nothing.** If any mutation in a request fails validation,
  the request's journal is reverted and an `ApplyError` names the
  element and field. The document is never left half-applied.
- **Validation lives in the mutations.** Numeric bounds (canvas
  coordinates, font sizes, radius 0–100, `Rel` sizes), structural
  rules (no node moved under its own descendant; removing a node also
  removes links that target it, journaled) and reference integrity
  are checked where the value is written. A setter can no longer
  forget a bound the loader enforces (issue #208's class).
- **One history.** Each successful `apply` or `commit` pushes one
  history entry: its journal, its `ChangeSource` and its label. Undo
  reverts, redo replays (§4.5); a new apply clears the redo branch.
  A multi-selection edit is one request with several anchors — one
  entry. The history holds at most `history_limit` entries (D18):
  default **50**, set in the user's `settings.json` (a new file in the
  existing `user_config` layering — the XDG config directory on
  native, `localStorage` on wasm32). Dropping the oldest entry frees
  the subtrees its journal detached.
- **Revision and dirty.** Every apply, commit, undo and redo advances
  the revision. `dirty` is `revision != saved_revision`, so undoing
  back to the saved state is clean again.
- **Sources.** `ChangeSource::{Action, Console, Ipc, Input, Edit,
  Verb, Undo, Redo, Presentation}`. Every apply declares one; there is
  no fallback. `Presentation` tags the presentation layer's changes
  in the change feed (§12), which never enter the history.

### §8.3 What it replaces

The 13 `UndoAction` variants, `undo.rs`, `undo_action.rs`, the
undo-envelope helpers (`mutate_node_with_*_undo`), `mutate_edge`,
`closure_helpers` fork-on-edit, per-setter undo pushes in app code
(`moving_node.rs`, `dispatch/native.rs`), `with_source`, and
`mark_dirty` as a call sites must remember.

### §8.4 The gate

A source-scan test (the pattern of
`test_no_production_code_sets_dirty_directly`) fails if any code
outside `lib/baumhard/src/document/` obtains a mutable reference to a
document element or the document tree. The loader constructs; apply
writes; nothing else does.

---

## §9 Transactions — live interaction

A transaction is a staged edit that is re-staged every frame and
becomes one history entry when it ends.

```
begin ─▶ stage(req₁) ─▶ stage(req₂) ─▶ … ─▶ commit   (one undo entry)
                                       └──▶ cancel   (document as before begin)
```

`stage` reverts the previous staged journal and applies the new
request — so a drag stages `position += total_delta` each frame,
never an accumulation of per-frame deltas, and the document is exact
at every frame. Staged changes flow through projection like any
other change (§12): the drawn result of a drag *is* the document,
not a preview painted over it.

| Interaction | Staged request |
|---|---|
| Node / subtree move | `position += Δ` at each moved node |
| Section move, node / section resize | `offset += Δ`, `min_size = s` |
| Connector / link handle drag | control point, anchor |
| Label drag | `t`, `offset` |
| Text editing (sections, rings, labels, path content, single-line editors) | `replace_spans` from the editor's span buffer, once per change — one undo entry per session, as today |
| Color picker hover, frame/border preview | the previewed field |
| Animated edit (§10) | the edit's journal interpolated at `t` |

Rules:

- At most one transaction is open at a time. Who yields when a second
  change arrives is D28: interactive transactions refuse it; an
  animated edit is fast-forwarded and committed first.
- `stage` and `cancel` discard the reverted staged journal
  (`Journal::discard`), so a long editing session frees what each
  stage detached.
- `undo` while a transaction is open cancels it first.
- Saving while a transaction is open writes the committed state:
  revert the staged journal, serialize, replay — cost proportional to
  what is staged.
- This deletes every bespoke preview mechanism: drag offsets applied
  to the tree (`apply_drag_delta*`, `apply_*_resize_to_tree`), the
  text editor's direct `DeltaGlyphArea` writes, `label_edit_preview`,
  `portal_text_edit_preview`, `color_picker_preview`,
  `border_preview`, and the per-frame model writes of the edge-handle
  and label drags.

---

## §10 Edits and Presentations (D6)

A map has two kinds of behavior, and the design keeps them apart at
every level: different Rust types, different lists in the file,
different console commands, different rules.

| | **Edit** | **Presentation** |
|---|---|---|
| Purpose | Change the map | Perform the map |
| Saved | Yes | Never |
| Undo | One history entry | Never in history |
| Marks the map changed | Yes | No |
| Document revision | Advances | Unchanged (has its own presentation epoch for IPC events) |
| Animation | Optional — animates into place, then commits | The usual case |
| Structural commands | Allowed | Not allowed (load error) — but `hidden` and `opacity` are fields, so presentations can hide, reveal and fade nodes (D17) |
| Typical triggers | Key binding, console, command; a verb step | Hover, click, links, verbs |
| Examples | flower layout, tree cascade, grow font | hover lift, click pulse, shimmer, reveal |

The names are the API: `EditDef` / `PresentationDef` in code,
`"edits"` / `"presentations"` in the file, `edit …` / `present …`
on the console. "Persistent", "Toggle" and `target_scope` are gone.

### §10.1 Edits

```json
{ "id": "grow-font", "name": "Grow font", "mutator": { … }, "animate": { "ms": 200, "easing": "ease-out" } }
{ "id": "flower-layout", "name": "Flower arrangement", "handler": "flower", "animate": { "ms": 400 } }
```

- **Declarative edits** declare a **reach** (`self`, `children`,
  `descendants`, `subtree`, `parent`, `siblings` — node sets relative
  to the anchors), a **target** (`node`, `sections`, `spans`,
  `frame`, `rings`, `connector`, `links`, `labels` — elements within
  those nodes) and an optional predicate `filter`. The resolved
  elements become the request's anchors, and the edit's mutations
  apply once to each. An advanced form carries a full mutator AST
  (§4.3) instead. Authored edits cannot move nodes or insert links;
  those need arena ids and belong to handlers.
- **Handler edits** name a Rust handler for algorithms the AST cannot
  express (radial and cascade layouts). A handler is
  `fn(&Document, &Anchors) -> DocMutatorTree`: it **reads** the
  document and **returns a mutator**. It never writes. That is what
  gives every handler undo, animation and IPC events for free. A
  cascade also sets both ends of the parent-to-child lines it lays to
  `auto` (ruling V1-B74.13, #453).
- **Animated edits** run as a transaction (§9): apply once to learn
  the journal's before/after values, then stage the interpolation at
  each frame (§4.6), then commit — one history entry, identical to
  the instant edit. `undo` during the animation cancels it.
- **Sources** keep the existing precedence, App < User < Map:
  `assets/edits.json` (bundled), the user's `edits.json`, and the
  map's `"edits"`. The node-inline tier is removed: definitions live
  at map level, and a node refers to them through verbs.

### §10.2 Presentations

```json
{ "id": "glow",    "play": "while", "mutator": { … }, "animate": { "ms": 150 }, "return": { "ms": 300 } }
{ "id": "pulse",   "play": "once",  "mutator": { … }, "animate": { "ms": 120 } }
{ "id": "shimmer", "play": "loop",  "layer": "glyph", "mutator": { … }, "animate": { "ms": 900 } }
```

**Lifecycle (`play`):**

| `play` | In | Holds | Out |
|---|---|---|---|
| `while` | animates in on start | while its trigger holds (hover) or until stopped | animates back out (`return`, defaulting to `animate`) |
| `once` | animates in | — | animates straight back out |
| `loop` | in, out, in, … | until stopped | finishes the current cycle back to rest |
| `hold` | animates in | until stopped or the map closes | animates back out when stopped |

**Vocabulary (`layer`):**

- `document` (default): the mutator is written in document terms —
  position, size, colors, span style, frame fields, `folded`. It goes
  through projection like an edit, so lifting a node on hover moves
  its connections with it.
- `glyph`: the mutator is written in glyph terms and applied to the
  target's projected glyph runs — per-glyph offsets, colors and scale
  within a TextFlow run (§13.2). These are effects with no meaning
  in the data: wave, shimmer, jitter.

**Sequential reveal (D17).** A map that expands for the viewer is
built from two verbs and one presentation, with no special mechanism:

```json
"presentations": [
  { "id": "concealed", "play": "hold",
    "mutator": { "…": "set hidden = true, opacity = 0" },
    "return": { "ms": 400 } }
],
"verbs": [
  { "id": "begin", "steps": [ { "present": "concealed", "on": { "channel": 1, "within": "map" } } ] },
  { "id": "next-1", "steps": [ { "stop": "concealed", "on": { "nodes": [4] } } ] }
]
```

`begin` conceals every channel-1 node; each `next-*` verb stops the
presentation on one node, which plays its `return` — `hidden`
switches off as soon as the return begins (`snap: end`: hidden only
while fully concealed) and `opacity`
animates back to 1. The saved map always shows every node; the
concealment exists only while it is being performed.

**The presentation layer.** Active presentation instances form a
layer on top of the document:

```
committed document ⊕ open transaction ⊕ presentation layer   →  projection
```

- Each instance holds the journal of its current application.
- Any change underneath — `apply`, `stage`, `undo`, `redo` — reverts
  the layer (newest first), makes the change, and re-applies each
  instance at its current progress. The history journal therefore
  contains only the edit, and a presentation always sits on top of
  the current map. Cost is proportional to the active instances'
  reach.
- Save writes the document with the layer reverted. A presentation
  can never reach the file.
- Starting a presentation that is already active on the same target
  restarts it rather than stacking it. An instance none of whose
  elements is in the map is not active: a start replaces it where the
  target names something now.
- `glyph`-layer instances re-apply to any glyph run the projector
  rewrites (the glyph journal names them).

---

## §11 Verbs and triggers (D7)

### §11.1 Verbs

A **verb** is a named sequence of steps the map exposes as its public
interface — what makes a map interactive.

```json
{ "id": "reveal-chapter-2", "name": "Reveal chapter 2",
  "steps": [
    { "present": "fade-in", "on": { "nodes": [12, 13, 14] } },
    { "wait": 300 },
    { "present": "glow", "on": { "channel": 2, "within": "self" } },
    { "edit": "flower-layout", "on": "self" },
    { "stop": "glow", "on": "self" }
  ] }
```

| Step | Effect |
|---|---|
| `present` | start a presentation on the targets |
| `stop` | stop a presentation on the targets (it plays its way out) |
| `edit` | apply an edit to the targets — an undoable change to the map, recorded with `ChangeSource::Verb` |
| `theme` | make a variant of the map's theme the active one — an undoable change to the map, recorded with `ChangeSource::Verb`; it takes no `on` (ruling B75.1 on #255) |
| `wait` | wait on the app clock (virtual-clock aware, so headless and IPC runs are deterministic) |
| `verb` | run another verb (recursion is bounded and checked at load) |

**Targets** (`on`): `"self"` (the node the trigger fired on),
`"selection"`, `{ "nodes": [ids] }`, `{ "channel": n, "within": "self" | "map" }`,
`"children"`, `"descendants"`. Channels are how a verb addresses a
group of nodes ("animate the channel-2 children out") — the purpose
`format/channels.md` gave them from the start. A `{ "nodes": [ids] }`
id that names no node is skipped at run time with a logged warning
(D27); deleting a node a verb names is an ordinary delete, and the map
still loads. Its id is never issued to a new node while the verb names
it (D32).

**Edits are visible in a verb.** A verb that contains `edit` or `theme` steps is
listed as changing the map (`verb list`, `describe`), so "Flower
arrangement" on a button is visibly a save-able change, and "Reveal"
is visibly a performance.

Verbs take no parameters in V1; the step format leaves room for them
without a breaking change (V2 epic).

### §11.2 Triggers in V1

| Trigger | Invokes |
|---|---|
| Node click | `node.on.click` |
| Node hover | `node.on.hover` — **held** for the hover's duration: leaving the node stops every `while` presentation the verb started |
| Span link click | a span's `link: { "verb": id }` (or opens `{ "url": … }`) |
| Console | `verb <id> [node-id]` |
| IPC | `act.verb` (and the `mandalactl verb` command, shipped in the same PR per CLAUDE.md) |
| User and app macros | a `verb` step |

Buttons as a node feature, keyboard triggers, map-load and timer
triggers, and verb parameters are V2 (the trigger mechanics are a
separate design discussion).

### §11.3 Trust boundary

A map's verbs can only start and stop presentations, apply the map's
own edits (including built-in edit handlers), make a variant of the
map's own theme the active one, wait, and call verbs. A variant switch
(ruling B75.1 on #255, for the theme buttons `main` had) changes only
the map, by a list the map itself holds, so it reaches nothing the
other steps do not.
They cannot run console lines, Actions or anything that touches files
or the process. **Map verbs replace the map-level and node-level macro
tiers** (`MindMap.macros`, `MindNode.inline_macros`), which today can
run arbitrary console commands from a map someone sent you. App- and
user-level macros remain the user's own automation and can invoke
verbs.

"Verb" also names console commands and `mandalactl` commands. In
prose where it is ambiguous, this design says **map verb**.

---

## §12 Projection — forward only, proportional to change

The projector lives in `lib/baumhard/src/projection/`. Its input is
the document (with the open transaction and the presentation layer
applied) and journals; its output is glyph mutator trees for the
glyph layers, and the glyph journals they produce.

### §12.1 Glyph layers

| Layer | Content | Replaces |
|---|---|---|
| Sections | one box-flow run per section | the node tree's container + section areas |
| Frames | one path-flow run per ring | `Borders` (one `GlyphArea` per glyph) |
| Connections | one path-flow run per connector / link, plus cap runs | `Connections` (one `GlyphArea` per glyph) |
| Labels | one box-flow run per label | `ConnectionLabels` |
| Voices | per end of a far line the words and the label it draws there, then its two trails (D36, #421) | `Portals` |
| Chrome | selection, handles, NodeEdit section frames, a text editor's caret, hover chrome — **view-only**, built from app state, not the document, and kept by the view itself, which writes them in its sync pass from the projector's reads (ruling K1 on #249: the caret follows the editor as the handles follow the selection, so no hook hands the pass's changes to chrome) | `EdgeHandles`, `NodeResizeHandles`, `SectionResizeHandles`, `SectionFrames` |

There is no fill layer (D12): the map's background is not drawn by
any layer but is the color every frame is cleared to, and nothing else
is filled.

Each layer is a `Tree<GfxElement, GfxMutation>` in the baumhard
`Scene`. A TextFlow becomes **one** glyph element (§13.2), not one
element per glyph.

### §12.2 State and maps

- **Projection map:** document `NodeId` → the glyph elements it
  produced (a node produces section runs, ring runs, its
  connector run, …). Hit testing uses the reverse direction to go from
  a glyph back to a span or node.
- **Projection state** per document element: resolved style values,
  shaped runs, measured fitted size, outline path, placement. This is
  where every value the old projection recomputed per pass is now
  cached.

### §12.3 The dependency index — captured, not declared

When the projector resolves a value, the resolver **records what it
read**: "ring 7's color read `Theme.var(accent)`", "connector 3's
endpoints read node 2's geometry and node 1's geometry", "node 5's
palette group read its depth". Those records are the dependency
index. A change re-projects the touched elements plus everything
whose recorded reads include them. Nothing is listed by hand, so the
index cannot drift from what projection actually reads.

Typical chains:

- Span text or style → section measurement → node fitted size → node
  geometry → its frame rings (placement; `Rel` rings
  re-shape), section placement, its connector, its children's
  connectors and links touching it, labels on those. Its siblings'
  connectors too: which side each is entered by hangs on whether a
  sibling hides it, and whether the line to another side runs clear
  (B74.3). So a child that moves can turn its siblings' sides, and any
  node that moves can turn those of a row whose lines run there; only
  the connectors whose side turned are laid again.
- A connector's or link's `far` and its ends → whether it is drawn along
  its path or at its two ends alone (D36): read from its own switch, its
  two ends and the one lay of its body, which stops at 16,384 glyphs,
  and never from its form before. A change of form fans the lines at its
  two nodes' sides again, and re-places the far voices round them. A far
  line also reads the text its two nodes begin with, which its ends
  quote (#421), and a voice what its own texts were tried against: the
  nodes there, the lines drawn whole there (B64.7), and the voices at
  other nodes that stay there. Every voice first takes its place as if
  there were none elsewhere; of two that come too near, one stays and
  the other looks again in a later round, clear of every one that stays
  (B64.5, B74.1). So a voice that moves makes none elsewhere move in
  turn.
- Theme variant switch → every element that read a variable of the
  theme, the map's background among them when it is a variable — and
  nothing else.
- Palette or `Defaults` field → elements whose resolution read it.
- `folded` → the descendants' projection is removed or added.
- `hidden` → the node's subtree, its connector and links touching the
  subtree are unprojected or projected.
- `opacity` → the alpha of every glyph run the node and its
  descendants draw (opacity multiplies down the subtree).
- Structural insert / remove / move → the subtree is projected,
  unprojected or re-placed; depth-dependent palette reads in a moved
  subtree are re-resolved.
- A path added to, removed from or moved off one side of a node → that
  side's paths are fanned again and laid again (D34); a drag that keeps
  their order lays the one dragged alone. The side itself is fanned and
  untangled again, whole, on every update that marks it: every frame of
  such a drag re-fans and re-samples all of the side's paths, though
  only the dragged one is laid.
- A node moved, reshaped, re-ringed, re-texted (its text edited, its
  font changed), hidden or shown, or its opacity or zoom window changed
  → the paths whose glyphs or labels its old region (the box round its
  text, and the box round its rings' inks by its outline) or its new one
  meets, found through an index of where each path's glyphs and label
  are, hide again what is behind it (#332); a path keeps no record of the
  nodes it met, which in a pile of nodes would be every pair (#420). None
  is laid again. A path laid again hides
  again, trying each of its glyphs, and its label's text, against the
  regions of their cells, and each of its glyphs, its caps' included,
  against its own label's text where that label is drawn (#340).
- A path's label moved, re-texted or removed, or the path's gap changed
  → that path is laid again and hidden again, and only that path: its
  own label is a region only its own glyphs keep their gap from (#340),
  and no other element reads it.

### §12.4 Zoom and pan

Neither pan nor zoom touches a tree or calls the projector: the
camera transform and zoom-visibility windows are applied by the
renderer at draw time. To keep this true, V1 drops the old
screen-space minimum and maximum font sizes of connections (D23); a
version that preserves the property is V2-13 (#271).

### §12.5 View-only glyph mutators

Selection tint, NodeEdit dimming, hover chrome and `glyph`-layer
presentations are glyph mutators applied over the projected layers.
When the projector rewrites glyph elements, overlays are re-stamped on
exactly those elements (glyph journal ∩ overlay targets) — not on a
fresh tree each frame, as `overlay_tree` does today.

### §12.6 Load, and the oracle

Load is the only full projection. A full projection function also
exists for one purpose: the **oracle test** (§16) — after every
mutation in the test corpus, the incrementally maintained glyph
layers must equal a full projection of the resulting document.

---

## §13 Renderer

### §13.1 Proportional updates

Renderer buffers are keyed by glyph element. The glyph journal from
each projection step names the elements whose runs must be reshaped,
re-placed, recolored or dropped; nothing else is visited. This
replaces `rebuild_buffers_from_tree` (reshape every node buffer) and
the comparison scan in `scene_shape_cache::refresh` (walk every
element and compare it to its cached inputs).

### §13.2 Positioned glyph runs

A TextFlow projects to one `GlyphRun` element: a reference to its
shaped run plus a placement — box layout for box flows, per-glyph
canvas positions for path flows — and optional per-glyph overrides
(offset, color, scale) that `glyph`-layer presentations write.
Shaping happens once per run (§6.5); re-placing a run moves positions
without reshaping.

Drawing glyphs at arbitrary positions from one shaped run is the one
renderer capability V1 needs that glyphon does not offer directly:
glyphon draws whole buffers at a single position. The spike (V1-C1,
#242) evaluated three ways to do it, two of them in code, and chose
the second.

**Decision: (b), a positioned-glyph pass of our own**
(`src/application/renderer/glyph_runs/`). For each `GlyphRun` in a
canvas tree, every glyph of its one shaped buffer is emitted at its
own position (`emit`), rasterized once into an atlas the pass holds
(`atlas`), and drawn as one instanced quad, every glyph of every run
in **one draw call per frame**, between glyphon's main text pass and
its chrome pass (the console, over its backdrop). An open overlay's runs
(the color wheel's, #434) are drawn last in the same call, in window
pixels. Nothing is shaped to draw a run and nothing is rotated; a pan
or a zoom touches no run. Proven on lavapipe through the frame every
window and capture draws: 500 glyphs on a circle are
one run, 500 instances and one draw call, add no glyphon buffer, and
are rasterized once per distinct glyph and subpixel bin; a
re-placement by whole canvas units, and a pan by whole pixels,
rasterize nothing (a sub-pixel move lands glyphs in other subpixel
bins, up to four keys per glyph, each rasterized once).

- **Placement.** Glyph *i* of a path run is item `placed.glyphs[i].glyph`
  of `ShapedRun::layout_glyphs()`, collected once per run. Its pen is
  `origin + pos + (0, baseline())` plus the tree's offset; the glyph's
  shaper offsets are added as `LayoutGlyph::physical` adds them
  (`font_size × x_offset`, `font_size × y_offset` subtracted), so mark
  stacking survives placement. A box run is its buffer drawn whole at
  `origin`, each glyph on its line's baseline; that baseline is
  floored to a whole pixel, where glyphon truncates the glyph's offset
  and rounds the line's, so a box run can sit up to one pixel from the
  same text drawn as a `TextArea` (V1-C2 switches box flows over and
  should expect it). Zoom is applied at
  render time: the glyph is rasterized at
  `font size × scale override × pixels per unit`, and the baseline
  lands on a whole pixel while `x` keeps cosmic-text's subpixel bin.
- **Overrides and opacity.** Overrides are indexed by drawn glyph
  (placed glyph, or layout order for a box). An offset moves the pen in
  canvas units; a scale multiplies the font size about the center of
  the glyph's **grapheme cluster's** box (the box placement gave the
  cluster; for a box run, the glyphs sharing one span byte range), so a
  combining mark scaled with its base stays on it; a color replaces a
  mask glyph's color, alpha included. The run's opacity multiplies the
  alpha of every glyph. A color glyph (emoji) keeps its own colors:
  neither its text color nor an override color reaches it, their alpha
  included, and its alpha is the run's opacity alone. A run with
  overrides is culled glyph by glyph rather than by its box, which is
  its hit-test box and does not move with them. Values a map authors
  (D29) degrade: a non-finite position or scale, a scale that is not
  positive, or a rasterized size past `MAX_RASTER_FONT_PX` (2048 px)
  skips that glyph.
- **The atlas.** Two pages, as glyphon has (`R8Unorm` masks,
  `Rgba8UnormSrgb` color), packed by etagere, starting at 256². When a
  bitmap does not fit, every entry of its page **stale for two frames**
  (drawn by neither the current frame nor the one before) is evicted
  first, and the page doubles (to the device limit) only when that
  frees too little — glyphon's order, evict before grow, though glyphon
  evicts least recently used one at a time and this atlas everything
  stale at once, because etagere frees a column only when all of it is
  free. Two frames, not one: "not drawn by this frame" includes what
  the frame has not reached yet, so a one-frame threshold evicted the
  rest of a steady view on an early miss and rasterized it again every
  few frames, and evicted each of two alternating views (the window and
  a capture at another scale) every frame. With two, a steady view and
  two alternating views stay resident (pinned by tests), and a
  continuous zoom still drops the sizes it left behind, the page
  holding about two frames of sizes (201 frames from zoom 1 to 3: two
  growths). A grown page is filled by rasterizing its entries again, as
  glyphon's is. A glyph that still does not fit is left out of that
  frame, warned of once, and asked for again next frame; the frame is
  drawn. A glyph with no bitmap, and one larger than the largest page,
  are remembered as drawing nothing, and forgotten with the stale
  entries.
- **Shared with glyphon:** the `FontSystem` (under the guard the frame
  already holds), cosmic-text's `SwashCache`, the render pass, the
  surface format and the camera. **Not shared:** the atlas, because
  glyphon's cannot be reached (below); until C2 and C3 move the
  remaining `TextArea` users to runs, a glyph drawn by both paths is
  rasterized into both atlases.
- **Public APIs relied on.** cosmic-text 0.19 (through glyphon's
  re-exports): `CacheKey::new`, `SubpixelBin`, `LayoutGlyph`'s public
  fields (`font_id`, `glyph_id`, `font_size`, `font_weight`,
  `cache_key_flags`, `x_offset`, `y_offset`, `color_opt`, and for a
  box `x`, `y`, `w`), `Buffer::layout_runs` (`LayoutRun::glyphs`,
  `line_y`, `line_top`, `line_height`), `SwashCache::get_image_uncached`
  and `SwashImage { content, placement, data }`. etagere 0.3:
  `BucketedAtlasAllocator::{new, allocate, deallocate, grow}`. wgpu 30:
  an instanced vertex buffer of `f32` attributes only (no integer
  attributes, which some WebGL2 browsers lack), one uniform buffer,
  `textureDimensions` and `vertex_index` in the vertex stage — nothing
  WebGPU or WebGL2 lacks.

**Rejected: (c), vendoring glyphon.** glyphon 0.12.0 is
`MIT OR Apache-2.0 OR Zlib`, so vendoring is allowed. The spike
vendored it and added a positioned-glyph prepare
(`TextRenderer::prepare_with_positioned`, a `PositionedGlyph` type and
an alpha multiply for color glyphs in the shader): 134 lines added
and 2 changed in upstream's 1,768, plus its manifest; every existing `TextArea` caller unchanged, the same frames
drawn from glyphon's one atlas in glyphon's one draw (branch
`v1/c1-spike-c-vendored-glyphon`, never to merge). It is rejected for
what the fork brings with it, not for what it does: as vendored, it
fails four of this workspace's gates — rustfmt (18 hunks under
`rustfmt.toml`), clippy at `-D warnings` (7 errors), the `unwrap`
posture scan (4 sites, one of them a panic on the atlas's growth
path) and the SPDX header check (7 files) — and brings two `unsafe`
blocks into a workspace that has none. Conforming it rewrites much of upstream and makes every
upstream release (glyphon follows each wgpu major) a hand merge;
exempting it carves a third-party tree out of the gates. Either is a
dependency-policy cost the positioned path does not need, since the
part of glyphon it would reuse — the atlas — is a few hundred lines
the renderer can own outright.

**Rejected: (a), placing glyphs through the layout glyphon consumes.**
cosmic-text 0.19 keeps a line's layout in a private field
(`BufferLine::layout_opt`) with no setter, and `LayoutGlyph::physical`
takes one offset and one scale for a whole line, so no glyph can be
moved inside a `Buffer`. The one upstream route to arbitrary positions,
glyphon 0.12.0's custom glyphs (`TextArea::custom_glyphs`,
`CustomGlyph`, `TextRenderer::prepare_with_custom` with a
`RasterizedCustomGlyph` callback), is rejected: a glyph is named by a
16-bit `CustomGlyphId`, which would have to name face, glyph and size
together, and glyphon offers no way to evict one key, so an id can
never be reused; the callback's output must match a size known before
the prepare or glyphon panics (`assert_eq!` in `validate`) inside the
frame; its subpixel bins come from the bitmap's corner, not the pen;
and a color glyph ignores the color, so a run's opacity could not
reach an emoji.

**What V1-C2 builds on it:** the positioned pass draws **every** run,
box runs included, and replaces per-element glyphon buffers for the
roles it migrates; renderer state is keyed by glyph element and
updated from the glyph journal (§13.1), replacing the comparison the
canvas pass still makes (`scene_shape_cache`); the per-frame instance
rebuild (O(visible glyphs), as glyphon's prepare is) may be cached per
run and zoom, with a pan as a uniform write, if C2 can keep whole-pixel
baselines; draw order between runs is walk order within the one draw,
and runs sit above glyphon's text only while both paths coexist. Once
nothing draws through glyphon, the renderer imports cosmic-text's
types through baumhard rather than through glyphon's re-exports.

### §13.3 What is no longer done

Per-glyph `GlyphArea`s and their per-glyph cosmic-text buffers for
frames and connections; full node-buffer reshaping on every edit;
per-frame comparison scans; canvas structure and content signatures
(`canvas_dispatch_with_content` and friends); the
`SceneConnectionCache` / `EdgePathCache` pair as separate
invalidation-by-convention caches (their job moves into projection
state, invalidated by the dependency index); the content fill pass —
a shaped rect behind every node — and the fill element it would have
drawn (D12).

**The background is the clear color** (D12). Every frame's render pass
is cleared to the map's resolved background, the same value on native
and in the browser, and the clear is opaque. Every pass writes a color
for its target the same way (`renderer::target_encoding`): on an sRGB
target — native's, and the browser's on WebGL2 — each authored byte is
decoded to linear light, which the GPU encodes back; on a linear one —
the browser's on WebGPU, which is never offered an sRGB surface — it is
written as it is. The clear, glyphon's text and the glyph-run pass make
that one choice, so the frame holds the authored color and a glyph
colored like the background matches it, on every target. No pass draws
a rect: the console's backdrop is full-block glyphs at the bottom of the
chrome pass, so a frame is its clear and glyphs.

### §13.4 The hush under the color wheel (#434)

While a color wheel is open the map is drawn at a part of its light, not
at all under the wheel, and what is being colored stays lit. That is
**view state in the renderer** (`Renderer::set_hush`,
`renderer/hush.rs`): a factor on each map glyph's alpha as its instance
is built for the frame. It is not a presentation (§10.2) and no glyph
mutator (§12.5): it reaches every glyph of the map, so as either it
would write and later restore every run, where the instances are built
per frame anyway (§13.2). Nothing it does is written to a layer, so it
ends with the wheel and cannot reach a save, an export or a capture
without the modal. The lit runs are the targets' own, named by the view
(`MapView::light`).

---

## §14 Touchpoints outside the core

- **IPC** (`src/application/ipc/`, `format/ipc.md`): nodes are
  addressed by integer `id` everywhere (was the Dewey string);
  `query.document` and `query.undo` reflect the new document and
  history; document events are emitted from journals (what changed,
  with which source), with separate presentation and verb events; a
  new `act.verb`. The protocol version is bumped. Every command change
  ships its `mandalactl` change in the same PR (CLAUDE.md).
- **Console**: `mutation …` becomes `edit list | apply | help |
  inspect`, plus `present start | stop | list` and `verb list | run`.
  Every console command that sets a field builds an `EditRequest`.
- **Keybinds**: `custom_mutation_bindings` becomes `edit_bindings`.
  Keys bound to map verbs are a V2 trigger.
- **Macros**: the map and node-inline tiers are removed (§11.3); App
  and User tiers gain a `verb` step and use `edit` in place of the
  custom-mutation step.
- **maptool**: rebuilt on `Document` — `show`, `grep`, `export`,
  `verify`, `apply`; `convert` is deleted.
- **CLAUDE.md "Dual-target status"**: the `MAX_UNKNOWN_KEYS` entry is
  deleted; the `MAX_MAP_BYTES` entry becomes `MAX_MAP_COST`'s, one
  limit on elements and strings together (B20.1, §7.2); the entries that describe drags,
  previews, the animation pause and the per-frame drain are rewritten
  for transactions and the presentation layer. No carve-out is added.

---

## §15 What is deleted

Grouped; each is removed by the sub-issue that replaces it.

- **Model:** `lib/baumhard/src/mindmap/model/` as it stands
  (`MindMap`, `MindNode`, `MindSection`, `MindEdge`, `NodeStyle`,
  `NodeLayout`, `ColorSchema`, `TextRun` and friends), Dewey-id
  machinery (`id_sort_key`, `fresh_child_id`, `cascade_rename`,
  `next_free_root_segment`), `text_run_ops.rs`, `unknown_keys.rs`,
  `SkippedConstruct(s)`, legacy loader shapes.
- **Custom mutations:** `document/custom/` (`sync.rs` included), the
  flat-apply path (`flat_mutations`, `mutator_reach`, `covers_reach`,
  `TargetScope`, `MutationBehavior`), `apply_position_mutations_to_node`,
  `active_toggles` / `reapply_active_toggles`, the
  `DynamicMutationHandler` signature that writes the model.
- **Undo and writes:** `UndoAction` and `undo.rs`, the undo-envelope
  helpers, `mutate_edge`, fork-on-edit helpers, every direct model
  setter in `document/nodes/`, `document/edges/`, `topology.rs`.
- **Previews:** `apply_drag_delta*`, `apply_*_resize_to_tree`, the
  text editor's direct glyph writes, the `*_preview` slots on
  `MindMapDocument`.
- **Projection and rendering:** `build_mindmap_tree` and the per-role
  full builders as edit-time paths, canvas signatures, `RebuildTier`
  and the `rebuild_*` tiers, `scene_shape_cache`'s scan,
  per-glyph border and connection `GlyphArea`s, the border preset
  table as a special case (presets become content).
- **Behavior:** map and node-inline macro tiers, `Trigger::{OnKey,
  OnLink}` as separate triggers (links are span-level), `RotateWhile`
  (to V2).
- **Tools and docs:** `maptool convert`, `migration_advice.rs`,
  `format/migration.md`, `format/legacy-schema.md`,
  `maps/testament.mind`.
- **Dead fields** (D13).

---

## §16 Testing strategy

All of it runs under `./test.sh`; none of it needs a GPU except the
renderer tests, which follow TEST_CONVENTIONS §T8 (lavapipe, skip with
a note locally, required in CI). No mocks, snapshots or pixel
assertions (TEST_CONVENTIONS). Every passing assertion owes its
negative control (§T13).

| Property | Test |
|---|---|
| The engine is one engine | Walker tests run against both instantiations — the glyph tree and the document |
| Sorted-children invariant | A checker run after every structural command in the engine tests |
| Journals are exact | For generated mutator trees: `apply` then `revert` restores the tree exactly; `revert` then `replay` reproduces the applied tree exactly; structural commands included |
| All-or-nothing apply | A request with one failing mutation leaves the document unchanged |
| One writer | Source-scan gate (§8.4) |
| The format round-trips | Every map in the repository loads and saves byte-identically; every strict-loader error names its JSON path |
| Projection is exact | **Oracle:** after every mutation in the corpus (every `DocMutation` kind and structural command, on the testament map and generated maps), the incremental glyph layers equal a full projection of the resulting document |
| Dependencies are complete | Per dependency kind: change the source, assert the dependent was re-projected; negative control: change an unrelated source, assert it was not |
| TextFlow placement | Geometric assertions: glyph centers on the (offset) outline within tolerance, step lengths per §6.2, fit modes' end conditions, ring offsets |
| Presentations never persist | Edit applied while presentations are active: the history journal holds only the edit; save output equals the save without the presentation |
| Verbs are deterministic | Headless app, virtual clock: step timing and presentation states at stepped instants |
| Verbs are sandboxed | Load rejects any step outside §11.1's set |
| Hostile input degrades, never crashes | Coverage-guided fuzz targets per untrusted surface (D29, V1-B8): no panic, bounded time and memory, refusals name their JSON path, anything loaded validates and round-trips; findings become regression tests |
| Dual target | `./test.sh` type-checks wasm32 as today; the wasm font-lock probe covers the new shaping paths |

Bench entries accompany every new engine primitive (journaled walk,
structural command, sorted merge, placement) and are type-checked by
`cargo check --workspace --benches`. Agents do not run them
(CLAUDE.md §6).

---

## §17 Delivery

### §17.1 The branch

`epic/unified-mutations` is cut from `main`. Every V1 sub-issue's PR
targets it and leaves it green under `./test.sh --lint`. `main` is
frozen for the duration of the epic (D16): nothing lands there, so
the branch never needs to merge `main`. When V1 is complete, the
branch merges into `main` once.

Between the cut-over (phase C) and the behavior sub-issues (phase D),
custom edits, animations and triggers may be absent on the branch.
Tests for absent features are deleted with the code they test and
rewritten with the replacement — never skipped. `main` never sees the
gap.

### §17.2 Sub-issues and order

The V1 epic's sub-issues, with what each is blocked by. The epic
issue, #230, carries the same graph with issue numbers, models and
levels; where they differ, the epic is updated, then this table.

| Id | Sub-issue | Blocked by |
|---|---|---|
| A1 | Generic engine: tree, mutator, walker, predicate, AST | — |
| A2 | Routing keys, sorted children, anchored walks | A1 |
| A3 | Journals and interpolation | A2 |
| A4 | Structural commands | A3 |
| B1 | Document types, typed values, inheritance | A2 (bridges A3/A4, below) |
| B2 | Format: schema, loader, saver | B1 |
| B8 | Fuzzing: untrusted-input boundaries (#278) | B2 |
| B3 | Document mutation vocabulary | A4, B1 |
| B4 | Document writer: apply, history, transactions | B3 |
| B5 | TextFlow: layout and path placement | B1 |
| B6 | Glyph instantiation: `GlyphRun` and `Fill` elements (`Fill` removed by B12, #298: D12) | A3, B5 |
| B7 | Projection: glyph layers, captured dependencies, oracle | B4, B6 |
| C1 | Renderer spike: drawing positioned glyphs | B6 |
| C2 | Renderer: runs and journal-driven buffers (no fills: D12) | C1, B7 |
| C3 | App cut-over: the app runs on the document | B2, B7, C2 |
| C4 | Structure editing: create, delete, reparent, connect, clipboard | C3 |
| C5 | Field editing I: nodes, sections, frames, theme, defaults | C3 |
| C6 | Field editing II: connectors, links, labels | C3 |
| C7 | Transactions: drags, resizes, color picker, previews | C3 |
| C8 | Text editing on spans | C3 (merges after C5, C6) |
| D1 | Edits | C3 |
| D2 | Presentations | C3, D1 |
| D3 | Map verbs, triggers, links | D1, D2 |
| E1 | maptool on the document | C3 |
| E2 | IPC: journal events, queries, protocol version | D3 |
| E3 | Feature-parity audit | C4, C5, C6, C7, C8, D3, E1, E2 |
| E4 | Documentation rewrite | E3 |
| E5 | Switch-over merge into `main` | E4 |

```mermaid
graph LR
  A1 --> A2 --> A3 --> A4
  A2 --> B1
  A4 --> B3
  B1 --> B3 --> B4
  B1 --> B2
  B2 --> B8
  B1 --> B5 --> B6
  A3 --> B6
  B4 --> B7
  B6 --> B7
  B6 --> C1
  C1 --> C2
  B7 --> C2
  B2 --> C3
  B7 --> C3
  C2 --> C3
  C3 --> C4 & C5 & C6 & C7 & C8 & D1 & D2 & E1
  D1 --> D2
  D1 --> D3
  D2 --> D3
  D3 --> E2
  C4 & C5 & C6 & C7 & C8 & D3 & E1 & E2 --> E3
  E3 --> E4 --> E5
```

**Bridging B1 and A3/A4.** B1 runs beside A3 and A4. The trait
items those two add (`same_state`, `SplitPoint`, `split`, `merge`) are
implemented for `DocElement` by whichever of them merges *second*:
B1's specification gives their semantics. C8's console subverbs
(`frame ring <i> edit`, `path edit`) extend verbs C5 and C6 create,
so C8 merges after them.

**Why this order.** The engine comes first because everything is
built on it, and its journal precedes structural commands because a
structural removal is only reversible once a journal can own the
detached subtree. The document is built and tested in baumhard
before the app touches it, so the cut-over (C3) wires finished,
tested parts rather than designing them under pressure. The renderer
spike (C1) runs as soon as the placed-run type exists, because it is
the highest technical risk. C3 deletes every editing path of the old
model along with the model; C4–C8 and D1–D2 then rebuild each family
on the one writer in parallel, in files that do not overlap. The
parity audit (E3) is the backstop that nothing the app could do was
lost by accident, before the docs are rewritten to describe the
result.

### §17.3 Definition of done for V1

- Every item in §15 is gone and every decision in §0 is implemented.
- The four flows of §3 behave as described, demonstrated with a
  recording (`mandala-record`) on the testament map: an edit, a drag,
  a hover presentation, a verb fired by click.
- `./test.sh --lint` is green on native and wasm32, with GPU tests
  required in CI.
- The docs describe what the code does (E4), and nothing in them
  describes a path that does not exist.

---

## §18 Out of V1 (documented in the V2 epic)

Buttons as a node feature; trigger mechanisms beyond node click,
node hover and span links (keys bound to map verbs, map load, timers,
sequences); verb parameters; in-app authoring of edits, presentations
and verbs; node shadow; the shapes the format already names but cannot
draw (hexagon, diamond, parallelogram), with frames following their
outlines; `RotateWhile`; a create-child-node action (today only orphan
creation exists); fold / unfold actions (fold has no production
writer); section merge and reorder; the `Touch` platform context for
triggers; per-glyph function effects in glyph presentations;
screen-space text-size clamps (D23); `GlyphModel` stamps in
presentations (D24). Each is a sub-issue of the V2 epic, #258, ready
to pick up.

---

## §19 Open questions

None. The three questions raised in review were answered as D18
(history limit), D19 (extension) and D20 (keys to map verbs wait for
V2). A question that arises during implementation is asked on its
sub-issue and answered by amending this document (see the header) —
never by a worker choosing an answer.

---

## §20 Rules for every V1 sub-issue

Every V1 sub-issue repeats these rules verbatim. They exist because
the drift this design ends was made of reasonable local choices by
workers who could not see the whole.

1. **Branch and PR.** Branch from `epic/unified-mutations`; open the
   PR against `epic/unified-mutations`. Never against `main` — this
   overrides the "PR against the default branch" step of the
   `implement` skill.
2. **The design is decided.** This document, on
   `epic/unified-mutations`, is authoritative together with the
   issue. The `implement` skill's "clarify the possible paths forward"
   step does not reopen it: the path is specified. If the
   specification is wrong, contradictory or cannot be followed,
   **stop**, comment on the issue with the exact conflict and a
   proposed amendment, and wait for the overseer or the owner. Do not
   choose an alternative, add a fallback, or keep an old path "for
   now".
3. **No compatibility.** Do not keep, wrap, adapt, alias, shim or
   feature-flag code, formats or names the issue replaces. Replaced
   code is deleted in the same PR with its tests; tests are rewritten
   for the new code, never skipped, `#[ignore]`d or weakened.
4. **One engine.** The document changes only through
   `Document::apply` or a `Document` transaction — no setter
   functions, no mutable access to document elements outside
   `lib/baumhard/src/document/`. Nothing reads the glyph layers to
   learn what the document is; nothing syncs from the view to the
   data. No second mutation mechanism — ad-hoc patching, preview
   slots, parallel caches — beside the mutator path.
5. **No unnecessary work.** No full rebuild, scan or signature pass in
   response to an edit; no string parsing outside load; no allocation
   per visited node on a walk; caches are invalidated by journals and
   the dependency index, never by convention. Work removed is stated
   as a structural fact; no performance claims; no benchmark runs
   (CLAUDE.md §6) — `cargo check --workspace --benches` proves bench
   targets build.
6. **Scope.** Do exactly the issue. A defect in code a later V1
   sub-issue deletes is not fixed (note it on the epic if the
   replacement must avoid it). A defect in code that survives is
   fixed in the PR if it is in the issue's area, otherwise reported on
   the epic.
7. **Gate.** `./test.sh --lint` green on native and wasm32, GPU tests
   included where present. The doc gates flag prose that names deleted
   items; fix that prose in the same PR.
8. **Docs move with code.** A format surface the issue defines is
   documented under `format/` in the same PR. A change to this design
   document needs the owner's approval on the issue first, and then
   lands in the same commit as the code that needs it.
9. **American English** (CLAUDE.md §5).
10. **Untrusted input is fuzzed** (D29). A sub-issue that adds or
   changes an untrusted-input surface ships its fuzz target in the
   same PR (`fuzz/`, see V1-B8, #278), with the properties that apply
   and a seed corpus; findings become stable regression tests.
11. **Depth costs nothing extra** (D30). Code that walks the
   document tree, or a glyph tree built from it, never recurses in
   proportion to depth (it iterates with an explicit heap stack) and
   never spends per-node work proportional to depth (inherited state
   is carried down the walk, not re-derived by climbing to the root).
   A sub-issue that adds a tree walk proves it on a 100,000-deep
   chain, natively and under wasm32 debug in TEST_CONVENTIONS §T9's
   node probe. Engine and document walks: V1-A5 (#282).
