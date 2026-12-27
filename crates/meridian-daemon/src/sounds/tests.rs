use super::*;

struct Folders(tempfile::TempDir);

impl Folders {
    fn new() -> Self {
        Self(tempfile::tempdir().expect("a folder"))
    }

    fn base(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }

    fn sound(&self, base: &str, theme: &str, file: &str) -> PathBuf {
        let folder = self.base(base).join(theme).join("stereo");
        std::fs::create_dir_all(&folder).expect("a theme");
        let file = folder.join(file);
        std::fs::write(&file, "").expect("a sound");
        file
    }

    fn index(&self, base: &str, theme: &str, inherits: &str) {
        let folder = self.base(base).join(theme);
        std::fs::create_dir_all(&folder).expect("a theme");
        std::fs::write(
            folder.join(INDEX),
            format!("[Sound Theme]\nName={theme}\nInherits={inherits}\n"),
        )
        .expect("an index");
    }
}

#[test]
fn a_sound_cut_short_fades_away_within_a_moment_and_asks_go_no_further() {
    let mut place = Place {
        clip: Rc::new(Clip {
            rate: 48000,
            channels: 1,
            samples: vec![1.0; 48000],
        }),
        gain: 1.0,
        at: 0,
        end: 48000,
        cut: Rc::default(),
        fading_from: None,
        draining: false,
    };
    let mut bytes = vec![0; 4096 * BYTES_PER_SAMPLE];
    assert_eq!(place.fill(&mut bytes, 100), 100);
    assert_eq!(
        place.fill(&mut bytes, 0),
        4096,
        "the whole buffer when not told"
    );
    place.cut.set(true);
    let frames = place.fill(&mut bytes, 1024);
    assert_eq!(frames, 48000 / CUT_FADE_PER_SECOND);
    let written: Vec<f32> = bytes[..frames * BYTES_PER_SAMPLE]
        .as_chunks::<BYTES_PER_SAMPLE>()
        .0
        .iter()
        .map(|&sample| f32::from_le_bytes(sample))
        .collect();
    assert!((written[0] - 1.0).abs() < 1e-6);
    assert!(written.windows(2).all(|pair| pair[1] < pair[0]));
    assert!(written[frames - 1] < 0.01);
    assert_eq!(place.at, place.end);
}

#[test]
fn a_sound_is_found_in_the_theme_then_what_it_inherits_then_freedesktop() {
    let folders = Folders::new();
    let bases = [folders.base("user"), folders.base("system")];
    folders.index("system", "Warm", "Base");
    let own = folders.sound("system", "Warm", "bell.oga");
    let inherited = folders.sound("user", "Base", "complete.wav");
    let fallback = folders.sound("system", FALLBACK_THEME, "dialog-error.oga");
    folders.sound("system", "Other", "dialog-error.oga");
    assert_eq!(find(&bases, "Warm", "bell"), Some(own));
    assert_eq!(find(&bases, "Warm", "complete"), Some(inherited));
    assert_eq!(find(&bases, "Warm", "dialog-error"), Some(fallback));
    assert_eq!(find(&bases, "Warm", "phone-incoming-call"), None);
}

#[test]
fn the_user_s_own_copy_of_a_theme_comes_first() {
    let folders = Folders::new();
    let bases = [folders.base("user"), folders.base("system")];
    let mine = folders.sound("user", "Warm", "bell.oga");
    folders.sound("system", "Warm", "bell.oga");
    assert_eq!(find(&bases, "Warm", "bell"), Some(mine));
}

#[test]
fn a_name_not_found_falls_back_on_its_shorter_names_in_every_theme_first() {
    let folders = Folders::new();
    let bases = [folders.base("system")];
    let bell = folders.sound("system", "Warm", "bell.oga");
    let window = folders.sound("system", FALLBACK_THEME, "bell-window.oga");
    assert_eq!(find(&bases, "Warm", "bell-window-system"), Some(window));
    assert_eq!(find(&bases, "Warm", "bell-terminal"), Some(bell));
}

#[test]
fn themes_inheriting_each_other_are_looked_in_once() {
    let folders = Folders::new();
    let bases = [folders.base("system")];
    folders.index("system", "A", "B, C");
    folders.index("system", "B", "A");
    assert_eq!(themes(&bases, "A"), ["A", "B", "C", FALLBACK_THEME]);
}

#[test]
fn a_frame_cut_short_is_left_out() {
    assert_eq!(
        two_channels(8000, 2, vec![0.5, 0.5, 0.25]).samples,
        [0.5, 0.5]
    );
}

#[test]
fn a_wav_of_more_channels_keeps_the_first_two_as_floats() {
    let folders = Folders::new();
    let file = folders.base("four.wav");
    let spec = hound::WavSpec {
        channels: 4,
        sample_rate: 8000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(&file, spec).expect("a writer");
    for sample in [16384_i16, -16384, 0, 0, 8192, 0, 0, 0] {
        writer.write_sample(sample).expect("a sample");
    }
    writer.finalize().expect("a file");
    assert_eq!(
        decode(&file),
        Some(Clip {
            rate: 8000,
            channels: 2,
            samples: vec![0.5, -0.5, 0.25, 0.0],
        })
    );
}

#[test]
fn a_wav_claiming_more_bits_than_its_samples_hold_is_refused() {
    let folders = Folders::new();
    let file = folders.base("wide.wav");
    // An extensible fmt chunk: one channel, 8000 Hz, 32 bits in the
    // container, 4096 of them said to be valid, integer samples.
    let mut fmt = Vec::new();
    fmt.extend(0xFFFE_u16.to_le_bytes());
    fmt.extend(1_u16.to_le_bytes());
    fmt.extend(8000_u32.to_le_bytes());
    fmt.extend(32_000_u32.to_le_bytes());
    fmt.extend(4_u16.to_le_bytes());
    fmt.extend(32_u16.to_le_bytes());
    fmt.extend(22_u16.to_le_bytes());
    fmt.extend(4096_u16.to_le_bytes());
    fmt.extend(4_u32.to_le_bytes());
    fmt.extend([
        1, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71,
    ]);
    let data = [0_u8; 8];
    let mut wav = b"RIFF".to_vec();
    wav.extend(
        u32::try_from(4 + 8 + fmt.len() + 8 + data.len())
            .unwrap()
            .to_le_bytes(),
    );
    wav.extend(b"WAVEfmt ");
    wav.extend(u32::try_from(fmt.len()).unwrap().to_le_bytes());
    wav.extend(&fmt);
    wav.extend(b"data");
    wav.extend(u32::try_from(data.len()).unwrap().to_le_bytes());
    wav.extend(data);
    std::fs::write(&file, wav).expect("a file");
    assert_eq!(decode(&file), None);
}

#[test]
fn no_more_samples_are_kept_than_ten_seconds_of_the_finest_stereo() {
    assert_eq!(most_samples(48_000, 2), 960_000);
    assert_eq!(most_samples(u32::MAX, 65_535), 3_840_000);
}

#[test]
fn a_wav_claiming_a_rate_beyond_its_length_is_decoded_no_further_than_the_most_kept() {
    let folders = Folders::new();
    let file = folders.base("fast.wav");
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: 384_000,
        bits_per_sample: 8,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(&file, spec).expect("a writer");
    for _ in 0..4_000_000 {
        writer.write_sample(0_i8).expect("a sample");
    }
    writer.finalize().expect("a file");
    let clip = decode(&file).expect("a clip");
    assert_eq!(clip.samples.len(), MAX_SAMPLES);
}

#[test]
fn what_is_not_a_file_is_not_played() {
    let folders = Folders::new();
    assert_eq!(decode(folders.0.path()), None);
}

#[test]
fn read_index_rejects_fifo_without_blocking() {
    use std::os::unix::fs::OpenOptionsExt as _;

    let folders = Folders::new();
    let fifo = folders.base("index.theme");
    let status = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .expect("mkfifo runs");
    assert!(status.success(), "mkfifo failed");

    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let target = fifo.clone();
    let reader = std::thread::spawn(move || {
        let _ = done_tx.send(read_index(&target));
    });

    if let Ok(result) = done_rx.recv_timeout(Duration::from_millis(300)) {
        reader.join().expect("reader thread exits");
        assert_eq!(result, None, "FIFO index.theme must be rejected");
    } else {
        let _ = std::fs::OpenOptions::new()
            .write(true)
            .custom_flags(rustix::fs::OFlags::NONBLOCK.bits().cast_signed())
            .open(&fifo);
        let _ = reader.join();
        panic!("read_index blocked on FIFO");
    }
}

#[test]
fn sound_and_theme_names_cannot_escape_the_theme_folder() {
    let folders = Folders::new();
    let bases = [folders.base("system")];
    let outside = folders.base("outside.wav");
    std::fs::write(&outside, "").expect("outside sound");
    let theme_root = folders.base("system").join("Warm");
    std::fs::create_dir_all(theme_root.join("stereo")).expect("theme");
    std::fs::write(theme_root.join("escape.wav"), "").expect("escape sound");
    std::fs::write(folders.base("system").join("escape.wav"), "").expect("system escape");
    folders.index("system", "Warm", "../Evil, /tmp/abs, Base");
    folders.sound("system", "Base", "bell.oga");
    folders.sound("system", "../Evil", "evil.oga");

    let absolute = outside.with_extension("");
    assert_eq!(find(&bases, "Warm", absolute.to_str().unwrap()), None);
    assert_eq!(find(&bases, "Warm", "../escape"), None);
    assert_eq!(find(&bases, "Warm", "../../escape"), None);
    assert_eq!(find(&bases, "Warm", "sub/bell"), None);
    assert_eq!(find(&bases, "Warm", "..-extra"), None);
    assert_eq!(find(&bases, "../Evil", "evil"), None);
    assert_eq!(themes(&bases, "Warm"), ["Warm", "Base", FALLBACK_THEME]);
}

#[test]
fn decoded_cache_bounds_entries_and_bytes() {
    let mut cache = Cache::default();
    let small = || {
        Rc::new(Clip {
            rate: 8000,
            channels: 1,
            samples: vec![0.0; 16],
        })
    };
    for index in 0..MAX_CACHED_CLIPS {
        cache.insert(PathBuf::from(format!("clip-{index}.wav")), None, small());
    }
    assert!(cache.get(Path::new("clip-0.wav"), None).is_some());
    cache.insert(PathBuf::from("clip-extra.wav"), None, small());
    assert_eq!(cache.entries.len(), MAX_CACHED_CLIPS);
    assert!(cache.get(Path::new("clip-0.wav"), None).is_some());
    assert!(cache.get(Path::new("clip-1.wav"), None).is_none());

    let half_limit = MAX_CACHED_BYTES / BYTES_PER_SAMPLE / 2 + 1;
    let large = || {
        Rc::new(Clip {
            rate: 48_000,
            channels: 2,
            samples: vec![0.0; half_limit],
        })
    };
    cache.insert(PathBuf::from("large-a.wav"), None, large());
    cache.insert(PathBuf::from("large-b.wav"), None, large());
    assert!(cache.bytes <= MAX_CACHED_BYTES);
    assert!(cache.get(Path::new("large-a.wav"), None).is_none());
    assert!(cache.get(Path::new("large-b.wav"), None).is_some());
}

#[test]
fn pending_decodes_are_capped_and_released_on_drop() {
    let sounds = Sounds::new();
    let mut slots = Vec::new();
    for _ in 0..MAX_PENDING_DECODES {
        slots.push(sounds.begin_decode().expect("slot available"));
    }
    assert!(sounds.begin_decode().is_none());
    slots.pop();
    assert!(sounds.begin_decode().is_some());
}

#[test]
fn voice_mixer_mixes_polyphonically_clamps_and_closes_when_idle() {
    let mut mixer = VoiceMixer::new(100);
    let clip = Rc::new(Clip {
        rate: 100,
        channels: 2,
        samples: vec![0.8, 0.8, 0.4, 0.4],
    });
    mixer.push(Rc::clone(&clip), 1.0);
    mixer.push(Rc::clone(&clip), 1.0);
    let mut bytes = vec![0_u8; 4 * 2 * BYTES_PER_SAMPLE];
    let (frames, close) = mixer.fill(&mut bytes, 4);
    assert_eq!(frames, 4);
    assert!(!close);
    let written: Vec<f32> = bytes
        .as_chunks::<BYTES_PER_SAMPLE>()
        .0
        .iter()
        .map(|&b| f32::from_le_bytes(b))
        .collect();
    // Frame 0: 0.8 + 0.8 clamped to 1.0; frame 1: 0.4 + 0.4 = 0.8; frames 2..4: silence.
    assert!((written[0] - 1.0).abs() < 1e-6);
    assert!((written[2] - 0.8).abs() < 1e-6);
    assert!(written[4].abs() < 1e-6);

    // Idle frames accumulate up to rate * KEY_STREAM_IDLE_SECS and trigger close once.
    let mut big = vec![0_u8; 100 * KEY_STREAM_IDLE_SECS * 2 * BYTES_PER_SAMPLE];
    let (_, should_close) = mixer.fill(&mut big, 0);
    assert!(should_close);
    let (_, again) = mixer.fill(&mut bytes, 4);
    assert!(!again);
}

#[test]
fn key_gain_uses_quadratic_taper_and_clamps_range() {
    assert!(key_gain(-0.5).abs() < 1e-6);
    assert!(key_gain(0.0).abs() < 1e-6);
    assert!((key_gain(0.5) - 0.25).abs() < 1e-6);
    assert!((key_gain(1.0) - 1.0).abs() < 1e-6);
    assert!((key_gain(2.0) - 1.0).abs() < 1e-6);
}

#[test]
fn key_stream_watchdog_closes_stalled_slot_and_ignores_replaced_stream() {
    struct StubStream {
        id: u64,
        _watchdog: Option<meridian_loop::Source>,
    }

    let mut event_loop = meridian_loop::Loop::new().expect("event loop");
    let slot: Rc<RefCell<Option<StubStream>>> = Rc::default();

    // Stalled stream closes on wall-clock watchdog even when no audio callback fires.
    let id = 1;
    let watchdog = arm_watchdog(
        Rc::downgrade(&slot),
        Duration::from_millis(25),
        move |current| current.id == id,
    );
    slot.replace(Some(StubStream {
        id,
        _watchdog: Some(watchdog),
    }));
    meridian_loop::after(Duration::from_millis(70), meridian_loop::quit).keep();
    event_loop.run().expect("run watchdog");
    assert!(slot.borrow().is_none(), "stalled stream was not closed");

    // Replacing the stream id prevents an older watchdog from closing the new stream.
    let mut event_loop = meridian_loop::Loop::new().expect("second event loop");
    let stale_watchdog = arm_watchdog(Rc::downgrade(&slot), Duration::from_millis(15), |current| {
        current.id == 1
    });
    let fresh_watchdog = arm_watchdog(
        Rc::downgrade(&slot),
        Duration::from_millis(120),
        |current| current.id == 2,
    );
    slot.replace(Some(StubStream {
        id: 2,
        _watchdog: Some(fresh_watchdog),
    }));
    meridian_loop::after(Duration::from_millis(45), meridian_loop::quit).keep();
    event_loop.run().expect("run second watchdog");
    let kept = slot.borrow();
    assert_eq!(
        kept.as_ref().map(|stream| stream.id),
        Some(2),
        "stale watchdog dropped replacement stream"
    );
    drop(kept);
    drop(stale_watchdog);
    slot.replace(None);
}

#[test]
fn sound_settings_cache_serves_repeated_reads_and_invalidates_on_write() {
    let folder = tempfile::tempdir().expect("temp config dir");
    let store = Store::at(folder.path());
    store
        .update(|sound: &mut groups::Sound| {
            sound.theme = "meridian".to_owned();
            sound.event_sounds = true;
        })
        .expect("write initial sound settings");

    let mut event_loop = meridian_loop::Loop::new().expect("event loop");
    let sounds = Sounds::with_store(store.clone(), true);
    assert!(sounds.settings.watch.is_some());
    assert_eq!(sounds.theme(), "meridian");
    assert!(sounds.settings.cached.borrow().is_some());

    store
        .update(|sound: &mut groups::Sound| {
            sound.theme = "custom-theme".to_owned();
            sound.event_sounds = false;
        })
        .expect("update sound settings");
    meridian_loop::after(Duration::from_millis(80), meridian_loop::quit).keep();
    event_loop.run().expect("dispatch config watch");

    assert!(
        sounds.settings.cached.borrow().is_none(),
        "watcher did not invalidate cached sound settings"
    );
    assert_eq!(sounds.theme(), "custom-theme");
    assert!(!sounds.enabled());
}

#[test]
fn key_decode_guard_deduplicates_concurrent_cold_decodes_and_releases_on_drop() {
    let sounds = Sounds::new();
    let guard = sounds
        .begin_key_decode("meridian", "keyboard-key-press")
        .expect("first cold decode accepted");
    assert!(
        sounds
            .begin_key_decode("meridian", "keyboard-key-press")
            .is_none(),
        "duplicate concurrent cold decode must be skipped"
    );
    assert!(
        sounds
            .begin_key_decode("meridian", "keyboard-key-action")
            .is_some(),
        "distinct key sound may decode concurrently"
    );
    drop(guard);
    assert!(
        sounds
            .begin_key_decode("meridian", "keyboard-key-press")
            .is_some(),
        "dropping guard must release in-flight slot"
    );
}

#[test]
fn float_wav_sanitizes_samples_and_rejects_invalid_rate_or_empty_clip() {
    let folders = Folders::new();

    let dirty = folders.base("dirty-float.wav");
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 48_000,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut writer = hound::WavWriter::create(&dirty, spec).expect("writer");
    for sample in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e30, -1e30, 0.5] {
        writer.write_sample(sample).expect("sample");
    }
    writer.finalize().expect("finalize");
    let clip = decode(&dirty).expect("sanitized float clip");
    assert_eq!(clip.samples, [0.0, 0.0, 0.0, 1.0, -1.0, 0.5]);

    let fast = folders.base("too-fast.wav");
    let fast_spec = hound::WavSpec {
        channels: 1,
        sample_rate: 10_000_000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(&fast, fast_spec).expect("writer");
    writer.write_sample(1000_i16).expect("sample");
    writer.finalize().expect("finalize");
    assert_eq!(decode(&fast), None);

    let slow = folders.base("too-slow.wav");
    let slow_spec = hound::WavSpec {
        channels: 1,
        sample_rate: 4_000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(&slow, slow_spec).expect("writer");
    writer.write_sample(1000_i16).expect("sample");
    writer.finalize().expect("finalize");
    assert_eq!(decode(&slow), None);

    let empty = folders.base("empty.wav");
    let writer = hound::WavWriter::create(&empty, spec).expect("writer");
    writer.finalize().expect("finalize");
    assert_eq!(decode(&empty), None);
}

#[test]
fn place_and_voice_mixer_clamp_non_finite_and_overdriven_output() {
    let mut place = Place {
        clip: Rc::new(Clip {
            rate: 48_000,
            channels: 1,
            samples: vec![f32::NAN, 5.0, -5.0],
        }),
        gain: 2.0,
        at: 0,
        end: 3,
        cut: Rc::default(),
        fading_from: None,
        draining: false,
    };
    let mut bytes = vec![0_u8; 3 * BYTES_PER_SAMPLE];
    assert_eq!(place.fill(&mut bytes, 3), 3);
    let out: Vec<f32> = bytes
        .as_chunks::<BYTES_PER_SAMPLE>()
        .0
        .iter()
        .map(|&sample| f32::from_le_bytes(sample))
        .collect();
    assert_eq!(out, [0.0, 1.0, -1.0]);

    let mut mixer = VoiceMixer::new(48_000);
    mixer.push(
        Rc::new(Clip {
            rate: 48_000,
            channels: 2,
            samples: vec![f32::NAN, f32::INFINITY],
        }),
        1.0,
    );
    let mut mix_bytes = vec![0_u8; 2 * BYTES_PER_SAMPLE];
    let (frames, _) = mixer.fill(&mut mix_bytes, 1);
    assert_eq!(frames, 1);
    let samples: Vec<f32> = mix_bytes
        .as_chunks::<BYTES_PER_SAMPLE>()
        .0
        .iter()
        .map(|&sample| f32::from_le_bytes(sample))
        .collect();
    assert_eq!(samples, [0.0, 0.0]);
}
