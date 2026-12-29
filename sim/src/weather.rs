//! What the weather does to tiles that somebody disturbed.
//!
//! Where nobody trod, what lies there follows from the weather alone: the [`Site`] says it. A
//! tile with marks cannot be laid anew without losing them, so it knows what lay all round when
//! it was last looked after ([`Since`]), and is given what changed since then. It may wait for
//! that as long as nobody looks.

use crate::cell::{Cell, MM, SIDE, TileKey};
use crate::field::{Field, Part, Site, add, lay};

/// A cell this near to what lies all round has no mark: 1 mm, and what no eye tells apart.
const NEAR: [u16; 3] = [MM as u16, 6, 6];
/// All of a mark, in the shares that are left of it.
const WHOLE: i64 = 1 << 16;
/// A mark that is less deep, in 1/64 mm, fades as one of this depth: ground that is packed but
/// lies as high as all round it.
const LEAST: u32 = 10 * MM as u32;

/// How much is left of a mark `deep` below or above what lies all round when `filled` came
/// there: a hollow fills from its bottom, and a ridge is blown down as fast.
fn stays(deep: u32, filled: u32) -> i64 {
    let deep = deep.max(LEAST);
    WHOLE * i64::from(deep.saturating_sub(filled)) / i64::from(deep)
}

/// `own` with only so much left of how it differs from `all`: it gets there in the end.
fn toward(own: i64, all: i64, stays: i64) -> i64 {
    all + (own - all) * stays / WHOLE
}

impl Cell {
    /// What lies here now, where `was` lay on level ground before and `is` does now, and `here`
    /// if nobody trod: as much more of what fell as here is more than on level ground.
    fn turned(self, was: Self, is: Self, here: Self) -> Self {
        let own = |cell: Self| [cell.amount, cell.firm.into(), cell.wet.into()].map(i32::from);
        let more = i64::from(is.amount) - i64::from(was.amount);
        let more = if is.amount == 0 {
            2 * more
        } else {
            more * i64::from(here.amount) / i64::from(is.amount)
        };
        let more = more.clamp(-i64::from(u16::MAX), u16::MAX.into()) as i32;
        let mut cell = self;
        if more < 0 {
            cell.amount = cell.amount.saturating_sub(more.unsigned_abs() as u16);
        }
        let ([_, firm, wet], [_, firm_was, wet_was], [_, firm_is, wet_is]) =
            (own(self), own(was), own(is));
        // As much of what was left to get firmer is left again.
        cell.firm = if firm_was == 255 {
            is.firm
        } else {
            (255 - (255 - firm) * (255 - firm_is) / (255 - firm_was)).clamp(0, 255) as u8
        };
        cell.wet = (wet + wet_is - wet_was).clamp(0, 255) as u8;
        if more > 0 {
            let room = u16::MAX - cell.amount;
            cell = cell.mixed((more as u16).min(room), is.firm, is.wet);
        }
        cell
    }

    fn evened(self, all: Self, left: i64) -> Self {
        let part = |own: i64, all: i64| toward(own, all, left);
        Self {
            amount: part(self.amount.into(), all.amount.into()) as u16,
            firm: part(self.firm.into(), all.firm.into()) as u8,
            wet: part(self.wet.into(), all.wet.into()) as u8,
        }
    }

    fn is_near(self, other: Self) -> bool {
        self.amount.abs_diff(other.amount) <= NEAR[0]
            && u16::from(self.firm.abs_diff(other.firm)) <= NEAR[1]
            && u16::from(self.wet.abs_diff(other.wet)) <= NEAR[2]
    }
}

impl Field {
    /// Whether the weather was other than now when `tile` was last looked after.
    pub fn is_behind(&self, tile: TileKey, site: &dyn Site) -> bool {
        let own = self.tiles.get(&tile);
        own.is_some_and(|own| site.since(tile, own.middle()) != own.since)
    }

    /// Gives `tile` what the weather did since it was last looked after. One in which no mark is
    /// left is let go. False while the site does not know its ground: it stays as it was.
    pub fn weather(&mut self, tile: TileKey, site: &dyn Site) -> bool {
        let Some(own) = self.tiles.get(&tile) else {
            return true;
        };
        let (mut all, known) = lay(tile, site);
        if !known {
            return false;
        }
        let (was, is) = (own.since, all.since);
        // A count that is behind began again.
        let filled = is.filled.checked_sub(was.filled).unwrap_or(is.filled);
        let mut near = true;
        for (cell, own) in all.cells.iter_mut().zip(&own.cells) {
            let turned = own.turned(was.cover, is.cover, *cell);
            let deep = [turned, *cell].map(|cell| self.table.depth(cell));
            let now = turned.evened(*cell, stays(deep[0].abs_diff(deep[1]), filled));
            near &= now.is_near(*cell);
            *cell = now;
        }
        if near {
            self.forget(tile);
            return true;
        }
        self.tiles.insert(tile, all.into());
        self.changed.insert(tile);
        // More of it, or wetter, may stand too steep.
        let whole = Part {
            first: [0; 2],
            last: [SIDE - 1; 2],
        };
        add(&mut self.awake, tile, whole);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_fill_by_what_comes() {
        assert_eq!(stays(8 * LEAST, 0), WHOLE);
        assert_eq!(stays(8 * LEAST, 2 * LEAST), WHOLE * 3 / 4);
        assert_eq!(stays(8 * LEAST, u32::MAX), 0);
        assert_eq!(stays(0, LEAST / 2), WHOLE / 2);
        // Towards it from both sides, and all the way.
        assert_eq!([toward(5, 4, WHOLE - 1), toward(3, 4, WHOLE - 1)], [4, 4]);
    }
}
