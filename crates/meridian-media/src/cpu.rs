//! H.264 on the CPU through openh264, for machines without hardware encode or
//! decode: the system's library, as Cisco builds it, loaded when needed.

#![expect(
    unsafe_code,
    reason = "openh264 is loaded from a library of the system's"
)]

use std::{ffi::c_void, sync::OnceLock, time::Duration};

use openh264::{
    OpenH264API, Timestamp,
    decoder::{Decoder, DecoderConfig},
    encoder::{
        BitRate, Complexity, Encoder, EncoderConfig, FrameRate, FrameType, IntraFramePeriod,
        QpRange, RateControlMode, UsageType, VuiConfig,
    },
    formats::YUVSource,
};

use crate::{
    Encoded, Quality,
    container::VideoCodec,
    nal::{self, Codec, ParameterSets},
    place::Place,
    planes::{Chroma, Colour, Plane, Planes, Siting},
    vpx::{VpxCodec, VpxEncoder},
};

/// The largest picture openh264 encodes, either way round.
pub const LARGEST: (u32, u32) = (3840, 2160);
const LIBRARIES: [&str; 3] = ["libopenh264.so.8", "libopenh264.so.7", "libopenh264.so"];

#[derive(Debug, thiserror::Error)]
pub enum CpuError {
    #[error("cannot load libopenh264: {0}")]
    Load(String),
    #[error("software encoder failed: {0}")]
    Encode(String),
}

/// Whether a compatible `libopenh264` shared library can be loaded on this machine.
pub fn available() -> bool {
    static FOUND: OnceLock<bool> = OnceLock::new();
    *FOUND.get_or_init(|| load_api().is_ok())
}

#[repr(C)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Openh264Version {
    major: u32,
    minor: u32,
    revision: u32,
    reserved: u32,
}

fn is_supported_openh264_version(major: u32, minor: u32) -> bool {
    // OpenH264 2.3..=2.6 (`libopenh264.so.7` and `libopenh264.so.8`) share the
    // `SEncParamExt` and vtable ABI expected by `openh264-sys2`.
    major == 2 && (3..=6).contains(&minor)
}

fn validate_openh264_library(path: &str) -> Result<(), String> {
    // SAFETY: loading `libopenh264` has no unsafe static initialization side effects.
    let library = unsafe { libloading::Library::new(path) }.map_err(|err| err.to_string())?;
    for symbol in [
        b"WelsCreateSVCEncoder\0".as_slice(),
        b"WelsDestroySVCEncoder\0",
        b"WelsCreateDecoder\0",
        b"WelsDestroyDecoder\0",
        b"WelsGetDecoderCapability\0",
        b"WelsGetCodecVersionEx\0",
    ] {
        // SAFETY: resolving a C symbol address without calling it.
        unsafe { library.get::<*const c_void>(symbol) }.map_err(|err| err.to_string())?;
    }
    // SAFETY: `WelsGetCodecVersionEx` fills a 4-`u32` `Openh264Version` struct.
    let version = unsafe {
        let get_version: libloading::Symbol<'_, unsafe extern "C" fn(*mut Openh264Version)> =
            library
                .get(b"WelsGetCodecVersionEx\0")
                .map_err(|err| err.to_string())?;
        let mut version = Openh264Version::default();
        get_version(&raw mut version);
        version
    };
    if !is_supported_openh264_version(version.major, version.minor) {
        return Err(format!(
            "unsupported OpenH264 ABI version {}.{}",
            version.major, version.minor
        ));
    }
    Ok(())
}

fn load_api_from(candidates: &[&str]) -> Result<OpenH264API, CpuError> {
    let mut tried = Vec::new();
    for &name in candidates {
        if let Err(reason) = validate_openh264_library(name) {
            tried.push(format!("{name}: {reason}"));
            continue;
        }
        // SAFETY: `validate_openh264_library` confirmed every required symbol
        // and verified a compatible OpenH264 2.3..=2.6 ABI version on `name`.
        match unsafe { OpenH264API::from_blob_path_unchecked(name) } {
            Ok(api) => return Ok(api),
            Err(error) => tried.push(format!("{name}: {error}")),
        }
    }
    Err(CpuError::Load(tried.join("; ")))
}

fn load_api() -> Result<OpenH264API, CpuError> {
    load_api_from(&LIBRARIES)
}

pub struct Openh264 {
    encoder: Encoder,
    size: (u32, u32),
    rate: u32,
    sets: ParameterSets,
    u: Vec<u8>,
    v: Vec<u8>,
}

struct Picture<'a> {
    size: (u32, u32),
    stride: usize,
    y: &'a [u8],
    u: &'a [u8],
    v: &'a [u8],
}

impl YUVSource for Picture<'_> {
    fn dimensions(&self) -> (usize, usize) {
        (self.size.0 as usize, self.size.1 as usize)
    }

    fn strides(&self) -> (usize, usize, usize) {
        let chroma = self.size.0 as usize / 2;
        (self.stride, chroma, chroma)
    }

    fn y(&self) -> &[u8] {
        self.y
    }

    fn u(&self) -> &[u8] {
        self.u
    }

    fn v(&self) -> &[u8] {
        self.v
    }
}

impl Openh264 {
    /// An encoder of pictures `size` large, at most `rate` a second, at a fixed
    /// quantizer for `quality`.
    ///
    /// # Errors
    /// When the library is missing or refuses the size.
    pub fn new(size: (u32, u32), quality: Quality, rate: u32) -> Result<Self, CpuError> {
        let api = load_api()?;
        let qp = match quality {
            Quality::High => 20,
            Quality::Standard => 26,
        };
        let threads = std::thread::available_parallelism().map_or(1, |count| count.get().min(8));
        let config = EncoderConfig::new()
            .usage_type(UsageType::ScreenContentRealTime)
            .rate_control_mode(RateControlMode::Off)
            .qp(QpRange::new(qp, qp))
            .skip_frames(false)
            .max_frame_rate(FrameRate::from_hz(rate as f32))
            .complexity(Complexity::Low)
            .intra_frame_period(IntraFramePeriod::from_num_frames(0))
            .num_threads(u16::try_from(threads).unwrap_or(1))
            .vui(VuiConfig::bt709());
        let encoder = Encoder::with_api_config(api, config)
            .map_err(|error| CpuError::Encode(error.to_string()))?;
        let chroma = (size.0 / 2 * size.1 / 2) as usize;
        Ok(Self {
            encoder,
            size,
            rate,
            sets: ParameterSets::default(),
            u: vec![0; chroma],
            v: vec![0; chroma],
        })
    }

    /// An encoder of pictures `size` large, targeting `bits` a second for
    /// streaming.
    ///
    /// # Errors
    /// When the library is missing or refuses the size.
    pub fn new_bitrate(size: (u32, u32), bits: u64, rate: u32) -> Result<Self, CpuError> {
        let encoder = make_bitrate_encoder(bits, rate)?;
        let chroma = (size.0 / 2 * size.1 / 2) as usize;
        Ok(Self {
            encoder,
            size,
            rate,
            sets: ParameterSets::default(),
            u: vec![0; chroma],
            v: vec![0; chroma],
        })
    }

    /// Updates the target bitrate for subsequent pictures.
    pub fn set_rate(&mut self, bits: u64) {
        if let Ok(encoder) = make_bitrate_encoder(bits, self.rate) {
            self.encoder = encoder;
        }
    }

    /// Encodes NV12 in rows `stride` wide, luma then chroma, as the GPU
    /// read it back, starting a picture decoded on its own when `key`.
    /// Returns the Annex B stream and whether it is a keyframe.
    ///
    /// # Errors
    /// When openh264 fails.
    pub fn encode_annex_b(
        &mut self,
        nv12: &[u8],
        stride: usize,
        coded_height: usize,
        at: Duration,
        key: bool,
    ) -> Result<(Vec<u8>, bool), CpuError> {
        let (width, height) = (self.size.0 as usize, self.size.1 as usize);
        let chroma = &nv12[stride * coded_height..];
        for (row, (u, v)) in self
            .u
            .chunks_exact_mut(width / 2)
            .zip(self.v.chunks_exact_mut(width / 2))
            .enumerate()
        {
            let pairs = &chroma[row * stride..row * stride + width];
            for (index, pair) in pairs.as_chunks::<2>().0.iter().enumerate() {
                u[index] = pair[0];
                v[index] = pair[1];
            }
        }
        let picture = Picture {
            size: self.size,
            stride,
            y: &nv12[..stride * height],
            u: &self.u,
            v: &self.v,
        };
        if key {
            self.encoder.force_intra_frame();
        }
        let millis = u64::try_from(at.as_millis()).unwrap_or(u64::MAX);
        let stream = self
            .encoder
            .encode_at(&picture, Timestamp::from_millis(millis))
            .map_err(|error| CpuError::Encode(error.to_string()))?;
        let key = matches!(stream.frame_type(), FrameType::IDR | FrameType::I);
        let stream = stream.to_vec();
        self.sets.hear(Codec::H264, &stream);
        Ok((stream, key))
    }

    /// Encodes NV12 into an MP4 sample, as `meridian-recorder` writes it.
    ///
    /// # Errors
    /// When openh264 fails.
    pub fn encode(
        &mut self,
        nv12: &[u8],
        stride: usize,
        coded_height: usize,
        at: Duration,
        key: bool,
    ) -> Result<Encoded, CpuError> {
        let (stream, key) = self.encode_annex_b(nv12, stride, coded_height, at, key)?;
        Ok(Encoded {
            sample: nal::sample(Codec::H264, &stream),
            key,
        })
    }

    /// The `avcC` record, once the first picture is encoded.
    pub fn config(&self) -> Option<Vec<u8>> {
        self.sets.config(Codec::H264)
    }
}

/// Software video encoder preferring `OpenH264` H.264 and falling back to
/// runtime-loaded `libvpx` VP9 when `libopenh264` is absent.
pub enum CpuEncoder {
    H264(Box<Openh264>),
    Vp9 {
        encoder: Box<VpxEncoder>,
        frame_index: i64,
        config: Vec<u8>,
    },
}

impl CpuEncoder {
    /// Opens a software encoder for `size`, trying `OpenH264` first and falling
    /// back to `libvpx` VP9 when no compatible `libopenh264` library is present.
    ///
    /// # Errors
    /// When neither `OpenH264` nor `libvpx` VP9 can be opened for `size`.
    pub fn new(size: (u32, u32), quality: Quality, rate: u32) -> Result<Self, CpuError> {
        match Openh264::new(size, quality, rate) {
            Ok(encoder) => Ok(Self::H264(Box::new(encoder))),
            Err(CpuError::Load(h264_error)) => {
                tracing::warn!(
                    "openh264 unavailable ({h264_error}); falling back to VP9 software encoding"
                );
                Self::new_vp9(size, quality, rate).map_err(|vpx_error| {
                    CpuError::Load(format!("openh264: {h264_error}; libvpx: {vpx_error}"))
                })
            }
            Err(error) => Err(error),
        }
    }

    /// Opens a `libvpx` VP9 software encoder for `size`.
    ///
    /// # Errors
    /// When `libvpx` cannot be loaded or rejects `size`.
    pub fn new_vp9(size: (u32, u32), quality: Quality, rate: u32) -> Result<Self, CpuError> {
        let bitrate = vp9_bitrate(size, quality, rate);
        let encoder = VpxEncoder::new(VpxCodec::Vp9, size.0, size.1, rate, bitrate)
            .map_err(|error| CpuError::Encode(error.to_string()))?;
        Ok(Self::Vp9 {
            encoder: Box::new(encoder),
            frame_index: 0,
            config: vp9_codec_config(size, rate),
        })
    }

    #[must_use]
    pub fn codec(&self) -> VideoCodec {
        match self {
            Self::H264(_) => VideoCodec::H264,
            Self::Vp9 { .. } => VideoCodec::Vp9,
        }
    }

    /// Encodes NV12 into an MP4 sample (`avc1` length-prefixed NALs or raw VP9 frame).
    ///
    /// # Errors
    /// When the software encoder fails.
    pub fn encode(
        &mut self,
        nv12: &[u8],
        stride: usize,
        coded_height: usize,
        at: Duration,
        key: bool,
    ) -> Result<Encoded, CpuError> {
        match self {
            Self::H264(encoder) => encoder.encode(nv12, stride, coded_height, at, key),
            Self::Vp9 {
                encoder,
                frame_index,
                ..
            } => {
                let pts = *frame_index;
                *frame_index = frame_index.saturating_add(1);
                let (sample, key) = encoder
                    .encode_nv12(nv12, stride, coded_height, pts, key)
                    .map_err(|error| CpuError::Encode(error.to_string()))?;
                Ok(Encoded { sample, key })
            }
        }
    }

    /// The `avcC` or `vpcC` box payload for the MP4 sample entry.
    #[must_use]
    pub fn config(&self) -> Option<Vec<u8>> {
        match self {
            Self::H264(encoder) => encoder.config(),
            Self::Vp9 { config, .. } => Some(config.clone()),
        }
    }
}

fn vp9_bitrate((width, height): (u32, u32), quality: Quality, rate: u32) -> u32 {
    let pixels = u64::from(width).saturating_mul(u64::from(height));
    let fps = u64::from(rate.clamp(1, 60));
    let (divisor, min_bps, max_bps) = match quality {
        Quality::High => (8, 1_000_000u64, 50_000_000u64),
        Quality::Standard => (16, 500_000u64, 25_000_000u64),
    };
    let bits = pixels.saturating_mul(fps) / divisor;
    u32::try_from(bits.clamp(min_bps, max_bps)).unwrap_or(u32::MAX)
}

fn vp9_level((width, height): (u32, u32), rate: u32) -> u8 {
    const LEVELS: [(u64, u64, u8); 9] = [
        (36_864, 829_440, 10),
        (73_728, 2_764_800, 11),
        (122_880, 4_608_000, 20),
        (245_760, 9_216_000, 21),
        (552_960, 20_736_000, 30),
        (983_040, 36_864_000, 31),
        (2_228_224, 83_558_400, 40),
        (2_228_224, 160_432_128, 41),
        (8_912_896, 311_951_360, 50),
    ];
    let luma_size = u64::from(width).saturating_mul(u64::from(height));
    let luma_rate = luma_size.saturating_mul(u64::from(rate.max(1)));
    LEVELS
        .iter()
        .find(|&&(max_size, max_rate, _)| luma_size <= max_size && luma_rate <= max_rate)
        .map_or(51, |&(_, _, level)| level)
}

/// ISO BMFF `vpcC` full-box body (version 1, profile 0, 8-bit 4:2:0, BT.709 limited range).
fn vp9_codec_config(size: (u32, u32), rate: u32) -> Vec<u8> {
    vec![1, 0, 0, 0, 0, vp9_level(size, rate), 0x80, 1, 1, 1, 0, 0]
}

fn make_bitrate_encoder(bits: u64, rate: u32) -> Result<Encoder, CpuError> {
    let api = load_api()?;
    let threads = std::thread::available_parallelism().map_or(1, |count| count.get().min(8));
    let bps = u32::try_from(bits.clamp(250_000, u64::from(u32::MAX))).unwrap_or(u32::MAX);
    let config = EncoderConfig::new()
        .usage_type(UsageType::ScreenContentRealTime)
        .rate_control_mode(RateControlMode::Bitrate)
        .bitrate(BitRate::from_bps(bps))
        .qp(QpRange::new(12, 42))
        .skip_frames(false)
        .max_frame_rate(FrameRate::from_hz(rate.max(1) as f32))
        .complexity(Complexity::Low)
        .intra_frame_period(IntraFramePeriod::from_num_frames(0))
        .num_threads(u16::try_from(threads).unwrap_or(1))
        .vui(VuiConfig::bt601());
    Encoder::with_api_config(api, config).map_err(|error| CpuError::Encode(error.to_string()))
}

/// Decodes H.264 on the CPU through openh264.
pub struct Openh264Decoder {
    decoder: Decoder,
}

impl Openh264Decoder {
    /// # Errors
    /// When `libopenh264.so.8` cannot be loaded or initialized.
    pub fn new() -> Result<Self, CpuError> {
        let api = load_api()?;
        let decoder = Decoder::with_api_config(api, DecoderConfig::new())
            .map_err(|error| CpuError::Encode(error.to_string()))?;
        Ok(Self { decoder })
    }

    /// Decodes an Annex B H.264 picture and invokes `on_frame` with its 8-bit
    /// 4:2:0 YUV planes when a picture is produced.
    ///
    /// # Errors
    /// When openh264 fails to decode.
    pub fn decode_planes<T, E>(
        &mut self,
        picture: &[u8],
        on_frame: impl FnOnce(&Planes<'_>) -> Result<T, E>,
    ) -> Result<Option<Result<T, E>>, CpuError> {
        let Some(yuv) = self
            .decoder
            .decode(picture)
            .map_err(|error| CpuError::Encode(error.to_string()))?
        else {
            return Ok(None);
        };
        let (width, height) = yuv.dimensions();
        let (y_stride, u_stride, v_stride) = yuv.strides();
        let chroma_w = width.div_ceil(2) as u32;
        let chroma_h = height.div_ceil(2) as u32;
        let planes = Planes {
            luma: Plane {
                samples: yuv.y(),
                stride: y_stride,
                width: width as u32,
                height: height as u32,
            },
            chroma: Some([
                Plane {
                    samples: yuv.u(),
                    stride: u_stride,
                    width: chroma_w,
                    height: chroma_h,
                },
                Plane {
                    samples: yuv.v(),
                    stride: v_stride,
                    width: chroma_w,
                    height: chroma_h,
                },
            ]),
            layout: Chroma::Half,
            depth: 8,
            siting: Siting::Left,
            colour: Colour {
                matrix: 6,
                ..Colour::default()
            },
        };
        Ok(Some(on_frame(&planes)))
    }
}

/// Turns BGRX `size` pixels large into NV12 `coded` large, as the shader
/// does, using nearest-neighbor sampling without blending.
pub fn convert(bgrx: &[u8], size: (u32, u32), place: &Place, coded: (u32, u32), nv12: &mut [u8]) {
    let (width, height) = (coded.0 as usize, coded.1 as usize);
    let colour = |x: u32, y: u32| -> [f64; 3] {
        if x >= place.size[0] || y >= place.size[1] {
            return [0.0; 3];
        }
        let (source_x, source_y) = place.source_of((x, y), size);
        if source_x < 0.0 || source_y < 0.0 {
            return [0.0; 3];
        }
        let (source_x, source_y) = (source_x as u32, source_y as u32);
        if source_x >= size.0 || source_y >= size.1 {
            return [0.0; 3];
        }
        let at = ((source_y * size.0 + source_x) * 4) as usize;
        let channel = |offset: usize| f64::from(bgrx[at + offset]) / 255.0;
        [channel(2), channel(1), channel(0)]
    };
    let luma = |[red, green, blue]: [f64; 3]| 0.2126 * red + 0.7152 * green + 0.0722 * blue;
    let byte = |value: f64| value.round().clamp(0.0, 255.0) as u8;
    let (luma_plane, chroma_plane) = nv12.split_at_mut(width * height);
    for block_y in 0..height / 2 {
        for block_x in 0..width / 2 {
            let mut sum = [0.0; 3];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let (x, y) = (block_x * 2 + dx, block_y * 2 + dy);
                let rgb = colour(x as u32, y as u32);
                luma_plane[y * width + x] = byte(16.0 + 219.0 * luma(rgb));
                for (total, value) in sum.iter_mut().zip(rgb) {
                    *total += value / 4.0;
                }
            }
            let y = luma(sum);
            let at = block_y * width + block_x * 2;
            chroma_plane[at] = byte(128.0 + 224.0 * (sum[2] - y) / 1.8556);
            chroma_plane[at + 1] = byte(128.0 + 224.0 * (sum[0] - y) / 1.5748);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        container::VideoCodec,
        live::{LiveEncoderConfig, LiveVideoEncoder, supported_live_encoders},
    };

    #[test]
    fn openh264_decode_planes_handles_resolution_change() {
        if !supported_live_encoders().contains(&VideoCodec::H264) {
            return;
        }
        let mut decoder = Openh264Decoder::new().expect("openh264 opens");
        for (width, height) in [(64u32, 48u32), (96, 64)] {
            let mut encoder = LiveVideoEncoder::open(LiveEncoderConfig {
                codec: VideoCodec::H264,
                width,
                height,
                fps: 30,
                bitrate_bps: 250_000,
            })
            .expect("encoder opens");
            let rgba = vec![140u8; (width as usize) * (height as usize) * 4];
            let packet = encoder
                .encode_rgba(&rgba, (width as usize) * 4, std::time::Duration::ZERO)
                .expect("encode");
            let dims = decoder
                .decode_planes(&packet.data, |planes| {
                    Ok::<_, ()>((planes.luma.width, planes.luma.height, planes.depth))
                })
                .expect("decode_planes")
                .expect("frame produced")
                .expect("callback ok");
            assert_eq!(dims, (width, height, 8));
        }
    }

    #[test]
    fn openh264_abi_and_soname_probe_validate_candidates() {
        assert!(!is_supported_openh264_version(1, 8));
        assert!(!is_supported_openh264_version(2, 2));
        assert!(is_supported_openh264_version(2, 3));
        assert!(is_supported_openh264_version(2, 6));
        assert!(!is_supported_openh264_version(2, 7));
        assert!(!is_supported_openh264_version(3, 0));
        assert_eq!(
            LIBRARIES,
            ["libopenh264.so.8", "libopenh264.so.7", "libopenh264.so"]
        );
        assert!(load_api_from(&["libopenh264-does-not-exist.so.99"]).is_err());
        if available() {
            assert!(
                load_api_from(&["libopenh264-does-not-exist.so.99", "libopenh264.so.8"]).is_ok()
            );
        }
    }

    #[test]
    fn vp9_software_fallback_encodes_and_emits_vpcc_config() {
        if !crate::vpx::available() {
            return;
        }
        let mut encoder =
            CpuEncoder::new_vp9((64, 48), Quality::Standard, 30).expect("vp9 encoder");
        assert_eq!(encoder.codec(), VideoCodec::Vp9);
        let config = encoder.config().expect("vpcC payload");
        assert_eq!(config.len(), 12);
        assert_eq!(&config[..5], &[1, 0, 0, 0, 0]);
        assert_eq!(config[6], 0x80);

        let nv12 = vec![128u8; 64 * 48 * 3 / 2];
        let frame = encoder
            .encode(&nv12, 64, 48, Duration::ZERO, true)
            .expect("vp9 encode");
        assert!(frame.key);
        assert_ne!(frame.sample, b"");

        let mut decoder = crate::vpx::VpxDecoder::new(VpxCodec::Vp9).expect("vp9 decoder");
        let mut saw_picture = false;
        decoder
            .decode_each(&frame.sample, |planes| {
                assert_eq!((planes.luma.width, planes.luma.height), (64, 48));
                saw_picture = true;
                Ok(())
            })
            .expect("vp9 decode");
        assert!(saw_picture);
    }
}
