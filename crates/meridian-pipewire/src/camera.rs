//! PipeWire camera video capture stream supporting DMABUF and shared-memory
//! frames from either `org.freedesktop.portal.Camera` (`OpenPipeWireRemote` fd)
//! or a direct PipeWire connection.

mod pixels;
mod pods;

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    fmt, io,
    os::fd::{BorrowedFd, OwnedFd, RawFd},
    ptr::NonNull,
    rc::Rc,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Instant,
};

#[cfg(test)]
use std::os::fd::AsFd;

use drm_fourcc::DrmFourcc;
use pipewire::{
    context::ContextRc,
    core::{CoreRc, Listener as CoreListener},
    keys,
    main_loop::MainLoopRc,
    properties::properties,
    spa::{
        buffer::DataType,
        param::{
            ParamType,
            video::{VideoFlags, VideoFormat, VideoInfoRaw},
        },
        pod::Pod,
        sys as spa_sys,
        utils::Direction,
    },
    stream::{StreamFlags, StreamListener, StreamRc, StreamState},
    sys as pw_sys,
};

#[cfg(test)]
use pipewire::spa::{
    pod::{PropertyFlags, Value},
    utils::{Fraction, Rectangle},
};

use crate::{PipeWireError, object_of};

#[cfg(test)]
use self::pixels::{copy_from_volatile, pread_plane_bytes};
pub use self::pods::video_enum_format_pod;
use self::{
    pixels::{pack_cpu_planes, read_linear_dmabuf_planes},
    pods::{buffer_params_pod, fixated_dmabuf_format_pod, video_enum_format_dmabuf_pod},
};

const DRM_MOD_LINEAR: u64 = 0;
// DRM framebuffers and planar video formats carry at most 4 planes.
const MAX_VIDEO_PLANES: usize = 4;

/// YUV color matrix negotiated for a camera stream.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum CameraColorMatrix {
    #[default]
    Bt601,
    Bt709,
    Bt2020,
}

impl CameraColorMatrix {
    fn from_spa(matrix: u32) -> Self {
        match matrix {
            spa_sys::SPA_VIDEO_COLOR_MATRIX_BT709 => Self::Bt709,
            spa_sys::SPA_VIDEO_COLOR_MATRIX_BT2020 => Self::Bt2020,
            _ => Self::Bt601,
        }
    }
}

/// Pixel format negotiated for CPU-mapped camera frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CameraPixelFormat {
    Nv12,
    I420,
    Bgra,
    Rgba,
    Bgrx,
    Rgbx,
    Yuy2,
}

impl CameraPixelFormat {
    fn from_spa(fmt: VideoFormat) -> Option<Self> {
        match fmt {
            VideoFormat::NV12 => Some(Self::Nv12),
            VideoFormat::I420 => Some(Self::I420),
            VideoFormat::BGRA => Some(Self::Bgra),
            VideoFormat::RGBA => Some(Self::Rgba),
            VideoFormat::BGRx => Some(Self::Bgrx),
            VideoFormat::RGBx => Some(Self::Rgbx),
            VideoFormat::YUY2 => Some(Self::Yuy2),
            _ => None,
        }
    }

    /// Matching DRM fourcc for DMABUF import.
    #[must_use]
    pub const fn drm_fourcc(self) -> u32 {
        match self {
            Self::Nv12 => DrmFourcc::Nv12 as u32,
            Self::I420 => DrmFourcc::Yuv420 as u32,
            Self::Bgra => DrmFourcc::Argb8888 as u32,
            Self::Rgba => DrmFourcc::Abgr8888 as u32,
            Self::Bgrx => DrmFourcc::Xrgb8888 as u32,
            Self::Rgbx => DrmFourcc::Xbgr8888 as u32,
            Self::Yuy2 => DrmFourcc::Yuyv as u32,
        }
    }

    /// Resolves a [`CameraPixelFormat`] from a DRM fourcc value.
    #[must_use]
    pub const fn from_drm_fourcc(fourcc: u32) -> Option<Self> {
        const NV12: u32 = DrmFourcc::Nv12 as u32;
        const I420: u32 = DrmFourcc::Yuv420 as u32;
        const BGRA: u32 = DrmFourcc::Argb8888 as u32;
        const RGBA: u32 = DrmFourcc::Abgr8888 as u32;
        const BGRX: u32 = DrmFourcc::Xrgb8888 as u32;
        const RGBX: u32 = DrmFourcc::Xbgr8888 as u32;
        const YUY2: u32 = DrmFourcc::Yuyv as u32;
        match fourcc {
            NV12 => Some(Self::Nv12),
            I420 => Some(Self::I420),
            BGRA => Some(Self::Bgra),
            RGBA => Some(Self::Rgba),
            BGRX => Some(Self::Bgrx),
            RGBX => Some(Self::Rgbx),
            YUY2 => Some(Self::Yuy2),
            _ => None,
        }
    }
}

/// One plane of a DMABUF camera frame.
#[derive(Debug)]
pub struct CameraPlane {
    pub fd: OwnedFd,
    pub offset: u32,
    pub stride: u32,
}

/// Payload of a captured [`CameraFrame`].
#[derive(Debug)]
pub enum CameraFrameData {
    Dmabuf {
        fourcc: u32,
        modifier: u64,
        planes: Vec<CameraPlane>,
        color_matrix: CameraColorMatrix,
        full_range: bool,
    },
    Pixels {
        format: CameraPixelFormat,
        stride: u32,
        color_matrix: CameraColorMatrix,
        full_range: bool,
        bytes: Vec<u8>,
    },
}

/// CPU-accessible packed pixel payload read from a [`CameraFrame`].
#[derive(Debug, Clone)]
pub struct CameraPixels {
    pub format: CameraPixelFormat,
    pub stride: u32,
    pub color_matrix: CameraColorMatrix,
    pub full_range: bool,
    pub bytes: Vec<u8>,
}

/// Drop guard keeping an underlying PipeWire camera buffer pinned until the
/// consumer finishes reading or presenting it.
pub struct CameraFrameRelease {
    on_drop: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl CameraFrameRelease {
    /// Creates a release guard invoking `on_drop` once when dropped.
    pub fn new(on_drop: impl FnOnce() + Send + 'static) -> Self {
        Self {
            on_drop: Mutex::new(Some(Box::new(on_drop))),
        }
    }
}

impl fmt::Debug for CameraFrameRelease {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("CameraFrameRelease")
    }
}

impl Drop for CameraFrameRelease {
    fn drop(&mut self) {
        let callback = self
            .on_drop
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(release) = callback {
            release();
        }
    }
}

/// One frame captured from a PipeWire camera node.
#[derive(Debug)]
pub struct CameraFrame {
    pub width: u32,
    pub height: u32,
    pub pts_ns: u64,
    pub data: CameraFrameData,
    /// Optional release guard keeping the PipeWire DMABUF buffer held until dropped.
    pub release: Option<CameraFrameRelease>,
}

impl CameraFrame {
    /// Reads CPU-accessible packed pixel bytes from either [`CameraFrameData::Pixels`]
    /// or a linear [`CameraFrameData::Dmabuf`].
    ///
    /// Returns `Ok(None)` when the frame is a non-linear (tiled) DMABUF or uses an
    /// unrecognized fourcc.
    ///
    /// # Errors
    /// When mapping or inspecting a linear DMABUF file descriptor fails.
    pub fn read_linear_pixels(&self) -> io::Result<Option<CameraPixels>> {
        match &self.data {
            CameraFrameData::Pixels {
                format,
                stride,
                color_matrix,
                full_range,
                bytes,
            } => Ok(Some(CameraPixels {
                format: *format,
                stride: *stride,
                color_matrix: *color_matrix,
                full_range: *full_range,
                bytes: bytes.clone(),
            })),
            CameraFrameData::Dmabuf {
                fourcc,
                modifier,
                planes,
                color_matrix,
                full_range,
            } => {
                if *modifier != DRM_MOD_LINEAR {
                    return Ok(None);
                }
                let Some(format) = CameraPixelFormat::from_drm_fourcc(*fourcc) else {
                    return Ok(None);
                };
                if planes.is_empty() || self.width == 0 || self.height == 0 {
                    return Ok(None);
                }
                let packed = read_linear_dmabuf_planes(format, self.width, self.height, planes)?;
                Ok(packed.map(|(stride, bytes)| CameraPixels {
                    format,
                    stride,
                    color_matrix: *color_matrix,
                    full_range: *full_range,
                    bytes,
                }))
            }
        }
    }
}

/// Configuration for [`CameraStream`].
#[derive(Debug)]
pub struct CameraConfig {
    pub app_name: String,
    /// Optional PipeWire camera node name or serial (`CameraDevice::name` / `serial`).
    pub target_object: Option<String>,
    pub preferred_width: u32,
    pub preferred_height: u32,
    pub preferred_fps: u32,
    /// Optional PipeWire fd from `org.freedesktop.portal.Camera::OpenPipeWireRemote`.
    pub portal_fd: Option<OwnedFd>,
    /// Negotiates CPU-mapped shared memory ahead of DMABUF when `true`, for
    /// callers feeding frames directly to a CPU video encoder.
    pub prefer_cpu: bool,
}

impl Default for CameraConfig {
    fn default() -> Self {
        Self {
            app_name: "Meridian".to_owned(),
            target_object: None,
            preferred_width: 1280,
            preferred_height: 720,
            preferred_fps: 30,
            portal_fd: None,
            prefer_cpu: false,
        }
    }
}

enum CameraControl {
    Stop,
    ReleaseBuffer(u64),
}

struct HeldBuffers<B> {
    next_token: u64,
    live: HashMap<u64, B>,
}

impl<B: PartialEq> HeldBuffers<B> {
    fn new() -> Self {
        Self {
            next_token: 0,
            live: HashMap::new(),
        }
    }

    fn insert(&mut self, buffer: B) -> u64 {
        let token = self.next_token;
        self.next_token = self.next_token.wrapping_add(1);
        self.live.insert(token, buffer);
        token
    }

    fn take(&mut self, token: u64) -> Option<B> {
        self.live.remove(&token)
    }

    fn remove_matching(&mut self, target: &B) {
        self.live.retain(|_, value| value != target);
    }

    fn clear(&mut self) {
        self.live.clear();
    }
}

struct DmabufReleaser {
    held: Rc<RefCell<HeldBuffers<NonNull<pw_sys::pw_buffer>>>>,
    control: pipewire::channel::Sender<CameraControl>,
    alive: Arc<AtomicBool>,
}

impl DmabufReleaser {
    fn hold(&self, buffer: NonNull<pw_sys::pw_buffer>) -> CameraFrameRelease {
        let token = self.held.borrow_mut().insert(buffer);
        let control = self.control.clone();
        let alive = Arc::clone(&self.alive);
        CameraFrameRelease::new(move || {
            if alive.load(Ordering::Acquire) {
                let _ = control.send(CameraControl::ReleaseBuffer(token));
            }
        })
    }
}

/// Active PipeWire camera capture stream.
pub struct CameraStream {
    alive: Arc<AtomicBool>,
    control: pipewire::channel::Sender<CameraControl>,
    thread: Option<thread::JoinHandle<()>>,
}

impl CameraStream {
    /// Starts capturing frames from a PipeWire camera and invokes `on_frame` on
    /// the camera worker thread for each received frame.
    ///
    /// # Errors
    /// When PipeWire cannot be reached or the stream fails to connect.
    pub fn start(
        config: CameraConfig,
        on_frame: impl FnMut(CameraFrame) + Send + 'static,
    ) -> Result<Self, PipeWireError> {
        let alive = Arc::new(AtomicBool::new(true));
        let (control_tx, control_rx) = pipewire::channel::channel();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), PipeWireError>>();

        let worker_alive = Arc::clone(&alive);
        let worker_control = control_tx.clone();
        let thread = thread::Builder::new()
            .name("meridian-camera".to_owned())
            .spawn(move || {
                run_camera_thread(
                    config,
                    &worker_alive,
                    worker_control,
                    control_rx,
                    &ready_tx,
                    on_frame,
                );
            })?;

        ready_rx.recv().map_err(|_| PipeWireError::ThreadEnded)??;
        Ok(Self {
            alive,
            control: control_tx,
            thread: Some(thread),
        })
    }

    #[must_use]
    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }

    /// Stops capture and waits for the camera thread to exit.
    /// Avoid calling on the UI main loop; dropping [`CameraStream`] stops asynchronously.
    pub fn stop(mut self) {
        let _ = self.control.send(CameraControl::Stop);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for CameraStream {
    fn drop(&mut self) {
        let _ = self.control.send(CameraControl::Stop);
        drop(self.thread.take());
    }
}

#[derive(Clone, Copy)]
struct NegotiatedVideo {
    format: CameraPixelFormat,
    width: u32,
    height: u32,
    modifier: u64,
    has_modifier: bool,
    color_matrix: CameraColorMatrix,
    full_range: bool,
}

struct CameraSetup {
    main_loop: MainLoopRc,
    _context: ContextRc,
    _core: CoreRc,
    _core_listener: CoreListener,
    stream: StreamRc,
    listener: StreamListener<()>,
    held: Rc<RefCell<HeldBuffers<NonNull<pw_sys::pw_buffer>>>>,
}

fn setup_camera_stream(
    config: CameraConfig,
    started: Instant,
    control_tx: pipewire::channel::Sender<CameraControl>,
    alive: Arc<AtomicBool>,
    mut on_frame: impl FnMut(CameraFrame) + Send + 'static,
) -> Result<CameraSetup, PipeWireError> {
    pipewire::init();
    let main_loop = MainLoopRc::new(None)?;
    let context = ContextRc::new(&main_loop, None)?;
    let core = match config.portal_fd {
        Some(fd) => context.connect_fd_rc(fd, None)?,
        None => context.connect_rc(None)?,
    };
    let quit_core = main_loop.clone();
    let core_listener = core
        .add_listener_local()
        .error(move |id, _seq, res, message| {
            if id == pw_sys::PW_ID_CORE {
                tracing::warn!("PipeWire camera core error ({res}): {message}");
                quit_core.quit();
            }
        })
        .register();
    let mut props = properties! {
        *keys::MEDIA_TYPE => "Video",
        *keys::MEDIA_CATEGORY => "Capture",
        *keys::MEDIA_ROLE => "Camera",
        *keys::APP_NAME => config.app_name.as_str(),
        *keys::MEDIA_NAME => "Camera capture",
    };
    if let Some(target) = config.target_object.as_deref() {
        props.insert(*keys::TARGET_OBJECT, target);
    }
    let stream = StreamRc::new(core.clone(), "meridian-camera", props)?;
    let negotiated: Rc<Cell<Option<NegotiatedVideo>>> = Rc::new(Cell::new(None));
    let neg_param = Rc::clone(&negotiated);
    let neg_proc = Rc::clone(&negotiated);
    let held: Rc<RefCell<HeldBuffers<NonNull<pw_sys::pw_buffer>>>> =
        Rc::new(RefCell::new(HeldBuffers::new()));
    let held_remove = Rc::clone(&held);
    let releaser = DmabufReleaser {
        held: Rc::clone(&held),
        control: control_tx,
        alive,
    };
    let quit_stream = main_loop.clone();
    let prefer_cpu = config.prefer_cpu;

    let listener = stream
        .add_local_listener()
        .state_changed(move |_stream, (), _old, new| {
            if let StreamState::Error(msg) = new {
                tracing::warn!("PipeWire camera stream error: {msg}");
                quit_stream.quit();
            }
        })
        .param_changed(move |stream, (), id, param| {
            handle_camera_param_changed(stream, id, param, &neg_param, prefer_cpu);
        })
        .remove_buffer(move |_stream, (), raw_buf| {
            if let Some(ptr) = NonNull::new(raw_buf) {
                held_remove.borrow_mut().remove_matching(&ptr);
            }
        })
        .process(move |stream, ()| {
            handle_camera_process(stream, &neg_proc, started, &releaser, &mut on_frame);
        })
        .register()?;

    let pref_w = config.preferred_width.clamp(160, 3840);
    let pref_h = config.preferred_height.clamp(120, 2160);
    let pref_fps = config.preferred_fps.clamp(1, 60);
    let dmabuf_bytes = video_enum_format_dmabuf_pod(pref_w, pref_h, pref_fps);
    let shm_bytes = video_enum_format_pod(pref_w, pref_h, pref_fps);
    let dmabuf_pod = Pod::from_bytes(&dmabuf_bytes).ok_or(pipewire::Error::CreationFailed)?;
    let shm_pod = Pod::from_bytes(&shm_bytes).ok_or(pipewire::Error::CreationFailed)?;
    let mut params = format_offer_order(prefer_cpu, shm_pod, dmabuf_pod);
    stream.connect(
        Direction::Input,
        None,
        StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS,
        &mut params,
    )?;
    Ok(CameraSetup {
        main_loop,
        _context: context,
        _core: core,
        _core_listener: core_listener,
        stream,
        listener,
        held,
    })
}

/// Returns the mutable slice of `spa_data` plane descriptors owned by a
/// dequeued PipeWire buffer.
///
/// # Safety
/// `raw` must point to a valid `pw_buffer` dequeued from an active PipeWire
/// stream on the PipeWire main-loop thread, and no other reference to its
/// `spa_data` array may exist for lifetime `'a`.
#[expect(
    unsafe_code,
    reason = "reads spa_buffer plane descriptors from a dequeued PipeWire pw_buffer"
)]
unsafe fn buffer_datas_mut<'a>(
    raw: NonNull<pw_sys::pw_buffer>,
) -> &'a mut [pipewire::spa::buffer::Data] {
    // SAFETY: caller dequeued `raw` from the active stream on the PipeWire thread.
    let spa_buf: *mut spa_sys::spa_buffer = unsafe { raw.as_ref().buffer };
    if spa_buf.is_null() {
        return &mut [];
    }
    // SAFETY: `spa_buf` is non-null and owned by the dequeued PipeWire buffer.
    let (n_datas, datas) = unsafe { ((*spa_buf).n_datas, (*spa_buf).datas) };
    let Ok(len) = usize::try_from(n_datas) else {
        return &mut [];
    };
    if len == 0 || datas.is_null() {
        return &mut [];
    }
    // SAFETY: `spa_buf` exposes `len` initialized `spa_data` entries.
    unsafe { std::slice::from_raw_parts_mut(datas.cast::<pipewire::spa::buffer::Data>(), len) }
}

#[expect(
    unsafe_code,
    reason = "dequeues and defers requeuing raw PipeWire buffers across DMABUF consumer lifetimes"
)]
fn handle_camera_process(
    stream: &pipewire::stream::Stream,
    negotiated: &Cell<Option<NegotiatedVideo>>,
    started: Instant,
    releaser: &DmabufReleaser,
    on_frame: &mut impl FnMut(CameraFrame),
) {
    // SAFETY: invoked on the PipeWire stream's process callback thread.
    let Some(raw_ptr) = NonNull::new(unsafe { stream.dequeue_raw_buffer() }) else {
        return;
    };
    let Some(info) = negotiated.get() else {
        // SAFETY: returning buffer immediately before format negotiation completes.
        unsafe { stream.queue_raw_buffer(raw_ptr.as_ptr()) };
        return;
    };
    // SAFETY: `raw_ptr` is exclusively dequeued until re-queued below or via `ReleaseBuffer`.
    let datas = unsafe { buffer_datas_mut(raw_ptr) };
    let pts_ns = u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX);
    let Some(mut frame) = extract_frame(datas, info, pts_ns) else {
        // SAFETY: frame extraction failed; return the unused buffer immediately.
        unsafe { stream.queue_raw_buffer(raw_ptr.as_ptr()) };
        return;
    };
    if matches!(frame.data, CameraFrameData::Dmabuf { .. }) {
        frame.release = Some(releaser.hold(raw_ptr));
    } else {
        // SAFETY: CPU pixels were copied synchronously out of the buffer.
        unsafe { stream.queue_raw_buffer(raw_ptr.as_ptr()) };
    }
    on_frame(frame);
}

fn format_offer_order<T>(prefer_cpu: bool, shm: T, dmabuf: T) -> [T; 2] {
    if prefer_cpu {
        [shm, dmabuf]
    } else {
        [dmabuf, shm]
    }
}

enum FormatAction {
    Fixate(VideoInfoRaw),
    Ready(bool),
}

fn parse_camera_format_param(
    param: Option<&Pod>,
    negotiated: &Cell<Option<NegotiatedVideo>>,
) -> Option<FormatAction> {
    negotiated.set(None);
    let pod = param?;
    let mut info = VideoInfoRaw::new();
    if info.parse(pod).is_err() {
        return None;
    }
    let format = CameraPixelFormat::from_spa(info.format())?;
    let size = info.size();
    if size.width == 0 || size.height == 0 {
        return None;
    }
    if info
        .flags()
        .contains(VideoFlags::MODIFIER_FIXATION_REQUIRED)
    {
        return Some(FormatAction::Fixate(info));
    }
    let has_modifier = object_of(Some(pod)).is_some_and(|obj| {
        obj.properties
            .iter()
            .any(|p| p.key == spa_sys::SPA_FORMAT_VIDEO_modifier)
    });
    let modifier = if has_modifier {
        info.modifier()
    } else {
        DRM_MOD_LINEAR
    };
    let color_matrix = CameraColorMatrix::from_spa(info.color_matrix());
    let full_range = info.color_range() == spa_sys::SPA_VIDEO_COLOR_RANGE_0_255;
    negotiated.set(Some(NegotiatedVideo {
        format,
        width: size.width,
        height: size.height,
        modifier,
        has_modifier,
        color_matrix,
        full_range,
    }));
    Some(FormatAction::Ready(has_modifier))
}

fn handle_camera_param_changed(
    stream: &pipewire::stream::Stream,
    id: u32,
    param: Option<&Pod>,
    negotiated: &Cell<Option<NegotiatedVideo>>,
    prefer_cpu: bool,
) {
    if id != ParamType::Format.as_raw() {
        return;
    }
    match parse_camera_format_param(param, negotiated) {
        Some(FormatAction::Fixate(info)) => {
            let size = info.size();
            let fr = info.framerate();
            let fps = fr
                .num
                .checked_div(fr.denom)
                .map_or(30, |fps| fps.clamp(1, 60));
            let fixated_bytes = fixated_dmabuf_format_pod(&info);
            let shm_bytes = video_enum_format_pod(size.width, size.height, fps);
            if let (Some(fixated_pod), Some(shm_pod)) =
                (Pod::from_bytes(&fixated_bytes), Pod::from_bytes(&shm_bytes))
            {
                let mut params = format_offer_order(prefer_cpu, shm_pod, fixated_pod);
                let _ = stream.update_params(&mut params);
            }
        }
        Some(FormatAction::Ready(has_modifier)) => {
            let buf_pod_bytes = buffer_params_pod(has_modifier);
            if let Some(buf_pod) = Pod::from_bytes(&buf_pod_bytes) {
                let _ = stream.update_params(&mut [buf_pod]);
            }
        }
        None => {}
    }
}

fn run_camera_thread(
    config: CameraConfig,
    alive: &Arc<AtomicBool>,
    control_tx: pipewire::channel::Sender<CameraControl>,
    control_rx: pipewire::channel::Receiver<CameraControl>,
    ready_tx: &mpsc::Sender<Result<(), PipeWireError>>,
    on_frame: impl FnMut(CameraFrame) + Send + 'static,
) {
    let CameraSetup {
        main_loop,
        _context,
        _core,
        _core_listener,
        stream,
        listener,
        held,
    } = match setup_camera_stream(
        config,
        Instant::now(),
        control_tx,
        Arc::clone(alive),
        on_frame,
    ) {
        Ok(parts) => parts,
        Err(err) => {
            alive.store(false, Ordering::Release);
            let _ = ready_tx.send(Err(err));
            return;
        }
    };
    let _ = ready_tx.send(Ok(()));
    let quit_loop = main_loop.clone();
    let release_stream = stream.clone();
    let release_held = Rc::clone(&held);
    let ctrl = control_rx.attach(main_loop.loop_(), move |cmd| match cmd {
        CameraControl::Stop => quit_loop.quit(),
        CameraControl::ReleaseBuffer(token) => {
            if let Some(ptr) = release_held.borrow_mut().take(token) {
                #[expect(
                    unsafe_code,
                    reason = "requeues a held PipeWire buffer on the stream main-loop thread"
                )]
                // SAFETY: `ptr` was dequeued from `release_stream` and has not been
                // invalidated by `remove_buffer`.
                unsafe {
                    release_stream.queue_raw_buffer(ptr.as_ptr());
                }
            }
        }
    });
    main_loop.run();
    alive.store(false, Ordering::Release);
    drop(ctrl);
    held.borrow_mut().clear();
    drop(listener);
    drop(stream);
}

fn extract_frame(
    datas: &mut [pipewire::spa::buffer::Data],
    info: NegotiatedVideo,
    pts_ns: u64,
) -> Option<CameraFrame> {
    let first = datas.first()?;
    if datas.len() > MAX_VIDEO_PLANES {
        return None;
    }
    if first.type_() == DataType::DmaBuf {
        if !info.has_modifier {
            return None;
        }
        let mut planes = Vec::with_capacity(datas.len());
        for data in datas.iter() {
            if data.type_() != DataType::DmaBuf {
                return None;
            }
            let raw_fd: RawFd = data.fd();
            if raw_fd < 0 {
                return None;
            }
            #[expect(
                unsafe_code,
                reason = "duplicating PipeWire DMABUF fd from dequeued buffer"
            )]
            // SAFETY: `raw_fd` is owned by the dequeued PipeWire buffer for the duration of
            // this `process` callback; `fcntl_dupfd_cloexec` creates an independent `OwnedFd`.
            let borrowed = unsafe { BorrowedFd::borrow_raw(raw_fd) };
            let fd = rustix::io::fcntl_dupfd_cloexec(borrowed, 0).ok()?;
            let chunk = data.chunk();
            let stride = u32::try_from(chunk.stride()).ok().filter(|&s| s > 0)?;
            planes.push(CameraPlane {
                fd,
                offset: chunk.offset(),
                stride,
            });
        }
        return Some(CameraFrame {
            width: info.width,
            height: info.height,
            pts_ns,
            data: CameraFrameData::Dmabuf {
                fourcc: info.format.drm_fourcc(),
                modifier: info.modifier,
                planes,
                color_matrix: info.color_matrix,
                full_range: info.full_range,
            },
            release: None,
        });
    }

    let mut raw_planes: Vec<(&[u8], u32)> = Vec::with_capacity(datas.len());
    for data in datas.iter_mut() {
        let offset = data.chunk().offset() as usize;
        let size = data.chunk().size() as usize;
        let stride = u32::try_from(data.chunk().stride()).unwrap_or(0);
        let slice = data.data()?;
        let end = offset.saturating_add(size).min(slice.len());
        if end <= offset {
            return None;
        }
        raw_planes.push((&slice[offset..end], stride));
    }
    let (stride, bytes) = pack_cpu_planes(info.format, info.width, info.height, &raw_planes)?;
    Some(CameraFrame {
        width: info.width,
        height: info.height,
        pts_ns,
        data: CameraFrameData::Pixels {
            format: info.format,
            stride,
            color_matrix: info.color_matrix,
            full_range: info.full_range,
            bytes,
        },
        release: None,
    })
}

#[cfg(test)]
mod tests;
