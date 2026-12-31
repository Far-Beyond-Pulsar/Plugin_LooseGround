//!use helio_prelude
//!use frame_surface
//!use loose_ground_place
//!use loose_ground_noise
//!use loose_ground_look
//!use frame_wind
//!use loose_ground_flies
//!use loose_ground_table
//!use loose_ground_weather
//!use loose_ground_covered
//! What lies on everything that is open to the sky, by colour: the ground too
//! far away for the near surface, roofs, rocks, trees and grass. A pixel that
//! lies lower than what is solid over it is sheltered and stays as it is.

@group(0) @binding(0) var<storage, read> cameras: array<Camera, 2>;
@group(0) @binding(1) var<uniform> loose_layer: LooseLayer;
/// Which patch of the pool is where: its place, its level and face, and its
/// number, or none (`frame::EMPTY`).
@group(0) @binding(2) var<storage, read> table: array<vec4<u32>>;
@group(0) @binding(3) var<storage, read> samples: array<vec2<u32>>;
@group(0) @binding(4) var depth_tex: texture_2d<f32>;
@group(0) @binding(5) var normal_tex: texture_2d<u32>;
@group(0) @binding(6) var specular_tex: texture_2d<u32>;
@group(0) @binding(7) var velocity_tex: texture_2d<f32>;
@group(0) @binding(8) var<storage, read> loose_lands: array<vec4<f32>>;
@group(0) @binding(9) var<storage, read> wind: FrameWind;

fn loose_table(index: u32) -> vec4<u32> { return table[index]; }
fn loose_sample(index: u32) -> vec2<u32> { return samples[index]; }
fn loose_land_at(at: i32) -> vec3<f32> { return loose_lands[at].xyz; }

@vertex
fn vs_main(@builtin(vertex_index) vertex: u32) -> @builtin(position) vec4<f32> {
    let at = vec2<f32>(f32((vertex << 1u) & 2u), f32(vertex & 2u));
    return vec4<f32>(at * 2.0 - 1.0, 0.0, 1.0);
}

struct Covered {
    @location(0) albedo: vec4<f32>,
    @location(1) orm: vec4<f32>,
}

@fragment
fn fs_main(@builtin(position) clip: vec4<f32>) -> Covered {
    let pixel = vec2<i32>(clip.xy);
    let depth = textureLoad(depth_tex, pixel, 0).r;
    if depth <= 0.0 { discard; }
    // Leaves and grass. The flags are in the ORM, which this pass draws.
    let thin = (textureLoad(specular_tex, pixel, 0).x & GBUFFER_SPECULAR_TWO_SIDED) != 0u;
    let moves = (u32(max(textureLoad(velocity_tex, pixel, 0).w, 0.0) + 0.5) & 1u) != 0u;
    // It falls on what stands still. Leaves and grass sway and keep it.
    if moves && !thin { discard; }
    let ndc = helio_uv_to_ndc(clip.xy / loose_layer.screen);
    let far = cameras[0].view_proj_inv * vec4<f32>(ndc, depth, 1.0);
    let world = far.xyz / far.w;
    let covered = loose_covered(wind, world, helio_gbuffer_normal(textureLoad(normal_tex, pixel, 0)));
    if covered.part <= 0.0 { discard; }
    return Covered(vec4<f32>(covered.colour, covered.part), vec4<f32>(0.0, covered.roughness, 0.0, covered.part));
}
