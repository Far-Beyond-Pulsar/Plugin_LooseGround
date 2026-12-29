//! Feet and wheels on loose ground, driven as a game drives it, on ground that
//! this file registers the way a terrain plugin does.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use glam::{DQuat, DVec3, EulerRot, Vec3};
use loose_ground_component::place::Place;
use loose_ground_component::{LooseGroundComponent, LooseSubstance, Marks};
// Links the plugin's descriptor and `build`.
use loose_ground_plugin as _;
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
use pulsar_treads::{Kind, Tread};
use pulsar_world_registry::ComponentRuntimeState;
use pulsar_world_registry::systems::SystemContext;

const EARTH: f64 = 6_371_000.0;

/// Level ground, or a planet, with a hole of 30 cm that may be dug.
struct Ground {
    ball: Option<Placement>,
    dug: Mutex<(Option<DVec3>, ChangeLog)>,
    /// A roof over x > 100, 3 m up.
    roof: bool,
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

    fn changes(&self, _: u64, _: &mut Vec<Region>) -> u64 {
        assert!(self.ball.is_none(), "a planet is asked for its own frame's");
        self.dug.lock().unwrap().1.since(1, &mut Vec::new())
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
        let mut world = World::new();
        let object = world.spawn_object(SpawnObject::new("ground")).unwrap();
        let ground = Arc::new(Ground {
            ball,
            dug: Mutex::default(),
            roof,
        });
        world.insert(object, GroundHere(ground.clone()));
        let layer = pulsar_world_registry::attach_value(&mut world, object, layer).unwrap();
        let who = world.spawn();
        let mut level = Self {
            world,
            hub: EventHub::new(),
            state: ComponentRuntimeState::default(),
            layer,
            who,
            ground,
        };
        level.frame();
        level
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
    assert_eq!(level.marks().tiles().count(), 0, "nobody trod there");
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
        (at(0.9, 0.8) - print.depth).abs() < 0.03,
        "{}",
        at(0.9, 0.8)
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
