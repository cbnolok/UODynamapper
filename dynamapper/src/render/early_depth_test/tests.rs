use super::*;
use std::path::Path;
use std::time::{Duration, Instant};
use bevy::pbr::MATERIAL_BIND_GROUP_INDEX;
use bevy::render::RenderPlugin;
use bevy::render::settings::{RenderCreation, WgpuSettings};
use bevy::shader::{ShaderCache, ShaderCacheError, ShaderCacheSource};
use wgpu::naga;
use naga::valid::{Capabilities, ValidationFlags, Validator};
use crate::render::terrain::mesh_material::LandMaterialKey;

/// The shaders whose `fragment` entry declares the early depth test.
const EARLY_DEPTH_TEST_SHADERS: [&str; 3] =
    ["shaders/world/art/ground.wesl", "shaders/world/art/main.wesl", "shaders/world/land/main.wesl"];

/// The entry shaders of the assets folder and Bevy's modules, composed as the app composes them. No GPU is needed.
struct EntryShaders {
    /// Every shader that has an entry point, with its path in the assets folder.
    shaders: Vec<(String, Handle<Shader>)>,
    composer: ShaderCache<String, ()>,
}

impl EntryShaders {
    fn load() -> Self {
        const LOAD_LIMIT: Duration = Duration::from_secs(60);
        const LOAD_POLL: Duration = Duration::from_millis(1);

        let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
        // With no graphics backend Bevy makes no render world, but still loads the modules its pipelines are made of.
        let mut app = App::new();
        app.add_plugins(DefaultPlugins.build()
            .disable::<bevy::log::LogPlugin>()
            .disable::<bevy::winit::WinitPlugin>()
            .set(AssetPlugin {
                file_path: assets.to_str().unwrap().to_owned(),
                watch_for_changes_override: Some(false),
                ..default()
            })
            .set(RenderPlugin {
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
    fn modules(&mut self, variant: &[&'static str]) -> Vec<(String, String, naga::Module)> {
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
    // The defs of the passes that draw the art again: the pick, the light scene, the light sprites (`LIGHT_CLIP`).
    const PASSES: [&[&str]; 6] = [&[], &["STATIC_PICK"], &["STATIC_PICK", "STATIC_PICK_MSAA"], &["LIGHT_SCENE"],
        &["LIGHT_SCENE", "LIGHT_SCENE_MSAA"], &["LIGHT_CLIP"]];
    // What wgpu offers on both with no device feature asked for.
    let capabilities = Capabilities::default() | Capabilities::SHADER_FLOAT16_IN_FLOAT32;

    let mut shaders = EntryShaders::load();
    for pass in PASSES {
        for art in [&[][..], &["MOBILE_FRAMES"]] {
            let variant = [pass, art].concat();
            for (path, wgsl, module) in shaders.modules(&variant) {
                if let Err(error) = Validator::new(ValidationFlags::all(), capabilities).validate(&module) {
                    panic!("{path} {variant:?}: {}", error.emit_to_string(&wgsl));
                }
            }
        }
    }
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
