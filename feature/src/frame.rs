//! The layers of a frame on the graphics card: the patches of them all in one
//! pool, and where the eye is in each.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use glam::{DVec3, IVec2, Vec2, Vec3, Vec4};
use helio_core::upload::write_buffer;
use helio_core::{GpuCameraUniforms, PrepareContext};
use helio_loose_ground_api::weather::{Climate, Lands, Weathered, LANDS};
use helio_loose_ground_api::{Eye, Ground, Layer, Patch, PatchKey, Patches, QUADS, SAMPLES};

/// How far around the eye it is known, and how far it is a surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reach {
    /// Levels kept: the cover knows what is under a roof as far as these go.
    pub levels: u8,
    /// Levels drawn as a surface.
    pub near: u8,
    /// Patches each way.
    pub patches: u8,
}

impl Default for Reach {
    fn default() -> Self {
        Self {
            levels: 7,
            near: 4,
            patches: 4,
        }
    }
}

/// `LooseFace` of loose_ground_place.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct GpuFace {
    a: Vec4,
    b: Vec4,
    up: Vec4,
    eye_at: Vec2,
    part: Vec2,
    pub cell: IVec2,
    near: u32,
    _pad: u32,
}

/// `LooseLayer` of loose_ground_place.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct GpuLayer {
    pub faces: [GpuFace; 6],
    eye: Vec4,
    cell: f32,
    height: i32,
    height_part: f32,
    stuff: u32,
    cubes: u32,
    cover: u32,
    mask: u32,
    levels: u32,
    sink: Vec2,
    screen: Vec2,
    space: u32,
    lapse: f32,
    deep: f32,
    most: u32,
    around: Vec4,
    high: f32,
    _pad: [u32; 3],
}

/// `LooseDraw` of loose_ground_surface.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct GpuDraw {
    pub at: [i32; 2],
    pub level_face: u32,
    pub slot: u32,
}

/// 1/64 mm in a metre.
const UNITS: f64 = 1.0 / helio_loose_ground_api::UNIT;
/// No footprint is seen from higher, and 32 bits hold what is lower.
const HIGHEST: f64 = 30_000.0;

/// No ground at all is lower than this (`NOWHERE` of loose_ground_patches.wgsl).
const NOWHERE: i32 = i32::MIN / 16;

const PATCH_BYTES: u64 = (SAMPLES * SAMPLES * 8) as u64;
/// An entry of the table with no patch.
const EMPTY: [u32; 4] = [0, 0, 0, u32::MAX];

impl GpuLayer {
    /// The layer from `eye` (the world), which is at `near` in the frame. From
    /// higher than [`HIGHEST`] only its colour is seen, and no patch is asked
    /// for (`levels` is 0).
    pub fn of(layer: &Layer, eye: DVec3, near: Vec3, reach: Reach, screen: [u32; 2]) -> Self {
        let whole = |cells: f64| {
            let first = cells.floor();
            (first as i32, (cells - first) as f32)
        };
        let mut faces = [GpuFace::default(); 6];
        let mut put =
            |n: usize, sides: [DVec3; 3], tangents: [f64; 2], from: DVec3, cells: [f64; 2]| {
                let [up, a, b] = sides.map(|side| side.as_vec3());
                // A face on the other side has no place for the eye.
                let over = tangents.iter().all(|t| t.abs() < 20.0) && from.z >= 0.0;
                let [tangents, cells] = if over {
                    [tangents, cells]
                } else {
                    [[0.0; 2]; 2]
                };
                let [x, y] = cells.map(whole);
                faces[n] = GpuFace {
                    a: a.extend(tangents[0] as f32),
                    b: b.extend(tangents[1] as f32),
                    up: up.extend(from.z as f32),
                    eye_at: from.truncate().as_vec2(),
                    part: Vec2::new(x.1, y.1),
                    cell: IVec2::new(x.0, y.0),
                    near: u32::from(over),
                    _pad: 0,
                };
            };
        let (cell, far, height) = match layer.ground {
            Ground::Flat { cell } => {
                let cells = [eye.x / cell, eye.z / cell];
                put(
                    0,
                    [DVec3::Y, DVec3::X, DVec3::Z],
                    [0.0; 2],
                    DVec3::ZERO,
                    cells,
                );
                (cell, 0.0, eye.y)
            }
            Ground::Round {
                middle,
                faces: ways,
                radius,
                cell,
            } => {
                let local = eye - middle;
                for (n, sides) in ways.into_iter().enumerate() {
                    let [up, a, b] = sides.map(|side| side.dot(local));
                    let cells = [a.atan2(up) / cell, b.atan2(up) / cell];
                    let from = DVec3::new(a, b, up);
                    put(n, sides, [a / up, b / up], from, cells);
                }
                (cell, local.length(), local.length() - radius)
            }
        };
        let high = height as f32;
        let near_enough = height.abs() < HIGHEST;
        let (height, part) = whole(if near_enough { height * UNITS } else { 0.0 });
        let metres = match layer.ground {
            Ground::Flat { cell } => cell,
            Ground::Round { radius, cell, .. } => radius * cell,
        };
        // To the nearest side of the last level drawn as a surface.
        let end = f64::from(reach.patches.max(2) - 1) * QUADS as f64 * metres;
        let end = (end * f64::from(1u32 << (reach.near.max(1) - 1))) as f32;
        let weather = layer.weather.as_ref();
        let lands = weather.is_some_and(|weather| weather.lands.is_some());
        Self {
            faces,
            eye: near.extend(far as f32),
            cell: cell as f32,
            height,
            height_part: (f64::from(part) / UNITS) as f32,
            stuff: layer.look.stuff as u32,
            cubes: u32::from(layer.look.cubes),
            cover: layer.cover,
            mask: 0,
            levels: if near_enough { reach.levels.into() } else { 0 },
            sink: Vec2::new(end * 0.55, end * 0.95),
            screen: Vec2::new(screen[0] as f32, screen[1] as f32),
            space: layer.space,
            lapse: weather.map_or(0.0, |weather| weather.lapse),
            deep: weather.map_or(0.0, |weather| weather.deep),
            most: weather.map_or(0, |weather| weather.most),
            around: weather.map_or(Vec4::ZERO, |weather| {
                let near = weather.near;
                let lands = f32::from(u8::from(lands));
                Vec4::new(near.warmth, near.snow, near.soaked, lands)
            }),
            high,
            _pad: [0; 3],
        }
    }
}

/// The table's first place to look for a patch: `table_first` of
/// loose_ground_table.wgsl.
fn hash(level_face: u32, at: [i32; 2]) -> u32 {
    let pcg = |v: u32| {
        let s = v.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
        let w = ((s >> ((s >> 28) + 4)) ^ s).wrapping_mul(277_803_737);
        (w >> 22) ^ w
    };
    pcg((at[0] as u32).wrapping_add(pcg((at[1] as u32).wrapping_add(pcg(level_face)))))
}

fn level_face(key: PatchKey) -> u32 {
    u32::from(key.level) | u32::from(key.face) << 8
}

/// The table of patches for the cover. A patch further from its first place
/// than the shader looks (16) is left out: the next level's is taken.
fn table(slots: &BTreeMap<PatchKey, Held>, size: usize) -> Vec<[u32; 4]> {
    let mut table = vec![EMPTY; size];
    for (key, held) in slots {
        let which = level_face(*key);
        let first = hash(which, key.at) as usize;
        let free = (0..16).map(|n| (first + n) & (size - 1));
        if let Some(index) = free.into_iter().find(|index| table[*index] == EMPTY) {
            table[index] = [key.at[0] as u32, key.at[1] as u32, which, held.slot];
        }
    }
    table
}

struct Held {
    slot: u32,
    patch: Arc<Patch>,
    /// How high and low its tops are (1/64 mm).
    span: [i32; 2],
}

/// The next of the numbers that tell what was written from what was before.
fn next_version() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Ordering::Relaxed) + 1
}

/// The patches of every layer, one buffer of them: a surface that is lit as it
/// is drawn has no room for one of each layer.
struct Pool {
    samples: wgpu::Buffer,
    /// The highest top of each patch, for the rays.
    tops: wgpu::Buffer,
    room: u32,
    free: Vec<u32>,
}

impl Pool {
    /// Patches it has room for at first.
    const FIRST: u32 = 256;

    fn new(device: &wgpu::Device, room: u32) -> Self {
        let bytes = u64::from(room);
        Self {
            samples: storage(device, "loose ground patches", bytes * PATCH_BYTES),
            tops: storage(device, "loose ground tops", bytes * 4),
            room,
            free: (0..room).rev().collect(),
        }
    }

    /// The most patches the device can bind.
    fn most(device: &wgpu::Device) -> u32 {
        let limits = device.limits();
        let bytes = u64::from(limits.max_storage_buffer_binding_size).min(limits.max_buffer_size);
        u32::try_from(bytes / PATCH_BYTES).unwrap_or(u32::MAX)
    }

    /// Room for `count` patches of a device that can bind `most`.
    fn room(count: usize, most: u32) -> u32 {
        let count = u32::try_from(count).unwrap_or(most).min(most);
        let room = count.checked_next_power_of_two().unwrap_or(most);
        room.max(Self::FIRST).min(most)
    }
}

/// A storage buffer that is written now and then, and copied from.
fn storage(device: &wgpu::Device, label: &str, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage: wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::COPY_DST
            | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    })
}

/// A layer on the graphics card.
pub(crate) struct Shown {
    pub uniform: wgpu::Buffer,
    /// The patches of every layer ([`Pool`]).
    pub samples: wgpu::Buffer,
    pub table: wgpu::Buffer,
    /// The land under the weather all round a planet.
    pub lands: wgpu::Buffer,
    land: Option<Lands>,
    /// The highest top of each patch of every layer.
    pub tops: wgpu::Buffer,
    pub draws: wgpu::Buffer,
    /// Draws to make this frame.
    pub count: u32,
    pub cubes: bool,
    /// Patches its table and its draws have room for.
    room: u32,
    held: BTreeMap<PatchKey, Held>,
    from: Option<Arc<Patches>>,
    rows: Vec<GpuDraw>,
    /// Whether the table is other than what is held.
    stale: bool,
    /// Another one each time the table or the land was written.
    pub version: u64,
}

/// The layers of a graph's frame, taken in by whichever of its passes comes
/// first ([`SharedFrame::of`]) and read by all.
#[derive(Default)]
pub(crate) struct Frame {
    pub layers: BTreeMap<u64, Shown>,
    pool: Option<Pool>,
    who: u64,
    /// What the graph's surface reaches; nothing is taken in without one.
    pub reach: Option<Reach>,
    /// The frame, its view and its size that were taken in last.
    now: Option<(u64, [f32; 16], [u32; 2])>,
}

/// The frame the passes share.
#[derive(Clone, Default)]
pub(crate) struct SharedFrame(Arc<Mutex<Frame>>);

impl SharedFrame {
    pub fn lock(&self) -> MutexGuard<'_, Frame> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The frame that `ctx` prepares, with its `layers`.
    pub fn of(
        &self,
        ctx: &PrepareContext<'_>,
        layers: Option<Arc<Vec<Arc<Layer>>>>,
    ) -> MutexGuard<'_, Frame> {
        let mut frame = self.lock();
        let screen = [ctx.width, ctx.height];
        let now = Some((ctx.frame_num, ctx.camera_data.view_proj, screen));
        if let Some(reach) = frame.reach.filter(|_| frame.now != now) {
            frame.update(
                (ctx.device, ctx.queue),
                layers.as_deref().map_or(&[][..], |layers| &layers[..]),
                ctx.camera_data,
                ctx.world_origin,
                screen,
                reach,
            );
            frame.now = now;
        }
        frame
    }
}

/// Whether a ball is on the inner side of every plane.
fn in_view(planes: &[[f32; 4]; 6], at: Vec3, radius: f32) -> bool {
    planes.iter().all(|plane| {
        let out = Vec3::from_slice(&plane[..3]);
        out.dot(at) + plane[3] >= -radius * out.length()
    })
}

impl Frame {
    /// Tells every layer where the eye is, and takes in what is there.
    pub fn update(
        &mut self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        layers: &[Arc<Layer>],
        camera: &GpuCameraUniforms,
        origin: DVec3,
        screen: [u32; 2],
        reach: Reach,
    ) {
        if self.who == 0 {
            static MADE: AtomicU64 = AtomicU64::new(1);
            self.who = MADE.fetch_add(1, Ordering::Relaxed);
        }
        let near = Vec3::from_slice(&camera.position_near[..3]);
        let eye = origin + near.as_dvec3();
        let planes = helio_core::depth::frustum_planes(camera.view_proj);
        let mut visible = Vec::new();
        for layer in layers {
            let sees = camera
                .coordinate_space()
                .is_none_or(|space| space == layer.space);
            if !sees {
                continue;
            }
            let row = GpuLayer::of(layer, eye, near, reach, screen);
            // From so high it still says around whom the weather is.
            let look = Eye {
                at: eye,
                levels: row.levels as u8,
                reach: reach.patches,
            };
            layer.around.look(self.who, look);
            let patches = match row.levels {
                0 => Arc::default(),
                _ => layer.around.patches(),
            };
            visible.push((layer, row, patches));
        }
        if visible.is_empty() {
            return self.clear();
        }
        let first = || Pool::new(device, Pool::room(0, Pool::most(device)));
        let pool = self.pool.get_or_insert_with(first);
        self.layers.retain(|id, shown| {
            let stays = visible.iter().any(|(layer, ..)| layer.id == *id);
            if !stays {
                pool.free.extend(shown.held.values().map(|held| held.slot));
            }
            stays
        });
        let count: usize = visible.iter().map(|(.., patches)| patches.len()).sum();
        if count > pool.room as usize {
            let room = Pool::room(count, Pool::most(device));
            if room > pool.room {
                *pool = Pool::new(device, room);
                for shown in self.layers.values_mut() {
                    shown.begin_again(pool);
                }
            }
        }
        // What left makes room for what came, in whichever layer.
        for (layer, _, patches) in &visible {
            let shown = self.layers.entry(layer.id);
            let shown = shown.or_insert_with(|| Shown::new(device, pool));
            shown.leave(device, pool, patches);
        }
        for (layer, mut row, patches) in visible {
            let Some(shown) = self.layers.get_mut(&layer.id) else {
                continue;
            };
            shown.cubes = layer.look.cubes;
            shown.take(queue, pool, patches);
            shown.lands(queue, layer.weather.as_ref());
            row.mask = (shown.table.size() / 16) as u32 - 1;
            shown.choose(queue, &row, reach, |place, radius| {
                in_view(&planes, place, radius)
            });
            write_buffer(queue, &shown.uniform, 0, bytemuck::bytes_of(&row));
        }
    }

    /// Without layers nothing is kept.
    pub fn clear(&mut self) {
        self.layers.clear();
        self.pool = None;
        self.now = None;
    }
}

impl Shown {
    /// Whether nothing of it is known yet.
    pub fn is_empty(&self) -> bool {
        self.held.is_empty()
    }

    /// The places in the pool that its patches have.
    #[cfg(test)]
    pub fn slots(&self) -> impl Iterator<Item = u32> + '_ {
        self.held.values().map(|held| held.slot)
    }

    /// Whether the land all round it was sent.
    pub fn has_land(&self) -> bool {
        self.land.is_some()
    }

    fn new(device: &wgpu::Device, pool: &Pool) -> Self {
        let room = Pool::FIRST;
        let [table, draws] = Self::places(device, room);
        Self {
            uniform: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("loose ground layer"),
                size: size_of::<GpuLayer>() as u64,
                usage: wgpu::BufferUsages::UNIFORM
                    | wgpu::BufferUsages::COPY_DST
                    | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            }),
            samples: pool.samples.clone(),
            table,
            lands: storage(
                device,
                "loose ground lands",
                (6 * LANDS * LANDS * size_of::<Weathered>()) as u64,
            ),
            land: None,
            tops: pool.tops.clone(),
            draws,
            count: 0,
            cubes: false,
            room,
            held: BTreeMap::new(),
            from: None,
            rows: Vec::new(),
            stale: true,
            version: 0,
        }
    }

    /// The table and the draws of a layer of `room` patches.
    fn places(device: &wgpu::Device, room: u32) -> [wgpu::Buffer; 2] {
        let entries = u64::from((room * 2).next_power_of_two());
        [
            storage(device, "loose ground table", entries * 16),
            storage(device, "loose ground draws", u64::from(room) * 4 * 16),
        ]
    }

    /// Holds nothing, in a new pool.
    fn begin_again(&mut self, pool: &Pool) {
        self.samples = pool.samples.clone();
        self.tops = pool.tops.clone();
        self.held.clear();
        self.from = None;
        self.stale = true;
    }

    /// Sends the land that the weather is over, when it is other than before.
    fn lands(&mut self, queue: &wgpu::Queue, weather: Option<&Climate>) {
        let Some(lands) = weather.and_then(|weather| weather.lands.as_ref()) else {
            return;
        };
        if !self
            .land
            .as_ref()
            .is_some_and(|own| Arc::ptr_eq(own, lands))
        {
            write_buffer(queue, &self.lands, 0, bytemuck::cast_slice(lands));
            self.land = Some(lands.clone());
            self.version = next_version();
        }
    }

    /// Whether these are the patches it took last.
    fn has(&self, patches: &Arc<Patches>) -> bool {
        let from = self.from.as_ref();
        from.is_some_and(|from| Arc::ptr_eq(from, patches))
    }

    /// Lets go of the patches that are not among `patches`, and makes its
    /// places enough for those.
    fn leave(&mut self, device: &wgpu::Device, pool: &mut Pool, patches: &Arc<Patches>) {
        if self.has(patches) {
            return;
        }
        let stale = &mut self.stale;
        self.held.retain(|key, held| {
            let stays = patches.contains_key(key);
            if !stays {
                pool.free.push(held.slot);
                *stale = true;
            }
            stays
        });
        if patches.len() > self.room as usize {
            self.room = (patches.len() as u32).next_power_of_two();
            [self.table, self.draws] = Self::places(device, self.room);
            self.rows.clear();
            self.stale = true;
        }
    }

    /// Sends the patches that are other than before.
    fn take(&mut self, queue: &wgpu::Queue, pool: &mut Pool, patches: Arc<Patches>) {
        if self.has(&patches) {
            return;
        }
        for (key, patch) in patches.iter() {
            let before = self.held.get(key);
            if before.is_some_and(|held| Arc::ptr_eq(&held.patch, patch)) {
                continue;
            }
            let Some(slot) = before.map(|held| held.slot).or_else(|| pool.free.pop()) else {
                continue;
            };
            self.stale |= before.is_none();
            write_buffer(
                queue,
                &self.samples,
                u64::from(slot) * PATCH_BYTES,
                bytemuck::cast_slice(patch),
            );
            // Where there is no ground is no height.
            let tops = patch.iter().map(|sample| sample.top);
            let tops = tops.filter(|top| *top > NOWHERE);
            let span = tops.fold([i32::MAX, i32::MIN], |[low, high], top| {
                [low.min(top), high.max(top)]
            });
            write_buffer(
                queue,
                &self.tops,
                u64::from(slot) * 4,
                bytemuck::bytes_of(&span[1].max(NOWHERE)),
            );
            let patch = patch.clone();
            self.held.insert(*key, Held { slot, patch, span });
        }
        if std::mem::take(&mut self.stale) {
            let table = table(&self.held, (self.table.size() / 16) as usize);
            write_buffer(queue, &self.table, 0, bytemuck::cast_slice(&table));
            self.version = next_version();
        }
        self.from = Some(patches);
    }

    /// The quarters of patches to draw: each place at the finest level there
    /// is, where it is in view.
    fn choose(
        &mut self,
        queue: &wgpu::Queue,
        layer: &GpuLayer,
        reach: Reach,
        in_view: impl Fn(Vec3, f32) -> bool,
    ) {
        let there: BTreeSet<PatchKey> = self.held.keys().copied().collect();
        let mut rows = Vec::new();
        for (key, held) in self.held.iter().filter(|(key, _)| key.level < reach.near) {
            let [low, high] = held.span;
            if low > high {
                continue;
            }
            let quarters = key.quarters();
            for quarter in 0..4u32 {
                if quarters.is_some_and(|quarters| there.contains(&quarters[quarter as usize])) {
                    continue;
                }
                let (middle, radius) = layer.ball(*key, quarter, [low, high]);
                if in_view(middle, radius) {
                    rows.push(GpuDraw {
                        at: key.at,
                        level_face: level_face(*key),
                        slot: held.slot | quarter << 30,
                    });
                }
            }
        }
        self.count = rows.len() as u32;
        if rows != self.rows {
            write_buffer(queue, &self.draws, 0, bytemuck::cast_slice(&rows));
            self.rows = rows;
        }
    }
}

impl GpuLayer {
    /// A ball around a quarter of a patch, in the frame.
    fn ball(&self, key: PatchKey, quarter: u32, [low, high]: [i32; 2]) -> (Vec3, f32) {
        let face = &self.faces[usize::from(key.face)];
        let half = QUADS as i64 / 2;
        let turn = [i64::from(quarter & 1), i64::from(quarter >> 1)];
        let own = [face.cell.x, face.cell.y].map(i64::from);
        let middle = [0, 1].map(|n| {
            let at = i64::from(key.at[n]) * QUADS as i64 + turn[n] * half + half / 2;
            ((at << key.level) - own[n]) as f32
        });
        let over = |top: i32| (i64::from(top) - i64::from(self.height)) as f32 / UNITS as f32;
        let (low, high) = (over(low), over(high));
        let wide = if self.eye.w == 0.0 { 1.0 } else { self.eye.w };
        let cell = self.cell * wide;
        // A planet falls away under the middle's plane.
        let away = Vec2::from_array(middle) * cell;
        let falls = if self.eye.w == 0.0 {
            0.0
        } else {
            away.length_squared() / (2.0 * wide)
        };
        // The face's ways lean against each other away from its middle, so the
        // ways at the eye are taken.
        let up = self.up_at(face);
        let (a, b) = self.ways(face, up);
        let at = self.eye.truncate()
            + (a * middle[0] + b * middle[1]) * wide
            + up * ((low + high) * 0.5 - falls);
        let side = cell * (half << key.level) as f32;
        // Some more, for what the plane leaves out.
        let radius = side * 0.75 + (high - low) * 0.5 + falls * 0.5 + 0.1;
        (at, radius)
    }

    /// Up where the eye is.
    fn up_at(&self, face: &GpuFace) -> Vec3 {
        let [a, b, up] = [face.a, face.b, face.up].map(|side| side.truncate());
        (a * face.a.w + b * face.b.w + up).normalize()
    }

    /// The ways of a cell where the eye is, a metre from the middle.
    fn ways(&self, face: &GpuFace, up: Vec3) -> (Vec3, Vec3) {
        let long = (1.0 + face.a.w * face.a.w + face.b.w * face.b.w).sqrt();
        let way = |side: Vec4| {
            let axis = side.truncate();
            (axis - up * up.dot(axis)) * (self.cell * (1.0 + side.w * side.w) / long)
        };
        (way(face.a), way(face.b))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pool_has_room_as_far_as_the_device_binds_it() {
        assert_eq!(Pool::room(0, 4000), 256);
        assert_eq!(Pool::room(257, 4000), 512);
        assert_eq!(Pool::room(3000, 4000), 4000);
        assert_eq!(Pool::room(9000, 4000), 4000);
        assert_eq!(Pool::room(1, 100), 100);
    }

    #[test]
    fn every_patch_is_found_in_the_table() {
        let mut slots = BTreeMap::new();
        for level in 0..7u8 {
            for n in 0..64 {
                let key = PatchKey {
                    level,
                    face: 3,
                    at: [(n % 8 - 900_000) >> level, (n / 8 + 70_000) >> level],
                };
                let slot = slots.len() as u32;
                let (patch, span) = (Arc::default(), [0; 2]);
                slots.insert(key, Held { slot, patch, span });
            }
        }
        let table = table(&slots, 1024);
        for (key, held) in &slots {
            let first = hash(level_face(*key), key.at) as usize;
            let found = (0..16).map(|n| table[(first + n) & 1023]);
            let found = found
                .take_while(|entry| *entry != EMPTY)
                .find(|entry| entry[..3] == [key.at[0] as u32, key.at[1] as u32, level_face(*key)]);
            assert_eq!(found.map(|entry| entry[3]), Some(held.slot), "{key:?}");
        }
    }
}
