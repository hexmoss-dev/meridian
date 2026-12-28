use std::time::{Duration, Instant};

use super::{
    BOUNCE, Message, Row,
    hiding::Visibility,
    items::{Kind, Launch},
    layout, refresh,
};
use crate::{apps, bar::dots, config, motion};

/// Apps that open no window, or one elsewhere, stop being waited for.
const LAUNCH_WAIT: Duration = Duration::from_secs(10);

impl Row {
    pub(super) fn pressed(&mut self, key: &str) {
        let Some(item) = self.item(key) else {
            return;
        };
        match item.kind {
            Kind::Trash => {
                self.hop(key);
                self.search.close();
                apps::open_uri("trash:///");
            }
            Kind::Stack => self.open_grid(key),
            Kind::Device => {
                self.search.close();
                self.open_device(key);
            }
            Kind::Launcher => {
                self.hovered = None;
                self.search.browse(self.output.clone());
            }
            Kind::Applet => self.open_menu(key.to_owned()),
            Kind::Program => self.press_program(key, 1),
            Kind::Line | Kind::Space => {}
            Kind::App | Kind::Minimized => self.raise_or_start(key),
        }
    }

    fn rested(&mut self, key: &str) {
        let has_windows = self
            .item(key)
            .is_some_and(|item| !self.windows_of(item).is_empty());
        if has_windows {
            self.raise_or_start(key);
        }
    }

    fn raise_or_start(&mut self, key: &str) {
        self.search.close();
        let Some(item) = self.item(key) else {
            return;
        };
        let windows = self.windows_of(item);
        let wayland = &self.shell.wayland;
        if item.kind == Kind::Minimized {
            if let Some(window) = windows.first() {
                wayland.activate(window.id);
            }
            return;
        }
        if windows.is_empty() {
            self.launch(key, false);
            return;
        }
        // The app's windows on the target workspace come forward together, the
        // one used last on top; if all are minimized only that one comes back.
        // A click never puts an app away, nor starts another copy of it: New
        // Window is in its menu.
        for id in windows_to_activate(&windows) {
            wayland.activate(id);
        }
    }

    pub(super) fn launch(&mut self, key: &str, new_window: bool) {
        let Some(app) = self.item(key).and_then(|item| item.app.clone()) else {
            return;
        };
        if motion::spatial_enabled() {
            let windows = self.item(key).map_or(0, |item| item.windows.len());
            if let Some(item) = self.item_mut(key) {
                item.launched = Some(Launch {
                    at: Instant::now(),
                    windows,
                    leaps: None,
                });
            }
            self.timers.insert(
                format!("wait:{key}"),
                self.sender
                    .after(LAUNCH_WAIT, Message::WaitedFor(key.to_owned())),
            );
        }
        apps::launch(&app, new_window);
    }

    pub(super) fn hop(&mut self, key: &str) {
        if !motion::spatial_enabled() {
            return;
        }
        if let Some(item) = self.item_mut(key) {
            item.launched = Some(Launch {
                at: Instant::now(),
                windows: 0,
                leaps: Some(1),
            });
        }
        self.landing(key, 1);
    }

    pub(super) fn land_leap(&mut self, key: &str) {
        let Some(launched) = self.item(key).and_then(|item| item.launched) else {
            return;
        };
        if launched.leaps.is_some() {
            return;
        }
        self.timers.remove(&format!("wait:{key}"));
        let Some(leaps) = bounce_leaps_for(&config::get(), launched.at.elapsed()) else {
            self.landed(key);
            return;
        };
        if let Some(item) = self.item_mut(key) {
            item.launched = Some(Launch {
                leaps: Some(leaps),
                ..launched
            });
        }
        self.landing(key, leaps);
    }

    fn landing(&mut self, key: &str, leaps: u32) {
        let Some(launched) = self.item(key).and_then(|item| item.launched) else {
            return;
        };
        let Some(left) = bounce_remaining_for(&config::get(), launched.at.elapsed(), leaps) else {
            self.landed(key);
            return;
        };
        self.timers.insert(
            format!("leap:{key}"),
            self.sender.after(left, Message::Landed(key.to_owned())),
        );
    }

    /// Goes over the card while it shows the apps, shown whether or not it
    /// hides otherwise, for the apps to be started from and dragged onto,
    /// and goes as it closes.
    fn show_over_apps(&mut self, shown: bool) {
        if std::mem::replace(&mut self.over_apps, shown) == shown {
            return;
        }
        if shown {
            self.reveal(true);
        } else {
            self.hide_now();
        }
    }

    pub(super) fn zoom_to(&mut self, magnified: bool) {
        if std::mem::replace(&mut self.zoom, magnified) == magnified {
            return;
        }
        self.zoom_moved = None;
        let settle = motion::settles(meridian_toolkit::Spring::QUICK);
        self.zooming = (!settle.is_zero()).then(|| self.sender.after(settle, Message::Zoomed));
    }

    pub(super) fn zoomed(&mut self) -> bool {
        let settle = motion::settles(meridian_toolkit::Spring::QUICK);
        if let Some(left) = zoom_remaining(self.zoom_moved.take(), Instant::now(), settle) {
            self.zooming = Some(self.sender.after(left, Message::Zoomed));
            return false;
        }
        self.zooming.take().is_some()
    }

    pub(super) fn pointed(&mut self, at: Option<f32>) -> (bool, bool) {
        let Some(x) = at else {
            self.wheel.reset();
            if !std::mem::take(&mut self.pointer_inside) {
                return (false, false);
            }
            if self.menu.is_none() && self.magnifies() {
                self.zoom_to(false);
            }
            self.hovered = None;
            self.hide_soon();
            return (true, true);
        };
        let entered = !self.pointer_inside;
        if entered {
            self.pointer_inside = true;
            if self.visibility != Visibility::Always {
                self.reveal(true);
            }
        }
        // An open menu holds the icons at rest, so that it stays by its
        // own, and none grows while one is dragged.
        if self.menu.is_none() && !self.dragging() && self.magnifies() {
            let previous = self.pointer;
            let moved = !self.zoom || previous.is_none_or(|was| (was - x).abs() > 1e-3);
            if moved {
                let effective = if !entered && self.zoom && self.whole_edge() {
                    let pieces = self.pieces();
                    let sizing = self.sizing();
                    let span = self.span();
                    layout::pointer_in_reach(&pieces, &sizing, span, x)
                        || previous.is_some_and(|was| {
                            layout::pointer_in_reach(&pieces, &sizing, span, was)
                        })
                } else {
                    true
                };
                self.pointer = Some(x);
                if effective {
                    if self.zoom && self.zooming.is_some() {
                        self.zoom_moved = Some(Instant::now());
                    }
                    self.zoom_to(true);
                    return (true, entered);
                }
            }
            return (entered, entered);
        }
        (entered, entered)
    }

    pub(super) fn step(&mut self, delta: meridian_toolkit::ScrollDelta) {
        if dock_wheel_blocked(self.over_apps, self.menu.is_some(), self.sunk) {
            self.wheel.reset();
            return;
        }
        let Some(output) = self.output.as_deref() else {
            self.wheel.reset();
            return;
        };
        let steps = self.wheel.push(delta);
        if steps != 0 {
            dots::step_on(&self.shell.wayland, Some(output), steps);
        }
    }

    pub(super) fn applet_settings_changed(&mut self) {
        self.reload_settings();
        self.programs_take_settings(&config::get());
        self.follow_built_ins(&self.applets());
        self.readings_came();
        self.refresh();
    }

    pub(super) fn hovered(&mut self, key: String, over: bool) -> bool {
        if !over {
            let took_under = self.under.take_if(|under| *under == key).is_some();
            let took_hovered = self.hovered.take_if(|hovered| *hovered == key).is_some();
            return took_under || took_hovered;
        }
        if self.under.as_ref() != Some(&key) {
            if self.menu.is_none() && !self.dragging() {
                self.hovered = Some(key.clone());
            }
            self.under = Some(key);
            return true;
        }
        false
    }

    fn overview(&mut self, open: bool) {
        self.in_overview = open;
        if open {
            if config::get::<meridian_config::groups::Windows>().overview_hides_dock {
                if self.following {
                    self.reveal(false);
                }
            } else {
                self.reveal(true);
            }
        } else {
            self.hide_now();
        }
    }

    fn landed(&mut self, key: &str) {
        self.timers.remove(&format!("leap:{key}"));
        if let Some(item) = self.item_mut(key) {
            item.launched = None;
        }
    }

    pub(super) fn window_moved(&mut self) -> bool {
        let mut changed = false;
        if self.visibility != Visibility::Always {
            self.keep_clear();
            changed = true;
        }
        // Windows go to other workspaces, and workspaces are switched, as
        // their boxes empty and fill.
        if self.settings().current_workspace_only
            && refresh::here(&self.shell.wayland.windows()) != self.shown_here
        {
            self.refresh();
            changed = true;
        }
        changed
    }

    pub(super) fn update_interaction(&mut self, message: Message) {
        match message {
            Message::Pointer(at) => {
                let _ = self.pointed(at);
            }
            Message::Zoomed => {
                let _ = self.zoomed();
            }
            Message::Hovered(key, over) => {
                let _ = self.hovered(key, over);
            }
            Message::Pressed(key) => self.pressed(&key),
            Message::Rested(key) => self.rested(&key),
            Message::Secondary(key) => self.open_menu(key),
            Message::Middle(key) => match self.item(&key).map(|item| item.kind) {
                Some(Kind::App) => self.launch(&key, true),
                Some(Kind::Applet) => self.play_pause(&key),
                Some(Kind::Program) => self.press_program(&key, 2),
                _ => {}
            },
            Message::Wheel(delta) => self.step(delta),
            Message::WheelEnd => self.wheel.reset(),
            Message::MenuClosed | Message::FileDragged(meridian_toolkit::DragPhase::Began) => {
                self.menu_closed();
            }
            Message::Chose(key, choice) => self.chose(&key, choice),
            Message::Overview(open) => self.overview(open),
            Message::RevealAWhile => self.reveal_a_while(),
            Message::DismissDock => self.dismiss_rise(),
            Message::Risen(rise) => self.follow_finger(rise),
            Message::OverApps(shown) => self.show_over_apps(shown),
            Message::CardMoved => {
                self.give_way_to_card();
                self.give_way_to_popup();
            }
            Message::HideNow => self.hide_now(),
            Message::Closed(key) => self.closed(&key),
            Message::Landed(key) => self.landed(&key),
            Message::WaitedFor(key) => self.land_leap(&key),
            Message::Lifted(key, x, y) => self.lift(&key, x, y),
            Message::Ended => self.put_down(),
            Message::PutBack => self.put_back(),
            Message::CarriedOver(app, x, y) => self.carried_over(app, x, y),
            Message::CarriedOff => self.carried_off(),
            Message::Dropped(dropped, x, y) => self.dropped(dropped, x, y),
            Message::Device(message) => self.handle_device_message(message),
            _ => {}
        }
    }
}

pub(super) fn dock_wheel_blocked(over_apps: bool, menu_open: bool, sunk: f32) -> bool {
    over_apps || menu_open || sunk > 0.5
}

pub(super) fn windows_to_activate(windows: &[crate::wayland::Window]) -> Vec<u32> {
    let shown: Vec<&crate::wayland::Window> =
        windows.iter().filter(|window| !window.minimized).collect();
    if shown.is_empty() {
        return windows
            .first()
            .map(|window| window.id)
            .into_iter()
            .collect();
    }
    let target = shown[0].workspace.as_ref();
    shown
        .iter()
        .rev()
        .filter(|window| match (target, window.workspace.as_ref()) {
            (None, _) => true,
            (Some((out, ws)), Some((win_out, win_ws))) => {
                out == win_out && (win_ws == ws || win_ws == "*")
            }
            (Some(_), None) => false,
        })
        .map(|window| window.id)
        .collect()
}

pub(super) fn zoom_remaining(
    moved: Option<Instant>,
    now: Instant,
    settle: Duration,
) -> Option<Duration> {
    let moved = moved?;
    settle
        .checked_sub(now.saturating_duration_since(moved))
        .filter(|left| !left.is_zero())
}

pub(super) fn bounce_leaps_for(
    motion: &meridian_config::groups::Motion,
    elapsed: Duration,
) -> Option<u32> {
    if !motion::spatial_enabled_for(motion) {
        return None;
    }
    let period = BOUNCE.as_secs_f64() / motion.speed.max(0.01);
    Some((elapsed.as_secs_f64() / period).ceil().max(1.0) as u32)
}

pub(super) fn bounce_remaining_for(
    motion: &meridian_config::groups::Motion,
    elapsed: Duration,
    leaps: u32,
) -> Option<Duration> {
    if !motion::spatial_enabled_for(motion) {
        return None;
    }
    let period = BOUNCE.as_secs_f64() / motion.speed.max(0.01);
    let ends = Duration::from_secs_f64(period * f64::from(leaps));
    Some(ends.saturating_sub(elapsed))
}
