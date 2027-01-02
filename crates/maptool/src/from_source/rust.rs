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
use super::model::{Item, Kind, Model, Relation, MOST_BODY};
use super::{unseen, Reader};

/// How far a file's nesting may reach, in tokens counted as
/// [`Tokens::read`] counts them: what the parser, which recurses, is given
/// to go down.
const MAX_REACH: usize = 6000;
/// The stack the parser recurses on, which holds [`MAX_REACH`].
const PARSER_STACK: usize = 1 << 30;

/// The `use` lines quoted of one package, which are more than a line has
/// room for.
const MOST_USES: usize = 20;

/// Directories whose files are not the repository's own code, or not the
/// code that it is there for. What a build wrote is left out by the walk.
const LEFT_OUT: [&str; 13] = [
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
    let mut manifest = "";
    let mut skipped = Vec::new();
    for file in files {
        if let Some(folder) = file.path.strip_suffix("Cargo.toml") {
            if folder.is_empty() {
                manifest = &file.text;
            }
            match package_name(&file.text) {
                Ok(Some((name, line))) => {
                    let package = scan.add(Kind::Package, name, None);
                    scan.items[package].signature = line;
                    packages.insert(folder, package);
                }
                Ok(None) => {}
                Err(why) => skipped.push((file.path.clone(), why)),
            }
        }
    }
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
        // A module is called by its path, and a name is one line.
        if file.path.contains(unseen) {
            skipped.push((file.path.clone(), "a control character in its path".into()));
            continue;
        }
        let module = scan.module_of(*package, &file.path[folder.len()..]);
        if let Err(why) = scan.file(module, &file.text) {
            skipped.push((file.path.clone(), why));
        }
    }
    scan.take_in(&packages, manifest);
    let name = packages.get("").map(|root| scan.items[*root].name.clone());
    (
        Model {
            name,
            ..scan.settle()
        },
        skipped,
    )
}

/// The `name` in the `[package]` table of a `Cargo.toml`, and how it says
/// it. Nothing where there is no such table, as in a workspace's own, or no
/// name that can stand on a map. `Err` where the file is no TOML.
fn package_name(manifest: &str) -> Result<Option<(String, String)>, String> {
    let read = toml_edit::Document::parse(manifest).map_err(|e| {
        format!(
            "not TOML: {}",
            e.message().lines().next().unwrap_or("it cannot be read")
        )
    })?;
    let package = read.get("package").and_then(|package| package.as_table_like());
    let Some((key, value)) = package.and_then(|package| package.get_key_value("name")) else {
        return Ok(None);
    };
    let name = value
        .as_str()
        .filter(|name| (1..=64).contains(&name.len()) && !name.contains(unseen));
    let said = key
        .span()
        .zip(value.span())
        .and_then(|(key, value)| manifest.get(key.start..value.end));
    Ok(name
        .zip(said)
        .map(|(name, said)| (name.to_string(), manifest_line(said))))
}

/// A line of a `Cargo.toml` without its comment.
fn manifest_line(line: &str) -> String {
    let mut quote = None;
    let comment = line.char_indices().find(|(_, letter)| {
        match quote {
            Some(open) if open == *letter => quote = None,
            None if ['"', '\''].contains(letter) => quote = Some(*letter),
            _ => {}
        }
        quote.is_none() && *letter == '#'
    });
    let line = comment.map_or(line, |(at, _)| &line[..at]);
    let words = line.split(|letter: char| letter.is_whitespace() || unseen(letter));
    words
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The line of the repository's own `Cargo.toml` that names the package
/// `name` in `folder`: where it says what it depends on, the line that
/// says the most, or else the member's own entry.
fn named_in(manifest: &str, name: &str, folder: &str) -> Option<String> {
    let lines: Vec<String> = manifest.lines().map(manifest_line).collect();
    let depends = lines.iter().filter(|line| {
        let rest = line.strip_prefix(name).map(str::trim_start);
        rest.is_some_and(|rest| rest.starts_with(['=', '.']))
    });
    let most = depends.rev().max_by_key(|line| line.len());
    let member = folder.trim_end_matches('/');
    let entry = format!("\"{member}\"");
    let listed = lines.iter().any(|line| line.contains(&entry));
    most.cloned().or(listed.then(|| member.to_string()))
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
                    // `#[…]` and `#![…]` are attributes. Any other `#` is a
                    // token of a macro's own, as in `quote!(#name)`.
                    let bang = stream
                        .next_if(|next| matches!(next, TokenTree::Punct(bang) if bang.as_char() == '!'));
                    let attribute = stream.next_if(|next| {
                        matches!(next, TokenTree::Group(group) if group.delimiter() == Delimiter::Bracket)
                    });
                    if attribute.is_none() {
                        let marks = [Some(TokenTree::Punct(mark)), bang];
                        row.extend(marks.into_iter().flatten().map(|mark| Token {
                            bytes: mark.span().byte_range(),
                            word: false,
                        }));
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

    /// The source between `bytes` on one line, but for who may see a
    /// thing: `pub` and `pub(in …)` are left out.
    fn line(&self, bytes: &Range<usize>) -> String {
        self.spelled(bytes, false)
    }

    /// The [`line`](Self::line) of the first `most` tokens between `bytes`.
    fn start(&self, bytes: &Range<usize>, most: usize) -> String {
        match self.within(bytes).get(most) {
            Some(next) => self.line(&(bytes.start..next.bytes.start)),
            None => self.line(bytes),
        }
    }

    /// The source between `bytes` on one line: its tokens as they are
    /// spelled, one space where anything lies between two of them and where
    /// a literal goes on on its next line. `pub`
    /// is left out unless `all` is asked for.
    fn spelled(&self, bytes: &Range<usize>, all: bool) -> String {
        let row = self.within(bytes);
        let spelled = |at: usize| {
            row.get(at)
                .and_then(|token| self.text.get(token.bytes.clone()))
                .unwrap_or("")
        };
        let (mut line, mut end, mut at) = (String::new(), None, 0);
        while at < row.len() {
            if !all && spelled(at) == "pub" {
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
            let rows = spelled(at).split(unseen).map(str::trim);
            line.push_str(&rows.filter(|row| !row.is_empty()).collect::<Vec<_>>().join(" "));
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
    /// Its first line, which says what it implements and for what.
    header: String,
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
    /// The fields, variants and bounds of each type, and the names there.
    parts: Vec<(usize, String, Names)>,
    /// The declaration of a module, by what holds it and its name.
    declared: BTreeMap<(usize, String), String>,
    /// Each `use` that starts at a name: where, that name, and its line.
    uses: Vec<(usize, String, String)>,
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
            body: String::new(),
            more: Vec::new(),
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

    /// Say of each of `packages`, by its folder, how the repository takes
    /// it in: in the `use` lines of its own package, and in `manifest`, its
    /// `Cargo.toml`. One that neither names keeps the line
    /// that it names itself by.
    fn take_in(&mut self, packages: &BTreeMap<&str, usize>, manifest: &str) {
        let own = packages.get("").copied();
        let mut uses: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (module, first, line) in &self.uses {
            let mut holders = std::iter::successors(Some(*module), |place| self.items[*place].parent);
            let of_own = holders.clone().last() == own;
            if of_own && !holders.any(|place| self.tests.contains(&place)) {
                let lines = uses.entry(first).or_default();
                if lines.len() < MOST_USES && !lines.contains(&line.as_str()) {
                    lines.push(line);
                }
            }
        }
        let mut taken = Vec::new();
        for (folder, place) in packages.iter().filter(|(_, place)| Some(**place) != own) {
            let name = &self.items[*place].name;
            let uses = uses.get(name.replace('-', "_").as_str());
            let lines = uses.into_iter().flatten().map(|line| line.to_string());
            let lines: Vec<String> = lines.chain(named_in(manifest, name, folder)).collect();
            if !lines.is_empty() {
                taken.push((*place, lines.join(" ")));
            }
        }
        for (place, line) in taken {
            self.items[place].signature = line;
        }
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
        if let Syn::Use(used) = &item {
            if let (syn::UseTree::Path(path), false) = (&used.tree, for_tests(&used.attrs)) {
                self.uses
                    .push((module, path.ident.to_string(), tokens.line(&bytes)));
            }
        }
        let (name, visible, parts) = match item {
            Syn::Mod(inner) => {
                let name = inner.ident.to_string();
                let test = for_tests(&inner.attrs);
                let end = inner
                    .content
                    .as_ref()
                    .map_or(bytes.end, |(brace, _)| brace.span.open().byte_range().start);
                self.declared
                    .entry((module, name.clone()))
                    .or_insert_with(|| tokens.spelled(&(bytes.start..end), true));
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
                let mut parts = bounds(&item.generics);
                if !item.supertraits.is_empty() {
                    parts.push(bytes.start..item.brace_token.span.open().byte_range().start);
                }
                let of = self.types(module, item.ident.to_string(), public, &bytes, tokens, &parts);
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
            Syn::Struct(item) if !for_tests(&item.attrs) => {
                let fields = item.fields.iter().map(|field| field.span().byte_range());
                let parts = fields.chain(bounds(&item.generics)).collect();
                (item.ident, item.vis, parts)
            }
            Syn::Enum(item) if !for_tests(&item.attrs) => {
                let variants = item.variants.iter().map(|variant| variant.span().byte_range());
                let parts: Vec<_> = variants.chain(bounds(&item.generics)).collect();
                (item.ident, item.vis, parts)
            }
            Syn::Union(item) if !for_tests(&item.attrs) => {
                let fields = item.fields.named.iter().map(|field| field.span().byte_range());
                (item.ident, item.vis, fields.collect())
            }
            _ => {
                self.items[module].lines += tokens.lines(&bytes);
                self.names.push((module, tokens.names(&bytes)));
                return None;
            }
        };
        self.types(module, name.to_string(), public(&visible), &bytes, tokens, &parts);
        None
    }

    /// Take in the type that stands at `bytes`, its fields, variants and
    /// bounds at `parts`.
    fn types(
        &mut self,
        module: usize,
        name: String,
        public: bool,
        bytes: &Range<usize>,
        tokens: &Tokens,
        parts: &[Range<usize>],
    ) -> usize {
        let place = self.add(Kind::Type, name, Some(module));
        let item = &mut self.items[place];
        item.public = public;
        item.signature = tokens.line(bytes);
        item.lines = tokens.lines(bytes);
        self.names.push((place, tokens.names(bytes)));
        for part in parts {
            self.parts.push((place, tokens.line(part), tokens.names(part)));
        }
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
                body: tokens.start(&(end..bytes.end), MOST_BODY),
                more: Vec::new(),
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
        let brace = block.brace_token.span.open().byte_range().start;
        self.impls.push(Impl {
            module,
            of: of.ident.to_string(),
            implements: implements.map(|path| path.ident.to_string()),
            header: tokens.line(&(bytes.start..brace)),
            lines: if own { tokens.lines(&bytes) } else { 0 },
            names: if own { tokens.names(&bytes) } else { Names::new() },
            functions,
        });
    }

    /// The model of what was read: every `impl` given to its type, every
    /// name to the item it means, and the modules of tests left out.
    fn settle(mut self) -> Model {
        for (module, _, line) in std::mem::take(&mut self.uses) {
            self.items[module].more.push(line);
        }
        let named = Named::of(&self.items);
        let mut implements = Vec::new();
        for block in std::mem::take(&mut self.impls) {
            let of = named.find(&self.items, block.module, &block.of, Kind::Type);
            let holder = of.unwrap_or(block.module);
            self.items[holder].lines += block.lines;
            self.names.push((holder, block.names));
            if let (Some(of), Some(name)) = (of, block.implements) {
                self.items[of].more.push(block.header.clone());
                implements.push((of, block.module, name, block.header));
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
                let mut item = item.clone();
                if let (Kind::Module, Some(holder)) = (item.kind, item.parent) {
                    let declared = self.declared.remove(&(holder, item.name.clone()));
                    item.signature = declared.unwrap_or_default();
                }
                item.parent = parent.flatten();
                left[place] = Some(model.add(item));
            }
        }
        for (of, module, name, header) in implements {
            let to = named.find(&self.items, module, &name, Kind::Type);
            if let (Some(from), Some(to)) = (left[of], to.and_then(|to| left[to])) {
                model.relate(from, to, Relation::Implements, 1, &header);
            }
        }
        for (from, names) in &self.names {
            let Some(place) = left[*from] else { continue };
            for (name, times) in names {
                for kind in [Kind::Type, Kind::Function] {
                    if let Some(to) = named.find(&self.items, *from, name, kind).and_then(|to| left[to]) {
                        model.relate(place, to, Relation::Uses, *times, "");
                    }
                }
            }
        }
        for (from, text, names) in &self.parts {
            let Some(place) = left[*from] else { continue };
            for name in names.keys() {
                let to = named.find(&self.items, *from, name, Kind::Type);
                if let Some(to) = to.and_then(|to| left[to]) {
                    model.relate(place, to, Relation::Uses, 0, text);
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

/// Where the parameters that are bound, and the `where` clauses, stand.
fn bounds(generics: &syn::Generics) -> Vec<Range<usize>> {
    let params = generics.params.iter().map(|param| param.span().byte_range());
    let clauses = generics.where_clause.iter().flat_map(|clause| &clause.predicates);
    params
        .chain(clauses.map(|clause| clause.span().byte_range()))
        .collect()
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
