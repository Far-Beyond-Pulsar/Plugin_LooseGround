//! What rain leaves on all that is open to the sky, for whatever draws it.

use glam::{DVec3, Vec3};
#[cfg(feature = "frame")]
use helio_core::PayloadContract;

/// How wet the level is around whoever looks. None while all is dry.
#[cfg(feature = "frame")]
pub const WET_GROUND: PayloadContract<WetGround> = PayloadContract::new("loose_ground_wet");

/// Metres that a cell of the map of the hollows is wide.
pub const CELL: f64 = 0.25;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WetGround {
    /// How much of a hard surface a film of water covers, 0 to 1.
    pub film: f32,
    /// How full the hollows are, 0 to 1.
    pub stands: f32,
    /// How much of what stands is frozen over, 0 to 1.
    pub ice: f32,
    /// Rain that falls now, mm an hour.
    pub rain: f32,
    /// The colour of the drops that fell last, linear. It stains what it wets
    /// as far as it is not grey: water, which is white, stains nothing.
    pub colour: Vec3,
    /// A place in the world, and where the map of the hollows has it: in cells
    /// ([`CELL`]) from the middle of the one whose number is `cell`.
    pub anchor: DVec3,
    pub at: [f64; 2],
    pub cell: [i64; 2],
    /// How many cells further one is for each metre of the world.
    pub ways: [DVec3; 2],
    /// Which way is up there.
    pub up: DVec3,
}

/// Full hollows are under water where the ground, 0 to 1, is lower than this.
const FULL: f32 = 0.44;

/// What is on a hard surface at one point of it, as it is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stands {
    /// How much of it is under water, 0 to 1: between them only at an edge.
    pub pool: f32,
    /// How much of that is frozen over, 0 to 1.
    pub ice: f32,
}

/// A place among the cells: which one, and where in it, 0 to 1.
#[derive(Clone, Copy, Debug)]
struct Spot {
    cell: [i32; 2],
    part: [f32; 2],
}

impl WetGround {
    fn spot(&self, place: DVec3) -> Spot {
        let mut spot = Spot {
            cell: [0; 2],
            part: [0.0; 2],
        };
        for n in 0..2 {
            let on = self.at[n] + self.ways[n].dot(place - self.anchor) + 0.5;
            let whole = on.floor();
            // The cells' numbers may wrap: far out there are others.
            spot.cell[n] = (self.cell[n] + whole as i64) as i32;
            spot.part[n] = (on - whole) as f32;
        }
        spot
    }

    /// What stands at `place`, on ground whose normal has `level` of it upwards.
    ///
    /// The other half of `wet_pool` (`wet_ground.wgsl`) and `ice_at`
    /// (`wet_ground_apply.wgsl`), for who is no pixel: a foot, a wheel. The
    /// tests of the pass hold both to each other.
    pub fn stands(&self, place: DVec3, level: f32) -> Stands {
        if self.stands <= 0.0 {
            return Stands::default();
        }
        let spot = self.spot(place);
        let waves =
            0.35 * noise(&spot, 6, 101) + 0.45 * noise(&spot, 4, 113) + 0.2 * noise(&spot, 2, 127);
        let high = 0.5 + 0.5 * waves + 9.0 * (1.0 - level);
        let edge = 0.02;
        let under = FULL * self.stands.sqrt() - high;
        let pool = smoothstep(-edge, edge, under) * (20.0 * self.stands).min(1.0);
        let ice = if pool > 0.0 && self.ice > 0.0 {
            // It does not freeze everywhere at once.
            let first = 0.5 + 0.5 * (0.6 * noise(&spot, 4, 151) + 0.4 * noise(&spot, 1, 157));
            smoothstep(first - 0.2, first + 0.2, 1.4 * self.ice - 0.2)
        } else {
            0.0
        };
        Stands { pool, ice }
    }
}

fn smoothstep(from: f32, to: f32, value: f32) -> f32 {
    let part = ((value - from) / (to - from)).clamp(0.0, 1.0);
    part * part * (3.0 - 2.0 * part)
}

/// `helio_pcg`.
fn pcg(value: u32) -> u32 {
    let state = value.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    let word = ((state >> ((state >> 28) + 4)) ^ state).wrapping_mul(277_803_737);
    (word >> 22) ^ word
}

/// `loose_grain`.
fn grain([x, y]: [i32; 2], seed: u32) -> f32 {
    let row = pcg((y as u32).wrapping_add(seed));
    (pcg((x as u32).wrapping_add(row)) & 0xffff) as f32 / 65535.0
}

/// `loose_noise`, without how it rises.
fn noise(spot: &Spot, size: u32, seed: u32) -> f32 {
    let whole = spot.cell.map(|cell| cell >> size);
    let u = [0, 1].map(|n| {
        let part = (spot.cell[n] - (whole[n] << size)) as f32 + spot.part[n];
        smoothstep(0.0, (1u32 << size) as f32, part)
    });
    let at = |x: i32, y: i32| {
        let corner = [whole[0].wrapping_add(x), whole[1].wrapping_add(y)];
        grain(corner, seed)
    };
    let row = |y: i32| at(0, y) + (at(1, y) - at(0, y)) * u[0];
    2.0 * (row(0) + (row(1) - row(0)) * u[1]) - 1.0
}
