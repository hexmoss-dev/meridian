//! HDR on the card: a control that switches it, there only while a display
//! can show it, which with more than one such display opens a page of
//! them, and transforms into a peak brightness slider while HDR is enabled.
//! The displays are followed as display settings follow them.

use meridian_locale::tr;
use std::{cell::RefCell, os::fd::AsFd, rc::Rc};

use meridian_config::groups;
use meridian_displays::{arrangement::Head, client::Outputs};
use meridian_toolkit::{Sender, View, WidgetAccess, style::Style};

use super::{
    Event, Page,
    controls::{CARD_TILES, Control, plain_tile},
    parts::{choice, page},
    sound::{Slider, slider_button, slider_tile},
};
use crate::{
    bar::{Bars, Message},
    control_center::layout::Size,
};

const PEAK_RANGE: f64 = 1000.0;
const PEAK_FLOOR: f64 = 100.0;
const PEAK_STEP: f64 = 10.0;

pub(super) struct Hdr {
    outputs: Rc<RefCell<Outputs>>,
    _watch: meridian_loop::Source,
}

impl Hdr {
    pub(super) fn new(sender: &Sender<Message>) -> Option<Self> {
        let outputs = Outputs::connect()
            .inspect_err(|error| tracing::warn!("cannot follow the displays' HDR: {error}"))
            .ok()?;
        let fd = outputs
            .as_fd()
            .try_clone_to_owned()
            .inspect_err(|error| tracing::warn!("cannot follow the displays' HDR: {error}"))
            .ok()?;
        let outputs = Rc::new(RefCell::new(outputs));
        let (followed, sender) = (Rc::downgrade(&outputs), sender.clone());
        let watch = meridian_loop::readable(fd, move || {
            let Some(outputs) = followed.upgrade() else {
                return false;
            };
            let changed = outputs.borrow_mut().dispatch();
            match changed {
                Ok(changed) => {
                    if changed {
                        sender.send(Message::Center(Event::Changed));
                    }
                    true
                }
                Err(error) => {
                    tracing::warn!("cannot follow the displays' HDR: {error}");
                    sender.send(Message::Center(Event::HdrLost));
                    false
                }
            }
        })
        .inspect_err(|error| tracing::warn!("cannot follow the displays' HDR: {error}"))
        .ok()?;
        Some(Self {
            outputs,
            _watch: watch,
        })
    }

    pub(super) fn capable(&self) -> Vec<Head> {
        self.outputs
            .borrow()
            .heads()
            .into_iter()
            .filter(|head| head.enabled && head.hdr_capable)
            .collect()
    }

    pub(super) fn switch(&self, name: &str) {
        let switched = {
            let mut outputs = self.outputs.borrow_mut();
            let on = !outputs
                .heads()
                .iter()
                .any(|head| head.name == name && head.hdr);
            outputs
                .set_hdr(name, on)
                .map(|applied| applied.then(|| (outputs.heads(), outputs.setups())))
        };
        match switched {
            Ok(Some((heads, setups))) => {
                let connected: Vec<_> = heads.iter().map(Head::identity).collect();
                let saved = crate::config::get::<groups::Displays>();
                let primary = saved.primary_connector(&connected);
                let layout = setups
                    .iter()
                    .map(|setup| setup.kept(Some(setup.head.name.as_str()) == primary.as_deref()))
                    .collect();
                let ten_bit: Vec<_> = setups
                    .iter()
                    .filter(|setup| setup.head.ten_bit_capable && !setup.head.hdr)
                    .map(|setup| (setup.head.identity(), setup.head.ten_bit))
                    .collect();
                crate::config::change::<groups::Displays>(move |displays| {
                    displays.save_layout(layout, &ten_bit);
                });
            }
            Ok(None) => tracing::warn!("{name} did not switch HDR"),
            Err(error) => tracing::warn!("cannot switch HDR on {name}: {error}"),
        }
    }

    pub(super) fn peaks(&self) -> Vec<(String, f64)> {
        self.capable()
            .into_iter()
            .filter(|head| head.hdr)
            .filter_map(|head| {
                let peak = head.hdr_peak?;
                Some((
                    head.name,
                    level_of(f64::from(peak.drawn), f64::from(peak.default)),
                ))
            })
            .collect()
    }

    pub(super) fn set_peak(&self, name: &str, level: f64) {
        let head = self.capable().into_iter().find(|head| head.name == name);
        let Some((head, peak)) = head.and_then(|head| head.hdr_peak.map(|peak| (head, peak)))
        else {
            return;
        };
        let default = f64::from(peak.default);
        let peak = peak_at(level, default);
        let own = (peak - default).abs() >= PEAK_STEP;
        let identity = head.identity();
        let own_peak = own.then_some(peak);
        crate::config::change::<groups::Displays>(move |displays| {
            displays.set_hdr_peak(&identity, own_peak);
        });
    }
}

impl Bars {
    pub(super) fn hdr_view(&self, control: &Control, size: Size) -> View<Message> {
        let capable = self
            .center
            .hdr
            .as_ref()
            .map(Hdr::capable)
            .unwrap_or_default();
        let on = capable.iter().any(|head| head.hdr);
        let raw_peaks = self.peaks();
        let multiple_active = raw_peaks.len() > 1;
        let peaks: Vec<HdrPeak> = raw_peaks
            .into_iter()
            .map(|(connector, level)| {
                let value = self.slid(&Slider::Peak(connector.clone()), level);
                let title = if multiple_active {
                    self.display_title(&connector)
                } else {
                    tr!("hdr")
                };
                HdrPeak {
                    connector,
                    title,
                    level: value,
                }
            })
            .collect();
        hdr_tile_view(
            control,
            size,
            (on, super::Center::tints()),
            capable.len() > 1,
            &peaks,
        )
    }

    pub(super) fn hdr_pressed(&mut self) {
        let Some(hdr) = &self.center.hdr else {
            return;
        };
        let capable = hdr.capable();
        let names: Vec<&str> = capable.iter().map(|head| head.name.as_str()).collect();
        match hdr_press_action(&names) {
            HdrPressAction::Switch(name) => hdr.switch(name),
            HdrPressAction::OpenPage => self.turn_to(Page::Hdr),
        }
    }

    pub(super) fn hdr_page(&self, style: &Style) -> View<Message> {
        let capable = self
            .center
            .hdr
            .as_ref()
            .map(Hdr::capable)
            .unwrap_or_default();
        let list = capable
            .into_iter()
            .map(|head| {
                choice(
                    style,
                    Some("video-display-symbolic"),
                    &self.display_title(&head.name),
                    head.hdr,
                    Message::Center(Event::HdrSwitch(head.name)),
                )
            })
            .collect();
        page(&tr!("hdr"), None, Some(Message::Center(Event::Back)), list)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HdrPressAction<'a> {
    Switch(&'a str),
    OpenPage,
}

fn hdr_press_action<'a>(capable: &[&'a str]) -> HdrPressAction<'a> {
    if let [name] = capable {
        HdrPressAction::Switch(name)
    } else {
        HdrPressAction::OpenPage
    }
}

struct HdrPeak {
    connector: String,
    title: String,
    level: f64,
}

fn hdr_tile_view(
    control: &Control,
    size: Size,
    (on, tints): (bool, bool),
    multi_capable: bool,
    peaks: &[HdrPeak],
) -> View<Message> {
    if !on || peaks.is_empty() {
        let state = if on { tr!("on") } else { tr!("off") };
        return plain_tile(
            CARD_TILES,
            (&control.icon, &control.title(), Some(&state)),
            size,
            (on, tints),
            &control.id,
        )
        .tooltip(control.title());
    }
    let rows = peaks
        .iter()
        .map(|peak| {
            let toggle_tip = if multi_capable {
                tr!("displays")
            } else {
                tr!("turn-off")
            };
            let toggle = slider_button(
                "display-hdr-symbolic",
                toggle_tip,
                Event::Pressed("hdr".to_owned()),
            );
            let more = multi_capable.then(|| {
                slider_button(
                    "go-next-symbolic",
                    tr!("all-displays"),
                    Event::Open(Page::Hdr),
                )
            });
            Bars::level(
                Slider::Peak(peak.connector.clone()),
                (toggle, peak.title.clone()),
                more,
                (peak.level, 1.0),
            )
        })
        .collect();
    slider_tile(CARD_TILES, rows)
}

fn top(default: f64) -> f64 {
    PEAK_RANGE.max(default)
}

fn level_of(peak: f64, default: f64) -> f64 {
    ((peak - PEAK_FLOOR) / (top(default) - PEAK_FLOOR)).clamp(0.0, 1.0)
}

fn peak_at(level: f64, default: f64) -> f64 {
    let peak = PEAK_FLOOR + level * (top(default) - PEAK_FLOOR);
    (peak / PEAK_STEP).round() * PEAK_STEP
}

#[cfg(test)]
mod tests;
