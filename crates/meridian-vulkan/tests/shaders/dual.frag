#version 100

precision highp float;

uniform sampler2D tex;
uniform sampler2D second;
uniform float alpha;
varying vec2 v_coords;

uniform float weight;

// Blends the primary texture with the secondary texture by weight.
void main() {
    vec4 first = texture2D(tex, v_coords);
    vec4 other = texture2D(second, v_coords);
    gl_FragColor = mix(first, other, weight) * alpha;
}
