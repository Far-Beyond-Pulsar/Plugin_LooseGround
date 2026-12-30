//! What the plugin registers for a game that draws (and the editor).

use engine_backend::subsystems::render::RenderFeatureRegistration;
use helio_pass_loose_ground::LooseGroundFeature;
use loose_ground_component::shown::{self, LooseGroundShown};
use loose_ground_component::wet::{self, WetGround};
use pulsar_world_registry::{ScenePayloadRegistration, SceneSubsystemRegistration};

pub(crate) fn build(p: &mut pulsar_plugins::PluginBuilder) {
    p.add(RenderFeatureRegistration {
        origin: p.origin(),
        features: || helio_feature_api::FeatureSet::new().with(LooseGroundFeature::default()),
        configure: |config| config,
    });

    // Lays what is around whoever looks.
    p.add(SceneSubsystemRegistration {
        origin: p.origin(),
        name: LooseGroundShown::NAME,
        install: |scene| scene.register_subsystem(LooseGroundShown),
    });

    // How wet the rain makes the rest.
    p.add(SceneSubsystemRegistration {
        origin: p.origin(),
        name: WetGround::NAME,
        install: |scene| scene.register_subsystem(WetGround::default()),
    });
    p.add(ScenePayloadRegistration {
        origin: p.origin(),
        key: helio_loose_ground_api::wet::WET_GROUND.key(),
        publish: wet::publish,
        settling: |_| false,
    });

    p.add(ScenePayloadRegistration {
        origin: p.origin(),
        key: helio_loose_ground_api::LOOSE_LAYERS.key(),
        publish: shown::publish,
        settling: shown::settling,
    });
}
