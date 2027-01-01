// SPDX-License-Identifier: MPL-2.0

//! `frame ring <i> colors=`, `color=` and `font=`: what each makes of a
//! ring's spans, and `frame show`, which reads them back (#255, rulings
//! B75.2 to B75.4).
//!
//! **The expectations are written by hand**, as the ring each line must
//! save to and the lines `frame show` must print, never read back from
//! the code that makes them (TEST_CONVENTIONS §T13 rule 2).

use baumhard::document::element::DocKind;
use baumhard::document::ids::NodeIdent;
use baumhard::document::values::FitMode;
use baumhard::document::writer::DEFAULT_HISTORY_LIMIT;

use super::ring_cycle_tests::{bytes, cycle, holds};
use super::tests::run_line;
use crate::application::document::MindMapDocument;
use crate::application::fields::values;
use crate::application::view::inspect::children_of_kind;
use crate::application::view::MapView;

/// A map of one node whose frame, `fit` its own, holds the ring `ring`.
fn map(fit: &str, ring: &str) -> String {
    format!(
        r##"{{
  "format": 1,
  "name": "Ring colors",
  "theme": {{
    "active": "dark",
    "variants": {{
      "dark": {{
        "ink": "#eeeeee"
      }}
    }}
  }},
  "nodes": [
    {{
      "id": 1,
      "position": [0.0, 0.0],
      "sections": [{{"spans": [{{"text": "a node"}}]}}],
      "frame": {{"fit": "{fit}", "rings": [{ring}]}}
    }}
  ]
}}
"##
    )
}

/// `json`, loaded, with the nodes `idents` selected.
fn doc(json: &str, idents: &[u32]) -> MindMapDocument {
    let mut doc = MindMapDocument::from_json_str(json, None, DEFAULT_HISTORY_LIMIT).expect("the map loads");
    let ids: Vec<_> = idents
        .iter()
        .map(|&ident| doc.doc().node_by_ident(NodeIdent(ident)).expect("the node"))
        .collect();
    doc.selection.set(ids);
    doc
}

/// `"rings": [{"spans": …}]` of the spans `(text, color)`.
fn spans(spans: &[(&str, &str)]) -> String {
    let each: Vec<String> = spans
        .iter()
        .map(|(text, color)| format!(r#"{{"text": "{text}", "color": "{color}"}}"#))
        .collect();
    format!(r#""spans": [{}]"#, each.join(", "))
}

const R: &str = "#ff0000";
const G: &str = "#00ff00";
const B: &str = "#0000ff";

/// **`colors=` deals the colors over a ring's visible glyphs in order,
/// and a ring that repeats is written out until they come out even**, so
/// the copy after the last color begins with the first; `color=` and
/// `font=` are the whole ring's, and `color=` gives back the short text.
/// Each line makes exactly the ring written here, in one entry that one
/// undo takes back.
///
/// Controls (each seen red, then reverted, at the first case it breaks):
/// the text never written out — "three colors on one glyph"; written out
/// as many times as there are colors, common factor or not — "two letters,
/// four colors"; white space given a color of its own — "three colors on
/// one glyph", `✦ ` being two clusters; a ring of another fit written out
/// too — "a text drawn once"; the text not cut to its shortest first —
/// "dealt again"; the list not cut to its shortest cycle — "a list that
/// repeats itself"; the span's style dropped — "a span's own weight
/// stays"; `color=` leaving the text as long as it was — "one color
/// again"; the ring's fit read before the line sets it — "a fit on the
/// same line"; `color=` reading only the fit the line leaves — "a fit,
/// then one color" and, that case taken out, "one color, then a fit";
/// reading only the one it finds — "a fit given to a ring drawn once";
/// `colors=` dealt over the copies — "a fit and new colors over the
/// copies"; a text of one span cut down too — "a text of one span is the
/// author's"; `font=` leaving a span its own — "a font and colors at
/// once".
#[test]
fn test_a_rings_colors_and_font_are_what_the_line_says() {
    let star = r#"{"spans": [{"text": "✦ "}]}"#;
    let abc = |fit: &str, body: String| format!("{{{fit}{body}}}");
    let three = abc("", spans(&[("✦ ", R), ("✦ ", G), ("✦ ", B)]));
    let boxed = r#""vertical": "│", "corners": ["┌", "┐", "┘", "└"]"#;
    let light = format!(r#"{{"spans": [{{"text": "─"}}], {boxed}}}"#);
    // What it shows, the frame's fit, the ring before, the line after
    // `frame ring 0 `, the ring it makes.
    let cases: Vec<(&str, &str, &str, String, String)> = vec![
        (
            "three colors on one glyph",
            "repeat",
            star,
            format!("colors={R},{G},{B}"),
            three.clone(),
        ),
        (
            "two letters, four colors",
            "repeat",
            r#"{"spans": [{"text": "ab"}]}"#,
            format!("colors={R},{G},{B},#111111"),
            abc("", spans(&[("a", R), ("b", G), ("a", B), ("b", "#111111")])),
        ),
        (
            "white space takes none",
            "repeat",
            r#"{"spans": [{"text": "ab  c "}]}"#,
            format!("colors={R},{G}"),
            abc(
                "",
                spans(&[("a", R), ("b  ", G), ("c ", R), ("a", G), ("b  ", R), ("c ", G)]),
            ),
        ),
        (
            "white space at the start is the first glyph's",
            "repeat",
            r#"{"spans": [{"text": " ab"}]}"#,
            format!("colors={R},{G}"),
            abc("", spans(&[(" a", R), ("b", G)])),
        ),
        (
            "a text drawn once",
            "repeat",
            r#"{"fit": "once", "spans": [{"text": "ab cd"}]}"#,
            format!("colors={R},{G},{B}"),
            abc(
                r#""fit": "once", "#,
                spans(&[("a", R), ("b ", G), ("c", B), ("d", R)]),
            ),
        ),
        (
            "a list that repeats itself",
            "repeat",
            star,
            format!("colors={R},{G},{R},{G}"),
            abc("", spans(&[("✦ ", R), ("✦ ", G)])),
        ),
        (
            "neighbors of one color are one span",
            "repeat",
            star,
            format!("colors={R},{R},{G}"),
            abc("", spans(&[("✦ ✦ ", R), ("✦ ", G)])),
        ),
        (
            "a theme's variable",
            "repeat",
            star,
            format!("colors=var(ink),{R}"),
            abc("", spans(&[("✦ ", "var(ink)"), ("✦ ", R)])),
        ),
        (
            "a span's own weight stays",
            "repeat",
            r#"{"spans": [{"text": "a", "weight": "bold"}, {"text": "b"}]}"#,
            format!("colors={R},{G},{B}"),
            format!(
                r#"{{"spans": [{}]}}"#,
                [("a", R), ("b", G), ("a", B), ("b", R), ("a", G), ("b", B)]
                    .map(|(text, color)| match text {
                        "a" => format!(r#"{{"text": "a", "color": "{color}", "weight": "bold"}}"#),
                        _ => format!(r#"{{"text": "b", "color": "{color}"}}"#),
                    })
                    .join(", ")
            ),
        ),
        (
            "dealt again",
            "repeat",
            &three,
            format!("colors={R},{G}"),
            abc("", spans(&[("✦ ", R), ("✦ ", G)])),
        ),
        (
            "one color again",
            "repeat",
            &three,
            "color=#123456".to_string(),
            r##"{"color": "#123456", "spans": [{"text": "✦ "}]}"##.to_string(),
        ),
        (
            "the frame's color again",
            "repeat",
            &three,
            "color=reset".to_string(),
            star.to_string(),
        ),
        (
            "a fit, then one color",
            "repeat",
            &three,
            "fit=once color=#123456".to_string(),
            r##"{"fit": "once", "color": "#123456", "spans": [{"text": "✦ "}]}"##.to_string(),
        ),
        (
            "one color, then a fit",
            "repeat",
            &three,
            "color=#123456 fit=once".to_string(),
            r##"{"fit": "once", "color": "#123456", "spans": [{"text": "✦ "}]}"##.to_string(),
        ),
        (
            "a fit given to a ring drawn once",
            "repeat",
            r##"{"fit": "once", "spans": [{"text": "a", "color": "#ff0000"}, {"text": "a"}]}"##,
            "fit=repeat color=#123456".to_string(),
            r##"{"fit": "repeat", "color": "#123456", "spans": [{"text": "a"}]}"##.to_string(),
        ),
        (
            "a fit and new colors over the copies",
            "repeat",
            &three,
            format!("fit=once colors={G},{B}"),
            abc(r#""fit": "once", "#, spans(&[("✦ ", G)])),
        ),
        (
            "a text of one span is the author's",
            "repeat",
            r#"{"spans": [{"text": "aa"}]}"#,
            format!("fit=once colors={R},{G}"),
            abc(r#""fit": "once", "#, spans(&[("a", R), ("a", G)])),
        ),
        (
            "a new text and its colors",
            "repeat",
            &three,
            format!("text=·- colors={R},{G}"),
            abc("", spans(&[("·", R), ("-", G)])),
        ),
        (
            "a fit on the same line",
            "repeat",
            r#"{"spans": [{"text": "ab"}]}"#,
            format!("fit=spread colors={R},{G},{B}"),
            abc(r#""fit": "spread", "#, spans(&[("a", R), ("b", G)])),
        ),
        (
            "a fit given up on the same line",
            "repeat",
            r#"{"fit": "spread", "spans": [{"text": "ab"}]}"#,
            format!("fit=reset colors={R},{G},{B}"),
            abc(
                "",
                spans(&[("a", R), ("b", G), ("a", B), ("b", R), ("a", G), ("b", B)]),
            ),
        ),
        (
            "a box keeps its sides and corners",
            "repeat",
            &light,
            format!("colors={R},{G}"),
            format!("{{{}, {boxed}}}", spans(&[("─", R), ("─", G)])),
        ),
        (
            "a font is the whole ring's",
            "repeat",
            r##"{"spans": [{"text": "a", "font": "LiberationMono"}, {"text": "b", "color": "#ff0000"}]}"##,
            "font=\"LiberationSerif\"".to_string(),
            r##"{"font": "LiberationSerif", "spans": [{"text": "a"}, {"text": "b", "color": "#ff0000"}]}"##
                .to_string(),
        ),
        (
            "a font and colors at once",
            "repeat",
            r#"{"spans": [{"text": "a", "font": "LiberationMono"}]}"#,
            format!("font=\"LiberationSerif\" colors={R},{G}"),
            abc(r#""font": "LiberationSerif", "#, spans(&[("a", R), ("a", G)])),
        ),
        (
            "the frame's font again",
            "repeat",
            r#"{"font": "LiberationMono", "spans": [{"text": "a"}]}"#,
            "font=reset".to_string(),
            r#"{"spans": [{"text": "a"}]}"#.to_string(),
        ),
    ];
    for (what, fit, before, line, after) in &cases {
        let mut doc = doc(&map(fit, before), &[1]);
        assert_eq!(
            bytes(&doc),
            map(fit, before),
            "{what}: precondition: in the saver's spelling"
        );
        holds(&mut doc, what, &map(fit, after), |doc| {
            run_line(doc, &format!("frame ring 0 {line}")).expect(what);
        });
    }
}

/// Two rings of one text and two fits, given one list: each is dealt as
/// its own fit draws it, in one entry. Two of one text and two weights
/// each keep their own.
///
/// Controls (each seen red, then reverted): every ring given what the
/// first one's fit makes — node 2 is written out; rings of one text given
/// the first one's spans — node 2's weight is lost.
#[test]
fn test_each_ring_is_dealt_for_the_fit_it_is_drawn_with() {
    let node = |id: u32, fit: &str, body: &str| {
        format!(
            r#"    {{
      "id": {id},
      "position": [{}.0, 0.0],
      "frame": {{"fit": "{fit}", "rings": [{{{body}}}]}}
    }}"#,
            id * 100
        )
    };
    let whole = |fit: &str, a: &str, b: &str| {
        format!(
            "{{\n  \"format\": 1,\n  \"name\": \"t\",\n  \"nodes\": [\n{},\n{}\n  ]\n}}\n",
            node(1, "repeat", a),
            node(2, fit, b)
        )
    };
    let bare = r#""spans": [{"text": "a"}]"#;
    let mut doc = doc(&whole("spread", bare, bare), &[1, 2]);
    assert_eq!(
        bytes(&doc),
        whole("spread", bare, bare),
        "precondition: in the saver's spelling"
    );
    let want = whole("spread", &spans(&[("a", R), ("a", G)]), &spans(&[("a", R)]));
    holds(&mut doc, "two fits", &want, |doc| {
        run_line(doc, &format!("frame ring 0 colors={R},{G}")).expect("applies");
    });

    let bold = r#""spans": [{"text": "a", "weight": "bold"}]"#;
    let mut doc = self::doc(&whole("repeat", bare, bold), &[1, 2]);
    let bold = format!(
        r#""spans": [{{"text": "a", "color": "{R}", "weight": "bold"}}, {{"text": "a", "color": "{G}", "weight": "bold"}}]"#
    );
    let want = whole("repeat", &spans(&[("a", R), ("a", G)]), &bold);
    holds(&mut doc, "two weights", &want, |doc| {
        run_line(doc, &format!("frame ring 0 colors={R},{G}")).expect("applies");
    });
}

/// A box in changing colors is still that box: a new text of a box takes
/// its sides and corners along (#338), and the cycle goes on to the next
/// box, in the ring's one color.
///
/// Control (seen red, then reverted): a box known by one glyph of its
/// text alone — the cycle starts over at the light box, and the new text
/// keeps the light sides.
#[test]
fn test_a_box_in_changing_colors_is_still_that_box() {
    let ring = |level: &str, sides: &str, corners: &str| {
        let corners: Vec<String> = corners.chars().map(|c| format!("\"{c}\"")).collect();
        format!(
            r#"{{{level}, "vertical": "{sides}", "corners": [{}]}}"#,
            corners.join(", ")
        )
    };
    let light = ring(&spans(&[("─", R), ("─", G)]), "│", "┌┐┘└");
    let mut one = doc(&map("repeat", &light), &[1]);
    let heavy = ring(r#""spans": [{"text": "━"}]"#, "┃", "┏┓┛┗");
    holds(&mut one, "the cycle", &map("repeat", &heavy), cycle);

    let mut one = doc(&map("repeat", &light), &[1]);
    let heavy = ring(&spans(&[("━", R), ("━", G)]), "┃", "┏┓┛┗");
    holds(&mut one, "a new text", &map("repeat", &heavy), |doc| {
        run_line(doc, &format!("frame ring 0 text=━ colors={R},{G}")).expect("applies");
    });
}

/// **A ring is dealt as many spans as one path places glyphs** (#424):
/// 257 letters in 255 colors come out even after 65,535 glyphs, each a
/// span of its own, and are written out.
///
/// Control, seen red, then reverted: the spans held to 4,096.
#[test]
fn test_a_ring_is_dealt_a_span_for_every_glyph_it_may_hold() {
    let long: String = (0..257u32).filter_map(|i| char::from_u32(0x4e00 + i)).collect();
    let many: Vec<String> = (0..255).map(|i| format!("#0000{i:02x}")).collect();
    let ring = format!(r#"{{"spans": [{{"text": "{long}"}}]}}"#);
    let mut doc = doc(&map("repeat", &ring), &[1]);
    run_line(&mut doc, &format!("frame ring 0 colors={}", many.join(","))).expect("the colors are dealt");
    let saved: serde_json::Value = serde_json::from_str(&bytes(&doc)).expect("the map is JSON");
    let spans = saved["nodes"][0]["frame"]["rings"][0]["spans"]
        .as_array()
        .expect("its spans");
    assert_eq!(spans.len(), 257 * 255);
}

/// What `frame ring` refuses, it refuses by name, and the map is as it
/// was: a list that would write the ring out past what one path draws or
/// past the bytes a ring may be given, a text with nothing to color, an
/// item that is no color, `color=` beside `colors=`, a font no map can
/// name.
///
/// Controls (each seen red, then reverted, at the line named): no limit on
/// what is written — none on the glyphs or the bytes, one at a time; a
/// link's address not counted; no check for a glyph to color; `reset` read
/// as no item of the list; both keys taken.
#[test]
fn test_frame_ring_refuses_by_name() {
    // 257 letters, no shorter text repeated in them: with 256 colors that
    // is 257 × 256 glyphs, over the 65536 one path draws.
    let long: String = (0..257u32).filter_map(|i| char::from_u32(0x4e00 + i)).collect();
    let many: Vec<String> = (0..256).map(|i| format!("#0000{i:02x}")).collect();
    let letters = format!(r#"{{"spans": [{{"text": "{long}"}}]}}"#);
    // One glyph a reader sees, of 200 kB.
    let marks = "\u{301}".repeat(100_000);
    let linked = format!(
        r#"{{"spans": [{{"text": "✦", "link": {{"url": "https://example.org/{}"}}}}]}}"#,
        "a".repeat(2000)
    );
    let star = r#"{"spans": [{"text": "✦"}]}"#;
    let cases: [(&str, String, &str); 9] = [
        (
            &letters,
            format!("colors={}", many.join(",")),
            "frame ring 0: its text would take 65792 glyphs (257 to color, 256 in the list), and colors= writes at most 65536",
        ),
        (
            star,
            format!("text=a{marks} colors={}", many.join(",")),
            "its text would take 51200256 bytes (1 to color, 256 in the list), and colors= writes at most 262144",
        ),
        (
            &linked,
            format!("colors={}", many.join(",")),
            "its text would take 517888 bytes (1 to color, 256 in the list)",
        ),
        (star, format!("text=\" \" colors={R}"), "no glyph to color"),
        (star, "colors=".to_string(), "color"),
        (star, format!("colors={R},"), "color"),
        (star, format!("colors={R},reset"), "`reset` is not one of a list of colors"),
        (star, format!("color={R} colors={R},{G}"), "give color= or colors=, not both"),
        (star, "font=\"Bell\u{7}\"".to_string(), "font"),
    ];
    for (ring, line, why) in &cases {
        let mut doc = doc(&map("repeat", ring), &[1]);
        let before = bytes(&doc);
        let line = format!("frame ring 0 {line}");
        let said = run_line(&mut doc, &line).expect_err(&line);
        assert!(said.contains(why), "{line}: {said}");
        assert_eq!(bytes(&doc), before, "{line}: the map is as it was");
        assert_eq!(doc.doc().history().count(), 0, "{line}: no entry");
    }
}

/// A map whose frames set a value at every tier `frame show` names:
/// node 1 a palette, a node font, a frame font and three rings; node 2,
/// its child, a ring of the palette's next group in a hidden frame; node
/// 3 a frame of no ring; node 4 no frame.
const SHOWN: &str = r##"{"format": 1, "name": "t",
  "theme": {"active": "dark", "variants": {"dark": {"ink": "#eeeeee", "leaf": "#00aa00"}, "light": {"ink": "#111111", "leaf": "#007700"}}},
  "palettes": {"warm": [{"frame": "#a20000", "text": "#a30000"}, {"frame": "var(leaf)", "text": "#b30000"}]},
  "defaults": {"ring": {"size": 0.2}, "frame": {"spacing": 1.5}},
  "nodes": [
    {"id": 1, "position": [0.0, 0.0], "palette": "warm", "font": "LiberationSerif",
     "frame": {"fit": "repeat", "rings": [
        {"spans": [{"text": "─"}], "vertical": "│", "corners": ["┌", "┐", "┘", "└"]},
        {"fit": {"once": {"filler": "·"}}, "size": 0.1, "color": "var(ink)", "font": "LiberationMono", "spans": [{"text": "a poem"}]},
        {"spacing": 3.0, "spans": [{"text": "✦ ", "color": "#ff0000"}, {"text": "✦ ", "color": "palette(text)"}, {"text": "✦ "}]}
     ]}},
    {"id": 2, "parent": 1, "position": [300.0, 0.0],
     "frame": {"visible": false, "font": "LiberationMono", "rings": [{"spans": []}]}},
    {"id": 3, "position": [600.0, 0.0], "frame": {}},
    {"id": 4, "position": [900.0, 0.0]}
  ]}"##;

/// `frame show` prints, for each ring of the selection's frames and
/// outermost first, its text, font, size, color, fit and spacing as
/// drawn, each with where it comes from; and says so where there is no
/// ring or no frame.
///
/// Controls (each seen red, then reverted): the rings innermost first;
/// the ring's own value passed over; a color's variable not named; a
/// hidden frame's rings not said to be hidden; a node with no frame
/// answered with nothing; the text, and the colors, printed whole.
#[test]
fn test_frame_show_prints_each_ring_and_what_sets_it() {
    let mut one = doc(SHOWN, &[1]);
    let before = bytes(&one);
    let want = r##"frame ring 2
  text: "✦ ✦ ✦ " (the ring)
  font: LiberationSerif (the node's text)
  size: 0.2 (the map's defaults)
  color: #ff0000 (its spans), #a30000 (the palette, set by its spans), #a20000 (the palette)
  fit: repeat (the frame)
  spacing: 3 (the ring)
frame ring 1
  text: "a poem" (the ring)
  sides: "·" (the ring), #eeeeee (the theme's `ink`, set by the ring)
  font: LiberationMono (the ring)
  size: 0.1 (the ring)
  color: #eeeeee (the theme's `ink`, set by the ring)
  fit: once:· (the ring)
  spacing: 1.5 (the map's defaults)
frame ring 0
  text: "─" (the ring)
  vertical: "│" (the ring), #a20000 (the palette)
  corners: "┌ ┐ ┘ └" (the ring), #a20000 (the palette)
  font: LiberationSerif (the node's text)
  size: 0.2 (the map's defaults)
  color: #a20000 (the palette)
  fit: repeat (the frame)
  spacing: 1.5 (the map's defaults)"##;
    assert_eq!(run_line(&mut one, "frame show").expect("shows"), want);
    assert_eq!(bytes(&one), before, "a readout changes nothing");

    let mut two = doc(SHOWN, &[2, 3]);
    let want = r##"node 2, frame ring 0 (hidden: the frame is off)
  text: none; the ring draws nothing
  font: LiberationMono (the frame)
  size: 0.2 (the map's defaults)
  color: #00aa00 (the theme's `leaf`, set by the palette)
  fit: fit:0.5,2 (built in)
  spacing: 1.5 (the map's defaults)
node 3, frame: no rings"##;
    assert_eq!(run_line(&mut two, "frame show").expect("shows"), want);

    let mut none = doc(SHOWN, &[4]);
    let why = run_line(&mut none, "frame show").expect_err("no frame");
    assert!(why.contains("frame"), "{why}");

    // Ten colors over seventy letters: a line stays a line.
    let long: Vec<(&str, String)> = (0..10).map(|i| ("abcdefg", format!("#00000{i}"))).collect();
    let long: Vec<(&str, &str)> = long.iter().map(|(text, color)| (*text, color.as_str())).collect();
    let mut one = doc(&map("spread", &format!("{{{}}}", spans(&long))), &[1]);
    let shown = run_line(&mut one, "frame show").expect("shows");
    assert!(
        shown.contains(&format!("text: \"{}abcd…\" (the ring)", "abcdefg".repeat(8))),
        "{shown}"
    );
    assert!(
        shown.contains("#000006, #000007 (its spans), …\n"),
        "eight colors, then that there are more: {shown}"
    );
}

/// What `frame show` prints of the texts of `ring`, on a sharp rectangle
/// whose frame has the fit `fit`, and how many glyphs of it are drawn.
fn texts_shown(fit: &str, ring: &str) -> (Vec<String>, usize) {
    let sharp = r#""id": 1, "shape": {"rectangle": {"radius": 0}},"#;
    let mut one = doc(&map(fit, ring).replace("\"id\": 1,", sharp), &[1]);
    let shown = run_line(&mut one, "frame show").expect("shows");
    let texts = shown
        .lines()
        .skip(1)
        .take_while(|line| !line.starts_with("  font:"));
    let texts = texts.map(|line| line.trim_start().to_string()).collect();
    let d = one.doc();
    let node = d.node_by_ident(NodeIdent(1)).expect("the node");
    let frame = children_of_kind(d, node, DocKind::Frame).next().expect("a frame");
    let ring = children_of_kind(d, frame, DocKind::Ring).next().expect("a ring");
    let view = MapView::for_test(&one);
    (texts, view.projector().ring_inks(ring).len())
}

/// **A ring that repeats with a `vertical` text and nothing else is drawn
/// with it all round**, and `frame show` says so, with the text's color.
/// Text of white space alone is no text; a ring of another fit does not
/// lay its `vertical`, so that one draws nothing.
///
/// Controls (each seen red, then reverted): the line left out; every ring
/// with no text said to draw nothing; white space taken for a text; the
/// `vertical` of a ring that does not repeat shown.
#[test]
fn test_frame_show_prints_a_vertical_text_that_draws_alone() {
    let vertical = "vertical: \"│\", #00ff00 (the ring)";
    let (texts, inks) = texts_shown("repeat", r##"{"color": "#00ff00", "vertical": "│"}"##);
    assert_eq!(
        texts,
        ["text: none; its vertical text is laid all round", vertical]
    );
    assert!(inks > 4, "it is laid all round: {inks} glyphs");

    let spaces = r##"{"color": "#00ff00", "spans": [{"text": "  "}], "vertical": "│"}"##;
    let (texts, inks) = texts_shown("repeat", spaces);
    let said = "text: \"  \" (the ring); its vertical text is laid all round";
    assert_eq!(texts, [said, vertical]);
    assert!(inks > 4, "it is laid all round: {inks} glyphs");

    let (texts, inks) = texts_shown("spread", r#"{"vertical": "│"}"#);
    assert_eq!(texts, ["text: none; the ring draws nothing"]);
    assert_eq!(inks, 0);
}

/// **A ring that repeats with `corners` and nothing else is drawn with
/// them alone**, and `frame show` says so, with their color.
///
/// Controls (each seen red, then reverted): the line left out; every ring
/// with no text said to draw nothing.
#[test]
fn test_frame_show_prints_corners_that_draw_alone() {
    let ring = r##"{"color": "#00ff00", "corners": ["┌", "┐", "┘", "└"]}"##;
    let (texts, inks) = texts_shown("repeat", ring);
    let want = [
        "text: none; its corners alone draw, where the outline turns as a box",
        "corners: \"┌ ┐ ┘ └\", #00ff00 (the ring)",
    ];
    assert_eq!(texts, want);
    assert_eq!(inks, 4);
}

/// **A ring's `sides` are shown with their own color**, and with the
/// ring's when they have none. They stand between the ends of its text:
/// with no text they are not drawn, and `frame show` says so. A ring that
/// repeats has none.
///
/// Controls (each seen red, then reverted): the line left out; the ring's
/// color shown for the sides' own; the sides said to draw alone; the
/// sides of a ring that repeats shown.
#[test]
fn test_frame_show_prints_sides_with_their_own_color() {
    let ring = |spans: &str, color: &str| {
        format!(r##"{{"color": "#00ff00", "sides": {{"content": "·"{color}}}{spans}}}"##)
    };
    let blue = r##", "color": "#0000ff""##;
    let text = r#", "spans": [{"text": "a poem"}]"#;
    let (texts, inks) = texts_shown("spread", &ring(text, blue));
    let sides = "sides: \"·\", #0000ff (the ring)";
    assert_eq!(texts, ["text: \"a poem\" (the ring)", sides]);
    assert!(inks > "a poem".len(), "the sides are drawn: {inks} glyphs");

    let (texts, inks) = texts_shown("spread", &ring("", blue));
    assert_eq!(
        texts,
        ["text: none; the ring draws nothing, its sides included", sides]
    );
    assert_eq!(inks, 0);

    let (texts, _) = texts_shown("spread", &ring(text, ""));
    assert_eq!(texts[1], "sides: \"·\", #00ff00 (the ring)");

    let (texts, _) = texts_shown("repeat", &ring(text, blue));
    assert_eq!(texts, ["text: \"a poem\" (the ring)"]);
}

/// A fit is printed in the form the `fit=` keys read back as the same
/// one.
///
/// Control (seen red, then reverted): `spread` printed as `repeat`.
#[test]
fn test_a_fit_reads_back_as_it_is_printed() {
    let once = |filler: Option<&str>| FitMode::Once {
        filler: filler.map(String::from),
    };
    let fit = |min, max| FitMode::Fit { min, max };
    let modes = [
        once(None),
        once(Some("·")),
        once(Some(" :,")),
        FitMode::Repeat,
        FitMode::Spread,
        fit(0.5, 2.0),
        fit(0.1, 1.25),
    ];
    for mode in modes {
        let text = values::fit_text(&mode);
        assert_eq!(values::fit(&text), Ok(mode), "{text}");
    }
}
