//! PipeWire's sound outputs, their volumes and the defaults WirePlumber
//! chose, followed as they change and set as asked; whether apps are
//! playing or recording sound, filming or sharing the screen.
//!
//! Volumes are read and set the way WirePlumber's mixer does: on the route
//! of the device behind a node when it has one, so that it is saved with
//! the device, otherwise on the node itself, and on a cubic scale, so that
//! the middle of a slider sounds half as loud.

mod call;

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet, VecDeque},
    rc::{Rc, Weak},
};

pub use self::call::{CallClient, CallSnapshot};
use self::call::{
    call_clients_in, hfp_devices_with_recording, is_audio_input, is_bluez_headset_profile_name,
    is_bluez_internal_capture, update_preexisting_hfp_in,
};

use meridian_pipewire::{Profile, object_of, property, readable, with_pod};
use pipewire::{
    client::{Client, ClientChangeMask, ClientListener},
    context::ContextRc,
    core::{CoreRc, PW_ID_CORE},
    device::{Device, DeviceChangeMask, DeviceListener},
    metadata::{Metadata, MetadataListener},
    node::{Node, NodeChangeMask, NodeListener},
    properties::PropertiesBox,
    registry::{GlobalObject, RegistryRc},
    spa::{
        param::ParamType,
        pod::{Object, Value, ValueArray},
        sys as spa,
        utils::{dict::DictRef, result::AsyncSeq},
    },
    stream::{StreamRc, StreamWeak},
    types::ObjectType,
};
use rustix::io::Errno;

const SINK: &str = "Audio/Sink";
const SOURCE: &str = "Audio/Source";
const DUPLEX: &str = "Audio/Duplex";
const DEFAULT_SINK: &str = "default.audio.sink";
const DEFAULT_SOURCE: &str = "default.audio.source";
const CONFIGURED_SINK: &str = "default.configured.audio.sink";
const CONFIGURED_SOURCE: &str = "default.configured.audio.source";
const TARGET: &str = "target.object";
const PLAYING: &str = "Stream/Output/Audio";
const RECORDING: &str = "Stream/Input/Audio";
const VIDEO_SOURCE: &str = "Video/Source";
const SCREENCAST: &str = "meridian-screencast";
const UNKNOWN_APP: &str = "Unknown";

/// A sound output or input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    pub name: String,
    pub description: String,
}

/// An app playing or recording sound.
#[derive(Debug, Clone, PartialEq)]
pub struct Stream {
    /// Its node's.
    pub id: u32,
    pub app: String,
    /// An icon name, or none.
    pub icon: String,
    /// What its desktop entry may be named by: the sandbox's app id, the
    /// one it gives itself, or its program's name; or none.
    pub app_id: String,
    /// On the cubic scale.
    pub volume: f64,
    pub muted: bool,
    /// The output or input it was sent to, by name, or none to follow the
    /// default one.
    pub target: String,
}

/// What the top bar and Settings show of the sound.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sound {
    /// By description.
    pub outputs: Vec<Output>,
    pub default_output: Option<String>,
    /// Of the default output, on the cubic scale.
    pub volume: f64,
    pub muted: bool,
    /// Of the default output, when it has a left and a right.
    pub balance: Option<f64>,
    /// The speakers of the default output, by [`POSITIONS`] name.
    pub channels: Vec<String>,
    /// By description.
    pub inputs: Vec<Output>,
    pub default_input: Option<String>,
    /// Of the default input, on the cubic scale.
    pub input_volume: f64,
    /// Whether the default input is muted, when there is one.
    pub input_muted: Option<bool>,
    /// Playing, by app.
    pub streams: Vec<Stream>,
    /// Recording what an input hears, by app.
    pub recording_streams: Vec<Stream>,
    /// Whether any non-event audio playback or recording stream is running.
    pub active: bool,
    /// Of the device behind the default output and the one behind the
    /// default input.
    pub output_profiles: Profiles,
    pub input_profiles: Profiles,
}

/// The profiles a device can be put in, by priority, and the one it is in.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Profiles {
    /// By index and description.
    pub choices: Vec<(i32, String)>,
    pub current: Option<i32>,
}

/// What the top bar shows of apps watching and listening.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Watched {
    /// The apps recording sound, by name.
    pub recording: Vec<String>,
    pub filming: bool,
    pub sharing_screen: bool,
}

/// The PipeWire connection. Dropping it disconnects.
pub struct Mixer {
    graph: Rc<RefCell<Graph>>,
    core: Core,
    _registry: RegistryRc,
    _listeners: (pipewire::core::Listener, pipewire::registry::Listener),
}

impl Mixer {
    /// Connects, calling `changed` whenever what [`Mixer::sound`] tells
    /// may have changed, and `lost` once PipeWire goes away. Both are
    /// called from an idle source, never from within the mixer's own calls.
    pub fn connect(
        context: &ContextRc,
        changed: impl Fn() + 'static,
        lost: impl Fn() + 'static,
    ) -> Result<Self, pipewire::Error> {
        let core = Core {
            core: context.connect_rc(None)?,
            made: Rc::default(),
        };
        let registry = core.core.get_registry_rc()?;
        let graph = Rc::new(RefCell::new(Graph {
            core: Some(core.core.clone()),
            changed: Notice::new(changed),
            made: Rc::clone(&core.made),
            ..Graph::default()
        }));
        let lost = Notice::new(lost);
        let done_graph = Rc::downgrade(&graph);
        let core_listener = core
            .core
            .add_listener_local()
            .done(move |id, seq| {
                if id == PW_ID_CORE
                    && let Some(graph) = done_graph.upgrade()
                {
                    graph.borrow_mut().finish_sync(seq);
                }
            })
            .error(move |id, _seq, res, message| {
                if id == PW_ID_CORE && res == -Errno::PIPE.raw_os_error() {
                    tracing::warn!("PipeWire went away: {message}");
                    lost.post();
                }
            })
            .register();
        let registry_listener = {
            let weak = Rc::downgrade(&graph);
            let bound = registry.clone();
            let removed = Rc::downgrade(&graph);
            registry
                .add_listener_local()
                .global(move |global| {
                    if let Some(graph) = weak.upgrade() {
                        adopt(&graph, &bound, global);
                    }
                })
                .global_remove(move |id| {
                    if let Some(graph) = removed.upgrade() {
                        graph.borrow_mut().forget(id);
                    }
                })
                .register()
        };
        Ok(Self {
            graph,
            core,
            _registry: registry,
            _listeners: (core_listener, registry_listener),
        })
    }

    pub fn sound(&self) -> Sound {
        self.graph.borrow().sound()
    }

    pub fn watched(&self) -> Watched {
        self.graph.borrow().watched()
    }

    pub fn call_snapshot(&self) -> CallSnapshot {
        self.graph.borrow_mut().call_snapshot()
    }

    /// The connection, for streams of the daemon's own.
    pub fn core(&self) -> &Core {
        &self.core
    }

    /// Whether an app is playing sound, the desktop's own sounds aside.
    pub fn playing(&self) -> bool {
        let graph = self.graph.borrow();
        graph.nodes.iter().any(|(&id, node)| {
            node.running
                && node.facts.media_class == PLAYING
                && !graph.own(id)
                && node.facts.link_group.is_none()
        })
    }

    /// Sets the default output's volume, unmuting when turning it up and
    /// keeping its current or staged mute state at zero.
    pub fn set_volume(&self, volume: f64, save: bool) {
        let mut graph = self.graph.borrow_mut();
        if let Some(id) = graph.default_node(SINK) {
            graph.set_volume(id, Some(volume), None, save);
        }
    }

    /// Mutes the default output or lets it be heard, its volume left as it
    /// is by then.
    pub fn set_muted(&self, muted: bool) {
        let mut graph = self.graph.borrow_mut();
        if let Some(id) = graph.default_node(SINK) {
            graph.set_volume(id, None, Some(muted), true);
        }
    }

    pub fn set_balance(&self, balance: f64, save: bool) {
        let mut graph = self.graph.borrow_mut();
        if let Some(id) = graph.default_node(SINK) {
            graph.set_balance(id, balance, save);
        }
    }

    /// Persists the default output's route volume once a burst settles.
    pub fn save_output_route(&self) {
        let graph = self.graph.borrow();
        if let Some(id) = graph.default_node(SINK) {
            graph.save_route(id);
        }
    }

    /// Persists the default input's route volume once a burst settles.
    pub fn save_input_route(&self) {
        let graph = self.graph.borrow();
        if let Some(id) = graph.default_node(SOURCE) {
            graph.save_route(id);
        }
    }

    /// Puts the device behind the default output in the profile `index`.
    pub fn set_output_profile(&self, index: i32) {
        self.graph.borrow().set_profile(SINK, index);
    }

    pub fn set_input_profile(&self, index: i32) {
        self.graph.borrow().set_profile(SOURCE, index);
    }

    pub fn set_input_muted(&self, muted: bool) {
        let mut graph = self.graph.borrow_mut();
        if let Some(id) = graph.default_node(SOURCE) {
            graph.set_volume(id, None, Some(muted), true);
        }
    }

    /// Sets the default input's volume, unmuting when turning it up and
    /// keeping its current or staged mute state at zero.
    pub fn set_input_volume(&self, volume: f64, save: bool) {
        let mut graph = self.graph.borrow_mut();
        if let Some(id) = graph.default_node(SOURCE) {
            graph.set_volume(id, Some(volume), None, save);
        }
    }

    /// Sets the volume of the stream with the node `id`, unmuting when turning
    /// it up and keeping its current or staged mute state at zero.
    pub fn set_stream_volume(&self, id: u32, volume: f64) {
        let mut graph = self.graph.borrow_mut();
        if graph.stream_class(id).is_some() {
            graph.set_volume(id, Some(volume), None, true);
        }
    }

    /// Mutes or unmutes the stream with the node `id`, leaving its volume as is.
    pub fn set_stream_muted(&self, id: u32, muted: bool) {
        let mut graph = self.graph.borrow_mut();
        if graph.stream_class(id).is_some() {
            graph.set_volume(id, None, Some(muted), true);
        }
    }

    /// Sends the stream with the node `id` to the output or input named
    /// `name`, or back to following the default one for none. WirePlumber
    /// keeps the choice for the app, as other mixers' choices.
    pub fn set_stream_target(&self, id: u32, name: &str) {
        let graph = self.graph.borrow();
        let Some((metadata, _)) = &graph.metadata else {
            return;
        };
        let Some(class) = graph.stream_class(id) else {
            return;
        };
        if name.is_empty() {
            metadata.set_property(id, TARGET, None, None);
            return;
        }
        let endpoint = if class == PLAYING { SINK } else { SOURCE };
        if let Some(serial) = graph
            .named(name, endpoint)
            .and_then(|target| graph.nodes[&target].facts.serial.as_deref())
        {
            metadata.set_property(id, TARGET, Some("Spa:Id"), Some(serial));
        }
    }

    pub fn set_default_output(&self, name: &str) {
        self.set_default(CONFIGURED_SINK, name);
    }

    pub fn set_default_input(&self, name: &str) {
        self.set_default(CONFIGURED_SOURCE, name);
    }

    fn set_default(&self, key: &str, name: &str) {
        if let Some((metadata, _)) = &self.graph.borrow().metadata {
            let value = serde_json::json!({ "name": name }).to_string();
            metadata.set_property(0, key, Some("Spa:String:JSON"), Some(&value));
        }
    }
}

/// The PipeWire connection, for streams of the daemon's own.
#[derive(Clone)]
pub struct Core {
    core: CoreRc,
    made: Rc<RefCell<Vec<StreamWeak>>>,
}

impl Core {
    /// A stream of the daemon's own, never one of an app's.
    pub fn stream(
        &self,
        name: &str,
        properties: PropertiesBox,
    ) -> Result<StreamRc, pipewire::Error> {
        let stream = StreamRc::new(self.core.clone(), name, properties)?;
        let mut made = self.made.borrow_mut();
        made.retain(|made| made.upgrade().is_some());
        made.push(stream.downgrade());
        Ok(stream)
    }
}

struct Notice {
    callback: Rc<dyn Fn()>,
    posted: Rc<Cell<bool>>,
}

impl Notice {
    fn new(callback: impl Fn() + 'static) -> Self {
        Self {
            callback: Rc::new(callback),
            posted: Rc::default(),
        }
    }

    fn post(&self) {
        if self.posted.replace(true) {
            return;
        }
        let callback = Rc::clone(&self.callback);
        let posted = Rc::clone(&self.posted);
        meridian_loop::idle(move || {
            posted.set(false);
            callback();
        });
    }
}

impl Default for Notice {
    fn default() -> Self {
        Self::new(|| {})
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Volume {
    muted: bool,
    channels: Vec<f32>,
    positions: Vec<u32>,
}

impl Volume {
    fn from_props(object: &Object) -> Option<Self> {
        let mut muted = None;
        let mut channels = None;
        let mut positions = Vec::new();
        for property in &object.properties {
            match (property.key, &property.value) {
                (spa::SPA_PROP_mute, Value::Bool(value)) => muted = Some(*value),
                (spa::SPA_PROP_channelVolumes, Value::ValueArray(ValueArray::Float(values))) => {
                    channels = Some(values.clone());
                }
                (spa::SPA_PROP_channelMap, Value::ValueArray(ValueArray::Id(ids))) => {
                    positions = ids.iter().map(|id| id.0).collect();
                }
                _ => {}
            }
        }
        Some(Self {
            muted: muted?,
            channels: channels?,
            positions,
        })
    }

    fn levels(&self) -> impl Iterator<Item = f64> + '_ {
        self.channels
            .iter()
            .map(|&linear| f64::from(linear.max(0.0)).cbrt())
    }

    fn level(&self) -> f64 {
        self.levels().fold(0.0, f64::max)
    }

    fn side_level(&self, side: Side) -> Option<f64> {
        self.levels()
            .zip(&self.positions)
            .filter(|&(_, &position)| Side::of(position) == Some(side))
            .map(|(level, _)| level)
            .reduce(f64::max)
    }

    fn balance(&self) -> Option<f64> {
        let left = self.side_level(Side::Left)?;
        let right = self.side_level(Side::Right)?;
        Some(if left.max(right) <= 0.0 {
            0.0
        } else if left >= right {
            right / left - 1.0
        } else {
            1.0 - left / right
        })
    }

    fn at_level(&self, level: f64) -> Vec<f32> {
        let loudest = self.level();
        self.levels()
            .map(|channel| {
                let scaled = if loudest > 0.0 {
                    channel / loudest * level
                } else {
                    level
                };
                scaled.max(0.0).powi(3) as f32
            })
            .collect()
    }

    fn balanced(&self, balance: f64) -> Vec<f32> {
        let balance = balance.clamp(-1.0, 1.0);
        let loudest = self.level();
        let wanted = |side| match side {
            Side::Left => loudest * (1.0 - balance.max(0.0)),
            Side::Right => loudest * (1.0 + balance.min(0.0)),
        };
        let mut levels: Vec<f64> = self.levels().collect();
        for side in [Side::Left, Side::Right] {
            let had = self.side_level(side).unwrap_or_default();
            for (level, &position) in levels.iter_mut().zip(&self.positions) {
                if Side::of(position) == Some(side) {
                    *level = if had > 0.0 {
                        *level / had * wanted(side)
                    } else {
                        wanted(side)
                    };
                }
            }
        }
        levels
            .into_iter()
            .map(|level| level.max(0.0).powi(3) as f32)
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Left,
    Right,
}

impl Side {
    fn of(position: u32) -> Option<Self> {
        match position {
            spa::SPA_AUDIO_CHANNEL_FL
            | spa::SPA_AUDIO_CHANNEL_RL
            | spa::SPA_AUDIO_CHANNEL_SL
            | spa::SPA_AUDIO_CHANNEL_FLC
            | spa::SPA_AUDIO_CHANNEL_RLC
            | spa::SPA_AUDIO_CHANNEL_FLW
            | spa::SPA_AUDIO_CHANNEL_TFL
            | spa::SPA_AUDIO_CHANNEL_TRL => Some(Self::Left),
            spa::SPA_AUDIO_CHANNEL_FR
            | spa::SPA_AUDIO_CHANNEL_RR
            | spa::SPA_AUDIO_CHANNEL_SR
            | spa::SPA_AUDIO_CHANNEL_FRC
            | spa::SPA_AUDIO_CHANNEL_RRC
            | spa::SPA_AUDIO_CHANNEL_FRW
            | spa::SPA_AUDIO_CHANNEL_TFR
            | spa::SPA_AUDIO_CHANNEL_TRR => Some(Self::Right),
            _ => None,
        }
    }
}

/// The speakers a channel can be named after, as PipeWire names them.
pub const POSITIONS: [(&str, u32); 9] = [
    ("FL", spa::SPA_AUDIO_CHANNEL_FL),
    ("FR", spa::SPA_AUDIO_CHANNEL_FR),
    ("FC", spa::SPA_AUDIO_CHANNEL_FC),
    ("LFE", spa::SPA_AUDIO_CHANNEL_LFE),
    ("RL", spa::SPA_AUDIO_CHANNEL_RL),
    ("RR", spa::SPA_AUDIO_CHANNEL_RR),
    ("RC", spa::SPA_AUDIO_CHANNEL_RC),
    ("SL", spa::SPA_AUDIO_CHANNEL_SL),
    ("SR", spa::SPA_AUDIO_CHANNEL_SR),
];

#[derive(Debug, PartialEq)]
struct Route {
    index: i32,
    device: i32,
    volume: Volume,
}

impl Route {
    fn from_param(object: &Object) -> Option<Self> {
        let mut index = None;
        let mut device = None;
        let mut volume = None;
        for property in &object.properties {
            match (property.key, &property.value) {
                (spa::SPA_PARAM_ROUTE_index, Value::Int(value)) => index = Some(*value),
                (spa::SPA_PARAM_ROUTE_device, Value::Int(value)) => device = Some(*value),
                (spa::SPA_PARAM_ROUTE_props, Value::Object(props)) => {
                    volume = Volume::from_props(props);
                }
                _ => {}
            }
        }
        Some(Self {
            index: index?,
            device: device?,
            volume: volume?,
        })
    }
}

#[derive(Debug, Default)]
struct NodeFacts {
    name: Option<String>,
    serial: Option<String>,
    description: Option<String>,
    media_class: String,
    media_role: Option<String>,
    device: Option<u32>,
    profile_device: Option<i32>,
    app: Option<String>,
    app_icon: Option<String>,
    app_id: Option<String>,
    client: Option<u32>,
    device_api: Option<String>,
    link_group: Option<String>,
    bluez5_loopback: bool,
}

struct NodeEntry {
    proxy: Node,
    _listener: NodeListener,
    facts: NodeFacts,
    volume: Option<Volume>,
    running: bool,
}

struct ClientEntry {
    _proxy: Client,
    _listener: ClientListener,
    app_id: Option<String>,
    sandboxed: Option<String>,
    pid: Option<u32>,
}

#[derive(Default)]
struct DeviceParams {
    routes: Vec<Route>,
    pending_routes: Vec<Route>,
    route_syncs: VecDeque<AsyncSeq>,
    profiles: Vec<Profile>,
    pending_profiles: Vec<Profile>,
    profile_syncs: VecDeque<AsyncSeq>,
    profile: Option<i32>,
}

impl DeviceParams {
    // PipeWire discards the caller's enum_params seq and replies with its wire
    // async seq, so batch boundaries follow FIFO core.sync barriers instead.
    fn queue_enum(&mut self, kind: ParamType, sync: AsyncSeq) {
        match kind {
            ParamType::Route => self.route_syncs.push_back(sync),
            ParamType::EnumProfile => self.profile_syncs.push_back(sync),
            _ => {}
        }
    }

    fn apply_route(&mut self, route: Route) {
        if self.route_syncs.is_empty() {
            return;
        }
        self.pending_routes
            .retain(|kept| kept.device != route.device);
        self.pending_routes.push(route);
    }

    fn apply_profile_choice(&mut self, profile: Profile) {
        if self.profile_syncs.is_empty() {
            return;
        }
        self.pending_profiles
            .retain(|kept| kept.index != profile.index);
        self.pending_profiles.push(profile);
    }

    fn finish_enum(&mut self, kind: ParamType, sync: AsyncSeq) -> bool {
        match kind {
            ParamType::Route if self.route_syncs.front() == Some(&sync) => {
                self.route_syncs.pop_front();
                let next = std::mem::take(&mut self.pending_routes);
                let changed = self.routes != next;
                self.routes = next;
                changed
            }
            ParamType::EnumProfile if self.profile_syncs.front() == Some(&sync) => {
                self.profile_syncs.pop_front();
                let next = std::mem::take(&mut self.pending_profiles);
                let changed = self.profiles != next;
                self.profiles = next;
                changed
            }
            _ => false,
        }
    }
}

struct DeviceEntry {
    proxy: Device,
    _listener: DeviceListener,
    device_api: Option<String>,
    params: DeviceParams,
}

impl DeviceEntry {
    fn profiles(&self) -> Profiles {
        offered(&self.params.profiles, self.params.profile)
    }

    fn active_profile_name(&self) -> Option<&str> {
        let current = self.params.profile?;
        self.params
            .profiles
            .iter()
            .find(|profile| profile.index == current)
            .map(|profile| profile.name.as_str())
    }

    fn is_bluez_headset_profile(&self) -> bool {
        is_bluez_headset_profile_name(self.device_api.as_deref(), self.active_profile_name())
    }
}

fn offered(profiles: &[Profile], current: Option<i32>) -> Profiles {
    let mut choices: Vec<&Profile> = profiles
        .iter()
        .filter(|profile| {
            current == Some(profile.index) || (profile.available && profile.name != "off")
        })
        .collect();
    choices.sort_by_key(|profile| (std::cmp::Reverse(profile.priority), profile.index));
    Profiles {
        choices: choices
            .into_iter()
            .map(|profile| (profile.index, profile.description.clone()))
            .collect(),
        current,
    }
}

enum PendingSync {
    DeviceEnum(u32, ParamType),
    VolumeSet(u32, u64),
    VolumeConfirmed(u32, u64),
}

#[derive(Default)]
struct Graph {
    core: Option<CoreRc>,
    nodes: HashMap<u32, NodeEntry>,
    devices: HashMap<u32, DeviceEntry>,
    clients: HashMap<u32, ClientEntry>,
    links: HashMap<u32, (u32, u32)>,
    pending_syncs: Vec<(AsyncSeq, PendingSync)>,
    staged_volumes: HashMap<u32, (u64, Volume)>,
    next_stage: u64,
    made: Rc<RefCell<Vec<StreamWeak>>>,
    metadata: Option<(Metadata, MetadataListener)>,
    metadata_id: Option<u32>,
    default_sink: Option<String>,
    default_source: Option<String>,
    targets: HashMap<u32, String>,
    preexisting_hfp: HashSet<u32>,
    prev_hfp: HashSet<u32>,
    changed: Notice,
}

enum Target<'a> {
    Node(&'a Node),
    Route(&'a Device, &'a Route),
}

impl Graph {
    fn forget(&mut self, id: u32) {
        let removed_node = self.nodes.remove(&id).is_some();
        let removed_device = self.devices.remove(&id).is_some();
        if removed_node {
            self.staged_volumes.remove(&id);
            self.pending_syncs.retain(|(_, sync)| {
                !matches!(
                    sync,
                    PendingSync::VolumeSet(node, _) | PendingSync::VolumeConfirmed(node, _)
                        if *node == id
                )
            });
        }
        if removed_device {
            self.preexisting_hfp.remove(&id);
            self.prev_hfp.remove(&id);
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

    fn finish_sync(&mut self, seq: AsyncSeq) {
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
                    PendingSync::VolumeSet(node_id, stage) => {
                        if self
                            .staged_volumes
                            .get(&node_id)
                            .is_some_and(|&(kept, _)| kept == stage)
                        {
                            // Wait one additional round-trip so enum_params triggered by the
                            // set_param's info event delivers its updated Props/Route first.
                            if let Some(core) = self.core.as_ref()
                                && let Ok(confirm) = core.sync(0)
                            {
                                followups
                                    .push((confirm, PendingSync::VolumeConfirmed(node_id, stage)));
                            } else {
                                self.staged_volumes.remove(&node_id);
                            }
                        }
                    }
                    PendingSync::VolumeConfirmed(node_id, stage) => {
                        if self
                            .staged_volumes
                            .get(&node_id)
                            .is_some_and(|&(kept, _)| kept == stage)
                        {
                            self.staged_volumes.remove(&node_id);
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

    fn named(&self, name: &str, class: &str) -> Option<u32> {
        self.nodes
            .iter()
            .find(|(_, node)| {
                node.facts.name.as_deref() == Some(name)
                    && node.facts.media_class.starts_with(class)
            })
            .map(|(&id, _)| id)
    }

    fn default_node(&self, class: &str) -> Option<u32> {
        let name = match class {
            SINK => self.default_sink.as_deref(),
            _ => self.default_source.as_deref(),
        }?;
        self.named(name, class)
    }

    fn volume(&self, id: u32) -> Option<(Target<'_>, Volume)> {
        let node = self.nodes.get(&id)?;
        let route = node.facts.device.zip(node.facts.profile_device).and_then(
            |(device, profile_device)| {
                let device = self.devices.get(&device)?;
                let route = device
                    .params
                    .routes
                    .iter()
                    .find(|route| route.device == profile_device)?;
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
            .filter(|node| node.facts.media_class.starts_with(class))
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

    fn stream_class(&self, id: u32) -> Option<&'static str> {
        let links: Vec<(u32, u32)> = self.links.values().copied().collect();
        stream_class_in(id, self.own(id), &links, |node| {
            self.nodes
                .get(&node)
                .map(|entry| (&entry.facts, entry.running))
        })
    }

    fn own(&self, id: u32) -> bool {
        if self.nodes.get(&id).is_some_and(|node| {
            let pid = node
                .facts
                .client
                .and_then(|client| self.clients.get(&client))
                .and_then(|client| client.pid);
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
            .filter(|&(&id, node)| {
                self.stream_class(id) == Some(class)
                    && !(class == RECORDING && is_bluez_internal_capture(&node.facts))
            })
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

    fn set_profile(&self, class: &str, index: i32) {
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

    fn sound(&self) -> Sound {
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
            if let Some((_, volume)) = self.volume(id) {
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
            if let Some((_, volume)) = self.volume(id) {
                sound.input_volume = volume.level();
                sound.input_muted = Some(volume.muted);
            }
        }
        sound
    }

    fn watched(&self) -> Watched {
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

    fn call_snapshot(&mut self) -> CallSnapshot {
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
        update_preexisting_hfp_in(
            &mut self.prev_hfp,
            &mut self.preexisting_hfp,
            &hfp_now,
            &devices_with_recording,
        );

        let call_clients = call_clients_in(
            &node_list,
            &links,
            &lookup_node,
            |client_id| {
                self.clients.get(&client_id).map(|client| {
                    (
                        client.pid,
                        client.sandboxed.as_deref(),
                        client.app_id.as_deref(),
                    )
                })
            },
            &hfp_now,
            &self.preexisting_hfp,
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

    fn set_volume(&mut self, id: u32, level: Option<f64>, muted: Option<bool>, save: bool) {
        let current_muted = self.effective_volume(id).is_some_and(|volume| volume.muted);
        let next_muted = resolve_volume_mute(level, muted, current_muted);
        self.set_channels(
            id,
            |volume| level.map(|level| volume.at_level(level)),
            next_muted,
            save,
        );
    }

    fn set_balance(&mut self, id: u32, balance: f64, save: bool) {
        let Some(volume) = self.effective_volume(id) else {
            return;
        };
        if volume.balance().is_some() {
            let muted = volume.muted;
            self.set_channels(id, |volume| Some(volume.balanced(balance)), muted, save);
        }
    }

    fn effective_volume(&self, id: u32) -> Option<Volume> {
        self.staged_volumes
            .get(&id)
            .map(|(_, volume)| volume.clone())
            .or_else(|| self.volume(id).map(|(_, volume)| volume))
    }

    fn save_route(&self, id: u32) {
        let Some((Target::Route(device, route), observed)) = self.volume(id) else {
            return;
        };
        let volume = self
            .staged_volumes
            .get(&id)
            .map_or(observed, |(_, staged)| staged.clone());
        let props = Object {
            type_: spa::SPA_TYPE_OBJECT_Props,
            id: spa::SPA_PARAM_Props,
            properties: vec![
                property(spa::SPA_PROP_mute, Value::Bool(volume.muted)),
                property(
                    spa::SPA_PROP_channelVolumes,
                    Value::ValueArray(ValueArray::Float(volume.channels)),
                ),
            ],
        };
        send_route_props(device, route, props, true);
    }

    fn set_channels(
        &mut self,
        id: u32,
        channels: impl FnOnce(&Volume) -> Option<Vec<f32>>,
        muted: bool,
        save: bool,
    ) {
        let Some((target, observed)) = self.volume(id) else {
            return;
        };
        let volume = self
            .staged_volumes
            .get(&id)
            .map_or(observed, |(_, staged)| staged.clone());
        let next_channels = channels(&volume);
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
            self.staged_volumes.insert(id, (stage, staged));
            self.pending_syncs
                .push((sync, PendingSync::VolumeSet(id, stage)));
        }
    }
}

fn resolve_volume_mute(
    level: Option<f64>,
    explicit_muted: Option<bool>,
    current_muted: bool,
) -> bool {
    match explicit_muted {
        Some(muted) => muted,
        None => current_muted && level.is_none_or(|value| value <= 0.0),
    }
}

fn channels_differ(current: &[f32], next: &[f32]) -> bool {
    current.len() != next.len()
        || current
            .iter()
            .zip(next)
            .any(|(before, after)| (before - after).abs() > 1e-6)
}

fn send_route_props(device: &Device, route: &Route, props: Object, save: bool) {
    let route = Object {
        type_: spa::SPA_TYPE_OBJECT_ParamRoute,
        id: spa::SPA_PARAM_Route,
        properties: vec![
            property(spa::SPA_PARAM_ROUTE_index, Value::Int(route.index)),
            property(spa::SPA_PARAM_ROUTE_device, Value::Int(route.device)),
            property(spa::SPA_PARAM_ROUTE_props, Value::Object(props)),
            property(spa::SPA_PARAM_ROUTE_save, Value::Bool(save)),
        ],
    };
    with_pod(route, |pod| device.set_param(ParamType::Route, 0, pod));
}

fn is_event_role(role: Option<&str>) -> bool {
    role.is_some_and(|role| {
        role.eq_ignore_ascii_case("notification") || role.eq_ignore_ascii_case("event")
    })
}

fn stream_keeps_awake(class: &str, media_role: Option<&str>) -> bool {
    match class {
        PLAYING => !is_event_role(media_role),
        RECORDING => true,
        _ => false,
    }
}

fn is_own_internal_stream(name: Option<&str>, client_pid: Option<u32>, own_pid: u32) -> bool {
    client_pid == Some(own_pid)
        && matches!(
            name,
            Some(crate::levels::NODE_NAME | crate::sounds::NODE_NAME)
        )
}

fn client_pid(props: Option<&DictRef>) -> Option<u32> {
    // Prefer PipeWire's peer-credential PID over the client-supplied process id.
    prop(props, "pipewire.sec.pid")
        .or_else(|| prop(props, "application.process.id"))
        .and_then(|pid| pid.parse().ok())
}

fn stream_class_in<'a>(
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
    if hears_input && !recorded_further_in(id, links.iter().copied(), &node) {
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

fn recorded_further_in<'a>(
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

fn recording_label(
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

fn adopt(graph: &Rc<RefCell<Graph>>, registry: &RegistryRc, global: &GlobalObject<&DictRef>) {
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
                    pid: client_pid(props),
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
                client.pid = client_pid(props);
                graph.changed.post();
            }
        })
        .register()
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
            if !mask.contains(DeviceChangeMask::PARAMS) {
                return;
            }
            let Some(device) = graph.devices.get(&id) else {
                return;
            };
            let mut enum_routes = false;
            let mut enum_profiles = false;
            for kind in [ParamType::Route, ParamType::EnumProfile, ParamType::Profile] {
                if readable(info.params(), kind) {
                    device.proxy.enum_params(0, Some(kind), 0, u32::MAX);
                    match kind {
                        ParamType::Route => enum_routes = true,
                        ParamType::EnumProfile => enum_profiles = true,
                        _ => {}
                    }
                }
            }
            if (enum_routes || enum_profiles)
                && let Some(core) = graph.core.clone()
                && let Ok(sync) = core.sync(0)
                && let Some(device) = graph.devices.get_mut(&id)
            {
                if enum_routes {
                    device.params.queue_enum(ParamType::Route, sync);
                    graph
                        .pending_syncs
                        .push((sync, PendingSync::DeviceEnum(id, ParamType::Route)));
                }
                if enum_profiles {
                    device.params.queue_enum(ParamType::EnumProfile, sync);
                    graph
                        .pending_syncs
                        .push((sync, PendingSync::DeviceEnum(id, ParamType::EnumProfile)));
                }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(index: i32, name: &str, priority: i32, available: u32) -> Object {
        Object {
            type_: spa::SPA_TYPE_OBJECT_ParamProfile,
            id: spa::SPA_PARAM_EnumProfile,
            properties: vec![
                property(spa::SPA_PARAM_PROFILE_index, Value::Int(index)),
                property(spa::SPA_PARAM_PROFILE_name, Value::String(name.to_owned())),
                property(
                    spa::SPA_PARAM_PROFILE_description,
                    Value::String(format!("The {name}")),
                ),
                property(spa::SPA_PARAM_PROFILE_priority, Value::Int(priority)),
                property(
                    spa::SPA_PARAM_PROFILE_available,
                    Value::Id(pipewire::spa::utils::Id(available)),
                ),
            ],
        }
    }

    #[test]
    fn the_profiles_offered_leave_out_off_and_the_unplugged_but_not_the_current() {
        let profiles: Vec<Profile> = [
            profile(0, "off", 0, spa::SPA_PARAM_AVAILABILITY_yes),
            profile(1, "analog", 100, spa::SPA_PARAM_AVAILABILITY_unknown),
            profile(2, "hdmi", 200, spa::SPA_PARAM_AVAILABILITY_yes),
            profile(3, "headset", 300, spa::SPA_PARAM_AVAILABILITY_no),
            profile(4, "surround", 50, spa::SPA_PARAM_AVAILABILITY_no),
        ]
        .iter()
        .filter_map(Profile::from_param)
        .collect();
        assert_eq!(profiles.len(), 5);
        let descriptions = |current| -> Vec<String> {
            offered(&profiles, current)
                .choices
                .into_iter()
                .map(|(_, description)| description)
                .collect()
        };
        assert_eq!(descriptions(Some(2)), ["The hdmi", "The analog"]);
        assert_eq!(
            descriptions(Some(4)),
            ["The hdmi", "The analog", "The surround"]
        );
    }

    #[test]
    fn recording_label_falls_back_to_non_empty_placeholder_when_names_are_missing() {
        let empty = NodeFacts::default();
        assert_eq!(recording_label(None, &empty, None), UNKNOWN_APP);
        let blanks = NodeFacts {
            app: Some(String::new()),
            name: Some(String::new()),
            description: Some(String::new()),
            app_id: Some(String::new()),
            ..NodeFacts::default()
        };
        assert_eq!(recording_label(Some(""), &blanks, Some("")), UNKNOWN_APP);
        assert_eq!(
            recording_label(Some("org.example.App"), &blanks, Some("binary")),
            "org.example.App"
        );
        assert_eq!(recording_label(None, &blanks, Some("binary")), "binary");
    }

    #[test]
    fn audio_input_matches_source_and_duplex_classes() {
        assert!(is_audio_input("Audio/Source"));
        assert!(is_audio_input("Audio/Source/Virtual"));
        assert!(is_audio_input("Audio/Duplex"));
        assert!(!is_audio_input("Audio/Sink"));
        assert!(!is_audio_input("Stream/Output/Audio"));
        assert!(!is_audio_input(""));
    }

    fn test_route(index: i32, device: i32) -> Route {
        Route {
            index,
            device,
            volume: Volume {
                muted: false,
                channels: vec![1.0],
                positions: Vec::new(),
            },
        }
    }

    #[test]
    fn device_routes_stay_intact_during_reenumeration_and_drop_stale_entries_on_finish() {
        let mut params = DeviceParams::default();
        let sync1 = AsyncSeq::from_seq(1);
        params.queue_enum(ParamType::Route, sync1);
        params.apply_route(test_route(0, 0));
        params.apply_route(test_route(1, 1));
        assert!(params.finish_enum(ParamType::Route, sync1));
        assert_eq!(
            params.routes.iter().map(|r| r.device).collect::<Vec<_>>(),
            [0, 1]
        );

        // Re-enumeration keeps previous routes live until sync completes so
        // mid-drag volume writes never fall back to node software volume.
        let sync2 = AsyncSeq::from_seq(2);
        params.queue_enum(ParamType::Route, sync2);
        assert_eq!(
            params.routes.iter().map(|r| r.device).collect::<Vec<_>>(),
            [0, 1]
        );
        params.apply_route(test_route(2, 2));
        assert!(params.finish_enum(ParamType::Route, sync2));
        assert_eq!(
            params.routes.iter().map(|r| r.device).collect::<Vec<_>>(),
            [2]
        );

        // Overlapping enumerations commit strictly in FIFO barrier order without
        // leaking batch 1 entries into batch 2.
        let sync3 = AsyncSeq::from_seq(3);
        let sync4 = AsyncSeq::from_seq(4);
        params.queue_enum(ParamType::Route, sync3);
        params.queue_enum(ParamType::Route, sync4);
        params.apply_route(test_route(2, 2));
        assert!(!params.finish_enum(ParamType::Route, sync4));
        assert!(!params.finish_enum(ParamType::Route, sync3));
        assert_eq!(
            params.routes.iter().map(|r| r.device).collect::<Vec<_>>(),
            [2]
        );
        params.apply_route(test_route(3, 3));
        assert!(params.finish_enum(ParamType::Route, sync4));
        assert_eq!(
            params.routes.iter().map(|r| r.device).collect::<Vec<_>>(),
            [3]
        );

        // An empty re-enumeration (e.g. profile switched off) clears stale routes on finish.
        let sync5 = AsyncSeq::from_seq(5);
        params.queue_enum(ParamType::Route, sync5);
        assert!(params.finish_enum(ParamType::Route, sync5));
        assert_eq!(params.routes, []);
    }

    #[test]
    fn device_params_commits_routes_and_profiles_on_fifo_sync_barriers() {
        let mut params = DeviceParams::default();
        // Params arriving with no barrier queued are ignored.
        params.apply_route(test_route(0, 0));
        assert_eq!(params.pending_routes, []);

        let sync = AsyncSeq::from_seq(0x17);
        params.queue_enum(ParamType::Route, sync);
        params.queue_enum(ParamType::EnumProfile, sync);
        params.apply_route(test_route(0, 0));
        params.apply_profile_choice(
            Profile::from_param(&profile(1, "a2dp", 1000, spa::SPA_PARAM_AVAILABILITY_yes))
                .expect("profile"),
        );
        assert!(params.finish_enum(ParamType::Route, sync));
        assert!(params.finish_enum(ParamType::EnumProfile, sync));
        assert_eq!(params.routes.len(), 1);
        assert_eq!(params.profiles.len(), 1);
    }

    #[test]
    fn staged_mute_is_preserved_for_zero_volume_and_cleared_when_turning_up() {
        let mut graph = Graph::default();
        graph.staged_volumes.insert(
            7,
            (
                1,
                Volume {
                    muted: true,
                    channels: vec![0.25],
                    positions: Vec::new(),
                },
            ),
        );
        let staged_muted = graph.effective_volume(7).is_some_and(|volume| volume.muted);
        assert!(staged_muted);
        assert!(resolve_volume_mute(Some(0.0), None, staged_muted));
        assert!(!resolve_volume_mute(Some(0.1), None, staged_muted));
        assert!(resolve_volume_mute(None, Some(true), false));
        assert!(!resolve_volume_mute(None, Some(false), true));
    }

    #[test]
    fn bluez_internal_capture_filter_matches_wireplumber_loopback_only() {
        let loopback = NodeFacts {
            name: Some("bluez_capture_internal.AA_BB_CC".to_owned()),
            media_class: "Stream/Input/Audio/Internal".to_owned(),
            bluez5_loopback: true,
            ..NodeFacts::default()
        };
        assert!(is_bluez_internal_capture(&loopback));

        let spy = NodeFacts {
            name: Some("InternalSpy".to_owned()),
            media_class: "Stream/Input/Audio/Internal".to_owned(),
            bluez5_loopback: false,
            ..NodeFacts::default()
        };
        assert!(!is_bluez_internal_capture(&spy));

        let regular = NodeFacts {
            name: Some("bluez_capture_internal.spoof".to_owned()),
            media_class: RECORDING.to_owned(),
            bluez5_loopback: true,
            ..NodeFacts::default()
        };
        assert!(!is_bluez_internal_capture(&regular));
    }

    #[test]
    fn stream_keeps_awake_filters_notification_and_event_roles() {
        assert!(stream_keeps_awake(PLAYING, None));
        assert!(stream_keeps_awake(PLAYING, Some("Music")));
        assert!(stream_keeps_awake(PLAYING, Some("Movie")));
        assert!(!stream_keeps_awake(PLAYING, Some("Notification")));
        assert!(!stream_keeps_awake(PLAYING, Some("notification")));
        assert!(!stream_keeps_awake(PLAYING, Some("Event")));
        assert!(!stream_keeps_awake(PLAYING, Some("event")));
        assert!(stream_keeps_awake(RECORDING, None));
        assert!(stream_keeps_awake(RECORDING, Some("Notification")));
        assert!(!stream_keeps_awake(SINK, None));
    }

    #[test]
    fn level_meter_and_its_filter_chain_are_not_reported_as_recordings() {
        let own_pid = 4242;
        assert!(is_own_internal_stream(
            Some(crate::levels::NODE_NAME),
            Some(own_pid),
            own_pid
        ));
        assert!(is_own_internal_stream(
            Some(crate::sounds::NODE_NAME),
            Some(own_pid),
            own_pid
        ));
        assert!(!is_own_internal_stream(
            Some("voice-recorder"),
            Some(own_pid),
            own_pid
        ));
        assert!(!is_own_internal_stream(None, Some(own_pid), own_pid));

        let mut nodes = HashMap::new();
        // Hardware microphone (1) -> filter-chain capture (2) + virtual source (3) -> level meter (4).
        nodes.insert(
            1_u32,
            (
                NodeFacts {
                    media_class: SOURCE.to_owned(),
                    ..NodeFacts::default()
                },
                true,
            ),
        );
        nodes.insert(
            2_u32,
            (
                NodeFacts {
                    media_class: RECORDING.to_owned(),
                    link_group: Some("dsp-mic".to_owned()),
                    ..NodeFacts::default()
                },
                true,
            ),
        );
        nodes.insert(
            3_u32,
            (
                NodeFacts {
                    media_class: "Audio/Source/Virtual".to_owned(),
                    link_group: Some("dsp-mic".to_owned()),
                    ..NodeFacts::default()
                },
                true,
            ),
        );
        nodes.insert(
            4_u32,
            (
                NodeFacts {
                    name: Some(crate::levels::NODE_NAME.to_owned()),
                    media_class: RECORDING.to_owned(),
                    client: Some(10),
                    ..NodeFacts::default()
                },
                true,
            ),
        );
        nodes.insert(
            5_u32,
            (
                NodeFacts {
                    name: Some("voice-recorder".to_owned()),
                    media_class: RECORDING.to_owned(),
                    client: Some(11),
                    ..NodeFacts::default()
                },
                true,
            ),
        );

        let client_pids = HashMap::from([(10_u32, own_pid), (11_u32, own_pid + 1)]);
        let lookup = |id: u32| nodes.get(&id).map(|(facts, running)| (facts, *running));
        let classify = |id: u32, links: &[(u32, u32)]| {
            let pid = nodes
                .get(&id)
                .and_then(|(facts, _)| facts.client)
                .and_then(|client| client_pids.get(&client).copied());
            let own = is_own_internal_stream(
                nodes.get(&id).and_then(|(facts, _)| facts.name.as_deref()),
                pid,
                own_pid,
            );
            stream_class_in(id, own, links, lookup)
        };

        let meter_only_links = [(1, 2), (3, 4)];
        assert!(recorded_further_in(2, meter_only_links, lookup));
        assert_eq!(classify(2, &meter_only_links), None);
        assert_eq!(classify(4, &meter_only_links), None);

        let with_app_links = [(1, 2), (3, 4), (3, 5)];
        assert!(recorded_further_in(2, with_app_links, lookup));
        assert_eq!(classify(5, &with_app_links), Some(RECORDING));
    }

    #[test]
    fn foreign_client_spoofing_internal_stream_name_is_reported_as_recording() {
        let own_pid = std::process::id();
        let foreign_pid = own_pid.wrapping_add(1);
        let mut nodes = HashMap::new();
        nodes.insert(
            1_u32,
            (
                NodeFacts {
                    media_class: SOURCE.to_owned(),
                    ..NodeFacts::default()
                },
                true,
            ),
        );
        nodes.insert(
            2_u32,
            (
                NodeFacts {
                    name: Some(crate::levels::NODE_NAME.to_owned()),
                    media_class: RECORDING.to_owned(),
                    client: Some(20),
                    ..NodeFacts::default()
                },
                true,
            ),
        );
        nodes.insert(
            3_u32,
            (
                NodeFacts {
                    name: Some(crate::levels::NODE_NAME.to_owned()),
                    media_class: RECORDING.to_owned(),
                    client: Some(21),
                    ..NodeFacts::default()
                },
                true,
            ),
        );
        nodes.insert(
            4_u32,
            (
                NodeFacts {
                    name: Some(crate::sounds::NODE_NAME.to_owned()),
                    media_class: RECORDING.to_owned(),
                    client: Some(21),
                    ..NodeFacts::default()
                },
                true,
            ),
        );
        nodes.insert(
            5_u32,
            (
                NodeFacts {
                    name: Some(crate::levels::NODE_NAME.to_owned()),
                    media_class: RECORDING.to_owned(),
                    client: None,
                    ..NodeFacts::default()
                },
                true,
            ),
        );

        let client_pids = HashMap::from([(20_u32, own_pid), (21_u32, foreign_pid)]);
        let links = [(1, 2), (1, 3), (1, 4), (1, 5)];
        let lookup = |id: u32| nodes.get(&id).map(|(facts, running)| (facts, *running));
        let classify = |id: u32| {
            let pid = nodes
                .get(&id)
                .and_then(|(facts, _)| facts.client)
                .and_then(|client| client_pids.get(&client).copied());
            let own = is_own_internal_stream(
                nodes.get(&id).and_then(|(facts, _)| facts.name.as_deref()),
                pid,
                own_pid,
            );
            stream_class_in(id, own, &links, lookup)
        };

        assert_eq!(classify(2), None);
        assert_eq!(classify(3), Some(RECORDING));
        assert_eq!(classify(4), Some(RECORDING));
        assert_eq!(classify(5), Some(RECORDING));
    }
}
