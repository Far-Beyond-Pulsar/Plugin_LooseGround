//! How it lies where nobody touched it.

use crate::cell::{CELL, Cell, SIDE};
use crate::substance::Substance;

/// The widest margin of ground that is looked at: 80 cm.
const WIDEST: usize = 32;

impl Substance {
    /// How much of it lies `depth` deep (1/64 mm) when `firm`.
    pub fn amount_for(&self, depth: i32, firm: u8) -> u16 {
        let amount = i64::from(depth.max(0)) * 256 / i64::from(self.swell_at(firm));
        amount.min(i64::from(u16::MAX)) as u16
    }

    /// How many cells of ground around a tile [`Self::lie`] needs where `cover` lies: an edge
    /// that far away may still take something from it.
    pub fn margin(&self, cover: Cell) -> usize {
        let slope = self.stands_at(cover.firm, cover.wet).max(1);
        ((self.depth(cover) / slope) as usize + 1).min(WIDEST)
    }

    /// Lays `cover` on a tile, and less of it toward an edge and on ground too steep for it, so
    /// that it rests as it lies. `ground` is the solid ground of the tile and of `margin` cells
    /// around it, row by row, and `lies` where on it anything may lie.
    pub fn lie(
        &self,
        cover: Cell,
        ground: &[i32],
        lies: &[bool],
        margin: usize,
        cells: &mut [Cell],
    ) {
        let wide = SIDE + 2 * margin;
        assert_eq!(ground.len(), wide * wide, "the tile and its margin");
        assert_eq!(lies.len(), ground.len(), "as many as there are cells");
        let slope = self.stands_at(cover.firm, cover.wet).min(CELL * 64);
        let deep = self.depth(cover);
        let mut top: Vec<i32> = ground
            .iter()
            .zip(lies)
            .map(|(ground, lies)| ground + if *lies { deep } else { 0 })
            .collect();
        // No top is more than `slope` over the one beside it, but for bare ground: the highest
        // such tops there are. Swept both ways until nothing changes; a few times is enough.
        let mut lower = |index: usize, sides: [Option<usize>; 2]| {
            let next = sides.into_iter().flatten().map(|side| top[side]).min();
            let Some(next) = next else { return false };
            let most = ground[index].max(next.saturating_add(slope));
            let less = most < top[index];
            if less {
                top[index] = most;
            }
            less
        };
        for _ in 0..2 * WIDEST {
            let mut any = false;
            for index in 0..wide * wide {
                let (x, y) = (index % wide, index / wide);
                any |= lower(
                    index,
                    [(x > 0).then(|| index - 1), (y > 0).then(|| index - wide)],
                );
            }
            for index in (0..wide * wide).rev() {
                let (x, y) = (index % wide, index / wide);
                let after = [
                    (x + 1 < wide).then_some(index + 1),
                    (y + 1 < wide).then_some(index + wide),
                ];
                any |= lower(index, after);
            }
            if !any {
                break;
            }
        }
        for (index, cell) in cells.iter_mut().enumerate() {
            let at = (index / SIDE + margin) * wide + index % SIDE + margin;
            *cell = Cell {
                amount: self
                    .amount_for(top[at] - ground[at], cover.firm)
                    .min(cover.amount),
                ..cover
            };
        }
    }
}
