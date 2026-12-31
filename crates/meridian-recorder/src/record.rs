//! A recording from start to end: a frame always asked of the compositor,
//! which copies one at each refresh the source changed in, sixty a second
//! of them kept by when they were shown, converted and encoded the fastest
//! way the GPU offers, and written as they come.

mod clock;

use std::{
    fs::File,
    io::{self, BufWriter, Read},
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

use ash::vk;
use wayland_client::protocol::{wl_buffer::WlBuffer, wl_output::Transform, wl_shm};

use meridian_media::{
    Encoded, Quality,
    container::VideoCodec,
    convert::Converter,
    cpu::{self, CpuEncoder, CpuError},
    gpu::{ColorEncoding, Commands, Gpu, GpuError, Imported, Planes, Readable, Timeline},
    place::{self, Area, Depth, Matrix, Place, Range},
    video::{self, VideoEncoder},
};

#[cfg(test)]
use self::clock::MAX_PRE_VIDEO_AUDIO_PACKETS;
use self::clock::{FrameClock, PreOriginAudio};
use crate::{
    capture::{Capture, CaptureError, CaptureEvent, Constraints, Source, shared_buffer_layout},
    mp4::{Audio, Mp4, PatchWrite, Video},
    sound::{self, Sound, SoundError},
};

/// A picture decoded on its own comes at least this often, to seek to.
const KEY_INTERVAL: Duration = Duration::from_secs(2);
/// After a frame the compositor could not copy, it is asked again after
/// this long.
const RETRY: Duration = Duration::from_millis(10);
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
        encoder: CpuEncoder,
    },
    Cpu {
        encoder: CpuEncoder,
        nv12: Vec<u8>,
    },
}

impl Encoding {
    fn kind(&self) -> EncodingKind {
        match self {
            Self::Gpu { .. } => EncodingKind::Gpu,
            Self::ReadBack { .. } => EncodingKind::ReadBack,
            Self::Cpu { .. } => EncodingKind::Cpu,
        }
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
            use rustix::fs::{CWD, Mode, OFlags, fchmod, openat};
            // What is on the screen is the user's alone.
            let mode = Mode::from_raw_mode(0o600);
            let fd = openat(
                CWD,
                &self.path,
                OFlags::WRONLY
                    | OFlags::CREATE
                    | OFlags::TRUNC
                    | OFlags::NOFOLLOW
                    | OFlags::NONBLOCK
                    | OFlags::CLOEXEC,
                mode,
            )?;
            let file = File::from(fd);
            if !file.metadata()?.is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "recording output path is not a regular file",
                ));
            }
            fchmod(&file, mode)?;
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

impl PatchWrite for LazyFile {
    fn patch_at(&mut self, offset: u64, bytes: &[u8]) -> io::Result<()> {
        let Some(writer) = &mut self.writer else {
            return Ok(());
        };
        io::Write::flush(writer)?;
        std::os::unix::fs::FileExt::write_all_at(writer.get_ref(), bytes, offset)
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

fn try_modifiers<T>(
    mut remaining: Vec<u64>,
    mut try_allocate: impl FnMut(&[u64]) -> Result<T, Option<u64>>,
) -> Option<T> {
    while !remaining.is_empty() {
        match try_allocate(&remaining) {
            Ok(value) => return Some(value),
            Err(Some(rejected_modifier)) => {
                let before = remaining.len();
                remaining.retain(|&modifier| modifier != rejected_modifier);
                if remaining.len() == before {
                    return None;
                }
            }
            Err(None) => return None,
        }
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EncodingKind {
    Gpu,
    ReadBack,
    Cpu,
}

impl EncodingKind {
    const fn requires_gpu(self) -> bool {
        matches!(self, Self::Gpu | Self::ReadBack)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConstraintsAction {
    Keep,
    Reset,
    SwitchReadBackToCpu,
    Finalize,
}

fn plan_constraints_action(
    current: Option<EncodingKind>,
    buffers_are_gpu: bool,
    mp4_has_video: bool,
) -> ConstraintsAction {
    let Some(current) = current else {
        return ConstraintsAction::Keep;
    };
    if current.requires_gpu() == buffers_are_gpu {
        return ConstraintsAction::Keep;
    }
    if !mp4_has_video {
        return ConstraintsAction::Reset;
    }
    match current {
        EncodingKind::ReadBack if !buffers_are_gpu => ConstraintsAction::SwitchReadBackToCpu,
        EncodingKind::Gpu | EncodingKind::Cpu | EncodingKind::ReadBack => {
            ConstraintsAction::Finalize
        }
    }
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
    pre_origin_audio: PreOriginAudio,
    clock: FrameClock,
    last_key: Option<Duration>,
}

/// Records until standard input closes or a line comes on it, or the
/// source goes away.
///
/// # Errors
/// When the compositor cannot be recorded, or the file written.
pub fn record(options: Options) -> Result<(), RecordError> {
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
    let clock = FrameClock::new(started_at, options.rate);
    let mut recording = Recording {
        mp4: Mp4::new(LazyFile::new(options.path.clone()), audio),
        sound,
        pre_origin_audio: PreOriginAudio::default(),
        options,
        capture,
        gpu,
        buffers: Vec::new(),
        picture: None,
        encoding: None,
        clock,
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

fn write_video_samples<W: PatchWrite>(
    mp4: &mut Mp4<W>,
    path: &std::path::Path,
    encoded: Vec<(Duration, Encoded)>,
) -> Result<(), RecordError> {
    for (at, encoded) in encoded {
        mp4.add_video(at, encoded.sample, encoded.key)
            .map_err(|error| RecordError::Write {
                path: path.to_owned(),
                error,
            })?;
    }
    Ok(())
}

fn write_sound_packets<W: PatchWrite>(
    mp4: &mut Mp4<W>,
    path: &std::path::Path,
    clock: &FrameClock,
    pre_origin_audio: &mut PreOriginAudio,
    packets: Vec<sound::Packet>,
) -> Result<(), RecordError> {
    if clock.anchored_origin().is_none() {
        for packet in packets {
            pre_origin_audio.push(packet);
        }
        return Ok(());
    }
    for (at, data) in pre_origin_audio.drain_aligned(clock) {
        mp4.add_audio(at, data, sound::PACKET_SAMPLES as u32)
            .map_err(|error| RecordError::Write {
                path: path.to_owned(),
                error,
            })?;
    }
    for packet in packets {
        if let Some(at) = clock.align_sound(packet.at) {
            mp4.add_audio(at, packet.data, sound::PACKET_SAMPLES as u32)
                .map_err(|error| RecordError::Write {
                    path: path.to_owned(),
                    error,
                })?;
        }
    }
    Ok(())
}

fn finalize_recording<W: PatchWrite>(
    loop_result: Result<(), RecordError>,
    finish_encoder: impl FnOnce(&mut Mp4<W>) -> Result<(), RecordError>,
    stop_sound: impl FnOnce(&mut Mp4<W>) -> Result<(), RecordError>,
    mut mp4: Mp4<W>,
    elapsed: Duration,
    path: PathBuf,
) -> Result<W, RecordError> {
    let mut final_err = None;
    if let Err(error) = finish_encoder(&mut mp4) {
        final_err.get_or_insert(error);
    }
    if let Err(error) = stop_sound(&mut mp4) {
        final_err.get_or_insert(error);
    }
    let finished = if loop_result.is_ok() || mp4.has_video() {
        match mp4
            .finish(elapsed)
            .map_err(|error| RecordError::Write { path, error })
        {
            Ok(out) => Some(out),
            Err(error) => {
                final_err.get_or_insert(error);
                None
            }
        }
    } else {
        None
    };
    loop_result?;
    if let Some(error) = final_err {
        return Err(error);
    }
    Ok(finished.expect("mp4 finishes whenever loop_result is Ok"))
}

impl Recording {
    fn run_loop(&mut self) -> Result<(), RecordError> {
        let mut next = 0;
        let mut copying = None;
        let mut not_before = Instant::now();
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
                    let Some(index) = copying.take() else {
                        continue;
                    };
                    // The compositor copies the next frame at its next
                    // refresh while this one is encoded.
                    copying = self.ask(&mut next);
                    let Some(at) = self.clock.accept(shown, monotonic()) else {
                        continue;
                    };
                    self.frame(index, transform, at)?;
                    self.flush_pre_origin_audio()?;
                }
                CaptureEvent::Failed => {
                    copying = None;
                    not_before = Instant::now() + RETRY;
                }
                CaptureEvent::Constraints(constraints) => {
                    copying = None;
                    self.buffers.clear();
                    self.buffers = self.buffers_for(&constraints)?;
                    if self.reset_encoding_if_incompatible()? {
                        break;
                    }
                    next = 0;
                }
                CaptureEvent::Stopped | CaptureEvent::Signal => break,
                CaptureEvent::Input => {
                    if told_to_stop() {
                        break;
                    }
                }
                CaptureEvent::Nothing => {}
            }
        }
        Ok(())
    }

    fn run(mut self) -> Result<(), RecordError> {
        let loop_result = self.run_loop();
        let path = self.options.path.clone();
        let elapsed = self.clock.finish_at(monotonic());
        let clock = self.clock;
        let mut pre_origin_audio = self.pre_origin_audio;
        let mut encoding = self.encoding.take();
        let sound = self.sound.take();
        let encoder_path = path.clone();
        let sound_path = path.clone();
        finalize_recording(
            loop_result,
            move |mp4| {
                if let Some(Encoding::Gpu { encoder, .. }) = &mut encoding {
                    let left = encoder.finish()?;
                    write_video_samples(mp4, &encoder_path, left)?;
                }
                Ok(())
            },
            move |mp4| {
                if let Some(sound) = sound {
                    let left = sound.stop();
                    write_sound_packets(mp4, &sound_path, &clock, &mut pre_origin_audio, left)?;
                }
                Ok(())
            },
            self.mp4,
            elapsed,
            path,
        )
        .map(drop)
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
        write_sound_packets(
            &mut self.mp4,
            &self.options.path,
            &self.clock,
            &mut self.pre_origin_audio,
            packets,
        )
    }

    fn flush_pre_origin_audio(&mut self) -> Result<(), RecordError> {
        for (at, data) in self.pre_origin_audio.drain_aligned(&self.clock) {
            self.mp4
                .add_audio(at, data, sound::PACKET_SAMPLES as u32)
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
        let format = gbm::Format::try_from(fourcc).ok()?;
        try_modifiers(modifiers, |remaining| {
            self.allocate_gpu_buffer_pair(gpu, &allocator, constraints, (fourcc, format), remaining)
        })
    }

    fn allocate_gpu_buffer_pair(
        &self,
        gpu: &Rc<Gpu>,
        allocator: &gbm::Device<File>,
        constraints: &Constraints,
        (fourcc, format): (u32, gbm::Format),
        modifiers: &[u64],
    ) -> Result<Vec<Buffer>, Option<u64>> {
        let mut buffers = Vec::with_capacity(2);
        for _ in 0..2 {
            let object = allocator
                .create_buffer_object_with_modifiers2::<()>(
                    constraints.width,
                    constraints.height,
                    format,
                    modifiers.iter().copied().map(gbm::Modifier::from),
                    gbm::BufferObjectFlags::RENDERING,
                )
                .inspect_err(|error| tracing::warn!("cannot allocate a frame buffer: {error}"))
                .map_err(|_| None)?;
            let chosen = u64::from(object.modifier());
            let plane_count = i32::try_from(object.plane_count()).map_err(|_| Some(chosen))?;
            let planes = (0..plane_count)
                .map(|plane| {
                    Some((
                        object.fd_for_plane(plane).ok()?,
                        object.offset(plane),
                        object.stride_for_plane(plane),
                    ))
                })
                .collect::<Option<Vec<_>>>()
                .ok_or(Some(chosen))?;
            let planes = Planes {
                fourcc,
                modifier: chosen,
                width: constraints.width,
                height: constraints.height,
                planes,
                encoding: ColorEncoding::default(),
            };
            let imported = Imported::new(gpu, &planes)
                .inspect_err(|error| tracing::warn!("{error}"))
                .map_err(|_| Some(chosen))?;
            let proxy = self.capture.gpu_buffer(&planes).ok_or(None)?;
            buffers.push(Buffer {
                proxy,
                size: (constraints.width, constraints.height),
                memory: Memory::Gpu(imported),
            });
        }
        Ok(buffers)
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

    fn reset_encoding_if_incompatible(&mut self) -> Result<bool, RecordError> {
        let action = plan_constraints_action(
            self.encoding.as_ref().map(Encoding::kind),
            buffers_use_gpu(&self.buffers),
            self.mp4.has_video(),
        );
        match action {
            ConstraintsAction::Keep => Ok(false),
            ConstraintsAction::SwitchReadBackToCpu => {
                let Some(Encoding::ReadBack { encoder, .. }) = self.encoding.take() else {
                    return Ok(true);
                };
                let Some(picture) = self.picture else {
                    return Ok(true);
                };
                let Some((_, nv12_len)) = nv12_coded_layout(picture) else {
                    return Ok(true);
                };
                self.encoding = Some(Encoding::Cpu {
                    encoder,
                    nv12: vec![0; nv12_len],
                });
                Ok(false)
            }
            ConstraintsAction::Reset => {
                self.last_key = None;
                self.flush_taken_gpu_encoding()?;
                if !self.mp4.has_video() {
                    self.picture = None;
                }
                Ok(false)
            }
            ConstraintsAction::Finalize => {
                tracing::warn!(
                    "constraints changed buffer memory kind with an incompatible codec track open; finalizing recording"
                );
                self.last_key = None;
                self.flush_taken_gpu_encoding()?;
                Ok(true)
            }
        }
    }

    fn flush_taken_gpu_encoding(&mut self) -> Result<(), RecordError> {
        let Some(Encoding::Gpu { mut encoder, .. }) = self.encoding.take() else {
            return Ok(());
        };
        if !self.mp4.has_video()
            && let Some(picture) = self.picture
            && let Some(config) = encoder.config()
        {
            self.mp4.describe_video(Video {
                codec: VideoCodec::from(encoder.codec),
                width: picture.0,
                height: picture.1,
                config,
            });
        }
        let left = encoder.finish()?;
        self.write_video(left)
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
        let encoder = CpuEncoder::new(picture, self.options.quality, self.options.rate)?;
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
                Some(Encoding::Gpu { encoder, .. }) => encoder
                    .config()
                    .map(|config| (VideoCodec::from(encoder.codec), config)),
                Some(Encoding::ReadBack { encoder, .. } | Encoding::Cpu { encoder, .. }) => {
                    encoder.config().map(|config| (encoder.codec(), config))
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
        write_video_samples(&mut self.mp4, &self.options.path, encoded)
    }
}

#[cfg(test)]
mod tests;
