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

vec4 at(vec2 coords) {
    vec4 color = texture2D(tex, coords);
#if defined(FIRST)
    color = to_light(color);
#endif
    return color;
}

void main() {
    vec2 step_uv = axis * texel;
    vec4 sum = center_weight * at(v_coords);
    int count = int(pair_count + 0.5);
    for (int i = 0; i < 12; i++) {
        int base = i * 2;
        if (base >= count)
            break;
        vec4 p = taps[i];
        vec2 off0 = step_uv * p.x;
        sum += p.y * (at(v_coords + off0) + at(v_coords - off0));
        if (base + 1 < count) {
            vec2 off1 = step_uv * p.z;
            sum += p.w * (at(v_coords + off1) + at(v_coords - off1));
        }
    }
    gl_FragColor = sum * alpha;
}
