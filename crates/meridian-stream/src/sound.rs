//! All the PC's sound, played on the client: a sink of the stream's own made the
//! default while the stream lasts, for what plays to move to it and its speakers
//! to go quiet, encoded a short packet at a time. Its volume is the client's,
//! told both ways and applied there alone.

#![expect(
    unsafe_code,
    reason = "a stream's properties are set through libpipewire"
)]

use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    fs,
    io::{self, Cursor, Read as _, Write as _},
    net::{SocketAddr, UdpSocket},
    os::fd::OwnedFd,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc::Sender,
    },
    thread::{self, Thread},
    time::Duration,
};

use pipewire::{
    context::ContextRc,
    core::CoreRc,
    keys,
    main_loop::MainLoopRc,
    metadata::{Metadata, MetadataListener},
    properties::properties,
    registry::RegistryRc,
    spa::{
        param::ParamType,
        pod::{
            Object, Pod, Property, PropertyFlags, Value, ValueArray, deserialize::PodDeserializer,
            serialize::PodSerializer,
        },
        sys as spa_sys,
        utils::Direction,
    },
    stream::{Stream, StreamFlags, StreamListener, StreamRc},
    types::ObjectType,
};

use crate::{
    net::{
        Carries,
        playout::{CHANNELS, Playout, RATE},
        secure::Channel,
        wire::{AUDIO, Level, Reader},
    },
    serve::send_sealed,
};

/// 5 ms, the shortest Opus has that sounds as it should at this rate.
const PACKET: usize = 240;
const GRAPH_CYCLE: usize = 256;
/// Samples kept for an encoder running late; sound older than a quarter of a
/// second is of no use to anyone listening.
const MAX_HELD: usize = RATE * CHANNELS / 4;
const BITRATE: i32 = 160_000;
const SINK: &str = "meridian-stream";
const CONFIGURED_SINK: &str = "default.configured.audio.sink";
const MAX_ENCODED: usize = 600;
/// A frame of samples, in bytes.
const STRIDE: i32 = 8;
/// Packets made up for when none came, before what comes after is simply next.
const MAX_MADE_UP: u32 = 4;
/// Upper bound on saved default sink JSON metadata on disk.
const MAX_DEFAULT_SINK_BYTES: usize = 4096;

#[derive(Debug, thiserror::Error)]
pub enum SoundError {
    #[error("cannot reach PipeWire: {0}")]
    PipeWire(#[from] pipewire::Error),
    #[error(transparent)]
    Sync(#[from] meridian_pipewire::PipeWireError),
    #[error("cannot use Opus: {0}")]
    Opus(#[from] opus::Error),
    #[error("{0}")]
    Thread(#[from] std::io::Error),
}

const SYNC_TIMEOUT: Duration = Duration::from_secs(2);

fn format() -> Vec<u8> {
    meridian_pipewire::f32_format(
        RATE as u32,
        &[spa_sys::SPA_AUDIO_CHANNEL_FL, spa_sys::SPA_AUDIO_CHANNEL_FR],
    )
}

fn kept_default() -> Option<PathBuf> {
    Some(meridian_dirs::runtime_dir()?.join("meridian-stream-default-sink"))
}

fn write_default_sink(path: &Path, value: &str) -> io::Result<()> {
    use rustix::fs::{Mode, OFlags};

    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no parent directory"))?;
    let mut nonce = [0u8; 8];
    getrandom::fill(&mut nonce).map_err(|err| io::Error::other(err.to_string()))?;
    let temp = parent.join(format!(
        ".meridian-stream-default-sink.{:016x}.tmp",
        u64::from_ne_bytes(nonce)
    ));
    let fd = rustix::fs::open(
        &temp,
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC,
        Mode::RUSR | Mode::WUSR,
    )?;
    let mut file = fs::File::from(fd);
    let result = file
        .write_all(value.as_bytes())
        .and_then(|()| file.sync_all())
        .and_then(|()| fs::rename(&temp, path));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

fn read_default_sink(path: &Path) -> Option<String> {
    use rustix::fs::{Mode, OFlags};

    let fd = rustix::fs::open(
        path,
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        Mode::empty(),
    )
    .ok()?;
    let file = fs::File::from(fd);
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_DEFAULT_SINK_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > MAX_DEFAULT_SINK_BYTES {
        return None;
    }
    String::from_utf8(bytes).ok()
}

/// A packet of sound on its way, with the one before for a loss to be made up
/// from: losses on a home network mostly come one at a time.
pub fn datagram(number: u32, last: &[u8], packet: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(1 + 4 + 2 + last.len() + packet.len());
    out.push(AUDIO);
    out.extend_from_slice(&number.to_le_bytes());
    out.extend_from_slice(&(last.len() as u16).to_le_bytes());
    out.extend_from_slice(last);
    out.extend_from_slice(packet);
    out
}

fn read_datagram(plain: &[u8]) -> Option<(u32, &[u8], &[u8])> {
    let mut reader = Reader(plain);
    if reader.u8()? != AUDIO {
        return None;
    }
    let number = reader.u32()?;
    let last = usize::from(reader.u16()?);
    if reader.0.len() < last {
        return None;
    }
    let (before, packet) = reader.0.split_at(last);
    Some((number, before, packet))
}

/// Who the sound goes to.
#[derive(Clone)]
pub struct Listener {
    pub socket: Arc<UdpSocket>,
    pub address: SocketAddr,
    pub channel: Arc<Channel>,
    /// Set while the client does not show the stream, and hears nothing of it.
    pub away: Arc<AtomicBool>,
}

/// Stops taking the PC's sound and puts its default back, when dropped.
pub struct Sink {
    told: pipewire::channel::Sender<ToSink>,
    thread: Option<thread::JoinHandle<()>>,
}

enum ToSink {
    Level(Level),
    Stop,
}

impl Drop for Sink {
    fn drop(&mut self) {
        let _ = self.told.send(ToSink::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Sink {
    /// Makes the sink and starts sending what it is given.
    ///
    /// # Errors
    /// When the thread cannot be started.
    /// Its volume as set at the PC goes to `levels`, waking `wake`.
    pub fn start(
        listener: Listener,
        levels: Sender<Level>,
        wake: OwnedFd,
    ) -> Result<Self, SoundError> {
        let (told, telling) = pipewire::channel::channel();
        let thread = thread::Builder::new()
            .name("sound".to_owned())
            .spawn(move || {
                let level = Rc::new(SinkLevel {
                    levels,
                    wake,
                    known: Cell::new(None),
                });
                if let Err(error) = run_sink(&listener, telling, level) {
                    tracing::warn!("the PC's sound stays on the PC: {error}");
                }
            })?;
        Ok(Self {
            told,
            thread: Some(thread),
        })
    }

    /// The client's volume was set there.
    pub fn set_level(&self, level: Level) {
        let _ = self.told.send(ToSink::Level(level));
    }
}

/// The sink's volume, which is the client's: reported here for the PC's controls
/// to show and set, and applied by the client alone, so it is not applied twice.
struct SinkLevel {
    levels: Sender<Level>,
    wake: OwnedFd,
    known: Cell<Option<Level>>,
}

impl SinkLevel {
    fn props_changed(&self, stream: &Stream, param: &Pod) {
        // A client that never tells its volume does not follow the PC's either,
        // which the sink then applies as any other.
        let (Some(reported), Some(known)) = (reported(param), self.known.get()) else {
            return;
        };
        set_props(stream, &reported.props);
        let level = Level {
            volume: reported.volume.unwrap_or(known.volume),
            muted: reported.muted.unwrap_or(known.muted),
        };
        if !same_level(known, level) {
            self.known.set(Some(level));
            if self.levels.send(level).is_ok() {
                let _ = rustix::io::write(&self.wake, &1_u64.to_ne_bytes());
            }
        }
    }

    fn set_by_client(&self, stream: &Stream, level: Level) {
        self.known.set(Some(level));
        let linear = level.volume.powi(3);
        set_props(
            stream,
            &props(vec![
                (
                    spa_sys::SPA_PROP_channelVolumes,
                    volumes(vec![linear; CHANNELS]),
                ),
                (spa_sys::SPA_PROP_mute, Value::Bool(level.muted)),
                (spa_sys::SPA_PROP_softVolumes, volumes(vec![1.0; CHANNELS])),
                (spa_sys::SPA_PROP_softMute, Value::Bool(false)),
            ]),
        );
    }
}

const SAME_VOLUME: f32 = 0.005;

fn same_level(one: Level, other: Level) -> bool {
    one.muted == other.muted && (one.volume - other.volume).abs() < SAME_VOLUME
}

fn volumes(linear: Vec<f32>) -> Value {
    Value::ValueArray(ValueArray::Float(linear))
}

fn props(properties: Vec<(u32, Value)>) -> Vec<u8> {
    let object = Value::Object(Object {
        type_: spa_sys::SPA_TYPE_OBJECT_Props,
        id: spa_sys::SPA_PARAM_Props,
        properties: properties
            .into_iter()
            .map(|(key, value)| Property {
                key,
                flags: PropertyFlags::empty(),
                value,
            })
            .collect(),
    });
    PodSerializer::serialize(Cursor::new(Vec::new()), &object)
        .map(|(bytes, _)| bytes.into_inner())
        .unwrap_or_default()
}

#[derive(Debug, PartialEq)]
struct Reported {
    props: Vec<u8>,
    volume: Option<f32>,
    muted: Option<bool>,
}

fn reported(param: &Pod) -> Option<Reported> {
    let Ok((_, Value::Object(object))) = PodDeserializer::deserialize_any_from(param.as_bytes())
    else {
        return None;
    };
    if object.type_ != spa_sys::SPA_TYPE_OBJECT_Props {
        return None;
    }
    let mut linear: Option<Vec<f32>> = None;
    let mut muted = None;
    let mut kept = Vec::new();
    for property in object.properties {
        match (property.key, &property.value) {
            (spa_sys::SPA_PROP_channelVolumes, Value::ValueArray(ValueArray::Float(channels))) => {
                linear = Some(channels.clone());
            }
            (spa_sys::SPA_PROP_mute, Value::Bool(mute)) => muted = Some(*mute),
            (spa_sys::SPA_PROP_softVolumes | spa_sys::SPA_PROP_softMute, _) => continue,
            _ => {}
        }
        kept.push((property.key, property.value));
    }
    let linear = linear.filter(|channels| !channels.is_empty());
    if linear.is_none() && muted.is_none() {
        return None;
    }
    let channels = linear.as_ref().map_or(CHANNELS, Vec::len);
    kept.push((spa_sys::SPA_PROP_softVolumes, volumes(vec![1.0; channels])));
    kept.push((spa_sys::SPA_PROP_softMute, Value::Bool(false)));
    let volume = linear.map(|channels| {
        let count = channels.len() as f32;
        (channels.iter().sum::<f32>() / count).max(0.0).cbrt()
    });
    Some(Reported {
        props: props(kept),
        volume,
        muted,
    })
}

fn set_props(stream: &Stream, props: &[u8]) {
    let Some(pod) = Pod::from_bytes(props) else {
        return;
    };
    // SAFETY: both pointers are valid for the call, which copies the pod.
    unsafe {
        pipewire::sys::pw_stream_set_param(
            stream.as_raw_ptr(),
            ParamType::Props.as_raw(),
            pod.as_raw_ptr(),
        );
    }
}

/// What the graph's thread leaves for the encoder, so that the graph never waits
/// on the encoder or on a socket full of pictures.
struct Heard {
    samples: Mutex<VecDeque<f32>>,
    over: AtomicBool,
}

struct Encoding {
    listener: Listener,
    encoder: opus::Encoder,
    waiting: Vec<f32>,
    number: u32,
    last: Vec<u8>,
    scratch: Vec<u8>,
}

impl Encoding {
    fn run(mut self, heard: &Heard) {
        while !heard.over.load(Ordering::Acquire) {
            thread::park();
            self.waiting.extend(
                heard
                    .samples
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .drain(..),
            );
            self.send_whole_packets();
        }
    }

    fn send_whole_packets(&mut self) {
        let whole = PACKET * CHANNELS;
        let mut used = 0;
        while self.waiting.len() - used >= whole {
            if self.listener.away.load(Ordering::Relaxed) {
                used += whole;
                continue;
            }
            let mut packet = vec![0; MAX_ENCODED];
            match self
                .encoder
                .encode_float(&self.waiting[used..used + whole], &mut packet)
            {
                Ok(length) => {
                    packet.truncate(length);
                    let plain = datagram(self.number, &self.last, &packet);
                    if let Err(error) = send_sealed(
                        &self.listener.socket,
                        self.listener.address,
                        &self.listener.channel,
                        &plain,
                        &mut self.scratch,
                        Carries::Urgent,
                    ) {
                        tracing::debug!("cannot send sound: {error}");
                    }
                    self.number = self.number.wrapping_add(1);
                    self.last = packet;
                }
                Err(error) => tracing::warn!("cannot encode sound: {error}"),
            }
            used += whole;
        }
        self.waiting.drain(..used);
    }
}

#[derive(Default)]
struct Defaults {
    metadata: Option<(Metadata, MetadataListener)>,
    was: Option<String>,
    ours: bool,
}

impl Defaults {
    fn heard(&mut self, value: Option<&str>) {
        let Some(value) = value else {
            return;
        };
        if value.contains(SINK) {
            self.ours = true;
        } else {
            self.was = Some(value.to_owned());
        }
    }

    fn take(&mut self) {
        if !self.ours {
            if let (Some(path), Some(was)) = (kept_default(), &self.was)
                && let Err(error) = write_default_sink(&path, was)
            {
                tracing::warn!(
                    "cannot keep the default sink in {}: {error}",
                    path.display()
                );
            }
        } else if self.was.is_none() {
            self.was = kept_default().and_then(|path| read_default_sink(&path));
        }
        if let Some((metadata, _)) = &self.metadata {
            let value = format!("{{\"name\":\"{SINK}\"}}");
            metadata.set_property(0, CONFIGURED_SINK, Some("Spa:String:JSON"), Some(&value));
        }
    }

    fn give_back(&self) {
        if let Some((metadata, _)) = &self.metadata {
            match &self.was {
                Some(was) => {
                    metadata.set_property(0, CONFIGURED_SINK, Some("Spa:String:JSON"), Some(was));
                }
                None => metadata.set_property(0, CONFIGURED_SINK, None, None),
            }
        }
        if let Some(path) = kept_default() {
            let _ = fs::remove_file(path);
        }
    }
}

fn run_sink(
    listener: &Listener,
    telling: pipewire::channel::Receiver<ToSink>,
    level: Rc<SinkLevel>,
) -> Result<(), SoundError> {
    pipewire::init();
    let main_loop = MainLoopRc::new(None)?;
    let context = ContextRc::new(&main_loop, None)?;
    let core = context.connect_rc(None)?;
    let _core_listener = quit_on_core_error(&main_loop, &core);
    let registry = core.get_registry_rc()?;
    let defaults = Rc::new(RefCell::new(Defaults::default()));
    let _registry_listener = {
        let bound = registry.clone();
        let defaults = Rc::clone(&defaults);
        registry
            .add_listener_local()
            .global(move |global| {
                let named_default = global
                    .props
                    .as_ref()
                    .and_then(|props| props.get("metadata.name"))
                    == Some("default");
                if global.type_ == ObjectType::Metadata && named_default {
                    adopt_metadata(&bound, global, &defaults);
                }
            })
            .register()
    };
    meridian_pipewire::round_trip(&main_loop, &core, SYNC_TIMEOUT)?;
    // A second time, for what the metadata told when it was bound.
    meridian_pipewire::round_trip(&main_loop, &core, SYNC_TIMEOUT)?;

    let mut encoder = opus::Encoder::new(
        RATE as u32,
        opus::Channels::Stereo,
        opus::Application::LowDelay,
    )?;
    encoder.set_bitrate(opus::Bitrate::Bits(BITRATE))?;
    let heard = Arc::new(Heard {
        samples: Mutex::new(VecDeque::with_capacity(MAX_HELD)),
        over: AtomicBool::new(false),
    });
    let encoding = Encoding {
        listener: listener.clone(),
        encoder,
        waiting: Vec::new(),
        number: 0,
        last: Vec::new(),
        scratch: Vec::new(),
    };
    let (encoder, (stream, stream_listener)) =
        start_sink_pipeline(encoding, Arc::clone(&heard), |heard, encoder_thread| {
            let attached = sink_stream(&core, heard, encoder_thread, Rc::clone(&level))?;
            meridian_pipewire::round_trip(&main_loop, &core, SYNC_TIMEOUT)?;
            Ok(attached)
        })?;
    defaults.borrow_mut().take();

    let (quitting, stream_told) = (main_loop.clone(), stream.clone());
    let _telling = telling.attach(main_loop.loop_(), move |told| match told {
        ToSink::Level(told) => level.set_by_client(&stream_told, told),
        ToSink::Stop => quitting.quit(),
    });
    main_loop.run();

    defaults.borrow().give_back();
    drop(stream_listener);
    drop(stream);
    drop(encoder);
    let _ = meridian_pipewire::round_trip(&main_loop, &core, SYNC_TIMEOUT);
    Ok(())
}

struct EncoderWorker {
    heard: Arc<Heard>,
    thread: Option<thread::JoinHandle<()>>,
}

impl EncoderWorker {
    fn spawn(encoding: Encoding, heard: Arc<Heard>) -> Result<Self, std::io::Error> {
        let worker_heard = Arc::clone(&heard);
        let thread = thread::Builder::new()
            .name("sound encoder".to_owned())
            .spawn(move || encoding.run(&worker_heard))?;
        Ok(Self {
            heard,
            thread: Some(thread),
        })
    }

    fn thread(&self) -> Thread {
        self.thread
            .as_ref()
            .expect("encoder thread stays present until drop")
            .thread()
            .clone()
    }
}

impl Drop for EncoderWorker {
    fn drop(&mut self) {
        self.heard.over.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            thread.thread().unpark();
            let _ = thread.join();
        }
    }
}

fn start_sink_pipeline<T>(
    encoding: Encoding,
    heard: Arc<Heard>,
    attach: impl FnOnce(Arc<Heard>, Thread) -> Result<T, SoundError>,
) -> Result<(EncoderWorker, T), SoundError> {
    let encoder = EncoderWorker::spawn(encoding, Arc::clone(&heard))?;
    let attached = attach(heard, encoder.thread())?;
    Ok((encoder, attached))
}

fn adopt_metadata(
    registry: &RegistryRc,
    global: &pipewire::registry::GlobalObject<&pipewire::spa::utils::dict::DictRef>,
    defaults: &Rc<RefCell<Defaults>>,
) {
    let Ok(metadata) = registry.bind::<Metadata, _>(global) else {
        return;
    };
    let told = Rc::clone(defaults);
    let listener = metadata
        .add_listener_local()
        .property(move |_subject, key, _kind, value| {
            if key == Some(CONFIGURED_SINK) {
                told.borrow_mut().heard(value);
            }
            0
        })
        .register();
    defaults.borrow_mut().metadata = Some((metadata, listener));
}

fn quit_on_core_error(main_loop: &MainLoopRc, core: &CoreRc) -> pipewire::core::Listener {
    let quitting = main_loop.clone();
    core.add_listener_local()
        .error(move |id, _, _, message| {
            tracing::warn!("PipeWire says: {message}");
            if id == pipewire::core::PW_ID_CORE {
                quitting.quit();
            }
        })
        .register()
}
fn pcm_chunk(bytes: &[u8], offset: u32, size: u32) -> &[u8] {
    let start = (offset as usize).min(bytes.len());
    &bytes[start..start.saturating_add(size as usize).min(bytes.len())]
}

fn push_stereo_held(held: &mut VecDeque<f32>, bytes: &[u8]) {
    let samples = bytes.as_chunks::<{ size_of::<f32>() }>().0;
    for pair in samples.as_chunks::<CHANNELS>().0 {
        while held.len() + CHANNELS > MAX_HELD {
            held.pop_front();
            held.pop_front();
        }
        held.push_back(f32::from_le_bytes(pair[0]));
        held.push_back(f32::from_le_bytes(pair[1]));
    }
}

fn sink_stream(
    core: &CoreRc,
    heard: Arc<Heard>,
    encoder: Thread,
    level: Rc<SinkLevel>,
) -> Result<(StreamRc, StreamListener<()>), pipewire::Error> {
    let latency = format!("{GRAPH_CYCLE}/{RATE}");
    let stream = StreamRc::new(
        core.clone(),
        SINK,
        properties! {
            *keys::MEDIA_TYPE => "Audio",
            *keys::MEDIA_CATEGORY => "Capture",
            *keys::MEDIA_CLASS => "Audio/Sink",
            *keys::NODE_NAME => SINK,
            *keys::NODE_DESCRIPTION => "The device showing this PC",
            *keys::APP_NAME => "Meridian",
            *keys::NODE_LATENCY => latency.as_str(),
            "node.want-driver" => "true",
        },
    )?;
    let listener = stream
        .add_local_listener()
        .param_changed(move |stream, (), id, param| {
            if id == ParamType::Props.as_raw()
                && let Some(param) = param
            {
                level.props_changed(stream, param);
            }
        })
        .process(move |stream, ()| {
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let Some(data) = buffer.datas_mut().first_mut() else {
                return;
            };
            let offset = data.chunk().offset();
            let size = data.chunk().size();
            let Some(bytes) = data.data() else {
                return;
            };
            let chunk = pcm_chunk(bytes, offset, size);
            if let Ok(mut held) = heard.samples.try_lock() {
                push_stereo_held(&mut held, chunk);
                drop(held);
                encoder.unpark();
            }
        })
        .register()?;
    let format = format();
    let format = Pod::from_bytes(&format).ok_or(pipewire::Error::CreationFailed)?;
    stream.connect(
        Direction::Input,
        None,
        StreamFlags::MAP_BUFFERS | StreamFlags::RT_PROCESS,
        &mut [format],
    )?;
    Ok((stream, listener))
}

/// What the client does with the PC's sound as it arrives.
pub struct Speakers {
    decoder: opus::Decoder,
    playout: Arc<Mutex<Playout>>,
    next: Option<u32>,
    told: pipewire::channel::Sender<ToSpeakers>,
    resting: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

enum ToSpeakers {
    Wake,
    Stop,
}

impl Drop for Speakers {
    fn drop(&mut self) {
        let _ = self.told.send(ToSpeakers::Stop);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Speakers {
    /// Starts playing what it is given.
    ///
    /// # Errors
    /// When Opus or the thread cannot be started.
    pub fn start() -> Result<Self, SoundError> {
        let decoder = opus::Decoder::new(RATE as u32, opus::Channels::Stereo)?;
        let playout = Arc::new(Mutex::new(Playout::default()));
        let resting = Arc::new(AtomicBool::new(false));
        let (told, telling) = pipewire::channel::channel();
        let (played, rests) = (Arc::clone(&playout), Arc::clone(&resting));
        let thread = thread::Builder::new()
            .name("speakers".to_owned())
            .spawn(move || {
                if let Err(error) = run_speakers(played, rests, telling) {
                    tracing::warn!("the PC's sound does not play here: {error}");
                }
            })?;
        Ok(Self {
            decoder,
            playout,
            next: None,
            told,
            resting,
            thread: Some(thread),
        })
    }

    fn play(&mut self, packet: &[u8]) {
        let mut samples = [0.0; PACKET * CHANNELS];
        match self.decoder.decode_float(packet, &mut samples, false) {
            Ok(frames) => self
                .playout
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(&samples[..frames * CHANNELS]),
            Err(error) => tracing::debug!("cannot decode sound: {error}"),
        }
    }

    /// Takes in a datagram of sound.
    pub fn heard(&mut self, plain: &[u8]) {
        let Some((number, before, packet)) = read_datagram(plain) else {
            return;
        };
        let next = self.next.unwrap_or(number);
        let diff = number.wrapping_sub(next).cast_signed();
        if diff < 0 {
            return;
        }
        let missed = diff.cast_unsigned();
        if missed > 0 {
            tracing::debug!(
                missed,
                recoverable = !before.is_empty(),
                "sound was lost on the way"
            );
        }
        if missed == 1 && !before.is_empty() {
            self.play(before);
        } else {
            for _ in 0..missed.min(MAX_MADE_UP) {
                // Told of nothing, it makes up what would most likely have been.
                self.play(&[]);
            }
        }
        self.play(packet);
        self.next = Some(number.wrapping_add(1));
        if self.resting.swap(false, Ordering::AcqRel) {
            let _ = self.told.send(ToSpeakers::Wake);
        }
    }
}

fn run_speakers(
    playout: Arc<Mutex<Playout>>,
    resting: Arc<AtomicBool>,
    telling: pipewire::channel::Receiver<ToSpeakers>,
) -> Result<(), SoundError> {
    pipewire::init();
    let main_loop = MainLoopRc::new(None)?;
    let context = ContextRc::new(&main_loop, None)?;
    let core = context.connect_rc(None)?;
    let _core_listener = quit_on_core_error(&main_loop, &core);
    let latency = format!("{GRAPH_CYCLE}/{RATE}");
    let stream = StreamRc::new(
        core.clone(),
        "meridian-stream",
        properties! {
            *keys::MEDIA_TYPE => "Audio",
            *keys::MEDIA_CATEGORY => "Playback",
            *keys::MEDIA_ROLE => "Game",
            *keys::MEDIA_NAME => "The PC's sound",
            *keys::APP_NAME => "Meridian",
            *keys::NODE_NAME => "meridian-stream",
            *keys::NODE_LATENCY => latency.as_str(),
        },
    )?;
    // This runs on the graph's real-time thread, where a late answer is a gap
    // heard as a click: reuses a single preallocated buffer.
    let mut samples = vec![0.0f32; PACKET * 8 * CHANNELS];
    let pulled = Arc::clone(&playout);
    let mut draining = false;
    let _listener = stream
        .add_local_listener()
        .process(move |stream, ()| {
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let stride = STRIDE.cast_unsigned() as usize;
            let frames_wanted = match buffer.requested() {
                0 => PACKET,
                requested => usize::try_from(requested).unwrap_or(PACKET),
            };
            let Some(data) = buffer.datas_mut().first_mut() else {
                return;
            };
            let Some(bytes) = data.data() else {
                return;
            };
            // As much as this round of the graph wants: more would sit in the
            // stream ahead of it, and run out what is kept for the network.
            let frames = (bytes.len() / stride).min(frames_wanted).min(PACKET * 8);
            let samples = &mut samples[..frames * CHANNELS];
            let rests = if let Ok(mut playout) = pulled.try_lock() {
                playout.pull(samples);
                playout.rests()
            } else {
                samples.fill(0.0);
                false
            };
            // Fed silence, the stream keeps the graph waking every cycle for
            // nothing; drained, it goes inactive until sound comes again.
            if rests && !draining {
                let _ = stream.flush(true);
            }
            draining = rests;
            for (bytes, sample) in bytes
                .as_chunks_mut::<{ size_of::<f32>() }>()
                .0
                .iter_mut()
                .zip(samples.iter())
            {
                bytes.copy_from_slice(&sample.to_le_bytes());
            }
            let chunk = data.chunk_mut();
            *chunk.offset_mut() = 0;
            *chunk.stride_mut() = STRIDE;
            *chunk.size_mut() = (frames * stride) as u32;
        })
        .drained(move |stream, ()| {
            resting.store(true, Ordering::Release);
            let rests = playout
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .rests();
            if !rests {
                // Sound arrived while draining; stay active instead of
                // dropping buffered audio or pausing.
                resting.store(false, Ordering::Release);
            } else if let Err(error) = stream.set_active(false) {
                tracing::debug!("the speakers cannot rest: {error}");
            }
        })
        .register()?;
    let format = format();
    let format = Pod::from_bytes(&format).ok_or(pipewire::Error::CreationFailed)?;
    stream.connect(
        Direction::Output,
        None,
        StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS | StreamFlags::RT_PROCESS,
        &mut [format],
    )?;
    let quitting = main_loop.clone();
    let woken = stream.clone();
    let _telling = telling.attach(main_loop.loop_(), move |told| match told {
        ToSpeakers::Wake => {
            if let Err(error) = woken.set_active(true) {
                tracing::debug!("the speakers cannot wake: {error}");
            }
        }
        ToSpeakers::Stop => quitting.quit(),
    });
    main_loop.run();
    Ok(())
}

#[cfg(test)]
mod tests;
