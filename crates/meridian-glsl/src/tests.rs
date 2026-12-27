use super::*;

#[test]
fn uniforms_are_laid_out_as_std140() {
    let translated = translate(
        "#version 100\nuniform float a;\nuniform vec3 b;\nuniform vec2 c;\nuniform mat3 d;\nuniform float e;\n",
    )
    .unwrap();
    let offsets: Vec<(&str, u32)> = translated
        .uniforms
        .iter()
        .map(|uniform| (uniform.name.as_str(), uniform.offset))
        .collect();
    assert_eq!(
        offsets,
        [("a", 0), ("b", 16), ("c", 32), ("d", 48), ("e", 96)]
    );
    assert_eq!(translated.size, 112);
}

#[test]
fn the_standard_inputs_come_from_the_interface() {
    let translated = translate(
        "#version 100\nprecision highp float;\nuniform sampler2D tex;\nuniform float alpha;\nvarying vec2 v_coords;\nvoid main() { gl_FragColor = texture2D(tex, v_coords) * alpha; }\n",
    )
    .unwrap();
    assert_eq!(translated.uniforms, []);
    assert!(
        translated
            .source
            .contains("binding = 0) uniform sampler2D tex;")
    );
    assert!(
        translated
            .source
            .contains("frag_color = texture(tex, v_coords) * alpha;")
    );
    assert!(!translated.source.contains("varying"));
    assert!(!translated.source.contains("uniform float alpha"));
}

#[test]
fn only_whole_identifiers_are_renamed() {
    let line = renamed("my_texture2D(texture2D(t), 1e5) gl_FragColorx", |word| {
        (word == "texture2D").then_some("texture")
    });
    assert_eq!(line, "my_texture2D(texture(t), 1e5) gl_FragColorx");
}

#[test]
fn an_array_of_vec4_takes_a_vec4_each() {
    let translated =
        translate("#version 100\nuniform float a;\nuniform vec4 lines[3];\nuniform float b;\n")
            .unwrap();
    let laid: Vec<(&str, u32, Option<u32>)> = translated
        .uniforms
        .iter()
        .map(|uniform| (uniform.name.as_str(), uniform.offset, uniform.length))
        .collect();
    assert_eq!(
        laid,
        [("a", 0, None), ("lines", 16, Some(3)), ("b", 64, None)]
    );
    assert!(
        translated
            .source
            .contains("layout(offset = 16) vec4 lines[3];")
    );
    assert_eq!(translated.size, 80);
}

#[test]
fn an_array_of_anything_else_is_refused() {
    assert!(translate("uniform float weights[4];\n").is_err());
    assert!(translate("uniform vec4 colors[];\n").is_err());
}

#[test]
fn a_second_sampler_binds_to_second_binding() {
    let translated = translate(
        "#version 100\nuniform sampler2D tex;\nuniform sampler2D second;\n\
         varying vec2 v_coords;\nvoid main() { gl_FragColor = texture2D(tex, v_coords) + texture2D(second, v_coords); }\n",
    )
    .unwrap();
    assert!(translated.second);
    assert!(
        translated
            .source
            .contains("binding = 2) uniform sampler2D second;")
    );
    assert!(translate("uniform sampler2D second;\nuniform sampler2D second;\n").is_err());
}

#[test]
fn duplicate_tex_sampler_and_uniform_overflow_are_refused() {
    assert!(
        translate("uniform sampler2D tex;\nuniform sampler2D tex;\n").is_err(),
        "duplicate tex sampler must be rejected"
    );
    assert!(
        translate("uniform vec4 huge[300000000];\n").is_err(),
        "overflowing std140 uniform array must return an error"
    );
}
