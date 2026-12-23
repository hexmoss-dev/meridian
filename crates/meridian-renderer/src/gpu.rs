//! Opening the GPU with the renderer's shaders, and the textures and
//! pictures it draws into.

use std::sync::Arc;

use drm_fourcc::DrmFourcc;
use meridian_vulkan::{self as vulkan, Priority, Renderer, Texture, VulkanError};

/// The renderer's shaders, kept compiled by tests/programs.rs.
pub mod programs {
    include!("programs/programs.rs");
}

/// Opens the GPU with render node `node`, or the software device, at an
/// app's priority, and makes the renderer's shaders known to it, checked
/// by the validation layers when `validate`.
///
/// # Errors
/// When neither has Vulkan 1.3 Meridian can draw with, or one refuses a
/// shader.
pub fn open(node: Option<u64>, validate: bool) -> Result<Renderer, VulkanError> {
    renderer_on(&vulkan::Device::open(node, Priority::Normal, validate)?)
}

/// A renderer drawing with `device`, the renderer's shaders known to it.
///
/// # Errors
/// When the device refuses a shader.
pub fn renderer_on(device: &Arc<vulkan::Device>) -> Result<Renderer, VulkanError> {
    let renderer = Renderer::new(device)?;
    for shader in programs::ALL {
        renderer.register(shader)?;
    }
    Ok(renderer)
}

/// A texture of the GPU's own for `what`, `size` large, in 8-bit RGBA.
///
/// # Errors
/// When the GPU has no memory for it.
pub fn texture(
    renderer: &mut Renderer,
    what: &'static str,
    (width, height): (i32, i32),
) -> Result<Texture, VulkanError> {
    texture_of(renderer, what, DrmFourcc::Abgr8888, (width, height))
}

/// A texture of the GPU's own for `what`, `size` large, in `fourcc`.
///
/// # Errors
/// When the GPU has no memory for it.
pub fn texture_of(
    renderer: &mut Renderer,
    what: &'static str,
    fourcc: DrmFourcc,
    (width, height): (i32, i32),
) -> Result<Texture, VulkanError> {
    renderer.create_texture(
        fourcc as u32,
        (width.max(1).cast_unsigned(), height.max(1).cast_unsigned()),
        what,
    )
}

/// What tests draw with.
#[cfg(test)]
pub mod testing;
