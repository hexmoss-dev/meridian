use std::{
    fmt::Display,
    sync::{Arc, Mutex, PoisonError},
};

use meridian_loop::bus::Calls;
use zbus::{Connection, Variant, fdo, message::Header, object_server::SignalEmitter};

use super::{AudioState, Set, Shared};
use crate::{
    caller,
    mixer::{Stream, Watched},
    sounds,
};

pub(super) const PATH: &str = "/org/hexmoss/meridian/Audio";
pub(super) const INTERFACE: &str = "org.hexmoss.meridian.Audio";
pub(super) const PROPERTY_NAMES: [&str; 20] = [
    "Available",
    "Active",
    "Volume",
    "Muted",
    "Outputs",
    "DefaultOutput",
    "Balance",
    "Channels",
    "HasInput",
    "InputMuted",
    "Inputs",
    "DefaultInput",
    "InputVolume",
    "Streams",
    "RecordingStreams",
    "OutputProfiles",
    "OutputProfile",
    "InputProfiles",
    "InputProfile",
    "SuppressAvrcpPlay",
];
pub(super) const PRIVACY_PATH: &str = "/org/hexmoss/meridian/Privacy";
pub(super) const PRIVACY: &str = "org.hexmoss.meridian.Privacy";
pub(super) const PRIVACY_PROPERTY_NAMES: [&str; 3] = ["Recording", "Filming", "SharingScreen"];

pub(super) struct Served {
    calls: Calls<Shared>,
    told: Arc<Mutex<AudioState>>,
}

impl Served {
    pub(super) fn new(calls: Calls<Shared>, told: Arc<Mutex<AudioState>>) -> Self {
        Self { calls, told }
    }

    async fn set(&self, connection: &Connection, header: &Header<'_>, set: Set) -> fdo::Result<()> {
        caller::require_unsandboxed(connection, header).await?;
        self.calls.run(move |shared| shared.call(set)).await
    }

    fn get<T>(&self, name: &str) -> fdo::Result<T>
    where
        T: TryFrom<Variant<'static>>,
        T::Error: Display,
    {
        let value = value_of(
            &self.told.lock().unwrap_or_else(PoisonError::into_inner),
            name,
        );
        T::try_from(value).map_err(|error| fdo::Error::Failed(error.to_string()))
    }
}

fn sender(header: &Header<'_>) -> fdo::Result<String> {
    header
        .sender()
        .map(ToString::to_string)
        .ok_or_else(|| fdo::Error::InvalidArgs("a caller with no name".to_owned()))
}

fn finite(value: f64) -> fdo::Result<f64> {
    value
        .is_finite()
        .then_some(value)
        .ok_or_else(|| fdo::Error::InvalidArgs(format!("{value} is not finite")))
}

#[zbus::interface(name = "org.hexmoss.meridian.Audio")]
impl Served {
    async fn set_volume(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        volume: f64,
    ) -> fdo::Result<()> {
        self.set(connection, &header, Set::Volume(finite(volume)?))
            .await
    }

    async fn set_muted(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        muted: bool,
    ) -> fdo::Result<()> {
        self.set(connection, &header, Set::Muted(muted)).await
    }

    async fn set_default_output(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        name: String,
    ) -> fdo::Result<()> {
        self.set(connection, &header, Set::DefaultOutput(name))
            .await
    }

    async fn set_balance(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        balance: f64,
    ) -> fdo::Result<()> {
        self.set(connection, &header, Set::Balance(finite(balance)?))
            .await
    }

    async fn set_output_profile(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        index: i32,
    ) -> fdo::Result<()> {
        self.set(connection, &header, Set::OutputProfile(index))
            .await
    }

    async fn set_input_profile(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        index: i32,
    ) -> fdo::Result<()> {
        self.set(connection, &header, Set::InputProfile(index))
            .await
    }

    async fn set_input_muted(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        muted: bool,
    ) -> fdo::Result<()> {
        self.set(connection, &header, Set::InputMuted(muted)).await
    }

    async fn set_default_input(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        name: String,
    ) -> fdo::Result<()> {
        self.set(connection, &header, Set::DefaultInput(name)).await
    }

    async fn set_input_volume(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        volume: f64,
    ) -> fdo::Result<()> {
        self.set(connection, &header, Set::InputVolume(finite(volume)?))
            .await
    }

    async fn set_stream_volume(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        id: u32,
        volume: f64,
    ) -> fdo::Result<()> {
        self.set(connection, &header, Set::StreamVolume(id, finite(volume)?))
            .await
    }

    async fn set_stream_muted(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        id: u32,
        muted: bool,
    ) -> fdo::Result<()> {
        self.set(connection, &header, Set::StreamMuted(id, muted))
            .await
    }

    async fn set_stream_target(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        id: u32,
        name: String,
    ) -> fdo::Result<()> {
        self.set(connection, &header, Set::StreamTarget(id, name))
            .await
    }

    async fn play(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        name: String,
    ) -> fdo::Result<()> {
        caller::require_unsandboxed(connection, &header).await?;
        if !sounds::is_valid_name(&name) {
            return Err(fdo::Error::InvalidArgs(format!(
                "invalid sound name: {name}"
            )));
        }
        self.calls
            .run(move |shared| shared.play_theme(name, false))
            .await
    }

    async fn play_if_quiet(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        name: String,
    ) -> fdo::Result<()> {
        caller::require_unsandboxed(connection, &header).await?;
        if !sounds::is_valid_name(&name) {
            return Err(fdo::Error::InvalidArgs(format!(
                "invalid sound name: {name}"
            )));
        }
        self.calls
            .run(move |shared| shared.play_theme(name, true))
            .await
    }

    async fn play_key(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        name: String,
        volume: f64,
    ) -> fdo::Result<()> {
        caller::require_unsandboxed(connection, &header).await?;
        if !sounds::is_valid_name(&name) {
            return Err(fdo::Error::InvalidArgs(format!(
                "invalid sound name: {name}"
            )));
        }
        let volume = finite(volume)?;
        self.calls
            .run(move |shared| shared.play_key(name, volume))
            .await
    }

    async fn play_file(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        path: String,
    ) -> fdo::Result<()> {
        caller::require_unsandboxed(connection, &header).await?;
        self.calls
            .run(move |shared| shared.play_file(path.into()))
            .await
    }

    async fn test_channel(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        channel: String,
    ) -> fdo::Result<()> {
        caller::require_unsandboxed(connection, &header).await?;
        self.calls
            .run(move |shared| shared.test_channel(&channel))
            .await
    }

    /// `Levels` told to the caller until it asks no more or goes away.
    async fn watch_levels(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<()> {
        caller::require_unsandboxed(connection, &header).await?;
        let sender = sender(&header)?;
        self.calls
            .ask(move |shared, answer| answer.give(shared.watch_levels(sender)))
            .await?
    }

    async fn unwatch_levels(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<()> {
        caller::require_unsandboxed(connection, &header).await?;
        let sender = sender(&header)?;
        self.calls
            .run(move |shared| shared.unwatch_levels(&sender))
            .await
    }

    #[zbus(signal)]
    async fn levels(emitter: &SignalEmitter<'_>, output: f64, input: f64) -> zbus::Result<()>;

    #[zbus(property)]
    fn available(&self) -> fdo::Result<bool> {
        self.get("Available")
    }

    #[zbus(property)]
    fn active(&self) -> fdo::Result<bool> {
        self.get("Active")
    }

    #[zbus(property)]
    fn volume(&self) -> fdo::Result<f64> {
        self.get("Volume")
    }

    #[zbus(property)]
    fn muted(&self) -> fdo::Result<bool> {
        self.get("Muted")
    }

    #[zbus(property)]
    fn outputs(&self) -> fdo::Result<Vec<(String, String)>> {
        self.get("Outputs")
    }

    #[zbus(property)]
    fn default_output(&self) -> fdo::Result<String> {
        self.get("DefaultOutput")
    }

    #[zbus(property)]
    fn balance(&self) -> fdo::Result<f64> {
        self.get("Balance")
    }

    #[zbus(property)]
    fn channels(&self) -> fdo::Result<Vec<String>> {
        self.get("Channels")
    }

    #[zbus(property)]
    fn has_input(&self) -> fdo::Result<bool> {
        self.get("HasInput")
    }

    #[zbus(property)]
    fn input_muted(&self) -> fdo::Result<bool> {
        self.get("InputMuted")
    }

    #[zbus(property)]
    fn inputs(&self) -> fdo::Result<Vec<(String, String)>> {
        self.get("Inputs")
    }

    #[zbus(property)]
    fn default_input(&self) -> fdo::Result<String> {
        self.get("DefaultInput")
    }

    #[zbus(property)]
    fn input_volume(&self) -> fdo::Result<f64> {
        self.get("InputVolume")
    }

    #[zbus(property)]
    fn streams(&self) -> fdo::Result<Vec<StreamValue>> {
        self.get("Streams")
    }

    #[zbus(property)]
    fn recording_streams(&self) -> fdo::Result<Vec<StreamValue>> {
        self.get("RecordingStreams")
    }

    #[zbus(property)]
    fn output_profiles(&self) -> fdo::Result<Vec<(i32, String)>> {
        self.get("OutputProfiles")
    }

    #[zbus(property)]
    fn output_profile(&self) -> fdo::Result<i32> {
        self.get("OutputProfile")
    }

    #[zbus(property)]
    fn input_profiles(&self) -> fdo::Result<Vec<(i32, String)>> {
        self.get("InputProfiles")
    }

    #[zbus(property)]
    fn input_profile(&self) -> fdo::Result<i32> {
        self.get("InputProfile")
    }

    #[zbus(property)]
    fn suppress_avrcp_play(&self) -> fdo::Result<bool> {
        self.get("SuppressAvrcpPlay")
    }
}

type StreamValue = (u32, String, String, String, f64, bool, String);

pub(super) struct PrivacyServed {
    told: Arc<Mutex<Watched>>,
}

impl PrivacyServed {
    pub(super) fn new(told: Arc<Mutex<Watched>>) -> Self {
        Self { told }
    }

    fn get<T>(&self, name: &str) -> fdo::Result<T>
    where
        T: TryFrom<Variant<'static>>,
        T::Error: Display,
    {
        let watched = self.told.lock().unwrap_or_else(PoisonError::into_inner);
        T::try_from(privacy_value_of(&watched, name))
            .map_err(|error| fdo::Error::Failed(error.to_string()))
    }
}

#[zbus::interface(name = "org.hexmoss.meridian.Privacy")]
impl PrivacyServed {
    #[zbus(property)]
    fn recording(&self) -> fdo::Result<Vec<String>> {
        self.get("Recording")
    }

    #[zbus(property)]
    fn filming(&self) -> fdo::Result<bool> {
        self.get("Filming")
    }

    #[zbus(property)]
    fn sharing_screen(&self) -> fdo::Result<bool> {
        self.get("SharingScreen")
    }
}

pub(super) fn value_of(state: &AudioState, name: &str) -> Variant<'static> {
    let sound = &state.sound;
    let named = |devices: &[crate::mixer::Output]| {
        devices
            .iter()
            .map(|device| (device.name.clone(), device.description.clone()))
            .collect::<Vec<_>>()
    };
    match name {
        "Available" => sound
            .default_output
            .as_deref()
            .is_some_and(|name| !crate::mixer::is_dummy_sink(Some(name)))
            .into(),
        "Active" => sound.active.into(),
        "Volume" => sound.volume.into(),
        "Muted" => sound.muted.into(),
        "Outputs" => named(&sound.outputs).into(),
        "DefaultOutput" => sound.default_output.clone().unwrap_or_default().into(),
        // Centered when there is no left and right to be between.
        "Balance" => sound.balance.unwrap_or(0.0).into(),
        "Channels" => sound.channels.clone().into(),
        "HasInput" => sound.input_muted.is_some().into(),
        "InputMuted" => sound.input_muted.unwrap_or(false).into(),
        "Inputs" => named(&sound.inputs).into(),
        "DefaultInput" => sound.default_input.clone().unwrap_or_default().into(),
        "InputVolume" => sound.input_volume.into(),
        "Streams" => streams_value(&sound.streams),
        "RecordingStreams" => streams_value(&sound.recording_streams),
        "OutputProfiles" => sound.output_profiles.choices.clone().into(),
        // -1 for none.
        "OutputProfile" => sound.output_profiles.current.unwrap_or(-1).into(),
        "InputProfiles" => sound.input_profiles.choices.clone().into(),
        "InputProfile" => sound.input_profiles.current.unwrap_or(-1).into(),
        "SuppressAvrcpPlay" => state.suppress_avrcp_play.into(),
        _ => unreachable!("only {INTERFACE}'s own properties are asked for, not {name}"),
    }
}

fn streams_value(streams: &[Stream]) -> Variant<'static> {
    streams
        .iter()
        .map(|stream| -> StreamValue {
            (
                stream.id,
                stream.app.clone(),
                stream.icon.clone(),
                stream.app_id.clone(),
                stream.volume,
                stream.muted,
                stream.target.clone(),
            )
        })
        .collect::<Vec<_>>()
        .into()
}

pub(super) fn privacy_value_of(watched: &Watched, name: &str) -> Variant<'static> {
    match name {
        "Recording" => watched.recording.clone().into(),
        "Filming" => watched.filming.into(),
        "SharingScreen" => watched.sharing_screen.into(),
        _ => unreachable!("only {PRIVACY}'s own properties are asked for, not {name}"),
    }
}
