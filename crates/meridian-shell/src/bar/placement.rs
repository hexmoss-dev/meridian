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
        let output_names: Vec<&str> = self
            .outputs
            .iter()
            .map(|output| output.name.as_str())
            .collect();
        let next = place_outputs(&output_names, &Self::panel(), |kind| {
            self.program(kind).is_some()
        });
        let previous = std::mem::replace(&mut self.placed, next);
        let open_lane_changed = sync_lane_overflow(
            &previous,
            &self.placed,
            &mut self.left_out,
            &mut self.lane_revisions,
            self.open.as_ref(),
        );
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
        if open_lane_changed || self.open.as_ref().is_some_and(|open| !self.places(open)) {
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
        spot_is_placed(&self.placed, &self.left_out, spot)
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
        self.lane_revisions
            .retain(|(name, _), _| live.iter().any(|shown| *shown == name));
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
        let scheme = crate::edge::shell_scheme();
        let entry = self.shades.entry(output.clone()).or_default();
        let (changed, wake) = entry.tracker.update_at(scheme, light, Instant::now());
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
        let (changed, wake) = entry
            .tracker
            .tick_at(crate::edge::shell_scheme(), Instant::now());
        if let Some(wait) = wake {
            entry.timer = Some(
                self.sender
                    .after(wait, Message::ShadeSettle(output.to_owned())),
            );
        }
        changed
    }
}
pub(super) fn place_outputs(
    outputs: &[&str],
    panel: &meridian_config::groups::Panel,
    has_program: impl Fn(&str) -> bool,
) -> HashMap<String, Vec<Placement>> {
    let mut placed = HashMap::new();
    for &output in outputs {
        let mut placed_once: Vec<String> = Vec::new();
        let layout = meridian_applets::layout(panel, output);
        let mut shown: Vec<Placement> = Vec::new();
        for placement in layout {
            let once = BuiltIn::find(placement.kind()).map(|built_in| built_in.once);
            let wanted = match once {
                Some(once) => !once || !placed_once.iter().any(|kind| kind == placement.kind()),
                None => has_program(placement.kind()),
            };
            if !wanted
                || shown
                    .iter()
                    .any(|other| other.instance == placement.instance)
            {
                continue;
            }
            if once == Some(true) {
                placed_once.push(placement.kind().to_owned());
            }
            shown.push(placement);
        }
        placed.insert(output.to_owned(), shown);
    }
    placed
}

pub(super) fn spot_is_placed(
    placed: &HashMap<String, Vec<Placement>>,
    left_out: &HashMap<(String, Lane, usize), Vec<String>>,
    spot: &Spot,
) -> bool {
    placed.get(&spot.output).is_some_and(|placed| {
        placed.iter().any(|placement| {
            placement.instance == spot.instance
                || (Spot::more(&spot.output, placement.lane) == *spot
                    && left_out
                        .keys()
                        .any(|(of, of_lane, _)| of == &spot.output && *of_lane == placement.lane))
        })
    })
}

pub(super) fn sync_lane_overflow(
    previous: &HashMap<String, Vec<Placement>>,
    current: &HashMap<String, Vec<Placement>>,
    left_out: &mut HashMap<(String, Lane, usize), Vec<String>>,
    revisions: &mut HashMap<(String, Lane), u64>,
    open: Option<&Spot>,
) -> bool {
    let mut open_changed = false;
    let outputs: HashSet<&str> = previous
        .keys()
        .chain(current.keys())
        .map(String::as_str)
        .collect();
    for output in outputs {
        let old = previous.get(output).map_or(&[][..], Vec::as_slice);
        let new = current.get(output).map_or(&[][..], Vec::as_slice);
        for lane in Lane::ALL {
            let old_lane: Vec<&Placement> = old.iter().filter(|p| p.lane == lane).collect();
            let new_lane: Vec<&Placement> = new.iter().filter(|p| p.lane == lane).collect();
            if old_lane == new_lane {
                continue;
            }
            left_out.retain(|(of, of_lane, _), _| of != output || *of_lane != lane);
            if new_lane.is_empty() {
                revisions.remove(&(output.to_owned(), lane));
            } else {
                *revisions.entry((output.to_owned(), lane)).or_insert(0) += 1;
            }
            if open.is_some_and(|spot| {
                spot.output == output
                    && (Spot::more(output, lane) == *spot
                        || old_lane.iter().any(|p| p.instance == spot.instance))
            }) {
                open_changed = true;
            }
        }
    }
    open_changed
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
