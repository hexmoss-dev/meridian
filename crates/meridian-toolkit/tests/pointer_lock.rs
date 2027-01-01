use std::{cell::RefCell, rc::Rc};

use meridian_testing::{Session, wait_until};
use meridian_toolkit::{
    App, Body, Context, Display, ExtraWindow, Page, Program, RelativePointerEvent, Sender,
    WidgetInput, WidgetLayout, empty,
};

fn run_until(what: &str, mut done: impl FnMut() -> bool) {
    wait_until(what, || {
        crate::looping::turn();
        done()
    });
}

#[derive(Clone)]
enum Msg {
    LockMain,
    UnlockMain,
    OpenAndLockExtra,
    CloseExtra,
    MainLockChanged(bool),
    ExtraLockChanged(bool),
    MainRelative(RelativePointerEvent),
    ExtraRelative(RelativePointerEvent),
}

struct PointerLockApp {
    sender: Sender<Msg>,
    extra_open: bool,
    main_locks: Vec<bool>,
    extra_locks: Vec<bool>,
    main_rel_msg: Vec<RelativePointerEvent>,
    extra_rel_msg: Vec<RelativePointerEvent>,
    main_rel_direct: Rc<RefCell<Vec<RelativePointerEvent>>>,
}

impl App for PointerLockApp {
    type Message = Msg;

    fn update(&mut self, msg: Msg) {
        match msg {
            Msg::LockMain => self.sender.lock_pointer(),
            Msg::UnlockMain => self.sender.unlock_pointer(),
            Msg::OpenAndLockExtra => {
                self.extra_open = true;
                self.sender.lock_pointer_on("vm");
            }
            Msg::CloseExtra => self.extra_open = false,
            Msg::MainLockChanged(locked) => self.main_locks.push(locked),
            Msg::ExtraLockChanged(locked) => self.extra_locks.push(locked),
            Msg::MainRelative(event) => self.main_rel_msg.push(event),
            Msg::ExtraRelative(event) => self.extra_rel_msg.push(event),
        }
    }

    fn body(&self, _: &Context) -> Body<Msg> {
        let direct = Rc::clone(&self.main_rel_direct);
        let stage = empty()
            .expand()
            .on_pointer_lock(Msg::MainLockChanged)
            .on_relative_pointer_direct(move |event| {
                direct.borrow_mut().push(event);
                false
            })
            .on_relative_pointer(Msg::MainRelative);
        Body::page(Page::new(stage).title("PointerLockMain"))
    }

    fn windows(&self) -> Vec<ExtraWindow<Msg>> {
        if !self.extra_open {
            return Vec::new();
        }
        vec![
            ExtraWindow::new("vm", "PointerLockVm", |_| {
                Body::page(
                    Page::new(
                        empty()
                            .expand()
                            .on_pointer_lock(Msg::ExtraLockChanged)
                            .on_relative_pointer(Msg::ExtraRelative),
                    )
                    .title("PointerLockVm"),
                )
            })
            .size(260, 180),
        ]
    }
}

fn find_window_by_title(
    compositor: &meridian_testing::Compositor,
    title: &str,
) -> meridian_testing::WindowId {
    let mut found = None;
    run_until(&format!("window {title} mapped"), || {
        found = compositor
            .windows()
            .into_iter()
            .find(|w| w.title == title)
            .map(|w| w.id);
        found.is_some()
    });
    found.expect("window id")
}

#[test]
fn main_window_pointer_lock_and_relative_motion_against_compositor() {
    let session = Session::start();
    let compositor = session.compositor();
    crate::looping::on_loop(|| {
        let display = Display::from_socket(compositor.connect()).expect("session display");
        let main_direct = Rc::new(RefCell::new(Vec::new()));
        let direct_for_app = Rc::clone(&main_direct);
        let running = Program::new("com.example.PointerLock")
            .name("PointerLockMain")
            .size(320, 220)
            .show_on(&display, move |sender, _| PointerLockApp {
                sender,
                extra_open: false,
                main_locks: Vec::new(),
                extra_locks: Vec::new(),
                main_rel_msg: Vec::new(),
                extra_rel_msg: Vec::new(),
                main_rel_direct: direct_for_app,
            });

        let win_id = find_window_by_title(compositor, "PointerLockMain");
        compositor.move_window(win_id, 80, 80);
        compositor.settle();
        compositor.move_pointer(200, 180);
        compositor.settle();

        running.sender().send(Msg::LockMain);
        run_until("main pointer lock granted", || {
            running.with(|w| w.app().main_locks == [true])
        });

        compositor.move_pointer_by(14.5, -6.25);
        run_until("relative motion delivered to main window", || {
            !main_direct.borrow().is_empty() && running.with(|w| !w.app().main_rel_msg.is_empty())
        });
        let direct_ev = main_direct.borrow()[0];
        let msg_ev = running.with(|w| w.app().main_rel_msg[0]);
        assert_eq!(direct_ev, msg_ev);
        assert!((direct_ev.dx - 14.5).abs() < 0.01);
        assert!((direct_ev.dy - (-6.25)).abs() < 0.01);
        assert!((direct_ev.dx_unaccel - 14.5).abs() < 0.01);
        assert!((direct_ev.dy_unaccel - (-6.25)).abs() < 0.01);

        running.sender().send(Msg::UnlockMain);
        run_until("main pointer lock released", || {
            running.with(|w| w.app().main_locks == [true, false])
        });
        let count_after_unlock = main_direct.borrow().len();
        compositor.move_pointer_by(5.0, 5.0);
        compositor.settle();
        display.roundtrip();
        crate::looping::turn();
        assert_eq!(
            main_direct.borrow().len(),
            count_after_unlock,
            "relative motion must stop after unlock_pointer destroys relative pointer"
        );
    })
    .expect("thread loop");
}

#[test]
fn extra_window_pointer_lock_cleans_up_on_close_against_compositor() {
    let session = Session::start();
    let compositor = session.compositor();
    crate::looping::on_loop(|| {
        let display = Display::from_socket(compositor.connect()).expect("session display");
        let running = Program::new("com.example.PointerLockExtra")
            .name("PointerLockMain")
            .size(320, 220)
            .show_on(&display, move |sender, _| PointerLockApp {
                sender,
                extra_open: false,
                main_locks: Vec::new(),
                extra_locks: Vec::new(),
                main_rel_msg: Vec::new(),
                extra_rel_msg: Vec::new(),
                main_rel_direct: Rc::new(RefCell::new(Vec::new())),
            });

        let main_id = find_window_by_title(compositor, "PointerLockMain");
        compositor.move_window(main_id, 80, 80);
        compositor.settle();

        running.sender().send(Msg::OpenAndLockExtra);
        let vm_id = find_window_by_title(compositor, "PointerLockVm");
        compositor.move_window(vm_id, 420, 80);
        compositor.settle();
        compositor.move_pointer(520, 160);
        compositor.settle();

        run_until("vm pointer lock granted", || {
            running.with(|w| w.app().extra_locks == [true])
        });
        compositor.move_pointer_by(-8.0, 3.5);
        run_until("vm relative motion delivered", || {
            running.with(|w| !w.app().extra_rel_msg.is_empty())
        });
        let vm_ev = running.with(|w| w.app().extra_rel_msg[0]);
        assert!((vm_ev.dx - (-8.0)).abs() < 0.01);
        assert!((vm_ev.dy - 3.5).abs() < 0.01);

        running.sender().send(Msg::CloseExtra);
        run_until("vm window closed", || {
            compositor
                .windows()
                .into_iter()
                .all(|w| w.title != "PointerLockVm")
        });

        compositor.move_pointer(200, 180);
        compositor.settle();
        running.sender().send(Msg::LockMain);
        run_until("main window re-locked after vm close", || {
            running.with(|w| w.app().main_locks == [true])
        });
        running.sender().send(Msg::UnlockMain);
        run_until("main window unlocked cleanly", || {
            running.with(|w| w.app().main_locks == [true, false])
        });
    })
    .expect("thread loop");
}
