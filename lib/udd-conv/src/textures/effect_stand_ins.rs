//! The painted pictures `tex_art_ec.uddp` holds for items the Enhanced Client shows by a particle effect alone.
//!
//! The record of such an item, and of some of its frames, names a blank texture ([`BLANK_WORLD_ART_TEXTURE`]), yet
//! `Texture.uop` holds a painted picture numbered like the item for some of them, which no record names
//! (`docs/client_research/ghidra-item-animation`). An item gets a stand-in for each of its frames, or none at all, so
//! that nothing plays half of them. They are read off the data, not a list of items:
//!
//! - **The picture of a frame** ([`frame_pictures`]) is the texture numbered like it; else the one its record names, if
//!   the record draws all of it (a land texture is no picture of one item); else, for an item whose next frame borrows
//!   another item's run of pictures, the one before that in the run. A texture of which another item's record
//!   draws a part, as those of items that share one do, is none of these ([`is_sheet`]).
//! - **A faded one** (the backing picture of a waterfall's effect) gives way to the painted one before it.
//! - **Its place** is its record's window and draw offset, if they fit the picture; else those of the first record of
//!   the item's frames that fit it; else where the Classic picture of the item stands ([`ClassicPlace`]). Its scale is
//!   that of all these pictures ([`PICTURE_SCALE`]).

use std::collections::BTreeMap;
use std::ops::RangeInclusive;

use color_eyre::eyre::{self, WrapErr};
use log::info;
use udd_assets::tex_art_ec::{TexArtEcSpriteGeometry, BLANK_WORLD_ART_TEXTURE};
use uocf::enhanced::{
    animation_definition::AnimationDefinitionCollection,
    textures::Textures,
    tile_database::{ArtDefinition, ArtSpriteDescriptor},
    tileart::ArtTexture,
};

use crate::rgba_bounds::{nonzero_alpha_bounds, nonzero_alpha_bounds_in_rect};
use crate::tex_art_ec::TexArtEcLoadedSources;

/// The share of a picture's texels with any alpha that are opaque ([`OPAQUE_ALPHA`]) from which it is painted, not
/// faded: 0.78 and more in the painted frames of the client, 0.58 and less in the waterfalls' backing pictures.
const PAINTED_OPAQUE_SHARE: f32 = 0.7;
const OPAQUE_ALPHA: u8 = 128;
/// How many texels of a picture's edge the window of its record may leave out: many records of the lava cut one row.
const WINDOW_SLACK: i32 = 1;
/// The `ArtSpriteDescriptor::world_art_scale` of the pictures, which every record that names one of them gives. The
/// record of a frame without its picture can have another, 5, which would draw the picture as many times too large.
const PICTURE_SCALE: f32 = 1.0;
const RGBA_BYTES: usize = 4;
const ALPHA: usize = 3;
/// Parts of the lava falls whose records name their painted pictures, unlike the others': the two lower walls that
/// face south-east, and a tile of burst lava. They have stand-ins as well, which are repaired to join the rest of the
/// fall (`stand_in_repair`), while the item's own picture stays as the client has it.
const PAINTED_PARTS_OF_FALLS: [u16; 3] = [0x1A2D, 0x1A32, 0x1A43];
/// The pictures of the small crest of the water and of the stirred water, which the client does not play as frames. The
/// maps place some of the later ones beside the first, so all of them are one item here, as those of the big crest are.
const UNPLAYED_FRAMES: [RangeInclusive<u16>; 2] = [0x34ED..=0x34F2, 0x3505..=0x350A];

/// The side of a picture that keeps to one line, by which it stands: a waterfall's other side is ragged and wider than
/// the Classic picture's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlainEdge {
    Left,
    Right,
}

/// What the rule asks of a texture with a picture.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Picture {
    texture_id: u32,
    /// Left, top, right and bottom of its texels with any alpha, the last ones included, as a record's window.
    bounds: [i32; 4],
    painted: bool,
    plain_edge: PlainEdge,
}

impl Picture {
    /// `None` for a blank image.
    fn measure(texture_id: u32, rgba: &[u8], width: usize, height: usize) -> Option<Self> {
        let bounds = nonzero_alpha_bounds(rgba, width, height)?;
        let mut texels = 0u32;
        let mut opaque = 0u32;
        // How far each side of the opaque texels moves from row to row.
        let mut wander = [0usize; 2];
        let mut last_row: Option<[usize; 2]> = None;
        for row in rgba.chunks_exact(width * RGBA_BYTES) {
            let alpha = || row.iter().skip(ALPHA).step_by(RGBA_BYTES);
            texels += alpha().filter(|&&alpha| alpha > 0).count() as u32;
            let mut opaque_texels = alpha().enumerate().filter(|&(_, &alpha)| alpha >= OPAQUE_ALPHA).map(|(x, _)| x);
            let Some(left) = opaque_texels.next() else { continue };
            let (count, right) = opaque_texels.fold((1, left), |(count, _), x| (count + 1, x));
            opaque += count;
            if let Some([last_left, last_right]) = last_row.replace([left, right]) {
                wander[0] += left.abs_diff(last_left);
                wander[1] += right.abs_diff(last_right);
            }
        }
        Some(Self {
            texture_id,
            bounds: [bounds.left, bounds.top, bounds.right - 1, bounds.bottom - 1].map(|edge| edge as i32),
            painted: opaque as f32 >= texels as f32 * PAINTED_OPAQUE_SHARE,
            plain_edge: if wander[0] <= wander[1] { PlainEdge::Left } else { PlainEdge::Right },
        })
    }

    /// Whether `window` (`ArtSpriteDescriptor::world_window`) draws the whole picture, but for [`WINDOW_SLACK`].
    fn fits(&self, window: [i32; 6]) -> bool {
        let [left, top, right, bottom, ..] = window;
        let [picture_left, picture_top, picture_right, picture_bottom] = self.bounds;
        left <= picture_left + WINDOW_SLACK && top <= picture_top + WINDOW_SLACK
            && right >= picture_right - WINDOW_SLACK && bottom >= picture_bottom - WINDOW_SLACK
    }
}

/// Where the Classic picture of an item stands, in Classic pixels: its left and right edge from the left corner of its
/// tile, and its lower edge from the lowest corner, down.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ClassicPlace {
    left: i32,
    right: i32,
    bottom: i32,
}

impl ClassicPlace {
    /// The window of `picture` that puts its `edge` and its lower edge where the Classic picture has them, for art
    /// drawn at `ratio` of a Classic pixel per texel (`TexArtEcSpriteGeometry::legacy_pixel_ratio`).
    fn window(self, picture: &Picture, edge: PlainEdge, ratio: f32) -> [i32; 6] {
        let texels = |classic: i32| (classic as f32 / ratio).round() as i32;
        let [left, top, right, bottom] = picture.bounds;
        let offset_x = match edge {
            PlainEdge::Left => texels(self.left),
            PlainEdge::Right => texels(self.right) - (right + 1 - left),
        };
        [left, top, right, bottom, offset_x, texels(self.bottom)]
    }
}

/// The client data the rule reads.
trait StandInSources {
    /// The picture of a world texture, `None` for an absent or blank one.
    fn picture(&self, texture_id: u32) -> eyre::Result<Option<Picture>>;
    /// The items the animation of `item` draws in turn, or could ([`UNPLAYED_FRAMES`]); empty for a still one.
    fn frames(&self, item: u16) -> Vec<u16>;
    /// Where the Classic picture of `item` stands, `None` without one.
    fn classic_place(&self, item: u16) -> eyre::Result<Option<ClassicPlace>>;
}

struct ClientSources<'a> {
    art: &'a TexArtEcLoadedSources,
    animations: AnimationDefinitionCollection,
    legacy_textures: Textures,
}

impl StandInSources for ClientSources<'_> {
    fn picture(&self, texture_id: u32) -> eyre::Result<Option<Picture>> {
        let Some(file) = self.art.world_textures.get_from_id(texture_id)? else { return Ok(None) };
        let image = file.decode_to_rgba8().wrap_err_with(|| format!("decode world texture {texture_id}"))?;
        Ok(Picture::measure(texture_id, image.as_raw(), image.width() as usize, image.height() as usize))
    }

    fn frames(&self, item: u16) -> Vec<u16> {
        if let Some(frames) = UNPLAYED_FRAMES.into_iter().find(|frames| *frames.start() == item) {
            return frames.collect();
        }
        self.animations.entries.get(&u32::from(item)).into_iter()
            .flat_map(|definition| &definition.sets[&definition.start_set].frames)
            .filter_map(|frame| u16::try_from(frame.tile_id).ok())
            .collect()
    }

    /// Through the legacy window of its record: `LegacyTexture.uop` has the frames of some items side by side in one
    /// image.
    fn classic_place(&self, item: u16) -> eyre::Result<Option<ClassicPlace>> {
        let record = self.art.art_definition.definitions.get(&item).and_then(|record| record.cc_texture.as_ref());
        let Some(window) = record else { return Ok(None) };
        let Some(file) = self.legacy_textures.get_from_id(window.texture_id)? else { return Ok(None) };
        let image = file.decode_to_rgba8().wrap_err_with(|| format!("decode legacy texture {}", window.texture_id))?;
        let (width, height) = (image.width() as usize, image.height() as usize);
        let within = |edge: i32, size: usize| edge.clamp(0, size as i32) as usize;
        let (left, top) = (within(window.start_x, width), within(window.start_y, height));
        let (right, bottom) = (within(window.end_x, width).max(left), within(window.end_y, height).max(top));
        let bounds = nonzero_alpha_bounds_in_rect(image.as_raw(), width, height, left, top, right, bottom);
        Ok(bounds.map(|bounds| ClassicPlace {
            left: window.offset_x + (bounds.left - left) as i32,
            right: window.offset_x + (bounds.right - left) as i32,
            bottom: window.offset_y - (bottom - bounds.bottom) as i32,
        }))
    }
}

/// The stand-ins of the items of `sources` an effect alone shows, and of [`PAINTED_PARTS_OF_FALLS`]: the texture,
/// scales and world window of each, by the item or frame it stands in for (`TexArtEcSpriteGeometry::stands_in_for`).
/// None without the client's `AnimationDefinition.uop` and `LegacyTexture.uop`.
pub(crate) fn effect_stand_ins(sources: &TexArtEcLoadedSources) -> eyre::Result<Vec<TexArtEcSpriteGeometry>> {
    let (Some(animations), Some(legacy_textures)) =
        (&sources.animation_definition_path, &sources.legacy_texture_uop_path) else {
        info!("tex_art_ec: no pictures for items an effect alone shows: AnimationDefinition.uop or LegacyTexture.uop \
            missing");
        return Ok(Vec::new());
    };
    let client = ClientSources {
        art: sources,
        animations: AnimationDefinitionCollection::load(animations)?,
        legacy_textures: Textures::new(legacy_textures, None, None)
            .wrap_err_with(|| format!("load {}", legacy_textures.display()))?,
    };
    let stand_ins = find_stand_ins(&sources.art_definition, &client)?;
    info!("tex_art_ec: {} pictures stand in for items an effect alone shows", stand_ins.len());
    Ok(stand_ins)
}

/// The window that cuts a stand-in out of its texture, its ends past the last texel, and its draw offset.
pub(crate) fn stand_in_window(stand_in: &TexArtEcSpriteGeometry) -> ArtTexture {
    let [start_x, start_y, last_x, last_y, offset_x, offset_y] = stand_in.descriptor.world_window;
    ArtTexture {
        texture_id: stand_in.texture_id, start_x, start_y, end_x: last_x + 1, end_y: last_y + 1, offset_x, offset_y,
    }
}

fn find_stand_ins(art: &ArtDefinition, sources: &impl StandInSources) -> eyre::Result<Vec<TexArtEcSpriteGeometry>> {
    let mut items: Vec<u16> = art.definitions.iter()
        .filter(|(_, record)| !record.effects.is_empty()
            && record.ec_texture.as_ref().is_some_and(|texture| texture.texture_id == BLANK_WORLD_ART_TEXTURE))
        .map(|(&item, _)| item)
        .chain(PAINTED_PARTS_OF_FALLS)
        .collect();
    items.sort_unstable();
    let mut stand_ins = BTreeMap::new();
    for item in items {
        for stand_in in item_stand_ins(item, art, sources)? {
            // A still that is another item's frame as well (the waterfall 0x3513) has one picture for both.
            stand_ins.entry(stand_in.stands_in_for).or_insert(stand_in);
        }
    }
    Ok(stand_ins.into_values().collect())
}

/// The stand-ins of `item` and its frames; empty unless each has a picture.
fn item_stand_ins(item: u16, art: &ArtDefinition, sources: &impl StandInSources)
    -> eyre::Result<Vec<TexArtEcSpriteGeometry>> {
    let mut frames = vec![item];
    for frame in sources.frames(item) {
        if !frames.contains(&frame) {
            frames.push(frame);
        }
    }
    let Some(records) = frames.iter().map(|frame| art.sprite_descriptors.get(frame)).collect::<Option<Vec<_>>>() else {
        return Ok(Vec::new());
    };
    let Some(pictures) = frame_pictures(&frames, &records, art, sources)? else { return Ok(Vec::new()) };
    let Some(first_painted) = pictures.iter().find(|picture| picture.painted) else { return Ok(Vec::new()) };

    let mut stand_ins = Vec::with_capacity(frames.len());
    for (index, &frame) in frames.iter().enumerate() {
        // A faded picture gives way to the painted one before it, the first to the one after.
        let shown = (0..=index).rev().chain(index..frames.len()).find(|&index| pictures[index].painted)
            .expect("a painted picture");
        let (record, picture) = (records[shown], &pictures[shown]);
        let mut stand_in = TexArtEcSpriteGeometry {
            texture_id: picture.texture_id,
            descriptor: ArtSpriteDescriptor { world_art_scale: PICTURE_SCALE, ..record.clone() },
            stands_in_for: Some(frame.into()),
        };
        let painted_records = records.iter().zip(&pictures).filter(|(_, picture)| picture.painted);
        let fitting = std::iter::once(record).chain(painted_records.map(|(record, _)| *record))
            .map(|record| record.world_window)
            .find(|&window| picture.fits(window));
        stand_in.descriptor.world_window = match fitting {
            Some(window) => window,
            // Every frame by the one Classic picture and edge, so that none hops.
            None => match sources.classic_place(item)? {
                Some(place) => place.window(picture, first_painted.plain_edge, stand_in.legacy_pixel_ratio()),
                None => return Ok(Vec::new()),
            },
        };
        stand_ins.push(stand_in);
    }
    Ok(stand_ins)
}

/// Whether the record of another item than `frame` draws only a part of `picture`, as those of items that share one
/// texture do. The frame's own may have the window of the blank texture beside a whole picture (the waterfalls), and
/// one with the same window draws the same picture.
fn is_sheet(picture: &Picture, frame: u16, art: &ArtDefinition) -> bool {
    let window = |id: &u16| art.sprite_descriptors.get(id).map(|sprite| sprite.world_window);
    art.definitions.iter().any(|(id, record)| {
        record.ec_texture.as_ref().is_some_and(|texture| texture.texture_id == picture.texture_id)
            && window(id).is_some_and(|other| !picture.fits(other) && window(&frame) != Some(other))
    })
}

/// The picture of each of `frames`, whose sprites `records` describe; `None` if one has none.
fn frame_pictures(frames: &[u16], records: &[&ArtSpriteDescriptor], art: &ArtDefinition,
    sources: &impl StandInSources) -> eyre::Result<Option<Vec<Picture>>> {
    let whole_picture = |texture_id, frame| -> eyre::Result<Option<Picture>> {
        Ok(sources.picture(texture_id)?.filter(|picture| !is_sheet(picture, frame, art)))
    };
    let mut pictures: Vec<Picture> = Vec::with_capacity(frames.len());
    // From the last frame, as one may ask the next frame's.
    for (frame, record) in frames.iter().zip(records).rev() {
        let mut picture = whole_picture(u32::from(*frame), *frame)?;
        let named = art.definitions.get(frame).and_then(|record| record.ec_texture.as_ref());
        let before_next = pictures.last().and_then(|next| next.texture_id.checked_sub(1));
        for texture_id in [named.map(|texture| texture.texture_id), before_next].into_iter().flatten() {
            if picture.is_none() {
                picture = whole_picture(texture_id, *frame)?.filter(|picture| picture.fits(record.world_window));
            }
        }
        let Some(picture) = picture else { return Ok(None) };
        pictures.push(picture);
    }
    pictures.reverse();
    Ok(Some(pictures))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::path::PathBuf;

    use uocf::enhanced::effect_definition::{EffectDefinition, SoundEffect};
    use uocf::enhanced::tileart::ArtData;

    use super::*;

    const ITEM: u16 = 0x1A47;
    const OTHER_ITEM: u16 = 0x3459;
    /// A record's window that draws nothing, as those naming the blank texture have.
    const NO_WINDOW: [i32; 6] = [0, 0, 7, 7, 36, 24];
    /// The picture of a frame of the tests, its last texels included.
    const BOUNDS: [i32; 4] = [2, 3, 63, 64];
    const FITTING_WINDOW: [i32; 6] = [0, 0, 63, 64, 2, 0];

    fn painted(texture_id: u32) -> Picture {
        Picture { texture_id, bounds: BOUNDS, painted: true, plain_edge: PlainEdge::Left }
    }

    /// The client data of a test: what it holds, and nothing else.
    #[derive(Default)]
    struct Fixture {
        pictures: BTreeMap<u32, Picture>,
        frames: BTreeMap<u16, Vec<u16>>,
        classic_place: Option<ClassicPlace>,
        classic_item: Cell<Option<u16>>,
    }

    impl StandInSources for Fixture {
        fn picture(&self, texture_id: u32) -> eyre::Result<Option<Picture>> {
            Ok(self.pictures.get(&texture_id).copied())
        }

        fn frames(&self, item: u16) -> Vec<u16> {
            self.frames.get(&item).cloned().unwrap_or_default()
        }

        fn classic_place(&self, item: u16) -> eyre::Result<Option<ClassicPlace>> {
            self.classic_item.set(Some(item));
            Ok(self.classic_place)
        }
    }

    impl Fixture {
        fn new(pictures: impl IntoIterator<Item = Picture>, frames: &[(u16, &[u16])]) -> Self {
            Self {
                pictures: pictures.into_iter().map(|picture| (picture.texture_id, picture)).collect(),
                frames: frames.iter().map(|&(item, frames)| (item, frames.to_vec())).collect(),
                ..Self::default()
            }
        }
    }

    /// Records of `items`: the id, the texture it names and its world window. Each shows an effect.
    fn records(items: &[(u16, u32, [i32; 6])]) -> ArtDefinition {
        let effect = EffectDefinition::Sound(SoundEffect { sound_id: 43, value_08: 1.0 });
        ArtDefinition {
            definitions: items.iter().map(|&(item, texture_id, _)| (item, ArtData {
                ec_texture: Some(ArtTexture { texture_id, ..ArtTexture::default() }),
                effects: vec![effect.clone()],
                ..ArtData::default()
            })).collect(),
            sprite_descriptors: items.iter().map(|&(item, _, world_window)| (item, ArtSpriteDescriptor {
                source_tile_id: item.into(), world_art_scale: 1.0, legacy_art_scale: 1.5,
                world_window, legacy_window: [0, 0, 44, 44, 0, 0],
            })).collect(),
        }
    }

    /// Item or frame, texture and window of each stand-in.
    fn found(art: &ArtDefinition, sources: &Fixture) -> Vec<(u32, u32, [i32; 6])> {
        find_stand_ins(art, sources).unwrap().into_iter()
            .map(|found| (found.stands_in_for.unwrap(), found.texture_id, found.descriptor.world_window))
            .collect()
    }

    #[test]
    fn a_picture_numbered_like_its_item_stands_in_through_the_record_s_window() {
        let sources = Fixture::new([painted(ITEM.into())], &[]);
        let mut art = records(&[(ITEM, BLANK_WORLD_ART_TEXTURE, FITTING_WINDOW)]);
        // The scale beside the blank texture, as the bubbles 0x1A75 have it, is not the picture's.
        art.sprite_descriptors.get_mut(&ITEM).unwrap().world_art_scale = 5.0;
        assert_eq!(found(&art, &sources), [(ITEM.into(), ITEM.into(), FITTING_WINDOW)]);
        let stand_in = &find_stand_ins(&art, &sources).unwrap()[0];
        let window = stand_in_window(stand_in);
        assert_eq!((window.end_x, window.end_y, window.offset_x), (64, 65, 2), "ends past the last texel");
        assert_eq!(stand_in.descriptor.world_art_scale, PICTURE_SCALE);

        let drawn = records(&[(ITEM, ITEM.into(), FITTING_WINDOW)]);
        assert!(found(&drawn, &sources).is_empty(), "its record names the picture");
        let mut no_effect = art.clone();
        no_effect.definitions.get_mut(&ITEM).unwrap().effects.clear();
        assert!(found(&no_effect, &sources).is_empty(), "nothing shows it");
        assert!(found(&art, &Fixture::default()).is_empty(), "no picture");
    }

    #[test]
    fn an_item_has_a_picture_for_every_frame_or_none() {
        let art = records(&[
            (ITEM, BLANK_WORLD_ART_TEXTURE, FITTING_WINDOW),
            (ITEM + 1, BLANK_WORLD_ART_TEXTURE, NO_WINDOW),
        ]);
        let frames: &[(u16, &[u16])] = &[(ITEM, &[ITEM, ITEM + 1])];
        let pictures = [painted(ITEM.into()), painted(u32::from(ITEM) + 1)];
        assert_eq!(found(&art, &Fixture::new(pictures, frames)), [
            (ITEM.into(), ITEM.into(), FITTING_WINDOW),
            // By the window of the frame before it, as its own cuts the picture.
            (u32::from(ITEM) + 1, u32::from(ITEM) + 1, FITTING_WINDOW),
        ]);
        // The frame is an item of its own, with one picture, and gets it only there.
        let whole = Fixture { classic_place: Some(ClassicPlace { left: 0, right: 44, bottom: 0 }),
            ..Fixture::new([pictures[1]], frames) };
        assert!(found(&art, &whole).iter().all(|&(item, ..)| item != u32::from(ITEM)));
    }

    #[test]
    fn a_faded_frame_shows_the_painted_one_before_it() {
        let faded = |frame: u16| Picture { painted: false, ..painted(frame.into()) };
        let frames = [ITEM, ITEM + 1, ITEM + 2];
        let art = records(&frames.map(|frame| (frame, u32::from(frame), FITTING_WINDOW)));
        let mut art = art;
        art.definitions.get_mut(&ITEM).unwrap().ec_texture.as_mut().unwrap().texture_id = BLANK_WORLD_ART_TEXTURE;
        let textures = |pictures: [Picture; 3]| -> Vec<u32> {
            found(&art, &Fixture::new(pictures, &[(ITEM, &frames)])).iter().map(|&(_, texture, _)| texture).collect()
        };
        let [first, second, third] = frames.map(u32::from);
        assert_eq!(textures([painted(first), faded(frames[1]), painted(third)]), [first, first, third]);
        assert_eq!(textures([faded(ITEM), painted(second), painted(third)]), [second, second, third]);
        assert!(textures([faded(ITEM), faded(frames[1]), faded(frames[2])]).is_empty(), "nothing painted");
    }

    /// The textures records name are shared: an item's picture is one of them only if the record draws all of it.
    #[test]
    fn a_part_of_a_shared_texture_is_no_picture_of_a_frame() {
        const SHARED: u32 = 6774;
        let borrowing = |window| records(&[
            (OTHER_ITEM, BLANK_WORLD_ART_TEXTURE, NO_WINDOW),
            (OTHER_ITEM + 1, SHARED, window),
        ]);
        let frames: &[(u16, &[u16])] = &[(OTHER_ITEM, &[OTHER_ITEM, OTHER_ITEM + 1])];
        let own = painted(OTHER_ITEM.into());
        let sources = Fixture::new([own, painted(SHARED)], frames);
        let shared_frame = (u32::from(OTHER_ITEM) + 1, SHARED, FITTING_WINDOW);
        assert_eq!(found(&borrowing(FITTING_WINDOW), &sources)[1], shared_frame);
        const HALF: [i32; 6] = [0, 0, 31, 64, 2, 0];
        assert!(found(&borrowing(HALF), &sources).is_empty());
        // Numbered like the item, and yet a sheet: a third item draws half of it.
        let numbered = |window| records(&[
            (ITEM, BLANK_WORLD_ART_TEXTURE, FITTING_WINDOW),
            (OTHER_ITEM, ITEM.into(), window),
        ]);
        let sheet = Fixture::new([painted(ITEM.into())], &[]);
        assert_eq!(found(&numbered(FITTING_WINDOW), &sheet).len(), 1);
        assert!(found(&numbered(HALF), &sheet).is_empty());

        // The bubbles 0x3459 borrow the run of 0x1A75 from its second picture on: the first is the one before.
        let run = Fixture::new([painted(SHARED - 1), painted(SHARED)], frames);
        let first = |window| {
            let mut art = borrowing(FITTING_WINDOW);
            art.sprite_descriptors.get_mut(&OTHER_ITEM).unwrap().world_window = window;
            found(&art, &run).first().copied()
        };
        assert_eq!(first(FITTING_WINDOW), Some((OTHER_ITEM.into(), SHARED - 1, FITTING_WINDOW)));
        assert_eq!(first(NO_WINDOW), None, "the picture before is another's");
    }

    #[test]
    fn a_picture_no_window_fits_stands_where_the_classic_one_does() {
        let wide = |frame: u16, right: i32, plain_edge| Picture {
            bounds: [0, 0, right, 99], plain_edge, ..painted(frame.into())
        };
        let art = records(&[
            (ITEM, BLANK_WORLD_ART_TEXTURE, NO_WINDOW),
            (ITEM + 1, BLANK_WORLD_ART_TEXTURE, NO_WINDOW),
        ]);
        // The second frame's own edges say the other side: all frames keep to the first's, or they would hop.
        let place = |first: PlainEdge, other: PlainEdge| {
            let sources = Fixture {
                classic_place: Some(ClassicPlace { left: 0, right: 44, bottom: -2 }),
                ..Fixture::new([wide(ITEM, 71, first), wide(ITEM + 1, 75, other)], &[(ITEM, &[ITEM, ITEM + 1])])
            };
            let mut windows = Vec::new();
            for stand_in in item_stand_ins(ITEM, &art, &sources).unwrap() {
                windows.push(stand_in.descriptor.world_window);
            }
            assert_eq!(sources.classic_item.get(), Some(ITEM));
            windows
        };
        // A Classic pixel is 1.5 texels of art of scale 1: the tile is 66 wide.
        assert_eq!(place(PlainEdge::Left, PlainEdge::Right), [[0, 0, 71, 99, 0, -3], [0, 0, 75, 99, 0, -3]]);
        assert_eq!(place(PlainEdge::Right, PlainEdge::Left), [[0, 0, 71, 99, -6, -3], [0, 0, 75, 99, -10, -3]]);

        let nowhere = Fixture::new([wide(ITEM, 71, PlainEdge::Left)], &[]);
        assert!(find_stand_ins(&records(&[(ITEM, BLANK_WORLD_ART_TEXTURE, NO_WINDOW)]), &nowhere).unwrap().is_empty());
    }

    #[test]
    fn a_picture_is_measured_by_its_alpha() {
        const WIDTH: usize = 6;
        const FAINT: u8 = 40;
        // Its left side is plain, its right one ragged; one faint texel stands out below.
        let rows = ["......", ".###..", ".####.", ".##...", "..f..."];
        let image = |faint: u8| -> Vec<u8> {
            rows.iter().flat_map(|row| row.bytes())
                .flat_map(|texel| [9, 9, 9, match texel { b'#' => faint.max(FAINT), b'f' => FAINT, _ => 0 }])
                .collect()
        };
        let picture = Picture::measure(1, &image(255), WIDTH, rows.len()).unwrap();
        let measured = Picture { texture_id: 1, bounds: [1, 1, 4, 4], painted: true, plain_edge: PlainEdge::Left };
        assert_eq!(picture, measured);
        assert!(!Picture::measure(1, &image(FAINT), WIDTH, rows.len()).unwrap().painted);
        assert_eq!(Picture::measure(1, &vec![0; WIDTH * RGBA_BYTES], WIDTH, 1), None);
    }

    /// The stand-ins of the real Enhanced Client: which items have them, that no picture is a sheet other records cut
    /// up, and that the frames of an item keep the edge they stand by.
    #[test]
    #[ignore = "needs a real Enhanced Client: set UO_EC_CLIENT_DIR and run with --ignored"]
    fn a_real_client_paints_its_lava_waterfalls_and_swamps() {
        const LAVA_FALLS: [u16; 20] = [0x1A19, 0x1A1E, 0x1A23, 0x1A28, 0x1A2D, 0x1A32, 0x1A37, 0x1A3B, 0x1A3F, 0x1A43,
            0x1A47, 0x1A4C, 0x1A51, 0x1A56, 0x1A5B, 0x1A60, 0x1A65, 0x1A69, 0x1A6D, 0x1A71];
        const BUBBLES: [u16; 3] = [0x1A75, 0x322C, 0x3459];
        const WATERFALLS: [u16; 8] = [0x34F3, 0x34F9, 0x34FF, 0x350B, 0x3511, 0x3517, 0x351D, 0x3523];
        const RIPPLES: u16 = 0x3213;
        const STILLS: [u16; 6] = [0x1A4D, 0x1A4E, 0x1A4F, 0x1A50, 0x1A7C, 0x3513];
        const UNPLACED: u16 = 0x352D;
        /// How far the steadier side of an item's frames moves, in texels, by the lava's own records.
        const MAX_PLAY: i32 = 2;
        let dir = PathBuf::from(std::env::var_os("UO_EC_CLIENT_DIR").expect("set UO_EC_CLIENT_DIR"));
        let sources = crate::tex_art_ec::load_tex_art_ec_sources(&[dir]).unwrap();
        let animations = sources.animation_definition_path.as_ref().unwrap();
        let animations = AnimationDefinitionCollection::load(animations).unwrap();
        let stand_ins: BTreeMap<u32, TexArtEcSpriteGeometry> = effect_stand_ins(&sources).unwrap().into_iter()
            .map(|stand_in| (stand_in.stands_in_for.unwrap(), stand_in))
            .collect();

        let mut expected: Vec<u32> = UNPLAYED_FRAMES.into_iter().flatten().map(u32::from).collect();
        let animated = LAVA_FALLS.iter().chain(&BUBBLES).chain(&WATERFALLS).chain([&RIPPLES, &UNPLACED]);
        for &item in animated.chain(&STILLS) {
            expected.push(item.into());
            let Some(definition) = animations.entries.get(&u32::from(item)) else { continue };
            let frames = &definition.sets[&definition.start_set].frames;
            expected.extend(frames.iter().map(|frame| frame.tile_id));
            let of_frames = || frames.iter().map(|frame| &stand_ins[&frame.tile_id]);
            let windows: Vec<[i32; 6]> = of_frames().map(|stand_in| stand_in.descriptor.world_window).collect();
            let edges = |edge: fn(&[i32; 6]) -> i32| {
                let edges: Vec<i32> = windows.iter().map(edge).collect();
                edges.iter().max().unwrap() - edges.iter().min().unwrap()
            };
            let (left, right) = (edges(|window| window[4]), edges(|window| window[4] + window[2] - window[0]));
            // The bubbles rise here and there.
            if !BUBBLES.contains(&item) {
                assert!(left.min(right) <= MAX_PLAY && edges(|window| window[5]) == 0, "{item:#06x}: {windows:?}");
            }
        }
        expected.sort_unstable();
        expected.dedup();
        let found: Vec<u32> = stand_ins.keys().copied().collect();
        assert_eq!(found, expected, "{found:#x?}");

        let client = ClientSources {
            art: &sources,
            animations,
            legacy_textures: Textures::new(sources.legacy_texture_uop_path.as_ref().unwrap(), None, None).unwrap(),
        };
        for (item, stand_in) in &stand_ins {
            let picture = client.picture(stand_in.texture_id).unwrap().unwrap();
            assert!(picture.painted && picture.fits(stand_in.descriptor.world_window), "{item:#06x}");
            // Its own record may cut a frame of it (`is_sheet`), as that of 0x1A31 does.
            let others = sources.art_definition.definitions.iter().filter(|&(&id, _)| u32::from(id) != *item);
            for (id, record) in others {
                if record.ec_texture.as_ref().is_some_and(|texture| texture.texture_id == stand_in.texture_id) {
                    let sprite = &sources.art_definition.sprite_descriptors[id];
                    assert!(picture.fits(sprite.world_window), "{id:#06x} draws a part of {}", stand_in.texture_id);
                    assert_eq!(sprite.world_art_scale, PICTURE_SCALE, "{id:#06x}");
                }
            }
        }
    }
}
