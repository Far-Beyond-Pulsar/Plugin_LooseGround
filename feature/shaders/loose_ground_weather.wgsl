//! What lies where nobody trod, from what the weather did to the land: as
//! `helio_loose_ground_api::weather::Weathered::lies` says it, which a test
//! compares. Whoever uses it binds the layer as `loose_layer` and gives a place of
//! the land all round a planet (`loose_land_at`).

/// Places along a face of the land.
const LOOSE_LANDS: i32 = 49;
const LOOSE_FREEZES: f32 = 273.15;
const LOOSE_SUMMER: f32 = LOOSE_FREEZES + 10.0;
/// How far (m) what is known around the eye goes, and from where on it is the
/// land's.
const LOOSE_NEAR: vec2<f32> = vec2<f32>(1500.0, 15000.0);

fn loose_part(none: f32, all: f32, x: f32) -> f32 {
    return clamp((x - none) / (all - none), 0.0, 1.0);
}

/// What lies (as a sample's `lies`) `height` metres up on `land`: the warmth of
/// its days at height 0 (K), its snow (kg/m²) and how wet its soil is.
fn loose_weathered(land: vec3<f32>, height: f32) -> u32 {
    let warmth = land.x - loose_layer.lapse * height;
    let soaked = land.z;
    var load = 1.0e6;
    var firm = 0.0;
    var wet = 0.0;
    switch loose_layer.stuff {
        case LOOSE_MUD: {
            let frozen = loose_part(LOOSE_FREEZES, LOOSE_FREEZES - 3.0, warmth);
            firm = max(loose_part(0.3, 0.05, soaked), frozen);
            wet = loose_part(0.05, 0.7, soaked) * (1.0 - frozen);
        }
        case LOOSE_SAND: {
            wet = soaked * soaked;
        }
        default: {
            let stays = loose_part(LOOSE_FREEZES + 3.0, LOOSE_FREEZES - 3.0, warmth);
            let summer = max(land.x, LOOSE_SUMMER) - loose_layer.lapse * height;
            let years = loose_part(LOOSE_FREEZES - 5.0, LOOSE_FREEZES - 12.0, summer);
            load = land.y * stays + 500.0 * years * loose_part(0.0, 0.1, soaked);
            wet = loose_part(LOOSE_FREEZES - 0.5, LOOSE_FREEZES + 3.0, warmth);
        }
    }
    let most = loose_layer.most;
    let depth = min(u32(load * loose_layer.deep / LOOSE_UNIT), most & 0xffffu);
    let firmer = max(u32(firm * 255.0 + 0.5), (most >> 16u) & 0xffu);
    return depth | (firmer << 16u) | (u32(wet * 255.0 + 0.5) << 24u);
}

/// The land around cell `cell` of a face, `part` further.
fn loose_land(face: u32, cell: vec2<i32>, part: vec2<f32>) -> vec3<f32> {
    let last = LOOSE_LANDS - 1;
    // The edges of a face are an eighth of a circle from its middle.
    let turn = (vec2<f32>(cell) + part) * loose_layer.cell / 0.78539816;
    let on = clamp((turn * 0.5 + 0.5) * f32(last), vec2<f32>(0.0), vec2<f32>(f32(last)));
    let first = min(vec2<i32>(on), vec2<i32>(last - 1));
    let p = on - vec2<f32>(first);
    let at = (i32(face) * LOOSE_LANDS + first.y) * LOOSE_LANDS + first.x;
    let low = mix(loose_land_at(at), loose_land_at(at + 1), p.x);
    let high = mix(loose_land_at(at + LOOSE_LANDS), loose_land_at(at + LOOSE_LANDS + 1), p.x);
    return mix(low, high, p.y);
}

/// What lies at a place `away` metres from the eye where nobody trod.
fn loose_untrodden(spot: LooseSpot, cell: vec2<i32>, part: vec2<f32>, away: f32) -> u32 {
    if loose_layer.deep == 0.0 { return loose_layer.cover; }
    var land = loose_layer.near.xyz;
    if loose_layer.near.w > 0.0 && away > LOOSE_NEAR.x {
        let far = smoothstep(LOOSE_NEAR.x, LOOSE_NEAR.y, away);
        land = mix(land, loose_land(spot.face, cell, part), far);
    }
    return loose_weathered(land, loose_layer.high + spot.over);
}
