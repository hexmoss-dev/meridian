use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use super::WakeSlot;

fn spin_for(event_loop: &mut meridian_loop::Loop, duration: Duration) {
    let until = Instant::now() + duration;
    while let Some(remaining) = until.checked_duration_since(Instant::now()) {
        event_loop
            .turn(Some(remaining.min(Duration::from_millis(10))))
            .expect("loop turns");
    }
}

#[test]
fn wake_slot_coalesces_later_deadlines_into_one_timer() {
    let mut event_loop = meridian_loop::Loop::new().expect("event loop");
    let slot = Rc::new(RefCell::new(WakeSlot::default()));
    let fired = Rc::new(Cell::new(0_usize));
    let start = Instant::now();

    for step in 0..20_u64 {
        let deadline = start + Duration::from_millis(25 + step * 5);
        let slot_ref = Rc::clone(&slot);
        let fired_ref = Rc::clone(&fired);
        let armed = slot.borrow_mut().arm(deadline, start, move || {
            slot_ref.borrow_mut().clear();
            fired_ref.set(fired_ref.get() + 1);
        });
        assert_eq!(
            armed,
            step == 0,
            "later deadline {step} must reuse the existing armed timer"
        );
    }

    spin_for(&mut event_loop, Duration::from_millis(150));
    assert_eq!(fired.get(), 1, "only one coalesced timer should fire");
}

#[test]
fn wake_slot_rearms_earlier_deadline_and_cancels_replaced_or_cleared_timer() {
    let mut event_loop = meridian_loop::Loop::new().expect("event loop");
    let slot = Rc::new(RefCell::new(WakeSlot::default()));
    let first_fired = Rc::new(Cell::new(0_usize));
    let second_fired = Rc::new(Cell::new(0_usize));
    let cleared_fired = Rc::new(Cell::new(0_usize));
    let start = Instant::now();

    let later = Rc::clone(&first_fired);
    assert!(
        slot.borrow_mut()
            .arm(start + Duration::from_millis(70), start, move || {
                later.set(later.get() + 1);
            })
    );

    let slot_ref = Rc::clone(&slot);
    let earlier = Rc::clone(&second_fired);
    assert!(
        slot.borrow_mut()
            .arm(start + Duration::from_millis(15), start, move || {
                slot_ref.borrow_mut().clear();
                earlier.set(earlier.get() + 1);
            })
    );

    spin_for(&mut event_loop, Duration::from_millis(100));
    assert_eq!(second_fired.get(), 1, "earlier deadline must fire");
    assert_eq!(first_fired.get(), 0, "replaced timer must be canceled");

    let now = Instant::now();
    let canceled = Rc::clone(&cleared_fired);
    assert!(
        slot.borrow_mut()
            .arm(now + Duration::from_millis(15), now, move || {
                canceled.set(canceled.get() + 1);
            })
    );
    slot.borrow_mut().clear();
    spin_for(&mut event_loop, Duration::from_millis(40));
    assert_eq!(cleared_fired.get(), 0, "cleared timer must not fire");
}

#[cfg(feature = "own-drawing")]
fn write_wl_global(
    stream: &mut std::os::unix::net::UnixStream,
    registry: u32,
    name: u32,
    interface: &str,
    version: u32,
) -> std::io::Result<()> {
    use std::io::Write;

    let str_len = interface.len() + 1;
    let padded = (str_len + 3) & !3;
    let size = u32::try_from(8 + 4 + 4 + padded + 4).expect("global size");
    let mut msg = Vec::with_capacity(size as usize);
    msg.extend_from_slice(&registry.to_ne_bytes());
    msg.extend_from_slice(&(size << 16).to_ne_bytes());
    msg.extend_from_slice(&name.to_ne_bytes());
    msg.extend_from_slice(&u32::try_from(str_len).expect("str len").to_ne_bytes());
    msg.extend_from_slice(interface.as_bytes());
    msg.resize(msg.len() + (padded - interface.len()), 0);
    msg.extend_from_slice(&version.to_ne_bytes());
    stream.write_all(&msg)
}

#[cfg(feature = "own-drawing")]
fn run_idle_own_drawing_server(mut stream: std::os::unix::net::UnixStream) {
    use std::io::{Read, Write};

    let mut header = [0_u8; 8];
    let mut payload = Vec::new();
    while stream.read_exact(&mut header).is_ok() {
        let object = u32::from_ne_bytes([header[0], header[1], header[2], header[3]]);
        let word = u32::from_ne_bytes([header[4], header[5], header[6], header[7]]);
        let size = (word >> 16) as usize;
        let opcode = word & 0xFFFF;
        if size < 8 {
            break;
        }
        payload.resize(size - 8, 0);
        if stream.read_exact(&mut payload).is_err() {
            break;
        }
        if object == 1 && opcode == 1 && payload.len() >= 4 {
            let reg = u32::from_ne_bytes([payload[0], payload[1], payload[2], payload[3]]);
            let _ = write_wl_global(&mut stream, reg, 1, "wl_compositor", 4);
            let _ = write_wl_global(&mut stream, reg, 2, "xdg_wm_base", 3);
        } else if object == 1 && opcode == 0 && payload.len() >= 4 {
            let cb = u32::from_ne_bytes([payload[0], payload[1], payload[2], payload[3]]);
            let mut reply = Vec::with_capacity(24);
            reply.extend_from_slice(&cb.to_ne_bytes());
            reply.extend_from_slice(&(12_u32 << 16).to_ne_bytes());
            reply.extend_from_slice(&0_u32.to_ne_bytes());
            reply.extend_from_slice(&1_u32.to_ne_bytes());
            reply.extend_from_slice(&((12_u32 << 16) | 1).to_ne_bytes());
            reply.extend_from_slice(&cb.to_ne_bytes());
            let _ = stream.write_all(&reply);
        }
    }
}

#[cfg(feature = "own-drawing")]
#[test]
fn own_drawing_copy_surface_delivers_on_idle_display() {
    use crate::{
        WidgetLayout, WidgetLook,
        surface::{Component, CopyError, Running, Surface, copy},
    };

    #[derive(Clone)]
    enum Msg {
        Start,
        Copied(Result<crate::Pixels, CopyError>),
    }

    struct CopyOnly {
        want_copy: bool,
        copied: Option<Result<crate::Pixels, CopyError>>,
    }

    impl Component for CopyOnly {
        type Message = Msg;

        fn update(&mut self, message: Self::Message) {
            match message {
                Msg::Start => self.want_copy = true,
                Msg::Copied(result) => self.copied = Some(result),
            }
        }

        fn view(&self, _: &crate::Context) -> Vec<Surface<Self::Message>> {
            if !self.want_copy || self.copied.is_some() {
                return Vec::new();
            }
            vec![copy(
                "idle-copy",
                (10, 10),
                1.0,
                crate::empty()
                    .min_size(10.0, 10.0)
                    .background([1.0, 0.0, 0.0, 1.0]),
                Msg::Copied,
            )]
        }
    }

    let mut event_loop = meridian_loop::Loop::new().expect("event loop");
    let (client, server) = std::os::unix::net::UnixStream::pair().expect("socket pair");
    let server_thread = std::thread::spawn(move || run_idle_own_drawing_server(server));
    let display = crate::Display::from_socket(client).expect("own-drawing display");
    assert!(display.draws_itself(), "test display must use OwnDrawing");

    let app = Running::new(&display, |_| CopyOnly {
        want_copy: false,
        copied: None,
    });
    spin_for(&mut event_loop, Duration::from_millis(100));
    app.sender().send(Msg::Start);
    event_loop
        .turn(Some(Duration::ZERO))
        .expect("copy render turn");
    let scheduled = app.0.scheduled.get();
    let after_first_turn = app.with(|state| state.copied.is_some());
    event_loop
        .turn(Some(Duration::ZERO))
        .expect("copy delivery turn");
    let delivered = app.with(|state| state.copied.clone());
    drop(app);
    drop(display);
    server_thread.join().expect("server thread");

    assert!(
        scheduled || after_first_turn,
        "synchronous own-drawing copy must schedule delivery immediately (scheduled={scheduled}, after_first_turn={after_first_turn})"
    );
    let pixels = delivered
        .expect("on_copied must fire on the next idle turn without Wayland events")
        .expect("own-drawing copy succeeded");
    assert_eq!((pixels.width, pixels.height), (10, 10));
    let at = (5 * pixels.stride + 5 * 4) as usize;
    assert_eq!(&pixels.bytes[at..at + 4], &[0x00, 0x00, 0xFF, 0xFF]);
}

#[test]
fn motion_pace_reflects_animations_reduced_motion_and_speed() {
    use meridian_style::Rendering;

    let base = Rendering {
        hinting: String::new(),
        icon_theme: String::new(),
        animations: true,
        speed: 1.5,
        reduced_motion: false,
        motion_style: meridian_motion::MotionStyle::MagneticFan,
    };
    let normal = super::motion_pace(&base);
    assert!((normal.speed - 1.5).abs() < f64::EPSILON);
    assert!(!normal.reduced);
    assert_eq!(normal.style, meridian_motion::MotionStyle::MagneticFan);
    assert_eq!(
        normal.effective_style(),
        meridian_motion::MotionStyle::MagneticFan
    );

    let disabled = super::motion_pace(&Rendering {
        animations: false,
        ..base.clone()
    });
    assert!(disabled.speed.is_infinite());
    assert!(!disabled.reduced);

    let reduced = super::motion_pace(&Rendering {
        reduced_motion: true,
        ..base.clone()
    });
    assert!((reduced.speed - 1.5).abs() < f64::EPSILON);
    assert!(reduced.reduced);
    assert_eq!(
        reduced.effective_style(),
        meridian_motion::MotionStyle::DepthPeel
    );

    let both = super::motion_pace(&Rendering {
        animations: false,
        reduced_motion: true,
        ..base
    });
    assert!(both.speed.is_infinite());
    assert!(both.reduced);
}

#[cfg(feature = "own-drawing")]
#[test]
fn follow_choices_reuses_cached_style_when_unchanged_and_updates_when_flipped() {
    use meridian_style::{Choices, Scheme, Style};

    use crate::surface::{Component, Running, Surface};

    struct ChoiceSwitch {
        dark: bool,
    }

    impl Component for ChoiceSwitch {
        type Message = ();

        fn choices(&self, mut session: Choices) -> Choices {
            session.scheme = if self.dark {
                Scheme::Dark
            } else {
                Scheme::Light
            };
            session
        }

        fn update(&mut self, (): Self::Message) {}

        fn view(&self, _: &crate::Context) -> Vec<Surface<Self::Message>> {
            Vec::new()
        }
    }

    let event_loop = meridian_loop::Loop::new().expect("event loop");
    let (client, server) = std::os::unix::net::UnixStream::pair().expect("socket pair");
    let server_thread = std::thread::spawn(move || run_idle_own_drawing_server(server));
    let display = crate::Display::from_socket(client).expect("own-drawing display");

    let app = Running::new(&display, |_| ChoiceSwitch { dark: false });
    assert_eq!(app.0.applied_choices.get().scheme, Scheme::Light);
    assert_eq!(app.0.style.get().scheme, Scheme::Light);

    {
        let mut state = app.0.state.borrow_mut();
        let sentinel = Style::new(Choices {
            scheme: Scheme::Dark,
            ..app.0.applied_choices.get()
        });
        app.0.style.set(sentinel);
        state.described = true;
        app.0.follow_choices(&mut state, false);
        assert_eq!(
            app.0.style.get(),
            sentinel,
            "follow_choices must skip Style::new when choices match applied_choices"
        );
        assert!(state.described);

        app.0.style.set(Style::new(app.0.applied_choices.get()));
        state.component.dark = true;
        state.described = true;
        app.0.follow_choices(&mut state, false);
        assert_eq!(app.0.applied_choices.get().scheme, Scheme::Dark);
        assert_eq!(app.0.style.get().scheme, Scheme::Dark);
        assert!(!state.described);
    }

    drop(app);
    drop(display);
    server_thread.join().expect("server thread");
    drop(event_loop);
}

#[cfg(feature = "own-drawing")]
#[test]
fn subscription_start_and_on_showing_may_read_running_without_borrow_panic() {
    use crate::surface::{Component, Running, Surface, copy};

    #[derive(Clone)]
    struct Handle {
        app: Rc<RefCell<Option<Running<Reenter>>>>,
        read: Rc<Cell<bool>>,
    }

    impl PartialEq for Handle {
        fn eq(&self, other: &Self) -> bool {
            Rc::ptr_eq(&self.app, &other.app)
        }
    }

    struct Reenter {
        marker: u32,
        app: Rc<RefCell<Option<Running<Reenter>>>>,
        sub_read: Rc<Cell<bool>>,
    }

    impl Component for Reenter {
        type Message = ();

        fn update(&mut self, (): Self::Message) {}

        fn view(&self, _: &crate::Context) -> Vec<Surface<Self::Message>> {
            vec![copy("reenter", (8, 8), 1.0, crate::empty(), |_| ())]
        }

        fn subscriptions(&self, _: &crate::Context) -> Vec<crate::Subscription<Self::Message>> {
            let handle = Handle {
                app: Rc::clone(&self.app),
                read: Rc::clone(&self.sub_read),
            };
            vec![crate::Subscription::new(handle, |handle, _| {
                if let Some(running) = handle.app.borrow().as_ref() {
                    assert_eq!(running.with(|c| c.marker), 42);
                    let _ = running.wl_surface("reenter");
                    handle.read.set(true);
                }
            })]
        }
    }

    let mut event_loop = meridian_loop::Loop::new().expect("event loop");
    let (client, server) = std::os::unix::net::UnixStream::pair().expect("socket pair");
    let server_thread = std::thread::spawn(move || run_idle_own_drawing_server(server));
    let display = crate::Display::from_socket(client).expect("own-drawing display");

    let slot: Rc<RefCell<Option<Running<Reenter>>>> = Rc::default();
    let sub_read = Rc::new(Cell::new(false));
    let showing_read = Rc::new(Cell::new(false));

    let app = Running::new(&display, |_| Reenter {
        marker: 42,
        app: Rc::clone(&slot),
        sub_read: Rc::clone(&sub_read),
    });
    let slot_for_showing = Rc::clone(&slot);
    let flag_for_showing = Rc::clone(&showing_read);
    app.on_showing(move |showing| {
        assert!(showing);
        if let Some(running) = slot_for_showing.borrow().as_ref() {
            assert_eq!(running.with(|c| c.marker), 42);
            let _ = running.wl_surface("reenter");
            flag_for_showing.set(true);
        }
    });
    *slot.borrow_mut() = Some(app);

    event_loop
        .turn(Some(Duration::from_millis(50)))
        .expect("render turn");

    *slot.borrow_mut() = None;
    drop(display);
    server_thread.join().expect("server thread");

    assert!(sub_read.get(), "Subscription::start must read Running");
    assert!(showing_read.get(), "on_showing must read Running");
}
