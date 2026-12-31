use helio_core::shader::ShaderSnippet;
use helio_frame_api::rays::stream::RayClass;

/// Reads and validates `whole`, a shader as the graphics card gets it.
fn validate(name: &str, whole: &str) {
    let module = naga::front::wgsl::parse_str(whole)
        .unwrap_or_else(|error| panic!("{name}: {}", error.emit_to_string(whole)));
    let mut validator = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    );
    if let Err(error) = validator.validate(&module) {
        panic!("{name}: {}", error.emit_to_string(whole));
    }
}

/// The shaders, put together as the passes do.
#[test]
fn the_shaders_validate() {
    let surface = crate::pass::Drawer::gbuffer();
    let sources: [(&str, &str, &[ShaderSnippet]); 5] = [
        ("surface", &surface.source, &surface.snippets),
        (
            "cover",
            include_str!("../shaders/loose_ground_cover.wgsl"),
            &crate::pass::COVER_SNIPPETS,
        ),
        (
            "rays",
            include_str!("../shaders/loose_ground_rays.wgsl"),
            &crate::rays::SNIPPETS,
        ),
        (
            "wet mask",
            include_str!("../shaders/wet_ground_mask.wgsl"),
            &crate::wet::MASK_SNIPPETS,
        ),
        (
            "wet",
            include_str!("../shaders/wet_ground_apply.wgsl"),
            &crate::wet::APPLY_SNIPPETS,
        ),
    ];
    for (name, source, snippets) in sources {
        validate(name, &helio_core::shader::resolve_with(source, snippets));
    }
}

/// The near surface lit as it is drawn validates with every set of lights a
/// device may have room for and with either form of the scene's textures; and
/// with the cover's change in it, which has the wind and all of the surface's
/// own snippets a second time.
#[test]
fn the_forward_shader_validates_with_the_cover_and_without() {
    use helio_frame_api::surface_change::SurfaceChanges;
    use helio_light_api::{ForwardLightParts, ForwardLighting};
    use helio_mats::{MaterialBindingConfig, MaterialBindingMode};

    let mut registry = helio_feature_api::NodeRegistry::new();
    registry.provide(crate::change::cover_change());
    let covers = SurfaceChanges::registered(&registry);
    assert_eq!(covers.iter().count(), 1);
    let table = |mode| MaterialBindingConfig {
        mode,
        max_textures: 4,
    };
    for (shadows, probes) in [(false, false), (true, false), (true, true)] {
        for (textures, changes) in [
            (None, SurfaceChanges::default()),
            (
                Some(table(MaterialBindingMode::BindingArray)),
                covers.clone(),
            ),
            (Some(table(MaterialBindingMode::Expanded)), covers.clone()),
        ] {
            let parts = ForwardLightParts { shadows, probes };
            let light = ForwardLighting::snippets(parts, &changes);
            let mut source = crate::forward::forward_source(textures);
            // Before the surfaces' contract has it the change is not registered.
            if !changes.is_empty() && !crate::change::surfaces_say_what_moves() {
                source.push_str("\nconst SURFACE_FLAG_MOVES: u32 = 512u;\n");
            }
            let snippets = crate::forward::forward_snippets(light);
            let whole = helio_core::shader::resolve_with(&source, &snippets);
            let mode = textures.map(|table| table.mode);
            validate(
                &format!("forward, shadows {shadows}, probes {probes}, {mode:?}"),
                &whole,
            );
        }
    }
}

/// A device, or none where the machine has no adapter.
fn gpu() -> Option<(wgpu::Device, wgpu::Queue)> {
    let instance = wgpu::Instance::new(helio_core::wgpu_instance_descriptor());
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
        eprintln!("skipping: no GPU adapter available");
        return None;
    };
    let device = wgpu::DeviceDescriptor {
        required_limits: adapter.limits(),
        ..Default::default()
    };
    Some(pollster::block_on(adapter.request_device(&device)).unwrap())
}

/// The passes' pipelines are made as they are.
#[test]
fn the_pipelines_are_valid() {
    let Some((device, _)) = gpu() else { return };
    let errors = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let surface = crate::pass::Drawer::gbuffer();
    crate::pass::SurfacePrograms::build(&device, Default::default(), &surface);
    crate::pass::CoverPrograms::build(&device);
    crate::wet::Program::mask(&device);
    crate::wet::Program::apply(&device);
    for class in [RayClass::Nearest, RayClass::Occlusion] {
        crate::rays::Program::build(&device, class);
    }
    let error = pollster::block_on(errors.pop());
    assert!(error.is_none(), "{error:?}");
}

/// What `source`, whose `main` is run for each of `count`, writes: `stride`
/// bytes for each at binding 2, from the uniform and the list at 0 and 1.
fn answers(
    (device, queue): (&wgpu::Device, &wgpu::Queue),
    (source, snippets): (&str, &[ShaderSnippet]),
    [uniform, input]: [&[u8]; 2],
    count: u32,
    stride: u64,
) -> Vec<u8> {
    use wgpu::util::DeviceExt;
    let module = helio_core::shader::module_with(device, "loose ground test", source, snippets);
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    let buffer = |contents: &[u8], usage| {
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents,
            usage,
        })
    };
    let uniform = buffer(uniform, wgpu::BufferUsages::UNIFORM);
    let input = buffer(input, wgpu::BufferUsages::STORAGE);
    let size = u64::from(count) * stride;
    let make = |usage| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size,
            usage,
            mapped_at_creation: false,
        })
    };
    let output = make(wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
    let read = make(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ);
    let mut binding = 0;
    let entries = [&uniform, &input, &output].map(|buffer| {
        binding += 1;
        wgpu::BindGroupEntry {
            binding: binding - 1,
            resource: buffer.as_entire_binding(),
        }
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &entries,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(count, 1, 1);
    }
    encoder.copy_buffer_to_buffer(&output, 0, &read, 0, size);
    queue.submit([encoder.finish()]);
    read.slice(..)
        .map_async(wgpu::MapMode::Read, |r| r.unwrap());
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let data = read.slice(..).get_mapped_range().unwrap();
    data.to_vec()
}

/// What the weather leaves is the same for the ground around the eye, which
/// the game lays, and for the cover further away.
#[test]
fn the_weather_leaves_the_same_near_and_far() {
    use glam::{DVec3, Vec3, Vec4};
    use helio_loose_ground_api::weather::{Climate, Weathered};
    use helio_loose_ground_api::{Around, Ground, Layer, Look, Sample, Stuff, UNIT};

    let Some((device, queue)) = gpu() else { return };
    let source = "//!use helio_prelude
//!use loose_ground_place
//!use loose_ground_noise
//!use loose_ground_look
//!use loose_ground_weather
@group(0) @binding(0) var<uniform> loose_layer: LooseLayer;
@group(0) @binding(1) var<storage, read> loose_lands: array<vec4<f32>>;
fn loose_land_at(at: i32) -> vec3<f32> { return loose_lands[at].xyz; }
@group(0) @binding(2) var<storage, read_write> left: array<u32>;
@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let land = loose_lands[id.x];
    left[id.x] = loose_weathered(land.xyz, land.w);
}";
    let mut lands = Vec::new();
    for warmth in [250.0, 262.0, 268.5, 272.0, 275.0, 281.0, 300.0] {
        for snow in [0.0, 3.0, 60.0] {
            for soaked in [0.0, 0.07, 0.2, 0.5, 1.0] {
                for height in [-200.0, 0.0, 900.0, 5000.0] {
                    lands.push(Vec4::new(warmth, snow, soaked, height));
                }
            }
        }
    }
    let (lapse, deep) = (0.0065, 0.009);
    let most = Sample::lies((0.4 / UNIT) as i32, 30, 0);
    for stuff in [Stuff::Snow, Stuff::Mud, Stuff::Sand] {
        let layer = Layer {
            id: 1,
            look: Look {
                stuff,
                cubes: false,
            },
            ground: Ground::Flat { cell: 0.025 },
            cover: 0,
            weather: Some(Climate {
                lapse,
                deep,
                most,
                near: Weathered::default(),
                lands: None,
            }),
            around: std::sync::Arc::new(Around::default()),
            space: 0,
        };
        let row = crate::frame::GpuLayer::of(
            &layer,
            DVec3::ZERO,
            Vec3::ZERO,
            crate::Reach::default(),
            [64, 64],
        );
        let snippets = [
            crate::pass::PLACE,
            crate::pass::NOISE,
            crate::pass::LOOK,
            crate::pass::WEATHER,
        ];
        let data = answers(
            (&device, &queue),
            (source, &snippets),
            [bytemuck::bytes_of(&row), bytemuck::cast_slice(&lands)],
            lands.len() as u32,
            4,
        );
        for (land, left) in lands.iter().zip(bytemuck::cast_slice::<u8, u32>(&data)) {
            let of = Weathered {
                warmth: land.x,
                snow: land.y,
                soaked: land.z,
                _pad: 0.0,
            };
            let lies = of.lies(stuff, lapse, land.w);
            let depth = (f64::from(lies.load * deep) / UNIT).min(f64::from(most & 0xffff));
            let share = |part: f32| (part * 255.0).round() as u8;
            let right = [
                depth as u32,
                u32::from(share(lies.firm).max(30)),
                share(lies.wet).into(),
            ];
            let left = [left & 0xffff, left >> 16 & 0xff, left >> 24];
            // 1/16 mm, and one step of a share.
            let same = left.iter().zip(right).zip([4, 1, 1]);
            for ((left, right), may) in same {
                assert!(
                    left.abs_diff(right) <= may,
                    "{stuff:?} {land}: {left}, {right}"
                );
            }
        }
    }
}

/// From near and from orbit, a place all round a planet has the land that is there.
#[test]
fn a_place_has_its_own_land() {
    use glam::{DQuat, DVec3, Vec3, Vec4};
    use helio_loose_ground_api::weather::{Climate, Weathered, LANDS};
    use helio_loose_ground_api::{Around, Ground, Layer, Look, Stuff};

    let Some((device, queue)) = gpu() else { return };
    const RADIUS: f64 = 6_371_000.0;
    let source = "//!use helio_prelude
//!use loose_ground_place
//!use loose_ground_noise
//!use loose_ground_look
//!use loose_ground_weather
@group(0) @binding(0) var<uniform> loose_layer: LooseLayer;
@group(0) @binding(1) var<storage, read> loose_lands: array<vec4<f32>>;
fn loose_land_at(at: i32) -> vec3<f32> { return loose_lands[at].xyz; }
@group(0) @binding(2) var<storage, read_write> found: array<vec4<f32>>;
@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let places = u32(6 * LOOSE_LANDS * LOOSE_LANDS);
    let spot = loose_spot(loose_lands[places + id.x].xyz);
    let f = loose_layer.faces[spot.face];
    let on = f.part + spot.cells;
    let whole = floor(on);
    let land = loose_land(spot.face, f.cell + vec2<i32>(whole), on - whole);
    found[id.x] = vec4<f32>(land, loose_layer.high + spot.over);
}";
    let turn = DQuat::from_euler(glam::EulerRot::XYZ, 0.7, -1.9, 0.4);
    let faces = [
        [DVec3::X, DVec3::NEG_Z, DVec3::Y],
        [DVec3::NEG_X, DVec3::Z, DVec3::Y],
        [DVec3::Y, DVec3::X, DVec3::NEG_Z],
        [DVec3::NEG_Y, DVec3::X, DVec3::Z],
        [DVec3::Z, DVec3::X, DVec3::Y],
        [DVec3::NEG_Z, DVec3::NEG_X, DVec3::Y],
    ]
    .map(|sides| sides.map(|side| turn * side));
    // The land at a place is the way to it.
    let step = std::f64::consts::FRAC_PI_2 / (LANDS - 1) as f64;
    let middle = (LANDS / 2) as f64;
    let lands = (0..6 * LANDS * LANDS).map(|index| {
        let on = [index % LANDS, index / LANDS % LANDS];
        let [a, b] = on.map(|n| ((n as f64 - middle) * step).tan());
        let [out, x, y] = faces[index / (LANDS * LANDS)];
        (out + x * a + y * b).normalize().as_vec3().extend(0.0)
    });
    let lands: Vec<Vec4> = lands.collect();
    for up in [40_000.0, 7_180_000.0, 60_000_000.0] {
        for way in [
            DVec3::new(-0.6, 0.5, 0.62),
            DVec3::X,
            DVec3::new(-0.1, -1.0, 0.98),
        ] {
            let eye = way.normalize() * (RADIUS + up);
            let layer = Layer {
                id: 1,
                look: Look {
                    stuff: Stuff::Snow,
                    cubes: false,
                },
                ground: Ground::Round {
                    middle: DVec3::ZERO,
                    faces,
                    radius: RADIUS,
                    cell: 0.025 / RADIUS,
                },
                cover: 0,
                weather: Some(Climate {
                    lapse: 0.0065,
                    deep: 0.01,
                    most: 1,
                    near: Weathered::default(),
                    lands: None,
                }),
                around: std::sync::Arc::new(Around::default()),
                space: 0,
            };
            let row = crate::frame::GpuLayer::of(
                &layer,
                eye,
                Vec3::ZERO,
                crate::Reach::default(),
                [64, 64],
            );
            // All of the planet that is seen from there, 900 m over 0.
            let mut ways = Vec::new();
            for x in -12..=12 {
                for y in -12..=12 {
                    for z in [-1.0, -0.4, 0.4, 1.0] {
                        let way = DVec3::new(f64::from(x) / 12.0, f64::from(y) / 12.0, z);
                        let way = way.normalize();
                        if way.dot(eye) > RADIUS {
                            ways.push(way);
                        }
                    }
                }
            }
            let places = ways.iter().map(|way| {
                let at = *way * (RADIUS + 900.0) - eye;
                at.as_vec3().extend(0.0)
            });
            let input: Vec<Vec4> = lands.iter().copied().chain(places).collect();
            if ways.is_empty() {
                continue;
            }
            let snippets = [
                crate::pass::PLACE,
                crate::pass::NOISE,
                crate::pass::LOOK,
                crate::pass::WEATHER,
            ];
            let data = answers(
                (&device, &queue),
                (source, &snippets),
                [bytemuck::bytes_of(&row), bytemuck::cast_slice(&input)],
                ways.len() as u32,
                16,
            );
            for (way, found) in ways.iter().zip(bytemuck::cast_slice::<u8, Vec4>(&data)) {
                let off = found.truncate().as_dvec3().distance(*way);
                assert!(off < 0.001, "{up} m up: {found} at {way}");
                assert!(
                    (found.w - 900.0).abs() < 20.0,
                    "{up} m up: {} m high",
                    found.w
                );
            }
        }
    }
}

/// Dry sand flies in a strong wind and in no other, in streaks that go with the air; wet
/// sand, mud and what is far away have none.
#[test]
fn sand_flies_in_a_storm_and_goes_with_it() {
    let Some((device, queue)) = gpu() else { return };
    let source = "//!use helio_prelude
//!use loose_ground_place
//!use loose_ground_noise
//!use loose_ground_look
//!use frame_wind
//!use frame_wind_resolve
//!use loose_ground_flies
struct Ask { wind: f32, wet: f32, stuff: f32, wide: f32, time: f32, moved: f32, _a: f32, _b: f32 }
@group(0) @binding(0) var<uniform> loose_layer: LooseLayer;
@group(0) @binding(1) var<storage, read> ask: Ask;
@group(0) @binding(2) var<storage, read_write> found: array<vec4<f32>>;
@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let blows = vec3<f32>(ask.wind, 0.0, 0.0);
    let row = WindRow(blows, 0.6, blows, 20.0, vec3<f32>(0.0), 0u, vec3<f32>(0.0), 0.0);
    // Far from the world's origin.
    let frame = WindFrame(vec3<i32>(-6371000, 40, 900), ask.time, vec3<f32>(0.25), 0.1);
    let wind = wind_frame(row, frame, ask.time);
    let at = vec3<f32>(f32(id.x % 64u) * 0.1 + ask.moved, 0.0, f32(id.x / 64u) * 0.1);
    let flies = loose_flies(wind, u32(ask.stuff), LooseLies(0.1, 0.0, ask.wet), at, vec3<f32>(0.0, 1.0, 0.0), ask.wide);
    found[id.x] = vec4<f32>(flies, 0.0, 0.0, loose_layer.cell);
}";
    let snippets = [
        crate::pass::PLACE,
        crate::pass::NOISE,
        crate::pass::LOOK,
        helio_frame_api::wind::SNIPPET,
        helio_frame_api::wind::RESOLVE_SNIPPET,
        crate::pass::FLIES,
    ];
    let layer = vec![0u8; std::mem::size_of::<crate::frame::GpuLayer>()];
    let flies = |ask: [f32; 6]| -> Vec<f32> {
        let mut all = [0.0f32; 8];
        all[..6].copy_from_slice(&ask);
        let data = answers(
            (&device, &queue),
            (source, &snippets),
            [&layer, bytemuck::cast_slice(&all)],
            64 * 64,
            16,
        );
        let rows = bytemuck::cast_slice::<u8, glam::Vec4>(&data).iter();
        rows.map(|row| row.x).collect()
    };
    let mean = |all: &[f32]| all.iter().sum::<f32>() / all.len() as f32;
    let apart = |all: &[f32], other: &[f32]| {
        let off: Vec<f32> = all.iter().zip(other).map(|(a, b)| (a - b).abs()).collect();
        mean(&off)
    };
    const SAND: f32 = 2.0;
    let storm = flies([18.0, 0.0, SAND, 0.01, 3.0, 0.0]);
    let part = mean(&storm);
    assert!((0.1..0.8).contains(&part), "{part} of the ground");
    let lines = storm.chunks(64);
    let ways = [
        lines
            .clone()
            .flat_map(|line| line.windows(4))
            .map(|w| (w[0] - w[3]).abs())
            .sum::<f32>(),
        (0..61 * 64)
            .map(|n| (storm[n] - storm[n + 3 * 64]).abs())
            .sum::<f32>(),
    ];
    assert!(
        ways[1] > 1.3 * ways[0],
        "drawn out along the wind: {ways:?}"
    );
    // A tenth of a second later all of it is 1.8 m further.
    let later = flies([18.0, 0.0, SAND, 0.01, 3.1, 1.8]);
    let stood = flies([18.0, 0.0, SAND, 0.01, 3.1, 0.0]);
    let (went, stood) = (apart(&storm, &later), apart(&storm, &stood));
    assert!(went < 0.02 && stood > 5.0 * went, "{went}, {stood}");
    // From far away the same, without the streaks.
    let far = flies([18.0, 0.0, SAND, 5.0, 3.0, 0.0]);
    assert!((mean(&far) - part).abs() < 0.12, "{} {part}", mean(&far));
    let none = [
        [3.0, 0.0, SAND, 0.01, 3.0, 0.0],
        [18.0, 0.6, SAND, 0.01, 3.0, 0.0],
        [18.0, 0.0, 1.0, 0.01, 3.0, 0.0],
    ];
    for ask in none {
        assert_eq!(
            flies(ask).iter().fold(0.0, |a: f32, b| a.max(*b)),
            0.0,
            "{ask:?}"
        );
    }
}

/// Places near the eye from the shaders' 32 bits, against 64: on flat ground
/// far from the origin and round a planet of the Earth's size, in the middle
/// of a face, near its corner and over its edge.
#[test]
fn a_cell_is_where_the_ground_has_it() {
    use glam::{DQuat, DVec3, IVec4, Vec3, Vec4};
    use helio_loose_ground_api::{Around, Ground, Layer, Look, Stuff};

    let Some((device, queue)) = gpu() else { return };
    const RADIUS: f64 = 6_371_000.0;
    let (cell, turn) = (
        0.025,
        DQuat::from_euler(glam::EulerRot::XYZ, 0.7, -1.9, 0.4),
    );
    let middle = DVec3::new(3.0e6, -9.0e6, 1.2e7);
    let faces = [
        [DVec3::X, DVec3::NEG_Z, DVec3::Y],
        [DVec3::NEG_X, DVec3::Z, DVec3::Y],
        [DVec3::Y, DVec3::X, DVec3::NEG_Z],
        [DVec3::NEG_Y, DVec3::X, DVec3::Z],
        [DVec3::Z, DVec3::X, DVec3::Y],
        [DVec3::NEG_Z, DVec3::NEG_X, DVec3::Y],
    ]
    .map(|sides| sides.map(|side| turn * side));
    let round = Ground::Round {
        middle,
        faces,
        radius: RADIUS,
        cell: cell / RADIUS,
    };
    let grounds = [
        (Ground::Flat { cell }, [0, 0]),
        (round, [40_000, -90_000]),
        (round, [199_000_000, 187_000_000]),
        (round, [200_141_000, -60_000_000]),
    ];
    // Where the ground has a cell's corner, `over` its 0.
    let truth = |ground: &Ground, face: usize, at: [i32; 2], over: f64| match ground {
        Ground::Flat { cell } => DVec3::new(f64::from(at[0]) * cell, over, f64::from(at[1]) * cell),
        Ground::Round {
            middle,
            faces,
            radius,
            cell,
        } => {
            let [up, a, b] = faces[face];
            let [x, y] = at.map(|n| (f64::from(n) * cell).tan());
            *middle + (up + a * x + b * y).normalize() * (radius + over)
        }
    };
    let source = "//!use helio_prelude
//!use loose_ground_place
@group(0) @binding(0) var<uniform> loose_layer: LooseLayer;
@group(0) @binding(1) var<storage, read_write> cells: array<vec4<i32>>;
@group(0) @binding(2) var<storage, read_write> places: array<vec4<f32>>;
@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let c = cells[id.x];
    let f = loose_layer.faces[c.w];
    let there = loose_place(f, vec2<f32>(c.xy - f.cell) - f.part, loose_over_eye(c.z));
    let spot = loose_spot(there.at);
    places[id.x * 3u] = vec4<f32>(there.at, spot.over - loose_over_eye(c.z));
    places[id.x * 3u + 1u] = vec4<f32>(there.along_a, f32(spot.face));
    let g = loose_layer.faces[spot.face];
    places[id.x * 3u + 2u] = vec4<f32>(vec2<f32>(g.cell - c.xy) + g.part + spot.cells, dot(there.up, spot.up), 0.0);
}";
    for (ground, first) in grounds {
        let eye_over = 212.37;
        let first = if first == [0, 0] {
            [900_000_000 / 25, -500_000]
        } else {
            first
        };
        let eye = truth(&ground, 0, first, eye_over) + DVec3::splat(0.0113);
        let near = Vec3::new(13.5, -7.25, 21.0);
        let layer = Layer {
            id: 1,
            look: Look {
                stuff: Stuff::Snow,
                cubes: false,
            },
            ground,
            cover: 0,
            weather: None,
            around: std::sync::Arc::new(Around::default()),
            space: 0,
        };
        let row = crate::frame::GpuLayer::of(&layer, eye, near, crate::Reach::default(), [64, 64]);
        // Up to 750 m away, and under the eye's feet.
        let mut cells = Vec::new();
        for (x, y) in [
            (0, 0),
            (3, -7),
            (90, 41),
            (-800, 1200),
            (30_000, -2_000),
            (-9_000, 25_000),
        ] {
            for top in [0, 210 * 64_000, 212 * 64_000 + 777] {
                cells.push(IVec4::new(first[0] + x, first[1] + y, top, 0));
            }
        }
        let data = answers(
            (&device, &queue),
            (source, &[crate::pass::PLACE]),
            [bytemuck::bytes_of(&row), bytemuck::cast_slice(&cells)],
            cells.len() as u32,
            48,
        );
        let places: &[[Vec4; 3]] = bytemuck::cast_slice(&data);
        for (c, [at, along, back]) in cells.iter().zip(places) {
            let there = |x: i32| truth(&ground, 0, [c.x + x, c.y], f64::from(c.z) / 64_000.0);
            let far = there(0).distance(eye);
            // A millimetre near by; further away less than a thousandth of a
            // pixel, which is a thousandth of the distance.
            let may = 1e-3_f64.max(far * 1e-6);
            let off = (at.truncate().as_dvec3() - near.as_dvec3()).distance(there(0) - eye);
            assert!(off < may, "{first:?} {c}: {off} m of {far} m");
            let step = along.truncate().as_dvec3().distance(there(1) - there(0));
            assert!(step < 1e-4, "{first:?} {c}: a cell is {step} m off");
            assert!(
                f64::from(at.w.abs()) < may,
                "{first:?} {c}: {} m high",
                at.w
            );
            assert!(back.z > 0.999_999, "{first:?} {c}: up is {}", back.z);
            // Over a face's edge a place is on the next one.
            if along.w == 0.0 {
                let cells = f64::from(back.x.abs().max(back.y.abs())) * cell;
                assert!(cells < 2.0 * may, "{first:?} {c}: {cells} m along");
            }
        }
    }
}

/// A patch of snow, 20 cm on a slope of steps, with a hole trodden in it.
fn trodden(cubes: bool) -> std::sync::Arc<helio_loose_ground_api::Layer> {
    use helio_loose_ground_api::*;
    use std::sync::Arc;

    let side = SAMPLES as i32;
    let samples = (0..side * side).map(|index| {
        let (x, y) = (index % side - 1, index / side - 1);
        let ground = -(x + y).div_euclid(5) * 1600;
        let trodden = (28..36).contains(&x) && (22..42).contains(&y);
        let deep = if trodden { 0.06 } else { 0.2 };
        let deep = (deep / UNIT) as i32;
        Sample {
            top: ground + deep,
            lies: Sample::lies(deep, 0, 0),
        }
    });
    let key = PatchKey {
        level: 0,
        face: 0,
        at: [0, 0],
    };
    let layer = Layer {
        id: 1,
        look: Look {
            stuff: Stuff::Snow,
            cubes,
        },
        ground: Ground::Flat { cell: 0.025 },
        cover: Sample::lies((0.2 / UNIT) as i32, 0, 0),
        weather: None,
        around: Arc::new(Around::default()),
        space: 0,
    };
    let layer = Arc::new(layer);
    let patches = [(key, Arc::new(samples.collect::<Patch>()))];
    layer.around.show(patches.into_iter().collect());
    layer
}

/// One patch from right above and from below its slope, in both looks: nothing of it is
/// missing, and what is seen of it is as high as it says.
#[test]
fn a_patch_has_no_holes() {
    use glam::{DVec3, Vec3};
    use wgpu::util::DeviceExt;

    let Some((device, queue)) = gpu() else { return };
    const SIZE: u32 = 256;
    let programs = {
        let surface = crate::pass::Drawer::gbuffer();
        crate::pass::SurfacePrograms::build(&device, Default::default(), &surface)
    };
    for cubes in [false, true] {
        let layer = trodden(cubes);
        for eye in [Vec3::new(0.8, 2.6, 0.81), Vec3::new(0.9, 1.0, 1.35)] {
            let up = Vec3::new(0.0, 0.3, -1.0);
            let view = glam::camera::rh::view::look_at_mat4(eye, Vec3::new(0.8, -0.1, 0.8), up);
            let proj = helio_core::depth::perspective(0.5, 1.0, 0.05);
            let camera = helio_core::GpuCameraUniforms::new(
                view,
                proj,
                eye,
                0.05,
                1e4,
                0,
                [0.0; 2],
                proj * view,
            );
            let mut frame = crate::frame::Frame::default();
            let to = (&device, &queue);
            let reach = crate::Reach::default();
            frame.update(
                to,
                std::slice::from_ref(&layer),
                &camera,
                DVec3::ZERO,
                [SIZE; 2],
                reach,
            );
            let shown = &frame.layers[&1];
            assert_eq!(shown.count, 4, "all quarters are in view");
            let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents: bytemuck::cast_slice(&[camera; 2]),
                usage: wgpu::BufferUsages::STORAGE,
            });
            let depth = drawn(&device, &queue, &programs, shown, &buffer, SIZE);
            let back = (proj * view).inverse();
            // A ray through every pixel meets what is drawn there.
            let place = |index: usize, depth: f32| {
                let (x, y) = (index as u32 % SIZE, index as u32 / SIZE);
                let at = [x, y].map(|n| (n as f32 + 0.5) / SIZE as f32 * 2.0 - 1.0);
                back.project_point3(Vec3::new(at[0], -at[1], depth))
            };
            let rays = (0..depth.len()).map(|index| (eye, (place(index, 0.5) - eye).normalize()));
            let met = traced(&device, &queue, shown, RayClass::Nearest, rays.collect());
            let (mut sum, mut beside) = (0.0, 0);
            for (index, depth) in depth.iter().enumerate().filter(|(_, depth)| **depth > 0.0) {
                let off = (met[index].t - place(index, *depth).distance(eye)).abs();
                sum += off.min(0.05);
                beside += u32::from(off > 0.02);
            }
            let (sum, beside) = (sum / depth.len() as f32, beside as f32 / depth.len() as f32);
            assert!(
                sum < 0.005 && beside < 0.01,
                "cubes {cubes}, from {eye}: {sum} m off, {beside} beside"
            );
            let mut holes = 0;
            for (index, depth) in depth.iter().enumerate() {
                let (x, y) = (index as u32 % SIZE, index as u32 / SIZE);
                let ndc = Vec3::new(
                    (x as f32 + 0.5) / SIZE as f32 * 2.0 - 1.0,
                    1.0 - (y as f32 + 0.5) / SIZE as f32 * 2.0,
                    *depth,
                );
                if *depth <= 0.0 {
                    holes += 1;
                    continue;
                }
                let at = back.project_point3(ndc);
                let cells = (at.x + at.z) / 0.025;
                // A step of a cube every five cells.
                let slope = 0.2 - (cells - 1.0) / 5.0 * 0.025;
                let off = at.y - slope;
                assert!(
                    (-0.21..0.03).contains(&off),
                    "cubes {cubes}: {at} is {off} m off"
                );
            }
            assert_eq!(holes, 0, "cubes {cubes}, from {eye}");
        }
    }
}

/// Two layers are in one pool, and what one lets go of the other can take; a
/// pool that got too small has all of them again.
#[test]
fn layers_share_the_pool() {
    use glam::{DVec3, Vec3};
    use helio_loose_ground_api::{Layer, Patch, PatchKey, Patches};
    use std::sync::Arc;

    let Some((device, queue)) = gpu() else { return };
    let patch: Arc<Patch> = trodden(false)
        .around
        .patches()
        .values()
        .next()
        .unwrap()
        .clone();
    let patches = |count: i32| -> Patches {
        let keys = (0..count).map(|n| PatchKey {
            level: 0,
            face: 0,
            at: [n % 32, n / 32],
        });
        keys.map(|key| (key, patch.clone())).collect()
    };
    let layer = |id| {
        let one = Arc::into_inner(trodden(false)).unwrap();
        Arc::new(Layer { id, ..one })
    };
    let layers = [layer(1), layer(2)];
    let camera = helio_core::GpuCameraUniforms::new(
        glam::Mat4::IDENTITY,
        helio_core::depth::perspective(0.5, 1.0, 0.05),
        Vec3::new(0.8, 2.0, 0.8),
        0.05,
        1e4,
        0,
        [0.0; 2],
        glam::Mat4::IDENTITY,
    );
    let mut frame = crate::frame::Frame::default();
    // How many each layer shows, and the patches the pool has room for then.
    for (counts, room) in [
        ([200, 56], 256),
        ([56, 200], 256),
        ([200, 200], 512),
        ([1, 1], 512),
    ] {
        for (layer, count) in layers.iter().zip(counts) {
            layer.around.show(patches(count));
        }
        frame.update(
            (&device, &queue),
            &layers,
            &camera,
            DVec3::ZERO,
            [64; 2],
            crate::Reach::default(),
        );
        let [one, two] = [1, 2].map(|id| &frame.layers[&id]);
        assert_eq!(one.samples, two.samples, "one pool");
        let bytes = std::mem::size_of_val(&patch[..]) as u64;
        assert_eq!(one.samples.size(), room * bytes);
        let mut slots: Vec<u32> = one.slots().chain(two.slots()).collect();
        assert_eq!(one.slots().count() as i32, counts[0]);
        assert_eq!(two.slots().count() as i32, counts[1]);
        slots.sort_unstable();
        slots.dedup();
        assert_eq!(slots.len() as i32, counts[0] + counts[1], "a slot each");
    }
    frame.clear();
    assert!(frame.layers.is_empty());
}

/// The sun into a trodden hole: its floor lies in the shadow of its wall as far
/// as the sun is low, and what is beside the hole does not.
#[test]
fn a_hole_lies_in_its_own_shadow() {
    use glam::{DVec3, Vec3};
    let Some((device, queue)) = gpu() else { return };
    for cubes in [false, true] {
        let layer = trodden(cubes);
        let camera = helio_core::GpuCameraUniforms::new(
            glam::Mat4::IDENTITY,
            helio_core::depth::perspective(0.5, 1.0, 0.05),
            Vec3::new(0.8, 2.0, 0.8),
            0.05,
            1e4,
            0,
            [0.0; 2],
            glam::Mat4::IDENTITY,
        );
        let mut frame = crate::frame::Frame::default();
        let reach = crate::Reach::default();
        let to = (&device, &queue);
        frame.update(
            to,
            std::slice::from_ref(&layer),
            &camera,
            DVec3::ZERO,
            [64; 2],
            reach,
        );
        // The ground falls 2.5 cm in 12.5 along x and z; the hole is 14 cm
        // deep, from 70 to 90 cm along x and 55 to 105 along z.
        let top = |x: f32, z: f32, deep: f32| {
            Vec3::new(x, deep - ((x + z) / 0.025 - 1.0) / 5.0 * 0.025 + 0.03, z)
        };
        let sun = |height: f32| Vec3::new(1.0, height, 0.0).normalize();
        let rays = vec![
            // 10 cm from the wall toward the sun, which stands 14 cm over it.
            (top(0.80, 0.8, 0.06), sun(0.5)),
            (top(0.80, 0.8, 0.06), sun(3.0)),
            // Straight up, and from beside the hole.
            (top(0.80, 0.8, 0.06), Vec3::Y),
            (top(1.10, 0.8, 0.20), sun(0.5)),
            (top(0.40, 0.8, 0.20), sun(0.5)),
        ];
        let met = traced(
            &device,
            &queue,
            &frame.layers[&1],
            RayClass::Occlusion,
            rays,
        );
        let dark: Vec<_> = met.iter().map(|hit| hit.through()[0] < 0.5).collect();
        assert_eq!(dark, [true, false, false, false, false], "cubes {cubes}");
    }
}

/// Level snow on a planet does not lie in its own shadow, in the middle of a
/// face and far to its side, whatever the height of the sun.
#[test]
fn level_snow_is_lit_all_round_a_planet() {
    use glam::{DVec3, Vec3};
    use helio_loose_ground_api::*;
    use std::sync::Arc;

    let Some((device, queue)) = gpu() else { return };
    const RADIUS: f64 = 6_371_000.0;
    let cell = 0.025 / RADIUS;
    let sides = [DVec3::Y, DVec3::X, DVec3::Z];
    let place = |cells: [f64; 2], over: f64| {
        let [x, y] = cells.map(|n| (n * cell).tan());
        (sides[0] + sides[1] * x + sides[2] * y).normalize() * (RADIUS + over)
    };
    let deep = (0.3 / UNIT) as i32;
    let height = 147.0;
    let top = Sample {
        top: (height / UNIT) as i32 + deep,
        lies: Sample::lies(deep, 0, 0),
    };
    for middle in [
        [0, 0],
        [40_000, -90_000],
        [61_000_000, 183_000_000],
        [-190_000_000, 170_000_000],
    ] {
        let patch = middle.map(|n: i32| n.div_euclid(64));
        let keys = (0..9).map(|n| PatchKey {
            level: 0,
            face: 0,
            at: [patch[0] + n % 3 - 1, patch[1] + n / 3 - 1],
        });
        let snow: Arc<Patch> = Arc::new((0..SAMPLES * SAMPLES).map(|_| top).collect());
        let layer = Arc::new(Layer {
            id: 1,
            look: Look {
                stuff: Stuff::Snow,
                cubes: false,
            },
            ground: Ground::Round {
                middle: DVec3::ZERO,
                faces: [sides; 6],
                radius: RADIUS,
                cell,
            },
            cover: top.lies,
            weather: None,
            around: Arc::new(Around::default()),
            space: 0,
        });
        layer
            .around
            .show(keys.map(|key| (key, snow.clone())).collect());
        let at = |x: f64, y: f64, over: f64| {
            let cells = [
                f64::from(patch[0]) * 64.0 + x,
                f64::from(patch[1]) * 64.0 + y,
            ];
            place(cells, height + 0.3 + over)
        };
        let origin = at(32.0, 32.0, 1.8);
        let camera = helio_core::GpuCameraUniforms::new(
            glam::Mat4::IDENTITY,
            helio_core::depth::perspective(0.5, 1.0, 0.05),
            Vec3::ZERO,
            0.05,
            1e4,
            0,
            [0.0; 2],
            glam::Mat4::IDENTITY,
        );
        let mut frame = crate::frame::Frame::default();
        let reach = crate::Reach::default();
        let to = (&device, &queue);
        frame.update(
            to,
            std::slice::from_ref(&layer),
            &camera,
            origin,
            [64; 2],
            reach,
        );
        let up = origin.normalize();
        let along = up.any_orthonormal_vector();
        let mut rays = Vec::new();
        for n in 0..64 {
            let from = at(
                f64::from(n % 8) * 9.3 - 2.0,
                f64::from(n / 8) * 8.7 + 1.0,
                0.004,
            );
            for height in [0.2, 1.0, 8.0] {
                for way in [along, -along, along.cross(up)] {
                    let toward = (way + up * height).normalize();
                    rays.push(((from - origin).as_vec3(), toward.as_vec3()));
                }
            }
        }
        let count = rays.len();
        let met = traced(
            &device,
            &queue,
            &frame.layers[&1],
            RayClass::Occlusion,
            rays,
        );
        let dark = met.iter().filter(|hit| hit.through()[0] < 0.5).count();
        assert_eq!(dark, 0, "of {count} at {middle:?}");
    }
}

/// Snow on hills, at every level round an eye in their middle, is dark where
/// the hills say so: a ray passes over nothing that it would have met, though
/// it looks at coarse patches first.
#[test]
fn hills_shade_each_other_through_all_levels() {
    use glam::{DVec3, Vec3};
    use helio_loose_ground_api::*;
    use std::sync::Arc;

    let Some((device, queue)) = gpu() else { return };
    const CELL: f64 = 0.025;
    let hills = |x: f64, z: f64| {
        1.1 * (x * 0.45).sin() * (z * 0.35).cos() + 0.12 * (x * 3.1 + z * 1.7).sin()
    };
    let deep = (0.2 / UNIT) as i32;
    for cubes in [false, true] {
        // Cubes are whole ones on whole ones.
        let top = |x: f64, z: f64| {
            let top = hills(x, z);
            if cubes {
                (top / CELL).round() * CELL
            } else {
                top
            }
        };
        let keys = (0..4u8).flat_map(|level| {
            let all = (-4..4).flat_map(|a| (-4..4).map(move |b| [a, b]));
            all.map(move |at| PatchKey { level, face: 0, at })
        });
        let patches = keys.map(|key| {
            let wide = CELL * f64::from(1u32 << key.level);
            let side = SAMPLES as i32;
            let samples = (0..side * side).map(|index| {
                let at = [index % side - 1, index / side - 1];
                let [x, z] = [0, 1].map(|n| (f64::from(key.at[n] * 64 + at[n]) + 0.5) * wide);
                Sample {
                    top: (top(x, z) / UNIT) as i32,
                    lies: Sample::lies(deep, 0, 0),
                }
            });
            (key, Arc::new(samples.collect::<Patch>()))
        });
        let layer = Arc::new(Layer {
            id: 1,
            look: Look {
                stuff: Stuff::Snow,
                cubes,
            },
            ground: Ground::Flat { cell: CELL },
            cover: Sample::lies(deep, 0, 0),
            weather: None,
            around: Arc::new(Around::default()),
            space: 0,
        });
        layer.around.show(patches.collect());
        let camera = helio_core::GpuCameraUniforms::new(
            glam::Mat4::IDENTITY,
            helio_core::depth::perspective(0.5, 1.0, 0.05),
            Vec3::new(0.0, 2.0, 0.0),
            0.05,
            1e4,
            0,
            [0.0; 2],
            glam::Mat4::IDENTITY,
        );
        let mut frame = crate::frame::Frame::default();
        let layers = std::slice::from_ref(&layer);
        let (to, reach) = ((&device, &queue), crate::Reach::default());
        frame.update(to, layers, &camera, DVec3::ZERO, [64; 2], reach);

        // Where a place is lit or dark by more than the levels differ by.
        let mut rays = Vec::new();
        let mut dark = Vec::new();
        for n in 0..96 * 96 {
            let [x, z] = [n % 96, n / 96].map(|n| (f64::from(n) - 47.5) * 0.23);
            for height in [0.08, 0.2, 0.5, 1.5] {
                let from = DVec3::new(x, top(x, z) + 0.03, z);
                let way = DVec3::new(0.8, height, 0.6).normalize();
                let over = |n: i32| {
                    let at = from + way * (0.1 * f64::from(n));
                    at.y - hills(at.x, at.z)
                };
                let least = (3..200).map(over).fold(f64::MAX, f64::min);
                if least.abs() > 0.15 || (least > 0.02 && height > 1.0) {
                    rays.push((from.as_vec3(), way.as_vec3()));
                    dark.push(least < 0.0);
                }
            }
        }
        let count = rays.len();
        let shown = &frame.layers[&1];
        let met = traced(&device, &queue, shown, RayClass::Occlusion, rays);
        let is_dark = |hit: &helio_frame_api::rays::stream::SceneHit| hit.through()[0] < 0.5;
        let wrong = met
            .iter()
            .zip(&dark)
            .filter(|(hit, dark)| is_dark(hit) != **dark);
        let wrong = wrong.count();
        let shaded = dark.iter().filter(|dark| **dark).count();
        println!("cubes {cubes}: {wrong} of {count} rays wrong, {shaded} dark");
        assert!(shaded * 10 > count && shaded * 10 < 9 * count);
        assert!(wrong * 200 < count, "cubes {cubes}: {wrong} of {count}");
    }
}

/// What rays meet of a layer.
fn traced(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    shown: &crate::frame::Shown,
    class: RayClass,
    rays: Vec<(glam::Vec3, glam::Vec3)>,
) -> Vec<helio_frame_api::rays::stream::SceneHit> {
    use helio_frame_api::rays::stream::{SceneHit, SceneRay, SceneSurface, StreamHeader, MASK_ALL};
    use wgpu::util::DeviceExt;
    let count = rays.len();
    let cone = SceneRay::cone(0.0, 0.0, MASK_ALL);
    let rays: Vec<_> = rays
        .iter()
        .map(|(from, way)| SceneRay::new(from.to_array(), 1e3, way.to_array(), cone))
        .collect();
    let buffer = |contents: &[u8], usage| {
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents,
            usage,
        })
    };
    let storage = wgpu::BufferUsages::STORAGE;
    let id = buffer(
        bytemuck::bytes_of(&[3u32, 0, 0, 0]),
        wgpu::BufferUsages::UNIFORM,
    );
    let header = buffer(bytemuck::bytes_of(&StreamHeader::of(count as u32)), storage);
    let rays = buffer(bytemuck::cast_slice(&rays), storage);
    let none = vec![SceneHit::default(); count];
    let hits = buffer(
        bytemuck::cast_slice(&none),
        storage | wgpu::BufferUsages::COPY_SRC,
    );
    let surfaces = buffer(&vec![0; count * SceneSurface::BYTES as usize], storage);
    let program = crate::rays::Program::build(device, class);
    let mut bound = vec![
        &shown.uniform,
        &shown.samples,
        &shown.table,
        &shown.tops,
        &id,
        &header,
        &rays,
        &hits,
    ];
    bound.extend((class == RayClass::Nearest).then_some(&surfaces));
    let group = helio_core::gpu_cache::BindGroupSlot::default();
    let group = group.buffers(device, &program.layout, "loose ground rays", &bound);
    let read = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: hits.size(),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&program.pipeline);
        pass.set_bind_group(0, &group, &[]);
        let [x, y, z] = helio_frame_api::rays::stream::groups(count as u32);
        pass.dispatch_workgroups(x, y, z);
    }
    encoder.copy_buffer_to_buffer(&hits, 0, &read, 0, hits.size());
    queue.submit([encoder.finish()]);
    read.slice(..)
        .map_async(wgpu::MapMode::Read, |r| r.unwrap());
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let data = read.slice(..).get_mapped_range().unwrap();
    bytemuck::cast_slice(&data).to_vec()
}

/// The depths of a layer drawn alone.
fn drawn(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    programs: &crate::pass::SurfacePrograms,
    shown: &crate::frame::Shown,
    camera: &wgpu::Buffer,
    size: u32,
) -> Vec<f32> {
    use helio_frame_api::gbuffer;
    let texture = |format, usage| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: usage | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
    };
    let targets =
        gbuffer::TARGET_FORMATS.map(|format| texture(format, wgpu::TextureUsages::empty()));
    let views = targets
        .each_ref()
        .map(|t| t.create_view(&Default::default()));
    let attachments = views.each_ref().map(|view| {
        Some(wgpu::RenderPassColorAttachment {
            view,
            resolve_target: None,
            depth_slice: None,
            ops: wgpu::Operations::default(),
        })
    });
    let depth = texture(
        wgpu::TextureFormat::Depth32Float,
        wgpu::TextureUsages::COPY_SRC,
    );
    let depth_view = depth.create_view(&Default::default());
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: None,
            color_attachments: &attachments,
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        // Still air.
        let wind = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: helio_frame_api::wind::FRAME_BYTES,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let buffers = [camera, &shown.uniform, &shown.draws, &shown.samples, &wind];
        let entries: Vec<_> = (0..)
            .zip(buffers)
            .map(|(binding, buffer)| wgpu::BindGroupEntry {
                binding,
                resource: buffer.as_entire_binding(),
            })
            .collect();
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &programs.layout,
            entries: &entries,
        });
        let kind = usize::from(shown.cubes);
        let (indices, count) = &programs.indices[kind];
        pass.set_pipeline(&programs.pipelines[kind]);
        pass.set_bind_group(0, &group, &[]);
        pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint16);
        pass.draw_indexed(0..*count, 0, 0..shown.count);
    }
    let read = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(size * size * 4),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        depth.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &read,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size * 4),
                rows_per_image: None,
            },
        },
        depth.size(),
    );
    queue.submit([encoder.finish()]);
    read.slice(..)
        .map_async(wgpu::MapMode::Read, |r| r.unwrap());
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let data = read.slice(..).get_mapped_range().unwrap();
    bytemuck::cast_slice(&data).to_vec()
}

/// Full puddles are on some of the level ground and smaller ones on less of it, none on a
/// slope, and each where it was when the frame's origin is somewhere else.
#[test]
fn puddles_stand_in_the_same_hollows_of_level_ground() {
    use glam::DVec3;
    use helio_loose_ground_api::wet::WetGround;

    let Some((device, queue)) = gpu() else { return };
    let source = "//!use helio_prelude
//!use loose_ground_noise
//!use wet_ground
@group(0) @binding(0) var<uniform> wet: WetFrame;
@group(0) @binding(1) var<storage, read> ask: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> found: array<f32>;
@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let at = ask[id.x];
    found[id.x] = wet_pool(wet, wet_spot(wet, at.xyz), 0.01, at.w, 1.0);
}";
    let anchor = DVec3::new(40.0, 6_371_000.0, -90.0);
    let pools = |stands: f32, lean: f32, from: DVec3| -> Vec<f32> {
        let wet = WetGround {
            colour: glam::Vec3::ONE,
            film: 1.0,
            stands,
            ice: 0.0,
            rain: 5.0,
            anchor,
            at: [0.25, -0.375],
            cell: [7, -5_000_000_000],
            ways: [DVec3::X * 4.0, DVec3::Z * 4.0],
            up: DVec3::Y,
        };
        let row = crate::wet::WetFrame::of(&wet, anchor + from);
        let asks: Vec<glam::Vec4> = (0..64 * 64)
            .map(|n| {
                let at = DVec3::new(f64::from(n % 64), 0.0, f64::from(n / 64)) * 1.37 - from;
                at.as_vec3().extend(lean)
            })
            .collect();
        let data = answers(
            (&device, &queue),
            (source, &crate::wet::APPLY_SNIPPETS),
            [bytemuck::bytes_of(&row), bytemuck::cast_slice(&asks)],
            64 * 64,
            4,
        );
        bytemuck::cast_slice(&data).to_vec()
    };
    let share = |pools: &[f32]| pools.iter().sum::<f32>() / pools.len() as f32;
    let full = pools(1.0, 1.0, DVec3::ZERO);
    let half = pools(0.4, 1.0, DVec3::ZERO);
    let (much, less) = (share(&full), share(&half));
    assert!((0.2..0.5).contains(&much), "{much} of the ground");
    assert!(less > 0.02 && less < 0.6 * much, "{less} of {much}");
    assert!(half.iter().zip(&full).all(|(half, full)| half <= full));
    assert_eq!(share(&pools(0.0, 1.0, DVec3::ZERO)), 0.0);
    // A slope of 25 degrees.
    assert_eq!(share(&pools(1.0, 0.906, DVec3::ZERO)), 0.0);
    let moved = pools(1.0, 1.0, DVec3::new(812.3, 2.0, -455.9));
    let off = full
        .iter()
        .zip(&moved)
        .filter(|(a, b)| (**a - **b).abs() > 0.02);
    assert!(off.count() < 4, "they moved");
}

/// A foot is told of the puddle, and of the ice on it, that is drawn there.
#[test]
fn a_foot_finds_the_puddle_that_is_drawn() {
    use glam::DVec3;
    use helio_loose_ground_api::wet::WetGround;

    let Some((device, queue)) = gpu() else { return };
    // The bindings that `ice_at` is written with, and the pass's own code.
    let apply = include_str!("../shaders/wet_ground_apply.wgsl");
    let from = apply.find("const ICE:").expect("where the ice begins");
    let to = apply.find("@fragment").expect("where it ends");
    let source = format!(
        "//!use helio_prelude
//!use loose_ground_noise
//!use wet_ground
@group(0) @binding(0) var<uniform> wet: WetFrame;
@group(0) @binding(1) var<storage, read> ask: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> found: array<vec2<f32>>;
{}
@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {{
    let at = ask[id.x];
    let spot = wet_spot(wet, at.xyz);
    found[id.x] = vec2<f32>(wet_pool(wet, spot, 0.0, at.w, 1.0), ice_at(spot, 0.0).x);
}}",
        &apply[from..to]
    );
    let anchor = DVec3::new(40.0, 6_371_000.0, -90.0);
    let wet = WetGround {
        colour: glam::Vec3::ONE,
        film: 1.0,
        stands: 0.8,
        ice: 0.5,
        rain: 0.0,
        anchor,
        at: [0.25, -0.375],
        cell: [7, -5_000_000_000],
        ways: [DVec3::X * 4.0, DVec3::Z * 4.0],
        up: DVec3::Y,
    };
    let origin = anchor + DVec3::new(-20.0, 0.0, 31.5);
    let row = crate::wet::WetFrame::of(&wet, origin);
    let asks: Vec<glam::Vec4> = (0..64 * 64)
        .map(|n: i32| {
            let at = DVec3::new(f64::from(n % 64), 0.0, f64::from(n / 64)) * 1.37;
            at.as_vec3().extend(if n % 5 == 0 { 0.99 } else { 1.0 })
        })
        .collect();
    let data = answers(
        (&device, &queue),
        (&source, &crate::wet::APPLY_SNIPPETS),
        [bytemuck::bytes_of(&row), bytemuck::cast_slice(&asks)],
        64 * 64,
        8,
    );
    let drawn: &[[f32; 2]] = bytemuck::cast_slice(&data);
    let mut pools = 0;
    for (ask, [pool, ice]) in asks.iter().zip(drawn) {
        let place = origin + ask.truncate().as_dvec3();
        let told = wet.stands(place, ask.w);
        assert!(
            (told.pool - pool).abs() < 0.01,
            "{told:?}, {pool} at {place}"
        );
        if *pool > 0.0 {
            pools += 1;
            assert!((told.ice - ice).abs() < 0.01, "{told:?}, {ice} at {place}");
        }
    }
    assert!(pools > 500, "{pools}");
}

/// Water stains nothing, and a yellow rain stains what it wets yellow.
#[test]
fn only_a_coloured_rain_stains() {
    use glam::DVec3;
    use helio_loose_ground_api::wet::WetGround;

    let wet = WetGround {
        film: 1.0,
        stands: 0.0,
        ice: 0.0,
        rain: 1.0,
        colour: glam::Vec3::ONE,
        anchor: DVec3::ZERO,
        at: [0.0; 2],
        cell: [0; 2],
        ways: [DVec3::X * 4.0, DVec3::Z * 4.0],
        up: DVec3::Y,
    };
    assert_eq!(crate::wet::WetFrame::of(&wet, DVec3::ZERO).stain, [0.0; 3]);
    let acid = WetGround {
        colour: glam::Vec3::new(1.0, 0.75, 0.25),
        ..wet
    };
    let frame = crate::wet::WetFrame::of(&acid, DVec3::ZERO);
    assert_eq!(frame.stain, [0.75, 0.5, 0.0]);
}
