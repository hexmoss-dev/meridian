//! Now Playing drawn by Meridian's toolkit: what plays followed, its cover
//! decoded off-thread at display scale with seamless transitions, smooth
//! scrubbing, responsive controls, and the pill and card that show it.

use std::{
    rc::Rc,
    time::{Duration, Instant},
};

use meridian_locale::tr;
use meridian_mpris::{Listed, Players, Playing};
use meridian_toolkit::{
    Align, Axis, Display, Font, Image, Insets, Paint, Sender, Spring, Timer, View, Widget,
    WidgetAccess, WidgetInput, WidgetLayout, WidgetLook, WidgetMotion,
    canvas::{Filter, Sine},
    column, empty, fitted_image, icon, image, label, marquee, overlay, paint, row, scroll, slider,
    stack,
    style::Color,
    surface::{Output, WidgetMaterial},
    symbol,
};

use super::{
    Look, Size,
    cover_slot::{CoverDecision, CoverSlot},
    time,
    timeline::Timeline,
};
use crate::{apps, cover};

const CARD_COVER: f32 = 280.0;
const CARD_COVER_RADIUS: f32 = 14.0;
/// Logical upper bound for pill and Control Center tile covers that share the
/// pre-downscaled small bitmap.
const SMALL_COVER_LOGICAL: f32 = 48.0;
const SMALL_COVER_THRESHOLD: f32 = 64.0;
const CARD_SPACING: f32 = 10.0;
const CARD_TITLE_FONT: Font = Font::HEADING.size(13.2);
const DIM: f32 = 0.7;
const TIMES_FONT: Font = Font::SMALL.tabular();
const BUTTON: f32 = 36.0;
const PLAY_BUTTON: f32 = 48.0;
const BUTTON_ICON: f32 = 16.0;
const BUTTONS_SPACING: f32 = 12.0;
const PLAYER_HEIGHT: f32 = 32.0;
const PLAYER_ICON: f32 = 16.0;
const PLAYER_ICON_GAP: f32 = 6.0;
const PLAYER_PADDING: Insets = Insets {
    top: 4.0,
    right: 12.0,
    bottom: 4.0,
    left: 12.0,
};
const PLAYER_TOUCH_SLOP: Insets = Insets {
    top: 4.0,
    right: 2.0,
    bottom: 4.0,
    left: 2.0,
};
const PLAYERS_SPACING: f32 = 6.0;
const SINGLE_CHIP_TEXT_MAX: f32 = 216.0;
const MULTI_CHIP_TEXT_MAX: f32 = 148.0;
/// How often the open card polls player position while playing, in seconds.
const ASK_EVERY: u32 = 5;
/// Grace window holding the previous cover when the same player briefly emits
/// an empty `mpris:artUrl` while switching tracks.
const EMPTY_ART_GRACE: Duration = Duration::from_millis(400);
/// Expiry for optimistic play/pause UI state if the player does not confirm.
const OPTIMISTIC_PLAY_TTL: Duration = Duration::from_millis(1500);
const PILL_SPACING: f32 = 8.0;
const LINE_SPACING: f32 = 6.0;
const ON_LIGHT: Color = [0.11, 0.11, 0.11, 1.0];
const ON_DARK: Color = [1.0, 1.0, 1.0, 1.0];
const RESTING: f32 = 0.18;
const PLAYING: f32 = 0.65;
const SWING: f32 = 0.35;
const WAVES: [(f32, f32, f32); 3] = [(7.3, 1.0, 1.7), (11.1, 0.6, 0.9), (17.9, 0.3, 2.3)];
const LAG: f32 = 0.093;
const COVER_BACKDROP: Filter = Filter {
    blur: 24.0,
    brightness: 0.52,
    saturation: 1.2,
};
const COVER_BACKDROP_SCALE: f32 = 1.15;

/// What Now Playing hears.
#[derive(Debug, Clone)]
pub enum Event {
    /// The players changed.
    Changed,
    /// Off-thread cover decode finished for `(generation, decoded_card_px)`.
    CoverLoaded(u64, u32, Option<cover::LoadedCover>),
    /// Deferred clear timer expired for `generation` while `art_url` stayed empty.
    ClearCover(u64),
    /// Where in the song the player said it is, in microseconds, tagged with
    /// the timeline generation that requested it.
    Position(u64, Option<i64>),
    /// A second went by while the card is open.
    Tick,
    /// Reverts unconfirmed optimistic playback toggle.
    ClearOptimistic(u64),
    Act(Action),
}

/// What the card's buttons, seek bar and cover ask of the player shown.
#[derive(Debug, Clone)]
pub enum Action {
    Previous,
    PlayPause,
    Next,
    Shuffle(bool),
    /// Repeats the next way: none, the playlist, the song.
    Repeat,
    /// Goes to a share of the song, still held there or let go.
    Seek(f32, bool),
    Choose(String),
    Raise,
}

/// What became of the song the player shown plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Song {
    /// Another track is selected, or playback resumes after a pause.
    Plays,
    /// Its cover came, or changed.
    Covered,
}

#[derive(Debug, PartialEq, Eq)]
struct Heard {
    player: String,
    title: String,
    artist: String,
    art_url: String,
    playing: bool,
}

fn song_transition(heard: &mut Option<Heard>, playing: &Playing) -> Option<Song> {
    let before = heard.replace(Heard {
        player: playing.player.clone(),
        title: playing.title.clone(),
        artist: playing.artist.clone(),
        art_url: playing.art_url.clone(),
        playing: playing.playing,
    });
    let now = heard.as_ref()?;
    let before = before.filter(|before| before.player == now.player)?;
    let other = (&before.title, &before.artist) != (&now.title, &now.artist);
    if (other && !now.title.is_empty()) || (now.playing && !before.playing) {
        Some(Song::Plays)
    } else if !other && before.art_url != now.art_url {
        Some(Song::Covered)
    } else {
        None
    }
}

struct CoverImages {
    card: Image,
    small: Image,
    framed: bool,
}

/// What Now Playing shows wherever it is drawn, followed as it changes,
/// for a component whose messages wrap its events.
pub struct Playback<M> {
    players: Rc<Players>,
    display: Display,
    sender: Sender<M>,
    wrap: fn(Event) -> M,
    following: u64,
    playing: Option<Playing>,
    heard: Option<Heard>,
    listed: Vec<Listed>,
    scale: f32,
    covers: CoverSlot<CoverImages>,
    fetching: Option<meridian_loop::Task>,
    clear_timer: Option<Timer>,
    timeline: Timeline,
    position_task: Option<meridian_loop::Task>,
    optimistic_play: Option<(String, bool, u64)>,
    optimistic_gen: u64,
    optimistic_timer: Option<Timer>,
    open: bool,
    ticking: Option<Timer>,
    ticks: u32,
}

impl<M: Clone + 'static> Playback<M> {
    pub fn new(
        players: &Rc<Players>,
        display: &Display,
        sender: &Sender<M>,
        wrap: fn(Event) -> M,
    ) -> Self {
        let following = {
            let sender = sender.clone();
            players.follow(move || sender.send(wrap(Event::Changed)))
        };
        let scale = cover::scale_of(&display.outputs());
        let mut playback = Self {
            players: Rc::clone(players),
            display: display.clone(),
            sender: sender.clone(),
            wrap,
            following,
            playing: None,
            heard: None,
            listed: Vec::new(),
            scale,
            covers: CoverSlot::default(),
            fetching: None,
            clear_timer: None,
            timeline: Timeline::new(Instant::now()),
            position_task: None,
            optimistic_play: None,
            optimistic_gen: 0,
            optimistic_timer: None,
            open: false,
            ticking: None,
            ticks: 0,
        };
        playback.changed();
        playback
    }

    /// What the player shown plays, while there is one.
    pub fn playing(&self) -> Option<&Playing> {
        self.playing.as_ref()
    }

    /// Effective playing state, reflecting optimistic Play/Pause feedback
    /// before D-Bus confirms.
    pub fn is_playing(&self) -> bool {
        let Some(playing) = self.playing.as_ref() else {
            return false;
        };
        if let Some((ref player, state, _)) = self.optimistic_play
            && *player == playing.player
        {
            return state;
        }
        playing.playing
    }

    /// Whether something plays to show, or `look` shows Now Playing anyway.
    pub fn shows(&self, look: Look) -> bool {
        self.playing.is_some() || look.always_shown
    }

    /// Updates the display scale factor used for cover art decoding.
    pub fn set_outputs(&mut self, outputs: &[Output]) {
        let next = cover::scale_of(outputs);
        if (next - self.scale).abs() < 0.01 {
            return;
        }
        self.scale = next;
        let (card_px, small_px) = self.cover_targets();
        let decision = self.covers.on_scale_changed(card_px, small_px);
        self.apply_cover_decision(decision);
    }

    /// Takes what was heard, and tells what became of the song shown once
    /// the players changed.
    pub fn update(&mut self, event: Event) -> Option<Song> {
        match event {
            Event::Changed => return self.changed(),
            Event::CoverLoaded(generation, decoded_card_px, loaded) => {
                self.cover_loaded(generation, decoded_card_px, loaded);
            }
            Event::ClearCover(generation) => {
                if self.covers.finish_clear(generation) {
                    self.clear_timer = None;
                }
            }
            Event::Position(generation, Some(position)) => {
                self.position_task = None;
                self.timeline
                    .on_position_reply(generation, position, Instant::now());
            }
            Event::Position(_, None) => {
                self.position_task = None;
            }
            Event::Tick => {
                self.ticks += 1;
                if self.ticks.is_multiple_of(ASK_EVERY) && self.timeline.should_poll(Instant::now())
                {
                    self.ask_position();
                }
            }
            Event::ClearOptimistic(generation) => {
                if self
                    .optimistic_play
                    .as_ref()
                    .is_some_and(|(_, _, rev)| *rev == generation)
                {
                    self.optimistic_play = None;
                    self.optimistic_timer = None;
                    self.timeline.set_optimistic_playing(None, Instant::now());
                    self.sync_ticking();
                }
            }
            Event::Act(action) => self.act(action),
        }
        None
    }

    /// The card opened: where the player is is asked now and again, and
    /// shown going on each second while playing.
    pub fn opened(&mut self) {
        self.open = true;
        self.ask_position();
        self.sync_ticking();
    }

    pub fn closed(&mut self) {
        self.open = false;
        self.ticking = None;
        self.position_task = None;
        self.timeline.cancel_scrub();
    }

    fn cover_targets(&self) -> (u32, u32) {
        (
            cover::target_pixels(CARD_COVER, self.scale),
            cover::target_pixels(SMALL_COVER_LOGICAL, self.scale),
        )
    }

    fn sync_ticking(&mut self) {
        if self.open && self.is_playing() {
            if self.ticking.is_none() {
                self.ticks = 0;
                self.ticking = Some(
                    self.sender
                        .every(Duration::from_secs(1), (self.wrap)(Event::Tick)),
                );
            }
        } else {
            self.ticking = None;
        }
    }

    fn changed(&mut self) -> Option<Song> {
        let now = Instant::now();
        let playing = self.players.shown();
        let went_on = playing.as_ref().and_then(|playing| self.went_on(playing));
        self.reconcile_optimistic(playing.as_ref());

        let prev_gen = self.timeline.position_gen();
        let need_poll = self.timeline.on_player_changed(
            playing.as_ref(),
            self.players.jumps(),
            self.players.seeked_position(),
            self.open,
            now,
        );
        self.listed = self.players.list();

        let (player_name, entry, url, track_key) = playing
            .as_ref()
            .map(|p| {
                (
                    p.cover_peer().to_owned(),
                    p.desktop_entry.clone(),
                    p.art_url.clone(),
                    format!("{}\0{}\0{}", p.track_id, p.title, p.artist),
                )
            })
            .unwrap_or_default();
        self.playing = playing;
        self.timeline.set_optimistic_playing(
            self.optimistic_play.as_ref().map(|(_, state, _)| *state),
            now,
        );
        self.sync_ticking();
        if need_poll {
            self.ask_position();
        } else if self.timeline.position_gen() != prev_gen {
            self.position_task = None;
        }
        let (card_px, small_px) = self.cover_targets();
        let decision = self
            .covers
            .sync(&player_name, &entry, &url, &track_key, card_px, small_px);
        self.apply_cover_decision(decision);
        went_on
    }

    fn reconcile_optimistic(&mut self, playing: Option<&Playing>) {
        let clear = match (&self.optimistic_play, playing) {
            (Some((opt_player, opt_state, _)), Some(current)) => {
                let prev_playing = self.playing.as_ref().map(|p| p.playing);
                current.player != *opt_player
                    || current.playing == *opt_state
                    || prev_playing.is_some_and(|prev| prev != current.playing)
            }
            (Some(_), None) => true,
            (None, _) => false,
        };
        if clear {
            self.optimistic_play = None;
            self.optimistic_timer = None;
        }
    }

    fn apply_cover_decision(&mut self, decision: CoverDecision) {
        match decision {
            CoverDecision::Keep => {}
            CoverDecision::Cleared => {
                self.fetching = None;
                self.clear_timer = None;
            }
            CoverDecision::ScheduleClear { generation } => {
                self.fetching = None;
                self.clear_timer = Some(
                    self.sender
                        .after(EMPTY_ART_GRACE, (self.wrap)(Event::ClearCover(generation))),
                );
            }
            CoverDecision::Load {
                generation,
                url,
                entry,
                player,
                card_px,
                small_px,
            } => {
                self.clear_timer = None;
                let (sender, wrap) = (self.sender.clone(), self.wrap);
                self.fetching = Some(meridian_loop::Task::start(async move {
                    let loaded =
                        cover::load_playback(&url, &entry, &player, card_px, small_px).await;
                    sender.send(wrap(Event::CoverLoaded(generation, card_px, loaded)));
                }));
            }
        }
    }

    fn cover_loaded(
        &mut self,
        generation: u64,
        decoded_card_px: u32,
        loaded: Option<cover::LoadedCover>,
    ) {
        let uploaded = loaded.and_then(|cover| {
            let card = cover.card.upload(&self.display)?;
            let small = cover
                .small
                .and_then(|bmp| bmp.upload(&self.display))
                .unwrap_or_else(|| card.clone());
            Some((
                CoverImages {
                    card,
                    small,
                    framed: cover.framed,
                },
                cover.color,
            ))
        });
        if self
            .covers
            .finish_load(generation, decoded_card_px, uploaded)
        {
            self.fetching = None;
        }
    }

    fn went_on(&mut self, playing: &Playing) -> Option<Song> {
        song_transition(&mut self.heard, playing)
    }

    fn ask_position(&mut self) {
        let generation = self.timeline.position_gen();
        let (players, sender, wrap) = (Rc::clone(&self.players), self.sender.clone(), self.wrap);
        self.position_task = Some(meridian_loop::Task::start(async move {
            let position = players.position().await;
            sender.send(wrap(Event::Position(generation, position)));
        }));
    }

    fn act(&mut self, action: Action) {
        let now = Instant::now();
        match action {
            Action::Previous => {
                if self.playing.as_ref().is_some_and(|p| p.can_go_previous) {
                    self.timeline.on_skip(now);
                    self.position_task = None;
                    self.players.call("Previous");
                }
            }
            Action::PlayPause => self.toggle_play_pause(now),
            Action::Next => {
                if self.playing.as_ref().is_some_and(|p| p.can_go_next) {
                    self.timeline.on_skip(now);
                    self.position_task = None;
                    self.players.call("Next");
                }
            }
            Action::Shuffle(shuffle) => self.players.set_shuffle(shuffle),
            Action::Repeat => {
                let repeat = self
                    .playing
                    .as_ref()
                    .and_then(|playing| playing.repeat.as_deref());
                self.players.set_repeat(match repeat {
                    Some("None") => "Playlist",
                    Some("Playlist") => "Track",
                    _ => "None",
                });
            }
            Action::Seek(share, held) => {
                let can_seek = self.playing.as_ref().is_some_and(|p| p.can_seek);
                if let Some(target_us) = self.timeline.on_seek(share, held, can_seek, now) {
                    self.position_task = None;
                    self.players.seek_to(target_us);
                }
            }
            Action::Choose(player) => self.players.choose(&player),
            Action::Raise => {
                if self.playing.as_ref().is_some_and(|p| p.can_raise) {
                    self.players.raise();
                }
            }
        }
    }

    fn toggle_play_pause(&mut self, now: Instant) {
        let Some(playing) = self.playing.as_ref().filter(|p| p.can_play_pause) else {
            return;
        };
        let next = !self.is_playing();
        self.optimistic_gen = self.optimistic_gen.wrapping_add(1);
        let generation = self.optimistic_gen;
        self.optimistic_play = Some((playing.player.clone(), next, generation));
        self.optimistic_timer = Some(self.sender.after(
            OPTIMISTIC_PLAY_TTL,
            (self.wrap)(Event::ClearOptimistic(generation)),
        ));
        self.timeline.set_optimistic_playing(Some(next), now);
        self.position_task = None;
        self.sync_ticking();
        self.players.call("PlayPause");
    }

    fn tint(&self, look: Look) -> Option<Color> {
        self.covers
            .active()
            .and_then(|cover| cover.color)
            .filter(|_| look.cover_color)
    }

    fn act_on(&self, action: Action) -> M {
        (self.wrap)(Event::Act(action))
    }

    /// The cover `size` across, as round as `radius`, or the icon for none
    /// `blank` across.
    pub fn cover_view(&self, size: f32, radius: f32, blank: f32) -> View<M> {
        let active = self.covers.active();
        let key = active.map(|cover| cover.generation);
        let shown: View<M> = match active {
            Some(cover) if size > SMALL_COVER_THRESHOLD && cover.payload.framed => overlay![
                image(&cover.payload.small)
                    .scale(COVER_BACKDROP_SCALE)
                    .filter(COVER_BACKDROP),
                fitted_image(&cover.payload.card),
            ]
            .into(),
            Some(cover) if size > SMALL_COVER_THRESHOLD => image(&cover.payload.card),
            Some(cover) => image(&cover.payload.small),
            None => icon(cover::NO_COVER, blank)
                .align(Align::Center, Align::Center)
                .into(),
        };
        stack(key, [shown.key(key)])
            .crossfade(Spring::QUICK)
            .min_size(size, size)
            .radius(radius)
            .clip()
            .background(paint::GLASS_CONTROL)
            .into()
    }

    /// The pill, `height` tall, as `look` and where it is say: the cover,
    /// the song and the artist sliding while playing when too long, and the
    /// bars, on the cover's color.
    pub fn pill(&self, look: Look, size: Size, height: f32) -> View<M> {
        let playing = self.playing.as_ref();
        let title = playing.map_or_else(|| tr!("not-playing"), |playing| playing.title.clone());
        let artist = playing.map_or("", |playing| playing.artist.as_str());
        let (inset, (left, right), widest) = match size {
            Size::Bar => (6.0, (3.0, 10.0), 180.0),
            Size::Dock => (12.0, (6.0, 14.0), 170.0),
        };
        let cover_size = (height - inset).max(0.0);
        let rounding = meridian_toolkit::style::control_radius;
        let cover = self.cover_view(cover_size, rounding(cover_size), cover_size / 2.0);
        let words = pill_words(&title, artist, size, widest, self.is_playing());
        let mut parts = vec![
            cover.align(Align::Start, Align::Center),
            words.align(Align::Start, Align::Center),
        ];
        if look.visualizer {
            parts.push(bars(size, self.is_playing()).align(Align::Start, Align::Center));
        }
        let tint = self.tint(look);
        let content = row(parts).spacing(PILL_SPACING).margin(Insets {
            left,
            right,
            ..Insets::default()
        });
        let content = match tint {
            Some(color) if cover::reads_dark(color) => content.foreground(ON_LIGHT),
            Some(_) => content.foreground(ON_DARK),
            None => content,
        };
        let [red, green, blue, _] = self.covers.last_color();
        let background = empty()
            .radius(rounding(height))
            .background(tint.unwrap_or([red, green, blue, 0.0]))
            .color_transition(Spring::SMOOTH);
        overlay![background, content].min_size(0.0, height).into()
    }

    /// The card: the cover large, the song, where in it the player is, the
    /// buttons, and the players to choose from.
    pub fn card(&self) -> View<M> {
        let shown = self.playing.clone().unwrap_or_default();
        let title = self
            .playing
            .as_ref()
            .map_or_else(|| tr!("not-playing"), |playing| playing.title.clone());
        let mut cover = self
            .cover_view(CARD_COVER, CARD_COVER_RADIUS, CARD_COVER / 3.0)
            .align(Align::Center, Align::Start);
        if shown.can_raise {
            cover = cover.on_press(self.act_on(Action::Raise));
        }
        column![
            cover,
            label(title)
                .font(CARD_TITLE_FONT)
                .ellipsize()
                .max_text_width(CARD_COVER)
                .align(Align::Start, Align::Center),
            label(shown.artist.clone())
                .ellipsize()
                .max_text_width(CARD_COVER)
                .opacity(DIM)
                .align(Align::Start, Align::Center),
            self.seek_part(&shown),
            self.buttons(&shown),
            self.choices(&shown),
        ]
        .spacing(CARD_SPACING)
        .min_size(CARD_COVER, 0.0)
        .max_width(CARD_COVER)
        .into()
    }

    fn seek_part(&self, shown: &Playing) -> View<M> {
        let (now, length, share) = self.timeline.displayed(Instant::now());
        let wrap = self.wrap;
        let seek = slider(share, move |share, held| {
            wrap(Event::Act(Action::Seek(share, held)))
        })
        .enabled(length > 0 && shown.can_seek);
        let remaining = if length > 0 {
            format!("-{}", time(length - now))
        } else {
            String::new()
        };
        let times = row![
            label(time(now))
                .font(TIMES_FONT)
                .expand_width()
                .align(Align::Start, Align::Center),
            label(remaining)
                .font(TIMES_FONT)
                .align(Align::End, Align::Center),
        ]
        .opacity(DIM);
        column![seek, times].into()
    }

    fn buttons(&self, shown: &Playing) -> View<M> {
        let button = |name: &str, said: String, size: f32, action: Action| {
            overlay![symbol(name, BUTTON_ICON).align(Align::Center, Align::Center)]
                .min_size(size, size)
                .radius(meridian_toolkit::style::control_radius(size))
                .tooltip(said)
                .on_press(self.act_on(action))
        };
        let (play, said) = if self.is_playing() {
            ("media-playback-pause-symbolic", tr!("pause"))
        } else {
            ("media-playback-start-symbolic", tr!("play"))
        };
        let middle = row![
            button(
                "media-skip-backward-symbolic",
                tr!("previous"),
                BUTTON,
                Action::Previous,
            )
            .item_control(true)
            .enabled(shown.can_go_previous),
            button(play, said, PLAY_BUTTON, Action::PlayPause)
                .control(true)
                .enabled(shown.can_play_pause),
            button(
                "media-skip-forward-symbolic",
                tr!("next"),
                BUTTON,
                Action::Next,
            )
            .item_control(true)
            .enabled(shown.can_go_next),
        ]
        .spacing(BUTTONS_SPACING)
        .align(Align::Center, Align::Center);
        let toggle = |name: &str, said: String, on: bool, action: Action| {
            let toggle = button(name, said, BUTTON, action)
                .item_control(true)
                .toggled(on);
            if on {
                toggle.foreground(paint::ACCENT_TEXT)
            } else {
                toggle
            }
        };
        let mut layers: Vec<View<_>> = vec![middle.into()];
        if let Some(shuffle) = shown.shuffle {
            layers.push(
                toggle(
                    "media-playlist-shuffle-symbolic",
                    tr!("shuffle"),
                    shuffle,
                    Action::Shuffle(!shuffle),
                )
                .align(Align::Start, Align::Center)
                .into(),
            );
        }
        if let Some(repeat) = shown.repeat.as_deref() {
            let (name, said, on) = match repeat {
                "Track" => (
                    "media-playlist-repeat-song-symbolic",
                    tr!("repeat-track"),
                    true,
                ),
                "Playlist" => ("media-playlist-repeat-symbolic", tr!("repeat"), true),
                _ => ("media-playlist-repeat-symbolic", tr!("repeat"), false),
            };
            layers.push(
                toggle(name, said, on, Action::Repeat)
                    .align(Align::End, Align::Center)
                    .into(),
            );
        }
        overlay(layers).into()
    }

    fn choices(&self, shown: &Playing) -> View<M> {
        let single = self.listed.len() <= 1;
        let max_text = if single {
            SINGLE_CHIP_TEXT_MAX
        } else {
            MULTI_CHIP_TEXT_MAX
        };
        let chips: Vec<View<M>> = if self.listed.is_empty() {
            vec![
                overlay![
                    label(" ")
                        .align(Align::Center, Align::Center)
                        .margin(PLAYER_PADDING)
                ]
                .min_size(0.0, PLAYER_HEIGHT)
                .radius(meridian_toolkit::style::control_radius(PLAYER_HEIGHT))
                .opacity(0.0)
                .into(),
            ]
        } else {
            self.listed
                .iter()
                .enumerate()
                .map(|(at, player)| self.player_chip(player, at == 0, shown.can_raise, max_text))
                .collect()
        };
        scroll(
            Axis::Across,
            row(chips)
                .spacing(PLAYERS_SPACING)
                .align(Align::Center, Align::Center),
        )
        .into()
    }

    fn player_chip(
        &self,
        player: &Listed,
        active: bool,
        can_raise: bool,
        max_text: f32,
    ) -> View<M> {
        let app_icon = (!player.desktop_entry.is_empty())
            .then(|| apps::find(&player.desktop_entry))
            .flatten()
            .and_then(|app| apps::Face::of_app(&app))
            .map(|face| face.view(PLAYER_ICON).align(Align::Start, Align::Center));
        let name = label(&player.identity)
            .ellipsize()
            .max_text_width(max_text)
            .align(Align::Center, Align::Center);
        let content: View<M> = match app_icon {
            Some(icon_view) => row![icon_view, name]
                .spacing(PLAYER_ICON_GAP)
                .align(Align::Center, Align::Center)
                .margin(PLAYER_PADDING)
                .into(),
            None => name.margin(PLAYER_PADDING).into(),
        };
        let mut chip = overlay![content]
            .min_size(0.0, PLAYER_HEIGHT)
            .radius(meridian_toolkit::style::control_radius(PLAYER_HEIGHT))
            .touch_hit_slop(PLAYER_TOUCH_SLOP)
            .accessible_name(&player.identity)
            .toggled(active);
        if active {
            chip = chip.held_control(true, false);
            if can_raise {
                chip = chip.on_press(self.act_on(Action::Raise));
            }
        } else {
            chip = chip
                .item_control(true)
                .on_press(self.act_on(Action::Choose(player.player.clone())));
        }
        chip.key(&player.player).into()
    }
}

impl<M> Drop for Playback<M> {
    fn drop(&mut self) {
        self.players.unfollow(self.following);
    }
}

fn pill_label<M: 'static>(
    text: impl Into<String>,
    font: Option<Font>,
    dim: bool,
    widest: f32,
    playing: bool,
) -> View<M> {
    let mut view = label(text);
    if let Some(font) = font {
        view = view.font(font);
    }
    if dim {
        view = view.opacity(DIM);
    }
    if !playing {
        view = view.ellipsize().max_text_width(widest);
    }
    view.into()
}

fn pill_line<M: 'static>(line: View<M>, widest: f32, playing: bool) -> View<M> {
    if playing {
        marquee(line, widest)
    } else {
        line.max_width(widest)
    }
}

fn pill_words<M: 'static>(
    title: &str,
    artist: &str,
    size: Size,
    widest: f32,
    playing: bool,
) -> View<M> {
    match size {
        Size::Bar => {
            let mut line = vec![pill_label(
                title,
                Some(Font::HEADING),
                false,
                widest,
                playing,
            )];
            if !artist.is_empty() {
                line.push(pill_label(
                    format!("· {artist}"),
                    None,
                    true,
                    widest,
                    playing,
                ));
            }
            pill_line(row(line).spacing(LINE_SPACING).into(), widest, playing)
        }
        Size::Dock => {
            let line =
                |line: View<M>| pill_line(line, widest, playing).align(Align::Start, Align::Center);
            let mut lines = vec![line(pill_label(
                title,
                Some(Font::HEADING),
                false,
                widest,
                playing,
            ))];
            if !artist.is_empty() {
                lines.push(line(pill_label(
                    artist,
                    Some(Font::SMALL),
                    true,
                    widest,
                    playing,
                )));
            }
            column(lines).into()
        }
    }
}

fn bars<M: 'static>(size: Size, playing: bool) -> View<M> {
    let (count, width, room) = match size {
        Size::Bar => (4, 3.0, (18.0, 12.0)),
        Size::Dock => (5, 4.0, (28.0, 22.0)),
    };
    let gap = (room.0 - width * count as f32) / (count as f32 - 1.0);
    let height = room.1;
    let bars = (0..count).map(|index| {
        let tall = if playing { PLAYING } else { RESTING } * height;
        let bar = empty()
            .min_size(width, tall.max(width))
            .radius(width / 2.0)
            .background(Paint::Foreground(1.0))
            .align(Align::Start, Align::Center)
            .animate(Spring::QUICK);
        if playing {
            bar.waving(SWING * height, sines(index))
        } else {
            bar
        }
    });
    row(bars).spacing(gap).min_size(room.0, room.1).into()
}

fn sines(index: usize) -> [Sine; 3] {
    let weights: f32 = WAVES.iter().map(|(_, weight, _)| weight).sum();
    let index = index as f32;
    WAVES.map(|(frequency, weight, along)| {
        let lag = frequency * LAG;
        Sine {
            frequency,
            amplitude: weight / weights / lag.hypot(1.0),
            phase: along * index - lag.atan(),
        }
    })
}

#[cfg(test)]
mod tests;
