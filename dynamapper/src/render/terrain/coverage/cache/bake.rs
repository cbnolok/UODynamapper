//! The stack cache's bake on the GPU (land/coverage_bake.wesl), with the builder of the stacks the land fragment
//! rebuilds where the cache has none: each frame the render world runs the bakes the cache asked for (runtime.rs
//! `sys_prepare`), a workgroup a chunk, into the pages the cache gave it, before the land draws, and tells the cache
//! which ran, which it dropped, and how many pages each one's stacks need, read back once the GPU has run it.
use super::{page_origin, LAYER_SIDE, MAX_CHUNK_PAGES};
use crate::render::assets::tile_atlas::AtlasParams;
use bevy::prelude::*;
use bevy::render::{diagnostic::RecordDiagnostics, render_asset::RenderAssets, render_resource::{*,
    binding_types::{storage_buffer_read_only_sized, storage_buffer_sized, texture_2d, texture_2d_array,
        texture_storage_2d_array, uniform_buffer}}, renderer::{RenderContext, RenderDevice, RenderQueue},
    texture::GpuImage};
use bytemuck::{Pod, Zeroable};
use std::sync::{Arc, Mutex, atomic::{AtomicBool, AtomicUsize, Ordering}};

const SHADER: &str = "shaders/world/land/coverage_bake.wesl";
const ENTRY_POINT: &str = "bake";
/// The bake's resources are in the land material's group (land_bindings.wesl), at its bindings for those it shares with
/// the land fragment: the tile metadata atlas, its params and the land page lookup (mesh_material.rs
/// `LandMaterialExtension`); its own follow them (coverage_bake.wesl). The groups before it are empty.
const BAKE_GROUP: usize = 3;
const TILE_META_ATLAS_BINDING: u32 = 103;
const ATLAS_PARAMS_BINDING: u32 = 104;
const LAND_PAGE_LOOKUP_BINDING: u32 = 110;
const JOBS_BINDING: u32 = 120;
const NEEDED_BINDING: u32 = 121;
const STACKS_BINDING: u32 = 122;
/// The bake's span in the render diagnostics (diagnostics.rs `log_render_breakdown`).
const PASS_NAME: &str = "ec_terrain_stack_bake";
/// A job's limits: its base's payload in the low bits, its last pass's above them (coverage_bake.wesl
/// `EC_BAKE_LIMIT_BITS`).
pub(super) const LIMIT_BITS: u32 = u16::BITS;
/// A job's count of the pages its stacks need (coverage_bake.wesl `ec_bake_needed`).
const NEEDED_BYTES: u64 = size_of::<u32>() as u64;

/// A chunk to bake (coverage_bake.wesl `EcBakeJob`): the chunk, its map, its bases' limits (`LIMIT_BITS`), and the
/// pages the cache gave it, the first the one the bases name.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(super) struct BakeJob {
    chunk: [u32; 2],
    map: u32,
    limits: u32,
    page_count: u32,
    pages: [u32; MAX_CHUNK_PAGES],
}

impl BakeJob {
    pub(super) fn new(chunk: UVec2, map: u32, limits: [u16; 2], pages: &[u32]) -> Self {
        let mut job = Self { chunk: chunk.to_array(), map, limits: u32::from(limits[0]) | u32::from(limits[1]) << LIMIT_BITS,
            page_count: pages.len() as u32, pages: [0; MAX_CHUNK_PAGES] };
        job.pages[..pages.len()].copy_from_slice(pages);
        job
    }

    fn chunk(&self) -> UVec2 {
        UVec2::from_array(self.chunk)
    }

    fn pages(&self) -> &[u32] {
        &self.pages[..self.page_count as usize]
    }
}

/// A frame's bakes, by their sequence numbers, and what they read: the land atlas as of `atlas_revision`, its params and
/// texture, and the land page lookup.
pub(super) struct BakeBatch {
    jobs: Vec<BakeJob>,
    sequences: Vec<u64>,
    pub atlas_revision: u64,
    atlas_params: AtlasParams,
    atlas: AssetId<Image>,
    lookup: AssetId<Image>,
}

impl BakeBatch {
    /// `textures`: the atlas's texture and the land page lookup.
    pub(super) fn new(atlas_revision: u64, atlas_params: AtlasParams, textures: [AssetId<Image>; 2]) -> Self {
        Self { jobs: Vec::new(), sequences: Vec::new(), atlas_revision, atlas_params, atlas: textures[0],
            lookup: textures[1] }
    }

    pub(super) fn push(&mut self, job: BakeJob, sequence: u64) {
        self.jobs.push(job);
        self.sequences.push(sequence);
    }

    pub(super) fn len(&self) -> usize {
        self.jobs.len()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.jobs.is_empty()
    }
}

/// What the render world tells the cache of a bake, by its sequence number, and its chunk.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum BakeReport {
    /// It ran: its pages hold its chunk's stacks.
    Ran(u64, UVec2),
    /// It did not run, and its pages hold what they held: the atlas changed after the cache asked for it, or its
    /// pipeline or a texture it reads or writes was not ready.
    Dropped(u64, UVec2),
    /// The pages its stacks need: the corners of those beyond the pages it had got no layers (coverage_bake.wesl).
    Needed(u64, UVec2, u32),
}

/// Shared by the cache and the render world: the bakes the cache asked for and Extract has yet to take, whether the
/// bake's pipeline is compiled, and the reports on the bakes.
#[derive(Default)]
pub(super) struct BakeChannel {
    batch: Mutex<Option<BakeBatch>>,
    pipeline_ready: AtomicBool,
    reports: Mutex<Vec<BakeReport>>,
}

impl BakeChannel {
    /// Hands this frame's bakes to the render world, dropping any it has not taken.
    pub(super) fn send(&self, batch: BakeBatch) {
        if let Some(old) = self.batch.lock().unwrap().replace(batch) { self.drop_batch(&old); }
    }

    pub(super) fn take_batch(&self) -> Option<BakeBatch> {
        self.batch.lock().unwrap().take()
    }

    pub(super) fn pipeline_ready(&self) -> bool {
        self.pipeline_ready.load(Ordering::Relaxed)
    }

    pub(super) fn take_reports(&self) -> Vec<BakeReport> {
        std::mem::take(&mut *self.reports.lock().unwrap())
    }

    pub(super) fn report(&self, reports: impl IntoIterator<Item = BakeReport>) {
        self.reports.lock().unwrap().extend(reports);
    }

    pub(super) fn drop_batch(&self, batch: &BakeBatch) {
        self.report(batch.jobs.iter().zip(&batch.sequences).map(|(job, &sequence)| BakeReport::Dropped(sequence, job.chunk())));
    }
}

/// A dispatch's counts of the pages its bakes' stacks need, mapped once the GPU has run it, with its bakes.
struct Readback {
    buffer: Buffer,
    bakes: Vec<(u64, UVec2)>,
}

/// The bakes to run this frame, extracted with the cache's channel and texture (runtime.rs `sys_extract_bakes`), and
/// the counts of pages to read back.
#[derive(Resource, Default)]
pub(crate) struct RenderStackBakes {
    pub(super) channel: Option<Arc<BakeChannel>>,
    pub(super) stacks: Option<AssetId<Image>>,
    pub(super) batch: Option<BakeBatch>,
    readbacks: Vec<Readback>,
    mapping: Arc<AtomicUsize>,
}

#[derive(Resource)]
pub(crate) struct StackBakePipeline {
    layout: BindGroupLayoutDescriptor,
    id: CachedComputePipelineId,
}

pub(crate) fn init_pipeline(mut commands: Commands, asset_server: Res<AssetServer>, pipeline_cache: Res<PipelineCache>) {
    let layout = BindGroupLayoutDescriptor::new("ec_terrain_stack_bake_layout", &BindGroupLayoutEntries::with_indices(
        ShaderStages::COMPUTE, (
            (TILE_META_ATLAS_BINDING, texture_2d_array(TextureSampleType::Uint)),
            (ATLAS_PARAMS_BINDING, uniform_buffer::<AtlasParams>(false)),
            (LAND_PAGE_LOOKUP_BINDING, texture_2d(TextureSampleType::Uint)),
            (JOBS_BINDING, storage_buffer_read_only_sized(false, None)),
            (NEEDED_BINDING, storage_buffer_sized(false, None)),
            (STACKS_BINDING, texture_storage_2d_array(TextureFormat::Rgba32Uint, StorageTextureAccess::WriteOnly)),
        )));
    let mut groups = vec![BindGroupLayoutDescriptor::default(); BAKE_GROUP];
    groups.push(layout.clone());
    let id = pipeline_cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some(PASS_NAME.into()), layout: groups, shader: asset_server.load(SHADER),
        entry_point: Some(ENTRY_POINT.into()),
        // The bake writes each workgroup variable before it reads it.
        zero_initialize_workgroup_memory: false, ..default()
    });
    commands.insert_resource(StackBakePipeline { layout, id });
}

/// Runs this frame's bakes, before the land draws: after the atlas's uploads (`sys_render_upload_tile_atlas`, in
/// `RenderSystems::Queue`), and after the bases and the cache's texture are prepared, unpublishing the chunks whose
/// pages the bakes reuse and growing the texture to their layers (runtime.rs, publication). A bake whose pages lie in
/// layers the texture doesn't hold yet, its asset preparation lagging, is dropped, and asked for again.
pub(crate) fn sys_dispatch(
    mut bakes: ResMut<RenderStackBakes>, pipeline: Option<Res<StackBakePipeline>>, pipeline_cache: Res<PipelineCache>,
    gpu_images: Res<RenderAssets<GpuImage>>, device: Res<RenderDevice>, queue: Res<RenderQueue>,
    mut render_context: RenderContext,
) {
    let Some(channel) = bakes.channel.clone() else { return; };
    let compute = pipeline.as_ref().and_then(|pipeline| pipeline_cache.get_compute_pipeline(pipeline.id));
    channel.pipeline_ready.store(compute.is_some(), Ordering::Relaxed);
    let Some(batch) = bakes.batch.take() else { return; };
    let stacks = bakes.stacks.and_then(|id| gpu_images.get(id));
    let (Some(pipeline), Some(compute), Some(atlas), Some(lookup), Some(stacks)) =
        (pipeline, compute, gpu_images.get(batch.atlas), gpu_images.get(batch.lookup), stacks) else {
        channel.drop_batch(&batch);
        return;
    };
    let size = stacks.texture_descriptor.size;
    let mut reports = Vec::with_capacity(batch.jobs.len());
    let mut jobs = Vec::with_capacity(batch.jobs.len());
    let mut ran = Vec::with_capacity(batch.jobs.len());
    for (job, &sequence) in batch.jobs.iter().zip(&batch.sequences) {
        if size.width == LAYER_SIDE && job.pages().iter().all(|&page| page_origin(page).0 < size.depth_or_array_layers) {
            jobs.push(*job);
            ran.push((sequence, job.chunk()));
            reports.push(BakeReport::Ran(sequence, job.chunk()));
        } else {
            reports.push(BakeReport::Dropped(sequence, job.chunk()));
        }
    }
    if jobs.is_empty() {
        channel.report(reports);
        return;
    }
    let mut params = UniformBuffer::from(batch.atlas_params);
    params.write_buffer(&device, &queue);
    let Some(params) = params.binding() else {
        channel.drop_batch(&batch);
        return;
    };
    let job_buffer = device.create_buffer_with_data(&BufferInitDescriptor {
        label: Some("ec_terrain_stack_bake_jobs"), contents: bytemuck::cast_slice(&jobs), usage: BufferUsages::STORAGE,
    });
    let needed_bytes = NEEDED_BYTES * jobs.len() as u64;
    let needed = device.create_buffer(&BufferDescriptor {
        label: Some("ec_terrain_stack_bake_needed"), size: needed_bytes,
        usage: BufferUsages::STORAGE | BufferUsages::COPY_SRC, mapped_at_creation: false,
    });
    let readback = device.create_buffer(&BufferDescriptor {
        label: Some("ec_terrain_stack_bake_readback"), size: needed_bytes,
        usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST, mapped_at_creation: false,
    });
    let bind_group = device.create_bind_group("ec_terrain_stack_bake", &pipeline_cache.get_bind_group_layout(&pipeline.layout),
        &BindGroupEntries::with_indices((
            (TILE_META_ATLAS_BINDING, &atlas.texture_view),
            (ATLAS_PARAMS_BINDING, params),
            (LAND_PAGE_LOOKUP_BINDING, &lookup.texture_view),
            (JOBS_BINDING, job_buffer.as_entire_binding()),
            (NEEDED_BINDING, needed.as_entire_binding()),
            (STACKS_BINDING, &stacks.texture_view),
        )));
    let empty = device.create_bind_group("ec_terrain_stack_bake_empty",
        &pipeline_cache.get_bind_group_layout(&BindGroupLayoutDescriptor::default()), &[]);
    let diagnostics = render_context.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let encoder = render_context.command_encoder();
    {
        let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor { label: Some(PASS_NAME), timestamp_writes: None });
        let pass_span = diagnostics.pass_span(&mut pass, PASS_NAME);
        pass.set_pipeline(compute);
        for group in 0..BAKE_GROUP { pass.set_bind_group(group as u32, &empty, &[]); }
        pass.set_bind_group(BAKE_GROUP as u32, &bind_group, &[]);
        pass.dispatch_workgroups(jobs.len() as u32, 1, 1);
        pass_span.end(&mut pass);
    }
    encoder.copy_buffer_to_buffer(&needed, 0, &readback, 0, needed_bytes);
    bakes.readbacks.push(Readback { buffer: readback, bakes: ran });
    channel.report(reports);
}

/// Maps this frame's counts of pages once its commands are submitted, and reports them when the GPU has run them.
pub(crate) fn sys_map_readbacks(mut bakes: ResMut<RenderStackBakes>, device: Res<RenderDevice>) {
    let Some(channel) = bakes.channel.clone() else { return; };
    for Readback { buffer, bakes: ran } in std::mem::take(&mut bakes.readbacks) {
        let (mapped, mapping, channel) = (buffer.clone(), bakes.mapping.clone(), channel.clone());
        bakes.mapping.fetch_add(1, Ordering::Relaxed);
        buffer.slice(..).map_async(MapMode::Read, move |result| {
            if result.is_ok() && let Ok(bytes) = mapped.slice(..).get_mapped_range() {
                let needed: &[u32] = bytemuck::cast_slice(&bytes);
                channel.report(ran.iter().zip(needed)
                    .map(|(&(sequence, chunk), &pages)| BakeReport::Needed(sequence, chunk, pages)));
            }
            mapped.unmap();
            mapping.fetch_sub(1, Ordering::Relaxed);
        });
    }
    // Pump the callbacks while counts are in flight, without waiting for the GPU.
    if bakes.mapping.load(Ordering::Relaxed) != 0 { let _ = device.poll(wgpu::PollType::Poll); }
}
