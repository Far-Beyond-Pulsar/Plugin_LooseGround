//!use helio_prelude
//!use loose_ground_noise
//!use frame_shelter
//!use wet_ground
//! How wet each pixel is: red the film on it, green the water that stands on
//! it, blue the light it still gives back of what it did dry, alpha how many
//! drops reach it.
//!
//! Water stands where level ground is lowest. Nobody knows that to the
//! centimetre, so hollows are where a noise is low, and the grain of the
//! surface itself (its normal) stands out of them.

@group(0) @binding(0) var<storage, read> cameras: array<Camera, 2>;
@group(0) @binding(1) var<uniform> wet: WetFrame;
@group(0) @binding(2) var depth_tex: texture_2d<f32>;
@group(0) @binding(3) var normal_tex: texture_2d<f32>;
@group(0) @binding(4) var orm_tex: texture_2d<f32>;
@group(0) @binding(5) var extra_tex: texture_2d<f32>;
@group(0) @binding(6) var velocity_tex: texture_2d<f32>;
@group(0) @binding(7) var<uniform> near: FrameShelter;
@group(0) @binding(8) var near_map: texture_2d<f32>;
@group(0) @binding(9) var<uniform> far: FrameShelter;
@group(0) @binding(10) var far_map: texture_2d<f32>;

/// `SURFACE_FLAG_TWO_SIDED` of the frame's surface: leaves and grass.
const THIN: u32 = 8u;
/// Metres from which the rain of this place is no longer that of the ground.
const ENDS: vec2<f32> = vec2<f32>(3000.0, 9000.0);

@vertex
fn vs_main(@builtin(vertex_index) vertex: u32) -> @builtin(position) vec4<f32> {
    let at = vec2<f32>(f32((vertex << 1u) & 2u), f32(vertex & 2u));
    return vec4<f32>(at * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_main(@builtin(position) clip: vec4<f32>) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(clip.xy);
    let depth = textureLoad(depth_tex, pixel, 0).r;
    if depth <= 0.0 { discard; }
    let at = wet_place(wet, cameras[0].view_proj_inv, clip.xy, depth);
    let away = distance(at, wet.eye);
    if away >= ENDS.y { discard; }
    let normal = normalize(textureLoad(normal_tex, pixel, 0).xyz);
    let lean = dot(normal, wet.up.xyz);
    let wide = away * wet.pixel;
    // A wall is under its own top: what is before it says whether rain gets
    // there. Rain at a slant wets it less than the ground, and nothing from
    // below.
    let before = at + normal * (0.05 + 0.45 * (1.0 - abs(lean))) + wet.up.xyz * 0.05;
    let level = abs(lean);
    let rise = min(sqrt(max(1.0 - level * level, 0.0)) / max(level, 0.05), 1.5);
    let open = shelter_open_far(near, near_map, far, far_map, before, 0.2 + 2.0 * wide, rise);
    let part = open * mix(0.0, 1.0, smoothstep(-0.3, 0.5, lean)) * (1.0 - smoothstep(ENDS.x, ENDS.y, away));
    if part <= 0.004 { discard; }
    let orm = textureLoad(orm_tex, pixel, 0).rgb;
    let thin = (u32(max(textureLoad(extra_tex, pixel, 0).a, 0.0) + 0.5) & THIN) != 0u;
    let moves = (u32(max(textureLoad(velocity_tex, pixel, 0).w, 0.0) + 0.5) & 1u) != 0u;

    // Drops run off leaves.
    let film = part * wet.film * select(1.0, 0.4, thin);
    var pool = 0.0;
    if !thin && !moves && wet.stands > 0.0 {
        pool = part * wet_pool(wet, wet_spot(wet, at), wide, lean);
    }
    // Water in the pores of a rough stuff keeps light in (Lagarde, "Water drop",
    // 2012, after Weidlich and Wilkie); metal and polish have none.
    let pores = smoothstep(0.3, 0.8, orm.g) * (1.0 - orm.b);
    let dark = 1.0 - 0.55 * pores * max(film, pool);
    return vec4<f32>(film, pool, dark, part);
}
