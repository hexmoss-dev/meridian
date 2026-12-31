use std::sync::{Mutex, atomic::AtomicBool};

use meridian_media::decode::DecodeBuffers;

use super::*;

#[test]
fn coalesce_commands_drops_superseded_seeks_volumes_and_short_circuits_stop() {
    let mut queue = VecDeque::from([
        Command::Seek(Duration::from_secs(1), 1),
        Command::SetVolume(0.2),
        Command::SetMuted(true),
        Command::SetVolume(0.8),
        Command::Seek(Duration::from_secs(5), 2),
        Command::Seek(Duration::from_secs(9), 3),
    ]);
    let drained = coalesce_commands(&mut queue);
    assert_eq!(drained.len(), 3);
    assert!(matches!(drained[0], Command::SetMuted(true)));
    assert!(matches!(drained[1], Command::SetVolume(v) if (v - 0.8).abs() < 1e-6));
    assert!(matches!(drained[2], Command::Seek(d, 3) if d == Duration::from_secs(9)));

    let mut stopping = VecDeque::from([
        Command::Seek(Duration::from_secs(3), 4),
        Command::Stop,
        Command::Play,
    ]);
    let drained = coalesce_commands(&mut stopping);
    assert_eq!(drained.len(), 1);
    assert!(matches!(drained[0], Command::Stop));
}

#[test]
fn bgrx_to_rgba_preserves_channel_order_and_sets_opaque_alpha() {
    let mut bgrx = [0x10u8, 0x20, 0x30, 0x00, 0xaa, 0xbb, 0xcc, 0x05];
    bgrx_to_rgba_in_place(&mut bgrx);
    assert_eq!(bgrx, [0x30, 0x20, 0x10, 0xff, 0xcc, 0xbb, 0xaa, 0xff]);
}

struct ShmStubDecoder {
    buffers: Vec<meridian_media::decode::ShmBuffer>,
    returned: Vec<usize>,
}

impl Decoder for ShmStubDecoder {
    fn ready_on(&self) -> Option<std::os::fd::BorrowedFd<'_>> {
        None
    }
    fn ready_for(&self) -> PollFlags {
        PollFlags::empty()
    }
    fn feed(&mut self, _: u64, _: &[u8]) -> Result<Fed, DecodeError> {
        Ok(Fed::Accepted)
    }
    fn buffers(&self) -> DecodeBuffers<'_> {
        DecodeBuffers::Shm(&self.buffers)
    }
    fn take(&mut self) -> Result<Option<(usize, u64)>, DecodeError> {
        Ok(None)
    }
    fn give_back(&mut self, slot: usize) -> Result<(), DecodeError> {
        self.returned.push(slot);
        Ok(())
    }
}

#[test]
fn push_decoded_slot_recycles_shm_buffers_and_preserves_opaque_alpha() {
    use std::io::Write;

    let pixels = [
        0x10u8, 0x20, 0x30, 0xff, 0x40, 0x50, 0x60, 0xff, 0x70, 0x80, 0x90, 0xff, 0xa0, 0xb0, 0xc0,
        0xff,
    ];
    let fd = rustix::fs::memfd_create("shm-test", rustix::fs::MemfdFlags::CLOEXEC).expect("memfd");
    let mut file = File::from(fd);
    file.write_all(&pixels).expect("write shm pixels");
    let shm = meridian_media::decode::ShmBuffer {
        fd: file.into(),
        width: 2,
        height: 2,
        stride: 8,
    };
    let mut decoder = ShmStubDecoder {
        buffers: vec![shm],
        returned: Vec::new(),
    };
    let mut driver = crate::testing::AppDriver::new(|sender| {
        struct SinkApp(crate::image::FrameSink);
        impl crate::App for SinkApp {
            type Message = ();
            fn update(&mut self, (): ()) {}
            fn body(&self, _: &crate::Context) -> crate::Body<()> {
                crate::Body::page(crate::Page::new(crate::frame_sink(&self.0)))
            }
        }
        SinkApp(sender.frame_sink())
    });
    let pusher = driver.with(|app| app.0.pusher());
    let (release_tx, _release_rx) = mpsc::channel();
    let pool = PixelBufferPool::new();
    let mut dmabuf_slots = DmabufSlotCache::default();

    // Pushing two frames back-to-back supersedes the first and recycles its buffer immediately.
    push_decoded_slot(
        &mut decoder,
        0,
        1,
        &pusher,
        &release_tx,
        &pool,
        &mut dmabuf_slots,
    );
    assert_eq!(pool.len(), 0);
    push_decoded_slot(
        &mut decoder,
        0,
        1,
        &pusher,
        &release_tx,
        &pool,
        &mut dmabuf_slots,
    );
    let recycled_ptr = pool.inspect_buffers(|buffers| {
        assert_eq!(buffers.len(), 1);
        assert_eq!(buffers[0].as_slice(), &pixels);
        assert!(buffers[0].as_chunks::<4>().0.iter().all(|px| px[3] == 0xff));
        buffers[0].as_ptr()
    });

    // The next push reuses the pooled buffer allocation and supersedes the previous frame back into the pool.
    push_decoded_slot(
        &mut decoder,
        0,
        1,
        &pusher,
        &release_tx,
        &pool,
        &mut dmabuf_slots,
    );
    driver.run_until("shm frame delivered", |d| {
        d.with(|app| app.0.size()) == Some((2, 2))
    });

    pool.inspect_buffers(|buffers| {
        assert_eq!(buffers.len(), 2);
        assert!(
            buffers.iter().any(|buf| buf.as_ptr() == recycled_ptr),
            "delivered frame must return the reused buffer allocation to the pool"
        );
        assert!(buffers.iter().all(|buf| buf.as_slice() == pixels));
    });
    assert_eq!(decoder.returned, vec![0, 0, 0]);

    // Pool stays bounded at 3 even if more buffers are returned.
    for _ in 0..5 {
        pool.recycle(vec![0u8; 16]);
    }
    assert_eq!(pool.len(), 3);
}

#[test]
fn shared_state_tracks_volume_rate_error_and_scrub() {
    let notified = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&notified);
    let shared = SharedState::new(
        (640, 360),
        Duration::from_secs(5),
        Vec::new(),
        Vec::new(),
        Some(Box::new(move || flag.store(true, Ordering::Release))),
    );
    shared.playing.store(true, Ordering::Release);
    assert!((shared.set_volume(1.8) - 1.0).abs() < f32::EPSILON);
    assert!((shared.set_volume(f32::NAN) - 0.0).abs() < f32::EPSILON);
    assert!((shared.set_volume(0.4) - 0.4).abs() < f32::EPSILON);
    assert!((shared.set_rate(4.0) - 2.0).abs() < f32::EPSILON);
    assert!((shared.set_rate(0.1) - 0.5).abs() < f32::EPSILON);

    shared.set_error("decoder failed".to_owned());
    assert!(!shared.playing.load(Ordering::Acquire));
    assert!(shared.has_error());
    assert_eq!(shared.error_message().as_deref(), Some("decoder failed"));
    assert!(notified.load(Ordering::Acquire));
    shared.clear_error();
    assert!(!shared.has_error());

    let first_gen = shared.set_scrub(Duration::from_millis(1200));
    let second_gen = shared.set_scrub(Duration::from_secs(9));
    assert_eq!(shared.scrub_position_ms(), Some(5000));
    shared.clear_scrub_if(first_gen);
    assert_eq!(shared.scrub_position_ms(), Some(5000));
    shared.clear_scrub_if(second_gen);
    assert_eq!(shared.scrub_position_ms(), None);
}

struct TestHarness {
    event_loop: meridian_loop::Loop,
    sink: crate::image::FrameSink,
    cmd_tx: Sender<Command>,
    worker: PlaybackRunner<ContainerBackend<File>>,
}

fn make_test_worker(
    samples: Vec<meridian_media::mp4::VideoSample>,
    decoder: Box<dyn Decoder>,
) -> TestHarness {
    use std::io::Write;

    let event_loop = meridian_loop::Loop::new().expect("event loop");
    let sink = crate::image::FrameSink::headless();
    let pusher = sink.pusher();
    let mut file = tempfile::tempfile().expect("temp video file");
    file.write_all(&[0u8; 16]).expect("write sample bytes");
    let index = MediaIndex::from_tracks(
        meridian_media::container::MediaVideoTrack {
            codec: meridian_media::container::VideoCodec::H264,
            width: 16,
            height: 16,
            orientation: meridian_media::mp4::Orientation::Normal,
            nal_length_size: 0,
            parameter_sets: meridian_media::nal::ParameterSets::default(),
            parameter_sets_annex_b: Vec::new(),
            duration: Duration::from_secs(1),
            samples,
        },
        Vec::new(),
    );
    let shared = Arc::new(SharedState::new(
        (16, 16),
        Duration::from_secs(1),
        Vec::new(),
        Vec::new(),
        None,
    ));
    shared.playing.store(true, Ordering::Release);
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let mut core = PlaybackCore::new(
        "test".to_owned(),
        pusher,
        Arc::clone(&shared),
        cmd_rx,
        shared.active_worker_gen(),
        Duration::ZERO,
    );
    core.playing = true;
    core.clock.play(Instant::now());
    let backend = ContainerBackend {
        index,
        stream: file,
        decoder: ActiveDecoder::Hardware(decoder),
        hw_disabled: true,
        audio_track: None,
        video_cursor: 0,
        last_keyframe_cursor: 0,
        audio_cursor: 0,
        #[cfg(feature = "streaming")]
        companion_audio: None,
        packet_buf: Vec::new(),
        audio_buf: Vec::new(),
    };
    TestHarness {
        event_loop,
        sink,
        cmd_tx,
        worker: PlaybackRunner::new(core, backend),
    }
}

#[test]
fn decode_next_frame_surfaces_take_error_instead_of_spinning() {
    use std::{
        io::Write,
        os::{
            fd::{AsFd, BorrowedFd},
            unix::net::UnixStream,
        },
    };

    struct ErroringTakeDecoder {
        reader: UnixStream,
        _writer: UnixStream,
        take_calls: usize,
    }

    impl Decoder for ErroringTakeDecoder {
        fn ready_on(&self) -> Option<BorrowedFd<'_>> {
            Some(self.reader.as_fd())
        }
        fn ready_for(&self) -> PollFlags {
            PollFlags::IN | PollFlags::PRI
        }
        fn feed(&mut self, _: u64, _: &[u8]) -> Result<Fed, DecodeError> {
            Ok(Fed::Full)
        }
        fn buffers(&self) -> DecodeBuffers<'_> {
            DecodeBuffers::Dmabuf(&[])
        }
        fn take(&mut self) -> Result<Option<(usize, u64)>, DecodeError> {
            self.take_calls += 1;
            assert!(self.take_calls <= 3);
            Err(DecodeError::SizeChanged)
        }
        fn give_back(&mut self, _: usize) -> Result<(), DecodeError> {
            Ok(())
        }
    }

    let (reader, mut writer) = UnixStream::pair().expect("socket pair");
    writer.write_all(&[1]).expect("assert ready event");
    let sample = meridian_media::mp4::VideoSample {
        offset: 0,
        size: 4,
        dts: Duration::ZERO,
        pts: Duration::ZERO,
        duration: Duration::from_millis(33),
        keyframe: true,
    };
    let mut harness = make_test_worker(
        vec![sample],
        Box::new(ErroringTakeDecoder {
            reader,
            _writer: writer,
            take_calls: 0,
        }),
    );
    assert_eq!(harness.worker.decode_next_frame(), None);
    assert!(harness.worker.core.shared.has_error());
}

#[test]
fn decode_next_frame_drains_eof_past_single_poll_slice_and_non_frame_wakeup() {
    use std::{
        io::{Read, Write},
        os::{
            fd::{AsFd, BorrowedFd},
            unix::net::UnixStream,
        },
        thread,
    };

    struct AsyncDrainDecoder {
        reader: UnixStream,
        writer: Option<UnixStream>,
        signaler: Option<thread::JoinHandle<()>>,
    }

    impl Drop for AsyncDrainDecoder {
        fn drop(&mut self) {
            if let Some(handle) = self.signaler.take() {
                let _ = handle.join();
            }
        }
    }

    impl Decoder for AsyncDrainDecoder {
        fn ready_on(&self) -> Option<BorrowedFd<'_>> {
            Some(self.reader.as_fd())
        }
        fn ready_for(&self) -> PollFlags {
            PollFlags::IN | PollFlags::PRI
        }
        fn feed(&mut self, _: u64, _: &[u8]) -> Result<Fed, DecodeError> {
            Ok(Fed::Accepted)
        }
        fn buffers(&self) -> DecodeBuffers<'_> {
            DecodeBuffers::Dmabuf(&[])
        }
        fn take(&mut self) -> Result<Option<(usize, u64)>, DecodeError> {
            let mut byte = [0u8; 1];
            match self.reader.read(&mut byte) {
                Ok(1) => match byte[0] {
                    b'f' => Ok(Some((0, 42_000))),
                    b'x' => Err(DecodeError::Device {
                        what: "taking a decoded picture",
                        device: "test".to_owned(),
                        error: std::io::Error::other("decoder fault"),
                    }),
                    _ => Ok(None),
                },
                Ok(_) => Ok(None),
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => Ok(None),
                Err(err) => Err(DecodeError::Device {
                    what: "reading test decoder",
                    device: "test".to_owned(),
                    error: err,
                }),
            }
        }
        fn give_back(&mut self, _: usize) -> Result<(), DecodeError> {
            Ok(())
        }
        fn flush(&mut self) -> Result<(), DecodeError> {
            if let Some(mut writer) = self.writer.take() {
                self.signaler = Some(thread::spawn(move || {
                    let _ = writer.write_all(b"e");
                    thread::sleep(Duration::from_millis(55));
                    let _ = writer.write_all(b"f");
                    thread::sleep(Duration::from_millis(55));
                    let _ = writer.write_all(b"x");
                }));
            }
            Ok(())
        }
    }

    let (reader, writer) = UnixStream::pair().expect("socket pair");
    reader.set_nonblocking(true).expect("nonblocking reader");
    let mut harness = make_test_worker(
        Vec::new(),
        Box::new(AsyncDrainDecoder {
            reader,
            writer: Some(writer),
            signaler: None,
        }),
    );
    assert_eq!(harness.worker.decode_next_frame(), Some((0, 42_000)));
    assert!(!harness.worker.core.shared.has_error());
    assert_eq!(harness.worker.decode_next_frame(), None);
    assert!(harness.worker.core.shared.has_error());
}

#[test]
fn decode_next_frame_eof_drain_exits_on_seek_and_clean_eos() {
    use std::{
        os::{
            fd::{AsFd, BorrowedFd},
            unix::net::UnixStream,
        },
        thread,
    };

    struct IdleAsyncDecoder {
        reader: UnixStream,
        _writer: Option<UnixStream>,
    }

    impl Decoder for IdleAsyncDecoder {
        fn ready_on(&self) -> Option<BorrowedFd<'_>> {
            Some(self.reader.as_fd())
        }
        fn ready_for(&self) -> PollFlags {
            PollFlags::IN | PollFlags::PRI
        }
        fn feed(&mut self, _: u64, _: &[u8]) -> Result<Fed, DecodeError> {
            Ok(Fed::Accepted)
        }
        fn buffers(&self) -> DecodeBuffers<'_> {
            DecodeBuffers::Dmabuf(&[])
        }
        fn take(&mut self) -> Result<Option<(usize, u64)>, DecodeError> {
            Ok(None)
        }
        fn give_back(&mut self, _: usize) -> Result<(), DecodeError> {
            Ok(())
        }
    }

    let (reader, writer) = UnixStream::pair().expect("socket pair");
    let mut seek_harness = make_test_worker(
        Vec::new(),
        Box::new(IdleAsyncDecoder {
            reader,
            _writer: Some(writer),
        }),
    );
    let tx = seek_harness.cmd_tx.clone();
    let sender = thread::spawn(move || {
        thread::sleep(Duration::from_millis(25));
        let _ = tx.send(Command::Seek(Duration::ZERO, 1));
    });
    let started = Instant::now();
    assert_eq!(seek_harness.worker.decode_next_frame(), None);
    sender.join().expect("seek sender");
    assert!(started.elapsed() < Duration::from_millis(250));
    assert!(!seek_harness.worker.core.stopped);
    assert!(seek_harness.worker.has_queued_seek());

    let (eos_reader, eos_writer) = UnixStream::pair().expect("eos socket pair");
    drop(eos_writer);
    let mut eos_harness = make_test_worker(
        Vec::new(),
        Box::new(IdleAsyncDecoder {
            reader: eos_reader,
            _writer: None,
        }),
    );
    let eos_started = Instant::now();
    assert_eq!(eos_harness.worker.decode_next_frame(), None);
    assert!(eos_started.elapsed() < Duration::from_millis(200));
    assert!(!eos_harness.worker.core.shared.has_error());
}

fn populate_two_keyframes(worker: &mut PlaybackRunner<ContainerBackend<File>>) {
    use std::io::Write;
    let Some(&codec) = meridian_media::live::supported_live_encoders().first() else {
        return;
    };
    let mut encoder =
        meridian_media::live::LiveVideoEncoder::open(meridian_media::live::LiveEncoderConfig {
            codec,
            width: 64,
            height: 48,
            fps: 30,
            bitrate_bps: 250_000,
        })
        .expect("encoder opens");
    let rgba = vec![96u8; 64 * 48 * 4];
    let frame0 = encoder
        .encode_rgba(&rgba, 64 * 4, Duration::ZERO)
        .expect("frame 0");
    encoder.request_keyframe();
    let frame1 = encoder
        .encode_rgba(&rgba, 64 * 4, Duration::from_millis(200))
        .expect("frame 1");
    let mut file = tempfile::tempfile().expect("temp media file");
    file.write_all(&frame0.data).expect("write 0");
    let offset1 = frame0.data.len() as u64;
    file.write_all(&frame1.data).expect("write 1");
    worker.backend.stream = file;
    worker.backend.index.video.codec = codec;
    worker.backend.index.video.width = 64;
    worker.backend.index.video.height = 48;
    worker.backend.index.video.samples = vec![
        meridian_media::mp4::VideoSample {
            offset: 0,
            size: frame0.data.len() as u32,
            dts: Duration::ZERO,
            pts: Duration::ZERO,
            duration: Duration::from_millis(200),
            keyframe: true,
        },
        meridian_media::mp4::VideoSample {
            offset: offset1,
            size: frame1.data.len() as u32,
            dts: Duration::from_millis(200),
            pts: Duration::from_millis(200),
            duration: Duration::from_millis(800),
            keyframe: true,
        },
    ];
}

#[test]
fn seek_to_preserves_newer_scrub_position() {
    struct StubDecoder;
    impl Decoder for StubDecoder {
        fn ready_on(&self) -> Option<std::os::fd::BorrowedFd<'_>> {
            None
        }
        fn ready_for(&self) -> PollFlags {
            PollFlags::empty()
        }
        fn feed(&mut self, _: u64, _: &[u8]) -> Result<Fed, DecodeError> {
            Ok(Fed::Accepted)
        }
        fn buffers(&self) -> DecodeBuffers<'_> {
            DecodeBuffers::Dmabuf(&[])
        }
        fn take(&mut self) -> Result<Option<(usize, u64)>, DecodeError> {
            Ok(None)
        }
        fn give_back(&mut self, _: usize) -> Result<(), DecodeError> {
            Ok(())
        }
    }

    let mut harness = make_test_worker(Vec::new(), Box::new(StubDecoder));
    populate_two_keyframes(&mut harness.worker);

    let gen_first = harness
        .worker
        .core
        .shared
        .set_scrub(Duration::from_millis(200));
    let _gen_drag = harness
        .worker
        .core
        .shared
        .set_scrub(Duration::from_millis(800));
    harness
        .worker
        .seek_to(Duration::from_millis(200), Some(gen_first));
    assert_eq!(harness.worker.core.shared.scrub_position_ms(), Some(800));

    let gen_aba_old = harness
        .worker
        .core
        .shared
        .set_scrub(Duration::from_millis(200));
    let gen_aba_new = harness
        .worker
        .core
        .shared
        .set_scrub(Duration::from_millis(200));
    harness
        .worker
        .seek_to(Duration::from_millis(200), Some(gen_aba_old));
    assert_eq!(harness.worker.core.shared.scrub_position_ms(), Some(200));

    harness
        .worker
        .seek_to(Duration::from_millis(200), Some(gen_aba_new));
    assert_eq!(harness.worker.core.shared.scrub_position_ms(), None);
}

#[test]
fn worker_command_updates_volume_and_rate_and_clamps() {
    struct StubDecoder;
    impl Decoder for StubDecoder {
        fn ready_on(&self) -> Option<std::os::fd::BorrowedFd<'_>> {
            None
        }
        fn ready_for(&self) -> PollFlags {
            PollFlags::empty()
        }
        fn feed(&mut self, _: u64, _: &[u8]) -> Result<Fed, DecodeError> {
            Ok(Fed::Accepted)
        }
        fn buffers(&self) -> DecodeBuffers<'_> {
            DecodeBuffers::Dmabuf(&[])
        }
        fn take(&mut self) -> Result<Option<(usize, u64)>, DecodeError> {
            Ok(None)
        }
        fn give_back(&mut self, _: usize) -> Result<(), DecodeError> {
            Ok(())
        }
    }

    let mut harness = make_test_worker(Vec::new(), Box::new(StubDecoder));
    assert!(harness.worker.handle_command(Command::SetVolume(0.35)));
    assert!((harness.worker.core.shared.volume() - 0.35).abs() < 1e-6);
    assert!(harness.worker.handle_command(Command::SetMuted(true)));
    assert!(harness.worker.core.shared.muted.load(Ordering::Acquire));
    assert!(
        (harness.worker.core.shared.volume() - 0.35).abs() < 1e-6,
        "muting must preserve volume"
    );
    assert!(harness.worker.handle_command(Command::SetRate(1.5)));
    assert!((harness.worker.core.shared.rate() - 1.5).abs() < 1e-6);
    assert!((harness.worker.core.clock.rate() - 1.5).abs() < 1e-6);
}

#[test]
fn superseded_worker_cannot_mutate_shared_state_or_collide_decoder_gen() {
    struct CountingDecoder {
        returned: Arc<Mutex<Vec<usize>>>,
    }
    impl Decoder for CountingDecoder {
        fn ready_on(&self) -> Option<std::os::fd::BorrowedFd<'_>> {
            None
        }
        fn ready_for(&self) -> PollFlags {
            PollFlags::empty()
        }
        fn feed(&mut self, _: u64, _: &[u8]) -> Result<Fed, DecodeError> {
            Ok(Fed::Accepted)
        }
        fn buffers(&self) -> DecodeBuffers<'_> {
            DecodeBuffers::Dmabuf(&[])
        }
        fn take(&mut self) -> Result<Option<(usize, u64)>, DecodeError> {
            Ok(Some((0, 500_000)))
        }
        fn give_back(&mut self, slot: usize) -> Result<(), DecodeError> {
            self.returned.lock().expect("returned").push(slot);
            Ok(())
        }
    }

    let returned = Arc::new(Mutex::new(Vec::new()));
    let mut harness = make_test_worker(
        Vec::new(),
        Box::new(CountingDecoder {
            returned: Arc::clone(&returned),
        }),
    );
    let shared = Arc::clone(&harness.worker.core.shared);
    let first_dec_gen = harness.worker.core.decoder_gen;
    let second_worker_gen = shared.advance_worker_gen();
    assert_ne!(second_worker_gen, harness.worker.core.worker_gen);

    let (_tx2, rx2) = mpsc::channel();
    let second_core = PlaybackCore::new(
        "test-2".to_owned(),
        harness.sink.pusher(),
        Arc::clone(&shared),
        rx2,
        second_worker_gen,
        Duration::ZERO,
    );
    assert_ne!(first_dec_gen, second_core.decoder_gen);

    shared.set_position(Duration::from_secs(7));
    shared.ended.store(false, Ordering::Release);
    assert_eq!(harness.worker.decode_next_frame(), None);
    assert!(harness.worker.core.stopped);
    assert!(!harness.worker.handle_command(Command::Play));
    harness.worker.core.set_error("stale error".to_owned());
    harness.worker.core.set_position(Duration::from_secs(99));
    harness.worker.push_slot(3);
    assert!(!shared.has_error());
    assert_eq!(shared.position_ms.load(Ordering::Acquire), 7_000);
    assert_eq!(*returned.lock().expect("returned"), vec![3]);
}

#[test]
fn container_backend_falls_back_to_cpu_when_hardware_decoder_fails() {
    struct RejectingHwDecoder;
    impl Decoder for RejectingHwDecoder {
        fn ready_on(&self) -> Option<std::os::fd::BorrowedFd<'_>> {
            None
        }
        fn ready_for(&self) -> PollFlags {
            PollFlags::empty()
        }
        fn feed(&mut self, _: u64, _: &[u8]) -> Result<Fed, DecodeError> {
            Err(DecodeError::SizeChanged)
        }
        fn buffers(&self) -> DecodeBuffers<'_> {
            DecodeBuffers::Dmabuf(&[])
        }
        fn take(&mut self) -> Result<Option<(usize, u64)>, DecodeError> {
            Ok(None)
        }
        fn give_back(&mut self, _: usize) -> Result<(), DecodeError> {
            Ok(())
        }
    }

    if meridian_media::live::supported_live_encoders().is_empty() {
        return;
    }
    let mut harness = make_test_worker(Vec::new(), Box::new(RejectingHwDecoder));
    populate_two_keyframes(&mut harness.worker);
    harness.worker.backend.hw_disabled = false;
    assert!(harness.worker.backend.decoder.is_hardware());

    let frame = harness.worker.decode_next_frame();
    assert!(frame.is_some(), "CPU fallback must deliver the first frame");
    assert!(!harness.worker.backend.decoder.is_hardware());
    assert!(!harness.worker.core.shared.has_error());
}

struct DmabufStubDecoder {
    buffers: Vec<meridian_media::gpu::Planes>,
}

impl Decoder for DmabufStubDecoder {
    fn ready_on(&self) -> Option<std::os::fd::BorrowedFd<'_>> {
        None
    }
    fn ready_for(&self) -> PollFlags {
        PollFlags::empty()
    }
    fn feed(&mut self, _: u64, _: &[u8]) -> Result<Fed, DecodeError> {
        Ok(Fed::Accepted)
    }
    fn buffers(&self) -> DecodeBuffers<'_> {
        DecodeBuffers::Dmabuf(&self.buffers)
    }
    fn take(&mut self) -> Result<Option<(usize, u64)>, DecodeError> {
        Ok(None)
    }
    fn give_back(&mut self, _: usize) -> Result<(), DecodeError> {
        Ok(())
    }
}

fn make_dmabuf_plane(
    width: u32,
    height: u32,
) -> (std::os::unix::net::UnixStream, meridian_media::gpu::Planes) {
    let (reader, writer) = std::os::unix::net::UnixStream::pair().expect("socket pair");
    reader.set_nonblocking(true).expect("nonblocking reader");
    let planes = meridian_media::gpu::Planes {
        fourcc: drm_fourcc::DrmFourcc::Nv12 as u32,
        modifier: 0,
        width,
        height,
        planes: vec![(std::os::fd::OwnedFd::from(writer), 0, width)],
        encoding: meridian_media::gpu::ColorEncoding::default(),
    };
    (reader, planes)
}

#[test]
fn dmabuf_slot_reuses_registration_without_duplicating_fds() {
    use std::io::Read;

    let (mut reader, planes) = make_dmabuf_plane(64, 48);
    let mut harness = make_test_worker(
        Vec::new(),
        Box::new(DmabufStubDecoder {
            buffers: vec![planes],
        }),
    );
    let decoder_gen = harness.worker.core.decoder_gen;

    harness.worker.push_slot(0);
    harness
        .event_loop
        .turn_until(|| harness.sink.size() == Some((64, 48)));
    assert_eq!(
        harness.worker.core.release_rx.try_recv().ok(),
        Some((decoder_gen, 0))
    );

    // Queue a second frame from the same slot without turning the main loop yet.
    harness.worker.push_slot(0);
    // Drop only the decoder's buffer FD while the frame is still queued in FramePusher.
    harness.worker.backend.decoder = ActiveDecoder::Hardware(Box::new(DmabufStubDecoder {
        buffers: Vec::new(),
    }));
    let mut byte = [0u8; 1];
    assert!(
        matches!(reader.read(&mut byte), Ok(0)),
        "repeated presentation of an already-registered dmabuf slot must not duplicate plane FDs"
    );

    harness
        .event_loop
        .turn_until(|| harness.worker.core.release_rx.try_recv().ok() == Some((decoder_gen, 0)));
}

#[test]
fn dmabuf_slot_retires_stale_registrations_on_reallocation_and_teardown() {
    use std::io::Read;

    let (mut reader_one, planes_one) = make_dmabuf_plane(64, 48);
    let mut harness = make_test_worker(
        Vec::new(),
        Box::new(DmabufStubDecoder {
            buffers: vec![planes_one],
        }),
    );
    let first_gen = harness.worker.core.decoder_gen;
    let first_key = first_gen << 16;

    harness.worker.push_slot(0);
    harness
        .event_loop
        .turn_until(|| harness.sink.size() == Some((64, 48)));
    assert_eq!(
        harness.worker.core.release_rx.try_recv().ok(),
        Some((first_gen, 0))
    );

    // In-place decoder buffer reallocation without bumping decoder_gen must re-register.
    let (mut reader_two, planes_two) = make_dmabuf_plane(96, 72);
    harness.worker.backend.decoder = ActiveDecoder::Hardware(Box::new(DmabufStubDecoder {
        buffers: vec![planes_two],
    }));
    let mut byte = [0u8; 1];
    assert!(
        matches!(reader_one.read(&mut byte), Ok(0)),
        "reallocated slot must not leak FDs from the previous buffer"
    );
    harness.worker.push_slot(0);
    harness
        .event_loop
        .turn_until(|| harness.sink.size() == Some((96, 72)));
    assert_eq!(
        harness.worker.core.release_rx.try_recv().ok(),
        Some((first_gen, 0))
    );
    harness.worker.push_slot(0);
    harness.worker.backend.decoder = ActiveDecoder::Hardware(Box::new(DmabufStubDecoder {
        buffers: Vec::new(),
    }));
    assert!(
        matches!(reader_two.read(&mut byte), Ok(0)),
        "reallocated slot must reuse registration without duplicating FDs"
    );
    harness
        .event_loop
        .turn_until(|| harness.worker.core.release_rx.try_recv().ok() == Some((first_gen, 0)));

    // Generation bump (seek/reopen) retires old registrations and registers fresh ones.
    let (_reader_three, planes_three) = make_dmabuf_plane(128, 96);
    harness.worker.backend.decoder = ActiveDecoder::Hardware(Box::new(DmabufStubDecoder {
        buffers: vec![planes_three],
    }));
    harness.worker.core.bump_decoder_gen();
    let second_gen = harness.worker.core.decoder_gen;
    let second_key = second_gen << 16;
    harness.worker.push_slot(0);
    harness
        .event_loop
        .turn_until(|| harness.sink.size() == Some((128, 96)));
    assert!(
        !harness
            .sink
            .pusher()
            .present_dmabuf_slot(first_key, None, || {}),
        "previous decoder generation slot must be retired after generation bump"
    );

    // Worker teardown must retire active slot registrations on the shared pusher.
    let pusher = harness.sink.pusher();
    drop(harness.worker);
    assert!(
        !pusher.present_dmabuf_slot(second_key, None, || {}),
        "worker teardown must invalidate registered dmabuf slots"
    );
}

struct TimedStream {
    data: std::io::Cursor<Vec<u8>>,
    buffering: Arc<AtomicBool>,
    read_delay: Arc<Mutex<Duration>>,
}

impl std::io::Read for TimedStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let delay = *self.read_delay.lock().expect("delay");
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }
        self.data.read(buf)
    }
}

impl std::io::Seek for TimedStream {
    fn seek(&mut self, pos: std::io::SeekFrom) -> std::io::Result<u64> {
        self.data.seek(pos)
    }
}

impl MediaStream for TimedStream {
    fn buffering_snapshot(&self, duration: Duration) -> Option<(bool, Duration)> {
        Some((self.buffering.load(Ordering::Acquire), duration))
    }
}

struct QueueDecoder {
    buffers: Vec<meridian_media::decode::ShmBuffer>,
    pending: VecDeque<(usize, u64)>,
    returned: Arc<Mutex<Vec<usize>>>,
}

impl QueueDecoder {
    fn new(returned: Arc<Mutex<Vec<usize>>>) -> Self {
        use std::io::Write;

        let fd =
            rustix::fs::memfd_create("queue-dec", rustix::fs::MemfdFlags::CLOEXEC).expect("memfd");
        let mut file = File::from(fd);
        file.write_all(&[0xffu8; 16]).expect("write pixels");
        let shm = meridian_media::decode::ShmBuffer {
            fd: file.into(),
            width: 2,
            height: 2,
            stride: 8,
        };
        Self {
            buffers: vec![shm],
            pending: VecDeque::new(),
            returned,
        }
    }
}

impl Decoder for QueueDecoder {
    fn ready_on(&self) -> Option<std::os::fd::BorrowedFd<'_>> {
        None
    }
    fn ready_for(&self) -> PollFlags {
        PollFlags::empty()
    }
    fn feed(&mut self, pts_us: u64, _: &[u8]) -> Result<Fed, DecodeError> {
        self.pending.push_back((0, pts_us));
        Ok(Fed::Accepted)
    }
    fn buffers(&self) -> DecodeBuffers<'_> {
        DecodeBuffers::Shm(&self.buffers)
    }
    fn take(&mut self) -> Result<Option<(usize, u64)>, DecodeError> {
        Ok(self.pending.pop_front())
    }
    fn give_back(&mut self, slot: usize) -> Result<(), DecodeError> {
        self.returned.lock().expect("returned").push(slot);
        Ok(())
    }
}

fn make_stream_worker(
    samples: Vec<meridian_media::mp4::VideoSample>,
    buffering: Arc<AtomicBool>,
    read_delay: Arc<Mutex<Duration>>,
    returned: Arc<Mutex<Vec<usize>>>,
) -> (
    meridian_loop::Loop,
    crate::image::FrameSink,
    Sender<Command>,
    PlaybackRunner<ContainerBackend<TimedStream>>,
) {
    let event_loop = meridian_loop::Loop::new().expect("event loop");
    let sink = crate::image::FrameSink::headless();
    let index = MediaIndex::from_tracks(
        meridian_media::container::MediaVideoTrack {
            codec: meridian_media::container::VideoCodec::H264,
            width: 2,
            height: 2,
            orientation: meridian_media::mp4::Orientation::Normal,
            nal_length_size: 0,
            parameter_sets: meridian_media::nal::ParameterSets::default(),
            parameter_sets_annex_b: Vec::new(),
            duration: Duration::from_secs(5),
            samples,
        },
        Vec::new(),
    );
    let shared = Arc::new(SharedState::new(
        (2, 2),
        Duration::from_secs(5),
        Vec::new(),
        Vec::new(),
        None,
    ));
    shared.playing.store(true, Ordering::Release);
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let mut core = PlaybackCore::new(
        "stream-test".to_owned(),
        sink.pusher(),
        Arc::clone(&shared),
        cmd_rx,
        shared.active_worker_gen(),
        Duration::ZERO,
    );
    core.playing = true;
    core.clock.play(Instant::now());
    let backend = ContainerBackend {
        index,
        stream: TimedStream {
            data: std::io::Cursor::new(vec![0u8; 64]),
            buffering,
            read_delay,
        },
        decoder: ActiveDecoder::Hardware(Box::new(QueueDecoder::new(returned))),
        hw_disabled: true,
        audio_track: None,
        video_cursor: 0,
        last_keyframe_cursor: 0,
        audio_cursor: 0,
        #[cfg(feature = "streaming")]
        companion_audio: None,
        packet_buf: Vec::new(),
        audio_buf: Vec::new(),
    };
    (event_loop, sink, cmd_tx, PlaybackRunner::new(core, backend))
}

#[test]
fn pause_syncs_position_and_is_idempotent_on_repeat() {
    let mut harness = make_test_worker(
        Vec::new(),
        Box::new(ShmStubDecoder {
            buffers: Vec::new(),
            returned: Vec::new(),
        }),
    );
    let now = Instant::now();
    harness
        .worker
        .core
        .clock
        .seek(Duration::from_millis(1250), now);
    harness
        .worker
        .core
        .set_position(Duration::from_millis(1000));

    assert!(harness.worker.handle_command(Command::Pause));
    assert!(!harness.worker.core.playing);
    let paused_ms = harness
        .worker
        .core
        .shared
        .position_ms
        .load(Ordering::Acquire);
    assert!(
        paused_ms >= 1250,
        "pause must sync shared position_ms to paused clock, got {paused_ms} ms"
    );

    let paused_clock = harness.worker.core.clock.position(Instant::now());
    std::thread::sleep(Duration::from_millis(30));
    assert!(harness.worker.handle_command(Command::Pause));
    assert_eq!(
        harness.worker.core.clock.position(Instant::now()),
        paused_clock,
        "repeated pause must leave paused clock unchanged"
    );
    assert_eq!(
        harness
            .worker
            .core
            .shared
            .position_ms
            .load(Ordering::Acquire),
        paused_ms,
        "repeated pause must leave shared position_ms unchanged"
    );
}

#[test]
fn buffering_freezes_playback_clock_and_resumes_without_dropping_frames() {
    let buffering = Arc::new(AtomicBool::new(false));
    let read_delay = Arc::new(Mutex::new(Duration::ZERO));
    let returned = Arc::new(Mutex::new(Vec::new()));
    let samples = vec![
        meridian_media::mp4::VideoSample {
            offset: 0,
            size: 4,
            dts: Duration::from_millis(40),
            pts: Duration::from_millis(40),
            duration: Duration::from_millis(40),
            keyframe: true,
        },
        meridian_media::mp4::VideoSample {
            offset: 4,
            size: 4,
            dts: Duration::from_millis(80),
            pts: Duration::from_millis(80),
            duration: Duration::from_millis(40),
            keyframe: false,
        },
    ];
    let (_loop, _sink, _tx, mut runner) = make_stream_worker(
        samples,
        Arc::clone(&buffering),
        Arc::clone(&read_delay),
        Arc::clone(&returned),
    );

    buffering.store(true, Ordering::Release);
    runner.backend.update_buffering(&mut runner.core);
    let frozen_at = runner.core.clock.position(Instant::now());
    std::thread::sleep(Duration::from_millis(140));
    assert!(
        runner
            .core
            .clock
            .position(Instant::now())
            .abs_diff(frozen_at)
            < Duration::from_millis(5),
        "buffering must freeze playback clock instead of advancing in wall time"
    );

    // Clear buffering and verify the next frame at 40 ms is presented rather than dropped as late.
    buffering.store(false, Ordering::Release);
    runner.backend.update_buffering(&mut runner.core);
    let deadline = Instant::now() + Duration::from_millis(200);
    while Instant::now() < deadline && runner.core.shared.position_ms.load(Ordering::Acquire) == 0 {
        assert!(runner.step_playing());
    }
    assert_eq!(
        runner.core.shared.position_ms.load(Ordering::Acquire),
        40,
        "resuming after buffering stall must present the exact next frame instead of dropping it"
    );
}

#[test]
fn slow_stream_io_during_decode_reanchors_clock_without_dropping_frame() {
    let buffering = Arc::new(AtomicBool::new(false));
    let read_delay = Arc::new(Mutex::new(Duration::from_millis(140)));
    let returned = Arc::new(Mutex::new(Vec::new()));
    let samples = vec![
        meridian_media::mp4::VideoSample {
            offset: 0,
            size: 4,
            dts: Duration::from_millis(40),
            pts: Duration::from_millis(40),
            duration: Duration::from_millis(40),
            keyframe: true,
        },
        meridian_media::mp4::VideoSample {
            offset: 4,
            size: 4,
            dts: Duration::from_millis(80),
            pts: Duration::from_millis(80),
            duration: Duration::from_millis(40),
            keyframe: false,
        },
    ];
    let (_loop, _sink, _tx, mut runner) = make_stream_worker(
        samples,
        Arc::clone(&buffering),
        Arc::clone(&read_delay),
        Arc::clone(&returned),
    );

    // First step blocks 140 ms inside stream read (> LATE_DROP_THRESHOLD = 80 ms).
    assert!(runner.step_playing());
    *read_delay.lock().expect("delay") = Duration::ZERO;
    let deadline = Instant::now() + Duration::from_millis(200);
    while Instant::now() < deadline && runner.core.shared.position_ms.load(Ordering::Acquire) == 0 {
        assert!(runner.step_playing());
    }
    assert_eq!(
        runner.core.shared.position_ms.load(Ordering::Acquire),
        40,
        "slow network read must re-anchor playback clock instead of dropping the 40 ms frame"
    );
}

#[test]
fn slow_seek_decode_reanchors_clock_to_landed_frame() {
    let buffering = Arc::new(AtomicBool::new(false));
    let read_delay = Arc::new(Mutex::new(Duration::from_millis(140)));
    let returned = Arc::new(Mutex::new(Vec::new()));
    let samples = vec![
        meridian_media::mp4::VideoSample {
            offset: 0,
            size: 4,
            dts: Duration::from_millis(1000),
            pts: Duration::from_millis(1000),
            duration: Duration::from_millis(40),
            keyframe: true,
        },
        meridian_media::mp4::VideoSample {
            offset: 4,
            size: 4,
            dts: Duration::from_millis(1040),
            pts: Duration::from_millis(1040),
            duration: Duration::from_millis(40),
            keyframe: false,
        },
    ];
    let (_loop, _sink, _tx, mut runner) = make_stream_worker(
        samples,
        Arc::clone(&buffering),
        Arc::clone(&read_delay),
        Arc::clone(&returned),
    );

    runner.seek_to(Duration::from_millis(1000), None);
    let after_seek = runner.core.clock.position(Instant::now());
    assert!(
        after_seek < Duration::from_millis(1060),
        "seek decode latency must not push clock past landed frame (got {after_seek:?})"
    );
}

#[test]
fn reconcile_audio_clock_prevents_jumps_on_underrun_and_call_pause_resume() {
    use super::runner::{AudioClockSample, ClockStep, reconcile_audio_clock};

    let t0 = Instant::now();
    let mut clock = PlaybackClock::new(Duration::from_secs(10));
    clock.play(t0);
    let mut synced = false;

    // Initial active audio attaches cleanly without resyncing.
    let step = reconcile_audio_clock(
        &mut synced,
        &mut clock,
        AudioClockSample::Active(Duration::from_secs(10)),
        t0,
    );
    assert!(synced);
    assert_eq!(
        step,
        ClockStep {
            position: Duration::from_secs(10),
            resync_audio_to: None,
        }
    );

    // Network stall causes audio underrun: audio position stays at 10.2 s while 2 s of wall time pass.
    let t_stall = t0 + Duration::from_secs(2);
    let step = reconcile_audio_clock(
        &mut synced,
        &mut clock,
        AudioClockSample::Active(Duration::from_millis(10_200)),
        t_stall,
    );
    assert!(synced);
    assert_eq!(
        step,
        ClockStep {
            position: Duration::from_millis(10_200),
            resync_audio_to: None,
        },
        "active audio underrun must never trigger a forward wall-clock resync"
    );

    // Voice call corks PipeWire or post-pause resume waits 600 ms for audio ticks: hold steady.
    let t_hold = t_stall + Duration::from_millis(600);
    let step = reconcile_audio_clock(
        &mut synced,
        &mut clock,
        AudioClockSample::Holding(Duration::from_millis(10_200)),
        t_hold,
    );
    assert!(synced);
    assert_eq!(
        step,
        ClockStep {
            position: Duration::from_millis(10_200),
            resync_audio_to: None,
        }
    );

    // PipeWire ticks again after hold: resumes from 10.2 s with zero resync jump.
    let t_tick = t_hold + Duration::from_millis(20);
    let step = reconcile_audio_clock(
        &mut synced,
        &mut clock,
        AudioClockSample::Active(Duration::from_millis(10_220)),
        t_tick,
    );
    assert!(synced);
    assert_eq!(
        step,
        ClockStep {
            position: Duration::from_millis(10_220),
            resync_audio_to: None,
        }
    );

    // Prolonged sink removal detaches to wall clock; late sink re-attach resyncs audio to wall.
    let t_detach = t_tick + Duration::from_secs(2);
    let step = reconcile_audio_clock(
        &mut synced,
        &mut clock,
        AudioClockSample::Inactive,
        t_detach,
    );
    assert!(!synced);
    assert_eq!(
        step,
        ClockStep {
            position: Duration::from_millis(12_220),
            resync_audio_to: None,
        }
    );

    let t_reattach = t_detach + Duration::from_secs(1);
    let step = reconcile_audio_clock(
        &mut synced,
        &mut clock,
        AudioClockSample::Active(Duration::from_millis(10_220)),
        t_reattach,
    );
    assert!(synced);
    assert_eq!(
        step,
        ClockStep {
            position: Duration::from_millis(13_220),
            resync_audio_to: Some(Duration::from_millis(13_220)),
        }
    );
}
