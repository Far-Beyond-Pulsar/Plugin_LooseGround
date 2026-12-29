//! The patches of a layer: what lies at a sample, the smooth top through the
//! samples and the cubes on them, and what each looks like. The drawn surface
//! and the rays read it from here, so that a ray meets what is seen. Whoever
//! uses it binds the layer as `loose_layer` and the pool as `samples`.

const SAMPLES: i32 = 67;
/// No ground at all is lower than this.
const NOWHERE: i32 = -134217728;
/// The height of a cube.
const CUBE: i32 = 1600;

fn sample_at(slot: u32, at: vec2<i32>) -> vec2<u32> {
    let index = (at.y + 1) * SAMPLES + at.x + 1;
    return samples[(slot & 0x3fffffffu) * u32(SAMPLES * SAMPLES) + u32(index)];
}

/// How high a neighbour's top is over `top`, as far as it matters: beyond a
/// slope of 4 it is another storey, or nowhere.
fn step_from(top: i32, slot: u32, at: vec2<i32>, wide: f32) -> f32 {
    let there = max(bitcast<i32>(sample_at(slot, at).x), NOWHERE);
    return clamp(f32(there - top) * LOOSE_UNIT, -0.1 * wide, 0.1 * wide);
}

/// The tops around `at` as a quadratic B-spline: how high it is over the
/// nearest sample's top, and how it rises along the samples. It has no edges,
/// which straight lines from sample to sample would show in low light.
fn spline(slot: u32, at: vec2<f32>, wide: f32) -> vec3<f32> {
    let nearest = vec2<i32>(floor(at + 0.5));
    let t = at - vec2<f32>(nearest);
    let top = max(bitcast<i32>(sample_at(slot, nearest).x), NOWHERE);
    let before = 0.5 - t;
    let after = 0.5 + t;
    let part = array<vec2<f32>, 3>(0.5 * before * before, 0.75 - t * t, 0.5 * after * after);
    let rises = array<vec2<f32>, 3>(-before, -2.0 * t, after);
    var out = vec3<f32>(0.0);
    for (var y = 0; y < 3; y++) {
        for (var x = 0; x < 3; x++) {
            let over = step_from(top, slot, nearest + vec2<i32>(x, y) - 1, wide);
            out += over * vec3<f32>(part[x].x * part[y].y, rises[x].x * part[y].y, part[x].x * rises[y].y);
        }
    }
    return out;
}

/// How far the side of a level hangs down, whose cells are `wide`: the next
/// one's top is lower by less.
fn loose_edge(wide: f32) -> f32 {
    return 0.05 * wide + 0.01;
}

/// How much of the depth is left `away` metres from the eye.
fn stays(away: f32) -> f32 {
    return 1.0 - smoothstep(loose_layer.sink.x, loose_layer.sink.y, away);
}

/// How high a cube of `lies` is: whole cubes, and none where hardly any lies.
fn cubes_high(lies: u32) -> i32 {
    return ((i32(lies & 0xffffu) + CUBE / 2) / CUBE) * CUBE;
}

/// How high the top of the cubes at `at` is.
fn cubes_top(slot: u32, at: vec2<i32>) -> i32 {
    let there = sample_at(slot, at);
    return bitcast<i32>(there.x) - i32(there.y & 0xffffu) + cubes_high(there.y);
}

/// The way out of the smooth top at `at` of a patch, which rises as `rises`.
fn loose_out(there: LoosePlace, rises: vec2<f32>) -> vec3<f32> {
    let normal = cross(there.along_a + there.up * rises.x, there.along_b + there.up * rises.y);
    return normalize(select(normal, -normal, dot(normal, there.up) < 0.0));
}

/// How much lighter or darker one cube is than the next, until they are too
/// small to tell apart.
fn cube_tint(cell: vec2<i32>, wide: u32, pixel_wide: f32) -> f32 {
    let told = clamp(2.0 * f32(1u << wide) / pixel_wide - 1.0, 0.0, 1.0);
    return 1.0 + (loose_grain(cell >> vec2<u32>(wide), 71u) - 0.5) * 0.12 * told;
}

/// The surface of `lies` at `there`, its top leaning as `shape`. `level`: of
/// the patch it is from; `pixel_wide`: how many cells a pixel is.
fn loose_shown(there: LoosePlace, shape: vec3<f32>, look: LooseLook, cell: vec2<i32>, level: u32, pixel_wide: f32) -> SurfaceData {
    let lean = normalize(there.along_a) * look.lean.x + normalize(there.along_b) * look.lean.y;
    let normal = normalize(shape - (lean - shape * dot(lean, shape)));
    var tint = 1.0;
    if loose_layer.cubes != 0u { tint = cube_tint(cell, level, pixel_wide); }
    return surface_data(look.colour * tint, normal, look.roughness, 0.0, vec3<f32>(0.0));
}
