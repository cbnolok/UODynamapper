//! The z-view limit ("Show Only the Player's Floor"): what is above the player is not drawn, as the client does.
//!
//! The rule is ClassicUO's `GameScene.UpdateMaxDrawZ` (`GameSceneDrawingSorting.cs`, a Classic reference), recomputed
//! when the player's cell or z changes:
//! - land on the player's cell at least `PLAYER_VIEW_HEADROOM` above the player (the player is under a mountain, in a
//!   cave) caps statics and land at the player's z + `PLAYER_VIEW_HEADROOM`;
//! - otherwise a static on the player's cell more than `PLAYER_CEILING_MIN_RISE` above the player, not foliage, not
//!   see-through, and a floor if it is a roof (a ceiling or an upper floor), caps statics at its z;
//! - a roof on the cell (x+1, y+1) more than `PLAYER_CEILING_MIN_RISE` above the player and below the cap caps statics
//!   at the lowest z of the roof it belongs to (`near_roof_z`, ClassicUO's `Map.CalculateNearZ`);
//! - a cap below the player's z + `PLAYER_VIEW_HEADROOM` is raised to it, and either ceiling also hides every roof.
//!
//! Statics and multi parts at or above `ZViewCut::max_z` are not drawn, and roofs while `ZViewCut::hide_roofs`
//! (ClassicUO's `ProcessAlpha`, which fades them out; Dynamapper cuts them at once). Land above
//! `ZViewCut::max_ground_z` is not drawn, which only the cave case sets: in the open and in buildings all land stays.
//!
//! KR-like and UOD-Painterly can follow the Kingdom Reborn client's rule instead (`PlayerFloorRule::Kr`, `compute_kr_z_view_cut`), which
//! tests the same two cells with the same threshold (UOKR.exe `0x0043c350`: a static more than
//! `PLAYER_CEILING_MIN_RISE` above the player on the player's cell with flags `0x20004` clear and Roof only with
//! Surface, or a Roof on the next cell, with no other flag test) and then, rather than a cap at the ceiling's z, hides
//! whole 20-z height layers. What KR does:
//! - every static, item and multi part is filed in a layer, clamp((z - land z + 140) / 20, 0, 15), its land z the
//!   average of its own cell's corners (`0x00458160` → `0x0043c8a0` → `0x0043c950`, `0x00587e50`, `0x0043c5b0`; the
//!   layer groups `0x0043d3a0`, `0x0043d2c0`, `0x0043d070`; multis `0x0056a6d0`); mobiles and one kind of multi
//!   sprite go to an unlayered group (`0x00c931b0`, `0x0056c3f0`) that is never cut;
//! - with a ceiling the cut is the player's own layer, counted from the player's cell, without one it is 16, none;
//!   `0x0043c7d0` culls the layer groups above the cut, every frame the cut changes;
//! - land is an unlayered group of its own (`0x00c931a0`, built by `0x004589e1`), never cut by height: it is culled
//!   whole while the player's z is below the averaged land z of the player's cell (`0x00587ad0`, under the viewer's
//!   flag +0x50, set by its constructor `0x00459360` and never cleared), which is how KR shows a cave: no land at
//!   all, the cave's statics on black;
//! - there are no roof flags in it: a roof goes only when its layer does.
//!
//! Dynamapper diverges from KR in one point: every object's layer but a roof's is counted from the averaged land z of
//! the player's cell, not of its own, so the cut is one z for the whole view, `ZViewCut::max_z`, the bottom of the
//! layer above the player's (`kr_layer_cut_z`). KR's count from each object's own cell drops whole walls where a
//! building stands on uneven land: at Britain 1409,1596 on map 1 the house's west wall stands on the river bank
//! (cells x 1407, averaged land 7, against 30 inside), so with the player in the room at z 30 (layer 7) the wall and
//! its windows, at z 30 over land 7, are in layer 8 and go, in KR too. Counting from the player's cell keeps the
//! ceiling test, the 20-z layers, their clamp, the cut at the player's own layer and the land's drop below ground;
//! only the land under an object no longer moves it across a layer.
//!
//! Roofs (tile flag Roof) keep KR's own count: under a ceiling a roof goes when its layer, counted from the averaged
//! land z of its own cell, is above the player's (`ZViewCut::roof_layer`, `kr_roof_is_hidden`), whatever `max_z`.
//! This matches the KR client on every roof tile of the seven views tallied against its screenshots on map 1 (Britain
//! 1409,1596 at z 30 and 50, Britain 1488,1686 at 20, Trinsic 1905,2810 at 20, Vesper 2970,820 at 0, Minoc 2476,404
//! and 2490,402 at 15: 3997 roof tiles), where the single cut matched 2999: it kept the roofs over lower land that KR
//! hides (Minoc's thatch over land 0, the player's cell at 15) and hid those over higher land that KR draws (Trinsic's
//! tile roofs over land 20, the player's cell at 0). A roof's
//! land is read from the map package (`PackageLand`), so every roof in the view finds it whether or not its map block
//! is loaded; the lights follow the same roofs (`light_cover::static_light_is_hidden`).
//!
//! With `world_rendering.player_floor_building_only`, a ceiling's cut, under either rule, keeps to the player's
//! building (`building_area`, `ZViewCut::area`): the footprint of the multi the player stands in, or the cells covered
//! over the player connected to the player's, each grown by a cell for the eaves and the walls above. The roofs and
//! upper floors of the buildings around stay, and so do their lights. The cut under the land, in a mountain or a
//! cave, still holds on the whole view. No client does this; it is off by default.
//!
//! In a cave, under either rule and in every style, the player's cave is drawn whole instead (`caves::PlayerCave`):
//! its statics whatever the cut, and outside it ClassicUO's cut at the player's z + `PLAYER_VIEW_HEADROOM`, land with
//! it or none (`player_cave_z_view_cut`).

use crate::settings::Settings;
use crate::world::maps::{package_chunk_cell, read_package_chunk_land_z};
use crate::world::placed::{block_objects, PlacedObjects, PlacedObjectsRes};
use crate::world::player::Player;
use crate::world::caves::{CaveSurroundings, CavesRes};
use crate::render::terrain::mesh_material::PlayerFloorRule;
use crate::render::terrain::mesh_material::LAND_NO_Z_LIMIT;
use crate::render::assets::tile_atlas::AtlasCells;
use crate::render::terrain::MAP_STORAGE_BLOCK_TILE_DIM;
use crate::render::scene::SceneStateData;
use crate::render::uniform_state::UniformState;
use crate::world::statics::{LazyStaticsStore, StaticsStoreRes};
use crate::content::{MapPlanesRes, TileMetaPackageRes};
use bevy::prelude::*;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use udd_assets::map_metadata::MapZBounds;
use udd_assets::tilemeta::TileMetaPackage;
use udd_container::UddpReader;
use uocf::classic::map::MapSizeCells;
use uocf::enhanced::tileart::TaeFlag;
use uocf::world_z::{clamp_world_z, WORLD_Z_MIN};

/// The z limit while there is no z-view limit: every static is drawn.
pub const NO_Z_VIEW_LIMIT: i32 = i32::MAX;

/// The clients' z bands: an object covers a light from the band above the light's, the bands `CLIENT_BAND_HEIGHT`
/// z high and counted from `CLIENT_BAND_BASE` below the land (Enhanced 0x00449f60, KR 0x0043c950).
pub const CLIENT_BAND_HEIGHT: i32 = 20;
/// See `CLIENT_BAND_HEIGHT`.
pub const CLIENT_BAND_BASE: i32 = 140;
/// The KR client's top height layer: it clamps the bands to its 16 layers, 0 to 15 (0x0043c5b0).
pub const KR_LIGHT_TOP_LAYER: i32 = 15;

/// The clients' z band of `z` above the land z `land_z`: `(z - land_z + CLIENT_BAND_BASE) / CLIENT_BAND_HEIGHT`,
/// truncated toward zero as the clients' integer division.
pub fn client_light_band(z: i16, land_z: i16) -> i32 {
    (i32::from(z) - i32::from(land_z) + CLIENT_BAND_BASE) / CLIENT_BAND_HEIGHT
}

/// The KR client's height layer of `z` over the land z `land_z` of its own cell: the clients' band
/// (`client_light_band`) clamped to 0 to `KR_LIGHT_TOP_LAYER` (0x0043c950 → 0x0043c5b0).
pub fn kr_light_layer(z: i16, land_z: i16) -> i32 {
    client_light_band(z, land_z).clamp(0, KR_LIGHT_TOP_LAYER)
}

/// How far above the player a ceiling must start, in z units: ClassicUO's `playerZ + 14`.
pub const PLAYER_CEILING_MIN_RISE: i32 = 14;
/// The lowest cap above the player, and how far above the player land must rise to hide the land: ClassicUO's
/// `playerZ + 16`.
pub const PLAYER_VIEW_HEADROOM: i32 = 16;
/// How far apart in z two neighbouring roof tiles may be and still count as one roof (ClassicUO's `CalculateNearZ`).
pub const NEAR_ROOF_MAX_STEP: i32 = 6;
/// How far from the player, in cells along x or y, the rule reads the map, so the roof flood stays bounded: half of
/// ClassicUO's 64 x 64 visited-cell window.
pub const Z_VIEW_REGION_RADIUS: i32 = 32;

/// Statics on the player's cell that never cap the view: foliage and the see-through (ClassicUO's `0x20004`).
pub const CEILING_SKIP_FLAGS: u64 = TaeFlag::Foliage.bits() | TaeFlag::Transparent.bits();
/// Roofs on the next cell that never cap the view: the see-through and the walkable (ClassicUO's `0x204`).
const ROOF_SKIP_FLAGS: u64 = TaeFlag::Transparent.bits() | TaeFlag::Surface.bits();
/// Statics the rule ignores, as they are never drawn.
const NEVER_DRAWN_FLAGS: u64 = TaeFlag::NoDraw.bits();
/// How far either side of the land cut the black of the player's cave's mouth turns from the inside's to the
/// outside's (land/main.wesl `CAVE_MOUTH_TUNNEL_Z_SPAN`).
const CAVE_MOUTH_TUNNEL_Z_SPAN: i32 = 12;
/// `ZViewCut::max_ground_z` when every land cell is hidden: below the lowest land z by more than the cave mouth's
/// turn (land/main.wesl `cave_mouth_tunnel_opacity`), so the mouth's land is outside the cut at any world z.
pub const ALL_LAND_HIDDEN_Z: i32 = WORLD_Z_MIN as i32 - CAVE_MOUTH_TUNNEL_Z_SPAN - 1;
/// The cells a side of the building-only cut's area (`ZViewArea`): the region read around the player.
const Z_VIEW_AREA_DIM: usize = (2 * Z_VIEW_REGION_RADIUS + 1) as usize;
const Z_VIEW_AREA_WORDS: usize = (Z_VIEW_AREA_DIM * Z_VIEW_AREA_DIM).div_ceil(u64::BITS as usize);
/// The cells the building's area reaches past the cells covered over the player, or past a multi's parts: the eaves
/// and the walls of the storey above stand on the cells around the room.
const Z_VIEW_AREA_MARGIN: i32 = 1;

/// What the z-view limit hides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ZViewCut {
    /// Statics and multi parts at or above this z are not drawn.
    pub max_z: i32,
    /// Land above this z is not drawn.
    pub max_ground_z: i32,
    /// Roofs are not drawn.
    pub hide_roofs: bool,
    /// Under KR's rule with a ceiling, the player's layer (`kr_light_layer`): a roof is hidden when its own layer,
    /// counted from the averaged land z of its own cell, is above it (`kr_roof_is_hidden`), not at `max_z`.
    pub roof_layer: Option<i32>,
    /// With the building-only cut (`world_rendering.player_floor_building_only`), the cells of the player's building
    /// (`building_area`): `max_z`, the roofs and `roof_layer` hide only on them (`cuts_cell`). `max_ground_z` holds
    /// everywhere.
    pub area: Option<ZViewArea>,
}

impl ZViewCut {
    /// Nothing is hidden.
    pub const NONE: Self =
        Self { max_z: NO_Z_VIEW_LIMIT, max_ground_z: NO_Z_VIEW_LIMIT, hide_roofs: false, roof_layer: None, area: None };

    /// Whether the ceiling's part of the cut (`max_z`, the roofs, `roof_layer`) holds on the cell (`x`, `y`): on every
    /// cell but those outside the building-only cut's `area`.
    pub fn cuts_cell(&self, x: i32, y: i32) -> bool {
        self.area.as_ref().is_none_or(|area| area.contains(x, y))
    }

    /// `max_z` on the cell (`x`, `y`) (`cuts_cell`).
    pub fn max_z_at(&self, x: i32, y: i32) -> i32 {
        if self.cuts_cell(x, y) { self.max_z } else { NO_Z_VIEW_LIMIT }
    }

    /// `roof_layer` on the cell (`x`, `y`) (`cuts_cell`).
    pub fn roof_layer_at(&self, x: i32, y: i32) -> Option<i32> {
        self.roof_layer.filter(|_| self.cuts_cell(x, y))
    }

    /// Whether a static or multi part with tile flags `flags` at `z` is hidden, its cell's land not known: a roof
    /// under `roof_layer` goes at `max_z` like the rest.
    pub fn hides_static(&self, flags: u64, z: i16) -> bool {
        i32::from(z) >= self.max_z || (self.hide_roofs && flags & TaeFlag::Roof.bits() != 0)
    }

    /// Whether a static or multi part with tile flags `flags` at `z` is hidden, `own_land_z` giving the averaged land
    /// z of its cell (`average_land_z`), which only a roof under `roof_layer` reads: it goes when its layer is above
    /// the player's (`kr_roof_is_hidden`); while its land is not known, as `hides_static`.
    pub fn hides_static_over_land(&self, flags: u64, z: i16, own_land_z: impl FnOnce() -> Option<i32>) -> bool {
        if let Some(player_layer) = self.roof_layer.filter(|_| flags & TaeFlag::Roof.bits() != 0) {
            if let Some(land_z) = own_land_z() {
                return kr_roof_is_hidden(z, land_z, player_layer);
            }
        }
        self.hides_static(flags, z)
    }

    /// `max_ground_z` for the land shader (`SceneUniform::land_max_z`).
    pub fn land_max_z(&self) -> f32 {
        if self.max_ground_z == NO_Z_VIEW_LIMIT { LAND_NO_Z_LIMIT } else { self.max_ground_z as f32 }
    }
}

impl Default for ZViewCut {
    fn default() -> Self {
        Self::NONE
    }
}

/// The cells of the building the player is in, around the player's (`building_area`), which the building-only cut hides
/// above the player on (`ZViewCut::area`): at most `Z_VIEW_REGION_RADIUS` from the player's cell either way.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ZViewArea {
    center: (i32, i32),
    cells: [u64; Z_VIEW_AREA_WORDS],
}

impl ZViewArea {
    fn new(center: (i32, i32)) -> Self {
        Self { center, cells: [0; Z_VIEW_AREA_WORDS] }
    }

    fn index(&self, x: i32, y: i32) -> Option<usize> {
        let dim = Z_VIEW_AREA_DIM as i32;
        let (column, row) = (x - self.center.0 + Z_VIEW_REGION_RADIUS, y - self.center.1 + Z_VIEW_REGION_RADIUS);
        ((0..dim).contains(&column) && (0..dim).contains(&row)).then(|| (row * dim + column) as usize)
    }

    fn bit(index: usize) -> (usize, u64) {
        (index / u64::BITS as usize, 1 << (index % u64::BITS as usize))
    }

    /// Adds the cell (`x`, `y`), if within reach; returns whether it is new.
    fn insert(&mut self, x: i32, y: i32) -> bool {
        let Some((word, bit)) = self.index(x, y).map(Self::bit) else {
            return false;
        };
        let new = self.cells[word] & bit == 0;
        self.cells[word] |= bit;
        new
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        self.index(x, y).map(Self::bit).is_some_and(|(word, bit)| self.cells[word] & bit != 0)
    }

    /// The cells in it.
    pub fn len(&self) -> u32 {
        self.cells.iter().map(|word| word.count_ones()).sum()
    }

    /// It with every cell within `margin` of one of its cells.
    fn grown(&self, margin: i32) -> Self {
        let mut grown = *self;
        let dim = Z_VIEW_AREA_DIM as i32;
        for index in (0..Z_VIEW_AREA_DIM * Z_VIEW_AREA_DIM).filter(|&index| {
            let (word, bit) = Self::bit(index);
            self.cells[word] & bit != 0
        }) {
            let x = self.center.0 - Z_VIEW_REGION_RADIUS + index as i32 % dim;
            let y = self.center.1 - Z_VIEW_REGION_RADIUS + index as i32 / dim;
            for dy in -margin..=margin {
                for dx in -margin..=margin {
                    grown.insert(x + dx, y + dy);
                }
            }
        }
        grown
    }
}

impl std::fmt::Debug for ZViewArea {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ZViewArea").field("center", &self.center).field("cells", &self.len()).finish()
    }
}

/// The statics and multi parts the rule reads, as (tile flags, z), per cell.
pub trait ZViewCells {
    fn objects(&self, x: i32, y: i32) -> &[(u64, i16)];

    /// The cells of the multis among them, each the bounds of its parts.
    fn multi_footprints(&self) -> &[IRect] {
        &[]
    }
}

/// The building-only cut's cells for the player on (`x`, `y`) at `z` (`ZViewCut::area`): the footprint of the smallest
/// multi the player's cell is in, or else the cells covered above the player, by a static more than
/// `PLAYER_CEILING_MIN_RISE` above the player neither foliage nor see-through, connected over the four neighbours to
/// the player's cell or to the cell south-east, the two cells the ceiling is found on; either grown by
/// `Z_VIEW_AREA_MARGIN`, and within `Z_VIEW_REGION_RADIUS` of the player's cell.
pub fn building_area(x: i32, y: i32, z: i32, cells: &impl ZViewCells) -> ZViewArea {
    let mut area = ZViewArea::new((x, y));
    let player = IVec2::new(x, y);
    let multi = cells.multi_footprints().iter().filter(|footprint| footprint.contains(player))
        .min_by_key(|footprint| (footprint.size() + IVec2::ONE).element_product());
    if let Some(footprint) = multi {
        for cell_y in footprint.min.y..=footprint.max.y {
            for cell_x in footprint.min.x..=footprint.max.x {
                area.insert(cell_x, cell_y);
            }
        }
        return area.grown(Z_VIEW_AREA_MARGIN);
    }
    let ceiling_min = z + PLAYER_CEILING_MIN_RISE;
    let covered = |cell_x, cell_y| {
        cells.objects(cell_x, cell_y).iter()
            .any(|&(flags, object_z)| i32::from(object_z) > ceiling_min && flags & CEILING_SKIP_FLAGS == 0)
    };
    let mut stack = vec![(x, y), (x + 1, y + 1)];
    while let Some((cell_x, cell_y)) = stack.pop() {
        if area.contains(cell_x, cell_y) || !covered(cell_x, cell_y) || !area.insert(cell_x, cell_y) {
            continue;
        }
        stack.extend([(cell_x + 1, cell_y), (cell_x - 1, cell_y), (cell_x, cell_y + 1), (cell_x, cell_y - 1)]);
    }
    area.grown(Z_VIEW_AREA_MARGIN)
}

/// The floor or roof over a body (ClassicUO's ceiling, `ceiling_over`): the static that caps the view there and the
/// cap's z.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ceiling {
    /// The cap: the floor's z, or the lowest z of the roof (`near_roof_z`), not raised to the headroom.
    pub z: i32,
    /// The static found, on the body's cell or a roof on the cell (x+1, y+1): its cell, tile flags and z.
    pub x: i32,
    pub y: i32,
    pub flags: u64,
    pub object_z: i16,
}

impl Ceiling {
    /// Whether `cut` hides the static that found the ceiling, `own_land_z` the averaged land z of its cell, which only
    /// a roof under KR's cut reads (`ZViewCut::hides_static_over_land`).
    pub fn hidden_by(&self, cut: &ZViewCut, own_land_z: Option<i32>) -> bool {
        cut.cuts_cell(self.x, self.y) && cut.hides_static_over_land(self.flags, self.object_z, || own_land_z)
    }
}

/// The ceiling over a body on (`x`, `y`) at `z` below `below_z` (ClassicUO's `GameScene.UpdateMaxDrawZ`): with
/// `own_cell`, the lowest static on the body's cell more than `PLAYER_CEILING_MIN_RISE` above it, neither foliage nor
/// see-through, and a floor if it is a roof; then a lower roof on the cell (x+1, y+1) more than that above the body,
/// neither see-through nor walkable, which caps at the lowest z of its roof (`near_roof_z`).
pub fn ceiling_over(x: i32, y: i32, z: i32, cells: &impl ZViewCells, own_cell: bool, below_z: i32) -> Option<Ceiling> {
    let ceiling_min = z + PLAYER_CEILING_MIN_RISE;
    let mut max_z = below_z;
    let mut ceiling = None;
    if own_cell {
        for &(flags, object_z) in cells.objects(x, y) {
            let cap_z = i32::from(object_z);
            let is_roof = flags & TaeFlag::Roof.bits() != 0;
            let is_surface = flags & TaeFlag::Surface.bits() != 0;
            if cap_z > ceiling_min && max_z > cap_z && flags & CEILING_SKIP_FLAGS == 0 && (!is_roof || is_surface) {
                max_z = cap_z;
                ceiling = Some(Ceiling { z: cap_z, x, y, flags, object_z });
            }
        }
    }
    let (next_x, next_y) = (x + 1, y + 1);
    for &(flags, object_z) in cells.objects(next_x, next_y) {
        let roof_z = i32::from(object_z);
        if roof_z > ceiling_min
            && max_z > roof_z
            && flags & ROOF_SKIP_FLAGS == 0
            && flags & TaeFlag::Roof.bits() != 0
        {
            max_z = roof_z;
            let cap_z = near_roof_z(cells, roof_z, next_x, next_y, roof_z, (x, y));
            ceiling = Some(Ceiling { z: cap_z, x: next_x, y: next_y, flags, object_z });
        }
    }
    ceiling
}

/// The cut for a player on (`x`, `y`) at `z`, over land `player_land_z` (the cell's average z where it is stretched;
/// `None` while unknown, which never caps).
pub fn compute_z_view_cut(x: i32, y: i32, z: i32, player_land_z: Option<i32>, cells: &impl ZViewCells) -> ZViewCut {
    let headroom = z + PLAYER_VIEW_HEADROOM;
    // Under the land the land caps, and only a roof on the next cell is still looked for (it hides the roofs).
    let under_land = player_land_z.is_some_and(|land_z| land_z >= headroom);
    let land_cap = if under_land { headroom } else { NO_Z_VIEW_LIMIT };
    let ceiling = ceiling_over(x, y, z, cells, !under_land, land_cap);
    ZViewCut {
        max_z: ceiling.map_or(land_cap, |ceiling| ceiling.z).max(headroom),
        max_ground_z: land_cap,
        hide_roofs: ceiling.is_some(),
        roof_layer: None,
        area: None,
    }
}

/// The KR client's cut for a player on (`x`, `y`) at `z`, over the averaged land z `player_land_z` of the cell (`None`
/// while unknown: then nothing hides the land and the player's own z stands in for it to count the layers). A static
/// more than `PLAYER_CEILING_MIN_RISE` above the player on the player's cell, neither foliage nor see-through and a
/// floor if it is a roof, or a roof on the cell (x+1, y+1), hides the layers above the player's (UOKR.exe
/// `0x0043c350`), every object's counted from the player's cell (`kr_layer_cut_z`) but a roof's, from its own
/// (`ZViewCut::roof_layer`); the land goes whole while the player is below it (`0x00587ad0`).
pub fn compute_kr_z_view_cut(x: i32, y: i32, z: i32, player_land_z: Option<i32>, cells: &impl ZViewCells) -> ZViewCut {
    let ceiling_min = z + PLAYER_CEILING_MIN_RISE;
    let under_ceiling = cells.objects(x, y).iter().any(|&(flags, object_z)| {
        let is_roof = flags & TaeFlag::Roof.bits() != 0;
        let is_surface = flags & TaeFlag::Surface.bits() != 0;
        i32::from(object_z) > ceiling_min && flags & CEILING_SKIP_FLAGS == 0 && (!is_roof || is_surface)
    }) || cells
        .objects(x + 1, y + 1)
        .iter()
        .any(|&(flags, object_z)| i32::from(object_z) > ceiling_min && flags & TaeFlag::Roof.bits() != 0);
    let below_land = player_land_z.is_some_and(|land_z| z < land_z);
    let land_z = player_land_z.unwrap_or(z);
    let max_z = if under_ceiling { kr_layer_cut_z(z, land_z) } else { NO_Z_VIEW_LIMIT };
    ZViewCut {
        max_z,
        max_ground_z: if below_land { ALL_LAND_HIDDEN_Z } else { NO_Z_VIEW_LIMIT },
        hide_roofs: false,
        roof_layer: (max_z != NO_Z_VIEW_LIMIT).then(|| kr_light_layer(clamp_world_z(z), clamp_world_z(land_z))),
        area: None,
    }
}

/// Whether KR's cut hides a roof at `z` over the averaged land z `own_land_z` of its own cell, the player in the
/// layer `player_layer`: its layer (`kr_light_layer`) is above the player's, as the KR client counts every object.
pub fn kr_roof_is_hidden(z: i16, own_land_z: i32, player_layer: i32) -> bool {
    kr_light_layer(z, clamp_world_z(own_land_z)) > player_layer
}

/// The cut with the player in a cave (`caves::PlayerCave`) at `z`, under either rule: the cave's own statics are
/// drawn whatever it says, and what is outside the cave is under ClassicUO's cap at the player's z +
/// `PLAYER_VIEW_HEADROOM`, the land with it while it shows (`CaveSurroundings::Dimmed`), and none of the land
/// otherwise.
pub fn player_cave_z_view_cut(z: i32, surroundings: CaveSurroundings) -> ZViewCut {
    let headroom = z + PLAYER_VIEW_HEADROOM;
    let max_ground_z = match surroundings {
        CaveSurroundings::Dimmed => headroom,
        CaveSurroundings::Black => ALL_LAND_HIDDEN_Z,
    };
    ZViewCut { max_z: headroom, max_ground_z, hide_roofs: false, roof_layer: None, area: None }
}

/// The z from which KR's cut hides the view for a player at `z` over the averaged land z `land_z`: the bottom of the
/// layer above the player's (`kr_light_layer`: `(z - land_z + CLIENT_BAND_BASE) / CLIENT_BAND_HEIGHT`, clamped to 0 to
/// `KR_LIGHT_TOP_LAYER`), every object's layer counted from the same land z; none while the player is in the top layer.
pub fn kr_layer_cut_z(z: i32, land_z: i32) -> i32 {
    let player_layer = kr_light_layer(clamp_world_z(z), clamp_world_z(land_z));
    if player_layer >= KR_LIGHT_TOP_LAYER {
        NO_Z_VIEW_LIMIT
    } else {
        land_z + CLIENT_BAND_HEIGHT * (player_layer + 1) - CLIENT_BAND_BASE
    }
}

/// The lowest z of the roof through (`x`, `y`): from a roof tile at `z`, every roof tile reachable over the four
/// neighbours with each step at most `NEAR_ROOF_MAX_STEP` in z, never farther than `Z_VIEW_REGION_RADIUS` from
/// `center`; `default_z` when it is lower. ClassicUO's `Map.CalculateNearZ`, which takes the first roof of a cell in
/// draw order, the lowest.
pub fn near_roof_z(cells: &impl ZViewCells, default_z: i32, x: i32, y: i32, z: i32, center: (i32, i32)) -> i32 {
    let mut lowest = default_z;
    let mut visited = HashSet::new();
    let mut stack = vec![(x, y, z)];
    while let Some((cell_x, cell_y, reference_z)) = stack.pop() {
        if (cell_x - center.0).abs() > Z_VIEW_REGION_RADIUS
            || (cell_y - center.1).abs() > Z_VIEW_REGION_RADIUS
            || !visited.insert((cell_x, cell_y))
        {
            continue;
        }
        let roof_z = cells
            .objects(cell_x, cell_y)
            .iter()
            .filter(|(flags, roof_z)| {
                flags & TaeFlag::Roof.bits() != 0 && (reference_z - i32::from(*roof_z)).abs() <= NEAR_ROOF_MAX_STEP
            })
            .map(|(_, roof_z)| i32::from(*roof_z))
            .min();
        let Some(roof_z) = roof_z else {
            continue;
        };
        lowest = lowest.min(roof_z);
        // Pushed in reverse, so they are visited in ClassicUO's order: west, east, north, south.
        stack.extend([(cell_x, cell_y + 1, roof_z), (cell_x, cell_y - 1, roof_z), (cell_x + 1, cell_y, roof_z), (cell_x - 1, cell_y, roof_z)]);
    }
    lowest
}

/// The statics and placed tiles, multis' parts among them, within `Z_VIEW_REGION_RADIUS` of a cell, read from the map
/// data and the placed store.
#[derive(Default)]
pub struct ZViewRegion {
    cells: HashMap<(i32, i32), Vec<(u64, i16)>>,
    multi_footprints: Vec<IRect>,
}

impl ZViewCells for ZViewRegion {
    fn objects(&self, x: i32, y: i32) -> &[(u64, i16)] {
        self.cells.get(&(x, y)).map_or(&[], Vec::as_slice)
    }

    fn multi_footprints(&self) -> &[IRect] {
        &self.multi_footprints
    }
}

impl ZViewRegion {
    /// Reads the region within `radius` cells of (`center_x`, `center_y`) on the map `map_id` (`Z_VIEW_REGION_RADIUS`
    /// for the player's rule): every static and placed tile on it, each as itself whatever its graphic (map statics
    /// are never multis), the hidden parts of multis only with `show_hidden_multi_parts` (`visit_region_statics`), and
    /// the footprints of the multis with parts shown on it (`region_multi_footprints`).
    #[allow(clippy::too_many_arguments)]
    pub fn read(
        statics_store: &mut LazyStaticsStore,
        tilemeta: &TileMetaPackage,
        placed: &PlacedObjects,
        show_hidden_multi_parts: bool,
        map_id: u32,
        center: (i32, i32),
        radius: i32,
    ) -> Self {
        let mut region = Self::default();
        visit_region_statics(statics_store, placed, show_hidden_multi_parts, map_id, center, radius,
            |x, y, graphic, z| region.push(tilemeta, x, y, graphic, z));
        region.multi_footprints = region_multi_footprints(placed, show_hidden_multi_parts, map_id, center, radius);
        region
    }

    fn push(&mut self, tilemeta: &TileMetaPackage, x: i32, y: i32, graphic: u16, z: i16) {
        let flags = tilemeta.item_tile(u32::from(graphic)).map_or(0, |meta| meta.flags);
        if flags & NEVER_DRAWN_FLAGS == 0 {
            self.cells.entry((x, y)).or_default().push((flags, z));
        }
    }
}

/// Visits every static and placed tile of the map `map_id` within `radius` cells of (`center_x`, `center_y`) in the
/// order each block draws them (`block_objects`), the hidden parts of multis only with `show_hidden_multi_parts`:
/// `visit` takes each one's cell, graphic and z. Its cells are `region_cells`, which the placed tiles' change checks
/// read (`PlacedObjects::changed_after`).
pub fn visit_region_statics(
    statics_store: &mut LazyStaticsStore,
    placed: &PlacedObjects,
    show_hidden_multi_parts: bool,
    map_id: u32,
    (center_x, center_y): (i32, i32),
    radius: i32,
    mut visit: impl FnMut(i32, i32, u16, i16),
) {
    let in_region = |x: i32, y: i32| {
        (x - center_x).abs() <= radius && (y - center_y).abs() <= radius
    };
    let block_dim = MAP_STORAGE_BLOCK_TILE_DIM as i32;
    let block_range = |center: i32| {
        ((center - radius).max(0) / block_dim)..=((center + radius).max(0) / block_dim)
    };
    for block_y in block_range(center_y) {
        for block_x in block_range(center_x) {
            let block = (block_x as u32, block_y as u32);
            for object in block_objects(statics_store, placed, map_id, block, show_hidden_multi_parts) {
                let (x, y) = (object.x as i32, object.y as i32);
                if in_region(x, y) {
                    visit(x, y, object.graphic, object.z);
                }
            }
        }
    }
}

/// The footprints of the placed multis of the map `map_id` with a part shown within `radius` cells of `center`
/// (`PlacedObjects::multi_footprint`), once each, by their ids: a change of any of them changes the placed tiles of
/// those cells, `region_cells`, which the readers' change checks read.
fn region_multi_footprints(placed: &PlacedObjects, show_hidden_parts: bool, map_id: u32, center: (i32, i32),
    radius: i32) -> Vec<IRect> {
    let mut multis = placed.tiles_in(map_id, region_cells(center, radius)).into_iter()
        .filter(|tile| tile.part.is_some() && tile.shown(show_hidden_parts)).map(|tile| tile.owner)
        .collect::<Vec<_>>();
    multis.sort_unstable();
    multis.dedup();
    multis.into_iter().filter_map(|id| placed.multi_footprint(id, show_hidden_parts)).collect()
}

/// The cells within `radius` of (`center_x`, `center_y`) that `visit_region_statics` reads, for its readers' change
/// checks (`PlacedObjects::changed_after`).
pub fn region_cells((center_x, center_y): (i32, i32), radius: i32) -> AtlasCells {
    let corner = |x: i32, y: i32| UVec2::new(x.max(0) as u32, y.max(0) as u32);
    AtlasCells::new(corner(center_x - radius, center_y - radius), corner(center_x + radius, center_y + radius))
}

/// The z-view limit in effect: `ZViewCut::NONE` while the setting is off.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ZViewLimit(pub ZViewCut);

/// What the limit was last computed from.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ZViewInputs {
    rule: PlayerFloorRule,
    map_id: u32,
    x: u16,
    y: u16,
    z: i16,
    show_hidden_multi_parts: bool,
    building_only: bool,
    /// The surroundings of the player's cave, with the player in one: its cut (`player_cave_z_view_cut`).
    player_cave: Option<CaveSurroundings>,
    /// What the map's statics store gives (`LazyStaticsStore::statics_revision`): its item routes and shown statics.
    statics_revision: u64,
}

/// ClassicUO's `Land.AverageZ` from the cell's corners (`top` its own z, then east, south-east and south).
pub fn average_land_z(top: i32, right: i32, bottom: i32, left: i32) -> i32 {
    if (top - bottom).abs() <= (left - right).abs() { (top + bottom) >> 1 } else { (left + right) >> 1 }
}

/// The fewest package chunks a `PackageLand` kept across frames needs (`PackageLand::begin_frame`), whatever its view
/// and readers: the player's surroundings, out past a server's update range, and the trail of a walk.
pub const PACKAGE_LAND_MIN_CHUNKS: usize = 64;
/// The package chunks one reader of a `PackageLand` reads at most: a mobile's ground (ground.rs
/// `MobileGroundWindow`, at most a chunk's `PACKAGE_CHUNK_CELL_DIM` cells along a side) and the far corners of its
/// cells, or a roof's cell and its corners, lie within a square a cell larger than a chunk at most, on at most 2 x 2
/// chunks.
pub const PACKAGE_LAND_CHUNKS_PER_READER: usize = 4;
/// How many times the chunks it needs a `PackageLand` keeps after dropping the least recently read.
pub const PACKAGE_LAND_KEPT_PER_NEEDED: usize = 2;
/// How many times the chunks it needs a `PackageLand` holds before it drops any: past it the least recently read go,
/// down to `PACKAGE_LAND_KEPT_PER_NEEDED` times, so a view on the edge of a budget does not drop and read them again.
pub const PACKAGE_LAND_HELD_PER_NEEDED: usize = 3;

/// The package chunks a `PackageLand` needs for `readers` readers on a view whose land covers `view_chunks` package
/// chunks: its readers' (`PACKAGE_LAND_CHUNKS_PER_READER`), no more than the view holds, never fewer than
/// `PACKAGE_LAND_MIN_CHUNKS`.
fn needed_package_chunks(view_chunks: usize, readers: usize) -> usize {
    view_chunks.min(readers.saturating_mul(PACKAGE_LAND_CHUNKS_PER_READER)).max(PACKAGE_LAND_MIN_CHUNKS)
}

/// Values read per package chunk, each stamped with its last read: past the budget of the frame (`begin_frame`) the
/// least recently read are dropped, never one read since the frame began, and read again when asked for. Without a
/// frame begun every value is kept.
#[derive(Default)]
struct ChunkLru<V> {
    /// The values by package chunk, with their stamps.
    entries: HashMap<u32, (V, u64)>,
    /// The reads so far: a value's stamp is their count at its last read.
    clock: u64,
    /// The clock when the frame began: a value stamped after it was read in this frame.
    frame_start: u64,
    /// The values kept after dropping and the most held before it, while a frame has begun.
    budget: Option<(usize, usize)>,
    /// Whether the values read in this frame alone are more than held: nothing is left to drop until the next frame.
    full_of_frame: bool,
}

impl<V> ChunkLru<V> {
    /// Begins a frame needing `needed` chunks (`needed_package_chunks`).
    fn begin_frame(&mut self, needed: usize) {
        self.frame_start = self.clock;
        self.full_of_frame = false;
        self.budget = Some((needed * PACKAGE_LAND_KEPT_PER_NEEDED, needed * PACKAGE_LAND_HELD_PER_NEEDED));
        self.drop_least_recent();
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.full_of_frame = false;
    }

    /// The value of the chunk `key`, read by `read` unless it is held.
    fn get_or_read(&mut self, key: u32, read: impl FnOnce() -> V) -> &V {
        self.clock += 1;
        let stamp = self.clock;
        let read_now = match self.entries.entry(key) {
            std::collections::hash_map::Entry::Occupied(mut entry) => {
                entry.get_mut().1 = stamp;
                false
            }
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert((read(), stamp));
                true
            }
        };
        if read_now {
            self.drop_least_recent();
        }
        &self.entries[&key].0
    }

    /// Past the values held, drops the least recently read down to those kept, none read in this frame.
    fn drop_least_recent(&mut self) {
        let Some((kept, held)) = self.budget else { return };
        if self.full_of_frame || self.entries.len() <= held {
            return;
        }
        let frame_start = self.frame_start;
        let mut unread: Vec<(u64, u32)> = self.entries.iter().filter(|(_, entry)| entry.1 <= frame_start)
            .map(|(&key, entry)| (entry.1, key)).collect();
        let dropped = (self.entries.len() - kept).min(unread.len());
        if dropped < unread.len() {
            unread.select_nth_unstable(dropped);
        }
        for (_, key) in &unread[..dropped] {
            self.entries.remove(key);
        }
        self.full_of_frame = self.entries.len() > held;
    }
}

/// The averaged land z of the cells of a map (`average_land_z`), read from its map package, which holds every cell:
/// a roof anywhere in the view finds its own land whether or not its map block is loaded. The chunks read are kept;
/// a reader kept across frames begins each (`begin_frame`) and keeps those its view and readers need.
#[derive(Default)]
pub struct PackageLand {
    /// The map read, its package and its size in cells.
    map: Option<(u32, Arc<UddpReader>, MapSizeCells)>,
    /// The land z of the package chunks read, `None` for one the package could not give.
    chunks: ChunkLru<Option<Vec<i16>>>,
}

impl PackageLand {
    /// Begins a frame of a reader kept across frames, for `readers` readers on a view whose land covers `view_chunks`
    /// package chunks (`VisibleLandChunkTargets::package_chunks`): of the chunks past a multiple of those it needs
    /// (`needed_package_chunks`, `PACKAGE_LAND_HELD_PER_NEEDED`), the least recently read are dropped, none read in
    /// this frame.
    pub fn begin_frame(&mut self, view_chunks: usize, readers: usize) {
        self.chunks.begin_frame(needed_package_chunks(view_chunks, readers));
    }

    /// Reads the map `map_id`, opened now: a reader without `map_planes`, off the main thread, passes `None` to the
    /// other calls.
    pub fn opened(map_planes: Option<&MapPlanesRes>, map_id: u32) -> Self {
        let mut land = Self::default();
        land.open(map_planes, map_id);
        land
    }

    /// The averaged land z of the cell (`x`, `y`) of the map `map_id`; `None` on the map's last row or column, or
    /// while the map is not open.
    pub fn averaged_land_z(&mut self, map_planes: Option<&MapPlanesRes>, map_id: u32, x: i32, y: i32) -> Option<i32> {
        self.open(map_planes, map_id)?;
        Some(average_land_z(
            self.raw_land_z(x, y)?,
            self.raw_land_z(x + 1, y)?,
            self.raw_land_z(x + 1, y + 1)?,
            self.raw_land_z(x, y + 1)?,
        ))
    }

    /// The top of the land of the cell (`x`, `y`) of the map `map_id`: the highest corner of the quad the renderer
    /// draws there, the cell's own z and its east, south-east and south neighbours'; `None` on the map's last row or
    /// column, or while the map is not open.
    pub fn highest_land_z(&mut self, map_planes: Option<&MapPlanesRes>, map_id: u32, x: i32, y: i32) -> Option<i32> {
        self.open(map_planes, map_id)?;
        Some(self.raw_land_z(x, y)?
            .max(self.raw_land_z(x + 1, y)?)
            .max(self.raw_land_z(x + 1, y + 1)?)
            .max(self.raw_land_z(x, y + 1)?))
    }

    /// The land z of the cell (`x`, `y`) of the map `map_id`, its own corner's, not averaged; `None` off the map, or
    /// while the map is not open.
    pub fn land_z(&mut self, map_planes: Option<&MapPlanesRes>, map_id: u32, x: i32, y: i32) -> Option<i32> {
        self.open(map_planes, map_id)?;
        self.raw_land_z(x, y)
    }

    /// Reads the map `map_id` from now on, unless it is the one read.
    fn open(&mut self, map_planes: Option<&MapPlanesRes>, map_id: u32) -> Option<()> {
        if !matches!(self.map, Some((read_map, ..)) if read_map == map_id) {
            let plane = map_planes?.0.get(usize::try_from(map_id).ok()?)?.as_ref()?;
            self.map = Some((map_id, plane.package(), plane.size_cells()));
            self.chunks.clear();
        }
        Some(())
    }

    fn raw_land_z(&mut self, x: i32, y: i32) -> Option<i32> {
        let (_, package, size) = self.map.as_ref()?;
        let (chunk, cell) = package_chunk_cell(size.width, size.height, x, y)?;
        let land_z = self.chunks.get_or_read(chunk, || read_package_chunk_land_z(package, chunk).ok());
        Some(i32::from(*land_z.as_ref()?.get(cell)?))
    }
}

/// Recomputes `ZViewLimit` when the player's cell, z or map, the setting, or the style's rule
/// (`UniformState::effective_player_floor_rule`) changes, or the placed items of the region it reads
/// (`Z_VIEW_REGION_RADIUS`). The land ClassicUO tests on the player's cell, the average of the two diagonals' ends that
/// differ least (`Land.AverageZ`), is read from the map package, so the cut does not depend on which map blocks are
/// loaded, or were evicted while the player stood still.
pub fn sys_update_z_view_limit(
    settings: Res<Settings>,
    uniforms: Option<Res<UniformState>>,
    scene_state: Res<SceneStateData>,
    player_q: Query<&Player>,
    statics_res: Res<StaticsStoreRes>,
    tilemeta_res: Option<Res<TileMetaPackageRes>>,
    placed: Res<PlacedObjectsRes>,
    map_planes: Option<Res<MapPlanesRes>>,
    caves: Res<CavesRes>,
    mut limit: ResMut<ZViewLimit>,
    (mut last_inputs, mut last_placed_revision): (Local<Option<ZViewInputs>>, Local<u64>),
) {
    let player_pos = player_q.iter().find_map(|player| player.current_pos);
    let (Some(pos), Some(tilemeta), true) =
        (player_pos, tilemeta_res, settings.world_rendering.show_only_player_floor)
    else {
        *last_inputs = None;
        limit.set_if_neq(ZViewLimit(ZViewCut::NONE));
        return;
    };
    let map_id = scene_state.map_id;
    let (x, y, z) = (i32::from(pos.x), i32::from(pos.y), i32::from(pos.z));
    let rule = uniforms.map_or(PlayerFloorRule::ClassicUo, |uniforms| uniforms.effective_player_floor_rule());
    let inputs = ZViewInputs {
        rule,
        map_id,
        x: pos.x,
        y: pos.y,
        z: pos.z,
        show_hidden_multi_parts: settings.world_rendering.show_hidden_multi_parts,
        building_only: settings.world_rendering.player_floor_building_only,
        player_cave: caves.player().map(|cave| cave.surroundings()),
        statics_revision: statics_res.statics_revision(map_id),
    };
    let placed = &placed.0;
    // The revisions of one map's log alone compare: a change of map changes the inputs.
    let read_cells = region_cells((x, y), Z_VIEW_REGION_RADIUS);
    let placed_changed = placed.changed_after(map_id, *last_placed_revision, read_cells);
    *last_placed_revision = placed.revision();
    if *last_inputs == Some(inputs) && !placed_changed {
        return;
    }
    let band = crate::world::maps::map_z_band(map_planes.as_deref(), map_id);
    if let Some(cave) = caves.player() {
        *last_inputs = Some(inputs);
        limit.set_if_neq(ZViewLimit(without_idle_land_cut(player_cave_z_view_cut(z, cave.surroundings()), band)));
        return;
    }
    // At most the four package chunks of the cell's corners, read once per change of the inputs: after their gate.
    let land_z = PackageLand::default().averaged_land_z(map_planes.as_deref(), map_id, x, y);
    // On a map without a statics package the land alone cuts, not the last map's statics.
    let region = statics_res.0.get(map_id as usize).and_then(|store| store.as_ref()).map_or_else(ZViewRegion::default,
        |statics_store| ZViewRegion::read(
            &mut statics_store.lock(),
            tilemeta.for_world_analyses(),
            placed,
            inputs.show_hidden_multi_parts,
            map_id,
            (x, y),
            Z_VIEW_REGION_RADIUS,
        ));
    *last_inputs = Some(inputs);
    let mut cut = match rule {
        PlayerFloorRule::ClassicUo => compute_z_view_cut(x, y, z, land_z, &region),
        PlayerFloorRule::Kr => compute_kr_z_view_cut(x, y, z, land_z, &region),
    };
    // Only a ceiling's cut keeps to the building: under the land (`max_ground_z`) it is the mountain's, everywhere.
    if inputs.building_only && (cut.hide_roofs || cut.roof_layer.is_some()) {
        cut.area = Some(building_area(x, y, z, &region));
    }
    limit.set_if_neq(ZViewLimit(without_idle_land_cut(cut, band)));
}

/// `cut` without its land cut (`max_ground_z`) where that is above the map's z band `band` (`MapPlane::z_band`): no
/// land is over it. The land shader then knows a cut from none by the world's z alone (land/main.wesl
/// `CAVE_MOUTH_UNCUT_Z`), on a map within the client files' z as before the 10-bit z.
fn without_idle_land_cut(mut cut: ZViewCut, band: MapZBounds) -> ZViewCut {
    if cut.max_ground_z > i32::from(band.max) {
        cut.max_ground_z = NO_Z_VIEW_LIMIT;
    }
    cut
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_client_bands_count_twenty_z_above_the_land() {
        assert_eq!(client_light_band(0, 0), 7);
        assert_eq!(client_light_band(19, 0), 7);
        assert_eq!(client_light_band(20, 0), 8);
        assert_eq!(client_light_band(30, -15), 9);
        // Truncated toward zero, as the clients' integer division, far below the land.
        assert_eq!(client_light_band(-128, 40), -1);
    }

    #[test]
    fn the_kr_layers_are_the_bands_clamped_to_sixteen() {
        assert_eq!(kr_light_layer(0, 0), 7);
        assert_eq!(kr_light_layer(20, 0), 8);
        // Far below the land the layer stays 0, far above it stops at the top layer.
        assert_eq!(kr_light_layer(-128, 40), 0);
        assert_eq!(kr_light_layer(-128, 0), 0);
        assert_eq!(kr_light_layer(100, -100), KR_LIGHT_TOP_LAYER);
        assert_eq!(kr_light_layer(127, -128), KR_LIGHT_TOP_LAYER);
    }

    /// A region's placed items are visited after their block's statics, those in the region alone; its cells
    /// (`region_cells`) stop at the map's top and left edges.
    #[test]
    fn a_regions_placed_items_are_visited_after_their_blocks_statics() {
        use crate::world::placed::tests::{item, store_of_map};
        const MAP_CELLS: u32 = 32;
        const BLOCK: u16 = MAP_STORAGE_BLOCK_TILE_DIM as u16;
        // The test statics: the item 0 at z 0 on the first cell of each block (`store_of_chunks`).
        let mut statics = crate::world::statics::tests::store_of_chunks(1);
        let mut placed = store_of_map(MAP_CELLS, 2);
        placed.place(item(0, BLOCK + 1, BLOCK, 5, 1)).unwrap();
        placed.place(item(0, BLOCK + 3, BLOCK, 5, 1)).unwrap();
        let center = (i32::from(BLOCK), i32::from(BLOCK));
        let mut visited = Vec::new();
        visit_region_statics(&mut statics, &placed, false, 0, center, 1,
            |x, y, graphic, z| visited.push((x, y, graphic, z)));
        assert_eq!(visited, [(8, 8, 0, 0), (9, 8, 1, 5)]);
        assert_eq!(region_cells(center, 1), AtlasCells::new(UVec2::new(7, 7), UVec2::new(9, 9)));
        assert_eq!(region_cells((1, 2), 3), AtlasCells::new(UVec2::ZERO, UVec2::new(4, 5)));
    }

    /// A roof placed over the player's cell south-east caps the view as a map static's does, and its removal takes the
    /// cut back: the store tells the region's reader (`changed_after` over `region_cells`), and the region read again
    /// holds what the store holds.
    #[test]
    fn a_placed_roof_over_the_player_cuts_the_view_until_it_is_removed() {
        use crate::world::placed::tests::{item, store_of_map};
        use bytemuck::Zeroable;
        use udd_assets::tilemeta::TileMetaItemTile;
        const MAP_CELLS: u32 = 32;
        const ROOF_TILE: u16 = 1;
        const ROOF_Z: i16 = 40;
        const PLAYER: (i32, i32, i32) = (10, 10, 0);
        let mut items = (0..=u32::from(ROOF_TILE)).map(|tile_id| TileMetaItemTile { tile_id, ..Zeroable::zeroed() })
            .collect::<Vec<_>>();
        items[usize::from(ROOF_TILE)].flags = ROOF;
        let tilemeta = crate::render::statics::statics_collect::tests::tilemeta_package(&items, None);
        // The test statics: the item 0, with no flags, at z 0 on the first cell of each block (`store_of_chunks`).
        let mut statics = crate::world::statics::tests::store_of_chunks(1);
        let mut placed = store_of_map(MAP_CELLS, items.len() as u32);
        let (x, y, z) = PLAYER;
        let mut cut = |placed: &PlacedObjects| {
            let region = ZViewRegion::read(&mut statics, &tilemeta, placed, false, 0, (x, y), Z_VIEW_REGION_RADIUS);
            compute_z_view_cut(x, y, z, Some(z), &region)
        };
        assert_eq!(cut(&placed), ZViewCut::NONE);
        let read_cells = region_cells((x, y), Z_VIEW_REGION_RADIUS);
        let revision = placed.revision();
        let roof = placed.place(item(0, x as u16 + 1, y as u16 + 1, ROOF_Z, ROOF_TILE)).unwrap();
        assert!(placed.changed_after(0, revision, read_cells));
        let covered = cut(&placed);
        assert_eq!((covered.max_z, covered.hide_roofs), (i32::from(ROOF_Z), true));
        assert!(covered.hides_static(ROOF, ROOF_Z));
        let revision = placed.revision();
        placed.remove(roof).unwrap();
        assert!(placed.changed_after(0, revision, read_cells));
        assert_eq!(cut(&placed), ZViewCut::NONE);
    }

    /// A placed multi with a part shown in the region gives its footprint, the bounds of its parts shown, and a multi
    /// with none there gives none; moving it away changes the region's placed tiles (`changed_after` over
    /// `region_cells`), and the region read again has no footprint.
    #[test]
    fn a_regions_placed_multis_give_their_footprints() {
        use crate::world::multis::MultiPart;
        use crate::world::placed::tests::{definitions, multi, store_of_map_with, HOUSE};
        use bytemuck::Zeroable;
        use udd_assets::tilemeta::TileMetaItemTile;
        const MAP_CELLS: u32 = 64;
        const RADIUS: i32 = 4;
        const CENTER: (i32, i32) = (23, 22);
        let items = [TileMetaItemTile::zeroed(); 2];
        let tilemeta = crate::render::statics::statics_collect::tests::tilemeta_package(&items, None);
        let mut statics = crate::world::statics::tests::store_of_chunks(1);
        // A floor on the anchor, a wall 3 east and 2 south, and a part the client does not draw 2 west, out of the
        // region.
        let part = |x, y, drawn| MultiPart { item_id: 1, x, y, z: 0, drawn };
        let parts = vec![part(0, 0, true), part(3, 2, true), part(-2, 0, false)];
        let mut placed = store_of_map_with(MAP_CELLS, items.len() as u32, Some(definitions(parts)));
        let house = placed.place(multi(0, 20, 20, 0, HOUSE)).unwrap();
        placed.place(multi(0, 50, 50, 0, HOUSE)).unwrap();
        let footprints = |placed: &PlacedObjects, statics: &mut LazyStaticsStore, show_hidden| {
            ZViewRegion::read(statics, &tilemeta, placed, show_hidden, 0, CENTER, RADIUS).multi_footprints().to_vec()
        };
        assert_eq!(footprints(&placed, &mut statics, false), [IRect::new(20, 20, 23, 22)]);
        assert_eq!(footprints(&placed, &mut statics, true), [IRect::new(18, 20, 23, 22)]);
        let revision = placed.revision();
        placed.move_to(house, 0, 40, 40, 0).unwrap();
        assert!(placed.changed_after(0, revision, region_cells(CENTER, RADIUS)));
        assert!(footprints(&placed, &mut statics, true).is_empty());
    }

    const FLOOR: u64 = TaeFlag::Surface.bits() | TaeFlag::Background.bits();
    const ROOF: u64 = TaeFlag::Roof.bits();
    const WALL: u64 = TaeFlag::Wall.bits();
    const FOLIAGE: u64 = TaeFlag::Foliage.bits();

    #[derive(Default)]
    struct Cells(HashMap<(i32, i32), Vec<(u64, i16)>>);

    impl Cells {
        fn with(mut self, x: i32, y: i32, flags: u64, z: i16) -> Self {
            self.0.entry((x, y)).or_default().push((flags, z));
            self
        }
    }

    impl ZViewCells for Cells {
        fn objects(&self, x: i32, y: i32) -> &[(u64, i16)] {
            self.0.get(&(x, y)).map_or(&[], Vec::as_slice)
        }
    }

    /// A room: the floor above caps the view at its z and hides the roof; land stays.
    #[test]
    fn room_under_an_upper_floor_caps_at_the_floor() {
        // The Britain cell (map 1, 1413,1595): wooden floor land at 30, a table, boards at 50, pavers at 70.
        let cells = Cells::default().with(10, 10, 0, 30).with(10, 10, FLOOR, 50).with(10, 10, FLOOR, 70);
        let cut = compute_z_view_cut(10, 10, 30, Some(30), &cells);
        assert_eq!(cut, ZViewCut { max_z: 50, max_ground_z: NO_Z_VIEW_LIMIT, hide_roofs: true, roof_layer: None, area: None });
        assert!(cut.hides_static(FLOOR, 50) && cut.hides_static(WALL, 70) && cut.hides_static(ROOF, 40));
        assert!(!cut.hides_static(WALL, 49));
    }

    /// The upper floor of a two-storey building: the floor the player stands on and its walls stay, the storey above
    /// and the roof go.
    #[test]
    fn upper_storey_caps_at_the_next_floor() {
        let cells = Cells::default()
            .with(10, 10, FLOOR, 20)
            .with(10, 10, FLOOR, 40)
            .with(11, 11, ROOF, 60)
            .with(12, 12, ROOF, 63);
        let cut = compute_z_view_cut(10, 10, 20, Some(0), &cells);
        assert_eq!(cut, ZViewCut { max_z: 40, max_ground_z: NO_Z_VIEW_LIMIT, hide_roofs: true, roof_layer: None, area: None });
        let upstairs = compute_z_view_cut(10, 10, 40, Some(0), &cells);
        assert_eq!(upstairs.max_z, 60, "the roof one cell south-east caps the top storey");
        assert!(upstairs.hide_roofs && !upstairs.hides_static(FLOOR, 40));
    }

    /// Under a roof alone: the cap is the lowest z of the connected roof (its eaves), not the tile over the player.
    #[test]
    fn roof_only_caps_at_the_eaves_of_the_connected_roof() {
        let cells = Cells::default()
            .with(11, 11, ROOF, 30)
            .with(12, 11, ROOF, 27)
            .with(13, 11, ROOF, 24)
            .with(14, 11, ROOF, 21)
            // A separate roof more than `NEAR_ROOF_MAX_STEP` lower is not part of it.
            .with(15, 11, ROOF, 5);
        let cut = compute_z_view_cut(10, 10, 0, Some(0), &cells);
        assert_eq!(cut, ZViewCut { max_z: 21, max_ground_z: NO_Z_VIEW_LIMIT, hide_roofs: true, roof_layer: None, area: None });
    }

    /// A cap below the player's headroom is raised to it.
    #[test]
    fn low_roof_cap_is_raised_to_the_headroom() {
        let cells = Cells::default().with(11, 11, ROOF, 15).with(12, 11, ROOF, 10);
        let cut = compute_z_view_cut(10, 10, 0, Some(0), &cells);
        assert_eq!(cut.max_z, PLAYER_VIEW_HEADROOM);
        assert!(cut.hide_roofs);
    }

    /// In the open, and next to tall items that are not ceilings, nothing is hidden.
    #[test]
    fn open_air_hides_nothing() {
        let cells = Cells::default()
            .with(10, 10, FOLIAGE, 40)
            .with(10, 10, TaeFlag::Transparent.bits(), 40)
            .with(10, 10, ROOF, 40)
            .with(10, 10, FLOOR, 14)
            // A walkable roof, or a roof right overhead on the player's own cell, is no roof one cell away.
            .with(11, 11, ROOF | TaeFlag::Surface.bits(), 40)
            .with(11, 11, WALL, 40);
        assert_eq!(compute_z_view_cut(10, 10, 0, Some(0), &cells), ZViewCut::NONE);
        assert_eq!(compute_z_view_cut(10, 10, 0, None, &Cells::default()), ZViewCut::NONE);
    }

    /// In a cave under a mountain: the land over the player hides land and statics above the headroom; the cave
    /// floor and the player's surroundings stay. At the entrance, with the land below the headroom, nothing is cut.
    #[test]
    fn cave_under_land_cuts_land_and_statics_at_the_headroom() {
        // The Minoc mine: rock land at 79, cave floor statics at 0.
        let cells = Cells::default().with(10, 10, FLOOR, 0).with(10, 10, WALL, 40);
        let cut = compute_z_view_cut(10, 10, 0, Some(79), &cells);
        assert_eq!(cut, ZViewCut { max_z: 16, max_ground_z: 16, hide_roofs: false, roof_layer: None, area: None });
        assert!(cut.hides_static(WALL, 40) && !cut.hides_static(FLOOR, 0));
        let entrance = Cells::default().with(10, 10, FLOOR, 0);
        assert_eq!(compute_z_view_cut(10, 10, 0, Some(15), &entrance), ZViewCut::NONE);
    }

    /// The flood stops at the region's edge on a roof wider than it.
    #[test]
    fn near_roof_flood_is_bounded() {
        let mut cells = Cells::default();
        for x in 0..(Z_VIEW_REGION_RADIUS * 4) {
            cells = cells.with(x, 0, ROOF, if x == Z_VIEW_REGION_RADIUS * 3 { 26 } else { 30 });
        }
        assert_eq!(near_roof_z(&cells, 30, 1, 0, 30, (0, 0)), 30);
        assert_eq!(near_roof_z(&cells, 30, Z_VIEW_REGION_RADIUS * 2, 0, 30, (Z_VIEW_REGION_RADIUS * 2, 0)), 26);
    }

    /// KR: the boards over a Britain room (map 1, 1413,1595: land at 30, boards at 50, pavers at 70) put the player
    /// at 30 under a ceiling; the layers above the player's, 7 ((30 - 30 + 140) / 20), go: from z 50.
    #[test]
    fn kr_ceiling_hides_the_layers_above_the_players() {
        let cells = Cells::default().with(10, 10, FLOOR, 50).with(10, 10, FLOOR, 70);
        let cut = compute_kr_z_view_cut(10, 10, 30, Some(30), &cells);
        assert_eq!(cut, ZViewCut { max_z: 50, roof_layer: Some(7), ..ZViewCut::NONE });
        assert!(!cut.hides_static(FLOOR, 49) && cut.hides_static(FLOOR, 50));
        // A roof stays while its layer does: no roof flag in the KR rule.
        assert!(!cut.hides_static(ROOF, 45));
        // Upstairs on the boards, layer 8, the pavers at 70 are the ceiling and go; on the pavers, the open.
        let upstairs = compute_kr_z_view_cut(10, 10, 50, Some(30), &cells);
        assert_eq!(upstairs.max_z, 70);
        assert!(!upstairs.hides_static(FLOOR, 50) && upstairs.hides_static(FLOOR, 70));
        assert_eq!(compute_kr_z_view_cut(10, 10, 70, Some(30), &cells), ZViewCut::NONE);
    }

    /// KR's roofs: under a ceiling a roof is counted from its own cell's land, as the KR client counts it, where every
    /// other object is counted from the player's cell.
    #[test]
    fn kr_roofs_count_from_their_own_cells() {
        let cells = Cells::default().with(10, 10, FLOOR, 50);
        // The player at 30 over land 30, layer 7: the cut is at 50.
        let cut = compute_kr_z_view_cut(10, 10, 30, Some(30), &cells);
        // A roof at 48 over land 7 is in layer 9 and goes, below the cut; a wall there stays.
        assert!(cut.hides_static_over_land(ROOF, 48, || Some(7)));
        assert!(!cut.hides_static_over_land(WALL, 48, || Some(7)));
        // A roof at 52 over land 45, up a slope, is in layer 7 and stays, above the cut; a wall there goes.
        assert!(!cut.hides_static_over_land(ROOF, 52, || Some(45)));
        assert!(cut.hides_static_over_land(WALL, 52, || Some(45)));
        // While its land is not known a roof goes at the cut.
        assert!(!cut.hides_static_over_land(ROOF, 49, || None) && cut.hides_static_over_land(ROOF, 50, || None));
        // In the open no roof goes, and ClassicUO's rule never reads the land.
        let open = compute_kr_z_view_cut(10, 10, 50, Some(30), &Cells::default());
        assert!(open.roof_layer.is_none() && !open.hides_static_over_land(ROOF, 100, || Some(0)));
        let classic = compute_z_view_cut(10, 10, 30, Some(30), &cells);
        assert!(classic.hides_static_over_land(ROOF, 40, || panic!("ClassicUO's rule reads no land")));
    }

    /// KR's layers counted from the player's cell: anywhere in the player's layer the cut is the next layer's bottom,
    /// so one z for the whole view, and the land under another cell no longer moves its objects across a layer.
    #[test]
    fn kr_layers_count_from_the_players_cell() {
        // Britain 1409,1596 on map 1: the player in the room at 30 over land 30 (layer 7). The west wall on the river
        // bank, its cells over land 7, has its windows at 30: KR files them in layer 8 and hides them; the cut at 50
        // keeps them.
        let cells = Cells::default().with(10, 10, FLOOR, 50);
        let cut = compute_kr_z_view_cut(10, 10, 30, Some(30), &cells);
        assert!(!cut.hides_static(WALL, 30) && !cut.hides_static(WALL, 49));
        // The whole of the player's layer gives one cut.
        for z in [30, 40, 49] {
            assert_eq!(kr_layer_cut_z(z, 30), 50);
        }
        assert_eq!(kr_layer_cut_z(50, 30), 70);
        // Over land 7 the layers start 7 z higher: a player at 30 is in layer 8, from 27, cut from 47.
        assert_eq!(kr_layer_cut_z(30, 7), 47);
    }

    /// KR: the layers clamp, so a player in the top layer hides nothing, and one far below the land is in layer 0.
    #[test]
    fn kr_layers_clamp_to_the_client_range() {
        assert_eq!(kr_layer_cut_z(100, -100), NO_Z_VIEW_LIMIT);
        assert_eq!(kr_layer_cut_z(0, 0), CLIENT_BAND_HEIGHT * 8 - CLIENT_BAND_BASE);
        let cells = Cells::default().with(10, 10, FLOOR, 127);
        let cut = compute_kr_z_view_cut(10, 10, -100, Some(100), &cells);
        assert_eq!(cut.max_z, 100 + CLIENT_BAND_HEIGHT - CLIENT_BAND_BASE, "layer 0's top");
    }

    /// KR: the roof on the cell in front counts whatever its other flags; the player's own cell skips foliage,
    /// see-through and roofs that are no floor, as ClassicUO.
    #[test]
    fn kr_ceiling_tests_the_two_cells() {
        let open = Cells::default()
            .with(10, 10, FOLIAGE, 40)
            .with(10, 10, TaeFlag::Transparent.bits(), 40)
            .with(10, 10, ROOF, 40)
            .with(11, 11, WALL, 40)
            .with(11, 11, ROOF, 14);
        assert_eq!(compute_kr_z_view_cut(10, 10, 0, Some(0), &open), ZViewCut::NONE);
        let walkable_roof = Cells::default().with(11, 11, ROOF | TaeFlag::Surface.bits(), 15);
        assert_eq!(compute_kr_z_view_cut(10, 10, 0, Some(0), &walkable_roof).max_z, 20);
        let roof_floor = Cells::default().with(10, 10, ROOF | TaeFlag::Surface.bits(), 15);
        assert_eq!(compute_kr_z_view_cut(10, 10, 0, Some(0), &roof_floor).max_z, 20);
    }

    /// KR in the Minoc mine (rock land at 79, cave floor statics at 0): no ceiling statics, so no layer goes, but
    /// the player is below the land of the cell, so all land goes. At the entrance, level with the land, it stays.
    #[test]
    fn kr_player_below_the_land_hides_all_land() {
        let cells = Cells::default().with(10, 10, FLOOR, 0).with(11, 11, WALL, 40);
        let cut = compute_kr_z_view_cut(10, 10, 0, Some(79), &cells);
        assert_eq!(cut, ZViewCut { max_ground_z: ALL_LAND_HIDDEN_Z, ..ZViewCut::NONE });
        assert!(cut.land_max_z() < f32::from(WORLD_Z_MIN));
        assert_eq!(compute_kr_z_view_cut(10, 10, 0, Some(0), &cells), ZViewCut::NONE);
        assert_eq!(compute_kr_z_view_cut(10, 10, 0, None, &cells), ZViewCut::NONE);
    }

    /// In the player's cave what is outside it is cut at ClassicUO's headroom, the land with it, or none of the land
    /// with black surroundings; no roof goes on its own.
    #[test]
    fn the_players_cave_cuts_outside_it_at_the_headroom() {
        let headroom = PLAYER_VIEW_HEADROOM;
        let cut = player_cave_z_view_cut(-20, CaveSurroundings::Dimmed);
        let expected = ZViewCut { max_z: headroom - 20, max_ground_z: headroom - 20, hide_roofs: false, roof_layer: None, area: None };
        assert_eq!(cut, expected);
        let cut = player_cave_z_view_cut(0, CaveSurroundings::Black);
        assert_eq!((cut.max_z, cut.max_ground_z), (headroom, ALL_LAND_HIDDEN_Z));
        assert!(cut.land_max_z() < f32::from(WORLD_Z_MIN));
    }

    /// A cut of all the land lies below the lowest world z by more than the cave mouth's turn from the inside's black
    /// to the outside's, so the mouth's land shows the outside's at any z, the lowest included.
    #[test]
    fn a_cut_of_all_the_land_is_below_the_cave_mouths_turn() {
        use crate::util_lib::wesl_source::wesl_f32_const;
        const LAND_WESL: &str = include_str!("../../assets/shaders/world/land/main.wesl");
        assert_eq!(wesl_f32_const(LAND_WESL, "CAVE_MOUTH_TUNNEL_Z_SPAN"), CAVE_MOUTH_TUNNEL_Z_SPAN as f32);
        assert!(ALL_LAND_HIDDEN_Z + CAVE_MOUTH_TUNNEL_Z_SPAN < i32::from(WORLD_Z_MIN));
    }

    /// A land cut over all of the map's land is none, so the land shader tells it from a cut by the world's z
    /// (land/main.wesl `CAVE_MOUTH_UNCUT_Z`): on a map within the client files' z from 128 up, as the land before the
    /// 10-bit z; on a higher map only over its highest z. The cut on statics stays.
    #[test]
    fn a_land_cut_over_the_maps_land_is_none() {
        let headroom = PLAYER_VIEW_HEADROOM;
        let client_files = MapZBounds::CLIENT_FILES;
        let high = MapZBounds { min: -20, max: 300 };
        let cut = |z: i32| player_cave_z_view_cut(z, CaveSurroundings::Dimmed);
        assert_eq!(without_idle_land_cut(cut(127 - headroom), client_files), cut(127 - headroom));
        assert_eq!(without_idle_land_cut(cut(128 - headroom), client_files),
            ZViewCut { max_ground_z: NO_Z_VIEW_LIMIT, ..cut(128 - headroom) });
        assert_eq!(without_idle_land_cut(cut(128 - headroom), high), cut(128 - headroom));
        assert_eq!(without_idle_land_cut(cut(301 - headroom), high).max_ground_z, NO_Z_VIEW_LIMIT);
        let black = player_cave_z_view_cut(0, CaveSurroundings::Black);
        assert_eq!(without_idle_land_cut(black, high), black);
        assert_eq!(without_idle_land_cut(ZViewCut::NONE, client_files), ZViewCut::NONE);
    }

    /// The building-only cut keeps to the cells covered over the player connected to the player's, and the cells
    /// around them: the next house's roof, one cell of open ground away, stays.
    #[test]
    fn the_building_only_cut_keeps_to_the_covered_cells() {
        // A room x 8..=12, y 8..=12 under a roof at 50; the next house's roof at x 14..=16; foliage above the gap.
        let mut cells = Cells::default();
        for cell_y in 8..=12 {
            for cell_x in (8..=12).chain(14..=16) {
                cells = cells.with(cell_x, cell_y, ROOF, 50);
            }
            cells = cells.with(13, cell_y, FOLIAGE, 50);
        }
        let area = building_area(10, 10, 30, &cells);
        assert!(area.contains(8, 8) && area.contains(12, 12));
        assert!(area.contains(7, 10) && area.contains(13, 10), "the margin");
        assert!(!area.contains(14, 10) && !area.contains(6, 10));
        assert_eq!(area.len(), 7 * 7);
        let cut = ZViewCut { area: Some(area), ..compute_z_view_cut(10, 10, 30, Some(30), &cells) };
        assert!(cut.hide_roofs && cut.cuts_cell(12, 12) && !cut.cuts_cell(14, 10));
        assert_eq!((cut.max_z_at(14, 10), cut.max_z_at(10, 10)), (NO_Z_VIEW_LIMIT, cut.max_z));
        // Nothing over the player: nothing to cut.
        assert_eq!(building_area(30, 30, 30, &cells).len(), 0);
    }

    /// In a multi, the building-only cut takes its footprint, the smallest the player stands in.
    #[test]
    fn the_building_only_cut_takes_the_players_multi() {
        struct Multis(Vec<IRect>);
        impl ZViewCells for Multis {
            fn objects(&self, _: i32, _: i32) -> &[(u64, i16)] {
                &[]
            }
            fn multi_footprints(&self) -> &[IRect] {
                &self.0
            }
        }
        let area = building_area(10, 10, 0, &Multis(vec![IRect::new(0, 0, 40, 40), IRect::new(8, 9, 11, 12),
            IRect::new(20, 20, 24, 24)]));
        assert_eq!(area.len(), 6 * 6);
        assert!(area.contains(7, 8) && area.contains(12, 13) && !area.contains(13, 13));
        // The area reaches `Z_VIEW_REGION_RADIUS` from the player, and no farther.
        let area = building_area(10, 10, 0, &Multis(vec![IRect::new(-100, 10, 100, 10)]));
        assert!(area.contains(10 - Z_VIEW_REGION_RADIUS, 10) && !area.contains(9 - Z_VIEW_REGION_RADIUS, 10));
        assert_eq!(area.len(), Z_VIEW_AREA_DIM as u32 * 3);
    }

    #[test]
    fn average_land_z_takes_the_flatter_diagonal() {
        assert_eq!(average_land_z(10, 10, 10, 10), 10);
        assert_eq!(average_land_z(0, 20, 4, 40), 2);
        assert_eq!(average_land_z(0, 20, 40, 24), 22);
    }

    use crate::world::maps::PACKAGE_CHUNK_CELL_DIM;

    /// Map 0's size in cells.
    const MAP0: (u32, u32) = (7168, 4096);

    /// The package chunks of map 0 a mobile on (`x`, `y`) reads its ground from (ground.rs `MOBILE_GROUND_DIM`).
    fn ground_chunks(x: i32, y: i32) -> Vec<u32> {
        use crate::render::mobiles::ground::MOBILE_GROUND_DIM;
        const CORNERS: [(i32, i32); 4] =
            [(0, 0), (MOBILE_GROUND_DIM, 0), (0, MOBILE_GROUND_DIM), (MOBILE_GROUND_DIM, MOBILE_GROUND_DIM)];
        let mut chunks: Vec<u32> = CORNERS.into_iter()
            .filter_map(|(dx, dy)| package_chunk_cell(MAP0.0, MAP0.1, x + dx, y + dy))
            .map(|(chunk, _)| chunk).collect();
        chunks.sort_unstable();
        chunks.dedup();
        chunks
    }

    /// One frame of `lru` needing `needed` chunks, for mobiles on `cells` of map 0: each reads the chunks of its
    /// ground, `reads` counting by chunk those read from the package. Whether it dropped any.
    fn ground_frame(lru: &mut ChunkLru<()>, needed: usize, cells: impl IntoIterator<Item = (i32, i32)>,
        reads: &mut HashMap<u32, usize>) -> bool {
        let before = lru.entries.len();
        lru.begin_frame(needed);
        let mut dropped = lru.entries.len() < before;
        for (x, y) in cells {
            for chunk in ground_chunks(x, y) {
                let held = lru.entries.len() + usize::from(!lru.entries.contains_key(&chunk));
                lru.get_or_read(chunk, || *reads.entry(chunk).or_default() += 1);
                dropped |= lru.entries.len() < held;
            }
        }
        dropped
    }

    /// A walk across map 0 holds no more chunks than its budget, reads each once, and walking back over the last of
    /// its trail reads none again.
    #[test]
    fn package_land_keeps_a_bounded_trail_on_a_long_walk() {
        use crate::render::mobiles::ground::MOBILE_GROUND_DIM;
        const ROW: i32 = 2000;
        const BACK: i32 = 1024;
        let needed = needed_package_chunks(usize::MAX, 1);
        assert_eq!(needed, PACKAGE_LAND_MIN_CHUNKS);
        let held = needed * PACKAGE_LAND_HELD_PER_NEEDED;
        let (mut lru, mut reads) = (ChunkLru::default(), HashMap::new());
        let east = 0..MAP0.0 as i32 - MOBILE_GROUND_DIM;
        for x in east.clone() {
            ground_frame(&mut lru, needed, [(x, ROW)], &mut reads);
            assert!(lru.entries.len() <= held, "x {x}: {} chunks", lru.entries.len());
        }
        assert!(reads.len() > held, "the walk reads more chunks than are held");
        for x in (east.end - BACK..east.end).rev() {
            ground_frame(&mut lru, needed, [(x, ROW)], &mut reads);
        }
        assert!(reads.values().all(|&count| count == 1), "no chunk is read twice");
    }

    /// A view oscillating every frame across what the readers need drops nothing read in every frame, and drops again
    /// only once a walker has read anew the chunks between those held and those kept.
    #[test]
    fn package_land_does_not_churn_on_an_oscillating_view() {
        const MOBILES: i32 = 50;
        const FRAMES: i32 = 1000;
        /// The walker's chunks along a row before it starts the next.
        const WALK_COLUMNS: i32 = 200;
        const CHUNK: i32 = PACKAGE_CHUNK_CELL_DIM as i32;
        /// Where the mobiles and the walker read their ground: a quarter chunk into a chunk, so each reads one.
        const INSET: i32 = CHUNK / 4;
        /// The rows of chunks of the mobiles and of the walker's start.
        const MOBILES_ROW: i32 = 32;
        const WALKER_ROW: i32 = 96;
        let readers = MOBILES as usize + 1;
        let need = readers * PACKAGE_LAND_CHUNKS_PER_READER;
        let views = [need * 3 / 4, need + 1];
        let smallest = needed_package_chunks(views[0], readers);
        let gap = smallest * (PACKAGE_LAND_HELD_PER_NEEDED - PACKAGE_LAND_KEPT_PER_NEEDED);
        let (mut lru, mut reads, mut drops) = (ChunkLru::default(), HashMap::new(), 0);
        for frame in 0..FRAMES {
            let needed = needed_package_chunks(views[frame as usize % views.len()], readers);
            let mobiles = (0..MOBILES).map(|mobile| (mobile * 2 * CHUNK + INSET, MOBILES_ROW * CHUNK + INSET));
            let walker = ((frame % WALK_COLUMNS) * CHUNK + INSET, (WALKER_ROW + frame / WALK_COLUMNS) * CHUNK + INSET);
            drops += usize::from(ground_frame(&mut lru, needed, mobiles.chain([walker]), &mut reads));
        }
        assert!(reads.values().all(|&count| count == 1), "no chunk is read twice");
        assert!(drops >= 1, "the budget is crossed");
        assert!(drops <= FRAMES as usize / gap + 1, "{drops} drops");
    }

    /// At the farthest zoom-out, mobiles walking all over map 0's view keep their land: the budget follows the view,
    /// and none is dropped and read again.
    #[test]
    fn package_land_holds_the_farthest_view_within_its_budget() {
        use crate::render::scene::{VisibleLandChunkTarget, VisibleLandChunkTargets};
        use crate::render::terrain::draw_mesh::scale_from_zoom;
        use crate::render::terrain::TILE_NUM_PER_CHUNK_DIM;
        use crate::render::view::camera::MAX_ZOOM;
        use crate::render::view::footprint::compute_visible_chunks;
        /// A 1080p-class window.
        const WINDOW: (f32, f32) = (1900.0, 1000.0);
        const CHUNK: i32 = PACKAGE_CHUNK_CELL_DIM as i32;
        /// Far enough for every mobile's ground to reach the next chunk.
        const STEPS: i32 = CHUNK;
        let scale = scale_from_zoom(MAX_ZOOM);
        let centre = Vec3::new(MAP0.0 as f32 / 2.0, 0.0, MAP0.1 as f32 / 2.0);
        let targets = VisibleLandChunkTargets { targets: compute_visible_chunks(centre, MAX_ZOOM, WINDOW.0, WINDOW.1,
            MAP0.0, MAP0.1, scale).into_iter().map(|(gx, gy)| VisibleLandChunkTarget { map_id: 0, gx, gy, scale })
            .collect() };
        let view_chunks = targets.package_chunks(0);
        let chunks_per_target = (scale * TILE_NUM_PER_CHUNK_DIM / PACKAGE_CHUNK_CELL_DIM).pow(2) as usize;
        assert_eq!(view_chunks, targets.targets.len() * chunks_per_target);
        // A mobile on every package chunk of the view.
        let cells_per_target = (TILE_NUM_PER_CHUNK_DIM * scale) as i32;
        let mobiles: Vec<(i32, i32)> = targets.targets.iter().flat_map(|target| {
            let origin = ((target.gx * TILE_NUM_PER_CHUNK_DIM) as i32, (target.gy * TILE_NUM_PER_CHUNK_DIM) as i32);
            (0..cells_per_target).step_by(CHUNK as usize).flat_map(move |x| (0..cells_per_target)
                .step_by(CHUNK as usize).map(move |y| (origin.0 + x, origin.1 + y)))
        }).collect();
        assert_eq!(mobiles.len(), view_chunks);
        let needed = needed_package_chunks(view_chunks, mobiles.len());
        assert_eq!(needed, view_chunks, "the view bounds the mobiles' need");
        let (mut lru, mut reads) = (ChunkLru::default(), HashMap::new());
        for step in 0..STEPS {
            ground_frame(&mut lru, needed, mobiles.iter().map(|&(x, y)| (x + step, y)), &mut reads);
        }
        assert!(reads.values().all(|&count| count == 1), "no chunk is read twice");
    }

    /// A chunk dropped past the budget reads its land from the package again; in the frame that reads more chunks
    /// than held, none is dropped.
    #[test]
    fn package_land_reads_a_dropped_chunk_again() {
        use udd_assets::map_metadata::encode_map_cell_z;
        use udd_container::{AddFileRequest, CompressionFlag, DataType, LookupMode, UddpBuilder};
        use uocf::world_z::WORLD_Z_MAX;
        const MAP: u32 = 0;
        const CHUNKS_PER_SIDE: u32 = 16;
        const SIDE: u32 = CHUNKS_PER_SIDE * PACKAGE_CHUNK_CELL_DIM;
        // Every z of the world's range, from the cell's coordinates.
        let z_span = (i32::from(WORLD_Z_MAX) - i32::from(WORLD_Z_MIN) + 1) as u32;
        let z_of = |x: u32, y: u32| ((x * 7 + y * 13) % z_span) as i16 + WORLD_Z_MIN;
        let mut builder = UddpBuilder::new(LookupMode::DenseId);
        // Chunks run down each column of chunks first, their cells row by row (`package_chunk_cell`), each a tile id
        // and the cell's z.
        for column in 0..CHUNKS_PER_SIDE {
            for row in 0..CHUNKS_PER_SIDE {
                let bytes: Vec<u8> = (0..PACKAGE_CHUNK_CELL_DIM * PACKAGE_CHUNK_CELL_DIM).flat_map(|index| {
                    let x = column * PACKAGE_CHUNK_CELL_DIM + index % PACKAGE_CHUNK_CELL_DIM;
                    let y = row * PACKAGE_CHUNK_CELL_DIM + index / PACKAGE_CHUNK_CELL_DIM;
                    [0u16, encode_map_cell_z(z_of(x, y))].into_iter().flat_map(u16::to_le_bytes)
                }).collect();
                builder.add_file(AddFileRequest {
                    data_type: DataType::Map as u8, compression: CompressionFlag::None, width: 0, height: 0,
                    virtual_path: None, path_hash64: None, id: None, data: &bytes,
                }).unwrap();
            }
        }
        let package = UddpReader::open(builder.build().unwrap()).unwrap();
        let mut land = PackageLand { map: Some((MAP, Arc::new(package), MapSizeCells { width: SIDE, height: SIDE })),
            ..Default::default() };
        let needed = needed_package_chunks(0, 0);
        let held = needed * PACKAGE_LAND_HELD_PER_NEEDED;
        let cells: Vec<(u32, u32)> = (0..CHUNKS_PER_SIDE).flat_map(|column| (0..CHUNKS_PER_SIDE)
            .map(move |row| (column * PACKAGE_CHUNK_CELL_DIM + 3, row * PACKAGE_CHUNK_CELL_DIM + 5))).collect();
        assert!(cells.len() > held, "the map has more chunks than are held");
        land.begin_frame(0, 0);
        for &(x, y) in &cells {
            assert_eq!(land.land_z(None, MAP, x as i32, y as i32), Some(i32::from(z_of(x, y))));
        }
        assert_eq!(land.chunks.entries.len(), cells.len(), "none read in the frame is dropped");
        land.begin_frame(0, 0);
        assert_eq!(land.chunks.entries.len(), needed * PACKAGE_LAND_KEPT_PER_NEEDED);
        // A chunk a frame, twice over the map: each read again after its drop gives the package's land.
        for _ in 0..2 {
            for &(x, y) in &cells {
                land.begin_frame(0, 0);
                let corner = |dx: u32, dy: u32| i32::from(z_of(x + dx, y + dy));
                assert_eq!(land.land_z(None, MAP, x as i32, y as i32), Some(corner(0, 0)));
                assert_eq!(land.averaged_land_z(None, MAP, x as i32, y as i32),
                    Some(average_land_z(corner(0, 0), corner(1, 0), corner(1, 1), corner(0, 1))));
                assert_eq!(land.highest_land_z(None, MAP, x as i32, y as i32),
                    Some(corner(0, 0).max(corner(1, 0)).max(corner(1, 1)).max(corner(0, 1))));
                assert!(land.chunks.entries.len() <= held);
            }
        }
    }
}
