use std::{collections::HashMap, os::fd::AsFd};

use anyhow::anyhow;
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, WEnum, delegate_noop,
    globals::{GlobalList, GlobalListContents},
    protocol::{
        wl_buffer::{self, WlBuffer},
        wl_callback::{self, WlCallback},
        wl_compositor::WlCompositor,
        wl_keyboard::{self, WlKeyboard},
        wl_pointer::{self, WlPointer},
        wl_registry::WlRegistry,
        wl_seat::{self, WlSeat},
        wl_shm::{self, WlShm},
        wl_shm_pool::WlShmPool,
        wl_surface::WlSurface,
        wl_touch::{self, WlTouch},
    },
};
use wayland_protocols::{
    wp::linux_dmabuf::zv1::client::{
        zwp_linux_buffer_params_v1::{self, ZwpLinuxBufferParamsV1},
        zwp_linux_dmabuf_v1::{self, ZwpLinuxDmabufV1},
    },
    xdg::{
        decoration::zv1::client::{
            zxdg_decoration_manager_v1::ZxdgDecorationManagerV1,
            zxdg_toplevel_decoration_v1::ZxdgToplevelDecorationV1,
        },
        shell::client::{
            xdg_surface::{self, XdgSurface},
            xdg_toplevel::{self, XdgToplevel},
            xdg_wm_base::{self, XdgWmBase},
        },
    },
};

use super::buffers::Picture;
use crate::{
    dmabuf::Dmabuf,
    geometry::{Physical, Point, Size},
    seat::events::{
        Axis, AxisFrame, AxisRelativeDirection, AxisSource, ButtonState, InputTime, KeyState,
    },
};

pub(super) struct Host {
    pub(super) queue: QueueHandle<Self>,
    pub(super) compositor: WlCompositor,
    pub(super) wm_base: XdgWmBase,
    pub(super) dmabuf: Option<ZwpLinuxDmabufV1>,
    shm: WlShm,
    pub(super) decorations: Option<ZxdgDecorationManagerV1>,
    pointer: Option<WlPointer>,
    keyboard: Option<WlKeyboard>,
    touch: Option<WlTouch>,
    pub(super) formats: Vec<(u32, u64)>,
    sizes: HashMap<u32, Size<i32, Physical>>,
    pointed: Option<u32>,
    fingers: HashMap<i32, u32>,
    keys: Vec<u32>,
    scroll: Option<AxisFrame>,
    pub(super) said: Vec<Said>,
}

pub(super) enum Said {
    Configured {
        window: u32,
        size: Option<Size<i32, Physical>>,
    },
    Closed(u32),
    Shown(u32),
    Released(WlBuffer),
    PointerDevice(bool),
    Touchscreen(bool),
    Pointer {
        window: u32,
        at: Point<f64, Physical>,
        time: InputTime,
    },
    Button {
        button: u32,
        state: ButtonState,
        time: InputTime,
    },
    Scroll(AxisFrame),
    Key {
        key: u32,
        state: KeyState,
        time: InputTime,
    },
    TouchDown {
        window: u32,
        finger: u32,
        at: Point<f64, Physical>,
        time: InputTime,
    },
    TouchMotion {
        window: u32,
        finger: u32,
        at: Point<f64, Physical>,
        time: InputTime,
    },
    TouchUp {
        finger: u32,
        time: InputTime,
    },
    TouchShape {
        finger: u32,
        major: f64,
        minor: f64,
    },
    TouchOrientation {
        finger: u32,
        orientation: f64,
    },
    TouchCancel(Vec<u32>),
    TouchFrame,
}

impl Host {
    pub(super) fn bind(globals: &GlobalList, queue: &QueueHandle<Self>) -> anyhow::Result<Self> {
        let missing = |name: &'static str| move |error| anyhow!("the host has no {name}: {error}");
        // The seat is heard from without being kept.
        let _: Option<WlSeat> = globals.bind(queue, 1..=9, ()).ok();
        Ok(Self {
            queue: queue.clone(),
            compositor: globals
                .bind(queue, 4..=6, ())
                .map_err(missing("wl_compositor"))?,
            wm_base: globals
                .bind(queue, 1..=6, ())
                .map_err(missing("xdg_wm_base"))?,
            // Version 3 lists the modifiers without a table to map.
            dmabuf: globals.bind(queue, 3..=3, ()).ok(),
            shm: globals.bind(queue, 1..=1, ()).map_err(missing("wl_shm"))?,
            decorations: globals.bind(queue, 1..=1, ()).ok(),
            pointer: None,
            keyboard: None,
            touch: None,
            formats: Vec::new(),
            sizes: HashMap::new(),
            pointed: None,
            fingers: HashMap::new(),
            keys: Vec::new(),
            scroll: None,
            said: Vec::new(),
        })
    }

    pub(super) fn buffer(&self, picture: &Picture) -> WlBuffer {
        match picture {
            Picture::Dmabuf(dmabuf) => self.dmabuf_buffer(dmabuf),
            Picture::Memory(shared) => {
                let layout = shared.layout;
                let pool = self
                    .shm
                    .create_pool(shared.file.as_fd(), layout.size, &self.queue, ());
                let buffer = pool.create_buffer(
                    0,
                    layout.width,
                    layout.height,
                    layout.stride,
                    wl_shm::Format::Argb8888,
                    &self.queue,
                    (),
                );
                pool.destroy();
                buffer
            }
        }
    }

    fn dmabuf_buffer(&self, dmabuf: &Dmabuf) -> WlBuffer {
        let dmabuf_global = self
            .dmabuf
            .as_ref()
            .expect("dmabufs are made only for a host that takes them");
        let params = dmabuf_global.create_params(&self.queue, ());
        let format = dmabuf.format();
        let (high, low) = ((format.modifier >> 32) as u32, format.modifier as u32);
        for (index, plane) in (0..).zip(dmabuf.planes()) {
            params.add(
                plane.fd.as_fd(),
                index,
                plane.offset,
                plane.stride,
                high,
                low,
            );
        }
        let size = dmabuf.size();
        let buffer = params.create_immed(
            size.w,
            size.h,
            format.fourcc,
            zwp_linux_buffer_params_v1::Flags::empty(),
            &self.queue,
            (),
        );
        params.destroy();
        buffer
    }

    fn scroll(&mut self, change: impl FnOnce(AxisFrame) -> AxisFrame) {
        let frame = self
            .scroll
            .take()
            .unwrap_or_else(|| AxisFrame::new(InputTime::now()));
        self.scroll = Some(change(frame));
    }

    fn lift_keys(&mut self) {
        let time = InputTime::now();
        for key in self.keys.drain(..) {
            self.said.push(Said::Key {
                key,
                state: KeyState::Released,
                time,
            });
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Host {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: <WlRegistry as Proxy>::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(Host: ignore WlCompositor);
delegate_noop!(Host: ZxdgDecorationManagerV1);
delegate_noop!(Host: ignore ZxdgToplevelDecorationV1);
delegate_noop!(Host: ignore ZwpLinuxBufferParamsV1);
delegate_noop!(Host: ignore WlShm);
delegate_noop!(Host: ignore WlShmPool);

impl Dispatch<WlSurface, u32> for Host {
    fn event(
        _: &mut Self,
        _: &WlSurface,
        _: <WlSurface as Proxy>::Event,
        _: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<XdgWmBase, ()> for Host {
    fn event(
        _: &mut Self,
        wm_base: &XdgWmBase,
        event: xdg_wm_base::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            wm_base.pong(serial);
        }
    }
}

impl Dispatch<XdgSurface, u32> for Host {
    fn event(
        host: &mut Self,
        xdg_surface: &XdgSurface,
        event: xdg_surface::Event,
        &window: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            xdg_surface.ack_configure(serial);
            host.said.push(Said::Configured {
                window,
                size: host.sizes.remove(&window),
            });
        }
    }
}

impl Dispatch<XdgToplevel, u32> for Host {
    fn event(
        host: &mut Self,
        _: &XdgToplevel,
        event: xdg_toplevel::Event,
        &window: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            xdg_toplevel::Event::Configure { width, height, .. } if width > 0 && height > 0 => {
                host.sizes.insert(window, (width, height).into());
            }
            xdg_toplevel::Event::Close => host.said.push(Said::Closed(window)),
            _ => {}
        }
    }
}

impl Dispatch<WlCallback, u32> for Host {
    fn event(
        host: &mut Self,
        _: &WlCallback,
        event: wl_callback::Event,
        &window: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { .. } = event {
            host.said.push(Said::Shown(window));
        }
    }
}

impl Dispatch<WlBuffer, ()> for Host {
    fn event(
        host: &mut Self,
        buffer: &WlBuffer,
        event: wl_buffer::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            host.said.push(Said::Released(buffer.clone()));
        }
    }
}

impl Dispatch<ZwpLinuxDmabufV1, ()> for Host {
    fn event(
        host: &mut Self,
        _: &ZwpLinuxDmabufV1,
        event: zwp_linux_dmabuf_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwp_linux_dmabuf_v1::Event::Modifier {
            format,
            modifier_hi,
            modifier_lo,
        } = event
        {
            let modifier = u64::from(modifier_hi) << 32 | u64::from(modifier_lo);
            host.formats.push((format, modifier));
        }
    }
}

impl Dispatch<WlSeat, ()> for Host {
    fn event(
        host: &mut Self,
        seat: &WlSeat,
        event: wl_seat::Event,
        (): &(),
        _: &Connection,
        queue: &QueueHandle<Self>,
    ) {
        let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(capabilities),
        } = event
        else {
            return;
        };
        let has = |capability| capabilities.contains(capability);
        match (has(wl_seat::Capability::Pointer), host.pointer.take()) {
            (true, None) => {
                host.pointer = Some(seat.get_pointer(queue, ()));
                host.said.push(Said::PointerDevice(true));
            }
            (true, pointer) => host.pointer = pointer,
            (false, Some(pointer)) => {
                pointer.release();
                host.said.push(Said::PointerDevice(false));
            }
            (false, None) => {}
        }
        match (has(wl_seat::Capability::Keyboard), host.keyboard.take()) {
            (true, None) => host.keyboard = Some(seat.get_keyboard(queue, ())),
            (true, keyboard) => host.keyboard = keyboard,
            (false, Some(keyboard)) => {
                keyboard.release();
                host.lift_keys();
            }
            (false, None) => {}
        }
        match (has(wl_seat::Capability::Touch), host.touch.take()) {
            (true, None) => {
                host.touch = Some(seat.get_touch(queue, ()));
                host.said.push(Said::Touchscreen(true));
            }
            (true, touch) => host.touch = touch,
            (false, Some(touch)) => {
                touch.release();
                let fingers = host
                    .fingers
                    .drain()
                    .map(|(finger, _)| finger.cast_unsigned());
                host.said.push(Said::TouchCancel(fingers.collect()));
                host.said.push(Said::Touchscreen(false));
            }
            (false, None) => {}
        }
    }
}

impl Dispatch<WlPointer, ()> for Host {
    fn event(
        host: &mut Self,
        pointer: &WlPointer,
        event: wl_pointer::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Enter {
                serial,
                surface,
                surface_x,
                surface_y,
            } => {
                // The outputs draw the cursor themselves.
                pointer.set_cursor(serial, None, 0, 0);
                let Some(&window) = surface.data::<u32>() else {
                    host.pointed = None;
                    return;
                };
                host.pointed = Some(window);
                host.said.push(Said::Pointer {
                    window,
                    at: (surface_x, surface_y).into(),
                    time: InputTime::now(),
                });
            }
            wl_pointer::Event::Leave { .. } => host.pointed = None,
            wl_pointer::Event::Motion {
                time,
                surface_x,
                surface_y,
            } => {
                if let Some(window) = host.pointed {
                    host.said.push(Said::Pointer {
                        window,
                        at: (surface_x, surface_y).into(),
                        time: InputTime::from_millis(time),
                    });
                }
            }
            wl_pointer::Event::Button {
                time,
                button,
                state: WEnum::Value(state),
                ..
            } => host.said.push(Said::Button {
                button,
                state: match state {
                    wl_pointer::ButtonState::Pressed => ButtonState::Pressed,
                    _ => ButtonState::Released,
                },
                time: InputTime::from_millis(time),
            }),
            wl_pointer::Event::Frame => host.said.extend(host.scroll.take().map(Said::Scroll)),
            event => host.scrolled(pointer, &event),
        }
    }
}

impl Host {
    fn scrolled(&mut self, pointer: &WlPointer, event: &wl_pointer::Event) {
        match *event {
            wl_pointer::Event::Axis {
                time,
                axis: WEnum::Value(axis),
                value,
            } => {
                let axis = scroll_axis(axis);
                self.scroll(|frame| {
                    let mut frame = frame.value(axis, value);
                    frame.time = InputTime::from_millis(time);
                    frame
                });
                // Before frames, every scroll stands alone.
                if pointer.version() < 5 {
                    self.said.extend(self.scroll.take().map(Said::Scroll));
                }
            }
            wl_pointer::Event::AxisSource {
                axis_source: WEnum::Value(source),
            } => {
                let source = match source {
                    wl_pointer::AxisSource::Finger => AxisSource::Finger,
                    wl_pointer::AxisSource::Continuous => AxisSource::Continuous,
                    wl_pointer::AxisSource::WheelTilt => AxisSource::WheelTilt,
                    _ => AxisSource::Wheel,
                };
                self.scroll(|frame| frame.source(source));
            }
            wl_pointer::Event::AxisStop {
                time,
                axis: WEnum::Value(axis),
            } => {
                let axis = scroll_axis(axis);
                self.scroll(|frame| {
                    let mut frame = frame.stop(axis);
                    frame.time = InputTime::from_millis(time);
                    frame
                });
            }
            wl_pointer::Event::AxisValue120 {
                axis: WEnum::Value(axis),
                value120,
            } => {
                let axis = scroll_axis(axis);
                self.scroll(|frame| frame.v120(axis, value120));
            }
            wl_pointer::Event::AxisRelativeDirection {
                axis: WEnum::Value(axis),
                direction: WEnum::Value(direction),
            } => {
                let axis = scroll_axis(axis);
                let direction = match direction {
                    wl_pointer::AxisRelativeDirection::Inverted => AxisRelativeDirection::Inverted,
                    _ => AxisRelativeDirection::Identical,
                };
                self.scroll(|frame| frame.relative_direction(axis, direction));
            }
            _ => {}
        }
    }
}

impl Dispatch<WlKeyboard, ()> for Host {
    fn event(
        host: &mut Self,
        _: &WlKeyboard,
        event: wl_keyboard::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            // The keys are read with the compositor's own keymap.
            wl_keyboard::Event::Leave { .. } => host.lift_keys(),
            wl_keyboard::Event::Key {
                time,
                key,
                state: WEnum::Value(state),
                ..
            } => {
                let state = match state {
                    wl_keyboard::KeyState::Pressed if !host.keys.contains(&key) => {
                        host.keys.push(key);
                        KeyState::Pressed
                    }
                    wl_keyboard::KeyState::Released => {
                        host.keys.retain(|&held| held != key);
                        KeyState::Released
                    }
                    _ => return,
                };
                host.said.push(Said::Key {
                    key,
                    state,
                    time: InputTime::from_millis(time),
                });
            }
            _ => {}
        }
    }
}

impl Dispatch<WlTouch, ()> for Host {
    fn event(
        host: &mut Self,
        _: &WlTouch,
        event: wl_touch::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_touch::Event::Down {
                time,
                surface,
                id,
                x,
                y,
                ..
            } => {
                let Some(&window) = surface.data::<u32>() else {
                    return;
                };
                host.fingers.insert(id, window);
                host.said.push(Said::TouchDown {
                    window,
                    finger: id.cast_unsigned(),
                    at: (x, y).into(),
                    time: InputTime::from_millis(time),
                });
            }
            wl_touch::Event::Motion { time, id, x, y } => {
                if let Some(&window) = host.fingers.get(&id) {
                    host.said.push(Said::TouchMotion {
                        window,
                        finger: id.cast_unsigned(),
                        at: (x, y).into(),
                        time: InputTime::from_millis(time),
                    });
                }
            }
            wl_touch::Event::Up { time, id, .. } => {
                if host.fingers.remove(&id).is_some() {
                    host.said.push(Said::TouchUp {
                        finger: id.cast_unsigned(),
                        time: InputTime::from_millis(time),
                    });
                }
            }
            wl_touch::Event::Shape { id, major, minor } => {
                if host.fingers.contains_key(&id) {
                    host.said.push(Said::TouchShape {
                        finger: id.cast_unsigned(),
                        major,
                        minor,
                    });
                }
            }
            wl_touch::Event::Orientation { id, orientation } => {
                if host.fingers.contains_key(&id) {
                    host.said.push(Said::TouchOrientation {
                        finger: id.cast_unsigned(),
                        orientation,
                    });
                }
            }
            wl_touch::Event::Frame => host.said.push(Said::TouchFrame),
            wl_touch::Event::Cancel => {
                let fingers = host
                    .fingers
                    .drain()
                    .map(|(finger, _)| finger.cast_unsigned());
                host.said.push(Said::TouchCancel(fingers.collect()));
            }
            _ => {}
        }
    }
}

fn scroll_axis(axis: wl_pointer::Axis) -> Axis {
    match axis {
        wl_pointer::Axis::HorizontalScroll => Axis::Horizontal,
        _ => Axis::Vertical,
    }
}
