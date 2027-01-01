use std::{
    path::PathBuf,
    sync::{Mutex, MutexGuard, PoisonError},
};

use meridian_vulkan::{Region, Renderer, Texture, VulkanError};

use crate::geometry::{Physical, Rectangle};

/// Pixels read back, rows top first, four bytes each.
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// The pixels of `region` of `texture` once the GPU has drawn it.
///
/// # Errors
/// When the texture cannot be read back, or the GPU fails.
pub fn read(
    renderer: &mut Renderer,
    texture: &Texture,
    region: Rectangle<i32, Physical>,
) -> Result<Image, VulkanError> {
    let readback = renderer.read(
        texture,
        Region {
            x: region.loc.x.max(0).cast_unsigned(),
            y: region.loc.y.max(0).cast_unsigned(),
            width: region.size.w.max(0).cast_unsigned(),
            height: region.size.h.max(0).cast_unsigned(),
        },
    )?;
    let (width, height) = readback.size();
    Ok(Image {
        width,
        height,
        pixels: readback.rgba()?,
    })
}

/// Serializes software Vulkan tests in one process because Mesa's lavapipe
/// driver is not safe across concurrent multi-device creation and teardown.
pub(crate) fn lock() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The GPU tests draw on.
pub struct Gpu {
    pub renderer: Renderer,
    _lock: MutexGuard<'static, ()>,
}

impl Gpu {
    /// The GPU whose render node comes first by name, in software
    /// without one, with the shaders known to it and checked by the
    /// validation layers when `MERIDIAN_VULKAN_VALIDATION` is set.
    ///
    /// # Errors
    /// When neither has Vulkan 1.3, or one refuses a shader.
    pub fn any() -> Result<Self, VulkanError> {
        let validate = std::env::var_os("MERIDIAN_VULKAN_VALIDATION").is_some();
        Self::open(first_render_node().map(|(_, device)| device), validate)
    }

    /// As [`Self::any`], always checking shaders with Vulkan validation layers
    /// and requiring a render node unless `MERIDIAN_TESTS_WITHOUT_GPU` is set.
    ///
    /// # Errors
    /// When neither has Vulkan 1.3, or one refuses a shader.
    ///
    /// # Panics
    /// Where there is no render node and the tests are not told to run
    /// without one.
    pub fn validated() -> Result<Self, VulkanError> {
        Self::open(test_render_node().map(|(_, device)| device), true)
    }

    fn open(node: Option<u64>, validate: bool) -> Result<Self, VulkanError> {
        let lock = lock();
        Ok(Self {
            renderer: super::open(node, validate)?,
            _lock: lock,
        })
    }
}

impl std::ops::Deref for Gpu {
    type Target = Renderer;

    fn deref(&self) -> &Self::Target {
        &self.renderer
    }
}

impl std::ops::DerefMut for Gpu {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.renderer
    }
}

/// The render node tests run on. Where `MERIDIAN_TESTS_WITHOUT_GPU` is
/// set and there is none, none: they draw in software, and what only a
/// GPU does goes untested. Elsewhere a missing one fails the test.
///
/// # Panics
/// Where there is no render node and the tests are not told to run
/// without one.
pub fn test_node() -> Option<PathBuf> {
    test_render_node().map(|(path, _)| path)
}

fn test_render_node() -> Option<(PathBuf, u64)> {
    let node = first_render_node();
    assert!(
        node.is_some() || std::env::var_os("MERIDIAN_TESTS_WITHOUT_GPU").is_some(),
        "no render node; MERIDIAN_TESTS_WITHOUT_GPU=1 runs the tests in software"
    );
    node
}

fn first_render_node() -> Option<(PathBuf, u64)> {
    let mut paths: Vec<_> = std::fs::read_dir("/dev/dri")
        .ok()?
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("renderD"))
        })
        .collect();
    paths.sort();
    paths.into_iter().find_map(|path| {
        let stat = rustix::fs::stat(&path).ok()?;
        (rustix::fs::FileType::from_raw_mode(stat.st_mode) == rustix::fs::FileType::CharacterDevice)
            .then_some((path, stat.st_rdev))
    })
}
