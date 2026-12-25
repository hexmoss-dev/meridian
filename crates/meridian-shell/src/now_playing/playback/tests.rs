use meridian_toolkit::{
    Context,
    surface::{Component, Surface, WindowOptions, window},
    testing::Driver,
};

use super::*;

const LONG_TITLE: &str =
    "A Very Long Track Title That Easily Exceeds The Now Playing Pill Width Limit";
const LONG_ARTIST: &str =
    "An Equally Long Artist Name That Also Exceeds The Now Playing Pill Width Limit";

struct Probe<F> {
    build: F,
    width: Option<f32>,
}

impl<F> Component for Probe<F>
where
    F: Fn() -> View<f32>,
{
    type Message = f32;

    fn update(&mut self, width: f32) {
        self.width = Some(width);
    }

    fn view(&self, _cx: &Context) -> Vec<Surface<f32>> {
        vec![window("probe", WindowOptions::default(), (self.build)())]
    }
}

fn measure_placed_width(surface_width: f32, build: impl Fn() -> View<f32> + 'static) -> f32 {
    let driver = Driver::with_size(surface_width, 100.0, |_| Probe { build, width: None });
    driver
        .with(|probe| probe.width)
        .expect("probe child must report its laid-out width")
}

#[test]
fn paused_pill_line_does_not_expand_child_into_marquee() {
    let widest = 170.0;
    let playing_width = measure_placed_width(400.0, move || {
        pill_line(
            label(LONG_TITLE)
                .ellipsize()
                .on_placed(|placed| placed.width)
                .into(),
            widest,
            true,
        )
    });
    assert!(
        playing_width > widest,
        "playing pill_line must wrap in marquee so long text extends past {widest}px (got {playing_width})"
    );

    let paused_width = measure_placed_width(400.0, move || {
        pill_line(
            label(LONG_TITLE)
                .ellipsize()
                .on_placed(|placed| placed.width)
                .into(),
            widest,
            false,
        )
    });
    assert!(
        paused_width <= widest + 0.5,
        "paused pill_line must cap child width to {widest}px without marquee (got {paused_width})"
    );
}

#[test]
fn paused_pill_words_caps_width_without_marquee_for_bar_and_dock() {
    for (size, widest) in [(Size::Bar, 180.0), (Size::Dock, 170.0)] {
        let wide_paused = measure_placed_width(400.0, move || {
            pill_words(LONG_TITLE, LONG_ARTIST, size, widest, false)
                .align(Align::Start, Align::Center)
                .on_placed(|placed| placed.width)
        });
        assert!(
            wide_paused > 0.0 && wide_paused <= widest + 0.5,
            "paused {size:?} long text width must stay within {widest}px (got {wide_paused})"
        );

        let short_paused = measure_placed_width(400.0, move || {
            pill_words("Hi", "", size, widest, false)
                .align(Align::Start, Align::Center)
                .on_placed(|placed| placed.width)
        });
        assert!(
            short_paused > 0.0 && short_paused < widest / 2.0,
            "paused {size:?} short text should keep natural width (got {short_paused})"
        );

        // A marquee measures zero minimum width; paused ellipsized labels keep a positive minimum.
        let squeezed_paused = measure_placed_width(100.0, move || {
            row![
                pill_words(LONG_TITLE, LONG_ARTIST, size, widest, false)
                    .on_placed(|placed| placed.width),
                empty().min_size(100.0, 10.0),
            ]
            .into()
        });
        assert!(
            squeezed_paused > 0.0,
            "paused {size:?} words must not use marquee (zero min-width gave {squeezed_paused})"
        );

        let squeezed_playing = measure_placed_width(100.0, move || {
            row![
                pill_words(LONG_TITLE, LONG_ARTIST, size, widest, true)
                    .on_placed(|placed| placed.width),
                empty().min_size(100.0, 10.0),
            ]
            .into()
        });
        assert!(
            squeezed_playing < 0.5,
            "playing {size:?} words should keep marquee behavior (got {squeezed_playing})"
        );
    }
}
