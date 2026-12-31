//!use helio_prelude
//!use frame_surface
//!use frame_ray_stream
//!use frame_ray_surface
//!use loose_ground_place
//!use loose_ground_noise
//!use loose_ground_look
//!use loose_ground_patches
//!use loose_ground_table
//! The frame's rays against the loose ground: the walls of a footprint keep
//! the sun out of it, and light comes back from snow as from what lies under
//! it. A ray goes from patch to patch, past those it stays above, and in the
//! others from cell to cell, against the same smooth top or cubes as are
//! drawn.

@group(0) @binding(0) var<uniform> loose_layer: LooseLayer;
@group(0) @binding(1) var<storage, read> samples: array<vec2<u32>>;
@group(0) @binding(2) var<storage, read> table: array<vec4<u32>>;
/// The highest top of each patch of the pool (`frame::Shown::tops`).
@group(0) @binding(3) var<storage, read> tops: array<i32>;
/// This tracer's number in the hits it writes.
@group(0) @binding(4) var<uniform> tracer: vec4<u32>;
@group(0) @binding(5) var<storage, read> ray_header: RayStreamHeader;
@group(0) @binding(6) var<storage, read> stream_rays: array<SceneRay>;
@group(0) @binding(7) var<storage, read_write> stream_hits: array<SceneHit>;
@group(0) @binding(8) var<storage, read_write> stream_surfaces: array<SceneSurface>;

fn loose_table(index: u32) -> vec4<u32> { return table[index]; }

/// Cells a ray looks at before it goes on in the next level's, which are
/// twice as wide, and how often. What a footprint shades is near it: this is
/// 5 m from the finest cells.
const CELLS: u32 = 32u;
const COARSER: u32 = 3u;
/// Patches a ray goes through, above them or in them.
const PATCHES: u32 = 24u;

/// Where a ray meets a layer.
struct LooseHit {
    /// 0: nowhere.
    t: f32,
    level: u32,
    slot: u32,
    face: u32,
    /// Where in the patch, in its cells.
    at: vec2<f32>,
    /// The way out of a cube's side there; 0 on a top.
    side: vec2<f32>,
}

/// The stretch of a ray in a patch: where it is in the patch's cells and how
/// high over the eye, `s` metres on.
struct LooseRun {
    at: vec2<f32>,
    rate: vec2<f32>,
    over: f32,
    rise: f32,
    /// Round a planet the ground falls away under it.
    bend: f32,
    away: vec3<f32>,
}

fn run_over(run: LooseRun, s: f32) -> f32 {
    return run.over + s * (run.rise + s * run.bend);
}

/// How far the drawn top is lowered `s` on, for `depth`.
fn sunk(run: LooseRun, dir: vec3<f32>, s: f32, depth: f32) -> f32 {
    return depth * (1.0 - stays(length(run.away + dir * s)));
}

/// How high `over` is over the smooth top.
fn over_smooth(slot: u32, at: vec2<f32>, wide: f32, over: f32, depth: f32) -> f32 {
    let on = at - 0.5;
    let nearest = vec2<i32>(floor(at));
    let top = max(bitcast<i32>(sample_at(slot, nearest).x), NOWHERE);
    return over - loose_over_eye(top) - spline(slot, on, wide).x + depth;
}

fn trace_loose(ray: SceneRay, reach: f32) -> LooseHit {
    var hit = LooseHit(0.0, 0u, 0u, 0u, vec2<f32>(0.0), vec2<f32>(0.0));
    if (scene_ray_mask(ray) & RAY_MASK_STATIC) == 0u || !scene_ray_sees_space(ray, loose_layer.space) { return hit; }
    // Past the last level drawn as a surface there is none of it.
    let from_eye = ray.origin - loose_layer.eye.xyz;
    let toward = dot(from_eye, ray.dir);
    let gone = loose_layer.sink.y;
    let inside = toward * toward - dot(from_eye, from_eye) + gone * gone;
    if inside <= 0.0 { return hit; }
    let half = sqrt(inside);
    var t = max(0.0, -toward - half);
    let end = min(reach, -toward + half);
    let metres = loose_layer.cell * select(loose_layer.eye.w, 1.0, loose_layer.eye.w == 0.0);
    var cells_left = CELLS;
    var coarser = 0u;
    var least = 0u;
    for (var n = 0u; n < PATCHES && t < end; n++) {
        let spot = loose_spot(ray.origin + ray.dir * t);
        let f = loose_layer.faces[spot.face];
        let cell = f.cell + vec2<i32>(floor(f.part + spot.cells));
        // As fine as the ray tells apart, and as there is.
        let told = u32(clamp(log2(max(scene_ray_footprint(ray, t) / metres, 1.0)), 0.0, 15.0));
        var level = max(least, told);
        var slot = EMPTY;
        for (; level < loose_layer.levels; level++) {
            slot = find(level | (spot.face << 8u), cell >> vec2<u32>(level + 6u));
            if slot != EMPTY { break; }
        }
        if slot == EMPTY { return hit; }
        let wide = f32(1u << level);
        let first = (cell >> vec2<u32>(level + 6u)) << vec2<u32>(level + 6u);
        let there = loose_place(f, spot.cells, spot.over);
        // How many cells a metre of the ray goes, of ways that lean against
        // each other off the middle of a planet's face.
        let aa = dot(there.along_a, there.along_a);
        let bb = dot(there.along_b, there.along_b);
        let ab = dot(there.along_a, there.along_b);
        let on = vec2<f32>(dot(ray.dir, there.along_a), dot(ray.dir, there.along_b));
        var run: LooseRun;
        run.at = (vec2<f32>(f.cell - first) + f.part + spot.cells) / wide;
        run.rate = vec2<f32>(on.x * bb - on.y * ab, on.y * aa - on.x * ab) / ((aa * bb - ab * ab) * wide);
        run.over = spot.over;
        run.rise = dot(ray.dir, spot.up);
        let far = loose_layer.eye.w;
        run.bend = select((1.0 - run.rise * run.rise) / (2.0 * max(far, 1.0)), 0.0, far == 0.0);
        run.away = from_eye + ray.dir * t;
        // To the side it leaves by.
        let ahead = select(run.at, 64.0 - run.at, run.rate > vec2<f32>(0.0));
        let sides = max(ahead, vec2<f32>(0.0)) / max(abs(run.rate), vec2<f32>(1e-9));
        let leaves = min(min(sides.x, sides.y), end - t);
        // Nothing of the patch is higher than this: a smooth top stays under
        // the samples around it, and a cube is at most half of one over its.
        let high = loose_over_eye(tops[slot]) + 0.0125;
        var s = 0.0;
        if run.over > high {
            if run.rise >= 0.0 { s = leaves; } else { s = min((high - run.over) / run.rise, leaves); }
        }
        // A little over the side, so that the next patch is looked for there.
        let next = leaves + 0.02 * wide * metres;
        if s >= leaves {
            t += next;
            continue;
        }
        let step_to = vec2<i32>(select(vec2<f32>(-1.0), vec2<f32>(1.0), run.rate > vec2<f32>(0.0)));
        let a_cell = 1.0 / max(abs(run.rate), vec2<f32>(1e-9));
        let begin = clamp(run.at + run.rate * s, vec2<f32>(0.0), vec2<f32>(63.9999));
        var at = vec2<i32>(floor(begin));
        var to_side = s + select(begin - vec2<f32>(at), vec2<f32>(at + 1) - begin, step_to > vec2<i32>(0)) * a_cell;
        var side = vec2<f32>(0.0);
        // The top as drawn is a little beside the one through every place.
        let lower = 0.003 * wide;
        var over = run_over(run, s);
        // How far it was over the top; 1 where only that it was is known.
        var before = 1.0;
        if loose_layer.cubes == 0u && run.over <= high {
            before = over_smooth(slot, begin, wide, over, lower + sunk(run, ray.dir, s, loose_lies(sample_at(slot, at).y).depth));
        }
        // What is drawn where a level ends may lie that much under the finer
        // top beside it (`loose_edge`): light that comes from there starts on it.
        if t == 0.0 && s == 0.0 && before <= 0.0 && before > -loose_edge(wide) - lower {
            run.over -= before - 1e-5;
            over = run.over;
            before = 1e-5;
        }
        loop {
            let leaves_cell = min(min(to_side.x, to_side.y), leaves);
            let after_over = run_over(run, leaves_cell);
            let here = sample_at(slot, at);
            let top = bitcast<i32>(here.x);
            let lies = here.y & 0xffffu;
            let lowest = min(over, after_over);
            if loose_layer.cubes != 0u {
                let ground = loose_over_eye(top - i32(lies));
                let depth = f32(cubes_high(here.y)) * LOOSE_UNIT;
                let cube = ground + depth - sunk(run, ray.dir, s, depth + 0.0125);
                // The cell a ray starts in is its own cube's.
                let own = s == 0.0 && n == 0u;
                if top > NOWHERE && depth > 0.0 && lowest < cube && max(over, after_over) > ground && !(own && over < cube) {
                    let on_top = over > cube;
                    let more = select(0.0, (over - cube) / max(over - after_over, 1e-9) * (leaves_cell - s), on_top);
                    hit = LooseHit(max(t + s + more, 1e-5), level, slot, spot.face, vec2<f32>(at) + 0.5, select(side, vec2<f32>(0.0), on_top));
                    return hit;
                }
            } else if lowest > loose_over_eye(top) + 0.1 * wide || top <= NOWHERE {
                before = 1.0;
            } else {
                let depth = f32(lies) * LOOSE_UNIT;
                let to = run.at + run.rate * leaves_cell;
                let after = over_smooth(slot, clamp(to, vec2<f32>(at), vec2<f32>(at) + 0.9999), wide, after_over,
                    lower + sunk(run, ray.dir, leaves_cell, depth));
                // From over it into it, or out of the ground under it.
                let into = before > 0.0 && after <= 0.0;
                let within = before <= 0.0 && before > -depth;
                let out = before <= -depth && after > -depth;
                if depth >= 0.002 && (into || within || out) {
                    if into && before == 1.0 {
                        let from_at = clamp(run.at + run.rate * s, vec2<f32>(at), vec2<f32>(at) + 0.9999);
                        before = max(over_smooth(slot, from_at, wide, over, lower + sunk(run, ray.dir, s, depth)), 0.0);
                    }
                    let part = select(0.0, before / max(before - after, 1e-9), into);
                    let where_to = mix(s, leaves_cell, part);
                    hit = LooseHit(max(t + where_to, 1e-5), level, slot, spot.face, run.at + run.rate * where_to, vec2<f32>(0.0));
                    return hit;
                }
                before = after;
            }
            s = leaves_cell;
            over = after_over;
            if s >= leaves { break; }
            // Up over all of the patch, and still rising.
            if over > high && run.rise + 2.0 * s * run.bend >= 0.0 { break; }
            cells_left--;
            if cells_left == 0u { break; }
            let along_a = to_side.x <= to_side.y;
            let turn = select(vec2<i32>(0, 1), vec2<i32>(1, 0), along_a);
            at += turn * step_to;
            to_side += vec2<f32>(turn) * a_cell;
            side = -vec2<f32>(turn * step_to);
            if any(at < vec2<i32>(0)) || any(at > vec2<i32>(63)) { break; }
        }
        if cells_left == 0u {
            if coarser == COARSER { return hit; }
            coarser++;
            cells_left = CELLS;
            least = level + 1u;
            t += s;
        } else {
            t += next;
        }
    }
    return hit;
}

@compute @workgroup_size(RAY_STREAM_GROUP)
fn loose_occlusion(@builtin(global_invocation_id) id: vec3<u32>) {
    let row = ray_stream_row(id);
    if row >= ray_header.count { return; }
    let ray = stream_rays[row];
    let so_far = stream_hits[row];
    if ray.t_max <= 0.0 || so_far.t > 0.0 { return; }
    let hit = trace_loose(ray, ray.t_max);
    if hit.t <= 0.0 { return; }
    stream_hits[row] = scene_occlusion_at(so_far, vec3<f32>(0.0), hit.t);
}

@compute @workgroup_size(RAY_STREAM_GROUP)
fn loose_nearest(@builtin(global_invocation_id) id: vec3<u32>) {
    let row = ray_stream_row(id);
    if row >= ray_header.count { return; }
    let ray = stream_rays[row];
    if ray.t_max <= 0.0 { return; }
    let hit = trace_loose(ray, scene_hit_reach(ray, stream_hits[row]));
    if hit.t <= 0.0 { return; }
    let f = loose_layer.faces[hit.face];
    let spot = loose_spot(ray.origin + ray.dir * hit.t);
    let there = loose_place(f, spot.cells, spot.over);
    let wide = f32(1u << hit.level);
    let lies = loose_lies(sample_at(hit.slot, vec2<i32>(floor(hit.at))).y);
    var shape = there.up;
    if any(hit.side != vec2<f32>(0.0)) {
        shape = normalize(there.along_a * hit.side.x + there.along_b * hit.side.y);
    } else if loose_layer.cubes == 0u {
        shape = loose_out(there, spline(hit.slot, hit.at - 0.5, wide).yz / wide);
    }
    let on = f.part + spot.cells;
    let whole = floor(on);
    let metres = loose_layer.cell * select(loose_layer.eye.w, 1.0, loose_layer.eye.w == 0.0);
    let told = max(scene_ray_footprint(ray, hit.t) / metres, 1e-3);
    let cell = f.cell + vec2<i32>(whole);
    let look = loose_look(loose_layer.stuff, lies, cell, on - whole, told);
    let surface = loose_shown(there, shape, look, cell, hit.level, told);
    stream_hits[row] = scene_nearest(tracer.x, max(hit.t, 1e-6), false, 0u, 0u, 0u);
    stream_surfaces[row] = scene_surface_pack(surface, shape);
}
