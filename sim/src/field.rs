//! The disturbed tiles of one stretch of ground.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::cell::{Cell, SIDE, Since, Tile, TileKey};
use crate::substance::{Substance, Table};

/// The ground as nobody has touched it.
pub trait Site {
    /// Fills in how high the solid ground of `tile` is (1/64 mm) and what lies on it. False while
    /// that is not known: it is a guess then.
    fn lay(&self, tile: TileKey, ground: &mut [i32], cells: &mut [Cell]) -> bool;

    /// What the weather has done to `tile` by now, whose middle is `height` high (1/64 mm). It
    /// stays the same where there is no weather.
    fn since(&self, _tile: TileKey, _height: i32) -> Since {
        Since::default()
    }
}

/// `tile` as nobody has touched it, and whether that is known.
pub(crate) fn lay(tile: TileKey, site: &dyn Site) -> (Tile, bool) {
    let mut new = Tile::new();
    let known = site.lay(tile, &mut new.ground, &mut new.cells);
    new.since = site.since(tile, new.middle());
    (new, known)
}

/// Loose ground of one substance.
pub struct Field {
    pub(crate) table: Table,
    pub(crate) tiles: BTreeMap<TileKey, Arc<Tile>>,
    /// The part of each that may still slide.
    pub(crate) awake: BTreeMap<TileKey, Part>,
    /// Those that changed since [`Self::take_changed`].
    pub(crate) changed: BTreeSet<TileKey>,
    /// Those laid by a guess.
    guessed: BTreeSet<TileKey>,
}

impl Field {
    pub fn new(substance: Substance) -> Self {
        Self {
            table: Table::new(substance),
            tiles: BTreeMap::new(),
            awake: BTreeMap::new(),
            changed: BTreeSet::new(),
            guessed: BTreeSet::new(),
        }
    }

    /// What it is made of.
    pub fn substance(&self) -> &Substance {
        &self.table.of
    }

    pub fn tiles(&self) -> impl Iterator<Item = (TileKey, &Arc<Tile>)> {
        self.tiles.iter().map(|(&key, tile)| (key, tile))
    }

    /// Whoever keeps it has it as it is now: the next change is made to a copy.
    pub fn tile(&self, key: TileKey) -> Option<&Arc<Tile>> {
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

    /// Reads the solid ground under `tile` again: something dug or built there. What lies on
    /// it stays, and slides if it now stands too steep. While the site does not know, all stays.
    pub fn ground_changed(&mut self, tile: TileKey, site: &dyn Site) {
        let Some(own) = self.tiles.get_mut(&tile) else {
            return;
        };
        let (new, known) = lay(tile, site);
        if !known {
            return;
        }
        for (index, new) in new.ground.iter().enumerate() {
            if own.ground[index] != *new {
                Arc::make_mut(own).ground[index] = *new;
                self.changed.insert(tile);
                add(&mut self.awake, tile, Part::cell(index));
            }
        }
    }

    /// Lets go of a tile: what lies there is again what the site says. It counts as changed.
    pub fn forget(&mut self, tile: TileKey) {
        if self.tiles.remove(&tile).is_some() {
            self.awake.remove(&tile);
            self.changed.insert(tile);
        }
    }

    /// Lets go of the tiles that were laid before the site knew their ground: the next to tread
    /// there lays them again.
    pub fn forget_guesses(&mut self) {
        for tile in std::mem::take(&mut self.guessed) {
            self.forget(tile);
        }
    }

    /// Has `tile` as it was once, lying still.
    pub fn put(&mut self, key: TileKey, tile: Arc<Tile>) {
        self.awake.remove(&key);
        self.guessed.remove(&key);
        self.tiles.insert(key, tile);
        self.changed.insert(key);
    }

    /// How high the solid ground at `place` is (1/64 mm), and what lies on it. Lays the tile if
    /// nobody was there yet.
    pub fn look(&mut self, face: u8, place: [i64; 2], site: &dyn Site) -> (i32, Cell) {
        let cell = place.map(|p| p.div_euclid(crate::press::PLACE) as i32);
        let (key, index) = split(face, cell);
        let tile = self.laid(key, site);
        (tile.ground[index], tile.cells[index])
    }

    pub(crate) fn laid(&mut self, key: TileKey, site: &dyn Site) -> &Tile {
        self.tiles.entry(key).or_insert_with(|| {
            let (tile, known) = lay(key, site);
            if !known {
                self.guessed.insert(key);
            }
            Arc::new(tile)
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
