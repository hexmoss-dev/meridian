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

fn sample_playing(
    player: &str,
    title: &str,
    artist: &str,
    art_url: &str,
    playing: bool,
) -> Playing {
    Playing {
        player: player.to_owned(),
        title: title.to_owned(),
        artist: artist.to_owned(),
        art_url: art_url.to_owned(),
        playing,
        ..Playing::default()
    }
}

#[test]
fn paused_track_change_emits_song_osd_without_spurious_initial_or_pause_events() {
    let mut heard = None;

    // Initial player appearance must not emit a song OSD.
    let initial_playing = sample_playing(
        "org.mpris.MediaPlayer2.player",
        "Track A",
        "Artist",
        "",
        true,
    );
    assert_eq!(song_transition(&mut heard, &initial_playing), None);

    // Pausing the same track must not emit an OSD.
    let same_track_paused = sample_playing(
        "org.mpris.MediaPlayer2.player",
        "Track A",
        "Artist",
        "",
        false,
    );
    assert_eq!(song_transition(&mut heard, &same_track_paused), None);

    // Stepping Next/Previous while paused must emit Song::Plays so OSD shows the selected track.
    let next_track_paused = sample_playing(
        "org.mpris.MediaPlayer2.player",
        "Track B",
        "Artist",
        "",
        false,
    );
    assert_eq!(
        song_transition(&mut heard, &next_track_paused),
        Some(Song::Plays)
    );

    // Late cover art arriving for that paused track must emit Song::Covered.
    let next_track_covered = sample_playing(
        "org.mpris.MediaPlayer2.player",
        "Track B",
        "Artist",
        "file:///tmp/cover.png",
        false,
    );
    assert_eq!(
        song_transition(&mut heard, &next_track_covered),
        Some(Song::Covered)
    );

    // Empty title on a paused track change must not emit an OSD.
    let empty_title_paused =
        sample_playing("org.mpris.MediaPlayer2.player", "", "Artist", "", false);
    assert_eq!(song_transition(&mut heard, &empty_title_paused), None);

    // Resuming playback on the same track emits Song::Plays.
    let third_track_paused = sample_playing(
        "org.mpris.MediaPlayer2.player",
        "Track C",
        "Artist",
        "",
        false,
    );
    assert_eq!(
        song_transition(&mut heard, &third_track_paused),
        Some(Song::Plays)
    );
    let resumed_playing = sample_playing(
        "org.mpris.MediaPlayer2.player",
        "Track C",
        "Artist",
        "",
        true,
    );
    assert_eq!(
        song_transition(&mut heard, &resumed_playing),
        Some(Song::Plays)
    );

    // Switching to another player does not emit an OSD on first sight.
    let other_player = sample_playing("org.mpris.MediaPlayer2.other", "Other", "Band", "", false);
    assert_eq!(song_transition(&mut heard, &other_player), None);
}
