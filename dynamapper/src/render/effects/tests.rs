//! The shaders of the effects against the records and rules they stand for: the WGSL records, the functions of
//! particle_combine.wesl against the simulator, the draw order.

use std::mem::offset_of;

use bevy::prelude::*;
use bevy::render::render_resource::VertexFormat;
use effect_player::flatten::{EffectOutput, EffectState, EffectVertex, MAX_EFFECT_STAGES, StageRole};
use effect_player::textures::{LayerPlace, TEXTURE_CLASSES, TextureWord};
use particle_sim::nif::desc::{TextureApplyMode, TextureSlot};
use particle_sim::raster::blend_factor;
use particle_sim::render::{BlendFactor, BlendState, combine_textures};
use particle_sim::{Mt19937, Rng};
use udd_assets::map_metadata::MapZBounds;
use wgpu::naga;

use super::frame::{EFFECT_COPY_HAS_CEILING, EffectCopy};
use super::pass::{EFFECTS_SHADER, tests::blended, vertex_buffer_layouts};
use crate::render::early_depth_test::tests::{EntryShaders, vertex_attributes};
use crate::render::statics::static_batches::STATIC_FLAG_CAVE;
use crate::render::terrain::mesh_material::CAVE_LIFT_CLIENT_FILES_Z;
use crate::render::view::camera::{MIN_ZOOM, ORTHO_SIZE_FACTOR, ORTHO_WIDTH_SCALE_FACTOR, PlayerCamera};
use crate::render::view::camera::{orthographic_depth_range, perspective};
use crate::util_lib::wesl_compute::run_wesl_compute;
use crate::util_lib::wesl_source::wesl_const;
use crate::world::coords::scale_uo_z_to_bevy_units;

const COMBINE_WESL: &str = include_str!("../../../assets/shaders/world/effects/particle_combine.wesl");
const EFFECTS_WESL: &str = include_str!("../../../assets/shaders/world/effects/particle_effects.wesl");
const COMBINE_PATH: &str = "shaders/world/effects/particle_combine.wesl";

/// The value of a `u32` constant written as a number or as a number shifted by another.
fn wesl_u32(source: &str, name: &str) -> u32 {
    let number = |text: &str| text.trim().trim_end_matches('u').parse::<u32>().unwrap();
    match wesl_const(source, name).split_once("<<") {
        Some((value, shift)) => number(value) << number(shift),
        None => number(wesl_const(source, name)),
    }
}

/// The records of the effects lie in the buffers as the shader reads them.
#[test]
fn the_wgsl_records_match() {
    let modules = EntryShaders::load().modules(&[]);
    let (_, _, module) = modules.iter().find(|(path, ..)| path == EFFECTS_SHADER).unwrap();

    let is_state = |ty: &naga::Type| ty.name.as_ref().is_some_and(|name| name.ends_with("EffectState"));
    let state = module.types.iter().map(|(_, ty)| ty).find(|ty| is_state(ty)).unwrap();
    let naga::TypeInner::Struct { members, span } = &state.inner else { panic!("{state:?}") };
    let offsets: Vec<(&str, u32)> =
        members.iter().map(|member| (member.name.as_deref().unwrap(), member.offset)).collect();
    let own = [offset_of!(EffectState, stages), offset_of!(EffectState, flags)].map(|offset| offset as u32);
    assert_eq!(offsets, [("stages", own[0]), ("flags", own[1])]);
    assert_eq!(*span as usize, size_of::<EffectState>());

    // What the vertex stage takes, against the buffers' layouts, and these against the records.
    let layouts = vertex_buffer_layouts();
    let vertex = module.entry_points.iter().find(|entry| entry.stage == naga::ShaderStage::Vertex).unwrap();
    let read: Vec<(u32, VertexFormat)> =
        vertex_attributes(module, vertex).iter().map(|input| (input.shader_location, input.format)).collect();
    let attributes = layouts.iter().flat_map(|layout| &layout.attributes);
    assert_eq!(read, attributes.map(|input| (input.shader_location, input.format)).collect::<Vec<_>>());
    let uvs = offset_of!(EffectVertex, uvs);
    let fields = [
        [
            offset_of!(EffectVertex, position),
            offset_of!(EffectVertex, state),
            uvs,
            uvs + 2 * size_of::<[f32; 2]>(),
            offset_of!(EffectVertex, color),
        ],
        [
            offset_of!(EffectCopy, anchor),
            offset_of!(EffectCopy, flags),
            offset_of!(EffectCopy, place),
            offset_of!(EffectCopy, ceiling),
            offset_of!(EffectCopy, cave_lift_z),
        ],
    ];
    let sizes = [size_of::<EffectVertex>(), size_of::<EffectCopy>()];
    for ((layout, fields), size) in layouts.iter().zip(fields).zip(sizes) {
        let offsets: Vec<usize> = layout.attributes.iter().map(|input| input.offset as usize).collect();
        assert_eq!((offsets.as_slice(), layout.array_stride as usize), (fields.as_slice(), size));
    }
}

/// The constants by which the shaders take the records' words apart find what Rust put there.
#[test]
fn the_words_of_the_records_are_read_as_they_are_written() {
    let combine = |name: &str| wesl_u32(COMBINE_WESL, name);
    let roles = [
        ("EFFECT_ROLE_BASE", StageRole::Base),
        ("EFFECT_ROLE_DARK", StageRole::Dark),
        ("EFFECT_ROLE_DETAIL", StageRole::Detail),
        ("EFFECT_ROLE_DECAL", StageRole::Decal),
        ("EFFECT_ROLE_GLOW", StageRole::Glow),
        ("EFFECT_ROLE_GLOSS", StageRole::Gloss),
        ("EFFECT_ROLE_ENVIRONMENT", StageRole::Environment),
    ];
    assert_eq!(combine("EFFECT_STAGE_COUNT") as usize, MAX_EFFECT_STAGES);
    assert_eq!(combine("EFFECT_ROLE_NONE"), 0);
    for (name, role) in roles {
        assert_eq!(combine(name), role as u32, "{name}");
        for stage in 0..MAX_EFFECT_STAGES {
            let words = (0..=stage).map(|_| (role, TextureWord::WHITE));
            let state = EffectState::new(EffectOutput::Color, false, words);
            let shift = combine("EFFECT_ROLES_SHIFT") + stage as u32 * combine("EFFECT_ROLE_BITS");
            assert_eq!(state.flags >> shift & combine("EFFECT_ROLE_MASK"), role as u32, "{name}, stage {stage}");
        }
    }
    let outputs = [
        ("EFFECT_OUTPUT_COLOR", EffectOutput::Color),
        ("EFFECT_OUTPUT_COLOR_BY_ALPHA", EffectOutput::ColorByAlpha),
        ("EFFECT_OUTPUT_COLOR_BY_ALPHA_OVER", EffectOutput::ColorByAlphaOver),
        ("EFFECT_OUTPUT_COLOR_BY_INVERSE_ALPHA_OVER", EffectOutput::ColorByInverseAlphaOver),
        ("EFFECT_OUTPUT_COLOR_SQUARED", EffectOutput::ColorSquared),
        ("EFFECT_OUTPUT_COLOR_SQUARED_OVER", EffectOutput::ColorSquaredOver),
        ("EFFECT_OUTPUT_OPAQUE", EffectOutput::Opaque),
        ("EFFECT_OUTPUT_FACTOR", EffectOutput::Factor),
    ];
    for (name, output) in outputs {
        assert_eq!(combine(name), output as u32, "{name}");
        for alpha_test in [false, true] {
            let stages = [(StageRole::Environment, TextureWord::WHITE); MAX_EFFECT_STAGES];
            let flags = EffectState::new(output, alpha_test, stages.into_iter()).flags;
            assert_eq!(flags & combine("EFFECT_OUTPUT_MASK"), output as u32);
            assert_eq!(flags & combine("EFFECT_ALPHA_TEST_BIT") != 0, alpha_test);
        }
    }

    let effects = |name: &str| wesl_u32(EFFECTS_WESL, name);
    let place = LayerPlace { class: 5, layer: 0b1010_0101, repeats_log2: [3, 6], last_level: 9 };
    for clamps in [[false, true], [true, false]] {
        let word = TextureWord::new(place).addressed(clamps[0], clamps[1]).0;
        let field = |shift: &str, mask: &str| word >> effects(shift) & effects(mask);
        assert_eq!(word & effects("TEXTURE_CLASS_MASK"), place.class as u32);
        assert_eq!(field("TEXTURE_LAYER_SHIFT", "TEXTURE_LAYER_MASK"), place.layer);
        assert_eq!(field("TEXTURE_REPEATS_S_SHIFT", "TEXTURE_REPEATS_MASK"), place.repeats_log2[0]);
        assert_eq!(field("TEXTURE_REPEATS_T_SHIFT", "TEXTURE_REPEATS_MASK"), place.repeats_log2[1]);
        assert_eq!(field("TEXTURE_LAST_LEVEL_SHIFT", "TEXTURE_LAST_LEVEL_MASK"), place.last_level);
        assert_eq!(["TEXTURE_CLAMP_S_BIT", "TEXTURE_CLAMP_T_BIT"].map(|bit| word & effects(bit) != 0), clamps);
    }
    assert_eq!(effects("EFFECT_CLASS_COUNT") as usize, TEXTURE_CLASSES.len());
    let sizes = TEXTURE_CLASSES.map(|class| format!("{}u", class.size)).join(", ");
    assert!(EFFECTS_WESL.contains(&format!("array<u32, EFFECT_CLASS_COUNT>({sizes});")), "{sizes}");
    assert!(TextureWord::WHITE.0 & effects("TEXTURE_CLASS_MASK") >= effects("EFFECT_CLASS_COUNT"));
    const PICTURE_START: u32 = 0x0123_4567;
    let picture = TextureWord::picture(PICTURE_START).0;
    assert_eq!(picture & effects("TEXTURE_CLASS_MASK"), effects("TEXTURE_CLASS_PICTURE"));
    assert_eq!(picture >> effects("TEXTURE_PICTURE_START_SHIFT"), PICTURE_START);
    assert!(effects("TEXTURE_CLASS_PICTURE") >= effects("EFFECT_CLASS_COUNT") && TextureWord::WHITE.0 != picture);
    assert_eq!(effects("EFFECT_COPY_HAS_CEILING"), EFFECT_COPY_HAS_CEILING);
}

/// The shader combines the textures as the simulator does: every set of maps that a triangle can have, in two orders.
#[test]
#[ignore = "requires a Vulkan adapter; run explicitly for changes to the particle effects"]
fn combine_effect_is_combine_textures() {
    const SLOTS: [(TextureSlot, StageRole); 7] = [
        (TextureSlot::Base, StageRole::Base),
        (TextureSlot::Dark, StageRole::Dark),
        (TextureSlot::Detail, StageRole::Detail),
        (TextureSlot::Decal(0), StageRole::Decal),
        (TextureSlot::Decal(1), StageRole::Decal),
        (TextureSlot::Gloss, StageRole::Gloss),
        (TextureSlot::Glow, StageRole::Glow),
    ];
    const VALUES_PER_SET: usize = 8;
    // A lit vertex colour may exceed 1.
    const BRIGHTEST: f32 = 2.0;
    const VEC4S_PER_CASE: usize = 2 + MAX_EFFECT_STAGES;
    const TOLERANCE: f32 = 1e-5;

    let mut random = Mt19937::new(1);
    let mut color = |scale: f32| [(); 4].map(|_| random.rand01() * scale);
    let (mut inputs, mut expected) = (Vec::new(), Vec::new());
    for set in 0..1_u32 << (SLOTS.len() + 1) {
        let has_environment = set >> SLOTS.len() != 0;
        let mut slots: Vec<_> = (0..SLOTS.len()).filter(|slot| set >> slot & 1 != 0).map(|slot| SLOTS[slot]).collect();
        if slots.len() + usize::from(has_environment) > MAX_EFFECT_STAGES {
            continue;
        }
        for _ in 0..2 {
            slots.reverse();
            for _ in 0..VALUES_PER_SET {
                let samples: Vec<_> = slots.iter().map(|&(slot, _)| (slot, color(1.0))).collect();
                let environment = has_environment.then(|| color(1.0));
                let vertex_color = color(BRIGHTEST);
                let roles = slots.iter().map(|&(_, role)| role).chain(environment.map(|_| StageRole::Environment));
                let state = EffectState::new(EffectOutput::Color, false, roles.map(|role| (role, TextureWord::WHITE)));
                let mut texels: Vec<[f32; 4]> = samples.iter().map(|&(_, texel)| texel).chain(environment).collect();
                texels.resize(MAX_EFFECT_STAGES, [1.0; 4]);
                inputs.push([state.flags as f32, 0.0, 0.0, 0.0]);
                inputs.extend(texels);
                inputs.push(vertex_color);
                expected.push(combine_textures(TextureApplyMode::Modulate, vertex_color, &samples, environment));
            }
        }
    }
    let source = format!(r#"
import package::shaders::world::effects::particle_combine::combine_effect;
@group(0) @binding(0) var<storage, read> cases: array<vec4<f32>>;
@group(0) @binding(1) var<storage, read_write> result: array<vec4<f32>>;
@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) index: vec3<u32>) {{
    let at = index.x * {VEC4S_PER_CASE}u;
    let texels = array<vec4<f32>, 4>(cases[at + 1u], cases[at + 2u], cases[at + 3u], cases[at + 4u]);
    result[index.x] = combine_effect(u32(cases[at].x), texels, cases[at + 5u]);
}}
"#);
    let actual = run_wesl_compute(&[(COMBINE_WESL, COMBINE_PATH)], &source, &inputs, expected.len(), expected.len());
    for (index, (expected, actual)) in expected.iter().zip(&actual).enumerate() {
        let case = &inputs[index * VEC4S_PER_CASE..][..VEC4S_PER_CASE];
        let distance = expected.iter().zip(actual).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(distance <= TOLERANCE, "{case:?}: {actual:?}, not {expected:?}");
    }
}

/// What the shader puts out, blended by the formula of its pipeline, is the client's blend, for every one that the
/// effects have but the one that is only approximated.
#[test]
#[ignore = "requires a Vulkan adapter; run explicitly for changes to the particle effects"]
fn effect_output_blends_as_the_client() {
    const COLORS: [f32; 6] = [0.0, 0.2, 0.5, 0.8, 1.0, 1.7];
    const ALPHAS: [f32; 5] = [0.0, 0.3, 0.5, 0.9, 1.0];
    const GROUNDS: [f32; 5] = [0.0, 0.25, 0.6, 0.9, 1.0];
    const APPROXIMATED: BlendState = BlendState { src: BlendFactor::InvDestColor, dst: BlendFactor::InvSrcAlpha };
    const VEC4S_PER_CASE: usize = 2;
    const TOLERANCE: f32 = 1e-5;

    let blends = BlendFactor::ALL.into_iter().flat_map(|src| BlendFactor::ALL.map(|dst| BlendState { src, dst }));
    let known = blends.filter(|&client| client != APPROXIMATED)
        .filter_map(|client| EffectOutput::of_client(client).map(|(blend, output)| (client, blend, output)));
    let (mut inputs, mut cases) = (Vec::new(), Vec::new());
    for (client, blend, output) in known {
        for color in COLORS {
            for alpha in ALPHAS {
                let source = [color, 0.5 * color, 0.9 - 0.5 * color, alpha];
                let state = EffectState::new(output, false, std::iter::empty());
                inputs.extend([[state.flags as f32, 0.0, 0.0, 0.0], source]);
                cases.push((client, blend, source));
            }
        }
    }
    let source = format!(r#"
import package::shaders::world::effects::particle_combine::effect_output;
@group(0) @binding(0) var<storage, read> cases: array<vec4<f32>>;
@group(0) @binding(1) var<storage, read_write> result: array<vec4<f32>>;
@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) index: vec3<u32>) {{
    let at = index.x * {VEC4S_PER_CASE}u;
    result[index.x] = effect_output(u32(cases[at].x), cases[at + 1u]);
}}
"#);
    let outputs = run_wesl_compute(&[(COMBINE_WESL, COMBINE_PATH)], &source, &inputs, cases.len(), cases.len());
    for ((client, blend, source), out) in cases.iter().zip(outputs) {
        let source = source.map(|value| value.clamp(0.0, 1.0));
        for ground in GROUNDS {
            // The client's picture has an alpha of 1.
            let destination = [ground, ground, ground, 1.0];
            let source_factor = blend_factor(client.src, source, destination);
            let ground_factor = blend_factor(client.dst, source, destination);
            for channel in 0..3 {
                let expected = source[channel] * source_factor[channel] + ground * ground_factor[channel];
                let actual = blended(*blend, out, ground)[channel];
                let distance = (actual.min(1.0) - expected.min(1.0)).abs();
                assert!(distance <= TOLERANCE, "{client:?} of {source:?} over {ground}: {actual}, not {expected}");
            }
        }
    }
}

/// A camera of the depth test, as the shader's `view` has it.
pub(super) struct TestCamera {
    pub name: String,
    pub world_from_view: Mat4,
    pub clip_from_view: Mat4,
    perspective_depth: Vec2,
}

pub(super) const TEST_WINDOW: Vec2 = Vec2::new(1900.0, 1000.0);
/// Far into the map, where the world coordinates keep the fewest fraction bits.
pub(super) const TEST_FOCUS: Vec3 = Vec3::new(1496.0, 0.9, 1628.0);
pub(super) const TEST_ZOOMS: [f32; 5] = [MIN_ZOOM, 1.0, 5.0, 10.0, 20.0];
/// The lens of camera/perspective.rs.
const TEST_FOV: f32 = 0.25;
const TEST_NEAR: f32 = 0.1;

pub(super) fn test_cameras() -> Vec<TestCamera> {
    let placed = |distance: f32| {
        let offset = PlayerCamera::BASE_OFFSET_FROM_PLAYER.normalize() * distance;
        Transform::from_translation(TEST_FOCUS + offset).looking_at(TEST_FOCUS, Vec3::Y)
    };
    let z_band = MapZBounds::CLIENT_FILES;
    let orthographic = TEST_ZOOMS.map(|zoom| {
        let (width, height) = (TEST_WINDOW / ORTHO_SIZE_FACTOR / Vec2::new(1.0, ORTHO_WIDTH_SCALE_FACTOR)).into();
        let (near, far) = orthographic_depth_range(height * zoom, z_band);
        let mut projection = OrthographicProjection { near, far, scale: zoom, ..OrthographicProjection::default_3d() };
        projection.scaling_mode = bevy::camera::ScalingMode::Fixed { width, height };
        let mut projection = Projection::Orthographic(projection);
        projection.update(TEST_WINDOW.x, TEST_WINDOW.y);
        TestCamera {
            name: format!("orthographic, zoom {zoom}"),
            world_from_view: placed(PlayerCamera::BASE_OFFSET_FROM_PLAYER.length()).to_matrix(),
            clip_from_view: projection.get_clip_from_view(),
            perspective_depth: Vec2::ZERO,
        }
    });
    let perspective = TEST_ZOOMS.map(|zoom| {
        let camera = placed(perspective::orbit_distance(TEST_WINDOW.y, zoom));
        let view = perspective::PerspectiveView {
            world_from_view: camera.into(),
            tan_half_fov: (TEST_FOV / 2.0).tan(),
            aspect_ratio: TEST_WINDOW.x / TEST_WINDOW.y,
            near: TEST_NEAR,
            far: f32::MAX,
            player: TEST_FOCUS,
            z_band,
        };
        let range = perspective::PerspectiveDepth::default().keep(view.needed_range().unwrap());
        let lens = PerspectiveProjection { fov: TEST_FOV, near: TEST_NEAR, ..default() };
        let mut projection = Projection::Perspective(lens);
        projection.update(TEST_WINDOW.x, TEST_WINDOW.y);
        let mut clip_from_view = projection.get_clip_from_view();
        clip_from_view.y_axis.y *= ORTHO_WIDTH_SCALE_FACTOR;
        TestCamera {
            name: format!("perspective, zoom {zoom}"),
            world_from_view: camera.to_matrix(),
            clip_from_view,
            perspective_depth: view.fit(range).mapping,
        }
    });
    orthographic.into_iter().chain(perspective).collect()
}

impl TestCamera {
    fn is_perspective(&self) -> bool {
        self.clip_from_view.w_axis.w != 1.0
    }

    /// Where the line of sight through `point` meets the height `world_y`.
    fn sight_at(&self, point: Vec3, world_y: f32) -> Vec3 {
        let sight = if self.is_perspective() { self.world_from_view.w_axis.truncate() - point } else {
            self.world_from_view.z_axis.truncate()
        };
        point + sight * ((world_y - point.y) / sight.y)
    }

    /// The point of the height `world_y` that shows at `ndc`.
    fn ground_at(&self, ndc: Vec2, world_y: f32) -> Vec3 {
        let shown = self.world_from_view * self.clip_from_view.inverse();
        self.sight_at(shown.project_point3(ndc.extend(0.5)), world_y)
    }
}

/// Art that an effect is ordered against: the anchor of its cell or its own, its priority z and tie level.
#[derive(Clone, Copy, Debug)]
struct Art {
    anchor: Vec2,
    priority_z: f32,
    tie_level: f32,
}

/// The draw order of an effect in both cameras, near the middle of the view and at its edges: over everything of its
/// item's priority z in its cell and what lies on the ground below it, under what stands in front, under a roof where
/// it reaches past the ceiling, and in a cave over the land in front. In the camera that follows the player, the rows
/// it sinks are those of the ground that covers it there.
#[test]
#[ignore = "requires a Vulkan adapter; run explicitly for changes to the particle effects or the draw order"]
fn an_effect_lies_over_its_item_and_under_the_row_in_front() {
    const DEPTH_WESL: &str = include_str!("../../../assets/shaders/world/art/depth.wesl");
    const VEC4S_PER_CAMERA: usize = 13;
    const VEC4S_PER_CASE: usize = 5;
    const VIEW_POINTS_NDC: [f32; 3] = [-0.95, 0.0, 0.95];
    const ITEM_Z: f32 = 5.0;
    // ClassicUO's: an item that is no floor and has a height, the land, the highest static and the lowest land.
    const ITEM_PRIORITY_Z: f32 = ITEM_Z + 1.0;
    const LAND_PRIORITY_Z: f32 = ITEM_Z - 2.0;
    const HIGHEST_PRIORITY_Z: f32 = 129.0;
    const LOWEST_PRIORITY_Z: f32 = -130.0;
    const TIE_LEVELS: [f32; 3] = [1.0, 4.0, 8.0];
    /// The Classic and the Enhanced art's anchor in a cell.
    const ANCHORS: [Vec2; 2] = [Vec2::new(1.0, 1.0), Vec2::new(0.5, 1.5)];
    const CELL_ANCHOR: Vec2 = Vec2::new(1.0, 1.0);
    /// Pixels of an effect: right along its plane and up from its anchor, in world units.
    const PIXELS: [Vec2; 7] = [
        Vec2::new(0.0, 0.3),
        Vec2::new(0.0, 2.0),
        Vec2::new(-1.1, 3.0),
        Vec2::new(1.3, 1.0),
        Vec2::new(0.2, -0.2),
        Vec2::new(-0.9, -0.4),
        Vec2::new(1.2, -0.7),
    ];
    /// A line of sight that meets the ground nearer to a cell's edge than this can round into either cell.
    const EDGE_REACH: f32 = 0.02;
    const CEILING_OVER_ITEM_Z: f32 = 20.0;
    /// What the world coordinates of the map's far cells round.
    const ROWS_TOLERANCE: f32 = 0.01;

    let cameras = test_cameras();
    let mut inputs: Vec<[f32; 4]> = Vec::new();
    for camera in &cameras {
        for matrix in [camera.world_from_view, camera.world_from_view.inverse(), camera.clip_from_view] {
            inputs.extend(matrix.to_cols_array_2d());
        }
        inputs.push(camera.perspective_depth.extend(0.0).extend(0.0).to_array());
    }
    assert_eq!(inputs.len(), cameras.len() * VEC4S_PER_CAMERA);

    // What the shader compares, whether the effect is to be the nearer one, and how many rows before the plane of the
    // item's art the ground lies that its pixel covers in the camera that follows the player.
    let mut cases: Vec<(String, bool, Option<f32>)> = Vec::new();
    let base_y = scale_uo_z_to_bevy_units(ITEM_Z);
    let ceiling_z = ITEM_Z + CEILING_OVER_ITEM_Z;
    let ceiling_y = scale_uo_z_to_bevy_units(ceiling_z);
    let right = PlayerCamera::BASE_OFFSET_FROM_PLAYER.cross(Vec3::NEG_Y).normalize();
    let row = |anchor: Vec2| anchor.x + anchor.y;
    for (index, camera) in cameras.iter().enumerate() {
        let points = VIEW_POINTS_NDC.map(|x| VIEW_POINTS_NDC.map(|y| Vec2::new(x, y)));
        let grounds = points.as_flattened().iter().map(|&ndc| camera.ground_at(ndc, base_y).xz().floor());
        for (cell, own_anchor) in grounds.flat_map(|cell| ANCHORS.map(|anchor| (cell, cell + anchor))) {
            let mut compare = |pixel: Vec3, flags: u32, nearer: bool, art: Art| {
                inputs.extend([
                    [index as f32, flags as f32, CAVE_LIFT_CLIENT_FILES_Z, 0.0],
                    pixel.extend(0.0).to_array(),
                    [own_anchor.x, own_anchor.y, ITEM_PRIORITY_Z, base_y],
                    [ceiling_y, ceiling_z, 0.0, 0.0],
                    [art.anchor.x, art.anchor.y, art.priority_z, art.tie_level],
                ]);
                let ground_rows = (!camera.is_perspective())
                    .then(|| row(camera.sight_at(pixel, base_y).xz() - own_anchor));
                let cell = cell.as_ivec2();
                let name = format!("{}, cell {cell}, pixel {pixel}, flags {flags}, {art:?}", camera.name);
                cases.push((name, nearer, ground_rows));
            };
            for offset in PIXELS {
                let pixel = own_anchor.extend(0.0).xzy() + right * offset.x + Vec3::Y * (base_y + offset.y);
                let ground = camera.sight_at(pixel, base_y).xz();
                let to_edge = (ground - ground.round()).abs().min_element();
                if to_edge < EDGE_REACH {
                    continue;
                }
                let ground_anchor = ground.floor() + CELL_ANCHOR;
                let on_nearer_ground = row(ground_anchor) > row(own_anchor);
                let art = |anchor, priority_z, tie_level| Art { anchor, priority_z, tie_level };

                // Over its item and the others of its priority z, over everything farther, over the land and the floors
                // that the pixel covers.
                for level in TIE_LEVELS {
                    compare(pixel, 0, true, art(own_anchor, ITEM_PRIORITY_Z, level));
                }
                compare(pixel, 0, true, art(own_anchor - Vec2::X, HIGHEST_PRIORITY_Z, 8.0));
                if on_nearer_ground {
                    compare(pixel, 0, true, art(ground_anchor, LAND_PRIORITY_Z, 0.0));
                    // Under what stands there.
                    for level in TIE_LEVELS {
                        compare(pixel, 0, false, art(ground_anchor, ITEM_PRIORITY_Z, level));
                    }
                } else {
                    compare(pixel, 0, false, art(own_anchor, ITEM_PRIORITY_Z + 1.0, 0.0));
                }
                let nearest = if on_nearer_ground { ground_anchor } else { own_anchor };
                compare(pixel, 0, false, art(nearest + Vec2::Y, LOWEST_PRIORITY_Z, 0.0));
                // In a cave, over the highest static of the row in front.
                compare(pixel, STATIC_FLAG_CAVE, true, art(nearest + Vec2::Y, HIGHEST_PRIORITY_Z, 8.0));

                if pixel.y > ceiling_y {
                    let roof_anchor = camera.sight_at(pixel, ceiling_y).xz().floor() + CELL_ANCHOR;
                    if row(roof_anchor) <= row(own_anchor) {
                        compare(pixel, EFFECT_COPY_HAS_CEILING, false, art(roof_anchor, ceiling_z, 0.0));
                    }
                }
            }
        }
    }

    let case_start = cameras.len() * VEC4S_PER_CAMERA;
    let source = format!(r#"
import bevy_pbr::render::mesh_view_bindings::view;
import package::shaders::world::art::depth::{{sprite_priority_view_z, view_z_depth}};
import package::shaders::world::effects::particle_effects::{{EffectOrder, effect_card_view_z, effect_rows_sunk,
    effect_view_z}};
@group(0) @binding(0) var<storage, read> inputs: array<vec4<f32>>;
@group(0) @binding(1) var<storage, read_write> result: array<vec4<f32>>;
fn matrix_at(at: u32) -> mat4x4<f32> {{
    return mat4x4<f32>(inputs[at], inputs[at + 1u], inputs[at + 2u], inputs[at + 3u]);
}}
@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) index: vec3<u32>) {{
    let at = {case_start}u + index.x * {VEC4S_PER_CASE}u;
    let head = inputs[at];
    let camera = u32(head.x) * {VEC4S_PER_CAMERA}u;
    view.world_from_view = matrix_at(camera);
    view.view_from_world = matrix_at(camera + 4u);
    view.clip_from_view = matrix_at(camera + 8u);
    let perspective_depth = inputs[camera + 12u].xy;
    let place = inputs[at + 2u];
    let order = EffectOrder(effect_card_view_z(place), place.w, head.z, inputs[at + 3u].xy, u32(head.y));
    let pixel = inputs[at + 1u].xyz;
    let art = inputs[at + 4u];
    result[index.x] = vec4<f32>(view_z_depth(effect_view_z(pixel, order), perspective_depth),
        view_z_depth(sprite_priority_view_z(art.xy, art.z, art.w), perspective_depth),
        effect_rows_sunk(pixel.y, 0.0, place.w), 0.0);
}}
"#);
    let modules = [
        (r#"
struct View {
    world_from_view: mat4x4<f32>,
    view_from_world: mat4x4<f32>,
    clip_from_view: mat4x4<f32>,
    viewport: vec4<f32>,
}
var<private> view: View;
"#, "embedded://bevy_pbr/render/mesh_view_bindings.wesl"),
        (DEPTH_WESL, "shaders/world/art/depth.wesl"),
        (include_str!("../../../assets/shaders/world/uo_coords.wesl"), "shaders/world/uo_coords.wesl"),
        (include_str!("../../../assets/shaders/world/projection.wesl"), "shaders/world/projection.wesl"),
        (include_str!("../../../assets/shaders/world/srgb.wesl"), "shaders/world/srgb.wesl"),
        (include_str!("../../../assets/shaders/world/common_bindings.wesl"), "shaders/world/common_bindings.wesl"),
        (include_str!("../../../assets/shaders/world/art/art_bindings.wesl"), "shaders/world/art/art_bindings.wesl"),
        (COMBINE_WESL, COMBINE_PATH),
        (EFFECTS_WESL, EFFECTS_SHADER),
    ];
    let depths = run_wesl_compute(&modules, &source, &inputs, cases.len(), cases.len());
    let mut wrong = Vec::new();
    for ((case, nearer, ground_rows), [effect, art, rows_sunk, _]) in cases.iter().zip(depths) {
        // Reversed z: what lies nearer has the larger depth.
        if effect == art || (effect > art) != *nearer {
            wrong.push(format!("{case}: the effect at {effect}, the art at {art}"));
        }
        if ground_rows.is_some_and(|rows| (rows - rows_sunk).abs() > ROWS_TOLERANCE) {
            wrong.push(format!("{case}: {rows_sunk} rows sunk for {ground_rows:?}"));
        }
    }
    println!("{} comparisons", cases.len());
    assert!(wrong.is_empty(), "{} are in the wrong order:\n{}", wrong.len(), wrong[..wrong.len().min(20)].join("\n"));
}
