// SPDX-License-Identifier: MPL-2.0

//! The rubber band, drawn on the chrome layer: the chrome's first user
//! (design §12.1). Four box runs — the top and bottom edges, the left
//! and right sides — in dashed box-drawing glyphs ([`super::outline`]),
//! sitting in the chrome from the view's load on, hidden (opacity 0)
//! while no band is out. Moving the band replaces those four runs'
//! payloads through the view's journaled chrome write
//! (`MapView::apply_chrome`); nothing else in the chrome, and nothing in
//! the five glyph layers, is touched. Native, with the rubber band's
//! gesture.

use baumhard::arena::NodeId;
use baumhard::engine::tree::Placement;
use baumhard::flow::Rect;
use baumhard::font::fonts::FontSystemLease;
use baumhard::gfx_structs::element::GfxElement;
use baumhard::gfx_structs::mutator::GfxMutation;
use baumhard::gfx_structs::tree::GfxTree;
use baumhard::projection::RUN_CHANNEL;
use glam::Vec2;

use super::outline::{self, OutlineStyle, Sizing, StrokeModel, Strokes};

/// The band's corners, in the order top-left, top-right, bottom-left,
/// bottom-right: the console frame's rounded arcs.
pub(crate) const BAND_CORNERS: [char; 4] = ['\u{256D}', '\u{256E}', '\u{2570}', '\u{256F}'];

/// The band's top and bottom edges, one per cell: a light triple dash.
pub(crate) const BAND_HORIZONTAL: char = '\u{2504}'; // ┄

/// The band's sides, one per row: a light triple dash, upright.
pub(crate) const BAND_VERTICAL: char = '\u{2506}'; // ┆

/// The alpha the band's cyan is drawn at: opaque, so that where its glyphs
/// overlap does not show. The one row of a band little taller than a row
/// lies over both its corners' arms, two thirds of its side drawn twice.
/// Its strokes are about a unit thick, so what it sweeps over stays
/// readable.
const BAND_ALPHA: u8 = 255;

/// The band's outline: its glyphs one size however far it is dragged,
/// capped in number ([`outline::MAX_CELLS`]).
pub(crate) const BAND: OutlineStyle = OutlineStyle {
    corners: BAND_CORNERS,
    horizontal: BAND_HORIZONTAL,
    vertical: BAND_VERTICAL,
    alpha: BAND_ALPHA,
    sizing: Sizing::Fixed,
};

/// The four runs of the band, in the chrome layer: top, bottom, left,
/// right.
pub(super) type BandRuns = [NodeId; 4];

/// Put the band's four runs in `chrome`, hidden, under its root, and
/// return them. Called once, when the chrome is built.
pub(super) fn plant(chrome: &mut GfxTree) -> BandRuns {
    let root = chrome.root();
    let mut fonts = FontSystemLease::new("view::band::plant");
    std::array::from_fn(|_| {
        let run = outline::run_of("", Vec2::ZERO, 0.0, BAND_ALPHA, &mut fonts);
        chrome
            .insert_child(root, GfxElement::new_run(run, RUN_CHANNEL, 0), Placement::Last)
            .expect("the chrome's root takes a child")
    })
}

/// What sets the band's four runs, in [`BandRuns`] order, to a band over
/// `rect`, or hides them with `None`: its strokes at the distances the
/// band always stood at ([`StrokeModel::standing`]), its corners meeting
/// its edges and sides. `model` is where its glyphs draw them, measured
/// here when it is `None`: at the band's first draw and after faces were
/// added, not at every move.
///
/// Cost: four box shapings, of at most [`outline::MAX_CELLS`] glyphs and
/// one more each.
pub(super) fn mutations(rect: Option<Rect>, model: &mut Option<StrokeModel>) -> [Vec<GfxMutation>; 4] {
    let mut fonts = FontSystemLease::new("view::band");
    let Some(rect) = rect else {
        return std::array::from_fn(|_| outline::hidden(&BAND, &mut fonts));
    };
    let model = *model.get_or_insert_with(|| StrokeModel::of(&BAND, &mut fonts));
    let strokes = Strokes::around(rect, model.standing());
    outline::lay(&strokes, &model, &BAND, &[]).map(|line| line.mutations(&BAND, &mut fonts))
}
