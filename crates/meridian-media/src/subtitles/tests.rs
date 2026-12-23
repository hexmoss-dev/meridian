use std::fmt::Write;

use super::*;

fn at(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

fn lines_at(subtitles: &Subtitles, millis: u64) -> Vec<&str> {
    subtitles
        .cues_at(at(millis))
        .into_iter()
        .flat_map(|cue| cue.lines.iter().map(String::as_str))
        .collect()
}

const VTT: &str = "\u{feff}WEBVTT - a test\r\nKind: captions\r\n\r\n\
        NOTE this block is a comment\r\n\r\n\
        STYLE\r\n::cue { color: yellow }\r\n\r\n\
        intro\r\n00:01.000 --> 00:04.000 line:0 align:start\r\n<v Bob>Hello <i>there</i>,</v>\r\n<c.yellow>Tom &amp; Jerry</c> &lt;3\r\n\r\n\
        00:00:03.500 --> 00:00:06.000\r\nOverlapping <00:00:04.000>karaoke\r\n\r\n\
        00:07.000 -> 00:08.000\r\nmalformed arrow\r\n\r\n\
        01:00:00.000 --> 01:00:01.250\r\nAn hour in&#x21;\r\n";

#[test]
fn webvtt_cues_keep_times_settings_and_plain_lines() {
    let subtitles = Subtitles::parse(VTT).expect("parses");
    let cues = subtitles.cues();
    assert_eq!(cues.len(), 3);
    assert_eq!(cues[0].id.as_deref(), Some("intro"));
    assert_eq!((cues[0].start, cues[0].end), (at(1000), at(4000)));
    assert_eq!(cues[0].settings.as_deref(), Some("line:0 align:start"));
    assert_eq!(cues[0].lines, ["Hello there,", "Tom & Jerry <3"]);
    assert_eq!(cues[1].lines, ["Overlapping karaoke"]);
    assert_eq!(cues[2].start, Duration::from_hours(1));
    assert_eq!(cues[2].lines, ["An hour in!"]);

    assert_eq!(lines_at(&subtitles, 500), [] as [&str; 0]);
    assert_eq!(
        lines_at(&subtitles, 1000),
        ["Hello there,", "Tom & Jerry <3"]
    );
    assert_eq!(
        lines_at(&subtitles, 3700),
        ["Hello there,", "Tom & Jerry <3", "Overlapping karaoke"]
    );
    assert_eq!(lines_at(&subtitles, 4000), ["Overlapping karaoke"]);
    assert_eq!(lines_at(&subtitles, 6000), [] as [&str; 0]);
}

#[test]
fn webvtt_needs_its_header() {
    assert!(matches!(
        Subtitles::parse_vtt("00:01.000 --> 00:02.000\nhi\n"),
        Err(SubtitleError::NotWebVtt)
    ));
    assert!(matches!(
        Subtitles::parse_vtt("WEBVTTX\n\n00:01.000 --> 00:02.000\nhi\n"),
        Err(SubtitleError::NotWebVtt)
    ));
    assert_eq!(Subtitles::parse_vtt("WEBVTT").expect("empty").cues(), []);
}

#[test]
fn subrip_cues_parse_with_markup_and_skip_malformed_blocks() {
    let srt = "1\r\n00:00:01,000 --> 00:00:02,500\r\n{\\an8}<i>Top</i> line\r\n<font color=\"red\">second</font>\r\n\r\n\
            2\r\n00:00:02,000 --> 00:00:01,000\r\nends before it starts\r\n\r\n\
            3\r\n00:00:03,000 --> 00:00:04.000 X1:10\r\nperiod separator\r\n\r\n\
            4\r\n00:61:00,000 --> 00:62:00,000\r\nno such minute\r\n\r\n\
            00:00:05,000 --> 00:00:06,000\r\nno index\r\n";
    let subtitles = Subtitles::parse(srt).expect("parses");
    let summary: Vec<_> = subtitles
        .cues()
        .iter()
        .map(|cue| (cue.id.as_deref(), cue.start, cue.lines.clone()))
        .collect();
    assert_eq!(
        summary,
        [
            (
                Some("1"),
                at(1000),
                vec!["Top line".to_owned(), "second".to_owned()]
            ),
            (Some("3"), at(3000), vec!["period separator".to_owned()]),
            (None, at(5000), vec!["no index".to_owned()]),
        ]
    );
    assert_eq!(lines_at(&subtitles, 2499), ["Top line", "second"]);
    assert_eq!(lines_at(&subtitles, 2500), [] as [&str; 0]);
}

#[test]
fn long_cues_stay_found_behind_many_short_ones() {
    let mut text = String::from("WEBVTT\n\n00:00.000 --> 10:00.000\nlong\n");
    for second in 1..100 {
        let (minutes, seconds) = (second / 60, second % 60);
        write!(
            text,
            "\n{minutes:02}:{seconds:02}.000 --> {minutes:02}:{seconds:02}.500\nshort {second}\n"
        )
        .expect("writes to a String");
    }
    let subtitles = Subtitles::parse(&text).expect("parses");
    assert_eq!(lines_at(&subtitles, 98_200), ["long", "short 98"]);
    assert_eq!(lines_at(&subtitles, 98_700), ["long"]);
}

#[test]
fn stray_ampersands_and_brackets_stay_text() {
    assert_eq!(
        plain_text("A & B {not an override} &bogus; 1 &#0; 2"),
        "A & B {not an override} &bogus; 1 &#0; 2"
    );
    assert_eq!(plain_text("unclosed <tag"), "unclosed <tag");
}

#[cfg(feature = "streaming")]
#[test]
fn fetch_reads_subtitles_over_http() {
    use crate::stream::loopback::{Loopback, Reply};

    let server = Loopback::serve(|_| Reply::Bytes {
        body: VTT.as_bytes().into(),
        ranges: false,
    });
    let subtitles = fetch(&StreamSource::new(server.url("/subs.vtt"))).expect("fetches");
    assert_eq!(subtitles.cues().len(), 3);
    let missing = Loopback::serve(|_| Reply::Status(404));
    assert!(matches!(
        fetch(&StreamSource::new(missing.url("/subs.vtt"))),
        Err(SubtitleError::Http(HttpError::Status { status: 404, .. }))
    ));
}
