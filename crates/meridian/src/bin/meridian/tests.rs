use super::*;

#[test]
fn screenshot_words_keep_trailing_flags_before_resolved_path() {
    let cli = Cli::try_parse_from(["meridian", "screenshot", "out.png", "--output", "DP-1"])
        .expect("screenshot args parse");
    let Some(Command::Screenshot(command)) = cli.command else {
        panic!("expected screenshot command");
    };
    let words = screenshot_words(&command);
    assert_eq!(words[0], "screenshot");
    assert_eq!(words[1], "--output");
    assert_eq!(words[2], "DP-1");
    assert!(words[3].ends_with("/out.png"), "{}", words[3]);
}
