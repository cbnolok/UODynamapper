//! What static collection hands the draw: the sprite and ground instances with their flags and payloads, the
//! render and pick tiles, and the per-chunk batches.

use bevy::prelude::*;
use bevy::render::render_resource::ShaderType;
use bytemuck::{Pod, Zeroable};
use crate::world::caves::CaveStatic;
use crate::world::placed::PlacedId;

// The KR client's static shadow (research P3.4; art/client_shadow.wesl). `SpriteInstance::client_shadow_flags` bits,
// kept in sync with client_shadow.wesl.
pub(crate) const CLIENT_SHADOW_FLAG_CASTS: u32 = 1;
pub(crate) const CLIENT_SHADOW_FLAG_WALL: u32 = 1 << 1;
/// `SpriteInstance::is_wet_flags` bit: the upright card shows flat art, a CC ground diamond above the terrain (a floor
/// or a flat roof, `cc_ground_diamond`), which catches the static local lights evenly. Kept in sync with
/// art/shading.wesl.
pub(crate) const STATIC_FLAG_FLAT_ART: u32 = 1 << 11;
/// `SpriteInstance` and `GroundTileInstance::is_wet_flags` bit: the static is part of a cave drawn over the map
/// (`CaveStatic::Lifted`), drawn in front of the land and statics around it. Kept in sync with art/depth.wesl.
pub(crate) const STATIC_FLAG_CAVE: u32 = 1 << 12;
/// `SpriteInstance` and `GroundTileInstance::is_wet_flags` bit: the static is outside the player's cave, drawn
/// darkened and partly desaturated (art/depth.wesl `cave_outside_tone`, caves.rs `CaveSurroundings::Dimmed`). Kept
/// in sync with art/depth.wesl.
pub(crate) const STATIC_FLAG_CAVE_OUTSIDE: u32 = 1 << 15;

/// The cave bits of `is_wet_flags` of a static or a mobile the caves view as `view` (caves.rs), `in_player_cave`
/// while the player is in a cave: lifted with a cave, or outside the player's and darkened. A mobile the player's cave
/// would hide still draws, darkened, as it is never left out.
pub(crate) fn cave_instance_flags(view: CaveStatic, in_player_cave: bool) -> u32 {
    match view {
        CaveStatic::Lifted => STATIC_FLAG_CAVE,
        _ if in_player_cave => STATIC_FLAG_CAVE_OUTSIDE,
        _ => 0,
    }
}
/// `SpriteInstance::is_wet_flags` bit: the static is a wall with a floor laid on its top in the farther row, a Surface
/// or Bridge in the cell west or north of it whose top is the wall's (`wall_cap_meets_floor_flag`): its cap's pixels that
/// show in that row are ordered there (art/depth.wesl `wall_cap_row_shift`). Kept in sync with art/depth.wesl.
pub(crate) const STATIC_FLAG_CAP_MEETS_FLOOR: u32 = 1 << 24;
/// `SpriteInstance` and `GroundTileInstance::is_wet_flags` bit: the static continues the land
/// (`static_continues_land`) or is foliage, so it takes the land's colour grading, KR-like's chroma knee included; the
/// other statics keep their own colour (`land_grade_flag`). Kept in sync with art/shading.wesl.
pub(crate) const STATIC_FLAG_LAND_GRADE: u32 = 1 << 25;
/// A plain Classic water diamond in the overview keeps the same sampling as the sea.
pub(super) const STATIC_FLAG_CC_WATER_FILL: u32 = 1 << 26;
/// `SpriteInstance` and `GroundTileInstance::is_wet_flags` bit: a floor or roof the z-view's cut draws covers the
/// static in its cell (`static_cover`), so the sun's direct light on it is scaled by the style's `covered_sun`. Set
/// when the chunk is assembled. Kept in sync with art/shading.wesl.
pub(crate) const STATIC_FLAG_COVERED: u32 = 1 << 28;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct StaticRenderTile {
    pub graphic: u16,
    pub world_x: f32,
    pub world_z: f32,
    pub z: i16,
    pub hue: u16,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct StaticPickTile {
    pub tile: StaticRenderTile,
    pub is_wet: bool,
    /// The placed object the tile is of (`world::placed`); `None` for a map static.
    pub owner: Option<PlacedId>,
}

pub(super) const STATIC_HUE_FLAG_APPLY: u32 = 1;
pub(crate) const STATIC_HUE_FLAG_EC_SPRITE: u32 = 2;
/// The bits of a static's hue that number it, as the client takes them; bit 15 is a flag (no placed static has it set).
pub(crate) const STATIC_HUE_ID_MASK: u16 = 0x7FFF;
pub(super) fn static_hue_payload(hue: u16) -> (u32, u32) {
    let hue_id = hue & STATIC_HUE_ID_MASK;
    if hue_id == 0 {
        (0, 0)
    } else {
        (u32::from(hue_id), STATIC_HUE_FLAG_APPLY)
    }
}

pub(crate) fn static_sprite_opacity(tilemeta: Option<&udd_assets::tilemeta::TileMetaItemTile>,
    legacy_art: bool) -> f32 {
    use uocf::enhanced::tileart::TaeFlag;
    if !legacy_art { return 1.0; }
    let Some(tile) = tilemeta else { return 1.0; };
    if tile.flags & TaeFlag::Translucent.bits() == 0 { return 1.0; }
    // Original CC art dispatcher 0x44e3a0 selects the 3/4-source blitter
    // 0x5d8000, or its reverse at 0x5d8050 for Foliage. Keep original flags
    // intact; this is sprite material opacity, never a movement property.
    if tile.flags & TaeFlag::Foliage.bits() != 0 { 0.25 } else { 0.75 }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable, ShaderType)]
pub struct SpriteInstance {
    pub world_x: f32,        // tile_x + x_offset
    pub world_z: f32,        // tile_y + y_offset
    pub world_y: f32,        // z * height_scale (isometric altitude)
    /// The art page's atlas layer, with the record of the animation the static plays (item_frames.rs): the shaders
    /// (art/item_frames.wesl) draw it with the frame that record holds.
    pub layer: u32,
    /// The six small fields of `SpriteInstanceBits` (`SpriteInstanceBits::pack`), read through the accessors below and
    /// art/art_bindings.wesl's `sprite_*` functions. Takes the former `depth_class` slot.
    pub packed: u32,
    pub base_world_y: f32,   // raw tile-base height for logical depth
    pub uv_min: [f32; 2],    // normalized UV
    pub uv_max: [f32; 2],    // normalized UV
    pub local_min: [f32; 2], // local quad bounds from tile origin
    pub local_max: [f32; 2], // local quad bounds from tile origin
    /// The draw order's anchor (art/depth.wesl): the cell + 2 in x + y for an upright sprite.
    pub tile_x: f32,
    pub tile_y: f32,
    /// ClassicUO's priority z (`resolve_priority_z_units`).
    pub priority_z_units: f32,
    /// Tiledata flags packed for the GPU.
    /// Bit 0: is_wet (`static_tile_renders_wet` → animated water UV distortion in sprite shader).
    /// Bit 1: ground surface blend, or an upright picture that stands in for an effect (`BLEND_BY_OWN_ALPHA`); bits
    /// 2..9: NW,N,NE,W,E,SW,S,SE same-material neighbors.
    /// Bit 10: `STATIC_FLAG_CLIENT_GRUNGE`, the KR client grunges the static (art/client_grunge.wesl).
    /// Bit 11: `STATIC_FLAG_FLAT_ART`, the upright card shows flat art (art/shading.wesl).
    /// Bit 24: `STATIC_FLAG_CAP_MEETS_FLOOR`, a wall with a floor on its top in the farther row (art/depth.wesl).
    /// Bit 25: `STATIC_FLAG_LAND_GRADE`, the static continues the land and takes its grading (art/shading.wesl).
    /// Bit 27: `STATIC_FLAG_CLIENT_GRUNGE_FADES`, the grunged static is architecture, whose grunge fades out past the
    /// client's view even with the plants' full grunge (CLIENT_GRUNGE_PLANTS_KEEP_FULL, art/client_grunge.wesl).
    /// Bit 28: `STATIC_FLAG_COVERED`, a drawn floor or roof covers the static (art/shading.wesl).
    /// Bit 29: the shaders' own `STATIC_FLAG_PLAYS_FRAMES` (art/item_frames.wesl), always 0 here.
    pub is_wet_flags: u32,
    pub texture_stretch: f32,
    pub material_item_id: u32,
    /// The caster's height in UO z units above the client's ground below it; 0 takes the shadow's h = 0 branch.
    pub client_shadow_height: f32,
    /// The record of the art's statistics (`art::ResolvedArtSprite::stats`, art/art_stats.wesl), or
    /// `art::ART_STATS_NONE`: a radar dot's size and colour, the far-zoom art's colour (its levels).
    pub art_stats: u32,
    /// The KR client's base point of the static on the ground, (tile x + 0.5, tile y + 1.5) in world x and z: the
    /// client grunge maps from it (art/client_grunge.wesl). Takes the former `_pad_client_shadow` slot.
    pub client_grunge_anchor: [f32; 2],
    /// The static local lights at the quad's four corners, in `ART_QUAD_CORNERS` order, each RGBA8 packed
    /// (`static_local_light_corners`); the shaders interpolate them across the quad.
    pub local_light_corners: [u32; 4],
    pub color_rgba: [f32; 4], // for dot mode
}

// `SpriteInstance::packed`: each field of `SpriteInstanceBits` at its shift, in its width of bits, one after another
// from bit 0 (bits 29..31 free). Kept in sync with art/art_bindings.wesl.
const SPRITE_PACKED_HUE_ID_SHIFT: u32 = 0;
const SPRITE_PACKED_HUE_ID_BITS: u32 = u16::BITS;
const SPRITE_PACKED_SORT_BIAS_ORDINAL_SHIFT: u32 = SPRITE_PACKED_HUE_ID_SHIFT + SPRITE_PACKED_HUE_ID_BITS;
const SPRITE_PACKED_SORT_BIAS_ORDINAL_BITS: u32 = 4;
const SPRITE_PACKED_DEPTH_CLASS_SHIFT: u32 = SPRITE_PACKED_SORT_BIAS_ORDINAL_SHIFT + SPRITE_PACKED_SORT_BIAS_ORDINAL_BITS;
const SPRITE_PACKED_DEPTH_CLASS_BITS: u32 = 3;
const SPRITE_PACKED_FLAT_QUAD_SHIFT: u32 = SPRITE_PACKED_DEPTH_CLASS_SHIFT + SPRITE_PACKED_DEPTH_CLASS_BITS;
const SPRITE_PACKED_FLAT_QUAD_BITS: u32 = 2;
const SPRITE_PACKED_HUE_FLAGS_SHIFT: u32 = SPRITE_PACKED_FLAT_QUAD_SHIFT + SPRITE_PACKED_FLAT_QUAD_BITS;
const SPRITE_PACKED_HUE_FLAGS_BITS: u32 = 2;
const SPRITE_PACKED_CLIENT_SHADOW_FLAGS_SHIFT: u32 = SPRITE_PACKED_HUE_FLAGS_SHIFT + SPRITE_PACKED_HUE_FLAGS_BITS;
const SPRITE_PACKED_CLIENT_SHADOW_FLAGS_BITS: u32 = 2;

/// The field of `bits` bits at `shift` of a packed word.
const fn packed_field(packed: u32, shift: u32, bits: u32) -> u32 {
    (packed >> shift) & ((1 << bits) - 1)
}

/// `value` laid at `shift` in a packed word, in `bits` bits; `name` says which field outgrew them.
fn pack_field(value: u32, shift: u32, bits: u32, name: &str) -> u32 {
    debug_assert!(value < 1 << bits, "SpriteInstance {name} {value} does not fit {bits} bits");
    (value & ((1 << bits) - 1)) << shift
}

/// The small fields of a `SpriteInstance`, which `pack` lays into its `packed` word.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SpriteInstanceBits {
    /// The static's hue, 0 for none (`static_hue_payload`, a u16 hue id).
    pub hue_id: u32,
    /// The draw order's tie level (`assign_sprite_tie_levels`): 1..8 for an upright sprite, 0 for a flat quad.
    pub sort_bias_ordinal: u32,
    /// The encoded `StaticDepthClass` (`StaticDepthClass::encoded`).
    pub depth_class: u32,
    /// `FLAT_QUAD_*`: 1 = lay this instance flat in the XZ plane (CC surface-like water statics), 2 = axis-aligned EC
    /// surface, 3 = authored EC camera quad, 0 = upright billboard. See main.wesl.
    pub flat_quad: u32,
    /// `STATIC_HUE_FLAG_*` bits (art/hue.wesl).
    pub hue_flags: u32,
    /// The KR client's static shadow: `CLIENT_SHADOW_FLAG_*` bits (art/client_shadow.wesl).
    pub client_shadow_flags: u32,
}

impl SpriteInstanceBits {
    /// The `SpriteInstance::packed` word of these fields; each must fit its width.
    pub(crate) fn pack(self) -> u32 {
        pack_field(self.hue_id, SPRITE_PACKED_HUE_ID_SHIFT, SPRITE_PACKED_HUE_ID_BITS, "hue_id")
            | pack_field(self.sort_bias_ordinal, SPRITE_PACKED_SORT_BIAS_ORDINAL_SHIFT,
                SPRITE_PACKED_SORT_BIAS_ORDINAL_BITS, "sort_bias_ordinal")
            | pack_field(self.depth_class, SPRITE_PACKED_DEPTH_CLASS_SHIFT, SPRITE_PACKED_DEPTH_CLASS_BITS,
                "depth_class")
            | pack_field(self.flat_quad, SPRITE_PACKED_FLAT_QUAD_SHIFT, SPRITE_PACKED_FLAT_QUAD_BITS, "flat_quad")
            | pack_field(self.hue_flags, SPRITE_PACKED_HUE_FLAGS_SHIFT, SPRITE_PACKED_HUE_FLAGS_BITS, "hue_flags")
            | pack_field(self.client_shadow_flags, SPRITE_PACKED_CLIENT_SHADOW_FLAGS_SHIFT,
                SPRITE_PACKED_CLIENT_SHADOW_FLAGS_BITS, "client_shadow_flags")
    }
}

// The CPU reads the depth class, the flat quad and the shadow flags back; the other fields only the shaders and the
// tests.
impl SpriteInstance {
    /// The fields of `packed`.
    #[cfg(test)]
    pub(crate) fn bits(&self) -> SpriteInstanceBits {
        SpriteInstanceBits {
            hue_id: self.hue_id(),
            sort_bias_ordinal: self.sort_bias_ordinal(),
            depth_class: self.depth_class(),
            flat_quad: self.flat_quad(),
            hue_flags: self.hue_flags(),
            client_shadow_flags: self.client_shadow_flags(),
        }
    }
    #[cfg(test)]
    pub(crate) fn hue_id(&self) -> u32 {
        packed_field(self.packed, SPRITE_PACKED_HUE_ID_SHIFT, SPRITE_PACKED_HUE_ID_BITS)
    }
    #[cfg(test)]
    pub(crate) fn sort_bias_ordinal(&self) -> u32 {
        packed_field(self.packed, SPRITE_PACKED_SORT_BIAS_ORDINAL_SHIFT, SPRITE_PACKED_SORT_BIAS_ORDINAL_BITS)
    }
    pub(crate) fn depth_class(&self) -> u32 {
        packed_field(self.packed, SPRITE_PACKED_DEPTH_CLASS_SHIFT, SPRITE_PACKED_DEPTH_CLASS_BITS)
    }
    pub(crate) fn flat_quad(&self) -> u32 {
        packed_field(self.packed, SPRITE_PACKED_FLAT_QUAD_SHIFT, SPRITE_PACKED_FLAT_QUAD_BITS)
    }
    #[cfg(test)]
    pub(crate) fn hue_flags(&self) -> u32 {
        packed_field(self.packed, SPRITE_PACKED_HUE_FLAGS_SHIFT, SPRITE_PACKED_HUE_FLAGS_BITS)
    }
    pub(crate) fn client_shadow_flags(&self) -> u32 {
        packed_field(self.packed, SPRITE_PACKED_CLIENT_SHADOW_FLAGS_SHIFT, SPRITE_PACKED_CLIENT_SHADOW_FLAGS_BITS)
    }
    pub(crate) fn set_sort_bias_ordinal(&mut self, sort_bias_ordinal: u32) {
        let field = ((1 << SPRITE_PACKED_SORT_BIAS_ORDINAL_BITS) - 1) << SPRITE_PACKED_SORT_BIAS_ORDINAL_SHIFT;
        self.packed = (self.packed & !field) | pack_field(sort_bias_ordinal, SPRITE_PACKED_SORT_BIAS_ORDINAL_SHIFT,
            SPRITE_PACKED_SORT_BIAS_ORDINAL_BITS, "sort_bias_ordinal");
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable, ShaderType)]
pub struct GroundTileInstance {
    pub world_x: f32,
    pub world_z: f32,
    pub world_y: f32,
    pub layer: u32,
    pub depth_class: u32,
    pub base_world_y: f32,
    pub uv_min: [f32; 2],
    pub uv_max: [f32; 2],
    pub local_min: [f32; 2],
    pub local_max: [f32; 2],
    pub tile_x: f32,
    pub tile_y: f32,
    pub priority_z_units: f32,
    pub sort_bias_ordinal: u32,
    /// Tiledata flags packed for the GPU.
    /// Bit 0: is_wet (IsWet tiledata flag → animated water UV distortion in ground shader).
    /// Bit 10: `STATIC_FLAG_CLIENT_GRUNGE`, the KR client grunges the static (art/client_grunge.wesl).
    /// Bit 25: `STATIC_FLAG_LAND_GRADE`, the static continues the land and takes its grading (art/shading.wesl).
    /// Bit 27: `STATIC_FLAG_CLIENT_GRUNGE_FADES`, the grunged static is architecture, whose grunge fades out past the
    /// client's view even with the plants' full grunge (CLIENT_GRUNGE_PLANTS_KEEP_FULL, art/client_grunge.wesl).
    /// Bit 28: `STATIC_FLAG_COVERED`, a drawn floor or roof covers the static (art/shading.wesl).
    pub is_wet_flags: u32,
    pub texture_stretch: f32,
    pub hue_id: u32,
    pub hue_flags: u32,
    pub material_payload: u32,
    pub material_flags: u32,
    /// Original item graphic selects its own optional fourth water source.
    pub material_item_id: u32,
    pub _pad_material: u32,
    /// The KR client's base point of the static, as `SpriteInstance::client_grunge_anchor`: the client grunge maps
    /// from it (art/client_grunge.wesl).
    pub client_grunge_anchor: [f32; 2],
    /// The static local lights at the quad's corners, as `SpriteInstance::local_light_corners`.
    pub local_light_corners: [u32; 4],
    pub color_rgba: [f32; 4],
}

#[derive(Resource, Default)]
pub struct RenderStaticInstances(pub Vec<SpriteInstance>);

#[derive(Resource, Default)]
pub struct RenderStaticLandInstances(pub Vec<GroundTileInstance>);

/// A hash of every collected static instance in output order, without its art page placement (`layer`, `uv_min`,
/// `uv_max`, which follow the order the pages arrived in): two runs that collected the same statics report the same
/// digest, however the land and the art loaded (`status.art.digest` on the control socket). The hash is Bevy's
/// fixed-seed foldhash rather than SipHash, which took 80 ms over the 1.27 million instances (200 MB) of Britain at
/// zoom 25.
pub(crate) fn static_instances_digest(sprites: &[SpriteInstance], ground: &[GroundTileInstance]) -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut hasher = bevy::platform::hash::FixedHasher.build_hasher();
    for instance in sprites {
        let unplaced = SpriteInstance { layer: 0, uv_min: [0.0; 2], uv_max: [0.0; 2], ..*instance };
        hasher.write(bytemuck::bytes_of(&unplaced));
    }
    for instance in ground {
        let unplaced = GroundTileInstance { layer: 0, uv_min: [0.0; 2], uv_max: [0.0; 2], ..*instance };
        hasher.write(bytemuck::bytes_of(&unplaced));
    }
    hasher.finish()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StaticChunkBatchKey {
    pub map_id: u32,
    pub gx: u32,
    pub gy: u32,
    pub scale: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StaticChunkBatch {
    pub key: StaticChunkBatchKey,
    pub start: u32,
    pub count: u32,
}

/// A band of a chunk batch: the instances of a run of its rows (`StaticBandBounds`), which one entity draws in each
/// pass, culled by its own box. A chunk's bands follow one another in its batch, from `start` on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StaticBatchBand {
    pub key: StaticChunkBatchKey,
    /// The band's place among its chunk's, which orders their transparent draws where the passes tie them.
    pub band: u32,
    pub start: u32,
    pub count: u32,
    /// Where its instances draw in each pass, in the batch frame (`static_batch_transform`).
    pub bounds: super::static_batch_bounds::StaticBatchBounds,
}

#[derive(Resource, Default)]
pub struct RenderStaticChunkBatches {
    pub sprite: Vec<StaticChunkBatch>,
    pub ground: Vec<StaticChunkBatch>,
    /// The `sprite` and `ground` batches' bands, which the draw entities take.
    pub sprite_bands: Vec<StaticBatchBand>,
    pub ground_bands: Vec<StaticBatchBand>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util_lib::wesl_source::wesl_const;

    const ART_BINDINGS_WESL: &str = include_str!("../../../assets/shaders/world/art/art_bindings.wesl");

    /// The shaders read `SpriteInstance::packed` where `SpriteInstanceBits::pack` lays its fields, and each field
    /// keeps its widest value apart from the others.
    #[test]
    fn the_shaders_read_the_packed_fields_where_they_are_packed() {
        for (name, value) in [
            ("SPRITE_PACKED_HUE_ID_SHIFT", SPRITE_PACKED_HUE_ID_SHIFT),
            ("SPRITE_PACKED_HUE_ID_BITS", SPRITE_PACKED_HUE_ID_BITS),
            ("SPRITE_PACKED_SORT_BIAS_ORDINAL_SHIFT", SPRITE_PACKED_SORT_BIAS_ORDINAL_SHIFT),
            ("SPRITE_PACKED_SORT_BIAS_ORDINAL_BITS", SPRITE_PACKED_SORT_BIAS_ORDINAL_BITS),
            ("SPRITE_PACKED_DEPTH_CLASS_SHIFT", SPRITE_PACKED_DEPTH_CLASS_SHIFT),
            ("SPRITE_PACKED_DEPTH_CLASS_BITS", SPRITE_PACKED_DEPTH_CLASS_BITS),
            ("SPRITE_PACKED_FLAT_QUAD_SHIFT", SPRITE_PACKED_FLAT_QUAD_SHIFT),
            ("SPRITE_PACKED_FLAT_QUAD_BITS", SPRITE_PACKED_FLAT_QUAD_BITS),
            ("SPRITE_PACKED_HUE_FLAGS_SHIFT", SPRITE_PACKED_HUE_FLAGS_SHIFT),
            ("SPRITE_PACKED_HUE_FLAGS_BITS", SPRITE_PACKED_HUE_FLAGS_BITS),
            ("SPRITE_PACKED_CLIENT_SHADOW_FLAGS_SHIFT", SPRITE_PACKED_CLIENT_SHADOW_FLAGS_SHIFT),
            ("SPRITE_PACKED_CLIENT_SHADOW_FLAGS_BITS", SPRITE_PACKED_CLIENT_SHADOW_FLAGS_BITS),
        ] {
            assert_eq!(wesl_const(ART_BINDINGS_WESL, name), format!("{value}u"), "{name}");
        }
        assert!(SPRITE_PACKED_CLIENT_SHADOW_FLAGS_SHIFT + SPRITE_PACKED_CLIENT_SHADOW_FLAGS_BITS <= u32::BITS);
        let widest = SpriteInstanceBits {
            hue_id: u32::from(u16::MAX),
            sort_bias_ordinal: (1 << SPRITE_PACKED_SORT_BIAS_ORDINAL_BITS) - 1,
            depth_class: (1 << SPRITE_PACKED_DEPTH_CLASS_BITS) - 1,
            flat_quad: (1 << SPRITE_PACKED_FLAT_QUAD_BITS) - 1,
            hue_flags: STATIC_HUE_FLAG_APPLY | STATIC_HUE_FLAG_EC_SPRITE,
            client_shadow_flags: CLIENT_SHADOW_FLAG_CASTS | CLIENT_SHADOW_FLAG_WALL,
        };
        let instance = SpriteInstance { packed: widest.pack(), ..SpriteInstance::zeroed() };
        assert_eq!(instance.bits(), widest);
        for alone in [
            SpriteInstanceBits { hue_id: widest.hue_id, ..default() },
            SpriteInstanceBits { sort_bias_ordinal: widest.sort_bias_ordinal, ..default() },
            SpriteInstanceBits { depth_class: widest.depth_class, ..default() },
            SpriteInstanceBits { flat_quad: widest.flat_quad, ..default() },
            SpriteInstanceBits { hue_flags: widest.hue_flags, ..default() },
            SpriteInstanceBits { client_shadow_flags: widest.client_shadow_flags, ..default() },
        ] {
            let instance = SpriteInstance { packed: alone.pack(), ..SpriteInstance::zeroed() };
            assert_eq!(instance.bits(), alone);
        }
        let mut tied = instance;
        tied.set_sort_bias_ordinal(1);
        assert_eq!(tied.bits(), SpriteInstanceBits { sort_bias_ordinal: 1, ..widest });
    }
}
