//!use helio_prelude
//!use loose_ground_noise
//!use wet_ground
//! Water on the surfaces of the frame: darker, smoother, and level and with
//! rings where it stands, or a sheet of ice.

@group(0) @binding(0) var<storage, read> cameras: array<Camera, 2>;
@group(0) @binding(1) var<uniform> wet: WetFrame;
@group(0) @binding(2) var depth_tex: texture_2d<f32>;
@group(0) @binding(3) var mask_tex: texture_2d<f32>;
@group(0) @binding(4) var dry_normal_tex: texture_2d<u32>;

/// Of a film, and of water that stands.
const SMOOTH: vec2<f32> = vec2<f32>(0.22, 0.04);
/// Seconds that a ring is seen, and how fast it grows (m/s).
const RING: vec2<f32> = vec2<f32>(0.6, 0.22);
/// How much light a stain at its strongest gives back.
const STAINS: f32 = 0.2;
/// Metres from one crest of it to the hollow behind.
const CREST: f32 = 0.015;

@vertex
fn vs_main(@builtin(vertex_index) vertex: u32) -> @builtin(position) vec4<f32> {
    let at = vec2<f32>(f32((vertex << 1u) & 2u), f32(vertex & 2u));
    return vec4<f32>(at * 2.0 - 1.0, 0.0, 1.0);
}

struct Wet {
    /// What is there is multiplied by its alpha, and the rest added.
    @location(0) albedo: vec4<f32>,
    /// Packed, so not blended: what is there is read with the mask.
    @location(1) normal: vec4<u32>,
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

/// What ice of all kinds gives back, and how rough it is where it is clear and
/// where it is full of air.
const ICE: vec3<f32> = vec3<f32>(0.72, 0.79, 0.84);
const ICE_ROUGH: vec2<f32> = vec2<f32>(0.08, 0.4);
/// Metres that the widest crack is wide.
const CRACK: f32 = 0.02;

/// How wide a crack is here, and how far its middle is, in metres. Ice breaks
/// into sheets with straight sides (those nearest to one point of each cell of
/// 1 m), and only some of them come apart.
fn crack_at(spot: WetSpot) -> vec2<f32> {
    let whole = spot.cell >> vec2<u32>(2u);
    let part = (vec2<f32>(spot.cell - (whole << vec2<u32>(2u))) + spot.part) * 0.25;
    var near = vec3<f32>(0.0, 0.0, 1.0e6);
    var next = near;
    var sheets = vec2<f32>(0.0);
    for (var n = 0; n < 9; n++) {
        let step = vec2<i32>(n % 3, n / 3) - 1;
        let cell = whole + step;
        let one = vec2<f32>(loose_grain(cell, 163u), loose_grain(cell, 167u));
        let to = vec2<f32>(step) + one - part;
        let far = vec3<f32>(to, dot(to, to));
        if far.z < near.z {
            next = near;
            near = far;
            sheets = vec2<f32>(one.x, sheets.x);
        } else if far.z < next.z {
            next = far;
            sheets.y = one.x;
        }
    }
    let off = 0.5 * (next.z - near.z) / max(length(next.xy - near.xy), 1.0e-3);
    // The same number from both of its sides.
    let opens = fract(7.0 * (sheets.x + sheets.y));
    return vec2<f32>(CRACK * max(opens - 0.45, 0.0) / 0.55, off * 4.0 * wet.up.w);
}

/// How much of a place is frozen over, and how white that is: with the air in
/// it, and along its cracks. A pixel is `wide` metres.
fn ice_at(spot: WetSpot, wide: f32) -> vec2<f32> {
    let seen = clamp(vec3<f32>(4.0, 1.0, 0.25) / max(2.0 * wide, 1.0e-3) - 1.0, vec3<f32>(0.0), vec3<f32>(1.0));
    let large = loose_noise(spot.cell, spot.part, 4u, 151u).x * seen.x;
    let small = loose_noise(spot.cell, spot.part, 1u, 157u).x * seen.y;
    let grain = loose_noise(spot.cell, spot.part, 0u, 173u).x * seen.z;
    // It does not freeze everywhere at once.
    let first = 0.5 + 0.5 * (0.6 * large + 0.4 * small);
    let part = smoothstep(first - 0.2, first + 0.2, 1.4 * wet.ice - 0.2);
    let air = smoothstep(-0.5, 0.9, 0.6 * large + 0.35 * small + 0.25 * grain);
    var crack = 0.0;
    if wide < 4.0 * CRACK {
        let line = crack_at(spot);
        let half = 0.5 * max(line.x, wide);
        crack = (1.0 - smoothstep(0.5 * half, 1.5 * half, line.y)) * min(line.x / wide, 1.0);
    }
    return vec2<f32>(part, clamp(0.12 + 0.6 * air + 0.4 * crack, 0.0, 0.85));
}

@fragment
fn fs_main(@builtin(position) clip: vec4<f32>) -> Wet {
    let pixel = vec2<i32>(clip.xy);
    let mask = textureLoad(mask_tex, pixel, 0);
    if max(mask.r, mask.g) <= 0.0 { discard; }
    let film = 0.7 * mask.r;
    let pool = mask.g;
    var normal = wet.up.xyz;
    var ice = vec2<f32>(0.0);
    if (wet.rain > 0.0 || wet.ice > 0.0) && pool > 0.0 {
        let at = wet_place(wet, cameras[0].view_proj_inv, clip.xy, textureLoad(depth_tex, pixel, 0).r);
        let away = distance(at, wet.eye);
        let spot = wet_spot(wet, at);
        if wet.ice > 0.0 { ice = ice_at(spot, away * wet.pixel); }
        // They are gone before a pixel is as wide as a crest.
        let seen = clamp(2.0 - 2.0 * away * wet.pixel / CREST, 0.0, 1.0) * (1.0 - ice.x);
        if wet.rain > 0.0 && seen > 0.0 {
            let lean = rings(spot, clamp(0.15 + 0.12 * wet.rain, 0.0, 1.0)) * seen;
            normal = normalize(normal + (wet.ways[0].xyz * lean.x + wet.ways[1].xyz * lean.y) * wet.up.w);
        }
    }
    // One over the other: the film, then what stands.
    let part = 1.0 - (1.0 - film) * (1.0 - pool);
    let roughness = (SMOOTH.x * film * (1.0 - pool) + mix(SMOOTH.y, mix(ICE_ROUGH.x, ICE_ROUGH.y, ice.y), ice.x) * pool) / max(part, 1.0e-4);
    // Over joints and grain the top of the water is as open as any.
    let open = mask.a + (1.0 - mask.a) * pool / max(part, 1.0e-4);
    let white = pool * ice.x * ice.y;
    var packed = textureLoad(dry_normal_tex, pixel, 0).x;
    if pool > 0.0 { packed = scene_pack_unit(normalize(mix(scene_unpack_unit(packed), normal, pool))); }
    let stain = vec3<f32>(wet.stain_r, wet.stain_g, wet.stain_b) * STAINS;
    return Wet(
        vec4<f32>(ICE * white + stain * part * (1.0 - white), mask.b * (1.0 - white)),
        vec4<u32>(packed, 0u, 0u, 0u),
        vec4<f32>(open, roughness, 0.0, part));
}
