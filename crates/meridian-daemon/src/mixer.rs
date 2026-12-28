//! PipeWire's sound outputs, their volumes and the defaults WirePlumber
//! chose, followed as they change and set as asked; whether apps are
//! playing or recording sound, filming or sharing the screen.
//!
//! Volumes are read and set the way WirePlumber's mixer does: on the route
//! of the device behind a node when it has one, so that it is saved with
//! the device, otherwise on the node itself, and on a cubic scale, so that
//! the middle of a slider sounds half as loud.

mod call;
mod graph;
mod registry;
mod volume;

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

pub use self::call::{CallClient, CallSnapshot};
pub(crate) use self::graph::is_dummy_sink;
#[cfg(test)]
use self::{
    call::{is_audio_input, is_bluez_internal_capture},
    graph::{
        find_route, is_endpoint_node, is_own_internal_stream, matches_endpoint_class,
        recorded_further_in, recording_label, stream_keeps_awake,
    },
    volume::{DeviceParamUpdates, DeviceParams, Route, Volume, offered, resolve_volume_mute},
};
use self::{
    graph::{Graph, NodeFacts, stream_class_in},
    registry::adopt,
};

#[cfg(test)]
use meridian_pipewire::{Profile, property};
#[cfg(test)]
use pipewire::spa::{
    param::{ParamInfoFlags, ParamType},
    pod::{Object, Value},
    utils::result::AsyncSeq,
};
use pipewire::{
    context::ContextRc,
    core::{CoreRc, PW_ID_CORE},
    properties::PropertiesBox,
    registry::RegistryRc,
    spa::sys as spa,
    stream::{StreamRc, StreamWeak},
};
use rustix::io::Errno;
#[cfg(test)]
use std::collections::HashMap;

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
            graph.set_volume(
                id,
                Some(volume),
                None,
                Some(spa::SPA_DIRECTION_OUTPUT),
                save,
            );
        }
    }

    /// Mutes the default output or lets it be heard, its volume left as it
    /// is by then.
    pub fn set_muted(&self, muted: bool) {
        let mut graph = self.graph.borrow_mut();
        if let Some(id) = graph.default_node(SINK) {
            graph.set_volume(id, None, Some(muted), Some(spa::SPA_DIRECTION_OUTPUT), true);
        }
    }

    pub fn set_balance(&self, balance: f64, save: bool) {
        let mut graph = self.graph.borrow_mut();
        if let Some(id) = graph.default_node(SINK) {
            graph.set_balance(id, balance, Some(spa::SPA_DIRECTION_OUTPUT), save);
        }
    }

    /// Persists the default output's route volume once a burst settles.
    pub fn save_output_route(&self) {
        let graph = self.graph.borrow();
        if let Some(id) = graph.default_node(SINK) {
            graph.save_route(id, Some(spa::SPA_DIRECTION_OUTPUT));
        }
    }

    /// Persists the default input's route volume once a burst settles.
    pub fn save_input_route(&self) {
        let graph = self.graph.borrow();
        if let Some(id) = graph.default_node(SOURCE) {
            graph.save_route(id, Some(spa::SPA_DIRECTION_INPUT));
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
            graph.set_volume(id, None, Some(muted), Some(spa::SPA_DIRECTION_INPUT), true);
        }
    }

    /// Sets the default input's volume, unmuting when turning it up and
    /// keeping its current or staged mute state at zero.
    pub fn set_input_volume(&self, volume: f64, save: bool) {
        let mut graph = self.graph.borrow_mut();
        if let Some(id) = graph.default_node(SOURCE) {
            graph.set_volume(id, Some(volume), None, Some(spa::SPA_DIRECTION_INPUT), save);
        }
    }

    /// Sets the volume of the stream with the node `id`, unmuting when turning
    /// it up and keeping its current or staged mute state at zero.
    pub fn set_stream_volume(&self, id: u32, volume: f64) {
        let mut graph = self.graph.borrow_mut();
        if graph.stream_class(id).is_some() {
            graph.set_volume(id, Some(volume), None, None, true);
        }
    }

    /// Mutes or unmutes the stream with the node `id`, leaving its volume as is.
    pub fn set_stream_muted(&self, id: u32, muted: bool) {
        let mut graph = self.graph.borrow_mut();
        if graph.stream_class(id).is_some() {
            graph.set_volume(id, None, Some(muted), None, true);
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
            match default_metadata_value(name) {
                Some((kind, value)) => metadata.set_property(0, key, Some(kind), Some(&value)),
                None => metadata.set_property(0, key, None, None),
            }
        }
    }
}

fn default_metadata_value(name: &str) -> Option<(&'static str, String)> {
    (!name.is_empty()).then(|| {
        (
            "Spa:String:JSON",
            serde_json::json!({ "name": name }).to_string(),
        )
    })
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

pub(super) struct Notice {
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

    pub(super) fn post(&self) {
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

#[cfg(test)]
mod tests;
