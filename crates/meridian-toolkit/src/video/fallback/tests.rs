use meridian_media::container::MediaAudioIndex;

use super::*;

#[test]
fn combine_buffering_reports_stall_and_minimum_buffered_horizon() {
    assert_eq!(combine_buffering(None, None), None);
    assert_eq!(
        combine_buffering(Some((false, Duration::from_secs(5))), None),
        Some((false, Duration::from_secs(5)))
    );
    assert_eq!(
        combine_buffering(None, Some((true, Duration::from_secs(1)))),
        Some((true, Duration::from_secs(1)))
    );
    assert_eq!(
        combine_buffering(
            Some((false, Duration::from_secs(8))),
            Some((true, Duration::from_secs(2))),
        ),
        Some((true, Duration::from_secs(2)))
    );
    assert_eq!(
        combine_buffering(
            Some((true, Duration::from_secs(1))),
            Some((false, Duration::from_secs(6))),
        ),
        Some((true, Duration::from_secs(1)))
    );
}

#[test]
fn companion_audio_decodes_seeks_and_resyncs_for_indexed_and_avformat_streams() {
    let dir = tempfile::tempdir().expect("tempdir");

    let m4a = dir.path().join("audio.m4a");
    if ffmpeg_clip(
        &[
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=0.4",
            "-c:a",
            "aac",
            "-movflags",
            "+faststart",
        ],
        &m4a,
    ) {
        let mut file = File::open(&m4a).expect("open m4a");
        let index = MediaAudioIndex::parse(&mut file).expect("parse m4a audio index");
        let mut decoder = AudioDecoder::open(&index.audio[0]).expect("open aac decoder");
        let mut companion = CompanionAudio::from_indexed(index, file);
        assert_eq!(companion.describe_tracks().len(), 1);
        assert_eq!(companion.describe_tracks()[0].codec, "AAC");
        if let CompanionAudio::Indexed { track, .. } = &mut companion {
            *track = Some(0);
        }
        let mut pcm = Vec::new();
        let mut packets = 0usize;
        while let Some(pkt) = companion.read_next_packet().expect("indexed pkt") {
            packets += 1;
            let _ = decoder.decode(pkt, &mut pcm);
        }
        assert!(companion.audio_at_eof());
        assert!(packets >= 5);
        assert_ne!(pcm, [] as [f32; 0]);

        companion.seek(Duration::from_millis(200));
        assert!(!companion.audio_at_eof());
        assert!(companion.read_next_packet().expect("after seek").is_some());
        companion.resync_to(Duration::from_millis(50));
        assert!(
            companion
                .read_next_packet()
                .expect("after resync")
                .is_some()
        );
    }

    if !meridian_media::avformat::available() {
        return;
    }
    let ogg = dir.path().join("audio.ogg");
    if ffmpeg_clip(
        &[
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=0.4",
            "-c:a",
            "libopus",
        ],
        &ogg,
    ) {
        let demuxer = AvformatDemuxer::open_audio_only(File::open(&ogg).expect("open ogg"))
            .expect("open ogg via libavformat");
        let mut decoder =
            AudioDecoder::from_avcodec(demuxer.open_audio_decoder(0).expect("open opus decoder"));
        let mut companion = CompanionAudio::from_avformat(Box::new(demuxer));
        assert_eq!(companion.describe_tracks().len(), 1);
        assert_eq!(companion.describe_tracks()[0].codec, "Opus");
        if let CompanionAudio::Avformat { track, .. } = &mut companion {
            *track = Some(0);
        }
        let mut pcm = Vec::new();
        while let Some(pkt) = companion.read_next_packet().expect("avformat pkt") {
            let _ = decoder.decode(pkt, &mut pcm);
        }
        assert!(companion.audio_at_eof());
        assert_ne!(pcm, [] as [f32; 0]);

        companion.seek(Duration::from_millis(150));
        assert!(!companion.audio_at_eof());
        assert!(companion.read_next_packet().expect("after seek").is_some());
        companion.resync_to(Duration::from_millis(50));
        assert!(
            companion
                .read_next_packet()
                .expect("after resync")
                .is_some()
        );
    }
}

#[test]
fn companion_audio_io_failure_marks_eof_for_clock_fallback() {
    struct FailingStream;
    impl io::Read for FailingStream {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::new(io::ErrorKind::BrokenPipe, "connection lost"))
        }
    }
    impl io::Seek for FailingStream {
        fn seek(&mut self, pos: io::SeekFrom) -> io::Result<u64> {
            match pos {
                io::SeekFrom::Start(p) => Ok(p),
                _ => Err(io::Error::new(io::ErrorKind::BrokenPipe, "connection lost")),
            }
        }
    }
    impl MediaStream for FailingStream {}

    let track = meridian_media::mp4::AudioTrack {
        codec: meridian_media::mp4::AudioCodec::Mp3,
        sample_rate: 48_000,
        channels: 2,
        pre_skip: 0,
        timescale: 48_000,
        samples: vec![meridian_media::mp4::AudioSample {
            offset: 0,
            size: 16,
            pts: Duration::ZERO,
            duration: Duration::from_millis(24),
        }],
        language: None,
        title: None,
    };
    let mut companion =
        CompanionAudio::from_indexed(MediaAudioIndex::from_tracks(vec![track]), FailingStream);
    if let CompanionAudio::Indexed { track, .. } = &mut companion {
        *track = Some(0);
    }
    assert!(!companion.audio_at_eof());
    assert!(matches!(
        companion.read_next_packet(),
        Err(super::companion::CompanionAudioError::Media(_))
    ));
    assert!(
        companion.audio_at_eof(),
        "failed companion stream must mark EOF so master_clock falls back to wall clock"
    );
}

#[test]
fn companion_audio_errors_preserve_typed_variants() {
    use meridian_media::avformat::AvformatError;

    use super::companion::{CompanionAudioError, MAX_AUDIO_SKIP_PACKETS, check_resync_skip_budget};

    assert!(check_resync_skip_budget(MAX_AUDIO_SKIP_PACKETS - 1).is_ok());
    let budget_err = check_resync_skip_budget(MAX_AUDIO_SKIP_PACKETS).unwrap_err();
    assert!(matches!(
        budget_err,
        CompanionAudioError::ResyncBudgetExceeded {
            limit: MAX_AUDIO_SKIP_PACKETS
        }
    ));
    assert_eq!(
        budget_err.to_string(),
        format!("companion audio resync exceeded skip budget ({MAX_AUDIO_SKIP_PACKETS} packets)")
    );

    let avformat_err = CompanionAudioError::from(AvformatError::InvalidTrack(3));
    assert!(matches!(
        avformat_err,
        CompanionAudioError::Avformat(AvformatError::InvalidTrack(3))
    ));
    assert_eq!(avformat_err.to_string(), "container has no audio track 3");
}

struct RejectingHwDecoder;

impl Decoder for RejectingHwDecoder {
    fn ready_on(&self) -> Option<std::os::fd::BorrowedFd<'_>> {
        None
    }
    fn ready_for(&self) -> rustix::event::PollFlags {
        rustix::event::PollFlags::empty()
    }
    fn feed(&mut self, _: u64, _: &[u8]) -> Result<Fed, meridian_media::decode::DecodeError> {
        Err(meridian_media::decode::DecodeError::SizeChanged)
    }
    fn buffers(&self) -> DecodeBuffers<'_> {
        DecodeBuffers::Dmabuf(&[])
    }
    fn take(&mut self) -> Result<Option<(usize, u64)>, meridian_media::decode::DecodeError> {
        Ok(None)
    }
    fn give_back(&mut self, _: usize) -> Result<(), meridian_media::decode::DecodeError> {
        Ok(())
    }
}

struct AvformatTestHarness {
    _dir: tempfile::TempDir,
    _loop: meridian_loop::Loop,
    _sink: crate::image::FrameSink,
    _tx: std::sync::mpsc::Sender<Command>,
    runner: PlaybackRunner<AvformatBackend<File>>,
}

fn make_dual_audio_ts_runner() -> Option<AvformatTestHarness> {
    const ARGS: &[&str] = &[
        "-f",
        "lavfi",
        "-i",
        "color=c=green:s=64x48:d=0.3:r=25",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=48000:duration=0.3",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=880:sample_rate=48000:duration=0.3",
        "-map",
        "0:v",
        "-map",
        "1:a",
        "-map",
        "2:a",
        "-c:v",
        "mpeg2video",
        "-c:a",
        "mp2",
    ];
    if !meridian_media::avformat::available() {
        return None;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let ts = dir.path().join("dual.ts");
    if !ffmpeg_clip(ARGS, &ts) {
        return None;
    }
    let event_loop = meridian_loop::Loop::new().expect("event loop");
    let sink = crate::image::FrameSink::headless();
    let demuxer = Box::new(AvformatDemuxer::open(File::open(&ts).expect("open")).expect("ts"));
    let shared = Arc::new(SharedState::new(
        (64, 48),
        demuxer.duration(),
        describe_avformat_audio_tracks(demuxer.audio_tracks()),
        Vec::new(),
        None,
    ));
    let (tx, rx) = std::sync::mpsc::channel();
    let worker_gen = shared.active_worker_gen();
    let opts = RunOptions {
        media_name: "dual".to_owned(),
        start_at: Duration::ZERO,
        auto_play: false,
        worker_gen,
    };
    let (core, backend) =
        init_avformat_backend(demuxer, None, sink.pusher(), Arc::clone(&shared), rx, opts)
            .expect("init avformat backend");
    Some(AvformatTestHarness {
        _dir: dir,
        _loop: event_loop,
        _sink: sink,
        _tx: tx,
        runner: PlaybackRunner::new(core, backend),
    })
}

#[test]
fn avformat_backend_falls_back_to_cpu_when_hardware_rejects() {
    let Some(mut harness) = make_dual_audio_ts_runner() else {
        return;
    };
    harness.runner.backend.decoder = ActiveDecoder::Hardware(Box::new(RejectingHwDecoder));
    harness.runner.backend.hw_disabled = false;
    assert!(harness.runner.decode_next_frame().is_some());
    assert!(!harness.runner.backend.decoder.is_hardware());
    assert!(!harness.runner.core.shared.has_error());
}

#[test]
fn avformat_backend_rewinds_and_refills_after_audio_track_switch() {
    let Some(mut harness) = make_dual_audio_ts_runner() else {
        return;
    };
    while harness.runner.backend.pull_next_packet().expect("drain") {}
    assert!(harness.runner.backend.demux_eof);
    harness
        .runner
        .backend
        .select_audio_track(&mut harness.runner.core, 1, Duration::ZERO);
    assert!(!harness.runner.backend.demux_eof);
    assert_eq!(harness.runner.backend.audio_track, Some(1));
    while harness.runner.backend.audio_queue.is_empty() && !harness.runner.backend.demux_eof {
        let _ = harness.runner.backend.pull_next_packet().expect("refill");
    }
    assert!(
        !harness.runner.backend.audio_queue.is_empty(),
        "switching audio track must rewind demuxer and yield packets for the new track"
    );
}
