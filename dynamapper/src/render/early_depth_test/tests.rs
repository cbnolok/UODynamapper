use super::*;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use bevy::app::PluginGroupBuilder;
use bevy::pbr::MATERIAL_BIND_GROUP_INDEX;
use bevy::render::RenderPlugin;
use bevy::render::renderer::initialize_renderer;
use bevy::render::settings::{RenderCreation, RenderResources, WgpuSettings};
use bevy::tasks::block_on;
use bevy::shader::{ShaderCache, ShaderCacheError, ShaderCacheSource};
use wgpu::naga;
use naga::valid::{Capabilities, ValidationFlags, Validator};
use crate::render::terrain::mesh_material::LandMaterialKey;

/// The defs of the passes that draw the art again: the pick, the light scene, the light sprites (`LIGHT_CLIP`); and
/// those of the particle effects.
const PASS_DEFS: [&[&str]; 8] = [&[], &["STATIC_PICK"], &["STATIC_PICK", "STATIC_PICK_MSAA"], &["LIGHT_SCENE"],
    &["LIGHT_SCENE", "LIGHT_SCENE_MSAA"], &["LIGHT_CLIP"], &["EFFECT_DEPTH_MSAA"], &["EFFECT_MULTIPLY"]];
/// The art's own variants: the statics, and the mobiles' frames.
const ART_DEFS: [&[&str]; 2] = [&[], &["MOBILE_FRAMES"]];

/// The shaders whose `fragment` entry declares the early depth test.
const EARLY_DEPTH_TEST_SHADERS: [&str; 3] =
    ["shaders/world/art/ground.wesl", "shaders/world/art/main.wesl", "shaders/world/land/main.wesl"];

pub(crate) fn assets_folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("assets")
}

/// Bevy's plugins for an app that opens no window and loads from the folder `assets`.
pub(crate) fn windowless_plugins(assets: &Path, render: RenderPlugin) -> PluginGroupBuilder {
    DefaultPlugins.build()
        .disable::<bevy::log::LogPlugin>()
        .disable::<bevy::winit::WinitPlugin>()
        .set(AssetPlugin {
            file_path: assets.to_str().unwrap().to_owned(),
            watch_for_changes_override: Some(false),
            ..default()
        })
        .set(render)
}

/// The entry shaders of the assets folder and Bevy's modules, composed as the app composes them. No GPU is needed.
pub(crate) struct EntryShaders {
    /// Every shader that has an entry point, with its path in the assets folder.
    shaders: Vec<(String, Handle<Shader>)>,
    composer: ShaderCache<String, ()>,
}

impl EntryShaders {
    pub(crate) fn load() -> Self {
        const LOAD_LIMIT: Duration = Duration::from_secs(60);
        const LOAD_POLL: Duration = Duration::from_millis(1);

        let assets = assets_folder();
        // With no graphics backend Bevy makes no render world, but still loads the modules its pipelines are made of.
        let mut app = App::new();
        app.add_plugins(windowless_plugins(&assets, RenderPlugin {
            render_creation: RenderCreation::Automatic(Box::new(WgpuSettings { backends: None, ..default() })),
            ..default()
        }));
        app.finish();
        app.cleanup();
        let server = app.world().resource::<AssetServer>().clone();
        let shaders: Vec<_> = entry_shader_paths(&assets).into_iter()
            .map(|path| (path.clone(), server.load::<Shader>(path))).collect();
        let start = Instant::now();
        while !shaders.iter().all(|(_, shader)| server.is_loaded_with_dependencies(shader)) {
            assert!(start.elapsed() < LOAD_LIMIT, "the shaders do not load");
            app.update();
            std::thread::sleep(LOAD_POLL);
        }

        let mut composer = ShaderCache::new((), |_, source, _| match source {
            ShaderCacheSource::Wgsl(wgsl) => Ok(wgsl),
            _ => Err(ShaderCacheError::CreateShaderModule("expected WGSL".into())),
        });
        for (id, shader) in app.world().resource::<Assets<Shader>>().iter() {
            composer.set_shader(id, shader.clone());
        }
        Self { shaders, composer }
    }

    /// Each entry shader's path, WGSL and module, composed with the shader defs `variant` beside those every mesh
    /// pipeline has.
    pub(crate) fn modules(&mut self, variant: &[&'static str]) -> Vec<(String, String, naga::Module)> {
        // What the land's mesh holds, the most of any.
        const MESH_DEFS: [&str; 6] = ["VERTEX_OUTPUT_INSTANCE_INDEX", "VERTEX_POSITIONS", "VERTEX_NORMALS",
            "VERTEX_UVS", "VERTEX_UVS_A", "VERTEX_UVS_B"];

        let mut defs = vec![ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), MATERIAL_BIND_GROUP_INDEX as u32)];
        defs.extend(LandMaterialKey::from_effects(&Default::default()).shader_defs());
        defs.extend(MESH_DEFS.iter().chain(variant).map(|&name| ShaderDefVal::Bool(name.into(), true)));
        self.shaders.iter().map(|(path, shader)| {
            let wgsl = self.composer.get(0, shader.id(), &defs)
                .unwrap_or_else(|error| panic!("{path} {variant:?}: {error}"));
            let module = naga::front::wgsl::parse_str(&wgsl)
                .unwrap_or_else(|error| panic!("{path} {variant:?}: {}", error.emit_to_string(&wgsl)));
            (path.clone(), wgsl.as_str().to_owned(), module)
        }).collect()
    }
}

/// The paths, in the `assets` folder, of the shaders that have an entry point.
fn entry_shader_paths(assets: &Path) -> Vec<String> {
    const ENTRY_POINT_ATTRIBUTES: [&str; 3] = ["@vertex", "@fragment", "@compute"];

    let mut folders = vec![assets.join("shaders")];
    let mut paths = Vec::new();
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|extension| extension == "wesl") {
                let source = std::fs::read_to_string(&path).unwrap();
                let has_entry = |attribute: &&str| source.lines().any(|line| line.starts_with(*attribute));
                if ENTRY_POINT_ATTRIBUTES.iter().any(has_entry) {
                    paths.push(path.strip_prefix(assets).unwrap().to_str().unwrap().replace('\\', "/"));
                }
            }
        }
    }
    paths.sort();
    paths
}

/// Whether the module's `fragment` entry declares an early depth test.
fn declares_early_depth_test(module: &naga::Module) -> bool {
    module.entry_points.iter().any(|entry| entry.name == "fragment" && entry.early_depth_test.is_some())
}

/// Metal and DirectX 12 refuse a shader that asks for a capability they lack, and what it draws is then missing. This
/// composes every entry shader as they get it, without `EARLY_DEPTH_TEST`, and validates it as they do: a Linux
/// machine's Vulkan takes more.
#[test]
fn metal_and_directx_12_take_every_entry_shader() {
    // What wgpu offers on both with no device feature asked for.
    let capabilities = Capabilities::default() | Capabilities::SHADER_FLOAT16_IN_FLOAT32;

    let mut shaders = EntryShaders::load();
    for pass in PASS_DEFS {
        for art in ART_DEFS {
            let variant = [pass, art].concat();
            for (path, wgsl, module) in shaders.modules(&variant) {
                if let Err(error) = Validator::new(ValidationFlags::all(), capabilities).validate(&module) {
                    panic!("{path} {variant:?}: {}", error.emit_to_string(&wgsl));
                }
            }
        }
    }
}

/// Naga's validation does not say what the platform's own compiler makes of its translation: Apple's on a Mac, DXC on
/// Windows (Microsoft's dxcompiler.dll, which every Windows package carries; CI runs this with the pinned release that
/// `just fetch-dxc` downloads, named by `WGPU_DX12_COMPILER=dxc`). This makes a pipeline of every entry point of every
/// entry shader on the device Bevy would choose, with the defs that device gets. CI runs it on Linux, Windows and
/// macOS (see its test job); its machines have no GPU, so Linux draws with lavapipe and Windows with WARP.
#[test]
#[ignore = "needs a device: a GPU, lavapipe or WARP; CI runs it on Linux, Windows and macOS"]
fn the_platforms_compiler_takes_every_entry_shader() {
    let settings = WgpuSettings::default();
    let backends = settings.backends.expect("Bevy's settings name the backends");
    let RenderResources(render_device, _, adapter_info, ..) = block_on(initialize_renderer(backends, None, &settings));
    let device = render_device.wgpu_device();
    let device_defs: &[&str] = if render_device.features().contains(WgpuFeatures::SHADER_EARLY_DEPTH_TEST) {
        &[EARLY_DEPTH_TEST_SHADER_DEF]
    } else {
        &[]
    };

    let mut shaders = EntryShaders::load();
    let mut refused = Vec::new();
    let mut pipelines = 0;
    for pass in PASS_DEFS {
        for art in ART_DEFS {
            let variant = [pass, art, device_defs].concat();
            for (path, wgsl, module) in shaders.modules(&variant) {
                // The platform's compiler refusing a translation is an internal error, not a validation one.
                let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
                let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
                pipelines += create_entry_pipelines(device, &path, &wgsl, &module);
                let validation = block_on(validation.pop());
                for error in validation.into_iter().chain(block_on(internal.pop())) {
                    refused.push(format!("{path} {variant:?}: {error}"));
                }
            }
        }
    }
    assert!(refused.is_empty(), "{} ({:?}) refused:\n{}", adapter_info.name, adapter_info.backend, refused.join("\n"));
    assert!(pipelines > 0);
    println!("{} ({:?}): {pipelines} pipelines", adapter_info.name, adapter_info.backend);
}

/// What the DirectX 12 backend hands DXC, for the `directx12-shader-check` skill: each entry point of every entry
/// shader in HLSL, written to the folder `DXC_HLSL_DIR` names as `<shader>__<defs>__<entry>.hlsl` with a `.args` file
/// beside it ("<HLSL entry> <DXC profile>", as in `fragment ps_6_0`). Bevy makes its modules without runtime checks;
/// `DXC_RUNTIME_CHECKS=checked` writes them with the checks wgpu adds to a module made the checked way, as the test
/// above makes them.
///
/// naga's HLSL writer comes with wgpu's DirectX 12 backend, which wgpu builds on these systems only (not on a Mac).
#[cfg(any(windows, target_os = "linux", target_os = "android", target_os = "freebsd"))]
#[test]
#[ignore = "writes HLSL to DXC_HLSL_DIR for the directx12-shader-check skill"]
fn write_the_hlsl_dxc_compiles() {
    use std::collections::HashSet;
    use naga::back::{hlsl, pipeline_constants::process_overrides};
    /// The shader model the HLSL is written for and DXC compiles at. wgpu asks naga for the lower of the device's
    /// highest model and DXC's (6.9 for the pinned release), and hides a device below 6.0 when DXC compiles: 6.0 is the
    /// lowest model a device that draws through DirectX 12 has, the one whose HLSL may use the least.
    const DXC_SHADER_MODEL: hlsl::ShaderModel = hlsl::ShaderModel::V6_0;
    /// A register space past the bind groups', for the constants wgpu adds (the first vertex and instance).
    const SPECIAL_CONSTANTS_SPACE: u8 = 9;

    let dir = std::path::PathBuf::from(std::env::var_os("DXC_HLSL_DIR").expect("DXC_HLSL_DIR names the output folder"));
    let checked = std::env::var("DXC_RUNTIME_CHECKS").is_ok_and(|mode| mode == "checked");
    std::fs::create_dir_all(&dir).unwrap();
    let mut options = hlsl::Options::default();
    options.shader_model = DXC_SHADER_MODEL;
    // Each bind group's bindings in a register space of their own, as wgpu's layouts place them.
    options.fake_missing_bindings = true;
    options.special_constants_binding = Some(hlsl::BindTarget { space: SPECIAL_CONSTANTS_SPACE, ..Default::default() });
    options.zero_initialize_workgroup_memory = true;
    options.restrict_indexing = checked;
    options.force_loop_bounding = checked;

    let capabilities = Capabilities::default() | Capabilities::SHADER_FLOAT16_IN_FLOAT32;
    let mut shaders = EntryShaders::load();
    let mut seen = HashSet::new();
    let mut written = 0;
    for pass in PASS_DEFS {
        for art in ART_DEFS {
            let variant = [pass, art].concat();
            for (path, wgsl, module) in shaders.modules(&variant) {
                // Most defs leave a shader as it is.
                if !seen.insert(wgsl.clone()) {
                    continue;
                }
                let info = Validator::new(ValidationFlags::all(), capabilities).validate(&module)
                    .unwrap_or_else(|error| panic!("{path} {variant:?}: {}", error.emit_to_string(&wgsl)));
                for entry in &module.entry_points {
                    // The profile wgpu gives DXC: the stage's prefix and the shader model.
                    let profile =
                        format!("{}_{}", hlsl::shader_stage_to_hlsl_str(entry.stage), DXC_SHADER_MODEL.to_str());
                    let (module, info) =
                        process_overrides(&module, &info, Some((entry.stage, entry.name.as_str())), &Default::default())
                            .unwrap_or_else(|error| panic!("{path} {}: {error}", entry.name));
                    let pipeline = hlsl::PipelineOptions { entry_point: Some((entry.stage, entry.name.clone())) };
                    let mut source = String::new();
                    let mut reflection = hlsl::Writer::new(&mut source, &options, &pipeline).write(&module, &info, None)
                        .unwrap_or_else(|error| panic!("{path} {variant:?} {}: {error}", entry.name));
                    let hlsl_entry = reflection.entry_point_names.pop().expect("the entry point's name")
                        .unwrap_or_else(|error| panic!("{path} {}: {error}", entry.name));
                    let name = format!("{}__{}__{}", path.replace('/', "_"), variant.join("+"), entry.name);
                    std::fs::write(dir.join(format!("{name}.hlsl")), &source).unwrap();
                    std::fs::write(dir.join(format!("{name}.args")), format!("{hlsl_entry} {profile}")).unwrap();
                    written += 1;
                }
            }
        }
    }
    assert!(written > 0);
    println!("{written} entry points written to {}", dir.display());
}

/// A pipeline of each fragment and compute entry point of `module`; the number made. A fragment entry is drawn after
/// the module's own vertex entry or, where it has none, after a vertex stage that hands it what it reads.
fn create_entry_pipelines(device: &wgpu::Device, path: &str, wgsl: &str, module: &naga::Module) -> usize {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(path),
        source: wgpu::ShaderSource::Wgsl(wgsl.into()),
    });
    let own_vertex = module.entry_points.iter().find(|entry| entry.stage == naga::ShaderStage::Vertex);
    let mut made = 0;
    for entry in &module.entry_points {
        match entry.stage {
            naga::ShaderStage::Compute => {
                let _pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some(path),
                    layout: None,
                    module: &shader,
                    entry_point: Some(&entry.name),
                    compilation_options: Default::default(),
                    cache: None,
                });
            }
            naga::ShaderStage::Fragment => {
                let stub;
                let (vertex_module, vertex_entry, attributes) = match own_vertex {
                    Some(vertex) => (&shader, vertex.name.as_str(), vertex_attributes(module, vertex)),
                    None => {
                        stub = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                            label: Some(path),
                            source: wgpu::ShaderSource::Wgsl(stub_vertex_shader(module, entry).into()),
                        });
                        (&stub, STUB_VERTEX_ENTRY, Vec::new())
                    }
                };
                let stride = attributes.iter().map(|attribute| attribute.offset + attribute.format.size()).max();
                let buffer = stride.map(|array_stride| wgpu::VertexBufferLayout {
                    array_stride,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &attributes,
                });
                let targets: Vec<_> = color_targets(module, entry);
                let _pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some(path),
                    layout: None,
                    vertex: wgpu::VertexState {
                        module: vertex_module,
                        entry_point: Some(vertex_entry),
                        compilation_options: Default::default(),
                        buffers: &[buffer],
                    },
                    primitive: Default::default(),
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: wgpu::TextureFormat::Depth32Float,
                        depth_write_enabled: Some(true),
                        depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                        stencil: Default::default(),
                        bias: Default::default(),
                    }),
                    multisample: Default::default(),
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some(&entry.name),
                        compilation_options: Default::default(),
                        targets: &targets,
                    }),
                    multiview_mask: None,
                    cache: None,
                });
            }
            _ => continue,
        }
        made += 1;
    }
    made
}

/// The entry point of `stub_vertex_shader`.
const STUB_VERTEX_ENTRY: &str = "stub_vertex";

/// What an entry point takes or returns at each `@location`, in the order of the locations: (location, interpolation,
/// sampling, type).
type Locations<'a> = Vec<(u32, Option<naga::Interpolation>, Option<naga::Sampling>, &'a naga::TypeInner)>;

fn locations<'a>(module: &'a naga::Module, values: impl Iterator<Item = (&'a Option<naga::Binding>, naga::Handle<naga::Type>)>)
-> Locations<'a> {
    let mut found = Vec::new();
    let mut add = |binding: &Option<naga::Binding>, ty: naga::Handle<naga::Type>| {
        if let Some(naga::Binding::Location { location, interpolation, sampling, .. }) = binding {
            found.push((*location, *interpolation, *sampling, &module.types[ty].inner));
        }
    };
    for (binding, ty) in values {
        add(binding, ty);
        if let naga::TypeInner::Struct { members, .. } = &module.types[ty].inner {
            members.iter().for_each(|member| add(&member.binding, member.ty));
        }
    }
    found.sort_by_key(|(location, ..)| *location);
    found
}

fn entry_inputs<'a>(module: &'a naga::Module, entry: &'a naga::EntryPoint) -> Locations<'a> {
    locations(module, entry.function.arguments.iter().map(|argument| (&argument.binding, argument.ty)))
}

/// A scalar or vector's kind, width in bytes and component count.
fn components(inner: &naga::TypeInner) -> (naga::ScalarKind, u8, u32) {
    match inner {
        naga::TypeInner::Scalar(scalar) => (scalar.kind, scalar.width, 1),
        naga::TypeInner::Vector { size, scalar } => (scalar.kind, scalar.width, *size as u32),
        other => panic!("not a scalar or a vector: {other:?}"),
    }
}

/// The vertex buffer the module's vertex entry reads, its attributes packed one after another.
pub(crate) fn vertex_attributes(module: &naga::Module, vertex: &naga::EntryPoint) -> Vec<wgpu::VertexAttribute> {
    use naga::ScalarKind::{Float, Sint, Uint};
    use wgpu::VertexFormat as Format;
    let mut offset = 0;
    entry_inputs(module, vertex).into_iter().map(|(shader_location, _, _, inner)| {
        let format = match components(inner) {
            (Float, 4, 1) => Format::Float32,
            (Float, 4, 2) => Format::Float32x2,
            (Float, 4, 3) => Format::Float32x3,
            (Float, 4, 4) => Format::Float32x4,
            (Uint, 4, 1) => Format::Uint32,
            (Uint, 4, 2) => Format::Uint32x2,
            (Uint, 4, 3) => Format::Uint32x3,
            (Uint, 4, 4) => Format::Uint32x4,
            (Sint, 4, 1) => Format::Sint32,
            (Sint, 4, 2) => Format::Sint32x2,
            (Sint, 4, 3) => Format::Sint32x3,
            (Sint, 4, 4) => Format::Sint32x4,
            other => panic!("vertex input {shader_location}: no format for {other:?}"),
        };
        let attribute = wgpu::VertexAttribute { format, offset, shader_location };
        offset += format.size();
        attribute
    }).collect()
}

/// A colour target for each output of the fragment entry, of the output's kind.
fn color_targets(module: &naga::Module, fragment: &naga::EntryPoint) -> Vec<Option<wgpu::ColorTargetState>> {
    use naga::ScalarKind::{Float, Sint, Uint};
    use wgpu::TextureFormat as Format;
    let Some(result) = &fragment.function.result else { return Vec::new() };
    let outputs = locations(module, std::iter::once((&result.binding, result.ty)));
    let mut targets = vec![None; outputs.last().map_or(0, |(location, ..)| *location as usize + 1)];
    for (location, _, _, inner) in outputs {
        // A target may have fewer channels than the output writes, not more.
        let format = match components(inner) {
            (Float, _, 4) => Format::Rgba16Float,
            (Float, _, 2 | 3) => Format::Rg32Float,
            (Float, _, _) => Format::R32Float,
            (Uint, _, 4) => Format::Rgba32Uint,
            (Uint, _, 2 | 3) => Format::Rg32Uint,
            (Uint, _, _) => Format::R32Uint,
            (Sint, _, 4) => Format::Rgba32Sint,
            (Sint, _, 2 | 3) => Format::Rg32Sint,
            (Sint, _, _) => Format::R32Sint,
            other => panic!("fragment output {location}: no format for {other:?}"),
        };
        targets[location as usize] = Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL });
    }
    targets
}

/// A vertex stage for a fragment entry whose module has none, such as a fullscreen pass's: it hands the entry a value
/// of every input it reads, with that input's interpolation.
fn stub_vertex_shader(module: &naga::Module, fragment: &naga::EntryPoint) -> String {
    use naga::ScalarKind::{Float, Sint, Uint};
    let mut members = vec!["@builtin(position) position: vec4<f32>,".to_owned()];
    for (location, interpolation, sampling, inner) in entry_inputs(module, fragment) {
        let (kind, width, count) = components(inner);
        let scalar = match (kind, width) {
            (Float, 4) => "f32",
            (Float, 2) => "f16",
            (Uint, 4) => "u32",
            (Sint, 4) => "i32",
            other => panic!("fragment input {location}: no WGSL type for {other:?}"),
        };
        let ty = if count == 1 { scalar.to_owned() } else { format!("vec{count}<{scalar}>") };
        let interpolate = match (interpolation, sampling) {
            (Some(interpolation), Some(sampling)) => format!("@interpolate({interpolation:?}, {sampling:?}) ").to_lowercase(),
            (Some(interpolation), None) => format!("@interpolate({interpolation:?}) ").to_lowercase(),
            _ => String::new(),
        };
        members.push(format!("@location({location}) {interpolate}v{location}: {ty},"));
    }
    let enable_f16 = if members.iter().any(|member| member.contains("f16")) { "enable f16;\n" } else { "" };
    format!("{enable_f16}struct StubVarying {{\n    {}\n}}\n@vertex\nfn {STUB_VERTEX_ENTRY}() -> StubVarying {{\n    var out: StubVarying;\n    out.position = vec4<f32>(0.0, 0.0, 0.0, 1.0);\n    return out;\n}}\n",
        members.join("\n    "))
}

/// The land, the item art and the ground art declare the early depth test under the def alone; a mobile's frame never
/// does, as its vertex stage leaves no bound of its depth in the clip z.
#[test]
fn the_def_declares_the_early_depth_test() {
    let mut shaders = EntryShaders::load();
    let mut declaring = |variant: &[&'static str]| -> Vec<String> {
        shaders.modules(variant).into_iter().filter(|(_, _, module)| declares_early_depth_test(module))
            .map(|(path, ..)| path).collect()
    };
    assert_eq!(declaring(&[EARLY_DEPTH_TEST_SHADER_DEF]), EARLY_DEPTH_TEST_SHADERS);
    assert!(declaring(&[]).is_empty());
    let mobiles = declaring(&[EARLY_DEPTH_TEST_SHADER_DEF, "MOBILE_FRAMES"]);
    assert!(!mobiles.contains(&"shaders/world/art/main.wesl".to_owned()), "{mobiles:?}");
}
