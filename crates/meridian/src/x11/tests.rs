use meridian_config::groups::{Antialiasing, Hinting};

use super::xsettings;
use crate::{
    settings::{Desktop, ToolkitLook},
    xwayland::wm::{Asked, Setting},
};

fn told(scale: f64, desktop: &Desktop) -> std::collections::HashMap<String, Setting> {
    let Asked::Settings(settings) = xsettings(scale, desktop) else {
        panic!("settings");
    };
    settings.into_iter().collect()
}

#[test]
fn a_scale_of_one_and_a_half_is_told_as_dpi_and_a_whole_factor() {
    let told = told(1.5, &Desktop::default());
    assert_eq!(told["Xft/DPI"], Setting::Integer(147_456));
    assert_eq!(told["Gdk/WindowScalingFactor"], Setting::Integer(1));
    assert_eq!(told["Gdk/UnscaledDPI"], Setting::Integer(147_456));
    assert!(!told.contains_key("Net/ThemeName"));
}

#[test]
fn the_look_is_told_as_x11_toolkits_name_it() {
    let mut desktop = Desktop::default();
    desktop.animations.enabled = false;
    desktop.look.icon_theme = "Papirus".to_owned();
    desktop.look.cursor_theme = "Adwaita".to_owned();
    desktop.look.cursor_size = 24;
    desktop.look.toolkits = Some(ToolkitLook {
        theme: "Adwaita-dark".to_owned(),
        font: "Sans 11".to_owned(),
        antialiasing: Antialiasing::Subpixel,
        hinting: Hinting::Slight,
        text_scaling: 1.25,
        sound_theme: "freedesktop".to_owned(),
        event_sounds: true,
        button_layout: "close:".to_owned(),
    });
    let told = told(2.0, &desktop);
    let string = |value: &str| Setting::String(value.to_owned());
    assert_eq!(told["Net/ThemeName"], string("Adwaita-dark"));
    assert_eq!(told["Net/IconThemeName"], string("Papirus"));
    assert_eq!(told["Gtk/FontName"], string("Sans 11"));
    assert_eq!(told["Xft/Antialias"], Setting::Integer(1));
    assert_eq!(told["Xft/RGBA"], string("rgb"));
    assert_eq!(told["Xft/Hinting"], Setting::Integer(1));
    assert_eq!(told["Xft/HintStyle"], string("hintslight"));
    assert_eq!(told["Net/SoundThemeName"], string("freedesktop"));
    assert_eq!(told["Net/EnableEventSounds"], Setting::Integer(1));
    assert_eq!(told["Gtk/DecorationLayout"], string("close:"));
    assert_eq!(told["Gtk/EnableAnimations"], Setting::Integer(0));
    assert_eq!(told["Gtk/CursorThemeName"], string("Adwaita"));
    assert_eq!(told["Gtk/CursorThemeSize"], Setting::Integer(48));
    // Text a quarter larger, on windows scaled by two.
    assert_eq!(told["Xft/DPI"], Setting::Integer(245_760));
    assert_eq!(told["Gdk/UnscaledDPI"], Setting::Integer(122_880));
}
