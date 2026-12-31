//! What trod on the ground, in the scene, so that a saved game and a server
//! that keeps its world have it with everything else.
//!
//! Before the game is saved ([`before_save`]) the marks go into objects of
//! their own under the layer's object, one for each region of 16 x 16 tiles,
//! so that only regions that changed are written again. A layer that comes into
//! play begins with those that are its own ([`found`]). Tiles are shared, not
//! copied, and turned into bytes when the component is written, beside the
//! game.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use engine_class_derive::{engine_class, world_component};
use loose_ground_sim::{Tile, TileKey};
use pulsar_scene_model::attachments::{self, NewInstance};
use pulsar_scene_model::world_ext::{SceneWorldExt, SpawnObject};
use pulsar_scenedb::{Entity, World};
use pulsar_world_registry::{
    ComponentPayload, SessionScope, WorldComponentClass, attach_component,
};
use serde::{Deserialize, Serialize};

use crate::component::{LooseGroundComponent, LooseSubstance};
use crate::marks::{Marks, Tiles};

/// Tiles along a region: 25.6 m.
const REGION: i32 = 16;
/// The first byte of what is encoded: a later layout has another.
const LAYOUT: u8 = 1;

/// Part of what a saved game knows of the marks in a layer. The plugin makes,
/// writes and removes these; no level has one.
#[engine_class(
    category = "Environment",
    default,
    clone,
    debug,
    serialize,
    deserialize
)]
#[serde(default)]
pub struct LooseGroundMarksComponent {
    pub(crate) kept: Kept,
}

#[world_component]
impl LooseGroundMarksComponent {}

/// What must be as it was for marks to be right: what lies there, how much of
/// it, and how many cells go round (0: level ground).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Stamp {
    pub substance: LooseSubstance,
    pub cover: [u16; 3],
    pub round: u64,
}

/// Which layer: its object, and how many layers that object has before it. A
/// level need not say its components' own ids.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
struct Layer {
    object: String,
    nth: usize,
}

impl Layer {
    fn of(world: &World, instance: Entity) -> Option<Self> {
        let object = attachments::owner_of(world, instance)?;
        let all = attachments::instances(world, object).into_iter();
        let before = all.take_while(|other| *other != instance);
        Some(Self {
            object: world.stable_id_of(object)?.to_string(),
            nth: before
                .filter(|other| world.get::<LooseGroundComponent>(*other).is_some())
                .count(),
        })
    }
}

/// A region of a layer.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Part {
    layer: Layer,
    face: u8,
    at: [i32; 2],
}

/// The marks in a region, to be shared and not changed.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(into = "Packed", from = "Packed")]
pub(crate) struct Kept(Arc<Region>);

#[derive(Default)]
struct Region {
    part: Part,
    stamp: Stamp,
    tiles: Tiles,
}

impl fmt::Debug for Kept {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Kept")
            .field("part", &self.0.part)
            .field("stamp", &self.0.stamp)
            .field("tiles", &self.0.tiles.len())
            .finish()
    }
}

impl Kept {
    pub fn is_right_for(&self, stamp: &Stamp) -> bool {
        self.0.stamp == *stamp
    }

    pub fn tiles(&self) -> impl Iterator<Item = (TileKey, &Arc<Tile>)> {
        self.0.tiles.iter().map(|(key, tile)| (*key, tile))
    }

    fn is(&self, stamp: &Stamp, tiles: &Tiles) -> bool {
        self.0.stamp == *stamp
            && self.0.tiles.len() == tiles.len()
            && (self.0.tiles.iter().zip(tiles))
                .all(|((a, was), (b, is))| a == b && Arc::ptr_eq(was, is))
    }
}

/// A [`Kept`] as it is written.
#[derive(Clone, Serialize, Deserialize)]
struct Packed {
    #[serde(flatten)]
    layer: Layer,
    #[serde(flatten)]
    stamp: Stamp,
    face: u8,
    at: [i32; 2],
    /// Each tile's place in the region, and the tile as `loose_ground_sim`
    /// writes it, in base64.
    data: String,
}

impl From<Kept> for Packed {
    fn from(Kept(region): Kept) -> Self {
        let mut data = vec![LAYOUT];
        for (key, tile) in &region.tiles {
            data.extend(key.at.map(|at| at.rem_euclid(REGION) as u8));
            tile.write(&mut data);
        }
        let Part { layer, face, at } = region.part.clone();
        Self {
            layer,
            stamp: region.stamp,
            face,
            at,
            data: BASE64_STANDARD.encode(data),
        }
    }
}

impl From<Packed> for Kept {
    fn from(packed: Packed) -> Self {
        let tiles = packed.tiles().unwrap_or_else(|| {
            tracing::error!("saved marks can not be read: nobody trod there");
            Tiles::new()
        });
        let part = Part {
            layer: packed.layer,
            face: packed.face,
            at: packed.at,
        };
        Self(Arc::new(Region {
            part,
            stamp: packed.stamp,
            tiles,
        }))
    }
}

impl Packed {
    fn tiles(&self) -> Option<Tiles> {
        let data = BASE64_STANDARD.decode(&self.data).ok()?;
        let (&layout, mut from) = data.split_first()?;
        if layout != LAYOUT || self.face > 5 {
            return None;
        }
        let mut tiles = Tiles::new();
        while let Some((on, rest)) = from.split_first_chunk::<2>() {
            from = rest;
            let mut at = [0; 2];
            for n in 0..2 {
                let on = i32::from(on[n]);
                at[n] = self.at[n].checked_mul(REGION)?.checked_add(on)?;
                if on >= REGION {
                    return None;
                }
            }
            let key = TileKey {
                face: self.face,
                at,
            };
            tiles.insert(key, Arc::new(Tile::read(&mut from)?));
        }
        from.is_empty().then_some(tiles)
    }
}

/// The scene's objects of these, each with its component's instance.
fn objects(world: &World) -> BTreeMap<Part, (Entity, Kept)> {
    world
        .query::<&LooseGroundMarksComponent>()
        .map(|(instance, marks)| (marks.kept.0.part.clone(), (instance, marks.kept.clone())))
        .collect()
}

/// What a saved game has of the marks in the layer that is `instance`.
pub(crate) fn found(world: &World, instance: Entity) -> Vec<Kept> {
    let layer = Layer::of(world, instance);
    let all = world.query::<&LooseGroundMarksComponent>();
    all.map(|(_, marks)| &marks.kept)
        .filter(|kept| Some(&kept.0.part.layer) == layer.as_ref())
        .cloned()
        .collect()
}

/// The game is about to be saved: the marks go into the scene, where the save
/// finds them.
pub fn before_save(world: &mut World, _scope: &mut SessionScope) {
    profiling::profile_scope!("LooseGround::BeforeSave");
    let there = objects(world);
    // A layer that has not begun, or is off, is left as it was saved.
    let mut silent: BTreeSet<Layer> = world
        .query::<&LooseGroundComponent>()
        .filter_map(|(instance, _)| Layer::of(world, instance))
        .collect();
    let mut now: BTreeMap<Part, (Entity, Stamp, Tiles)> = BTreeMap::new();
    for (instance, marks) in world.query::<&Marks>() {
        let (Some(layer), Some(stamp)) = (Layer::of(world, instance), marks.stamp()) else {
            continue;
        };
        silent.remove(&layer);
        for (key, tile) in marks.all() {
            let part = Part {
                layer: layer.clone(),
                face: key.face,
                at: key.at.map(|at| at.div_euclid(REGION)),
            };
            let region = now.entry(part);
            let (.., tiles) = region.or_insert_with(|| (instance, stamp, Tiles::new()));
            tiles.insert(key, tile);
        }
    }
    for (part, (instance, _)) in &there {
        if !now.contains_key(part)
            && !silent.contains(&part.layer)
            && let Some(object) = attachments::owner_of(world, *instance)
        {
            world.despawn_tree(object);
        }
    }
    for (part, (layer, stamp, tiles)) in now {
        let old = there.get(&part);
        if old.is_some_and(|(_, old)| old.is(&stamp, &tiles)) {
            continue;
        }
        let kept = Kept(Arc::new(Region { part, stamp, tiles }));
        match old {
            Some((instance, _)) => {
                world.insert(*instance, LooseGroundMarksComponent { kept });
            }
            None => add(world, layer, kept),
        }
    }
}

/// Adds an object with `kept` under that of the layer.
fn add(world: &mut World, layer: Entity, kept: Kept) {
    let Part {
        layer: of,
        face,
        at,
    } = &kept.0.part;
    let ([x, y], Layer { object, nth }) = (at, of);
    let object = SpawnObject {
        stable_id: Some(format!("{object}.loose-ground.{nth}.{face}.{x}.{y}")),
        parent: attachments::owner_of(world, layer),
        ..SpawnObject::new(format!("Loose ground marks {face}: {x}, {y}"))
    };
    let object = match world.spawn_object(object) {
        Ok(object) => object,
        Err(error) => return tracing::error!("marks on the ground are not saved: {error}"),
    };
    let class = NewInstance::new(LooseGroundMarksComponent::REGISTRATION.class_name);
    let payload = ComponentPayload::Value(Box::new(LooseGroundMarksComponent { kept }));
    if let Err(error) = attach_component(world, object, class, payload) {
        world.despawn_tree(object);
        tracing::error!("marks on the ground are not saved: {error}");
    }
}
