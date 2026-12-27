use std::{
    cell::RefCell,
    io,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use meridian_loop::Loop;

use super::{BrightnessIo, External};
use crate::ddc::{Channel, tests::Display};

#[derive(Clone)]
struct Shared(Arc<Mutex<Display>>);

impl Shared {
    fn new(brightness: u16) -> Self {
        Self(Arc::new(Mutex::new(Display::new(brightness))))
    }

    fn brightness(&self) -> u16 {
        self.0.lock().unwrap().brightness
    }

    fn moved_to(&self, brightness: u16) {
        self.0.lock().unwrap().brightness = brightness;
    }
}

impl Channel for Shared {
    fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.0.lock().unwrap().send(bytes)
    }

    fn receive(&mut self, bytes: &mut [u8]) -> io::Result<()> {
        self.0.lock().unwrap().receive(bytes)
    }
}

fn on_context(test: impl FnOnce(&mut dyn FnMut(&mut dyn FnMut() -> bool))) {
    let mut main_loop = Loop::new().expect("the test's own loop");
    test(&mut |done| main_loop.turn_until(done));
}

fn close(level: f64, expected: f64) -> bool {
    (level - expected).abs() < 1e-9
}

fn external(display: &Shared) -> Rc<External<Shared>> {
    Rc::new(External::new("DP-1".to_owned(), display.clone(), 40, 100))
}

fn step(external: &Rc<External<Shared>>, step: f64, steps: &Rc<RefCell<Vec<f64>>>) {
    let (stepped, steps) = (Rc::clone(external), Rc::clone(steps));
    external.before_step(move || {
        let level = stepped.level() + step;
        stepped.set(level);
        steps.borrow_mut().push(level);
    });
}

#[test]
fn a_step_goes_from_what_the_display_says_it_has() {
    on_context(|settle| {
        let display = Shared::new(40);
        let external = external(&display);
        display.moved_to(90);
        let steps = Rc::default();
        step(&external, -0.05, &steps);
        settle(&mut || !steps.borrow().is_empty());
        assert!(close(steps.borrow()[0], 0.85));
        settle(&mut || display.brightness() == 85);
    });
}

#[test]
fn steps_while_it_is_being_asked_all_count() {
    on_context(|settle| {
        let display = Shared::new(40);
        let external = external(&display);
        display.moved_to(90);
        let steps = Rc::new(RefCell::new(Vec::new()));
        step(&external, -0.05, &steps);
        step(&external, -0.05, &steps);
        settle(&mut || steps.borrow().len() == 2);
        settle(&mut || display.brightness() == 80);
        assert!(close(external.level(), 0.8));
    });
}

#[test]
fn a_step_just_after_another_does_not_ask() {
    on_context(|settle| {
        let display = Shared::new(40);
        let external = external(&display);
        external.set(0.5);
        settle(&mut || display.brightness() == 50);
        // Still acting on the level it was given, it would say this.
        display.moved_to(40);
        let steps = Rc::default();
        step(&external, 0.05, &steps);
        assert!(close(steps.borrow()[0], 0.55));
    });
}

#[test]
fn after_a_switch_of_hdr_a_step_asks_even_just_after_another() {
    on_context(|settle| {
        let display = Shared::new(40);
        let external = external(&display);
        external.set(0.5);
        settle(&mut || external.device.borrow().is_some() && display.brightness() == 50);
        external.switched();
        display.moved_to(90);
        let steps = Rc::default();
        step(&external, 0.05, &steps);
        settle(&mut || display.brightness() == 95);
    });
}

#[test]
fn asking_takes_the_displays_level_and_writes_nothing() {
    on_context(|settle| {
        let display = Shared::new(40);
        let external = external(&display);
        display.moved_to(90);
        let answer = Rc::new(RefCell::new(None));
        let told = Rc::clone(&answer);
        external.ask(move |taken| *told.borrow_mut() = Some(taken));
        settle(&mut || answer.borrow().is_some());
        assert_eq!(*answer.borrow(), Some(true));
        assert!(close(external.level(), 0.9));
        assert_eq!(display.brightness(), 90);
    });
}

#[test]
fn a_level_set_while_it_is_being_asked_stands_over_the_answer() {
    on_context(|settle| {
        let display = Shared::new(40);
        let external = external(&display);
        let answer = Rc::new(RefCell::new(None));
        let told = Rc::clone(&answer);
        external.ask(move |taken| *told.borrow_mut() = Some(taken));
        external.set(0.7);
        settle(&mut || answer.borrow().is_some());
        assert_eq!(*answer.borrow(), Some(false));
        assert!(close(external.level(), 0.7));
        settle(&mut || display.brightness() == 70);
    });
}

#[test]
fn helper_not_found_response_does_not_signal_unavailable_fallback() {
    use super::{HelperClient, ddc_protocol};

    let dir = tempfile::tempdir().expect("tempdir");
    let missing = dir.path().join("absent.sock");
    let mut absent = HelperClient::at("DP-1".to_owned(), missing);
    assert_eq!(absent.probe_brightness().expect("absent socket"), None);

    let socket = dir.path().join("ddc.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).expect("bind mock helper");
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let _ = ddc_protocol::read_bounded_line(&mut stream).expect("request");
        let error = io::Error::new(io::ErrorKind::NotFound, "no external display DP-1");
        ddc_protocol::write_line(&mut stream, &ddc_protocol::Response::err(&error))
            .expect("write response");
    });

    let mut client = HelperClient::at("DP-1".to_owned(), socket);
    let err = client
        .probe_brightness()
        .expect_err("helper NotFound must surface as error, not None fallback");
    assert_eq!(err.kind(), io::ErrorKind::NotFound);
    server.join().expect("server thread");
}

#[test]
fn repeated_sets_rounding_to_same_value_write_once() {
    #[derive(Clone)]
    struct CountingIo {
        writes: Arc<AtomicUsize>,
        last: Arc<Mutex<u16>>,
    }

    impl BrightnessIo for CountingIo {
        fn brightness(&mut self) -> io::Result<(u16, u16)> {
            Ok((*self.last.lock().unwrap(), 100))
        }

        fn set_brightness(&mut self, value: u16) -> io::Result<()> {
            self.writes.fetch_add(1, Ordering::Relaxed);
            *self.last.lock().unwrap() = value;
            Ok(())
        }
    }

    on_context(|settle| {
        let io = CountingIo {
            writes: Arc::new(AtomicUsize::new(0)),
            last: Arc::new(Mutex::new(40)),
        };
        let external = Rc::new(External::new("DP-1".to_owned(), io.clone(), 40, 100));

        external.set(0.501);
        external.set(0.503);
        settle(&mut || external.device.borrow().is_some());
        external.set(0.504);
        settle(&mut || external.device.borrow().is_some());
        assert_eq!(io.writes.load(Ordering::Relaxed), 1);
        assert_eq!(*io.last.lock().unwrap(), 50);

        external.switched();
        external.set(0.504);
        settle(&mut || external.device.borrow().is_some());
        assert_eq!(io.writes.load(Ordering::Relaxed), 2);
    });
}

#[test]
fn helper_zero_max_brightness_is_rejected_and_level_guards_zero_max() {
    use super::{HelperClient, ddc_protocol};

    let dir = tempfile::tempdir().expect("tempdir");
    let socket = dir.path().join("ddc-zero-max.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).expect("bind mock helper");
    let server = std::thread::spawn(move || {
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().expect("accept");
            let _ = ddc_protocol::read_bounded_line(&mut stream).expect("request");
            ddc_protocol::write_line(&mut stream, &ddc_protocol::Response::value(0, 0))
                .expect("write response");
        }
    });

    let mut client = HelperClient::at("DP-1".to_owned(), socket);
    let probe_err = client
        .probe_brightness()
        .expect_err("max == 0 must fail probe_brightness");
    assert_eq!(probe_err.kind(), io::ErrorKind::InvalidData);
    let read_err = client
        .brightness()
        .expect_err("max == 0 must fail brightness");
    assert_eq!(read_err.kind(), io::ErrorKind::InvalidData);
    server.join().expect("server thread");

    let display = Shared::new(0);
    let zero = External::new("DP-1".to_owned(), display, 0, 0);
    let level = zero.level();
    assert!(
        level.is_finite() && level == 0.0,
        "expected finite 0.0 level for max == 0, got {level}"
    );
}
