//! What the plugin registers for a game (and the editor).

use engine_backend::scene::game_hooks::BeforeSaveRegistration;
use engine_backend::scene::{ClassSpec, ComponentsBuilder};
use loose_ground_component::{
    LooseGroundComponent, LooseGroundMarksComponent, kept, marks, settings, wet,
};
use pulsar_world_registry::systems::COMPONENTS;
use pulsar_world_registry::{Presentation, System};

/// What trod on the ground, once a frame, after the component lifecycles.
const SYSTEMS: &[System] =
    &[System::new("pulsar.loose_ground.marks", marks::update).after(&[COMPONENTS])];

pub(crate) fn build(p: &mut pulsar_plugins::PluginBuilder) {
    p.components().class::<LooseGroundComponent>(ClassSpec {
        systems: SYSTEMS,
        ..ClassSpec::default()
    });
    // What a saved game keeps of the marks. The plugin makes these.
    p.components()
        .class::<LooseGroundMarksComponent>(ClassSpec {
            presentation: Presentation::Internal,
            ..ClassSpec::default()
        });
    p.add(BeforeSaveRegistration {
        origin: p.origin(),
        name: "loose_ground.marks",
        before_save: kept::before_save,
    });
    p.add(pulsar_treads::soft::SoftGroundRegistration {
        origin: p.origin(),
        name: "loose_ground",
        grounds: marks::soft,
    });
    p.add(pulsar_treads::soft::SoftGroundRegistration {
        origin: p.origin(),
        name: "loose_ground.wet",
        grounds: wet::soft,
    });
    p.add(pulsar_settings::project::ProjectSettingsRegistration {
        origin: p.origin(),
        name: "loose_ground.simulation",
        register: settings::register,
    });
}
