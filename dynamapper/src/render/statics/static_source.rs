//! Which client's art, terrain texture and tile data draws a static (the source policy): its visual kind by style
//! and source, the surface-like statics' Enhanced terrain textures, the tile flags it reads, and the art source in effect.

use crate::settings::ClientTextureSource;
use crate::settings::{LandTextureSource, Settings};
use crate::console_logger::{self, LogAbout, LogSev};
use crate::render::assets::ec_item_surface::KR_ITEM_RECORD_BASE;
use crate::content::{
    KrItemPackagesRes, TexLandKrPackageRes, TexArtCcPackageRes, TexArtEcPackageRes, TexLandEcPackageRes, TileMetaPackageRes,
};
use crate::prelude::*;
use crate::render::effects::items::EffectItems;
use crate::render::effects::load::PlayableEffects;
use crate::world::effect_request::{EffectDisplay, EffectFrameArt, EffectStyle};
use bevy::prelude::*;
use bevy::platform::collections::{HashMap, HashSet};
use std::sync::Arc;
use super::item_frames::{enhanced_art_is_blank, shown_by_effect_alone, static_animation};
use super::static_batches::STATIC_FLAG_LAND_GRADE;
use uocf::enhanced::tileart::TaeFlag;

pub(crate) const CLASSIC_STATIC_ART_ID_OFFSET: u32 = 0x4000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum StaticVisualKind {
    CcRegular { art_id: u32, fallback_art_id: u32 },
    EcRegular { art_id: u32 },
    EcSurface { art_id: u32 },
    TexLandEc { resolution: SurfaceLikeTexLandEcResolution },
    /// The painted picture that stands in for the effect the Enhanced Client shows an item by, in the slot `slot` of
    /// `tex_art_ec.uddp`: an upright sprite as `EcRegular`.
    EffectStandIn { slot: u32 },
    Missing,
}

pub(crate) fn classic_static_visual_kind(graphic: u16,
    tilemeta: Option<&udd_assets::tilemeta::TileMetaItemTile>) -> StaticVisualKind {
    StaticVisualKind::CcRegular {
        art_id: u32::from(graphic) + CLASSIC_STATIC_ART_ID_OFFSET,
        fallback_art_id: tilemeta.map_or(u32::from(graphic), |m| m.cc_texture_id)
            .saturating_add(CLASSIC_STATIC_ART_ID_OFFSET),
    }
}

pub(crate) fn static_visual_renders_wet(kind: StaticVisualKind,
    tilemeta: Option<&udd_assets::tilemeta::TileMetaItemTile>,
    package: Option<&udd_assets::tilemeta::TileMetaPackage>, graphic: u32) -> bool {
    match kind {
        StaticVisualKind::Missing => false,
        StaticVisualKind::CcRegular { .. } =>
            static_tile_renders_wet(tilemeta, package, graphic, Some(ClientTextureSource::Cc)),
        _ => static_tile_renders_wet(tilemeta, package, graphic, Some(ClientTextureSource::Ec)),
    }
}

pub(super) const TILE_FLAG_BACKGROUND: u64 = 0x01;
pub(super) const TILE_FLAG_SURFACE: u64 = 0x200;
pub(super) const TILE_FLAG_BRIDGE: u64 = 0x400;
pub(super) const TILE_FLAG_FOLIAGE: u64 = 0x20_000;
pub(super) const TILE_FLAG_ROOF: u64 = 0x1000_0000;
/// NoShoot: the built floors (`static_continues_land`).
pub(super) const TILE_FLAG_NO_SHOOT: u64 = 0x2000;
/// IsWet flag — tile has tidal/water properties (matches tiledata.mul bit 0x80). An object property;
/// whether the art shader applies the animated sin/cos UV distortion is `static_tile_renders_wet`.
pub(super) const TILE_FLAG_WET: u64 = 0x80;
/// Animation: the item plays its `animdata.mul` frames (`item_frames::static_animation`).
pub(super) const TILE_FLAG_ANIMATION: u64 = 0x100_0000;
/// MultiMovable (ClassicUO TileFlag 0x10000000000): one more priority z, as ClassicUO's `AddGameObject` gives it.
pub(super) const TILE_FLAG_MULTI_MOVABLE: u64 = 0x100_0000_0000;
/// Surface-like: authored SurfaceLike, the Surface flag, or a static that renders wet.
/// `renders_wet` is `static_tile_renders_wet` for the art mode in use, so Classic mode keeps the IsWet
/// flag and Enhanced mode follows the water shader for items that have an EC material.
pub(crate) fn static_tile_is_surface_like(
    tilemeta: Option<&udd_assets::tilemeta::TileMetaItemTile>,
    renders_wet: bool,
) -> bool {
    let Some(meta) = tilemeta else {
        return false;
    };

    meta.is_surface_like() || meta.flags & TILE_FLAG_SURFACE != 0 || renders_wet
}

pub(super) fn static_tile_uses_tex_land_ec_surface_path(
    tilemeta: Option<&udd_assets::tilemeta::TileMetaItemTile>,
    renders_wet: bool,
) -> bool {
    static_tile_is_surface_like(tilemeta, renders_wet)
}

/// The terrain liquid an Enhanced surface-like static of `tile_id` is drawn with: the water-class terrain material
/// whose sampler identities its original item material shares (`source_liquid_payload_for_item`). Every other item
/// draws its own art. The texture-ref, terrain-provenance, wet-water and Classic-texture routes to a terrain slot,
/// which no item of the installed packages reached, are gone (user decision 2026-11-02).
fn resolve_surface_like_tex_land_ec_slot_id(
    tile_id: u32,
    tilemeta_package: Option<&udd_assets::tilemeta::TileMetaPackage>,
    tilemeta: Option<&udd_assets::tilemeta::TileMetaItemTile>,
    tex_land_ec: Option<&udd_assets::tex_land_ec::TexLandEcPackage>,
) -> Option<SurfaceLikeTexLandEcResolution> {
    // This path is Enhanced-only: wetness is the water shader for items with an EC material.
    let renders_wet = static_tile_renders_wet(tilemeta, tilemeta_package, tile_id, Some(ClientTextureSource::Ec));
    if !static_tile_uses_tex_land_ec_surface_path(tilemeta, renders_wet) {
        return None;
    }

    let package = tex_land_ec?;
    let tilemeta_package = tilemeta_package?;

    // Match the original item material's sampler identities to the terrain
    // material graph, rather than treating an item graphic as a land tile id.
    let refs = tilemeta_package.item_texture_refs(tile_id);
    let material = tilemeta_package.item_material(tile_id, 0)?;
    let payload = package.source_liquid_payload_for_item(material, refs)?;
    let base = package.resolve_material_render_layers(payload)[0]?;
    Some(SurfaceLikeTexLandEcResolution {
        runtime_slot_id: base.runtime_slot_id?,
        texture_repetition: base.texture_repetition,
        liquid_payload: Some(payload),
        kingdom_reborn: false,
    })
}

pub(super) fn valid_texture_repetition(repetition: f32) -> f32 {
    if repetition.is_finite() && repetition > 0.0 {
        repetition
    } else {
        1.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SurfaceLikeTexLandEcResolution {
    pub(crate) runtime_slot_id: u32,
    pub(super) texture_repetition: f32,
    pub(super) liquid_payload: Option<u32>,
    /// A slot of the Kingdom Reborn land package (`kingdom_reborn_static_visual_kind`), not of the Enhanced one.
    pub(crate) kingdom_reborn: bool,
}

pub(super) fn surface_like_ground_material_payload(liquid_payload: Option<u32>) -> (u32, u32) {
    liquid_payload.map_or((0, 0), |payload| (payload, 1))
}

#[cfg(test)]
pub(super) fn resolve_static_visual_kind(
    art_source: ClientTextureSource,
    tile_graphic: u16,
    tilemeta_package: Option<&udd_assets::tilemeta::TileMetaPackage>,
    tilemeta: Option<&udd_assets::tilemeta::TileMetaItemTile>,
    tex_art_ec: Option<&udd_assets::tex_art_ec::TexArtEcPackage>,
    tex_land_ec: Option<&udd_assets::tex_land_ec::TexLandEcPackage>,
) -> StaticVisualKind {
    match art_source {
        ClientTextureSource::Cc => {
            classic_static_visual_kind(tile_graphic, tilemeta)
        }
        ClientTextureSource::Ec => resolve_ec_static_visual_kind(
            tile_graphic,
            tex_art_ec.and_then(|package| package.present_slot(tile_graphic as u32))
                .is_some_and(|slot| slot.is_static()),
            tex_art_ec.and_then(|package| package.present_slot(tile_graphic as u32))
                .is_some_and(|slot| slot.is_land())
                && tileart_surface_has_visible_primary(tilemeta_package.map_or(&[], |package| package.item_texture_refs(tile_graphic as u32))),
            resolve_surface_like_tex_land_ec_slot_id(
                tile_graphic as u32,
                tilemeta_package,
                tilemeta,
                tex_land_ec,
            ),
        ),
    }
}

/// The style of the land (`StaticArtSourceState::land_style`), which the statics that continue it take whatever the art
/// source (`static_continues_land`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum StaticLandStyle {
    /// No land cache yet: every static keeps its art source.
    #[default]
    Unknown,
    /// The land page atlas holds Classic land (`LandRoutes::atlas`).
    Classic,
    /// The land page atlas holds Enhanced land.
    Enhanced,
    /// The land page atlas holds Kingdom Reborn land: the statics that continue it are drawn as for Enhanced land, from
    /// the Kingdom Reborn item packages where they hold them (`kingdom_reborn_static_visual_kind`).
    KingdomReborn,
}

impl StaticLandStyle {
    pub(super) fn of_land_atlas(atlas: LandTextureSource) -> Self {
        match atlas {
            LandTextureSource::Kr => Self::KingdomReborn,
            atlas if atlas.uses_enhanced_land() => Self::Enhanced,
            _ => Self::Classic,
        }
    }

    /// EC-layout land: Enhanced or Kingdom Reborn.
    pub(super) fn is_enhanced(self) -> bool {
        matches!(self, Self::Enhanced | Self::KingdomReborn)
    }
}

/// `land_style`: the statics that continue the land take its style (`static_continues_land`). Under Classic land
/// Enhanced art draws them from their Classic art, as Classic art mode does; under Enhanced or KR land Classic art draws
/// them the Enhanced way, as Enhanced art mode does.
pub(super) fn resolve_static_visual_kind_cached(
    art_source: ClientTextureSource,
    land_style: StaticLandStyle,
    tile_graphic: u16,
    tilemeta_package: Option<&udd_assets::tilemeta::TileMetaPackage>,
    tilemeta: Option<&udd_assets::tilemeta::TileMetaItemTile>,
    tex_art_cc: Option<&udd_assets::tex_art_cc::TexArtCcPackage>,
    tex_art_ec: Option<&udd_assets::tex_art_ec::TexArtEcPackage>,
    tex_land_ec: Option<&udd_assets::tex_land_ec::TexLandEcPackage>,
    surface_resolution_cache: &mut StaticSurfaceLikeResolutionCache,
) -> StaticVisualKind {
    let mut enhanced = || enhanced_static_visual_kind(tile_graphic, tilemeta_package, tilemeta, tex_art_ec,
        tex_land_ec, surface_resolution_cache);
    match art_source {
        ClientTextureSource::Cc => {
            let classic = classic_static_visual_kind(tile_graphic, tilemeta);
            if !land_style.is_enhanced() {
                return classic;
            }
            enhanced().filter(|&kind| static_continues_land(kind, tilemeta,
                surface_resolution_cache.landlike_item_texture(tile_graphic, tilemeta_package, tex_land_ec)))
                .unwrap_or(classic)
        }
        ClientTextureSource::Ec => {
            let Some(enhanced) = enhanced() else {
                return present_classic_static_visual_kind(tile_graphic, tilemeta, tex_art_cc)
                    .unwrap_or(StaticVisualKind::Missing);
            };
            (land_style == StaticLandStyle::Classic && static_continues_land(enhanced, tilemeta,
                surface_resolution_cache.landlike_item_texture(tile_graphic, tilemeta_package, tex_land_ec)))
                .then(|| present_classic_static_visual_kind(tile_graphic, tilemeta, tex_art_cc))
                .flatten()
                .unwrap_or(enhanced)
        }
    }
}

/// What Enhanced art draws for `tile_graphic`, or `None` when the EC art package has no image for it (Enhanced art mode
/// then falls back to its Classic art).
pub(super) fn enhanced_static_visual_kind(
    tile_graphic: u16,
    tilemeta_package: Option<&udd_assets::tilemeta::TileMetaPackage>,
    tilemeta: Option<&udd_assets::tilemeta::TileMetaItemTile>,
    tex_art_ec: Option<&udd_assets::tex_art_ec::TexArtEcPackage>,
    tex_land_ec: Option<&udd_assets::tex_land_ec::TexLandEcPackage>,
    surface_resolution_cache: &mut StaticSurfaceLikeResolutionCache,
) -> Option<StaticVisualKind> {
    let slot = tex_art_ec?.present_slot(u32::from(tile_graphic))?;
    Some(resolve_ec_static_visual_kind(
        tile_graphic,
        slot.is_static(),
        slot.is_land()
            && tileart_surface_has_visible_primary(tilemeta_package.map_or(&[], |package| package.item_texture_refs(tile_graphic as u32))),
        surface_resolution_cache.resolve_surface_like_tex_land_ec_slot_id(
            ClientTextureSource::Ec,
            tile_graphic as u32,
            tilemeta_package,
            tilemeta,
            tex_land_ec,
        ),
    ))
}

/// The Classic art of `tile_graphic` (`classic_static_visual_kind`), when the Classic art package has it.
pub(super) fn present_classic_static_visual_kind(
    tile_graphic: u16,
    tilemeta: Option<&udd_assets::tilemeta::TileMetaItemTile>,
    tex_art_cc: Option<&udd_assets::tex_art_cc::TexArtCcPackage>,
) -> Option<StaticVisualKind> {
    let classic = classic_static_visual_kind(tile_graphic, tilemeta);
    let StaticVisualKind::CcRegular { art_id, fallback_art_id } = classic else { unreachable!() };
    tex_art_cc.is_some_and(|p| p.present_slot(art_id).is_some() || p.present_slot(fallback_art_id).is_some())
        .then_some(classic)
}

/// What a static of `graphic` is drawn as from the art of `art_source` over the land of `land_style`, for all that draw
/// or pick statics: Kingdom Reborn's (`kr`) where it continues that land, and with `effect_picture` the frames of that
/// art where they show in an effect's place or beside it.
///
/// The Enhanced ones are the painted picture that stands in for an effect (`effect_stand_in_visual_kind`), or else the
/// Classic art where the Enhanced art leaves the item to an effect
/// (`StaticSurfaceLikeResolutionCache::effect_shows_item`), as for an item Enhanced art has no image of. The Classic
/// ones are the Classic art of the same items, and of an upright one that is animated beside its effect
/// (`StaticSurfaceLikeResolutionCache::animates_beside_effect`): the flame of a brazier would be painted beside Classic
/// fires. A still picture beside an effect is no frame of it, nor is a surface.
pub(crate) fn static_visual_kind(
    art_source: ClientTextureSource,
    land_style: StaticLandStyle,
    effect_picture: Option<EffectFrameArt>,
    graphic: u16,
    tilemeta_package: Option<&udd_assets::tilemeta::TileMetaPackage>,
    tex_art_cc: Option<&udd_assets::tex_art_cc::TexArtCcPackage>,
    tex_art_ec: Option<&udd_assets::tex_art_ec::TexArtEcPackage>,
    tex_land_ec: Option<&udd_assets::tex_land_ec::TexLandEcPackage>,
    kr: Option<KrStaticSources<'_>>,
    cache: &mut StaticSurfaceLikeResolutionCache,
) -> StaticVisualKind {
    let tilemeta = tilemeta_package.and_then(|package| package.item_tile(u32::from(graphic)));
    let kind = resolve_static_visual_kind_cached(art_source, land_style, graphic, tilemeta_package, tilemeta,
        tex_art_cc, tex_art_ec, tex_land_ec, cache);
    let kind = kr.and_then(|kr| kingdom_reborn_static_visual_kind(graphic, tilemeta_package, tilemeta, tex_art_ec,
        tex_land_ec, kr, cache)).unwrap_or(kind);
    let Some(frame_art) = effect_picture.filter(|_| kind.is_enhanced_item_art()) else { return kind };
    let by_effect_alone = cache.effect_shows_item(graphic, tilemeta_package, tex_art_ec);
    // A frame the map places by itself has no effect. One that is a surface continues the liquid round it as it is.
    let is_upright = matches!(kind, StaticVisualKind::EcRegular { .. });
    let stand_in =
        (by_effect_alone || is_upright).then(|| effect_stand_in_visual_kind(graphic, tex_art_ec)).flatten();
    let shows_classic = match (frame_art, stand_in) {
        (EffectFrameArt::Enhanced, Some(stand_in)) => return stand_in,
        (EffectFrameArt::Enhanced, None) => by_effect_alone,
        (EffectFrameArt::Classic, stand_in) => by_effect_alone || stand_in.is_some()
            || is_upright && cache.animates_beside_effect(graphic, tilemeta_package),
    };
    if shows_classic {
        present_classic_static_visual_kind(graphic, tilemeta, tex_art_cc).unwrap_or(kind)
    } else {
        kind
    }
}

/// The art of the frames that a static of `graphic` and `hue` shows for its effect, or `None` when the effect plays in
/// their place. They show with `display`, and where the effect draws nothing that lasts (`EffectItems::draws`).
pub(crate) fn effect_picture(
    display: EffectDisplay,
    frame_art: EffectFrameArt,
    effects: Option<&EffectItems>,
    graphic: u16,
    hue: u16,
) -> Option<EffectFrameArt> {
    let is_without_effect = effects.is_some_and(|effects| !effects.draws(graphic, hue));
    (display.shows_frames() || is_without_effect).then_some(frame_art)
}

/// The painted picture that stands in for the effect of the item `graphic`, when the package has one for each of its
/// frames; or that of the frame `graphic`, which the map also places by itself, among the items it is a frame of.
fn effect_stand_in_visual_kind(
    graphic: u16,
    tex_art_ec: Option<&udd_assets::tex_art_ec::TexArtEcPackage>,
) -> Option<StaticVisualKind> {
    let slot = tex_art_ec?.effect_stand_in(u32::from(graphic))?;
    Some(StaticVisualKind::EffectStandIn { slot })
}

/// The slots of the painted pictures that show the frames `items` of a requested effect: that which stands in for the
/// effect of a frame, else its own, unless that shows nothing without the effect. `None` when a frame has neither, as
/// the two arts do not mix in one animation.
pub(crate) fn painted_effect_pictures(
    items: &[u32],
    tex_art_ec: &udd_assets::tex_art_ec::TexArtEcPackage,
) -> Option<Vec<u32>> {
    let own_picture = |item| tex_art_ec.present_slot(item)
        .filter(|slot| slot.is_static() && !enhanced_art_is_blank(tex_art_ec, item))
        .map(|slot| slot.art_id);
    items.iter().map(|&item| tex_art_ec.effect_stand_in(item).or_else(|| own_picture(item))).collect()
}

/// The items, with their frames, whose stand-ins are painted for the liquid of the Enhanced land (udd-conv
/// `stand_in_repair`), and the light, linear, that brings them to that of the Kingdom Reborn land.
const STAND_IN_LIGHT_OVER_KR_LAND: &[(std::ops::RangeInclusive<u16>, [f32; 3])] = &[
    // The waterfalls and the burst of water: that water is darker.
    (0x34ED..=0x3530, [0.5, 0.5, 0.5]),
    // The lava falls: that lava is a darker red, and the grade of the land pales the fall's yellow, the more the
    // brighter it is.
    (0x1A19..=0x1A74, [0.7, 0.25, 0.3]),
];

/// The light a static of `graphic` drawn as `drawn` is multiplied by to match the land of `land_style`: other than 1
/// only for a picture that stands in for an effect.
pub(super) fn stand_in_light(drawn: Option<StaticVisualKind>, land_style: StaticLandStyle, graphic: u16) -> [f32; 3] {
    let matched = matches!(drawn, Some(StaticVisualKind::EffectStandIn { .. }))
        && land_style == StaticLandStyle::KingdomReborn;
    STAND_IN_LIGHT_OVER_KR_LAND.iter().find(|(items, _)| matched && items.contains(&graphic))
        .map_or([1.0; 3], |&(_, light)| light)
}

/// The two whole, animated tiles of swamp the maps place.
const SWAMP_TILE: u16 = 0x3241;
const TEAL_SWAMP_TILE: u16 = 0x3236;
/// All the whole tiles of swamp, with their further frames.
pub(super) const SWAMP_TILES: std::ops::RangeInclusive<u16> = 0x320D..=0x324A;

/// The item whose picture a static of `graphic` shows in the art of `art_source`: its own, but the swamp tile 0x3236
/// shows that of 0x3241 in Enhanced art, as in Kingdom Reborn's records. The Enhanced ones give it a teal picture,
/// which nothing else in a pool has. Its further frames 0x3237-0x323F keep theirs: no map places them, and Kingdom
/// Reborn gives them the pictures of the further frames of 0x3241, not that of 0x3241.
pub(crate) fn shown_item(graphic: u16, art_source: Option<ClientTextureSource>) -> u16 {
    if graphic == TEAL_SWAMP_TILE && art_source == Some(ClientTextureSource::Ec) { SWAMP_TILE } else { graphic }
}

/// Statics of still liquid that draw the land's own. The water has a height, unlike 0x1798 that looks the same, so in the
/// draw order it lies over a floor at its z, such as the pavers of a basin (map 0 at 5447,3121). The lava has none: the
/// one with a height, 0x3296, has a crust of rock and would lie over the foot of a fall, and no map has a floor there.
const STILL_WATER: u16 = 0x3494;
pub(super) const STILL_LAVA: u16 = 0x12EE;
const STILL_SWAMP: u16 = 0x326A;
/// What is seen through to the ground of its cell: an effect, or the painted picture that stands in for one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SeenThrough {
    /// The foot of a waterfall or of a lava fall, which faces this way, by cell.
    Foot(IVec2),
    /// The stirred water before a waterfall that faces this way, by cell.
    StirredWater(IVec2),
    /// The top of a waterfall or of a lava fall that faces this way, by cell.
    Crest(IVec2),
    /// The ripples, bubbles or whirl on a pool.
    Ripples,
}

/// The items, with their frames, whose stand-ins are seen through, and the still liquid they belong on.
const STAND_INS_OVER_LIQUID: &[(std::ops::RangeInclusive<u16>, u16, SeenThrough)] = &[
    (0x34FF..=0x3504, STILL_WATER, SeenThrough::Foot(IVec2::X)),
    (0x3505..=0x350A, STILL_WATER, SeenThrough::StirredWater(IVec2::X)),
    (0x351D..=0x3522, STILL_WATER, SeenThrough::Foot(IVec2::Y)),
    (0x3523..=0x3528, STILL_WATER, SeenThrough::StirredWater(IVec2::Y)),
    (0x1A37..=0x1A42, STILL_LAVA, SeenThrough::Foot(IVec2::X)),
    (0x1A65..=0x1A70, STILL_LAVA, SeenThrough::Foot(IVec2::Y)),
    (0x3213..=0x3213, STILL_SWAMP, SeenThrough::Ripples),
];

/// The further items whose effects are seen through, and the still liquid they belong on. The pictures that stand in
/// for them cover their cell: whole tiles of liquid (`is_effect_liquid_tile`), and the tops of the falls.
const EFFECTS_OVER_LIQUID: &[(std::ops::RangeInclusive<u16>, u16, SeenThrough)] = &[
    (0x34ED..=0x34F8, STILL_WATER, SeenThrough::Crest(IVec2::X)),
    (0x350B..=0x3516, STILL_WATER, SeenThrough::Crest(IVec2::Y)),
    (0x1A19..=0x1A1D, STILL_LAVA, SeenThrough::Crest(IVec2::X)),
    (0x1A47..=0x1A4B, STILL_LAVA, SeenThrough::Crest(IVec2::Y)),
    (0x34D1..=0x34D1, STILL_WATER, SeenThrough::Ripples),
    // The whirlpools.
    (0x3490..=0x3490, STILL_WATER, SeenThrough::Ripples),
    (0x34B5..=0x34B5, STILL_WATER, SeenThrough::Ripples),
    (0x320D..=0x320D, STILL_SWAMP, SeenThrough::Ripples),
    (0x321A..=0x321A, STILL_SWAMP, SeenThrough::Ripples),
    (0x3220..=0x3220, STILL_SWAMP, SeenThrough::Ripples),
    (0x3226..=0x3226, STILL_SWAMP, SeenThrough::Ripples),
    (0x2B5C..=0x2B5C, STILL_LAVA, SeenThrough::Ripples),
    (0x343B..=0x343B, STILL_LAVA, SeenThrough::Ripples),
    (0x3447..=0x3447, STILL_LAVA, SeenThrough::Ripples),
];

/// The static of still liquid the stand-in of `graphic` belongs on, where nothing below it draws that liquid, as on
/// the tiers of a fall and in the pools of the dungeons; and what the stand-in is.
pub(super) fn liquid_under_stand_in(graphic: u16) -> Option<(u16, SeenThrough)> {
    STAND_INS_OVER_LIQUID.iter().find(|(items, ..)| items.contains(&graphic)).map(|&(_, liquid, kind)| (liquid, kind))
}

/// As `liquid_under_stand_in`, for the effect of `graphic` itself.
pub(super) fn liquid_under_effect(graphic: u16) -> Option<(u16, SeenThrough)> {
    liquid_under_stand_in(graphic).or_else(|| EFFECTS_OVER_LIQUID.iter()
        .find(|(items, ..)| items.contains(&graphic)).map(|&(_, liquid, kind)| (liquid, kind)))
}

/// A fall that faces one way: its pieces, the crests, the walls, the feet and the water before them, and the walls
/// among them, all with their frames.
pub(super) struct Fall {
    pub(super) pieces: std::ops::RangeInclusive<u16>,
    pub(super) walls: std::ops::RangeInclusive<u16>,
}

/// The waterfall and the lava fall that face south-east, then those that face south-west.
const FALLS: [Fall; 4] = [
    Fall { pieces: 0x34ED..=0x350A, walls: 0x34F9..=0x34FE },
    Fall { pieces: 0x1A19..=0x1A42, walls: 0x1A1E..=0x1A36 },
    Fall { pieces: 0x350B..=0x3528, walls: 0x3517..=0x351C },
    Fall { pieces: 0x1A47..=0x1A70, walls: 0x1A4C..=0x1A64 },
];

/// The fall `graphic` is a piece of.
pub(super) fn fall_of(graphic: u16) -> Option<&'static Fall> {
    FALLS.iter().find(|fall| fall.pieces.contains(&graphic))
}

/// Whether `graphic` is a piece of a fall, a tile of swamp or another item with still liquid under its effect
/// (`liquid_under_effect`).
pub(super) fn is_fall_piece_or_liquid_tile(graphic: u16) -> bool {
    fall_of(graphic).is_some() || SWAMP_TILES.contains(&graphic) || liquid_under_effect(graphic).is_some()
}

/// Whether the Enhanced Client shows the item `graphic` by an effect alone: its Enhanced art is blank
/// (`shown_by_effect_alone`), and its tileart record has an effect. An item with blank art and no effect shows nothing
/// there: most are the parts of a tree, a sail or a lighthouse that the art of the part beside them holds. Nor does a
/// HoverOver item, whose picture and effect the client leaves out alike (docs/client_research/ghidra-item-animation).
fn effect_shows_enhanced_item(
    graphic: u16,
    tilemeta_package: &udd_assets::tilemeta::TileMetaPackage,
    tex_art_ec: &udd_assets::tex_art_ec::TexArtEcPackage,
) -> bool {
    let item = u32::from(graphic);
    let tile = tilemeta_package.item_tile(item);
    let blank = |item: u32| enhanced_art_is_blank(tex_art_ec, item);
    let animation = static_animation(StaticVisualKind::EcRegular { art_id: item }, graphic, false, tile,
        Some(tilemeta_package));
    shown_by_effect_alone(item, animation.map_or(&[], |animation| animation.frames), blank)
        && enhanced_item_has_effect(graphic, tilemeta_package)
}

/// Whether the tileart record of the item `graphic` has an effect that the Enhanced Client draws, which it does not for
/// a HoverOver item.
fn enhanced_item_has_effect(graphic: u16, tilemeta_package: &udd_assets::tilemeta::TileMetaPackage) -> bool {
    let item = u32::from(graphic);
    tilemeta_package.item_tile(item).is_none_or(|tile| tile.flags & TaeFlag::HoverOver.bits() == 0)
        && tilemeta_package.tileart_records().parse(item)
            .is_some_and(|record| record.is_ok_and(|record| !record.effects.is_empty()))
}

/// The Kingdom Reborn packages the statics that continue the Kingdom Reborn land are drawn from
/// (`kingdom_reborn_static_visual_kind`).
#[derive(bevy::ecs::system::SystemParam)]
pub struct KrStaticPackages<'w> {
    items: Option<Res<'w, KrItemPackagesRes>>,
    land: Option<Res<'w, TexLandKrPackageRes>>,
}

impl KrStaticPackages<'_> {
    /// The packages, when the item packages and the land package are all there.
    pub(crate) fn sources(&self) -> Option<KrStaticSources<'_>> {
        let (items, land) = (self.items.as_deref()?, self.land.as_deref()?);
        Some(KrStaticSources { tilemeta: &items.tilemeta, art: &items.art, land: &land.0 })
    }

    /// The packages of `sources`, for a reader off the main thread.
    pub(crate) fn shared(&self) -> Option<KrStaticShared> {
        let (items, land) = (self.items.as_deref()?, self.land.as_deref()?);
        Some(KrStaticShared { tilemeta: items.tilemeta.clone(), art: items.art.clone(), land: land.0.clone() })
    }

    /// Whether a package arrived or changed.
    pub(crate) fn is_changed(&self) -> bool {
        self.items.as_ref().is_some_and(|items| items.is_changed())
            || self.land.as_ref().is_some_and(|land| land.is_changed())
    }
}

/// The packages of [`KrStaticSources`], owned (`KrStaticPackages::shared`).
#[derive(Clone)]
pub(crate) struct KrStaticShared {
    tilemeta: std::sync::Arc<udd_assets::tilemeta::TileMetaPackage>,
    art: std::sync::Arc<udd_assets::tex_art_ec::TexArtEcPackage>,
    land: std::sync::Arc<udd_assets::tex_land_ec::TexLandEcPackage>,
}

impl KrStaticShared {
    pub(crate) fn sources(&self) -> KrStaticSources<'_> {
        KrStaticSources { tilemeta: &self.tilemeta, art: &self.art, land: &self.land }
    }
}

/// The Kingdom Reborn tile data, item art (in the Enhanced layouts) and land.
#[derive(Clone, Copy)]
pub(crate) struct KrStaticSources<'a> {
    pub(crate) tilemeta: &'a udd_assets::tilemeta::TileMetaPackage,
    /// An overlay over the Enhanced art: the items whose world art Kingdom Reborn draws differently ([`Self::art_slot`]).
    pub(crate) art: &'a std::sync::Arc<udd_assets::tex_art_ec::TexArtEcPackage>,
    pub(crate) land: &'a std::sync::Arc<udd_assets::tex_land_ec::TexLandEcPackage>,
}

impl<'a> KrStaticSources<'a> {
    /// The present Kingdom Reborn art slot of `graphic`, read through the overlay over the Enhanced art `enhanced`, with
    /// the package holding it.
    pub(crate) fn art_slot(self, enhanced: Option<&'a udd_assets::tex_art_ec::TexArtEcPackage>, graphic: u32)
        -> Option<(&'a udd_assets::tex_art_ec::TexArtEcPackage, &'a udd_assets::tex_art_ec::TexArtEcSlotRecord)> {
        self.art.overlay_slot(enhanced.unwrap_or(self.art.as_ref()), graphic)
    }
}

impl StaticVisualKind {
    /// The kind drawn from the Kingdom Reborn packages: its art ids and `material_item_id` from
    /// `KR_ITEM_RECORD_BASE`, its ground slots in the Kingdom Reborn land.
    pub(super) fn kingdom_reborn(self) -> Self {
        match self {
            Self::EcRegular { art_id } => Self::EcRegular { art_id: art_id + KR_ITEM_RECORD_BASE },
            Self::EcSurface { art_id } => Self::EcSurface { art_id: art_id + KR_ITEM_RECORD_BASE },
            Self::TexLandEc { resolution } => Self::TexLandEc {
                resolution: SurfaceLikeTexLandEcResolution { kingdom_reborn: true, ..resolution },
            },
            kind @ (Self::CcRegular { .. } | Self::EffectStandIn { .. } | Self::Missing) => kind,
        }
    }

    /// Whether this is the item's own Enhanced art, neither a land texture nor Kingdom Reborn's, which has no effect.
    fn is_enhanced_item_art(self) -> bool {
        matches!(self, Self::EcRegular { .. } | Self::EcSurface { .. }) && !self.is_kingdom_reborn()
    }

    pub(super) fn is_kingdom_reborn(self) -> bool {
        match self {
            Self::EcRegular { art_id } | Self::EcSurface { art_id } => art_id >= KR_ITEM_RECORD_BASE,
            Self::TexLandEc { resolution } => resolution.kingdom_reborn,
            Self::CcRegular { .. } | Self::EffectStandIn { .. } | Self::Missing => false,
        }
    }

    /// The item of the item lookups (`ec_item_surface`, `ec_item_liquid`) a static of `graphic` drawn as this kind reads.
    pub(super) fn material_item_id(self, graphic: u16) -> u32 {
        u32::from(graphic) + if self.is_kingdom_reborn() { KR_ITEM_RECORD_BASE } else { 0 }
    }
}

/// Under the Kingdom Reborn land (`StaticLandStyle::KingdomReborn`), a static that continues the land
/// (`static_continues_land`) by the Enhanced data or by Kingdom Reborn's is drawn as Kingdom Reborn draws it: its item
/// art, material and land textures, so it matches the land under and around it (the grass, liquids, lava and swamp, and
/// the water 0x34D2, a sprite in KR). `None` keeps the kind of `resolve_static_visual_kind_cached`: a static that does
/// not continue the land, or one the Kingdom Reborn art lacks (logged once).
pub(super) fn kingdom_reborn_static_visual_kind(
    tile_graphic: u16,
    tilemeta_package: Option<&udd_assets::tilemeta::TileMetaPackage>,
    tilemeta: Option<&udd_assets::tilemeta::TileMetaItemTile>,
    tex_art_ec: Option<&udd_assets::tex_art_ec::TexArtEcPackage>,
    tex_land_ec: Option<&udd_assets::tex_land_ec::TexLandEcPackage>,
    kr: KrStaticSources<'_>,
    cache: &mut StaticSurfaceLikeResolutionCache,
) -> Option<StaticVisualKind> {
    if let Some(&cached) = cache.kingdom_reborn_kinds.get(&tile_graphic) {
        return cached;
    }
    let graphic = u32::from(tile_graphic);
    let enhanced_continues = enhanced_static_visual_kind(tile_graphic, tilemeta_package, tilemeta, tex_art_ec,
        tex_land_ec, cache).is_some_and(|kind| static_continues_land(kind, tilemeta,
            cache.landlike_item_texture(tile_graphic, tilemeta_package, tex_land_ec)));
    let kr_tilemeta = kr.tilemeta.item_tile(graphic);
    let kr_kind = kr.art_slot(tex_art_ec, graphic).map(|(_, slot)| resolve_ec_static_visual_kind(
        tile_graphic,
        slot.is_static(),
        slot.is_land() && tileart_surface_has_visible_primary(kr.tilemeta.item_texture_refs(graphic)),
        resolve_surface_like_tex_land_ec_slot_id(graphic, Some(kr.tilemeta), kr_tilemeta, Some(kr.land.as_ref())),
    ));
    let kr_terrain_textures = cache.kingdom_reborn_terrain_textures.get_or_insert_with(|| terrain_texture_ids(kr.land));
    let kr_continues = kr_kind.is_some_and(|kind| static_continues_land(kind, kr_tilemeta,
        item_draws_terrain_texture(graphic, Some(kr.tilemeta), kr_terrain_textures)));
    let kind = if !(enhanced_continues || kr_continues) {
        None
    } else if let Some(kind) = kr_kind {
        Some(kind.kingdom_reborn())
    } else {
        console_logger::one(LogSev::Info, LogAbout::RenderWorldArt, &format!(
            "Static {tile_graphic:#06x} continues the land, but the Kingdom Reborn art (the overlay in \
             tex_art_ec.uddp) lacks it: it keeps the Enhanced item data under the Kingdom Reborn land."));
        None
    };
    cache.kingdom_reborn_kinds.insert(tile_graphic, kind);
    kind
}

/// The tile data a static of `graphic` drawn as `kind` is drawn and picked by, the package and its item: Kingdom
/// Reborn's (`kr`) for a kind drawn from the Kingdom Reborn packages, as the KR client draws its art by its own tileart
/// (its NoDraw, Surface and Rotated flags differ from the Enhanced ones on some of the statics that continue the land);
/// `cc_art`, the clients' tables without the tilemeta overrides (`TileMetaPackageRes::for_art`), for one drawn with
/// Classic art, which the overrides were not measured against; else the Enhanced `enhanced`.
pub(crate) fn drawn_tile_data<'a>(
    kind: Option<StaticVisualKind>,
    graphic: u16,
    enhanced: Option<&'a udd_assets::tilemeta::TileMetaPackage>,
    cc_art: Option<&'a udd_assets::tilemeta::TileMetaPackage>,
    kr: Option<KrStaticSources<'a>>,
) -> (Option<&'a udd_assets::tilemeta::TileMetaPackage>, Option<&'a udd_assets::tilemeta::TileMetaItemTile>) {
    let package = match (kind, kr) {
        (Some(kind), Some(kr)) if kind.is_kingdom_reborn() => Some(kr.tilemeta),
        (Some(StaticVisualKind::CcRegular { .. }), _) => cc_art,
        _ => enhanced,
    };
    (package, package.and_then(|package| package.item_tile(u32::from(graphic))))
}

/// Whether a static continues the land, so it takes the land's style (`StaticLandStyle`) whatever the art source.
/// `enhanced` is what Enhanced art draws for it; `terrain_texture` is `landlike_item_texture`. The data decides:
/// - its Enhanced material is drawn from the terrain: a land liquid (`TexLandEc` with a liquid payload: the water and
///   foam 0x1796–0x17B2 and 0x346E–0x34D2, the acid and the lava the same water shader draws), or an item surface or
///   land-textured item whose visible texture a terrain material draws (grass, dirt, snow, swamp, the lava fields);
/// - and it is not a built floor (NoShoot): cobblestones, pavers, marble, flagstones, bricks and the other town floors
///   share the terrain textures of the town floor land, but the maps place them almost only raised or roofed, as house,
///   castle and dungeon floors, so they keep their art source (docs/agent_notes/water_terrain_static_resolution.md).
pub(super) fn static_continues_land(
    enhanced: StaticVisualKind,
    tilemeta: Option<&udd_assets::tilemeta::TileMetaItemTile>,
    terrain_texture: bool,
) -> bool {
    let built_floor = tilemeta.is_some_and(|meta| meta.flags & TILE_FLAG_NO_SHOOT != 0);
    match enhanced {
        StaticVisualKind::TexLandEc { resolution } if resolution.liquid_payload.is_some() => true,
        StaticVisualKind::TexLandEc { .. } | StaticVisualKind::EcSurface { .. } => terrain_texture && !built_floor,
        StaticVisualKind::CcRegular { .. } | StaticVisualKind::EcRegular { .. }
        | StaticVisualKind::EffectStandIn { .. } | StaticVisualKind::Missing => false,
    }
}

/// `STATIC_FLAG_LAND_GRADE` for a static of `tile_graphic` drawn as `visual_kind`: set when it continues the land by
/// the Enhanced data (`static_continues_land`, whatever the art source and land), or is drawn from the Kingdom Reborn
/// packages, which only the statics that continue the KR land are (`kingdom_reborn_static_visual_kind`), or is foliage
/// by the tile data it is drawn by (`drawn_flags`, `drawn_tile_data`): the leaves take the knee tuned for the grass, as
/// without it they stood out of the KR screenshots' foliage, while trunks without the Foliage flag keep their colour.
pub(super) fn land_grade_flag(
    visual_kind: StaticVisualKind,
    tile_graphic: u16,
    drawn_flags: u64,
    tilemeta_package: Option<&udd_assets::tilemeta::TileMetaPackage>,
    tilemeta: Option<&udd_assets::tilemeta::TileMetaItemTile>,
    tex_art_ec: Option<&udd_assets::tex_art_ec::TexArtEcPackage>,
    tex_land_ec: Option<&udd_assets::tex_land_ec::TexLandEcPackage>,
    cache: &mut StaticSurfaceLikeResolutionCache,
) -> u32 {
    let continues = visual_kind.is_kingdom_reborn()
        || drawn_flags & TILE_FLAG_FOLIAGE != 0
        || enhanced_static_visual_kind(tile_graphic, tilemeta_package, tilemeta, tex_art_ec, tex_land_ec, cache)
            .is_some_and(|kind| static_continues_land(kind, tilemeta,
                cache.landlike_item_texture(tile_graphic, tilemeta_package, tex_land_ec)));
    if continues { STATIC_FLAG_LAND_GRADE } else { 0 }
}

/// Whether one of the visible Enhanced textures of item `tile_id` (its world-art base layers) is a texture a terrain
/// material of the EC land package draws.
fn item_draws_terrain_texture(
    tile_id: u32,
    tilemeta_package: Option<&udd_assets::tilemeta::TileMetaPackage>,
    terrain_textures: &HashSet<u32>,
) -> bool {
    tilemeta_package.is_some_and(|package| package.item_texture_refs(tile_id).iter().any(|texture_ref|
        texture_ref.is_world_art() && !texture_ref.is_auxiliary()
            && matches!(texture_ref.stable_role(), udd_assets::tilemeta::EcMaterialStableRole::Base
                | udd_assets::tilemeta::EcMaterialStableRole::SecondaryBase)
            && terrain_textures.contains(&texture_ref.texture_id)))
}

/// The textures the terrain materials of the EC land package draw: each terrain record's selected and primary texture.
fn terrain_texture_ids(tex_land_ec: &udd_assets::tex_land_ec::TexLandEcPackage) -> HashSet<u32> {
    tex_land_ec.terrain_provenance().iter()
        .flat_map(|record| [record.selected_texture_id, record.primary_texture_id])
        .filter(|&texture_id| texture_id != udd_assets::tex_land_ec::MISSING_TEXTURE_ID)
        .collect()
}

pub(super) fn tileart_surface_has_visible_primary(
    refs: &[udd_assets::tilemeta::TileMetaItemTextureRef],
) -> bool {
    use udd_assets::tilemeta::EcMaterialStableRole;
    // Some packed land slots contain the first source support image, not albedo.
    // Water's primary-selected alpha/normal input must use its visible material
    // route instead of painting that support image onto a tileart ground quad.
    // The packer uses ArtData.ec_texture, preserved as PRIMARY_SELECTED. The
    // runtime's role-aware main selector can choose a different source image;
    // it cannot change the pixels already stored in the tileart atlas.
    // The rejected roles are the shader inputs that the former file-name roles (alpha mask, generic
    // mask, noise, normal-like, image support, effect-only) were mapped to.
    !refs.iter().find(|texture_ref| texture_ref.is_world_art() && texture_ref.is_primary_selected())
        .is_some_and(|texture_ref| matches!(texture_ref.stable_role(),
        EcMaterialStableRole::BlendAlpha | EcMaterialStableRole::HueMask
            | EcMaterialStableRole::Noise | EcMaterialStableRole::WaterBump
            | EcMaterialStableRole::Unused | EcMaterialStableRole::Unknown
    ))
}

pub(super) fn resolve_ec_static_visual_kind(
    tile_graphic: u16,
    has_tex_art_ec_static_slot: bool,
    has_tex_art_ec_surface_slot: bool,
    surface_like_land_resolution: Option<SurfaceLikeTexLandEcResolution>,
) -> StaticVisualKind {
    if has_tex_art_ec_static_slot {
        // Walkable sprites (stairs, bridges, furniture) still own their art.
        // The Surface tiledata flag does not make their graphic id a land id.
        StaticVisualKind::EcRegular { art_id: tile_graphic as u32 }
    } else if let Some(resolution) = surface_like_land_resolution {
        // A terrain liquid, the only resolution `resolve_surface_like_tex_land_ec_slot_id` makes: it takes the
        // place of the item's own surface art.
        StaticVisualKind::TexLandEc { resolution }
    } else if has_tex_art_ec_surface_slot {
        // Tileart owns this image and its sampling window. A terrain texture with
        // the same source id cannot replace an authored item-owned surface.
        StaticVisualKind::EcSurface { art_id: tile_graphic as u32 }
    } else {
        StaticVisualKind::EcRegular {
            art_id: tile_graphic as u32,
        }
    }
}

/// Whether a static takes the wet render path (animated water UV distortion). This is a render
/// decision, not the object property: `TileMetaItemTile::is_wet` (IsWet) stays the gameplay flag.
/// - Classic art mode: the IsWet flag.
/// - Enhanced art mode, item with an EC material: only its shader decides (`UOWaterShader`); IsWet
///   does not override it, so water-like sprite-shader items render dry.
/// - Enhanced art mode, item without an EC material: it draws the Classic fallback art, so IsWet.
pub(crate) fn static_tile_renders_wet(
    tilemeta: Option<&udd_assets::tilemeta::TileMetaItemTile>,
    tilemeta_package: Option<&udd_assets::tilemeta::TileMetaPackage>,
    art_id: u32,
    art_source: Option<ClientTextureSource>,
) -> bool {
    let classic_wet = tilemeta.is_some_and(udd_assets::tilemeta::TileMetaItemTile::is_wet);
    if art_source != Some(ClientTextureSource::Ec) {
        return classic_wet;
    }
    match tilemeta_package.filter(|package| package.has_ec_material(art_id)) {
        Some(package) => package.uses_water_shader(art_id),
        None => classic_wet,
    }
}

#[derive(Resource, Default)]
pub struct StaticArtSourceState {
    pub active_source: Option<ClientTextureSource>,
    pub warned_unavailable_source: Option<ClientTextureSource>,
    /// The style of the land page atlas (`LandRoutes::atlas`), which the statics that continue the land take
    /// (`static_continues_land`).
    pub land_style: StaticLandStyle,
    /// The effects the statics play, once they can be drawn; `None` while they are not to play.
    pub(crate) effect_items: Option<Arc<EffectItems>>,
    /// How they are drawn once they can be.
    chosen_effect_display: EffectDisplay,
    /// The art of their frames.
    pub(crate) effect_frames: EffectFrameArt,
}

impl StaticArtSourceState {
    /// `effect_picture` for a static of `graphic` and `hue`.
    pub(crate) fn effect_picture(&self, graphic: u16, hue: u16) -> Option<EffectFrameArt> {
        effect_picture(self.effect_display(), self.effect_frames, self.effect_items.as_deref(), graphic, hue)
    }

    /// How the effects of the statics are drawn at present: as frames until their particles can be drawn.
    pub(crate) fn effect_display(&self) -> EffectDisplay {
        if self.effect_items.is_some() { self.chosen_effect_display } else { EffectDisplay::Frames }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct StaticSurfaceLikeResolutionCacheKey {
    pub(super) art_source: u8,
    pub(super) tile_id: u32,
}

#[derive(Resource, Default)]
pub struct StaticSurfaceLikeResolutionCache {
    entries: HashMap<StaticSurfaceLikeResolutionCacheKey, Option<SurfaceLikeTexLandEcResolution>>,
    /// `terrain_texture_ids`, read once from the EC land package.
    terrain_textures: Option<HashSet<u32>>,
    /// `item_draws_terrain_texture` by item.
    terrain_texture_items: HashMap<u16, bool>,
    /// `kingdom_reborn_static_visual_kind` by item.
    kingdom_reborn_kinds: HashMap<u16, Option<StaticVisualKind>>,
    /// `terrain_texture_ids` of the Kingdom Reborn land package.
    kingdom_reborn_terrain_textures: Option<HashSet<u32>>,
    /// `effect_shows_enhanced_item` by item.
    effect_items: HashMap<u16, bool>,
    /// `animates_beside_effect` by item.
    items_animated_beside_effects: HashMap<u16, bool>,
}

impl StaticSurfaceLikeResolutionCache {
    /// Whether item `tile_graphic` draws a terrain texture in Enhanced art (`item_draws_terrain_texture`).
    pub(super) fn landlike_item_texture(
        &mut self,
        tile_graphic: u16,
        tilemeta_package: Option<&udd_assets::tilemeta::TileMetaPackage>,
        tex_land_ec: Option<&udd_assets::tex_land_ec::TexLandEcPackage>,
    ) -> bool {
        if let Some(&cached) = self.terrain_texture_items.get(&tile_graphic) {
            return cached;
        }
        let Some(tex_land_ec) = tex_land_ec else { return false; };
        let terrain_textures = self.terrain_textures.get_or_insert_with(|| terrain_texture_ids(tex_land_ec));
        let draws = item_draws_terrain_texture(u32::from(tile_graphic), tilemeta_package, terrain_textures);
        self.terrain_texture_items.insert(tile_graphic, draws);
        draws
    }

    /// Whether the Enhanced Client shows the item `graphic`, drawn from its own Enhanced art
    /// (`StaticVisualKind::is_enhanced_item_art`), by an effect alone (`effect_shows_enhanced_item`).
    fn effect_shows_item(
        &mut self,
        graphic: u16,
        tilemeta_package: Option<&udd_assets::tilemeta::TileMetaPackage>,
        tex_art_ec: Option<&udd_assets::tex_art_ec::TexArtEcPackage>,
    ) -> bool {
        let (Some(tilemeta_package), Some(tex_art_ec)) = (tilemeta_package, tex_art_ec) else { return false; };
        *self.effect_items.entry(graphic)
            .or_insert_with(|| effect_shows_enhanced_item(graphic, tilemeta_package, tex_art_ec))
    }

    /// Whether the Enhanced picture of the item `graphic` is animated, and has an effect beside it.
    fn animates_beside_effect(
        &mut self,
        graphic: u16,
        tilemeta_package: Option<&udd_assets::tilemeta::TileMetaPackage>,
    ) -> bool {
        let Some(tilemeta_package) = tilemeta_package else { return false; };
        *self.items_animated_beside_effects.entry(graphic).or_insert_with(||
            tilemeta_package.item_tile(graphic.into()).is_some_and(|tile| tile.ec_animated())
                && enhanced_item_has_effect(graphic, tilemeta_package))
    }

    fn resolve_surface_like_tex_land_ec_slot_id(
        &mut self,
        art_source: ClientTextureSource,
        tile_id: u32,
        tilemeta_package: Option<&udd_assets::tilemeta::TileMetaPackage>,
        tilemeta: Option<&udd_assets::tilemeta::TileMetaItemTile>,
        tex_land_ec: Option<&udd_assets::tex_land_ec::TexLandEcPackage>,
    ) -> Option<SurfaceLikeTexLandEcResolution> {
        let key = StaticSurfaceLikeResolutionCacheKey {
            art_source: static_surface_like_resolution_art_source_tag(art_source),
            tile_id,
        };
        self.get_or_insert_with(key, || {
            resolve_surface_like_tex_land_ec_slot_id(
                tile_id,
                tilemeta_package,
                tilemeta,
                tex_land_ec,
            )
        })
    }

    pub(super) fn get_or_insert_with(
        &mut self,
        key: StaticSurfaceLikeResolutionCacheKey,
        resolve: impl FnOnce() -> Option<SurfaceLikeTexLandEcResolution>,
    ) -> Option<SurfaceLikeTexLandEcResolution> {
        if let Some(cached) = self.entries.get(&key).copied() {
            return cached;
        }

        let resolved = resolve();
        self.entries.insert(key, resolved);
        resolved
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }
}

pub(super) fn static_surface_like_resolution_art_source_tag(source: ClientTextureSource) -> u8 {
    match source {
        ClientTextureSource::Cc => 0,
        ClientTextureSource::Ec => 1,
    }
}

fn source_available(
    source: ClientTextureSource,
    tex_art_cc_res: Option<&Res<TexArtCcPackageRes>>,
    tex_art_ec_res: Option<&Res<TexArtEcPackageRes>>,
    tex_land_ec_res: Option<&Res<TexLandEcPackageRes>>,
    tilemeta_res: Option<&Res<TileMetaPackageRes>>,
) -> bool {
    match source {
        ClientTextureSource::Cc => tex_art_cc_res.is_some(),
        ClientTextureSource::Ec => {
            tex_art_ec_res.is_some() && tex_land_ec_res.is_some() && tilemeta_res.is_some()
        }
    }
}

pub(super) fn resolve_effective_art_source(
    requested_source: ClientTextureSource,
    tex_art_cc_res: Option<&Res<TexArtCcPackageRes>>,
    tex_art_ec_res: Option<&Res<TexArtEcPackageRes>>,
    tex_land_ec_res: Option<&Res<TexLandEcPackageRes>>,
    tilemeta_res: Option<&Res<TileMetaPackageRes>>,
) -> Option<ClientTextureSource> {
    if source_available(
        requested_source,
        tex_art_cc_res,
        tex_art_ec_res,
        tex_land_ec_res,
        tilemeta_res,
    ) {
        return Some(requested_source);
    }

    ClientTextureSource::ALL.into_iter().find(|candidate| {
        *candidate != requested_source
            && source_available(
                *candidate,
                tex_art_cc_res,
                tex_art_ec_res,
                tex_land_ec_res,
                tilemeta_res,
            )
    })
}

/// The effects the statics play with `display`, those they play now being `present`: none where that shows no
/// particles, else those `loaded`. They stay once there, even while the pass compiles its pipelines again.
pub(super) fn played_effects(
    present: Option<&Arc<EffectItems>>,
    display: EffectDisplay,
    loaded: impl FnOnce() -> Option<Arc<EffectItems>>,
) -> Option<Arc<EffectItems>> {
    if !display.shows_particles() {
        return None;
    }
    present.cloned().or_else(loaded)
}

pub(crate) fn sys_sync_static_art_source(
    settings: Res<Settings>,
    tex_art_cc_res: Option<Res<TexArtCcPackageRes>>,
    tex_art_ec_res: Option<Res<TexArtEcPackageRes>>,
    tex_land_ec_res: Option<Res<TexLandEcPackageRes>>,
    tilemeta_res: Option<Res<TileMetaPackageRes>>,
    land_cache: Option<Res<crate::render::assets::land::cache::LandTextureCache>>,
    effects: PlayableEffects,
    mut source_state: ResMut<StaticArtSourceState>,
) {
    let land_style = land_cache.map_or(StaticLandStyle::Unknown,
        |cache| StaticLandStyle::of_land_atlas(cache.routes().atlas()));
    // This and the effects are written only on a change, like `warned_unavailable_source` below.
    if source_state.land_style != land_style {
        source_state.land_style = land_style;
    }

    let requested_source = settings.graphics.art_texture_source;
    let effective_source = resolve_effective_art_source(
        requested_source,
        tex_art_cc_res.as_ref(),
        tex_art_ec_res.as_ref(),
        tex_land_ec_res.as_ref(),
        tilemeta_res.as_ref(),
    );

    let EffectStyle { display, frame_art, .. } = settings.world_rendering.effect_style(effective_source);
    let effect_items = played_effects(source_state.effect_items.as_ref(), display, || effects.items());
    if source_state.effect_items.is_some() != effect_items.is_some() {
        source_state.effect_items = effect_items;
    }
    if (source_state.chosen_effect_display, source_state.effect_frames) != (display, frame_art) {
        (source_state.chosen_effect_display, source_state.effect_frames) = (display, frame_art);
    }

    if effective_source != Some(requested_source)
        && source_state.warned_unavailable_source != Some(requested_source)
    {
        source_state.warned_unavailable_source = Some(requested_source);
        let fallback_label = effective_source
            .map(|source| source.art_label())
            .unwrap_or("none");
        console_logger::one(
            LogSev::Warn,
            LogAbout::RenderWorldArt,
            &format!(
                "Requested {} for static sprites, but the required package/metadata is unavailable. Falling back to {}.",
                requested_source.art_label(),
                fallback_label,
            ),
        );
    } else if effective_source == Some(requested_source) && source_state.warned_unavailable_source.is_some() {
        // A redundant write here invalidates asynchronous visibility queries on
        // every frame even though the selected artwork has not changed.
        source_state.warned_unavailable_source = None;
    }

    if source_state.active_source == effective_source {
        return;
    }

    log_system_add_update::<super::DrawStaticSpritesPlugin>(fname!());

    source_state.active_source = effective_source;

    match effective_source {
        Some(source) if source == requested_source => {
            console_logger::one(
                LogSev::Info,
                LogAbout::RenderWorldArt,
                &format!("Switched static sprite source to {}.", source.art_label()),
            );
        }
        Some(source) => {
            console_logger::one(
                LogSev::Info,
                LogAbout::RenderWorldArt,
                &format!(
                    "Switched static sprite source to {} (requested {}).",
                    source.art_label(),
                    requested_source.art_label(),
                ),
            );
        }
        None => {
            console_logger::one(
                LogSev::Warn,
                LogAbout::RenderWorldArt,
                "No static sprite art package is available; non-dot statics will be skipped.",
            );
        }
    }
}
