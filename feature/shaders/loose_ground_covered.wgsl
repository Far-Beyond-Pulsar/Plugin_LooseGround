//! What of the layer lies on a surface that something else drew: the same for
//! the pass over the G-buffer and for a surface that is lit as it is drawn.
//! Whoever uses it binds the layer as `loose_layer` and the views as `cameras`,
//! and gives a sample of the pool (`loose_sample`), an entry of the table
//! (`loose_table`) and a place of the land (`loose_land_at`).

/// Samples along a patch.
const LOOSE_ROW: i32 = 67;

struct LooseCovered {
    colour: vec3<f32>,
    roughness: f32,
    /// How much of the surface it hides; 0: none lies there.
    part: f32,
}

const LOOSE_BARE: LooseCovered = LooseCovered(vec3<f32>(0.0), 0.0, 0.0);

/// On a surface at `world` that faces `normal`.
fn loose_covered(wind: FrameWind, world: vec3<f32>, normal: vec3<f32>) -> LooseCovered {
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
        let here = loose_sample(slot * u32(LOOSE_ROW * LOOSE_ROW) + u32(at.y * LOOSE_ROW + at.x));
        lies = here.y;
        let ground = loose_over_eye(bitcast<i32>(here.x) - i32(lies & 0xffffu));
        // The ground is drawn in coarser steps further away.
        let about = 0.12 + 0.006 * away + 0.012 * f32(1u << level);
        open = smoothstep(-2.0 * about, -about, spot.over - ground);
        // On what stands over the ground lies as much as anywhere.
        if spot.over - ground > 0.3 + about { lies = select(lies, untrodden, (untrodden & 0xffffu) > (lies & 0xffffu)); }
        break;
    }
    if (lies & 0xffffu) == 0u || open <= 0.0 { return LOOSE_BARE; }
    let what = loose_lies(lies);
    let wide = max(away * 2.0 / (cameras[0].proj[1].y * loose_layer.screen.y) / 0.025, 1e-3);
    let flies = loose_flies(wind, loose_layer.stuff, what, world, spot.up, wide * 0.025);
    let look = loose_under(loose_look(loose_layer.stuff, what, cell, on - whole, wide), loose_layer.stuff, flies);
    // Less on what leans, none on what is upright.
    let level_part = smoothstep(0.35, 0.65, dot(normal, spot.up));
    let grain = loose_grain(cell, 5u) * clamp(2.0 / wide - 1.0, 0.0, 1.0);
    let deep = smoothstep(0.0, 0.02, what.depth - 0.01 * grain);
    let part = open * level_part * deep;
    if part <= 0.004 { return LOOSE_BARE; }
    return LooseCovered(look.colour, look.roughness, part);
}
