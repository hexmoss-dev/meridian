mod drm;
mod profile;

use std::{
    ffi::{CStr, CString, c_char, c_int, c_void},
    os::unix::ffi::OsStrExt,
    ptr,
};

use crate::{
    container::VideoCodec,
    decode::render_nodes,
    gpu::{ColorEncoding, Planes},
};

#[cfg(not(test))]
use self::drm::AvDrmFrameDescriptor;
use self::drm::export_drm_descriptor;
#[cfg(test)]
pub(crate) use self::drm::{
    AV_DRM_MAX_PLANES, AvDrmFrameDescriptor, AvDrmLayerDescriptor, AvDrmObjectDescriptor,
    AvDrmPlaneDescriptor, DRM_FORMAT_MOD_INVALID, validate_drm_descriptor,
};
#[cfg(test)]
pub(crate) use self::profile::{select_vld_profile, va_profiles_for_codec_name};
use super::{
    AV_NOPTS_VALUE, Api, AvBufferRefHead, AvFrameHeadV60, AvcodecError, SendStatus, Session,
    load_api, load_symbol, video::validated_dimensions,
};

const AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX: c_int = 0x01;
const AV_HWFRAME_MAP_READ: c_int = 1 << 0;
const AV_HWACCEL_FLAG_IGNORE_LEVEL: i64 = 1 << 0;
const AV_HWACCEL_FLAG_ALLOW_HIGH_DEPTH: i64 = 1 << 1;

// Reserves extra surfaces beyond the codec DPB so compositor-held dmabufs do not starve references.
pub(crate) const EXTRA_HW_FRAMES: i64 = 8;

// Bounds avcodec_get_hw_config probing against malformed codec tables.
const MAX_HW_CONFIGS: c_int = 64;

const VA_INVALID_SURFACE: u32 = u32::MAX;

#[repr(C)]
struct AvOptionHead {
    name: *const c_char,
    help: *const c_char,
    offset: c_int,
    kind: c_int,
}

#[repr(C)]
struct AvCodecHwConfig {
    pix_fmt: c_int,
    methods: c_int,
    device_type: c_int,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HwContextOffsets {
    pub(crate) hw_frames_ctx: usize,
    pub(crate) hw_device_ctx: usize,
    pub(crate) hwaccel_flags: usize,
    pub(crate) extra_hw_frames: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ReceivedVaapiFrame {
    pub(crate) surface_id: u32,
    pub(crate) frames_ctx_id: usize,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) pts: i64,
    pub(crate) encoding: ColorEncoding,
}

pub(super) struct VaapiApi {
    pix_fmt_vaapi: c_int,
    pix_fmt_drm_prime: c_int,
    vaapi_device_type: c_int,
    hwdevice_ctx_create:
        unsafe extern "C" fn(*mut *mut c_void, c_int, *const c_char, *mut c_void, c_int) -> c_int,
    buffer_unref: unsafe extern "C" fn(*mut *mut c_void),
    hwframe_map: unsafe extern "C" fn(*mut c_void, *const c_void, c_int) -> c_int,
    frame_move_ref: unsafe extern "C" fn(*mut c_void, *mut c_void),
    opt_find: unsafe extern "C" fn(
        *mut c_void,
        *const c_char,
        *const c_char,
        c_int,
        c_int,
    ) -> *const AvOptionHead,
    opt_set_int: unsafe extern "C" fn(*mut c_void, *const c_char, i64, c_int) -> c_int,
    get_hw_config: unsafe extern "C" fn(*const c_void, c_int) -> *const AvCodecHwConfig,
    codec_get_name: unsafe extern "C" fn(c_int) -> *const c_char,
}

impl VaapiApi {
    pub(super) fn load(lib: &libloading::Library) -> Result<Self, AvcodecError> {
        let get_pix_fmt: unsafe extern "C" fn(*const c_char) -> c_int =
            load_symbol(lib, b"av_get_pix_fmt\0")?;
        let find_type: unsafe extern "C" fn(*const c_char) -> c_int =
            load_symbol(lib, b"av_hwdevice_find_type_by_name\0")?;
        // SAFETY: static NUL-terminated ASCII names.
        let (pix_fmt_vaapi, pix_fmt_drm_prime, vaapi_device_type) = unsafe {
            (
                get_pix_fmt(c"vaapi".as_ptr()),
                get_pix_fmt(c"drm_prime".as_ptr()),
                find_type(c"vaapi".as_ptr()),
            )
        };
        if pix_fmt_vaapi < 0 || pix_fmt_drm_prime < 0 || vaapi_device_type <= 0 {
            return Err(AvcodecError::Unavailable(
                "libavutil lacks VA-API or DRM PRIME pixel format support".to_owned(),
            ));
        }
        Ok(Self {
            pix_fmt_vaapi,
            pix_fmt_drm_prime,
            vaapi_device_type,
            hwdevice_ctx_create: load_symbol(lib, b"av_hwdevice_ctx_create\0")?,
            buffer_unref: load_symbol(lib, b"av_buffer_unref\0")?,
            hwframe_map: load_symbol(lib, b"av_hwframe_map\0")?,
            frame_move_ref: load_symbol(lib, b"av_frame_move_ref\0")?,
            opt_find: load_symbol(lib, b"av_opt_find\0")?,
            opt_set_int: load_symbol(lib, b"av_opt_set_int\0")?,
            get_hw_config: load_symbol(lib, b"avcodec_get_hw_config\0")?,
            codec_get_name: load_symbol(lib, b"avcodec_get_name\0")?,
        })
    }

    fn codec_supports_vaapi(&self, codec: *const c_void) -> bool {
        for index in 0..MAX_HW_CONFIGS {
            // SAFETY: `codec` is a valid `AVCodec*` returned by `avcodec_find_decoder*`.
            let cfg = unsafe { (self.get_hw_config)(codec, index) };
            if cfg.is_null() {
                break;
            }
            // SAFETY: `cfg` is a non-null `AVCodecHWConfig` owned by `libavcodec`.
            let cfg = unsafe { &*cfg };
            if cfg.device_type == self.vaapi_device_type
                && cfg.pix_fmt == self.pix_fmt_vaapi
                && (cfg.methods & AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX) != 0
            {
                return true;
            }
        }
        false
    }
}

pub(crate) struct OwnedAvFrame {
    api: &'static Api,
    raw: *mut c_void,
}

// SAFETY: `OwnedAvFrame` exclusively owns its `AVFrame` allocation.
unsafe impl Send for OwnedAvFrame {}

impl OwnedAvFrame {
    fn alloc(api: &'static Api) -> Result<Self, AvcodecError> {
        // SAFETY: allocates a blank `AVFrame`.
        let raw = unsafe { (api.frame_alloc)() };
        if raw.is_null() {
            return Err(AvcodecError::Call {
                what: "av_frame_alloc",
                code: -libc::ENOMEM,
            });
        }
        Ok(Self { api, raw })
    }

    fn unref(&mut self) {
        // SAFETY: `self.raw` is a valid `AVFrame`.
        unsafe { (self.api.frame_unref)(self.raw) };
    }
}

impl Drop for OwnedAvFrame {
    fn drop(&mut self) {
        // SAFETY: `self.raw` was allocated with `av_frame_alloc`.
        unsafe { (self.api.frame_free)(&raw mut self.raw) };
    }
}

struct OwnedBufferRef {
    vaapi: &'static VaapiApi,
    raw: *mut c_void,
}

impl OwnedBufferRef {
    fn into_raw(mut self) -> *mut c_void {
        let raw = self.raw;
        self.raw = ptr::null_mut();
        raw
    }
}

impl Drop for OwnedBufferRef {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            // SAFETY: `self.raw` is an owned `AVBufferRef*`.
            unsafe { (self.vaapi.buffer_unref)(&raw mut self.raw) };
        }
    }
}

pub(crate) struct VaapiSession {
    session: Session,
    vaapi: &'static VaapiApi,
    offsets: HwContextOffsets,
    drm_frame: OwnedAvFrame,
}

impl VaapiSession {
    pub(crate) fn supports_codec(codec: VideoCodec) -> bool {
        let Ok((api, vaapi)) = load_vaapi_api() else {
            return false;
        };
        if find_vaapi_codec_for_video(api, vaapi, codec).is_err() {
            return false;
        }
        let codec_name = codec_name_for_video(codec).to_str().ok();
        open_vaapi_device(vaapi, codec_name, None).is_ok()
    }

    pub(crate) fn open_codec(
        codec: VideoCodec,
        preferred_device: Option<u64>,
    ) -> Result<Self, AvcodecError> {
        let (api, vaapi) = load_vaapi_api()?;
        let codec_ptr = find_vaapi_codec_for_video(api, vaapi, codec)?;
        let codec_name = codec_name_for_video(codec).to_str().ok();
        Self::open_with_codec(api, vaapi, codec_ptr, codec_name, None, preferred_device)
    }

    // SAFETY contract: `codecpar` must point to a valid `AVCodecParameters` matching `avcodec_major`.
    pub(crate) unsafe fn open_from_parameters(
        codec_id: c_int,
        codecpar: *const c_void,
        avcodec_major: u32,
        preferred_device: Option<u64>,
    ) -> Result<Self, AvcodecError> {
        let (api, vaapi) = load_vaapi_api()?;
        if api.avcodec_major != avcodec_major {
            return Err(AvcodecError::Unavailable(format!(
                "libavcodec ABI mismatch: loaded {}, demuxer {}",
                api.avcodec_major, avcodec_major
            )));
        }
        if codecpar.is_null() {
            return Err(AvcodecError::Call {
                what: "avcodec_parameters_to_context",
                code: -libc::EINVAL,
            });
        }
        let codec_ptr = find_vaapi_codec_by_id(api, vaapi, codec_id)?;
        let codec_name = codec_name_by_id(vaapi, codec_id);
        Self::open_with_codec(
            api,
            vaapi,
            codec_ptr,
            codec_name,
            Some(codecpar),
            preferred_device,
        )
    }

    fn open_with_codec(
        api: &'static Api,
        vaapi: &'static VaapiApi,
        codec_ptr: *const c_void,
        codec_name: Option<&str>,
        codecpar: Option<*const c_void>,
        preferred_device: Option<u64>,
    ) -> Result<Self, AvcodecError> {
        let device_ref = open_vaapi_device(vaapi, codec_name, preferred_device)?;
        let mut discovered = None;
        let session = Session::open_codec(api, codec_ptr, |api, ctx| {
            if let Some(par) = codecpar {
                // SAFETY: `ctx` is an unopened `AVCodecContext` and `par` matches `api.avcodec_major`.
                let copied = unsafe { (api.parameters_to_context)(ctx, par) };
                if copied < 0 {
                    return Err(AvcodecError::Call {
                        what: "avcodec_parameters_to_context",
                        code: copied,
                    });
                }
            }
            let offsets = configure_vaapi_context(vaapi, ctx, device_ref)?;
            discovered = Some(offsets);
            Ok(())
        })?;
        let offsets = discovered.ok_or_else(|| {
            AvcodecError::Unavailable(
                "AVCodecContext VA-API offsets were not discovered".to_owned(),
            )
        })?;
        let drm_frame = OwnedAvFrame::alloc(api)?;
        Ok(Self {
            session,
            vaapi,
            offsets,
            drm_frame,
        })
    }

    pub(crate) fn send(&mut self, pts: i64, bytes: &[u8]) -> Result<SendStatus, AvcodecError> {
        self.session.send(pts, bytes)
    }

    pub(crate) fn send_eof(&mut self) -> Result<(), AvcodecError> {
        self.session.send_eof()
    }

    pub(crate) fn flush(&mut self) {
        self.session.flush();
    }

    pub(crate) fn receive_frame(
        &mut self,
        fallback_pts: i64,
    ) -> Result<Option<(ReceivedVaapiFrame, OwnedAvFrame)>, AvcodecError> {
        if !self.session.receive()? {
            return Ok(None);
        }
        let meta = match self.inspect_current_vaapi_frame(fallback_pts) {
            Ok(meta) => meta,
            Err(err) => {
                self.session.unref_frame();
                return Err(err);
            }
        };
        let owned = match OwnedAvFrame::alloc(self.session.api) {
            Ok(owned) => owned,
            Err(err) => {
                self.session.unref_frame();
                return Err(err);
            }
        };
        // SAFETY: `owned.raw` is a fresh blank `AVFrame` and `self.session.frame` holds
        // the received VA-API frame; `av_frame_move_ref` transfers refs and blanks src.
        unsafe { (self.vaapi.frame_move_ref)(owned.raw, self.session.frame) };
        Ok(Some((meta, owned)))
    }

    fn inspect_current_vaapi_frame(
        &self,
        fallback_pts: i64,
    ) -> Result<ReceivedVaapiFrame, AvcodecError> {
        let head = self.session.frame_fields();
        if head.format != self.vaapi.pix_fmt_vaapi {
            return Err(AvcodecError::UnsupportedFrame(head.format));
        }
        let (width, height) = validated_dimensions(head.width, head.height, head.format)?;
        let surface_id =
            parse_va_surface_id(head.data[3]).ok_or(AvcodecError::UnsupportedFrame(head.format))?;
        let frames_ctx_id = self.current_frames_ctx_id();
        let colorspace = self.session.ctx_opt_int(c"colorspace").unwrap_or(2) as i32;
        let color_range = self.session.ctx_opt_int(c"color_range").unwrap_or(0) as i32;
        let encoding = ColorEncoding::from_av_color(colorspace, color_range, height);
        let pts = if head.pts == AV_NOPTS_VALUE {
            fallback_pts
        } else {
            head.pts
        };
        Ok(ReceivedVaapiFrame {
            surface_id,
            frames_ctx_id,
            width,
            height,
            pts,
            encoding,
        })
    }

    fn current_frames_ctx_id(&self) -> usize {
        // SAFETY: `self.offsets.hw_frames_ctx` was verified on `self.session.ctx`
        // before `avcodec_open2` and holds a null or valid `AVBufferRef*`.
        unsafe {
            let slot = self
                .session
                .ctx
                .byte_add(self.offsets.hw_frames_ctx)
                .cast::<*const AvBufferRefHead>();
            let hw_ref = *slot;
            if hw_ref.is_null() {
                0
            } else {
                (*hw_ref).data.addr()
            }
        }
    }

    pub(crate) fn export_drm_planes(
        &mut self,
        vaapi_frame: &OwnedAvFrame,
        width: u32,
        height: u32,
        encoding: ColorEncoding,
    ) -> Result<Planes, AvcodecError> {
        self.drm_frame.unref();
        // SAFETY: `format` sits at the same offset in both `AvFrameHeadV59` and `AvFrameHeadV60`.
        unsafe {
            (*self.drm_frame.raw.cast::<AvFrameHeadV60>()).format = self.vaapi.pix_fmt_drm_prime;
        }
        // SAFETY: `drm_frame.raw` is blank with `format = AV_PIX_FMT_DRM_PRIME` and
        // `vaapi_frame.raw` is a valid `AV_PIX_FMT_VAAPI` frame.
        let status = unsafe {
            (self.vaapi.hwframe_map)(self.drm_frame.raw, vaapi_frame.raw, AV_HWFRAME_MAP_READ)
        };
        if status < 0 {
            self.drm_frame.unref();
            return Err(AvcodecError::Call {
                what: "av_hwframe_map",
                code: status,
            });
        }
        // SAFETY: `data[0]` lies at offset 0 in every `AVFrame` layout and points to
        // `AVDRMFrameDescriptor` for `AV_PIX_FMT_DRM_PRIME` frames.
        let desc_raw =
            unsafe { (*self.drm_frame.raw.cast::<AvFrameHeadV60>()).data[0].cast::<c_void>() };
        let aligned = desc_raw
            .addr()
            .is_multiple_of(std::mem::align_of::<AvDrmFrameDescriptor>());
        let result = if desc_raw.is_null() || !aligned {
            Err(AvcodecError::UnsupportedFrame(self.vaapi.pix_fmt_drm_prime))
        } else {
            // SAFETY: `desc_raw` is non-null, properly aligned for `AvDrmFrameDescriptor`,
            // and valid until `self.drm_frame.unref()`.
            let desc = unsafe { &*desc_raw.cast::<AvDrmFrameDescriptor>() };
            export_drm_descriptor(desc, width, height, encoding)
        };
        // Unref immediately so the mapped DRM frame does not hold a surface pool ref.
        self.drm_frame.unref();
        result
    }
}

fn load_vaapi_api() -> Result<(&'static Api, &'static VaapiApi), AvcodecError> {
    let api = load_api()?;
    let vaapi = api.vaapi.as_ref().map_err(Clone::clone)?;
    Ok((api, vaapi))
}

fn codec_name_for_video(codec: VideoCodec) -> &'static CStr {
    match codec {
        VideoCodec::H264 => c"h264",
        VideoCodec::H265 => c"hevc",
        VideoCodec::Vp8 => c"vp8",
        VideoCodec::Vp9 => c"vp9",
        VideoCodec::Av1 => c"av1",
    }
}

fn find_vaapi_codec_for_video(
    api: &Api,
    vaapi: &VaapiApi,
    codec: VideoCodec,
) -> Result<*const c_void, AvcodecError> {
    let name = codec_name_for_video(codec);
    // SAFETY: `name` is a static NUL-terminated ASCII decoder name.
    let ptr = unsafe { (api.find_decoder_by_name)(name.as_ptr()) };
    if ptr.is_null() || !vaapi.codec_supports_vaapi(ptr) {
        return Err(AvcodecError::Unavailable(format!(
            "libavcodec '{}' lacks VA-API hwaccel support",
            name.to_string_lossy()
        )));
    }
    Ok(ptr)
}

fn find_vaapi_codec_by_id(
    api: &Api,
    vaapi: &VaapiApi,
    codec_id: c_int,
) -> Result<*const c_void, AvcodecError> {
    // SAFETY: pure lookup by AVCodecID.
    let primary = unsafe { (api.find_decoder)(codec_id) };
    if !primary.is_null() && vaapi.codec_supports_vaapi(primary) {
        return Ok(primary);
    }
    // Software wrapper decoders (such as libdav1d for AV1) can shadow the
    // native hwaccel-capable decoder returned by `avcodec_get_name`.
    // SAFETY: pure lookup returning a static C string or null.
    let name = unsafe { (vaapi.codec_get_name)(codec_id) };
    if !name.is_null() {
        // SAFETY: `name` is a NUL-terminated static string from libavcodec.
        let by_name = unsafe { (api.find_decoder_by_name)(name) };
        if !by_name.is_null() && vaapi.codec_supports_vaapi(by_name) {
            return Ok(by_name);
        }
    }
    Err(AvcodecError::Unavailable(format!(
        "no VA-API decoder available for codec id {codec_id}"
    )))
}

fn codec_name_by_id(vaapi: &'static VaapiApi, codec_id: c_int) -> Option<&'static str> {
    // SAFETY: pure lookup returning a static NUL-terminated codec name or null.
    let raw = unsafe { (vaapi.codec_get_name)(codec_id) };
    if raw.is_null() {
        return None;
    }
    // SAFETY: `raw` is a static NUL-terminated C string from `libavcodec`.
    unsafe { CStr::from_ptr(raw) }.to_str().ok()
}

fn create_hw_device(
    vaapi: &'static VaapiApi,
    path: &std::path::Path,
) -> Option<Result<OwnedBufferRef, c_int>> {
    let c_path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut device_ctx = ptr::null_mut();
    // SAFETY: `c_path` is a valid NUL-terminated path and `device_ctx` receives an owned ref.
    let status = unsafe {
        (vaapi.hwdevice_ctx_create)(
            &raw mut device_ctx,
            vaapi.vaapi_device_type,
            c_path.as_ptr(),
            ptr::null_mut(),
            0,
        )
    };
    if status == 0 && !device_ctx.is_null() {
        Some(Ok(OwnedBufferRef {
            vaapi,
            raw: device_ctx,
        }))
    } else {
        Some(Err(status))
    }
}

fn open_vaapi_device(
    vaapi: &'static VaapiApi,
    codec_name: Option<&str>,
    preferred_device: Option<u64>,
) -> Result<OwnedBufferRef, AvcodecError> {
    let nodes = render_nodes(preferred_device);
    if nodes.is_empty() {
        return Err(AvcodecError::Unavailable(
            "no /dev/dri/renderD* node found".to_owned(),
        ));
    }
    let mut last_code = None;
    let mut skipped_for_profile = false;
    for (path, _) in nodes {
        if let Some(name) = codec_name
            && profile::node_supports_codec(&path, name) == Some(false)
        {
            skipped_for_profile = true;
            continue;
        }
        match create_hw_device(vaapi, &path) {
            Some(Ok(device)) => return Ok(device),
            Some(Err(status)) => last_code = Some(status),
            None => {}
        }
    }
    if skipped_for_profile
        && last_code.is_none()
        && let Some(name) = codec_name
    {
        return Err(AvcodecError::Unavailable(format!(
            "no VA-API device supports VLD decode for '{name}'"
        )));
    }
    Err(AvcodecError::Call {
        what: "av_hwdevice_ctx_create(vaapi)",
        code: last_code.unwrap_or(-libc::ENODEV),
    })
}

pub(crate) fn compute_hw_context_offsets(
    hwaccel_flags_offset: c_int,
    extra_hw_frames_offset: c_int,
    ptr_size: usize,
) -> Result<HwContextOffsets, AvcodecError> {
    let flags_off = usize::try_from(hwaccel_flags_offset).map_err(|_| {
        AvcodecError::Unavailable(format!(
            "negative hwaccel_flags offset {hwaccel_flags_offset}"
        ))
    })?;
    let extra_off = usize::try_from(extra_hw_frames_offset).map_err(|_| {
        AvcodecError::Unavailable(format!(
            "negative extra_hw_frames offset {extra_hw_frames_offset}"
        ))
    })?;
    let int_size = std::mem::size_of::<c_int>();
    if extra_off != flags_off.saturating_add(int_size) {
        return Err(AvcodecError::Unavailable(format!(
            "unexpected AVCodecContext layout: hwaccel_flags={flags_off}, extra_hw_frames={extra_off}"
        )));
    }
    if flags_off < ptr_size * 2 || !flags_off.is_multiple_of(ptr_size) {
        return Err(AvcodecError::Unavailable(format!(
            "unaligned hwaccel_flags offset {flags_off} for pointer width {ptr_size}"
        )));
    }
    Ok(HwContextOffsets {
        hw_frames_ctx: flags_off - ptr_size * 2,
        hw_device_ctx: flags_off - ptr_size,
        hwaccel_flags: flags_off,
        extra_hw_frames: extra_off,
    })
}

fn discover_hw_context_offsets(
    vaapi: &VaapiApi,
    ctx: *mut c_void,
) -> Result<HwContextOffsets, AvcodecError> {
    // SAFETY: `ctx` is a freshly allocated `AVCodecContext` (AVOptions-enabled).
    let (opt_flags, opt_extra) = unsafe {
        (
            (vaapi.opt_find)(ctx, c"hwaccel_flags".as_ptr(), ptr::null(), 0, 0),
            (vaapi.opt_find)(ctx, c"extra_hw_frames".as_ptr(), ptr::null(), 0, 0),
        )
    };
    if opt_flags.is_null() || opt_extra.is_null() {
        return Err(AvcodecError::Unavailable(
            "AVCodecContext lacks hwaccel_flags or extra_hw_frames AVOptions".to_owned(),
        ));
    }
    // SAFETY: both `AVOption` pointers are non-null static option descriptors.
    let (flags_off, extra_off) = unsafe { ((*opt_flags).offset, (*opt_extra).offset) };
    compute_hw_context_offsets(flags_off, extra_off, std::mem::size_of::<*mut c_void>())
}

fn configure_vaapi_context(
    vaapi: &VaapiApi,
    ctx: *mut c_void,
    device_ref: OwnedBufferRef,
) -> Result<HwContextOffsets, AvcodecError> {
    let offsets = discover_hw_context_offsets(vaapi, ctx)?;
    // SAFETY: offsets were verified relative to live `hwaccel_flags` and `extra_hw_frames`
    // options on this `AVCodecContext`; both pointers must be null on an unopened context.
    unsafe {
        let frames_slot = ctx.byte_add(offsets.hw_frames_ctx).cast::<*mut c_void>();
        let device_slot = ctx.byte_add(offsets.hw_device_ctx).cast::<*mut c_void>();
        if !(*frames_slot).is_null() || !(*device_slot).is_null() {
            return Err(AvcodecError::Unavailable(
                "unopened AVCodecContext has non-null hw_frames_ctx or hw_device_ctx".to_owned(),
            ));
        }
    }
    let flags = AV_HWACCEL_FLAG_IGNORE_LEVEL | AV_HWACCEL_FLAG_ALLOW_HIGH_DEPTH;
    set_and_verify_ctx_int(vaapi, ctx, c"hwaccel_flags", flags, offsets.hwaccel_flags)?;
    set_and_verify_ctx_int(
        vaapi,
        ctx,
        c"extra_hw_frames",
        EXTRA_HW_FRAMES,
        offsets.extra_hw_frames,
    )?;
    // SAFETY: `device_slot` is verified null and pointer-aligned; `libavcodec` takes ownership
    // of the `AVBufferRef*` and releases it in `avcodec_free_context`.
    unsafe {
        *ctx.byte_add(offsets.hw_device_ctx).cast::<*mut c_void>() = device_ref.into_raw();
    }
    Ok(offsets)
}

fn set_and_verify_ctx_int(
    vaapi: &VaapiApi,
    ctx: *mut c_void,
    name: &CStr,
    value: i64,
    offset: usize,
) -> Result<(), AvcodecError> {
    // SAFETY: `ctx` is an unopened `AVCodecContext` and `name` is a static C string.
    let status = unsafe { (vaapi.opt_set_int)(ctx, name.as_ptr(), value, 0) };
    if status < 0 {
        return Err(AvcodecError::Call {
            what: "av_opt_set_int",
            code: status,
        });
    }
    // SAFETY: confirms `av_opt_set_int` wrote to the exact discovered byte offset.
    let observed = unsafe { *ctx.byte_add(offset).cast::<c_int>() };
    if i64::from(observed) != value {
        return Err(AvcodecError::Unavailable(format!(
            "AVCodecContext option '{}' offset mismatch ({observed} != {value})",
            name.to_string_lossy()
        )));
    }
    Ok(())
}

pub(crate) fn parse_va_surface_id(ptr: *mut u8) -> Option<u32> {
    let id = u32::try_from(ptr.addr()).ok()?;
    (id != VA_INVALID_SURFACE).then_some(id)
}

#[cfg(test)]
pub(crate) fn probe_live_hw_context_offsets() -> Result<HwContextOffsets, AvcodecError> {
    let (api, vaapi) = load_vaapi_api()?;
    // SAFETY: allocates a temporary context without opening any codec.
    let mut ctx = unsafe { (api.alloc_context3)(ptr::null()) };
    if ctx.is_null() {
        return Err(AvcodecError::Call {
            what: "avcodec_alloc_context3",
            code: -libc::ENOMEM,
        });
    }
    let result = discover_hw_context_offsets(vaapi, ctx);
    // SAFETY: frees the temporary context.
    unsafe { (api.free_context)(&raw mut ctx) };
    result
}
