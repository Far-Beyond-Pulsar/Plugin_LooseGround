//! Feet and wheels.

use std::sync::Arc;

use crate::cell::{Cell, IN_SQUARE_METRE, SIDE, TileKey};
use crate::field::{Field, Part, Site, add, split};

/// Places and lengths along the ground are in 1/256 of a cell.
pub const PLACE: i64 = 256;
/// A direction is this long.
pub const TURN: i64 = 1 << 14;
/// Cells around a tread that take what it pushes out.
const RIM: usize = 2;
/// Cells along the longest tread: 1.6 m.
const LONGEST: i64 = SIDE as i64;
/// Rows of cells along it, a part of one at each end.
const ROWS: usize = SIDE + 2;

/// The shape of what stands on the ground: `half` its length and width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sole {
    /// Round at both ends: a foot, a paw.
    Round { half: [i64; 2] },
    /// The part of a wheel that is on the ground, a crate that slides. What it presses out goes to
    /// its sides and none ahead or behind, where its own track is, but for what it pushes.
    Square { half: [i64; 2] },
}

/// Something that stands on the ground in this step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tread {
    pub face: u8,
    /// Its middle.
    pub place: [i64; 2],
    /// Which way its length goes ([`TURN`] long).
    pub along: [i64; 2],
    pub sole: Sole,
    /// The weight on it, in newtons.
    pub load: u64,
    /// Which way it pushes the ground, and how hard ([`TURN`]: all it moves goes there):
    /// back from under a wheel that spins, forward from a foot that brakes.
    pub push: [i64; 2],
}

/// How something stands once the ground gave way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sunk {
    /// How high its sole is (1/64 mm).
    pub height: i32,
    /// How far that is under the top of what it stands in, at most.
    pub deep: i32,
    /// Whether it went through to the solid ground.
    pub through: bool,
    /// How much it moved to its sides.
    pub moved: u64,
}

impl Sole {
    fn half(&self) -> [i64; 2] {
        let (Self::Round { half } | Self::Square { half }) = *self;
        half.map(|h| h.clamp(PLACE / 2, LONGEST * PLACE / 2))
    }

    /// How far inside its edge a place is, `at` along and across it: less than 0 outside.
    fn within(&self, at: [i64; 2]) -> i64 {
        let half = self.half();
        let round = match self {
            Self::Square { .. } => 0,
            Self::Round { .. } => half[0].min(half[1]),
        };
        let past = [0, 1].map(|n| at[n].abs() - (half[n] - round));
        if past[0] <= 0 && past[1] <= 0 {
            return round - past[0].max(past[1]);
        }
        let past = past.map(|past| past.max(0));
        round - (past[0] * past[0] + past[1] * past[1]).isqrt()
    }

    /// Whether a place is before or behind it, where the track of a wheel is.
    fn in_track(&self, at: [i64; 2]) -> bool {
        matches!(self, Self::Square { .. }) && at[0].abs() > self.half()[0]
    }
}

/// A cell under or beside a tread.
struct Near {
    key: TileKey,
    index: usize,
    ground: i32,
    cell: Cell,
    /// How high its top is.
    top: i32,
    /// How much of it is under the tread, of 256.
    covered: i64,
    /// Which cell along the tread it is, or is beside.
    row: usize,
}

/// What pressing a cell down to `height` makes of it: it, what leaves it, and how sunk.
fn pressed(field: &Field, near: &Near, height: i32) -> (Cell, u16, i32) {
    let sunk = (i64::from(near.top - height) * near.covered / 256) as i32;
    let height = near.top - sunk;
    if sunk <= 0 || near.cell.amount == 0 {
        return (near.cell, 0, 0);
    }
    let (table, of) = (&field.table, &field.table.of);
    let Cell { amount, firm, wet } = near.cell;
    let room = height - near.ground;
    // Its share gets firmer, and what then still stands over the sole goes to the side.
    let gives = i64::from(sunk) * i64::from(256 - of.yields.min(256)) / 256;
    let firm = of.firm_for(amount, firm, near.top - near.ground - gives as i32);
    let stays =
        (i64::from(room.max(0)) * 256 / i64::from(table.swell(firm))).min(i64::from(amount)) as u16;
    let cell = Cell {
        amount: stays,
        firm,
        wet,
    };
    (cell, amount - stays, sunk)
}

impl Field {
    /// Presses `tread` into the ground until it holds it.
    pub fn press(&mut self, tread: &Tread, site: &dyn Site) -> Sunk {
        let (under, rim) = self.around(tread, site);
        let Some(solid) = under.iter().map(|near| near.ground).max() else {
            return Sunk::default();
        };
        let top = under.iter().map(|near| near.top).max().unwrap_or(solid);
        // The highest it stands with the ground holding it.
        let holds = |height: i32| {
            let borne = under.iter().map(|near| {
                let (cell, _, sunk) = pressed(self, near, height);
                if sunk > 0 {
                    self.table.bears(cell.firm, cell.wet, sunk) * near.covered as u64 / 256
                } else {
                    0
                }
            });
            borne.sum::<u64>() >= tread.load * IN_SQUARE_METRE
        };
        let (mut low, mut high) = (solid, top);
        while low < high {
            let middle = low + (high - low + 1) / 2;
            if holds(middle) {
                low = middle
            } else {
                high = middle - 1
            }
        }
        let height = low;
        let mut sunk = Sunk {
            height,
            deep: (top - height).max(0),
            through: height == solid,
            moved: 0,
        };
        if sunk.deep == 0 {
            return sunk;
        }
        let mut out = Vec::with_capacity(under.len());
        for near in &under {
            let (cell, leaves, _) = pressed(self, near, height);
            self.set(near, cell);
            sunk.moved += u64::from(leaves);
            out.push(leaves);
        }
        self.spread(tread, &under, &out, &rim, sunk.moved);
        sunk
    }

    fn set(&mut self, near: &Near, cell: Cell) {
        if cell == near.cell {
            return;
        }
        let tile = Arc::make_mut(self.tiles.get_mut(&near.key).expect("laid"));
        tile.cells[near.index] = cell;
        self.changed.insert(near.key);
        add(&mut self.awake, near.key, Part::cell(near.index));
    }

    /// Gives what left the cells `under` a tread to its `rim`, more to where it pushes.
    fn spread(
        &mut self,
        tread: &Tread,
        under: &[Near],
        out: &[u16],
        rim: &[(Near, u64)],
        moved: u64,
    ) {
        if moved == 0 {
            return;
        }
        // What the moved stuff is like: loose, and as wet as it was.
        let wets = under.iter().zip(out);
        let wet = (wets
            .map(|(near, &n)| u64::from(near.cell.wet) * u64::from(n))
            .sum::<u64>()
            / moved) as u8;
        // It goes to the side it is next to: a wheel that rolled half its length gives only from
        // there, and what it gives as a whole would be a string of beads.
        let mut gives = vec![0u64; ROWS + 2];
        for (near, &out) in under.iter().zip(out) {
            // Shared with the rows before and after, for a tread aslant to the cells.
            for (row, part) in [(0, 1), (1, 2), (2, 1)] {
                gives[near.row + row] += part * u64::from(out);
            }
        }
        let share_of = |near: &Near, part: u64| part * gives[near.row + 1];
        let share: u64 = rim.iter().map(|(near, part)| share_of(near, *part)).sum();
        let mut left = moved;
        let mut given = vec![0u16; rim.len()];
        if share > 0 {
            for (given, (near, part)) in given.iter_mut().zip(rim) {
                let room = u64::from(u16::MAX - near.cell.amount);
                let part =
                    u128::from(moved) * u128::from(share_of(near, *part)) / u128::from(share);
                *given = (part as u64).min(room) as u16;
                left -= u64::from(*given);
            }
        }
        // What the division left over, a unit each; then what found no room, where there is some.
        for whole in [false, true] {
            for (given, (near, part)) in given.iter_mut().zip(rim) {
                if left == 0 {
                    break;
                }
                if share_of(near, *part) > 0 {
                    let room = u64::from(u16::MAX - near.cell.amount - *given);
                    let more = left.min(room).min(if whole { u64::MAX } else { 1 });
                    *given += more as u16;
                    left -= more;
                }
            }
        }
        for (&given, (near, _)) in given.iter().zip(rim) {
            if given > 0 {
                self.set(near, near.cell.mixed(given, 0, wet));
            }
        }
        // No room beside it at all: it stays under the tread.
        for (near, &leaves) in under.iter().zip(out) {
            if left == 0 {
                break;
            }
            let back = left.min(u64::from(leaves)) as u16;
            let tile = Arc::make_mut(self.tiles.get_mut(&near.key).expect("laid"));
            let cell = &mut tile.cells[near.index];
            *cell = cell.mixed(back, near.cell.firm, near.cell.wet);
            left -= u64::from(back);
        }
        debug_assert_eq!(left, 0, "{tread:?} lost some");
    }

    /// The cells under a tread, and those beside it with how much of what it moves each gets.
    fn around(&mut self, tread: &Tread, site: &dyn Site) -> (Vec<Near>, Vec<(Near, u64)>) {
        let half = tread.sole.half();
        let reach = half[0] + half[1] + PLACE;
        let low = tread
            .place
            .map(|p| (p - reach).div_euclid(PLACE) as i32 - RIM as i32);
        let high = tread
            .place
            .map(|p| (p + reach).div_euclid(PLACE) as i32 + RIM as i32);
        let size = [0, 1].map(|n| (high[n] - low[n] + 1) as usize);
        let from = |x: usize, y: usize| {
            let cell = [low[0] + x as i32, low[1] + y as i32];
            (
                cell,
                [0, 1].map(|n| i64::from(cell[n]) * PLACE + PLACE / 2 - tread.place[n]),
            )
        };
        let [cos, sin] = tread.along;
        let (mut under, mut rim) = (Vec::new(), Vec::new());
        for y in 0..size[1] {
            for x in 0..size[0] {
                let (cell, d) = from(x, y);
                let at = [d[0] * cos + d[1] * sin, d[1] * cos - d[0] * sin].map(|v| v / TURN);
                let within = tread.sole.within(at);
                let in_track = tread.sole.in_track(at);
                // Cells at its sides are under a part of it, and what goes to the rim grows from
                // there to a cell further out and is gone at the next: a side aslant to the cells
                // has no teeth. Along a wheel only whole cells: a part of one, pressed again a
                // step later, would be a ridge.
                let covered = ((within + PLACE / 2) * 256 / PLACE).clamp(0, 256);
                let covered = if in_track { 0 } else { covered };
                let beside = (PLACE - (-within - PLACE * 3 / 2).abs()).max(0);
                if covered == 0 && beside == 0 {
                    continue;
                }
                let row = (at[0].clamp(-half[0], half[0]) + half[0]) / PLACE;
                let near = Near {
                    covered,
                    row: row as usize,
                    ..self.near(tread.face, cell, site)
                };
                if covered > 0 {
                    under.push(near);
                    continue;
                }
                // Up to three times as much where it pushes, and none against it. None into its
                // own track but for that.
                let far = d[0].abs().max(d[1].abs()).max(1);
                let ahead = (d[0] * tread.push[0] + d[1] * tread.push[1]) / far;
                let even = if in_track { 0 } else { TURN };
                rim.push((near, (beside * (even + 2 * ahead).max(0) / 16) as u64));
            }
        }
        (under, rim)
    }

    fn near(&mut self, face: u8, cell: [i32; 2], site: &dyn Site) -> Near {
        let (key, index) = split(face, cell);
        let tile = self.laid(key, site);
        let (ground, cell) = (tile.ground[index], tile.cells[index]);
        Near {
            key,
            index,
            ground,
            cell,
            top: ground + self.table.depth(cell),
            covered: 0,
            row: 0,
        }
    }
}
