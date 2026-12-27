//! A fragmented MP4 file written as the recording goes: the tracks first,
//! then the samples a fragment at a time, each starting where the video
//! can be decoded from. A recorder that dies leaves a file that plays up to
//! its last fragment.

use std::{
    collections::VecDeque,
    io::{self, Cursor, Seek, SeekFrom, Write},
    time::Duration,
};

use meridian_media::container::VideoCodec;

const VIDEO_TRACK: u32 = 1;
const AUDIO_TRACK: u32 = 2;
const VIDEO_TIMESCALE: u32 = 90_000;
/// Opus is always decoded at 48 kHz.
pub const AUDIO_TIMESCALE: u32 = 48_000;
/// A fragment ends at the next picture decoded on its own, or after this
/// long when the screen stays still.
const LONGEST_FRAGMENT: u64 = 2;
/// Maximum audio gap (40 ms at 48 kHz = 2 Opus packets) absorbed as `PipeWire`
/// callback jitter before advancing `tfdt` to the real monotonic timestamp.
const AUDIO_GAP_TOLERANCE_TICKS: u64 = AUDIO_TIMESCALE as u64 * 40 / 1000;
// ~10 s of 20 ms Opus frames; covers slow encoder bring-up while bounding pre-video memory.
const MAX_PRE_VIDEO_AUDIO_PACKETS: usize = 500;

const SYNC_SAMPLE: u32 = 0x0200_0000;
const DEPENDENT_SAMPLE: u32 = 0x0101_0000;

/// A byte sink that can patch header fields in place once the final duration
/// is known.
pub trait PatchWrite: Write {
    /// Overwrites `bytes` starting at byte `offset` from the start of the file.
    ///
    /// # Errors
    /// When the underlying sink cannot be flushed or written at `offset`.
    fn patch_at(&mut self, offset: u64, bytes: &[u8]) -> io::Result<()>;
}

impl PatchWrite for Vec<u8> {
    fn patch_at(&mut self, offset: u64, bytes: &[u8]) -> io::Result<()> {
        let start = usize::try_from(offset)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "patch offset overflow"))?;
        let end = start
            .checked_add(bytes.len())
            .filter(|&end| end <= self.len())
            .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "patch past end"))?;
        self[start..end].copy_from_slice(bytes);
        Ok(())
    }
}

impl PatchWrite for Cursor<Vec<u8>> {
    fn patch_at(&mut self, offset: u64, bytes: &[u8]) -> io::Result<()> {
        let pos = self.stream_position()?;
        self.seek(SeekFrom::Start(offset))?;
        self.write_all(bytes)?;
        self.seek(SeekFrom::Start(pos))?;
        Ok(())
    }
}

pub struct Video {
    pub codec: VideoCodec,
    pub width: u32,
    pub height: u32,
    /// The body of `avcC`, `hvcC`, or `vpcC`.
    pub config: Vec<u8>,
}

pub struct Audio {
    pub channels: u8,
    /// Samples the decoder drops at the start.
    pub pre_skip: u16,
}

struct Sample {
    data: Vec<u8>,
    duration: u32,
    flags: u32,
}

#[derive(Default)]
struct Run {
    samples: VecDeque<Sample>,
    start: u64,
}

impl Run {
    fn length(&self) -> u64 {
        self.samples
            .iter()
            .map(|sample| u64::from(sample.duration))
            .sum()
    }
}

struct Held {
    data: Vec<u8>,
    at: u64,
    key: bool,
}

pub struct Mp4<W: PatchWrite> {
    out: W,
    video: Option<Video>,
    audio: Option<Audio>,
    header_written: bool,
    movie_duration_offset: usize,
    fragment_duration_offset: usize,
    sequence: u32,
    held: Option<Held>,
    video_run: Run,
    audio_run: Run,
    pending_audio_runs: VecDeque<Run>,
    audio_next: Option<u64>,
    video_span: Option<(u64, u64)>,
    audio_span: Option<(u64, u64)>,
}

impl<W: PatchWrite> Mp4<W> {
    pub fn new(out: W, audio: Option<Audio>) -> Self {
        Self {
            out,
            video: None,
            audio,
            header_written: false,
            movie_duration_offset: 0,
            fragment_duration_offset: 0,
            sequence: 0,
            held: None,
            video_run: Run::default(),
            audio_run: Run::default(),
            pending_audio_runs: VecDeque::new(),
            audio_next: None,
            video_span: None,
            audio_span: None,
        }
    }

    /// Says what the video is, which must be known before the first
    /// fragment is written.
    pub fn describe_video(&mut self, video: Video) {
        self.video = Some(video);
    }

    pub fn has_video(&self) -> bool {
        self.video.is_some()
    }

    /// A picture shown `at` the time since the recording started, after
    /// those before it.
    ///
    /// # Errors
    /// When the file cannot be written.
    pub fn add_video(&mut self, at: Duration, data: Vec<u8>, key: bool) -> io::Result<()> {
        let mut at = ticks(at, VIDEO_TIMESCALE);
        if let Some(held) = self.held.take() {
            at = at.max(held.at.saturating_add(1));
            self.push_video(held, at);
            if key {
                self.flush()?;
            }
        }
        self.held = Some(Held { data, at, key });
        self.flush_if_long()
    }

    /// An Opus packet of `samples` at 48 kHz; gaps larger than
    /// `AUDIO_GAP_TOLERANCE_TICKS` start a fresh fragment at `at` so `PipeWire`
    /// sink suspension does not shift later audio earlier in the timeline.
    ///
    /// # Errors
    /// When the file cannot be written.
    pub fn add_audio(&mut self, at: Duration, data: Vec<u8>, samples: u32) -> io::Result<()> {
        let at_ticks = ticks(at, AUDIO_TIMESCALE);
        let next = match self.audio_next {
            Some(expected) if at_ticks.saturating_sub(expected) > AUDIO_GAP_TOLERANCE_TICKS => {
                if !self.audio_run.samples.is_empty() {
                    if self.has_video() {
                        self.flush()?;
                    } else {
                        self.pending_audio_runs
                            .push_back(std::mem::take(&mut self.audio_run));
                    }
                }
                at_ticks
            }
            Some(expected) => expected,
            None => at_ticks,
        };
        if self.audio_run.samples.is_empty() {
            self.audio_run.start = next;
        }
        self.audio_run.samples.push_back(Sample {
            data,
            duration: samples,
            flags: SYNC_SAMPLE,
        });
        let end = next.saturating_add(u64::from(samples));
        record_span(&mut self.audio_span, next, end);
        self.audio_next = Some(end);
        if !self.has_video() {
            self.trim_pre_video_audio();
        }
        self.flush_if_long()
    }

    fn trim_pre_video_audio(&mut self) {
        let mut total: usize = self
            .pending_audio_runs
            .iter()
            .map(|run| run.samples.len())
            .sum::<usize>()
            + self.audio_run.samples.len();
        if total <= MAX_PRE_VIDEO_AUDIO_PACKETS {
            return;
        }
        while total > MAX_PRE_VIDEO_AUDIO_PACKETS {
            if let Some(front) = self.pending_audio_runs.front_mut() {
                if let Some(dropped) = front.samples.pop_front() {
                    front.start = front.start.saturating_add(u64::from(dropped.duration));
                    total -= 1;
                }
                if front.samples.is_empty() {
                    self.pending_audio_runs.pop_front();
                }
            } else if let Some(dropped) = self.audio_run.samples.pop_front() {
                self.audio_run.start = self
                    .audio_run
                    .start
                    .saturating_add(u64::from(dropped.duration));
                total -= 1;
            } else {
                break;
            }
        }
        let first_start = self
            .pending_audio_runs
            .front()
            .map(|run| run.start)
            .or_else(|| (!self.audio_run.samples.is_empty()).then_some(self.audio_run.start));
        self.audio_span = first_start.zip(self.audio_next);
    }

    /// Writes what is left, the last picture lasting until `at`, and patches
    /// `mvhd` and `mehd` duration on seekable files.
    ///
    /// # Errors
    /// When the file cannot be written.
    pub fn finish(mut self, at: Duration) -> io::Result<W> {
        if let Some(held) = self.held.take() {
            let end = ticks(at, VIDEO_TIMESCALE).max(held.at.saturating_add(1));
            self.push_video(held, end);
        }
        self.flush()?;
        self.out.flush()?;
        if self.header_written {
            let duration_ms = self.total_duration_ms();
            let movie_ms = u32::try_from(duration_ms).unwrap_or(u32::MAX);
            self.out
                .patch_at(self.movie_duration_offset as u64, &movie_ms.to_be_bytes())?;
            self.out.patch_at(
                self.fragment_duration_offset as u64,
                &duration_ms.to_be_bytes(),
            )?;
            self.out.flush()?;
        }
        Ok(self.out)
    }

    fn total_duration_ms(&self) -> u64 {
        let to_nanos = |span: (u64, u64), timescale: u32| -> (u128, u128) {
            let scale = u128::from(timescale);
            (
                u128::from(span.0) * 1_000_000_000 / scale,
                u128::from(span.1) * 1_000_000_000 / scale,
            )
        };
        let spans = [
            self.video_span.map(|span| to_nanos(span, VIDEO_TIMESCALE)),
            self.audio_span.map(|span| to_nanos(span, AUDIO_TIMESCALE)),
        ];
        let min_start = spans.into_iter().flatten().map(|(s, _)| s).min();
        let max_end = spans.into_iter().flatten().map(|(_, e)| e).max();
        let Some((start, end)) = min_start.zip(max_end) else {
            return 0;
        };
        let diff = end.saturating_sub(start);
        if diff == 0 {
            return 0;
        }
        u64::try_from((diff / 1_000_000).max(1)).unwrap_or(u64::MAX)
    }

    fn push_video(&mut self, held: Held, until: u64) {
        if self.video_run.samples.is_empty() {
            self.video_run.start = held.at;
        }
        record_span(&mut self.video_span, held.at, until);
        self.video_run.samples.push_back(Sample {
            data: held.data,
            duration: u32::try_from(until - held.at).unwrap_or(u32::MAX),
            flags: if held.key {
                SYNC_SAMPLE
            } else {
                DEPENDENT_SAMPLE
            },
        });
    }

    fn flush_if_long(&mut self) -> io::Result<()> {
        let long = self.video_run.length() >= LONGEST_FRAGMENT * u64::from(VIDEO_TIMESCALE)
            || self.audio_run.length() >= LONGEST_FRAGMENT * u64::from(AUDIO_TIMESCALE);
        if long { self.flush() } else { Ok(()) }
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.video_run.samples.is_empty()
            && self.audio_run.samples.is_empty()
            && self.pending_audio_runs.is_empty()
        {
            return Ok(());
        }
        if !self.header_written {
            // Nothing is written before the video is described.
            let Some(video) = &self.video else {
                return Ok(());
            };
            let header = header(video, self.audio.as_ref());
            self.movie_duration_offset = header.movie_duration_offset;
            self.fragment_duration_offset = header.fragment_duration_offset;
            self.out.write_all(&header.bytes)?;
            self.header_written = true;
        }
        while let Some(audio_run) = self.pending_audio_runs.pop_front() {
            if !audio_run.samples.is_empty() {
                self.write_fragment(&[(AUDIO_TRACK, audio_run)])?;
            }
        }
        let runs: Vec<_> = [
            (VIDEO_TRACK, std::mem::take(&mut self.video_run)),
            (AUDIO_TRACK, std::mem::take(&mut self.audio_run)),
        ]
        .into_iter()
        .filter(|(_, run)| !run.samples.is_empty())
        .collect();
        if runs.is_empty() {
            return Ok(());
        }
        self.write_fragment(&runs)
    }

    fn write_fragment(&mut self, runs: &[(u32, Run)]) -> io::Result<()> {
        self.sequence += 1;
        let (mut fragment, offsets) = fragment(self.sequence, runs);
        // Each run's data offset counts from the start of the fragment
        // box, past the media data box's header.
        let mut data_at = fragment.len() + 8;
        for ((_, run), offset) in runs.iter().zip(offsets) {
            let at = i32::try_from(data_at).unwrap_or(i32::MAX);
            fragment[offset..offset + 4].copy_from_slice(&at.to_be_bytes());
            data_at += run
                .samples
                .iter()
                .map(|sample| sample.data.len())
                .sum::<usize>();
        }
        let data_length = data_at - fragment.len();
        let mut data = Vec::with_capacity(data_length);
        open_box(&mut data, *b"mdat");
        for (_, run) in runs {
            for sample in &run.samples {
                data.extend_from_slice(&sample.data);
            }
        }
        close_box(&mut data, 0);
        self.out.write_all(&fragment)?;
        self.out.write_all(&data)?;
        self.out.flush()
    }
}

fn record_span(span: &mut Option<(u64, u64)>, start: u64, end: u64) {
    match span {
        Some((min_start, max_end)) => {
            *min_start = (*min_start).min(start);
            *max_end = (*max_end).max(end);
        }
        None => *span = Some((start, end)),
    }
}

fn ticks(at: Duration, timescale: u32) -> u64 {
    u64::try_from(at.as_nanos() * u128::from(timescale) / 1_000_000_000).unwrap_or(u64::MAX)
}

fn open_box(out: &mut Vec<u8>, kind: [u8; 4]) -> usize {
    let start = out.len();
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&kind);
    start
}

fn open_full_box(out: &mut Vec<u8>, kind: [u8; 4], version: u8, flags: u32) -> usize {
    let start = open_box(out, kind);
    out.extend_from_slice(&((u32::from(version) << 24) | flags).to_be_bytes());
    start
}

fn close_box(out: &mut [u8], start: usize) {
    let size = u32::try_from(out.len() - start).unwrap_or(u32::MAX);
    out[start..start + 4].copy_from_slice(&size.to_be_bytes());
}

fn push_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_be_bytes());
}

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_be_bytes());
}

const MATRIX: [u32; 9] = [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000];

struct Header {
    bytes: Vec<u8>,
    movie_duration_offset: usize,
    fragment_duration_offset: usize,
}

fn header(video: &Video, audio: Option<&Audio>) -> Header {
    let mut out = Vec::new();
    let ftyp = open_box(&mut out, *b"ftyp");
    out.extend_from_slice(b"iso5");
    push_u32(&mut out, 512);
    for brand in [b"iso5", b"iso6", b"mp41"] {
        out.extend_from_slice(brand);
    }
    close_box(&mut out, ftyp);

    let moov = open_box(&mut out, *b"moov");
    let movie_header = open_full_box(&mut out, *b"mvhd", 0, 0);
    // Created and modified at no time in particular, millisecond timescale;
    // duration starts at zero while streaming and is patched on clean finish.
    push_u32(&mut out, 0);
    push_u32(&mut out, 0);
    push_u32(&mut out, 1000);
    let movie_duration_offset = out.len();
    push_u32(&mut out, 0);
    push_u32(&mut out, 0x0001_0000);
    push_u16(&mut out, 0x0100);
    out.extend_from_slice(&[0; 10]);
    for value in MATRIX {
        push_u32(&mut out, value);
    }
    out.extend_from_slice(&[0; 24]);
    push_u32(&mut out, if audio.is_some() { 3 } else { 2 });
    close_box(&mut out, movie_header);

    track(&mut out, VIDEO_TRACK, &Media::Video(video));
    if let Some(audio) = audio {
        track(&mut out, AUDIO_TRACK, &Media::Audio(audio));
    }

    let mvex = open_box(&mut out, *b"mvex");
    let extends_header = open_full_box(&mut out, *b"mehd", 1, 0);
    let fragment_duration_offset = out.len();
    out.extend_from_slice(&0u64.to_be_bytes());
    close_box(&mut out, extends_header);
    let tracks: &[(u32, u32)] = if audio.is_some() {
        &[(VIDEO_TRACK, DEPENDENT_SAMPLE), (AUDIO_TRACK, SYNC_SAMPLE)]
    } else {
        &[(VIDEO_TRACK, DEPENDENT_SAMPLE)]
    };
    for &(id, flags) in tracks {
        let trex = open_full_box(&mut out, *b"trex", 0, 0);
        push_u32(&mut out, id);
        push_u32(&mut out, 1);
        push_u32(&mut out, 0);
        push_u32(&mut out, 0);
        push_u32(&mut out, flags);
        close_box(&mut out, trex);
    }
    close_box(&mut out, mvex);
    close_box(&mut out, moov);
    Header {
        bytes: out,
        movie_duration_offset,
        fragment_duration_offset,
    }
}

enum Media<'a> {
    Video(&'a Video),
    Audio(&'a Audio),
}

fn track(out: &mut Vec<u8>, id: u32, media: &Media<'_>) {
    let trak = open_box(out, *b"trak");
    // Enabled and in the presentation.
    let tkhd = open_full_box(out, *b"tkhd", 0, 3);
    push_u32(out, 0);
    push_u32(out, 0);
    push_u32(out, id);
    push_u32(out, 0);
    push_u32(out, 0);
    out.extend_from_slice(&[0; 8]);
    push_u16(out, 0);
    push_u16(out, 0);
    push_u16(
        out,
        if matches!(media, Media::Audio(_)) {
            0x0100
        } else {
            0
        },
    );
    push_u16(out, 0);
    for value in MATRIX {
        push_u32(out, value);
    }
    let (width, height) = match media {
        Media::Video(video) => (video.width, video.height),
        Media::Audio(_) => (0, 0),
    };
    push_u32(out, width << 16);
    push_u32(out, height << 16);
    close_box(out, tkhd);

    let media_box = open_box(out, *b"mdia");
    let mdhd = open_full_box(out, *b"mdhd", 0, 0);
    push_u32(out, 0);
    push_u32(out, 0);
    push_u32(
        out,
        match media {
            Media::Video(_) => VIDEO_TIMESCALE,
            Media::Audio(_) => AUDIO_TIMESCALE,
        },
    );
    push_u32(out, 0);
    // "und", five bits a letter.
    push_u16(out, 0x55c4);
    push_u16(out, 0);
    close_box(out, mdhd);

    let hdlr = open_full_box(out, *b"hdlr", 0, 0);
    push_u32(out, 0);
    let (handler, name): ([u8; 4], &[u8]) = match media {
        Media::Video(_) => (*b"vide", b"Video\0"),
        Media::Audio(_) => (*b"soun", b"Sound\0"),
    };
    out.extend_from_slice(&handler);
    out.extend_from_slice(&[0; 12]);
    out.extend_from_slice(name);
    close_box(out, hdlr);

    let minf = open_box(out, *b"minf");
    match media {
        Media::Video(_) => {
            let vmhd = open_full_box(out, *b"vmhd", 0, 1);
            out.extend_from_slice(&[0; 8]);
            close_box(out, vmhd);
        }
        Media::Audio(_) => {
            let smhd = open_full_box(out, *b"smhd", 0, 0);
            out.extend_from_slice(&[0; 4]);
            close_box(out, smhd);
        }
    }
    let dinf = open_box(out, *b"dinf");
    let dref = open_full_box(out, *b"dref", 0, 0);
    push_u32(out, 1);
    // The data is in this file.
    let url = open_full_box(out, *b"url ", 0, 1);
    close_box(out, url);
    close_box(out, dref);
    close_box(out, dinf);

    let stbl = open_box(out, *b"stbl");
    let stsd = open_full_box(out, *b"stsd", 0, 0);
    push_u32(out, 1);
    match media {
        Media::Video(video) => video_entry(out, video),
        Media::Audio(audio) => audio_entry(out, audio),
    }
    close_box(out, stsd);
    // The samples are all in the fragments.
    for kind in [*b"stts", *b"stsc", *b"stco"] {
        let empty = open_full_box(out, kind, 0, 0);
        push_u32(out, 0);
        close_box(out, empty);
    }
    let sizes = open_full_box(out, *b"stsz", 0, 0);
    push_u32(out, 0);
    push_u32(out, 0);
    close_box(out, sizes);
    close_box(out, stbl);
    close_box(out, minf);
    close_box(out, media_box);
    close_box(out, trak);
}

fn video_entry(out: &mut Vec<u8>, video: &Video) {
    let (entry, config) = match video.codec {
        VideoCodec::H264 => (*b"avc1", *b"avcC"),
        VideoCodec::H265 => (*b"hvc1", *b"hvcC"),
        VideoCodec::Vp9 => (*b"vp09", *b"vpcC"),
        VideoCodec::Vp8 => (*b"vp08", *b"vpcC"),
        VideoCodec::Av1 => (*b"av01", *b"av1C"),
    };
    let start = open_box(out, entry);
    out.extend_from_slice(&[0; 6]);
    push_u16(out, 1);
    out.extend_from_slice(&[0; 16]);
    push_u16(out, u16::try_from(video.width).unwrap_or(u16::MAX));
    push_u16(out, u16::try_from(video.height).unwrap_or(u16::MAX));
    // 72 dots per inch both ways.
    push_u32(out, 0x0048_0000);
    push_u32(out, 0x0048_0000);
    push_u32(out, 0);
    push_u16(out, 1);
    out.extend_from_slice(&[0; 32]);
    push_u16(out, 0x0018);
    push_u16(out, 0xffff);
    let record = open_box(out, config);
    out.extend_from_slice(&video.config);
    close_box(out, record);
    // BT.709 throughout, in limited range, as the pictures are converted.
    let colr = open_box(out, *b"colr");
    out.extend_from_slice(b"nclx");
    push_u16(out, 1);
    push_u16(out, 1);
    push_u16(out, 1);
    out.push(0);
    close_box(out, colr);
    close_box(out, start);
}

fn audio_entry(out: &mut Vec<u8>, audio: &Audio) {
    let start = open_box(out, *b"Opus");
    out.extend_from_slice(&[0; 6]);
    push_u16(out, 1);
    out.extend_from_slice(&[0; 8]);
    push_u16(out, u16::from(audio.channels));
    push_u16(out, 16);
    push_u32(out, 0);
    push_u32(out, AUDIO_TIMESCALE << 16);
    let dops = open_box(out, *b"dOps");
    out.push(0);
    out.push(audio.channels);
    push_u16(out, audio.pre_skip);
    push_u32(out, AUDIO_TIMESCALE);
    push_u16(out, 0);
    out.push(0);
    close_box(out, dops);
    close_box(out, start);
}

fn fragment(sequence: u32, runs: &[(u32, Run)]) -> (Vec<u8>, Vec<usize>) {
    let mut out = Vec::new();
    let mut offsets = Vec::new();
    let moof = open_box(&mut out, *b"moof");
    let mfhd = open_full_box(&mut out, *b"mfhd", 0, 0);
    push_u32(&mut out, sequence);
    close_box(&mut out, mfhd);
    for (id, run) in runs {
        let traf = open_box(&mut out, *b"traf");
        // Data offsets count from this fragment.
        let tfhd = open_full_box(&mut out, *b"tfhd", 0, 0x02_0000);
        push_u32(&mut out, *id);
        close_box(&mut out, tfhd);
        let tfdt = open_full_box(&mut out, *b"tfdt", 1, 0);
        out.extend_from_slice(&run.start.to_be_bytes());
        close_box(&mut out, tfdt);
        // A data offset, and each sample's duration, size and flags.
        let trun = open_full_box(&mut out, *b"trun", 0, 0x701);
        push_u32(
            &mut out,
            u32::try_from(run.samples.len()).unwrap_or(u32::MAX),
        );
        offsets.push(out.len());
        push_u32(&mut out, 0);
        for sample in &run.samples {
            push_u32(&mut out, sample.duration);
            push_u32(
                &mut out,
                u32::try_from(sample.data.len()).unwrap_or(u32::MAX),
            );
            push_u32(&mut out, sample.flags);
        }
        close_box(&mut out, trun);
        close_box(&mut out, traf);
    }
    close_box(&mut out, moof);
    (out, offsets)
}

#[cfg(test)]
mod tests;
