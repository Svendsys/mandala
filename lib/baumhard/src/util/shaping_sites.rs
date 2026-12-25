// SPDX-License-Identifier: MPL-2.0

//! Every place that shapes text in a test is held to the faces that draw
//! alike on every host ([`crate::util::test_faces`], #401), read from the
//! source: each such call is followed by one of the guard's hooks, or is
//! listed in [`EXEMPT`] with the reason it needs none. Without this a new
//! shaping site would be unguarded and nothing would say so.
//!
//! Two kinds of call are sites. `shape_until_scroll`, cosmic-text's, shapes
//! a buffer wherever it is written. The others shape inside `baumhard`,
//! which `mandala`'s tests link built without `cfg(test)`, so without its
//! hooks: there a call in the app that has `baumhard` shape or measure text
//! is a site of its own ([`shapes_in_the_engine`]).
//!
//! The reader compares tokens, so prose and strings are not calls, and a
//! call inside a macro's arguments is one. It is a heuristic over
//! spellings: a hook counts wherever it stands between a site and the next
//! one in the same function, whatever it is given.
//!
//! Test-only and native-only, for the same reasons
//! [`crate::util::source_scan`] is.

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use std::collections::BTreeSet;

/// The guard's hooks.
const HOOKS: &[&str] = &["hold_buffer", "hold_text", "hold_layers", "hold_changes"];

/// The sites that need no hook, as (repo-relative file, function, why).
const EXEMPT: &[(&str, &str, &str)] = &[
    (
        "lib/baumhard/src/flow/shape.rs",
        "resized_buffer",
        "lays out at another size the lines `filled_buffer` shaped and held",
    ),
    (
        "lib/baumhard/src/flow/shape.rs",
        "shape_box",
        "lays out at the box's width the lines `filled_buffer` shaped and held",
    ),
    (
        "lib/baumhard/src/font/tests/ornament_tests.rs",
        "drawn_at",
        "answers with the face that draws each glyph, which is what its callers assert",
    ),
    (
        "lib/baumhard/src/font/tests/shape_work_tests.rs",
        "shaped_in_family",
        "shapes in a private font system, in the faces its test plants there",
    ),
    (
        "lib/baumhard/src/util/tests/test_faces_tests.rs",
        "shaped_as",
        "shapes what the guard itself is asked about",
    ),
    (
        "lib/baumhard/tests/font_state.rs",
        "script_faults",
        "holds each glyph to its script's own compiled face",
    ),
    (
        "src/application/renderer/tests.rs",
        "test_every_chrome_glyph_is_drawn_by_the_default_or_an_ornament_face",
        "holds each glyph to the default and the ornament face, or to its pin",
    ),
];

/// Whether a call of `name` in the app has `baumhard` shape or measure
/// text, `own` being the `measure_*` functions the app defines itself,
/// whose bodies are read instead.
fn shapes_in_the_engine(name: &str, own: &BTreeSet<String>) -> bool {
    const SHAPING: &[&str] = &[
        "shape_box",
        "shape_run",
        "project_full",
        "glyph_advance",
        "glyph_advance_with",
        "glyph_ink",
        "glyph_ink_with",
        "cluster_width",
    ];
    SHAPING.contains(&name) || (name.starts_with("measure_") && !own.contains(name))
}

/// A call that shapes text.
#[derive(Debug, PartialEq)]
struct Site {
    /// The function it is in, the innermost.
    function: String,
    /// Its 1-based line.
    line: usize,
    /// What is called.
    call: String,
    /// Whether a hook follows it in its function, before the next site.
    held: bool,
}

/// Every call in `source` that `is_site` names, in no set order. Panics
/// where `source` is not Rust.
fn sites(source: &str, is_site: &dyn Fn(&str) -> bool) -> Vec<Site> {
    /// Read `tokens`, of the body of `function`, whose sites so far are
    /// `own`; a function defined among them has its sites put in `all`.
    fn walk(
        tokens: TokenStream,
        function: &str,
        is_site: &dyn Fn(&str) -> bool,
        own: &mut Vec<Site>,
        all: &mut Vec<Site>,
    ) {
        let mut tokens = tokens.into_iter().peekable();
        let mut defined = None;
        while let Some(token) = tokens.next() {
            match token {
                TokenTree::Ident(ident) if ident == "fn" => {
                    if let Some(TokenTree::Ident(name)) = tokens.peek() {
                        defined = Some(name.to_string());
                        tokens.next();
                    }
                }
                TokenTree::Ident(ident) => {
                    let called = matches!(tokens.peek(), Some(TokenTree::Group(group))
                        if group.delimiter() == Delimiter::Parenthesis);
                    let name = ident.to_string();
                    if called && HOOKS.contains(&name.as_str()) {
                        if let Some(site) = own.last_mut() {
                            site.held = true;
                        }
                    } else if called && is_site(&name) {
                        own.push(Site {
                            function: function.to_string(),
                            line: ident.span().start().line,
                            call: name,
                            held: false,
                        });
                    }
                }
                TokenTree::Group(group) => {
                    let body = group.delimiter() == Delimiter::Brace;
                    match defined.take_if(|_| body) {
                        Some(name) => {
                            let mut inner = Vec::new();
                            walk(group.stream(), &name, is_site, &mut inner, all);
                            all.append(&mut inner);
                        }
                        None => walk(group.stream(), function, is_site, own, all),
                    }
                }
                // A trait's method with no body.
                TokenTree::Punct(punct) if punct.as_char() == ';' => defined = None,
                _ => {}
            }
        }
    }
    let tokens = source.parse().expect("a source file is Rust");
    let (mut own, mut all) = (Vec::new(), Vec::new());
    walk(tokens, "", is_site, &mut own, &mut all);
    all.append(&mut own);
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::source_scan::{relative_to_repo, workspace_rust_sources};

    /// **Every shaping of text in a test is held to the faces that draw
    /// alike on every host, or is listed with the reason it need not be**;
    /// and nothing is listed that needs no exemption any more. The failure
    /// names each site: hold what it shapes (`test_faces::hold_buffer` and
    /// its siblings), or list it in `EXEMPT`.
    ///
    /// Controls: the hook taken off `flow::shape::filled_buffer`, off the
    /// app's `boxed` helper, off `measure_max_glyph_advance` or off the view's
    /// projection turns it red by that site; an entry taken off `EXEMPT`, by
    /// the site it lists; an entry added for a held site, by the entry.
    #[test]
    fn test_every_shaping_site_is_held_or_listed() {
        let sources: Vec<(String, String)> = workspace_rust_sources()
            .iter()
            .map(|path| {
                let source = std::fs::read_to_string(path)
                    .unwrap_or_else(|e| panic!("{} must be readable: {e}", path.display()));
                (relative_to_repo(path), source)
            })
            .collect();
        let of_the_app = |file: &str| file.starts_with("src/");
        let own: BTreeSet<String> = sources
            .iter()
            .filter(|(file, _)| of_the_app(file))
            .flat_map(|(_, source)| source.split("fn measure_").skip(1))
            .map(|rest| {
                let name: String = rest
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_')
                    .collect();
                format!("measure_{name}")
            })
            .collect();
        let (mut read, mut unheld) = (BTreeSet::new(), Vec::new());
        for (file, source) in &sources {
            let is_site = |name: &str| {
                name == "shape_until_scroll" || (of_the_app(file) && shapes_in_the_engine(name, &own))
            };
            for site in sites(source, &is_site) {
                read.insert((file.as_str(), site.function.clone()));
                if !site.held {
                    unheld.push((file.as_str(), site));
                }
            }
        }
        for (file, function) in [
            ("lib/baumhard/src/flow/shape.rs", "filled_buffer"),
            (
                "src/application/renderer/chrome_text.rs",
                "measure_max_glyph_advance",
            ),
            ("src/application/renderer/glyph_runs/tests.rs", "boxed"),
            ("src/application/view/mod.rs", "project"),
        ] {
            assert!(
                read.contains(&(file, function.to_string())),
                "precondition: `{function}` in {file} is read as a site: {read:?}"
            );
        }
        let listed = |file: &str, site: &Site| {
            EXEMPT
                .iter()
                .any(|&(f, function, _)| (f, function) == (file, site.function.as_str()))
        };
        let open: Vec<String> = unheld
            .iter()
            .filter(|(file, site)| !listed(file, site))
            .map(|(file, site)| format!("{file}:{}: `{}` in `{}`", site.line, site.call, site.function))
            .collect();
        assert!(
            open.is_empty(),
            "text is shaped, and no `test_faces` hook follows:\n{}",
            open.join("\n")
        );
        let stale: Vec<_> = EXEMPT
            .iter()
            .filter(|(file, function, _)| {
                !unheld
                    .iter()
                    .any(|(f, site)| f == file && site.function == *function)
            })
            .collect();
        assert!(stale.is_empty(), "exempt, and no unheld site is there: {stale:?}");
    }

    /// The reader the test above trusts, held to planted calls: a call in a
    /// macro and one in a closure are sites, prose, a string, a definition
    /// and a bare name are not, and a hook holds the last site before it in
    /// its own function alone.
    ///
    /// Controls: a hook holding every site before it turns `twice` red; one
    /// reaching out of its function, `outer`.
    #[test]
    fn test_the_site_reader_reads_calls_and_their_hooks() {
        let source = "/// shape_run(x)\n\
             fn held() { let r = shape_run(a); hold_buffer(&r); }\n\
             fn twice() { shape_run(a); shape_run(b); hold_buffer(&b); }\n\
             fn in_a_macro() { assert_eq!(shape_run(a), \"shape_run(b)\"); }\n\
             fn outer() { shape_run(a); fn inner() { hold_buffer(&b); } }\n\
             impl T { fn closure(&self) { with(|fs| { shape_run(fs) }); let f = shape_run; } }\n\
             trait U { fn declared(&self); }\n\
             fn shape_run(a: A) {}\n";
        let mut found: Vec<_> = sites(source, &|name| name == "shape_run")
            .into_iter()
            .map(|site| (site.line, site.function, site.held))
            .collect();
        found.sort();
        let expected = [
            (2, "held", true),
            (3, "twice", false),
            (3, "twice", true),
            (4, "in_a_macro", false),
            (5, "outer", false),
            (6, "closure", false),
        ];
        assert_eq!(
            found,
            expected.map(|(line, function, held)| (line, function.to_string(), held))
        );
    }
}
