//! Windows handed to other programs by a handle, for them to put their
//! own dialogs over.

use std::{fmt, sync::Arc};

use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, protocol::wl_surface::WlSurface};
use wayland_protocols::xdg::foreign::zv2::client::zxdg_exported_v2::{self, ZxdgExportedV2};

use crate::display::{Display, dispatch_until};

struct ExportedInner {
    exported: Option<ZxdgExportedV2>,
    handle: String,
}

impl Drop for ExportedInner {
    fn drop(&mut self) {
        if let Some(exported) = &self.exported {
            exported.destroy();
        }
    }
}

/// A window handed out, by its handle while this is kept.
///
/// Cloning keeps the underlying `xdg-foreign` export alive until the last
/// clone is dropped.
#[derive(Clone)]
#[must_use]
pub struct Exported {
    inner: Arc<ExportedInner>,
}

impl fmt::Debug for Exported {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Exported")
            .field("handle", &self.inner.handle)
            .finish_non_exhaustive()
    }
}

impl Exported {
    /// Returns the opaque `xdg_foreign` handle string for parenting a portal or
    /// child window to this surface.
    pub fn handle(&self) -> &str {
        &self.inner.handle
    }

    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn synthetic(handle: impl Into<String>) -> Self {
        Self {
            inner: Arc::new(ExportedInner {
                exported: None,
                handle: handle.into(),
            }),
        }
    }

    fn from_handle(exported: ZxdgExportedV2, handle: String) -> Option<Self> {
        if handle.is_empty() {
            exported.destroy();
            return None;
        }
        Some(Self {
            inner: Arc::new(ExportedInner {
                exported: Some(exported),
                handle,
            }),
        })
    }
}

impl Display {
    /// The window of `surface` handed out; none when the compositor hands
    /// out no windows.
    pub fn export(&self, surface: &WlSurface) -> Option<Exported> {
        if !surface.is_alive() {
            return None;
        }
        let foreign = self.shared().heard.borrow().exporter.clone()?;
        if !foreign.is_alive() {
            return None;
        }
        let mut queue = self.connection().new_event_queue::<Handed>();
        let exported = foreign.export_toplevel(surface, &queue.handle(), ());
        if !exported.is_alive() {
            return None;
        }
        let mut handed = Handed(None);
        if let Err(error) = dispatch_until(self.connection(), &mut queue, &mut handed, |handed| {
            handed.0.is_some()
        }) {
            tracing::warn!("the compositor handed out no window: {error}");
            exported.destroy();
            return None;
        }
        if let Some(handle) = handed.0 {
            Exported::from_handle(exported, handle)
        } else {
            exported.destroy();
            None
        }
    }
}

struct Handed(Option<String>);

impl Dispatch<ZxdgExportedV2, ()> for Handed {
    fn event(
        handed: &mut Self,
        _: &ZxdgExportedV2,
        event: zxdg_exported_v2::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zxdg_exported_v2::Event::Handle { handle } = event {
            handed.0 = Some(handle);
        }
    }
}

#[cfg(test)]
mod tests;
