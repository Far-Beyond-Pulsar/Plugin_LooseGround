//! What a scene's loose ground looks like, for whatever draws it.
//!
//! The scene publishes its layers under [`LOOSE_LAYERS`]. A layer is all over a
//! planet or a level, so only what lies around whoever looks is told: patches
//! of [`QUADS`] x [`QUADS`] samples, in levels whose samples are twice as far
//! apart each ([`Patch`]), as in a geometry clipmap. A renderer says where it
//! looks from ([`Around::look`]) and takes what there is ([`Around::patches`]);
//! the layer lays what is missing beside the frame.

pub mod weather;
pub mod wet;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::DVec3;
#[cfg(feature = "frame")]
use helio_core::PayloadContract;
use parking_lot::Mutex;

/// The scene's layers of loose ground.
#[cfg(feature = "frame")]
pub const LOOSE_LAYERS: PayloadContract<Vec<Arc<Layer>>> =
    PayloadContract::new("loose_ground_layers");

/// Squares along a patch, between its samples.
pub const QUADS: usize = 64;
/// Samples along a patch: one more before its squares and one after, for how
/// the ground leans at its sides.
pub const SAMPLES: usize = QUADS + 3;
/// Levels there may be.
pub const LEVELS: u8 = 8;
/// Heights and depths are in 1/64 mm.
pub const UNIT: f64 = 1.0 / 64_000.0;
/// How long a look counts.
const LOOKS_FOR: Duration = Duration::from_secs(1);

/// One layer.
pub struct Layer {
    /// The same as long as it is the same layer.
    pub id: u64,
    pub look: Look,
    pub ground: Ground,
    /// What lies where nobody trod and nothing is steep: as a [`Sample`]'s
    /// `lies`. Under a [`weather`](Self::weather) that is so around who looks.
    pub cover: u32,
    /// The weather that says what lies further away.
    pub weather: Option<weather::Climate>,
    pub around: Arc<Around>,
    /// The authored space it is in.
    pub space: u32,
}

/// What it is made of, and how it is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    pub stuff: Stuff,
    /// Small cubes instead of one surface.
    pub cubes: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Stuff {
    Snow = 0,
    Mud = 1,
    Sand = 2,
}

/// The ground it lies on: where a cell is, for the shaders
/// (`loose_ground_place.wgsl`).
// A level has a few, each once, in its `Layer`.
#[expect(clippy::large_enum_variant)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ground {
    /// The world's: cells of `cell` metres along x and z, heights along y.
    Flat { cell: f64 },
    /// A planet's: cells of `cell` radians on six faces, heights over
    /// `radius`.
    Round {
        middle: DVec3,
        /// Each face's way out in the world, and the ways its cells grow.
        faces: [[DVec3; 3]; 6],
        radius: f64,
        cell: f64,
    },
}

/// Which patch: sample 1, the first of its squares' corners, is the middle of
/// cell `at * QUADS` of its level, whose cells are `1 << level` of the
/// ground's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PatchKey {
    /// Finest first.
    pub level: u8,
    /// 0 on flat ground.
    pub face: u8,
    pub at: [i32; 2],
}

/// What lies at one place.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub struct Sample {
    /// How high its top is ([`UNIT`]).
    pub top: i32,
    /// How deep it is ([`UNIT`], the low 16 bits), how firm and how wet (8
    /// bits each).
    pub lies: u32,
}

impl Sample {
    pub fn lies(depth: i32, firm: u8, wet: u8) -> u32 {
        depth.clamp(0, 0xffff) as u32 | u32::from(firm) << 16 | u32::from(wet) << 24
    }
}

/// [`SAMPLES`] x [`SAMPLES`] of them, row by row.
pub type Patch = Box<[Sample]>;

/// The patches there are. They never change: another one takes the place of
/// one that is no longer right.
pub type Patches = BTreeMap<PatchKey, Arc<Patch>>;

/// Where somebody looks from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Eye {
    /// In the world.
    pub at: DVec3,
    /// Levels it wants, and how many patches each way from where it is.
    pub levels: u8,
    pub reach: u8,
}

/// What is known of a layer around those who look at it.
#[derive(Default)]
pub struct Around {
    eyes: Mutex<Vec<(u64, Eye, Instant)>>,
    patches: Mutex<Arc<Patches>>,
}

impl Around {
    /// `who` (any number of its own) looks from `eye`. Said again every frame.
    pub fn look(&self, who: u64, eye: Eye) {
        let mut eyes = self.eyes.lock();
        eyes.retain(|(other, _, at)| *other != who && at.elapsed() < LOOKS_FOR);
        eyes.push((who, eye, Instant::now()));
    }

    /// Everybody who looked at it lately.
    pub fn eyes(&self) -> Vec<Eye> {
        let eyes = self.eyes.lock();
        let lately = eyes.iter().filter(|(_, _, at)| at.elapsed() < LOOKS_FOR);
        lately.map(|(_, eye, _)| *eye).collect()
    }

    /// What there is now.
    pub fn patches(&self) -> Arc<Patches> {
        self.patches.lock().clone()
    }

    /// From now on there is this.
    pub fn show(&self, patches: Patches) {
        *self.patches.lock() = Arc::new(patches);
    }
}

/// The patches wanted around cell `cell` of `face`, the finest and nearest
/// first: a square of `2 * reach` patches a level, which moves by two, so that
/// a coarser patch is wholly under four finer ones or under none.
pub fn wanted(face: u8, cell: [i64; 2], eye: &Eye) -> Vec<PatchKey> {
    let reach = i64::from(eye.reach.max(2)) & !1;
    let mut keys = Vec::new();
    for level in 0..eye.levels.min(LEVELS) {
        let side = (QUADS as i64) << level;
        let first = keys.len();
        let middle = cell.map(|c| (c + side).div_euclid(2 * side) * 2);
        for y in -reach..reach {
            for x in -reach..reach {
                let at = [middle[0] + x, middle[1] + y].map(|n| n as i32);
                keys.push(PatchKey { level, face, at });
            }
        }
        keys[first..].sort_by_key(|key| {
            let off = [0, 1].map(|n| i64::from(key.at[n]) * side + side / 2 - cell[n]);
            off[0] * off[0] + off[1] * off[1]
        });
    }
    keys
}

impl PatchKey {
    /// The coarser patch this is a quarter of, and which: 0 to 3.
    pub fn parent(self) -> (Self, usize) {
        let quarter = (self.at[0] & 1) + 2 * (self.at[1] & 1);
        let parent = Self {
            level: self.level + 1,
            face: self.face,
            at: self.at.map(|n| n >> 1),
        };
        (parent, quarter as usize)
    }

    /// The four finer ones over it, in the order [`Self::parent`] says.
    pub fn quarters(self) -> Option<[Self; 4]> {
        let level = self.level.checked_sub(1)?;
        Some([0, 1, 2, 3].map(|q| Self {
            level,
            face: self.face,
            at: [self.at[0] * 2 + (q & 1), self.at[1] * 2 + (q >> 1)],
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_coarser_patch_is_under_four_finer_ones_or_none() {
        for cell in [[0, 0], [1_000, -77], [-123_456_789, 400_000_000]] {
            let eye = Eye {
                at: DVec3::ZERO,
                levels: 6,
                reach: 4,
            };
            let keys = wanted(2, cell, &eye);
            assert_eq!(keys.len(), 6 * 64);
            for key in keys.iter().filter(|key| key.level > 0) {
                let quarters = key.quarters().unwrap();
                let there = quarters.iter().filter(|q| keys.contains(q)).count();
                assert!(there == 0 || there == 4, "{key:?}");
                for (n, quarter) in quarters.into_iter().enumerate() {
                    assert_eq!(quarter.parent(), (*key, n));
                }
            }
            // Where one stands there is the finest, some way to all sides.
            for off in [[0, 0], [190, 0], [0, -190], [-190, 190]] {
                let at = [0, 1].map(|n| (cell[n] + off[n]).div_euclid(QUADS as i64) as i32);
                assert!(
                    keys.contains(&PatchKey {
                        level: 0,
                        face: 2,
                        at
                    }),
                    "{off:?}"
                );
            }
        }
    }

    #[test]
    fn who_looks_is_known_once() {
        let around = Around::default();
        let mut eye = Eye {
            at: DVec3::X,
            levels: 4,
            reach: 4,
        };
        around.look(1, eye);
        eye.at = DVec3::Y;
        around.look(1, eye);
        around.look(2, eye);
        assert_eq!(around.eyes(), [eye, eye]);
    }
}
