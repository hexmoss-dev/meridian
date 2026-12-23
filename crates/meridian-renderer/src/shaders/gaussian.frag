//_SAMPLED_

//_LIGHT_

// One texel of the texture read, in its coordinates, and the way across it
// this pass blurs.
uniform vec2 texel;
uniform vec2 axis;
// Normalized center tap weight and count of symmetric offset/weight pairs.
uniform float center_weight;
uniform float pair_count;
// Precomputed symmetric tap pairs packed as (offset0, weight0, offset1, weight1).
// Pass 1 uses integer offsets for nonlinear to_light(); pass 2 pairs adjacent
// linear FP16 taps via hardware bilinear sampling.
uniform vec4 taps[12];
#if defined(ATLAS)
// Inclusive texel-center UV clamp bounds (min_u, min_v, max_u, max_v) of one
// packed atlas slot, keeping every tap isolated from neighboring slots.
uniform vec4 uv_bounds;
#endif

vec4 at(vec2 coords) {
#if defined(ATLAS)
    vec4 color = texture2D(tex, clamp(coords, uv_bounds.xy, uv_bounds.zw));
#else
    vec4 color = texture2D(tex, coords);
#endif
#if defined(FIRST)
    color = to_light(color);
#endif
    return color;
}

void main() {
    vec2 step_uv = axis * texel;
#if defined(ATLAS)
    // Clamp the sampling origin to the slot's boundary texel centers so padded
    // guard texels in the final pass replicate the exact slot edge color.
    vec2 base = clamp(v_coords, uv_bounds.xy, uv_bounds.zw);
#else
    vec2 base = v_coords;
#endif
    vec4 sum = center_weight * at(base);
    int count = int(pair_count + 0.5);
    for (int i = 0; i < 12; i++) {
        int base_idx = i * 2;
        if (base_idx >= count)
            break;
        vec4 p = taps[i];
        vec2 off0 = step_uv * p.x;
        sum += p.y * (at(base + off0) + at(base - off0));
        if (base_idx + 1 < count) {
            vec2 off1 = step_uv * p.z;
            sum += p.w * (at(base + off1) + at(base - off1));
        }
    }
    gl_FragColor = sum * alpha;
}
