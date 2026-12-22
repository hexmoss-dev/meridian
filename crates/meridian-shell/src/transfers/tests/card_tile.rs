use meridian_toolkit::{
    Align, Context, Placed, View, WidgetLayout,
    surface::{Component, Surface, WindowOptions, window},
    testing::Driver,
};

use super::super::*;

#[test]
fn card_caps_width_with_long_titles_and_details() {
    #[derive(Clone)]
    enum Msg {
        Placed(Placed),
        Act,
    }
    struct Probe {
        entries: Vec<Transfer>,
        placed: Option<Placed>,
    }
    impl Component for Probe {
        type Message = Msg;
        fn update(&mut self, msg: Msg) {
            if let Msg::Placed(placed) = msg {
                self.placed = Some(placed);
            }
        }
        fn view(&self, _: &Context) -> Vec<Surface<Msg>> {
            let view: View<Msg> = crate::program::applet_card(card(
                &self.entries,
                |_| Msg::Act,
                |_| Msg::Act,
                |_| Msg::Act,
                |_| Msg::Act,
            ))
            .align(Align::Start, Align::Start)
            .on_placed(Msg::Placed);
            vec![window("transfers-probe", WindowOptions::default(), view)]
        }
    }
    let long = "a".repeat(250);
    let entries = vec![Transfer {
        key: TransferKey {
            sender: ":1.1".into(),
            id: "1".into(),
        },
        title: format!("Copying “{long}.tar.zst” to “{long}”"),
        detail: format!("120 MB of 400 MB, 5 seconds left ({long})"),
        progress: Some(0.3),
        state: TransferState::Running,
        pausable: true,
        cancellable: true,
        can_open: true,
        app_id: Some("org.example.Files".into()),
        targets: Vec::new(),
    }];
    let driver = Driver::with_size(1200.0, 800.0, |_| Probe {
        entries,
        placed: None,
    });
    let width = driver
        .with(|probe| probe.placed)
        .expect("card laid out")
        .width;
    assert!(
        width <= CARD_MAX_WIDTH + 30.0,
        "transfers card must stay capped, got {width}px"
    );
}

fn sample_transfer(id: &str, state: TransferState, progress: Option<f32>) -> Transfer {
    Transfer {
        key: TransferKey {
            sender: ":1.1".into(),
            id: id.into(),
        },
        title: format!("Transfer {id}"),
        detail: String::new(),
        progress,
        state,
        pausable: true,
        cancellable: true,
        can_open: false,
        app_id: None,
        targets: Vec::new(),
    }
}

#[test]
fn card_and_tile_lay_out_paused_and_pausable_entries() {
    #[derive(Clone)]
    enum Msg {
        Placed(Placed),
        Act,
    }
    struct Probe(Vec<Transfer>, Summary, Option<Placed>);
    impl Component for Probe {
        type Message = Msg;
        fn update(&mut self, msg: Msg) {
            if let Msg::Placed(placed) = msg {
                self.2 = Some(placed);
            }
        }
        fn view(&self, _: &Context) -> Vec<Surface<Msg>> {
            let card_view = crate::program::applet_card(card(
                &self.0,
                |_| Msg::Act,
                |_| Msg::Act,
                |_| Msg::Act,
                |_| Msg::Act,
            ));
            let view: View<Msg> = column(vec![tile(&self.1, 48.0), card_view])
                .spacing(8.0)
                .align(Align::Start, Align::Start)
                .on_placed(Msg::Placed)
                .into();
            vec![window("transfers-paused", WindowOptions::default(), view)]
        }
    }
    let entries = vec![
        sample_transfer("1", TransferState::Running, Some(0.45)),
        sample_transfer("2", TransferState::Paused, None),
    ];
    let summary = Summary {
        total: 2,
        active: 2,
        progress: None,
        waiting: false,
        paused: true,
        failed: false,
    };
    let driver = Driver::with_size(800.0, 600.0, |_| Probe(entries, summary, None));
    let placed = driver.with(|probe| probe.2).expect("paused card laid out");
    assert!(placed.width >= CARD_MIN_WIDTH && placed.height > 0.0);
}

fn resolve_paint(paint: Paint, style: &meridian_toolkit::style::Style) -> [f32; 4] {
    match paint {
        Paint::Color(color) => color,
        Paint::Styled { of, opacity } => {
            meridian_toolkit::style::alpha(resolve_paint(of(style), style), opacity)
        }
        Paint::Foreground(_) => panic!("unexpected relative foreground paint"),
        _ => panic!("unsupported paint variant"),
    }
}

fn composite_over(fg: [f32; 4], bg: [f32; 4]) -> [f32; 4] {
    let a = fg[3];
    [
        fg[0] * a + bg[0] * (1.0 - a),
        fg[1] * a + bg[1] * (1.0 - a),
        fg[2] * a + bg[2] * (1.0 - a),
        1.0,
    ]
}

fn sample_summary(
    active: usize,
    progress: Option<f32>,
    waiting: bool,
    paused: bool,
    failed: bool,
) -> Summary {
    Summary {
        total: active.max(1),
        active,
        progress,
        waiting,
        paused,
        failed,
    }
}

#[test]
fn tile_palette_selects_state_paints() {
    let active = sample_summary(1, Some(0.5), false, false, false);
    let waiting = sample_summary(1, Some(0.5), true, false, false);
    let paused = sample_summary(1, Some(0.5), false, true, false);
    let failed = sample_summary(0, Some(0.5), false, false, true);
    let failed_with_active = sample_summary(1, Some(0.5), false, false, true);

    assert_eq!(
        tile_palette(&active),
        TilePalette {
            background: TILE_ACCENT,
            foreground: TILE_ON_ACCENT,
        }
    );
    assert_eq!(tile_palette(&failed_with_active), tile_palette(&active));
    assert_eq!(tile_palette(&paused), tile_palette(&active));
    assert_eq!(
        tile_palette(&waiting),
        TilePalette {
            background: paint::WARNING,
            foreground: paint::ON_WARNING,
        }
    );
    assert_eq!(
        tile_palette(&failed),
        TilePalette {
            background: paint::ERROR,
            foreground: paint::ON_ERROR,
        }
    );
}

#[test]
fn tile_palette_meets_wcag_contrast_in_light_and_dark() {
    use meridian_toolkit::style::{Choices, Scheme, Style, contrast_ratio};

    let states = [
        ("active", sample_summary(1, Some(0.5), false, false, false)),
        ("waiting", sample_summary(1, Some(0.5), true, false, false)),
        ("paused", sample_summary(1, Some(0.5), false, true, false)),
        ("failed", sample_summary(0, Some(0.5), false, false, true)),
    ];
    for scheme in [Scheme::Light, Scheme::Dark] {
        for preset in meridian_accent::NAMED {
            let style = Style::new(Choices {
                scheme,
                accent: preset.color,
                ..Choices::default()
            });
            for (name, summary) in &states {
                let palette = tile_palette(summary);
                let bg = resolve_paint(palette.background, &style);
                let fg = resolve_paint(palette.foreground, &style);
                let ratio = contrast_ratio(bg, composite_over(fg, bg));
                assert!(
                    ratio >= 4.5,
                    "{name} contrast {ratio:.2} < 4.5 in {scheme:?} ({})",
                    preset.name
                );
            }
        }
    }
}

#[derive(Clone)]
enum TileProbeMsg {
    Placed(Placed),
}

struct TileProbe<F>(F, Option<Placed>);

impl<F: Fn() -> View<TileProbeMsg>> Component for TileProbe<F> {
    type Message = TileProbeMsg;
    fn update(&mut self, TileProbeMsg::Placed(placed): TileProbeMsg) {
        self.1 = Some(placed);
    }
    fn view(&self, _: &Context) -> Vec<Surface<TileProbeMsg>> {
        let view = (self.0)()
            .align(Align::Start, Align::Start)
            .on_placed(TileProbeMsg::Placed);
        vec![window("transfers-tile", WindowOptions::default(), view)]
    }
}

#[test]
fn tile_geometry_and_spinner_clear_ring_across_dock_sizes() {
    let indeterminate = sample_summary(1, None, false, false, false);
    for size in [32.0_f32, 40.0, 48.0, 64.0, 96.0] {
        let inner = tile_size(size);
        let stroke = (inner * RING_STROKE_RATIO).clamp(2.0, 5.0);
        let icon_size = (inner * ICON_RATIO).round();
        let ring_inner_radius = (0.5 - RING_INSET) * inner - stroke / 2.0;
        assert_eq!(inner, (size * (52.0 / 64.0)).round());
        assert!(meridian_toolkit::style::control_radius(inner) < inner / 2.0 - 0.01);
        assert!(RING_INSET * inner > stroke / 2.0 + 1.0);
        assert!(ring_inner_radius > icon_size * 0.5);

        let summary = indeterminate.clone();
        let driver = Driver::with_size(200.0, 200.0, |_| {
            TileProbe(move || tile_center(&summary, icon_size), None)
        });
        let placed = driver.with(|probe| probe.1).expect("spinner laid out");
        let visual_side = placed.width.max(placed.height) * tile_spinner_scale(icon_size);
        assert!(
            visual_side * 0.5 < ring_inner_radius,
            "scaled spinner ({visual_side}px) must clear inner ring ({:.2}px) at {size}",
            ring_inner_radius * 2.0
        );
        assert!((visual_side - icon_size).abs() < 0.01);
    }
    assert!(meridian_toolkit::style::control_radius(BADGE_MIN) < BADGE_MIN / 2.0 - 0.01);
}

#[test]
fn tile_lays_out_all_states_and_multi_badge() {
    let cases = [
        (
            "active",
            sample_summary(1, Some(0.65), false, false, false),
            None,
        ),
        (
            "indeterminate",
            sample_summary(1, None, false, false, false),
            None,
        ),
        (
            "waiting",
            sample_summary(1, Some(0.4), true, false, false),
            None,
        ),
        (
            "paused",
            sample_summary(1, Some(0.3), false, true, false),
            None,
        ),
        (
            "failed",
            sample_summary(0, Some(0.8), false, false, true),
            None,
        ),
        (
            "multi",
            sample_summary(3, Some(0.5), false, false, false),
            Some("3"),
        ),
    ];
    for (name, summary, expected_badge) in cases {
        let driver = Driver::with_size(200.0, 200.0, |_| {
            TileProbe(move || tile(&summary, 48.0), None)
        });
        let placed = driver
            .with(|probe| probe.1)
            .unwrap_or_else(|| panic!("{name} tile laid out"));
        assert!(placed.width >= 48.0 && placed.height >= 48.0);
        if let Some(badge) = expected_badge {
            assert!(driver.shows(badge), "{name} tile missing badge {badge}");
        }
    }
}
