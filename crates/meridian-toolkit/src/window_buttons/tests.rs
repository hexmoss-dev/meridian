use meridian_style::{Choices, Scheme, Style};

use super::{Backdrop, window_buttons_sink};
use crate::{
    preferences::WindowButton,
    surface::WindowState,
    view::{Kind, Paint, Sink},
};

fn foreground_alpha(paint: Option<Paint>) -> f32 {
    match paint {
        Some(Paint::Foreground(alpha)) => alpha,
        other => panic!("expected Foreground paint, got {other:?}"),
    }
}

#[test]
fn neutral_glass_window_buttons_keep_legible_rest_and_unfocused_opacity() {
    let app_glass = Style::new(Choices {
        scheme: Scheme::Dark,
        app: true,
        glass: true,
        glass_apps: true,
        colored_window_buttons: false,
        ..Choices::default()
    });
    let buttons = [
        WindowButton::Minimize,
        WindowButton::Maximize,
        WindowButton::Close,
    ];
    for backdrop in [Backdrop::Floating, Backdrop::Page(None)] {
        let active_view = window_buttons_sink(
            &buttons,
            WindowState {
                active: true,
                ..WindowState::default()
            },
            &Sink::Tell(()),
            backdrop,
        )
        .styled_in(&app_glass);
        let Kind::Boxed(boxed) = &active_view.kind else {
            panic!("expected row of window buttons");
        };
        for child in &boxed.children {
            let alpha = foreground_alpha(child.look.foreground);
            assert!(
                alpha >= 0.70,
                "active neutral glass window button alpha {alpha} must stay legible (>= 0.70)"
            );
        }

        let unfocused_view = window_buttons_sink(
            &buttons,
            WindowState {
                active: false,
                ..WindowState::default()
            },
            &Sink::Tell(()),
            backdrop,
        )
        .styled_in(&app_glass);
        let Kind::Boxed(boxed) = &unfocused_view.kind else {
            panic!("expected row of window buttons");
        };
        for child in &boxed.children {
            let alpha = foreground_alpha(child.look.foreground);
            assert!(
                alpha >= 0.45,
                "unfocused neutral glass window button alpha {alpha} must stay legible (>= 0.45)"
            );
        }
    }
}
