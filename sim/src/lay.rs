//! How it lies where nobody touched it.

use crate::cell::{CELL, Cell};
use crate::substance::Substance;

/// The widest margin of ground that is looked at for what slides: 80 cm.
const WIDEST: usize = 32;
/// What falls fills the hollows: its top follows the ground as it is on
/// average around, from this many cells away (40 cm) and nearer ([`evened`]).
const FILLS: i32 = 16;

impl Substance {
    /// How much of it lies `depth` deep (1/64 mm) when `firm`.
    pub fn amount_for(&self, depth: i32, firm: u8) -> u16 {
        let amount = i64::from(depth.max(0)) * 256 / i64::from(self.swell_at(firm));
        amount.min(i64::from(u16::MAX)) as u16
    }

    /// How many cells of ground around a tile [`Self::lie`] needs where `cover` lies: an edge
    /// that far away may still take something from it. Each stands for `wide` x `wide` cells.
    pub fn margin(&self, cover: Cell, wide: i32) -> usize {
        let deep = most(self.depth(cover));
        ((deep / self.steepest(cover, wide)) as usize + 1).min(WIDEST) + fills(wide)
    }

    /// How much higher `cover` may lie than what is `wide` cells away.
    fn steepest(&self, cover: Cell, wide: i32) -> i32 {
        let slope = self.stands_at(cover.firm, cover.wet).min(CELL * 64);
        slope.max(1).saturating_mul(wide)
    }

    /// Lays `cover` on a tile: more of it in hollows, less on bumps, and less of it toward an edge and on ground too steep for it, so
    /// that it rests as it lies. `ground` is the solid ground of the tile and of `margin` cells
    /// around it, row by row, and `lies` where on it anything may lie. From afar one cell may
    /// stand for `wide` x `wide` of them ([`Self::margin`]). As many as `cells` has: a square.
    pub fn lie(
        &self,
        cover: Cell,
        wide: i32,
        ground: &[i32],
        lies: &[bool],
        margin: usize,
        cells: &mut [Cell],
    ) {
        let side = cells.len().isqrt();
        let slope = self.steepest(cover, wide);
        let fills = FILLS / wide;
        let wide = side + 2 * margin;
        assert_eq!(ground.len(), wide * wide, "the tile and its margin");
        assert_eq!(lies.len(), ground.len(), "as many as there are cells");
        let deep = self.depth(cover);
        let level = evened(ground, wide, fills as usize, deep);
        let mut top: Vec<i32> = ground
            .iter()
            .zip(lies)
            .zip(level)
            .map(|((ground, lies), level)| {
                let most = if *lies { most(deep) } else { 0 };
                (level + deep).clamp(*ground, ground + most)
            })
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
        let amount = self.amount_for(most(deep), cover.firm);
        for (index, cell) in cells.iter_mut().enumerate() {
            let at = (index / side + margin) * wide + index % side + margin;
            *cell = Cell {
                amount: self
                    .amount_for(top[at] - ground[at], cover.firm)
                    .min(amount),
                ..cover
            };
        }
    }
}

/// The most that lies in a hollow where `deep` lies on level ground.
fn most(deep: i32) -> i32 {
    deep + deep / 2
}

/// How far away, in cells that each stand for `wide`, [`evened`] looks in all.
fn fills(wide: i32) -> usize {
    (2 * FILLS / wide).saturating_sub(1).max(0) as usize
}

/// A square of heights, `side` wide, each as high as those around it are on
/// average: of three by three, `first` cells apart, then half as far, down to one. What
/// is more than `deep` higher or lower counts for less, and from twice that on
/// for nothing: what lies on a roof does not see the ground under it.
fn evened(heights: &[i32], side: usize, mut first: usize, deep: i32) -> Vec<i32> {
    let mut now = heights.to_vec();
    let mut next = now.clone();
    let deep = i64::from(deep);
    while first > 0 {
        for (index, next) in next.iter_mut().enumerate() {
            let (x, y) = (index % side, index / side);
            let own = i64::from(now[index]);
            // Itself, and those before and after it where there are any. It counts double each
            // way, by which all the steps together are one even hill of weights.
            let near = |at: usize| {
                [
                    (at.checked_sub(first), 1),
                    (Some(at), 2),
                    (Some(at + first), 1),
                ]
            };
            let mut more = 0;
            for (y, down) in near(y) {
                let Some(y) = y.filter(|y| *y < side) else {
                    continue;
                };
                for (x, across) in near(x) {
                    let Some(x) = x.filter(|x| *x < side) else {
                        continue;
                    };
                    let off = i64::from(now[y * side + x]) - own;
                    more +=
                        down * across * off.signum() * off.abs().min(2 * deep - off.abs()).max(0);
                }
            }
            *next = (own + more.div_euclid(16)) as i32;
        }
        std::mem::swap(&mut now, &mut next);
        first /= 2;
    }
    now
}
