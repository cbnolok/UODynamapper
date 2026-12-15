//! The land page atlas, loaded on demand (2026-12-11). Its layers hold only the pages the land in view and the
//! liquids draw: a page is read and decoded off the frame when a chunk in view first needs it, uploaded into a free
//! layer (the atlas grows, at least doubling, when none is free) and given back once no land chunk has read it for
//! `IDLE_WORLD_DATA_TIMEOUT`. The pages of the water rows stay resident: the liquid statics sample them wherever they
//! lie. The layers, their reads, uploads and growth are the art atlases' (`art::ArtPageAtlas`).
//!
//! The shaders find a slot's layer in the page lookup, as when the atlas held every page in order: the page fields of
//! the lookup on the GPU hold the layers the pages map to, rewritten as a page maps, so neither the land nor the liquid
//! shaders changed. The lookup values read from a page's texels (the Classic edge colours, the calm water's bump means)
//! are computed as the page is decoded, before it is uploaded.

use std::collections::BTreeSet;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat, TextureViewDescriptor, TextureViewDimension};
use bevy::render::renderer::{RenderDevice, RenderQueue};
use bevy::render::texture::GpuImage;
use bevy::render::Extract;
use color_eyre::eyre;
use udd_assets::tex_art_cc::PagePixelFormat;
use udd_assets::{tex_land_cc::TexLandCcPackage, tex_land_ec::TexLandEcPackage};
use uot_gpu_compute::tile_levels::{TileLevels, TILE_LEVELS, TILE_LEVELS_FORMAT};
use uot_gpu_compute::SourceRect;

use super::liquid_bump_mean::{liquid_bump_mean, LayerTexels};
use super::{
    read_land_lookup_entry, write_land_lookup_entry, lookup_slot_has_extent, BYTES_PER_MIB, CC_TEXMAP_BLENDS,
    LAND_PAGE_LOOKUP_PAGE_INDEX_MASK, LAND_PAGE_LOOKUP_ROLE_ANIMATED, LAND_PAGE_LOOKUP_ROLE_BASE,
    LAND_PAGE_LOOKUP_ROLE_COUNT, LAND_PAGE_LOOKUP_ROLE_LIQUID_PARAMS, LAND_PAGE_LOOKUP_TILE_CAPACITY,
    LAND_PAGE_LOOKUP_WIDTH, LIQUID_PARAMS_FROM_SOURCE,
};
use crate::prelude::*;
use crate::render::assets::art::{ArtPageAtlas, ArtPageKey, RenderArtPageWork};

/// The bytes of a lookup record (`Rgba32Uint`).
const LOOKUP_RECORD_BYTES: usize = 16;
/// The lookup's texel rows: every role's records, `LAND_PAGE_LOOKUP_WIDTH` to a row.
const LOOKUP_HEIGHT: u32 = (LAND_PAGE_LOOKUP_TILE_CAPACITY * LAND_PAGE_LOOKUP_ROLE_COUNT).div_ceil(LAND_PAGE_LOOKUP_WIDTH);
/// The last field of a slot's record holds its width in this many low bits, its height above them.
const LOOKUP_EXTENT_BITS: u32 = u16::BITS;
const LOOKUP_EXTENT_MASK: u32 = u16::MAX as u32;
/// The bytes of the lookup.
pub(super) const LOOKUP_BYTES: usize = (LAND_PAGE_LOOKUP_WIDTH * LOOKUP_HEIGHT) as usize * LOOKUP_RECORD_BYTES;
// A texel row holds the records of one role, so a row's page fields are all slots' or none.
const _: () = assert!(LAND_PAGE_LOOKUP_TILE_CAPACITY % LAND_PAGE_LOOKUP_WIDTH == 0);
/// The atlas grows to at least this many times its layers (`ArtPageAtlas` grows by half when asked for one more).
const LAND_PAGE_ATLAS_GROWTH_FACTOR: u32 = 2;

/// Where a page of the land page atlas is read from, as one layer of the atlas's format and extent.
pub(super) enum LandPageSource {
    /// A Classic land page, decoded to RGBA8.
    Classic(Arc<TexLandCcPackage>, u32),
    /// An EC-layout page, as its BC7 blocks.
    EnhancedBc7(Arc<TexLandEcPackage>, u32),
    /// An EC-layout page decoded to RGBA8, in the top-left of the atlas's extent.
    EnhancedRgba(Arc<TexLandEcPackage>, u32),
    /// A page of zeros, RGBA8 (tests).
    #[cfg(test)]
    Zeroed,
}

impl LandPageSource {
    fn read(&self, extent: UVec2) -> eyre::Result<Vec<u8>> {
        match self {
            Self::Classic(package, page) => super::decode_tex_land_cc_page_rgba(package, *page),
            Self::EnhancedBc7(package, page) => super::read_tex_land_ec_page_bc7_layer(package, *page),
            Self::EnhancedRgba(package, page) => super::decode_tex_land_ec_page_rgba(package, *page, extent.x, extent.y),
            #[cfg(test)]
            Self::Zeroed => Ok(vec![0; (extent.x * extent.y) as usize * 4]),
        }
    }
}

/// A lookup value read from the texels of a page's slot, computed as the page is decoded.
#[derive(Clone, Copy)]
pub(super) struct PageTexelValue {
    /// The lookup record it fills: `role * LAND_PAGE_LOOKUP_TILE_CAPACITY + row`.
    pub entry: u32,
    /// The slot it is read from: x, y, width and height on the page.
    pub rect: [u32; 4],
    pub kind: PageTexelValueKind,
}

#[derive(Clone, Copy)]
pub(super) enum PageTexelValueKind {
    /// The mean colours of the texmap's sides (`cc_texmap_edge_colors`), `CC_TEXMAP_BLENDS` set when it blends.
    ClassicEdgeColors { blends: bool },
    /// The calm water's bump mean (`liquid_bump_mean`).
    BumpMean,
}

/// The values `values` read from `layer`, an atlas layer of `extent` (BC7 blocks when `bc7`, else RGBA8): a bump
/// mean once per slot. A mean that cannot be read stays zero, with a warning.
pub(super) fn read_texel_values(values: &[PageTexelValue], layer: &[u8], extent: UVec2, bc7: bool) -> Vec<(u32, [u32; 4])> {
    let mut bump_means = HashMap::new();
    values.iter().map(|value| {
        let [x, y, width, height] = value.rect;
        let record = match value.kind {
            PageTexelValueKind::ClassicEdgeColors { blends } => {
                let mut colors = super::cc_texmap_edge_colors(layer, extent.x as usize, x as usize, y as usize,
                    width as usize, height as usize);
                if blends {
                    colors[0] |= CC_TEXMAP_BLENDS;
                }
                colors
            }
            PageTexelValueKind::BumpMean => *bump_means.entry(value.rect).or_insert_with(|| {
                LayerTexels::of_array(layer, extent.x, extent.y, bc7, 0)
                    .and_then(|texels| liquid_bump_mean(texels, UVec2::new(x, y), UVec2::new(width, height)))
                    .unwrap_or_else(|error| {
                        console_logger::one(LogSev::Warn, LogAbout::RenderWorldLand, &format!(
                            "No bump mean for land row {}: {error:#}; its calm water takes no bump.",
                            value.entry % LAND_PAGE_LOOKUP_TILE_CAPACITY));
                        [0.0; 4]
                    })
                    .map(f32::to_bits)
            }),
        };
        (value.entry, record)
    }).collect()
}

/// A page of the atlas: where it is read from, what of the lookup its texels give, and where it is now.
struct LandAtlasPage {
    source: Arc<LandPageSource>,
    texel_values: Arc<[PageTexelValue]>,
    /// The lookup records whose page field names the page.
    entries: Vec<u32>,
    /// The slots of its base textures, whose blurred copies the land's blur reads (`LandPageAtlas::blur_levels`): x, y,
    /// width and height.
    blur_slots: Vec<[u32; 4]>,
    /// Its layer, from the moment it is given one: it is uploaded once `ArtPageAtlas::page_layer` returns it.
    layer: Option<u32>,
    last_used: Option<Instant>,
    /// A page of a water row: the liquid statics sample it wherever they lie, so it stays resident.
    pinned: bool,
}

pub struct LandPageAtlas {
    layers: ArtPageAtlas,
    texture_format: TextureFormat,
    /// The blurred copies of the Enhanced pages' base textures (`uot_gpu_compute::tile_levels`), a layer a layer of the
    /// atlas: made on the GPU as a page is uploaded, and again for every page when the atlas grows or the blur turns on.
    /// A placeholder of one small layer while the land drawn does not blur (`set_blurring`).
    blur_levels: Handle<Image>,
    /// Whether the land drawn blurs, so that the copies are made.
    blurring: bool,
    /// The slots whose copies this frame makes (`stage`).
    staged_blur_tiles: Vec<SourceRect>,
    /// The atlas grew or the blur turned on since the last `stage`: the copies of every page are made again.
    blur_all: bool,
    lookup: Handle<Image>,
    /// The page lookup as written, each page field naming its page; the GPU's names the page's layer.
    lookup_bytes: Vec<u8>,
    pages: Vec<LandAtlasPage>,
    /// The pages of lookup row `row`: `row_pages[row_page_starts[row]..row_page_starts[row + 1]]`.
    row_page_starts: Vec<u32>,
    row_pages: Vec<u16>,
    pinned_pages: Vec<u16>,
    /// The texel rows of the GPU's lookup to write, and the runs of them written this frame (`stage`): the first row,
    /// then the rows' records.
    dirty_lookup_rows: BTreeSet<u32>,
    staged_lookup_rows: Vec<(u32, Arc<[u8]>)>,
    texel_value_sender: mpsc::Sender<Vec<(u32, [u32; 4])>>,
    texel_value_receiver: Mutex<mpsc::Receiver<Vec<(u32, [u32; 4])>>>,
    /// The pages of a `request_rows` call (its scratch).
    wanted: Vec<u16>,
}

impl LandPageAtlas {
    /// An atlas of `extent` in `texture_format` (`pixel_format` as stored) over `pages`, each with the lookup values
    /// its texels give, and the lookup `lookup_bytes` whose page fields name them. It starts with a layer for each
    /// water page and holds none yet.
    pub(super) fn new(
        images: &mut Assets<Image>,
        extent: UVec2,
        pixel_format: PagePixelFormat,
        texture_format: TextureFormat,
        pages: Vec<(LandPageSource, Vec<PageTexelValue>)>,
        lookup_bytes: Vec<u8>,
    ) -> Self {
        let mut pages: Vec<LandAtlasPage> = pages.into_iter().map(|(source, texel_values)| LandAtlasPage {
            source: Arc::new(source),
            texel_values: texel_values.into(),
            entries: Vec::new(),
            blur_slots: Vec::new(),
            layer: None,
            last_used: None,
            pinned: false,
        }).collect();
        let mut row_page_starts = Vec::with_capacity(LAND_PAGE_LOOKUP_TILE_CAPACITY as usize + 1);
        let mut row_pages = Vec::new();
        for row in 0..LAND_PAGE_LOOKUP_TILE_CAPACITY {
            let start = row_pages.len();
            row_page_starts.push(start as u32);
            for role in LAND_PAGE_LOOKUP_ROLE_BASE..=LAND_PAGE_LOOKUP_ROLE_ANIMATED {
                let values = read_land_lookup_entry(&lookup_bytes, row, role);
                let page = values[0] & LAND_PAGE_LOOKUP_PAGE_INDEX_MASK;
                let Some(state) = pages.get_mut(page as usize).filter(|_| lookup_slot_has_extent(values)) else {
                    continue;
                };
                state.entries.push(role * LAND_PAGE_LOOKUP_TILE_CAPACITY + row);
                let slot = [values[1], values[2], values[3] & LOOKUP_EXTENT_MASK, values[3] >> LOOKUP_EXTENT_BITS];
                let halves = slot[2..].iter().all(|side| side.is_multiple_of(1 << TILE_LEVELS));
                if role == LAND_PAGE_LOOKUP_ROLE_BASE && !texture_format.is_srgb() && halves && !state.blur_slots.contains(&slot) {
                    state.blur_slots.push(slot);
                }
                if !row_pages[start..].contains(&(page as u16)) {
                    row_pages.push(page as u16);
                }
            }
            if read_land_lookup_entry(&lookup_bytes, row, LAND_PAGE_LOOKUP_ROLE_LIQUID_PARAMS)[3] == LIQUID_PARAMS_FROM_SOURCE {
                for &page in &row_pages[start..] {
                    pages[page as usize].pinned = true;
                }
            }
        }
        row_page_starts.push(row_pages.len() as u32);
        let pinned_pages: Vec<u16> = (0..pages.len() as u16).filter(|&page| pages[page as usize].pinned).collect();

        let initial_layers = (pinned_pages.len() as u32).max(1);
        let layers = ArtPageAtlas::new(create_atlas_image(images, extent, initial_layers, texture_format), extent.x,
            extent.y, initial_layers, (pages.len() as u32).max(1), pixel_format);
        let (texel_value_sender, texel_value_receiver) = mpsc::channel();
        let mut atlas = Self {
            layers,
            texture_format,
            blur_levels: create_blur_levels_image(images, UVec2::ZERO, BLUR_PLACEHOLDER_LAYERS),
            blurring: false,
            staged_blur_tiles: Vec::new(),
            blur_all: false,
            lookup: Handle::default(),
            lookup_bytes,
            pages,
            row_page_starts,
            row_pages,
            pinned_pages,
            dirty_lookup_rows: BTreeSet::new(),
            staged_lookup_rows: Vec::new(),
            texel_value_sender,
            texel_value_receiver: Mutex::new(texel_value_receiver),
            wanted: Vec::new(),
        };
        let gpu_lookup = (0..LOOKUP_HEIGHT).flat_map(|row| atlas.gpu_lookup_row(row)).collect();
        let mut lookup = Image::new(
            Extent3d { width: LAND_PAGE_LOOKUP_WIDTH, height: LOOKUP_HEIGHT, depth_or_array_layers: 1 },
            TextureDimension::D2,
            gpu_lookup,
            TextureFormat::Rgba32Uint,
            bevy::asset::RenderAssetUsages::RENDER_WORLD,
        );
        // Its rows are written again as pages map (`sys_render_land_page_work`).
        lookup.texture_descriptor.usage |= bevy::render::render_resource::TextureUsages::TEXTURE_BINDING
            | bevy::render::render_resource::TextureUsages::COPY_DST;
        atlas.lookup = images.add(lookup);
        atlas
    }

    pub fn page_atlas(&self) -> Handle<Image> {
        self.layers.gpu_handle.clone()
    }

    pub fn blur_levels(&self) -> Handle<Image> {
        self.blur_levels.clone()
    }

    pub fn lookup(&self) -> Handle<Image> {
        self.lookup.clone()
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    pub fn resident_page_count(&self) -> usize {
        self.layers.resident_page_count()
    }

    pub fn pinned_page_count(&self) -> usize {
        self.pinned_pages.len()
    }

    pub fn layer_count(&self) -> u32 {
        self.layers.active_layers
    }

    /// The pages given a layer and being read or waiting to be uploaded.
    pub fn pending_page_count(&self) -> usize {
        self.layers.pending_page_count()
    }

    /// The bytes of one layer on the GPU.
    pub fn layer_bytes(&self) -> usize {
        let (block_width, block_height) = self.texture_format.block_dimensions();
        let block_bytes = self.texture_format.block_copy_size(None).unwrap_or(0) as usize;
        self.layers.page_width.div_ceil(block_width) as usize * self.layers.page_height.div_ceil(block_height) as usize
            * block_bytes
    }

    /// Where the pages of lookup row `row` lie in `row_pages`: none past the lookup's rows.
    fn row_page_range(&self, row: u32) -> std::ops::Range<usize> {
        let bounds = self.row_page_starts.get(row as usize).zip(self.row_page_starts.get(row as usize + 1));
        bounds.map_or(0..0, |(&start, &end)| start as usize..end as usize)
    }

    fn row_pages_of(&self, row: u32) -> &[u16] {
        &self.row_pages[self.row_page_range(row)]
    }

    /// Whether the atlas holds the pages lookup rows `rows` draw, and the water rows' pages: the others are read,
    /// decoded and uploaded off the frame from now, the atlas growing for them, and every one is marked used at `now`.
    pub fn request_rows(&mut self, rows: impl IntoIterator<Item = u32>, now: Instant) -> bool {
        let mut wanted = std::mem::take(&mut self.wanted);
        wanted.clear();
        for row in rows {
            wanted.extend_from_slice(self.row_pages_of(row));
        }
        wanted.extend_from_slice(&self.pinned_pages);
        wanted.sort_unstable();
        wanted.dedup();
        // The pages without a layer grow the atlas, at once to hold them all.
        let unmapped = wanted.iter().filter(|&&page| self.pages[page as usize].layer.is_none()).count() as u32;
        let free = self.layers.active_layers.saturating_sub(self.layers.resident_page_count() as u32);
        if unmapped > free {
            let needed = self.layers.resident_page_count() as u32 + unmapped;
            let target = needed.max(self.layers.active_layers * LAND_PAGE_ATLAS_GROWTH_FACTOR).min(self.layers.max_layers);
            self.layers.requested_resize_to = Some(self.layers.requested_resize_to.unwrap_or(0).max(target));
        }
        let mut ready = true;
        for &page in &wanted {
            self.pages[page as usize].last_used = Some(now);
            ready &= self.bind(page as u32);
        }
        self.wanted = wanted;
        ready
    }

    /// Marks the pages lookup rows `rows` draw used at `now`.
    pub fn touch_rows(&mut self, rows: impl IntoIterator<Item = u32>, now: Instant) {
        for row in rows {
            for &page in &self.row_pages[self.row_page_range(row)] {
                self.pages[page as usize].last_used = Some(now);
            }
        }
    }

    /// Whether `page` is resident; a page without a layer is given one (when one is free) and read from now.
    fn bind(&mut self, page: u32) -> bool {
        let key = ArtPageKey::LandAtlas(page);
        let state = &self.pages[page as usize];
        let (source, values, sender) = (Arc::clone(&state.source), Arc::clone(&state.texel_values),
            self.texel_value_sender.clone());
        let extent = UVec2::new(self.layers.page_width, self.layers.page_height);
        let pixel_format = self.layers.pixel_format;
        let bc7 = pixel_format == PagePixelFormat::Bc7;
        let ready = self.layers.page_layer(key, extent.x, extent.y, extent.x, extent.y, pixel_format, move || {
            let layer = source.read(extent).inspect_err(|error| console_logger::one(LogSev::Warn,
                LogAbout::RenderWorldLand, &format!("Cannot read land atlas page {page}: {error:#}; its land draws \
                transparent.")))?;
            if !values.is_empty() {
                let _ = sender.send(read_texel_values(&values, &layer, extent, bc7));
            }
            Ok(layer)
        }).is_some();
        let layer = self.layers.mapped_layer(key);
        if layer != self.pages[page as usize].layer {
            self.pages[page as usize].layer = layer;
            for &entry in &self.pages[page as usize].entries {
                self.dirty_lookup_rows.insert(entry / LAND_PAGE_LOOKUP_WIDTH);
            }
        }
        ready
    }

    /// Gives back the layers of the pages not used for `timeout` (never a water page's): their rows' page fields keep
    /// the layer until the page maps again, no land in view reading them. Returns how many.
    pub fn evict_idle(&mut self, now: Instant, timeout: Duration) -> usize {
        let mut evicted = 0;
        for (page, state) in self.pages.iter_mut().enumerate() {
            let idle = state.last_used.is_none_or(|used| now.saturating_duration_since(used) >= timeout);
            if state.layer.is_some() && !state.pinned && idle {
                self.layers.release_page(ArtPageKey::LandAtlas(page as u32));
                state.layer = None;
                evicted += 1;
            }
        }
        evicted
    }

    /// Grows the atlas into a new image when its pages asked to (`request_rows`), with new blurred copies: whether it
    /// did, its images then to bind.
    pub fn take_growth(&mut self, images: &mut Assets<Image>) -> bool {
        let Some(layers) = self.layers.take_resize_request().filter(|&layers| layers > self.layers.active_layers) else {
            return false;
        };
        let extent = UVec2::new(self.layers.page_width, self.layers.page_height);
        let handle = create_atlas_image(images, extent, layers, self.texture_format);
        if self.blurring {
            self.blur_levels = create_blur_levels_image(images, extent, layers);
            self.blur_all = true;
        }
        console_logger::one(LogSev::Info, LogAbout::RenderWorldLand, &format!(
            "The land page atlas grows to {layers} of its {} page(s) ({:.1} MiB).", self.pages.len(),
            (layers as usize * self.layer_bytes()) as f64 / BYTES_PER_MIB));
        self.layers.apply_resize(handle, layers);
        true
    }

    /// Hands this frame's page uploads and layer copies to the extraction, writes the lookup values the pages decoded
    /// since the last call read from their texels, and the lookup rows whose page fields or values changed.
    pub fn stage(&mut self) {
        self.layers.stage_for_extract();
        self.stage_blur_tiles();
        // After the uploads: a page's values are sent before its upload, so every page staged has its values.
        let received: Vec<_> = self.texel_value_receiver.lock().unwrap().try_iter().collect();
        for (entry, record) in received.into_iter().flatten() {
            write_land_lookup_entry(&mut self.lookup_bytes, entry % LAND_PAGE_LOOKUP_TILE_CAPACITY,
                entry / LAND_PAGE_LOOKUP_TILE_CAPACITY, record);
            self.dirty_lookup_rows.insert(entry / LAND_PAGE_LOOKUP_WIDTH);
        }
        self.staged_lookup_rows.clear();
        let dirty = std::mem::take(&mut self.dirty_lookup_rows);
        let mut rows = dirty.into_iter().peekable();
        while let Some(first) = rows.next() {
            let mut bytes = self.gpu_lookup_row(first);
            let mut last = first;
            while rows.next_if(|&row| row == last + 1).is_some() {
                last += 1;
                bytes.extend(self.gpu_lookup_row(last));
            }
            self.staged_lookup_rows.push((first, bytes.into()));
        }
    }

    /// Makes the blurred copies of every page from the next `stage` on while `blurring`, else drops them for the
    /// placeholder: whether that changed the image to bind.
    pub fn set_blurring(&mut self, images: &mut Assets<Image>, blurring: bool) -> bool {
        if blurring == self.blurring {
            return false;
        }
        self.blurring = blurring;
        self.blur_all = blurring;
        self.blur_levels = if blurring {
            let extent = UVec2::new(self.layers.page_width, self.layers.page_height);
            create_blur_levels_image(images, extent, self.layers.active_layers)
        } else {
            create_blur_levels_image(images, UVec2::ZERO, BLUR_PLACEHOLDER_LAYERS)
        };
        true
    }

    /// The slots whose blurred copies to make: those of the pages uploaded this frame, or of every page with a layer once
    /// the atlas grew (one still being read is copied again as it is uploaded).
    fn stage_blur_tiles(&mut self) {
        let uploaded: Vec<u32> = self.layers.extract_staging.iter().map(|upload| upload.layer).collect();
        let all = std::mem::take(&mut self.blur_all);
        self.staged_blur_tiles.clear();
        if !self.blurring {
            return;
        }
        for page in &self.pages {
            if let Some(layer) = page.layer.filter(|layer| all || uploaded.contains(layer)) {
                self.staged_blur_tiles.extend(page.blur_slots.iter()
                    .map(|&[x, y, width, height]| SourceRect { layer, x, y, width, height }));
            }
        }
    }

    /// Texel row `row` of the lookup as the GPU holds it: each slot's page field names its page's layer (0 for a page
    /// without one, which no land drawn reads).
    fn gpu_lookup_row(&self, row: u32) -> Vec<u8> {
        let row_bytes = LAND_PAGE_LOOKUP_WIDTH as usize * LOOKUP_RECORD_BYTES;
        let mut bytes = self.lookup_bytes[row as usize * row_bytes..(row as usize + 1) * row_bytes].to_vec();
        if row * LAND_PAGE_LOOKUP_WIDTH / LAND_PAGE_LOOKUP_TILE_CAPACITY > LAND_PAGE_LOOKUP_ROLE_ANIMATED {
            return bytes;
        }
        for record in bytes.chunks_exact_mut(LOOKUP_RECORD_BYTES) {
            let values: [u32; 4] = std::array::from_fn(|index| {
                u32::from_le_bytes(record[index * 4..index * 4 + 4].try_into().expect("a lookup value"))
            });
            if !lookup_slot_has_extent(values) {
                continue;
            }
            let page = values[0] & LAND_PAGE_LOOKUP_PAGE_INDEX_MASK;
            let layer = self.pages.get(page as usize).and_then(|page| page.layer).unwrap_or(0);
            record[..4].copy_from_slice(&((values[0] & !LAND_PAGE_LOOKUP_PAGE_INDEX_MASK) | layer).to_le_bytes());
        }
        bytes
    }
}

/// An uninitialised atlas image of `layers` layers, as the art atlases' (statics_draw.rs `create_art_atlas_image`): the
/// GPU zero-fills them, and a growth copies the resident ones from the image it replaces (`ArtPageAtlas::apply_resize`).
/// Linear EC pages or sRGB Classic ones, and the linear sampler the statics' liquids take with it.
fn create_atlas_image(images: &mut Assets<Image>, extent: UVec2, layers: u32, format: TextureFormat) -> Handle<Image> {
    let mut image = Image::new_uninit(
        Extent3d { width: extent.x, height: extent.y, depth_or_array_layers: layers },
        TextureDimension::D2,
        format,
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = bevy::image::ImageSampler::linear();
    image.texture_view_descriptor = Some(TextureViewDescriptor {
        dimension: Some(TextureViewDimension::D2Array),
        ..Default::default()
    });
    images.add(image)
}

/// The layers of the blurred copies' placeholder, made at the smallest size that holds every level.
const BLUR_PLACEHOLDER_LAYERS: u32 = 1;

/// The image of the blurred copies of an atlas of `extent` and `layers` layers (`uot_gpu_compute::tile_levels`),
/// uninitialised.
fn create_blur_levels_image(images: &mut Assets<Image>, extent: UVec2, layers: u32) -> Handle<Image> {
    use bevy::render::render_resource::TextureUsages;

    let side = |side: u32| (side / 2).max(1 << (TILE_LEVELS - 1));
    let mut image = Image::new_uninit(
        Extent3d { width: side(extent.x), height: side(extent.y), depth_or_array_layers: layers },
        TextureDimension::D2,
        TILE_LEVELS_FORMAT,
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
    );
    image.texture_descriptor.mip_level_count = TILE_LEVELS;
    image.texture_descriptor.usage = TextureUsages::TEXTURE_BINDING | TextureUsages::STORAGE_BINDING;
    image.texture_view_descriptor = Some(TextureViewDescriptor {
        dimension: Some(TextureViewDimension::D2Array),
        ..Default::default()
    });
    images.add(image)
}

/// The render world's share of the land page atlases (the one bound and the one a source switch loads), by lookup
/// image: the layer copies of their growths and the page uploads, then the lookup rows to write.
#[derive(Resource, Default)]
pub struct RenderLandPageWork(HashMap<AssetId<Image>, LandAtlasWork>);

#[derive(Default)]
struct LandAtlasWork {
    atlas: Handle<Image>,
    lookup: Handle<Image>,
    layers: RenderArtPageWork,
    lookup_rows: Vec<(u32, Arc<[u8]>)>,
    blur_levels: Handle<Image>,
    /// The slots whose blurred copies to make once the layers' work is done.
    blur_tiles: Vec<SourceRect>,
}

/// The pass that makes the blurred copies (`uot_gpu_compute::tile_levels`), compiled with the first page.
#[derive(Resource, Default)]
pub struct RenderLandBlurLevels(Option<TileLevels>);

pub fn sys_extract_land_page_work(
    cache: Extract<Option<Res<super::cache::LandTextureCache>>>,
    mut work: ResMut<RenderLandPageWork>,
) {
    let atlases = cache.as_deref().map(super::cache::LandTextureCache::land_page_atlases).unwrap_or_default();
    // An atlas let go drops its work: no land draws it.
    work.0.retain(|lookup, _| atlases.iter().any(|atlas| atlas.lookup.id() == *lookup));
    for atlas in atlases {
        let work = work.0.entry(atlas.lookup.id()).or_default();
        work.atlas = atlas.page_atlas();
        work.lookup = atlas.lookup();
        work.layers.extend_from(&atlas.layers);
        work.lookup_rows.extend(atlas.staged_lookup_rows.iter().cloned());
        if work.blur_levels != atlas.blur_levels {
            // A growth stages the copies of every page again, in the new image.
            work.blur_levels = atlas.blur_levels();
            work.blur_tiles.clear();
        }
        work.blur_tiles.extend(&atlas.staged_blur_tiles);
    }
}

/// Each atlas's layer copies and page uploads (`art::RenderArtPageWork`), the blurred copies of the pages uploaded, and
/// its lookup rows once its lookup is on the GPU.
pub fn sys_render_land_page_work(
    mut work: ResMut<RenderLandPageWork>,
    mut blur: ResMut<RenderLandBlurLevels>,
    gpu_images: Res<RenderAssets<GpuImage>>,
    render_device: Res<RenderDevice>,
    render_queue: Res<RenderQueue>,
) {
    use bevy::render::render_resource::{Origin3d, TexelCopyBufferLayout, TexelCopyTextureInfo, TextureAspect};

    for work in work.0.values_mut() {
        work.layers.run(Some(&work.atlas), &gpu_images, &render_device, &render_queue, None);
        if !work.blur_tiles.is_empty() && work.layers.is_done()
            && let (Some(atlas), Some(levels)) = (gpu_images.get(&work.atlas), gpu_images.get(&work.blur_levels)) {
            let device = render_device.wgpu_device();
            let pass = blur.0.get_or_insert_with(|| TileLevels::new(device));
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("land_blur_levels") });
            // The uploads written above land before the commands submitted after them.
            pass.record(device, &render_queue, &mut encoder, &atlas.texture_view, &levels.texture, &work.blur_tiles);
            render_queue.submit([encoder.finish()]);
            work.blur_tiles.clear();
        }
        let Some(lookup) = gpu_images.get(&work.lookup) else { continue };
        let row_bytes = LAND_PAGE_LOOKUP_WIDTH * LOOKUP_RECORD_BYTES as u32;
        for (first, bytes) in work.lookup_rows.drain(..) {
            render_queue.write_texture(
                TexelCopyTextureInfo {
                    texture: &*lookup.texture,
                    mip_level: 0,
                    origin: Origin3d { x: 0, y: first, z: 0 },
                    aspect: TextureAspect::All,
                },
                &bytes,
                TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row_bytes), rows_per_image: None },
                Extent3d { width: LAND_PAGE_LOOKUP_WIDTH, height: bytes.len() as u32 / row_bytes, depth_or_array_layers: 1 },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A lookup of `records` (row, role, values) and its atlas over `page_count` pages of zeros.
    fn atlas_of(records: &[(u32, u32, [u32; 4])], page_count: u32) -> LandPageAtlas {
        let mut images = Assets::<Image>::default();
        let mut lookup = vec![0; LOOKUP_BYTES];
        for &(row, role, values) in records {
            write_land_lookup_entry(&mut lookup, row, role, values);
        }
        let pages = (0..page_count).map(|_| (LandPageSource::Zeroed, Vec::new())).collect();
        LandPageAtlas::new(&mut images, UVec2::splat(4), PagePixelFormat::Rgba8888, TextureFormat::Rgba8Unorm, pages,
            lookup)
    }

    const SLOT_EXTENT: u32 = 4 | (4 << 16);

    /// A row's pages are those its slots lie on; a water row's stay resident; the GPU's lookup names their layers.
    #[test]
    fn rows_name_their_pages_and_the_lookup_their_layers() {
        let liquid = [0, 0, 0, LIQUID_PARAMS_FROM_SOURCE];
        let mut atlas = atlas_of(&[
            (7, LAND_PAGE_LOOKUP_ROLE_BASE, [2 | (256 << 16), 1, 2, SLOT_EXTENT]),
            (7, LAND_PAGE_LOOKUP_ROLE_ANIMATED, [2, 0, 0, SLOT_EXTENT]),
            (9, LAND_PAGE_LOOKUP_ROLE_BASE, [1, 0, 0, SLOT_EXTENT]),
            (9, LAND_PAGE_LOOKUP_ROLE_LIQUID_PARAMS, liquid),
            // A slot without an extent names no page.
            (11, LAND_PAGE_LOOKUP_ROLE_BASE, [0, 0, 0, 0]),
        ], 3);
        assert_eq!((atlas.row_pages_of(7), atlas.row_pages_of(9), atlas.row_pages_of(11)), (&[2][..], &[1][..], &[][..]));
        assert_eq!(atlas.pinned_pages, [1]);
        assert_eq!(atlas.pages[2].entries, [7, LAND_PAGE_LOOKUP_ROLE_ANIMATED * LAND_PAGE_LOOKUP_TILE_CAPACITY + 7]);

        // Page 1 (pinned) takes the one layer; page 2 waits for the growth, then maps to the next.
        let now = Instant::now();
        assert!(!atlas.request_rows([7], now));
        assert_eq!((atlas.pages[1].layer, atlas.pages[2].layer), (Some(0), None));
        assert_eq!(atlas.layers.take_resize_request(), Some(2));
        atlas.layers.apply_resize(Handle::default(), 2);
        assert!(!atlas.request_rows([7], now));
        assert_eq!(atlas.pages[2].layer, Some(1));
        let row = atlas.gpu_lookup_row(0);
        let base = |row: &[u8], tile: usize| u32::from_le_bytes(row[tile * 16..tile * 16 + 4].try_into().unwrap());
        assert_eq!((base(&row, 7), base(&row, 9)), (1 | (256 << 16), 0));
        assert!(atlas.dirty_lookup_rows.contains(&0));

        // A page idle for the timeout gives its layer back; a water page never does.
        let timeout = Duration::from_secs(60);
        assert_eq!(atlas.evict_idle(now + timeout, timeout), 1);
        assert_eq!((atlas.pages[1].layer, atlas.pages[2].layer), (Some(0), None));
    }

    /// The values a page's texels give: a Classic texmap's edge colours, its blend flag set when it blends.
    #[test]
    fn a_decoded_page_gives_its_edge_colours() {
        const EDGE: u32 = 8;
        let layer: Vec<u8> = (0..EDGE * EDGE).flat_map(|texel| [(texel % EDGE * 16) as u8, 0, 0, 255]).collect();
        let values = [PageTexelValue { entry: 3, rect: [0, 0, EDGE, EDGE],
            kind: PageTexelValueKind::ClassicEdgeColors { blends: true } }];
        let [(entry, colors)] = read_texel_values(&values, &layer, UVec2::splat(EDGE), false)[..] else { panic!() };
        let expected = super::super::cc_texmap_edge_colors(&layer, EDGE as usize, 0, 0, EDGE as usize, EDGE as usize);
        assert_eq!((entry, colors[0], &colors[1..]), (3, expected[0] | CC_TEXMAP_BLENDS, &expected[1..]));
    }
}
