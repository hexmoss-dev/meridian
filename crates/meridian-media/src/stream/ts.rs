//! MPEG transport stream demuxing: 188-byte packets, the PAT and PMT, and
//! PES reassembly into H.264 and H.265 (Annex B) access units and ADTS AAC,
//! MP3 and Opus frames.

use std::collections::HashMap;

use crate::mp4::{AudioCodec, AudioTrack};

const PACKET_BYTES: usize = 188;
const SYNC: u8 = 0x47;
const PAT_PID: u16 = 0;
/// Most elementary streams kept from one program, past the video, audio
/// languages and data streams a broadcast program carries.
const MAX_STREAMS: usize = 32;
/// Largest PES packet reassembled: an intra-coded 4K picture with margin.
const MAX_PES_BYTES: usize = 16 << 20;
/// Presentation timestamps count 90 kHz ticks in 33 bits.
pub const PTS_HZ: u64 = 90_000;
const PTS_WRAP: u64 = 1 << 33;
/// ADTS sampling frequency indices.
const AAC_RATES: [u32; 13] = [
    96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8_000,
    7_350,
];
const AAC_FRAME_SAMPLES: u64 = 1024;
const OPUS_RATE: u64 = 48_000;

#[derive(Debug, thiserror::Error)]
pub enum TsError {
    #[error("no transport stream sync byte found")]
    NoSync,
    #[error("transport stream has no program map")]
    NoProgram,
    #[error("malformed transport stream: {0}")]
    Malformed(&'static str),
    #[error("transport stream exceeds parser bound: {0}")]
    Limit(&'static str),
}

/// Elementary stream codecs the demuxer splits into access units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamKind {
    H264,
    H265,
    Aac,
    Mp3,
    Opus,
}

impl StreamKind {
    /// ISO/IEC 13818-1 `stream_type`, with Opus registered by its
    /// `format_identifier` descriptor under private data (`0x06`).
    fn from_stream_type(stream_type: u8, descriptors: &[u8]) -> Option<Self> {
        Some(match stream_type {
            0x1b => Self::H264,
            0x24 => Self::H265,
            0x0f => Self::Aac,
            0x03 | 0x04 => Self::Mp3,
            0x06 if descriptor(descriptors, 0x05).is_some_and(|id| id.starts_with(b"Opus")) => {
                Self::Opus
            }
            _ => return None,
        })
    }

    fn is_video(self) -> bool {
        matches!(self, Self::H264 | Self::H265)
    }
}

/// One access unit: a picture, or an audio frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessUnit {
    /// Presentation time in 90 kHz ticks, counted from one wrap of the
    /// 33-bit clock up so it keeps increasing across wraps; only differences
    /// between units are meaningful.
    pub pts: u64,
    pub dts: u64,
    pub keyframe: bool,
    pub data: Vec<u8>,
}

/// One elementary stream of a transport stream segment.
#[derive(Debug, Clone)]
pub struct TsStream {
    pub pid: u16,
    pub kind: StreamKind,
    /// The ISO 639 language descriptor's code.
    pub language: Option<String>,
    /// Decoder setup for audio streams, read from their first frame.
    pub audio: Option<AudioTrack>,
    pub units: Vec<AccessUnit>,
}

/// Demuxes a whole transport stream segment.
///
/// # Errors
/// When the bytes hold no transport stream or program, or a bound is exceeded.
pub fn demux(bytes: &[u8]) -> Result<Vec<TsStream>, TsError> {
    let mut demuxer = Demuxer::default();
    let mut at = find_sync(bytes, 0).ok_or(TsError::NoSync)?;
    while at + PACKET_BYTES <= bytes.len() {
        if bytes[at] != SYNC {
            let Some(next) = find_sync(bytes, at) else {
                break;
            };
            at = next;
            continue;
        }
        demuxer.packet(&bytes[at..at + PACKET_BYTES])?;
        at += PACKET_BYTES;
    }
    demuxer.finish()
}

/// The first offset from `from` holding a sync byte followed by another one
/// a packet later (or the end of the input).
fn find_sync(bytes: &[u8], from: usize) -> Option<usize> {
    (from..bytes.len()).find(|&at| {
        bytes[at] == SYNC
            && bytes
                .get(at + PACKET_BYTES)
                .is_none_or(|&next| next == SYNC)
            && at + PACKET_BYTES <= bytes.len()
    })
}

struct Pending {
    kind: StreamKind,
    language: Option<String>,
    pes: Vec<u8>,
    random_access: bool,
    units: Vec<AccessUnit>,
    audio: Option<AudioTrack>,
}

#[derive(Default)]
struct Demuxer {
    pmt_pid: Option<u16>,
    streams: HashMap<u16, Pending>,
    order: Vec<u16>,
    last_pts: Option<u64>,
}

impl Demuxer {
    fn packet(&mut self, packet: &[u8]) -> Result<(), TsError> {
        if packet[1] & 0x80 != 0 {
            return Ok(());
        }
        let start = packet[1] & 0x40 != 0;
        let pid = u16::from_be_bytes([packet[1] & 0x1f, packet[2]]);
        let control = (packet[3] >> 4) & 0x03;
        let mut payload_at = 4;
        let mut random_access = false;
        if control & 0x02 != 0 {
            let length = usize::from(packet[4]);
            random_access = length > 0 && packet[5] & 0x40 != 0;
            payload_at = 5 + length;
        }
        if control & 0x01 == 0 || payload_at >= PACKET_BYTES {
            return Ok(());
        }
        let payload = &packet[payload_at..];
        if pid == PAT_PID {
            if start {
                self.pmt_pid = self.pmt_pid.or(parse_pat(payload)?);
            }
        } else if Some(pid) == self.pmt_pid {
            if start {
                self.parse_pmt(payload)?;
            }
        } else if self.streams.contains_key(&pid) {
            self.stream_payload(pid, start, random_access, payload)?;
        }
        Ok(())
    }

    fn parse_pmt(&mut self, payload: &[u8]) -> Result<(), TsError> {
        let section = psi_section(payload, 0x02)?;
        let info = section
            .get(10..12)
            .ok_or(TsError::Malformed("PMT section"))?;
        let info_length = usize::from(u16::from_be_bytes([info[0] & 0x0f, info[1]]));
        let mut entries = section
            .get(12 + info_length..)
            .ok_or(TsError::Malformed("PMT program info"))?;
        while let [
            stream_type,
            pid_high,
            pid_low,
            length_high,
            length_low,
            rest @ ..,
        ] = entries
        {
            let pid = u16::from_be_bytes([pid_high & 0x1f, *pid_low]);
            let length = usize::from(u16::from_be_bytes([length_high & 0x0f, *length_low]));
            let descriptors = rest
                .get(..length)
                .ok_or(TsError::Malformed("PMT ES info"))?;
            entries = &rest[length..];
            let Some(kind) = StreamKind::from_stream_type(*stream_type, descriptors) else {
                continue;
            };
            if self.streams.contains_key(&pid) {
                continue;
            }
            if self.streams.len() >= MAX_STREAMS {
                return Err(TsError::Limit("elementary stream count"));
            }
            let language = descriptor(descriptors, 0x0a)
                .and_then(|code| code.get(..3))
                .and_then(crate::mp4::label);
            self.order.push(pid);
            self.streams.insert(
                pid,
                Pending {
                    kind,
                    language,
                    pes: Vec::new(),
                    random_access: false,
                    units: Vec::new(),
                    audio: None,
                },
            );
        }
        Ok(())
    }

    fn stream_payload(
        &mut self,
        pid: u16,
        start: bool,
        random_access: bool,
        payload: &[u8],
    ) -> Result<(), TsError> {
        if start {
            self.flush(pid)?;
        }
        let Some(stream) = self.streams.get_mut(&pid) else {
            return Ok(());
        };
        if start {
            stream.random_access = random_access;
        } else if stream.pes.is_empty() {
            // The middle of a PES whose start this segment lacks.
            return Ok(());
        }
        if stream.pes.len() + payload.len() > MAX_PES_BYTES {
            return Err(TsError::Limit("PES packet size"));
        }
        stream.pes.extend_from_slice(payload);
        Ok(())
    }

    fn flush(&mut self, pid: u16) -> Result<(), TsError> {
        let Some(stream) = self.streams.get_mut(&pid) else {
            return Ok(());
        };
        if stream.pes.is_empty() {
            return Ok(());
        }
        let pes = std::mem::take(&mut stream.pes);
        let random_access = stream.random_access;
        let kind = stream.kind;
        let Some(Pes {
            pts,
            dts,
            payload: data,
        }) = parse_pes(&pes)?
        else {
            return Ok(());
        };
        let pts = self.unwrap_pts(pts);
        let dts = dts.map_or(pts, |dts| self.unwrap_pts(dts));
        let Some(stream) = self.streams.get_mut(&pid) else {
            return Ok(());
        };
        if kind.is_video() {
            stream.units.push(AccessUnit {
                pts,
                dts,
                keyframe: random_access || has_keyframe(kind, data),
                data: data.to_vec(),
            });
            return Ok(());
        }
        split_audio(stream, pts, data)
    }

    /// `pts` placed within half a wrap of the last timestamp seen. The first
    /// starts one wrap up so timestamps just before it stay positive.
    fn unwrap_pts(&mut self, pts: u64) -> u64 {
        let unwrapped = match self.last_pts {
            None => pts.saturating_add(PTS_WRAP),
            Some(last) => {
                let ahead = pts.wrapping_sub(last) & (PTS_WRAP - 1);
                if ahead < PTS_WRAP / 2 {
                    last.saturating_add(ahead)
                } else {
                    last.saturating_sub(PTS_WRAP - ahead)
                }
            }
        };
        self.last_pts = Some(unwrapped);
        unwrapped
    }

    fn finish(mut self) -> Result<Vec<TsStream>, TsError> {
        if self.pmt_pid.is_none() {
            return Err(TsError::NoProgram);
        }
        for pid in self.order.clone() {
            self.flush(pid)?;
        }
        Ok(self
            .order
            .iter()
            .filter_map(|pid| {
                let stream = self.streams.remove(pid)?;
                let audio = stream.audio.map(|mut track| {
                    track.language.clone_from(&stream.language);
                    track
                });
                Some(TsStream {
                    pid: *pid,
                    kind: stream.kind,
                    language: stream.language,
                    audio,
                    units: stream.units,
                })
            })
            .collect())
    }
}

/// The payload of a PSI table section with `table_id`, from its pointer
/// field to the end of its section (CRC excluded).
fn psi_section(payload: &[u8], table_id: u8) -> Result<&[u8], TsError> {
    let pointer = usize::from(*payload.first().ok_or(TsError::Malformed("PSI pointer"))?);
    let section = payload
        .get(1 + pointer..)
        .ok_or(TsError::Malformed("PSI pointer"))?;
    if section.first() != Some(&table_id) || section.len() < 12 {
        return Err(TsError::Malformed("PSI table"));
    }
    let length = usize::from(u16::from_be_bytes([section[1] & 0x0f, section[2]]));
    // Sections spanning packets are not reassembled; one packet holds them.
    let end = (3 + length)
        .checked_sub(4)
        .filter(|&end| end <= section.len() && end >= 8)
        .ok_or(TsError::Malformed("PSI section length"))?;
    Ok(&section[..end])
}

fn parse_pat(payload: &[u8]) -> Result<Option<u16>, TsError> {
    let section = psi_section(payload, 0x00)?;
    Ok(section[8..].as_chunks::<4>().0.iter().find_map(|entry| {
        let program = u16::from_be_bytes([entry[0], entry[1]]);
        (program != 0).then(|| u16::from_be_bytes([entry[2] & 0x1f, entry[3]]))
    }))
}

/// The body of the first descriptor `tag` in a descriptor loop.
fn descriptor(mut descriptors: &[u8], tag: u8) -> Option<&[u8]> {
    while let [found, length, rest @ ..] = descriptors {
        let body = rest.get(..usize::from(*length))?;
        if *found == tag {
            return Some(body);
        }
        descriptors = &rest[body.len()..];
    }
    None
}

struct Pes<'a> {
    pts: u64,
    dts: Option<u64>,
    payload: &'a [u8],
}

/// A PES packet's timestamps and payload; `None` for packets without a PTS.
fn parse_pes(pes: &[u8]) -> Result<Option<Pes<'_>>, TsError> {
    if pes.len() < 9 || pes[..3] != [0, 0, 1] {
        return Err(TsError::Malformed("PES start code"));
    }
    let flags = pes[7] >> 6;
    let header_end = 9 + usize::from(pes[8]);
    let min_header_end = match flags {
        0b10 => 14,
        0b11 => 19,
        _ => 9,
    };
    if header_end < min_header_end {
        return Err(TsError::Malformed("PES header too short for timestamps"));
    }
    let payload = pes
        .get(header_end..)
        .ok_or(TsError::Malformed("PES header length"))?;
    let timestamp = |at: usize| -> Result<u64, TsError> {
        let bytes = pes
            .get(at..at + 5)
            .ok_or(TsError::Malformed("PES timestamp"))?;
        Ok((u64::from(bytes[0] >> 1) & 0x07) << 30
            | u64::from(bytes[1]) << 22
            | u64::from(bytes[2] >> 1) << 15
            | u64::from(bytes[3]) << 7
            | u64::from(bytes[4] >> 1))
    };
    Ok(match flags {
        0b10 => Some(Pes {
            pts: timestamp(9)?,
            dts: None,
            payload,
        }),
        0b11 => Some(Pes {
            pts: timestamp(9)?,
            dts: Some(timestamp(14)?),
            payload,
        }),
        _ => None,
    })
}

fn has_keyframe(kind: StreamKind, access_unit: &[u8]) -> bool {
    crate::nal::units(access_unit).any(|unit| match (kind, unit.first()) {
        (StreamKind::H264, Some(header)) => header & 0x1f == 5,
        (StreamKind::H265, Some(header)) => (16..=21).contains(&((header >> 1) & 0x3f)),
        _ => false,
    })
}

fn audio_track(codec: AudioCodec, sample_rate: u32, channels: u8) -> AudioTrack {
    AudioTrack {
        codec,
        sample_rate,
        channels,
        pre_skip: 0,
        timescale: PTS_HZ as u32,
        samples: Vec::new(),
        language: None,
        title: None,
    }
}

/// Splits one audio PES payload into frames, timing each after the
/// previous one from the PES timestamp.
fn split_audio(stream: &mut Pending, pts: u64, data: &[u8]) -> Result<(), TsError> {
    let mut rest = data;
    let mut ticks = pts;
    while !rest.is_empty() {
        let Some(frame) = next_audio_frame(stream.kind, rest)? else {
            break;
        };
        stream.audio.get_or_insert_with(|| {
            audio_track(frame.codec.clone(), frame.sample_rate, frame.channels)
        });
        stream.units.push(AccessUnit {
            pts: ticks,
            dts: ticks,
            keyframe: true,
            data: frame.payload.to_vec(),
        });
        ticks += frame.samples * PTS_HZ / u64::from(frame.sample_rate.max(1));
        rest = &rest[frame.consumed..];
    }
    Ok(())
}

struct AudioFrame<'a> {
    codec: AudioCodec,
    sample_rate: u32,
    channels: u8,
    samples: u64,
    payload: &'a [u8],
    consumed: usize,
}

fn next_audio_frame(kind: StreamKind, bytes: &[u8]) -> Result<Option<AudioFrame<'_>>, TsError> {
    match kind {
        StreamKind::Aac => adts_frame(bytes),
        StreamKind::Mp3 => Ok(mp3_frame(bytes)),
        StreamKind::Opus => opus_frame(bytes),
        StreamKind::H264 | StreamKind::H265 => Ok(None),
    }
}

/// One ADTS frame as a raw AAC frame with the `AudioSpecificConfig` its
/// header describes.
fn adts_frame(bytes: &[u8]) -> Result<Option<AudioFrame<'_>>, TsError> {
    let Some(header) = bytes.get(..7) else {
        return Ok(None);
    };
    if header[0] != 0xff || header[1] & 0xf6 != 0xf0 {
        return Err(TsError::Malformed("ADTS sync word"));
    }
    let header_len = if header[1] & 0x01 == 0 { 9 } else { 7 };
    let object_type = (header[2] >> 6) + 1;
    let rate_index = (header[2] >> 2) & 0x0f;
    let channel_config = ((header[2] & 0x01) << 2) | (header[3] >> 6);
    let frame_len = (usize::from(header[3] & 0x03) << 11)
        | (usize::from(header[4]) << 3)
        | usize::from(header[5] >> 5);
    let blocks = u64::from(header[6] & 0x03) + 1;
    let sample_rate = *AAC_RATES
        .get(usize::from(rate_index))
        .ok_or(TsError::Malformed("ADTS sampling frequency"))?;
    let payload = bytes
        .get(header_len..frame_len)
        .ok_or(TsError::Malformed("ADTS frame length"))?;
    let config = vec![
        (object_type << 3) | (rate_index >> 1),
        ((rate_index & 0x01) << 7) | (channel_config << 3),
    ];
    // ISO/IEC 14496-3 Table 1.19: channelConfiguration 7 encodes 7.1 (8 channels).
    let channels = match channel_config {
        0 => 1,
        7 => 8,
        count => count,
    };
    Ok(Some(AudioFrame {
        codec: AudioCodec::Aac { config },
        sample_rate,
        channels,
        samples: AAC_FRAME_SAMPLES * blocks,
        payload,
        consumed: frame_len,
    }))
}

/// One MPEG audio Layer III frame; other layers end the PES.
fn mp3_frame(bytes: &[u8]) -> Option<AudioFrame<'_>> {
    const MPEG1_KBPS: [u32; 15] = [
        0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
    ];
    const MPEG2_KBPS: [u32; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
    let header = bytes.get(..4)?;
    if header[0] != 0xff || header[1] & 0xe0 != 0xe0 || (header[1] >> 1) & 0x03 != 0b01 {
        return None;
    }
    let version = (header[1] >> 3) & 0x03;
    let (kbps, rates, samples) = match version {
        0b11 => (MPEG1_KBPS, [44_100, 48_000, 32_000], 1152u32),
        0b10 => (MPEG2_KBPS, [22_050, 24_000, 16_000], 576),
        0b00 => (MPEG2_KBPS, [11_025, 12_000, 8_000], 576),
        _ => return None,
    };
    let bitrate = *kbps.get(usize::from(header[2] >> 4))? * 1000;
    let sample_rate = *rates.get(usize::from((header[2] >> 2) & 0x03))?;
    if bitrate == 0 {
        return None;
    }
    let padding = u32::from((header[2] >> 1) & 0x01);
    let frame_len = (samples / 8 * bitrate / sample_rate + padding) as usize;
    let payload = bytes.get(..frame_len)?;
    Some(AudioFrame {
        codec: AudioCodec::Mp3,
        sample_rate,
        channels: if header[3] >> 6 == 0b11 { 1 } else { 2 },
        samples: u64::from(samples),
        payload,
        consumed: frame_len,
    })
}

/// One Opus access unit after its `opus_control_header` (ETSI TS 102 366
/// Annex B: Opus in MPEG-TS).
fn opus_frame(bytes: &[u8]) -> Result<Option<AudioFrame<'_>>, TsError> {
    let [high, low, rest @ ..] = bytes else {
        return Ok(None);
    };
    if u16::from_be_bytes([*high, *low]) >> 5 != 0x3ff {
        return Err(TsError::Malformed("Opus control header"));
    }
    let mut at = 2usize;
    let mut size = 0usize;
    let mut terminated = false;
    for &byte in rest {
        at = at
            .checked_add(1)
            .ok_or(TsError::Malformed("Opus access unit size"))?;
        size = size
            .checked_add(usize::from(byte))
            .ok_or(TsError::Malformed("Opus access unit size"))?;
        if byte != 0xff {
            terminated = true;
            break;
        }
    }
    if !terminated {
        return Err(TsError::Malformed("Opus access unit size"));
    }
    let trims = usize::from(low & 0x10 != 0) * 2 + usize::from(low & 0x08 != 0) * 2;
    at = at
        .checked_add(trims)
        .ok_or(TsError::Malformed("Opus access unit size"))?;
    if low & 0x04 != 0 {
        let ext = usize::from(
            *bytes
                .get(at)
                .ok_or(TsError::Malformed("Opus control extension"))?,
        );
        at = at
            .checked_add(1)
            .and_then(|next| next.checked_add(ext))
            .ok_or(TsError::Malformed("Opus access unit size"))?;
    }
    let end = at
        .checked_add(size)
        .ok_or(TsError::Malformed("Opus access unit size"))?;
    let payload = bytes
        .get(at..end)
        .ok_or(TsError::Malformed("Opus access unit size"))?;
    Ok(Some(AudioFrame {
        codec: AudioCodec::Opus,
        sample_rate: OPUS_RATE as u32,
        channels: 2,
        samples: opus_packet_samples(payload),
        payload,
        consumed: end,
    }))
}

/// Samples at 48 kHz an Opus packet holds, from its TOC byte (RFC 6716 3.1).
fn opus_packet_samples(packet: &[u8]) -> u64 {
    let Some(&toc) = packet.first() else {
        return 0;
    };
    let config = u64::from(toc >> 3);
    let frame = match config {
        0..=11 => [480, 960, 1920, 2880][(config % 4) as usize],
        12..=15 => [480, 960][(config % 2) as usize],
        _ => [120, 240, 480, 960][(config % 4) as usize],
    };
    let frames = match toc & 0x03 {
        0 => 1,
        1 | 2 => 2,
        _ => packet.get(1).map_or(0, |count| u64::from(count & 0x3f)),
    };
    frame * frames
}

#[cfg(test)]
pub(crate) mod tests;
