//! What snow, mud and sand look like: the same for the near surface and for
//! the cover further away, so that one goes over into the other.

const LOOSE_SNOW: u32 = 0u;
const LOOSE_MUD: u32 = 1u;
const LOOSE_SAND: u32 = 2u;

struct LooseLook {
    colour: vec3<f32>,
    roughness: f32,
    /// How the small grain leans, along the cells' two ways.
    lean: vec2<f32>,
}

fn loose_grain(at: vec2<i32>, seed: u32) -> f32 {
    let h = helio_pcg(bitcast<u32>(at.x) + helio_pcg(bitcast<u32>(at.y) + seed));
    return f32(h & 0xffffu) / 65535.0;
}

/// Value noise with a feature every `1 << size` cells, -1 to 1, and how it
/// rises, for a cell and where in it.
fn loose_noise(cell: vec2<i32>, part: vec2<f32>, size: u32, seed: u32) -> vec3<f32> {
    let whole = cell >> vec2<u32>(size);
    let p = (vec2<f32>(cell - (whole << vec2<u32>(size))) + part) / f32(1u << size);
    let u = p * p * (3.0 - 2.0 * p);
    let du = 6.0 * p * (1.0 - p);
    let a = loose_grain(whole, seed);
    let b = loose_grain(whole + vec2<i32>(1, 0), seed);
    let c = loose_grain(whole + vec2<i32>(0, 1), seed);
    let d = loose_grain(whole + vec2<i32>(1, 1), seed);
    let k = a - b - c + d;
    return vec3<f32>(
        2.0 * (a + (b - a) * u.x + (c - a) * u.y + k * u.x * u.y) - 1.0,
        2.0 * du * vec2<f32>(b - a + k * u.y, c - a + k * u.x));
}

/// `cell` and `part`: which cell, and where in it. `wide`: how many cells a
/// pixel is there, below which nothing is to be seen.
fn loose_look(stuff: u32, lies: LooseLies, cell: vec2<i32>, part: vec2<f32>, wide: f32) -> LooseLook {
    // Lumps of 80 cm, 20 cm and 5 cm, each only as long as it is wider than
    // two pixels.
    let seen = clamp(vec3<f32>(32.0, 8.0, 2.0) / max(wide, 1e-3) - 1.0, vec3<f32>(0.0), vec3<f32>(1.0));
    let large = loose_noise(cell, part, 5u, 11u) * seen.x;
    let middle = loose_noise(cell, part, 3u, 23u) * seen.y;
    let small = loose_noise(cell, part, 1u, 37u) * seen.z;
    let lumps = large.x * 0.5 + middle.x * 0.3 + small.x * 0.2;
    let wet = lies.wet;
    var out: LooseLook;
    switch stuff {
        case LOOSE_MUD: {
            let dry = mix(vec3<f32>(0.19, 0.125, 0.075), vec3<f32>(0.26, 0.18, 0.115), lumps * 0.5 + 0.5);
            // Water between the grains lets less light back out.
            out.colour = dry * mix(1.0, 0.45, wet);
            // The low places of soaked mud shine first.
            let shine = smoothstep(0.35, 1.0, wet) * (0.75 - 0.25 * lumps);
            out.roughness = mix(0.93, 0.22, shine);
            out.lean = (middle.yz * 0.10 + small.yz * 0.10) * (1.0 - 0.6 * shine) * (1.0 - 0.5 * lies.firm);
        }
        case LOOSE_SAND: {
            let dry = mix(vec3<f32>(0.50, 0.385, 0.245), vec3<f32>(0.62, 0.49, 0.325), lumps * 0.5 + 0.5);
            out.colour = dry * mix(1.0, 0.5, wet);
            out.roughness = mix(0.95, 0.6, wet);
            // Ripples 12 cm apart that wander, gone where something trod:
            // whole ones in the 4096 cells after which they begin again.
            let run = vec2<f32>(cell & vec2<i32>(4095)) + part;
            let phase = (853.0 * run.x + 299.0 * run.y) * (6.2831853 / 4096.0) + large.x * 5.0;
            let fresh = (1.0 - smoothstep(0.05, 0.3, lies.firm)) * (1.0 - wet) * clamp(2.4 / max(wide, 1e-3) - 1.0, 0.0, 1.0);
            out.lean = vec2<f32>(1.0, 0.35) * cos(phase) * 0.16 * fresh + small.yz * 0.05;
        }
        default: {
            let fresh = vec3<f32>(0.90, 0.92, 0.95);
            // Pressed snow is darker and bluer, and wet snow more so.
            let packed = vec3<f32>(0.74, 0.79, 0.86);
            out.colour = mix(fresh, packed, clamp(lies.firm * 0.7 + wet * 0.5, 0.0, 1.0)) * (1.0 + 0.03 * lumps);
            out.roughness = mix(0.88, 0.45, clamp(lies.firm * 0.4 + wet * 0.6, 0.0, 1.0));
            out.lean = large.yz * 0.05 + middle.yz * 0.05 + small.yz * 0.04;
        }
    }
    return out;
}
