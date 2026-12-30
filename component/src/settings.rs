//! Project Settings > Loose Ground.

use engine_state::settings::{
    ConfigManager, FieldType, NS_PROJECT, NamespaceSchema, SchemaEntry, Validator,
};

/// The project settings owner.
pub const OWNER: &str = "loose_ground";

/// Bytes of a tile: 4 for each cell, and 4 for how high the ground under it is.
const TILE: usize = loose_ground_sim::SIDE * loose_ground_sim::SIDE * 8;
const MEMORY: i64 = 64;

/// The most tiles a layer keeps marks on.
pub fn most_tiles() -> usize {
    let value = engine_state::settings::global_config().get(NS_PROJECT, OWNER, "memory_mb");
    let megabytes = value.ok().and_then(|value| value.as_int().ok());
    (megabytes.unwrap_or(MEMORY).max(1) as usize * (1 << 20)) / TILE
}

/// Register the `project.loose_ground` settings.
pub fn register(config: &'static ConfigManager) {
    let schema = NamespaceSchema::new(
        "Loose Ground",
        "Snow, mud and sand that keep footprints and tracks",
    )
    .setting(
        "memory_mb",
        SchemaEntry::new(
            "How much memory footprints and tracks may take, for each layer. 64 MB is about 3 km \
             of footprints. Beyond that the oldest ones fill up again",
            MEMORY,
        )
        .label("Memory for Tracks (MB)")
        .page("Simulation")
        .field_type(FieldType::Slider {
            min: 8.0,
            max: 1024.0,
            step: 8.0,
        })
        .validator(Validator::int_range(8, 1024)),
    );
    _ = config.register(NS_PROJECT, OWNER, schema);
}
