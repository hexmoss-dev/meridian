use std::{
    collections::{HashMap, HashSet},
    time::Instant,
};

use meridian_applets::{BuiltIn, Lane, Placement};
use meridian_toolkit::{canvas::Color, surface::Output};
use wayland_client::protocol::wl_surface::WlSurface;

use super::{Bars, Message, Spot, look};
use crate::{now_playing, program, system_monitor};

impl Bars {
    fn program(&self, kind: &str) -> Option<meridian_applets::program::Manifest> {
        self.enabled.as_ref()?.get(kind)
    }

    pub(super) fn place(&mut self) {
        let mut placed_single_display: Vec<&'static str> = Vec::new();
        let mut placed = HashMap::new();
        for output in &self.outputs {
            let layout = meridian_applets::layout(&Self::panel(), &output.name);
            let mut shown: Vec<Placement> = Vec::new();
            for placement in layout {
                let built_in = BuiltIn::find(placement.kind());
                let wanted = match built_in {
                    Some(built_in) => {
                        (!built_in.single_display()
                            || !placed_single_display.contains(&built_in.id))
                            && (!built_in.once
                                || !shown.iter().any(|other| other.kind() == built_in.id))
                    }
                    None => self.program(placement.kind()).is_some(),
                };
                if !wanted
                    || shown
                        .iter()
                        .any(|other| other.instance == placement.instance)
                {
                    continue;
                }
                if let Some(built_in) = built_in
                    && built_in.single_display()
                {
                    placed_single_display.push(built_in.id);
                }
                shown.push(placement);
            }
            placed.insert(output.name.clone(), shown);
        }
        self.placed = placed;
        let bars = self
            .outputs
            .iter()
            .map(|output| {
                let height = Self::height();
                let thickness = look::thickness(Self::look(), height);
                (output.name.clone(), thickness as i32)
            })
            .collect();
        self.shell.screenshots.bars_show(bars);
        let instances: Vec<String> = self
            .placed
            .values()
            .flatten()
            .map(|placement| placement.instance.clone())
            .collect();
        self.follow_built_ins(&instances);
        self.follow_programs(&instances);
        let menu_outputs = super::applets::global_menu::outputs_with_global_menu(&self.placed);
        self.shell.wayland.sync_app_menu_outputs(&menu_outputs);
        self.tell_visible();
        if self.open.as_ref().is_some_and(|open| !self.places(open)) {
            self.menu_closed();
        }
        if self.global_menu.open.as_ref().is_some_and(|open| {
            !self.places(&Spot {
                output: open.output.clone(),
                instance: open.instance.clone(),
            })
        }) {
            self.close_global_menu();
        }
    }

    pub(super) fn tell_visible(&self) {
        for (instance, applet) in &self.programs {
            let visible = self.placed.iter().any(|(output, placements)| {
                !self.covered.contains(output)
                    && placements
                        .iter()
                        .any(|placement| placement.instance == *instance)
            });
            applet.program().set_visible(visible);
        }
    }

    fn places(&self, spot: &Spot) -> bool {
        self.placed.get(&spot.output).is_some_and(|placed| {
            placed.iter().any(|placement| {
                placement.instance == spot.instance
                    || Spot::more(&spot.output, placement.lane) == *spot
            })
        })
    }

    pub(super) fn left_out(&mut self, output: &str, lane: Lane, run: usize, left: Vec<String>) {
        if left.is_empty() {
            self.left_out.remove(&(output.to_owned(), lane, run));
        } else {
            self.left_out.insert((output.to_owned(), lane, run), left);
        }
        let none_left = !self
            .left_out
            .keys()
            .any(|(of, of_lane, _)| of == output && *of_lane == lane);
        if none_left && self.open.as_ref() == Some(&Spot::more(output, lane)) {
            self.menu_closed();
        }
    }

    pub(super) fn more(&mut self, output: &str, lane: Lane) {
        let spot = Spot::more(output, lane);
        if self.open.as_ref() == Some(&spot) {
            self.menu_closed();
        } else {
            self.open(spot);
        }
    }

    fn follow_built_ins(&mut self, placed: &[String]) {
        let of = |kind: &'static str| {
            placed
                .iter()
                .filter(move |instance| meridian_applets::kind(instance) == kind)
        };
        let panel = Self::panel();
        self.monitors = of("system-monitor")
            .map(|instance| {
                (
                    instance.clone(),
                    system_monitor::Choice::for_instance(&panel, instance),
                )
            })
            .collect();
        self.looks = of("now-playing")
            .map(|instance| {
                (
                    instance.clone(),
                    now_playing::Look::for_instance(&panel, instance),
                )
            })
            .collect();
        if self.monitors.is_empty() {
            self.readings = None;
        } else if self.readings.is_none() {
            let sender = self.sender.clone();
            self.readings = Some(
                self.shell
                    .monitor
                    .follow(move || sender.send(Message::Readings)),
            );
        }
    }

    fn follow_programs(&mut self, placed: &[String]) {
        let mut running = std::mem::take(&mut self.programs);
        for instance in placed {
            let kind = meridian_applets::kind(instance);
            if BuiltIn::find(kind).is_some() {
                continue;
            }
            let Some(manifest) = self.program(kind) else {
                continue;
            };
            // One approved at another commit, or whose manifest was edited,
            // is started again.
            if let Some(applet) = running
                .remove(instance)
                .filter(|applet| *applet.program().manifest() == manifest)
            {
                self.programs.insert(instance.clone(), applet);
                continue;
            }
            let settings = meridian_applets::settings::json(&meridian_applets::settings::values(
                &Self::panel(),
                instance,
                &manifest.settings,
            ));
            let program = program::Program::start(manifest, instance, "panel", settings);
            let told = instance.clone();
            let applet =
                program::Applet::new(program, &self.shell.display, &self.sender, move |event| {
                    Message::Program(told.clone(), event)
                });
            self.programs.insert(instance.clone(), applet);
        }
    }

    pub(super) fn made(&mut self, output: String, surface: &WlSurface) {
        if self.outputs.iter().any(|shown| shown.name == output) {
            self.surfaces.insert(output, surface.clone());
        }
        self.sync_awake_surface();
    }

    pub(super) fn outputs(&mut self, outputs: Vec<Output>) {
        self.outputs = outputs;
        self.playback.set_outputs(&self.outputs);
        let live: Vec<&str> = self
            .outputs
            .iter()
            .map(|shown| shown.name.as_str())
            .collect();
        self.surfaces
            .retain(|name, _| live.iter().any(|shown| *shown == name));
        self.shades
            .retain(|name, _| live.iter().any(|shown| *shown == name));
        retain_output_maps(
            &live,
            &mut self.covered,
            &mut self.tints,
            &mut self.left_out,
        );
        self.card_buttons
            .retain(|(name, _), _| live.iter().any(|shown| *shown == name));
        self.wheels.retain_outputs(&self.outputs);
        self.global_menu.retain_outputs(&live);
        self.sync_awake_surface();
        self.place();
    }

    fn sync_awake_surface(&mut self) {
        if let Some(kept) = self.kept_on.as_deref()
            && let Some(surface) = self.surfaces.get(kept)
        {
            self.shell.wayland.always_shows(Some(surface.clone()));
            return;
        }
        let next = self.outputs.iter().find_map(|output| {
            self.surfaces
                .get(&output.name)
                .map(|surface| (output.name.clone(), surface.clone()))
        });
        if let Some((output, surface)) = next {
            self.kept_on = Some(output);
            self.shell.wayland.always_shows(Some(surface));
        } else {
            self.kept_on = None;
            self.shell.wayland.always_shows(None);
        }
    }

    pub(super) fn behind(&mut self, output: String, light: f32) -> bool {
        let entry = self.shades.entry(output.clone()).or_default();
        let (changed, wake) = entry.tracker.update_at(light, Instant::now());
        match wake {
            Some(wait) => {
                if entry.timer.is_none() {
                    entry.timer = Some(self.sender.after(wait, Message::ShadeSettle(output)));
                }
            }
            None => entry.timer = None,
        }
        changed
    }

    pub(super) fn shade_settle(&mut self, output: &str) -> bool {
        let Some(entry) = self.shades.get_mut(output) else {
            return false;
        };
        entry.timer = None;
        let (changed, wake) = entry.tracker.tick_at(Instant::now());
        if let Some(wait) = wake {
            entry.timer = Some(
                self.sender
                    .after(wait, Message::ShadeSettle(output.to_owned())),
            );
        }
        changed
    }
}
pub(super) fn retain_output_maps(
    live: &[&str],
    covered: &mut HashSet<String>,
    tints: &mut HashMap<String, Color>,
    left_out: &mut HashMap<(String, Lane, usize), Vec<String>>,
) {
    covered.retain(|name| live.iter().any(|shown| *shown == name));
    tints.retain(|name, _| live.iter().any(|shown| *shown == name));
    left_out.retain(|(name, _, _), _| live.iter().any(|shown| *shown == name));
}
