use super::*;

#[test]
fn cells_line_up_and_the_last_runs_on() {
    let rows = columns(vec![
        vec!["1".into(), "org.example.Long".into(), "Title".into()],
        vec!["12".into(), "short".into(), "A longer title".into()],
    ]);
    assert_eq!(
        rows,
        [
            "1   org.example.Long  Title",
            "12  short             A longer title"
        ]
    );
}

#[test]
fn an_answer_that_only_went_says_nothing() {
    assert_eq!(answer("focus", &serde_json::json!({ "ok": true })), None);
    assert_eq!(
        answer(
            "workspace",
            &serde_json::json!({ "ok": true, "count": 3, "active": 2 })
        ),
        Some("Workspace 2 of 3".to_owned())
    );
    assert_eq!(
        answer(
            "workspace",
            &serde_json::json!({ "ok": true, "workspaces": [
                    { "output": "DP-1", "count": 3, "active": 2, "pointer": true },
                    { "output": "HDMI-A-1", "count": 1, "active": 1, "pointer": false },
                ] })
        ),
        Some("DP-1      workspace 2 of 3  pointer here\nHDMI-A-1  workspace 1 of 1".to_owned())
    );
    assert_eq!(
        answer(
            "keyboard-layout",
            &serde_json::json!({ "ok": true, "layouts": ["English (US)", "German"], "active": 2 })
        ),
        Some("  1  English (US)\n* 2  German".to_owned())
    );
}

#[test]
fn frame_numbers_read_as_a_row_each() {
    let told = serde_json::json!({ "ok": true, "performance": {
            "frames": 60, "drawing_ms": [0.274, 0.5], "gpu_ms": null,
            "input_ms": [12.5, 20.0], "late": 1
        } });
    assert_eq!(
        answer("performance", &told).as_deref(),
        Some(
            "frames    60\n\
                 drawing   0.27 ms, at most 0.50 ms\n\
                 gpu       -\n\
                 input     12.50 ms, at most 20.00 ms\n\
                 late      1"
        )
    );
}

#[test]
fn priority_reads_as_a_line_for_each_resource() {
    let priority = |cpu: Prioritized, vram: Prioritized| {
        answer(
            "priority",
            &serde_json::json!({ "ok": true, "priority": { "cpu": cpu, "vram": vram } }),
        )
    };
    let for_app = |app: &str, unit: &str| Prioritized {
        supported: true,
        on: true,
        unit: Some(unit.to_owned()),
        app: Some(app.to_owned()),
    };
    assert_eq!(
        priority(
            for_app(
                "org.mozilla.firefox",
                "app-meridian-org.mozilla.firefox-12.scope"
            ),
            for_app("", "leyen-1.scope"),
        )
        .as_deref(),
        Some(
            "CPU  org.mozilla.firefox  app-meridian-org.mozilla.firefox-12.scope\n\
                 VRAM leyen-1.scope        leyen-1.scope"
        )
    );
    assert_eq!(
        priority(
            Prioritized {
                supported: true,
                on: false,
                ..for_app(
                    "org.mozilla.firefox",
                    "app-meridian-org.mozilla.firefox-12.scope"
                )
            },
            Prioritized::default(),
        )
        .as_deref(),
        Some("CPU  off\nVRAM not supported on this system")
    );
    assert_eq!(
        priority(
            Prioritized {
                supported: true,
                on: true,
                ..Prioritized::default()
            },
            Prioritized::default(),
        )
        .as_deref(),
        Some("CPU  no app yet\nVRAM not supported on this system")
    );
}

#[test]
fn outputs_text_shows_active_configured_and_seamless_refresh_rates() {
    let told = serde_json::json!({
        "ok": true,
        "outputs": [
            {
                "name": "DSI-1",
                "x": 0,
                "y": 0,
                "width": 1440,
                "height": 900,
                "scale": 2.0,
                "powered": true,
                "primary": true,
                "usable": { "x": 0, "y": 0, "width": 1440, "height": 900 },
                "adaptive_sync": false,
                "hdr": false,
                "tearing": false,
                "refresh": 120_000,
                "active_refresh": 60_000,
                "seamless_modes": [60_000]
            },
            {
                "name": "HDMI-A-1",
                "x": 1440,
                "y": 0,
                "width": 1920,
                "height": 1080,
                "scale": 1.0,
                "powered": true,
                "primary": false,
                "usable": { "x": 1440, "y": 0, "width": 1920, "height": 1080 },
                "adaptive_sync": false,
                "hdr": false,
                "tearing": false
            }
        ]
    });
    let text = answer("output", &told).expect("formatted outputs");
    assert!(
        text.contains("60 Hz (configured 120 Hz), seamless 60 Hz"),
        "{text}"
    );
    assert!(
        text.contains("HDMI-A-1  1920x1080 at 1440,0  scale 1"),
        "{text}"
    );
}
