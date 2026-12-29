//! What feet and wheels did to the ground.
//!
//! A layer's marks are a component ([`Marks`]) on its component's entity.
//! Each frame [`update`] hands what trod on it since the last time to a job
//! that runs beside the game, and takes what the job before it made. A layer
//! that lies still and that nobody treads on has no job, and costs one look at
//! the list of treads.
//!
//! Readers get tiles that never change under them ([`Marks::tiles`]), and what
//! changed since they last asked ([`Marks::changes`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use glam::{DQuat, DVec3, EulerRot, Vec3};
use loose_ground_sim::{Cell, Field, MM, PLACE, SIDE, Sole, Tile, TileKey};
use parking_lot::Mutex;
use pulsar_scene_model::hierarchy_transform::world_transform_of;
use pulsar_scene_model::{TransformValue, attachments};
use pulsar_scenedb::{Entity, World};
use pulsar_solids::{ChangeLog, Everything, PlacedSource, Placement, Region, SolidSource};
use pulsar_treads::{Kind, Tread};
use pulsar_world_registry::systems::SystemContext;

use crate::component::LooseGroundComponent;
use crate::place::{CELL, Place, tile_of};
use crate::settings;
use crate::site::{Bounds, Ground};

/// How often a second what stands too steep slides a little further.
const SLIDES: f32 = 240.0;
/// The most of those in one run, and the most tiles whose ground it reads
/// again.
const SLIDES_AT_ONCE: u32 = 16;
const READ_AT_ONCE: usize = 32;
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
    pub substance: loose_ground_sim::Substance,
    pub cover: Cell,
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
            substance: layer.substance.numbers(),
            cover: layer.cover(),
            bounds,
        }
    }

    /// The ground it lies on, for a run beside the game.
    pub fn ground(
        &self,
        place: Place,
        own: Option<u64>,
        sources: &[(&'static str, PlacedSource)],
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
            bounds: self.bounds,
            unknown: Mutex::default(),
        }
    }
}

/// The marks in a layer of loose ground.
#[derive(Default)]
pub struct Marks {
    recipe: Option<Recipe>,
    place: Option<Place>,
    tiles: BTreeMap<TileKey, Arc<Tile>>,
    changes: ChangeLog<Changed>,
    /// Where the reading of the world's treads is.
    seen: u64,
    waiting: Vec<Tread>,
    /// Runs that are due, in slides.
    owed: f32,
    read: Changes,
    dug: Vec<Region>,
    work: Option<Work>,
    /// The run that is going on puts its work back here.
    back: Option<Arc<Mutex<Option<Done>>>>,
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

struct Done {
    work: Work,
    /// The tiles that are other than before, or gone.
    tiles: Vec<(TileKey, Option<Arc<Tile>>)>,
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

impl Marks {
    /// The ground these are in, once somebody trod on it.
    pub fn place(&self) -> Option<&Place> {
        self.place.as_ref()
    }

    /// Every tile that has a mark.
    pub fn tiles(&self) -> impl Iterator<Item = (TileKey, &Arc<Tile>)> {
        self.tiles.iter().map(|(key, tile)| (*key, tile))
    }

    pub fn tile(&self, key: TileKey) -> Option<&Arc<Tile>> {
        self.tiles.get(&key)
    }

    /// Adds what changed since `cursor`, and gives the one to ask with next.
    /// The first is 0.
    pub fn changes(&self, cursor: u64, out: &mut Vec<Changed>) -> u64 {
        self.changes.since(cursor, out)
    }

    /// What lies at `world`, where there are marks; elsewhere it is what the
    /// component says.
    pub fn at(&self, world: DVec3) -> Option<Lies> {
        let spot = self.place?.spot(world);
        let cell = spot.place.map(|p| p.div_euclid(PLACE) as i32);
        let (key, index) = tile_of(spot.face, cell);
        let cell = self.tiles.get(&key)?.cells[index];
        let depth = self.recipe?.substance.depth(cell);
        Some(Lies {
            depth: depth as f32 / (1000 * MM) as f32,
            firmness: f32::from(cell.firm) / 255.0,
            wetness: f32::from(cell.wet) / 255.0,
        })
    }

    /// Whether everything lies still and nothing is being worked out.
    pub fn rests(&self) -> bool {
        self.waiting.is_empty()
            && self.dug.is_empty()
            && self.back.is_none()
            && self.work.as_ref().is_none_or(Work::rests)
    }

    /// Takes what the last run made.
    fn take(&mut self) {
        let Some(done) = self.back.as_ref().and_then(|back| back.lock().take()) else {
            return;
        };
        self.back = None;
        self.work = Some(done.work);
        for (key, tile) in done.tiles {
            match tile {
                Some(tile) => _ = self.tiles.insert(key, tile),
                None => _ = self.tiles.remove(&key),
            }
            self.changes.push(Changed::Tile(key));
        }
    }

    /// Starts over.
    fn reset(&mut self, recipe: Recipe, place: Place) {
        self.tiles.clear();
        self.changes.push(Changed::All);
        self.work = None;
        self.back = None;
        self.read = Changes::default();
        self.dug.clear();
        self.recipe = Some(recipe);
        self.place = Some(place);
    }

    /// A frame: takes the last run's work, and starts the next if there is
    /// anything to do.
    fn step(
        &mut self,
        trod: Vec<Tread>,
        recipe: Recipe,
        place: Place,
        own: Option<u64>,
        sources: &[(&'static str, PlacedSource)],
        delta_seconds: f32,
    ) {
        let same = self.recipe == Some(recipe);
        if !same || !self.place.is_some_and(|own| own.same_ground(&place)) {
            self.reset(recipe, place);
        }
        self.place = Some(place);
        self.take();
        self.waiting.extend(trod);
        let over = self.waiting.len().saturating_sub(WAITING);
        self.waiting.drain(..over);
        self.owed = (self.owed + delta_seconds.max(0.0) * SLIDES).min(SLIDES_AT_ONCE as f32);
        if self.waiting.is_empty() && self.tiles.is_empty() || self.back.is_some() {
            return;
        }
        self.read.read(&place, own, sources, &mut self.dug);
        if self.tiles.is_empty() {
            // Nobody trod anywhere: the ground is read when somebody does.
            self.dug.clear();
        }
        if self.rests() {
            return;
        }
        let work = self.work.take().unwrap_or_else(|| Work {
            field: Field::new(recipe.substance),
            changed: BTreeMap::new(),
            run: 0,
            stale: BTreeSet::new(),
        });
        let ground = recipe.ground(place, own, sources);
        let run = Run {
            ground,
            treads: std::mem::take(&mut self.waiting),
            dug: std::mem::take(&mut self.dug),
            slides: self.owed as u32,
            most: settings::most_tiles(),
        };
        self.owed = self.owed.fract();
        let back = Arc::new(Mutex::new(None));
        self.back = Some(back.clone());
        rayon::spawn(move || {
            let done = run.go(work);
            *back.lock() = Some(done);
        });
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
    fn rests(&self) -> bool {
        self.field.rests() && self.stale.is_empty()
    }
}

/// What one run does, beside the game.
struct Run {
    ground: Ground,
    treads: Vec<Tread>,
    dug: Vec<Region>,
    slides: u32,
    most: usize,
}

impl Run {
    fn go(self, mut work: Work) -> Done {
        profiling::profile_scope!("LooseGround::Run");
        work.run += 1;
        self.read_again(&mut work);
        for tread in &self.treads {
            self.press(&mut work.field, tread);
        }
        for _ in 0..self.slides {
            if !work.field.settle(&self.ground) {
                break;
            }
        }
        // What was laid before its ground was there is laid again by the next to tread there.
        for tile in self.ground.unknown.lock().iter() {
            work.field.forget(*tile);
        }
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
        Done { work, tiles }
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
                ..Marks::default()
            };
            world.insert(instance, marks);
        }
        let seen = world.get::<Marks>(instance).map_or(end, |marks| marks.seen);
        let mut trod = Vec::new();
        if let Some(treads) = pulsar_treads::of(world) {
            treads.read(&mut { seen }, |tread| trod.push(*tread));
        }
        if let Some(mut marks) = world.get_mut::<Marks>(instance) {
            marks.seen = end;
            marks.step(trod, recipe, place, own, &sources, ctx.delta_seconds);
        }
    }
}
