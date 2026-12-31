//! The Classic form of a requested effect: the frames of its item, or the gumps of a lightning, as the Classic client
//! draws them. They are pixel art without half transparent pixels, hued here, blended as the request's render mode
//! says, and turned to the flight. The texels of the pictures in view go to the GPU anew each frame
//! (`EffectFrame::pictures`): few differ at a time, and none stays.

use std::array;
use std::hash::BuildHasher;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use bevy::ecs::system::SystemParam;
use bevy::platform::hash::FixedHasher;
use bevy::prelude::*;
use color_eyre::eyre;
use effect_player::flatten::{
    EffectBlend, EffectBox, EffectOutput, EffectRun, EffectState, EffectVertex, FlatSpan, MAX_EFFECT_STAGES, StageRole,
};
use udd_assets::tex_art_cc::{GREY_MASK_WORD_TEXELS, TexArtCcPackage, TexArtCcSlotRecord};
use udd_assets::{HuesPackage, TileMetaPackage};
use uocf::enhanced::hues::{EcHueTableRef, ShadowPaletteStats};
use uocf::enhanced::tileart::TaeFlag;

use super::frame::{EffectFrame, PictureId};
use crate::content::gumps::ClassicGumpSource;
use crate::content::{HuesPackageRes, TexArtCcPackageRes, TileMetaPackageRes};
use crate::prelude::*;
use crate::render::statics::static_placement::{CC_TILE_PIXEL_WIDTH, CC_WORLD_XZ_PER_PIXEL, CC_WORLD_Y_PER_PIXEL};
use crate::render::statics::static_source::{StaticVisualKind, classic_static_visual_kind};
use crate::settings::{ClientTextureSource, Settings};
use crate::world::effect_request::{EffectRequest, FrameClock, LIGHTNING_TICKS};

/// The pictures of a lightning.
const LIGHTNING_GUMPS: Range<u32> = 20_000..20_010;
/// How far above the near corner of its cell, where the frames of items stand, a lightning ends: at the far corner, as
/// in the client.
const LIGHTNING_FOOT_PX: f32 = CC_TILE_PIXEL_WIDTH;
/// The bits of the render mode that the client looks at.
const RENDER_MODE_MASK: u8 = 0b1111;
/// The least alpha of a texel that is drawn. The clients' pictures have no half transparent texels, but an upscaled
/// package may.
const OPAQUE_ALPHA: u8 = 128;
/// `EffectVertex::rows_nearer` of the pictures, more than one reaches below its anchor: the Classic client draws them
/// whole over the ground before them, so none of a picture fades into it (particle_effects.wesl `effect_ground_cover`).
const PICTURE_ROWS_NEARER: f32 = 1_000.0;
const RGBA_BYTES: usize = 4;

/// Where the pictures come from, and what orders and hues them.
#[derive(Clone, Default)]
pub(super) struct FrameSources {
    /// The tables that belong to the Classic art (`TileMetaPackageRes::for_art`).
    pub tilemeta: Option<Arc<TileMetaPackage>>,
    pub art: Option<Arc<TexArtCcPackage>>,
    pub hues: Option<Arc<HuesPackage>>,
    /// The package folder. The gumps are opened there for each lightning: `runtime_assets.load_gumps`, for the windows,
    /// is off by default.
    pub udd_path: PathBuf,
}

#[derive(SystemParam)]
pub(super) struct FrameSourcesParam<'w> {
    tilemeta: Option<Res<'w, TileMetaPackageRes>>,
    art: Option<Res<'w, TexArtCcPackageRes>>,
    hues: Option<Res<'w, HuesPackageRes>>,
    settings: Res<'w, Settings>,
}

impl FrameSourcesParam<'_> {
    pub fn get(&self) -> FrameSources {
        let tilemeta = self.tilemeta.as_ref().map(|tilemeta| tilemeta.for_art(Some(ClientTextureSource::Cc)));
        FrameSources {
            tilemeta: tilemeta.cloned(),
            art: self.art.as_ref().map(|art| art.0.clone()),
            hues: self.hues.as_ref().map(|hues| hues.0.clone()),
            udd_path: PathBuf::from(&self.settings.runtime_assets.udd_path),
        }
    }
}

/// The pictures of an effect, one after the other.
pub(super) struct EffectFrames {
    /// `None` for a frame without a picture.
    pictures: Vec<Option<Picture>>,
    clock: FrameClock,
    blending: PictureBlending,
    /// They are not turned to a flight.
    fixed_direction: bool,
}

/// A picture of the Classic client.
#[derive(Clone, Debug, PartialEq)]
struct Picture {
    id: PictureId,
    /// In texels, of which an upscaled package has several to each pixel of the client's.
    size: UVec2,
    /// The top row first: `EffectFrame::pictures`.
    texels: Vec<u32>,
    /// Where it stands, in the client's pixels, right and up from the near corner of a cell.
    place: Rect,
}

/// Where a picture is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum PicturePose {
    /// Around the near corner of a cell.
    Standing,
    /// With its middle on a flight that has this direction on screen, right and down, of length 1, or 0 for none.
    Flying(Vec2),
}

impl FrameSources {
    /// How the frames of `item` follow each other.
    pub fn clock(&self, item: u16) -> FrameClock {
        let item = u32::from(item);
        let record = self.tilemeta.as_ref().and_then(|tilemeta| tilemeta.item_animations().classic_animation(item));
        let tile = self.tilemeta.as_ref().and_then(|tilemeta| tilemeta.item_tile(item));
        FrameClock::new(record, tile.is_some_and(|tile| tile.flags & TaeFlag::PlayAnimOnce.bits() != 0))
    }

    /// The frames of `item` as `request` shows them.
    pub fn item_frames(&self, item: u16, request: &EffectRequest) -> EffectFrames {
        let animated = self.tilemeta.as_ref().and_then(|tilemeta| {
            let animations = tilemeta.item_animations();
            Some(animations.classic_frames(animations.classic_animation(item.into())?))
        });
        let still = [u32::from(item)];
        let pictures = animated.unwrap_or(&still).iter().map(|&frame| {
            self.item_picture(u16::try_from(frame).ok()?, request.frames_hue())
        });
        EffectFrames {
            pictures: pictures.collect(),
            clock: self.clock(item),
            blending: PictureBlending::of_mode(request.render_mode),
            fixed_direction: request.fixed_direction,
        }
    }

    /// The gumps of a lightning, a random one for each tick. The client draws them as they are, whatever hue and render
    /// mode a request has.
    pub fn lightning(&self, seed: u32) -> EffectFrames {
        let gumps = ClassicGumpSource::open(&self.udd_path)
            .inspect_err(|error| warn_of_picture("a lightning", error))
            .ok();
        let pictures = (0..LIGHTNING_TICKS).map(|tick| gump_picture(gumps.as_ref()?, lightning_gump(seed, tick)));
        EffectFrames {
            pictures: pictures.collect(),
            clock: FrameClock::LIGHTNING,
            blending: PictureBlending::of_mode(0),
            fixed_direction: true,
        }
    }

    /// The Classic art of `graphic` where a static of it stands (`resolve_static_billboard_bounds`).
    fn item_picture(&self, graphic: u16, hue: Option<u16>) -> Option<Picture> {
        let (art, tilemeta) = (self.art.as_ref()?, self.tilemeta.as_ref()?);
        let kind = classic_static_visual_kind(graphic, tilemeta.item_tile(graphic.into()));
        let StaticVisualKind::CcRegular { art_id, fallback_art_id } = kind else { return None };
        let slot = art.present_slot(art_id).or_else(|| art.present_slot(fallback_art_id))?;
        let mut rgba = art.get_pixel_data(slot.art_id)?;
        if let Some(table) = hue.and_then(|hue| self.hues.as_ref()?.hue_table(hue)) {
            let hueable = hueable_texels(art, slot);
            let hueable = hueable.inspect_err(|error| warn_of_picture(&format!("item {graphic}"), error)).ok()?;
            EcHueTableRef::Table(&table).apply(&mut rgba, &hueable, &ShadowPaletteStats::default());
        }
        let corner = Vec2::new(slot.draw_offset_x.into(), -f32::from(slot.draw_offset_y));
        let place = Rect::from_corners(corner, corner + Vec2::new(slot.logical_width(), slot.logical_height()));
        let id = PictureId::Item { graphic, hue };
        Some(Picture::new(id, UVec2::new(slot.width.into(), slot.height.into()), &rgba, place))
    }
}

fn gump_picture(gumps: &ClassicGumpSource, gump_id: u32) -> Option<Picture> {
    let decoded = gumps.decode(gump_id, &mut Vec::new());
    let gump = decoded.inspect_err(|error| warn_of_picture(&format!("gump {gump_id}"), error)).ok()?;
    let corner = Vec2::new(-((gump.logical_width / 2) as f32), LIGHTNING_FOOT_PX);
    let place = Rect::from_corners(corner, corner + UVec2::new(gump.logical_width, gump.logical_height).as_vec2());
    let size = UVec2::new(gump.physical_width, gump.physical_height);
    Some(Picture::new(PictureId::Gump(gump_id), size, &gump.canvas_rgba(), place))
}

fn lightning_gump(seed: u32, tick: u8) -> u32 {
    LIGHTNING_GUMPS.start + (FixedHasher.hash_one((seed, tick)) % LIGHTNING_GUMPS.len() as u64) as u32
}

fn warn_of_picture(picture: &str, error: &eyre::Report) {
    console_logger::one(LogSev::Warn, LogAbout::RenderWorldArt,
        &format!("An effect is drawn without the picture of {picture}: {error:#}"));
}

/// A byte for each texel of `slot`, not 0 for those that a hue recolours: the grey ones of an item whose tile data says
/// so, else all.
fn hueable_texels(art: &TexArtCcPackage, slot: &TexArtCcSlotRecord) -> eyre::Result<Vec<u8>> {
    let [width, height] = [slot.width, slot.height].map(usize::from);
    let Some(mask) = art.read_grey_mask(slot)? else { return Ok(vec![1; width * height]) };
    let row_words = mask.len() / height;
    let texel = |x: usize, y: usize| {
        let word = mask[y * row_words + x / GREY_MASK_WORD_TEXELS as usize];
        (word >> (x as u32 % GREY_MASK_WORD_TEXELS) & 1) as u8
    };
    Ok((0..height).flat_map(|y| (0..width).map(move |x| (x, y))).map(|(x, y)| texel(x, y)).collect())
}

impl Picture {
    fn new(id: PictureId, size: UVec2, rgba: &[u8], place: Rect) -> Self {
        let texel = |&[red, green, blue, alpha]: &[u8; RGBA_BYTES]| match alpha {
            OPAQUE_ALPHA.. => u32::from_le_bytes([red, green, blue, u8::MAX]),
            _ => 0,
        };
        Self { id, size, texels: rgba.as_chunks().0.iter().map(texel).collect(), place }
    }

    /// Its corners as `pose` has them, on the plane of upright art from the anchor of the effect: right and up, in
    /// world units; clockwise from the top left one.
    fn corners(&self, pose: PicturePose) -> [Vec2; 4] {
        let Rect { min, max } = self.place;
        let corners = [Vec2::new(min.x, max.y), max, Vec2::new(max.x, min.y), min];
        let placed = match pose {
            PicturePose::Standing => corners,
            // The client's pictures fly to the left. What is to the right in them points against the flight.
            PicturePose::Flying(direction) => {
                let right = Vec2::new(-direction.x, direction.y).normalize_or(Vec2::X);
                corners.map(|corner| right.rotate(corner - self.place.center()))
            }
        };
        placed.map(|corner| corner * Vec2::new(CC_WORLD_XZ_PER_PIXEL, CC_WORLD_Y_PER_PIXEL))
    }
}

/// How the render mode of a request blends the pictures of an effect with the frame.
#[derive(Clone, Copy, Debug, PartialEq)]
struct PictureBlending {
    blend: EffectBlend,
    output: EffectOutput,
    color: [f32; 4],
}

impl PictureBlending {
    /// With `s` the picture and `d` the frame. In the modes 3, 4 and 5 the client adds `d s` besides, which the
    /// blending of the GPU cannot do in one draw.
    fn of_mode(render_mode: u8) -> Self {
        const WHITE: [f32; 4] = [1.0; 4];
        const THIRD: f32 = 1.0 / 3.0;
        let (blend, output, color) = match render_mode & RENDER_MODE_MASK {
            // s
            0 => (EffectBlend::Over, EffectOutput::ColorByAlphaOver, WHITE),
            // d + s
            2 | 3 => (EffectBlend::Over, EffectOutput::ColorByAlpha, WHITE),
            // (d + s) / 2
            4 => (EffectBlend::Over, EffectOutput::ColorByAlphaOver, [1.0, 1.0, 1.0, 0.5]),
            // (d + s) / 4
            5 => (EffectBlend::Over, EffectOutput::ColorByAlphaOver, [THIRD, THIRD, THIRD, 0.75]),
            // d - s
            6 => (EffectBlend::ReverseSubtract, EffectOutput::ColorByAlpha, WHITE),
            // s - d
            7 => (EffectBlend::Subtract, EffectOutput::ColorByAlpha, WHITE),
            // d s
            _ => (EffectBlend::Multiply, EffectOutput::Factor, WHITE),
        };
        Self { blend, output, color }
    }
}

impl EffectFrames {
    /// Adds the picture that shows at `age` to `frame`, two triangles in a run of their own, unless `in_view` has none
    /// of the box they lie in.
    pub fn flatten(
        &self,
        age: Duration,
        pose: PicturePose,
        in_view: impl FnOnce(EffectBox) -> bool,
        frame: &mut EffectFrame,
    ) -> Option<FlatSpan> {
        const CORNER_UVS: [[f32; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        const QUAD_INDICES: [u32; 6] = [0, 1, 2, 0, 2, 3];

        let picture = self.pictures.get(self.clock.frame(age))?.as_ref()?;
        let pose = match pose {
            PicturePose::Flying(_) if self.fixed_direction => PicturePose::Flying(Vec2::ZERO),
            pose => pose,
        };
        let corners = picture.corners(pose);
        let bounds = EffectBox {
            min: corners.into_iter().reduce(Vec2::min)?.to_array(),
            max: corners.into_iter().reduce(Vec2::max)?.to_array(),
        };
        if !in_view(bounds) {
            return None;
        }

        let texture = frame.picture_word(picture.id, picture.size, &picture.texels);
        let PictureBlending { blend, output, color } = self.blending;
        let flat = &mut frame.flat;
        let (state, first_vertex) = (flat.states.len() as u32, flat.vertices.len() as u32);
        let (first_index, first_run) = (flat.indices.len() as u32, flat.runs.len());
        flat.states.push(EffectState::new(output, true, [(StageRole::Base, texture)].into_iter()));
        flat.vertices.extend(corners.iter().zip(CORNER_UVS).map(|(corner, uv)| EffectVertex {
            position: corner.to_array(),
            rows_nearer: PICTURE_ROWS_NEARER,
            state,
            uvs: array::from_fn::<_, MAX_EFFECT_STAGES, _>(|_| uv),
            color,
        }));
        flat.indices.extend(QUAD_INDICES.map(|corner| first_vertex + corner));
        flat.runs.push(EffectRun { blend, indices: first_index..flat.indices.len() as u32 });
        // The farthest part of its effect: its particles are drawn over it.
        Some(FlatSpan { runs: first_run..flat.runs.len(), bounds, depth: f32::INFINITY })
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::time::Instant;

    use effect_player::textures::TextureWord;

    use super::super::pass::tests::blended;
    use super::*;
    use crate::render::statics::static_placement::resolve_static_billboard_bounds;
    use crate::util_lib::wesl_compute::run_wesl_compute;
    use crate::world::effect_request::{EFFECT_TICK, EffectEnd};

    const RED: [u8; 4] = [200, 30, 10, 255];
    const CLEAR: [u8; 4] = [9, 9, 9, 0];
    const FLAME_STRIKE: u16 = 0x3709;

    /// A picture of 3 x 2 texels, and how the item of such a picture is placed.
    fn picture() -> Picture {
        let rgba = [CLEAR, RED, RED, RED, CLEAR, CLEAR];
        Picture::new(PictureId::Gump(1), UVec2::new(3, 2), rgba.as_flattened(), Rect::new(-1.0, 0.0, 2.0, 2.0))
    }

    fn frames(pictures: Vec<Option<Picture>>, render_mode: u8) -> EffectFrames {
        let blending = PictureBlending::of_mode(render_mode);
        EffectFrames { pictures, clock: FrameClock::LIGHTNING, blending, fixed_direction: false }
    }

    /// The frames of an item that does not animate.
    pub fn one_picture() -> EffectFrames {
        EffectFrames { clock: FrameClock::new(None, false), ..frames(vec![Some(picture())], 0) }
    }

    /// Where the middle of the picture's edge between two corners lies, in pixels right and up.
    fn edge_px(corners: [Vec2; 4], [a, b]: [usize; 2]) -> Vec2 {
        corners[a].midpoint(corners[b]) / Vec2::new(CC_WORLD_XZ_PER_PIXEL, CC_WORLD_Y_PER_PIXEL)
    }

    #[test]
    fn a_standing_picture_is_where_a_static_of_its_item_is() {
        let offset = [-22_i16, 7];
        let size = Vec2::new(45.0, 80.0);
        let corner = Vec2::new(offset[0].into(), -f32::from(offset[1]));
        let place = Rect::from_corners(corner, corner + size);
        let picture = Picture { place, ..picture() };
        let bounds = resolve_static_billboard_bounds(1.0, offset[0], offset[1], size.x, size.y);
        let [top_left, _, bottom_right, _] = picture.corners(PicturePose::Standing);
        for (actual, expected) in [
            (top_left, Vec2::new(bounds.local_min_x, bounds.local_max_y)),
            (bottom_right, Vec2::new(bounds.local_max_x, bounds.local_min_y)),
        ] {
            assert!(actual.distance(expected) < 1e-5, "{actual} instead of {expected}");
        }
    }

    /// The left edge of the picture goes ahead, its middle is on the flight, and it is turned, not mirrored.
    #[test]
    fn a_flight_turns_its_pictures_to_its_direction() {
        const DIRECTIONS: u32 = 8;
        const TOP_RIGHT: [usize; 2] = [0, 1];
        const LEFT: [usize; 2] = [0, 3];
        let picture = Picture { place: Rect::new(-25.0, 0.0, 25.0, 20.0), ..picture() };
        for step in 0..DIRECTIONS {
            let direction = Vec2::from_angle(step as f32 / DIRECTIONS as f32 * std::f32::consts::TAU);
            let corners = picture.corners(PicturePose::Flying(direction));
            // Up instead of down.
            let ahead = Vec2::new(direction.x, -direction.y);
            assert!(edge_px(corners, LEFT).distance(ahead * 25.0) < 1e-3, "{direction}");
            assert!(edge_px(corners, TOP_RIGHT).distance(-ahead.perp() * 10.0) < 1e-3, "{direction}");
            assert!(corners.into_iter().sum::<Vec2>().length() < 1e-5, "{direction}");
        }
        let unturned = picture.corners(PicturePose::Flying(Vec2::NEG_X));
        assert_eq!(picture.corners(PicturePose::Flying(Vec2::ZERO)), unturned);

        let shown = |fixed_direction| {
            let frames = EffectFrames { fixed_direction, ..frames(vec![Some(picture.clone())], 0) };
            let mut frame = EffectFrame::default();
            frames.flatten(Duration::ZERO, PicturePose::Flying(Vec2::Y), |_| true, &mut frame).unwrap();
            frame.flat.vertices.iter().map(|vertex| Vec2::from(vertex.position)).collect::<Vec<_>>()
        };
        assert_eq!(shown(true), unturned);
        assert_ne!(shown(false), unturned);
    }

    /// Each picture in the frame is a word of its size and its texels, which its state names.
    #[test]
    fn a_frame_holds_the_pictures_that_show() {
        let small = Picture::new(PictureId::Gump(2), UVec2::ONE, &RED, Rect::new(0.0, 0.0, 1.0, 1.0));
        let frames = frames(vec![Some(picture()), None, Some(small)], 2);
        let mut frame = EffectFrame::default();
        let mut flatten = |ticks| frames.flatten(EFFECT_TICK * ticks, PicturePose::Standing, |_| true, &mut frame);
        let spans = [flatten(0), flatten(1), flatten(2), flatten(5)].map(|span| span.map(|span| span.runs));
        assert_eq!(spans, [Some(0..1), None, Some(1..2), None], "a tick each, and none past the last");

        let red = u32::from_le_bytes(RED);
        let sizes = [3 | 2 << 16, 1 | 1 << 16];
        assert_eq!(frame.pictures, [sizes[0], 0, red, red, red, 0, 0, sizes[1], red]);
        let words: Vec<TextureWord> = frame.flat.states.iter().map(|state| state.stages[0]).collect();
        assert_eq!(words, [0, 7].map(TextureWord::picture));
        assert_eq!(frame.flat.runs.iter().map(|run| run.indices.clone()).collect::<Vec<_>>(), [0..6, 6..12]);
        let states: Vec<u32> = frame.flat.vertices.iter().map(|vertex| vertex.state).collect();
        assert_eq!(states, [0, 0, 0, 0, 1, 1, 1, 1]);
        let last = frame.flat.indices[6..].iter().map(|&index| frame.flat.vertices[index as usize]);
        let highest = last.map(|EffectVertex { position, .. }| position[1]).fold(0.0, f32::max);
        assert_eq!(highest, CC_WORLD_Y_PER_PIXEL, "the triangles are the second picture's");
    }

    /// Two effects that show the same picture share its texels, and one out of view adds nothing.
    #[test]
    fn a_picture_is_copied_once_and_only_in_view() {
        let frames = one_picture();
        let mut frame = EffectFrame::default();
        let mut flatten = |in_view| frames.flatten(Duration::ZERO, PicturePose::Standing, |_| in_view, &mut frame);
        assert_eq!([false, true, true].map(|in_view| flatten(in_view).is_some()), [false, true, true]);
        assert_eq!(frame.pictures.len(), 1 + picture().texels.len());
        assert_eq!(frame.flat.runs.len(), 2);
        assert_eq!(frame.flat.states[0], frame.flat.states[1]);

        frame.clear();
        frames.flatten(Duration::ZERO, PicturePose::Standing, |_| true, &mut frame);
        assert_eq!(frame.pictures.len(), 1 + picture().texels.len(), "the next frame has its own copy");
    }

    #[test]
    fn a_lightning_is_another_one_each_time() {
        let gumps = |seed: u32| (0..LIGHTNING_TICKS).map(move |tick| lightning_gump(seed, tick));
        assert!(gumps(7).eq(gumps(7)) && !gumps(7).eq(gumps(8)));
        let mut seen: Vec<u32> = (0..20).flat_map(gumps).collect();
        seen.sort_unstable();
        seen.dedup();
        assert!(seen.into_iter().eq(LIGHTNING_GUMPS));
        assert_eq!(FrameClock::LIGHTNING.pass(), EFFECT_TICK * u32::from(LIGHTNING_TICKS));
    }

    /// The formulas of the client, but for the `d s` that it adds in the modes 3 to 5.
    #[test]
    #[ignore = "requires a Vulkan adapter; run explicitly for changes to the particle effects"]
    fn the_render_modes_blend_as_in_the_classic_client() {
        const COMBINE_WESL: &str = include_str!("../../../assets/shaders/world/effects/particle_combine.wesl");
        const COMBINE_PATH: &str = "shaders/world/effects/particle_combine.wesl";
        const COLORS: [f32; 6] = [0.0, 0.2, 0.5, 0.7, 0.9, 1.0];
        const VEC4S_PER_CASE: usize = 3;
        const TOLERANCE: f32 = 1e-5;
        const FORMULAS: [fn(f32, f32) -> f32; 8] = [
            |_, s| s,
            |d, s| d * s,
            |d, s| d + s,
            |d, s| d + s,
            |d, s| (d + s) / 2.0,
            |d, s| (d + s) / 4.0,
            |d, s| d - s,
            |d, s| s - d,
        ];

        // The client looks at the lowest four bits, and multiplies for those it has no formula for.
        let others = [(8, FORMULAS[1]), (15, FORMULAS[1]), (18, FORMULAS[2])];
        let (mut inputs, mut cases) = (Vec::new(), Vec::new());
        for (mode, formula) in (0_u8..).zip(FORMULAS).chain(others) {
            for color in COLORS {
                for alpha in [0.0, 1.0] {
                    let PictureBlending { blend, output, color: vertex_color } = PictureBlending::of_mode(mode);
                    let base = [(StageRole::Base, TextureWord::picture(0))];
                    let state = EffectState::new(output, true, base.into_iter());
                    inputs.extend([[state.flags as f32, 0.0, 0.0, 0.0], [color, color, color, alpha], vertex_color]);
                    cases.push((mode, formula, blend, color, alpha));
                }
            }
        }
        let source = format!(r#"
import package::shaders::world::effects::particle_combine::{{combine_effect, effect_covers, effect_output}};
@group(0) @binding(0) var<storage, read> cases: array<vec4<f32>>;
@group(0) @binding(1) var<storage, read_write> result: array<vec4<f32>>;
@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) index: vec3<u32>) {{
    let at = index.x * {VEC4S_PER_CASE}u;
    let flags = u32(cases[at].x);
    let one = vec4<f32>(1.0);
    let color = combine_effect(flags, array<vec4<f32>, 4>(cases[at + 1u], one, one, one), cases[at + 2u]);
    result[index.x] = select(vec4<f32>(-1.0), effect_output(flags, color), effect_covers(flags, color.a));
}}
"#);
        let outputs = run_wesl_compute(&[(COMBINE_WESL, COMBINE_PATH)], &source, &inputs, cases.len(), cases.len());
        for ((mode, formula, blend, color, alpha), out) in cases.into_iter().zip(outputs) {
            if alpha == 0.0 {
                assert_eq!(out, [-1.0; 4], "mode {mode} draws a clear texel");
                continue;
            }
            for ground in COLORS {
                let expected = formula(ground, color).clamp(0.0, 1.0);
                let actual = blended(blend, out, ground)[0].clamp(0.0, 1.0);
                let case = format!("mode {mode}, {color} over {ground}");
                assert!((actual - expected).abs() < TOLERANCE, "{case}: {actual} instead of {expected}");
            }
        }
    }

    /// The installed packages have every picture, and a hue leaves the coloured texels of an item that is hued in part.
    #[test]
    #[ignore = "requires UDD_PACKAGE_DIR with tilemeta, tex_art_cc, hues and gumps_cc.uddp"]
    fn the_pictures_come_from_the_packages() {
        /// A bed, whose sheet is grey and its frame brown (tile flag PartialHue).
        const HUED_IN_PART: u16 = 0x0A5D;
        const HUE: u16 = 0x25;

        let folder = PathBuf::from(std::env::var_os("UDD_PACKAGE_DIR").expect("set UDD_PACKAGE_DIR"));
        let sources = FrameSources {
            tilemeta: Some(Arc::new(TileMetaPackage::load(folder.join("tilemeta.uddp")).unwrap())),
            art: Some(Arc::new(TexArtCcPackage::load(folder.join("tex_art_cc.uddp")).unwrap())),
            hues: Some(Arc::new(HuesPackage::load(folder.join("hues.uddp")).unwrap())),
            udd_path: folder,
        };
        let at = EffectEnd::default();
        let flames = sources.item_frames(FLAME_STRIKE, &EffectRequest::fixed(0, FLAME_STRIKE, at));
        assert_eq!(flames.pictures.len(), 30);
        let start = Instant::now();
        let lightning = sources.lightning(0);
        println!("a lightning loads in {:?}", start.elapsed());
        for picture in flames.pictures.iter().chain(&lightning.pictures) {
            let picture = picture.as_ref().expect("a picture");
            assert_eq!(picture.texels.len() as u32, picture.size.element_product());
            assert!(picture.texels.iter().any(|&texel| texel != 0));
        }

        let picture = |hue| sources.item_picture(HUED_IN_PART, hue).unwrap().texels;
        let (plain, hued) = (picture(None), picture(Some(HUE)));
        let changed = plain.iter().zip(&hued).filter(|(plain, hued)| plain != hued).count();
        let drawn = plain.iter().filter(|&&texel| texel != 0).count();
        println!("{changed} of {drawn} texels take the hue");
        assert!(changed > 0 && changed < drawn);
        assert!(plain.iter().zip(&hued).all(|(plain, hued)| (*plain == 0) == (*hued == 0)));
    }
}
