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
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-3
    }

    fn white_stays_white(matrix: DMat3) -> bool {
        (matrix * DVec3::ONE)
            .to_array()
            .iter()
            .all(|&channel| close(channel, 1.0))
    }

    #[test]
    fn a_surface_in_the_outputs_own_space_is_left_alone() {
        assert_eq!(Conversion::between(&OUTPUT, &OUTPUT), None);
    }

    #[test]
    fn named_primaries_are_valid_and_degenerate_primaries_are_rejected() {
        for named in NamedPrimaries::ALL {
            assert!(named.primaries().is_valid(), "{named:?}");
        }
        assert!(
            !Primaries {
                red: (0.64, 0.0),
                ..SRGB
            }
            .is_valid()
        );
        assert!(
            !Primaries {
                red: (0.2, 0.2),
                green: (0.3, 0.3),
                blue: (0.4, 0.4),
                white: D65,
            }
            .is_valid()
        );
        assert!(
            !Primaries {
                white: (0.9, 0.05),
                ..SRGB
            }
            .is_valid()
        );
        assert!(
            !Primaries {
                red: (f64::NAN, 0.33),
                ..SRGB
            }
            .is_valid()
        );
    }

    #[test]
    fn bt2020_green_is_out_of_srgb_and_white_stays_white() {
        let matrix = rgb_to_rgb(&NamedPrimaries::Bt2020.primaries(), &SRGB);
        let green = matrix * DVec3::Y;
        assert!(
            close(green.x, -0.5876) && close(green.y, 1.1329),
            "{green:?}"
        );
        assert!(white_stays_white(matrix));
    }

    #[test]
    fn a_different_white_is_adapted_to() {
        let matrix = rgb_to_rgb(&NamedPrimaries::DciP3.primaries(), &SRGB);
        assert!(white_stays_white(matrix));
    }

    #[test]
    fn matrices_reach_the_shader_column_by_column() {
        let from = Description {
            primaries: NamedPrimaries::Bt2020.primaries(),
            ..OUTPUT
        };
        let conversion = Conversion::between(&from, &OUTPUT).unwrap();
        let matrix = rgb_to_rgb(&from.primaries, &SRGB);
        assert!(close(f64::from(conversion.matrix[1]), matrix.x_axis.y));
        assert!(close(f64::from(conversion.matrix[3]), matrix.y_axis.x));
    }

    #[test]
    fn highlights_keep_their_steps_on_a_dim_hdr_display() {
        // A 427 cd/m² display, SDR white at 203, content up to 10000.
        let (peak, white) = (427.0, 203.0 / 427.0);
        let brightest = 10_000.0 / 203.0 * white;
        let shown = |nits: f64| eased(DVec3::splat(nits / peak), brightest, white).x * peak;
        let steps = [300.0, 400.0, 600.0, 1000.0, 10_000.0].map(shown);
        assert!(close(steps[0], 300.0), "{steps:?}");
        assert!(
            steps.windows(2).all(|pair| pair[1] - pair[0] > 10.0),
            "{steps:?}"
        );
        assert!(close(steps[4], peak), "{steps:?}");
    }

    #[test]
    fn without_room_above_reference_white_light_is_cut_at_the_peak() {
        let shown = eased(DVec3::new(2.0, 1.0, 0.5), 10.0, 1.0);
        assert!(close(shown.x, 1.0) && close(shown.y, 0.5), "{shown:?}");
    }

    fn pq_conversion() -> Conversion {
        let source = Description {
            transfer: TransferFunction::St2084Pq,
            primaries: NamedPrimaries::Bt2020.primaries(),
            named: Some(NamedPrimaries::Bt2020),
            luminances: TransferFunction::St2084Pq.default_luminances(),
            peak: Some(10_000.0),
        };
        Conversion::between(&source, &OUTPUT).expect("PQ conversion")
    }

    #[test]
    fn pq_clamps_out_of_range_inputs() {
        assert!(close(pq(0.0), 0.0));
        assert!(close(pq(1.0), 1.0));
        for encoded in [1.9922_f64, 2.0, 100.0] {
            let light = pq(encoded);
            assert!(
                light.is_finite() && close(light, 1.0),
                "pq({encoded}) = {light}"
            );
        }
        let conversion = pq_conversion();
        let converted = conversion.apply([1.0, 1.0, 1.0, 0.5]);
        assert!(
            converted.iter().all(|channel| channel.is_finite()),
            "non-finite converted PQ color: {converted:?}"
        );
        assert!(close(f64::from(converted[0]), 0.5), "{converted:?}");
    }

    fn read_fp16_4x4(
        renderer: &mut meridian_vulkan::Renderer,
        texture: &meridian_vulkan::Texture,
    ) -> Vec<[f32; 4]> {
        renderer
            .read_halves(
                texture,
                meridian_vulkan::Region {
                    x: 0,
                    y: 0,
                    width: 4,
                    height: 4,
                },
            )
            .expect("readback")
            .halves()
            .expect("half floats")
    }

    fn draw_converted_fp16(
        gpu: &mut crate::gpu::testing::Gpu,
        conversion: Conversion,
        color: [f32; 4],
    ) -> Vec<[f32; 4]> {
        use drm_fourcc::DrmFourcc;
        use glam::Mat3;
        use meridian_vulkan::Standard;

        use crate::gpu::programs::rounded_texture_converted;

        let source_tex = crate::gpu::texture_of(
            &mut gpu.renderer,
            "converted-source",
            DrmFourcc::Abgr16161616f,
            (4, 4),
        )
        .expect("FP16 source texture");
        let target_tex = crate::gpu::texture_of(
            &mut gpu.renderer,
            "converted-target",
            DrmFourcc::Abgr16161616f,
            (4, 4),
        )
        .expect("FP16 target texture");

        let to_clip = [[0.5, 0.0], [0.0, 0.5], [-1.0, -1.0]];
        let rects = [[0.0, 0.0, 4.0, 4.0]];
        let mut fill = gpu.renderer.frame(&source_tex, (4, 4)).expect("fill frame");
        fill.solid(to_clip, &rects, color, false);
        fill.finish().expect("fill finish");

        let params = rounded_texture_converted::Params {
            to_shape: Mat3::IDENTITY.to_cols_array_2d(),
            shape_size: [-1.0, -1.0],
            radii: [0.0; 4],
            fade: [0.0; 4],
            tf: conversion.transfer.0,
            tf_power: conversion.transfer.1,
            source_lum: conversion.source,
            output_lum: conversion.output,
            output_luma: conversion.output_luma,
            to_output: conversion.to_output(),
        };
        let standard = Standard {
            matrix: to_clip,
            tex_matrix: [[0.25, 0.0], [0.0, 0.25], [0.0, 0.0]],
            alpha: 1.0,
            ..Standard::default()
        };
        let mut draw = gpu.renderer.frame(&target_tex, (4, 4)).expect("draw frame");
        draw.effect(
            &rounded_texture_converted::SHADER,
            &params,
            Some(&source_tex),
            standard,
            &rects,
            false,
        )
        .expect("converted draw");
        draw.finish().expect("draw finish");

        read_fp16_4x4(&mut gpu.renderer, &target_tex)
    }

    #[test]
    fn pq_shader_clamps_out_of_range_fp16_texels() {
        let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
        let conversion = pq_conversion();
        for pixel in draw_converted_fp16(&mut gpu, conversion, [1.0, 1.0, 1.0, 0.5]) {
            assert!(
                pixel.iter().all(|channel| channel.is_finite()),
                "non-finite PQ shader pixel: {pixel:?}"
            );
            assert!(
                (pixel[0] - 0.5).abs() < 0.02,
                "expected clamped white at half alpha, got {pixel:?}"
            );
        }
    }

    fn ext_linear_description(luminances: Luminances, peak: Option<f64>) -> Description {
        Description {
            transfer: TransferFunction::ExtLinear,
            primaries: SRGB,
            named: Some(NamedPrimaries::Srgb),
            luminances,
            peak,
        }
    }

    #[test]
    fn ext_linear_hdr_highlights_tone_map_instead_of_hard_clipping() {
        let hdr_display = Description::hdr(0.013, 427.0, 203.0);
        let default_scrgb =
            ext_linear_description(TransferFunction::ExtLinear.default_luminances(), None);
        let conversion = Conversion::between(&default_scrgb, &hdr_display).expect("scRGB to HDR");
        let white_shown = conversion.apply([1.0, 1.0, 1.0, 1.0])[0];
        let white_nits = 0.013 + (427.0 - 0.013) * f64::from(white_shown).powf(2.2);
        assert!((white_nits - 203.0).abs() < 2.0, "SDR white: {white_nits}");
        let mid = conversion.apply([5.0, 5.0, 5.0, 1.0])[0];
        let bright = conversion.apply([12.5, 12.5, 12.5, 1.0])[0];
        assert!(
            mid < bright && bright <= 1.0,
            "default scRGB highlights must separate: mid={mid}, bright={bright}"
        );
        assert!(
            bright - mid > 0.01,
            "default scRGB highlight separation too small: mid={mid}, bright={bright}"
        );

        let peaked_scrgb = ext_linear_description(
            TransferFunction::ExtLinear.default_luminances(),
            Some(1000.0),
        );
        let peaked = Conversion::between(&peaked_scrgb, &hdr_display).expect("peaked scRGB");
        let mid_peaked = peaked.apply([5.0, 5.0, 5.0, 1.0])[0];
        let top_peaked = peaked.apply([12.5, 12.5, 12.5, 1.0])[0];
        assert!(
            mid_peaked < top_peaked && top_peaked <= 1.0 && top_peaked - mid_peaked > 0.01,
            "peaked scRGB highlights must separate: mid={mid_peaked}, top={top_peaked}"
        );

        let custom_volume = ext_linear_description(Luminances::new(0.0, 1000.0, 203.0), None);
        let custom = Conversion::between(&custom_volume, &hdr_display).expect("custom scRGB");
        let custom_white = custom.apply([0.203, 0.203, 0.203, 1.0])[0];
        let custom_white_nits = 0.013 + (427.0 - 0.013) * f64::from(custom_white).powf(2.2);
        assert!(
            (custom_white_nits - 203.0).abs() < 2.0,
            "custom volume white: {custom_white_nits}"
        );
        let custom_mid = custom.apply([0.6, 0.6, 0.6, 1.0])[0];
        let custom_top = custom.apply([1.0, 1.0, 1.0, 1.0])[0];
        assert!(
            custom_mid < custom_top && custom_top - custom_mid > 0.01,
            "custom volume highlights must separate: mid={custom_mid}, top={custom_top}"
        );

        let to_sdr = Conversion::between(&default_scrgb, &OUTPUT).expect("scRGB to SDR");
        let clipped = to_sdr.apply([4.0, 2.0, 0.4, 1.0]);
        let linear = [clipped[0], clipped[1], clipped[2]].map(|c| f64::from(c).powf(2.2));
        assert!(
            close(linear[0], 1.0) && close(linear[1], 0.5) && close(linear[2], 0.1),
            "SDR tone-mapping must preserve scRGB hue: {linear:?}"
        );
    }

    #[test]
    fn ext_linear_shader_tone_maps_fp16_highlights() {
        let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
        let hdr_display = Description::hdr(0.013, 427.0, 203.0);
        let scrgb = ext_linear_description(
            TransferFunction::ExtLinear.default_luminances(),
            Some(1000.0),
        );
        let conversion = Conversion::between(&scrgb, &hdr_display).expect("scRGB to HDR");

        let mid_expected = conversion.apply([5.0, 5.0, 5.0, 1.0])[0];
        let top_expected = conversion.apply([12.5, 12.5, 12.5, 1.0])[0];
        let mid_pixel = draw_converted_fp16(&mut gpu, conversion, [5.0, 5.0, 5.0, 1.0])[0];
        let top_pixel = draw_converted_fp16(&mut gpu, conversion, [12.5, 12.5, 12.5, 1.0])[0];

        assert!(
            (mid_pixel[0] - mid_expected).abs() < 0.02,
            "shader mid highlight {mid_pixel:?} != cpu {mid_expected}"
        );
        assert!(
            (top_pixel[0] - top_expected).abs() < 0.02,
            "shader top highlight {top_pixel:?} != cpu {top_expected}"
        );
        assert!(
            top_pixel[0] - mid_pixel[0] > 0.01,
            "shader highlights hard-clipped: mid={mid_pixel:?}, top={top_pixel:?}"
        );
    }

    #[test]
    fn colr_sector_center_produces_finite_color() {
        use drm_fourcc::DrmFourcc;
        use meridian_vulkan::Standard;

        use crate::gpu::programs::colr_fill;

        let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
        let clips = crate::gpu::texture(&mut gpu.renderer, "sector-clips", (4, 4)).expect("clips");
        let target = crate::gpu::texture_of(
            &mut gpu.renderer,
            "sector-target",
            DrmFourcc::Abgr16161616f,
            (4, 4),
        )
        .expect("FP16 target");

        let mut colors = [[0.0; 4]; 32];
        colors[0] = [1.0, 0.0, 0.0, 1.0];
        colors[1] = [0.0, 0.0, 1.0, 1.0];
        let mut offsets = [[0.0; 4]; 8];
        offsets[0] = [0.0, 1.0, 0.0, 0.0];
        let params = colr_fill::Params {
            area: [4.0, 4.0],
            origin: [0.0, 0.0],
            clipped: [4.0, 4.0],
            clip_count: 0.0,
            kind: 3.0,
            extend: 0.0,
            across: [1.0, 0.0, 0.0, 0.0],
            down: [0.0, 1.0, 0.0, 0.0],
            geometry: [2.5, 2.5, 0.0, 360.0],
            stop_count: 2.0,
            offsets,
            colors,
            ..colr_fill::Params::default()
        };
        let standard = Standard {
            matrix: [[0.5, 0.0], [0.0, 0.5], [-1.0, -1.0]],
            tex_matrix: [[0.25, 0.0], [0.0, 0.25], [0.0, 0.0]],
            alpha: 1.0,
            ..Standard::default()
        };
        let mut draw = gpu.renderer.frame(&target, (4, 4)).expect("draw frame");
        draw.effect(
            &colr_fill::SHADER,
            &params,
            Some(&clips),
            standard,
            &[[0.0, 0.0, 4.0, 4.0]],
            false,
        )
        .expect("colr_fill draw");
        draw.finish().expect("draw finish");

        let pixels = read_fp16_4x4(&mut gpu.renderer, &target);
        let center = pixels[2 * 4 + 2];
        assert!(
            center.iter().all(|channel| channel.is_finite()),
            "non-finite sector center pixel: {center:?}"
        );
        assert!(
            (center[0] - 1.0).abs() < 0.02 && (center[3] - 1.0).abs() < 0.02,
            "unexpected sector center pixel: {center:?}"
        );
    }

    fn linear_rgb(encoded: [f32; 4]) -> DVec3 {
        DVec3::new(
            f64::from(encoded[0]).powf(2.2),
            f64::from(encoded[1]).powf(2.2),
            f64::from(encoded[2]).powf(2.2),
        )
    }

    fn srgb_luma(linear: DVec3) -> f64 {
        linear.dot(DVec3::new(0.2126, 0.7152, 0.0722))
    }

    #[test]
    fn out_of_gamut_colors_preserve_hue_and_luminance_while_in_gamut_sdr_stays_exact() {
        let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
        let srgb_piecewise = Description {
            transfer: TransferFunction::Srgb,
            ..OUTPUT
        };
        let sdr_conv = Conversion::between(&srgb_piecewise, &OUTPUT).expect("sRGB to OUTPUT");
        for sample in [
            [0.0, 0.0, 0.0, 1.0],
            [0.25, 0.5, 0.75, 1.0],
            [1.0, 0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0, 1.0],
        ] {
            let applied = sdr_conv.apply(sample);
            let linear = linear_rgb(applied);
            for (ch, s) in [linear.x, linear.y, linear.z].into_iter().zip(sample) {
                let expected = meridian_accent::srgb_to_linear(f64::from(s));
                assert!(
                    (ch - expected).abs() < 1e-4,
                    "in-gamut SDR {sample:?} drifted: got {linear:?}"
                );
            }
        }

        let bt2020 = Description {
            primaries: NamedPrimaries::Bt2020.primaries(),
            named: Some(NamedPrimaries::Bt2020),
            ..OUTPUT
        };
        let p3 = Description {
            primaries: NamedPrimaries::DisplayP3.primaries(),
            named: Some(NamedPrimaries::DisplayP3),
            ..OUTPUT
        };
        let bt2020_to_sdr = Conversion::between(&bt2020, &OUTPUT).expect("BT.2020 to SDR");
        let p3_to_sdr = Conversion::between(&p3, &OUTPUT).expect("Display P3 to SDR");

        let bt2020_green = linear_rgb(bt2020_to_sdr.apply([0.0, 1.0, 0.0, 1.0]));
        assert!(
            (srgb_luma(bt2020_green) - 0.6780).abs() < 0.01 && bt2020_green.z > 0.2,
            "BT.2020 green hard-clipped instead of hue-preserving gamut map: {bt2020_green:?}"
        );

        let bt2020_red = linear_rgb(bt2020_to_sdr.apply([1.0, 0.0, 0.0, 1.0]));
        let raw_red = rgb_to_rgb(&bt2020.primaries, &SRGB) * DVec3::X;
        let expected_ratio = (raw_red.x - raw_red.y) / (raw_red.z - raw_red.y);
        let mapped_ratio = (bt2020_red.x - bt2020_red.y) / (bt2020_red.z - bt2020_red.y);
        assert!(
            (srgb_luma(bt2020_red) - 0.2627).abs() < 0.01
                && (mapped_ratio - expected_ratio).abs() < 0.5,
            "BT.2020 red shifted luminance or hue: {bt2020_red:?}, ratio {mapped_ratio} vs {expected_ratio}"
        );

        let p3_green = linear_rgb(p3_to_sdr.apply([0.0, 1.0, 0.0, 1.0]));
        let raw_p3_green = rgb_to_rgb(&p3.primaries, &SRGB) * DVec3::Y;
        assert!(
            (srgb_luma(p3_green) - srgb_luma(raw_p3_green)).abs() < 0.01 && p3_green.z > 0.08,
            "Display P3 green hard-clipped: {p3_green:?}"
        );

        let bt2020_blue = linear_rgb(bt2020_to_sdr.apply([0.0, 0.0, 1.0, 1.0]));
        assert!(
            (srgb_luma(bt2020_blue) - 0.0593).abs() < 0.01,
            "BT.2020 blue shifted luminance: {bt2020_blue:?}"
        );

        for (conv, sample) in [
            (bt2020_to_sdr, [0.0, 1.0, 0.0, 1.0]),
            (bt2020_to_sdr, [1.0, 0.0, 0.0, 1.0]),
            (p3_to_sdr, [0.0, 1.0, 0.0, 1.0]),
        ] {
            let cpu = conv.apply(sample);
            let shader = draw_converted_fp16(&mut gpu, conv, sample)[0];
            for ch in 0..3 {
                assert!(
                    (shader[ch] - cpu[ch]).abs() < 0.015,
                    "shader {shader:?} != cpu {cpu:?} for {sample:?}"
                );
            }
        }
    }

    fn hlg_test_conversion(luminances: Luminances, to: &Description) -> Conversion {
        Conversion {
            transfer: (13.0, luminances.max as f32),
            source: [
                luminances.min as f32,
                luminances.max as f32,
                luminances.reference as f32,
            ],
            matrix: rgb_to_rgb(&NamedPrimaries::Bt2020.primaries(), &to.primaries)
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

    #[test]
    fn hlg_code_decodes_bt2100_reference_white_highlights_and_matches_gpu() {
        let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
        let hdr_display = Description::hdr(0.013, 427.0, 203.0);
        let default_hlg = Luminances::new(0.005, 1000.0, 203.0);
        let hdr_conv = hlg_test_conversion(default_hlg, &hdr_display);

        let black = hdr_conv.apply([0.0, 0.0, 0.0, 1.0]);
        assert!(black[0].is_finite() && black[0].abs() < 1e-4, "{black:?}");

        let low_peak = hlg_test_conversion(Luminances::new(0.005, 200.0, 80.0), &hdr_display);
        let low_black = low_peak.apply([0.0, 0.0, 0.0, 1.0]);
        assert!(
            low_black.iter().all(|c| c.is_finite()) && low_black[0].abs() < 1e-4,
            "low-peak HLG black produced non-finite value: {low_black:?}"
        );

        let ref_white = hdr_conv.apply([0.75, 0.75, 0.75, 1.0])[0];
        let ref_nits = 0.013 + (427.0 - 0.013) * f64::from(ref_white).powf(2.2);
        assert!(
            (ref_nits - 203.0).abs() < 2.0,
            "HLG 75% signal should map to 203 cd/m2, got {ref_nits}"
        );

        let mid = hdr_conv.apply([0.85, 0.85, 0.85, 1.0])[0];
        let top = hdr_conv.apply([1.0, 1.0, 1.0, 1.0])[0];
        assert!(
            mid < top && top <= 1.0 && top - mid > 0.01,
            "HLG highlights must separate: mid={mid}, top={top}"
        );

        let output_sdr = hlg_test_conversion(default_hlg, &OUTPUT);
        let sdr_white = output_sdr.apply([0.75, 0.75, 0.75, 1.0])[0];
        assert!(
            (sdr_white - 1.0).abs() < 0.02,
            "HLG 75% on SDR should reach white, got {sdr_white}"
        );

        for sample in [
            [0.0, 0.0, 0.0, 1.0],
            [0.75, 0.75, 0.75, 1.0],
            [0.9, 0.9, 0.9, 1.0],
            [1.0, 1.0, 1.0, 1.0],
            [1.5, -0.25, 0.75, 0.5],
        ] {
            let cpu = hdr_conv.apply(sample);
            let shader = draw_converted_fp16(&mut gpu, hdr_conv, sample)[0];
            assert!(
                cpu.iter().all(|c| c.is_finite()) && shader.iter().all(|c| c.is_finite()),
                "non-finite HLG output for {sample:?}: cpu={cpu:?}, shader={shader:?}"
            );
            for ch in 0..3 {
                assert!(
                    (shader[ch] - cpu[ch]).abs() < 0.02,
                    "HLG shader {shader:?} != cpu {cpu:?} for {sample:?}"
                );
            }
        }
    }

    #[test]
    fn power_transfer_mirrors_negative_values_and_ext_linear_preserves_wide_gamut() {
        let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
        let hdr_display = Description::hdr(0.0, 1000.0, 203.0);
        let power_src = Description {
            transfer: TransferFunction::Power(2.2),
            ..OUTPUT
        };
        let power_conv = Conversion::between(&power_src, &hdr_display).expect("Power to HDR");
        let clamped_zero = power_conv.apply([0.0, 1.0, 0.0, 1.0]);
        let mirrored_neg = power_conv.apply([-0.5, 1.0, 0.0, 1.0]);
        assert!(
            mirrored_neg[0] + 0.05 < clamped_zero[0],
            "Power must mirror negative values instead of clamping: neg={mirrored_neg:?}, zero={clamped_zero:?}"
        );
        let shader_neg = draw_converted_fp16(&mut gpu, power_conv, [-0.5, 1.0, 0.0, 1.0])[0];
        for ch in 0..3 {
            assert!(
                (shader_neg[ch] - mirrored_neg[ch]).abs() < 0.015,
                "Power shader {shader_neg:?} != cpu {mirrored_neg:?}"
            );
        }

        let scrgb = ext_linear_description(TransferFunction::ExtLinear.default_luminances(), None);
        let scrgb_conv = Conversion::between(&scrgb, &hdr_display).expect("scRGB to HDR");
        let green = rgb_to_rgb(&NamedPrimaries::Bt2020.primaries(), &SRGB) * DVec3::Y;
        let bt2020_green_in_srgb = [green.x as f32, green.y as f32, green.z as f32, 1.0];
        let mapped = scrgb_conv.apply(bt2020_green_in_srgb);
        let expected_g = (203.0_f64 / 1000.0).powf(1.0 / 2.2) as f32;
        assert!(
            mapped[0] < 0.02 && mapped[2] < 0.02 && (mapped[1] - expected_g).abs() < 0.02,
            "scRGB wide-gamut green clipped before matrix: {mapped:?}"
        );
    }

    #[test]
    fn between_hlg_uses_default_and_custom_peaks() {
        let hdr_display = Description::hdr(0.013, 427.0, 203.0);
        let conv = Conversion::between_hlg(
            &NamedPrimaries::Bt2020.primaries(),
            &HLG_DEFAULT_LUMINANCES,
            Some(600.0),
            &hdr_display,
        );
        assert_eq!(conv.transfer, (13.0, 1000.0));
        assert_eq!(conv.source, [0.005, 600.0, 203.0]);
    }

    #[test]
    fn output_luma_follows_output_primaries_regardless_of_peak() {
        let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
        let scrgb = ext_linear_description(TransferFunction::ExtLinear.default_luminances(), None);
        let low_peak_bt2020 = Description::hdr(0.0, 80.0, 80.0);
        let high_peak_srgb = Description {
            luminances: Luminances::new(0.2, 200.0, 80.0),
            ..OUTPUT
        };
        let p3_sdr = Description {
            primaries: NamedPrimaries::DisplayP3.primaries(),
            named: Some(NamedPrimaries::DisplayP3),
            ..OUTPUT
        };

        let bt2020_conv = Conversion::between(&scrgb, &low_peak_bt2020).expect("scRGB to BT.2020");
        let srgb_conv = Conversion::between(&scrgb, &high_peak_srgb).expect("scRGB to bright sRGB");
        let p3_conv = Conversion::between(&scrgb, &p3_sdr).expect("scRGB to P3");
        assert!(
            close(f64::from(bt2020_conv.output_luma[0]), 0.2627)
                && close(f64::from(bt2020_conv.output_luma[1]), 0.6780),
            "low-peak BT.2020 must use BT.2020 luma: {:?}",
            bt2020_conv.output_luma
        );
        assert!(
            close(f64::from(srgb_conv.output_luma[0]), 0.2126)
                && close(f64::from(srgb_conv.output_luma[1]), 0.7152),
            "high-peak sRGB must use sRGB luma: {:?}",
            srgb_conv.output_luma
        );
        assert!(
            close(f64::from(p3_conv.output_luma[0]), 0.2290)
                && close(f64::from(p3_conv.output_luma[1]), 0.6917),
            "Display P3 must use P3 luma: {:?}",
            p3_conv.output_luma
        );

        let sample = [1.0, -0.15, 0.0, 1.0];
        let raw = DMat3::from_cols_array(&bt2020_conv.matrix.map(f64::from))
            * DVec3::new(1.0, -0.15, 0.0);
        let mapped = bt2020_conv.apply(sample);
        let mapped_luma = linear_rgb(mapped).dot(BT2020_LUMA);
        assert!(
            (mapped_luma - raw.dot(BT2020_LUMA)).abs() < 0.005,
            "low-peak BT.2020 gamut map shifted luminance: {mapped_luma} vs {}",
            raw.dot(BT2020_LUMA)
        );
        let shader = draw_converted_fp16(&mut gpu, bt2020_conv, sample)[0];
        for ch in 0..3 {
            assert!(
                (shader[ch] - mapped[ch]).abs() < 0.015,
                "shader {shader:?} != cpu {mapped:?}"
            );
        }
    }

    fn read_8bit_reds(
        gpu: &mut crate::gpu::testing::Gpu,
        tex: &meridian_vulkan::Texture,
    ) -> Vec<u8> {
        use crate::geometry::{Rectangle, Size};
        let (w, h) = tex.size();
        crate::gpu::testing::read(
            &mut gpu.renderer,
            tex,
            Rectangle::from_size(Size::from((w.cast_signed(), h.cast_signed()))),
        )
        .expect("8-bit readback")
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .map(|px| px[0])
        .collect()
    }

    fn dither_standard_16x16() -> meridian_vulkan::Standard {
        meridian_vulkan::Standard {
            matrix: [[1.0 / 8.0, 0.0], [0.0, 1.0 / 8.0], [-1.0, -1.0]],
            tex_matrix: [[1.0 / 16.0, 0.0], [0.0, 1.0 / 16.0], [0.0, 0.0]],
            alpha: 1.0,
            ..meridian_vulkan::Standard::default()
        }
    }

    #[test]
    fn converted_texture_dithers_on_8bit_target() {
        use drm_fourcc::DrmFourcc;
        use glam::Mat3;

        use crate::gpu::programs::rounded_texture_converted;

        let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
        let source = crate::gpu::texture_of(
            &mut gpu.renderer,
            "dither-src",
            DrmFourcc::Abgr16161616f,
            (16, 16),
        )
        .expect("FP16 source");
        let target = crate::gpu::texture_of(
            &mut gpu.renderer,
            "dither-dst",
            DrmFourcc::Abgr8888,
            (16, 16),
        )
        .expect("8-bit target");
        let standard = dither_standard_16x16();
        let rects = [[0.0, 0.0, 16.0, 16.0]];

        let mut fill = gpu.renderer.frame(&source, (16, 16)).expect("fill");
        fill.solid(standard.matrix, &rects, [0.5, 0.5, 0.5, 1.0], false);
        fill.finish().expect("fill finish");

        let srgb_src = Description {
            transfer: TransferFunction::Srgb,
            ..OUTPUT
        };
        let conv = Conversion::between(&srgb_src, &OUTPUT).expect("sRGB to OUTPUT");
        let params = rounded_texture_converted::Params {
            to_shape: Mat3::IDENTITY.to_cols_array_2d(),
            shape_size: [-1.0, -1.0],
            radii: [0.0; 4],
            fade: [0.0; 4],
            tf: conv.transfer.0,
            tf_power: conv.transfer.1,
            source_lum: conv.source,
            output_lum: conv.output,
            output_luma: conv.output_luma,
            to_output: conv.to_output(),
        };
        let mut draw = gpu.renderer.frame(&target, (16, 16)).expect("conv draw");
        draw.effect(
            &rounded_texture_converted::SHADER,
            &params,
            Some(&source),
            standard,
            &rects,
            false,
        )
        .expect("conv effect");
        draw.finish().expect("conv finish");

        let reds = read_8bit_reds(&mut gpu, &target);
        assert_eq!(
            (*reds.iter().min().unwrap(), *reds.iter().max().unwrap()),
            (126, 127),
            "converted 8-bit draw must dither across adjacent codes: {reds:?}"
        );
    }

    #[test]
    fn gradient_rounded_rect_dithers_while_solid_stays_uniform() {
        use drm_fourcc::DrmFourcc;

        use crate::gpu::programs::rounded_rect;

        let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
        let target = crate::gpu::texture_of(
            &mut gpu.renderer,
            "rect-dither-dst",
            DrmFourcc::Abgr8888,
            (16, 16),
        )
        .expect("8-bit target");
        let standard = dither_standard_16x16();
        let rects = [[0.0, 0.0, 16.0, 16.0]];

        let grad_params = rounded_rect::Params {
            color: [100.45 / 255.0, 100.45 / 255.0, 100.45 / 255.0, 1.0],
            bottom: [100.55 / 255.0, 100.55 / 255.0, 100.55 / 255.0, 1.0],
            direction: [0.0, 1.0],
            shape_size: [16.0, 16.0],
            ..rounded_rect::Params::default()
        };
        let mut draw = gpu.renderer.frame(&target, (16, 16)).expect("grad draw");
        draw.effect(
            &rounded_rect::SHADER,
            &grad_params,
            None,
            standard,
            &rects,
            false,
        )
        .expect("grad effect");
        draw.finish().expect("grad finish");
        let mid_row = &read_8bit_reds(&mut gpu, &target)[8 * 16..9 * 16];
        assert_eq!(
            (
                *mid_row.iter().min().unwrap(),
                *mid_row.iter().max().unwrap()
            ),
            (100, 101),
            "gradient rounded_rect must dither along a constant-Y row: {mid_row:?}"
        );

        let solid_params = rounded_rect::Params {
            bottom: grad_params.color,
            ..grad_params
        };
        let mut draw = gpu.renderer.frame(&target, (16, 16)).expect("solid draw");
        draw.effect(
            &rounded_rect::SHADER,
            &solid_params,
            None,
            standard,
            &rects,
            false,
        )
        .expect("solid effect");
        draw.finish().expect("solid finish");
        let solid_reds = read_8bit_reds(&mut gpu, &target);
        assert_eq!(
            solid_reds.iter().min(),
            solid_reds.iter().max(),
            "flat rounded_rect must stay uniform without dither noise: {solid_reds:?}"
        );
    }
}
