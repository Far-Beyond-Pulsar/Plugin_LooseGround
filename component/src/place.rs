//! Where a cell is.
//!
//! On flat ground a cell is 2.5 x 2.5 cm of the world's ground plane. Round a
//! planet the cells are on the six faces of [`pulsar_solids::round`]: each
//! spans the same angle, which is 2.5 cm in the middle of a face and down to
//! 1.8 cm one way at its edges. A planet has a whole number of tiles along a face, so no
//! tile lies over an edge.

use std::f64::consts::FRAC_PI_2;

use glam::{DVec3, Vec3};
use loose_ground_sim::{PLACE, SIDE, TURN, TileKey};
use pulsar_solids::Placement;
use pulsar_solids::round::OnFace;

/// Metres along a cell.
pub const CELL: f64 = 0.025;

/// The ground that a layer lies on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    /// The level's. Heights are the world's.
    Flat,
    /// A planet's. Heights are from its radius.
    Round {
        at: Placement,
        radius: f64,
        /// The angle one cell spans.
        cell: f64,
    },
}

/// Where something stands, in cells.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub face: u8,
    /// In 1/256 cells ([`PLACE`]).
    pub place: [i64; 2],
    /// Metres over 0 of the ground's heights.
    pub height: f64,
}

/// Which way something lies, and how many cells a metre is there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Way {
    /// [`TURN`] long.
    pub along: [i64; 2],
    pub cells: f64,
}

/// The tile that `cell` of a face is on, and which of its cells it is.
pub fn tile_of(face: u8, cell: [i32; 2]) -> (TileKey, usize) {
    let side = SIDE as i32;
    let on = cell.map(|c| c.rem_euclid(side) as usize);
    let key = TileKey {
        face,
        at: cell.map(|c| c.div_euclid(side)),
    };
    (key, on[1] * SIDE + on[0])
}

impl Place {
    pub fn round(at: Placement, radius: f64) -> Self {
        let side = SIDE as f64;
        // Two tiles more or less, so that a face's middle is between two.
        let tiles = (radius * FRAC_PI_2 / CELL / side / 2.0).round().max(1.0) * 2.0;
        Self::Round {
            at,
            radius,
            cell: FRAC_PI_2 / (tiles * side),
        }
    }

    /// Whether what is kept for `other` is right for this one: a planet that
    /// moved or turned is the same.
    pub fn same_ground(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Flat, Self::Flat) => true,
            (Self::Round { cell: a, .. }, Self::Round { cell: b, .. }) => a == b,
            _ => false,
        }
    }

    /// How many cells are along a quarter of it. 0 on flat ground, which goes on.
    pub fn round_cells(&self) -> u64 {
        match self {
            Self::Flat => 0,
            Self::Round { cell, .. } => (FRAC_PI_2 / cell).round() as u64,
        }
    }

    pub fn spot(&self, world: DVec3) -> Spot {
        let whole = |cells: f64| (cells * PLACE as f64).round() as i64;
        match self {
            Self::Flat => Spot {
                face: 0,
                place: [world.x, world.z].map(|m| whole(m / CELL)),
                height: world.y,
            },
            Self::Round { at, radius, cell } => {
                let local = at.to_local(world);
                let on = OnFace::toward(local);
                Spot {
                    face: on.face,
                    place: on.angles.map(|angle| whole(angle / cell)),
                    height: local.length() - radius,
                }
            }
        }
    }

    /// The way `forward` lies at `world`, level with the ground.
    pub fn way(&self, world: DVec3, forward: Vec3) -> Way {
        let to = |world: DVec3, face: u8| -> Option<[f64; 2]> {
            let spot = self.spot(world);
            (spot.face == face).then(|| spot.place.map(|p| p as f64 / PLACE as f64))
        };
        let face = self.spot(world).face;
        let far = forward.as_dvec3() * 0.5;
        // Backward if forward is over an edge of the planet's faces.
        let ends = [(world, world + far), (world - far, world)];
        let step = ends.into_iter().find_map(|(from, to_)| {
            let (a, b) = (to(from, face)?, to(to_, face)?);
            Some([b[0] - a[0], b[1] - a[1]])
        });
        let step = step.unwrap_or([0.5 / CELL, 0.0]);
        let long = step[0].hypot(step[1]);
        if long < 1e-6 {
            return Way {
                along: [TURN, 0],
                cells: 1.0 / CELL,
            };
        }
        Way {
            along: step.map(|s| (s / long * TURN as f64).round() as i64),
            cells: long / 0.5,
        }
    }

    /// How many cells a square metre is at `world`, where up is `up`.
    pub fn cells_in_square_metre(&self, world: DVec3, up: Vec3) -> f64 {
        let side = up.any_orthonormal_vector();
        let [a, b] = [side, up.cross(side)].map(|side| {
            let way = self.way(world, side);
            way.along.map(|v| v as f64 / TURN as f64 * way.cells)
        });
        (a[0] * b[1] - a[1] * b[0]).abs()
    }

    /// The middle of a cell of `tile`, `over` metres over 0 of the ground's
    /// heights, in the world.
    pub fn world(&self, tile: TileKey, on: [i32; 2], over: f64) -> DVec3 {
        let cell = [0, 1].map(|n| f64::from(tile.at[n]) * SIDE as f64 + f64::from(on[n]) + 0.5);
        self.above(tile.face, cell, over)
    }

    /// The place `cell` cells along a face, `over` metres over 0 of the
    /// ground's heights, in the world.
    pub fn above(&self, face: u8, cell: [f64; 2], over: f64) -> DVec3 {
        match self {
            Self::Flat => DVec3::new(cell[0] * CELL, over, cell[1] * CELL),
            Self::Round {
                at,
                radius,
                cell: angle,
            } => {
                let on = OnFace {
                    face,
                    angles: cell.map(|c| c * angle),
                };
                at.to_world(on.up() * (radius + over))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::DQuat;

    fn planet() -> Place {
        let at = Placement {
            position: DVec3::new(1.0e7, -4.0e6, 3.0e5),
            rotation: DQuat::from_euler(glam::EulerRot::XYZ, 0.3, 1.1, -0.7),
        };
        Place::round(at, 6_371_000.0)
    }

    /// A cell's middle is on that cell, on every face, and its height is kept
    /// to well under what the ground's heights are told in.
    #[test]
    fn a_cell_is_where_it_says() {
        for place in [Place::Flat, planet()] {
            let faces = if place == Place::Flat { 1 } else { 6 };
            for face in 0..faces {
                let tile = TileKey {
                    face,
                    at: [1_234, -98_765],
                };
                for on in [[0, 0], [63, 17], [5, 63]] {
                    let spot = place.spot(place.world(tile, on, 812.5));
                    let cell = [0, 1].map(|n| i64::from(tile.at[n]) * 64 + i64::from(on[n]));
                    assert_eq!(spot.face, face);
                    for n in 0..2 {
                        let off = spot.place[n] - (cell[n] * PLACE + PLACE / 2);
                        assert!(off.abs() <= 1, "{place:?} {spot:?}");
                    }
                    assert!((spot.height - 812.5).abs() < 1e-5, "{spot:?}");
                }
            }
        }
    }

    /// No tile lies over the edge between two faces.
    #[test]
    fn a_face_has_whole_tiles() {
        for radius in [40.0, 1_737_400.0, 6_371_000.0] {
            let Place::Round { cell, .. } = Place::round(Placement::default(), radius) else {
                unreachable!()
            };
            let tiles = FRAC_PI_2 / 2.0 / cell / SIDE as f64;
            assert!((tiles - tiles.round()).abs() < 1e-6, "{tiles}");
            assert!(
                (cell * radius - CELL).abs() < CELL * 0.03,
                "{}",
                cell * radius
            );
        }
    }

    /// A metre is forty cells in the middle of a face, and more toward its edge.
    #[test]
    fn a_way_knows_how_long_a_metre_is() {
        let way = Place::Flat.way(DVec3::new(3.0, 0.0, 1.0), Vec3::Z);
        assert_eq!(way.along, [0, TURN]);
        assert!((way.cells - 40.0).abs() < 0.1);
        let place = Place::round(Placement::default(), 6_371_000.0);
        let middle = place.way(DVec3::X * 6_371_000.0, Vec3::Y);
        assert!((middle.cells - 40.0).abs() < 0.2, "{middle:?}");
        let edge = place.way(
            DVec3::new(1.0, 0.98, 0.0).normalize() * 6_371_000.0,
            Vec3::Z,
        );
        assert!((54.0..57.0).contains(&edge.cells), "{edge:?}");
    }
}
