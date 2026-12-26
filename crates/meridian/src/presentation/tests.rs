use super::*;

const PERIOD: Duration = Duration::from_micros(16_667);
const FLIPPED: Kind = Kind::Vsync.union(Kind::HwClock).union(Kind::HwCompletion);

#[test]
fn a_frame_flipped_at_a_fixed_rate_is_told_on_its_grid_from_the_third_version() {
    assert_eq!(
        rate(Refresh::Fixed(PERIOD), FLIPPED, false, 3),
        Kind::FixedRate
    );
    assert_eq!(
        rate(Refresh::Fixed(PERIOD), FLIPPED, false, 2),
        Kind::empty()
    );
}

#[test]
fn where_the_rate_varies_only_the_surfaces_it_follows_are_told_they_set_it() {
    let variable = Refresh::Variable(PERIOD);
    assert_eq!(rate(variable, FLIPPED, true, 3), Kind::VariableRate);
    assert_eq!(rate(variable, FLIPPED, false, 3), Kind::empty());
    assert_eq!(rate(variable, FLIPPED, true, 2), Kind::empty());
}

#[test]
fn where_the_rate_varies_the_surfaces_it_follows_are_told_no_period() {
    let variable = Refresh::Variable(PERIOD);
    assert_eq!(told_period(variable, true, 3), Duration::ZERO);
    assert_eq!(told_period(variable, false, 3), PERIOD);
    assert_eq!(told_period(variable, false, 1), Duration::ZERO);
    assert_eq!(told_period(Refresh::Fixed(PERIOD), true, 3), PERIOD);
}

#[test]
fn a_frame_torn_in_or_only_foreseen_is_told_at_no_rate() {
    let torn = FLIPPED - Kind::Vsync;
    assert_eq!(rate(Refresh::Fixed(PERIOD), torn, false, 3), Kind::empty());
    assert_eq!(
        rate(Refresh::Variable(PERIOD), torn, true, 3),
        Kind::empty()
    );
    assert_eq!(
        rate(Refresh::Fixed(PERIOD), Kind::empty(), false, 3),
        Kind::empty()
    );
}

use std::{os::unix::net::UnixStream, sync::mpsc, thread, time::Instant};

use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_compositor::WlCompositor, wl_registry::WlRegistry, wl_surface::WlSurface},
};
use wayland_protocols::wp::presentation_time::client::{
    wp_presentation::WpPresentation,
    wp_presentation_feedback::{self, WpPresentationFeedback},
};

#[derive(Default)]
struct FeedbackClient {
    discarded: usize,
}

impl Dispatch<WlRegistry, GlobalListContents> for FeedbackClient {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wayland_client::protocol::wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

macro_rules! noop_feedback_dispatch {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl Dispatch<$ty, ()> for FeedbackClient {
                fn event(
                    _: &mut Self,
                    _: &$ty,
                    _: <$ty as Proxy>::Event,
                    (): &(),
                    _: &Connection,
                    _: &QueueHandle<Self>,
                ) {
                }
            }
        )+
    };
}

noop_feedback_dispatch!(WlCompositor, WlSurface, WpPresentation);

impl Dispatch<WpPresentationFeedback, ()> for FeedbackClient {
    fn event(
        data: &mut Self,
        _: &WpPresentationFeedback,
        event: wp_presentation_feedback::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(event, wp_presentation_feedback::Event::Discarded) {
            data.discarded += 1;
        }
    }
}

#[test]
fn pending_feedbacks_are_capped_and_excess_callbacks_are_discarded() {
    let (mut event_loop, mut state) =
        crate::outputs::tests::headless_state_with(1, (128, 128), false);
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);

    let (done_tx, done_rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("connect");
        let (globals, mut queue) = registry_queue_init::<FeedbackClient>(&conn).expect("init");
        let qh = queue.handle();
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("compositor");
        let presentation: WpPresentation = globals.bind(&qh, 1..=2, ()).expect("presentation");
        let surface = compositor.create_surface(&qh, ());
        let _feedbacks: Vec<_> = (0..70)
            .map(|_| presentation.feedback(&surface, &qh, ()))
            .collect();
        let mut data = FeedbackClient::default();
        queue.roundtrip(&mut data).expect("roundtrip");
        let _ = done_tx.send(data.discarded);
    });

    let deadline = Instant::now() + Duration::from_secs(5);
    let discarded = loop {
        if let Ok(count) = done_rx.try_recv() {
            break count;
        }
        assert!(Instant::now() < deadline, "timed out");
        state
            .turn(&mut event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
    };
    worker.join().expect("worker");
    assert_eq!(
        discarded, 6,
        "excess pending presentation feedbacks past 64 must be immediately discarded"
    );
}
