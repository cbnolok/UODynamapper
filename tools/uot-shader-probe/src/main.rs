//! Compiles a render shader of a Bevy app without the app, so that the driver can report on it
//! (`RADV_DEBUG=shaderstats`, `ACO_DEBUG=liveinfo`) seconds after an edit. `compose` makes the WGSL Bevy's
//! `ShaderCache` would, `compile` creates its render pipeline. skills/renderer-profiling/scripts/shader_registers.py
//! runs both and reads the driver's output.
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use clap::{Parser, Subcommand};
use color_eyre::eyre::{self, WrapErr, bail, eyre};
use wesl::error::ResolveError;
use wesl::syntax::{ModulePath, PathOrigin};
use wgpu::naga;

/// The module Bevy generates from the shader defs that carry a number.
const CONSTANTS_MODULE: &str = "constants";
const BEVY_PACKAGE_PREFIX: &str = "bevy_";
const SHADER_EXTENSION: &str = "wesl";
/// The shader defs Bevy 0.20 gives the land's mesh (positions, normals and two uvs) in an orthographic view: the
/// pipeline cache's, `bevy_pbr`'s own and `MeshPipeline::specialize`'s, without those for shadow filters and binding
/// arrays, which no shader of ours reads. The art's batch mesh has none of the `VERTEX_` ones: with them its shader only
/// declares vertex inputs nothing reads. `EARLY_DEPTH_TEST` is the app's own, for the land, the art and the art on the
/// ground on a device that takes it (`dynamapper/src/render/early_depth_test.rs`), as Vulkan ones do.
const MESH_PIPELINE_DEFS: &[&str] = &[
    "AVAILABLE_STORAGE_BUFFER_BINDINGS=8",
    "AVAILABLE_STORAGE_BUFFER_BINDINGS__GE_3",
    "AVAILABLE_STORAGE_BUFFER_BINDINGS__GE_6",
    "MAX_DIRECTIONAL_LIGHTS=10",
    "MAX_CASCADES_PER_LIGHT=4",
    "MAX_RECT_LIGHTS=4",
    "MESH_PIPELINE",
    "VERTEX_OUTPUT_INSTANCE_INDEX",
    "VERTEX_POSITIONS",
    "VERTEX_NORMALS",
    "VERTEX_UVS",
    "VERTEX_UVS_A",
    "VERTEX_UVS_B",
    "VIEW_PROJECTION_ORTHOGRAPHIC",
    "TONEMAP_IN_SHADER",
    "TONEMAPPING_LUT_TEXTURE_BINDING_INDEX=18",
    "TONEMAPPING_LUT_SAMPLER_BINDING_INDEX=19",
    "TONEMAP_METHOD_TONY_MC_MAPFACE",
    "DEBAND_DITHER",
    "SCREEN_SPACE_SPECULAR_TRANSMISSION_BLUR_TAPS=8",
    "IRRADIANCE_VOLUMES_ARE_USABLE",
    "MATERIAL_BIND_GROUP=3",
    "EARLY_DEPTH_TEST",
];

#[derive(Parser)]
#[command(about = "Composes and compiles a Bevy app's render shader without the app")]
struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Write the WGSL of a WESL module with a pipeline's shader defs.
    Compose {
        /// The app's assets folder.
        #[arg(long)]
        assets: PathBuf,
        /// The module's path under the assets folder, e.g. shaders/world/land/main.wesl.
        #[arg(long)]
        module: PathBuf,
        /// A shader def on top of the mesh pipeline's: NAME, NAME=true, NAME=false or NAME=NUMBER.
        #[arg(long = "def", value_name = "DEF")]
        defs: Vec<String>,
        #[arg(long)]
        output: PathBuf,
    },
    /// Create the render pipeline of a WGSL module's `vertex` and `fragment` entry points.
    Compile { input: PathBuf },
}

/// Bevy's shader defs as it hands them to the WESL compiler: each a feature, one with a number also a constant.
#[derive(Default)]
struct ShaderDefs {
    features: BTreeMap<String, bool>,
    constants: BTreeMap<String, i64>,
}

impl ShaderDefs {
    fn set(&mut self, def: &str) -> eyre::Result<()> {
        let (name, value) = def.split_once('=').unwrap_or((def, "true"));
        self.constants.remove(name);
        let feature = match value.parse::<bool>() {
            Ok(feature) => feature,
            Err(_) => {
                let number = value.parse().wrap_err_with(|| format!("shader def `{def}`: neither a bool nor a number"))?;
                self.constants.insert(name.to_owned(), number);
                true
            }
        };
        self.features.insert(name.to_owned(), feature);
        Ok(())
    }

    fn constants_module(&self) -> String {
        self.constants.iter().map(|(name, value)| format!("const {name} = {value};\n")).collect()
    }
}

struct AssetResolver {
    assets: PathBuf,
    /// The source folder of each Bevy crate, whose shaders the app's import.
    bevy_packages: HashMap<String, PathBuf>,
    constants: String,
    /// Every source resolved so far, for `compose` to look for its shader defs in.
    read: RefCell<String>,
}

impl AssetResolver {
    fn file(&self, path: &ModulePath) -> Option<PathBuf> {
        let root = match &path.origin {
            PathOrigin::Absolute => &self.assets,
            // A dependency's own import of a package comes as `importer/package`.
            PathOrigin::Package(package) => self.bevy_packages.get(package.rsplit('/').next()?)?,
            PathOrigin::Relative(_) => return None,
        };
        Some(root.join(path.components.join("/")).with_extension(SHADER_EXTENSION))
    }
}

impl wesl::Resolver for AssetResolver {
    fn resolve_source<'a>(&'a self, path: &ModulePath) -> Result<Cow<'a, str>, ResolveError> {
        if matches!(&path.origin, PathOrigin::Package(package) if package == CONSTANTS_MODULE) && path.components.is_empty()
        {
            return Ok(Cow::Borrowed(&self.constants));
        }
        let missing = |why: String| ResolveError::ModuleNotFound(path.clone(), why);
        let file = self.file(path).ok_or_else(|| missing("not a module of the assets or of Bevy".to_owned()))?;
        let source =
            std::fs::read_to_string(&file).map_err(|error| missing(format!("{}: {error}", file.display())))?;
        self.read.borrow_mut().push_str(&source);
        Ok(Cow::Owned(source))
    }
}

/// Where Cargo keeps the sources of the Bevy crates this workspace builds with.
fn bevy_packages() -> eyre::Result<HashMap<String, PathBuf>> {
    let output = std::process::Command::new("cargo")
        .args(["metadata", "--offline", "--format-version", "1", "--manifest-path"])
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"))
        .output()
        .wrap_err("cannot run cargo metadata")?;
    if !output.status.success() {
        bail!("cargo metadata: {}", String::from_utf8_lossy(&output.stderr));
    }
    let metadata: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    let packages = metadata["packages"].as_array().ok_or_else(|| eyre!("cargo metadata lists no packages"))?;
    Ok(packages
        .iter()
        .filter_map(|package| Some((package["name"].as_str()?, Path::new(package["manifest_path"].as_str()?))))
        .filter(|(name, _)| name.starts_with(BEVY_PACKAGE_PREFIX))
        .filter_map(|(name, manifest)| Some((name.to_owned(), manifest.parent()?.join("src"))))
        .collect())
}

fn compose(assets: PathBuf, module: &Path, defs: &[String]) -> eyre::Result<String> {
    let mut shader_defs = ShaderDefs::default();
    for def in MESH_PIPELINE_DEFS.iter().copied().chain(defs.iter().map(String::as_str)) {
        shader_defs.set(def)?;
    }
    let mut options = wesl::CompileOptions { imports: true, condcomp: true, visibility: false, ..Default::default() };
    for (name, value) in &shader_defs.features {
        options.features.flags.insert(name.clone(), (*value).into());
    }
    let main = ModulePath {
        origin: PathOrigin::Absolute,
        components: module.with_extension("").iter().map(|part| part.to_string_lossy().into_owned()).collect(),
    };
    let resolver = AssetResolver {
        assets,
        bevy_packages: bevy_packages()?,
        constants: shader_defs.constants_module(),
        read: RefCell::default(),
    };
    let wgsl = match wesl::compile(&main, &options, &resolver) {
        Ok(compiled) => compiled.to_string(),
        Err(error) => bail!("{}", error.diagnostic().render_plain()),
    };
    // A mistyped name would change nothing, and the plain shader would pass for the variant.
    let read = resolver.read.borrow();
    let words: HashSet<&str> = read.split(|c: char| !(c.is_alphanumeric() || c == '_')).collect();
    for def in defs {
        let name = def.split('=').next().unwrap_or(def);
        if !words.contains(name) {
            bail!("no source of {} names the shader def `{name}`", module.display());
        }
    }
    Ok(wgsl)
}

/// What an entry point takes or returns at each `@location`.
fn locations<'a>(module: &'a naga::Module, values: impl Iterator<Item = (&'a Option<naga::Binding>, naga::Handle<naga::Type>)>)
-> Vec<(u32, &'a naga::TypeInner)> {
    let mut found = Vec::new();
    let mut add = |binding: &Option<naga::Binding>, ty: naga::Handle<naga::Type>| {
        if let Some(naga::Binding::Location { location, .. }) = binding {
            found.push((*location, &module.types[ty].inner));
        }
    };
    for (binding, ty) in values {
        add(binding, ty);
        if let naga::TypeInner::Struct { members, .. } = &module.types[ty].inner {
            members.iter().for_each(|member| add(&member.binding, member.ty));
        }
    }
    found.sort_by_key(|(location, _)| *location);
    found
}

fn entry_point(module: &naga::Module, stage: naga::ShaderStage, name: &str) -> eyre::Result<usize> {
    module.entry_points.iter().position(|entry| entry.stage == stage && entry.name == name)
        .ok_or_else(|| eyre!("the shader has no {stage:?} entry point `{name}`"))
}

fn vertex_attributes(module: &naga::Module) -> eyre::Result<Vec<wgpu::VertexAttribute>> {
    use naga::ScalarKind::{Float, Sint, Uint};
    use wgpu::VertexFormat as Format;
    let entry = &module.entry_points[entry_point(module, naga::ShaderStage::Vertex, "vertex")?];
    let mut offset = 0;
    locations(module, entry.function.arguments.iter().map(|argument| (&argument.binding, argument.ty)))
        .into_iter()
        .map(|(shader_location, inner)| {
            let (size, kind) = match inner {
                naga::TypeInner::Scalar(scalar) => (1, scalar.kind),
                naga::TypeInner::Vector { size, scalar } => (*size as u32, scalar.kind),
                other => bail!("vertex input {shader_location}: unexpected type {other:?}"),
            };
            let format = match (kind, size) {
                (Float, 1) => Format::Float32,
                (Float, 2) => Format::Float32x2,
                (Float, 3) => Format::Float32x3,
                (Float, 4) => Format::Float32x4,
                (Uint, 1) => Format::Uint32,
                (Uint, 2) => Format::Uint32x2,
                (Uint, 3) => Format::Uint32x3,
                (Uint, 4) => Format::Uint32x4,
                (Sint, 1) => Format::Sint32,
                (Sint, 2) => Format::Sint32x2,
                (Sint, 3) => Format::Sint32x3,
                (Sint, 4) => Format::Sint32x4,
                other => bail!("vertex input {shader_location}: unexpected scalar {other:?}"),
            };
            let attribute = wgpu::VertexAttribute { format, offset, shader_location };
            offset += format.size();
            Ok(attribute)
        })
        .collect()
}

fn color_targets(module: &naga::Module) -> eyre::Result<Vec<Option<wgpu::ColorTargetState>>> {
    let entry = &module.entry_points[entry_point(module, naga::ShaderStage::Fragment, "fragment")?];
    Ok(locations(module, entry.function.result.iter().map(|result| (&result.binding, result.ty)))
        .into_iter()
        .map(|(_, inner)| {
            let format = match inner.scalar_kind() {
                Some(naga::ScalarKind::Uint) => wgpu::TextureFormat::Rgba8Uint,
                _ => wgpu::TextureFormat::Rgba8UnormSrgb,
            };
            Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })
        })
        .collect())
}

/// Creates the pipeline with the opaque, depth-writing state the land draws with. The driver compiles it whatever its
/// own cache holds only under `RADV_DEBUG=nocache` and `MESA_SHADER_CACHE_DISABLE=1`.
fn compile(wgsl: &str) -> eyre::Result<()> {
    let module = naga::front::wgsl::parse_str(wgsl).map_err(|error| eyre!("{}", error.emit_to_string(wgsl)))?;
    let attributes = vertex_attributes(&module)?;
    let targets = color_targets(&module)?;

    let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
    descriptor.backends = wgpu::Backends::VULKAN;
    let instance = wgpu::Instance::new(descriptor);
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))?;
    eprintln!("adapter: {}", adapter.get_info().name);
    let (device, _queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_features: wgpu::Features::SHADER_EARLY_DEPTH_TEST,
        required_limits: adapter.limits(),
        ..Default::default()
    }))?;
    let errors = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let source = wgpu::ShaderModuleDescriptor { label: None, source: wgpu::ShaderSource::Wgsl(wgsl.into()) };
    // SAFETY: the pipeline is never run. The app too compiles its shaders without the runtime checks, which take
    // registers of their own.
    let shader = unsafe { device.create_shader_module_trusted(source, wgpu::ShaderRuntimeChecks::unchecked()) };
    let _pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: None,
        layout: None,
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vertex"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: attributes.iter().map(|attribute| attribute.format.size()).sum(),
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &attributes,
            })],
        },
        primitive: wgpu::PrimitiveState { cull_mode: Some(wgpu::Face::Back), ..Default::default() },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Greater),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fragment"),
            compilation_options: Default::default(),
            targets: &targets,
        }),
        multiview_mask: None,
        cache: None,
    });
    match pollster::block_on(errors.pop()) {
        Some(error) => bail!("{error}"),
        None => Ok(()),
    }
}

fn main() -> eyre::Result<()> {
    color_eyre::install()?;
    match Args::parse().command {
        Command::Compose { assets, module, defs, output } => {
            let wgsl = compose(assets, &module, &defs)?;
            std::fs::write(&output, wgsl).wrap_err_with(|| output.display().to_string())
        }
        Command::Compile { input } => {
            compile(&std::fs::read_to_string(&input).wrap_err_with(|| input.display().to_string())?)
        }
    }
}
