use super::*;

const SAMPLE_VTT: &str = "WEBVTT\n\n\
        00:01.000 --> 00:03.000\nFirst line\nSecond line\n\n\
        00:04.000 --> 00:06.000\nLater cue\n";

#[test]
fn subtitle_bank_parses_queries_and_switches_tracks() {
    let mut bank = SubtitleBank::default();
    let en = bank
        .add_parsed(SAMPLE_VTT, "English".to_owned(), Some("en".to_owned()))
        .expect("parses vtt");
    let es = bank
        .add_parsed(
            "1\n00:00:01,000 --> 00:00:03,000\nHola\n",
            "Spanish".to_owned(),
            Some("es".to_owned()),
        )
        .expect("parses srt");
    assert_eq!(en, 0);
    assert_eq!(es, 1);
    assert_eq!(bank.active(), Some(0));
    assert_eq!(
        bank.lines_at(Duration::from_millis(1500)),
        vec!["First line", "Second line"]
    );
    assert_eq!(bank.lines_at(Duration::from_millis(3500)), [] as [&str; 0]);

    assert!(bank.select(Some(1)));
    assert_eq!(bank.lines_at(Duration::from_millis(1500)), vec!["Hola"]);

    assert!(bank.select(None));
    assert_eq!(bank.lines_at(Duration::from_millis(1500)), [] as [&str; 0]);
    assert!(!bank.select(Some(99)));
}

#[test]
fn subtitle_overlay_omits_empty_lines_and_renders_pill_for_active_cues() {
    assert!(subtitle_overlay::<()>(&[]).is_none());
    let pill = subtitle_overlay::<()>(&["Hello".to_owned(), "World".to_owned()]);
    assert!(pill.is_some());
}
