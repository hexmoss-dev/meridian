//! Screen time, once the user keeps it: a bar for each of the last seven
//! days, and for the day chosen, each app with its time in front, as the
//! compositor writes them down in a keyfile, a group to a day.

use jiff::civil;
use meridian_desktop::{DesktopEntry, Icon};
use meridian_locale::tr;
use meridian_time::Written;
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    rc::Rc,
};

use meridian_config::groups::Privacy;
use meridian_toolkit::{
    Align, Answer, Insets, Paint, Role, Sender, View, Widget, WidgetAccess, WidgetInput,
    WidgetLayout, WidgetLook, alert, card_list, column, desktop_icon, empty, icon, label,
    level_bar, list_row, overlay, paint, responsive, row, section, sections, style::DIM,
    switch_row,
};

use crate::{
    app_catalog::{self, AppCatalog},
    config,
    rows::app_name_and_icon,
    window::{Message as Shown, Page, Preload, Ui},
};

/// The key a day's time in all is kept under, beside its apps' ids.
const TOTAL: &str = "total";
const DAYS_SHOWN: i32 = 7;
/// The height of the bar of the longest day, how wide and round a bar is,
/// and how far the bars are from the card's edges.
const TALLEST: f32 = 120.0;
const BAR: f32 = 20.0;
const BAR_RADIUS: f32 = 6.0;
const WEEK_PADDING: f32 = 12.0;
const APP_BAR: f32 = 120.0;
const APP_ROW_NARROW: f32 = 480.0;

pub type Day = BTreeMap<String, u64>;

#[derive(Clone)]
pub struct AppInfo {
    name: Option<String>,
    icon: Option<Icon>,
}

#[derive(Clone)]
pub enum Message {
    Keep(bool),
    Forget,
    Cancel,
    Choose(String),
    Read,
    Loaded(u64, Rc<BTreeMap<String, Day>>, Rc<[(String, AppInfo)]>),
}

struct ScreenTime {
    sender: Sender<Shown>,
    catalog: Rc<AppCatalog>,
    file: PathBuf,
    reads: u64,
    refresh_on_show: bool,
    days: Rc<BTreeMap<String, Day>>,
    apps: HashMap<String, AppInfo>,
    chosen: String,
    asking: bool,
    _following: Option<meridian_toolkit::Task>,
}

pub(crate) fn state_file() -> PathBuf {
    meridian_dirs::state_home()
        .join("meridian")
        .join("screen-time")
}

pub(crate) fn read_with_apps(
    file: &Path,
    catalog: Option<&[DesktopEntry]>,
) -> (BTreeMap<String, Day>, Vec<(String, AppInfo)>) {
    let days = read(file);
    let mut seen = std::collections::HashSet::new();
    let apps = days
        .values()
        .flat_map(BTreeMap::iter)
        .filter(|&(app, &seconds)| app.as_str() != TOTAL && seconds >= 60)
        .filter(|&(app, _)| seen.insert(app.as_str()))
        .map(|(app, _)| (app.clone(), resolve_app(app, catalog)))
        .collect();
    (days, apps)
}

pub fn page(sender: &Sender<Shown>, preload: &Preload) -> Box<dyn Page> {
    let file = state_file();
    let following = follow(&file, sender);
    let catalog = preload.apps();
    if let Some((days, apps)) = preload.screen_time() {
        let apps = apps.iter().cloned().collect();
        return Box::new(ScreenTime {
            sender: sender.clone(),
            catalog,
            file,
            reads: 1,
            refresh_on_show: true,
            days,
            apps,
            chosen: day_name(today(), 0),
            asking: false,
            _following: following,
        });
    }
    if preload.screen_time_pending() {
        return Box::new(ScreenTime {
            sender: sender.clone(),
            catalog,
            file,
            reads: 1,
            refresh_on_show: false,
            days: Rc::default(),
            apps: HashMap::new(),
            chosen: day_name(today(), 0),
            asking: false,
            _following: following,
        });
    }
    Box::new(ScreenTime::new(file, sender, following, catalog))
}

fn follow(file: &Path, sender: &Sender<Shown>) -> Option<meridian_toolkit::Task> {
    let mut watch = meridian_files::Watch::new()
        .and_then(|mut watch| watch.file(file).map(|()| watch))
        .inspect_err(|error| tracing::warn!("cannot follow {}: {error}", file.display()))
        .ok()?;
    let told = sender.clone();
    Some(sender.spawn(async move {
        loop {
            match watch.next().await {
                Ok(_) => told.send(Shown::ScreenTime(Message::Read)),
                Err(error) => {
                    tracing::warn!("the screen time file is not followed: {error}");
                    return std::future::pending().await;
                }
            }
        }
    }))
}

impl Page for ScreenTime {
    fn showing(&mut self, shown: bool) {
        if !shown {
            self.refresh_on_show = true;
            return;
        }
        if !self.refresh_on_show {
            return;
        }
        self.refresh_on_show = false;
        self.reload();
    }

    fn update(&mut self, _: &Ui, message: &Shown) {
        let message = match message {
            Shown::ScreenTime(message) => message,
            Shown::Escape if self.asking => &Message::Cancel,
            _ => return,
        };
        match message {
            Message::Keep(true) => config::change::<Privacy>(|privacy| privacy.screen_time = true),
            // Turned off, what was kept is forgotten, so that is asked first.
            Message::Keep(false) => self.asking = true,
            Message::Forget => {
                self.asking = false;
                config::change::<Privacy>(|privacy| privacy.screen_time = false);
            }
            Message::Cancel => self.asking = false,
            Message::Choose(day) => self.chosen.clone_from(day),
            Message::Read => self.reload(),
            Message::Loaded(reads, days, loaded) if *reads == self.reads => {
                self.days = Rc::clone(days);
                for (app, info) in loaded.iter() {
                    self.apps.insert(app.clone(), info.clone());
                }
            }
            Message::Loaded(..) => {}
        }
    }

    fn view(&self, _: &Ui) -> View<Shown> {
        let kept = config::get::<Privacy>().screen_time;
        let locked =
            config::locked::<Privacy>("screen-time", |privacy| privacy.screen_time = !kept);
        let mut groups: Vec<View<_>> = vec![
            section("")
                .rows([switch_row(
                    tr!("keep-screen-time"),
                    kept,
                    Shown::ScreenTime(Message::Keep(!kept)),
                )
                .subtitle(config::subtitle_of(
                    locked,
                    tr!("how-long-the-screen-is-on"),
                ))
                .enabled(!locked)])
                .key("keep")
                .into(),
        ];
        if kept {
            groups.push(
                section(tr!("last-seven-days"))
                    .content(self.week())
                    .key("week")
                    .into(),
            );
            groups.push(self.day().key("day"));
        }
        sections(groups).into()
    }

    fn dialog(&self, _: &Ui) -> Option<View<Shown>> {
        self.asking.then(|| {
            alert(tr!("turn-off-screen-time"))
                .body(tr!("the-screen-time-kept-on-this"))
                .answer(
                    tr!("cancel"),
                    Answer::Plain,
                    Shown::ScreenTime(Message::Cancel),
                )
                .answer(
                    tr!("turn-off"),
                    Answer::Destructive,
                    Shown::ScreenTime(Message::Forget),
                )
                .into()
        })
    }
}

impl ScreenTime {
    fn new(
        file: PathBuf,
        sender: &Sender<Shown>,
        following: Option<meridian_toolkit::Task>,
        catalog: Rc<AppCatalog>,
    ) -> Self {
        let mut page = Self {
            sender: sender.clone(),
            catalog,
            file,
            reads: 0,
            refresh_on_show: false,
            days: Rc::default(),
            apps: HashMap::new(),
            chosen: day_name(today(), 0),
            asking: false,
            _following: following,
        };
        page.reload();
        page
    }

    fn reload(&mut self) {
        self.reads += 1;
        let reads = self.reads;
        let file = self.file.clone();
        let sender = self.sender.clone();
        let cached = self.catalog.cached();
        let known: std::collections::HashSet<String> = self.apps.keys().cloned().collect();
        meridian_loop::spawn(async move {
            let Ok((days, loaded)) = meridian_loop::off_thread(move || {
                let days = read(&file);
                let mut seen = known;
                let loaded = days
                    .values()
                    .flat_map(BTreeMap::iter)
                    .filter(|&(app, &seconds)| app.as_str() != TOTAL && seconds >= 60)
                    .filter(|&(app, _)| seen.insert(app.clone()))
                    .map(|(app, _)| (app.clone(), resolve_app(app, cached.as_deref())))
                    .collect::<Vec<_>>();
                (days, loaded)
            })
            .await
            else {
                return;
            };
            sender.send(Shown::ScreenTime(Message::Loaded(
                reads,
                Rc::new(days),
                Rc::from(loaded),
            )));
        });
    }

    fn week(&self) -> View<Shown> {
        let today = today();
        let shown: Vec<String> = (0..DAYS_SHOWN)
            .rev()
            .map(|back| day_name(today, back))
            .collect();
        let total = |day: &str| {
            self.days
                .get(day)
                .and_then(|times| times.get(TOTAL))
                .copied()
                .unwrap_or(0)
        };
        let longest = shown.iter().map(|day| total(day)).max().unwrap_or(0).max(1);
        let bars = (0..DAYS_SHOWN).rev().zip(&shown).map(|(back, day)| {
            let seconds = total(day);
            let share = seconds as f32 / longest as f32;
            let chosen = *day == self.chosen;
            let fill = if chosen {
                paint::ACCENT
            } else {
                paint::ACCENT.opacity(0.45)
            };
            let bar = empty()
                .min_size(BAR, (share * TALLEST).round().max(4.0))
                .radius(BAR_RADIUS)
                .background(fill)
                .align(Align::Center, Align::End);
            overlay![
                column![
                    overlay![bar].min_size(0.0, TALLEST),
                    label(weekday(today, back))
                        .font(meridian_toolkit::Font::SMALL)
                        .opacity(DIM)
                        .align(Align::Center, Align::Center),
                ]
                .spacing(6.0)
                .margin(Insets {
                    top: 6.0,
                    bottom: 4.0,
                    ..Insets::default()
                })
            ]
            .radius(9.0)
            .hover_background(Paint::Foreground(0.07))
            .pressed_background(Paint::Foreground(0.16))
            .tooltip(describe(seconds))
            .on_press(Shown::ScreenTime(Message::Choose(day.clone())))
            .expand_width()
            .key(day.clone())
        });
        card_list([row(bars)
            .homogeneous()
            .spacing(6.0)
            .margin(Insets::all(WEEK_PADDING))])
        .into()
    }

    fn day(&self) -> View<Shown> {
        let today = today();
        let day = &self.chosen;
        let title = if *day == day_name(today, 0) {
            tr!("today")
        } else if *day == day_name(today, 1) {
            tr!("yesterday")
        } else {
            day.parse::<civil::Date>().map_or_else(
                |_| day.clone(),
                |date| meridian_time::date(date, Written::WeekdayDayMonth),
            )
        };
        let times = self.days.get(day);
        let total = times
            .and_then(|times| times.get(TOTAL))
            .copied()
            .unwrap_or(0);
        let description = if total == 0 {
            tr!("nothing-kept")
        } else {
            tr!("time-in-all", time = &describe(total))
        };
        let mut apps: Vec<(&String, u64)> = times
            .into_iter()
            .flatten()
            .filter(|(app, _)| *app != TOTAL)
            .map(|(app, &seconds)| (app, seconds))
            .filter(|&(_, seconds)| seconds >= 60)
            .collect();
        apps.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        let longest = apps.first().map_or(1, |&(_, seconds)| seconds.max(1));
        let rows: Vec<View<Shown>> = apps
            .into_iter()
            .map(|(app, seconds)| {
                let share = seconds as f32 / longest as f32;
                app_row(app, self.apps.get(app), seconds, share)
            })
            .collect();
        let content = (!rows.is_empty()).then(|| card_list(rows));
        section(title)
            .description(description)
            .contents(content)
            .into()
    }
}

fn resolve_app(app: &str, catalog: Option<&[DesktopEntry]>) -> AppInfo {
    let entry = app_catalog::find_or_disk(catalog, app);
    let (name, icon) = app_name_and_icon(app, entry.as_ref());
    AppInfo { name, icon }
}

fn app_row(app: &str, info: Option<&AppInfo>, seconds: u64, share: f32) -> View<Shown> {
    let make_icon = || {
        info.and_then(|info| info.icon.as_ref()).map_or_else(
            || icon("application-x-executable", 32.0).into(),
            |named| desktop_icon(named, 32.0),
        )
    };
    let title = info
        .and_then(|info| info.name.clone())
        .unwrap_or_else(|| app.to_owned());
    let duration = describe(seconds);
    let metrics = meridian_toolkit::density_metrics();
    // Uses one neutral color at any duration because bars compare apps, with no alarm meaning.
    let wide = list_row(title.clone())
        .prefix(make_icon())
        .suffix(level_bar(share, 1.0).min_size(APP_BAR, 0.0))
        .suffix(
            label(duration.clone())
                .align(Align::End, Align::Center)
                .min_size(90.0, 0.0),
        );
    let narrow = overlay![
        column![
            row![
                make_icon().align(Align::Center, Align::Center),
                label(title.clone())
                    .ellipsize()
                    .align(Align::Start, Align::Center)
                    .expand_width(),
                label(duration).align(Align::End, Align::Center),
            ]
            .spacing(12.0),
            level_bar(share, 1.0).expand_width(),
        ]
        .spacing(8.0)
        .margin(Insets {
            top: metrics.row_ends,
            right: 14.0,
            bottom: metrics.row_ends,
            left: 14.0,
        })
    ]
    .role(Role::Group)
    .accessible_name(title);
    responsive(APP_ROW_NARROW, narrow, wide).key(app.to_owned())
}

fn read(file: &Path) -> BTreeMap<String, Day> {
    let Ok(keyfile) = meridian_desktop::KeyFile::load(file) else {
        return BTreeMap::new();
    };
    keyfile
        .groups()
        .map(|day| {
            let times = keyfile
                .keys(day)
                .into_iter()
                .filter_map(|app| Some((app.to_owned(), keyfile.uint64(day, app)?)))
                .collect();
            (day.to_owned(), times)
        })
        .collect()
}

fn today() -> civil::Date {
    meridian_time::now().date()
}

fn before(today: civil::Date, back: i32) -> Option<civil::Date> {
    today.checked_sub(jiff::Span::new().days(back)).ok()
}

fn day_name(today: civil::Date, back: i32) -> String {
    before(today, back)
        .map(|day| day.to_string())
        .unwrap_or_default()
}

fn weekday(today: civil::Date, back: i32) -> String {
    before(today, back)
        .map(|day| meridian_time::date(day, Written::ShortWeekday))
        .unwrap_or_default()
}

fn describe(seconds: u64) -> String {
    let minutes = seconds / 60;
    match (minutes / 60, minutes % 60) {
        (0, 0) => tr!("under-a-minute"),
        (0, minutes) => tr!("minutes-min", minutes = &minutes.to_string()),
        (hours, 0) => tr!("hours-h", hours = &hours.to_string()),
        (hours, minutes) => tr!(
            "hours-h-minutes-min",
            hours = &hours.to_string(),
            minutes = &minutes.to_string()
        ),
    }
}

#[cfg(test)]
mod tests;
