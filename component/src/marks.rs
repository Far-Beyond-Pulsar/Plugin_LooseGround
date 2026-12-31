//! What feet and wheels did to the ground.
//!
//! A layer's marks are a component ([`Marks`]) on its component's entity.
//! Each frame [`update`] hands what trod on it since the last time to a job
//! that runs beside the game, and takes what the job before it made. A layer
//! that lies still and that nobody treads on has no job, and costs one look at
//! the list of treads.
//!
//! Readers get tiles that never change under them ([`Marks::tile`]), and what
//! changed since they last asked ([`Marks::changes`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Instant;

use glam::{DQuat, DVec3, EulerRot, Vec3};
use loose_ground_sim::{Cell, Field, MM, PLACE, SIDE, Sole, Tile, TileKey};
use parking_lot::RwLock;
use pulsar_scene_model::hierarchy_transform::world_transform_of;
use pulsar_scene_model::{TransformValue, attachments};
use pulsar_scenedb::{Entity, World};
use pulsar_solids::{ChangeLog, Everything, PlacedSource, Placement, Region, SolidSource};
use pulsar_treads::soft::{Foot, IsOpen, Soft, SoftGround};
use pulsar_treads::{Kind, Tread};
use pulsar_world_registry::systems::SystemContext;

use crate::beside::{Beside, Came, TRY_AGAIN};
use crate::component::{LooseGroundComponent, LooseSubstance};
use crate::kept::{self, Kept, Stamp};
use crate::place::{CELL, Place, tile_of};
use crate::settings;
use crate::site::{Bounds, Ground};
use crate::weathered::{self, Skies, Weathering};

/// How often a second what stands too steep slides a little further.
const SLIDES: f32 = 240.0;
/// The most of those in one run, and the most tiles whose ground it reads
/// again.
const SLIDES_AT_ONCE: u32 = 16;
const READ_AT_ONCE: usize = 32;
/// Tiles along a square that somebody is in, 16 m, and how many squares around it the weather
/// gets to marks.
const LOOKS: i32 = 10;
const NEAR: u32 = 6;
/// Treads that wait for a run. More than that at once lose the oldest.
const WAITING: usize = 8192;
/// How far from the ground under it, in metres, something still stands on it.
/// Farther, it is under a roof or on something that is not ground.
const ON_IT: f64 = 0.5;
/// A wheel presses again each time it rolled this part of what is on the ground.
const ROLLS: f32 = 0.5;
/// Metres a second at which all that a wheel moves goes where it slides.
const THROWS: f32 = 4.0;

/// Which tile changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Changed {
    /// It is new, other than before or gone.
    Tile(TileKey),
    /// Any of them may have.
    All,
}

impl Everything for Changed {
    const EVERYTHING: Self = Self::All;
}

/// What a layer is made of and lies on. Another one starts without marks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Recipe {
    pub kind: LooseSubstance,
    pub substance: loose_ground_sim::Substance,
    pub cover: Cell,
    pub weathers: bool,
    pub bounds: Option<Bounds>,
}

impl Recipe {
    pub fn of(world: &World, object: Entity, layer: &LooseGroundComponent) -> Self {
        let bounds = layer.bounded.then(|| {
            let pose = world_transform_of(world, object).unwrap_or_default();
            Bounds {
                at: placement(&pose),
                half: Vec3::from(layer.size).as_dvec3() * 0.5,
            }
        });
        Self {
            kind: layer.substance,
            substance: layer.substance.numbers(),
            cover: layer.cover(),
            weathers: layer.follows_weather,
            bounds,
        }
    }

    /// The ground it lies on, for a run beside the game.
    pub fn ground(
        &self,
        place: Place,
        own: Option<u64>,
        sources: &[(&'static str, PlacedSource)],
        skies: Option<Arc<Skies>>,
    ) -> Ground {
        let (mine, others): (Vec<_>, Vec<_>) = sources
            .iter()
            .map(|(_, placed)| (placed.id, placed.source.clone()))
            .partition(|(id, _)| own == Some(*id));
        let only = |sources: Vec<(u64, Arc<dyn SolidSource>)>| sources.into_iter().map(|s| s.1);
        Ground {
            place,
            own: only(mine).next(),
            others: only(others).collect(),
            of: self.substance,
            cover: self.cover,
            skies,
            bounds: self.bounds,
        }
    }
}

pub(crate) type Tiles = BTreeMap<TileKey, Arc<Tile>>;

/// The marks in a layer of loose ground.
#[derive(Default)]
pub struct Marks {
    recipe: Option<Recipe>,
    place: Option<Place>,
    /// Every tile that has a mark. Who walks on them reads them on a thread of its own
    /// ([`Trodden`]).
    tiles: Arc<RwLock<Tiles>>,
    changes: ChangeLog<Changed>,
    /// What a saved game has of it, until it is known where it lies.
    kept: Vec<Kept>,
    /// Where the reading of the world's treads is.
    seen: u64,
    waiting: Vec<Tread>,
    /// Runs that are due, in slides.
    owed: f32,
    read: Changes,
    dug: Vec<Region>,
    /// What the weather did by the last run, and where somebody was then.
    skies: Option<Arc<Skies>>,
    looked: BTreeSet<TileKey>,
    /// Where somebody was since the last run, or where that one had more to do.
    due: BTreeSet<TileKey>,
    /// Somebody may see marks that the weather did not get to yet.
    behind: bool,
    work: Option<Work>,
    /// The run that is going on.
    run: Option<Beside<Done>>,
    /// The last run panicked: the next waits until then.
    waits: Option<Instant>,
}

/// The ground itself, which a run takes along.
struct Work {
    field: Field,
    /// In which run each tile last changed.
    changed: BTreeMap<TileKey, u64>,
    run: u64,
    /// Tiles whose ground may have changed.
    stale: BTreeSet<TileKey>,
}

/// What is around a layer in a frame.
struct Here<'a> {
    place: Place,
    /// The planet it lies on, by the id of its source.
    own: Option<u64>,
    sources: &'a [(&'static str, PlacedSource)],
    skies: Option<Arc<Skies>>,
    /// Where somebody looks or treads.
    looks: &'a [DVec3],
}

struct Done {
    work: Work,
    /// The tiles that are other than before, or gone.
    tiles: Vec<(TileKey, Option<Arc<Tile>>)>,
    /// Where the weather has more to do.
    behind: Vec<TileKey>,
}

/// The loose ground at a place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lies {
    /// How deep, in metres.
    pub depth: f32,
    /// 0 is fresh, 1 as firm as it gets.
    pub firmness: f32,
    /// 0 is dry, 1 soaked.
    pub wetness: f32,
}

/// The marks as who walks on them reads them.
pub struct Trodden {
    place: Place,
    recipe: Recipe,
    tiles: Arc<RwLock<Tiles>>,
}

impl Trodden {
    /// The cell at `world`, and how high `world` is over that, in metres,
    /// where there is a tile.
    fn cell(&self, world: DVec3) -> Option<(Cell, f64)> {
        let spot = self.place.spot(world);
        let cell = spot.place.map(|p| p.div_euclid(PLACE) as i32);
        let (key, index) = tile_of(spot.face, cell);
        let tiles = self.tiles.read();
        let tile = tiles.get(&key)?;
        let ground = f64::from(tile.ground[index]) / f64::from(METRE);
        Some((tile.cells[index], spot.height - ground))
    }
}

impl SoftGround for Trodden {
    fn at(&self, foot: &Foot, _: IsOpen<'_>) -> Option<Soft> {
        let Foot { place, pascals, .. } = *foot;
        if self.recipe.bounds.is_some_and(|bounds| !bounds.has(place)) {
            return Some(Soft::default());
        }
        let (cell, over) = self.cell(place)?;
        let of = &self.recipe.substance;
        let depth = of.depth(cell) as f32 / METRE;
        if over < -ON_IT || over > f64::from(depth) + ON_IT {
            return Some(Soft::default());
        }
        let wet = f32::from(cell.wet) / 255.0;
        let covers = depth > GRIPS * 0.5;
        let surface = if covers {
            self.recipe.kind.surface()
        } else {
            ""
        };
        Some(Soft {
            depth,
            sinks: of.sinks(cell, pascals.max(0.0) as u64) as f32 / METRE,
            wet,
            surface,
            // The last of it lets the ground through.
            grip: 1.0 + (self.recipe.kind.grip(wet) - 1.0) * (depth / GRIPS).min(1.0),
        })
    }
}

/// Less than this over the ground, in metres, and a tire holds on that too.
const GRIPS: f32 = 0.02;

/// The scene's loose ground, for whoever walks on it.
pub fn soft(world: &World, grounds: &mut Vec<Arc<dyn SoftGround>>) {
    let trodden = world
        .query::<&Marks>()
        .filter_map(|(_, marks)| marks.trodden());
    grounds.extend(trodden.map(|trodden| Arc::new(trodden) as Arc<dyn SoftGround>));
}

/// A metre in the sizes of the ground.
const METRE: f32 = (1000 * MM) as f32;

impl Marks {
    /// The ground these are in, once somebody trod on it.
    pub fn place(&self) -> Option<&Place> {
        self.place.as_ref()
    }

    /// How many tiles have a mark.
    pub fn count(&self) -> usize {
        self.tiles.read().len()
    }

    pub fn tile(&self, key: TileKey) -> Option<Arc<Tile>> {
        self.tiles.read().get(&key).cloned()
    }

    pub(crate) fn all(&self) -> Tiles {
        self.tiles.read().clone()
    }

    /// What it is that these are marks in. `None` before that is known, and
    /// while those of a saved game wait for it.
    pub(crate) fn stamp(&self) -> Option<Stamp> {
        let waits = !self.kept.is_empty() && self.count() == 0;
        (!waits).then_some(())?;
        Some(stamp(&self.recipe?, &self.place?))
    }

    /// Has the marks of a saved game, if they are of what is there now.
    fn remember(&mut self, recipe: &Recipe, place: &Place) {
        let now = stamp(recipe, place);
        let (own, others): (Vec<_>, _) =
            (self.kept.drain(..)).partition(|kept| kept.is_right_for(&now));
        self.kept = others;
        if own.is_empty() {
            return;
        }
        let mut field = Field::new(recipe.substance);
        let mut tiles = self.tiles.write();
        for (key, tile) in own.iter().flat_map(Kept::tiles) {
            field.put(key, tile.clone());
            tiles.insert(key, tile.clone());
        }
        // Whoever reads them starts over anyway.
        field.take_changed();
        self.work = Some(Work::new(field));
    }

    /// The marks for whoever walks on them.
    pub fn trodden(&self) -> Option<Trodden> {
        Some(Trodden {
            place: self.place?,
            recipe: self.recipe?,
            tiles: self.tiles.clone(),
        })
    }

    /// Adds what changed since `cursor`, and gives the one to ask with next.
    /// The first is 0.
    pub fn changes(&self, cursor: u64, out: &mut Vec<Changed>) -> u64 {
        self.changes.since(cursor, out)
    }

    /// What lies at `world`, where there are marks; elsewhere it is what the
    /// component says.
    pub fn at(&self, world: DVec3) -> Option<Lies> {
        let (cell, _) = self.trodden()?.cell(world)?;
        let depth = self.recipe?.substance.depth(cell);
        Some(Lies {
            depth: depth as f32 / METRE,
            firmness: f32::from(cell.firm) / 255.0,
            wetness: f32::from(cell.wet) / 255.0,
        })
    }

    /// Whether everything lies still and nothing is being worked out.
    pub fn rests(&self) -> bool {
        self.waiting.is_empty()
            && self.dug.is_empty()
            && !self.behind
            && self.run.is_none()
            && self.waits.is_none()
            && self.work.as_ref().is_none_or(Work::rests)
    }

    /// Takes what the last run made.
    fn take(&mut self) {
        let done = match self.run.as_ref().map(Beside::take) {
            None | Some(Came::NotYet) => return,
            Some(Came::Lost) => return self.recover(),
            Some(Came::With(done)) => done,
        };
        self.run = None;
        self.work = Some(done.work);
        let mut tiles = self.tiles.write();
        self.behind |= !done.behind.is_empty();
        self.due.extend(done.behind);
        for (key, tile) in done.tiles {
            match tile {
                Some(tile) => _ = tiles.insert(key, tile),
                None => _ = tiles.remove(&key),
            }
            self.changes.push(Changed::Tile(key));
        }
    }

    /// The run panicked, and the ground it had is lost: the next one goes on from the marks as
    /// they were before it. What trod there meanwhile leaves none.
    fn recover(&mut self) {
        self.run = None;
        self.waits = Some(Instant::now() + TRY_AGAIN);
        self.read = Changes::default();
        self.behind = true;
        self.work = self.recipe.map(|recipe| {
            let mut field = Field::new(recipe.substance);
            for (key, tile) in self.tiles.read().iter() {
                field.put(*key, tile.clone());
            }
            // Whoever reads them has them already.
            field.take_changed();
            Work::new(field)
        });
    }

    /// Starts over.
    fn reset(&mut self, recipe: Recipe, place: Place) {
        // Who still reads the old ones keeps them.
        self.tiles = Arc::default();
        self.changes.push(Changed::All);
        self.work = None;
        self.run = None;
        self.waits = None;
        self.read = Changes::default();
        self.dug.clear();
        self.behind = true;
        self.recipe = Some(recipe);
        self.place = Some(place);
    }

    /// Sees whether the weather or who looks is other than before.
    fn look(&mut self, place: &Place, skies: Option<Arc<Skies>>, looks: &[DVec3]) {
        let looked = looks.iter().map(|at| {
            let spot = place.spot(*at);
            let side = i64::from(LOOKS) * SIDE as i64 * PLACE;
            TileKey {
                face: spot.face,
                at: spot.place.map(|p| p.div_euclid(side) as i32),
            }
        });
        let looked: BTreeSet<TileKey> = looked.collect();
        let same = match (&self.skies, &skies) {
            (Some(own), Some(new)) => Arc::ptr_eq(own, new),
            (own, new) => own.is_none() && new.is_none(),
        };
        // Where nobody is, marks wait.
        self.behind |= !same && !looked.is_empty() || !looked.is_subset(&self.looked);
        self.due.extend(&looked);
        (self.skies, self.looked) = (skies, looked);
    }

    /// A frame: takes the last run's work, and starts the next if there is
    /// anything to do.
    fn step(&mut self, trod: Vec<Tread>, recipe: Recipe, here: Here<'_>, delta_seconds: f32) {
        let Here {
            place,
            own,
            sources,
            skies,
            looks,
        } = here;
        let same = self.recipe == Some(recipe);
        if !same || !self.place.is_some_and(|own| own.same_ground(&place)) {
            self.reset(recipe, place);
            self.remember(&recipe, &place);
        }
        self.place = Some(place);
        self.take();
        self.waiting.extend(trod);
        self.look(&place, skies, looks);
        let over = self.waiting.len().saturating_sub(WAITING);
        self.waiting.drain(..over);
        self.owed = (self.owed + delta_seconds.max(0.0) * SLIDES).min(SLIDES_AT_ONCE as f32);
        let untrodden = self.tiles.read().is_empty();
        if self.run.is_some() || self.waits.is_some_and(|until| Instant::now() < until) {
            return;
        }
        self.waits = None;
        if untrodden {
            // Nobody trod anywhere: there is nothing for the weather to do.
            self.behind = false;
            self.due.clear();
            if self.waiting.is_empty() {
                return;
            }
        }
        self.read.read(&place, own, sources, &mut self.dug);
        if untrodden {
            // Nobody trod anywhere: the ground is read when somebody does.
            self.dug.clear();
        }
        if self.rests() {
            return;
        }
        let work = self.work.take();
        let work = work.unwrap_or_else(|| Work::new(Field::new(recipe.substance)));
        let ground = recipe.ground(place, own, sources, self.skies.clone());
        let run = Run {
            ground,
            looked: std::mem::take(&mut self.due).into_iter().collect(),
            weathers: std::mem::take(&mut self.behind),
            treads: std::mem::take(&mut self.waiting),
            dug: std::mem::take(&mut self.dug),
            slides: self.owed as u32,
            most: settings::most_tiles(),
        };
        self.owed = self.owed.fract();
        self.run = Some(Beside::start(move || run.go(work)));
    }
}

fn stamp(recipe: &Recipe, place: &Place) -> Stamp {
    let Cell { amount, firm, wet } = recipe.cover;
    Stamp {
        substance: recipe.kind,
        cover: [amount, firm.into(), wet.into()],
        round: place.round_cells(),
    }
}

/// Reads where the ground of a layer changed.
#[derive(Default)]
pub(crate) struct Changes {
    /// Where the reading of each source's changes is, by its id.
    read: Vec<(u64, u64)>,
}

impl Changes {
    /// Adds where the ground that is at `place`, `own` being the planet's,
    /// changed since the last time. The first time everything did.
    pub fn read(
        &mut self,
        place: &Place,
        own: Option<u64>,
        sources: &[(&'static str, PlacedSource)],
        out: &mut Vec<Region>,
    ) {
        let before = std::mem::take(&mut self.read);
        for (_, placed) in sources {
            let cursor = before.iter().find(|(id, _)| *id == placed.id);
            let first = out.len();
            let cursor = cursor.map_or(0, |(_, cursor)| *cursor);
            // A planet that turns is the same ground: its changes are in its own frame.
            let next = if own == Some(placed.id) {
                placed.source.block_changes(cursor, out)
            } else {
                placed.source.changes(cursor, out)
            };
            if own == Some(placed.id)
                && let Place::Round { at, .. } = place
            {
                for region in &mut out[first..] {
                    if region.min.is_finite() {
                        *region = around(at, region);
                    }
                }
            }
            self.read.push((placed.id, next));
        }
    }
}

/// The box in the world around one in a frame that is at `at`.
fn around(at: &Placement, region: &Region) -> Region {
    let half = (region.max - region.min) * 0.5;
    Region::around(at.to_world(region.min + half), DVec3::splat(half.length()))
}

impl Work {
    fn new(field: Field) -> Self {
        Self {
            field,
            changed: BTreeMap::new(),
            run: 0,
            stale: BTreeSet::new(),
        }
    }

    fn rests(&self) -> bool {
        self.field.rests() && self.stale.is_empty()
    }
}

/// What one run does, beside the game.
struct Run {
    ground: Ground,
    treads: Vec<Tread>,
    dug: Vec<Region>,
    /// Where somebody is ([`LOOKS`]), if the weather has anything to do there.
    looked: Vec<TileKey>,
    weathers: bool,
    slides: u32,
    most: usize,
}

impl Run {
    fn go(self, mut work: Work) -> Done {
        profiling::profile_scope!("LooseGround::Run");
        work.run += 1;
        self.read_again(&mut work);
        let behind = self.weathers && self.weather(&mut work);
        for tread in &self.treads {
            self.press(&mut work.field, tread);
        }
        for _ in 0..self.slides {
            if !work.field.settle(&self.ground) {
                break;
            }
        }
        work.field.forget_guesses();
        let changed = work.field.take_changed();
        for key in &changed {
            work.changed.insert(*key, work.run);
        }
        self.keep(&mut work);
        let mut tiles = changed;
        tiles.extend(work.field.take_changed());
        let tiles = tiles.into_iter().map(|key| {
            let tile = work.field.tile(key).cloned();
            if tile.is_none() {
                work.changed.remove(&key);
            }
            (key, tile)
        });
        let tiles = tiles.collect();
        Done {
            work,
            tiles,
            behind: if behind { self.looked } else { Vec::new() },
        }
    }

    /// Gives marks near who looks what the weather did since. The others wait until somebody
    /// comes. True if there are more of them than one run does.
    fn weather(&self, work: &mut Work) -> bool {
        let near = |tile: TileKey| {
            self.looked.iter().any(|look| {
                let off = |n: usize| tile.at[n].div_euclid(LOOKS).abs_diff(look.at[n]);
                look.face == tile.face && off(0) <= NEAR && off(1) <= NEAR
            })
        };
        let field = &work.field;
        let behind = field.tiles().map(|(tile, _)| tile);
        let behind = behind.filter(|tile| near(*tile) && field.is_behind(*tile, &self.ground));
        let some: Vec<_> = behind.take(READ_AT_ONCE + 1).collect();
        let mut known = false;
        for tile in some.iter().take(READ_AT_ONCE) {
            known |= work.field.weather(*tile, &self.ground);
        }
        // Where nothing is known yet, it waits for the next weather.
        known && some.len() > READ_AT_ONCE
    }

    /// Lets go of the marks that are oldest, over the most there may be.
    fn keep(&self, work: &mut Work) {
        let over = work.field.tiles().count().saturating_sub(self.most);
        if over == 0 {
            return;
        }
        let age = |key: TileKey| work.changed.get(&key).copied().unwrap_or(0);
        let mut old: Vec<_> = work.field.tiles().map(|(key, _)| (age(key), key)).collect();
        old.sort_unstable();
        // Some more than needed, so that it is not done for every new tile.
        for (_, key) in old.into_iter().take(over + self.most / 16) {
            work.field.forget(key);
        }
    }

    /// Reads the ground again where something dug or built.
    fn read_again(&self, work: &mut Work) {
        for region in &self.dug {
            if !region.min.is_finite() || !region.max.is_finite() {
                work.stale.extend(work.field.tiles().map(|(key, _)| key));
                continue;
            }
            let half = (region.max - region.min) * 0.5;
            let middle = self.ground.place.spot(region.min + half);
            // Cells are up to 1.42 times as many a metre at a face's edge.
            let far = (half.length() * 1.5 / CELL) as i64 + SIDE as i64;
            let tiles = work.field.tiles().map(|(key, _)| key).filter(|key| {
                key.face == middle.face
                    && (0..2).all(|n| {
                        let at = i64::from(key.at[n]) * SIDE as i64 + SIDE as i64 / 2;
                        (at - middle.place[n] / PLACE).abs() <= far
                    })
            });
            work.stale.extend(tiles);
        }
        for _ in 0..READ_AT_ONCE {
            let Some(tile) = work.stale.pop_first() else {
                break;
            };
            work.field.ground_changed(tile, &self.ground);
        }
    }

    fn press(&self, field: &mut Field, tread: &Tread) {
        let place = &self.ground.place;
        let long = tread.went.length();
        let steps = (long / (tread.size[0] * ROLLS).max(0.02))
            .ceil()
            .clamp(1.0, 64.0);
        let along = place.way(tread.at, tread.forward);
        let across = place.way(tread.at, tread.up.cross(tread.forward));
        // Cells are narrower toward the edge of a planet's face: more of them carry the load.
        let cells = [along.cells, across.cells];
        let more = place.cells_in_square_metre(tread.at, tread.up) * CELL * CELL;
        let load = f64::from(tread.load.max(0.0)) * more;
        let half = [0, 1]
            .map(|n| (f64::from(tread.size[n]) * 0.5 * cells[n] * PLACE as f64).round() as i64);
        let sole = match tread.kind {
            Kind::Foot => Sole::Round { half },
            Kind::Wheel | Kind::Body => Sole::Square { half },
        };
        let fast = tread.slides.length();
        let push = if fast > 0.01 {
            let part = f64::from((fast / THROWS).min(1.0));
            let way = place.way(tread.at, tread.slides / fast);
            way.along.map(|v| (v as f64 * part) as i64)
        } else {
            [0, 0]
        };
        for step in 1..=steps as u32 {
            let at = tread.at - (tread.went * (1.0 - step as f32 / steps)).as_dvec3();
            let spot = place.spot(at);
            let (ground, cell) = field.look(spot.face, spot.place, &self.ground);
            let solid = f64::from(ground) / f64::from(1000 * MM);
            if cell.amount == 0 && self.ground.cover.amount == 0
                || (spot.height - solid).abs() > ON_IT
            {
                continue;
            }
            let pressed = loose_ground_sim::Tread {
                face: spot.face,
                place: spot.place,
                along: along.along,
                sole,
                load: load as u64,
                push,
            };
            field.press(&pressed, &self.ground);
        }
    }
}

/// Where an object is, and how it is turned.
fn placement(pose: &TransformValue) -> Placement {
    let [x, y, z] = pose.rotation.map(|degrees| f64::from(degrees).to_radians());
    Placement {
        position: pose.position.into(),
        rotation: DQuat::from_euler(EulerRot::YXZ, y, x, z),
    }
}

/// The planet that `object` is, or the level's ground.
pub(crate) fn ground_of(
    object: Entity,
    sources: &[(&'static str, PlacedSource)],
) -> (Place, Option<u64>) {
    let round = sources.iter().find_map(|(_, placed)| {
        let mine = placed.of.is_some_and(|of| of.object == object);
        let ball = placed.source.ball().filter(|_| mine)?;
        Some((Place::round(placed.source.frame()?, ball.radius), placed.id))
    });
    round.map_or((Place::Flat, None), |(place, id)| (place, Some(id)))
}

/// Presses what trod on every layer since the last frame.
pub fn update(ctx: &mut SystemContext<'_>) {
    profiling::profile_scope!("LooseGround::Update");
    let world = &mut *ctx.world;
    let layers: Vec<(Entity, LooseGroundComponent)> = world
        .query::<&LooseGroundComponent>()
        .filter(|(instance, layer)| layer.enabled && attachments::is_enabled(world, *instance))
        .map(|(instance, layer)| (instance, layer.clone()))
        .collect();
    let gone: Vec<Entity> = world
        .query::<&Marks>()
        .map(|(instance, _)| instance)
        .filter(|instance| !layers.iter().any(|(layer, _)| layer == instance))
        .collect();
    for instance in gone {
        world.remove::<Marks>(instance);
        world.remove::<Weathering>(instance);
    }
    if layers.is_empty() {
        return;
    }
    pulsar_treads::listen(world);
    let sources = pulsar_solids::sources(world);
    for (instance, layer) in layers {
        let Some(object) = attachments::owner_of(world, instance) else {
            continue;
        };
        let (place, own) = ground_of(object, &sources);
        let recipe = Recipe::of(world, object, &layer);
        // What was trodden before it lay there left no mark in it.
        let end = pulsar_treads::of(world).map_or(0, |treads| treads.end());
        if world.get::<Marks>(instance).is_none() {
            let marks = Marks {
                seen: end,
                kept: kept::found(world, instance),
                ..Marks::default()
            };
            world.insert(instance, marks);
        }
        let seen = world.get::<Marks>(instance).map_or(end, |marks| marks.seen);
        let mut trod = Vec::new();
        if let Some(treads) = pulsar_treads::of(world) {
            treads.read(&mut { seen }, |tread| trod.push(*tread));
        }
        #[cfg(feature = "gpu")]
        let eyes = (world.get::<crate::shown::Shown>(instance).iter())
            .flat_map(|shown| shown.eyes())
            .collect::<Vec<DVec3>>();
        // Without a renderer nobody looks, and marks wait for who treads near them.
        #[cfg(not(feature = "gpu"))]
        let eyes = [];
        let looks: Vec<DVec3> = trod.iter().map(|tread| tread.at).chain(eyes).collect();
        let seconds = ctx.delta_seconds;
        let skies = weathered::skies(world, instance, &recipe, &place, &looks, seconds);
        if let Some(mut marks) = world.get_mut::<Marks>(instance) {
            marks.seen = end;
            marks.step(
                trod,
                recipe,
                Here {
                    place,
                    own,
                    sources: &sources,
                    skies,
                    looks: &looks,
                },
                seconds,
            );
        }
    }
}
