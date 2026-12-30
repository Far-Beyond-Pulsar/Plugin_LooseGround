//!use helio_prelude
//!use frame_surface
//!use loose_ground_place
//!use loose_ground_noise
//!use loose_ground_look
//!use frame_wind
//!use loose_ground_flies
//!use loose_ground_table
//!use loose_ground_weather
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

const SAMPLES: i32 = 67;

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
    let spot = loose_spot(world);
    let f = loose_layer.faces[spot.face];
    let on = f.part + spot.cells;
    let whole = floor(on);
    let cell = f.cell + vec2<i32>(whole);
    let away = distance(world, loose_layer.eye.xyz);

    let untrodden = loose_untrodden(spot, cell, on - whole, away);
    var lies = untrodden;
    var open = 1.0;
    for (var level = 0u; level < loose_layer.levels; level++) {
        let on = cell >> vec2<u32>(level);
        let slot = find(level | (spot.face << 8u), on >> vec2<u32>(6u));
        if slot == EMPTY { continue; }
        let at = (on & vec2<i32>(63)) + 1;
        let here = samples[slot * u32(SAMPLES * SAMPLES) + u32(at.y * SAMPLES + at.x)];
        lies = here.y;
        let ground = loose_over_eye(bitcast<i32>(here.x) - i32(lies & 0xffffu));
        // The ground is drawn in coarser steps further away.
        let about = 0.12 + 0.006 * away + 0.012 * f32(1u << level);
        open = smoothstep(-2.0 * about, -about, spot.over - ground);
        // On what stands over the ground lies as much as anywhere.
        if spot.over - ground > 0.3 + about { lies = select(lies, untrodden, (untrodden & 0xffffu) > (lies & 0xffffu)); }
        break;
    }
    if (lies & 0xffffu) == 0u || open <= 0.0 { discard; }
    let what = loose_lies(lies);
    let normal = helio_gbuffer_normal(textureLoad(normal_tex, pixel, 0));
    let wide = max(away * 2.0 / (cameras[0].proj[1].y * loose_layer.screen.y) / 0.025, 1e-3);
    let flies = loose_flies(wind, loose_layer.stuff, what, world, spot.up, wide * 0.025);
    let look = loose_under(loose_look(loose_layer.stuff, what, cell, on - whole, wide), loose_layer.stuff, flies);
    // Less on what leans, none on what is upright.
    let level_part = smoothstep(0.35, 0.65, dot(normal, spot.up));
    let grain = loose_grain(cell, 5u) * clamp(2.0 / wide - 1.0, 0.0, 1.0);
    let deep = smoothstep(0.0, 0.02, what.depth - 0.01 * grain);
    let part = open * level_part * deep;
    if part <= 0.004 { discard; }
    return Covered(vec4<f32>(look.colour, part), vec4<f32>(0.0, look.roughness, 0.0, part));
}
