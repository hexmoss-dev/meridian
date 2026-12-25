//_SAMPLED_

#if defined(CONVERT)
//_COLOR_
#endif

#if defined(BACKDROP)
uniform sampler2D second;
//_LIGHT_
#endif

// Where it is drawn, the window's frame and the icon it goes into, in the
// output's pixels.
uniform vec2 bounds_origin;
uniform vec2 bounds_size;
uniform vec2 frame_origin;
uniform vec2 frame_size;
uniform vec2 icon_origin;
uniform vec2 icon_size;
// What the picture of the window at rest covers, from the frame's top
// left, in the output's pixels: the frame, its shadow and what the client
// draws around it.
uniform vec2 picture_origin;
uniform vec2 picture_size;
// How far it is on its way into the icon, from 0 to 1.
uniform float along;
// The output rows at the middle of the band's first and last pixels, and
// what part of the window's height shows at each.
uniform vec2 band_rows;
uniform vec2 band_downs;

#if defined(BACKDROP)
// Where the live blurred screen-space backdrop lies in output physical pixels,
// and one texel of `second` in normalized UV coordinates.
uniform vec2 backdrop_origin;
uniform vec2 backdrop_size;
uniform vec2 backdrop_texel;
// Enclosing rounded window clip in frame-relative physical pixels.
uniform vec4 clip_rect;
uniform vec4 clip_radii;
// Up to 4 behind-window glass panes in frame-relative physical pixels:
// rect = (x, y, width, height), radii = (tl, tr, br, bl), meta = (opacity, contrast, thickness, 0).
uniform float pane_count;
uniform vec4 pane_rects[4];
uniform vec4 pane_radii[4];
uniform vec4 pane_meta[4];
// App clarity (0..1) and SDR white (negative selects BT.2020 luma).
uniform float backdrop_clarity;
uniform float backdrop_white;
#endif

//_COVERAGE_

// The window first narrows into a funnel towards the icon, then pours down
// it, its bottom first: where a row of it, down its height, is.
float row_at(float down, float pour) {
    float moved = smoothstep(0.0, 1.0, pour * 1.6 - (1.0 - down) * 0.6);
    return mix(frame_origin.y + down * frame_size.y, icon_origin.y + down * icon_size.y, moved);
}

// How fast row_at goes down the output as down does.
float row_slope(float down, float pour) {
    float reached = pour * 1.6 - (1.0 - down) * 0.6;
    float t = clamp(reached, 0.0, 1.0);
    float moved = t * t * (3.0 - 2.0 * t);
    float moving = reached > 0.0 && reached < 1.0 ? 6.0 * t * (1.0 - t) * 0.6 : 0.0;
    float apart = icon_origin.y + down * icon_size.y - (frame_origin.y + down * frame_size.y);
    return mix(frame_size.y, icon_size.y, moved) + apart * moving;
}

// Where the window's left and right are at a row of the output: as wide as
// the funnel is there.
vec2 sides_at(float row, float funnel) {
    float reach = max(1.0, icon_origin.y + icon_size.y * 0.5 - frame_origin.y);
    float narrowed = smoothstep(0.0, 1.0, (row - frame_origin.y) / reach) * funnel;
    return vec2(
        mix(frame_origin.x, icon_origin.x, narrowed),
        mix(frame_origin.x + frame_size.x, icon_origin.x + icon_size.x, narrowed));
}

#if defined(BACKDROP)
// Keep contrast constants synced with crates/meridian-renderer/src/shaders/glass.frag.
const vec3 REC709_LUMINANCE = vec3(0.2126, 0.7152, 0.0722);
const vec3 BT2020_LUMINANCE = vec3(0.2627, 0.6780, 0.0593);
const float DARK_SATURATION = 1.06;
const float DARK_CLEAR_SATURATION = 1.04;
const float LIGHT_SATURATION = 1.06;
const float LIGHT_CLEAR_SATURATION = 1.03;
const float LIGHT_CHROMA_FROSTED = 1.06;
const float LIGHT_CHROMA_CLEAR = 1.08;
const float DARK_CEIL_BAR_FROST = 0.34;
const float DARK_CEIL_BAR_CLEAR = 0.46;
const float DARK_CEIL_DENSE_FROST = 0.29;
const float DARK_CEIL_DENSE_CLEAR = 0.395;
const float DARK_GAIN = 1.04;
const float DARK_CLEAR_GAIN = 1.14;
const float DARK_FLOOR_FROST = 0.045;
const float DARK_FLOOR_CLEAR = 0.008;
const float LIGHT_FLOOR_BAR_FROST = 0.74;
const float LIGHT_FLOOR_BAR_CLEAR = 0.59;
const float LIGHT_FLOOR_DENSE_FROST = 0.80;
const float LIGHT_FLOOR_DENSE_CLEAR = 0.67;
const float LIGHT_BRIGHT_VEIL = 0.06;
const float LIGHT_BRIGHT_CLEAR_VEIL = 0.005;
const float LIGHT_FLOOR_SLOPE = 0.10;
const float LIGHT_KNEE = 0.10;

vec3 contrast_light(vec3 lin, vec3 luma, float thickness) {
    vec3 enc = pow(clamp(lin, 0.0, 1.0), vec3(1.0 / 2.2));
    float el = dot(enc, luma);
    float c = clamp(backdrop_clarity, 0.0, 1.0);
    float th = clamp(thickness, 0.0, 1.0);
    float floor_l = mix(
        mix(LIGHT_FLOOR_BAR_FROST, LIGHT_FLOOR_BAR_CLEAR, c),
        mix(LIGHT_FLOOR_DENSE_FROST, LIGHT_FLOOR_DENSE_CLEAR, c),
        th
    );
    float bright_veil = mix(LIGHT_BRIGHT_VEIL, LIGHT_BRIGHT_CLEAR_VEIL, c);
    float floor_curve = floor_l + LIGHT_FLOOR_SLOPE * el;
    float bright_curve = mix(el, 1.0, bright_veil);
    float h = max(LIGHT_KNEE - abs(floor_curve - bright_curve), 0.0) / LIGHT_KNEE;
    float target_l = min(max(floor_curve, bright_curve) + 0.25 * LIGHT_KNEE * h * h, 1.0);
    float veil = el < 0.9999
        ? clamp((target_l - el) / (1.0 - el), bright_veil, 1.0)
        : bright_veil;
    float lift = clamp((veil - bright_veil) / max(floor_l - bright_veil, 1e-4), 0.0, 1.0);
    vec3 pearl = vec3(0.992, 0.996, 1.0) / dot(vec3(0.992, 0.996, 1.0), luma);
    vec3 base = mix(vec3(target_l), min(vec3(target_l) * pearl, 1.0), veil);
    float gain = mix(
        mix(LIGHT_SATURATION, LIGHT_CLEAR_SATURATION, c) * (1.0 - bright_veil),
        mix(LIGHT_CHROMA_FROSTED, LIGHT_CHROMA_CLEAR, c),
        lift
    );
    float least = min(min(enc.r, enc.g), enc.b);
    if (least < el) {
        gain = min(gain, max(1.0, (el - 0.5 * least) / (el - least)));
    }
    vec3 raw = base + gain * (enc - el);
    float excess = max(max(max(raw.r, raw.g), raw.b) - 1.0, 0.0);
    return clamp(raw - vec3(min(0.30 * excess, mix(0.08, 0.0, c))), 0.0, 1.0);
}

vec3 contrast_dark(vec3 lin, vec3 luma, float thickness) {
    float c = clamp(backdrop_clarity, 0.0, 1.0);
    float th = clamp(thickness, 0.0, 1.0);
    float grey = dot(lin, luma);
    float sat = mix(DARK_SATURATION, DARK_CLEAR_SATURATION, c);
    float least = min(min(lin.r, lin.g), lin.b);
    if (least < grey) {
        sat = min(sat, max(1.0, (grey - 0.5 * least) / (grey - least)));
    }
    lin = max(grey + sat * (lin - grey), 0.0);
    float lum = max(dot(lin, luma), 0.0);
    float ceil_enc = mix(
        mix(DARK_CEIL_BAR_FROST, DARK_CEIL_BAR_CLEAR, c),
        mix(DARK_CEIL_DENSE_FROST, DARK_CEIL_DENSE_CLEAR, c),
        th
    );
    float ceil_lin = pow(ceil_enc, 2.2);
    float floor_enc = mix(DARK_FLOOR_FROST, DARK_FLOOR_CLEAR, c);
    float floor_lin = pow(floor_enc, 2.2);
    float clamped_lum = min(lum, 1.0);
    float scaled = clamped_lum * mix(DARK_GAIN, DARK_CLEAR_GAIN, c);
    float ratio = scaled / max(ceil_lin, 1e-4);
    float toned = scaled * pow(1.0 + ratio * ratio * ratio, -1.0 / 3.0);
    float target = floor_lin + toned * (1.0 - floor_lin / max(ceil_lin, 1e-4));
    if (lum > 1e-6) {
        lin *= target / lum;
        float compress = clamp(1.0 - target / max(clamped_lum, 1e-6), 0.0, 1.0);
        float t_lum = max(dot(lin, luma), 0.0);
        float boost = 1.0 + 0.35 * compress * (1.0 - 0.35 * c);
        float t_least = min(min(lin.r, lin.g), lin.b);
        float t_most = max(max(lin.r, lin.g), lin.b);
        if (t_least < t_lum) {
            boost = min(boost, max(1.0, (t_lum - 0.45 * t_least) / (t_lum - t_least)));
        }
        if (t_most > t_lum) {
            boost = min(boost, max(1.0, (1.0 - t_lum) / (t_most - t_lum)));
        }
        lin = max(t_lum + boost * (lin - t_lum), 0.0);
        float rel_warm = (lin.r - lin.b) / max(t_lum, 1e-4);
        float warm = smoothstep(0.0, 1.2, rel_warm) * smoothstep(0.75, 0.97, clamped_lum);
        float cool_tame = mix(0.18, 0.0, c) * warm;
        lin = mix(lin, vec3(0.96, 0.98, 1.04) * t_lum, cool_tame);
    } else {
        lin = vec3(0.96, 0.98, 1.04) * target;
    }
    return clamp(lin, 0.0, 1.0);
}

vec3 contrast_adaptive(vec3 lin, vec3 luma) {
    float c = clamp(backdrop_clarity, 0.0, 1.0);
    float grey = dot(lin, luma);
    float sat = mix(1.04, 1.06, c);
    float least = min(min(lin.r, lin.g), lin.b);
    if (least < grey) {
        sat = min(sat, max(1.0, (grey - 0.5 * least) / (grey - least)));
    }
    return clamp(max(grey + sat * (lin - grey), 0.0), 0.0, 1.0);
}

vec4 backdrop_color(vec4 raw_bg, vec2 meta) {
    if (raw_bg.a <= 0.0) {
        return vec4(0.0);
    }
    float contrast = meta.x;
    float thickness = meta.y;
    if (contrast < 0.5) {
        return to_encoded(raw_bg);
    }
    vec3 luma = backdrop_white < 0.0 ? BT2020_LUMINANCE : REC709_LUMINANCE;
    float sdr_white = max(abs(backdrop_white), 1e-6);
    vec3 lin = max(raw_bg.rgb / (raw_bg.a * sdr_white), 0.0);
    if (contrast > 2.5) {
        return to_encoded(vec4(contrast_adaptive(lin, luma) * sdr_white * raw_bg.a, raw_bg.a));
    }
    if (contrast > 1.5) {
        float white_enc = abs(backdrop_white) == 1.0 ? 1.0 : pow(sdr_white, 1.0 / 2.2);
        return vec4(contrast_light(lin, luma, thickness) * white_enc * raw_bg.a, raw_bg.a);
    }
    return to_encoded(vec4(contrast_dark(lin, luma, thickness) * sdr_white * raw_bg.a, raw_bg.a));
}

void backdrop_mask(vec2 frame_p, float squeeze, out float clip_cov, out float pane_cov, out vec2 pane_info) {
    clip_cov = 1.0;
    pane_cov = 0.0;
    pane_info = vec2(0.0);
    if (clip_rect.z > 0.0 && clip_rect.w > 0.0) {
        clip_cov = coverage(
            (frame_p - clip_rect.xy) * squeeze,
            clip_rect.zw * squeeze,
            clip_radii * squeeze
        );
    }
    if (clip_cov <= 0.0) {
        return;
    }
    for (int i = 0; i < 4; i++) {
        if (float(i) >= pane_count) {
            break;
        }
        vec4 rect = pane_rects[i];
        float cov = coverage(
            (frame_p - rect.xy) * squeeze,
            rect.zw * squeeze,
            pane_radii[i] * squeeze
        ) * pane_meta[i].x;
        if (cov > pane_cov) {
            pane_cov = cov;
            pane_info = pane_meta[i].yz;
        }
    }
}
#endif

void main() {
    vec2 at = bounds_origin + v_coords * bounds_size;
    float funnel = smoothstep(0.0, 0.4, along);
    float pour = smoothstep(0.2, 1.0, along);

    // What part of the window's height shows at the row: guessed between
    // the band's ends, then made good by Newton's method, as rows only ever
    // go down the window's height.
    float span = max(band_rows.y - band_rows.x, 1.0);
    float down = mix(band_downs.x, band_downs.y, clamp((at.y - band_rows.x) / span, 0.0, 1.0));
    for (int i = 0; i < 3; i++) {
        float slope = max(row_slope(down, pour), 1e-3);
        down = clamp(down - (row_at(down, pour) - at.y) / slope, 0.0, 1.0);
    }
    float top = row_at(0.0, pour);
    float bottom = row_at(1.0, pour);

    // Beside the window, and past its top and bottom beside the row
    // nearest, the shadow and what the client draws around the frame shrink
    // with that row rather than stretching along the height, and keep their
    // depth across a leaning side rather than along the row.
    float row = clamp(at.y, top, bottom);
    vec2 sides = sides_at(row, funnel);
    vec2 lean = sides_at(row + 1.0, funnel) - sides;
    float squeeze = max((sides.y - sides.x) / frame_size.x, 1e-3);
    float x = (at.x - sides.x) / squeeze;
    if (at.x < sides.x) {
        x *= inversesqrt(1.0 + lean.x * lean.x);
    } else if (at.x > sides.y) {
        x = frame_size.x + (at.x - sides.y) * inversesqrt(1.0 + lean.y * lean.y) / squeeze;
    }
    float y = down * frame_size.y;
    if (at.y < top) {
        y = (at.y - top) / squeeze;
    } else if (at.y > bottom) {
        y = frame_size.y + (at.y - bottom) / squeeze;
    }

    // Coverage taken where the picture is drawn, as squeezed as it is there.
    vec2 in_picture = vec2(x, y) - picture_origin;
    float covered = coverage(in_picture * squeeze, picture_size * squeeze, vec4(0.0));
    vec2 coords = clamp(in_picture / picture_size, 0.0, 1.0);
    vec4 color = texture2D(tex, coords);
#if defined(CONVERT)
    color = convert(color);
#endif
#if defined(BACKDROP)
    float clip_cov;
    float pane_cov;
    vec2 pane_info;
    backdrop_mask(vec2(x, y), squeeze, clip_cov, pane_cov, pane_info);
    float behind = min(max(clip_cov - color.a, 0.0), pane_cov);
    if (behind > 0.0) {
        vec2 bg_uv = clamp(
            (at - backdrop_origin) / max(backdrop_size, vec2(1.0)),
            backdrop_texel * 0.5,
            1.0 - backdrop_texel * 0.5
        );
        vec4 bg = backdrop_color(texture2D(second, bg_uv), pane_info);
        color = vec4(color.rgb + bg.rgb * behind, color.a + bg.a * behind);
    }
#endif
    color = color * alpha * covered;

    gl_FragColor = debug_tinted(color);
}
