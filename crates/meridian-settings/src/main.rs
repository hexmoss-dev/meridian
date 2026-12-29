//! meridian-settings: the settings of the Meridian session.

mod about;
mod accounts;
mod app_catalog;
mod appearance;
mod applet_sources;
mod applets;
mod arrangement;
mod autostart;
mod behaviour;
mod bluetooth;
mod bus;
mod config;
mod connection_details;
mod connectivity;
mod control_center;
mod cursors;
mod dark_choice;
mod date_time;
mod default_apps;
mod displays;
mod dock;
mod edge_style;
mod fonts;
mod keyboard;
mod mobile_network;
mod mouse;
mod multitasking;
mod network;
mod notifications;
mod panel;
mod passwd;
mod passwords;
mod power;
mod privacy;
mod rows;
mod screen_time;
mod search;
mod shortcuts;
mod sound;
mod streaming;
mod tailscale;
mod themes;
mod users;
mod virtual_networks;
mod wallpapers;
mod wifi;
mod window;
mod window_rules;

use std::process::ExitCode;

use meridian_locale::tr;
use meridian_toolkit::{About, Program};

use crate::window::{Message, Settings};

fn main() -> ExitCode {
    meridian_malloc::share_arenas();
    meridian_log::init();
    let arguments: Vec<_> = std::env::args_os().skip(1).collect();
    // `--set-wallpaper` opens nothing.
    if arguments
        .first()
        .is_some_and(|first| first == "--set-wallpaper")
    {
        let Some(picture) = arguments.get(1) else {
            eprintln!("--set-wallpaper needs a picture");
            return ExitCode::FAILURE;
        };
        return set_wallpaper(&meridian_desktop::Target::of_argument(
            &picture.to_string_lossy(),
        ));
    }
    let about = About::default()
        .icon("org.hexmoss.meridian.Settings")
        .name(tr!("settings-2"))
        .version(env!("CARGO_PKG_VERSION"))
        .license(env!("CARGO_PKG_LICENSE"));
    let ran = Program::new("org.hexmoss.meridian.Settings")
        .name(tr!("settings-2"))
        .size(960, 680)
        .min_size(360, 294)
        .about(about)
        .on_arguments(shown)
        .run_on(|sender, display| {
            sender.send(Message::Outputs(display.outputs().into()));
            let told = sender.clone();
            display.on_outputs(move |outputs| told.send(Message::Outputs(outputs.into())));
            sender.send(Message::Motor(display.motor()));
            let told = sender.clone();
            display.on_motor(move |motor| told.send(Message::Motor(motor)));
            let told = sender.clone();
            display.on_touchscreen(move |_| told.send(Message::Refresh));
            Settings::new(sender, Some(display.clone()))
        });
    // As the window closes, Bluetooth is told to stop looking around.
    meridian_loop::bus::flush();
    ran
}

fn shown(arguments: &[String]) -> Vec<Message> {
    let Some(page) = arguments.first() else {
        return Vec::new();
    };
    let owner = match page.as_str() {
        "panel" => Some((applets::Owner::Panel, "panel/applets")),
        "dock" => Some((applets::Owner::Dock, "dock/applets")),
        _ => None,
    };
    if let (Some((owner, target)), Some(instance)) = (owner, arguments.get(1)) {
        return vec![
            Message::Show(target.to_owned()),
            Message::Applets(owner, applets::Message::Settings(instance.clone())),
        ];
    }
    vec![Message::Show(page.clone())]
}

fn set_wallpaper(picture: &meridian_desktop::Target) -> ExitCode {
    let Some(path) = picture.local_path() else {
        eprintln!(
            "cannot set {} as the wallpaper: not a local file",
            picture.uri()
        );
        return ExitCode::FAILURE;
    };
    match meridian_themes::set_wallpaper(&path, &config::store()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("cannot set {} as the wallpaper: {error}", picture.uri());
            ExitCode::FAILURE
        }
    }
}
