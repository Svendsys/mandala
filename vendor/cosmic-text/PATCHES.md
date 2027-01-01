# cosmic-text 0.19.0, as Mandala patches it

This directory is [cosmic-text](https://github.com/pop-os/cosmic-text)
0.19.0 as it is published on crates.io: its normalized `Cargo.toml`,
`src/`, `README.md` and its two license files. It is not Mandala's code.
It keeps its own license, **MIT OR Apache-2.0** (`LICENSE-MIT`,
`LICENSE-APACHE`). The repository's MPL-2.0 header script
(`scripts/add_license_headers.sh`) skips `vendor/` for that reason.

The root manifest's `[patch.crates-io]` points every
`cosmic-text = "0.19.0"` in the build here: baumhard's and glyphon's, so
there is one copy of its types. `fuzz/Cargo.toml` carries the same entry,
and the wasm32 probe (`lib/baumhard/tests/wasm_font_lock.rs`) writes its
entry from the root's. `baumhard::util::manifests` holds every patch to a
rule: the version the members ask for, from a path inside the repository,
in every workspace that builds baumhard.

It is patched because of V1-B14 (#304). One 262 KB span took 596 s to
project (#243). The cost was cosmic-text's font fallback, and 0.19.0 is
its latest release. And because of V1-B54 (#402): which of two installed
faces that match alike draws a character was decided by the order they
were loaded in. And because of V1-B62 (#424): a line of many short spans
was read whole for each of its words. And because of V1-B76 (#456):
text in letters no loaded font has was shaped in every font, so a map of
it could hold the app up for seconds, and it was not seen at all in a font
whose `.notdef` draws nothing (V1-B76.6).

**Provenance.** The published crate is `cosmic-text-0.19.0.crate`, with
sha256 `be17b688510d934ce13f48a2beba700e11583e281e0fda99c22bb256a14eda73`:
the checksum the lockfile recorded for it from crates.io until this patch
replaced the registry source with a path, which has none.
`scripts/check_vendored_cosmic_text.sh` fetches the crate, checks that
sha256, applies `mandala.patch`, and compares the result with this
directory file for file. It then runs cosmic-text's whole own test
suite, which is not vendored, against the patched `src/`, with `LANG`
set to `en_US.UTF-8` where the caller has none, since
`test_fonts_load_time` reads the host locale. CI runs it as the
`vendored-cosmic-text` job (`.github/workflows/test.yml`). It needs the
network, so `./test.sh` does not run it.

## What differs from 0.19.0

All of it is in **`mandala.patch`**, a unified diff against the published
crate that applies with `patch -p1` in a copy of it. That this directory
is exactly the published crate plus the patch, and nothing else, is held
by the provenance script above, in CI. Offline, in `./test.sh`,
`util::manifests::tests::test_the_vendored_patch_is_the_one_listed`
holds less, since the published crate is not in the repository. It
checks that every line the patch adds is in its file, in order; that
every file the patch changes is marked `MANDALA PATCH` and listed below;
that no marked file is left out of the patch; and that the license files
are here. It does not see a line the patch removes still being present,
or an unmarked edit to a file the patch does not name. Every changed
place in `src/` is marked `MANDALA PATCH`, and `src/shape.rs`'s module
docs list the changes too.

| File | Change | Why |
|---|---|---|
| `Cargo.toml` | The test and bench targets, their dev-dependencies and `[profile.test]` are removed, and this header is added. | Their files are not vendored. A profile in a non-root package is ignored with a warning. |
| `src/shape.rs` | **Linear fallback merge** (`FallbackMerge`, chosen per round by `merge_round`). It makes the published merge's choices in one walk of the fallback's glyphs and one of the run's. A round whose fallback glyphs are not monotone, or whose run glyphs are not monotone and forward (`well_formed`), is merged by the published algorithm (`reference_round`). | The published merge scans the missing list for each fallback glyph and calls `Vec::remove`/`insert` for each cluster. That is O(run × missing) per fallback face, quadratic in a word the first face lacks. |
| `src/shape.rs` | **A face that cannot add to a run does not shape it** (the loop of `shape_run`, V1-B76, #456). Before a fallback face shapes the run, it is passed over where its character map rules out every cluster still missing, and the loop stops once it is known that no face draws any of them. | The published loop shapes the whole run in every face of the font system, at every shaping of a run that holds a letter no face has (the 35 ms per `.notdef` of #304). `ShapeWork::coverage_probes` counts the questions and `ShapeWork::fallback_faces` the faces taken, passed over or not. |
| `src/coverage.rs` (new), `mod coverage` in `src/lib.rs` | **Which face has which letter** (V1-B76, #456): each face is asked about each letter once, and the answers kept, for at most `MOST_LETTERS` letters, with the font system's shape buffer (`Coverage`); and what a face must have to draw a cluster (`Need`), which allows for what harfrust composes, decomposes, mirrors and replaces. | It rules a face out only where the face's map shows that it draws none of the missing clusters. Where only a shaping can say (a cluster of more than 16 characters, one begun by a character drawn as nothing, a character newer than `swash`'s tables that may be a mark), the face is shaped in as published. So the faces shaped in, their order and the glyphs are the published loop's. That rests on two things: `letters` names what harfrust composes, decomposes, mirrors and replaces, which `baumhard::font::tests::face_coverage_tests` holds case by case, and no font turns the missing glyph into one that draws. |
| `src/notdef.rs` (new), `mod notdef` in `src/lib.rs`, the last line of `shape_run` in `src/shape.rs` | **A letter no face has is seen** (`box_unseen`, V1-B76.6, #456). Where a cluster is still missing after the last face, and the glyph 0 of the face it is left in draws nothing, the glyph 0 of the face the generic families name is laid, at that face's advance: one for each character that is to be seen. A space, a control character, a joiner, a variation selector, another default ignorable and a filler stay as they were shaped. | The published shaper leaves the letter to its first face, and some faces draw nothing there, so the text seems to be gone. The only change of this patch to what is drawn. A box stays glyph 0, so whoever counts the missing letters still finds it. |
| `src/shape.rs` | `override_fake_italic` is `pub(crate)`. | `notdef` lays a glyph of another face, which may have to be slanted. |
| `src/font/mod.rs` | `Font::maps` and `Font::font_ref` (V1-B76, #456): whether a face's character map may have a letter, and the face's tables. | What `coverage` asks a face, and where `notdef` reads the box. |
| `src/shape.rs` | **`ShapeLine::with_sizes_of`**: a shaping with each glyph's metrics read from other attributes. | So that a rescale lays out without shaping (`BufferLine::adopt_shape`). |
| `src/shape.rs` | **Work counters, per thread** (`ShapeWork`, `shape_work`), and **`set_reference_merge`**, which selects the published merge on a thread. | Tests show cost by counting, never by timing, and hold the patch to the published merge glyph for glyph. |
| `src/shape.rs` | **`mandala_test_hooks`** (`#[doc(hidden)]`): one merge round on glyphs a test builds, whether a face is passed over, and how many letters answers are kept for. | Some guards decide cases no shaping makes, so only a built fixture can show a test needs them; and a test that no face is passed over for what it draws has to ask of each face. |
| `src/shape.rs` | **`ShapeWork::last_pass`** (V1-B54, #402): the runs that looked for a glyph past the span's own face and the fallback lists. | A rescan that changes the installed faces can change those runs' glyphs and no others', so the projection lays only the text that made one again. |
| `src/shape.rs` | **A word and a bidi run read the attribute spans they cover** (`covering`, V1-B62, #424), looked up in the line's range map, and **`ShapeWork::attr_spans`** counts them. | The published `ShapeWord::build` reads every span of the line to tell whether an ASCII word is of one style, and `ShapeSpan::build` every span of the line for its decorations, so a line of many short spans cost work in the square of their number. The spans passed over are the ones that do not overlap, so the answers are the published ones. |
| `src/shape.rs` | `ShapeBuffer::forget_faces`. | `set_face_ranks` lets go of the shape plans kept for a face that is gone. |
| `src/buffer_line.rs` | **`BufferLine::adopt_shape`**: take another line's shaping, sizes rewritten, when the text and shaping strategy match. | `Fit` and R27 rescale whole runs at each probe size. Shaping is in units of the em, so only layout needs to run again. |
| `src/font/fallback/mod.rs` | `FontFallbackIter::font_system`. | `coverage` asks the font system's faces between two steps of the iterator. |
| `src/font/fallback/mod.rs` | `FontFallbackIter::past_the_lists`. | What `ShapeWork::last_pass` counts. |
| `src/font/system.rs` | `db_mut`, like `set_face_ranks` and `read_faces_again` below, also clears the shape buffer's `coverage`. | Which faces have a letter can change with the database. |
| `src/font/system.rs` | **Face ranks** (`FontSystem::set_face_ranks`, V1-B54, #402): a rank per face, compared in `FontMatchKey` just before the id, and between the faces fontdb's query cannot tell apart (`query_ranked`). A face with no rank has 0, so with none given faces match as published. It also lets go of what is kept for a face the database no longer holds. | The id is the order faces were loaded in, which is the order the host's font directories list their files in: two launches, or a launch and a rescan, broke the same tie otherwise. The id cannot carry another order: it is what laid-out glyphs and every glyph cache name a face by. |
| `src/font/system.rs` | **Faces whose file could not be read** (V1-B54, #402): `get_font` and `FontMatchKey` note them, as does a caller through `note_unread`; `has_unread_faces` says whether there is one, and `read_faces_again` answers those that can be read now and lets go of the failed load and the matches made without the file. | The published font system keeps a failed load, so a font whose directory was moved away and back, or whose volume was not mounted, was not drawn again before a restart, though a launch would draw it. |
| `src/font/system.rs` | `FontSystem::kept_for` (`#[doc(hidden)]`), with `ShapeBuffer::plans_of` in `src/shape.rs`. | A test counts what is kept for a face that is gone. |
| `src/font/system.rs` | **`FontSystem::instance`**: a number no other font system made in the process has, given with its database. | A face id means a face only within one database; baumhard's outline cache keys by this beside the id, so no entry answers another font system, or a value assigned in one's place. |

## What Mandala relies on

The patch adds public API to cosmic-text, and baumhard uses it. Dropping
the patch for an upstream release therefore means replacing these, not
only deleting this directory:

- **`shape_work()` and `ShapeWork`** (with `ShapeWork::since`): the
  per-thread work counters. Every counted-work test of the shaper, the
  flows and the projection reads them, and `last_pass` is read outside
  tests too (below).
- **`set_reference_merge`**: selects the published merge on a thread.
  The oracle and the controls use it.
- **`BufferLine::adopt_shape`** (and the crate-internal
  `ShapeLine::with_sizes_of` behind it): `flow::shape::resized_buffer`,
  a rescale with no shaping.
- **`FontSystem::instance`**: the outline cache's key
  (`fonts::cached_outline_bounds`).
- **`FontSystem::set_face_ranks`**: the order of the host's faces
  (`baumhard::font::host_faces`), at the font system's build and at each
  rescan that changes them.
- **`FontSystem::{note_unread, has_unread_faces, read_faces_again}`**: a
  rescan's question of the faces whose file could not be read
  (`fonts::adopt_scan`, `fonts::installed_pinned_family`).
- **`FontSystem::kept_for`** (`#[doc(hidden)]`): the test that a removed
  face leaves nothing behind (`baumhard/tests/installed_fonts.rs`).
- **`ShapeWork::last_pass`**: which laid text a changed set of installed
  faces can redraw (`flow::ShapedRun`, `projection::ProjectionInput::LastPass`).
- **`mandala_test_hooks::{fallback_round, passes_over, letters_kept}`**
  (`#[doc(hidden)]`), and `ShapeGlyph`'s public fields that build the
  first's fixtures: the tests of the merge's guards, and of the faces
  passed over (`baumhard::font::tests::face_coverage_tests`).

## Upgrading cosmic-text

Drop the patch if upstream releases an equivalent fix. Upstream `main`
has rewritten the merge, but that version is not released and not
identical in edge cases, so the oracle in
`baumhard::font::tests::shape_work_tests` would have to be run against it.

Otherwise:

1. Replace this directory with the new release, as published.
2. Apply `mandala.patch` (`patch -p1`) and resolve what does not apply.
3. Regenerate `mandala.patch` against the new release.
4. Update the version and sha256 in
   `scripts/check_vendored_cosmic_text.sh` and above, and run it: it
   checks the new directory against the new release plus the patch, and
   runs upstream's own tests against the patched sources.
5. Run `./test.sh`. The oracle holds the patched merge, and the faces
   passed over, to `set_reference_merge`'s published loop. If harfrust's
   version changes too, read what `src/coverage.rs`'s `letters` says
   harfrust composes, decomposes and replaces against the new one.
