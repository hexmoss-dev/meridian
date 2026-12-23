//_SAMPLED_

//_LIGHT_

// One texel of the texture being halved, in its coordinates.
uniform vec2 texel;
// How far out the points around the pixel are, as a share of a texel: less
// than one blurs less.
uniform float spread;
#if defined(ATLAS)
// Inclusive texel-center UV clamp bounds (min_u, min_v, max_u, max_v) of one
// packed atlas slot, keeping every tap isolated from neighboring slots.
uniform vec4 uv_bounds;
#endif

//_FIRST_

// A point of the texture, kept half a texel inside it, which repeats past
// its edges. The first pass reads what was drawn, encoded, and takes it to
// light, which the rest of the chain holds.
vec4 at(vec2 coords) {
#if defined(ATLAS)
    vec4 color = texture2D(tex, clamp(coords, uv_bounds.xy, uv_bounds.zw));
#else
    vec4 color = texture2D(tex, clamp(coords, texel * 0.5, 1.0 - texel * 0.5));
#endif
#if defined(FIRST)
    color = to_light(color);
#endif
    return color;
}

// Linear FP16 even-dimension down passes use four bilinear taps at +/-0.75
// texel (identical 4x4 B-spline [1,3,3,1]^2/64); nonlinear first passes and
// odd-dimension fallbacks use the nine-tap 3x3 tent, and zero spread takes
// the center box tap.
void main() {
#if !defined(FIRST)
    if (spread < 0.0) {
        vec2 d = texel * 0.75;
        vec2 c = vec2(d.x, -d.y);
        vec4 sum = at(v_coords - d) + at(v_coords + d)
            + at(v_coords - c) + at(v_coords + c);
        gl_FragColor = sum * 0.25 * alpha;
        return;
    }
#endif
    if (spread <= 0.0) {
        gl_FragColor = at(v_coords) * alpha;
        return;
    }
    vec2 apart = texel * spread;
    vec2 across = vec2(apart.x, -apart.y);
    vec2 right = vec2(apart.x, 0.0);
    vec2 down = vec2(0.0, apart.y);
    vec4 sum = 4.0 * at(v_coords)
        + 2.0 * (at(v_coords - right) + at(v_coords + right)
            + at(v_coords - down) + at(v_coords + down))
        + at(v_coords - apart) + at(v_coords + apart)
        + at(v_coords - across) + at(v_coords + across);
    gl_FragColor = sum / 16.0 * alpha;
}
