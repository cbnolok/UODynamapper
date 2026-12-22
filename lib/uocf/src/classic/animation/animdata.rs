use std::fs;
use std::path::Path;
use std::sync::Arc;

use byteorder::{LittleEndian, ReadBytesExt, WriteBytesExt};
use color_eyre::eyre::{self, WrapErr};

use crate::classic::verdata::{VerFileId, Verdata};

pub const ANIMDATA_RECORDS_PER_CHUNK: usize = 8;
pub const ANIMDATA_FRAME_COUNT: usize = 64;
pub const ANIMDATA_RECORD_SIZE: usize = ANIMDATA_FRAME_COUNT + 4;
pub const ANIMDATA_CHUNK_SIZE: usize = 4 + ANIMDATA_RECORDS_PER_CHUNK * ANIMDATA_RECORD_SIZE;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnimDataEntry {
    pub id: u32,
    pub chunk_header: i32,
    pub frames: [i8; ANIMDATA_FRAME_COUNT],
    /// The index of the frame the Classic client counts from (docs/client_research/ghidra-item-animation).
    pub unknown: u8,
    pub frame_count: u8,
    /// The ticks of 100 ms each frame stays; 0 keeps the item's own picture.
    pub frame_interval: u8,
    /// How many ticks the item's changes come early.
    pub frame_start: u8,
}

impl AnimDataEntry {
    pub fn is_active(&self) -> bool {
        self.frame_count > 0
    }

    pub fn frame_offset(&self, index: usize) -> Option<i8> {
        if index >= self.frame_count as usize || index >= self.frames.len() {
            return None;
        }
        Some(self.frames[index])
    }

    pub fn frame_tile_id(&self, index: usize) -> Option<i32> {
        self.frame_offset(index)
            .map(|offset| self.id as i32 + offset as i32)
    }
}

#[derive(Debug, Clone)]
pub struct AnimData {
    pub entries: Vec<AnimDataEntry>,
    pub chunk_headers: Vec<i32>,
    pub trailing_bytes: Vec<u8>,
}

impl AnimData {
    pub fn load(path: impl AsRef<Path>) -> eyre::Result<Self> {
        let bytes = fs::read(path.as_ref())
            .wrap_err_with(|| format!("failed to read {}", path.as_ref().display()))?;
        Self::from_bytes(&bytes)
    }

    pub fn load_with_verdata(path: impl AsRef<Path>, verdata: Arc<Verdata>) -> eyre::Result<Self> {
        let mut bytes = fs::read(path.as_ref())
            .wrap_err_with(|| format!("failed to read {}", path.as_ref().display()))?;
        apply_animdata_verdata_patches(&mut bytes, &verdata)?;
        Self::from_bytes(&bytes)
    }

    pub fn from_bytes(bytes: &[u8]) -> eyre::Result<Self> {
        let chunk_count = bytes.len() / ANIMDATA_CHUNK_SIZE;
        let mut reader = std::io::Cursor::new(bytes);
        let mut entries = Vec::with_capacity(chunk_count * ANIMDATA_RECORDS_PER_CHUNK);
        let mut chunk_headers = Vec::with_capacity(chunk_count);
        let mut id = 0u32;

        for _ in 0..chunk_count {
            let chunk_header = reader.read_i32::<LittleEndian>()?;
            chunk_headers.push(chunk_header);

            for _ in 0..ANIMDATA_RECORDS_PER_CHUNK {
                let mut frames = [0i8; ANIMDATA_FRAME_COUNT];
                for frame in &mut frames {
                    *frame = reader.read_i8()?;
                }
                entries.push(AnimDataEntry {
                    id,
                    chunk_header,
                    frames,
                    unknown: reader.read_u8()?,
                    frame_count: reader.read_u8()?,
                    frame_interval: reader.read_u8()?,
                    frame_start: reader.read_u8()?,
                });
                id += 1;
            }
        }

        let trailing_start = reader.position() as usize;
        let trailing_bytes = bytes[trailing_start..].to_vec();
        Ok(Self {
            entries,
            chunk_headers,
            trailing_bytes,
        })
    }

    pub fn get(&self, id: u32) -> Option<&AnimDataEntry> {
        self.entries.get(id as usize)
    }

    pub fn active_entries(&self) -> impl Iterator<Item = &AnimDataEntry> {
        self.entries.iter().filter(|entry| entry.is_active())
    }

    pub fn active_count(&self) -> usize {
        self.active_entries().count()
    }

    /// The file bytes: each chunk's header from [`Self::chunk_headers`] (an entry's `chunk_header` is a copy for
    /// reading and is not written), its eight records, then [`Self::trailing_bytes`]. A file read with
    /// [`Self::from_bytes`] comes back byte for byte.
    pub fn to_bytes(&self) -> eyre::Result<Vec<u8>> {
        let chunks = self.chunk_headers.len();
        eyre::ensure!(
            self.entries.len() == chunks * ANIMDATA_RECORDS_PER_CHUNK,
            "{} entries do not fill {chunks} chunks of {ANIMDATA_RECORDS_PER_CHUNK}",
            self.entries.len()
        );
        let mut bytes = Vec::with_capacity(chunks * ANIMDATA_CHUNK_SIZE + self.trailing_bytes.len());
        for (header, records) in self.chunk_headers.iter().zip(self.entries.chunks_exact(ANIMDATA_RECORDS_PER_CHUNK)) {
            bytes.write_i32::<LittleEndian>(*header)?;
            for entry in records {
                bytes.extend(entry.frames.iter().map(|&frame| frame as u8));
                bytes.extend_from_slice(&[entry.unknown, entry.frame_count, entry.frame_interval, entry.frame_start]);
            }
        }
        bytes.extend_from_slice(&self.trailing_bytes);
        Ok(bytes)
    }

    pub fn save(&self, path: impl AsRef<Path>) -> eyre::Result<()> {
        let path = path.as_ref();
        fs::write(path, self.to_bytes()?).wrap_err_with(|| format!("failed to write {}", path.display()))
    }
}

fn apply_animdata_verdata_patches(bytes: &mut [u8], verdata: &Verdata) -> eyre::Result<()> {
    let record_count = (bytes.len() / ANIMDATA_CHUNK_SIZE) * ANIMDATA_RECORDS_PER_CHUNK;
    for (id, entry) in verdata.entries_for(VerFileId::Animdata) {
        if *id < 0 || *id as usize >= record_count {
            continue;
        }
        let id = *id as usize;
        let patch = verdata.read_patch_data(entry)?;
        if patch.len() < ANIMDATA_RECORD_SIZE {
            continue;
        }

        let chunk = id / ANIMDATA_RECORDS_PER_CHUNK;
        let record = id % ANIMDATA_RECORDS_PER_CHUNK;
        let offset = chunk * ANIMDATA_CHUNK_SIZE + 4 + record * ANIMDATA_RECORD_SIZE;
        if offset + ANIMDATA_RECORD_SIZE <= bytes.len() {
            bytes[offset..offset + ANIMDATA_RECORD_SIZE]
                .copy_from_slice(&patch[..ANIMDATA_RECORD_SIZE]);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use byteorder::WriteBytesExt;

    #[test]
    fn parses_animdata_chunk_records_and_trailing_bytes() {
        let mut bytes = Vec::new();
        bytes.write_i32::<LittleEndian>(0x11223344).unwrap();
        for record in 0..ANIMDATA_RECORDS_PER_CHUNK {
            for frame in 0..ANIMDATA_FRAME_COUNT {
                bytes.write_i8(if record == 1 { frame as i8 - 2 } else { 0 }).unwrap();
            }
            bytes.write_u8(9).unwrap();
            bytes.write_u8(if record == 1 || record == 2 { 3 } else { 0 }).unwrap();
            bytes.write_u8(if record == 1 { 5 } else { 0 }).unwrap();
            bytes.write_u8(7).unwrap();
        }
        bytes.extend_from_slice(b"tail");

        let animdata = AnimData::from_bytes(&bytes).unwrap();
        assert_eq!(animdata.to_bytes().unwrap(), bytes);

        assert_eq!(animdata.chunk_headers, vec![0x11223344]);
        assert_eq!(animdata.entries.len(), 8);
        assert_eq!(animdata.trailing_bytes, b"tail");
        assert_eq!(animdata.active_count(), 2);
        assert_eq!(animdata.get(1).unwrap().frame_tile_id(0), Some(-1));
        assert_eq!(animdata.get(1).unwrap().frame_tile_id(2), Some(1));
        assert_eq!(animdata.get(1).unwrap().frame_tile_id(3), None);
    }
}
