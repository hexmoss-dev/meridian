use meridian_toolkit::testing::AppDriver;

use super::*;

#[test]
fn preset_changes_the_duration_and_start_counts_down() {
    let mut app = AppDriver::new(TimerApp::new);
    assert!(app.shows("25:00"));

    app.press("5 min");
    assert!(app.shows("05:00"));

    app.press("Start");
    assert!(app.shows("Pause"));

    app.send(Message::Tick);
    assert!(app.shows("04:59"));

    app.press("Reset");
    assert!(app.shows("05:00"));
    assert!(app.shows("Start"));
}
