use std::collections::{HashMap, HashSet};

use super::{DUPLEX, NodeFacts, PLAYING, RECORDING, SOURCE, UNKNOWN_APP, stream_class_in};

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

pub(super) fn update_preexisting_hfp_in(
    prev_hfp: &mut HashSet<u32>,
    preexisting_hfp: &mut HashSet<u32>,
    hfp_now: &HashSet<u32>,
    devices_with_recording: &HashSet<u32>,
) {
    preexisting_hfp.retain(|device| hfp_now.contains(device));
    for &device in hfp_now {
        if !prev_hfp.contains(&device) && !devices_with_recording.contains(&device) {
            preexisting_hfp.insert(device);
        }
    }
    prev_hfp.clear();
    prev_hfp.extend(hfp_now.iter().copied());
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

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum DuplexKey {
    Pid(u32),
    Client(u32),
}

pub(super) fn call_clients_in<'a>(
    node_ids: &[(u32, bool)],
    links: &[(u32, u32)],
    node: &impl Fn(u32) -> Option<(&'a NodeFacts, bool)>,
    client: impl Fn(u32) -> Option<(Option<u32>, Option<&'a str>, Option<&'a str>)>,
    hfp_devices: &HashSet<u32>,
    preexisting_hfp: &HashSet<u32>,
) -> Vec<CallClient> {
    let mut result = Vec::new();
    let mut push_unique = |entry: CallClient| {
        if !result.contains(&entry) {
            result.push(entry);
        }
    };
    let hfp_graph = (!hfp_devices.is_empty()).then(|| HfpGraph::build(node_ids, links, node));
    let mut duplex: HashMap<DuplexKey, (bool, bool, CallClient)> = HashMap::new();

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
        let entry = CallClient {
            pid: client_info.and_then(|(pid, _, _)| pid),
            sandboxed: client_info.and_then(|(_, box_id, _)| box_id.map(str::to_owned)),
            app_id: facts
                .app_id
                .clone()
                .or_else(|| client_info.and_then(|(_, _, app)| app.map(str::to_owned))),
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
        let duplex_key = entry
            .pid
            .map(DuplexKey::Pid)
            .or_else(|| facts.client.map(DuplexKey::Client));
        if let Some(key) = duplex_key {
            let slot = duplex.entry(key).or_insert_with(|| (false, false, entry));
            if class == PLAYING {
                slot.0 = true;
            } else if class == RECORDING {
                slot.1 = true;
            }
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
mod tests {
    use super::*;

    #[test]
    fn bluez_headset_profile_matches_hfp_hsp_and_bap_duplex_only() {
        assert!(is_bluez_headset_profile_name(
            Some("bluez5"),
            Some("headset-head-unit")
        ));
        assert!(is_bluez_headset_profile_name(
            Some("bluez5"),
            Some("headset-head-unit-cvsd")
        ));
        assert!(is_bluez_headset_profile_name(
            Some("bluez5"),
            Some("bap-duplex")
        ));
        assert!(!is_bluez_headset_profile_name(
            Some("bluez5"),
            Some("a2dp-sink-aac")
        ));
        assert!(!is_bluez_headset_profile_name(
            Some("alsa"),
            Some("headset-head-unit")
        ));
        assert!(!is_bluez_headset_profile_name(Some("bluez5"), None));
    }

    #[test]
    fn call_detection_matches_explicit_role_and_same_pid_full_duplex() {
        let nodes = HashMap::from([
            (
                1_u32,
                (
                    NodeFacts {
                        media_class: SOURCE.to_owned(),
                        device: Some(10),
                        ..NodeFacts::default()
                    },
                    true,
                ),
            ),
            (
                2_u32,
                (
                    NodeFacts {
                        media_class: PLAYING.to_owned(),
                        media_role: Some("Communication".to_owned()),
                        client: Some(100),
                        app_id: Some("org.example.Voice".to_owned()),
                        ..NodeFacts::default()
                    },
                    true,
                ),
            ),
            (
                3_u32,
                (
                    NodeFacts {
                        media_class: PLAYING.to_owned(),
                        client: Some(101),
                        app_id: Some("chat-client".to_owned()),
                        ..NodeFacts::default()
                    },
                    true,
                ),
            ),
            (
                4_u32,
                (
                    NodeFacts {
                        media_class: RECORDING.to_owned(),
                        client: Some(102),
                        app_id: Some("chat-client".to_owned()),
                        ..NodeFacts::default()
                    },
                    true,
                ),
            ),
        ]);
        let clients = HashMap::from([
            (100_u32, (Some(500), None, Some("org.example.Voice"))),
            (101_u32, (Some(600), None, Some("chat-client"))),
            (102_u32, (Some(600), None, Some("chat-client"))),
        ]);
        let lookup = |id: u32| nodes.get(&id).map(|(facts, running)| (facts, *running));
        let client_lookup = |id: u32| clients.get(&id).copied();

        let role_only = call_clients_in(
            &[(1, false), (2, false)],
            &[],
            &lookup,
            client_lookup,
            &HashSet::new(),
            &HashSet::new(),
        );
        assert_eq!(role_only.len(), 1);
        assert_eq!(role_only[0].pid, Some(500));

        // Two PipeWire clients sharing PID 600 (one playing, one recording).
        let duplex = call_clients_in(
            &[(1, false), (3, false), (4, false)],
            &[(1, 4)],
            &lookup,
            client_lookup,
            &HashSet::new(),
            &HashSet::new(),
        );
        assert_eq!(duplex.len(), 1);
        assert_eq!(duplex[0].pid, Some(600));
    }

    #[test]
    fn call_detection_distinguishes_autoswitched_hfp_from_preexisting_hfp() {
        let nodes = HashMap::from([
            (
                1_u32,
                (
                    NodeFacts {
                        media_class: SOURCE.to_owned(),
                        device: Some(10),
                        ..NodeFacts::default()
                    },
                    true,
                ),
            ),
            (
                5_u32,
                (
                    NodeFacts {
                        media_class: RECORDING.to_owned(),
                        client: Some(103),
                        app_id: Some("hfp-caller".to_owned()),
                        ..NodeFacts::default()
                    },
                    true,
                ),
            ),
        ]);
        let clients = HashMap::from([(103_u32, (Some(700), None, Some("hfp-caller")))]);
        let lookup = |id: u32| nodes.get(&id).map(|(facts, running)| (facts, *running));
        let client_lookup = |id: u32| clients.get(&id).copied();
        let hfp_now = HashSet::from([10_u32]);
        let rec_ids = [(1, false), (5, false)];
        let rec_links = [(1, 5)];

        let mut prev_hfp = HashSet::new();
        let mut preexisting = HashSet::new();
        let devs_with_rec = hfp_devices_with_recording(&rec_ids, &rec_links, &lookup, &hfp_now);
        update_preexisting_hfp_in(&mut prev_hfp, &mut preexisting, &hfp_now, &devs_with_rec);
        assert_eq!(preexisting, HashSet::new());
        let autoswitched = call_clients_in(
            &rec_ids,
            &rec_links,
            &lookup,
            client_lookup,
            &hfp_now,
            &preexisting,
        );
        assert_eq!(autoswitched.len(), 1);
        assert_eq!(autoswitched[0].pid, Some(700));

        // Entered HFP with zero recording streams, so preexisting manual HFP is
        // excluded from autoswitched-call detection.
        let mut prev_hfp = HashSet::new();
        let mut preexisting = HashSet::new();
        update_preexisting_hfp_in(&mut prev_hfp, &mut preexisting, &hfp_now, &HashSet::new());
        assert!(preexisting.contains(&10));
        let manual_hfp = call_clients_in(
            &rec_ids,
            &rec_links,
            &lookup,
            client_lookup,
            &hfp_now,
            &preexisting,
        );
        assert_eq!(manual_hfp, []);
    }

    #[test]
    fn hfp_graph_traverses_link_group_filter_chain_to_headset_source() {
        let nodes = HashMap::from([
            (
                1_u32,
                (
                    NodeFacts {
                        media_class: SOURCE.to_owned(),
                        device: Some(10),
                        ..NodeFacts::default()
                    },
                    true,
                ),
            ),
            (
                2_u32,
                (
                    NodeFacts {
                        media_class: "Stream/Input/Audio/Internal".to_owned(),
                        link_group: Some("rnnoise".to_owned()),
                        ..NodeFacts::default()
                    },
                    true,
                ),
            ),
            (
                3_u32,
                (
                    NodeFacts {
                        media_class: SOURCE.to_owned(),
                        link_group: Some("rnnoise".to_owned()),
                        ..NodeFacts::default()
                    },
                    true,
                ),
            ),
            (
                4_u32,
                (
                    NodeFacts {
                        media_class: RECORDING.to_owned(),
                        client: Some(104),
                        app_id: Some("filtered-caller".to_owned()),
                        ..NodeFacts::default()
                    },
                    true,
                ),
            ),
        ]);
        let clients = HashMap::from([(104_u32, (Some(800), None, Some("filtered-caller")))]);
        let lookup = |id: u32| nodes.get(&id).map(|(facts, running)| (facts, *running));
        let client_lookup = |id: u32| clients.get(&id).copied();
        let hfp_now = HashSet::from([10_u32]);
        let node_ids = [(1, false), (2, false), (3, false), (4, false)];
        let links = [(1, 2), (3, 4)];

        let found = hfp_devices_with_recording(&node_ids, &links, &lookup, &hfp_now);
        assert_eq!(found, HashSet::from([10_u32]));
        let detected = call_clients_in(
            &node_ids,
            &links,
            &lookup,
            client_lookup,
            &hfp_now,
            &HashSet::new(),
        );
        assert_eq!(detected.len(), 1);
        assert_eq!(detected[0].pid, Some(800));
    }
}
