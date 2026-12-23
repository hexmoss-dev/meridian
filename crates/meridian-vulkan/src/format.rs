//! DRM fourcc codes as Vulkan formats.

use ash::vk;

/// A buffer format as Vulkan reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    pub fourcc: u32,
    pub vk: vk::Format,
    /// False for the X formats, whose fourth channel is padding: sampled,
    /// it reads as opaque.
    pub alpha: bool,
    /// Luma and chroma in planes of their own, read through a conversion:
    /// only ever in a dmabuf.
    pub yuv: bool,
}

/// The equations a YUV buffer's colors were turned into it by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Matrix {
    Bt601,
    #[default]
    Bt709,
    Bt2020,
}

/// How a YUV buffer holds its colors. One that does not say is taken to be
/// BT.709 in limited range, as video made for today's screens is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Encoding {
    pub matrix: Matrix,
    pub full_range: bool,
}

impl Encoding {
    pub(crate) fn planes_block(self, bits: i32) -> [f32; 8] {
        // Samples of more than eight bits sit at the top of sixteen.
        let stored = if bits > 8 { 16 } else { 8 };
        let code = (2f32.powi(stored) - 1.0) / 2f32.powi(stored - bits);
        let (luma, chroma) = if self.full_range {
            let most = 2f32.powi(bits) - 1.0;
            (
                (code / most, 0.0),
                (code / most, -2f32.powi(bits - 1) / most),
            )
        } else {
            let step = 2f32.powi(bits - 8);
            (
                (code / (219.0 * step), -16.0 / 219.0),
                (code / (224.0 * step), -128.0 / 224.0),
            )
        };
        let (kr, kb) = match self.matrix {
            Matrix::Bt601 => (0.299, 0.114),
            Matrix::Bt709 => (0.2126, 0.0722),
            Matrix::Bt2020 => (0.2627, 0.0593),
        };
        let kg = 1.0 - kr - kb;
        [
            luma.0,
            luma.1,
            chroma.0,
            chroma.1,
            2.0 * (1.0 - kr),
            2.0 * (1.0 - kb) * kb / kg,
            2.0 * (1.0 - kr) * kr / kg,
            2.0 * (1.0 - kb),
        ]
    }
}

const fn fourcc(code: [u8; 4]) -> u32 {
    u32::from_le_bytes(code)
}

const NV12: u32 = fourcc(*b"NV12");
const P010: u32 = fourcc(*b"P010");
const R8: u32 = fourcc(*b"R8  ");
const GR88: u32 = fourcc(*b"GR88");
const R16: u32 = fourcc(*b"R16 ");
const GR32: u32 = fourcc(*b"GR32");

/// The DRM formats are little-endian words; Vulkan's packed formats are
/// named from the high bits down, its byte formats from the low byte up.
/// Those clients hand in come first; the rest are Meridian's own.
const FORMATS: [Format; 16] = [
    Format {
        fourcc: fourcc(*b"AR24"),
        vk: vk::Format::B8G8R8A8_UNORM,
        alpha: true,
        yuv: false,
    },
    Format {
        fourcc: fourcc(*b"XR24"),
        vk: vk::Format::B8G8R8A8_UNORM,
        alpha: false,
        yuv: false,
    },
    Format {
        fourcc: fourcc(*b"AB24"),
        vk: vk::Format::R8G8B8A8_UNORM,
        alpha: true,
        yuv: false,
    },
    Format {
        fourcc: fourcc(*b"XB24"),
        vk: vk::Format::R8G8B8A8_UNORM,
        alpha: false,
        yuv: false,
    },
    Format {
        fourcc: fourcc(*b"AR30"),
        vk: vk::Format::A2R10G10B10_UNORM_PACK32,
        alpha: true,
        yuv: false,
    },
    Format {
        fourcc: fourcc(*b"XR30"),
        vk: vk::Format::A2R10G10B10_UNORM_PACK32,
        alpha: false,
        yuv: false,
    },
    Format {
        fourcc: fourcc(*b"AB30"),
        vk: vk::Format::A2B10G10R10_UNORM_PACK32,
        alpha: true,
        yuv: false,
    },
    Format {
        fourcc: fourcc(*b"XB30"),
        vk: vk::Format::A2B10G10R10_UNORM_PACK32,
        alpha: false,
        yuv: false,
    },
    Format {
        fourcc: fourcc(*b"AB4H"),
        vk: vk::Format::R16G16B16A16_SFLOAT,
        alpha: true,
        yuv: false,
    },
    Format {
        fourcc: fourcc(*b"XB4H"),
        vk: vk::Format::R16G16B16A16_SFLOAT,
        alpha: false,
        yuv: false,
    },
    Format {
        fourcc: NV12,
        vk: vk::Format::G8_B8R8_2PLANE_420_UNORM,
        alpha: false,
        yuv: true,
    },
    // As NV12, ten bits a sample in the top of sixteen.
    Format {
        fourcc: P010,
        vk: vk::Format::G10X6_B10X6R10X6_2PLANE_420_UNORM_3PACK16,
        alpha: false,
        yuv: true,
    },
    // One channel of coverage, as glyphs and icons are rasterized into, or
    // NV12's luma taken in by itself.
    Format {
        fourcc: R8,
        vk: vk::Format::R8_UNORM,
        alpha: false,
        yuv: false,
    },
    // The other planes of a YUV buffer taken in one by one, where the GPU
    // reads no image of it whole.
    Format {
        fourcc: GR88,
        vk: vk::Format::R8G8_UNORM,
        alpha: false,
        yuv: false,
    },
    Format {
        fourcc: R16,
        vk: vk::Format::R16_UNORM,
        alpha: false,
        yuv: false,
    },
    Format {
        fourcc: GR32,
        vk: vk::Format::R16G16_UNORM,
        alpha: false,
        yuv: false,
    },
];

/// Every format Meridian draws that clients may hand in.
pub const FOURCCS: [u32; 12] = {
    let mut fourccs = [0; 12];
    let mut at = 0;
    while at < fourccs.len() {
        fourccs[at] = FORMATS[at].fourcc;
        at += 1;
    }
    fourccs
};

/// The Vulkan format a buffer of `fourcc` is read as, if Meridian draws it.
pub fn format_of(fourcc: u32) -> Option<Format> {
    FORMATS
        .iter()
        .copied()
        .find(|format| format.fourcc == fourcc)
}

pub(crate) fn planes_of(code: u32) -> Option<(u32, u32, i32)> {
    match code {
        NV12 => Some((R8, GR88, 8)),
        P010 => Some((R16, GR32, 10)),
        _ => None,
    }
}

pub(crate) fn dither_step(format: vk::Format) -> f32 {
    match format {
        vk::Format::A2B10G10R10_UNORM_PACK32
        | vk::Format::A2R10G10B10_UNORM_PACK32
        | vk::Format::R16G16B16A16_SFLOAT => 1.0 / 1023.0,
        _ => 1.0 / 255.0,
    }
}

impl Format {
    /// How the image is viewed: the padding of an X format read as opaque.
    /// YUV has no alpha to hide, and Vulkan allows no other view of it.
    pub fn components(self) -> vk::ComponentMapping {
        let alpha = if self.alpha || self.yuv {
            vk::ComponentSwizzle::IDENTITY
        } else {
            vk::ComponentSwizzle::ONE
        };
        vk::ComponentMapping::default().a(alpha)
    }

    pub fn bytes_per_pixel(self) -> usize {
        match self.vk {
            vk::Format::R16G16B16A16_SFLOAT => 8,
            vk::Format::R8_UNORM => 1,
            // NV12's is one and a half, rounded up: only ever a count of what
            // is held.
            vk::Format::R8G8_UNORM
            | vk::Format::R16_UNORM
            | vk::Format::G8_B8R8_2PLANE_420_UNORM => 2,
            vk::Format::G10X6_B10X6R10X6_2PLANE_420_UNORM_3PACK16 => 3,
            _ => 4,
        }
    }
}

#[cfg(test)]
mod tests;
