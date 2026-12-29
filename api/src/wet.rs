//! What rain leaves on all that is open to the sky, for whatever draws it.

use glam::DVec3;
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
