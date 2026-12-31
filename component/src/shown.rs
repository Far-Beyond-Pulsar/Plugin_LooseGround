//! What lies around whoever looks: [`Around`]'s patches, for what draws them.
//!
//! What nobody trod is laid once a patch, beside the frame, coarse patches
//! first so that there is soon something everywhere. The marks go over it
//! again each time they change, which reads no ground.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use glam::DVec3;
use helio_loose_ground_api::weather::Climate;
use helio_loose_ground_api::{
    Around, Eye, Ground as Shape, LEVELS, Layer, Look, Patch, PatchKey, Patches, QUADS, SAMPLES,
    Sample, wanted,
};
use loose_ground_sim::{Cell, PLACE, SIDE, Substance, Tile, TileKey};
use pulsar_scene_model::{attachments, frames::space_of, shown::is_shown};
use pulsar_scenedb::phase::SimulateB;
use pulsar_scenedb::{Entity, Subsystem, World};
use pulsar_solids::round::{FACES, RoundArea};
use pulsar_solids::{PlacedSource, Region};
use rayon::prelude::*;

use crate::beside::{Beside, Came, TRY_AGAIN};
use crate::component::{LooseGroundComponent, LooseLook};
use crate::marks::{Changed, Changes, Marks, Recipe, ground_of};
use crate::place::{CELL, Place};
use crate::site::{Ground, Square};
use crate::weathered::{self, Far, Skies};

/// Patches one run lays at most: a run ends soon, so that a mark waits for few.
const LAID_AT_ONCE: usize = 24;
/// Marks are in the patches up to this level, whose cells are 20 cm: seen from
/// where the next begins, 25 m away and more, a footprint is no more.
const MARKED: u8 = 3;
/// Patches further out than wanted that are kept, for who walks to and fro.
const KEPT: u8 = 2;
/// How long to wait for ground that was still loading.
const AGAIN: Duration = Duration::from_millis(250);

/// The ground of a patch and what lies on it where nobody trod.
type Untrodden = Arc<Patch>;

/// What there is to show of a layer.
pub struct Shown {
    id: u64,
    around: Arc<Around>,
    recipe: Option<Recipe>,
    place: Option<Place>,
    skies: Option<Arc<Skies>>,
    far: Far,
    untrodden: BTreeMap<PatchKey, Untrodden>,
    patches: Patches,
    /// What is wanted, nearest and finest first, and around which patches.
    wanted: Vec<PatchKey>,
    around_which: Vec<(u8, [i64; 2], u8, u8)>,
    changes: Changes,
    dug: Vec<Region>,
    /// Where the reading of the marks is.
    marks: u64,
    /// Patches whose marks changed.
    marked: BTreeSet<PatchKey>,
    /// Patches whose ground was still loading, or that is other than it was.
    again: Option<Instant>,
    loading: BTreeSet<PatchKey>,
    /// The run that is going on.
    run: Option<Beside<Done>>,
    /// The last run panicked: the next waits until then.
    waits: Option<Instant>,
    /// Something is other than when that run began: what it lays is laid again.
    late: bool,
}

impl Default for Shown {
    fn default() -> Self {
        static MADE: AtomicU64 = AtomicU64::new(1);
        Self {
            id: MADE.fetch_add(1, Ordering::Relaxed),
            around: Arc::default(),
            recipe: None,
            place: None,
            skies: None,
            far: Far::default(),
            untrodden: BTreeMap::new(),
            patches: Patches::new(),
            wanted: Vec::new(),
            around_which: Vec::new(),
            changes: Changes::default(),
            dug: Vec::new(),
            marks: 0,
            marked: BTreeSet::new(),
            again: None,
            loading: BTreeSet::new(),
            run: None,
            waits: None,
            late: false,
        }
    }
}

struct Made {
    key: PatchKey,
    /// The ground, if it was laid, and whether all of it was known.
    laid: Option<(Untrodden, bool)>,
    patch: Arc<Patch>,
}

type Done = Vec<Made>;

/// A patch to make, with the marks over it.
struct Job {
    key: PatchKey,
    untrodden: Option<Untrodden>,
    tiles: Vec<(TileKey, Arc<Tile>)>,
}

/// The tiles with cells in `key`'s samples, first and last each way.
fn tiles_of(key: PatchKey) -> [[i32; 2]; 2] {
    let wide = i64::from(1u32 << key.level);
    [0, 1].map(|n| {
        let first = (i64::from(key.at[n]) * QUADS as i64 - 1) * wide;
        let last = first + SAMPLES as i64 * wide - 1;
        [first, last].map(|cell| cell.div_euclid(SIDE as i64) as i32)
    })
}

/// The patches of a level with samples of `tile`.
fn patches_of(tile: TileKey, level: u8) -> impl Iterator<Item = PatchKey> {
    let [xs, ys] = tile.at.map(|at| {
        let own = at >> level;
        // A sample reaches over a patch's side into the next.
        let first = at == own << level;
        let last = at + 1 == (own + 1) << level;
        own - i32::from(first)..=own + i32::from(last)
    });
    ys.flat_map(move |y| {
        xs.clone().map(move |x| PatchKey {
            level,
            face: tile.face,
            at: [x, y],
        })
    })
}

fn sample(of: &Substance, ground: i32, cell: Cell) -> Sample {
    let depth = of.depth(cell);
    Sample {
        top: ground + depth,
        lies: Sample::lies(depth, cell.firm, cell.wet),
    }
}

/// Puts `tile` over the samples of `key` that it covers.
fn mark(of: &Substance, key: PatchKey, tile: TileKey, marks: &Tile, patch: &mut [Sample]) {
    let wide = 1usize << key.level;
    let along = SIDE / wide;
    // The first of its samples, in the patch.
    let first = [0, 1]
        .map(|n| i64::from(tile.at[n]) * along as i64 - i64::from(key.at[n]) * QUADS as i64 + 1);
    let inside = |n: i64| (0..SAMPLES as i64).contains(&n);
    for y in 0..along {
        for x in 0..along {
            let at = [first[0] + x as i64, first[1] + y as i64];
            if !inside(at[0]) || !inside(at[1]) {
                continue;
            }
            // From afar the mean of its cells, by how much lies on each.
            let mut sum = [0i64; 5];
            for v in 0..wide {
                for u in 0..wide {
                    let index = (y * wide + v) * SIDE + x * wide + u;
                    let (cell, ground) = (marks.cells[index], marks.ground[index]);
                    let depth = i64::from(of.depth(cell));
                    sum[0] += i64::from(ground);
                    sum[1] += depth;
                    sum[2] += depth * i64::from(cell.firm);
                    sum[3] += depth * i64::from(cell.wet);
                    sum[4] += 1;
                }
            }
            let depth = (sum[1] / sum[4]) as i32;
            let mean = |of: i64| (of / sum[1].max(1)) as u8;
            patch[at[1] as usize * SAMPLES + at[0] as usize] = Sample {
                top: (sum[0] / sum[4]) as i32 + depth,
                lies: Sample::lies(depth, mean(sum[2]), mean(sum[3])),
            };
        }
    }
}

impl Shown {
    fn reset(&mut self, recipe: Recipe) {
        *self = Self {
            id: self.id,
            around: self.around.clone(),
            recipe: Some(recipe),
            ..Self::default()
        };
        self.around.show(Patches::new());
    }

    /// Whether something is still being laid for who looks.
    fn settling(&self) -> bool {
        let waits = self.again.is_some() || self.waits.is_some();
        self.run.is_some() || (waits && !self.around.eyes().is_empty())
    }

    fn step(
        &mut self,
        recipe: Recipe,
        place: Place,
        own: Option<u64>,
        sources: &[(&'static str, PlacedSource)],
        marks: Option<&Marks>,
        skies: Option<Arc<Skies>>,
    ) {
        let same = self.place.is_some_and(|own| own.same_ground(&place));
        if self.recipe != Some(recipe) || !same {
            self.reset(recipe);
        }
        self.place = Some(place);
        let mut new = self.take();
        new |= self.want(&place);
        self.changes.read(&place, own, sources, &mut self.dug);
        self.dig(&place);
        self.turn(skies);
        self.follow(marks);
        if new {
            self.around.show(self.patches.clone());
        }
        if self.run.is_some() || self.waits.is_some_and(|until| Instant::now() < until) {
            return;
        }
        self.waits = None;
        let jobs = self.next(marks);
        if jobs.is_empty() {
            return;
        }
        let ground = recipe.ground(place, own, sources, self.skies.clone());
        self.run = Some(Beside::start(move || {
            profiling::profile_scope!("LooseGround::Show");
            jobs.into_par_iter().map(|job| job.make(&ground)).collect()
        }));
    }

    /// Takes what the last run made.
    fn take(&mut self) -> bool {
        let done = match self.run.as_ref().map(Beside::take) {
            None | Some(Came::NotYet) => return false,
            Some(Came::Lost) => {
                // New ground is still missing, and so asked for again. Which marks it had is
                // not known any more.
                (self.run, self.late) = (None, false);
                self.waits = Some(Instant::now() + TRY_AGAIN);
                let near = self.untrodden.keys().filter(|key| key.level <= MARKED);
                self.marked.extend(near);
                return false;
            }
            Some(Came::With(done)) => done,
        };
        self.run = None;
        let late = std::mem::take(&mut self.late);
        for made in done {
            if let Some((ground, known)) = made.laid {
                self.untrodden.insert(made.key, ground);
                if !known || late {
                    self.loading.insert(made.key);
                    self.again.get_or_insert_with(|| Instant::now() + AGAIN);
                }
            }
            self.patches.insert(made.key, made.patch);
        }
        true
    }

    /// What those who look want now. Lets go of what is far from it.
    fn want(&mut self, place: &Place) -> bool {
        let mut around = Vec::new();
        for eye in self.around.eyes() {
            for (face, cell) in cells_under(place, &eye) {
                // What is wanted is the same from all over a patch.
                around.push((
                    face,
                    cell.map(|c| c.div_euclid(QUADS as i64)),
                    eye.levels,
                    eye.reach,
                ));
            }
        }
        around.sort_unstable();
        around.dedup();
        if around == self.around_which {
            return false;
        }
        let eyes = &around;
        let all = |more: u8| {
            let keys = eyes.iter().flat_map(move |(face, at, levels, reach)| {
                let eye = Eye {
                    at: DVec3::ZERO,
                    levels: *levels,
                    reach: reach + more,
                };
                let cell = at.map(|n| n * QUADS as i64 + QUADS as i64 / 2);
                wanted(*face, cell, &eye)
            });
            keys.filter(|key| on_its_face(place, key))
        };
        self.wanted = all(0).collect();
        // Coarse first; of one level the nearest.
        self.wanted.sort_by_key(|key| std::cmp::Reverse(key.level));
        if around.is_empty() {
            // Nobody looks: what there is stays, in case somebody looks again.
            self.around_which = around;
            return false;
        }
        let keep: BTreeSet<PatchKey> = all(KEPT).collect();
        let before = self.patches.len();
        self.patches.retain(|key, _| keep.contains(key));
        self.untrodden.retain(|key, _| keep.contains(key));
        self.loading.retain(|key| keep.contains(key));
        self.around_which = around;
        self.patches.len() != before
    }

    /// Everything is laid again when other weather made something else of it.
    fn turn(&mut self, skies: Option<Arc<Skies>>) {
        let turn = |skies: &Option<Arc<Skies>>| skies.as_ref().map(|skies| skies.turn);
        if turn(&self.skies) != turn(&skies) {
            self.loading.extend(self.untrodden.keys());
            self.again = Some(Instant::now());
            self.late |= self.run.is_some();
        }
        self.skies = skies;
    }

    /// Those who look at it.
    pub(crate) fn eyes(&self) -> impl Iterator<Item = DVec3> {
        self.around.eyes().into_iter().map(|eye| eye.at)
    }

    /// What the renderer is told of the weather, and what lies around who looks.
    fn climate(&self, place: &Place, cover: Cell) -> (Option<Climate>, Cell) {
        let Some(skies) = &self.skies else {
            return (None, cover);
        };
        let spot = place.spot(self.eyes().next().unwrap_or(place.above(0, [0.0; 2], 0.0)));
        let near = skies.land(spot.face, spot.place.map(|p| p as f64 / PLACE as f64));
        let climate = Climate {
            lapse: skies.lapse,
            deep: skies.deep(),
            most: sample(
                &self.recipe.map_or(Substance::SNOW, |r| r.substance),
                0,
                cover,
            )
            .lies,
            near,
            lands: self.far.lands(),
        };
        (Some(climate), skies.cover(&near, spot.height as f32))
    }

    /// The patches over ground that changed are laid again.
    fn dig(&mut self, place: &Place) {
        self.late |= !self.dug.is_empty() && self.run.is_some();
        for region in self.dug.drain(..) {
            if !region.min.is_finite() || !region.max.is_finite() {
                self.loading.extend(self.untrodden.keys());
                self.again.get_or_insert_with(Instant::now);
                continue;
            }
            let half = (region.max - region.min) * 0.5;
            let middle = place.spot(region.min + half);
            let cells = half.length() * 1.5 / CELL;
            let hit = self.untrodden.keys().filter(|key| {
                let side = (QUADS as i64) << key.level;
                // An edge takes from what lies up to 32 cells away.
                let far = cells + (side / 2 + side) as f64;
                key.face == middle.face
                    && (0..2).all(|n| {
                        let at = i64::from(key.at[n]) * side + side / 2;
                        ((at - middle.place[n] / PLACE) as f64).abs() <= far
                    })
            });
            self.loading.extend(hit);
            self.again = Some(Instant::now());
        }
    }

    /// Reads which patches have other marks than before.
    fn follow(&mut self, marks: Option<&Marks>) {
        let mut changed = Vec::new();
        match marks {
            Some(marks) => self.marks = marks.changes(self.marks, &mut changed),
            None if self.marks != 0 => {
                self.marks = 0;
                changed.push(Changed::All);
            }
            None => {}
        }
        for changed in changed {
            match changed {
                Changed::Tile(tile) => {
                    for level in 0..=MARKED {
                        let there = |key: &PatchKey| self.untrodden.contains_key(key);
                        self.marked.extend(patches_of(tile, level).filter(there));
                    }
                }
                Changed::All => {
                    let near = self.untrodden.keys().filter(|key| key.level <= MARKED);
                    self.marked.extend(near);
                }
            }
        }
    }

    /// What the next run makes: marks before new ground, and of that the
    /// coarsest first.
    fn next(&mut self, marks: Option<&Marks>) -> Vec<Job> {
        let with = |key: PatchKey, untrodden: Option<Untrodden>| {
            let mut tiles = Vec::new();
            if let Some(marks) = marks.filter(|_| key.level <= MARKED) {
                let [xs, ys] = tiles_of(key);
                for y in ys[0]..=ys[1] {
                    for x in xs[0]..=xs[1] {
                        let at = TileKey {
                            face: key.face,
                            at: [x, y],
                        };
                        tiles.extend(marks.tile(at).map(|tile| (at, tile)));
                    }
                }
            }
            Job {
                key,
                untrodden,
                tiles,
            }
        };
        let mut jobs: Vec<Job> = std::mem::take(&mut self.marked)
            .into_iter()
            .filter_map(|key| Some(with(key, Some(self.untrodden.get(&key)?.clone()))))
            .collect();
        if self.again.is_some_and(|at| at <= Instant::now()) {
            for key in std::mem::take(&mut self.loading) {
                // Shown as it was until then.
                self.untrodden.remove(&key);
            }
            self.again = None;
        }
        let missing = self.wanted.iter();
        let missing = missing.filter(|key| !self.untrodden.contains_key(key));
        jobs.extend(missing.take(LAID_AT_ONCE).map(|key| with(*key, None)));
        jobs
    }
}

impl Job {
    fn make(self, ground: &Ground) -> Made {
        let key = self.key;
        let of = ground.of;
        let (untrodden, laid) = match self.untrodden {
            Some(untrodden) => (untrodden, None),
            None => {
                let mut tops = vec![0; SAMPLES * SAMPLES];
                let mut cells = vec![Cell::default(); SAMPLES * SAMPLES];
                let square = Square {
                    face: key.face,
                    level: key.level,
                    first: key.at.map(|n| i64::from(n) * QUADS as i64 - 1),
                    side: SAMPLES,
                };
                let known = ground.untrodden(&square, &mut tops, &mut cells);
                let samples = tops.iter().zip(&cells);
                let patch: Patch = samples
                    .map(|(top, cell)| sample(&of, *top, *cell))
                    .collect();
                let patch = Arc::new(patch);
                (patch.clone(), Some((patch, known)))
            }
        };
        let patch = if self.tiles.is_empty() {
            untrodden
        } else {
            let mut patch = Patch::clone(&untrodden);
            for (tile, marks) in &self.tiles {
                mark(&of, key, *tile, marks, &mut patch);
            }
            Arc::new(patch)
        };
        Made { key, laid, patch }
    }
}

/// The cell under `eye`, on each face that has any of what it sees.
fn cells_under(place: &Place, eye: &Eye) -> Vec<(u8, [i64; 2])> {
    let far = ((u64::from(eye.reach) + 2) * QUADS as u64) << eye.levels.clamp(1, LEVELS);
    match place {
        Place::Flat => {
            let spot = place.spot(eye.at);
            vec![(0, spot.place.map(|p| p.div_euclid(PLACE)))]
        }
        Place::Round { at, cell, .. } => {
            let local = at.to_local(eye.at);
            let faces = FACES.iter().enumerate();
            let near = faces.filter_map(|(face, sides)| {
                let [out, a, b] = sides.map(|side| side.dot(local));
                let cells = [a.atan2(out), b.atan2(out)].map(|angle| (angle / cell).floor());
                let edge = RoundArea::EDGE / cell + far as f64;
                (out > 0.0 && cells.iter().all(|c| c.abs() < edge))
                    .then(|| (face as u8, cells.map(|c| c as i64)))
            });
            near.collect()
        }
    }
}

/// Whether any of a patch is on its face.
fn on_its_face(place: &Place, key: &PatchKey) -> bool {
    let Place::Round { cell, .. } = place else {
        return true;
    };
    let edge = (RoundArea::EDGE / cell).round() as i64;
    let side = (QUADS as i64) << key.level;
    key.at.iter().all(|n| {
        let first = i64::from(*n) * side;
        first < edge && first + side > -edge
    })
}

/// Keeps what is shown of every layer up to date, once a frame a renderer
/// draws, in play or not.
#[derive(Default)]
pub struct LooseGroundShown;

impl LooseGroundShown {
    pub const NAME: &'static str = "pulsar.loose_ground.shown";
}

impl Subsystem for LooseGroundShown {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    fn simulate_b(&mut self, world: &mut World, _witness: &SimulateB) {
        update(world);
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

/// The layers that are on, with their objects.
fn layers(world: &World) -> Vec<(Entity, Entity, LooseGroundComponent)> {
    let layers = world.query::<&LooseGroundComponent>();
    let on = layers.filter_map(|(instance, layer)| {
        let object = attachments::owner_of(world, instance)?;
        let on = layer.enabled && layer.depth > 0.0 && attachments::is_enabled(world, instance);
        (on && is_shown(world, object)).then(|| (instance, object, layer.clone()))
    });
    on.collect()
}

pub fn update(world: &mut World) {
    let layers = layers(world);
    let gone = world.query::<&Shown>().map(|(instance, _)| instance);
    let gone: Vec<Entity> = gone
        .filter(|instance| !layers.iter().any(|(layer, ..)| layer == instance))
        .collect();
    for instance in gone {
        world.remove::<Shown>(instance);
    }
    if layers.is_empty() {
        return;
    }
    profiling::profile_scope!("LooseGround::Shown");
    let sources = pulsar_solids::sources(world);
    for (instance, object, layer) in layers {
        let (place, own) = ground_of(object, &sources);
        let recipe = Recipe::of(world, object, &layer);
        let mut shown = world.remove::<Shown>(instance).unwrap_or_default();
        let eyes: Vec<DVec3> = shown.eyes().collect();
        let skies = weathered::skies(world, instance, &recipe, &place, &eyes, 0.0);
        if skies.is_some() && !eyes.is_empty() {
            shown.far.go_on(world, &place);
        }
        let marks = world.get::<Marks>(instance);
        shown.step(recipe, place, own, &sources, marks, skies);
        world.insert(instance, shown);
    }
}

/// Whether anything is still being laid for who looks.
pub fn settling(world: &World) -> bool {
    world.query::<&Shown>().any(|(_, shown)| shown.settling())
}

/// The layers, for the pass that draws them
/// ([`helio_loose_ground_api::LOOSE_LAYERS`]).
pub fn publish(
    world: &World,
    _problems: &mut Vec<String>,
) -> Option<Arc<dyn std::any::Any + Send + Sync>> {
    let shown = |(instance, object, layer): (Entity, Entity, LooseGroundComponent)| {
        let shown = world.get::<Shown>(instance)?;
        let place = shown.place?;
        let ground = match place {
            Place::Flat => Shape::Flat { cell: CELL },
            Place::Round { at, radius, cell } => Shape::Round {
                middle: at.position,
                faces: pulsar_solids::round::FACES
                    .map(|sides| sides.map(|side| at.rotation * side)),
                radius,
                cell,
            },
        };
        let recipe = shown.recipe?;
        let look = Look {
            stuff: layer.substance.stuff(),
            cubes: layer.look == LooseLook::Cubes,
        };
        // A box has nothing beyond it.
        let (weather, cover) = match recipe.bounds {
            Some(_) => (None, 0),
            None => {
                let (weather, cover) = shown.climate(&place, recipe.cover);
                (weather, sample(&recipe.substance, 0, cover).lies)
            }
        };
        Some(Arc::new(Layer {
            id: shown.id,
            look,
            ground,
            cover,
            weather,
            around: shown.around.clone(),
            space: space_of(world, object),
        }))
    };
    let layers: Vec<Arc<Layer>> = layers(world).into_iter().filter_map(shown).collect();
    (!layers.is_empty()).then(|| Arc::new(layers) as Arc<dyn std::any::Any + Send + Sync>)
}
