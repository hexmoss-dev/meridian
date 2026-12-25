//_SAMPLED_

// Premultiplied: what the icon is drawn in, wherever it covers.
uniform vec4 color;
#if defined(SHADOW)
//_INK_SHADOW_
#endif

void main() {
#if defined(SHADOW)
    vec2 p = v_coords * area;
    vec2 uv = (p - icon_rect.xy) / icon_rect.zw;
    float cov = (uv.x >= 0.0 && uv.y >= 0.0 && uv.x <= 1.0 && uv.y <= 1.0)
        ? texture2D(tex, uv).a
        : 0.0;
    vec4 fg = color * cov;
    vec4 sh = shadow_color * sample_icon_shadow(p);
    vec4 out_color = fg + sh * (1.0 - fg.a);
    gl_FragColor = debug_tinted(out_color * alpha);
#else
    gl_FragColor = debug_tinted(color * texture2D(tex, v_coords).a * alpha);
#endif
}
