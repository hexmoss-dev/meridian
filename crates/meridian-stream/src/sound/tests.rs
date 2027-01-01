use super::*;

#[test]
fn a_packet_comes_back_as_it_went_with_the_one_before() {
    let plain = datagram(7, &[1, 2], &[3, 4, 5]);
    assert_eq!(
        read_datagram(&plain),
        Some((7, &[1, 2][..], &[3, 4, 5][..]))
    );
    assert_eq!(read_datagram(&plain[..6]), None);
    let cut = datagram(7, &[1, 2, 3], &[]);
    assert_eq!(read_datagram(&cut[..cut.len() - 1]), None);
}

fn reported_by(properties: Vec<(u32, Value)>) -> Option<Reported> {
    let bytes = props(properties);
    reported(Pod::from_bytes(&bytes).expect("a pod"))
}

fn set(reported: &Reported) -> Vec<(u32, Value)> {
    let Ok((_, Value::Object(object))) = PodDeserializer::deserialize_any_from(&reported.props)
    else {
        panic!("the properties are an object");
    };
    object
        .properties
        .into_iter()
        .map(|property| (property.key, property.value))
        .collect()
}

#[test]
fn the_pcs_volume_is_reported_and_none_of_it_applied() {
    let reported = reported_by(vec![
        (
            spa_sys::SPA_PROP_channelVolumes,
            volumes(vec![0.125, 0.125]),
        ),
        (spa_sys::SPA_PROP_mute, Value::Bool(true)),
        (spa_sys::SPA_PROP_softVolumes, volumes(vec![0.125, 0.125])),
        (spa_sys::SPA_PROP_softMute, Value::Bool(true)),
    ])
    .expect("a volume");
    assert_eq!(reported.volume, Some(0.5));
    assert_eq!(reported.muted, Some(true));
    assert_eq!(
        set(&reported),
        vec![
            (
                spa_sys::SPA_PROP_channelVolumes,
                volumes(vec![0.125, 0.125])
            ),
            (spa_sys::SPA_PROP_mute, Value::Bool(true)),
            (spa_sys::SPA_PROP_softVolumes, volumes(vec![1.0, 1.0])),
            (spa_sys::SPA_PROP_softMute, Value::Bool(false)),
        ]
    );
}

#[test]
fn muting_alone_says_nothing_of_the_volume() {
    let reported = reported_by(vec![(spa_sys::SPA_PROP_mute, Value::Bool(true))]).expect("a mute");
    assert_eq!(reported.volume, None);
    assert_eq!(reported.muted, Some(true));
}

#[test]
fn properties_other_than_the_volume_report_none() {
    assert_eq!(
        reported_by(vec![(spa_sys::SPA_PROP_volume, Value::Float(0.5))]),
        None
    );
}

fn test_encoding() -> Encoding {
    use crate::net::secure::{SESSION, handshake, new_key};

    let key_a = new_key().expect("initiator key");
    let key_b = new_key().expect("responder key");
    let mut init = handshake(SESSION, &key_a, None, true).expect("initiator handshake");
    let mut resp = handshake(SESSION, &key_b, None, false).expect("responder handshake");
    let (mut msg, mut buf) = (vec![0u8; 1024], vec![0u8; 1024]);
    let n = init.write_message(&[], &mut msg).expect("msg 1");
    resp.read_message(&msg[..n], &mut buf).expect("read 1");
    let n = resp.write_message(&[], &mut msg).expect("msg 2");
    init.read_message(&msg[..n], &mut buf).expect("read 2");
    let n = init.write_message(&[], &mut msg).expect("msg 3");
    resp.read_message(&msg[..n], &mut buf).expect("read 3");
    let channel = Arc::new(Channel::new(init).expect("channel"));
    let socket = Arc::new(UdpSocket::bind("127.0.0.1:0").expect("udp socket"));
    let address = socket.local_addr().expect("local addr");
    let encoder = opus::Encoder::new(
        RATE as u32,
        opus::Channels::Stereo,
        opus::Application::LowDelay,
    )
    .expect("opus encoder");
    Encoding {
        listener: Listener {
            socket,
            address,
            channel,
            away: Arc::new(AtomicBool::new(true)),
        },
        encoder,
        waiting: Vec::new(),
        number: 0,
        last: Vec::new(),
        scratch: Vec::new(),
    }
}

#[test]
fn encoder_thread_stops_when_sink_startup_fails() {
    let heard = Arc::new(Heard {
        samples: Mutex::new(VecDeque::with_capacity(MAX_HELD)),
        over: AtomicBool::new(false),
    });
    let mut captured = None;
    let outcome = start_sink_pipeline(test_encoding(), Arc::clone(&heard), |_heard, thread| {
        captured = Some(thread);
        Err::<(), _>(SoundError::PipeWire(pipewire::Error::CreationFailed))
    });
    assert!(outcome.is_err());
    let leaked = Arc::strong_count(&heard) > 1;
    if leaked {
        heard.over.store(true, Ordering::Release);
        if let Some(thread) = captured {
            thread.unpark();
        }
    }
    assert!(
        !leaked,
        "sound encoder thread remained alive after sink startup failed"
    );

    let (worker, ()) = start_sink_pipeline(
        test_encoding(),
        Arc::clone(&heard),
        |_heard, _thread| Ok(()),
    )
    .expect("pipeline starts");
    drop(worker);
    assert_eq!(Arc::strong_count(&heard), 1);
}

#[test]
fn pcm_chunk_slices_from_offset_and_clamps_to_buffer() {
    let bytes: [u8; 16] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
    assert_eq!(pcm_chunk(&bytes, 8, 4), &[8, 9, 10, 11]);
    assert_eq!(pcm_chunk(&bytes, 12, 64), &[12, 13, 14, 15]);
    assert_eq!(pcm_chunk(&bytes, 64, 8), [] as [u8; 0]);
    assert_eq!(pcm_chunk(&bytes, u32::MAX, 16), [] as [u8; 0]);
}

#[test]
fn speakers_heard_wraps_past_u32_max_without_panicking() {
    let decoder = opus::Decoder::new(RATE as u32, opus::Channels::Stereo).expect("opus decoder");
    let playout = Arc::new(Mutex::new(Playout::default()));
    let resting = Arc::new(AtomicBool::new(false));
    let (told, _telling) = pipewire::channel::channel();
    let mut speakers = Speakers {
        decoder,
        playout,
        next: None,
        told,
        resting,
        thread: None,
    };
    speakers.heard(&datagram(u32::MAX, &[], &[]));
    assert_eq!(speakers.next, Some(0));
    speakers.heard(&datagram(0, &[], &[]));
    assert_eq!(speakers.next, Some(1));
}

#[test]
fn push_stereo_held_keeps_lr_parity_across_odd_chunks_and_overflow() {
    let mut held = VecDeque::with_capacity(MAX_HELD);
    let mut fill_bytes = Vec::with_capacity((MAX_HELD + 3) * size_of::<f32>());
    for frame in 0..(MAX_HELD / CHANNELS) {
        let left = frame as f32;
        let right = -(frame as f32) - 1.0;
        fill_bytes.extend_from_slice(&left.to_le_bytes());
        fill_bytes.extend_from_slice(&right.to_le_bytes());
    }
    // Add one extra complete stereo pair plus a trailing odd sample that must be dropped.
    fill_bytes.extend_from_slice(&999.0f32.to_le_bytes());
    fill_bytes.extend_from_slice(&(-999.0f32).to_le_bytes());
    fill_bytes.extend_from_slice(&12345.0f32.to_le_bytes());

    push_stereo_held(&mut held, &fill_bytes);
    assert_eq!(held.len(), MAX_HELD);
    assert_eq!(held.len() % CHANNELS, 0);
    assert_eq!(held[0], 1.0, "oldest stereo pair must drop together");
    assert_eq!(held[1], -2.0, "right channel stays aligned");
    assert_eq!(held[held.len() - 2], 999.0);
    assert_eq!(held[held.len() - 1], -999.0);
}

#[test]
fn default_sink_io_is_atomic_bounded_and_rejects_non_regular_files() {
    let dir = tempfile::tempdir().expect("tempdir");
    let sink_file = dir.path().join("default-sink");
    meridian_files::write_whole(
        &sink_file,
        b"{\"name\":\"alsa\"}",
        meridian_files::WriteOptions::PRIVATE_SYNCED,
    )
    .expect("atomic write");
    assert_eq!(
        read_default_sink(&sink_file).as_deref(),
        Some("{\"name\":\"alsa\"}")
    );

    let big = dir.path().join("oversized");
    fs::write(&big, "x".repeat(MAX_DEFAULT_SINK_BYTES + 1)).expect("write big");
    assert_eq!(read_default_sink(&big), None);

    let fifo = dir.path().join("fifo");
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::Mode::from_raw_mode(0o600),
    )
    .expect("fifo");
    assert_eq!(read_default_sink(&fifo), None);

    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&sink_file, &link).expect("symlink");
    assert_eq!(read_default_sink(&link), None);
}

#[test]
fn dropping_speakers_joins_worker_thread() {
    let speakers = Speakers::start().expect("speakers start");
    let playout = Arc::clone(&speakers.playout);
    drop(speakers);
    assert_eq!(
        Arc::strong_count(&playout),
        1,
        "speakers thread must exit before Speakers::drop returns"
    );
}
