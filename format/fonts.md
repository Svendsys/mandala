# Fonts

Mandala bundles every font it ships with, so the binary renders any
saved map without external assets: the same faces on native and in the
browser (CODE_CONVENTIONS §4), and a map that looks the same wherever
it is opened.

The font system (`baumhard::font::fonts`' `FONT_SYSTEM`) is built from
the compiled faces first. On native it then loads the host's installed
fonts, after every compiled face, and drops any that bears a compiled
family's name (below); the browser has none to load. The host's locale
and cosmic-text's per-platform fallback lists are not read. So text in
the default family, and text a map pins to a compiled family, are drawn
in the same faces on a machine with a hundred families installed, in a
container with none, and in the browser, wherever the compiled faces
hold the characters (#228). The host's fonts serve what no compiled
face holds, are offered by `font list`, the console's completion and
IPC's `query.fonts`, and a map may name one
([Installed families](#installed-families), #329).

## The default face

Text that pins no family — an `AppFont::Any` span, a section that sets
no `font`, every edge label, the connector's `·` — is drawn in the
**default face**: **Inter** 4.1, the variable face (`Inter Variable`,
`lib/baumhard/src/font/fonts/inter-font/`, `fallback::DEFAULT_FACE`).
cosmic-text resolves an unpinned span through its generic families
(`Family::SansSerif` for `Attrs::new()`, which every path asks for), and
the font system names the default face for all of them, so a host's
fonts never answer for the default family.

Until #228 those generic names were cosmic-text's own, "Open Sans" and
"Noto Sans Mono", which no compiled face bears. On a Linux desktop the
text reached the host's DejaVu Sans through the fallback; in the
browser, or on a host with no fonts, it was drawn in a decorative face
(`212Keyboard`, `Skullphabet`) or as `.notdef` boxes, and the
connector's `·` drew nothing.

Why Inter:

| | |
|---|---|
| License | SIL Open Font License 1.1, no Reserved Font Name (`misc/LICENSE.txt`) — the license of most compiled faces |
| Size | 879,708 bytes, one file, unmodified from the 4.1 release (`info.txt` records its SHA-256) |
| Weights | a `wght` axis from 100 to 900: every weight a map can ask for is drawn at that weight, none snapped or synthesized |
| Italic | none compiled in: an italic span is the upright face skewed 14° by cosmic-text, as it was in DejaVu Sans on a desktop that had no oblique face |
| Coverage | Latin with its extensions, Greek, Cyrillic, and the punctuation, arrows (`→`), math (`≥ ×`) and geometric shapes (`◆ ◇`) the maps and the app's own text draw |

The alternatives weighed: DejaVu Sans covers everything above and is
what a Linux desktop drew before, but it ships as static faces (a
regular and a bold, 1.47 MB together) under the Bitstream Vera license;
Noto Sans's variable face is 2.0 MB and lacks the arrows and geometric
shapes; Open Sans's spans only 300 to 800 and lacks them too; Source
Sans 3 lacks `◇`. None of them draws the box-drawing characters but
DejaVu Sans, so those are in `Mandala Ornaments` (below).

A map may also pin `Inter Variable` by name, like any compiled family.

## Where a map names a font

A span's `font` names a family ([`schema.md`](./schema.md)); a span
without one inherits its element's, and so on up to the map's defaults.
The loader reads each name once (`baumhard::document::format::font`):

- a name a compiled face bears is that face, the build-time `AppFont`
  (`FontRef::Compiled`), compared byte for byte, case included — one of
  [the compiled families](#the-compiled-families), which load and draw
  the same on every target;
- any other name is an **installed family**, held by its name
  (`FontRef::Installed`), whether or not the machine reading the map has
  it ([Installed families](#installed-families)).

A name that cannot be a family is refused: an empty one
(`LoadErrorKind::EmptyName`), one with a control or bidi character
(`NameNotPrintable`), the rule every name in a map follows, and one
longer than **256 bytes** (`FontFamilyTooLong`,
`document::bounds::MAX_FONT_FAMILY_BYTES`): a family name in a font's
name table is a few dozen bytes, so a longer one names nothing anything
installs. A map whose every `font` names a compiled family reads, and
draws, exactly as before #329. A span that names none is drawn in the
default face, which the file need not name.

## The compiled families

These are the compiled families, spelled as the face's name table
spells them: a map that names one is drawn in it on every target.
`font::tests::fonts_tests::test_format_fonts_lists_exactly_the_compiled_families`
holds this list to the loader's own rule both ways, and
`test_every_compiled_face_has_a_family_a_map_can_name` holds every
compiled face to having one of them, so a face cannot be compiled in
that no span can be pinned to.

- `212 Keyboard`
- `2Peas Heart's Delight`
- `a Apple Tea`
- `a Arigatou Gozaimasu`
- `African`
- `Alice in Wonderland`
- `AlphaMusicMan`
- `AlphaSports`
- `Carnivalee Freakshow`
- `Carnivalee Freakshow Demo`
- `Casanova`
- `Chubby Dotty`
- `Critters1DC`
- `Culinary Art`
- `Dense Letters`
- `Distor`
- `Egyptienne Zierinitialien`
- `Evilz`
- `Fabulous Steampunk`
- `Faster One`
- `Flowers3`
- `Galatia SIL`
- `Inter Variable` (the default face)
- `Little City 2000`
- `Mandala Emoji`
- `Mandala Ornaments`
- `Mexican Ornaments`
- `NIGHTCROW`
- `Norse`
- `Noto Sans Devanagari`
- `Noto Sans Egyptian Hieroglyphs`
- `Noto Sans Hebrew`
- `Noto Serif Tibetan`
- `Novem`
- `Perpetrator`
- `picto people`
- `Pinewood`
- `Public Pixel`
- `Razzle Dazzle`
- `RC Rocket`
- `Regal`
- `Scrapbook Chinese`
- `Ships`
- `SilhousTwo`
- `skullphabet`
- `Super Plumber Brothers`
- `Symbols1`
- `Toy Train`
- `Tree Root`
- `X Typewriter`
- `zoefingerabc graffiti`

`Scrapbook Chinese` could not be named until #355. The face as published
has no PostScript name, which the font system's loader requires, so it
was compiled in but never loaded, and every launch logged a `WARN` for
it. The compiled face is the published one with a PostScript name
added, on both of its name platforms, by
`scripts/scrapbook_chinese_font.sh`, which rebuilds it byte for byte
(its `info.txt` records both files). It is a symbol font: its glyphs,
decorative characters in the manner of Chinese script and not a Chinese
text face, are drawn for every printable character of U+0020–U+00FF,
which the shaper reads at U+F020–U+F0FF in its character map. It also
maps 24 C1 control code points (U+0082–U+008C, U+0091–U+009C, U+009F),
which text that does not pin it never reaches: `Razzle Dazzle` maps all
of U+0080–U+009F and comes before it in the last pass. What that pass
newly meets in it is the private-use code points it lists at
U+F020–U+F0FF, all but U+F034–U+F068, where `NIGHTCROW` comes first. No
map, built-in style or chrome glyph uses either range.

## Installed families

A map may name a font family installed on the machine it was made on
(#329), by the name its faces bear: `"font": "DejaVu Serif"`. The file
holds the name, and the map loads wherever it is opened, whether or not
that machine has the family.

- **Where the machine has it**, its text is drawn in its faces, pinned
  as a compiled family is: at the nearest weight they have
  ([below](#weight-within-a-pinned-family)), a character none of them
  holds falling back as any span's does.
- **Where the machine lacks it** — a *missing* family — its text is
  drawn in the **stand-in**, the default face, `Inter Variable`, at the
  span's own weight and slant, until the user decides. The app says so:
  the status line names the missing families, and on native the console
  opens over the map with the report (which families, how many elements
  name each) and a pre-filled `font replace "<family>" ` line whose
  completion offers every family a map can name, in the font-picker
  form: each family's name in the console's face, followed by a sample
  `Aa` in the family's own face where a compiled face of it maps those
  letters. A face that does not (a symbol or script face) and an
  installed family show their name alone. The prompt holds nothing: the
  map is loaded and drawn behind it, and Escape closes it as it closes any
  console line. IPC's `query.fonts` gives the same report
  ([`ipc.md`](./ipc.md)), and `maptool verify` warns of each missing
  family.
- **Two ways out.** *Install the font*: the app reads the host's
  installed fonts again each time a map that lacks one is opened after
  launch (at launch the font system has just read them), and on
  `font rescan` (the `RescanFonts` Action) whatever the map lacks. After
  it, the app draws every map as a launch would now: a font installed
  since is found, one uninstalled since is gone and a map that names it
  lacks it, and one replaced by another version is drawn in the new one.
  A font whose file could not be read when it was wanted, its directory
  moved away or its volume not mounted, is drawn after the first rescan
  that can read it. A file that a rescan lists and cannot read tells it
  nothing, so a font the app has stays as it was, neither updated nor
  removed, until a rescan can read the file. A file that was only touched
  counts as another version, since telling the two apart would need the
  content of every font at every launch. `font rescan` says which families
  it found, updated and removed. The text laid again is the text that names
  one of them, and the text with a character that neither the face it names
  nor the [fallback](#fallback) list holds, which may be drawn in another
  installed face now; the rest stays as it is, and the map itself is not
  changed.
  *Pick a replacement*: `font replace "<family>" <font>` (the
  `ReplaceFontFamily` Action, which IPC's `act.action` reaches on both
  targets) rewrites every reference the map's tree makes to the family —
  each element that names it in its own style, and the defaults — to the
  replacement, a compiled family or another installed one, as **one
  undoable edit**.
- **An installed font file must not be written over while the app runs.**
  The app maps font files into memory, as cosmic-text does, rather than
  copying them: the files of the installed fonts it draws in for as long as
  it draws in them, and every installed font's for a moment at each scan of
  the host, at launch and at every rescan. A program that opens such a file
  and writes it anew, `cp new.ttf installed.ttf` for one, cuts it short
  first, and an app that reads from it then is ended by the operating
  system. So a font must not be copied over while a rescan runs, whether or
  not a map draws in it. Installing by rename is safe: the new file is
  written beside the old one and renamed over it, which leaves the old one
  whole for whoever has it open. Package managers install that way, and
  `mv new.ttf installed.ttf` does within one file system. Uninstalling a
  font is safe too.
- **The edits and presentations a map defines** are not rewritten by a
  replacement: a map's definitions do not change while it is open
  (design §5.7). The report lists the ones that name a missing family,
  and one that runs sets that family again, drawn in the stand-in.
- **Saving never drops or rewrites a family the user has not replaced**:
  an installed family is written back by the name it was read with,
  missing or not.
- **Reading a map costs no host font scan.** The loader, the saver and
  the name checks read the compiled faces' names alone, so `maptool show`
  and every other reader of a map pay for the host's fonts only when
  they draw text or ask which installed families the machine lacks —
  and then once per process, plus once per open of a map with a missing
  family and once per `font rescan`.
- **The browser reads no installed font.** Every installed family a map
  names is missing there and drawn in the stand-in; the status line says
  so, and IPC offers the replacement. The Local Font Access API, which
  only some browsers have, behind a permission prompt, is the route to
  parity (CLAUDE.md "Dual-target status").

## Weight within a pinned family

A pinned family is drawn only in its compiled faces — an installed
family in its faces on this machine — at the nearest weight they have
(ruling R30 on #278). A request for a weight the
family's compiled faces lack — `"bold"` on a single-weight face, `300`
on SilhousTwo — is matched within the family as CSS Fonts 4 §5.2
matches `font-weight`, and nothing is synthesized: a weight the family
has is kept; for one from 400 to 500, the lightest heavier weight up
to 500, then the heaviest lighter one, then the lightest above 500; for
one below 400, the heaviest lighter weight, then the lightest heavier;
for one above 500, the lightest heavier, then the heaviest lighter. A
family whose only face is 400 draws every weight at 400. A variable
face has every weight its `wght` axis spans, so `Inter Variable` keeps
the weight asked for.

The reason is the shaper. cosmic-text keeps a pinned family only
through a face of exactly the weight asked for, or a variable face
whose axis spans it, and otherwise draws in another face that has that
weight — before #228 the CI runner's `DejaVuSans-ExtraLight` for
SilhousTwo at 200, now the default face, whose axis spans every weight.
Every shaping path resolves the weight before cosmic-text sees it: a
TextFlow span's style weight (`flow::span_attrs`, and the tab check
that measures with it), and the regular weight the measuring and region
paths ask for (`font::fonts::PinnedFamily::weight_for`). The slant needs
no resolving: the matcher keeps a pinned face whatever its slant. A
character no compiled face of the family holds is still drawn in a
fallback face, as it must be.

**Compiled families are authoritative by name too** (ruling R30.1).
cosmic-text resolves a family by name, and among every face of that
name fontdb picks the best weight and slant: a host's Inter Variable
Italic would take every italic span of default text from the compiled
upright face, and the Noto Sans Hebrew a Debian desktop installs would
answer for the compiled one. So of the host's faces, every one that
bears a compiled family's name is left out
(`shadows_a_compiled_family`), checked before it is added (#329). A pin,
and the default family, then name the compiled faces on every machine.
The host's other families stay.

## Fallback

A character a span's face lacks is drawn in a fallback face. The font
system's fallback is one list, the same on every target
(`baumhard::font::fallback::fallback_families`), tried in this order:

| Family | Holds | Source | License |
|--------|-------|--------|---------|
| `Inter Variable` | the default face (above) | Inter 4.1 | SIL Open Font License 1.1 |
| `Mandala Ornaments` | `∙ ◈ ✦ ❦`; the box-drawing `─ ━ │ ┃ ┄ ┆ ┌ ┐ └ ┘ ┏ ┓ ┗ ┛ ═ ║ ╔ ╗ ╝ ╚ ╭ ╮ ╯ ╰`; the chrome's `❯ ▌ ▏ ▸`; the line ornaments `∼ ⋯` a path's content may name (with `❮ ∽`, the mirrored forms of `❯` and `∼`) | DejaVu Sans 2.37 | Bitstream Vera and Arev; DejaVu's changes public domain |
| `Mandala Emoji` | `🌸` | Noto Color Emoji 2.047 (its color bitmap) | SIL Open Font License 1.1 |
| `Noto Sans Hebrew`, `Noto Sans Devanagari`, `Noto Serif Tibetan`, `Noto Sans Egyptian Hieroglyphs` | their scripts | Noto | SIL Open Font License 1.1 |

Each script face is listed, so it is registered at every weight and met
at the span's own weight, before the last pass (below), where another
face that holds the script could come first: a host face at the span's
weight — FreeSerif Bold for bold Devanagari on a Debian desktop — or
Public Pixel, which holds Hebrew letters.

The two ornament faces hold the ornaments the demo maps draw (sides,
`repeat` rings), the built-in portal end's `◈`, the box-drawing
characters of testament's custom sides and of the maps' directional
rings' corners, and the glyphs of the app's own
chrome: the console's frame, prompt, cursor, gutter and completion
marker, the rubber band's corners and dashes, and the box-drawing glyphs
the frame cycle gives a ring; and the line ornaments `∼ ⋯` a path's
content may name, content being text (D8) —
**and no code point the default face holds** (#228). So a letter, digit,
space or punctuation mark is drawn by a text face, never by an ornament
face, whatever face a span pins: a decorative face that lacks a space or
a `·` gets the default face's. Until #228 `Mandala Ornaments` also held
the space and `+ ~ · ♪`, and the spaces of default text on a desktop
were drawn in it: at the bold weight, 0.03 em narrower than the bold
text face's own (#323).

How it holds:

- **One list, ahead of everything else.** `FONT_SYSTEM` is built with a
  cosmic-text `Fallback` whose common list is the table above and whose
  script lists are empty, so a run of any script, on any target, tries
  the same faces in the same order. cosmic-text's platform lists, which
  differ between Linux, Windows, macOS and the browser and name host
  families, are not consulted. A character none of the listed faces
  holds is looked for in every other face, in the order of
  cosmic-text's `FontMatchKey`: emoji faces first; then nearest the
  span in weight, in stretch and in slant; then lighter, then narrower;
  and only among faces equal in all of those, the compiled faces in the
  order the build lists them, then, on native, the host's in the order
  given [below](#between-installed-faces). So a host face draws a
  character no compiled face holds. A character only an unlisted (decorative) compiled face
  holds can be drawn first by a host face in three ways: by a host
  emoji face, at any weight and slant (`♠ ☺` in Noto Color Emoji on a
  Debian desktop); by a host face of the span's weight where the
  compiled one has another; and, for an italic span, by a host italic
  face (`┌ ░` in Liberation Serif Italic). Every glyph the app, its
  built-in styles and the shipped maps draw is held by a face its span
  names or a listed face, and tests hold all three to that, so none of
  them reaches this pass. One no face holds
  is drawn as the span face's `.notdef` box. Every path asks for one of
  the generic families the default face is named for, never
  `Family::Monospace`, on which cosmic-text tries every monospaced face
  before the list.
- **At every weight.** cosmic-text matches a fallback family only at the
  exact weight a span asks for, or within a variable face's axis. The
  default face's axis spans every weight; each static fallback face is
  registered at every CSS weight from 100 to 900 instead: the same
  outlines under each, no weight synthesized, as a single-weight family
  draws every weight at its own (R30). The slant needs no registering,
  since the matcher does not filter on it: an italic span's glyph is
  drawn by the upright face, which cosmic-text skews by 14°
  (`FAKE_ITALIC`).
- **A span's own face first.** A pinned family that holds an ornament
  draws it in its own design, and text that pins no family draws what
  the default face holds — `♪`, say — in the default face.

**Extending it.** Add the code point to `ORNAMENTS` (or `EMOJI`) in
`scripts/ornament_fonts.sh`, run it (it checks its sources' SHA-256 and
the pinned fontTools version, and writes the faces byte for byte), and
add it to the list `font/tests/ornament_tests.rs` holds the faces, the
script and the built-in styles to. A glyph of the app's own chrome
belongs in a named constant, which
`renderer::tests::test_every_chrome_glyph_is_drawn_by_the_default_or_an_ornament_face`
holds to the default face or `Mandala Ornaments`. A code point the
default face holds is not added: the default face draws it, and the
test that holds the ornament faces apart from it refuses it. The two
licenses cannot share one font file, which is why there are two ornament
faces. Each face's `info.txt` and `misc/` record its source and license.

### Between installed faces

Two installed faces that the shaper finds equal in all it compares are
told apart by what the faces themselves say, in this order (V1-B54, #402):

1. the family name, then the PostScript name, each by its code points;
2. the newest font revision (`head.fontRevision`) first;
3. the place in a font collection;
4. the font file: the shorter first, then by its bytes.

A face whose file cannot be read comes after the others of its names, until
a rescan can read it; one that was ranked before keeps its place among them
as long as none of them is new. Two that tie in all of that are one face
installed twice, and draw alike. So no tie is left to where a font file is,
what it is called, or when it was found: a machine with the same fonts
installed draws every character in the same face, at every launch and after
every `font rescan`. The same order decides between two installed faces of
one family that a span names and that match it equally well, as two
versions of a font installed side by side do. Until #402 the face loaded
first was taken, which is the order the font directories list their files
in.

It is the last thing compared, so it moves no compiled face and nothing in
the fallback list. The browser reads no installed font, so there is nothing
there for it to decide.

## What no compiled face draws

A character outside every compiled face is drawn on native in a host
face that holds it — the scripts no compiled face writes (Arabic,
Armenian, Georgian, Thai and the other scripts of South and Southeast
Asia but Devanagari and Tibetan, Chinese, Japanese and Korean) and every
emoji but `🌸` — and as a `.notdef` box where none does, and in the
browser, which has no host faces. A script or symbol is drawn the same
everywhere by compiling a face for it in.

## Console

`font family=<name>` sets the face of every selected element, on the
document's one writer, and takes exactly the names a map's `font` key
takes: a compiled family, or an installed one, present or not. When the
cursor sits on the value of `font family=`, the popup shows every
loaded family whose name starts with the typed prefix
(case-insensitive), each candidate row pre-shaped in that very face where
the face maps every character of its name (a symbol face that does not,
and an installed family, are drawn in the console's default face), and
an installed one hinted `installed`; `font list` prints every loaded
family, the host's included on native, an installed one marked
`(installed)`. `font replace <family> <font>`, and `font rescan` once a
font has been installed or removed, are the missing-font prompt's two ways
out ([Installed families](#installed-families)); the first slot of `font
replace` completes the installed families the map names, hinted
`missing` or `installed`. A `console_font` that names no compiled family
is drawn in the default face, with a `warn!` when it names no loaded
family at all.
