//! The disturbed tiles of one stretch of ground.

use std::collections::{BTreeMap, BTreeSet};

use crate::cell::{Cell, SIDE, Tile, TileKey};
use crate::substance::{Substance, Table};

/// The ground as nobody has touched it.
pub trait Site {
    /// Fills in how high the solid ground of `tile` is (1/64 mm) and what lies on it.
    fn lay(&self, tile: TileKey, ground: &mut [i32], cells: &mut [Cell]);
}

/// Loose ground of one substance.
pub struct Field {
    pub(crate) table: Table,
    pub(crate) tiles: BTreeMap<TileKey, Tile>,
    /// The part of each that may still slide.
    pub(crate) awake: BTreeMap<TileKey, Part>,
    /// Those that changed since [`Self::take_changed`].
    pub(crate) changed: BTreeSet<TileKey>,
}

impl Field {
    pub fn new(substance: Substance) -> Self {
        Self {
            table: Table::new(substance),
            tiles: BTreeMap::new(),
            awake: BTreeMap::new(),
            changed: BTreeSet::new(),
        }
    }

    /// What it is made of.
    pub fn substance(&self) -> &Substance {
        &self.table.of
    }

    pub fn tiles(&self) -> impl Iterator<Item = (TileKey, &Tile)> {
        self.tiles.iter().map(|(&key, tile)| (key, tile))
    }

    pub fn tile(&self, key: TileKey) -> Option<&Tile> {
        self.tiles.get(&key)
    }

    /// Whether everything lies still.
    pub fn rests(&self) -> bool {
        self.awake.is_empty()
    }

    /// The tiles that changed since the last call: what a picture or another machine lacks.
    pub fn take_changed(&mut self) -> BTreeSet<TileKey> {
        std::mem::take(&mut self.changed)
    }

    pub(crate) fn tile_or_lay(&mut self, key: TileKey, site: &dyn Site) -> &mut Tile {
        self.tiles.entry(key).or_insert_with(|| {
            let mut tile = Tile::new();
            site.lay(key, &mut tile.ground, &mut tile.cells);
            tile
        })
    }
}

/// Cells of a tile, from the first to the last along each axis.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Part {
    pub first: [usize; 2],
    pub last: [usize; 2],
}

impl Part {
    pub fn cell(index: usize) -> Self {
        let on = [index % SIDE, index / SIDE];
        Self {
            first: on,
            last: on,
        }
    }

    /// Both, and what is between them.
    pub fn with(self, other: Self) -> Self {
        Self {
            first: [0, 1].map(|n| self.first[n].min(other.first[n])),
            last: [0, 1].map(|n| self.last[n].max(other.last[n])),
        }
    }
}

/// Adds `part` of tile `key` to `parts`.
pub(crate) fn add(parts: &mut BTreeMap<TileKey, Part>, key: TileKey, part: Part) {
    parts
        .entry(key)
        .and_modify(|own| *own = own.with(part))
        .or_insert(part);
}

/// The tile a cell is on, and where on it.
pub(crate) fn split(face: u8, cell: [i32; 2]) -> (TileKey, usize) {
    let side = SIDE as i32;
    let at = cell.map(|c| c.div_euclid(side));
    let on = cell.map(|c| c.rem_euclid(side) as usize);
    (TileKey { face, at }, on[1] * SIDE + on[0])
}
