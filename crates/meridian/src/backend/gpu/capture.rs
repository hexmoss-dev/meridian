use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::Instant,
};

use meridian_kms::drm::buffer::DrmFourcc;
use meridian_vulkan::{Ended, Texture};
use wayland_server::protocol::wl_buffer::WlBuffer;

use super::{Gpu, warn_gpu};
use crate::{
    capture::write_into,
    control::Image,
    dmabuf::dmabuf_of,
    geometry::{Physical, Rectangle, Size, Transform},
    outputs::Output,
    render::{self, OutputElement, Painted, glass::Panes, target::Target},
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
    /// turned, read back into memory and handed to `done`, or why there is
    /// none.
    Memory {
        region: Rectangle<i32, Physical>,
        done: Box<dyn FnOnce(Result<Image, &'static str>)>,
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

    /// Records the cursor elements painted for this frame; returns `true` when
    /// the cursor position, image, or visibility changed.
    pub fn note_cursor(&mut self, painted: &Painted) -> bool {
        static NEXT_CURSOR: AtomicU64 = AtomicU64::new(1);
        let start = painted.cursor.start.min(painted.elements.len());
        let end = painted.cursor.end.min(painted.elements.len());
        let parts = cursor_parts(&painted.elements[start..end]);
        if self.cursor == parts {
            return false;
        }
        self.cursor = parts;
        self.cursor_serial = NEXT_CURSOR.fetch_add(1, Ordering::Relaxed);
        true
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

/// What changed since the last copy, in the capture's physical pixels;
/// the run that draws it, none when it is drawn already; and when what it
/// shows is shown.
pub struct Drawn {
    pub damage: Vec<Rectangle<i32, Physical>>,
    pub end: Option<Ended>,
    pub shown: Instant,
}

impl Gpu {
    /// Draws `elements` over `clear` into a client's buffer, when anything
    /// changed since `seen` last saw them: a GPU buffer is drawn into
    /// directly, shared memory is drawn and read back.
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
    ) -> Result<Option<Ended>, &'static str> {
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
            return Ok(Some(end));
        }
        let buffer_size = seen.transform.transform_size(seen.size);
        let texture = renderer::texture(
            &mut self.renderer,
            "frame for a client buffer",
            (buffer_size.w, buffer_size.h),
        )
        .map_err(|_| "no memory to draw the frame in")?;
        scene::draw_into_view(
            &mut self.renderer,
            &texture,
            elements,
            seen.size,
            seen.transform,
            clear,
            view,
        )
        .map_err(|_| "the frame could not be drawn")?;
        let image = renderer::read(
            &mut self.renderer,
            &texture,
            Rectangle::from_size(buffer_size),
        )
        .map_err(|_| "the frame could not be read back")?;
        if !write_into(buffer, &image) {
            return Err("the buffer is too small for the frame");
        }
        Ok(None)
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
            let (cursor, as_shown) = (capture.cursor, capture.as_shown);
            let copy = match capture.into {
                CaptureInto::Buffer(copy) => copy,
                into => {
                    left.push(Capture {
                        cursor,
                        as_shown,
                        into,
                    });
                    continue;
                }
            };
            let cursor_covered =
                !cursor || copy.seen.cursor_serial.get() == Some(frames.cursor_serial);
            if copy.seen.frame.get() == Some(newest) && cursor_covered {
                (copy.done)(Ok(None));
                continue;
            }
            let drawn = frames.drawn.as_ref().filter(|drawn| {
                drawn.number == newest
                    && !as_shown
                    && !blacked
                    && *target == Target::SDR
                    && drawn.cursor.is_none_or(|drawn| drawn == cursor)
                    && (!cursor || drawn.cursor_serial == frames.cursor_serial)
                    && drawn.transform == copy.seen.transform
                    && image_size(&drawn.image, drawn.transform) == copy.seen.size
            });
            let Some(drawn) = drawn else {
                left.push(Capture {
                    cursor,
                    as_shown,
                    into: CaptureInto::Buffer(copy),
                });
                continue;
            };
            let whole = Rectangle::from_size(copy.seen.size);
            let damage = copy
                .seen
                .frame
                .get()
                .and_then(|since| frames.changed_since(since))
                .unwrap_or_else(|| vec![whole]);
            let mut element = OutputElement::new(
                scene::Id::new(),
                whole,
                scene::Draw::Texture(scene::Sampled {
                    transform: drawn.transform,
                    ..render::whole(&drawn.image)
                }),
            );
            element.opaque = vec![whole];
            // Told what changed by the frames, its elements are not
            // compared with the next it is drawn from.
            *copy.seen.tracker.borrow_mut() = Tracker::default();
            copy.seen.frame.set(Some(drawn.number));
            if cursor {
                copy.seen.cursor_serial.set(Some(drawn.cursor_serial));
            }
            let end = self.draw_whole(&copy.buffer, &copy.seen, vec![element], [0.0; 4], None);
            (copy.done)(end.map(|end| {
                Some(Drawn {
                    damage,
                    end,
                    shown: drawn.shown,
                })
            }));
        }
        *captures = left;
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

    /// An output as `elements` draw it, from scratch, into memory, and the
    /// `region` of it read back, `upright` as it shows, or else in the
    /// output's own orientation.
    pub fn output_image(
        &mut self,
        output: &Output,
        clear: [f32; 4],
        elements: Vec<OutputElement>,
        region: Rectangle<i32, Physical>,
        upright: bool,
        view: Option<scene::View>,
    ) -> Option<Image> {
        let texture = self.output_picture(output, clear, elements, upright, view)?;
        renderer::read(&mut self.renderer, &texture, region).ok()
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
            captures, output, target, shell, now, painted, frame, None,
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
            output,
            target,
            shell,
            now,
            painted,
            frames.newest(),
            Some(frames.cursor_serial()),
        );
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the output, what it shows and how, and the frame and cursor serials"
    )]
    fn hand_out_with_cursor_serial(
        &mut self,
        captures: &mut Vec<Capture>,
        output: &Output,
        target: &Target,
        shell: &mut Shell,
        now: Instant,
        painted: &Painted,
        frame: Option<u64>,
        cursor_serial: Option<u64>,
    ) {
        if captures.is_empty() {
            return;
        }
        let primary = shell.desktop.look.wallpaper.primary;
        let clear = [primary[0], primary[1], primary[2], 1.0];
        let kept_out = shell.blacks_out(output).then(|| shell.kept_out());
        // With the cursor and without; frosted afresh, so that no glass
        // shows a window blurred that the capture shows black.
        let mut blacked: [Option<Painted>; 2] = [None, None];
        let mut in_sdr: [Option<Painted>; 2] = [None, None];
        let sdr = &Target::SDR;
        if target == sdr {
            self.sdr_capture_panes.remove(&output.name());
        }
        for capture in captures.drain(..) {
            let shown = if let Some(kept_out) = kept_out.as_ref().filter(|_| !capture.as_shown) {
                blacked[usize::from(capture.cursor)].get_or_insert_with(|| {
                    let panes = &mut Panes::default();
                    let cursor = capture.cursor;
                    self.elements_of(
                        output,
                        sdr,
                        shell,
                        now,
                        (cursor, true),
                        Some(kept_out),
                        panes,
                    )
                })
            } else if target != sdr {
                in_sdr[usize::from(capture.cursor)].get_or_insert_with(|| {
                    self.with_sdr_capture_panes(output, now, |gpu, panes| {
                        gpu.output_elements(output, sdr, shell, now, capture.cursor, panes)
                    })
                })
            } else {
                painted
            };
            let elements = if capture.cursor {
                shown.elements.clone()
            } else {
                shown.without_cursor()
            };
            let view = shell.loupe_view(output, now);
            match capture.into {
                CaptureInto::Memory { region, done } => done(
                    self.output_image(output, clear, elements, region, capture.as_shown, view)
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

fn image_size(image: &Texture, transform: Transform) -> Size<i32, Physical> {
    let (width, height) = image.size();
    transform.transform_size(Size::from((width.cast_signed(), height.cast_signed())))
}
