//! What lies where nobody trod: the component's word over whatever is solid.

use std::collections::BTreeSet;
use std::sync::Arc;

use glam::DVec3;
use loose_ground_sim::{Cell, MM, SIDE, Site, Substance, TileKey};
use parking_lot::Mutex;
use pulsar_solids::round::RoundArea;
use pulsar_solids::{ColumnArea, Placement, SolidColumns, SolidSource};

use crate::place::{CELL, Place};

/// How high the ground is where there is none: over 4 km down.
pub(crate) const NOWHERE: i32 = -(1 << 28);

/// The box a layer lies in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Bounds {
    pub at: Placement,
    pub half: DVec3,
}

/// The ground a layer lies on, as it is during one run.
pub(crate) struct Ground {
    pub place: Place,
    /// The planet's own.
    pub own: Option<Arc<dyn SolidSource>>,
    pub others: Vec<Arc<dyn SolidSource>>,
    pub of: Substance,
    pub cover: Cell,
    pub bounds: Option<Bounds>,
    /// Tiles whose ground is still loading.
    pub unknown: Mutex<BTreeSet<TileKey>>,
}

/// A square of cells on a face. From afar each stands for `1 << level` of them
/// each way, and what lies there is what lies in its middle.
pub(crate) struct Square {
    pub face: u8,
    pub level: u8,
    /// Its first cell, in cells of its level.
    pub first: [i64; 2],
    pub side: usize,
}

/// From this level on a planet's own ground is read from its map: seen from so
/// far away, only which way it goes up matters.
const MAPPED: u8 = 4;

impl Ground {
    /// Adds what is solid in a square. False while some of it is loading.
    fn columns(&self, square: &Square, out: &mut SolidColumns) -> bool {
        let wide = f64::from(1u32 << square.level);
        let first = square.first.map(|n| n as f64 * wide);
        let size = [square.side as u32; 2];
        match self.place {
            Place::Flat => {
                let area = ColumnArea {
                    min: first.map(|n| n * CELL),
                    cell: CELL * wide,
                    size,
                };
                let known = self.others.iter().map(|source| source.columns(&area, out));
                known.fold(true, |all, known| all & known)
            }
            Place::Round { at, cell, .. } => {
                let area = RoundArea {
                    face: square.face,
                    min: first.map(|n| n * cell),
                    cell: cell * wide,
                    size,
                };
                let own = self.own.as_ref().is_some_and(|own| {
                    if square.level < MAPPED {
                        return own.round_columns(&area, out);
                    }
                    let mut tops = Vec::new();
                    let known = own.round_map(&area, &mut tops);
                    for (index, top) in tops.into_iter().enumerate() {
                        if let Some(top) = top {
                            out.add_of(index, f64::NEG_INFINITY, top.height, top.surface);
                        }
                    }
                    known
                });
                let known = self.others.iter();
                let known = known.map(|source| source.columns_around(&at, &area, out));
                known.fold(own, |all, known| all & known)
            }
        }
    }

    fn within(&self, face: u8, cell: [f64; 2], over: f64) -> bool {
        self.bounds.is_none_or(|bounds| {
            let local = bounds.at.to_local(self.place.above(face, cell, over));
            local.abs().cmple(bounds.half).all()
        })
    }

    /// How high the solid ground is in a square, and what lies on it where
    /// nobody trod. False while some of it is loading.
    pub fn untrodden(&self, square: &Square, ground: &mut [i32], cells: &mut [Cell]) -> bool {
        let wide_cell = 1 << square.level;
        let margin = self.of.margin(self.cover, wide_cell);
        let wide = square.side + 2 * margin;
        let whole = Square {
            first: square.first.map(|n| n - margin as i64),
            side: wide,
            ..*square
        };
        let mut columns = SolidColumns::default();
        let known = self.columns(&whole, &mut columns);
        let base = match self.place {
            Place::Flat => 0.0,
            Place::Round { radius, .. } => radius,
        };
        let mut around = Vec::with_capacity(wide * wide);
        let mut lies = Vec::with_capacity(wide * wide);
        // It fell from the sky, so it is on the highest thing there.
        columns.solid(wide * wide, |solids| {
            let index = around.len();
            let top = solids.last().map(|solid| solid.top - base);
            let top = top.filter(|top| top.is_finite());
            let on = [index % wide, index / wide];
            let middle = [0, 1]
                .map(|n| ((whole.first[n] + on[n] as i64) as f64 + 0.5) * f64::from(wide_cell));
            around.push(top.map_or(NOWHERE, |top| (top * 1000.0 * f64::from(MM)).round() as i32));
            lies.push(top.is_some_and(|top| self.within(square.face, middle, top)));
        });
        for (index, ground) in ground.iter_mut().enumerate() {
            let (x, y) = (index % square.side, index / square.side);
            *ground = around[(y + margin) * wide + x + margin];
        }
        self.of
            .lie(self.cover, wide_cell, &around, &lies, margin, cells);
        known
    }
}

impl Site for Ground {
    fn lay(&self, tile: TileKey, ground: &mut [i32], cells: &mut [Cell]) {
        profiling::profile_scope!("LooseGround::Lay");
        let square = Square {
            face: tile.face,
            level: 0,
            first: tile.at.map(|n| i64::from(n) * SIDE as i64),
            side: SIDE,
        };
        if !self.untrodden(&square, ground, cells) {
            self.unknown.lock().insert(tile);
        }
    }
}
