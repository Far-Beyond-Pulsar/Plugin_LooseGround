//! The near surface lit as it is drawn ([`SurfaceForwardPass`]): the G-buffer
//! pass's draws, shapes and looks, in a forward frame.

use std::borrow::Cow;

use helio_core::graph::ports::{Buffer, Io, Opt, Port, PortDecl, Ports, Texture, Value};
use helio_core::shader::ShaderSnippet;
use helio_core::{
    Demands, DescriptorContext, PassContext, PortReads, PrepareContext, RenderPass,
    Result as HelioResult, SceneContent, ViewDescription,
};
use helio_frame_api::forward::{color_targets, ForwardTargets, OUTPUT_SNIPPET};
use helio_frame_api::{gbuffer, wind};
use helio_light_api::{ForwardLightPorts, ForwardLighting, FragmentRoom, FORWARD_LIGHT_GROUP};
use helio_loose_ground_api::LOOSE_LAYERS;
use helio_mats::{MaterialBindingConfig, MaterialTable, SceneTextureGroup};

use crate::frame::{Reach, SharedFrame};
use crate::pass::{Drawer, LooseLayers, SurfaceDraw, SURFACE_SNIPPETS};

/// The group of the scene's textures, which what other kinds paint on the
/// surface reads; the light's is the next.
const TEXTURE_GROUP: u32 = 2;
const _: () = assert!(FORWARD_LIGHT_GROUP == TEXTURE_GROUP + 1);

/// The ports of [`SurfaceForwardPass`].
#[derive(Clone, Copy)]
pub struct SurfaceForwardPorts {
    targets: ForwardTargets,
    depth: Port<Texture>,
    layers: LooseLayers,
    wind: Port<Buffer>,
    light: ForwardLightPorts,
    textures: Opt<Value<MaterialTable>>,
}

impl Ports for SurfaceForwardPorts {
    fn declare(io: &mut Io) -> Self {
        Self {
            targets: ForwardTargets::declare(io),
            depth: io.draw("depth", gbuffer::DEPTH),
            layers: io.payload(LOOSE_LAYERS),
            wind: io.optional(wind::FRAME.name, wind::FRAME),
            light: ForwardLighting::declare(io),
            textures: io.maybe("material_textures", helio_mats::MATERIAL_TABLE),
        }
    }
}

/// The forward program before its snippets ([`forward_snippets`]): with the
/// scene's texture table as `textures` describes it, for what other kinds paint
/// on the surface.
pub(crate) fn forward_source(textures: Option<MaterialBindingConfig>) -> String {
    let source = [
        ForwardLighting::MARKERS,
        include_str!("../shaders/loose_ground_forward.wgsl"),
    ]
    .concat();
    match textures {
        Some(binding) => SceneTextureGroup::program_with(binding, &source, TEXTURE_GROUP),
        None => source,
    }
}

/// The snippets of [`forward_source`], lit by `light`
/// ([`ForwardLighting::program_snippets`]).
pub(crate) fn forward_snippets(light: Vec<ShaderSnippet>) -> Vec<ShaderSnippet> {
    let mut all = SURFACE_SNIPPETS.to_vec();
    all.push(OUTPUT_SNIPPET);
    all.extend(light);
    all
}

/// Draws the layers near the eye lit, into the scene colour, the motion and the
/// depth.
pub struct SurfaceForwardPass {
    decls: Vec<PortDecl>,
    io: SurfaceForwardPorts,
    draw: SurfaceDraw,
    light: ForwardLighting,
    /// Without a change of surfaces the program reads no scene texture.
    textures: Option<SceneTextureGroup>,
}

impl SurfaceForwardPass {
    /// What the fragment stage binds beside its light: the cameras, the draws,
    /// the patches and the wind, and where the surfaces are `changed` by other
    /// kinds, the scene's textures.
    pub fn fragment_room(device: &wgpu::Device, changed: bool) -> FragmentRoom {
        let mut room = FragmentRoom {
            storage_buffers: 4,
            sampled_textures: 0,
        };
        if changed {
            room.storage_buffers += SceneTextureGroup::STORAGE_BUFFERS;
            room.sampled_textures +=
                SceneTextureGroup::sampled_textures(MaterialBindingConfig::for_device(device));
        }
        room
    }

    /// Lit by `light` (made for [`Self::fragment_room`] with the same `changed`),
    /// in a graph whose scene colour is `scene_color`.
    pub(crate) fn new(
        device: &wgpu::Device,
        (frame, view, reach): (SharedFrame, ViewDescription, Reach),
        light: ForwardLighting,
        changed: bool,
        scene_color: wgpu::TextureFormat,
    ) -> Self {
        let textures =
            changed.then(|| SceneTextureGroup::new(device, wgpu::ShaderStages::FRAGMENT));
        let binding = changed.then(|| MaterialBindingConfig::for_device(device));
        let drawer = Drawer {
            label: "loose ground forward",
            source: Cow::Owned(forward_source(binding)),
            snippets: forward_snippets(light.program_snippets()),
            targets: color_targets(scene_color).to_vec(),
            groups: vec![
                None,
                textures.as_ref().map(|textures| textures.layout().clone()),
                Some(light.layout().clone()),
            ],
        };
        let (decls, io) = SurfaceForwardPorts::declared(Vec::new());
        Self {
            decls,
            io,
            draw: SurfaceDraw::new(frame, view, reach, drawer),
            light,
            textures,
        }
    }
}

impl RenderPass for SurfaceForwardPass {
    fn name(&self) -> &'static str {
        "LooseGroundForward"
    }

    /// Without layers there is no loose ground, and no pass for it.
    fn is_member(&mut self, scene: &mut SceneContent<'_>) -> bool {
        !self.draw.draws_nothing(scene)
    }

    fn ports(&self) -> &[PortDecl] {
        &self.decls
    }

    fn needs_frame(&self) -> bool {
        self.draw.needs_frame()
    }

    fn render_pass_descriptor<'a>(
        &'a self,
        ctx: &DescriptorContext<'a>,
        storage: &'a mut helio_core::RenderFrameStorage,
    ) -> Option<wgpu::RenderPassDescriptor<'a>> {
        let color_attachments: &'a [Option<wgpu::RenderPassColorAttachment<'a>>] = storage
            .retain_boxed_slice(Box::new(self.io.targets.ports().map(|target| {
                Some(wgpu::RenderPassColorAttachment {
                    view: ctx.ports.view(target),
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: ctx.load_op(target, wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })
            })));
        Some(wgpu::RenderPassDescriptor {
            label: Some("LooseGroundForward"),
            color_attachments,
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: ctx.ports.view(self.io.depth),
                depth_ops: Some(wgpu::Operations {
                    load: ctx.load_op(self.io.depth, helio_core::depth::CLEAR),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        })
    }

    fn declare_frame_demands(&mut self, _ctx: &PrepareContext, demands: &mut Demands<'_>) {
        self.light.demand(&self.io.light, demands);
    }

    fn prepare(&mut self, ctx: &PrepareContext) -> HelioResult<()> {
        self.light.prepare(ctx, &self.io.light);
        self.draw.prepare(ctx, ctx.try_value(self.io.layers));
        Ok(())
    }

    fn execute(&mut self, ctx: &mut PassContext) -> HelioResult<()> {
        if !self.draw.draws() {
            return Ok(());
        }
        let table = ctx.try_value(self.io.textures);
        let textures = self
            .textures
            .as_mut()
            .map(|group| group.bind(ctx.device, ctx.queue, table.as_deref()).clone());
        let light = self.light.bind_group(ctx, &self.io.light).clone();
        let wind = ctx.buffer(self.io.wind);
        let (camera, device) = (ctx.camera, ctx.device);
        let Some(mut pass) = ctx.render_cmds() else {
            return Ok(());
        };
        if let Some(textures) = &textures {
            pass.set_bind_group(TEXTURE_GROUP, textures, &[]);
        }
        pass.set_bind_group(FORWARD_LIGHT_GROUP, &light, &[]);
        self.draw.record(&mut pass, device, camera, &wind);
        Ok(())
    }
}
