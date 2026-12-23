use super::*;

const SOUNDS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/sounds/sounds.toml");

fn note(voice: VoiceName, pitch: &str) -> Note {
    Note {
        at: 0.0,
        voice,
        pitch: Pitch::Named(pitch.to_owned()),
        decay: None,
        hold: 0.2,
        attack: None,
        level: 1.0,
    }
}

#[test]
fn pitches_are_named_as_notes_or_given_in_hertz() {
    let named = |name: &str| frequency("bell", &Pitch::Named(name.to_owned()));
    assert!((named("A4").unwrap() - 440.0).abs() < 1e-9);
    assert!((named("D5").unwrap() - 587.329_5).abs() < 1e-3);
    assert!((named("F#4").unwrap() - 369.994_4).abs() < 1e-3);
    assert!((named("Bb3").unwrap() - 233.081_9).abs() < 1e-3);
    assert!((frequency("bell", &Pitch::Hertz(100.0)).unwrap() - 100.0).abs() < 1e-9);
    for wrong in ["H4", "A", "A#", "Ax4", "A44"] {
        assert!(matches!(named(wrong), Err(Error::Pitch(..))), "{wrong}");
    }
}

#[test]
fn a_sound_peaks_where_it_says_and_fades_to_nothing() {
    let sound = Sound {
        aliases: Vec::new(),
        repeat: 2,
        every: 0.2,
        room: DEFAULT_ROOM,
        peak: -12.0,
        notes: vec![note(VoiceName::Pluck, "D5"), note(VoiceName::Pad, "A3")],
    };
    let [left, right] = rendered("bell", &sound).unwrap();
    assert_eq!(left.len(), right.len());
    let peak = left
        .iter()
        .chain(&right)
        .fold(0.0, |peak: f64, sample| peak.max(sample.abs()));
    assert!((20.0 * peak.log10() + 12.0).abs() < 1e-6, "{peak}");
    assert!(left.last().unwrap().abs() < 1e-12 && right.last().unwrap().abs() < 1e-12);
    assert_ne!(left, right, "the room answers each ear its own way");
}

#[test]
fn every_sound_is_written_with_its_other_names() {
    let out = std::env::temp_dir().join(format!("meridian-sound-theme-{}", std::process::id()));
    build(Path::new(SOUNDS), &out).unwrap();
    let table: BTreeMap<String, Sound> =
        toml::from_str(&fs::read_to_string(SOUNDS).unwrap()).unwrap();
    let stereo = out.join("Meridian/stereo");
    assert!(out.join("Meridian/index.theme").is_file());
    for (name, sound) in &table {
        let file = format!("{name}.oga");
        let written = fs::read(stereo.join(&file)).unwrap();
        let decoded = lewton::inside_ogg::OggStreamReader::new(io::Cursor::new(&written));
        let header = decoded.unwrap().ident_hdr;
        assert_eq!(
            (header.audio_channels, header.audio_sample_rate),
            (2, RATE),
            "{name}"
        );
        for alias in &sound.aliases {
            let link = fs::read_link(stereo.join(format!("{alias}.oga"))).unwrap();
            assert_eq!(link, Path::new(&file));
        }
    }
    fs::remove_dir_all(out).unwrap();
}

#[test]
fn a_sound_is_encoded_whole_and_the_same_each_time() {
    let table: BTreeMap<String, Sound> =
        toml::from_str(&fs::read_to_string(SOUNDS).unwrap()).unwrap();
    let stereo = rendered("bell", &table["bell"]).unwrap();
    let written = encoded("bell", &stereo).unwrap();
    assert_eq!(written, encoded("bell", &stereo).unwrap());
    let mut decoded = lewton::inside_ogg::OggStreamReader::new(io::Cursor::new(&written)).unwrap();
    let mut frames = 0;
    while let Some(packet) = decoded.read_dec_packet_itl().unwrap() {
        frames += packet.len() / 2;
    }
    assert_eq!(frames, stereo[0].len());
}

#[test]
fn key_pop_sounds_are_short_click_free_and_distinct() {
    let table: BTreeMap<String, Sound> =
        toml::from_str(&fs::read_to_string(SOUNDS).unwrap()).unwrap();
    let press = rendered("keyboard-key-press", &table["keyboard-key-press"]).unwrap();
    let action = rendered("keyboard-key-action", &table["keyboard-key-action"]).unwrap();
    for (name, [left, right]) in [
        ("keyboard-key-press", &press),
        ("keyboard-key-action", &action),
    ] {
        assert_eq!(left, right, "{name} should be dry centered stereo");
        assert!(left[0].abs() < 1e-12, "{name} must start at zero");
        assert!(
            left.last().unwrap().abs() < 1e-12,
            "{name} must fade to zero"
        );
        let secs = left.len() as f64 / f64::from(RATE);
        assert!(
            (0.02..0.12).contains(&secs),
            "{name} duration {secs:.3}s out of tactile pop range"
        );
    }
    assert!(
        action[0].len() > press[0].len(),
        "action key pop should be slightly fuller than character key pop"
    );
}
