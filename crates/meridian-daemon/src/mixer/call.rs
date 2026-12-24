use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

use super::{
    DUPLEX, NodeFacts, PLAYING, RECORDING, SOURCE, UNKNOWN_APP, graph::recorded_further_in,
    stream_class_in,
};

/// Window after entering HFP without a visible recording stream during which
/// an arriving or relinking recording stream still counts as an autoswitch.
pub(super) const HFP_RELINK_WINDOW: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct ClientFacts<'a> {
    pub(super) sec_pid: Option<u32>,
    pub(super) app_pid: Option<u32>,
    pub(super) pulse_proxy: bool,
    pub(super) sandboxed: Option<&'a str>,
    pub(super) app_id: Option<&'a str>,
}

/// A client participating in an active voice or video call.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CallClient {
    pub pid: Option<u32>,
    pub sandboxed: Option<String>,
    pub app_id: Option<String>,
}

impl CallClient {
    pub fn label(&self) -> String {
        match (
            self.sandboxed.as_deref().or(self.app_id.as_deref()),
            self.pid,
        ) {
            (Some(app), Some(pid)) => format!("{app} (pid {pid})"),
            (Some(app), None) => app.to_owned(),
            (None, Some(pid)) => format!("pid {pid}"),
            (None, None) => UNKNOWN_APP.to_owned(),
        }
    }
}

/// Active call and Bluetooth headset profile state derived from PipeWire.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CallSnapshot {
    pub call_clients: Vec<CallClient>,
    pub bluez_hfp_devices: Vec<u32>,
    pub bluez_devices: Vec<u32>,
    pub default_output_device: Option<u32>,
    pub default_output_ready: bool,
}

pub(super) fn is_bluez_headset_profile_name(
    device_api: Option<&str>,
    profile: Option<&str>,
) -> bool {
    device_api == Some("bluez5")
        && profile.is_some_and(|name| name.starts_with("headset-head-unit") || name == "bap-duplex")
}

pub(super) fn is_bluez_internal_capture(facts: &NodeFacts) -> bool {
    facts.media_class == "Stream/Input/Audio/Internal"
        && (facts.bluez5_loopback
            || facts
                .name
                .as_deref()
                .is_some_and(|name| name.starts_with("bluez_capture_internal.")))
}

pub(super) fn is_audio_input(media_class: &str) -> bool {
    media_class.starts_with(SOURCE) || media_class.starts_with(DUPLEX)
}

fn is_call_role(role: Option<&str>) -> bool {
    role.is_some_and(|role| {
        role.eq_ignore_ascii_case("communication") || role.eq_ignore_ascii_case("phone")
    })
}

#[derive(Default)]
pub(super) struct HfpTracker {
    prev_hfp: HashSet<u32>,
    pending_preexisting: HashMap<u32, Instant>,
    preexisting: HashSet<u32>,
}

impl HfpTracker {
    pub(super) fn remove(&mut self, device: u32) {
        self.prev_hfp.remove(&device);
        self.pending_preexisting.remove(&device);
        self.preexisting.remove(&device);
    }

    pub(super) fn preexisting(&self) -> &HashSet<u32> {
        &self.preexisting
    }

    pub(super) fn update(
        &mut self,
        hfp_now: &HashSet<u32>,
        devices_with_recording: &HashSet<u32>,
        has_recording_stream: bool,
        now: Instant,
    ) {
        self.preexisting.retain(|device| hfp_now.contains(device));
        self.pending_preexisting
            .retain(|device, _| hfp_now.contains(device));

        let expired: Vec<u32> = self
            .pending_preexisting
            .iter()
            .filter_map(|(&device, &entered_at)| {
                (now.saturating_duration_since(entered_at) >= HFP_RELINK_WINDOW).then_some(device)
            })
            .collect();
        for device in expired {
            self.pending_preexisting.remove(&device);
            self.preexisting.insert(device);
        }

        self.pending_preexisting
            .retain(|device, _| !has_recording_stream && !devices_with_recording.contains(device));

        for &device in hfp_now {
            if !self.prev_hfp.contains(&device)
                && !devices_with_recording.contains(&device)
                && !has_recording_stream
            {
                self.pending_preexisting.insert(device, now);
            }
        }

        self.prev_hfp.clear();
        self.prev_hfp.extend(hfp_now.iter().copied());
    }
}

pub(super) fn has_recording_stream_in<'a>(
    node_ids: &[(u32, bool)],
    links: &[(u32, u32)],
    node: &impl Fn(u32) -> Option<(&'a NodeFacts, bool)>,
) -> bool {
    node_ids.iter().any(|&(id, own)| {
        if own {
            return false;
        }
        let Some((facts, _)) = node(id) else {
            return false;
        };
        if is_bluez_internal_capture(facts) {
            return false;
        }
        if stream_class_in(id, own, links, node) == Some(RECORDING) {
            return true;
        }
        facts.media_class == RECORDING
            && !facts.capture_sink
            && !links.iter().any(|&(_, input)| input == id)
            && !recorded_further_in(id, links.iter().copied(), node)
    })
}

struct HfpGraph<'a> {
    incoming: HashMap<u32, Vec<u32>>,
    link_groups: HashMap<&'a str, Vec<u32>>,
}

impl<'a> HfpGraph<'a> {
    fn build(
        node_ids: &[(u32, bool)],
        links: &[(u32, u32)],
        node: &impl Fn(u32) -> Option<(&'a NodeFacts, bool)>,
    ) -> Self {
        let mut incoming: HashMap<u32, Vec<u32>> = HashMap::new();
        for &(output, input) in links {
            incoming.entry(input).or_default().push(output);
        }
        let mut link_groups: HashMap<&'a str, Vec<u32>> = HashMap::new();
        for &(id, _) in node_ids {
            if let Some((facts, _)) = node(id)
                && let Some(group) = facts.link_group.as_deref()
            {
                link_groups.entry(group).or_default().push(id);
            }
        }
        Self {
            incoming,
            link_groups,
        }
    }

    fn linked_hfp_devices(
        &self,
        stream_id: u32,
        node: &impl Fn(u32) -> Option<(&'a NodeFacts, bool)>,
        hfp_devices: &HashSet<u32>,
    ) -> Vec<u32> {
        let mut found = Vec::new();
        let mut seen = HashSet::from([stream_id]);
        let mut stack = vec![stream_id];
        while let Some(current) = stack.pop() {
            let Some(outputs) = self.incoming.get(&current) else {
                continue;
            };
            for &output in outputs {
                if !seen.insert(output) {
                    continue;
                }
                let Some((facts, _)) = node(output) else {
                    continue;
                };
                if is_audio_input(&facts.media_class)
                    && let Some(device) = facts.device
                    && hfp_devices.contains(&device)
                    && !found.contains(&device)
                {
                    found.push(device);
                }
                if let Some(group) = facts.link_group.as_deref()
                    && let Some(siblings) = self.link_groups.get(group)
                {
                    for &sibling in siblings {
                        if seen.insert(sibling) {
                            stack.push(sibling);
                        }
                    }
                }
            }
        }
        found
    }
}

pub(super) fn hfp_devices_with_recording<'a>(
    node_ids: &[(u32, bool)],
    links: &[(u32, u32)],
    node: &impl Fn(u32) -> Option<(&'a NodeFacts, bool)>,
    hfp_devices: &HashSet<u32>,
) -> HashSet<u32> {
    let mut devices = HashSet::new();
    if hfp_devices.is_empty() {
        return devices;
    }
    let graph = HfpGraph::build(node_ids, links, node);
    for &(id, own) in node_ids {
        let Some((facts, running)) = node(id) else {
            continue;
        };
        if !running || own || is_bluez_internal_capture(facts) {
            continue;
        }
        if stream_class_in(id, own, links, node) == Some(RECORDING) {
            devices.extend(graph.linked_hfp_devices(id, node, hfp_devices));
        }
    }
    devices
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum DuplexKey<'a> {
    Sandboxed(&'a str),
    Pid(u32),
    Client(u32),
}

fn shared_sec_pids_in<'a>(
    node_ids: &[(u32, bool)],
    node: &impl Fn(u32) -> Option<(&'a NodeFacts, bool)>,
    client: &impl Fn(u32) -> Option<ClientFacts<'a>>,
) -> HashSet<u32> {
    let mut seen: HashMap<u32, u32> = HashMap::new();
    let mut shared = HashSet::new();
    for &(id, _) in node_ids {
        let Some(info) = node(id)
            .and_then(|(facts, _)| facts.client)
            .and_then(client)
        else {
            continue;
        };
        let Some(sec_pid) = info.sec_pid else {
            continue;
        };
        if info.pulse_proxy {
            shared.insert(sec_pid);
        }
        if let Some(app_pid) = info.app_pid
            && let Some(previous) = seen.insert(sec_pid, app_pid)
            && previous != app_pid
        {
            shared.insert(sec_pid);
        }
    }
    shared
}

fn effective_client_pid(info: ClientFacts<'_>, shared_sec_pids: &HashSet<u32>) -> Option<u32> {
    let sec_pid = info
        .sec_pid
        .filter(|pid| !info.pulse_proxy && !shared_sec_pids.contains(pid));
    if info.sandboxed.is_some() {
        sec_pid
    } else {
        info.app_pid.or(sec_pid)
    }
}

fn duplex_key_for(
    sandboxed: Option<&str>,
    pid: Option<u32>,
    client: Option<u32>,
) -> Option<DuplexKey<'_>> {
    sandboxed
        .filter(|id| !id.is_empty())
        .map(DuplexKey::Sandboxed)
        .or_else(|| pid.map(DuplexKey::Pid))
        .or_else(|| client.map(DuplexKey::Client))
}

pub(super) fn call_clients_in<'a>(
    node_ids: &[(u32, bool)],
    links: &[(u32, u32)],
    node: &impl Fn(u32) -> Option<(&'a NodeFacts, bool)>,
    client: impl Fn(u32) -> Option<ClientFacts<'a>>,
    hfp_devices: &HashSet<u32>,
    preexisting_hfp: &HashSet<u32>,
) -> Vec<CallClient> {
    let mut result = Vec::new();
    let mut push_unique = |entry: CallClient| {
        if !result.contains(&entry) {
            result.push(entry);
        }
    };
    let shared_sec_pids = shared_sec_pids_in(node_ids, node, &client);
    let hfp_graph = (!hfp_devices.is_empty()).then(|| HfpGraph::build(node_ids, links, node));
    let mut duplex: HashMap<DuplexKey<'a>, (bool, bool, CallClient)> = HashMap::new();

    for &(id, own) in node_ids {
        let Some((facts, running)) = node(id) else {
            continue;
        };
        if !running || own || is_bluez_internal_capture(facts) {
            continue;
        }
        let Some(class) = stream_class_in(id, own, links, node) else {
            continue;
        };
        let client_info = facts.client.and_then(&client);
        let sandboxed = client_info.and_then(|info| info.sandboxed);
        let entry = CallClient {
            pid: client_info.and_then(|info| effective_client_pid(info, &shared_sec_pids)),
            sandboxed: sandboxed.map(str::to_owned),
            app_id: facts
                .app_id
                .clone()
                .or_else(|| client_info.and_then(|info| info.app_id.map(str::to_owned))),
        };
        if is_call_role(facts.media_role.as_deref()) {
            push_unique(entry.clone());
        }
        if class == RECORDING
            && let Some(graph) = &hfp_graph
            && graph
                .linked_hfp_devices(id, node, hfp_devices)
                .into_iter()
                .any(|device| !preexisting_hfp.contains(&device))
        {
            push_unique(entry.clone());
        }
        if let Some(key) = duplex_key_for(sandboxed, entry.pid, facts.client) {
            let slot = duplex.entry(key).or_insert_with(|| (false, false, entry));
            slot.0 |= class == PLAYING;
            slot.1 |= class == RECORDING;
        }
    }

    for (playing, recording, entry) in duplex.into_values() {
        if playing && recording {
            push_unique(entry);
        }
    }
    result
}

#[cfg(test)]
mod tests;
