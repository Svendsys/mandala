// SPDX-License-Identifier: MPL-2.0

//! Identity, and the [`Document`](crate::document::ids::Document)
//! that owns the tree.
//!
//! **In memory, an element is its arena `NodeId`** (D3). Selection,
//! journals, links and projection all hold `NodeId`s, and nothing
//! hashes a string to find an element.
//!
//! **From outside, a node is its
//! [`NodeIdent`](crate::document::ids::NodeIdent)**: a small integer the
//! file stores so links and verbs can name a node, and the console, IPC
//! and `mandalactl` can too. One index maps it to the `NodeId`, and
//! only
//! [`Document::node_by_ident`](crate::document::ids::Document::node_by_ident)
//! reads that index — it is for
//! callers outside the document (the loader, the console, IPC), never
//! for a document-internal path, which already holds `NodeId`s.
//!
//! **The id rule** (design §5.2): when a document is built the counter
//! starts one past the highest ident in it; while it is open the
//! counter only increases, so an ident is never issued twice. The
//! counter is not saved, so after a save and a reload an ident deleted
//! at the top of the range may be issued again. Ident `0` is reserved
//! as "not yet assigned": a node a mutation inserts carries it until
//! [the writer](crate::document::writer) assigns the next ident, in the
//! same request.
//!
//! There is no public `&mut` access to a `Document` here: the document
//! changes only through [its writer](crate::document::writer), which runs
//! the steps of a request through `run_steps`, visible to `document`
//! alone, and is built only by the loader (V1-B2) and, for tests,
//! `DocumentBuilder`, crate-private in `document::tests::test_support`.

use crate::arena::NodeId;
use crate::document::bounds::{self, BoundError};
use crate::document::element::{DefaultsData, DocElement, DocKind, PaletteData, ThemeData};
use crate::document::keyed::{KeyedMap, NameIndex};
use crate::document::mutation::error::MutationError;
use crate::document::mutation::inherited::inherited_seed;
use crate::document::mutation::validate::validate;
use crate::document::presentation::layer::Presentations;
use crate::document::shape::{validate_shape, validate_subtree, ShapeError};
use crate::document::values::{PaletteId, VarId, VerbId};
use crate::document::writer::{Derived, Writer};
use crate::engine::journal::JournalBuilder;
use crate::engine::structure::Subtree;
use crate::engine::tree::Tree;
use log::error;
use std::sync::Arc;

/// A node's external identity: unique within its document, never
/// reused while the document is open. `0` is reserved for "not yet
/// assigned" ([`NodeIdent::UNASSIGNED`]).
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeIdent(pub u32);

impl NodeIdent {
    /// The ident of a node no ident has been assigned to yet.
    pub const UNASSIGNED: NodeIdent = NodeIdent(0);
}

pub use crate::document::edit::EditDef;
pub use crate::document::presentation::PresentationDef;
pub use crate::document::verb::VerbDef;

/// What a map defines: its edits, presentations and verbs, which are
/// loaded, validated, saved and invoked. They are held by the
/// [`Map`](DocKind::Map) element, shared, and are not tree elements of
/// their own: no V1 code path adds, removes or edits one. The one change
/// is a font family's name inside them
/// ([`MapOp::ReplaceFontFamily`](crate::document::mutation::ops::MapOp::ReplaceFontFamily),
/// §5.7).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Definitions {
    /// The edits. An [`EditId`](crate::document::values::EditId) indexes
    /// this list.
    pub edits: Vec<EditDef>,
    /// The presentations. A
    /// [`PresentationId`](crate::document::values::PresentationId)
    /// indexes this list.
    pub presentations: Vec<PresentationDef>,
    /// The verbs. A [`VerbId`] indexes
    /// this list.
    pub verbs: Vec<VerbDef>,
    /// Every verb's id, to the `VerbId` it has: built when a document is
    /// made of these definitions ([`Self::index`]). No id and no order
    /// changes after (§5.7), so a verb named by id is one probe — what a link, a
    /// trigger, the console, IPC and a macro name one by (ruling D3.3
    /// item 2 on #252).
    pub(crate) verb_ids: NameIndex<VerbId>,
}

impl Definitions {
    /// The verb the map defines with `id`, and its index: what the
    /// console, IPC and a macro name a verb by. One probe of the index
    /// the document built (`Definitions::index`).
    ///
    /// The index is a field the type does not keep up itself: a
    /// `Definitions` no document was made of has none, and one whose
    /// verbs changed after would answer stale positions. Nothing does
    /// either today; a debug build says so loudly should something
    /// start to (ruling D3.4 item 5).
    pub fn verb_by_id(&self, id: &str) -> Option<(VerbId, &VerbDef)> {
        debug_assert!(
            self.verbs.is_empty() || !self.verb_ids.is_empty(),
            "Definitions::verb_by_id: {} verbs and no index; a document indexes them when it is made",
            self.verbs.len()
        );
        let verb = self.verb_ids.get(id)?;
        let def = self.verbs.get(usize::from(verb.0))?;
        // A check, not a lookup: in a test build the count of compares
        // it reads is put back as it was (`keyed::NAMES_COMPARED`).
        #[cfg(test)]
        let compared = crate::document::keyed::NAMES_COMPARED.with(std::cell::Cell::get);
        debug_assert!(
            def.id == id,
            "Definitions::verb_by_id: the index puts `{id}` at {verb:?}, which holds `{}`",
            def.id
        );
        #[cfg(test)]
        crate::document::keyed::NAMES_COMPARED.with(|count| count.set(compared));
        Some((verb, def))
    }

    /// Index every verb by its id, the first of a repeated id keeping it.
    /// What a document's constructors do before they share the
    /// definitions. O(verbs).
    pub(crate) fn index(&mut self) {
        let mut verb_ids = NameIndex::default();
        verb_ids.reserve(self.verbs.len());
        for (index, verb) in self.verbs.iter().enumerate() {
            if let Ok(index) = u16::try_from(index) {
                verb_ids.insert_first(verb.id.as_str(), VerbId(index));
            }
        }
        self.verb_ids = verb_ids;
    }
}

/// The names a map row gives — its theme's variables and its palettes —
/// indexed once, when a document is made: nothing renames either after
/// (no operation writes a variable's or a palette's name, and the map
/// row takes no insert or removal), so a name an edit or a presentation
/// writes is one probe, however many the map has (ruling D3.3 item 2 on
/// #252). The first of a repeated name keeps it, as a scan in order
/// found it.
#[derive(Clone, Debug, Default)]
pub(crate) struct MapNames {
    variables: NameIndex<VarId>,
    palettes: NameIndex<PaletteId>,
}

impl MapNames {
    /// The names of `tree`'s map row. O(variables + palettes).
    fn of(tree: &Tree<DocElement>) -> MapNames {
        let mut names = MapNames::default();
        if let Some((_, theme)) = theme(tree) {
            names.variables.reserve(theme.variables.len());
            for (index, variable) in theme.variables.iter().enumerate() {
                if let Ok(index) = u16::try_from(index) {
                    names.variables.insert_first(variable.as_str(), VarId(index));
                }
            }
        }
        for (id, palette) in palettes(tree) {
            names.palettes.insert_first(palette.name.as_str(), id);
        }
        names
    }
}

/// Why a tree could not become a [`Document`].
#[derive(Clone, Debug, PartialEq)]
pub enum DocumentError {
    /// The map row breaks the shape rules — the root is not a map, or
    /// it lacks its theme or defaults.
    Shape(ShapeError),
    /// Two nodes carry the same ident.
    DuplicateIdent(NodeIdent),
    /// A node carries [`NodeIdent::UNASSIGNED`].
    UnassignedIdent(NodeId),
    /// A number is out of its bound: a node ident, or a count an index
    /// type cannot address — palettes, theme variables or variants,
    /// verbs, edits or presentations.
    Bound {
        /// What was counted or read.
        what: &'static str,
        /// The bound it broke.
        error: BoundError,
    },
}

impl std::fmt::Display for DocumentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DocumentError::Shape(error) => write!(f, "{error}"),
            DocumentError::DuplicateIdent(ident) => write!(f, "two nodes carry the id {}", ident.0),
            DocumentError::UnassignedIdent(node) => write!(f, "node {node} has no id"),
            DocumentError::Bound { what, error } => write!(f, "{what}: {error}"),
        }
    }
}

impl std::error::Error for DocumentError {}

/// The index from a node's ident to its element, which only
/// [`Document::node_by_ident`] reads.
pub(crate) type IdentIndex = KeyedMap<NodeIdent, NodeId>;

/// The ident counter's start for a document whose highest node ident is
/// `highest` (`0` for a map with no node), and whose definitions name the
/// node idents `named`: one past the highest of them all (Q3, ruling R20
/// on #236). A node deleted while something still names it keeps its
/// ident retired across a save and a reload: a new node never takes an
/// ident a verb or a presentation still targets. The design's id rule
/// (§5.2) in one place, so that the loader and the test builder cannot
/// start it differently. O(the named idents); it saturates rather than
/// wraps, and a counter past
/// [`MAX_NODE_IDENT`](crate::document::bounds::MAX_NODE_IDENT) issues
/// no ident ([`Document::next_ident`]).
pub(crate) fn first_free_ident(highest: u32, named: impl IntoIterator<Item = u32>) -> u32 {
    named.into_iter().fold(highest, u32::max).saturating_add(1)
}

/// Every node ident `definitions` name: the hook through which a
/// definition's targets reach the ident counter ([`first_free_ident`]).
///
/// **The verbs' `nodes` targets are what it names** (V1-D3): every id a
/// step's `{ "nodes": [ids] }` lists. An edit (V1-D1) reaches its nodes
/// from where it runs and names none — a span link it sets names a URL
/// or a verb — and a presentation (V1-D2) plays on the nodes it is
/// started on and names none either. No other field of a saved map can
/// name a
/// node that is not in it. A node's `parent` and a link's `to` must name
/// a node of the map on load and in
/// [`check_savable`](crate::document::format::check_savable), so no
/// saved file can hold one that does not. The writer (B4) removes the
/// links into a removed node in the same request. Both are therefore
/// covered by the highest node ident.
pub(crate) fn idents_named_by(definitions: &Definitions) -> impl Iterator<Item = u32> + '_ {
    // Every field by name: a definition list added later is looked at
    // here, or fails to compile.
    let Definitions {
        edits: _,
        presentations: _,
        verbs,
        verb_ids: _,
    } = definitions;
    crate::document::verb::named_idents(verbs)
}

/// A map: a `Tree<DocElement>` whose root is the
/// [`Map`](DocKind::Map), its ident index and counter, what it derives
/// from its tree, its
/// [writer state](crate::document::writer) — the history, the revision, the
/// change feed and the open transaction — and the
/// [presentations](crate::document::presentation::layer) playing on it,
/// which are no part of the map.
///
/// Its fields are private to `document` (§8.4): outside it a document is
/// read through its read API and changed through its writer alone.
#[derive(Clone, Debug)]
pub struct Document {
    pub(in crate::document) tree: Tree<DocElement>,
    pub(in crate::document) ident_index: IdentIndex,
    pub(in crate::document) next_ident: u32,
    /// The map row's names, indexed when the document is made
    /// ([`MapNames`]); shared with a copy of the document.
    pub(in crate::document) names: Arc<MapNames>,
    pub(in crate::document) derived: Derived,
    pub(in crate::document) writer: Writer,
    pub(in crate::document) presentations: Presentations,
}

impl Document {
    /// Make `tree` a document: check the map row
    /// ([`validate_shape`] at the root, so the theme and the defaults
    /// are there), check every index bound (`bounds::MAX_PALETTES` and
    /// its siblings), index every node's ident, and start the ident
    /// counter one past the highest ident (at least `1`). An ident past
    /// [`MAX_NODE_IDENT`](crate::document::bounds::MAX_NODE_IDENT) is
    /// refused; a highest ident at the bound loads, with no ident left
    /// to issue.
    ///
    /// Only the root row is checked; whoever built the tree checks the
    /// rest — the loader calls [`validate_shape`] for every element as it
    /// builds. What the writer keeps beside the tree — the incoming
    /// links, the budget — is derived by a second pass
    /// ([`Derived::scan`]). Crate-private:
    /// a document is built by the test builder, never assembled by the
    /// app; the loader builds its indexes as it reads
    /// ([`Self::from_loaded`]).
    ///
    /// Cost: two passes over the tree, one hash insert per node and per
    /// link.
    pub(crate) fn from_tree(tree: Tree<DocElement>, definitions: Definitions) -> Result<Self, DocumentError> {
        validate_shape(&tree, tree.root()).map_err(DocumentError::Shape)?;
        check_indexes(&tree, &definitions)?;
        let mut ident_index = IdentIndex::default();
        let mut highest = 0;
        for id in tree.descendants() {
            let Some(node) = tree.arena()[id].get().as_node() else {
                continue;
            };
            if node.ident == NodeIdent::UNASSIGNED {
                return Err(DocumentError::UnassignedIdent(id));
            }
            bounds::check_node_ident(u64::from(node.ident.0)).map_err(|error| DocumentError::Bound {
                what: "node id",
                error,
            })?;
            if ident_index.insert(node.ident, id).is_some() {
                return Err(DocumentError::DuplicateIdent(node.ident));
            }
            highest = highest.max(node.ident.0);
        }
        let next_ident = first_free_ident(highest, idents_named_by(&definitions));
        let derived = Derived::scan(&tree, &definitions);
        let tree = carrying(tree, definitions);
        Ok(Document {
            names: Arc::new(MapNames::of(&tree)),
            tree,
            ident_index,
            next_ident,
            derived,
            writer: Writer::default(),
            presentations: Presentations::default(),
        })
    }

    /// Make a document of what the loader built: `tree`, whose every row
    /// the loader has checked, `ident_index`, which the loader built as
    /// it placed each node (unique idents, each within the bound, none
    /// unassigned), the highest ident in it, and what it derived as it
    /// built — the links into each node, the elements and the text
    /// counted. Checks the map row and the index bounds as
    /// [`Self::from_tree`] does, but does not walk the tree again to
    /// index it. Crate-private: only the loader holds indexes it built
    /// itself.
    ///
    /// Cost: one pass over the map's row (the palettes are counted).
    pub(crate) fn from_loaded(
        tree: Tree<DocElement>,
        definitions: Definitions,
        ident_index: IdentIndex,
        highest: u32,
        derived: Derived,
    ) -> Result<Self, DocumentError> {
        check_loaded(&tree, &definitions)?;
        let next_ident = first_free_ident(highest, idents_named_by(&definitions));
        let tree = carrying(tree, definitions);
        Ok(Document {
            names: Arc::new(MapNames::of(&tree)),
            tree,
            ident_index,
            next_ident,
            derived,
            writer: Writer::default(),
            presentations: Presentations::default(),
        })
    }

    /// The tree, read-only. The resolvers and the shape checks work
    /// from it. O(1).
    pub fn tree(&self) -> &Tree<DocElement> {
        &self.tree
    }

    /// The root: the [`Map`](DocKind::Map). O(1).
    pub fn root(&self) -> NodeId {
        self.tree.root()
    }

    /// The map's name: what its root holds. O(1).
    pub fn name(&self) -> &str {
        match self.tree.get(self.tree.root()).map(|node| node.get()) {
            Some(DocElement::Map(map)) => &map.name,
            _ => "",
        }
    }

    /// The node an external caller names by `ident` — the loader
    /// resolving a link, the console, IPC. Not for document-internal
    /// code, which holds `NodeId`s. O(1).
    pub fn node_by_ident(&self, ident: NodeIdent) -> Option<NodeId> {
        self.ident_index.get(&ident).copied()
    }

    /// How many idents the index holds: one per node of the tree. O(1).
    pub(crate) fn ident_count(&self) -> usize {
        self.ident_index.len()
    }

    /// The ident the next inserted node will be given, or `None` when
    /// the counter has passed
    /// [`MAX_NODE_IDENT`](crate::document::bounds::MAX_NODE_IDENT) and no
    /// ident is left to issue. O(1).
    pub fn next_ident(&self) -> Option<NodeIdent> {
        (self.next_ident <= bounds::MAX_NODE_IDENT).then_some(NodeIdent(self.next_ident))
    }

    /// `id` when it is in the tree ([`Tree::contains`]): not freed, and
    /// not in a subtree a change took out, which stays in the arena for
    /// the journal that holds it. O(1).
    fn live(&self, id: NodeId) -> Option<NodeId> {
        self.tree.contains(id).then_some(id)
    }

    /// The element at `id`, or `None` if `id` is not in the tree — a
    /// removed element included, though its journal still holds it. O(1).
    pub fn get(&self, id: NodeId) -> Option<&DocElement> {
        get(&self.tree, self.live(id)?)
    }

    /// `id`'s children, in sibling order (kind, then channel). Empty for
    /// an id not in the tree. No allocation.
    pub fn children(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        let id = self.live(id);
        id.into_iter().flat_map(|id| id.children(self.tree.arena()))
    }

    /// `id`'s parent; `None` for the root and for an id not in the tree.
    /// O(1).
    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.tree.node(self.live(id)?)?.parent()
    }

    /// How many [`Node`](DocKind::Node) elements are above `id`: `0`
    /// for a root node and for everything outside the nodes, `1` for a
    /// root node's children, and so on; `0` for an id not in the tree.
    /// O(depth): a one-off question — no walk asks it once per element
    /// (§20 rule 11).
    pub fn depth(&self, id: NodeId) -> usize {
        self.live(id).map_or(0, |id| depth(&self.tree, id))
    }

    /// The nearest [`Node`](DocKind::Node) at or above `id`: the node
    /// itself, or the node a section, span, frame, path or end belongs
    /// to. `None` for the map, theme, palettes and defaults, and for an
    /// id not in the tree. O(depth within the node).
    pub fn owning_node(&self, id: NodeId) -> Option<NodeId> {
        owning_node(&self.tree, self.live(id)?)
    }

    /// The theme. O(1).
    pub fn theme(&self) -> &ThemeData {
        // `from_tree` checked the map row, so the theme is there.
        theme(&self.tree).map_or(&EMPTY_THEME, |(_, theme)| theme)
    }

    /// The map's defaults. O(palettes): the defaults follow the
    /// palettes in the map row.
    pub fn defaults(&self) -> &DefaultsData {
        // `from_tree` checked the map row, so the defaults are there.
        defaults(&self.tree).map_or(&EMPTY_DEFAULTS, |(_, defaults)| defaults)
    }

    /// The palettes, in tree order: the `n`th is `PaletteId(n)`. No
    /// allocation.
    pub fn palettes(&self) -> impl Iterator<Item = (PaletteId, &PaletteData)> + '_ {
        palettes(&self.tree)
    }

    /// The definitions the map carries: what its root holds. O(1).
    pub fn definitions(&self) -> &Definitions {
        self.shared_definitions()
    }

    /// [`Self::definitions`], to keep while the document changes: a
    /// start of one of the map's own presentations reads its definition
    /// where the map keeps it ([`Self::start_defined`]). O(1).
    pub(in crate::document) fn shared_definitions(&self) -> &Arc<Definitions> {
        match get(&self.tree, self.tree.root()) {
            Some(DocElement::Map(map)) => &map.definitions,
            _ => &EMPTY_DEFINITIONS,
        }
    }

    /// The theme variable named `name`, if the theme has one. One probe
    /// of the index made with the document (`MapNames`).
    pub fn variable_named(&self, name: &str) -> Option<VarId> {
        self.names.variables.get(name)
    }

    /// The palette named `name`, if the map has one. One probe of the
    /// index made with the document (`MapNames`).
    pub fn palette_named(&self, name: &str) -> Option<PaletteId> {
        self.names.palettes.get(name)
    }

    /// Run `steps` in order on `journal`, each built from the document
    /// as the steps before it left it, validated
    /// ([`validate`]),
    /// and walked from its anchors with
    /// [`inherited_seed`]
    /// as every anchor's seed. A step that builds nothing is skipped.
    ///
    /// All or nothing: on the first step that fails to build, validate
    /// or walk, `journal` is abandoned — everything it recorded, earlier
    /// steps and earlier calls included, is undone and what its commands
    /// created is freed — and the error is returned. On success the
    /// builder comes back holding every step, for the caller to add to,
    /// close, and judge with
    /// [`validate_applied`](crate::document::mutation::validate::validate_applied).
    ///
    /// Each step is built from the document as the steps before it left
    /// it, which is not validated until the request is over: a step's
    /// closure may see a row that breaks the shape rules (see
    /// [`DocStep`](crate::document::mutation::step::DocStep)).
    ///
    /// The loop [the writer](crate::document::writer) runs a request's steps through, and
    /// the only code that walks a mutator over a document. Visible to
    /// `document` alone: no other code changes a document (rule 4).
    ///
    /// Cost: per step, its build, its validation and its walk.
    pub(in crate::document) fn run_steps(
        &mut self,
        steps: Vec<crate::document::mutation::step::DocStep>,
        mut journal: JournalBuilder<DocElement>,
    ) -> Result<JournalBuilder<DocElement>, MutationError> {
        for step in steps {
            let result = match step.build(self) {
                Ok(Some(walk)) => validate(&walk.mutator, self).and_then(|()| {
                    walk.mutator
                        .apply_at_journaled(&mut self.tree, &walk.anchors, inherited_seed, &mut journal)
                        .map_err(MutationError::from)
                }),
                Ok(None) => Ok(()),
                Err(error) => Err(error),
            };
            if let Err(error) = result {
                journal.abandon(&mut self.tree);
                return Err(error);
            }
        }
        Ok(journal)
    }

    /// [`validate_shape`] for the element at `id`: its own row, and a
    /// node's connector rule. O(children of `id`).
    pub fn validate_shape(&self, id: NodeId) -> Result<(), ShapeError> {
        validate_shape(&self.tree, id)
    }

    /// [`validate_subtree`]: every row of a detached subtree, judged
    /// before a structural insert puts it into a document; the root's
    /// connector rule is [`Self::validate_shape`]'s once it is in place.
    /// O(elements of `subtree`).
    pub fn validate_subtree(subtree: &Subtree<DocElement>) -> Result<(), ShapeError> {
        validate_subtree(subtree)
    }
}

/// What [`Document::theme`] returns if the theme were missing, which a
/// document's construction rules out. A `static` rather than a panic:
/// an accessor on an interactive path never panics.
static EMPTY_THEME: ThemeData = ThemeData {
    variables: Vec::new(),
    variants: Vec::new(),
    active: 0,
};

/// What [`Document::defaults`] returns if the defaults were missing,
/// which a document's construction rules out. See [`EMPTY_THEME`].
static EMPTY_DEFAULTS: std::sync::LazyLock<DefaultsData> = std::sync::LazyLock::new(DefaultsData::default);

/// What [`Document::definitions`] returns if the root were not the map,
/// which a document's construction rules out. See [`EMPTY_THEME`].
static EMPTY_DEFINITIONS: std::sync::LazyLock<Arc<Definitions>> = std::sync::LazyLock::new(Arc::default);

/// `tree`, its root holding `definitions`, indexed: the last step of
/// making a document. The one write of them beside
/// [`MapOp::ReplaceFontFamily`](crate::document::mutation::ops::MapOp::ReplaceFontFamily).
/// O(verbs).
fn carrying(mut tree: Tree<DocElement>, mut definitions: Definitions) -> Tree<DocElement> {
    definitions.index();
    let root = tree.root();
    let carried = tree.update(root, |element| {
        if let DocElement::Map(map) = element {
            map.definitions = Arc::new(definitions);
        }
    });
    if let Err(error) = carried {
        error!("document: the root cannot hold the map's definitions: {error}");
    }
    tree
}

/// The element at `id` in `tree`'s arena, or `None` if the arena does
/// not hold it. **A removed element is still there**, for the journal
/// that holds it: the reads of a removal itself — the change feed's
/// addresses, the projector's and the writer's own bookkeeping — use
/// this, and everything that asks about the document as it stands uses
/// [`Document::get`], which answers by [`Tree::contains`]. O(1).
pub fn get(tree: &Tree<DocElement>, id: NodeId) -> Option<&DocElement> {
    tree.get(id).map(|node| node.get())
}

/// [`Document::depth`] over a tree's arena, as [`get`] reads it. O(depth).
pub fn depth(tree: &Tree<DocElement>, id: NodeId) -> usize {
    if tree.get(id).is_none() {
        return 0;
    }
    crate::engine::tree::climb(tree.arena(), id)
        .skip(1)
        .filter(|&a| tree.arena()[a].get().kind() == DocKind::Node)
        .count()
}

/// [`Document::owning_node`] over a tree's arena: a removed element's
/// owning node included, as [`get`] reads it. O(depth within the node).
pub fn owning_node(tree: &Tree<DocElement>, id: NodeId) -> Option<NodeId> {
    tree.get(id)?;
    crate::engine::tree::climb(tree.arena(), id).find(|&a| tree.arena()[a].get().kind() == DocKind::Node)
}

/// The theme element of `tree` and its data: the map's first child.
/// O(1).
pub fn theme(tree: &Tree<DocElement>) -> Option<(NodeId, &ThemeData)> {
    let first = tree.root().children(tree.arena()).next()?;
    match tree.arena()[first].get() {
        DocElement::Theme(theme) => Some((first, theme)),
        _ => None,
    }
}

/// The defaults element of `tree` and its data: the map's child after
/// the theme and the palettes. O(palettes).
pub fn defaults(tree: &Tree<DocElement>) -> Option<(NodeId, &DefaultsData)> {
    tree.root()
        .children(tree.arena())
        .take_while(|&c| tree.arena()[c].get().kind() <= DocKind::Defaults)
        .find_map(|c| match tree.arena()[c].get() {
            DocElement::Defaults(defaults) => Some((c, &**defaults)),
            _ => None,
        })
}

/// The palettes of `tree`, in tree order, numbered. Only the first
/// [`MAX_PALETTES`](crate::document::bounds::MAX_PALETTES) have an id:
/// past them the iteration ends rather than alias an id (a `Document`
/// refuses such a tree). No allocation.
pub fn palettes(tree: &Tree<DocElement>) -> impl Iterator<Item = (PaletteId, &PaletteData)> + '_ {
    tree.root()
        .children(tree.arena())
        .take_while(move |&c| tree.arena()[c].get().kind() <= DocKind::Palette)
        .filter_map(move |c| match tree.arena()[c].get() {
            DocElement::Palette(palette) => Some(palette),
            _ => None,
        })
        .enumerate()
        .map_while(|(n, palette)| Some((PaletteId(u16::try_from(n).ok()?), palette)))
}

/// Refuse a tree or definitions with more of something than its index
/// type addresses: past the bound an id would alias another.
/// What [`Document::from_loaded`] checks of a loaded tree beside its
/// index: the map row and the header's counts. The format's check that a
/// document's file would load asks the same, of the tree it builds.
pub(crate) fn check_loaded(tree: &Tree<DocElement>, definitions: &Definitions) -> Result<(), DocumentError> {
    validate_shape(tree, tree.root()).map_err(DocumentError::Shape)?;
    check_indexes(tree, definitions)
}

fn check_indexes(tree: &Tree<DocElement>, definitions: &Definitions) -> Result<(), DocumentError> {
    let bound = |what: &'static str, count: usize, max: usize| {
        bounds::check_count(count, max).map_err(|error| DocumentError::Bound { what, error })
    };
    let palettes = tree
        .root()
        .children(tree.arena())
        .filter(|&c| tree.arena()[c].get().kind() == DocKind::Palette)
        .count();
    bound("palettes", palettes, bounds::MAX_PALETTES)?;
    if let Some((_, theme)) = theme(tree) {
        bound(
            "theme variables",
            theme.variables.len(),
            bounds::MAX_THEME_VARIABLES,
        )?;
        bound("theme variants", theme.variants.len(), bounds::MAX_THEME_VARIANTS)?;
    }
    bound("verbs", definitions.verbs.len(), bounds::MAX_VERBS)?;
    bound("edits", definitions.edits.len(), bounds::MAX_EDITS)?;
    bound(
        "presentations",
        definitions.presentations.len(),
        bounds::MAX_PRESENTATIONS,
    )?;
    Ok(())
}

/// The palette `id` names in `tree`. O(palettes).
pub fn palette(tree: &Tree<DocElement>, id: PaletteId) -> Option<&PaletteData> {
    palettes(tree).find(|(n, _)| *n == id).map(|(_, palette)| palette)
}
