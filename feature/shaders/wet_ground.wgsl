//! What the two passes of wet ground share: how wet it is, and where in the
//! map of the hollows a place is. Needs `loose_ground_noise`.

struct WetFrame {
    /// How many cells further one is for each metre of the frame; w: the part
    /// of a cell that the frame's origin is past the middle of its own.
    ways: array<vec4<f32>, 2>,
    /// Up, and the cells' size (m).
    up: vec4<f32>,
    eye: vec3<f32>,
    /// Seconds, and where they begin again.
    time: f32,
    /// The cell of the frame's origin.
    cell: vec2<i32>,
    screen: vec2<f32>,
    /// How much of a hard surface a film covers, and how full the hollows are.
    film: f32,
    stands: f32,
    /// mm an hour.
    rain: f32,
    /// Metres that a pixel is wide, for each metre that it is away.
    pixel: f32,
    /// How much of what stands is frozen over.
    ice: f32,
    /// How much of each colour the water stains with.
    stain_r: f32,
    stain_g: f32,
    stain_b: f32,
}

/// Where a place is among the cells.
struct WetSpot {
    cell: vec2<i32>,
    part: vec2<f32>,
}

fn wet_spot(wet: WetFrame, at: vec3<f32>) -> WetSpot {
    let on = vec2<f32>(dot(wet.ways[0].xyz, at) + wet.ways[0].w, dot(wet.ways[1].xyz, at) + wet.ways[1].w) + 0.5;
    let whole = floor(on);
    return WetSpot(wet.cell + vec2<i32>(whole), on - whole);
}

fn wet_place(wet: WetFrame, view_proj_inv: mat4x4<f32>, pixel: vec2<f32>, depth: f32) -> vec3<f32> {
    let far = view_proj_inv * vec4<f32>(helio_uv_to_ndc(pixel / wet.screen), depth, 1.0);
    return far.xyz / far.w;
}

/// Full hollows are under water where the ground, 0 to 1, is lower than this.
const WET_FULL: f32 = 0.44;

/// How high level ground is, 0 to 1, where a pixel is `wide` metres.
fn wet_ground_height(spot: WetSpot, wide: f32) -> f32 {
    // Waves of 16, 4 and 1 m: what a pixel is too wide for is as its mean.
    let seen = clamp(vec3<f32>(16.0, 4.0, 1.0) / max(2.0 * wide, 1.0e-3) - 1.0, vec3<f32>(0.0), vec3<f32>(1.0));
    let large = loose_noise(spot.cell, spot.part, 6u, 101u).x * seen.x;
    let middle = loose_noise(spot.cell, spot.part, 4u, 113u).x * seen.y;
    let small = loose_noise(spot.cell, spot.part, 2u, 127u).x * seen.z;
    return 0.5 + 0.5 * (0.35 * large + 0.45 * middle + 0.2 * small);
}

/// How much of a pixel `wide` metres is under water, on ground whose own normal
/// has `level` of it upwards, and that of its grain `lean`.
fn wet_pool(wet: WetFrame, spot: WetSpot, wide: f32, level: f32, lean: f32) -> f32 {
    let high = wet_ground_height(spot, wide) + 9.0 * (1.0 - level) + 0.25 * (1.0 - lean);
    // Its edge is as wide as a pixel, or where the ground soaks it up.
    let edge = 0.02 + 0.1 * wide;
    return smoothstep(-edge, edge, WET_FULL * sqrt(wet.stands) - high) * min(20.0 * wet.stands, 1.0);
}
