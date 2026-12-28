use meridian_locale::tr;
use meridian_toolkit::Sender;

use super::{Bars, Message};
use crate::{
    apps,
    question::{Answer, Question, Typed},
    session,
};

pub(super) const ACTIONS: &[&str] = &[
    "control-center",
    "notification-center",
    "new-window",
    "quit-app",
    "settings",
    "lock",
    "suspend",
    "restart",
    "power-off",
    "log-out",
    "volume-up",
    "volume-down",
    "volume-mute",
    "mic-mute",
    "brightness-up",
    "brightness-down",
    "play-pause",
    "avrcp-play",
    "media-pause",
    "media-stop",
    "next-track",
    "previous-track",
];
pub(super) const BRIGHTNESS_OSD: &str = "brightness-osd";

pub(super) fn add_actions(application: &crate::actions::Actions, sender: &Sender<Message>) {
    for &name in ACTIONS {
        let told = sender.clone();
        application.add(name, None, move |_| {
            told.send(Message::Action(name.to_owned(), false));
        });
    }
    let told = sender.clone();
    application.add(BRIGHTNESS_OSD, Some("d"), move |level| {
        if let Some(level) = level.and_then(|level| f64::try_from(level).ok()) {
            told.send(Message::BrightnessShown(level.clamp(0.0, 1.0)));
        }
    });
}

impl Bars {
    /// Restart, Shut Down and Log Out close every window, so they ask
    /// first, then run again confirmed.
    pub(super) fn run_action(&mut self, name: &str, confirmed: bool) {
        match (name, confirmed) {
            ("control-center", _) => self.open_center(None),
            ("notification-center", _) => self.open_notification_center(None),
            ("new-window", _) => {
                if let Some(window) = self.focused() {
                    self.new_window(&window);
                }
            }
            ("quit-app", _) => {
                if let Some(window) = self.focused() {
                    self.quit_app(&window);
                }
            }
            ("settings", _) => apps::open_settings(),
            ("lock", _) => session::lock(),
            ("suspend", _) => session::call_logind("Suspend"),
            ("restart", true) => session::call_logind("Reboot"),
            ("power-off", true) => session::call_logind("PowerOff"),
            // Ending meridian ends the session it is.
            ("log-out", true) => meridian_control::tell("quit"),
            ("restart", false) => self.confirm(name, &tr!("restart-2"), &tr!("restart-3")),
            ("power-off", false) => {
                self.confirm(name, &tr!("shut-down"), &tr!("shut-down-2"));
            }
            ("log-out", false) => self.confirm(name, &tr!("log-out"), &tr!("log-out-2")),
            (key, _) => self.run_key(key),
        }
    }

    fn confirm(&self, action: &str, heading: &str, confirm_label: &str) {
        let question = Question {
            heading: heading.to_owned(),
            body: tr!("open-windows-close-and-whatever-is"),
            answer: confirm_label.to_owned(),
            kind: Answer::Destructive,
            answer_by_default: true,
            typed: Typed::Nothing,
        };
        let (sender, action) = (self.sender.clone(), action.to_owned());
        question.ask(&self.shell.questions, move |_| {
            sender.send(Message::Action(action, true));
        });
    }

    pub(super) fn focused(&self) -> Option<crate::wayland::Window> {
        self.shell
            .wayland
            .windows()
            .into_iter()
            .find(|window| window.activated)
    }

    pub(super) fn new_window(&self, window: &crate::wayland::Window) {
        if let Some(app) = self.shell.apps.for_app_id(&window.app_id) {
            apps::launch(&app, true);
        }
    }

    pub(super) fn quit_app(&self, quit: &crate::wayland::Window) {
        for window in self.shell.wayland.windows() {
            // A window without an app id stands for itself alone.
            let of_app = if quit.app_id.is_empty() {
                window.id == quit.id
            } else {
                window.app_id == quit.app_id
            };
            if of_app {
                self.shell.wayland.close(window.id);
            }
        }
    }
}
