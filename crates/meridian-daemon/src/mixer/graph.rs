use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
    time::Instant,
};

use meridian_pipewire::{property, with_pod};
use pipewire::{
    client::{Client, ClientListener},
    core::CoreRc,
    device::Device,
    metadata::{Metadata, MetadataListener},
    node::{Node, NodeListener},
    spa::{
        param::ParamType,
        pod::{Object, Value, ValueArray},
        sys as spa,
        utils::result::AsyncSeq,
    },
    stream::StreamWeak,
};

use super::{
    DUPLEX, Notice, Output, PLAYING, POSITIONS, RECORDING, SCREENCAST, SINK, SOURCE, Sound, Stream,
    UNKNOWN_APP, VIDEO_SOURCE, Watched,
    call::{
        CallSnapshot, ClientFacts, HfpTracker, call_clients_in, has_recording_stream_in,
        hfp_devices_with_recording, is_audio_input, is_bluez_internal_capture,
    },
    volume::{DeviceEntry, Route, Volume, channels_differ, resolve_volume_mute, send_route_props},
};

#[derive(Debug, Default)]
pub(super) struct NodeFacts {
    pub(super) name: Option<String>,
    pub(super) serial: Option<String>,
    pub(super) description: Option<String>,
    pub(super) media_class: String,
    pub(super) media_role: Option<String>,
    pub(super) device: Option<u32>,
    pub(super) profile_device: Option<i32>,
    pub(super) app: Option<String>,
    pub(super) app_icon: Option<String>,
    pub(super) app_id: Option<String>,
    pub(super) client: Option<u32>,
    pub(super) device_api: Option<String>,
    pub(super) link_group: Option<String>,
    pub(super) bluez5_loopback: bool,
    pub(super) capture_sink: bool,
}

pub(super) struct NodeEntry {
    pub(super) proxy: Node,
    pub(super) _listener: NodeListener,
    pub(super) facts: NodeFacts,
    pub(super) volume: Option<Volume>,
    pub(super) running: bool,
}

pub(super) struct ClientEntry {
    pub(super) _proxy: Client,
    pub(super) _listener: ClientListener,
    pub(super) app_id: Option<String>,
    pub(super) sandboxed: Option<String>,
    pub(super) sec_pid: Option<u32>,
    pub(super) app_pid: Option<u32>,
    pub(super) pulse_proxy: bool,
}

type VolumeKey = (u32, Option<u32>);

pub(super) enum PendingSync {
    DeviceEnum(u32, ParamType),
    VolumeSet(VolumeKey, u64),
    VolumeConfirmed(VolumeKey, u64),
}

#[derive(Default)]
pub(super) struct Graph {
    pub(super) core: Option<CoreRc>,
    pub(super) nodes: HashMap<u32, NodeEntry>,
    pub(super) devices: HashMap<u32, DeviceEntry>,
    pub(super) clients: HashMap<u32, ClientEntry>,
    pub(super) links: HashMap<u32, (u32, u32)>,
    pub(super) pending_syncs: Vec<(AsyncSeq, PendingSync)>,
    pub(super) staged_volumes: HashMap<VolumeKey, (u64, Volume)>,
    pub(super) next_stage: u64,
    pub(super) made: Rc<RefCell<Vec<StreamWeak>>>,
    pub(super) metadata: Option<(Metadata, MetadataListener)>,
    pub(super) metadata_id: Option<u32>,
    pub(super) default_sink: Option<String>,
    pub(super) default_source: Option<String>,
    pub(super) targets: HashMap<u32, String>,
    pub(super) hfp: HfpTracker,
    pub(super) changed: Notice,
}

enum Target<'a> {
    Node(&'a Node),
    Route(&'a Device, &'a Route),
}

impl Graph {
    pub(super) fn forget(&mut self, id: u32) {
        let removed_node = self.nodes.remove(&id).is_some();
        let removed_device = self.devices.remove(&id).is_some();
        if removed_node {
            self.staged_volumes.retain(|&(node, _), _| node != id);
            self.pending_syncs.retain(|(_, sync)| {
                !matches!(
                    sync,
                    PendingSync::VolumeSet((node, _), _)
                        | PendingSync::VolumeConfirmed((node, _), _)
                        if *node == id
                )
            });
        }
        if removed_device {
            self.hfp.remove(id);
            self.pending_syncs.retain(
                |(_, sync)| !matches!(sync, PendingSync::DeviceEnum(device, ..) if *device == id),
            );
        }
        let known = removed_node
            || removed_device
            || self.clients.remove(&id).is_some()
            || self.links.remove(&id).is_some();
        if self.metadata_id == Some(id) {
            self.metadata = None;
            self.metadata_id = None;
            self.default_sink = None;
            self.default_source = None;
            self.targets.clear();
        } else if !known {
            return;
        }
        self.changed.post();
    }

    pub(super) fn finish_sync(&mut self, seq: AsyncSeq) {
        let mut changed = false;
        let mut followups = Vec::new();
        let mut i = 0;
        while i < self.pending_syncs.len() {
            if self.pending_syncs[i].0 == seq {
                match self.pending_syncs.swap_remove(i).1 {
                    PendingSync::DeviceEnum(device_id, kind) => {
                        if let Some(device) = self.devices.get_mut(&device_id) {
                            changed |= device.params.finish_enum(kind, seq);
                        }
                    }
                    PendingSync::VolumeSet(key, stage) => {
                        if self
                            .staged_volumes
                            .get(&key)
                            .is_some_and(|&(kept, _)| kept == stage)
                        {
                            // Wait one additional round-trip so enum_params triggered by the
                            // set_param's info event delivers its updated Props/Route first.
                            if let Some(core) = self.core.as_ref()
                                && let Ok(confirm) = core.sync(0)
                            {
                                followups.push((confirm, PendingSync::VolumeConfirmed(key, stage)));
                            } else {
                                self.staged_volumes.remove(&key);
                            }
                        }
                    }
                    PendingSync::VolumeConfirmed(key, stage) => {
                        if self
                            .staged_volumes
                            .get(&key)
                            .is_some_and(|&(kept, _)| kept == stage)
                        {
                            self.staged_volumes.remove(&key);
                        }
                    }
                }
            } else {
                i += 1;
            }
        }
        self.pending_syncs.extend(followups);
        if changed {
            self.changed.post();
        }
    }

    pub(super) fn named(&self, name: &str, class: &str) -> Option<u32> {
        self.nodes
            .iter()
            .find(|(_, node)| {
                node.facts.name.as_deref() == Some(name) && is_endpoint_node(&node.facts, class)
            })
            .map(|(&id, _)| id)
    }

    pub(super) fn default_node(&self, class: &str) -> Option<u32> {
        let name = match class {
            SINK => self.default_sink.as_deref(),
            _ => self.default_source.as_deref(),
        }?;
        self.named(name, class)
    }

    fn volume(&self, id: u32) -> Option<(Target<'_>, Volume)> {
        self.volume_for(id, None)
    }

    fn volume_for(&self, id: u32, direction: Option<u32>) -> Option<(Target<'_>, Volume)> {
        let node = self.nodes.get(&id)?;
        let wanted = direction.or_else(|| route_direction_for_class(&node.facts.media_class));
        let route = node.facts.device.zip(node.facts.profile_device).and_then(
            |(device, profile_device)| {
                let device = self.devices.get(&device)?;
                let route = find_route(&device.params.routes, profile_device, wanted)?;
                Some((Target::Route(&device.proxy, route), route.volume.clone()))
            },
        );
        let (target, mut volume) =
            route.or_else(|| Some((Target::Node(&node.proxy), node.volume.clone()?)))?;
        if volume.positions.is_empty()
            && let Some(own) = &node.volume
        {
            volume.positions.clone_from(&own.positions);
        }
        Some((target, volume))
    }

    fn endpoints(&self, class: &str) -> Vec<Output> {
        let mut endpoints: Vec<Output> = self
            .nodes
            .values()
            .filter(|node| is_endpoint_node(&node.facts, class))
            .filter_map(|node| {
                let name = node.facts.name.clone()?;
                let description = node
                    .facts
                    .description
                    .clone()
                    .unwrap_or_else(|| name.clone());
                Some(Output { name, description })
            })
            .collect();
        endpoints.sort_by(|a, b| a.description.cmp(&b.description));
        endpoints
    }

    pub(super) fn stream_class(&self, id: u32) -> Option<&'static str> {
        let links: Vec<(u32, u32)> = self.links.values().copied().collect();
        stream_class_in(id, self.own(id), &links, |node| {
            self.nodes
                .get(&node)
                .map(|entry| (&entry.facts, entry.running))
        })
    }

    pub(super) fn own(&self, id: u32) -> bool {
        if self.nodes.get(&id).is_some_and(|node| {
            let pid = node
                .facts
                .client
                .and_then(|client| self.clients.get(&client))
                .and_then(|client| client.sec_pid);
            is_own_internal_stream(node.facts.name.as_deref(), pid, std::process::id())
        }) {
            return true;
        }
        self.made
            .borrow()
            .iter()
            .filter_map(StreamWeak::upgrade)
            .any(|stream| stream.node_id() == id)
    }

    fn target_name(&self, value: &str) -> Option<String> {
        self.nodes
            .values()
            .find(|node| {
                node.facts.serial.as_deref() == Some(value)
                    || node.facts.name.as_deref() == Some(value)
            })
            .and_then(|node| node.facts.name.clone())
    }

    fn streams(&self, class: &str) -> Vec<Stream> {
        let mut streams: Vec<Stream> = self
            .nodes
            .iter()
            .filter(|&(&id, _)| self.stream_class(id) == Some(class))
            .filter_map(|(&id, node)| {
                let (_, volume) = self.volume(id)?;
                let client = node
                    .facts
                    .client
                    .and_then(|client| self.clients.get(&client));
                Some(Stream {
                    id,
                    app: node
                        .facts
                        .app
                        .clone()
                        .or_else(|| node.facts.description.clone())
                        .or_else(|| node.facts.name.clone())?,
                    icon: node.facts.app_icon.clone().unwrap_or_default(),
                    app_id: client
                        .and_then(|client| client.sandboxed.clone())
                        .or_else(|| node.facts.app_id.clone())
                        .or_else(|| client?.app_id.clone())
                        .unwrap_or_default(),
                    volume: volume.level(),
                    muted: volume.muted,
                    target: self
                        .targets
                        .get(&id)
                        .and_then(|value| self.target_name(value))
                        .unwrap_or_default(),
                })
            })
            .collect();
        streams.sort_by(|a, b| a.app.cmp(&b.app).then(a.id.cmp(&b.id)));
        streams
    }

    fn default_device(&self, class: &str) -> Option<&DeviceEntry> {
        let node = &self.nodes[&self.default_node(class)?];
        self.devices.get(&node.facts.device?)
    }

    pub(super) fn set_profile(&self, class: &str, index: i32) {
        let Some(device) = self.default_device(class) else {
            return;
        };
        let profile = Object {
            type_: spa::SPA_TYPE_OBJECT_ParamProfile,
            id: spa::SPA_PARAM_Profile,
            properties: vec![
                property(spa::SPA_PARAM_PROFILE_index, Value::Int(index)),
                property(spa::SPA_PARAM_PROFILE_save, Value::Bool(true)),
            ],
        };
        with_pod(profile, |pod| {
            device.proxy.set_param(ParamType::Profile, 0, pod);
        });
    }

    fn active_audio(&self) -> bool {
        self.nodes.iter().any(|(&id, node)| {
            node.running
                && self.stream_class(id).is_some_and(|class| {
                    stream_keeps_awake(class, node.facts.media_role.as_deref())
                })
        })
    }

    pub(super) fn sound(&self) -> Sound {
        let mut sound = Sound {
            outputs: self.endpoints(SINK),
            inputs: self.endpoints(SOURCE),
            streams: self.streams(PLAYING),
            recording_streams: self.streams(RECORDING),
            active: self.active_audio(),
            output_profiles: self
                .default_device(SINK)
                .map(DeviceEntry::profiles)
                .unwrap_or_default(),
            input_profiles: self
                .default_device(SOURCE)
                .map(DeviceEntry::profiles)
                .unwrap_or_default(),
            ..Sound::default()
        };
        if let Some(id) = self.default_node(SINK) {
            sound.default_output.clone_from(&self.nodes[&id].facts.name);
            if let Some((_, volume)) = self.volume_for(id, Some(spa::SPA_DIRECTION_OUTPUT)) {
                sound.volume = volume.level();
                sound.muted = volume.muted;
                sound.balance = volume.balance();
                sound.channels = volume
                    .positions
                    .iter()
                    .filter_map(|&position| {
                        POSITIONS
                            .iter()
                            .find(|(_, known)| *known == position)
                            .map(|(name, _)| (*name).to_owned())
                    })
                    .collect();
            }
        }
        if let Some(id) = self.default_node(SOURCE) {
            sound.default_input.clone_from(&self.nodes[&id].facts.name);
            if let Some((_, volume)) = self.volume_for(id, Some(spa::SPA_DIRECTION_INPUT)) {
                sound.input_volume = volume.level();
                sound.input_muted = Some(volume.muted);
            }
        }
        sound
    }

    pub(super) fn watched(&self) -> Watched {
        let running = || self.nodes.values().filter(|node| node.running);
        let mut recording: Vec<String> = self
            .nodes
            .iter()
            .filter(|&(&id, node)| node.running && self.stream_class(id) == Some(RECORDING))
            .map(|(_, node)| {
                let client = node
                    .facts
                    .client
                    .and_then(|client| self.clients.get(&client));
                recording_label(
                    client.and_then(|client| client.sandboxed.as_deref()),
                    &node.facts,
                    client.and_then(|client| client.app_id.as_deref()),
                )
            })
            .collect();
        recording.sort();
        recording.dedup();
        let video = || running().filter(|node| node.facts.media_class == VIDEO_SOURCE);
        Watched {
            recording,
            filming: video().any(|node| node.facts.device_api.is_some()),
            sharing_screen: video().any(|node| node.facts.name.as_deref() == Some(SCREENCAST)),
        }
    }

    pub(super) fn call_snapshot(&mut self) -> CallSnapshot {
        let links: Vec<(u32, u32)> = self.links.values().copied().collect();
        let mut bluez_devices: Vec<u32> = self
            .devices
            .iter()
            .filter_map(|(&id, device)| {
                (device.device_api.as_deref() == Some("bluez5")).then_some(id)
            })
            .collect();
        bluez_devices.sort_unstable();

        let hfp_now: HashSet<u32> = self
            .devices
            .iter()
            .filter_map(|(&id, device)| device.is_bluez_headset_profile().then_some(id))
            .collect();
        let mut bluez_hfp_devices: Vec<u32> = hfp_now.iter().copied().collect();
        bluez_hfp_devices.sort_unstable();

        let node_list: Vec<(u32, bool)> = self.nodes.keys().map(|&id| (id, self.own(id))).collect();
        let lookup_node = |id: u32| {
            self.nodes
                .get(&id)
                .map(|entry| (&entry.facts, entry.running))
        };
        let devices_with_recording =
            hfp_devices_with_recording(&node_list, &links, &lookup_node, &hfp_now);
        let has_recording = has_recording_stream_in(&node_list, &links, &lookup_node);
        self.hfp.update(
            &hfp_now,
            &devices_with_recording,
            has_recording,
            Instant::now(),
        );

        let call_clients = call_clients_in(
            &node_list,
            &links,
            &lookup_node,
            |client_id| {
                self.clients.get(&client_id).map(|client| ClientFacts {
                    sec_pid: client.sec_pid,
                    app_pid: client.app_pid,
                    pulse_proxy: client.pulse_proxy,
                    sandboxed: client.sandboxed.as_deref(),
                    app_id: client.app_id.as_deref(),
                })
            },
            &hfp_now,
            self.hfp.preexisting(),
        );

        let default_sink = self.default_node(SINK);
        let default_output_device = default_sink
            .and_then(|id| self.nodes.get(&id))
            .and_then(|node| node.facts.device);

        CallSnapshot {
            call_clients,
            bluez_hfp_devices,
            bluez_devices,
            default_output_device,
            default_output_ready: default_sink.is_some(),
        }
    }

    pub(super) fn set_volume(
        &mut self,
        id: u32,
        level: Option<f64>,
        muted: Option<bool>,
        direction: Option<u32>,
        save: bool,
    ) {
        let current_muted = self
            .effective_volume_for(id, direction)
            .is_some_and(|volume| volume.muted);
        let next_muted = resolve_volume_mute(level, muted, current_muted);
        self.set_channels(
            id,
            |volume| level.map(|level| volume.at_level(level)),
            next_muted,
            direction,
            save,
        );
    }

    pub(super) fn set_balance(
        &mut self,
        id: u32,
        balance: f64,
        direction: Option<u32>,
        save: bool,
    ) {
        let Some(volume) = self.effective_volume_for(id, direction) else {
            return;
        };
        if volume.balance().is_some() {
            let muted = volume.muted;
            self.set_channels(
                id,
                |volume| Some(volume.balanced(balance)),
                muted,
                direction,
                save,
            );
        }
    }

    #[cfg(test)]
    pub(super) fn effective_volume(&self, id: u32) -> Option<Volume> {
        self.effective_volume_for(id, None)
    }

    pub(super) fn effective_volume_for(&self, id: u32, direction: Option<u32>) -> Option<Volume> {
        self.staged_volumes
            .get(&(id, direction))
            .map(|(_, volume)| volume.clone())
            .or_else(|| self.volume_for(id, direction).map(|(_, volume)| volume))
    }

    pub(super) fn save_route(&self, id: u32, direction: Option<u32>) {
        let Some((Target::Route(device, route), observed)) = self.volume_for(id, direction) else {
            return;
        };
        let volume = self
            .staged_volumes
            .get(&(id, direction))
            .map_or(observed, |(_, staged)| staged.clone());
        let mut properties = Vec::with_capacity(2);
        properties.push(property(spa::SPA_PROP_mute, Value::Bool(volume.muted)));
        if !volume.channels.is_empty() {
            properties.push(property(
                spa::SPA_PROP_channelVolumes,
                Value::ValueArray(ValueArray::Float(volume.channels)),
            ));
        }
        let props = Object {
            type_: spa::SPA_TYPE_OBJECT_Props,
            id: spa::SPA_PARAM_Props,
            properties,
        };
        send_route_props(device, route, props, true);
    }

    fn set_channels(
        &mut self,
        id: u32,
        channels: impl FnOnce(&Volume) -> Option<Vec<f32>>,
        muted: bool,
        direction: Option<u32>,
        save: bool,
    ) {
        let Some((target, observed)) = self.volume_for(id, direction) else {
            return;
        };
        let volume = self
            .staged_volumes
            .get(&(id, direction))
            .map_or(observed, |(_, staged)| staged.clone());
        let next_channels = channels(&volume).filter(|next| !next.is_empty());
        let mute_changed = muted != volume.muted || next_channels.is_none();
        let channels_changed = next_channels
            .as_ref()
            .is_some_and(|next| channels_differ(&volume.channels, next));
        let persist_route = save && matches!(target, Target::Route(..));
        if !mute_changed && !channels_changed && !persist_route {
            return;
        }
        let mut properties = Vec::with_capacity(2);
        if mute_changed {
            properties.push(property(spa::SPA_PROP_mute, Value::Bool(muted)));
        }
        if let Some(channels) = &next_channels {
            properties.push(property(
                spa::SPA_PROP_channelVolumes,
                Value::ValueArray(ValueArray::Float(channels.clone())),
            ));
        }
        let props = Object {
            type_: spa::SPA_TYPE_OBJECT_Props,
            id: spa::SPA_PARAM_Props,
            properties,
        };
        match target {
            Target::Node(node) => {
                with_pod(props, |pod| node.set_param(ParamType::Props, 0, pod));
            }
            Target::Route(device, route) => send_route_props(device, route, props, save),
        }
        let staged = Volume {
            muted,
            channels: next_channels.unwrap_or(volume.channels),
            positions: volume.positions,
        };
        if let Some(core) = self.core.clone()
            && let Ok(sync) = core.sync(0)
        {
            self.next_stage = self.next_stage.wrapping_add(1);
            let stage = self.next_stage;
            let key = (id, direction);
            self.staged_volumes.insert(key, (stage, staged));
            self.pending_syncs
                .push((sync, PendingSync::VolumeSet(key, stage)));
        }
    }
}

/// PipeWire/WirePlumber creates a virtual sink named `auto_null` ("Dummy Output")
/// when no audio output hardware is present.
const DUMMY_SINK: &str = "auto_null";

pub(crate) fn is_dummy_sink(name: Option<&str>) -> bool {
    name == Some(DUMMY_SINK)
}

pub(super) fn is_endpoint_node(facts: &NodeFacts, class: &str) -> bool {
    matches_endpoint_class(&facts.media_class, class)
        && !(class == SINK && is_dummy_sink(facts.name.as_deref()))
}

pub(super) fn matches_endpoint_class(media_class: &str, class: &str) -> bool {
    media_class.starts_with(class) || (media_class == DUPLEX && matches!(class, SINK | SOURCE))
}

fn route_direction_for_class(media_class: &str) -> Option<u32> {
    if media_class.starts_with(SINK) {
        Some(spa::SPA_DIRECTION_OUTPUT)
    } else if media_class.starts_with(SOURCE) {
        Some(spa::SPA_DIRECTION_INPUT)
    } else {
        None
    }
}

pub(super) fn find_route(
    routes: &[Route],
    profile_device: i32,
    direction: Option<u32>,
) -> Option<&Route> {
    let Some(wanted) = direction else {
        return routes.iter().find(|route| route.device == profile_device);
    };
    routes
        .iter()
        .find(|route| route.device == profile_device && route.direction == Some(wanted))
        .or_else(|| {
            routes
                .iter()
                .find(|route| route.device == profile_device && route.direction.is_none())
        })
}

fn is_event_role(role: Option<&str>) -> bool {
    role.is_some_and(|role| {
        role.eq_ignore_ascii_case("notification") || role.eq_ignore_ascii_case("event")
    })
}

pub(super) fn stream_keeps_awake(class: &str, media_role: Option<&str>) -> bool {
    match class {
        PLAYING => !is_event_role(media_role),
        RECORDING => true,
        _ => false,
    }
}

pub(super) fn is_own_internal_stream(
    name: Option<&str>,
    client_pid: Option<u32>,
    own_pid: u32,
) -> bool {
    client_pid == Some(own_pid)
        && matches!(
            name,
            Some(crate::levels::NODE_NAME | crate::sounds::NODE_NAME)
        )
}

pub(super) fn stream_class_in<'a>(
    id: u32,
    own: bool,
    links: &[(u32, u32)],
    node: impl Fn(u32) -> Option<(&'a NodeFacts, bool)>,
) -> Option<&'static str> {
    let (facts, _) = node(id)?;
    if own {
        return None;
    }
    let hears_input = links.iter().any(|&(output, input)| {
        input == id
            && output != id
            && node(output).is_some_and(|(facts, _)| is_audio_input(&facts.media_class))
    });
    if hears_input
        && !is_bluez_internal_capture(facts)
        && !recorded_further_in(id, links.iter().copied(), &node)
    {
        return Some(RECORDING);
    }
    (facts.media_class == PLAYING && facts.link_group.is_none()).then_some(PLAYING)
}

fn group_readers<'a>(
    group: &str,
    id: u32,
    links: &[(u32, u32)],
    node: &impl Fn(u32) -> Option<(&'a NodeFacts, bool)>,
) -> Vec<u32> {
    let source = |node_id: u32| {
        node(node_id).is_some_and(|(facts, _)| {
            facts.link_group.as_deref() == Some(group) && is_audio_input(&facts.media_class)
        })
    };
    links
        .iter()
        .copied()
        .filter(|&(output, _)| source(output))
        .map(|(_, reader)| reader)
        .filter(|&reader| reader != id && node(reader).is_some_and(|(_, running)| running))
        .collect()
}

pub(super) fn recorded_further_in<'a>(
    id: u32,
    links: impl IntoIterator<Item = (u32, u32)>,
    node: impl Fn(u32) -> Option<(&'a NodeFacts, bool)>,
) -> bool {
    let links: Vec<(u32, u32)> = links.into_iter().collect();
    let mut seen = vec![id];
    let mut next = vec![id];
    while let Some(current) = next.pop() {
        let Some(group) = node(current).and_then(|(facts, _)| facts.link_group.as_deref()) else {
            continue;
        };
        for reader in group_readers(group, current, &links, &node) {
            if seen.contains(&reader) {
                continue;
            }
            let further = node(reader).and_then(|(facts, _)| facts.link_group.as_deref());
            if further
                .is_none_or(|further| group_readers(further, reader, &links, &node).is_empty())
            {
                return true;
            }
            seen.push(reader);
            next.push(reader);
        }
    }
    false
}

pub(super) fn recording_label(
    sandboxed: Option<&str>,
    facts: &NodeFacts,
    client_app_id: Option<&str>,
) -> String {
    [
        sandboxed,
        facts.app.as_deref(),
        facts.name.as_deref(),
        facts.description.as_deref(),
        facts.app_id.as_deref(),
        client_app_id,
    ]
    .into_iter()
    .flatten()
    .find(|label| !label.is_empty())
    .unwrap_or(UNKNOWN_APP)
    .to_owned()
}
