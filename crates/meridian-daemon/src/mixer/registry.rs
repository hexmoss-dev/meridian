use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

use meridian_pipewire::{Profile, object_of, readable};
use pipewire::{
    client::{Client, ClientChangeMask, ClientListener},
    device::{Device, DeviceChangeMask, DeviceListener},
    metadata::{Metadata, MetadataListener},
    node::{Node, NodeChangeMask, NodeListener},
    registry::{GlobalObject, RegistryRc},
    spa::{param::ParamType, utils::dict::DictRef},
    types::ObjectType,
};

use super::{
    DEFAULT_SINK, DEFAULT_SOURCE, TARGET,
    graph::{ClientEntry, Graph, NodeEntry, NodeFacts, PendingSync},
    volume::{DeviceEntry, DeviceParams, Route, Volume},
};

fn sec_pid(props: Option<&DictRef>) -> Option<u32> {
    prop(props, "pipewire.sec.pid").and_then(|pid| pid.parse().ok())
}

fn app_pid(props: Option<&DictRef>) -> Option<u32> {
    prop(props, "application.process.id").and_then(|pid| pid.parse().ok())
}

fn is_pulse_proxy(props: Option<&DictRef>) -> bool {
    prop(props, "client.api") == Some("pipewire-pulse")
}

fn app_id(props: Option<&DictRef>) -> Option<String> {
    [
        "pipewire.access.portal.app_id",
        "application.id",
        "application.process.binary",
    ]
    .into_iter()
    .find_map(|key| prop(props, key))
    .map(str::to_owned)
}

fn prop<'a>(props: Option<&'a DictRef>, key: &str) -> Option<&'a str> {
    props?.get(key)
}

pub(super) fn adopt(
    graph: &Rc<RefCell<Graph>>,
    registry: &RegistryRc,
    global: &GlobalObject<&DictRef>,
) {
    let props = global.props;
    match global.type_ {
        ObjectType::Node => {
            let Ok(proxy) = registry.bind::<Node, _>(global) else {
                return;
            };
            let listener = follow_node(&proxy, global.id, Rc::downgrade(graph));
            graph.borrow_mut().nodes.insert(
                global.id,
                NodeEntry {
                    proxy,
                    _listener: listener,
                    facts: NodeFacts::default(),
                    volume: None,
                    running: false,
                },
            );
        }
        ObjectType::Device if prop(props, "media.class") == Some("Audio/Device") => {
            let Ok(proxy) = registry.bind::<Device, _>(global) else {
                return;
            };
            let listener = follow_device(&proxy, global.id, Rc::downgrade(graph));
            graph.borrow_mut().devices.insert(
                global.id,
                DeviceEntry {
                    proxy,
                    _listener: listener,
                    device_api: prop(props, "device.api").map(str::to_owned),
                    params: DeviceParams::default(),
                },
            );
        }
        ObjectType::Client => {
            let Ok(proxy) = registry.bind::<Client, _>(global) else {
                return;
            };
            let listener = follow_client(&proxy, global.id, Rc::downgrade(graph));
            graph.borrow_mut().clients.insert(
                global.id,
                ClientEntry {
                    _proxy: proxy,
                    _listener: listener,
                    app_id: None,
                    sandboxed: None,
                    sec_pid: sec_pid(props),
                    app_pid: app_pid(props),
                    pulse_proxy: is_pulse_proxy(props),
                },
            );
        }
        ObjectType::Link => {
            let node = |key| prop(props, key).and_then(|id| id.parse().ok());
            if let Some(link) = node("link.output.node").zip(node("link.input.node")) {
                let mut graph = graph.borrow_mut();
                graph.links.insert(global.id, link);
                graph.changed.post();
            }
        }
        ObjectType::Metadata if prop(props, "metadata.name") == Some("default") => {
            let Ok(proxy) = registry.bind::<Metadata, _>(global) else {
                return;
            };
            let listener = follow_defaults(&proxy, Rc::downgrade(graph));
            let mut graph = graph.borrow_mut();
            graph.metadata = Some((proxy, listener));
            graph.metadata_id = Some(global.id);
        }
        _ => {}
    }
}

fn follow_node(proxy: &Node, id: u32, graph: Weak<RefCell<Graph>>) -> NodeListener {
    let params = graph.clone();
    proxy
        .add_listener_local()
        .info(move |info| {
            let Some(graph) = graph.upgrade() else {
                return;
            };
            let mut graph = graph.borrow_mut();
            let Some(node) = graph.nodes.get_mut(&id) else {
                return;
            };
            // Read raw: NodeInfoRef::state panics on an error without a
            // message.
            let running = info.as_raw().state == pipewire::sys::pw_node_state_PW_NODE_STATE_RUNNING;
            if node.running != running {
                node.running = running;
                graph.changed.post();
            }
            if info.change_mask().contains(NodeChangeMask::PARAMS)
                && readable(info.params(), ParamType::Props)
                && let Some(node) = graph.nodes.get(&id)
            {
                node.proxy
                    .enum_params(0, Some(ParamType::Props), 0, u32::MAX);
            }
            // Other changes come without the properties.
            if !info.change_mask().contains(NodeChangeMask::PROPS) {
                return;
            }
            let Some(node) = graph.nodes.get_mut(&id) else {
                return;
            };
            let props = info.props();
            let facts = NodeFacts {
                name: prop(props, "node.name").map(str::to_owned),
                serial: prop(props, "object.serial").map(str::to_owned),
                description: prop(props, "node.description").map(str::to_owned),
                media_class: prop(props, "media.class").unwrap_or_default().to_owned(),
                media_role: prop(props, "media.role").map(str::to_owned),
                device: prop(props, "device.id").and_then(|id| id.parse().ok()),
                profile_device: prop(props, "card.profile.device").and_then(|id| id.parse().ok()),
                app: prop(props, "application.name").map(str::to_owned),
                app_icon: prop(props, "application.icon-name").map(str::to_owned),
                app_id: app_id(props),
                client: prop(props, "client.id").and_then(|id| id.parse().ok()),
                device_api: prop(props, "device.api").map(str::to_owned),
                link_group: prop(props, "node.link-group").map(str::to_owned),
                bluez5_loopback: prop(props, "bluez5.loopback") == Some("true"),
                capture_sink: prop(props, "stream.capture.sink") == Some("true"),
            };
            node.facts = facts;
            graph.changed.post();
        })
        .param(move |_seq, kind, _index, _next, pod| {
            if kind != ParamType::Props {
                return;
            }
            let Some(volume) = object_of(pod).as_ref().and_then(Volume::from_props) else {
                return;
            };
            let Some(graph) = params.upgrade() else {
                return;
            };
            let mut graph = graph.borrow_mut();
            if let Some(node) = graph.nodes.get_mut(&id)
                && node.volume.as_ref() != Some(&volume)
            {
                node.volume = Some(volume);
                graph.changed.post();
            }
        })
        .register()
}

fn follow_client(proxy: &Client, id: u32, graph: Weak<RefCell<Graph>>) -> ClientListener {
    proxy
        .add_listener_local()
        .info(move |info| {
            if !info.change_mask().contains(ClientChangeMask::PROPS) {
                return;
            }
            let Some(graph) = graph.upgrade() else {
                return;
            };
            let mut graph = graph.borrow_mut();
            if let Some(client) = graph.clients.get_mut(&id) {
                let props = info.props();
                client.app_id = app_id(props);
                // Only PipeWire sets this; any client can give itself the
                // app id.
                let sandboxed = prop(props, "pipewire.sec.flatpak") == Some("true");
                client.sandboxed = sandboxed
                    .then(|| prop(props, "pipewire.access.portal.app_id"))
                    .flatten()
                    .map(str::to_owned);
                client.sec_pid = sec_pid(props);
                client.app_pid = app_pid(props);
                client.pulse_proxy = is_pulse_proxy(props);
                graph.changed.post();
            }
        })
        .register()
}

fn sync_device_params(
    graph: &mut Graph,
    id: u32,
    params: impl IntoIterator<Item = (ParamType, pipewire::spa::param::ParamInfoFlags)>,
) {
    let Some(device) = graph.devices.get_mut(&id) else {
        return;
    };
    let updates = device.params.take_changed_params(params);
    if updates.cleared {
        graph.changed.post();
    }
    if updates.route {
        device
            .proxy
            .enum_params(0, Some(ParamType::Route), 0, u32::MAX);
    }
    if updates.enum_profile {
        device
            .proxy
            .enum_params(0, Some(ParamType::EnumProfile), 0, u32::MAX);
    }
    if updates.profile {
        device
            .proxy
            .enum_params(0, Some(ParamType::Profile), 0, u32::MAX);
    }
    if (updates.route || updates.enum_profile)
        && let Some(core) = graph.core.clone()
        && let Ok(sync) = core.sync(0)
    {
        if updates.route {
            device.params.queue_enum(ParamType::Route, sync);
            graph
                .pending_syncs
                .push((sync, PendingSync::DeviceEnum(id, ParamType::Route)));
        }
        if updates.enum_profile {
            device.params.queue_enum(ParamType::EnumProfile, sync);
            graph
                .pending_syncs
                .push((sync, PendingSync::DeviceEnum(id, ParamType::EnumProfile)));
        }
    }
}

fn follow_device(proxy: &Device, id: u32, graph: Weak<RefCell<Graph>>) -> DeviceListener {
    let informed = graph.clone();
    proxy
        .add_listener_local()
        .info(move |info| {
            let mask = info.change_mask();
            if !mask.contains(DeviceChangeMask::PARAMS) && !mask.contains(DeviceChangeMask::PROPS) {
                return;
            }
            let Some(graph) = informed.upgrade() else {
                return;
            };
            let mut graph = graph.borrow_mut();
            let graph = &mut *graph;
            if mask.contains(DeviceChangeMask::PROPS)
                && let Some(device) = graph.devices.get_mut(&id)
            {
                let api = prop(info.props(), "device.api").map(str::to_owned);
                if device.device_api != api {
                    device.device_api = api;
                    graph.changed.post();
                }
            }
            if mask.contains(DeviceChangeMask::PARAMS) {
                sync_device_params(
                    graph,
                    id,
                    info.params()
                        .iter()
                        .map(|param| (param.id(), param.flags())),
                );
            }
        })
        .param(move |_seq, kind, _index, _next, pod| {
            let Some(object) = object_of(pod) else {
                return;
            };
            let Some(graph) = graph.upgrade() else {
                return;
            };
            let mut graph = graph.borrow_mut();
            let Some(device) = graph.devices.get_mut(&id) else {
                return;
            };
            match kind {
                ParamType::Route => {
                    if let Some(route) = Route::from_param(&object) {
                        device.params.apply_route(route);
                    }
                }
                ParamType::EnumProfile => {
                    if let Some(profile) = Profile::from_param(&object) {
                        device.params.apply_profile_choice(profile);
                    }
                }
                ParamType::Profile => {
                    let current = Profile::current(&object);
                    if device.params.profile != current {
                        device.params.profile = current;
                        graph.changed.post();
                    }
                }
                _ => {}
            }
        })
        .register()
}

fn follow_defaults(proxy: &Metadata, graph: Weak<RefCell<Graph>>) -> MetadataListener {
    proxy
        .add_listener_local()
        .property(move |subject, key, _type, value| {
            let Some(graph) = graph.upgrade() else {
                return 0;
            };
            if subject != 0 {
                let mut graph = graph.borrow_mut();
                match (key, value) {
                    (Some(TARGET), Some(value)) => {
                        graph.targets.insert(subject, value.to_owned());
                    }
                    (Some(TARGET) | None, _) => {
                        graph.targets.remove(&subject);
                    }
                    _ => return 0,
                }
                graph.changed.post();
                return 0;
            }
            let name = value.and_then(|value| {
                let value: serde_json::Value = serde_json::from_str(value).ok()?;
                Some(value.get("name")?.as_str()?.to_owned())
            });
            let mut graph = graph.borrow_mut();
            match key {
                Some(DEFAULT_SINK) => graph.default_sink = name,
                Some(DEFAULT_SOURCE) => graph.default_source = name,
                Some(_) => return 0,
                None => {
                    graph.default_sink = None;
                    graph.default_source = None;
                }
            }
            graph.changed.post();
            0
        })
        .register()
}
