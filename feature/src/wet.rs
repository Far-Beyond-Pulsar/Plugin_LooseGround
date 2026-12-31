//! Water on what the rain reaches: [`WetMaskPass`] says how much of it is on
//! each pixel, [`WetGroundPass`] puts it on the surfaces of the G-buffer.
//!
//! Two passes, as what says it (the normal, the roughness) is what is changed.
//! They come after the solid surfaces and before what lies loose on them, which
//! is as wet as it says itself. Neither is there in a frame that is dry.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use bytemuck::{Pod, Zeroable};
use glam::{DVec3, Vec3};
use helio_core::compile::Compiling;
use helio_core::gpu_cache::BindGroupSlot;
use helio_core::graph::ports::{
    Access, Buffer, Contract, Io, Opt, Port, PortDecl, Ports, Texture, TextureType, Value,
};
use helio_core::shader::ShaderSnippet;
use helio_core::{
    PassContext, PortReads, PrepareContext, RenderPass, Result as HelioResult, SceneContent,
};
use helio_frame_api::gbuffer;
use helio_frame_api::shelter::{self, Level};
use helio_loose_ground_api::wet::{WetGround, CELL, WET_GROUND};

use crate::pass::{buffer_entry, texture_entry, FLOAT, FRAGMENT, NOISE, READ, UINT};

const WET: ShaderSnippet =
    helio_core::wgsl_snippet!("//!use wet_ground", "../shaders/wet_ground.wgsl");
pub(crate) const MASK_SNIPPETS: [ShaderSnippet; 4] =
    [NOISE, gbuffer::SURFACE_SNIPPET, shelter::SNIPPET, WET];
pub(crate) const APPLY_SNIPPETS: [ShaderSnippet; 2] = [NOISE, WET];

const MASK_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// What `wet_ground_mask.wgsl` says of each pixel.
const MASK: Contract<Texture> =
    Contract::texture("wet_ground_mask", TextureType::internal(MASK_FORMAT));
/// The G-buffer's normal of each pixel that is wet, which is packed: the pass that
/// puts water over it can neither blend into it nor read it.
const DRY_NORMAL: Contract<Texture> = Contract::texture(
    "wet_ground_dry_normal",
    TextureType::internal(gbuffer::NORMAL_FORMAT),
);
/// Seconds after which the clock of the rings begins again.
const CLOCK: f32 = 3600.0;

/// `WetFrame` (`wet_ground.wgsl`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct WetFrame {
    pub ways: [[f32; 4]; 2],
    pub up: [f32; 4],
    pub eye: [f32; 3],
    pub time: f32,
    pub cell: [i32; 2],
    pub screen: [f32; 2],
    pub film: f32,
    pub stands: f32,
    pub rain: f32,
    pub pixel: f32,
    pub ice: f32,
    /// How much of each colour the water stains with.
    pub stain: [f32; 3],
}

impl WetFrame {
    /// What a frame at `origin` is told of `wet`, but for its camera.
    pub fn of(wet: &WetGround, origin: DVec3) -> Self {
        let mut frame = Self {
            up: wet.up.as_vec3().extend(CELL as f32).to_array(),
            film: wet.film,
            stands: wet.stands,
            ice: wet.ice,
            rain: wet.rain,
            stain: (wet.colour - Vec3::splat(wet.colour.min_element())).to_array(),
            ..Self::zeroed()
        };
        for n in 0..2 {
            let on = wet.at[n] + wet.ways[n].dot(origin - wet.anchor);
            let whole = on.round();
            // The cells' numbers may wrap: far out there are others.
            frame.cell[n] = (wet.cell[n] + whole as i64) as i32;
            let part = (on - whole) as f32;
            frame.ways[n] = wet.ways[n].as_vec3().extend(part).to_array();
        }
        frame
    }
}

/// The ports of [`WetMaskPass`].
#[derive(Clone, Copy)]
pub struct WetMaskPorts {
    depth: Port<Texture>,
    normal: Port<Texture>,
    orm: Port<Texture>,
    velocity: Port<Texture>,
    /// The near map of what is under a roof, and the far one.
    frames: [Port<Buffer>; 2],
    maps: [Port<Texture>; 2],
    wet: Opt<Value<WetGround>>,
    mask: Port<Texture>,
    dry_normal: Port<Texture>,
}

impl Ports for WetMaskPorts {
    fn declare(io: &mut Io) -> Self {
        let levels = [Level::Near, Level::Far];
        Self {
            depth: io.read("depth", gbuffer::DEPTH),
            normal: io.read(gbuffer::NORMAL.name, gbuffer::NORMAL),
            orm: io.read(gbuffer::ORM.name, gbuffer::ORM),
            velocity: io.read(gbuffer::VELOCITY.name, gbuffer::VELOCITY),
            frames: levels.map(|level| io.optional(level.frame().name, level.frame())),
            maps: levels.map(|level| io.optional(level.map().name, level.map())),
            wet: io.payload(WET_GROUND),
            mask: io.write(MASK.name, MASK, Access::ColorAttachment),
            dry_normal: io.write(DRY_NORMAL.name, DRY_NORMAL, Access::ColorAttachment),
        }
    }
}

/// The ports of [`WetGroundPass`].
#[derive(Clone, Copy)]
pub struct WetGroundPorts {
    albedo: Port<Texture>,
    normal: Port<Texture>,
    orm: Port<Texture>,
    depth: Port<Texture>,
    mask: Port<Texture>,
    dry_normal: Port<Texture>,
}

impl Ports for WetGroundPorts {
    fn declare(io: &mut Io) -> Self {
        Self {
            albedo: io.draw(gbuffer::ALBEDO.name, gbuffer::ALBEDO),
            normal: io.draw(gbuffer::NORMAL.name, gbuffer::NORMAL),
            orm: io.draw(gbuffer::ORM.name, gbuffer::ORM),
            depth: io.read("depth", gbuffer::DEPTH),
            mask: io.read(MASK.name, MASK),
            dry_normal: io.read(DRY_NORMAL.name, DRY_NORMAL),
        }
    }
}

/// One of the two pipelines, and how what it reads is bound.
pub(crate) struct Program {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
}

fn target(
    format: wgpu::TextureFormat,
    blend: Option<wgpu::BlendState>,
    write_mask: wgpu::ColorWrites,
) -> Option<wgpu::ColorTargetState> {
    Some(wgpu::ColorTargetState {
        format,
        blend,
        write_mask,
    })
}

impl Program {
    pub(crate) fn mask(device: &wgpu::Device) -> Self {
        let mut entries = vec![
            buffer_entry(0, FRAGMENT, READ),
            buffer_entry(1, FRAGMENT, UNIFORM),
        ];
        entries.extend([
            texture_entry(2, FLOAT),
            texture_entry(3, UINT),
            texture_entry(4, FLOAT),
            texture_entry(5, FLOAT),
        ]);
        for binding in [6, 8] {
            entries.push(buffer_entry(binding, FRAGMENT, UNIFORM));
            entries.push(texture_entry(binding + 1, FLOAT));
        }
        let module = helio_core::shader::module_with(
            device,
            "wet ground mask",
            helio_core::include_wgsl!("../shaders/wet_ground_mask.wgsl"),
            &MASK_SNIPPETS,
        );
        let targets = [MASK_FORMAT, gbuffer::NORMAL_FORMAT]
            .map(|format| target(format, None, wgpu::ColorWrites::ALL));
        Self::build(device, "wet ground mask", &module, &entries, &targets)
    }

    pub(crate) fn apply(device: &wgpu::Device) -> Self {
        let entries = [
            buffer_entry(0, FRAGMENT, READ),
            buffer_entry(1, FRAGMENT, UNIFORM),
            texture_entry(2, FLOAT),
            texture_entry(3, FLOAT),
            texture_entry(4, UINT),
        ];
        let module = helio_core::shader::module_with(
            device,
            "wet ground",
            helio_core::include_wgsl!("../shaders/wet_ground_apply.wgsl"),
            &APPLY_SNIPPETS,
        );
        // What was there gets darker by its alpha, and ice is added.
        let darkens = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::SrcAlpha,
            operation: wgpu::BlendOperation::Add,
        };
        let darkens = wgpu::BlendState {
            color: darkens,
            alpha: darkens,
        };
        let colour = wgpu::ColorWrites::RED | wgpu::ColorWrites::GREEN | wgpu::ColorWrites::BLUE;
        let over = Some(wgpu::BlendState::ALPHA_BLENDING);
        let targets = [
            target(gbuffer::ALBEDO_FORMAT, Some(darkens), colour),
            target(gbuffer::NORMAL_FORMAT, None, wgpu::ColorWrites::ALL),
            target(
                gbuffer::ORM_FORMAT,
                over,
                wgpu::ColorWrites::RED | wgpu::ColorWrites::GREEN,
            ),
        ];
        Self::build(device, "wet ground", &module, &entries, &targets)
    }

    fn build(
        device: &wgpu::Device,
        label: &'static str,
        module: &wgpu::ShaderModule,
        entries: &[wgpu::BindGroupLayoutEntry],
        targets: &[Option<wgpu::ColorTargetState>],
    ) -> Self {
        let label = Some(label);
        let layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label, entries });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label,
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label,
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets,
            }),
            multiview_mask: None,
            cache: None,
        });
        Self { layout, pipeline }
    }

    /// What it reads, from binding 0 on.
    fn group(
        &self,
        device: &wgpu::Device,
        held: &BindGroupSlot,
        bound: Vec<wgpu::BindingResource<'_>>,
    ) -> wgpu::BindGroup {
        let entries: Vec<_> = (0..)
            .zip(bound)
            .map(|(binding, resource)| wgpu::BindGroupEntry { binding, resource })
            .collect();
        held.get(
            device,
            &wgpu::BindGroupDescriptor {
                label: Some("wet ground"),
                layout: &self.layout,
                entries: &entries,
            },
        )
    }
}

const UNIFORM: wgpu::BufferBindingType = wgpu::BufferBindingType::Uniform;

/// Both pipelines, compiled together: one is no use without the other.
struct Programs {
    mask: Program,
    apply: Program,
}

/// What both passes of a graph share.
#[derive(Clone)]
pub(crate) struct WetShared {
    frame: wgpu::Buffer,
    programs: Arc<OnceLock<Arc<Compiling<Programs>>>>,
    /// Whether the frame's mask is drawn.
    masked: Arc<AtomicBool>,
    /// Whether anything is wet, for who makes the maps of roofs.
    pub wet: Arc<AtomicBool>,
    /// Whether anybody makes them.
    pub is_sheltered: bool,
}

impl WetShared {
    pub fn new(device: &wgpu::Device) -> Self {
        Self {
            frame: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("wet ground"),
                size: size_of::<WetFrame>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            programs: Arc::default(),
            masked: Arc::default(),
            wet: Arc::default(),
            is_sheltered: false,
        }
    }

    fn programs(&self) -> Option<&Programs> {
        self.programs.get()?.ready()
    }

    fn compiles(&self) -> bool {
        self.programs.get().is_some_and(|it| it.ready().is_none())
    }
}

fn is_wet(scene: &mut SceneContent<'_>) -> bool {
    scene
        .scene_buffers()
        .is_some_and(|buffers| buffers.payload(&WET_GROUND).is_some())
}

/// Draws one triangle over the screen into `targets`.
fn draw(
    ctx: &mut PassContext,
    label: &'static str,
    program: &Program,
    group: &wgpu::BindGroup,
    targets: &[(wgpu::TextureView, wgpu::LoadOp<wgpu::Color>)],
) {
    let attachments: Vec<_> = targets
        .iter()
        .map(|(view, load)| {
            Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: *load,
                    store: wgpu::StoreOp::Store,
                },
            })
        })
        .collect();
    let mut cmds = ctx.graphics_cmds();
    let mut pass = cmds.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &attachments,
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(&program.pipeline);
    pass.set_bind_group(0, group, &[]);
    pass.draw(0..3, 0..1);
}

/// Says how wet each pixel is (`wet_ground_mask.wgsl`).
pub struct WetMaskPass {
    decls: Vec<PortDecl>,
    io: WetMaskPorts,
    shared: WetShared,
    group: BindGroupSlot,
}

impl WetMaskPass {
    pub(crate) fn new(shared: WetShared) -> Self {
        let (decls, io) = WetMaskPorts::declared(Vec::new());
        Self {
            decls,
            io,
            shared,
            group: BindGroupSlot::default(),
        }
    }
}

impl RenderPass for WetMaskPass {
    fn name(&self) -> &'static str {
        "WetGroundMask"
    }

    fn ports(&self) -> &[PortDecl] {
        &self.decls
    }

    fn is_member(&mut self, scene: &mut SceneContent<'_>) -> bool {
        let wet = is_wet(scene);
        self.shared.wet.store(wet, Ordering::Relaxed);
        wet
    }

    fn needs_frame(&self) -> bool {
        self.shared.compiles()
    }

    fn prepare(&mut self, ctx: &PrepareContext) -> HelioResult<()> {
        let Some(wet) = ctx.try_value(self.io.wet) else {
            return Ok(());
        };
        self.shared.programs.get_or_init(|| {
            Compiling::shared(ctx.device, "wet ground", "wet ground", |device| Programs {
                mask: Program::mask(device),
                apply: Program::apply(device),
            })
        });
        let camera = ctx.camera_data;
        let [x, y, z, _] = camera.position_near;
        let screen = [ctx.width, ctx.height].map(|side| side.max(1) as f32);
        let frame = WetFrame {
            eye: [x, y, z],
            time: ctx.time.rem_euclid(CLOCK),
            screen,
            pixel: 2.0 / (camera.proj[5].abs().max(1.0e-3) * screen[1]),
            ..WetFrame::of(&wet, ctx.world_origin)
        };
        ctx.write_buffer(&self.shared.frame, 0, bytemuck::bytes_of(&frame));
        Ok(())
    }

    fn execute(&mut self, ctx: &mut PassContext) -> HelioResult<()> {
        // A map that joins the frame after this pass did is there in the next.
        let maps = !self.shared.is_sheltered || self.io.frames.iter().all(|it| ctx.written(*it));
        let programs = self.shared.programs().filter(|_| maps);
        self.shared
            .masked
            .store(programs.is_some(), Ordering::Relaxed);
        let Some(programs) = programs else {
            return Ok(());
        };
        let io = &self.io;
        let surface = [io.depth, io.normal, io.orm, io.velocity].map(|it| ctx.view(it));
        let frames = io.frames.map(|it| ctx.buffer(it));
        let maps = io.maps.map(|it| ctx.view(it));
        let mut bound = vec![
            ctx.camera.as_entire_binding(),
            self.shared.frame.as_entire_binding(),
        ];
        bound.extend(surface.iter().map(wgpu::BindingResource::TextureView));
        for (frame, map) in frames.iter().zip(&maps) {
            bound.push(frame.as_entire_binding());
            bound.push(wgpu::BindingResource::TextureView(map));
        }
        let group = programs.mask.group(ctx.device, &self.group, bound);
        let nothing = wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT);
        let targets = [io.mask, io.dry_normal].map(|it| (ctx.view(it), nothing));
        draw(ctx, "wet ground mask", &programs.mask, &group, &targets);
        Ok(())
    }
}

/// Puts the water on the surfaces (`wet_ground_apply.wgsl`).
pub struct WetGroundPass {
    decls: Vec<PortDecl>,
    io: WetGroundPorts,
    shared: WetShared,
    group: BindGroupSlot,
}

impl WetGroundPass {
    pub(crate) fn new(shared: WetShared) -> Self {
        let (decls, io) = WetGroundPorts::declared(Vec::new());
        Self {
            decls,
            io,
            shared,
            group: BindGroupSlot::default(),
        }
    }
}

impl RenderPass for WetGroundPass {
    fn name(&self) -> &'static str {
        "WetGround"
    }

    fn ports(&self) -> &[PortDecl] {
        &self.decls
    }

    fn is_member(&mut self, scene: &mut SceneContent<'_>) -> bool {
        is_wet(scene)
    }

    fn prepare(&mut self, _ctx: &PrepareContext) -> HelioResult<()> {
        Ok(())
    }

    fn execute(&mut self, ctx: &mut PassContext) -> HelioResult<()> {
        if !self.shared.masked.load(Ordering::Relaxed) {
            return Ok(());
        }
        let Some(programs) = self.shared.programs() else {
            return Ok(());
        };
        let reads = [self.io.depth, self.io.mask, self.io.dry_normal].map(|it| ctx.view(it));
        let mut bound = vec![
            ctx.camera.as_entire_binding(),
            self.shared.frame.as_entire_binding(),
        ];
        bound.extend(reads.iter().map(wgpu::BindingResource::TextureView));
        let group = programs.apply.group(ctx.device, &self.group, bound);
        let targets = [self.io.albedo, self.io.normal, self.io.orm]
            .map(|it| (ctx.view(it), wgpu::LoadOp::Load));
        draw(ctx, "wet ground", &programs.apply, &group, &targets);
        Ok(())
    }
}
