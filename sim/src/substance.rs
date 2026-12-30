//! What loose ground is made of.

use crate::cell::{CELL, Cell};

/// How a stuff behaves. Shares and slopes are in 1/256.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Substance {
    /// How much taller it lies loose than pressed as firm as it gets (256: no taller).
    pub swell: u32,
    /// The weight it holds loose, and as firm as it gets, in pascals.
    pub holds: [u32; 2],
    /// How much of that it loses when soaked.
    pub softens: u32,
    /// What it holds more for each centimetre that something is sunk in it: it has to go
    /// somewhere.
    pub deepens: u32,
    /// How much of what gives way goes to the side. The rest gets firmer.
    pub yields: u32,
    /// The steepest it stands loose and dry, and firm or damp: height over width.
    pub stands: [u32; 2],
}

impl Substance {
    pub const SNOW: Self = Self {
        swell: 6 * 256,
        holds: [1_500, 400_000],
        softens: 128,
        deepens: 4,
        yields: 24,
        stands: [380, 2_560],
    };
    pub const MUD: Self = Self {
        swell: 282,
        holds: [60_000, 400_000],
        softens: 230,
        deepens: 24,
        yields: 236,
        stands: [180, 1_024],
    };
    pub const SAND: Self = Self {
        swell: 294,
        holds: [20_000, 260_000],
        softens: 0,
        deepens: 40,
        yields: 200,
        stands: [166, 420],
    };

    /// How tall a unit of it lies, in 1/256, when `firm`.
    pub(crate) fn swell_at(&self, firm: u8) -> u32 {
        256 + (self.swell.max(256) - 256) * (255 - u32::from(firm)) / 255
    }

    /// How deep `cell` lies, in 1/64 mm.
    pub fn depth(&self, cell: Cell) -> i32 {
        (u32::from(cell.amount) * self.swell_at(cell.firm) / 256) as i32
    }

    /// How far something that presses with `pascals` sinks into `cell`, in 1/64 mm: what
    /// [`Field::press`](crate::Field::press) does, where it lies the same all around.
    pub fn sinks(&self, cell: Cell, pascals: u64) -> i32 {
        let deep = self.depth(cell);
        let holds = |sunk: i32| {
            let gives = i64::from(sunk) * i64::from(256 - self.yields.min(256)) / 256;
            let firm = self.firm_for(cell.amount, cell.firm, deep - gives as i32);
            self.bears(self.holds_at(firm), cell.wet, sunk) >= pascals
        };
        let (mut low, mut high) = (0, deep);
        while low < high {
            let middle = low + (high - low) / 2;
            if holds(middle) {
                high = middle
            } else {
                low = middle + 1
            }
        }
        low
    }

    /// The weight it holds, in pascals, with something `sunk` into it, where it holds `dry` dry and
    /// with nothing in it.
    fn bears(&self, dry: u64, wet: u8, sunk: i32) -> u64 {
        let soft = u64::from(self.softens.min(255)) * u64::from(wet) / 255;
        let soaked = (dry * (256 - soft)) >> 8;
        (soaked * (256 + u64::from(self.deepens) * sunk.max(0) as u64 / 640)) >> 8
    }

    /// The least firm that `amount` of it can lie `depth` deep or less, and no less than `firm`.
    pub(crate) fn firm_for(&self, amount: u16, firm: u8, depth: i32) -> u8 {
        let range = self.swell.max(256) - 256;
        if range == 0 || amount == 0 {
            return firm;
        }
        // The tallest a unit may lie; at 256 it is as firm as it gets.
        let tall =
            (i64::from(depth) * 256 / i64::from(amount)).clamp(256, i64::from(self.swell)) as u32;
        let needed = 255 - ((tall - 256) * 255 / range).min(255);
        firm.max(needed as u8)
    }

    /// The weight it holds dry, in pascals, with nothing sunk into it.
    fn holds_at(&self, firm: u8) -> u64 {
        let [loose, packed] = self.holds.map(u64::from);
        // By how dense it is between loose and packed, to the fourth power: snow at a third of
        // its depth holds a person, at half of it a child.
        let dense = |swell: u32| (256 << 16) / u64::from(swell);
        let least = dense(self.swell.max(256));
        let range = ((1 << 16) - least).max(1);
        let part = ((dense(self.swell_at(firm)) - least) << 16) / range;
        let square = (part * part) >> 16;
        loose + ((packed.saturating_sub(loose) * ((square * square) >> 16)) >> 16)
    }

    /// How much higher a cell of it may be than the one beside it, in 1/64 mm. Firm stuff
    /// stands steeper, and so does damp stuff until it is soaked.
    pub(crate) fn stands_at(&self, firm: u8, wet: u8) -> i32 {
        let damp = if wet < 128 {
            u32::from(wet) * 2
        } else {
            (255 - u32::from(wet)) * 2
        };
        let holds = damp.max(u32::from(firm)).min(255);
        let [loose, held] = self.stands;
        let slope = loose + held.saturating_sub(loose) * holds / 255;
        (slope * CELL as u32 / 256) as i32
    }
}

/// A substance with what hangs only on how firm it is worked out once.
#[derive(Clone, Debug)]
pub(crate) struct Table {
    pub of: Substance,
    swell: [u32; 256],
    holds: [u64; 256],
}

impl Table {
    pub fn new(of: Substance) -> Self {
        Self {
            of,
            swell: std::array::from_fn(|firm| of.swell_at(firm as u8)),
            holds: std::array::from_fn(|firm| of.holds_at(firm as u8)),
        }
    }

    pub fn swell(&self, firm: u8) -> u32 {
        self.swell[usize::from(firm)]
    }

    /// [`Substance::depth`].
    pub fn depth(&self, cell: Cell) -> i32 {
        ((u32::from(cell.amount) * self.swell(cell.firm)) >> 8) as i32
    }

    /// The weight it holds, in pascals, with something `sunk` (1/64 mm) into it.
    pub fn bears(&self, firm: u8, wet: u8, sunk: i32) -> u64 {
        self.of.bears(self.holds[usize::from(firm)], wet, sunk)
    }
}
