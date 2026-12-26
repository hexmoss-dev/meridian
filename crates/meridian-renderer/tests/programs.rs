//! The renderer's programs are kept compiled in `src/programs`, as the
//! published crate builds without the shader tools: each put together from
//! the pieces in `src/shaders`, carried over to Vulkan's GLSL and compiled
//! to SPIR-V, with a parameter struct that fills its uniform block. This
//! fails when the shaders, the list below or the tools changed since they
//! were compiled; `MERIDIAN_WRITE_PROGRAMS=1` compiles them again.

#![expect(
    clippy::unwrap_used,
    reason = "helpers fail the test by panicking, as the tests do"
)]

use std::{
    fs,
    path::{Path, PathBuf},
};

use meridian_glsl::programs::{self, Group, Program, defined, pixel, texture};

const SCENE: [Program; 13] = [
    texture("rounded_texture", "rounded_texture.frag"),
    defined(
        texture("rounded_texture_converted", "rounded_texture.frag"),
        &["CONVERT"],
    ),
    pixel("rounded_rect", "rounded_rect.frag"),
    pixel("box_shadow", "box_shadow.frag"),
    texture("premultiply", "premultiply.frag"),
    texture("symbolic", "symbolic.frag"),
    defined(texture("symbolic_shadow", "symbolic.frag"), &["SHADOW"]),
    pixel("spinner", "spinner.frag"),
    defined(pixel("raster_16", "raster.frag"), &["SEGMENTS 16"]),
    defined(pixel("raster_64", "raster.frag"), &["SEGMENTS 64"]),
    defined(pixel("raster_256", "raster.frag"), &["SEGMENTS 256"]),
    texture("covered", "covered.frag"),
    defined(texture("covered_even_odd", "covered.frag"), &["EVEN_ODD"]),
];

const TEXT: [Program; 7] = [
    defined(texture("glyphs", "glyphs.frag"), &["RUN 32"]),
    defined(
        texture("glyphs_shadow", "glyphs.frag"),
        &["RUN 32", "SHADOW"],
    ),
    defined(
        texture("colr_fill", "colr_fill.frag"),
        &["CLIPS 4", "STOPS 32", "STOP_GROUPS 8"],
    ),
    defined(texture("colr_merge", "colr_merge.frag"), &["CLIPS 4"]),
    texture("masked", "masked.frag"),
    texture("palette", "palette.frag"),
    defined(texture("palette_shadow", "palette.frag"), &["SHADOW"]),
];

const GLASS: [Program; 18] = [
    texture("blocks", "blocks.frag"),
    texture("halved", "halved.frag"),
    defined(texture("halved_first", "halved.frag"), &["FIRST"]),
    texture("gaussian", "gaussian.frag"),
    defined(texture("gaussian_first", "gaussian.frag"), &["FIRST"]),
    defined(texture("gaussian_atlas", "gaussian.frag"), &["ATLAS"]),
    defined(
        texture("gaussian_atlas_first", "gaussian.frag"),
        &["FIRST", "ATLAS"],
    ),
    texture("filtered", "filtered.frag"),
    defined(texture("filtered_light", "filtered.frag"), &["LIGHT"]),
    defined(texture("blur_first", "blur_down.frag"), &["FIRST"]),
    texture("blur_down", "blur_down.frag"),
    texture("blur_up", "blur_up.frag"),
    defined(
        texture("blur_atlas_first", "blur_down.frag"),
        &["FIRST", "ATLAS"],
    ),
    defined(texture("blur_atlas_down", "blur_down.frag"), &["ATLAS"]),
    defined(texture("blur_atlas_up", "blur_up.frag"), &["ATLAS"]),
    texture("glass", "glass.frag"),
    defined(texture("glass_inside", "glass.frag"), &["INSIDE"]),
    texture("turned", "turned.frag"),
];

const GROUPS: [Group<'static>; 3] = [
    Group {
        name: "scene",
        programs: &SCENE,
    },
    Group {
        name: "text",
        programs: &TEXT,
    },
    Group {
        name: "glass",
        programs: &GLASS,
    },
];

const KEPT: &str = "src/programs";
const HEADER: &str = "// Compiled from src/shaders by tests/programs.rs, fingerprint ";
const GROUP_HEADER: &str = "// Compiled from src/shaders by tests/programs.rs.";
const MAX_GENERATED_LINES: usize = 1000;

fn manifest() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn collect_files(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect_files(root, &path, out);
        } else {
            let name = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            out.push((name, fs::read(&path).unwrap()));
        }
    }
}

fn files(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut collected = Vec::new();
    collect_files(dir, dir, &mut collected);
    collected.sort();
    collected
}

fn fingerprint() -> u64 {
    let root = manifest();
    let mut parts = vec![format!("{GROUPS:?}").into_bytes()];
    for dir in [root.join("src/shaders"), root.join("../meridian-glsl/src")] {
        for (name, contents) in files(&dir) {
            parts.push(name.into_bytes());
            parts.push(contents);
        }
    }
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for part in &parts {
        for &byte in part.iter().chain(&(part.len() as u64).to_le_bytes()) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    }
    hash
}

fn write(fingerprint: u64) {
    let root = manifest();
    let out = tempfile::tempdir().unwrap();
    let built = programs::build_groups(&GROUPS, &[&root.join("src/shaders")], &[], out.path())
        .unwrap_or_else(|error| panic!("{error}"));
    let kept = root.join(KEPT);
    for (name, _) in files(&kept) {
        fs::remove_file(kept.join(name)).unwrap();
    }
    for group in &GROUPS {
        for program in group.programs {
            let name = format!("{}.frag.spv", program.name());
            fs::copy(out.path().join(&name), kept.join(&name)).unwrap();
        }
    }
    for (name, source) in built.files {
        fs::write(kept.join(name), format!("{GROUP_HEADER}\n\n{source}")).unwrap();
    }
    fs::write(
        kept.join("programs.rs"),
        format!("{HEADER}{fingerprint:016x}.\n\n{}", built.root),
    )
    .unwrap();
}

#[test]
fn the_kept_programs_are_compiled_from_the_shaders_as_they_are() {
    let fingerprint = fingerprint();
    if std::env::var_os("MERIDIAN_WRITE_PROGRAMS").is_some() {
        write(fingerprint);
    }
    let kept_dir = manifest().join(KEPT);
    let kept = fs::read_to_string(kept_dir.join("programs.rs")).unwrap();
    let first = kept.lines().next().unwrap_or_default();
    assert_eq!(
        first,
        format!("{HEADER}{fingerprint:016x}."),
        "the shaders changed since they were compiled: run this test with \
         MERIDIAN_WRITE_PROGRAMS=1"
    );
    for file in ["programs.rs", "scene.rs", "text.rs", "glass.rs"] {
        let source = fs::read_to_string(kept_dir.join(file)).unwrap();
        let lines = source.lines().count();
        assert!(
            lines < MAX_GENERATED_LINES,
            "{file} has {lines} lines (limit {MAX_GENERATED_LINES})"
        );
    }
}
