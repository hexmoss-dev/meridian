use meridian_toolkit::{App, Body, Context, Page as ToolkitPage, testing::AppDriver};

use super::{AppCatalog, ScreenTime, Shown, Ui, day_name, today, tr};
use crate::window::Page;

struct DayHarness {
    page: ScreenTime,
    ui: Ui,
}

impl App for DayHarness {
    type Message = Shown;

    fn update(&mut self, message: Self::Message) {
        if let Shown::Show(ref name) = message {
            self.page.showing(name == "screen-time");
            return;
        }
        self.page.update(&self.ui, &message);
    }

    fn body(&self, _cx: &Context) -> Body<Self::Message> {
        Body::page(ToolkitPage::new(self.page.day()))
    }
}

#[test]
fn repainting_screen_time_day_does_not_read_app_metadata_from_disk() {
    let app_id = format!("org.example.ScreenTimeCache{}", std::process::id());
    let cache_dir = meridian_dirs::cache_home().join("meridian").join("apps");
    let kept_ini = cache_dir.join(format!("{app_id}.ini"));
    let _ = std::fs::remove_file(&kept_ini);

    let day = day_name(today(), 0);
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("screen-time");
    std::fs::write(&file, format!("[{day}]\ntotal=120\n{app_id}=120\n")).expect("screen-time file");

    let mut app = AppDriver::new(|sender| DayHarness {
        page: ScreenTime::new(file.clone(), &sender, None, AppCatalog::new()),
        ui: Ui::default(),
    });
    app.run_until("initial screen-time load", |driver| {
        driver.with(|harness| harness.page.apps.contains_key(&app_id))
    });
    assert!(app.shows(&app_id));

    std::fs::create_dir_all(&cache_dir).expect("apps cache dir");
    std::fs::write(&kept_ini, "[App]\nName=Late Disk Name\n").expect("late kept file");
    app.send(Shown::Refresh);
    let read_during_view = app.shows("Late Disk Name");
    let _ = std::fs::remove_file(&kept_ini);

    assert!(
        !read_during_view,
        "ScreenTime::day must read cached app metadata instead of hitting disk during view()"
    );
}

#[test]
fn screen_time_loads_days_and_app_metadata_off_thread() {
    let app_id = format!("org.example.ScreenTimeAsync{}", std::process::id());
    let cache_dir = meridian_dirs::cache_home().join("meridian").join("apps");
    let kept_ini = cache_dir.join(format!("{app_id}.ini"));
    std::fs::create_dir_all(&cache_dir).expect("apps cache dir");
    std::fs::write(&kept_ini, "[App]\nName=Async Kept App\n").expect("kept file");

    let day = day_name(today(), 0);
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("screen-time");
    std::fs::write(&file, format!("[{day}]\ntotal=180\n{app_id}=180\n")).expect("screen-time file");

    let mut app = AppDriver::new(|sender| DayHarness {
        page: ScreenTime::new(file.clone(), &sender, None, AppCatalog::new()),
        ui: Ui::default(),
    });
    app.run_until("async kept app shown", |driver| {
        driver.shows("Async Kept App")
    });
    let _ = std::fs::remove_file(&kept_ini);
    assert!(app.shows("Async Kept App"));
}

#[test]
fn first_show_after_preload_refreshes_screen_time_without_clearing_ui() {
    let day = day_name(today(), 0);
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("screen-time");
    std::fs::write(&file, format!("[{day}]\ntotal=300\norg.example.App=300\n"))
        .expect("screen-time file");

    let preloaded_days = std::rc::Rc::new(std::collections::BTreeMap::from([(
        day.clone(),
        std::collections::BTreeMap::from([
            ("total".to_owned(), 120),
            ("org.example.App".to_owned(), 120),
        ]),
    )]));
    let mut app = AppDriver::new(|sender| DayHarness {
        page: ScreenTime {
            sender,
            catalog: AppCatalog::new(),
            file: file.clone(),
            reads: 1,
            refresh_on_show: true,
            days: std::rc::Rc::clone(&preloaded_days),
            apps: std::collections::HashMap::new(),
            chosen: day.clone(),
            asking: false,
            _following: None,
        },
        ui: Ui::default(),
    });
    assert!(app.shows("2 min"));

    app.send(Shown::Show("screen-time".to_owned()));
    assert!(!app.shows(&tr!("nothing-kept")));
    assert!(app.shows("2 min") || app.shows("5 min"));
    app.run_until("silent refresh updated screen time", |driver| {
        driver.shows("5 min")
    });
    assert!(app.shows("5 min"));
}

#[test]
fn narrow_screen_time_row_stacks_bar_below_title_without_crushing_label() {
    use std::cell::Cell;

    struct RowHarness {
        info: super::AppInfo,
        placed: std::rc::Rc<Cell<Option<meridian_toolkit::Placed>>>,
    }

    impl App for RowHarness {
        type Message = Shown;

        fn update(&mut self, message: Self::Message) {
            if let Shown::Choose(run) = message {
                run();
            }
        }

        fn body(&self, _cx: &Context) -> Body<Self::Message> {
            use meridian_toolkit::{Align, WidgetLayout, card_list, column};

            let placed = std::rc::Rc::clone(&self.placed);
            let row = super::app_row("org.example.DocumentViewer", Some(&self.info), 9300, 0.75)
                .on_placed(move |rect| {
                    let placed = std::rc::Rc::clone(&placed);
                    Shown::Choose(std::rc::Rc::new(move || placed.set(Some(rect))))
                });
            Body::page(ToolkitPage::new(
                column![card_list([row])].align(Align::Fill, Align::Start),
            ))
        }
    }

    let placed = std::rc::Rc::new(Cell::new(None));
    let captured = std::rc::Rc::clone(&placed);
    let mut app = AppDriver::with_size(360.0, 640.0, move |_| RowHarness {
        info: super::AppInfo {
            name: Some("Very Long Document Viewer Application".to_owned()),
            icon: None,
        },
        placed: captured,
    });
    app.settle();

    assert!(app.shows("Very Long Document Viewer Application"));
    assert!(app.shows(&super::describe(9300)));
    let narrow = placed.get().expect("narrow row placed");
    assert!(
        narrow.width <= 360.5,
        "narrow screen time row overflowed 360px width: {}",
        narrow.width
    );
    assert!(
        narrow.height <= 96.0,
        "narrow title was crushed into excessive wrapped lines (height = {})",
        narrow.height
    );

    app.resize(640.0, 640.0);
    app.settle();
    let wide = placed.get().expect("wide row placed");
    assert!(
        wide.height < narrow.height,
        "wide single-line row ({}) should be shorter than narrow two-line row ({})",
        wide.height,
        narrow.height
    );
}
