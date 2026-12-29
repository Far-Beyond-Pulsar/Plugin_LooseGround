//! What the plugin registers for a game (and the editor).

use engine_backend::scene::{ClassSpec, ComponentsBuilder};
use loose_ground_component::{LooseGroundComponent, marks, settings};
use pulsar_world_registry::System;
use pulsar_world_registry::systems::COMPONENTS;

/// What trod on the ground, once a frame, after the component lifecycles.
const SYSTEMS: &[System] =
    &[System::new("pulsar.loose_ground.marks", marks::update).after(&[COMPONENTS])];

pub(crate) fn build(p: &mut pulsar_plugins::PluginBuilder) {
    p.components().class::<LooseGroundComponent>(ClassSpec {
        systems: SYSTEMS,
        ..ClassSpec::default()
    });
    p.add(pulsar_settings::project::ProjectSettingsRegistration {
        origin: p.origin(),
        name: "loose_ground.simulation",
        register: settings::register,
    });
}
