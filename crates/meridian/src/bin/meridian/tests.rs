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

#[test]
fn window_match_and_help_document_identifier_matcher() {
    assert_eq!(
        window_match("identifier:abc-123").expect("identifier match"),
        "identifier:abc-123"
    );
    let error = window_match("not-a-matcher").expect_err("invalid match rejected");
    assert!(
        error.to_string().contains("identifier:ID"),
        "unexpected error: {error}"
    );
    let mut command = Cli::command();
    let window = command
        .find_subcommand_mut("window")
        .expect("window subcommand");
    let help = window.render_long_help().to_string();
    assert!(
        help.contains("identifier:ID"),
        "window help missing identifier:ID:\n{help}"
    );
}
