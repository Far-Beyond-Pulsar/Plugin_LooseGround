//! Feet and wheels on loose ground, driven as a game drives it, on ground that
//! this file registers the way a terrain plugin does.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use glam::{DQuat, DVec3, EulerRot, Vec3};
use loose_ground_component::place::Place;
use loose_ground_component::{
    LooseGroundComponent, LooseGroundMarksComponent, LooseSubstance, Marks, kept,
};
// Links the plugin's descriptor and `build`.
use loose_ground_plugin as _;
use pulsar_air::weather::{Weather, WeatherRegistration};
use pulsar_events::EventHub;
use pulsar_scene_model::SpawnObject;
use pulsar_scene_model::attachments;
use pulsar_scene_model::world_ext::SceneWorldExt;
use pulsar_scenedb::{Entity, World};
use pulsar_solids::round::{Ball, RoundArea};
use pulsar_solids::{
    ChangeLog, ColumnArea, Owner, PlacedSource, Placement, Region, SolidColumns, SolidSource,
    SolidsRegistration,
};
use pulsar_treads::soft::{Foot, SoftGrounds};
use pulsar_treads::{Kind, Tread};
use pulsar_world_registry::ComponentRuntimeState;
use pulsar_world_registry::attach_value;
use pulsar_world_registry::systems::SystemContext;

const EARTH: f64 = 6_371_000.0;

/// Level ground, or a planet, with a hole of 30 cm that may be dug.
struct Ground {
    ball: Option<Placement>,
    dug: Mutex<(Option<DVec3>, ChangeLog)>,
    /// A roof over x > 100, 3 m up.
    roof: bool,
    /// The next job that asks for the ground panics.
    breaks: AtomicBool,
}

impl Ground {
    fn height(&self, at: DVec3) -> f64 {
        let hole = self.dug.lock().unwrap().0;
        if hole.is_some_and(|hole| hole.distance(at) < 0.6) {
            -0.3
        } else {
            0.0
        }
    }

    fn dig(&self, at: DVec3) {
        let (hole, changes) = &mut *self.dug.lock().unwrap();
        *hole = Some(at);
        changes.push(Region::around(at, DVec3::splat(0.6)));
    }
}

impl SolidSource for Ground {
    fn columns(&self, area: &ColumnArea, out: &mut SolidColumns) -> bool {
        if self.breaks.swap(false, Ordering::Relaxed) {
            panic!("the ground breaks");
        }
        for (column, [x, z]) in area.centres() {
            out.add(
                column,
                f64::NEG_INFINITY,
                self.height(DVec3::new(x, 0.0, z)),
            );
            if self.roof && x > 100.0 {
                out.add(column, 3.0, 3.2);
            }
        }
        true
    }

    fn ball(&self) -> Option<Ball> {
        self.ball.map(|_| Ball { radius: EARTH })
    }

    fn frame(&self) -> Option<Placement> {
        self.ball
    }

    fn round_columns(&self, area: &RoundArea, out: &mut SolidColumns) -> bool {
        for (column, on) in area.centres() {
            out.add(column, 0.0, EARTH + self.height(on.up() * EARTH));
        }
        true
    }

    fn changes(&self, cursor: u64, out: &mut Vec<Region>) -> u64 {
        assert!(self.ball.is_none(), "a planet is asked for its own frame's");
        self.dug.lock().unwrap().1.since(cursor, out)
    }

    fn block_changes(&self, cursor: u64, out: &mut Vec<Region>) -> u64 {
        self.dug.lock().unwrap().1.since(cursor, out)
    }
}

struct GroundHere(Arc<Ground>);

inventory::submit! {
    SolidsRegistration {
        origin: env!("CARGO_PKG_NAME"),
        name: "test.ground",
        sources: |world, out| {
            out.extend(world.query::<&GroundHere>().map(|(object, ground)| PlacedSource {
                id: object.bits(),
                of: Some(Owner { object, component: object }),
                source: ground.0.clone(),
            }));
        },
    }
}

/// The weather that a test makes.
struct SkyHere(Weather);

inventory::submit! {
    WeatherRegistration {
        origin: env!("CARGO_PKG_NAME"),
        name: "test.sky",
        at: |world, places, into| {
            let sky = world.query::<&SkyHere>().next().map(|(_, sky)| sky.0);
            into.extend(places.iter().map(|place| sky.map(|sky| Weather {
                day_warmth: sky.day_warmth - 0.0065 * place.y as f32,
                warmth: sky.warmth - 0.0065 * place.y as f32,
                ..sky
            })));
        },
    }
}

struct Level {
    world: World,
    hub: EventHub,
    state: ComponentRuntimeState,
    layer: Entity,
    who: Entity,
    ground: Arc<Ground>,
}

impl Level {
    fn new(layer: LooseGroundComponent, ball: Option<Placement>, roof: bool) -> Self {
        let mut level = Self::empty(layer, ball, roof);
        level.frame();
        level
    }

    /// Before its first frame.
    fn empty(layer: LooseGroundComponent, ball: Option<Placement>, roof: bool) -> Self {
        let mut world = World::new();
        let object = world
            .spawn_object(SpawnObject::new("ground").with_id("ground"))
            .unwrap();
        let ground = Arc::new(Ground {
            ball,
            dug: Mutex::default(),
            roof,
            breaks: AtomicBool::new(false),
        });
        world.insert(object, GroundHere(ground.clone()));
        let layer = attach_value(&mut world, object, layer).unwrap();
        let who = world.spawn();
        Self {
            world,
            hub: EventHub::new(),
            state: ComponentRuntimeState::default(),
            layer,
            who,
            ground,
        }
    }

    fn frame(&mut self) {
        loose_ground_component::marks::update(&mut SystemContext {
            world: &mut self.world,
            events: &self.hub,
            delta_seconds: 1.0 / 60.0,
            runtime: &mut self.state,
        });
    }

    /// Until the ground lies still.
    fn rest(&mut self) {
        let start = Instant::now();
        loop {
            self.frame();
            if self.marks().rests() {
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "it comes to rest"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// The weather is `weather` from now on.
    fn weather(&mut self, weather: Weather) {
        self.world.insert(self.who, SkyHere(weather));
        self.frame();
    }

    /// `days` of it, of which each second of the game is an hour. Then somebody comes by: until
    /// then marks wait for the weather.
    fn days(&mut self, days: f32) {
        for _ in 0..(days * 24.0 * 60.0) as u32 {
            self.frame();
        }
        self.foot(BY, Vec3::Y, Vec3::X);
        self.rest();
    }

    fn marks(&self) -> &Marks {
        self.world
            .get::<Marks>(self.layer)
            .expect("a layer has marks")
    }

    fn foot(&mut self, at: DVec3, up: Vec3, forward: Vec3) {
        let tread = Tread {
            who: self.who,
            part: 0,
            kind: Kind::Foot,
            at,
            went: Vec3::ZERO,
            up,
            forward,
            size: [0.28, 0.1],
            load: 785.0,
            slides: Vec3::ZERO,
            speed: 1.4,
            lands: false,
        };
        pulsar_treads::press(&mut self.world, [tread]);
    }
}

fn snow() -> LooseGroundComponent {
    LooseGroundComponent {
        depth: 0.3,
        ..LooseGroundComponent::default()
    }
}

#[test]
fn a_foot_leaves_a_print_and_nothing_else_changes() {
    let mut level = Level::new(snow(), None, false);
    for _ in 0..5 {
        level.frame();
    }
    assert_eq!(level.marks().count(), 0, "nobody trod there");
    level.foot(DVec3::new(0.8, 0.0, 0.8), Vec3::Y, Vec3::X);
    level.rest();
    let print = level.marks().at(DVec3::new(0.8, 0.0, 0.8)).unwrap();
    let beside = level.marks().at(DVec3::new(0.8, 0.0, 1.4)).unwrap();
    assert!((beside.depth - 0.3).abs() < 0.002, "{beside:?}");
    assert!((0.03..0.2).contains(&print.depth), "{print:?}");
    assert!(print.firmness > 0.3, "it is packed: {print:?}");
    // Along the foot it is as low, across it the snow stands.
    let at = |x: f64, z: f64| level.marks().at(DVec3::new(x, 0.0, z)).unwrap().depth;
    assert!(
        (at(0.87, 0.8) - print.depth).abs() < 0.03,
        "{}",
        at(0.87, 0.8)
    );
    assert!(at(0.8, 0.95) > 0.25, "{}", at(0.8, 0.95));
    // A reader is told of the tile, once.
    let mut changed = Vec::new();
    let cursor = level.marks().changes(0, &mut changed);
    assert!(!changed.is_empty());
    changed.clear();
    level.marks().changes(cursor, &mut changed);
    assert!(changed.is_empty(), "{changed:?}");
}

/// The same print, on the side of a planet that is far away and turned: as deep
/// and as long.
/// A pool whose jobs may panic, as the engine's may.
fn pool() -> rayon::ThreadPool {
    let pool = rayon::ThreadPoolBuilder::new().panic_handler(|_| {});
    pool.num_threads(2).build().unwrap()
}

#[test]
fn after_a_run_that_panicked_old_prints_are_there_and_new_ones_come() {
    pool().install(|| {
        let mut level = Level::new(snow(), None, false);
        let [first, lost, last] = [0.8, 40.8, 80.8].map(|x| DVec3::new(x, 0.0, 0.8));
        level.foot(first, Vec3::Y, Vec3::X);
        level.rest();
        let print = level.marks().at(first).unwrap();
        level.ground.breaks.store(true, Ordering::Relaxed);
        level.foot(lost, Vec3::Y, Vec3::X);
        level.rest();
        let broke = !level.ground.breaks.load(Ordering::Relaxed);
        assert!(broke, "a run panicked");
        level.foot(last, Vec3::Y, Vec3::X);
        level.rest();
        assert_eq!(level.marks().at(first), Some(print));
        let new = level.marks().at(last).expect("there is a new print");
        assert!((0.03..0.2).contains(&new.depth), "{new:?}");
    });
}

#[test]
fn a_planet_keeps_prints_all_the_way_round() {
    let at = Placement {
        position: DVec3::new(3.0e7, -2.0e7, 5.0e6),
        rotation: DQuat::from_euler(EulerRot::XYZ, 0.4, 1.0, -0.2),
    };
    let mut flat = Level::new(snow(), None, false);
    flat.foot(DVec3::new(0.8, 0.0, 0.8), Vec3::Y, Vec3::X);
    flat.rest();
    let flat = flat.marks().at(DVec3::new(0.8, 0.0, 0.8)).unwrap().depth;
    let ways = [
        DVec3::NEG_Y,
        DVec3::new(1.0, 0.6, -0.7),
        DVec3::new(0.9, 0.99, 0.95),
    ];
    for way in ways {
        let mut level = Level::new(snow(), Some(at), false);
        let up = (at.rotation * way).normalize();
        let forward = up.any_orthonormal_vector();
        let place = at.position + up * EARTH;
        level.foot(place, up.as_vec3(), forward.as_vec3());
        level.rest();
        let marks = level.marks();
        assert!(matches!(marks.place(), Some(Place::Round { .. })));
        let depth = |along: f64| marks.at(place + forward * along).map(|lies| lies.depth);
        let print = depth(0.0).unwrap();
        // A foot of 11 cells or 15 across is not the same number of whole cells.
        assert!((print - flat).abs() < 0.04, "{way}: {print} and {flat}");
        assert!(
            (depth(0.1).unwrap() - print).abs() < 0.03,
            "{way}: its toes too"
        );
        assert!(depth(0.3).unwrap() > 0.25, "{way}: not beyond them");
    }
}

/// Who walks there is told how far it will sink: far in fresh snow, hardly in a print, and not at
/// all where no snow is.
#[test]
fn walkers_are_told_how_far_they_sink() {
    let layer = LooseGroundComponent {
        bounded: true,
        size: [20.0; 3],
        ..snow()
    };
    let mut level = Level::new(layer, None, false);
    let print = DVec3::splat(0.8).with_y(0.0);
    let soft = |level: &Level, place: DVec3| {
        let foot = Foot {
            place,
            normal: Vec3::Y,
            pascals: 35_000.0,
        };
        SoftGrounds::of(&level.world).at(&foot, &|| true)
    };
    let sinks = |level: &Level, at: DVec3| soft(level, at).map(|soft| soft.sinks);
    assert_eq!(sinks(&level, print), None, "nobody trod there yet");
    level.foot(print, Vec3::Y, Vec3::X);
    level.rest();
    let fresh = sinks(&level, print + DVec3::Z * 0.6).unwrap();
    let trodden = sinks(&level, print).unwrap();
    assert!((0.1..0.3).contains(&fresh), "{fresh}");
    assert!(trodden < fresh * 0.2, "{trodden} and {fresh}");
    let snow = soft(&level, print + DVec3::Z * 0.6).unwrap();
    assert!(snow.surface == "snow" && snow.grip < 0.4, "{snow:?}");
    assert_eq!(
        sinks(&level, print + DVec3::Y * 2.0),
        Some(0.0),
        "on a bridge"
    );
    assert_eq!(sinks(&level, DVec3::X * 30.0), Some(0.0), "past the edge");
}

/// What a save has of the marks: each object's component as it is written.
fn saved(level: &mut Level) -> Vec<(u64, String)> {
    kept::before_save(&mut level.world, level.state.scope_mut());
    let kept = level.world.query::<&LooseGroundMarksComponent>();
    let mut kept: Vec<_> = kept
        .map(|(instance, marks)| (instance.bits(), serde_json::to_string(marks).unwrap()))
        .collect();
    kept.sort();
    kept
}

/// The same level with what a save has, for the layer it is of.
fn loaded(layer: LooseGroundComponent, ball: Option<Placement>, save: &[(u64, String)]) -> Level {
    let mut level = Level::empty(layer, ball, false);
    for (_, written) in save {
        let object = SpawnObject::new("marks");
        let object = level.world.spawn_object(object).unwrap();
        let marks: LooseGroundMarksComponent = serde_json::from_str(written).unwrap();
        attach_value(&mut level.world, object, marks).unwrap();
    }
    level.rest();
    level
}

/// A walk is where it was in a saved game, on level ground and on a planet. Only what changed is
/// written again, and marks in something else are not taken over.
#[test]
fn a_saved_game_has_the_tracks() {
    let planet = Placement {
        position: DVec3::new(3.0e7, -2.0e7, 5.0e6),
        rotation: DQuat::from_euler(EulerRot::XYZ, 0.4, 1.0, -0.2),
    };
    for ball in [None, Some(planet)] {
        let (from, up, ahead) = match ball {
            None => (DVec3::ZERO, DVec3::Y, DVec3::X),
            Some(at) => {
                let up = (at.rotation * DVec3::new(0.3, 1.0, 0.2)).normalize();
                (at.position + up * EARTH, up, up.any_orthonormal_vector())
            }
        };
        let step = |n: u32| from + ahead * (0.4 + 0.75 * f64::from(n));
        let mut level = Level::new(snow(), ball, false);
        assert!(saved(&mut level).is_empty(), "nobody trod there");
        for n in 0..40 {
            level.foot(step(n), up.as_vec3(), ahead.as_vec3());
        }
        level.rest();
        let save = saved(&mut level);
        assert!(save.len() >= 2, "30 m are more than one region");
        assert!(save == saved(&mut level), "nothing moved since");
        level.foot(
            step(0) + up.cross(ahead) * 0.4,
            up.as_vec3(),
            ahead.as_vec3(),
        );
        level.rest();
        let later = saved(&mut level);
        let same = |one: &&(u64, String)| save.contains(one);
        assert_eq!(later.iter().filter(same).count(), save.len() - 1);

        let mut again = loaded(snow(), ball, &later);
        assert_eq!(again.marks().count(), level.marks().count());
        for n in 0..400 {
            let place = from + ahead * (0.1 * f64::from(n));
            assert_eq!(again.marks().at(place), level.marks().at(place), "{n}");
        }
        assert_eq!(saved(&mut again).len(), later.len(), "and is saved again");

        let mud = LooseGroundComponent {
            substance: LooseSubstance::Mud,
            ..snow()
        };
        let other = loaded(mud, ball, &later);
        assert_eq!(other.marks().count(), 0, "prints in snow are none in mud");
    }
}

/// Who is under a roof does not tread on what lies on it.
#[test]
fn nothing_lies_under_a_roof() {
    let mut level = Level::new(snow(), None, true);
    level.foot(DVec3::new(110.4, 0.0, 0.8), Vec3::Y, Vec3::X);
    level.rest();
    let on = |level: &Level| level.marks().at(DVec3::new(110.4, 3.2, 0.8));
    assert_eq!(on(&level), None, "no mark is left up there");
    level.foot(DVec3::new(110.4, 3.2, 0.8), Vec3::Y, Vec3::X);
    level.rest();
    assert!(on(&level).unwrap().depth < 0.2, "{:?}", on(&level));
}

/// What a wheel rolled over is a rut without gaps.
#[test]
fn a_wheel_leaves_a_rut() {
    let mud = LooseGroundComponent {
        substance: LooseSubstance::Mud,
        depth: 0.15,
        wetness: 0.8,
        ..LooseGroundComponent::default()
    };
    let mut level = Level::new(mud, None, false);
    let wheel = Tread {
        who: level.who,
        part: 0,
        kind: Kind::Wheel,
        at: DVec3::new(4.0, 0.0, 0.8),
        went: Vec3::X * 3.0,
        up: Vec3::Y,
        forward: Vec3::X,
        size: [0.2, 0.2],
        load: 4_000.0,
        slides: Vec3::ZERO,
        speed: 10.0,
        lands: false,
    };
    pulsar_treads::press(&mut level.world, [wheel]);
    level.rest();
    for step in 0..28 {
        let at = DVec3::new(1.2 + f64::from(step) * 0.1, 0.0, 0.8);
        let lies = level.marks().at(at).unwrap();
        assert!(lies.depth < 0.13, "{at}: {lies:?}");
    }
    let edge = level.marks().at(DVec3::new(2.5, 0.0, 0.93)).unwrap();
    assert!(edge.depth > 0.15, "the mud is beside it: {edge:?}");
}

/// Where the ground is dug away, what lay on it is lower.
#[test]
fn it_goes_down_with_the_ground() {
    let at = Placement::default();
    let mut level = Level::new(snow(), Some(at), false);
    let place = DVec3::Y * EARTH;
    level.foot(place + DVec3::X * 0.5, Vec3::Y, Vec3::X);
    level.rest();
    let spot = level.marks().place().unwrap().spot(place);
    let ground = |level: &Level| {
        let cell = spot.place.map(|p| p.div_euclid(256) as i32);
        let key = loose_ground_component::place::tile_of(spot.face, cell);
        level.marks().tile(key.0).unwrap().ground[key.1]
    };
    assert_eq!(ground(&level), 0);
    level.ground.dig(place);
    level.rest();
    assert_eq!(ground(&level), -300 * 64);
}

/// It lies only in its box, and goes when its component does.
#[test]
fn it_ends_at_its_box() {
    let layer = LooseGroundComponent {
        bounded: true,
        size: [10.0, 4.0, 10.0],
        ..snow()
    };
    let mut level = Level::new(layer, None, false);
    level.foot(DVec3::new(4.9, 0.0, 0.8), Vec3::Y, Vec3::X);
    level.rest();
    let depth = |x: f64| level.marks().at(DVec3::new(x, 0.0, 1.4)).unwrap().depth;
    assert!((depth(4.0) - 0.3).abs() < 0.002);
    assert_eq!(depth(5.2), 0.0);
    attachments::set_enabled(&mut level.world, level.layer, false);
    level.frame();
    assert!(level.world.get::<Marks>(level.layer).is_none());
}

/// Who looks at the ground is told of it all around, as it lies; a print
/// changes the patches it is in, and digging those over the hole.
#[test]
fn who_looks_sees_what_lies_there() {
    use helio_loose_ground_api::{Eye, Layer, Patches, QUADS, SAMPLES, UNIT, wanted};
    use loose_ground_component::shown;

    let planet = Placement {
        position: DVec3::new(-3.0e7, 9.0e6, 4.0e7),
        rotation: DQuat::from_euler(EulerRot::XYZ, 0.4, 1.9, -0.8),
    };
    let away = DVec3::new(0.3, 0.8, -0.45).normalize();
    for ball in [None, Some(planet)] {
        let mut level = Level::new(snow(), ball, false);
        let (at, up) = match ball {
            None => (DVec3::new(7.3, 0.0, -4.1), DVec3::Y),
            Some(planet) => (planet.to_world(away * EARTH), planet.rotation * away),
        };
        let layers = |world: &World| -> Vec<Arc<Layer>> {
            let told = shown::publish(world, &mut Vec::new()).expect("a layer is told of");
            Vec::clone(told.downcast_ref().expect("layers"))
        };
        shown::update(&mut level.world);
        let around = layers(&level.world)[0].around.clone();
        let eye = Eye {
            at: at + up * 1.7,
            levels: 5,
            reach: 2,
        };
        let told = |level: &mut Level| -> Arc<Patches> {
            let start = Instant::now();
            loop {
                around.look(1, eye);
                shown::update(&mut level.world);
                if !shown::settling(&level.world) {
                    return around.patches();
                }
                assert!(start.elapsed() < Duration::from_secs(60), "it is all told");
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        let place = match ball {
            None => Place::Flat,
            Some(planet) => Place::round(planet, EARTH),
        };
        let spot = place.spot(at);
        let cell = spot.place.map(|p| p.div_euclid(256));
        let before = told(&mut level);
        for key in wanted(spot.face, cell, &eye) {
            let patch = before
                .get(&key)
                .unwrap_or_else(|| panic!("{key:?} is there"));
            for sample in patch.iter() {
                let top = f64::from(sample.top) * UNIT;
                assert!((top - 0.3).abs() < 1e-3, "{key:?}: {top} m");
            }
        }

        let forward = up.any_orthonormal_vector().as_vec3();
        level.foot(at, up.as_vec3(), forward);
        level.rest();
        let trodden = told(&mut level);
        let own = |level: u8| [0, 1].map(|n| (cell[n] >> level).div_euclid(QUADS as i64) as i32);
        for (key, patch) in trodden.iter() {
            let on = key.face == spot.face && key.at == own(key.level) && key.level <= 3;
            let far = (0..2).any(|n| (key.at[n] - own(key.level)[n]).abs() > 1);
            let same = Arc::ptr_eq(patch, &before[key]);
            assert!(!(on && same), "{key:?} has the print");
            assert!(same || !far, "{key:?} was told again for nothing");
            if on && key.level == 0 {
                let [x, y] = [0, 1].map(|n| cell[n].rem_euclid(QUADS as i64) as usize + 1);
                let top = f64::from(patch[y * SAMPLES + x].top) * UNIT;
                assert!(top < 0.2, "it is trodden down to {top} m");
            }
        }

        let hole = at + DVec3::from(forward) * 1.5;
        let local = ball.map_or(hole, |planet| planet.to_local(hole));
        level.ground.dig(local);
        level.rest();
        let dug = told(&mut level);
        let spot = place.spot(hole);
        let cell = spot.place.map(|p| p.div_euclid(256));
        let key = helio_loose_ground_api::PatchKey {
            level: 0,
            face: spot.face,
            at: cell.map(|c| c.div_euclid(QUADS as i64) as i32),
        };
        let [x, y] = cell.map(|c| c.rem_euclid(QUADS as i64) as usize + 1);
        let top = f64::from(dug[&key][y * SAMPLES + x].top) * UNIT;
        assert!(top < 0.1, "it lies in the hole, not {top} m high");
    }
}

#[test]
fn what_a_panic_kept_from_being_shown_is_shown_after_it() {
    use helio_loose_ground_api::{Eye, Layer, Patches, wanted};
    use loose_ground_component::shown;

    let mut level = Level::new(snow(), None, false);
    shown::update(&mut level.world);
    let told = shown::publish(&level.world, &mut Vec::new()).expect("a layer is told of");
    let layers: &Vec<Arc<Layer>> = told.downcast_ref().expect("layers");
    let around = layers[0].around.clone();
    let at = DVec3::new(7.3, 0.0, -4.1);
    let eye = Eye {
        at: at + DVec3::Y * 1.7,
        levels: 3,
        reach: 1,
    };
    let told = |level: &mut Level| -> Arc<Patches> {
        let start = Instant::now();
        loop {
            around.look(1, eye);
            shown::update(&mut level.world);
            if !shown::settling(&level.world) {
                return around.patches();
            }
            let took = start.elapsed();
            assert!(took < Duration::from_secs(60), "it is all told");
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    pool().install(|| {
        level.ground.breaks.store(true, Ordering::Relaxed);
        let patches = told(&mut level);
        let broke = !level.ground.breaks.load(Ordering::Relaxed);
        assert!(broke, "a run panicked");
        let spot = Place::Flat.spot(at);
        let cell = spot.place.map(|p| p.div_euclid(256));
        for key in wanted(spot.face, cell, &eye) {
            assert!(patches.contains_key(&key), "{key:?} is there");
        }
    });
}

/// Cold, still and overcast, with the snow of a winter on the land.
fn winter() -> Weather {
    Weather {
        warmth: 265.0,
        day_warmth: 265.0,
        damp: 0.9,
        soaked: 0.4,
        lies: 30.0,
        runs: 3600.0,
        ..Weather::default()
    }
}

const AT: DVec3 = DVec3::new(0.8, 0.0, 0.8);
const BESIDE: DVec3 = DVec3::new(0.8, 0.0, 1.4);
/// Some tiles away.
const BY: DVec3 = DVec3::new(12.0, 0.0, 0.8);

/// As much lies as the weather left there. More of it falls on a print and
/// beside it, a storm fills the print, and in spring all of it is gone.
#[test]
fn snow_lies_as_the_weather_has_it() {
    let mut level = Level::empty(
        LooseGroundComponent {
            depth: 0.8,
            ..LooseGroundComponent::default()
        },
        None,
        false,
    );
    level.weather(winter());
    level.foot(AT, Vec3::Y, Vec3::X);
    level.rest();
    let depth = |level: &Level, at| level.marks().at(at).map(|lies| lies.depth);
    let fresh = depth(&level, BESIDE).expect("a tile");
    // 30 kg/m² of fresh snow, of 100 kg/m³.
    assert!((0.25..0.35).contains(&fresh), "{fresh} m");
    let print = fresh - depth(&level, AT).unwrap();
    assert!(print > 0.1, "{print} m");

    // 10 kg/m² in half a day. The land has it too.
    level.weather(Weather {
        snow: 0.01 / 43_200.0,
        lies: 40.0,
        ..winter()
    });
    level.days(0.5);
    let more = depth(&level, BESIDE).expect("the print is still there");
    assert!(
        (0.07..0.13).contains(&(more - fresh)),
        "{fresh} m, then {more} m"
    );
    let left = more - depth(&level, AT).unwrap();
    assert!(left > 0.0 && left < print, "{print} m deep, then {left} m");

    level.weather(Weather {
        wind: Vec3::X * 15.0,
        lies: 40.0,
        ..winter()
    });
    level.days(0.5);
    assert_eq!(level.marks().at(AT), None, "the storm filled it");

    level.foot(AT, Vec3::Y, Vec3::X);
    level.rest();
    assert!(level.marks().at(AT).is_some());
    level.weather(Weather {
        warmth: 285.0,
        day_warmth: 285.0,
        lies: 0.0,
        ..winter()
    });
    level.days(3.0);
    let gone = depth(&level, BESIDE).unwrap_or(0.0);
    assert!(gone < 0.001, "{gone} m in spring");
}

/// A track dries, holds what goes over it, and is soft again after rain.
#[test]
fn mud_dries_and_rain_wets_it() {
    let mut level = Level::empty(
        LooseGroundComponent {
            substance: LooseSubstance::Mud,
            depth: 0.12,
            wetness: 0.6,
            ..LooseGroundComponent::default()
        },
        None,
        false,
    );
    let warm = Weather {
        warmth: 290.0,
        day_warmth: 290.0,
        damp: 0.5,
        soaked: 0.5,
        lies: 0.0,
        ..winter()
    };
    level.weather(warm);
    level.foot(AT, Vec3::Y, Vec3::X);
    level.rest();
    let at = |level: &Level| level.marks().at(AT).expect("a print");
    let wet = at(&level);
    assert!(wet.wetness > 0.5, "{wet:?}");
    let sunk = level.marks().at(BESIDE).unwrap().depth - wet.depth;
    assert!(sunk > 0.01, "{sunk} m");
    level.weather(Weather {
        damp: 0.2,
        soaked: 0.0,
        wind: Vec3::X * 4.0,
        ..warm
    });
    level.days(3.0);
    let dry = at(&level);
    assert!(dry.wetness < 0.05 && dry.firmness > 0.9, "{dry:?}");
    level.foot(AT, Vec3::Y, Vec3::X);
    level.rest();
    let held = at(&level);
    assert!((held.depth - dry.depth).abs() < 0.001, "{dry:?}, {held:?}");
    // 20 mm in half a day.
    level.weather(Weather {
        damp: 1.0,
        soaked: 0.8,
        rain: 0.02 / 43_200.0,
        ..warm
    });
    level.days(0.5);
    assert!(at(&level).wetness > 0.8, "{:?}", at(&level));
    assert!(at(&level).firmness < 0.9);
}

/// Blowing sand covers tracks, and does not when it is wet or the air is still.
#[test]
fn a_storm_covers_tracks_in_dry_sand() {
    for (wind, soaked, stays) in [(14.0, 0.0, false), (2.0, 0.0, true), (14.0, 0.9, true)] {
        let mut level = Level::empty(
            LooseGroundComponent {
                substance: LooseSubstance::Sand,
                depth: 0.3,
                ..LooseGroundComponent::default()
            },
            None,
            false,
        );
        level.weather(Weather {
            warmth: 290.0,
            day_warmth: 290.0,
            // Nothing dries.
            damp: 1.0,
            wind: Vec3::X * wind,
            soaked,
            lies: 0.0,
            ..winter()
        });
        level.foot(AT, Vec3::Y, Vec3::X);
        level.days(0.25);
        let is = level.marks().at(AT).is_some();
        assert_eq!(is, stays, "{wind} m/s, {soaked} wet");
    }
}

/// Who looks is told of the weather: snow on the heights, none below, and more
/// when it fell. A layer that does not follow it stays as it was.
#[test]
fn who_looks_sees_what_the_weather_left() {
    use helio_loose_ground_api::{Eye, Layer, UNIT, wanted};
    use loose_ground_component::shown;

    for follows_weather in [true, false] {
        let layer = LooseGroundComponent {
            depth: 0.5,
            follows_weather,
            ..LooseGroundComponent::default()
        };
        let mut level = Level::empty(layer, None, false);
        level.weather(winter());
        let told = |level: &mut Level| -> (Arc<Layer>, f64) {
            let eye = Eye {
                at: AT,
                levels: 3,
                reach: 2,
            };
            let start = Instant::now();
            loop {
                shown::update(&mut level.world);
                let layers = shown::publish(&level.world, &mut Vec::new()).expect("a layer");
                let layers: &Vec<Arc<Layer>> = layers.downcast_ref().expect("layers");
                layers[0].around.look(1, eye);
                level.frame();
                let patches = layers[0].around.patches();
                let first = wanted(0, [32, 32], &eye)[0];
                if let (Some(patch), false) = (patches.get(&first), shown::settling(&level.world)) {
                    // Since a while: the weather is asked for twice a second.
                    if start.elapsed() > Duration::from_millis(700) {
                        return (layers[0].clone(), f64::from(patch[500].top) * UNIT);
                    }
                }
                assert!(start.elapsed() < Duration::from_secs(60), "it is all told");
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        let (layer, top) = told(&mut level);
        if !follows_weather {
            assert!(layer.weather.is_none());
            assert!((top - 0.5).abs() < 0.001, "{top} m");
            continue;
        }
        assert!((top - 0.3).abs() < 0.03, "{top} m");
        let cover = f64::from(layer.cover & 0xffff) * UNIT;
        assert!((top - cover).abs() < 0.005, "{top} m, and {cover} m beyond");
        let weather = layer.weather.as_ref().expect("a weather");
        assert!((weather.lapse - 0.0065).abs() < 1e-4, "{}", weather.lapse);
        level.weather(Weather {
            lies: 5.0,
            runs: 0.0,
            ..winter()
        });
        let (_, less) = told(&mut level);
        assert!((less - 0.05).abs() < 0.01, "{less} m");
    }
}
