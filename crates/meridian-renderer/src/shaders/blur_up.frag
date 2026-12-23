//_SAMPLED_

// One texel of the texture being doubled, in its coordinates.
uniform vec2 texel;
// How far out the points around the pixel are, as a share of their usual
// reach: less than one blurs less.
uniform float spread;
#if defined(ATLAS)
// Inclusive texel-center UV clamp bounds (min_u, min_v, max_u, max_v) of one
// packed atlas slot in the source level.
uniform vec4 uv_bounds;
#endif

vec4 at(vec2 coords) {
#if defined(ATLAS)
    return texture2D(tex, clamp(coords, uv_bounds.xy, uv_bounds.zw));
#else
    return texture2D(tex, clamp(coords, texel * 0.5, 1.0 - texel * 0.5));
#endif
}

// Each texel spread over its neighbours as it is doubled: a ring around
// the pixel, the points along the diagonals nearer and weighing twice.
void main() {
#if defined(ATLAS)
    // Clamp the sampling origin to the destination slot's boundary texel
    // centers so padded guard texels replicate the exact slot edge color.
    vec2 base = clamp(v_coords, uv_bounds.xy - texel * 0.25, uv_bounds.zw + texel * 0.25);
#else
    vec2 base = v_coords;
#endif
    vec2 far = texel * spread;
    vec2 near = far * 0.5;
    vec4 sides = at(base + vec2(-far.x, 0.0)) + at(base + vec2(far.x, 0.0))
        + at(base + vec2(0.0, -far.y)) + at(base + vec2(0.0, far.y));
    vec4 corners = at(base + vec2(-near.x, -near.y)) + at(base + vec2(near.x, -near.y))
        + at(base + vec2(-near.x, near.y)) + at(base + vec2(near.x, near.y));
    gl_FragColor = (sides + 2.0 * corners) / 12.0 * alpha;
}
