use super::*;

fn keep_screen_time(session: &Session) {
    (session.config())
        .update(|privacy: &mut groups::Privacy| privacy.screen_time = true)
        .expect("the privacy settings written");
}

fn write_days(session: &Session, days: &[&[(&str, u64)]]) {
    let mut keyfile = meridian_desktop::KeyFile::new();
    let today = jiff::ZonedDateTime::now().date();
    for (back, apps) in (0..).zip(days) {
        let day = today
            .checked_sub(jiff::Span::new().days(back))
            .expect("valid day")
            .to_string();
        let total: u64 = apps.iter().map(|(_, seconds)| seconds).sum();
        keyfile.set_uint64(&day, "total", total);
        for (app, seconds) in *apps {
            keyfile.set_uint64(&day, app, *seconds);
        }
    }
    let folder = session.directory().join("state/meridian");
    std::fs::create_dir_all(&folder).expect("state dir");
    keyfile
        .save(&folder.join("screen-time"))
        .expect("screen-time keyfile");
}

const LABEL_ROLE: u32 = 29;

fn day_label(settings: &Settings, back: i32) -> View {
    let day = jiff::ZonedDateTime::now()
        .date()
        .checked_sub(jiff::Span::new().days(back))
        .expect("valid day");
    let label = meridian_time::date(day, meridian_time::Written::ShortWeekday);
    let window = settings.session.compositor().window(settings.window);
    let view = settings
        .access()
        .views(APPLICATION)
        .into_iter()
        .find(|view| view.role == LABEL_ROLE && view.name == label)
        .unwrap_or_else(|| panic!("missing day label {label:?}"));
    View {
        x: window.x + view.x,
        y: window.y + view.y,
        ..view
    }
}

fn bar_coords(settings: &Settings) -> (i32, i32, i32, i32) {
    let today = day_label(settings, 0);
    let yesterday = day_label(settings, 1);
    let high = today.y - 96;
    let low = today.y - 26;
    (today.middle().0, yesterday.middle().0, high, low)
}

fn kept(days: &[&[(&str, u64)]]) -> Settings {
    let settings = Settings::prepared(Session::builder().size(1600, 900), |session| {
        keep_screen_time(session);
        write_days(session, days);
    })
    .tall(900);
    settings.open(Page::ScreenTime);
    let (today_x, _, _, low) = bar_coords(&settings);
    wait_until("screen time chart loaded", || {
        settings.pixel(today_x, low) == CHOSEN
    });
    settings
}

const KEEP: (Role, &str) = (Role::ToggleButton, "Keep Screen Time");
const EMPTY: (i32, i32) = (400, 628);
const CHOSEN: [u8; 3] = [0x0F, 0x8B, 0x8D];

fn two_days() -> Settings {
    kept(&[
        &[("org.hexmoss.meridian.Settings", 5400), ("beside", 1800)],
        &[("beside", 3600)],
    ])
}

#[test]
fn a_removed_app_shows_by_its_kept_icon() {
    let settings = Settings::prepared(Session::builder().size(1600, 900), |session| {
        keep_screen_time(session);
        let mut keyfile = meridian_desktop::KeyFile::new();
        let today = jiff::ZonedDateTime::now().date().to_string();
        keyfile.set_uint64(&today, "total", 600);
        keyfile.set_uint64(&today, "org.example.Gone", 600);
        let folder = session.directory().join("state/meridian");
        std::fs::create_dir_all(&folder).expect("state dir");
        keyfile
            .save(&folder.join("screen-time"))
            .expect("screen-time keyfile");
        kept_app(session, "org.example.Gone");
    })
    .tall(900);
    settings.open(Page::ScreenTime);
    settings.wait_kept_icon(283..316, 430..520);
}

#[test]
fn keeping_screen_time() {
    let settings = Settings::standard().tall(900);
    settings.open(Page::ScreenTime);
    settings.click_on(KEEP.0, KEEP.1);
    wait_until("screen time kept", || privacy(&settings).screen_time);
}

#[test]
fn turning_screen_time_off_asks_first() {
    let settings = two_days();
    let (today_x, _, high, _) = bar_coords(&settings);
    let (x, y) = settings.place(KEEP.0, KEEP.1);
    settings.click_to_open(x, y);
    assert!(privacy(&settings).screen_time);
    settings.keys(&["Escape"]);
    settings.wait_still();
    assert!(privacy(&settings).screen_time);
    assert_eq!(settings.pixel(today_x, high), CHOSEN, "the week went");
    let (x, y) = settings.place(KEEP.0, KEEP.1);
    settings.click_to_open(x, y);
    settings.keys(&["Tab", "Return"]);
    wait_until("screen time forgotten", || !privacy(&settings).screen_time);
}

#[test]
fn each_day_has_a_bar_as_long_as_its_time() {
    let settings = two_days();
    let (today_x, yesterday_x, high, low) = bar_coords(&settings);
    assert_eq!(settings.pixel(today_x, high), CHOSEN);
    assert_ne!(settings.pixel(yesterday_x, high), CHOSEN);
    assert_ne!(
        settings.pixel(yesterday_x, low),
        settings.pixel(EMPTY.0, EMPTY.1)
    );
}

#[test]
fn the_days_follow_what_is_written_down_while_shown() {
    let settings = kept(&[&[("beside", 3600)], &[("beside", 7200)]]);
    let (today_x, _, high, _) = bar_coords(&settings);
    assert_ne!(settings.pixel(today_x, high), CHOSEN);
    write_days(
        &settings.session,
        &[&[("beside", 7200)], &[("beside", 7200)]],
    );
    wait_until("today's bar grown", || {
        settings.pixel(today_x, high) == CHOSEN
    });
}

#[test]
fn a_day_chosen_shows_its_apps() {
    let settings = two_days();
    let (_, yesterday_x, _, low) = bar_coords(&settings);
    let has_label = |name: &str| {
        settings
            .access()
            .views(APPLICATION)
            .iter()
            .any(|view| view.role == LABEL_ROLE && view.name == name)
    };
    assert!(has_label("1 h 30 min"));
    assert!(has_label("beside"));
    settings.click(yesterday_x, low);
    wait_until("yesterday chosen", || {
        settings.pixel(yesterday_x, low) == CHOSEN
    });
    assert!(has_label("beside"));
    assert!(!has_label("1 h 30 min"));
}
