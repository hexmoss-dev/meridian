//_SAMPLED_

#if defined(SHARP)
uniform sampler2D second;
#endif

//_LIGHT_

//_COVERAGE_

//_DITHER_

// The blur, in light, and the shape of glass on it, in its pixels.
uniform vec2 blur_size;
uniform vec2 shape_origin;
uniform vec2 shape_size;
// Top left, top right, bottom right, bottom left. A negative one flares out
// along the edge the glass hangs from: past the side, along the edge above
// or below it, or past the top or bottom where upright is 1, along the
// edge at its left or right.
uniform vec4 radii;
// How far up from its bottom edge it fades out; 0 for a sharp edge.
uniform float fade;
// 0 for none, 1 for dark, 2 for light.
uniform float contrast;
// How clear the glass is, from 0 for frosted to 1 for as clear as it gets.
uniform float clarity;
// SDR white in the blur's light: 1, but for a display in HDR, where what
// shows through is toned as SDR and its highlights kept to SDR white.
uniform float white;
// How deep the band along the edge is where the glass bends what is behind
// it, and how far from where it is what its outermost pixel shows lies,
// both in the blur's pixels; a bend of 0 for glass that bends nothing.
uniform float bezel;
uniform float bend;
// 1 where the band shows what lies just outside the edge, 0 where it shows
// what lies further in.
uniform float bends_outward;
// Top, right, bottom, left: 1 for a side that runs on into what is beside
// it, the edge of the display, a flare or a fade, and bends nothing.
uniform vec4 runs_on;
uniform float upright;
// Output pixels per logical pixel, for physical rim and spill widths.
uniform float scale;
// 1 to draw the optical glass rim and ambient edge light spill; 0 for plain
// blur regions.
uniform float rimmed;
// 1 for a clear refractive optical lens over an unblurred gamma-encoded
// backdrop without frosted contrast veiling; 0 for frosted glass.
uniform float lens;
// From 0 (flat unbent glass) to 1 (full curved bevel), driving rim catchlight
// and corner glint strength alongside clarity.
uniform float refraction;
// 1 when an intra-window backdrop cleared transparent outside the window's
// rounded silhouette so blurred interior pixels renormalize to full alpha.
uniform float normalize_alpha;
// Optional enclosing window clip in blur pixels; active when clip_size > 0.
uniform vec2 clip_origin;
uniform vec2 clip_size;
uniform vec4 clip_radii;

// Rec. 709 and BT.2020 luma weights; a negative white selects BT.2020 so
// glass::Params stays unchanged while HDR works even when white == 1.0.
const vec3 REC709_LUMINANCE = vec3(0.2126, 0.7152, 0.0722);
const vec3 BT2020_LUMINANCE = vec3(0.2627, 0.6780, 0.0593);
// Blurring greys colours out; restore vibrancy without turning natural colours
// neon, slightly stronger inside the curved bevel lip.
const float DARK_SATURATION = 1.28;
const float DARK_CLEAR_SATURATION = 1.12;
const float LIGHT_SATURATION = 1.16;
const float LIGHT_CLEAR_SATURATION = 1.08;
const float LIGHT_CHROMA_FROSTED = 1.14;
const float LIGHT_CHROMA_CLEAR = 1.24;
const float BEVEL_SATURATION = 1.48;
// Dark glass attenuates smoothly like luminous optical glass and rolls off
// bright highlights along a clarity-weighted ceiling: 0% keeps primary and
// muted text above 4.5:1, 50% balances airy transmission with strict WCAG AA
// (>= 4.5:1) over pure white, and 50% -> 100% opens smoothly toward clear
// crystal glass so bright highlights and vivid blues glow cleanly through.
const float BRIGHTEST_UNDER_DARK = 0.32;
const float BRIGHTEST_UNDER_MID_DARK = 0.455;
const float BRIGHTEST_UNDER_CLEAR_DARK = 0.68;
const float DARK_GAIN = 1.04;
const float DARK_MID_GAIN = 1.10;
const float DARK_CLEAR_GAIN = 1.14;
const float DARKEST_UNDER_DARK = 0.050;
const float DARKEST_UNDER_MID_DARK = 0.010;
const float DARKEST_UNDER_CLEAR_DARK = 0.005;
// Light glass works in perceptual space: a smooth polynomial max lifts dark
// backdrops to a luminous translucent pearl floor at 0%-50% clarity (strict
// WCAG AA >= 4.5:1 over pure black) and opens smoothly from 50% -> 100% into
// clear crystal glass while staying virtually clear on bright backdrops.
const float LIGHT_DARK_VEIL = 0.80;
const float LIGHT_DARK_MID_VEIL = 0.53;
const float LIGHT_DARK_CLEAR_VEIL = 0.35;
const float LIGHT_BRIGHT_VEIL = 0.10;
const float LIGHT_BRIGHT_MID_VEIL = 0.01;
const float LIGHT_BRIGHT_CLEAR_VEIL = 0.005;
const float LIGHT_FLOOR_SLOPE = 0.10;
const float LIGHT_KNEE = 0.10;
// Smooth superellipse bevel h(t) = (1 - (1 - t)^2.5)^(1/2.5), avoiding a
// harsh edge fold while bending highlights smoothly around the perimeter.
const float INDEX = 1.65;
const float INV_TURN_SCALE = 0.7619393177;
const float STEEPNESS = 1.8;
// Subtle red/blue prism split along the curved lip, widening past 50% refraction.
const float DISPERSION = 0.030;
const float DISPERSION_HIGH = 0.048;
const float SHARP_DISPERSION = 0.040;
const float SHARP_DISPERSION_HIGH = 0.058;
const float LENS_DISPERSION = 0.055;
// Overhead light angled toward top-left (3-4-5 unit vector): top-left and
// bottom-right curved bevel arcs catch bright opposing crystal highlights
// while top-right and bottom-left stay quiet.
const vec2 LIGHT_DIR = vec2(-0.6, -0.8);

vec4 raw_at(vec2 pixel) {
    vec2 texel = 1.0 / blur_size;
    return texture2D(tex, clamp(pixel * texel, texel * 0.5, 1.0 - texel * 0.5));
}

vec4 at(vec2 pixel) {
    vec4 color = raw_at(pixel);
    return lens > 0.5 ? to_light(color) : color;
}

#if defined(SHARP)
vec4 sharp_at(vec2 pixel) {
    vec2 texel = 1.0 / blur_size;
    return to_light(texture2D(second, clamp(pixel * texel, texel * 0.5, 1.0 - texel * 0.5)));
}

// Smooth optical bevel sharpness weight: peaks along the curved outer Snell
// lip and falls with zero slope to 0 before depth == bezel so glass_sharp
// matches glass_inside seamlessly at the split boundary.
float bevel_sharp_weight(float depth, float tap_step) {
    if (lens > 0.5 || bend <= 0.0 || bezel <= 0.0)
        return 0.0;
    float r = clamp(refraction, 0.0, 1.0);
    if (r <= 0.0)
        return 0.0;
    float c = clamp(clarity, 0.0, 1.0);
    float hi_r = smoothstep(0.5, 1.0, r);
    float hi_c = smoothstep(0.5, 1.0, c);
    float t = clamp(depth / bezel, 0.0, 1.0);
    float edge_end = mix(0.70, 0.88, hi_r);
    float profile = smoothstep(edge_end, 0.0, t);
    float shaped = mix(profile * sqrt(profile), profile, 0.45 * hi_r);
    float r_gain = r * (1.80 - 0.80 * r) + 0.08 * hi_r;
    float c_gain = mix(0.64, 0.95, c) + 0.05 * hi_c;
    // Attenuate 1x sharp mix where Snell curvature stretches source spacing
    // past 1 texel between adjacent taps so thin strokes glide without jumping.
    float stretch_aa = 1.0 / (1.0 + max(tap_step - 1.0, 0.0) * 0.55);
    return clamp(shaped * r_gain * c_gain * stretch_aa, 0.0, 0.86);
}

vec4 sharp_ray(vec2 pixel, vec2 shift, float shift_mag) {
    vec4 green = sharp_at(pixel + shift);
    float disp = mix(
        SHARP_DISPERSION,
        SHARP_DISPERSION_HIGH,
        smoothstep(0.5, 1.0, clamp(refraction, 0.0, 1.0))
    );
    if (disp * abs(shift_mag) < 0.15)
        return green;
    vec4 red = sharp_at(pixel + shift * (1.0 + disp));
    vec4 blue = sharp_at(pixel + shift * (1.0 - disp));
    float alpha_min = min(min(red.a, green.a), blue.a);
    if (alpha_min < 0.99)
        return green;
    return vec4(red.r, green.g, blue.b, alpha_min);
}
#endif

// Perceptual adaptive pearl frost for light glass: returns gamma-2.2 encoded
// SDR color directly so callers avoid a linear round-trip.
vec3 through_light_glass(vec3 color, float bevel_edge, vec3 luma) {
    vec3 enc = pow(clamp(color, 0.0, 1.0), vec3(1.0 / 2.2));
    float el = dot(enc, luma);
    float c = clamp(clarity, 0.0, 1.0);
    float hi_c = smoothstep(0.5, 1.0, c);
    float bright_curve_t = c * (0.28 + 0.72 * c);
    float floor_l = mix(LIGHT_DARK_VEIL, LIGHT_DARK_MID_VEIL, c)
        + (LIGHT_DARK_CLEAR_VEIL - LIGHT_DARK_MID_VEIL) * hi_c;
    float bright_veil = mix(LIGHT_BRIGHT_VEIL, LIGHT_BRIGHT_MID_VEIL, bright_curve_t)
        + (LIGHT_BRIGHT_CLEAR_VEIL - LIGHT_BRIGHT_MID_VEIL) * hi_c;
    float floor_curve = floor_l + LIGHT_FLOOR_SLOPE * el;
    float bright_curve = mix(el, 1.0, bright_veil);
    float h = max(LIGHT_KNEE - abs(floor_curve - bright_curve), 0.0) / LIGHT_KNEE;
    float target_l = min(max(floor_curve, bright_curve) + 0.25 * LIGHT_KNEE * h * h, 1.0);
    float veil = el < 0.9999
        ? clamp((target_l - el) / (1.0 - el), bright_veil, 1.0)
        : bright_veil;
    float lift = clamp(
        (veil - bright_veil) / max(floor_l - bright_veil, 1e-4),
        0.0,
        1.0
    );
    vec3 pearl_tint = vec3(0.992, 0.996, 1.0) / dot(vec3(0.992, 0.996, 1.0), luma);
    vec3 base = mix(vec3(target_l), min(vec3(target_l) * pearl_tint, 1.0), veil);
    float bright_sat = mix(LIGHT_SATURATION, LIGHT_CLEAR_SATURATION, c) * (1.0 - bright_veil);
    float dark_chroma = mix(LIGHT_CHROMA_FROSTED, LIGHT_CHROMA_CLEAR, c);
    float chroma_gain = mix(bright_sat, dark_chroma, lift);
    chroma_gain = mix(chroma_gain, min(chroma_gain * 1.25, BEVEL_SATURATION), bevel_edge);
    float least = min(min(enc.r, enc.g), enc.b);
    if (least < el)
        chroma_gain = min(chroma_gain, max(1.0, (el - 0.5 * least) / (el - least)));
    vec3 raw = base + chroma_gain * (enc - el);
    float excess = max(max(max(raw.r, raw.g), raw.b) - 1.0, 0.0);
    float pull_cap = mix(0.08, 0.0, c);
    return clamp(raw - vec3(min(0.30 * excess, pull_cap)), 0.0, 1.0);
}

// Luminous optical attenuation for dark glass in linear SDR light.
vec3 through_dark_glass(vec3 color, float bevel_edge, vec3 luma) {
    color = max(color, 0.0);
    float c = clamp(clarity, 0.0, 1.0);
    float hi_c = smoothstep(0.5, 1.0, c);
    float grey = dot(color, luma);
    float saturation = mix(mix(DARK_SATURATION, DARK_CLEAR_SATURATION, c), BEVEL_SATURATION, bevel_edge);
    float least = min(min(color.r, color.g), color.b);
    if (least < grey)
        saturation = min(saturation, max(1.0, (grey - 0.5 * least) / (grey - least)));
    color = max(grey + saturation * (color - grey), 0.0);
    float luminance = max(dot(color, luma), 0.0);
    float ceil_enc = mix(BRIGHTEST_UNDER_DARK, BRIGHTEST_UNDER_MID_DARK, c)
        + (BRIGHTEST_UNDER_CLEAR_DARK - BRIGHTEST_UNDER_MID_DARK) * hi_c;
    float ceil_lin = pow(ceil_enc, 2.2);
    float gain = mix(DARK_GAIN, DARK_MID_GAIN, c) + (DARK_CLEAR_GAIN - DARK_MID_GAIN) * hi_c;
    float floor_enc = mix(DARKEST_UNDER_DARK, DARKEST_UNDER_MID_DARK, c)
        + (DARKEST_UNDER_CLEAR_DARK - DARKEST_UNDER_MID_DARK) * hi_c;
    float floor_lin = pow(floor_enc, 2.2);
    float clamped_lum = min(luminance, 1.0);
    // Cubic soft-clip optical transmission keeps dark and vivid backdrops
    // luminous while clamping bright white smoothly under the clarity ceiling.
    float scaled = clamped_lum * gain;
    float ratio = scaled / max(ceil_lin, 1e-4);
    float toned = scaled * pow(1.0 + ratio * ratio * ratio, -1.0 / 3.0);
    float target = floor_lin + toned * (1.0 - floor_lin / max(ceil_lin, 1e-4));
    if (luminance > 1e-6) {
        color *= target / luminance;
        // Compensate perceptual chroma loss when bright scenes compress under
        // lower clarity so blue skies and rich hues stay vibrant instead of grey.
        float compress = clamp(1.0 - target / max(clamped_lum, 1e-6), 0.0, 1.0);
        float t_lum = max(dot(color, luma), 0.0);
        float boost = 1.0 + 0.35 * compress * (1.0 - 0.35 * c);
        float t_least = min(min(color.r, color.g), color.b);
        if (t_least < t_lum)
            boost = min(boost, max(1.0, (t_lum - 0.45 * t_least) / (t_lum - t_least)));
        color = max(t_lum + boost * (color - t_lum), 0.0);
        // Gently keep extreme bright warm cream from turning olive under heavy
        // frost without greying out cool or saturated backdrops.
        float rel_warm = (color.r - color.b) / max(t_lum, 1e-4);
        float warm = smoothstep(0.0, 1.2, rel_warm) * smoothstep(0.75, 0.97, clamped_lum);
        float cool_tame = mix(0.18, 0.0, c) * warm * (1.0 - bevel_edge);
        vec3 neutral = vec3(0.96, 0.98, 1.04) * t_lum;
        color = mix(color, neutral, cool_tame);
    } else {
        color = vec3(0.96, 0.98, 1.04) * target;
    }
    return clamp(color, 0.0, 1.0);
}

// How far aside light through the bevel at t is turned, from 0 where the
// band ends inside (t = 1) to 1 at the edge (t = 0): Snell tangent along the
// superellipse bevel h(t) = (1 - (1 - t)^2.5)^(1/2.5).
float turned(float t) {
    float u = 1.0 - clamp(t, 0.0, 1.0);
    float u_pow = u * sqrt(u);
    float rise = STEEPNESS * u_pow;
    float run = pow(max(1.0 - u_pow * u, 0.0), 0.6);
    float hypotenuse = inversesqrt(rise * rise + run * run);
    float sine = rise * hypotenuse;
    float cosine = run * hypotenuse;
    float refracted_sine = sine / INDEX;
    float refracted_cosine = sqrt(1.0 - refracted_sine * refracted_sine);
    float tangent = (sine * refracted_cosine - cosine * refracted_sine)
        / (cosine * refracted_cosine + sine * refracted_sine);
    return tangent * INV_TURN_SCALE;
}

// Out of the shape from its nearest edge, along the normal of edge_distance
// and round each corner at least as far as the band is deep, so that the way
// out turns smoothly through it.
vec2 outward(vec2 p, vec2 size, vec4 corners) {
    vec2 half_size = size * 0.5;
    float shorter = min(half_size.x, half_size.y);
    vec2 q = p - half_size;
    vec4 at_least = max(corners, bezel);
    float radius = q.x < 0.0 ? (q.y < 0.0 ? at_least.x : at_least.w) : (q.y < 0.0 ? at_least.y : at_least.z);
    radius = min(radius, shorter);
    vec2 dir;
    if (simple_corners > 0.5 || radius >= shorter - 0.01) {
        vec2 d = abs(q) - half_size + radius;
        dir = d.x > 0.0 && d.y > 0.0 ? normalize(d) : (d.x > d.y ? vec2(1.0, 0.0) : vec2(0.0, 1.0));
    } else {
        float largest = max(max(at_least.x, at_least.y), max(at_least.z, at_least.w)) * CONTINUOUS;
        float span = radius * CONTINUOUS * min(1.0, shorter / max(largest, 1e-6));
        vec2 d = abs(q) - half_size + span;
        vec2 bent = max(d, 0.0);
        vec2 sq = bent * bent;
        dir = dot(sq, sq) > 1e-8 ? normalize(sq) : (d.x > d.y ? vec2(1.0, 0.0) : vec2(0.0, 1.0));
    }
    return dir * vec2(q.x < 0.0 ? -1.0 : 1.0, q.y < 0.0 ? -1.0 : 1.0);
}

vec4 blur_ray(vec2 pixel, float depth, vec2 normal, float dir) {
    float shift_mag = dir * bend * turned(depth / bezel);
    vec2 shift = normal * shift_mag;
    vec4 green = at(pixel + shift);
    float blur_disp = mix(
        DISPERSION,
        DISPERSION_HIGH,
        smoothstep(0.5, 1.0, clamp(refraction, 0.0, 1.0))
    );
    float disp = lens > 0.5 ? LENS_DISPERSION : blur_disp;
    float disp_min = lens > 0.5 ? 0.15 : 0.25;
    if (disp * abs(shift_mag) < disp_min)
        return green;
    vec4 red = at(pixel + shift * (1.0 + disp));
    vec4 blue = at(pixel + shift * (1.0 - disp));
    return vec4(red.r, green.g, blue.b, max(max(red.a, green.a), blue.a));
}

#if defined(SHARP)
vec4 sharp_bevel(vec2 pixel, float depth, vec2 normal, float dir, vec4 blur_color) {
    float t = clamp(depth / bezel, 0.0, 1.0);
    float foot = min(mix(0.65, 0.95, 1.0 - t), max(bezel * 0.25, 0.5));
    vec2 tangent = vec2(-normal.y, normal.x);
    float r0 = -1.25 * foot;
    float r1 = -0.75 * foot;
    float r2 = -0.25 * foot;
    float r3 = 0.25 * foot;
    float r4 = 0.75 * foot;
    float r5 = 1.25 * foot;
    float s0 = dir * bend * turned(clamp(depth - r0, 0.0, bezel) / bezel);
    float s1 = dir * bend * turned(clamp(depth - r1, 0.0, bezel) / bezel);
    float s2 = dir * bend * turned(clamp(depth - r2, 0.0, bezel) / bezel);
    float s3 = dir * bend * turned(clamp(depth - r3, 0.0, bezel) / bezel);
    float s4 = dir * bend * turned(clamp(depth - r4, 0.0, bezel) / bezel);
    float s5 = dir * bend * turned(clamp(depth - r5, 0.0, bezel) / bezel);
    float tap_step = max(abs((r5 + s5) - (r0 + s0)) * 0.2, abs((r3 + s3) - (r2 + s2)));
    float sharp_w = bevel_sharp_weight(depth, tap_step);
    if (sharp_w <= 0.001)
        return blur_color;
    // Six-tap radial tent with gentle tangential stagger keeps thin strokes
    // gliding smoothly across Snell compression while weighting each tap by
    // sharp alpha so transparent pixels outside a clip fall back to blur.
    vec4 t0 = sharp_ray(pixel + normal * r0 - tangent * (0.25 * foot), normal * s0, s0);
    vec4 t1 = sharp_ray(pixel + normal * r1 + tangent * (0.30 * foot), normal * s1, s1);
    vec4 t2 = sharp_ray(pixel + normal * r2 - tangent * (0.35 * foot), normal * s2, s2);
    vec4 t3 = sharp_ray(pixel + normal * r3 + tangent * (0.35 * foot), normal * s3, s3);
    vec4 t4 = sharp_ray(pixel + normal * r4 - tangent * (0.30 * foot), normal * s4, s4);
    vec4 t5 = sharp_ray(pixel + normal * r5 + tangent * (0.25 * foot), normal * s5, s5);
    vec4 sum =
        1.0 * mix(blur_color, t0, sharp_w * t0.a) +
        2.0 * mix(blur_color, t1, sharp_w * t1.a) +
        3.0 * mix(blur_color, t2, sharp_w * t2.a) +
        3.0 * mix(blur_color, t3, sharp_w * t3.a) +
        2.0 * mix(blur_color, t4, sharp_w * t4.a) +
        1.0 * mix(blur_color, t5, sharp_w * t5.a);
    return sum / 12.0;
}
#endif

vec4 refracted_at(vec2 pixel, float depth, vec2 normal) {
    if (bend <= 0.0 || bezel <= 0.0 || depth >= bezel || depth < -1.0)
        return at(pixel);
    float dir = bends_outward > 0.5 ? 1.0 : -1.0;
    if (lens > 0.5) {
        float foot = mix(0.75, 2.0, clamp(1.0 - depth / bezel, 0.0, 1.0));
        vec2 o0 = vec2(0.375, -0.125) * foot;
        vec2 o1 = vec2(0.125, 0.375) * foot;
        vec2 o2 = vec2(-0.375, 0.125) * foot;
        vec2 o3 = vec2(-0.125, -0.375) * foot;
        float d0 = clamp(depth - dot(o0, normal), 0.0, bezel);
        float d1 = clamp(depth - dot(o1, normal), 0.0, bezel);
        float d2 = clamp(depth - dot(o2, normal), 0.0, bezel);
        float d3 = clamp(depth - dot(o3, normal), 0.0, bezel);
        return 0.25 * (
            blur_ray(pixel + o0, d0, normal, dir) +
            blur_ray(pixel + o1, d1, normal, dir) +
            blur_ray(pixel + o2, d2, normal, dir) +
            blur_ray(pixel + o3, d3, normal, dir));
    }
    float clamped = clamp(depth, 0.0, bezel);
    vec4 blur_color = blur_ray(pixel, clamped, normal, dir);
#if defined(SHARP)
    if (bevel_sharp_weight(clamped, 0.0) > 0.001)
        return sharp_bevel(pixel, clamped, normal, dir, blur_color);
#endif
    return blur_color;
}

// Directional Fresnel bevel catchlight peaking along top-left and
// bottom-right curved arcs, tapering along straight edges, with rim width,
// outer cut-edge weight, and corner glint spread scaled dynamically from
// compact pills/lenses up to large sheets by the shape's logical minor size.
vec3 optical_rim(
    vec3 rgb,
    float depth,
    vec2 normal,
    vec2 rel,
    bool light,
    float bg_lum,
    bool is_lens
) {
    float c = clamp(clarity, 0.0, 1.0);
    float r = clamp(refraction, 0.0, 1.0);
    float hi_c = smoothstep(0.5, 1.0, c);
    float hi_r = smoothstep(0.5, 1.0, r);
    float crystal_rim = hi_r * mix(0.55, 1.0, hi_c);
    float px = max(scale, 1.0);
    float minor = min(shape_size.x, shape_size.y) / px;
    float size_t = smoothstep(0.0, 1.0, sqrt(clamp((minor - 24.0) / 196.0, 0.0, 1.0)));
    float rel_len2 = dot(rel, rel);
    vec2 dir_p = rel_len2 > 1e-6 ? rel * inversesqrt(rel_len2) : vec2(0.0, -1.0);
    float facing = mix(dot(normal, LIGHT_DIR), dot(dir_p, LIGHT_DIR), 0.35);
    float dir_weight = facing >= 0.0 ? 1.0 : mix(0.85, 0.94, hi_r);
    float directional = pow(abs(facing), 2.3) * dir_weight;
    float corner_curve = 2.0 * abs(normal.x * normal.y);
    float rim_base = (light ? 0.08 : 0.07) + 0.04 * crystal_rim;
    float flat_lit = 0.42 + 0.30 * directional;
    float curved_lit = clamp(
        (rim_base + (1.0 - rim_base) * directional)
            * (1.0 + mix(0.28, 0.50, hi_r) * corner_curve),
        0.0,
        1.0
    );
    float lit = mix(flat_lit, curved_lit, r);

    // Outer cut-edge separation scales gently with backdrop brightness, pane
    // minor size, and clarity/refraction so glass never looks heavily outlined.
    float shade_w = clamp(mix(0.52, 0.85, size_t) * px, 0.68, 1.85);
    float outer_mask = 1.0 - smoothstep(shade_w - 0.35, shade_w + 0.4, depth);
    float bright_bg = smoothstep(0.24, 0.82, bg_lum);
    float very_bright = smoothstep(0.72, 0.96, bg_lum);
    float side_weight = 0.75 + 0.25 * (normal.x * normal.x);
    float size_cut = mix(0.84, 1.08, size_t);
    float edge_mod = mix(0.82, 1.0, 0.5 * c + 0.5 * r);
    float dark_k = ((light
        ? mix(0.05, 0.15, bright_bg) * side_weight * size_cut
        : mix(0.025, 0.13, bright_bg) * side_weight * size_cut
            * (1.0 - 0.50 * directional * (1.0 - 0.7 * very_bright))) * edge_mod)
        + 0.03 * bright_bg * crystal_rim;
    rgb = max(mix(rgb, rgb * (1.0 - dark_k) - vec3(0.012 * dark_k), outer_mask), 0.0);

    // Specular hairline, curved bevel Fresnel roll-off, and corner bevel glint
    // scale from compact pills up to large cards with clarity and refraction.
    float lit_start = light
        ? max(shade_w, mix(0.78, 1.05, size_t) * px)
        : mix(0.18, 0.62, very_bright) * px;
    float lit_w = clamp(mix(0.82, 1.38, size_t) * px, 0.85, 3.0);
    float hairline = clamp(
        min(depth + 0.5, lit_start + lit_w) - max(depth - 0.5, lit_start),
        0.0,
        1.0
    );
    float lip_w = clamp(
        bezel > 0.0 ? bezel * 0.60 : mix(2.8, 4.4, size_t) * px,
        2.8 * px,
        4.5 * px
    );
    lip_w = min(lip_w, max(4.9 * px - lit_start, 2.0 * px));
    float lip_t = clamp((depth - lit_start) / lip_w, 0.0, 1.0);
    float lip_u = 1.0 - lip_t;
    float lip_rise = 2.8 * lip_u;
    float lip_run = sqrt(max(1.0 - lip_u * lip_u, 0.0));
    float cos_theta = lip_run * inversesqrt(lip_rise * lip_rise + lip_run * lip_run);
    float lip_mask = smoothstep(lit_start - 0.5, lit_start + 0.5, depth);
    float bevel_fresnel = pow(1.0 - cos_theta, 3.0) * lip_mask;
    float rim_profile = (mix(0.88, 0.68, r) + 0.18 * crystal_rim) * hairline
        + r * (is_lens ? 0.44 : mix(0.28, 0.52, c) + 0.22 * crystal_rim) * bevel_fresnel;
    float glint_spread = mix(0.70, 2.10, size_t) * px;
    float glint_strength = mix(0.07, 0.15, size_t)
        * r
        * (is_lens ? 1.0 : mix(0.55, 1.15, c))
        * (1.0 + 1.50 * crystal_rim);
    float corner_glint = smoothstep(lit_start + lit_w + glint_spread, lit_start, depth)
        * corner_curve
        * directional
        * directional
        * glint_strength;
    float clarity_mod = mix(0.58, 1.34, c) + 0.08 * hi_c;
    float refract_mod = mix(0.68, 1.24, r) + 0.18 * hi_r;
    float spec_strength = is_lens
        ? (light ? mix(0.52, 0.42, bright_bg) : mix(0.48, 0.54, bright_bg))
            * mix(0.68, 1.12, r)
        : (light ? mix(0.45, 0.37, bright_bg) : mix(0.41, 0.47, bright_bg))
            * mix(0.92, 1.06, size_t)
            * clarity_mod
            * refract_mod;
    float spec_cap = mix(0.70, 0.90, crystal_rim);
    float spec = clamp(lit * spec_strength * rim_profile + corner_glint, 0.0, spec_cap);
    vec3 rim_rgb = mix(
        vec3(1.0),
        clamp(rgb * 1.35 + vec3(0.32), 0.0, 1.0),
        mix(0.40, 0.18, crystal_rim)
    );
    rgb = 1.0 - (1.0 - rgb) * (1.0 - rim_rgb * spec);
    return clamp(rgb, 0.0, 1.0);
}

// Coverage of the flare at corner, for a negative radius: outward points
// away from the side it is past, inward into the shape from the edge it
// runs along.
float flare(vec2 p, float radius, vec2 corner, vec2 outward_dir, vec2 inward_dir) {
    float reach = -radius;
    if (reach <= 0.0)
        return 0.0;
    vec2 local = vec2(dot(p - corner, outward_dir), dot(p - corner, inward_dir));
    if (local.x < 0.0 || local.y < 0.0 || local.x > reach || local.y > reach)
        return 0.0;
    return clamp(length(local - reach) - reach + 0.5, 0.0, 1.0);
}

// How much of the pixel centred on p is glass: the rectangle with its
// corners rounded, and the flares beside it.
float shape_coverage(vec2 p) {
    vec2 size = shape_size;
    vec2 left_up = vec2(-1.0, -1.0);
    vec2 right_up = vec2(1.0, -1.0);
    vec2 right_down = vec2(1.0, 1.0);
    vec2 left_down = vec2(-1.0, 1.0);
    vec2 out_axis = upright > 0.5 ? vec2(0.0, 1.0) : vec2(1.0, 0.0);
    vec2 in_axis = out_axis.yx;
    return max(coverage(p, size, max(radii, 0.0)),
               max(max(flare(p, radii.x, vec2(0.0), left_up * out_axis, -left_up * in_axis),
                       flare(p, radii.y, vec2(size.x, 0.0), right_up * out_axis, -right_up * in_axis)),
                   max(flare(p, radii.z, size, right_down * out_axis, -right_down * in_axis),
                       flare(p, radii.w, vec2(0.0, size.y), left_down * out_axis, -left_down * in_axis))));
}

void main() {
    vec2 pixel = v_coords * blur_size;
    vec3 luma = white < 0.0 ? BT2020_LUMINANCE : REC709_LUMINANCE;
    float sdr_white = abs(white);
#if defined(INSIDE)
    vec4 color;
    if (lens > 0.5) {
        vec4 raw = raw_at(pixel);
        if (normalize_alpha > 0.5 && raw.a > 1e-4)
            raw = vec4(raw.rgb / raw.a, 1.0);
        color = raw * alpha;
    } else {
        color = at(pixel);
        float out_a = normalize_alpha > 0.5 ? (color.a > 1e-4 ? 1.0 : 0.0) : color.a;
        if (contrast > 1.5 && color.a > 0.0) {
            vec3 sdr = through_light_glass(color.rgb / (color.a * sdr_white), 0.0, luma);
            float white_enc = sdr_white == 1.0 ? 1.0 : pow(max(sdr_white, 1e-6), 1.0 / 2.2);
            color = vec4(sdr * white_enc * out_a, out_a) * alpha;
        } else {
            if (contrast > 0.5 && color.a > 0.0) {
                color = vec4(through_dark_glass(color.rgb / (color.a * sdr_white), 0.0, luma) * sdr_white * out_a, out_a);
            } else if (normalize_alpha > 0.5 && color.a > 1e-4) {
                color = vec4(color.rgb / color.a, 1.0);
            }
            color = to_encoded(color) * alpha;
        }
    }
#else
    vec2 p = pixel - shape_origin;
    float cov = shape_coverage(p);
    if (clip_size.x > 0.0 && clip_size.y > 0.0) {
        cov = min(cov, coverage(pixel - clip_origin, clip_size, clip_radii));
    }
    float faded = fade > 0.0 ? smoothstep(0.0, fade, shape_size.y - p.y) : 1.0;
    if (cov <= 0.0 || faded <= 0.0) {
        gl_FragColor = dithered(debug_tinted(vec4(0.0)));
        return;
    }
    float px = max(scale, 1.0);
    float rim_band = 5.0 * px;
    float band = max(bend > 0.0 ? bezel : 0.0, rimmed > 0.5 ? rim_band : 0.0);
    float beyond = max(bezel, rim_band) + max(0.0, -min(min(radii.x, radii.y), min(radii.z, radii.w))) + 1.0;
    vec4 out_by = runs_on * beyond;
    vec2 q = p + vec2(out_by.w, out_by.x);
    vec2 expanded = shape_size + vec2(out_by.y + out_by.w, out_by.x + out_by.z);
    vec4 corners = max(radii, 0.0);
    float depth = -edge_distance(q, expanded, corners);
    vec2 normal = (depth < band && depth >= -1.0)
        ? outward(q, expanded, corners)
        : vec2(0.0, -1.0);
    vec4 color = refracted_at(pixel, depth, normal);
    if (rimmed > 0.5 && bend > 0.0 && bezel > 0.0 && depth >= -1.0 && depth < bezel && color.a > 0.0) {
        vec4 outside = at(pixel + normal * (depth + 4.0 * px));
        if (outside.a > 1e-4) {
            float c = clamp(clarity, 0.0, 1.0);
            float r = clamp(refraction, 0.0, 1.0);
            float spill_k = mix(0.055, 0.12, 0.5 * c + 0.5 * r)
                + 0.04 * smoothstep(0.5, 1.0, c) * smoothstep(0.5, 1.0, r);
            float spill = spill_k * exp(-max(depth, 0.0) / max(bezel * 0.35, 1.0)) * outside.a;
            color.rgb = mix(color.rgb, outside.rgb * (color.a / outside.a), spill);
        }
    }
    bool draw_rim = rimmed > 0.5 && depth >= -1.0 && depth < rim_band && color.a > 0.0;
    vec2 half_sz = max(shape_size * 0.5, vec2(1.0));
    vec2 rel = clamp((p - half_sz) / half_sz, -1.0, 1.0);
    float weight = alpha * cov * faded;
    float out_a = normalize_alpha > 0.5 ? (color.a > 1e-4 ? 1.0 : 0.0) : color.a;
    if (lens > 0.5 && color.a > 0.0) {
        if (draw_rim) {
            float white_enc = sdr_white == 1.0 ? 1.0 : pow(max(sdr_white, 1e-6), 1.0 / 2.2);
            vec3 sdr = pow(max(color.rgb / (color.a * sdr_white), 0.0), vec3(1.0 / 2.2));
            bool is_light = contrast > 1.5;
            sdr = optical_rim(sdr, max(depth, 0.0), normal, rel, is_light, dot(sdr, luma), true);
            color = vec4(sdr * white_enc * out_a, out_a) * weight;
        } else {
            vec4 norm = normalize_alpha > 0.5 && color.a > 1e-4
                ? vec4(color.rgb / color.a, 1.0)
                : color;
            color = to_encoded(norm) * weight;
        }
    } else if (contrast > 0.5 && color.a > 0.0) {
        float bevel_edge = (bend > 0.0 && bezel > 0.0 && depth >= -1.0 && depth < bezel)
            ? pow(1.0 - clamp(depth / bezel, 0.0, 1.0), 3.5)
            : 0.0;
        bool is_light = contrast > 1.5;
        vec3 raw_linear = color.rgb / (color.a * sdr_white);
        vec3 sdr = is_light
            ? through_light_glass(raw_linear, bevel_edge, luma)
            : pow(through_dark_glass(raw_linear, bevel_edge, luma), vec3(1.0 / 2.2));
        if (draw_rim) {
            float bg_lum = dot(pow(clamp(raw_linear, 0.0, 1.0), vec3(1.0 / 2.2)), luma);
            sdr = optical_rim(sdr, max(depth, 0.0), normal, rel, is_light, bg_lum, false);
        }
        float white_enc = sdr_white == 1.0 ? 1.0 : pow(max(sdr_white, 1e-6), 1.0 / 2.2);
        color = vec4(sdr * white_enc * out_a, out_a) * weight;
    } else if (draw_rim) {
        float white_enc = sdr_white == 1.0 ? 1.0 : pow(max(sdr_white, 1e-6), 1.0 / 2.2);
        vec3 sdr = pow(max(color.rgb / (color.a * sdr_white), 0.0), vec3(1.0 / 2.2));
        sdr = optical_rim(sdr, max(depth, 0.0), normal, rel, false, dot(sdr, luma), false);
        color = vec4(sdr * white_enc * out_a, out_a) * weight;
    } else {
        vec4 norm = normalize_alpha > 0.5 && color.a > 1e-4
            ? vec4(color.rgb / color.a, 1.0)
            : color;
        color = to_encoded(norm) * weight;
    }
#endif

    gl_FragColor = dithered(debug_tinted(color));
}
