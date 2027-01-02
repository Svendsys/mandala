# Test Conventions

## §T1 Test fundamentals first, and test them heavily

Fundamentals get the heaviest coverage in the repository. These are
the surfaces every other piece of code rests on, and a regression in
one of them ripples into everything above it.

The fundamentals are:

- **Mutations and undo round-trips** — every `GfxMutator` variant,
  every `MapOp` the writer applies, every forward-and-back through
  its history. A mutation that cannot be undone correctly is a
  corruption waiting to happen.
- **Unicode and grapheme handling** — every primitive in
  `lib/baumhard/src/util/grapheme_chad.rs`. Emoji, combining marks,
  regional indicators, ZWJ sequences. Test the surprising inputs
  before the obvious ones.
- **Geometry and region indexing** — `almost_equal` /
  `almost_equal_vec2`, `RegionIndexer`, the region params math.
  Every spatial-index assertion is a frame that does not stutter under
  selection.
- **Loader edges** — every shape `.mandala.json` can take, including
  malformed ones, missing fields, unknown keys and values past their
  bounds — each one a refusal that names the part to fix.
- **Platform-shared logic** — gesture math, viewport math, anything
  that has to behave identically on native and WASM.

Features built on top of the fundamentals get coverage proportional to
their user impact, but **never less than the happy path plus each
distinct error path**. When in doubt, write the test (§T12).

## §T2 Where tests live

Two patterns coexist, and both are intentional.

### §T2.1 Inline `#[cfg(test)] mod tests` — the default

Most test modules live inline at the bottom of the source file they
test, wrapped in `#[cfg(test)] mod tests { ... }`. This is the default
pattern for anything that does not need to be called from outside the
test harness.

Representative exemplars:
- `src/application/view/tests.rs` — the view's sync: what a change
  re-projects and re-stamps, the click through the projector's hit,
  undo and redo reaching the layers.
- `src/application/document/ipc_state.rs` — the document's IPC
  projections, held against changes made through the writer.

If you are not sure where a new test should go, put it inline.

### §T2.2 `pub mod tests;` trees — Baumhard-only, benchmark-reusable

In `lib/baumhard`, certain modules expose tests through a dedicated
`tests` subdirectory declared as `pub mod tests;` rather than
`#[cfg(test)] mod tests`. This is deliberate and load-bearing: the
benchmark harness at `lib/baumhard/benches/test_bench.rs` imports the
test bodies so criterion can run them as micro-benchmarks.

If the module were gated with `#[cfg(test)]`, the benchmark binary
(which is not compiled under `cfg(test)`) could not reach it. So we
make the test module `pub` and rely on the `do_*()` / `test_*()`
naming split (see §T3) to keep `#[test]`-annotated wrapper functions
out of the benchmark import path.

Do not "fix" the missing `#[cfg(test)]`. It is the way.

Exemplars:
- `lib/baumhard/src/util/tests/` — geometry, color, grapheme, arena,
  primes (file is `primes_test.rs`; the singular suffix is a known
  inconsistency).
- `lib/baumhard/src/gfx_structs/tests/` — region, tree, model, area,
  walker.
- `lib/baumhard/src/core/tests/` — primitives (ranges, color regions).
- `lib/baumhard/src/engine/tests/` — the engine over a non-glyph
  element: the walker matrix, inherited state, the builder.
- `lib/baumhard/src/document/tests/` — the document: shape rules,
  identity, style resolution and its read records, built through
  `test_support::DocumentBuilder`.
- `lib/baumhard/src/flow/tests/` — TextFlow: shaping and span mapping,
  outlines and the arc-length walk, placement geometry and the fit
  modes' end conditions.

### §T2.3 Cross-crate rule

The `pub mod tests;` pattern is Baumhard-only. The `mandala` crate has
no benchmark harness, so there is no reason to ever reach for it
there — every mandala-side test lives inline.

Both manifests now say this rather than only this document: `mandala`
carries no `criterion` dev-dependency and both crates set
`autobenches = false`, so baumhard's single declared `[[bench]]`
target is the workspace's only one. That closes a gap this section
used to describe inaccurately — each crate had a `benches/_template.rs`
which cargo auto-discovered and built against the *default* libtest
harness, where `criterion_main!` is ignored: the binaries ran zero
benchmarks and said nothing about it. A new benchmark has to be
declared explicitly with `harness = false` to exist at all.

## §T3 Naming

- **Test functions:** `test_<topic>_<specific_case>`. Lowercase
  snake_case. Examples: `test_writer_a_handle_from_before_an_undo_reads_not_open`,
  `test_a_citation_marked_gone_reads_as_history`.

  **Every test named in this document, and in any comment or spec in
  the repository, is a real one.** `baumhard`'s
  `test_no_doc_cites_a_test_that_does_not_exist` scans every Markdown
  file and every `//` comment in the workspace for `test_*`
  identifiers and holds each against the set the sources declare, so a
  renamed test cannot leave a citation pointing at nothing. Two
  citations had already rotted that way before the scan existed. Write
  a *shape* rather than a name when you mean a shape — the
  `test_<topic>_<case>` spelling above, or a trailing `*` for a family
  (`test_writer_*prefix*`) — and the scan reads it as one; a citation
  of a test deleted on purpose takes `(gone)` after its closing backtick,
  as any other identifier does. Its
  sibling `test_no_doc_names_an_identifier_that_does_not_exist` holds
  the names that are *not* tests to the same standard inside doc
  comments — a backticked `Type::method`, `module::function` or
  multi-word bare name that nothing declares or writes fails the
  suite — with `(gone)` after the closing backtick as the explicit
  opt-out for prose that names a vanished thing on purpose
  (CODE_CONVENTIONS §8).

  **Where the case is a claim, name the claim.** A test whose subject
  is a property of the repository rather than a code path is allowed
  to spend the name on the sentence it asserts —
  `test_no_dependency_version_is_written_in_two_manifests`,
  `test_the_workspace_keeps_warn_and_error_in_release`. Still
  `test_`-prefixed, still snake_case; the `<topic>_<case>` shape is
  what relaxes. The reason to allow it: the whole value of these tests
  is the sentence in the failure output, and a two-word name for
  either of them would tell a reader nothing they can act on. This is
  a narrow license — for a test over ordinary code, `<topic>_<case>`
  still wins, because the topic is how you find its neighbors.

- **Benchmark-reusable bodies:** `pub fn do_<topic>_<case>()`, with a
  one-line `#[test] fn test_<topic>_<case>()` wrapper that calls it.
  The `do_*` function is `pub` so it is reachable from
  `benches/test_bench.rs`. Exemplar from
  `lib/baumhard/src/util/tests/geometry_tests.rs`:

  ```rust
  #[test]
  fn test_90_deg_rotation() {
      do_90_deg_rotation();
  }

  pub fn do_90_deg_rotation() {
      let point = Vec2::new(1.0, 0.0);
      let pivot = Vec2::new(0.0, 0.0);
      let rotated = clockwise_rotation_around_pivot(point, pivot, 90.0);
      let expected = Vec2::new(0.0, -1.0);
      assert!(almost_equal_vec2(rotated, expected));
  }
  ```

- **Fixture helpers:** free functions inside `mod tests { ... }`,
  named by what they return. See `load_test_doc` / `load_map` /
  `map_path` in `src/application/document/tests_common.rs`.

- **Lazy-static test data:** `TEST_<NOUN>` in SCREAMING_SNAKE. Pattern
  is in `lib/baumhard/src/gfx_structs/tests/region_tests.rs` and
  `lib/baumhard/src/core/tests/primitives_tests.rs`.

## §T4 Fixtures and test data

- `maps/testament.mandala.json` is the canonical fixture. Prefer
  loading it through the `load_test_doc()` / `testament()` helpers
  (`src/application/document/tests_common.rs`) over composing a
  document by hand. A test that exercises the loader path at the same
  time as the feature under test catches more regressions for free.

- Build fixture paths with `env!("CARGO_MANIFEST_DIR")` so tests work
  regardless of working directory. The pattern lives in
  `src/application/document/tests_common.rs`.

- For heavy repeated data (large region tables, primitive truth
  tables), declare it once per test module via `lazy_static!`. See
  `primitives_tests.rs::OVERLAPS_TEST` and `region_tests.rs` for the
  shape.

- New fixture maps go in `maps/` with a `*.mandala.json` suffix so the
  browser bundle (`web/index.html`), the fuzz corpora and the CLI loader
  all handle them uniformly. A map in `lib/baumhard/src/document/format/fixtures/`
  is a format fixture: it must save back byte for byte.

- **A test shapes text that draws alike on every host.** The font system holds
  the faces compiled into the binary and then the host's, so a glyph no
  compiled face holds is drawn by whichever installed face has it, and
  its size, its advance and its work are that machine's: a test that
  reads such a glyph passes on one and fails on another with other fonts
  (#401). Where no host face has it either, it is a compiled face's
  `.notdef`, which is a third answer. A compiled face is enough only
  where nothing comes before it: one of the fallback list's
  (`baumhard::font::fallback::fallback_families`), or the face the span
  asks for by name. A character only another compiled face holds, as `♠`
  or an italic `█`, may be drawn by an installed face first. So every
  buffer a test shapes is held to those faces where it is shaped
  (`baumhard::util::test_faces`), and one that is not fails the test,
  naming the text, the cluster and the face. Text shaped under the font
  system's lock is refused once the lock is given back, so the failure
  poisons no other test.
  - For combining marks, take them from `MARKS`
    (`lib/baumhard/src/flow/tests/support.rs`). The one emoji a compiled
    face holds is `🌸`.
  - For a glyph no face draws, lay U+FFFE, U+10FFFE or another code point
    `test_faces::drawn_by_no_face` answers for: no font maps those. An
    unassigned or a private-use code point is not one of them; GNU
    Unifont draws both.
  - `let _any = test_faces::any_face();` lets a test's text be drawn by
    any face while it lives. It is for a fuzz property, whose input is
    any text, and for a check run in a child process on the compiled
    faces alone (`util/tests/compiled_faces.rs`) — and what the test
    asserts must then hold whatever is installed. A committed fuzz
    finding keeps its input; where one of its assertions needs a face to
    draw a glyph no compiled face holds, move that assertion to text the
    compiled faces hold.
  - A new `shape_until_scroll`, and in the app crate or
    `lib/baumhard/tests/` a new call that has `baumhard` shape or measure
    text, is followed by `test_faces::hold_buffer`, `hold_text`,
    `hold_layers` or `hold_changes`: `baumhard` is built without
    `cfg(test)` for those tests, so its own checks are not in it.
    `test_every_shaping_site_is_held_or_listed`
    (`lib/baumhard/src/util/shaping_sites.rs`) reads the sources and fails
    on a site with no hook that is not listed there with its reason. It
    knows `baumhard`'s shaping functions by name: a new public one is added
    to its list.
  - To see what a host with no fonts sees, run the test binary with
    `FONTCONFIG_FILE` naming a fontconfig file whose one `<dir>` is empty.

## §T5 Assertions

- **Plain `assert!` / `assert_eq!` are the house style.** No
  `pretty_assertions`, no `insta`, no snapshot testing. If a diff is
  hard to read, improve the values you are comparing, not the
  assertion macro.

- **Floating-point and glyph-space geometry** use `almost_equal` and
  `almost_equal_vec2` from `lib/baumhard/src/util/geometry.rs`. Pick
  an epsilon that matches the scale of the value under test — the
  helpers default to a reasonable scale-invariant tolerance, but do
  not trust them blindly for very large or very small values.

- **Panics:** prefer `assert!(matches!(result, Err(_)))` or explicit
  `assert_eq!(result.unwrap_err(), ...)` for fallible APIs. Bare
  `#[should_panic]` is acceptable when a constructor enforces an
  invariant by panicking (see `region_tests.rs`'s RegionParams
  prime-dimension tests for the shape). When the panic message itself
  is load-bearing — i.e. the test exists to verify the message — use
  `#[should_panic(expected = "...")]` so a future reword cannot
  silently weaken the test.

- **Every assertion must be able to fail on its subject.** Naming the
  input that turns it red, and having seen it red, is part of writing
  it — §T13 is the checklist and the control rule.

## §T6 Benchmark-reuse discipline

Any `do_*()` function exported through a `pub mod tests;` tree is part
of `lib/baumhard/benches/test_bench.rs`'s surface. Renaming or
removing one is a two-file change — update the benchmark imports in
the same commit. `cargo test` will not tell you: the benchmark file is
not compiled under `cfg(test)`. `./test.sh`'s `cargo check --workspace
--benches` step will, and that is the only automated place it is
caught, since `AGENTS.md` forbids agents from running the benchmarks
themselves.

That covers one direction only — an entry whose body is gone. The
other direction, a body that never got an entry, compiles fine
forever, because the bench file imports the test modules by glob.
`test_every_do_body_has_a_bench_entry` is what holds that side:
writing the `do_*()` / `test_*()` pair *is* putting the body on the
bench surface, exactly one entry per body — the check fails on two
as well as on none — and a test with no benchmark value opts out by
being a plain `#[test]` fn instead. Its sibling
`test_every_bench_entry_id_is_unique` holds the ids apart, because
criterion keys a row's stored history by its id.
[`lib/baumhard/CONVENTIONS.md §B8`](./lib/baumhard/CONVENTIONS.md)
names the four shapes a body cannot take the split in, the one that
looks like it should and does not, and — counted rather than
implied — the plain `#[test]`s that are simply unconverted.

## §T7 When to add a regression test

Any of these triggers a test in the same commit:

- A new mutation or undo variant — especially if it touches tree
  structure or reparenting logic.
- A new loader path or loader edge case.
- A scene-builder math path that decides where a glyph lands.
- A reported bug — write the test first, name it after the symptom,
  then fix the bug.
- Anything you catch yourself re-verifying by hand across sessions.
  That manual check is a regression test begging to be written.
- Any change to a fundamental (§T1). Touching a fundamental without
  adding to its test surface is technical debt, and §5 of
  [`CODE_CONVENTIONS.md`](./CODE_CONVENTIONS.md) does not tolerate
  technical debt.

## §T8 GPU and renderer testing

**No test may *require* a hardware GPU.** That is the whole rule
since #171. The ban it replaced — no live wgpu in the suite at all —
had an environmental reason, not an architectural one: agent
containers and CI runners have no GPU. They do have a software one on
demand. Mesa's lavapipe is a Vulkan ICD that rasterizes on the CPU
(`apt-get install mesa-vulkan-drivers`), the app runs on it exactly as
on hardware, and so does the suite.

**Two tiers, both first-class.**

- **Renderer-free tests** remain the default and the bulk. Pure
  layout math — cull rects, palette frame sizing, palette scroll
  windows, sacred-border layout, backdrop alignment — is tested as
  values in, values out (`application::renderer::tests` is the
  exemplar), and a decision made next to a `&mut Renderer` is split
  out as a pure function and pinned there (`rect_select_frame`,
  `MiddleButtonRoute`, the pump's `Iteration` fake).
  That split is still the right shape whenever it is available: a
  pure function needs no device, runs in microseconds, and fails
  naming the one decision that broke.
- **GPU-backed tests** (`src/application/app/tests_gpu.rs`, through
  `app::gpu_harness`) build the real app, headless, through
  `run_native_init::build` with `Shell::Headless` — the path
  `mandala --headless` takes — on whatever adapter the machine has,
  and drive it through the real funnels: the IPC `act.*` commands via
  `ipc::run_attached`, the keyboard via
  `InputHandlerContext::on_keyboard_input`, the frame's input half via
  `drain_frame`, a drawn frame via `capture.screenshot`. They exist
  for what no renderer-free test can reach: the arms behind
  `&mut Renderer` end to end — `dispatch_action` with the rebuilds it
  runs, the console's side-effect drain, a camera decree through the
  frame's reprojection, a frame drawn on the adapter and read back by
  the capture engine. Not the window's frame: under `Shell::Headless`
  there is no surface to present to, so `draw_frame` keeps the redraw
  ledger and draws nothing, and the capture is the one route a
  headless app draws through.

**The requirement, and what holds it.** A GPU-backed test obtains its
app through `gpu_harness::headless_app` (or `headless_app_with`) and
returns on `None`. No test under `src/`, `lib/` or `crates/` opens a
wgpu instance or device, or builds the app on one, by any other
route — not `Instance::new`, not `request_adapter` / `request_device`,
not `Renderer::bootstrap_*`, not `run_native_init::build` — because a
test that did would have no skip note, no `MANDALA_REQUIRE_GPU` and no
place in the one-at-a-time line.
`test_only_the_bootstrap_path_and_the_harness_open_a_device`
(`gpu_harness`) reads every Rust file in the workspace, comments and
string literals blanked, and holds the list of files that may spell
those calls: the production bootstrap path and the harness.

**Skipped with a note where no adapter exists, never silently, and
never in CI.** The harness probes once per process for an adapter
that can open a device, under the plan every bootstrap uses
(`renderer::adapter`): a machine with a GPU runs the tests on it, a
GPU-less box on lavapipe. With none, each GPU-backed test prints a
`SKIPPED:` note and passes having proved nothing — the same
conditional-locally, unconditional-in-CI arrangement as `test.sh`'s
wasm32 gate and the font-lock probe (§T9). "Prints" means it reaches
the terminal: libtest shows a passing test's `eprintln!` only under
`--nocapture`, which `./test.sh` does not pass, so the note is
written through `baumhard::util::test_skip`, straight to the
process's stderr past the per-test capture — the font-lock probe
writes its note the same way — and `test.sh` counts the `SKIPPED:`
lines in its summary beside the pass count. `MANDALA_REQUIRE_GPU` turns
the skip into a failure; CI installs lavapipe and sets it
(`.github/workflows/test.yml`), so a runner that lost its driver goes
red instead of quietly shrinking the suite (§T13.4). An agent
container gets lavapipe through the apt-over-HTTPS recipe in the
`mandala-drive` skill.

**Two tests outside the GPU tier keep the same contract.**
`test_an_mp4_is_made_when_ffmpeg_is_on_the_host` in `mandalactl` runs
the host's `ffmpeg`, and the no-hard-link test in `guarded_file`
builds an `LD_PRELOAD` shim with the host's C compiler. Without what
it needs, each prints a `SKIPPED:` note and passes having proved
nothing. `MANDALA_REQUIRE_FFMPEG` and `MANDALA_REQUIRE_CC` turn those
skips into failures; CI's Linux job installs `ffmpeg` and sets both,
so a runner image that lost its compiler goes red too. Neither crate
depends on baumhard, so each writes its note as `test_skip` does,
through the stderr handle, without calling it.

**Assertions are on state, never on pixels.** The document's bytes
(`Document::save_json`), the history, the glyph layers, what a sync
applied to the renderer (its apply log, the camera, the status line),
the redraw ledger. lavapipe's rasterization
is not a hardware GPU's, so a pixel assertion would hold on one
machine and not another, and §T10's no-snapshot rule stands.

**One app at a time, and only where it buys something.** Each app
opens a device and shapes every node's text under the font lock —
about a second on llvmpipe — so the harness serializes them through
one mutex; a test that needs two apps drops the first before building
the second. Put several assertions on one app rather than one on
each, and do not reach for the harness where a renderer-free test pins
the same decision: the GPU tier is for the paths that have no
renderer-free half.

**Still outside the suite.** `scripts/ipc_smoke.sh` and
`mandala --headless --screenshot out.png <map>` need the built
binaries, a socket and a process to drive; they check the launch, IPC
and capture loop end to end and remain the way to see what the app
actually draws (the `mandala-drive` skill).

## §T9 Mobile and WASM

The cross-platform reality (see
[`CODE_CONVENTIONS.md §4`](./CODE_CONVENTIONS.md) and §3) shapes how
we test for non-native targets.

- **Tests run on native.** `./test.sh` exercises the entire suite
  against the host target. Platform-shared logic that passes on
  native is trusted to pass on WASM, because the logic does not
  depend on the platform.
- **`build.sh` validates the wasm32 cross-compile.** A change that
  builds for native but breaks `wasm32-unknown-unknown` is a
  regression caught at build time, not runtime.
- **Pure platform-shared logic must be reachable without a wgpu
  instance.** Touch-input math, gesture recognition, viewport math,
  hit-test math — anything that has to behave identically on a
  desktop and a phone — lives in functions that take their inputs as
  plain values and return plain values. This is an architectural
  constraint cross-referenced in
  [`CODE_CONVENTIONS.md §3`](./CODE_CONVENTIONS.md): code that only
  works inside a `wgpu::Device` cannot be tested for cross-platform
  correctness, and code that cannot be tested for cross-platform
  correctness will eventually diverge between platforms.
- **No `wasm-bindgen-test`.** Cross-platform logic is tested once on
  native; WASM-specific code paths are validated by `build.sh`
  compiling for `wasm32-unknown-unknown`.
- **One exception, and the reason for it: the font-lock probe.**
  Compiling proves a path type-checks, not that it runs, and
  `std::time::Instant::now()` is the standing example: it compiles for
  `wasm32-unknown-unknown` and traps the first time it executes there.
  `acquire_font_system_write` read a clock before its first attempt, so
  the browser's font initialization trapped with no message while every
  gate was green. `lib/baumhard/tests/wasm_font_lock.rs` therefore
  builds a small `cdylib` that calls the lock helpers and runs it under
  `node`, and asserts both that the uncontended path works and that
  each same-thread re-entrancy case panics with its own message. It
  also runs TextFlow's shaping and placement (`baumhard::flow`) under
  the guard, the browser's path for every text it draws. It is
  deliberately narrow — no browser, no DOM, no GPU — and it is the
  template if another wasm-only runtime hazard needs pinning: keep the
  probe tiny, and judge pass or fail by the panic *message*, because a
  wasm trap carries no cause of its own.
  **It builds in the workspace's own target directory, and may not
  pass on a stale artifact.** The probe's nested `cargo build` writes
  to `<target>/` itself (the directory cargo built the test in, taken
  from `CARGO_TARGET_TMPDIR`'s parent) rather than to a private tree
  of its own, which it did until #285 and which cost a second copy of
  the host side of the build (proc macros, build scripts). Most of
  those units are ones the workspace's own builds already made,
  chiefly `./test.sh`'s wasm32 check and clippy legs; a handful stay
  the probe's own because their hash differs under its workspace root
  or features. What keeps the shared directory from being a way to
  pass on a stale artifact is cargo's own bookkeeping, not anything
  the test adds, and it works differently for the two kinds of file.
  The dependency units are named by a hash of package, features,
  profile, target and flags, so another configuration builds *beside*
  the probe's units and is never mistaken for them. The probe's own
  `.wasm` is not: a cdylib's name carries no hash, and it is kept
  current by its fingerprint, which any change of source, dependency
  or flags dirties, so it is relinked before it runs. The test
  asserts the build succeeded before it reads the path, so a failed
  build cannot leave an old module to be judged, and the staging
  directory and the probe crate's name carry a hash of the workspace
  root, so two checkouts sharing one target directory never relink
  each other's module. The control is to break the subject with a
  warm directory — a build of the good source already in `target/` —
  and see the probe go red, then restore it and see it go green again
  with the same module: a probe that passed on the earlier artifact
  would stay green through the first step. What the shared directory
  does *not* save: the wasm32 legs of `./test.sh --lint` (clippy,
  doc, check) write `.rmeta` files only, which a build for execution
  cannot reuse, so the probe's wasm32 dependency compiles remain its
  own. And it shares the build-directory lock with every other cargo
  on that `target/` (rust-analyzer, another terminal), so it can wait
  for them; that is a wait, not a hang.
  It needs the wasm32 target and `node`, and **skips with a note when
  either is missing**, so a green local run without them proves nothing
  about the browser — the same caveat as `test.sh`'s wasm32 gate. CI
  sets `MANDALA_REQUIRE_WASM_PROBE`, which turns a missing prerequisite
  into a failure there.

## §T10 What we deliberately don't do

These are not accidental omissions — each is a decision. Do not
re-litigate them without a strong reason.

- **No `pretty_assertions`, no `insta`, no snapshot testing.** Plain
  assertions, always.
- **No `mockall` or hand-rolled trait mocks.** Tests construct real
  objects and real data. The codebase is small enough that this works.
- **No async test harness.** The app is single-threaded (see
  `CLAUDE.md`). Tests stay that way.
- **No `wasm-bindgen-test`.** See §T9.
- **No test may require a hardware GPU.** The GPU-backed tests run
  on whatever adapter the machine has, a software one where there is
  no GPU, and skip with a note where there is none at all (§T8);
  nothing in the suite asserts on pixels, and nothing needs a
  display. The bullet used to read "no GPU / live-wgpu test
  infrastructure"; #171 replaced the ban with the requirement once a
  software adapter turned out to run the real app.
- **No coverage gate in CI.** There *is* CI —
  `.github/workflows/test.yml` runs `./test.sh --lint` on every push
  to main and every pull request, on the toolchain `rust-toolchain.toml`
  pins (wasm32 target included), and `license-headers.yml` runs the
  SPDX check beside it. CI runs the same script you do, so
  `./test.sh` stays the covenant rather than becoming a formality
  something else performs. `--coverage` is yours to run locally.
  This bullet used to exclude the lint gates too. That held while
  clippy was advisory and the toolchain floated; once clippy was hard
  at a zero baseline, leaving `--lint` out of CI meant a new stable
  release could turn every contributor's run red while CI, which
  never ran clippy, stayed green and could not catch a real
  regression either. The pin and the CI leg landed together for
  that reason.

## §T11 Running the suite

- `./test.sh` — full suite across every workspace member —
  `mandala`, `baumhard`, `guarded_file`, `mandala_derive`, `maptool`,
  `mandalactl`, and the generated `workspace-hack`, which has no tests
  (#284) — then a test count, then the bench-target type-check and
  the wasm32 type-check gate. Read that order literally: the count
  prints where the *suite* ends, not where the run does, so a
  `== N tests passed ==` scrolling past still has two gates to clear.
  It is a convenience either way and cannot fail the run. The wasm32
  gate is skipped with a note when the target is not installed, so it
  is unconditional in CI (which installs it) and conditional locally.
  It runs `cargo test --workspace` rather than a list of `-p` flags,
  on purpose: the list it used to carry named three of the four
  members and so never ran `mandala_derive`'s tests at all.
- `./test.sh --coverage` — runs under `cargo-llvm-cov` (install with
  `cargo install cargo-llvm-cov`). HTML at
  `target/llvm-cov/html/index.html`, LCOV at
  `target/llvm-cov/lcov.info`.
- `./test.sh --lint` — also runs `cargo fmt --all -- --check`
  (hard: the tree stays formatted, #130), clippy on the host target
  and on wasm32-unknown-unknown (hard at a zero-warning baseline,
  run with `-D warnings`), and two `cargo doc` legs — the whole
  workspace with private items on the host, and mandala and
  guarded_file on wasm32 — each hard at a zero-warning baseline
  (#134). A hard-gate failure prints a `FAILED:` line inline and the
  run exits non-zero at the end, after every gate has reported.
- **The test profile is lean (#283).** `cargo test` builds with the
  `test` profile, which inherits `[profile.dev]` in the root
  `Cargo.toml`: our own crates carry `line-tables-only` debug info
  and every dependency carries none. A failing test's
  `RUST_BACKTRACE=1` backtrace (`./test.sh` sets it) therefore still
  prints `file:line` for each frame in our code; a frame inside a
  dependency has its function name and no line table of its own. A
  debugger keeps line breakpoints and stepping in our crates; what
  is gone is variables and types, and in a dependency it has only
  symbol names, so it steps over those frames. To inspect variables
  in a test, build it with the opt-in profile that restores full
  debug info on every crate: `cargo test --profile dev-debug
  <pattern>` (output under `target/dev-debug/`, apart from the lean
  `target/debug/`). The arrangement is pinned by the module
  `baumhard::util::build_profiles`, whose fixture controls break it
  one line at a time and plant each way of turning debug info back on.
  The font-lock probe of §T9 builds from its own workspace (a
  generated manifest, so none of this reaches it) and carries its own
  `debug = false`; its output goes to the same `target/` directory
  (§T9), under `target/wasm32-unknown-unknown/debug/`.
- `./test.sh --bench` — also runs the benchmarks after tests pass, by
  calling `./bench.sh` rather than repeating its invocation.
  Maintainers only: `AGENTS.md` forbids automated agents this flag,
  `./bench.sh`, and `cargo bench` alike, along with any performance
  claim lacking the main-against-main control row
  [`lib/baumhard/CONVENTIONS.md §B7`](./lib/baumhard/CONVENTIONS.md)
  requires — §B7 is the sole source of that rule; §T6 above governs
  the `do_*()` surface and says nothing about control rows.
  Proving a bench target still *compiles* needs no flag —
  `./test.sh` type-checks all of them on every run, which is what
  keeps §B8's `do_*()` contract enforceable now that its two named
  mechanisms are off limits.
- `cargo test -p baumhard --lib <pattern>`,
  `cargo test -p mandala <pattern>`, `cargo test -p guarded_file`,
  `cargo test -p mandala_derive`, `cargo test -p maptool` or
  `cargo test -p mandalactl` — targeted subset while iterating.
  `--lib` selects a library target, so it belongs only to the five
  members that have one, baumhard, guarded_file, mandala_derive,
  mandalactl and the generated `workspace-hack` (an empty `src/lib.rs`,
  and no tests);
  `mandala` and `maptool` are binary crates, where
  adding it narrows nothing and exits 101 with `no library targets
  found in package 'mandala'` before a test runs. Both this document
  and `CLAUDE.md` put the flag on the mandala line anyway, copied off
  the baumhard neighbor where it is correct (#148);
  `test_no_documented_command_targets_a_lib_the_package_lacks` now
  reads both sections and holds every `-p` and every `--lib` in them
  against the workspace's real manifests.
- `cargo doc -p baumhard --no-deps` — render the library docs and
  spot-check that every `pub` item has the doc comment
  [`lib/baumhard/CONVENTIONS.md §B9`](./lib/baumhard/CONVENTIONS.md)
  requires.

## §T12 Test aggressively

When in doubt, write the test. An untested fundamental is technical
debt (§T1, §T7), and a featureful path with no error-case coverage is
half a feature.

Aggressive is not the same as numerous. A test that cannot fail on
its subject (§T13) adds one to the count and nothing to the coverage,
and it is worse than the gap it hides, because the gap no longer
looks like one.

## §T13 Assertions that cannot fail

A test that cannot fail for the reason it claims to exist is worse
than no test: it passes CI, reads as coverage, and stops the next
person from writing the real one. The defect is invisible by
construction — a vacuous assertion looks exactly like a satisfied
one — so no amount of re-reading the green output finds it. Across
the six PRs of the July 2026 review epic (#54: #126, #127, #128,
#131, #132, #133) it was the most common real defect found, ahead of
wrong code, and four of the six instances below were found by a
reviewer rather than by the author. #138 is the record for that count
and for the instances whose defective form is no longer in the tree.
Two rules carry most of this section:

> **Before committing an assertion, name the input that makes it
> fail.** If you cannot, it is not a test.
>
> **An assertion whose expected value is computed by the code under
> test is a mirror.** Compute it independently, or assert a literal.

### §T13.1 The six shapes

Check every new or changed assertion against each of these. Each
names the instance that taught it.

1. **No true positive available.** A clause whose only reachable
   inputs are correct ones. A line-model test in
   `lib/baumhard/src/util/tests/grapheme_chad_tests.rs` asserted
   `i + 1 == count || !line.ends_with('\r')`, aimed at a line that
   swallowed its own terminator. Under the test's own cluster-index
   reconstruction the terminator's CR always belongs to the cluster
   *after* the line's range, so no input could make the clause fire on
   broken code — while it *would* have fired on correct code the day a
   `\r\r\n` fixture was added. The clause was later shown to be
   redundant outright: the test's other properties already determine
   the whole range table uniquely, so no predicate over that table
   could have added coverage. `test_line_model_is_coherent` is the
   fixed shape: instead of a predicate over its own reconstruction,
   it holds the byte-level `slice_to_newline` — the member of the
   family that *can* swallow a terminator — against the cluster
   bounds. The question that finds this shape is *what does the
   broken output look like, and can the test produce it?*

2. **Default-shadowed.** The value under test also arrives from a
   fallback. Resolving the shipped keybinds template and asserting
   Escape → `ExitMode` passed with the template's key renamed, and
   would have passed with the template reduced to `{}`, because the
   built-in `exit_mode` default is Escape too.
   `test_shipped_keybinds_template_escape_exits_the_mode` is the fixed
   shape: it first moves the file's binding to a combo no default
   carries and demands the move be visible, which proves the value
   comes from the file, and only then asserts the shipped binding.
   Whenever a value has a default, a fallback, an inherited tier or a
   cascade behind it, the fixture must make the tier under test differ
   from every tier behind it.

3. **Only a universal prefix.** An error assertion satisfied by every
   failure. While `KeybindConfig::from_json` still failed whole on a
   wrong value type, `err.contains("parse keybinds JSON")` matched the
   prefix it put on a bare `{`, on a wrong value type, and on text
   that is not JSON at all, so it would still have passed had the
   input started failing for an unrelated reason — `clear_zoom`
   deleted from the table, say.
   The test that added the discriminating half — serde naming the
   value shape it refused — kept it when #129 turned that refusal
   into a per-key warning, and is now
   `test_a_stale_clear_zoom_shape_costs_only_clear_zoom`, after what it
   asserts; in the warning the key name alone is the universal part,
   since an unrecognized-key warning carries it too. Assert the part of the
   message only *this* failure produces.

4. **Captured but never asserted.** A field rendered into a fixture,
   signature or comparison that no row ever exercises. The console
   oracle (`src/application/console/tests/oracle.rs`) rendered
   `font_family` into each candidate's signature, but no corpus row
   produced a candidate carrying one: a mutant setting it to a
   sentinel left every oracle test green, and so did checking it with
   `is_some()` alone.
   `test_console_oracle_font_vocabularies_track_the_loaded_families`
   is the fixed shape: every family row must carry *its own* family,
   not merely some family. Rendering a field is a promise to check it;
   a row that makes it non-default, asserted against the value it
   should hold, is what keeps the promise.

5. **Two tables at different depths.** When one behavior is pinned
   from two sides — a corpus of lines that execute and a corpus of
   lines that complete, say — the shallower table's silence hides the
   gap. `EXEC_CORPUS` pinned `canvas border side top reset` as working
   while `COMPLETION_CORPUS` had no matching row, so the path looked
   pinned and its completion side was never examined. Paired tables
   are compared row against row, or by a test that holds one to the
   other; their row counts are not evidence of anything.

6. **Two derivations sharing a source — the mirror.** `serde_coverage`
   published a list of field spellings and checked it with a walker,
   but both came from the same token matching, so the doc and the
   walker could agree on being wrong and nothing was left to
   disagree. `test_every_rename_all_rule_is_the_one_serde_applies`
   is the fixed shape: the scan is held against what `serde_derive`
   actually accepts, a source that shares no code with it. The same
   epic hit the shape twice at smaller scale — a plant macro whose two
   halves were described as generated from one list while the field
   list was duplicated as a literal, and a test computing its expected
   width through the same metric-cache path as the code under test.
   `test_measure_max_glyph_advance_takes_the_widest_and_falls_back_on_nothing`
   is the fixed shape of the second: its expectations come from
   shaping each cluster in a scratch `cosmic_text::Buffer`, not from
   the `glyph_advance` the subject calls, so an algorithm that agreed
   with itself no longer passes by doing so. That is the *compute it
   independently* half of the second rule above, which is this shape
   stated as a requirement.

### §T13.2 The negative control is a requirement

**Every assertion reported as passing has been seen failing**: break
the thing it guards, watch it go red for the reason its message
gives, revert. That holds for every assertion, not a sample of
them. The pull request that adds or changes the test then says what
was broken and what went red, for every assertion whose failing input
is not self-evident from its own text — a reviewer cannot rerun a
control they were never told about. The control is run, not
committed; what is committed is the test it vouches for.

Two refinements, each paid for in that epic:

- **The control must disable the mechanism on the path the test
  exercises.** A panic-safety test was "controlled" with
  `std::mem::forget` placed after the body. On the unwind path that
  line is never reached, so the guard still ran, the test stayed
  green, and the control read as proof that the test was vacuous — a
  false negative about the test rather than a false positive about
  the code. The correct control restored the pre-fix shape. A control
  that does not go red has proved something only once you know it
  actually broke what it meant to break.
- **A control that goes red for the wrong reason has not controlled
  anything.** If the failure message is not the one the assertion
  carries, the test failed on a precondition, a fixture load or a
  neighboring assertion, and the one under review is still unseen.

### §T13.3 Precondition assertions are not ceremony

A test whose meaning depends on its fixture holding some property
asserts that property before the assertion that depends on it, with
a message that says what the test would otherwise prove.
`test_the_same_stepped_script_twice_dumps_byte_identical_scenes` guards
its comparison with `assert!(first[0].len() > 10_000, "precondition: the
dump holds the map …")`, so two empty dumps cannot agree their way to a
pass, and
`test_the_console_source_scan_reads_what_it_claims_to` exists because
a scan that read nothing finds nothing. These guards are the cheap,
committed half of §T13.2: they turn shape 2 and shape 4 from a silent
pass into a red run the day the fixture drifts. One of them caught a
wrong premise in its own test's first draft — the author had assumed
an empty override left no themed tier, when it falls through to the
group's. Do not delete one as redundant because it has never fired;
that is what it looks like while it is working.

### §T13.4 The same defect one level up

A gate that cannot fail is this defect applied to the suite instead
of to a test. #130 and #134 are its siblings — #134 an instance: a red
doc gate that printed one line and exited 0 for a full review round.
The same two rules apply to anything in `test.sh` or CI: name the
input that turns it red, and make sure a red result changes the exit
code.

## §T14 Fuzzing

Maps are opened from strangers, and the text, glyph mutations and
(later) edits, presentations, verbs and IPC frames they carry are
parsed by this code. "Hostile input degrades, it does not crash" is
held by coverage-guided fuzzing of every untrusted-input boundary
(design D29, V1-B8 #278), not by the cases someone thought of.

**The crate.** `fuzz/` is a cargo-fuzz crate (libFuzzer, AddressSanitizer,
debug assertions on) at the repository root, **outside the workspace**:
cargo-fuzz needs nightly, so `fuzz/rust-toolchain.toml` pins a dated
nightly that applies inside `fuzz/` only. `./test.sh` never builds it;
the gate stays on the stable toolchain the root `rust-toolchain.toml`
pins. Its lockfile is committed, and
`test_the_fuzz_lockfile_locks_what_the_workspace_locks` holds every
package it shares with the root `Cargo.lock` to a version and source
the root one locks, so a fuzz run never holds other dependencies to the
properties than the app builds with.

**The targets are thin; the properties are baumhard's.** Each target
hands its bytes to a property function in a baumhard tests tree and
panics on the `Err` it returns, so the properties, the structure-aware
decoders and every regression test compile and run on stable, in every
`./test.sh`:

| Target | Surface | Properties |
|---|---|---|
| `load_raw` | the `.mandala.json` loader, any bytes | `document::tests::format_fuzz::check_load_bytes` |
| `load_structured` | the loader, maps built from choices | `document::tests::format_fuzz::check_structured` |
| `flow_raw` | TextFlow (B5), any bytes as text | `flow::tests::flow_fuzz::check_flow_bytes` |
| `flow_structured` | TextFlow, spans and geometry from choices | `flow::tests::flow_fuzz::check_flow_structured` |
| `flow_structured_every_face` | the same, its faces from `every_face()`: `faces()`, the ornament fallback's (#297) and the default face (#228) | `flow::tests::flow_fuzz::check_flow_structured_every_face` |
| `glyph_mutation_raw` | authored run mutations (B6; there is no fill since B12), any bytes as JSON | `gfx_structs::tests::glyph_layer_fuzz::check_glyph_mutations_json` |
| `glyph_mutation_structured` | the same, built from choices | `gfx_structs::tests::glyph_layer_fuzz::check_glyph_mutations_structured` |
| `projection_edits` | the projection (B7): a generated map and edit sequences from choices | `projection::tests::projection_fuzz::check_projection_edits` |
| `edits_raw` | authored edits (D1), any bytes as an edits file, each edit that reads run on a map | `document::tests::edit_fuzz::check_edits_json` |
| `edits_structured` | the same, edits built from choices | `document::tests::edit_fuzz::check_edits_structured` |
| `presentations_raw` | presentations (D2), any bytes as a presentations file, each one that reads played on a map with edits made under it | `document::tests::presentation_fuzz::check_presentations_json` |
| `presentations_structured` | the same, presentations and the edits under them built from choices | `document::tests::presentation_fuzz::check_presentations_structured` |
| `verbs_raw` | a map's verbs (D3), any bytes as its `verbs` value, each verb that loads invoked, framed through its waits and released | `document::tests::verb_fuzz::check_verbs_json` |
| `verbs_structured` | the same, verbs built from choices and held to a reference model's verdict, and span links of drawn schemes at load and at apply | `document::tests::verb_fuzz::check_verbs_structured` |
| `ipc_frames` | the IPC line reader and protocol-2 frame decoder, any bytes as a connection's lines | `application::app::ipc_fuzz::check_frames` |
| `ipc_dispatch` | those frames run against a loaded document, with slow-reading subscribers to every event class, virtual time and console effects | `application::app::ipc_fuzz::check_dispatch` |
| `from_source` | `maptool from-source` (#463): any bytes as a repository's files, read and drawn | `from_source_fuzz::check_source`, in `crates/maptool/src` |

The two `ipc_*` targets are the app's, not baumhard's: their properties
are in `src/application/app/ipc_fuzz.rs`, their seeds are replayed by
that module's tests, and since `mandala` is a binary crate each target
compiles `src/application` itself, under the `fuzzing` cfg.
`from_source` is maptool's in the same way: its properties and the test
that replays its seeds are in `crates/maptool/src/from_source_fuzz.rs`.
It alone is built without that cfg (`--no-cfg-fuzzing`, which
`scripts/fuzz.sh` passes), because proc-macro2 drops the place of every
token under it, and the reader quotes the source by those places.

What they hold, in short (each module's docs are the full list):

- **The loader.** No panic. A refusal's message holds no raw control,
  line separator or bidi character, its excerpt is at most 256 bytes,
  its path resolves in the input and agrees with its node context, and
  its line is inside its node. What loads passes `validate_shape`, holds
  every number inside the bound `format/schema.md` gives it, carries
  what the loader derived for the writer — the links into each node, the
  element and text counts — exactly as a walk of its tree finds them, is
  savable by both `check_savable` and the full build (which agree, the refusal
  included), and saves, loads and saves byte for byte, with no raw
  control, line separator or bidi character in the text. The structured
  target also holds the loader to a differential oracle and a reference
  model of the flat list's structure (ported from the B2 review's
  `chain_ref.py`), to the exact path and kind of an injected fault, and
  to C.9.14 — the same refusal whatever the key order — for single-fault
  inputs, where it holds. Its injected faults include every bounded
  field of a node, its sections, spans, frame, rings, connector, caps,
  label and links, and of each style of the header's
  `defaults` (`BOUNDED_FIELDS`), at its bound, just past it, just inside
  it and at any `f32`, refused at its path exactly when the value read
  is outside the bound, and the map's `background` (B12): none, a
  literal, a theme variable — loaded — or, on a map with no other
  fault, a translucent literal, a variable the map lacks or a spelling
  no background has, refused at `background`. A map that loads holds
  an opaque background. Only the header's counts (palettes, theme
  variables and variants, verbs, edits, presentations) are left to
  `load_raw`. The second key order, and the
  tampered-document check, run on the inputs a choice selects (one in
  four each), so that the fuzzer gets through more inputs; the suite's
  sweep requires each step to be both taken and skipped.
- **The projection** (V1-B7, ruling B7.3). Both loader targets project
  every map they load that is inside the projection's work bound
  (`projection_fuzz::within_bound`: at most one ring of text — a span's,
  or a `Repeat` ring's `vertical` or `corners` — of at most
  `MAX_FRAME_GLYPHS` characters, every coordinate within
  `projection_fuzz::EXTENT`, and at most `projection_fuzz::MAX_UNITS`
  sections, rings, connectors and links): no panic, a group per visible
  node in every layer, every run's box finite, the same layers projected
  twice, hits that do not panic, and one generated edit kept equal to a
  full projection. A node's drawn rectangle and a frame's rings are
  coordinates of the bound (rulings B47.1, B47.2): the rectangle — the
  larger of the node's `min_size` and each section's `offset` plus its
  box, which the bound reads from the text without shaping it
  (`projection_fuzz::drawn_bound`) — and it grown by a frame's `inset`, a
  `gap` for each ring inside its outermost and the line heights of those
  that lay glyphs are held within `EXTENT`
  (`projection_fuzz::outline_reach`). The loader holds an `inset`, a
  `gap`, an `offset` and a `min_size` only to the canvas bound (#364), and
  a ring that far out is past what the cap of a placement bounds the work
  of: the cap bounds its glyphs, and there each glyph read its path a
  thousand times when #374 was found. A `spacing` parts glyphs and moves
  no outline, and is not part of where a ring lies. Where a ring lies does
  not bound its work, so a `Repeat` ring's is part of the bound too
  (ruling B47.3): its glyphs, bounded before it is laid as its outline's
  perimeter over the least step placement can give a glyph of a shaped
  copy of its text, at any direction (`projection_fuzz::repeat_glyphs`),
  are held to `projection_fuzz::MOST_RING_GLYPHS`, the most whose work at
  a measured rate a glyph, laid once in each projection a check makes,
  fits the input's share — as the flow harnesses hold a ring to
  `MAX_RING_GLYPHS`; and a ring of text laid by halves, to the steps one
  of its lays may take, the share over the lays a check makes
  (`projection_fuzz::FRAME_STEPS_A_LAY`). The rates are measured, so every
  check holds each ring it lays to them
  (`projection_fuzz::rings_within_their_work`), and a fuzz run finds the
  input that breaks one. The shaper's `.notdef` passes are past any rate
  a sweep of drawn text measures, 2,200 steps each, so the rates do not
  hold a lay that may pay them (#387): one that shapes a line again — a
  frame's tabbed reshapes, its side ornament's shapings, a directional
  ring's shaping of its texts — where no one face of the font system maps
  all of that line (`projection_fuzz::may_lay_notdef`). Such a frame is
  excluded, not counted (`projection_fuzz::frame_may_shape_notdef`): it
  may shape the line dozens of times and no cap of the engine's holds
  them below a lay's share, so frames of text no one face draws beside an
  ornament or a `once` filler, or `Fit` with a tab — CI's own finding on
  CI's faces among them — are never projected by a check. A directional
  ring's one shaping is counted exactly: the bound shapes its texts, at
  the least size, which the charge does not depend on, and adds what that
  reshape charges (`projection_fuzz::directional_notdef_steps`). The
  check's own edit lays the map as edited, which the bound never read, so
  the check reads the bound again after each change and abandons a map
  its edit took out
  (`projection_fuzz::projection_left`). A map outside the bound is skipped
  and counted, as are, apart, those cut short and those an edit took out;
  the targets print the counts at every power of two and every 256 inputs,
  so even a slow run reports its skipped fraction; the suite holds the
  structured maps to fewer than half skipped. The engine bounds a
  placement and a frame, never a whole map (#316), which is why the bound
  is the harness's. It bounds the steps of laying glyphs and of
  untangling, a directional ring's `.notdef` passes, and the shaping:
  every full projection shapes every flow again, so a check holds what it
  hands the shaper and asks of the faces to a ceiling
  (`projection_fuzz::MAX_SHAPING`, #383), and a map with a text that could
  pass it in one shaping is outside the bound. `projection_edits` runs the
  oracle — the updated layers equal a full projection — after every step
  of a generated edit sequence: field and structural edits, a rebinding near
  the root, theme and palette changes, transaction stages, undos and
  redos. Both hold every text frame round a rectangle, sharp or rounded,
  to its outline (#400): no ink box a ring is answered as reaches into
  the node's plain rectangle grown by the frame's inset and the rings
  inside it (`projection_fuzz::rings_clear_their_outlines`); `repeat`
  rings, which design §6.4 pushes off by the ellipse in an ink's box, are
  not held.
- **TextFlow.** No panic; every glyph names its span (or the filler) and
  whole characters of its text; every metric, placed position and box
  size is finite; no placement exceeds `MAX_PLACED_GLYPHS`; a span
  pinned to a compiled family is drawn in that family's compiled faces
  but for a character none of them holds (R30). The generator draws
  every weight from 100 to 900, and the default face, first in the
  fallback, is variable across all of them (#228), so a span the matcher
  would let slip past its pin to another face of that weight does so on
  every machine. The host's faces come after every compiled one and none
  bears a compiled family's name, so what the sweep and the fuzz targets
  pin is drawn in the same faces wherever they run. The generator's face
  list, `faces()`, does not change, and a test holds it face by face: a choice
  picks a face modulo it, so a face added or removed moves every committed
  structured seed and finding to another face, and silently, since each
  still passes (a removal translates them, #407). Faces it lacks that a map
  can pin, the ornament fallback's two (#297) and the default face (#228),
  are drawn from `every_face()`, by
  flow_structured_every_face with seeds of its own and by
  `test_generated_flows_over_every_face_hold_every_flow_property`, whose
  precondition is that each of them is pinned. Every placement is held
  to the longest path placement lays (`MAX_PATH_LENGTH`, 2⁶³; #363,
  ruling B42.1): the harness measures each outline and curve itself, in
  `f64` from its own numbers and none of the engine's code. Along a path
  clearly past the limit nothing is laid and the placement names the
  reason (`RingLoss::TooLong`), where it has a glyph to lay — one rule
  for every kind of placement (`has_a_glyph_to_lay`); along one clearly
  within it the placement does not say so, and is owed what any path
  is; within a thousandth of the limit either way, only what every
  placement owes is held. The sweep's precondition is that it holds
  placements on both sides, and flow_structured has a seed just within
  the limit and one just past it. A far-out frame with sides lays them as
  its twin round the same outline at the origin does, no junction empty or
  kept short and no fewer copies than a bound the twin's count and the
  coordinates' spacing set, wherever the coordinates hold its glyphs apart
  (#362): held by the suite,
  `test_generated_far_frames_lay_their_sides_as_their_twins_at_the_origin`,
  over the frames the structured generator draws, with none of its other
  properties checked, and not by the targets, where a twin would be a
  second budgeted frame an input past the per-input bound below.
- **Glyph-layer mutations.** No panic; no non-finite box reaches an
  ancestor; a run's overrides are empty or exactly as long as its
  placed glyphs, whatever range is named; `same_state` is reflexive and
  interpolation total and exact at its ends; the journal reverts and
  replays exactly. The raw target mutates the tree a fixed choice
  sequence (`JSON_TREE`) builds, which a test holds to having what these
  properties can fail on: multi-glyph box and path runs, filler, boxes
  of positive size, and overrides already materialized.
- **Edits.** No panic, in the reader, the resolution, the request or
  the writer; a refusal names its JSON path under `edits[i]`; an edit
  that reads, run on a map, applies whole — and undo takes the map back
  to the byte — or is refused and leaves the map as it was; run
  animated through any progress it ends in the map and the history of
  the instant run.
- **Presentations.** No panic, in the reader, a start, a frame at any
  reading, a stop or a change made under what plays; a refusal names
  its JSON path under `presentations[i]`; a frame a million million
  milliseconds on is one frame's work, and `LIFECYCLE_MS` after a stop
  nothing plays; at every step the map saves to the bytes it saves to
  with nothing playing, its revision and history the same; and an edit
  built from the map itself and applied under what plays leaves the
  history, image for image, and the saved bytes it leaves with nothing
  playing, as do its undo and its redo — the differential of ruling
  D2.1 on #251, which `test_the_differential_reports_a_change_built_from_what_plays`
  shows red for an edit built from the map as it is drawn. A
  glyph-layer body's run mutations are not checked again here: the
  glyph-layer properties above hold for every run mutation, whatever
  spells it, so no body could turn such a check red.
- **Verbs.** No panic, in the reader, an invocation, a frame or a
  release; a refusal is under `verbs`; the map loads exactly when a
  reference model that shares no code with the loader accepts its verbs
  — every step one of the six kinds with the map's own names, every id
  one a node can carry, every wait within a minute, the calls acyclic
  and at most eight verbs deep, and at most 65,536 parts once they are
  expanded (ruling D3.1 on #252); an invocation reaches the performer
  at most as often as its verb has parts after expansion, and every run
  is over once its waits have passed; a step reaches no node the map
  lacks (D27); a span link loads, and a `set_link` applies, exactly when
  its scheme is `http`, `https` or `mailto` and it is no `mailto`
  naming a header outside RFC 6068's six (ruling D3.3); and a map that
  loads saves
  and reloads to the same bytes.
- **A drawn repository** (#463). No panic, in the reader, the choice or
  the composer; two readings give one model, each item after the one
  that holds it; every text is one line; every word of the model and of
  the map stands in the source; no map has more nodes than it was given,
  and every map loads.

**Where their tests live.** A property module is `pub`, in its
surface's tests tree (`format_fuzz`, `edit_fuzz`, `presentation_fuzz`, `verb_fuzz`,
`flow_fuzz`, `glyph_layer_fuzz`, `projection_fuzz`, and the choice
decoder `util::tests::choices`), because its functions
are the reusable surface: the fuzz targets call them from outside the
crate. The tests that hold those properties to account — sweeps, named
seeds, findings and their controls — are not reused, and live in a
`#[cfg(test)]` sibling of their module (`format_fuzz_tests`,
`edit_fuzz_tests`, `presentation_fuzz_tests`, `verb_fuzz_tests`, `flow_fuzz_tests`,
`glyph_layer_fuzz_tests`, `choices_tests`, `fuzz_seed_tests`,
`from_source_fuzz::tests`). A
`cfg(test)` tree carries no bench obligation
(`lib/baumhard/CONVENTIONS.md` §B8), so this is a stated rule, not an
exemption from the census: a fuzz property's test is a sibling, never a
plain `#[test]` beside the `pub` property it holds.

**Structure-aware means choices.** A structured target reads its bytes
as a sequence of choices (`util::tests::choices::Choices`: four bytes
each, zero once exhausted) and builds a value that is valid wherever it
chose to be, so the fuzzer works past the JSON syntax. The decoder is
baumhard's, so a structured finding replays in `./test.sh` from its
bytes, and the same generators run under a seeded source in the suite's
own sweeps (`test_generated_maps_hold_every_loader_property`,
`test_generated_flows_hold_every_flow_property`,
`test_generated_glyph_mutations_hold_every_property`,
`test_generated_edits_hold_every_property`,
`test_generated_presentations_hold_every_property`,
`test_generated_verbs_hold_every_property`). A seed is written
by hand with `choices::encode`, or taken from a sweep with
`Choices::replay`.

**Seeds.** `fuzz/seeds/<target>/` is the committed seed corpus: deep
chains with a link on every node, wide fans, dense rows (empty
sections, empty rings, far lines), one input per refusal the
reference model names, two per bounded field — one inside its bound
(a choice from the value just past it) and one past it, so a dropped
check fails on the seed itself — the authored mutation spellings of
`format/mutations.md` with hostile values, hostile strings. The run
script adds each surface's fixtures and findings where they live (the
format's fixtures, `maps/*.mandala.json`, the `fuzz_findings`
directories), never copied. `test_every_fuzz_seed_holds_its_targets_properties`
replays every committed seed through its target's properties and holds
the targets in `fuzz/fuzz_targets/`, their bin entries and its own table of
targets to one another, both ways.
`test_every_fuzz_input_fits_its_targets_max_len` holds every input the
script feeds a target to that target's `-max_len`, which libFuzzer
otherwise truncates to without a word. The
generated corpus (`fuzz/corpus/`) and crash artifacts are never
committed.

**Running one locally.**

```sh
cargo install cargo-fuzz --version 0.13.2 --locked   # once
scripts/fuzz.sh --list
scripts/fuzz.sh load_structured 900                 # 15 minutes
```

The script builds on the pinned nightly (rustup installs it on first
use), runs over the generated corpus, the seeds and the surface's own
inputs, and bounds every input: `-timeout`, `-rss_limit_mb` and a
`-max_len` per surface. It exits non-zero on a finding and leaves the
input in `fuzz/artifacts/<target>/`. Where the engine's own bound on an
input's work lies past the timeout, the harness bounds what it
generates instead, never the engine (rulings R44.2, R45, R46, R47). A
text frame's work — its tracking, shaping, inking and the rest, each
counted at a weight measured in one tracking step's time (R46.1) — is
bounded by its budget, `max(400,000, 3,000 × glyphs)` steps, and by
what its weights allow past it, one build's shaping and inking and a
lay of each line, its path's reads past one a cluster counted at
`TRACK_READS_A_STEP` to a step (#313, ruling B18.1 §2;
`frame_work_steps`, R47.2): the budget is read before
each build, reshape and lay, and before each copy of a side ornament,
which also holds back the cost of its arc's touch check at
`touch_looks` looks a box of the classes of height it can hold, its
glyphs' extents give or take what placing them where the frame lies
rounds them by (R48.2, R51.2, B46.1; `reachable_classes`), and the
most the copy may take, its path's reads counted at
`SIDE_READS_A_STEP` to a step (#313), so once it is spent nothing
runs that the overshoot does not count (the `PAST_BUDGET` grid in
`flow/tests/budget_tests.rs` holds every fit mode, span, kind of sides
and direction to it, a take that crosses the budget counted for the
part past it, R50.4). Every flow fuzz frame is held to that bound on
looks a box too, and every touch check to the classes held back for it,
a side arc's and `untouched`'s (B46.2), so a geometry that breaks either
is a finding: the check's
looks are the inks near each box, whatever the tallest (R50.1), and a
few for each class of height (R51.2), and flow_structured draws texts
of up to sixteen sizes over the whole font-size window (`mixed_sizes`,
R51.2) and long mixed side ornaments, up to 200 bytes of a wide glyph
among thin ones (`long_ornament`, R50.3), the ornament cut
until a frame of no text beside it fits, and then the frame's text, to
leave their shaping and inking room within the per-input bound below
(`sides_in_time`, `framed`). A frame round an outline whose halves
cannot be measured keeps R27's placement, and there shapes its text
with its `Once` filler appended before it first reads its budget: that
shaping, `.notdef` passes and all, is counted past the budget too,
predicted by the function the engine's branch calls
(`halves::filler_steps`) and held to the charge the frame records
(`Trace::filled`); a filler whose shaping leaves no frame of no text
within its share is left off, and counted (`filler_in_time`, #387).
A glyph no compiled face holds shapes as a
host face holds it, or as a `.notdef`, weighed 2,200 steps, where none
does — on CI, which has few host faces — so a harness counts what it
shapes on the host it runs on, and a fixture names glyphs the compiled
faces hold: the default face's (#228), and the ornament fallback's
(`format/fonts.md` "Fallback"), which come before any host face. To see
what CI sees, point `FONTCONFIG_FILE` at a config whose one `<dir>` is
empty: the host's faces are then not loaded, and the compiled ones
alone remain. A counted step costs at
most `ASAN_STEP_NANOS`, 32.3 µs — the most measured, 21.5 µs, times
1.5 — under the ASan build (`flow_fuzz.rs` says how it was measured).
An input's worst case is the sum of its frames' work at that cost, and
it is held to `INPUT_WORK_MICROS`, 15 s, three quarters of the 20 s
`-timeout`: 464,396 steps. Two frames at the 400,000-step floor alone
take 25.8 s, so each flow target lays one frame an input
(`RAW_FRAMES`, `STRUCTURED_FRAMES`; flow_raw draws the frame's fit mode
from its input). A `Repeat` ring round an outline is budgeted as a
frame is (#310) — by the glyphs it will lay, its work counted in its
path's reads and the glyphs it sets, its reading-order lay held back
for as its copies are laid, past its budget at most its setup and one
cluster (`ring_work_steps`), and for a ring laid by direction its
reshape and inking, which its lay charges before it reads its budget —
`.notdef` passes and all — and which the harnesses predict
(`flow::setup_steps`), laying it by its spans alone where they leave no
cap within an input (#387) — so it is an input's one frame too:
flow_structured lays it as its outline's, and flow_raw draws it in
place of its frame one input in four. The harnesses lay it at most
`MAX_RING_GLYPHS` (154) glyphs, the most whose budget fits an input
(rulings B17.2a, B17.2b): its whole text round its whole outline, so
that a ring far from the origin is walked there, over fewer glyphs,
where a map's cap would budget it 26,214,400 steps. Every placement
along an open path, and a connector's whole-glyph pattern
(`place_pitched`), is budgeted as a ring is since #313, so each is an
input's one budgeted placement as well: flow_raw lays one along its line
in place of its frame one input in four that draws no ring (`raw_line`),
and flow_structured lays one along its curve, its fit mode's or, one
time in two, its whole-glyph pattern — each at the most glyphs whose work
fits an input (`open_cap`, `pitched_cap`), its whole text and path laid.
A placement along an open path counts its reshapes in its work since
#387 — a `Fit`'s, one a round, and a `Once` filler's shaping with the
text, `.notdef` passes and all — reading its budget before each further
round, so at most one runs past it: the harnesses predict that one
(`place::path_reshape_steps`), hold the placement to it
(`Trace::reshaped`) and count it in the cap, and where no cap holds its
whole text they cut the text until one does, or lay a `Once` with no
filler where its filler's shaping leaves no cap even for no text, and
count it (`open_in_time`). The projection harness holds every lay of
a ring and of a connector's or a link's body to that lay's own bound
(#397), each recorded with what it took (`stages::RING_LAYS`,
`place::OPEN_LAYS`; a body's bound is `OpenLay::allowed`): held to the
most any other of its map may take, a short one past its bound hides
behind a long one.
flow_structured draws, one time in four, its outline or its curve far
from the origin, from 10⁶ to 10²² (`far_out`): a far frame with sides, its
side ornament's lays counting their path reads (#313), and a far
`Repeat` along a path one time in two. The frame's
text is cut until the frame's work fits
(`fits_in_time`): at most `MAX_FRAME_GLYPHS` (151) glyphs of a text in
one face, 464,172 steps, 14.99 s, and fewer of a text the shaper must
search every face for. `test_each_flow_harness_lays_an_input_in_three_quarters_of_the_timeout`
computes it from those constants, and every input holds its own frames
to it. A committed finding replays in the frame it was found in: a raw
one in every fit mode it was found among (`check_flow_bytes_in_every_fit`),
each its text cut as at R44 (`FOUND_FRAME_GLYPHS`, 320), and a
structured one likewise (`check_flow_structured_as_found`). Since R44.4
the fuzzers draw a frame's ring layout from the input, and a finding's
bytes draw one too, though every committed finding was found over whole
halves with no sides: a replay lays each frame in both
`RingLayout::whole()` and the layout its bytes draw (`laid_layouts`). A real map's frame places
its whole text. Running a fuzzer is not
benchmarking — CLAUDE.md §6 still holds, and a run is never cited as a
performance number.

**A finding becomes a regression test, then a fix.**

1. Minimize it: from `fuzz/`, `cargo fuzz tmin <target> <artifact>` —
   or by hand, to the smallest input that still shows the symptom.
2. Commit it beside its surface's other findings
   (`lib/baumhard/src/document/tests/fuzz_findings/`, and the `flow`
   and `gfx_structs` ones), named after the symptom, or inline it in the
   test when it is a few characters.
3. Write the stable test that replays it and pins the symptom, in the
   surface's fuzz test module, and add the file to that module's list of
   findings so the whole property set replays it too.
4. Run its negative control (§T13.2): with the fix reverted the test is
   red for the reason its message gives. The pull request says so.
5. Fix it in the code that owns it. **Never weaken a check** — a
   property, a bound, a loader refusal — to make a target pass.

**CI.** `.github/workflows/fuzz.yml` runs every target as a matrix:
on a pull request that touches a fuzzed surface or the fuzzing (a
smoke: 60 seconds a target, 300 during V1, until the switch-over), and
nightly for 900 seconds a target from the corpus the last nightly run
saved, saving it back minimized. The nightly trigger is live only once
V1 is on `main`. Neither is a required check, and a finding fails its
job with the input uploaded; the pull request fixes it before merge.

**The standing rule** (design §20 rule 10). From V1-B8 on, a sub-issue
that adds or changes an untrusted-input surface ships its fuzz target in
the same pull request, with the properties that apply and a seed
corpus, its properties in a baumhard tests tree and a row in the table
above. The surfaces named so far: the loader (V1-B8), TextFlow's shaping
and placement of arbitrary strings (V1-B8), authored glyph-layer
mutations (V1-B8, for B6), edits and presentations in a map (V1-D1,
V1-D2), verbs, triggers and links in a map (V1-D3), IPC frames of
protocol 2 (V1-E2), and the projection of any loaded document, which
V1-B7 added to the loader's targets, with `projection_edits` beside them.
