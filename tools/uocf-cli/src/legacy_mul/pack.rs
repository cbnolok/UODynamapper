use super::*;

pub(super) fn to_uop(
    in_file: &Path,
    in_file_idx: Option<&Path>,
    out_file: &Path,
    file_type: FileType,
    template: Option<&UopPackage>,
) -> io::Result<()> {
    let mut reader = BufReader::new(File::open(in_file)?);
    let data_len = reader.get_ref().metadata()?.len();
    let mut reader_idx = if let Some(path) = in_file_idx {
        Some(BufReader::new(File::open(path)?))
    } else {
        None
    };
    let mut writer = BufWriter::new(File::create(out_file)?);

    let idx_entries = read_idx_entries(reader_idx.as_mut())?;
    let file_count = idx_entries.len();

    write_uop_header(&mut writer, file_type, file_count as u32)?;

    let table_count = (file_count as f64 / LegacyMulFileConverter::TABLE_SIZE as f64).ceil() as usize;
    let mut table_entries = vec![
        TableEntry {
            offset: 0,
            header_length: 0,
            size: 0,
            decompressed_size: 0,
            identifier: 0,
            hash: 0,
            compression_flag: 0,
        };
        LegacyMulFileConverter::TABLE_SIZE as usize
    ];

    for i in 0..table_count {
        let this_table = writer.stream_position()?;
        let idx_start = i * LegacyMulFileConverter::TABLE_SIZE as usize;
        let idx_end = ((i + 1) * LegacyMulFileConverter::TABLE_SIZE as usize).min(file_count);

        writer.write_u32::<LittleEndian>((idx_end - idx_start) as u32)?;
        writer.write_u64::<LittleEndian>(0)?;
        writer.seek(SeekFrom::Current(34 * LegacyMulFileConverter::TABLE_SIZE as i64))?;

        for (table_idx, idx_entry) in idx_entries[idx_start..idx_end].iter().enumerate() {
            write_table_entry_data(
                &mut reader,
                &mut writer,
                &mut table_entries[table_idx],
                idx_entry,
                file_type,
                data_len,
                template,
            )?;
        }

        let next_table = writer.stream_position()?;

        if i < table_count - 1 {
            writer.seek(SeekFrom::Start(this_table + 4))?;
            writer.write_u64::<LittleEndian>(next_table)?;
        } else {
            writer.seek(SeekFrom::Start(this_table + 12))?;
        }

        write_table_entries(&mut writer, &table_entries, idx_end - idx_start)?;
        writer.seek(SeekFrom::Start(next_table))?;
    }

    writer.flush()
}

fn read_idx_entries(
    mut reader_idx: Option<&mut BufReader<File>>,
) -> io::Result<Vec<IdxEntry>> {
    let mut idx_entries = Vec::new();

    let reader_idx = reader_idx.as_mut().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "Index file is required for this file type",
        )
    })?;
    let idx_entry_count = (reader_idx.seek(SeekFrom::End(0))? / 12) as usize;
    reader_idx.seek(SeekFrom::Start(0))?;

    for i in 0..idx_entry_count {
        let offset = reader_idx.read_i32::<LittleEndian>()?;
        if offset < 0 {
            reader_idx.seek(SeekFrom::Current(8))?;
            continue;
        }

        idx_entries.push(IdxEntry {
            id: i as i32,
            offset,
            size: reader_idx.read_i32::<LittleEndian>()?,
            extra: reader_idx.read_i32::<LittleEndian>()?,
        });
    }

    Ok(idx_entries)
}

fn write_uop_header(
    writer: &mut BufWriter<File>,
    file_type: FileType,
    file_count: u32,
) -> io::Result<()> {
    writer.write_u32::<LittleEndian>(0x50594D)?;
    writer.write_u32::<LittleEndian>(match file_type {
        FileType::GumpartLegacyMul => 4,
        _ => 5,
    })?;
    writer.write_u32::<LittleEndian>(0xFD23EC43)?;
    writer.write_u64::<LittleEndian>(match file_type {
        FileType::GumpartLegacyMul => 0x28,
        _ => LegacyMulFileConverter::FIRST_TABLE,
    })?;
    writer.write_u32::<LittleEndian>(LegacyMulFileConverter::TABLE_SIZE)?;
    writer.write_u32::<LittleEndian>(file_count)?;
    writer.write_u32::<LittleEndian>(1)?;
    writer.write_u32::<LittleEndian>(1)?;
    writer.write_u32::<LittleEndian>(0)?;

    if file_type != FileType::GumpartLegacyMul {
        for _ in 0x28..LegacyMulFileConverter::FIRST_TABLE {
            writer.write_u8(0)?;
        }
    }

    Ok(())
}

fn write_table_entry_data(
    reader: &mut BufReader<File>,
    writer: &mut BufWriter<File>,
    table_entry: &mut TableEntry,
    idx_entry: &IdxEntry,
    file_type: FileType,
    data_len: u64,
    template: Option<&UopPackage>,
) -> io::Result<()> {
    if idx_entry.id >= file_type.id_limit() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("MUL slot {} is beyond the supported index range", idx_entry.id),
        ));
    }
    let size = usize::try_from(idx_entry.size)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, format!("negative length for MUL slot {}", idx_entry.id)))?;
    let offset = idx_entry.offset as u64;
    if offset + size as u64 > data_len {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            format!("MUL slot {} ends past the data file", idx_entry.id),
        ));
    }
    reader.seek(SeekFrom::Start(offset))?;
    let mut data = Vec::new();
    if file_type == FileType::GumpartLegacyMul {
        let width = (idx_entry.extra >> 16) & 0xFFFF;
        let height = idx_entry.extra & 0xFFFF;
        data.write_u32::<LittleEndian>(width as u32)?;
        data.write_u32::<LittleEndian>(height as u32)?;
    }
    let payload_offset = data.len();
    data.resize(payload_offset + size, 0);
    reader.read_exact(&mut data[payload_offset..])?;

    let canonical = file_type.filename_hash(idx_entry.id);
    table_entry.identifier = if let Some(template) = template.filter(|_| file_type == FileType::GumpartLegacyMul) {
        let alternate = short_gump_hash(idx_entry.id);
        let present = |hash| template.get_file_by_hash(hash).is_some_and(|file| !file.is_empty_slot());
        if present(alternate) && !present(canonical) { alternate } else { canonical }
    } else {
        canonical
    };

    table_entry.offset = writer.stream_position()?;
    table_entry.size = u32::try_from(data.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "MUL entry is too large for UOP"))?;
    table_entry.decompressed_size = table_entry.size;
    // The Classic client expects these three legacy packages to have uncompressed payloads.
    table_entry.compression_flag = CompressionFlag::None as i16;
    table_entry.hash = hash_data_block(&data)?;
    writer.write_all(&data)?;

    Ok(())
}

fn write_table_entries(
    writer: &mut BufWriter<File>,
    table_entries: &[TableEntry],
    used_entries: usize,
) -> io::Result<()> {
    for table_entry in &table_entries[..used_entries] {
        writer.write_u64::<LittleEndian>(table_entry.offset)?;
        writer.write_u32::<LittleEndian>(table_entry.header_length)?;
        writer.write_u32::<LittleEndian>(table_entry.size)?;
        writer.write_u32::<LittleEndian>(table_entry.decompressed_size)?;
        writer.write_u64::<LittleEndian>(table_entry.identifier)?;
        writer.write_u32::<LittleEndian>(table_entry.hash)?;
        writer.write_i16::<LittleEndian>(table_entry.compression_flag)?;
    }

    let empty_table_entry_bytes = [0u8; 8 + 4 + 4 + 4 + 8 + 4 + 2];
    for _ in used_entries..LegacyMulFileConverter::TABLE_SIZE as usize {
        writer.write_all(&empty_table_entry_bytes)?;
    }

    Ok(())
}
