//! The store of placed objects: what the sources put on the maps besides the map files' statics, whatever the source
//! (the control socket and scene files now; the server's packets and the user's drag-and-drop with their steps).
//! Every source changes the store through one API that checks each object the same way (`PlacedContext::check`), and
//! every static reader sees only the objects' tiles (`PlacedTile`): an item's one, a multi's one per part. They are
//! kept by the 8x8 map block of their own cell, each block's in arrival order, with a change log per map
//! (`BlockChangeLog`) so a cache rebuilds only what read the blocks changed. The objects of the kinds without tiles
//! (`PlacedKind::has_tiles`: mobiles, lights and effects) are kept by id in an index of their own by the same blocks
//! (`PlacedObjects::tileless_in`), their changes recorded in the same log when the block readers read them
//! (`PlacedKind::read_by_block_readers`: lights, not mobiles and effects).

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::hash::{Hash, Hasher};
use std::num::NonZeroU64;
use std::ops::RangeInclusive;
use std::sync::Arc;

use bevy::prelude::*;
use udd_assets::map_metadata::MapZBounds;
use udd_assets::multis::MULTIS_FILE_NAME;
use uocf::classic::map::MapSizeCells;

use crate::content::{MapPlanesRes, TexAuxEcPackageRes, TileMetaPackageRes, WorldLightsPackageRes, MAX_MAP_INDEX};
use crate::render::assets::tile_atlas::AtlasCells;
use crate::render::terrain::MAP_STORAGE_BLOCK_TILE_DIM;
use crate::world::block_change_log::BlockChangeLog;
use crate::world::mobile_motion::DIRECTION_COUNT;
use crate::world::multis::{MultiDefinitions, MultiDefinitionsRes, MultiPart};
use crate::world::statics::{LazyStaticsStore, StaticsStoreRes};

/// A placed object's identity. Local sources take ids from `LOCAL_ID_BASE` up; the range below it is kept for server
/// serials (a u32, never 0), which the network phase will use as they are, so local and server objects never clash.
/// No id is 0, so an `Option<PlacedId>` (a pick tile's owner, for every static drawn) takes no more room than an id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PlacedId(NonZeroU64);

impl PlacedId {
    /// The id numbered `raw`; none for 0, which no object has.
    pub const fn new(raw: u64) -> Option<Self> {
        match NonZeroU64::new(raw) {
            Some(raw) => Some(Self(raw)),
            None => None,
        }
    }

    /// Its number, as the control channel's replies give it.
    pub const fn get(self) -> u64 {
        self.0.get()
    }
}

/// The first local id: above every server serial (a u32).
pub const LOCAL_ID_BASE: u64 = 1 << u32::BITS;
/// The highest id a JSON number (an f64) carries exactly, for the control channel's replies.
pub const MAX_PLACED_ID: u64 = (1 << f64::MANTISSA_DIGITS) - 1;

/// Who placed an object. It never changes. The server (packets) and the user (drag-and-drop) join with their phases.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PlacedSource {
    /// The control socket's `place_item`, `place_multi`, `spawn_mobile`, `place_light` and `place_effect`.
    Control,
    /// A scene folder's map files (`world::scene_folder`).
    Scene,
}

impl fmt::Display for PlacedSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            PlacedSource::Control => "control",
            PlacedSource::Scene => "scene",
        })
    }
}

/// An object placed on a map.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PlacedObject {
    pub source: PlacedSource,
    pub map_id: u8,
    pub x: u16,
    pub y: u16,
    pub z: i16,
    pub hue: u16,
    pub flags: ObjectFlags,
    pub kind: PlacedKind,
}

/// What an object is. Each later kind joins with its phase, with one more arm in the expansion (`PlacedObject::tiles`)
/// and the check (`PlacedContext::check`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PlacedKind {
    /// An item, drawn as a static of its graphic. The server phase adds its amount and light here.
    Item { graphic: u16 },
    /// A multi of the definitions (`PlacedContext::multis`), anchored on its cell and z: a tile per part, at the
    /// part's offsets from the anchor, every part in the multi's hue (a UOP part's `flag2` is not read).
    Multi { multi_id: u16 },
    /// A mobile of the body `body` standing on its cell, facing `facing` (0 north to 7 north-west, as
    /// `DIRECTION_COUNT` counts them), on the mount body `mount` (0 for none), held `clip_secs` into its standing
    /// clip. It has no tiles, so no static reader sees it; the mobile mirror draws it (`render::mobiles::mirror`).
    /// The object's hue is kept but not drawn yet: a mobile's appearance has no hue.
    Mobile { body: u16, facing: u8, mount: u16, clip_secs: ClipSecs },
    /// A light of the light.mul shape `light_id` (`PlacedContext::light_ids`) on its cell and z, `intensity` times as
    /// bright, tinted by the object's hue (0 keeps its own colour). Classic draws the light.mul shape; the light sprite
    /// styles draw the EC light texture `texture` at the sprite scale `scale` (a `TerrainTexture.uop` entry, and the
    /// tileart's light scale), each the light id's own (`LightIdSprites.kdl`) when not given. It has no tiles; the
    /// static lights and the light sprites read it by its block.
    Light { light_id: u16, intensity: LightIntensity, texture: Option<u16>, scale: Option<LightSpriteScale> },
    /// An effect that plays on its cell again and again, or flies from it, in the object's hue. It has no tiles; the
    /// effects' mirror plays it while it is near the view (`render::effects::mirror`).
    Effect(PlacedEffect),
}

/// What a placed effect plays (`EffectRequest::of_placed` makes a server's request of it).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PlacedEffect {
    /// The animated item whose frames or particles show; 0 for none.
    pub effect: u16,
    /// The particle effect, numbered as in the packets; 0 for the item's own.
    pub parteffect: u16,
    /// In ticks of `EFFECT_TICK`; 0 for none given.
    pub duration: u8,
    /// How its frames blend, as the packets number it: at most `MAX_EFFECT_RENDER_MODE`.
    pub render_mode: u8,
    /// From one start to the next; none when it starts again as soon as it is over.
    pub every: Option<EffectInterval>,
    pub flight: Option<PlacedFlight>,
}

/// The way of a placed effect that flies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PlacedFlight {
    /// The cell and z it ends at, counted from the object's own, so that a move takes the whole flight along.
    pub to: [i32; 3],
    /// As in the packets.
    pub speed: u8,
    /// The particle effect of the explosion at its end; none for no explosion.
    pub explode_parteffect: Option<u16>,
}

impl PlacedKind {
    /// Whether it expands to tiles, which the static readers see. An object of a kind without (a mobile, a light, an
    /// effect) is kept by id in an index of its own, by the block of its cell (`PlacedObjects::tileless_in`).
    pub fn has_tiles(self) -> bool {
        !matches!(self, PlacedKind::Mobile { .. } | PlacedKind::Light { .. } | PlacedKind::Effect(_))
    }

    /// Whether the readers of the change log (`PlacedObjects::changed_after`: the static chunks, the static lights and
    /// light sprites, the z-view and the mobiles' ground and ceiling) read it, so a change of an object of it records
    /// its blocks there: every kind with tiles, and the lights. A mobile's change and an effect's move the revision
    /// alone, which their mirrors follow, so they make nothing that reads their block stale.
    pub fn read_by_block_readers(self) -> bool {
        !matches!(self, PlacedKind::Mobile { .. } | PlacedKind::Effect(_))
    }
}

/// Declares `$name`, a number of a kind's, compared and hashed by its bits so that a kind holding one stays a key (the
/// scene reload's diff); -0 is kept as 0, the two being one value.
macro_rules! bits_keyed_f32 {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug)]
        pub struct $name(f32);

        impl $name {
            pub fn new(value: f32) -> Self {
                // -0 + 0 is 0.
                Self(value + 0.0)
            }

            pub fn get(self) -> f32 {
                self.0
            }
        }

        impl PartialEq for $name {
            fn eq(&self, other: &Self) -> bool {
                self.0.to_bits() == other.0.to_bits()
            }
        }

        impl Eq for $name {}

        impl Hash for $name {
            fn hash<H: Hasher>(&self, state: &mut H) {
                self.0.to_bits().hash(state);
            }
        }
    };
}

bits_keyed_f32!(
    /// A point of a clip in seconds. `PlacedContext::check` refuses one that is not finite or below 0.
    #[derive(Default)]
    ClipSecs
);

impl ClipSecs {
    fn valid(self) -> bool {
        self.0.is_finite() && self.0 >= 0.0
    }
}

/// A placed light as the light collectors read it (`PlacedObjects::lights_in`): its object's id, cell, z and hue,
/// and the fields of its kind (`PlacedKind::Light`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacedLight {
    pub id: PlacedId,
    pub x: u32,
    pub y: u32,
    pub z: i16,
    pub hue: u16,
    pub light_id: u16,
    pub intensity: LightIntensity,
    pub texture: Option<u16>,
    pub scale: Option<LightSpriteScale>,
}

/// The brightest a placed light is drawn, as a multiple of its light as it comes.
pub const MAX_LIGHT_INTENSITY: f32 = 4.0;
/// The intensity of a light as it comes, the default.
pub const NEUTRAL_LIGHT_INTENSITY: f32 = 1.0;

bits_keyed_f32!(
    /// How bright a light is drawn, a multiple of its light as it comes (`NEUTRAL_LIGHT_INTENSITY`, the default).
    /// `PlacedContext::check` refuses one at or below 0 or above `MAX_LIGHT_INTENSITY`.
    LightIntensity
);

impl Default for LightIntensity {
    fn default() -> Self {
        Self(NEUTRAL_LIGHT_INTENSITY)
    }
}

impl LightIntensity {
    fn valid(self) -> bool {
        self.0 > 0.0 && self.0 <= MAX_LIGHT_INTENSITY
    }
}

/// The light sprite scales a placed light may have: the tileart's (0.75 to 5) and more.
pub const LIGHT_SPRITE_SCALE_RANGE: RangeInclusive<f32> = 0.25..=8.0;

bits_keyed_f32!(
    /// The scale a light's sprite is drawn at, as the tileart's light scale gives it: a texture pixel is that many
    /// times the clients' pixel size (`render::lighting::client_light_sprites`). `PlacedContext::check` refuses one
    /// outside `LIGHT_SPRITE_SCALE_RANGE`.
    LightSpriteScale
);

impl LightSpriteScale {
    fn valid(self) -> bool {
        LIGHT_SPRITE_SCALE_RANGE.contains(&self.0)
    }
}

/// The seconds a placed effect may take from one start to the next.
pub const EFFECT_INTERVAL_SECS: RangeInclusive<f32> = 0.1..=3600.0;
/// The last of the modes, from 0, that blend the frames of an effect.
pub const MAX_EFFECT_RENDER_MODE: u8 = 7;

bits_keyed_f32!(
    /// The seconds from one start of a placed effect to the next. `PlacedContext::check` refuses one outside
    /// `EFFECT_INTERVAL_SECS`.
    EffectInterval
);

impl EffectInterval {
    fn valid(self) -> bool {
        EFFECT_INTERVAL_SECS.contains(&self.0)
    }
}

/// The protocol's world-object flags byte (0x1A / 0xF3 / 0x78), as ClassicUO reads it (EntityFlags.cs): 0x20 Movable,
/// 0x80 Hidden, the other bits mobile states. Every bit is kept; only Hidden draws differently.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ObjectFlags(pub u8);

impl ObjectFlags {
    pub const HIDDEN: u8 = 0x80;

    pub fn hidden(self) -> bool {
        self.0 & Self::HIDDEN != 0
    }
}

/// The hue ClassicUO draws a hidden item with (ItemView.cs), until it is selected.
pub const HIDDEN_ITEM_HUE: u16 = 0x038E;

/// The most tiles the placed objects of one map expand to, an item being one and a multi one per part: what every
/// source together may place on a map, besides a scene file's `MAX_SCENE_OBJECTS_PER_MAP` objects, with a multi of up
/// to 4,354 parts in the shipped definitions. It holds about 10,000 multis of their mean of 207 parts, or 480 of the
/// largest, in 48 MiB of 24-byte tiles: scenes of whole towns, while a runaway source stops with an error.
pub const MAX_PLACED_TILES_PER_MAP: usize = 1 << 21;

/// What marks a multi's part among the placed tiles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PartInfo {
    /// A part the client never draws (`MultiPart::drawn`): the readers skip it unless "Show Hidden Multi Parts" is on,
    /// and the walk always does, as the clients make no world object of it.
    pub hidden: bool,
}

/// What the static readers see of a placed object: an item's one tile, a multi's tile per part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlacedTile {
    pub owner: PlacedId,
    /// Its own cell.
    pub x: u16,
    pub y: u16,
    pub z: i16,
    pub graphic: u16,
    /// `HIDDEN_ITEM_HUE` for a hidden object.
    pub hue: u16,
    /// Set on a multi's part, which draws behind the statics of its cell and priority z (`block_objects`).
    pub part: Option<PartInfo>,
}

impl PlacedTile {
    /// The 8x8 map block of its own cell, which indexes it.
    pub fn block(&self) -> (u32, u32) {
        cell_block(self.x, self.y)
    }

    /// Whether the readers show it: every tile but a hidden part, which only with `show_hidden_parts`.
    pub fn shown(&self, show_hidden_parts: bool) -> bool {
        self.part.is_none_or(|part| !part.hidden || show_hidden_parts)
    }
}

/// The 8x8 map block of the cell (`x`, `y`).
fn cell_block(x: u16, y: u16) -> (u32, u32) {
    (u32::from(x) / MAP_STORAGE_BLOCK_TILE_DIM, u32::from(y) / MAP_STORAGE_BLOCK_TILE_DIM)
}

/// The cell and z of the part `part` of a multi anchored on the cell (`x`, `y`) at `z`.
fn part_place(x: u16, y: u16, z: i16, part: &MultiPart) -> (i32, i32, i32) {
    (i32::from(x) + i32::from(part.x), i32::from(y) + i32::from(part.y), i32::from(z) + i32::from(part.z))
}

impl PlacedObject {
    /// Its tiles under the id `owner`, a multi's expanded with the definitions `multis`: an item's one tile at its own
    /// cell, a multi's parts each at its own (none for a multi `multis` lacks), none for a kind without tiles. A
    /// hidden object's tiles are drawn in `HIDDEN_ITEM_HUE`, for every reader alike.
    fn tiles<'a>(&'a self, owner: PlacedId, multis: Option<&'a MultiDefinitions>)
        -> impl Iterator<Item = PlacedTile> + 'a {
        let hue = if self.flags.hidden() { HIDDEN_ITEM_HUE } else { self.hue };
        let tile = move |x, y, z, graphic, part| PlacedTile { owner, x, y, z, graphic, hue, part };
        let (item, parts) = match self.kind {
            PlacedKind::Item { graphic } => (Some(tile(self.x, self.y, self.z, graphic, None)), &[][..]),
            PlacedKind::Multi { multi_id } =>
                (None, multis.and_then(|multis| multis.parts(multi_id)).unwrap_or_default()),
            PlacedKind::Mobile { .. } | PlacedKind::Light { .. } | PlacedKind::Effect(_) => (None, &[][..]),
        };
        // A part off the u16 cells or the i16 z, which `PlacedContext::check` refuses, is left out.
        item.into_iter().chain(parts.iter().filter_map(move |part| {
            let (x, y, z) = part_place(self.x, self.y, self.z, part);
            let (x, y, z) = (u16::try_from(x).ok()?, u16::try_from(y).ok()?, i16::try_from(z).ok()?);
            Some(tile(x, y, z, part.item_id, Some(PartInfo { hidden: !part.drawn })))
        }))
    }

    /// How many tiles it expands to with the definitions `multis` (`tiles`), once checked.
    pub(crate) fn tile_count(&self, multis: Option<&MultiDefinitions>) -> usize {
        match self.kind {
            PlacedKind::Item { .. } => 1,
            PlacedKind::Multi { multi_id } => multis.and_then(|multis| multis.parts(multi_id)).map_or(0, <[_]>::len),
            PlacedKind::Mobile { .. } | PlacedKind::Light { .. } | PlacedKind::Effect(_) => 0,
        }
    }
}

/// What the store checks objects against, set once the map packages, the statics stores and the tile data are open
/// (`sys_sync_placed_context`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlacedContext {
    /// By map id, `MAX_MAP_INDEX` + 1 of them.
    pub maps: Vec<PlacedMapSlot>,
    /// How many items the tile data holds: the graphics an item can have.
    pub item_count: u32,
    /// The multi definitions (`MultiDefinitionsRes`), shared; none without `multis.uddp`, and then no multi is placed.
    pub multis: Option<Arc<MultiDefinitions>>,
    /// The light.mul ids `world_lights.uddp` holds a shape of, sorted; none without it, and then no light is placed.
    pub light_ids: Option<Vec<u16>>,
    /// The `TerrainTexture.uop` entries of the EC light textures `tex_aux_ec.uddp` holds, sorted; none without it,
    /// and then a light's texture is not checked, as no style draws it.
    pub light_textures: Option<Vec<u16>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlacedMapSlot {
    /// No map package: the map is not open.
    NoMap,
    /// The map package opened but its statics package did not, so the map has no statics store. Every reader of the
    /// placed objects goes through the map's statics store, so nothing placed there would be drawn or walked on.
    NoStatics,
    Open(PlacedMapBounds),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlacedMapBounds {
    /// `MapPlane::size_cells`.
    pub size: MapSizeCells,
    /// The renderer's z band on the map (`MapPlane::z_band`): the client files' -128..=127 on the shipped maps, wider
    /// on a 10-bit map.
    pub z_band: MapZBounds,
}

impl PlacedContext {
    /// The context of the maps open: `NoMap` where `planes` has no plane, `NoStatics` where `statics` has no store,
    /// else the plane's size and z band; the items of the tile data the world analyses read; and the multi definitions
    /// `multis`, the light.mul shapes of `lights` and the EC light textures of `tex_aux`, when loaded.
    pub fn of_world(planes: &MapPlanesRes, statics: &StaticsStoreRes, tilemeta: &TileMetaPackageRes,
        multis: Option<&MultiDefinitionsRes>, lights: Option<&WorldLightsPackageRes>,
        tex_aux: Option<&TexAuxEcPackageRes>) -> Self {
        let maps = (0..=MAX_MAP_INDEX as usize).map(|map| match planes.0.get(map).and_then(Option::as_ref) {
            None => PlacedMapSlot::NoMap,
            Some(_) if statics.0.get(map).is_none_or(Option::is_none) => PlacedMapSlot::NoStatics,
            Some(plane) => PlacedMapSlot::Open(PlacedMapBounds { size: plane.size_cells(), z_band: plane.z_band() }),
        }).collect();
        let item_count = u32::try_from(tilemeta.for_world_analyses().item_tiles().len()).unwrap_or(u32::MAX);
        let ids = |all: &mut dyn Iterator<Item = u32>| {
            let mut ids = all.filter_map(|id| u16::try_from(id).ok()).collect::<Vec<_>>();
            ids.sort_unstable();
            ids.dedup();
            ids
        };
        let light_ids = lights.map(|lights| ids(&mut lights.0.slots().iter().filter(|slot| slot.is_present())
            .map(|slot| slot.light_id)));
        let light_textures = tex_aux.map(|tex_aux| ids(&mut tex_aux.0.light_texture_entries()));
        Self { maps, item_count, multis: multis.map(|multis| multis.0.clone()), light_ids, light_textures }
    }

    /// Whether `object` can be placed: its map is open with its statics; its cell lies inside the map and its z inside
    /// the map's z band, and so does every part of a multi, hidden or not; its graphic is one of the tile data's items,
    /// its multi one of the definitions with parts; a mobile has a body, faces one of the `DIRECTION_COUNT` directions
    /// and is held at a finite clip time, 0 or more; a light is of a light.mul shape, above 0 and at most
    /// `MAX_LIGHT_INTENSITY` times as bright, its texture one of the EC light textures (when they are loaded) and its
    /// sprite scale inside `LIGHT_SPRITE_SCALE_RANGE`; an effect is as `check_effect` says. The flags may be any byte,
    /// a mobile's mount any body.
    pub fn check(&self, object: &PlacedObject) -> Result<(), PlacedError> {
        let map_id = object.map_id;
        let bounds = self.map_bounds(map_id)?;
        let MapSizeCells { width, height } = bounds.size;
        let (x, y, z) = (object.x, object.y, object.z);
        if u32::from(x) >= width || u32::from(y) >= height {
            return Err(PlacedError::OutsideMap { x: i32::from(x), y: i32::from(y), width, height });
        }
        let band = bounds.z_band;
        if !(band.min..=band.max).contains(&z) {
            return Err(PlacedError::ZOutsideBand { z: i32::from(z), map_id, band });
        }
        match object.kind {
            PlacedKind::Item { graphic } if u32::from(graphic) >= self.item_count =>
                Err(PlacedError::UnknownGraphic { graphic, item_count: self.item_count }),
            PlacedKind::Item { .. } => Ok(()),
            PlacedKind::Multi { multi_id } => {
                let multis = self.multis.as_deref().ok_or(PlacedError::NoMultiDefinitions)?;
                let parts = multis.parts(multi_id).ok_or(PlacedError::UnknownMulti(multi_id))?;
                let inside = |cell: i32, side: u32| u32::try_from(cell).is_ok_and(|cell| cell < side);
                for part in parts {
                    let (part_x, part_y, part_z) = part_place(x, y, z, part);
                    if !inside(part_x, width) || !inside(part_y, height) {
                        return Err(PlacedError::PartOutsideMap { multi_id, x: part_x, y: part_y, width, height });
                    }
                    if !(i32::from(band.min)..=i32::from(band.max)).contains(&part_z) {
                        return Err(PlacedError::PartZOutsideBand { multi_id, z: part_z, map_id, band });
                    }
                }
                Ok(())
            }
            PlacedKind::Mobile { body: 0, .. } => Err(PlacedError::NoBody),
            PlacedKind::Mobile { facing, .. } if facing >= DIRECTION_COUNT => Err(PlacedError::NotAFacing(facing)),
            PlacedKind::Mobile { clip_secs, .. } if !clip_secs.valid() => Err(PlacedError::NotAClipTime(clip_secs)),
            PlacedKind::Mobile { .. } => Ok(()),
            PlacedKind::Light { light_id, intensity, texture, scale } => {
                let light_ids = self.light_ids.as_deref().ok_or(PlacedError::NoLightShapes)?;
                if light_ids.binary_search(&light_id).is_err() {
                    return Err(PlacedError::UnknownLight(light_id));
                }
                if !intensity.valid() {
                    return Err(PlacedError::NotALightIntensity(intensity));
                }
                if let (Some(texture), Some(textures)) = (texture, self.light_textures.as_deref())
                    && textures.binary_search(&texture).is_err() {
                    return Err(PlacedError::UnknownLightTexture(texture));
                }
                match scale {
                    Some(scale) if !scale.valid() => Err(PlacedError::NotALightSpriteScale(scale)),
                    _ => Ok(()),
                }
            }
            PlacedKind::Effect(effect) => self.check_effect(object, &effect, bounds),
        }
    }

    /// Whether the placed effect `object`, whose own cell is checked, can play: it has an item of the tile data's or a
    /// particle effect, a flight the item; its mode and its interval lie inside their ranges; and a flight ends
    /// elsewhere than it starts, inside the map and its z band. A particle effect that the effects package lacks is no
    /// error, as the package is read only once it is wanted: the item shows.
    fn check_effect(&self, object: &PlacedObject, effect: &PlacedEffect, bounds: &PlacedMapBounds)
        -> Result<(), PlacedError> {
        let &PlacedEffect { effect: item, parteffect, render_mode, every, flight, .. } = effect;
        if u32::from(item) >= self.item_count {
            return Err(PlacedError::UnknownGraphic { graphic: item, item_count: self.item_count });
        }
        if item == 0 && flight.is_some() {
            return Err(PlacedError::FlightWithoutItem);
        }
        if item == 0 && parteffect == 0 {
            return Err(PlacedError::EffectWithoutForm);
        }
        if render_mode > MAX_EFFECT_RENDER_MODE {
            return Err(PlacedError::NotARenderMode(render_mode));
        }
        if let Some(every) = every.filter(|every| !every.valid()) {
            return Err(PlacedError::NotAnEffectInterval(every));
        }
        let Some(PlacedFlight { to: way, .. }) = flight else {
            return Ok(());
        };
        if way == [0; 3] {
            return Err(PlacedError::FlightWithoutWay);
        }
        let start = [i32::from(object.x), i32::from(object.y), i32::from(object.z)];
        let [x, y, z] = std::array::from_fn(|axis| start[axis].saturating_add(way[axis]));
        let MapSizeCells { width, height } = bounds.size;
        let inside = |cell: i32, side: u32| u32::try_from(cell).is_ok_and(|cell| cell < side);
        if !inside(x, width) || !inside(y, height) {
            return Err(PlacedError::OutsideMap { x, y, width, height });
        }
        let band = bounds.z_band;
        if !(i32::from(band.min)..=i32::from(band.max)).contains(&z) {
            return Err(PlacedError::ZOutsideBand { z, map_id: object.map_id, band });
        }
        Ok(())
    }

    /// The size and z band of the map `map_id`, when it is open with its statics.
    pub fn map_bounds(&self, map_id: u8) -> Result<&PlacedMapBounds, PlacedError> {
        if u32::from(map_id) > MAX_MAP_INDEX {
            return Err(PlacedError::NoSuchMap(map_id));
        }
        match self.maps.get(usize::from(map_id)) {
            Some(PlacedMapSlot::Open(bounds)) => Ok(bounds),
            Some(PlacedMapSlot::NoStatics) => Err(PlacedError::NoStatics(map_id)),
            Some(PlacedMapSlot::NoMap) | None => Err(PlacedError::MapNotOpen(map_id)),
        }
    }
}

/// Why a change of the store was refused; the store is left as it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlacedError {
    /// No context yet (`PlacedObjects::set_context`).
    NotReady,
    /// A map id past `MAX_MAP_INDEX`.
    NoSuchMap(u8),
    MapNotOpen(u8),
    NoStatics(u8),
    /// A cell, as a scene file's row gives it: its x or y may lie before the map.
    OutsideMap { x: i32, y: i32, width: u32, height: u32 },
    ZOutsideBand { z: i32, map_id: u8, band: MapZBounds },
    UnknownGraphic { graphic: u16, item_count: u32 },
    /// A multi with no `multis.uddp` loaded.
    NoMultiDefinitions,
    /// A multi id the definitions give no parts.
    UnknownMulti(u16),
    /// A part of a multi on a cell outside the map: the anchor's plus the part's offsets.
    PartOutsideMap { multi_id: u16, x: i32, y: i32, width: u32, height: u32 },
    PartZOutsideBand { multi_id: u16, z: i32, map_id: u8, band: MapZBounds },
    /// A mobile of body 0, which is none.
    NoBody,
    /// A mobile's facing at or past `DIRECTION_COUNT`.
    NotAFacing(u8),
    /// A mobile's clip time not finite or below 0.
    NotAClipTime(ClipSecs),
    /// A light with no `world_lights.uddp` loaded.
    NoLightShapes,
    /// A light id light.mul has no shape of.
    UnknownLight(u16),
    /// A light's intensity at or below 0, above `MAX_LIGHT_INTENSITY` or not a number.
    NotALightIntensity(LightIntensity),
    /// A light's texture that is not one of the EC light textures.
    UnknownLightTexture(u16),
    /// A light's sprite scale outside `LIGHT_SPRITE_SCALE_RANGE` or not a number.
    NotALightSpriteScale(LightSpriteScale),
    /// An effect with neither an item nor a particle effect.
    EffectWithoutForm,
    /// An effect that flies without an item: a particle effect does not fly.
    FlightWithoutItem,
    /// A flight that ends where it starts.
    FlightWithoutWay,
    /// An effect's mode past `MAX_EFFECT_RENDER_MODE`.
    NotARenderMode(u8),
    /// An effect's interval outside `EFFECT_INTERVAL_SECS` or not a number.
    NotAnEffectInterval(EffectInterval),
    /// The map would hold more than `MAX_PLACED_TILES_PER_MAP` tiles.
    TooManyTiles(u8),
    /// The number as the caller gave it, 0 included; also an id removed earlier in the same batch.
    UnknownId(u64),
    IdsExhausted,
}

impl fmt::Display for PlacedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            PlacedError::NotReady => write!(f, "the map data is still loading"),
            PlacedError::NoSuchMap(map) => write!(f, "map {map} does not exist: map ids run from 0 to {MAX_MAP_INDEX}"),
            PlacedError::MapNotOpen(map) => write!(f, "map {map} is not open: its map package is missing"),
            PlacedError::NoStatics(map) =>
                write!(f, "map {map} has no statics package, so placed objects cannot be drawn there"),
            PlacedError::OutsideMap { x, y, width, height } =>
                write!(f, "cell {x},{y} is outside the map's {width}x{height} cells"),
            PlacedError::ZOutsideBand { z, map_id, band } =>
                write!(f, "z {z} is outside map {map_id}'s {}..={}", band.min, band.max),
            PlacedError::UnknownGraphic { graphic, item_count } =>
                write!(f, "item {graphic:#06X} is past tiledata's {item_count:#06X} items"),
            PlacedError::NoMultiDefinitions => write!(f, "multis cannot be placed: {MULTIS_FILE_NAME} is not in \
                udd_path (pack it with udd-cli pack pack-multis)"),
            PlacedError::UnknownMulti(multi_id) => write!(f, "multi {multi_id:#06X} has no parts in {MULTIS_FILE_NAME}"),
            PlacedError::PartOutsideMap { multi_id, x, y, width, height } => write!(f,
                "multi {multi_id:#06X} has a part on the cell {x},{y}, outside the map's {width}x{height} cells"),
            PlacedError::PartZOutsideBand { multi_id, z, map_id, band } => write!(f,
                "multi {multi_id:#06X} has a part at z {z}, outside map {map_id}'s {}..={}", band.min, band.max),
            PlacedError::NoBody => write!(f, "a mobile needs a body: body 0 is none"),
            PlacedError::NotAFacing(facing) => write!(f, "facing {facing} is not a direction: facings run from 0 \
                (north) to {} (north-west)", DIRECTION_COUNT - 1),
            PlacedError::NotAClipTime(clip_secs) => write!(f, "clip time {} is not a time: it is a finite number of \
                seconds, 0 or more", clip_secs.get()),
            PlacedError::NoLightShapes => write!(f, "lights cannot be placed: world_lights.uddp is not in udd_path \
                (pack it with udd-cli pack pack-lights)"),
            PlacedError::UnknownLight(light_id) => write!(f, "light {light_id} is not one of light.mul's lights: \
                world_lights.uddp has no shape {light_id}"),
            PlacedError::NotALightIntensity(intensity) => write!(f, "light intensity {} is not one: it is a number \
                above 0 and at most {MAX_LIGHT_INTENSITY}, {NEUTRAL_LIGHT_INTENSITY} the light as it comes",
                intensity.get()),
            PlacedError::UnknownLightTexture(texture) => write!(f, "light texture {texture} is not one of the EC light \
                textures tex_aux_ec.uddp holds (the TerrainTexture.uop entries the tileart's lights name)"),
            PlacedError::NotALightSpriteScale(scale) => write!(f, "light scale {} is outside {}..={}", scale.get(),
                LIGHT_SPRITE_SCALE_RANGE.start(), LIGHT_SPRITE_SCALE_RANGE.end()),
            PlacedError::EffectWithoutForm => write!(f, "an effect needs `effect`, an animated item, or `parteffect`, \
                a particle effect"),
            PlacedError::FlightWithoutItem => write!(f, "a flight needs `effect`, the animated item that flies"),
            PlacedError::FlightWithoutWay => write!(f, "the flight ends where it starts"),
            PlacedError::NotARenderMode(mode) => write!(f, "render mode {mode} is not 0 to {MAX_EFFECT_RENDER_MODE}"),
            PlacedError::NotAnEffectInterval(every) => write!(f, "`every` {} is not {} to {} seconds", every.get(),
                EFFECT_INTERVAL_SECS.start(), EFFECT_INTERVAL_SECS.end()),
            PlacedError::TooManyTiles(map) => write!(f, "map {map} would hold more than {MAX_PLACED_TILES_PER_MAP} \
                placed tiles, the most a map holds (an item is one tile, a multi one per part)"),
            PlacedError::UnknownId(id) => write!(f, "no placed object has the id {id}"),
            PlacedError::IdsExhausted => write!(f, "no local ids are left for placed objects"),
        }
    }
}

/// One change of a batch (`PlacedObjects::apply`).
#[derive(Clone, Copy, Debug)]
pub enum PlacedChange {
    /// A new object, under a new local id.
    Place(PlacedObject),
    /// An object to another place, any kind, any source: it goes last among its new cell's equals.
    MoveTo { id: PlacedId, map_id: u8, x: u16, y: u16, z: i16 },
    Remove(PlacedId),
}

/// The change of a batch that failed, by its index, and why; the batch changed nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlacedBatchError {
    pub index: usize,
    pub error: PlacedError,
}

impl fmt::Display for PlacedBatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "change {}: {}", self.index, self.error)
    }
}

/// The placed tiles of a map, by block, the objects without tiles, by block too, and the blocks changed.
#[derive(Default)]
struct PlacedMap {
    /// By the 8x8 block of each tile's own cell; each list in arrival order: a place or a move appends, a remove keeps
    /// the others' order, as ClassicUO re-inserts an object after its cell's equals whenever its position is set.
    blocks: HashMap<(u32, u32), Vec<PlacedTile>>,
    /// How many tiles `blocks` holds: at most `MAX_PLACED_TILES_PER_MAP`.
    tiles: usize,
    /// The ids of the objects without tiles (`PlacedKind::has_tiles`), by the 8x8 block of each one's cell, each
    /// list in arrival order as `blocks`'s.
    tileless: HashMap<(u32, u32), Vec<PlacedId>>,
    /// The blocks of both changed.
    changes: BlockChangeLog,
}

/// Puts the object `id` last in its blocks of `maps`, which join `touched` when the block readers read its kind
/// (`PlacedKind::read_by_block_readers`): its tiles, `object` expanded with `multis`, or the id of an object without
/// tiles.
fn index_object(maps: &mut [PlacedMap], id: PlacedId, object: &PlacedObject, multis: Option<&MultiDefinitions>,
    touched: &mut [HashSet<(u32, u32)>]) {
    let map = usize::from(object.map_id);
    if !object.kind.has_tiles() {
        let block = cell_block(object.x, object.y);
        maps[map].tileless.entry(block).or_default().push(id);
        if object.kind.read_by_block_readers() {
            touched[map].insert(block);
        }
        return;
    }
    for tile in object.tiles(id, multis) {
        maps[map].blocks.entry(tile.block()).or_default().push(tile);
        maps[map].tiles += 1;
        touched[map].insert(tile.block());
    }
}

/// Takes the object `id` out of its blocks of `maps`, which join `touched` when the block readers read its kind: its
/// tiles, `object` expanded with `multis`, or the id of an object without tiles; the others keep their order.
fn unindex_object(maps: &mut [PlacedMap], id: PlacedId, object: &PlacedObject, multis: Option<&MultiDefinitions>,
    touched: &mut [HashSet<(u32, u32)>]) {
    let map = usize::from(object.map_id);
    let placed_map = &mut maps[map];
    if !object.kind.has_tiles() {
        let block = cell_block(object.x, object.y);
        if let Some(ids) = placed_map.tileless.get_mut(&block) {
            ids.retain(|kept| *kept != id);
            if ids.is_empty() {
                placed_map.tileless.remove(&block);
            }
        }
        if object.kind.read_by_block_readers() {
            touched[map].insert(block);
        }
        return;
    }
    for block in object.tiles(id, multis).map(|tile| tile.block()).collect::<HashSet<_>>() {
        if let Some(list) = placed_map.blocks.get_mut(&block) {
            let held = list.len();
            list.retain(|kept| kept.owner != id);
            placed_map.tiles -= held - list.len();
            if list.is_empty() {
                placed_map.blocks.remove(&block);
            }
        }
        touched[map].insert(block);
    }
}

/// How many objects of each kind the store holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlacedCounts {
    pub items: usize,
    pub multis: usize,
    pub mobiles: usize,
    pub lights: usize,
    pub effects: usize,
}

impl PlacedCounts {
    fn of(&mut self, kind: PlacedKind) -> &mut usize {
        match kind {
            PlacedKind::Item { .. } => &mut self.items,
            PlacedKind::Multi { .. } => &mut self.multis,
            PlacedKind::Mobile { .. } => &mut self.mobiles,
            PlacedKind::Light { .. } => &mut self.lights,
            PlacedKind::Effect(_) => &mut self.effects,
        }
    }
}

/// The placed objects of every map.
pub struct PlacedObjects {
    objects: HashMap<PlacedId, PlacedObject>,
    counts: PlacedCounts,
    /// By map id, `MAX_MAP_INDEX` + 1 of them.
    maps: Vec<PlacedMap>,
    context: Option<PlacedContext>,
    /// One counter for every map's change log: one batch is one revision.
    revision: u64,
    /// The next local id; never reused.
    next_local: u64,
}

impl Default for PlacedObjects {
    fn default() -> Self {
        Self {
            objects: HashMap::new(),
            counts: PlacedCounts::default(),
            maps: (0..=MAX_MAP_INDEX).map(|_| PlacedMap::default()).collect(),
            context: None,
            revision: 0,
            next_local: LOCAL_ID_BASE,
        }
    }
}

impl PlacedObjects {
    /// Sets what the store checks objects against. The multi definitions load once, with the content, before a multi
    /// can be placed; should they change all the same, every multi is expanded again with them, in one revision.
    pub fn set_context(&mut self, context: PlacedContext) {
        let old = self.context.replace(context).and_then(|old| old.multis);
        let new = self.context.as_ref().and_then(|context| context.multis.clone());
        if self.counts.multis == 0 || old == new {
            return;
        }
        let mut ids = self.objects.iter().filter(|(_, object)| matches!(object.kind, PlacedKind::Multi { .. }))
            .map(|(id, _)| *id).collect::<Vec<_>>();
        ids.sort_unstable();
        let mut touched = vec![HashSet::new(); self.maps.len()];
        for id in ids {
            let object = self.objects[&id];
            unindex_object(&mut self.maps, id, &object, old.as_deref(), &mut touched);
            index_object(&mut self.maps, id, &object, new.as_deref(), &mut touched);
        }
        self.record(&touched);
    }

    pub fn context(&self) -> Option<&PlacedContext> {
        self.context.as_ref()
    }

    /// The multi definitions of the context.
    fn multis(&self) -> Option<&MultiDefinitions> {
        self.context.as_ref()?.multis.as_deref()
    }

    /// Checks every change against the store as the changes before it leave it, then applies them all with one
    /// revision and one log record per map of the blocks touched. On an error nothing changes. Returns the new ids of
    /// the `Place` changes, in order.
    pub fn apply(&mut self, changes: Vec<PlacedChange>) -> Result<Vec<PlacedId>, PlacedBatchError> {
        self.check_batch(&changes)?;
        Ok(self.commit(changes))
    }

    pub fn place(&mut self, object: PlacedObject) -> Result<PlacedId, PlacedError> {
        let placed = self.apply(vec![PlacedChange::Place(object)]).map_err(|failed| failed.error)?;
        Ok(placed[0])
    }

    pub fn move_to(&mut self, id: PlacedId, map_id: u8, x: u16, y: u16, z: i16) -> Result<(), PlacedError> {
        self.apply(vec![PlacedChange::MoveTo { id, map_id, x, y, z }]).map_err(|failed| failed.error)?;
        Ok(())
    }

    pub fn remove(&mut self, id: PlacedId) -> Result<(), PlacedError> {
        self.apply(vec![PlacedChange::Remove(id)]).map_err(|failed| failed.error)?;
        Ok(())
    }

    /// Removes every object of `source` in one batch; returns how many.
    pub fn remove_source(&mut self, source: PlacedSource) -> usize {
        self.remove_matching(|object| object.source == source)
    }

    /// Removes every object `matches` picks, in one batch; returns how many.
    pub fn remove_matching(&mut self, matches: impl Fn(&PlacedObject) -> bool) -> usize {
        let mut ids = self.objects.iter().filter(|(_, object)| matches(object)).map(|(id, _)| *id).collect::<Vec<_>>();
        ids.sort_unstable();
        let removed = ids.len();
        self.commit(ids.into_iter().map(PlacedChange::Remove).collect());
        removed
    }

    pub fn get(&self, id: PlacedId) -> Option<&PlacedObject> {
        self.objects.get(&id)
    }

    /// The bounds of the cells of the parts of the placed multi `id` the readers show (`PlacedTile::shown`): a
    /// building's footprint. None for an item, an id not held, or a multi none of whose parts show.
    pub fn multi_footprint(&self, id: PlacedId, show_hidden_parts: bool) -> Option<IRect> {
        let object = self.objects.get(&id)?;
        let PlacedKind::Multi { multi_id } = object.kind else {
            return None;
        };
        self.multis()?.shown_parts(multi_id, show_hidden_parts)
            .map(|part| {
                let (x, y, _) = part_place(object.x, object.y, object.z, part);
                IVec2::new(x, y)
            })
            .fold(None, |bounds: Option<IRect>, cell| Some(bounds.map_or(IRect::from_corners(cell, cell),
                |bounds| bounds.union_point(cell))))
    }

    pub fn len(&self) -> usize {
        self.objects.len()
    }

    pub fn counts(&self) -> PlacedCounts {
        self.counts
    }

    /// Moves on at every batch that changed something, on any map.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Whether the placed tiles, or the objects without tiles that the block readers read
    /// (`PlacedKind::read_by_block_readers`), of any of the cells `read` of the map `map_id` may have changed after
    /// `revision` (`BlockChangeLog::changed_after`, whose answers hold only for revisions read on the same map).
    pub fn changed_after(&self, map_id: u32, revision: u64, read: AtlasCells) -> bool {
        self.map(map_id).is_some_and(|map| map.changes.changed_after(revision, read))
    }

    /// The placed tiles of the cell (`x`, `y`) of the map `map_id`, in arrival order.
    pub fn cell_tiles(&self, map_id: u32, x: u16, y: u16) -> impl Iterator<Item = &PlacedTile> {
        let (block_x, block_y) = cell_block(x, y);
        self.block_tiles(map_id, block_x, block_y).iter().filter(move |tile| (tile.x, tile.y) == (x, y))
    }

    /// The placed tiles of the block (`block_x`, `block_y`) of the map `map_id`, in arrival order.
    fn block_tiles(&self, map_id: u32, block_x: u32, block_y: u32) -> &[PlacedTile] {
        self.map(map_id).and_then(|map| map.blocks.get(&(block_x, block_y))).map_or(&[], Vec::as_slice)
    }

    /// Copies of the placed tiles of the `cells` of the map `map_id`, for the readers off the main thread: block by
    /// block, each block's in arrival order.
    pub fn tiles_in(&self, map_id: u32, cells: AtlasCells) -> Vec<PlacedTile> {
        let Some(map) = self.map(map_id) else {
            return Vec::new();
        };
        let in_cells = |tile: &&PlacedTile| cells.contains(UVec2::new(u32::from(tile.x), u32::from(tile.y)));
        let mut tiles = Vec::new();
        for_blocks_in(&map.blocks, cells, |list| tiles.extend(list.iter().filter(in_cells)));
        tiles
    }

    /// The objects without tiles (`PlacedKind::has_tiles`) on the `cells` of the map `map_id`, with their ids: block
    /// by block, each block's in arrival order.
    pub fn tileless_in(&self, map_id: u32, cells: AtlasCells) -> Vec<(PlacedId, &PlacedObject)> {
        let Some(map) = self.map(map_id) else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for_blocks_in(&map.tileless, cells, |ids| found.extend(ids.iter().filter_map(|id| {
            let object = self.objects.get(id)?;
            cells.contains(UVec2::new(u32::from(object.x), u32::from(object.y))).then_some((*id, object))
        })));
        found
    }

    /// The lights (`PlacedKind::Light`) on the `cells` of the map `map_id`, in `tileless_in`'s order, as the light
    /// collectors read them.
    pub fn lights_in(&self, map_id: u32, cells: AtlasCells) -> Vec<PlacedLight> {
        self.tileless_in(map_id, cells).into_iter().filter_map(|(id, object)| match object.kind {
            PlacedKind::Light { light_id, intensity, texture, scale } => Some(PlacedLight { id, x: u32::from(object.x),
                y: u32::from(object.y), z: object.z, hue: object.hue, light_id, intensity, texture, scale }),
            _ => None,
        }).collect()
    }

    fn map(&self, map_id: u32) -> Option<&PlacedMap> {
        self.maps.get(usize::try_from(map_id).ok()?)
    }

    fn check_object(&self, object: &PlacedObject) -> Result<(), PlacedError> {
        self.context.as_ref().ok_or(PlacedError::NotReady)?.check(object)
    }

    /// Checks each of the `changes` against the store as the changes before it leave it, the tiles of each map
    /// included (`MAX_PLACED_TILES_PER_MAP`).
    fn check_batch(&self, changes: &[PlacedChange]) -> Result<(), PlacedBatchError> {
        // The objects the changes so far moved (`Some`) or removed (`None`), and the tiles each map then holds.
        let mut changed: HashMap<PlacedId, Option<PlacedObject>> = HashMap::new();
        let mut tiles = self.maps.iter().map(|map| map.tiles).collect::<Vec<_>>();
        let held = |id: PlacedId, changed: &HashMap<PlacedId, Option<PlacedObject>>| {
            changed.get(&id).map_or_else(|| self.objects.get(&id).copied(), |object| *object)
                .ok_or(PlacedError::UnknownId(id.get()))
        };
        let multis = self.multis();
        let mut next_local = self.next_local;
        for (index, change) in changes.iter().enumerate() {
            let failed = |error| PlacedBatchError { index, error };
            let (gone, added) = match *change {
                PlacedChange::Place(object) => {
                    self.check_object(&object).map_err(failed)?;
                    if next_local > MAX_PLACED_ID {
                        return Err(failed(PlacedError::IdsExhausted));
                    }
                    next_local += 1;
                    (None, Some(object))
                }
                PlacedChange::MoveTo { id, map_id, x, y, z } => {
                    let object = held(id, &changed).map_err(failed)?;
                    let moved = PlacedObject { map_id, x, y, z, ..object };
                    self.check_object(&moved).map_err(failed)?;
                    changed.insert(id, Some(moved));
                    (Some(object), Some(moved))
                }
                PlacedChange::Remove(id) => {
                    let object = held(id, &changed).map_err(failed)?;
                    changed.insert(id, None);
                    (Some(object), None)
                }
            };
            if let Some(object) = gone {
                let map_tiles = &mut tiles[usize::from(object.map_id)];
                *map_tiles = map_tiles.saturating_sub(object.tile_count(multis));
            }
            if let Some(object) = added {
                let map_tiles = &mut tiles[usize::from(object.map_id)];
                *map_tiles += object.tile_count(multis);
                if *map_tiles > MAX_PLACED_TILES_PER_MAP {
                    return Err(failed(PlacedError::TooManyTiles(object.map_id)));
                }
            }
        }
        Ok(())
    }

    /// Applies the checked `changes`, with one revision and one record per map of the blocks they touched; an empty
    /// batch keeps the revision. Returns the new ids of the `Place` changes, in order.
    fn commit(&mut self, changes: Vec<PlacedChange>) -> Vec<PlacedId> {
        if changes.is_empty() {
            return Vec::new();
        }
        let mut touched = vec![HashSet::new(); self.maps.len()];
        let mut placed = Vec::new();
        for change in changes {
            match change {
                PlacedChange::Place(object) => {
                    let id = PlacedId::new(self.next_local).expect("local ids start above 0");
                    self.next_local += 1;
                    self.insert(id, object, &mut touched);
                    placed.push(id);
                }
                PlacedChange::MoveTo { id, map_id, x, y, z } => {
                    if let Some(object) = self.take(id, &mut touched) {
                        self.insert(id, PlacedObject { map_id, x, y, z, ..object }, &mut touched);
                    }
                }
                PlacedChange::Remove(id) => {
                    self.take(id, &mut touched);
                }
            }
        }
        self.record(&touched);
        placed
    }

    /// Moves on to a new revision, with one log record per map of the blocks `touched`.
    fn record(&mut self, touched: &[HashSet<(u32, u32)>]) {
        self.revision += 1;
        for (map, blocks) in self.maps.iter_mut().zip(touched) {
            map.changes.record(self.revision, Some(blocks));
        }
    }

    /// Adds `object` under `id`, last in its blocks, which join `touched`.
    fn insert(&mut self, id: PlacedId, object: PlacedObject, touched: &mut [HashSet<(u32, u32)>]) {
        let multis = self.context.as_ref().and_then(|context| context.multis.as_deref());
        index_object(&mut self.maps, id, &object, multis, touched);
        *self.counts.of(object.kind) += 1;
        self.objects.insert(id, object);
    }

    /// Takes the object `id` out, and out of its blocks, which join `touched`; the others there keep their order.
    fn take(&mut self, id: PlacedId, touched: &mut [HashSet<(u32, u32)>]) -> Option<PlacedObject> {
        let object = self.objects.remove(&id)?;
        let multis = self.context.as_ref().and_then(|context| context.multis.as_deref());
        unindex_object(&mut self.maps, id, &object, multis, touched);
        *self.counts.of(object.kind) -= 1;
        Some(object)
    }
}

/// Calls `each` with the lists of `blocks`, by 8x8 map block, whose blocks hold some of the `cells`: found from the
/// cells' blocks, in their order, or from the blocks held, whichever are fewer (a far zoom's chunk covers thousands).
fn for_blocks_in<T>(blocks: &HashMap<(u32, u32), Vec<T>>, cells: AtlasCells, mut each: impl FnMut(&[T])) {
    let (min, max) = (cells.min / MAP_STORAGE_BLOCK_TILE_DIM, cells.max / MAP_STORAGE_BLOCK_TILE_DIM);
    let blocks_in_cells = u64::from(max.x - min.x + 1) * u64::from(max.y - min.y + 1);
    if blocks_in_cells <= blocks.len() as u64 {
        for block_y in min.y..=max.y {
            for block_x in min.x..=max.x {
                if let Some(list) = blocks.get(&(block_x, block_y)) {
                    each(list);
                }
            }
        }
    } else {
        let held = |block: &(u32, u32)| (min.x..=max.x).contains(&block.0) && (min.y..=max.y).contains(&block.1);
        for (_, list) in blocks.iter().filter(|(block, _)| held(block)) {
            each(list);
        }
    }
}

/// One object of a map block as the readers of the map's statics on the main thread see it (`block_objects`): a map
/// static or a placed tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockObject {
    pub x: u32,
    pub y: u32,
    pub z: i16,
    pub graphic: u16,
    pub hue: u16,
}

/// The objects of the block (`block_x`, `block_y`) of the map `map_id`, in the order the static chunks draw them: the
/// parts of multis there, then its statics from `statics`, then its placed items, the placed tiles each in arrival
/// order, and the hidden parts only with `show_hidden_parts` (`PlacedTile::shown`). Of equals on a cell and priority
/// z, a part then draws behind the statics and an item in front, as in ClassicUO, which inserts a multi's part before
/// the first object of its priority that is not land. A block whose statics cannot be read gives its placed tiles
/// alone.
pub fn block_objects<'a>(
    statics: &'a mut LazyStaticsStore,
    placed: &'a PlacedObjects,
    map_id: u32,
    (block_x, block_y): (u32, u32),
    show_hidden_parts: bool,
) -> impl Iterator<Item = BlockObject> + 'a {
    let (first_x, first_y) = (block_x * MAP_STORAGE_BLOCK_TILE_DIM, block_y * MAP_STORAGE_BLOCK_TILE_DIM);
    let map_statics = statics.block_tiles(block_x, block_y).unwrap_or_default();
    let placed_tiles = placed.block_tiles(map_id, block_x, block_y);
    let placed_object =
        |tile: &PlacedTile| BlockObject { x: u32::from(tile.x), y: u32::from(tile.y), z: tile.z, graphic: tile.graphic,
            hue: tile.hue };
    let parts = placed_tiles.iter().filter(move |tile| tile.part.is_some() && tile.shown(show_hidden_parts));
    parts.map(placed_object)
        .chain(map_statics.iter()
            .map(move |tile| BlockObject { x: first_x + u32::from(tile.x_offset()),
                y: first_y + u32::from(tile.y_offset()), z: tile.z(), graphic: tile.graphic, hue: tile.hue }))
        .chain(placed_tiles.iter().filter(|tile| tile.part.is_none()).map(placed_object))
}

/// The placed objects of the world, which every source changes and every static reader reads.
#[derive(Resource, Default)]
pub struct PlacedObjectsRes(pub PlacedObjects);

/// Sets the store's context once the map packages, the statics stores and the tile data are open, with the multi
/// definitions, the light.mul shapes and the EC light textures when their packages loaded, and again when they change.
pub fn sys_sync_placed_context(
    planes: Option<Res<MapPlanesRes>>,
    statics: Option<Res<StaticsStoreRes>>,
    tilemeta: Option<Res<TileMetaPackageRes>>,
    multis: Option<Res<MultiDefinitionsRes>>,
    lights: (Option<Res<WorldLightsPackageRes>>, Option<Res<TexAuxEcPackageRes>>),
    mut placed: ResMut<PlacedObjectsRes>,
) {
    let (Some(planes), Some(statics), Some(tilemeta)) = (planes, statics, tilemeta) else {
        return;
    };
    let (lights, tex_aux) = lights;
    let optional_changed = multis.as_ref().is_some_and(|multis| multis.is_changed())
        || lights.as_ref().is_some_and(|lights| lights.is_changed())
        || tex_aux.as_ref().is_some_and(|tex_aux| tex_aux.is_changed());
    if placed.0.context().is_some()
        && !(planes.is_changed() || statics.is_changed() || tilemeta.is_changed() || optional_changed) {
        return;
    }
    let context = PlacedContext::of_world(&planes, &statics, &tilemeta, multis.as_deref(), lights.as_deref(),
        tex_aux.as_deref());
    // Set only when it differs: the land streaming changes the map planes often.
    if placed.0.context() != Some(&context) {
        placed.0.set_context(context);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const MAP_WIDTH: u32 = 6144;
    const MAP_HEIGHT: u32 = 4096;
    const ITEM_COUNT: u32 = 0x4000;
    /// Map 3's band in the tests: a 10-bit map's.
    const WIDE_BAND: MapZBounds = MapZBounds { min: -128, max: 511 };
    const WIDE_MAP: u8 = 3;
    const BLOCK: u16 = MAP_STORAGE_BLOCK_TILE_DIM as u16;

    fn open(z_band: MapZBounds) -> PlacedMapSlot {
        PlacedMapSlot::Open(PlacedMapBounds { size: MapSizeCells { width: MAP_WIDTH, height: MAP_HEIGHT }, z_band })
    }

    /// A house of `HOUSE`: two floor tiles at the anchor's z and a wall on the floor's east, 20 up, one tile the
    /// client does not draw in between.
    pub(crate) const HOUSE: u16 = 0x64;
    const FLOOR: u16 = 0x0519;
    const WALL: u16 = 0x0006;
    const HIDDEN_PART: u16 = 0x0001;
    fn house_parts() -> Vec<MultiPart> {
        let part = |item_id, x, y, z, drawn| MultiPart { item_id, x, y, z, drawn };
        vec![part(FLOOR, 0, 0, 0, true), part(FLOOR, 1, 0, 0, true), part(HIDDEN_PART, 1, 0, 0, false),
            part(WALL, 2, -1, 20, true)]
    }

    /// The definitions of the tests: the house alone.
    pub(crate) fn definitions(parts: Vec<MultiPart>) -> Arc<MultiDefinitions> {
        Arc::new(MultiDefinitions::from_parts([(HOUSE, parts)]))
    }

    /// The last light.mul id of the shipped client, and the one id below it the client has no shape of.
    const LAST_LIGHT_ID: u16 = 55;
    pub(crate) const ABSENT_LIGHT_ID: u16 = 43;
    /// The EC light textures of the shipped client (`TerrainTexture.uop` entries).
    pub(crate) const SHIPPED_LIGHT_TEXTURES: [u16; 30] =
        [1, 2, 3, 4, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 17, 23, 25, 26, 27, 28, 29, 32, 33, 34, 35, 36, 37, 38, 39,
            40];

    /// The light.mul ids of the shipped client: 0 to `LAST_LIGHT_ID` but `ABSENT_LIGHT_ID`.
    pub(crate) fn shipped_light_ids() -> Vec<u16> {
        (0..=LAST_LIGHT_ID).filter(|id| *id != ABSENT_LIGHT_ID).collect()
    }

    /// The shipped client's light.mul shapes and EC light textures, as `PlacedContext::of_world` reads them.
    pub(crate) fn shipped_lights() -> (Option<Vec<u16>>, Option<Vec<u16>>) {
        (Some(shipped_light_ids()), Some(SHIPPED_LIGHT_TEXTURES.to_vec()))
    }

    /// Map 0 of the client files' band, map 1 not open, map 2 without statics, map 3 of a 10-bit map's band; the
    /// house's definitions; the shipped client's lights.
    fn context() -> PlacedContext {
        let (light_ids, light_textures) = shipped_lights();
        PlacedContext { maps: vec![open(MapZBounds::CLIENT_FILES), PlacedMapSlot::NoMap, PlacedMapSlot::NoStatics,
            open(WIDE_BAND)], item_count: ITEM_COUNT, multis: Some(definitions(house_parts())), light_ids,
            light_textures }
    }

    fn store() -> PlacedObjects {
        let mut store = PlacedObjects::default();
        store.set_context(context());
        store
    }

    /// A store whose map 0 alone is open, `side` cells square, of the client files' band, with tiledata of
    /// `item_count` items: for the readers' tests.
    pub(crate) fn store_of_map(side: u32, item_count: u32) -> PlacedObjects {
        store_of_map_with(side, item_count, None)
    }

    /// `store_of_map` with the multi definitions `multis`, and the shipped client's lights.
    pub(crate) fn store_of_map_with(side: u32, item_count: u32, multis: Option<Arc<MultiDefinitions>>)
        -> PlacedObjects {
        let mut store = PlacedObjects::default();
        let (light_ids, light_textures) = shipped_lights();
        store.set_context(PlacedContext { maps: vec![PlacedMapSlot::Open(PlacedMapBounds {
            size: MapSizeCells { width: side, height: side }, z_band: MapZBounds::CLIENT_FILES })], item_count,
            multis, light_ids, light_textures });
        store
    }

    /// The item `graphic` on the map `map_id` at (`x`, `y`, `z`), unhued, from the control socket.
    pub(crate) fn item(map_id: u8, x: u16, y: u16, z: i16, graphic: u16) -> PlacedObject {
        PlacedObject { source: PlacedSource::Control, map_id, x, y, z, hue: 0, flags: ObjectFlags::default(),
            kind: PlacedKind::Item { graphic } }
    }

    /// The multi `multi_id` anchored on the map `map_id` at (`x`, `y`, `z`), unhued, from the control socket.
    pub(crate) fn multi(map_id: u8, x: u16, y: u16, z: i16, multi_id: u16) -> PlacedObject {
        PlacedObject { kind: PlacedKind::Multi { multi_id }, ..item(map_id, x, y, z, 0) }
    }

    /// The mobile `body` on the map `map_id` at (`x`, `y`, `z`), facing north, on foot, at the start of its clip,
    /// unhued, from the control socket.
    pub(crate) fn mobile(map_id: u8, x: u16, y: u16, z: i16, body: u16) -> PlacedObject {
        let kind = PlacedKind::Mobile { body, facing: 0, mount: 0, clip_secs: ClipSecs::default() };
        PlacedObject { kind, ..item(map_id, x, y, z, 0) }
    }

    /// The light `light_id` on the map `map_id` at (`x`, `y`, `z`), as it comes (unhued, the intensity neutral, the
    /// light id's texture and scale), from the control socket.
    pub(crate) fn light(map_id: u8, x: u16, y: u16, z: i16, light_id: u16) -> PlacedObject {
        let kind = PlacedKind::Light { light_id, intensity: LightIntensity::default(), texture: None, scale: None };
        PlacedObject { kind, ..item(map_id, x, y, z, 0) }
    }

    /// The effect `effect` on the map `map_id` at (`x`, `y`, `z`), unhued, from the control socket.
    pub(crate) fn placed_effect(map_id: u8, x: u16, y: u16, z: i16, effect: PlacedEffect) -> PlacedObject {
        PlacedObject { kind: PlacedKind::Effect(effect), ..item(map_id, x, y, z, 0) }
    }

    /// The ids of the objects without tiles on the `cells` of the map `map_id`, as `tileless_in` gives them.
    fn tileless_ids(store: &PlacedObjects, map_id: u32, cells: AtlasCells) -> Vec<PlacedId> {
        store.tileless_in(map_id, cells).into_iter().map(|(id, _)| id).collect()
    }

    fn cell(x: u16, y: u16) -> AtlasCells {
        let cell = UVec2::new(u32::from(x), u32::from(y));
        AtlasCells::new(cell, cell)
    }

    fn owners(store: &PlacedObjects, map_id: u32, x: u16, y: u16) -> Vec<PlacedId> {
        store.cell_tiles(map_id, x, y).map(|tile| tile.owner).collect()
    }

    /// The store's state that a refused change must leave as it was.
    fn state(store: &PlacedObjects) -> (usize, u64, u64, Vec<(usize, usize)>, Vec<usize>) {
        (store.len(), store.revision(), store.next_local,
            store.maps.iter().map(|map| (map.blocks.len(), map.tileless.len())).collect(),
            store.maps.iter().map(|map| map.changes.len()).collect())
    }

    #[test]
    fn local_ids_start_at_the_local_base_and_rise() {
        let mut store = store();
        let first = store.place(item(0, 10, 10, 0, 1)).unwrap();
        let second = store.place(item(0, 10, 10, 0, 1)).unwrap();
        assert_eq!((first.get(), second.get()), (LOCAL_ID_BASE, LOCAL_ID_BASE + 1));
        store.remove(second).unwrap();
        assert_eq!(store.place(item(0, 10, 10, 0, 1)).unwrap().get(), LOCAL_ID_BASE + 2, "never reused");
        assert_eq!(size_of::<Option<PlacedId>>(), size_of::<u64>(), "no id is 0");
    }

    /// A batch that runs out of local ids part way fails at the first place past the last id, and changes nothing.
    #[test]
    fn a_batch_past_the_last_local_id_changes_nothing() {
        let mut store = store();
        store.next_local = MAX_PLACED_ID - 1;
        let before = state(&store);
        let changes = (0..3).map(|x| PlacedChange::Place(item(0, 10 + x, 10, 0, 1))).collect::<Vec<_>>();
        assert_eq!(store.apply(changes.clone()),
            Err(PlacedBatchError { index: 2, error: PlacedError::IdsExhausted }));
        assert_eq!(state(&store), before);
        assert_eq!(store.cell_tiles(0, 10, 10).count(), 0);
        let ids = store.apply(changes[..2].to_vec()).unwrap();
        assert_eq!(ids.iter().map(|id| id.get()).collect::<Vec<_>>(), [MAX_PLACED_ID - 1, MAX_PLACED_ID]);
        assert_eq!(store.place(item(0, 20, 10, 0, 1)), Err(PlacedError::IdsExhausted));
    }

    #[test]
    fn place_refuses_what_it_cannot_draw_and_changes_nothing() {
        let mut waiting = PlacedObjects::default();
        assert_eq!(waiting.place(item(0, 10, 10, 0, 1)), Err(PlacedError::NotReady));
        assert_eq!(PlacedError::NotReady.to_string(), "the map data is still loading");
        assert_eq!(state(&waiting), state(&PlacedObjects::default()));

        let mut store = store();
        let before = state(&store);
        for (object, error, message) in [
            (item(1, 10, 10, 0, 1), PlacedError::MapNotOpen(1), "map 1 is not open: its map package is missing"),
            (item(6, 10, 10, 0, 1), PlacedError::NoSuchMap(6), "map 6 does not exist: map ids run from 0 to 5"),
            (item(4, 10, 10, 0, 1), PlacedError::MapNotOpen(4), "map 4 is not open: its map package is missing"),
            (item(2, 10, 10, 0, 1), PlacedError::NoStatics(2),
                "map 2 has no statics package, so placed objects cannot be drawn there"),
            (item(0, 6144, 10, 0, 1), PlacedError::OutsideMap { x: 6144, y: 10, width: MAP_WIDTH, height: MAP_HEIGHT },
                "cell 6144,10 is outside the map's 6144x4096 cells"),
            (item(0, 10, 4096, 0, 1), PlacedError::OutsideMap { x: 10, y: 4096, width: MAP_WIDTH, height: MAP_HEIGHT },
                "cell 10,4096 is outside the map's 6144x4096 cells"),
            (item(0, 10, 10, 0, 0x5000), PlacedError::UnknownGraphic { graphic: 0x5000, item_count: ITEM_COUNT },
                "item 0x5000 is past tiledata's 0x4000 items"),
        ] {
            assert_eq!(store.place(object), Err(error));
            assert_eq!(error.to_string(), message);
            assert_eq!(state(&store), before);
        }
        // The last item and any flags byte are fine.
        let flagged = PlacedObject { flags: ObjectFlags(u8::MAX), ..item(0, 6143, 4095, 0, 0x3FFF) };
        assert!(store.place(flagged).is_ok());
    }

    #[test]
    fn the_z_band_is_the_maps_own() {
        let mut store = store();
        for z in [128, -129] {
            assert_eq!(store.place(item(0, 10, 10, z, 1)),
                Err(PlacedError::ZOutsideBand { z: i32::from(z), map_id: 0, band: MapZBounds::CLIENT_FILES }));
        }
        assert_eq!(store.place(item(0, 10, 10, 128, 1)).unwrap_err().to_string(),
            "z 128 is outside map 0's -128..=127");
        assert_eq!(store.len(), 0);
        for z in [127, -128] {
            assert!(store.place(item(0, 10, 10, z, 1)).is_ok());
        }
        assert!(store.place(item(WIDE_MAP, 10, 10, 128, 1)).is_ok());
        assert!(store.place(item(WIDE_MAP, 10, 10, 511, 1)).is_ok());
        assert!(store.place(item(WIDE_MAP, 10, 10, 512, 1)).is_err());
    }

    /// A 64 x 64 fill on the block grid is one revision and 64 log entries, not 4096.
    #[test]
    fn a_batch_is_one_revision_and_one_record_per_block() {
        const FILL: u16 = 64;
        const ORIGIN: u16 = 64;
        let mut store = store();
        let changes = (ORIGIN..ORIGIN + FILL).flat_map(|y| (ORIGIN..ORIGIN + FILL)
            .map(move |x| PlacedChange::Place(item(0, x, y, 0, 1)))).collect::<Vec<_>>();
        let ids = store.apply(changes).unwrap();
        assert_eq!((ids.len(), store.len(), store.revision()), (4096, 4096, 1));
        assert_eq!(store.maps[0].changes.len(), usize::from((FILL / BLOCK) * (FILL / BLOCK)));
        assert!(store.changed_after(0, 0, cell(ORIGIN + 10, ORIGIN + 20)));
        assert!(!store.changed_after(0, 0, cell(ORIGIN + FILL, ORIGIN)), "the block east of the fill");
        assert!(!store.changed_after(0, 1, cell(ORIGIN, ORIGIN)));
        assert_eq!(store.apply(Vec::new()), Ok(Vec::new()));
        assert_eq!(store.revision(), 1, "an empty batch keeps the revision");
    }

    #[test]
    fn a_failing_batch_changes_nothing_and_names_its_change() {
        let mut store = store();
        let kept = store.place(item(0, 10, 10, 0, 1)).unwrap();
        let before = state(&store);
        let mut changes = (0..4).map(|x| PlacedChange::Place(item(0, 100 + x, 100, 0, 1))).collect::<Vec<_>>();
        changes.push(PlacedChange::Place(item(0, 100, 100, 0, 0x5000)));
        assert_eq!(store.apply(changes).unwrap_err().index, 4);
        assert_eq!(state(&store), before);
        assert_eq!(owners(&store, 0, 10, 10), [kept]);
        assert_eq!(store.cell_tiles(0, 100, 100).count(), 0);

        // Removing an id twice, or moving one the batch removed.
        for second in [PlacedChange::Remove(kept), PlacedChange::MoveTo { id: kept, map_id: 0, x: 1, y: 1, z: 0 }] {
            let failed = store.apply(vec![PlacedChange::Remove(kept), second]).unwrap_err();
            assert_eq!(failed, PlacedBatchError { index: 1, error: PlacedError::UnknownId(kept.get()) });
            assert_eq!(state(&store), before);
        }
        store.remove(kept).unwrap();
        assert_eq!(store.remove(kept), Err(PlacedError::UnknownId(kept.get())));
        assert_eq!(store.move_to(kept, 0, 1, 1, 0), Err(PlacedError::UnknownId(kept.get())));
        // A move is checked as a place is.
        let moved = store.place(item(0, 10, 10, 0, 1)).unwrap();
        assert_eq!(store.move_to(moved, 1, 10, 10, 0), Err(PlacedError::MapNotOpen(1)));
        assert_eq!(owners(&store, 0, 10, 10), [moved]);
    }

    #[test]
    fn a_move_reindexes_the_object_and_records_both_blocks() {
        let mut store = store();
        let id = store.place(item(0, 10, 10, 0, 1)).unwrap();
        let placed_at = store.revision();
        store.move_to(id, 0, 100, 200, 5).unwrap();
        assert_eq!((store.revision(), store.get(id).map(|object| (object.x, object.y, object.z))),
            (placed_at + 1, Some((100, 200, 5))));
        assert!(owners(&store, 0, 10, 10).is_empty());
        assert_eq!(owners(&store, 0, 100, 200), [id]);
        assert!(store.changed_after(0, placed_at, cell(10, 10)) && store.changed_after(0, placed_at, cell(100, 200)));
        assert!(!store.changed_after(0, placed_at, cell(50, 50)));
        assert!(store.maps[0].blocks.get(&cell_block(10, 10)).is_none(), "an emptied block goes");

        // Across maps: both maps record their block.
        let moved_at = store.revision();
        store.move_to(id, WIDE_MAP, 300, 400, 200).unwrap();
        assert!(owners(&store, 0, 100, 200).is_empty());
        assert_eq!(owners(&store, u32::from(WIDE_MAP), 300, 400), [id]);
        assert!(store.changed_after(0, moved_at, cell(100, 200)));
        assert!(store.changed_after(u32::from(WIDE_MAP), moved_at, cell(300, 400)));
        assert!(!store.changed_after(u32::from(WIDE_MAP), moved_at, cell(100, 200)));
    }

    #[test]
    fn a_remove_records_its_block() {
        let mut store = store();
        let id = store.place(item(0, 10, 10, 0, 1)).unwrap();
        let placed_at = store.revision();
        store.remove(id).unwrap();
        assert!(store.changed_after(0, placed_at, cell(10, 10)));
        assert!(store.get(id).is_none() && store.cell_tiles(0, 10, 10).next().is_none());
    }

    /// The object placed or moved last goes last among its cell's equals, even moved onto its own cell; a remove keeps
    /// the others' order.
    #[test]
    fn a_cells_tiles_keep_arrival_order() {
        let mut store = store();
        let [first, second, third] = [1, 2, 3].map(|graphic| store.place(item(0, 10, 10, 0, graphic)).unwrap());
        assert_eq!(owners(&store, 0, 10, 10), [first, second, third]);
        let before = store.revision();
        store.move_to(first, 0, 10, 10, 0).unwrap();
        assert_eq!(owners(&store, 0, 10, 10), [second, third, first]);
        assert!(store.changed_after(0, before, cell(10, 10)));
        store.remove(third).unwrap();
        assert_eq!(owners(&store, 0, 10, 10), [second, first]);
        let other = store.place(item(0, 11, 10, 0, 4)).unwrap();
        assert_eq!(owners(&store, 0, 11, 10), [other], "the cell's own only");
    }

    #[test]
    fn remove_source_removes_its_objects_in_one_revision() {
        let mut store = store();
        assert_eq!((store.remove_source(PlacedSource::Control), store.revision()), (0, 0));
        let changes = [(10, 10), (100, 100), (2000, 3000)]
            .map(|(x, y)| PlacedChange::Place(item(0, x, y, 0, 1))).to_vec();
        store.apply(changes).unwrap();
        assert_eq!(store.remove_source(PlacedSource::Control), 3);
        assert_eq!((store.len(), store.revision()), (0, 2));
        assert!(store.changed_after(0, 1, cell(2000, 3000)) && store.maps[0].blocks.is_empty());
    }

    #[test]
    fn a_hidden_object_is_drawn_in_the_hidden_hue() {
        let mut store = store();
        let hidden =
            PlacedObject { hue: 0x0021, flags: ObjectFlags(ObjectFlags::HIDDEN | 0x20), ..item(0, 10, 10, 0, 1) };
        let hued = PlacedObject { hue: 0x0021, ..item(0, 10, 10, 0, 1) };
        let [hidden_id, hued_id] = [hidden, hued].map(|object| store.place(object).unwrap());
        let hues = store.cell_tiles(0, 10, 10).map(|tile| (tile.owner, tile.hue)).collect::<Vec<_>>();
        assert_eq!(hues, [(hidden_id, HIDDEN_ITEM_HUE), (hued_id, 0x0021)]);
        assert_eq!(store.get(hidden_id).map(|object| object.hue), Some(0x0021), "the object keeps its own hue");
    }

    /// One revision counts every map's changes; each map's log answers for its own cells.
    #[test]
    fn each_map_answers_for_its_own_changes_on_one_revision() {
        let mut store = store();
        store.place(item(0, 10, 10, 0, 1)).unwrap();
        store.place(item(WIDE_MAP, 500, 500, 0, 1)).unwrap();
        assert_eq!(store.revision(), 2);
        assert!(store.changed_after(0, 0, cell(10, 10)) && !store.changed_after(0, 1, cell(10, 10)));
        assert!(store.changed_after(u32::from(WIDE_MAP), 1, cell(500, 500)));
        assert!(!store.changed_after(u32::from(WIDE_MAP), 0, cell(10, 10)));
        assert!(!store.changed_after(0, 0, cell(500, 500)));
        assert!(!store.changed_after(u32::MAX, 0, cell(10, 10)), "a map past the store's");
    }

    /// The tiles of some cells, block by block in arrival order, found from the cells' blocks or from the blocks held.
    #[test]
    fn tiles_in_copies_the_cells_tiles_in_arrival_order() {
        let mut store = store();
        let [a, b, c, far] = [(17, 17), (20, 18), (17, 17), (4000, 4000)]
            .map(|(x, y)| store.place(item(0, x, y, 0, 1)).unwrap());
        let cells = AtlasCells::new(UVec2::new(16, 16), UVec2::new(31, 31));
        let ids = |tiles: Vec<PlacedTile>| tiles.into_iter().map(|tile| tile.owner).collect::<Vec<_>>();
        // Four blocks in the cells and two held: found from the blocks held.
        let mut found = ids(store.tiles_in(0, cells));
        found.sort_unstable();
        assert_eq!(found, [a, b, c]);
        // One block in the cells: found from it, in arrival order.
        assert_eq!(ids(store.tiles_in(0, AtlasCells::new(UVec2::new(16, 16), UVec2::new(23, 23)))), [a, b, c]);
        // Cells that cut a block take its tiles in them only.
        assert_eq!(ids(store.tiles_in(0, cell(17, 17))), [a, c]);
        assert_eq!(ids(store.tiles_in(0, AtlasCells::new(UVec2::new(3990, 3990), UVec2::new(4010, 4010)))), [far]);
        assert!(store.tiles_in(1, cells).is_empty() && store.tiles_in(u32::MAX, cells).is_empty());
    }

    /// A block's objects are the parts of multis there, then its statics, then its placed items, the placed tiles in
    /// arrival order, each at its own cell; a hidden part only when asked.
    #[test]
    fn a_blocks_objects_are_its_multi_parts_then_its_statics_then_its_placed_items() {
        // The test statics: the item 0 at z 0 on the first cell of each block (`store_of_chunks`).
        let mut statics = crate::world::statics::tests::store_of_chunks(1);
        let mut store = store();
        for (x, y, graphic) in [(9, 10, 3), (BLOCK, BLOCK, 4), (2 * BLOCK, BLOCK, 5)] {
            store.place(PlacedObject { hue: graphic, ..item(0, x, y, 7, graphic) }).unwrap();
        }
        // The house's floor on (8, 8) and (9, 8) and its wall on (10, 7), in the block north.
        store.place(PlacedObject { hue: 0x21, ..multi(0, BLOCK, BLOCK, 7, HOUSE) }).unwrap();
        let object = |x: u16, y: u16, z, graphic, hue| BlockObject { x: u32::from(x), y: u32::from(y), z, graphic, hue };
        let floor = |x| object(x, BLOCK, 7, FLOOR, 0x21);
        let objects = |statics: &mut LazyStaticsStore, map_id, show_hidden| block_objects(statics, &store, map_id,
            (1, 1), show_hidden).collect::<Vec<_>>();
        assert_eq!(objects(&mut statics, 0, false), [floor(BLOCK), floor(BLOCK + 1), object(BLOCK, BLOCK, 0, 0, 0),
            object(9, 10, 7, 3, 3), object(BLOCK, BLOCK, 7, 4, 4)]);
        assert_eq!(objects(&mut statics, 0, true)[..3],
            [floor(BLOCK), floor(BLOCK + 1), object(BLOCK + 1, BLOCK, 7, HIDDEN_PART, 0x21)]);
        assert_eq!(objects(&mut statics, 1, true), [object(BLOCK, BLOCK, 0, 0, 0)], "another map's placed tiles");
    }

    /// A multi expands into a tile per part on its own cell, every part in the multi's hue, hidden or not.
    #[test]
    fn a_multi_expands_into_its_parts_on_their_own_cells() {
        let mut store = store();
        let id = store.place(PlacedObject { hue: 0x0021, ..multi(0, 100, 200, 10, HOUSE) }).unwrap();
        let tile = |x, y, z, graphic, hidden| PlacedTile { owner: id, x, y, z, graphic, hue: 0x0021,
            part: Some(PartInfo { hidden }) };
        assert_eq!(store.cell_tiles(0, 100, 200).copied().collect::<Vec<_>>(), [tile(100, 200, 10, FLOOR, false)]);
        let east = store.cell_tiles(0, 101, 200).copied().collect::<Vec<_>>();
        assert_eq!(east, [tile(101, 200, 10, FLOOR, false), tile(101, 200, 10, HIDDEN_PART, true)]);
        assert_eq!(east.iter().map(|tile| tile.shown(false)).collect::<Vec<_>>(), [true, false]);
        assert!(east.iter().all(|tile| tile.shown(true)));
        assert_eq!(store.cell_tiles(0, 102, 199).copied().collect::<Vec<_>>(), [tile(102, 199, 30, WALL, false)]);
        assert_eq!((store.maps[0].tiles, store.counts()),
            (4, PlacedCounts { items: 0, multis: 1, mobiles: 0, lights: 0, effects: 0 }));
        // The wall's block north of the anchor's records the change.
        assert!(store.changed_after(0, 0, cell(102, 199)) && !store.changed_after(0, 0, cell(100, 210)));
        // A hidden multi's parts are all in the hidden hue; moved, its parts follow the anchor.
        let hidden = store.place(PlacedObject { flags: ObjectFlags(ObjectFlags::HIDDEN), ..multi(0, 50, 50, 0, HOUSE) })
            .unwrap();
        assert!(store.cell_tiles(0, 51, 50).all(|tile| tile.hue == HIDDEN_ITEM_HUE));
        store.move_to(hidden, 0, 60, 60, 5).unwrap();
        assert!(store.cell_tiles(0, 51, 50).next().is_none());
        assert_eq!(store.cell_tiles(0, 62, 59).map(|tile| tile.z).collect::<Vec<_>>(), [25]);
        store.remove(id).unwrap();
        assert_eq!((store.maps[0].tiles, store.counts().multis), (4, 1));
        assert!(store.cell_tiles(0, 101, 200).next().is_none());
        assert_eq!(size_of::<PlacedTile>(), 24, "the tile size MAX_PLACED_TILES_PER_MAP counts with");
    }

    /// A multi is refused without definitions, of an id they give no parts, or with a part off the map or out of its z
    /// band, hidden parts included; the store is left as it was.
    #[test]
    fn place_refuses_a_multi_it_cannot_expand() {
        let mut store = store();
        let before = state(&store);
        for (object, error, message) in [
            (multi(0, 10, 10, 0, HOUSE + 1), PlacedError::UnknownMulti(HOUSE + 1), "multi 0x0065 has no parts in multis.uddp"),
            (multi(0, 6142, 10, 0, HOUSE), PlacedError::PartOutsideMap { multi_id: HOUSE, x: 6144, y: 9,
                width: MAP_WIDTH, height: MAP_HEIGHT },
                "multi 0x0064 has a part on the cell 6144,9, outside the map's 6144x4096 cells"),
            (multi(0, 10, 0, 0, HOUSE), PlacedError::PartOutsideMap { multi_id: HOUSE, x: 12, y: -1,
                width: MAP_WIDTH, height: MAP_HEIGHT },
                "multi 0x0064 has a part on the cell 12,-1, outside the map's 6144x4096 cells"),
            (multi(0, 10, 10, 110, HOUSE), PlacedError::PartZOutsideBand { multi_id: HOUSE, z: 130, map_id: 0,
                band: MapZBounds::CLIENT_FILES }, "multi 0x0064 has a part at z 130, outside map 0's -128..=127"),
            (multi(2, 10, 10, 0, HOUSE), PlacedError::NoStatics(2),
                "map 2 has no statics package, so placed objects cannot be drawn there"),
        ] {
            assert_eq!(store.place(object), Err(error));
            assert_eq!(error.to_string(), message);
            assert_eq!(state(&store), before);
        }
        // The wall 20 above stays inside a 10-bit map's band; a part the client does not draw is checked as well.
        assert!(store.place(multi(WIDE_MAP, 10, 10, 110, HOUSE)).is_ok());
        let hidden_far = vec![MultiPart { item_id: 1, x: 0, y: 0, z: 0, drawn: true },
            MultiPart { item_id: 1, x: -11, y: 0, z: 0, drawn: false }];
        store.set_context(PlacedContext { multis: Some(definitions(hidden_far)), ..context() });
        assert!(matches!(store.place(multi(0, 10, 10, 0, HOUSE)), Err(PlacedError::PartOutsideMap { x: -1, .. })));

        store.set_context(PlacedContext { multis: None, ..context() });
        assert_eq!(store.place(multi(0, 10, 10, 0, HOUSE)), Err(PlacedError::NoMultiDefinitions));
        assert_eq!(PlacedError::NoMultiDefinitions.to_string(),
            "multis cannot be placed: multis.uddp is not in udd_path (pack it with udd-cli pack pack-multis)");
    }

    /// A map holds at most `MAX_PLACED_TILES_PER_MAP` tiles, a multi one per part: a batch is counted as it goes, a
    /// remove or a move off the map making room, and a refused batch changes nothing.
    #[test]
    fn a_map_holds_at_most_its_share_of_placed_tiles() {
        let mut store = store();
        let kept = store.place(item(0, 10, 10, 0, 1)).unwrap();
        let elsewhere = store.place(item(WIDE_MAP, 10, 10, 0, 1)).unwrap();
        // Room for 3 more tiles on map 0; the house is 4.
        store.maps[0].tiles = MAX_PLACED_TILES_PER_MAP - 3;
        let before = state(&store);
        let house = PlacedChange::Place(multi(0, 100, 100, 0, HOUSE));
        assert_eq!(store.apply(vec![house]), Err(PlacedBatchError { index: 0, error: PlacedError::TooManyTiles(0) }));
        assert_eq!(PlacedError::TooManyTiles(0).to_string(), format!("map 0 would hold more than \
            {MAX_PLACED_TILES_PER_MAP} placed tiles, the most a map holds (an item is one tile, a multi one per part)"));
        let onto = PlacedChange::MoveTo { id: elsewhere, map_id: 0, x: 11, y: 10, z: 0 };
        assert_eq!(store.apply(vec![PlacedChange::Remove(kept), house, onto]).unwrap_err().index, 2);
        assert_eq!(state(&store), before);
        // Moved twice in a batch, an object counts once, on the map it ends on.
        let there_and_back = PlacedChange::MoveTo { id: elsewhere, map_id: WIDE_MAP, x: 12, y: 10, z: 0 };
        let changes = vec![PlacedChange::Remove(kept), onto, there_and_back, house];
        assert!(store.apply(changes).is_ok());
        assert_eq!((store.maps[0].tiles, store.maps[usize::from(WIDE_MAP)].tiles), (MAX_PLACED_TILES_PER_MAP, 1));
        assert_eq!(store.counts(), PlacedCounts { items: 1, multis: 1, mobiles: 0, lights: 0, effects: 0 });
    }

    /// A mobile is refused without a body, facing past north-west, held at a clip time that is not one, or where any
    /// object is: off its map or out of its z band. The store is left as it was.
    #[test]
    fn place_refuses_a_mobile_it_cannot_draw() {
        let mut store = store();
        let before = state(&store);
        let posed = |facing, clip_secs: f32| PlacedObject { kind: PlacedKind::Mobile { body: 400, facing, mount: 0,
            clip_secs: ClipSecs::new(clip_secs) }, ..mobile(0, 10, 10, 0, 400) };
        for (object, error, message) in [
            (mobile(0, 10, 10, 0, 0), PlacedError::NoBody, "a mobile needs a body: body 0 is none".to_string()),
            (posed(DIRECTION_COUNT, 0.0), PlacedError::NotAFacing(DIRECTION_COUNT),
                "facing 8 is not a direction: facings run from 0 (north) to 7 (north-west)".to_string()),
            (posed(0, -0.5), PlacedError::NotAClipTime(ClipSecs::new(-0.5)),
                "clip time -0.5 is not a time: it is a finite number of seconds, 0 or more".to_string()),
            (posed(0, f32::INFINITY), PlacedError::NotAClipTime(ClipSecs::new(f32::INFINITY)),
                "clip time inf is not a time: it is a finite number of seconds, 0 or more".to_string()),
            (mobile(0, 6144, 10, 0, 400), PlacedError::OutsideMap { x: 6144, y: 10, width: MAP_WIDTH,
                height: MAP_HEIGHT }, "cell 6144,10 is outside the map's 6144x4096 cells".to_string()),
            (mobile(0, 10, 10, 128, 400), PlacedError::ZOutsideBand { z: 128, map_id: 0,
                band: MapZBounds::CLIENT_FILES }, "z 128 is outside map 0's -128..=127".to_string()),
        ] {
            assert_eq!(store.place(object), Err(error));
            assert_eq!(error.to_string(), message);
            assert_eq!(state(&store), before);
        }
        assert!(matches!(store.place(posed(0, f32::NAN)), Err(PlacedError::NotAClipTime(_))));
        assert_eq!(state(&store), before);
        // North-west on any mount, and -0 s, which is 0 s.
        let ridden = PlacedObject { kind: PlacedKind::Mobile { body: 400, facing: DIRECTION_COUNT - 1, mount: u16::MAX,
            clip_secs: ClipSecs::new(-0.0) }, ..mobile(0, 10, 10, 0, 400) };
        let id = store.place(ridden).unwrap();
        assert!(matches!(store.get(id).unwrap().kind,
            PlacedKind::Mobile { clip_secs, .. } if clip_secs == ClipSecs::new(0.0)));
    }

    /// A mobile has no tiles, so no static reader sees it: the index of the objects without tiles holds it by its
    /// cell's block, the change log records no block of it (the revision moves alone), and the counts count it.
    #[test]
    fn a_mobile_has_no_tiles_and_is_indexed_by_its_block() {
        let mut statics = crate::world::statics::tests::store_of_chunks(1);
        let mut store = store();
        let walker = store.place(mobile(0, 9, 10, 7, 400)).unwrap();
        assert!(store.revision() == 1 && !store.changed_after(0, 0, cell(9, 10)), "no block read changed");
        let chest = store.place(item(0, 9, 10, 7, 1)).unwrap();
        assert_eq!(owners(&store, 0, 9, 10), [chest]);
        assert_eq!(store.tiles_in(0, cell(9, 10)).iter().map(|tile| tile.owner).collect::<Vec<_>>(), [chest]);
        assert_eq!(block_objects(&mut statics, &store, 0, (1, 1), true).filter(|object| object.z == 7).count(), 1);
        assert_eq!(tileless_ids(&store, 0, cell(9, 10)), [walker]);
        assert_eq!(store.tileless_in(0, cell(9, 10))[0].1, &mobile(0, 9, 10, 7, 400));
        assert!(tileless_ids(&store, 0, cell(10, 10)).is_empty(), "the cell's own only");
        assert!(tileless_ids(&store, 1, cell(9, 10)).is_empty(), "another map");
        assert!(store.changed_after(0, 1, cell(9, 10)) && !store.changed_after(0, 1, cell(100, 100)), "the chest's");
        assert_eq!((store.maps[0].tiles, store.counts()),
            (1, PlacedCounts { items: 1, multis: 0, mobiles: 1, lights: 0, effects: 0 }));
    }

    /// A move takes a mobile out of its block's index and last into its new one's, across maps too, recording neither
    /// block; a remove takes it out, an emptied block going, the others keeping their order.
    #[test]
    fn a_mobile_moves_and_goes_through_the_index() {
        let mut store = store();
        let [first, second] = [400, 401].map(|body| store.place(mobile(0, 10, 10, 0, body)).unwrap());
        let placed_at = store.revision();
        store.move_to(first, 0, 10, 10, 0).unwrap();
        assert_eq!(tileless_ids(&store, 0, cell(10, 10)), [second, first]);
        store.move_to(first, 0, 100, 200, 5).unwrap();
        assert_eq!(tileless_ids(&store, 0, cell(10, 10)), [second]);
        assert_eq!(tileless_ids(&store, 0, cell(100, 200)), [first]);
        assert_eq!(store.get(first).map(|object| (object.x, object.y, object.z)), Some((100, 200, 5)));
        assert!(!store.changed_after(0, placed_at, cell(10, 10)) && !store.changed_after(0, placed_at, cell(100, 200)));

        let moved_at = store.revision();
        store.move_to(first, WIDE_MAP, 300, 400, 300).unwrap();
        assert!(tileless_ids(&store, 0, cell(100, 200)).is_empty() && store.maps[0].tileless.len() == 1);
        assert_eq!(tileless_ids(&store, u32::from(WIDE_MAP), cell(300, 400)), [first]);
        assert!(!store.changed_after(0, moved_at, cell(100, 200)));
        assert!(!store.changed_after(u32::from(WIDE_MAP), moved_at, cell(300, 400)));

        let removed_at = store.revision();
        store.remove(second).unwrap();
        assert!(store.maps[0].tileless.is_empty(), "an emptied block goes");
        assert!(store.revision() > removed_at && !store.changed_after(0, removed_at, cell(10, 10)));
        assert_eq!(store.counts().mobiles, 1);
    }

    /// A light is refused of a shape light.mul lacks, at or below 0 or above `MAX_LIGHT_INTENSITY` times as bright,
    /// of a texture that is not an EC light texture, at a sprite scale outside `LIGHT_SPRITE_SCALE_RANGE`, or where any
    /// object is: off its map or out of its z band. The store is left as it was.
    #[test]
    fn place_refuses_a_light_it_cannot_draw() {
        const NIGHT_MAP_TEXTURE: u16 = 21;
        let mut store = store();
        let before = state(&store);
        let lit = |intensity: f32, texture, scale: Option<f32>| PlacedObject { kind: PlacedKind::Light { light_id: 1,
            intensity: LightIntensity::new(intensity), texture, scale: scale.map(LightSpriteScale::new) },
            ..light(0, 10, 10, 0, 1) };
        for (object, error, message) in [
            (light(0, 10, 10, 0, ABSENT_LIGHT_ID), PlacedError::UnknownLight(ABSENT_LIGHT_ID),
                "light 43 is not one of light.mul's lights: world_lights.uddp has no shape 43".to_string()),
            (light(0, 10, 10, 0, LAST_LIGHT_ID + 1), PlacedError::UnknownLight(LAST_LIGHT_ID + 1),
                "light 56 is not one of light.mul's lights: world_lights.uddp has no shape 56".to_string()),
            (lit(0.0, None, None), PlacedError::NotALightIntensity(LightIntensity::new(0.0)),
                "light intensity 0 is not one: it is a number above 0 and at most 4, 1 the light as it comes"
                    .to_string()),
            (lit(MAX_LIGHT_INTENSITY + 0.5, None, None), PlacedError::NotALightIntensity(LightIntensity::new(4.5)),
                "light intensity 4.5 is not one: it is a number above 0 and at most 4, 1 the light as it comes"
                    .to_string()),
            (lit(-1.0, None, None), PlacedError::NotALightIntensity(LightIntensity::new(-1.0)),
                "light intensity -1 is not one: it is a number above 0 and at most 4, 1 the light as it comes"
                    .to_string()),
            (lit(1.0, Some(5), None), PlacedError::UnknownLightTexture(5), "light texture 5 is not one of the EC light \
                textures tex_aux_ec.uddp holds (the TerrainTexture.uop entries the tileart's lights name)".to_string()),
            (lit(1.0, None, Some(0.1)), PlacedError::NotALightSpriteScale(LightSpriteScale::new(0.1)),
                "light scale 0.1 is outside 0.25..=8".to_string()),
            (light(0, 10, 4096, 0, 1), PlacedError::OutsideMap { x: 10, y: 4096, width: MAP_WIDTH,
                height: MAP_HEIGHT }, "cell 10,4096 is outside the map's 6144x4096 cells".to_string()),
            (light(0, 10, 10, -129, 1), PlacedError::ZOutsideBand { z: -129, map_id: 0,
                band: MapZBounds::CLIENT_FILES }, "z -129 is outside map 0's -128..=127".to_string()),
        ] {
            assert_eq!(store.place(object), Err(error));
            assert_eq!(error.to_string(), message);
            assert_eq!(state(&store), before);
        }
        // An atmosphere map is no light texture; what is not a number is no intensity or scale.
        assert_eq!(store.place(lit(1.0, Some(NIGHT_MAP_TEXTURE), None)),
            Err(PlacedError::UnknownLightTexture(NIGHT_MAP_TEXTURE)));
        assert!(matches!(store.place(lit(f32::NAN, None, None)), Err(PlacedError::NotALightIntensity(_))));
        assert!(matches!(store.place(lit(1.0, None, Some(f32::NAN))), Err(PlacedError::NotALightSpriteScale(_))));
        assert_eq!(state(&store), before);
        // The bounds themselves are lights.
        let id = store.place(lit(MAX_LIGHT_INTENSITY, Some(40), Some(*LIGHT_SPRITE_SCALE_RANGE.end()))).unwrap();
        assert!(store.place(lit(f32::MIN_POSITIVE, Some(1), Some(*LIGHT_SPRITE_SCALE_RANGE.start()))).is_ok());
        assert!(matches!(store.get(id).unwrap().kind,
            PlacedKind::Light { intensity, texture: Some(40), .. } if intensity == LightIntensity::new(4.0)));
        assert_eq!(LightIntensity::default().get(), NEUTRAL_LIGHT_INTENSITY);
        assert_eq!(LightIntensity::new(-0.0), LightIntensity::new(0.0), "-0 is 0");

        // No light.mul: no light at all. No EC light textures: a texture is not checked, as no style draws it.
        store.set_context(PlacedContext { light_ids: None, ..context() });
        assert_eq!(store.place(light(0, 10, 10, 0, 1)), Err(PlacedError::NoLightShapes));
        assert_eq!(PlacedError::NoLightShapes.to_string(),
            "lights cannot be placed: world_lights.uddp is not in udd_path (pack it with udd-cli pack pack-lights)");
        store.set_context(PlacedContext { light_textures: None, ..context() });
        assert!(store.place(lit(1.0, Some(5), None)).is_ok());
    }

    /// A light has no tiles, so no static reader sees it as a static: the index of the objects without tiles holds it
    /// by its cell's block, which the change log records, as the static lights and the light sprites read it there;
    /// the counts count it.
    #[test]
    fn a_light_has_no_tiles_and_its_block_is_recorded() {
        let mut statics = crate::world::statics::tests::store_of_chunks(1);
        let mut store = store();
        let lamp = store.place(light(0, 9, 10, 7, 2)).unwrap();
        assert!(store.changed_after(0, 0, cell(9, 10)) && store.changed_after(0, 0, cell(15, 15)), "its block");
        assert!(!store.changed_after(0, 0, cell(16, 10)), "the next block");
        assert!(owners(&store, 0, 9, 10).is_empty() && store.tiles_in(0, cell(9, 10)).is_empty());
        assert_eq!(block_objects(&mut statics, &store, 0, (1, 1), true).filter(|object| object.z == 7).count(), 0);
        assert_eq!(store.tileless_in(0, cell(9, 10)), [(lamp, &light(0, 9, 10, 7, 2))]);
        assert_eq!((store.maps[0].tiles, store.counts()),
            (0, PlacedCounts { items: 0, multis: 0, mobiles: 0, lights: 1, effects: 0 }));
        assert!(!PlacedKind::Light { light_id: 2, intensity: LightIntensity::default(), texture: None, scale: None }
            .has_tiles());
    }

    /// An effect is refused with nothing to show, of an item past the tile data's, in a mode past the last one, at an
    /// interval outside `EFFECT_INTERVAL_SECS`, or where any object is; one that flies, too, without an item, without a
    /// way, or with an end off its map or out of its z band. The store is left as it was.
    #[test]
    fn place_refuses_an_effect_it_cannot_play() {
        const FIRE: u16 = 0x19AB;
        let mut store = store();
        let before = state(&store);
        let shown = |effect| placed_effect(0, 10, 10, 0, effect);
        let fire = PlacedEffect { effect: FIRE, ..default() };
        let every = |secs: f32| shown(PlacedEffect { every: Some(EffectInterval::new(secs)), ..fire });
        let flying = |effect, to| {
            let flight = Some(PlacedFlight { to, speed: 7, explode_parteffect: None });
            shown(PlacedEffect { effect, flight, ..fire })
        };
        for (object, error, message) in [
            (shown(PlacedEffect::default()), PlacedError::EffectWithoutForm,
                "an effect needs `effect`, an animated item, or `parteffect`, a particle effect"),
            (shown(PlacedEffect { effect: 0x4000, ..fire }),
                PlacedError::UnknownGraphic { graphic: 0x4000, item_count: ITEM_COUNT },
                "item 0x4000 is past tiledata's 0x4000 items"),
            (shown(PlacedEffect { render_mode: 8, ..fire }), PlacedError::NotARenderMode(8),
                "render mode 8 is not 0 to 7"),
            (every(0.0), PlacedError::NotAnEffectInterval(EffectInterval::new(0.0)),
                "`every` 0 is not 0.1 to 3600 seconds"),
            (every(3601.0), PlacedError::NotAnEffectInterval(EffectInterval::new(3601.0)),
                "`every` 3601 is not 0.1 to 3600 seconds"),
            (placed_effect(0, 6144, 10, 0, fire), PlacedError::OutsideMap { x: 6144, y: 10, width: MAP_WIDTH,
                height: MAP_HEIGHT }, "cell 6144,10 is outside the map's 6144x4096 cells"),
            (flying(0, [1, 0, 0]), PlacedError::FlightWithoutItem,
                "a flight needs `effect`, the animated item that flies"),
            (flying(FIRE, [0; 3]), PlacedError::FlightWithoutWay, "the flight ends where it starts"),
            (flying(FIRE, [-11, 2, 0]), PlacedError::OutsideMap { x: -1, y: 12, width: MAP_WIDTH, height: MAP_HEIGHT },
                "cell -1,12 is outside the map's 6144x4096 cells"),
            (flying(FIRE, [0, i32::MAX, 0]), PlacedError::OutsideMap { x: 10, y: i32::MAX, width: MAP_WIDTH,
                height: MAP_HEIGHT }, "cell 10,2147483647 is outside the map's 6144x4096 cells"),
            (flying(FIRE, [1, 0, 128]), PlacedError::ZOutsideBand { z: 128, map_id: 0,
                band: MapZBounds::CLIENT_FILES }, "z 128 is outside map 0's -128..=127"),
        ] {
            assert_eq!(store.place(object), Err(error));
            assert_eq!(error.to_string(), message);
            assert_eq!(state(&store), before);
        }
        assert!(matches!(store.place(every(f32::NAN)), Err(PlacedError::NotAnEffectInterval(_))));
        assert_eq!(state(&store), before);
        // The bounds themselves; a flight straight up; a particle effect alone, of any number.
        let last_mode = PlacedEffect { render_mode: MAX_EFFECT_RENDER_MODE, ..fire };
        let particles = PlacedEffect { parteffect: u16::MAX, ..default() };
        for object in [every(*EFFECT_INTERVAL_SECS.start()), every(*EFFECT_INTERVAL_SECS.end()), shown(last_mode),
            flying(FIRE, [0, 0, 127]), shown(particles)] {
            assert!(store.place(object).is_ok(), "{object:?}");
        }
    }

    /// An effect has no tiles and no static reader reads it: the index of the objects without tiles holds it by its own
    /// cell's block, no block of it is recorded, and the counts count it. A move takes its whole flight along, or is
    /// refused where that would end off the map.
    #[test]
    fn an_effect_has_no_tiles_and_moves_with_its_flight() {
        let mut store = store();
        let flight = PlacedFlight { to: [8, 0, 5], speed: 7, explode_parteffect: Some(4019) };
        let fireball = PlacedEffect { effect: 0x36D4, flight: Some(flight), ..default() };
        let id = store.place(placed_effect(0, 9, 10, 7, fireball)).unwrap();
        assert!(store.revision() == 1 && !store.changed_after(0, 0, cell(9, 10)), "no block read changed");
        assert!(owners(&store, 0, 9, 10).is_empty() && store.tiles_in(0, cell(9, 10)).is_empty());
        assert_eq!((tileless_ids(&store, 0, cell(9, 10)), tileless_ids(&store, 0, cell(17, 10))), (vec![id], vec![]));
        assert_eq!((store.maps[0].tiles, store.counts()), (0, PlacedCounts { effects: 1, ..default() }));

        store.move_to(id, 0, 100, 200, 0).unwrap();
        assert_eq!((store.revision(), tileless_ids(&store, 0, cell(100, 200))), (2, vec![id]));
        assert_eq!(store.get(id), Some(&placed_effect(0, 100, 200, 0, fireball)));
        assert!(!store.changed_after(0, 1, cell(100, 200)));
        assert_eq!(store.move_to(id, 0, 6136, 200, 0),
            Err(PlacedError::OutsideMap { x: 6144, y: 200, width: MAP_WIDTH, height: MAP_HEIGHT }));
        assert_eq!(store.move_to(id, 0, 100, 200, 123),
            Err(PlacedError::ZOutsideBand { z: 128, map_id: 0, band: MapZBounds::CLIENT_FILES }));
        store.remove(id).unwrap();
        assert_eq!((store.len(), store.counts()), (0, PlacedCounts::default()));
    }

    /// The light collectors read the lights of some cells alone, with their objects' places and hues; a mobile among
    /// them is left out.
    #[test]
    fn lights_in_gives_the_cells_lights_alone() {
        let mut store = store();
        let hued = PlacedObject { hue: 0x0021, kind: PlacedKind::Light { light_id: 29, intensity:
            LightIntensity::new(2.0), texture: Some(25), scale: Some(LightSpriteScale::new(1.5)) },
            ..light(0, 10, 11, 5, 29) };
        let [lamp, _, glow] = [light(0, 9, 10, 7, 2), mobile(0, 9, 10, 7, 400), hued]
            .map(|object| store.place(object).unwrap());
        assert_eq!(store.lights_in(0, cell(9, 10)), [PlacedLight { id: lamp, x: 9, y: 10, z: 7, hue: 0, light_id: 2,
            intensity: LightIntensity::default(), texture: None, scale: None }]);
        assert_eq!(store.lights_in(0, AtlasCells::new(UVec2::new(8, 8), UVec2::new(15, 15))).last(),
            Some(&PlacedLight { id: glow, x: 10, y: 11, z: 5, hue: 0x0021, light_id: 29,
                intensity: LightIntensity::new(2.0), texture: Some(25), scale: Some(LightSpriteScale::new(1.5)) }));
        assert!(store.lights_in(0, cell(100, 100)).is_empty() && store.lights_in(1, cell(9, 10)).is_empty());
    }

    /// A move takes a light out of its block's index and last into its new one's, across maps too, recording both
    /// blocks; a remove takes it out, recording its block, an emptied block going.
    #[test]
    fn a_light_moves_and_goes_through_the_index() {
        let mut store = store();
        let [first, second] = [1, 2].map(|light_id| store.place(light(0, 10, 10, 0, light_id)).unwrap());
        let placed_at = store.revision();
        store.move_to(first, 0, 10, 10, 0).unwrap();
        assert_eq!(tileless_ids(&store, 0, cell(10, 10)), [second, first]);
        let moved_within = store.revision();
        store.move_to(first, 0, 100, 200, 5).unwrap();
        assert_eq!(tileless_ids(&store, 0, cell(10, 10)), [second]);
        assert_eq!(tileless_ids(&store, 0, cell(100, 200)), [first]);
        assert!(store.changed_after(0, placed_at, cell(10, 10)));
        assert!(store.changed_after(0, moved_within, cell(10, 10)));
        assert!(store.changed_after(0, moved_within, cell(100, 200)));

        let moved_at = store.revision();
        store.move_to(first, WIDE_MAP, 300, 400, 300).unwrap();
        assert!(tileless_ids(&store, 0, cell(100, 200)).is_empty());
        assert_eq!(tileless_ids(&store, u32::from(WIDE_MAP), cell(300, 400)), [first]);
        assert!(store.changed_after(0, moved_at, cell(100, 200)));
        assert!(store.changed_after(u32::from(WIDE_MAP), moved_at, cell(300, 400)));

        let removed_at = store.revision();
        store.remove(second).unwrap();
        assert!(store.maps[0].tileless.is_empty(), "an emptied block goes");
        assert!(store.changed_after(0, removed_at, cell(10, 10)));
        assert!(!store.changed_after(0, removed_at, cell(100, 200)));
        assert_eq!(store.counts().lights, 1);
    }

    /// The objects without tiles of some cells, found from the cells' blocks or from the blocks held.
    #[test]
    fn tileless_in_finds_the_cells_objects_from_their_blocks_or_the_blocks_held() {
        let mut store = store();
        let [a, b, c, far] = [(17, 17), (20, 18), (17, 17), (4000, 4000)]
            .map(|(x, y)| store.place(mobile(0, x, y, 0, 400)).unwrap());
        // Four blocks in the cells and two held: found from the blocks held.
        let mut found = tileless_ids(&store, 0, AtlasCells::new(UVec2::new(16, 16), UVec2::new(31, 31)));
        found.sort_unstable();
        assert_eq!(found, [a, b, c]);
        // One block in the cells: found from it, in arrival order; cells that cut a block take their objects alone.
        assert_eq!(tileless_ids(&store, 0, AtlasCells::new(UVec2::new(16, 16), UVec2::new(23, 23))), [a, b, c]);
        assert_eq!(tileless_ids(&store, 0, cell(17, 17)), [a, c]);
        assert_eq!(tileless_ids(&store, 0, AtlasCells::new(UVec2::new(3990, 3990), UVec2::new(4010, 4010))), [far]);
        assert!(store.tileless_in(u32::MAX, cell(17, 17)).is_empty());
    }

    /// `remove_matching` removes the objects it picks in one revision, of any kind.
    #[test]
    fn remove_matching_removes_what_it_picks_in_one_revision() {
        let mut store = store();
        let scene_mobile = PlacedObject { source: PlacedSource::Scene, ..mobile(0, 30, 30, 0, 400) };
        let changes = [mobile(0, 10, 10, 0, 400), mobile(0, 20, 20, 0, 401), item(0, 10, 10, 0, 1), scene_mobile]
            .map(PlacedChange::Place).to_vec();
        let ids = store.apply(changes).unwrap();
        let control_mobile =
            |object: &PlacedObject| object.source == PlacedSource::Control && !object.kind.has_tiles();
        assert_eq!(store.remove_matching(control_mobile), 2);
        assert_eq!((store.revision(), store.counts()),
            (2, PlacedCounts { items: 1, multis: 0, mobiles: 1, lights: 0, effects: 0 }));
        assert_eq!(tileless_ids(&store, 0, AtlasCells::new(UVec2::ZERO, UVec2::splat(63))), [ids[3]]);
    }

    /// Should the definitions change, every multi is expanded again with them in one revision, its blocks recorded.
    #[test]
    fn new_definitions_expand_the_multis_again() {
        let mut store = store();
        let id = store.place(multi(0, 100, 100, 0, HOUSE)).unwrap();
        let item_id = store.place(item(0, 100, 100, 0, 1)).unwrap();
        let revision = store.revision();
        store.set_context(context());
        assert_eq!(store.revision(), revision, "the same definitions");
        let moved = vec![MultiPart { item_id: FLOOR, x: 0, y: 20, z: 0, drawn: true }];
        store.set_context(PlacedContext { multis: Some(definitions(moved)), ..context() });
        assert_eq!(store.revision(), revision + 1);
        assert_eq!(owners(&store, 0, 100, 100), [item_id]);
        assert_eq!(owners(&store, 0, 100, 120), [id]);
        assert!(store.changed_after(0, revision, cell(102, 99)) && store.changed_after(0, revision, cell(100, 120)));
        assert_eq!(store.maps[0].tiles, 2);
        store.remove(id).unwrap();
        assert_eq!(store.maps[0].tiles, 1);
    }
}
