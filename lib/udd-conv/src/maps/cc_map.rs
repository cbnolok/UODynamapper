//! Build-time support for `mapX.uddp`.
//!
//! This module converts Classic Client `mapX.mul` files into UODynamapper's
//! runtime format.
//!
//! The goal is to store each 32x32 map chunk as a separate entry in a `.uddp`
//! package, using a format that matches the GPU's metadata atlas:
//! - Each package chunk is 1024 tiles, laid out as a 32x32 texel grid.
//! - Each tile is stored as a 4-byte `Rg16u` (matching the shader's `TileUniform`).
//! - `Rg16u.r`: Initialized with the Classic `tile_id`.
//! - `Rg16u.g`: Initialized with the biased z, `(z + 128) mod 2^16` ([`encode_map_cell_z`]).
//!
//! //! At runtime, the loader only needs to replace the `r` field with the actual
//! GPU texture layer and pack the z with the mode bits, without re-parsing the
//! variable-length or misaligned original formats.
//!
//! ### Binary Specification (Map Chunk)
//!
//! Each file entry in the `mapX.uddp` package (Data Type: `Map`) contains a raw
//! byte array representing a 32x32 grid of tiles (1024 tiles total).
//!
//! **Structure**: `[Rg16u; 1024]`
//! **Total Size**: 4,096 bytes before compression (plain Zstd, see [`ChunkCompression`]).
//!
//! **Rg16u Memory Layout**:
//! | Offset | Size | Name | Content |
//! | :--- | :--- | :--- | :--- |
//! | 0 | 2 | `r` | **Graphic ID** (Classic Client 16-bit land ID). |
//! | 2 | 2 | `g` | **Z Biased**: `(z + 128) mod 2^16`, z within the world's 10-bit range. For the `i8` z of the client files this is the biased byte and a zero high byte. |
//!
//! Note: The `r` field is overwritten by the engine at runtime with the physical
//! texture array layer after the page is resolved.
//!
//! The final `UMAP` record also carries the lowest and highest z of the map's land and statics.

use color_eyre::eyre::{self};
use crate::progress::{ProgressBar, ProgressStyle};
use std::path::{Path, PathBuf};

use crate::chunk_compression::{ChunkCompression, MAP_CHUNK_ZSTD_LEVEL};
use crate::classic_patches::ClassicPatchOptions;
use crate::classic_sources::{resolve_classic_map_source, SourceFormatPreference};
use crate::package_progress::build_and_write_package;
use log::info;
use udd_assets::map_metadata::{encode_map_cell_z, encode_map_package_metadata, MapPackageMetadata, MapZBounds};
use udd_container::{AddFileRequest, CompressionFlag, DataType, LookupMode, UddpBuilder};
use uocf::world_z::world_z;

// We need Rg16u from dynamapper, but uddconv doesn't depend on dynamapper.
// We'll redefine a compatible struct here or use a raw [u8; 4].
// Since this is a build-time tool, we just need to match the packing logic.

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Rg16u {
    r: u16,
    g: u16,
}

impl Rg16u {
    /// A package cell: the tile ID and the biased z (see the module documentation). The runtime
    /// (`tile_atlas::Rg16u::pack` in the dynamapper crate) repacks the z with the texture source mode and the wet flag.
    const fn package_cell(tile_id: u16, z: i16) -> Self {
        Self { r: tile_id, g: encode_map_cell_z(z) }
    }
}

const PACKAGE_CHUNK_BLOCK_DIM: u32 = 4;
const PACKAGE_CHUNK_TILE_DIM: usize = 32;
const PACKAGE_CHUNK_TEXEL_COUNT: usize = PACKAGE_CHUNK_TILE_DIM * PACKAGE_CHUNK_TILE_DIM;

pub struct CcMapBuildSummary {
    pub map_id: u32,
    pub chunk_count: u32,
    pub width_blocks: u32,
    pub height_blocks: u32,
    pub width_chunks: u32,
    pub height_chunks: u32,
}

pub fn convert_map_mul_to_uddp_from_sources(
    source_dirs: &[PathBuf],
    output_path: &Path,
    map_id: u32,
    preference: SourceFormatPreference,
) -> eyre::Result<CcMapBuildSummary> {
    convert_map_mul_to_uddp_from_sources_with_patches(
        source_dirs,
        output_path,
        map_id,
        preference,
        &ClassicPatchOptions::NONE,
        ChunkCompression::default(),
    )
}

pub fn convert_map_mul_to_uddp_from_sources_with_patches(
    source_dirs: &[PathBuf],
    output_path: &Path,
    map_id: u32,
    preference: SourceFormatPreference,
    patch_options: &ClassicPatchOptions,
    chunk_compression: ChunkCompression,
) -> eyre::Result<CcMapBuildSummary> {
    let map_source = resolve_classic_map_source(source_dirs, map_id, preference, patch_options)?;

    info!(
        "Converting map {} ({}) to {}",
        map_id,
        map_source.format.label(),
        output_path.display()
    );
    println!(
        "Using CC map{} source file ({}): {}",
        map_id,
        map_source.format.label(),
        map_source.path.display()
    );

    let mut plane = map_source.load_plane(source_dirs, patch_options)?;

    let width_blocks = plane.size_blocks.width;
    let height_blocks = plane.size_blocks.height;
    let width_chunks = width_blocks.div_ceil(PACKAGE_CHUNK_BLOCK_DIM);
    let height_chunks = height_blocks.div_ceil(PACKAGE_CHUNK_BLOCK_DIM);
    let total_chunks = width_chunks * height_chunks;

    let mut builder = UddpBuilder::new(LookupMode::DenseId);
    let mut z_bounds: Option<MapZBounds> = None;

    let pb = ProgressBar::new(total_chunks as u64);
    pb.set_style(
        ProgressStyle::default_bar()
            .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {pos}/{len} chunks ({eta})")
            .unwrap()
            .progress_chars("#>-"),
    );

    for chunk_x in 0..width_chunks {
        for chunk_y in 0..height_chunks {
            let block_origin_x = chunk_x * PACKAGE_CHUNK_BLOCK_DIM;
            let block_origin_y = chunk_y * PACKAGE_CHUNK_BLOCK_DIM;
            let block_end_x = (block_origin_x + PACKAGE_CHUNK_BLOCK_DIM).min(width_blocks);
            let block_end_y = (block_origin_y + PACKAGE_CHUNK_BLOCK_DIM).min(height_blocks);

            let mut block_positions = Vec::with_capacity(PACKAGE_CHUNK_TEXEL_COUNT / 64);
            for block_x in block_origin_x..block_end_x {
                for block_y in block_origin_y..block_end_y {
                    block_positions.push(uocf::classic::map::MapBlockRelPos {
                        x: block_x,
                        y: block_y,
                    });
                }
            }

            plane.load_blocks(&mut block_positions)?;

            let mut texels = [Rg16u { r: 0, g: 0 }; PACKAGE_CHUNK_TEXEL_COUNT];
            for &pos in &block_positions {
                let block = plane
                    .block(pos)
                    .ok_or_else(|| eyre::eyre!("failed to load block at {},{}", pos.x, pos.y))?;
                let block_base_x = ((pos.x - block_origin_x) * 8) as usize;
                let block_base_y = ((pos.y - block_origin_y) * 8) as usize;

                for (cell_index, cell) in block.cells.iter().enumerate() {
                    let local_x = cell_index & 7;
                    let local_y = cell_index >> 3;
                    let texel_index = (block_base_y + local_y) * PACKAGE_CHUNK_TILE_DIM
                        + (block_base_x + local_x);
                    let z = world_z(cell.z.into())
                        .map_err(|error| eyre::eyre!("cell {cell_index} of block {},{}: {error}", pos.x, pos.y))?;
                    z_bounds.get_or_insert(MapZBounds::of(z)).include(z);
                    texels[texel_index] = Rg16u::package_cell(cell.id, z);
                }
            }

            let chunk_index = chunk_x * height_chunks + chunk_y;
            builder.add_file(AddFileRequest {
                data_type: DataType::Map as u8,
                compression: chunk_compression.flag(MAP_CHUNK_ZSTD_LEVEL),
                width: 0,
                height: 0,
                virtual_path: None,
                path_hash64: None,
                id: Some(chunk_index),
                data: bytemuck::cast_slice(&texels),
            })?;

            plane.evict_idle_blocks(std::time::Duration::from_secs(0));
            pb.inc(1);
        }
    }

    pb.finish_with_message("Map chunks packed");

    let mut z_bounds = z_bounds.ok_or_else(|| eyre::eyre!("map {map_id} has no cells"))?;
    if map_source.facet.statics_files().is_ok() {
        let statics = map_source.load_statics_reader(source_dirs, width_blocks * 8, height_blocks * 8, patch_options)?;
        statics.load_all()?.tiles.iter().for_each(|tile| z_bounds.include(tile.z()));
    } else {
        println!("No statics for map{map_id}: its z bounds are the land's");
    }
    println!("Map{map_id} z bounds (land and statics): {}..={}", z_bounds.min, z_bounds.max);

    let metadata = encode_map_package_metadata(MapPackageMetadata::new(
        map_id,
        width_blocks * 8,
        height_blocks * 8,
        total_chunks,
        z_bounds,
    ));
    builder.add_file(AddFileRequest {
        data_type: DataType::Metadata as u8,
        compression: CompressionFlag::None,
        width: width_blocks * 8,
        height: height_blocks * 8,
        virtual_path: None,
        path_hash64: None,
        id: Some(total_chunks),
        data: &metadata,
    })?;

    build_and_write_package(builder, output_path)?;

    Ok(CcMapBuildSummary {
        map_id,
        chunk_count: total_chunks,
        width_blocks,
        height_blocks,
        width_chunks,
        height_chunks,
    })
}
