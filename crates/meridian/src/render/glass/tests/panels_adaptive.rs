use super::*;

#[test]
fn title_pill_min_backdrop_matches_bar_frost_tier() {
    let scale = Scale::from(2.0);
    let optics = Optics::default();
    let got = title_pill_min_backdrop(32, scale, optics);
    let blur = thinned(2, optics.clarity, scale.x);
    let unit = meridian_renderer::glass::blur_unit(blur.0, blur.1);
    let blur_reach = reach(blur.0, blur.1);
    let spill = (4.0 * scale.x).ceil() as i32 + 2;
    let expected = Size::from((
        (crate::overview::TITLE_MAX_WIDTH * scale.x).ceil() as i32
            + 2 * spill
            + 2 * blur_reach
            + 2 * unit,
        (32.0 * scale.y).ceil() as i32 + 2 * spill + 2 * blur_reach + 2 * unit,
    ));
    assert_eq!(
        got, expected,
        "title_pill_min_backdrop must match bar frost=2 instead of frost=3"
    );
}

#[test]
fn compositor_card_panels_match_scheme_contrast() {
    use crate::{
        outputs::{Mode, Output, PhysicalProperties, Subpixel},
        performance::Session,
        settings::{Desktop, Look},
        state::Shell,
    };

    let output = Output::new(
        "ADAPTIVE-PANELS-1".to_owned(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: String::new(),
            model: String::new(),
            serial_number: String::new(),
        },
    );
    output.change_current_state(
        Some(Mode {
            size: (1280, 720).into(),
            refresh: 60_000,
        }),
        Some(Transform::Normal),
        Some(1.0),
        Some((0, 0).into()),
    );
    let now = Instant::now();
    for (dark, shell_dark) in [(false, false), (false, true), (true, false)] {
        let mut shell = Shell::new(Desktop {
            glass: true,
            look: Look {
                dark,
                shell_dark,
                glass: true,
                ..Look::default()
            },
            ..Desktop::default()
        });
        shell.performance.shown = true;
        shell
            .performance
            .write(&shell.typesetter, now, dark, || Session {
                renderer: "test".to_owned(),
                up: Duration::ZERO,
                windows: 0,
                clients: 0,
            });
        let perf_id = shell
            .performance
            .panel
            .as_ref()
            .expect("performance panel")
            .ids
            .tint;
        let drawn = panels(&shell, &output, now);
        let perf = drawn
            .iter()
            .find(|panel| panel.id == perf_id)
            .expect("performance panel");
        let expected_contrast = if dark {
            Contrast::Dark
        } else {
            Contrast::Light
        };
        assert_eq!(
            perf.glass.contrast, expected_contrast,
            "dark={dark} shell_dark={shell_dark}: compositor card panels must match scheme contrast"
        );
    }
}
