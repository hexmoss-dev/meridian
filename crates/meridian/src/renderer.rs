//! The renderer outputs are drawn with, the compositor's own shaders on
//! it, and the client buffers it takes in.

use std::os::fd::AsFd;

use meridian_kms::Format;
use meridian_vulkan::{self as vulkan, Region, Renderer, Texture, VulkanError, vk};

pub use meridian_renderer::gpu::{texture, texture_of};

use crate::{
    control::Image,
    dmabuf::Dmabuf,
    geometry::{Physical, Rectangle},
};

/// The renderer's shaders and the compositor's own, put together and
/// compiled by build.rs.
pub mod programs {
    pub use meridian_renderer::gpu::programs::*;

    include!(concat!(env!("OUT_DIR"), "/shaders/programs.rs"));
}

/// Opens the GPU with render node `node`, or the software device, its
/// work ahead of apps' where the kernel grants it, and makes the
/// renderer's shaders and the compositor's known to it, checked by the
/// validation layers when `validate`.
///
/// # Errors
/// When neither has Vulkan 1.3 Meridian can draw with, or one refuses a
/// shader.
pub fn open(node: Option<u64>, validate: bool) -> Result<Renderer, VulkanError> {
    let device = meridian_realtime::capabilities::with_sys_nice(|| {
        vulkan::Device::open(node, vulkan::Priority::High, validate)
    })?;
    let renderer = meridian_renderer::gpu::renderer_on(&device)?;
    for shader in programs::ALL {
        renderer.register(shader)?;
    }
    Ok(renderer)
}

/// The formats and modifiers of dmabufs the GPU draws from, or with
/// `drawn` into.
pub fn dmabuf_formats(renderer: &Renderer, drawn: bool) -> Vec<Format> {
    let usage = if drawn {
        vk::ImageUsageFlags::COLOR_ATTACHMENT
    } else {
        vk::ImageUsageFlags::SAMPLED
    };
    renderer
        .dmabuf_formats(usage)
        .into_iter()
        .map(|format| Format {
            fourcc: format.fourcc,
            modifier: format.modifier,
        })
        .collect()
}

/// Takes a dmabuf in, to draw from or, with `target`, into.
///
/// # Errors
/// When the GPU does not take it.
pub fn import_dmabuf(
    renderer: &mut Renderer,
    dmabuf: &Dmabuf,
    target: bool,
) -> Result<Texture, VulkanError> {
    import_encoded(renderer, dmabuf, target, vulkan::Encoding::default())
}

/// As [`import_dmabuf`], for a buffer that says how its colors are held.
///
/// # Errors
/// When the GPU does not take the buffer.
pub fn import_encoded(
    renderer: &mut Renderer,
    dmabuf: &Dmabuf,
    target: bool,
    encoding: vulkan::Encoding,
) -> Result<Texture, VulkanError> {
    let planes: Vec<vulkan::Plane<'_>> = dmabuf
        .planes()
        .iter()
        .map(|plane| vulkan::Plane {
            fd: plane.fd.as_fd(),
            offset: plane.offset,
            stride: plane.stride,
        })
        .collect();
    let format = dmabuf.format();
    let size = dmabuf.size();
    renderer.import_dmabuf(
        &vulkan::Dmabuf {
            width: size.w.max(0).cast_unsigned(),
            height: size.h.max(0).cast_unsigned(),
            fourcc: format.fourcc,
            modifier: format.modifier,
            planes: &planes,
            encoding,
        },
        dmabuf.y_inverted(),
        target,
    )
}

/// The pixels of `region` of `texture`, rows top first, once the GPU has
/// drawn it.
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

/// Converts packed RGBA pixels to little-endian BGRA/XRGB in place.
pub(crate) fn rgba_to_bgra_in_place(pixels: &mut [u8], opaque: bool) {
    let (chunks, _) = pixels.as_chunks_mut::<4>();
    for pixel in chunks {
        pixel.swap(0, 2);
        if opaque {
            pixel[3] = u8::MAX;
        }
    }
}

/// Copies packed RGBA pixels as little-endian BGRA/XRGB.
pub(crate) fn rgba_to_bgra(pixels: &[u8], opaque: bool) -> Vec<u8> {
    let mut converted = pixels.to_vec();
    rgba_to_bgra_in_place(&mut converted, opaque);
    converted
}

#[cfg(test)]
struct TestVulkanGate {
    state: std::sync::Mutex<(Option<std::thread::ThreadId>, usize)>,
    ready: std::sync::Condvar,
}

#[cfg(test)]
fn test_vulkan_gate() -> &'static TestVulkanGate {
    static GATE: std::sync::OnceLock<TestVulkanGate> = std::sync::OnceLock::new();
    GATE.get_or_init(|| TestVulkanGate {
        state: std::sync::Mutex::new((None, 0)),
        ready: std::sync::Condvar::new(),
    })
}

/// Reentrant per-thread guard that serializes software Vulkan unit tests across
/// threads so Mesa's lavapipe driver never runs concurrent multi-device teardown.
#[cfg(test)]
pub(crate) struct TestVulkanGuard(std::marker::PhantomData<*const ()>);

#[cfg(test)]
impl Drop for TestVulkanGuard {
    fn drop(&mut self) {
        let gate = test_vulkan_gate();
        let mut state = gate
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        debug_assert_eq!(state.0, Some(std::thread::current().id()));
        state.1 = state.1.saturating_sub(1);
        if state.1 == 0 {
            state.0 = None;
            gate.ready.notify_one();
        }
    }
}

#[cfg(test)]
pub(crate) fn test_lock() -> TestVulkanGuard {
    let gate = test_vulkan_gate();
    let me = std::thread::current().id();
    let mut state = gate
        .state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    while state.0.is_some_and(|owner| owner != me) {
        state = gate
            .ready
            .wait(state)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
    }
    state.0 = Some(me);
    state.1 += 1;
    TestVulkanGuard(std::marker::PhantomData)
}

#[cfg(test)]
pub(crate) struct TestRenderer {
    renderer: Renderer,
    _lock: TestVulkanGuard,
}

#[cfg(test)]
impl std::ops::Deref for TestRenderer {
    type Target = Renderer;

    fn deref(&self) -> &Self::Target {
        &self.renderer
    }
}

#[cfg(test)]
impl std::ops::DerefMut for TestRenderer {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.renderer
    }
}

#[cfg(test)]
pub(crate) fn open_test_software() -> TestRenderer {
    let lock = test_lock();
    let renderer = open(None, false).expect("software Vulkan renderer");
    TestRenderer {
        renderer,
        _lock: lock,
    }
}

#[cfg(test)]
mod tests {
    use super::{rgba_to_bgra, rgba_to_bgra_in_place, test_lock};

    #[test]
    fn rgba_to_bgra_swizzles_channels_and_optionally_sets_opaque_alpha() {
        let source = [10, 20, 30, 40, 200, 150, 100, 0];
        assert_eq!(
            rgba_to_bgra(&source, false),
            vec![30, 20, 10, 40, 100, 150, 200, 0]
        );
        let mut opaque = source;
        rgba_to_bgra_in_place(&mut opaque, true);
        assert_eq!(opaque, [30, 20, 10, u8::MAX, 100, 150, 200, u8::MAX]);
    }

    #[test]
    fn test_lock_reenters_on_same_thread_and_blocks_peer_until_final_drop() {
        use std::{sync::mpsc, time::Duration};

        let outer = test_lock();
        let inner = test_lock();
        let (tx, rx) = mpsc::channel();
        let peer = std::thread::spawn(move || {
            let _guard = test_lock();
            let _ = tx.send(());
        });

        drop(inner);
        assert!(
            rx.recv_timeout(Duration::from_millis(50)).is_err(),
            "peer thread must stay blocked while outer guard is held"
        );

        drop(outer);
        assert!(
            rx.recv_timeout(Duration::from_secs(2)).is_ok(),
            "peer thread must proceed once final guard drops"
        );
        peer.join().expect("peer joined");
    }
}
