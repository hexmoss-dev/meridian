//! A recording from start to end: a frame always asked of the compositor,
//! which copies one at each refresh the source changed in, sixty a second
//! of them kept by when they were shown, converted and encoded the fastest
//! way the GPU offers, and written as they come.

use std::{
    fs::{File, OpenOptions},
    io::{self, BufWriter, Read},
    os::unix::fs::OpenOptionsExt,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

use ash::vk;
use wayland_client::protocol::{wl_buffer::WlBuffer, wl_output::Transform, wl_shm};

use meridian_media::{
    Encoded, Quality,
    convert::Converter,
    cpu::{self, CpuError, Openh264},
    gpu::{Commands, Gpu, GpuError, Imported, Planes, Readable, Timeline},
    nal::Codec,
    place::{self, Area, Depth, Matrix, Place, Range},
    video::{self, VideoEncoder},
};

use crate::{
    capture::{Capture, CaptureError, CaptureEvent, Constraints, Source, shared_buffer_layout},
    mp4::{Audio, Mp4, Video},
    sound::{self, Sound, SoundError},
};

/// A picture decoded on its own comes at least this often, to seek to.
const KEY_INTERVAL: Duration = Duration::from_secs(2);
/// After a frame the compositor could not copy, it is asked again after
/// this long.
const RETRY: Duration = Duration::from_millis(10);
/// How much of a frame's interval a frame may come early by and be kept,
/// so that shown a little before its time, it is not left for the next.
const EARLY: u32 = 8;
/// How long sound waits to be written while the screen stays still.
const SOUND_WAIT: Duration = Duration::from_millis(250);
const XRGB8888: u32 = u32::from_le_bytes(*b"XR24");
const ARGB8888: u32 = u32::from_le_bytes(*b"AR24");

#[derive(Debug, thiserror::Error)]
pub enum RecordError {
    #[error(transparent)]
    Capture(#[from] CaptureError),
    #[error(transparent)]
    Gpu(#[from] GpuError),
    #[error(transparent)]
    Cpu(#[from] CpuError),
    #[error(transparent)]
    Sound(#[from] SoundError),
    #[error("cannot write {path}: {error}")]
    Write { path: PathBuf, error: io::Error },
    #[error("the GPU buffers cannot be read on the CPU")]
    Unreadable,
}

pub struct Options {
    pub source: Source,
    pub area: Option<Area>,
    pub quality: Quality,
    /// Most frames a second kept.
    pub rate: u32,
    /// Encode on the CPU even where the GPU could.
    pub cpu: bool,
    /// Take in what the default output plays.
    pub system_sound: bool,
    /// Take in what the default input hears.
    pub microphone: bool,
    pub path: PathBuf,
}

struct Buffer {
    proxy: WlBuffer,
    size: (u32, u32),
    memory: Memory,
}

enum Memory {
    Gpu(Imported),
    Shared(File),
}

impl Drop for Buffer {
    fn drop(&mut self) {
        self.proxy.destroy();
    }
}

#[expect(
    clippy::large_enum_variant,
    reason = "one is made per recording, and moves no further"
)]
enum Encoding {
    Gpu {
        gpu: Rc<Gpu>,
        converter: Converter,
        commands: Commands,
        converted: Timeline,
        frames: u64,
        encoder: VideoEncoder,
    },
    ReadBack {
        gpu: Rc<Gpu>,
        converter: Converter,
        commands: Commands,
        readable: Readable,
        encoder: Openh264,
    },
    Cpu {
        encoder: Openh264,
        nv12: Vec<u8>,
    },
}

impl Encoding {
    fn requires_gpu(&self) -> bool {
        matches!(self, Self::Gpu { .. } | Self::ReadBack { .. })
    }
}

struct LazyFile {
    path: PathBuf,
    writer: Option<BufWriter<File>>,
    flushed_media: bool,
}

impl LazyFile {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            writer: None,
            flushed_media: false,
        }
    }

    fn open(&mut self) -> io::Result<&mut BufWriter<File>> {
        if self.writer.is_none() {
            // What is on the screen is the user's alone.
            let file = OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&self.path)?;
            self.writer = Some(BufWriter::new(file));
        }
        Ok(self.writer.as_mut().expect("writer initialized above"))
    }
}

impl io::Write for LazyFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        self.open()?.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        let Some(writer) = &mut self.writer else {
            return Ok(());
        };
        writer.flush()?;
        self.flushed_media = true;
        Ok(())
    }
}

impl Drop for LazyFile {
    fn drop(&mut self) {
        if let Some(writer) = self.writer.take() {
            drop(writer);
            if !self.flushed_media
                && let Err(error) = std::fs::remove_file(&self.path)
                && error.kind() != io::ErrorKind::NotFound
            {
                tracing::warn!("cannot remove empty {}: {error}", self.path.display());
            }
        }
    }
}

fn buffers_use_gpu(buffers: &[Buffer]) -> bool {
    !buffers.is_empty()
        && buffers
            .iter()
            .all(|buffer| matches!(buffer.memory, Memory::Gpu(_)))
}

fn take_incompatible_state<T>(
    encoding: &mut Option<T>,
    last_key: &mut Option<Duration>,
    requires_gpu: impl FnOnce(&T) -> bool,
    buffers_are_gpu: bool,
) -> Option<T> {
    let current = encoding.as_ref()?;
    if requires_gpu(current) == buffers_are_gpu {
        return None;
    }
    *last_key = None;
    encoding.take()
}

fn take_incompatible_encoding(
    encoding: &mut Option<Encoding>,
    last_key: &mut Option<Duration>,
    buffers_are_gpu: bool,
) -> Option<Encoding> {
    take_incompatible_state(encoding, last_key, Encoding::requires_gpu, buffers_are_gpu)
}

fn rgba_byte_len(width: u32, height: u32) -> Option<usize> {
    if width == 0 || height == 0 {
        return None;
    }
    usize::try_from(width)
        .ok()?
        .checked_mul(usize::try_from(height).ok()?)?
        .checked_mul(4)
}

fn nv12_coded_layout(picture: (u32, u32)) -> Option<((u32, u32), usize)> {
    if picture.0 == 0 || picture.1 == 0 {
        return None;
    }
    let width = picture.0.checked_next_multiple_of(16)?;
    let height = picture.1.checked_next_multiple_of(16)?;
    let pixels = usize::try_from(width)
        .ok()?
        .checked_mul(usize::try_from(height).ok()?)?;
    let bytes = (pixels / 2).checked_mul(3)?;
    Some(((width, height), bytes))
}

struct Recording {
    options: Options,
    capture: Capture,
    gpu: Option<Rc<Gpu>>,
    buffers: Vec<Buffer>,
    picture: Option<(u32, u32)>,
    encoding: Option<Encoding>,
    mp4: Mp4<LazyFile>,
    sound: Option<Sound>,
    started: Instant,
    started_at: Duration,
    last_key: Option<Duration>,
}

/// Records until standard input closes or a line comes on it, or the
/// source goes away.
///
/// # Errors
/// When the compositor cannot be recorded, or the file written.
pub fn record(options: Options) -> Result<(), RecordError> {
    let started = Instant::now();
    let started_at = monotonic();
    let Some((capture, constraints)) = Capture::open(&options.source)? else {
        return Ok(());
    };
    let gpu = constraints.device.and_then(|device| {
        Gpu::open(device)
            .inspect_err(|error| tracing::warn!("converting on the CPU: {error}"))
            .ok()
    });
    let sound = (options.system_sound || options.microphone)
        .then(|| Sound::start(options.system_sound, options.microphone))
        .transpose()?;
    let audio = sound.as_ref().map(|sound| Audio {
        channels: 2,
        pre_skip: sound.pre_skip,
    });
    let mut recording = Recording {
        mp4: Mp4::new(LazyFile::new(options.path.clone()), audio),
        sound,
        options,
        capture,
        gpu,
        buffers: Vec::new(),
        picture: None,
        encoding: None,
        started,
        started_at,
        last_key: None,
    };
    recording.buffers = recording.buffers_for(&constraints)?;
    recording.run()
}

pub fn monotonic() -> Duration {
    let now = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    Duration::new(
        u64::try_from(now.tv_sec).unwrap_or(0),
        u32::try_from(now.tv_nsec).unwrap_or(0),
    )
}

pub(crate) fn told_to_stop() -> bool {
    let mut byte = [0; 64];
    !matches!(io::stdin().read(&mut byte), Err(error) if error.kind() == io::ErrorKind::Interrupted)
}

impl Recording {
    fn run(mut self) -> Result<(), RecordError> {
        let interval = Duration::from_secs(1) / self.options.rate;
        let mut next = 0;
        let mut copying = None;
        let mut not_before = Instant::now();
        // When the next frame kept is due, by when frames were shown.
        let mut due: Option<Duration> = None;
        loop {
            if copying.is_none() && not_before <= Instant::now() {
                copying = self.ask(&mut next);
            }
            let timeout = copying
                .is_none()
                .then(|| not_before.saturating_duration_since(Instant::now()));
            let timeout = match (timeout, &self.sound) {
                (Some(timeout), Some(_)) => Some(timeout.min(SOUND_WAIT)),
                (None, Some(_)) => Some(SOUND_WAIT),
                (timeout, None) => timeout,
            };
            let heard = self.capture.wait(timeout)?;
            self.write_sound(None)?;
            match heard {
                CaptureEvent::Ready(transform, shown) => {
                    let at = shown.map_or_else(
                        || self.started.elapsed(),
                        |shown| shown.saturating_sub(self.started_at),
                    );
                    let Some(index) = copying.take() else {
                        continue;
                    };
                    // The compositor copies the next frame at its next
                    // refresh while this one is encoded.
                    copying = self.ask(&mut next);
                    if due.is_some_and(|due| at + interval / EARLY < due) {
                        continue;
                    }
                    // Kept on the beat, unless the source was still for a
                    // beat or more.
                    due = Some(match due {
                        Some(due) if at < due + interval => due + interval,
                        _ => at + interval,
                    });
                    self.frame(index, transform, at)?;
                }
                CaptureEvent::Failed => {
                    copying = None;
                    not_before = Instant::now() + RETRY;
                }
                CaptureEvent::Constraints(constraints) => {
                    copying = None;
                    self.buffers.clear();
                    self.buffers = self.buffers_for(&constraints)?;
                    self.reset_encoding_if_incompatible()?;
                    next = 0;
                }
                CaptureEvent::Stopped => break,
                CaptureEvent::Input => {
                    if told_to_stop() {
                        break;
                    }
                }
                CaptureEvent::Nothing => {}
            }
        }
        if let Some(Encoding::Gpu { encoder, .. }) = &mut self.encoding {
            let left = encoder.finish()?;
            self.write_video(left)?;
        }
        if let Some(sound) = self.sound.take() {
            let left = sound.stop();
            self.write_sound(Some(left))?;
        }
        let path = self.options.path.clone();
        self.mp4
            .finish(self.started.elapsed())
            .map(drop)
            .map_err(|error| RecordError::Write { path, error })
    }

    fn encode(
        &mut self,
        index: usize,
        place: &Place,
        picture: (u32, u32),
        at: Duration,
        key: bool,
    ) -> Result<Vec<(Duration, Encoded)>, RecordError> {
        let buffer = &self.buffers[index];
        let buffer_size = buffer.size;
        Ok(match (&mut self.encoding, &buffer.memory) {
            (
                Some(Encoding::Gpu {
                    gpu,
                    converter,
                    commands,
                    converted,
                    frames,
                    encoder,
                }),
                Memory::Gpu(imported),
            ) => {
                let encoded = encoder.make_room()?;
                #[expect(unsafe_code, reason = "records Vulkan conversion and encode commands")]
                // SAFETY: `commands` was awaited on the previous frame, `imported`,
                // `converter`, `converted`, and `encoder` belong to `gpu`, and
                // `commands.wait()` completes before returning.
                unsafe {
                    let recording = commands.begin()?;
                    converter.record(recording, (imported.image(), imported.view()), place)?;
                    converter.copy_to_image(
                        recording,
                        encoder.source(),
                        vk::ImageLayout::VIDEO_ENCODE_SRC_KHR,
                        vk::PipelineStageFlags2::NONE,
                        vk::AccessFlags2::NONE,
                    );
                    *frames += 1;
                    commands.run(
                        gpu.queue,
                        &[],
                        &[converted.at(*frames, vk::PipelineStageFlags2::ALL_COMMANDS)],
                    )?;
                    encoder.encode(
                        converted.at(*frames, vk::PipelineStageFlags2::VIDEO_ENCODE_KHR),
                        key,
                        at,
                    )?;
                }
                // Copied out of the buffer, which the compositor may then
                // copy the frame after into.
                commands.wait()?;
                encoded.into_iter().collect()
            }
            (
                Some(Encoding::ReadBack {
                    gpu,
                    converter,
                    commands,
                    readable,
                    encoder,
                }),
                Memory::Gpu(imported),
            ) => {
                #[expect(
                    unsafe_code,
                    reason = "records Vulkan conversion and reads mapped output"
                )]
                // SAFETY: `commands` is idle, all handles belong to `gpu`, and
                // `readable.bytes()` is read only after `commands.wait()` completes.
                let encoded = unsafe {
                    let recording = commands.begin()?;
                    converter.record(recording, (imported.image(), imported.view()), place)?;
                    converter.copy_to_buffer(recording, readable.buffer);
                    commands.run(gpu.queue, &[], &[])?;
                    commands.wait()?;
                    let coded = converter.coded;
                    encoder.encode(
                        readable.bytes(),
                        coded.0 as usize,
                        coded.1 as usize,
                        at,
                        key,
                    )?
                };
                vec![(at, encoded)]
            }
            (Some(Encoding::Cpu { encoder, nv12 }), Memory::Shared(file)) => {
                let (coded, _) = nv12_coded_layout(picture).ok_or(RecordError::Unreadable)?;
                let byte_len =
                    rgba_byte_len(buffer_size.0, buffer_size.1).ok_or(RecordError::Unreadable)?;
                let mut pixels = vec![0; byte_len];
                std::os::unix::fs::FileExt::read_exact_at(file, &mut pixels, 0)
                    .map_err(|_| RecordError::Unreadable)?;
                cpu::convert(&pixels, buffer_size, place, coded, nv12);
                vec![(
                    at,
                    encoder.encode(nv12, coded.0 as usize, coded.1 as usize, at, key)?,
                )]
            }
            _ => return Err(RecordError::Unreadable),
        })
    }

    /// Writes the sound encoded since the last time, or `left` once it
    /// has stopped.
    fn write_sound(&mut self, left: Option<Vec<sound::Packet>>) -> Result<(), RecordError> {
        let packets: Vec<sound::Packet> = match (left, &self.sound) {
            (Some(left), _) => left,
            (None, Some(sound)) => sound.take().collect(),
            (None, None) => return Ok(()),
        };
        for packet in packets {
            let at = packet.at.saturating_sub(self.started_at);
            self.mp4
                .add_audio(at, packet.data, sound::PACKET_SAMPLES as u32)
                .map_err(|error| RecordError::Write {
                    path: self.options.path.clone(),
                    error,
                })?;
        }
        Ok(())
    }

    fn ask(&mut self, next: &mut usize) -> Option<usize> {
        let index = *next;
        let buffer = self.buffers.get(index)?;
        self.capture.capture(&buffer.proxy);
        *next = (index + 1) % self.buffers.len();
        Some(index)
    }

    fn buffers_for(&self, constraints: &Constraints) -> Result<Vec<Buffer>, RecordError> {
        if let Some(gpu) = &self.gpu
            && let Some(buffers) = self.gpu_buffers(gpu, constraints)
        {
            return Ok(buffers);
        }
        let format = [wl_shm::Format::Xrgb8888, wl_shm::Format::Argb8888]
            .into_iter()
            .find(|format| constraints.shm.contains(format))
            .ok_or(CaptureError::NoBuffer)?;
        let (width, height) = (constraints.width, constraints.height);
        let (_, _, _, byte_len) =
            shared_buffer_layout(width, height).ok_or(CaptureError::NoBuffer)?;
        let byte_len = u64::try_from(byte_len).map_err(|_| CaptureError::NoBuffer)?;
        (0..2)
            .map(|_| {
                let fd =
                    rustix::fs::memfd_create("meridian-recorder", rustix::fs::MemfdFlags::CLOEXEC)
                        .map_err(|_| CaptureError::NoBuffer)?;
                let file = File::from(fd);
                file.set_len(byte_len).map_err(|_| CaptureError::NoBuffer)?;
                let proxy = self
                    .capture
                    .shared_buffer(&file, width, height, format)
                    .ok_or(CaptureError::NoBuffer)?;
                Ok(Buffer {
                    proxy,
                    size: (width, height),
                    memory: Memory::Shared(file),
                })
            })
            .collect()
    }

    fn gpu_buffers(&self, gpu: &Rc<Gpu>, constraints: &Constraints) -> Option<Vec<Buffer>> {
        let device = constraints.device?;
        let (fourcc, modifiers) = [XRGB8888, ARGB8888].into_iter().find_map(|fourcc| {
            let sampled = gpu.sampled_modifiers(fourcc);
            let modifiers: Vec<u64> = constraints
                .dmabuf
                .iter()
                .filter(|(offered, _)| *offered == fourcc)
                .flat_map(|(_, modifiers)| modifiers.iter().copied())
                .filter(|modifier| sampled.contains(modifier))
                .collect();
            (!modifiers.is_empty()).then_some((fourcc, modifiers))
        })?;
        let path = drm::node::dev_path(device, drm::node::NodeType::Render).ok()?;
        let card = File::options().read(true).write(true).open(path).ok()?;
        let allocator = gbm::Device::new(card).ok()?;
        (0..2)
            .map(|_| {
                let object = allocator
                    .create_buffer_object_with_modifiers2::<()>(
                        constraints.width,
                        constraints.height,
                        gbm::Format::try_from(fourcc).ok()?,
                        modifiers.iter().copied().map(gbm::Modifier::from),
                        gbm::BufferObjectFlags::RENDERING,
                    )
                    .inspect_err(|error| tracing::warn!("cannot allocate a frame buffer: {error}"))
                    .ok()?;
                let planes = (0..i32::try_from(object.plane_count()).ok()?)
                    .map(|plane| {
                        Some((
                            object.fd_for_plane(plane).ok()?,
                            object.offset(plane),
                            object.stride_for_plane(plane),
                        ))
                    })
                    .collect::<Option<Vec<_>>>()?;
                let planes = Planes {
                    fourcc,
                    modifier: u64::from(object.modifier()),
                    width: constraints.width,
                    height: constraints.height,
                    planes,
                };
                let imported = Imported::new(gpu, &planes)
                    .inspect_err(|error| tracing::warn!("{error}"))
                    .ok()?;
                let proxy = self.capture.gpu_buffer(&planes)?;
                Some(Buffer {
                    proxy,
                    size: (constraints.width, constraints.height),
                    memory: Memory::Gpu(imported),
                })
            })
            .collect()
    }

    fn picture_for(
        &self,
        transform: Transform,
        buffer: (u32, u32),
        largest: (u32, u32),
    ) -> (u32, u32) {
        let (width, height) = self.options.area.map_or_else(
            || place::upright_size(transform, buffer),
            |area| (area.width.round() as u32, area.height.round() as u32),
        );
        let (largest_width, largest_height) = if width >= height {
            largest
        } else {
            (largest.1, largest.0)
        };
        let scale = (f64::from(largest_width) / f64::from(width))
            .min(f64::from(largest_height) / f64::from(height))
            .min(1.0);
        let even = |length: u32| ((f64::from(length) * scale) as u32 / 2 * 2).max(2);
        (even(width), even(height))
    }

    fn reset_encoding_if_incompatible(&mut self) -> Result<(), RecordError> {
        let Some(taken) = take_incompatible_encoding(
            &mut self.encoding,
            &mut self.last_key,
            buffers_use_gpu(&self.buffers),
        ) else {
            return Ok(());
        };
        if let Encoding::Gpu { mut encoder, .. } = taken {
            if !self.mp4.has_video()
                && let Some(picture) = self.picture
                && let Some(config) = encoder.config()
            {
                self.mp4.describe_video(Video {
                    codec: encoder.codec,
                    width: picture.0,
                    height: picture.1,
                    config,
                });
            }
            let left = encoder.finish()?;
            self.write_video(left)?;
        }
        if !self.mp4.has_video() {
            self.picture = None;
        }
        Ok(())
    }

    fn encoding_for(
        &self,
        transform: Transform,
        buffer: (u32, u32),
        existing_picture: Option<(u32, u32)>,
    ) -> Result<(Encoding, (u32, u32)), RecordError> {
        let gpu = self.gpu.as_ref().filter(|_| buffers_use_gpu(&self.buffers));
        if let Some(gpu) = gpu.filter(|_| !self.options.cpu)
            && let Some(largest) = video::largest(gpu)
        {
            let picture =
                existing_picture.unwrap_or_else(|| self.picture_for(transform, buffer, largest));
            let settings = video::Settings {
                quality: self.options.quality,
                pictures: self.options.rate,
                matrix: Matrix::default(),
                range: Range::Limited,
                depth: Depth::Eight,
                rate: video::Rate::Constant,
                kept: 1,
                quality_level: 0,
            };
            match VideoEncoder::new(gpu, picture, settings) {
                Ok(encoder) => {
                    tracing::info!("encoding {:?} on the GPU", encoder.codec);
                    return Ok((
                        Encoding::Gpu {
                            gpu: Rc::clone(gpu),
                            converter: Converter::new(gpu, encoder.coded, encoder.depth)?,
                            commands: Commands::new(gpu, gpu.family)?,
                            converted: Timeline::new(gpu)?,
                            frames: 0,
                            encoder,
                        },
                        picture,
                    ));
                }
                Err(error) => tracing::warn!("encoding on the CPU: {error}"),
            }
        }
        let picture =
            existing_picture.unwrap_or_else(|| self.picture_for(transform, buffer, cpu::LARGEST));
        let encoder = Openh264::new(picture, self.options.quality, self.options.rate)?;
        let (coded, nv12_len) = nv12_coded_layout(picture).ok_or(RecordError::Unreadable)?;
        if let Some(gpu) = gpu {
            let converter = Converter::new(gpu, coded, Depth::Eight)?;
            let commands = Commands::new(gpu, gpu.family)?;
            let readable = Readable::new(gpu, nv12_len, vk::BufferUsageFlags::TRANSFER_DST)?;
            return Ok((
                Encoding::ReadBack {
                    gpu: Rc::clone(gpu),
                    converter,
                    commands,
                    readable,
                    encoder,
                },
                picture,
            ));
        }
        Ok((
            Encoding::Cpu {
                encoder,
                nv12: vec![0; nv12_len],
            },
            picture,
        ))
    }

    fn frame(
        &mut self,
        index: usize,
        transform: Transform,
        at: Duration,
    ) -> Result<(), RecordError> {
        let Some(buffer) = self.buffers.get(index) else {
            return Ok(());
        };
        let buffer_size = buffer.size;
        let picture = match (self.picture, self.encoding.is_some()) {
            (Some(picture), true) => picture,
            (existing, _) => {
                let (encoding, picture) = self.encoding_for(transform, buffer_size, existing)?;
                self.encoding = Some(encoding);
                self.picture = Some(picture);
                picture
            }
        };
        let place = place::place(transform, buffer_size, self.options.area, picture);
        let key = self
            .last_key
            .is_none_or(|last| at.saturating_sub(last) >= KEY_INTERVAL);
        if key {
            self.last_key = Some(at);
        }
        let encoded = self.encode(index, &place, picture, at, key)?;
        if !self.mp4.has_video()
            && let Some((codec, config)) = match &self.encoding {
                Some(Encoding::Gpu { encoder, .. }) => {
                    encoder.config().map(|config| (encoder.codec, config))
                }
                Some(Encoding::ReadBack { encoder, .. } | Encoding::Cpu { encoder, .. }) => {
                    encoder.config().map(|config| (Codec::H264, config))
                }
                None => None,
            }
        {
            self.mp4.describe_video(Video {
                codec,
                width: picture.0,
                height: picture.1,
                config,
            });
        }
        self.write_video(encoded)
    }

    fn write_video(&mut self, encoded: Vec<(Duration, Encoded)>) -> Result<(), RecordError> {
        for (at, encoded) in encoded {
            self.mp4
                .add_video(at, encoded.sample, encoded.key)
                .map_err(|error| RecordError::Write {
                    path: self.options.path.clone(),
                    error,
                })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::{io::Write, os::unix::fs::MetadataExt};

    use super::*;

    fn temp_mp4_path(label: &str) -> PathBuf {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system time")
            .as_nanos();
        std::env::temp_dir().join(format!(
            "meridian-recorder-{label}-{}-{unique}.mp4",
            std::process::id()
        ))
    }

    #[test]
    fn take_incompatible_encoding_resets_on_memory_transition() {
        let mut gpu_slot = Some(true);
        let mut last_key = Some(Duration::from_secs(1));
        assert!(take_incompatible_state(&mut gpu_slot, &mut last_key, |&gpu| gpu, true).is_none());
        assert_eq!(gpu_slot, Some(true));
        assert_eq!(last_key, Some(Duration::from_secs(1)));

        assert_eq!(
            take_incompatible_state(&mut gpu_slot, &mut last_key, |&gpu| gpu, false),
            Some(true)
        );
        assert_eq!(gpu_slot, None);
        assert_eq!(last_key, None);

        if !meridian_media::cpu::available() {
            return;
        }
        let encoder = Openh264::new((64, 64), Quality::Standard, 30).expect("openh264 encoder");
        let (_, nv12_len) = nv12_coded_layout((64, 64)).expect("valid 64x64 layout");
        let mut encoding = Some(Encoding::Cpu {
            encoder,
            nv12: vec![0; nv12_len],
        });
        let mut last_key = Some(Duration::from_secs(1));

        assert!(take_incompatible_encoding(&mut encoding, &mut last_key, false).is_none());
        assert!(encoding.is_some());
        assert_eq!(last_key, Some(Duration::from_secs(1)));

        let taken = take_incompatible_encoding(&mut encoding, &mut last_key, true);
        assert!(taken.is_some());
        assert!(encoding.is_none());
        assert_eq!(last_key, None);
    }

    #[test]
    fn checked_frame_sizing_rejects_zero_and_overflow() {
        assert_eq!(rgba_byte_len(0, 1080), None);
        assert_eq!(rgba_byte_len(1920, 0), None);
        assert_eq!(rgba_byte_len(u32::MAX, u32::MAX), None);
        assert_eq!(rgba_byte_len(1920, 1080), Some(8_294_400));

        assert_eq!(nv12_coded_layout((0, 1080)), None);
        assert_eq!(nv12_coded_layout((1920, 0)), None);
        assert_eq!(nv12_coded_layout((u32::MAX, 16)), None);
        assert_eq!(nv12_coded_layout((16, u32::MAX)), None);
        assert_eq!(
            nv12_coded_layout((1920, 1080)),
            Some(((1920, 1088), 3_133_440))
        );
        assert_eq!(
            nv12_coded_layout((65_536, 65_536)),
            Some(((65_536, 65_536), 6_442_450_944))
        );
    }

    #[test]
    fn lazy_mp4_leaves_no_file_when_stopped_without_video() {
        let path = temp_mp4_path("empty-stop");
        let mut mp4 = Mp4::new(
            LazyFile::new(path.clone()),
            Some(Audio {
                channels: 2,
                pre_skip: 312,
            }),
        );
        mp4.add_audio(Duration::from_millis(20), vec![1, 2, 3], 960)
            .expect("audio queued");
        mp4.finish(Duration::from_secs(1))
            .expect("finish empty mp4");
        assert!(
            !path.exists(),
            "stopping before any video frame must not leave a 0-byte MP4"
        );
    }

    #[test]
    fn lazy_mp4_writes_private_file_once_video_is_ready() {
        let path = temp_mp4_path("with-video");
        let mut mp4 = Mp4::new(LazyFile::new(path.clone()), None);
        mp4.describe_video(Video {
            codec: Codec::H264,
            width: 64,
            height: 64,
            config: vec![1, 0x42, 0, 0x1e, 0xff, 0xe1, 0, 1, 0x67, 1, 0, 1, 0x68],
        });
        assert!(
            !path.exists(),
            "describing video alone must not create an empty file"
        );
        mp4.add_video(Duration::ZERO, vec![0, 0, 0, 1, 0x65], true)
            .expect("add video");
        mp4.finish(Duration::from_millis(33)).expect("finish mp4");

        let metadata = std::fs::metadata(&path).expect("output mp4 written");
        assert_eq!(metadata.mode() & 0o777, 0o600);
        assert!(metadata.len() > 0);
        std::fs::remove_file(&path).expect("remove temp mp4");
    }

    #[test]
    fn lazy_file_unlinks_unflushed_file_on_drop() {
        let path = temp_mp4_path("unflushed");
        {
            let mut file = LazyFile::new(path.clone());
            file.write_all(b"partial").expect("buffer partial bytes");
            assert!(path.exists());
        }
        assert!(
            !path.exists(),
            "dropping an unflushed LazyFile must remove the partial file"
        );
    }
}
