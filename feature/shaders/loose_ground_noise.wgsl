//! What is uneven in the ground, by whole cells: the same wherever the frame's
//! origin is.

/// 0 to 1, for a cell.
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
