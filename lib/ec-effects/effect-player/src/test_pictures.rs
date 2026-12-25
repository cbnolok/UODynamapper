//! Pictures of the package's effects by the simulator's rasterizer, for the tests that compare another way to draw them
//! with it.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::Cursor;
use std::sync::Arc;

use particle_sim::nif::default_camera;
use particle_sim::nif::desc::{
    CompareFunction, CullMode, LightingMode, NifVertexColor, TextureAddressing, TextureApplyMode, TextureFilter,
    TextureSlot, VertexColorSource,
};
use particle_sim::raster::{Canvas, OrthoView, RasterTexture, SceneDrawOptions};
use particle_sim::render::{
    AlphaTest, BlendFactor, BlendState, CLIENT_EFFECT_LIGHTING, DEFAULT_MATERIAL_COLORS, MeshDraw, MeshGeometry,
    PARTICLE_DEPTH_STATE, SortKey, TextureStage, UvTransform,
};
use particle_sim::{EffectPlacement, Mat3, RenderFrame, Vec3};
use udd_assets::EffectsEcPackage;
use udd_assets::effects_ec::{EffectNode, RGBA8_BYTES_PER_PIXEL, mip_extent};

use crate::clock::steps;
use crate::flatten::{
    EFFECT_UNIT_WORLD_Y, EffectBlend, EffectBox, EffectOutput, EffectRun, EffectState, EffectVertex, FlatFrame,
    FlatSpan, FlattenOptions, MAX_EFFECT_STAGES, StageRole,
};
use crate::resolve::{ResolveContext, VariantKey, resolve};
use crate::textures::{LayerData, LayerFormat, TEXTURE_CLASSES, TextureLayers, TextureWord};
use crate::variant::PreparedVariant;

/// The side of a picture.
pub const PICTURE_SIDE_PX: usize = 128;
pub const PICTURE_BACKGROUND: [f32; 4] = [0.35, 0.40, 0.20, 1.0];
/// The pixels of an effect unit in the client at its usual zoom.
const CLIENT_PIXELS_PER_UNIT: f32 = 31.1;
const CAMERA_DISTANCE: f32 = 1_000.0;
/// How much larger than an effect its picture is.
const PICTURE_MARGIN: f32 = 1.5;
/// The ages at which an effect is drawn.
const PICTURE_AGES_MS: [u32; 4] = [250, 1_000, 3_000, 7_300];
/// The one variant whose blend a flat frame only comes near to ([`EffectOutput::of_client`]).
const APPROXIMATED: &str = "lich_howl.nif";

/// The root list of every entry, and every hue that a case of the package names.
pub fn lists_and_hues(package: &EffectsEcPackage) -> (Vec<&[u32]>, BTreeSet<u32>) {
    let lists = (package.collection().iter().map(|entry| (entry.list_first, entry.list_count)))
        .chain(package.tileart().iter().map(|entry| (entry.list_first, entry.list_count)))
        .chain(package.sequence_frames().iter().map(|entry| (entry.list_first, entry.list_count)))
        .map(|(first, count)| package.list(first, count))
        .collect();
    let hues = (0..package.nodes().len() as u32)
        .filter_map(|node| match package.node(node) {
            EffectNode::PropertyFlag { property_mode: true, cases, .. } => Some(cases),
            _ => None,
        })
        .flatten()
        .map(|case| case.key)
        .chain([ResolveContext::default().hue])
        .collect();
    (lists, hues)
}

/// Every simulation that an entry asks for, by the name of its system.
pub fn variants(package: &EffectsEcPackage) -> Vec<(String, VariantKey)> {
    let (lists, hues) = lists_and_hues(package);
    let contexts = hues.iter().map(|&hue| ResolveContext { hue, ..Default::default() });
    let keys: HashSet<VariantKey> = contexts
        .flat_map(|context| lists.iter().flat_map(move |roots| resolve(package, roots, &context)))
        .map(|part| part.variant)
        .collect();
    let mut variants: Vec<(String, VariantKey)> = keys.into_iter().map(|key| (label(package, key), key)).collect();
    variants.sort_by(|(a, _), (b, _)| a.cmp(b));
    variants
}

fn label(package: &EffectsEcPackage, key: VariantKey) -> String {
    let looping = if key.looping { " looping" } else { "" };
    let hued = if key.hued { " hued" } else { "" };
    format!("{} x{} {}s{looping}{hued}", package.system_name(key.system), key.scale(), key.duration())
}

/// Hands every variant whose blends a flat frame has to `draw`, at a few ages: its name and age, the frame of its
/// simulation, and the same frame flattened. Times at which nothing shows are left out.
pub fn for_each_picture(
    package: &EffectsEcPackage,
    textures: &TextureLayers,
    mut draw: impl FnMut(String, &RenderFrame, &FlatFrame, &FlatSpan),
) {
    let placement = EffectPlacement::seen_by(Vec3::ZERO, &default_camera());
    let (mut simulated, mut flat) = (RenderFrame::default(), FlatFrame::default());
    for (name, key) in variants(package).into_iter().filter(|(name, _)| !name.starts_with(APPROXIMATED)) {
        let mut effect = PreparedVariant::load(package, key).unwrap().instance(1);
        let mut age_ms = 0;
        for age in PICTURE_AGES_MS {
            steps(age - age_ms).for_each(|step_ms| effect.update(step_ms, &placement));
            age_ms = age;
            simulated.clear();
            effect.render(&mut simulated);
            flat.clear();
            if let Some(span) = flat.append(&simulated, &FlattenOptions::default(), textures) {
                draw(format!("{name} at {age} ms"), &simulated, &flat, &span);
            }
        }
    }
}

/// A view that shows `bounds` in a picture, no larger than in the client.
pub fn view_of(bounds: EffectBox) -> OrthoView {
    let [width, height] = [0, 1].map(|axis| bounds.max[axis] - bounds.min[axis]);
    let [right, up] = [0, 1].map(|axis| (bounds.min[axis] + bounds.max[axis]) * 0.5);
    let scale = (PICTURE_SIDE_PX as f32 / (width.max(height) * PICTURE_MARGIN)).min(CLIENT_PIXELS_PER_UNIT);
    client_view([right, up], scale)
}

/// The client's view of the point `center`, in the units of [`EffectVertex::position`], in a picture.
pub fn client_view([right, up]: [f32; 2], pixels_per_unit: f32) -> OrthoView {
    let center = Vec3::new(right, 0.0, up / EFFECT_UNIT_WORLD_Y);
    OrthoView::client_view(center, CAMERA_DISTANCE, pixels_per_unit, PICTURE_SIDE_PX, PICTURE_SIDE_PX)
}

/// The pixels of a frame. A flat frame is drawn without a depth buffer, so there is none here; `filtered` samples the
/// textures between their mip levels, with each one's own filter.
pub fn picture<'t>(
    frame: &RenderFrame,
    view: &OrthoView,
    filtered: bool,
    texture: &dyn Fn(&str) -> Option<&'t RasterTexture>,
) -> Vec<[f32; 4]> {
    let mut canvas = Canvas::new(view.width, view.height, PICTURE_BACKGROUND);
    canvas.draw_scene(view, frame, texture, &draw_options(filtered));
    canvas.pixels
}

/// The filtered picture of a flat frame on a target of 8 bits a channel, which rounds what each triangle leaves.
pub fn picture_in_8_bits<'t>(
    flat: &FlatFrame,
    view: &OrthoView,
    texture: &dyn Fn(&str) -> Option<&'t RasterTexture>,
) -> Vec<[f32; 4]> {
    let in_8_bits = |value: f32| (value * 255.0).round() / 255.0;
    let mut canvas = Canvas::new(view.width, view.height, PICTURE_BACKGROUND.map(in_8_bits));
    for triangle in meshes(flat, 1) {
        let frame = RenderFrame { mesh_draws: vec![triangle], ..RenderFrame::default() };
        canvas.draw_scene(view, &frame, texture, &draw_options(true));
        canvas.pixels.iter_mut().for_each(|pixel| *pixel = pixel.map(in_8_bits));
    }
    canvas.pixels
}

fn draw_options(filtered: bool) -> SceneDrawOptions {
    SceneDrawOptions {
        lighting: CLIENT_EFFECT_LIGHTING,
        depth_buffer: false,
        client_filtering: filtered,
        ..SceneDrawOptions::default()
    }
}

/// How many pixels of two pictures differ by more than `tolerance` in a channel, alpha left out, and the largest
/// difference.
pub fn difference(expected: &[[f32; 4]], actual: &[[f32; 4]], tolerance: f32) -> (usize, f32) {
    let of_pixel = |(a, b): (&[f32; 4], &[f32; 4])| (0..3).map(|k| (a[k] - b[k]).abs()).fold(0.0, f32::max);
    let distances = || expected.iter().zip(actual).map(of_pixel);
    (distances().filter(|&distance| distance > tolerance).count(), distances().fold(0.0, f32::max))
}

/// A level of an array's format as RGBA8 rows.
pub fn decoded(format: LayerFormat, width: u32, height: u32, bytes: &[u8]) -> Vec<u8> {
    let format = match format {
        LayerFormat::Bc7 => dds::Format::BC7_UNORM,
        LayerFormat::Bc3 => dds::Format::BC3_UNORM,
        LayerFormat::Bc1 => dds::Format::BC1_UNORM,
        LayerFormat::Rgba8 => return bytes.to_vec(),
    };
    let mut rgba = vec![0; width as usize * height as usize * RGBA8_BYTES_PER_PIXEL];
    let image = dds::ImageViewMut::new(&mut rgba, dds::Size::new(width, height), dds::ColorFormat::RGBA_U8).unwrap();
    dds::decode(&mut Cursor::new(bytes), image, format, &dds::DecodeOptions::default()).expect("the level decodes");
    rgba
}

/// One repeat of every layer, by its [`layer_name`].
pub fn layer_textures(
    package: &EffectsEcPackage,
    textures: &TextureLayers,
    uploads: &[LayerData],
) -> HashMap<String, RasterTexture> {
    (0..package.textures().len() as u32)
        .map(|index| textures.word(package.texture_name(index)).unwrap())
        .map(|word| (layer_name(word), layer_texture(word, uploads)))
        .collect()
}

/// The name [`unflattened`] gives the texture of a word.
pub fn layer_name(word: TextureWord) -> String {
    word.place().map_or_else(|| "white".to_owned(), |place| format!("{}/{}", place.class, place.layer))
}

/// One repeat of a layer.
fn layer_texture(word: TextureWord, uploads: &[LayerData]) -> RasterTexture {
    let place = word.place().unwrap();
    let class = TEXTURE_CLASSES[place.class];
    let layer = uploads.iter().find(|layer| (layer.class, layer.layer) == (place.class, place.layer)).unwrap();
    let [width, height] = place.repeats_log2.map(|repeats| class.size >> repeats);
    let levels: Vec<Vec<u8>> = (layer.mips.iter().zip(0..))
        .map(|(mip, level)| {
            let side = (class.size >> level) as usize;
            let (width, height) = mip_extent(width, height, level);
            let pixels = decoded(class.format, side as u32, side as u32, &mip.bytes);
            let rows = pixels.chunks_exact(side * RGBA8_BYTES_PER_PIXEL).take(height as usize);
            rows.flat_map(|row| &row[..width as usize * RGBA8_BYTES_PER_PIXEL]).copied().collect()
        })
        .collect();
    RasterTexture::from_rgba8_levels(width as usize, height as usize, &levels).unwrap()
}

/// The frame of the simulator that a flat frame stands for.
pub fn unflattened(flat: &FlatFrame) -> RenderFrame {
    // The indices of a mesh have 16 bits.
    const MAX_MESH_TRIANGLES: usize = u16::MAX as usize / 3;
    RenderFrame { mesh_draws: meshes(flat, MAX_MESH_TRIANGLES), ..RenderFrame::default() }
}

/// The triangles of a flat frame, in their order: a mesh for each stretch of at most `max_triangles` with one state and
/// one blending.
fn meshes(flat: &FlatFrame, max_triangles: usize) -> Vec<MeshDraw> {
    let mut meshes = Vec::new();
    for EffectRun { blend, indices } in &flat.runs {
        let indices = &flat.indices[indices.start as usize..indices.end as usize];
        let triangles: Vec<&[u32]> = indices.chunks_exact(3).collect();
        let state = |triangle: &&[u32]| flat.vertices[triangle[0] as usize].state;
        for alike in triangles.chunk_by(|a, b| state(a) == state(b)) {
            for part in alike.chunks(max_triangles) {
                let order = meshes.len() as u32;
                let corners = part.iter().flat_map(|triangle| triangle.iter());
                let vertices: Vec<EffectVertex> = corners.map(|&index| flat.vertices[index as usize]).collect();
                meshes.push(mesh_of(&vertices, &flat.states[state(&part[0]) as usize], *blend, order));
            }
        }
    }
    meshes
}

fn mesh_of(vertices: &[EffectVertex], state: &EffectState, blend: EffectBlend, order: u32) -> MeshDraw {
    let of_stage = |stage| vertices.iter().map(|vertex| vertex.uvs[stage]).collect();
    let count = vertices.len() as u16;
    let place = |[right, up]: [f32; 2]| [right, 0.0, up / EFFECT_UNIT_WORLD_Y];
    let geometry = MeshGeometry {
        positions: vertices.iter().map(|vertex| place(vertex.position)).collect(),
        normals: Vec::new(),
        colors: vertices.iter().map(|vertex| vertex.color).collect(),
        uv_sets: (0..MAX_EFFECT_STAGES).map(of_stage).collect(),
        triangles: (0..count / 3).map(|triangle| [0, 1, 2].map(|corner| triangle * 3 + corner)).collect(),
    };
    let stages = (0..MAX_EFFECT_STAGES).filter_map(|stage| {
        let role = |role: StageRole| state.role(stage) == role as u32;
        let slot = match () {
            _ if role(StageRole::Base) => TextureSlot::Base,
            _ if role(StageRole::Dark) => TextureSlot::Dark,
            _ if role(StageRole::Detail) => TextureSlot::Detail,
            _ if role(StageRole::Decal) => TextureSlot::Decal(stage as u32),
            // Both are added at the end.
            _ if role(StageRole::Glow) || role(StageRole::Environment) => TextureSlot::Glow,
            _ => return None,
        };
        let word = state.stages[stage];
        let [clamp_s, clamp_t] = word.clamps();
        Some(TextureStage {
            slot,
            texture: Arc::from(layer_name(word)),
            uv_set: stage as u32,
            uv_transform: UvTransform::IDENTITY,
            addressing: TextureAddressing { wrap_s: !clamp_s, wrap_t: !clamp_t },
            filter: TextureFilter::TRILERP,
        })
    });
    MeshDraw {
        order,
        name: Arc::from(""),
        geometry: Arc::new(geometry),
        positions: None,
        rotation: Mat3::IDENTITY,
        translation: Vec3::ZERO,
        scale: 1.0,
        material: DEFAULT_MATERIAL_COLORS,
        vertex_color: NifVertexColor { lighting: LightingMode::Emissive, source: VertexColorSource::Emissive },
        apply_mode: TextureApplyMode::Modulate,
        textures: stages.collect(),
        blend: Some(client_blend(blend, state)),
        alpha_test: state.drops_alpha_0().then_some(AlphaTest { function: CompareFunction::Greater, reference: 0.0 }),
        depth: PARTICLE_DEPTH_STATE,
        depth_function: CompareFunction::LessEqual,
        cull: CullMode::None,
        lights: Vec::new(),
        env_map: None,
        sort: SortKey::unsorted(Vec3::ZERO),
    }
}

/// The client's blend that a state is drawn for.
fn client_blend(blend: EffectBlend, state: &EffectState) -> BlendState {
    let blends = BlendFactor::ALL.into_iter().flat_map(|src| BlendFactor::ALL.map(|dst| BlendState { src, dst }));
    let same = |&client: &BlendState| {
        EffectOutput::of_client(client).is_some_and(|(own, output)| own == blend && output as u32 == state.output())
    };
    blends.into_iter().find(same).unwrap()
}
