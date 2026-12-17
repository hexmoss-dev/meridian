// A surface's colours, from the space it says it is in to the output's:
// gamma 2.2 from the output's black to its peak, in sRGB primaries in SDR
// and BT.2020 in HDR. Conversion::apply in color.rs is the same for colours
// drawn without a texture; the two change together.

// The source's transfer function, numbered as color-management-v1 names it
// (100 for a pure power), and its exponent (or the primary volume's maximum
// luminance for ext_linear and hlg).
uniform float tf;
uniform float tf_power;
// Minimum, maximum and reference white luminance, in cd/m², of the source
// and of the output. For PQ, HLG and ext_linear the source's maximum is its
// content's peak.
uniform vec3 source_lum;
uniform vec3 output_lum;
// From the source's linear RGB to the output's.
uniform mat3 to_output;

const vec3 SRGB_LUMA = vec3(0.2126, 0.7152, 0.0722);
const vec3 BT2020_LUMA = vec3(0.2627, 0.6780, 0.0593);

bool is(float code) {
    return abs(tf - code) < 0.5;
}

float pq(float e) {
    const float m1 = 0.1593017578125;
    const float m2 = 78.84375;
    const float c1 = 0.8359375;
    const float c2 = 18.8515625;
    const float c3 = 18.6875;
    float p = pow(clamp(e, 0.0, 1.0), 1.0 / m2);
    return pow(max(p - c1, 0.0) / (c2 - c3 * p), 1.0 / m1);
}

float hlg_inv_oetf(float encoded) {
    float e = clamp(encoded, 0.0, 1.0);
    if (e <= 0.5)
        return e * e / 3.0;
    return (exp((e - 0.55991073) / 0.17883277) + 0.28466892) / 12.0;
}

vec3 hlg_light(vec3 e, float low, float peak) {
    vec3 scene = vec3(hlg_inv_oetf(e.r), hlg_inv_oetf(e.g), hlg_inv_oetf(e.b));
    float y_s = dot(scene, BT2020_LUMA);
    if (y_s <= 0.0)
        return vec3(low);
    float gamma = 1.2 + 0.42 * log(max(peak, 1.0) / 1000.0) / log(10.0);
    vec3 display = scene * pow(y_s, gamma - 1.0);
    return low + (peak - low) * display;
}

float mirrored_power(float e, float exponent) {
    float mag = abs(e);
    return mag > 0.0 ? sign(e) * pow(mag, exponent) : 0.0;
}

float srgb(float e) {
    return e <= 0.04045 ? e / 12.92 : pow((e + 0.055) / 1.055, 2.4);
}

// The light a value stands for, in cd/m².
vec3 light(vec3 e) {
    float low = source_lum.x;
    float high = source_lum.y;
    if (is(11.0))
        return 10000.0 * vec3(pq(e.r), pq(e.g), pq(e.b));
    if (is(13.0))
        return hlg_light(e, low, tf_power);
    if (is(1.0)) {
        // BT.1886, from the display's black and white.
        float white = pow(high, 1.0 / 2.4);
        float black = pow(low, 1.0 / 2.4);
        float span = max(white - black, 1e-5);
        float gain = pow(span, 2.4);
        float lift = black / span;
        return gain * pow(max(e + lift, 0.0), vec3(2.4));
    }
    if (is(5.0))
        return low + (tf_power - low) * e;
    if (is(100.0)) {
        vec3 linear = vec3(
            mirrored_power(e.r, tf_power),
            mirrored_power(e.g, tf_power),
            mirrored_power(e.b, tf_power));
        return low + (high - low) * linear;
    }
    vec3 linear;
    if (is(9.0) || is(14.0))
        linear = vec3(srgb(e.r), srgb(e.g), srgb(e.b));
    else
        linear = pow(max(e, 0.0), vec3(tf_power));
    return low + (high - low) * linear;
}

// Light beyond the output's peak, relative to it, eased into its top: from
// a knee at or above where reference white sits, along an extended Reinhard
// shoulder that leaves the knee at full slope and brings the brightest the
// content gets to the peak. Without room above the knee, it is cut at the
// peak. Hue is kept by scaling all three.
vec3 eased(vec3 shown, float brightest, float white) {
    float knee = max(white, 0.75);
    float top = max(shown.r, max(shown.g, shown.b));
    if (brightest <= 1.0 || top <= knee)
        return shown;
    float eased = 1.0;
    if (knee < 1.0) {
        float span = (brightest - knee) / (1.0 - knee);
        float over = (top - knee) / (1.0 - knee);
        float shoulder = over * (1.0 + over / (span * span)) / (1.0 + over);
        eased = knee + (1.0 - knee) * min(shoulder, 1.0);
    }
    return shown * (eased / top);
}

vec3 output_luma_weights() {
    return output_lum.y > 100.0 ? BT2020_LUMA : SRGB_LUMA;
}

vec3 gamut_map_low(vec3 rgb, vec3 luma_weights) {
    float min_c = min(rgb.r, min(rgb.g, rgb.b));
    if (min_c >= 0.0)
        return rgb;
    float luma = dot(rgb, luma_weights);
    if (luma <= 0.0)
        return vec3(0.0);
    float scale = luma / (luma - min_c);
    return max(mix(vec3(luma), rgb, scale), 0.0);
}

vec3 gamut_map_high(vec3 rgb, vec3 luma_weights) {
    float max_c = max(rgb.r, max(rgb.g, rgb.b));
    if (max_c <= 1.0)
        return rgb;
    float luma = dot(rgb, luma_weights);
    if (luma >= 1.0)
        return vec3(1.0);
    float scale = (1.0 - luma) / (max_c - luma);
    return clamp(mix(vec3(luma), rgb, scale), 0.0, 1.0);
}

// Black stays black and reference white stays reference white, whatever
// either display makes of them.
vec4 convert(vec4 color) {
    if (color.a <= 0.0)
        return color;
    float low = source_lum.x;
    vec3 relative = (light(color.rgb / color.a) - low) / (source_lum.z - low);
    float white = (output_lum.z - output_lum.x) / (output_lum.y - output_lum.x);
    vec3 luma_weights = output_luma_weights();
    vec3 shown = gamut_map_low(to_output * relative * white, luma_weights);
    float brightest = (source_lum.y - low) / (source_lum.z - low) * white;
    shown = clamp(gamut_map_high(eased(shown, brightest, white), luma_weights), 0.0, 1.0);
    return vec4(pow(shown, vec3(1.0 / 2.2)) * color.a, color.a);
}
