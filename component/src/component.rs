//! What lies on the ground.

use engine_class_derive::{engine_class, world_component};
use helio_loose_ground_api::Stuff;
use loose_ground_sim::{Cell, MM, Substance};
use pulsar_reflection::Reflectable;
use serde::{Deserialize, Serialize};

pub const LOOSE_GROUND_CLASS_NAME: &str = "LooseGroundComponent";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Reflectable)]
pub enum LooseSubstance {
    #[default]
    Snow,
    Mud,
    Sand,
}

impl LooseSubstance {
    /// What physics materials, tires and sounds call it.
    pub fn surface(self) -> &'static str {
        match self {
            Self::Snow => "snow",
            Self::Mud => "mud",
            Self::Sand => "sand",
        }
    }

    /// What a tire holds in it, as a share of what it does on a dry road: about 0.3 of its load in
    /// snow, 0.5 in mud and down to 0.25 in soaked mud, 0.55 in dry sand and more in damp.
    pub fn grip(self, wet: f32) -> f32 {
        match self {
            Self::Snow => 0.33,
            Self::Mud => 0.55 - 0.28 * wet,
            Self::Sand => 0.6 + 0.15 * wet,
        }
    }

    pub fn stuff(self) -> Stuff {
        match self {
            Self::Snow => Stuff::Snow,
            Self::Mud => Stuff::Mud,
            Self::Sand => Stuff::Sand,
        }
    }

    pub fn numbers(self) -> Substance {
        match self {
            Self::Snow => Substance::SNOW,
            Self::Mud => Substance::MUD,
            Self::Sand => Substance::SAND,
        }
    }
}

/// How it is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Reflectable)]
pub enum LooseLook {
    /// One surface.
    #[default]
    Smooth,
    /// Small cubes, four to the side of a terrain block.
    Cubes,
}

/// Snow, mud or sand that lies on the ground and keeps the marks of what goes
/// over it.
///
/// On a planet's own object it lies all the way round that planet. On any
/// other it lies on the ground of the level. It lies on the highest thing at
/// each place, on roofs too, and not under them. Where the ground is too steep
/// for it, there is less or none.
#[engine_class(category = "Environment", clone, debug, serialize, deserialize)]
#[category("Ground", category_color = "#B08A5A")]
#[category("Bounds", category_color = "#3AA0FF")]
#[serde(default)]
pub struct LooseGroundComponent {
    #[property]
    pub enabled: bool,
    #[property(category = "Ground")]
    pub substance: LooseSubstance,
    /// How deep it lies where nobody trod, in metres. For snow under a weather,
    /// the most that lies.
    #[property(min = 0.0, max = 1.0, step = 0.01, category = "Ground")]
    pub depth: f32,
    /// How firm it is there: 0 is fresh and loose, 1 as firm as it gets.
    #[property(min = 0.0, max = 1.0, step = 0.01, category = "Ground")]
    pub firmness: f32,
    /// How wet it is: 0 is dry, 1 is soaked. Damp ground stands steeper, and
    /// soaked ground carries less.
    #[property(min = 0.0, max = 1.0, step = 0.01, category = "Ground")]
    pub wetness: f32,
    /// The weather does its part, in a level that has any: snow lies where it
    /// fell and melts when it is warm, mud dries and freezes, rain wets, and
    /// wind and snowfall fill marks. Off: it stays as it is here.
    #[property(category = "Ground")]
    pub follows_weather: bool,
    /// One surface, or small cubes for a world of blocks.
    #[property(category = "Ground")]
    pub look: LooseLook,
    /// It lies only within the box of `size` around its object. Off: it lies
    /// everywhere.
    #[property(category = "Bounds")]
    pub bounded: bool,
    /// The whole width, height and length of the box, in metres.
    #[property(category = "Bounds")]
    pub size: [f32; 3],
}

impl Default for LooseGroundComponent {
    fn default() -> Self {
        Self {
            enabled: true,
            substance: LooseSubstance::Snow,
            depth: 0.2,
            firmness: 0.0,
            wetness: 0.0,
            follows_weather: true,
            look: LooseLook::Smooth,
            bounded: false,
            size: [50.0, 20.0, 50.0],
        }
    }
}

#[world_component]
impl LooseGroundComponent {}

/// A share of 1 as the ground keeps it.
fn share(part: f32) -> u8 {
    (part.clamp(0.0, 1.0) * 255.0).round() as u8
}

impl LooseGroundComponent {
    /// What lies on a cell of level ground.
    pub fn cover(&self) -> Cell {
        let firm = share(self.firmness);
        let depth = (self.depth.clamp(0.0, 1.0) * 1000.0) as i32 * MM;
        Cell {
            amount: self.substance.numbers().amount_for(depth, firm),
            firm,
            wet: share(self.wetness),
        }
    }
}
