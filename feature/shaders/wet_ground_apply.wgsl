//!use helio_prelude
//!use loose_ground_noise
//!use wet_ground
//! Water on the surfaces of the frame: darker, smoother, and level and with
//! rings where it stands.

@group(0) @binding(0) var<storage, read> cameras: array<Camera, 2>;
@group(0) @binding(1) var<uniform> wet: WetFrame;
@group(0) @binding(2) var depth_tex: texture_2d<f32>;
@group(0) @binding(3) var mask_tex: texture_2d<f32>;

/// Of a film, and of water that stands.
const SMOOTH: vec2<f32> = vec2<f32>(0.22, 0.04);
/// Seconds that a ring is seen, and how fast it grows (m/s).
const RING: vec2<f32> = vec2<f32>(0.6, 0.22);
/// Metres from one crest of it to the hollow behind.
const CREST: f32 = 0.015;

@vertex
fn vs_main(@builtin(vertex_index) vertex: u32) -> @builtin(position) vec4<f32> {
    let at = vec2<f32>(f32((vertex << 1u) & 2u), f32(vertex & 2u));
    return vec4<f32>(at * 2.0 - 1.0, 0.0, 1.0);
}

struct Wet {
    /// What is there is multiplied by it.
    @location(0) albedo: vec4<f32>,
    @location(1) normal: vec4<f32>,
    @location(2) orm: vec4<f32>,
}

/// How the water leans, along the cells' two ways, where drops fall into it.
/// One falls into each cell again and again, somewhere else each time.
fn rings(spot: WetSpot, often: f32) -> vec2<f32> {
    var lean = vec2<f32>(0.0);
    let size = wet.up.w;
    for (var n = 0; n < 9; n++) {
        let cell = spot.cell + vec2<i32>(n % 3, n / 3) - 1;
        let turn = wet.time / RING.x + loose_grain(cell, 11u);
        let drop = i32(floor(turn)) * 7;
        if loose_grain(cell + drop, 17u) >= often { continue; }
        let middle = vec2<f32>(loose_grain(cell + drop, 23u), loose_grain(cell + drop, 29u));
        let off = (spot.part - middle - vec2<f32>(cell - spot.cell)) * size;
        let far = length(off);
        let age = fract(turn);
        let behind = (far - age * RING.x * RING.y) / CREST;
        // Two crests, lower the further they got.
        let wave = sin(3.1415927 * behind) * exp(-behind * behind * 0.4);
        lean += off / max(far, 1.0e-3) * wave * (1.0 - age) * (1.0 - age);
    }
    return lean * 0.5;
}

@fragment
fn fs_main(@builtin(position) clip: vec4<f32>) -> Wet {
    let pixel = vec2<i32>(clip.xy);
    let mask = textureLoad(mask_tex, pixel, 0);
    if max(mask.r, mask.g) <= 0.0 { discard; }
    let film = 0.7 * mask.r;
    let pool = mask.g;
    var normal = wet.up.xyz;
    if wet.rain > 0.0 && pool > 0.0 {
        let at = wet_place(wet, cameras[0].view_proj_inv, clip.xy, textureLoad(depth_tex, pixel, 0).r);
        let away = distance(at, wet.eye);
        // They are gone before a pixel is as wide as a crest.
        let seen = clamp(2.0 - 2.0 * away * wet.pixel / CREST, 0.0, 1.0);
        if seen > 0.0 {
            let lean = rings(wet_spot(wet, at), clamp(0.15 + 0.12 * wet.rain, 0.0, 1.0)) * seen;
            normal = normalize(normal + (wet.ways[0].xyz * lean.x + wet.ways[1].xyz * lean.y) * wet.up.w);
        }
    }
    // One over the other: the film, then what stands.
    let part = 1.0 - (1.0 - film) * (1.0 - pool);
    let roughness = (SMOOTH.x * film * (1.0 - pool) + SMOOTH.y * pool) / max(part, 1.0e-4);
    // Over joints and grain the top of the water is as open as any.
    let open = mask.a + (1.0 - mask.a) * pool / max(part, 1.0e-4);
    return Wet(
        vec4<f32>(vec3<f32>(mask.b), 1.0),
        vec4<f32>(normal, pool),
        vec4<f32>(open, roughness, 0.0, part));
}
