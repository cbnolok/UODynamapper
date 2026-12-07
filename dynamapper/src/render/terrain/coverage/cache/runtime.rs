//! A bounded native-chunk cache of the chunks the view shows, published only after metadata uploads settle.
use super::{build_stack_layer, CELL_LIQUID, CELL_NEVER_BLENDS, HALO, HEIGHT, SIDE, WIDTH};
use super::super::EcTerrainBases;
use crate::render::assets::land::{cache::LandTextureCache, routing::LandRowMap};
use crate::world::maps::MapPlane;
use crate::content::MapPlanesRes;
use crate::world::player::Player;
use crate::render::{assets::tile_atlas::{AtlasCells, LandUploadTelemetry, Rg16u, TileAtlas, LAND_SOURCE_EC_ATLAS,
    TERRAIN_SHADER_FLAG_NEVER_BLENDS, TERRAIN_SHADER_FLAG_REVIEWED_LIQUID}};
use crate::world::coords::scale_uo_z_to_bevy_units;
use bevy::{asset::RenderAssetUsages, prelude::*, render::{Extract, render_asset::RenderAssets, renderer::RenderQueue,
    render_resource::{Extent3d, Origin3d, TexelCopyBufferLayout, TexelCopyTextureInfo, TextureAspect, TextureDimension,
        TextureFormat, TextureViewDescriptor, TextureViewDimension}, texture::GpuImage}};
use std::sync::Arc;
use uocf::classic::map::MapBlockRelPos;

/// The slots the cache texture grows by, a layer of WIDTH x HEIGHT RGBA32Uint texels (591 KB) each: it holds the
/// chunks the view shows rounded up to this step, so a near view keeps the 16 it always had and only a far one grows it.
const SLOT_STEP: usize = 16;
/// The most slots the cache grows to (76 MB): every chunk a 1920 x 1080 view shows out to zoom 7, a 2560 x 1440 one to
/// zoom 5. A farther view caches the chunks nearest its centre; the others reconstruct their stacks.
pub(crate) const MAX_SLOTS: usize = 128;
const BAKES_PER_FRAME: usize = 2;
/// Beyond this zoom (`RenderZoom`) every EC land fragment draws its own material alone and none reads the cache
/// (land/coverage.wesl `EC_STACK_MAX_ZOOM`): nothing is baked or checked, and no slot is published.
pub(crate) const EC_STACK_MAX_ZOOM: f32 = 20.0;
/// A stack texel's bytes (RGBA32Uint).
const TEXEL_BYTES: u32 = 16;
/// The view in normalized device coordinates.
const VIEW_NDC: Rect = Rect { min: Vec2::NEG_ONE, max: Vec2::ONE };

/// A baked slot, written by the render world into its layer of the cache texture alone.
#[derive(Clone)]
pub(crate) struct StackUpload {
    slot: u32,
    records: Arc<Vec<[u32; 4]>>,
}

struct Slot {
    chunk: UVec2,
    limits: [u16; 2],
    raw: Box<[u16; HALO * HALO]>,
    cells: Box<[u8; HALO * HALO]>,
    checked_revision: Option<u64>,
    resident: bool,
    rebake: bool,
}

pub(crate) struct StackCache {
    pub image: Handle<Image>,
    available: Vec<bool>,
    /// As many as the texture's layers once this frame's bakes are written.
    slots: Vec<Option<Slot>>,
    atlas_revision: u64,
    /// This frame's bakes, cleared in `First` once Extract has taken the previous frame's.
    uploads: Vec<StackUpload>,
}

impl StackCache {
    /// `available`: per land id, whether the land page atlas draws it from an EC-layout package.
    pub fn new(images: &mut Assets<Image>, available: Vec<bool>) -> Self {
        let mut image = Image::new(
            Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            TextureDimension::D2, vec![0; 16], TextureFormat::Rgba32Uint,
            RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
        );
        image.texture_view_descriptor = Some(TextureViewDescriptor {
            dimension: Some(TextureViewDimension::D2Array), ..Default::default()
        });
        Self { image: images.add(image), available, slots: std::iter::repeat_with(|| None).take(SLOT_STEP).collect(),
            atlas_revision: u64::MAX, uploads: Vec::new() }
    }

    /// Takes the payload availability of another land source and drops every cached stack.
    pub fn set_available(&mut self, available: Vec<bool>) {
        self.available = available;
        self.clear();
    }

    pub fn clear(&mut self) {
        self.slots.fill_with(|| None);
        self.atlas_revision = u64::MAX;
    }
}

/// The box the ground of the tile rectangle `min..max` covers in the view's normalized device coordinates (`project`, a
/// world point's), over the map's lowest and highest land (`levels`); none when it lies behind the camera.
fn ndc_box(project: &impl Fn(Vec3) -> Option<Vec3>, levels: [f32; 2], min: Vec2, max: Vec2) -> Option<Rect> {
    let mut bounds: Option<Rect> = None;
    for level in levels {
        for (x, z) in [(min.x, min.y), (max.x, min.y), (min.x, max.y), (max.x, max.y)] {
            let Some(ndc) = project(Vec3::new(x, level, z)) else { continue; };
            // Bevy's reverse z: behind a perspective camera a point has a negative depth, and projects mirrored.
            if !(0.0..=1.0).contains(&ndc.z) { continue; }
            let point = Rect::from_corners(ndc.xy(), ndc.xy());
            bounds = Some(bounds.map_or(point, |bounds| bounds.union(point)));
        }
    }
    bounds
}

/// The chunks to cache, at most `MAX_SLOTS`: first those the view shows, nearest its centre first, then those next to
/// them, which it shows next when it moves; and how many it shows. `center` is the chunk at the view's centre.
fn desired_chunks(project: &impl Fn(Vec3) -> Option<Vec3>, viewport: Vec2, levels: [f32; 2], center: IVec2,
    dimensions: UVec2) -> (Vec<UVec2>, usize) {
    let span = SIDE as f32;
    let half_view = viewport / 2.0;
    let (mut shown, mut next) = (Vec::new(), Vec::new());
    // Rings of chunks around the centre, out to the first that holds none next to the view: the ground the view shows
    // within the map is convex and holds the centre, so no farther chunk shows. A far view stops once it shows the most
    // the cache holds.
    for ring in 0..=dimensions.max_element() as i32 {
        let mut near = false;
        for dy in -ring..=ring {
            for dx in -ring..=ring {
                if dx.abs() != ring && dy.abs() != ring { continue; }
                let chunk = center + IVec2::new(dx, dy);
                if chunk.x < 0 || chunk.y < 0 || chunk.x as u32 >= dimensions.x || chunk.y as u32 >= dimensions.y {
                    continue;
                }
                let min = chunk.as_vec2() * span;
                let Some(around) = ndc_box(project, levels, min - span, min + 2.0 * span)
                    .filter(|around| !around.intersect(VIEW_NDC).is_empty()) else { continue; };
                near = true;
                let own = ndc_box(project, levels, min, min + span);
                // On screen, in pixels, from the view's centre.
                let distance = (own.unwrap_or(around).center() * half_view).length_squared();
                let list = if own.is_some_and(|own| !own.intersect(VIEW_NDC).is_empty()) { &mut shown } else { &mut next };
                list.push((distance, chunk.as_uvec2()));
            }
        }
        if (ring > 0 && !near) || shown.len() >= MAX_SLOTS { break; }
    }
    shown.sort_by(|a, b| a.0.total_cmp(&b.0));
    next.sort_by(|a, b| a.0.total_cmp(&b.0));
    let count = shown.len();
    let mut desired: Vec<UVec2> = shown.into_iter().chain(next).map(|(_, chunk)| chunk).collect();
    desired.truncate(MAX_SLOTS);
    (desired, count)
}

/// The lookup rows (`rows`) the cells of `chunk`'s halo draw, as the land atlas holds them.
fn raw_halo(plane: &MapPlane, chunk: UVec2, rows: &LandRowMap) -> Option<Box<[u16; HALO * HALO]>> {
    // A 34-square neighborhood touches six native 8-square blocks per axis.
    // Read cached blocks only; missing in-world data defers this bake.
    let origin = IVec2::new(chunk.x as i32 * 4 - 1, chunk.y as i32 * 4 - 1);
    let blocks: [_; 36] = std::array::from_fn(|index| {
        let point = origin + IVec2::new(index as i32 % 6, index as i32 / 6);
        if point.x < 0 || point.y < 0 { return None; }
        plane.block_no_update(MapBlockRelPos { x: point.x as u32, y: point.y as u32 })
    });
    for (index, block) in blocks.iter().enumerate() {
        let point = origin + IVec2::new(index as i32 % 6, index as i32 / 6);
        if point.x >= 0 && point.y >= 0 && (point.x as u32) < plane.size_blocks.width
            && (point.y as u32) < plane.size_blocks.height && block.is_none() { return None; }
    }
    let mut raw = Box::new([u16::MAX; HALO * HALO]);
    for y in 0..HALO {
        for x in 0..HALO {
            let (px, py) = (x + 7, y + 7);
            if let Some(block) = blocks[(py / 8) * 6 + px / 8] {
                let id = block.cells[(py % 8) * 8 + px % 8].id;
                // The halo starts one tile before the chunk's first; past the map's west or north edge no block is read.
                let (tile_x, tile_y) = ((chunk.x * SIDE as u32 + x as u32).wrapping_sub(1),
                    (chunk.y * SIDE as u32 + y as u32).wrapping_sub(1));
                raw[y * HALO + x] = rows.row(id, tile_x, tile_y);
            }
        }
    }
    Some(raw)
}

fn resident_matches(atlas: &TileAtlas, chunk: UVec2, raw: &[u16; HALO * HALO], available: &[bool]) -> bool {
    resident_state(atlas, chunk, raw, available, None).0
}

/// A packed cell's coverage flags (`CELL_LIQUID`, `CELL_NEVER_BLENDS`).
fn coverage_cell_flags(cell: Rg16u) -> u8 {
    // Liquid: the wet bit or the reviewed liquid flag (tile_atlas.rs `Rg16u::pack`).
    let liquid = if cell.is_wet() || cell.terrain_flags() & TERRAIN_SHADER_FLAG_REVIEWED_LIQUID != 0 {
        CELL_LIQUID
    } else {
        0
    };
    let never_blends = if cell.terrain_flags() & TERRAIN_SHADER_FLAG_NEVER_BLENDS != 0 { CELL_NEVER_BLENDS } else { 0 };
    liquid | never_blends
}

fn cell_flags_halo(atlas: &TileAtlas, chunk: UVec2) -> Box<[u8; HALO * HALO]> {
    Box::new(std::array::from_fn(|index| {
        let x = chunk.x as i32 * 32 + (index % HALO) as i32 - 1;
        let y = chunk.y as i32 * 32 + (index / HALO) as i32 - 1;
        if x < 0 || y < 0 { return 0; }
        atlas.read_cell(x as u32, y as u32).map_or(0, coverage_cell_flags)
    }))
}

// Distinguish an unsettled halo from changed coverage flags: wet/reviewed-liquid, or never blending, as a black cave
// exit frame does on the player's cave's mouth, which comes and goes with the player's cave. Only the latter needs a
// new bake; missing pages can reuse immutable cached data.
fn resident_state(atlas: &TileAtlas, chunk: UVec2, raw: &[u16; HALO * HALO], available: &[bool],
    cells: Option<&[u8; HALO * HALO]>) -> (bool, bool) {
    let mut changed_flags = false;
    for y in 0..HALO {
        for x in 0..HALO {
            let point = IVec2::new(chunk.x as i32 * 32 + x as i32 - 1, chunk.y as i32 * 32 + y as i32 - 1);
            let meta = if point.x < 0 || point.y < 0 { None } else { atlas.read_cell(point.x as u32, point.y as u32) };
            let payload = raw[y * HALO + x];
            if available.get(usize::from(payload)).copied().unwrap_or(false) {
                if !meta.is_some_and(|p| p.texture_source() == LAND_SOURCE_EC_ATLAS && p.payload() == payload) {
                    return (false, false);
                }
                if let Some(cells) = cells {
                    changed_flags |= coverage_cell_flags(meta.unwrap()) != cells[y * HALO + x];
                }
            } else if meta.is_some_and(|p| p.texture_source() == LAND_SOURCE_EC_ATLAS) {
                return (false, false);
            }
        }
    }
    (!changed_flags, changed_flags)
}

/// Whether the atlas changed cells of `chunk`'s halo after its `content_revision` was `revision`: every cell did when
/// the atlas no longer says which (`TileAtlas::changed_cells_after`).
fn halo_changed_after(atlas: &TileAtlas, revision: u64, chunk: UVec2) -> bool {
    // The halo runs from one cell before the chunk's first to one after its last, as `resident_state` reads it.
    let first = chunk * SIDE as u32;
    let halo = AtlasCells::new(first.saturating_sub(UVec2::ONE), first + UVec2::splat(SIDE as u32));
    atlas.changed_cells_after(revision).is_none_or(|mut changed| changed.any(|cells| cells.intersects(&halo)))
}

fn publish(values: &mut [[u16; 4]], dimensions: UVec2, dirty: &mut bool,
    chunk: UVec2, slot: Option<usize>, map: u32) {
    let at = (chunk.y * dimensions.x + chunk.x) as usize;
    let value = &mut values[at];
    let next = [value[0], value[1], slot.map_or(u16::MAX, |id| id as u16), map as u16];
    if *value != next { *value = next; *dirty = true; }
}

pub(crate) fn sys_prepare(
    land: Res<LandTextureCache>, maps: Res<MapPlanesRes>, player: Query<&Player>,
    camera: Query<(&Camera, &GlobalTransform), With<crate::render::view::camera::PlayerCamera>>,
    render_zoom: Res<crate::render::view::camera::RenderZoom>,
    atlas: Res<TileAtlas>, telemetry: Res<LandUploadTelemetry>,
    mut bases: ResMut<EcTerrainBases>, mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<crate::render::terrain::mesh_material::LandCustomMeshMaterial>>,
    shared_material: Res<crate::render::terrain::draw_mesh::SharedLandMaterial>,
) {
    // The EC-layout land page atlas is the only one with coverage stacks.
    if !land.routes().atlas().uses_enhanced_land() { return; }
    let Some(position) = player.single().ok().and_then(|p| p.current_pos) else { return; };
    let map = u32::from(position.m);
    if bases.map != Some(map) { return; }
    let Some(plane) = maps.0.get(map as usize).and_then(|p| p.as_ref()) else { return; };
    let dimensions = bases.dimensions;
    if render_zoom.0 > EC_STACK_MAX_ZOOM {
        // The slots stay, unpublished, until the view comes back in. Then the atlas's changes meanwhile are checked
        // as every frame's are before a slot is published again, and the shader rebuilds the stacks of the chunks
        // that have none yet.
        let EcTerrainBases { cache, values, dirty, .. } = &mut *bases;
        for slot in cache.slots.iter().flatten() { publish(values, dimensions, dirty, slot.chunk, None, map); }
        bases.flush(&mut images);
        return;
    }
    let Ok((camera, transform)) = camera.single() else { return; };
    let Some(viewport) = camera.logical_viewport_rect() else { return; };
    let Ok(ray) = camera.viewport_to_world(transform, viewport.center()) else { return; };
    if ray.direction.y.abs() <= 1e-6 { return; }
    let distance = -ray.origin.y / ray.direction.y;
    if distance < 0.0 { return; }
    let focus = ray.origin + ray.direction * distance;
    let center = IVec2::new((focus.x / SIDE as f32).floor() as i32, (focus.z / SIDE as f32).floor() as i32);
    let z_band = plane.z_band();
    let levels = [z_band.min, z_band.max].map(|z| scale_uo_z_to_bevy_units(f32::from(z)));
    let project = |point| camera.world_to_ndc(transform, point);
    let (mut desired, shown) = desired_chunks(&project, viewport.size(), levels, center, dimensions);

    let EcTerrainBases { cache, params, values, dirty, .. } = &mut *bases;
    // The slots grow to hold every chunk the view shows; the texture follows with this frame's bakes.
    let wanted = shown.div_ceil(SLOT_STEP).saturating_mul(SLOT_STEP).clamp(SLOT_STEP, MAX_SLOTS);
    if wanted > cache.slots.len() { cache.slots.resize_with(wanted, || None); }
    desired.truncate(cache.slots.len());
    let changed = cache.atlas_revision != atlas.content_revision;
    if changed {
        let previous = cache.atlas_revision;
        cache.atlas_revision = atlas.content_revision;
        // A slot checked at the previous revision stays checked unless the atlas changed cells of its halo since: a
        // far view holds many slots, and the atlas changes with every page it streams.
        for slot in cache.slots.iter_mut().flatten() {
            let unchanged = slot.checked_revision == Some(previous) && !halo_changed_after(&atlas, previous, slot.chunk);
            slot.checked_revision = unchanged.then_some(atlas.content_revision);
        }
    }
    let uploads = telemetry.snapshot();
    // The render thread acknowledges a revision only after the entire budgeted
    // upload queue has been issued. This is a dependency, not a timed delay.
    let ready = !atlas.has_pending_uploads() && uploads.submitted_metadata_revision == atlas.content_revision;
    if ready {
        for slot in cache.slots.iter_mut().flatten() {
            if slot.checked_revision != Some(atlas.content_revision) {
                let (resident, rebake) = resident_state(&atlas, slot.chunk, &slot.raw,
                    &cache.available, Some(slot.cells.as_ref()));
                slot.resident = resident;
                slot.rebake = rebake;
                slot.checked_revision = Some(atlas.content_revision);
            }
        }
    }
    let rows = land.land_rows(map);
    let mut baked = Vec::new();
    for &chunk in &desired {
        let at = (chunk.y * dimensions.x + chunk.x) as usize;
        let limits = [values[at][0], values[at][1]];
        if limits[0] == u16::MAX { continue; }
        let existing = cache.slots.iter().position(|slot| slot.as_ref().is_some_and(|s| s.chunk == chunk));
        if existing.is_some_and(|id| cache.slots[id].as_ref().is_some_and(|s| s.limits == limits && !s.rebake)) { continue; }
        // Grime decisions use the same resident flags as the original shader.
        if !ready { continue; }
        if baked.len() >= BAKES_PER_FRAME { break; }
        let Some(raw) = raw_halo(plane, chunk, &rows) else { continue; };
        if !resident_matches(&atlas, chunk, &raw, &cache.available) { continue; }
        let cells = cell_flags_halo(&atlas, chunk);
        let Some(records) = build_stack_layer(chunk, map, &raw, params, &cache.available, &cells, limits) else { continue; };
        let slot = existing.or_else(|| cache.slots.iter().position(Option::is_none))
            .or_else(|| cache.slots.iter().position(|slot| slot.as_ref().is_some_and(|s| !desired.contains(&s.chunk))));
        let Some(slot) = slot else { continue; };
        if let Some(old) = &cache.slots[slot] { publish(values, dimensions, dirty, old.chunk, None, map); }
        cache.slots[slot] = Some(Slot { chunk, limits, raw, cells,
            checked_revision: Some(atlas.content_revision), resident: true, rebake: false });
        baked.push((slot, records));
    }
    if !baked.is_empty() {
        let size = Extent3d { width: WIDTH as u32, height: HEIGHT as u32, depth_or_array_layers: cache.slots.len() as u32 };
        // Touched only to resize: a bake alone leaves the image asset, and so its texture and view, unchanged.
        if images.get(&cache.image).expect("terrain stack cache image").texture_descriptor.size != size {
            let mut image = images.get_mut(&cache.image).expect("terrain stack cache image");
            // CC-only previews retain the tiny sentinel instead of allocating
            // a full cache that no fragment can use. The image holds no pixels
            // in the main world: the render world writes each baked layer
            // (`sys_render_upload`), and copies the layers baked before into
            // the larger texture the cache grows to.
            image.data = None;
            image.resize_in_place(size);
            // Resizing replaces the GPU texture/view. Rebind so a material
            // prepared before metadata settled cannot keep the tiny sentinel,
            // nor the smaller texture of a growth. Bakes between growths reuse
            // this texture and its view.
            if let Some(mut material) = materials.get_mut(&shared_material.0) {
                material.extension.ec_terrain_stacks = cache.image.clone();
            }
        }
        cache.uploads.extend(baked.into_iter()
            .map(|(slot, records)| StackUpload { slot: slot as u32, records: Arc::new(records) }));
    }
    for (id, slot) in cache.slots.iter_mut().enumerate() {
        let Some(slot) = slot else { continue; };
        let at = (slot.chunk.y * dimensions.x + slot.chunk.x) as usize;
        let limits_match = slot.limits == [values[at][0], values[at][1]];
        publish(values, dimensions, dirty, slot.chunk, (ready && slot.resident && limits_match).then_some(id), map);
    }
    bases.flush(&mut images);
}

/// The previous frame's bakes went to the render world in its Extract, before this frame's `First`.
pub(crate) fn sys_clear_uploads(bases: Option<ResMut<EcTerrainBases>>) {
    if let Some(mut bases) = bases.filter(|bases| !bases.cache.uploads.is_empty()) { bases.cache.uploads.clear(); }
}

/// The bakes waiting for the render world to write them, and the texture they are for.
#[derive(Resource, Default)]
pub(crate) struct RenderStackUploads {
    image: Option<AssetId<Image>>,
    pending: Vec<StackUpload>,
}

pub(crate) fn sys_extract_uploads(bases: Extract<Option<Res<EcTerrainBases>>>, mut uploads: ResMut<RenderStackUploads>) {
    let Some(bases) = bases.as_ref() else { return; };
    let image = bases.cache.image.id();
    if uploads.image != Some(image) {
        // A new cache's texture: the bakes still waiting were for the one it replaced.
        uploads.pending.clear();
        uploads.image = Some(image);
    }
    uploads.pending.extend(bases.cache.uploads.iter().cloned());
}

/// Writes each baked slot into its layer of the cache texture, once the texture is prepared for this frame.
pub(crate) fn sys_render_upload(mut uploads: ResMut<RenderStackUploads>, gpu_images: Res<RenderAssets<GpuImage>>,
    render_queue: Res<RenderQueue>) {
    if uploads.pending.is_empty() { return; }
    let Some(gpu_image) = uploads.image.and_then(|image| gpu_images.get(image)) else { return; };
    let size = gpu_image.texture_descriptor.size;
    // Asset preparation may lag extraction: the bakes wait, in order, for the texture grown to hold their slots.
    if size.width != WIDTH as u32 || uploads.pending.iter().any(|upload| upload.slot >= size.depth_or_array_layers) {
        return;
    }
    for upload in uploads.pending.drain(..) {
        render_queue.write_texture(
            TexelCopyTextureInfo { texture: &gpu_image.texture, mip_level: 0,
                origin: Origin3d { x: 0, y: 0, z: upload.slot }, aspect: TextureAspect::All },
            bytemuck::cast_slice(upload.records.as_slice()),
            TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(WIDTH as u32 * TEXEL_BYTES),
                rows_per_image: Some(HEIGHT as u32) },
            Extent3d { width: WIDTH as u32, height: HEIGHT as u32, depth_or_array_layers: 1 },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::assets::tile_atlas::{AtlasParams, Rg16u};

    /// A view straight down on the ground around `center` (tiles), `half` tiles from its centre to its edges.
    fn top_down(center: Vec2, half: Vec2) -> impl Fn(Vec3) -> Option<Vec3> {
        move |point: Vec3| Some(((point.xz() - center) / half).extend(0.5))
    }

    #[test]
    fn desired_chunks_are_those_the_view_shows_nearest_first_then_their_neighbours() {
        const DIMENSIONS: UVec2 = UVec2::new(224, 128);
        const LEVELS: [f32; 2] = [0.0, 0.0];
        // Tiles 60..140 by 80..120: chunks 1..=4 by 2..=3.
        let project = top_down(Vec2::new(100.0, 100.0), Vec2::new(40.0, 20.0));
        let (desired, shown) = desired_chunks(&project, Vec2::new(800.0, 400.0), LEVELS, IVec2::new(3, 3), DIMENSIONS);
        assert_eq!(shown, 8);
        let mut first: Vec<_> = desired[..shown].to_vec();
        first.sort_by_key(|chunk| (chunk.y, chunk.x));
        assert_eq!(first, (2..=3).flat_map(|y| (1..=4).map(move |x| UVec2::new(x, y))).collect::<Vec<_>>());
        // The view's centre (100, 100) is in chunk (3, 3), its nearest.
        assert_eq!(desired[0], UVec2::new(3, 3));
        // Then the ring around them, 0..=5 by 1..=4.
        assert_eq!(desired.len(), 24);
        assert!(desired[shown..].iter().all(|chunk| chunk.x <= 5 && (1..=4).contains(&chunk.y)));
        // A view of the whole map shows more chunks than the cache holds: the nearest are kept.
        let project = top_down(Vec2::new(3584.0, 2048.0), Vec2::new(4096.0, 2048.0));
        let (desired, shown) = desired_chunks(&project, Vec2::new(800.0, 400.0), LEVELS, IVec2::new(112, 64), DIMENSIONS);
        assert!(shown >= MAX_SLOTS);
        assert_eq!(desired.len(), MAX_SLOTS);
        assert!(desired.iter().all(|chunk| chunk.as_ivec2().distance_squared(IVec2::new(112, 64)) <= 64));
    }

    #[test]
    fn residency_requires_matching_ec_halo_and_rejects_eviction_and_source_changes() {
        let mut atlas = TileAtlas::new(AtlasParams {
            page_texels: UVec2::splat(128), tiles_per_page: UVec2::splat(128),
            max_layers: 1, world_pages_x: 2, ..Default::default()
        }, 1);
        let (layer, _) = atlas.ensure_layer_for_page(IVec2::ZERO);
        let raw = [2; HALO * HALO];
        let mut available = vec![false; 3];
        available[2] = true;
        assert!(!resident_matches(&atlas, UVec2::ONE, &raw, &available));
        let data = vec![Rg16u::pack(2, 0, 2, false, 0); 128 * 128];
        atlas.enqueue_rg16u_block(layer, UVec2::ZERO, UVec2::splat(128), &data);
        assert!(resident_matches(&atlas, UVec2::ONE, &raw, &available));
        let cells = cell_flags_halo(&atlas, UVec2::ONE);
        assert_eq!(resident_state(&atlas, UVec2::ONE, &raw, &available, Some(&cells)), (true, false));
        // Liquid, and never blending (a black cave exit frame on the player's cave's mouth, flags 2) need a new bake.
        for (wet, flags) in [(true, 0), (false, 4), (false, 2)] {
            atlas.enqueue_rg16u_block(layer, UVec2::splat(31), UVec2::ONE, &[Rg16u::pack(2, 0, 2, wet, flags)]);
            assert_eq!(resident_state(&atlas, UVec2::ONE, &raw, &available, Some(&cells)), (false, true));
        }
        atlas.enqueue_rg16u_block(layer, UVec2::splat(31), UVec2::ONE, &[Rg16u::pack(2, 5, 2, false, 1)]);
        assert_eq!(resident_state(&atlas, UVec2::ONE, &raw, &available, Some(&cells)), (true, false));
        // Checking just the current cell would overlook an unsettled neighbor.
        let revision = atlas.content_revision;
        atlas.enqueue_rg16u_block(layer, UVec2::splat(31), UVec2::ONE, &[Rg16u::pack(1, 0, 2, false, 0)]);
        assert!(!resident_matches(&atlas, UVec2::ONE, &raw, &available));
        // Cell (31, 31) is in the halo of chunk (1, 1), and of chunk (0, 0), but not of chunk (2, 2), whose halo starts at 63.
        assert!(halo_changed_after(&atlas, revision, UVec2::ONE));
        assert!(halo_changed_after(&atlas, revision, UVec2::ZERO));
        assert!(!halo_changed_after(&atlas, revision, UVec2::splat(2)));
        assert!(!halo_changed_after(&atlas, atlas.content_revision, UVec2::ONE));
        atlas.enqueue_rg16u_block(layer, UVec2::splat(31), UVec2::ONE, &[data[0]]);
        assert!(resident_matches(&atlas, UVec2::ONE, &raw, &available));
        // A CC payload with the same number is not an EC source match.
        atlas.enqueue_rg16u_block(layer, UVec2::splat(31), UVec2::ONE, &[Rg16u::pack(2, 0, 0, false, 0)]);
        assert!(!resident_matches(&atlas, UVec2::ONE, &raw, &available));
        atlas.ensure_layer_for_page(IVec2::X);
        assert!(!resident_matches(&atlas, UVec2::ONE, &raw, &available));
    }
}
