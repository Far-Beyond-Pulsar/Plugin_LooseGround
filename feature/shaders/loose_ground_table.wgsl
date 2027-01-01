//! Which patch of the pool is where (`frame::table`). Whoever uses it binds
//! the layer as `loose_layer` and gives an entry of the table (`loose_table`).

const EMPTY: u32 = 0xffffffffu;

/// `frame::hash`.
fn table_first(level_face: u32, at: vec2<i32>) -> u32 {
    return helio_pcg(bitcast<u32>(at.x) + helio_pcg(bitcast<u32>(at.y) + helio_pcg(level_face)));
}

/// The number of a patch, or `EMPTY`. The table is never more than half full,
/// so there is an end; 16 is further than any lies.
fn find(level_face: u32, at: vec2<i32>) -> u32 {
    var index = table_first(level_face, at) & loose_layer.mask;
    for (var n = 0u; n < 16u; n++) {
        let entry = loose_table(index);
        if entry.w == EMPTY { return EMPTY; }
        if entry.z == level_face && all(bitcast<vec2<i32>>(entry.xy) == at) { return entry.w; }
        index = (index + 1u) & loose_layer.mask;
    }
    return EMPTY;
}
