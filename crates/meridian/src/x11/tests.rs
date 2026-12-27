use meridian_config::groups::{Antialiasing, Hinting};

use super::{menu_on_output, xsettings};
use crate::{
    geometry::{Logical, Rectangle},
    settings::{Desktop, ToolkitLook},
    xwayland::wm::{Asked, Setting},
};

fn told(scale: f64, desktop: &Desktop) -> std::collections::HashMap<String, Setting> {
    let Asked::Settings(settings) = xsettings(scale, desktop) else {
        panic!("settings");
    };
    settings.into_iter().collect()
}

#[test]
fn a_scale_of_one_and_a_half_is_told_as_dpi_and_a_whole_factor() {
    let told = told(1.5, &Desktop::default());
    assert_eq!(told["Xft/DPI"], Setting::Integer(147_456));
    assert_eq!(told["Gdk/WindowScalingFactor"], Setting::Integer(1));
    assert_eq!(told["Gdk/UnscaledDPI"], Setting::Integer(147_456));
    assert!(!told.contains_key("Net/ThemeName"));
}

#[test]
fn the_look_is_told_as_x11_toolkits_name_it() {
    let mut desktop = Desktop::default();
    desktop.animations.enabled = false;
    desktop.look.icon_theme = "Papirus".to_owned();
    desktop.look.cursor_theme = "Adwaita".to_owned();
    desktop.look.cursor_size = 24;
    desktop.look.toolkits = Some(ToolkitLook {
        theme: "Adwaita-dark".to_owned(),
        font: "Sans 11".to_owned(),
        antialiasing: Antialiasing::Subpixel,
        hinting: Hinting::Slight,
        text_scaling: 1.25,
        sound_theme: "freedesktop".to_owned(),
        event_sounds: true,
        button_layout: "close:".to_owned(),
    });
    let told = told(2.0, &desktop);
    let string = |value: &str| Setting::String(value.to_owned());
    assert_eq!(told["Net/ThemeName"], string("Adwaita-dark"));
    assert_eq!(told["Net/IconThemeName"], string("Papirus"));
    assert_eq!(told["Gtk/FontName"], string("Sans 11"));
    assert_eq!(told["Xft/Antialias"], Setting::Integer(1));
    assert_eq!(told["Xft/RGBA"], string("rgb"));
    assert_eq!(told["Xft/Hinting"], Setting::Integer(1));
    assert_eq!(told["Xft/HintStyle"], string("hintslight"));
    assert_eq!(told["Net/SoundThemeName"], string("freedesktop"));
    assert_eq!(told["Net/EnableEventSounds"], Setting::Integer(1));
    assert_eq!(told["Gtk/DecorationLayout"], string("close:"));
    assert_eq!(told["Gtk/EnableAnimations"], Setting::Integer(0));
    assert_eq!(told["Gtk/CursorThemeName"], string("Adwaita"));
    assert_eq!(told["Gtk/CursorThemeSize"], Setting::Integer(48));
    // Text a quarter larger, on windows scaled by two.
    assert_eq!(told["Xft/DPI"], Setting::Integer(245_760));
    assert_eq!(told["Gdk/UnscaledDPI"], Setting::Integer(122_880));
}

#[test]
fn waiting_x11_sockets_unregister_without_warning_when_client_connects() {
    use std::{
        sync::{Arc, Mutex},
        time::Duration,
    };

    use calloop::{EventLoop, LoopHandle, RegistrationToken};
    use rustix::pipe::{PipeFlags, pipe_with};
    use tracing::{Event, Level, Metadata, Subscriber, field::Visit, span};

    struct RecordWarnings(Arc<Mutex<Vec<String>>>);

    struct MessageVisitor(String);

    impl Visit for MessageVisitor {
        fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
            if field.name() == "message" {
                self.0 = format!("{value:?}");
            }
        }
    }

    impl Subscriber for RecordWarnings {
        fn enabled(&self, metadata: &Metadata<'_>) -> bool {
            *metadata.level() <= Level::WARN
        }

        fn new_span(&self, _span: &span::Attributes<'_>) -> span::Id {
            span::Id::from_u64(1)
        }

        fn record(&self, _span: &span::Id, _values: &span::Record<'_>) {}

        fn record_follows_from(&self, _span: &span::Id, _follows: &span::Id) {}

        fn event(&self, event: &Event<'_>) {
            let mut visitor = MessageVisitor(String::new());
            event.record(&mut visitor);
            self.0.lock().expect("lock warnings").push(visitor.0);
        }

        fn enter(&self, _span: &span::Id) {}

        fn exit(&self, _span: &span::Id) {}
    }

    struct WakeState {
        handle: LoopHandle<'static, Self>,
        waiting: Vec<RegistrationToken>,
        woke: bool,
    }

    let (read_a, write_a) = pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK).expect("pipe a");
    let (read_b, _write_b) = pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK).expect("pipe b");
    let mut event_loop: EventLoop<'static, WakeState> = EventLoop::try_new().expect("event loop");
    let handle = event_loop.handle();
    let waiting = super::watch_x11_sockets(&handle, &[read_a, read_b], |state| {
        state.handle.insert_idle(|state| {
            state.woke = true;
            for token in state.waiting.drain(..) {
                state.handle.remove(token);
            }
        });
    });
    let mut state = WakeState {
        handle,
        waiting,
        woke: false,
    };

    let warnings = Arc::new(Mutex::new(Vec::new()));
    let subscriber = RecordWarnings(Arc::clone(&warnings));
    tracing::subscriber::with_default(subscriber, || {
        rustix::io::write(&write_a, b"x").expect("signal socket readiness");
        event_loop
            .dispatch(Some(Duration::from_millis(50)), &mut state)
            .expect("dispatch");
    });

    assert!(state.woke, "connecting client must trigger idle start");
    let recorded = warnings.lock().expect("lock warnings");
    assert!(
        recorded.is_empty(),
        "unregistering waiting X11 sockets must not log calloop warnings: {recorded:?}"
    );
}

#[test]
fn menu_on_output_matches_partial_overlap_across_edges() {
    let rect = |x, y, w, h| Rectangle::<i32, Logical>::new((x, y).into(), (w, h).into());
    let output_0 = rect(0, 0, 1280, 720);
    let output_1 = rect(1280, 0, 1280, 720);

    // Origin left of output 0 but extending onto it.
    assert!(menu_on_output(output_0, rect(-40, 100, 200, 120)));
    // Origin on output 0 straddling into output 1.
    assert!(menu_on_output(output_1, rect(1200, 100, 200, 120)));
    // Completely outside output 0.
    assert!(!menu_on_output(output_0, rect(1280, 100, 200, 120)));
}
