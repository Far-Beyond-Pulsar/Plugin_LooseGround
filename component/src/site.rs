//! What lies where nobody trod: the component's word over whatever is solid.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::sync::Arc;

use glam::DVec3;
use loose_ground_sim::{Cell, MM, SIDE, Site, Substance, TileKey};
use pulsar_solids::round::RoundArea;
use pulsar_solids::{ColumnArea, Placement, SolidColumns, SolidSource};

use crate::place::{CELL, Place};

/// How high the ground is where there is none: over 4 km down.
const NOWHERE: i32 = -(1 << 28);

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
    pub unknown: RefCell<BTreeSet<TileKey>>,
}

impl Ground {
    /// Adds what is solid in `size` columns each way from cell `first` of a
    /// face. False while some of it is loading.
    fn columns(&self, face: u8, first: [f64; 2], size: u32, out: &mut SolidColumns) -> bool {
        match self.place {
            Place::Flat => {
                let area = ColumnArea {
                    min: first.map(|n| n * CELL),
                    cell: CELL,
                    size: [size; 2],
                };
                let known = self.others.iter().map(|source| source.columns(&area, out));
                known.fold(true, |all, known| all & known)
            }
            Place::Round { at, cell, .. } => {
                let area = RoundArea {
                    face,
                    min: first.map(|n| n * cell),
                    cell,
                    size: [size; 2],
                };
                let own = self.own.as_ref();
                let own = own.is_some_and(|own| own.round_columns(&area, out));
                let known = self.others.iter();
                let known = known.map(|source| source.columns_around(&at, &area, out));
                known.fold(own, |all, known| all & known)
            }
        }
    }

    fn within(&self, tile: TileKey, on: [i32; 2], over: f64) -> bool {
        self.bounds.is_none_or(|bounds| {
            let local = bounds.at.to_local(self.place.world(tile, on, over));
            local.abs().cmple(bounds.half).all()
        })
    }
}

impl Site for Ground {
    fn lay(&self, tile: TileKey, ground: &mut [i32], cells: &mut [Cell]) {
        profiling::profile_scope!("LooseGround::Lay");
        let margin = self.of.margin(self.cover);
        let wide = SIDE + 2 * margin;
        let first = tile.at.map(|n| f64::from(n) * SIDE as f64 - margin as f64);
        let mut columns = SolidColumns::default();
        if !self.columns(tile.face, first, wide as u32, &mut columns) {
            self.unknown.borrow_mut().insert(tile);
        }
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
            let on = [index % wide, index / wide].map(|n| n as i32 - margin as i32);
            around.push(top.map_or(NOWHERE, |top| (top * 1000.0 * f64::from(MM)).round() as i32));
            lies.push(top.is_some_and(|top| self.within(tile, on, top)));
        });
        for (index, ground) in ground.iter_mut().enumerate() {
            *ground = around[(index / SIDE + margin) * wide + index % SIDE + margin];
        }
        self.of.lie(self.cover, &around, &lies, margin, cells);
    }
}
