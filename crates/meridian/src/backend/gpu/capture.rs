mod targets;

use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::Instant,
};

use meridian_kms::drm::buffer::DrmFourcc;
use meridian_vulkan::{Ended, Readback, Region, Renderer, Texture, VulkanError};
use wayland_server::protocol::wl_buffer::WlBuffer;

pub(super) use self::targets::CaptureTargets;
#[cfg(test)]
pub(super) use self::targets::{
    CAPTURE_TARGET_IDLE, MAX_CAPTURE_TARGET_BYTES, MAX_CAPTURE_TARGETS,
};
use super::{Gpu, warn_gpu};
use crate::{
    dmabuf::dmabuf_of,
    geometry::{Physical, Point, Rectangle, Size, Transform},
    outputs::Output,
    render::{self, OutputElement, Painted, target::Target},
    renderer,
    scene::{self, Tracker},
    shell::output_area,
    state::Shell,
};

/// A picture of an output waiting for its next frame.
pub struct Capture {
    /// Whether the cursor is drawn into it.
    pub cursor: bool,
    /// Read back for Meridian's own use, as the display shows it: upright
    /// however the output is turned, and with nothing black that captures
    /// for clients show black.
    pub as_shown: bool,
    pub into: CaptureInto,
}

pub enum CaptureInto {
    /// This region of the output, in its pixels as the capture has them
    /// turned, read back asynchronously in `fourcc` and handed to `done`, or
    /// why there is none.
    Memory {
        region: Rectangle<i32, Physical>,
        fourcc: DrmFourcc,
        done: Box<dyn FnOnce(Result<Readback, &'static str>)>,
    },
    /// The whole output, drawn into a client's buffer.
    Buffer(BufferCopy),
    /// The whole output upright, drawn into a texture of its own handed to
    /// `done`, or why there is none.
    Texture(Box<dyn FnOnce(Result<Texture, &'static str>)>),
}

impl Capture {
    /// Tells whoever waits for the picture why there is none.
    pub fn fail(self, why: &'static str) {
        match self.into {
            CaptureInto::Memory { done, .. } => done(Err(why)),
            CaptureInto::Buffer(copy) => (copy.done)(Err(why)),
            CaptureInto::Texture(done) => done(Err(why)),
        }
    }
}

/// A client's buffer drawn into on the GPU, and what the client was handed
/// before, to tell what changed since.
pub struct BufferCopy {
    pub buffer: WlBuffer,
    pub seen: Rc<Seen>,
    pub done: CopyDone,
}

/// Texture-free fingerprint of a cursor element so outputs and window captures
/// detect cursor position or image changes without holding GPU textures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CursorPart {
    id: scene::Id,
    geometry: Rectangle<i32, Physical>,
    content: Option<u64>,
    alpha: u32,
    clip: Option<Rectangle<i32, Physical>>,
}

pub(crate) fn cursor_parts(elements: &[OutputElement]) -> Vec<CursorPart> {
    elements
        .iter()
        .map(|element| CursorPart {
            id: element.id,
            geometry: element.geometry,
            content: element.content_count(),
            alpha: element.alpha.to_bits(),
            clip: element.clip,
        })
        .collect()
}

/// What a client capturing something was handed so far, and how its
/// buffers show it: what is drawn `size` large in its pixels, turned by
/// `transform` into the buffer.
#[derive(Debug)]
pub struct Seen {
    pub tracker: RefCell<Tracker<Texture>>,
    pub size: Size<i32, Physical>,
    pub transform: Transform,
    /// The output's frame it was last handed, by number.
    pub frame: Cell<Option<u64>>,
    /// The output's cursor serial when this capture last drew with the cursor.
    pub cursor_serial: Cell<Option<u64>>,
}

impl Seen {
    pub fn new(size: Size<i32, Physical>, transform: Transform) -> Self {
        Self {
            tracker: RefCell::new(Tracker::default()),
            size,
            transform,
            frame: Cell::new(None),
            cursor_serial: Cell::new(None),
        }
    }
}

/// The frames a capture can fall behind by and still be told only what
/// changed since.
const KEPT_FRAMES: usize = 8;

/// What an output showed frame after frame, so that captures are handed
/// the frame it drew without redrawing it.
#[derive(Debug, Default)]
pub struct Frames {
    newest: Option<u64>,
    drawn: Option<DrawnFrame>,
    changes: VecDeque<(u64, Changed)>,
    view: Option<[u64; 3]>,
    cursor: Vec<CursorPart>,
    cursor_serial: u64,
}

type Changed = Option<Vec<Rectangle<i32, Physical>>>;

#[derive(Debug)]
struct DrawnFrame {
    number: u64,
    image: Texture,
    shown: Instant,
    cursor: Option<bool>,
    cursor_serial: u64,
    transform: Transform,
}

impl Frames {
    /// A number no frame of any output had.
    pub fn number() -> u64 {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        NEXT.fetch_add(1, Ordering::Relaxed)
    }

    /// The output's current cursor serial, bumped whenever cursor position
    /// or image changes.
    pub fn cursor_serial(&self) -> u64 {
        self.cursor_serial
    }

    /// Extracts cursor fingerprints for `painted` without mutating `self`.
    pub(crate) fn cursor_parts_of(painted: &Painted) -> Vec<CursorPart> {
        let start = painted.cursor.start.min(painted.elements.len());
        let end = painted.cursor.end.min(painted.elements.len());
        cursor_parts(&painted.elements[start..end])
    }

    /// Whether `parts` differ from the last committed cursor fingerprint.
    pub(crate) fn cursor_differs(&self, parts: &[CursorPart]) -> bool {
        self.cursor != parts
    }

    /// Records extracted cursor fingerprints; returns `true` when the cursor
    /// position, image, or visibility changed.
    pub(crate) fn note_cursor_parts(&mut self, parts: Vec<CursorPart>) -> bool {
        static NEXT_CURSOR: AtomicU64 = AtomicU64::new(1);
        if self.cursor == parts {
            return false;
        }
        self.cursor = parts;
        self.cursor_serial = NEXT_CURSOR.fetch_add(1, Ordering::Relaxed);
        true
    }

    /// Records the cursor elements painted for this frame; returns `true` when
    /// the cursor position, image, or visibility changed.
    #[cfg(test)]
    pub fn note_cursor(&mut self, painted: &Painted) -> bool {
        self.note_cursor_parts(Self::cursor_parts_of(painted))
    }

    /// Takes in a frame drawn whole into `image`, to be shown at `shown`,
    /// turned by `transform`, that changed `changed` of the output, or all
    /// of it.
    pub fn drawn(
        &mut self,
        image: &Texture,
        shown: Instant,
        changed: Option<&[Rectangle<i32, Physical>]>,
        cursor: Option<bool>,
        transform: Transform,
    ) {
        let number = self.shown(changed);
        let cursor_serial = self.cursor_serial;
        self.drawn = image.drawable_from().then(|| DrawnFrame {
            number,
            image: image.clone(),
            shown,
            cursor,
            cursor_serial,
            transform,
        });
    }

    /// Takes in a frame not drawn whole into one of the output's images,
    /// as a client's buffer shown as it is, changing `changed` or all of
    /// the output; the number it was given.
    pub fn shown(&mut self, changed: Option<&[Rectangle<i32, Physical>]>) -> u64 {
        let number = Self::number();
        self.newest = Some(number);
        self.drawn = None;
        self.changes
            .push_front((number, changed.map(<[_]>::to_vec)));
        self.changes.truncate(KEPT_FRAMES);
        number
    }

    /// The number of the frame it shows.
    pub fn newest(&self) -> Option<u64> {
        self.newest
    }

    pub fn set_view(&mut self, view: Option<scene::View>) {
        self.view = view.map(scene::View::bits);
    }

    pub fn matches_view(&self, view: Option<scene::View>) -> bool {
        self.view == view.map(scene::View::bits)
    }

    /// Forgets every frame, as for an image that failed to draw.
    pub fn forget(&mut self) {
        *self = Self::default();
    }

    fn changed_since(&self, since: u64) -> Changed {
        let at = self
            .changes
            .iter()
            .position(|(number, _)| *number == since)?;
        self.changes
            .iter()
            .take(at)
            .try_fold(Vec::new(), |mut all, (_, changed)| {
                all.extend_from_slice(changed.as_deref()?);
                Some(all)
            })
    }
}

/// Hears what was drawn, or nothing when nothing changed and the buffer was
/// left alone.
pub type CopyDone = Box<dyn FnOnce(Result<Option<Drawn>, &'static str>)>;

/// How a copy into a client's buffer completes on the GPU.
pub enum CopyEnd {
    /// GPU commands drew directly into a client's dmabuf; the buffer is ready
    /// once the run ends.
    Dmabuf(Ended),
    /// GPU commands copied pixels into a mapped staging buffer; once ready,
    /// its stored bytes are written directly into the client's `wl_shm` buffer.
    Shm(Readback),
}

/// What changed since the last copy, in the capture's physical pixels;
/// how the GPU copy completes; and when what it shows is shown.
pub struct Drawn {
    pub damage: Vec<Rectangle<i32, Physical>>,
    pub end: CopyEnd,
    pub shown: Instant,
}

/// Region, pixel format, orientation, and viewport for [`Gpu::output_readback`].
#[derive(Debug, Clone, Copy)]
pub struct ReadbackRequest {
    pub region: Rectangle<i32, Physical>,
    pub fourcc: DrmFourcc,
    pub upright: bool,
    pub view: Option<scene::View>,
}

struct HandOutContext<'a> {
    output: &'a Output,
    target: &'a Target,
    shell: &'a mut Shell,
    now: Instant,
    painted: &'a Painted,
}

impl Gpu {
    pub(super) fn capture_target(
        &mut self,
        fourcc: DrmFourcc,
        size: (i32, i32),
    ) -> Result<Texture, VulkanError> {
        self.capture_targets
            .get_or_create(&mut self.renderer, fourcc, size, Instant::now())
    }

    /// Draws `elements` over `clear` into a client's buffer, when anything
    /// changed since `seen` last saw them: a GPU buffer is drawn into
    /// directly, shared memory is drawn into a cached native-format target and
    /// read back asynchronously.
    pub fn copy(
        &mut self,
        buffer: &WlBuffer,
        seen: &Seen,
        elements: Vec<OutputElement>,
        clear: [f32; 4],
    ) -> Result<Option<Drawn>, &'static str> {
        self.copy_view(buffer, seen, elements, clear, None)
    }

    pub fn copy_view(
        &mut self,
        buffer: &WlBuffer,
        seen: &Seen,
        elements: Vec<OutputElement>,
        clear: [f32; 4],
        view: Option<scene::View>,
    ) -> Result<Option<Drawn>, &'static str> {
        let damage = seen
            .tracker
            .borrow_mut()
            .frame_view(elements.clone(), seen.size, 1, clear, view)
            .damage;
        if damage.is_empty() {
            return Ok(None);
        }
        let end = self.draw_whole(buffer, seen, elements, clear, view)?;
        Ok(Some(Drawn {
            damage,
            end,
            shown: Instant::now(),
        }))
    }

    fn draw_whole(
        &mut self,
        buffer: &WlBuffer,
        seen: &Seen,
        elements: Vec<OutputElement>,
        clear: [f32; 4],
        view: Option<scene::View>,
    ) -> Result<CopyEnd, &'static str> {
        if let Some(dmabuf) = dmabuf_of(buffer) {
            let target = self
                .target(&dmabuf.clone())
                .map_err(|_| "the buffer cannot be drawn into")?;
            let end = scene::draw_into_view(
                &mut self.renderer,
                &target,
                elements,
                seen.size,
                seen.transform,
                clear,
                view,
            )
            .map_err(|_| "the frame could not be drawn")?;
            return Ok(CopyEnd::Dmabuf(end));
        }
        let Some(shm) = crate::shm::buffer_of(buffer) else {
            return Err("the buffer cannot be drawn into");
        };
        let fourcc = shm_target_fourcc(shm.fourcc()).ok_or("the buffer format is not supported")?;
        let buffer_size = seen.transform.transform_size(seen.size);
        let texture = self
            .capture_target(fourcc, (buffer_size.w, buffer_size.h))
            .map_err(|_| "no memory to draw the frame in")?;
        record_into_view(
            &mut self.renderer,
            &texture,
            elements,
            seen.size,
            seen.transform,
            clear,
            view,
        )
        .map_err(|_| "the frame could not be drawn")?;
        let readback = self
            .renderer
            .read(
                &texture,
                Region {
                    x: 0,
                    y: 0,
                    width: buffer_size.w.max(0).cast_unsigned(),
                    height: buffer_size.h.max(0).cast_unsigned(),
                },
            )
            .map_err(|_| "the frame could not be read back")?;
        Ok(CopyEnd::Shm(readback))
    }

    /// Hands the pictures of an output waiting in `captures` the frame it
    /// drew last, copied, where that frame shows what they ask for: not
    /// for Meridian's own use, in `target`'s colors, with the cursor
    /// only if they want it, and nothing `blacked` out. Those handed that
    /// frame already hear there is nothing new. Leaves those that have to
    /// be drawn.
    pub fn hand_out_drawn(
        &mut self,
        captures: &mut Vec<Capture>,
        frames: &Frames,
        target: &Target,
        blacked: bool,
    ) {
        let Some(newest) = frames.newest else {
            return;
        };
        let mut left = Vec::new();
        for capture in captures.drain(..) {
            if let Some(remaining) =
                self.try_hand_out_drawn_one(capture, frames, newest, target, blacked)
            {
                left.push(remaining);
            }
        }
        *captures = left;
    }

    fn try_hand_out_drawn_one(
        &mut self,
        capture: Capture,
        frames: &Frames,
        newest: u64,
        target: &Target,
        blacked: bool,
    ) -> Option<Capture> {
        let (cursor, as_shown) = (capture.cursor, capture.as_shown);
        match capture.into {
            CaptureInto::Memory {
                region,
                fourcc,
                done,
            } => {
                let drawn = matching_drawn(frames, newest, target, (cursor, as_shown, blacked))
                    .filter(|drawn| can_read_directly(&drawn.image, fourcc as u32));
                if let Some(drawn) = drawn
                    && let Some(read_region) = region_in_texture(region, drawn.image.size())
                {
                    let result = self
                        .renderer
                        .read(&drawn.image, read_region)
                        .map_err(|_| "the frame could not be read back");
                    done(result);
                    return None;
                }
                Some(Capture {
                    cursor,
                    as_shown,
                    into: CaptureInto::Memory {
                        region,
                        fourcc,
                        done,
                    },
                })
            }
            CaptureInto::Buffer(copy) => self.try_hand_out_drawn_buffer(
                copy,
                frames,
                newest,
                target,
                (cursor, as_shown, blacked),
            ),
            into @ CaptureInto::Texture(_) => Some(Capture {
                cursor,
                as_shown,
                into,
            }),
        }
    }

    fn try_hand_out_drawn_buffer(
        &mut self,
        copy: BufferCopy,
        frames: &Frames,
        newest: u64,
        target: &Target,
        (cursor, as_shown, blacked): (bool, bool, bool),
    ) -> Option<Capture> {
        let cursor_covered = !cursor || copy.seen.cursor_serial.get() == Some(frames.cursor_serial);
        if copy.seen.frame.get() == Some(newest) && cursor_covered {
            (copy.done)(Ok(None));
            return None;
        }
        let drawn =
            matching_drawn(frames, newest, target, (cursor, as_shown, blacked)).filter(|drawn| {
                drawn.transform == copy.seen.transform
                    && image_size(&drawn.image, drawn.transform) == copy.seen.size
            });
        let Some(drawn) = drawn else {
            return Some(Capture {
                cursor,
                as_shown,
                into: CaptureInto::Buffer(copy),
            });
        };
        let whole = Rectangle::from_size(copy.seen.size);
        let damage = copy
            .seen
            .frame
            .get()
            .and_then(|since| frames.changed_since(since))
            .unwrap_or_else(|| vec![whole]);
        // Told what changed by the frames, its elements are not compared with
        // the next it is drawn from.
        *copy.seen.tracker.borrow_mut() = Tracker::default();
        copy.seen.frame.set(Some(drawn.number));
        if cursor {
            copy.seen.cursor_serial.set(Some(drawn.cursor_serial));
        }
        let end = self.copy_drawn_frame(&copy.buffer, &copy.seen, drawn, whole);
        (copy.done)(end.map(|end| {
            Some(Drawn {
                damage,
                end,
                shown: drawn.shown,
            })
        }));
        None
    }

    fn copy_drawn_frame(
        &mut self,
        buffer: &WlBuffer,
        seen: &Seen,
        drawn: &DrawnFrame,
        whole: Rectangle<i32, Physical>,
    ) -> Result<CopyEnd, &'static str> {
        if let Some(shm) = crate::shm::buffer_of(buffer)
            && can_read_directly(&drawn.image, shm.fourcc())
        {
            let (width, height) = drawn.image.size();
            return self
                .renderer
                .read(
                    &drawn.image,
                    Region {
                        x: 0,
                        y: 0,
                        width,
                        height,
                    },
                )
                .map(CopyEnd::Shm)
                .map_err(|_| "the frame could not be read back");
        }
        let mut element = OutputElement::new(
            scene::Id::new(),
            whole,
            scene::Draw::Texture(scene::Sampled {
                transform: drawn.transform,
                ..render::whole(&drawn.image)
            }),
        );
        element.opaque = vec![whole];
        self.draw_whole(buffer, seen, vec![element], [0.0; 4], None)
    }

    /// An output as `elements` draw it, from scratch, into a texture of its
    /// mode's physical size in upright orientation: to be drawn over it as an
    /// element.
    pub fn output_texture(
        &mut self,
        output: &Output,
        target: &Target,
        clear: [f32; 4],
        elements: Vec<OutputElement>,
    ) -> Option<Texture> {
        let scale = output.current_scale();
        let size = output.current_mode().map_or_else(
            || {
                output_area(output)
                    .size
                    .to_f64()
                    .to_physical(scale)
                    .to_i32_round()
            },
            |mode| output.current_transform().transform_size(mode.size),
        );
        // HDR in eight bits would band.
        let fourcc = if *target == Target::SDR {
            DrmFourcc::Abgr8888
        } else {
            DrmFourcc::Abgr16161616f
        };
        let texture = renderer::texture_of(
            &mut self.renderer,
            "output picture",
            fourcc,
            (size.w, size.h),
        )
        .inspect_err(|error| warn_gpu("no texture for a picture of an output", error))
        .ok()?;
        scene::draw_into(
            &mut self.renderer,
            &texture,
            elements,
            size,
            Transform::Normal,
            clear,
        )
        .inspect_err(|error| warn_gpu("could not picture an output", error))
        .ok()?;
        Some(texture)
    }

    /// Renders `request.region` of `output` into a cached target of
    /// `request.fourcc` and submits an asynchronous [`Readback`] without
    /// waiting on the GPU. `request.upright` interprets `region` in upright
    /// output pixels; otherwise `region` is in the output's own buffer
    /// orientation.
    pub fn output_readback(
        &mut self,
        output: &Output,
        clear: [f32; 4],
        elements: Vec<OutputElement>,
        request: ReadbackRequest,
    ) -> Option<Readback> {
        let mode_size = output.current_mode()?.size;
        let output_transform = output.current_transform();
        let shown = output_transform.transform_size(mode_size);
        let (bounds, transform) = if request.upright {
            (shown, Transform::Normal)
        } else {
            (mode_size, output_transform)
        };
        let clipped = request
            .region
            .intersection(Rectangle::from_size(bounds))
            .filter(|rect| !rect.is_empty())?;
        let target_fourcc = shm_target_fourcc(request.fourcc as u32)?;
        let (elements, target_size, scene_size, read_origin) = if request.view.is_none() {
            let upright_region = transform.transform_rect_in(clipped, &bounds);
            let offset = Point::default() - upright_region.loc;
            let elements = if offset == Point::default() {
                elements
            } else {
                elements
                    .into_iter()
                    .map(|element| element.moved(offset))
                    .collect()
            };
            (
                elements,
                (clipped.size.w, clipped.size.h),
                upright_region.size,
                Point::default(),
            )
        } else {
            (elements, (bounds.w, bounds.h), shown, clipped.loc)
        };
        let texture = self.capture_target(target_fourcc, target_size).ok()?;
        record_into_view(
            &mut self.renderer,
            &texture,
            elements,
            scene_size,
            transform,
            clear,
            request.view,
        )
        .ok()?;
        self.renderer
            .read(
                &texture,
                Region {
                    x: read_origin.x.cast_unsigned(),
                    y: read_origin.y.cast_unsigned(),
                    width: clipped.size.w.cast_unsigned(),
                    height: clipped.size.h.cast_unsigned(),
                },
            )
            .ok()
    }

    fn output_picture(
        &mut self,
        output: &Output,
        clear: [f32; 4],
        elements: Vec<OutputElement>,
        upright: bool,
        view: Option<scene::View>,
    ) -> Option<Texture> {
        let transform = output.current_transform();
        let shown = transform.transform_size(output.current_mode()?.size);
        let (size, transform) = if upright {
            (shown, Transform::Normal)
        } else {
            (output.current_mode()?.size, transform)
        };
        let texture =
            renderer::texture(&mut self.renderer, "output picture", (size.w, size.h)).ok()?;
        scene::draw_into_view(
            &mut self.renderer,
            &texture,
            elements,
            shown,
            transform,
            clear,
            view,
        )
        .ok()?;
        Some(texture)
    }

    /// Hands each picture of `output` waiting for a frame what `painted`
    /// shows, or the same without the cursor, as the output's frame
    /// `frame`. Pictures are SDR: of an output drawn in another `target`,
    /// they are drawn again.
    #[expect(
        clippy::too_many_arguments,
        reason = "the output, what it shows and how, and the frame it is"
    )]
    pub fn hand_out(
        &mut self,
        captures: &mut Vec<Capture>,
        output: &Output,
        target: &Target,
        shell: &mut Shell,
        now: Instant,
        painted: &Painted,
        frame: Option<u64>,
    ) {
        self.hand_out_with_cursor_serial(
            captures,
            &mut HandOutContext {
                output,
                target,
                shell,
                now,
                painted,
            },
            frame,
            None,
        );
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the output, what it shows and how, and the frame history"
    )]
    pub fn hand_out_for_frames(
        &mut self,
        captures: &mut Vec<Capture>,
        output: &Output,
        target: &Target,
        shell: &mut Shell,
        now: Instant,
        painted: &Painted,
        frames: &Frames,
    ) {
        self.hand_out_with_cursor_serial(
            captures,
            &mut HandOutContext {
                output,
                target,
                shell,
                now,
                painted,
            },
            frames.newest(),
            Some(frames.cursor_serial()),
        );
    }

    fn hand_out_with_cursor_serial(
        &mut self,
        captures: &mut Vec<Capture>,
        ctx: &mut HandOutContext<'_>,
        frame: Option<u64>,
        cursor_serial: Option<u64>,
    ) {
        if captures.is_empty() {
            return;
        }
        let primary = ctx.shell.desktop.look.wallpaper.primary;
        let clear = [primary[0], primary[1], primary[2], 1.0];
        let kept_out = ctx
            .shell
            .blacks_out(ctx.output)
            .then(|| ctx.shell.kept_out());
        // With the cursor and without; frosted afresh, so that no glass
        // shows a window blurred that the capture shows black.
        let mut blacked: [Option<Painted>; 2] = [None, None];
        let mut in_sdr: [Option<Painted>; 2] = [None, None];
        let sdr = &Target::SDR;
        if ctx.target == sdr {
            self.sdr_capture_panes.remove(&ctx.output.name());
        }
        if kept_out.is_none() {
            self.blackout_capture_panes.remove(&ctx.output.name());
        }
        for capture in captures.drain(..) {
            let shown = if let Some(kept_out) = kept_out.as_ref().filter(|_| !capture.as_shown) {
                blacked[usize::from(capture.cursor)].get_or_insert_with(|| {
                    let cursor = capture.cursor;
                    self.with_blackout_capture_panes(ctx.output, ctx.now, |gpu, panes| {
                        gpu.elements_of(
                            ctx.output,
                            sdr,
                            ctx.shell,
                            ctx.now,
                            (cursor, true),
                            Some(kept_out),
                            panes,
                        )
                    })
                })
            } else if ctx.target != sdr {
                in_sdr[usize::from(capture.cursor)].get_or_insert_with(|| {
                    self.with_sdr_capture_panes(ctx.output, ctx.now, |gpu, panes| {
                        gpu.output_elements(
                            ctx.output,
                            sdr,
                            ctx.shell,
                            ctx.now,
                            capture.cursor,
                            panes,
                        )
                    })
                })
            } else {
                ctx.painted
            };
            let elements = if capture.cursor {
                shown.elements.clone()
            } else {
                shown.without_cursor()
            };
            let view = ctx.shell.loupe_view(ctx.output, ctx.now);
            self.deliver_capture(
                capture,
                ctx.output,
                clear,
                elements,
                (ctx.now, view, frame, cursor_serial),
            );
        }
    }

    fn deliver_capture(
        &mut self,
        capture: Capture,
        output: &Output,
        clear: [f32; 4],
        elements: Vec<OutputElement>,
        (now, view, frame, cursor_serial): (Instant, Option<scene::View>, Option<u64>, Option<u64>),
    ) {
        match capture.into {
            CaptureInto::Memory {
                region,
                fourcc,
                done,
            } => done(
                self.output_readback(
                    output,
                    clear,
                    elements,
                    ReadbackRequest {
                        region,
                        fourcc,
                        upright: capture.as_shown,
                        view,
                    },
                )
                .ok_or("the frame could not be read back"),
            ),
            CaptureInto::Texture(done) => done(
                self.output_picture(output, clear, elements, true, view)
                    .ok_or("the output could not be pictured"),
            ),
            CaptureInto::Buffer(copy) => {
                copy.seen.frame.set(frame);
                if capture.cursor {
                    copy.seen.cursor_serial.set(cursor_serial);
                }
                // Drawn as the output shows it at `now`.
                let drawn = self
                    .copy_view(&copy.buffer, &copy.seen, elements, clear, view)
                    .map(|drawn| {
                        drawn.map(|drawn| Drawn {
                            shown: now,
                            ..drawn
                        })
                    });
                (copy.done)(drawn);
            }
        }
    }
}

/// Whether pictures are taken of `output` frame after frame, as
/// `captured` lists, and with the cursor.
pub fn captured_on(captured: &[(Output, bool)], output: &Output) -> Option<bool> {
    captured
        .iter()
        .filter(|(captured, _)| captured == output)
        .map(|&(_, cursor)| cursor)
        .reduce(|any, cursor| any || cursor)
}

fn matching_drawn<'a>(
    frames: &'a Frames,
    newest: u64,
    target: &Target,
    (cursor, as_shown, blacked): (bool, bool, bool),
) -> Option<&'a DrawnFrame> {
    frames.drawn.as_ref().filter(|drawn| {
        drawn.number == newest
            && !as_shown
            && !blacked
            && *target == Target::SDR
            && drawn.cursor.is_none_or(|drawn| drawn == cursor)
            && (!cursor || drawn.cursor_serial == frames.cursor_serial)
    })
}

fn image_size(image: &Texture, transform: Transform) -> Size<i32, Physical> {
    let (width, height) = image.size();
    transform.transform_size(Size::from((width.cast_signed(), height.cast_signed())))
}

fn shm_target_fourcc(fourcc: u32) -> Option<DrmFourcc> {
    match DrmFourcc::try_from(fourcc).ok()? {
        DrmFourcc::Argb8888 | DrmFourcc::Xrgb8888 => Some(DrmFourcc::Argb8888),
        DrmFourcc::Abgr8888 | DrmFourcc::Xbgr8888 => Some(DrmFourcc::Abgr8888),
        _ => None,
    }
}

pub(crate) fn can_read_directly(texture: &Texture, shm_fourcc: u32) -> bool {
    if !texture.readable() || texture.y_inverted() || shm_target_fourcc(shm_fourcc).is_none() {
        return false;
    }
    let src = texture.format().fourcc;
    src == shm_fourcc
        || matches!(
            (DrmFourcc::try_from(src), DrmFourcc::try_from(shm_fourcc)),
            (Ok(DrmFourcc::Argb8888), Ok(DrmFourcc::Xrgb8888))
                | (Ok(DrmFourcc::Abgr8888), Ok(DrmFourcc::Xbgr8888))
        )
}

fn region_in_texture(
    region: Rectangle<i32, Physical>,
    (width, height): (u32, u32),
) -> Option<Region> {
    let bounds = Rectangle::from_size(Size::from((width.cast_signed(), height.cast_signed())));
    let clipped = region
        .intersection(bounds)
        .filter(|rect| !rect.is_empty())?;
    Some(Region {
        x: clipped.loc.x.cast_unsigned(),
        y: clipped.loc.y.cast_unsigned(),
        width: clipped.size.w.cast_unsigned(),
        height: clipped.size.h.cast_unsigned(),
    })
}

fn record_into_view(
    renderer: &mut Renderer,
    target: &Texture,
    elements: Vec<OutputElement>,
    size: Size<i32, Physical>,
    transform: Transform,
    clear: [f32; 4],
    view: Option<scene::View>,
) -> Result<(), VulkanError> {
    let mut tracker = Tracker::default();
    let drawn = tracker.frame_view(elements, size, 0, clear, view);
    let mut frame = renderer.frame(target, target.size())?;
    scene::draw_view(&mut frame, &drawn, size, transform, clear, view)?;
    frame.record()
}
