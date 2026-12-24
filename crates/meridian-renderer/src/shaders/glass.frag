//_SAMPLED_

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
// 0 for none, 1 for dark, 2 for light, 3 for adaptive.
uniform float contrast;
// How clear the glass is, from 0 for frosted to 1 for as clear as it gets.
uniform float clarity;
// SDR white in the blur's light: 1, but for a display in HDR, where what
// shows through is toned as SDR and its highlights kept to SDR white.
uniform float white;
// Convex squircle bevel width and physical slab thickness, both in the blur's
// pixels; a bend of 0 disables edge refraction.
uniform float bezel;
uniform float bend;
// 1 where the band shows what lies just outside the edge, 0 where it shows
// what lies further in.
uniform float bends_outward;
// Top, right, bottom, left: 1 for a side that runs on into what is beside
// it, the edge of the display, a flare or a fade, and bends nothing.
uniform vec4 runs_on;
uniform float upright;
// Output pixels per logical pixel, for physical rim widths.
uniform float scale;
// 1 to draw the optical glass rim; 0 for plain blur regions.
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
// Subtle interior saturation restoration after blurring; vivid chromatic rim
// color comes from rim-masked saturation in optical_rim.
const float DARK_SATURATION = 1.06;
const float DARK_CLEAR_SATURATION = 1.04;
const float LIGHT_SATURATION = 1.06;
const float LIGHT_CLEAR_SATURATION = 1.03;
const float LIGHT_CHROMA_FROSTED = 1.06;
const float LIGHT_CHROMA_CLEAR = 1.08;
// Dark glass attenuates smoothly like luminous optical glass and rolls off
// bright highlights along a clarity-weighted ceiling: 0% keeps primary and
// muted text above 4.5:1, 50% transmits luminous midtones while keeping strict
// WCAG AA (>= 4.5:1) over pure white, and 50% -> 100% opens smoothly toward
// clear crystal glass.
const float BRIGHTEST_UNDER_DARK = 0.32;
const float BRIGHTEST_UNDER_MID_DARK = 0.58;
const float BRIGHTEST_UNDER_CLEAR_DARK = 0.78;
const float DARK_GAIN = 1.04;
const float DARK_MID_GAIN = 1.14;
const float DARKEST_UNDER_DARK = 0.050;
const float DARKEST_UNDER_MID_DARK = 0.010;
const float DARKEST_UNDER_CLEAR_DARK = 0.005;
// Light glass works in perceptual space: a smooth polynomial max lifts dark
// backdrops to a luminous translucent pearl floor at 0%-50% clarity (strict
// WCAG AA >= 4.5:1 over pure black) and opens smoothly from 50% -> 100% into
// clear crystal glass while staying virtually clear on bright backdrops.
const float LIGHT_DARK_VEIL = 0.80;
const float LIGHT_DARK_MID_VEIL = 0.225;
const float LIGHT_BRIGHT_VEIL = 0.06;
const float LIGHT_BRIGHT_MID_VEIL = 0.01;
const float LIGHT_BRIGHT_CLEAR_VEIL = 0.005;
const float LIGHT_FLOOR_SLOPE = 0.10;
const float LIGHT_KNEE = 0.10;
// Physical crown glass refractive index for the convex squircle bevel
// f(t) = (1 - (1 - t)^4)^(1/4) with slab-thickness ray displacement.
const float INDEX = 1.5;
// Corner-modulated chromatic dispersion for clear interactive lenses
// (`lens > 0.5`); frosted glass derives colored rims from linear chroma glint
// without RGB channel splitting.
const float LENS_DISPERSION = 0.05;
// Convex interior magnification for interactive optical lenses (`lens > 0.5`).
const float LENS_MAGNIFICATION = 0.20;
// 45-degree diagonal light from top-left to bottom-right and its orthogonal
// axis for tangential silhouette separation over bright backdrops.
const vec2 LIGHT_DIR = vec2(-0.70710678, -0.70710678);
const vec2 PERP_LIGHT = vec2(0.70710678, -0.70710678);

vec4 raw_at(vec2 pixel) {
    vec2 texel = 1.0 / blur_size;
    return texture2D(tex, clamp(pixel * texel, texel * 0.5, 1.0 - texel * 0.5));
}

vec4 at(vec2 pixel) {
    vec4 color = raw_at(pixel);
    return lens > 0.5 ? to_light(color) : color;
}

vec2 magnify_pixel(vec2 pixel) {
    if (lens <= 0.5)
        return pixel;
    float r = clamp(refraction, 0.0, 1.0);
    float mag_k = LENS_MAGNIFICATION * max(r, 0.5);
    if (mag_k <= 0.0)
        return pixel;
    vec2 free_axes = vec2(
        runs_on.w < 0.5 && runs_on.y < 0.5 ? 1.0 : 0.0,
        runs_on.x < 0.5 && runs_on.z < 0.5 ? 1.0 : 0.0
    );
    vec2 local = (pixel - shape_origin) - shape_size * 0.5;
    return pixel - local * (mag_k * free_axes);
}

// Continuous optical transmission without luminance ceiling clamping or milky
// white floor lifting, keeping natural interior saturation.
vec3 through_adaptive_glass(vec3 color, vec3 luma) {
    color = max(color, 0.0);
    float c = clamp(clarity, 0.0, 1.0);
    float grey = dot(color, luma);
    float saturation = mix(1.04, 1.06, c);
    float least = min(min(color.r, color.g), color.b);
    if (least < grey)
        saturation = min(saturation, max(1.0, (grey - 0.5 * least) / (grey - least)));
    color = max(grey + saturation * (color - grey), 0.0);
    return pow(clamp(color, 0.0, 1.0), vec3(1.0 / 2.2));
}

// Perceptual adaptive pearl frost for light glass: returns gamma-2.2 encoded
// SDR color directly so callers avoid a linear round-trip.
vec3 through_light_glass(vec3 color, vec3 luma) {
    vec3 enc = pow(clamp(color, 0.0, 1.0), vec3(1.0 / 2.2));
    float el = dot(enc, luma);
    float c = clamp(clarity, 0.0, 1.0);
    float hi_c = smoothstep(0.5, 1.0, c);
    float bright_curve_t = c * (0.28 + 0.72 * c);
    float floor_l = mix(LIGHT_DARK_VEIL, LIGHT_DARK_MID_VEIL, c);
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
    float least = min(min(enc.r, enc.g), enc.b);
    if (least < el)
        chroma_gain = min(chroma_gain, max(1.0, (el - 0.5 * least) / (el - least)));
    vec3 raw = base + chroma_gain * (enc - el);
    float excess = max(max(max(raw.r, raw.g), raw.b) - 1.0, 0.0);
    float pull_cap = mix(0.08, 0.0, c);
    return clamp(raw - vec3(min(0.30 * excess, pull_cap)), 0.0, 1.0);
}

// Luminous optical attenuation for dark glass in linear SDR light.
vec3 through_dark_glass(vec3 color, vec3 luma) {
    color = max(color, 0.0);
    float c = clamp(clarity, 0.0, 1.0);
    float hi_c = smoothstep(0.5, 1.0, c);
    float grey = dot(color, luma);
    float saturation = mix(DARK_SATURATION, DARK_CLEAR_SATURATION, c);
    float least = min(min(color.r, color.g), color.b);
    if (least < grey)
        saturation = min(saturation, max(1.0, (grey - 0.5 * least) / (grey - least)));
    color = max(grey + saturation * (color - grey), 0.0);
    float luminance = max(dot(color, luma), 0.0);
    float ceil_enc = mix(BRIGHTEST_UNDER_DARK, BRIGHTEST_UNDER_MID_DARK, c)
        + (BRIGHTEST_UNDER_CLEAR_DARK - BRIGHTEST_UNDER_MID_DARK) * hi_c;
    float ceil_lin = pow(ceil_enc, 2.2);
    float gain = mix(DARK_GAIN, DARK_MID_GAIN, c);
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
        float cool_tame = mix(0.18, 0.0, c) * warm;
        vec3 neutral = vec3(0.96, 0.98, 1.04) * t_lum;
        color = mix(color, neutral, cool_tame);
    } else {
        color = vec3(0.96, 0.98, 1.04) * target;
    }
    return clamp(color, 0.0, 1.0);
}

// Physical ray displacement along the convex squircle bevel
// f(t) = (1 - (1 - t)^4)^(1/4) with refractive index INDEX through slab
// thickness plus local bevel height:
// dx(t) = (thickness + height_scale * f(t)) * tan(theta_i - theta_r).
float bevel_displacement(float t, float thickness) {
    float u = 1.0 - clamp(t, 0.0, 1.0);
    if (u <= 0.0 || thickness <= 0.0)
        return 0.0;
    float u2 = u * u;
    float u3 = u2 * u;
    float u4 = u2 * u2;
    float f4 = max(1.0 - u4, 0.0);
    float f = f4 > 0.0 ? pow(f4, 0.25) : 0.0;
    float rise = u3;
    float run = f4 > 0.0 ? pow(f4, 0.75) : 0.0;
    float inv_h = inversesqrt(rise * rise + run * run);
    float sin_i = rise * inv_h;
    float cos_i = run * inv_h;
    float sin_r = sin_i / INDEX;
    float cos_r = sqrt(max(1.0 - sin_r * sin_r, 0.0));
    float tan_delta = (sin_i * cos_r - cos_i * sin_r)
        / (cos_i * cos_r + sin_i * sin_r);
    float height_scale = min(bezel, thickness);
    return (thickness + height_scale * f) * tan_delta;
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
        float optical_radius = simple_corners > 0.5 ? min(radius * 1.5, shorter) : radius;
        vec2 d = abs(q) - half_size + optical_radius;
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

vec4 sample_dispersed(vec2 base, vec2 shift, float shift_mag, float disp, float disp_min) {
    vec4 green = at(base + shift);
    if (disp * abs(shift_mag) < disp_min)
        return green;
    vec4 red = at(base + shift * (1.0 - disp));
    vec4 blue = at(base + shift * (1.0 + disp));
    return vec4(red.r, green.g, blue.b, max(max(red.a, green.a), blue.a));
}

float clamped_displacement(float depth, float thickness) {
    float disp = bevel_displacement(depth / bezel, thickness);
    if (bends_outward <= 0.5) {
        float half_minor = 0.5 * min(shape_size.x, shape_size.y);
        disp = min(disp, max((half_minor - depth) * 0.90, 0.0));
    }
    return disp;
}

vec4 blur_ray(vec2 pixel, float depth, vec2 normal, float dir) {
    float a = clamp(alpha, 0.0, 1.0);
    float thickness = lens > 0.5 ? bend : bend * a * a;
    float shift_mag = dir * clamped_displacement(depth, thickness);
    if (lens > 0.5) {
        float corner_disp = LENS_DISPERSION * 2.0 * abs(normal.x * normal.y);
        return sample_dispersed(pixel, normal * shift_mag, shift_mag, corner_disp, 0.10);
    }
    float px = max(scale, 1.0);
    if (depth < 4.0 * px && abs(shift_mag) > 6.0 * px) {
        float step_r = min(0.5 * px, max(bezel * 0.15, 0.25));
        float s0 = dir * clamped_displacement(clamp(depth - step_r, 0.0, bezel), thickness);
        float s1 = dir * clamped_displacement(clamp(depth + step_r, 0.0, bezel), thickness);
        float half_span = clamp(abs(s0 - s1) * 0.25, 1.0 * px, 2.0 * px);
        if (bends_outward <= 0.5) {
            float half_minor = 0.5 * min(shape_size.x, shape_size.y);
            half_span = min(half_span, max(half_minor - depth - abs(shift_mag) - 0.5, 0.0));
        }
        vec4 c0 = at(pixel - normal * half_span + normal * shift_mag);
        vec4 c1 = at(pixel + normal * half_span + normal * shift_mag);
        return 0.5 * (c0 + c1);
    }
    return at(pixel + normal * shift_mag);
}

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
    return blur_ray(pixel, clamped, normal, dir);
}

// Physical glass edge rim: orthogonal 0.75 logical px transmitted-light dark
// contour + subtle transmitted-only inner bevel shadow for clean separation on
// bright white backdrops with zero dark halo on black, paired with a linear
// chroma-amplified diagonal glint (1.2-1.5 px core + faint 4x bleed).
vec3 optical_rim(
    vec3 rgb,
    float depth,
    vec2 normal,
    vec3 luma,
    bool is_lens
) {
    float c = clamp(clarity, 0.0, 1.0);
    float r = clamp(refraction, 0.0, 1.0);
    float hi_c = smoothstep(0.5, 1.0, c);
    float hi_r = smoothstep(0.5, 1.0, r);
    float px = max(scale, 1.0);
    float minor = min(shape_size.x, shape_size.y) / px;
    float size_t = smoothstep(0.0, 1.0, sqrt(clamp((minor - 24.0) / 196.0, 0.0, 1.0)));

    vec3 transmitted = rgb;
    float base_l = dot(rgb, luma);
    float align = abs(dot(normal, LIGHT_DIR));
    float tangency = abs(dot(normal, PERP_LIGHT));

    float rim_band = 5.0 * px;
    float edge_fade = smoothstep(rim_band, rim_band * 0.70, depth);
    float bright_bg = smoothstep(0.35, 0.85, base_l);

    // Transmitted-light-only orthogonal contour and subtle inner bevel shadow:
    // vanishes on lit arcs (tangency == 0) and on dark/black backdrops while
    // separating cleanly over bright white surfaces.
    float contour_w = 0.75 * px;
    float contour_band = 1.0 - smoothstep(0.0, contour_w + 0.5, depth);
    float contour_k = contour_band * (tangency * tangency) * 0.28 * bright_bg;
    float bevel_t = clamp(depth / rim_band, 0.0, 1.0);
    float bevel_shadow = (1.0 - bevel_t) * (1.0 - bevel_t)
        * (0.35 + 0.65 * tangency)
        * 0.036;
    rgb = max(rgb - transmitted * (contour_k + bevel_shadow), 0.0);

    // Linear chroma-amplified glint: tight 1.2-1.5 logical px core plus faint
    // 4x inward bleed, tinted directly by linear backdrop chroma.
    float core_w = mix(1.20, 1.50, size_t) * px;
    float core = exp(-(depth * depth) / (0.65 * core_w * core_w));
    float bleed = 0.21 * exp(-depth / (1.8 * core_w));
    float radial_glint = (core + bleed) * edge_fade / 1.21;
    float dir_glint = pow(align, 2.4);
    float glint_lum = is_lens ? 1.55 : mix(1.35, 1.95, c);
    float glint_vib = is_lens ? 2.40 : mix(2.60, 3.00, 0.5 * c + 0.5 * r);
    float glint_peak = is_lens
        ? mix(0.20, 0.34, r) * mix(1.0, 0.55, bright_bg)
        : mix(0.13, 0.30, 0.5 * c + 0.5 * r) + 0.56 * hi_c * hi_r;
    float glint = clamp(dir_glint * radial_glint * glint_peak, 0.0, 0.80);
    float out_l = dot(rgb, luma);
    vec3 glint_target = vec3(glint_lum) + (rgb - vec3(out_l)) * glint_vib;
    return clamp(mix(rgb, glint_target, glint), 0.0, 1.0);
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
    vec2 sample_px = magnify_pixel(pixel);
    vec3 luma = white < 0.0 ? BT2020_LUMINANCE : REC709_LUMINANCE;
    float sdr_white = abs(white);
#if defined(INSIDE)
    vec4 color;
    if (lens > 0.5) {
        vec4 raw = raw_at(sample_px);
        if (normalize_alpha > 0.5 && raw.a > 1e-4)
            raw = vec4(raw.rgb / raw.a, 1.0);
        color = raw * alpha;
    } else {
        color = at(sample_px);
        float out_a = normalize_alpha > 0.5 ? (color.a > 1e-4 ? 1.0 : 0.0) : color.a;
        if (contrast > 2.5 && color.a > 0.0) {
            vec3 sdr = through_adaptive_glass(color.rgb / (color.a * sdr_white), luma);
            float white_enc = sdr_white == 1.0 ? 1.0 : pow(max(sdr_white, 1e-6), 1.0 / 2.2);
            color = vec4(sdr * white_enc * out_a, out_a) * alpha;
        } else if (contrast > 1.5 && color.a > 0.0) {
            vec3 sdr = through_light_glass(color.rgb / (color.a * sdr_white), luma);
            float white_enc = sdr_white == 1.0 ? 1.0 : pow(max(sdr_white, 1e-6), 1.0 / 2.2);
            color = vec4(sdr * white_enc * out_a, out_a) * alpha;
        } else {
            if (contrast > 0.5 && color.a > 0.0) {
                color = vec4(through_dark_glass(color.rgb / (color.a * sdr_white), luma) * sdr_white * out_a, out_a);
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
    vec4 color = refracted_at(sample_px, depth, normal);
    bool draw_rim = rimmed > 0.5 && depth >= -1.0 && depth < rim_band && color.a > 0.0;
    float weight = alpha * cov * faded;
    float out_a = normalize_alpha > 0.5 ? (color.a > 1e-4 ? 1.0 : 0.0) : color.a;
    if (lens > 0.5 && color.a > 0.0) {
        if (draw_rim) {
            float white_enc = sdr_white == 1.0 ? 1.0 : pow(max(sdr_white, 1e-6), 1.0 / 2.2);
            vec3 sdr = pow(max(color.rgb / (color.a * sdr_white), 0.0), vec3(1.0 / 2.2));
            vec3 base_sdr = clamp(sdr, 0.0, 1.0);
            vec3 headroom = max(sdr - 1.0, 0.0);
            vec3 rimmed_sdr = optical_rim(
                base_sdr,
                max(depth, 0.0),
                normal,
                luma,
                true
            );
            color = vec4((rimmed_sdr + headroom) * white_enc * out_a, out_a) * weight;
        } else {
            vec4 norm = normalize_alpha > 0.5 && color.a > 1e-4
                ? vec4(color.rgb / color.a, 1.0)
                : color;
            color = to_encoded(norm) * weight;
        }
    } else if (contrast > 0.5 && color.a > 0.0) {
        bool is_adaptive = contrast > 2.5;
        bool is_light = !is_adaptive && contrast > 1.5;
        vec3 raw_linear = color.rgb / (color.a * sdr_white);
        vec3 sdr = is_adaptive
            ? through_adaptive_glass(raw_linear, luma)
            : (is_light
                ? through_light_glass(raw_linear, luma)
                : pow(through_dark_glass(raw_linear, luma), vec3(1.0 / 2.2)));
        if (draw_rim) {
            sdr = optical_rim(
                sdr,
                max(depth, 0.0),
                normal,
                luma,
                false
            );
        }
        float white_enc = sdr_white == 1.0 ? 1.0 : pow(max(sdr_white, 1e-6), 1.0 / 2.2);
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
