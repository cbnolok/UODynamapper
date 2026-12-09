//! A budgeted cache of the native chunks the view shows, published only after metadata uploads settle: a chunk's stacks
//! fill pages of the cache texture, whose array layers grow with the view up to the graphics settings' budget and
//! shrink back once it needs fewer.
use super::{build_stack_pages, page_origin, place_pages, CELL_LIQUID, CELL_NEVER_BLENDS, HALO, LAYER_SIDE, PAGE_SIDE,
    PAGE_TEXELS, PAGES_PER_LAYER, SIDE};
use super::super::EcTerrainBases;
use crate::console_logger::{self, LogAbout, LogSev};
use crate::render::assets::land::{cache::LandTextureCache, routing::LandRowMap};
use crate::world::maps::MapPlane;
use crate::content::MapPlanesRes;
use crate::world::player::Player;
use crate::render::{assets::tile_atlas::{AtlasCells, LandUploadTelemetry, Rg16u, TileAtlas, LAND_SOURCE_EC_ATLAS,
    TERRAIN_SHADER_FLAG_NEVER_BLENDS, TERRAIN_SHADER_FLAG_REVIEWED_LIQUID}};
use crate::world::coords::scale_uo_z_to_bevy_units;
use bevy::{asset::RenderAssetUsages, prelude::*, render::{Extract, render_asset::RenderAssets,
    renderer::{RenderDevice, RenderQueue}, render_resource::{Extent3d, Origin3d, TexelCopyBufferLayout,
        TexelCopyTextureInfo, TextureAspect, TextureDimension, TextureFormat, TextureViewDescriptor,
        TextureViewDimension}, texture::GpuImage}};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::{sync::Arc, time::Duration};
use uocf::classic::map::MapBlockRelPos;

/// A stack texel's bytes (RGBA32Uint).
const TEXEL_BYTES: u32 = 16;
const BYTES_PER_MIB: u32 = 1 << 20;
/// The budget's unit, an array layer of the cache texture: LAYER_SIDE x LAYER_SIDE texels (16 MiB), PAGES_PER_LAYER
/// chunks' pages.
pub(crate) const LAYER_MIB: u32 = LAYER_SIDE * LAYER_SIDE * TEXEL_BYTES / BYTES_PER_MIB;
/// The most layers the cache grows to, whatever its budget (4080 MiB): the bases' page word (RGBA16Uint, coverage.rs
/// `EcTerrainBases`) holds a page below its unpublished value, u16::MAX.
pub(crate) const MAX_LAYERS: u32 = u16::MAX as u32 / PAGES_PER_LAYER;
/// The bundled budget (settings/graphics.toml `ec_terrain_cache_mib`): 16 layers, 4096 pages for the chunks nearest the
/// view's centre, one each, or up to five where their corners blend many materials. A 3840 x 2160 view shows 3255
/// chunks at zoom 19, a 1900 x 1000 one 795.
pub(crate) const DEFAULT_BUDGET_MIB: u32 = 256;
const BAKES_PER_FRAME: usize = 2;
/// How long the view must need fewer layers than the cache holds before the others go (`StackCache::fit`): the chunks it
/// still wants in them are baked again in the layers that stay meanwhile.
const SHRINK_HOLD: Duration = Duration::from_secs(5);
/// Beyond this zoom (`RenderZoom`) every EC land fragment draws its own material alone and none reads the cache
/// (land/coverage.wesl `EC_STACK_MAX_ZOOM`): nothing is baked or checked, and no page is published.
pub(crate) const EC_STACK_MAX_ZOOM: f32 = 20.0;
/// The view in normalized device coordinates.
const VIEW_NDC: Rect = Rect { min: Vec2::NEG_ONE, max: Vec2::ONE };

/// The cache texture's most layers under a budget of `budget_mib`: at least one, at most MAX_LAYERS and the device's.
pub(crate) fn budget_layers(budget_mib: u32, device_layers: u32) -> u32 {
    (budget_mib / LAYER_MIB).min(MAX_LAYERS).min(device_layers).max(1)
}

/// A bake's pages, written by the render world into their squares of the cache texture, together.
#[derive(Clone)]
pub(crate) struct StackUpload {
    pages: Vec<u32>,
    records: Arc<Vec<[u32; 4]>>,
}

/// A chunk the cache baked.
struct Entry {
    limits: [u16; 2],
    raw: Box<[u16; HALO * HALO]>,
    cells: Box<[u8; HALO * HALO]>,
    resident: bool,
    rebake: bool,
    /// Its pages, the first the one the bases name; none when the budget had too few for them: the shader rebuilds its
    /// stacks, and it is baked again once the view's chunks change, or its limits or its cells' flags.
    pages: Vec<u32>,
}

/// The pages beyond the first of a chunk's.
fn spill(pages: &[u32]) -> usize {
    pages.len().saturating_sub(1)
}

/// What the chunks to cache were last listed for: they are listed again only when it changes.
#[derive(PartialEq)]
struct ViewKey {
    world_from_view: Mat4,
    clip_from_view: Mat4,
    viewport: Rect,
    levels: [f32; 2],
    dimensions: UVec2,
    capacity: usize,
}

pub(crate) struct StackCache {
    pub image: Handle<Image>,
    available: Vec<bool>,
    /// The chunks baked. Their pages' bookkeeping: each page's chunk (none for a free one), as many as the texture's
    /// layers hold once this frame's bakes are written; the free pages; and the pages of chunks the view doesn't want,
    /// evicted, a chunk's together, for new ones. Bakes take the lowest, so the chunks fill the low layers and the top
    /// ones can go.
    entries: HashMap<UVec2, Entry>,
    pages: Vec<Option<UVec2>>,
    free: BTreeSet<u32>,
    evictable: BTreeSet<u32>,
    /// The texture's layers once this frame's bakes are written, and those of its image (none for the 1 x 1
    /// sentinel), which follows at the end of the frame (`sync_texture`).
    layers: u32,
    texture_layers: u32,
    /// The chunks to cache, nearest the view's centre first, as a set, and what they were listed for.
    desired: Vec<UVec2>,
    wanted: HashSet<UVec2>,
    view: Option<ViewKey>,
    /// The pages beyond their first the chunks the view wants take: with one for each of them, the pages it needs.
    spill: usize,
    /// The entries to check against the atlas before they are published again, and those whose publication may have
    /// changed.
    unchecked: HashSet<UVec2>,
    touched: Vec<UVec2>,
    /// Whether a pass over the desired chunks may find one to bake: cleared after a pass that left none but those an
    /// event brings back (new limits, an atlas change, the metadata settling).
    scan: bool,
    /// Whether the entries were last published with the metadata settled, and whether the view went beyond
    /// EC_STACK_MAX_ZOOM, where none is.
    ready: bool,
    suspended: bool,
    /// When the view began to need fewer layers than the texture holds.
    fewer_since: Option<Duration>,
    atlas_revision: u64,
    /// This frame's bakes, cleared in `First` once Extract has taken the previous frame's.
    uploads: Vec<StackUpload>,
}

impl StackCache {
    /// `available`: per land id, whether the land page atlas draws it from an EC-layout package.
    pub fn new(images: &mut Assets<Image>, available: Vec<bool>) -> Self {
        let mut image = Image::new(
            Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            TextureDimension::D2, vec![0; TEXEL_BYTES as usize], TextureFormat::Rgba32Uint,
            RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
        );
        image.texture_view_descriptor = Some(TextureViewDescriptor {
            dimension: Some(TextureViewDimension::D2Array), ..Default::default()
        });
        Self { image: images.add(image), available, entries: HashMap::new(), pages: Vec::new(), free: BTreeSet::new(),
            evictable: BTreeSet::new(), layers: 0, texture_layers: 0, desired: Vec::new(), wanted: HashSet::new(),
            view: None, spill: 0, unchecked: HashSet::new(), touched: Vec::new(), scan: true, ready: false, suspended: false,
            fewer_since: None, atlas_revision: u64::MAX, uploads: Vec::new() }
    }

    /// Takes the payload availability of another land source and drops every cached stack.
    pub fn set_available(&mut self, available: Vec<bool>) {
        self.available = available;
        self.clear();
    }

    /// Drops every cached stack; the texture keeps its layers, all free.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.pages.fill(None);
        self.free = (0..self.layers * PAGES_PER_LAYER).collect();
        self.evictable.clear();
        self.desired.clear();
        self.wanted.clear();
        self.view = None;
        self.spill = 0;
        self.unchecked.clear();
        self.touched.clear();
        self.scan = true;
        self.atlas_revision = u64::MAX;
    }

    /// `chunk`'s limits changed (`EcTerrainBases::set`), unpublishing it: a chunk the view wants is baked again, and one
    /// baked with them is published again.
    pub fn limits_changed(&mut self, chunk: UVec2) {
        self.scan = true;
        if self.entries.contains_key(&chunk) { self.touched.push(chunk); }
    }

    /// The texture's layers, the chunks in its pages and the pages they take, and the chunks the budget had too few
    /// pages for.
    pub fn usage(&self) -> (u32, usize, usize, usize) {
        let overflowed = self.entries.values().filter(|entry| entry.pages.is_empty()).count();
        (self.layers, self.entries.len() - overflowed, self.pages.len() - self.free.len(), overflowed)
    }

    /// Takes the chunks to cache: those it no longer wants make their pages evictable, and those it wants again keep
    /// theirs. The chunks the budget had too few pages for are baked again.
    fn set_desired(&mut self, desired: Vec<UVec2>) {
        let wanted: HashSet<UVec2> = desired.iter().copied().collect();
        for chunk in self.wanted.difference(&wanted) {
            let Some(entry) = self.entries.get(chunk) else { continue; };
            self.evictable.extend(&entry.pages);
            self.spill -= spill(&entry.pages);
        }
        for chunk in wanted.difference(&self.wanted) {
            let Some(entry) = self.entries.get(chunk) else { continue; };
            for page in &entry.pages { self.evictable.remove(page); }
            self.spill += spill(&entry.pages);
        }
        let StackCache { entries, unchecked, .. } = self;
        entries.retain(|chunk, entry| !entry.pages.is_empty() || { unchecked.remove(chunk); false });
        self.wanted = wanted;
        self.desired = desired;
        self.scan = true;
    }

    /// Drops the chunk of `page`, whose pages are free then.
    fn evict(&mut self, page: u32, published: &mut Published) {
        let Some(chunk) = self.pages[page as usize] else { return; };
        self.release(chunk);
        self.entries.remove(&chunk);
        self.unchecked.remove(&chunk);
        published.set(chunk, None);
    }

    /// Frees `chunk`'s pages; its entry stays, with none.
    fn release(&mut self, chunk: UVec2) {
        let Some(entry) = self.entries.get_mut(&chunk) else { return; };
        if self.wanted.contains(&chunk) { self.spill -= spill(&entry.pages); }
        for page in entry.pages.drain(..) {
            self.pages[page as usize] = None;
            self.evictable.remove(&page);
            self.free.insert(page);
        }
    }

    /// `count` pages for a bake, lowest first: in the texture's first `layers` layers, grown to at once, else in the
    /// budget's, grown to a layer at a time. None, and none taken, when the budget's layers don't hold them.
    fn allocate(&mut self, count: usize, layers: u32, budget: u32, published: &mut Published) -> Option<Vec<u32>> {
        let mut pages = Vec::with_capacity(count);
        while pages.len() < count && self.take(layers, layers, &mut pages, published) {}
        while pages.len() < count && self.take(budget, self.layers + 1, &mut pages, published) {}
        if pages.len() < count {
            self.free.extend(pages);
            return None;
        }
        Some(pages)
    }

    /// Takes a page in the texture's first `layers` layers, or makes one free there: a free page, else one whose chunk
    /// the view doesn't want, evicted, else the texture grows to `grown` layers. False when none is left.
    fn take(&mut self, layers: u32, grown: u32, pages: &mut Vec<u32>, published: &mut Published) -> bool {
        let limit = layers * PAGES_PER_LAYER;
        if let Some(page) = self.free.range(..limit).next().copied() {
            self.free.remove(&page);
            pages.push(page);
        } else if let Some(page) = self.evictable.range(..limit).next().copied() {
            self.evict(page, published);
        } else if self.layers < layers {
            self.free.extend(self.layers * PAGES_PER_LAYER..grown * PAGES_PER_LAYER);
            self.pages.resize((grown * PAGES_PER_LAYER) as usize, None);
            self.layers = grown;
        } else {
            return false;
        }
        true
    }

    /// Takes `chunk`'s new bake, freeing the pages of its previous one.
    fn insert(&mut self, chunk: UVec2, entry: Entry) {
        self.release(chunk);
        for &page in &entry.pages { self.pages[page as usize] = Some(chunk); }
        if self.wanted.contains(&chunk) { self.spill += spill(&entry.pages); }
        self.entries.insert(chunk, entry);
        self.unchecked.remove(&chunk);
        self.touched.push(chunk);
    }

    /// Fits the texture's layers to the `needed` (within `budget`): those beyond the budget go at once, those beyond the
    /// view's need once it has needed fewer for SHRINK_HOLD. Returns the layers this frame's bakes go in: during the
    /// hold the layers that stay, so the chunks the view wants in the others are baked again there.
    fn fit(&mut self, needed: u32, budget: u32, now: Duration, published: &mut Published) -> u32 {
        let needed = needed.clamp(1, budget);
        if self.layers > budget { self.shrink(budget, published); }
        if needed >= self.layers {
            self.fewer_since = None;
            return needed;
        }
        let since = *self.fewer_since.get_or_insert(now);
        if now.saturating_sub(since) >= SHRINK_HOLD {
            self.shrink(needed, published);
        } else {
            self.scan = true;
        }
        needed
    }

    /// Drops the texture's layers from `layers` on, and the chunks in them.
    fn shrink(&mut self, layers: u32, published: &mut Published) {
        let limit = layers * PAGES_PER_LAYER;
        for page in limit..self.layers * PAGES_PER_LAYER { self.evict(page, published); }
        self.pages.truncate(limit as usize);
        self.free.split_off(&limit);
        self.evictable.split_off(&limit);
        self.layers = layers;
        self.fewer_since = None;
        self.scan = true;
    }

    /// Whether `chunk` is published, and its first page: baked into pages with its current `limits`, resident, and the
    /// metadata settled.
    fn publication(&self, chunk: UVec2, limits: [u16; 2]) -> Option<u32> {
        self.entries.get(&chunk).filter(|entry| self.ready && !self.suspended && entry.resident && entry.limits == limits)
            .and_then(|entry| entry.pages.first().copied())
    }
}

/// The bases' published pages, written as the cache changes them.
struct Published<'a> {
    values: &'a mut [[u16; 4]],
    dimensions: UVec2,
    dirty: &'a mut bool,
    map: u32,
}

impl Published<'_> {
    fn limits(&self, chunk: UVec2) -> [u16; 2] {
        let value = self.values[(chunk.y * self.dimensions.x + chunk.x) as usize];
        [value[0], value[1]]
    }

    fn set(&mut self, chunk: UVec2, page: Option<u32>) {
        let value = &mut self.values[(chunk.y * self.dimensions.x + chunk.x) as usize];
        let next = [value[0], value[1], page.map_or(u16::MAX, |page| page as u16), self.map as u16];
        if *value != next { *value = next; *self.dirty = true; }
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

/// The chunks to cache, at most `capacity`: first those the view shows, nearest its centre first, then those next to
/// them, which it shows next when it moves. `center` is the chunk at the view's centre.
fn desired_chunks(project: &impl Fn(Vec3) -> Option<Vec3>, viewport: Vec2, levels: [f32; 2], center: IVec2,
    dimensions: UVec2, capacity: usize) -> Vec<UVec2> {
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
        if (ring > 0 && !near) || shown.len() >= capacity { break; }
    }
    shown.sort_by(|a, b| a.0.total_cmp(&b.0));
    next.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut desired: Vec<UVec2> = shown.into_iter().chain(next).map(|(_, chunk)| chunk).collect();
    desired.truncate(capacity);
    desired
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

/// The cells of `chunk`'s halo: from one cell before the chunk's first to one after its last, as `resident_state` reads
/// them.
fn halo_cells(chunk: UVec2) -> AtlasCells {
    let first = chunk * SIDE as u32;
    AtlasCells::new(first.saturating_sub(UVec2::ONE), first + UVec2::splat(SIDE as u32))
}

/// The chunks of a map of `dimensions` chunks whose halo holds some of `cells`.
fn chunks_reading(cells: AtlasCells, dimensions: UVec2) -> impl Iterator<Item = UVec2> {
    let side = SIDE as u32;
    let min = cells.min.saturating_sub(UVec2::ONE) / side;
    let max = ((cells.max + UVec2::ONE) / side).min(dimensions.saturating_sub(UVec2::ONE));
    (min.y..=max.y).flat_map(move |y| (min.x..=max.x).map(move |x| UVec2::new(x, y)))
        .filter(move |&chunk| halo_cells(chunk).intersects(&cells))
}

/// Marks the entries to check again since the atlas's `content_revision` was `previous`: those whose halo the atlas
/// changed cells of, or all when it no longer says which (`TileAtlas::changed_cells_after`).
fn mark_changed(cache: &mut StackCache, atlas: &TileAtlas, previous: u64, dimensions: UVec2) {
    let StackCache { entries, unchecked, .. } = cache;
    let Some(changed) = atlas.changed_cells_after(previous) else {
        unchecked.extend(entries.keys());
        return;
    };
    for cells in changed {
        let span = (cells.max / SIDE as u32 + UVec2::splat(2)).saturating_sub(cells.min / SIDE as u32);
        // A change wider than the entries are many checks the entries instead of its chunks.
        if span.x as usize * span.y as usize > entries.len() {
            unchecked.extend(entries.keys().filter(|&&chunk| halo_cells(chunk).intersects(&cells)));
        } else {
            unchecked.extend(chunks_reading(cells, dimensions).filter(|chunk| entries.contains_key(chunk)));
        }
    }
}

/// Resizes the cache's image to its layers, and binds the land material to the texture that replaces its own.
fn sync_texture(cache: &mut StackCache, images: &mut Assets<Image>,
    materials: &mut Assets<crate::render::terrain::mesh_material::LandCustomMeshMaterial>,
    shared_material: &crate::render::terrain::draw_mesh::SharedLandMaterial) {
    // Touched only to resize: a bake alone leaves the image asset, and so its texture and view, unchanged.
    if cache.layers == cache.texture_layers { return; }
    let mut image = images.get_mut(&cache.image).expect("terrain stack cache image");
    // CC-only previews retain the tiny sentinel instead of allocating
    // a full cache that no fragment can use. The image holds no pixels
    // in the main world: the render world writes each baked page
    // (`sys_render_upload`), and copies the layers that stay into the
    // texture the cache grows or shrinks to.
    image.data = None;
    image.resize_in_place(Extent3d { width: LAYER_SIDE, height: LAYER_SIDE, depth_or_array_layers: cache.layers });
    // Resizing replaces the GPU texture/view. Rebind so a material
    // prepared before metadata settled cannot keep the tiny sentinel,
    // nor the texture of a growth or a shrink. Bakes between them reuse
    // this texture and its view.
    if let Some(mut material) = materials.get_mut(&shared_material.0) {
        material.extension.ec_terrain_stacks = cache.image.clone();
    }
    console_logger::one(LogSev::Info, LogAbout::RenderWorldLand, &format!(
        "EC terrain stack cache: {} to {} layers ({} MiB)", cache.texture_layers, cache.layers, cache.layers * LAYER_MIB));
    cache.texture_layers = cache.layers;
}

pub(crate) fn sys_prepare(
    land: Res<LandTextureCache>, maps: Res<MapPlanesRes>, player: Query<&Player>,
    camera: Query<(&Camera, &GlobalTransform), With<crate::render::view::camera::PlayerCamera>>,
    render_zoom: Res<crate::render::view::camera::RenderZoom>,
    atlas: Res<TileAtlas>, telemetry: Res<LandUploadTelemetry>,
    settings: Res<crate::settings::Settings>, device: Res<RenderDevice>, time: Res<Time<Real>>,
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
    let budget = budget_layers(settings.graphics.ec_terrain_cache_mib, device.limits().max_texture_array_layers);
    let now = time.elapsed();
    let EcTerrainBases { cache, params, values, dirty, .. } = &mut *bases;
    let mut published = Published { values, dimensions, dirty, map };
    if render_zoom.0 > EC_STACK_MAX_ZOOM {
        // The pages stay, unpublished, until the view comes back in. Then the atlas's changes meanwhile are checked
        // as every frame's are before a page is published again, and the shader rebuilds the stacks of the chunks
        // that have none yet. Needing none, the cache shrinks to a layer after SHRINK_HOLD.
        if !cache.suspended {
            cache.suspended = true;
            for &chunk in cache.entries.keys() { published.set(chunk, None); }
        }
        cache.fit(0, budget, now, &mut published);
        sync_texture(cache, &mut images, &mut materials, &shared_material);
        bases.flush(&mut images);
        return;
    }
    let Ok((camera, transform)) = camera.single() else { return; };
    let Some(viewport) = camera.logical_viewport_rect() else { return; };
    let z_band = plane.z_band();
    let levels = [z_band.min, z_band.max].map(|z| scale_uo_z_to_bevy_units(f32::from(z)));
    let view = ViewKey { world_from_view: transform.to_matrix(), clip_from_view: camera.clip_from_view(), viewport,
        levels, dimensions, capacity: (budget * PAGES_PER_LAYER) as usize };
    if cache.view.as_ref() != Some(&view) {
        let Ok(ray) = camera.viewport_to_world(transform, viewport.center()) else { return; };
        if ray.direction.y.abs() <= 1e-6 { return; }
        let distance = -ray.origin.y / ray.direction.y;
        if distance < 0.0 { return; }
        let focus = ray.origin + ray.direction * distance;
        let center = IVec2::new((focus.x / SIDE as f32).floor() as i32, (focus.z / SIDE as f32).floor() as i32);
        let project = |point| camera.world_to_ndc(transform, point);
        cache.set_desired(desired_chunks(&project, viewport.size(), levels, center, dimensions, view.capacity));
        cache.view = Some(view);
    }
    let needed = (cache.desired.len() + cache.spill).div_ceil(PAGES_PER_LAYER as usize) as u32;
    let layers = cache.fit(needed, budget, now, &mut published);
    let limit = layers * PAGES_PER_LAYER;

    if cache.atlas_revision != atlas.content_revision {
        let previous = cache.atlas_revision;
        cache.atlas_revision = atlas.content_revision;
        cache.scan = true;
        // An entry checked at the previous revision stays checked unless the atlas changed cells of its halo since: a
        // far view holds many entries, and the atlas changes with every page it streams.
        mark_changed(cache, &atlas, previous, dimensions);
    }
    let uploads = telemetry.snapshot();
    // The render thread acknowledges a revision only after the entire budgeted
    // upload queue has been issued. This is a dependency, not a timed delay.
    let ready = !atlas.has_pending_uploads() && uploads.submitted_metadata_revision == atlas.content_revision;
    if ready {
        for chunk in std::mem::take(&mut cache.unchecked) {
            let Some(entry) = cache.entries.get_mut(&chunk) else { continue; };
            let (resident, rebake) = resident_state(&atlas, chunk, &entry.raw, &cache.available, Some(entry.cells.as_ref()));
            entry.resident = resident;
            entry.rebake = rebake;
            cache.scan |= rebake;
            cache.touched.push(chunk);
        }
    }
    // Grime decisions use the same resident flags as the original shader.
    if ready && cache.scan {
        let rows = land.land_rows(map);
        let mut baked = 0;
        let mut rescan = false;
        for index in 0..cache.desired.len() {
            let chunk = cache.desired[index];
            let limits = published.limits(chunk);
            if limits[0] == u16::MAX { continue; }
            // A chunk with a page in a layer the cache is about to drop is baked again below it.
            if cache.entries.get(&chunk).is_some_and(|entry| entry.limits == limits && !entry.rebake
                && entry.pages.iter().all(|&page| page < limit)) { continue; }
            if baked == BAKES_PER_FRAME {
                rescan = true;
                break;
            }
            let Some(raw) = raw_halo(plane, chunk, &rows) else {
                rescan = true;
                continue;
            };
            if !resident_matches(&atlas, chunk, &raw, &cache.available) { continue; }
            let cells = cell_flags_halo(&atlas, chunk);
            let Some(mut records) = build_stack_pages(chunk, map, &raw, params, &cache.available, &cells, limits) else {
                rescan = true;
                continue;
            };
            baked += 1;
            // Its previous bake's pages are free for this one.
            cache.release(chunk);
            let pages = cache.allocate(records.len() / PAGE_TEXELS, layers, budget, &mut published).unwrap_or_default();
            if !pages.is_empty() {
                place_pages(&mut records, &pages);
                cache.uploads.push(StackUpload { pages: pages.clone(), records: Arc::new(records) });
            }
            cache.insert(chunk, Entry { limits, raw, cells, resident: true, rebake: false, pages });
        }
        cache.scan = rescan;
    }
    sync_texture(cache, &mut images, &mut materials, &shared_material);
    if ready != cache.ready || cache.suspended {
        // The metadata settled or unsettled, or the view came back in: every entry's publication changes.
        cache.ready = ready;
        cache.suspended = false;
        cache.touched.clear();
        for &chunk in cache.entries.keys() { published.set(chunk, cache.publication(chunk, published.limits(chunk))); }
    } else {
        for chunk in std::mem::take(&mut cache.touched) {
            published.set(chunk, cache.publication(chunk, published.limits(chunk)));
        }
    }
    bases.flush(&mut images);
}

/// The previous frame's bakes went to the render world in its Extract, before this frame's `First`.
pub(crate) fn sys_clear_uploads(bases: Option<ResMut<EcTerrainBases>>) {
    if let Some(mut bases) = bases.filter(|bases| !bases.cache.uploads.is_empty()) { bases.cache.uploads.clear(); }
}

/// The bakes waiting for the render world to write them, the texture they are for, and its layers as the main world
/// last sized it.
#[derive(Resource, Default)]
pub(crate) struct RenderStackUploads {
    image: Option<AssetId<Image>>,
    layers: u32,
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
    uploads.layers = bases.cache.layers;
    uploads.pending.extend(bases.cache.uploads.iter().cloned());
}

/// Writes each bake's pages into their squares of the cache texture, once the texture is prepared with their layers.
pub(crate) fn sys_render_upload(mut uploads: ResMut<RenderStackUploads>, gpu_images: Res<RenderAssets<GpuImage>>,
    render_queue: Res<RenderQueue>) {
    if uploads.pending.is_empty() { return; }
    let Some(gpu_image) = uploads.image.and_then(|image| gpu_images.get(image)) else { return; };
    let size = gpu_image.texture_descriptor.size;
    let RenderStackUploads { layers, pending, .. } = &mut *uploads;
    // The bakes with a page in layers a shrink dropped go with them. Asset preparation may lag extraction: a bake waits
    // for the texture grown to hold its pages' layers, and those after it wait with it, so a page's bakes are written in
    // order and a chunk's pages together.
    let mut waiting = false;
    pending.retain(|upload| {
        let pages = upload.pages.iter().map(|&page| page_origin(page));
        if pages.clone().any(|(layer, _)| layer >= *layers) { return false; }
        waiting |= size.width != LAYER_SIDE || pages.clone().any(|(layer, _)| layer >= size.depth_or_array_layers);
        if waiting { return true; }
        for ((layer, origin), records) in pages.zip(upload.records.chunks(PAGE_TEXELS)) {
            render_queue.write_texture(
                TexelCopyTextureInfo { texture: &gpu_image.texture, mip_level: 0,
                    origin: Origin3d { x: origin.x, y: origin.y, z: layer }, aspect: TextureAspect::All },
                bytemuck::cast_slice(records),
                TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(PAGE_SIDE * TEXEL_BYTES),
                    rows_per_image: Some(PAGE_SIDE) },
                Extent3d { width: PAGE_SIDE, height: PAGE_SIDE, depth_or_array_layers: 1 },
            );
        }
        false
    });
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
        const CAPACITY: usize = 128;
        // Tiles 60..140 by 80..120: chunks 1..=4 by 2..=3.
        const SHOWN: usize = 8;
        let project = top_down(Vec2::new(100.0, 100.0), Vec2::new(40.0, 20.0));
        let desired = desired_chunks(&project, Vec2::new(800.0, 400.0), LEVELS, IVec2::new(3, 3), DIMENSIONS, CAPACITY);
        let mut first: Vec<_> = desired[..SHOWN].to_vec();
        first.sort_by_key(|chunk| (chunk.y, chunk.x));
        assert_eq!(first, (2..=3).flat_map(|y| (1..=4).map(move |x| UVec2::new(x, y))).collect::<Vec<_>>());
        // The view's centre (100, 100) is in chunk (3, 3), its nearest.
        assert_eq!(desired[0], UVec2::new(3, 3));
        // Then the ring around them, 0..=5 by 1..=4.
        assert_eq!(desired.len(), 24);
        assert!(desired[SHOWN..].iter().all(|chunk| chunk.x <= 5 && (1..=4).contains(&chunk.y)));
        // A view of the whole map shows more chunks than the cache holds: the nearest are kept.
        let project = top_down(Vec2::new(3584.0, 2048.0), Vec2::new(4096.0, 2048.0));
        let desired = desired_chunks(&project, Vec2::new(800.0, 400.0), LEVELS, IVec2::new(112, 64), DIMENSIONS, CAPACITY);
        assert_eq!(desired.len(), CAPACITY);
        assert!(desired.iter().all(|chunk| chunk.as_ivec2().distance_squared(IVec2::new(112, 64)) <= 64));
    }

    /// The budget takes whole layers, one at least, up to the bases' and the device's most.
    #[test]
    fn the_budget_takes_whole_layers_within_the_bases_and_the_device() {
        const DEVICE_LAYERS: u32 = 8192;
        assert_eq!(LAYER_MIB, 16);
        assert_eq!(budget_layers(DEFAULT_BUDGET_MIB, DEVICE_LAYERS), DEFAULT_BUDGET_MIB / LAYER_MIB);
        assert_eq!(budget_layers(LAYER_MIB + LAYER_MIB / 2, DEVICE_LAYERS), 1);
        assert_eq!(budget_layers(0, DEVICE_LAYERS), 1);
        assert_eq!(budget_layers(u32::MAX, DEVICE_LAYERS), MAX_LAYERS);
        assert_eq!(budget_layers(u32::MAX, 4), 4);
    }

    /// The pages of a cache of `layers` layers, all taken by the chunks (n, 0), n the page.
    fn filled(layers: u32) -> (StackCache, Vec<[u16; 4]>, UVec2) {
        let mut images = Assets::<Image>::default();
        let mut cache = StackCache::new(&mut images, Vec::new());
        let dimensions = UVec2::new(layers * PAGES_PER_LAYER, 1);
        let mut values = vec![[0, 0, u16::MAX, u16::MAX]; dimensions.x as usize];
        let mut dirty = false;
        let mut published = Published { values: &mut values, dimensions, dirty: &mut dirty, map: 0 };
        for index in 0..layers * PAGES_PER_LAYER {
            let pages = cache.allocate(1, layers, layers, &mut published).expect("a page");
            assert_eq!(pages, [index]);
            let chunk = UVec2::new(index, 0);
            cache.insert(chunk, Entry { limits: [0, 0], raw: Box::new([0; HALO * HALO]), cells: Box::new([0; HALO * HALO]),
                resident: true, rebake: false, pages });
            published.set(chunk, Some(index));
        }
        (cache, values, dimensions)
    }

    /// Bakes take the lowest free page, then evict the lowest page of a chunk the view doesn't want, then grow the
    /// texture to the layers allowed; the layers the view no longer needs go after SHRINK_HOLD, with their chunks.
    #[test]
    fn pages_fill_the_low_layers_and_the_top_ones_go_after_the_hold() {
        const LAYERS: u32 = 3;
        const BUDGET: u32 = 4;
        let (mut cache, mut values, dimensions) = filled(LAYERS);
        let mut dirty = false;
        let mut published = Published { values: &mut values, dimensions, dirty: &mut dirty, map: 0 };
        assert_eq!(cache.layers, LAYERS);
        // All wanted: a bake grows the texture.
        cache.set_desired((0..LAYERS * PAGES_PER_LAYER).map(|x| UVec2::new(x, 0)).collect());
        assert_eq!(cache.allocate(1, LAYERS, LAYERS, &mut published), None);
        assert_eq!(cache.allocate(1, LAYERS + 1, BUDGET, &mut published), Some(vec![LAYERS * PAGES_PER_LAYER]));
        assert_eq!(cache.layers, LAYERS + 1);
        // The view wants the chunks of the last layer and two of the first: the others' pages are evicted lowest first.
        let wanted = [3, 7].into_iter().chain((LAYERS - 1) * PAGES_PER_LAYER..LAYERS * PAGES_PER_LAYER);
        cache.set_desired(wanted.map(|x| UVec2::new(x, 0)).collect());
        assert_eq!(cache.allocate(1, 1, BUDGET, &mut published), Some(vec![0]));
        assert!(!cache.entries.contains_key(&UVec2::ZERO));
        assert_eq!(published.values[0][2], u16::MAX);
        assert_eq!(cache.allocate(1, 1, BUDGET, &mut published), Some(vec![1]));
        // The view needs one layer: the cache keeps its four for the hold, then drops three with their chunks.
        let start = Duration::from_secs(100);
        assert_eq!(cache.fit(1, BUDGET, start, &mut published), 1);
        assert_eq!(cache.layers, LAYERS + 1);
        assert_eq!(cache.fit(1, BUDGET, start + SHRINK_HOLD / 2, &mut published), 1);
        assert_eq!(cache.layers, LAYERS + 1);
        assert_eq!(cache.fit(1, BUDGET, start + SHRINK_HOLD, &mut published), 1);
        assert_eq!(cache.layers, 1);
        assert_eq!(cache.pages.len(), PAGES_PER_LAYER as usize);
        assert!(cache.free.iter().chain(&cache.evictable).all(|&page| page < PAGES_PER_LAYER));
        assert!(cache.entries.values().all(|entry| entry.pages.len() == 1 && entry.pages[0] < PAGES_PER_LAYER));
        let dropped = UVec2::new(PAGES_PER_LAYER, 0);
        assert!(!cache.entries.contains_key(&dropped));
        assert_eq!(published.values[dropped.x as usize][2], u16::MAX);
        // A budget below the layers drops them at once.
        let (mut cache, mut values, dimensions) = filled(LAYERS);
        let mut published = Published { values: &mut values, dimensions, dirty: &mut dirty, map: 0 };
        assert_eq!(cache.fit(LAYERS, 1, start, &mut published), 1);
        assert_eq!(cache.layers, 1);
        assert_eq!(cache.entries.len(), PAGES_PER_LAYER as usize);
    }

    /// A chunk takes the pages its bake fills, in the layers the view needs, else in the budget's, and they are evicted
    /// with it; those beyond its first count toward the layers the view needs while it wants the chunk. A bake the
    /// budget has too few pages for takes none, and is baked again once the view's chunks change.
    #[test]
    fn a_chunk_takes_its_pages_together() {
        const BUDGET: u32 = 2;
        const SPILLING: UVec2 = UVec2::new(5, 0);
        let all = || (0..PAGES_PER_LAYER).map(|x| UVec2::new(x, 0));
        let (mut cache, mut values, dimensions) = filled(1);
        let mut dirty = false;
        let mut published = Published { values: &mut values, dimensions, dirty: &mut dirty, map: 0 };
        cache.set_desired(all().collect());
        // Baked again into three pages: its own, then two of the layer the texture grows by within the budget.
        cache.release(SPILLING);
        let pages = cache.allocate(3, 1, BUDGET, &mut published).expect("three pages");
        assert_eq!(pages, [5, PAGES_PER_LAYER, PAGES_PER_LAYER + 1]);
        assert_eq!(cache.layers, 2);
        cache.insert(SPILLING, Entry { limits: [0, 0], raw: Box::new([0; HALO * HALO]), cells: Box::new([0; HALO * HALO]),
            resident: true, rebake: false, pages });
        assert_eq!(cache.spill, 2);
        assert_eq!(cache.usage(), (2, PAGES_PER_LAYER as usize, PAGES_PER_LAYER as usize + 2, 0));
        // Unwanted, its pages are evicted together for the next bake.
        cache.set_desired(all().filter(|&chunk| chunk != SPILLING).collect());
        assert_eq!(cache.spill, 0);
        assert_eq!(cache.allocate(1, 1, BUDGET, &mut published), Some(vec![5]));
        assert!(!cache.entries.contains_key(&SPILLING));
        assert!(cache.free.contains(&PAGES_PER_LAYER) && cache.free.contains(&(PAGES_PER_LAYER + 1)));
        // More pages than the budget has left, its second layer's: none taken.
        let free = cache.free.len();
        assert_eq!(free, PAGES_PER_LAYER as usize);
        assert_eq!(cache.allocate(free + 1, 1, BUDGET, &mut published), None);
        assert_eq!(cache.free.len(), free);
        cache.insert(SPILLING, Entry { limits: [0, 0], raw: Box::new([0; HALO * HALO]), cells: Box::new([0; HALO * HALO]),
            resident: true, rebake: false, pages: Vec::new() });
        assert_eq!(cache.usage().3, 1);
        cache.set_desired(all().collect());
        assert!(!cache.entries.contains_key(&SPILLING));
    }

    /// The chunks whose halo holds a changed cell are those `resident_state` reads it for.
    #[test]
    fn the_chunks_reading_a_cell_are_those_whose_halo_holds_it() {
        const DIMENSIONS: UVec2 = UVec2::new(6, 5);
        for cells in [AtlasCells::new(UVec2::ZERO, UVec2::ZERO), AtlasCells::new(UVec2::splat(31), UVec2::splat(32)),
            AtlasCells::new(UVec2::new(63, 64), UVec2::new(95, 100)), AtlasCells::new(UVec2::splat(150), UVec2::splat(500))] {
            let mut found: Vec<_> = chunks_reading(cells, DIMENSIONS).collect();
            found.sort_by_key(|chunk| (chunk.y, chunk.x));
            let all: Vec<_> = (0..DIMENSIONS.y).flat_map(|y| (0..DIMENSIONS.x).map(move |x| UVec2::new(x, y)))
                .filter(|&chunk| halo_cells(chunk).intersects(&cells)).collect();
            assert_eq!(found, all, "{cells:?}");
        }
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
        let mut images = Assets::<Image>::default();
        let mut cache = StackCache::new(&mut images, available.clone());
        for chunk in [UVec2::ZERO, UVec2::ONE, UVec2::splat(2)] {
            cache.insert(chunk, Entry { limits: [0, 0], raw: Box::new(raw), cells: cells.clone(), resident: true,
                rebake: false, pages: Vec::new() });
        }
        mark_changed(&mut cache, &atlas, revision, UVec2::splat(4));
        assert_eq!(cache.unchecked, HashSet::from([UVec2::ZERO, UVec2::ONE]));
        cache.unchecked.clear();
        mark_changed(&mut cache, &atlas, atlas.content_revision, UVec2::splat(4));
        assert!(cache.unchecked.is_empty());
        atlas.enqueue_rg16u_block(layer, UVec2::splat(31), UVec2::ONE, &[data[0]]);
        assert!(resident_matches(&atlas, UVec2::ONE, &raw, &available));
        // A CC payload with the same number is not an EC source match.
        atlas.enqueue_rg16u_block(layer, UVec2::splat(31), UVec2::ONE, &[Rg16u::pack(2, 0, 0, false, 0)]);
        assert!(!resident_matches(&atlas, UVec2::ONE, &raw, &available));
        atlas.ensure_layer_for_page(IVec2::X);
        assert!(!resident_matches(&atlas, UVec2::ONE, &raw, &available));
    }
}
