use super::*;
use clap::CommandFactory;

#[test]
fn quality_flag_is_documented_and_area_error_names_format() {
    let mut command = Cli::command();
    let help = command.render_help().to_string();
    assert!(
        help.contains("Recording quality"),
        "missing --quality description:\n{help}"
    );
    let error = parse_area("bad").expect_err("invalid area rejected");
    assert_eq!(error.to_string(), "bad is not in X,Y,WIDTHxHEIGHT format");
}
