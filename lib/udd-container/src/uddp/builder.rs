//! Package builder implementation.
//!
//! This module owns the write path for runtime packages and the compression
//! policy used during package construction. The policy code is intentionally
//! colocated with the builder so the reasoning about when a file is stored raw,
//! compressed with plain Zstd, or compressed with a trained dictionary remains
//! next to the code that serializes the final package image.

use std::borrow::Borrow;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use rayon::prelude::*;
use xxhash_rust::xxh64::Xxh64;

use super::support::{
    bc7_fields_lz4_hc_compress, bc7_fields_zstd_compress, lz4_hc_compress, patch_header_package_hash64, zstd_compress, zstd_compress_level, zstd_compress_level_parallel,
    zstd_compress_parallel, zstd_compress_strips, zstd_default_level, zstd_compress_with_dict, zstd_compress_with_dict_parallel,
};
use super::*;

const DICT_TRAIN_MIN_SAMPLE_BYTES: usize = 128;
const DICT_TRAIN_AUTO_MAX_SAMPLE_BYTES: usize = 48 * 1024;
const DICT_TRAIN_MAX_SAMPLE_COUNT: usize = 1024;
const DICT_TRAIN_MAX_TOTAL_BYTES: usize = 8 * 1024 * 1024;
const PARALLEL_ZSTD_MIN_BYTES: usize = 10 * 1024 * 1024;
/// Write buffer of package files written straight to disk.
pub(super) const PACKAGE_FILE_WRITE_BUFFER_BYTES: usize = 8 * 1024 * 1024;
/// Package hash seed, matching `canonical_package_hash64`.
const PACKAGE_HASH_SEED: u64 = 0;

pub(super) type CancelCheck<'a> = Option<&'a (dyn Fn() -> bool + Sync)>;

pub(super) fn check_cancelled(cancel: CancelCheck<'_>) -> Result<(), BuildError> {
    if cancel.is_some_and(|check| check()) {
        return Err(BuildError::Cancelled);
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PendingKey {
    PathHash(u64),
    Id(u32),
}

#[derive(Debug, Clone)]
pub(super) struct PendingFile {
    key: PendingKey,
    data_type: u8,
    pub(super) compression: CompressionFlag,
    width: u32,
    height: u32,
    raw_data: Vec<u8>,
}

#[derive(Debug, Clone)]
pub(super) struct BuiltDictionary {
    data_type: u8,
    codec: Codec,
    bytes: Vec<u8>,
}

#[derive(Debug, Clone)]
pub(super) struct BuiltFile {
    key: PendingKey,
    data_type: u8,
    codec: Codec,
    /// A Zstd payload stored as independent frames, marked in its Meta32.
    independent_frames: bool,
    raw_size: u32,
    pub(super) encoded_payload: Vec<u8>,
}

impl BuiltFile {
    pub(super) fn layout(&self) -> FileLayout {
        FileLayout {
            key: self.key,
            data_type: self.data_type,
            codec: self.codec,
            independent_frames: self.independent_frames,
            raw_size: self.raw_size,
            stored_size: self.encoded_payload.len() as u32,
        }
    }
}

/// A path-addressed entry for [`UddpBuilder::write_with_compressed_entries`], compressed by its own
/// [`CompressionFlag`] as `add_file` compresses it, its raw bytes dropped: a caller making many entries holds only
/// their stored bytes until the write.
#[derive(Debug, Clone)]
pub struct CompressedEntry(BuiltFile);

impl CompressedEntry {
    /// Compresses `entry`. A flag that needs a type dictionary is refused, since the package written to keeps the
    /// dictionaries of its base, trained without the new entries.
    pub fn new(entry: AddOwnedFileRequest) -> Result<Self, BuildError> {
        if entry.compression == CompressionFlag::ZstdDict {
            return Err(BuildError::MissingDictionaryForType(entry.data_type));
        }
        let mut next_dense_id = 0;
        let pending = make_pending_file(LookupMode::VirtualPathHash, &mut next_dense_id, entry.data_type,
            entry.compression, entry.width, entry.height, entry.virtual_path.as_deref(), entry.path_hash64, entry.id,
            entry.data)?;
        compress_file_owned(pending, &HashMap::new()).map(Self)
    }

    /// The bytes the entry takes stored.
    pub fn stored_len(&self) -> usize {
        self.0.encoded_payload.len()
    }
}

/// Key, encoding and sizes of one stored payload: what the package head needs to locate it.
#[derive(Debug, Clone, Copy)]
pub(super) struct FileLayout {
    key: PendingKey,
    data_type: u8,
    codec: Codec,
    independent_frames: bool,
    raw_size: u32,
    pub(super) stored_size: u32,
}

/// Writer that feeds every written byte to the package hash.
pub(super) struct HashingWriter<W> {
    inner: W,
    state: Xxh64,
}

impl<W: Write> HashingWriter<W> {
    pub(super) fn new(inner: W) -> Self {
        Self {
            inner,
            state: Xxh64::new(PACKAGE_HASH_SEED),
        }
    }

    /// The inner writer and the hash of everything written through this writer.
    pub(super) fn finish(self) -> (W, u64) {
        (self.inner, self.state.digest())
    }
}

impl<W: Write> Write for HashingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let written = self.inner.write(buf)?;
        self.state.update(&buf[..written]);
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

#[derive(Debug, Clone)]
struct BuildPlan {
    dictionaries: Vec<BuiltDictionary>,
    files: Vec<BuiltFile>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum BuildProgressPhase {
    TrainingDictionaries,
    CompressingFiles,
    Assembling,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BuildProgress {
    pub phase: BuildProgressPhase,
    pub completed: usize,
    pub total: usize,
    pub active_file: Option<BuildProgressFile>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BuildProgressFile {
    pub index: usize,
    pub total: usize,
    pub compression: CompressionFlag,
    pub raw_size: usize,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CompressionSummary {
    pub raw: usize,
    pub zstd_no_dict: usize,
    pub zstd_dict: usize,
    pub lz4_hc: usize,
    pub zstd_or_lz4_hc: usize,
    pub bc7_fields_zstd: usize,
    pub bc7_fields_lz4_hc: usize,
    pub auto: usize,
}

impl CompressionSummary {
    /// Count one file requesting `compression`.
    pub(super) fn add(&mut self, compression: CompressionFlag) {
        match compression {
            CompressionFlag::None => self.raw += 1,
            CompressionFlag::ZstdNoDict
            | CompressionFlag::ZstdNoDictLevel(_)
            | CompressionFlag::ZstdStripsLevel { .. }
            | CompressionFlag::ZstdStripsWhenWorthLevel { .. } => self.zstd_no_dict += 1,
            CompressionFlag::ZstdDict => self.zstd_dict += 1,
            CompressionFlag::Lz4Hc => self.lz4_hc += 1,
            CompressionFlag::ZstdOrLz4HcLevel { .. } => self.zstd_or_lz4_hc += 1,
            CompressionFlag::Bc7FieldsZstdLevel(_) => self.bc7_fields_zstd += 1,
            CompressionFlag::Bc7FieldsLz4Hc => self.bc7_fields_lz4_hc += 1,
            CompressionFlag::Auto => self.auto += 1,
        }
    }
}

/// Validate one logical file and derive its lookup key.
pub(super) fn make_pending_file(
    lookup_mode: LookupMode,
    next_dense_id: &mut u32,
    data_type: u8,
    compression: CompressionFlag,
    width: u32,
    height: u32,
    virtual_path: Option<&str>,
    path_hash64: Option<u64>,
    id: Option<u32>,
    raw_data: Vec<u8>,
) -> Result<PendingFile, BuildError> {
    if data_type as usize >= MAX_TYPES {
        return Err(BuildError::InvalidType(data_type));
    }

    if raw_data.len() > MAX_RAW_FILE_SIZE as usize {
        return Err(BuildError::FileTooLarge(raw_data.len() as u64));
    }

    let key = match lookup_mode {
        LookupMode::VirtualPathHash => {
            let hash = if let Some(hash) = path_hash64 {
                hash
            } else if let Some(path) = virtual_path {
                xxh64_virtual_path(path)
            } else {
                return Err(BuildError::MissingPathForPathMode);
            };
            PendingKey::PathHash(hash)
        }
        LookupMode::DenseId => {
            let id = id.unwrap_or(*next_dense_id);
            *next_dense_id = id.saturating_add(1);
            PendingKey::Id(id)
        }
        LookupMode::SparseId => PendingKey::Id(id.ok_or(BuildError::MissingIdForSparseMode)?),
    };

    Ok(PendingFile {
        key,
        data_type,
        compression,
        width,
        height,
        raw_data,
    })
}

/// Builder for runtime `.uddp` containers.
///
/// The builder collects logical files first and decides on physical encoding
/// only during `build()`. This makes it possible to:
/// - derive trained dictionaries from the full set of same-type samples
/// - validate key uniqueness only once, with full visibility over all files
/// - emit offsets deterministically in a single pass after compression choices
///   have been finalized
pub struct UddpBuilder {
    lookup_mode: LookupMode,
    files: Vec<PendingFile>,
    next_dense_id: u32,
}

impl UddpBuilder {
    /// Create a builder for one logical lookup mode.
    pub fn new(lookup_mode: LookupMode) -> Self {
        Self {
            lookup_mode,
            files: Vec::new(),
            next_dense_id: 0,
        }
    }

    /// Add one logical file to the package.
    ///
    /// The builder accepts either raw virtual paths or already-computed path
    /// hashes for path-addressed packages. The latter is important when tooling
    /// is rebuilding packages from a package image that never stored original
    /// path strings.
    pub fn add_file(&mut self, req: AddFileRequest<'_>) -> Result<(), BuildError> {
        self.add_pending_file(
            req.data_type,
            req.compression,
            req.width,
            req.height,
            req.virtual_path,
            req.path_hash64,
            req.id,
            req.data.to_vec(),
        )
    }

    /// Add one owned logical file to the package without copying the payload.
    pub fn add_owned_file(&mut self, req: AddOwnedFileRequest) -> Result<(), BuildError> {
        self.add_pending_file(
            req.data_type,
            req.compression,
            req.width,
            req.height,
            req.virtual_path.as_deref(),
            req.path_hash64,
            req.id,
            req.data,
        )
    }

    fn add_pending_file(
        &mut self,
        data_type: u8,
        compression: CompressionFlag,
        width: u32,
        height: u32,
        virtual_path: Option<&str>,
        path_hash64: Option<u64>,
        id: Option<u32>,
        raw_data: Vec<u8>,
    ) -> Result<(), BuildError> {
        let file = make_pending_file(
            self.lookup_mode,
            &mut self.next_dense_id,
            data_type,
            compression,
            width,
            height,
            virtual_path,
            path_hash64,
            id,
            raw_data,
        )?;
        self.files.push(file);

        Ok(())
    }

    pub fn compression_summary(&self) -> CompressionSummary {
        let mut summary = CompressionSummary::default();
        for file in &self.files {
            summary.add(file.compression);
        }
        summary
    }

    /// Build the final package image.
    pub fn build(&mut self) -> Result<Vec<u8>, BuildError> {
        self.build_with_progress(|_| {})
    }

    /// Build the final package image while reporting coarse progress for the
    /// expensive compression and assembly passes.
    pub fn build_with_progress<F>(&mut self, mut progress: F) -> Result<Vec<u8>, BuildError>
    where
        F: FnMut(BuildProgress),
    {
        let plan = self.plan_build_with_progress(&mut progress)?;
        self.emit_package_with_progress(plan, &mut progress)
    }

    /// Consume the builder and build the final package image.
    ///
    /// This is preferable for one-shot package construction because raw pending
    /// payloads can be moved into raw/fallback outputs and dropped before final
    /// package assembly.
    pub fn into_bytes(self) -> Result<Vec<u8>, BuildError> {
        self.into_bytes_with_progress(|_| {})
    }

    /// Consume the builder and build the final package image while reporting
    /// coarse progress for the expensive compression and assembly passes.
    pub fn into_bytes_with_progress<F>(mut self, mut progress: F) -> Result<Vec<u8>, BuildError>
    where
        F: FnMut(BuildProgress),
    {
        let files = std::mem::take(&mut self.files);
        let plan = plan_build_consuming_with_progress(files, &mut progress, None)?;
        self.emit_package_with_progress(plan, &mut progress)
    }

    /// Consume the builder and write the package to `path`.
    ///
    /// The written bytes match `into_bytes()`, but the package image is never
    /// held in memory as a whole: each payload is written and dropped in turn.
    /// The package is written beside `path` and moved over it once complete, so
    /// a failed or cancelled build leaves the file at `path` as it was.
    pub fn into_file(self, path: impl AsRef<Path>) -> Result<(), BuildError> {
        self.into_file_with_progress(path, |_| {})
    }

    /// Consume the builder and write the package to `path` while reporting
    /// coarse progress for the expensive compression and assembly passes.
    pub fn into_file_with_progress<F>(
        self,
        path: impl AsRef<Path>,
        progress: F,
    ) -> Result<(), BuildError>
    where
        F: FnMut(BuildProgress),
    {
        self.write_file(path.as_ref(), progress, None)
    }

    /// Check for cancellation during planning and compression, before opening the destination for assembly.
    /// Once assembly starts, finish writing the package even if cancellation is requested.
    pub fn into_file_with_control<F>(
        self,
        path: impl AsRef<Path>,
        progress: F,
        is_cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<(), BuildError>
    where
        F: FnMut(BuildProgress),
    {
        self.write_file(path.as_ref(), progress, Some(is_cancelled))
    }

    fn write_file<F>(mut self, path: &Path, mut progress: F, cancel: CancelCheck<'_>) -> Result<(), BuildError>
    where
        F: FnMut(BuildProgress),
    {
        let files = std::mem::take(&mut self.files);
        let plan = plan_build_consuming_with_progress(files, &mut progress, cancel)?;
        check_cancelled(cancel)?;
        let (partial, file) = PartialPackageFile::create(path)?;
        let mut writer = HashingWriter::new(BufWriter::with_capacity(
            PACKAGE_FILE_WRITE_BUFFER_BYTES,
            file,
        ));
        let head = self.emit_package_head(&plan, &mut progress)?;
        write_package_body(head, plan, &mut writer, &mut progress)?;
        let (writer, package_hash64) = writer.finish();
        patch_file_package_hash64(writer, package_hash64)?;
        partial.commit()
    }

    /// The package `base` with the files of `added` (path hash, data type, bytes) stored uncompressed after its own.
    /// `base`'s files and dictionaries are copied as stored, in payload order, not re-encoded: its entries read back
    /// unchanged and the new image is as deterministic as `base`. A nested package is added this way, to be read in
    /// place with [`UddpReader::open_section`].
    pub fn extend_package(base: &UddpReader, added: Vec<(u64, u8, Vec<u8>)>) -> Result<Vec<u8>, BuildError> {
        let to_build_error = |error: FormatError| BuildError::Io(std::io::Error::other(error.to_string()));
        let mut dictionaries = Vec::new();
        for (data_type, codec, _) in base.dictionary_records() {
            let bytes = base.dictionary_for_type(data_type).ok_or(BuildError::MissingDictionaryForType(data_type))?;
            dictionaries.push(BuiltDictionary { data_type, codec, bytes: bytes.to_vec() });
        }
        let mut records = base.records();
        records.sort_by_key(|record| unpack_offset40(record.locator.pos64));
        let mut files = Vec::with_capacity(records.len() + added.len());
        for record in records {
            files.push(BuiltFile {
                key: match record.key {
                    FileKey::PathHash(hash) => PendingKey::PathHash(hash),
                    FileKey::Id(id) => PendingKey::Id(id),
                },
                data_type: unpack_type(record.locator.meta32),
                codec: unpack_codec(record.locator.meta32),
                independent_frames: unpack_independent_frames(record.locator.meta32),
                raw_size: record.locator.raw_size,
                encoded_payload: base.locator_payload(&record.locator).map_err(to_build_error)?.to_vec(),
            });
        }
        for (path_hash64, data_type, data) in added {
            let raw_size = u32::try_from(data.len()).map_err(|_| BuildError::FileTooLarge(data.len() as u64))?;
            files.push(BuiltFile {
                key: PendingKey::PathHash(path_hash64),
                data_type,
                codec: Codec::None,
                independent_frames: false,
                raw_size,
                encoded_payload: data,
            });
        }
        Self::new(base.lookup_mode()).emit_package(BuildPlan { dictionaries, files })
    }

    /// Writes to `path` the path-addressed package `base` with the entries of `entries` (path hash, data type, bytes)
    /// stored uncompressed in place of `base`'s entries of the same path, or after its own when it has none. The other
    /// files and the dictionaries are copied as stored, in payload order, streamed from `base` to the file: replacing
    /// one small entry of a large package costs a copy of the package, without decoding or re-encoding its payloads.
    /// `path` must not be the file `base` reads. As with [`Self::into_file`], a failure leaves the file at `path` as it was.
    pub fn write_with_entries(base: &UddpReader, entries: &[(u64, u8, &[u8])], path: impl AsRef<Path>)
        -> Result<(), BuildError> {
        let built = entries.iter().map(|&(path_hash64, data_type, data)| {
            let size = u32::try_from(data.len()).map_err(|_| BuildError::FileTooLarge(data.len() as u64))?;
            Ok((FileLayout { key: PendingKey::PathHash(path_hash64), data_type, codec: Codec::None,
                independent_frames: false, raw_size: size, stored_size: size }, data))
        }).collect::<Result<Vec<_>, BuildError>>()?;
        Self::write_merged(base, &built, |_| false, path)
    }

    /// [`Self::write_with_entries`] with entries compressed ahead ([`CompressedEntry`]) and without the entries of
    /// `base` whose path hash `dropped` names: what a package rewritten with a section of its own replaced keeps.
    pub fn write_with_compressed_entries(base: &UddpReader, entries: &[CompressedEntry],
        dropped: impl Fn(u64) -> bool, path: impl AsRef<Path>) -> Result<(), BuildError> {
        let built = entries.iter().map(|entry| (entry.0.layout(), entry.0.encoded_payload.as_slice()))
            .collect::<Vec<_>>();
        Self::write_merged(base, &built, dropped, path)
    }

    /// Writes `base` with `entries` (path-hash keyed layouts and their stored bytes) in place of its entries of the
    /// same path or after its own, without those `dropped` names, the rest copied as stored.
    fn write_merged(base: &UddpReader, entries: &[(FileLayout, &[u8])], dropped: impl Fn(u64) -> bool,
        path: impl AsRef<Path>) -> Result<(), BuildError> {
        let to_build_error = |error: FormatError| BuildError::Io(std::io::Error::other(error.to_string()));
        if base.lookup_mode() != LookupMode::VirtualPathHash {
            return Err(BuildError::WrongKeyForLookupMode);
        }
        let mut dictionaries = Vec::new();
        for (data_type, codec, _) in base.dictionary_records() {
            let bytes = base.dictionary_for_type(data_type).ok_or(BuildError::MissingDictionaryForType(data_type))?;
            dictionaries.push(BuiltDictionary { data_type, codec, bytes: bytes.to_vec() });
        }
        let mut records = base.records();
        records.sort_by_key(|record| unpack_offset40(record.locator.pos64));
        // Each file's layout and where its stored bytes come from: `base`'s payload, or the entry of that index.
        let mut files: Vec<(FileLayout, Result<&[u8], usize>)> = Vec::with_capacity(records.len() + entries.len());
        let mut placed = vec![false; entries.len()];
        for record in records {
            let FileKey::PathHash(path_hash64) = record.key else { return Err(BuildError::WrongKeyForLookupMode) };
            if let Some(index) = entries.iter().position(|(layout, _)| layout.key == PendingKey::PathHash(path_hash64)) {
                files.push((entries[index].0, Err(index)));
                placed[index] = true;
                continue;
            }
            if dropped(path_hash64) {
                continue;
            }
            let payload = base.locator_payload(&record.locator).map_err(to_build_error)?;
            files.push((FileLayout {
                key: PendingKey::PathHash(path_hash64),
                data_type: unpack_type(record.locator.meta32),
                codec: unpack_codec(record.locator.meta32),
                independent_frames: unpack_independent_frames(record.locator.meta32),
                raw_size: record.locator.raw_size,
                stored_size: payload.len() as u32,
            }, Ok(payload)));
        }
        for (index, (layout, _)) in entries.iter().enumerate() {
            if !placed[index] {
                files.push((*layout, Err(index)));
            }
        }
        let layouts = files.iter().map(|(layout, _)| *layout).collect::<Vec<_>>();
        validate_keys(LookupMode::VirtualPathHash, &layouts)?;
        let head = serialize_package_head(LookupMode::VirtualPathHash, &dictionaries, &layouts)?;

        let (partial, file) = PartialPackageFile::create(path.as_ref())?;
        let mut writer = HashingWriter::new(BufWriter::with_capacity(PACKAGE_FILE_WRITE_BUFFER_BYTES, file));
        writer.write_all(&head).map_err(BuildError::Io)?;
        for dict in &dictionaries {
            writer.write_all(&dict.bytes).map_err(BuildError::Io)?;
        }
        for (_, source) in &files {
            let bytes = match *source {
                Ok(payload) => payload,
                Err(index) => entries[index].1,
            };
            writer.write_all(bytes).map_err(BuildError::Io)?;
        }
        let (writer, package_hash64) = writer.finish();
        patch_file_package_hash64(writer, package_hash64)?;
        partial.commit()
    }

    fn plan_build(&self) -> Result<BuildPlan, BuildError> {
        self.plan_build_with_progress(|_| {})
    }

    fn plan_build_with_progress<F>(&self, mut progress: F) -> Result<BuildPlan, BuildError>
    where
        F: FnMut(BuildProgress),
    {
        let dicts_by_type = train_dictionaries_with_progress(&self.files, &mut progress, None)?;

        progress(BuildProgress {
            phase: BuildProgressPhase::CompressingFiles,
            completed: 0,
            total: self.files.len(),
            active_file: None,
        });

        let compressed_files = compress_files_with_progress(
            &self.files,
            &dicts_by_type,
            |compression_progress| {
                progress(BuildProgress {
                    phase: BuildProgressPhase::CompressingFiles,
                    completed: compression_progress.completed,
                    total: self.files.len(),
                    active_file: compression_progress.active_file,
                });
            },
        )?;

        let mut files = Vec::with_capacity(compressed_files.len());
        for built_file in compressed_files {
            files.push(built_file);
        }

        let mut dictionaries = Vec::new();
        for (data_type, bytes) in dicts_by_type {
            dictionaries.push(BuiltDictionary {
                data_type,
                codec: Codec::ZstdTypeDict,
                bytes,
            });
        }
        dictionaries.sort_by_key(|dict| dict.data_type);

        Ok(BuildPlan { dictionaries, files })
    }

    fn emit_package(&self, plan: BuildPlan) -> Result<Vec<u8>, BuildError> {
        self.emit_package_with_progress(plan, |_| {})
    }

    fn emit_package_with_progress<F>(&self, plan: BuildPlan, mut progress: F) -> Result<Vec<u8>, BuildError>
    where
        F: FnMut(BuildProgress),
    {
        let head = self.emit_package_head(&plan, &mut progress)?;
        let package_size = head.len() as u64
            + plan.dictionaries.iter().map(|dict| dict.bytes.len() as u64).sum::<u64>()
            + plan.files.iter().map(|file| file.encoded_payload.len() as u64).sum::<u64>();
        let output_capacity = usize::try_from(package_size)
            .map_err(|_| BuildError::PackageTooLarge(package_size))?;
        let mut writer = HashingWriter::new(Vec::with_capacity(output_capacity));
        write_package_body(head, plan, &mut writer, progress)?;
        let (mut out, package_hash64) = writer.finish();
        patch_header_package_hash64(&mut out, package_hash64)?;
        Ok(out)
    }

    /// Validate the keys and serialize the package head of the planned payloads.
    fn emit_package_head<F>(&self, plan: &BuildPlan, mut progress: F) -> Result<Vec<u8>, BuildError>
    where
        F: FnMut(BuildProgress),
    {
        let layouts = plan.files.iter().map(BuiltFile::layout).collect::<Vec<_>>();
        validate_keys(self.lookup_mode, &layouts)?;

        let total_steps = assembly_step_count(plan.dictionaries.len(), layouts.len());
        progress(BuildProgress {
            phase: BuildProgressPhase::Assembling,
            completed: 0,
            total: total_steps,
            active_file: None,
        });
        let head = serialize_package_head(self.lookup_mode, &plan.dictionaries, &layouts)?;
        for completed in 1..=PACKAGE_HEAD_ASSEMBLY_STEPS {
            progress(BuildProgress {
                phase: BuildProgressPhase::Assembling,
                completed,
                total: total_steps,
                active_file: None,
            });
        }
        Ok(head)
    }
}

/// Assembly steps before the payloads: laying out the blobs, then writing the head.
pub(super) const PACKAGE_HEAD_ASSEMBLY_STEPS: usize = 2;

/// Assembly progress steps of a package: the head, then one per dictionary and file.
pub(super) fn assembly_step_count(dictionary_count: usize, file_count: usize) -> usize {
    PACKAGE_HEAD_ASSEMBLY_STEPS + dictionary_count + file_count
}

/// Serialize the header (with a zero package hash), the dictionary table and the
/// index of a package whose blob region holds `dictionaries` and then `files`,
/// in this order, right after the head.
pub(super) fn serialize_package_head(
    lookup_mode: LookupMode,
    dictionaries: &[BuiltDictionary],
    files: &[FileLayout],
) -> Result<Vec<u8>, BuildError> {
    let dict_table_offset = UddpHeader::SERIALIZED_SIZE as u64;
    let dict_table_size = (dictionaries.len() * UddpDictRef::SERIALIZED_SIZE) as u64;

    let index_offset = dict_table_offset + dict_table_size;
    let index_size = match lookup_mode {
        LookupMode::DenseId => (files.len() * UddpLocator::SERIALIZED_SIZE) as u64,
        LookupMode::VirtualPathHash => (files.len() * UddpPathEntry::SERIALIZED_SIZE) as u64,
        LookupMode::SparseId => (files.len() * UddpSparseIdEntry::SERIALIZED_SIZE) as u64,
    };

    let blob_offset = index_offset + index_size;
    if blob_offset >= MAX_PACKAGE_SIZE {
        return Err(BuildError::PackageTooLarge(blob_offset));
    }

    let mut dict_refs = Vec::with_capacity(dictionaries.len());
    let mut locator_records = Vec::with_capacity(files.len());
    let mut blob_cursor = blob_offset;

    for dict in dictionaries {
        dict_refs.push(UddpDictRef {
            data_type: dict.data_type,
            codec: dict.codec as u8,
            reserved0: 0,
            offset: blob_cursor,
            size: dict.bytes.len() as u32,
            reserved1: 0,
        });
        blob_cursor += dict.bytes.len() as u64;
    }

    for file in files {
        let stored_size = file.stored_size;
        let delta = file.raw_size - stored_size;
        let meta32 = pack_meta32(file.data_type, file.codec, delta, file.independent_frames);
        let pos64 = pack_pos64(blob_cursor, delta);
        locator_records.push((
            file.key,
            UddpLocator {
                raw_size: file.raw_size,
                meta32,
                pos64,
            },
        ));
        blob_cursor += stored_size as u64;
    }

    if blob_cursor > MAX_PACKAGE_SIZE {
        return Err(BuildError::PackageTooLarge(blob_cursor));
    }

    let header = UddpHeader {
        magic: UDDP_MAGIC,
        version_major: UDDP_VERSION_MAJOR,
        version_minor: UDDP_VERSION_MINOR,
        lookup_mode: lookup_mode as u8,
        reserved0: 0,
        dict_count: dictionaries.len() as u16,
        file_count: files.len() as u32,
        dict_table_offset,
        index_offset,
        blob_offset,
        package_hash64: 0,
    };

    let head_capacity = usize::try_from(blob_offset)
        .map_err(|_| BuildError::PackageTooLarge(blob_offset))?;
    let mut out = Vec::with_capacity(head_capacity);
    header.write_to(&mut out);
    for dict in &dict_refs {
        dict.write_to(&mut out);
    }

    match lookup_mode {
        LookupMode::DenseId => {
            let mut dense = vec![None; files.len()];
            for (key, locator) in &locator_records {
                let PendingKey::Id(id) = key else {
                    return Err(BuildError::WrongKeyForLookupMode);
                };
                let idx = *id as usize;
                if idx >= dense.len() {
                    return Err(BuildError::DenseIdGap);
                }
                dense[idx] = Some(*locator);
            }
            for locator in dense {
                locator.ok_or(BuildError::DenseIdGap)?.write_to(&mut out);
            }
        }
        LookupMode::VirtualPathHash => {
            let mut entries = Vec::with_capacity(locator_records.len());
            for (key, locator) in &locator_records {
                let PendingKey::PathHash(path_hash64) = key else {
                    return Err(BuildError::WrongKeyForLookupMode);
                };
                entries.push(UddpPathEntry {
                    path_hash64: *path_hash64,
                    locator: *locator,
                });
            }
            entries.sort_by_key(|entry| entry.path_hash64);
            for entry in &entries {
                entry.write_to(&mut out);
            }
        }
        LookupMode::SparseId => {
            let mut entries = Vec::with_capacity(locator_records.len());
            for (key, locator) in &locator_records {
                let PendingKey::Id(id) = key else {
                    return Err(BuildError::WrongKeyForLookupMode);
                };
                entries.push(UddpSparseIdEntry {
                    id: *id,
                    reserved0: 0,
                    locator: *locator,
                });
            }
            entries.sort_by_key(|entry| entry.id);
            for entry in &entries {
                entry.write_to(&mut out);
            }
        }
    }

    Ok(out)
}

/// Write the package head, the dictionaries and the payloads, dropping each
/// payload once written.
fn write_package_body<W, F>(
    head: Vec<u8>,
    plan: BuildPlan,
    writer: &mut W,
    mut progress: F,
) -> Result<(), BuildError>
where
    W: Write,
    F: FnMut(BuildProgress),
{
    let total_steps = assembly_step_count(plan.dictionaries.len(), plan.files.len());
    let mut completed = PACKAGE_HEAD_ASSEMBLY_STEPS;
    writer.write_all(&head).map_err(BuildError::Io)?;
    drop(head);

    for dict in &plan.dictionaries {
        writer.write_all(&dict.bytes).map_err(BuildError::Io)?;
        completed += 1;
        progress(BuildProgress {
            phase: BuildProgressPhase::Assembling,
            completed,
            total: total_steps,
            active_file: None,
        });
    }
    for file in plan.files {
        writer.write_all(&file.encoded_payload).map_err(BuildError::Io)?;
        completed += 1;
        progress(BuildProgress {
            phase: BuildProgressPhase::Assembling,
            completed,
            total: total_steps,
            active_file: None,
        });
    }
    Ok(())
}

/// The suffix of the temporary file a package is written to before it replaces the file at its path.
const PARTIAL_PACKAGE_SUFFIX: &str = "uddp-partial";

/// A package file written beside its path, hidden, and moved over it by [`PartialPackageFile::commit`] once complete.
/// Dropped before that (an error, a cancellation, a panic in a progress callback), it is removed and the file at the
/// path is left as it was: a failed build never leaves a truncated package.
pub(super) struct PartialPackageFile {
    temp: PathBuf,
    path: PathBuf,
}

impl PartialPackageFile {
    /// Creates the temporary file for `path`, in the same folder so that the rename stays on one file system.
    pub(super) fn create(path: &Path) -> Result<(Self, File), BuildError> {
        let name = path.file_name().ok_or_else(|| {
            BuildError::Io(std::io::Error::new(std::io::ErrorKind::InvalidInput, format!("{} names no file", path.display())))
        })?;
        let temp = path.with_file_name(format!(
            ".{}.{}.{PARTIAL_PACKAGE_SUFFIX}",
            name.to_string_lossy(),
            std::process::id()
        ));
        let file = File::create(&temp).map_err(BuildError::Io)?;
        Ok((Self { temp, path: path.to_path_buf() }, file))
    }

    /// Moves the complete package over the file at its path; the package's file must be closed.
    pub(super) fn commit(self) -> Result<(), BuildError> {
        std::fs::rename(&self.temp, &self.path).map_err(BuildError::Io)?;
        std::mem::forget(self);
        Ok(())
    }
}

impl Drop for PartialPackageFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.temp);
    }
}

/// Flush a package written to disk and patch its header with the package hash.
pub(super) fn patch_file_package_hash64(
    writer: BufWriter<File>,
    package_hash64: u64,
) -> Result<(), BuildError> {
    let mut file = writer
        .into_inner()
        .map_err(|error| BuildError::Io(error.into_error()))?;
    file.seek(SeekFrom::Start(HEADER_PACKAGE_HASH_OFFSET as u64))
        .map_err(BuildError::Io)?;
    file.write_all(&package_hash64.to_le_bytes())
        .map_err(BuildError::Io)?;
    Ok(())
}

/// Convert an on-disk codec back into the user-facing builder preference.
///
/// Patch application uses this to preserve the original compression intent of
/// unchanged files when rebuilding a patched package.
pub(crate) fn codec_to_compression_flag(codec: Codec) -> CompressionFlag {
    match codec {
        Codec::None => CompressionFlag::None,
        Codec::ZstdNoDict => CompressionFlag::ZstdNoDict,
        Codec::ZstdTypeDict => CompressionFlag::ZstdDict,
        Codec::Lz4Hc => CompressionFlag::Lz4Hc,
        // The level isn't recorded, so a payload stored again takes the default level, as plain Zstd payloads do.
        Codec::Bc7FieldsZstd => CompressionFlag::Bc7FieldsZstdLevel(zstd_default_level()),
        Codec::Bc7FieldsLz4Hc => CompressionFlag::Bc7FieldsLz4Hc,
    }
}

/// The builder preference that stores a payload again as it is stored now: [`codec_to_compression_flag`], and strips
/// of the first frame's raw size for a payload of independent frames. The level isn't recorded, so strips take the
/// default level, as plain Zstd payloads do.
pub(crate) fn stored_compression_flag(meta32: Meta32, stored: &[u8]) -> CompressionFlag {
    let codec = unpack_codec(meta32);
    if codec != Codec::ZstdNoDict || !unpack_independent_frames(meta32) {
        return codec_to_compression_flag(codec);
    }
    let first_frame = zstd::zstd_safe::find_frame_compressed_size(stored)
        .ok()
        .and_then(|size| zstd::zstd_safe::get_frame_content_size(&stored[..size]).ok().flatten())
        .and_then(|raw| u32::try_from(raw).ok())
        .filter(|&raw| raw > 0);
    match first_frame {
        Some(strip_bytes) => CompressionFlag::ZstdStripsLevel { level: zstd_default_level(), strip_bytes },
        None => CompressionFlag::ZstdNoDict,
    }
}

fn plan_build_consuming_with_progress<F>(
    files: Vec<PendingFile>,
    mut progress: F,
    cancel: CancelCheck<'_>,
) -> Result<BuildPlan, BuildError>
where
    F: FnMut(BuildProgress),
{
    let dicts_by_type = train_dictionaries_with_progress(&files, &mut progress, cancel)?;

    let file_count = files.len();
    progress(BuildProgress {
        phase: BuildProgressPhase::CompressingFiles,
        completed: 0,
        total: file_count,
        active_file: None,
    });

    let compressed_files =
        compress_owned_files_with_progress(files, &dicts_by_type, cancel, |compression_progress| {
            progress(BuildProgress {
                phase: BuildProgressPhase::CompressingFiles,
                completed: compression_progress.completed,
                total: file_count,
                active_file: compression_progress.active_file,
            });
        })?;

    let mut dictionaries = Vec::new();
    for (data_type, bytes) in dicts_by_type {
        dictionaries.push(BuiltDictionary {
            data_type,
            codec: Codec::ZstdTypeDict,
            bytes,
        });
    }
    dictionaries.sort_by_key(|dict| dict.data_type);

    Ok(BuildPlan {
        dictionaries,
        files: compressed_files,
    })
}

fn train_dictionaries_with_progress<F>(
    files: &[PendingFile],
    mut progress: F,
    cancel: CancelCheck<'_>,
) -> Result<HashMap<u8, Vec<u8>>, BuildError>
where
    F: FnMut(BuildProgress),
{
    check_cancelled(cancel)?;
    let mut samples_by_type: HashMap<u8, Vec<&[u8]>> = HashMap::new();
    let mut dictionary_candidate_types = HashSet::new();
    for file in files {
        samples_by_type.entry(file.data_type).or_default().push(&file.raw_data);
        if matches!(file.compression, CompressionFlag::ZstdDict | CompressionFlag::Auto) {
            dictionary_candidate_types.insert(file.data_type);
        }
    }

    let training_samples_by_type = samples_by_type
        .iter()
        .filter_map(|(&data_type, samples)| {
            if !dictionary_candidate_types.contains(&data_type) {
                return None;
            }
            let training_samples = select_dict_training_samples(samples);
            should_train_dict(&training_samples).then_some((data_type, training_samples))
        })
        .collect::<Vec<_>>();

    let mut dicts_by_type: HashMap<u8, Vec<u8>> = HashMap::new();
    if !training_samples_by_type.is_empty() {
        progress(BuildProgress {
            phase: BuildProgressPhase::TrainingDictionaries,
            completed: 0,
            total: training_samples_by_type.len(),
            active_file: None,
        });

        for (completed, (data_type, samples)) in training_samples_by_type.iter().enumerate() {
            check_cancelled(cancel)?;
            let dict_size = choose_dict_size(samples);
            let dict = train_zstd_dict(samples, dict_size)?;
            if !dict.is_empty() {
                dicts_by_type.insert(*data_type, dict);
            }
            progress(BuildProgress {
                phase: BuildProgressPhase::TrainingDictionaries,
                completed: completed + 1,
                total: training_samples_by_type.len(),
                active_file: None,
            });
        }
    }

    check_cancelled(cancel)?;
    Ok(dicts_by_type)
}

fn compress_files_with_progress<F>(
    files: &[PendingFile],
    dicts_by_type: &HashMap<u8, Vec<u8>>,
    mut progress: F,
) -> Result<Vec<BuiltFile>, BuildError>
where
    F: FnMut(CompressionProgress),
{
    if files.is_empty() {
        return Ok(Vec::new());
    }

    let mut compressed_files = vec![None; files.len()];
    let mut completed = 0usize;
    compress_files_parallel_with_progress(
        files,
        dicts_by_type,
        &mut compressed_files,
        &mut completed,
        &mut progress,
    )?;
    compress_large_zstd_files_with_progress(
        files
            .iter()
            .enumerate()
            .filter(|(_, file)| uses_parallel_zstd_compression(file))
            .collect(),
        files.len(),
        |file| compress_file(file, dicts_by_type),
        None,
        &mut compressed_files,
        &mut completed,
        &mut progress,
    )?;

    compressed_files
        .into_iter()
        .map(|file| {
            file.ok_or_else(|| {
                BuildError::CodecError("compression worker did not return a file".to_string())
            })
        })
        .collect()
}

pub(super) fn compress_owned_files_with_progress<F>(
    files: Vec<PendingFile>,
    dicts_by_type: &HashMap<u8, Vec<u8>>,
    cancel: CancelCheck<'_>,
    mut progress: F,
) -> Result<Vec<BuiltFile>, BuildError>
where
    F: FnMut(CompressionProgress),
{
    check_cancelled(cancel)?;
    if files.is_empty() {
        return Ok(Vec::new());
    }

    let file_count = files.len();
    let mut compressed_files = vec![None; file_count];
    let mut parallel_files = Vec::new();
    let mut large_zstd_files = Vec::new();

    for (index, file) in files.into_iter().enumerate() {
        if uses_parallel_zstd_compression(&file) {
            large_zstd_files.push((index, file));
        } else {
            parallel_files.push((index, file));
        }
    }

    let mut completed = 0usize;
    if !parallel_files.is_empty() {
        let results = parallel_files
            .into_par_iter()
            .map(|(index, file)| {
                check_cancelled(cancel)?;
                compress_file_owned(file, dicts_by_type).map(|built_file| (index, built_file))
            })
            .collect::<Vec<_>>();

        let mut first_error = None;
        for result in results {
            check_cancelled(cancel)?;
            completed += 1;
            progress(CompressionProgress {
                completed,
                active_file: None,
            });
            match result {
                Ok((index, built_file)) => {
                    compressed_files[index] = Some(built_file);
                }
                Err(error) => {
                    if first_error.is_none() {
                        first_error = Some(error);
                    }
                }
            }
        }

        if let Some(error) = first_error {
            return Err(error);
        }
    }

    compress_large_zstd_files_with_progress(
        large_zstd_files,
        file_count,
        |file| compress_file_owned(file, dicts_by_type),
        cancel,
        &mut compressed_files,
        &mut completed,
        &mut progress,
    )?;

    compressed_files
        .into_iter()
        .map(|file| {
            file.ok_or_else(|| {
                BuildError::CodecError("compression worker did not return a file".to_string())
            })
        })
        .collect()
}

fn compress_files_parallel_with_progress<F>(
    files: &[PendingFile],
    dicts_by_type: &HashMap<u8, Vec<u8>>,
    compressed_files: &mut [Option<BuiltFile>],
    completed: &mut usize,
    progress: &mut F,
) -> Result<(), BuildError>
where
    F: FnMut(CompressionProgress),
{
    let parallel_files = files
        .iter()
        .enumerate()
        .filter(|(_, file)| !uses_parallel_zstd_compression(file))
        .collect::<Vec<_>>();
    if parallel_files.is_empty() {
        return Ok(());
    }

    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            parallel_files
                .par_iter()
                .for_each_with(sender, |sender, (index, file)| {
                    let result = compress_file(file, dicts_by_type)
                        .map(|built_file| (*index, built_file));
                    let _ = sender.send(result);
                });
        });

        let mut first_error = None;
        for result in receiver {
            *completed += 1;
            progress(CompressionProgress {
                completed: *completed,
                active_file: None,
            });
            match result {
                Ok((index, built_file)) => {
                    compressed_files[index] = Some(built_file);
                }
                Err(error) => {
                    if first_error.is_none() {
                        first_error = Some(error);
                    }
                }
            }
        }

        if let Some(error) = first_error {
            return Err(error);
        }

        Ok(())
    })
}

#[derive(Debug, Clone, Copy)]
pub(super) struct CompressionProgress {
    completed: usize,
    active_file: Option<BuildProgressFile>,
}

/// What a worker compressing a large Zstd payload reports: the payload it starts, then its result.
enum LargeZstdEvent {
    Started(BuildProgressFile),
    Finished(usize, Result<BuiltFile, BuildError>),
}

/// Compresses the large Zstd payloads at once, one per rayon worker. Each still goes through Zstd's own
/// workers, so its bytes don't change; but at level 19 a 16 MB page is a single Zstd job, so one page at
/// a time left the other cores idle (tex_land_cc's 4 pages took 45 s). The active file reported is the
/// last one started that is still running.
fn compress_large_zstd_files_with_progress<T, C, F>(
    files: Vec<(usize, T)>,
    total: usize,
    compress: C,
    cancel: CancelCheck<'_>,
    compressed_files: &mut [Option<BuiltFile>],
    completed: &mut usize,
    progress: &mut F,
) -> Result<(), BuildError>
where
    T: Borrow<PendingFile> + Send,
    C: Fn(T) -> Result<BuiltFile, BuildError> + Sync + Send,
    F: FnMut(CompressionProgress),
{
    if files.is_empty() {
        return Ok(());
    }

    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        scope.spawn(move || {
            files
                .into_par_iter()
                .for_each_with(sender, |sender, (index, file)| {
                    if let Err(error) = check_cancelled(cancel) {
                        let _ = sender.send(LargeZstdEvent::Finished(index, Err(error)));
                        return;
                    }
                    let _ = sender.send(LargeZstdEvent::Started(progress_file(index, total, file.borrow())));
                    let result = compress(file);
                    let _ = sender.send(LargeZstdEvent::Finished(index, result));
                });
        });

        let mut running: Vec<BuildProgressFile> = Vec::new();
        let mut first_error = None;
        for event in receiver {
            check_cancelled(cancel)?;
            match event {
                LargeZstdEvent::Started(file) => {
                    running.push(file);
                    progress(CompressionProgress {
                        completed: *completed,
                        active_file: Some(file),
                    });
                }
                LargeZstdEvent::Finished(index, result) => {
                    running.retain(|file| file.index != index);
                    *completed += 1;
                    progress(CompressionProgress {
                        completed: *completed,
                        active_file: running.last().copied(),
                    });
                    match result {
                        Ok(built_file) => {
                            compressed_files[index] = Some(built_file);
                        }
                        Err(error) => {
                            if first_error.is_none() {
                                first_error = Some(error);
                            }
                        }
                    }
                }
            }
        }

        if let Some(error) = first_error {
            return Err(error);
        }

        Ok(())
    })
}

fn progress_file(index: usize, total: usize, file: &PendingFile) -> BuildProgressFile {
    BuildProgressFile {
        index,
        total,
        compression: file.compression,
        raw_size: file.raw_data.len(),
        width: file.width,
        height: file.height,
    }
}

fn uses_parallel_zstd_compression(file: &PendingFile) -> bool {
    file.raw_data.len() >= PARALLEL_ZSTD_MIN_BYTES
        && matches!(
            file.compression,
            CompressionFlag::ZstdNoDict
                | CompressionFlag::ZstdNoDictLevel(_)
                | CompressionFlag::ZstdDict
                | CompressionFlag::Auto
        )
}

/// Zstd at `level` as `ZstdNoDictLevel` stores it: one frame, on several threads when the payload is large.
fn zstd_level_one_frame(data: &[u8], level: i32) -> std::io::Result<Vec<u8>> {
    if data.len() >= PARALLEL_ZSTD_MIN_BYTES {
        zstd_compress_level_parallel(data, level)
    } else {
        zstd_compress_level(data, level)
    }
}

const PERCENT: u64 = 100;

/// Whether `size` is at most `max_growth_percent` larger than `base`.
fn within_growth(size: usize, base: usize, max_growth_percent: u32) -> bool {
    size as u64 * PERCENT <= base as u64 * (PERCENT + u64::from(max_growth_percent))
}

/// Zstd at `level` in strips of `strip_bytes` when they pay by `worth`, and otherwise in one frame. Returns the payload,
/// whether it is in strips, and the size of the one frame.
fn zstd_strips_when_worth(data: &[u8], level: i32, strip_bytes: u32, worth: StripsWorth) -> std::io::Result<(Vec<u8>, bool, usize)> {
    if (data.len() as u64) < u64::from(worth.min_raw_bytes) {
        let one = zstd_level_one_frame(data, level)?;
        let one_bytes = one.len();
        return Ok((one, false, one_bytes));
    }
    let (one, strips) = rayon::join(|| zstd_level_one_frame(data, level), || zstd_compress_strips(data, level, strip_bytes));
    let (one, strips) = (one?, strips?);
    let one_bytes = one.len();
    let pays = one_bytes as u64 >= u64::from(worth.min_frame_bytes) && within_growth(strips.len(), one_bytes, worth.max_growth_percent);
    Ok(if pays { (strips, true, one_bytes) } else { (one, false, one_bytes) })
}

/// [`CompressionFlag::ZstdOrLz4HcLevel`]: LZ4 HC when it is within `lz4_hc_max_growth_percent` of one Zstd frame at
/// `level`, and otherwise Zstd as [`zstd_strips_when_worth`] stores it. Returns the codec, the payload and whether it
/// is in strips.
fn zstd_or_lz4_hc(
    data: &[u8],
    level: i32,
    strip_bytes: u32,
    strips: StripsWorth,
    lz4_hc_max_growth_percent: u32,
) -> std::io::Result<(Codec, Vec<u8>, bool)> {
    let (zstd, lz4) = rayon::join(|| zstd_strips_when_worth(data, level, strip_bytes, strips), || lz4_hc_compress(data));
    let ((zstd, in_strips, one_frame_bytes), lz4) = (zstd?, lz4?);
    Ok(if within_growth(lz4.len(), one_frame_bytes, lz4_hc_max_growth_percent) {
        (Codec::Lz4Hc, lz4, false)
    } else {
        (Codec::ZstdNoDict, zstd, in_strips)
    })
}

fn compress_file(
    file: &PendingFile,
    dicts_by_type: &HashMap<u8, Vec<u8>>,
) -> Result<BuiltFile, BuildError> {
    let data_to_compress = &file.raw_data;

    let mut in_strips = false;
    let (codec, encoded_payload) = match file.compression {
        CompressionFlag::None => (Codec::None, data_to_compress.to_vec()),
        CompressionFlag::ZstdNoDict => {
            let encoded = if uses_parallel_zstd_compression(file) {
                zstd_compress_parallel(data_to_compress).map_err(BuildError::Io)?
            } else {
                zstd_compress(data_to_compress).map_err(BuildError::Io)?
            };
            (Codec::ZstdNoDict, encoded)
        }
        CompressionFlag::ZstdNoDictLevel(level) => {
            let encoded = if uses_parallel_zstd_compression(file) {
                zstd_compress_level_parallel(data_to_compress, level).map_err(BuildError::Io)?
            } else {
                zstd_compress_level(data_to_compress, level).map_err(BuildError::Io)?
            };
            (Codec::ZstdNoDict, encoded)
        }
        CompressionFlag::ZstdStripsLevel { level, strip_bytes } => {
            in_strips = true;
            (Codec::ZstdNoDict, zstd_compress_strips(data_to_compress, level, strip_bytes).map_err(BuildError::Io)?)
        }
        CompressionFlag::ZstdStripsWhenWorthLevel { level, strip_bytes, worth } => {
            let (encoded, strips, _) =
                zstd_strips_when_worth(data_to_compress, level, strip_bytes, worth).map_err(BuildError::Io)?;
            in_strips = strips;
            (Codec::ZstdNoDict, encoded)
        }
        CompressionFlag::Lz4Hc => (Codec::Lz4Hc, lz4_hc_compress(data_to_compress).map_err(BuildError::Io)?),
        CompressionFlag::Bc7FieldsZstdLevel(level) => (
            Codec::Bc7FieldsZstd,
            bc7_fields_zstd_compress(data_to_compress, level, data_to_compress.len() >= PARALLEL_ZSTD_MIN_BYTES)
                .map_err(BuildError::Io)?,
        ),
        CompressionFlag::Bc7FieldsLz4Hc => {
            (Codec::Bc7FieldsLz4Hc, bc7_fields_lz4_hc_compress(data_to_compress).map_err(BuildError::Io)?)
        }
        CompressionFlag::ZstdOrLz4HcLevel { level, strip_bytes, strips, lz4_hc_max_growth_percent } => {
            let (codec, encoded, striped) =
                zstd_or_lz4_hc(data_to_compress, level, strip_bytes, strips, lz4_hc_max_growth_percent).map_err(BuildError::Io)?;
            in_strips = striped;
            (codec, encoded)
        }
        CompressionFlag::ZstdDict => {
            let dict = dicts_by_type
                .get(&file.data_type)
                .ok_or(BuildError::MissingDictionaryForType(file.data_type))?;
            let encoded = if uses_parallel_zstd_compression(file) {
                zstd_compress_with_dict_parallel(data_to_compress, dict)
                    .map_err(BuildError::Io)?
            } else {
                zstd_compress_with_dict(data_to_compress, dict).map_err(BuildError::Io)?
            };
            (Codec::ZstdTypeDict, encoded)
        }
        CompressionFlag::Auto => {
            choose_auto_compression(file, dicts_by_type.get(&file.data_type))?
        }
    };

    // The packed locator stores only a non-negative `raw_size - stored_size`
    // delta. If compression grows the payload, the file must fall back to raw
    // storage even when the caller requested compression explicitly.
    let (codec, encoded_payload): (Codec, Vec<u8>) =
        if codec == Codec::None || encoded_payload.len() < file.raw_data.len() {
            (codec, encoded_payload)
        } else {
            (Codec::None, file.raw_data.clone())
        };

    Ok(BuiltFile {
        key: file.key,
        data_type: file.data_type,
        independent_frames: codec == Codec::ZstdNoDict && in_strips,
        codec,
        raw_size: file.raw_data.len() as u32,
        encoded_payload,
    })
}

fn compress_file_owned(
    file: PendingFile,
    dicts_by_type: &HashMap<u8, Vec<u8>>,
) -> Result<BuiltFile, BuildError> {
    let key = file.key;
    let data_type = file.data_type;
    let raw_size = file.raw_data.len() as u32;

    if matches!(file.compression, CompressionFlag::None) {
        return Ok(BuiltFile {
            key,
            data_type,
            codec: Codec::None,
            independent_frames: false,
            raw_size,
            encoded_payload: file.raw_data,
        });
    }

    if matches!(file.compression, CompressionFlag::Auto) {
        return choose_auto_compression_owned(file, dicts_by_type.get(&data_type));
    }

    let data_to_compress = &file.raw_data;
    let mut in_strips = false;
    let (codec, encoded_payload) = match file.compression {
        CompressionFlag::None | CompressionFlag::Auto => unreachable!("handled above"),
        CompressionFlag::ZstdNoDict => {
            let encoded = if uses_parallel_zstd_compression(&file) {
                zstd_compress_parallel(data_to_compress).map_err(BuildError::Io)?
            } else {
                zstd_compress(data_to_compress).map_err(BuildError::Io)?
            };
            (Codec::ZstdNoDict, encoded)
        }
        CompressionFlag::ZstdNoDictLevel(level) => {
            let encoded = if uses_parallel_zstd_compression(&file) {
                zstd_compress_level_parallel(data_to_compress, level).map_err(BuildError::Io)?
            } else {
                zstd_compress_level(data_to_compress, level).map_err(BuildError::Io)?
            };
            (Codec::ZstdNoDict, encoded)
        }
        CompressionFlag::ZstdStripsLevel { level, strip_bytes } => {
            in_strips = true;
            (Codec::ZstdNoDict, zstd_compress_strips(data_to_compress, level, strip_bytes).map_err(BuildError::Io)?)
        }
        CompressionFlag::ZstdStripsWhenWorthLevel { level, strip_bytes, worth } => {
            let (encoded, strips, _) =
                zstd_strips_when_worth(data_to_compress, level, strip_bytes, worth).map_err(BuildError::Io)?;
            in_strips = strips;
            (Codec::ZstdNoDict, encoded)
        }
        CompressionFlag::Lz4Hc => (Codec::Lz4Hc, lz4_hc_compress(data_to_compress).map_err(BuildError::Io)?),
        CompressionFlag::Bc7FieldsZstdLevel(level) => (
            Codec::Bc7FieldsZstd,
            bc7_fields_zstd_compress(data_to_compress, level, data_to_compress.len() >= PARALLEL_ZSTD_MIN_BYTES)
                .map_err(BuildError::Io)?,
        ),
        CompressionFlag::Bc7FieldsLz4Hc => {
            (Codec::Bc7FieldsLz4Hc, bc7_fields_lz4_hc_compress(data_to_compress).map_err(BuildError::Io)?)
        }
        CompressionFlag::ZstdOrLz4HcLevel { level, strip_bytes, strips, lz4_hc_max_growth_percent } => {
            let (codec, encoded, striped) =
                zstd_or_lz4_hc(data_to_compress, level, strip_bytes, strips, lz4_hc_max_growth_percent).map_err(BuildError::Io)?;
            in_strips = striped;
            (codec, encoded)
        }
        CompressionFlag::ZstdDict => {
            let dict = dicts_by_type
                .get(&file.data_type)
                .ok_or(BuildError::MissingDictionaryForType(file.data_type))?;
            let encoded = if uses_parallel_zstd_compression(&file) {
                zstd_compress_with_dict_parallel(data_to_compress, dict)
                    .map_err(BuildError::Io)?
            } else {
                zstd_compress_with_dict(data_to_compress, dict).map_err(BuildError::Io)?
            };
            (Codec::ZstdTypeDict, encoded)
        }
    };

    let (codec, encoded_payload) = if encoded_payload.len() < file.raw_data.len() {
        (codec, encoded_payload)
    } else {
        (Codec::None, file.raw_data)
    };

    Ok(BuiltFile {
        key,
        data_type,
        independent_frames: codec == Codec::ZstdNoDict && in_strips,
        codec,
        raw_size,
        encoded_payload,
    })
}

/// Decide whether we have enough same-type samples to justify dictionary training.
fn should_train_dict(samples: &[&[u8]]) -> bool {
    if samples.len() < 16 {
        return false;
    }
    let total: usize = samples.iter().map(|sample| sample.len()).sum();
    total >= 128 * 1024
}

/// Keep dictionary training deterministic and bounded.
///
/// Dictionaries only help the smaller payloads that use dict compression, so
/// avoid training on giant blobs and cap the total corpus size to keep build
/// time predictable.
fn select_dict_training_samples<'a>(samples: &'a [&'a [u8]]) -> Vec<&'a [u8]> {
    let eligible = samples
        .iter()
        .copied()
        .filter(|sample| {
            let len = sample.len();
            (DICT_TRAIN_MIN_SAMPLE_BYTES..=DICT_TRAIN_AUTO_MAX_SAMPLE_BYTES).contains(&len)
        })
        .collect::<Vec<_>>();

    if eligible.len() <= DICT_TRAIN_MAX_SAMPLE_COUNT {
        return cap_training_sample_bytes(eligible);
    }

    let target_count = DICT_TRAIN_MAX_SAMPLE_COUNT;
    let mut evenly_spaced = Vec::with_capacity(target_count);
    for i in 0..target_count {
        let index = i * eligible.len() / target_count;
        evenly_spaced.push(eligible[index]);
    }

    cap_training_sample_bytes(evenly_spaced)
}

fn cap_training_sample_bytes<'a>(samples: Vec<&'a [u8]>) -> Vec<&'a [u8]> {
    let mut total = 0usize;
    let mut capped = Vec::with_capacity(samples.len());

    for sample in samples {
        if total >= DICT_TRAIN_MAX_TOTAL_BYTES {
            break;
        }
        total += sample.len();
        capped.push(sample);
    }

    capped
}

/// Pick a practical dictionary size from the available sample volume.
fn choose_dict_size(samples: &[&[u8]]) -> usize {
    let total: usize = samples.iter().map(|sample| sample.len()).sum();
    if total >= 1024 * 1024 {
        16 * 1024
    } else if total >= 256 * 1024 {
        8 * 1024
    } else {
        4 * 1024
    }
}

/// Apply the current automatic compression policy for one file.
fn choose_auto_compression(
    file: &PendingFile,
    dict: Option<&Vec<u8>>,
) -> Result<(Codec, Vec<u8>), BuildError> {
    let len = file.raw_data.len();

    // Policy chosen for many small game assets:
    // - below 128 bytes, compression metadata is usually not worth the cost
    // - up to 48 KiB, dictionaries are often effective when available
    // - larger blobs usually benefit more from plain Zstd than from per-type dicts
    if len < 128 {
        return Ok((Codec::None, file.raw_data.clone()));
    }

    if len <= 48 * 1024 {
        if let Some(dict) = dict {
            let compressed = zstd_compress_with_dict(&file.raw_data, dict).map_err(BuildError::Io)?;
            if compression_is_worth_it(len, compressed.len()) {
                return Ok((Codec::ZstdTypeDict, compressed));
            }
        }

        let compressed = zstd_compress(&file.raw_data).map_err(BuildError::Io)?;
        if compression_is_worth_it(len, compressed.len()) {
            return Ok((Codec::ZstdNoDict, compressed));
        }

        return Ok((Codec::None, file.raw_data.clone()));
    }

    let compressed = if uses_parallel_zstd_compression(file) {
        zstd_compress_parallel(&file.raw_data).map_err(BuildError::Io)?
    } else {
        zstd_compress(&file.raw_data).map_err(BuildError::Io)?
    };
    if compression_is_worth_it(len, compressed.len()) {
        Ok((Codec::ZstdNoDict, compressed))
    } else {
        Ok((Codec::None, file.raw_data.clone()))
    }
}

fn choose_auto_compression_owned(
    file: PendingFile,
    dict: Option<&Vec<u8>>,
) -> Result<BuiltFile, BuildError> {
    let key = file.key;
    let data_type = file.data_type;
    let raw_size = file.raw_data.len() as u32;
    let len = file.raw_data.len();

    if len < 128 {
        return Ok(BuiltFile {
            key,
            data_type,
            codec: Codec::None,
            independent_frames: false,
            raw_size,
            encoded_payload: file.raw_data,
        });
    }

    if len <= 48 * 1024 {
        if let Some(dict) = dict {
            let compressed = zstd_compress_with_dict(&file.raw_data, dict).map_err(BuildError::Io)?;
            if compression_is_worth_it(len, compressed.len()) {
                return Ok(BuiltFile {
                    key,
                    data_type,
                    codec: Codec::ZstdTypeDict,
                    independent_frames: false,
                    raw_size,
                    encoded_payload: compressed,
                });
            }
        }

        let compressed = zstd_compress(&file.raw_data).map_err(BuildError::Io)?;
        if compression_is_worth_it(len, compressed.len()) {
            return Ok(BuiltFile {
                key,
                data_type,
                codec: Codec::ZstdNoDict,
                independent_frames: false,
                raw_size,
                encoded_payload: compressed,
            });
        }

        return Ok(BuiltFile {
            key,
            data_type,
            codec: Codec::None,
            independent_frames: false,
            raw_size,
            encoded_payload: file.raw_data,
        });
    }

    let compressed = if uses_parallel_zstd_compression(&file) {
        zstd_compress_parallel(&file.raw_data).map_err(BuildError::Io)?
    } else {
        zstd_compress(&file.raw_data).map_err(BuildError::Io)?
    };
    if compression_is_worth_it(len, compressed.len()) {
        Ok(BuiltFile {
            key,
            data_type,
            codec: Codec::ZstdNoDict,
            independent_frames: false,
            raw_size,
            encoded_payload: compressed,
        })
    } else {
        Ok(BuiltFile {
            key,
            data_type,
            codec: Codec::None,
            independent_frames: false,
            raw_size,
            encoded_payload: file.raw_data,
        })
    }
}

/// Require a meaningful absolute and relative size win before compressing.
fn compression_is_worth_it(raw_size: usize, stored_size: usize) -> bool {
    if stored_size >= raw_size {
        return false;
    }

    let saved = raw_size - stored_size;
    let pct = (saved * 100) / raw_size.max(1);
    saved >= 32 && pct >= 5
}

/// Validate that all file keys satisfy the invariants of the chosen lookup mode.
pub(super) fn validate_keys(mode: LookupMode, files: &[FileLayout]) -> Result<(), BuildError> {
    match mode {
        LookupMode::DenseId => {
            let mut ids: Vec<u32> = files
                .iter()
                .map(|file| match file.key {
                    PendingKey::Id(id) => id,
                    PendingKey::PathHash(_) => u32::MAX,
                })
                .collect();
            ids.sort_unstable();
            for (index, id) in ids.iter().enumerate() {
                if *id != index as u32 {
                    return Err(BuildError::DenseIdGap);
                }
            }
        }
        LookupMode::VirtualPathHash => {
            let mut seen = HashSet::new();
            for file in files {
                let PendingKey::PathHash(hash) = file.key else {
                    return Err(BuildError::WrongKeyForLookupMode);
                };
                if !seen.insert(hash) {
                    return Err(BuildError::DuplicatePathHash(hash));
                }
            }
        }
        LookupMode::SparseId => {
            let mut seen = HashSet::new();
            for file in files {
                let PendingKey::Id(id) = file.key else {
                    return Err(BuildError::WrongKeyForLookupMode);
                };
                if !seen.insert(id) {
                    return Err(BuildError::DuplicateId(id));
                }
            }
        }
    }

    Ok(())
}

/// Train a Zstd dictionary from a set of same-type samples.
fn train_zstd_dict(samples: &[&[u8]], dict_size: usize) -> Result<Vec<u8>, BuildError> {
    let dict = zstd::dict::from_samples(samples, dict_size).map_err(BuildError::Io)?;
    Ok(dict)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_preserves_output_before_assembly_and_finishes_after_it_starts() {
        use std::sync::atomic::{AtomicBool, Ordering};

        const PREVIOUS_OUTPUT: &[u8] = b"existing package";
        const PAYLOAD: &[u8] = b"replacement package payload";
        let timestamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("uddp-cancel-{}-{timestamp}.uddp", std::process::id()));
        let build = || {
            let mut builder = UddpBuilder::new(LookupMode::DenseId);
            builder.add_owned_file(AddOwnedFileRequest {
                data_type: DataType::Metadata as u8,
                compression: CompressionFlag::ZstdNoDict,
                width: 0,
                height: 0,
                virtual_path: None,
                path_hash64: None,
                id: Some(0),
                data: PAYLOAD.to_vec(),
            }).unwrap();
            builder
        };

        std::fs::write(&path, PREVIOUS_OUTPUT).unwrap();
        let cancelled = AtomicBool::new(false);
        let is_cancelled = || cancelled.load(Ordering::Relaxed);
        let stopped = build().into_file_with_control(&path, |progress| {
            if progress.phase == BuildProgressPhase::CompressingFiles && progress.completed == progress.total {
                cancelled.store(true, Ordering::Relaxed);
            }
        }, &is_cancelled);
        assert!(matches!(stopped, Err(BuildError::Cancelled)));
        assert_eq!(std::fs::read(&path).unwrap(), PREVIOUS_OUTPUT);

        let streaming = UddpStreamingBuilder::create(LookupMode::DenseId, path.as_path()).unwrap();
        let stopped = streaming.finish_with_control(|_| unreachable!("cancelled before assembly"), &is_cancelled);
        assert!(matches!(stopped, Err(BuildError::Cancelled)));
        assert_eq!(std::fs::read(&path).unwrap(), PREVIOUS_OUTPUT);

        cancelled.store(false, Ordering::Relaxed);
        build().into_file_with_control(&path, |progress| {
            if progress.phase == BuildProgressPhase::Assembling {
                cancelled.store(true, Ordering::Relaxed);
            }
        }, &is_cancelled).unwrap();
        assert!(is_cancelled());
        let written = std::fs::read(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(written, build().into_bytes().unwrap());
    }

    /// A build that stops while it writes the package (the GUI stops a job by unwinding from a progress callback)
    /// leaves the file at its path as it was, and no temporary file beside it.
    #[test]
    fn a_build_stopped_during_assembly_leaves_the_file_at_its_path() {
        const PREVIOUS_OUTPUT: &[u8] = b"existing package";
        const PAYLOAD: &[u8] = b"replacement package payload";
        let timestamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("uddp-partial-{}-{timestamp}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("package.uddp");
        let request = || AddFileRequest {
            data_type: DataType::Metadata as u8,
            compression: CompressionFlag::ZstdNoDict,
            width: 0,
            height: 0,
            virtual_path: None,
            path_hash64: None,
            id: Some(0),
            data: PAYLOAD,
        };
        let stop_at_assembly = |progress: BuildProgress| {
            if progress.phase == BuildProgressPhase::Assembling && progress.completed > 0 {
                panic!("stopped while writing");
            }
        };
        let files_in_dir = || {
            let mut names = std::fs::read_dir(&dir).unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).collect::<Vec<_>>();
            names.sort();
            names
        };
        std::fs::write(&path, PREVIOUS_OUTPUT).unwrap();

        let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut builder = UddpBuilder::new(LookupMode::DenseId);
            builder.add_file(request()).unwrap();
            builder.into_file_with_progress(&path, stop_at_assembly)
        }));
        assert!(stopped.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), PREVIOUS_OUTPUT);
        assert_eq!(files_in_dir(), ["package.uddp"]);

        let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut builder = UddpStreamingBuilder::create(LookupMode::DenseId, path.as_path()).unwrap();
            builder.add_file(request()).unwrap();
            builder.finish_with_progress(stop_at_assembly)
        }));
        assert!(stopped.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), PREVIOUS_OUTPUT);
        assert_eq!(files_in_dir(), ["package.uddp"]);

        // Complete, the package replaces the file.
        let mut builder = UddpBuilder::new(LookupMode::DenseId);
        builder.add_file(request()).unwrap();
        builder.into_file(&path).unwrap();
        let mut expected = UddpBuilder::new(LookupMode::DenseId);
        expected.add_file(request()).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), expected.into_bytes().unwrap());
        assert_eq!(files_in_dir(), ["package.uddp"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn build_skips_dictionary_training_when_no_file_can_use_dictionary() {
        let mut builder = UddpBuilder::new(LookupMode::DenseId);
        for id in 0..16u32 {
            builder
                .add_owned_file(AddOwnedFileRequest {
                    data_type: DataType::Metadata as u8,
                    compression: CompressionFlag::None,
                    width: 0,
                    height: 0,
                    virtual_path: None,
                    path_hash64: None,
                    id: Some(id),
                    data: vec![id as u8; 8 * 1024],
                })
                .expect("add sample");
        }

        let mut phases = Vec::new();
        builder
            .build_with_progress(|progress| phases.push(progress.phase))
            .expect("build package");

        assert!(!phases.contains(&BuildProgressPhase::TrainingDictionaries));
        assert!(phases.contains(&BuildProgressPhase::CompressingFiles));
        assert!(phases.contains(&BuildProgressPhase::Assembling));
    }

    #[test]
    fn large_zstd_build_reports_active_compression_file() {
        let mut builder = UddpBuilder::new(LookupMode::DenseId);
        builder
            .add_owned_file(AddOwnedFileRequest {
                data_type: DataType::Texture as u8,
                compression: CompressionFlag::ZstdNoDict,
                width: 0,
                height: 0,
                virtual_path: None,
                path_hash64: None,
                id: Some(0),
                data: vec![7; PARALLEL_ZSTD_MIN_BYTES],
            })
            .expect("add large zstd payload");

        let mut compression_events = Vec::new();
        builder
            .build_with_progress(|progress| {
                if progress.phase == BuildProgressPhase::CompressingFiles {
                    compression_events.push(progress);
                }
            })
            .expect("build package");

        assert!(compression_events.iter().any(|progress| {
            progress.completed == 0
                && progress.active_file
                    == Some(BuildProgressFile {
                        index: 0,
                        total: 1,
                        compression: CompressionFlag::ZstdNoDict,
                        raw_size: PARALLEL_ZSTD_MIN_BYTES,
                        width: 0,
                        height: 0,
                    })
        }));
        assert!(compression_events.iter().any(|progress| {
            progress.completed == 1 && progress.active_file.is_none()
        }));
    }

    /// Large Zstd payloads compress side by side, each to the bytes it had alone, in both build paths.
    #[test]
    fn large_zstd_payloads_compress_together_to_their_own_bytes() {
        const LEVEL: i32 = 19;
        const PAYLOAD_IDS: [u32; 2] = [0, 1];
        let payload = |id: u32| -> Vec<u8> {
            (0..PARALLEL_ZSTD_MIN_BYTES).map(|index| (index as u32 / (id + 2)) as u8).collect()
        };
        let mut builder = UddpBuilder::new(LookupMode::DenseId);
        for id in PAYLOAD_IDS {
            builder
                .add_owned_file(AddOwnedFileRequest {
                    data_type: DataType::Texture as u8,
                    compression: CompressionFlag::ZstdNoDictLevel(LEVEL),
                    width: 0,
                    height: 0,
                    virtual_path: None,
                    path_hash64: None,
                    id: Some(id),
                    data: payload(id),
                })
                .expect("add large zstd payload");
        }

        let mut started = 0usize;
        let mut last_completed = 0usize;
        let borrowed = builder
            .build_with_progress(|progress| {
                if progress.phase == BuildProgressPhase::CompressingFiles {
                    started += usize::from(progress.active_file.is_some() && progress.completed == last_completed);
                    last_completed = progress.completed;
                }
            })
            .expect("build package");
        let owned = builder.into_bytes().expect("build package by value");

        assert!(started >= 1);
        assert_eq!(last_completed, PAYLOAD_IDS.len());
        assert_eq!(borrowed, owned);
        let package = UddpReader::open(owned).expect("open package");
        for id in PAYLOAD_IDS {
            let file = package.find_by_dense_id(id).expect("payload record");
            let mut stored = vec![0u8; file.stored_size as usize];
            package.read_entry(file.payload_offset, &mut stored).expect("read stored payload");
            assert_eq!(stored, zstd_compress_level_parallel(&payload(id), LEVEL).unwrap());
            assert_eq!(package.read_file_by_dense_id(id).expect("read payload"), payload(id));
        }
    }

    /// A payload compressed in strips is stored as one Zstd frame per strip, marked as independent frames in its
    /// Meta32, and reads back whole through the parallel frame decoder. A payload at one explicit level is not marked.
    #[test]
    fn zstd_strips_store_one_frame_per_strip_and_read_back() {
        const LEVEL: i32 = 3;
        const STRIP_BYTES: u32 = 256 * 1024;
        const LARGE_ID: u32 = 0;
        const SMALL_ID: u32 = 1;
        // Not a multiple of the strip, so the last strip is short.
        const LARGE_BYTES: usize = 5 * STRIP_BYTES as usize + 1000;
        const SMALL_BYTES: usize = 3 * 1024 * 16;
        let payload = |len: usize| -> Vec<u8> { (0..len).map(|index| (index * 7 / 5 + index / 4096) as u8).collect() };
        let mut builder = UddpBuilder::new(LookupMode::DenseId);
        for (id, len, strip_bytes) in [(LARGE_ID, LARGE_BYTES, STRIP_BYTES), (SMALL_ID, SMALL_BYTES, 16 * 1024)] {
            builder
                .add_owned_file(AddOwnedFileRequest {
                    data_type: DataType::Texture as u8,
                    compression: CompressionFlag::ZstdStripsLevel { level: LEVEL, strip_bytes },
                    width: 0,
                    height: 0,
                    virtual_path: None,
                    path_hash64: None,
                    id: Some(id),
                    data: payload(len),
                })
                .expect("add striped payload");
        }
        let package = UddpReader::open(builder.into_bytes().expect("build package")).expect("open package");

        for (id, len, strips) in [(LARGE_ID, LARGE_BYTES, 6), (SMALL_ID, SMALL_BYTES, 3)] {
            let file = package.find_by_dense_id(id).expect("payload record");
            let mut stored = vec![0u8; file.stored_size as usize];
            package.read_entry(file.payload_offset, &mut stored).expect("read stored payload");
            let mut frames = 0;
            let mut rest = stored.as_slice();
            while !rest.is_empty() {
                rest = &rest[zstd::zstd_safe::find_frame_compressed_size(rest).expect("frame")..];
                frames += 1;
            }
            assert_eq!(frames, strips);
            assert_eq!(package.read_file_by_dense_id(id).expect("read payload"), payload(len));
        }
        let marked: Vec<(u32, bool)> = package
            .records()
            .iter()
            .map(|record| match record.key {
                FileKey::Id(id) => (id, unpack_independent_frames(record.locator.meta32)),
                FileKey::PathHash(_) => unreachable!("dense ids only"),
            })
            .collect();
        assert!(marked.iter().all(|&(_, framed)| framed), "{marked:?}");

        let mut plain = UddpBuilder::new(LookupMode::DenseId);
        plain
            .add_owned_file(AddOwnedFileRequest {
                data_type: DataType::Texture as u8,
                compression: CompressionFlag::ZstdNoDictLevel(LEVEL),
                width: 0,
                height: 0,
                virtual_path: None,
                path_hash64: None,
                id: Some(LARGE_ID),
                data: payload(LARGE_BYTES),
            })
            .expect("add plain payload");
        let plain = UddpReader::open(plain.into_bytes().expect("build package")).expect("open package");
        assert!(!unpack_independent_frames(plain.records()[0].locator.meta32));
    }

    /// Strips "when worth" are kept only for a payload large enough whose strips add little: noise is about as large
    /// in strips as in one frame; a repeated block costs each strip its own copy; a small payload isn't tried.
    #[test]
    fn zstd_strips_are_kept_only_when_they_pay() {
        const LEVEL: i32 = 3;
        const STRIP_BYTES: u32 = 256 * 1024;
        const LARGE_BYTES: usize = 16 * STRIP_BYTES as usize;
        const SMALL_BYTES: usize = 2 * STRIP_BYTES as usize;
        const REPEATED_BLOCK_BYTES: usize = 64 * 1024;
        const WORTH: StripsWorth =
            StripsWorth { min_raw_bytes: (4 * STRIP_BYTES), min_frame_bytes: 0, max_growth_percent: 10 };
        // Sixteen values: it compresses by entropy alone, with nothing for a strip to lose by not seeing the others.
        const NOISE_VALUES: u64 = 16;
        let noise = |len: usize| -> Vec<u8> {
            let mut state = 0x9E37_79B9_7F4A_7C15u64;
            (0..len)
                .map(|_| {
                    state ^= state << 13;
                    state ^= state >> 7;
                    state ^= state << 17;
                    (state % NOISE_VALUES) as u8
                })
                .collect()
        };
        let repeated: Vec<u8> = noise(REPEATED_BLOCK_BYTES).iter().copied().cycle().take(LARGE_BYTES).collect();
        let cases = [(0u32, noise(LARGE_BYTES), true), (1, repeated, false), (2, noise(SMALL_BYTES), false)];
        let mut builder = UddpBuilder::new(LookupMode::DenseId);
        for (id, data, _) in &cases {
            builder
                .add_owned_file(AddOwnedFileRequest {
                    data_type: DataType::Texture as u8,
                    compression: CompressionFlag::ZstdStripsWhenWorthLevel { level: LEVEL, strip_bytes: STRIP_BYTES, worth: WORTH },
                    width: 0,
                    height: 0,
                    virtual_path: None,
                    path_hash64: None,
                    id: Some(*id),
                    data: data.clone(),
                })
                .expect("add payload");
        }
        let package = UddpReader::open(builder.into_bytes().expect("build package")).expect("open package");
        for (id, data, striped) in &cases {
            let record = package.records().into_iter().find(|record| record.key == FileKey::Id(*id)).expect("record");
            assert_eq!(unpack_independent_frames(record.locator.meta32), *striped, "payload {id}");
            assert_eq!(&package.read_file_by_dense_id(*id).expect("read payload"), data);
        }
    }

    /// "Zstd or LZ4 HC" keeps LZ4 HC only within its growth limit of one Zstd frame. A random block repeated a few
    /// times codes to about one copy either way, so LZ4 HC is kept; sixteen-valued noise compresses by entropy alone, which LZ4 lacks,
    /// so Zstd is kept, in strips when they pay; a forced LZ4 HC payload is LZ4 HC.
    #[test]
    fn zstd_or_lz4_hc_keeps_lz4_hc_only_within_its_growth() {
        const LEVEL: i32 = 19;
        const STRIP_BYTES: u32 = 256 * 1024;
        const LARGE_BYTES: usize = 16 * STRIP_BYTES as usize;
        // Inside LZ4's 64 KiB match window, and repeated a few times only: LZ4 spends a byte on every 255 of a match.
        const REPEATED_BLOCK_BYTES: usize = 32 * 1024;
        const REPEATS: usize = 4;
        const STRIPS: StripsWorth = StripsWorth { min_raw_bytes: 4 * STRIP_BYTES, min_frame_bytes: 0, max_growth_percent: 10 };
        const LZ4_HC_MAX_GROWTH_PERCENT: u32 = 20;
        const NOISE_VALUES: u64 = 16;
        const BYTE_VALUES: u64 = 256;
        let noise = |len: usize, values: u64| -> Vec<u8> {
            let mut state = 0x9E37_79B9_7F4A_7C15u64;
            (0..len)
                .map(|_| {
                    state ^= state << 13;
                    state ^= state >> 7;
                    state ^= state << 17;
                    (state % values) as u8
                })
                .collect()
        };
        let repeated: Vec<u8> = noise(REPEATED_BLOCK_BYTES, BYTE_VALUES).repeat(REPEATS);
        let rule = CompressionFlag::ZstdOrLz4HcLevel {
            level: LEVEL,
            strip_bytes: STRIP_BYTES,
            strips: STRIPS,
            lz4_hc_max_growth_percent: LZ4_HC_MAX_GROWTH_PERCENT,
        };
        let cases = [
            (0u32, rule, repeated.clone(), Codec::Lz4Hc, false),
            (1, rule, noise(LARGE_BYTES, NOISE_VALUES), Codec::ZstdNoDict, true),
            (2, CompressionFlag::Lz4Hc, repeated, Codec::Lz4Hc, false),
        ];
        let mut builder = UddpBuilder::new(LookupMode::DenseId);
        for (id, compression, data, _, _) in &cases {
            builder
                .add_owned_file(AddOwnedFileRequest {
                    data_type: DataType::Texture as u8,
                    compression: *compression,
                    width: 0,
                    height: 0,
                    virtual_path: None,
                    path_hash64: None,
                    id: Some(*id),
                    data: data.clone(),
                })
                .expect("add payload");
        }
        let package = UddpReader::open(builder.into_bytes().expect("build package")).expect("open package");
        for (id, _, data, codec, striped) in &cases {
            let record = package.records().into_iter().find(|record| record.key == FileKey::Id(*id)).expect("record");
            assert_eq!(unpack_codec(record.locator.meta32), *codec, "payload {id}");
            assert_eq!(unpack_independent_frames(record.locator.meta32), *striped, "payload {id}");
            assert_eq!(&package.read_file_by_dense_id(*id).expect("read payload"), data);
        }
    }
}
