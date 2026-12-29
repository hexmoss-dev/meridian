use meridian_toolkit::{App, Body, Context, Page as ToolkitPage, testing::AppDriver};

use super::*;
use crate::bus::owned;

struct SoundHarness {
    page: Sound,
    ui: Ui,
}

impl App for SoundHarness {
    type Message = Shown;

    fn update(&mut self, message: Self::Message) {
        self.page.update(&self.ui, &message);
    }

    fn body(&self, _cx: &Context) -> Body<Self::Message> {
        Body::page(ToolkitPage::new(self.page.view(&self.ui))).over(self.page.dialog(&self.ui))
    }
}

#[test]
fn sound_ready_applies_owner_audio_and_themes_atomically() {
    let mut app = AppDriver::new(|sender| SoundHarness {
        page: Sound {
            sender,
            catalog: AppCatalog::new(),
            audio: Properties::new(),
            owner: None,
            loaded: false,
            themes: Vec::new(),
            theme: String::new(),
            shown: false,
            levels: (0.0, 0.0),
            moved: SliderHolds::default(),
            slider_pace: SliderPace::default(),
            slider_flush: None,
            audio_queue: CallQueue::new(),
            testing: false,
            apps: false,
            installed: None,
            preview: None,
            icons: RefCell::default(),
        },
        ui: Ui::default(),
    });
    assert!(!app.shows(&tr!("no-audio-devices")));
    assert!(!app.shows(&tr!("sound-service-unavailable")));

    let mut audio = Properties::new();
    audio.insert("Available".to_owned(), owned(true));
    audio.insert(
        "Outputs".to_owned(),
        owned(vec![("desk".to_owned(), "Desk Speakers".to_owned())]),
    );
    audio.insert("DefaultOutput".to_owned(), owned("desk"));
    audio.insert("Volume".to_owned(), owned(0.5_f64));
    audio.insert("Muted".to_owned(), owned(false));
    app.send(Shown::Sound(Message::Ready(Rc::new(Initial {
        owner: Some(":1.42".to_owned()),
        audio,
        themes: vec![Theme {
            id: "ocean".to_owned(),
            name: "Ocean".to_owned(),
        }],
    }))));

    assert!(app.with(|h| h.page.loaded && h.page.themes.len() == 1));
    assert!(app.shows("Output"));
    assert!(app.shows("Desk Speakers"));
    assert!(app.shows("Apps"));
}

struct AppRowHarness {
    page: Sound,
    ui: Ui,
    playing: Playing,
    devices: Vec<(String, String)>,
    placed: Rc<std::cell::Cell<Option<meridian_toolkit::Placed>>>,
}

impl App for AppRowHarness {
    type Message = Shown;

    fn update(&mut self, message: Self::Message) {
        if let Shown::Choose(run) = message {
            run();
        } else {
            self.page.update(&self.ui, &message);
        }
    }

    fn body(&self, _cx: &Context) -> Body<Self::Message> {
        let placed = Rc::clone(&self.placed);
        let app_icon = meridian_desktop::Icon::Named("audio-x-generic".to_owned());
        let row = self
            .page
            .app_row(&self.ui, &OUTPUT, &self.playing, &app_icon, &self.devices)
            .on_placed(move |rect| {
                let placed = Rc::clone(&placed);
                Shown::Choose(Rc::new(move || placed.set(Some(rect))))
            });
        Body::page(ToolkitPage::new(
            meridian_toolkit::column![meridian_toolkit::card_list([row])]
                .align(Align::Fill, Align::Start),
        ))
    }
}

#[test]
fn narrow_apps_dialog_fits_within_sheet_without_overflow() {
    let playing = (
        1_u32,
        "Music Player".to_owned(),
        "audio-x-generic".to_owned(),
        "org.example.Music".to_owned(),
        0.75_f64,
        false,
        "desk".to_owned(),
    );
    let devices = vec![("desk".to_owned(), "Desk Speakers".to_owned())];
    let placed = Rc::new(std::cell::Cell::new(None));
    let captured = Rc::clone(&placed);
    let mut app = AppDriver::with_size(360.0, 640.0, move |sender| AppRowHarness {
        page: Sound {
            sender,
            catalog: AppCatalog::new(),
            audio: Properties::new(),
            owner: Some(":1.42".to_owned()),
            loaded: true,
            themes: Vec::new(),
            theme: String::new(),
            shown: true,
            levels: (0.0, 0.0),
            moved: SliderHolds::default(),
            slider_pace: SliderPace::default(),
            slider_flush: None,
            audio_queue: CallQueue::new(),
            testing: false,
            apps: true,
            installed: Some(std::sync::Arc::from([])),
            preview: None,
            icons: RefCell::default(),
        },
        ui: Ui::default(),
        playing,
        devices,
        placed: captured,
    });
    app.settle();

    assert!(app.shows("Music Player"));
    assert!(app.shows("Desk Speakers"));
    let rect = placed.get().expect("app row placed");
    assert!(
        rect.width <= 360.5,
        "narrow app row overflowed 360px width: placed width = {}",
        rect.width
    );
    assert!(
        rect.height >= 76.0,
        "narrow app row should stack controls onto two lines (height = {})",
        rect.height
    );
    // Slider sits on the second line leaving room inside 360 px for the device chooser.
    let slider = app
        .drawn_backgrounds()
        .into_iter()
        .find(|bg| bg.rect.height > 2.0 && bg.rect.height <= 12.0 && bg.rect.width >= 40.0)
        .expect("volume slider track background");
    assert!(
        slider.rect.y >= 40.0,
        "narrow slider should sit on second row, got y = {}",
        slider.rect.y
    );
    assert!(
        slider.rect.x + slider.rect.width <= 240.0,
        "narrow slider left no room for device chooser inside 360px (slider right = {})",
        slider.rect.x + slider.rect.width
    );

    app.resize(640.0, 640.0);
    app.settle();
    let wide = placed.get().expect("wide app row placed");
    assert!(
        wide.height < rect.height,
        "wide single-line row ({}) should be shorter than narrow two-line row ({})",
        wide.height,
        rect.height
    );
}

#[test]
fn apps_dialog_displays_localized_desktop_name_and_falls_back_to_raw_name() {
    use std::path::Path;

    use meridian_desktop::{DesktopEntry, KeyFile};

    let pulse = DesktopEntry::of(
        "org.hexmoss.Pulse.desktop",
        Path::new("/usr/share/applications/org.hexmoss.Pulse.desktop"),
        KeyFile::parse(
            "[Desktop Entry]\nType=Application\nName=Pulse\nExec=/usr/bin/meridian-pulse\nIcon=org.hexmoss.Pulse\n",
        ),
    )
    .expect("desktop entry");
    let expected = pulse.name();

    let mut audio = Properties::new();
    audio.insert("Available".to_owned(), owned(true));
    audio.insert("HasInput".to_owned(), owned(true));
    audio.insert(
        "Outputs".to_owned(),
        owned(vec![("desk".to_owned(), "Desk Speakers".to_owned())]),
    );
    audio.insert(
        "Inputs".to_owned(),
        owned(vec![("mic".to_owned(), "Built-in Mic".to_owned())]),
    );
    audio.insert(
        "Streams".to_owned(),
        owned(vec![
            (
                1_u32,
                "pulse".to_owned(),
                String::new(),
                "org.hexmoss.Pulse".to_owned(),
                0.75_f64,
                false,
                "desk".to_owned(),
            ),
            (
                2_u32,
                "custom-synth".to_owned(),
                String::new(),
                "unknown-synth".to_owned(),
                0.5_f64,
                false,
                "desk".to_owned(),
            ),
        ]),
    );
    audio.insert(
        "RecordingStreams".to_owned(),
        owned(vec![(
            3_u32,
            "pulse".to_owned(),
            String::new(),
            "pulse".to_owned(),
            0.8_f64,
            false,
            "mic".to_owned(),
        )]),
    );

    let mut app = AppDriver::with_size(720.0, 640.0, move |sender| SoundHarness {
        page: Sound {
            sender,
            catalog: AppCatalog::new(),
            audio,
            owner: Some(":1.42".to_owned()),
            loaded: true,
            themes: Vec::new(),
            theme: String::new(),
            shown: true,
            levels: (0.0, 0.0),
            moved: SliderHolds::default(),
            slider_pace: SliderPace::default(),
            slider_flush: None,
            audio_queue: CallQueue::new(),
            testing: false,
            apps: true,
            installed: Some(std::sync::Arc::from([pulse])),
            preview: None,
            icons: RefCell::default(),
        },
        ui: Ui::default(),
    });
    app.settle();

    assert!(
        app.shows(&expected),
        "apps dialog must show localized desktop entry Name ({expected:?})"
    );
    assert!(
        !app.shows("pulse"),
        "apps dialog must not display raw lowercase PipeWire name when desktop entry matches"
    );
    assert!(
        app.shows("custom-synth"),
        "apps dialog must fall back to raw PipeWire name when no desktop entry matches"
    );
}
