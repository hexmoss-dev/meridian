// How far along each side a continuous corner bends, as a share of the
// radius of the round corner it stands for: there they meet at 45 degrees.
const float CONTINUOUS = 1.4;

// 1 to round every corner as a circular arc of its radius instead.
uniform float simple_corners;

// Signed distance to the rounded rectangle's edge (negative inside) paired
// with the square pixel's projection along the edge normal: 1 on straight
// edges, up to sqrt(2) at 45 degrees.
vec2 edge_metrics(vec2 p, vec2 size, vec4 radii) {
    vec2 half_size = size * 0.5;
    float shorter = min(half_size.x, half_size.y);
    vec2 q = p - half_size;
    float radius = q.x < 0.0 ? (q.y < 0.0 ? radii.x : radii.w) : (q.y < 0.0 ? radii.y : radii.z);
    radius = min(radius, shorter);
    if (simple_corners > 0.5 || radius >= shorter - 0.01) {
        vec2 d = abs(q) - half_size + radius;
        vec2 bent = max(d, 0.0);
        float len = length(bent);
        float fw = len > 1e-6 ? (bent.x + bent.y) / len : 1.0;
        return vec2(len + min(max(d.x, d.y), 0.0) - radius, fw);
    }
    float largest = max(max(radii.x, radii.y), max(radii.z, radii.w)) * CONTINUOUS;
    float span = radius * CONTINUOUS * min(1.0, shorter / max(largest, 1e-6));
    vec2 d = abs(q) - half_size + span;
    vec2 bent = max(d, 0.0);
    vec2 cubed = bent * bent * bent;
    float sum = cubed.x + cubed.y;
    float norm = sum > 0.0 ? pow(sum, 1.0 / 3.0) : 0.0;
    // Normalize before squaring so small corner offsets cannot underflow.
    vec2 u = norm > 1e-6 ? bent / norm : vec2(0.0);
    vec2 grad = u * u;
    float grad_len = length(grad);
    float slope = norm > 1e-6 ? grad_len : 1.0;
    float fw = norm > 1e-6 ? (grad.x + grad.y) / max(grad_len, 1e-6) : 1.0;
    return vec2((norm - span) / slope + min(max(d.x, d.y), 0.0), fw);
}

// How far p is outside the edge of a rectangle of this size, its top left
// corner at the origin, with corners rounded to radii: top left, top right,
// bottom right, bottom left; negative inside.
float edge_distance(vec2 p, vec2 size, vec4 radii) {
    return edge_metrics(p, size, radii).x;
}

float ramp_coverage(float dist, float fw) {
    return clamp(0.5 - dist / max(fw, 1.0), 0.0, 1.0);
}

// How much of the pixel centred on p lies inside the rectangle
// edge_distance measures.
float coverage(vec2 p, vec2 size, vec4 radii) {
    vec2 m = edge_metrics(p, size, radii);
    return ramp_coverage(m.x, m.y);
}
