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
// Steep meniscus superellipse bevel h(t) = (1 - (1 - t)^5)^(1/5) weighted by
// (1 - t)^1.15 so refraction concentrates along the outer rim while leaving
// the interior calm and clean.
const float INDEX = 1.65;
const float INV_TURN_SCALE = 0.7619393178;
const float STEEPNESS = 1.8;
// Normal physical dispersion (blue bends more than red) along the curved lip,
// widening past 50% refraction.
const float DISPERSION = 0.10;
const float DISPERSION_HIGH = 0.18;
const float LENS_DISPERSION = 0.16;
// Convex interior magnification for interactive optical lenses (`lens > 0.5`).
const float LENS_MAGNIFICATION = 0.20;
const float HIGHLIGHT_CHROMA_GAIN = 1.22;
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

// Continuous vibrant optical transmission without luminance ceiling clamping
// or milky white floor lifting; restores color vibrancy across the slab and
// along the curved bevel lip.
vec3 through_adaptive_glass(vec3 color, float bevel_edge, vec3 luma) {
    color = max(color, 0.0);
    float c = clamp(clarity, 0.0, 1.0);
    float grey = dot(color, luma);
    float saturation = mix(mix(1.12, 1.18, c), BEVEL_SATURATION, bevel_edge);
    float least = min(min(color.r, color.g), color.b);
    if (least < grey)
        saturation = min(saturation, max(1.0, (grey - 0.5 * least) / (grey - least)));
    color = max(grey + saturation * (color - grey), 0.0);
    return pow(clamp(color, 0.0, 1.0), vec3(1.0 / 2.2));
}

// Perceptual adaptive pearl frost for light glass: returns gamma-2.2 encoded
// SDR color directly so callers avoid a linear round-trip.
vec3 through_light_glass(vec3 color, float bevel_edge, vec3 luma) {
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
// steep superellipse bevel h(t) = (1 - (1 - t)^5)^(1/5) weighted by (1 - t)^1.15.
float turned(float t) {
    float u = 1.0 - clamp(t, 0.0, 1.0);
    if (u <= 0.0)
        return 0.0;
    float u2 = u * u;
    float u4 = u2 * u2;
    float u5 = u4 * u;
    float rise = STEEPNESS * u4;
    float run_base = max(1.0 - u5, 0.0);
    float run = run_base > 0.0 ? pow(run_base, 0.8) : 0.0;
    float hypotenuse = inversesqrt(rise * rise + run * run);
    float sine = rise * hypotenuse;
    float cosine = run * hypotenuse;
    float refracted_sine = sine / INDEX;
    float refracted_cosine = sqrt(max(1.0 - refracted_sine * refracted_sine, 0.0));
    float tangent = (sine * refracted_cosine - cosine * refracted_sine)
        / (cosine * refracted_cosine + sine * refracted_sine);
    return tangent * INV_TURN_SCALE * pow(u, 1.15);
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

vec4 sample_dispersed(vec2 base, vec2 shift, float shift_mag, float disp, float disp_min) {
    vec4 green = at(base + shift);
    if (disp * abs(shift_mag) < disp_min)
        return green;
    vec4 red = at(base + shift * (1.0 - disp));
    vec4 blue = at(base + shift * (1.0 + disp));
    return vec4(red.r, green.g, blue.b, max(max(red.a, green.a), blue.a));
}

vec4 blur_ray(vec2 pixel, float depth, vec2 normal, float dir) {
    float a = clamp(alpha, 0.0, 1.0);
    float fade_bend = lens > 0.5 ? bend : bend * a * a;
    float shift_mag = dir * fade_bend * turned(depth / bezel);
    float blur_disp = mix(
        DISPERSION,
        DISPERSION_HIGH,
        smoothstep(0.5, 1.0, clamp(refraction, 0.0, 1.0))
    );
    float disp = lens > 0.5 ? LENS_DISPERSION : blur_disp;
    float disp_min = lens > 0.5 ? 0.15 : 0.25;
    float px = max(scale, 1.0);
    if (lens <= 0.5 && depth < 4.0 * px && abs(shift_mag) > 6.0 * px) {
        float step_r = min(0.5 * px, max(bezel * 0.15, 0.25));
        float s0 = dir * fade_bend * turned(clamp(depth - step_r, 0.0, bezel) / bezel);
        float s1 = dir * fade_bend * turned(clamp(depth + step_r, 0.0, bezel) / bezel);
        // Clamp radial AA tap spacing so steep meniscus slopes prefilter
        // smoothly without double-imaging thin strokes.
        float half_span = clamp(abs(s0 - s1) * 0.25, 1.0 * px, 2.0 * px);
        vec4 c0 = sample_dispersed(pixel - normal * half_span, normal * shift_mag, shift_mag, disp, disp_min);
        vec4 c1 = sample_dispersed(pixel + normal * half_span, normal * shift_mag, shift_mag, disp, disp_min);
        return 0.5 * (c0 + c1);
    }
    return sample_dispersed(pixel, normal * shift_mag, shift_mag, disp, disp_min);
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

float cbrt_pos(float v) {
    return v > 1e-12 ? pow(v, 1.0 / 3.0) : 0.0;
}

vec3 srgb_to_oklab(vec3 srgb) {
    vec3 lin = pow(clamp(srgb, 0.0, 1.0), vec3(2.2));
    float l;
    float m;
    float s;
    if (white < 0.0) {
        l = 0.6167557872 * lin.r + 0.3601983994 * lin.g + 0.0230458134 * lin.b;
        m = 0.2651330640 * lin.r + 0.6358393641 * lin.g + 0.0990275718 * lin.b;
        s = 0.1001026342 * lin.r + 0.2039065194 * lin.g + 0.6959908464 * lin.b;
    } else {
        l = 0.4122214708 * lin.r + 0.5363325363 * lin.g + 0.0514459929 * lin.b;
        m = 0.2119034982 * lin.r + 0.6806995451 * lin.g + 0.1073969566 * lin.b;
        s = 0.0883024619 * lin.r + 0.2817188376 * lin.g + 0.6299787005 * lin.b;
    }
    float l_ = cbrt_pos(l);
    float m_ = cbrt_pos(m);
    float s_ = cbrt_pos(s);
    return vec3(
        0.2104542553 * l_ + 0.7936177850 * m_ - 0.0040720468 * s_,
        1.9779984951 * l_ - 2.4285922050 * m_ + 0.4505937099 * s_,
        0.0259040371 * l_ + 0.7827717662 * m_ - 0.8086757660 * s_
    );
}

vec3 oklab_to_linear(vec3 lab) {
    float l_ = max(lab.x + 0.3963377774 * lab.y + 0.2158037573 * lab.z, 0.0);
    float m_ = max(lab.x - 0.1055613458 * lab.y - 0.0638541728 * lab.z, 0.0);
    float s_ = max(lab.x - 0.0894841775 * lab.y - 1.2914855480 * lab.z, 0.0);
    float l = l_ * l_ * l_;
    float m = m_ * m_ * m_;
    float s = s_ * s_ * s_;
    if (white < 0.0) {
        return vec3(
             2.1399067357 * l - 1.2463895088 * m + 0.1064827730 * s,
            -0.8847358625 * l + 2.1632309821 * m - 0.2784951194 * s,
            -0.0485737580 * l - 0.4545031429 * m + 1.5030769009 * s
        );
    }
    return vec3(
         4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
        -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
        -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s
    );
}

// Screen-blends rim specular while preserving 1.22x backdrop Oklab chroma
// clamped safely along a linear ray inside the sRGB gamut.
vec3 backdrop_highlight(vec3 base_srgb, float spec) {
    if (spec <= 1e-4)
        return base_srgb;
    vec3 lit_srgb = 1.0 - (1.0 - base_srgb) * (1.0 - vec3(spec));
    vec3 anchor_lin = pow(clamp(lit_srgb, 0.0, 1.0), vec3(2.2));
    vec3 base_lab = srgb_to_oklab(base_srgb);
    vec3 lit_lab = srgb_to_oklab(lit_srgb);
    float blend = clamp(spec * 3.5, 0.0, 1.0);
    vec2 chroma = mix(lit_lab.yz, base_lab.yz * HIGHLIGHT_CHROMA_GAIN, blend);
    vec3 target_lin = oklab_to_linear(vec3(lit_lab.x, chroma));
    vec3 delta = target_lin - anchor_lin;
    float t = 1.0;
    if (target_lin.r < 0.0) t = min(t, anchor_lin.r / max(-delta.r, 1e-6));
    if (target_lin.g < 0.0) t = min(t, anchor_lin.g / max(-delta.g, 1e-6));
    if (target_lin.b < 0.0) t = min(t, anchor_lin.b / max(-delta.b, 1e-6));
    if (target_lin.r > 1.0) t = min(t, (1.0 - anchor_lin.r) / max(delta.r, 1e-6));
    if (target_lin.g > 1.0) t = min(t, (1.0 - anchor_lin.g) / max(delta.g, 1e-6));
    if (target_lin.b > 1.0) t = min(t, (1.0 - anchor_lin.b) / max(delta.b, 1e-6));
    vec3 clamped_lin = clamp(anchor_lin + delta * clamp(t, 0.0, 1.0), 0.0, 1.0);
    return pow(clamped_lin, vec3(1.0 / 2.2));
}

float lens_meniscus(float p_y, vec2 rel, float px) {
    float h = max(shape_size.y, 1.0);
    float yn = clamp(p_y / h, 0.0, 1.0);
    float band_h = min(0.18, bezel > 0.0 ? bezel / h : 0.18);
    float inset_y = clamp(1.1 * px / h, 0.0, band_h * 0.5);
    float ax = abs(rel.x);
    float x_arc = ax > 0.0 ? max(1.0 - pow(ax, 2.4), 0.0) : 1.0;
    float span = max(band_h - inset_y, 1e-4);
    float top_t = clamp((yn - inset_y) / span, 0.0, 1.0);
    float bot_t = clamp(((1.0 - yn) - inset_y) / span, 0.0, 1.0);
    float top_band = (1.0 - top_t) * (1.0 - top_t)
        * smoothstep(inset_y * 0.5, inset_y, yn)
        * (1.0 - runs_on.x)
        * 0.48;
    float bot_band = (1.0 - bot_t) * (1.0 - bot_t)
        * smoothstep(inset_y * 0.5, inset_y, 1.0 - yn)
        * (1.0 - runs_on.z)
        * 0.45;
    return (top_band + bot_band) * x_arc;
}

// Directional Fresnel bevel catchlight peaking along top-left and
// bottom-right curved arcs with variable-width corner taper, horizontal edge
// catchlights, Oklab backdrop-colored specular, outer refraction cut, and
// subtle directional inner AO (plus dual meniscus bands for clear lenses).
vec3 optical_rim(
    vec3 rgb,
    float depth,
    vec2 normal,
    vec2 rel,
    float p_y,
    bool light,
    bool adaptive,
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
    float tl_dist = length(rel + vec2(1.0, 1.0));
    float br_dist = length(rel - vec2(1.0, 1.0));
    float corner_taper = max(exp(-tl_dist / 0.85), 0.72 * exp(-br_dist / 0.85));
    float horiz_catch = 0.35 + 0.65 * abs(normal.y);
    float bright_bg = smoothstep(0.24, 0.82, bg_lum);
    float very_bright = smoothstep(0.72, 0.96, bg_lum);
    float rim_base = (adaptive ? mix(0.07, 0.08, bright_bg) : (light ? 0.08 : 0.07))
        + 0.04 * crystal_rim;
    float flat_lit = (0.46 + 0.34 * directional) * mix(0.75, 1.0, horiz_catch);
    float curved_lit = clamp(
        (rim_base + (1.0 - rim_base)
            * (0.78 * directional + 0.22 * directional * horiz_catch
                + 0.14 * horiz_catch * (1.0 - corner_curve)))
            * (1.0 + mix(0.30, 0.55, hi_r) * corner_curve),
        0.0,
        1.0
    );
    float lit = mix(flat_lit, curved_lit, r);

    float size_cut = mix(0.88, 1.08, size_t);
    float shade_w = is_lens
        ? 1.3 * px
        : clamp(mix(0.8, 1.2, size_t) * px, 0.8, 2.6);
    float outer_mask = 1.0 - smoothstep(shade_w - 0.35, shade_w + 0.4, depth);
    float dark_k = is_lens
        ? mix(0.35, 0.45, bright_bg)
        : (adaptive
            ? mix(0.10, 0.28, bright_bg)
            : (light ? mix(0.12, 0.26, bright_bg) : mix(0.10, 0.24, bright_bg)))
            * size_cut
            * (1.0 - 0.55 * directional)
            + 0.03 * bright_bg * crystal_rim;
    rgb = max(mix(rgb, rgb * (1.0 - dark_k) - vec3(0.012 * dark_k), outer_mask), 0.0);

    if (!is_lens) {
        float ao_t = clamp(depth / (5.0 * px), 0.0, 1.0);
        float ao_mask = (1.0 - ao_t) * (1.0 - ao_t);
        float ao_k = ao_mask * mix(0.08, 0.16, r) * (1.0 - 0.70 * directional);
        if (adaptive)
            ao_k *= mix(1.0, 1.35, bright_bg);
        rgb *= 1.0 - ao_k;
    }

    float bright_lit_start = max(shade_w * 0.85, mix(0.78, 1.05, size_t) * px);
    float lit_start = is_lens
        ? 1.0 * px
        : (adaptive
            ? mix(0.22 * px, bright_lit_start, bright_bg)
            : (light
                ? bright_lit_start
                : mix(0.18, 0.62, very_bright) * px));
    float base_w = mix(0.85, 1.25, size_t);
    float taper_w = mix(base_w, mix(1.45, 2.55, size_t), corner_taper * (0.45 + 0.55 * r));
    float lit_w = clamp(taper_w * px, 0.85, 3.0 * px);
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
    float glint_end = min(lit_start + lit_w + glint_spread, 4.95 * px);
    float glint_strength = mix(0.07, 0.15, size_t)
        * r
        * (is_lens ? 1.0 : mix(0.55, 1.15, c))
        * (1.0 + 1.50 * crystal_rim);
    float corner_glint = smoothstep(glint_end, lit_start, depth)
        * corner_curve
        * directional
        * directional
        * glint_strength;
    float clarity_mod = mix(0.48, 1.72, c) + 0.20 * hi_c;
    float refract_mod = mix(0.68, 1.24, r) + 0.18 * hi_r;
    float spec_strength = is_lens
        ? (adaptive
            ? mix(0.48, 0.42, bright_bg)
            : (light ? mix(0.52, 0.42, bright_bg) : mix(0.48, 0.54, bright_bg)))
            * mix(0.68, 1.12, r)
        : (adaptive
            ? mix(0.45, 0.37, bright_bg)
            : (light ? mix(0.45, 0.37, bright_bg) : mix(0.41, 0.47, bright_bg)))
            * mix(0.92, 1.06, size_t)
            * clarity_mod
            * refract_mod;
    float spec_cap = mix(0.70, 0.90, crystal_rim);
    float spec = clamp(lit * spec_strength * rim_profile + corner_glint, 0.0, spec_cap);
    if (is_lens) {
        float meniscus = lens_meniscus(p_y, rel, px);
        spec = clamp(1.0 - (1.0 - spec) * (1.0 - meniscus), 0.0, 0.90);
    }
    return clamp(backdrop_highlight(rgb, spec), 0.0, 1.0);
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
            vec3 sdr = through_adaptive_glass(color.rgb / (color.a * sdr_white), 0.0, luma);
            float white_enc = sdr_white == 1.0 ? 1.0 : pow(max(sdr_white, 1e-6), 1.0 / 2.2);
            color = vec4(sdr * white_enc * out_a, out_a) * alpha;
        } else if (contrast > 1.5 && color.a > 0.0) {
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
    float lens_rim_band = lens > 0.5
        ? max(rim_band, bezel > 0.0 ? min(shape_size.y * 0.18, bezel) : shape_size.y * 0.18)
        : rim_band;
    float band = max(bend > 0.0 ? bezel : 0.0, rimmed > 0.5 ? lens_rim_band : 0.0);
    float beyond = max(bezel, lens_rim_band) + max(0.0, -min(min(radii.x, radii.y), min(radii.z, radii.w))) + 1.0;
    vec4 out_by = runs_on * beyond;
    vec2 q = p + vec2(out_by.w, out_by.x);
    vec2 expanded = shape_size + vec2(out_by.y + out_by.w, out_by.x + out_by.z);
    vec4 corners = max(radii, 0.0);
    float depth = -edge_distance(q, expanded, corners);
    vec2 normal = (depth < band && depth >= -1.0)
        ? outward(q, expanded, corners)
        : vec2(0.0, -1.0);
    vec4 color = refracted_at(sample_px, depth, normal);
    if (rimmed > 0.5 && bend > 0.0 && bezel > 0.0 && depth >= -1.0 && depth < bezel && color.a > 0.0) {
        vec4 outside = at(pixel + normal * (depth + 4.0 * px));
        if (outside.a > 1e-4) {
            float a = clamp(alpha, 0.0, 1.0);
            float c = clamp(clarity, 0.0, 1.0);
            float r = clamp(refraction, 0.0, 1.0);
            float spill_k = mix(0.055, 0.12, 0.5 * c + 0.5 * r)
                + 0.04 * smoothstep(0.5, 1.0, c) * smoothstep(0.5, 1.0, r);
            float d = max(depth, 0.0);
            float spill = spill_k
                * exp(-d / max(bezel * 0.35, 1.0))
                * smoothstep(bezel, bezel * 0.65, d)
                * outside.a
                * (lens > 0.5 ? 1.0 : a * a);
            color.rgb = mix(color.rgb, outside.rgb * (color.a / outside.a), spill);
        }
    }
    bool draw_rim = rimmed > 0.5 && depth >= -1.0 && depth < lens_rim_band && color.a > 0.0;
    vec2 half_sz = max(shape_size * 0.5, vec2(1.0));
    vec2 rel = clamp((p - half_sz) / half_sz, -1.0, 1.0);
    float weight = alpha * cov * faded;
    float out_a = normalize_alpha > 0.5 ? (color.a > 1e-4 ? 1.0 : 0.0) : color.a;
    if (lens > 0.5 && color.a > 0.0) {
        if (draw_rim) {
            float white_enc = sdr_white == 1.0 ? 1.0 : pow(max(sdr_white, 1e-6), 1.0 / 2.2);
            vec3 sdr = pow(max(color.rgb / (color.a * sdr_white), 0.0), vec3(1.0 / 2.2));
            vec3 base_sdr = clamp(sdr, 0.0, 1.0);
            vec3 headroom = max(sdr - 1.0, 0.0);
            bool is_adaptive = contrast > 2.5;
            bool is_light = !is_adaptive && contrast > 1.5;
            vec3 rimmed_sdr = optical_rim(
                base_sdr,
                max(depth, 0.0),
                normal,
                rel,
                p.y,
                is_light,
                is_adaptive,
                dot(base_sdr, luma),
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
        float bevel_edge = (bend > 0.0 && bezel > 0.0 && depth >= -1.0 && depth < bezel)
            ? pow(1.0 - clamp(depth / bezel, 0.0, 1.0), 3.5)
            : 0.0;
        bool is_adaptive = contrast > 2.5;
        bool is_light = !is_adaptive && contrast > 1.5;
        vec3 raw_linear = color.rgb / (color.a * sdr_white);
        vec3 sdr = is_adaptive
            ? through_adaptive_glass(raw_linear, bevel_edge, luma)
            : (is_light
                ? through_light_glass(raw_linear, bevel_edge, luma)
                : pow(through_dark_glass(raw_linear, bevel_edge, luma), vec3(1.0 / 2.2)));
        if (draw_rim) {
            float bg_lum = dot(pow(clamp(raw_linear, 0.0, 1.0), vec3(1.0 / 2.2)), luma);
            sdr = optical_rim(
                sdr,
                max(depth, 0.0),
                normal,
                rel,
                p.y,
                is_light,
                is_adaptive,
                bg_lum,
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
