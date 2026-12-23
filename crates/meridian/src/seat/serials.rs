//! The serials of the input events each client was sent, by which it may
//! ask for what only input allows, as setting the clipboard.

use std::{collections::VecDeque, sync::Mutex};

use wayland_server::Resource;

use crate::{serial::Serial, state::ClientState};

const KEPT: usize = 128;

/// Runs of serials a client was sent one after another, first and last.
#[derive(Debug, Default)]
pub struct Serials(Mutex<VecDeque<(u32, u32)>>);

impl Serials {
    fn note(&self, serial: Serial) {
        let serial = u32::from(serial);
        let mut runs = self.0.lock().expect("a client's serials");
        if let Some((_, last)) = runs.back_mut()
            && last.wrapping_add(1) == serial
        {
            *last = serial;
            return;
        }
        if runs.len() == KEPT {
            runs.pop_front();
        }
        runs.push_back((serial, serial));
    }

    fn sent(&self, serial: Serial) -> bool {
        let serial = u32::from(serial);
        self.0
            .lock()
            .expect("a client's serials")
            .iter()
            .any(|&(first, last)| serial.wrapping_sub(first) <= last.wrapping_sub(first))
    }
}

pub(crate) fn note(object: &impl Resource, serial: Serial) {
    if let Some(client) = object.client()
        && let Some(data) = client.get_data::<ClientState>()
    {
        data.serials.note(serial);
    }
}

pub(crate) fn sent(object: &impl Resource, serial: Serial) -> bool {
    object
        .client()
        .and_then(|client| {
            client
                .get_data::<ClientState>()
                .map(|data| data.serials.sent(serial))
        })
        .unwrap_or(false)
}

#[cfg(test)]
mod tests;
