//! The two passes of loose ground in the G-buffer phase, and what draws the
//! surface in either phase ([`SurfaceDraw`]).

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

use helio_core::compile::Compiling;
use helio_core::gpu_cache::BindGroupSlot;
use helio_core::graph::ports::{Buffer, Io, Opt, Port, PortDecl, Ports, Texture, Value};
use helio_core::shader::ShaderSnippet;
use helio_core::{
    PassContext, PortReads, PrepareContext, RenderCmds, RenderPass, Result as HelioResult,
    SceneContent, ViewDescription,
};
use helio_frame_api::gbuffer::{self, GBufferTargets};
use helio_frame_api::wind;
use helio_loose_ground_api::{Layer, LOOSE_LAYERS, QUADS};

use crate::frame::{Reach, SharedFrame};

pub(crate) const PLACE: ShaderSnippet = helio_core::wgsl_snippet!(
    "//!use loose_ground_place",
    "../shaders/loose_ground_place.wgsl"
);
pub(crate) const LOOK: ShaderSnippet = helio_core::wgsl_snippet!(
    "//!use loose_ground_look",
    "../shaders/loose_ground_look.wgsl"
);
pub(crate) const NOISE: ShaderSnippet = helio_core::wgsl_snippet!(
    "//!use loose_ground_noise",
    "../shaders/loose_ground_noise.wgsl"
);
pub(crate) const PATCHES: ShaderSnippet = helio_core::wgsl_snippet!(
    "//!use loose_ground_patches",
    "../shaders/loose_ground_patches.wgsl"
);
pub(crate) const TABLE: ShaderSnippet = helio_core::wgsl_snippet!(
    "//!use loose_ground_table",
    "../shaders/loose_ground_table.wgsl"
);
/// What the wind drives along over it (`loose_ground_flies.wgsl`).
pub(crate) const FLIES: ShaderSnippet = helio_core::wgsl_snippet!(
    "//!use loose_ground_flies",
    "../shaders/loose_ground_flies.wgsl"
);
/// The near surface before what writes it (`loose_ground_surface.wgsl`).
pub(crate) const SURFACE: ShaderSnippet = helio_core::wgsl_snippet!(
    "//!use loose_ground_surface",
    "../shaders/loose_ground_surface.wgsl"
);
/// What every drawer of the near surface is made of.
pub(crate) const SURFACE_SNIPPETS: [ShaderSnippet; 9] = [
    NOISE,
    wind::SNIPPET,
    FLIES,
    gbuffer::SURFACE_SNIPPET,
    gbuffer::MOTION_SNIPPET,
    PLACE,
    LOOK,
    PATCHES,
    SURFACE,
];
pub(crate) const WEATHER: ShaderSnippet = helio_core::wgsl_snippet!(
    "//!use loose_ground_weather",
    "../shaders/loose_ground_weather.wgsl"
);
/// What lies on a surface that something else drew (`loose_ground_covered.wgsl`).
pub(crate) const COVERED: ShaderSnippet = helio_core::wgsl_snippet!(
    "//!use loose_ground_covered",
    "../shaders/loose_ground_covered.wgsl"
);
pub(crate) const COVER_SNIPPETS: [ShaderSnippet; 9] = [
    NOISE,
    gbuffer::SURFACE_SNIPPET,
    PLACE,
    LOOK,
    TABLE,
    WEATHER,
    wind::SNIPPET,
    FLIES,
    COVERED,
];

/// Squares along a quarter of a patch, which one draw is.
const HALF: u16 = QUADS as u16 / 2;

/// The corners of a quarter as one surface, and what hangs down at its sides:
/// x, y in 6 bits each, and whether it hangs.
fn smooth_indices() -> Vec<u16> {
    let at = |x: u16, y: u16| x | y << 6;
    const HANGS: u16 = 1 << 12;
    let mut indices = Vec::new();
    let mut quad = |a: u16, b: u16, c: u16, d: u16| indices.extend([a, b, c, c, b, d]);
    for y in 0..HALF {
        for x in 0..HALF {
            quad(at(x, y), at(x + 1, y), at(x, y + 1), at(x + 1, y + 1));
        }
        for side in [0, HALF] {
            let (first, next) = (at(side, y), at(side, y + 1));
            quad(first, next, first | HANGS, next | HANGS);
            let (first, next) = (at(y, side), at(y + 1, side));
            quad(first, next, first | HANGS, next | HANGS);
        }
    }
    indices
}

/// The corners of a quarter's cubes: which corner (2 bits), which side (2), and
/// the cell, counted from the one before the first (6 bits each).
fn cube_indices() -> Vec<u16> {
    let mut indices = Vec::new();
    for y in 0..=HALF {
        for x in 0..=HALF {
            for side in 0..3 {
                let first = side << 2 | x << 4 | y << 10;
                indices.extend([0, 1, 2, 2, 1, 3].map(|corner| first | corner));
            }
        }
    }
    indices
}

/// A port of the scene's layers.
pub(crate) type LooseLayers = Opt<Value<Vec<Arc<Layer>>>>;

/// The ports of [`SurfacePass`].
#[derive(Clone, Copy)]
pub struct SurfacePorts {
    targets: GBufferTargets,
    depth: Port<Texture>,
    layers: LooseLayers,
    wind: Port<Buffer>,
}

impl Ports for SurfacePorts {
    fn declare(io: &mut Io) -> Self {
        Self {
            targets: GBufferTargets::declare(io),
            depth: io.draw("depth", gbuffer::DEPTH),
            layers: io.payload(LOOSE_LAYERS),
            wind: io.optional(wind::FRAME.name, wind::FRAME),
        }
    }
}

pub(crate) struct SurfacePrograms {
    pub layout: wgpu::BindGroupLayout,
    /// One surface, and cubes.
    pub pipelines: [wgpu::RenderPipeline; 2],
    /// Their indices, and how many.
    pub indices: [(wgpu::Buffer, u32); 2],
}

pub(crate) fn buffer_entry(
    binding: u32,
    visibility: wgpu::ShaderStages,
    ty: wgpu::BufferBindingType,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

pub(crate) const READ: wgpu::BufferBindingType =
    wgpu::BufferBindingType::Storage { read_only: true };
pub(crate) const FRAGMENT: wgpu::ShaderStages = wgpu::ShaderStages::FRAGMENT;
pub(crate) const FLOAT: wgpu::TextureSampleType =
    wgpu::TextureSampleType::Float { filterable: false };
pub(crate) const UINT: wgpu::TextureSampleType = wgpu::TextureSampleType::Uint;

/// A texture that the fragments load from.
pub(crate) fn texture_entry(
    binding: u32,
    sample_type: wgpu::TextureSampleType,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

/// What makes a drawer of the near surface: the fragments `fs_smooth` and
/// `fs_cubes`, and what they write and bind.
#[derive(Clone)]
pub(crate) struct Drawer {
    pub label: &'static str,
    pub source: Cow<'static, str>,
    pub snippets: Vec<ShaderSnippet>,
    pub targets: Vec<Option<wgpu::ColorTargetState>>,
    /// The layouts of group 1 and up.
    pub groups: Vec<Option<wgpu::BindGroupLayout>>,
}

impl Drawer {
    /// Into the G-buffer.
    pub fn gbuffer() -> Self {
        let mut snippets = SURFACE_SNIPPETS.to_vec();
        snippets.push(gbuffer::OUTPUT_SNIPPET);
        Self {
            label: "loose ground surface",
            source: Cow::Borrowed(include_str!("../shaders/loose_ground_gbuffer.wgsl")),
            snippets,
            targets: gbuffer::color_targets().to_vec(),
            groups: Vec::new(),
        }
    }

    /// What tells its programs from another's: the groups are what the text
    /// binds.
    fn key(&self, view: ViewDescription) -> impl std::hash::Hash {
        let text: Vec<&'static str> = self.snippets.iter().map(|part| part.source).collect();
        let formats = format!("{:?}", self.targets);
        (self.label, self.source.clone(), text, formats, view)
    }
}

impl SurfacePrograms {
    pub(crate) fn build(device: &wgpu::Device, view: ViewDescription, drawer: &Drawer) -> Self {
        use wgpu::util::DeviceExt;
        let module = helio_core::shader::module_with(
            device,
            drawer.label,
            &*drawer.source,
            &drawer.snippets,
        );
        let both = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("loose ground surface"),
            entries: &[
                buffer_entry(0, both, READ),
                buffer_entry(1, both, wgpu::BufferBindingType::Uniform),
                buffer_entry(2, both, READ),
                buffer_entry(3, both, READ),
                buffer_entry(4, wgpu::ShaderStages::FRAGMENT, READ),
            ],
        });
        let mut groups = vec![Some(&layout)];
        groups.extend(drawer.groups.iter().map(Option::as_ref));
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(drawer.label),
            bind_group_layouts: &groups,
            immediate_size: 0,
        });
        let clip = [(
            helio_frame_api::view::CLIP_CONSTANT,
            f64::from(u8::from(view.clipped)),
        )];
        let pipelines =
            [("vs_smooth", "fs_smooth"), ("vs_cubes", "fs_cubes")].map(|(vertex, fragment)| {
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some(vertex),
                    layout: Some(&pipeline_layout),
                    vertex: wgpu::VertexState {
                        module: &module,
                        entry_point: Some(vertex),
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    // Seen from above; the ground is under it.
                    primitive: wgpu::PrimitiveState::default(),
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: wgpu::TextureFormat::Depth32Float,
                        depth_write_enabled: Some(true),
                        depth_compare: Some(helio_core::depth::NEARER_EQUAL),
                        stencil: wgpu::StencilState::default(),
                        bias: wgpu::DepthBiasState::default(),
                    }),
                    multisample: wgpu::MultisampleState::default(),
                    fragment: Some(wgpu::FragmentState {
                        module: &module,
                        entry_point: Some(fragment),
                        compilation_options: wgpu::PipelineCompilationOptions {
                            constants: &clip,
                            ..Default::default()
                        },
                        targets: &drawer.targets,
                    }),
                    multiview_mask: None,
                    cache: None,
                })
            });
        let indices = [smooth_indices(), cube_indices()].map(|indices| {
            let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("loose ground indices"),
                contents: bytemuck::cast_slice(&indices),
                usage: wgpu::BufferUsages::INDEX,
            });
            (buffer, indices.len() as u32)
        });
        Self {
            layout,
            pipelines,
            indices,
        }
    }
}

/// Draws the layers near the eye, in a render pass of whichever phase.
pub(crate) struct SurfaceDraw {
    frame: SharedFrame,
    view: ViewDescription,
    drawer: Drawer,
    programs: Option<Arc<Compiling<SurfacePrograms>>>,
    groups: BTreeMap<u64, BindGroupSlot>,
}

impl SurfaceDraw {
    pub fn new(frame: SharedFrame, view: ViewDescription, reach: Reach, drawer: Drawer) -> Self {
        frame.lock().reach = Some(reach);
        Self {
            frame,
            view,
            drawer,
            programs: None,
            groups: BTreeMap::new(),
        }
    }

    /// Without layers there is no loose ground, and none is kept.
    pub fn draws_nothing(&mut self, scene: &SceneContent<'_>) -> bool {
        let none = no_layers(scene);
        if none {
            self.frame.lock().clear();
            self.groups.clear();
        }
        none
    }

    /// Whether its programs are not there yet: it is drawn as soon as it can be.
    pub fn needs_frame(&self) -> bool {
        self.programs
            .as_ref()
            .is_some_and(|it| it.ready().is_none())
    }

    pub fn prepare(&mut self, ctx: &PrepareContext<'_>, layers: Option<Arc<Vec<Arc<Layer>>>>) {
        let frame = self.frame.of(ctx, layers);
        self.groups.retain(|id, _| frame.layers.contains_key(id));
        if !frame.layers.is_empty() && self.programs.is_none() {
            let (view, drawer) = (self.view, self.drawer.clone());
            self.programs = Some(Compiling::shared(
                ctx.device,
                drawer.key(view),
                drawer.label,
                move |device| SurfacePrograms::build(device, view, &drawer),
            ));
        }
    }

    /// Whether there is something to record.
    pub fn draws(&self) -> bool {
        let programs = self.programs.as_ref().and_then(|it| it.ready());
        let frame = self.frame.lock();
        programs.is_some() && frame.layers.values().any(|layer| layer.count > 0)
    }

    /// Records the draws; what the drawer binds itself is bound.
    pub fn record(
        &mut self,
        pass: &mut RenderCmds<'_>,
        device: &wgpu::Device,
        camera: &wgpu::Buffer,
        wind: &wgpu::Buffer,
    ) {
        let Some(programs) = self.programs.as_ref().and_then(|it| it.ready()) else {
            return;
        };
        let frame = self.frame.lock();
        for (id, layer) in frame.layers.iter().filter(|(_, layer)| layer.count > 0) {
            let group = self.groups.entry(*id).or_default().buffers(
                device,
                &programs.layout,
                "loose ground surface",
                &[camera, &layer.uniform, &layer.draws, &layer.samples, wind],
            );
            let kind = usize::from(layer.cubes);
            let (indices, count) = &programs.indices[kind];
            pass.set_pipeline(&programs.pipelines[kind]);
            pass.set_bind_group(0, &group, &[]);
            pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint16);
            pass.draw_indexed(0..*count, 0, 0..layer.count);
        }
    }
}

/// Draws the layers near the eye into the G-buffer, over the ground.
pub struct SurfacePass {
    decls: Vec<PortDecl>,
    io: SurfacePorts,
    draw: SurfaceDraw,
}

impl SurfacePass {
    pub(crate) fn new(frame: SharedFrame, view: ViewDescription, reach: Reach) -> Self {
        let (decls, io) = SurfacePorts::declared(Vec::new());
        Self {
            decls,
            io,
            draw: SurfaceDraw::new(frame, view, reach, Drawer::gbuffer()),
        }
    }
}

/// Whether the scene publishes no layer of loose ground.
pub(crate) fn no_layers(scene: &SceneContent<'_>) -> bool {
    scene
        .scene_buffers()
        .and_then(|buffers| buffers.payload(&LOOSE_LAYERS))
        .is_none_or(|layers| layers.is_empty())
}

impl RenderPass for SurfacePass {
    fn name(&self) -> &'static str {
        "LooseGround"
    }

    fn ports(&self) -> &[PortDecl] {
        &self.decls
    }

    fn draws_nothing(&mut self, scene: &mut SceneContent<'_>) -> bool {
        self.draw.draws_nothing(scene)
    }

    fn needs_frame(&self) -> bool {
        self.draw.needs_frame()
    }

    fn prepare(&mut self, ctx: &PrepareContext) -> HelioResult<()> {
        self.draw.prepare(ctx, ctx.try_value(self.io.layers));
        Ok(())
    }

    fn execute(&mut self, ctx: &mut PassContext) -> HelioResult<()> {
        if !self.draw.draws() {
            return Ok(());
        }
        let (camera, device) = (ctx.camera, ctx.device);
        let wind = ctx.buffer(self.io.wind);
        let views = self.io.targets.ports().map(|port| ctx.view(port));
        let attachments = views.each_ref().map(|view| {
            Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })
        });
        let depth = ctx.view(self.io.depth);
        let mut cmds = ctx.graphics_cmds();
        let mut pass = cmds.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("loose ground"),
            color_attachments: &attachments,
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        self.draw.record(&mut pass, device, camera, &wind);
        Ok(())
    }
}

/// The ports of [`CoverPass`].
#[derive(Clone, Copy)]
pub struct CoverPorts {
    albedo: Port<Texture>,
    orm: Port<Texture>,
    depth: Port<Texture>,
    normal: Port<Texture>,
    specular: Port<Texture>,
    velocity: Port<Texture>,
    wind: Port<Buffer>,
    layers: LooseLayers,
}

impl Ports for CoverPorts {
    fn declare(io: &mut Io) -> Self {
        Self {
            albedo: io.draw(gbuffer::ALBEDO.name, gbuffer::ALBEDO),
            orm: io.draw(gbuffer::ORM.name, gbuffer::ORM),
            depth: io.read("depth", gbuffer::DEPTH),
            normal: io.read(gbuffer::NORMAL.name, gbuffer::NORMAL),
            specular: io.read(gbuffer::SPECULAR.name, gbuffer::SPECULAR),
            velocity: io.read(gbuffer::VELOCITY.name, gbuffer::VELOCITY),
            wind: io.optional(wind::FRAME.name, wind::FRAME),
            layers: io.payload(LOOSE_LAYERS),
        }
    }
}

pub(crate) struct CoverPrograms {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
}

impl CoverPrograms {
    pub(crate) fn build(device: &wgpu::Device) -> Self {
        let module = helio_core::shader::module_with(
            device,
            "loose ground cover",
            helio_core::include_wgsl!("../shaders/loose_ground_cover.wgsl"),
            &COVER_SNIPPETS,
        );
        let fragment = FRAGMENT;
        let mut entries = vec![
            buffer_entry(0, fragment, READ),
            buffer_entry(1, fragment, wgpu::BufferBindingType::Uniform),
            buffer_entry(2, fragment, READ),
            buffer_entry(3, fragment, READ),
        ];
        entries.extend([
            texture_entry(4, FLOAT),
            texture_entry(5, UINT),
            texture_entry(6, UINT),
            texture_entry(7, FLOAT),
        ]);
        entries.extend([8, 9].map(|binding| buffer_entry(binding, fragment, READ)));
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("loose ground cover"),
            entries: &entries,
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("loose ground cover"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        // Colour and roughness over what is there; the rest is the surface's.
        let target = |format, write_mask| {
            Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask,
            })
        };
        let targets = [
            target(
                gbuffer::ALBEDO_FORMAT,
                wgpu::ColorWrites::RED | wgpu::ColorWrites::GREEN | wgpu::ColorWrites::BLUE,
            ),
            target(
                gbuffer::ORM_FORMAT,
                wgpu::ColorWrites::GREEN | wgpu::ColorWrites::BLUE,
            ),
        ];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("loose ground cover"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &targets,
            }),
            multiview_mask: None,
            cache: None,
        });
        Self { layout, pipeline }
    }
}

/// Colours what is open to the sky.
pub struct CoverPass {
    decls: Vec<PortDecl>,
    io: CoverPorts,
    frame: SharedFrame,
    programs: Option<Arc<Compiling<CoverPrograms>>>,
    groups: BTreeMap<u64, BindGroupSlot>,
}

impl CoverPass {
    pub(crate) fn new(frame: SharedFrame) -> Self {
        let (decls, io) = CoverPorts::declared(Vec::new());
        Self {
            decls,
            io,
            frame,
            programs: None,
            groups: BTreeMap::new(),
        }
    }
}

impl RenderPass for CoverPass {
    fn name(&self) -> &'static str {
        "LooseGroundCover"
    }

    fn ports(&self) -> &[PortDecl] {
        &self.decls
    }

    /// Without layers there is no loose ground.
    fn draws_nothing(&mut self, scene: &mut SceneContent<'_>) -> bool {
        no_layers(scene)
    }

    fn needs_frame(&self) -> bool {
        self.programs
            .as_ref()
            .is_some_and(|it| it.ready().is_none())
    }

    fn prepare(&mut self, ctx: &PrepareContext) -> HelioResult<()> {
        let frame = self.frame.of(ctx, ctx.try_value(self.io.layers));
        self.groups.retain(|id, _| frame.layers.contains_key(id));
        if !frame.layers.is_empty() && self.programs.is_none() {
            self.programs = Some(Compiling::shared(
                ctx.device,
                "loose ground cover",
                "loose ground cover",
                CoverPrograms::build,
            ));
        }
        Ok(())
    }

    fn execute(&mut self, ctx: &mut PassContext) -> HelioResult<()> {
        let frame = self.frame.lock();
        if frame.layers.is_empty() {
            return Ok(());
        }
        let Some(programs) = self.programs.as_ref().and_then(|it| it.ready()) else {
            return Ok(());
        };
        let (camera, device) = (ctx.camera, ctx.device);
        let wind = ctx.buffer(self.io.wind);
        let targets = [self.io.albedo, self.io.orm].map(|port| ctx.view(port));
        let reads = [
            self.io.depth,
            self.io.normal,
            self.io.specular,
            self.io.velocity,
        ]
        .map(|port| ctx.view(port));
        let attachments = targets.each_ref().map(|view| {
            Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })
        });
        let mut cmds = ctx.graphics_cmds();
        let mut pass = cmds.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("loose ground cover"),
            color_attachments: &attachments,
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&programs.pipeline);
        for (id, layer) in &frame.layers {
            let buffers = [camera, &layer.uniform, &layer.table, &layer.samples];
            let buffers = buffers.map(|buffer| buffer.as_entire_binding());
            let rest = [&layer.lands, &wind].map(|buffer| buffer.as_entire_binding());
            let views = reads.each_ref().map(wgpu::BindingResource::TextureView);
            let entries: Vec<_> = (0..)
                .zip(buffers.into_iter().chain(views).chain(rest))
                .map(|(binding, resource)| wgpu::BindGroupEntry { binding, resource })
                .collect();
            let group = self.groups.entry(*id).or_default().get(
                device,
                &wgpu::BindGroupDescriptor {
                    label: Some("loose ground cover"),
                    layout: &programs.layout,
                    entries: &entries,
                },
            );
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        }
        Ok(())
    }
}
