//! Snow on what is lit as it is drawn is the snow the G-buffer would have: the
//! same scene through Deferred and Forward gives the same picture, within what
//! the G-buffer's packing rounds. Where the surfaces do not say what moves
//! (`SURFACE_FLAG_MOVES`), a forward frame takes the G-buffer's way.
//!
//! `FORWARD_PICTURES=<dir>` keeps the pictures there, as PPM.

use std::sync::Arc;

use glam::{Mat4, Quat, Vec3};
use helio::{required_wgpu_limits, Camera, RendererBuilder, RendererConfig};
use helio_feature_api::FeatureSet;
use helio_light_host::LightComponent;
use helio_loose_ground_api::{
    Around, Ground, Layer, Look, Patch, PatchKey, Sample, Stuff, LOOSE_LAYERS, SAMPLES, UNIT,
};
use helio_mats::host_rows::MaterialComponent;
use helio_mats::BINDLESS_MATERIAL_FEATURES;
use helio_mesh_api::INSTANCE_FLAG_CASTS_SHADOW;
use helio_mesh_host::{presets, MeshComponent, StaticObjectComponent};
use helio_pass_loose_ground::LooseGroundFeature;
use helio_presets::{AoQuality, AoSettings, Preset};

const SIZE: [u32; 2] = [320, 180];
/// Frames before the picture is read, once no pipeline compiles any more: the
/// shadow maps have their final size.
const FRAMES: u32 = 40;

/// A box of half extent 1.
fn solid() -> (Vec<helio_mesh_api::PackedVertex>, Vec<u32>) {
    let (mut vertices, mut indices) = (Vec::new(), Vec::new());
    let mut face = |n: Vec3, u: Vec3, v: Vec3| {
        let base = vertices.len() as u32;
        for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            vertices.push(helio_mesh_api::PackedVertex::from_components(
                (n + u * a + v * b).to_array(),
                n.to_array(),
                [(a + 1.0) * 0.5, (b + 1.0) * 0.5],
                u.to_array(),
                1.0,
            ));
        }
        indices.extend([0, 1, 2, 0, 2, 3].map(|corner: u32| base + corner));
    };
    for (n, u) in [(Vec3::X, Vec3::Y), (Vec3::Y, Vec3::Z), (Vec3::Z, Vec3::X)] {
        face(n, u, n.cross(u));
        face(-n, n.cross(u), u);
    }
    (vertices, indices)
}

fn populate(world: &mut pulsar_scenedb::World) {
    let mesh = world.spawn();
    let (vertices, indices) = solid();
    world.insert(mesh, MeshComponent { vertices, indices });
    let store = world.gpu_mirror().cloned().unwrap();
    let vertices = MeshComponent::vertices_gpu_handle(store.store(), mesh.index()).unwrap();
    let indices = MeshComponent::indices_gpu_handle(store.store(), mesh.index()).unwrap();
    // The ground and two boxes.
    for (half, turn, centre, color) in [
        ([20.0, 0.5, 20.0], 0.0, [0.0, -0.5, 0.0], [0.5, 0.5, 0.5]),
        ([0.8, 1.0, 0.8], 0.4, [-1.5, 1.0, 0.0], [0.2, 0.3, 0.8]),
        ([0.8, 1.0, 0.8], 0.2, [1.8, 1.0, 0.0], [0.8, 0.7, 0.2]),
    ] {
        let (half, centre) = (Vec3::from(half), Vec3::from(centre));
        let [r, g, b] = color;
        let material = helio_mats::MaterialRow::new([r, g, b, 1.0], 0.7, 0.0, [0.0; 3], 0.0);
        let class = material.material_class;
        let material_entity = world.spawn();
        world.insert(material_entity, MaterialComponent::from(material));
        let row = helio_mesh_api::StaticObjectRow::new(
            mesh.index(),
            mesh.generation().wrapping_add(1),
            material_entity.index(),
            material_entity.generation().wrapping_add(1),
            Mat4::from_scale_rotation_translation(half, Quat::from_rotation_y(turn), centre),
            [centre.x, centre.y, centre.z, half.length()],
            indices.count,
            indices.offset,
            vertices.offset as i32,
            class,
            0,
            INSTANCE_FLAG_CASTS_SHADOW,
        );
        let entity = world.spawn();
        world.insert(entity, StaticObjectComponent::from(row));
    }

    let sun = Vec3::new(0.5, -0.8, -0.35).normalize();
    for light in [
        helio_light_api::GpuLight {
            direction_outer: [sun.x, sun.y, sun.z, 0.0],
            color_intensity: [1.0, 0.95, 0.9, 3.0],
            shadow_index: 0,
            light_type: helio_light_api::LightType::Directional as u32,
            ..Default::default()
        },
        // Lights the sides that face the camera.
        helio_light_api::GpuLight {
            position_range: [0.0, 2.5, 5.0, 14.0],
            color_intensity: [1.0, 0.9, 0.8, 30.0],
            shadow_index: 0,
            light_type: helio_light_api::LightType::Point as u32,
            ..Default::default()
        },
    ] {
        let entity = world.spawn();
        world.insert(
            entity,
            LightComponent::from(helio_light_api::LightRow::from(light)),
        );
    }
}

/// 15 cm of snow with a hole trodden in it, in fine cells round the middle and
/// in coarse ones further out.
fn snow() -> Arc<Layer> {
    let deep = |metres: f64| (metres / UNIT) as i32;
    let patch = |hole: bool| -> Arc<Patch> {
        let side = SAMPLES as i32;
        let samples = (0..side * side).map(|index| {
            let (x, y) = (index % side - 1, index / side - 1);
            let trodden = hole && (20..40).contains(&x) && (16..48).contains(&y);
            let deep = deep(if trodden { 0.04 } else { 0.15 });
            Sample {
                top: deep,
                lies: Sample::lies(deep, 0, 0),
            }
        });
        Arc::new(samples.collect())
    };
    let near = [0, 1].map(|z| (0, [0, z]));
    let far = [[-1, -1], [0, -1], [-1, 0], [0, 0]].map(|at| (2, at));
    let patches = near.into_iter().chain(far).map(|(level, at)| {
        let key = PatchKey { level, face: 0, at };
        (key, patch(level == 0))
    });
    let layer = Layer {
        id: 1,
        look: Look {
            stuff: Stuff::Snow,
            cubes: false,
        },
        ground: Ground::Flat { cell: 0.025 },
        cover: Sample::lies(deep(0.15), 0, 0),
        weather: None,
        around: Arc::new(Around::default()),
        space: 0,
    };
    layer.around.show(patches.collect());
    Arc::new(layer)
}

fn scene(device: &Arc<wgpu::Device>, queue: &Arc<wgpu::Queue>) -> pulsar_scenedb::SceneDb {
    let mut scene = pulsar_scenedb::SceneDb::new();
    let ctx = pulsar_scenedb::gpu::EngineGpuContext::new(device.clone(), queue.clone());
    let store = pulsar_scenedb::gpu::SceneGpuStore::new(
        &ctx,
        pulsar_scenedb::gpu::SceneGpuConfig {
            classes: Vec::new(),
            tombstone_headroom: 0,
            max_cells_metadata: 0,
        },
    );
    MeshComponent::register_gpu_columns_growable(&store, 64, device);
    MaterialComponent::register_gpu_columns_growable(&store, 64, device);
    StaticObjectComponent::register_gpu_columns_growable(&store, 64, device);
    LightComponent::register_gpu_columns_growable(&store, helio_light_api::MAX_LIGHTS, device);
    scene
        .world
        .attach_gpu_mirror(pulsar_scenedb::gpu::GpuMirrorHandle::new(
            Arc::new(store),
            queue.clone(),
        ));
    populate(&mut scene.world);
    scene.world.flush_gpu_mirror(queue);
    scene
}

/// The last of [`FRAMES`] frames of `preset` on a device with `features`: RGBA
/// bytes, row by row, and the passes of the frame.
async fn picture(
    adapter: &wgpu::Adapter,
    features: wgpu::Features,
    preset: Preset,
    snowed: bool,
) -> (Vec<u8>, Vec<&'static str>) {
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor {
            required_features: features,
            required_limits: required_wgpu_limits(adapter.limits()),
            experimental_features: helio::required_experimental_features(features),
            ..Default::default()
        })
        .await
        .expect("device");
    let (device, queue) = (Arc::new(device), Arc::new(queue));
    let errors = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let scene = scene(&device, &queue);
    let [width, height] = SIZE;
    let config = RendererConfig::new(width, height, wgpu::TextureFormat::Rgba8Unorm)
        .with_ssr(false)
        .with_planar_reflections(false)
        .with_feature(AoSettings {
            quality: AoQuality::Off,
            ..AoSettings::default()
        })
        .with_feature(helio_light_api::ShadowSettings {
            contact_distance: 0.0,
            // Deferred reads the same maps with an edge one texel wide.
            forward_sun_edge_texels: 0.5,
            ..Default::default()
        });
    let extra = FeatureSet::new().with(LooseGroundFeature::default());
    let mut renderer = RendererBuilder::new(
        config.clone(),
        scene.world.gpu_mirror().cloned().expect("mirror"),
    )
    .with_pass_build_context(Box::new(move |ctx| {
        presets::with(preset, &extra).build(ctx)
    }))
    .with_external_device()
    .build(
        Arc::clone(&device),
        Arc::clone(&queue),
        width,
        height,
        config.surface_format,
    );
    renderer.set_jitter_enabled(false);
    if snowed {
        renderer.set_scene_payload(&LOOSE_LAYERS, Arc::new(vec![snow()]));
    }
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: config.surface_format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = target.create_view(&Default::default());
    let camera = Camera::perspective_look_at(
        Vec3::new(0.0, 3.0, 8.0),
        Vec3::new(0.2, 0.9, 0.0),
        Vec3::Y,
        0.9,
        width as f32 / height as f32,
        0.1,
        200.0,
    );
    let mut settled = 0;
    while settled < FRAMES {
        renderer.render(&camera, &view).expect("frame");
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        // The material variants compile off the frame.
        settled = if helio_core::compile::in_flight() == 0 {
            settled + 1
        } else {
            0
        };
    }
    if let Some(error) = errors.pop().await {
        panic!("{preset:?}: {error}");
    }
    if let helio::PipelineStatus::Invalid {
        reason, details, ..
    } = renderer.pipeline_status()
    {
        panic!("{preset:?}: {reason}: {}", details.join("\n"));
    }

    let row = width * 4;
    let stride = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(stride * height),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        target.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &staging,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(stride),
                rows_per_image: None,
            },
        },
        target.size(),
    );
    queue.submit([encoder.finish()]);
    staging
        .slice(..)
        .map_async(wgpu::MapMode::Read, |r| r.expect("map"));
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let mapped = staging.slice(..).get_mapped_range().expect("range");
    let rows = mapped.chunks(stride as usize);
    let bytes: Vec<u8> = rows
        .flat_map(|line| &line[..row as usize])
        .copied()
        .collect();
    // A pipeline that did not build draws black, like any other.
    let lit = bytes.chunks(4).filter(|p| p[..3].iter().any(|&c| c > 16));
    assert!(lit.count() * 8 > bytes.len(), "{preset:?} drew nothing");
    (bytes, renderer.graph_members())
}

fn keep(name: &str, picture: &[u8]) {
    let Some(folder) = std::env::var_os("FORWARD_PICTURES") else {
        return;
    };
    let mut ppm = format!("P6 {} {} 255\n", SIZE[0], SIZE[1]).into_bytes();
    ppm.extend(picture.chunks(4).flat_map(|pixel| &pixel[..3]));
    std::fs::write(std::path::Path::new(&folder).join(name), ppm).expect("picture");
}

fn mean_difference(a: &[u8], b: &[u8]) -> f64 {
    let off = a.iter().zip(b).map(|(a, b)| f64::from(a.abs_diff(*b)));
    off.sum::<f64>() / a.len() as f64
}

/// The two pictures differ by rounding.
fn assert_alike(a: &[u8], b: &[u8]) {
    assert_alike_within(a, b, 0.002);
}

/// [`assert_alike`], with `most` of the pixels allowed to be off by over 8.
fn assert_alike_within(a: &[u8], b: &[u8], most: f64) {
    let off: Vec<u8> = a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).collect();
    let mean = mean_difference(a, b);
    let far = off.chunks(4).filter(|p| p.iter().any(|d| *d > 8)).count();
    let share = far as f64 / (off.len() / 4) as f64;
    eprintln!("mean difference {mean:.3} of 255, {share:.4} of the pixels off by over 8");
    assert!(
        mean < 0.25 && share < most,
        "mean {mean:.3}, share {share:.4}"
    );
}

/// The adapter and the least features the tests draw with.
async fn adapter(test: &str) -> Option<(wgpu::Adapter, wgpu::Features)> {
    let instance = wgpu::Instance::new(helio_core::wgpu_instance_descriptor().with_env());
    let Ok(adapter) = instance.request_adapter(&Default::default()).await else {
        eprintln!("GPU_VALIDATION_SKIPPED_NO_ADAPTER: {test}");
        return None;
    };
    let needed = wgpu::Features::INDIRECT_FIRST_INSTANCE | BINDLESS_MATERIAL_FEATURES;
    if !adapter.features().contains(needed) {
        eprintln!("GPU_VALIDATION_SKIPPED_NO_BINDLESS_TIER: {test}");
        return None;
    }
    Some((adapter, needed))
}

#[test]
fn a_forward_frame_shows_the_snow_of_a_deferred_one() {
    pollster::block_on(async {
        let Some((adapter, needed)) = adapter("snow on forward surfaces").await else {
            return;
        };
        let (deferred, passes) = picture(&adapter, needed, Preset::DeferredFxaa, true).await;
        for own in ["LooseGround", "LooseGroundCover"] {
            assert!(passes.contains(&own), "{own}: {passes:?}");
        }
        let (forward, passes) = picture(&adapter, needed, Preset::Forward, true).await;
        keep("deferred_snow.ppm", &deferred);
        keep("forward_snow.ppm", &forward);
        let of_the_gbuffer = [
            "GBuffer",
            "LooseGround",
            "LooseGroundCover",
            "ForwardResolve",
        ];
        let of_forward = ["LooseGroundForward", "LooseGroundCovers"];
        let contract = helio_frame_api::gbuffer::SURFACE_SNIPPET.source;
        if contract.contains("const SURFACE_FLAG_MOVES") {
            for own in of_forward {
                assert!(passes.contains(&own), "{own}: {passes:?}");
            }
            for other in of_the_gbuffer {
                assert!(!passes.contains(&other), "{other}: {passes:?}");
            }
            // The snow tilts the shading normal. Deferred offsets its shadow
            // lookup along it (the G-buffer has no other), Forward along the
            // drawn face, so the edge of a shadow on snow lands a pixel or two
            // apart.
            assert_alike_within(&deferred, &forward, 0.006);
        } else {
            for own in of_the_gbuffer {
                assert!(passes.contains(&own), "{own}: {passes:?}");
            }
            for other in of_forward {
                assert!(!passes.contains(&other), "{other}: {passes:?}");
            }
        }
        let (bare, passes) = picture(&adapter, needed, Preset::Forward, false).await;
        for own in of_forward.into_iter().chain(of_the_gbuffer) {
            assert!(!passes.contains(&own), "{own}: {passes:?}");
        }
        let changed = mean_difference(&forward, &bare);
        assert!(changed > 2.0, "the snow changes {changed:.3} of 255");
    });
}
