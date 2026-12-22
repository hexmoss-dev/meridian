//! Color spaces surfaces are drawn in, and how the GPU converts between
//! them: named primaries and transfer functions, luminances, and the
//! matrices from one set of primaries to another.

use glam::{DMat3, DVec3};

/// A point in CIE 1931 xy.
pub type Chromaticity = (f64, f64);

/// Where red, green, blue and white are.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Primaries {
    pub red: Chromaticity,
    pub green: Chromaticity,
    pub blue: Chromaticity,
    pub white: Chromaticity,
}

impl Primaries {
    /// Whether the four chromaticities form an invertible RGB-to-XYZ color
    /// space with finite Bradford white-point adaptation.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        let points = [self.red, self.green, self.blue, self.white];
        if !points
            .iter()
            .all(|&(x, y)| x.is_finite() && y.is_finite() && y > 1e-6)
        {
            return false;
        }
        let [r, g, b] = [self.red, self.green, self.blue].map(xyz);
        let basis = DMat3::from_cols(r, g, b);
        let det = basis.determinant();
        if !det.is_finite() || det.abs() <= 1e-9 {
            return false;
        }
        let scale = basis.inverse() * xyz(self.white);
        if !scale.is_finite() || scale.x <= 0.0 || scale.y <= 0.0 || scale.z <= 0.0 {
            return false;
        }
        let to_xyz = DMat3::from_cols(r * scale.x, g * scale.y, b * scale.z);
        let xyz_det = to_xyz.determinant();
        if !xyz_det.is_finite() || xyz_det.abs() <= 1e-9 {
            return false;
        }
        let white_lms = DMat3::from_cols_array(&BRADFORD) * xyz(self.white);
        white_lms.is_finite()
            && white_lms.x.abs() > 1e-9
            && white_lms.y.abs() > 1e-9
            && white_lms.z.abs() > 1e-9
    }
}

const BRADFORD: [f64; 9] = [
    0.8951, -0.7502, 0.0389, 0.2664, 1.7135, -0.0685, -0.1614, 0.0367, 1.0296,
];

const D65: Chromaticity = (0.3127, 0.3290);

/// BT.709, which sRGB shares.
pub const SRGB: Primaries = Primaries {
    red: (0.64, 0.33),
    green: (0.30, 0.60),
    blue: (0.15, 0.06),
    white: D65,
};

/// The named primaries, as color-management-v1 numbers them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NamedPrimaries {
    Srgb,
    PalM,
    Pal,
    Ntsc,
    GenericFilm,
    Bt2020,
    DciP3,
    DisplayP3,
    AdobeRgb,
}

impl NamedPrimaries {
    pub const ALL: [Self; 9] = [
        Self::Srgb,
        Self::PalM,
        Self::Pal,
        Self::Ntsc,
        Self::GenericFilm,
        Self::Bt2020,
        Self::DciP3,
        Self::DisplayP3,
        Self::AdobeRgb,
    ];

    pub fn primaries(self) -> Primaries {
        let c = (0.310, 0.316);
        let dci = (0.314, 0.351);
        let (red, green, blue, white) = match self {
            Self::Srgb => return SRGB,
            Self::PalM => ((0.67, 0.33), (0.21, 0.71), (0.14, 0.08), c),
            Self::Pal => ((0.64, 0.33), (0.29, 0.60), (0.15, 0.06), D65),
            Self::Ntsc => ((0.630, 0.340), (0.310, 0.595), (0.155, 0.070), D65),
            Self::GenericFilm => ((0.681, 0.319), (0.243, 0.692), (0.145, 0.049), c),
            Self::Bt2020 => ((0.708, 0.292), (0.170, 0.797), (0.131, 0.046), D65),
            Self::DciP3 => ((0.680, 0.320), (0.265, 0.690), (0.150, 0.060), dci),
            Self::DisplayP3 => ((0.680, 0.320), (0.265, 0.690), (0.150, 0.060), D65),
            Self::AdobeRgb => ((0.64, 0.33), (0.21, 0.71), (0.15, 0.06), D65),
        };
        Primaries {
            red,
            green,
            blue,
            white,
        }
    }
}

/// How pixel values turn into light.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TransferFunction {
    Bt1886,
    Gamma22,
    Gamma28,
    ExtLinear,
    /// The piecewise sRGB curve.
    Srgb,
    St2084Pq,
    CompoundPower24,
    /// A pure power, its exponent from 1 to 10.
    Power(f64),
}

impl TransferFunction {
    /// The primary color volume's minimum and maximum, and reference white,
    /// in cd/m², that the function implies.
    pub fn default_luminances(self) -> Luminances {
        match self {
            Self::Bt1886 => Luminances::new(0.01, 100.0, 100.0),
            Self::St2084Pq => Luminances::new(0.005, 10_000.0, 203.0),
            _ => Luminances::new(0.2, 80.0, 80.0),
        }
    }

    /// The number the shader knows the function by, and its exponent where it
    /// has one.
    pub fn code(self) -> (f32, f32) {
        match self {
            Self::Bt1886 => (1.0, 2.4),
            Self::Gamma22 => (2.0, 2.2),
            Self::Gamma28 => (3.0, 2.8),
            Self::ExtLinear => (5.0, 1.0),
            Self::Srgb => (9.0, 2.4),
            Self::St2084Pq => (11.0, 1.0),
            Self::CompoundPower24 => (14.0, 2.4),
            Self::Power(exponent) => (100.0, exponent as f32),
        }
    }
}

/// In cd/m².
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Luminances {
    pub min: f64,
    pub max: f64,
    pub reference: f64,
}

impl Luminances {
    pub const fn new(min: f64, max: f64, reference: f64) -> Self {
        Self {
            min,
            max,
            reference,
        }
    }
}

/// What a surface's pixel values mean.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Description {
    pub transfer: TransferFunction,
    pub primaries: Primaries,
    /// The named primaries, when they were named.
    pub named: Option<NamedPrimaries>,
    pub luminances: Luminances,
    /// The brightest the content gets, in cd/m², where it says: its
    /// `max_cll`, else its mastering display's peak.
    pub peak: Option<f64>,
}

impl Description {
    /// What a display in HDR is drawn in: BT.2020 primaries, gamma 2.2 from
    /// its black to its peak, SDR white at `sdr_white`. The CRTC's LUT turns
    /// that into the PQ signal.
    pub fn hdr(black: f64, peak: f64, sdr_white: f64) -> Self {
        Self {
            transfer: TransferFunction::Gamma22,
            primaries: NamedPrimaries::Bt2020.primaries(),
            named: Some(NamedPrimaries::Bt2020),
            luminances: Luminances::new(black, peak, sdr_white),
            peak: None,
        }
    }
}

/// Default primary color volume and reference white for ITU-R BT.2100 HLG,
/// in cd/m², per `wp-color-management-v1` and Report ITU-R BT.2408.
pub const HLG_DEFAULT_LUMINANCES: Luminances = Luminances::new(0.005, 1000.0, 203.0);

/// What an output in SDR shows, and what a surface that says nothing is
/// taken to be in: sRGB primaries on a display of gamma 2.2.
pub const OUTPUT: Description = Description {
    transfer: TransferFunction::Gamma22,
    primaries: SRGB,
    named: Some(NamedPrimaries::Srgb),
    luminances: Luminances::new(0.2, 80.0, 80.0),
    peak: None,
};

/// What the shader needs to draw a surface of one description on an output
/// of another.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Conversion {
    /// The source's transfer function, as the shader numbers it, and its
    /// exponent, or the primary volume's maximum luminance for `ExtLinear`.
    pub transfer: (f32, f32),
    /// Minimum, maximum and reference white luminances of the source. For PQ
    /// and `ExtLinear`, the maximum is the content's peak instead, which
    /// highlights are eased from.
    pub source: [f32; 3],
    /// From the source's linear RGB to the output's, column by column.
    pub matrix: [f32; 9],
    /// Minimum, maximum and reference white luminances of the output.
    pub output: [f32; 3],
    /// Output primaries' CIE Y luminance weights, for gamut mapping.
    pub output_luma: [f32; 3],
}

impl Conversion {
    /// The matrix as three columns, as shaders take it.
    pub fn to_output(self) -> [[f32; 3]; 3] {
        let [m0, m1, m2, m3, m4, m5, m6, m7, m8] = self.matrix;
        [[m0, m1, m2], [m3, m4, m5], [m6, m7, m8]]
    }

    /// None when there is nothing to convert.
    pub fn between(from: &Description, to: &Description) -> Option<Self> {
        if from == to {
            return None;
        }
        let luminances = |l: &Luminances| [l.min as f32, l.max as f32, l.reference as f32];
        let mut transfer = from.transfer.code();
        let mut source = luminances(&from.luminances);
        match from.transfer {
            TransferFunction::St2084Pq => {
                source[1] = from.peak.unwrap_or(from.luminances.max) as f32;
            }
            TransferFunction::ExtLinear => {
                transfer.1 = from.luminances.max as f32;
                source[1] = ext_linear_peak(from) as f32;
            }
            _ => {}
        }
        Some(Self {
            transfer,
            source,
            matrix: rgb_to_rgb(&from.primaries, &to.primaries)
                .as_mat3()
                .to_cols_array(),
            output: luminances(&to.luminances),
            output_luma: luma_weights(&to.primaries),
        })
    }

    /// Conversion from an ITU-R BT.2100 HLG surface to `to`.
    pub fn between_hlg(
        primaries: &Primaries,
        luminances: &Luminances,
        peak: Option<f64>,
        to: &Description,
    ) -> Self {
        let source_peak = peak.unwrap_or(luminances.max);
        Self {
            transfer: (13.0, luminances.max as f32),
            source: [
                luminances.min as f32,
                source_peak as f32,
                luminances.reference as f32,
            ],
            matrix: rgb_to_rgb(primaries, &to.primaries)
                .as_mat3()
                .to_cols_array(),
            output: [
                to.luminances.min as f32,
                to.luminances.max as f32,
                to.luminances.reference as f32,
            ],
            output_luma: luma_weights(&to.primaries),
        }
    }
}

impl Conversion {
    /// A premultiplied color converted as the shader converts it, for what
    /// is drawn as a solid color instead of sampled from a texture.
    pub fn apply(&self, color: [f32; 4]) -> [f32; 4] {
        let alpha = color[3];
        if alpha <= 0.0 {
            return color;
        }
        let [low, high, reference] = self.source.map(f64::from);
        let [out_low, out_high, out_reference] = self.output.map(f64::from);
        let encoded = DVec3::new(
            f64::from(color[0] / alpha),
            f64::from(color[1] / alpha),
            f64::from(color[2] / alpha),
        );
        let light = self.light(encoded, low, high);
        let relative = (light - DVec3::splat(low)) / (reference - low);
        let white = (out_reference - out_low) / (out_high - out_low);
        let matrix = DMat3::from_cols_array(&self.matrix.map(f64::from));
        let luma_weights = DVec3::from_array(self.output_luma.map(f64::from));
        let shown = gamut_map_low(matrix * relative * white, luma_weights);
        let brightest = (high - low) / (reference - low) * white;
        let shown = gamut_map_high(eased(shown, brightest, white), luma_weights);
        let shown = shown.clamp(DVec3::ZERO, DVec3::ONE).powf(1.0 / 2.2) * f64::from(alpha);
        [shown.x as f32, shown.y as f32, shown.z as f32, alpha]
    }

    fn light(&self, encoded: DVec3, low: f64, high: f64) -> DVec3 {
        let (code, power) = (self.transfer.0, f64::from(self.transfer.1));
        let is = |wanted: f32| (code - wanted).abs() < 0.5;
        let each = |f: &dyn Fn(f64) -> f64| DVec3::new(f(encoded.x), f(encoded.y), f(encoded.z));
        if is(11.0) {
            return each(&|e| 10_000.0 * pq(e));
        }
        if is(13.0) {
            return hlg_light(encoded, low, power);
        }
        if is(1.0) {
            let white = high.powf(1.0 / 2.4);
            let black = low.powf(1.0 / 2.4);
            let span = (white - black).max(1e-5);
            let lift = black / span;
            return each(&|e| span.powf(2.4) * (e + lift).max(0.0).powf(2.4));
        }
        if is(5.0) {
            return DVec3::splat(low) + encoded * (power - low);
        }
        if is(100.0) {
            let linear = each(&|e| mirrored_power(e, power));
            return DVec3::splat(low) + linear * (high - low);
        }
        let linear = if is(9.0) || is(14.0) {
            each(&meridian_accent::srgb_to_linear)
        } else {
            each(&|e| e.max(0.0).powf(power))
        };
        DVec3::splat(low) + linear * (high - low)
    }
}

const BT2020_LUMA: DVec3 = DVec3::new(0.2627, 0.6780, 0.0593);
const HLG_A: f64 = 0.178_832_77;
const HLG_B: f64 = 0.284_668_92;
const HLG_C: f64 = 0.559_910_73;

fn mirrored_power(encoded: f64, exponent: f64) -> f64 {
    if encoded == 0.0 {
        0.0
    } else {
        encoded.signum() * encoded.abs().powf(exponent)
    }
}

fn hlg_inv_oetf(encoded: f64) -> f64 {
    let e = encoded.clamp(0.0, 1.0);
    if e <= 0.5 {
        e * e / 3.0
    } else {
        (((e - HLG_C) / HLG_A).exp() + HLG_B) / 12.0
    }
}

fn hlg_light(encoded: DVec3, low: f64, peak: f64) -> DVec3 {
    let scene = DVec3::new(
        hlg_inv_oetf(encoded.x),
        hlg_inv_oetf(encoded.y),
        hlg_inv_oetf(encoded.z),
    );
    let y_s = scene.dot(BT2020_LUMA);
    if y_s <= 0.0 {
        return DVec3::splat(low);
    }
    let gamma = 1.2 + 0.42 * (peak.max(1.0) / 1000.0).log10();
    let display = scene * y_s.powf(gamma - 1.0);
    DVec3::splat(low) + display * (peak - low)
}

fn gamut_map_low(rgb: DVec3, luma_weights: DVec3) -> DVec3 {
    let min_c = rgb.min_element();
    if min_c >= 0.0 {
        return rgb;
    }
    let luma = rgb.dot(luma_weights);
    if luma <= 0.0 {
        return DVec3::ZERO;
    }
    let scale = luma / (luma - min_c);
    (DVec3::splat(luma) + (rgb - DVec3::splat(luma)) * scale).max(DVec3::ZERO)
}

fn gamut_map_high(rgb: DVec3, luma_weights: DVec3) -> DVec3 {
    let max_c = rgb.max_element();
    if max_c <= 1.0 {
        return rgb;
    }
    let luma = rgb.dot(luma_weights);
    if luma >= 1.0 {
        return DVec3::ONE;
    }
    let scale = (1.0 - luma) / (max_c - luma);
    (DVec3::splat(luma) + (rgb - DVec3::splat(luma)) * scale).clamp(DVec3::ZERO, DVec3::ONE)
}

fn ext_linear_peak(from: &Description) -> f64 {
    if let Some(peak) = from.peak {
        return peak;
    }
    if from.luminances.max > from.luminances.reference {
        from.luminances.max
    } else {
        10_000.0
    }
}

fn pq(encoded: f64) -> f64 {
    const M1: f64 = 0.159_301_757_812_5;
    const M2: f64 = 78.843_75;
    const C1: f64 = 0.835_937_5;
    const C2: f64 = 18.851_562_5;
    const C3: f64 = 18.6875;
    let p = encoded.clamp(0.0, 1.0).powf(1.0 / M2);
    ((p - C1).max(0.0) / (C2 - C3 * p)).powf(1.0 / M1)
}

/// Light relative to 10000 cd/m², PQ-encoded.
pub fn pq_encoded(light: f64) -> f64 {
    const M1: f64 = 0.159_301_757_812_5;
    const M2: f64 = 78.843_75;
    const C1: f64 = 0.835_937_5;
    const C2: f64 = 18.851_562_5;
    const C3: f64 = 18.6875;
    let y = light.clamp(0.0, 1.0).powf(M1);
    ((C1 + C2 * y) / (1.0 + C3 * y)).powf(M2)
}

/// Light beyond the output's peak, `shown` relative to it, eased into its
/// top: from a knee at or above where reference white sits, along an
/// extended Reinhard shoulder that leaves the knee at full slope and brings
/// the brightest the content gets to the peak, so that highlights keep
/// their steps however bright the content says it gets. Without room above
/// the knee, it is cut at the peak. Hue is kept by scaling all three.
fn eased(shown: DVec3, brightest: f64, white: f64) -> DVec3 {
    let knee = white.max(0.75);
    let top = shown.max_element();
    if brightest <= 1.0 || top <= knee {
        return shown;
    }
    let eased = if knee >= 1.0 {
        1.0
    } else {
        let span = (brightest - knee) / (1.0 - knee);
        let over = (top - knee) / (1.0 - knee);
        let shoulder = over * (1.0 + over / (span * span)) / (1.0 + over);
        knee + (1.0 - knee) * shoulder.min(1.0)
    };
    shown * (eased / top)
}

fn xyz((x, y): Chromaticity) -> DVec3 {
    DVec3::new(x / y, 1.0, (1.0 - x - y) / y)
}

fn rgb_to_xyz(primaries: &Primaries) -> DMat3 {
    let [r, g, b] = [primaries.red, primaries.green, primaries.blue].map(xyz);
    let scale = DMat3::from_cols(r, g, b).inverse() * xyz(primaries.white);
    DMat3::from_cols(r * scale.x, g * scale.y, b * scale.z)
}

fn luma_weights(primaries: &Primaries) -> [f32; 3] {
    let to_xyz = rgb_to_xyz(primaries);
    [
        to_xyz.x_axis.y as f32,
        to_xyz.y_axis.y as f32,
        to_xyz.z_axis.y as f32,
    ]
}

fn adapt(from: Chromaticity, to: Chromaticity) -> DMat3 {
    let bradford = DMat3::from_cols_array(&BRADFORD);
    let (source, target) = (bradford * xyz(from), bradford * xyz(to));
    bradford.inverse() * DMat3::from_diagonal(target / source) * bradford
}

fn rgb_to_rgb(from: &Primaries, to: &Primaries) -> DMat3 {
    rgb_to_xyz(to).inverse() * adapt(from.white, to.white) * rgb_to_xyz(from)
}

#[cfg(test)]
mod tests;
