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
        Body::page(ToolkitPage::new(self.page.view(&self.ui)))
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
