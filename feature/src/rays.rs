//! The loose ground's answer to the frame's ray streams.

use std::collections::BTreeMap;
use std::sync::Arc;

use helio_core::compile::Compiling;
use helio_core::gpu_cache::BindGroupSlot;
use helio_core::graph::ports::{Io, PortDecl};
use helio_core::shader::ShaderSnippet;
use helio_core::{PassContext, PortReads, PrepareContext, RenderPass, Result as HelioResult};
use helio_frame_api::gbuffer;
use helio_frame_api::rays::stream::{
    self, Answers, RayClass, Stream, StreamPorts, Tracer, TracerId,
};
use helio_loose_ground_api::LOOSE_LAYERS;

use crate::frame::SharedFrame;
use crate::pass::{buffer_entry, LooseLayers, LOOK, NOISE, PATCHES, PLACE, READ, TABLE};

pub(crate) const SNIPPETS: [ShaderSnippet; 8] = [
    gbuffer::SURFACE_SNIPPET,
    stream::SNIPPET,
    stream::SURFACE_SNIPPET,
    PLACE,
    NOISE,
    LOOK,
    PATCHES,
    TABLE,
];

/// The kernel of a class of rays.
pub(crate) struct Program {
    pub layout: wgpu::BindGroupLayout,
    pub pipeline: wgpu::ComputePipeline,
}

impl Program {
    pub(crate) fn build(device: &wgpu::Device, class: RayClass) -> Self {
        let module = helio_core::shader::module_with(
            device,
            "loose ground rays",
            helio_core::include_wgsl!("../shaders/loose_ground_rays.wgsl"),
            &SNIPPETS,
        );
        let write = wgpu::BufferBindingType::Storage { read_only: false };
        let uniform = wgpu::BufferBindingType::Uniform;
        let bound = [uniform, READ, READ, READ, uniform, READ, READ, write, write];
        // Only a nearest hit has a surface.
        let (entry, count) = match class {
            RayClass::Nearest => ("loose_nearest", bound.len()),
            RayClass::Occlusion => ("loose_occlusion", bound.len() - 1),
        };
        let entries: Vec<_> = (0..)
            .zip(&bound[..count])
            .map(|(binding, ty)| buffer_entry(binding, wgpu::ShaderStages::COMPUTE, *ty))
            .collect();
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("loose ground rays"),
            entries: &entries,
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("loose ground rays"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(entry),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            cache: None,
        });
        Self { layout, pipeline }
    }
}

/// Answers one stream. A nearest hit's surface is written with the hit, so
/// there is no second pass for it.
struct RaysPass {
    name: &'static str,
    decls: Vec<PortDecl>,
    ports: StreamPorts,
    layers: LooseLayers,
    class: RayClass,
    frame: SharedFrame,
    answers: Arc<Answers>,
    id: wgpu::Buffer,
    program: Option<Arc<Compiling<Program>>>,
    groups: BTreeMap<u64, BindGroupSlot>,
}

impl RaysPass {
    fn new(
        device: &wgpu::Device,
        frame: SharedFrame,
        answers: Arc<Answers>,
        stream: &Stream,
        id: TracerId,
    ) -> Self {
        use wgpu::util::DeviceExt;
        let mut io = Io::default();
        let ports = stream.declare_tracer(&mut io);
        let layers = io.payload(LOOSE_LAYERS);
        Self {
            name: helio_frame_api::static_name(&format!("LooseGroundRays {}", stream.name)),
            decls: io.into_ports(),
            ports,
            layers,
            class: stream.class,
            frame,
            answers,
            id: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("loose ground tracer"),
                contents: bytemuck::cast_slice(&[id.0, 0, 0, 0]),
                usage: wgpu::BufferUsages::UNIFORM,
            }),
            program: None,
            groups: BTreeMap::new(),
        }
    }
}

impl RenderPass for RaysPass {
    fn name(&self) -> &'static str {
        self.name
    }

    fn ports(&self) -> &[PortDecl] {
        &self.decls
    }

    fn needs_frame(&self) -> bool {
        self.program.as_ref().is_some_and(|it| it.ready().is_none())
    }

    fn prepare(&mut self, ctx: &PrepareContext) -> HelioResult<()> {
        let frame = self.frame.of(ctx, ctx.try_value(self.layers));
        self.groups.retain(|id, _| frame.layers.contains_key(id));
        if !frame.layers.is_empty() && self.program.is_none() {
            let class = self.class;
            self.program = Some(Compiling::shared(
                ctx.device,
                ("loose ground rays", class),
                "loose ground rays",
                move |device| Program::build(device, class),
            ));
        }
        Ok(())
    }

    fn execute(&mut self, ctx: &mut PassContext) -> HelioResult<()> {
        let frame = self.frame.lock();
        if frame.layers.values().all(|layer| layer.is_empty()) {
            return Ok(());
        }
        let Some(program) = self.program.as_ref().and_then(|it| it.ready()) else {
            self.answers.short();
            return Ok(());
        };
        let ports = &self.ports;
        if !(ctx.written(ports.header) && ctx.written(ports.rays) && ctx.written(ports.hits)) {
            return Ok(());
        }
        let header = ctx.buffer(ports.header);
        let rays = ctx.buffer(ports.rays);
        let hits = ctx.buffer(ports.hits);
        let surfaces = ports.surfaces.map(|port| ctx.buffer(port));
        let device = ctx.device;
        let mut cmds = ctx.graphics_cmds();
        let mut pass = cmds.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("loose ground rays"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&program.pipeline);
        for (id, layer) in frame.layers.iter().filter(|(_, layer)| !layer.is_empty()) {
            let mut buffers = vec![
                &layer.uniform,
                &layer.samples,
                &layer.table,
                &layer.tops,
                &self.id,
                &header,
                &rays,
                &hits,
            ];
            buffers.extend(&surfaces);
            let slot = self.groups.entry(*id).or_default();
            let group = slot.buffers(device, &program.layout, "loose ground rays", &buffers);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups_indirect(&header, 0);
        }
        Ok(())
    }
}

/// The tracer: where the layers are drawn, they are traced.
pub(crate) fn tracer() -> Tracer {
    Tracer {
        name: "loose_ground",
        supported: Arc::new(|env| helio_frame_api::view::view_of(env).is_primary()),
        trace: Arc::new(|build, stream, id| {
            let frame = build.env.shared(SharedFrame::default).clone();
            let answers = stream::answers(build.env, stream);
            let device = build.env.device;
            let pass = RaysPass::new(device, frame, answers, stream, id);
            build.graph.add_pass(Box::new(pass));
            Ok(())
        }),
        // Written with the hit.
        surface: Arc::new(|_, _, _| Ok(())),
        // Nothing is seen through it.
        way: stream::no_way(),
    }
}
