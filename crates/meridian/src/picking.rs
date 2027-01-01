//! Picking a color or a window off the screen: the pointer shows a
//! crosshair, with a loupe beside it for a color, and reaches no window
//! until a button goes down, and the left button picks the color of the
//! pixel under it, or the window. Any other button, or Escape, gives up.

use std::time::Instant;

use meridian_kms::drm::buffer::DrmFourcc;

use crate::{
    backend::{Capture, CaptureInto},
    capture::reply_readback_rgba,
    control::{Reply, Response},
    cursor::CursorIcon,
    geometry::{Logical, Physical, Point, Rectangle},
    outputs::Output,
    seat::{events::InputTime, pointer::PointerGrab},
    serial::Serial,
    shell::output_area,
    state::State,
};

pub(crate) fn pixel_under(output: &Output, at: Point<f64, Logical>) -> Point<i32, Physical> {
    let local = (at - output_area(output).loc.to_f64()).to_physical(output.current_scale());
    let size = output
        .current_mode()
        .map(|mode| output.current_transform().transform_size(mode.size))
        .unwrap_or_default();
    (
        (local.x.floor() as i32).clamp(0, (size.w - 1).max(0)),
        (local.y.floor() as i32).clamp(0, (size.h - 1).max(0)),
    )
        .into()
}

/// What is picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    Color,
    Window,
    Kill,
}

impl State {
    pub(crate) fn pick(&mut self, pick: Pick, reply: Reply) {
        if self.shell.pick.is_some() {
            return reply.send(Response::error("something is being picked already"));
        }
        if self.locked() || self.desktop_held() || self.overview_active() || self.switcher_open() {
            return reply.send(Response::error("cannot pick while the screen is held"));
        }
        self.release_menus(InputTime::now());
        self.begin_pick(pick, Some(reply));
    }

    pub(crate) fn start_kill_window(&mut self) {
        if self.shell.pick.is_some()
            || self.locked()
            || self.desktop_held()
            || self.overview_active()
            || self.switcher_open()
        {
            return;
        }
        self.release_menus(InputTime::now());
        self.begin_pick(Pick::Kill, None);
    }

    fn begin_pick(&mut self, pick: Pick, reply: Option<Reply>) {
        self.shell.pick = Some((pick, reply));
        self.pointer.pointer_away = false;
        self.shell.cursor.set_away(false);
        self.shell.cursor.used(Instant::now());
        self.shell.cursor.hold(Some(CursorIcon::Crosshair));
        self.set_pointer_grab(PointerGrab::Pick(Picking), Serial::next(), true);
        self.queue_frame();
    }

    pub(crate) fn picking(&self) -> bool {
        self.shell.pick.is_some()
    }

    pub(crate) fn give_up_pick(&mut self, time: InputTime) {
        self.unset_pointer_grab(time);
    }

    pub(crate) fn picked(&mut self) {
        let Some((pick, reply)) = self.shell.pick.take() else {
            return;
        };
        let at = self.shell.pointer;
        if pick == Pick::Kill {
            if let Some((id, _)) = self.window_under(at) {
                self.kill(id);
            }
            return;
        }
        let Some(reply) = reply else {
            return;
        };
        if pick == Pick::Window {
            let window = self
                .window_under(at)
                .and_then(|(id, _)| self.shell.window(id))
                .map(|window| self.window_info(window));
            return reply.send(window.map_or_else(
                || Response::error("there is no window under the pointer"),
                Response::Window,
            ));
        }
        let Some(output) = self.output_at(at).filter(|output| self.lit(output)) else {
            return reply.send(Response::error("there is no display under the pointer"));
        };
        let mut pixel = pixel_under(&output, at);
        if let Some(view) = self.shell.loupe_view(&output, Instant::now())
            && let Some(mode) = output.current_mode()
        {
            let size = output.current_transform().transform_size(mode.size);
            pixel = view.to_screen_pixel(pixel, size);
        }
        let done = reply_readback_rgba(
            reply,
            self.loop_handle.clone(),
            |(width, height), pixels| {
                if width > 0 && height > 0 && pixels.len() >= 3 {
                    Response::Color([pixels[0], pixels[1], pixels[2]])
                } else {
                    Response::error("nothing was read under the pointer")
                }
            },
        );
        self.capture_output(
            &output,
            Capture {
                cursor: false,
                as_shown: true,
                into: CaptureInto::Memory {
                    region: Rectangle::new(pixel, (1, 1).into()),
                    fourcc: DrmFourcc::Abgr8888,
                    done,
                },
            },
        );
    }

    pub(crate) fn end_pick(&mut self) {
        if let Some((pick, Some(reply))) = self.shell.pick.take() {
            reply.send(Response::error(match pick {
                Pick::Color => "no colour was picked",
                Pick::Window | Pick::Kill => "no window was picked",
            }));
        }
        self.shell.cursor.hold(None);
        self.queue_frame();
    }
}

/// The pointer held while a color or window is picked: the first press
/// picks, or gives up, and the hold lasts until every button is up, so
/// that no window hears a release without its press.
pub struct Picking;
