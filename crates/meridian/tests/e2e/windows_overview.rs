//! Journey 2: Multi-process window lifecycle, cascading placement, Overview
//! enter/settle/exit, Magic Lamp minimize/unminimize continuity, and adaptive
//! `LazyGrid` + `Fitted::Form` resize reflows.

use meridian_config::groups::{MinimizeEffect, Motion, Windows};
use meridian_testing::{Session, WindowId, WindowInfo, wait_until};
use serde_json::Value;

use super::harness::{
    E2eSession, mean_brightness, meridian_json, region_diff_count, with_gradient_wallpaper,
};

fn ui_elements(session: &Session) -> Vec<Value> {
    meridian_json(session, &["test", "ui"])["elements"]
        .as_array()
        .expect("AT-SPI elements array")
        .clone()
}

fn find_element(elements: &[Value], name: &str) -> Option<(i32, i32, i32, i32)> {
    elements.iter().find_map(|el| {
        (el["name"].as_str() == Some(name)).then(|| {
            (
                el["x"].as_i64().expect("x") as i32,
                el["y"].as_i64().expect("y") as i32,
                el["width"].as_i64().expect("width") as i32,
                el["height"].as_i64().expect("height") as i32,
            )
        })
    })
}

fn verify_cascading(e2e: &E2eSession, windows: &[WindowInfo]) {
    let output = &e2e.session.compositor().outputs()[0];
    let listed = meridian_json(&e2e.session, &["window"])["windows"]
        .as_array()
        .expect("windows array")
        .clone();
    assert_eq!(listed.len(), windows.len());

    let mut origins = Vec::new();
    for info in windows {
        let live = e2e.session.compositor().window(info.id);
        assert!(
            live.x >= 0
                && live.y >= 0
                && live.x + live.width <= output.width
                && live.y + live.height <= output.height,
            "cascaded window {:?} ({}x{} at {},{}) outside output {}x{}",
            live.app_id,
            live.width,
            live.height,
            live.x,
            live.y,
            output.width,
            output.height
        );
        origins.push((live.x, live.y));
    }
    let unique: std::collections::HashSet<(i32, i32)> = origins.iter().copied().collect();
    assert_eq!(
        unique.len(),
        windows.len(),
        "cascaded windows must have distinct origins: {origins:?}"
    );
}

fn assert_non_overlapping_places(places: &[Value], output_width: i32, output_height: i32) {
    let mut boxes = Vec::new();
    for place in places {
        let x = place["x"].as_i64().expect("place x") as i32;
        let y = place["y"].as_i64().expect("place y") as i32;
        let w = place["width"].as_i64().expect("place width") as i32;
        let h = place["height"].as_i64().expect("place height") as i32;
        assert!(w > 0 && h > 0, "degenerate overview card: {place}");
        assert!(
            x >= 0 && y >= 0 && x + w <= output_width && y + h <= output_height,
            "overview card out of output bounds: {place}"
        );
        boxes.push((x, y, w, h));
    }
    for (i, &(ax, ay, aw, ah)) in boxes.iter().enumerate() {
        for &(bx, by, bw, bh) in &boxes[i + 1..] {
            let overlaps = ax < bx + bw && ax + aw > bx && ay < by + bh && ay + ah > by;
            assert!(
                !overlaps,
                "overview cards overlapped: ({ax},{ay},{aw},{ah}) vs ({bx},{by},{bw},{bh})"
            );
        }
    }
}

fn verify_overview_round_trip(e2e: &E2eSession, expected_windows: usize) {
    let compositor = e2e.session.compositor();
    let desktop_shot = compositor.screenshot();

    let entered = meridian_json(&e2e.session, &["overview", "on"]);
    assert_eq!(entered["active"], true);
    wait_until("overview settles with all windows placed", || {
        let state = meridian_json(&e2e.session, &["overview"]);
        state["active"] == true
            && state["places"]
                .as_array()
                .is_some_and(|places| places.len() == expected_windows)
    });
    compositor.settle();

    let overview_state = meridian_json(&e2e.session, &["overview"]);
    let places = overview_state["places"]
        .as_array()
        .expect("overview places");
    let output = &compositor.outputs()[0];
    assert_non_overlapping_places(places, output.width, output.height);

    let overview_shot = compositor.screenshot();
    assert!(
        region_diff_count(
            &desktop_shot,
            &overview_shot,
            (0, 40, output.width, output.height - 80),
            12
        ) > 2_000,
        "overview must visibly rearrange the desktop scene"
    );
    assert!(
        mean_brightness(&overview_shot, (0, 40, output.width, output.height - 80)) > 12.0,
        "overview scene must not collapse to a blank black frame"
    );

    let exited = meridian_json(&e2e.session, &["overview", "off"]);
    assert_eq!(exited["active"], false);
    wait_until("overview closed", || !compositor.overview_shown());
    compositor.settle();
}

fn verify_magic_lamp_minimize_restore(e2e: &E2eSession, id: WindowId) {
    let compositor = e2e.session.compositor();
    compositor.focus(id);
    compositor.settle();

    // Real meridian-shell dock registers an icon geometry for the window so
    // Magic Lamp bends toward its real dock icon.
    wait_until("shell dock supplies icon box for Magic Lamp", || {
        compositor.window(id).icon.is_some()
    });
    let before = compositor.window(id);
    let before_rect = (
        before.x + 20,
        before.y + 60,
        before.width - 40,
        before.height - 80,
    );
    let before_shot = compositor.screenshot();

    let id_str = id.to_string();
    meridian_json(&e2e.session, &["window", "minimize", &id_str, "on"]);
    wait_until("window minimized via Magic Lamp", || {
        compositor.window(id).minimized
    });
    compositor.settle();

    let minimized_shot = compositor.screenshot();
    assert!(
        region_diff_count(&before_shot, &minimized_shot, before_rect, 12) > 500,
        "minimized window should clear its desktop region"
    );

    meridian_json(&e2e.session, &["window", "focus", &id_str]);
    wait_until("window unminimized and focused", || {
        let win = compositor.window(id);
        !win.minimized && win.focused
    });
    compositor.settle();

    let restored = compositor.window(id);
    let restored_rect = (
        restored.x + 20,
        restored.y + 60,
        restored.width - 40,
        restored.height - 80,
    );
    let restored_shot = compositor.screenshot();
    assert!(
        mean_brightness(&restored_shot, restored_rect) > 15.0,
        "restored window must repaint cleanly after Magic Lamp unminimize"
    );
}

fn verify_resize_reflows(e2e: &E2eSession, id: WindowId) {
    let compositor = e2e.session.compositor();
    compositor.focus(id);
    compositor.move_window(id, 40, 48);
    compositor.resize_window(id, 920, 620);
    compositor.settle();

    let mut wide_t0 = (0, 0, 0, 0);
    let mut wide_t2 = (0, 0, 0, 0);
    let mut wide_slider = (0, 0, 0, 0);
    wait_until("wide toolkit layout reported over AT-SPI", || {
        let elements = ui_elements(&e2e.session);
        let Some(t0) = find_element(&elements, "Tile 0") else {
            return false;
        };
        let Some(t2) = find_element(&elements, "Tile 2") else {
            return false;
        };
        let Some(slider) = find_element(&elements, "Form Slider") else {
            return false;
        };
        if t2.1 == t0.1 && t2.0 > t0.0 {
            wide_t0 = t0;
            wide_t2 = t2;
            wide_slider = slider;
            true
        } else {
            false
        }
    });
    assert_eq!(
        wide_t0.1, wide_t2.1,
        "wide LazyGrid puts Tile 0 and Tile 2 on one row"
    );

    compositor.resize_window(id, 420, 620);
    compositor.settle();
    assert!(
        compositor.window(id).width <= 440,
        "window did not shrink to narrow width: {:?}",
        compositor.window(id)
    );

    wait_until(
        "narrow LazyGrid and Fitted::Form reflow over AT-SPI",
        || {
            let elements = ui_elements(&e2e.session);
            let Some(t0) = find_element(&elements, "Tile 0") else {
                return false;
            };
            let Some(t2) = find_element(&elements, "Tile 2") else {
                return false;
            };
            let Some(slider) = find_element(&elements, "Form Slider") else {
                return false;
            };
            // Narrowing collapses LazyGrid columns so Tile 2 wraps to a lower row,
            // and Fitted::Form stacks Form Slider below its label inside 420 px.
            t2.1 > t0.1
                && slider.1 > wide_slider.1
                && slider.0 < wide_slider.0
                && slider.0 + slider.2 <= 420
        },
    );
}

#[test]
fn window_lifecycle_overview_magic_lamp_and_resize_reflow() {
    let builder = with_gradient_wallpaper(
        Session::builder()
            .size(1440, 900)
            .accessible()
            .glass()
            .config::<Windows>(|windows| windows.cascade_windows = true)
            .config::<Motion>(|motion| {
                motion.animations = true;
                motion.speed = 1.5;
                motion.minimize_effect = MinimizeEffect::MagicLamp;
            }),
    );
    let mut e2e = E2eSession::start(builder, false, false);

    let first = e2e.spawn_toolkit_app("org.hexmoss.meridian.E2eWin1", "Window One", 600, 440);
    let second = e2e.spawn_toolkit_app("org.hexmoss.meridian.E2eWin2", "Window Two", 600, 440);
    let third = e2e.spawn_toolkit_app("org.hexmoss.meridian.E2eWin3", "Window Three", 600, 440);

    verify_cascading(&e2e, &[first.clone(), second.clone(), third.clone()]);
    verify_overview_round_trip(&e2e, 3);
    verify_magic_lamp_minimize_restore(&e2e, first.id);

    // Close the extra two windows so AT-SPI element names belong uniquely to
    // the resized window under test.
    e2e.close_last_toolkit_app(third.id);
    e2e.close_last_toolkit_app(second.id);
    verify_resize_reflows(&e2e, first.id);

    e2e.check_children_alive();
}
