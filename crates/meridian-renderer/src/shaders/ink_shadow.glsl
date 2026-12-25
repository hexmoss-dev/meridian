// Single-pass 9-tap rotated-grid Gaussian legibility shadow behind monochrome
// icons drawn over translucent adaptive glass.
uniform vec2 area;
uniform vec4 icon_rect;
uniform vec4 shadow_color;
uniform vec2 shadow_offset;
uniform float shadow_radius;

float icon_alpha(vec2 px) {
    vec2 uv = (px - icon_rect.xy) / icon_rect.zw;
    if (uv.x < 0.0 || uv.y < 0.0 || uv.x > 1.0 || uv.y > 1.0)
        return 0.0;
    return texture2D(tex, uv).a;
}

float sample_icon_shadow(vec2 p) {
    if (shadow_color.a <= 0.0)
        return 0.0;
    vec2 q = p - shadow_offset;
    float r = max(shadow_radius, 0.0);
    float d = r * 0.58;
    float sum = 0.24 * icon_alpha(q);
    if (r > 0.0) {
        sum += 0.11 * (
            icon_alpha(q + vec2(-d, -d)) +
            icon_alpha(q + vec2( d, -d)) +
            icon_alpha(q + vec2(-d,  d)) +
            icon_alpha(q + vec2( d,  d))
        );
        sum += 0.08 * (
            icon_alpha(q + vec2(-r, 0.0)) +
            icon_alpha(q + vec2( r, 0.0)) +
            icon_alpha(q + vec2(0.0, -r)) +
            icon_alpha(q + vec2(0.0,  r))
        );
    }
    return min(sum * 1.45, 1.0);
}
