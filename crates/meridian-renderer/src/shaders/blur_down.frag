//_SAMPLED_

//_LIGHT_

// One texel of the texture being halved, in its coordinates.
uniform vec2 texel;
// How far out the points around the pixel are, as a share of a texel: less
// than one blurs less.
uniform float spread;

//_FIRST_

// A point of the texture, kept half a texel inside it, which repeats past
// its edges. The first pass reads what was drawn, encoded, and takes it to
// light, which the rest of the chain holds.
vec4 at(vec2 coords) {
    vec4 color = texture2D(tex, clamp(coords, texel * 0.5, 1.0 - texel * 0.5));
#if defined(FIRST)
    color = to_light(color);
#endif
    return color;
}

// Nine-tap 3x3 tent prefilter across the halved footprint so thin strokes
// and icons downsample without shimmer; zero spread takes the center box tap.
void main() {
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
