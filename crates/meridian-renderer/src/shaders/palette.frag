//_SAMPLED_

// Premultiplied: what a symbolic icon's foreground is drawn in, then its
// success, warning and error parts.
uniform vec4 foreground;
uniform vec4 success;
uniform vec4 warning;
uniform vec4 error;
#if defined(SHADOW)
//_INK_SHADOW_
#endif

// The icon was drawn with its foreground black and its other parts pure
// red, green and blue, so each part's share of a pixel is in it, whatever
// overlapped.
void main() {
#if defined(SHADOW)
    vec2 p = v_coords * area;
    vec2 uv = (p - icon_rect.xy) / icon_rect.zw;
    vec4 shares = (uv.x >= 0.0 && uv.y >= 0.0 && uv.x <= 1.0 && uv.y <= 1.0)
        ? texture2D(tex, uv)
        : vec4(0.0);
    float rest = max(shares.a - shares.r - shares.g - shares.b, 0.0);
    vec4 fg = foreground * rest + success * shares.r + warning * shares.g + error * shares.b;
    vec4 sh = shadow_color * sample_icon_shadow(p);
    vec4 out_color = fg + sh * (1.0 - fg.a);
    gl_FragColor = debug_tinted(out_color * alpha);
#else
    vec4 shares = texture2D(tex, v_coords);
    float rest = max(shares.a - shares.r - shares.g - shares.b, 0.0);
    vec4 color = foreground * rest + success * shares.r + warning * shares.g + error * shares.b;
    gl_FragColor = debug_tinted(color * alpha);
#endif
}
