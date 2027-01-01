//! Loose ground as a feature of the frame.

use helio_feature_api::{pass_kind, pass_node, Feature, FeatureRegistrar};
use helio_frame_api::lighting::{lighting_model, model};
use helio_frame_api::rays::stream::RegisterRayTracer;
use helio_frame_api::shelter::Level;
use helio_frame_api::surface_change::{RegisterSurfaceChange, SurfaceChanges};
use helio_frame_api::{FrameNode, Phase};
use helio_light_api::ForwardLighting;

use crate::change::{cover_change, surfaces_say_what_moves, CoverChangePass, CoverChangePorts};
use crate::forward::{SurfaceForwardPass, SurfaceForwardPorts};
use crate::frame::SharedFrame;
use crate::pass::{CoverPorts, SurfacePorts};
use crate::wet::{WetGroundPass, WetGroundPorts, WetMaskPass, WetMaskPorts, WetShared};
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
        registrar.swappable::<WetMaskPass>();
        registrar.swappable::<WetGroundPass>();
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
        registrar.swappable::<SurfaceForwardPass>();
        registrar.node(
            pass_node(
                "loose_ground_forward",
                "Geometry: Lit Loose Ground",
                "Passes: Geometry",
                "Snow, mud and sand near the eye, as a surface that is lit as it is drawn.",
                move |build| {
                    // A graph that says nothing of its lighting has no other light for it.
                    if lighting_model(build.env).is_some_and(|id| id != model::FORWARD) {
                        return Ok(());
                    }
                    helio_frame_api::wind::request(build)?;
                    let view = helio_frame_api::view::view_of(build.env);
                    let frame = build.env.shared(SharedFrame::default).clone();
                    let changed = !SurfaceChanges::of(build.env).is_empty();
                    let room = SurfaceForwardPass::fragment_room(build.env.device, changed);
                    let light = ForwardLighting::of(build.env, room);
                    build.graph.add_pass(Box::new(SurfaceForwardPass::new(
                        build.env.device,
                        (frame, view, reach),
                        light,
                        changed,
                        build.env.scene_format(),
                    )));
                    Ok(())
                },
            )
            .with_ports::<SurfaceForwardPorts>()
            .stands_in_for(&pass_kind("loose_ground"))
            .drawer(Phase::Forward, 60),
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
        if surfaces_say_what_moves() {
            register_cover_change(registrar);
        }
        registrar.node(
            pass_node(
                "wet_ground_mask",
                "Geometry: Wet Ground Mask",
                "Passes: Geometry",
                "How much of the rain is on each pixel, and where puddles stand: what lies open to the sky is wet, what is under a roof is not.",
                |build| {
                    let mut shared = WetShared::new(build.env.device);
                    // A roof is asked for as long as anything is wet.
                    for level in [Level::Near, Level::Far] {
                        shared.is_sheltered = level.request_while(build, shared.wet.clone())?;
                    }
                    *build.env.shared(|| None::<WetShared>) = Some(shared.clone());
                    build.graph.add_pass(Box::new(WetMaskPass::new(shared)));
                    Ok(())
                },
            )
            .with_ports::<WetMaskPorts>()
            // After every solid surface, before what lies loose on them.
            .drawer(Phase::GBuffer, 54),
        );
        registrar.node(
            pass_node(
                "wet_ground",
                "Geometry: Wet Ground",
                "Passes: Geometry",
                "The water on what the rain reaches: darker, smoother, and level where it stands, with rings where drops fall.",
                |build| {
                    let Some(shared) = build.env.shared(|| None::<WetShared>).clone() else {
                        return Err("wet_ground draws what wet_ground_mask says: put that one before it".into());
                    };
                    build.graph.add_pass(Box::new(WetGroundPass::new(shared)));
                    Ok(())
                },
            )
            .with_ports::<WetGroundPorts>()
            .drawer(Phase::GBuffer, 55),
        );
    }
}

/// The cover in the surfaces' own shaders, for a frame that lights them as it
/// draws them. The change and its node belong together: without the change the
/// node would stand in for a cover that nothing makes.
fn register_cover_change(registrar: &mut FeatureRegistrar<'_>) {
    let change = cover_change();
    registrar.swappable::<CoverChangePass>();
    registrar.surface_change(change);
    registrar.node(
        pass_node(
            crate::change::NODE,
            "Geometry: Loose Ground Layers",
            "Passes: Geometry",
            "Lays the layers of snow, mud and sand out for surfaces that are lit as they are drawn: their own shaders take its colour.",
            move |build| {
                // Where the device has no room for changes the cover keeps to the G-buffer.
                if !SurfaceChanges::of(build.env).runs(change.id) {
                    return Ok(());
                }
                helio_frame_api::wind::request(build)?;
                let frame = build.env.shared(SharedFrame::default).clone();
                build.graph.add_pass(Box::new(CoverChangePass::new(frame)));
                Ok(())
            },
        )
        .with_ports::<CoverChangePorts>()
        .stands_in_for(change.gbuffer_node)
        .before_phase(Phase::Forward, 90),
    );
}
