//! A crate's fragment programs, each put together from its source and the
//! pieces it marks, carried over to Vulkan and compiled, with the Rust
//! module that draws with it: its SPIR-V and a parameter struct that fills
//! its uniform block.
//!
//! A line `//_NAME_` in a source stands for the piece `name.glsl`, read
//! from the first of the directories that has it; a mark with no such file
//! is left as the comment it is.

use std::{
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
};

use crate::{ShaderError, Stage, Ty, Uniform};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Texture,
    Pixel,
}

/// A fragment program: a source file, made into a variant by its defines.
#[derive(Debug, Clone, Copy)]
pub struct Program {
    name: &'static str,
    file: &'static str,
    kind: Kind,
    defines: &'static [&'static str],
}

impl Program {
    /// Its name, which its SPIR-V file and module are named after.
    pub const fn name(&self) -> &'static str {
        self.name
    }
}

/// A program `name` that draws a texture, from `file`.
pub const fn texture(name: &'static str, file: &'static str) -> Program {
    Program {
        name,
        file,
        kind: Kind::Texture,
        defines: &[],
    }
}

/// A program `name` that draws a shape from nothing, from `file`.
pub const fn pixel(name: &'static str, file: &'static str) -> Program {
    Program {
        name,
        file,
        kind: Kind::Pixel,
        defines: &[],
    }
}

/// `program` with `defines` in front of its source.
pub const fn defined(program: Program, defines: &'static [&'static str]) -> Program {
    Program { defines, ..program }
}

struct Sources<'a> {
    dirs: &'a [&'a Path],
    values: &'a [(&'a str, &'a str)],
}

// Caps recursive shader includes well above shader nesting while preventing stack overflow.
const MAX_SPLICE_DEPTH: usize = 16;

impl Sources<'_> {
    fn find(&self, file: &str) -> Option<PathBuf> {
        self.dirs
            .iter()
            .map(|dir| dir.join(file))
            .find(|path| path.is_file())
    }

    fn spliced(&self, file: &str) -> Result<String, ShaderError> {
        let mut stack = Vec::new();
        self.spliced_within(file, &mut stack)
    }

    fn spliced_within(&self, file: &str, stack: &mut Vec<PathBuf>) -> Result<String, ShaderError> {
        if stack.len() >= MAX_SPLICE_DEPTH {
            return Err(ShaderError::NotCarried {
                what: "shader splice nesting exceeds limit",
                line: file.to_owned(),
            });
        }
        let path = self.find(file).ok_or_else(|| ShaderError::Missing {
            file: file.to_owned(),
            dirs: self.dirs.iter().map(|dir| dir.to_path_buf()).collect(),
        })?;
        if stack.contains(&path) {
            return Err(ShaderError::NotCarried {
                what: "cyclic shader splice",
                line: file.to_owned(),
            });
        }
        stack.push(path.clone());
        let result = (|| {
            let mut source = String::new();
            for line in read(&path)?.split_inclusive('\n') {
                let piece = line
                    .trim()
                    .strip_prefix("//_")
                    .and_then(|mark| mark.strip_suffix('_'))
                    .filter(|name| name.chars().all(|c| c.is_ascii_uppercase() || c == '_'))
                    .map(|name| format!("{}.glsl", name.to_ascii_lowercase()))
                    .filter(|piece| self.find(piece).is_some());
                match piece {
                    Some(piece) => {
                        let expanded = self.spliced_within(&piece, stack)?;
                        source.push_str(&line.replace(line.trim(), &expanded));
                    }
                    None => source.push_str(line),
                }
            }
            Ok(source)
        })();
        stack.pop();
        result
    }

    fn vulkan(&self, program: &Program) -> Result<String, ShaderError> {
        let defines = program.defines.iter().copied().chain(["DEBUG_FLAGS"]).fold(
            String::new(),
            |mut lines, define| {
                let _ = writeln!(lines, "#define {define}");
                lines
            },
        );
        let source = self
            .values
            .iter()
            .fold(self.spliced(program.file)?, |source, (name, value)| {
                source.replace(name, value)
            });
        Ok(match program.kind {
            Kind::Texture => source.replace("//_DEFINES_", &defines),
            Kind::Pixel => format!("#version 100\n{defines}{source}"),
        })
    }
}

fn read(path: &Path) -> Result<String, ShaderError> {
    fs::read_to_string(path).map_err(|source| ShaderError::Read {
        path: path.to_owned(),
        source,
    })
}

/// A named group of fragment programs emitted into its own sibling source file.
#[derive(Debug, Clone, Copy)]
pub struct Group<'a> {
    pub name: &'a str,
    pub programs: &'a [Program],
}

/// Generated Rust sources for grouped shader programs.
#[derive(Debug)]
pub struct BuiltGroups {
    pub root: String,
    pub files: Vec<(String, String)>,
}

/// Each of `programs` compiled into `out`, and the Rust code of their
/// modules and of `ALL`, which lists every one, to be put in `out` too: it
/// includes the SPIR-V from beside it. Their files and pieces are
/// read from the first of `dirs` that has each, with each of `values` put
/// in place of its name.
///
/// # Errors
/// When a file is missing, or a program is not carried over or compiled.
pub fn build(
    programs: &[Program],
    dirs: &[&Path],
    values: &[(&str, &str)],
    out: &Path,
) -> Result<String, ShaderError> {
    for dir in dirs {
        println!("cargo::rerun-if-changed={}", dir.display());
    }
    let sources = Sources { dirs, values };
    let mut taken: Vec<Vec<Uniform>> = Vec::new();
    let mut code = compile_group(programs, &sources, out, &mut taken)?;
    append_all(&mut code, programs);
    Ok(code)
}

/// Compiles `groups` into `out`, emitting one sibling Rust file per group and
/// a root file that includes each group and exports `ALL`.
///
/// # Errors
/// When a file is missing, or a program is not carried over or compiled.
pub fn build_groups(
    groups: &[Group<'_>],
    dirs: &[&Path],
    values: &[(&str, &str)],
    out: &Path,
) -> Result<BuiltGroups, ShaderError> {
    for dir in dirs {
        println!("cargo::rerun-if-changed={}", dir.display());
    }
    let sources = Sources { dirs, values };
    let mut taken: Vec<Vec<Uniform>> = Vec::new();
    let mut files = Vec::with_capacity(groups.len());
    let mut root = String::new();
    let mut all = Vec::new();
    for group in groups {
        let code = compile_group(group.programs, &sources, out, &mut taken)?;
        let file = format!("{}.rs", group.name);
        let _ = writeln!(root, "include!(\"{file}\");");
        files.push((file, code));
        all.extend_from_slice(group.programs);
    }
    root.push('\n');
    append_all(&mut root, &all);
    Ok(BuiltGroups { root, files })
}

fn compile_group(
    programs: &[Program],
    sources: &Sources<'_>,
    out: &Path,
    taken: &mut Vec<Vec<Uniform>>,
) -> Result<String, ShaderError> {
    let mut code = String::new();
    for program in programs {
        let name = program.name;
        let preprocessed = crate::preprocess(
            &sources.vulkan(program)?,
            Stage::Fragment,
            &format!("{name}.carried"),
            out,
        )?;
        let translated =
            crate::translate(&preprocessed).map_err(|source| ShaderError::Carrying {
                program: name.to_owned(),
                source: Box::new(source),
            })?;
        if translated.second && program.kind != Kind::Texture {
            return Err(ShaderError::Carrying {
                program: name.to_owned(),
                source: Box::new(ShaderError::NotCarried {
                    what: "a second texture on a shader that samples no first",
                    line: "uniform sampler2D second;".to_owned(),
                }),
            });
        }
        crate::compile(&translated.source, Stage::Fragment, name, out)?;
        let same_as = taken.contains(&translated.uniforms);
        code.push_str(&module(
            program,
            &translated.uniforms,
            translated.size,
            translated.second,
            same_as,
        ));
        if !same_as {
            taken.push(translated.uniforms);
        }
    }
    Ok(code)
}

fn append_all(code: &mut String, programs: &[Program]) {
    let _ = writeln!(
        code,
        "/// Every shader, to make known to the renderer.\n\
         pub const ALL: [&meridian_vulkan::Shader; {}] = [{}];",
        programs.len(),
        programs
            .iter()
            .map(|program| format!("&{}::SHADER", program.name))
            .collect::<Vec<_>>()
            .join(", ")
    );
}

fn rust_type(ty: Ty) -> &'static str {
    match ty {
        Ty::Float => "f32",
        Ty::Vec2 => "[f32; 2]",
        Ty::Vec3 => "[f32; 3]",
        Ty::Vec4 => "[f32; 4]",
        Ty::Mat3 => "[[f32; 3]; 3]",
    }
}

fn module(
    program: &Program,
    uniforms: &[Uniform],
    size: u32,
    second: bool,
    same_as: bool,
) -> String {
    let name = program.name;
    let sampled = program.kind == Kind::Texture;
    let mut code = format!(
        "pub mod {name} {{\n\
         \x20   pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {{\n\
         \x20       name: \"{name}\",\n\
         \x20       spirv: include_bytes!(\"{name}.frag.spv\"),\n\
         \x20       sampled: {sampled},\n\
         \x20       second: {second},\n\
         \x20       params: {size},\n\
         \x20   }};\n\n"
    );
    if same_as {
        code.push_str("}\n\n");
        return code;
    }
    // The standard library gives no arrays longer than 32 a default.
    let arrays = uniforms.iter().any(|uniform| uniform.length.is_some());
    let derived = if arrays {
        "Debug, Clone, Copy, PartialEq"
    } else {
        "Debug, Clone, Copy, Default, PartialEq"
    };
    let _ = write!(code, "    #[derive({derived})]\n    pub struct Params {{\n");
    let ty = |uniform: &Uniform| match uniform.length {
        Some(length) => format!("[{}; {length}]", rust_type(uniform.ty)),
        None => rust_type(uniform.ty).to_owned(),
    };
    for uniform in uniforms {
        let _ = writeln!(code, "        pub {}: {},", uniform.name, ty(uniform));
    }
    code.push_str("    }\n\n");
    if arrays {
        code.push_str(
            "    impl Default for Params {\n        fn default() -> Self {\n            Self {\n",
        );
        for uniform in uniforms {
            let zero = match (uniform.length, uniform.ty) {
                (Some(length), _) => format!("[[0.0; 4]; {length}]"),
                (None, Ty::Float) => "0.0".to_owned(),
                (None, Ty::Vec2) => "[0.0; 2]".to_owned(),
                (None, Ty::Vec3) => "[0.0; 3]".to_owned(),
                (None, Ty::Vec4) => "[0.0; 4]".to_owned(),
                (None, Ty::Mat3) => "[[0.0; 3]; 3]".to_owned(),
            };
            let _ = writeln!(code, "                {}: {zero},", uniform.name);
        }
        code.push_str("            }\n        }\n    }\n\n");
    }
    let _ = write!(
        code,
        "    impl meridian_vulkan::Params for Params {{\n\
         \x20       const SIZE: usize = {size};\n\n\
         \x20       fn write(&self, block: &mut [u8]) {{\n"
    );
    if uniforms.is_empty() {
        code.push_str("            let _ = block;\n");
    }
    for uniform in uniforms {
        let line = match uniform.ty {
            _ if uniform.length.is_some() => format!(
                "for (at, value) in self.{}.iter().enumerate() {{ meridian_vulkan::put(block, {} + at * 16, value); }}",
                uniform.name, uniform.offset
            ),
            Ty::Float => format!(
                "meridian_vulkan::put(block, {}, &[self.{}]);",
                uniform.offset, uniform.name
            ),
            Ty::Mat3 => format!(
                "meridian_vulkan::put_mat3(block, {}, &self.{});",
                uniform.offset, uniform.name
            ),
            _ => format!(
                "meridian_vulkan::put(block, {}, &self.{});",
                uniform.offset, uniform.name
            ),
        };
        let _ = writeln!(code, "            {line}");
    }
    code.push_str("        }\n    }\n}\n\n");
    code
}

#[cfg(test)]
mod tests;
