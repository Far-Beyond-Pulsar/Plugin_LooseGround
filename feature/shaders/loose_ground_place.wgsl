//! Where a cell of loose ground is, and which cell a place is in, on flat
//! ground and round a planet. Everything is told from the eye: a planet's
//! middle is too far away for 32 bits to hold a footprint, but how far a thing
//! is from the eye is not, and these keep that as exact as it came. Whoever
//! uses it binds the layer as `loose_layer`.

/// A face of the ground as the eye has it (`frame::GpuFace`).
struct LooseFace {
    /// The way its first cells go, and the tangent of the eye's angle that way.
    a: vec4<f32>,
    b: vec4<f32>,
    /// Up in its middle, and how far that way the eye is from the planet's.
    up: vec4<f32>,
    /// The eye from the planet's middle, along a and b.
    eye_at: vec2<f32>,
    /// The eye's cell, and where in it.
    part: vec2<f32>,
    cell: vec2<i32>,
    /// Whether the eye is over it.
    near: u32,
    _pad: u32,
}

/// A layer as the eye has it (`frame::GpuLayer`).
struct LooseLayer {
    faces: array<LooseFace, 6>,
    /// The eye in the frame, and how far it is from the planet's middle (0 on
    /// flat ground).
    eye: vec4<f32>,
    /// Metres, or radians round a planet.
    cell: f32,
    /// How high the eye is over 0 of the heights (1/64 mm), and what is left.
    height: i32,
    height_part: f32,
    stuff: u32,
    cubes: u32,
    /// What lies where nothing else is known.
    cover: u32,
    /// Entries of the table, less one. It is a power of two.
    mask: u32,
    levels: u32,
    /// Where the near surface begins to sink away, and where it is gone (m).
    sink: vec2<f32>,
    screen: vec2<f32>,
    /// The slot of the authored space it is in.
    space: u32,
    /// What it takes to know what the weather leaves (`loose_ground_weather`):
    /// how much colder each metre up is (K), how deep a kg/m² lies (m, 0
    /// without weather), and the most that lies anywhere.
    lapse: f32,
    deep: f32,
    most: u32,
    /// The land around the eye, and 1 if `loose_land_at` has the rest.
    near: vec4<f32>,
    /// How high the eye is over 0 of the heights, m.
    high: f32,
}

const LOOSE_UNIT: f32 = 1.0 / 64000.0;

/// How far `top` (1/64 mm) is over the eye, in metres.
fn loose_over_eye(top: i32) -> f32 {
    return f32(top - loose_layer.height) * LOOSE_UNIT - loose_layer.height_part;
}

/// A place in the frame, and which way is up there.
struct LoosePlace {
    at: vec3<f32>,
    up: vec3<f32>,
    /// A cell's sides there.
    along_a: vec3<f32>,
    along_b: vec3<f32>,
}

/// The tangents of two angles, and the angles of two tangents. A graphics
/// card may answer these to a few thousandths of a percent, by which a cell a
/// kilometre away is not where it was; small ones are exact here.
fn loose_tan(x: vec2<f32>) -> vec2<f32> {
    let q = x * x;
    let small = x * (1.0 + q * (1.0 / 3.0 + q * (2.0 / 15.0 + q * (17.0 / 315.0))));
    return select(tan(x), small, abs(x) < vec2<f32>(0.1));
}

fn loose_atan(x: vec2<f32>) -> vec2<f32> {
    let q = x * x;
    let small = x * (1.0 - q * (1.0 / 3.0 - q * (1.0 / 5.0 - q * (1.0 / 7.0))));
    return select(atan(x), small, abs(x) < vec2<f32>(0.1));
}

/// The place `cells` from the eye's on face `f`, `over` metres over the eye.
fn loose_place(f: LooseFace, cells: vec2<f32>, over: f32) -> LoosePlace {
    let eye = loose_layer.eye;
    let cell = loose_layer.cell;
    if eye.w == 0.0 {
        let to = f.a.xyz * (cells.x * cell) + f.b.xyz * (cells.y * cell) + f.up.xyz * over;
        return LoosePlace(eye.xyz + to, f.up.xyz, f.a.xyz * cell, f.b.xyz * cell);
    }
    // From the tangent t of the eye's angle to that of one `turn` further.
    let turn = cells * cell;
    let t = vec2<f32>(f.a.w, f.b.w);
    let s = loose_tan(turn);
    let d = s * (1.0 + t * t) / (1.0 - t * s);
    let q = t + d;
    let long0 = sqrt(1.0 + dot(t, t));
    let long = sqrt(1.0 + dot(q, q));
    // The way out there, less the eye's: the difference first, which is small.
    let more = dot(d, t + q) / (long + long0);
    let toward = (vec3<f32>(d, 0.0) - vec3<f32>(t, 1.0) * (more / long0)) / long;
    let way = vec3<f32>(q, 1.0) / long;
    let local = toward * eye.w + way * over;
    let sides = mat3x3<f32>(f.a.xyz, f.b.xyz, f.up.xyz);
    let up = sides * way;
    let grows = (1.0 + q * q) * (cell * (eye.w + over) / long);
    return LoosePlace(
        eye.xyz + sides * local, up,
        (f.a.xyz - up * way.x) * grows.x,
        (f.b.xyz - up * way.y) * grows.y);
}

/// Where a place of the frame is on the ground.
struct LooseSpot {
    face: u32,
    /// From the eye's, in cells. On a face that the eye is not over, from its
    /// middle.
    cells: vec2<f32>,
    /// Metres over the eye.
    over: f32,
    up: vec3<f32>,
}

fn loose_spot(at: vec3<f32>) -> LooseSpot {
    let d = at - loose_layer.eye.xyz;
    let far = loose_layer.eye.w;
    if far == 0.0 {
        let f = loose_layer.faces[0];
        return LooseSpot(0u, vec2<f32>(dot(d, f.a.xyz), dot(d, f.b.xyz)) / loose_layer.cell, dot(d, f.up.xyz), f.up.xyz);
    }
    // The face that looks most toward it. They go two by two: X, Y, Z.
    var face = 0u;
    var most = -1.0;
    for (var n = 0u; n < 6u; n++) {
        let out = dot(d, loose_layer.faces[n].up.xyz) + loose_layer.faces[n].up.w;
        if out > most {
            most = out;
            face = n;
        }
    }
    let f = loose_layer.faces[face];
    let to = vec3<f32>(dot(d, f.a.xyz), dot(d, f.b.xyz), dot(d, f.up.xyz));
    let eye = vec3<f32>(f.eye_at, f.up.w);
    let whole = eye + to;
    var turn: vec2<f32>;
    if f.near != 0u {
        let t = vec2<f32>(f.a.w, f.b.w);
        // How much the tangents grow, without taking large numbers from each other.
        let more = (to.xy - t * to.z) / (f.up.w + to.z);
        // From high up a place may be more than a right angle further round.
        let grows = 1.0 + t * (t + more);
        turn = select(atan2(more, grows), loose_atan(more / grows), grows > vec2<f32>(0.1));
    } else {
        turn = atan(whole.xy / whole.z);
    }
    let long = length(whole);
    let over = (2.0 * dot(eye, to) + dot(to, to)) / (long + far);
    let up = (f.a.xyz * whole.x + f.b.xyz * whole.y + f.up.xyz * whole.z) / long;
    return LooseSpot(face, turn / loose_layer.cell, over, up);
}

/// What lies at a sample (`helio_loose_ground_api::Sample`), in metres and
/// shares of 1.
struct LooseLies {
    depth: f32,
    firm: f32,
    wet: f32,
}

fn loose_lies(lies: u32) -> LooseLies {
    return LooseLies(
        f32(lies & 0xffffu) * LOOSE_UNIT,
        f32((lies >> 16u) & 0xffu) / 255.0,
        f32(lies >> 24u) / 255.0);
}
