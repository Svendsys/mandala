// SPDX-License-Identifier: MPL-2.0

//! The trails far lines share (#436).
//!
//! A far line's trail is a function of its body, of how many beats it has
//! and of the way it is laid ([`voice::trail_spans`]), and its words of
//! the node they are of. The lines of a map mostly have one body, so N
//! lines have few trails between them.
//! [`ShapeCache`](crate::projection::shapes::ShapeCache) keeps nothing
//! alive, and a line that shortens its trails lets go of the longer ones
//! it tried: the next line then shaped each of them again, and inked it,
//! for the same glyphs. This cache holds what a pass used, so each is
//! made once.
//!
//! **What it holds.** The trails and the words the last pass that drew a
//! far line used, and no others:
//! [`settle`](crate::projection::trails::TrailCache::settle) drops the
//! rest at the end of it. A pass that draws none leaves them, so the
//! lines at a node that is dragged find theirs again. A trail is found by
//! its body's key, by the `Arc` that all the lines of an equal body hold
//! ([`shapes`]), which its entry holds too, so
//! no other key comes to lie where it did.
//!
//! A shaping is of the faces installed. A rescan that moves them clears
//! `ShapeCache`, so a body shaped again after it has a key of its own,
//! and finds none of the trails made before.

use std::sync::Arc;

use rustc_hash::FxHashMap;

use crate::font::fonts::FontSystemLease;
use crate::projection::shapes::ShapeCache;
use crate::projection::stages::{ring_inked, shaped_run};
use crate::projection::state::{RunFlow, RunKey, TrailFlow};
use crate::projection::voice;

/// Which trail of a body: how many beats, and [`voice::trail_spans`]'
/// `back` and `steep`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct TrailWay {
    pub(crate) count: usize,
    pub(crate) back: bool,
    pub(crate) steep: bool,
}

/// A trail, and what it is found by.
struct Held {
    /// Its body's key: held so that nothing else comes to its address.
    _body: Option<Arc<RunKey>>,
    trail: TrailFlow,
    /// The last pass that used it.
    pass: u64,
}

/// See the [module docs](self).
#[derive(Default)]
pub(crate) struct TrailCache {
    /// By the address of the body's key, `0` for a line of none.
    trails: FxHashMap<(usize, TrailWay), Held>,
    /// The words' shapings and the last pass that used each, by the address
    /// of its key: held for [`ShapeCache`] to find.
    words: FxHashMap<usize, (RunFlow, u64)>,
    /// The pass running, and whether it has used anything.
    pass: u64,
    used: bool,
    /// How many trails it has made: what the tests read. Test builds only.
    #[cfg(test)]
    pub(crate) made: usize,
}

impl TrailCache {
    /// The trail of `body` that `way` names; made from `was`, the line's
    /// own, where the cache has none. O(1) for one it has; otherwise
    /// [`voice::trail_spans`]', and a shaping and an inking of those that
    /// `was` is not of.
    pub(crate) fn trail(
        &mut self,
        body: Option<&Arc<RunKey>>,
        way: TrailWay,
        was: &TrailFlow,
        shapes: &mut ShapeCache,
        fonts: &mut FontSystemLease,
    ) -> TrailFlow {
        self.used = true;
        let key = (body.map_or(0, |body| Arc::as_ptr(body) as usize), way);
        if let Some(held) = self.trails.get_mut(&key) {
            held.pass = self.pass;
            return held.trail.clone();
        }
        #[cfg(test)]
        {
            self.made += 1;
        }
        let spans = body.map_or(&[][..], |body| &body.spans);
        let voice::TrailSpans { spans, last, read } =
            voice::trail_spans(spans, way.count, way.back, way.steep);
        let mut flow = was.flow.clone();
        let inks = flow.as_ref().map(|f| f.shaped.clone()).zip(was.inked.clone());
        let run = shaped_run(&mut flow, RunKey { spans }, shapes, fonts);
        let inked = Some(ring_inked(&run, true, inks, fonts));
        let trail = TrailFlow {
            flow,
            inked,
            last,
            read,
        };
        let held = Held {
            _body: body.cloned(),
            trail: trail.clone(),
            pass: self.pass,
        };
        self.trails.insert(key, held);
        trail
    }

    /// Hold `words`, for the next line to the same node to find. O(1).
    pub(crate) fn hold(&mut self, words: &RunFlow) {
        self.used = true;
        let held = (words.clone(), self.pass);
        self.words.insert(Arc::as_ptr(&words.key) as usize, held);
    }

    /// End a pass: drop what it did not use, if it used any. O(what is
    /// held) then, O(1) otherwise.
    pub(crate) fn settle(&mut self) {
        if !std::mem::take(&mut self.used) {
            return;
        }
        let pass = self.pass;
        self.trails.retain(|_, held| held.pass == pass);
        self.words.retain(|_, (_, last)| *last == pass);
        self.pass += 1;
    }

    /// How many trails and how many words it holds. Test builds only.
    #[cfg(test)]
    pub(crate) fn len(&self) -> (usize, usize) {
        (self.trails.len(), self.words.len())
    }
}
