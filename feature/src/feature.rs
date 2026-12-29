//! Loose ground as a feature of the frame.

use helio_feature_api::{pass_node, Feature, FeatureRegistrar};
use helio_frame_api::rays::stream::RegisterRayTracer;
use helio_frame_api::{FrameNode, Phase};

use crate::frame::SharedFrame;
use crate::pass::{CoverPorts, SurfacePorts};
use crate::{CoverPass, Reach, SurfacePass};

/// Draws the layers a scene publishes (`helio_loose_ground_api::LOOSE_LAYERS`).
#[derive(Clone, Copy, Debug, Default)]
pub struct LooseGroundFeature {
    pub reach: Reach,
}

impl Feature for LooseGroundFeature {
    fn id(&self) -> &'static str {
        "helio.loose_ground"
    }

    fn register(&self, registrar: &mut FeatureRegistrar<'_>) {
        registrar.swappable::<SurfacePass>();
        registrar.swappable::<CoverPass>();
        registrar.ray_tracer(crate::rays::tracer());
        let reach = self.reach;
        registrar.node(
            pass_node(
                "loose_ground",
                "Geometry: Loose Ground",
                "Passes: Geometry",
                "Snow, mud and sand near the eye, as a surface over the ground with the footprints and tracks in it.",
                move |build| {
                    helio_frame_api::wind::request(build)?;
                    let view = helio_frame_api::view::view_of(build.env);
                    let frame = build.env.shared(SharedFrame::default).clone();
                    build.graph.add_pass(Box::new(SurfacePass::new(frame, view, reach)));
                    Ok(())
                },
            )
            .with_ports::<SurfacePorts>()
            .drawer(Phase::GBuffer, 60),
        );
        registrar.node(
            pass_node(
                "loose_ground_cover",
                "Geometry: Loose Ground Cover",
                "Passes: Geometry",
                "The colour of snow, mud or sand on everything that is open to the sky.",
                |build| {
                    helio_frame_api::wind::request(build)?;
                    let frame = build.env.shared(SharedFrame::default).clone();
                    build.graph.add_pass(Box::new(CoverPass::new(frame)));
                    Ok(())
                },
            )
            .with_ports::<CoverPorts>()
            // After every surface, before the decals.
            .drawer(Phase::GBuffer, 90),
        );
    }
}
