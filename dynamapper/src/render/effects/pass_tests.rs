//! The pass itself, drawn without a window, against the simulator's rasterizer. The effects are those of the installed
//! package. Set `UDD_PACKAGE_DIR` to the directory containing `effects_ec.uddp` and run
//! `cargo test -p dynamapper pass_tests:: -- --ignored --nocapture`.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bevy::app::PluginsState;
use bevy::camera::{
    Camera3dDepthLoadOp, CameraMainTextureUsages, ImageRenderTarget, RenderTarget, ScalingMode,
};
use bevy::prelude::*;
use bevy::render::error_handler::RenderErrorHandler;
use bevy::render::gpu_readback::{Readback, ReadbackComplete};
use bevy::render::pipelined_rendering::PipelinedRenderingPlugin;
use bevy::render::render_resource::TextureUsages;
use bevy::render::renderer::{RenderDevice, RenderQueue};
use bevy::render::settings::{RenderCreation, WgpuFeatures, WgpuSettings};
use bevy::render::storage::ShaderBuffer;
use bevy::render::{RenderApp, RenderPlugin};
use bevy::tasks::tick_global_task_pools_on_main_thread;
use effect_player::flatten::{EFFECT_UNIT_WORLD_Y, EffectBlend, EffectOutput, EffectRun, EffectState};
use effect_player::flatten::{EffectVertex, FlatFrame, MAX_EFFECT_STAGES, StageRole};
use effect_player::test_pictures::{
    PICTURE_BACKGROUND, PICTURE_SIDE_PX, client_view, difference, for_each_picture, layer_textures, picture_in_8_bits,
    view_of,
};
use effect_player::textures::{TextureLayers, TextureWord};
use particle_sim::raster::RasterTexture;
use udd_assets::EffectsEcPackage;
use udd_assets::effects_ec::EFFECTS_EC_PACKAGE_FILE_NAME;
use udd_assets::map_metadata::MapZBounds;

use super::frame::{EffectCopy, EffectDraw, EffectFrame};
use super::pass::{EffectsDrawReady, EffectsPassPlugin};
use super::tests::TEST_FOCUS;
use super::textures::EffectTextures;
use crate::render::early_depth_test::tests::{assets_folder, windowless_plugins};
use crate::render::statics::static_batches::STATIC_FLAG_CAVE_OUTSIDE;
use crate::render::terrain::mesh_material::{SCENE_FRAME_BUFFER, SceneFrame};
use crate::render::view::camera::{
    ORTHO_SIZE_FACTOR, ORTHO_WIDTH_SCALE_FACTOR, PlayerCamera, orthographic_depth_range,
};
use crate::render::world_draw_hold::ExtractedWorldDrawHold;
use crate::util_lib::wesl_source::wesl_f32_const;

const PACKAGE_DIR_ENV: &str = "UDD_PACKAGE_DIR";
/// The ground lies so far below the effects that none sinks into it.
const GROUND_WORLD_Y: f32 = -1000.0;
/// A frame shows many pictures at once: its side in pictures, and in pixels.
const FRAME_SIDE_PICTURES: usize = 16;
const FRAME_SIDE_PX: usize = FRAME_SIDE_PICTURES * PICTURE_SIDE_PX;
const PICTURES_PER_FRAME: usize = FRAME_SIDE_PICTURES * FRAME_SIDE_PICTURES;
/// The frame's alpha before the effects, which none may change.
const FRAME_ALPHA: f32 = 0.5;
/// The parts of a pixel that the vertex shader rounds positions to (projection.wesl `SCREEN_SNAP_SUBPIXELS`).
const SUBPIXELS: f32 = 64.0;
const FAR_DEPTH: f32 = 0.0;
const NEAR_DEPTH: f32 = 1.0;
const TIME_LIMIT: Duration = Duration::from_secs(60);

type Pixels = Vec<[f32; 4]>;

/// An app with a camera like the world's and the pass, which draws into an image.
struct Headless {
    app: App,
    target: Handle<Image>,
    package: EffectsEcPackage,
    textures: TextureLayers,
    /// What the simulator's rasterizer samples.
    layers: HashMap<String, RasterTexture>,
    /// `EffectCopy::flags` of everything drawn.
    copy_flags: u32,
}

impl Headless {
    /// The world is empty; its depth is `depth` everywhere.
    fn new(msaa: Msaa, depth: f32) -> Self {
        Self::without_features(WgpuFeatures::empty(), msaa, depth)
    }

    /// On a GPU that lacks the features `lacking`.
    fn without_features(lacking: WgpuFeatures, msaa: Msaa, depth: f32) -> Self {
        let package_dir = std::env::var_os(PACKAGE_DIR_ENV)
            .filter(|dir| !dir.is_empty())
            .expect("set UDD_PACKAGE_DIR to the directory containing effects_ec.uddp");
        let package_path = PathBuf::from(package_dir).join(EFFECTS_EC_PACKAGE_FILE_NAME);
        let package = EffectsEcPackage::load(&package_path)
            .unwrap_or_else(|error| panic!("cannot load {}: {error}", package_path.display()));

        let mut app = App::new();
        let settings = WgpuSettings { disabled_features: Some(lacking), ..default() };
        let render = RenderPlugin {
            render_creation: RenderCreation::Automatic(Box::new(settings)),
            synchronous_pipeline_compilation: true,
            ..default()
        };
        app.add_plugins(windowless_plugins(&assets_folder(), render).disable::<PipelinedRenderingPlugin>())
            .add_plugins(EffectsPassPlugin { registered_by: "test" })
            // Bevy only logs an error of the GPU's, and stops drawing.
            .insert_resource(RenderErrorHandler(|error, _, _| panic!("{}", error.description)));
        app.sub_app_mut(RenderApp).init_resource::<ExtractedWorldDrawHold>();
        while app.plugins_state() == PluginsState::Adding {
            tick_global_task_pools_on_main_thread();
        }
        app.finish();
        app.cleanup();

        let (textures, uploads) = TextureLayers::load(&package).unwrap();
        let layers = layer_textures(&package, &textures, &uploads);
        let world = app.world_mut();
        let (device, queue) = (world.resource::<RenderDevice>(), world.resource::<RenderQueue>());
        assert!(!device.features().intersects(lacking));
        let arrays = EffectTextures::upload(device, queue, &textures, &uploads);
        world.insert_resource(arrays);
        let scene_frame = ShaderBuffer::from(vec![SceneFrame::default()]);
        world.resource_mut::<Assets<ShaderBuffer>>().insert(&SCENE_FRAME_BUFFER, scene_frame).unwrap();

        let side = FRAME_SIDE_PX as u32;
        let mut image = Image::new_target_texture(side, side, super::pass::FRAME_FORMAT, None);
        image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
        let target = world.resource_mut::<Assets<Image>>().add(image);
        let [red, green, blue, _] = PICTURE_BACKGROUND;
        let width = side as f32 / ORTHO_SIZE_FACTOR;
        let height = width / ORTHO_WIDTH_SCALE_FACTOR;
        let (near, far) = orthographic_depth_range(height, MapZBounds::CLIENT_FILES);
        world.spawn((
            Camera3d {
                depth_load_op: Camera3dDepthLoadOp::Clear(depth),
                depth_texture_usages: (TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING).into(),
            },
            Camera { clear_color: Color::srgba(red, green, blue, FRAME_ALPHA).into(), ..default() },
            CameraMainTextureUsages::default().with(TextureUsages::COPY_DST),
            RenderTarget::Image(ImageRenderTarget::from(target.clone())),
            Projection::Orthographic(OrthographicProjection {
                scaling_mode: ScalingMode::Fixed { width, height },
                near,
                far,
                ..OrthographicProjection::default_3d()
            }),
            Transform::from_translation(TEST_FOCUS + PlayerCamera::BASE_OFFSET_FROM_PLAYER)
                .looking_at(TEST_FOCUS, Vec3::Y),
            msaa,
        ));
        Self { app, target, package, textures, layers, copy_flags: 0 }
    }

    /// The frame that shows `flats`, one in each picture of the frame, as rows of 8-bit values. Only the pixels of
    /// `area` are the pass's to change.
    fn draw(&mut self, flats: &[FlatFrame], area: URect) -> Vec<[u8; 4]> {
        assert!(flats.len() <= PICTURES_PER_FRAME);
        let start = Instant::now();
        while !self.app.world().resource::<EffectsDrawReady>().get() {
            assert!(start.elapsed() < TIME_LIMIT, "the pipelines do not compile");
            self.app.update();
        }
        let read = Arc::new(Mutex::new(None));
        let on_read = read.clone();
        let world = self.app.world_mut();
        let mut readback = world.spawn(Readback::texture(self.target.clone()));
        let readback = readback.observe(move |event: On<ReadbackComplete>| {
            on_read.lock().unwrap().get_or_insert_with(|| event.data.clone());
        }).id();
        loop {
            fill(&mut self.app.world_mut().resource_mut::<EffectFrame>(), flats, self.copy_flags, area);
            self.app.update();
            if let Some(bytes) = read.lock().unwrap().take() {
                self.app.world_mut().despawn(readback);
                return bytes.as_chunks::<4>().0.to_vec();
            }
            assert!(start.elapsed() < TIME_LIMIT, "the frame does not come back");
        }
    }

    /// The pictures of `flats` as the pass draws them.
    fn pictures(&mut self, flats: &[FlatFrame]) -> Vec<Pixels> {
        let frame = self.draw(flats, whole_frame());
        let alpha = (FRAME_ALPHA * 255.0).round() as u8;
        assert!(frame.iter().all(|pixel| pixel[3] == alpha), "the pass changed the frame's alpha");
        let in_picture = |corner: UVec2| {
            let rows = frame.chunks_exact(FRAME_SIDE_PX).skip(corner.y as usize).take(PICTURE_SIDE_PX);
            let pixels = rows.flat_map(|row| &row[corner.x as usize..][..PICTURE_SIDE_PX]);
            pixels.map(|pixel| pixel.map(|value| f32::from(value) / 255.0)).collect()
        };
        (0..flats.len()).map(|index| in_picture(picture_corner(index))).collect()
    }

    /// The picture of `flat` as the simulator's rasterizer draws it, at the size and place that the pass does.
    fn expected(&self, flat: &FlatFrame) -> Pixels {
        let view = client_view([0.0, 0.0], ORTHO_SIZE_FACTOR);
        picture_in_8_bits(flat, &view, &|name| self.layers.get(name))
    }

    /// Every variant of the package at a few ages, in the middle of its picture and as large as fits.
    fn package_pictures(&self) -> Vec<(String, FlatFrame)> {
        let mut pictures = Vec::new();
        for_each_picture(&self.package, &self.textures, |name, _, flat, span| {
            let view = view_of(span.bounds);
            let center = Vec2::from(span.bounds.min).midpoint(Vec2::from(span.bounds.max));
            pictures.push((name, placed(flat, center, view.pixels_per_unit)));
        });
        pictures
    }

    fn word(&self, texture: u32) -> TextureWord {
        self.textures.word(self.package.texture_name(texture)).unwrap()
    }
}

fn whole_frame() -> URect {
    URect::new(0, 0, FRAME_SIDE_PX as u32, FRAME_SIDE_PX as u32)
}

/// The pixel at the top left of a picture in the frame.
fn picture_corner(index: usize) -> UVec2 {
    UVec2::new((index % FRAME_SIDE_PICTURES) as u32, (index / FRAME_SIDE_PICTURES) as u32) * PICTURE_SIDE_PX as u32
}

/// Puts each of `flats` in the middle of its picture, a copy with the flags `copy_flags`.
fn fill(frame: &mut EffectFrame, flats: &[FlatFrame], copy_flags: u32, area: URect) {
    let right = PlayerCamera::BASE_OFFSET_FROM_PLAYER.cross(Vec3::NEG_Y).normalize();
    frame.clear();
    frame.area = Some(area);
    for (index, flat) in flats.iter().enumerate() {
        let [vertex_base, index_base, state_base] =
            [frame.flat.vertices.len(), frame.flat.indices.len(), frame.flat.states.len()].map(|len| len as u32);
        let vertices = flat.vertices.iter().map(|vertex| EffectVertex { state: vertex.state + state_base, ..*vertex });
        frame.flat.vertices.extend(vertices);
        frame.flat.indices.extend(flat.indices.iter().map(|index| index + vertex_base));
        frame.flat.states.extend_from_slice(&flat.states);
        let middle = picture_corner(index).as_vec2() + (PICTURE_SIDE_PX as f32 - FRAME_SIDE_PX as f32) / 2.0;
        let anchor = TEST_FOCUS + right * (middle.x / ORTHO_SIZE_FACTOR)
            - Vec3::Y * (middle.y / ORTHO_SIZE_FACTOR * EFFECT_UNIT_WORLD_Y);
        let copy = EffectCopy {
            anchor: anchor.to_array(),
            flags: copy_flags,
            place: [anchor.x, anchor.z, 0.0, GROUND_WORLD_Y],
            ceiling: [0.0; 2],
            cave_lift_z: 0.0,
        };
        frame.copies.push(copy);
        let index = index as u32;
        frame.draws.extend(flat.runs.iter().map(|EffectRun { blend, indices }| EffectDraw {
            blend: copy.blend(*blend),
            indices: indices.start + index_base..indices.end + index_base,
            copies: index..index + 1,
        }));
    }
}

/// `flat` moved so that `center` is its anchor, and drawn larger so that the camera of the test, whose unit is
/// `ORTHO_SIZE_FACTOR` pixels, shows it with `pixels_per_unit`. The corners are where the vertex shader puts them.
fn placed(flat: &FlatFrame, center: Vec2, pixels_per_unit: f32) -> FlatFrame {
    let heights = Vec2::new(1.0, EFFECT_UNIT_WORLD_Y);
    let place = |position: [f32; 2]| {
        let pixels = (Vec2::from(position) - center) / heights * pixels_per_unit;
        ((pixels * SUBPIXELS).round() / SUBPIXELS / ORTHO_SIZE_FACTOR * heights).to_array()
    };
    let mut placed = FlatFrame::default();
    let vertices = flat.vertices.iter().map(|vertex| EffectVertex { position: place(vertex.position), ..*vertex });
    placed.vertices.extend(vertices);
    placed.indices.extend_from_slice(&flat.indices);
    placed.states.extend_from_slice(&flat.states);
    placed.runs.extend_from_slice(&flat.runs);
    placed
}

/// Draws `cases` both ways, and lists the pictures that have more than `pixels_off` pixels with a difference.
fn assert_drawn_alike(headless: &mut Headless, cases: &[(String, FlatFrame)], pixels_off: usize) {
    /// The largest difference of a channel that counts as none, two steps of 8 bits: the GPU filters textures with
    /// fewer digits.
    const TOLERANCE: f32 = 2.5 / 255.0;

    let (mut different, mut all_off) = (Vec::new(), 0);
    for batch in cases.chunks(PICTURES_PER_FRAME) {
        let flats: Vec<FlatFrame> = batch.iter().map(|(_, flat)| placed(flat, Vec2::ZERO, ORTHO_SIZE_FACTOR)).collect();
        let actual = headless.pictures(&flats);
        for (((name, _), flat), actual) in batch.iter().zip(&flats).zip(&actual) {
            let expected = headless.expected(flat);
            let (off, worst) = difference(&expected, actual, TOLERANCE);
            all_off += off;
            if off > pixels_off {
                different.push(format!("{name}: {off} pixels off, by up to {:.0}", worst * 255.0));
            }
        }
    }
    println!("{} pictures, {all_off} pixels off", cases.len());
    assert!(different.is_empty(), "{} differ:\n{}", different.len(), different.join("\n"));
}

/// Every variant of the package, at a few ages.
#[test]
#[ignore = "requires a Vulkan adapter and UDD_PACKAGE_DIR with effects_ec.uddp"]
fn the_pass_draws_as_the_rasterizer() {
    // An edge that runs through the middle of a pixel can cover it in one picture alone, and where dozens of triangles
    // lie over each other the last digits of a texel add up.
    const PIXELS_OFF: usize = 24;

    let mut headless = Headless::new(Msaa::Off, FAR_DEPTH);
    let cases = headless.package_pictures();
    assert_drawn_alike(&mut headless, &cases, PIXELS_OFF);
}

/// A GPU that cannot take the first copy of a draw from a buffer gets every draw as a command of its own.
#[test]
#[ignore = "requires a Vulkan adapter and UDD_PACKAGE_DIR with effects_ec.uddp"]
fn draws_that_are_commands_of_their_own_make_the_same_frame() {
    let lacking = WgpuFeatures::INDIRECT_FIRST_INSTANCE;
    let mut together = Headless::new(Msaa::Off, FAR_DEPTH);
    let mut one_by_one = Headless::without_features(lacking, Msaa::Off, FAR_DEPTH);
    let cases = together.package_pictures();
    let step = cases.len().div_ceil(PICTURES_PER_FRAME);
    let flats: Vec<FlatFrame> = cases.into_iter().step_by(step).map(|(_, flat)| flat).collect();
    let frame = together.draw(&flats, whole_frame());
    let (background, _) = background_and_square();
    assert!(frame.iter().any(|&pixel| pixel != background));
    assert!(frame == one_by_one.draw(&flats, whole_frame()), "the frames differ");
}

/// A square of `PICTURE_SIDE_PX` pixels less a margin, with the texture `word` from `uv.min` to `uv.max`.
fn textured_square(word: TextureWord, uv: Rect) -> FlatFrame {
    const HALF_SIDE_PX: f32 = 50.0;
    let mut flat = FlatFrame::default();
    let half_side = Vec2::new(1.0, EFFECT_UNIT_WORLD_Y) * HALF_SIDE_PX / ORTHO_SIZE_FACTOR;
    let corners = [Vec2::ZERO, Vec2::X, Vec2::ONE, Vec2::Y];
    flat.vertices.extend(corners.map(|corner| EffectVertex {
        position: ((corner * 2.0 - 1.0) * half_side).into(),
        rows_nearer: 0.0,
        state: 0,
        uvs: [(uv.min + corner * uv.size()).into(); MAX_EFFECT_STAGES],
        color: [1.0; 4],
    }));
    flat.indices.extend([0, 1, 2, 0, 2, 3]);
    flat.states.push(EffectState::new(EffectOutput::Opaque, false, [(StageRole::Base, word)].into_iter()));
    flat.runs.push(EffectRun { blend: EffectBlend::Over, indices: 0..6 });
    flat
}

/// A texture of every shape in every array, repeated and clamped along each axis, magnified over its edges and shrunk.
/// The frame is multisampled, so its depth is.
#[test]
#[ignore = "requires a Vulkan adapter and UDD_PACKAGE_DIR with effects_ec.uddp"]
fn textures_repeat_and_clamp_as_in_the_rasterizer() {
    const RANGES: [(f32, f32); 5] = [(-0.1, 0.1), (0.9, 1.1), (-0.6, 1.6), (-3.1, 4.3), (1.7, -0.7)];

    let mut headless = Headless::new(Msaa::Sample4, FAR_DEPTH);
    let mut shapes = HashSet::new();
    let mut cases = Vec::new();
    for texture in 0..headless.package.textures().len() as u32 {
        let word = headless.word(texture);
        let place = word.place().unwrap();
        if !shapes.insert((place.class, place.repeats_log2)) {
            continue;
        }
        for (clamp_s, clamp_t) in [(false, false), (true, false), (false, true), (true, true)] {
            for (from, to) in RANGES {
                let name = headless.package.texture_name(texture);
                let square = textured_square(word.addressed(clamp_s, clamp_t), Rect {
                    min: Vec2::splat(from),
                    max: Vec2::splat(to),
                });
                cases.push((format!("{name} {place:?}, clamped {clamp_s} {clamp_t}, {from} to {to}"), square));
            }
        }
    }
    assert_drawn_alike(&mut headless, &cases, 0);
}

/// The background as the frame holds it, and a square that covers a picture's middle.
fn background_and_square() -> ([u8; 4], FlatFrame) {
    let [red, green, blue, _] = PICTURE_BACKGROUND;
    let background = [red, green, blue, FRAME_ALPHA].map(|value| (value * 255.0).round() as u8);
    (background, textured_square(TextureWord::WHITE, Rect::new(0.0, 0.0, 1.0, 1.0)))
}

/// What the frame shows nearer than the effects hides them.
#[test]
#[ignore = "requires a Vulkan adapter and UDD_PACKAGE_DIR with effects_ec.uddp"]
fn a_nearer_depth_hides_the_effects() {
    let (background, square) = background_and_square();
    for msaa in [Msaa::Off, Msaa::Sample4] {
        let shown = |depth| {
            let frame = Headless::new(msaa, depth).draw(std::slice::from_ref(&square), whole_frame());
            frame.iter().filter(|&&pixel| pixel != background).count()
        };
        assert_eq!(shown(NEAR_DEPTH), 0, "{msaa:?}");
        assert!(shown(FAR_DEPTH) > 0, "{msaa:?}");
    }
}

/// The pass leaves the frame outside the area of its effects as it is.
#[test]
#[ignore = "requires a Vulkan adapter and UDD_PACKAGE_DIR with effects_ec.uddp"]
fn only_the_area_of_the_effects_changes() {
    let (background, square) = background_and_square();
    let copy = |_| placed(&square, Vec2::ZERO, ORTHO_SIZE_FACTOR);
    let squares: Vec<FlatFrame> = (0..PICTURES_PER_FRAME).map(copy).collect();
    // Its sides run through squares.
    let area = URect::new(200, 330, 951, 1207);
    let frame = Headless::new(Msaa::Off, FAR_DEPTH).draw(&squares, area);
    let mut changed: Option<URect> = None;
    for (index, _) in frame.iter().enumerate().filter(|(_, pixel)| **pixel != background) {
        let pixel = UVec2::new((index % FRAME_SIDE_PX) as u32, (index / FRAME_SIDE_PX) as u32);
        let pixel = URect::from_corners(pixel, pixel + 1);
        changed = Some(changed.map_or(pixel, |changed| changed.union(pixel)));
    }
    assert_eq!(changed, Some(area));
}

/// Outside the player's cave what covers the ground takes the tone of the statics there, and light, which only adds to
/// the ground, never shows brighter than white does in that tone, however many layers of it lie on a pixel.
#[test]
#[ignore = "requires a Vulkan adapter and UDD_PACKAGE_DIR with effects_ec.uddp"]
fn no_effect_outside_the_cave_is_brighter_than_its_tone() {
    const DEPTH_WESL: &str = include_str!("../../../assets/shaders/world/art/depth.wesl");
    const GREY: f32 = 0.6;
    const ALPHA: f32 = 0.7;
    const FLAME: [f32; 4] = [1.0, 0.5, 0.1, ALPHA];
    const LAYERS: [u32; 3] = [1, 4, 16];
    /// Each layer is rounded to 8 bits, and the bright ones round alike.
    const TOLERANCE: f32 = 2.5 / 255.0;

    let shade = wesl_f32_const(DEPTH_WESL, "CAVE_OUTSIDE_SHADE");
    // The tone takes nothing but brightness from a grey.
    let toned_grey = |value: f32| {
        let linear = Color::srgb(value, value, value).to_linear().red * shade;
        Color::linear_rgb(linear, linear, linear).to_srgba().red
    };
    let layers = |blend: EffectBlend, output: EffectOutput, color: [f32; 4], count: u32| {
        let mut flat = textured_square(TextureWord::WHITE, Rect::new(0.0, 0.0, 1.0, 1.0));
        flat.vertices.iter_mut().for_each(|vertex| vertex.color = color);
        flat.states[0] = EffectState::new(output, false, [(StageRole::Base, TextureWord::WHITE)].into_iter());
        flat.indices = flat.indices.repeat(count as usize);
        flat.runs[0] = EffectRun { blend, indices: 0..flat.indices.len() as u32 };
        flat
    };
    let mut inside = Headless::new(Msaa::Off, FAR_DEPTH);
    let mut outside = Headless::new(Msaa::Off, FAR_DEPTH);
    outside.copy_flags = STATIC_FLAG_CAVE_OUTSIDE;
    // The pixel in the middle of the picture.
    let shown = |headless: &mut Headless, flat: FlatFrame| {
        headless.pictures(&[flat])[0][PICTURE_SIDE_PX * PICTURE_SIDE_PX / 2 + PICTURE_SIDE_PX / 2]
    };
    let grey = [GREY, GREY, GREY, ALPHA];

    let [ground, ..] = PICTURE_BACKGROUND;
    let covered = [
        (EffectOutput::Opaque, toned_grey(GREY)),
        (EffectOutput::ColorByAlphaOver, toned_grey(GREY) * ALPHA + ground * (1.0 - ALPHA)),
    ];
    for (output, expected) in covered {
        let [red, ..] = shown(&mut outside, layers(EffectBlend::Over, output, grey, 1));
        assert!((red - expected).abs() < TOLERANCE, "{output:?}: {red} instead of {expected}");
    }

    let light = [
        (EffectBlend::Over, EffectOutput::Color),
        (EffectBlend::Over, EffectOutput::ColorByAlpha),
        (EffectBlend::Over, EffectOutput::ColorSquared),
        (EffectBlend::Over, EffectOutput::ColorSquaredOver),
        (EffectBlend::Screen, EffectOutput::Factor),
    ];
    for (blend, output) in light {
        for count in LAYERS {
            let case = format!("{count} layers of {blend:?}, {output:?}");
            let [red, green, blue, _] = shown(&mut outside, layers(blend, output, FLAME, count));
            assert!(red.max(green).max(blue) < toned_grey(1.0) + TOLERANCE, "{case}: {red} {green} {blue}");
            assert!(blue < red.min(green), "{case} has lost its colour: {red} {green} {blue}");
        }
        // And it is seen: enough of it is as bright as anything gets there.
        let [red, ..] = shown(&mut outside, layers(blend, output, [1.0; 4], LAYERS[2]));
        assert!((red - toned_grey(1.0)).abs() < TOLERANCE, "white {blend:?}, {output:?}: {red}");
    }

    // A factor of the ground, which has the tone already.
    let factor = || layers(EffectBlend::Multiply, EffectOutput::Factor, grey, 1);
    assert_eq!(shown(&mut inside, factor()), shown(&mut outside, factor()));
}
