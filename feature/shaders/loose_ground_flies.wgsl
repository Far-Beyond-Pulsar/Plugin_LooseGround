//! Sand and dry snow that the wind drives along just over the ground: thin
//! streaks that go with the air, thick where a gust is. Needs the frame's wind
//! (`frame_wind`).

/// The wind (m/s, at 10 m) that first moves grains, and that with which the
/// ground is hidden under them.
const LOOSE_FLIES: vec2<f32> = vec2<f32>(6.0, 18.0);
/// How long a streak is, and how far one is from the next beside it (m): fine
/// ones, and the bands they gather in.
const LOOSE_STREAKS: array<vec2<f32>, 2> = array<vec2<f32>, 2>(vec2<f32>(3.0, 0.35), vec2<f32>(9.0, 1.6));

/// Waves whose crests lie along the wind, -1 to 1, in the field the gusts are,
/// so they go with them. Each corner of a simplex lattice has waves of its own
/// in the ball around it (sparse Gabor noise): the lattice is of whole cells,
/// as fine far from the world's origin as at it, and a wind that turns only
/// turns the waves about their corners.
fn loose_streaks(gusts: WindScale, at: vec3<f32>, across: vec3<f32>, size: vec2<f32>, seed: u32) -> f32 {
    let finer = max(i32(round(gusts.size / size.x)), 1);
    let cell = gusts.cell * finer;
    let p = (gusts.part + at / gusts.size) * f32(finer);
    let waves = across * (6.2831853 * gusts.size / (f32(finer) * size.y));
    let sum = cell.x + cell.y + cell.z;
    let thirds = sum / 3 - select(0, 1, sum % 3 < 0);
    let rest = f32(sum - 3 * thirds);
    let j = floor(p + (p.x + p.y + p.z + rest) / 3.0);
    let base = cell + thirds + vec3<i32>(j);
    let x0 = p - j + (rest + j.x + j.y + j.z) / 6.0;
    let g = step(x0.yzx, x0);
    let l = (1.0 - g).zxy;
    var corners = array<vec3<f32>, 4>(vec3<f32>(0.0), min(g, l), max(g, l), vec3<f32>(1.0));
    var out = 0.0;
    var all = 0.0;
    for (var k = 0u; k < 4u; k++) {
        let d = x0 - corners[k] + f32(k) / 6.0;
        let near = max(1.0 - 2.0 * dot(d, d), 0.0);
        let own = wind_corner(base + vec3<i32>(corners[k]), seed);
        let part = near * near * near;
        out += part * sin(dot(waves, d) * (1.0 + 0.25 * own.y) + 3.1415927 * own.x) * (0.6 + 0.4 * own.z);
        all += part;
    }
    return out / max(all, 0.05);
}

/// How much of the ground at `at` (from the frame's origin) such grains hide,
/// 0 to 1. `up` there, and `wide`: metres a pixel is there.
fn loose_flies(wind: FrameWind, stuff: u32, lies: LooseLies, at: vec3<f32>, up: vec3<f32>, wide: f32) -> f32 {
    let dry = clamp(1.0 - 3.0 * lies.wet, 0.0, 1.0) * (1.0 - 0.8 * lies.firm);
    let most = length(wind.velocity) * (1.0 + wind.gusts);
    if stuff == LOOSE_MUD || dry <= 0.0 || most <= LOOSE_FLIES.x { return 0.0; }
    let air = wind_air(wind, at);
    let speed = length(air.velocity);
    let lifts = dry * smoothstep(LOOSE_FLIES.x, LOOSE_FLIES.y, speed);
    let gusts = wind.scales[0];
    let across = cross(up, air.velocity / max(speed, 1.0e-3));
    if lifts <= 0.0 || gusts.size <= 0.0 { return lifts * 0.4; }
    var waves = vec2<f32>(0.0);
    for (var n = 0; n < 2; n++) {
        let size = LOOSE_STREAKS[n];
        // Too small to be told apart they are a haze.
        let told = clamp(size.y / max(2.0 * wide, 1.0e-4) - 1.0, 0.0, 1.0);
        if told > 0.0 { waves[n] = told * loose_streaks(gusts, at, across, size, 7u + u32(n)); }
    }
    return lifts * clamp(0.4 + 0.3 * waves.x * (0.6 + 0.6 * waves.y) + 0.35 * waves.y, 0.0, 1.0);
}

/// `look` seen through them.
fn loose_under(look: LooseLook, stuff: u32, flies: f32) -> LooseLook {
    var out = look;
    let grains = select(vec3<f32>(0.95, 0.96, 0.98), vec3<f32>(0.74, 0.62, 0.44), stuff == LOOSE_SAND);
    out.colour = mix(look.colour, grains, 0.8 * flies);
    out.roughness = mix(look.roughness, 0.95, flies);
    out.lean = look.lean * (1.0 - 0.8 * flies);
    return out;
}
