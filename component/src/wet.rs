//! How wet the rain makes what is hard: rock, roads, roofs. No layer is needed for it, the level's
//! weather is enough, or clouds that rain.
//!
//! Two accounts, in millimetres of water: a film that stays on every surface, and what gathers in
//! hollows once the film runs off, or where snow melts. Both dry as open water does, and what
//! stands freezes from its top down and thaws again. They are of the place around whoever looks, and begin again as the weather has it when that one is elsewhere.

use std::time::Instant;

use engine_backend::scene::level_streaming::sources::streaming_sources;
use glam::DVec3;
use helio_loose_ground_api::wet::CELL;
use pulsar_air::weather::Weather;
use pulsar_scene_model::Transient;
use pulsar_scenedb::phase::SimulateA;
use pulsar_scenedb::{Entity, Subsystem, World};
use pulsar_solids::map::{Grid, Land};

use crate::weathered;

/// mm of water that a hard surface holds before more of it runs off.
const HOLDS: f64 = 0.4;
/// mm that cover it: with this much, two thirds of it look wet.
const COVERS: f64 = 0.12;
/// mm that a hollow holds.
const STANDS: f64 = 8.0;
/// A hollow gets the water of so much ground around it, for each part that it is.
const GATHERS: f64 = 3.0;
/// mm a second that soak away under it: the least that a clay soil takes is 1 mm an hour.
const SOAKS: f64 = 1.0 / 3600.0;
/// J that a kg of water gives away as it freezes.
const FROZEN: f64 = 334_000.0;
/// mm of ice after which two thirds of what stands look frozen.
const ICED: f64 = 0.7;
/// K that an afternoon is warmer than the mean of its day, and seconds that it and the night
/// after it are long.
const NOON: f64 = 5.0;
const HALF: f64 = 6.0 * 3600.0;
/// Seconds of the same rain that ground had which nobody has looked after yet.
const BEFORE: f64 = 3600.0;
/// Metres from where the accounts began that they are still of.
const REACH: f64 = 5000.0;
/// Steps in which it is told: finer than one sees.
const TOLD: f64 = 200.0;
/// Seconds at most from one step to the next.
const LONGEST: f64 = 0.5;
/// Cells along the map of the hollows.
const SIDE: u32 = 4096;

/// How much water there is, mm.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Water {
    film: f64,
    stands: f64,
    /// Of what stands, that is ice.
    ice: f64,
}

/// mm a second that freeze, or thaw where it is less than nothing: as much as the air takes the
/// warmth of (McAdams, 1954).
fn freezes(weather: &Weather) -> f64 {
    let cold = weathered::FREEZES - f64::from(weather.warmth);
    (5.7 + 3.8 * f64::from(weather.wind.length())) * cold / FROZEN
}

/// mm a second of water that lying snow becomes.
fn melts(weather: &Weather) -> f64 {
    let warm = f64::from(weather.warmth) - weathered::FREEZES;
    if weather.lies > 0.0 {
        weathered::MELTS * warm.max(0.0) / weathered::DAY
    } else {
        0.0
    }
}

impl Water {
    /// What `weather` leaves where it was the same for long.
    fn settled(weather: &Weather) -> Self {
        let mut water = Self::default();
        if weather.lies > 0.0 && f64::from(weather.warmth) < weathered::FREEZES {
            // What thawed in the afternoon froze since.
            let noon = Weather {
                warmth: weather.day_warmth + NOON as f32,
                ..*weather
            };
            water.go_on(&noon, HALF);
            water.go_on(weather, HALF);
        }
        water.go_on(weather, BEFORE);
        water
    }

    /// `seconds` of `weather` later.
    fn go_on(&mut self, weather: &Weather, seconds: f64) {
        let rains = (1000.0 * f64::from(weather.rain) + melts(weather)) * seconds;
        // kg/m² are millimetres.
        let dries = weathered::dries(weather) * seconds;
        let film = self.film + rains - dries;
        let runs_off = (film - HOLDS).max(0.0);
        self.film = film.clamp(0.0, HOLDS);
        let freezes = freezes(weather);
        // Frozen ground takes no water.
        let soaks = if freezes > 0.0 { 0.0 } else { SOAKS };
        let stands = self.stands + runs_off * GATHERS - dries - soaks * seconds;
        self.stands = stands.clamp(0.0, STANDS);
        self.ice = (self.ice + freezes * seconds).clamp(0.0, self.stands);
    }

    fn is_dry(&self) -> bool {
        self.film + self.stands <= 0.0
    }
}

/// What is told of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wet {
    /// How much of a hard surface the film covers, 0 to 1.
    pub film: f32,
    /// How full the hollows are, 0 to 1.
    pub stands: f32,
    /// How much of that is frozen over, 0 to 1.
    pub ice: f32,
    /// mm an hour that fall.
    pub rain: f32,
    land: Land,
    grid: Grid,
}

/// Keeps the accounts, in a game and while a level is edited: there they are what the weather
/// that stands still leaves.
#[derive(Default)]
pub struct WetGround {
    water: Water,
    /// Where it is of, and what the weather was there last.
    begun: Option<(DVec3, Weather)>,
    grid: Option<(Land, Grid)>,
    told: Option<Entity>,
    last: Option<Instant>,
}

/// The land under `eye`: the planet it is nearest to the ground of, or the level's.
fn land(world: &World, eye: DVec3) -> Land {
    let mut nearest = (f64::INFINITY, Land::Flat);
    for (_, placed) in pulsar_solids::sources(world) {
        let Some(ball) = placed.source.ball() else {
            continue;
        };
        let frame = placed.source.frame().unwrap_or_default();
        let high = eye.distance(frame.position) - ball.radius;
        if high < nearest.0.min(ball.radius) {
            let land = Land::Ball {
                middle: frame.position,
                turned: frame.rotation,
                radius: ball.radius,
            };
            nearest = (high, land);
        }
    }
    nearest.1
}

impl WetGround {
    pub const NAME: &'static str = "pulsar.loose_ground.wet";

    /// `seconds` later. None while all is dry.
    fn go_on(&mut self, world: &World, eye: DVec3, seconds: f64) -> Option<Wet> {
        let weather = pulsar_air::weather::or_clouds(world, eye);
        let begun = self.begun.filter(|(from, _)| from.distance(eye) < REACH);
        match begun {
            Some(_) if weather.runs > 0.0 => {
                let seconds = seconds * f64::from(weather.runs);
                self.water.go_on(&weather, seconds);
            }
            // It stands still, as in a game that waits.
            Some((_, was)) if (was.rain, was.warmth) == (weather.rain, weather.warmth) => {}
            _ => self.water = Water::settled(&weather),
        }
        self.begun = Some((begun.map_or(eye, |(from, _)| from), weather));
        if self.water.is_dry() {
            return None;
        }
        let land = land(world, eye);
        let was = self.grid.filter(|(was, _)| was.is_same(&land));
        let grid = land.round(eye, CELL, SIDE, was.map(|(_, grid)| grid));
        self.grid = Some((land, grid));
        let step = |value: f64| ((value * TOLD).ceil() / TOLD) as f32;
        Some(Wet {
            film: step(1.0 - (-self.water.film / COVERS).exp()),
            stands: step(self.water.stands / STANDS),
            ice: step(1.0 - (-self.water.ice / ICED).exp()),
            rain: (weather.rain * 3.6e6 * 10.0).round() / 10.0,
            land,
            grid,
        })
    }
}

impl Subsystem for WetGround {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    fn simulate_a(&mut self, world: &mut World, _: &SimulateA) {
        let now = Instant::now();
        let last = self.last.replace(now).unwrap_or(now);
        let seconds = (now - last).as_secs_f64().min(LONGEST);
        let sources = streaming_sources(world);
        let eye = sources
            .first()
            .map(|source| DVec3::from_array(source.position));
        let wet = eye.and_then(|eye| self.go_on(world, eye, seconds));
        // The level is only changed where that did: while it is edited, every change draws it
        // again.
        let told = self.told.filter(|told| world.get::<Wet>(*told).is_some());
        match (told, wet) {
            (None, Some(wet)) => self.told = Some(world.spawn_bundle((wet, Transient))),
            (Some(told), Some(wet)) if world.get::<Wet>(told) != Some(&wet) => {
                world.insert(told, wet);
            }
            (Some(told), None) => {
                world.despawn(told);
                self.told = None;
            }
            _ => {}
        }
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

/// How wet it is, for the pass that draws it ([`helio_loose_ground_api::wet::WET_GROUND`]).
#[cfg(feature = "gpu")]
pub fn publish(
    world: &World,
    _problems: &mut Vec<String>,
) -> Option<std::sync::Arc<dyn std::any::Any + Send + Sync>> {
    let (_, wet) = world.query::<&Wet>().next()?;
    let place = wet.land.map_place(&wet.grid);
    let up = match wet.land {
        Land::Flat => DVec3::Y,
        Land::Ball { middle, .. } => (place.anchor - middle).normalize_or(DVec3::Y),
    };
    Some(std::sync::Arc::new(
        helio_loose_ground_api::wet::WetGround {
            film: wet.film,
            stands: wet.stands,
            ice: wet.ice,
            rain: wet.rain,
            anchor: place.anchor,
            at: place.at,
            cell: wet.grid.first(),
            ways: place.ways,
            up,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: f64 = 3600.0;

    /// A summer's day, dry air or as damp as it is while it rains.
    fn weather(rain_an_hour: f32) -> Weather {
        Weather {
            warmth: 290.0,
            damp: if rain_an_hour > 0.0 { 0.97 } else { 0.6 },
            wind: glam::Vec3::X * 3.0,
            rain: rain_an_hour / 3.6e6,
            runs: 1.0,
            ..Weather::default()
        }
    }

    fn after(mut water: Water, weather: &Weather, hours: f64) -> Water {
        for _ in 0..(hours * HOUR) as u32 {
            water.go_on(weather, 1.0);
        }
        water
    }

    /// A shower wets everything within minutes and fills hollows later. When it is over, the film
    /// is gone first and the hollows after half a day.
    #[test]
    fn a_shower_wets_and_dries() {
        let rain = weather(4.0);
        let soon = after(Water::default(), &rain, 0.1);
        assert!(soon.film > 0.9 * HOLDS, "{soon:?}");
        assert!(soon.stands < 0.1 * STANDS, "{soon:?}");
        let later = after(soon, &rain, 1.0);
        assert!(later.stands > 0.8 * STANDS, "{later:?}");
        let dry = weather(0.0);
        let next = after(later, &dry, 3.0);
        assert!(next.film == 0.0 && next.stands > 0.2 * STANDS, "{next:?}");
        assert!(after(next, &dry, 12.0).is_dry());
    }

    /// With the weather at a thousandfold as with a game's own seconds.
    #[test]
    fn a_long_step_is_as_many_short_ones() {
        let (rain, dry) = (weather(2.0), weather(0.0));
        let slow = after(after(Water::default(), &rain, 2.0), &dry, 1.0);
        let mut fast = Water::default();
        for weather in [&rain, &rain, &dry] {
            for _ in 0..225 {
                fast.go_on(weather, 16.0);
            }
        }
        assert!((slow.film - fast.film).abs() < 0.05, "{slow:?} {fast:?}");
        assert!((slow.stands - fast.stands).abs() < 0.2, "{slow:?} {fast:?}");
    }

    /// Where snow lies, a thaw fills the hollows without rain. They freeze over in an hour of the
    /// night, are ice to their ground later, and thaw again.
    #[test]
    fn puddles_of_melted_snow_freeze_and_thaw() {
        let at = |warmth: f32| Weather {
            warmth: 273.15 + warmth,
            day_warmth: 272.0,
            damp: 0.9,
            lies: 40.0,
            ..weather(0.0)
        };
        let thaw = after(Water::default(), &at(6.0), 8.0);
        assert!(thaw.stands > 0.1 * STANDS && thaw.ice == 0.0, "{thaw:?}");
        let soon = after(thaw, &at(-6.0), 1.0);
        assert!(soon.ice > ICED && soon.ice < soon.stands, "{soon:?}");
        let later = after(soon, &at(-6.0), 8.0);
        assert!(later.ice == later.stands && later.ice > 0.0, "{later:?}");
        // 8 mm take 7.3 hours: 334 kJ/kg at 103 W/m².
        assert_eq!(after(later, &at(6.0), 9.0).ice, 0.0);
        // As who comes by at night finds it.
        let found = Water::settled(&at(-6.0));
        assert!(found.ice > ICED && found.ice == found.stands, "{found:?}");
        let bare = Weather {
            lies: 0.0,
            ..at(-6.0)
        };
        assert!(Water::settled(&bare).is_dry());
    }

    #[test]
    fn ground_that_nobody_looked_after_is_as_after_an_hour() {
        assert!(Water::settled(&weather(0.0)).is_dry());
        let water = Water::settled(&weather(4.0));
        assert_eq!(water.film, HOLDS);
        assert!(water.stands > 0.5 * STANDS);
    }
}
