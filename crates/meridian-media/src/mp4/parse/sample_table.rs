use std::collections::HashSet;

use super::{
    super::{Mp4Error, boxes::Cursor},
    MAX_TOTAL_SAMPLES, MAX_TRACK_SAMPLES, RawSample, TrackKind,
    codecs::{parse_audio_entry, parse_video_entry},
};

#[derive(Default)]
struct SampleTable {
    stts: Vec<(u32, u32)>,
    ctts: Vec<(u32, i64)>,
    stss: Option<HashSet<u32>>,
    stsc: Vec<(u32, u32)>,
    sizes: Vec<u32>,
    uniform_size: u32,
    sample_count: usize,
    chunks: Vec<u64>,
}

pub(super) fn parse_stbl(
    body: &[u8],
    handler: [u8; 4],
    file_len: u64,
    total_samples: &mut usize,
) -> Result<(TrackKind, Vec<RawSample>), Mp4Error> {
    let mut cursor = Cursor::new(body);
    let mut track_kind = TrackKind::Other;
    let mut table = SampleTable::default();
    while let Some((kind, child)) = cursor.next_child()? {
        match &kind {
            b"stsd" => track_kind = parse_stsd(child, handler)?,
            b"stts" => parse_stts(child, &mut table.stts)?,
            b"ctts" => parse_ctts(child, &mut table.ctts)?,
            b"stss" => table.stss = Some(parse_stss(child)?),
            b"stsc" => parse_stsc(child, &mut table.stsc)?,
            b"stsz" => parse_stsz(child, &mut table)?,
            b"stco" => parse_stco(child, &mut table.chunks)?,
            b"co64" => parse_co64(child, &mut table.chunks)?,
            _ => {}
        }
    }
    if matches!(track_kind, TrackKind::Other) {
        return Ok((track_kind, Vec::new()));
    }
    let next_total = total_samples
        .checked_add(table.sample_count)
        .filter(|&count| count <= MAX_TOTAL_SAMPLES)
        .ok_or(Mp4Error::Limit("total track sample count exceeds limit"))?;
    let samples = build_stbl_samples(&table, matches!(track_kind, TrackKind::Audio(_)), file_len)?;
    *total_samples = next_total;
    Ok((track_kind, samples))
}

fn parse_stsd(body: &[u8], handler: [u8; 4]) -> Result<TrackKind, Mp4Error> {
    let mut cursor = Cursor::new(body);
    let _ = cursor.full_box()?;
    let count = cursor.u32()?;
    if count == 0 {
        return Ok(TrackKind::Other);
    }
    let Some((entry_kind, entry_body)) = cursor.next_child()? else {
        return Ok(TrackKind::Other);
    };
    match &handler {
        b"vide" => parse_video_entry(entry_kind, entry_body),
        b"soun" => parse_audio_entry(entry_kind, entry_body),
        _ => Ok(TrackKind::Other),
    }
}

fn parse_stts(body: &[u8], out: &mut Vec<(u32, u32)>) -> Result<(), Mp4Error> {
    let mut cursor = Cursor::new(body);
    let _ = cursor.full_box()?;
    let count = read_table_count(&mut cursor, 8)?;
    out.clear();
    out.reserve(count);
    for _ in 0..count {
        out.push((cursor.u32()?, cursor.u32()?));
    }
    Ok(())
}

fn parse_ctts(body: &[u8], out: &mut Vec<(u32, i64)>) -> Result<(), Mp4Error> {
    let mut cursor = Cursor::new(body);
    let (version, _) = cursor.full_box()?;
    let count = read_table_count(&mut cursor, 8)?;
    out.clear();
    out.reserve(count);
    for _ in 0..count {
        let sample_count = cursor.u32()?;
        let offset = if version == 0 {
            i64::from(cursor.u32()?)
        } else {
            i64::from(cursor.i32()?)
        };
        out.push((sample_count, offset));
    }
    Ok(())
}

fn parse_stss(body: &[u8]) -> Result<HashSet<u32>, Mp4Error> {
    let mut cursor = Cursor::new(body);
    let _ = cursor.full_box()?;
    let count = read_table_count(&mut cursor, 4)?;
    let mut sync = HashSet::with_capacity(count);
    for _ in 0..count {
        sync.insert(cursor.u32()?);
    }
    Ok(sync)
}

fn parse_stsc(body: &[u8], out: &mut Vec<(u32, u32)>) -> Result<(), Mp4Error> {
    let mut cursor = Cursor::new(body);
    let _ = cursor.full_box()?;
    let count = read_table_count(&mut cursor, 12)?;
    out.clear();
    out.reserve(count);
    for _ in 0..count {
        let first_chunk = cursor.u32()?;
        let samples_per_chunk = cursor.u32()?;
        let _desc = cursor.u32()?;
        out.push((first_chunk, samples_per_chunk));
    }
    Ok(())
}

fn parse_stsz(body: &[u8], table: &mut SampleTable) -> Result<(), Mp4Error> {
    let mut cursor = Cursor::new(body);
    let _ = cursor.full_box()?;
    table.uniform_size = cursor.u32()?;
    table.sizes.clear();
    table.sample_count = if table.uniform_size == 0 {
        let count = read_table_count(&mut cursor, 4)?;
        table.sizes.reserve(count);
        for _ in 0..count {
            table.sizes.push(cursor.u32()?);
        }
        count
    } else {
        checked_count(cursor.u32()?)?
    };
    Ok(())
}

fn parse_stco(body: &[u8], out: &mut Vec<u64>) -> Result<(), Mp4Error> {
    let mut cursor = Cursor::new(body);
    let _ = cursor.full_box()?;
    let count = read_table_count(&mut cursor, 4)?;
    out.clear();
    out.reserve(count);
    for _ in 0..count {
        out.push(u64::from(cursor.u32()?));
    }
    Ok(())
}

fn parse_co64(body: &[u8], out: &mut Vec<u64>) -> Result<(), Mp4Error> {
    let mut cursor = Cursor::new(body);
    let _ = cursor.full_box()?;
    let count = read_table_count(&mut cursor, 8)?;
    out.clear();
    out.reserve(count);
    for _ in 0..count {
        out.push(cursor.u64()?);
    }
    Ok(())
}

pub(super) fn checked_count(count: u32) -> Result<usize, Mp4Error> {
    let count =
        usize::try_from(count).map_err(|_| Mp4Error::Limit("table entry count overflow"))?;
    if count > MAX_TRACK_SAMPLES {
        return Err(Mp4Error::Limit("track sample table exceeds limit"));
    }
    Ok(count)
}

fn read_table_count(cursor: &mut Cursor<'_>, entry_bytes: usize) -> Result<usize, Mp4Error> {
    let raw = cursor.u32()?;
    let count = checked_count(raw)?;
    let needed = count
        .checked_mul(entry_bytes)
        .ok_or(Mp4Error::Malformed("sample table size overflow"))?;
    if needed > cursor.remaining() {
        return Err(Mp4Error::Malformed("truncated sample table"));
    }
    Ok(count)
}

fn sample_byte_total(table: &SampleTable) -> Result<u64, Mp4Error> {
    if table.uniform_size != 0 {
        u64::try_from(table.sample_count)
            .ok()
            .and_then(|count| count.checked_mul(u64::from(table.uniform_size)))
            .ok_or(Mp4Error::Malformed("sample byte total overflow"))
    } else {
        table
            .sizes
            .iter()
            .try_fold(0u64, |acc, &size| acc.checked_add(u64::from(size)))
            .ok_or(Mp4Error::Malformed("sample byte total overflow"))
    }
}

fn build_stbl_samples(
    table: &SampleTable,
    all_sync: bool,
    file_len: u64,
) -> Result<Vec<RawSample>, Mp4Error> {
    if table.sample_count == 0 {
        return Ok(Vec::new());
    }
    if sample_byte_total(table)? > file_len {
        return Err(Mp4Error::Malformed("sample sizes exceed file length"));
    }
    let durations = expand_runs(&table.stts, table.sample_count, 0);
    let cts_offsets = expand_runs(&table.ctts, table.sample_count, 0);
    let offsets = compute_sample_offsets(table, file_len)?;
    let mut samples = Vec::with_capacity(table.sample_count);
    let mut dts = 0i64;
    for index in 0..table.sample_count {
        let size = if table.uniform_size != 0 {
            table.uniform_size
        } else {
            table.sizes[index]
        };
        let duration = durations[index];
        let pts = dts.saturating_add(cts_offsets[index]);
        let sample_number = u32::try_from(index + 1).unwrap_or(u32::MAX);
        let keyframe = all_sync
            || table
                .stss
                .as_ref()
                .is_none_or(|sync| sync.contains(&sample_number));
        samples.push(RawSample {
            offset: offsets[index],
            size,
            dts,
            pts,
            duration,
            keyframe,
        });
        dts = dts.saturating_add(i64::from(duration));
    }
    Ok(samples)
}

fn expand_runs<T: Copy>(runs: &[(u32, T)], total: usize, default: T) -> Vec<T> {
    let mut out = Vec::with_capacity(total);
    for &(count, value) in runs {
        let take = (count as usize).min(total.saturating_sub(out.len()));
        out.resize(out.len() + take, value);
        if out.len() == total {
            break;
        }
    }
    if out.len() < total {
        out.resize(total, default);
    }
    out
}

fn compute_sample_offsets(table: &SampleTable, file_len: u64) -> Result<Vec<u64>, Mp4Error> {
    if table.stsc.first().is_some_and(|entry| entry.0 != 1) {
        return Err(Mp4Error::Malformed("stsc first chunk must be 1"));
    }
    let mut offsets = Vec::with_capacity(table.sample_count);
    let mut stsc_index = 0usize;
    for (chunk_idx, &chunk_offset) in table.chunks.iter().enumerate() {
        let chunk_number = u32::try_from(chunk_idx + 1).unwrap_or(u32::MAX);
        while stsc_index + 1 < table.stsc.len() && table.stsc[stsc_index + 1].0 <= chunk_number {
            stsc_index += 1;
        }
        let per_chunk = table.stsc.get(stsc_index).map_or(0, |entry| entry.1);
        let mut cursor = chunk_offset;
        for _ in 0..per_chunk {
            if offsets.len() == table.sample_count {
                return Ok(offsets);
            }
            let size = if table.uniform_size != 0 {
                table.uniform_size
            } else {
                *table
                    .sizes
                    .get(offsets.len())
                    .ok_or(Mp4Error::Malformed("stsz shorter than stsc"))?
            };
            let end = cursor
                .checked_add(u64::from(size))
                .ok_or(Mp4Error::Malformed("sample file offset overflow"))?;
            if end > file_len {
                return Err(Mp4Error::Malformed("sample extends past end of file"));
            }
            offsets.push(cursor);
            cursor = end;
        }
    }
    if offsets.len() < table.sample_count {
        return Err(Mp4Error::Malformed("chunk table shorter than sample count"));
    }
    Ok(offsets)
}
