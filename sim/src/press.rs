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

/// The shape of what stands on the ground: `half` its length and width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sole {
    /// Round at both ends: a foot, a paw.
    Round { half: [i64; 2] },
    /// The part of a wheel that is on the ground, a crate.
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

    /// Whether it covers a place, `at` along and across it.
    fn covers(&self, at: [i64; 2]) -> bool {
        let half = self.half();
        match self {
            Self::Square { .. } => at[0].abs() <= half[0] && at[1].abs() <= half[1],
            Self::Round { .. } => {
                let round = half[0].min(half[1]);
                let past = [0, 1].map(|n| (at[n].abs() - (half[n] - round)).max(0));
                past[0] * past[0] + past[1] * past[1] <= round * round
            }
        }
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
}

/// What pressing a cell down to `height` makes of it: it, what leaves it, and how sunk.
fn pressed(field: &Field, near: &Near, height: i32) -> (Cell, u16, i32) {
    let sunk = near.top - height;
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
                    self.table.bears(cell.firm, cell.wet, sunk)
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
        let share: u64 = rim.iter().map(|(_, share)| share).sum();
        let mut left = moved;
        let mut given = vec![0u16; rim.len()];
        if share > 0 {
            for (given, (near, part)) in given.iter_mut().zip(rim) {
                let room = u64::from(u16::MAX - near.cell.amount);
                *given = (moved * part / share).min(room) as u16;
                left -= u64::from(*given);
            }
        }
        // What the division left over, a unit each; then what found no room, where there is some.
        for whole in [false, true] {
            for (given, (near, part)) in given.iter_mut().zip(rim) {
                if left == 0 {
                    break;
                }
                if *part > 0 {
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
        // How many cells from the tread each is: 0 under it.
        let mut beside = vec![u8::MAX; size[0] * size[1]];
        for y in RIM..size[1] - RIM {
            for x in RIM..size[0] - RIM {
                let d = from(x, y).1;
                let at = [d[0] * cos + d[1] * sin, d[1] * cos - d[0] * sin].map(|v| v / TURN);
                if !tread.sole.covers(at) {
                    continue;
                }
                for b in y - RIM..=y + RIM {
                    for a in x - RIM..=x + RIM {
                        let near = &mut beside[b * size[0] + a];
                        *near = (*near).min(a.abs_diff(x).max(b.abs_diff(y)) as u8);
                    }
                }
            }
        }
        let (mut under, mut rim) = (Vec::new(), Vec::new());
        for y in 0..size[1] {
            for x in 0..size[0] {
                let (cell, d) = from(x, y);
                let beside = beside[y * size[0] + x];
                if beside == 0 {
                    under.push(self.near(tread.face, cell, site));
                } else if usize::from(beside) <= RIM {
                    // Up to three times as much where it pushes, and none against it.
                    let far = d[0].abs().max(d[1].abs()).max(1);
                    let ahead = (d[0] * tread.push[0] + d[1] * tread.push[1]) / far;
                    let share =
                        ((RIM as i64 + 1 - i64::from(beside)) * (TURN + 2 * ahead).max(0)) as u64;
                    rim.push((self.near(tread.face, cell, site), share));
                }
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
        }
    }
}
