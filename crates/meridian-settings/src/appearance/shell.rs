use std::rc::Rc;

use meridian_config::groups;
use meridian_locale::tr;
use meridian_toolkit::{
    Align, Paint, Steps, View, Widget, WidgetAccess, WidgetInput, WidgetLayout, WidgetLook,
    color_of, combo_row, empty, label, list_row, parse_hex, row, section, slider, spin_button,
};

use super::{
    Appearance, Chosen, Message, SUBPAGE_ANIMATIONS, SUBPAGE_CORNERS, SUBPAGE_GLASS,
    SUBPAGE_WINDOW_BORDERS, SUBPAGE_WINDOW_CONTROLS, SWATCH, subpage_row,
};
use crate::{
    config,
    window::{Message as Shown, Ui},
};

pub(super) const RIGHT_BUTTONS: [&str; 3] = ["close", "minimize,close", "minimize,maximize,close"];
pub(super) const LEFT_BUTTONS: [&str; 3] = ["close", "close,minimize", "close,maximize,minimize"];
const SPEED: &str = "animation-speed";

pub(super) fn gradient(
    borders: &mut groups::WindowBorders,
    others: bool,
) -> &mut groups::BorderGradient {
    if others {
        &mut borders.others
    } else {
        &mut borders.focused
    }
}

impl Appearance {
    pub(super) fn shell_group(ui: &Ui) -> View<Shown> {
        let glass = config::get::<groups::Glass>();
        Self::shell_group_for(ui, &glass)
    }

    fn app_glass_rows(ui: &Ui, glass: &groups::Glass) -> Vec<View<Shown>> {
        let mut active_only = config::switch::<groups::Glass>(
            |glass| &mut glass.apps_active_only,
            "glass-apps-active-only",
            tr!("app-glass-active-window-only"),
            tr!("app-glass-renders-only-on-the-focused-window"),
        );
        if !glass.apps {
            active_only = active_only.enabled(false);
        }
        vec![
            config::switch::<groups::Glass>(
                |glass| &mut glass.apps,
                "glass-apps",
                tr!("app-glass"),
                tr!("floating-controls-and-overlays-in-apps-use-glass"),
            ),
            active_only,
            config::live_scale::<groups::Glass, _>(
                ui,
                |glass| &mut glass.apps_clarity,
                "glass-apps-clarity",
                tr!("app-clarity"),
                tr!("from-frosted-to-as-clear-as"),
                (0.0, 1.0),
            )
            .enabled(glass.apps),
        ]
    }

    fn shell_glass_rows(ui: &Ui, glass: &groups::Glass) -> [View<Shown>; 3] {
        [
            config::live_scale::<groups::Glass, _>(
                ui,
                |glass| &mut glass.clarity,
                "glass-clarity",
                tr!("clarity"),
                tr!("from-frosted-to-as-clear-as"),
                (0.0, 1.0),
            )
            .enabled(glass.enabled),
            config::switch::<groups::Glass>(
                |glass| &mut glass.tint,
                "glass-tint",
                tr!("tint-with-accent"),
                tr!("glass-leans-slightly-to-the-accent"),
            )
            .enabled(glass.enabled),
            config::live_scale::<groups::Glass, _>(
                ui,
                |glass| &mut glass.tint_strength,
                "glass-tint-strength",
                tr!("tint-strength"),
                tr!("from-just-seen-to-slight"),
                (0.0, 1.0),
            )
            .enabled(glass.enabled && glass.tint),
        ]
    }

    pub(super) fn shell_group_for(ui: &Ui, glass: &groups::Glass) -> View<Shown> {
        let mut rows = vec![config::switch::<groups::Glass>(
            |glass| &mut glass.enabled,
            "glass",
            tr!("glass"),
            tr!("what-is-behind-the-dock-the"),
        )];
        if glass.enabled {
            rows.extend(Self::app_glass_rows(ui, glass));
        }
        rows.extend(Self::shell_glass_rows(ui, glass));
        rows.push(config::switch::<groups::Appearance>(
            |appearance| &mut appearance.shell_dark,
            "shell-dark",
            tr!("always-dark"),
            tr!("the-dock-the-top-bar-and"),
        ));
        section(tr!("shell")).rows(rows).key("shell").into()
    }

    pub(super) fn subpages_group() -> View<Shown> {
        let glass = config::get::<groups::Glass>();
        let appearance = config::get::<groups::Appearance>();
        let borders = config::get::<groups::WindowBorders>();
        let motion = config::get::<groups::Motion>();
        let buttons_left = button_layout_on_left(&config::get::<groups::Windows>().button_layout);
        let on_off = |on: bool| if on { tr!("on") } else { tr!("off") };
        let corners_name = match appearance.corners {
            groups::Corners::None => tr!("none"),
            groups::Corners::Small => tr!("small"),
            groups::Corners::Default => tr!("default"),
            groups::Corners::Large => tr!("large"),
            groups::Corners::Largest => tr!("largest"),
        };
        let rows = [
            subpage_row(
                tr!("glass"),
                on_off(glass.enabled),
                SUBPAGE_GLASS,
                "glass-link",
            ),
            subpage_row(
                tr!("corners"),
                corners_name,
                SUBPAGE_CORNERS,
                "corners-link",
            ),
            subpage_row(
                tr!("window-controls"),
                if buttons_left {
                    tr!("left")
                } else {
                    tr!("right")
                },
                SUBPAGE_WINDOW_CONTROLS,
                "window-controls-link",
            ),
            subpage_row(
                tr!("window-borders"),
                on_off(borders.enabled),
                SUBPAGE_WINDOW_BORDERS,
                "window-borders-link",
            ),
            subpage_row(
                tr!("animations"),
                on_off(motion.animations),
                SUBPAGE_ANIMATIONS,
                "animations-link",
            ),
        ];
        section("").rows(rows).key("appearance-subpages").into()
    }

    pub(super) fn window_controls_group() -> View<Shown> {
        // The rows offer three sets of buttons on either side. A layout
        // written elsewhere shows as the set it comes closest to, and is
        // only rewritten when one of the rows is changed.
        let layout = config::get::<groups::Windows>().button_layout;
        let left = button_layout_on_left(&layout);
        let buttons = if layout.contains("maximize") {
            2
        } else {
            usize::from(layout.contains("minimize"))
        };
        let locked = config::locked::<groups::Windows>("button-layout", |windows| {
            windows.button_layout = if windows.button_layout == "close:" {
                ":close".to_owned()
            } else {
                "close:".to_owned()
            };
        });
        let rows = vec![
            combo_row(
                tr!("titlebar-buttons"),
                &[
                    tr!("close-only"),
                    tr!("minimize-and-close"),
                    tr!("minimize-maximize-and-close"),
                ],
                buttons,
                move |at| Shown::Appearance(Message::Buttons(Some(at), Some(left))),
            )
            .subtitle(config::subtitle_of(locked, ""))
            .enabled(!locked)
            .key("button-set")
            .into(),
            combo_row(
                tr!("button-placement"),
                &[tr!("right"), tr!("left")],
                usize::from(left),
                move |at| Shown::Appearance(Message::Buttons(Some(buttons), Some(at == 1))),
            )
            .subtitle(config::subtitle_of(locked, ""))
            .enabled(!locked)
            .key("button-side")
            .into(),
            config::switch::<groups::Appearance>(
                |appearance| &mut appearance.colored_window_buttons,
                "colored-window-buttons",
                tr!("colored-window-buttons"),
                tr!("use-red-yellow-and-green-colors-for-window-buttons"),
            ),
        ];
        section(tr!("windows")).rows(rows).key("windows").into()
    }

    pub(super) fn borders_group() -> View<Shown> {
        let borders = config::get::<groups::WindowBorders>();
        let colors = |others, title: String| {
            gradient_row(&borders, others, title)
                .enabled(borders.enabled && !borders.default_colors)
        };
        let (least, most) = groups::WindowBorders::WIDTH.into_inner();
        let rows = [
            config::switch::<groups::WindowBorders>(
                |borders| &mut borders.enabled,
                "window-borders",
                tr!("window-borders"),
                String::new(),
            ),
            config::switch::<groups::WindowBorders>(
                |borders| &mut borders.default_colors,
                "window-border-default",
                tr!("default-colors"),
                String::new(),
            )
            .enabled(borders.enabled),
            config::spin::<groups::WindowBorders>(
                |borders| &mut borders.width,
                "window-border-width",
                tr!("width"),
                tr!("in-pixels"),
                Steps::new(f64::from(least), f64::from(most), 1.0),
            )
            .enabled(borders.enabled),
            colors(false, tr!("focused-window")),
            colors(true, tr!("other-windows")),
        ];
        section(tr!("window-borders"))
            .rows(rows)
            .key("window-borders-section")
            .into()
    }

    fn animation_speed_row(ui: &Ui, motion: &groups::Motion) -> View<Shown> {
        // On a scale of doublings: half the usual speed at one end, twice
        // it at the other, and the usual in the middle.
        let speed = ui.sliding(SPEED).unwrap_or(motion.speed);
        let doublings = speed.max(0.01).log2();
        let share = f64::midpoint(doublings, 1.0).clamp(0.0, 1.0) as f32;
        let speed_locked = config::locked::<groups::Motion>(SPEED, |motion| {
            motion.speed = if (motion.speed - 1.0).abs() < 0.01 {
                2.0
            } else {
                1.0
            };
        });
        list_row(tr!("animation-speed"))
            .in_form()
            .subtitle(config::subtitle_of(
                speed_locked,
                tr!("from-half-as-fast-to-twice"),
            ))
            .suffixes([slider(share, |share, held| {
                let speed = 2_f64.powf(f64::from(share) * 2.0 - 1.0);
                let speed = (speed * 100.0).round() / 100.0;
                if held {
                    Shown::Sliding(SPEED, Some(speed))
                } else {
                    Shown::Both(Rc::from([
                        Shown::Sliding(SPEED, None),
                        config::changing::<groups::Motion>(move |motion| {
                            motion.speed = speed;
                        }),
                    ]))
                }
            })])
            .key(SPEED)
            .enabled(motion.animations && !speed_locked)
            .into()
    }

    pub(super) fn motion_group(ui: &Ui) -> View<Shown> {
        let motion = config::get::<groups::Motion>();
        let rows = [
            config::switch::<groups::Motion>(
                |motion| &mut motion.animations,
                "enable-animations",
                tr!("animations"),
                tr!("windows-open-close-and-change-size"),
            ),
            Self::animation_speed_row(ui, &motion),
            config::choices::<groups::Motion, _>(
                |motion| &mut motion.minimize_effect,
                "minimize-effect",
                tr!("minimize-effect"),
                "",
                vec![
                    (groups::MinimizeEffect::Scale, tr!("scale")),
                    (groups::MinimizeEffect::MagicLamp, tr!("magic-lamp")),
                ],
            )
            .enabled(motion.animations),
            config::choices::<groups::Motion, _>(
                |motion| &mut motion.style,
                "motion-style",
                tr!("motion-style"),
                "",
                vec![
                    (groups::MotionStyle::DepthPeel, tr!("depth-peel")),
                    (groups::MotionStyle::MagneticFan, tr!("magnetic-fan")),
                    (groups::MotionStyle::StackLift, tr!("stack-lift")),
                ],
            )
            .enabled(motion.animations),
        ];
        section(tr!("animations")).rows(rows).key("motion").into()
    }
}

fn button_layout_on_left(layout: &str) -> bool {
    match (layout.find("close"), layout.find(':')) {
        (Some(close), Some(colon)) => close < colon,
        (Some(_), None) => true,
        (None, _) => false,
    }
}

fn gradient_row(borders: &groups::WindowBorders, others: bool, title: String) -> View<Shown> {
    let mut borders = borders.clone();
    let groups::BorderGradient { start, end, angle } = gradient(&mut borders, others).clone();
    let swatch = |text: &str, end: bool| {
        empty()
            .min_size(SWATCH, SWATCH)
            .radius(meridian_toolkit::style::control_radius(SWATCH))
            .background(parse_hex(text).map_or([0.0; 4], color_of))
            .border(1.0, Paint::Foreground(0.15))
            .accessible_name(if end {
                tr!("end-color")
            } else {
                tr!("start-color")
            })
            .on_press(Shown::Appearance(Message::ChooseColor(Chosen::Border {
                others,
                end,
            })))
            .align(Align::Center, Align::Center)
            .key(("swatch", end))
    };
    let angle = row![
        spin_button(
            f64::from(angle),
            Steps::new(0.0, 359.0, 15.0).wrapping(),
            move |angle| {
                let angle = angle.round() as u32;
                config::changing::<groups::WindowBorders>(move |borders| {
                    gradient(borders, others).angle = angle;
                })
            },
        )
        .accessible_name(tr!("angle"))
        .align(Align::Center, Align::Center)
        .key("angle"),
        label("°")
            .opacity(meridian_toolkit::style::DIM)
            .align(Align::Center, Align::Center),
    ]
    .spacing(4.0)
    .align(Align::Center, Align::Center);
    list_row(title)
        .suffix(swatch(&start, false))
        .suffix(swatch(&end, true))
        .suffix(angle)
        .key(if others {
            "window-border-others"
        } else {
            "window-border-focused"
        })
        .into()
}
