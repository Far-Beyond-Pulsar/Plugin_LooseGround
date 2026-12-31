// The cover on a surface that a drawer is about to light
// (`helio_frame_api::surface_change`): what `loose_ground_cover.wgsl` does to a
// G-buffer, with the same `loose_covered`. The drawer binds `cameras`;
// `loose_covers` and `loose_samples` are the change's own buffers.
//
// `loose_covers` is rows of four words (`change::CoverChangePass`):
//   0                how many layers there are
//   1..9             the wind (`FrameWind`)
//   9..              for each layer the layer itself (`LooseLayer`), a row that
//                    says where its table is, where its land is and where the
//                    next layer is, and then those.

/// The rows of a `LooseLayer`.
const LOOSE_LAYER_ROWS: u32 = 37u;

/// The layer that is looked at.
var<private> loose_layer: LooseLayer;
/// The first rows of its table and its land.
var<private> loose_first: vec2<u32>;

fn loose_table(index: u32) -> vec4<u32> { return loose_covers[loose_first.x + index]; }
fn loose_sample(index: u32) -> vec2<u32> { return loose_samples[index]; }
fn loose_land_at(at: i32) -> vec3<f32> { return loose_row(loose_first.y + u32(at)).xyz; }

fn loose_row(row: u32) -> vec4<f32> { return bitcast<vec4<f32>>(loose_covers[row]); }

fn loose_wind_scale(row: u32) -> WindScale {
    let cell = loose_covers[row];
    return WindScale(
        bitcast<vec3<i32>>(cell.xyz), bitcast<f32>(cell.w),
        loose_row(row + 1u).xyz, 0.0,
        loose_row(row + 2u).xyz, 0.0);
}

fn loose_wind() -> FrameWind {
    let blows = loose_row(1u);
    let scales = array<WindScale, 2>(loose_wind_scale(2u), loose_wind_scale(5u));
    let blown = loose_row(8u);
    return FrameWind(blows.xyz, blows.w, scales, blown.xyz, blown.w);
}

/// Looks at the layer whose rows begin at `row`. Returns where the next one's do.
fn loose_look_at(row: u32) -> u32 {
    let last = row + 30u;
    loose_layer.eye = loose_row(last);
    // Flat ground has one face.
    let faces = select(6u, 1u, loose_layer.eye.w == 0.0);
    for (var n = 0u; n < faces; n++) {
        let first = row + n * 5u;
        let eye = loose_row(first + 3u);
        let cell = loose_covers[first + 4u];
        loose_layer.faces[n] = LooseFace(
            loose_row(first), loose_row(first + 1u), loose_row(first + 2u),
            eye.xy, eye.zw, bitcast<vec2<i32>>(cell.xy), cell.z, 0u);
    }
    let ground = loose_covers[last + 1u];
    loose_layer.cell = bitcast<f32>(ground.x);
    loose_layer.height = bitcast<i32>(ground.y);
    loose_layer.height_part = bitcast<f32>(ground.z);
    loose_layer.stuff = ground.w;
    let kept = loose_covers[last + 2u];
    loose_layer.cubes = kept.x;
    loose_layer.cover = kept.y;
    loose_layer.mask = kept.z;
    loose_layer.levels = kept.w;
    let seen = loose_row(last + 3u);
    loose_layer.sink = seen.xy;
    loose_layer.screen = seen.zw;
    let weather = loose_covers[last + 4u];
    loose_layer.space = weather.x;
    loose_layer.lapse = bitcast<f32>(weather.y);
    loose_layer.deep = bitcast<f32>(weather.z);
    loose_layer.most = weather.w;
    loose_layer.near = loose_row(last + 5u);
    loose_layer.high = loose_row(last + 6u).x;
    let places = loose_covers[row + LOOSE_LAYER_ROWS];
    loose_first = places.xy;
    return places.z;
}

fn surface_change_loose_ground_cover(surface: SurfaceData, world_pos: vec3<f32>, frag_xy: vec2<f32>) -> SurfaceData {
    let count = loose_covers[0].x;
    if count == 0u { return surface; }
    // It falls on what stands still. Leaves and grass sway and keep it.
    if (surface.flags & (SURFACE_FLAG_MOVES | SURFACE_FLAG_TWO_SIDED)) == SURFACE_FLAG_MOVES { return surface; }
    let wind = loose_wind();
    var out = surface;
    var row = 9u;
    for (var n = 0u; n < count; n++) {
        row = loose_look_at(row);
        let covered = loose_covered(wind, world_pos, surface.normal);
        if covered.part <= 0.0 { continue; }
        // The G-buffer's targets hold no colour past 1.
        let under = clamp(out.albedo.rgb, vec3<f32>(0.0), vec3<f32>(1.0));
        out.albedo = vec4<f32>(mix(under, covered.colour, covered.part), out.albedo.a);
        out.roughness = mix(out.roughness, covered.roughness, covered.part);
        out.metallic *= 1.0 - covered.part;
    }
    return out;
}
