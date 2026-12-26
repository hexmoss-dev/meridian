//! Decodes the picture on its standard input and writes it to its standard
//! output: its width and height and whether it is a drawing (1) or not (0),
//! four bytes each in little-endian order, then its pixels, red, green, blue
//! and alpha, not premultiplied, row after row, turned upright as its
//! metadata says. `--largest N` scales it down to at most N pixels a side.
//! `--drawn N` draws a drawing, which has no pixels of its own, N pixels on
//! its longest side, larger or smaller than the size it gives itself.
//! `--cover WxH` scales it down to the smallest size that still covers W by
//! H pixels, keeping its shape, and draws a drawing at that size.
//! `--frames` writes every frame of a moving picture, each scaled as asked:
//! after the width, height and drawing, the number of frames and the
//! picture's own width and height before it was scaled, then each frame's
//! delay in milliseconds before its pixels; a still picture is one frame
//! with no delay.
//!
//! Before it reads a byte of the picture, the loader takes a limit on its
//! time and memory, and then gives up opening files, connecting anywhere,
//! starting any process (threads of its own it may start) and every system
//! call decoding does not need, so that a picture made to exploit a decoder
//! reaches nothing. What fails is told in one line on its standard error,
//! with status 1.

mod heif;
mod sandbox;
mod shrink;

use std::{
    io::{self, Read, Write},
    process::ExitCode,
    sync::{Arc, Condvar, Mutex, PoisonError},
    thread::JoinHandle,
    time::{Duration, Instant},
};

use resvg::{tiny_skia, usvg};

/// The most of a file read, and of memory a decoder may take.
const MAX_READ: u64 = 512 << 20;
const MAX_DECODED: u64 = 1 << 30;
/// How many pixels a side a picture without a size of its own, a drawing,
/// is drawn at most.
const MAX_DRAWN: u32 = 16_384;
/// The most bytes of frames a moving picture is read to, as scaled: the
/// frames past it are left out.
const MAX_FRAMES: usize = 256 << 20;
/// Caps animated image frame count so tiny 1x1 animations cannot multiply
/// per-frame allocations.
const MAX_ANIMATION_FRAMES: usize = 4096;
/// Maximum encoded input accepted per request in `--batch` mode (4 MiB).
const BATCH_MAX_INPUT: usize = 4 << 20;
/// Maximum decoded RGBA bytes produced per request in `--batch` mode (16 MiB).
const BATCH_MAX_DECODED: u64 = 16 << 20;
/// Maximum requests served by one `--batch` process before exiting cleanly so
/// CPU rlimit and allocator arenas stay bounded.
const BATCH_MAX_JOBS: u32 = 128;
/// Maximum UTF-8 error detail returned in a `--batch` error frame.
const BATCH_MAX_ERROR_BYTES: usize = 512;
const BATCH_STATUS_OK: u32 = 0;
const BATCH_STATUS_ERROR: u32 = 1;
const BATCH_STATUS_UNSUPPORTED: u32 = 2;
/// Exit status for unknown or invalid CLI flags so callers can distinguish
/// unsupported options from runtime decode or sandbox errors.
const EXIT_BAD_ARGUMENT: u8 = 2;
/// Startup handshake written on stdout in `--batch --ready` mode once the
/// sandbox is active and the worker is accepting requests.
const BATCH_READY_MAGIC: [u8; 4] = *b"MBL1";
/// Default idle lifetime for a `--batch` worker waiting on stdin (30 s,
/// exceeding the toolkit pool's 15 s TTL so the pool reaps cleanly first).
const BATCH_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
/// Bounds for `--idle-ms` so batch idle timeouts remain finite and non-zero.
const MIN_BATCH_IDLE_MS: u64 = 10;
const MAX_BATCH_IDLE_MS: u64 = 300_000;

/// A picture decoded: straight RGBA, row after row.
pub struct Picture {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Asked {
    largest: Option<u32>,
    drawn: Option<u32>,
    cover: Option<(u32, u32)>,
    frames: bool,
    batch: bool,
    ready: bool,
    idle_ms: Option<u64>,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
enum ArgumentError {
    #[error("--cover takes a size like 2880x1800, not {0}")]
    CoverSize(String),
    #[error("unknown argument {0}")]
    Unknown(String),
    #[error("{argument} takes a number of pixels, not {value}")]
    PixelCount { argument: String, value: String },
    #[error("--idle-ms takes milliseconds in {min}..={max}, not {value}")]
    IdleTimeout { value: String, min: u64, max: u64 },
}

#[derive(Debug, thiserror::Error)]
enum LoaderError {
    #[error(transparent)]
    Argument(#[from] ArgumentError),
    #[error(transparent)]
    Sandbox(#[from] sandbox::SandboxError),
    #[error("the picture was not read: {0}")]
    Input(io::Error),
    #[error("the picture was not handed back: {0}")]
    Output(io::Error),
    #[error("not read: {0}")]
    ReadIo(io::Error),
    #[error("not decoded: {0}")]
    Image(#[from] image::ImageError),
    #[error("not decoded: no frames")]
    NoFrames,
    #[error("not decoded: {0}")]
    JpegXl(String),
    #[error("{width}x{height} pixels")]
    TooManyPixels { width: u32, height: u32 },
    #[error("not decoded: {0} channels")]
    Channels(u32),
    #[error(transparent)]
    Heif(#[from] heif::DecodeError),
    #[error("not read: {0}")]
    Svg(#[from] usvg::Error),
    #[error("no room for {width}x{height} pixels")]
    Pixmap { width: u32, height: u32 },
}

fn exit_code_for_error(error: &LoaderError) -> ExitCode {
    match error {
        LoaderError::Argument(_) => ExitCode::from(EXIT_BAD_ARGUMENT),
        _ => ExitCode::FAILURE,
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            exit_code_for_error(&error)
        }
    }
}

fn read_stdin_bounded<R: Read>(reader: R, limit: u64) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    reader
        .take(limit.saturating_add(1))
        .read_to_end(&mut data)?;
    if data.len() as u64 > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("input exceeds {limit} bytes"),
        ));
    }
    Ok(data)
}

fn run() -> Result<(), LoaderError> {
    let asked = asked(std::env::args().skip(1))?;
    if asked.batch {
        let idle_timeout = asked
            .idle_ms
            .map_or(BATCH_IDLE_TIMEOUT, Duration::from_millis);
        return run_batch(asked.ready, idle_timeout);
    }
    sandbox::limit()?;
    let data = read_stdin_bounded(io::stdin().lock(), MAX_READ).map_err(LoaderError::Input)?;
    // A drawing's text is set in the system's fonts, found while files can
    // still be opened.
    let drawn = kind(&data) == Kind::Drawing;
    let fonts = drawn.then(system_fonts);
    // As are HEIF's decoders, loaded from the system, and the processors
    // the loader works on, counted from files. A decoder that cannot be
    // loaded says so as a picture needs it.
    if kind(&data) == Kind::Heif {
        let _ = meridian_media::de265::load();
        let _ = meridian_media::dav1d::load();
    }
    let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    sandbox::enter()?;
    let heif = || heif::decode(&data, threads).map_err(LoaderError::from);
    let mut out = io::stdout().lock();
    let written = if asked.frames {
        let (own, frames) = match kind(&data) {
            Kind::Raster => frames(data, &asked, threads)?,
            Kind::JpegXl => still(jpeg_xl(&data)?, &asked, threads),
            Kind::Heif => still(heif()?, &asked, threads),
            Kind::Drawing => {
                let (picture, own) = drawing(&data, fonts, &asked)?;
                (own, vec![(0, scaled(picture, &asked, threads))])
            }
        };
        let (width, height) = frames
            .first()
            .map_or((0, 0), |(_, picture)| (picture.width, picture.height));
        let count = u32::try_from(frames.len()).unwrap_or(u32::MAX);
        [width, height, u32::from(drawn), count, own.0, own.1]
            .iter()
            .try_for_each(|word| out.write_all(&word.to_le_bytes()))
            .and_then(|()| {
                frames.iter().try_for_each(|(delay, picture)| {
                    out.write_all(&delay.to_le_bytes())?;
                    out.write_all(&picture.pixels)
                })
            })
    } else {
        let picture = match kind(&data) {
            Kind::JpegXl => jpeg_xl(&data)?,
            Kind::Heif => heif()?,
            Kind::Drawing => drawing(&data, fonts, &asked)?.0,
            Kind::Raster => raster(data)?,
        };
        let picture = scaled(picture, &asked, threads);
        out.write_all(&picture.width.to_le_bytes())
            .and_then(|()| out.write_all(&picture.height.to_le_bytes()))
            .and_then(|()| out.write_all(&u32::from(drawn).to_le_bytes()))
            .and_then(|()| out.write_all(&picture.pixels))
    };
    written
        .and_then(|()| out.flush())
        .map_err(LoaderError::Output)
}

enum BatchReply {
    Ok(Picture),
    Error(String),
    Unsupported,
}

fn read_batch_header(stdin: &mut impl Read, header: &mut [u8; 12]) -> Result<bool, LoaderError> {
    let mut filled = 0;
    while filled < header.len() {
        match stdin.read(&mut header[filled..]) {
            Ok(0) if filled == 0 => return Ok(false),
            Ok(0) => {
                return Err(LoaderError::Input(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "truncated batch request header",
                )));
            }
            Ok(count) => filled += count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(LoaderError::Input(error)),
        }
    }
    Ok(true)
}

struct BatchIdleState {
    idle_since: Option<Instant>,
    finished: bool,
}

struct BatchIdleGuard {
    shared: Arc<(Mutex<BatchIdleState>, Condvar)>,
    handle: Option<JoinHandle<()>>,
}

impl BatchIdleGuard {
    fn start(timeout: Duration) -> Self {
        let shared = Arc::new((
            Mutex::new(BatchIdleState {
                idle_since: None,
                finished: false,
            }),
            Condvar::new(),
        ));
        let watch = Arc::clone(&shared);
        // Uses only futex, clock_gettime, and exit_group, all kept by the seccomp filter.
        let handle = std::thread::spawn(move || {
            let (lock, condvar) = &*watch;
            let mut state = lock.lock().unwrap_or_else(PoisonError::into_inner);
            loop {
                if state.finished {
                    return;
                }
                if let Some(since) = state.idle_since {
                    match timeout.checked_sub(since.elapsed()) {
                        Some(remaining) if !remaining.is_zero() => {
                            state = condvar
                                .wait_timeout(state, remaining)
                                .unwrap_or_else(PoisonError::into_inner)
                                .0;
                        }
                        _ => std::process::exit(0),
                    }
                } else {
                    state = condvar.wait(state).unwrap_or_else(PoisonError::into_inner);
                }
            }
        });
        Self {
            shared,
            handle: Some(handle),
        }
    }

    fn mark_idle(&self) {
        let (lock, condvar) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(PoisonError::into_inner);
        state.idle_since = Some(Instant::now());
        condvar.notify_one();
    }

    fn mark_busy(&self) {
        let (lock, condvar) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(PoisonError::into_inner);
        state.idle_since = None;
        condvar.notify_one();
    }
}

impl Drop for BatchIdleGuard {
    fn drop(&mut self) {
        let (lock, condvar) = &*self.shared;
        {
            let mut state = lock.lock().unwrap_or_else(PoisonError::into_inner);
            state.finished = true;
            condvar.notify_one();
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn run_batch(announce_ready: bool, idle_timeout: Duration) -> Result<(), LoaderError> {
    sandbox::limit()?;
    let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    sandbox::enter()?;
    if announce_ready {
        let mut out = io::stdout().lock();
        out.write_all(&BATCH_READY_MAGIC)
            .and_then(|()| out.flush())
            .map_err(LoaderError::Output)?;
    }
    let idle_guard = BatchIdleGuard::start(idle_timeout);
    let mut stdin = io::stdin().lock();
    run_batch_loop(
        &mut stdin,
        |reply| {
            let mut stdout = io::stdout().lock();
            write_batch_response(&mut stdout, reply)
        },
        threads,
        Some(&idle_guard),
    )
}

fn run_batch_loop<R: Read>(
    stdin: &mut R,
    mut respond: impl FnMut(BatchReply) -> Result<(), LoaderError>,
    threads: usize,
    idle_guard: Option<&BatchIdleGuard>,
) -> Result<(), LoaderError> {
    let mut header = [0_u8; 12];
    for _ in 0..BATCH_MAX_JOBS {
        if let Some(guard) = idle_guard {
            guard.mark_idle();
        }
        let has_next = read_batch_header(stdin, &mut header)?;
        if let Some(guard) = idle_guard {
            guard.mark_busy();
        }
        if !has_next {
            break;
        }
        let input_len = u32::from_le_bytes([header[0], header[1], header[2], header[3]]) as usize;
        let largest = non_zero(u32::from_le_bytes([
            header[4], header[5], header[6], header[7],
        ]));
        let drawn = non_zero(u32::from_le_bytes([
            header[8], header[9], header[10], header[11],
        ]));
        if input_len == 0 || input_len > BATCH_MAX_INPUT {
            return Err(LoaderError::Input(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("batch input length {input_len} out of bounds"),
            )));
        }
        let mut data = vec![0_u8; input_len];
        stdin.read_exact(&mut data).map_err(LoaderError::Input)?;
        respond(decode_batch_item(data, largest, drawn, threads))?;
    }
    Ok(())
}

const fn non_zero(value: u32) -> Option<u32> {
    if value == 0 { None } else { Some(value) }
}

fn decode_batch_item(
    data: Vec<u8>,
    largest: Option<u32>,
    drawn: Option<u32>,
    threads: usize,
) -> BatchReply {
    let decoded = match kind(&data) {
        Kind::Drawing | Kind::Heif => return BatchReply::Unsupported,
        Kind::JpegXl => jpeg_xl_with_limit(&data, BATCH_MAX_DECODED),
        Kind::Raster => raster_with_limit(data, BATCH_MAX_DECODED),
    };
    let picture = match decoded {
        Ok(picture) => picture,
        Err(LoaderError::TooManyPixels { .. }) => return BatchReply::Unsupported,
        Err(error) => return BatchReply::Error(error.to_string()),
    };
    let picture = scaled(
        picture,
        &Asked {
            largest,
            drawn,
            ..Asked::default()
        },
        threads,
    );
    if picture.pixels.len() as u64 > BATCH_MAX_DECODED {
        return BatchReply::Unsupported;
    }
    BatchReply::Ok(picture)
}

fn write_batch_response(out: &mut impl Write, reply: BatchReply) -> Result<(), LoaderError> {
    let (header, payload): ([u32; 5], Vec<u8>) = match reply {
        BatchReply::Ok(picture) => (
            [
                BATCH_STATUS_OK,
                picture.width,
                picture.height,
                0,
                u32::try_from(picture.pixels.len()).unwrap_or(u32::MAX),
            ],
            picture.pixels,
        ),
        BatchReply::Error(message) => {
            let trimmed = truncate_utf8(&message, BATCH_MAX_ERROR_BYTES);
            (
                [
                    BATCH_STATUS_ERROR,
                    0,
                    0,
                    0,
                    u32::try_from(trimmed.len()).unwrap_or(u32::MAX),
                ],
                trimmed.as_bytes().to_vec(),
            )
        }
        BatchReply::Unsupported => ([BATCH_STATUS_UNSUPPORTED, 0, 0, 0, 0], Vec::new()),
    };
    header
        .iter()
        .try_for_each(|word| out.write_all(&word.to_le_bytes()))
        .and_then(|()| out.write_all(&payload))
        .and_then(|()| out.flush())
        .map_err(LoaderError::Output)
}

fn truncate_utf8(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn scaled(mut picture: Picture, asked: &Asked, threads: usize) -> Picture {
    if let Some(size) = asked
        .cover
        .and_then(|cover| covering((picture.width, picture.height), cover))
    {
        picture = shrink::shrunk(&picture, size, threads);
    }
    if let Some(size) = asked
        .largest
        .and_then(|largest| fitted((picture.width, picture.height), largest))
    {
        picture = shrink::shrunk(&picture, size, threads);
    }
    picture
}

fn asked(mut arguments: impl Iterator<Item = String>) -> Result<Asked, ArgumentError> {
    let mut asked = Asked::default();
    while let Some(argument) = arguments.next() {
        if argument == "--frames" {
            asked.frames = true;
            continue;
        }
        if argument == "--batch" {
            asked.batch = true;
            continue;
        }
        if argument == "--ready" {
            asked.ready = true;
            continue;
        }
        if argument == "--idle-ms" {
            let value = arguments.next().unwrap_or_default();
            let ms = value
                .parse::<u64>()
                .ok()
                .filter(|ms| (MIN_BATCH_IDLE_MS..=MAX_BATCH_IDLE_MS).contains(ms))
                .ok_or(ArgumentError::IdleTimeout {
                    value,
                    min: MIN_BATCH_IDLE_MS,
                    max: MAX_BATCH_IDLE_MS,
                })?;
            asked.idle_ms = Some(ms);
            continue;
        }
        if argument == "--cover" {
            let size = arguments.next().unwrap_or_default();
            let sides = size
                .split_once('x')
                .and_then(|(width, height)| width.parse().ok().zip(height.parse().ok()))
                .filter(|&(width, height): &(u32, u32)| width > 0 && height > 0);
            asked.cover = Some(sides.ok_or(ArgumentError::CoverSize(size))?);
            continue;
        }
        let side = match argument.as_str() {
            "--largest" => &mut asked.largest,
            "--drawn" => &mut asked.drawn,
            _ => return Err(ArgumentError::Unknown(argument)),
        };
        let pixels = arguments.next().unwrap_or_default();
        *side = Some(
            pixels
                .parse()
                .ok()
                .filter(|&pixels: &u32| pixels > 0)
                .ok_or(ArgumentError::PixelCount {
                    argument,
                    value: pixels,
                })?,
        );
    }
    Ok(asked)
}

#[derive(Debug, PartialEq, Eq)]
enum Kind {
    JpegXl,
    Heif,
    Drawing,
    Raster,
}

fn kind(data: &[u8]) -> Kind {
    const BOX: &[u8] = b"\0\0\0\x0cJXL \r\n\x87\n";
    if data.starts_with(&[0xFF, 0x0A]) || data.starts_with(BOX) {
        return Kind::JpegXl;
    }
    if heif::is_heif(data) {
        return Kind::Heif;
    }
    if data.starts_with(&[0x1F, 0x8B]) {
        return Kind::Drawing;
    }
    let head = &data[..data.len().min(4096)];
    let text = head.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(head);
    let text = text.trim_ascii_start();
    if text.starts_with(b"<") && head.windows(4).any(|window| window == b"<svg") {
        return Kind::Drawing;
    }
    Kind::Raster
}

fn decoded_limits() -> image::Limits {
    decoded_limits_for(MAX_DECODED)
}

fn decoded_limits_for(max_decoded: u64) -> image::Limits {
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(max_decoded);
    limits
}

fn checked_decoded_bytes(width: u32, height: u32, channels: u32) -> Result<usize, LoaderError> {
    checked_decoded_bytes_for(width, height, channels, MAX_DECODED)
}

fn checked_decoded_bytes_for(
    width: u32,
    height: u32,
    channels: u32,
    max_decoded: u64,
) -> Result<usize, LoaderError> {
    if !(1..=4).contains(&channels) {
        return Err(LoaderError::Channels(channels));
    }
    let pixels = u64::from(width)
        .checked_mul(u64::from(height))
        .filter(|&count| count > 0)
        .ok_or(LoaderError::TooManyPixels { width, height })?;
    let rgba_bytes = pixels
        .checked_mul(4)
        .filter(|&bytes| bytes <= max_decoded)
        .ok_or(LoaderError::TooManyPixels { width, height })?;
    let sample_bytes = pixels
        .checked_mul(u64::from(channels))
        .filter(|&bytes| bytes <= rgba_bytes)
        .ok_or(LoaderError::TooManyPixels { width, height })?;
    usize::try_from(sample_bytes).map_err(|_| LoaderError::TooManyPixels { width, height })
}

fn raster(data: Vec<u8>) -> Result<Picture, LoaderError> {
    raster_with_limit(data, MAX_DECODED)
}

fn raster_with_limit(data: Vec<u8>, max_decoded: u64) -> Result<Picture, LoaderError> {
    use image::ImageDecoder;
    let mut reader = image::ImageReader::new(io::Cursor::new(data))
        .with_guessed_format()
        .map_err(LoaderError::ReadIo)?;
    reader.limits(decoded_limits_for(max_decoded));
    let mut decoder = reader.into_decoder()?;
    let (width, height) = decoder.dimensions();
    checked_decoded_bytes_for(width, height, 4, max_decoded)?;
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut picture = image::DynamicImage::from_decoder(decoder)?;
    picture.apply_orientation(orientation);
    let picture = picture.into_rgba8();
    Ok(Picture {
        width: picture.width(),
        height: picture.height(),
        pixels: picture.into_raw(),
    })
}

type Frames = ((u32, u32), Vec<(u32, Picture)>);

fn still(picture: Picture, asked: &Asked, threads: usize) -> Frames {
    let own = (picture.width, picture.height);
    (own, vec![(0, scaled(picture, asked, threads))])
}

fn frames(data: Vec<u8>, asked: &Asked, threads: usize) -> Result<Frames, LoaderError> {
    if let Some(moving) = moving(&data)? {
        return collect_frames(moving, asked, threads, MAX_FRAMES);
    }
    Ok(still(raster(data)?, asked, threads))
}

fn collect_frames(
    moving: image::Frames<'_>,
    asked: &Asked,
    threads: usize,
    max_frames: usize,
) -> Result<Frames, LoaderError> {
    let mut frames = Vec::new();
    let mut own = (0, 0);
    let mut taken = 0_usize;
    for frame in moving {
        if frames.len() >= MAX_ANIMATION_FRAMES {
            break;
        }
        let frame = frame?;
        let (numerator, denominator) = frame.delay().numer_denom_ms();
        let delay = numerator / denominator.max(1);
        let buffer = frame.into_buffer();
        own = (buffer.width(), buffer.height());
        let picture = scaled(
            Picture {
                width: buffer.width(),
                height: buffer.height(),
                pixels: buffer.into_raw(),
            },
            asked,
            threads,
        );
        let next = taken.saturating_add(picture.pixels.len());
        if next > max_frames {
            if frames.is_empty() {
                return Err(LoaderError::TooManyPixels {
                    width: picture.width,
                    height: picture.height,
                });
            }
            break;
        }
        taken = next;
        frames.push((delay, picture));
    }
    if frames.is_empty() {
        return Err(LoaderError::NoFrames);
    }
    Ok((own, frames))
}

fn moving(data: &[u8]) -> Result<Option<image::Frames<'_>>, LoaderError> {
    use image::{AnimationDecoder, ImageDecoder, ImageFormat, codecs};
    let cursor = io::Cursor::new(data);
    let limits = decoded_limits();
    Ok(match image::guess_format(data).ok() {
        Some(ImageFormat::Gif) => {
            let mut decoder = codecs::gif::GifDecoder::new(cursor)?;
            decoder.set_limits(limits)?;
            let (width, height) = decoder.dimensions();
            checked_decoded_bytes(width, height, 4)?;
            Some(decoder.into_frames())
        }
        Some(ImageFormat::WebP) => {
            let mut decoder = codecs::webp::WebPDecoder::new(cursor)?;
            decoder.set_limits(limits)?;
            if decoder.has_animation() {
                let (width, height) = decoder.dimensions();
                checked_decoded_bytes(width, height, 4)?;
                Some(decoder.into_frames())
            } else {
                None
            }
        }
        Some(ImageFormat::Png) => {
            let decoder = codecs::png::PngDecoder::with_limits(cursor, limits)?;
            if decoder.is_apng()? {
                let (width, height) = decoder.dimensions();
                checked_decoded_bytes(width, height, 4)?;
                Some(decoder.apng()?.into_frames())
            } else {
                None
            }
        }
        _ => None,
    })
}

fn jpeg_xl(data: &[u8]) -> Result<Picture, LoaderError> {
    jpeg_xl_with_limit(data, MAX_DECODED)
}

fn jpeg_xl_with_limit(data: &[u8], max_decoded: u64) -> Result<Picture, LoaderError> {
    use jxl_oxide::{AllocTracker, EnumColourEncoding, JxlImage, JxlThreadPool, RenderingIntent};
    let most = usize::try_from(max_decoded).unwrap_or(usize::MAX);
    let mut image = JxlImage::builder()
        .pool(JxlThreadPool::none())
        .alloc_tracker(AllocTracker::with_limit(most))
        .read(data)
        .map_err(|error| LoaderError::JpegXl(error.to_string()))?;
    image.request_color_encoding(EnumColourEncoding::srgb(RenderingIntent::Relative));
    let render = image
        .render_frame(0)
        .map_err(|error| LoaderError::JpegXl(error.to_string()))?;
    let mut stream = render.stream();
    let (width, height, channels) = (stream.width(), stream.height(), stream.channels());
    let sample_bytes = checked_decoded_bytes_for(width, height, channels, max_decoded)?;
    let mut samples = vec![0_u8; sample_bytes];
    stream.write_to_buffer(&mut samples);
    let pixels = match channels {
        1 => samples
            .iter()
            .flat_map(|&grey| [grey, grey, grey, 255])
            .collect(),
        2 => (samples.as_chunks::<2>().0.iter())
            .flat_map(|pixel| [pixel[0], pixel[0], pixel[0], pixel[1]])
            .collect(),
        3 => (samples.as_chunks::<3>().0.iter())
            .flat_map(|pixel| [pixel[0], pixel[1], pixel[2], 255])
            .collect(),
        4 => samples,
        _ => return Err(LoaderError::Channels(channels)),
    };
    Ok(Picture {
        width,
        height,
        pixels,
    })
}

fn system_fonts() -> Arc<usvg::fontdb::Database> {
    let mut fonts = usvg::fontdb::Database::new();
    fonts.load_system_fonts();
    Arc::new(fonts)
}

fn drawing(
    data: &[u8],
    fonts: Option<Arc<usvg::fontdb::Database>>,
    asked: &Asked,
) -> Result<(Picture, (u32, u32)), LoaderError> {
    let mut options = usvg::Options::default();
    if let Some(fonts) = fonts {
        options.fontdb = fonts;
    }
    let tree = usvg::Tree::from_data(data, &options)?;
    let size = tree.size();
    let longest = size.width().max(size.height());
    let most = asked
        .largest
        .map_or(MAX_DRAWN, |largest| largest.min(MAX_DRAWN));
    let scale = match (asked.drawn, asked.cover) {
        (Some(drawn), _) => drawn.min(most) as f32 / longest,
        (None, Some((width, height))) => (width as f32 / size.width())
            .max(height as f32 / size.height())
            .min(most as f32 / longest),
        (None, None) => (most as f32 / longest).min(1.0),
    };
    // Covering is rounded up, for the drawing to cover all it is asked to.
    let round = if asked.cover.is_some() && asked.drawn.is_none() {
        f32::ceil
    } else {
        f32::round
    };
    let scaled = |length: f32| (round(length * scale) as u32).clamp(1, MAX_DRAWN);
    let (width, height) = (scaled(size.width()), scaled(size.height()));
    let mut canvas =
        tiny_skia::Pixmap::new(width, height).ok_or(LoaderError::Pixmap { width, height })?;
    let transform = tiny_skia::Transform::from_scale(
        width as f32 / size.width(),
        height as f32 / size.height(),
    );
    resvg::render(&tree, transform, &mut canvas.as_mut());
    let pixels = (canvas.pixels().iter())
        .flat_map(|pixel| {
            let color = pixel.demultiply();
            [color.red(), color.green(), color.blue(), color.alpha()]
        })
        .collect();
    let own = |length: f32| (length.round() as u32).clamp(1, MAX_DRAWN);
    let picture = Picture {
        width,
        height,
        pixels,
    };
    Ok((picture, (own(size.width()), own(size.height()))))
}

fn fitted((width, height): (u32, u32), largest: u32) -> Option<(u32, u32)> {
    let longest = width.max(height);
    if longest <= largest {
        return None;
    }
    let scaled = |side: u32| {
        u32::try_from(u64::from(side) * u64::from(largest) / u64::from(longest))
            .unwrap_or(largest)
            .max(1)
    };
    Some((scaled(width), scaled(height)))
}

fn covering(
    (width, height): (u32, u32),
    (cover_width, cover_height): (u32, u32),
) -> Option<(u32, u32)> {
    let (width, height) = (u64::from(width), u64::from(height));
    let (cover_width, cover_height) = (u64::from(cover_width), u64::from(cover_height));
    // Whichever side needs the larger share of itself sets the scale.
    let (to_width, to_height) = if cover_width * height >= cover_height * width {
        (cover_width, (height * cover_width).div_ceil(width))
    } else {
        ((width * cover_height).div_ceil(height), cover_height)
    };
    if to_width >= width || to_height >= height {
        return None;
    }
    Some((
        u32::try_from(to_width.max(1)).ok()?,
        u32::try_from(to_height.max(1)).ok()?,
    ))
}

#[cfg(test)]
mod tests;
