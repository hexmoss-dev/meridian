//_SHAPE_

// Premultiplied, at its start, shading into bottom at its end, along
// direction: from its top edge to its bottom one when that is (0, 1).
uniform vec4 color;
uniform vec4 bottom;
uniform vec2 direction;
// In the pixels it is drawn to.
uniform vec2 shape_size;
uniform vec4 radii;
// Hollowed: 1 cuts an inner inset from the shape (single-SDF when uniform);
// 2 draws an outer band around an inner card inset by `inset` with outer
// stroke width `inner_radii.x`, inward tuck `inner_radii.y`, and diagonal
// floor flag `inner_radii.z`.
uniform float hollow;
uniform vec4 inset;
uniform vec4 inner_radii;

//_COVERAGE_

//_DITHER_

void main() {
    vec2 point = v_coords * shape_size;
    float covered;
    if (hollow > 1.5) {
        vec2 card_size = shape_size - inset.xy - inset.zw;
        vec2 m = edge_metrics(point - inset.xy, card_size, radii);
        float w_out = max(inner_radii.x, inner_radii.z * m.y);
        covered = max(
            ramp_coverage(m.x - w_out, m.y) - ramp_coverage(m.x + inner_radii.y, m.y),
            0.0
        );
    } else if (hollow > 0.5) {
        bool uniform_inset =
            abs(inset.x - inset.y) < 1e-4
            && abs(inset.y - inset.z) < 1e-4
            && abs(inset.z - inset.w) < 1e-4;
        if (uniform_inset) {
            vec2 m = edge_metrics(point, shape_size, radii);
            covered = max(
                ramp_coverage(m.x, m.y) - ramp_coverage(m.x + inset.x, m.y),
                0.0
            );
        } else {
            vec2 inner = shape_size - inset.xy - inset.zw;
            covered = max(
                coverage(point, shape_size, radii) - coverage(point - inset.xy, inner, inner_radii),
                0.0
            );
        }
    } else {
        covered = coverage(point, shape_size, radii);
    }
    // How far along direction from the corner it starts at to the one it
    // ends at.
    float span = abs(direction.x) * shape_size.x + abs(direction.y) * shape_size.y;
    float along = dot(point - 0.5 * shape_size, direction) / max(span, 0.001) + 0.5;
    vec4 painted = mix(color, bottom, clamp(along, 0.0, 1.0));
    vec4 shaded = painted * alpha * covered;
    if (color != bottom)
        shaded = dithered(shaded);

    gl_FragColor = debug_tinted(shaded);
}
