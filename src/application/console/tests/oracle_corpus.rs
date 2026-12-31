// SPDX-License-Identifier: MPL-2.0

//! The corpus the differential oracle runs.

use super::oracle::Sel;

/// `(selection fixture, input line)` — every line is executed and
/// its outcome compared against the pinned signature.
pub const EXEC_CORPUS: &[(Sel, &str)] = &[
    // help
    (Sel::Node, "help"),
    (Sel::Node, "help all"),
    (Sel::Node, "help color"),
    (Sel::Node, "help font"),
    (Sel::Node, "help nope"),
    // `help` declares no keys and one slot. These four used to
    // print as though the kv or the second word were not typed —
    // the full listing, then `color`'s usage three times — because
    // `help` was the one verb whose execute never called
    // `kvs::read_strict` (#156). A kv in the slot, after it, ahead
    // of it, and a second positional.
    (Sel::Node, "help color=1"),
    (Sel::Node, "help color section=2"),
    (Sel::Node, "help bg=x color"),
    (Sel::Node, "help color extra"),
    // fps
    (Sel::Node, "fps"),
    (Sel::Node, "fps on"),
    (Sel::Node, "fps off"),
    (Sel::Node, "fps debug"),
    (Sel::Node, "fps nope"),
    // mode
    (Sel::Node, "mode"),
    (Sel::Node, "mode default"),
    (Sel::Node, "mode resize"),
    (Sel::Node, "mode node-edit"),
    (Sel::Node, "mode nope"),
    // open / new / save
    (Sel::Node, "open"),
    // The same count, one slot along: `open` declares a path and
    // refuses a second one instead of loading the first in silence.
    (Sel::Node, "open a.mandala.json b.mandala.json"),
    (Sel::Node, "save"),
    (Sel::Node, "new"),
    (Sel::Node, "help ALL"),
    (Sel::Node, "help BORDER"),
    (Sel::Node, "fps ON"),
    (Sel::Node, "mode DEFAULT"),
    // screenshot — the verb only reads the line; a well-formed one is a
    // silent `OK` whose whole behavior is the side effect the signature
    // drops (the engine runs in the executor, against a renderer).
    (Sel::None, "screenshot"),
    (
        Sel::None,
        "screenshot shot.png width=640 height=360 scale=2 frame=fit sidecar=off",
    ),
    (Sel::None, "screenshot width=640"),
    (Sel::None, "screenshot frame=1,2,3"),
    (Sel::None, "screenshot space=surface"),
    (Sel::None, "screenshot overwrite=yes"),
    (Sel::None, "screenshot a.png b.png"),
    (Sel::None, "screenshot region=0,0,1,1"),
    // record — the verb only reads the line, so a well-formed one is a
    // silent OK and a malformed one is refused with the reason.
    (Sel::None, "record"),
    (Sel::None, "record start"),
    (
        Sel::None,
        "record start dir=frames fps=12 max_frames=240 width=640 height=360 frame=fit",
    ),
    (Sel::None, "record stop"),
    (Sel::None, "record pause"),
    (Sel::None, "record start fps=fast"),
    (Sel::None, "record start width=640"),
    (Sel::None, "record start space=surface"),
    (Sel::None, "record stop fps=30"),
    // clock — the verb only reads the line, so a well-formed one is a
    // silent OK (the switch and the step run in the executor) and a
    // malformed one is refused with the reason, at IPC's bounds.
    (Sel::None, "clock"),
    (Sel::None, "clock status"),
    (Sel::None, "clock virtual"),
    (Sel::None, "clock real"),
    (Sel::None, "clock step ms=500"),
    (Sel::None, "clock step frames=30"),
    (Sel::None, "clock step"),
    (Sel::None, "clock step ms=16 frames=1"),
    (Sel::None, "clock step ms=0"),
    (Sel::None, "clock step frames=fast"),
    (Sel::None, "clock pause"),
    (Sel::None, "clock real ms=5"),
    // The field verbs (V1-C5): an unknown key is the engine's refusal;
    // a line that edits reports it, or the reason it applied nothing.
    (Sel::Node, "node x=1"),
    (Sel::TwoSectionNode, "section x=1"),
    (Sel::Node, "color x=1"),
    (Sel::Node, "font x=1"),
    (Sel::Node, "zoom x=1"),
    (Sel::Node, "node fit"),
    (Sel::Node, "node shape=ellipse opacity=0.5"),
    (Sel::Node, "node edit"),
    (Sel::TwoSectionNode, "section text hi"),
    (Sel::TwoSectionNode, "section text hi section=1"),
    (Sel::TwoSectionNode, "section move dx=1 x=2"),
    (Sel::TwoSectionNode, "section edit"),
    (Sel::Node, "color text=#ff0000"),
    (Sel::Node, "color text=red"),
    (Sel::Path, "color ring=#ff0000"),
    (Sel::Node, "color pick"),
    (Sel::Node, "font weight=bold italic=true"),
    (Sel::Node, "font family=\"Nope Sans\""),
    (Sel::Node, "zoom min=0.5 max=2"),
    (Sel::Node, "zoom clear"),
    (Sel::Node, "frame"),
    (Sel::Node, "frame on"),
    (Sel::Node, "frame start=top"),
    // The staged arm of the extra-positional sentence: `frame` has a
    // `preview` subverb beside its kv form.
    (Sel::Node, "frame on extra"),
    (Sel::Node, "frame ring add text=hi"),
    (Sel::Node, "frame ring 9 text=hi"),
    (Sel::Node, "frame commit"),
    (Sel::Node, "range 0 2 weight=bold"),
    (Sel::Node, "range 2 2 weight=bold"),
    (Sel::Node, "theme"),
    (Sel::Node, "theme variant nope"),
    (Sel::Node, "defaults frame.fit=repeat"),
    (Sel::Node, "defaults frame.nope=1"),
    // The path verbs (V1-C6): an unknown key is the engine's refusal; a
    // line that edits reports it, or the reason it applied nothing — a
    // connector asked for a link kind is declined (D22).
    (Sel::Path, "path x=1"),
    (Sel::Path, "path"),
    (Sel::Path, "path content=\u{b7}"),
    (Sel::Path, "path anchors=top"),
    (Sel::Path, "path anchors=top,nowhere"),
    (Sel::Path, "path crossings=3"),
    (Sel::Path, "path crossings=13"),
    (Sel::Path, "path crossings=two"),
    (Sel::Path, "path straight"),
    (Sel::Path, "path STRAIGHT"),
    (Sel::Path, "path curve x=1"),
    (Sel::Path, "path cap"),
    (Sel::Path, "path cap start=< end=none"),
    (Sel::Path, "path nope"),
    (Sel::Multi, "path reset"),
    (Sel::Path, "path far on"),
    (Sel::Path, "link"),
    // The last of a repeated key is the one read (`kvs::value`): the
    // two orders answer apart.
    (Sel::Path, "path visible=true visible=bogus"),
    (Sel::Path, "path visible=bogus visible=true"),
    (Sel::Path, "label x=1"),
    (Sel::Path, "label text=hi t=end"),
    (Sel::Path, "label text=hi t=2"),
    (Sel::Path, "label DELETE"),
    (Sel::Path, "path far"),
    (Sel::Node, "link x"),
    (Sel::Node, "link 1 near"),
    // A multi-selection of nodes reaches the same refusals as one node.
    (Sel::Multi, "node x=1"),
    (Sel::Multi, "mode resize"),
    // edit — the verb only reads the line; the executor runs it against
    // the edit registry, so a well-formed one is a silent OK.
    (Sel::Node, "edit"),
    (Sel::Node, "edit list"),
    (Sel::Node, "edit LIST"),
    (Sel::Node, "edit apply flower 1 2"),
    (Sel::Node, "edit apply"),
    (Sel::Node, "edit apply flower x"),
    (Sel::Node, "edit help"),
    (Sel::Node, "edit inspect cascade extra"),
    (Sel::Node, "edit nope"),
    // present — as `edit`: the verb only reads the line, and the
    // executor runs it against the presentation registry on the app
    // clock.
    (Sel::Node, "present"),
    (Sel::Node, "present list"),
    (Sel::Node, "present LIST"),
    (Sel::Node, "present start lift 1 2"),
    (Sel::Node, "present stop lift"),
    (Sel::Node, "present start"),
    (Sel::Node, "present stop lift x"),
    (Sel::Node, "present list extra"),
    (Sel::Node, "present nope"),
    // the editors (V1-C8)
    (Sel::TwoSectionNode, "section edit section=0"),
    (Sel::Node, "frame ring 0 edit"),
    (Sel::Node, "frame ring 0 edit text=x"),
    (Sel::Path, "path edit"),
    (Sel::Path, "path label edit"),
    (Sel::Path, "path label nope"),
    (Sel::Multi, "node edit"),
];

/// `(selection fixture, input line)` — the completion popup for
/// each line (cursor at end of line) is compared against the
/// pinned signature.
pub const COMPLETION_CORPUS: &[(Sel, &str)] = &[
    (Sel::Node, ""),
    (Sel::Node, "co"),
    (Sel::Path, "b"),
    (Sel::Node, "help "),
    (Sel::Node, "help co"),
    (Sel::Node, "help a"),
    (Sel::Path, "path "),
    (Sel::Path, "path co"),
    (Sel::Path, "path content="),
    (Sel::Path, "path fit="),
    (Sel::Path, "path visible="),
    (Sel::Path, "path cap "),
    (Sel::Path, "path cap start="),
    (Sel::Path, "link "),
    (Sel::Path, "path far "),
    (Sel::Node, "link 1 "),
    (Sel::Node, "color "),
    (Sel::Node, "color text="),
    (Sel::Node, "color picker "),
    (Sel::Node, "color ri"),
    (Sel::Node, "font "),
    (Sel::Node, "font size="),
    (Sel::Node, "font weight="),
    (Sel::Node, "font it"),
    (Sel::Node, "fps "),
    (Sel::Node, "fps o"),
    (Sel::Path, "label "),
    (Sel::Path, "label t="),
    (Sel::Path, "label text="),
    (Sel::Node, "mode "),
    (Sel::Node, "mode d"),
    (Sel::Node, "help bg=x "),
    (Sel::Node, "help x="),
    (Sel::Node, "node "),
    (Sel::Node, "node r"),
    (Sel::Node, "open "),
    (Sel::Node, "save "),
    (Sel::Node, "new "),
    (Sel::TwoSectionNode, "section "),
    (Sel::TwoSectionNode, "section m"),
    (Sel::TwoSectionNode, "section move "),
    (Sel::TwoSectionNode, "section resize "),
    // The popup half of the same defect: `fill` is behind the
    // cursor, so the only form still in play is the one that reads
    // `section=` alone — and the two size keys are offered anyway.
    (Sel::TwoSectionNode, "section resize fill "),
    (Sel::TwoSectionNode, "section text "),
    (Sel::TwoSectionNode, "section add "),
    (Sel::TwoSectionNode, "section split "),
    (Sel::TwoSectionNode, "section show "),
    (Sel::TwoSectionNode, "section delete "),
    (Sel::TwoSectionNode, "section edit "),
    (Sel::TwoSectionNode, "section show section="),
    (Sel::TwoSectionNode, "section align="),
    (Sel::Node, "node shape="),
    (Sel::Node, "frame "),
    (Sel::Node, "frame direction="),
    (Sel::Node, "frame fit="),
    (Sel::Node, "frame ring "),
    (Sel::Node, "frame ring 0 "),
    (Sel::Node, "frame ring 0 color="),
    (Sel::Node, "frame span="),
    (Sel::Node, "frame sides="),
    (Sel::Node, "frame preview "),
    (Sel::Node, "range "),
    (Sel::Node, "theme "),
    (Sel::Node, "defaults fr"),
    (Sel::Node, "zoom "),
    (Sel::Node, "zoom c"),
    (Sel::Node, "zoom min="),
    (Sel::Node, "zoom max="),
    (Sel::Node, "color PICKER "),
    (Sel::Node, "font LI"),
    (Sel::Node, "fps O"),
    (Sel::Path, "label DE"),
    (Sel::Path, "path ST"),
    (Sel::Node, "mode D"),
    (Sel::Node, "node R"),
    (Sel::Node, "frame RING "),
    (Sel::Node, "frame PREVIEW "),
    (Sel::Node, "help AL"),
    (Sel::Node, "zoom C"),
    // The exact half: a kv key filters case-sensitively because the
    // verb matches it that way, so an upper-case key offers nothing
    // rather than offering a row the verb would reject.
    // screenshot
    (Sel::None, "screenshot "),
    (Sel::None, "screenshot frame="),
    (Sel::None, "screenshot sidecar="),
    // record
    (Sel::None, "re"),
    (Sel::None, "record "),
    (Sel::None, "record start "),
    (Sel::None, "record start frame="),
    (Sel::None, "clock "),
    (Sel::None, "clock step "),
    // edit
    (Sel::None, "ed"),
    (Sel::None, "edit "),
    (Sel::None, "edit apply "),
    // present
    (Sel::None, "pres"),
    (Sel::None, "present "),
    (Sel::None, "present start "),
];

/// The one outcome whose tail this machine chose rather than the
/// console — pinned as a prefix, with the host-dependent bytes
/// left off the end.
///
/// Rust's `Display` for `io::Error` goes through `libc::strerror_r`, so
/// the words after the path are glibc's and are
/// `LC_MESSAGES`-sensitive: the same `open` of the same missing
/// file reads "No such file or directory" under `LC_ALL=C` and
/// something else under a translated locale. Pinning through the
/// errno string would assert the tester's locale, not the
/// console's behavior. The prefix that stops short of it is not
/// vacuous — it is every byte the console itself contributes, so
/// it pins `open.rs`'s `"open: {message}"` wrapper and
/// `MindMapDocument::load`'s `"{path}: could not read: "` inside it,
/// and a change to either fails this row.
///
/// **Prefix matching is the weaker check, so exactly one row gets
/// it**: every other readout in [`EXEC_CORPUS`] is made of the
/// console's own bytes and is pinned whole.
pub const EXEC_PREFIX_CORPUS: &[(Sel, &str)] = &[(Sel::Node, "open /nonexistent-dir-xyz/x.mandala.json")];
