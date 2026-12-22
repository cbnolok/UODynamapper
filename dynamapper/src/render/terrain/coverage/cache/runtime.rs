//! A budgeted cache of the native chunks the view shows, each published while the atlas holds the cells it was baked
//! from: a chunk's stacks fill pages of the cache texture, whose array layers grow with the view up to the graphics
//! settings' budget and shrink back once it needs fewer. The render world bakes them (bake.rs), once the atlas holds
//! their chunk's halo.
use super::{LAYER_SIDE, MAX_CHUNK_PAGES, PAGES_PER_LAYER, SIDE};
use super::bake::{BakeBatch, BakeChannel, BakeJob, BakeReport, RenderStackBakes};
use super::super::EcTerrainBases;
use crate::console_logger::{self, LogAbout, LogSev};
use crate::render::assets::land::cache::LandTextureCache;
use crate::content::MapPlanesRes;
use crate::world::player::Player;
use crate::render::{assets::tile_atlas::{AtlasCells, LandUploadTelemetry, TileAtlas},
    terrain::MAP_STORAGE_BLOCK_TILE_DIM};
use crate::world::coords::scale_uo_z_to_bevy_units;
use bevy::{asset::RenderAssetUsages, prelude::*, render::{Extract, renderer::RenderDevice,
    render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages, TextureViewDescriptor,
        TextureViewDimension}}};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::{sync::Arc, time::Duration};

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
#[cfg(test)]
pub(crate) const DEFAULT_BUDGET_MIB: u32 = 256;
/// The bakes the cache asks the render world for in a frame (bake.rs). Sixteen take 0.4-0.5 ms of GPU and 0.6-0.8 ms
/// of this system (about 40 µs a chunk, reading and checking its halo), and bake a 1900 x 1000 view's 470 chunks at
/// zoom 12 in 30 frames; 32 save little time for twice the frame's cost (docs/agent_notes/ec_terrain_stack_cache.md).
const BAKES_PER_FRAME: usize = 16;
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

/// A chunk the cache baked, or asked the render world to bake.
struct Entry {
    limits: [u16; 2],
    /// The atlas's fingerprint of its halo when the cache asked for its bake (`TileAtlas::fingerprint`), and whether it
    /// still holds the halo so: checked again when the atlas changes cells of it, taken as changed if the view doesn't
    /// want it.
    halo: u64,
    current: bool,
    /// Its pages, the first the one the bases name; none when the budget had too few for them: the shader rebuilds its
    /// stacks, and it is baked again once the view's chunks change, or its limits or its halo.
    pages: Vec<u32>,
    /// The pages its stacks need, as its last bake that ran counted them; one until one did. A chunk is given as many,
    /// and once a bake reads back more (bake.rs `BakeReport::Needed`), the others are added and it is baked again;
    /// meanwhile the corners beyond its pages have none, and the shader rebuilds their stacks.
    needed: usize,
    /// Whether the budget had fewer pages than it needs: it is not grown again until the view's chunks change.
    short: bool,
    /// The sequence number of its last bake asked for, whether the render world has yet to report on it, and whether it
    /// ran.
    bake: u64,
    waiting: bool,
    ran: bool,
    /// Whether its pages hold a bake of its limits and its halo, which it is published with: set once one runs, and
    /// cleared when it takes new pages for them. A bake into more pages for the same ones lays out the first pages'
    /// stacks as they are, so it stays published meanwhile.
    valid: bool,
}

impl Entry {
    /// A chunk to bake with `limits` and the halo of fingerprint `halo` into `pages`, which hold none of its stacks yet.
    fn new(limits: [u16; 2], halo: u64, pages: Vec<u32>, needed: usize) -> Self {
        let short = pages.len() < needed;
        Self { limits, halo, current: true, pages, needed, short, bake: 0, waiting: false, ran: false, valid: false }
    }

    /// Whether it is to grow to the pages it needs: it has fewer, and the budget had them when it last grew.
    fn grows(&self) -> bool {
        self.pages.len() < self.needed && !self.short
    }

    /// Whether, kept with its limits and halo, it is to be baked again: none of its bakes is waiting, and it is to grow,
    /// or the render world dropped its last one.
    fn wants_bake(&self) -> bool {
        !self.waiting && !self.pages.is_empty() && (self.grows() || !self.ran)
    }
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
    /// event brings back (new limits, an atlas change, a block the atlas holds, the metadata settling).
    scan: bool,
    /// Whether the view went beyond EC_STACK_MAX_ZOOM, where no entry is published.
    suspended: bool,
    /// When the view began to need fewer layers than the texture holds, and the layers the last frame's bakes went in
    /// since.
    fewer_since: Option<(Duration, u32)>,
    /// The atlas's `content_revision` and `written_revision` the entries and the pass over the desired chunks follow.
    atlas_revision: u64,
    written_revision: u64,
    /// The last bake's sequence number, and the channel the bakes go to the render world by, and its reports on them
    /// come back (bake.rs).
    sequence: u64,
    channel: Arc<BakeChannel>,
}

impl StackCache {
    pub fn new(images: &mut Assets<Image>) -> Self {
        let mut image = Image::new(
            Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            TextureDimension::D2, vec![0; TEXEL_BYTES as usize], TextureFormat::Rgba32Uint,
            RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
        );
        // The bake writes it (bake.rs).
        image.texture_descriptor.usage |= TextureUsages::STORAGE_BINDING;
        image.texture_view_descriptor = Some(TextureViewDescriptor {
            dimension: Some(TextureViewDimension::D2Array), ..Default::default()
        });
        Self { image: images.add(image), entries: HashMap::new(), pages: Vec::new(), free: BTreeSet::new(),
            evictable: BTreeSet::new(), layers: 0, texture_layers: 0, desired: Vec::new(), wanted: HashSet::new(),
            view: None, spill: 0, unchecked: HashSet::new(), touched: Vec::new(), scan: true, suspended: false,
            fewer_since: None,
            atlas_revision: u64::MAX, written_revision: u64::MAX, sequence: 0, channel: Arc::default() }
    }

    /// Drops every cached stack; the texture keeps its layers, all free. The bakes the render world has yet to run go
    /// to pages free now, and are overwritten by those of the chunks that take them.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.channel.take_batch();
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
        self.written_revision = u64::MAX;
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
        let cached = self.entries.values().filter(|entry| !entry.pages.is_empty()).count();
        let short = self.entries.values().filter(|entry| entry.short).count();
        (self.layers, cached, self.pages.len() - self.free.len(), short)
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
        for entry in entries.values_mut() { entry.short = false; }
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
        self.release_from(chunk, 0);
    }

    /// Frees `chunk`'s pages from its `first` on.
    fn release_from(&mut self, chunk: UVec2, first: usize) {
        let Some(entry) = self.entries.get_mut(&chunk) else { return; };
        let wanted = self.wanted.contains(&chunk);
        if wanted { self.spill -= spill(&entry.pages); }
        for page in entry.pages.drain(first.min(entry.pages.len())..) {
            self.pages[page as usize] = None;
            self.evictable.remove(&page);
            self.free.insert(page);
        }
        if wanted { self.spill += spill(&entry.pages); }
    }

    /// Adds the pages `chunk` is to grow by (`Entry::grows`), if the budget has them; whether it is to be baked then:
    /// into all it needs, or into those it has after the render world dropped its last bake. Meanwhile it stays
    /// published with its last bake, whose headers name none of the pages added.
    fn grow(&mut self, chunk: UVec2, layers: u32, budget: u32, published: &mut Published) -> bool {
        let Some(entry) = self.entries.get(&chunk) else { return false; };
        if entry.grows() {
            match self.allocate(entry.needed - entry.pages.len(), layers, budget, published) {
                Some(pages) => self.extend(chunk, pages),
                None => if let Some(entry) = self.entries.get_mut(&chunk) { entry.short = true; },
            }
        }
        self.entries.get(&chunk).is_some_and(|entry| entry.pages.len() == entry.needed || !entry.ran)
    }

    /// Adds `pages` to `chunk`'s.
    fn extend(&mut self, chunk: UVec2, pages: Vec<u32>) {
        let Some(entry) = self.entries.get_mut(&chunk) else { return; };
        let wanted = self.wanted.contains(&chunk);
        if wanted { self.spill -= spill(&entry.pages); }
        for &page in &pages { self.pages[page as usize] = Some(chunk); }
        entry.pages.extend(pages);
        if wanted { self.spill += spill(&entry.pages); }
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

    /// Checks the entries whose halo the atlas changed cells of (`mark_changed`), within the map's `map_cells`: a chunk
    /// whose halo has the fingerprint it was baked from is published again (its pages dropped and written again as they
    /// were, or the atlas resized). One whose halo changed, or that the atlas no longer holds, stays unpublished until
    /// it is baked again, or the atlas holds it as it was again. So does, unread, one the view doesn't want: a teleport
    /// leaves every entry such, its halo gone from the atlas.
    fn check(&mut self, atlas: &TileAtlas, map_cells: UVec2) {
        for chunk in std::mem::take(&mut self.unchecked) {
            let Some(entry) = self.entries.get_mut(&chunk) else { continue; };
            entry.current = self.wanted.contains(&chunk)
                && atlas.fingerprint(halo_cells(chunk, map_cells)) == Some(entry.halo);
            self.scan |= !entry.current;
            self.touched.push(chunk);
        }
    }

    /// Asks the render world to bake `chunk` into its pages (bake.rs), with this frame's `batch`.
    fn request(&mut self, chunk: UVec2, map: u32, batch: &mut BakeBatch) {
        let Some(entry) = self.entries.get_mut(&chunk) else { return; };
        self.sequence += 1;
        entry.bake = self.sequence;
        entry.waiting = true;
        entry.ran = false;
        batch.push(BakeJob::new(chunk, map, entry.limits, &entry.pages), self.sequence);
    }

    /// Takes the render world's reports on the bakes (bake.rs `BakeReport`) about the entries' last ones: a bake that
    /// ran publishes its chunk, one dropped is asked for again, and the pages a chunk's stacks need are kept, those
    /// they don't need freed and those they need more added (`sys_prepare`).
    fn take_reports(&mut self) {
        for report in self.channel.take_reports() {
            let (BakeReport::Ran(sequence, chunk) | BakeReport::Dropped(sequence, chunk)
                | BakeReport::Needed(sequence, chunk, _)) = report;
            let Some(entry) = self.entries.get_mut(&chunk).filter(|entry| entry.bake == sequence) else { continue; };
            match report {
                BakeReport::Ran(..) => {
                    entry.waiting = false;
                    entry.ran = true;
                    entry.valid = true;
                    self.touched.push(chunk);
                }
                BakeReport::Dropped(..) => {
                    entry.waiting = false;
                    self.scan = true;
                }
                BakeReport::Needed(_, _, pages) => {
                    entry.needed = (pages as usize).clamp(1, MAX_CHUNK_PAGES);
                    // The pages beyond those it needs hold none of its layers: its headers, rewritten by this bake,
                    // name none of them.
                    if entry.needed < entry.pages.len() {
                        let needed = entry.needed;
                        self.release_from(chunk, needed);
                    } else if entry.needed > entry.pages.len() {
                        self.scan = true;
                    }
                }
            }
        }
    }

    /// Fits the texture's layers to the `needed` (within `budget`): those beyond the budget go at once, those beyond the
    /// view's need once it has needed fewer for SHRINK_HOLD. Returns the layers this frame's bakes go in: during the
    /// hold the layers that stay, so the chunks the view wants in the others are baked again there: a pass over them
    /// when the hold begins, and when the layers that stay drop again; not every frame of it.
    fn fit(&mut self, needed: u32, budget: u32, now: Duration, published: &mut Published) -> u32 {
        let needed = needed.clamp(1, budget);
        if self.layers > budget { self.shrink(budget, published); }
        if needed >= self.layers {
            self.fewer_since = None;
            return needed;
        }
        let (since, last) = self.fewer_since.unwrap_or((now, u32::MAX));
        if now.saturating_sub(since) >= SHRINK_HOLD {
            self.shrink(needed, published);
        } else {
            self.scan |= needed < last;
            self.fewer_since = Some((since, needed));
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

    /// Whether `chunk` is published, and its first page: baked into pages with its current `limits` from the halo the
    /// atlas holds. One the atlas changed cells of waits for its check; the others stay published while the metadata
    /// streams in.
    fn publication(&self, chunk: UVec2, limits: [u16; 2]) -> Option<u32> {
        if self.suspended || self.unchecked.contains(&chunk) { return None; }
        self.entries.get(&chunk).filter(|entry| entry.valid && entry.current && entry.limits == limits)
            .and_then(|entry| entry.pages.first().copied())
    }

    /// Writes the bases of the chunks whose publication may have changed.
    fn publish(&mut self, published: &mut Published) {
        for chunk in std::mem::take(&mut self.touched) {
            published.set(chunk, self.publication(chunk, published.limits(chunk)));
        }
    }

    /// A pass over the desired chunks, nearest the view's centre first, for this frame's bakes (`batch`, at most
    /// BAKES_PER_FRAME): those with limits and without a current bake of them in the texture's first `layers` layers,
    /// once the atlas holds their halo within the map's `map_cells` as the land writes it now (`TileAtlas::fingerprint`),
    /// and those kept that are to grow, or whose last bake the render world dropped. A chunk whose halo the atlas
    /// doesn't hold waits for the atlas's next written block or change, which scans again.
    fn request_bakes(&mut self, atlas: &TileAtlas, map_cells: UVec2, layers: u32, budget: u32,
        published: &mut Published, batch: &mut BakeBatch) {
        let limit = layers * PAGES_PER_LAYER;
        let mut rescan = false;
        for index in 0..self.desired.len() {
            let chunk = self.desired[index];
            let limits = published.limits(chunk);
            if limits[0] == u16::MAX { continue; }
            // A chunk with a page in a layer the cache is about to drop is baked again below it.
            let kept = self.entries.get(&chunk).filter(|entry| entry.limits == limits && entry.current
                && entry.pages.iter().all(|&page| page < limit));
            if let Some(entry) = kept {
                if !entry.wants_bake() { continue; }
                if batch.len() == BAKES_PER_FRAME {
                    rescan = true;
                    break;
                }
                if !self.grow(chunk, layers, budget, published) { continue; }
            } else {
                if batch.len() == BAKES_PER_FRAME {
                    rescan = true;
                    break;
                }
                let Some(halo) = atlas.fingerprint(halo_cells(chunk, map_cells)) else { continue; };
                // As many pages as its last bake needed, one for a new chunk, or one if the budget has too few.
                let needed = self.entries.get(&chunk).map_or(1, |entry| entry.needed);
                // Its previous bake's pages are free for this one.
                self.release(chunk);
                let pages = self.allocate(needed, layers, budget, published)
                    .or_else(|| (needed > 1).then(|| self.allocate(1, layers, budget, published)).flatten())
                    .unwrap_or_default();
                let empty = pages.is_empty();
                self.insert(chunk, Entry::new(limits, halo, pages, needed));
                if empty { continue; }
            }
            self.request(chunk, published.map, batch);
        }
        self.scan = rescan;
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

/// The cells of `chunk`'s halo, as the bake reads them (coverage_bake.wesl): from one cell before the chunk's first to
/// one after its last, within a map of `map_cells` cells. The land writes none beyond the map, where the bake reads
/// the atlas as the land draws it.
fn halo_cells(chunk: UVec2, map_cells: UVec2) -> AtlasCells {
    let first = chunk * SIDE as u32;
    AtlasCells::new(first.saturating_sub(UVec2::ONE),
        (first + UVec2::splat(SIDE as u32)).min(map_cells.saturating_sub(UVec2::ONE)))
}

/// The chunks of a map of `dimensions` chunks whose halo holds some of `cells`.
fn chunks_reading(cells: AtlasCells, dimensions: UVec2) -> impl Iterator<Item = UVec2> {
    let side = SIDE as u32;
    let min = cells.min.saturating_sub(UVec2::ONE) / side;
    let max = ((cells.max + UVec2::ONE) / side).min(dimensions.saturating_sub(UVec2::ONE));
    (min.y..=max.y).flat_map(move |y| (min.x..=max.x).map(move |x| UVec2::new(x, y)))
        .filter(move |&chunk| halo_cells(chunk, UVec2::MAX).intersects(&cells))
}

/// Marks the entries to check again since the atlas's `content_revision` was `previous`, unpublished until then: those
/// whose halo the atlas changed cells of, or all when it no longer says which (`TileAtlas::changed_cells_after`).
fn mark_changed(cache: &mut StackCache, atlas: &TileAtlas, previous: u64, dimensions: UVec2) {
    let StackCache { entries, unchecked, touched, .. } = cache;
    // One marked before is unpublished already.
    let mut mark = |chunk: UVec2| if unchecked.insert(chunk) { touched.push(chunk); };
    let Some(changed) = atlas.changed_cells_after(previous) else {
        entries.keys().copied().for_each(mark);
        return;
    };
    for cells in changed {
        let span = (cells.max / SIDE as u32 + UVec2::splat(2)).saturating_sub(cells.min / SIDE as u32);
        // A change wider than the entries are many checks the entries instead of its chunks.
        if span.x as usize * span.y as usize > entries.len() {
            entries.keys().copied().filter(|&chunk| halo_cells(chunk, UVec2::MAX).intersects(&cells))
                .for_each(&mut mark);
        } else {
            chunks_reading(cells, dimensions).filter(|chunk| entries.contains_key(chunk)).for_each(&mut mark);
        }
    }
}

/// The chunk whose ground, at height 0, the view's centre looks at; none when it looks level or up.
fn center_chunk(camera: &Camera, transform: &GlobalTransform, viewport: Rect) -> Option<IVec2> {
    let ray = camera.viewport_to_world(transform, viewport.center()).ok()?;
    if ray.direction.y.abs() <= 1e-6 { return None; }
    let distance = -ray.origin.y / ray.direction.y;
    if distance < 0.0 { return None; }
    let focus = ray.origin + ray.direction * distance;
    Some(IVec2::new((focus.x / SIDE as f32).floor() as i32, (focus.z / SIDE as f32).floor() as i32))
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
    // in the main world: the render world bakes each chunk's pages
    // (bake.rs), and copies the layers that stay into the texture the
    // cache grows or shrinks to (`Image::copy_on_resize`), before the
    // frame's bakes.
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
    let EcTerrainBases { cache, values, dirty, .. } = &mut *bases;
    let mut published = Published { values, dimensions, dirty, map };
    cache.take_reports();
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
    // While its centre looks past the ground, a free camera's view keeps the chunks listed last: the land below streams
    // and draws on, and their pages must follow it.
    if cache.view.as_ref() != Some(&view) && let Some(center) = center_chunk(camera, transform, viewport) {
        let project = |point| camera.world_to_ndc(transform, point);
        cache.set_desired(desired_chunks(&project, viewport.size(), levels, center, dimensions, view.capacity));
        cache.view = Some(view);
    }
    let needed = (cache.desired.len() + cache.spill).div_ceil(PAGES_PER_LAYER as usize) as u32;
    let layers = cache.fit(needed, budget, now, &mut published);

    if cache.atlas_revision != atlas.content_revision {
        let previous = cache.atlas_revision;
        cache.atlas_revision = atlas.content_revision;
        cache.scan = true;
        // An entry stays checked, and published, unless the atlas changed cells of its halo since: a far view holds
        // many entries, and the atlas changes with every page it streams. The bases reach the GPU before those cells,
        // which are staged in the next frame's First.
        mark_changed(cache, &atlas, previous, dimensions);
    }
    if cache.written_revision != atlas.written_revision {
        // The atlas holds more blocks: a chunk waiting for its halo may be baked.
        cache.written_revision = atlas.written_revision;
        cache.scan = true;
    }
    let uploads = telemetry.snapshot();
    // The render thread acknowledges a revision only after the entire budgeted
    // upload queue has been issued. This is a dependency, not a timed delay.
    let ready = !atlas.has_pending_uploads() && uploads.submitted_metadata_revision == atlas.content_revision;
    let map_cells = UVec2::new(plane.size_blocks.width, plane.size_blocks.height) * MAP_STORAGE_BLOCK_TILE_DIM;
    if ready { cache.check(&atlas, map_cells); }
    // The bakes read the atlas as the land draws it: with the metadata settled, as on the GPU now.
    let textures = materials.get(&shared_material.0)
        .map(|material| [material.extension.tile_meta_atlas.id(), material.extension.land_page_lookup.id()]);
    if let Some(textures) = textures.filter(|_| ready && cache.scan && cache.channel.pipeline_ready()) {
        let mut batch = BakeBatch::new(atlas.content_revision, atlas.params, textures);
        cache.request_bakes(&atlas, map_cells, layers, budget, &mut published, &mut batch);
        if !batch.is_empty() { cache.channel.send(batch); }
    }
    sync_texture(cache, &mut images, &mut materials, &shared_material);
    // The view came back in: every entry's publication may change.
    if std::mem::take(&mut cache.suspended) { cache.touched.extend(cache.entries.keys()); }
    cache.publish(&mut published);
    bases.flush(&mut images);
}

/// Takes this frame's bakes to the render world, unless the atlas changed since the cache asked for them: the render
/// world holds the atlas they were asked for until the next frame's Extract.
pub(crate) fn sys_extract_bakes(bases: Extract<Option<Res<EcTerrainBases>>>, atlas: Extract<Option<Res<TileAtlas>>>,
    mut bakes: ResMut<RenderStackBakes>) {
    let (Some(bases), Some(atlas)) = (bases.as_ref(), atlas.as_ref()) else { return; };
    let channel = &bases.cache.channel;
    if !bakes.channel.as_ref().is_some_and(|extracted| Arc::ptr_eq(extracted, channel)) {
        bakes.channel = Some(channel.clone());
    }
    bakes.stacks = Some(bases.cache.image.id());
    // Those the render world didn't run last frame wait no longer.
    if let Some(old) = bakes.batch.take() { channel.drop_batch(&old); }
    let Some(batch) = channel.take_batch() else { return; };
    if batch.atlas_revision == atlas.content_revision {
        bakes.batch = Some(batch);
    } else {
        channel.drop_batch(&batch);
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
        let mut cache = StackCache::new(&mut images);
        let dimensions = UVec2::new(layers * PAGES_PER_LAYER, 1);
        let mut values = vec![[0, 0, u16::MAX, u16::MAX]; dimensions.x as usize];
        let mut dirty = false;
        let mut published = Published { values: &mut values, dimensions, dirty: &mut dirty, map: 0 };
        for index in 0..layers * PAGES_PER_LAYER {
            let pages = cache.allocate(1, layers, layers, &mut published).expect("a page");
            assert_eq!(pages, [index]);
            let chunk = UVec2::new(index, 0);
            cache.insert(chunk, Entry::new([0, 0], 0, pages, 1));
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
        // The view needs one layer: the cache keeps its four for the hold, then drops three with their chunks. Its
        // chunks are scanned, to bake those in the layers going below them, when the hold begins and when the layers
        // that stay drop again.
        let start = Duration::from_secs(100);
        cache.scan = false;
        assert_eq!(cache.fit(2, BUDGET, start, &mut published), 2);
        assert!(std::mem::take(&mut cache.scan));
        assert_eq!(cache.fit(2, BUDGET, start + SHRINK_HOLD / 4, &mut published), 2);
        assert!(!cache.scan);
        assert_eq!(cache.fit(1, BUDGET, start + SHRINK_HOLD / 2, &mut published), 1);
        assert!(std::mem::take(&mut cache.scan));
        assert_eq!(cache.fit(1, BUDGET, start + SHRINK_HOLD * 3 / 4, &mut published), 1);
        assert!(!cache.scan);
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
        cache.insert(SPILLING, Entry::new([0, 0], 0, pages, 3));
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
        cache.insert(SPILLING, Entry::new([0, 0], 0, Vec::new(), 1));
        assert_eq!(cache.usage().3, 1);
        cache.set_desired(all().collect());
        assert!(!cache.entries.contains_key(&SPILLING));
    }

    /// The chunks whose halo holds a changed cell are those whose bake reads it.
    #[test]
    fn the_chunks_reading_a_cell_are_those_whose_halo_holds_it() {
        const DIMENSIONS: UVec2 = UVec2::new(6, 5);
        for cells in [AtlasCells::new(UVec2::ZERO, UVec2::ZERO), AtlasCells::new(UVec2::splat(31), UVec2::splat(32)),
            AtlasCells::new(UVec2::new(63, 64), UVec2::new(95, 100)), AtlasCells::new(UVec2::splat(150), UVec2::splat(500))] {
            let mut found: Vec<_> = chunks_reading(cells, DIMENSIONS).collect();
            found.sort_by_key(|chunk| (chunk.y, chunk.x));
            let all: Vec<_> = (0..DIMENSIONS.y).flat_map(|y| (0..DIMENSIONS.x).map(move |x| UVec2::new(x, y)))
                .filter(|&chunk| halo_cells(chunk, UVec2::MAX).intersects(&cells)).collect();
            assert_eq!(found, all, "{cells:?}");
        }
    }

    /// A batch for the tests' bakes.
    fn batch() -> BakeBatch {
        BakeBatch::new(0, AtlasParams::default(), [AssetId::default(); 2])
    }

    /// The render world's reports on a chunk's last bake: it is published once one ran, until its halo changes; the
    /// pages its stacks need beyond those it has are added while it stays published with the bake it has, and baked
    /// into; those it doesn't need are freed. A report on a bake before its last, or a dropped bake, changes nothing
    /// published, and a dropped one is asked for again.
    #[test]
    fn a_chunk_is_published_once_its_bake_ran_and_grows_to_the_pages_it_needs() {
        const CHUNK: UVec2 = UVec2::new(3, 0);
        const LIMITS: [u16; 2] = [0, 0];
        const BUDGET: u32 = 1;
        const NEEDED: u32 = 3;
        let mut images = Assets::<Image>::default();
        let mut cache = StackCache::new(&mut images);
        let dimensions = UVec2::new(PAGES_PER_LAYER, 1);
        let mut values = vec![[0, 0, u16::MAX, u16::MAX]; dimensions.x as usize];
        let mut dirty = false;
        let mut published = Published { values: &mut values, dimensions, dirty: &mut dirty, map: 0 };
        cache.set_desired(vec![CHUNK]);
        let pages = cache.allocate(1, BUDGET, BUDGET, &mut published).expect("a page");
        cache.insert(CHUNK, Entry::new(LIMITS, 0, pages, 1));
        let mut first = batch();
        cache.request(CHUNK, 0, &mut first);
        assert_eq!(first.len(), 1);
        assert!(!cache.entries[&CHUNK].wants_bake());
        assert_eq!(cache.publication(CHUNK, LIMITS), None);
        // Dropped, it is asked for again; then a report on the dropped bake changes nothing.
        let dropped = cache.entries[&CHUNK].bake;
        cache.channel.drop_batch(&first);
        cache.take_reports();
        assert!(cache.entries[&CHUNK].wants_bake());
        cache.request(CHUNK, 0, &mut batch());
        let sequence = cache.entries[&CHUNK].bake;
        cache.channel.report([BakeReport::Ran(dropped, CHUNK), BakeReport::Needed(dropped, CHUNK, NEEDED)]);
        cache.take_reports();
        assert_eq!(cache.publication(CHUNK, LIMITS), None);
        assert_eq!(cache.entries[&CHUNK].needed, 1);
        // It ran into its page, and its stacks need more: it stays published with the page it has while it grows.
        cache.channel.report([BakeReport::Ran(sequence, CHUNK), BakeReport::Needed(sequence, CHUNK, NEEDED)]);
        cache.take_reports();
        assert_eq!(cache.publication(CHUNK, LIMITS), Some(0));
        assert!(cache.entries[&CHUNK].wants_bake());
        assert!(cache.grow(CHUNK, BUDGET, BUDGET, &mut published));
        assert_eq!(cache.entries[&CHUNK].pages, [0, 1, 2]);
        assert_eq!(cache.spill, 2);
        cache.request(CHUNK, 0, &mut batch());
        assert_eq!(cache.publication(CHUNK, LIMITS), Some(0));
        // A bake that needs fewer frees its last pages.
        let sequence = cache.entries[&CHUNK].bake;
        cache.channel.report([BakeReport::Ran(sequence, CHUNK), BakeReport::Needed(sequence, CHUNK, NEEDED - 1)]);
        cache.take_reports();
        assert_eq!(cache.entries[&CHUNK].pages, [0, 1]);
        assert_eq!(cache.spill, 1);
        assert!(cache.free.contains(&2));
        assert!(!cache.entries[&CHUNK].wants_bake());
        // A changed halo unpublishes it.
        cache.entries.get_mut(&CHUNK).unwrap().current = false;
        assert_eq!(cache.publication(CHUNK, LIMITS), None);
    }

    /// The tests' map: one atlas page of PAGE x PAGE cells, MAP_CHUNKS chunks.
    const PAGE: u32 = 128;
    const MAP_CHUNKS: UVec2 = UVec2::new(PAGE / SIDE as u32, PAGE / SIDE as u32);
    const MAP_CELLS: UVec2 = UVec2::new(PAGE, PAGE);

    /// A land atlas of the map's page, its layer, a cache that wants `chunks`, and the map's published values.
    fn land(chunks: &[UVec2]) -> (TileAtlas, u32, StackCache, Vec<[u16; 4]>) {
        let mut atlas = TileAtlas::new(AtlasParams { page_texels: UVec2::splat(PAGE), tiles_per_page: UVec2::splat(PAGE),
            max_layers: 1, world_pages_x: 1, ..Default::default() }, 1);
        let (layer, _) = atlas.ensure_layer_for_page(IVec2::ZERO);
        let mut images = Assets::<Image>::default();
        let mut cache = StackCache::new(&mut images);
        cache.set_desired(chunks.to_vec());
        let values = vec![[0, 0, u16::MAX, u16::MAX]; MAP_CHUNKS.element_product() as usize];
        (atlas, layer, cache, values)
    }

    /// Writes the 8 x 8 cells from `origin` of the atlas's `layer` (draw_mesh.rs writes a map block at a time), each
    /// with the payload `payload`.
    fn write_block(atlas: &mut TileAtlas, layer: u32, origin: UVec2, payload: u16) {
        const BLOCK: u32 = MAP_STORAGE_BLOCK_TILE_DIM;
        let cells = vec![Rg16u::pack(payload, 0, 2, false, 0); (BLOCK * BLOCK) as usize];
        atlas.enqueue_rg16u_block(layer, origin, UVec2::splat(BLOCK), &cells);
    }

    /// The render world runs every bake the cache asked for, each needing one page.
    fn run_bakes(cache: &mut StackCache) {
        let reports: Vec<_> = cache.entries.iter().filter(|(_, entry)| entry.waiting)
            .flat_map(|(&chunk, entry)| [BakeReport::Ran(entry.bake, chunk), BakeReport::Needed(entry.bake, chunk, 1)])
            .collect();
        cache.channel.report(reports);
        cache.take_reports();
    }

    /// A chunk whose halo the atlas doesn't hold whole, as the land writes it now, is not baked, nor published, nor
    /// looked at again until the atlas holds another block; then it is baked and published. A halo past the map's
    /// edge is held within the map.
    #[test]
    fn a_chunk_whose_halo_the_atlas_does_not_hold_is_baked_once_it_does() {
        const BLOCK: u32 = MAP_STORAGE_BLOCK_TILE_DIM;
        const WAITING: UVec2 = UVec2::new(1, 1);
        const EDGE: UVec2 = UVec2::new(0, 3);
        // The block of cells 64..72 by 40..48 is in the halo of WAITING (cells 31..=64), not of EDGE (0..=32 by
        // 95..=128, 127 the map's last).
        const MISSING: UVec2 = UVec2::new(64, 40);
        let (mut atlas, layer, mut cache, mut values) = land(&[WAITING, EDGE]);
        let mut dirty = false;
        let mut published = Published { values: &mut values, dimensions: MAP_CHUNKS, dirty: &mut dirty, map: 0 };
        for y in (0..PAGE).step_by(BLOCK as usize) {
            for x in (0..PAGE).step_by(BLOCK as usize) {
                if UVec2::new(x, y) != MISSING { write_block(&mut atlas, layer, UVec2::new(x, y), 2); }
            }
        }
        // Cells it read as zero before they were written (a page's fresh layer, or another map's or source's cells)
        // would make a valid looking bake: the cache never asks for one.
        let mut first = batch();
        cache.request_bakes(&atlas, MAP_CELLS, 1, 1, &mut published, &mut first);
        assert_eq!(first.len(), 1);
        assert!(cache.entries[&EDGE].waiting);
        assert!(!cache.entries.contains_key(&WAITING));
        assert!(!cache.scan, "a chunk waiting for its halo is not looked at every frame");
        run_bakes(&mut cache);
        assert!(cache.publication(EDGE, [0, 0]).is_some());
        assert_eq!(cache.publication(WAITING, [0, 0]), None);
        let mut again = batch();
        cache.request_bakes(&atlas, MAP_CELLS, 1, 1, &mut published, &mut again);
        assert!(again.is_empty() && cache.publication(WAITING, [0, 0]).is_none());
        // The block arrives: the atlas holds another, and the chunk is baked and published.
        let revision = atlas.written_revision;
        write_block(&mut atlas, layer, MISSING, 2);
        assert_ne!(atlas.written_revision, revision);
        let mut arrived = batch();
        cache.request_bakes(&atlas, MAP_CELLS, 1, 1, &mut published, &mut arrived);
        assert_eq!(arrived.len(), 1);
        assert!(cache.entries[&WAITING].waiting);
        run_bakes(&mut cache);
        assert!(cache.publication(WAITING, [0, 0]).is_some());
        assert!(cache.publication(EDGE, [0, 0]).is_some());
    }

    /// A change to cells of a chunk unpublishes and bakes again the chunks whose halo holds them, its neighbours'
    /// among them, and no other, once checked with the metadata settled; a write that changes nothing changes no bake,
    /// nor does the atlas's page written again as it was after its mappings were cleared.
    #[test]
    fn a_change_to_a_chunks_cells_bakes_the_chunks_that_read_them_again() {
        const BLOCK: u32 = MAP_STORAGE_BLOCK_TILE_DIM;
        // Cells 56..64 by 0..8 are chunk (1, 0)'s, and (63, y) is in the halo of chunk (2, 0), which starts at 63.
        const CHANGED: UVec2 = UVec2::new(56, 0);
        let chunks: Vec<_> = (0..3).map(|x| UVec2::new(x, 0)).collect();
        let (mut atlas, layer, mut cache, mut values) = land(&chunks);
        let mut dirty = false;
        let mut published = Published { values: &mut values, dimensions: MAP_CHUNKS, dirty: &mut dirty, map: 0 };
        for y in (0..PAGE).step_by(BLOCK as usize) {
            for x in (0..PAGE).step_by(BLOCK as usize) { write_block(&mut atlas, layer, UVec2::new(x, y), 2); }
        }
        let mut first = batch();
        cache.request_bakes(&atlas, MAP_CELLS, 1, 1, &mut published, &mut first);
        assert_eq!(first.len(), chunks.len());
        run_bakes(&mut cache);
        assert!(chunks.iter().all(|&chunk| cache.publication(chunk, [0, 0]).is_some()));
        // The same cells written again change no bake.
        let revision = atlas.content_revision;
        write_block(&mut atlas, layer, CHANGED, 2);
        mark_changed(&mut cache, &atlas, revision, MAP_CHUNKS);
        cache.check(&atlas, MAP_CELLS);
        assert!(chunks.iter().all(|&chunk| cache.publication(chunk, [0, 0]).is_some()));
        // Nor does every cell dropped and written again as it was, as after the atlas's resize: every entry is checked.
        let revision = atlas.content_revision;
        atlas.clear_all_mappings();
        let (layer, _) = atlas.ensure_layer_for_page(IVec2::ZERO);
        for y in (0..PAGE).step_by(BLOCK as usize) {
            for x in (0..PAGE).step_by(BLOCK as usize) { write_block(&mut atlas, layer, UVec2::new(x, y), 2); }
        }
        mark_changed(&mut cache, &atlas, revision, MAP_CHUNKS);
        assert_eq!(cache.unchecked.len(), chunks.len());
        cache.check(&atlas, MAP_CELLS);
        assert!(chunks.iter().all(|&chunk| cache.publication(chunk, [0, 0]).is_some()));
        // Changed cells unpublish the chunks reading them, until baked again.
        let revision = atlas.content_revision;
        write_block(&mut atlas, layer, CHANGED, 3);
        mark_changed(&mut cache, &atlas, revision, MAP_CHUNKS);
        cache.check(&atlas, MAP_CELLS);
        let stale = [UVec2::new(1, 0), UVec2::new(2, 0)];
        assert!(stale.iter().all(|&chunk| cache.publication(chunk, [0, 0]).is_none()));
        assert!(cache.publication(UVec2::ZERO, [0, 0]).is_some());
        let mut again = batch();
        cache.request_bakes(&atlas, MAP_CELLS, 1, 1, &mut published, &mut again);
        assert_eq!(again.len(), stale.len());
        assert!(stale.iter().all(|chunk| cache.entries[chunk].waiting) && !cache.entries[&UVec2::ZERO].waiting);
        run_bakes(&mut cache);
        assert!(chunks.iter().all(|&chunk| cache.publication(chunk, [0, 0]).is_some()));
    }

    /// The bases name no page of a chunk from the moment the atlas changes a cell of its halo, even one written back as
    /// it was, until it is checked; the other chunks' stay named while the metadata streams in.
    #[test]
    fn a_chunk_whose_halo_changed_is_withheld_until_it_is_checked() {
        const BLOCK: u32 = MAP_STORAGE_BLOCK_TILE_DIM;
        // Cells 56..64 by 0..8 are chunk (1, 0)'s, and (63, y) is in the halo of chunk (2, 0), which starts at 63.
        const CHANGED: UVec2 = UVec2::new(56, 0);
        const READING: [UVec2; 2] = [UVec2::new(1, 0), UVec2::new(2, 0)];
        const OTHERS: [UVec2; 2] = [UVec2::ZERO, UVec2::new(3, 0)];
        let named = |published: &Published, chunks: [UVec2; 2]| chunks.map(|chunk| {
            published.values[(chunk.y * MAP_CHUNKS.x + chunk.x) as usize][2] != u16::MAX
        });
        let (mut atlas, layer, mut cache, mut values) = land(&[READING, OTHERS].concat());
        let mut dirty = false;
        let mut published = Published { values: &mut values, dimensions: MAP_CHUNKS, dirty: &mut dirty, map: 0 };
        for y in (0..PAGE).step_by(BLOCK as usize) {
            for x in (0..PAGE).step_by(BLOCK as usize) { write_block(&mut atlas, layer, UVec2::new(x, y), 2); }
        }
        cache.request_bakes(&atlas, MAP_CELLS, 1, 1, &mut published, &mut batch());
        run_bakes(&mut cache);
        cache.publish(&mut published);
        assert_eq!([named(&published, READING), named(&published, OTHERS)], [[true; 2]; 2]);
        // Changed, then written back as it was.
        for payload in [3, 2] {
            let revision = atlas.content_revision;
            write_block(&mut atlas, layer, CHANGED, payload);
            mark_changed(&mut cache, &atlas, revision, MAP_CHUNKS);
            cache.publish(&mut published);
            assert_eq!([named(&published, READING), named(&published, OTHERS)], [[false; 2], [true; 2]]);
        }
        cache.check(&atlas, MAP_CELLS);
        cache.publish(&mut published);
        assert_eq!([named(&published, READING), named(&published, OTHERS)], [[true; 2]; 2]);
        // The atlas's mappings cleared, it no longer says which cells changed: every chunk waits.
        let revision = atlas.content_revision;
        atlas.clear_all_mappings();
        mark_changed(&mut cache, &atlas, revision, MAP_CHUNKS);
        cache.publish(&mut published);
        assert_eq!([named(&published, READING), named(&published, OTHERS)], [[false; 2]; 2]);
    }

    /// A chunk whose stacks need more pages than the budget has left keeps the bake it has, published, until the
    /// view's chunks change.
    #[test]
    fn a_chunk_the_budget_cannot_grow_keeps_its_bake() {
        const BUDGET: u32 = 1;
        let (mut cache, mut values, dimensions) = filled(BUDGET);
        let mut dirty = false;
        let mut published = Published { values: &mut values, dimensions, dirty: &mut dirty, map: 0 };
        let chunks: Vec<_> = (0..PAGES_PER_LAYER).map(|x| UVec2::new(x, 0)).collect();
        cache.set_desired(chunks.clone());
        let chunk = chunks[0];
        cache.request(chunk, 0, &mut batch());
        let sequence = cache.entries[&chunk].bake;
        cache.channel.report([BakeReport::Ran(sequence, chunk), BakeReport::Needed(sequence, chunk, 2)]);
        cache.take_reports();
        assert!(cache.entries[&chunk].wants_bake());
        assert!(!cache.grow(chunk, BUDGET, BUDGET, &mut published));
        assert!(cache.entries[&chunk].short && !cache.entries[&chunk].wants_bake());
        assert_eq!(cache.publication(chunk, [0, 0]), Some(0));
        assert_eq!(cache.usage().3, 1);
        cache.set_desired(chunks);
        assert!(cache.entries[&chunk].wants_bake());
    }
}
