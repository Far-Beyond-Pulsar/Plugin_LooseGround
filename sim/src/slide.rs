//! What stands too steep slides.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::cell::{CELL, Cell, SIDE, Tile, TileKey};
use crate::field::{Field, Part, Site, add};

/// The share of what is too much between two cells that moves in a step. A cell has four
/// neighbours, so with an eighth to each two of them never change places.
const PART: i32 = 8;

/// What crosses the side between a cell of a tile and the one before it along `axis`: to the
/// cell, or from it (less than nothing).
struct Crossing {
    index: usize,
    axis: usize,
    amount: i32,
}

/// What slides into a cell, and what the one it leaves was.
struct Gain {
    key: TileKey,
    index: usize,
    amount: u16,
    was: Cell,
}

impl Field {
    /// Lets everything that stands too steep slide a step, and says whether anything did.
    /// A pressed print settles in some tens of steps. Only what changed since the last step,
    /// and what is beside it, is looked at.
    pub fn settle(&mut self, site: &dyn Site) -> bool {
        // The sides around the cells that changed, each kept by the cell after it.
        let mut asked: BTreeMap<TileKey, Part> = BTreeMap::new();
        for (key, part) in std::mem::take(&mut self.awake) {
            let last = part.last.map(|n| (n + 1).min(SIDE - 1));
            add(&mut asked, key, Part { last, ..part });
            for axis in 0..2 {
                if part.last[axis] == SIDE - 1 {
                    let mut over = part;
                    (over.first[axis], over.last[axis]) = (0, 0);
                    add(&mut asked, beside(key, axis, 1), over);
                }
            }
        }
        for (&key, part) in &asked {
            self.laid(key, site);
            for axis in 0..2 {
                if part.first[axis] == 0 {
                    self.laid(beside(key, axis, -1), site);
                }
            }
        }
        // Everything is worked out from the ground as it is, then done.
        let crossings: Vec<(TileKey, Vec<Crossing>)> = asked
            .iter()
            .map(|(&key, part)| (key, self.crossings(key, part)))
            .collect();
        // All losses first, then all gains: what a cell gains is as the cell it left was.
        let mut gains = Vec::new();
        for (key, crossings) in &crossings {
            self.leave(*key, crossings, &mut gains);
        }
        let any = !gains.is_empty();
        for Gain {
            key,
            index,
            amount,
            was,
        } in gains
        {
            let tile = Arc::make_mut(self.tiles.get_mut(&key).expect("laid"));
            let cell = &mut tile.cells[index];
            // What slid has broken up.
            *cell = cell.mixed(amount, was.firm / 2, was.wet);
            self.changed.insert(key);
            add(&mut self.awake, key, Part::cell(index));
        }
        any
    }

    /// What crosses the sides before each cell of a part of a tile.
    fn crossings(&self, key: TileKey, part: &Part) -> Vec<Crossing> {
        let own = &self.tiles[&key];
        let before = [0, 1].map(|axis| self.tiles.get(&beside(key, axis, -1)));
        let look = |tile: &Tile, index: usize| {
            let cell = tile.cells[index];
            (cell, tile.ground[index] + self.table.depth(cell))
        };
        let mut crossings = Vec::new();
        for y in part.first[1]..=part.last[1] {
            for x in part.first[0]..=part.last[0] {
                let index = y * SIDE + x;
                let here = look(own, index);
                for (axis, on) in [x, y].into_iter().enumerate() {
                    let stride = [1, SIDE][axis];
                    let there = if on > 0 {
                        look(own, index - stride)
                    } else {
                        look(before[axis].expect("laid"), index + stride * (SIDE - 1))
                    };
                    let amount = self.moves(there, here);
                    if amount != 0 {
                        crossings.push(Crossing {
                            index,
                            axis,
                            amount,
                        });
                    }
                }
            }
        }
        crossings
    }

    /// What slides from cell `a` to `b` beside it (less than nothing: from `b` to `a`).
    fn moves(&self, a: (Cell, i32), b: (Cell, i32)) -> i32 {
        let (from, to, sign) = if a.1 >= b.1 { (a, b, 1) } else { (b, a, -1) };
        // Nothing stands less steep than it does loose and dry: most sides end here.
        let least = (self.table.of.stands[0] * CELL as u32 / 256) as i32;
        if from.1 - to.1 < least {
            return 0;
        }
        let over = from.1 - to.1 - self.table.of.stands_at(from.0.firm, from.0.wet);
        if over < PART || from.0.amount == 0 {
            return 0;
        }
        let amount = i64::from(over / PART) * 256 / i64::from(self.table.swell(from.0.firm));
        let most = (from.0.amount / 4).min((u16::MAX - to.0.amount) / 4);
        sign * amount.min(i64::from(most)) as i32
    }

    /// Takes what crosses a tile's sides out of the cells it leaves.
    fn leave(&mut self, key: TileKey, crossings: &[Crossing], gains: &mut Vec<Gain>) {
        for &Crossing {
            index,
            axis,
            amount,
        } in crossings
        {
            let stride = [1, SIDE][axis];
            let other = if [index % SIDE, index / SIDE][axis] > 0 {
                (key, index - stride)
            } else {
                (beside(key, axis, -1), index + stride * (SIDE - 1))
            };
            let (from, to) = if amount > 0 {
                (other, (key, index))
            } else {
                ((key, index), other)
            };
            let amount = amount.unsigned_abs() as u16;
            let tile = Arc::make_mut(self.tiles.get_mut(&from.0).expect("laid"));
            let cell = &mut tile.cells[from.1];
            cell.amount -= amount;
            gains.push(Gain {
                key: to.0,
                index: to.1,
                amount,
                was: *cell,
            });
            self.changed.insert(from.0);
            add(&mut self.awake, from.0, Part::cell(from.1));
        }
    }
}

fn beside(key: TileKey, axis: usize, step: i32) -> TileKey {
    let mut at = key.at;
    at[axis] += step;
    TileKey { at, ..key }
}
