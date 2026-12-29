//! What lies where nobody trod, from what the weather did to the land.
//!
//! The game lays the ground around its players from it, and the graphics card covers what is
//! further away: `loose_weathered` of `loose_ground_weather.wgsl` is [`Weathered::lies`], and a
//! test holds the two together.

use std::sync::Arc;

use crate::Stuff;

/// What the weather did to the land around a place.
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub struct Weathered {
    /// The mean of a day, K, at height 0.
    pub warmth: f32,
    /// Snow that lies, kg/m², where it is cold enough for it.
    pub snow: f32,
    /// How wet the top of the soil is, 0 to 1.
    pub soaked: f32,
    pub _pad: f32,
}

/// What of a layer lies at a height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Left {
    /// kg/m² at most.
    pub load: f32,
    /// At least so firm, 0 to 1.
    pub firm: f32,
    pub wet: f32,
}

/// More than any layer holds.
const ALL: f32 = 1.0e6;
/// Water freezes, K.
const FREEZES: f32 = 273.15;
/// The mean of a summer's day, K, by the sea of a land where trees grow. One that never gets as
/// warm keeps its snow, and [`Weathered::snow`] is that already.
const SUMMER: f32 = FREEZES + 10.0;

/// How far `x` is from `none` to `all`, 0 to 1.
fn part(none: f32, all: f32, x: f32) -> f32 {
    ((x - none) / (all - none)).clamp(0.0, 1.0)
}

impl Weathered {
    /// What of `stuff` lies `height` metres over 0, where each metre up is `lapse` K colder.
    pub fn lies(&self, stuff: Stuff, lapse: f32, height: f32) -> Left {
        let warmth = self.warmth - lapse * height;
        match stuff {
            Stuff::Snow => {
                // The land's snow is on its cold heights, and none is where all of it melts
                // within days (4 kg/m² for each degree of a day).
                let stays = part(FREEZES + 3.0, FREEZES - 3.0, warmth);
                // So high that no summer's day thaws, what fell in all the years is still there,
                // if any falls. A winter's day tells nothing of that.
                let summer = self.warmth.max(SUMMER) - lapse * height;
                let years = part(FREEZES - 5.0, FREEZES - 12.0, summer);
                Left {
                    load: self.snow * stays + 500.0 * years * part(0.0, 0.1, self.soaked),
                    firm: 0.0,
                    wet: part(FREEZES - 0.5, FREEZES + 3.0, warmth),
                }
            }
            Stuff::Mud => {
                let frozen = part(FREEZES, FREEZES - 3.0, warmth);
                Left {
                    load: ALL,
                    firm: part(0.3, 0.05, self.soaked).max(frozen),
                    wet: part(0.05, 0.7, self.soaked) * (1.0 - frozen),
                }
            }
            // Water runs through it: only a shower makes it wet.
            Stuff::Sand => Left {
                load: ALL,
                firm: 0.0,
                wet: self.soaked * self.soaked,
            },
        }
    }
}

/// Places along a face of [`Lands`], its two edges among them.
pub const LANDS: usize = 49;

/// The weather over all the ground of a layer.
#[derive(Clone, Debug)]
pub struct Climate {
    /// K that each metre up is colder.
    pub lapse: f32,
    /// Metres deep that a kg/m² of it lies.
    pub deep: f32,
    /// The most that lies anywhere, as a sample's `lies`.
    pub most: u32,
    /// Around whoever looks.
    pub near: Weathered,
    /// All round a planet: [`LANDS`] x [`LANDS`] a face, row by row, as far apart in angle.
    /// None until it is known, and on flat ground.
    pub lands: Option<Lands>,
}

pub type Lands = Arc<[Weathered]>;

#[cfg(test)]
mod tests {
    use super::*;

    const LAPSE: f32 = 0.0065;

    fn land(warmth: f32, snow: f32, soaked: f32) -> Weathered {
        Weathered {
            warmth,
            snow,
            soaked,
            _pad: 0.0,
        }
    }

    #[test]
    fn snow_lies_on_cold_heights() {
        let spring = land(FREEZES + 8.0, 20.0, 0.5);
        let load = |height| spring.lies(Stuff::Snow, LAPSE, height).load;
        assert_eq!(load(0.0), 0.0);
        assert!(load(1200.0) > 5.0 && load(1200.0) < 20.0);
        assert!(load(4000.0) > 100.0, "a peak is white all year");
        // A cold day by the sea has the snow of its winter, not that of a glacier.
        let winter = land(FREEZES - 8.0, 30.0, 0.5);
        assert_eq!(winter.lies(Stuff::Snow, LAPSE, 0.0).load, 30.0);
        // None falls where it is dry.
        let desert = land(FREEZES + 8.0, 0.0, 0.0);
        assert_eq!(desert.lies(Stuff::Snow, LAPSE, 6000.0).load, 0.0);
    }

    #[test]
    fn mud_is_firm_when_dry_or_frozen() {
        let mud = |warmth, soaked| land(warmth, 0.0, soaked).lies(Stuff::Mud, LAPSE, 0.0);
        assert_eq!(mud(290.0, 0.0).firm, 1.0);
        assert_eq!(mud(290.0, 0.6).firm, 0.0);
        assert!(mud(290.0, 0.6).wet > 0.8);
        assert_eq!(
            mud(265.0, 0.6),
            Left {
                load: ALL,
                firm: 1.0,
                wet: 0.0
            }
        );
    }
}
