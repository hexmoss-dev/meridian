use std::collections::HashMap;

use super::{
    super::{Mp4Error, boxes::Cursor},
    MAX_TOTAL_SAMPLES, MAX_TRACK_SAMPLES, ParsedTrack, RawSample, TrackKind, TrexDefaults,
    sample_table::checked_count,
};

pub(crate) fn parse_moof(
    body: &[u8],
    moof_offset: u64,
    file_len: u64,
    tracks: &mut [ParsedTrack],
    defaults: &HashMap<u32, TrexDefaults>,
) -> Result<(), Mp4Error> {
    let mut cursor = Cursor::new(body);
    while let Some((kind, child)) = cursor.next_child()? {
        if &kind == b"traf" {
            parse_traf(child, moof_offset, file_len, tracks, defaults)?;
        }
    }
    Ok(())
}

struct Tfhd {
    track_id: u32,
    base_data_offset: Option<u64>,
    default_duration: Option<u32>,
    default_size: Option<u32>,
    default_flags: Option<u32>,
}

#[derive(Clone, Copy)]
struct FragOffsets {
    base: u64,
    running: u64,
    file_len: u64,
}

struct TrunBounds {
    count: usize,
    flags: u32,
    remaining: usize,
    default_size: u32,
    offset: u64,
    file_len: u64,
}

fn parse_traf(
    body: &[u8],
    moof_offset: u64,
    file_len: u64,
    tracks: &mut [ParsedTrack],
    defaults: &HashMap<u32, TrexDefaults>,
) -> Result<(), Mp4Error> {
    let mut cursor = Cursor::new(body);
    let mut tfhd = None;
    let mut tfdt = None;
    let mut truns = Vec::new();
    while let Some((kind, child)) = cursor.next_child()? {
        match &kind {
            b"tfhd" => tfhd = Some(parse_tfhd(child)?),
            b"tfdt" => tfdt = Some(parse_tfdt(child)?),
            b"trun" => truns.push(child),
            _ => {}
        }
    }
    let Some(tfhd) = tfhd else {
        return Ok(());
    };
    let mut total_samples: usize = tracks.iter().map(|t| t.stbl_samples.len()).sum();
    let Some(track) = tracks.iter_mut().find(|t| t.id == tfhd.track_id) else {
        return Ok(());
    };
    if matches!(track.kind, TrackKind::Other) {
        return Ok(());
    }
    let trex = defaults.get(&tfhd.track_id).copied().unwrap_or_default();
    let base_offset = tfhd.base_data_offset.unwrap_or(moof_offset);
    if let Some(decode_time) = tfdt {
        track.next_decode_time = decode_time;
    }
    let mut running_offset = base_offset;
    for trun in truns {
        let offsets = FragOffsets {
            base: base_offset,
            running: running_offset,
            file_len,
        };
        running_offset = parse_trun(trun, &tfhd, trex, offsets, track, &mut total_samples)?;
    }
    Ok(())
}

fn parse_tfhd(body: &[u8]) -> Result<Tfhd, Mp4Error> {
    let mut cursor = Cursor::new(body);
    let (_, flags) = cursor.full_box()?;
    let track_id = cursor.u32()?;
    let base_data_offset = if flags & 0x0001 != 0 {
        Some(cursor.u64()?)
    } else {
        None
    };
    if flags & 0x0002 != 0 {
        let _ = cursor.u32()?;
    }
    let default_duration = if flags & 0x0008 != 0 {
        Some(cursor.u32()?)
    } else {
        None
    };
    let default_size = if flags & 0x0010 != 0 {
        Some(cursor.u32()?)
    } else {
        None
    };
    let default_flags = if flags & 0x0020 != 0 {
        Some(cursor.u32()?)
    } else {
        None
    };
    Ok(Tfhd {
        track_id,
        base_data_offset,
        default_duration,
        default_size,
        default_flags,
    })
}

fn parse_tfdt(body: &[u8]) -> Result<u64, Mp4Error> {
    let mut cursor = Cursor::new(body);
    let (version, _) = cursor.full_box()?;
    if version == 1 {
        cursor.u64()
    } else {
        Ok(u64::from(cursor.u32()?))
    }
}

fn check_trun_bounds(
    bounds: &TrunBounds,
    track_samples: usize,
    total_samples: usize,
) -> Result<usize, Mp4Error> {
    if track_samples
        .checked_add(bounds.count)
        .is_none_or(|n| n > MAX_TRACK_SAMPLES)
    {
        return Err(Mp4Error::Limit(
            "fragmented track sample count exceeds limit",
        ));
    }
    let next_total = total_samples
        .checked_add(bounds.count)
        .filter(|&n| n <= MAX_TOTAL_SAMPLES)
        .ok_or(Mp4Error::Limit("total track sample count exceeds limit"))?;
    let entry_fields = usize::from(bounds.flags & 0x0100 != 0)
        + usize::from(bounds.flags & 0x0200 != 0)
        + usize::from(bounds.flags & 0x0400 != 0)
        + usize::from(bounds.flags & 0x0800 != 0);
    let needed = bounds
        .count
        .checked_mul(entry_fields * 4)
        .ok_or(Mp4Error::Malformed("fragment run size overflow"))?;
    if needed > bounds.remaining {
        return Err(Mp4Error::Malformed("truncated fragment run"));
    }
    if bounds.count > 0 && (bounds.flags & 0x0200) == 0 {
        if bounds.default_size == 0 {
            return Err(Mp4Error::Malformed("fragment run has zero sample size"));
        }
        let total_bytes = u64::try_from(bounds.count)
            .ok()
            .and_then(|n| n.checked_mul(u64::from(bounds.default_size)))
            .ok_or(Mp4Error::Malformed("fragment sample byte total overflow"))?;
        if total_bytes > bounds.file_len
            || bounds
                .offset
                .checked_add(total_bytes)
                .is_none_or(|end| end > bounds.file_len)
        {
            return Err(Mp4Error::Malformed("fragment samples exceed file length"));
        }
    }
    Ok(next_total)
}

struct TrunEntry {
    duration: u32,
    size: u32,
    flags: u32,
    cts: i64,
}

fn read_trun_entry(
    cursor: &mut Cursor<'_>,
    version: u8,
    flags: u32,
    defaults: (u32, u32, u32),
) -> Result<TrunEntry, Mp4Error> {
    let duration = if flags & 0x0100 != 0 {
        cursor.u32()?
    } else {
        defaults.0
    };
    let size = if flags & 0x0200 != 0 {
        cursor.u32()?
    } else {
        defaults.1
    };
    let sample_flags = if flags & 0x0400 != 0 {
        cursor.u32()?
    } else {
        defaults.2
    };
    let cts = if flags & 0x0800 != 0 {
        if version == 0 {
            i64::from(cursor.u32()?)
        } else {
            i64::from(cursor.i32()?)
        }
    } else {
        0
    };
    Ok(TrunEntry {
        duration,
        size,
        flags: sample_flags,
        cts,
    })
}

fn parse_trun(
    body: &[u8],
    tfhd: &Tfhd,
    trex: TrexDefaults,
    offsets: FragOffsets,
    track: &mut ParsedTrack,
    total_samples: &mut usize,
) -> Result<u64, Mp4Error> {
    let mut cursor = Cursor::new(body);
    let (version, flags) = cursor.full_box()?;
    let count = checked_count(cursor.u32()?)?;
    let mut offset = if flags & 0x0001 != 0 {
        let rel = cursor.i32()?;
        offsets
            .base
            .checked_add_signed(i64::from(rel))
            .ok_or(Mp4Error::Malformed("negative fragment sample offset"))?
    } else {
        offsets.running
    };
    let first_flags = if flags & 0x0004 != 0 {
        Some(cursor.u32()?)
    } else {
        None
    };
    let default_duration = tfhd.default_duration.unwrap_or(trex.sample_duration);
    let default_size = tfhd.default_size.unwrap_or(trex.sample_size);
    let default_flags = tfhd.default_flags.unwrap_or(trex.sample_flags);
    let next_total = check_trun_bounds(
        &TrunBounds {
            count,
            flags,
            remaining: cursor.remaining(),
            default_size,
            offset,
            file_len: offsets.file_len,
        },
        track.stbl_samples.len(),
        *total_samples,
    )?;
    track.stbl_samples.reserve(count);
    let is_audio = matches!(track.kind, TrackKind::Audio(_));
    for index in 0..count {
        let fallback_flags = if index == 0 {
            first_flags.unwrap_or(default_flags)
        } else {
            default_flags
        };
        let entry = read_trun_entry(
            &mut cursor,
            version,
            flags,
            (default_duration, default_size, fallback_flags),
        )?;
        let end = offset
            .checked_add(u64::from(entry.size))
            .ok_or(Mp4Error::Malformed("fragment sample offset overflow"))?;
        if entry.size > 0 && end > offsets.file_len {
            return Err(Mp4Error::Malformed("fragment samples exceed file length"));
        }
        let dts = i64::try_from(track.next_decode_time).unwrap_or(i64::MAX);
        let pts = dts.saturating_add(entry.cts);
        let has_flags = (flags & 0x0400) != 0
            || (index == 0 && first_flags.is_some())
            || tfhd.default_flags.is_some()
            || trex.sample_flags != 0;
        let non_sync = (entry.flags & 0x0001_0000) != 0;
        let depends_on_others = (entry.flags & 0x0300_0000) == 0x0100_0000;
        let keyframe = is_audio
            || (has_flags && !non_sync && !depends_on_others)
            || (!has_flags && index == 0);
        track.stbl_samples.push(RawSample {
            offset,
            size: entry.size,
            dts,
            pts,
            duration: entry.duration,
            keyframe,
        });
        track.next_decode_time = track
            .next_decode_time
            .saturating_add(u64::from(entry.duration));
        offset = end;
    }
    *total_samples = next_total;
    Ok(offset)
}
