//_SAMPLED_

// Premultiplied.
uniform vec4 color;
// What is drawn, in its pixels, and the page of glyphs drawn from.
uniform vec2 area;
uniform vec2 page;
// How many of the glyphs below are drawn.
uniform float count;
// Where each glyph is drawn, from the top left of what is drawn, and how
// large, in whole pixels.
uniform vec4 places[RUN];
// Where each glyph's coverage starts in the page.
uniform vec4 sources[RUN];
#if defined(SHADOW)
// Premultiplied legibility shadow cast behind glyphs rendered over adaptive glass.
uniform vec4 shadow_color;
uniform vec2 shadow_offset;
uniform float shadow_radius;

// Clamp taps inside each glyph's 1 px clear padding border to prevent atlas bleed.
float glyph_tap(vec2 src, vec2 sz, vec2 inside) {
    if (any(lessThan(inside, vec2(0.5))) || any(greaterThan(inside, sz - vec2(0.5))))
        return 0.0;
    return texture2D(tex, (src + inside) / page).r;
}
#endif

// Glyphs that overlap cover as one shape would, so that a run split over
// elements draws as it would in one.
void main() {
    vec2 p = v_coords * area;
    float uncovered = 1.0;
    for (int i = 0; i < RUN; i++) {
        if (float(i) >= count)
            break;
        vec2 inside = p - places[i].xy;
        if (all(greaterThanEqual(inside, vec2(0.0))) && all(lessThan(inside, places[i].zw)))
            uncovered *= 1.0 - texture2D(tex, (sources[i].xy + inside) / page).r;
    }
#if defined(SHADOW)
    vec4 fg = color * (1.0 - uncovered);
    vec4 out_color = fg;
    if (shadow_color.a > 0.0 && fg.a < 0.996) {
        vec2 q = p - shadow_offset;
        float r = max(shadow_radius, 0.0);
        float d = r * 0.58;
        vec2 margin = vec2(r);
        float sh_uncovered = 1.0;
        for (int i = 0; i < RUN; i++) {
            if (float(i) >= count)
                break;
            vec2 inside = q - places[i].xy;
            vec2 sz = places[i].zw;
            if (all(greaterThanEqual(inside, -margin)) && all(lessThanEqual(inside, sz + margin))) {
                vec2 src = sources[i].xy;
                float sum = 0.24 * glyph_tap(src, sz, inside);
                if (r > 0.0) {
                    sum += 0.11 * (
                        glyph_tap(src, sz, inside + vec2(-d, -d)) +
                        glyph_tap(src, sz, inside + vec2( d, -d)) +
                        glyph_tap(src, sz, inside + vec2(-d,  d)) +
                        glyph_tap(src, sz, inside + vec2( d,  d))
                    );
                    sum += 0.08 * (
                        glyph_tap(src, sz, inside + vec2(-r, 0.0)) +
                        glyph_tap(src, sz, inside + vec2( r, 0.0)) +
                        glyph_tap(src, sz, inside + vec2(0.0, -r)) +
                        glyph_tap(src, sz, inside + vec2(0.0,  r))
                    );
                }
                sh_uncovered *= 1.0 - min(sum * 1.45, 1.0);
            }
        }
        vec4 sh = shadow_color * (1.0 - sh_uncovered);
        out_color = fg + sh * (1.0 - fg.a);
    }
    gl_FragColor = debug_tinted(out_color * alpha);
#else
    gl_FragColor = debug_tinted(color * alpha * (1.0 - uncovered));
#endif
}
