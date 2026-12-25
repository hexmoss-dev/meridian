//! The camera's flash light, lit as a torch. Its LED is the one whose
//! function, the last part of its name, is a torch or a flash; logind sets
//! its brightness for the session's user, who needs no rights of their own
//! for it.

use std::path::{Path, PathBuf};

use meridian_toolkit::Sender;

use super::Event;
use crate::bar::{Bars, Message};

const LEDS: &str = "/sys/class/leds";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::bar) enum TorchEvent {
    Found(Option<Torch>),
    Refreshed(bool),
    Set,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::bar) struct Torch {
    name: String,
    max: u32,
    lit: bool,
}

impl Torch {
    pub(super) fn probe(sender: &Sender<Message>) -> meridian_loop::Task {
        let sender = sender.clone();
        Self::probe_from(PathBuf::from(LEDS), move |found| {
            sender.send(Message::Center(Event::Torch(TorchEvent::Found(found))));
        })
    }

    fn probe_from(
        leds: PathBuf,
        on_done: impl FnOnce(Option<Self>) + 'static,
    ) -> meridian_loop::Task {
        meridian_loop::Task::start(async move {
            if let Ok(found) = meridian_loop::off_thread(move || find_in(&leds)).await {
                on_done(found);
            }
        })
    }

    pub(super) fn lit(&self) -> bool {
        self.lit
    }

    fn refresh_from(
        &self,
        leds: PathBuf,
        on_done: impl FnOnce(bool) + 'static,
    ) -> meridian_loop::Task {
        let name = self.name.clone();
        meridian_loop::Task::start(async move {
            if let Ok(lit) = meridian_loop::off_thread(move || read_lit_in(&leds, &name)).await {
                on_done(lit);
            }
        })
    }

    fn apply_refresh(&mut self, lit: bool) -> bool {
        let changed = self.lit != lit;
        self.lit = lit;
        changed
    }
}

fn find_in(leds: &Path) -> Option<Torch> {
    let names: Vec<String> = std::fs::read_dir(leds)
        .ok()?
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .collect();
    let name = flash_led(&names)?.to_owned();
    let max = read_in(leds, &name, "max_brightness").filter(|&max| max > 0)?;
    let lit = read_lit_in(leds, &name);
    Some(Torch { name, max, lit })
}

fn read_lit_in(leds: &Path, name: &str) -> bool {
    read_in(leds, name, "brightness").is_some_and(|level| level > 0)
}

fn read_in(leds: &Path, name: &str, file: &str) -> Option<u32> {
    std::fs::read_to_string(leds.join(name).join(file))
        .ok()?
        .trim()
        .parse()
        .ok()
}

fn flash_led(names: &[String]) -> Option<&str> {
    let function = |name: &&String| name.rsplit(':').next().unwrap_or_default().to_owned();
    ["torch", "flash"].iter().find_map(|wanted| {
        names
            .iter()
            .find(|name| function(name).starts_with(wanted))
            .map(String::as_str)
    })
}

impl Bars {
    pub(in crate::bar) fn refresh_torch(&mut self) {
        let Some(torch) = &self.center.torch else {
            return;
        };
        let sender = self.sender.clone();
        self.center.torch_task = Some(torch.refresh_from(PathBuf::from(LEDS), move |lit| {
            sender.send(Message::Center(Event::Torch(TorchEvent::Refreshed(lit))));
        }));
    }

    pub(super) fn torch_heard(&mut self, event: TorchEvent) -> bool {
        match event {
            TorchEvent::Found(found) => {
                let changed = self.center.torch != found;
                self.center.torch = found;
                changed
            }
            TorchEvent::Refreshed(lit) => self
                .center
                .torch
                .as_mut()
                .is_some_and(|torch| torch.apply_refresh(lit)),
            TorchEvent::Set => {
                self.refresh_torch();
                false
            }
        }
    }

    pub(super) fn torch_pressed(&mut self) {
        let Some(torch) = &self.center.torch else {
            return;
        };
        let level = if torch.lit { 0 } else { torch.max };
        let name = torch.name.clone();
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            let reply = async {
                meridian_loop::bus::system()
                    .await?
                    .call_method(
                        Some(meridian_services::login1::SERVICE),
                        meridian_services::login1::SELF_SESSION,
                        Some(meridian_services::login1::SESSION),
                        "SetBrightness",
                        &("leds", name.as_str(), level),
                    )
                    .await
            };
            if let Err(error) = reply.await {
                tracing::warn!("logind did not light the torch: {error}");
            }
            sender.send(Message::Center(Event::Torch(TorchEvent::Set)));
        });
    }
}

#[cfg(test)]
mod tests;
