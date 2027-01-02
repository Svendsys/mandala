# Projection — where a map is drawn

How a `.mandala.json` map's elements become glyphs: which are drawn, in
which layer, where and how. The fields are in [`schema.md`](./schema.md);
this is what the projector (`lib/baumhard/src/projection/`, V1-B7 #241,
design §12) makes of them. Everything here is derived: nothing on this
page is saved.

## Layers

A map is drawn in five glyph layers, bottom to top:

| Layer | What it holds, per node |
|---|---|
| sections | one box run per section, in channel order |
| frames | one path run per ring of a drawn frame, innermost first |
| connections | the node's connector — its body, then its caps — then each link's, in order |
| labels | the connector's label, then each link's |
| voices | for each [far line](./schema.md#far-lines): the words and the label at end 0, those at end 1, then its trail at each |

There is no fill layer: the map's `background` is the color every frame
is cleared to, and every other pixel is a glyph's (D12).

Every drawn node has a group in every layer, groups nesting as the
nodes do, so a node's glyphs are under its parent's in each layer.

## What is drawn

- A node is drawn unless it is `hidden`, or an ancestor is `hidden` or
  `folded` (a folded node itself is drawn; its descendants are not).
- A connector is drawn when its `visible` is true and its node is drawn.
- A link is drawn when its `visible` is true and both its node and the
  node it leads to are drawn. A link to a node that is not drawn draws
  nothing until that node is drawn again.
- A far line, a connector or a link
  ([schema](./schema.md#far-lines)), is drawn at its two ends alone, a
  trail and the other node's first words at each: when it says
  `far: true`, when its two ends, where it meets its nodes, lie further
  apart in a straight line than the map's `far_beyond`, or when its
  text needs more than 16,384 glyphs to fill its path. A text its path
  is too short for is cut there, and stays a line.
- A frame's rings are drawn when the frame's `visible` resolves to true.
- A cap or a label is drawn with its path; a far line has no caps, and
  its label is drawn at both its ends.

## Where

**A node's drawn rectangle** starts at its `position`. Its size is the
larger, per axis, of its `min_size` and the far corner of its sections'
boxes measured from its position (each section's `offset` plus its box's
size); at least zero. A `min_size` axis that is not finite or is negative
reads as zero.

**A section's box** sits at the node's position plus its `offset`, as
large as its `min_size` and its text, whichever is larger per axis. Its
lines are aligned by `align`; unset is `left`.

**The outline** is the node's rectangle shaped by its `shape`
([schema](./schema.md#shape)). A frame's ring *k* runs around the outline
grown by `inset`, the line heights the rings inside it were placed at,
what a `repeat` ring among them was
[moved out by](./schema.md#readable-path-text) to clear its outline, and
`k × gap`, its glyphs set outside it. A `repeat` ring whose text holds a
letter is [two lines](./schema.md#rings-of-letters) on that outline, as a
frame's text is, and moves no ring outside it.

**A ring's size** is relative: `size × min(width, height)` of the node's
drawn rectangle, in points, held to the shapeable range (0.5 pt to
4096 pt). The stored size is never changed by that hold: a relative size
scaled very small still loads and saves as written.

**A path** (a connector, a link) runs from its start node to its end
node: a connector from its node's parent to its node, a link from its
node to the node it leads to.

- **Where it attaches.** Each end sits at the midpoint of one side of
  its node's *reach*: the box round the inks of the node's drawn rings,
  or its drawn rectangle where it draws none. The side is the one its
  `anchors` entry names, or for `auto` the side the ray from the reach's
  center toward the other node's reach's center leaves through: left or
  right where the ray's `|dx|` over the reach's half width is the larger,
  top or bottom otherwise.
  A child that lies wholly beyond a side of its parent, and whose `auto`
  side is a flank that a sibling hides — one between that flank and the
  middle of the parent's side, or straight before the parent, whose near
  edge is nearer to the parent than the child's middle — is entered by the
  side that faces the parent's instead, and so is that sibling: a row
  below its parent is entered alike, from above. Where the two boxes face
  each other straight across, a sibling hides that only from beside the
  child or straight before the parent. So with a connector, and with a
  link between a child and its parent; the end at the parent keeps the
  side the ray says.
  The children beyond one side of the parent turn together or not at all,
  and together with those beyond the side across from it where a line to
  the ones mirrors a line to the others. They keep the ray's sides where
  the line to one of them, drawn alone to its new side, would run through
  a node that the line to the ray's side keeps clear of: through a
  sibling that does not turn, or within 12 of any other node. And while
  every line to the ray's sides runs clear, they keep them where one
  belongs to a flower: where it leaves a side of the parent that sends
  lines to facing sides of children on both its hands. So a ring of
  children keeps the side that each turns to the parent, and its petals
  bend alike.
- **How it runs.** It leaves its start and arrives at its end square to
  their sides, and passes through its [control
  points](./schema.md#control-points): one cubic between each two points,
  joined without a kink. An end's handle reaches 0.5523 of how far the
  curve's other end lies along it, and at least a third of the curve's
  chord: between facing sides an S as deep as the sides are apart,
  between a side and one turned a quarter from it a round bend; where the
  curve has to come round into such a side, at least 0.6 of the chord.
  Between
  two facing sides, where the other lies ahead, a handle takes no more
  than three quarters of the room between them, whichever way it leaves:
  a line keeps falling, and never runs back. A
  [`straight`](./schema.md#connector) path is one segment from its
  start's side midpoint to its end's instead; at a shared side it keeps
  the direction that segment leaves in, and its first glyphs are held
  out as any path's are.
- **Paths that share a side.** The paths that leave one side of a node
  leave its one midpoint, fanned in the order they turn toward their
  other ends, as seen from where their first two glyphs end. Those that
  end on sides facing this one ahead stand among themselves in another
  order: as they are seen from as far behind the side as the nearest of
  them lies ahead of it, unless a path beside them is straight. They
  keep the places that the first view gives them all together. So where
  a node is dragged until its path comes round into another side, that
  path takes a new place, and the others keep their order unless its
  end was the nearest. None leaves away from where it goes: it may turn
  from the side's normal toward the half where its other end lies, and no
  further out than the turn from which one arch would take it there. So of
  two paths that both go down the outer leaves straight out and the other
  leans from there (three or more make a fountain, below), and a path whose
  two ends are level stays level, while its way is free (below). A path
  that turns one corner, between two sides a quarter turned, turns out
  half the way to its other end at most, so that it is one arc and never
  flattens before its corner, except beside a path nearer the middle
  that goes over to a facing side. Each two neighbors are apart by the
  turn at which their first glyphs clear each other by their own gap —
  the widest any of them needs — and none turns more than 40° from the
  side's normal: past that the fan is narrowed to hold it. It is
  narrowed as well as far as gives every path a turn it may leave in: to
  half, or to 15° where that is less and the fan holds no line of words.
  Where even that finds none, the paths turn out up to twice as far.
  Three paths or more that go to one half then rise as a fountain does:
  the outermost past the normal by up to 23°, the others spaced evenly
  down from it, and marks wider than their gap come nearer each other by
  what they are wider, until they only just clear. So the first glyph of
  each stands about as near the node as in the even fan. A path whose
  end is all but level rises less, and a level one not at all. Then the
  fan is narrowed on, to 5°; and only where there is still no room does
  a path step past the normal, each alike and by as little as finds it.
  Every path stands as near its place in the even fan as this lets it.
  Their first glyphs are held out until they clear. A straight
  path is not turned: it takes its place in the order by the direction
  it leaves in, and the others fan round it, as near the even fan as
  keeps them that far from it (between it and the normal they may turn
  as far as it does), and the paths between two straight ones share the
  room between them. Each path is held out as far as the step and its
  own two neighbors need — further only for a neighbor nearer than the
  step — but never past a quarter of the straight line to its other end,
  nor, toward a side that faces it, past half the room ahead (three
  quarters beside words), so it keeps its glyphs whatever its neighbors
  do. Two straight paths that leave in exactly one direction cannot be
  told apart, and overlap. One that ends deeper than a path nearer the
  middle, and further to the side, runs over above it and falls to its
  end from there, so the two cross only where the outer one lies too
  little further out for a smooth curve to pass above. Along their whole
  length no two come nearer each other than their own gap and a glyph:
  two that would turn toward their other ends sooner, their curves'
  handles shortened until they keep clear. A path alone on its side
  leaves along the normal, unless its way is a shallow one or it has to
  come round. One with
  [control points](./schema.md#control-points) leaves along the normal where
  the first of them lies ahead. The further aside that lies, the more the
  path leans toward it, to 65° where it lies level with the side or behind
  it, so it does not run out and turn on the spot. At its other end it comes
  in from the last of them alike. Only where that point lies straight behind
  the side does it leave along the normal again.

  A line of words clears its neighbors by its whole height, not by its
  first letter: where a path of the fan holds letters, each path of the
  fan, a neighbor of marks too, whatever its [fit](./schema.md#fit), is
  held out until lines side by side have room for the tallest and the
  lowest letter and the gap between them, still never past a quarter of
  the way. So the first words stand in an
  even curve about the side and each line reads from its first word.
  Beside a line of words, of two paths that come too near and bend to one
  side only the one on that side turns sooner; the other follows behind
  it. Five or more lines of words that all bend to one side within a few
  words' length may still touch where they turn.
- **A shallow way.** A path between two facing sides whose other end lies
  further aside than well ahead leans toward it, at both its ends and
  alone on its side too, past the 40° if need be: to 22° short of the way
  there, and never more than 65° from the normal. So it is one long
  shallow S rather than a drop, a shelf and a drop. The lean sets in as
  the way passes 34° from the normal and is whole at 74°, so that the
  lines of a row arrive upright in its middle and lean more by degrees
  toward its ends; for a line of words alone on its side from 70° to 84°,
  so that its words stay as level as they can. A fan opens as far as its
  outermost paths lean, and each of the others asks for the turn of its
  own way. A path alone on its side leaves it in no less a turn than the
  one the fan at its other end gives it, where it bends both ways: so both
  bends of an S are equally full.
- **Past a node in the way.** A path between two facing sides, neither
  straight nor with control points, that leaves a side beside a path
  to a nearer node does not run through that node where its own
  straight way would: it arches past it, as a link from the first step
  of a row to the third does, and the path to the step between stays
  level. So it does too where that way would only pass so near the node
  that one of its glyphs were left out, nearer than half their height and
  the gap they keep from its frame, and by as little as shows them all.
  It leaves and arrives on one half, the one where its way lies
  nearer the node's edge, or where there is little between them, as in
  an aligned row, over the row and to the right of a column, up to 55°
  from the side's normal. Between boxes that stand close, where the
  top of the arch would not clear the node from there, it leaves as
  steep as it takes, up to 75°, and may pass behind a corner of the
  node. Between two frames closer than a mark and its gap to either
  side, which hide it, it shows beside the node alone. The arch opens
  by degrees as the node comes into the way and closes as it leaves
  it, and is as open as the nearer node's path is opaque. It goes over
  to the other half at once, and only where the half with less to go
  round changes: for one node where the way passes its middle, and for
  more of them together where neither half asks for more than the
  other, or a shorter one holds it to its own half: for as long as its
  arch on the other would touch the node that the shorter one goes to,
  whichever side that one leaves by, and whichever way it comes to that
  node. Of shorter ones as long, to a sixteenth of a unit, the place
  where they end, seen from where they start, says which comes first: so
  the half stays while the whole branch is moved, and a map read back is
  drawn as it was saved. A path that goes on past the end
  of a shorter one that arches leaves 10° further out than that, also
  where its own way is free or nearly so, and on the half where it
  passes that end, so that the two nest; where 55° or 75° hold that
  one back, it still leaves 6° further out, up to 84°. An arch has one
  height: what raises it at one end raises it at the other, so it
  rises and falls in one gesture. What keeps the paths of a nest apart
  is how far each goes out and nothing else: none turns toward its
  other end sooner for another of them, as paths that come too near
  each other do. Two or more paths between the same two nodes arch as
  one: each is an arch of its own beside its neighbor's, up to 15°
  from it where it leaves, and the band stands as much higher as it is
  wide, so that its innermost passes the node as a path alone does; a
  band that braids does so along the arch, and stands a little higher.
  One whose ends have caps takes the width that they need, and stands
  higher still by what it opens for them, so that it hides no glyph.
  The paths of a nest may still cross where they leave the node by
  different sides, and where three or more skip ahead at once in a row
  whose steps stand on both hands of it. A way more than 20° from the
  normal asks for less of it, and one of 35° for none, as its bends
  carry it past by themselves. Only the nodes that the paths of its
  own two sides go to count: a path alone on both goes straight on,
  behind what stands there.
- **Coming round.** A path between a side and one turned a quarter from
  it arrives square to it where it lies ahead, in one arch. However
  crowded its side is, its handles keep three quarters of their reach while
  the way is less than 45° from the side's normal, so that no child of a
  column below its parent is reached through a knee. Where the way
  to a path's other end lies beside or behind the side instead — from a
  node's foot into the left of a child further left — that end leans
  toward the other, alone on its side too: from 82° between the way and the
  side's normal, by 55° at 115°. So it comes round in one wide sweep rather
  than past the side and back into it with a hook. The lean goes again over
  the last 15° before the way that leads straight back.
- **Lines side by side.** Two or more paths between the same two sides of
  the same two nodes, whichever node each starts from, run as one band.
  They leave each node fanned as above, in one order at the one and its
  reverse at the other, so none crosses another: the order in which the
  file has the nodes that hold them, by id, and each node's lines, its
  connector first, whatever edits made them. Then each eases over to
  its place beside the way a path alone would take, and keeps to it until
  it nears the other node. The band lies evenly to both sides of that way.
  Between two neighbors in it there is air of twice the height of the
  taller one's letters, for a path of marks twice the greater side of one
  mark, or the gap the two need to be told apart if that is more. Where
  another path leaves either node so near that they would meet, the band
  draws closer together, evenly and only as far as it must, down to half
  that height of air; and where that is not enough it runs straighter from
  node to node, by an eighth of its bend at a time and only while that takes
  it further from what it is near. So it eases as something nears it, and
  does not jump. In a bend the inner path comes to its place sooner and the
  outer later. A
  path with [control points](./schema.md#control-points) of its own, or a
  straight one, takes its place in the fan and none in the band. Where the
  nodes stand too near each other for a path to come all the way over, it
  comes as near its place as it can: four lines of words between nodes
  some 300 units apart may touch as they come over.
- **Lines that cross.** Lines side by side of which one asks for
  [`crossings`](./schema.md#connector) wind about each other instead, all
  of them, as often as the highest number among them asks: each two cross
  that many times, evenly spaced along the way a path alone would take,
  bent half as much. Two draw round eyes between their crossings; three
  or more are plaited, no three through one point. An eye is as high as
  its length and the lines' letters ask, with air inside. From its node a
  line runs to its first outermost place in one arch; one that crosses
  another before it gets there keeps its place between its neighbors until
  a little before that crossing. The more lines beyond three, the longer the way
  before they first cross and after they last do. Where they have
  no length for the number asked, fewer are drawn, down to none, which is
  side by side: the number follows from the two points they leave and
  arrive at and from what they hold, so each number has one distance from
  which on it is drawn.

  At a crossing one line runs on and the other opens for it, each by
  turns over and under along its way. A line of words opens between two
  words, and its text goes on after the opening, a space or a mark
  between the words left out with it; each part between two openings holds
  a whole word of more than one letter. A path of marks passes between
  the other's marks, or opens by a mark or two.

  Lines cross only where every one of them holds a text that repeats
  ([`fit`](./schema.md#fit) `repeat`): beside a path of another fit they
  run side by side, as do more than eight. A path with control points of
  its own, a straight and a far one cross none.
- **Lines that fade.** A path pushes the others of its fan and of its band
  aside in proportion to the [opacity](#how) it is drawn at. At none it
  leaves them as they are without it, itself where it will fade in from;
  at 1 it counts in full; paths that are all as opaque stand as opaque ones
  do. So the others make room as one fades in, and close up as it fades
  away, and no curve jumps while no more than eight opacities stand at one
  node. More count in eight even steps, and there the others move in small
  steps too.

  The sides do not ask for the opacity: a child counts among its siblings
  at any, 0 included, so showing it turns no other path to another side. A
  [`hidden`](./schema.md#node) child is not in the picture, and its
  siblings' paths go as if it were deleted: one that had turned to clear it
  turns back at once. A reveal in which nothing else turns sets the opacity
  alone. What else is a choice and not a place does not fade either: lines
  that cross one another come and go as a whole, a far line's name takes
  its new place in one step, and a label among words goes from one gap
  between two words to the next.
- **Its glyphs.** A `repeat` path whose text has ink to measure — an
  ornament, `·` or `~` — holds a whole number of glyphs: as many as
  bring every gap between two inks, box to box, nearest the gap its font
  sets them at on a line plus its `spacing`, the difference spread
  evenly over all of them. The gaps are the same whichever way the path
  runs, so a wide glyph steps further along a level stretch than down a
  steep one. Two glyphs whose inks the font sets touching keep [a
  beat](./schema.md#marks-that-touch) instead: a level path of `─` is a
  line, a steep one a ladder. The gaps at its two ends are among them,
  each measured from its end glyph's ink to the nearest ink of the
  node's rings, or to its rectangle: the end glyph moves back past the
  side's midpoint, or on, to keep it. Over a wide hole in a ring it goes
  in no further than to stand centered on the line through the middles of
  the largest beads of the outermost drawn ring — the tallest's along its
  top and bottom, the widest's along its sides — and so sits in the ring
  as one more of its beads. The ring does not yield: its beats stay where
  they are. Of a ring of letters that line is the one its letters' middles
  run on. Into the rectangle of a node that draws no ring it never goes.
  As a node is dragged, the end of a path moves with the drag; only the
  trail of a far one, which slides along the ring, may
  step once from a bead to the ring's line, and back (#386, ruling
  V1-B49.4). Round a tight bend, at a sharp corner or where a path folds
  back on itself, a gap between two inks may differ from the rest;
  the glyphs then lie as evenly as was found. A `repeat` path whose text
  holds a letter holds [whole words](./schema.md#rings-of-letters),
  their letters evenly apart, a space's air left at either end (a long word
  is torn where the line would stand half bare without it); at an
  end where the path is held out they begin where the hold ends, as many
  whole words as fit after it. Any other path is walked by its fit mode
  from its start to its end; beside a line of words, from where its hold
  ends to where the hold at its other end begins, so a `spread` or a
  `fit` fills what is left between the two.
- **Behind a node.** A node's contents take priority over every path
  that does not end at it. A glyph of a path's body or caps is not drawn
  where its box — its ink where its ink was read, and otherwise its
  advance by the line height: a text path's glyphs, and those of a path
  whose placement rescaled or filled its run — grown by the path's own
  gap meets the node's *region*, in two parts: the box round its
  sections' glyphs (each its advance by its line's height, and no glyph
  of whitespace), a rectangle; and the box round its rings' inks, shaped
  by its `shape` (an ellipse's is the ellipse in that box). Not its
  drawn rectangle: a box wider than its text, or a `min_size`, hides
  nothing past the text, and a node that draws nothing hides nothing. So
  a path shown on either side of a node stops at least one gap short of
  it — a gap, and up to one step more where the next glyph falls inside
  — as it stops short of its own frames. A glyph is drawn whole or not
  at all, never clipped. The path's own two nodes never hide it. A node
  hides a path only if it is drawn wherever the path is: a node at
  opacity 0, or whose zoom window does not hold the path's, hides
  nothing of it. A path whose two nodes both lie inside another node's
  ringed region — a ringed container drawn round them — is hidden whole.
  Hiding changes nothing in the document: the glyphs are drawn again
  when the node moves off the path. A path's label is hidden whole —
  never cut, nor slid along the path — where the box round its text
  meets the region of a node the path does not end at, drawn wherever
  the label is. A path's own label, drawn, wins over its line as a
  node's text does: the path's glyphs whose
  boxes, grown by its gap, meet the box round the label's text are not
  drawn, so the path stops at least one gap short of its label on each
  side and carries on past it. A cap is hidden as the body is: a label
  at the path's end hides the arrow under it. A label hidden behind
  another node hides nothing of its path. A `repeat` line of words is not
  cut by a label at all: its text opens for one between two words
  ([labels](#labels-on-words)), and stays open for a label another node
  hides.

**Caps** are the last glyphs of their line (ruling V1-B49.5), at its
start (`cap_start`) and its end (`cap_end`), of a connector and a link
alike. A cap stands where the path's end glyph would stand without it, by
its own ink: it goes in until that keeps the path's gap to the nearest
ink of the node's rings, or until its center stands on the outermost
ring's own line, whichever comes first; at a node that draws no ring it
keeps the gap to the rectangle. The body ends at it: between the two lies
the gap that lies between the body's own glyphs, so `·` and `│` run up to
the arrow's back and `✦` stands a step off, and no glyph of the body
lies over the cap or past it. A body of another fit is laid between its
caps, its `spacing` off them. Where paths share a side, their caps are
held out to stand clear of each other as their end glyphs are. Lines side
by side, and lines that cross, run by their bodies: how far apart they
keep and how they wind about each other is the same with caps and
without, and so is an end at which none of them has one. Only where one
has a cap do they open, by as much as it needs beside its neighbors and
no more: all of them together, each by one even bend over thirty times
the length it moves over, or over what length there is; lines that cross,
between their last crossing and the cap. Lines that run that far apart
already do not move. The caps of such a band are held out alike, short of
where its lines first cross. A path too short for a body keeps its caps; on one
too short for two, each is centered on its own end of the path. A cap is
drawn as written, never turned.

**A label on a path** centers at `t`, a fraction of the path's length
(held to `0..1`), moved `offset` along the path's normal there — positive
to the left of the direction of travel, so above a path running right —
its lines centered. With no `t` it stands at the middle; the labels
without one of lines side by side stand one after another along the band,
in the order of its lines, evenly about its middle and only as far apart
as leaves half a line's height of air between them, and where the lines
cross, each in an eye and not on a crossing. The glyphs of every line of
the band stop short of such a label, as its own line's do.

<a id="labels-on-words"></a>

**A label on a line of words** (a `repeat` line whose text is letters) opens
the text between two of its words, as a crossing does, whether the line
crosses another or not, and so does the label of a line beside it that
reaches into its words. No word is cut and none left out: the text goes on
after the label with its next word. Between the label's letters and the word
on each side lies air about the height of a letter, half the text's size, or
a little more, about as much on both. The words are set so that they fill
the line to both its ends; where that would leave more air on one side of
the label than on the other, the only label of a line, or of lines side by
side that do not cross, moves along the line to the middle of its opening,
less than the length of a word. A label with a `t` keeps its place, and so
does each of several labels in a band: there the words come up to the label
from both sides, and what is left over goes to the ends of the line. In an
eye too short for a word on each side of its middle, a label with no `t`
stands at one end of the eye, with the words on its other side.

**A far line** is drawn at each of its two nodes as a voice: a trail,
the words past it, and the line's label beside it.

*Which way its trail is read.* Its letters as those of the line would be
there, were it drawn whole along its path
([readable path text](./schema.md#readable-path-text)): where the trail goes
level for two letters, from left to right, or from right to left in a
text read so; where it climbs or falls, along with the line, or, for a
line nowhere level, from its top to its bottom. A trail that turns
within itself keeps the one reading of its level part. In a text read
from right to left, [words of the other
direction](./schema.md#right-to-left-path-text) are read downward with
the rest where the whole trail goes further up or down than across. The
size and the dimness of a beat follow how many lie between it and the
node, never its place in the text.

*Where it starts.* With the anchor there `auto`, at the place on the
node's outline nearest to the straight way to the other node, so it
faces that node, on whatever side of its own; with an anchor set, on
that side, where the line would leave it alone. Its first beat stands as
clear of the node's rings as a line's end does, and the trail runs from
there toward the other node.

*What fits.* The two ends of one line are judged as they lie before they
give way to anything, by how far each reaches on the way between where
the two start. Where less than one and a half times the line's size
would stay between them:

1. both trails have fewer beats, as many the one as the other, down to
   five;
2. then the label is drawn at the source alone;
3. then both go without their words, and the trails have as many beats
   again as the room lets them, down to one.

Where not one beat of each leaves that much, the two share one mark: the
line's first beat, midway between where the two start, with the line's
label. What stays past that air is halved between the two ends, and no
voice gives way to where it would reach further, so the two never meet.

*What it gives way to.* A voice takes the nearest place to its own that
is clear, of a fixed set: shifted along the outline by up to 8 steps
either way — a quarter of the way round it at most, or, with its anchor
set, as far as its side goes — and turned from its way by up to 12 steps
of 6 degrees either way. Clear is:

- its trail, its words and its label, of the node itself, of the lines
  drawn along their paths that leave it, and of the voices placed before
  it round the node, a text by at least the air between the line's own
  glyphs;
- its words and its label, of every other node, rings included, and its
  trail, for the name past it would stand alone;
- its trail, its words and its label, of those of the voices at other
  nodes that stay where they are, by the same air, as "Two voices at
  different nodes" below says;
- its words and its label, of every line drawn along its path, wherever
  its ends are: of its glyphs and its label, and of the way between two
  glyphs up to eight of the line's sizes apart, for words with a line
  through them read as struck out. A place that keeps half the size of
  its letters of air from every line comes before one a line runs close
  by. No line bends for a voice;
- its trail, of every line of a fan, one that leaves a side of a node
  together with others. A line on its own it may cross between two of
  its glyphs.

Crossing a line of a fan counts for more than any shift or turn: a voice
goes further round, or off at a steeper angle, before it goes through.
Where no place is clear, it takes the one that meets the least of the
first three, and of those the one with the fewest texts a line runs
through and the fewest beats on a fan's line: words cross a line before
they touch a node or another voice's words, and are not left out for
either.

*Two voices at different nodes.* Every voice first takes its place as if
there were none at any other node. Where two at different nodes then come
too near each other, trail, words and label alike, one stays and the
other looks again. The one that starts nearer the middle of the other's
place stays, for the other runs over where it starts; of two as near, the
one further left, then the one higher. The one that looks again keeps
clear of every voice at another node that stays, and its trail then
crosses no line drawn along its path, not even between two glyphs, where
it has the choice; nor does it take a place that another voice has given
up. A voice that stands next to one that gives way may so keep its own:
in a row of voices each over the next, every other one stays. Two that
both gave way may meet where they went, and of those one gives way once
more. So which one moves does not hang on the order of the nodes in the
file, and a voice that moves may make some near it move in turn, and
none far along: both steps are taken a fixed number of times. Where no
place is left, trails may cross between their beats. A voice with more
than 256 others near it stays.

The voices round one node try 4,096 places between them at most, past
the first of each (one less for every 128 boxes a place is held
against past 4,096 of the voices placed before it and 16,384 of all else
drawn there): those after that, in their order round the node, keep to
their own way, and what they draw may overlap. To come clear of lines
they try another 4,096 at most, fewer where many lines run through the
places they try (one less for every 64 of the boxes that hold a line
there): after that they lie over what lines there are.

## How

- **Opacity** multiplies down the tree: a node's runs are drawn at its
  own `opacity` times every ancestor's. A connector is its node's; a
  link — its body, caps and label, at both its ends when it is far — is
  its source node's.
- **Zoom windows** are evaluated when drawing, never by projection:
  sections and rings render in their node's `zoom`; a connector, a link
  and their caps and labels in the path's own `zoom`.
- **Colors** are each glyph's own, resolved by the style chain
  ([schema](./schema.md)); nothing is filled.
