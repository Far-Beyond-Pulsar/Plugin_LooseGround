//! What the weather did to a layer: how much snow lies, how wet mud and sand are, and how much
//! blew into marks.
//!
//! `pulsar_air::weather` tells how a wide land is, and what falls on one place now. An account
//! ([`Account`]) at each corner of squares about 1.6 km wide begins with the first and adds up
//! the second, wherever somebody looks or treads. From day to day it goes back to what the land
//! is like, so that a place that nobody looked after for long needs none.
//!
//! What lies at a place follows from the corners around it and from how high it is ([`Skies`]).
//! They change in steps ([`Skies::is_near`]), as all that was laid by them is laid again.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::DVec3;
use helio_loose_ground_api::Stuff;
use helio_loose_ground_api::weather::Weathered as Land;
#[cfg(feature = "gpu")]
use helio_loose_ground_api::weather::{LANDS, Lands};
use loose_ground_sim::{Cell, MM, PLACE, SIDE, Since, Substance, TileKey};
use pulsar_air::weather::Weather;
use pulsar_scenedb::{Entity, World};

use crate::marks::Recipe;
use crate::place::Place;

/// Cells along a square.
const SQUARE: f64 = 65_536.0;
/// How far around a place its corners are kept, in squares: further than any patch that is laid
/// for who stands there.
const AROUND: f64 = 0.6;
/// How often the weather is asked for.
const ASKS: Duration = Duration::from_millis(500);
/// Accounts that are kept, and how long one is that nobody needs.
const MOST: usize = 256;
const FORGETS: Duration = Duration::from_secs(600);
/// Heights that have weather, m: who looks from an aeroplane sees that of the ground.
const HEIGHTS: [f64; 2] = [-12_000.0, 9_000.0];

pub(crate) const DAY: f64 = 86_400.0;
/// kg/m² that the top of a soil takes, as the weather's own does.
const TOP: f64 = 5.0;
/// Seconds in which a place gets to be as its land is.
const LEVELS_OUT: f64 = 2.0 * DAY;
/// kg/m² of snow that melt in a day for each degree over freezing.
pub(crate) const MELTS: f64 = 4.0;
pub(crate) const FREEZES: f64 = 273.15;
/// kg/m³ of what lies as firm as it gets.
const FIRMEST: f64 = 600.0;

type Corner = (u8, [i32; 2]);

/// What one place had of the weather.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Account {
    /// K, the mean of a day at height 0.
    warmth: f64,
    snow: f64,
    soaked: f64,
    /// Metres that fell or blew into marks since it began.
    filled: f64,
}

/// Metres a second that blowing sand or snow fills a mark with, `wind` (m/s) being that at 10 m
/// and `loose` how much a cubic metre of it weighs: what goes over the ground (Lettau and Lettau,
/// 1978, in air as on Earth) and stays in a hollow 30 cm long.
fn blows_in(wind: f64, loose: f64) -> f64 {
    let drags = 0.04 * wind;
    let goes = 4.2 * 1.2 / 9.81 * drags * drags * (drags - 0.25).max(0.0);
    goes / (0.3 * loose)
}

/// kg/m² a second that the air takes from wet ground, by how much more it could hold (Penman,
/// 1948).
pub(crate) fn dries(weather: &Weather) -> f64 {
    let [warmth, damp, wind] = [weather.warmth, weather.damp, weather.wind.length()].map(f64::from);
    let holds = 6.11 * (17.27 * (warmth - FREEZES) / (warmth - 35.85).max(1.0)).exp();
    0.26 * (1.0 + 0.54 * wind) * holds * (1.0 - damp).max(0.0) / DAY
}

impl Account {
    fn new(weather: &Weather, lapse: f64, height: f64) -> Self {
        Self {
            warmth: f64::from(weather.day_warmth) + lapse * height,
            snow: weather.lies.into(),
            soaked: weather.soaked.into(),
            filled: 0.0,
        }
    }

    /// `seconds` of `weather` later, `height` metres up.
    fn go_on(&mut self, stuff: Stuff, weather: &Weather, lapse: f64, height: f64, seconds: f64) {
        let land = Self::new(weather, lapse, height);
        let [warmth, wind] = [weather.warmth, weather.wind.length()].map(f64::from);
        // kg/m² a second.
        let [rain, snow] = [weather.rain, weather.snow].map(|metres| 1000.0 * f64::from(metres));
        let warm = (warmth - FREEZES).max(0.0);
        let melts = (MELTS * warm / DAY * seconds).min(self.snow + snow * seconds);
        self.snow += snow * seconds - melts;
        let dries = dries(weather);
        let gets = (rain * seconds + melts) / TOP;
        self.soaked = (self.soaked + gets).min(1.0) * (-dries * seconds / TOP).exp();
        let back = 1.0 - (-seconds / LEVELS_OUT).exp();
        self.snow += (land.snow - self.snow) * back;
        self.soaked += (land.soaked - self.soaked) * back;
        self.warmth = land.warmth;
        self.filled += seconds
            * match stuff {
                // Half of what falls gets into a mark more than beside it. Wet snow does not fly.
                Stuff::Snow if warmth < FREEZES => snow / 100.0 * 0.5 + blows_in(wind, 200.0),
                Stuff::Snow => snow / 100.0 * 0.5,
                Stuff::Sand => blows_in(wind, 1600.0) * (1.0 - 10.0 * self.soaked).max(0.0),
                // Drops wash its edges down.
                Stuff::Mud => rain / 1000.0 * 0.2,
            };
    }
}

/// What the weather did to a layer by one time. It never changes.
#[derive(Clone, Debug)]
pub(crate) struct Skies {
    stuff: Stuff,
    of: Substance,
    /// The most that lies.
    cover: Cell,
    pub lapse: f32,
    corners: BTreeMap<Corner, (Land, u32)>,
    /// Counts up when what lies is no longer what was laid by the ones before.
    pub turn: u64,
}

impl Skies {
    /// The land around a cell. As the corners that there are say it.
    pub fn land(&self, face: u8, cell: [f64; 2]) -> Land {
        let on = cell.map(|c| c / SQUARE);
        let first = on.map(f64::floor);
        let part = [0, 1].map(|n| (on[n] - first[n]) as f32);
        let mut all = Land::default();
        let mut sum = 0.0;
        for n in 0..4 {
            let turn = [n & 1, n >> 1];
            let at = [0, 1].map(|n| first[n] as i32 + turn[n]);
            let Some((land, _)) = self.corners.get(&(face, at)) else {
                continue;
            };
            let share = |n: usize| if turn[n] == 1 { part[n] } else { 1.0 - part[n] };
            // Never nothing: at a corner itself it is the only one.
            let share = (share(0) * share(1)).max(1.0e-6);
            all.warmth += land.warmth * share;
            all.snow += land.snow * share;
            all.soaked += land.soaked * share;
            sum += share;
        }
        if sum == 0.0 {
            return self.corners.values().next().map_or(all, |(land, _)| *land);
        }
        for value in [&mut all.warmth, &mut all.snow, &mut all.soaked] {
            *value /= sum;
        }
        all
    }

    /// What lies on level ground `height` metres over 0 where the land is so.
    pub fn cover(&self, land: &Land, height: f32) -> Cell {
        let left = land.lies(self.stuff, self.lapse, height);
        let share = |part: f32| (part * 255.0 + 0.5) as u8;
        let amount = left.load * (1000.0 * MM as f32 / FIRMEST as f32);
        Cell {
            amount: self.cover.amount.min(amount as u16),
            firm: self.cover.firm.max(share(left.firm)),
            wet: share(left.wet),
        }
    }

    /// [`loose_ground_sim::Site::since`].
    pub fn since(&self, tile: TileKey, height: i32) -> Since {
        let cell = tile.at.map(|n| (f64::from(n) + 0.5) * SIDE as f64);
        let height = height as f32 / (1000 * MM) as f32;
        let near = cell.map(|c| (c / SQUARE).round() as i32);
        Since {
            cover: self.cover(&self.land(tile.face, cell), height),
            filled: (self.corners.get(&(tile.face, near))).map_or(0, |(_, filled)| *filled),
        }
    }

    /// Metres deep that a kg/m² of it lies.
    #[cfg(feature = "gpu")]
    pub fn deep(&self) -> f32 {
        let all = self.cover;
        let load = f32::from(all.amount) / (1000 * MM) as f32 * FIRMEST as f32;
        self.of.depth(all) as f32 / (1000 * MM) as f32 / load.max(1.0e-6)
    }

    /// Whether what was laid by `self` is as good as by `other`, at the heights in `at`: within
    /// 2 mm, or a twentieth of what lies.
    fn is_near(&self, other: &Self, at: &BTreeMap<Corner, Kept>) -> bool {
        let same = (self.stuff, self.of, self.cover) == (other.stuff, other.of, other.cover);
        same && self.corners.iter().all(|(corner, (land, _))| {
            let (Some(kept), Some((new, _))) = (at.get(corner), other.corners.get(corner)) else {
                // Nothing that is still wanted was laid by it.
                return true;
            };
            // It is not all as high there.
            [-300.0, 0.0, 300.0].iter().all(|up| {
                let height = kept.height as f32 + up;
                let (was, is) = (self.cover(land, height), other.cover(new, height));
                let [deep, new] = [was, is].map(|cell| self.of.depth(cell));
                (deep - new).abs() <= (2 * MM).max(deep / 20)
                    && (deep == 0) == (new == 0)
                    && was.firm.abs_diff(is.firm) <= 10
                    && was.wet.abs_diff(is.wet) <= 10
            })
        })
    }

    /// Whether it has all of `other`'s corners, and marks there have as good as nothing more in
    /// them.
    fn is_filled_as(&self, other: &Self) -> bool {
        other.corners.iter().all(|(corner, (_, new))| {
            let was = self.corners.get(corner);
            was.is_some_and(|(_, was)| new.abs_diff(*was) < MM as u32)
        })
    }
}

/// An account, and where it is asked for.
struct Kept {
    of: Account,
    /// As high as who looked at it last.
    height: f64,
    wanted: Instant,
}

/// The weather of a layer, on its component's instance.
#[derive(Default)]
pub(crate) struct Weathering {
    accounts: BTreeMap<Corner, Kept>,
    asked: Option<Instant>,
    /// Seconds of the game since then.
    owed: f64,
    skies: Option<Arc<Skies>>,
}

/// The corners around who is at `place`, and how high that is.
fn corners(place: &Place, at: DVec3) -> impl Iterator<Item = (Corner, f64)> {
    let spot = place.spot(at);
    let height = spot.height.clamp(HEIGHTS[0], HEIGHTS[1]);
    let on = spot.place.map(|p| p as f64 / PLACE as f64 / SQUARE);
    let [xs, ys] = on.map(|n| (n - AROUND).floor() as i32..=(n + AROUND).ceil() as i32);
    ys.flat_map(move |y| xs.clone().map(move |x| ((spot.face, [x, y]), height)))
}

impl Weathering {
    fn step(&mut self, world: &World, recipe: &Recipe, place: &Place, at: &[DVec3], seconds: f64) {
        let stuff = recipe.kind.stuff();
        self.owed += seconds;
        let now = Instant::now();
        let mut new = false;
        for (corner, height) in at.iter().flat_map(|at| corners(place, *at)) {
            match self.accounts.get_mut(&corner) {
                Some(kept) => (kept.height, kept.wanted) = (height, now),
                None => {
                    new = true;
                    let of = Account::new(&Weather::default(), 0.0, 0.0);
                    let wanted = now;
                    self.accounts.insert(corner, Kept { of, height, wanted });
                }
            }
        }
        let due =
            self.asked.is_none_or(|asked| now - asked >= ASKS) || self.owed >= ASKS.as_secs_f64();
        if self.accounts.is_empty() || !(due || new) {
            return;
        }
        profiling::profile_scope!("LooseGround::Weather");
        self.asked = Some(now);
        self.accounts.retain(|_, kept| now - kept.wanted < FORGETS);
        while self.accounts.len() > MOST {
            let oldest = self.accounts.iter().min_by_key(|(_, kept)| kept.wanted);
            let Some(oldest) = oldest.map(|(corner, _)| *corner) else {
                break;
            };
            self.accounts.remove(&oldest);
        }
        let mut places: Vec<DVec3> = (self.accounts.iter())
            .map(|((face, at), kept)| {
                place.above(*face, at.map(|n| f64::from(n) * SQUARE), kept.height)
            })
            .collect();
        // One of them again, a kilometre further up.
        if let Some((((face, at), kept), _)) = self.accounts.iter().zip(&places).next() {
            let cell = at.map(|n| f64::from(n) * SQUARE);
            places.push(place.above(*face, cell, kept.height + 1000.0));
        }
        let mut answers = Vec::new();
        pulsar_air::weather::at_all(world, &places, &mut answers);
        let up = answers.pop().flatten();
        let lapse = match (answers.first().copied().flatten(), up) {
            (Some(here), Some(up)) => f64::from(here.day_warmth - up.day_warmth) / 1000.0,
            _ => {
                // No weather: the component's word is all there is.
                self.accounts.clear();
                self.skies = None;
                self.owed = 0.0;
                return;
            }
        };
        let owed = std::mem::take(&mut self.owed);
        let before = self.skies.take();
        for ((corner, kept), weather) in self.accounts.iter_mut().zip(answers) {
            let Some(weather) = weather else { continue };
            let begun = before
                .as_ref()
                .is_some_and(|b| b.corners.contains_key(corner));
            // One that is new begins as its land is, and so does all outside a game.
            if !begun || weather.runs <= 0.0 {
                let filled = if begun { kept.of.filled } else { 0.0 };
                kept.of = Account {
                    filled,
                    ..Account::new(&weather, lapse, kept.height)
                };
            } else {
                let seconds = owed * f64::from(weather.runs);
                kept.of.go_on(stuff, &weather, lapse, kept.height, seconds);
            }
        }
        let told = |of: &Account| {
            let land = Land {
                warmth: of.warmth as f32,
                snow: of.snow as f32,
                soaked: of.soaked as f32,
                _pad: 0.0,
            };
            (land, (of.filled * 1000.0 * f64::from(MM)) as u32)
        };
        let corners = self.accounts.iter();
        let mut next = Skies {
            stuff,
            of: recipe.substance,
            cover: recipe.cover,
            lapse: lapse as f32,
            corners: corners
                .map(|(corner, kept)| (*corner, told(&kept.of)))
                .collect(),
            turn: before.as_ref().map_or(0, |before| before.turn),
        };
        self.skies = Some(match before {
            Some(before) if before.is_near(&next, &self.accounts) => {
                if before.is_filled_as(&next) {
                    before
                } else {
                    // Told as it was, or small steps would go unseen until they are large.
                    for (corner, (land, _)) in &mut next.corners {
                        if let Some((was, _)) = before.corners.get(corner) {
                            *land = *was;
                        }
                    }
                    Arc::new(next)
                }
            }
            _ => {
                next.turn += 1;
                Arc::new(next)
            }
        });
    }
}

/// The land all round a planet, read a little each frame.
#[cfg(feature = "gpu")]
#[derive(Default)]
pub(crate) struct Far {
    lands: Option<Lands>,
    /// What is read so far of the next one, and when that is due.
    next: Vec<Land>,
    due: Option<Instant>,
}

#[cfg(feature = "gpu")]
impl Far {
    /// The first time it is read in a dozen frames, then in some seconds. A land that far away
    /// does not change faster.
    pub fn go_on(&mut self, world: &World, place: &Place) {
        let Place::Round { cell, .. } = place else {
            self.lands = None;
            return;
        };
        if self.due.is_some_and(|due| due > Instant::now()) {
            return;
        }
        let rows = if self.lands.is_none() { 24 } else { 1 };
        let all = 6 * LANDS * LANDS;
        let first = self.next.len();
        let last = (first + rows * LANDS).min(all);
        let apart = std::f64::consts::FRAC_PI_2 / cell / (LANDS - 1) as f64;
        let middle = (LANDS / 2) as f64;
        let places = (first..last).map(|index| {
            let on = [index % LANDS, index / LANDS % LANDS].map(|n| (n as f64 - middle) * apart);
            place.above((index / (LANDS * LANDS)) as u8, on, 0.0)
        });
        let places: Vec<DVec3> = places.collect();
        let mut answers = Vec::new();
        pulsar_air::weather::at_all(world, &places, &mut answers);
        self.next.extend(answers.iter().map(|weather| {
            weather.map_or(Land::default(), |weather| Land {
                warmth: weather.day_warmth,
                snow: weather.lies,
                soaked: weather.soaked,
                _pad: 0.0,
            })
        }));
        if last == all {
            self.lands = Some(std::mem::take(&mut self.next).into());
            self.due = Some(Instant::now() + Duration::from_secs(5));
        }
    }

    pub fn lands(&self) -> Option<Lands> {
        self.lands.clone()
    }
}

/// The weather of the layer that is `instance`, where somebody was `at` these places in a frame
/// of `seconds` (0 outside a game). None where there is none, or it does not follow it.
pub(crate) fn skies(
    world: &mut World,
    instance: Entity,
    recipe: &Recipe,
    place: &Place,
    at: &[DVec3],
    seconds: f32,
) -> Option<Arc<Skies>> {
    if !recipe.weathers {
        world.remove::<Weathering>(instance);
        return None;
    }
    let mut weathering = world.remove::<Weathering>(instance).unwrap_or_default();
    weathering.step(world, recipe, place, at, seconds.into());
    let skies = weathering.skies.clone();
    world.insert(instance, weathering);
    skies
}
