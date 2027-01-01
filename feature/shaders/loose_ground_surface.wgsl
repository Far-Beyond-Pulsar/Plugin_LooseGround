//! The top of the loose ground near the eye, for a drawer of whichever phase: a
//! quarter of a patch a draw, one surface through the middles of its cells
//! (`vs_smooth`, `loose_smooth`) or a small cube for each (`vs_cubes`,
//! `loose_cubes`). The drawer's fragments (`loose_ground_gbuffer.wgsl`,
//! `loose_ground_forward.wgsl`) write what these say.

/// `frame::GpuDraw`.
struct LooseDraw {
    /// `PatchKey::at`.
    at: vec2<i32>,
    /// The level in the low byte, the face over it.
    level_face: u32,
    /// Which patch of the pool, and in the high two bits which quarter of it.
    slot: u32,
}

@group(0) @binding(0) var<storage, read> cameras: array<Camera, 2>;
@group(0) @binding(1) var<uniform> loose_layer: LooseLayer;
@group(0) @binding(2) var<storage, read> draws: array<LooseDraw>;
/// `Sample`s: the top, and what lies there.
@group(0) @binding(3) var<storage, read> samples: array<vec2<u32>>;
@group(0) @binding(4) var<storage, read> wind: FrameWind;

/// Squares along a quarter.
const LOOSE_HALF: i32 = 32;
struct LooseVertex {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    /// From the eye's, in cells of the ground.
    @location(2) cells: vec2<f32>,
    /// How deep, firm and wet, and how much open sky it sees.
    @location(3) lies: vec4<f32>,
    /// Which draw.
    @location(4) @interpolate(flat) draw: u32,
    /// Where in the patch, in its samples (`vs_smooth`).
    @location(5) at: vec2<f32>,
}

fn loose_quarter(slot: u32) -> vec2<i32> {
    return vec2<i32>(i32((slot >> 30u) & 1u), i32(slot >> 31u)) * LOOSE_HALF;
}

fn loose_nothing() -> LooseVertex {
    var out: LooseVertex;
    out.clip = vec4<f32>(0.0, 0.0, 2.0, 1.0);
    return out;
}

@vertex
fn vs_smooth(@builtin(vertex_index) vertex: u32, @builtin(instance_index) instance: u32) -> LooseVertex {
    let draw = draws[instance];
    let level = draw.level_face & 0xffu;
    let face = draw.level_face >> 8u;
    // The low 6 bits each way, and whether it hangs down at the side.
    let on = vec2<i32>(i32(vertex & 63u), i32((vertex >> 6u) & 63u));
    let hangs = (vertex & 4096u) != 0u;
    let at = loose_quarter(draw.slot) + on;
    let here = sample_at(draw.slot, at);
    let top = bitcast<i32>(here.x);
    if top < NOWHERE { return loose_nothing(); }
    let lies = loose_lies(here.y);
    let wide = f32(1u << level);
    let first = (draw.at * 64 + at) << vec2<u32>(level);
    let f = loose_layer.faces[face];
    let cells = vec2<f32>(first - f.cell) + 0.5 * wide - f.part;
    let shape = spline(draw.slot, vec2<f32>(at), wide);
    let there = loose_place(f, cells, loose_over_eye(top) + shape.x);
    let left = stays(distance(there.at, loose_layer.eye.xyz));
    var lower = lies.depth * (1.0 - left);
    // The side of a level hangs down behind the next one's.
    if hangs { lower += min(lies.depth, loose_edge(wide)); }
    let world = there.at - there.up * lower;

    // A cell lower than those around it sees less of the sky.
    let sky = clamp(1.0 - 4.0 * shape.x / (0.05 * wide), 0.5, 1.0);

    var out: LooseVertex;
    out.world = world;
    out.clip = cameras[0].view_proj * vec4<f32>(world, 1.0);
    out.normal = there.up;
    out.cells = cells;
    out.at = vec2<f32>(at);
    out.lies = vec4<f32>(lies.depth * left, lies.firm, lies.wet, sky);
    out.draw = instance;
    return out;
}

/// How much sky a corner of a cube's top sees past the three cubes around it.
fn loose_corner_sky(slot: u32, at: vec2<i32>, corner: vec2<i32>, top: i32) -> f32 {
    let out = corner * 2 - 1;
    let ways = array<vec2<i32>, 3>(vec2<i32>(out.x, 0), vec2<i32>(0, out.y), out);
    var hidden = 0.0;
    for (var n = 0; n < 3; n++) {
        hidden += clamp(f32(cubes_top(slot, at + ways[n]) - top) / f32(3 * CUBE), 0.0, 1.0);
    }
    return 1.0 - 0.27 * hidden;
}

@vertex
fn vs_cubes(@builtin(vertex_index) vertex: u32, @builtin(instance_index) instance: u32) -> LooseVertex {
    let draw = draws[instance];
    let level = draw.level_face & 0xffu;
    let face = draw.level_face >> 8u;
    // 33 x 33 cells, the first of each way only for its side toward the next;
    // three sides each, of four corners.
    let on = vec2<i32>(i32((vertex >> 4u) & 63u), i32((vertex >> 10u) & 63u)) - 1;
    let side = (vertex >> 2u) & 3u;
    let corner = vec2<i32>(i32(vertex & 1u), i32((vertex >> 1u) & 1u));
    let at = loose_quarter(draw.slot) + on;
    var here = sample_at(draw.slot, at);
    let lies = here.y;
    let ground = bitcast<i32>(here.x) - i32(lies & 0xffffu);
    let top = ground + cubes_high(lies);
    var step_to = corner;
    var high = top;
    var shown = lies;
    // What was trodden down sees less of it between its walls.
    let sunk = f32(i32(loose_layer.cover & 0xffffu) - i32(lies & 0xffffu)) * LOOSE_UNIT;
    var sky = 1.0 - 0.55 * clamp(sunk / 0.15, 0.0, 1.0);
    if side == 0u {
        // Its top.
        if any(on < vec2<i32>(0)) || top == ground || ground < NOWHERE { return loose_nothing(); }
        sky *= loose_corner_sky(draw.slot, at, corner, top);
    } else {
        let ahead = select(vec2<i32>(0, 1), vec2<i32>(1, 0), side == 1u);
        if (side == 1u && on.y < 0) || (side == 2u && on.x < 0) { return loose_nothing(); }
        let next = sample_at(draw.slot, at + ahead);
        let next_ground = bitcast<i32>(next.x) - i32(next.y & 0xffffu);
        let next_top = next_ground + cubes_high(next.y);
        // The higher one's side, down to the lower one or to its own ground.
        let own = top > next_top;
        high = max(top, next_top);
        var low = max(min(top, next_top) - CUBE, select(next_ground, ground, own));
        let foot = low;
        // The next level's cubes end elsewhere: down behind them.
        let edge = select(on.y, on.x, side == 1u);
        if edge < 0 || edge == LOOSE_HALF - 1 { low = min(low, min(top, next_top) - (CUBE << level)); }
        if high <= low || high < NOWHERE { return loose_nothing(); }
        if !own { shown = next.y; }
        step_to = ahead + corner.x * (vec2<i32>(1, 1) - ahead);
        // Darker toward its foot.
        if corner.y == 0 {
            sky *= 1.0 - 0.6 * clamp(f32(high - foot) / f32(4 * CUBE), 0.25, 1.0);
            high = low;
        }
        here.x = select(1u, 0u, own);
    }
    let wide = f32(1u << level);
    let first = (draw.at * 64 + at + step_to) << vec2<u32>(level);
    let f = loose_layer.faces[face];
    let cells = vec2<f32>(first - f.cell) - f.part;
    let what = loose_lies(shown);
    let there = loose_place(f, cells, loose_over_eye(high));
    let left = stays(distance(there.at, loose_layer.eye.xyz));
    let world = there.at - there.up * ((what.depth + 0.0125) * (1.0 - left));
    var normal = there.up;
    if side == 1u { normal = normalize(there.along_a); }
    if side == 2u { normal = normalize(there.along_b); }
    if side != 0u && here.x == 1u { normal = -normal; }

    var out: LooseVertex;
    out.world = world;
    out.clip = cameras[0].view_proj * vec4<f32>(world, 1.0);
    out.normal = normal;
    // Within the cell, so that all of a cube is one cell's.
    out.cells = cells + (vec2<f32>(0.5) - vec2<f32>(step_to)) * wide * 0.98;
    out.lies = vec4<f32>(max(what.depth, 0.0125), what.firm, what.wet, sky);
    out.draw = instance;
    return out;
}

override HELIO_VIEW_CLIP: bool = false;

/// What a pixel shows, and how it moved (`gbuffer_motion`).
struct LooseShaded {
    surface: SurfaceData,
    motion: vec4<f32>,
}

fn loose_smooth(in: LooseVertex) -> LooseShaded {
    // Where hardly any lies the ground itself is seen, with what the cover
    // puts on it.
    if in.lies.x < 0.002 { discard; }
    let pixel_wide = max(length(fwidth(in.cells)), 1e-3);
    let draw = draws[in.draw];
    let wide = f32(1u << (draw.level_face & 0xffu));
    let there = loose_place(loose_layer.faces[draw.level_face >> 8u], in.cells, 0.0);
    let rises = spline(draw.slot, in.at, wide).yz / wide;
    return loose_shaded(in, there, loose_out(there, rises), pixel_wide);
}

/// It keeps every pixel, so that one behind another is not worked out.
fn loose_cubes(in: LooseVertex) -> LooseShaded {
    let pixel_wide = max(length(fwidth(in.cells)), 1e-3);
    let there = loose_place(loose_layer.faces[draws[in.draw].level_face >> 8u], in.cells, 0.0);
    return loose_shaded(in, there, normalize(in.normal), pixel_wide);
}

fn loose_shaded(in: LooseVertex, there: LoosePlace, shape: vec3<f32>, pixel_wide: f32) -> LooseShaded {
    if HELIO_VIEW_CLIP && helio_view_clipped(cameras[0].view_info.y, cameras[0].clip_plane, in.world) { discard; }
    let f = loose_layer.faces[draws[in.draw].level_face >> 8u];
    let on = f.part + in.cells;
    let whole = floor(on);
    let cell = f.cell + vec2<i32>(whole);
    let lies = LooseLies(in.lies.x, in.lies.y, in.lies.z);
    let level = draws[in.draw].level_face & 0xffu;
    let flies = loose_flies(wind, loose_layer.stuff, lies, in.world, there.up, pixel_wide * 0.025);
    let look = loose_under(loose_look(loose_layer.stuff, lies, cell, on - whole, pixel_wide), loose_layer.stuff, flies);
    var surface = loose_shown(there, shape, look, cell, level, pixel_wide);
    surface.ao = in.lies.w;
    // Where grains hide the ground, what is seen there came with the air.
    let came = select(vec3<f32>(0.0), wind.scales[0].moved * wind.scales[0].size, flies > 0.3);
    let before = cameras[0].prev_view_proj * vec4<f32>(in.world - came, 1.0);
    let motion = gbuffer_motion(cameras[0].proj, cameras[0].view, in.clip.xy, in.clip.z, in.world, before, loose_layer.screen, 0u);
    return LooseShaded(surface, motion);
}
