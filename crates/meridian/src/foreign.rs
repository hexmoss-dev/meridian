//! xdg-foreign: a window of one client made the parent of another's, as a
//! portal's dialog is made a dialog of the window of the app that asked
//! for it. Each window attached to an exported one is let go of when the
//! export is, or the exported window closes, and its importer is told.
//!
//! Importing is out of sandboxed clients' reach: attached, a window of
//! theirs would block another app's. Exporting stays open to them, for a
//! portal to attach its dialogs to their windows.

use tracing::warn;
use wayland_protocols::xdg::foreign::zv2::server::{
    zxdg_exported_v2::{self, ZxdgExportedV2},
    zxdg_exporter_v2::{self, ZxdgExporterV2},
    zxdg_imported_v2::{self, ZxdgImportedV2},
    zxdg_importer_v2::{self, ZxdgImporterV2},
};
use wayland_server::{
    Client, DataInit, DisplayHandle, New, Resource, backend::ClientId,
    protocol::wl_surface::WlSurface,
};

use crate::{
    dispatch::{Binds, Requests},
    security::{unguessable_name, unsandboxed},
    state::State,
    xdg::toplevel_of,
};

const VERSION: u32 = 1;
/// Bounds active xdg-foreign exports per client so a sandboxed client cannot
/// exhaust memory or grow handle scans unboundedly.
const MAX_EXPORTS_PER_CLIENT: usize = 64;
/// Bounds total active xdg-foreign exports across all clients.
const MAX_EXPORTS: usize = 512;

pub fn create_globals(display: &DisplayHandle) {
    display.create_global::<State, ZxdgExporterV2, _>(VERSION, Exporter);
    display.create_global::<State, ZxdgImporterV2, _>(VERSION, Importer);
}

/// The windows exported and not let go of.
#[derive(Debug, Default)]
pub struct Exports(Vec<Export>);

#[derive(Debug)]
struct Export {
    client: ClientId,
    handle: String,
    surface: WlSurface,
    imports: Vec<ZxdgImportedV2>,
    children: Vec<(WlSurface, ZxdgImportedV2)>,
}

fn let_go_of(child: &WlSurface, parent: &WlSurface) -> bool {
    if let Some(toplevel) = toplevel_of(child)
        && toplevel.parent().as_ref() == Some(parent)
    {
        toplevel.set_parent(None);
        return true;
    }
    false
}

impl Exports {
    fn find(&mut self, handle: &str) -> Option<&mut Export> {
        self.0.iter_mut().find(|export| export.handle == handle)
    }

    fn end(&mut self, which: impl Fn(&Export) -> bool) -> Vec<WlSurface> {
        let mut detached = Vec::new();
        self.0.retain(|export| {
            if !which(export) {
                return true;
            }
            for (child, _) in &export.children {
                if let_go_of(child, &export.surface) {
                    detached.push(child.clone());
                }
            }
            for import in export.imports.iter().filter(|import| import.is_alive()) {
                import.destroyed();
            }
            false
        });
        detached
    }
}

impl State {
    pub(crate) fn foreign_toplevel_destroyed(&mut self, surface: &WlSurface) {
        let detached = self
            .protocols
            .exports
            .end(|export| export.surface == *surface);
        for child in detached {
            self.foreign_parent_changed(&child);
        }
    }

    fn foreign_parent_changed(&mut self, child: &WlSurface) {
        let Some(id) = self.shell.window_by_surface(child).map(|window| window.id) else {
            return;
        };
        if self.sync_window_capabilities(id)
            && let Some(window) = self.shell.window(id).filter(|window| window.configured())
        {
            window.configure();
        }
        self.attach_dialogs();
        self.queue_frame();
    }
}

#[derive(Debug)]
struct Exporter;

impl Binds<ZxdgExporterV2> for Exporter {
    fn bind(
        &self,
        _state: &mut State,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<ZxdgExporterV2>,
        data_init: &mut DataInit<'_, State>,
    ) {
        data_init.init(resource, Exporter);
    }

    fn can_view(&self, _client: &Client) -> bool {
        true
    }
}

impl Requests<ZxdgExporterV2> for Exporter {
    fn request(
        &self,
        state: &mut State,
        client: &Client,
        resource: &ZxdgExporterV2,
        request: zxdg_exporter_v2::Request,
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        let zxdg_exporter_v2::Request::ExportToplevel { id, surface } = request else {
            return;
        };
        if toplevel_of(&surface).is_none() {
            data_init.init(id, Exported(String::new()));
            resource.post_error(
                zxdg_exporter_v2::Error::InvalidSurface,
                "only an xdg_toplevel can be exported",
            );
            return;
        }
        let client_id = client.id();
        let client_exports = state
            .protocols
            .exports
            .0
            .iter()
            .filter(|export| export.client == client_id)
            .count();
        if client_exports >= MAX_EXPORTS_PER_CLIENT
            || state.protocols.exports.0.len() >= MAX_EXPORTS
        {
            warn!(
                client_exports,
                total_exports = state.protocols.exports.0.len(),
                "xdg-foreign export limit reached"
            );
            let exported = data_init.init(id, Exported(String::new()));
            exported.handle(String::new());
            return;
        }
        let handle = unguessable_name();
        let exported = data_init.init(id, Exported(handle.clone()));
        exported.handle(handle.clone());
        state.protocols.exports.0.push(Export {
            client: client_id,
            handle,
            surface,
            imports: Vec::new(),
            children: Vec::new(),
        });
    }
}

#[derive(Debug)]
struct Exported(String);

impl Requests<ZxdgExportedV2> for Exported {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        _resource: &ZxdgExportedV2,
        _request: zxdg_exported_v2::Request,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, _resource: &ZxdgExportedV2) {
        if self.0.is_empty() {
            return;
        }
        let detached = state
            .protocols
            .exports
            .end(|export| export.handle == self.0);
        for child in detached {
            state.foreign_parent_changed(&child);
        }
    }
}

#[derive(Debug)]
struct Importer;

impl Binds<ZxdgImporterV2> for Importer {
    fn bind(
        &self,
        _state: &mut State,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<ZxdgImporterV2>,
        data_init: &mut DataInit<'_, State>,
    ) {
        data_init.init(resource, Importer);
    }

    fn can_view(&self, client: &Client) -> bool {
        unsandboxed(client)
    }
}

impl Requests<ZxdgImporterV2> for Importer {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        _resource: &ZxdgImporterV2,
        request: zxdg_importer_v2::Request,
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        let zxdg_importer_v2::Request::ImportToplevel { id, handle } = request else {
            return;
        };
        let imported = data_init.init(id, Imported(handle.clone()));
        match state.protocols.exports.find(&handle) {
            Some(export) => export.imports.push(imported),
            None => imported.destroyed(),
        }
    }
}

#[derive(Debug)]
struct Imported(String);

impl Requests<ZxdgImportedV2> for Imported {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        resource: &ZxdgImportedV2,
        request: zxdg_imported_v2::Request,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        let zxdg_imported_v2::Request::SetParentOf { surface: child } = request else {
            return;
        };
        // An import whose export ended is inert.
        let Some(export) = state.protocols.exports.find(&self.0) else {
            return;
        };
        let Some(toplevel) =
            toplevel_of(&child).filter(|toplevel| toplevel.can_belong_to(&export.surface))
        else {
            resource.post_error(
                zxdg_imported_v2::Error::InvalidSurface,
                "the surface cannot be made a child of the exported window",
            );
            return;
        };
        toplevel.set_parent(Some(export.surface.clone()));
        export.children.retain(|(held, _)| *held != child);
        export.children.push((child.clone(), resource.clone()));
        state.foreign_parent_changed(&child);
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, resource: &ZxdgImportedV2) {
        let mut detached = Vec::new();
        if let Some(export) = state.protocols.exports.find(&self.0) {
            export.imports.retain(|import| import != resource);
            let parent = export.surface.clone();
            export.children.retain(|(child, by)| {
                let kept = by != resource;
                if !kept && let_go_of(child, &parent) {
                    detached.push(child.clone());
                }
                kept
            });
        }
        for child in detached {
            state.foreign_parent_changed(&child);
        }
    }
}
