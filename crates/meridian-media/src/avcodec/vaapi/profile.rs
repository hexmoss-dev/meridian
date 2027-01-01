use std::{
    ffi::{c_int, c_void},
    fs::{File, OpenOptions},
    os::fd::AsRawFd,
    path::Path,
    ptr,
    sync::OnceLock,
};

use libloading::Library;

const VA_STATUS_SUCCESS: c_int = 0;
const VA_ENTRYPOINT_VLD: c_int = 1;

// Caps profile allocations against a misbehaving driver (va.h defines ~41 profiles).
const MAX_VA_PROFILES: usize = 256;
// Caps entrypoint allocations against a misbehaving driver (va.h defines ~14 entrypoints).
const MAX_VA_ENTRYPOINTS: usize = 64;

const VA_PROFILES_MPEG2: &[c_int] = &[0, 1];
const VA_PROFILES_H264: &[c_int] = &[5, 6, 7, 13, 15, 16, 36, 40];
const VA_PROFILES_VC1: &[c_int] = &[8, 9, 10];
const VA_PROFILES_MJPEG: &[c_int] = &[12];
const VA_PROFILES_VP8: &[c_int] = &[14];
const VA_PROFILES_HEVC: &[c_int] = &[17, 18, 23, 24, 25, 26, 27, 28, 29, 30, 31, 34];
const VA_PROFILES_VP9: &[c_int] = &[19, 20, 21, 22];
const VA_PROFILES_AV1: &[c_int] = &[32, 33, 39];

struct LibvaApi {
    _libva: Library,
    _libva_drm: Library,
    get_display_drm: unsafe extern "C" fn(c_int) -> *mut c_void,
    initialize: unsafe extern "C" fn(*mut c_void, *mut c_int, *mut c_int) -> c_int,
    terminate: unsafe extern "C" fn(*mut c_void) -> c_int,
    max_num_profiles: unsafe extern "C" fn(*mut c_void) -> c_int,
    query_config_profiles: unsafe extern "C" fn(*mut c_void, *mut c_int, *mut c_int) -> c_int,
    max_num_entrypoints: unsafe extern "C" fn(*mut c_void) -> c_int,
    query_config_entrypoints:
        unsafe extern "C" fn(*mut c_void, c_int, *mut c_int, *mut c_int) -> c_int,
    set_error_callback:
        Option<unsafe extern "C" fn(*mut c_void, *const c_void, *mut c_void) -> *const c_void>,
    set_info_callback:
        Option<unsafe extern "C" fn(*mut c_void, *const c_void, *mut c_void) -> *const c_void>,
}

static LIBVA: OnceLock<Option<LibvaApi>> = OnceLock::new();

fn load_libva() -> Option<&'static LibvaApi> {
    LIBVA
        .get_or_init(|| {
            // SAFETY: loads system shared libraries by pinned SONAME (`libva` ABI 2).
            let libva = unsafe { Library::new("libva.so.2") }.ok()?;
            // SAFETY: loads system shared library by pinned SONAME (`libva-drm` ABI 2).
            let libva_drm = unsafe { Library::new("libva-drm.so.2") }.ok()?;
            // SAFETY: symbol signatures match `va/va.h` and `va/va_drm.h` for `libva.so.2`.
            unsafe {
                let get_display_drm = *libva_drm.get(b"vaGetDisplayDRM\0").ok()?;
                let initialize = *libva.get(b"vaInitialize\0").ok()?;
                let terminate = *libva.get(b"vaTerminate\0").ok()?;
                let max_num_profiles = *libva.get(b"vaMaxNumProfiles\0").ok()?;
                let query_config_profiles = *libva.get(b"vaQueryConfigProfiles\0").ok()?;
                let max_num_entrypoints = *libva.get(b"vaMaxNumEntrypoints\0").ok()?;
                let query_config_entrypoints = *libva.get(b"vaQueryConfigEntrypoints\0").ok()?;
                let set_error_callback = libva.get(b"vaSetErrorCallback\0").ok().map(|s| *s);
                let set_info_callback = libva.get(b"vaSetInfoCallback\0").ok().map(|s| *s);
                Some(LibvaApi {
                    _libva: libva,
                    _libva_drm: libva_drm,
                    get_display_drm,
                    initialize,
                    terminate,
                    max_num_profiles,
                    query_config_profiles,
                    max_num_entrypoints,
                    query_config_entrypoints,
                    set_error_callback,
                    set_info_callback,
                })
            }
        })
        .as_ref()
}

struct VaDisplayGuard {
    api: &'static LibvaApi,
    dpy: *mut c_void,
    _file: File,
}

impl Drop for VaDisplayGuard {
    fn drop(&mut self) {
        // SAFETY: `dpy` is owned by this guard and `_file` stays open until after `Drop::drop`.
        let _ = unsafe { (self.api.terminate)(self.dpy) };
    }
}

pub(crate) fn va_profiles_for_codec_name(name: &str) -> Option<&'static [c_int]> {
    match name {
        "h264" => Some(VA_PROFILES_H264),
        "hevc" => Some(VA_PROFILES_HEVC),
        "vp8" => Some(VA_PROFILES_VP8),
        "vp9" => Some(VA_PROFILES_VP9),
        "av1" => Some(VA_PROFILES_AV1),
        "mpeg2video" => Some(VA_PROFILES_MPEG2),
        "vc1" => Some(VA_PROFILES_VC1),
        "mjpeg" => Some(VA_PROFILES_MJPEG),
        _ => None,
    }
}

pub(crate) fn select_vld_profile(
    advertised: &[c_int],
    wanted: &[c_int],
    mut has_vld: impl FnMut(c_int) -> bool,
) -> bool {
    advertised
        .iter()
        .copied()
        .any(|profile| wanted.contains(&profile) && has_vld(profile))
}

fn open_drm_node(path: &Path) -> Option<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .or_else(|_| File::open(path))
        .ok()
}

fn profile_has_vld(
    api: &LibvaApi,
    dpy: *mut c_void,
    profile: c_int,
    entrypoints: &mut [c_int],
) -> bool {
    let mut count: c_int = 0;
    // SAFETY: `dpy` is initialized and `entrypoints` holds at least `vaMaxNumEntrypoints` slots.
    let status = unsafe {
        (api.query_config_entrypoints)(dpy, profile, entrypoints.as_mut_ptr(), &raw mut count)
    };
    if status != VA_STATUS_SUCCESS {
        return false;
    }
    let valid = usize::try_from(count).unwrap_or(0).min(entrypoints.len());
    entrypoints[..valid].contains(&VA_ENTRYPOINT_VLD)
}

fn query_vld_support(api: &LibvaApi, dpy: *mut c_void, wanted: &[c_int]) -> bool {
    // SAFETY: `dpy` is initialized.
    let max_profiles = unsafe { (api.max_num_profiles)(dpy) };
    // SAFETY: `dpy` is initialized.
    let max_entrypoints = unsafe { (api.max_num_entrypoints)(dpy) };
    let Ok(profile_cap) = usize::try_from(max_profiles).map(|n| n.min(MAX_VA_PROFILES)) else {
        return false;
    };
    let Ok(ep_cap) = usize::try_from(max_entrypoints).map(|n| n.min(MAX_VA_ENTRYPOINTS)) else {
        return false;
    };
    if profile_cap == 0 || ep_cap == 0 {
        return false;
    }
    let mut profiles = vec![0 as c_int; profile_cap];
    let mut num_profiles: c_int = 0;
    // SAFETY: `profiles` holds `profile_cap` elements matching `vaMaxNumProfiles`.
    let status =
        unsafe { (api.query_config_profiles)(dpy, profiles.as_mut_ptr(), &raw mut num_profiles) };
    if status != VA_STATUS_SUCCESS {
        return false;
    }
    let valid_profiles = usize::try_from(num_profiles)
        .unwrap_or(0)
        .min(profiles.len());
    let mut entrypoints = vec![0 as c_int; ep_cap];
    select_vld_profile(&profiles[..valid_profiles], wanted, |profile| {
        profile_has_vld(api, dpy, profile, &mut entrypoints)
    })
}

pub(super) fn node_supports_codec(path: &Path, codec_name: &str) -> Option<bool> {
    let wanted = va_profiles_for_codec_name(codec_name)?;
    let api = load_libva()?;
    let file = open_drm_node(path)?;
    // SAFETY: `file` stays open inside `VaDisplayGuard` until after `vaTerminate`.
    let dpy = unsafe { (api.get_display_drm)(file.as_raw_fd()) };
    if dpy.is_null() {
        return Some(false);
    }
    let guard = VaDisplayGuard {
        api,
        dpy,
        _file: file,
    };
    if let Some(set_err) = api.set_error_callback {
        // SAFETY: `NULL` disables default stderr logging on this display.
        unsafe { set_err(guard.dpy, ptr::null(), ptr::null_mut()) };
    }
    if let Some(set_info) = api.set_info_callback {
        // SAFETY: `NULL` disables default info logging on this display.
        unsafe { set_info(guard.dpy, ptr::null(), ptr::null_mut()) };
    }
    let (mut major, mut minor): (c_int, c_int) = (0, 0);
    // SAFETY: `guard.dpy` is a non-null `VADisplay` returned by `vaGetDisplayDRM`.
    if unsafe { (api.initialize)(guard.dpy, &raw mut major, &raw mut minor) } != VA_STATUS_SUCCESS {
        return Some(false);
    }
    Some(query_vld_support(api, guard.dpy, wanted))
}
