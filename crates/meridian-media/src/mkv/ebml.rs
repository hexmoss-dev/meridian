use std::{
    io::{Read, Seek, SeekFrom},
    time::Duration,
};

use super::MkvError;

pub(super) fn read_xiph_size(bytes: &[u8], pos: &mut usize) -> Result<usize, MkvError> {
    let mut total = 0usize;
    loop {
        let &byte = bytes
            .get(*pos)
            .ok_or(MkvError::Malformed("truncated Xiph lace length"))?;
        *pos += 1;
        total = total
            .checked_add(usize::from(byte))
            .ok_or(MkvError::Limit("Xiph lace length overflow"))?;
        if byte != 255 {
            return Ok(total);
        }
    }
}

pub(super) fn read_xiph_size_reader<R: Read + Seek>(
    reader: &mut R,
    limit: u64,
) -> Result<u64, MkvError> {
    let start = reader.stream_position()?;
    if start >= limit {
        return Err(MkvError::Malformed("truncated Xiph lace length"));
    }
    let max_bytes = limit - start;
    let mut consumed = 0u64;
    let mut total = 0u64;
    let mut buf = [0u8; 256];
    while consumed < max_bytes {
        let to_read =
            usize::try_from((max_bytes - consumed).min(buf.len() as u64)).unwrap_or(buf.len());
        let read = reader.read(&mut buf[..to_read])?;
        if read == 0 {
            return Err(MkvError::Malformed("truncated Xiph lace length"));
        }
        for (idx, &byte) in buf[..read].iter().enumerate() {
            consumed += 1;
            total = total
                .checked_add(u64::from(byte))
                .ok_or(MkvError::Limit("Xiph lace length overflow"))?;
            if byte != 255 {
                let unread = read - idx - 1;
                if unread > 0 {
                    reader.seek(SeekFrom::Start(start + consumed))?;
                }
                return Ok(total);
            }
            // A laced frame cannot be larger than the remaining bytes in the block.
            if total > max_bytes - consumed {
                return Err(MkvError::Malformed("Xiph lace frame exceeds block"));
            }
        }
    }
    Err(MkvError::Malformed("truncated Xiph lace length"))
}

pub(super) fn read_vint_reader<R: Read + Seek>(
    reader: &mut R,
    limit: u64,
) -> Result<(u64, usize), MkvError> {
    let pos = reader.stream_position()?;
    if pos >= limit {
        return Err(MkvError::Malformed("unexpected EOF reading VINT"));
    }
    let mut buf = [0u8; 8];
    reader.read_exact(&mut buf[..1])?;
    let len = vint_len(buf[0], 8)?;
    if pos + len as u64 > limit {
        return Err(MkvError::Malformed("truncated VINT"));
    }
    if len > 1 {
        reader.read_exact(&mut buf[1..len])?;
    }
    let mask = if len == 8 { 0 } else { (1u8 << (8 - len)) - 1 };
    let mut val = u64::from(buf[0] & mask);
    for &b in &buf[1..len] {
        val = (val << 8) | u64::from(b);
    }
    Ok((val, len))
}

pub(super) fn read_signed_vint_reader<R: Read + Seek>(
    reader: &mut R,
    limit: u64,
) -> Result<(i64, usize), MkvError> {
    let (unsigned, len) = read_vint_reader(reader, limit)?;
    let bias = (1i64 << (7 * len - 1)) - 1;
    Ok((unsigned.cast_signed() - bias, len))
}

pub(super) fn ticks_to_duration(ticks: u64, scale_ns: u64) -> Duration {
    let nanos = u128::from(ticks).saturating_mul(u128::from(scale_ns));
    let secs = u64::try_from(nanos / 1_000_000_000).unwrap_or(u64::MAX);
    let subsec = (nanos % 1_000_000_000) as u32;
    Duration::new(secs, subsec)
}

pub(super) fn read_element_header<R: Read + Seek>(
    reader: &mut R,
    limit: u64,
) -> Result<Option<(u32, Option<u64>)>, MkvError> {
    let pos = reader.stream_position()?;
    if pos >= limit {
        return Ok(None);
    }
    let mut first = [0u8; 1];
    reader.read_exact(&mut first)?;
    let id_len = vint_len(first[0], 4)?;
    if pos + id_len as u64 > limit {
        return Ok(None);
    }
    let mut id_bytes = [0u8; 4];
    id_bytes[0] = first[0];
    if id_len > 1 {
        reader.read_exact(&mut id_bytes[1..id_len])?;
    }
    let mut id = 0u32;
    for &b in &id_bytes[..id_len] {
        id = (id << 8) | u32::from(b);
    }

    let pos_after_id = reader.stream_position()?;
    if pos_after_id >= limit {
        return Ok(None);
    }
    reader.read_exact(&mut first)?;
    let size_len = vint_len(first[0], 8)?;
    if pos_after_id + size_len as u64 > limit {
        return Ok(None);
    }
    let mut size_bytes = [0u8; 8];
    size_bytes[0] = first[0];
    if size_len > 1 {
        reader.read_exact(&mut size_bytes[1..size_len])?;
    }
    let mask = (1u8 << (8 - size_len)) - 1;
    let mut value = u64::from(size_bytes[0] & mask);
    let mut all_ones = (size_bytes[0] & mask) == mask;
    for &b in &size_bytes[1..size_len] {
        value = (value << 8) | u64::from(b);
        all_ones &= b == 0xFF;
    }
    Ok(Some((id, (!all_ones).then_some(value))))
}

pub(super) fn skip_element<R: Seek>(
    reader: &mut R,
    size: Option<u64>,
    limit: u64,
) -> Result<(), MkvError> {
    if let Some(len) = size {
        let next = reader.stream_position()?.saturating_add(len).min(limit);
        reader.seek(SeekFrom::Start(next))?;
    }
    Ok(())
}

pub(super) fn read_bounded_bytes<R: Read>(
    reader: &mut R,
    len: u64,
    max: usize,
) -> Result<Vec<u8>, MkvError> {
    let len_usize = usize::try_from(len).map_err(|_| MkvError::Limit("element size overflow"))?;
    if len_usize > max {
        return Err(MkvError::Limit("header element exceeds parser limit"));
    }
    let mut buf = vec![0u8; len_usize];
    reader.read_exact(&mut buf)?;
    Ok(buf)
}

fn vint_len(first: u8, max_len: usize) -> Result<usize, MkvError> {
    if first == 0 {
        return Err(MkvError::Malformed("zero VINT marker byte"));
    }
    let len = first.leading_zeros() as usize + 1;
    if len > max_len {
        return Err(MkvError::Malformed("VINT length exceeds maximum"));
    }
    Ok(len)
}

fn read_vint_value_slice(bytes: &[u8]) -> Result<(u64, usize), MkvError> {
    let &first = bytes
        .first()
        .ok_or(MkvError::Malformed("unexpected EOF reading VINT"))?;
    let len = vint_len(first, 8)?;
    if bytes.len() < len {
        return Err(MkvError::Malformed("truncated VINT"));
    }
    let mask = if len == 8 { 0 } else { (1u8 << (8 - len)) - 1 };
    let mut val = u64::from(first & mask);
    for &b in &bytes[1..len] {
        val = (val << 8) | u64::from(b);
    }
    Ok((val, len))
}

pub(super) fn read_uint_be(bytes: &[u8]) -> Result<u64, MkvError> {
    if bytes.len() > 8 {
        return Err(MkvError::Malformed("EBML integer wider than 8 bytes"));
    }
    let mut val = 0u64;
    for &b in bytes {
        val = (val << 8) | u64::from(b);
    }
    Ok(val)
}

pub(super) fn read_float_be(bytes: &[u8]) -> Result<f64, MkvError> {
    match bytes.len() {
        4 => Ok(f64::from(f32::from_be_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3],
        ]))),
        8 => Ok(f64::from_be_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ])),
        0 => Ok(0.0),
        _ => Err(MkvError::Malformed("EBML float not 4 or 8 bytes")),
    }
}

pub(super) struct SliceCursor<'a>(pub(super) &'a [u8]);

impl<'a> SliceCursor<'a> {
    pub(super) fn next_element(&mut self) -> Result<Option<(u32, &'a [u8])>, MkvError> {
        if self.0.is_empty() {
            return Ok(None);
        }
        let id_len = vint_len(self.0[0], 4)?;
        if self.0.len() < id_len {
            return Err(MkvError::Malformed("truncated element ID"));
        }
        let mut id = 0u32;
        for &b in &self.0[..id_len] {
            id = (id << 8) | u32::from(b);
        }
        self.0 = &self.0[id_len..];
        let (size, size_len) = read_vint_value_slice(self.0)?;
        self.0 = &self.0[size_len..];
        let len = usize::try_from(size)
            .ok()
            .filter(|&l| l <= self.0.len())
            .ok_or(MkvError::Malformed("element extends past parent"))?;
        let (payload, rest) = self.0.split_at(len);
        self.0 = rest;
        Ok(Some((id, payload)))
    }
}
