//! Pictures read from files by `meridian-picture-loader`, a process of its
//! own for each picture that can open no file and connect nowhere, so that
//! a picture made to exploit a decoder reaches nothing of the program that
//! shows it.

mod dimensions;
mod shrink;

pub use dimensions::dimensions;
pub use shrink::{shrunk, shrunk_to};

use std::{
    ffi::OsStr,
    fs::File,
    io::{self, Read, Seek, Write},
    num::NonZero,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::ExitStatus,
    sync::{Arc, OnceLock},
    time::Duration,
};

/// Upper bound on encoded in-memory image bytes accepted by [`load_bytes`].
/// Keeps one caller from copying unbounded data into a memfd before the
/// sandboxed loader rejects it.
const MAX_ENCODED_BYTES: usize = 64 * 1024 * 1024;

const LOADER_NAME: &str = "meridian-picture-loader";
const FLATPAK_LIBEXECDIR: &str = "/app/libexec";

const LIBEXECDIR: &str = match option_env!("LIBEXECDIR") {
    Some(directory) => directory,
    None => "/usr/libexec",
};
const FALLBACK_LIBEXECDIRS: [&str; 3] = ["/usr/libexec", "/usr/lib/meridian", "/usr/lib"];

/// Matches the sandboxed loader's 1 GiB decoded image cap.
const MAX_DECODED_BYTES: u64 = 1 << 30;
/// Matches the sandboxed loader's animation frame count cap.
const MAX_ANIMATION_FRAMES: usize = 4096;
/// Single-picture output header: width, height, and drawing flag as LE `u32`s.
const PICTURE_HEADER_BYTES: usize = 12;
/// Multi-frame output header: width, height, drawing flag, frame count, and own dimensions.
const FRAMES_HEADER_BYTES: usize = 24;
/// Bounds diagnostic stderr read from the sandboxed loader so a noisy or
/// compromised child cannot exhaust parent memory.
const MAX_LOADER_STDERR_BYTES: usize = 4096;

/// The most loaders running at once in a process. Decoding is the
/// processor's work, so more than it has cores gains nothing, and each may
/// hold up to a gigabyte decoded: a folder of large pictures opened at
/// once queues instead of exhausting system memory.
const MAX_LOADERS: usize = 4;

/// A picture as read, upright: four bytes to a pixel, red, green, blue and
/// alpha, not premultiplied, row after row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    /// Drawn from a description of its shapes, an SVG, which draws as
    /// sharp at any size asked.
    pub drawing: bool,
}

impl Picture {
    /// Has each pixel's color multiplied by its alpha, as Wayland's
    /// buffers and most drawing take it.
    pub fn premultiply(&mut self) {
        for pixel in self.pixels.as_chunks_mut::<4>().0 {
            let alpha = u16::from(pixel[3]);
            for channel in &mut pixel[..3] {
                *channel =
                    u8::try_from((u16::from(*channel) * alpha + 127) / 255).unwrap_or(u8::MAX);
            }
        }
    }
}

/// Why a picture was not read.
#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error("cannot open picture file: {0}")]
    File(#[from] io::Error),
    #[error("picture path is not a regular file")]
    NotFile,
    #[error("cannot start picture loader {} ({error}); install meridian-picture-loader or set MERIDIAN_PICTURE_LOADER", .program.display())]
    Loader { program: PathBuf, error: io::Error },
    #[error("picture decoding failed: {0}")]
    Refused(String),
    #[error("failed to transfer picture data via shared memory: {0}")]
    Handover(io::Error),
    #[error("{}", format_ended(*status, detail))]
    Ended { status: ExitStatus, detail: String },
    #[error("picture loader timed out")]
    TimedOut,
    #[error(
        "picture loader returned truncated or invalid image data ({width}x{height} pixels, {length} bytes)"
    )]
    Short {
        width: u32,
        height: u32,
        length: usize,
    },
}

fn format_ended(status: ExitStatus, detail: &str) -> String {
    if detail.is_empty() {
        format!("picture loader exited with {status}")
    } else {
        format!("picture loader exited with {status}: {detail}")
    }
}

struct LoaderEnv<'a> {
    env_override: Option<&'a OsStr>,
    flatpak_libexec: Option<&'a Path>,
    libexec_dir: &'a Path,
    fallback_libexec_dirs: &'a [&'a Path],
    current_exe: Option<&'a Path>,
    path_env: Option<&'a OsStr>,
    euid: u32,
}

fn is_executable_file(path: &Path) -> bool {
    path.is_file() && rustix::fs::access(path, rustix::fs::Access::EXEC_OK).is_ok()
}

const fn is_trusted_dir_metadata(is_dir: bool, uid: u32, mode: u32, euid: u32) -> bool {
    if !is_dir {
        return false;
    }
    if uid == 0 {
        (mode & 0o022) == 0
    } else {
        uid == euid && (mode & 0o002) == 0
    }
}

fn is_trusted_dir(dir: &Path, euid: u32) -> bool {
    std::fs::metadata(dir)
        .is_ok_and(|meta| is_trusted_dir_metadata(meta.is_dir(), meta.uid(), meta.mode(), euid))
}

fn find_in_path(path_env: &OsStr, euid: u32) -> Option<PathBuf> {
    std::env::split_paths(path_env)
        .filter(|dir| !dir.as_os_str().is_empty() && dir.is_absolute() && is_trusted_dir(dir, euid))
        .map(|dir| dir.join(LOADER_NAME))
        .find(|candidate| is_executable_file(candidate))
}

fn loader_from(env: &LoaderEnv<'_>) -> PathBuf {
    if let Some(override_path) = env.env_override.filter(|value| !value.is_empty()) {
        return PathBuf::from(override_path);
    }
    if let Some(dir) = env.flatpak_libexec {
        let candidate = dir.join(LOADER_NAME);
        if is_executable_file(&candidate) {
            return candidate;
        }
    }
    let libexec_candidate = env.libexec_dir.join(LOADER_NAME);
    if is_executable_file(&libexec_candidate) {
        return libexec_candidate;
    }
    if let Some(dir) = env.current_exe.and_then(Path::parent) {
        let candidate = dir.join(LOADER_NAME);
        if is_executable_file(&candidate) {
            return candidate;
        }
    }
    for &dir in env.fallback_libexec_dirs {
        if dir == env.libexec_dir {
            continue;
        }
        let candidate = dir.join(LOADER_NAME);
        if is_executable_file(&candidate) {
            return candidate;
        }
    }
    if let Some(candidate) = env.path_env.and_then(|path| find_in_path(path, env.euid)) {
        return candidate;
    }
    libexec_candidate
}

/// The loader: `MERIDIAN_PICTURE_LOADER` when set and non-empty, else
/// `/app/libexec` inside Flatpak, `LIBEXECDIR`, the executable's directory,
/// standard distribution libexec directories, or a trusted `PATH` directory,
/// falling back to `LIBEXECDIR`.
pub fn loader() -> PathBuf {
    let env_override = std::env::var_os("MERIDIAN_PICTURE_LOADER");
    let flatpak_libexec = Path::new("/.flatpak-info")
        .exists()
        .then_some(Path::new(FLATPAK_LIBEXECDIR));
    let current_exe = std::env::current_exe().ok();
    let path_env = std::env::var_os("PATH");
    let fallback_dirs = FALLBACK_LIBEXECDIRS.map(Path::new);
    loader_from(&LoaderEnv {
        env_override: env_override.as_deref(),
        flatpak_libexec,
        libexec_dir: Path::new(LIBEXECDIR),
        fallback_libexec_dirs: &fallback_dirs,
        current_exe: current_exe.as_deref(),
        path_env: path_env.as_deref(),
        euid: rustix::process::geteuid().as_raw(),
    })
}

/// The picture in the file at `path`, within `largest` pixels a side when
/// that is given.
///
/// # Errors
///
/// The file cannot be opened or is no file, the loader cannot start, or
/// it tells why it decoded nothing.
pub async fn load(path: &Path, largest: Option<u32>) -> Result<Picture, LoadError> {
    load_drawn(path, largest, None).await
}

/// The same, a drawing drawn `drawn` pixels on its longest side when that
/// is given, larger or smaller than its own size: as large as it is shown.
///
/// # Errors
///
/// As [`load`].
pub async fn load_drawn(
    path: &Path,
    largest: Option<u32>,
    drawn: Option<u32>,
) -> Result<Picture, LoadError> {
    let mut arguments = Vec::new();
    if let Some(largest) = largest {
        arguments.extend(["--largest".to_owned(), largest.to_string()]);
    }
    if let Some(drawn) = drawn {
        arguments.extend(["--drawn".to_owned(), drawn.to_string()]);
    }
    loaded(path, &arguments).await
}

/// The picture in the file at `path` at the smallest size that still
/// covers `width` by `height` pixels, keeping its shape: scaled down from
/// a larger one, a drawing drawn at it, a smaller one as it is.
///
/// # Errors
///
/// As [`load`].
pub async fn load_covering(path: &Path, (width, height): (u32, u32)) -> Result<Picture, LoadError> {
    loaded(path, &["--cover".to_owned(), format!("{width}x{height}")]).await
}

/// A picture's frames, each with how long it shows, and the size the
/// picture has of its own, before it was scaled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frames {
    pub frames: Vec<(Picture, Duration)>,
    pub own: (u32, u32),
}

/// Every frame of the picture in the file at `path`, scaled down to the
/// smallest size that still covers `cover` when that is given: a moving
/// GIF, WebP or PNG's frames whole, as far as the loader reads them, and
/// any other picture as one frame shown for no time.
///
/// # Errors
///
/// As [`load`].
pub async fn load_frames(path: &Path, cover: Option<(u32, u32)>) -> Result<Frames, LoadError> {
    let mut arguments = vec!["--frames".to_owned()];
    if let Some((width, height)) = cover {
        arguments.extend(["--cover".to_owned(), format!("{width}x{height}")]);
    }
    let file = open_regular_file(path).await?;
    let pixels = run_loader(file, &arguments).await?;
    read_frames_from_memfd(pixels).await
}

/// Decodes an encoded picture from `bytes` in memory through the sandboxed
/// loader without writing a file to disk, within `largest` pixels a side
/// when given, and drawing an SVG at `drawn` pixels on its longest side.
///
/// # Errors
///
/// `bytes` exceeds the input limit, the memfd cannot be created, the loader
/// cannot start, or the loader rejects the data.
pub async fn load_bytes(
    bytes: Arc<[u8]>,
    largest: Option<u32>,
    drawn: Option<u32>,
) -> Result<Picture, LoadError> {
    if bytes.len() > MAX_ENCODED_BYTES {
        return Err(LoadError::Refused(format!(
            "encoded picture exceeds {MAX_ENCODED_BYTES} bytes"
        )));
    }
    let mut arguments = Vec::new();
    if let Some(largest) = largest {
        arguments.extend(["--largest".to_owned(), largest.to_string()]);
    }
    if let Some(drawn) = drawn {
        arguments.extend(["--drawn".to_owned(), drawn.to_string()]);
    }
    let input = meridian_loop::off_thread(move || {
        let mut memfd = rustix::fs::memfd_create("picture-input", rustix::fs::MemfdFlags::CLOEXEC)
            .map(File::from)?;
        memfd.write_all(&bytes)?;
        memfd.rewind()?;
        io::Result::Ok(memfd)
    })
    .await
    .map_err(|_| io::Error::other("picture writer panicked"))
    .and_then(|res| res)
    .map_err(LoadError::Handover)?;
    let pixels = run_loader(input, &arguments).await?;
    read_picture_from_memfd(pixels).await
}

async fn loaded(path: &Path, arguments: &[String]) -> Result<Picture, LoadError> {
    let file = open_regular_file(path).await?;
    let pixels = run_loader(file, arguments).await?;
    read_picture_from_memfd(pixels).await
}

async fn open_regular_file(path: &Path) -> Result<File, LoadError> {
    let path = path.to_path_buf();
    meridian_loop::off_thread(move || {
        // A pipe or a device would keep the loader reading for good, and a
        // pipe would not even open until written to.
        let file = File::options()
            .read(true)
            .custom_flags(rustix::fs::OFlags::NONBLOCK.bits().cast_signed())
            .open(&path)?;
        if !file.metadata()?.is_file() {
            return Err(LoadError::NotFile);
        }
        Ok(file)
    })
    .await
    .map_err(|_| LoadError::File(io::Error::other("picture opener panicked")))?
}

// 30 s covers software HEIF/JPEG XL decodes on low-power CPUs while preventing permanent Turn leaks.
const LOADER_TIMEOUT: Duration = Duration::from_secs(30);
// Bounds waiting for a killed loader to be reaped so an uninterruptible child cannot hold Turn forever.
const REAP_TIMEOUT: Duration = Duration::from_secs(2);

async fn with_deadline<T>(
    deadline: impl std::future::Future<Output = ()>,
    future: impl std::future::Future<Output = T>,
) -> Option<T> {
    let mut future = std::pin::pin!(future);
    let mut deadline = std::pin::pin!(deadline);
    std::future::poll_fn(|cx| {
        if let std::task::Poll::Ready(value) = future.as_mut().poll(cx) {
            return std::task::Poll::Ready(Some(value));
        }
        if deadline.as_mut().poll(cx).is_ready() {
            return std::task::Poll::Ready(None);
        }
        std::task::Poll::Pending
    })
    .await
}

async fn with_timeout<T>(
    timeout: Duration,
    future: impl std::future::Future<Output = T>,
) -> Option<T> {
    with_deadline(
        async {
            async_io::Timer::after(timeout).await;
        },
        future,
    )
    .await
}

async fn run_loader(file: File, arguments: &[String]) -> Result<File, LoadError> {
    run_loader_program(loader(), file, arguments, LOADER_TIMEOUT).await
}

async fn run_loader_program(
    program: PathBuf,
    file: File,
    arguments: &[String],
    timeout: Duration,
) -> Result<File, LoadError> {
    run_loader_until(program, file, arguments, async {
        async_io::Timer::after(timeout).await;
    })
    .await
}

async fn run_loader_until(
    program: PathBuf,
    file: File,
    arguments: &[String],
    deadline: impl std::future::Future<Output = ()>,
) -> Result<File, LoadError> {
    // The pixels are written to memory and read once the loader is done:
    // through a pipe, a wallpaper's many megabytes take a wake of this
    // loop for every few kilobytes.
    let pixels = rustix::fs::memfd_create("picture", rustix::fs::MemfdFlags::CLOEXEC)
        .map(File::from)
        .map_err(|error| LoadError::Handover(error.into()))?;
    let given = pixels.try_clone().map_err(LoadError::Handover)?;
    let (stderr_read, stderr_write) = io::pipe().map_err(LoadError::Handover)?;
    let _turn = Turn::taken().await;
    let mut child = async_process::Command::new(&program)
        .args(arguments)
        .stdin(std::process::Stdio::from(file))
        .stdout(std::process::Stdio::from(given))
        .stderr(std::process::Stdio::from(stderr_write))
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| LoadError::Loader {
            program: program.clone(),
            error,
        })?;
    let (stderr_tx, stderr_rx) = async_channel::bounded(1);
    // Drop the pipe read end once the diagnostic cap is reached so a spamming
    // child receives EPIPE/SIGPIPE instead of blocking or growing parent RAM.
    meridian_loop::spawn_off_thread(move || {
        let stderr = read_bounded(stderr_read, MAX_LOADER_STDERR_BYTES as u64).unwrap_or_default();
        let _ = stderr_tx.send_blocking(stderr);
    });
    let Some(status) = with_deadline(deadline, child.status()).await else {
        let _ = child.kill();
        let _ = with_timeout(REAP_TIMEOUT, child.status()).await;
        return Err(LoadError::TimedOut);
    };
    let status = status.map_err(|error| LoadError::Loader { program, error })?;
    let stderr = stderr_rx.recv().await.unwrap_or_default();
    if !status.success() {
        return Err(loader_exit_error(status, &stderr));
    }
    Ok(pixels)
}

fn loader_exit_error(status: ExitStatus, stderr: &[u8]) -> LoadError {
    let told = String::from_utf8_lossy(stderr);
    let detail = told
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
        .to_owned();
    if !detail.is_empty() && status.code() == Some(1) {
        LoadError::Refused(detail)
    } else {
        LoadError::Ended { status, detail }
    }
}

async fn read_picture_from_memfd(pixels: File) -> Result<Picture, LoadError> {
    meridian_loop::off_thread(move || {
        let mut pixels = pixels;
        pixels.rewind()?;
        read_picture_with_limit(pixels, MAX_DECODED_BYTES)
    })
    .await
    .map_err(|_| LoadError::Handover(io::Error::other("picture reader panicked")))?
    .map_err(LoadError::Handover)?
}

async fn read_frames_from_memfd(pixels: File) -> Result<Frames, LoadError> {
    meridian_loop::off_thread(move || {
        let mut pixels = pixels;
        pixels.rewind()?;
        read_frames_with_limit(pixels, MAX_DECODED_BYTES, MAX_ANIMATION_FRAMES)
    })
    .await
    .map_err(|_| LoadError::Handover(io::Error::other("picture reader panicked")))?
    .map_err(LoadError::Handover)?
}

fn read_bounded(reader: impl Read, limit: u64) -> io::Result<Vec<u8>> {
    let mut written = Vec::new();
    reader.take(limit).read_to_end(&mut written)?;
    Ok(written)
}

struct Turn(&'static async_channel::Sender<()>);

impl Turn {
    async fn taken() -> Self {
        static TURNS: OnceLock<(async_channel::Sender<()>, async_channel::Receiver<()>)> =
            OnceLock::new();
        let (given_back, waiting) = TURNS.get_or_init(|| {
            let most = std::thread::available_parallelism()
                .map_or(1, NonZero::get)
                .min(MAX_LOADERS);
            let (given_back, waiting) = async_channel::bounded(most);
            for _ in 0..most {
                let _ = given_back.try_send(());
            }
            (given_back, waiting)
        });
        // The channel is kept for good, so it never closes.
        let _ = waiting.recv().await;
        Self(given_back)
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let _ = self.0.try_send(());
    }
}

fn pixel_bytes(width: u32, height: u32) -> Option<usize> {
    if width == 0 || height == 0 {
        return None;
    }
    let bytes = u64::from(width)
        .checked_mul(u64::from(height))?
        .checked_mul(4)?;
    if bytes > MAX_DECODED_BYTES {
        return None;
    }
    usize::try_from(bytes).ok()
}

fn read_exact_or_short(reader: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut read = 0;
    while read < buf.len() {
        match reader.read(&mut buf[read..]) {
            Ok(0) => break,
            Ok(count) => read += count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(read)
}

fn read_picture_with_limit(
    mut reader: impl Read,
    max_decoded: u64,
) -> io::Result<Result<Picture, LoadError>> {
    let mut header = [0_u8; PICTURE_HEADER_BYTES];
    let header_len = read_exact_or_short(&mut reader, &mut header)?;
    if header_len < header.len() {
        return Ok(Err(LoadError::Short {
            width: 0,
            height: 0,
            length: header_len,
        }));
    }
    let width = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
    let height = u32::from_le_bytes([header[4], header[5], header[6], header[7]]);
    let drawing = u32::from_le_bytes([header[8], header[9], header[10], header[11]]);
    let Some(expected) = pixel_bytes(width, height).filter(|&bytes| bytes as u64 <= max_decoded)
    else {
        return Ok(Err(LoadError::Short {
            width,
            height,
            length: 0,
        }));
    };
    let pixels = read_bounded(reader, max_decoded.saturating_add(1))?;
    if pixels.len() != expected {
        return Ok(Err(LoadError::Short {
            width,
            height,
            length: pixels.len(),
        }));
    }
    Ok(Ok(Picture {
        width,
        height,
        pixels,
        drawing: drawing == 1,
    }))
}

fn read_frames_with_limit(
    mut reader: impl Read,
    max_decoded: u64,
    max_frames: usize,
) -> io::Result<Result<Frames, LoadError>> {
    let mut header = [0_u8; FRAMES_HEADER_BYTES];
    let header_len = read_exact_or_short(&mut reader, &mut header)?;
    if header_len < header.len() {
        return Ok(Err(LoadError::Short {
            width: 0,
            height: 0,
            length: header_len,
        }));
    }
    let word = |at: usize| {
        u32::from_le_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]])
    };
    let (width, height, drawing, count, own_width, own_height) =
        (word(0), word(4), word(8), word(12), word(16), word(20));
    let short = |length| {
        Ok(Err(LoadError::Short {
            width,
            height,
            length,
        }))
    };
    let Some(frame_pixels) = pixel_bytes(width, height) else {
        return short(header_len);
    };
    let Ok(count) = usize::try_from(count) else {
        return short(header_len);
    };
    let total_pixels = u64::try_from(frame_pixels)
        .ok()
        .and_then(|bytes| bytes.checked_mul(count as u64));
    if count == 0 || count > max_frames || total_pixels.is_none_or(|total| total > max_decoded) {
        return short(header_len);
    }
    let mut frames = Vec::with_capacity(count);
    let mut bytes_read = header_len;
    for _ in 0..count {
        let mut delay_bytes = [0_u8; 4];
        let delay_len = read_exact_or_short(&mut reader, &mut delay_bytes)?;
        bytes_read = bytes_read.saturating_add(delay_len);
        if delay_len < delay_bytes.len() {
            return short(bytes_read);
        }
        let pixels = read_bounded(reader.by_ref(), frame_pixels as u64)?;
        let pixel_len = pixels.len();
        bytes_read = bytes_read.saturating_add(pixel_len);
        if pixel_len < frame_pixels {
            return short(bytes_read);
        }
        let delay = u32::from_le_bytes(delay_bytes);
        frames.push((
            Picture {
                width,
                height,
                pixels,
                drawing: drawing == 1,
            },
            Duration::from_millis(u64::from(delay)),
        ));
    }
    let mut trailing = [0_u8; 1];
    if read_exact_or_short(&mut reader, &mut trailing)? != 0 {
        return short(bytes_read.saturating_add(1));
    }
    Ok(Ok(Frames {
        frames,
        own: (own_width, own_height),
    }))
}

#[cfg(test)]
fn frames_taken(written: &[u8]) -> Result<Frames, LoadError> {
    read_frames_with_limit(written, MAX_DECODED_BYTES, MAX_ANIMATION_FRAMES)
        .expect("in-memory frames read")
}

#[cfg(test)]
mod tests;
