// SPDX-License-Identifier: MPL-2.0

//! The reader of Rust: crates from their `Cargo.toml`, modules from the
//! paths of their files, types and functions from the source, parsed with
//! `syn`. Names are matched as they are spelled and nothing is resolved:
//! where a name could mean two things, it is taken for neither.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use syn::spanned::Spanned as _;

use super::checkout::SourceFile;
use super::model::{Item, Kind, Model, Relation};
use super::Reader;

/// How far a file's nesting may reach, in tokens counted as
/// [`Tokens::read`] counts them: what the parser, which recurses, is given
/// to go down.
const MAX_REACH: usize = 6000;
/// The stack the parser recurses on, which holds [`MAX_REACH`].
const PARSER_STACK: usize = 1 << 30;

/// Directories whose files are not the repository's own code, or not the
/// code that it is there for.
const LEFT_OUT: [&str; 14] = [
    "tests",
    "test",
    "testdata",
    "benches",
    "bench",
    "examples",
    "fuzz",
    "vendor",
    "vendored",
    "third_party",
    "third-party",
    "external",
    "generated",
    "target",
];

/// The reader of Rust.
pub struct Rust;

impl Reader for Rust {
    fn reads(&self, path: &str) -> bool {
        let (folder, file) = path.rsplit_once('/').unwrap_or(("", path));
        if folder.split('/').any(|part| LEFT_OUT.contains(&part)) {
            return false;
        }
        match file.strip_suffix(".rs") {
            None => file == "Cargo.toml",
            Some(stem) => {
                let test = ["test", "tests"].contains(&stem)
                    || ["test_", "tests_"].iter().any(|start| stem.starts_with(start))
                    || ["_test", "_tests"].iter().any(|end| stem.ends_with(end));
                stem != "build" && !test
            }
        }
    }

    fn read(&self, files: &[SourceFile]) -> (Model, Vec<(String, String)>) {
        // `syn` recurses, and the tokens it reads are not `Send`: the whole
        // reading is one thread's, on a stack of a size that is known.
        std::thread::scope(|scope| {
            let reading = std::thread::Builder::new()
                .stack_size(PARSER_STACK)
                .spawn_scoped(scope, || read_all(files));
            match reading.map(|thread| thread.join()) {
                Ok(Ok(read)) => read,
                Ok(Err(panic)) => std::panic::resume_unwind(panic),
                Err(e) => (
                    Model::default(),
                    vec![("the source".into(), format!("no thread to read it: {e}"))],
                ),
            }
        })
    }
}

/// Read every file, then settle what the names in them mean.
fn read_all(files: &[SourceFile]) -> (Model, Vec<(String, String)>) {
    let mut scan = Scan::default();
    // Every package's folder and item, the deepest folder last of those
    // that hold a file, as a longer path sorts after its own start.
    let mut packages: BTreeMap<&str, usize> = BTreeMap::new();
    for file in files {
        if let Some(folder) = file.path.strip_suffix("Cargo.toml") {
            if let Some(name) = package_name(&file.text) {
                packages.insert(folder, scan.add(Kind::Package, name, None));
            }
        }
    }
    let mut skipped = Vec::new();
    for file in files.iter().filter(|file| file.path.ends_with(".rs")) {
        // A file of no package is no part of anything that is built.
        let Some((folder, package)) = packages
            .iter()
            .rev()
            .find(|(folder, _)| file.path.starts_with(**folder))
        else {
            continue;
        };
        if generated(&file.text) {
            continue;
        }
        let module = scan.module_of(*package, &file.path[folder.len()..]);
        if let Err(why) = scan.file(module, &file.text) {
            skipped.push((file.path.clone(), why));
        }
    }
    let name = packages.get("").map(|root| scan.items[*root].name.clone());
    (
        Model {
            name,
            ..scan.settle()
        },
        skipped,
    )
}

/// The `name` in the `[package]` table of a `Cargo.toml`, which holds it
/// as a plain string.
fn package_name(manifest: &str) -> Option<String> {
    let mut lines = manifest
        .lines()
        .map(str::trim)
        .skip_while(|line| *line != "[package]")
        .skip(1);
    lines
        .by_ref()
        .take_while(|line| !line.starts_with('['))
        .find_map(|line| {
            let value = line
                .strip_prefix("name")?
                .trim_start()
                .strip_prefix('=')?
                .trim_start();
            let quote = value.chars().next().filter(|c| ['"', '\''].contains(c))?;
            let name = value[1..].split(quote).next()?;
            (!name.is_empty() && name.len() <= 64).then(|| name.to_string())
        })
}

/// Whether a file says of itself, near its top, that a tool wrote it.
fn generated(text: &str) -> bool {
    text.lines().take(12).any(|line| {
        let line = line.to_ascii_lowercase();
        line.starts_with("//")
            && ["@generated", "automatically generated", "do not edit"]
                .iter()
                .any(|says| line.contains(says))
    })
}

/// One token that is no bracket's inside, or one bracket.
struct Token {
    bytes: Range<usize>,
    word: bool,
}

/// A file's tokens in a row, its attributes and comments left out.
struct Tokens<'a> {
    text: &'a str,
    row: Vec<Token>,
}

impl<'a> Tokens<'a> {
    /// Lay out the `stream` read from `text`. `Err` where the parser would
    /// have to go down further than [`MAX_REACH`]: brackets in brackets,
    /// and the tokens since the last `,`, `;` or block, each of which may
    /// hold the rest of them (`&&&x`, `a = b = c`, `if … else if …`).
    fn read(text: &'a str, stream: TokenStream) -> Result<Self, String> {
        let mut row = Vec::new();
        // Each open bracket's tokens left to read, its reach at its start
        // and by now, and where it closes.
        let mut open = vec![(stream.into_iter().peekable(), 0, 0, None)];
        while let Some((stream, start, reach, close)) = open.last_mut() {
            let Some(token) = stream.next() else {
                row.extend(close.take().map(|bytes| Token { bytes, word: false }));
                open.pop();
                continue;
            };
            *reach += 1;
            if *reach > MAX_REACH {
                return Err("nested too deeply".into());
            }
            match token {
                TokenTree::Group(group) => {
                    let (reach_in, brace) = (*reach, group.delimiter() == Delimiter::Brace);
                    if brace && !matches!(stream.peek(), Some(TokenTree::Ident(word)) if word == "else") {
                        *reach = *start;
                    }
                    let (opens, closes) = (group.span_open().byte_range(), group.span_close().byte_range());
                    row.push(Token {
                        bytes: opens,
                        word: false,
                    });
                    open.push((
                        group.stream().into_iter().peekable(),
                        reach_in,
                        reach_in,
                        Some(closes),
                    ));
                }
                TokenTree::Punct(mark) if mark.as_char() == '#' => {
                    // `#[…]` and `#![…]`.
                    if matches!(stream.peek(), Some(TokenTree::Punct(bang)) if bang.as_char() == '!') {
                        stream.next();
                    }
                    if matches!(stream.peek(), Some(TokenTree::Group(_))) {
                        stream.next();
                    }
                }
                TokenTree::Punct(mark) => {
                    if [',', ';'].contains(&mark.as_char()) {
                        *reach = *start;
                    }
                    row.push(Token {
                        bytes: mark.span().byte_range(),
                        word: false,
                    });
                }
                TokenTree::Ident(word) => row.push(Token {
                    bytes: word.span().byte_range(),
                    word: true,
                }),
                TokenTree::Literal(literal) => row.push(Token {
                    bytes: literal.span().byte_range(),
                    word: false,
                }),
            }
        }
        Ok(Self { text, row })
    }

    fn within(&self, bytes: &Range<usize>) -> &[Token] {
        let from = self.row.partition_point(|token| token.bytes.start < bytes.start);
        let to = self.row.partition_point(|token| token.bytes.start < bytes.end);
        &self.row[from..to.max(from)]
    }

    /// The source between `bytes` on one line: its tokens as they are
    /// spelled, one space where anything lies between two of them. Who may
    /// see a thing (`pub`, `pub(in …)`) is left out.
    fn line(&self, bytes: &Range<usize>) -> String {
        let row = self.within(bytes);
        let spelled = |at: usize| {
            row.get(at)
                .and_then(|token| self.text.get(token.bytes.clone()))
                .unwrap_or("")
        };
        let (mut line, mut end, mut at) = (String::new(), None, 0);
        while at < row.len() {
            if spelled(at) == "pub" {
                at += 1;
                if spelled(at) == "(" && matches!(spelled(at + 1), "crate" | "super" | "self" | "in") {
                    at += 1 + (at..row.len()).take_while(|at| spelled(*at) != ")").count();
                }
                continue;
            }
            let bytes = &row[at].bytes;
            if end.is_some_and(|end| end < bytes.start) {
                line.push(' ');
            }
            line.extend(spelled(at).split_whitespace());
            end = Some(bytes.end);
            at += 1;
        }
        line
    }

    /// Every name between `bytes` and how often it stands there.
    fn names(&self, bytes: &Range<usize>) -> Names {
        let mut names = Names::new();
        for word in self.within(bytes).iter().filter(|token| token.word) {
            if let Some(name) = self.text.get(word.bytes.clone()) {
                *names.entry(name.to_string()).or_default() += 1;
            }
        }
        names
    }

    fn lines(&self, bytes: &Range<usize>) -> usize {
        self.text
            .get(bytes.clone())
            .map_or(0, |text| text.lines().count())
    }
}

type Names = BTreeMap<String, usize>;

/// A function as it is read, before it is known what holds it.
struct Function {
    item: Item,
    names: Names,
}

/// An `impl` block, whose type may stand in a file not read yet.
struct Impl {
    module: usize,
    of: String,
    implements: Option<String>,
    lines: usize,
    names: Names,
    functions: Vec<Function>,
}

/// What has been read so far.
#[derive(Default)]
struct Scan {
    items: Vec<Item>,
    /// A module's place, by what holds it and its name.
    modules: BTreeMap<(usize, String), usize>,
    /// The names an item's source holds.
    names: Vec<(usize, Names)>,
    impls: Vec<Impl>,
    /// Modules compiled for tests alone.
    tests: BTreeSet<usize>,
}

impl Scan {
    fn add(&mut self, kind: Kind, name: String, parent: Option<usize>) -> usize {
        self.items.push(Item {
            kind,
            name,
            parent,
            signature: String::new(),
            lines: 0,
            public: true,
        });
        self.items.len() - 1
    }

    fn module(&mut self, holder: usize, name: &str) -> usize {
        if let Some(module) = self.modules.get(&(holder, name.to_string())) {
            return *module;
        }
        let module = self.add(Kind::Module, name.to_string(), Some(holder));
        self.modules.insert((holder, name.to_string()), module);
        module
    }

    /// The module that the file at `path` in `package`'s folder is.
    fn module_of(&mut self, package: usize, path: &str) -> usize {
        let path = path.strip_prefix("src/").unwrap_or(path);
        let path = path.strip_suffix(".rs").unwrap_or(path);
        let (folders, file) = path.rsplit_once('/').unwrap_or(("", path));
        let own = !(file == "mod" || folders.is_empty() && ["lib", "main"].contains(&file));
        let parts = folders.split('/').filter(|part| !part.is_empty());
        parts
            .chain(own.then_some(file))
            .fold(package, |holder, name| self.module(holder, name))
    }

    /// Read one file, the source of `module`.
    fn file(&mut self, module: usize, text: &str) -> Result<(), String> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        // A `#!` line is the shell's, unless it opens an attribute.
        let text = match text.strip_prefix("#!") {
            Some(rest) if !rest.trim_start().starts_with('[') => {
                rest.split_once('\n').map_or("", |(_, rest)| rest)
            }
            _ => text,
        };
        let stream: TokenStream = text.parse().map_err(|e| format!("does not parse: {e}"))?;
        let tokens = Tokens::read(text, stream.clone())?;
        let file: syn::File = syn::parse2(stream).map_err(|e| {
            let at = e.span().start();
            format!("does not parse: line {}: {e}", at.line)
        })?;
        let mut open = vec![(module, file.items)];
        while let Some((module, items)) = open.pop() {
            for item in items {
                if let Some(inner) = self.item(module, item, &tokens) {
                    open.push(inner);
                }
            }
        }
        Ok(())
    }

    /// Take in one item of `module`, and return the items of a module
    /// written out in place.
    fn item(&mut self, module: usize, item: syn::Item, tokens: &Tokens) -> Option<(usize, Vec<syn::Item>)> {
        use syn::Item as Syn;
        let bytes = item.span().byte_range();
        let (name, visible) = match item {
            Syn::Mod(inner) => {
                let name = inner.ident.to_string();
                let test = for_tests(&inner.attrs);
                return match inner.content {
                    Some(_) if test => None,
                    Some((_, items)) => Some((self.module(module, &name), items)),
                    None => {
                        if test {
                            let place = self.module(module, &name);
                            self.tests.insert(place);
                        }
                        None
                    }
                };
            }
            Syn::Fn(function) => {
                if !for_tests(&function.attrs) {
                    let end = function.block.span().byte_range().start;
                    let read = self.function(tokens, &function.sig, bytes, end, public(&function.vis));
                    self.take_function(module, read);
                }
                return None;
            }
            Syn::Impl(block) => {
                if !for_tests(&block.attrs) {
                    self.block(module, block, bytes, tokens);
                }
                return None;
            }
            Syn::Trait(item) if !for_tests(&item.attrs) => {
                let public = public(&item.vis);
                let of = self.types(module, item.ident.to_string(), public, &bytes, tokens);
                for part in item.items {
                    if let syn::TraitItem::Fn(function) = part {
                        let bytes = function.span().byte_range();
                        let end = function
                            .default
                            .as_ref()
                            .map_or(bytes.end, |body| body.span().byte_range().start);
                        let read = self.function(tokens, &function.sig, bytes, end, public);
                        self.take_function(of, read);
                    }
                }
                return None;
            }
            Syn::Struct(item) if !for_tests(&item.attrs) => (item.ident, item.vis),
            Syn::Enum(item) if !for_tests(&item.attrs) => (item.ident, item.vis),
            Syn::Union(item) if !for_tests(&item.attrs) => (item.ident, item.vis),
            _ => {
                self.items[module].lines += tokens.lines(&bytes);
                self.names.push((module, tokens.names(&bytes)));
                return None;
            }
        };
        self.types(module, name.to_string(), public(&visible), &bytes, tokens);
        None
    }

    fn types(
        &mut self,
        module: usize,
        name: String,
        public: bool,
        bytes: &Range<usize>,
        tokens: &Tokens,
    ) -> usize {
        let place = self.add(Kind::Type, name, Some(module));
        let item = &mut self.items[place];
        item.public = public;
        item.signature = tokens.line(bytes);
        item.lines = tokens.lines(bytes);
        self.names.push((place, tokens.names(bytes)));
        place
    }

    /// The function that stands at `bytes`, its body from `end` on.
    fn function(
        &self,
        tokens: &Tokens,
        signature: &syn::Signature,
        bytes: Range<usize>,
        end: usize,
        public: bool,
    ) -> Function {
        Function {
            item: Item {
                kind: Kind::Function,
                name: signature.ident.to_string(),
                parent: None,
                signature: tokens.line(&(bytes.start..end)),
                lines: tokens.lines(&bytes),
                public,
            },
            names: tokens.names(&bytes),
        }
    }

    fn take_function(&mut self, holder: usize, function: Function) {
        self.items.push(Item {
            parent: Some(holder),
            ..function.item
        });
        self.names.push((self.items.len() - 1, function.names));
    }

    /// Keep an `impl` block until every type is known. The functions of a
    /// trait's are not its type's own: what they are is the trait's to say.
    fn block(&mut self, module: usize, block: syn::ItemImpl, bytes: Range<usize>, tokens: &Tokens) {
        let syn::Type::Path(of) = &*block.self_ty else {
            return;
        };
        let Some(of) = of.path.segments.last() else {
            return;
        };
        let implements = block.trait_.as_ref().and_then(|(path, _)| path.segments.last());
        let mut functions = Vec::new();
        for part in &block.items {
            if let (None, syn::ImplItem::Fn(function)) = (implements, part) {
                if !for_tests(&function.attrs) {
                    let end = function.block.span().byte_range().start;
                    let bytes = function.span().byte_range();
                    functions.push(self.function(tokens, &function.sig, bytes, end, public(&function.vis)));
                }
            }
        }
        // What its functions hold is theirs to count.
        let own = functions.is_empty();
        self.impls.push(Impl {
            module,
            of: of.ident.to_string(),
            implements: implements.map(|path| path.ident.to_string()),
            lines: if own { tokens.lines(&bytes) } else { 0 },
            names: if own { tokens.names(&bytes) } else { Names::new() },
            functions,
        });
    }

    /// The model of what was read: every `impl` given to its type, every
    /// name to the item it means, and the modules of tests left out.
    fn settle(mut self) -> Model {
        let named = Named::of(&self.items);
        let mut implements = Vec::new();
        for block in std::mem::take(&mut self.impls) {
            let of = named.find(&self.items, block.module, &block.of, Kind::Type);
            let holder = of.unwrap_or(block.module);
            self.items[holder].lines += block.lines;
            self.names.push((holder, block.names));
            if let (Some(of), Some(name)) = (of, block.implements) {
                implements.push((of, block.module, name));
            }
            for function in block.functions {
                self.take_function(holder, function);
            }
        }
        let named = Named::of(&self.items);
        let mut left = vec![None; self.items.len()];
        let mut model = Model::default();
        for (place, item) in self.items.iter().enumerate() {
            let parent = item.parent.map(|parent| left[parent]);
            if parent != Some(None) && !self.tests.contains(&place) {
                left[place] = Some(model.add(Item {
                    parent: parent.flatten(),
                    ..item.clone()
                }));
            }
        }
        for (of, module, name) in implements {
            let to = named.find(&self.items, module, &name, Kind::Type);
            if let (Some(from), Some(to)) = (left[of], to.and_then(|to| left[to])) {
                model.relate(from, to, Relation::Implements, 1);
            }
        }
        for (from, names) in &self.names {
            let Some(place) = left[*from] else { continue };
            for (name, times) in names {
                for kind in [Kind::Type, Kind::Function] {
                    if let Some(to) = named.find(&self.items, *from, name, kind).and_then(|to| left[to]) {
                        model.relate(place, to, Relation::Uses, *times);
                    }
                }
            }
        }
        model
    }
}

/// The types and functions that bear each name.
struct Named {
    places: BTreeMap<(Kind, String), Vec<usize>>,
    package: Vec<usize>,
}

impl Named {
    fn of(items: &[Item]) -> Self {
        let mut places: BTreeMap<_, Vec<_>> = BTreeMap::new();
        let mut package = Vec::with_capacity(items.len());
        for (place, item) in items.iter().enumerate() {
            package.push(item.parent.map_or(place, |parent| package[parent]));
            places
                .entry((item.kind, item.name.clone()))
                .or_default()
                .push(place);
        }
        Self { places, package }
    }

    /// What `name` means in the source of `from`: the only one there is,
    /// or the only one held where `from` is, or in its package.
    fn find(&self, items: &[Item], from: usize, name: &str, kind: Kind) -> Option<usize> {
        let places = self.places.get(&(kind, name.to_string()))?;
        let only = |near: &dyn Fn(usize) -> bool| {
            let mut near = places.iter().filter(|place| near(**place));
            near.next().filter(|_| near.next().is_none()).copied()
        };
        only(&|_| true)
            .or_else(|| {
                only(&|place| items[place].parent == Some(from) || items[place].parent == items[from].parent)
            })
            .or_else(|| only(&|place| self.package[place] == self.package[from]))
    }
}

fn public(visibility: &syn::Visibility) -> bool {
    !matches!(visibility, syn::Visibility::Inherited)
}

/// Whether `attributes` keep an item to the tests: `#[test]`, or a
/// `#[cfg(…)]` that asks for `test` and for no `not`.
fn for_tests(attributes: &[syn::Attribute]) -> bool {
    attributes.iter().any(|attribute| {
        if attribute.path().is_ident("test") {
            return true;
        }
        let syn::Meta::List(list) = &attribute.meta else {
            return false;
        };
        let words: Vec<String> = list
            .tokens
            .to_string()
            .split(|c: char| !c.is_alphanumeric())
            .map(Into::into)
            .collect();
        attribute.path().is_ident("cfg")
            && words.iter().any(|w| w == "test")
            && words.iter().all(|w| w != "not")
    })
}
