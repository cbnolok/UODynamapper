use bevy::{asset::{uuid::Uuid, AssetId}, prelude::*,
    shader::{Shader, ShaderCache, ShaderCacheError, ShaderCacheSource}};
use wgpu::util::DeviceExt;

use super::static_placement::{apply_static_world_anchor_translation, logical_draw_distance, resolve_priority_z_units,
    CC_WORLD_Y_PER_PIXEL};
use super::static_batches::STATIC_FLAG_CAVE_OUTSIDE;
use super::static_source::{TILE_FLAG_BACKGROUND, TILE_FLAG_MULTI_MOVABLE};
use crate::render::lighting::light_scene::STATIC_LIGHT_HEIGHT_MASK;
use crate::render::view::camera::{perspective, ORTHO_WIDTH_SCALE_FACTOR};
use crate::util_lib::wesl_source::{wesl_const, wesl_f32_const};
use crate::world::coords::scale_uo_z_to_bevy_units;

// A view far into the map (Britain), where the world coordinates keep the fewest fraction bits.
const TEST_FOCUS: Vec3 = Vec3::new(1496.0, 0.9, 1628.0);
// The orthographic camera's offset from its focus along each axis (camera.rs BASE_OFFSET_FROM_PLAYER) and the
// perspective camera's zooms, at its orbit distance for a 1900 x 1000 window (camera/perspective.rs orbit_distance),
// all along (1, 1, 1): up to MAX_ZOOM, 6,394 world units away. The farther the camera, the fewer bits of its view z
// from the camera are left for the levels: from zoom 10 adjacent levels took one depth (art/depth.wesl view_z_depth).
const TEST_ORTHO_OFFSET: f32 = 5.0;
const TEST_PERSPECTIVE_ZOOMS: [f32; 5] = [1.0, 4.0, 10.0, 20.0, 50.0];
const TEST_WINDOW: Vec2 = Vec2::new(1900.0, 1000.0);
// The art view's orthographic range in TEST_WINDOW at every zoom (camera.rs ORTHO_NEAR, ORTHO_FAR, which
// `orthographic_depth_range` widens only for taller windows at the far zooms), and the perspective lens
// (camera/perspective.rs).
const TEST_ORTHO_NEAR: f32 = -1000.0;
const TEST_ORTHO_FAR: f32 = 1000.0;
const TEST_PERSPECTIVE_FOV: f32 = 0.25;
const TEST_PERSPECTIVE_NEAR: f32 = 0.1;
// Priority z the cases span: the land's lowest (z -128 - 2) to the highest static's (127 + 2).
const TEST_PRIORITY_Z: [f32; 9] = [-130.0, -2.0, 0.0, 5.0, 6.0, 7.0, 8.0, 40.0, 129.0];
const TEST_TIE_LEVELS: [u32; 4] = [0, 1, 2, 8];
// Cells around the focus: three rows, more than one cell in a row.
const TEST_CELL_OFFSETS: [(f32, f32); 6] = [(-1.0, 0.0), (0.0, 0.0), (1.0, -1.0), (1.0, 0.0), (2.0, -1.0), (0.0, 2.0)];
// And in the perspective camera the same cells around those at the view's edges and corners, where they meet the
// lowest, the middle and the highest land, and the tallest art (591 px) over the highest at the bottom edge: the nearest
// and the farthest cells it shows. Only cells around one centre are ordered against each other, as only near cells
// overlap on screen: along a row the view z axis's rounding moves the view z by about a level across the view at zoom
// 50 (two units in the last place between its x and z make a level over 1,964 cells each way).
const TEST_EDGE_POINTS: [f32; 3] = [-1.0, 0.0, 1.0];
const TEST_EDGE_LAND_Z: [i8; 3] = [i8::MIN, 0, i8::MAX];
const TEST_TALLEST_ART_PIXELS: f32 = 591.0;

/// The cells a perspective camera at `camera` shows at its view's edges and corners (TEST_EDGE_POINTS), on the land at
/// TEST_EDGE_LAND_Z and, along the bottom edge, at the top of the tallest art over the highest land.
fn perspective_edge_cells(camera: &Transform) -> Vec<Vec2> {
    let half_view = Vec2::new((TEST_PERSPECTIVE_FOV / 2.0).tan() * TEST_WINDOW.x / TEST_WINDOW.y,
        (TEST_PERSPECTIVE_FOV / 2.0).tan() / ORTHO_WIDTH_SCALE_FACTOR);
    let highest = scale_uo_z_to_bevy_units(f32::from(i8::MAX));
    let mut cells = Vec::new();
    for x in TEST_EDGE_POINTS {
        for y in TEST_EDGE_POINTS {
            let ray = camera.rotation * (Vec2::new(x, y) * half_view).extend(-1.0);
            let mut heights: Vec<f32> = TEST_EDGE_LAND_Z.iter().map(|&z| scale_uo_z_to_bevy_units(f32::from(z))).collect();
            if y < 0.0 {
                heights.push(highest + TEST_TALLEST_ART_PIXELS * CC_WORLD_Y_PER_PIXEL);
            }
            for height in heights {
                let point = camera.translation + ray * ((height - camera.translation.y) / ray.y);
                cells.push(point.xz().floor());
            }
        }
    }
    cells
}

#[test]
#[ignore = "requires a Vulkan adapter; run explicitly for draw order changes"]
fn gpu_depth_follows_the_cpu_draw_order_in_both_cameras() {
    bevy::tasks::block_on(async {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = instance.request_adapter(&wgpu::RequestAdapterOptions::default()).await.unwrap();
        let (device, queue) = adapter.request_device(&wgpu::DeviceDescriptor::default()).await.unwrap();
        let mut shaders = ShaderCache::<String, ()>::new((), |_, source, _| {
            let ShaderCacheSource::Wgsl(wgsl) = source else {
                return Err(ShaderCacheError::CreateShaderModule("expected WGSL".into()));
            };
            Ok(wgsl)
        });
        let id = |value| AssetId::<Shader>::Uuid { uuid: Uuid::from_u128(value) };
        shaders.set_shader(id(1), Shader::from_wesl(
            include_str!("../../../assets/shaders/world/art/depth.wesl"), "shaders/world/art/depth.wesl"));
        shaders.set_shader(id(0), Shader::from_wesl(r#"
import package::shaders::world::art::depth::{priority_height_steps, logical_view_z_from, perspective_depth_origin,
    linear_view_z_depth};
struct DepthCase { camera: vec4<f32>, axis: vec4<f32>, cell: vec4<f32>, mapping: vec4<f32> }
@group(0) @binding(0) var<storage, read> cases: array<DepthCase>;
@group(0) @binding(1) var<storage, read_write> result: array<f32>;
@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) index: vec3<u32>) {
    let test = cases[index.x];
    let height = priority_height_steps(test.cell.z, test.cell.w);
    // view_z_depth: the perspective camera's view z from its depth origin (mapping.z 1), the orthographic camera's from
    // the camera, each by the camera's map (active_depth_mapping, mapping.xy).
    var origin = test.camera.xyz;
    if (test.mapping.z != 0.0) {
        origin = perspective_depth_origin(origin, test.axis.xyz);
    }
    result[index.x] = linear_view_z_depth(logical_view_z_from(test.cell.xy, height, origin, test.axis.xyz),
        test.mapping.xy);
}
"#, "shaders/test/art_depth.wesl"));
        let wgsl = shaders.get(0, id(0), &[]).unwrap();
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("draw order depth"), source: wgpu::ShaderSource::Wgsl(wgsl.as_str().into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: None, layout: None, module: &module, entry_point: Some("main"),
            compilation_options: Default::default(), cache: None,
        });
        #[repr(C)]
        #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
        struct DepthCase {
            camera: [f32; 4], axis: [f32; 4], cell: [f32; 4], mapping: [f32; 4]
        }
        let mut inputs = Vec::new();
        // Each case's camera, CPU logical distance and cell.
        let mut expected = Vec::new();
        let cameras: Vec<(bool, f32)> = std::iter::once((false, TEST_ORTHO_OFFSET * 3f32.sqrt()))
            .chain(TEST_PERSPECTIVE_ZOOMS.map(|zoom| (true, perspective::orbit_distance(TEST_WINDOW.y, zoom))))
            .collect();
        for (camera_index, &(is_perspective, distance)) in cameras.iter().enumerate() {
            let mut projection = if is_perspective {
                Projection::Perspective(PerspectiveProjection {
                    fov: TEST_PERSPECTIVE_FOV, near: TEST_PERSPECTIVE_NEAR, ..default() })
            } else {
                Projection::Orthographic(OrthographicProjection {
                    near: TEST_ORTHO_NEAR, far: TEST_ORTHO_FAR, ..OrthographicProjection::default_3d()
                })
            };
            projection.update(TEST_WINDOW.x, TEST_WINDOW.y);
            let matrix = projection.get_clip_from_view();
            let camera = Transform::from_translation(TEST_FOCUS + Vec3::ONE.normalize() * distance)
                .looking_at(TEST_FOCUS, Vec3::Y);
            let mut axis = *camera.back();
            let mut centres = vec![TEST_FOCUS.xz()];
            // The orthographic projection's map. The perspective camera's over what it shows
            // (camera/perspective/depth.rs), and its view z axis as the shaders read it.
            let mut mapping = [matrix.z_axis.z, matrix.w_axis.z, 0.0, 0.0];
            assert!(is_perspective || (matrix.z_axis.w, matrix.w_axis.w) == (0.0, 1.0), "the orthographic clip w is 1");
            if is_perspective {
                let world_from_view = GlobalTransform::from(camera);
                let view_from_world = world_from_view.to_matrix().inverse();
                axis = Vec3::new(view_from_world.x_axis.z, view_from_world.y_axis.z, view_from_world.z_axis.z);
                let view = perspective::PerspectiveView {
                    world_from_view,
                    tan_half_fov: (TEST_PERSPECTIVE_FOV / 2.0).tan(),
                    aspect_ratio: TEST_WINDOW.x / TEST_WINDOW.y,
                    near: TEST_PERSPECTIVE_NEAR,
                    far: f32::MAX,
                    player: TEST_FOCUS,
                    z_band: udd_assets::map_metadata::MapZBounds::CLIENT_FILES,
                };
                let range = perspective::PerspectiveDepth::default().keep(view.needed_range().unwrap());
                mapping = view.fit(range).mapping.extend(1.0).extend(0.0).to_array();
                centres.extend(perspective_edge_cells(&camera));
            }
            for (group, centre) in centres.into_iter().enumerate() {
                for (dx, dy) in TEST_CELL_OFFSETS {
                    for priority_z in TEST_PRIORITY_Z {
                        for level in TEST_TIE_LEVELS {
                            let cell = [centre.x + dx, centre.y + dy, priority_z, level as f32];
                            inputs.push(DepthCase { camera: camera.translation.extend(0.0).to_array(),
                                axis: axis.extend(0.0).to_array(), cell, mapping });
                            expected.push(((camera_index, group), logical_draw_distance(f64::from(cell[0] + cell[1]),
                                f64::from(priority_z), level), cell));
                        }
                    }
                }
            }
        }
        let input = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None, contents: bytemuck::cast_slice(&inputs), usage: wgpu::BufferUsages::STORAGE,
        });
        let bytes = expected.len() as u64 * 4;
        let output = device.create_buffer(&wgpu::BufferDescriptor {
            label: None, size: bytes, mapped_at_creation: false,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        });
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: None, size: bytes, mapped_at_creation: false,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None, layout: &pipeline.get_bind_group_layout(0), entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: input.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: output.as_entire_binding() },
            ],
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(expected.len() as u32, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&output, 0, &readback, 0, bytes);
        queue.submit([encoder.finish()]);
        let (sender, receiver) = std::sync::mpsc::channel();
        readback.slice(..).map_async(wgpu::MapMode::Read, move |value| sender.send(value).unwrap());
        device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(std::time::Duration::from_secs(20)) }).unwrap();
        receiver.recv().unwrap().unwrap();
        let mapped = readback.slice(..).get_mapped_range().unwrap();
        let actual: &[f32] = bytemuck::cast_slice(&mapped);
        // Reverse Z: the nearer case has the larger depth. Every pair of cells around one centre the CPU orders, the
        // GPU orders the same way, strictly, down to adjacent tie levels at Britain's map position.
        let mut ordered_pairs = 0;
        for (i, &(group, distance, cell)) in expected.iter().enumerate() {
            for (j, &(other_group, other_distance, other_cell)) in expected.iter().enumerate() {
                if group != other_group || distance <= other_distance {
                    continue;
                }
                ordered_pairs += 1;
                assert!(actual[i] > actual[j], "camera {:?}: {cell:?} (L {distance}, depth {}) must \
                    draw over {other_cell:?} (L {other_distance}, depth {})", cameras[group.0], actual[i], actual[j]);
            }
        }
        assert!(ordered_pairs > 0);
    });
}

const DEPTH_WESL: &str = include_str!("../../../assets/shaders/world/art/depth.wesl");
const ART_MAIN_WESL: &str = include_str!("../../../assets/shaders/world/art/main.wesl");
const CLIENT_SHADOW_WESL: &str = include_str!("../../../assets/shaders/world/art/client_shadow.wesl");

/// Where the two kinds of static shadow sort (STYLE_RULES §3), with the offsets the art shader gives them, through
/// the CPU's draw order (`logical_draw_distance`, which `gpu_depth_follows_the_cpu_draw_order_in_both_cameras` ties to
/// the GPU's). A projected shadow takes the cell it falls on at its caster's base z - 0.5, level 0: over that cell's
/// land and Background floors, under the statics standing at the base. A KR client shadow takes its caster's anchor and
/// priority z one tie level behind: under its caster, over what sorts behind it, and level with a level-0 floor of
/// the same priority z, which receives it (the shadow passes an equal depth).
#[test]
fn shadows_sort_between_their_ground_and_their_caster() {
    // Britain's rows; a caster's base z.
    const ROW: f64 = 3124.0;
    const BASE_Z: f64 = 20.0;
    // ClassicUO's priority z of a Background floor: its z - 1; the widest priority z range of a row.
    const BACKGROUND_PRIORITY_Z_OFFSET: f64 = -1.0;
    const LOWEST_PRIORITY_Z: f64 = -130.0;
    const HIGHEST_PRIORITY_Z: f64 = 129.0;
    let projected = f64::from(wesl_f32_const(ART_MAIN_WESL, "PROJECTED_SHADOW_PRIORITY_Z_OFFSET"));
    let land = f64::from(wesl_f32_const(DEPTH_WESL, "LAND_PRIORITY_Z_OFFSET"));
    let levels = wesl_f32_const(DEPTH_WESL, "PRIORITY_TIE_LEVELS_PER_Z") as u32;
    let behind = wesl_f32_const(CLIENT_SHADOW_WESL, "CLIENT_SHADOW_TIE_LEVEL_OFFSET");
    assert!(behind >= 1.0 && behind.fract() == 0.0, "a client shadow sits whole tie levels behind: {behind}");
    let behind = behind as u32;

    let shadow = logical_draw_distance(ROW, BASE_Z + projected, 0);
    assert!(shadow > logical_draw_distance(ROW, BASE_Z + land, 0), "over its cell's land");
    assert!(shadow > logical_draw_distance(ROW, BASE_Z + BACKGROUND_PRIORITY_Z_OFFSET, 0), "over a Background floor");
    for level in 0..levels {
        assert!(shadow < logical_draw_distance(ROW, BASE_Z, level), "under a static at its base, level {level}");
    }
    assert!(shadow > logical_draw_distance(ROW - 1.0, HIGHEST_PRIORITY_Z, levels - 1), "over a farther row");
    assert!(shadow < logical_draw_distance(ROW + 1.0, LOWEST_PRIORITY_Z, 0), "under a nearer row");

    // Upright casters take levels 1 and up (assign_sprite_tie_levels).
    for caster_level in behind..levels {
        let caster = logical_draw_distance(ROW, BASE_Z, caster_level);
        let shadow = logical_draw_distance(ROW, BASE_Z, caster_level - behind);
        assert!(shadow < caster, "under its caster, level {caster_level}");
        assert!(shadow >= logical_draw_distance(ROW, BASE_Z, 0), "over or level with a floor at its priority z");
        assert!(shadow > logical_draw_distance(ROW, BASE_Z - 1.0, levels - 1), "over a lower priority z");
        assert!(shadow > logical_draw_distance(ROW - 1.0, HIGHEST_PRIORITY_Z, levels - 1), "over a farther row");
    }
}

/// A wall's cap moved back a row (art/depth.wesl `wall_cap_row_shift`) lies farther than its card in every view that
/// passes for the isometric one, so the card's depth bounds it there (`wall_cap_may_come_nearer`): whatever the wall's
/// flags, its height, the tiledata's byte, and its tie level.
#[test]
fn a_cap_moved_back_a_row_lies_farther_than_its_card() {
    // A row of Britain, and the z of a wall in it.
    const ROW: f64 = 3124.0;
    const WALL_Z: i16 = 20;
    let below_top = f64::from(wesl_f32_const(DEPTH_WESL, "WALL_CAP_PRIORITY_Z_BELOW_TOP"));
    let levels = wesl_f32_const(DEPTH_WESL, "PRIORITY_TIE_LEVELS_PER_Z") as u32;
    assert_eq!(wesl_const(DEPTH_WESL, "WALL_CAP_TIE_LEVEL"), "PRIORITY_TIE_LEVELS_PER_Z - 1.0");
    // The sine of the widest angle `isometric_view` leaves the view axis: times the distance between the two logical
    // points, a row back and under a row's height up, it bounds how much nearer the angle brings the cap. A row is
    // 1 / sqrt 3 of view z.
    let alignment = f64::from(wesl_f32_const(DEPTH_WESL, "ISOMETRIC_VIEW_MIN_ALIGNMENT"));
    let lean_rows = (1.0 - alignment * alignment).sqrt() * 2f64.sqrt() * 3f64.sqrt();
    for flags in [0, TILE_FLAG_BACKGROUND, TILE_FLAG_MULTI_MOVABLE, TILE_FLAG_BACKGROUND | TILE_FLAG_MULTI_MOVABLE] {
        let tile = udd_assets::tilemeta::TileMetaItemTile { flags, height: 1, ..bytemuck::Zeroable::zeroed() };
        let priority_z = f64::from(resolve_priority_z_units(WALL_Z, Some(&tile)));
        for height in 1..=STATIC_LIGHT_HEIGHT_MASK {
            let cap_priority_z = priority_z.max(f64::from(WALL_Z) + f64::from(height) - below_top);
            let cap = logical_draw_distance(ROW - 1.0, cap_priority_z, levels - 1);
            for level in 0..levels {
                let gap = logical_draw_distance(ROW, priority_z, level) - cap;
                assert!(gap > lean_rows, "flags {flags:#x}, height {height}, level {level}: {gap} rows farther");
            }
        }
    }
}

/// The free camera turned any way (art/depth.wesl `upright_depth_anchor`), run on the GPU: the land of an upright
/// sprite's own cell never covers it, and no sprite lies farther than at its own anchor. The Enhanced art's anchor
/// stays in the isometric view, however its axis is rounded, and turned toward the y axis; the Classic art's in every
/// view.
#[test]
#[ignore = "requires a Vulkan adapter; run explicitly for draw order changes"]
fn gpu_the_land_of_its_own_cell_never_covers_an_upright_sprite_in_a_turned_view() {
    // Turns about the vertical from the x axis (45 is the isometric view's, 90 the y axis), and pitches over the
    // horizon, in degrees.
    const TURN_STEP: usize = 5;
    const PITCHES: [f32; 5] = [5.0, 20.0, 35.0, 50.0, 80.0];
    // The Enhanced and the Classic art.
    const RESULTS_PER_AXIS: usize = 2;
    // Two sums of one view z may round apart; a tie level is 4e-4.
    const VIEW_Z_ROUNDING: f32 = 1e-6;
    let cell = TEST_FOCUS.xz().floor();
    let (enhanced_x, enhanced_y) = apply_static_world_anchor_translation(cell.x, cell.y);
    let enhanced = Vec2::new(enhanced_x, enhanced_y);
    let classic = cell + Vec2::ONE;

    let isometric = Vec3::ONE.normalize();
    let rounded_isometric = Vec3::new(isometric.x.next_up(), isometric.y, isometric.z);
    let mut axes = vec![isometric.extend(0.0).to_array(), rounded_isometric.extend(0.0).to_array()];
    let isometric_views = axes.len();
    for turn in (0..360).step_by(TURN_STEP) {
        for pitch in PITCHES {
            let (turn_sin, turn_cos) = (turn as f32).to_radians().sin_cos();
            let (pitch_sin, pitch_cos) = pitch.to_radians().sin_cos();
            axes.push([turn_cos * pitch_cos, pitch_sin, turn_sin * pitch_cos, 0.0]);
        }
    }
    let source = format!(r#"
import package::shaders::world::art::depth::{{upright_depth_anchor, logical_view_z_from, priority_height_steps,
    CELL_DEPTH_ANCHOR, LAND_PRIORITY_Z_OFFSET}};
@group(0) @binding(0) var<storage, read> axes: array<vec4<f32>>;
@group(0) @binding(1) var<storage, read_write> result: array<vec4<f32>>;
// The anchor of the sprite at `tile_xy`, and how much nearer than its cell's land and than its own anchor it lies.
fn ordered(tile_xy: vec2<f32>, axis: vec3<f32>) -> vec4<f32> {{
    let camera = vec3<f32>({x:?}, 0.0, {y:?});
    let anchor = upright_depth_anchor(tile_xy, axis);
    let base = priority_height_steps(0.0, 0.0);
    let view_z = logical_view_z_from(anchor, base, camera, axis);
    let land = logical_view_z_from(vec2<f32>({x:?}, {y:?}) + CELL_DEPTH_ANCHOR,
        priority_height_steps(LAND_PRIORITY_Z_OFFSET, 0.0), camera, axis);
    return vec4<f32>(anchor, view_z - land, view_z - logical_view_z_from(tile_xy, base, camera, axis));
}}
@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) index: vec3<u32>) {{
    let axis = axes[index.x].xyz;
    let at = index.x * {RESULTS_PER_AXIS}u;
    result[at] = ordered(vec2<f32>({enhanced_x:?}, {enhanced_y:?}), axis);
    result[at + 1u] = ordered(vec2<f32>({classic_x:?}, {classic_y:?}), axis);
}}
"#, x = cell.x, y = cell.y, classic_x = classic.x, classic_y = classic.y);
    let actual = run_depth_compute(source, &axes, axes.len() * RESULTS_PER_AXIS);
    for (index, axis) in axes.into_iter().enumerate() {
        let toward_y = axis[0] <= axis[2];
        for (tile, own) in [enhanced, classic].into_iter().enumerate() {
            let [x, y, over_land, over_own_anchor] = actual[index * RESULTS_PER_AXIS + tile];
            assert!(over_land > 0.0, "view {axis:?}: the sprite at {own} lies {over_land} before its cell's land");
            assert!(over_own_anchor >= -VIEW_Z_ROUNDING,
                "view {axis:?}: the sprite at {own} moved back by {over_own_anchor}");
            if index < isometric_views || toward_y || own == classic {
                assert_eq!(Vec2::new(x, y), own, "view {axis:?}: the anchor stays");
            }
        }
    }
}

/// The depth bound of the art's vertices (art/depth.wesl `depth_bound_clip_z`), run on the GPU: at or over the depth
/// the fragments write, or the GPU would reject art that shows, with the near and the far plane where the art's own z has
/// them.
#[test]
#[ignore = "requires a Vulkan adapter; run explicitly for changes to the art's early depth test"]
fn gpu_art_depth_bound_covers_its_depths_and_keeps_the_planes() {
    // The edges the near plane cuts, from the vertex in front of it to the one past it, as (w, z): in the orthographic
    // camera, whose w is 1, and in the perspective one with the plane half a unit and 20 units away, within
    // NEAR_PLANE_CUT_REACH.
    const ORTHO_EDGES: [[[f32; 2]; 2]; 2] = [[[1.0, 1.01], [1.0, 0.95]], [[1.0, 1.0005], [1.0, 0.9999]]];
    const PERSPECTIVE_EDGES: [[[f32; 2]; 2]; 3] =
        [[[0.1, 0.5], [12.0, 0.5]], [[0.49, 0.5], [0.6, 0.5]], [[19.0, 20.0], [47.0, 20.0]]];
    // How far the cut may move, in world units: one is under a pixel where the orthographic near plane shows (zoom 50 in
    // a large window), and 200 pixels 20 units from the perspective camera.
    const ORTHO_CUT_TOLERANCE: f64 = 0.25;
    const PERSPECTIVE_CUT_TOLERANCE: f64 = 0.002;
    // Vertices between the planes, far from the near one in the perspective camera too, and past the far one.
    const SHOWN: [(bool, [f32; 2]); 5] =
        [(false, [1.0, 0.0]), (false, [1.0, 0.5]), (false, [1.0, 1.0]), (true, [128.0, 30.0]), (true, [6400.0, 900.0])];
    const PAST_THE_FAR_PLANE: [(bool, [f32; 2]); 2] = [(false, [1.0, -0.02]), (true, [7000.0, -1.0])];
    const DEPTHS: [f32; 5] = [0.0, 0.1234567, 0.5, 0.99, 1.0];
    // The nearest depth art writes under a bound of 1 (NEAREST_DEPTH_BOUND_SLOPE).
    const NEAREST_WRITTEN_DEPTH: f32 = 0.999;

    let mut inputs: Vec<[f32; 4]> = Vec::new();
    let mut push = |[w, z]: [f32; 2], depth: f32, perspective: bool| {
        inputs.push([w, z, depth, f32::from(u8::from(perspective))]);
        inputs.len() - 1
    };
    // The bound is the near plane for the art with depths of its own, in both cameras; the perspective camera takes the
    // same within the reach for any depth.
    let mut edges = Vec::new();
    for [past, shown] in ORTHO_EDGES {
        let length = f64::from((past[1] - shown[1]) * (TEST_ORTHO_FAR - TEST_ORTHO_NEAR));
        edges.push(([push(past, 1.0, false), push(shown, 1.0, false)], length, ORTHO_CUT_TOLERANCE));
    }
    for (depth, [past, shown]) in DEPTHS.iter().flat_map(|&depth| PERSPECTIVE_EDGES.map(|edge| (depth, edge))) {
        let length = f64::from(shown[0] - past[0]);
        edges.push(([push(past, depth, true), push(shown, depth, true)], length, PERSPECTIVE_CUT_TOLERANCE));
    }
    let mut shown: Vec<usize> = DEPTHS.iter()
        .flat_map(|&depth| SHOWN.map(|(perspective, vertex)| (vertex, depth, perspective)))
        .map(|(vertex, depth, perspective)| push(vertex, depth, perspective)).collect();
    let past: Vec<usize> = DEPTHS.iter()
        .flat_map(|&depth| PAST_THE_FAR_PLANE.map(|(perspective, vertex)| (vertex, depth, perspective)))
        .map(|(vertex, depth, perspective)| push(vertex, depth, perspective)).collect();

    let source = r#"
import package::shaders::world::art::depth::depth_bound_clip_z;
@group(0) @binding(0) var<storage, read> vertices: array<vec4<f32>>;
@group(0) @binding(1) var<storage, read_write> result: array<vec4<f32>>;
@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) index: vec3<u32>) {
    let vertex = vertices[index.x];
    result[index.x] = vec4<f32>(depth_bound_clip_z(vec4<f32>(0.0, 0.0, vertex.y, vertex.x), vertex.z, vertex.w != 0.0));
}
"#;
    let bounds = run_depth_compute(source.to_owned(), &inputs, inputs.len());
    // Where the near plane, z = w, cuts an edge, as a share of it.
    let cut = |edge: [usize; 2], z: &dyn Fn(usize) -> f32| {
        let [past, shown] = edge.map(|vertex| f64::from(z(vertex)) - f64::from(inputs[vertex][0]));
        past / (past - shown)
    };
    for (edge, length, tolerance) in edges {
        let moved = (cut(edge, &|vertex| bounds[vertex][0]) - cut(edge, &|vertex| inputs[vertex][1])) * length;
        assert!(moved.abs() < tolerance, "{:?}: the cut moves by {moved} units", edge.map(|vertex| inputs[vertex]));
        shown.push(edge[1]);
    }
    for vertex in shown {
        let [w, _, depth, _] = inputs[vertex];
        let bound = bounds[vertex][0];
        assert!((0.0..=w).contains(&bound), "{:?}: {bound} leaves the planes", inputs[vertex]);
        assert!(bound / w >= depth.min(NEAREST_WRITTEN_DEPTH), "{:?}: {bound}", inputs[vertex]);
    }
    for vertex in past {
        assert_eq!(bounds[vertex][0], inputs[vertex][1], "{:?} stays past the far plane", inputs[vertex]);
    }
}

/// Outside the player's cave land and statics keep 0.3 of their brightness and 0.6 of their colour (STYLE_RULES §4,
/// user 2026-11-16, 1331d0bb).
const CAVE_OUTSIDE_RULE_SHADE: f32 = 0.3;
const CAVE_OUTSIDE_RULE_SATURATION: f32 = 0.6;
/// The luminance weights of linear sRGB (Rec. 709), the grey the colour fades toward.
const REC_709_LUMA_WEIGHTS: Vec3 = Vec3::new(0.2126, 0.7152, 0.0722);

#[test]
fn the_cave_outside_tone_is_the_rules() {
    assert_eq!(wesl_f32_const(DEPTH_WESL, "CAVE_OUTSIDE_SHADE"), CAVE_OUTSIDE_RULE_SHADE);
    assert_eq!(wesl_f32_const(DEPTH_WESL, "CAVE_OUTSIDE_SATURATION"), CAVE_OUTSIDE_RULE_SATURATION);
    assert_eq!(wesl_const(DEPTH_WESL, "CAVE_OUTSIDE_LUMA_WEIGHTS"),
        format!("vec3<f32>({:?}, {:?}, {:?})", REC_709_LUMA_WEIGHTS.x, REC_709_LUMA_WEIGHTS.y, REC_709_LUMA_WEIGHTS.z));
    // The bit statics_collect.rs sets on what is outside the cave is the one the shader tests.
    assert_eq!(wesl_const(DEPTH_WESL, "STATIC_FLAG_CAVE_OUTSIDE"),
        format!("1u << {}u", STATIC_FLAG_CAVE_OUTSIDE.trailing_zeros()));
}

/// The tone itself, run on the GPU: a colour outside the cave keeps the rule's share of its luminance and of its
/// chroma around it, statics take it only with the cave-outside bit, and the lights' colour (`cave_outside_desaturated`)
/// fades without darkening, the light buffer multiplying a scene already darkened.
#[test]
#[ignore = "requires a Vulkan adapter; run explicitly for cave tone changes"]
fn gpu_cave_outside_tone_keeps_the_rules_share_of_brightness_and_colour() {
    const TOLERANCE: f32 = 1e-5;
    const COLORS: [[f32; 4]; 5] = [[1.0, 0.0, 0.0, 0.0], [0.2, 0.7, 0.1, 0.0], [0.05, 0.05, 0.9, 0.0],
        [0.5, 0.5, 0.5, 0.0], [0.0; 4]];
    const RESULTS_PER_COLOR: usize = 4;
    let source = format!(r#"
import package::shaders::world::art::depth::{{cave_outside_tone, cave_outside_desaturated, cave_outside_rgb}};
@group(0) @binding(0) var<storage, read> colors: array<vec4<f32>>;
@group(0) @binding(1) var<storage, read_write> result: array<vec4<f32>>;
@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) index: vec3<u32>) {{
    let rgb = colors[index.x].rgb;
    let at = index.x * {RESULTS_PER_COLOR}u;
    result[at] = vec4<f32>(cave_outside_tone(rgb), 0.0);
    result[at + 1u] = vec4<f32>(cave_outside_desaturated(rgb), 0.0);
    result[at + 2u] = vec4<f32>(cave_outside_rgb(rgb, {STATIC_FLAG_CAVE_OUTSIDE}u), 0.0);
    result[at + 3u] = vec4<f32>(cave_outside_rgb(rgb, {other}u), 0.0);
}}
"#, other = !STATIC_FLAG_CAVE_OUTSIDE);
    let actual = run_depth_compute(source, &COLORS, COLORS.len() * RESULTS_PER_COLOR);
    for (index, color) in COLORS.iter().enumerate() {
        let rgb = Vec3::from_slice(color);
        let luma = rgb.dot(REC_709_LUMA_WEIGHTS);
        let desaturated = Vec3::splat(luma) + (rgb - Vec3::splat(luma)) * CAVE_OUTSIDE_RULE_SATURATION;
        let tone = desaturated * CAVE_OUTSIDE_RULE_SHADE;
        let [toned, faded, flagged, unflagged] =
            std::array::from_fn(|i| Vec3::from_slice(&actual[index * RESULTS_PER_COLOR + i]));
        assert!((toned - tone).abs().max_element() < TOLERANCE, "{rgb}: tone {toned}, the rule's {tone}");
        assert!((toned.dot(REC_709_LUMA_WEIGHTS) - CAVE_OUTSIDE_RULE_SHADE * luma).abs() < TOLERANCE, "{rgb}");
        assert!((faded - desaturated).abs().max_element() < TOLERANCE, "{rgb}: light colour {faded}");
        assert!((faded.dot(REC_709_LUMA_WEIGHTS) - luma).abs() < TOLERANCE, "{rgb}: the lights keep their luminance");
        assert!((flagged - tone).abs().max_element() < TOLERANCE, "{rgb}: a static outside the cave");
        assert!((unflagged - rgb).abs().max_element() < TOLERANCE, "{rgb}: every other bit leaves a static alone");
    }
}

/// Runs `main` of the WESL compute shader `source`, which imports art/depth.wesl, over `inputs` (binding 0, one
/// invocation each) and reads `results` vec4s back (binding 1).
fn run_depth_compute(source: String, inputs: &[[f32; 4]], results: usize) -> Vec<[f32; 4]> {
    bevy::tasks::block_on(async {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = instance.request_adapter(&wgpu::RequestAdapterOptions::default()).await.unwrap();
        let (device, queue) = adapter.request_device(&wgpu::DeviceDescriptor::default()).await.unwrap();
        let mut shaders = ShaderCache::<String, ()>::new((), |_, source, _| {
            let ShaderCacheSource::Wgsl(wgsl) = source else {
                return Err(ShaderCacheError::CreateShaderModule("expected WGSL".into()));
            };
            Ok(wgsl)
        });
        let id = |value| AssetId::<Shader>::Uuid { uuid: Uuid::from_u128(value) };
        shaders.set_shader(id(1), Shader::from_wesl(DEPTH_WESL, "shaders/world/art/depth.wesl"));
        shaders.set_shader(id(0), Shader::from_wesl(source, "shaders/test/art_depth_compute.wesl"));
        let wgsl = shaders.get(0, id(0), &[]).unwrap();
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("art depth compute"), source: wgpu::ShaderSource::Wgsl(wgsl.as_str().into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: None, layout: None, module: &module, entry_point: Some("main"),
            compilation_options: Default::default(), cache: None,
        });
        let input = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None, contents: bytemuck::cast_slice(inputs), usage: wgpu::BufferUsages::STORAGE,
        });
        let bytes = (results * std::mem::size_of::<[f32; 4]>()) as u64;
        let output = device.create_buffer(&wgpu::BufferDescriptor {
            label: None, size: bytes, mapped_at_creation: false,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        });
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: None, size: bytes, mapped_at_creation: false,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None, layout: &pipeline.get_bind_group_layout(0), entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: input.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: output.as_entire_binding() },
            ],
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(inputs.len() as u32, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&output, 0, &readback, 0, bytes);
        queue.submit([encoder.finish()]);
        let (sender, receiver) = std::sync::mpsc::channel();
        readback.slice(..).map_async(wgpu::MapMode::Read, move |value| sender.send(value).unwrap());
        device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(std::time::Duration::from_secs(20)) }).unwrap();
        receiver.recv().unwrap().unwrap();
        let mapped = readback.slice(..).get_mapped_range().unwrap();
        bytemuck::cast_slice::<u8, [f32; 4]>(&mapped).to_vec()
    })
}
