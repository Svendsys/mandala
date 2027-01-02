# Mandala

Mandala is a Rust mindmap application built on
[wgpu](https://wgpu.rs/) and
[cosmic-text](https://github.com/pop-os/cosmic-text), using the
**Baumhard** glyph-animation library under
[`lib/baumhard/`](lib/baumhard/). It runs on both native desktop and
as a WebAssembly build. `.mandala.json` files load and render as
interactive canvases where every visual element — text, borders,
connection paths — is laid out as positioned font glyphs.

## What it looks like

![In the beginning: a mind map of the seven days of creation. The center is ringed by Genesis 1:3 in English and Genesis 1:1 in Hebrew, and seven lines made of the words "the first day" to "the seventh day" lead to the light, the firmament, the green herb, the great lights, every winged fowl, every living thing, and "and he rested"](docs/images/demo-genesis.png)

*The seven days of Genesis. The lines are made of words, and the center
wears two rings of scripture: Genesis 1:3 (King James Version), and
Genesis 1:1 in Hebrew, which runs from right to left.*

![From Terah to David: a family tree through Abraham, Isaac and Jacob to Judah, Boaz and David, who is ringed by Psalm 23 in English and Hebrew](docs/images/demo-family.png)

*From Terah to David. A marriage joins two far ends of the family, so its
line fades out into a name: "Rachel" beside Jacob, "Jacob" beside
Rachel. Around David: the opening of Psalm 23, in English and in Hebrew.*

![The Orchard house: a mind map of a house, those who lived there, its rooms, its garden, the year, and what was hidden, with eight links that fade into the name of the place they lead to](docs/images/demo-orchard.png)

*The Orchard house. Every branch has a border and a color of its own, and
the fading lines tie them together: the clockmaker to the study, a brass
key to the cellar, a name in the bark to the pear tree.*

![Heaven, earth, Jacob and dust at the corners of a frame made of verses that cross each other: Psalm 19:1 between heaven and earth, Genesis 28:14 as a plait of three lines between Jacob and dust, and chains of stars and dots down both sides. In the middle the sower and the reaper are joined by John 4:36 in the shape of an infinity sign](docs/images/demo-cords.png)

*Lines between the same two nodes flow side by side, and cross where the
map asks them to. Heaven and earth: Psalm 19:1. The sower and the reaper:
John 4:36. Jacob and the dust of the earth: Genesis 28:14 (King James
Version).*

![Three braids: "a threefold cord", "is not quickly broken" and "two are better than one" plaited between the words two and one, a braid of three rows of dots between "these three" and "are one", and a braid of four rows of dots between "the four" and "winds"](docs/images/demo-braids.png)

*Three lines or more are braided. "Two are better than one ... and a
threefold cord is not quickly broken": Ecclesiastes 4:9 and 4:12.*

![An animation of the color wheel: a mandala of leaves and stars in every color, ringed by letters of several scripts, opens beside the node "In the beginning". The rings of scripture around the node brighten from gray to white, turn violet, blue and green with the pointer, and stay gold when the wheel closes](docs/images/demo-wheel.gif)

*The color wheel is a mandala too. What it colors changes as the pointer
moves, and the rest of the map dims meanwhile: here, "Let there be
light".*

Every mark in these images is a font glyph: the words, the borders, and
the lines between them. Glyphs are never rotated. Curves are made by
placing upright glyphs along a path, the way ASCII art makes them, and a
text that runs around a node still reads forward: the first line goes
over the top and down one side, the second down the other side and along
the bottom.

All of these come from the app: screenshots, and one recording. The
pictures' maps are in [`maps/demos/`](maps/demos/):
[Genesis](maps/demos/genesis.mandala.json),
[the family](maps/demos/family.mandala.json),
[the Orchard house](maps/demos/orchard.mandala.json),
[the lines side by side](maps/demos/cords.mandala.json) and
[the braids](maps/demos/braids.mandala.json).
Beside them lies [Mandala itself](maps/demos/mandala.mandala.json), its
own source code drawn by `maptool from-source`.

Four earlier studies for the same look:

| | |
| --- | --- |
| ![Ecclesiastes 3 as a mind map: "To every thing there is a season" at the center, framed by "and a time to every purpose under the heaven", with six child nodes joined by glyph connectors](docs/images/demo-ecclesiastes.png)<br>*Ecclesiastes 3:1–8 (King James Version)* | ![William Blake's Auguries of Innocence following an ellipse, with Psalm 19:1 on an inner ring](docs/images/demo-blake.png)<br>*William Blake, "Auguries of Innocence", with Psalm 19:1 on the inner ring* |
| ![Emily Dickinson's "Hope" is the thing with feathers, the letters of "feathers" drifting up and fading](docs/images/demo-dickinson.png)<br>*Emily Dickinson, "'Hope' is the thing with feathers": one frame of an animation, drawn by hand because maps cannot spell it yet* | ![Text around a rounded rectangle and an ellipse, joined by a curved line, with emoji markers at full and half opacity](docs/images/demo-frames.png)<br>*Text around two shapes, with emoji at full and half opacity* |

## What..?

A few years ago I decided to start developing a "next-gen ascii art" game engine (Baumhard, under lib/baumhard). 
I would then use that engine to develop a game, but I eventually scrapped the idea. 
Then in 2026 I was studying the Old Testament for fun, and I started mapping out the family tree in my favorite 
mind-mapping app. Eventually the tree became too big for the app, and I couldn't find any good open source replacement.

So I figured that maybe I can use Claude Code to build a mind-mapping tool based on Baumhard, and so here we are.
My time and resources are quite limited these days so things do take time, but I have a crystal clear vision and I will
certainly make it happen.

My plan is to use the foundation I laid out in Baumhard to create a fully **animatable mind-map**. 

Very much still learning how to optimally work with Claude Code. I'm working on exposing an LLM-friendly
IPC interface so that I can give Claude a better feedback loop.

## Animatable mind-map

I find visual graphs to be one of the most powerful ways that you can present information. Flow-charts, relational trees, 
file systems, decision-trees, it's everywhere. Typical mind-mapping apps are very static, I want to take it one step further
and create a tool that allows users to embed scripts and animations within the map. Then, although you can obviously use it just like a normal mind-mapping tool, you have the option to create something more interactable. For example embedding different color themes, different layouts, sequential mutation of the map, and so forth. 

So the codebase right now contains a lot of unconnected dots that will start to make sense as development continues. 


## Quickstart

```sh
./test.sh                              # full test suite + wasm32 type-check
./build.sh                             # release build (native + wasm)
./run.sh maps/testament.mandala.json   # native + trunk serve in parallel
```

For one-off iteration:

```sh
cargo run -- maps/testament.mandala.json   # native only
trunk serve                                 # WASM only (loads via ?map=…)
```

## Driving the app from a terminal

A running instance can be driven, inspected and screenshotted over a local
socket (native, Unix; protocol in [`format/ipc.md`](format/ipc.md)).
`mandalactl` is the command-line client for it: one invocation is one command,
with typed arguments, a deadline on every wait, and an exit code that says
whether the app answered.

```sh
cargo build --release -p mandalactl          # target/release/mandalactl

# 1. launch the app with IPC on (the socket is owner-only)
./target/release/mandala maps/testament.mandala.json --ipc "$XDG_RUNTIME_DIR/mandala.sock"

# 2. from another shell
export MANDALA_IPC="$XDG_RUNTIME_DIR/mandala.sock"
mandalactl ping                                  # now_ms: 4100.5
mandalactl scene.find_text Introduction          # where is it, on screen or not?
mandalactl input.click_node 2                    # act on the node
mandalactl capture.screenshot after.png fit=true width=1920 height=1080
mandalactl query.selection --json                # the reply envelope, as received
```

Output is `path: value` lines, one per field (`--json` prints the reply as the
app wrote it). Exit codes: `0` the app answered, `1` it said no (code and
message on stderr) or `mandalactl` refused its own part of the command (a file
it would not write), `2` it could not be reached or the request did not go out
whole (not running, busy, wrong protocol: nothing ran), `3` a bad command
line, `4` the request was sent and the invocation did not complete (no reply,
or the wait failed): it may have run, so read the app's state before repeating
it. With an app that serves `clock.wait`, `--wait-settled` on a command that
changes the app returns only once the result is rendered. Relative `path=` /
`to_file=` arguments are made absolute against the current directory.
`mandalactl --help` lists every command with a copy-pasteable example,
`mandalactl describe` lists what the connected app serves, and
`mandalactl raw -` takes a request frame on stdin for anything the argument
spelling cannot say.

The whole loop for an agent — launching (including on a headless Linux box
under Xvfb), inspecting, acting, screenshotting with the geometry sidecar,
tearing down, and what each failure means — is the `mandala-drive` skill,
[`.claude/skills/mandala-drive/SKILL.md`](.claude/skills/mandala-drive/SKILL.md).
[`scripts/ipc_smoke.sh`](scripts/ipc_smoke.sh) runs it end to end: launch,
ping, screenshot, check the PNGs and sidecars, tear down.

To show a *behavior* rather than a state — an animation, a zoom, what a click
does — the `mandala-record` skill,
[`.claude/skills/mandala-record/SKILL.md`](.claude/skills/mandala-record/SKILL.md),
turns the same loop into a short captioned GIF for a human to review;
[`scripts/record_demo.sh`](scripts/record_demo.sh) makes it in one command.

## Where to read next

| Document                                        | What it covers                                                            |
| ----------------------------------------------- | ------------------------------------------------------------------------- |
| [`CLAUDE.md`](CLAUDE.md)                        | Special instructions for Claude                                           |
| [`CONCEPTS.md`](CONCEPTS.md)                    | Conceptual building-blocks (`GlyphArea`, `MutatorTree`, `Channel`, ...)   |
| [`CODE_CONVENTIONS.md`](CODE_CONVENTIONS.md)    | Workspace-wide coding conventions and philosophy (mandatory)              |
| [`lib/baumhard/CONVENTIONS.md`](lib/baumhard/CONVENTIONS.md) | Crate-local rules for Baumhard (mutation-not-rebuild, arena, ...)        |
| [`TEST_CONVENTIONS.md`](TEST_CONVENTIONS.md)    | Testing philosophy + the `do_*()` benchmark-reuse pattern                 |
| [`format/`](format/)                            | The file format specs; start with `format/schema.md` (`.mandala.json`) |

## Repository layout

- [`src/application/`](src/application/) — the app shell (event loop,
  document state, rendering pipeline, input handling).
- [`lib/baumhard/`](lib/baumhard/) — the document and its one writer,
  the `.mandala.json` loader and saver, the projector and its glyph
  layers. Most interesting logic lives here.
- [`crates/maptool/`](crates/maptool/) — CLI for `.mandala.json` files,
  a client of the document: `show`, `grep`, `export`, `verify`,
  `apply` and `from-source`, which draws a repository as a map
  (`maptool --help`).
- [`crates/mandalactl/`](crates/mandalactl/) — CLI client for a running
  app's `--ipc` socket (see "Driving the app from a terminal").
- [`lib/guarded_file/`](lib/guarded_file/) — the one writer of a file at
  a path someone else named: atomic, never through a symlink, never over
  a file unasked. The app, `maptool` and `mandalactl` all write through it.
- [`lib/mandala_derive/`](lib/mandala_derive/) — proc-macro support.

## License

MPL-2.0 — see per-file SPDX identifiers. The bundled fonts under
[`lib/baumhard/src/font/fonts/`](lib/baumhard/src/font/fonts/) keep
their own licenses, recorded beside each face (`info.txt`, `misc/`).
`./build.sh` copies those texts into `font-licenses/`, beside the native
binary and in `dist/`; hand them on with the app.
