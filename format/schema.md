# The `.mandala.json` format

A map is one JSON text with the extension `.mandala.json`. It is
**strict, typed and flat** (design D4, D30, §7): every key is defined
here, a file is either valid or it does not load, and the nodes of the
map are one flat list in which each node names its parent. A node's
own content (its sections, frame, connector and links) is nested
inside it, at most 9 levels of JSON deep; the tree of nodes is not, so
the depth of a map's tree costs nothing in the file and has no bound
of its own. The reference implementation is
`lib/baumhard/src/document/format/` (`load`, `load_from_bytes`,
`save`, `save_to`, `check_savable`); the fixture corpus in
`lib/baumhard/src/document/format/fixtures/` is a set of maps that save
back byte for byte.

The app reads and writes this format, and no other, since V1-C3
(#244).

## Principles

- **One document, one text.** A given map saves to exactly one text,
  byte for byte, and a loader accepts a text if and only if it spells a
  valid map. A map can be spelled in more than one way only at the JSON
  level — whitespace, string escapes, number forms (`24`, `24.0`,
  `2.4e1`) and the order of keys within an object — never in the
  format's own values, except where a value below lists more than one
  spelling.
- **The order of the node list is part of the document.** It is never
  a choice of whoever wrote the file ([The node list](#the-node-list)).
- **Nothing is derived.** No depth, no child list, no fitted size, no
  resolved value, no index.
- **Depth costs nothing.** Neither the format nor the loader bounds the
  depth of the tree, the JSON nesting of a file does not grow with it,
  and every walk over a map is iterative and linear in its size.

## The text

| Rule | Detail |
|---|---|
| Encoding | UTF-8. Bytes that are not UTF-8 are a `Syntax` error naming the byte offset. |
| Byte-order mark | **Refused** (`ByteOrderMark`). Save as UTF-8 without a BOM: RFC 8259 §8.1 forbids a writer to add one, and accepting it would be a second spelling of the start of the file. |
| Line endings | Any JSON whitespace is accepted, CR LF included. The saver writes LF only. |
| Size | The length of the text is checked against `MAX_MAP_BYTES` before anything else, and what the map needs against `MAX_MAP_COST` as its elements are built: limits of the browser alone ([Limits](#limits)). |
| One value | The text is one JSON object. Anything after it but whitespace is a `Syntax` error. |
| Duplicate keys | Refused in every object, name-keyed ones included. |
| Key order | **Never significant to the loader.** A file run through `jq -S` loads as the same map. The saver writes the order the tables below list. |
| Strings | Any JSON escape is accepted. A lone surrogate escape is a `Syntax` error. |
| Numbers | Any JSON number form is accepted where a number is expected, and must be finite once read as the field's type. An integer field (`format`, `id`, `parent`, `channel`, `to`, `radius`, a numeric weight) refuses a number written with a fraction or an exponent. |
| Comments | None: JSON has none, and JSONC and JSON5 are not accepted. |

## How a file is read

A load is three linear passes over the text, none of them recursing on
the depth of the tree:

1. **Gates.** The size, then the byte-order mark, then UTF-8.
2. **Index.** One parse reads where each top-level value and each node
   of `nodes` is in the text, building nothing. A JSON syntax error
   anywhere is reported here, before anything is read for meaning, so
   a truncated file says it is truncated. Then `format` is checked,
   wherever it sits in the object, and only then is a top-level key the
   format does not define refused: a file of a newer format may have
   keys this build does not know, and `format` is the one useful thing
   to say about it.
3. **Build.** The top-level values are read in the order of the table
   below, then each node is read on its own from its place in the text
   and appended to the tree, so only one node is being read at a time.
   A node's rows (its sections and links, a frame's rings, the spans of
   a section, a ring, a path, a cap or a label) are read
   one item at a time as each is appended, however many a node holds.
   Links are resolved last, because a link may name a node that comes
   later in the list.

What holds for every value:

- **Unknown keys are an error.** Every object below denies keys it does
  not list. Nothing is preserved and nothing is skipped.
- **A value of the wrong type is an error.** `null` is not a way to
  write an absent key: leave the key out. An object cannot be written
  as an array of its values, and a name cannot be written as an object.
- **Only the spellings listed here are accepted.** There are no
  shorthands (`#fff`, a bare `"rectangle"`, `"24pt"`). Where this page
  lists more than one spelling of a value (a weight as `"bold"` or
  `700`, a start point by name or by side and fraction, a color with or
  without alpha digits), they read to the same value and the saver
  writes the canonical one.
- **A reference that names nothing is an error:** a `parent`, a link's
  `to`, a verb, a palette, a theme variable or variant. A font is not one: a name
  no compiled face bears is an installed family, which the machine
  opening the map may lack ([Fonts](#fonts)).
- **Names become indices when the file is read and never again.** A
  `var(accent)` is a variable of the theme, resolved by name. The
  document holds indices; the file never does, because an index is
  assigned by sorted name and would name another entry once a name was
  added. Variables, variants and palettes get their index from the
  ascending byte order of their names, whatever order the file gives
  them in.
- **The first error ends the load,** and nothing else is returned (no
  partial document). Every error names the JSON path of the value
  (`nodes[3].frame.rings[0].spans[2].color`), the node it is in, and
  its line; see [Errors](#errors).
- **Every number is checked** against the bounds in
  [Bounds](#bounds) as it is read. A number outside its bound is an
  error, never clamped, saturated or aliased.
- **A row is listed in the order the map keeps it, or refused.**
  Sibling nodes, top-level nodes, a node's `sections` and a frame's
  `rings` appear in ascending `channel`, and equal channels appear in
  the order written. One whose `channel` is below the one listed before
  it is refused (`SiblingsOutOfOrder`), never sorted: a sorted file
  would be a second spelling of the same map, and the saver would
  rewrite it on the next save. `links` and `spans` have no channel; their
  order is the order written.

## The node list

`nodes` holds every node of the map exactly once, **flat, in
depth-first pre-order**:

- a node with no `parent` key is a **top-level node**, and a map has
  any number of them, none included;
- a node with `"parent": p` hangs from the node whose `id` is `p`;
- there is no `children` key, no depth key and no other key that says
  where a node is;
- a node comes right after its parent if it is the parent's first
  child, else right after the last node of its previous sibling's
  subtree; a top-level node follows the last node of the previous one's.

So every subtree is one contiguous block of the list — cutting the
block and pasting it elsewhere, then changing its first node's
`parent`, moves it — and a node's `parent` is always on the **chain**
of the node listed before it: that node, or one of its ancestors. The
loader checks exactly that, at the node's `parent`:

| Refusal | When |
|---|---|
| `ParentIsSelf` | the node names itself |
| `ParentNotEarlier` | no node before this one has that id: one that never appears, or appears later. A parent comes before its children. |
| `ParentNotOnChain` | the parent comes earlier, but its subtree has already ended. The message names where the parent is and lists the ids a node here could name — the node before it, then its ancestors, nearest first, at most 8 — or none, for a new top-level node. |

Because a parent must already be on the chain when its child is read,
no cycle, orphan or second parent can be written.

**Identity.** `id` is required on every node, an integer in
`1..=4294967294`, unique in the map, and the node's identity for the
life of the map: the saver writes it as the document holds it and
never renumbers. Moving a node changes only its `parent`. Ids say
nothing about structure, and the list is ordered by structure, not by
id. Two nodes with one `id` are refused (`DuplicateId`) at the second,
naming where the first is; the usual cause is a git merge of two
branches that each added a node.

| Who names a node by `id` | Checked at load |
|---|---|
| a node's `parent` | on the chain, as above |
| a link's `to` | names a node anywhere in the list but the link's own; a later node is fine |
| a verb target (`{ "nodes": [ids] }`) | not at load: a missing node is skipped with a warning when it runs (D27); the id must be one a node can carry, `1` to `4294967294` |
| IPC, the console, `mandalactl` | through the document's ident index |

The counter that gives a new node its id is not saved; a loaded map
starts it one above the highest node id in the list **and** above every
node id a verb's `{ "nodes": [ids] }` target names, so a node deleted
while a verb still names it never has its id given to a new node after a
reload. (A presentation names no node: it plays on the nodes it is
started on. A node's `parent` and a link's `to` always name a node in
the list.)

## How a file is written

- **Deterministic.** Keys are written in the order the tables below
  list them, `id` and then `parent` first on every node. Name-keyed
  objects (theme variants and variables, palettes) are written in
  ascending byte order of the name. Nodes are written in the tree's
  pre-order, siblings in the order the map keeps them, which is exactly
  the order [the node list](#the-node-list) requires. Numbers are
  written in serde_json's shortest round-trip form of the stored `f32`
  (`24.0`, `0.06`, `1e-7`), integers as integers. An unchanged map saves
  byte-identically.
- **The layout.** The top-level values other than `nodes` are written
  with two-space indentation. Then `"nodes": [` and each node as a
  block: `    {` alone on a line; then one line per key the node has, in
  the order of [the node table](#node), each six spaces and
  `"key": value`, with a `,` ending every key's line but the node's last;
  then `    }`, with a `,` after every node but the last. A key's value
  is in compact form, with `", "` between members and elements, `": "`
  after each key and no space inside a bracket or brace. Then `  ]` and
  `}`. A map with no nodes leaves `nodes` out. LF line endings, exactly
  one trailing newline, no byte-order mark. A key's value never spans
  two lines, so a changed key is one changed line in a diff, a moved
  subtree is a moved block of lines, `grep '"id": 7,'` finds a node and
  `grep '"parent": 7,'` its children.
- **Escapes.** Strings are escaped as serde_json escapes them (`"`, `\`,
  and the characters below U+0020), and on top of that these are
  written as `\uXXXX`, in lowercase hex:
  - U+2028 and U+2029, where some editors and diff viewers break a line;
  - the bidi controls U+202A–U+202E and U+2066–U+2069, which can make a
    line display in an order other than its bytes;
  - DEL (U+007F) and the C1 controls U+0080–U+009F, U+0085 among them,
    which a terminal can act on: U+009B is CSI, so a raw one in a shared
    map could drive the terminal it is printed or diffed in.

  So no control character is ever written raw. All other text is written
  as raw UTF-8, and the loader reads either spelling of a character as
  the same text.
- **Streaming.** `save_to` writes the header, then each node's block as
  its walk reaches it, to any `io::Write`, so a large map is never held
  as one text; `save` is `save_to` into a string. A failing writer is a
  `SaveError` with the kind `Io`, at the node being written.
- **Omitted:** every optional key that is unset (inheriting); `channel`
  `0`, `folded` `false`, `hidden` `false`, `opacity` `1.0`; a section's
  `offset` `[0, 0]`; a path's `anchors` `["auto", "auto"]`, `visible`
  `true` and `far` `false`; empty arrays; a child node's connector with every field
  inherited and nothing under it; and `defaults`, and any
  object inside it, that sets nothing.
- **Never written:** anything derived: fitted sizes, depth, child lists,
  resolved colors.
- **Nothing is dropped, and nothing is written that does not load.** A
  document that holds a value the file cannot spell is not saved: `save`
  returns a `SaveError` naming the path the value would have had and
  the node it is in, in the notation of [Errors](#errors), and writes
  nothing. `check_savable` gives the same answer without writing, for
  the mutations and the editor to call when they apply an edit. What it
  refuses:
  - a size in the wrong unit for where it sits (points on a frame or a
    ring, a fraction elsewhere), and a span `size` inside a ring;
  - the fallback face as an explicit `font`;
  - a reference to a theme variable or variant, a palette or a verb the document does
    not define (so a `var()` with nothing behind it is never written);
  - two theme variants, two theme variables or two palettes of one name,
    and two edits, presentations or verbs of one `id`;
  - a theme with variables or an active index but no variants, an active
    index that is not a variant, and a variant with a different number
    of values than the theme has variables;
  - a link that leads to something that is not a node, or to its own
    node;
  - everything the loader would refuse in the file it would write: a
    number outside its [bound](#bounds), a `channel` past `MAX_CHANNEL`,
    and so on. The saver hands what it would write, node by node, to the
    loader's own builder, so the two cannot disagree about what loads.
- **The empty theme has one spelling: no `theme` key.** A document with
  no variables and no variants saves without one, and a file without one
  loads as that theme. A `theme` that is present has at least one
  variant.

## Objects

Each table lists the object's keys in the order the saver writes them.
*Required* keys must be present. An optional key that is absent is
unset, and inherits from the owners, the map's `defaults` and the
built-in value, unless the table gives a default of its own.

### Top level

| Key | Type | Required | Default | Meaning |
|---|---|---|---|---|
| `format` | integer | yes | | The format number: `1`. Read and checked before anything else in the file, wherever it sits; a newer one is refused as written by a newer version. |
| `name` | string | yes | | The map's name. |
| `theme` | [theme](#theme) | no | the empty theme | The theme. Absent is the empty theme (no variables, no variants), which has no other spelling. A theme that is present has at least one variant. |
| `background` | [background](#background) | no | `"#000000"` | The one color drawn behind the whole canvas. Every other color a map draws comes from a glyph. The default, black, is written by leaving the key out. |
| `palettes` | object: name to array of [palette groups](#palette-group) | no | none | The palettes. |
| `defaults` | [defaults](#defaults) | no | nothing set | Per-field defaults, consulted after the element and its owners and before the built-in value. |
| `edits` | array of [edits](./edits.md#edit) | no | `[]` | The edits the map defines: named, saved, undoable changes (`format/edits.md`). |
| `presentations` | array of [presentations](./presentations.md#presentation) | no | `[]` | The presentations the map defines: performances that are never saved into the map's content (`format/presentations.md`). |
| `verbs` | array of [verbs](./verbs.md#verb) | no | `[]` | The verbs the map defines: its interface, which its triggers and links, the console, IPC and macros invoke (`format/verbs.md`). |
| `nodes` | array of [nodes](#node) | no | `[]` | Every node of the map, flat, in depth-first pre-order ([The node list](#the-node-list)). |

### Theme

The theme stores every variant and the *name* of the active one (D21);
the live values are the active variant's, never a second copy.

| Key | Type | Required | Default | Meaning |
|---|---|---|---|---|
| `active` | string | yes | | The name of the active variant. It must be one of `variants`; a theme with no variants has nothing to name, so it is an error. |
| `variants` | object: variant name to object: variable name to [literal color](#colors) | yes | | The variants. Every variant defines exactly the same variable names; an error names the variant and the variable that differs. A variable's value is `#rrggbb` or `#rrggbbaa`: not `var(...)`, not `palette(...)`. |

A variable's index is its position in ascending byte order of its name,
the same in every variant. A variant's index is likewise its position in
ascending byte order of its name. Neither depends on the order of the
keys in the file.

### Background

The map's one background (V1-B12): the color the whole canvas is
cleared to, behind everything the map draws. A map draws every other
color with glyphs — text, frames, rings, connectors, links, labels
and ornaments — and nothing draws a shaped fill behind a
node, a section or anything else.

| Spelling | Meaning |
|---|---|
| `"#rrggbb"` | A literal color. It is **opaque**: alpha digits are refused (`TranslucentBackground`), since nothing is drawn behind the canvas for an alpha to blend with, and a map would store an alpha it never shows. |
| `"var(name)"` | The theme variable `name`, in the active variant, so a variant switch changes the background. The name must be a variable of the theme. A variable's alpha is **not applied**: the variable may color glyphs too, where its alpha means something, and the background is drawn opaque. |

A `palette(...)` is not a spelling: a palette colors a node by its
depth, and the background belongs to no node.

### Palette group

A palette is an array of groups, one per depth below the node bound to
it (the nearest ancestor-or-self with `palette` set); a depth past the
last group takes the last. A palette's index is its position in
ascending byte order of its name. A group colors text: it has no fill,
because nothing in a map is filled (see [background](#background)).

| Key | Type | Required | Default | Meaning |
|---|---|---|---|---|
| `frame` | [color](#colors) | yes | | A node's frame text. |
| `text` | [color](#colors) | yes | | Section text. |
| `title` | [color](#colors) | no | the group's `text` | The text of a node's first section (its lowest channel). With no `title`, the first section takes `text`. |

A palette's colors are `#rrggbb`, `#rrggbbaa` or `var(name)`. A
`palette(...)` inside `palettes` is an error: a palette cannot refer to a
palette.

### Definitions

The entries of `edits`, `presentations` and `verbs` each have an `id`
and a `name`, and a page of their own — [`edits.md`](./edits.md),
[`presentations.md`](./presentations.md), [`verbs.md`](./verbs.md).
Ids are unique within each list; the same string in two different lists
is two things. A verb is named by its `id` from a node's `on`, from a
span's `link` and from another verb's `verb` step; a presentation and
an edit by theirs from a verb's steps.

### Defaults

The map's defaults. Each key is an object with the keys of the element
it is the default for, all optional; an absent key sets nothing. Editing
one field of an element never copies a default into it.

| Key | Type | Required | Default | Meaning |
|---|---|---|---|---|
| `node` | [node defaults](#node-defaults) | no | nothing set | Node defaults. |
| `section` | [text style](#text-style) | no | nothing set | Section text defaults (points). |
| `frame` | [frame defaults](#frame-defaults) | no | nothing set | Frame defaults. |
| `ring` | [ring defaults](#ring-defaults) | no | nothing set | Ring defaults. |
| `connector` | [path defaults](#path-defaults) | no | nothing set | Connector defaults. |
| `link` | [path defaults](#path-defaults) | no | nothing set | Line-link defaults. |
| `label` | [label defaults](#label-defaults) | no | nothing set | Label defaults. |
| `span` | [text style](#text-style) | no | nothing set | Span defaults (points). |
| `far_beyond` | number | no | `50000` | How far apart a connector's or link's two ends may be, in canvas units and straight from end to end, before it draws as a short trail at each end, toward the other, instead of along its path ([Far lines](#far-lines)). A default of the whole map: no path sets its own. |

### Node defaults

`defaults.node`.

| Key | Type | Required | Default | Meaning |
|---|---|---|---|---|
| `shape` | [shape](#shape) | no | unset | The outline. |
| `font` | string | no | unset | See [text style](#text-style). |
| `size` | number | no | unset | Points. |
| `color` | [color](#colors) | no | unset | The text color. |
| `weight` | [weight](#weight) | no | unset | The weight. |
| `italic` | boolean | no | unset | Whether the text is italic. |

### Text style

The five text-style keys, on everything that has text.
`defaults.section` and `defaults.span` are objects of just these.

| Key | Type | Required | Default | Meaning |
|---|---|---|---|---|
| `font` | string | no | unset | A font family name: a compiled one, or an installed one, present on this machine or not (see [Fonts](#fonts)). |
| `size` | number | no | unset | Points, `0.5` to `4096`; or, inside a frame, a [fraction](#size-units). |
| `color` | [color](#colors) | no | unset | The text color. |
| `weight` | [weight](#weight) | no | unset | The weight. |
| `italic` | boolean | no | unset | Whether the text is italic. |

### Frame defaults

`defaults.frame`: the keys of a [frame](#frame) except `rings`. The
text-style `size` is a [fraction](#size-units).

| Key | Type | Required | Default | Meaning |
|---|---|---|---|---|
| `visible` | boolean | no | unset | Whether a frame is drawn. |
| `start` | [start point](#start-point) | no | unset | Where a `repeat` ring of ornaments starts; every other ring, one of [letters](#rings-of-letters) included, ignores it. |
| `direction` | `"clockwise"` or `"counterclockwise"` | no | unset | Which way a `repeat` ring of ornaments goes around. Its marks run that way all round, so clockwise they run right to left along the bottom. Every other ring, one of [letters](#rings-of-letters) included, is [two lines](#readable-path-text) and ignores it. |
| `fit` | [fit](#fit) | no | unset | |
| `gap` | number `0` to `1e9` | no | unset | |
| `inset` | number `0` to `1e9` | no | unset | |
| `span` | [span](#span-of-a-line) | no | unset | |
| `sides` | [sides](#sides) | no | unset | |
| `spacing` | number `0` to `1e9` | no | unset | |
| `font` | string | no | unset | |
| `size` | number, `(0, 1]` | no | unset | A fraction of the node's shorter side. |
| `color` | [color](#colors) | no | unset | |
| `weight` | [weight](#weight) | no | unset | |
| `italic` | boolean | no | unset | |

### Ring defaults

`defaults.ring`. The text-style `size` is a [fraction](#size-units).
A ring's `fit`, `span`, `sides` and `spacing` are each the first set
of: the ring's, its frame's, `defaults.ring`'s, `defaults.frame`'s.

| Key | Type | Required | Default | Meaning |
|---|---|---|---|---|
| `fit` | [fit](#fit) | no | unset | |
| `span` | [span](#span-of-a-line) | no | unset | |
| `sides` | [sides](#sides) | no | unset | |
| `spacing` | number `0` to `1e9` | no | unset | |
| `font` | string | no | unset | |
| `size` | number, `(0, 1]` | no | unset | A fraction of the node's shorter side. |
| `color` | [color](#colors) | no | unset | |
| `weight` | [weight](#weight) | no | unset | |
| `italic` | boolean | no | unset | |

### Path defaults

`defaults.connector` and `defaults.link`.

| Key | Type | Required | Default | Meaning |
|---|---|---|---|---|
| `fit` | [fit](#fit) | no | unset | |
| `spacing` | number `0` to `1e9` | no | unset | Extra space between glyphs. |
| `size` | number | no | unset | Points. |
| `color` | [color](#colors) | no | unset | |
| `content` | string | no | unset | The text drawn when the path has no spans. |

### Label defaults

`defaults.label`.

| Key | Type | Required | Default | Meaning |
|---|---|---|---|---|
| `t` | number, `0` to `1` | no | unset | |
| `offset` | number | no | unset | |
| `font` | string | no | unset | |
| `size` | number | no | unset | Points. |
| `color` | [color](#colors) | no | unset | |
| `weight` | [weight](#weight) | no | unset | |
| `italic` | boolean | no | unset | |

### Node

| Key | Type | Required | Default | Meaning |
|---|---|---|---|---|
| `id` | integer, `1` to `4294967294` | yes | | The node's identity ([The node list](#the-node-list)): unique in the map, stable across saves. `0` is reserved. Ids do not encode structure; moving a node never renames anything. |
| `parent` | integer, `1` to `4294967294` | no | absent: a top-level node | The `id` of the node it hangs from, which is on the chain of the node listed before it. |
| `channel` | integer `0..=4294967295` | no | `0` | The node's place among its sibling nodes: siblings are listed in ascending channel. |
| `position` | `[x, y]` | yes | | The top-left corner, canvas units. |
| `min_size` | `[w, h]` | no | none | The size the user set, a *minimum*: the node grows to fit its content (D5). |
| `shape` | [shape](#shape) | no | unset | The outline its frame runs around. |
| `palette` | string | no | none | The name of the palette that colors the node and its descendants by depth. |
| `zoom` | [zoom](#zoom) | no | none | The zoom range the node renders in. |
| `folded` | boolean | no | `false` | Whether its descendants are collapsed. |
| `hidden` | boolean | no | `false` | Whether the node, its subtree, its connector and the links touching them are left out of the picture: its siblings' lines go as if it were deleted. To keep its place, use `opacity` `0` instead. |
| `opacity` | number, `0` to `1` | no | `1.0` | Multiplies the alpha of everything the node and its subtree draw. At `0` the node is unseen and keeps its place: no sibling's line turns to another side as it is shown ([lines that fade](./projection.md)). |
| `on` | [triggers](#triggers) | no | none | The verbs its click and hover run. |
| `font` | string | no | unset | See [text style](#text-style). |
| `size` | number | no | unset | Points. |
| `color` | [color](#colors) | no | unset | |
| `weight` | [weight](#weight) | no | unset | |
| `italic` | boolean | no | unset | |
| `sections` | array of [sections](#section) | no | `[]` | In ascending `channel`. |
| `frame` | [frame](#frame) | no | none | The node's outline text. A node with no `frame` draws none; a `frame` of `{}` draws one with every field unset. |
| `connector` | [connector](#connector) | no | see meaning | The line to the node's parent. **Forbidden on a top-level node.** On a child node it is optional: absent means a connector with every field unset and nothing under it, and the saver omits it in exactly that case. |
| `links` | array of [links](#link) | no | `[]` | |

A node's child nodes are not inside it: they follow it in the list.

### Triggers

`on`.

| Key | Type | Required | Default | Meaning |
|---|---|---|---|---|
| `click` | string | no | none | The id of a verb in `verbs`. |
| `hover` | string | no | none | The id of a verb in `verbs`. |

### Zoom

`zoom`, on a node, connector or link. Either bound may be open.

| Key | Type | Required | Default | Meaning |
|---|---|---|---|---|
| `min` | number `> 0` | no | open | The lowest camera zoom it renders at. A camera zoom is always above 0, so a bound at or below it would never be reached. |
| `max` | number `> 0` | no | open | The highest camera zoom it renders at. Not below `min`. |

### Section

A box of spans inside a node. A box breaks lines at `\n` only (D26).

| Key | Type | Required | Default | Meaning |
|---|---|---|---|---|
| `channel` | integer `0..=4294967295` | no | `0` | The place among the node's sections. |
| `offset` | `[x, y]` | no | `[0, 0]` | The top-left corner, relative to the node's. |
| `min_size` | `[w, h]` | no | none | The size the user set, a minimum. |
| `align` | `"left"`, `"center"` or `"right"` | no | unset | How the lines align in the box. |
| `font` | string | no | unset | See [text style](#text-style). |
| `size` | number | no | unset | Points. |
| `color` | [color](#colors) | no | unset | |
| `weight` | [weight](#weight) | no | unset | |
| `italic` | boolean | no | unset | |
| `spans` | array of [spans](#span) | no | `[]` | |

### Span

Text with one style.

| Key | Type | Required | Default | Meaning |
|---|---|---|---|---|
| `text` | string | yes | | The text. |
| `font` | string | no | unset | See [text style](#text-style). |
| `size` | number | no | unset | Points. **Not allowed on a span inside a ring** (the ring sizes its text). |
| `color` | [color](#colors) | no | unset | |
| `weight` | [weight](#weight) | no | unset | |
| `italic` | boolean | no | unset | |
| `link` | [link target](#link-target) | no | none | Where it leads when clicked. |

### Link target

Exactly one of the two keys.

| Key | Type | Required | Default | Meaning |
|---|---|---|---|---|
| `url` | string | one of the two | | An address to open: its scheme — what it writes before its first `:`, in any case — is `http`, `https` or `mailto`. Any other is refused at its path (`LinkScheme`), as is a `mailto` naming a header other than `to`, `cc`, `bcc`, `subject`, `body` and `in-reply-to` in its query or its address part, under either of two readings (`LinkMailHeader`), or holding a control character raw, or decoded anywhere but a line break or a tab inside its `body` (`LinkMailControl`) — some values that only look like headers are refused too, listed in [`verbs.md`](./verbs.md#links) — and an edit or a presentation that writes either is refused too ([`verbs.md`](./verbs.md#links)). |
| `verb` | string | one of the two | | The id of a verb in `verbs`. |

### Frame

A node's outline text, in rings. Inside a frame, `size` is a
[fraction](#size-units) of the node's shorter side, never points. Every
key is unset when absent; the built-in values that then apply are
`visible` `true` (D25: shown unless it says otherwise), `start`
`"top-left"`, `direction` `"clockwise"`, `fit` `"fit"`, `gap` `0`,
`inset` `0`, `span` `"whole"`, `sides` `false` and `spacing` `0`.

| Key | Type | Required | Default | Meaning |
|---|---|---|---|---|
| `visible` | boolean | no | unset | Whether the frame is drawn. |
| `start` | [start point](#start-point) | no | unset | Where a `repeat` ring of ornaments starts on the outline; every other ring, one of [letters](#rings-of-letters) included, is [two lines](#readable-path-text) and ignores it. |
| `direction` | `"clockwise"` or `"counterclockwise"` | no | unset | Which way a `repeat` ring of ornaments goes around. Its marks run that way all round, so clockwise they run right to left along the bottom. Every other ring, one of [letters](#rings-of-letters) included, is [two lines](#readable-path-text) and ignores it. |
| `fit` | [fit](#fit) | no | unset | What the rings do when text and outline differ in length. |
| `gap` | number `0` to `1e9` | no | unset | The space between rings, canvas units. |
| `inset` | number `0` to `1e9` | no | unset | The first ring's distance from the outline, canvas units. |
| `span` | [span](#span-of-a-line) | no | unset | How much of its half each of a ring's two lines covers. |
| `sides` | [sides](#sides) | no | unset | An ornament in the breaks between a ring's two lines. |
| `spacing` | number `0` to `1e9` | no | unset | On a `repeat` ring, the space added between every two of its glyph steps, ink to ink, canvas units: a copy of `"✦ "`, two steps, is parted from the next by twice it. In a ring of [letters](#rings-of-letters), what is added to the font's own gap between letters. |
| `font` | string | no | unset | |
| `size` | number, `(0, 1]` | no | unset | A fraction of the node's shorter side. |
| `color` | [color](#colors) | no | unset | |
| `weight` | [weight](#weight) | no | unset | |
| `italic` | boolean | no | unset | |
| `rings` | array of [rings](#ring) | no | `[]` | One stanza per ring, innermost first, ordered by `channel`. |

### Ring

| Key | Type | Required | Default | Meaning |
|---|---|---|---|---|
| `channel` | integer `0..=4294967295` | no | `0` | The place among the frame's rings. |
| `fit` | [fit](#fit) | no | the frame's | Overrides the frame's fit. |
| `span` | [span](#span-of-a-line) | no | the frame's | Overrides the frame's span. |
| `sides` | [sides](#sides) | no | the frame's | Overrides the frame's sides. |
| `spacing` | number `0` to `1e9` | no | the frame's | Overrides the frame's spacing. |
| `font` | string | no | unset | |
| `size` | number, `(0, 1]` | no | unset | The ring's size: a fraction of the node's shorter side, the one `size` a ring has. |
| `color` | [color](#colors) | no | unset | |
| `weight` | [weight](#weight) | no | unset | |
| `italic` | boolean | no | unset | |
| `spans` | array of [spans](#span) | no | `[]` | |
| `vertical` | string | no | unset | On a `repeat` ring, the text laid where the outline runs steep: its [directional](#directional-ring) glyph, in the ring's text style. Unset, the spans are laid there too. A ring in another mode ignores it. |
| `corners` | array of 4 strings | no | unset | On a `repeat` ring, the texts laid where the outline turns as a box does, clockwise from the top left: top left, top right, bottom right, bottom left ([directional ring](#directional-ring)). A ring in another mode ignores it. |

### Connector

The line to a node's parent, and the shape of a link's path keys. A
connector too long to follow, or with `far: true`, is drawn at its two
ends alone ([far lines](#far-lines)).

| Key | Type | Required | Default | Meaning |
|---|---|---|---|---|
| `fit` | [fit](#fit) | no | unset | |
| `spacing` | number `0` to `1e9` | no | unset | Extra space between glyphs. |
| `size` | number | no | unset | Points. |
| `color` | [color](#colors) | no | unset | |
| `content` | string | no | unset | The text drawn when the path has no spans. |
| `anchors` | `[from, to]`, each `"auto"`, `"top"`, `"right"`, `"bottom"` or `"left"` | no | `["auto", "auto"]` | Where it attaches at its start and at its end. |
| `control_points` | array of `[x, y]` | no | `[]` | [Points the path passes through](#control-points): at most 8, and none on a straight path. |
| `straight` | boolean | no | `false` | One straight segment from its start's side midpoint to its end's. At a shared side it leaves in its own direction, the other paths [fan round it](./projection.md#where), and its first glyphs are held out as any path's are. Two straight paths that leave one side in exactly one direction cannot be told apart, and overlap (put to the owner on #326). A straight path takes no `control_points`: a file that gives it some is refused at the first. |
| `far` | boolean | no | `false` | Always draws as a [far line](#far-lines), however near its two ends are. |
| `crossings` | whole number, `0` to `12` | no | `0` | How often it and the lines beside it, between the same two sides of the same two nodes, cross each other: `0` side by side, `1` an infinity sign, `3` a chain, more a cord. The highest number among them is what they all do; fewer are drawn where they are too short for it ([lines that cross](./projection.md)). |
| `visible` | boolean | no | `true` | Whether it is drawn. |
| `zoom` | [zoom](#zoom) | no | none | |
| `spans` | array of [spans](#span) | no | `[]` | The line's content (`"─"`, `"·"`, a line of poetry). |
| `cap_start` | [cap](#cap) | no | none | The glyphs at its start. |
| `cap_end` | [cap](#cap) | no | none | The glyphs at its end. |
| `label` | [label](#label) | no | none | Text placed along it. |

### Link

A cross-link from a node to another node, drawn as a line. `to` must
name another existing node: a link to the node that holds it is an
error. It may name a node that comes later in the file. Every other key
is a path key, as for a [connector](#connector).

| Key | Type | Required | Default | Meaning |
|---|---|---|---|---|
| `to` | integer | yes | | The `id` of the node it leads to. |
| `fit` | [fit](#fit) | no | unset |  |
| `spacing` | number `0` to `1e9` | no | unset | |
| `size` | number | no | unset | Points. |
| `color` | [color](#colors) | no | unset | |
| `content` | string | no | unset | |
| `anchors` | `[from, to]` | no | `["auto", "auto"]` | |
| `control_points` | array of `[x, y]` | no | `[]` | At most 8, and none when straight. |
| `straight` | boolean | no | `false` | |
| `far` | boolean | no | `false` | |
| `crossings` | whole number, `0` to `12` | no | `0` | |
| `visible` | boolean | no | `true` | |
| `zoom` | [zoom](#zoom) | no | none | |
| `spans` | array of [spans](#span) | no | `[]` | |
| `cap_start` | [cap](#cap) | no | none | |
| `cap_end` | [cap](#cap) | no | none | |
| `label` | [label](#label) | no | none | |

#### Far lines

A connector or a link that is far is drawn at its two ends alone,
instead of along its path. It is far:

- when it says so with `far: true`, or
- when its two ends, as laid out, lie further apart than
  [`defaults.far_beyond`](#defaults), measured straight from the one
  to the other, or
- when its text needs more than 16,384 glyphs to fill the path
  (`MAX_LINE_GLYPHS`).

Only the drawing differs. In the file, in edits and to a reader of the
map it stays the line it is, and it is drawn along its path again as
soon as none of the three holds. What it draws at each of its nodes:

- **A trail**: the line's own text, a few beats of it (7 at least),
  leaving the node where the line would and as clear of it, then leaning
  straight toward the other node. With `auto`
  [anchors](#anchors) it starts wherever on the outline faces that node;
  an anchor set keeps it on its side. Beat by beat away from its node it
  grows smaller, down to a little over half its size, and dimmer, in any
  script. Letters are read as the line's [are there](#readable-path-text),
  drawn whole: a trail read away from its node holds the start of the
  text, one read toward its node the end of it, so the word next to the
  node is a whole one. A text of marks alone starts at the source and ends
  at the target.
- **Words** at the trail's end: the first words of the node the line
  leads to, upright and on one line, whole words of 24 characters at
  most, with ` …` where there is more. A first word longer than that is
  cut inside, at its 24th character (`https://example.com/a/ve …`). They
  follow that node's text, in its font, dimmed, in the line's color and
  about its size. A node with no text has none, and the trail stands
  alone.
- **The line's label**, beside the middle of the trail, or off it by
  its `offset`.

Far lines hold no place among the lines on a node's side: those drawn
along their paths lie as if no far line were there, and where one of
them grows far, its neighbors take the room it leaves and may straighten
a little. (One that is far for its glyphs alone keeps its place.) A
trail moves along its node's outline or turns a little aside where it,
its words or its label would meet another trail or a line drawn at the
same node, and where its words or its label would meet another node, or
those of a far line there.

Where the two nodes are too near for all of it, the two trails grow
shorter first, evenly, to five beats; then the label is left out at the
target, and then the words at both, and the trails take back the room.
Two nodes so near that no beat of each fits share one, in the middle
between them. Air stays between the two trails, and neither turns so far
aside that it would reach past its half.

All of it goes behind a node in its way, as a line does. The line's caps and
its control points are not drawn.

### Cap

The glyphs at a path's start or end: text-style keys and spans.

| Key | Type | Required | Default | Meaning |
|---|---|---|---|---|
| `font` | string | no | unset | |
| `size` | number | no | unset | Points. |
| `color` | [color](#colors) | no | unset | |
| `weight` | [weight](#weight) | no | unset | |
| `italic` | boolean | no | unset | |
| `spans` | array of [spans](#span) | no | `[]` | |

### Label

Text along a path.

| Key | Type | Required | Default | Meaning |
|---|---|---|---|---|
| `t` | number, `0` to `1` | no | unset | The position along the path. Unset, its middle; among lines that run between the same two sides of two nodes, a place near it where their labels stand clear of each other and, where the lines cross, in an eye between two crossings; on a line of words, moved from there to between two words ([labels](./projection.md#labels-on-words)). |
| `offset` | number | no | unset | The distance from the path along its normal. |
| `font` | string | no | unset | |
| `size` | number | no | unset | Points. |
| `color` | [color](#colors) | no | unset | |
| `weight` | [weight](#weight) | no | unset | |
| `italic` | boolean | no | unset | |
| `spans` | array of [spans](#span) | no | `[]` | |

## Values

### Colors

| Spelling | Meaning |
|---|---|
| `"#rrggbb"`, `"#rrggbbaa"` | A literal color. Hex digits are lowercase, and an opaque color is written without alpha digits: `#ABCDEF` and `#abcdefff` are refused, with the canonical spelling in the message. |
| `"var(name)"` | The theme variable `name`, in the active variant. The name must be a variable of the theme. |
| `"palette(frame)"`, `"palette(text)"`, `"palette(title)"` | That color of the palette group the element's owning node is bound to, at the node's depth. Not allowed inside `palettes`, nor as the [background](#background). |

### Weight

`"normal"` (400), `"bold"` (700), or a number from 100 to 900 in steps of
100. `400` and `700` read as `"normal"` and `"bold"` and are written that
way.

### Shape

`"ellipse"`, or `{ "rectangle": { "radius": 25 } }`. The radius is an
integer percentage of half the node's shorter side: `0` is sharp, `100`
fully round (D11). A bare `"rectangle"` is not a spelling: the radius is
required.

### Fit

What a text does when it and its path differ in length (D10, §6.4).

| Spelling | Meaning |
|---|---|
| `"repeat"` | The text repeated until the path is full. Around a frame, as many whole repetitions as fit, evenly spaced, so the ring closes without a seam; a text with letters is laid as [two lines that read](#rings-of-letters). An ornament (text with no letter or digit, such as `"✦ "`) is spaced by its ink, so its gaps look the same where the path runs level, steep, or round a corner; marks the font sets touching, such as `─`, keep [a beat](#marks-that-touch) instead; along a connector or a link it is as many whole glyphs as fit at its own gap, the gaps at its ends included, evenly spaced from node to node ([projection](./projection.md#where)). Text with letters is [whole words, evenly set](#rings-of-letters), along a connector as on a ring. |
| `"spread"` | The text once, spaced out to end where the path ends. On a frame's ring, the same as `"once"`: how far each of its two lines reaches is its [span](#span-of-a-line). |
| `"once"` | The text once; the rest of the path gets nothing. On a frame's ring, its two lines at the declared size, as far as their [span](#span-of-a-line); a line is cut only where its half cannot hold it at the font's own letter gap. |
| `{ "once": { "filler": "·" } }` | The text once, then the filler repeated. On a frame's ring the filler is its [sides](#sides) when `sides` is unset: what the two lines leave is the breaks between them. So a filler is held to the sides' bounds: it must have something to draw and be at most 256 bytes long. |
| `"fit"` | The text scaled to fill the path exactly once, within the built-in bounds: `0.5` to `2.0` times the declared size. On a frame's ring, the largest size at which each line fits the level part of its half — smaller still, within the bounds, where a half less its breaks cannot hold a line at that size; text too long even at `min` has its bottom line's end cut. |
| `{ "fit": { "min": 0.5, "max": 2.0 } }` | The same, with bounds of your own: `0 < min <= max`. The built-in bounds are written as `"fit"`. |

### Readable path text

Text along a path — a frame's ring, a connector, a link — is placed so
that it reads left to right or top to bottom (D33, §6.2). There is
nothing to set: it is how path text is placed.

<a id="right-to-left-path-text"></a>
**Text written right to left is the mirror image.** A text whose first
letter is of a script written right to left, such as Hebrew or Arabic, is
placed as the mirror image of a text written left to right: where it runs
level it reads right to left, where it runs steep top to bottom. All that
this section says of a text then holds with left and right exchanged. A
frame's first line takes the upper-left half, from the top-right point over
the top and down the left side; its second the lower-right half, from the
top-right point down the right side and leftward along the bottom; and the
breaks, with their [sides](#sides), lie at the top right and the bottom
left. Words of the other direction inside such a text, a name in Latin
letters or a number, keep their own order where they lie level, as in any
line of mixed text, and read downward where they lie steep. The first
letter that has a direction decides for the whole text, marks and digits
having none.

**A frame's text is two lines.** A ring whose [fit](#fit) is `once`,
`spread` or `fit` is parted into two lines, at a word break,
punctuation staying on its word:

- at its first line break (`\n`, `\r\n`, or any other paragraph
  separator), if it holds one; any further line break reads as a
  space;
- otherwise where the two lines best balance against the level parts
  of the outline — where it runs within 45° of level, over the top and
  along the bottom;
- a text with no word break is one line, on top.

Both lines share one size, which `fit` finds against those level
parts; the whitespace they part at is not drawn.

**Each line follows its half.** The outline is split on its diagonal,
at the two points where it faces up-left and down-right: on an ellipse
where its tangent runs at 45°, on a rounded rectangle the middle of the
top-left and bottom-right corners. The first line takes the
upper-right half, from the top-left point clockwise over the top and
down the right side; the second the lower-left half, from the top-left
point down the left side and along the bottom. Glyphs stay upright, so
every steep stretch reads down and every level one reads right.

**A frame's text sits on one curve.** Every glyph of a frame — both
lines, and the [sides](#sides) ornament's copies — is set on one curve
at one distance from the outline all round, so the ring of text is one
even offset of the node's shape, with no step where the lines meet. A
letter sits on it at the middle of its span's x-height: halfway
between its baseline and the height of an `x` in its span's font, at
its size. So every letter of a span shares one baseline, and its
ascenders and descenders hang free of it — on the lower half the
ascenders point at the outline, on the upper half the descenders. A
side ornament's copy sits on the curve at the middle of its own ink.
Outward, no ink of the frame enters the outline (which is `inset` and
`gap` out from what it frames), each ink taken as the upright box round
the marks it makes, letters drawn as one piece sharing one box: so no
letter of a frame at `inset` `0` enters the node, one that turns a sharp
corner included. The curve lies as near the outline as that allows, with
one exception: a small step of the curve can turn a letter across a
corner, or give a side one ornament more, and move every ink after it,
so the curves that clear may come in several ranges with gaps between.
The one laid is then the nearest found, not the nearest there is. It may
leave even the frame's nearest ink off the outline, and it may jump, by
some points where the letters or ornaments are large beside the node,
when the node's size, or the text's, changes by a little. Inward, the
frame's ink is centered on the outline. Where an outline is thinner than
twice the curve's distance inside it — the tips of a long, thin ellipse
with a frame laid inward — no curve lies that far inside it all round,
and there the curve folds over the far side.

**Each line is evenly tracked.** Between every two neighboring letters
of a line is one gap, measured between their inks — the marks the
letters make, not their boxes — so it looks the same where the line
runs level, steep or round a corner; between two words is a space and
two such gaps. How long the line is, and so its gap, is its
[span](#span-of-a-line): at `"natural"` the gap is its font's own (its
letters' side bearings) and the line is centered on the top or the
bottom of its half, slid along it where that would reach into a
break; at `"whole"`, the built-in span, it reaches as far along its
half as the breaks allow; a number between moves each of its ends that
part of the way. No letter gap is less than the font's own: where a
half less its breaks cannot hold its line at that gap, a `fit` frame
is shrunk, within its bounds, and a line held even so by nothing is cut
at its end.

**Each point where the halves meet is a break.** At every span, the
two lines' end letters there — the first letter of each at the top
left, the last of each at the bottom right — are at least two word
gaps apart (of the mean of the lines that have a space; with a space on
neither, two letter gaps stand for a word gap), measured straight
across between the boxes of their inks, so where one line ends and the
next begins reads at a glance. The break is held at the span the frame
is laid at: a line is drawn back from the point as far as that needs,
and at a narrower span each line still lies within where it lies at
`"whole"`. **One exception:** two end letters where the outline's
outward directions under them differ by more than 135° are not lines
meeting at a point but lines stacked across a thin outline, the top
line over the bottom one; those need only not touch, as two stacked
lines of text need not be more than a line apart. On a flat outline the
ends at a point are drawn back until their outward directions differ
by more than 135°, and from there they are stacked, so the exception
holds them.
[`sides`](#sides) sets an ornament in each break.

No two letters of a frame touch, and that wins over keeping its text
whole. Where its halves cannot hold its text so — a half too short for
its line at the font's letter gap, a break the lines cannot be drawn
far enough apart for, two letters touching — a `fit` frame is shrunk,
within its bounds, to the largest size at which they hold, and a line
its half still cannot hold is cut at its end. Where two letters still
touch — a frame laid inside an outline too thin to hold its two lines
apart, or a line of tall letters wrapped round a bend too tight for
them, a `once` or `spread` frame at its size or a `fit` frame even at
its least — the second line is cut at its end to the most of it that
touches nothing, or left out, and then the first likewise if two of its
own letters still touch; a `once` frame is never shrunk. Text its
half holds without touching is never cut, so a frame can be left with
a break short and keep its text whole. A break whose [sides](#sides)
ornament would touch the text there is left without it, and so is one
whose room for a whole copy the lines cannot leave at their font's
letter gap: a frame's sides never cost its text.

`start` and `direction` do not apply: a frame's text always begins at
the top left, or at the top right where it is [written right to
left](#right-to-left-path-text). They are kept and saved, and a
`repeat` ring of ornaments uses them.

<a id="rings-of-letters"></a>
**A `repeat` ring of letters is two lines too.** A pattern with a letter
or a digit in it, such as `"a season "`, is laid as a frame's two lines
are: the upper right half and the lower left half, each read rightward
or down, on one curve clear of the outline. For a pattern [written right
to left](#right-to-left-path-text) the halves are mirrored: the upper left
and the lower right, each read leftward or down.

- One gap parts every two letters all round, ink to ink; a space parts two
  words by its own width besides. Where the halves meet stands what stands
  between two copies: the space of `"a season "`, the ornament of
  `"a season ✦ "`, the letter gap of `"season"`.
- Each half holds whole copies, as many as bring the letter gap nearest
  the font's own plus the ring's `spacing`, never nearer than the font
  sets them. Both halves hold as many.
- Where a half is too short for a whole copy, one copy goes round the
  ring, parted between two words; where the ring is too short for that,
  as many of its words as it holds. A word is torn only where it alone is
  longer than a half, wherever in the pattern it stands: round a very small
  ring, `"a internationalization "` reads `a interna` over `tionaliza`.
- Letters one above another look closer than letters side by side, so
  their gap is at least `0.16` of their size where the line runs straight
  up or down, less the more level it runs, and nothing on the level.

Along a connector or a link such a pattern is set by the same rules,
between a space's width left free at either end: whole copies, opened out
evenly to the path's ends, where that opens the letters by no more than
about a third of their size, or else as many whole words as fit. Words too
few to reach from end to end so stand in the middle; where they would leave
more than half of the line bare, because the next word is a long one, as much
of that word follows as fits.

Such a line is one thread, read from its left end to its right end, up
every climb and down every fall, whatever their height (for a pattern that
reads right to left, all of this is mirrored):

- Only a stretch that runs leftward against that, and has room for the
  pattern's longest word between what is left free at its ends, turns: it
  is read rightward itself. The line
  parts there between two words, a space between them, and goes on with the
  next word; a mark between two copies does not stand at such a turn. A
  shorter leftward stretch goes along with the thread.
- A climb or a fall between two stretches that read opposite ways goes with
  the one that reads it downward.
- A line nowhere level for two letters reads from its top to its bottom,
  and so does one whose ends lie one above the other.
- Where a line comes back within a letter of itself, or crosses itself, a
  word that would lie over one read before it is left out, its place free.

`start` and `direction` have no meaning for such a ring.

**A `repeat` ring of ornaments stands clear of its outline.** The whole
ring is moved out by one distance, the same all round, until no ink of
it enters the outline (which is `inset`, `gap` and the rings inside it
out from the node), each ink taken as the upright box round the marks it
makes: so no mark of a ring at `inset` `0` enters the node, one at a
sharp corner included. It is moved no further than that takes, up to a
small step where the marks fall another way as the ring grows longer.
Along the sides its marks may so stand a little off the node; the gaps
between them stay the pattern's own, even all round, corners and the
seam included. A ring outside it is set that much further out. A
[directional ring](#directional-ring) keeps the outline's corners and is
not moved.

<a id="marks-that-touch"></a>
**Marks that touch.** Two neighbors whose inks the font sets touching in a
row, such as `──` or `══`, keep a beat instead of a gap: they lie as far
from center to center as in that row, plus the `spacing`, whichever way the
ring or the path runs, and never nearer than where their inks just touch.
That a ring sets a tall mark such as `┌` further out than a flat `─` beside
it does not count: such a pair keeps its `spacing` too. So `─` is a line
along a level stretch, a staircase round a curve and rungs down a side, and
tall marks do not climb over each other. With no `spacing` the beat is never
wider than the row's, so a line stays unbroken along the top and the bottom;
to close the ring it is made a little narrower, by the same share all round.

**A connector reads stretch by stretch.** Along a connector or a link,
glyphs are never rotated, so where the path runs leftward or upward, that
stretch's glyphs are placed last to first, and a word is never torn across
two stretches. For a text [written right to
left](#right-to-left-path-text) it is the stretches that run rightward or
upward. A `repeat` ring of ornaments is not read: its marks stand
upright and in the pattern's order all round, from `start` on, the way
`direction` says — clockwise, that is right to left along the bottom and
upward along the left side. A line break in either reads as a space.

### Span of a line

How much of its half each of a frame ring's [two
lines](#readable-path-text) covers: `"natural"` (each line at its
font's own letter gap, centered on its half's top or bottom, and slid
along its half where that would reach into a break), `"whole"` (each
line as far along its half as the breaks between the lines allow), or a
number from `0` (`"natural"`) to `1` (`"whole"`), which moves each end
of a line that part of the way from its natural place to its place at
`"whole"`. The ends move only outward as the span grows. The saver
writes `0` as `"natural"` and `1` as `"whole"`. A `repeat` ring
ignores it. Between two states of an animation it moves
along the straight line from one to the other, as a ring's `spacing`
does.

### Directional ring

A `repeat` ring with a [`vertical`](#ring) text or [`corners`](#ring)
lays its glyphs by the way the outline runs where they lie, since
glyphs are never rotated (#324): its spans where the outline runs
level, its `vertical` text where it runs steep, and a corner where it
turns from one to the other as a box does. Round a rectangle,
`"spans": [{"text": "─"}], "vertical": "│", "corners": ["┌", "┐",
"┘", "└"]` reads as a box. Each text must have something to draw and
be at most 256 bytes long, as [sides](#sides) must.

- **Where it turns.** A node's outline turns one way all round, and
  runs at 45° from level at four points: the corners of a rectangle,
  the middles of a rounded one's corner arcs, the points of an ellipse
  where its tangent runs at 45°. Those part the ring into four runs:
  over the top and along the bottom, level; down the two sides, steep.
  The choice changes at those four points and nowhere else, so it
  cannot flicker along a curve. A point **turns as a box does** where
  a corner set there would lie on the outline: where the corner of its
  box — its two sides run straight on to meet — lies within half a line
  height of the outline's turn. A rectangle's corner does, and a
  rounded one's whose radius is up to about a glyph's size; a wider
  arc's does not, nor an ellipse's taller than about a line.
- **The hysteresis.** A run shorter than three line heights that ends
  on a curve — the tips of a flat ellipse, the top of a tall one — is
  no run of its own; its neighbors take it, parted where the outline
  faces straight out, and no corner is laid at its ends. A side between
  two turns of a box is a side however short.
- **Corners.** A corner is laid where two runs meet at a turn of a box.
  It is set as a line of text sets glyphs of one face: on the baseline
  of the level text set on the outline's top or bottom, its box
  centered on the box of the vertical text set on its side, so a
  box-drawing corner's strokes run on in its neighbors'. Round a curve
  wider than that, the runs meet with no corner between them.
- **Spacing.** Each run holds whole glyphs, every gap between two inks
  the same: the spans' own gap, as a line sets two of them, with the
  ring's `spacing`; the vertical text is set that same gap apart. A
  level run sets its glyphs side by side, measuring its gaps across, and
  pushes each up off the top or down off the bottom by half its height;
  a steep run stacks them, measuring down, and pushes each out to the
  side by half its width; so round a curve its glyphs step as the curve
  does. A side of a box lies straight along the outline's side, from
  its box's corner to the next. The gaps at a run's ends to the
  corners beside it are the same gap; two
  runs that meet with no corner each end where the outline turns,
  stepping there as the curve does. A run holds as many glyphs as leave
  no gap wider than its own, and presses what is left evenly into its
  gaps, so box-drawing strokes never part.
- **Where it runs.** A directional ring keeps the outline's corners as
  it grows out by its `inset` and `gap`: round a sharp rectangle its
  path is a sharp rectangle, so its corners are where its sides meet.
- **What it holds.** At most as many glyphs as any placement
  (`MAX_PLACED_GLYPHS`): its four corners first, all of them or none,
  then a share for each run by what it holds, a run that lays less
  passing the rest on, so a ring held to it is still laid all round,
  and says so. A side too short to keep its two corners apart sets no
  corner.
- `start` and `direction` do not apply: its runs are laid clockwise
  from the top left. An outline too small to hold two runs lays the
  ring as a ring of its spans alone. Spans with nothing to draw lay its
  `vertical` text all round, at its own gap with the ring's `spacing`;
  with no `vertical` either, its corners alone, each set as its own
  ink sits, where it turns as a box; round a curve, nothing.

### Sides

An ornament in each break between a frame ring's [two
lines](#readable-path-text): the text of a copy, `"✦"`; the same with a
color of its own, `{ "content": "✦", "color": "#c8c8c8" }`; or `false`,
none, which overrides sides set further up the chain. The text must
have something to draw — not only whitespace, line breaks or zero-width
characters — and be at most 256 bytes long. Each break holds whole
copies, at least one, with every gap between two copies and the gap
from each line's last letter to the nearest copy the same: as near the
lines' letter gap as whole copies allow, at most 256 copies. A copy is
scaled so that its ink is no taller than the text's x-height, and sits
on the frame's [one curve](#readable-path-text) at the middle of its
ink. Without a `color` it takes the ring's text
color. A `repeat` ring ignores it. When `sides` is unset on the ring,
its frame and both defaults, and the ring's [fit](#fit) is
`{ "once": { "filler": … } }`, the filler is its sides, in the ring's
text color: round a frame, what the two lines leave is the breaks. The
saver writes `{ "content": … }` without a `color` as the bare string.

### Colors in turn

A ring whose glyphs take several colors in turn has no key of its own:
its [spans](#span) hold them, one span for each run of glyphs of one
color. What a `repeat` ring repeats is its whole text, spans together,
so a pattern of ornaments has no seam when the text holds as many copies
as it takes for the colors to come out even: `"✦ "` in three colors is
three spans. A `repeat` ring of [letters](#rings-of-letters) is two
lines, each of whole copies of that text from its start: the colors run
even along each line, and where the two meet, the same letter in the
same color stands on both sides.

```json
"spans": [
  {"text": "✦ ", "color": "#ff5050"},
  {"text": "✦ ", "color": "#ffd040"},
  {"text": "✦ ", "color": "#40b0ff"}
]
```

The console's `frame ring <i> colors=<color>,<color>,…` writes them: it
deals the colors, [theme variables](#colors) included, over the
ring's visible glyphs in order, white space taking none, and writes the
text of a `repeat` ring out until they come out even. It refuses a list
that would write more glyphs than one path places
(`MAX_PLACED_GLYPHS`, 65,536) or more than 262,144 bytes. `color=`
gives the ring one color, and its shortest text, again. Once the ring
has been given another fit, the copies can no longer be told from the
author's text: give `color=` before that `fit=` or on one line with it,
or `text=` after it. `frame show` prints what each ring is drawn with,
and what sets it. The colors are the spans' alone: a ring's `vertical`,
`corners` and `sides` keep its own color.

### Control points

The points a connector or a link passes through between its two
ends, in order from its start, each `[x, y]` in canvas units: point `k`
of `n` is that offset from the point `k / (n + 1)` of the way along the
straight line from the path's start to its end. `[[0, -30], [0, 30]]`
is a wave, up a third of the way along and down two thirds. The path is
one curve through them, leaving its start and arriving at its end
square to the side it attaches to, or leaning toward the nearest of its
points where that lies far aside ([projection](./projection.md#where)),
so the points shape it and move with its two nodes. With none, the
path is that curve between its two ends alone.

Before V1-B10 (#296) the points were a quadratic's or a cubic's
Bézier control points, offsets from the two nodes' centers; a map
written to that reading is converted by hand, a curve's points taken
where it ran (the README's frames map, and testament's twelve authored
curves, were).

A path was never straight before `straight` (#296): every map written
before it reads as it did, a curve between its two ends, and a path
meant straight is marked so by hand. A straight path is one segment
from its start's side midpoint to its end's; it has no points to pass
through.

### Start point

Where a `repeat` ring of ornaments starts on the outline (every other
ring is [two lines](#readable-path-text)). Edges run clockwise: top
runs left to right, right runs top to bottom, bottom runs right to left,
left runs bottom to top.

| Name | Side | Fraction |
|---|---|---|
| `"top-left"` | top | 0 |
| `"top"` | top | 0.5 |
| `"top-right"` | right | 0 |
| `"right"` | right | 0.5 |
| `"bottom-right"` | bottom | 0 |
| `"bottom"` | bottom | 0.5 |
| `"bottom-left"` | left | 0 |
| `"left"` | left | 0.5 |

Any other point is `{ "edge": "top", "at": 0.25 }`: a side and a
fraction from `0` to `1` along it. The saver writes the name whenever
one matches exactly.

The keys of the objects that spell the values above:

| Key | Type | Required | Default | Meaning |
|---|---|---|---|---|
| `radius` | integer, `0` to `100` | yes | | In `{ "rectangle": ... }`. |
| `filler` | string | yes | | In `{ "once": ... }`. |
| `min` | number | yes | | In `{ "fit": ... }`. |
| `max` | number | yes | | In `{ "fit": ... }`. |
| `edge` | `"top"`, `"right"`, `"bottom"` or `"left"` | yes | | In a start point. |
| `at` | number, `0` to `1` | yes | | In a start point. |
| `content` | string, not empty | yes | | In a [sides](#sides) object. |
| `color` | [color](#colors) | no | the ring's text color | In a [sides](#sides) object. |

### Size units

`size` means points everywhere except inside a **frame**, where it is a
fraction of the node's shorter side in `(0, 1]`: the frame, its rings,
`defaults.frame` and `defaults.ring`. There is no way to write points
there: `24` on a ring is a fraction past all of the node, and an error. A
span's `size` inside a ring is refused, because a ring's text is sized
by the ring.

### Fonts

`font` is a font family name: a family compiled into this build, for
example `"Public Pixel"`, drawn alike on every target; or any other
name, an **installed family**, for example `"DejaVu Serif"`, drawn in
its faces where the machine has it and, where it does not, in the
default face until the user installs it or picks a replacement
([`fonts.md`](./fonts.md#installed-families), #329). A map never fails
to load for a family it names. A name that cannot be a family is an
error: an empty one, one with a control or bidi character, and one
longer than 256 bytes. A compiled face with several family names loads
under any of them and is written under the first; an installed family
is written back by the name it was read with, whether or not this
machine has it. A span that names no family is drawn in the default
face, Inter.

### Numbers

Any JSON number is accepted where a number is expected (`24` and
`24.0` read the same) and every number must be finite. The saver writes
serde_json's shortest form of the stored `f32`, so a number reads back
to the same bits.

## Bounds

All are in `document::bounds`; an out-of-range value is an error naming
its path.

| Value | Bound |
|---|---|
| Canvas coordinates: `position`, `offset`, control points, a label's `offset`, either part of a `min_size` | magnitude at most 1e9 (a `min_size` also `>= 0`) |
| Font size in points | `0.5` to `4096` |
| Font size as a fraction (inside a frame) | above `0`, at most `1` |
| `opacity`, a label's `t`, a start point's `at`, a numeric `span` | `0` to `1` |
| `gap`, `inset`, `spacing` (on a frame, a ring, a connector or a link, and in `defaults`) | `0` to 1e9, the canvas bound, as a `min_size` |
| `defaults.far_beyond` | `0` or above, finite; no maximum |
| A [sides](#sides) `content`, and a `once` `filler` | something to draw, at most 256 bytes |
| A `zoom` bound | above `0`, and `min` not above `max` (the bound the mutations hold an edit to) |
| `fit` bounds | `0 < min <= max` |
| Corner radius | `0` to `100` |
| Weight | 100, 200, ... 900 |
| `control_points` | at most 8 (`MAX_CONTROL_POINTS`); none on a `straight` path |
| `crossings` | at most 12 (`MAX_CROSSINGS`) |
| A node's `id` and `parent`, a link's `to` | `1` to `4294967294` (`MAX_NODE_IDENT`); a larger integer is this bound, not another error |
| `channel` (node, section, ring) | `0` to `4294967295` (`MAX_CHANNEL`), the most a `usize` holds on wasm32, so every target accepts the same files |
| `palettes`, theme variables, theme variants, `verbs`, `edits`, `presentations` | at most 65536 each, the most an index addresses |
| An edit's `animate.ms` and `animate.delay_ms` | at most 60000 each (`MAX_ANIMATE_MS`, one minute; [`edits.md`](./edits.md#bounds)) |
| A verb's `wait` | at most 60000 (`MAX_ANIMATE_MS`; ruling D3.1, [`verbs.md`](./verbs.md#bounds)) |
| A verb's calls | acyclic, at most 8 verbs deep (`MAX_VERB_DEPTH`) |
| A verb's parts, its calls expanded | at most 65536 (`MAX_DEFINITION_PARTS`; ruling D3.1) |

## Errors

A load returns a `LoadError`: a `path`, the `node` it is in, a
`position` in the text, and a `kind`. Rendered, it reads

```text
nodes[2].parent: no node before this one has the id 3; a parent comes before its children (node 5 "the firmament", line 64)
```

- **The `path`** writes keys after a dot and array positions in
  brackets: `nodes[3].frame.rings[0].spans[2].color`. A key that is not
  a plain identifier (a letter or `_`, then letters, digits and `_`),
  which only a name an author chose can be, is quoted in brackets as
  JSON quotes a string, with every control, line separator and bidi
  control escaped too, so that it cannot be read as more path:
  `palettes["My Palette"][0].frame`, `theme.variants[""].bg`. The path
  addresses a node by its place in the list, never by its id, so it is
  always a JSON path a tool can follow (`jq '.nodes[3].frame'`). It is
  empty for an error about the whole text (too large, a byte-order mark,
  not UTF-8), for the map itself (a missing top-level key), and when the
  reader died where no value had begun. An unknown key's path ends in
  the key; a missing key's path is the object that lacks it, and the
  key is in the `kind`. **A path always names something the text
  holds**: a row listed below the channel before it is refused at its
  `channel`, or at the node, section or ring itself when its channel
  is 0 — the default, which a file writes by leaving the key out.
- **The `node`**, on every error whose path starts with `nodes[i]`: its
  place in the list, its `id` — read on its own when the rest of the
  node did not read, so it is absent only when the id itself is what is
  wrong — and an excerpt of its text: the first span of its
  lowest-channel section, else of its first ring, cut to 32 grapheme
  clusters or 256 bytes, whichever comes first, with `…` when cut.
- **The `position`**, a line and a column (1-based; the column counts
  bytes): exact for an error the JSON reader found (a syntax error, a
  wrong type, an unknown or missing key); the start of the node for one
  found after the node was read (a bound, a reference, the chain), which
  is the line of the node's opening `{`; the start of the value for
  one in a top-level value; absent for an error about the whole text.
  It is the only place an error names: a message the reader wrote does
  not carry the reader's own `at line L column C`, which counts inside
  the node or value it read.
- **Nothing from the file is printed raw.** In a rendered error, the
  excerpt, a name, a key and a reader's message have every control
  character, line separator and bidi control escaped, so a map cannot
  rewrite the line its error is shown on.
- **Which error is first** is fixed: the size, the byte-order mark and
  the encoding; then JSON syntax anywhere in the text; then `format`;
  then the other top-level values, all of which are read first, in the
  order of the table above (a wrong type, an unknown or a missing key),
  before any of their content is checked: the counts an index
  addresses, the theme, the background, the palettes, the edits,
  presentations and verbs, and the defaults last; then the nodes in list order; then the
  links, in list order. Within a node, an error the JSON reader finds —
  a wrong type, an unknown or a missing key, anywhere in the node —
  comes first, in the order of the text, since the node is read whole
  before anything is checked; then
  its `id`, `parent` and `channel`; then its other keys; and a node's
  row is checked once its subtree has ended.
- A file whose `format` is a positive integer other than `1` is
  reported as that (`UnsupportedFormat`, which says it was written by a
  newer version and names both numbers), whatever else is wrong with it.
  A `format` that is not a positive integer is invalid.

A `SaveError` has the same `path` and `node`, for the place the value
would have had in the file.

## Limits

| Limit | Value |
|---|---|
| The map, in a browser | What a map needs in memory, `elements × 8,192 + string bytes × 400`, is at most 2 GiB (`MAX_MAP_COST`): one limit on the sum, so 262,144 elements with no text, 5,368,709 bytes of text with hardly an element, or any mix between. Every part of a map is an element (a node, its connector, a section, a span, a frame, a ring, a link, a cap, a label), and each verb, edit and presentation counts as one. A map past it is refused with both counts (`OverBudget`), and the desktop app opens it. A change that would take a map past it is refused the same way, and so is a save. |
| The map, on the desktop | No limit but the machine's memory. The tree's arena has 4,294,967,294 slots (`u32::MAX - 1`), and the element past them is refused at its path (`TooManyElements`). |
| Why that sum | In a browser memory is the only limit, 4 GiB in all. 8,192 bytes an element and 400 a byte of text cover what densely filled maps need while they are loaded, projected and copied by the renderer, measured by the browser's own allocator. A few unusual shapes need more than in proportion to their size, and may not open though the sum allows them: hundreds of linked nodes on one point, very long lines, many long connectors on one node, many `repeat` rings on each node. The other 2 GiB is for the edit history, the frames and the browser. |
| The length of the text | What a map needs is known only once it is read. So in a browser a text over 357,913,941 bytes (`MAX_MAP_BYTES`), which the same 2 GiB could not even read, is refused before it is parsed (`TooLarge`). |
| The tree's depth | **None.** Every walk is iterative. |
| The number of nodes | None beyond the ids there are and, in a browser, the limit above. |
| A node's JSON nesting | At most 7 levels below the node object, by the schema: a label's span's link target is the deepest. The JSON reader allows 128, and reads each node on its own, so a valid file never comes near it; a text that does is refused, never a crash. |
| Counts an index addresses | Palettes, theme variables and variants, verbs, edits, presentations: at most 65,536 each. |
| A definition's nesting | An edit's `mutator` nests at most 32 levels and has at most 65,536 parts ([`edits.md`](./edits.md#bounds)). Inside `edits` a text nesting deeper than any such definition can is refused as too deep a definition, before the JSON reader's own limit. |
| Rows | No bound on sections, spans, rings or links per element. |
| Glyphs one path places | At most 65,536 (`MAX_PLACED_GLYPHS`) for one path's flow: a ring, a frame's two lines with its sides, a connector's or a link's flow. A connector or a link has a lower limit of its own, 16,384 (`MAX_LINE_GLYPHS`), past which it is drawn [at its two ends alone](#far-lines) and nothing is cut. Text, `repeat` copies, `once` fillers and sides all count. A flow that would place more stops there and the placement says it was cut; the map is not refused. |
| A path's length | At most 2⁶³ canvas units (9,223,372,036,854,775,808, `MAX_PATH_LENGTH`) for one path: a ring's or a frame's outline, as grown past the rings inside it, or a connector's or a link's curves together, a Bézier counted by its control polygon. Up to that length every distance along the path, and between two points of it, is a number the engine's `f32` arithmetic holds. Along a longer path nothing is placed, and the placement says that its path is too long — where it has something to place: a flow with no text, no `once` filler and no directional glyph says nothing; the map is not refused. |

## Predicates

Values inside a predicate saved in a map — an edit's `filter`
([`edits.md`](./edits.md#filter)) — are spelled as they are everywhere
else in this file: colors as above; palettes, variables, fonts and verbs
by name, never by index. The strictness gate refuses any type in this
format that holds an index.

## Example

A small map, exactly as the saver writes it (it is the fixture
`tree.mandala.json`): two top-level nodes, three levels, two node
channels and two section channels, a link and a far link that
both name later nodes, a verb named from a node's `on` and from a span's
`link`, a palette, two theme variants, a background that names one of
their variables, and a default. The ids are
deliberately not in list order: the list is ordered by structure, and
node 5 was made after node 3 but sits under node 2.

```json
{
  "format": 1,
  "name": "Genesis",
  "theme": {
    "active": "dark",
    "variants": {
      "dark": {
        "accent": "#d4a24c",
        "bg": "#101014",
        "fg": "#e0e0e0"
      },
      "light": {
        "accent": "#8a5a00",
        "bg": "#f6f3ec",
        "fg": "#202024"
      }
    }
  },
  "background": "var(bg)",
  "palettes": {
    "rainbow": [
      {
        "frame": "#a239ca",
        "text": "#e0e0e0",
        "title": "#ffffff"
      },
      {
        "frame": "var(accent)",
        "text": "var(fg)"
      }
    ]
  },
  "defaults": {
    "connector": {
      "fit": "repeat",
      "content": "─"
    }
  },
  "verbs": [
    {
      "id": "reveal-days",
      "name": "Reveal the days",
      "steps": []
    }
  ],
  "nodes": [
    {
      "id": 1,
      "position": [0.0, 0.0],
      "shape": {"rectangle": {"radius": 25}},
      "palette": "rainbow",
      "on": {"click": "reveal-days"},
      "sections": [{"spans": [{"text": "In the beginning", "size": 24.0, "weight": "bold"}]}, {"channel": 1, "offset": [0.0, 40.0], "spans": [{"text": "Genesis 1:1"}]}],
      "frame": {"fit": "fit", "rings": [{"spans": [{"text": "And the earth was without form, and void; "}]}]},
      "links": [{"to": 6, "far": true}]
    },
    {
      "id": 2,
      "parent": 1,
      "position": [320.0, -80.0],
      "sections": [{"spans": [{"text": "the heaven"}]}],
      "links": [{"to": 4, "control_points": [[0.0, -40.0]]}]
    },
    {
      "id": 5,
      "parent": 2,
      "position": [640.0, -120.0],
      "sections": [{"spans": [{"text": "the firmament", "link": {"verb": "reveal-days"}}]}]
    },
    {
      "id": 3,
      "parent": 1,
      "position": [320.0, 80.0],
      "sections": [{"spans": [{"text": "the earth"}]}],
      "connector": {"spans": [{"text": "·"}]}
    },
    {
      "id": 4,
      "parent": 1,
      "channel": 1,
      "position": [320.0, 240.0],
      "sections": [{"spans": [{"text": "darkness upon the face of the deep"}]}]
    },
    {
      "id": 6,
      "position": [0.0, 600.0],
      "sections": [{"spans": [{"text": "Day one"}]}]
    }
  ]
}
```

How it reads, node by node (the nodes start on line 47; each line is
where the node's block opens):

| Line | Node | Parent | The chain before it | Accepted because |
|---|---|---|---|---|
| 47 | 1 | none | empty | a top-level node may always start |
| 57 | 2 | 1 | 1 | 1 is the node before it |
| 64 | 5 | 2 | 1, 2 | 2 is the node before it |
| 70 | 3 | 1 | 1, 2, 5 | 1 is on the chain, which closes 5 and 2; its previous sibling, 2, has channel 0, as 3 does |
| 77 | 4 | 1 | 1, 3 | 1 is on the chain, which closes 3; channel 1 is not below 3's channel 0 |
| 84 | 6 | none | 1, 4 | a top-level node, which closes 4 and 1; the previous one, 1, has channel 0, as 6 does |

Edits that make it invalid, and what the loader says:

- Move node 3's block below node 4's:
  `nodes[4]: siblings are listed in ascending channel, and the sibling before this one (node 4) has channel 1 (node 3 "the earth", line 77)`
- Give node 5 `"parent": 3`:
  `nodes[2].parent: no node before this one has the id 3; a parent comes before its children (node 5 "the firmament", line 64)`
- Move node 5's block to the end of the list:
  `nodes[5].parent: node 2 (nodes[1]) is earlier, but its subtree has ended; a node here can name 6, or none for a new root (node 5 "the firmament", line 83)`
