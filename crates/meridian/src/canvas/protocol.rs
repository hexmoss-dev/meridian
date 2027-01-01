use std::{
    os::fd::AsFd,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

use meridian_canvas::limits;
use meridian_vulkan::{Texture, VulkanError};
use wayland_server::{
    Client, DataInit, DisplayHandle, New, Resource, Weak,
    backend::ClientId,
    protocol::{wl_buffer::WlBuffer, wl_output::WlOutput, wl_surface::WlSurface},
};

use super::{Edits, PendingUploadBuffer, Shared, Step, icons, let_go_of_canvas, with_canvas};
use crate::{
    backend::{Capture, CaptureInto, Seen},
    buffers::DrawnAfter,
    compositor::{
        BufferAssignment, SurfaceAttributes, add_destruction_hook, add_pre_commit_hook, with_states,
    },
    dispatch::{Binds, Requests},
    extension::{attach, attached},
    fonts::Asked,
    geometry::{Logical, Physical, Point, Rectangle, Scale, Size, Transform},
    outputs::Output,
    protocols::canvas::{
        meridian_canvas_copy_v1::{self, MeridianCanvasCopyV1},
        meridian_canvas_font_v1::{self, MeridianCanvasFontV1},
        meridian_canvas_image_v1::{self, MeridianCanvasImageV1},
        meridian_canvas_manager_v1::{self, MeridianCanvasManagerV1},
        meridian_canvas_timeline_v1::{self, MeridianCanvasTimelineV1},
        meridian_canvas_v1::{self, MeridianCanvasV1},
    },
    render::canvas::model::Image,
    scene,
    security::unsandboxed,
    state::State,
    syncobj::{
        Release,
        timeline::{Point as SyncPoint, Syncobj, Wakeup},
    },
};

const VERSION: u32 = 20;

pub fn create_global(display: &DisplayHandle) {
    display.create_global::<State, MeridianCanvasManagerV1, _>(VERSION, ManagerGlobal);
}

#[derive(Debug)]
struct ManagerGlobal;

impl Binds<MeridianCanvasManagerV1> for ManagerGlobal {
    fn bind(
        &self,
        _state: &mut State,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<MeridianCanvasManagerV1>,
        data_init: &mut DataInit<'_, State>,
    ) {
        data_init.init(resource, Manager(Arc::new(Shared::new())));
    }

    fn can_view(&self, client: &Client) -> bool {
        unsandboxed(client)
    }
}

#[derive(Debug)]
struct Manager(Arc<Shared>);

fn pending(surface: &WlSurface, change: impl FnOnce(&mut Edits)) {
    if surface.is_alive() {
        with_states(surface, |states| {
            change(states.cached_state.get::<Edits>().pending());
        });
    }
}

struct Checked;

impl Requests<MeridianCanvasManagerV1> for Manager {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        resource: &MeridianCanvasManagerV1,
        request: meridian_canvas_manager_v1::Request,
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        match request {
            meridian_canvas_manager_v1::Request::GetCanvas { id, surface } => {
                self.get_canvas(state, resource, id, surface, data_init);
            }
            meridian_canvas_manager_v1::Request::CreateFont {
                id,
                handle,
                path,
                index,
                coords,
            } => {
                self.create_font(
                    state,
                    resource,
                    (id, handle),
                    (path, index, coords),
                    data_init,
                );
            }
            meridian_canvas_manager_v1::Request::CreateImage { id, handle, buffer } => {
                self.create_image(
                    state,
                    resource,
                    (id, handle),
                    &buffer,
                    meridian_vulkan::Encoding::default(),
                    data_init,
                );
            }
            meridian_canvas_manager_v1::Request::CreateEncodedImage {
                id,
                handle,
                buffer,
                matrix,
                full_range,
            } => {
                let matrix = match matrix {
                    1 => meridian_vulkan::Matrix::Bt601,
                    2 => meridian_vulkan::Matrix::Bt2020,
                    _ => meridian_vulkan::Matrix::Bt709,
                };
                let encoding = meridian_vulkan::Encoding {
                    matrix,
                    full_range: full_range != 0,
                };
                self.create_image(state, resource, (id, handle), &buffer, encoding, data_init);
            }
            meridian_canvas_manager_v1::Request::CaptureOutput {
                id,
                handle,
                output,
                paint_cursors,
            } => {
                if let Some(object) = self.init_image_object(resource, id, handle, data_init) {
                    self.picture_output(state, object, handle, &output, paint_cursors != 0);
                }
            }
            meridian_canvas_manager_v1::Request::ImportTimeline { id, fd } => {
                let timeline = state
                    .backend
                    .syncobj_device()
                    .and_then(|dev| Syncobj::import(&Arc::new(dev), fd.as_fd()).ok())
                    .map(Arc::new);
                data_init.init(id, TimelineObject(timeline));
            }
            meridian_canvas_manager_v1::Request::CreateImageSlot { id, handle } => {
                if self
                    .init_image_object(resource, id, handle, data_init)
                    .is_some()
                {
                    self.0.get().borrow_mut().create_image_slot(handle);
                }
            }
            _ => {}
        }
    }
}

impl Manager {
    fn get_canvas(
        &self,
        state: &mut State,
        resource: &MeridianCanvasManagerV1,
        id: New<MeridianCanvasV1>,
        surface: WlSurface,
        data_init: &mut DataInit<'_, State>,
    ) {
        let object = data_init.init(id, Object(surface.downgrade()));
        if !attach(&surface, &object) {
            resource.post_error(
                meridian_canvas_manager_v1::Error::CanvasExists,
                "the surface already has a canvas",
            );
            return;
        }
        let first = with_states(&surface, |states| {
            states.data_map.insert_if_missing(|| Checked)
        });
        if first {
            add_pre_commit_hook(&surface, refuse_buffers);
            add_pre_commit_hook(&surface, icons::ask_for_icons_and_fonts);
            add_pre_commit_hook(&surface, wait_for_slots);
            add_destruction_hook(&surface, let_go_of_canvas);
            add_destruction_hook(&surface, end_slot_waits);
        }
        pending(&surface, |edits| {
            edits.0.push(Step::Start {
                object,
                resources: Arc::clone(&self.0),
            });
        });
        state.shell.canvases.retain(Resource::is_alive);
        if !state.shell.canvases.contains(&surface) {
            state.shell.canvases.push(surface);
        }
    }

    fn init_font(
        &self,
        id: New<MeridianCanvasFontV1>,
        handle: u32,
        owned: bool,
        data_init: &mut DataInit<'_, State>,
    ) -> MeridianCanvasFontV1 {
        data_init.init(
            id,
            FontObject {
                handle,
                resources: Arc::clone(&self.0),
                owned,
            },
        )
    }

    fn init_image(
        &self,
        id: New<MeridianCanvasImageV1>,
        handle: u32,
        owned: bool,
        data_init: &mut DataInit<'_, State>,
    ) -> MeridianCanvasImageV1 {
        data_init.init(
            id,
            ImageObject {
                handle,
                resources: Arc::clone(&self.0),
                owned: AtomicBool::new(owned),
            },
        )
    }

    fn create_font(
        &self,
        state: &mut State,
        resource: &MeridianCanvasManagerV1,
        (id, handle): (New<MeridianCanvasFontV1>, u32),
        (path, index, coords): (String, u32, Vec<u8>),
        data_init: &mut DataInit<'_, State>,
    ) {
        let (pairs, []) = coords.as_chunks::<2>() else {
            self.init_font(id, handle, false, data_init);
            resource.post_error(
                meridian_canvas_manager_v1::Error::InvalidCoords,
                format!("{} bytes of coordinates", coords.len()),
            );
            return;
        };
        if self.0.get().borrow().has_font(handle) {
            self.init_font(id, handle, false, data_init);
            resource.post_error(
                meridian_canvas_manager_v1::Error::HandleInUse,
                format!("font {handle} exists"),
            );
            return;
        }
        let object = self.init_font(id, handle, true, data_init);
        let asked = Asked {
            path: PathBuf::from(path),
            index,
            coords: pairs.iter().map(|&pair| i16::from_ne_bytes(pair)).collect(),
        };
        self.open_font(state, &object, handle, asked);
    }

    fn init_image_object(
        &self,
        resource: &MeridianCanvasManagerV1,
        id: New<MeridianCanvasImageV1>,
        handle: u32,
        data_init: &mut DataInit<'_, State>,
    ) -> Option<MeridianCanvasImageV1> {
        if self.0.get().borrow().image_handle_used(handle) {
            self.init_image(id, handle, false, data_init);
            resource.post_error(
                meridian_canvas_manager_v1::Error::HandleInUse,
                format!("image {handle} exists"),
            );
            return None;
        }
        Some(self.init_image(id, handle, true, data_init))
    }
    fn create_image(
        &self,
        state: &mut State,
        resource: &MeridianCanvasManagerV1,
        (id, handle): (New<MeridianCanvasImageV1>, u32),
        buffer: &WlBuffer,
        encoding: meridian_vulkan::Encoding,
        data_init: &mut DataInit<'_, State>,
    ) {
        if self.0.get().borrow().image_handle_used(handle) {
            self.init_image(id, handle, false, data_init);
            resource.post_error(
                meridian_canvas_manager_v1::Error::HandleInUse,
                format!("image {handle} exists"),
            );
            return;
        }
        let image = match picture(state, buffer, encoding) {
            Ok(Some(image)) => Ok(image),
            Ok(None) => {
                self.init_image(id, handle, false, data_init);
                resource.post_error(
                    meridian_canvas_manager_v1::Error::InvalidBuffer,
                    "the buffer cannot be read as a picture",
                );
                return;
            }
            Err(error) => Err(error),
        };
        let object = self.init_image(id, handle, image.is_ok(), data_init);
        match image {
            Ok(image) => {
                self.0.get().borrow_mut().set_image(handle, image);
            }
            Err(error) => object.failed(error.to_string()),
        }
    }

    fn picture_output(
        &self,
        state: &mut State,
        object: MeridianCanvasImageV1,
        handle: u32,
        output: &WlOutput,
        cursor: bool,
    ) {
        let Some(output) = Output::from_resource(output)
            .filter(|output| state.lit(output) && state.backend.showing())
        else {
            if let Some(data) = object.data::<ImageObject>() {
                data.owned.store(false, Ordering::Release);
            }
            object.failed("the output shows nothing".to_owned());
            return;
        };
        self.0.get().borrow_mut().capture(handle);
        let resources = Arc::clone(&self.0);
        let made = Box::new(move |made: Result<Texture, &'static str>| {
            let mut kept = resources.get().borrow_mut();
            if !kept.captured(handle) || !object.is_alive() {
                return;
            }
            match made {
                Ok(texture) => {
                    let (width, height) = texture.size();
                    kept.set_image(
                        handle,
                        Image {
                            texture,
                            held: None,
                            content: None,
                        },
                    );
                    object.ready(width, height);
                }
                Err(why) => {
                    if let Some(data) = object.data::<ImageObject>() {
                        data.owned.store(false, Ordering::Release);
                    }
                    object.failed(why.to_owned());
                }
            }
        });
        state.capture_output(
            &output,
            Capture {
                cursor,
                as_shown: false,
                into: CaptureInto::Texture(made),
            },
        );
    }

    /// Gives font `handle` the face asked for: at once when it is open,
    /// once read otherwise, or tells why it cannot be read.
    fn open_font(
        &self,
        state: &mut State,
        object: &MeridianCanvasFontV1,
        handle: u32,
        asked: Asked,
    ) {
        if let Some(face) = state.runtime.fonts.open(&asked) {
            self.0.get().borrow_mut().set_font(handle, face);
            return;
        }
        self.0.get().borrow_mut().read_font(handle);
        let resources = Arc::clone(&self.0);
        let told = object.clone();
        let read = state.runtime.fonts.read(
            asked,
            Box::new(move |state, opened| {
                if told.is_alive() {
                    let mut kept = resources.get().borrow_mut();
                    match opened {
                        Ok(face) => kept.set_font(handle, face),
                        Err(reason) => {
                            kept.unreadable_font(handle);
                            told.failed(reason.to_string());
                        }
                    }
                }
                // A canvas held for it, the font given up or not, shows now.
                state.show_canvases_drawn();
                state.queue_frame();
            }),
        );
        if let Err(error) = read {
            self.0.get().borrow_mut().unreadable_font(handle);
            object.failed(format!("no thread reads it: {error}"));
        }
    }
}

fn picture(
    state: &mut State,
    buffer: &WlBuffer,
    encoding: meridian_vulkan::Encoding,
) -> Result<Option<Image>, VulkanError> {
    let renderer = &mut state.backend.gpu_mut().renderer;
    if let Some(dmabuf) = crate::dmabuf::dmabuf_of(buffer) {
        let texture = match dmabuf.take_imported().filter(|texture| {
            encoding == meridian_vulkan::Encoding::default() && texture.on(renderer.device())
        }) {
            Some(texture) => texture,
            None => crate::renderer::import_encoded(renderer, dmabuf, false, encoding)?,
        };
        let held = scene::Held::new(scene::ClientBuffer::of(
            buffer.clone(),
            dmabuf.clone(),
            encoding,
        ));
        return Ok(Some(Image {
            texture,
            held: Some(held),
            content: None,
        }));
    }
    let Some(texture) = scene::upload(renderer, buffer)? else {
        return Ok(None);
    };
    buffer.release();
    Ok(Some(Image {
        texture,
        held: None,
        content: None,
    }))
}

fn refuse_buffers(_state: &mut State, surface: &WlSurface) {
    with_states(surface, |states| {
        let Some(canvas) = attached::<MeridianCanvasV1>(states) else {
            return;
        };
        let attached = matches!(
            states
                .cached_state
                .get::<SurfaceAttributes>()
                .pending()
                .buffer,
            Some(BufferAssignment::NewBuffer(_))
        );
        if attached {
            canvas.post_error(
                meridian_canvas_v1::Error::BufferAttached,
                "a surface with a canvas was given a buffer",
            );
        }
    });
}

#[derive(Debug)]
struct Object(Weak<WlSurface>);

impl Requests<MeridianCanvasV1> for Object {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        resource: &MeridianCanvasV1,
        request: meridian_canvas_v1::Request,
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        let Ok(surface) = self.0.upgrade() else {
            if let meridian_canvas_v1::Request::Copy { id, .. } = request {
                data_init.init(id, CopyObject);
            }
            return;
        };
        match request {
            meridian_canvas_v1::Request::Copy {
                id,
                buffer,
                x,
                y,
                scale,
            } => {
                copy_surface(
                    state,
                    resource,
                    &surface,
                    (id, &buffer),
                    (x, y, scale),
                    data_init,
                );
            }
            meridian_canvas_v1::Request::Edit { edits } => {
                queue_edit_bytes(resource, &surface, edits);
            }
            meridian_canvas_v1::Request::Round { radius } => {
                pending(&surface, |pending| pending.0.push(Step::Round(radius)));
            }
            meridian_canvas_v1::Request::Gauge {
                x,
                y,
                width,
                height,
            } => {
                let rect = positive_rect(x, y, width, height);
                pending(&surface, |pending| pending.0.push(Step::Gauge(rect)));
            }
            meridian_canvas_v1::Request::Tint {
                x,
                y,
                width,
                height,
            } => {
                let rect = positive_rect(x, y, width, height);
                pending(&surface, |pending| pending.0.push(Step::Tint(rect)));
            }
            meridian_canvas_v1::Request::DamageImage {
                slot,
                x,
                y,
                width,
                height,
            } => {
                if width > 0 && height > 0 {
                    let rect = Rectangle::new((x, y).into(), (width, height).into());
                    pending(&surface, |pending| {
                        pending.0.push(Step::Damage { slot, rect });
                    });
                }
            }
            meridian_canvas_v1::Request::PresentImage {
                slot,
                source,
                acquire_timeline,
                acquire_point_hi,
                acquire_point_lo,
                release_timeline,
                release_point_hi,
                release_point_lo,
            } => {
                let acquire = sync_point(acquire_timeline, acquire_point_hi, acquire_point_lo);
                let release = sync_point(release_timeline, release_point_hi, release_point_lo);
                present_image(&surface, slot, source, acquire, release);
            }
            meridian_canvas_v1::Request::TextLoupe { x, y, height } => {
                state.set_text_loupe(&surface, x, y, height);
            }
            meridian_canvas_v1::Request::AckOcclusion { handled } => {
                state.keyboard_occlusion_acked(&surface, handled != 0);
            }
            meridian_canvas_v1::Request::UploadImageSlot { slot, buffer } => {
                queue_upload_image_slot(resource, &surface, slot, buffer);
            }
            _ => {}
        }
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, _resource: &MeridianCanvasV1) {
        if let Ok(surface) = self.0.upgrade() {
            state.clear_text_loupe_for(&surface);
            pending(&surface, |pending| pending.0.push(Step::End));
        }
    }
}

fn queue_edit_bytes(resource: &MeridianCanvasV1, surface: &WlSurface, edits: Vec<u8>) {
    let mut too_large = false;
    pending(surface, |pending| {
        too_large = pending.bytes().saturating_add(edits.len()) > limits::EDIT_BYTES;
        if !too_large {
            pending.push(edits);
        }
    });
    if too_large {
        resource.post_error(
            meridian_canvas_v1::Error::TooLarge,
            format!(
                "a commit's edits are longer than {} bytes",
                limits::EDIT_BYTES
            ),
        );
    }
}

fn queue_upload_image_slot(
    resource: &MeridianCanvasV1,
    surface: &WlSurface,
    slot: u32,
    buffer: WlBuffer,
) {
    if crate::shm::buffer_of(&buffer).is_none() {
        resource.post_error(
            meridian_canvas_v1::Error::InvalidBuffer,
            "upload_image_slot requires a shared-memory buffer",
        );
        return;
    }
    pending(surface, |pending| {
        pending.0.push(Step::UploadSlot {
            slot,
            buffer: PendingUploadBuffer::new(buffer),
        });
    });
}

fn positive_rect(x: f64, y: f64, width: f64, height: f64) -> Option<Rectangle<f64, Logical>> {
    (width > 0.0 && height > 0.0).then(|| Rectangle::new((x, y).into(), (width, height).into()))
}

fn copy_surface(
    state: &mut State,
    resource: &MeridianCanvasV1,
    surface: &WlSurface,
    (id, buffer): (New<MeridianCanvasCopyV1>, &WlBuffer),
    (x, y, scale): (i32, i32, u32),
    data_init: &mut DataInit<'_, State>,
) {
    let copy = data_init.init(id, CopyObject);
    if scale == 0 {
        resource.post_error(meridian_canvas_v1::Error::InvalidScale, "a scale of 0");
        return;
    }
    let size = crate::shm::buffer_of(buffer)
        .map(crate::shm::ShmBuffer::size)
        .or_else(|| crate::dmabuf::dmabuf_of(buffer).map(crate::dmabuf::Dmabuf::size));
    let Some(size) = size.filter(|size| size.w > 0 && size.h > 0) else {
        resource.post_error(
            meridian_canvas_v1::Error::InvalidBuffer,
            "the buffer is neither in shared memory nor on the GPU",
        );
        return;
    };
    let size = Size::<i32, Physical>::from((size.w, size.h));
    state.copy_canvas(surface, &copy, buffer, Point::from((x, y)), scale, size);
}

fn sync_point(timeline: Option<MeridianCanvasTimelineV1>, hi: u32, lo: u32) -> Option<SyncPoint> {
    let timeline =
        timeline.and_then(|t| t.data::<TimelineObject>().and_then(|obj| obj.0.clone()))?;
    Some(SyncPoint::new(
        timeline,
        (u64::from(hi) << 32) | u64::from(lo),
    ))
}

fn present_image(
    surface: &WlSurface,
    slot: u32,
    source: u32,
    acquire: Option<SyncPoint>,
    mut release: Option<SyncPoint>,
) {
    if let (Some(acq), Some(rel)) = (&acquire, &release)
        && acq.conflicts_with(rel)
    {
        tracing::warn!("canvas slot release point is not later than acquire point");
        release = None;
    }
    let release = release.map(Release::new);
    pending(surface, |pending| {
        pending.0.push(Step::Present {
            slot,
            source,
            acquire,
            release,
        });
    });
}

#[derive(Debug)]
struct CopyObject;

impl Requests<MeridianCanvasCopyV1> for CopyObject {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        _resource: &MeridianCanvasCopyV1,
        _request: meridian_canvas_copy_v1::Request,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
    }
}

impl State {
    fn copy_canvas(
        &mut self,
        surface: &WlSurface,
        copy: &MeridianCanvasCopyV1,
        buffer: &WlBuffer,
        at: Point<i32, Physical>,
        scale: u32,
        size: Size<i32, Physical>,
    ) {
        let now = Instant::now();
        let gpu = self.backend.gpu_mut();
        let spot = crate::render::canvas::Spot {
            origin: Point::from((-f64::from(at.x), -f64::from(at.y))),
            scale: Scale::from(f64::from(scale) / 120.0),
            alpha: 1.0,
        };
        let painting = crate::render::canvas::Painting {
            now,
            target: &crate::render::target::Target::SDR,
            area: Some(Rectangle::from_size(size)),
            glyphs: &gpu.assets.glyphs,
            icons: &gpu.assets.theme_icons,
            raster: &gpu.assets.raster,
            shape: None,
            stretch: Scale::from(1.0),
            stretch_resolution: 1.0,
            display: false,
            defer_glass_corners: false,
        };
        let renderer = &mut gpu.renderer;
        let elements = surface
            .is_alive()
            .then(|| {
                with_states(surface, |states| {
                    with_canvas(states, |canvas| canvas.elements(renderer, spot, painting))
                })
            })
            .flatten();
        let Some(elements) = elements else {
            copy.failed("the surface has no canvas".to_owned());
            return;
        };
        let seen = Seen::new(size, Transform::Normal);
        match gpu.copy(buffer, &seen, elements, [0.0; 4]) {
            Ok(Some(drawn)) => {
                let copy = copy.clone();
                let buffer = buffer.clone();
                crate::capture::finish_copy(drawn.end, buffer, &self.loop_handle, move |result| {
                    if copy.is_alive() {
                        match result {
                            Ok(()) => copy.done(),
                            Err(why) => copy.failed(why.to_owned()),
                        }
                    }
                });
            }
            // Nothing drawn over a buffer left clear.
            Ok(None) => copy.done(),
            Err(why) => copy.failed(why.to_owned()),
        }
    }
}

#[derive(Debug)]
pub(super) struct FontObject {
    pub(super) handle: u32,
    pub(super) resources: Arc<Shared>,
    pub(super) owned: bool,
}

impl FontObject {
    pub(super) fn release(&self) {
        if self.owned {
            self.resources.get().borrow_mut().remove_font(self.handle);
        }
    }
}

impl Requests<MeridianCanvasFontV1> for FontObject {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        _resource: &MeridianCanvasFontV1,
        _request: meridian_canvas_font_v1::Request,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
    }

    fn destroyed(&self, _state: &mut State, _client: ClientId, _resource: &MeridianCanvasFontV1) {
        self.release();
    }
}

#[derive(Debug)]
pub(super) struct ImageObject {
    pub(super) handle: u32,
    pub(super) resources: Arc<Shared>,
    pub(super) owned: AtomicBool,
}

impl ImageObject {
    pub(super) fn release(&self) {
        if self.owned.load(Ordering::Acquire) {
            self.resources.get().borrow_mut().remove_image(self.handle);
        }
    }
}

impl Requests<MeridianCanvasImageV1> for ImageObject {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        _resource: &MeridianCanvasImageV1,
        _request: meridian_canvas_image_v1::Request,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
    }

    fn destroyed(&self, _state: &mut State, _client: ClientId, _resource: &MeridianCanvasImageV1) {
        self.release();
    }
}

#[derive(Debug)]
struct TimelineObject(Option<Arc<Syncobj>>);

impl Requests<MeridianCanvasTimelineV1> for TimelineObject {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        _resource: &MeridianCanvasTimelineV1,
        _request: meridian_canvas_timeline_v1::Request,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
    }
}

#[derive(Default)]
struct SlotWaits(Vec<Wakeup>);

fn wait_for_slots(state: &mut State, surface: &WlSurface) {
    let Some(client) = surface.client() else {
        return;
    };
    let acquires: Vec<SyncPoint> = with_states(surface, |states| {
        states
            .cached_state
            .get::<Edits>()
            .pending()
            .0
            .iter()
            .filter_map(|step| match step {
                Step::Present {
                    acquire: Some(point),
                    ..
                } => Some(point.clone()),
                _ => None,
            })
            .collect()
    });
    for acquire in acquires {
        if acquire.is_signalled() {
            continue;
        }
        let Ok(signalled) = acquire.wait() else {
            continue;
        };
        let wakeup = signalled.wakeup();
        let drawn_after = DrawnAfter::of(surface);
        let blocker = signalled.slot_blocker();
        if state.block_until(surface, client.clone(), signalled, blocker, drawn_after) {
            with_states(surface, |states| {
                let waits = &mut states
                    .data_map
                    .get_or_insert(Mutex::<SlotWaits>::default)
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .0;
                waits.retain(Wakeup::is_waiting);
                waits.push(wakeup);
            });
        }
    }
}

fn end_slot_waits(_state: &mut State, surface: &WlSurface) {
    with_states(surface, |states| {
        if let Some(waits) = states.data_map.get::<Mutex<SlotWaits>>() {
            for wakeup in waits
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0
                .drain(..)
            {
                wakeup.wake();
            }
        }
    });
}
